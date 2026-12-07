//! Resend Inboxes: mail received on a domain verified with Resend, read through Resend's
//! receiving API with the person's own API key (in the Keychain), and replies sent through the
//! Resend API. See pentelic.ai/docs/connect-resend-inboxes.
//!
//! - **Mailboxes:** Resend has no folders, so an account has two: Inbox (`GET
//!   /emails/receiving?to=<the account's addresses>`) and Sent (`GET /emails`, the team's sent
//!   mail, kept when it's from one of the account's addresses).
//! - **Sync:** lists are newest first with cursor pagination (`after=<id>` pages older). The first
//!   pass takes the newest window; later passes read from the top until they reach the newest id
//!   seen before, which is the mailbox's sync token. Backfill pages older with
//!   `after=<oldest id stored>`.
//! - **Bodies:** fetched when a message is opened, from the signed `raw.download_url` of
//!   `GET /emails/receiving/{id}` (the original RFC 5322 source), else rebuilt from its text/HTML.
//! - **Read, star, archive, delete:** Resend keeps no such state; they stay on this Mac (and in the
//!   vault later).
//! - **Rate limit:** Resend defaults to 10 req/s per team; Penmail peeks inbox with `limit=1`
//!   before paging, backs off when `ratelimit-remaining` drops below 20 %, and honours `retry-after`
//!   on 429.

use async_trait::async_trait;
use pm_core::{AccountId, Address, Attachment, Flags, Mailbox, MailboxId, MailboxRole, MessageId, MessageMeta, ThreadId};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Applied, Backpressure, Delta, DeltaRequest, Error, FetchBatch, Outgoing, Provider, Result, SyncMode};

pub const API: &str = "https://api.resend.com";
const INBOX: &str = "inbox";
const SENT: &str = "sent";
const DEFAULT_RATE_LIMIT: u32 = 10;

pub struct ResendProvider {
    account: AccountId,
    base: String,
    http: reqwest::Client,
    key: zeroize::Zeroizing<String>,
    /// The account's addresses: the receiving filter and the senders kept in Sent.
    addresses: Vec<String>,
}

impl std::fmt::Debug for ResendProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ResendProvider").field("account", &self.account).field("addresses", &self.addresses).finish_non_exhaustive()
    }
}

#[derive(Debug, Deserialize)]
struct List {
    #[serde(default)]
    has_more: bool,
    data: Vec<Email>,
}

/// Verification status of a Resend domain.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DomainStatus {
    NotStarted,
    Pending,
    Verified,
    PartiallyVerified,
    PartiallyFailed,
    Failed,
    TemporaryFailure,
    Unknown(String),
}

impl DomainStatus {
    pub fn is_verified(&self) -> bool {
        matches!(self, Self::Verified)
    }

    pub fn is_failed(&self) -> bool {
        matches!(self, Self::Failed | Self::PartiallyFailed | Self::TemporaryFailure)
    }

    pub fn label(&self) -> &str {
        match self {
            Self::Verified => "Verified",
            Self::Pending | Self::NotStarted => "Pending DNS",
            Self::PartiallyVerified => "Partially verified",
            Self::PartiallyFailed => "Partially failed",
            Self::Failed => "Verification failed",
            Self::TemporaryFailure => "Temporary failure",
            Self::Unknown(s) => s.as_str(),
        }
    }
}

impl<'de> Deserialize<'de> for DomainStatus {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Ok(match s.as_str() {
            "not_started" => Self::NotStarted,
            "pending" => Self::Pending,
            "verified" => Self::Verified,
            "partially_verified" => Self::PartiallyVerified,
            "partially_failed" => Self::PartiallyFailed,
            "failed" => Self::Failed,
            "temporary_failure" => Self::TemporaryFailure,
            _ => Self::Unknown(s),
        })
    }
}

/// Sending and receiving capabilities on a Resend domain.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct DomainCapabilities {
    #[serde(default)]
    pub sending: String,
    #[serde(default)]
    pub receiving: String,
}

impl DomainCapabilities {
    pub fn sending_enabled(&self) -> bool {
        self.sending.eq_ignore_ascii_case("enabled")
    }

    pub fn receiving_enabled(&self) -> bool {
        self.receiving.eq_ignore_ascii_case("enabled")
    }
}

/// One DNS record reported by `GET /domains/{id}`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct DomainRecord {
    #[serde(default)]
    pub record: String,
    #[serde(default)]
    pub name: String,
    #[serde(default, rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub ttl: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub value: String,
    #[serde(default)]
    pub priority: Option<u16>,
}

impl DomainRecord {
    pub fn is_verified(&self) -> bool {
        self.status.eq_ignore_ascii_case("verified")
    }

    pub fn is_failed(&self) -> bool {
        self.status.eq_ignore_ascii_case("failed") || self.status.eq_ignore_ascii_case("temporary_failure")
    }
}

/// A domain on the user's Resend account (`GET /domains` / `GET /domains/{id}`).
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Domain {
    pub id: String,
    pub name: String,
    pub status: DomainStatus,
    #[serde(default)]
    pub region: String,
    #[serde(default)]
    pub capabilities: DomainCapabilities,
    #[serde(default)]
    pub records: Vec<DomainRecord>,
}

impl Domain {
    pub fn is_verified(&self) -> bool {
        self.status.is_verified()
    }

    /// Short verified badge text, e.g. `"Verified · MX & DKIM"`.
    pub fn verified_label(&self) -> String {
        let has_mx =
            self.records.iter().any(|r| r.kind.eq_ignore_ascii_case("MX") && r.is_verified()) || self.capabilities.receiving_enabled();
        let has_dkim =
            self.records.iter().any(|r| r.record.eq_ignore_ascii_case("DKIM") && r.is_verified()) || self.capabilities.sending_enabled();
        match (has_mx, has_dkim) {
            (true, true) => "Verified · MX & DKIM".into(),
            (true, false) => "Verified · MX".into(),
            (false, true) => "Verified · DKIM".into(),
            (false, false) => "Verified".into(),
        }
    }

    /// Short explanation shown beside an unverified domain.
    pub fn pending_reason(&self) -> &'static str {
        let mx_missing = self
            .records
            .iter()
            .any(|r| (r.kind.eq_ignore_ascii_case("MX") || r.record.eq_ignore_ascii_case("Receiving")) && !r.is_verified());
        if mx_missing {
            return "MX record not detected";
        }
        let dkim_missing = self.records.iter().any(|r| r.record.eq_ignore_ascii_case("DKIM") && !r.is_verified());
        if dkim_missing {
            return "DKIM record not detected";
        }
        if !self.capabilities.receiving_enabled() && self.records.is_empty() {
            return "MX record not detected";
        }
        "DNS verification pending"
    }
}

#[derive(Debug, Deserialize)]
struct DomainList {
    #[serde(default)]
    has_more: bool,
    #[serde(default)]
    data: Vec<Domain>,
}

#[derive(Debug, Deserialize)]
struct Email {
    id: String,
    #[serde(default)]
    from: Option<String>,
    #[serde(default, deserialize_with = "strings")]
    to: Vec<String>,
    #[serde(default, deserialize_with = "strings")]
    cc: Vec<String>,
    #[serde(default)]
    subject: Option<String>,
    #[serde(default)]
    created_at: Option<String>,
    #[serde(default)]
    message_id: Option<String>,
    #[serde(default)]
    attachments: Option<Vec<Value>>,
}

/// `null`, a string, or a list of strings.
fn strings<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Vec<String>, D::Error> {
    Ok(match Option::<Value>::deserialize(d)? {
        Some(Value::String(s)) => vec![s],
        Some(Value::Array(a)) => a.into_iter().filter_map(|v| v.as_str().map(str::to_owned)).collect(),
        _ => Vec::new(),
    })
}

/// `Name <a@b>` or `a@b`.
fn address(s: &str) -> Option<Address> {
    pm_core::compose::parse_addresses(s).ok()?.into_iter().next()
}

/// Resend's two timestamp forms: RFC 3339 (`2026-10-09T14:37:40.951Z`) and Postgres-style
/// (`2026-04-03 22:13:42.674981+00`).
fn ts(s: &str) -> i64 {
    use time::format_description::well_known::Rfc3339;
    if let Ok(t) = time::OffsetDateTime::parse(s, &Rfc3339) {
        return t.unix_timestamp();
    }
    let fixed = s.replacen(' ', "T", 1);
    let fixed = if fixed.ends_with("+00") { format!("{fixed}:00") } else { fixed };
    time::OffsetDateTime::parse(&fixed, &Rfc3339).map(|t| t.unix_timestamp()).unwrap_or(0)
}

pub fn message_id(account: &AccountId, id: &str) -> MessageId {
    MessageId::new(format!("{}/resend/{id}", account.as_str()))
}

impl ResendProvider {
    pub fn new(account: AccountId, key: String, addresses: Vec<String>, http: reqwest::Client) -> Self {
        Self { account, base: API.into(), http, key: zeroize::Zeroizing::new(key), addresses }
    }

    pub fn with_base(mut self, base: impl Into<String>) -> Self {
        self.base = base.into();
        self
    }

    async fn get(&self, path_and_query: &str) -> Result<reqwest::Response> {
        let mut tries = 0;
        loop {
            let res = self
                .http
                .get(format!("{}{path_and_query}", self.base))
                .bearer_auth(self.key.as_str())
                .send()
                .await
                .map_err(|e| crate::reqwest_err("Resend", e))?;
            if res.status().as_u16() == 429 && tries < 2 {
                let wait = crate::parse_retry_after(res.headers(), 1);
                if wait > 3 {
                    return check(res).await;
                }
                tries += 1;
                tokio::time::sleep(std::time::Duration::from_secs(wait)).await;
                continue;
            }
            return check(res).await;
        }
    }

    async fn post_empty(&self, path_and_query: &str) -> Result<reqwest::Response> {
        let mut tries = 0;
        loop {
            let res = self
                .http
                .post(format!("{}{path_and_query}", self.base))
                .bearer_auth(self.key.as_str())
                .send()
                .await
                .map_err(|e| crate::reqwest_err("Resend", e))?;
            if res.status().as_u16() == 429 && tries < 4 {
                tries += 1;
                let wait = res.headers().get("retry-after").and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok()).unwrap_or(1u64);
                tokio::time::sleep(std::time::Duration::from_secs(wait.min(30))).await;
                continue;
            }
            return check(res).await;
        }
    }

    /// Lists every domain on the Resend account (`GET /domains`).
    pub async fn list_domains(&self) -> Result<Vec<Domain>> {
        let mut out = Vec::new();
        let mut cursor = String::new();
        for _ in 0..20 {
            let path = if cursor.is_empty() { "/domains?limit=100".to_owned() } else { format!("/domains?limit=100&after={cursor}") };
            let page: DomainList = self.get(&path).await?.json().await.map_err(|e| Error::Other(format!("Resend: {e}")))?;
            let last = page.data.last().map(|d| d.id.clone());
            out.extend(page.data);
            match last {
                Some(id) if page.has_more => cursor = id,
                _ => break,
            }
        }
        Ok(out)
    }

    /// Fetches a single domain including its per-record DNS verification status (`GET /domains/{id}`).
    pub async fn get_domain(&self, id: &str) -> Result<Domain> {
        self.get(&format!("/domains/{id}")).await?.json().await.map_err(|e| Error::Other(format!("Resend: {e}")))
    }

    /// Triggers DNS verification (`POST /domains/{id}/verify`), then re-fetches the domain's status and records.
    pub async fn verify_domain(&self, id: &str) -> Result<Domain> {
        let _ = self.post_empty(&format!("/domains/{id}/verify")).await?;
        self.get_domain(id).await
    }

    /// Discovers recipient addresses seen in recent received mail (`GET /emails/receiving?limit=50`).
    pub async fn receiving_addresses(&self) -> Result<Vec<String>> {
        let l: List = self.get("/emails/receiving?limit=50").await?.json().await.map_err(|e| Error::Other(format!("Resend: {e}")))?;
        let mut out = Vec::new();
        for email in &l.data {
            for raw in &email.to {
                if let Some(a) = address(raw) {
                    let lower = a.email.to_ascii_lowercase();
                    if !out.contains(&lower) {
                        out.push(lower);
                    }
                }
            }
        }
        Ok(out)
    }

    fn mailbox_id(&self, remote: &str) -> MailboxId {
        MailboxId::for_remote(&self.account, remote)
    }

    fn meta(&self, mailbox: &MailboxId, e: &Email) -> MessageMeta {
        let mid = e.message_id.as_deref().map(crate::parse::bare_id);
        MessageMeta {
            id: message_id(&self.account, &e.id),
            account: self.account.clone(),
            mailbox: mailbox.clone(),
            uid: 0,
            remote_id: Some(e.id.clone()),
            thread: ThreadId::new(mid.clone().unwrap_or_else(|| e.id.clone())),
            message_id: mid,
            in_reply_to: None,
            references: Vec::new(),
            from: e.from.as_deref().and_then(address),
            to: e.to.iter().filter_map(|s| address(s)).collect(),
            cc: e.cc.iter().filter_map(|s| address(s)).collect(),
            subject: e.subject.clone().unwrap_or_default().trim().to_owned(),
            snippet: String::new(),
            date: e.created_at.as_deref().map(ts).unwrap_or(0),
            // Received mail starts unread; sent mail is read.
            flags: Flags { seen: mailbox.as_str().ends_with(SENT), ..Flags::default() },
            size: 0,
            has_attachments: e.attachments.as_ref().is_some_and(|a| !a.is_empty()),
        }
    }

    fn list_path(&self, remote: &str) -> String {
        match remote {
            SENT => "/emails?".to_owned(),
            _ => format!(
                "/emails/receiving?to={}&",
                url::form_urlencoded::byte_serialize(self.addresses.join(",").as_bytes()).collect::<String>()
            ),
        }
    }

    /// Keeps sent mail from this account's addresses.
    fn mine(&self, remote: &str, e: &Email) -> bool {
        remote != SENT
            || e.from.as_deref().and_then(address).is_some_and(|a| self.addresses.iter().any(|x| x.eq_ignore_ascii_case(&a.email)))
    }

    /// Cheap peek (`limit=1`) for Inbox incremental checks: if the newest id matches `token`
    /// (or the inbox is empty), short-circuits without fetching a 100-item page.
    pub async fn peek_inbox(&self, mailbox: &Mailbox, token: &str) -> Result<Option<Delta>> {
        let res = self.get(&format!("{}limit=1", self.list_path(&mailbox.remote_name))).await?;
        let backpressure = parse_backpressure(res.headers());
        let l: List = res.json().await.map_err(|e| Error::Other(format!("Resend: {e}")))?;
        let unchanged = l.data.first().is_none_or(|e| e.id == token);
        if unchanged {
            Ok(Some(Delta { mode: SyncMode::Token, token: Some(token.to_owned()), backpressure, ..Delta::default() }))
        } else {
            Ok(None)
        }
    }

    /// Walks a list newest-first, starting after `after` (older than it) or from the top, and
    /// stops at `stop` (a stored id: everything below is known), after `max` messages, or at the
    /// end. Returns (messages, attachments, reached the oldest, the newest id seen, backpressure).
    async fn collect(
        &self,
        mailbox: &Mailbox,
        after: Option<&str>,
        stop: Option<&str>,
        max: usize,
    ) -> Result<(Vec<MessageMeta>, Vec<(MessageId, Vec<Attachment>)>, bool, Option<String>, Option<Backpressure>)> {
        let mut out = Vec::new();
        let mut atts = Vec::new();
        let mut cursor = after.map(|a| format!("&after={a}")).unwrap_or_default();
        let mut newest = None;
        let mut backpressure = None;
        loop {
            let res = self.get(&format!("{}limit=100{cursor}", self.list_path(&mailbox.remote_name))).await?;
            backpressure = parse_backpressure(res.headers()).or(backpressure);
            let l: List = res.json().await.map_err(|e| Error::Other(format!("Resend: {e}")))?;
            if newest.is_none() {
                newest = l.data.first().map(|e| e.id.clone());
            }
            for e in &l.data {
                if stop == Some(e.id.as_str()) {
                    return Ok((out, atts, false, newest, backpressure));
                }
                if self.mine(&mailbox.remote_name, e) {
                    let mm = self.meta(&mailbox.id, e);
                    if let Some(list) = &e.attachments {
                        let parsed = parse_resend_attachments(&mm.id, list);
                        if !parsed.is_empty() {
                            atts.push((mm.id.clone(), parsed));
                        }
                    }
                    out.push(mm);
                }
            }
            match l.data.last() {
                Some(last) if l.has_more && out.len() < max => cursor = format!("&after={}", last.id),
                _ => return Ok((out, atts, !l.has_more, newest, backpressure)),
            }
        }
    }
}

fn parse_backpressure(headers: &reqwest::header::HeaderMap) -> Option<Backpressure> {
    let remaining = headers.get("ratelimit-remaining").and_then(|v| v.to_str().ok()).and_then(|v| v.trim().parse::<u32>().ok())?;
    let limit = headers
        .get("ratelimit-limit")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse::<u32>().ok())
        .unwrap_or(DEFAULT_RATE_LIMIT);
    let reset_secs = headers.get("ratelimit-reset").and_then(|v| v.to_str().ok()).and_then(|v| v.trim().parse::<u64>().ok());
    Some(Backpressure { remaining, limit, reset_secs })
}

async fn check(res: reqwest::Response) -> Result<reqwest::Response> {
    let status = res.status();
    if status.is_success() {
        return Ok(res);
    }
    let retry_after = crate::parse_retry_after(res.headers(), 30);
    let body: Value = res.json().await.unwrap_or(Value::Null);
    let msg = body["message"].as_str().unwrap_or("").to_owned();
    Err(match status.as_u16() {
        401 | 403 => Error::Login(format!("Resend refused the API key: {msg}")),
        429 => Error::RateLimited {
            provider: "Resend".into(),
            host: "api.resend.com".into(),
            retry_after_secs: retry_after,
            detail: if msg.is_empty() { "Resend API burst limit reached".into() } else { msg },
        },
        s if s >= 500 => Error::Other(format!("Resend: HTTP {s}")),
        s => Error::Other(format!("Resend: HTTP {s}: {msg}")),
    })
}

/// The `POST /emails` body for a message.
pub fn send_body(msg: &Outgoing) -> Value {
    use base64::Engine;
    let fmt = pm_core::compose::format_address;
    let mut body = json!({
        "from": fmt(&msg.from),
        "to": msg.to.iter().map(fmt).collect::<Vec<_>>(),
        "subject": msg.subject,
        "text": msg.text,
    });
    if let Some(html) = &msg.html {
        body["html"] = json!(html);
    }
    if !msg.attachments.is_empty() {
        body["attachments"] = json!(
            msg.attachments
                .iter()
                .map(|a| {
                    json!({
                        "filename": a.filename,
                        "content": base64::engine::general_purpose::STANDARD.encode(&a.data),
                        "content_type": a.content_type,
                    })
                })
                .collect::<Vec<_>>()
        );
    }
    if !msg.cc.is_empty() {
        body["cc"] = json!(msg.cc.iter().map(fmt).collect::<Vec<_>>());
    }
    if !msg.bcc.is_empty() {
        body["bcc"] = json!(msg.bcc.iter().map(fmt).collect::<Vec<_>>());
    }
    let mut headers = serde_json::Map::new();
    if let Some(irt) = &msg.in_reply_to {
        headers.insert("In-Reply-To".into(), json!(format!("<{irt}>")));
    }
    if !msg.references.is_empty() {
        headers.insert("References".into(), json!(msg.references.iter().map(|r| format!("<{r}>")).collect::<Vec<_>>().join(" ")));
    }
    if !headers.is_empty() {
        body["headers"] = Value::Object(headers);
    }
    // Send later: Resend holds the message until then (ISO 8601).
    if let Some(at) = msg.send_at
        && let Ok(t) = time::OffsetDateTime::from_unix_timestamp(at)
        && let Ok(iso) = t.format(&time::format_description::well_known::Rfc3339)
    {
        body["scheduled_at"] = json!(iso);
    }
    body
}

/// Parses Resend's JSON `attachments` array into Penmail [`Attachment`] records.
pub fn parse_resend_attachments(msg_id: &MessageId, list: &[Value]) -> Vec<Attachment> {
    list.iter()
        .enumerate()
        .map(|(idx, v)| {
            let id = v["id"].as_str().map(str::to_owned).unwrap_or_else(|| format!("resend-{idx}"));
            let filename = v["filename"].as_str().unwrap_or("attachment").to_owned();
            let content_type = v["content_type"].as_str().unwrap_or("application/octet-stream").to_ascii_lowercase();
            let size = v["size"].as_u64().unwrap_or(0);
            let content_id = v["content_id"].as_str().map(crate::parse::bare_id).filter(|s| !s.is_empty());
            let inline = v["content_disposition"].as_str().is_some_and(|d| d.eq_ignore_ascii_case("inline"));
            Attachment { id: id.clone(), message: msg_id.clone(), filename, content_type, size, content_id, inline, part_id: Some(id) }
        })
        .collect()
}

/// A minimal RFC 5322 source from a received email's JSON, when the raw download isn't there.
fn rebuild(e: &Value) -> Vec<u8> {
    let h = |k: &str| e[k].as_str().unwrap_or("").replace(['\r', '\n'], " ");
    let list = |k: &str| e[k].as_array().map(|a| a.iter().filter_map(|v| v.as_str()).collect::<Vec<_>>().join(", ")).unwrap_or_default();
    let mut out = format!(
        "From: {}\r\nTo: {}\r\nSubject: {}\r\nMessage-ID: {}\r\nMIME-Version: 1.0\r\n",
        h("from"),
        list("to"),
        h("subject"),
        h("message_id")
    );
    if let Some(auth) = e.get("authentication").and_then(Value::as_object) {
        let mut parts = Vec::new();
        for key in ["spf", "dkim", "dmarc"] {
            if let Some(val) = auth.get(key).and_then(Value::as_str) {
                parts.push(format!("{key}={val}"));
            }
        }
        if !parts.is_empty() {
            out.push_str(&format!("Authentication-Results: resend; {}\r\n", parts.join("; ")));
        }
    }
    match (e["html"].as_str(), e["text"].as_str()) {
        (_, Some(t)) if !t.is_empty() => out.push_str(&format!("Content-Type: text/plain; charset=utf-8\r\n\r\n{t}")),
        (Some(html), _) => out.push_str(&format!("Content-Type: text/html; charset=utf-8\r\n\r\n{html}")),
        _ => out.push_str("Content-Type: text/plain; charset=utf-8\r\n\r\n"),
    }
    out.into_bytes()
}

#[async_trait]
impl Provider for ResendProvider {
    async fn verify(&self) -> Result<()> {
        self.get(&format!("{}limit=1", self.list_path(INBOX))).await.map(|_| ())
    }

    async fn list_mailboxes(&self) -> Result<Vec<Mailbox>> {
        Ok([(INBOX, "Inbox", MailboxRole::Inbox), (SENT, "Sent", MailboxRole::Sent)]
            .into_iter()
            .map(|(remote, name, role)| Mailbox {
                id: self.mailbox_id(remote),
                account: self.account.clone(),
                remote_name: remote.into(),
                name: name.into(),
                role,
                uid_validity: None,
                unread: 0,
                total: 0,
            })
            .collect())
    }

    async fn fetch_recent(&self, mailbox: &Mailbox, limit: u32) -> Result<FetchBatch> {
        let (messages, attachments, _, _, _) = self.collect(mailbox, None, None, limit as usize).await?;
        Ok(FetchBatch { messages, attachments, ..FetchBatch::default() })
    }

    async fn sync_deltas(&self, reqs: &[DeltaRequest], window: u32) -> Result<Vec<Delta>> {
        let mut out = Vec::new();
        for r in reqs {
            // Incremental Inbox checks peek with limit=1 first so empty passes stay tiny.
            if r.mailbox.remote_name == INBOX
                && let Some(tok) = r.token.as_deref()
                && let Some(empty) = self.peek_inbox(&r.mailbox, tok).await?
            {
                out.push(empty);
                continue;
            }
            // New mail is everything above the newest id seen last time.
            let mode = if r.token.is_some() { SyncMode::Token } else { SyncMode::Full };
            let max = if r.token.is_some() { usize::MAX } else { window as usize };
            let (messages, attachments, reached_end, newest, backpressure) =
                self.collect(&r.mailbox, None, r.token.as_deref(), max).await?;
            let mut d = Delta { mode, token: newest.or_else(|| r.token.clone()), backpressure, ..Delta::default() };
            if mode == SyncMode::Full {
                d.backfill_done = Some(reached_end);
            }
            d.messages = messages;
            d.attachments = attachments;
            out.push(d);
        }
        Ok(out)
    }

    async fn backfill(&self, req: &DeltaRequest, batch: u32) -> Result<Delta> {
        let Some(oldest) = req.oldest_remote_id.clone() else {
            return Ok(Delta { backfill_done: Some(true), ..Delta::default() });
        };
        let (messages, attachments, reached_end, _, backpressure) = self.collect(&req.mailbox, Some(&oldest), None, batch as usize).await?;
        Ok(Delta { messages, attachments, backfill_done: Some(reached_end), backpressure, ..Delta::default() })
    }

    async fn fetch_raw(&self, msg: &MessageMeta) -> Result<Vec<u8>> {
        let id = msg.remote_id.as_deref().ok_or_else(|| Error::Other("Resend: message has no id".into()))?;
        let sent = msg.mailbox.as_str().ends_with(SENT);
        let path = if sent { format!("/emails/{id}") } else { format!("/emails/receiving/{id}") };
        let e: Value = self.get(&path).await?.json().await.map_err(|e| Error::Other(format!("Resend: {e}")))?;
        if let Some(u) = e["raw"]["download_url"].as_str() {
            // A signed URL: no API key on it.
            if let Ok(res) = self.http.get(u).send().await
                && res.status().is_success()
                && let Ok(b) = res.bytes().await
            {
                return Ok(b.to_vec());
            }
        }
        Ok(rebuild(&e))
    }

    async fn fetch_raw_capped(&self, msg: &MessageMeta, max_bytes: usize) -> Result<crate::CappedBody> {
        if msg.size > 0 && msg.size as usize > max_bytes {
            return Ok(crate::CappedBody::TooLarge(u64::from(msg.size)));
        }
        let id = msg.remote_id.as_deref().ok_or_else(|| Error::Other("Resend: message has no id".into()))?;
        let sent = msg.mailbox.as_str().ends_with(SENT);
        let path = if sent { format!("/emails/{id}") } else { format!("/emails/receiving/{id}") };
        let e: Value = self.get(&path).await?.json().await.map_err(|e| Error::Other(format!("Resend: {e}")))?;
        if let Some(u) = e["raw"]["download_url"].as_str()
            && let Ok(res) = self.http.get(u).send().await
            && res.status().is_success()
            && let Ok(capped) = crate::read_response_capped("Resend body", res, max_bytes).await
        {
            return Ok(capped);
        }
        let raw = rebuild(&e);
        if raw.len() > max_bytes { Ok(crate::CappedBody::TooLarge(raw.len() as u64)) } else { Ok(crate::CappedBody::Fits(raw)) }
    }

    async fn fetch_attachments(&self, msg: &MessageMeta) -> Result<Vec<Attachment>> {
        let id = msg.remote_id.as_deref().ok_or_else(|| Error::Other("Resend: message has no id".into()))?;
        let path = format!("/emails/receiving/{id}/attachments");
        let v: Value = self.get(&path).await?.json().await.map_err(|e| Error::Other(format!("Resend: {e}")))?;
        let list = v["data"].as_array().cloned().unwrap_or_default();
        Ok(parse_resend_attachments(&msg.id, &list))
    }

    async fn fetch_attachment(&self, msg: &MessageMeta, att: &Attachment) -> Result<Vec<u8>> {
        let id = msg.remote_id.as_deref().ok_or_else(|| Error::Other("Resend: message has no id".into()))?;
        let att_id = att.part_id.as_deref().unwrap_or(&att.id);
        let path = format!("/emails/receiving/{id}/attachments/{att_id}");
        if let Ok(res) = self.get(&path).await
            && let Ok(v) = res.json::<Value>().await
            && let Some(u) = v["download_url"].as_str()
            && let Ok(dl) = self.http.get(u).send().await
            && dl.status().is_success()
            && let Ok(bytes) = dl.bytes().await
        {
            return Ok(bytes.to_vec());
        }
        let raw = self.fetch_raw(msg).await?;
        let parts = crate::parse::attachments(&msg.id, &raw);
        parts
            .into_iter()
            .find(|(a, _)| a.filename == att.filename || a.id == att.id)
            .map(|(_, b)| b)
            .ok_or_else(|| Error::Other(format!("Resend: attachment {} not found", att.filename)))
    }

    async fn send(&self, msg: &Outgoing) -> Result<String> {
        let res = self
            .http
            .post(format!("{}/emails", self.base))
            .bearer_auth(self.key.as_str())
            .header("Idempotency-Key", pm_crypto::random_token(16)?)
            .json(&send_body(msg))
            .send()
            .await
            .map_err(|e| crate::reqwest_err("Resend send", e))?;
        let v: Value = check(res).await?.json().await.map_err(|e| Error::Smtp(e.to_string()))?;
        Ok(v["id"].as_str().unwrap_or_default().to_owned())
    }

    fn schedules(&self) -> bool {
        true
    }

    async fn apply(&self, ops: &[pm_store::Op]) -> Vec<Result<Applied>> {
        // Resend keeps no read, star or folder state: the local change is all there is.
        ops.iter().map(|_| Ok(Applied::Done(None))).collect()
    }
}

#[cfg(test)]
mod tests;
