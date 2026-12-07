//! Penmail's local store.
//!
//! - **Metadata** (accounts, mailboxes, message headers and flags, identities) in one SQLite
//!   database, encrypted at rest with SQLCipher (CommonCrypto on macOS). Header and body text are
//!   indexed with FTS5 for local search.
//! - **Bodies** (the raw RFC 5322 message) as files under `bodies/`, each sealed with
//!   XChaCha20-Poly1305 under the same 256-bit store key.
//! - The store key is a device-only Keychain item ([`StoreKey::load_or_create`]). It never
//!   leaves the Mac and is not part of the vault.
//!
//! Credentials are never stored here.
//!
//! One [`Store`] is one SQLite connection (WAL mode). Open one per thread: the UI reads on its
//! own and each sync worker writes on its own.

mod migrations;
pub mod query;
pub mod views;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use pm_core::{
    Account, AccountId, Address, Attachment, Contact, Draft, DraftAttachment, DraftKind, DraftState, Flags, Identity, ImapSettings,
    MailAction, Mailbox, MailboxId, MailboxRole, MessageId, MessageMeta, ProviderKind, SendMode, Template, ThreadId,
};
use pm_crypto::VaultKey;
use pm_crypto::keychain::{Scope, SecretStore};
use rusqlite::{Connection, OptionalExtension, Row, params};

pub use migrations::MIGRATIONS;
pub use views::{
    FollowUp, MergedAccount, MergedConversation, SmartView, SnoozedEntry, ThreadMessage, is_automated_sender, is_needs_reply,
    matches_smart_view,
};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("database: {0}")]
    Sql(#[from] rusqlite::Error),
    #[error("body cache: {0}")]
    Io(#[from] std::io::Error),
    #[error("crypto: {0}")]
    Crypto(#[from] pm_crypto::Error),
    #[error("data: {0}")]
    Json(#[from] serde_json::Error),
    #[error("the database is newer than this Penmail (schema {found}, this build knows {known})")]
    TooNew { found: usize, known: usize },
    #[error("not found: {0}")]
    NotFound(String),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

impl From<Error> for pm_core::Error {
    fn from(e: Error) -> Self {
        match e {
            Error::NotFound(s) => pm_core::Error::NotFound(s),
            other => pm_core::Error::Storage(other.to_string()),
        }
    }
}

/// The 256-bit key for the database and body cache.
#[derive(Debug, Clone)]
pub struct StoreKey(VaultKey);

const STORE_KEY_SERVICE: &str = "ai.pentelic.penmail.store-key";
const BODY_TRIM_CUTOFF_KV: &str = "cache.body_trim_cutoff";

impl StoreKey {
    pub fn from_bytes(b: [u8; 32]) -> Self {
        Self(VaultKey::from_bytes(b))
    }

    pub fn generate() -> Result<Self> {
        Ok(Self(VaultKey::generate()?))
    }

    /// Reads the store key from the Keychain (device scope), making one on first run.
    pub fn load_or_create(secrets: &dyn SecretStore, account: &str) -> Result<Self> {
        if let Some(b) = secrets.get(STORE_KEY_SERVICE, account, Scope::Device)? {
            return Ok(Self(VaultKey::from_slice(&b)?));
        }
        let k = Self::generate()?;
        secrets.set(STORE_KEY_SERVICE, account, k.0.as_bytes(), Scope::Device)?;
        Ok(k)
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        self.0.as_bytes()
    }

    fn sqlcipher_pragma(&self) -> String {
        let hex: String = self.0.as_bytes().iter().map(|b| format!("{b:02x}")).collect();
        format!("PRAGMA key = \"x'{hex}'\";")
    }
}

/// Where a mailbox's IMAP sync stands (for incremental fetches).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SyncState {
    pub uid_validity: Option<u32>,
    pub uid_next: Option<u32>,
    pub highest_modseq: Option<u64>,
}

/// How much of a mailbox is stored locally.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Coverage {
    /// Messages stored.
    pub stored: u32,
    /// Messages the server has (EXISTS), when known.
    pub server: Option<u32>,
    /// Backfill reached the oldest message.
    pub complete: bool,
}

impl Coverage {
    /// Adds another mailbox's coverage.
    pub fn combine(self, o: Coverage) -> Coverage {
        Coverage {
            stored: self.stored + o.stored,
            server: match (self.server, o.server) {
                (Some(a), Some(b)) => Some(a + b),
                (a, b) => a.or(b),
            },
            complete: self.complete && o.complete,
        }
    }
}

/// Disk usage breakdown for Settings -> Privacy & advanced.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StorageStats {
    /// Main SQLite database (messages and FTS5 index).
    pub index_bytes: u64,
    /// Encrypted raw message and attachment cache under `bodies/`.
    pub files_bytes: u64,
    /// SQLite WAL, SHM, and other metadata files in the data directory.
    pub meta_bytes: u64,
}

impl StorageStats {
    pub fn total_bytes(self) -> u64 {
        self.index_bytes + self.files_bytes + self.meta_bytes
    }
}

/// One row of the unified message list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListItem {
    pub meta: MessageMeta,
    pub account_color: u8,
    /// The receiving address ("→ support@fernhill.example").
    pub account_email: String,
    pub thread_count: u32,
}

/// Where an op is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpState {
    Pending,
    Running,
    Done,
    Failed,
    Cancelled,
}

impl OpState {
    fn parse(s: &str) -> Self {
        match s {
            "running" => Self::Running,
            "done" => Self::Done,
            "failed" => Self::Failed,
            "cancelled" => Self::Cancelled,
            _ => Self::Pending,
        }
    }
}

/// One entry of the op log: an action and where the message was when it was taken.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Op {
    pub id: i64,
    pub message: MessageId,
    pub account: AccountId,
    pub action: MailAction,
    pub mailbox: MailboxId,
    /// The folder's name on the server when the action was taken.
    pub remote_name: String,
    pub uid: u32,
    pub remote_id: Option<String>,
    /// RFC 5322 Message-ID, to find the message again after a move.
    pub header_id: Option<String>,
    pub flags_before: Flags,
    pub state: OpState,
    pub attempts: u32,
    pub dest: Option<String>,
    pub error: Option<String>,
    pub created_at: i64,
}

/// Which messages a list shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListFilter {
    /// Every account's inbox (snoozed messages hidden).
    AllInboxes,
    /// Messages needing a reply (heuristic, not AI).
    NeedsReply,
    /// Every starred/flagged message across accounts.
    Starred,
    /// Every snoozed message, soonest first.
    Snoozed,
    /// Built-in cross-account smart view.
    SmartView(SmartView),
    /// One account's inbox.
    AccountInbox(AccountId),
    /// One mailbox.
    Mailbox(MailboxId),
    /// Every mailbox with a role (Sent, Drafts …) across accounts.
    Role(MailboxRole),
}

/// Optional list-level refinement chips active on top of a [`ListFilter`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ListSubfilter {
    pub unread_only: bool,
    pub attachments_only: bool,
    pub accounts: Vec<AccountId>,
}

#[derive(Debug)]
pub struct Store {
    conn: Connection,
    key: StoreKey,
    bodies: Option<PathBuf>,
}

impl Store {
    /// Opens (creating if needed) the store in `dir`: `dir/penmail.db` and `dir/bodies/`.
    pub fn open(dir: &Path, key: StoreKey) -> Result<Self> {
        std::fs::create_dir_all(dir.join("bodies"))?;
        let conn = Connection::open(dir.join("penmail.db"))?;
        conn.execute_batch(&key.sqlcipher_pragma())?;
        let mut s = Self { conn, key, bodies: Some(dir.join("bodies")) };
        s.prepare()?;
        Ok(s)
    }

    /// An in-memory store with no body cache directory, for tests and headless runs.
    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        let mut s = Self { conn, key: StoreKey::generate()?, bodies: None };
        s.prepare()?;
        Ok(s)
    }

    fn prepare(&mut self) -> Result<()> {
        self.conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA foreign_keys = ON;
             PRAGMA synchronous = NORMAL;
             PRAGMA busy_timeout = 5000;
             PRAGMA temp_store = MEMORY;
             PRAGMA cache_size = -16000;",
        )?;
        self.migrate()
    }

    /// Applies long-lived read-cache pragmas once on a persistent store service connection
    /// (16 MiB decrypted page cache + in-memory temp tables).
    pub fn configure_service_connection(&self) -> Result<()> {
        self.conn.execute_batch("PRAGMA cache_size = -16000; PRAGMA temp_store = MEMORY;")?;
        Ok(())
    }

    /// The schema version this database is at.
    pub fn schema_version(&self) -> Result<usize> {
        Ok(self.conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? as usize)
    }

    fn migrate(&mut self) -> Result<()> {
        let at = self.schema_version()?;
        if at > MIGRATIONS.len() {
            return Err(Error::TooNew { found: at, known: MIGRATIONS.len() });
        }
        for (i, sql) in MIGRATIONS.iter().enumerate().skip(at) {
            if i == 9 {
                self.migrate_v10(sql)?;
                continue;
            }
            let tx = self.conn.transaction()?;
            tx.execute_batch(sql)?;
            tx.execute_batch(&format!("PRAGMA user_version = {}", i + 1))?;
            tx.commit()?;
        }
        Ok(())
    }

    /// Resumable migration v10: idempotent DDL, chunked backfill of `message_refs`,
    /// `message_views`, and `own_replies` checkpointed in `kv` (`migration.v10.cursor`), then
    /// finalization of `mailbox_counts`, `needs_reply_threads`, triggers, and `user_version = 10`.
    fn migrate_v10(&mut self, ddl: &str) -> Result<()> {
        const CURSOR_KEY: &str = "migration.v10.cursor";
        const CHUNK_SIZE: i64 = 5_000;

        // Larger page cache while migrating so a 40 MB encrypted store stays decrypted in RAM
        // across index creation, chunked backfill, and final aggregation.
        let _ = self.conn.execute_batch("PRAGMA cache_size = -64000;");
        let res = (|| -> Result<()> {
            // 1. Idempotent DDL (tables + indexes, all IF NOT EXISTS).
            {
                let tx = self.conn.transaction()?;
                tx.execute_batch(ddl)?;
                tx.commit()?;
            }

            // 2. Resumable chunked backfill checkpointed by messages.rowid in kv.
            let mut cursor: i64 = self.kv(CURSOR_KEY)?.and_then(|s| s.parse::<i64>().ok()).unwrap_or(0);
            let own = views::own_emails_conn(&self.conn)?;
            let acct_emails: HashMap<String, String> = {
                let mut st = self.conn.prepare("SELECT id, email FROM accounts")?;
                st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?.collect::<rusqlite::Result<_>>()?
            };

            loop {
                type RowTuple =
                    (i64, String, String, Option<String>, String, Option<String>, Option<String>, String, String, String, String);
                let batch: Vec<RowTuple> = {
                    let mut st = self.conn.prepare_cached(
                        "SELECT rowid, id, account_id, in_reply_to, refs, from_name, from_email, to_json, cc_json, subject, snippet
                         FROM messages
                         WHERE rowid > ?1
                         ORDER BY rowid ASC
                         LIMIT ?2",
                    )?;
                    st.query_map(params![cursor, CHUNK_SIZE], |r| {
                        Ok((
                            r.get(0)?,
                            r.get(1)?,
                            r.get(2)?,
                            r.get(3)?,
                            r.get(4)?,
                            r.get(5)?,
                            r.get(6)?,
                            r.get(7)?,
                            r.get(8)?,
                            r.get(9)?,
                            r.get(10)?,
                        ))
                    })?
                    .collect::<rusqlite::Result<_>>()?
                };
                if batch.is_empty() {
                    break;
                }
                let tx = self.conn.transaction()?;
                {
                    let mut st_ref =
                        tx.prepare_cached("INSERT OR IGNORE INTO message_refs (account_id, ref, message_id) VALUES (?1, ?2, ?3)")?;
                    let mut st_view = tx.prepare_cached(
                        "INSERT INTO message_views (message_id, bits) VALUES (?1, ?2)
                         ON CONFLICT(message_id) DO UPDATE SET bits = excluded.bits",
                    )?;
                    let mut st_reply = tx.prepare_cached("INSERT OR IGNORE INTO own_replies (norm_irt, message_id) VALUES (?1, ?2)")?;
                    for (rowid, id, acct_id, irt, refs_json, from_name, from_email, to_json, cc_json, subject, snippet) in &batch {
                        cursor = *rowid;
                        if !refs_json.is_empty()
                            && refs_json != "[]"
                            && let Ok(refs) = serde_json::from_str::<Vec<String>>(refs_json)
                        {
                            for r in refs {
                                if !r.is_empty() {
                                    st_ref.execute(params![acct_id, r, id])?;
                                }
                            }
                        }
                        let acct_email = acct_emails.get(acct_id).map(String::as_str).unwrap_or("");
                        let has_own = views::json_addrs_has_own(to_json, cc_json, &own);
                        let bits = views::classify_message_parts(
                            subject,
                            snippet,
                            from_name.as_deref(),
                            from_email.as_deref(),
                            has_own,
                            acct_email,
                            &own,
                        );
                        if bits != 0 {
                            st_view.execute(params![id, bits])?;
                        }
                        if (bits & views::VIEW_FROM_OWN) != 0
                            && let Some(irt) = irt.as_deref()
                        {
                            let norm = views::normalize_msg_id(irt);
                            if !norm.is_empty() {
                                st_reply.execute(params![norm, id])?;
                            }
                        }
                    }
                }
                tx.execute(
                    "INSERT INTO kv (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                    params![CURSOR_KEY, cursor.to_string()],
                )?;
                tx.commit()?;
            }

            // 3. Finalization: populate maintained counts, install triggers, clear cursor, bump user_version.
            let tx = self.conn.transaction()?;
            tx.execute_batch(
                "INSERT OR REPLACE INTO mailbox_counts
                     (mailbox_id, total_count, live_count, unread_live, starred_live, sv_customers, sv_receipts, sv_deploys)
                 SELECT
                     mb.id,
                     COUNT(m.id),
                     COALESCE(SUM(CASE WHEN (m.flags & 16) = 0 AND m.hidden_by IS NULL THEN 1 ELSE 0 END), 0),
                     COALESCE(SUM(CASE WHEN (m.flags & 1) = 0 AND (m.flags & 16) = 0 AND m.hidden_by IS NULL THEN 1 ELSE 0 END), 0),
                     COALESCE(SUM(CASE WHEN (m.flags & 2) != 0 AND (m.flags & 16) = 0 AND m.hidden_by IS NULL THEN 1 ELSE 0 END), 0),
                     COALESCE(SUM(CASE WHEN (m.flags & 16) = 0 AND m.hidden_by IS NULL AND (COALESCE(v.bits, 0) & 4) != 0 THEN 1 ELSE 0 END), 0),
                     COALESCE(SUM(CASE WHEN (m.flags & 16) = 0 AND m.hidden_by IS NULL AND (COALESCE(v.bits, 0) & 2) != 0 THEN 1 ELSE 0 END), 0),
                     COALESCE(SUM(CASE WHEN (m.flags & 16) = 0 AND m.hidden_by IS NULL AND (COALESCE(v.bits, 0) & 1) != 0 THEN 1 ELSE 0 END), 0)
                 FROM mailboxes mb
                 LEFT JOIN messages m ON m.mailbox_id = mb.id
                 LEFT JOIN message_views v ON v.message_id = m.id
                 GROUP BY mb.id;",
            )?;
            views::rebuild_needs_reply_conn(&tx)?;
            tx.execute_batch(migrations::V10_TRIGGERS)?;
            tx.execute("DELETE FROM kv WHERE key = ?1", [CURSOR_KEY])?;
            tx.execute_batch("PRAGMA user_version = 10;")?;
            tx.commit()?;
            Ok(())
        })();
        let _ = self.conn.execute_batch("PRAGMA cache_size = -16000;");
        res
    }

    // ───────────────────────────── accounts ─────────────────────────────

    pub fn upsert_account(&self, a: &Account) -> Result<()> {
        let prev_email: Option<String> =
            self.conn.query_row("SELECT email FROM accounts WHERE id = ?1", [a.id.as_str()], |r| r.get(0)).optional()?;
        // IMAP settings as stored since M1, or `{"aliases": [...]}` for accounts without them.
        let settings = match (&a.imap, a.aliases.is_empty()) {
            (Some(imap), _) => Some(serde_json::to_string(imap)?),
            (None, false) => Some(serde_json::to_string(&serde_json::json!({"aliases": a.aliases}))?),
            (None, true) => None,
        };
        let parent_id = a.parent.as_ref().map(AccountId::as_str);
        self.conn.execute(
            "INSERT INTO accounts (id, provider, email, display_name, color, settings, parent_id, send_mode, position, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, (SELECT COUNT(*) FROM accounts), strftime('%s','now'))
             ON CONFLICT(id) DO UPDATE SET
                provider = ?2, email = ?3, display_name = ?4, color = ?5, settings = ?6,
                parent_id = ?7, send_mode = ?8",
            params![a.id.as_str(), a.provider.as_str(), a.email, a.display_name, a.color, settings, parent_id, a.send_mode.as_str()],
        )?;
        if prev_email.as_deref().is_none_or(|e| !e.eq_ignore_ascii_case(&a.email)) {
            views::rebuild_views_for_identity_change(&self.conn)?;
        }
        Ok(())
    }

    pub fn accounts(&self) -> Result<Vec<Account>> {
        let mut st = self.conn.prepare(
            "SELECT a.id, a.provider, a.email, a.display_name, a.color, a.settings, a.parent_id, a.send_mode
             FROM accounts a
             LEFT JOIN accounts p ON p.id = a.parent_id
             ORDER BY COALESCE(p.position, a.position), COALESCE(p.created_at, a.created_at),
                      COALESCE(p.id, a.id), a.parent_id IS NOT NULL, a.position, a.created_at, a.id",
        )?;
        let rows = st.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, u8>(4)?,
                r.get::<_, Option<String>>(5)?,
                r.get::<_, Option<String>>(6)?,
                r.get::<_, String>(7)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (id, provider, email, display_name, color, settings, parent_id, send_mode) = row?;
            let value: Option<serde_json::Value> = settings.as_deref().map(serde_json::from_str).transpose()?;
            let aliases: Vec<String> =
                value.as_ref().and_then(|v| v.get("aliases")).and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default();
            let imap: Option<ImapSettings> = value.filter(|v| v.get("imap").is_some()).map(serde_json::from_value).transpose()?;
            out.push(Account {
                aliases,
                id: AccountId::new(id),
                provider: ProviderKind::parse(&provider).unwrap_or(ProviderKind::Imap),
                email,
                display_name,
                color,
                imap,
                parent: parent_id.map(AccountId::new),
                send_mode: SendMode::parse(&send_mode),
            });
        }
        Ok(out)
    }

    pub fn account(&self, id: &AccountId) -> Result<Account> {
        self.accounts()?.into_iter().find(|a| &a.id == id).ok_or_else(|| Error::NotFound(format!("account {id}")))
    }

    /// Removes an account with its mailboxes, messages, identities, cached bodies and attachments.
    /// Deleting a parent account cascades over its shared children and cleans up their cached files.
    pub fn delete_account(&self, id: &AccountId) -> Result<()> {
        let mut paths: Vec<String> = {
            let mut st = self.conn.prepare(
                "SELECT body_path FROM messages
                 WHERE account_id IN (SELECT id FROM accounts WHERE id = ?1 OR parent_id = ?1)
                   AND body_path IS NOT NULL",
            )?;
            st.query_map([id.as_str()], |r| r.get(0))?.collect::<Result<_, _>>()?
        };
        {
            let mut st = self.conn.prepare(
                "SELECT a.cache_path FROM attachments a JOIN messages m ON m.id = a.message_id
                 WHERE m.account_id IN (SELECT id FROM accounts WHERE id = ?1 OR parent_id = ?1)
                   AND a.cache_path IS NOT NULL",
            )?;
            let att_paths: Vec<String> = st.query_map([id.as_str()], |r| r.get(0))?.collect::<Result<_, _>>()?;
            paths.extend(att_paths);
        }
        self.conn.execute("DELETE FROM accounts WHERE id = ?1", [id.as_str()])?;
        views::rebuild_views_for_identity_change(&self.conn)?;
        if let Some(dir) = &self.bodies {
            for p in paths {
                let _ = std::fs::remove_file(dir.join(p));
            }
        }
        Ok(())
    }

    /// Mines candidate shared-mailbox addresses from local headers of `parent`'s Sent and Inbox
    /// folders. Excludes `own`, existing accounts/aliases, automated/noreply addresses, and domains
    /// outside `domains` (when non-empty). Ranked by `count * recency`.
    pub fn shared_candidates(&self, parent: &AccountId, own: &[String], domains: &[String]) -> Result<Vec<SharedCandidate>> {
        use std::collections::HashSet;

        let mut excluded: HashSet<String> = own.iter().map(|e| e.trim().to_ascii_lowercase()).filter(|e| !e.is_empty()).collect();
        for a in self.accounts()? {
            excluded.insert(a.email.trim().to_ascii_lowercase());
            for alias in a.aliases {
                excluded.insert(alias.trim().to_ascii_lowercase());
            }
        }
        let domain_set: HashSet<String> =
            domains.iter().map(|d| d.trim().trim_start_matches('@').to_ascii_lowercase()).filter(|d| !d.is_empty()).collect();

        let mut st = self.conn.prepare(
            "WITH raw_candidates(email, name, date, is_sent) AS (
                SELECT lower(trim(m.from_email)), NULLIF(trim(COALESCE(m.from_name, '')), ''), m.date, 1
                FROM messages m
                JOIN mailboxes mb ON mb.id = m.mailbox_id
                WHERE m.account_id = ?1 AND m.hidden_by IS NULL AND mb.role = 'sent'
                  AND m.from_email IS NOT NULL AND trim(m.from_email) <> ''
                UNION ALL
                SELECT lower(trim(json_extract(j.value, '$.email'))),
                       NULLIF(trim(COALESCE(json_extract(j.value, '$.name'), '')), ''),
                       m.date, 0
                FROM messages m
                JOIN mailboxes mb ON mb.id = m.mailbox_id
                JOIN json_each(m.to_json) j
                WHERE m.account_id = ?1 AND m.hidden_by IS NULL AND mb.role IN ('inbox', 'sent')
                  AND json_extract(j.value, '$.email') IS NOT NULL
                UNION ALL
                SELECT lower(trim(json_extract(j.value, '$.email'))),
                       NULLIF(trim(COALESCE(json_extract(j.value, '$.name'), '')), ''),
                       m.date, 0
                FROM messages m
                JOIN mailboxes mb ON mb.id = m.mailbox_id
                JOIN json_each(m.cc_json) j
                WHERE m.account_id = ?1 AND m.hidden_by IS NULL AND mb.role IN ('inbox', 'sent')
                  AND json_extract(j.value, '$.email') IS NOT NULL
                UNION ALL
                SELECT lower(trim(m.from_email)), NULLIF(trim(COALESCE(m.from_name, '')), ''), m.date, 0
                FROM messages m
                JOIN mailboxes mb ON mb.id = m.mailbox_id
                WHERE m.account_id = ?1 AND m.hidden_by IS NULL AND mb.role = 'inbox'
                  AND m.from_email IS NOT NULL AND trim(m.from_email) <> ''
            )
            SELECT email, MAX(name), COUNT(*), MAX(date), SUM(is_sent)
            FROM raw_candidates
            WHERE email <> '' AND instr(email, '@') > 1
            GROUP BY email",
        )?;

        let mut out = Vec::new();
        let rows = st.query_map([parent.as_str()], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, i64>(2)?, r.get::<_, i64>(3)?, r.get::<_, i64>(4)?))
        })?;

        for row in rows {
            let (email, name, count, last_seen, sent_count) = row?;
            if excluded.contains(&email) {
                continue;
            }
            let Some((local, domain)) = email.split_once('@') else { continue };
            if local.is_empty() || domain.is_empty() || domain.contains('@') {
                continue;
            }
            if !domain_set.is_empty() && !domain_set.contains(domain) {
                continue;
            }
            if is_excluded_candidate_local(local) {
                continue;
            }
            let sent_count = sent_count.max(0) as u32;
            let count = count.max(0) as u32;
            if sent_count == 0 && !is_role_local(local) {
                continue;
            }
            let reason = if sent_count > 0 { CandidateReason::SentAs } else { CandidateReason::RoleAddress };
            out.push(SharedCandidate { email, name, count, sent_count, last_seen, reason });
        }

        let max_seen = out.iter().map(|c| c.last_seen).max().unwrap_or(0);
        let score = |c: &SharedCandidate| -> f64 {
            let age_days = ((max_seen - c.last_seen).max(0) as f64) / 86_400.0;
            let recency = 1.0 / (1.0 + age_days / 90.0);
            (c.count as f64) * recency
        };
        out.sort_by(|a, b| {
            score(b)
                .total_cmp(&score(a))
                .then_with(|| (b.reason == CandidateReason::SentAs).cmp(&(a.reason == CandidateReason::SentAs)))
                .then_with(|| b.last_seen.cmp(&a.last_seen))
                .then_with(|| a.email.cmp(&b.email))
        });
        Ok(out)
    }

    /// Persists the account display order (Settings -> Accounts drag-to-reorder).
    pub fn reorder_accounts(&mut self, ids: &[AccountId]) -> Result<()> {
        let tx = self.conn.transaction()?;
        for (pos, id) in ids.iter().enumerate() {
            tx.execute("UPDATE accounts SET position = ?1 WHERE id = ?2", params![pos as i64, id.as_str()])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Reads the device-local push/doorbell state and last-checked unix timestamp for `id`.
    pub fn account_push_state(&self, id: &AccountId) -> Result<(Option<pm_core::PushState>, Option<i64>)> {
        let row: Option<(Option<String>, Option<i64>)> = self
            .conn
            .query_row("SELECT push_state, push_checked_at FROM accounts WHERE id = ?1", [id.as_str()], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        Ok(match row {
            Some((state, checked_at)) => (state.as_deref().and_then(pm_core::PushState::parse_db), checked_at),
            None => (None, None),
        })
    }

    /// Persists the device-local push/doorbell state for `id` (never synced to the vault).
    pub fn set_account_push_state(&self, id: &AccountId, state: Option<&pm_core::PushState>, checked_at: Option<i64>) -> Result<()> {
        let state_str = state.map(pm_core::PushState::as_db_str);
        self.conn.execute(
            "UPDATE accounts SET push_state = ?1, push_checked_at = ?2 WHERE id = ?3",
            params![state_str, checked_at, id.as_str()],
        )?;
        Ok(())
    }

    /// Loads every account's device-local push/doorbell state and last-checked timestamp.
    pub fn all_push_states(&self) -> Result<HashMap<AccountId, (pm_core::PushState, Option<i64>)>> {
        let mut st = self.conn.prepare("SELECT id, push_state, push_checked_at FROM accounts WHERE push_state IS NOT NULL")?;
        let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<i64>>(2)?)))?;
        let mut out = HashMap::new();
        for row in rows {
            let (id, raw, checked_at) = row?;
            if let Some(state) = pm_core::PushState::parse_db(&raw) {
                out.insert(AccountId::new(id), (state, checked_at));
            }
        }
        Ok(out)
    }

    /// Summary metrics for an account: `(stored_messages, local_bytes, last_synced_at)`.
    pub fn account_stats(&self, id: &AccountId) -> Result<(u64, u64, Option<i64>)> {
        let (count, bytes): (i64, i64) = self.conn.query_row(
            "SELECT COUNT(*), COALESCE(SUM(size), 0) FROM messages WHERE account_id = ?1 AND hidden_by IS NULL",
            [id.as_str()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let synced_at: Option<i64> =
            self.conn.query_row("SELECT MAX(synced_at) FROM mailboxes WHERE account_id = ?1", [id.as_str()], |r| r.get(0))?;
        Ok((count.max(0) as u64, bytes.max(0) as u64, synced_at))
    }

    /// Disk usage under `data_dir`: SQLite DB, cached `bodies/`, and WAL/SHM metadata.
    pub fn storage_stats(&self, data_dir: &Path) -> StorageStats {
        let file_len = |p: PathBuf| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
        let index_bytes = file_len(data_dir.join("penmail.db"));
        let mut files_bytes = 0u64;
        if let Ok(entries) = std::fs::read_dir(data_dir.join("bodies")) {
            for entry in entries.flatten() {
                if let Ok(md) = entry.metadata()
                    && md.is_file()
                {
                    files_bytes = files_bytes.saturating_add(md.len());
                }
            }
        }
        let meta_bytes = file_len(data_dir.join("penmail.db-wal")).saturating_add(file_len(data_dir.join("penmail.db-shm")));
        StorageStats { index_bytes, files_bytes, meta_bytes }
    }

    /// Truncates the WAL and runs SQLite `VACUUM` to reclaim unused pages.
    pub fn compact(&self) -> Result<()> {
        self.conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE); VACUUM;")?;
        Ok(())
    }

    /// All non-hidden inbox messages for one account, newest first (for retroactive rule runs).
    pub fn inbox_messages_for_account(&self, account: &AccountId) -> Result<Vec<MessageMeta>> {
        let mut st = self.conn.prepare(&format!(
            "SELECT {MSG_COLS} FROM messages m
             JOIN mailboxes b ON b.id = m.mailbox_id
             WHERE m.account_id = ?1 AND b.role = 'inbox' AND m.hidden_by IS NULL
             ORDER BY m.date DESC"
        ))?;
        Ok(st.query_map([account.as_str()], message_row)?.collect::<Result<_, _>>()?)
    }

    /// Removes every `kv` entry starting with `prefix`.
    pub fn delete_kv_prefix(&self, prefix: &str) -> Result<()> {
        self.conn.execute("DELETE FROM kv WHERE substr(key, 1, length(?1)) = ?1", [prefix])?;
        Ok(())
    }

    /// The next unused account hue (0..8).
    pub fn next_account_color(&self) -> Result<u8> {
        let used: Vec<u8> = self.accounts()?.iter().map(|a| a.color).collect();
        Ok((0..8u8).find(|c| !used.contains(c)).unwrap_or((used.len() % 8) as u8))
    }

    // ───────────────────────────── mailboxes ─────────────────────────────

    /// Inserts or updates a mailbox, keeping its sync state.
    pub fn upsert_mailbox(&self, m: &Mailbox) -> Result<()> {
        let prev_role: Option<String> =
            self.conn.query_row("SELECT role FROM mailboxes WHERE id = ?1", [m.id.as_str()], |r| r.get(0)).optional()?;
        self.conn.execute(
            "INSERT INTO mailboxes (id, account_id, remote_name, name, role, uid_validity, unread, total)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(id) DO UPDATE SET name = ?4, role = ?5, unread = ?7, total = ?8",
            params![m.id.as_str(), m.account.as_str(), m.remote_name, m.name, m.role.as_str(), m.uid_validity, m.unread, m.total],
        )?;
        if prev_role.as_deref().is_some_and(|r| r != m.role.as_str()) {
            views::rebuild_needs_reply_conn(&self.conn)?;
        }
        Ok(())
    }

    pub fn mailboxes(&self, account: &AccountId) -> Result<Vec<Mailbox>> {
        let mut st = self.conn.prepare(
            "SELECT id, account_id, remote_name, name, role, uid_validity, unread, total FROM mailboxes
             WHERE account_id = ?1
             ORDER BY CASE role WHEN 'inbox' THEN 0 WHEN 'drafts' THEN 1 WHEN 'sent' THEN 2 WHEN 'archive' THEN 3
                               WHEN 'junk' THEN 5 WHEN 'trash' THEN 6 WHEN 'other' THEN 7 ELSE 4 END, remote_name",
        )?;
        let rows = st.query_map([account.as_str()], mailbox_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn mailbox_by_role(&self, account: &AccountId, role: MailboxRole) -> Result<Option<Mailbox>> {
        Ok(self
            .conn
            .query_row(
                "SELECT id, account_id, remote_name, name, role, uid_validity, unread, total FROM mailboxes
                 WHERE account_id = ?1 AND role = ?2 LIMIT 1",
                params![account.as_str(), role.as_str()],
                mailbox_row,
            )
            .optional()?)
    }

    /// Deletes mailboxes of `account` the server no longer lists.
    pub fn retain_mailboxes(&self, account: &AccountId, keep: &[MailboxId]) -> Result<usize> {
        let existing = self.mailboxes(account)?;
        let mut n = 0;
        for m in existing.iter().filter(|m| !keep.contains(&m.id)) {
            n += self.conn.execute("DELETE FROM mailboxes WHERE id = ?1", [m.id.as_str()])?;
        }
        if n > 0 {
            views::rebuild_needs_reply_conn(&self.conn)?;
        }
        Ok(n)
    }

    pub fn sync_state(&self, mailbox: &MailboxId) -> Result<SyncState> {
        Ok(self
            .conn
            .query_row("SELECT uid_validity, uid_next, highest_modseq FROM mailboxes WHERE id = ?1", [mailbox.as_str()], |r| {
                Ok(SyncState {
                    uid_validity: r.get(0)?,
                    uid_next: r.get(1)?,
                    highest_modseq: r.get::<_, Option<i64>>(2)?.map(|v| v as u64),
                })
            })
            .optional()?
            .unwrap_or_default())
    }

    /// Records sync progress. A new UIDVALIDITY drops every message stored under the old one.
    pub fn set_sync_state(&self, mailbox: &MailboxId, s: SyncState) -> Result<()> {
        let old = self.sync_state(mailbox)?;
        let reset = old.uid_validity.is_some() && old.uid_validity != s.uid_validity;
        if reset {
            self.conn.execute("DELETE FROM messages WHERE mailbox_id = ?1", [mailbox.as_str()])?;
        }
        self.conn.execute(
            "UPDATE mailboxes SET uid_validity = ?2, uid_next = ?3, highest_modseq = ?4, synced_at = strftime('%s','now') WHERE id = ?1",
            params![mailbox.as_str(), s.uid_validity, s.uid_next, s.highest_modseq.map(|v| v as i64)],
        )?;
        if reset {
            views::rebuild_needs_reply_conn(&self.conn)?;
        }
        Ok(())
    }

    /// Records what the server reported for coverage: its message count and whether backfill
    /// has reached the oldest message.
    pub fn set_server_total(&self, mailbox: &MailboxId, total: u32) -> Result<()> {
        self.conn.execute("UPDATE mailboxes SET server_total = ?2 WHERE id = ?1", params![mailbox.as_str(), total])?;
        Ok(())
    }

    pub fn set_backfill_done(&self, mailbox: &MailboxId, done: bool) -> Result<()> {
        self.conn.execute("UPDATE mailboxes SET backfill_done = ?2 WHERE id = ?1", params![mailbox.as_str(), done])?;
        Ok(())
    }

    /// A provider's delta token for a mailbox (Graph deltaLink).
    pub fn sync_token(&self, mailbox: &MailboxId) -> Result<Option<String>> {
        Ok(self.conn.query_row("SELECT sync_token FROM mailboxes WHERE id = ?1", [mailbox.as_str()], |r| r.get(0)).optional()?.flatten())
    }

    pub fn set_sync_token(&self, mailbox: &MailboxId, token: Option<&str>) -> Result<()> {
        self.conn.execute(
            "UPDATE mailboxes SET sync_token = ?2, synced_at = strftime('%s','now') WHERE id = ?1",
            params![mailbox.as_str(), token],
        )?;
        Ok(())
    }

    /// Coverage of one mailbox.
    pub fn coverage(&self, mailbox: &MailboxId) -> Result<Coverage> {
        Ok(self
            .conn
            .prepare_cached(
                "SELECT COALESCE(c.total_count, 0), mb.server_total, mb.backfill_done
                 FROM mailboxes mb
                 LEFT JOIN mailbox_counts c ON c.mailbox_id = mb.id
                 WHERE mb.id = ?1",
            )?
            .query_row([mailbox.as_str()], |r| Ok(Coverage { stored: r.get(0)?, server: r.get(1)?, complete: r.get(2)? }))
            .optional()?
            .unwrap_or_default())
    }

    /// Coverage of every mailbox with `role` (inboxes, say) across accounts.
    pub fn coverage_by_role(&self, role: MailboxRole) -> Result<Coverage> {
        let mut st = self.conn.prepare_cached(
            "SELECT COALESCE(c.total_count, 0), mb.server_total, mb.backfill_done
             FROM mailboxes mb
             LEFT JOIN mailbox_counts c ON c.mailbox_id = mb.id
             WHERE mb.role = ?1",
        )?;
        let rows = st.query_map([role.as_str()], |r| Ok(Coverage { stored: r.get(0)?, server: r.get(1)?, complete: r.get(2)? }))?;
        let mut c = Coverage { complete: true, ..Coverage::default() };
        for row in rows {
            c = c.combine(row?);
        }
        Ok(c)
    }

    /// The date of the oldest stored message of a mailbox.
    pub fn oldest_date(&self, mailbox: &MailboxId) -> Result<Option<i64>> {
        Ok(self.conn.query_row("SELECT MIN(date) FROM messages WHERE mailbox_id = ?1", [mailbox.as_str()], |r| r.get(0))?)
    }

    /// The provider id of the oldest stored message of a mailbox.
    pub fn oldest_remote_id(&self, mailbox: &MailboxId) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT remote_id FROM messages WHERE mailbox_id = ?1 AND remote_id IS NOT NULL ORDER BY date ASC, rowid ASC LIMIT 1",
                [mailbox.as_str()],
                |r| r.get(0),
            )
            .optional()?
            .flatten())
    }

    /// The lowest stored UID of a mailbox (where backfill continues from).
    pub fn lowest_uid(&self, mailbox: &MailboxId) -> Result<Option<u32>> {
        Ok(self.conn.query_row("SELECT MIN(uid) FROM messages WHERE mailbox_id = ?1 AND uid > 0", [mailbox.as_str()], |r| r.get(0))?)
    }

    /// Applies flag changes reported by the server, by UID. A flag with a pending local op
    /// keeps its local value (as in [`Store::upsert_messages`]).
    pub fn update_flags(&mut self, mailbox: &MailboxId, changes: &[(u32, Flags)]) -> Result<usize> {
        let tx = self.conn.transaction()?;
        let mut n = 0;
        let mut affected = Vec::new();
        for (uid, server) in changes {
            let row: Option<(String, i64, String, Option<String>)> = tx
                .prepare_cached("SELECT id, flags, thread_id, in_reply_to FROM messages WHERE mailbox_id = ?1 AND uid = ?2")?
                .query_row(params![mailbox.as_str(), uid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
                .optional()?;
            let Some((id, local, thread_id, irt)) = row else { continue };
            let local = Flags::from_bits(local);
            let mut f = *server;
            let kinds: Vec<String> = {
                let mut st =
                    tx.prepare_cached("SELECT DISTINCT kind FROM ops WHERE message_id = ?1 AND state IN ('pending', 'running')")?;
                st.query_map([&id], |r| r.get(0))?.collect::<Result<_, _>>()?
            };
            for k in kinds {
                match k.as_str() {
                    "seen" => f.seen = local.seen,
                    "flagged" => f.flagged = local.flagged,
                    _ => {}
                }
            }
            if f != local {
                n += tx.prepare_cached("UPDATE messages SET flags = ?2 WHERE id = ?1")?.execute(params![id, f.bits()])?;
                if f.answered != local.answered || f.draft != local.draft || f.deleted != local.deleted {
                    affected.push(ThreadId::new(thread_id));
                    if f.deleted != local.deleted
                        && let Some(irt) = irt.as_deref()
                    {
                        affected.extend(views::threads_for_header_id_conn(&tx, irt)?);
                    }
                }
            }
        }
        if !affected.is_empty() {
            views::refresh_needs_reply_threads_conn(&tx, &affected)?;
        }
        tx.commit()?;
        Ok(n)
    }

    /// Deletes one stored message (with its cached body and cached attachments).
    pub fn delete_message(&self, id: &MessageId) -> Result<usize> {
        let meta: Option<(Option<String>, String, Option<String>)> = self
            .conn
            .query_row("SELECT body_path, thread_id, in_reply_to FROM messages WHERE id = ?1", [id.as_str()], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .optional()?;
        let att_paths: Vec<String> = {
            let mut st = self.conn.prepare("SELECT cache_path FROM attachments WHERE message_id = ?1 AND cache_path IS NOT NULL")?;
            st.query_map([id.as_str()], |r| r.get(0))?.collect::<Result<_, _>>()?
        };
        let n = self.conn.execute("DELETE FROM messages WHERE id = ?1", [id.as_str()])?;
        if n > 0
            && let Some((path, thread_id, irt)) = meta
        {
            let mut affected = vec![ThreadId::new(thread_id)];
            if let Some(irt) = irt.as_deref() {
                affected.extend(views::threads_for_header_id_conn(&self.conn, irt)?);
            }
            views::refresh_needs_reply_threads_conn(&self.conn, &affected)?;
            if let Some(dir) = &self.bodies {
                if let Some(p) = path {
                    let _ = std::fs::remove_file(dir.join(p));
                }
                for p in att_paths {
                    let _ = std::fs::remove_file(dir.join(p));
                }
            }
        }
        Ok(n)
    }

    /// Drops messages the server expunged (QRESYNC VANISHED, or missing from a UID search).
    pub fn remove_uids(&self, mailbox: &MailboxId, uids: &[u32]) -> Result<usize> {
        let mut n = 0;
        let mut affected = Vec::new();
        for uid in uids {
            let info: Option<(String, Option<String>)> = self
                .conn
                .prepare_cached("SELECT thread_id, in_reply_to FROM messages WHERE mailbox_id = ?1 AND uid = ?2")?
                .query_row(params![mailbox.as_str(), uid], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()?;
            let del = self
                .conn
                .prepare_cached("DELETE FROM messages WHERE mailbox_id = ?1 AND uid = ?2")?
                .execute(params![mailbox.as_str(), uid])?;
            n += del;
            if del > 0
                && let Some((tid, irt)) = info
            {
                affected.push(ThreadId::new(tid));
                if let Some(irt) = irt.as_deref() {
                    affected.extend(views::threads_for_header_id_conn(&self.conn, irt)?);
                }
            }
        }
        if !affected.is_empty() {
            views::refresh_needs_reply_threads_conn(&self.conn, &affected)?;
        }
        Ok(n)
    }

    /// Recounts a mailbox's unread and total from stored messages.
    pub fn recount(&self, mailbox: &MailboxId) -> Result<()> {
        self.conn
            .prepare_cached(
                "UPDATE mailboxes SET
               total  = COALESCE((SELECT total_count FROM mailbox_counts WHERE mailbox_id = ?1), 0),
               unread = COALESCE((SELECT unread_live FROM mailbox_counts WHERE mailbox_id = ?1), 0)
             WHERE id = ?1",
            )?
            .execute([mailbox.as_str()])?;
        Ok(())
    }

    // ───────────────────────────── messages ─────────────────────────────

    /// Inserts or updates messages in one transaction. Threads are resolved here: a message
    /// joins the thread of any stored message it references, else starts its own.
    ///
    /// The server's flags win, except for a flag the person changed here that hasn't reached the
    /// server yet (a pending or running op): that one keeps its local value until the op lands.
    pub fn upsert_messages(&mut self, msgs: &mut [MessageMeta]) -> Result<()> {
        if msgs.is_empty() {
            return Ok(());
        }
        let tx = self.conn.transaction()?;
        let own = views::own_emails_conn(&tx)?;
        let acct_emails: HashMap<String, String> = {
            let mut st = tx.prepare_cached("SELECT id, email FROM accounts")?;
            st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?.collect::<rusqlite::Result<_>>()?
        };

        struct ContactDelta {
            name: Option<String>,
            last_seen: i64,
            msg_count: i64,
            hours: [u32; 24],
            has_hours: bool,
        }
        let mut contact_deltas: HashMap<(String, String), ContactDelta> = HashMap::new();
        let mut add_contact = |acct: &AccountId, addr: &Address, date: i64, record_hour: bool| {
            let email = addr.email.trim().to_ascii_lowercase();
            if email.is_empty() || !email.contains('@') {
                return;
            }
            let name = addr.name.as_deref().map(str::trim).filter(|n| !n.is_empty());
            let entry = contact_deltas.entry((acct.as_str().to_owned(), email)).or_insert_with(|| ContactDelta {
                name: None,
                last_seen: date,
                msg_count: 0,
                hours: [0; 24],
                has_hours: false,
            });
            if let Some(n) = name {
                entry.name = Some(n.to_owned());
            }
            entry.last_seen = entry.last_seen.max(date);
            entry.msg_count += 1;
            if record_hour && date > 0 {
                let hour = (date.rem_euclid(86_400) / 3600) as usize;
                entry.hours[hour] = entry.hours[hour].saturating_add(1);
                entry.has_hours = true;
            }
        };

        let mut affected_threads: Vec<ThreadId> = Vec::with_capacity(msgs.len());
        {
            let mut st_existing = tx.prepare_cached("SELECT flags, thread_id FROM messages WHERE id = ?1")?;
            let mut st_ops =
                tx.prepare_cached("SELECT DISTINCT kind FROM ops WHERE message_id = ?1 AND state IN ('pending', 'running')")?;
            let mut st_insert = tx.prepare_cached(
                "INSERT INTO messages (id, account_id, mailbox_id, uid, remote_id, message_id, in_reply_to, refs, thread_id,
                    from_name, from_email, to_json, cc_json, subject, snippet, date, flags, size, has_attachments)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)
                 ON CONFLICT(id) DO UPDATE SET flags = ?17, snippet = CASE WHEN ?15 <> '' THEN ?15 ELSE snippet END",
            )?;
            let mut st_ref = tx.prepare_cached("INSERT OR IGNORE INTO message_refs (account_id, ref, message_id) VALUES (?1, ?2, ?3)")?;
            let mut st_view = tx.prepare_cached(
                "INSERT INTO message_views (message_id, bits) VALUES (?1, ?2)
                 ON CONFLICT(message_id) DO UPDATE SET bits = excluded.bits",
            )?;
            let mut st_reply = tx.prepare_cached("INSERT OR IGNORE INTO own_replies (norm_irt, message_id) VALUES (?1, ?2)")?;

            for m in msgs.iter_mut() {
                let existing: Option<(i64, String)> = st_existing.query_row([m.id.as_str()], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
                let is_update = existing.is_some();
                if let Some((local_bits, existing_thread)) = existing {
                    m.thread = ThreadId::new(existing_thread);
                    let local = Flags::from_bits(local_bits);
                    let kinds: Vec<String> = st_ops.query_map([m.id.as_str()], |r| r.get(0))?.collect::<Result<_, _>>()?;
                    for k in kinds {
                        match k.as_str() {
                            "seen" => m.flags.seen = local.seen,
                            "flagged" => m.flags.flagged = local.flagged,
                            _ => {}
                        }
                    }
                } else {
                    m.thread = resolve_thread(&tx, m)?;
                }
                let refs_json = if m.references.is_empty() { "[]".to_owned() } else { serde_json::to_string(&m.references)? };
                let to_json = if m.to.is_empty() { "[]".to_owned() } else { serde_json::to_string(&m.to)? };
                let cc_json = if m.cc.is_empty() { "[]".to_owned() } else { serde_json::to_string(&m.cc)? };
                st_insert.execute(params![
                    m.id.as_str(),
                    m.account.as_str(),
                    m.mailbox.as_str(),
                    m.uid,
                    m.remote_id,
                    m.message_id,
                    m.in_reply_to,
                    refs_json,
                    m.thread.as_str(),
                    m.from.as_ref().and_then(|a| a.name.as_deref()),
                    m.from.as_ref().map(|a| a.email.as_str()),
                    to_json,
                    cc_json,
                    m.subject,
                    m.snippet,
                    m.date,
                    m.flags.bits(),
                    m.size,
                    m.has_attachments,
                ])?;

                if !is_update {
                    for r in &m.references {
                        if !r.is_empty() {
                            st_ref.execute(params![m.account.as_str(), r.as_str(), m.id.as_str()])?;
                        }
                    }
                }

                let acct_email = acct_emails.get(m.account.as_str()).map(String::as_str).unwrap_or("");
                if !is_update || !m.snippet.is_empty() {
                    let bits = views::classify_message_meta(m, acct_email, &own);
                    if bits != 0 || is_update {
                        st_view.execute(params![m.id.as_str(), bits])?;
                    }
                    if (bits & views::VIEW_FROM_OWN) != 0
                        && let Some(irt) = m.in_reply_to.as_deref()
                    {
                        if !is_update {
                            let norm = views::normalize_msg_id(irt);
                            if !norm.is_empty() {
                                st_reply.execute(params![norm, m.id.as_str()])?;
                            }
                        }
                        affected_threads.extend(views::threads_for_header_id_conn(&tx, irt)?);
                    }
                } else if let Some(irt) = m.in_reply_to.as_deref() {
                    affected_threads.extend(views::threads_for_header_id_conn(&tx, irt)?);
                }

                affected_threads.push(m.thread.clone());
                if let Some(from) = &m.from {
                    add_contact(&m.account, from, m.date, true);
                }
                for addr in m.to.iter().chain(&m.cc) {
                    add_contact(&m.account, addr, m.date, false);
                }
            }
        }

        // Flush aggregated contact deltas (O(distinct contacts in batch) instead of O(recipients)).
        if !contact_deltas.is_empty() {
            let mut st_get = tx.prepare_cached("SELECT hour_hist FROM contacts WHERE account_id = ?1 AND email = ?2")?;
            let mut st_put = tx.prepare_cached(
                "INSERT INTO contacts (account_id, email, name, last_seen, msg_count, hour_hist)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(account_id, email) DO UPDATE SET
                     name = COALESCE(?3, contacts.name),
                     last_seen = MAX(contacts.last_seen, ?4),
                     msg_count = contacts.msg_count + ?5,
                     hour_hist = ?6",
            )?;
            for ((acct_id, email), delta) in contact_deltas {
                let existing_hist: Option<String> = st_get.query_row(params![&acct_id, &email], |r| r.get(0)).optional()?;
                let hist_json = if delta.has_hours {
                    let mut hist = existing_hist.as_deref().and_then(|s| serde_json::from_str::<Vec<u32>>(s).ok()).unwrap_or_default();
                    if hist.len() < 24 {
                        hist.resize(24, 0);
                    }
                    for (slot, add) in hist.iter_mut().zip(delta.hours.iter()) {
                        *slot = slot.saturating_add(*add);
                    }
                    serde_json::to_string(&hist)?
                } else {
                    existing_hist.unwrap_or_else(|| "[]".into())
                };
                st_put.execute(params![acct_id, email, delta.name.as_deref(), delta.last_seen, delta.msg_count, hist_json])?;
            }
        }

        views::refresh_needs_reply_threads_conn(&tx, &affected_threads)?;
        tx.commit()?;
        Ok(())
    }

    pub fn set_flags(&self, id: &MessageId, flags: Flags) -> Result<()> {
        let info: Option<(String, Option<String>)> = self
            .conn
            .prepare_cached("SELECT thread_id, in_reply_to FROM messages WHERE id = ?1")?
            .query_row([id.as_str()], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        self.conn.prepare_cached("UPDATE messages SET flags = ?2 WHERE id = ?1")?.execute(params![id.as_str(), flags.bits()])?;
        if let Some((tid, irt)) = info {
            let mut affected = vec![ThreadId::new(tid)];
            if let Some(irt) = irt.as_deref() {
                affected.extend(views::threads_for_header_id_conn(&self.conn, irt)?);
            }
            views::refresh_needs_reply_threads_conn(&self.conn, &affected)?;
        }
        Ok(())
    }

    /// Deletes stored messages of `mailbox` whose UIDs aren't in `keep` (expunged on the server).
    pub fn retain_uids(&self, mailbox: &MailboxId, keep: &[u32]) -> Result<usize> {
        let mut st = self.conn.prepare("SELECT id, uid, thread_id, in_reply_to FROM messages WHERE mailbox_id = ?1 AND uid > 0")?;
        let stored: Vec<(String, u32, String, Option<String>)> =
            st.query_map([mailbox.as_str()], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect::<Result<_, _>>()?;
        let mut n = 0;
        let mut affected = Vec::new();
        for (id, uid, tid, irt) in stored {
            if !keep.contains(&uid) {
                let del = self.conn.prepare_cached("DELETE FROM messages WHERE id = ?1")?.execute([id])?;
                n += del;
                if del > 0 {
                    affected.push(ThreadId::new(tid));
                    if let Some(irt) = irt.as_deref() {
                        affected.extend(views::threads_for_header_id_conn(&self.conn, irt)?);
                    }
                }
            }
        }
        if !affected.is_empty() {
            views::refresh_needs_reply_threads_conn(&self.conn, &affected)?;
        }
        Ok(n)
    }

    /// Every stored UID of a mailbox, hidden ones included.
    pub fn uids(&self, mailbox: &MailboxId) -> Result<Vec<u32>> {
        let mut st = self.conn.prepare("SELECT uid FROM messages WHERE mailbox_id = ?1 AND uid > 0")?;
        Ok(st.query_map([mailbox.as_str()], |r| r.get(0))?.collect::<Result<_, _>>()?)
    }

    /// Subset of `ids` already present in the `messages` table (hidden rows included).
    pub fn existing_ids(&self, ids: &[MessageId]) -> Result<std::collections::HashSet<MessageId>> {
        let mut found = std::collections::HashSet::new();
        if ids.is_empty() {
            return Ok(found);
        }
        // Chunk below SQLite's bind parameter limit (999) for large deltas.
        for chunk in ids.chunks(500) {
            let placeholders = std::iter::repeat_n("?", chunk.len()).collect::<Vec<_>>().join(",");
            let sql = format!("SELECT id FROM messages WHERE id IN ({placeholders})");
            let mut st = self.conn.prepare(&sql)?;
            let params = rusqlite::params_from_iter(chunk.iter().map(MessageId::as_str));
            for row in st.query_map(params, |r| r.get::<_, String>(0))? {
                found.insert(MessageId::new(row?));
            }
        }
        Ok(found)
    }

    pub fn message(&self, id: &MessageId) -> Result<MessageMeta> {
        self.conn
            .query_row(&format!("SELECT {MSG_COLS} FROM messages m WHERE m.id = ?1"), [id.as_str()], message_row)
            .optional()?
            .ok_or_else(|| Error::NotFound(format!("message {id}")))
    }

    /// The newest messages for a list, newest first.
    pub fn list(&self, filter: &ListFilter, limit: usize) -> Result<Vec<ListItem>> {
        if matches!(filter, ListFilter::NeedsReply) {
            return self.list_needs_reply(limit);
        }
        if let ListFilter::SmartView(sv) = filter {
            return self.list_smart_view(*sv, limit);
        }
        if matches!(filter, ListFilter::Snoozed) {
            return Ok(self.list_snoozed(limit)?.into_iter().map(|e| e.item).collect());
        }
        const AWAKE: &str =
            "NOT EXISTS (SELECT 1 FROM snoozes z WHERE z.account_id = m.account_id AND z.key = coalesce(m.message_id, m.id))";
        let inbox = format!("mb.role = 'inbox' AND {AWAKE}");
        let inbox_acct = format!("{inbox} AND m.account_id = ?2");
        let (cond, arg): (&str, String) = match filter {
            ListFilter::AllInboxes => (&inbox, String::new()),
            ListFilter::Starred => ("(m.flags & 2) != 0", String::new()),
            ListFilter::AccountInbox(a) => (&inbox_acct, a.to_string()),
            ListFilter::Mailbox(id) => ("m.mailbox_id = ?2", id.to_string()),
            ListFilter::Role(r) => ("mb.role = ?2", r.as_str().to_owned()),
            ListFilter::Snoozed | ListFilter::NeedsReply | ListFilter::SmartView(_) => unreachable!(),
        };
        let sql = format!(
            "SELECT {MSG_COLS}, a.color, a.email,
                    (SELECT COUNT(*) FROM messages t WHERE t.thread_id = m.thread_id)
             FROM messages m JOIN mailboxes mb ON mb.id = m.mailbox_id JOIN accounts a ON a.id = m.account_id
             WHERE {cond} AND (m.flags & 16) = 0 AND m.hidden_by IS NULL
             ORDER BY m.date DESC LIMIT ?1"
        );
        let mut st = self.conn.prepare_cached(&sql)?;
        let map = |r: &Row<'_>| {
            Ok(ListItem {
                meta: message_row(r)?,
                account_color: r.get(MSG_N)?,
                account_email: r.get(MSG_N + 1)?,
                thread_count: r.get(MSG_N + 2)?,
            })
        };
        let rows = if arg.is_empty() { st.query_map(params![limit as i64], map)? } else { st.query_map(params![limit as i64, arg], map)? };
        Ok(rows.collect::<Result<_, _>>()?)
    }

    fn list_subfilter_sql(filter: &ListFilter, sub: &ListSubfilter, first_param: usize, args: &mut Vec<String>) -> (String, &'static str) {
        const AWAKE: &str =
            "NOT EXISTS (SELECT 1 FROM snoozes z WHERE z.account_id = m.account_id AND z.key = coalesce(m.message_id, m.id))";
        let mut conds: Vec<String> = vec!["(m.flags & 16) = 0".into(), "m.hidden_by IS NULL".into()];
        let push_arg = |v: String, args: &mut Vec<String>| {
            args.push(v);
            format!("?{}", first_param + args.len() - 1)
        };
        match filter {
            ListFilter::AllInboxes => {
                conds.push(format!("mb.role = 'inbox' AND {AWAKE}"));
            }
            ListFilter::Starred => {
                conds.push("(m.flags & 2) != 0".into());
            }
            ListFilter::Snoozed => {
                conds.push(
                    "EXISTS (SELECT 1 FROM snoozes z WHERE z.account_id = m.account_id AND z.key = coalesce(m.message_id, m.id))".into(),
                );
            }
            ListFilter::AccountInbox(a) => {
                let p = push_arg(a.to_string(), args);
                conds.push(format!("mb.role = 'inbox' AND {AWAKE} AND m.account_id = {p}"));
            }
            ListFilter::Mailbox(id) => {
                let p = push_arg(id.to_string(), args);
                conds.push(format!("m.mailbox_id = {p}"));
            }
            ListFilter::Role(r) => {
                let p = push_arg(r.as_str().to_owned(), args);
                conds.push(format!("mb.role = {p}"));
            }
            ListFilter::NeedsReply | ListFilter::SmartView(_) => {}
        }
        if sub.unread_only {
            conds.push("(m.flags & 1) = 0".into());
        }
        if sub.attachments_only {
            conds.push("m.has_attachments = 1".into());
        }
        if !sub.accounts.is_empty() {
            let mut placeholders = Vec::with_capacity(sub.accounts.len());
            for a in &sub.accounts {
                placeholders.push(push_arg(a.to_string(), args));
            }
            conds.push(format!("m.account_id IN ({})", placeholders.join(", ")));
        }
        let order = match filter {
            ListFilter::Snoozed => {
                "(SELECT until FROM snoozes z WHERE z.account_id = m.account_id AND z.key = coalesce(m.message_id, m.id))"
            }
            _ => "m.date DESC",
        };
        (conds.join(" AND "), order)
    }

    fn snoozed_inbox_count(&self, unread_only: bool, account: Option<&str>, accounts: &[AccountId]) -> Result<i64> {
        let mut conds: Vec<String> = vec!["mb.role = 'inbox'".into(), "(m.flags & 16) = 0".into(), "m.hidden_by IS NULL".into()];
        let mut args: Vec<String> = Vec::new();
        if unread_only {
            conds.push("(m.flags & 1) = 0".into());
        }
        if let Some(a) = account {
            args.push(a.to_owned());
            conds.push(format!("m.account_id = ?{}", args.len()));
        }
        if !accounts.is_empty() {
            let mut ph = Vec::with_capacity(accounts.len());
            for a in accounts {
                args.push(a.to_string());
                ph.push(format!("?{}", args.len()));
            }
            conds.push(format!("m.account_id IN ({})", ph.join(", ")));
        }
        let w = conds.join(" AND ");
        let sql = format!(
            "SELECT
                (SELECT COUNT(*) FROM snoozes z
                 CROSS JOIN messages m ON m.account_id = z.account_id AND m.message_id = z.key
                 JOIN mailboxes mb ON mb.id = m.mailbox_id
                 WHERE {w})
              + (SELECT COUNT(*) FROM snoozes z
                 CROSS JOIN messages m ON m.id = z.key AND m.message_id IS NULL AND m.account_id = z.account_id
                 JOIN mailboxes mb ON mb.id = m.mailbox_id
                 WHERE {w})"
        );
        let params: Vec<&dyn rusqlite::ToSql> = args.iter().map(|s| s as &dyn rusqlite::ToSql).collect();
        Ok(self.conn.prepare_cached(&sql)?.query_row(params.as_slice(), |r| r.get(0))?)
    }

    /// Total messages matching `filter` and `sub` without materialising rows (for query-based
    /// select-all and "Select all N in this folder").
    pub fn count_list(&self, filter: &ListFilter, sub: &ListSubfilter) -> Result<usize> {
        let is_default_sub = !sub.unread_only && !sub.attachments_only && sub.accounts.is_empty();
        match filter {
            ListFilter::NeedsReply => {
                if is_default_sub {
                    return Ok(self.needs_reply_count()? as usize);
                }
                let mut conds: Vec<String> = vec!["(m.flags & 16) = 0".into(), "m.hidden_by IS NULL".into()];
                let mut args = Vec::new();
                if sub.unread_only {
                    conds.push("(m.flags & 1) = 0".into());
                }
                if sub.attachments_only {
                    conds.push("m.has_attachments = 1".into());
                }
                if !sub.accounts.is_empty() {
                    let mut ph = Vec::with_capacity(sub.accounts.len());
                    for a in &sub.accounts {
                        args.push(a.to_string());
                        ph.push(format!("?{}", args.len()));
                    }
                    conds.push(format!("m.account_id IN ({})", ph.join(", ")));
                }
                let sql = format!(
                    "SELECT COUNT(*) FROM needs_reply_threads n
                     JOIN messages m ON m.id = n.message_id
                     WHERE {}",
                    conds.join(" AND ")
                );
                let params: Vec<&dyn rusqlite::ToSql> = args.iter().map(|s| s as &dyn rusqlite::ToSql).collect();
                let n: i64 = self.conn.prepare_cached(&sql)?.query_row(params.as_slice(), |r| r.get(0))?;
                return Ok(n.max(0) as usize);
            }
            ListFilter::SmartView(sv) => {
                if is_default_sub {
                    return Ok(self.smart_view_count(*sv)? as usize);
                }
                let bit = match sv {
                    SmartView::DeploysAlerts => views::VIEW_DEPLOYS,
                    SmartView::Receipts => views::VIEW_RECEIPTS,
                    SmartView::Customers => views::VIEW_CUSTOMERS,
                    SmartView::FollowUps => return Ok(0),
                };
                let mut args = Vec::new();
                let (where_sql, _) = Self::list_subfilter_sql(&ListFilter::AllInboxes, sub, 2, &mut args);
                let sql = format!(
                    "SELECT COUNT(*) FROM messages m
                     JOIN mailboxes mb ON mb.id = m.mailbox_id
                     JOIN message_views v ON v.message_id = m.id
                     WHERE {where_sql} AND (v.bits & ?1) != 0"
                );
                let mut params: Vec<&dyn rusqlite::ToSql> = vec![&bit];
                for a in &args {
                    params.push(a);
                }
                let n: i64 = self.conn.prepare_cached(&sql)?.query_row(params.as_slice(), |r| r.get(0))?;
                return Ok(n.max(0) as usize);
            }
            ListFilter::Snoozed if is_default_sub => {
                return Ok(self.snoozed_count()? as usize);
            }
            ListFilter::Starred if is_default_sub => {
                return Ok(self.starred_count()? as usize);
            }
            ListFilter::AllInboxes if !sub.attachments_only => {
                let col = if sub.unread_only { "c.unread_live" } else { "c.live_count" };
                let total: i64 = if sub.accounts.is_empty() {
                    self.conn
                        .prepare_cached(&format!(
                            "SELECT COALESCE(SUM({col}), 0) FROM mailbox_counts c JOIN mailboxes mb ON mb.id = c.mailbox_id WHERE mb.role = 'inbox'"
                        ))?
                        .query_row([], |r| r.get(0))?
                } else {
                    let mut args = Vec::with_capacity(sub.accounts.len());
                    let mut ph = Vec::with_capacity(sub.accounts.len());
                    for a in &sub.accounts {
                        args.push(a.to_string());
                        ph.push(format!("?{}", args.len()));
                    }
                    let sql = format!(
                        "SELECT COALESCE(SUM({col}), 0) FROM mailbox_counts c
                         JOIN mailboxes mb ON mb.id = c.mailbox_id
                         WHERE mb.role = 'inbox' AND mb.account_id IN ({})",
                        ph.join(", ")
                    );
                    let params: Vec<&dyn rusqlite::ToSql> = args.iter().map(|s| s as &dyn rusqlite::ToSql).collect();
                    self.conn.prepare_cached(&sql)?.query_row(params.as_slice(), |r| r.get(0))?
                };
                let snoozed = self.snoozed_inbox_count(sub.unread_only, None, &sub.accounts)?;
                return Ok((total - snoozed).max(0) as usize);
            }
            ListFilter::AccountInbox(acct) if !sub.attachments_only => {
                if !sub.accounts.is_empty() && !sub.accounts.contains(acct) {
                    return Ok(0);
                }
                let col = if sub.unread_only { "c.unread_live" } else { "c.live_count" };
                let total: i64 = self
                    .conn
                    .prepare_cached(&format!(
                        "SELECT COALESCE(SUM({col}), 0) FROM mailbox_counts c
                         JOIN mailboxes mb ON mb.id = c.mailbox_id
                         WHERE mb.role = 'inbox' AND mb.account_id = ?1"
                    ))?
                    .query_row([acct.as_str()], |r| r.get(0))?;
                let snoozed = self.snoozed_inbox_count(sub.unread_only, Some(acct.as_str()), &[])?;
                return Ok((total - snoozed).max(0) as usize);
            }
            ListFilter::Mailbox(mb_id) if !sub.attachments_only && sub.accounts.is_empty() => {
                let col = if sub.unread_only { "unread_live" } else { "live_count" };
                let n: i64 = self
                    .conn
                    .prepare_cached(&format!("SELECT COALESCE({col}, 0) FROM mailbox_counts WHERE mailbox_id = ?1"))?
                    .query_row([mb_id.as_str()], |r| r.get(0))
                    .optional()?
                    .unwrap_or(0);
                return Ok(n.max(0) as usize);
            }
            ListFilter::Role(role) if !sub.attachments_only && sub.accounts.is_empty() => {
                let col = if sub.unread_only { "c.unread_live" } else { "c.live_count" };
                let n: i64 = self
                    .conn
                    .prepare_cached(&format!(
                        "SELECT COALESCE(SUM({col}), 0) FROM mailbox_counts c
                         JOIN mailboxes mb ON mb.id = c.mailbox_id
                         WHERE mb.role = ?1"
                    ))?
                    .query_row([role.as_str()], |r| r.get(0))?;
                return Ok(n.max(0) as usize);
            }
            _ => {}
        }
        let mut args = Vec::new();
        let (where_sql, _) = Self::list_subfilter_sql(filter, sub, 1, &mut args);
        let sql = format!(
            "SELECT COUNT(*) FROM messages m JOIN mailboxes mb ON mb.id = m.mailbox_id JOIN accounts a ON a.id = m.account_id
             WHERE {where_sql}"
        );
        let params: Vec<&dyn rusqlite::ToSql> = args.iter().map(|s| s as &dyn rusqlite::ToSql).collect();
        let n: i64 = self.conn.prepare_cached(&sql)?.query_row(params.as_slice(), |r| r.get(0))?;
        Ok(n.max(0) as usize)
    }

    /// Fetches one page of message IDs matching `filter` and `sub`, for chunked bulk actions
    /// over large selections.
    pub fn list_ids(&self, filter: &ListFilter, sub: &ListSubfilter, offset: usize, limit: usize) -> Result<Vec<MessageId>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let lim = limit as i64;
        let off = offset as i64;
        if matches!(filter, ListFilter::NeedsReply) {
            let mut conds: Vec<String> = vec!["(m.flags & 16) = 0".into(), "m.hidden_by IS NULL".into()];
            let mut args = Vec::new();
            if sub.unread_only {
                conds.push("(m.flags & 1) = 0".into());
            }
            if sub.attachments_only {
                conds.push("m.has_attachments = 1".into());
            }
            if !sub.accounts.is_empty() {
                let mut ph = Vec::with_capacity(sub.accounts.len());
                for a in &sub.accounts {
                    args.push(a.to_string());
                    ph.push(format!("?{}", 2 + args.len()));
                }
                conds.push(format!("m.account_id IN ({})", ph.join(", ")));
            }
            let sql = format!(
                "SELECT m.id FROM needs_reply_threads n
                 JOIN messages m ON m.id = n.message_id
                 WHERE {}
                 ORDER BY n.date DESC LIMIT ?1 OFFSET ?2",
                conds.join(" AND ")
            );
            let mut params: Vec<&dyn rusqlite::ToSql> = vec![&lim, &off];
            for a in &args {
                params.push(a);
            }
            let mut st = self.conn.prepare_cached(&sql)?;
            let rows = st.query_map(params.as_slice(), |r| Ok(MessageId::new(r.get::<_, String>(0)?)))?;
            return Ok(rows.collect::<Result<_, _>>()?);
        }
        if let ListFilter::SmartView(sv) = filter {
            let bit = match sv {
                SmartView::DeploysAlerts => views::VIEW_DEPLOYS,
                SmartView::Receipts => views::VIEW_RECEIPTS,
                SmartView::Customers => views::VIEW_CUSTOMERS,
                SmartView::FollowUps => return Ok(Vec::new()),
            };
            let mut args = Vec::new();
            let (where_sql, _) = Self::list_subfilter_sql(&ListFilter::AllInboxes, sub, 4, &mut args);
            let sql = format!(
                "SELECT m.id FROM messages m
                 JOIN mailboxes mb ON mb.id = m.mailbox_id
                 JOIN message_views v ON v.message_id = m.id
                 WHERE {where_sql} AND (v.bits & ?3) != 0
                 ORDER BY m.date DESC LIMIT ?1 OFFSET ?2"
            );
            let mut params: Vec<&dyn rusqlite::ToSql> = vec![&lim, &off, &bit];
            for a in &args {
                params.push(a);
            }
            let mut st = self.conn.prepare_cached(&sql)?;
            let rows = st.query_map(params.as_slice(), |r| Ok(MessageId::new(r.get::<_, String>(0)?)))?;
            return Ok(rows.collect::<Result<_, _>>()?);
        }
        let mut args = Vec::new();
        let (where_sql, order) = Self::list_subfilter_sql(filter, sub, 3, &mut args);
        let sql = format!(
            "SELECT m.id FROM messages m JOIN mailboxes mb ON mb.id = m.mailbox_id JOIN accounts a ON a.id = m.account_id
             WHERE {where_sql}
             ORDER BY {order} LIMIT ?1 OFFSET ?2"
        );
        let mut params: Vec<&dyn rusqlite::ToSql> = vec![&lim, &off];
        for a in &args {
            params.push(a);
        }
        let mut st = self.conn.prepare_cached(&sql)?;
        let rows = st.query_map(params.as_slice(), |r| Ok(MessageId::new(r.get::<_, String>(0)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Every stored message of a thread, oldest first.
    pub fn thread(&self, thread: &ThreadId) -> Result<Vec<MessageMeta>> {
        let mut st = self.conn.prepare(&format!("SELECT {MSG_COLS} FROM messages m WHERE m.thread_id = ?1 ORDER BY m.date"))?;
        Ok(st.query_map([thread.as_str()], message_row)?.collect::<Result<_, _>>()?)
    }

    /// Placeholder predicate for `is:needs-reply` until Package A's heuristic replaces it:
    /// inbox mail that is not answered, not sent by the account itself, and not automated noreply.
    pub const NEEDS_REPLY_SQL: &'static str = "mb.role = 'inbox' \
        AND (m.flags & 4) = 0 \
        AND lower(coalesce(m.from_email, '')) != lower(a.email) \
        AND lower(coalesce(m.from_email, '')) NOT LIKE 'noreply%' \
        AND lower(coalesce(m.from_email, '')) NOT LIKE 'no-reply%' \
        AND lower(coalesce(m.from_email, '')) NOT LIKE 'notifications@%'";

    /// Unread count across every inbox (awake, live messages).
    pub fn unread_inbox_count(&self) -> Result<u32> {
        let total: i64 = self
            .conn
            .prepare_cached(
                "SELECT COALESCE(SUM(c.unread_live), 0)
                 FROM mailbox_counts c
                 JOIN mailboxes mb ON mb.id = c.mailbox_id
                 WHERE mb.role = 'inbox'",
            )?
            .query_row([], |r| r.get(0))?;
        if total <= 0 {
            return Ok(0);
        }
        let snoozed = self.snoozed_inbox_count(true, None, &[])?;
        Ok((total - snoozed).max(0) as u32)
    }

    /// Total non-deleted messages currently indexed in the local store.
    pub fn indexed_message_count(&self) -> Result<u64> {
        let n: i64 = self.conn.prepare_cached("SELECT COALESCE(SUM(live_count), 0) FROM mailbox_counts")?.query_row([], |r| r.get(0))?;
        Ok(n.max(0) as u64)
    }

    /// Snoozed messages with their wake-up timestamp, soonest first.
    pub fn snoozed_with_until(&self, limit: usize) -> Result<Vec<(ListItem, i64)>> {
        Ok(self.list_snoozed(limit)?.into_iter().map(|e| (e.item, e.until)).collect())
    }

    /// Full-text search over headers, snippets and cached bodies, with every word required (as a
    /// prefix). FTS5 syntax in the input is treated as plain text.
    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<MessageMeta>> {
        Ok(self
            .search_query(&query::Query { words: query.split_whitespace().map(str::to_owned).collect(), ..Default::default() }, limit)?
            .into_iter()
            .map(|i| i.meta)
            .collect())
    }

    /// Runs a parsed [`query::Query`] over every account, newest first. Free words match
    /// subject, people, snippet or body text; `from:` `to:` `subject:` `account:` `filename:`
    /// `label:` `after:` `before:` `has:` `is:` `in:` filter. An empty query returns nothing.
    pub fn search_query(&self, q: &query::Query, limit: usize) -> Result<Vec<ListItem>> {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
        self.search_query_at(q, now, limit)
    }

    /// Runs a parsed [`query::Query`] with an explicit `now` timestamp (for relative `after:` /
    /// `before:` windows in deterministic tests and headless scenes).
    pub fn search_query_at(&self, q: &query::Query, now: i64, limit: usize) -> Result<Vec<ListItem>> {
        if q.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let has_bodies: bool = self.conn.prepare_cached("SELECT EXISTS(SELECT 1 FROM bodies_fts LIMIT 1)")?.query_row([], |r| r.get(0))?;
        let prefer_date_order = self.search_prefers_date_order(q, has_bodies, limit)?;
        let mut args: Vec<String> = Vec::new();
        let predicate = build_query_where(q, now, has_bodies, prefer_date_order, &mut args);
        let join_kw = if prefer_date_order { "CROSS JOIN" } else { "JOIN" };
        // Deferred row fetch: find the top `limit` rowids before reading full message payloads
        // and thread counts. When FTS matches exceed `limit`, walk `messages_live_by_date` in
        // date order and probe the FTS set so common terms never read or sort the whole table.
        let sql = format!(
            "WITH matched AS (
                 SELECT m.rowid AS rid, m.date AS dt
                 FROM messages m {join_kw} mailboxes mb ON mb.id = m.mailbox_id {join_kw} accounts a ON a.id = m.account_id
                 WHERE (m.flags & 16) = 0 AND m.hidden_by IS NULL AND ({predicate})
                 ORDER BY m.date DESC LIMIT ?1
             )
             SELECT {MSG_COLS}, a.color, a.email,
                    (SELECT COUNT(*) FROM messages t WHERE t.thread_id = m.thread_id)
             FROM matched
             JOIN messages m ON m.rowid = matched.rid
             JOIN accounts a ON a.id = m.account_id
             ORDER BY matched.dt DESC"
        );
        let mut st = self.conn.prepare_cached(&sql)?;
        let limit = limit as i64;
        let mut params: Vec<&dyn rusqlite::ToSql> = vec![&limit];
        for a in &args {
            params.push(a);
        }
        let rows = st.query_map(params.as_slice(), |r| {
            Ok(ListItem {
                meta: message_row(r)?,
                account_color: r.get(MSG_N)?,
                account_email: r.get(MSG_N + 1)?,
                thread_count: r.get(MSG_N + 2)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Probes in O(limit) whether the FTS clause of `q` matches more than `limit` rows, so
    /// high-cardinality queries walk `messages_live_by_date` while rare queries drive from FTS.
    fn search_prefers_date_order(&self, q: &query::Query, has_bodies: bool, limit: usize) -> Result<bool> {
        if !q.or_branches.is_empty() {
            return Ok(false);
        }
        let off = limit as i64;
        if !has_bodies {
            let mut fts_parts: Vec<String> = Vec::new();
            for w in &q.words {
                if let Some(m) = query::word_match(w) {
                    fts_parts.push(format!("({m})"));
                }
            }
            if let Some(fm) = query::field_match(q) {
                fts_parts.push(format!("({fm})"));
            }
            if fts_parts.is_empty() {
                return Ok(false);
            }
            let expr = fts_parts.join(" AND ");
            let over: Option<i64> = self
                .conn
                .prepare_cached("SELECT 1 FROM messages_fts WHERE messages_fts MATCH ?1 LIMIT 1 OFFSET ?2")?
                .query_row(params![expr, off], |r| r.get(0))
                .optional()?;
            return Ok(over.is_some());
        }
        let mut had_fts = false;
        let mut all_over = true;
        if let Some(fm) = query::field_match(q) {
            had_fts = true;
            let over: Option<i64> = self
                .conn
                .prepare_cached("SELECT 1 FROM messages_fts WHERE messages_fts MATCH ?1 LIMIT 1 OFFSET ?2")?
                .query_row(params![fm, off], |r| r.get(0))
                .optional()?;
            if over.is_none() {
                all_over = false;
            }
        }
        if all_over {
            for w in &q.words {
                if let Some(m) = query::word_match(w) {
                    had_fts = true;
                    let over: Option<i64> = self
                        .conn
                        .prepare_cached(
                            "SELECT 1 FROM (
                                 SELECT rowid FROM messages_fts WHERE messages_fts MATCH ?1
                                 UNION
                                 SELECT rowid FROM bodies_fts WHERE bodies_fts MATCH ?1
                             ) LIMIT 1 OFFSET ?2",
                        )?
                        .query_row(params![m, off], |r| r.get(0))
                        .optional()?;
                    if over.is_none() {
                        all_over = false;
                        break;
                    }
                }
            }
        }
        Ok(had_fts && all_over)
    }

    /// Total messages matching search query `q` (optionally scoped to `accounts`).
    pub fn count_search_at(&self, q: &query::Query, now: i64, accounts: &[AccountId]) -> Result<usize> {
        if q.is_empty() {
            return Ok(0);
        }
        let has_bodies: bool = self.conn.prepare_cached("SELECT EXISTS(SELECT 1 FROM bodies_fts LIMIT 1)")?.query_row([], |r| r.get(0))?;
        let mut args: Vec<String> = Vec::new();
        let predicate = build_query_where(q, now, has_bodies, false, &mut args);
        let acct_sql = if accounts.is_empty() {
            String::new()
        } else {
            let mut ph = Vec::with_capacity(accounts.len());
            for a in accounts {
                args.push(a.to_string());
                ph.push(format!("?{}", args.len() + 1));
            }
            format!(" AND m.account_id IN ({})", ph.join(", "))
        };
        let sql = format!(
            "SELECT COUNT(*) FROM messages m JOIN mailboxes mb ON mb.id = m.mailbox_id JOIN accounts a ON a.id = m.account_id
             WHERE (?1 >= 0) AND (m.flags & 16) = 0 AND m.hidden_by IS NULL AND ({predicate}){acct_sql}"
        );
        let dummy = 0_i64;
        let mut params: Vec<&dyn rusqlite::ToSql> = vec![&dummy];
        for a in &args {
            params.push(a);
        }
        let n: i64 = self.conn.prepare_cached(&sql)?.query_row(params.as_slice(), |r| r.get(0))?;
        Ok(n.max(0) as usize)
    }

    /// Fetches one page of message IDs matching search query `q` (optionally scoped to `accounts`).
    pub fn search_ids_at(&self, q: &query::Query, now: i64, accounts: &[AccountId], offset: usize, limit: usize) -> Result<Vec<MessageId>> {
        if q.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let has_bodies: bool = self.conn.prepare_cached("SELECT EXISTS(SELECT 1 FROM bodies_fts LIMIT 1)")?.query_row([], |r| r.get(0))?;
        let mut args: Vec<String> = Vec::new();
        let predicate = build_query_where(q, now, has_bodies, false, &mut args);
        let acct_sql = if accounts.is_empty() {
            String::new()
        } else {
            let mut ph = Vec::with_capacity(accounts.len());
            for a in accounts {
                args.push(a.to_string());
                ph.push(format!("?{}", args.len() + 1));
            }
            format!(" AND m.account_id IN ({})", ph.join(", "))
        };
        let off_idx = args.len() + 2;
        let sql = format!(
            "SELECT m.id FROM messages m JOIN mailboxes mb ON mb.id = m.mailbox_id JOIN accounts a ON a.id = m.account_id
             WHERE (m.flags & 16) = 0 AND m.hidden_by IS NULL AND ({predicate}){acct_sql}
             ORDER BY m.date DESC LIMIT ?1 OFFSET ?{off_idx}"
        );
        let lim = limit as i64;
        let off = offset as i64;
        let mut params: Vec<&dyn rusqlite::ToSql> = vec![&lim];
        for a in &args {
            params.push(a);
        }
        params.push(&off);
        let mut st = self.conn.prepare_cached(&sql)?;
        let rows = st.query_map(params.as_slice(), |r| Ok(MessageId::new(r.get::<_, String>(0)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Suggests a spelling correction from the local FTS5 vocabulary (`fts5vocab`) when a query
    /// returns no results, verifying that the corrected query actually matches at least one message.
    pub fn did_you_mean(&self, raw_query: &str, now: i64) -> Result<Option<query::Suggestion>> {
        self.conn.execute_batch(
            "CREATE VIRTUAL TABLE IF NOT EXISTS temp.messages_vocab USING fts5vocab(main, messages_fts, row);
             CREATE VIRTUAL TABLE IF NOT EXISTS temp.bodies_vocab USING fts5vocab(main, bodies_fts, row);",
        )?;
        let mut st = self.conn.prepare(
            "SELECT term, SUM(doc) AS docs FROM (
                SELECT term, doc FROM temp.messages_vocab
                UNION ALL
                SELECT term, doc FROM temp.bodies_vocab
             ) WHERE length(term) >= 3
             GROUP BY term
             ORDER BY docs DESC
             LIMIT 2000",
        )?;
        let vocab: Vec<(String, usize)> =
            st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?.max(0) as usize)))?.collect::<Result<_, _>>()?;
        let Some(mut sug) = query::suggest_correction(raw_query, &vocab) else {
            return Ok(None);
        };
        let hits = self.search_query_at(&query::parse(&sug.query), now, 500)?.len();
        if hits == 0 {
            return Ok(None);
        }
        sug.hits = hits;
        Ok(Some(sug))
    }

    // ───────────────────────────── bodies ─────────────────────────────

    /// Stores a message's raw source (encrypted) and indexes its text for search.
    pub fn put_body(&self, id: &MessageId, raw: &[u8], text: &str) -> Result<()> {
        let rowid: i64 = self
            .conn
            .query_row("SELECT rowid FROM messages WHERE id = ?1", [id.as_str()], |r| r.get(0))
            .optional()?
            .ok_or_else(|| Error::NotFound(format!("message {id}")))?;
        let rel = body_rel_path(id);
        if let Some(dir) = &self.bodies {
            let path = dir.join(&rel);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let sealed = pm_crypto::seal(&self.key.0, raw, id.as_str().as_bytes())?;
            let tmp = path.with_extension("tmp");
            std::fs::write(&tmp, sealed)?;
            std::fs::rename(&tmp, &path)?;
            self.conn.execute("UPDATE messages SET body_path = ?2 WHERE id = ?1", params![id.as_str(), rel])?;
        }
        self.conn.execute("DELETE FROM bodies_fts WHERE rowid = ?1", [rowid])?;
        self.conn.execute("INSERT INTO bodies_fts (rowid, body) VALUES (?1, ?2)", params![rowid, text])?;
        Ok(())
    }

    /// The raw source of a message, if cached.
    pub fn body(&self, id: &MessageId) -> Result<Option<Vec<u8>>> {
        let Some(dir) = &self.bodies else {
            return Ok(None);
        };
        let rel: Option<String> =
            self.conn.query_row("SELECT body_path FROM messages WHERE id = ?1", [id.as_str()], |r| r.get(0)).optional()?.flatten();
        let Some(rel) = rel else { return Ok(None) };
        match std::fs::read(dir.join(rel)) {
            Ok(sealed) => Ok(Some(pm_crypto::open(&self.key.0, &sealed, id.as_str().as_bytes())?)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    // ───────────────────────────── attachments and auth ─────────────────────────────

    /// Upserts attachment metadata for `message`, keeping any cached file paths already on disk.
    pub fn put_attachments(&self, message: &MessageId, attachments: &[Attachment]) -> Result<()> {
        if attachments.is_empty() {
            return Ok(());
        }
        for (pos, a) in attachments.iter().enumerate() {
            self.conn.execute(
                "INSERT INTO attachments (message_id, att_id, filename, content_type, size, content_id, is_inline, part_id, position)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                 ON CONFLICT(message_id, att_id) DO UPDATE SET
                   filename = CASE WHEN ?3 <> '' THEN ?3 ELSE filename END,
                   content_type = CASE WHEN ?4 <> '' THEN ?4 ELSE content_type END,
                   size = CASE WHEN ?5 > 0 THEN ?5 ELSE size END,
                   content_id = COALESCE(?6, content_id),
                   is_inline = ?7,
                   part_id = COALESCE(?8, part_id),
                   position = ?9",
                params![message.as_str(), a.id, a.filename, a.content_type, a.size as i64, a.content_id, a.inline, a.part_id, pos as i64,],
            )?;
        }
        if attachments.iter().any(|a| !a.inline) {
            self.conn.execute("UPDATE messages SET has_attachments = 1 WHERE id = ?1", [message.as_str()])?;
        }
        Ok(())
    }

    /// Stored attachment metadata for `message`, in display order.
    pub fn attachments(&self, message: &MessageId) -> Result<Vec<Attachment>> {
        let mut st = self.conn.prepare(
            "SELECT att_id, filename, content_type, size, content_id, is_inline, part_id
             FROM attachments WHERE message_id = ?1 ORDER BY position, att_id",
        )?;
        let rows = st.query_map([message.as_str()], |r| {
            Ok(Attachment {
                id: r.get(0)?,
                message: message.clone(),
                filename: r.get(1)?,
                content_type: r.get(2)?,
                size: r.get::<_, i64>(3)?.max(0) as u64,
                content_id: r.get(4)?,
                inline: r.get(5)?,
                part_id: r.get(6)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Seals and caches one attachment's raw bytes under `bodies/att/`, updating `cache_path` and size.
    pub fn put_attachment_bytes(&self, message: &MessageId, att_id: &str, bytes: &[u8]) -> Result<()> {
        let Some(dir) = &self.bodies else {
            return Ok(());
        };
        let rel = attachment_rel_path(message, att_id);
        let path = dir.join(&rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let aad = attachment_aad(message, att_id);
        let sealed = pm_crypto::seal(&self.key.0, bytes, aad.as_bytes())?;
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, sealed)?;
        std::fs::rename(&tmp, &path)?;
        self.conn.execute(
            "UPDATE attachments SET cache_path = ?3, size = ?4 WHERE message_id = ?1 AND att_id = ?2",
            params![message.as_str(), att_id, rel, bytes.len() as i64],
        )?;
        Ok(())
    }

    /// Decrypts and returns one attachment's cached bytes, if present on disk.
    pub fn attachment_bytes(&self, message: &MessageId, att_id: &str) -> Result<Option<Vec<u8>>> {
        let Some(dir) = &self.bodies else {
            return Ok(None);
        };
        let rel: Option<String> = self
            .conn
            .query_row("SELECT cache_path FROM attachments WHERE message_id = ?1 AND att_id = ?2", params![message.as_str(), att_id], |r| {
                r.get(0)
            })
            .optional()?
            .flatten();
        let Some(rel) = rel else { return Ok(None) };
        let aad = attachment_aad(message, att_id);
        match std::fs::read(dir.join(rel)) {
            Ok(sealed) => Ok(Some(pm_crypto::open(&self.key.0, &sealed, aad.as_bytes())?)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// Stores the raw `Authentication-Results` header for a message.
    pub fn set_auth_results(&self, message: &MessageId, raw_header: Option<&str>) -> Result<()> {
        self.conn.execute("UPDATE messages SET auth_results = ?2 WHERE id = ?1", params![message.as_str(), raw_header])?;
        Ok(())
    }

    /// The stored `Authentication-Results` header for a message, if known.
    pub fn auth_results(&self, message: &MessageId) -> Result<Option<String>> {
        Ok(self.conn.query_row("SELECT auth_results FROM messages WHERE id = ?1", [message.as_str()], |r| r.get(0)).optional()?.flatten())
    }

    // ───────────────────────────── remote image allowlist (vault-synced) ─────────────────────────────

    /// Lowercase sender addresses and domains allowed to load remote images automatically.
    /// Stored under `setting.remote_image_allowlist` so the vault syncs it across Macs.
    pub fn remote_image_allowlist(&self) -> Result<Vec<String>> {
        Ok(self.kv_json::<Vec<String>>("setting.remote_image_allowlist")?.unwrap_or_default())
    }

    /// Adds a sender address or domain (e.g. `"stripe.com"`) to the remote-image allowlist.
    pub fn allow_remote_images_for(&self, sender_or_domain: &str) -> Result<Vec<String>> {
        let entry = sender_or_domain.trim().to_ascii_lowercase();
        let mut list = self.remote_image_allowlist()?;
        if !entry.is_empty() && !list.contains(&entry) {
            list.push(entry);
            list.sort();
            self.set_kv_json("setting.remote_image_allowlist", &list)?;
        }
        Ok(list)
    }

    /// Removes a sender address or domain from the remote-image allowlist.
    pub fn remove_remote_images_for(&self, sender_or_domain: &str) -> Result<Vec<String>> {
        let entry = sender_or_domain.trim().to_ascii_lowercase();
        let mut list = self.remote_image_allowlist()?;
        let before = list.len();
        list.retain(|x| x != &entry);
        if list.len() != before {
            self.set_kv_json("setting.remote_image_allowlist", &list)?;
        }
        Ok(list)
    }

    /// Whether `from_email` (exact address or its domain) is on the remote-image allowlist.
    pub fn remote_images_allowed(&self, from_email: &str) -> Result<bool> {
        let addr = from_email.trim().to_ascii_lowercase();
        let domain = addr.rsplit_once('@').map(|(_, d)| d).unwrap_or("");
        let list = self.remote_image_allowlist()?;
        Ok(list.iter().any(|allowed| allowed == &addr || (!domain.is_empty() && allowed == domain)))
    }

    /// Evicts encrypted raw message files older than `cutoff_unix` from the local body cache while
    /// keeping message headers, snippets, and search indexes intact. Returns `(evicted, bytes_freed)`.
    /// Also records `cutoff_unix` so background body prefetch will not re-download trimmed messages.
    pub fn trim_cached_bodies(&self, cutoff_unix: i64) -> Result<(usize, u64)> {
        let Some(dir) = &self.bodies else {
            return Ok((0, 0));
        };
        let mut st = self.conn.prepare("SELECT id, body_path FROM messages WHERE date < ?1 AND body_path IS NOT NULL")?;
        let rows: Vec<(String, String)> =
            st.query_map([cutoff_unix], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<std::result::Result<_, _>>()?;
        let mut count = 0usize;
        let mut bytes = 0u64;
        for (id, rel) in rows {
            let p = dir.join(&rel);
            if let Ok(meta) = std::fs::metadata(&p) {
                bytes = bytes.saturating_add(meta.len());
                let _ = std::fs::remove_file(&p);
                count += 1;
            }
            self.conn.execute("UPDATE messages SET body_path = NULL WHERE id = ?1", [id])?;
        }
        let prev = self.body_trim_cutoff()?.unwrap_or(i64::MIN);
        if cutoff_unix > prev {
            self.set_kv(BODY_TRIM_CUTOFF_KV, &cutoff_unix.to_string())?;
        }
        Ok((count, bytes))
    }

    /// Most recent `trim_cached_bodies` cutoff timestamp, if any. Background prefetch skips
    /// messages older than this cutoff so trimmed bodies stay evicted.
    pub fn body_trim_cutoff(&self) -> Result<Option<i64>> {
        Ok(self.kv(BODY_TRIM_CUTOFF_KV)?.and_then(|v| v.trim().parse::<i64>().ok()))
    }

    /// Total bytes on disk currently occupied by cached encrypted raw bodies (`messages.body_path`).
    pub fn cached_bodies_bytes(&self) -> Result<u64> {
        let Some(dir) = &self.bodies else {
            return Ok(0);
        };
        let mut st = self.conn.prepare("SELECT body_path FROM messages WHERE body_path IS NOT NULL")?;
        let rels: Vec<String> = st.query_map([], |r| r.get(0))?.collect::<std::result::Result<_, _>>()?;
        let mut total = 0u64;
        for rel in rels {
            if let Ok(meta) = std::fs::metadata(dir.join(rel)) {
                total = total.saturating_add(meta.len());
            }
        }
        Ok(total)
    }

    /// Records a message's observed raw byte size when its stored size is still unknown (`0`),
    /// preventing repeated prefetch attempts on oversized messages from providers whose deltas omit
    /// `RFC822.SIZE` (such as Microsoft Graph).
    pub fn set_message_size_if_unknown(&self, id: &MessageId, size: u32) -> Result<()> {
        if size > 0 {
            self.conn.execute("UPDATE messages SET size = ?2 WHERE id = ?1 AND size = 0", params![id.as_str(), size])?;
        }
        Ok(())
    }

    /// Returns uncached background-prefetch candidates from the newest `limit` unread awake inbox
    /// messages of `account`, skipping any message already cached on disk, older than the latest
    /// `trim_cached_bodies` cutoff, or larger than `max_size_bytes`.
    pub fn prefetch_candidates(&self, account: &AccountId, limit: usize, max_size_bytes: u32) -> Result<Vec<MessageMeta>> {
        let trim_cutoff = self.body_trim_cutoff()?;
        let sql = format!(
            "SELECT {MSG_COLS}, m.body_path
             FROM messages m
             JOIN mailboxes mb ON mb.id = m.mailbox_id
             WHERE m.account_id = ?1
               AND mb.role = 'inbox'
               AND (m.flags & 1) = 0
               AND (m.flags & 16) = 0
               AND m.hidden_by IS NULL
               AND NOT EXISTS (
                   SELECT 1 FROM snoozes z
                   WHERE z.key = coalesce(m.message_id, m.id) AND z.account_id = m.account_id
               )
             ORDER BY m.date DESC
             LIMIT ?2"
        );
        let mut st = self.conn.prepare(&sql)?;
        let rows: Vec<(MessageMeta, Option<String>)> = st
            .query_map(params![account.as_str(), limit as i64], |r| Ok((message_row(r)?, r.get(MSG_N)?)))?
            .collect::<std::result::Result<_, _>>()?;
        let mut out = Vec::new();
        for (meta, body_path) in rows {
            let cached_on_disk = match (&body_path, &self.bodies) {
                (Some(rel), Some(dir)) => dir.join(rel).exists(),
                (Some(_), None) => true,
                (None, _) => false,
            };
            if cached_on_disk {
                continue;
            }
            if trim_cutoff.is_some_and(|cut| meta.date < cut) {
                continue;
            }
            if meta.size > 0 && meta.size > max_size_bytes {
                continue;
            }
            out.push(meta);
        }
        Ok(out)
    }

    /// Distinct sender email addresses from stored mail, newest first, for bounce contact suggestions.
    pub fn known_contact_emails(&self, limit: usize) -> Result<Vec<String>> {
        let mut st = self.conn.prepare(
            "SELECT DISTINCT lower(from_email) FROM messages WHERE from_email IS NOT NULL AND from_email != '' ORDER BY date DESC LIMIT ?1",
        )?;
        Ok(st.query_map([limit as i64], |r| r.get(0))?.collect::<std::result::Result<_, _>>()?)
    }

    // ───────────────────────────── mail actions (the op log) ─────────────────────────────

    /// Applies an action to the local store at once and records it in the op log for the
    /// provider. Flag changes update the row; moves and deletes hide it until the server agrees.
    /// A newer flag change of the same kind replaces an older one that hasn't been sent yet.
    pub fn apply_action(&mut self, id: &MessageId, action: &MailAction, now: i64) -> Result<i64> {
        let m = self.message(id)?;
        let remote: String = self
            .conn
            .query_row("SELECT remote_name FROM mailboxes WHERE id = ?1", [m.mailbox.as_str()], |r| r.get(0))
            .optional()?
            .ok_or_else(|| Error::NotFound(format!("mailbox {}", m.mailbox)))?;
        let kind = op_kind(action);
        let tx = self.conn.transaction()?;
        let mut flags_before = m.flags;
        if !action.moves() {
            // Coalesce: an unsent change of the same kind is superseded; keep its "before".
            let older: Option<(i64, i64)> = tx
                .query_row(
                    "SELECT id, flags_before FROM ops WHERE message_id = ?1 AND kind = ?2 AND state = 'pending' ORDER BY id LIMIT 1",
                    params![id.as_str(), kind],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            if let Some((_, before)) = older {
                flags_before = Flags::from_bits(before);
                tx.execute(
                    "UPDATE ops SET state = 'cancelled' WHERE message_id = ?1 AND kind = ?2 AND state = 'pending'",
                    params![id.as_str(), kind],
                )?;
            }
        }
        tx.execute(
            "INSERT INTO ops (message_id, account_id, kind, action, mailbox_id, remote_name, uid, remote_id, header_id, flags_before, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                id.as_str(),
                m.account.as_str(),
                kind,
                serde_json::to_string(action)?,
                m.mailbox.as_str(),
                remote,
                m.uid,
                m.remote_id,
                m.message_id,
                flags_before.bits(),
                now
            ],
        )?;
        let op = tx.last_insert_rowid();
        if action.moves() {
            tx.execute("UPDATE messages SET hidden_by = ?2 WHERE id = ?1", params![id.as_str(), op])?;
        } else {
            tx.execute("UPDATE messages SET flags = ?2 WHERE id = ?1", params![id.as_str(), action.apply_flags(m.flags).bits()])?;
        }
        tx.execute(
            "UPDATE mailboxes SET unread = COALESCE((SELECT unread_live FROM mailbox_counts WHERE mailbox_id = ?1), 0)
             WHERE id = ?1",
            [m.mailbox.as_str()],
        )?;
        let mut affected = vec![m.thread.clone()];
        if action.moves()
            && let Some(irt) = m.in_reply_to.as_deref()
        {
            affected.extend(views::threads_for_header_id_conn(&tx, irt)?);
        }
        views::refresh_needs_reply_threads_conn(&tx, &affected)?;
        tx.commit()?;
        Ok(op)
    }

    pub fn op(&self, id: i64) -> Result<Option<Op>> {
        Ok(self.conn.query_row(&format!("SELECT {OP_COLS} FROM ops WHERE id = ?1"), [id], op_row).optional()?)
    }

    /// Ops not yet done (pending or running), oldest first.
    pub fn open_ops(&self) -> Result<Vec<Op>> {
        let mut st = self.conn.prepare(&format!("SELECT {OP_COLS} FROM ops WHERE state IN ('pending', 'running') ORDER BY id"))?;
        Ok(st.query_map([], op_row)?.collect::<Result<_, _>>()?)
    }

    /// Claims pending ops that are due, oldest first, marking them running.
    pub fn claim_ops(&mut self, now: i64, limit: usize) -> Result<Vec<Op>> {
        let tx = self.conn.transaction()?;
        let ops: Vec<Op> = {
            let mut st =
                tx.prepare(&format!("SELECT {OP_COLS} FROM ops WHERE state = 'pending' AND not_before <= ?1 ORDER BY id LIMIT ?2"))?;
            st.query_map(params![now, limit as i64], op_row)?.collect::<Result<_, _>>()?
        };
        for o in &ops {
            tx.execute("UPDATE ops SET state = 'running', attempts = attempts + 1 WHERE id = ?1", [o.id])?;
        }
        tx.commit()?;
        Ok(ops.into_iter().map(|o| Op { state: OpState::Running, attempts: o.attempts + 1, ..o }).collect())
    }

    /// The earliest `not_before` of a pending op.
    pub fn next_op_due(&self) -> Result<Option<i64>> {
        Ok(self.conn.query_row("SELECT MIN(not_before) FROM ops WHERE state = 'pending'", [], |r| r.get(0))?)
    }

    /// The server did it. `dest` is the folder a move landed in (to undo it later).
    pub fn finish_op(&self, id: i64, dest: Option<&str>) -> Result<()> {
        self.conn.execute("UPDATE ops SET state = 'done', dest = ?2, error = NULL WHERE id = ?1", params![id, dest])?;
        Ok(())
    }

    /// A transient failure (offline, timeout): try again at `retry_at`.
    pub fn retry_op(&self, id: i64, error: &str, retry_at: i64) -> Result<()> {
        self.conn.execute("UPDATE ops SET state = 'pending', not_before = ?3, error = ?2 WHERE id = ?1", params![id, error, retry_at])?;
        Ok(())
    }

    /// A permanent failure: the op is dropped and its local effect rolled back, so the list
    /// shows what the server has again.
    pub fn fail_op(&self, id: i64, error: &str) -> Result<()> {
        self.conn.execute("UPDATE ops SET state = 'failed', error = ?2 WHERE id = ?1", params![id, error])?;
        self.roll_back(id)
    }

    /// Undoes an action. An op the server hasn't seen is cancelled and rolled back locally; a
    /// flag change already done gets its inverse queued; a move already done gets a
    /// [`MailAction::Restore`] from the folder it landed in. Returns the new op, if one was
    /// queued.
    pub fn undo_op(&mut self, id: i64, now: i64) -> Result<Option<i64>> {
        let Some(op) = self.op(id)? else { return Ok(None) };
        match op.state {
            OpState::Pending => {
                self.conn.execute("UPDATE ops SET state = 'cancelled' WHERE id = ?1", [id])?;
                self.roll_back(id)?;
                Ok(None)
            }
            OpState::Done | OpState::Running => {
                if let Some(inv) = op.action.inverse_flags(op.flags_before) {
                    return match self.message(&op.message) {
                        Ok(_) => Ok(Some(self.apply_action(&op.message, &inv, now)?)),
                        Err(Error::NotFound(_)) => Ok(None),
                        Err(e) => Err(e),
                    };
                }
                if matches!(op.action, MailAction::MoveToRole { .. } | MailAction::MoveTo { .. } | MailAction::CopyThenArchive { .. }) {
                    // Show it again where it was; the restore op moves it back on the server.
                    self.conn.execute("UPDATE messages SET hidden_by = NULL WHERE id = ?1", [op.message.as_str()])?;
                    if let Ok(m) = self.message(&op.message) {
                        let mut affected = vec![m.thread];
                        if let Some(irt) = m.in_reply_to.as_deref() {
                            affected.extend(views::threads_for_header_id_conn(&self.conn, irt)?);
                        }
                        views::refresh_needs_reply_threads_conn(&self.conn, &affected)?;
                    }
                    let dest = op.dest.clone().unwrap_or_default();
                    let action = MailAction::Restore { to: op.mailbox.clone() };
                    self.conn.execute(
                        "INSERT INTO ops (message_id, account_id, kind, action, mailbox_id, remote_name, uid, remote_id, header_id,
                                          flags_before, not_before, created_at)
                         VALUES (?1, ?2, 'restore', ?3, ?4, ?5, 0, ?6, ?7, ?8, ?9, ?9)",
                        params![
                            op.message.as_str(),
                            op.account.as_str(),
                            serde_json::to_string(&action)?,
                            op.mailbox.as_str(),
                            dest,
                            op.remote_id,
                            op.header_id,
                            op.flags_before.bits(),
                            // A running move must finish first.
                            if op.state == OpState::Running { now + 2 } else { now }
                        ],
                    )?;
                    return Ok(Some(self.conn.last_insert_rowid()));
                }
                Ok(None)
            }
            _ => Ok(None),
        }
    }

    fn roll_back(&self, id: i64) -> Result<()> {
        let Some(op) = self.op(id)? else { return Ok(()) };
        if op.action.moves() {
            self.conn.execute("UPDATE messages SET hidden_by = NULL WHERE id = ?1 AND hidden_by = ?2", params![op.message.as_str(), id])?;
            if let Ok(m) = self.message(&op.message) {
                let mut affected = vec![m.thread];
                if let Some(irt) = m.in_reply_to.as_deref() {
                    affected.extend(views::threads_for_header_id_conn(&self.conn, irt)?);
                }
                views::refresh_needs_reply_threads_conn(&self.conn, &affected)?;
            }
        } else {
            // Only when no newer change of the same kind is still on its way.
            let newer: i64 = self.conn.query_row(
                "SELECT COUNT(*) FROM ops WHERE message_id = ?1 AND kind = ?2 AND id > ?3 AND state IN ('pending', 'running', 'done')",
                params![op.message.as_str(), op_kind(&op.action), id],
                |r| r.get(0),
            )?;
            if newer == 0
                && let Ok(m) = self.message(&op.message)
            {
                let restored = match op.action {
                    MailAction::Seen { .. } => Flags { seen: op.flags_before.seen, ..m.flags },
                    MailAction::Flagged { .. } => Flags { flagged: op.flags_before.flagged, ..m.flags },
                    _ => m.flags,
                };
                self.set_flags(&op.message, restored)?;
            }
        }
        self.recount(&op.mailbox)
    }

    /// After a crash, ops left running go back to pending (every op is safe to repeat).
    pub fn requeue_running_ops(&self) -> Result<usize> {
        Ok(self.conn.execute("UPDATE ops SET state = 'pending' WHERE state = 'running'", [])?)
    }

    /// Makes every backed-off pending op immediately claimable at `now` (e.g. on reconnect).
    pub fn requeue_pending_ops(&self, now: i64) -> Result<usize> {
        Ok(self.conn.execute("UPDATE ops SET not_before = ?1 WHERE state = 'pending' AND not_before > ?1", [now])?)
    }

    /// Drops finished ops older than `before` (the log only needs recent ones for undo).
    pub fn prune_ops(&self, before: i64) -> Result<usize> {
        Ok(self.conn.execute("DELETE FROM ops WHERE state IN ('done', 'failed', 'cancelled') AND created_at < ?1", [before])?)
    }

    // ───────────────────────────── snooze ─────────────────────────────

    pub(crate) fn threads_for_snooze_key(&self, account: &AccountId, key: &str) -> Result<Vec<ThreadId>> {
        let mut st = self.conn.prepare_cached(
            "SELECT thread_id FROM messages WHERE account_id = ?1 AND message_id = ?2
             UNION
             SELECT thread_id FROM messages WHERE id = ?2 AND message_id IS NULL AND account_id = ?1",
        )?;
        let rows = st.query_map(params![account.as_str(), key], |r| Ok(ThreadId::new(r.get::<_, String>(0)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Snoozes a message until `until` (unix seconds): it leaves the inbox and comes back then.
    /// Keyed by its Message-ID so the snooze survives moves and can sync between Macs.
    pub fn snooze(&self, id: &MessageId, until: i64, now: i64) -> Result<()> {
        let m = self.message(id)?;
        let key = m.message_id.clone().unwrap_or_else(|| m.id.to_string());
        self.conn.execute(
            "INSERT INTO snoozes (key, account_id, message_id, until, created_at) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(key) DO UPDATE SET until = ?4, created_at = ?5",
            params![key, m.account.as_str(), m.id.as_str(), until, now],
        )?;
        views::refresh_needs_reply_threads_conn(&self.conn, std::slice::from_ref(&m.thread))?;
        Ok(())
    }

    /// Wakes a snoozed message now (undo, or "unsnooze").
    pub fn unsnooze(&self, id: &MessageId) -> Result<bool> {
        let m = self.message(id)?;
        let key = m.message_id.clone().unwrap_or_else(|| m.id.to_string());
        let removed = self.conn.execute("DELETE FROM snoozes WHERE key = ?1 AND account_id = ?2", params![key, m.account.as_str()])? > 0;
        if removed {
            views::refresh_needs_reply_threads_conn(&self.conn, std::slice::from_ref(&m.thread))?;
        }
        Ok(removed)
    }

    /// When a message's snooze ends, if it's snoozed.
    pub fn snoozed_until(&self, id: &MessageId) -> Result<Option<i64>> {
        let m = self.message(id)?;
        let key = m.message_id.clone().unwrap_or_else(|| m.id.to_string());
        Ok(self
            .conn
            .query_row("SELECT until FROM snoozes WHERE key = ?1 AND account_id = ?2", params![key, m.account.as_str()], |r| r.get(0))
            .optional()?)
    }

    /// Ends every snooze due at `now`; the messages are back in their inbox, marked unread so they
    /// stand out. Returns the message ids that woke.
    pub fn wake_due(&mut self, now: i64) -> Result<Vec<MessageId>> {
        let tx = self.conn.transaction()?;
        let woke_rows: Vec<(MessageId, ThreadId)> = {
            let mut st = tx.prepare(
                "SELECT m.id, m.thread_id FROM snoozes z
                 CROSS JOIN messages m ON m.account_id = z.account_id AND m.message_id = z.key
                 WHERE z.until <= ?1
                 UNION ALL
                 SELECT m.id, m.thread_id FROM snoozes z
                 CROSS JOIN messages m ON m.id = z.key AND m.message_id IS NULL AND m.account_id = z.account_id
                 WHERE z.until <= ?1",
            )?;
            st.query_map([now], |r| Ok((MessageId::new(r.get::<_, String>(0)?), ThreadId::new(r.get::<_, String>(1)?))))?
                .collect::<Result<_, _>>()?
        };
        tx.execute("DELETE FROM snoozes WHERE until <= ?1", [now])?;
        let mut woke = Vec::with_capacity(woke_rows.len());
        let mut threads = Vec::with_capacity(woke_rows.len());
        for (id, tid) in woke_rows {
            tx.execute("UPDATE messages SET flags = flags & ~1 WHERE id = ?1", [id.as_str()])?;
            woke.push(id);
            threads.push(tid);
        }
        if !threads.is_empty() {
            views::refresh_needs_reply_threads_conn(&tx, &threads)?;
        }
        tx.commit()?;
        Ok(woke)
    }

    /// The soonest snooze end, for the next wake.
    pub fn next_wake(&self) -> Result<Option<i64>> {
        Ok(self.conn.query_row("SELECT MIN(until) FROM snoozes", [], |r| r.get(0))?)
    }

    /// Every snooze as (Message-ID or local id, account, until), for the encrypted vault.
    pub fn snoozes(&self) -> Result<Vec<(String, AccountId, i64)>> {
        let mut st = self.conn.prepare("SELECT key, account_id, until FROM snoozes ORDER BY until")?;
        Ok(st.query_map([], |r| Ok((r.get(0)?, AccountId::new(r.get::<_, String>(1)?), r.get(2)?)))?.collect::<Result<_, _>>()?)
    }

    /// Sets a snooze by its vault key (from another Mac). `key` is the Message-ID or local id.
    pub fn put_snooze(&self, key: &str, account: &AccountId, until: i64, now: i64) -> Result<()> {
        self.conn.execute(
            "INSERT INTO snoozes (key, account_id, message_id, until, created_at) VALUES (?1, ?2, NULL, ?3, ?4)
             ON CONFLICT(key) DO UPDATE SET until = ?3, account_id = ?2",
            params![key, account.as_str(), until, now],
        )?;
        let affected = self.threads_for_snooze_key(account, key)?;
        if !affected.is_empty() {
            views::refresh_needs_reply_threads_conn(&self.conn, &affected)?;
        }
        Ok(())
    }

    /// Ends a snooze by its vault key (woken or undone on another Mac).
    pub fn delete_snooze_key(&self, key: &str, account: &AccountId) -> Result<bool> {
        let removed = self.conn.execute("DELETE FROM snoozes WHERE key = ?1 AND account_id = ?2", params![key, account.as_str()])? > 0;
        if removed {
            let affected = self.threads_for_snooze_key(account, key)?;
            if !affected.is_empty() {
                views::refresh_needs_reply_threads_conn(&self.conn, &affected)?;
            }
        }
        Ok(removed)
    }

    // ───────────────────────────── key/value ─────────────────────────────

    /// A small value kept on this Mac (vault state, cached limits, preferences).
    pub fn kv(&self, key: &str) -> Result<Option<String>> {
        Ok(self.conn.query_row("SELECT value FROM kv WHERE key = ?1", [key], |r| r.get(0)).optional()?)
    }

    pub fn set_kv(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute("INSERT INTO kv (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = ?2", params![key, value])?;
        Ok(())
    }

    pub fn delete_kv(&self, key: &str) -> Result<()> {
        self.conn.execute("DELETE FROM kv WHERE key = ?1", [key])?;
        Ok(())
    }

    /// Every key starting with `prefix`, with its value.
    pub fn kv_prefix(&self, prefix: &str) -> Result<Vec<(String, String)>> {
        let mut st = self.conn.prepare("SELECT key, value FROM kv WHERE substr(key, 1, length(?1)) = ?1 ORDER BY key")?;
        Ok(st.query_map([prefix], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?)
    }

    /// A JSON value from the key/value table.
    pub fn kv_json<T: serde::de::DeserializeOwned>(&self, key: &str) -> Result<Option<T>> {
        Ok(self.kv(key)?.map(|v| serde_json::from_str(&v)).transpose()?)
    }

    pub fn set_kv_json<T: serde::Serialize>(&self, key: &str, value: &T) -> Result<()> {
        self.set_kv(key, &serde_json::to_string(value)?)
    }

    // ───────────────────────────── rules ─────────────────────────────

    /// Every rule as (id, JSON body), in the order the person arranged them.
    pub fn rules(&self) -> Result<Vec<(String, String)>> {
        let mut st = self.conn.prepare("SELECT id, body FROM rules ORDER BY position, updated_at, id")?;
        Ok(st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?)
    }

    pub fn put_rule(&self, id: &str, body: &str, position: i64, now: i64) -> Result<()> {
        self.conn.execute(
            "INSERT INTO rules (id, body, position, updated_at) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(id) DO UPDATE SET body = ?2, position = ?3, updated_at = ?4",
            params![id, body, position, now],
        )?;
        Ok(())
    }

    pub fn delete_rule(&self, id: &str) -> Result<bool> {
        Ok(self.conn.execute("DELETE FROM rules WHERE id = ?1", [id])? > 0)
    }

    // ───────────────────────────── identities (vault) ─────────────────────────────

    /// Removes one sending identity (deleted on another Mac).
    pub fn delete_identity(&self, account: &AccountId, email: &str) -> Result<bool> {
        let removed =
            self.conn.execute("DELETE FROM identities WHERE account_id = ?1 AND email = ?2", params![account.as_str(), email])? > 0;
        if removed {
            views::rebuild_views_for_identity_change(&self.conn)?;
        }
        Ok(removed)
    }

    // ───────────────────────────── drafts and the outbox ─────────────────────────────

    /// Saves a draft (insert or replace). Drafts never leave this Mac until sent.
    pub fn save_draft(&self, d: &Draft) -> Result<()> {
        self.conn.execute(
            "INSERT INTO drafts (id, account_id, kind, from_name, from_email, to_list, cc_list, bcc_list, subject, body,
                                 markdown, attachments_json, in_reply_to, refs, source_id, state, send_at, error, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)
             ON CONFLICT(id) DO UPDATE SET account_id = ?2, kind = ?3, from_name = ?4, from_email = ?5, to_list = ?6,
                 cc_list = ?7, bcc_list = ?8, subject = ?9, body = ?10, markdown = ?11, attachments_json = ?12,
                 in_reply_to = ?13, refs = ?14, source_id = ?15, state = ?16, send_at = ?17, error = ?18, updated_at = ?19",
            params![
                d.id,
                d.account.as_str(),
                d.kind.as_str(),
                d.from.name,
                d.from.email,
                d.to,
                d.cc,
                d.bcc,
                d.subject,
                d.body,
                d.markdown,
                serde_json::to_string(&d.attachments)?,
                d.in_reply_to,
                serde_json::to_string(&d.references)?,
                d.source.as_ref().map(|s| s.as_str().to_owned()),
                d.state.as_str(),
                d.send_at,
                d.error,
                d.updated_at,
            ],
        )?;
        Ok(())
    }

    pub fn draft(&self, id: &str) -> Result<Option<Draft>> {
        Ok(self.conn.query_row(&format!("SELECT {DRAFT_COLS} FROM drafts WHERE id = ?1"), [id], draft_row).optional()?)
    }

    /// Every draft, newest first.
    pub fn drafts(&self) -> Result<Vec<Draft>> {
        let mut st = self.conn.prepare(&format!("SELECT {DRAFT_COLS} FROM drafts ORDER BY updated_at DESC"))?;
        Ok(st.query_map([], draft_row)?.collect::<Result<_, _>>()?)
    }

    pub fn delete_draft(&self, id: &str) -> Result<()> {
        self.conn.execute("DELETE FROM drafts WHERE id = ?1", [id])?;
        Ok(())
    }

    /// Queues a draft to go out at `send_at` (the end of the undo window).
    pub fn queue_draft(&self, id: &str, send_at: i64) -> Result<()> {
        self.conn.execute("UPDATE drafts SET state = 'queued', send_at = ?2, error = NULL WHERE id = ?1", params![id, send_at])?;
        Ok(())
    }

    /// Undo send: takes a queued (or scheduled) draft back while the outbox hasn't claimed it.
    /// Returns whether it was still waiting (false: it is already being sent or is gone).
    pub fn unqueue_draft(&self, id: &str) -> Result<bool> {
        Ok(self
            .conn
            .execute("UPDATE drafts SET state = 'draft', send_at = NULL WHERE id = ?1 AND state IN ('queued', 'scheduled')", [id])?
            == 1)
    }

    /// Send later: the draft goes out at `at` (unix seconds).
    pub fn schedule_draft(&self, id: &str, at: i64, now: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE drafts SET state = 'scheduled', send_at = ?2, error = NULL, updated_at = ?3 WHERE id = ?1",
            params![id, at, now],
        )?;
        Ok(())
    }

    /// Every scheduled draft, soonest first.
    pub fn scheduled_drafts(&self) -> Result<Vec<Draft>> {
        let mut st = self.conn.prepare(&format!("SELECT {DRAFT_COLS} FROM drafts WHERE state = 'scheduled' ORDER BY send_at"))?;
        Ok(st.query_map([], draft_row)?.collect::<Result<_, _>>()?)
    }

    /// Claims one scheduled draft to hand to a provider that holds mail until its time. `None`
    /// when it was cancelled or claimed meanwhile.
    pub fn claim_scheduled(&mut self, id: &str) -> Result<Option<Draft>> {
        let tx = self.conn.transaction()?;
        let n = tx.execute("UPDATE drafts SET state = 'sending' WHERE id = ?1 AND state = 'scheduled'", [id])?;
        let d = if n == 1 {
            tx.query_row(&format!("SELECT {DRAFT_COLS} FROM drafts WHERE id = ?1"), [id], draft_row).optional()?
        } else {
            None
        };
        tx.commit()?;
        Ok(d)
    }

    /// Claims every queued draft whose undo window has passed at `now`, marking it `sending`.
    /// The claim is atomic, so an undo racing the outbox either wins or finds it gone.
    pub fn claim_due(&mut self, now: i64) -> Result<Vec<Draft>> {
        let tx = self.conn.transaction()?;
        let due: Vec<Draft> = {
            let mut st = tx.prepare(&format!(
                "SELECT {DRAFT_COLS} FROM drafts WHERE state IN ('queued', 'scheduled') AND send_at <= ?1 ORDER BY send_at"
            ))?;
            st.query_map([now], draft_row)?.collect::<Result<_, _>>()?
        };
        for d in &due {
            tx.execute("UPDATE drafts SET state = 'sending' WHERE id = ?1", [&d.id])?;
        }
        tx.commit()?;
        Ok(due.into_iter().map(|d| Draft { state: DraftState::Sending, ..d }).collect())
    }

    /// The earliest `send_at` of a queued draft, for the outbox's next wake.
    pub fn next_due(&self) -> Result<Option<i64>> {
        Ok(self.conn.query_row("SELECT MIN(send_at) FROM drafts WHERE state IN ('queued', 'scheduled')", [], |r| r.get(0))?)
    }

    /// A send failed: back to a draft the person can fix, with the reason.
    pub fn fail_draft(&self, id: &str, error: &str) -> Result<()> {
        self.conn.execute("UPDATE drafts SET state = 'failed', send_at = NULL, error = ?2 WHERE id = ?1", params![id, error])?;
        Ok(())
    }

    /// Every draft waiting in the Outbox (queued, sending, failed, or scheduled), newest first.
    pub fn outbox_drafts(&self) -> Result<Vec<Draft>> {
        let mut st = self.conn.prepare(&format!(
            "SELECT {DRAFT_COLS} FROM drafts WHERE state IN ('queued', 'sending', 'failed', 'scheduled') ORDER BY updated_at DESC"
        ))?;
        Ok(st.query_map([], draft_row)?.collect::<Result<_, _>>()?)
    }

    /// Re-queues a sending or failed draft for automatic retry at `send_at` (offline or HTTP 429).
    pub fn defer_draft(&self, id: &str, send_at: i64, reason: Option<&str>) -> Result<()> {
        self.conn.execute("UPDATE drafts SET state = 'queued', send_at = ?2, error = ?3 WHERE id = ?1", params![id, send_at, reason])?;
        Ok(())
    }

    /// Re-queues every failed or queued draft for `account` so Outbox auto-retries once credentials
    /// update or a rate-limit window clears.
    pub fn requeue_account_drafts(&self, account: &AccountId, send_at: i64) -> Result<usize> {
        Ok(self.conn.execute(
            "UPDATE drafts SET state = 'queued', send_at = ?2, error = NULL WHERE account_id = ?1 AND state IN ('failed', 'queued')",
            params![account.as_str(), send_at],
        )?)
    }

    /// Makes every deferred queued draft (offline or transient retry backoff) immediately claimable
    /// at `now` without disturbing scheduled sends or drafts still in their undo window.
    pub fn requeue_deferred_drafts(&self, now: i64) -> Result<usize> {
        Ok(self
            .conn
            .execute("UPDATE drafts SET send_at = ?1, error = NULL WHERE state = 'queued' AND error IS NOT NULL AND send_at > ?1", [now])?)
    }

    /// After a crash mid-send, a `sending` draft may or may not have gone out. It becomes a failed
    /// draft (never resent on its own) so the person checks Sent before sending it again.
    pub fn fail_interrupted(&self) -> Result<usize> {
        Ok(self.conn.execute(
            "UPDATE drafts SET state = 'failed', send_at = NULL,
                 error = 'Penmail quit while sending this. Check Sent before sending it again.'
             WHERE state = 'sending'",
            [],
        )?)
    }

    // ───────────────────────────── identities ─────────────────────────────

    pub fn upsert_identity(&self, i: &Identity) -> Result<i64> {
        let existed: bool = self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM identities WHERE account_id = ?1 AND email = ?2)",
            params![i.account.as_str(), i.email],
            |r| r.get(0),
        )?;
        self.conn.execute(
            "INSERT INTO identities (account_id, email, name, signature, is_default) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(account_id, email) DO UPDATE SET name = ?3, signature = ?4, is_default = ?5",
            params![i.account.as_str(), i.email, i.name, i.signature, i.is_default],
        )?;
        let id = self.conn.query_row(
            "SELECT id FROM identities WHERE account_id = ?1 AND email = ?2",
            params![i.account.as_str(), i.email],
            |r| r.get(0),
        )?;
        if !existed {
            views::rebuild_views_for_identity_change(&self.conn)?;
        }
        Ok(id)
    }

    pub fn identities(&self, account: &AccountId) -> Result<Vec<Identity>> {
        let mut st = self.conn.prepare(
            "SELECT id, account_id, email, name, signature, is_default FROM identities WHERE account_id = ?1 ORDER BY is_default DESC, email",
        )?;
        let rows = st.query_map([account.as_str()], |r| {
            Ok(Identity {
                id: r.get(0)?,
                account: AccountId::new(r.get::<_, String>(1)?),
                email: r.get(2)?,
                name: r.get(3)?,
                signature: r.get(4)?,
                is_default: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The identity to reply as for a message: the account identity whose address the message
    /// was sent to, else the account's default.
    pub fn reply_identity(&self, msg: &MessageMeta) -> Result<Option<Identity>> {
        let ids = self.identities(&msg.account)?;
        let to: Vec<&str> = msg.to.iter().chain(&msg.cc).map(|a| a.email.as_str()).collect();
        Ok(ids
            .iter()
            .find(|i| to.iter().any(|t| t.eq_ignore_ascii_case(&i.email)))
            .or_else(|| ids.iter().find(|i| i.is_default))
            .or(ids.first())
            .cloned())
    }

    // ───────────────────────────── local contacts index ─────────────────────────────

    /// Records sent recipients in the local contacts index so autocomplete ranks them first.
    pub fn record_contacts_sent(&mut self, account: &AccountId, addrs: &[Address], now: i64) -> Result<()> {
        let tx = self.conn.transaction()?;
        for addr in addrs {
            record_contact_tx(&tx, account, addr, now, false)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Searches local contacts by name or address, ranked by recency and message count per account.
    /// Excludes the user's own connected account addresses.
    pub fn search_contacts(&self, query: &str, limit: usize) -> Result<Vec<Contact>> {
        let q = query.trim().to_ascii_lowercase();
        let pat = format!("%{q}%");
        let mut st = self.conn.prepare(
            "SELECT c.account_id, c.email, c.name, c.last_seen, c.msg_count, c.hour_hist
             FROM contacts c
             WHERE (?1 = '' OR lower(c.email) LIKE ?2 OR lower(coalesce(c.name, '')) LIKE ?2)
               AND NOT EXISTS (SELECT 1 FROM accounts a WHERE lower(a.email) = c.email)
             ORDER BY c.last_seen DESC, c.msg_count DESC
             LIMIT ?3",
        )?;
        let rows = st.query_map(params![q, pat, limit as i64], contact_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// All recent local contacts across accounts (excluding own addresses), newest first.
    pub fn contacts(&self, limit: usize) -> Result<Vec<Contact>> {
        self.search_contacts("", limit)
    }

    /// The account most recently used to correspond with `domain` (e.g. `brightwater.example`).
    pub fn last_account_for_domain(&self, domain: &str) -> Result<Option<AccountId>> {
        let suffix = format!("%@{}", domain.trim().to_ascii_lowercase());
        Ok(self
            .conn
            .query_row("SELECT account_id FROM contacts WHERE email LIKE ?1 ORDER BY last_seen DESC LIMIT 1", [suffix], |r| {
                Ok(AccountId::new(r.get::<_, String>(0)?))
            })
            .optional()?)
    }

    /// Typical UTC hour (0..23) when `email` sends mail, derived strictly from local headers.
    pub fn contact_typical_hour(&self, email: &str) -> Result<Option<u8>> {
        let addr = email.trim().to_ascii_lowercase();
        let mut st = self.conn.prepare("SELECT hour_hist FROM contacts WHERE email = ?1")?;
        let mut combined = [0u32; 24];
        let mut total = 0u32;
        for hist_json in st.query_map([addr], |r| r.get::<_, String>(0))? {
            if let Ok(vec) = serde_json::from_str::<Vec<u32>>(&hist_json?) {
                for (h, &cnt) in vec.iter().take(24).enumerate() {
                    combined[h] = combined[h].saturating_add(cnt);
                    total = total.saturating_add(cnt);
                }
            }
        }
        if total == 0 {
            return Ok(None);
        }
        let best = combined.iter().enumerate().max_by_key(|&(_, &c)| c).map(|(h, _)| h as u8);
        Ok(best)
    }

    // ───────────────────────────── templates (Plus, vault-synced) ─────────────────────────────

    /// Every saved template, ordered by shortcut then title.
    pub fn templates(&self) -> Result<Vec<Template>> {
        let mut st = self.conn.prepare("SELECT id, title, shortcut, body, updated_at FROM templates ORDER BY shortcut, title, id")?;
        let rows = st.query_map([], |r| {
            Ok(Template { id: r.get(0)?, title: r.get(1)?, shortcut: r.get(2)?, body: r.get(3)?, updated_at: r.get(4)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn put_template(&self, t: &Template) -> Result<()> {
        self.conn.execute(
            "INSERT INTO templates (id, title, shortcut, body, updated_at) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(id) DO UPDATE SET title = ?2, shortcut = ?3, body = ?4, updated_at = ?5",
            params![t.id, t.title, t.shortcut, t.body, t.updated_at],
        )?;
        Ok(())
    }

    pub fn delete_template(&self, id: &str) -> Result<bool> {
        Ok(self.conn.execute("DELETE FROM templates WHERE id = ?1", [id])? > 0)
    }

    // ───────────────────────────── inbox-zero local stats ─────────────────────────────

    /// Number of messages archived on or after `since` (typically local midnight), excluding
    /// cancelled, failed, or subsequently restored archive ops. Computed locally only.
    pub fn archived_today(&self, since: i64) -> Result<u32> {
        let n: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM ops o
             WHERE o.kind = 'move'
               AND o.state NOT IN ('cancelled', 'failed')
               AND o.created_at >= ?1
               AND (
                    (json_extract(o.action, '$.kind') = 'move_to_role' AND json_extract(o.action, '$.role') = 'archive')
                 OR (json_extract(o.action, '$.kind') = 'move_to'
                     AND EXISTS (SELECT 1 FROM mailboxes mb WHERE mb.id = json_extract(o.action, '$.mailbox') AND mb.role = 'archive'))
               )
               AND NOT EXISTS (
                    SELECT 1 FROM ops r
                    WHERE r.message_id = o.message_id
                      AND r.kind = 'restore'
                      AND r.state NOT IN ('cancelled', 'failed')
                      AND r.id > o.id
               )",
            [since],
            |r| r.get(0),
        )?;
        Ok(n.max(0) as u32)
    }

    /// Median elapsed seconds between a received message and the user's reply in the same thread
    /// for replies sent on or after `since` (e.g. last 30 days). Returns `None` when there is no
    /// reply data yet. Computed strictly on-device.
    pub fn median_reply_secs(&self, since: i64) -> Result<Option<i64>> {
        let mut own = std::collections::HashSet::<String>::new();
        {
            let mut st = self.conn.prepare("SELECT lower(email) FROM accounts UNION SELECT lower(email) FROM identities")?;
            for r in st.query_map([], |r| r.get::<_, String>(0))? {
                own.insert(r?);
            }
        }
        let sent: Vec<(String, String, i64)> = {
            let mut st = self.conn.prepare(
                "SELECT s.id, s.thread_id, s.date
                 FROM messages s
                 JOIN mailboxes mb ON mb.id = s.mailbox_id
                 WHERE mb.role = 'sent'
                   AND s.hidden_by IS NULL
                   AND (s.flags & 16) = 0
                   AND s.date >= ?1",
            )?;
            st.query_map([since], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<_>>()?
        };
        if sent.is_empty() {
            return Ok(None);
        }
        let mut prev_st = self.conn.prepare(
            "SELECT mb.role, m.from_email, m.date
             FROM messages m
             JOIN mailboxes mb ON mb.id = m.mailbox_id
             WHERE m.thread_id = ?1
               AND m.id != ?2
               AND m.date < ?3
               AND m.hidden_by IS NULL
               AND (m.flags & 16) = 0
               AND mb.role NOT IN ('drafts', 'trash', 'junk')
             ORDER BY m.date DESC
             LIMIT 1",
        )?;
        let mut deltas = Vec::new();
        for (id, thread_id, sent_date) in sent {
            let prev: Option<(String, Option<String>, i64)> =
                prev_st.query_row(params![thread_id, id, sent_date], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional()?;
            if let Some((role, from_email, recv_date)) = prev {
                if role == "sent" {
                    continue;
                }
                if from_email.as_deref().is_some_and(|e| own.contains(&e.trim().to_ascii_lowercase())) {
                    continue;
                }
                let delta = sent_date - recv_date;
                if delta > 0 {
                    deltas.push(delta);
                }
            }
        }
        if deltas.is_empty() {
            return Ok(None);
        }
        deltas.sort_unstable();
        let mid = deltas.len() / 2;
        let median = if deltas.len() % 2 == 1 { deltas[mid] } else { (deltas[mid - 1] + deltas[mid]) / 2 };
        Ok(Some(median))
    }
}

fn record_contact_tx(tx: &rusqlite::Transaction<'_>, account: &AccountId, addr: &Address, date: i64, record_hour: bool) -> Result<()> {
    let email = addr.email.trim().to_ascii_lowercase();
    if email.is_empty() || !email.contains('@') {
        return Ok(());
    }
    let name = addr.name.as_deref().map(str::trim).filter(|n| !n.is_empty());
    let existing_hist: Option<String> = tx
        .query_row("SELECT hour_hist FROM contacts WHERE account_id = ?1 AND email = ?2", params![account.as_str(), &email], |r| r.get(0))
        .optional()?;
    let hist_json = if record_hour && date > 0 {
        let mut hist = existing_hist.as_deref().and_then(|s| serde_json::from_str::<Vec<u32>>(s).ok()).unwrap_or_default();
        if hist.len() < 24 {
            hist.resize(24, 0);
        }
        let hour = (date.rem_euclid(86_400) / 3600) as usize;
        hist[hour] = hist[hour].saturating_add(1);
        serde_json::to_string(&hist)?
    } else {
        existing_hist.unwrap_or_else(|| "[]".into())
    };
    tx.execute(
        "INSERT INTO contacts (account_id, email, name, last_seen, msg_count, hour_hist)
         VALUES (?1, ?2, ?3, ?4, 1, ?5)
         ON CONFLICT(account_id, email) DO UPDATE SET
             name = COALESCE(?3, contacts.name),
             last_seen = MAX(contacts.last_seen, ?4),
             msg_count = contacts.msg_count + 1,
             hour_hist = ?5",
        params![account.as_str(), email, name, date, hist_json],
    )?;
    Ok(())
}

fn contact_row(r: &Row<'_>) -> rusqlite::Result<Contact> {
    let hist_str: String = r.get(5)?;
    let typical_hour = serde_json::from_str::<Vec<u32>>(&hist_str)
        .ok()
        .and_then(|v| v.iter().enumerate().filter(|&(_, &c)| c > 0).max_by_key(|&(_, &c)| c).map(|(h, _)| h as u8));
    Ok(Contact {
        account: AccountId::new(r.get::<_, String>(0)?),
        email: r.get(1)?,
        name: r.get(2)?,
        last_seen: r.get(3)?,
        msg_count: r.get(4)?,
        typical_hour,
    })
}

fn op_kind(a: &MailAction) -> &'static str {
    match a {
        MailAction::Seen { .. } => "seen",
        MailAction::Flagged { .. } => "flagged",
        MailAction::MoveToRole { .. } | MailAction::MoveTo { .. } => "move",
        MailAction::CopyThenArchive { .. } => "cross_move",
        MailAction::Expunge => "expunge",
        MailAction::Restore { .. } => "restore",
    }
}

const OP_COLS: &str = "id, message_id, account_id, action, mailbox_id, remote_name, uid, remote_id, header_id, flags_before, state,
     attempts, dest, error, created_at";

fn op_row(r: &Row<'_>) -> rusqlite::Result<Op> {
    let action: String = r.get(3)?;
    Ok(Op {
        id: r.get(0)?,
        message: MessageId::new(r.get::<_, String>(1)?),
        account: AccountId::new(r.get::<_, String>(2)?),
        action: serde_json::from_str(&action)
            .map_err(|e| rusqlite::Error::FromSqlConversionFailure(3, rusqlite::types::Type::Text, Box::new(e)))?,
        mailbox: MailboxId::new(r.get::<_, String>(4)?),
        remote_name: r.get(5)?,
        uid: r.get(6)?,
        remote_id: r.get(7)?,
        header_id: r.get(8)?,
        flags_before: Flags::from_bits(r.get(9)?),
        state: OpState::parse(&r.get::<_, String>(10)?),
        attempts: r.get(11)?,
        dest: r.get(12)?,
        error: r.get(13)?,
        created_at: r.get(14)?,
    })
}

const DRAFT_COLS: &str = "id, account_id, kind, from_name, from_email, to_list, cc_list, bcc_list, subject, body,
     markdown, attachments_json, in_reply_to, refs, source_id, state, send_at, error, updated_at";

fn draft_row(r: &Row<'_>) -> rusqlite::Result<Draft> {
    Ok(Draft {
        id: r.get(0)?,
        account: AccountId::new(r.get::<_, String>(1)?),
        kind: DraftKind::parse(&r.get::<_, String>(2)?),
        from: Address { name: r.get(3)?, email: r.get(4)? },
        to: r.get(5)?,
        cc: r.get(6)?,
        bcc: r.get(7)?,
        subject: r.get(8)?,
        body: r.get(9)?,
        markdown: r.get(10)?,
        attachments: json_col::<Vec<DraftAttachment>>(r, 11)?,
        in_reply_to: r.get(12)?,
        references: json_col(r, 13)?,
        source: r.get::<_, Option<String>>(14)?.map(MessageId::new),
        state: DraftState::parse(&r.get::<_, String>(15)?),
        send_at: r.get(16)?,
        error: r.get(17)?,
        updated_at: r.get(18)?,
    })
}

const MSG_COLS: &str = "m.id, m.account_id, m.mailbox_id, m.uid, m.remote_id, m.message_id, m.in_reply_to, m.refs, m.thread_id,
     m.from_name, m.from_email, m.to_json, m.cc_json, m.subject, m.snippet, m.date, m.flags, m.size, m.has_attachments";
const MSG_N: usize = 19;

fn json_col<T: serde::de::DeserializeOwned + Default>(r: &Row<'_>, i: usize) -> rusqlite::Result<T> {
    let s: String = r.get(i)?;
    Ok(serde_json::from_str(&s).unwrap_or_default())
}

fn message_row(r: &Row<'_>) -> rusqlite::Result<MessageMeta> {
    let from_email: Option<String> = r.get(10)?;
    let from_name: Option<String> = r.get(9)?;
    Ok(MessageMeta {
        id: MessageId::new(r.get::<_, String>(0)?),
        account: AccountId::new(r.get::<_, String>(1)?),
        mailbox: MailboxId::new(r.get::<_, String>(2)?),
        uid: r.get(3)?,
        remote_id: r.get(4)?,
        message_id: r.get(5)?,
        in_reply_to: r.get(6)?,
        references: json_col(r, 7)?,
        thread: ThreadId::new(r.get::<_, String>(8)?),
        from: from_email.map(|e| Address { name: from_name, email: e }),
        to: json_col(r, 11)?,
        cc: json_col(r, 12)?,
        subject: r.get(13)?,
        snippet: r.get(14)?,
        date: r.get(15)?,
        flags: Flags::from_bits(r.get(16)?),
        size: r.get(17)?,
        has_attachments: r.get(18)?,
    })
}

fn mailbox_row(r: &Row<'_>) -> rusqlite::Result<Mailbox> {
    Ok(Mailbox {
        id: MailboxId::new(r.get::<_, String>(0)?),
        account: AccountId::new(r.get::<_, String>(1)?),
        remote_name: r.get(2)?,
        name: r.get(3)?,
        role: MailboxRole::parse(&r.get::<_, String>(4)?),
        uid_validity: r.get(5)?,
        unread: r.get(6)?,
        total: r.get(7)?,
    })
}

/// Finds the thread a message belongs to: the thread of the first stored message whose
/// Message-ID is in its References/In-Reply-To, or of a stored reply that references it, else
/// a new thread named after its own (or root) Message-ID.
fn resolve_thread(conn: &Connection, m: &MessageMeta) -> rusqlite::Result<ThreadId> {
    // A provider's own conversation id (Graph `conversationId`, Gmail `threadId`) is the thread.
    if m.thread.as_str().starts_with("conv:") || m.thread.as_str().starts_with("gthr:") {
        return Ok(m.thread.clone());
    }
    let mut refs: Vec<&str> = m.references.iter().map(String::as_str).collect();
    if let Some(irt) = m.in_reply_to.as_deref()
        && !refs.contains(&irt)
    {
        refs.push(irt);
    }
    if !refs.is_empty() {
        let mut st = conn.prepare_cached("SELECT thread_id FROM messages WHERE message_id = ?1 AND account_id = ?2 LIMIT 1")?;
        for r in &refs {
            let found: Option<String> = st.query_row(params![r, m.account.as_str()], |row| row.get(0)).optional()?;
            if let Some(t) = found {
                return Ok(ThreadId::new(t));
            }
        }
    }
    if let Some(own) = m.message_id.as_deref() {
        let found: Option<String> = conn
            .prepare_cached(
                "SELECT thread_id FROM messages WHERE account_id = ?1 AND in_reply_to = ?2 AND in_reply_to IS NOT NULL LIMIT 1",
            )?
            .query_row(params![m.account.as_str(), own], |row| row.get(0))
            .optional()?;
        if let Some(t) = found {
            return Ok(ThreadId::new(t));
        }
        let found: Option<String> = conn
            .prepare_cached(
                "SELECT m.thread_id FROM message_refs r
                 JOIN messages m ON m.id = r.message_id
                 WHERE r.account_id = ?1 AND r.ref = ?2
                 LIMIT 1",
            )?
            .query_row(params![m.account.as_str(), own], |row| row.get(0))
            .optional()?;
        if let Some(t) = found {
            return Ok(ThreadId::new(t));
        }
    }
    Ok(ThreadId::new(refs.first().copied().or(m.message_id.as_deref()).unwrap_or(m.id.as_str())))
}

fn folder_predicate(f: &str, args: &mut Vec<String>) -> String {
    let arg = |v: String, args: &mut Vec<String>| {
        args.push(v);
        format!("?{}", args.len() + 1)
    };
    if f == "snoozed" {
        return "EXISTS (SELECT 1 FROM snoozes z WHERE z.account_id = m.account_id AND z.key = coalesce(m.message_id, m.id))".into();
    }
    let role = match f {
        "inbox" => "inbox",
        "sent" => "sent",
        "drafts" | "draft" => "drafts",
        "archive" | "archived" => "archive",
        "trash" | "deleted" => "trash",
        "junk" | "spam" => "junk",
        _ => "",
    };
    let p = arg(f.to_owned(), args);
    let r = arg(role.to_owned(), args);
    format!("(mb.role = {r} OR lower(mb.remote_name) = {p} OR lower(mb.name) = {p})")
}

fn build_query_where(q: &query::Query, now: i64, has_bodies: bool, prefer_date_order: bool, args: &mut Vec<String>) -> String {
    if !q.or_branches.is_empty() {
        let parts: Vec<String> =
            q.or_branches.iter().map(|b| format!("({})", build_query_where(b, now, has_bodies, false, args))).collect();
        return parts.join(" OR ");
    }
    let mut conds: Vec<String> = Vec::new();
    let arg = |v: String, args: &mut Vec<String>| {
        args.push(v);
        format!("?{}", args.len() + 1)
    };
    let rowid_lhs = if prefer_date_order { "+m.rowid" } else { "m.rowid" };
    let either = if has_bodies {
        "SELECT rowid FROM messages_fts WHERE messages_fts MATCH {p} UNION SELECT rowid FROM bodies_fts WHERE bodies_fts MATCH {p}"
    } else {
        "SELECT rowid FROM messages_fts WHERE messages_fts MATCH {p}"
    };
    if !has_bodies {
        // When no bodies are indexed, combine positive free words and header field operators into
        // one FTS5 MATCH so FTS5 intersects posting lists natively instead of intersecting two
        // separate temp B-trees.
        let mut fts_parts: Vec<String> = Vec::new();
        for w in &q.words {
            if let Some(m) = query::word_match(w) {
                fts_parts.push(format!("({m})"));
            }
        }
        if let Some(fm) = query::field_match(q) {
            fts_parts.push(format!("({fm})"));
        }
        if !fts_parts.is_empty() {
            let p = arg(fts_parts.join(" AND "), args);
            conds.push(format!("{rowid_lhs} IN (SELECT rowid FROM messages_fts WHERE messages_fts MATCH {p})"));
        }
    } else {
        for w in &q.words {
            if let Some(m) = query::word_match(w) {
                let p = arg(m, args);
                conds.push(format!("{rowid_lhs} IN ({})", either.replace("{p}", &p)));
            }
        }
        if let Some(m) = query::field_match(q) {
            let p = arg(m, args);
            conds.push(format!("{rowid_lhs} IN (SELECT rowid FROM messages_fts WHERE messages_fts MATCH {p})"));
        }
    }
    for w in &q.not_words {
        if let Some(m) = query::word_match(w) {
            let p = arg(m, args);
            conds.push(format!("m.rowid NOT IN ({})", either.replace("{p}", &p)));
        }
    }
    for acct in &q.account {
        let p = arg(format!("%{}%", acct.to_ascii_lowercase()), args);
        conds.push(format!("(lower(a.email) LIKE {p} OR lower(coalesce(a.display_name, '')) LIKE {p} OR lower(a.provider) LIKE {p})"));
    }
    for acct in &q.not_account {
        let p = arg(format!("%{}%", acct.to_ascii_lowercase()), args);
        conds.push(format!("NOT (lower(a.email) LIKE {p} OR lower(coalesce(a.display_name, '')) LIKE {p} OR lower(a.provider) LIKE {p})"));
    }
    for f in &q.filename {
        conds.push("m.has_attachments = 1".into());
        if let Some(m) = query::word_match(f) {
            let p = arg(m, args);
            conds.push(format!("m.rowid IN ({})", either.replace("{p}", &p)));
        }
    }
    for lbl in &q.label {
        let p = arg(format!("%{lbl}%"), args);
        let exact = arg(lbl.clone(), args);
        conds.push(format!("(lower(mb.remote_name) LIKE {p} OR lower(mb.name) LIKE {p} OR mb.role = {exact})"));
    }
    for lbl in &q.not_label {
        let p = arg(format!("%{lbl}%"), args);
        let exact = arg(lbl.clone(), args);
        conds.push(format!("NOT (lower(mb.remote_name) LIKE {p} OR lower(mb.name) LIKE {p} OR mb.role = {exact})"));
    }
    if let Some(h) = q.has_attachment {
        conds.push(format!("m.has_attachments = {}", h as i32));
    }
    if let Some(pdf) = q.has_pdf {
        let p = arg("\"pdf\"*".into(), args);
        if pdf {
            conds.push(format!("(m.has_attachments = 1 AND m.rowid IN ({}))", either.replace("{p}", &p)));
        } else {
            conds.push(format!("NOT (m.has_attachments = 1 AND m.rowid IN ({}))", either.replace("{p}", &p)));
        }
    }
    if let Some(cal) = q.has_calendar {
        let p = arg("\"calendar\"* OR \"invite\"* OR \"ics\"*".into(), args);
        if cal {
            conds.push(format!("m.rowid IN ({})", either.replace("{p}", &p)));
        } else {
            conds.push(format!("m.rowid NOT IN ({})", either.replace("{p}", &p)));
        }
    }
    if let Some(u) = q.unread {
        conds.push(format!("(m.flags & 1) = {}", if u { 0 } else { 1 }));
    }
    if let Some(st) = q.starred {
        conds.push(format!("(m.flags & 2) = {}", if st { 2 } else { 0 }));
    }
    if let Some(nr) = q.needs_reply {
        if nr {
            conds.push(format!("({})", Store::NEEDS_REPLY_SQL));
        } else {
            conds.push(format!("NOT ({})", Store::NEEDS_REPLY_SQL));
        }
    }
    if let Some(f) = &q.folder {
        conds.push(folder_predicate(f, args));
    }
    for f in &q.not_folder {
        conds.push(format!("NOT ({})", folder_predicate(f, args)));
    }
    if let Some(after) = &q.after {
        if let Some(ts) = query::resolve_after(after, now) {
            conds.push(format!("m.date >= {ts}"));
        } else {
            conds.push("0 = 1".into());
        }
    }
    if let Some(before) = &q.before {
        if let Some(ts) = query::resolve_before(before, now) {
            conds.push(format!("m.date < {ts}"));
        } else {
            conds.push("0 = 1".into());
        }
    }
    if conds.is_empty() { "0 = 1".into() } else { conds.join(" AND ") }
}

/// Why a local address was mined as a potential shared mailbox candidate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CandidateReason {
    /// Appeared as `From` on messages in the parent's Sent folder.
    SentAs,
    /// Role-like address on one of the parent's own domains seen in headers.
    RoleAddress,
}

/// One candidate shared mailbox mined from local mail headers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SharedCandidate {
    pub email: String,
    pub name: Option<String>,
    pub count: u32,
    pub sent_count: u32,
    pub last_seen: i64,
    pub reason: CandidateReason,
}

fn is_excluded_candidate_local(local: &str) -> bool {
    const EXCLUDED: &[&str] =
        &["noreply", "no-reply", "no_reply", "donotreply", "do-not-reply", "mailer-daemon", "postmaster", "bounce", "bounces", "daemon"];
    EXCLUDED.iter().any(|p| local == *p || local.starts_with(&format!("{p}+")) || local.starts_with(&format!("{p}-")))
        || local.contains("noreply")
        || local.contains("no-reply")
}

fn is_role_local(local: &str) -> bool {
    const ROLES: &[&str] = &[
        "support",
        "info",
        "billing",
        "sales",
        "admin",
        "office",
        "accounts",
        "hello",
        "team",
        "help",
        "legal",
        "finance",
        "hr",
        "ops",
        "it",
        "security",
        "contact",
        "orders",
        "intake",
        "service",
        "desk",
        "helpdesk",
        "invoices",
        "payroll",
        "compliance",
        "privacy",
        "reception",
        "general",
        "dispatch",
        "clients",
        "customers",
    ];
    ROLES.iter().any(|r| local == *r || local.starts_with(&format!("{r}-")) || local.starts_with(&format!("{r}.")))
}

fn body_rel_path(id: &MessageId) -> String {
    let h: String = pm_crypto::sha256(id.as_str().as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
    format!("{}/{}.eml.pmv", &h[..2], &h[2..])
}

fn attachment_aad(id: &MessageId, att_id: &str) -> String {
    format!("att:{}:{att_id}", id.as_str())
}

fn attachment_rel_path(id: &MessageId, att_id: &str) -> String {
    let key = attachment_aad(id, att_id);
    let h: String = pm_crypto::sha256(key.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
    format!("att/{}/{}.bin.pmv", &h[..2], &h[2..])
}

#[cfg(test)]
mod tests;
