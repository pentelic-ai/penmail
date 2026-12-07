//! Package A inbox queries: Needs-reply heuristic, Starred, Smart views, cross-account merged
//! conversations, snoozed/scheduled grouping, mailbox trees, batch ops, and follow-up reminders.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet, VecDeque};

use pm_core::{AccountId, Address, MailAction, Mailbox, MailboxId, MessageId, MessageMeta, ThreadId};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};

use crate::{ListFilter, ListItem, MSG_COLS, MSG_N, Result, Store, mailbox_row, message_row};

pub(crate) const VIEW_DEPLOYS: i64 = 1;
pub(crate) const VIEW_RECEIPTS: i64 = 2;
pub(crate) const VIEW_CUSTOMERS: i64 = 4;
pub(crate) const VIEW_NEEDS_REPLY_BASE: i64 = 8;
pub(crate) const VIEW_FROM_OWN: i64 = 16;

/// Built-in cross-account smart views shown in the sidebar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SmartView {
    Customers,
    Receipts,
    DeploysAlerts,
    FollowUps,
}

impl SmartView {
    pub const ALL: [SmartView; 4] = [SmartView::Customers, SmartView::Receipts, SmartView::DeploysAlerts, SmartView::FollowUps];

    pub const fn title(self) -> &'static str {
        match self {
            Self::Customers => "Customers",
            Self::Receipts => "Receipts",
            Self::DeploysAlerts => "Deploys & alerts",
            Self::FollowUps => "Follow-ups",
        }
    }

    pub const fn slug(self) -> &'static str {
        match self {
            Self::Customers => "customers",
            Self::Receipts => "receipts",
            Self::DeploysAlerts => "deploys-alerts",
            Self::FollowUps => "follow-ups",
        }
    }
}

/// One snoozed row paired with its return timestamp (unix seconds).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnoozedEntry {
    pub item: ListItem,
    pub until: i64,
}

/// One mailbox participating in a cross-account merged conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergedAccount {
    pub account: AccountId,
    pub color: u8,
    pub email: String,
    pub count: u32,
}

/// A conversation grouped across one or more mailboxes by Message-ID / References.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergedConversation {
    pub item: ListItem,
    pub accounts: Vec<MergedAccount>,
    pub message_ids: Vec<MessageId>,
    pub thread_ids: Vec<ThreadId>,
}

impl MergedConversation {
    pub fn is_cross_account(&self) -> bool {
        self.accounts.len() > 1
    }
}

/// One message inside a cross-account merged timeline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThreadMessage {
    pub meta: MessageMeta,
    pub account_color: u8,
    pub account_email: String,
    pub merged_by_ref: bool,
}

/// A follow-up reminder ("remind me if no reply in N days", Plus).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FollowUp {
    pub id: String,
    pub account: AccountId,
    pub thread: ThreadId,
    /// Message to resurface as unread when `remind_at` passes without a reply.
    pub message_id: Option<MessageId>,
    /// RFC 5322 Message-ID used to detect incoming replies on the same thread.
    pub header_id: Option<String>,
    pub recipient: String,
    pub subject: String,
    pub snippet: String,
    pub sent_at: i64,
    pub remind_at: i64,
    /// True once `remind_at` elapsed with no reply and the thread resurfaced unread.
    pub triggered: bool,
}

const FOLLOWUP_PREFIX: &str = "followup.";
const FOLDER_ORDER_PREFIX: &str = "pref.folder_order.";

fn contains_ascii_ci(haystack: &str, needle_lower: &str) -> bool {
    let h = haystack.as_bytes();
    let n = needle_lower.as_bytes();
    if n.is_empty() {
        return true;
    }
    if n.len() > h.len() {
        return false;
    }
    let first = n[0];
    let end = h.len() - n.len();
    let mut i = 0;
    while i <= end {
        if h[i].to_ascii_lowercase() == first && h[i..i + n.len()].eq_ignore_ascii_case(n) {
            return true;
        }
        i += 1;
    }
    false
}

fn starts_with_ascii_ci(haystack: &str, prefix_lower: &str) -> bool {
    let h = haystack.as_bytes();
    let p = prefix_lower.as_bytes();
    h.len() >= p.len() && h[..p.len()].eq_ignore_ascii_case(p)
}

fn ends_with_ascii_ci(haystack: &str, suffix_lower: &str) -> bool {
    let h = haystack.as_bytes();
    let s = suffix_lower.as_bytes();
    h.len() >= s.len() && h[h.len() - s.len()..].eq_ignore_ascii_case(s)
}

pub(crate) fn is_automated_sender_parts(from_email: Option<&str>, from_name: Option<&str>) -> bool {
    let Some(email) = from_email else { return true };
    let email = email.trim();
    let (local, _domain) = email.split_once('@').unwrap_or((email, ""));
    const AUTO_LOCALS: &[&str] = &[
        "noreply",
        "no-reply",
        "no_reply",
        "donotreply",
        "do-not-reply",
        "notifications",
        "notification",
        "notify",
        "alerts",
        "alert",
        "mailer-daemon",
        "postmaster",
        "bounce",
        "bounces",
        "newsletter",
        "digest",
        "automated",
        "auto",
        "daemon",
        "payouts",
        "receipts",
        "updates",
        "news",
        "deploy",
        "robot",
        "bot",
        "billing-noreply",
    ];
    let lb = local.as_bytes();
    if AUTO_LOCALS.iter().any(|p| {
        let pb = p.as_bytes();
        lb.len() >= pb.len()
            && lb[..pb.len()].eq_ignore_ascii_case(pb)
            && (lb.len() == pb.len() || lb[pb.len()] == b'+' || lb[pb.len()] == b'-')
    }) {
        return true;
    }
    if ends_with_ascii_ci(local, "-bot")
        || ends_with_ascii_ci(local, ".bot")
        || contains_ascii_ci(local, "noreply")
        || contains_ascii_ci(local, "no-reply")
    {
        return true;
    }
    if email.eq_ignore_ascii_case("hello@resend.example") || email.eq_ignore_ascii_case("hello@resend.com") {
        return true;
    }
    if let Some(name) = from_name
        && (contains_ascii_ci(name, "bot")
            || contains_ascii_ci(name, "noreply")
            || contains_ascii_ci(name, "no-reply")
            || contains_ascii_ci(name, "notification")
            || contains_ascii_ci(name, "mailer-daemon")
            || contains_ascii_ci(name, "automated"))
    {
        return true;
    }
    false
}

/// Automated / bulk / notification sender heuristic (deterministic, not AI).
pub fn is_automated_sender(from: Option<&Address>) -> bool {
    let Some(from) = from else { return true };
    is_automated_sender_parts(Some(from.email.as_str()), from.name.as_deref())
}

#[derive(Deserialize)]
struct EmailOnly<'a> {
    #[serde(borrow)]
    email: Cow<'a, str>,
}

pub(crate) fn json_addrs_has_own(to_json: &str, cc_json: &str, own_emails: &[String]) -> bool {
    if own_emails.is_empty() {
        return false;
    }
    let might_match = own_emails.iter().any(|o| contains_ascii_ci(to_json, o) || contains_ascii_ci(cc_json, o));
    if !might_match {
        return false;
    }
    for raw in [to_json, cc_json] {
        if raw.is_empty() || raw == "[]" {
            continue;
        }
        if let Ok(addrs) = serde_json::from_str::<Vec<EmailOnly<'_>>>(raw)
            && addrs.iter().any(|a| own_emails.iter().any(|o| o.eq_ignore_ascii_case(a.email.trim())))
        {
            return true;
        }
    }
    false
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn classify_message_parts(
    subject: &str,
    snippet: &str,
    from_name: Option<&str>,
    from_email: Option<&str>,
    to_or_cc_has_own: bool,
    account_email: &str,
    own_emails: &[String],
) -> i64 {
    let mut bits = 0_i64;
    let fe_trimmed = from_email.map(str::trim).unwrap_or("");
    let fname = from_name.unwrap_or("");
    let from_is_own = !fe_trimmed.is_empty() && own_emails.iter().any(|o| o.eq_ignore_ascii_case(fe_trimmed));
    let automated = is_automated_sender_parts(from_email, from_name);

    let deploys = starts_with_ascii_ci(account_email, "alerts@")
        || contains_ascii_ci(subject, "deploy")
        || contains_ascii_ci(subject, "build")
        || contains_ascii_ci(subject, "alert")
        || contains_ascii_ci(subject, "ssl")
        || contains_ascii_ci(subject, "certificate")
        || contains_ascii_ci(snippet, "exit code")
        || contains_ascii_ci(snippet, "next build")
        || contains_ascii_ci(fname, "monitor")
        || contains_ascii_ci(fname, "deploy")
        || contains_ascii_ci(fname, "cloudflare");
    if deploys {
        bits |= VIEW_DEPLOYS;
    }

    let receipts = starts_with_ascii_ci(account_email, "billing@")
        || contains_ascii_ci(subject, "invoice")
        || contains_ascii_ci(subject, "receipt")
        || contains_ascii_ci(subject, "payout")
        || contains_ascii_ci(subject, "payment")
        || contains_ascii_ci(subject, "retainer")
        || contains_ascii_ci(subject, "w-9")
        || contains_ascii_ci(fname, "stripe")
        || contains_ascii_ci(fe_trimmed, "billing")
        || contains_ascii_ci(fe_trimmed, "payout");
    if receipts {
        bits |= VIEW_RECEIPTS;
    }

    let customers = !automated
        && !from_is_own
        && !deploys
        && (starts_with_ascii_ci(account_email, "support@")
            || starts_with_ascii_ci(account_email, "hello@")
            || contains_ascii_ci(subject, "export")
            || contains_ascii_ci(subject, "portal")
            || contains_ascii_ci(subject, "invoice")
            || contains_ascii_ci(subject, "fix")
            || contains_ascii_ci(subject, "sso")
            || contains_ascii_ci(subject, "bates"));
    if customers {
        bits |= VIEW_CUSTOMERS;
    }

    if from_email.is_some() && !from_is_own && !automated && to_or_cc_has_own {
        bits |= VIEW_NEEDS_REPLY_BASE;
    }
    if from_is_own {
        bits |= VIEW_FROM_OWN;
    }
    bits
}

pub(crate) fn classify_message_meta(m: &MessageMeta, account_email: &str, own_emails: &[String]) -> i64 {
    let to_or_cc_has_own = m.to.iter().chain(&m.cc).any(|rcpt| own_emails.iter().any(|o| o.eq_ignore_ascii_case(rcpt.email.trim())));
    classify_message_parts(
        &m.subject,
        &m.snippet,
        m.from.as_ref().and_then(|a| a.name.as_deref()),
        m.from.as_ref().map(|a| a.email.as_str()),
        to_or_cc_has_own,
        account_email,
        own_emails,
    )
}

/// Deterministic Needs-reply heuristic (not AI):
/// - not already marked answered, deleted, or draft
/// - no later reply from one of my own addresses in the thread
/// - sender is not one of my own addresses
/// - sender is not an automated/list/bot sender
/// - addressed directly to one of my identities (To or Cc)
pub fn is_needs_reply(msg: &MessageMeta, own_emails: &[String], has_later_own_reply: bool) -> bool {
    if msg.flags.answered || msg.flags.deleted || msg.flags.draft || has_later_own_reply {
        return false;
    }
    let Some(from) = msg.from.as_ref() else { return false };
    let fe = from.email.trim();
    if own_emails.iter().any(|o| o.eq_ignore_ascii_case(fe)) {
        return false;
    }
    if is_automated_sender(Some(from)) {
        return false;
    }
    msg.to.iter().chain(&msg.cc).any(|rcpt| own_emails.iter().any(|o| o.eq_ignore_ascii_case(rcpt.email.trim())))
}

/// Deterministic smart-view membership for an inbox item (used in store queries and sample views).
pub fn matches_smart_view(view: SmartView, item: &ListItem, own_emails: &[String]) -> bool {
    let m = &item.meta;
    let bits = classify_message_parts(
        &m.subject,
        &m.snippet,
        m.from.as_ref().and_then(|a| a.name.as_deref()),
        m.from.as_ref().map(|a| a.email.as_str()),
        false,
        &item.account_email,
        own_emails,
    );
    match view {
        SmartView::DeploysAlerts => (bits & VIEW_DEPLOYS) != 0,
        SmartView::Receipts => (bits & VIEW_RECEIPTS) != 0,
        SmartView::Customers => (bits & VIEW_CUSTOMERS) != 0,
        SmartView::FollowUps => false,
    }
}

pub(crate) fn normalize_msg_id(s: &str) -> String {
    s.trim().trim_matches(|c| c == '<' || c == '>').to_ascii_lowercase()
}

pub(crate) fn own_emails_conn(conn: &Connection) -> Result<Vec<String>> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut push = |e: String| {
        let lc = e.trim().to_ascii_lowercase();
        if !lc.is_empty() && seen.insert(lc.clone()) {
            out.push(lc);
        }
    };
    {
        let mut st = conn.prepare_cached("SELECT email FROM accounts")?;
        for r in st.query_map([], |r| r.get::<_, String>(0))? {
            push(r?);
        }
    }
    {
        let mut st = conn.prepare_cached("SELECT email FROM identities")?;
        for r in st.query_map([], |r| r.get::<_, String>(0))? {
            push(r?);
        }
    }
    Ok(out)
}

/// Recomputes `needs_reply_threads` for the given `threads` using indexed lookups.
pub(crate) fn refresh_needs_reply_threads_conn(conn: &Connection, threads: &[ThreadId]) -> Result<()> {
    if threads.is_empty() {
        return Ok(());
    }
    let inbox_ids: HashSet<String> = {
        let mut st = conn.prepare_cached("SELECT id FROM mailboxes WHERE role = 'inbox'")?;
        st.query_map([], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<_>>()?
    };
    let has_snoozes: bool = conn.prepare_cached("SELECT EXISTS(SELECT 1 FROM snoozes)")?.query_row([], |r| r.get(0))?;
    let has_own_replies: bool = conn.prepare_cached("SELECT EXISTS(SELECT 1 FROM own_replies)")?.query_row([], |r| r.get(0))?;

    let mut q_thread = conn.prepare_cached(
        "SELECT m.id, m.account_id, m.mailbox_id, m.message_id, m.date, m.flags, COALESCE(v.bits, 0)
         FROM messages m
         LEFT JOIN message_views v ON v.message_id = m.id
         WHERE m.thread_id = ?1 AND (m.flags & 16) = 0 AND m.hidden_by IS NULL",
    )?;
    let mut q_snoozed = conn.prepare_cached("SELECT EXISTS(SELECT 1 FROM snoozes WHERE account_id = ?1 AND key = ?2)")?;
    let mut q_own_reply = conn.prepare_cached(
        "SELECT EXISTS(
             SELECT 1 FROM own_replies r
             JOIN messages m ON m.id = r.message_id
             WHERE r.norm_irt = ?1 AND (m.flags & 16) = 0 AND m.hidden_by IS NULL
         )",
    )?;
    let mut st_upsert = conn.prepare_cached(
        "INSERT INTO needs_reply_threads (thread_id, message_id, account_id, mailbox_id, date)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(thread_id) DO UPDATE SET
             message_id = excluded.message_id,
             account_id = excluded.account_id,
             mailbox_id = excluded.mailbox_id,
             date = excluded.date",
    )?;
    let mut st_delete = conn.prepare_cached("DELETE FROM needs_reply_threads WHERE thread_id = ?1")?;

    struct ThreadTurnRow {
        id: String,
        account_id: String,
        mailbox_id: String,
        message_id: Option<String>,
        date: i64,
        flags: i64,
        bits: i64,
    }

    let mut seen: HashSet<&str> = HashSet::with_capacity(threads.len());
    for tid in threads {
        let t = tid.as_str();
        if t.is_empty() || !seen.insert(t) {
            continue;
        }
        let rows: Vec<ThreadTurnRow> = q_thread
            .query_map([t], |r| {
                Ok(ThreadTurnRow {
                    id: r.get(0)?,
                    account_id: r.get(1)?,
                    mailbox_id: r.get(2)?,
                    message_id: r.get(3)?,
                    date: r.get(4)?,
                    flags: r.get(5)?,
                    bits: r.get(6)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        if rows.is_empty() {
            st_delete.execute([t])?;
            continue;
        }
        let mut max_date = i64::MIN;
        let mut max_own_date: Option<i64> = None;
        for row in &rows {
            if row.date > max_date {
                max_date = row.date;
            }
            if (row.bits & VIEW_FROM_OWN) != 0 {
                max_own_date = Some(max_own_date.map_or(row.date, |d| d.max(row.date)));
            }
        }
        let mut winner: Option<(&str, &str, &str, i64)> = None;
        if max_own_date.is_none_or(|d| d < max_date) {
            for row in &rows {
                if row.date != max_date {
                    continue;
                }
                if !inbox_ids.contains(row.mailbox_id.as_str()) {
                    continue;
                }
                if (row.flags & 12) != 0 || (row.bits & VIEW_NEEDS_REPLY_BASE) == 0 {
                    continue;
                }
                if has_snoozes {
                    let key = row.message_id.as_deref().unwrap_or(row.id.as_str());
                    let snoozed: bool = q_snoozed.query_row(params![row.account_id, key], |r| r.get(0))?;
                    if snoozed {
                        continue;
                    }
                }
                if has_own_replies && let Some(mid) = row.message_id.as_deref() {
                    let norm = normalize_msg_id(mid);
                    if !norm.is_empty() {
                        let replied: bool = q_own_reply.query_row([norm.as_str()], |r| r.get(0))?;
                        if replied {
                            continue;
                        }
                    }
                }
                if winner.is_none_or(|(wid, _, _, _)| row.id.as_str() < wid) {
                    winner = Some((row.id.as_str(), row.account_id.as_str(), row.mailbox_id.as_str(), row.date));
                }
            }
        }
        if let Some((mid, acct, mb, date)) = winner {
            st_upsert.execute(params![t, mid, acct, mb, date])?;
        } else {
            st_delete.execute([t])?;
        }
    }
    Ok(())
}

/// Finds threads referencing `irt` (for cross-thread own-reply invalidation).
pub(crate) fn threads_for_header_id_conn(conn: &Connection, irt: &str) -> Result<Vec<ThreadId>> {
    let trimmed = irt.trim();
    let bare = trimmed.trim_matches(|c| c == '<' || c == '>');
    let mut st = conn.prepare_cached("SELECT DISTINCT thread_id FROM messages WHERE message_id = ?1 OR message_id = ?2")?;
    let rows = st.query_map(params![trimmed, bare], |r| Ok(ThreadId::new(r.get::<_, String>(0)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Rebuilds `needs_reply_threads` and `store_counts.needs_reply` from `messages`, `message_views`,
/// `snoozes`, and `own_replies` in one SQL statement (used at migration v10 finish and rare
/// account/identity email changes).
pub(crate) fn rebuild_needs_reply_conn(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "DELETE FROM needs_reply_threads;
         INSERT INTO needs_reply_threads (thread_id, message_id, account_id, mailbox_id, date)
         WITH live AS (
             SELECT
                 m.id, m.thread_id, m.account_id, m.mailbox_id, m.message_id, m.date, m.flags,
                 mb.role,
                 COALESCE(v.bits, 0) AS bits
             FROM messages m
             JOIN mailboxes mb ON mb.id = m.mailbox_id
             LEFT JOIN message_views v ON v.message_id = m.id
             WHERE (m.flags & 16) = 0 AND m.hidden_by IS NULL
         ),
         thread_max AS (
             SELECT
                 thread_id,
                 MAX(date) AS max_date,
                 MAX(CASE WHEN (bits & 16) != 0 THEN date END) AS max_own_date
             FROM live
             GROUP BY thread_id
         ),
         winners AS (
             SELECT
                 l.thread_id, l.id, l.account_id, l.mailbox_id, l.date,
                 ROW_NUMBER() OVER (PARTITION BY l.thread_id ORDER BY l.id ASC) AS rn
             FROM live l
             JOIN thread_max tm ON tm.thread_id = l.thread_id AND l.date = tm.max_date
             WHERE l.role = 'inbox'
               AND (l.flags & 12) = 0
               AND (l.bits & 8) != 0
               AND (tm.max_own_date IS NULL OR tm.max_own_date < l.date)
               AND NOT EXISTS (
                   SELECT 1 FROM snoozes z
                   WHERE z.account_id = l.account_id AND z.key = COALESCE(l.message_id, l.id)
               )
               AND (l.message_id IS NULL OR NOT EXISTS (
                   SELECT 1 FROM own_replies r
                   JOIN messages om ON om.id = r.message_id
                   WHERE r.norm_irt = lower(trim(trim(l.message_id), '<>'))
                     AND (om.flags & 16) = 0 AND om.hidden_by IS NULL
               ))
         )
         SELECT thread_id, id, account_id, mailbox_id, date
         FROM winners
         WHERE rn = 1;
         INSERT INTO store_counts (id, needs_reply) VALUES (1, (SELECT COUNT(*) FROM needs_reply_threads))
         ON CONFLICT(id) DO UPDATE SET needs_reply = excluded.needs_reply;",
    )?;
    Ok(())
}

/// Recomputes `message_views`, `own_replies`, `mailbox_counts` smart-view columns (via triggers),
/// and `needs_reply_threads` when the set of own email addresses or an account email changes.
pub(crate) fn rebuild_views_for_identity_change(conn: &Connection) -> Result<()> {
    let has_msgs: bool = conn.prepare_cached("SELECT EXISTS(SELECT 1 FROM messages)")?.query_row([], |r| r.get(0))?;
    if !has_msgs {
        return Ok(());
    }
    let own = own_emails_conn(conn)?;
    let acct_emails: HashMap<String, String> = {
        let mut st = conn.prepare_cached("SELECT id, email FROM accounts")?;
        st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?.collect::<rusqlite::Result<_>>()?
    };
    conn.execute("DELETE FROM own_replies", [])?;
    let mut st_upsert_view = conn.prepare_cached(
        "INSERT INTO message_views (message_id, bits) VALUES (?1, ?2)
         ON CONFLICT(message_id) DO UPDATE SET bits = excluded.bits",
    )?;
    let mut st_ins_reply = conn.prepare_cached("INSERT OR IGNORE INTO own_replies (norm_irt, message_id) VALUES (?1, ?2)")?;
    let mut st_sel =
        conn.prepare_cached("SELECT id, account_id, in_reply_to, from_name, from_email, to_json, cc_json, subject, snippet FROM messages")?;
    let rows = st_sel.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, Option<String>>(2)?,
            r.get::<_, Option<String>>(3)?,
            r.get::<_, Option<String>>(4)?,
            r.get::<_, String>(5)?,
            r.get::<_, String>(6)?,
            r.get::<_, String>(7)?,
            r.get::<_, String>(8)?,
        ))
    })?;
    for row in rows {
        let (id, acct_id, irt, from_name, from_email, to_json, cc_json, subject, snippet) = row?;
        let acct_email = acct_emails.get(&acct_id).map(String::as_str).unwrap_or("");
        let has_own = json_addrs_has_own(&to_json, &cc_json, &own);
        let bits = classify_message_parts(&subject, &snippet, from_name.as_deref(), from_email.as_deref(), has_own, acct_email, &own);
        st_upsert_view.execute(params![id, bits])?;
        if (bits & VIEW_FROM_OWN) != 0
            && let Some(irt) = irt.as_deref()
        {
            let norm = normalize_msg_id(irt);
            if !norm.is_empty() {
                st_ins_reply.execute(params![norm, id])?;
            }
        }
    }
    rebuild_needs_reply_conn(conn)?;
    Ok(())
}

struct Dsu {
    parent: Vec<usize>,
}

impl Dsu {
    fn new(n: usize) -> Self {
        Self { parent: (0..n).collect() }
    }

    fn find(&mut self, mut x: usize) -> usize {
        while self.parent[x] != x {
            self.parent[x] = self.parent[self.parent[x]];
            x = self.parent[x];
        }
        x
    }

    fn union(&mut self, a: usize, b: usize) {
        let ra = self.find(a);
        let rb = self.find(b);
        if ra != rb {
            self.parent[rb] = ra;
        }
    }
}

impl Store {
    /// Every email address belonging to the user across all connected accounts and identities.
    pub fn own_emails(&self) -> Result<Vec<String>> {
        own_emails_conn(&self.conn)
    }

    /// Needs-reply view: awake inbox messages whose latest turn is from an external non-automated
    /// human addressed to one of the user's identities, with no subsequent reply from the user.
    pub fn list_needs_reply(&self, limit: usize) -> Result<Vec<ListItem>> {
        let sql = format!(
            "SELECT {MSG_COLS}, a.color, a.email,
                    (SELECT COUNT(*) FROM messages t WHERE t.thread_id = m.thread_id)
             FROM needs_reply_threads n
             JOIN messages m ON m.id = n.message_id
             JOIN accounts a ON a.id = m.account_id
             WHERE (m.flags & 16) = 0 AND m.hidden_by IS NULL
             ORDER BY n.date DESC
             LIMIT ?1"
        );
        let mut st = self.conn.prepare_cached(&sql)?;
        let rows = st.query_map(params![limit as i64], |r| {
            Ok(ListItem {
                meta: message_row(r)?,
                account_color: r.get(MSG_N)?,
                account_email: r.get(MSG_N + 1)?,
                thread_count: r.get(MSG_N + 2)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// O(1) maintained count of threads needing a reply.
    pub fn needs_reply_count(&self) -> Result<u32> {
        let n: i64 = self
            .conn
            .prepare_cached("SELECT needs_reply FROM store_counts WHERE id = 1")?
            .query_row([], |r| r.get(0))
            .optional()?
            .unwrap_or(0);
        Ok(n.max(0) as u32)
    }

    /// Starred count across every non-deleted, non-hidden message.
    pub fn starred_count(&self) -> Result<u32> {
        let n: i64 = self.conn.prepare_cached("SELECT COALESCE(SUM(starred_live), 0) FROM mailbox_counts")?.query_row([], |r| r.get(0))?;
        Ok(n.max(0) as u32)
    }

    /// Active snoozed message count (drives from the small `snoozes` table).
    pub fn snoozed_count(&self) -> Result<u32> {
        let n: i64 = self
            .conn
            .prepare_cached(
                "SELECT
                (SELECT COUNT(*) FROM snoozes z
                 CROSS JOIN messages m ON m.account_id = z.account_id AND m.message_id = z.key
                 WHERE (m.flags & 16) = 0 AND m.hidden_by IS NULL)
              + (SELECT COUNT(*) FROM snoozes z
                 CROSS JOIN messages m ON m.id = z.key AND m.message_id IS NULL AND m.account_id = z.account_id
                 WHERE (m.flags & 16) = 0 AND m.hidden_by IS NULL)",
            )?
            .query_row([], |r| r.get(0))?;
        Ok(n.max(0) as u32)
    }

    /// Local draft count (state = 'draft').
    pub fn drafts_count(&self) -> Result<u32> {
        let local: u32 = self.conn.prepare_cached("SELECT COUNT(*) FROM drafts WHERE state = 'draft'")?.query_row([], |r| r.get(0))?;
        let remote: i64 = self
            .conn
            .prepare_cached(
                "SELECT COALESCE(SUM(c.live_count), 0)
                 FROM mailbox_counts c
                 JOIN mailboxes mb ON mb.id = c.mailbox_id
                 WHERE mb.role = 'drafts'",
            )?
            .query_row([], |r| r.get(0))?;
        Ok(local.max(remote.max(0) as u32))
    }

    /// Awake unread inbox count per account (from maintained `mailbox_counts` minus snoozed).
    pub fn unread_by_account(&self) -> Result<HashMap<AccountId, u32>> {
        let mut map: HashMap<AccountId, i64> = HashMap::new();
        {
            let mut st = self.conn.prepare_cached(
                "SELECT mb.account_id, COALESCE(SUM(c.unread_live), 0)
                 FROM mailbox_counts c
                 JOIN mailboxes mb ON mb.id = c.mailbox_id
                 WHERE mb.role = 'inbox'
                 GROUP BY mb.account_id",
            )?;
            let rows = st.query_map([], |r| Ok((AccountId::new(r.get::<_, String>(0)?), r.get::<_, i64>(1)?)))?;
            for row in rows {
                let (id, count) = row?;
                if count > 0 {
                    map.insert(id, count);
                }
            }
        }
        if !map.is_empty() {
            let mut st = self.conn.prepare_cached(
                "SELECT account_id, COUNT(*) FROM (
                     SELECT m.account_id FROM snoozes z
                     CROSS JOIN messages m ON m.account_id = z.account_id AND m.message_id = z.key
                     JOIN mailboxes mb ON mb.id = m.mailbox_id
                     WHERE mb.role = 'inbox' AND (m.flags & 1) = 0 AND (m.flags & 16) = 0 AND m.hidden_by IS NULL
                     UNION ALL
                     SELECT m.account_id FROM snoozes z
                     CROSS JOIN messages m ON m.id = z.key AND m.message_id IS NULL AND m.account_id = z.account_id
                     JOIN mailboxes mb ON mb.id = m.mailbox_id
                     WHERE mb.role = 'inbox' AND (m.flags & 1) = 0 AND (m.flags & 16) = 0 AND m.hidden_by IS NULL
                 ) GROUP BY account_id",
            )?;
            let rows = st.query_map([], |r| Ok((AccountId::new(r.get::<_, String>(0)?), r.get::<_, i64>(1)?)))?;
            for row in rows {
                let (id, snoozed) = row?;
                if let Some(v) = map.get_mut(&id) {
                    *v = (*v - snoozed).max(0);
                }
            }
        }
        Ok(map.into_iter().filter(|&(_, v)| v > 0).map(|(k, v)| (k, v as u32)).collect())
    }

    /// O(1) awake smart-view counts across all inboxes for `Customers`, `Receipts`, and `DeploysAlerts`.
    pub fn smart_view_counts(&self) -> Result<HashMap<SmartView, u32>> {
        let (mut customers, mut receipts, mut deploys): (i64, i64, i64) = self
            .conn
            .prepare_cached(
                "SELECT COALESCE(SUM(c.sv_customers), 0),
                        COALESCE(SUM(c.sv_receipts), 0),
                        COALESCE(SUM(c.sv_deploys), 0)
                 FROM mailbox_counts c
                 JOIN mailboxes mb ON mb.id = c.mailbox_id
                 WHERE mb.role = 'inbox'",
            )?
            .query_row([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        if customers > 0 || receipts > 0 || deploys > 0 {
            let (sc, sr, sd): (i64, i64, i64) = self
                .conn
                .prepare_cached(
                    "SELECT
                        COALESCE(SUM(CASE WHEN (bits & 4) != 0 THEN 1 ELSE 0 END), 0),
                        COALESCE(SUM(CASE WHEN (bits & 2) != 0 THEN 1 ELSE 0 END), 0),
                        COALESCE(SUM(CASE WHEN (bits & 1) != 0 THEN 1 ELSE 0 END), 0)
                     FROM (
                         SELECT v.bits FROM snoozes z
                         CROSS JOIN messages m ON m.account_id = z.account_id AND m.message_id = z.key
                         JOIN mailboxes mb ON mb.id = m.mailbox_id
                         JOIN message_views v ON v.message_id = m.id
                         WHERE mb.role = 'inbox' AND (m.flags & 16) = 0 AND m.hidden_by IS NULL AND (v.bits & 7) != 0
                         UNION ALL
                         SELECT v.bits FROM snoozes z
                         CROSS JOIN messages m ON m.id = z.key AND m.message_id IS NULL AND m.account_id = z.account_id
                         JOIN mailboxes mb ON mb.id = m.mailbox_id
                         JOIN message_views v ON v.message_id = m.id
                         WHERE mb.role = 'inbox' AND (m.flags & 16) = 0 AND m.hidden_by IS NULL AND (v.bits & 7) != 0
                     )",
                )?
                .query_row([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            customers = (customers - sc).max(0);
            receipts = (receipts - sr).max(0);
            deploys = (deploys - sd).max(0);
        }
        let mut out = HashMap::with_capacity(3);
        out.insert(SmartView::Customers, customers as u32);
        out.insert(SmartView::Receipts, receipts as u32);
        out.insert(SmartView::DeploysAlerts, deploys as u32);
        Ok(out)
    }

    /// O(1) count of awake inbox messages matching one smart view.
    pub fn smart_view_count(&self, view: SmartView) -> Result<u32> {
        if view == SmartView::FollowUps {
            return Ok(self.follow_ups()?.len() as u32);
        }
        Ok(self.smart_view_counts()?.get(&view).copied().unwrap_or(0))
    }

    /// Lists smart-view matching items (for `FollowUps`, use [`Store::follow_ups`]).
    pub fn list_smart_view(&self, view: SmartView, limit: usize) -> Result<Vec<ListItem>> {
        let bit = match view {
            SmartView::DeploysAlerts => VIEW_DEPLOYS,
            SmartView::Receipts => VIEW_RECEIPTS,
            SmartView::Customers => VIEW_CUSTOMERS,
            SmartView::FollowUps => return Ok(Vec::new()),
        };
        let sql = format!(
            "SELECT {MSG_COLS}, a.color, a.email,
                    (SELECT COUNT(*) FROM messages t WHERE t.thread_id = m.thread_id)
             FROM messages m
             JOIN mailboxes mb ON mb.id = m.mailbox_id
             JOIN accounts a ON a.id = m.account_id
             JOIN message_views v ON v.message_id = m.id
             WHERE mb.role = 'inbox'
               AND (m.flags & 16) = 0 AND m.hidden_by IS NULL
               AND (v.bits & ?2) != 0
               AND NOT EXISTS (SELECT 1 FROM snoozes z WHERE z.account_id = m.account_id AND z.key = coalesce(m.message_id, m.id))
             ORDER BY m.date DESC
             LIMIT ?1"
        );
        let mut st = self.conn.prepare_cached(&sql)?;
        let rows = st.query_map(params![limit as i64, bit], |r| {
            Ok(ListItem {
                meta: message_row(r)?,
                account_color: r.get(MSG_N)?,
                account_email: r.get(MSG_N + 1)?,
                thread_count: r.get(MSG_N + 2)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Snoozed messages with their exact return timestamps, soonest first.
    pub fn list_snoozed(&self, limit: usize) -> Result<Vec<SnoozedEntry>> {
        let sql = format!(
            "SELECT * FROM (
                 SELECT {MSG_COLS}, a.color, a.email,
                        (SELECT COUNT(*) FROM messages t WHERE t.thread_id = m.thread_id),
                        z.until AS snooze_until
                 FROM snoozes z
                 CROSS JOIN messages m ON m.account_id = z.account_id AND m.message_id = z.key
                 JOIN accounts a ON a.id = m.account_id
                 WHERE (m.flags & 16) = 0 AND m.hidden_by IS NULL
                 UNION ALL
                 SELECT {MSG_COLS}, a.color, a.email,
                        (SELECT COUNT(*) FROM messages t WHERE t.thread_id = m.thread_id),
                        z.until AS snooze_until
                 FROM snoozes z
                 CROSS JOIN messages m ON m.id = z.key AND m.message_id IS NULL AND m.account_id = z.account_id
                 JOIN accounts a ON a.id = m.account_id
                 WHERE (m.flags & 16) = 0 AND m.hidden_by IS NULL
             )
             ORDER BY snooze_until ASC LIMIT ?1"
        );
        let mut st = self.conn.prepare_cached(&sql)?;
        let rows = st.query_map(params![limit as i64], |r: &Row<'_>| {
            Ok(SnoozedEntry {
                item: ListItem {
                    meta: message_row(r)?,
                    account_color: r.get(MSG_N)?,
                    account_email: r.get(MSG_N + 1)?,
                    thread_count: r.get(MSG_N + 2)?,
                },
                until: r.get(MSG_N + 3)?,
            })
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Cancels a snooze when an incoming reply arrives referencing the snoozed message.
    pub fn cancel_snooze_on_reply(&self, msg: &MessageMeta) -> Result<usize> {
        let mut keys = Vec::new();
        if let Some(irt) = &msg.in_reply_to {
            keys.push(irt.as_str());
        }
        for r in &msg.references {
            keys.push(r.as_str());
        }
        let mut removed = 0;
        let mut affected = Vec::new();
        for k in keys {
            let n = self.conn.execute("DELETE FROM snoozes WHERE key = ?1 AND account_id = ?2", params![k, msg.account.as_str()])?;
            if n > 0 {
                removed += n;
                affected.extend(self.threads_for_snooze_key(&msg.account, k)?);
            }
        }
        if !affected.is_empty() {
            refresh_needs_reply_threads_conn(&self.conn, &affected)?;
        }
        Ok(removed)
    }

    /// Snoozes a batch of messages to `until`.
    pub fn snooze_batch(&self, ids: &[MessageId], until: i64, now: i64) -> Result<usize> {
        let mut n = 0;
        for id in ids {
            self.snooze(id, until, now)?;
            n += 1;
        }
        Ok(n)
    }

    /// Unsnoozes a batch of messages.
    pub fn unsnooze_batch(&self, ids: &[MessageId]) -> Result<usize> {
        let mut n = 0;
        for id in ids {
            if self.unsnooze(id)? {
                n += 1;
            }
        }
        Ok(n)
    }

    /// Applies a mail action to every message in `ids` through the durable op log, returning the
    /// created op ids so the batch can be undone atomically.
    pub fn apply_batch_action(&mut self, ids: &[MessageId], action: &MailAction, now: i64) -> Result<Vec<i64>> {
        let mut ops = Vec::with_capacity(ids.len());
        for id in ids {
            ops.push(self.apply_action(id, action, now)?);
        }
        Ok(ops)
    }

    // ───────────────────────────── mailbox tree & ordering ─────────────────────────────

    /// Every stored mailbox across all accounts, ordered by role then name.
    pub fn all_mailboxes(&self) -> Result<Vec<Mailbox>> {
        let mut st = self.conn.prepare(
            "SELECT id, account_id, remote_name, name, role, uid_validity, unread, total FROM mailboxes
             ORDER BY account_id,
                      CASE role WHEN 'inbox' THEN 0 WHEN 'drafts' THEN 1 WHEN 'sent' THEN 2 WHEN 'archive' THEN 3
                                WHEN 'junk' THEN 5 WHEN 'trash' THEN 6 WHEN 'other' THEN 7 ELSE 4 END,
                      remote_name",
        )?;
        let rows = st.query_map([], mailbox_row)?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Custom sidebar folder order for `account`, when rearranged by drag-and-drop.
    pub fn folder_order(&self, account: &AccountId) -> Result<Vec<MailboxId>> {
        let key = format!("{FOLDER_ORDER_PREFIX}{account}");
        Ok(self.kv_json::<Vec<MailboxId>>(&key)?.unwrap_or_default())
    }

    /// Persists the custom sidebar folder order for `account`.
    pub fn set_folder_order(&self, account: &AccountId, order: &[MailboxId]) -> Result<()> {
        let key = format!("{FOLDER_ORDER_PREFIX}{account}");
        self.set_kv_json(&key, &order)
    }

    // ───────────────────────────── cross-account merged conversations ─────────────────────────────

    /// Lists conversations merged across mailboxes whenever messages share an RFC 5322 Message-ID,
    /// In-Reply-To, or References chain (in addition to same-account threads).
    pub fn list_merged(&self, filter: &ListFilter, limit: usize) -> Result<Vec<MergedConversation>> {
        let rows = self.list(filter, limit.saturating_mul(3).max(200))?;
        if rows.is_empty() {
            return Ok(Vec::new());
        }
        let mut dsu = Dsu::new(rows.len());
        let mut by_thread: HashMap<(AccountId, ThreadId), usize> = HashMap::new();
        let mut by_header_id: HashMap<String, usize> = HashMap::new();

        for (idx, it) in rows.iter().enumerate() {
            let tk = (it.meta.account.clone(), it.meta.thread.clone());
            if let Some(&prev) = by_thread.get(&tk) {
                dsu.union(prev, idx);
            } else {
                by_thread.insert(tk, idx);
            }
            if let Some(mid) = it.meta.message_id.as_deref() {
                let norm = normalize_msg_id(mid);
                if !norm.is_empty() {
                    if let Some(&prev) = by_header_id.get(&norm) {
                        dsu.union(prev, idx);
                    } else {
                        by_header_id.insert(norm, idx);
                    }
                }
            }
        }
        for (idx, it) in rows.iter().enumerate() {
            let refs = it.meta.in_reply_to.iter().chain(&it.meta.references);
            for r in refs {
                let norm = normalize_msg_id(r);
                if norm.is_empty() {
                    continue;
                }
                if let Some(&prev) = by_header_id.get(&norm) {
                    dsu.union(prev, idx);
                } else {
                    by_header_id.insert(norm, idx);
                }
            }
        }

        let mut groups: HashMap<usize, Vec<usize>> = HashMap::new();
        for idx in 0..rows.len() {
            let root = dsu.find(idx);
            groups.entry(root).or_default().push(idx);
        }

        let mut out = Vec::with_capacity(groups.len());
        for indices in groups.into_values() {
            // Representative is the newest message in the group.
            let rep_idx = indices.iter().copied().max_by_key(|&k| rows[k].meta.date).unwrap_or(indices[0]);
            let mut rep = rows[rep_idx].clone();
            let mut any_unread = false;
            let mut any_flagged = false;
            let mut any_attachments = false;
            let mut message_ids = Vec::with_capacity(indices.len());
            let mut thread_ids = Vec::new();
            for &k in &indices {
                let it = &rows[k];
                if it.meta.unread() {
                    any_unread = true;
                }
                if it.meta.flags.flagged {
                    any_flagged = true;
                }
                if it.meta.has_attachments {
                    any_attachments = true;
                }
                message_ids.push(it.meta.id.clone());
                if !thread_ids.contains(&it.meta.thread) {
                    thread_ids.push(it.meta.thread.clone());
                }
            }
            // Count exact messages per participating account across the merged thread graph.
            let full = self.merged_thread(&rep.meta.id).unwrap_or_default();
            let mut accounts: Vec<MergedAccount> = Vec::new();
            let mut total_msgs = 0u32;
            if full.is_empty() {
                for &k in &indices {
                    let it = &rows[k];
                    total_msgs += 1;
                    if let Some(a) = accounts.iter_mut().find(|a| a.account == it.meta.account) {
                        a.count += 1;
                    } else {
                        accounts.push(MergedAccount {
                            account: it.meta.account.clone(),
                            color: it.account_color,
                            email: it.account_email.clone(),
                            count: 1,
                        });
                    }
                }
            } else {
                for tm in &full {
                    total_msgs += 1;
                    if let Some(a) = accounts.iter_mut().find(|a| a.account == tm.meta.account) {
                        a.count += 1;
                    } else {
                        accounts.push(MergedAccount {
                            account: tm.meta.account.clone(),
                            color: tm.account_color,
                            email: tm.account_email.clone(),
                            count: 1,
                        });
                    }
                }
            }
            // Keep representative's account first for consistent stripe ordering.
            accounts.sort_by_key(|a| (a.account != rep.meta.account, std::cmp::Reverse(a.count)));
            if any_unread {
                rep.meta.flags.seen = false;
            }
            if any_flagged {
                rep.meta.flags.flagged = true;
            }
            if any_attachments {
                rep.meta.has_attachments = true;
            }
            rep.thread_count = total_msgs.max(indices.len() as u32);
            out.push(MergedConversation { item: rep, accounts, message_ids, thread_ids });
        }
        out.sort_by_key(|c| std::cmp::Reverse(c.item.meta.date));
        out.truncate(limit);
        Ok(out)
    }

    /// All messages belonging to `message`'s conversation across every connected account,
    /// linked by same-account `thread_id` and cross-account RFC 5322 Message-ID / References,
    /// sorted oldest first.
    pub fn merged_thread(&self, message: &MessageId) -> Result<Vec<ThreadMessage>> {
        let seed = self.message(message)?;
        let mut visited_ids: HashSet<MessageId> = HashSet::new();
        let mut visited_threads: HashSet<(AccountId, ThreadId)> = HashSet::new();
        let mut visited_headers: HashSet<String> = HashSet::new();
        let mut queue: VecDeque<MessageMeta> = VecDeque::new();
        let mut collected: Vec<(MessageMeta, u8, String)> = Vec::new();

        let fetch_row = |id: &MessageId| -> Result<Option<(MessageMeta, u8, String)>> {
            let sql = format!(
                "SELECT {MSG_COLS}, a.color, a.email FROM messages m JOIN accounts a ON a.id = m.account_id
                 WHERE m.id = ?1 AND (m.flags & 16) = 0 AND m.hidden_by IS NULL"
            );
            Ok(self.conn.query_row(&sql, [id.as_str()], |r| Ok((message_row(r)?, r.get(MSG_N)?, r.get(MSG_N + 1)?))).optional()?)
        };

        if let Some(row) = fetch_row(&seed.id)? {
            visited_ids.insert(row.0.id.clone());
            queue.push_back(row.0.clone());
            collected.push(row);
        }

        while let Some(cur) = queue.pop_front() {
            // 1. Expand same-account thread.
            let tk = (cur.account.clone(), cur.thread.clone());
            if visited_threads.insert(tk) {
                let sql = format!(
                    "SELECT {MSG_COLS}, a.color, a.email FROM messages m JOIN accounts a ON a.id = m.account_id
                     WHERE m.account_id = ?1 AND m.thread_id = ?2 AND (m.flags & 16) = 0 AND m.hidden_by IS NULL"
                );
                let mut st = self.conn.prepare(&sql)?;
                let rows = st.query_map(params![cur.account.as_str(), cur.thread.as_str()], |r| {
                    Ok((message_row(r)?, r.get::<_, u8>(MSG_N)?, r.get::<_, String>(MSG_N + 1)?))
                })?;
                for r in rows {
                    let row = r?;
                    if visited_ids.insert(row.0.id.clone()) {
                        queue.push_back(row.0.clone());
                        collected.push(row);
                    }
                }
            }
            // 2. Expand cross-account via RFC 5322 Message-ID, In-Reply-To, and References.
            let mut hdrs = Vec::new();
            if let Some(mid) = &cur.message_id {
                hdrs.push(mid.clone());
            }
            if let Some(irt) = &cur.in_reply_to {
                hdrs.push(irt.clone());
            }
            hdrs.extend(cur.references.iter().cloned());
            for h in hdrs {
                let norm = normalize_msg_id(&h);
                if norm.is_empty() || !visited_headers.insert(norm) {
                    continue;
                }
                let sql = format!(
                    "SELECT {MSG_COLS}, a.color, a.email FROM messages m JOIN accounts a ON a.id = m.account_id
                     WHERE (m.flags & 16) = 0 AND m.hidden_by IS NULL
                       AND (lower(trim(coalesce(m.message_id, ''), '<>')) = lower(trim(?1, '<>'))
                            OR lower(trim(coalesce(m.in_reply_to, ''), '<>')) = lower(trim(?1, '<>'))
                            OR instr(lower(m.refs), lower(trim(?1, '<>'))) > 0)"
                );
                let mut st = self.conn.prepare(&sql)?;
                let rows = st.query_map([h.as_str()], |r| Ok((message_row(r)?, r.get::<_, u8>(MSG_N)?, r.get::<_, String>(MSG_N + 1)?)))?;
                for r in rows {
                    let row = r?;
                    if visited_ids.insert(row.0.id.clone()) {
                        queue.push_back(row.0.clone());
                        collected.push(row);
                    }
                }
            }
        }

        collected.sort_by_key(|(m, _, _)| m.date);
        let origin_account = collected.first().map(|(m, _, _)| m.account.clone());
        Ok(collected
            .into_iter()
            .map(|(meta, account_color, account_email)| {
                let merged_by_ref = origin_account.as_ref().is_some_and(|o| o != &meta.account);
                ThreadMessage { meta, account_color, account_email, merged_by_ref }
            })
            .collect())
    }

    // ───────────────────────────── follow-up reminders (Plus) ─────────────────────────────

    /// Stores or updates a follow-up reminder in `kv`.
    pub fn put_follow_up(&self, f: &FollowUp) -> Result<()> {
        let key = format!("{FOLLOWUP_PREFIX}{}", f.id);
        self.set_kv_json(&key, f)
    }

    /// Lists all active follow-up reminders: triggered (due) first, then soonest `remind_at`.
    pub fn follow_ups(&self) -> Result<Vec<FollowUp>> {
        let mut out = Vec::new();
        for (_, raw) in self.kv_prefix(FOLLOWUP_PREFIX)? {
            if let Ok(f) = serde_json::from_str::<FollowUp>(&raw) {
                out.push(f);
            }
        }
        out.sort_by_key(|f| (!f.triggered, f.remind_at));
        Ok(out)
    }

    /// Removes a follow-up reminder.
    pub fn delete_follow_up(&self, id: &str) -> Result<bool> {
        let key = format!("{FOLLOWUP_PREFIX}{id}");
        let existed = self.kv(&key)?.is_some();
        self.delete_kv(&key)?;
        Ok(existed)
    }

    /// Reschedules an existing follow-up reminder.
    pub fn reschedule_follow_up(&self, id: &str, remind_at: i64) -> Result<bool> {
        let key = format!("{FOLLOWUP_PREFIX}{id}");
        let Some(mut f) = self.kv_json::<FollowUp>(&key)? else {
            return Ok(false);
        };
        f.remind_at = remind_at;
        f.triggered = false;
        self.set_kv_json(&key, &f)?;
        Ok(true)
    }

    /// Returns whether an external (non-own) reply arrived on `f`'s thread after `f.sent_at`.
    pub fn has_external_reply_since(&self, f: &FollowUp, own_emails: &[String]) -> Result<bool> {
        let mut st = self.conn.prepare(
            "SELECT from_email FROM messages
             WHERE (flags & 16) = 0 AND hidden_by IS NULL AND date > ?1
               AND (thread_id = ?2
                    OR (?3 IS NOT NULL AND (lower(trim(coalesce(in_reply_to, ''), '<>')) = lower(trim(?3, '<>'))
                                            OR instr(lower(refs), lower(trim(?3, '<>'))) > 0)))",
        )?;
        let rows = st.query_map(params![f.sent_at, f.thread.as_str(), f.header_id.as_deref()], |r| r.get::<_, Option<String>>(0))?;
        for r in rows {
            if let Some(email) = r?
                && !own_emails.iter().any(|o| o.eq_ignore_ascii_case(email.trim()))
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Cancels any pending follow-ups that received an external reply, and wakes any follow-ups
    /// whose `remind_at <= now` by marking their thread's latest message unread so it resurfaces.
    pub fn wake_due_follow_ups(&mut self, now: i64) -> Result<Vec<FollowUp>> {
        let own = self.own_emails()?;
        let all = self.follow_ups()?;
        let mut woke = Vec::new();
        for mut f in all {
            if f.triggered {
                continue;
            }
            if self.has_external_reply_since(&f, &own)? {
                let _ = self.delete_follow_up(&f.id);
                continue;
            }
            if f.remind_at <= now {
                // Resurface as unread: prefer the explicit message_id, else latest in thread.
                let target_id: Option<String> = match &f.message_id {
                    Some(id) => Some(id.to_string()),
                    None => self
                        .conn
                        .query_row(
                            "SELECT id FROM messages WHERE thread_id = ?1 AND (flags & 16) = 0 ORDER BY date DESC LIMIT 1",
                            [f.thread.as_str()],
                            |r| r.get(0),
                        )
                        .optional()?,
                };
                if let Some(mid) = target_id {
                    self.conn.execute("UPDATE messages SET flags = flags & ~1, hidden_by = NULL WHERE id = ?1", [mid.as_str()])?;
                    if let Ok(m) = self.message(&MessageId::new(&mid)) {
                        let _ = self.recount(&m.mailbox);
                        let _ = refresh_needs_reply_threads_conn(&self.conn, std::slice::from_ref(&m.thread));
                    }
                }
                f.triggered = true;
                self.put_follow_up(&f)?;
                woke.push(f);
            }
        }
        Ok(woke)
    }

    /// Soonest pending follow-up reminder time (unix seconds), for scheduling the wake clock.
    pub fn next_follow_up_wake(&self) -> Result<Option<i64>> {
        Ok(self.follow_ups()?.into_iter().filter(|f| !f.triggered).map(|f| f.remind_at).min())
    }
}
