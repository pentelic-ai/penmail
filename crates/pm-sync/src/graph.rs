//! Microsoft 365 and Outlook.com through Microsoft Graph (`/v1.0/me`), signed in on the device
//! with a public-client PKCE flow ([`oauth`]).
//!
//! - **Folders:** `/me/mailFolders` (plus children of the top level). A mailbox's `remote_name` is
//!   the folder's Graph id; roles come from the well-known folders (`inbox`, `sentitems`, …).
//! - **Messages:** ids are `<account>/graph/<graph message id>`; `remote_id` holds the Graph id and
//!   `uid` is 0. The thread is Graph's `conversationId`.
//! - **Sync:** `messages/delta` per folder, limited to the last [`WINDOW_DAYS`] on the first pass;
//!   the `@odata.deltaLink` is kept as the mailbox's sync token. `@removed` entries delete.
//!   A `410 Gone` (expired token) starts over.
//! - **Backfill:** `messages?$filter=receivedDateTime lt <oldest>&$orderby=receivedDateTime desc`.
//! - **Actions:** `PATCH isRead`/`flag`, `POST …/move` to well-known folders, `DELETE` from
//!   Deleted Items. **Send:** `POST /me/sendMail` (Graph saves it to Sent Items itself).
//! - **Instant delivery (doorbell):** [`doorbell::Doorbell`] holds one read-only IMAP IDLE
//!   connection to `outlook.office365.com:993` (`AUTHENTICATE XOAUTH2` with
//!   `https://outlook.office.com/IMAP.AccessAsUser.All`, `EXAMINE INBOX`, `IDLE`) strictly as a
//!   new-mail signal that triggers an immediate Graph inbox delta (with a 120 s key / 15 min
//!   background safety delta). When IMAP is disabled or not yet consented, Graph falls back to the
//!   shared activity-tiered delta cadence (10 s while key, 60 s background AC, 120 s battery, 300 s
//!   Low Power Mode) with non-inbox folders folded into JSON `$batch` requests.

pub mod doorbell;
pub mod oauth;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use base64::Engine as _;
use pm_core::{AccountId, Address, Attachment, Flags, Mailbox, MailboxId, MailboxRole, MessageId, MessageMeta, SendMode, ThreadId};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Applied, Delta, DeltaRequest, Error, ErrorKind, FetchBatch, Outgoing, Provider, Result, SyncMode};

pub const GRAPH: &str = "https://graph.microsoft.com/v1.0";
/// The first sync of a folder covers this many days; older mail comes by backfill.
pub const WINDOW_DAYS: i64 = 30;
/// Folder list cache lifetime.
const FOLDER_CACHE_TTL: Duration = Duration::from_secs(30 * 60);
const SELECT: &str = "id,conversationId,internetMessageId,subject,bodyPreview,from,toRecipients,ccRecipients,receivedDateTime,isRead,flag,hasAttachments,isDraft,internetMessageHeaders";
// `internetMessageHeaders` isn't allowed in delta; In-Reply-To/References come with the MIME
// source when the body is fetched.
const SELECT_DELTA: &str = "id,conversationId,internetMessageId,subject,bodyPreview,from,toRecipients,ccRecipients,receivedDateTime,isRead,flag,hasAttachments,isDraft";

/// Which mailbox a [`GraphProvider`] reads and writes: the signed-in user (`/me`) or a shared
/// mailbox (`/users/{address}`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Owner {
    Me,
    User(String),
}

impl Owner {
    /// Builds a validated shared-mailbox owner from an SMTP address. Rejects path/query
    /// metacharacters (`/`, `\`, `?`, `#`, `%`) and malformed addresses up front with no request.
    pub fn user(address: &str) -> Result<Self> {
        let trimmed = address.trim().to_ascii_lowercase();
        if trimmed.is_empty()
            || !pm_core::compose::valid_email(&trimmed)
            || trimmed.chars().any(|c| matches!(c, '/' | '\\' | '?' | '#' | '%') || c.is_control())
        {
            return Err(Error::Invalid(format!("invalid shared mailbox address: {address}")));
        }
        Ok(Self::User(trimmed))
    }

    /// Returns `"/me"` or `"/users/<percent-encoded-address>"`.
    pub fn root(&self) -> String {
        match self {
            Self::Me => "/me".to_owned(),
            Self::User(addr) => format!("/users/{}", encode_path_segment(addr)),
        }
    }
}

fn encode_path_segment(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 4);
    for &b in s.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Result of probing whether the signed-in user can open a shared mailbox.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Probe {
    Opens { total: u32, unread: u32 },
    NoAccess,
    NotFound,
    Failed(String),
}

/// Shared per-account folder list cache (with timestamp for 30-minute TTL).
pub type FolderCache = Arc<Mutex<Option<(Instant, Vec<Mailbox>)>>>;

/// A Graph account (either the signed-in user's mailbox or a shared mailbox opened via the parent's token).
pub struct GraphProvider {
    account: AccountId,
    owner: Owner,
    base: String,
    http: reqwest::Client,
    tokens: Arc<oauth::TokenSource>,
    /// Memoised well-known folder ids (Inbox, Sent, Drafts, Archive, Trash, Junk).
    well_known_cache: Mutex<Option<Vec<(String, MailboxRole)>>>,
    folder_cache: FolderCache,
}

impl std::fmt::Debug for GraphProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GraphProvider").field("account", &self.account).field("owner", &self.owner).finish_non_exhaustive()
    }
}

#[derive(Debug, Deserialize)]
struct Page<T> {
    value: Vec<T>,
    #[serde(rename = "@odata.nextLink")]
    next: Option<String>,
    #[serde(rename = "@odata.deltaLink")]
    delta: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Folder {
    id: String,
    display_name: String,
    #[serde(default)]
    total_item_count: u32,
    #[serde(default)]
    unread_item_count: u32,
    #[serde(default)]
    child_folder_count: u32,
}

#[derive(Debug, Deserialize)]
struct EmailAddress {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    address: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Recipient {
    email_address: EmailAddress,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FlagStatus {
    flag_status: String,
}

#[derive(Debug, Deserialize)]
struct GHeader {
    name: String,
    value: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GAttachment {
    id: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    content_type: Option<String>,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    is_inline: bool,
    #[serde(default)]
    content_id: Option<String>,
    #[serde(default)]
    content_bytes: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProbeFolder {
    #[serde(default)]
    total_item_count: u32,
    #[serde(default)]
    unread_item_count: u32,
}

#[derive(Debug, Deserialize)]
struct SentSample {
    #[serde(default)]
    from: Option<Recipient>,
    #[serde(default)]
    sender: Option<Recipient>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GMessage {
    id: String,
    #[serde(rename = "@removed")]
    removed: Option<Value>,
    conversation_id: Option<String>,
    internet_message_id: Option<String>,
    subject: Option<String>,
    body_preview: Option<String>,
    from: Option<Recipient>,
    #[serde(default)]
    to_recipients: Vec<Recipient>,
    #[serde(default)]
    cc_recipients: Vec<Recipient>,
    received_date_time: Option<String>,
    is_read: Option<bool>,
    flag: Option<FlagStatus>,
    has_attachments: Option<bool>,
    is_draft: Option<bool>,
    #[serde(default)]
    internet_message_headers: Vec<GHeader>,
}

fn addr(r: &Recipient) -> Option<Address> {
    let a = r.email_address.address.clone()?;
    Some(Address::new(r.email_address.name.as_deref(), a))
}

fn ts(s: &str) -> i64 {
    time::OffsetDateTime::parse(s, &time::format_description::well_known::Rfc3339).map(|t| t.unix_timestamp()).unwrap_or(0)
}

fn iso(unix: i64) -> String {
    time::OffsetDateTime::from_unix_timestamp(unix)
        .ok()
        .and_then(|t| t.format(&time::format_description::well_known::Rfc3339).ok())
        .unwrap_or_else(|| "1970-01-01T00:00:00Z".into())
}

/// The stored id for a Graph message.
pub fn message_id(account: &AccountId, graph_id: &str) -> MessageId {
    MessageId::new(format!("{}/graph/{graph_id}", account.as_str()))
}

/// Maps a Graph message to Penmail's metadata.
fn meta(account: &AccountId, mailbox: &MailboxId, m: &GMessage) -> MessageMeta {
    MessageMeta {
        id: message_id(account, &m.id),
        account: account.clone(),
        mailbox: mailbox.clone(),
        uid: 0,
        remote_id: Some(m.id.clone()),
        message_id: m.internet_message_id.as_deref().map(crate::parse::bare_id),
        in_reply_to: None,
        references: Vec::new(),
        thread: ThreadId::new(match &m.conversation_id {
            Some(c) => format!("conv:{c}"),
            None => format!("conv:{}", m.id),
        }),
        from: m.from.as_ref().and_then(addr),
        to: m.to_recipients.iter().filter_map(addr).collect(),
        cc: m.cc_recipients.iter().filter_map(addr).collect(),
        subject: m.subject.clone().unwrap_or_default().trim().to_owned(),
        snippet: pm_core::snippet_of(m.body_preview.as_deref().unwrap_or(""), crate::parse::SNIPPET),
        date: m.received_date_time.as_deref().map(ts).unwrap_or(0),
        flags: Flags {
            seen: m.is_read.unwrap_or(false),
            flagged: m.flag.as_ref().is_some_and(|f| f.flag_status == "flagged"),
            draft: m.is_draft.unwrap_or(false),
            ..Flags::default()
        },
        size: 0,
        has_attachments: m.has_attachments.unwrap_or(false),
    }
}

/// Well-known folder names and their roles.
const WELL_KNOWN: [(&str, MailboxRole); 6] = [
    ("inbox", MailboxRole::Inbox),
    ("sentitems", MailboxRole::Sent),
    ("drafts", MailboxRole::Drafts),
    ("archive", MailboxRole::Archive),
    ("deleteditems", MailboxRole::Trash),
    ("junkemail", MailboxRole::Junk),
];

fn well_known_name(role: MailboxRole) -> Option<&'static str> {
    WELL_KNOWN.iter().find(|(_, r)| *r == role).map(|(n, _)| *n)
}

#[derive(Debug, Deserialize)]
struct BatchResponse {
    responses: Vec<BatchSubResponse>,
}

#[derive(Debug, Deserialize)]
struct BatchSubResponse {
    id: String,
    status: u16,
    #[serde(default)]
    body: Value,
}

impl GraphProvider {
    pub fn new(account: AccountId, tokens: Arc<oauth::TokenSource>, http: reqwest::Client) -> Self {
        Self {
            account,
            owner: Owner::Me,
            base: GRAPH.into(),
            http,
            tokens,
            well_known_cache: Mutex::new(None),
            folder_cache: Arc::new(Mutex::new(None)),
        }
    }

    /// Targets a shared mailbox (`/users/{address}/...`) using this provider's token source.
    pub fn for_mailbox(mut self, address: &str) -> Result<Self> {
        self.owner = Owner::user(address)?;
        self.well_known_cache = Mutex::new(None);
        Ok(self)
    }

    /// Points at another Graph origin (tests: a mock server).
    pub fn with_base(mut self, base: impl Into<String>) -> Self {
        self.base = base.into();
        self
    }

    /// Shares a per-account folder cache across sync passes.
    pub fn with_folder_cache(mut self, cache: FolderCache) -> Self {
        self.folder_cache = cache;
        self
    }

    /// Clears the cached folder list so the next `list_mailboxes` hits Graph.
    pub fn invalidate_folder_cache(&self) {
        if let Ok(mut guard) = self.folder_cache.lock() {
            *guard = None;
        }
    }

    pub fn owner(&self) -> &Owner {
        &self.owner
    }

    /// Returns the shared OAuth [`oauth::TokenSource`] so shared children and the parent's
    /// Exchange Online doorbell share the same single-flight refresh mutex and rotated Keychain
    /// refresh token.
    pub fn tokens(&self) -> &Arc<oauth::TokenSource> {
        &self.tokens
    }

    fn url(&self, path: &str) -> String {
        if path.starts_with("http") { path.to_owned() } else { format!("{}{path}", self.base) }
    }

    /// One request with the account's token; refreshes once on a 401 and waits out a 429.
    async fn call(&self, method: reqwest::Method, path: &str, body: Option<&Value>) -> Result<reqwest::Response> {
        if matches!(self.owner, Owner::User(_)) && self.tokens.shared_lost() {
            return Err(Error::ConsentNeeded { admin: false });
        }
        let mut forced = false;
        let mut throttled = 0;
        loop {
            let tok = self.tokens.access(forced).await?;
            if matches!(self.owner, Owner::User(_)) && self.tokens.shared_lost() {
                return Err(Error::ConsentNeeded { admin: false });
            }
            let mut rb =
                self.http.request(method.clone(), self.url(path)).bearer_auth(tok.as_str()).header("Prefer", "IdType=\"ImmutableId\"");
            if let Some(b) = body {
                rb = rb.json(b);
            }
            let res = rb.send().await.map_err(|e| crate::reqwest_err("Graph", e))?;
            match res.status().as_u16() {
                401 if !forced => forced = true,
                429 | 503 if throttled < 3 => {
                    let wait = crate::parse_retry_after(res.headers(), 2);
                    if res.status().as_u16() == 429 && wait > 5 {
                        return Ok(res);
                    }
                    throttled += 1;
                    tokio::time::sleep(std::time::Duration::from_secs(wait.min(5))).await;
                }
                _ => return Ok(res),
            }
        }
    }

    async fn get_json<T: serde::de::DeserializeOwned>(&self, path: &str) -> Result<T> {
        let res = self.call(reqwest::Method::GET, path, None).await?;
        check(res, &self.owner).await?.json().await.map_err(|e| Error::Other(format!("Graph: {e}")))
    }

    /// Checks whether the parent's sign-in can open `address`'s Inbox.
    pub async fn probe(&self, address: &str) -> Probe {
        let owner = match Owner::user(address) {
            Ok(o) => o,
            Err(e) => return Probe::Failed(e.to_string()),
        };
        let path = format!("{}/mailFolders/inbox?$select=id,totalItemCount,unreadItemCount", owner.root());
        let res = match self.call(reqwest::Method::GET, &path, None).await {
            Ok(r) => r,
            Err(e) => return Probe::Failed(e.to_string()),
        };
        let status = res.status();
        match status.as_u16() {
            200..=299 => match res.json::<ProbeFolder>().await {
                Ok(f) => Probe::Opens { total: f.total_item_count, unread: f.unread_item_count },
                Err(e) => Probe::Failed(format!("Graph: {e}")),
            },
            403 => Probe::NoAccess,
            404 => Probe::NotFound,
            s => {
                let body: Value = res.json().await.unwrap_or(Value::Null);
                let code = body["error"]["code"].as_str().unwrap_or("");
                Probe::Failed(if code.is_empty() { format!("HTTP {s}") } else { format!("HTTP {s} ({code})") })
            }
        }
    }

    /// Inspects the newest Sent Items message to learn whether Exchange sends as `SendAs`
    /// (`sender == from`) or `OnBehalf` (`sender != from`). Returns `Unknown` if empty.
    pub async fn learn_send_mode(&self) -> Result<SendMode> {
        let path = format!("{}/mailFolders/sentitems/messages?$top=5&$orderby=sentDateTime+desc&$select=from,sender", self.owner.root());
        let res = self.call(reqwest::Method::GET, &path, None).await?;
        if res.status().as_u16() == 404 {
            return Ok(SendMode::Unknown);
        }
        let page: Page<SentSample> = check(res, &self.owner).await?.json().await.map_err(|e| Error::Other(format!("Graph: {e}")))?;
        for item in &page.value {
            let from = item.from.as_ref().and_then(|r| r.email_address.address.as_deref()).map(str::trim).filter(|s| !s.is_empty());
            let sender = item.sender.as_ref().and_then(|r| r.email_address.address.as_deref()).map(str::trim).filter(|s| !s.is_empty());
            if let (Some(f), Some(s)) = (from, sender) {
                return Ok(if f.eq_ignore_ascii_case(s) { SendMode::SendAs } else { SendMode::OnBehalf });
            }
        }
        Ok(SendMode::Unknown)
    }

    async fn folders(&self) -> Result<Vec<Folder>> {
        let root = self.owner.root();
        let mut out = Vec::new();
        let mut next = Some(format!("{root}/mailFolders?$top=100&includeHiddenFolders=false"));
        while let Some(u) = next {
            let p: Page<Folder> = self.get_json(&u).await?;
            out.extend(p.value);
            next = p.next;
        }
        // One level of children (Archive/2026 and friends).
        let parents: Vec<(String, String)> =
            out.iter().filter(|f| f.child_folder_count > 0).map(|f| (f.id.clone(), f.display_name.clone())).collect();
        for (id, parent) in parents {
            let p: Page<Folder> = self.get_json(&format!("{root}/mailFolders/{id}/childFolders?$top=100")).await?;
            out.extend(p.value.into_iter().map(|f| Folder { display_name: format!("{parent}/{}", f.display_name), ..f }));
        }
        Ok(out)
    }

    /// Graph ids of the well-known folders (memoised on this provider instance).
    async fn well_known(&self) -> Vec<(String, MailboxRole)> {
        if let Ok(cache) = self.well_known_cache.lock()
            && let Some(cached) = cache.as_ref()
        {
            return cached.clone();
        }
        let root = self.owner.root();
        let mut out = Vec::new();
        for (name, role) in WELL_KNOWN {
            if let Ok(res) = self.call(reqwest::Method::GET, &format!("{root}/mailFolders/{name}?$select=id"), None).await
                && res.status().is_success()
                && let Ok(v) = res.json::<Value>().await
                && let Some(id) = v["id"].as_str()
            {
                out.push((id.to_owned(), role));
            }
        }
        if !out.is_empty()
            && let Ok(mut cache) = self.well_known_cache.lock()
        {
            *cache = Some(out.clone());
        }
        out
    }

    fn apply_page(&self, mailbox: &Mailbox, p: &Page<GMessage>, d: &mut Delta) {
        for m in &p.value {
            if m.removed.is_some() {
                d.removed_ids.push(message_id(&self.account, &m.id));
            } else {
                let mm = meta(&self.account, &mailbox.id, m);
                if let Some(auth) = m
                    .internet_message_headers
                    .iter()
                    .find(|h| {
                        h.name.eq_ignore_ascii_case("Authentication-Results")
                            || h.name.eq_ignore_ascii_case("X-MS-Exchange-Authentication-Results")
                    })
                    .map(|h| h.value.clone())
                {
                    d.auth_results.push((mm.id.clone(), auth));
                }
                d.messages.push(mm);
            }
        }
    }

    /// Follows pages of a messages query into a delta.
    async fn pages(&self, mailbox: &Mailbox, first: String, max: Option<usize>) -> Result<(Delta, Option<String>)> {
        let mut d = Delta::default();
        let mut next = Some(first);
        let mut delta_link = None;
        let mut more = None;
        while let Some(u) = next.take() {
            let res = self.call(reqwest::Method::GET, &u, None).await?;
            if res.status().as_u16() == 410 {
                return Err(Error::Other("Graph: sync token expired".into()));
            }
            let p: Page<GMessage> = check(res, &self.owner).await?.json().await.map_err(|e| Error::Other(format!("Graph: {e}")))?;
            self.apply_page(mailbox, &p, &mut d);
            delta_link = p.delta.or(delta_link);
            if max.is_some_and(|n| d.messages.len() >= n) {
                more = p.next;
                break;
            }
            next = p.next;
        }
        Ok((Delta { token: delta_link, ..d }, more))
    }

    fn delta_start_url(&self, r: &DeltaRequest) -> String {
        match &r.token {
            Some(t) => t.clone(),
            None => {
                let since = iso(now() - WINDOW_DAYS * 86_400);
                format!(
                    "{}/mailFolders/{}/messages/delta?$select={SELECT_DELTA}&$filter=receivedDateTime+ge+{since}&$top=100",
                    self.owner.root(),
                    r.mailbox.remote_name
                )
            }
        }
    }

    fn relative_batch_url(&self, raw: &str) -> String {
        if let Some(rest) = raw.strip_prefix(&self.base) {
            return if rest.starts_with('/') { rest.to_owned() } else { format!("/{rest}") };
        }
        if let Ok(u) = url::Url::parse(raw) {
            let mut p = u.path().to_owned();
            for prefix in ["/v1.0", "/beta"] {
                if let Some(stripped) = p.strip_prefix(prefix) {
                    p = stripped.to_owned();
                    break;
                }
            }
            if !p.starts_with('/') {
                p.insert(0, '/');
            }
            if let Some(q) = u.query() {
                p.push('?');
                p.push_str(q);
            }
            return p;
        }
        if raw.starts_with('/') { raw.to_owned() } else { format!("/{raw}") }
    }

    fn finalize_delta(&self, r: &DeltaRequest, d: &mut Delta) {
        let full = r.token.is_none();
        d.mode = if full { SyncMode::Full } else { SyncMode::Token };
        if full {
            if r.mailbox.total > 0 {
                d.server_total = Some(r.mailbox.total);
            }
            // The window is complete when the folder holds no more than it.
            d.backfill_done = Some(d.messages.len() as u32 >= r.mailbox.total);
        }
    }

    async fn delta_one(&self, r: &DeltaRequest) -> Result<Delta> {
        let start = self.delta_start_url(r);
        let res = self.pages(&r.mailbox, start, None).await;
        let (mut d, _) = match res {
            Err(Error::Other(m)) if m.contains("expired") => {
                // Start over from the window.
                let r2 = DeltaRequest { token: None, ..r.clone() };
                return Box::pin(self.delta_one(&r2)).await;
            }
            other => other?,
        };
        self.finalize_delta(r, &mut d);
        Ok(d)
    }

    /// Executes up to 4 folder deltas in one Graph `POST /$batch` request, falling back to
    /// sequential `delta_one` calls if the batch endpoint or any sub-request fails.
    async fn delta_batch(&self, chunk: &[DeltaRequest]) -> Result<Vec<Delta>> {
        let requests: Vec<Value> = chunk
            .iter()
            .enumerate()
            .map(|(idx, r)| {
                json!({
                    "id": idx.to_string(),
                    "method": "GET",
                    "url": self.relative_batch_url(&self.delta_start_url(r)),
                    "headers": {
                        "Prefer": "IdType=\"ImmutableId\""
                    }
                })
            })
            .collect();
        let body = json!({ "requests": requests });
        let res = match self.call(reqwest::Method::POST, "/$batch", Some(&body)).await {
            Ok(res) => res,
            Err(e)
                if matches!(
                    e.classify(),
                    ErrorKind::Auth { .. } | ErrorKind::Consent { .. } | ErrorKind::RateLimited { .. } | ErrorKind::NoAccess { .. }
                ) =>
            {
                return Err(e);
            }
            Err(_) => return self.delta_sequential(chunk).await,
        };
        if matches!(res.status().as_u16(), 401 | 403 | 429) {
            return check(res, &self.owner).await.map(|_| Vec::new());
        }
        if !res.status().is_success() {
            return self.delta_sequential(chunk).await;
        }
        let Ok(batch) = res.json::<BatchResponse>().await else {
            return self.delta_sequential(chunk).await;
        };
        let mut out = Vec::with_capacity(chunk.len());
        for (idx, r) in chunk.iter().enumerate() {
            let id = idx.to_string();
            let sub = batch.responses.iter().find(|s| s.id == id);
            match sub {
                Some(s) if s.status == 200 => match serde_json::from_value::<Page<GMessage>>(s.body.clone()) {
                    Ok(page) => {
                        let mut d = Delta::default();
                        self.apply_page(&r.mailbox, &page, &mut d);
                        d.token = page.delta;
                        if let Some(next_url) = page.next {
                            let (more, _) = self.pages(&r.mailbox, next_url, None).await?;
                            d.messages.extend(more.messages);
                            d.removed_ids.extend(more.removed_ids);
                            d.auth_results.extend(more.auth_results);
                            d.token = more.token.or(d.token);
                        }
                        self.finalize_delta(r, &mut d);
                        out.push(d);
                    }
                    Err(_) => out.push(self.delta_one(r).await?),
                },
                Some(s) if s.status == 410 => {
                    let r2 = DeltaRequest { token: None, ..r.clone() };
                    out.push(self.delta_one(&r2).await?);
                }
                _ => out.push(self.delta_one(r).await?),
            }
        }
        Ok(out)
    }

    async fn delta_sequential(&self, reqs: &[DeltaRequest]) -> Result<Vec<Delta>> {
        let mut out = Vec::with_capacity(reqs.len());
        for r in reqs {
            out.push(self.delta_one(r).await?);
        }
        Ok(out)
    }
}

fn check_parsed(status: reqwest::StatusCode, retry_after: u64, body: &Value, owner: &Owner) -> Error {
    let code = body["error"]["code"].as_str().unwrap_or("").to_owned();
    let msg = body["error"]["message"].as_str().unwrap_or("").to_owned();
    match (status.as_u16(), owner) {
        (401, _) => Error::Login(format!("Microsoft refused access ({code})")),
        (403, Owner::User(mailbox)) => {
            if code.eq_ignore_ascii_case("ErrorSendAsDenied") {
                Error::SendDenied { mailbox: mailbox.clone() }
            } else {
                Error::NoAccess { mailbox: mailbox.clone(), code }
            }
        }
        (403, Owner::Me) => Error::Login(format!("Microsoft refused access ({code})")),
        (404, Owner::User(mailbox)) if matches!(code.as_str(), "ErrorInvalidUser" | "ResourceNotFound" | "MailboxNotEnabledForRESTAPI") => {
            Error::NoMailbox { mailbox: mailbox.clone() }
        }
        (429, _) => Error::RateLimited {
            provider: "Microsoft Graph".into(),
            host: "graph.microsoft.com".into(),
            retry_after_secs: retry_after,
            detail: if msg.is_empty() { "Microsoft Graph rate limit reached".into() } else { msg },
        },
        (404, _) => Error::Other(format!("Graph: not found ({code})")),
        (s, _) if s >= 500 => Error::Other(format!("Graph: HTTP {s} {code}")),
        (s, _) => Error::Other(format!("Graph: HTTP {s} {code}: {msg}")),
    }
}

async fn check(res: reqwest::Response, owner: &Owner) -> Result<reqwest::Response> {
    let status = res.status();
    if status.is_success() {
        return Ok(res);
    }
    let retry_after = crate::parse_retry_after(res.headers(), 30);
    let body: Value = res.json().await.unwrap_or(Value::Null);
    Err(check_parsed(status, retry_after, &body, owner))
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn recipients(list: &[Address]) -> Value {
    Value::Array(list.iter().map(|a| json!({"emailAddress": {"name": a.name.clone().unwrap_or_default(), "address": a.email}})).collect())
}

/// The `sendMail` body for a message.
pub fn send_body(msg: &Outgoing) -> Value {
    let mut headers = Vec::new();
    // Graph only allows custom `x-` headers here; threading for replies uses In-Reply-To via
    // the createReply API in a later version. Keep the subject and conversation instead.
    if let Some(irt) = &msg.in_reply_to {
        headers.push(json!({"name": "x-penmail-in-reply-to", "value": format!("<{irt}>")}));
    }
    use base64::Engine;
    let body = match &msg.html {
        Some(html) => json!({"contentType": "HTML", "content": html}),
        None => json!({"contentType": "Text", "content": msg.text}),
    };
    let mut m = json!({
        "subject": msg.subject,
        "body": body,
        "from": {"emailAddress": {"name": msg.from.name.clone().unwrap_or_default(), "address": msg.from.email}},
        "toRecipients": recipients(&msg.to),
        "ccRecipients": recipients(&msg.cc),
        "bccRecipients": recipients(&msg.bcc),
    });
    if !msg.attachments.is_empty() {
        m["attachments"] = Value::Array(
            msg.attachments
                .iter()
                .map(|a| {
                    json!({
                        "@odata.type": "#microsoft.graph.fileAttachment",
                        "name": a.filename,
                        "contentType": a.content_type,
                        "contentBytes": base64::engine::general_purpose::STANDARD.encode(&a.data),
                    })
                })
                .collect(),
        );
    }
    if !headers.is_empty() {
        m["internetMessageHeaders"] = Value::Array(headers);
    }
    // Send later: Exchange holds the message in the Outbox until PidTagDeferredSendTime
    // (0x3FEF, PT_SYSTIME), then sends it, Mac on or off.
    if let Some(at) = msg.send_at
        && let Ok(t) = time::OffsetDateTime::from_unix_timestamp(at)
        && let Ok(iso) = t.format(&time::format_description::well_known::Rfc3339)
    {
        m["singleValueExtendedProperties"] = json!([{ "id": "SystemTime 0x3FEF", "value": iso }]);
    }
    json!({"message": m, "saveToSentItems": true})
}

#[async_trait]
impl Provider for GraphProvider {
    fn schedules(&self) -> bool {
        true
    }

    async fn verify(&self) -> Result<()> {
        let path = match &self.owner {
            Owner::Me => "/me?$select=id,mail,userPrincipalName".to_owned(),
            Owner::User(_) => format!("{}/mailFolders/inbox?$select=id", self.owner.root()),
        };
        let _: Value = self.get_json(&path).await?;
        Ok(())
    }

    async fn list_mailboxes(&self) -> Result<Vec<Mailbox>> {
        if let Ok(guard) = self.folder_cache.lock()
            && let Some((at, boxes)) = guard.as_ref()
            && at.elapsed() < FOLDER_CACHE_TTL
        {
            return Ok(boxes.clone());
        }
        let folders = self.folders().await?;
        let known = self.well_known().await;
        let boxes: Vec<Mailbox> = folders
            .into_iter()
            .map(|f| {
                let role = known.iter().find(|(id, _)| *id == f.id).map(|(_, r)| *r).unwrap_or(MailboxRole::Other);
                Mailbox {
                    id: MailboxId::for_remote(&self.account, &f.id),
                    account: self.account.clone(),
                    remote_name: f.id,
                    name: if role == MailboxRole::Inbox { "Inbox".into() } else { f.display_name },
                    role,
                    uid_validity: None,
                    unread: f.unread_item_count,
                    total: f.total_item_count,
                }
            })
            .collect();
        if let Ok(mut guard) = self.folder_cache.lock() {
            *guard = Some((Instant::now(), boxes.clone()));
        }
        Ok(boxes)
    }

    async fn fetch_recent(&self, mailbox: &Mailbox, limit: u32) -> Result<FetchBatch> {
        let u = format!(
            "{}/mailFolders/{}/messages?$select={SELECT}&$orderby=receivedDateTime+desc&$top={}",
            self.owner.root(),
            mailbox.remote_name,
            limit.min(100)
        );
        let (d, _) = self.pages(mailbox, u, Some(limit as usize)).await?;
        Ok(FetchBatch { messages: d.messages, ..FetchBatch::default() })
    }

    async fn sync_deltas(&self, reqs: &[DeltaRequest], _window: u32) -> Result<Vec<Delta>> {
        if reqs.len() <= 1 {
            return self.delta_sequential(reqs).await;
        }
        let mut out = Vec::with_capacity(reqs.len());
        for chunk in reqs.chunks(4) {
            if chunk.len() == 1 {
                out.push(self.delta_one(&chunk[0]).await?);
            } else {
                out.extend(self.delta_batch(chunk).await?);
            }
        }
        Ok(out)
    }

    async fn backfill(&self, req: &DeltaRequest, batch: u32) -> Result<Delta> {
        // Below the oldest stored message, newest first.
        let oldest = req.oldest_date.unwrap_or_else(now);
        let u = format!(
            "{}/mailFolders/{}/messages?$select={SELECT}&$filter=receivedDateTime+lt+{}&$orderby=receivedDateTime+desc&$top={}",
            self.owner.root(),
            req.mailbox.remote_name,
            iso(oldest),
            batch.min(100)
        );
        let (mut d, more) = self.pages(&req.mailbox, u, Some(batch as usize)).await?;
        d.token = None;
        d.backfill_done = Some(more.is_none() && (d.messages.len() as u32) < batch.min(100));
        Ok(d)
    }

    async fn fetch_raw(&self, msg: &MessageMeta) -> Result<Vec<u8>> {
        let id = msg.remote_id.as_deref().ok_or_else(|| Error::Other("Graph: message has no id".into()))?;
        let res = self.call(reqwest::Method::GET, &format!("{}/messages/{id}/$value", self.owner.root()), None).await?;
        Ok(check(res, &self.owner).await?.bytes().await.map_err(|e| crate::reqwest_err("Graph body", e))?.to_vec())
    }

    async fn fetch_raw_capped(&self, msg: &MessageMeta, max_bytes: usize) -> Result<crate::CappedBody> {
        if msg.size > 0 && msg.size as usize > max_bytes {
            return Ok(crate::CappedBody::TooLarge(u64::from(msg.size)));
        }
        let id = msg.remote_id.as_deref().ok_or_else(|| Error::Other("Graph: message has no id".into()))?;
        let res = self.call(reqwest::Method::GET, &format!("{}/messages/{id}/$value", self.owner.root()), None).await?;
        crate::read_response_capped("Graph body", check(res, &self.owner).await?, max_bytes).await
    }

    async fn fetch_attachments(&self, msg: &MessageMeta) -> Result<Vec<Attachment>> {
        let id = msg.remote_id.as_deref().ok_or_else(|| Error::Other("Graph: message has no id".into()))?;
        let path = format!("{}/messages/{id}/attachments?$select=id,name,contentType,size,isInline,contentId", self.owner.root());
        let page: Page<GAttachment> = self.get_json(&path).await?;
        Ok(page
            .value
            .into_iter()
            .map(|a| Attachment {
                id: a.id.clone(),
                message: msg.id.clone(),
                filename: a.name.unwrap_or_else(|| "attachment".into()),
                content_type: a.content_type.unwrap_or_else(|| "application/octet-stream".into()).to_ascii_lowercase(),
                size: a.size,
                content_id: a.content_id.as_deref().map(crate::parse::bare_id).filter(|s| !s.is_empty()),
                inline: a.is_inline,
                part_id: Some(a.id),
            })
            .collect())
    }

    async fn fetch_attachment(&self, msg: &MessageMeta, att: &Attachment) -> Result<Vec<u8>> {
        let id = msg.remote_id.as_deref().ok_or_else(|| Error::Other("Graph: message has no id".into()))?;
        let att_id = att.part_id.as_deref().unwrap_or(&att.id);
        let root = self.owner.root();
        let got: GAttachment = self.get_json(&format!("{root}/messages/{id}/attachments/{att_id}")).await?;
        if let Some(b64) = got.content_bytes {
            return base64::engine::general_purpose::STANDARD
                .decode(b64.trim())
                .map_err(|e| Error::Other(format!("Graph attachment base64: {e}")));
        }
        let res = self.call(reqwest::Method::GET, &format!("{root}/messages/{id}/attachments/{att_id}/$value"), None).await?;
        Ok(check(res, &self.owner).await?.bytes().await.map_err(|e| crate::reqwest_err("Graph attachment", e))?.to_vec())
    }

    async fn send(&self, msg: &Outgoing) -> Result<String> {
        let body = send_body(msg);
        let path = format!("{}/sendMail", self.owner.root());
        let res = self.call(reqwest::Method::POST, &path, Some(&body)).await?;
        if res.status().is_success() {
            // Graph assigns the Message-ID; the Sent Items copy arrives with the next delta.
            return Ok(String::new());
        }
        let status = res.status();
        let retry_after = crate::parse_retry_after(res.headers(), 30);
        let err_body: Value = res.json().await.unwrap_or(Value::Null);
        let code = err_body["error"]["code"].as_str().unwrap_or("");
        if status.as_u16() == 403 && code.eq_ignore_ascii_case("ErrorSendAsDenied") {
            let mailbox = match &self.owner {
                Owner::User(addr) => addr.clone(),
                Owner::Me => msg.from.email.clone(),
            };
            return Err(Error::SendDenied { mailbox });
        }
        // Delegate-only folder access without Full Access can fail /users/{shared}/sendMail with
        // ErrorAccessDenied; retry once via /me/sendMail with the same message.from.
        if status.as_u16() == 403 && code.eq_ignore_ascii_case("ErrorAccessDenied") && matches!(self.owner, Owner::User(_)) {
            let retry = self.call(reqwest::Method::POST, "/me/sendMail", Some(&body)).await?;
            if retry.status().is_success() {
                return Ok(String::new());
            }
            check(retry, &self.owner).await?;
            return Ok(String::new());
        }
        Err(check_parsed(status, retry_after, &err_body, &self.owner))
    }

    async fn apply(&self, ops: &[pm_store::Op]) -> Vec<Result<Applied>> {
        let mut out = Vec::with_capacity(ops.len());
        for op in ops {
            out.push(self.apply_one(op).await);
        }
        out
    }

    async fn append_raw(&self, mailbox: &str, raw: &[u8], seen: bool) -> Result<()> {
        let parsed = crate::parse::body(raw);
        let msg = mail_parser::MessageParser::default().parse(raw);
        let subject = msg.as_ref().and_then(|m| m.subject()).unwrap_or_default();
        let (content_type, content) = match parsed.html {
            Some(html) => ("HTML", html),
            None => ("Text", parsed.text),
        };
        let payload = json!({
            "subject": subject,
            "isRead": seen,
            "body": { "contentType": content_type, "content": content },
        });
        let path = format!("{}/mailFolders/{mailbox}/messages", self.owner.root());
        let res = self.call(reqwest::Method::POST, &path, Some(&payload)).await?;
        check(res, &self.owner).await?;
        Ok(())
    }
}

/// Inbox rules (`MailboxSettings.ReadWrite`): Penmail's rules as Outlook's own.
impl GraphProvider {
    /// Every inbox rule, Penmail's and the person's. Refused without a request for shared mailboxes.
    pub async fn message_rules(&self) -> Result<Vec<Value>> {
        if matches!(self.owner, Owner::User(_)) {
            return Err(Error::Unsupported("Outlook rules on a shared mailbox"));
        }
        let p: Page<Value> = self.get_json("/me/mailFolders/inbox/messageRules").await?;
        Ok(p.value)
    }

    /// Folder path (as Penmail shows it, e.g. `Archive/2026`) → Graph folder id.
    pub async fn folder_ids(&self) -> Result<Vec<(String, String)>> {
        let mut out: Vec<(String, String)> = self.folders().await?.into_iter().map(|f| (f.display_name, f.id)).collect();
        for (id, role) in self.well_known().await {
            if role == MailboxRole::Archive {
                out.push(("Archive".into(), id));
            }
        }
        Ok(out)
    }

    /// Makes Penmail's rules at Outlook match `rules`: creates or replaces each tagged rule,
    /// removes tagged rules the vault no longer has, and leaves the person's own rules alone.
    /// Returns the ids of rules that couldn't be installed (a folder that doesn't exist).
    /// Refused without a request for shared mailboxes.
    pub async fn install_rules(&self, rules: &[pm_rules::Rule]) -> Result<Vec<String>> {
        if matches!(self.owner, Owner::User(_)) {
            return Err(Error::Unsupported("Outlook rules on a shared mailbox"));
        }
        let existing = pm_rules::graph::parse(&self.message_rules().await?);
        let folders = self.folder_ids().await?;
        let resolve = |p: &str| folders.iter().find(|(n, _)| n.eq_ignore_ascii_case(p)).map(|(_, id)| id.clone());
        let mut skipped = Vec::new();
        for (n, r) in rules.iter().enumerate() {
            let Some(body) = pm_rules::graph::compile(r, n as u32 + 1, &resolve) else {
                skipped.push(r.id.clone());
                continue;
            };
            let current = existing.iter().find(|e| e.id == r.id);
            // Unchanged: leave it. Changed in Penmail or at Outlook: replace it.
            if let Some(e) = current {
                let wanted = body["displayName"].as_str().unwrap_or_default().rsplit(':').next().unwrap_or_default().to_owned();
                if !e.edited() && e.recorded == wanted {
                    continue;
                }
                let res =
                    self.call(reqwest::Method::PATCH, &format!("/me/mailFolders/inbox/messageRules/{}", e.graph_id), Some(&body)).await?;
                check(res, &self.owner).await?;
            } else {
                let res = self.call(reqwest::Method::POST, "/me/mailFolders/inbox/messageRules", Some(&body)).await?;
                check(res, &self.owner).await?;
            }
        }
        for e in existing.iter().filter(|e| !rules.iter().any(|r| r.id == e.id)) {
            let res = self.call(reqwest::Method::DELETE, &format!("/me/mailFolders/inbox/messageRules/{}", e.graph_id), None).await?;
            if res.status().as_u16() != 404 {
                check(res, &self.owner).await?;
            }
        }
        Ok(skipped)
    }

    async fn apply_one(&self, op: &pm_store::Op) -> Result<Applied> {
        use pm_core::MailAction as A;
        let Some(id) = op.remote_id.as_deref() else { return Ok(Applied::Gone) };
        let path = format!("{}/messages/{id}", self.owner.root());
        let (method, path, body) = match &op.action {
            A::Seen { on } => (reqwest::Method::PATCH, path, Some(json!({"isRead": on}))),
            A::Flagged { on } => {
                (reqwest::Method::PATCH, path, Some(json!({"flag": {"flagStatus": if *on { "flagged" } else { "notFlagged" }}})))
            }
            A::MoveToRole { role } => {
                let dest = well_known_name(*role).ok_or_else(|| Error::Other(format!("no {} folder", role.as_str())))?;
                (reqwest::Method::POST, format!("{path}/move"), Some(json!({"destinationId": dest})))
            }
            A::CopyThenArchive { .. } => (reqwest::Method::POST, format!("{path}/move"), Some(json!({"destinationId": "archive"}))),
            A::MoveTo { mailbox } | A::Restore { to: mailbox } => {
                let dest =
                    mailbox.as_str().strip_prefix(self.account.as_str()).and_then(|s| s.strip_prefix('/')).unwrap_or(mailbox.as_str());
                (reqwest::Method::POST, format!("{path}/move"), Some(json!({"destinationId": dest})))
            }
            A::Expunge => (reqwest::Method::DELETE, path, None),
        };
        let res = self.call(method, &path, body.as_ref()).await?;
        if res.status().as_u16() == 404 {
            if matches!(op.action, A::MoveTo { .. } | A::Restore { .. }) {
                self.invalidate_folder_cache();
            }
            return Ok(Applied::Gone);
        }
        let res = check(res, &self.owner).await?;
        if op.action.moves() && !matches!(op.action, A::Expunge) {
            // The moved copy has a new id; the next delta brings it in its new folder.
            let v: Value = res.json().await.unwrap_or(Value::Null);
            return Ok(Applied::Done(v["parentFolderId"].as_str().map(str::to_owned)));
        }
        Ok(Applied::Done(None))
    }
}

#[cfg(test)]
mod tests;
