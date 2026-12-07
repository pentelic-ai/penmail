//! Penmail's mail providers, behind one trait.
//!
//! - [`imap::ImapProvider`]: any IMAP/SMTP server with an app password (iCloud, Fastmail,
//!   Proton Bridge, Yahoo, Zoho, self-hosted). Lists folders, fetches recent headers into the
//!   store, IDLEs on the inbox, sends with SMTP.
//! - [`graph::GraphProvider`]: Microsoft 365 and Outlook.com through Microsoft Graph, signed in with
//!   a public-client PKCE flow.
//! - [`resend::ResendProvider`]: Resend Inboxes, through Resend's receiving and sending API with
//!   the person's own API key.
//!
//! Every provider talks to the mail service directly from this Mac. Nothing here sends mail
//! data, addresses or credentials anywhere else.
//!
//! Credentials are read from the Keychain ([`pm_crypto::keychain`]) by the account's
//! [`pm_core::Account::credential_service`]; they are never stored in the database.

pub mod discover;
pub mod disk;
pub mod dsn;
#[doc(hidden)]
pub mod fake_imap;
pub mod gmail;
pub mod graph;
pub use graph::doorbell;
pub mod imap;
pub mod mime;
pub mod oauth_loopback;
pub mod parse;
pub mod resend;
pub mod tls;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

/// Whether this build can connect `kind` (Gmail requires the build-time Google OAuth client).
pub const fn provider_available(kind: pm_core::ProviderKind) -> bool {
    kind.available(gmail::oauth::built_in())
}

use async_trait::async_trait;
use pm_core::{Account, AccountId, Mailbox, MessageMeta};

/// Errors from a provider.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("couldn't connect to {host}: {source}")]
    Connect { host: String, source: std::io::Error },
    #[error("TLS with {host} failed: {detail}")]
    Tls { host: String, detail: String },
    #[error("certificate changed on {host}:{port} ({presented_sha256})")]
    TlsCertChanged { host: String, port: u16, presented_sha256: String, pinned_sha256: Option<String>, self_signed: bool, detail: String },
    #[error("the server refused the password for {0}")]
    Login(String),
    #[error("SMTP auth failed on {host}:{port}: {response}")]
    SmtpAuth { host: String, port: u16, code: Option<u16>, response: String },
    #[error("{provider} paused requests for {retry_after_secs}s (HTTP 429)")]
    RateLimited { provider: String, host: String, retry_after_secs: u64, detail: String },
    #[error("local disk is {percent_used}% full ({available_bytes} bytes free)")]
    DiskFull { available_bytes: u64, total_bytes: u64, percent_used: u8 },
    #[error("no password saved for this mailbox")]
    NoCredentials,
    #[error("no access to {mailbox} ({code})")]
    NoAccess { mailbox: String, code: String },
    #[error("no mailbox found for {mailbox}")]
    NoMailbox { mailbox: String },
    #[error("you can't send as {mailbox}")]
    SendDenied { mailbox: String },
    #[error("Microsoft needs permission for shared mailboxes")]
    ConsentNeeded { admin: bool },
    #[error("IMAP access not granted: {0}")]
    ImapNotGranted(String),
    #[error("IMAP: {0}")]
    Imap(String),
    #[error("sending failed: {0}")]
    Smtp(String),
    #[error("timed out talking to {0}")]
    Timeout(String),
    #[error("{0} isn't available yet")]
    Unsupported(&'static str),
    #[error("this account has no server settings")]
    NoSettings,
    #[error("{0}")]
    Invalid(String),
    #[error(transparent)]
    Store(#[from] pm_store::Error),
    #[error(transparent)]
    Keychain(#[from] pm_crypto::Error),
    #[error("{0}")]
    Other(String),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

impl From<Error> for pm_core::Error {
    fn from(e: Error) -> Self {
        match e {
            Error::Login(s) => pm_core::Error::Auth(s),
            Error::SmtpAuth { response, .. } => pm_core::Error::Auth(response),
            Error::NoCredentials => pm_core::Error::Auth(e.to_string()),
            Error::Unsupported(s) => pm_core::Error::Unsupported(s),
            Error::Connect { .. } | Error::Tls { .. } | Error::TlsCertChanged { .. } | Error::Timeout(_) | Error::RateLimited { .. } => {
                pm_core::Error::Network(e.to_string())
            }
            Error::DiskFull { .. } => pm_core::Error::Storage(e.to_string()),
            other => pm_core::Error::Other(other.to_string()),
        }
    }
}

/// Maximum total outgoing attachment payload size (25 MB).
pub const MAX_ATTACHMENT_BYTES: u64 = 25 * 1024 * 1024;

/// A message to send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outgoing {
    pub from: pm_core::Address,
    pub to: Vec<pm_core::Address>,
    pub cc: Vec<pm_core::Address>,
    pub bcc: Vec<pm_core::Address>,
    pub subject: String,
    pub text: String,
    /// Optional HTML alternative (compiled from Markdown when `Draft::markdown` is true).
    pub html: Option<String>,
    /// File attachments to include as MIME parts / provider attachments.
    pub attachments: Vec<pm_core::OutgoingAttachment>,
    /// The Message-ID being replied to, without angle brackets.
    pub in_reply_to: Option<String>,
    pub references: Vec<String>,
    /// Send later: hand the message to the provider now with this delivery time (unix seconds),
    /// where the provider can hold it (`Provider::schedules`). `None` sends at once.
    pub send_at: Option<i64>,
    /// Optional provider conversation id (for Gmail, `gthr:<threadId>` or raw `<threadId>`),
    /// avoiding an extra `messages.list` lookup on replies when already known locally.
    pub provider_thread: Option<String>,
    /// Optional pre-generated RFC 5322 Message-ID (without angle brackets) so retried sends can
    /// deduplicate against `Sent` before uploading again.
    pub message_id: Option<String>,
}

impl Outgoing {
    /// Turns a draft into a message to send: parses its recipient lists, which must name at
    /// least one recipient, compiles Markdown to HTML when enabled, and reads queued attachments.
    pub fn from_draft(d: &pm_core::Draft) -> Result<Self> {
        use pm_core::compose::{format_bytes, markdown_to_html, parse_addresses};
        let parse = |field: &str, s: &str| parse_addresses(s).map_err(|bad| Error::Invalid(format!("{field}: “{bad}” isn't an address")));
        let mut total_att: u64 = 0;
        let mut attachments = Vec::with_capacity(d.attachments.len());
        for att in &d.attachments {
            total_att = total_att.saturating_add(att.size);
            if total_att > MAX_ATTACHMENT_BYTES {
                return Err(Error::Invalid(format!(
                    "attachments total {} (max {})",
                    format_bytes(total_att),
                    format_bytes(MAX_ATTACHMENT_BYTES)
                )));
            }
            if !att.path.is_empty() {
                let data =
                    std::fs::read(&att.path).map_err(|e| Error::Invalid(format!("couldn't read attachment {}: {e}", att.filename)))?;
                if (data.len() as u64) > MAX_ATTACHMENT_BYTES {
                    return Err(Error::Invalid(format!("{} exceeds the 25 MB attachment limit", att.filename)));
                }
                attachments.push(pm_core::OutgoingAttachment {
                    filename: att.filename.clone(),
                    content_type: att.content_type.clone(),
                    data,
                });
            }
        }
        let html = d.markdown.then(|| markdown_to_html(&d.body));
        let out = Self {
            from: d.from.clone(),
            to: parse("To", &d.to)?,
            cc: parse("Cc", &d.cc)?,
            bcc: parse("Bcc", &d.bcc)?,
            subject: d.subject.trim().to_owned(),
            text: d.body.clone(),
            html,
            attachments,
            in_reply_to: d.in_reply_to.clone(),
            references: d.references.clone(),
            send_at: None,
            provider_thread: None,
            message_id: None,
        };
        if out.to.is_empty() && out.cc.is_empty() && out.bcc.is_empty() {
            return Err(Error::Invalid("add at least one recipient".into()));
        }
        Ok(out)
    }

    /// Builds an [`Outgoing`] payload for mirroring a work-in-progress draft to a provider (such
    /// as Gmail `drafts.create` / `drafts.update`). Unlike [`Self::from_draft`], recipients may
    /// still be empty or partially typed (valid addresses are kept, incomplete tokens are
    /// skipped) and unreadable attachment paths are omitted instead of failing the mirror.
    pub fn from_draft_for_mirror(d: &pm_core::Draft) -> Result<Self> {
        use pm_core::compose::{markdown_to_html, parse_addresses};
        let lenient_parse = |s: &str| -> Vec<pm_core::Address> {
            if let Ok(all) = parse_addresses(s) {
                return all;
            }
            s.split([',', ';']).filter_map(|part| parse_addresses(part).ok()).flatten().collect()
        };
        let mut total_att: u64 = 0;
        let mut attachments = Vec::with_capacity(d.attachments.len());
        for att in &d.attachments {
            if att.path.is_empty() {
                continue;
            }
            let next_total = total_att.saturating_add(att.size);
            if next_total > MAX_ATTACHMENT_BYTES {
                break;
            }
            if let Ok(data) = std::fs::read(&att.path)
                && (data.len() as u64) <= MAX_ATTACHMENT_BYTES
                && total_att.saturating_add(data.len() as u64) <= MAX_ATTACHMENT_BYTES
            {
                total_att = total_att.saturating_add(data.len() as u64);
                attachments.push(pm_core::OutgoingAttachment {
                    filename: att.filename.clone(),
                    content_type: att.content_type.clone(),
                    data,
                });
            }
        }
        let html = d.markdown.then(|| markdown_to_html(&d.body));
        Ok(Self {
            from: d.from.clone(),
            to: lenient_parse(&d.to),
            cc: lenient_parse(&d.cc),
            bcc: lenient_parse(&d.bcc),
            subject: d.subject.trim().to_owned(),
            text: d.body.clone(),
            html,
            attachments,
            in_reply_to: d.in_reply_to.clone(),
            references: d.references.clone(),
            send_at: None,
            provider_thread: None,
            message_id: None,
        })
    }
}

/// One mailbox to bring up to date, with what the store knows about it.
#[derive(Debug, Clone)]
pub struct DeltaRequest {
    pub mailbox: Mailbox,
    pub state: pm_store::SyncState,
    /// The lowest stored UID: the bottom of the window a UID-based delta checks.
    pub lowest_uid: Option<u32>,
    /// A provider's delta token (Graph).
    pub token: Option<String>,
    /// Unix seconds of the oldest stored message (where date-based backfill continues).
    pub oldest_date: Option<i64>,
    /// The provider id of the oldest stored message (where cursor-based backfill continues).
    pub oldest_remote_id: Option<String>,
}

/// Provider rate-limit hint parsed from HTTP response headers (e.g. Resend `ratelimit-*`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Backpressure {
    pub remaining: u32,
    pub limit: u32,
    pub reset_secs: Option<u64>,
}

impl Backpressure {
    /// True when fewer than 20 % of the rate-limit window remains.
    pub const fn should_slow_down(self) -> bool {
        self.limit > 0 && (self.remaining as u64) * 5 < (self.limit as u64)
    }
}

/// What changed in a mailbox since the last sync.
#[derive(Debug, Clone, Default)]
pub struct Delta {
    pub uid_validity: Option<u32>,
    pub uid_next: Option<u32>,
    pub highest_modseq: Option<u64>,
    /// EXISTS, for coverage.
    pub server_total: Option<u32>,
    /// New (or refetched) messages.
    pub messages: Vec<MessageMeta>,
    pub bodies: Vec<(pm_core::MessageId, Vec<u8>, String)>,
    /// Attachment metadata discovered during sync (IMAP BODYSTRUCTURE, Resend payloads, etc.).
    pub attachments: Vec<(pm_core::MessageId, Vec<pm_core::Attachment>)>,
    /// Authentication-Results headers discovered during sync.
    pub auth_results: Vec<(pm_core::MessageId, String)>,
    /// Flag changes on stored messages, by UID.
    pub flags: Vec<(u32, pm_core::Flags)>,
    /// UIDs the server expunged.
    pub vanished: Vec<u32>,
    /// Messages removed, by id (providers without UIDs).
    pub removed_ids: Vec<pm_core::MessageId>,
    /// When set, every UID the server has at or above the lowest one listed; stored UIDs in that
    /// range that aren't listed were expunged.
    pub present: Option<Vec<u32>>,
    pub backfill_done: Option<bool>,
    /// A new delta token (Graph / Resend).
    pub token: Option<String>,
    /// Optional rate-limit backpressure hint reported by the provider.
    pub backpressure: Option<Backpressure>,
    /// How this delta was computed, for logs and tests.
    pub mode: SyncMode,
}

/// How a mailbox was synced.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SyncMode {
    /// The newest window, from scratch (first sync, or UIDVALIDITY changed).
    #[default]
    Full,
    /// QRESYNC: flags since the last MODSEQ and VANISHED expunges.
    Qresync,
    /// CONDSTORE: flags since the last MODSEQ; expunges by UID search.
    Condstore,
    /// No extensions: new UIDs, plus a flags-and-UIDs check of the stored window.
    Uid,
    /// A provider's own delta token.
    Token,
}

impl Delta {
    pub fn from_batch(b: FetchBatch) -> Self {
        Self {
            uid_validity: b.uid_validity,
            uid_next: b.uid_next,
            present: Some(b.present_uids),
            messages: b.messages,
            bodies: b.bodies,
            attachments: b.attachments,
            auth_results: b.auth_results,
            ..Self::default()
        }
    }

    /// True when this delta carries no message, flag, removal, or coverage changes.
    /// A refreshed sync `token` (e.g. a Graph `@odata.deltaLink`) alone does not make a delta
    /// non-empty, allowing callers to persist tokens lazily without reloading the UI.
    pub fn is_empty(&self) -> bool {
        self.messages.is_empty()
            && self.bodies.is_empty()
            && self.attachments.is_empty()
            && self.auth_results.is_empty()
            && self.flags.is_empty()
            && self.vanished.is_empty()
            && self.removed_ids.is_empty()
            && self.present.is_none()
            && self.backfill_done.is_none()
            && self.server_total.is_none()
    }
}

/// Writes a delta to the store. Returns (new, removed).
pub fn store_delta(store: &mut pm_store::Store, mailbox: &Mailbox, mut d: Delta) -> Result<(usize, usize)> {
    let before = store.sync_state(&mailbox.id)?;
    if d.uid_validity.is_some() || d.uid_next.is_some() {
        store.set_sync_state(
            &mailbox.id,
            pm_store::SyncState {
                uid_validity: d.uid_validity.or(before.uid_validity),
                uid_next: d.uid_next.or(before.uid_next),
                highest_modseq: d.highest_modseq,
            },
        )?;
    }
    let new = d.messages.iter().filter(|m| m.uid == 0 || before.uid_next.is_none_or(|n| m.uid >= n)).count();
    store.upsert_messages(&mut d.messages)?;
    for (id, raw, text) in &d.bodies {
        store.put_body(id, raw, text)?;
        let metas = parse::attachment_metas(id, raw);
        if !metas.is_empty() {
            let _ = store.put_attachments(id, &metas);
        }
    }
    for (id, atts) in &d.attachments {
        store.put_attachments(id, atts)?;
    }
    for (id, hdr) in &d.auth_results {
        store.set_auth_results(id, Some(hdr))?;
    }
    store.update_flags(&mailbox.id, &d.flags)?;
    let mut removed = store.remove_uids(&mailbox.id, &d.vanished)?;
    for id in &d.removed_ids {
        removed += store.delete_message(id)?;
    }
    if let Some(present) = &d.present {
        removed += if present.is_empty() && d.messages.is_empty() {
            store.retain_uids(&mailbox.id, &[])?
        } else {
            let min = present.iter().copied().min().unwrap_or(0);
            let keep: Vec<u32> = store_uids_below(store, &mailbox.id, min)?.into_iter().chain(present.iter().copied()).collect();
            store.retain_uids(&mailbox.id, &keep)?
        };
    }
    if let Some(t) = d.server_total {
        store.set_server_total(&mailbox.id, t)?;
    }
    if let Some(done) = d.backfill_done {
        store.set_backfill_done(&mailbox.id, done)?;
    }
    if d.token.is_some() {
        store.set_sync_token(&mailbox.id, d.token.as_deref())?;
    }
    store.recount(&mailbox.id)?;
    Ok((new, removed))
}

/// The request for a mailbox, from the store.
pub fn delta_request(store: &pm_store::Store, mailbox: &Mailbox) -> Result<DeltaRequest> {
    Ok(DeltaRequest {
        mailbox: mailbox.clone(),
        state: store.sync_state(&mailbox.id)?,
        lowest_uid: store.lowest_uid(&mailbox.id)?,
        token: store.sync_token(&mailbox.id)?,
        oldest_date: store.oldest_date(&mailbox.id)?,
        oldest_remote_id: store.oldest_remote_id(&mailbox.id)?,
    })
}

/// What a sync pass did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncReport {
    pub mailboxes: usize,
    pub new_messages: usize,
    pub removed_messages: usize,
}

/// What IDLE (or a push channel) saw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// Something changed in the watched mailbox: sync it again.
    MailboxChanged,
    /// A push doorbell (e.g. Exchange Online IMAP IDLE) rang; run the provider's inbox delta.
    Ring,
    /// No news before the keep-alive timeout; re-enter IDLE.
    Timeout,
    /// Stopped from outside.
    Stopped,
}

/// Outcome of a size-capped raw body fetch used by background prefetch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CappedBody {
    /// Body fit within the per-message limit.
    Fits(Vec<u8>),
    /// Body exceeded the per-message limit; carries the observed size (in bytes).
    TooLarge(u64),
}

/// Result of prefetching a batch of raw bodies under per-message and total byte caps.
#[derive(Debug, Clone, Default)]
pub struct PrefetchBatch {
    pub fetched: Vec<(pm_core::MessageId, Vec<u8>)>,
    /// Messages whose raw size exceeded the per-message cap, with observed size in bytes.
    pub oversized: Vec<(pm_core::MessageId, u32)>,
    /// True when the batch stopped early due to auth, consent, access, rate-limit, or network error.
    pub stopped_early: bool,
}

/// Streams an HTTP response body up to `max_bytes`, stopping early if `Content-Length` or
/// received chunks exceed `max_bytes`.
pub(crate) async fn read_response_capped(context: &str, mut res: reqwest::Response, max_bytes: usize) -> Result<CappedBody> {
    if let Some(len) = res.content_length()
        && len > max_bytes as u64
    {
        return Ok(CappedBody::TooLarge(len));
    }
    let mut buf = Vec::with_capacity(res.content_length().map(|n| (n as usize).min(max_bytes)).unwrap_or(0));
    while let Some(chunk) = res.chunk().await.map_err(|e| reqwest_err(context, e))? {
        let next_len = buf.len().saturating_add(chunk.len());
        if next_len > max_bytes {
            return Ok(CappedBody::TooLarge(next_len as u64));
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(CappedBody::Fits(buf))
}

/// One mail service. A provider is bound to one account and its secret.
#[async_trait]
pub trait Provider: Send + Sync {
    /// Checks that the settings and secret work (connect + log in), without storing anything.
    async fn verify(&self) -> Result<()>;

    /// The account's folders.
    async fn list_mailboxes(&self) -> Result<Vec<Mailbox>>;

    /// Headers of the newest `limit` messages in `mailbox`.
    async fn fetch_recent(&self, mailbox: &Mailbox, limit: u32) -> Result<FetchBatch>;

    /// The raw RFC 5322 source of one message.
    async fn fetch_raw(&self, msg: &MessageMeta) -> Result<Vec<u8>>;

    /// Fetches one message's raw RFC 5322 source only when it fits within `max_bytes`.
    async fn fetch_raw_capped(&self, msg: &MessageMeta, max_bytes: usize) -> Result<CappedBody> {
        if msg.size > 0 && msg.size as usize > max_bytes {
            return Ok(CappedBody::TooLarge(u64::from(msg.size)));
        }
        let raw = self.fetch_raw(msg).await?;
        if raw.len() > max_bytes {
            return Ok(CappedBody::TooLarge(raw.len() as u64));
        }
        Ok(CappedBody::Fits(raw))
    }

    /// Prefetches raw RFC 5322 bodies for `msgs` within `max_bytes` per message and
    /// `max_total_bytes` across the batch. Stops early on rate-limit, auth, or network errors.
    async fn fetch_raw_batch(&self, msgs: &[MessageMeta], max_bytes: usize, max_total_bytes: u64) -> PrefetchBatch {
        let mut batch = PrefetchBatch::default();
        let mut total = 0u64;
        for msg in msgs {
            if total >= max_total_bytes {
                break;
            }
            if msg.size > 0 && msg.size as usize > max_bytes {
                batch.oversized.push((msg.id.clone(), msg.size));
                continue;
            }
            if msg.size > 0 && total.saturating_add(u64::from(msg.size)) > max_total_bytes {
                continue;
            }
            match self.fetch_raw_capped(msg, max_bytes).await {
                Ok(CappedBody::Fits(raw)) => {
                    let len = raw.len() as u64;
                    if total.saturating_add(len) <= max_total_bytes {
                        total = total.saturating_add(len);
                        batch.fetched.push((msg.id.clone(), raw));
                    }
                }
                Ok(CappedBody::TooLarge(len)) => {
                    let recorded = len.min(u64::from(u32::MAX)) as u32;
                    batch.oversized.push((msg.id.clone(), recorded.max(max_bytes.saturating_add(1) as u32)));
                }
                Err(e) => {
                    if matches!(
                        e.classify(),
                        ErrorKind::Auth { .. }
                            | ErrorKind::Consent { .. }
                            | ErrorKind::NoAccess { .. }
                            | ErrorKind::RateLimited { .. }
                            | ErrorKind::Network
                            | ErrorKind::TlsCertChanged { .. }
                    ) {
                        batch.stopped_early = true;
                        break;
                    }
                }
            }
        }
        batch
    }

    /// Lists attachment metadata for `msg` from the provider when not already parsed from headers
    /// or `BODYSTRUCTURE` (e.g. Microsoft Graph `/attachments`).
    async fn fetch_attachments(&self, msg: &MessageMeta) -> Result<Vec<pm_core::Attachment>> {
        let raw = self.fetch_raw(msg).await?;
        Ok(parse::attachments(&msg.id, &raw).into_iter().map(|(a, _)| a).collect())
    }

    /// Downloads one attachment's raw decoded bytes. Default extracts from `fetch_raw`.
    async fn fetch_attachment(&self, msg: &MessageMeta, att: &pm_core::Attachment) -> Result<Vec<u8>> {
        let raw = self.fetch_raw(msg).await?;
        let parts = parse::attachments(&msg.id, &raw);
        parts
            .into_iter()
            .find(|(a, _)| {
                a.id == att.id
                    || (att.content_id.is_some() && a.content_id == att.content_id)
                    || (!att.filename.is_empty() && a.filename == att.filename)
            })
            .map(|(_, b)| b)
            .ok_or_else(|| Error::Other(format!("attachment {} not found", att.filename)))
    }

    /// Sends a message, returning its Message-ID.
    async fn send(&self, msg: &Outgoing) -> Result<String>;

    /// Whether the provider can hold a message until `Outgoing::send_at` (Microsoft Graph's
    /// deferred delivery, Resend's `scheduled_at`). IMAP/SMTP can't: Penmail keeps it in its own
    /// outbox and sends it when the time comes, which needs Penmail running.
    fn schedules(&self) -> bool {
        false
    }

    /// Brings several mailboxes up to date in one connection, each from its stored state. The
    /// default fetches the newest `window` headers of each (a full window, no deltas).
    async fn sync_deltas(&self, reqs: &[DeltaRequest], window: u32) -> Result<Vec<Delta>> {
        let mut out = Vec::new();
        for r in reqs {
            out.push(Delta::from_batch(self.fetch_recent(&r.mailbox, window).await?));
        }
        Ok(out)
    }

    /// Brings a single mailbox (typically Inbox) up to date. Default delegates to `sync_deltas`.
    async fn sync_inbox(&self, req: &DeltaRequest, window: u32) -> Result<Delta> {
        let mut deltas = self.sync_deltas(std::slice::from_ref(req), window).await?;
        deltas.pop().ok_or_else(|| Error::Other("provider returned no delta".into()))
    }

    /// Up to `batch` headers older than what's stored (below `req.lowest_uid`, or continuing a
    /// provider's paging token). `backfill_done` says there's nothing older.
    async fn backfill(&self, _req: &DeltaRequest, _batch: u32) -> Result<Delta> {
        Ok(Delta { backfill_done: Some(true), ..Delta::default() })
    }

    /// Replays mail actions from the op log on the server, in order, one result per op. A move's
    /// result is the folder it landed in. Every op must be safe to repeat: a crash between the
    /// server's OK and the log's update replays it.
    async fn apply(&self, ops: &[pm_store::Op]) -> Vec<Result<Applied>>;

    /// Copies a raw RFC 5322 message into `mailbox` (cross-account drag-and-drop: copy into the
    /// target account before archiving the source).
    async fn append_raw(&self, _mailbox: &str, _raw: &[u8], _seen: bool) -> Result<()> {
        Err(Error::Unsupported("Copying messages into this account"))
    }

    /// Creates a new folder or label on the provider (Gmail `labels.create`).
    async fn create_mailbox(&self, _name: &str) -> Result<Mailbox> {
        Err(Error::Unsupported("Creating folders in this account"))
    }
}

/// What applying one op did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Applied {
    /// Done; for moves, the remote folder it landed in.
    Done(Option<String>),
    /// The message wasn't where the op expected (moved or deleted elsewhere). The server wins:
    /// the next sync shows where it is.
    Gone,
}

/// High-level error classification used by the worker and UI recovery cards (`states-04`, `states-05`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorKind {
    /// Host unreachable, connection refused, or DNS failure for one provider/server.
    Network,
    /// A single request timed out (e.g. slow IMAP command, huge attachment, or HTTP timeout).
    /// Treated as transient for that operation/account, never as global network loss.
    Timeout(String),
    /// OAuth token expired/revoked, IMAP login refused, Resend 401/403, or SMTP 535 auth failure.
    Auth { code: Option<String>, detail: String },
    /// Provider HTTP 429 throttle with a Retry-After duration.
    RateLimited { provider: String, host: String, retry_after_secs: u64, detail: String },
    /// Self-signed or rotated TLS certificate on an IMAP/SMTP host.
    TlsCertChanged { host: String, port: u16, presented_sha256: String, pinned_sha256: Option<String>, self_signed: bool, detail: String },
    /// Local storage nearly full.
    DiskSpace { available_bytes: u64, total_bytes: u64, percent_used: u8 },
    /// Non-auth SMTP/send failure with optional parsed status code and raw response.
    SendFailed { code: Option<String>, response: String },
    /// No Full Access / folder permission on a shared mailbox (never treated as parent auth loss).
    NoAccess { mailbox: String, code: String },
    /// Shared mailbox address does not exist or is not Exchange Online enabled.
    NotFound { mailbox: String },
    /// Sending as a shared mailbox was refused (`ErrorSendAsDenied`).
    SendDenied { mailbox: String },
    /// Delegated consent for shared mailboxes is missing or revoked (`AADSTS65001` / `AADSTS90094`).
    Consent { admin: bool },
    /// Unclassified error.
    Other(String),
}

/// Converts a `reqwest::Error` into `Error::Timeout` when the request timed out, otherwise a
/// network-prefixed error. Strips the URL so queries, addresses, and tokens never leak.
pub(crate) fn reqwest_err(service: &str, e: reqwest::Error) -> Error {
    let e = e.without_url();
    if e.is_timeout() { Error::Timeout(format!("{service}: {e}")) } else { Error::Other(format!("network: {e}")) }
}

/// Returns true when a lowercase error message looks like a request timeout.
fn looks_like_timeout(lc: &str) -> bool {
    lc.contains("timed out") || lc.contains("timeout")
}

/// Returns true when a lowercase error message looks like a transport/DNS reachability failure.
fn looks_like_network(lc: &str) -> bool {
    lc.contains("connection refused")
        || lc.contains("connection reset")
        || lc.contains("broken pipe")
        || lc.contains("dns error")
        || lc.contains("failed to lookup")
        || lc.contains("network is unreachable")
        || lc.contains("no route to host")
        || lc.contains("error sending request")
}

/// Parses an HTTP `Retry-After` header value (integer seconds) with a fallback default.
pub(crate) fn parse_retry_after(headers: &reqwest::header::HeaderMap, default_secs: u64) -> u64 {
    headers
        .get("retry-after")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|&s| s > 0)
        .unwrap_or(default_secs)
}

impl Error {
    /// Classifies this provider error into an actionable recovery category.
    pub fn classify(&self) -> ErrorKind {
        match self {
            Error::Connect { .. } => ErrorKind::Network,
            Error::Timeout(what) => ErrorKind::Timeout(what.clone()),
            Error::Login(detail) => ErrorKind::Auth { code: Some("AUTH EXPIRED".into()), detail: detail.clone() },
            Error::NoCredentials => ErrorKind::Auth { code: Some("NO CREDENTIALS".into()), detail: self.to_string() },
            Error::SmtpAuth { code, response, .. } => {
                ErrorKind::Auth { code: Some(format!("SMTP {}", code.unwrap_or(535))), detail: response.clone() }
            }
            Error::RateLimited { provider, host, retry_after_secs, detail } => ErrorKind::RateLimited {
                provider: provider.clone(),
                host: host.clone(),
                retry_after_secs: *retry_after_secs,
                detail: detail.clone(),
            },
            Error::TlsCertChanged { host, port, presented_sha256, pinned_sha256, self_signed, detail } => ErrorKind::TlsCertChanged {
                host: host.clone(),
                port: *port,
                presented_sha256: presented_sha256.clone(),
                pinned_sha256: pinned_sha256.clone(),
                self_signed: *self_signed,
                detail: detail.clone(),
            },
            Error::DiskFull { available_bytes, total_bytes, percent_used } => {
                ErrorKind::DiskSpace { available_bytes: *available_bytes, total_bytes: *total_bytes, percent_used: *percent_used }
            }
            Error::NoAccess { mailbox, code } => ErrorKind::NoAccess { mailbox: mailbox.clone(), code: code.clone() },
            Error::NoMailbox { mailbox } => ErrorKind::NotFound { mailbox: mailbox.clone() },
            Error::SendDenied { mailbox } => ErrorKind::SendDenied { mailbox: mailbox.clone() },
            Error::ConsentNeeded { admin } => ErrorKind::Consent { admin: *admin },
            Error::Smtp(resp) => {
                let lc = resp.to_ascii_lowercase();
                if lc.contains("535") || lc.contains("5.7.8") || lc.contains("authentication") {
                    ErrorKind::Auth { code: Some("SMTP 535".into()), detail: resp.clone() }
                } else if looks_like_timeout(&lc) {
                    ErrorKind::Timeout(resp.clone())
                } else if looks_like_network(&lc) {
                    ErrorKind::Network
                } else {
                    let code = resp
                        .split_whitespace()
                        .find(|t| t.len() == 3 && t.chars().all(|c| c.is_ascii_digit()))
                        .map(|c| format!("SMTP {c}"));
                    ErrorKind::SendFailed { code, response: resp.clone() }
                }
            }
            Error::Other(m) => {
                let lc = m.to_ascii_lowercase();
                if looks_like_timeout(&lc) {
                    ErrorKind::Timeout(m.clone())
                } else if m.starts_with("network:") || looks_like_network(&lc) {
                    ErrorKind::Network
                } else {
                    ErrorKind::Other(m.clone())
                }
            }
            Error::Imap(m) => {
                let lc = m.to_ascii_lowercase();
                if looks_like_timeout(&lc) {
                    ErrorKind::Timeout(m.clone())
                } else if lc.contains("connection") || lc.contains("broken pipe") || lc.contains("io error") || lc.contains("eof") {
                    ErrorKind::Network
                } else if lc.contains("authenticationfailed") || lc.contains("invalid credentials") {
                    ErrorKind::Auth { code: Some("IMAP AUTH".into()), detail: m.clone() }
                } else {
                    ErrorKind::Other(m.clone())
                }
            }
            other => ErrorKind::Other(other.to_string()),
        }
    }

    /// Worth retrying later (network trouble, timeout, or rate limit), as opposed to auth/cert/refusal.
    pub fn is_transient(&self) -> bool {
        match self {
            Error::Connect { .. } | Error::Tls { .. } | Error::Timeout(_) | Error::RateLimited { .. } => true,
            Error::TlsCertChanged { .. }
            | Error::SmtpAuth { .. }
            | Error::DiskFull { .. }
            | Error::NoAccess { .. }
            | Error::NoMailbox { .. }
            | Error::SendDenied { .. }
            | Error::ConsentNeeded { .. }
            | Error::ImapNotGranted(_) => false,
            Error::Imap(m) => {
                let lc = m.to_ascii_lowercase();
                looks_like_timeout(&lc)
                    || lc.contains("connection")
                    || lc.contains("broken pipe")
                    || lc.contains("io error")
                    || lc.contains("eof")
            }
            Error::Smtp(m) => {
                let lc = m.to_ascii_lowercase();
                looks_like_timeout(&lc) || looks_like_network(&lc)
            }
            Error::Other(m) => {
                let lc = m.to_ascii_lowercase();
                m.contains("HTTP 5") || m.contains("HTTP 429") || lc.contains("network") || looks_like_timeout(&lc)
            }
            _ => false,
        }
    }
}

/// The result of [`Provider::fetch_recent`].
#[derive(Debug, Clone, Default)]
pub struct FetchBatch {
    pub messages: Vec<MessageMeta>,
    pub uid_validity: Option<u32>,
    pub uid_next: Option<u32>,
    /// Every UID the server has in the fetched range (to drop expunged ones).
    pub present_uids: Vec<u32>,
    /// Whole sources fetched along the way: (message, raw RFC 5322, plain text for search).
    pub bodies: Vec<(pm_core::MessageId, Vec<u8>, String)>,
    pub attachments: Vec<(pm_core::MessageId, Vec<pm_core::Attachment>)>,
    pub auth_results: Vec<(pm_core::MessageId, String)>,
}

/// Lists folders and stores the newest `limit` headers of each inbox-like folder into `store`.
pub async fn sync_account(provider: &dyn Provider, account: &Account, store: &mut pm_store::Store, limit: u32) -> Result<SyncReport> {
    let boxes = provider.list_mailboxes().await?;
    let ids: Vec<_> = boxes.iter().map(|m| m.id.clone()).collect();
    for m in &boxes {
        store.upsert_mailbox(m)?;
    }
    store.retain_mailboxes(&account.id, &ids)?;
    let mut report = SyncReport { mailboxes: boxes.len(), ..SyncReport::default() };
    use pm_core::MailboxRole as R;
    for m in boxes.iter().filter(|m| matches!(m.role, R::Inbox | R::Sent | R::Drafts)) {
        report_add(&mut report, sync_mailbox(provider, store, m, limit).await?);
    }
    Ok(report)
}

fn report_add(r: &mut SyncReport, (new, removed): (usize, usize)) {
    r.new_messages += new;
    r.removed_messages += removed;
}

/// Fetches the newest `limit` headers of one mailbox into `store`. Returns (new, removed).
pub async fn sync_mailbox(provider: &dyn Provider, store: &mut pm_store::Store, mailbox: &Mailbox, limit: u32) -> Result<(usize, usize)> {
    let batch = provider.fetch_recent(mailbox, limit).await?;
    store_batch(store, mailbox, batch)
}

/// Writes one mailbox's full-window batch. Returns (new, removed).
pub fn store_batch(store: &mut pm_store::Store, mailbox: &Mailbox, batch: FetchBatch) -> Result<(usize, usize)> {
    store_delta(store, mailbox, Delta::from_batch(batch))
}

/// UIDs older than the fetched window: kept, since this pass didn't look at them.
fn store_uids_below(store: &pm_store::Store, mailbox: &pm_core::MailboxId, min: u32) -> Result<Vec<u32>> {
    Ok(store.uids(mailbox)?.into_iter().filter(|u| *u < min).collect())
}

fn shared_secrets(s: &pm_crypto::keychain::Shared) -> pm_crypto::keychain::Shared {
    s.clone()
}

type TokenCacheKey = (AccountId, String);
type FolderCacheEntry = Arc<Mutex<Option<(std::time::Instant, Vec<Mailbox>)>>>;

fn token_cache() -> &'static Mutex<HashMap<TokenCacheKey, Arc<graph::oauth::TokenSource>>> {
    static CACHE: OnceLock<Mutex<HashMap<TokenCacheKey, Arc<graph::oauth::TokenSource>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The Gmail client for a Google account (sync, actions, send, drafts, and filters beyond `Provider`).
pub fn gmail_for(account: &Account, secrets: &pm_crypto::keychain::Shared) -> Result<gmail::GmailProvider> {
    gmail_for_with_client(account, secrets, None)
}

/// Like [`gmail_for`], optionally reusing a shared `reqwest::Client` for warm HTTP/2 pooling.
pub fn gmail_for_with_client(
    account: &Account,
    secrets: &pm_crypto::keychain::Shared,
    http: Option<reqwest::Client>,
) -> Result<gmail::GmailProvider> {
    let Some(google) = gmail::oauth::GoogleClient::built_in() else {
        return Err(Error::Unsupported("Gmail"));
    };
    let http = match http {
        Some(c) => c,
        None => reqwest::Client::builder().timeout(std::time::Duration::from_secs(60)).build().map_err(|e| Error::Other(e.to_string()))?,
    };
    let tokens = gmail::oauth::TokenSource::google(
        http.clone(),
        gmail::oauth::token_url(),
        google,
        shared_secrets(secrets),
        account.credential_service(),
        account.email.clone(),
    );
    Ok(gmail::GmailProvider::new(account.id.clone(), tokens, http).with_primary_email(account.email.clone()))
}

fn folder_cache_map() -> &'static Mutex<HashMap<(AccountId, String), FolderCacheEntry>> {
    static CACHE: OnceLock<Mutex<HashMap<(AccountId, String), FolderCacheEntry>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn shared_folder_cache(account: &AccountId, base: &str) -> FolderCacheEntry {
    let key = (account.clone(), base.to_owned());
    let mut map = folder_cache_map().lock().unwrap_or_else(|e| e.into_inner());
    map.entry(key).or_insert_with(|| Arc::new(Mutex::new(None))).clone()
}

/// Clears any cached Graph folder list for `account` (call on demand or after account removal).
pub fn invalidate_folder_cache(account: &AccountId) {
    let mut map = folder_cache_map().lock().unwrap_or_else(|e| e.into_inner());
    map.retain(|(id, _), _| id != account);
}

/// Returns the process-wide shared [`graph::oauth::TokenSource`] for `parent` (keyed by parent id
/// and token endpoint URL) so the parent and all its shared children share one access token and
/// single-flight refresh.
pub fn token_source(parent: &Account, secrets: &pm_crypto::keychain::Shared, scopes: &str) -> Result<Arc<graph::oauth::TokenSource>> {
    token_source_with_client(parent, secrets, scopes, None)
}

/// Like [`token_source`], optionally reusing a shared `reqwest::Client`.
pub fn token_source_with_client(
    parent: &Account,
    secrets: &pm_crypto::keychain::Shared,
    scopes: &str,
    http: Option<reqwest::Client>,
) -> Result<Arc<graph::oauth::TokenSource>> {
    token_source_inner(parent, secrets, &graph::oauth::token_url(), scopes, http)
}

/// Like [`token_source`], pointing at a custom token URL (used by wiremock tests).
pub fn token_source_with_url(
    parent: &Account,
    secrets: &pm_crypto::keychain::Shared,
    token_url: &str,
    scopes: &str,
) -> Result<Arc<graph::oauth::TokenSource>> {
    token_source_inner(parent, secrets, token_url, scopes, None)
}

/// Like [`token_source_with_url`], reusing a caller-supplied `reqwest::Client` (e.g. a
/// `pool_idle_timeout(None)` client in paused-time tests).
pub fn token_source_with_url_and_client(
    parent: &Account,
    secrets: &pm_crypto::keychain::Shared,
    token_url: &str,
    scopes: &str,
    http: reqwest::Client,
) -> Result<Arc<graph::oauth::TokenSource>> {
    token_source_inner(parent, secrets, token_url, scopes, Some(http))
}

fn token_source_inner(
    parent: &Account,
    secrets: &pm_crypto::keychain::Shared,
    token_url: &str,
    scopes: &str,
    http: Option<reqwest::Client>,
) -> Result<Arc<graph::oauth::TokenSource>> {
    let key = (parent.id.clone(), token_url.to_owned());
    let mut map = token_cache().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(existing) = map.get(&key) {
        return Ok(existing.clone());
    }
    let http = match http {
        Some(c) => c,
        None => reqwest::Client::builder().timeout(std::time::Duration::from_secs(60)).build().map_err(|e| Error::Other(e.to_string()))?,
    };
    let src = Arc::new(graph::oauth::TokenSource::new(
        http,
        token_url.to_owned(),
        shared_secrets(secrets),
        parent.credential_service(),
        parent.email.clone(),
        scopes.to_owned(),
    ));
    map.insert(key, src.clone());
    Ok(src)
}

/// Evicts the cached [`graph::oauth::TokenSource`] for `parent` (call after re-auth, step-up
/// consent, or removing the parent account).
pub fn invalidate_token_source(parent: &AccountId) {
    let mut map = token_cache().lock().unwrap_or_else(|e| e.into_inner());
    map.retain(|(id, _), _| id != parent);
}

/// The Graph client for a Microsoft account (parent or shared child), sharing the parent's token
/// source and per-account folder cache.
pub fn graph_for(
    account: &Account,
    parent: Option<&Account>,
    secrets: &pm_crypto::keychain::Shared,
    scopes: Option<&str>,
) -> Result<graph::GraphProvider> {
    graph_for_with_client(account, parent, secrets, scopes, None)
}

/// Like [`graph_for`], optionally reusing a shared `reqwest::Client` for warm HTTP/2 pooling.
pub fn graph_for_with_client(
    account: &Account,
    parent: Option<&Account>,
    secrets: &pm_crypto::keychain::Shared,
    scopes: Option<&str>,
    http: Option<reqwest::Client>,
) -> Result<graph::GraphProvider> {
    let auth = if let Some(pid) = &account.parent { parent.filter(|p| &p.id == pid).ok_or(Error::NoCredentials)? } else { account };
    let http = match http {
        Some(c) => c,
        None => reqwest::Client::builder().timeout(std::time::Duration::from_secs(60)).build().map_err(|e| Error::Other(e.to_string()))?,
    };
    let scope_str = scopes.filter(|s| !s.trim().is_empty()).unwrap_or(graph::oauth::SCOPES);
    let tokens = token_source_with_client(auth, secrets, scope_str, Some(http.clone()))?;
    let mut p =
        graph::GraphProvider::new(account.id.clone(), tokens, http).with_folder_cache(shared_folder_cache(&account.id, graph::GRAPH));
    if account.is_shared() {
        p = p.for_mailbox(&account.email)?;
    }
    Ok(p)
}

/// Builds the provider for an account, reading its secret (or its parent's for a shared mailbox)
/// from `secrets`.
pub fn provider_for(
    account: &Account,
    parent: Option<&Account>,
    secrets: &pm_crypto::keychain::Shared,
    scopes: Option<&str>,
) -> Result<Box<dyn Provider>> {
    provider_for_with_client(account, parent, secrets, scopes, None)
}

/// Builds the provider for an account, optionally reusing a shared `reqwest::Client` for warm
/// HTTP/2 connection pooling.
pub fn provider_for_with_client(
    account: &Account,
    parent: Option<&Account>,
    secrets: &pm_crypto::keychain::Shared,
    scopes: Option<&str>,
    http: Option<reqwest::Client>,
) -> Result<Box<dyn Provider>> {
    use pm_core::ProviderKind as K;
    let client = |shared: Option<reqwest::Client>| -> Result<reqwest::Client> {
        match shared {
            Some(c) => Ok(c),
            None => reqwest::Client::builder().timeout(std::time::Duration::from_secs(60)).build().map_err(|e| Error::Other(e.to_string())),
        }
    };
    match account.provider {
        K::Imap => {
            let settings = account.imap.clone().ok_or(Error::NoSettings)?;
            let secret = secrets
                .get(&account.credential_service(), &settings.username, pm_crypto::keychain::Scope::Device)?
                .ok_or(Error::NoCredentials)?;
            let password = String::from_utf8(secret.to_vec()).map_err(|_| Error::NoCredentials)?;
            let pinned = tls::pinned_fingerprint(secrets.as_ref(), &settings.imap.host, settings.imap.port);
            Ok(Box::new(imap::ImapProvider::new(account.id.clone(), settings, password).with_pinned_sha256(pinned)))
        }
        K::Graph => Ok(Box::new(graph_for_with_client(account, parent, secrets, scopes, http)?)),
        K::Resend => {
            let key = secrets
                .get(&account.credential_service(), &account.email, pm_crypto::keychain::Scope::Device)?
                .ok_or(Error::NoCredentials)?;
            let key = String::from_utf8(key.to_vec()).map_err(|_| Error::NoCredentials)?;
            let http = client(http)?;
            // An account's addresses: its own plus any extra receiving addresses (identities).
            let mut addresses = vec![account.email.clone()];
            addresses.extend(account.aliases.iter().cloned());
            Ok(Box::new(resend::ResendProvider::new(account.id.clone(), key, addresses, http)))
        }
        K::Gmail => Ok(Box::new(gmail_for_with_client(account, secrets, http)?)),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use pm_core::{AccountId, Address, Draft, DraftKind, DraftState};

    fn draft(to: &str) -> Draft {
        Draft {
            id: "d".into(),
            account: AccountId::new("a"),
            kind: DraftKind::New,
            from: Address::new(None, "support@fernhill.example"),
            to: to.into(),
            cc: String::new(),
            bcc: "audit@fernhill.example".into(),
            subject: "  Portal access  ".into(),
            body: "Done.".into(),
            markdown: false,
            attachments: vec![],
            in_reply_to: None,
            references: vec![],
            source: None,
            state: DraftState::Draft,
            send_at: None,
            error: None,
            updated_at: 0,
        }
    }

    #[test]
    fn drafts_become_outgoing_messages() {
        let o = Outgoing::from_draft(&draft("Jordan Lee <jordan@brightwater.example>")).unwrap();
        assert_eq!(o.to[0].email, "jordan@brightwater.example");
        assert_eq!(o.bcc.len(), 1);
        assert_eq!(o.subject, "Portal access");
        let err = Outgoing::from_draft(&draft("jordan@brightwater")).unwrap_err().to_string();
        assert!(err.contains("jordan@brightwater"), "{err}");
        let mut none = draft("");
        none.bcc.clear();
        assert!(Outgoing::from_draft(&none).is_err());

        // Markdown compiles to multipart HTML + plaintext.
        let mut md = draft("jordan@brightwater.example");
        md.markdown = true;
        md.body = "## Ready\n\nShipped `v0.4`.".into();
        let o = Outgoing::from_draft(&md).unwrap();
        assert!(o.html.as_deref().is_some_and(|h| h.contains("<h2>Ready</h2>") && h.contains("<code>v0.4</code>")));

        // Real attachment from disk loads into OutgoingAttachment.
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("notes.txt");
        std::fs::write(&p, b"hello attachment").unwrap();
        md.attachments.push(pm_core::DraftAttachment {
            path: p.to_string_lossy().into_owned(),
            filename: "notes.txt".into(),
            content_type: "text/plain; charset=utf-8".into(),
            size: 16,
        });
        let o = Outgoing::from_draft(&md).unwrap();
        assert_eq!(o.attachments.len(), 1);
        assert_eq!(o.attachments[0].data, b"hello attachment");

        // Lenient draft mirror allows empty or mid-typing recipients without failing.
        let mut wip = draft("mira@lakeside.example, half-typed-addr");
        wip.bcc.clear();
        let mirrored = Outgoing::from_draft_for_mirror(&wip).unwrap();
        assert_eq!(mirrored.to.len(), 1);
        assert_eq!(mirrored.to[0].email, "mira@lakeside.example");
        let mut empty_recips = draft("");
        empty_recips.bcc.clear();
        assert!(Outgoing::from_draft_for_mirror(&empty_recips).unwrap().to.is_empty());
    }
}

/// How one op ended, for the caller (the UI's status bar).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpOutcome {
    pub op: i64,
    pub account: pm_core::AccountId,
    pub result: Result<Applied, String>,
    /// A transient failure that will be retried.
    pub retrying: bool,
}

/// Retry delay after `attempts` transient failures: 5 s doubling to 5 min.
pub fn backoff_secs(attempts: u32) -> i64 {
    (5i64 << attempts.saturating_sub(1).min(6)).min(300)
}

/// Ops give up after this many transient failures.
pub const MAX_ATTEMPTS: u32 = 8;

/// Writes the results of [`Provider::apply`] back to the op log: done, retry later, or failed
/// (rolled back). A message gone from where the op expected it counts as done; the server wins.
pub fn record_results(store: &pm_store::Store, ops: &[pm_store::Op], results: Vec<Result<Applied>>, now: i64) -> Result<Vec<OpOutcome>> {
    let mut out = Vec::new();
    for (op, r) in ops.iter().zip(results) {
        let (result, retrying) = match r {
            Ok(a) => {
                let dest = match &a {
                    Applied::Done(d) => d.as_deref(),
                    Applied::Gone => None,
                };
                store.finish_op(op.id, dest)?;
                (Ok(a), false)
            }
            Err(e) if e.is_transient() && op.attempts < MAX_ATTEMPTS => {
                store.retry_op(op.id, &e.to_string(), now + backoff_secs(op.attempts))?;
                (Err(e.to_string()), true)
            }
            Err(e) => {
                store.fail_op(op.id, &e.to_string())?;
                (Err(e.to_string()), false)
            }
        };
        out.push(OpOutcome { op: op.id, account: op.account.clone(), result, retrying });
    }
    Ok(out)
}

/// Progress and completion events emitted by [`cross_account_copy`] as a message copies across
/// accounts (fetch raw -> append to destination -> archive in source).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CopyEvent {
    /// Reading or fetching the raw RFC 5322 message from the source account.
    Fetching { op: i64 },
    /// Appending the raw message (`bytes` total) to the destination mailbox.
    Appending { op: i64, bytes: usize },
    /// Archiving the original message in the source account after the append succeeded.
    Archiving { op: i64 },
    /// The destination append and source archive both succeeded.
    Completed { op: i64, applied: Applied },
    /// The copy failed (`retrying` is true for transient errors that will back off).
    Failed { op: i64, error: String, retrying: bool },
}

/// Runs one cross-account [`pm_core::MailAction::CopyThenArchive`] op across `source` and `target`
/// providers, emitting [`CopyEvent`] progress and completion callbacks at each step.
pub async fn cross_account_copy<F>(
    op: &pm_store::Op,
    cached_raw: Option<Vec<u8>>,
    source: &dyn Provider,
    target: &dyn Provider,
    target_remote_name: &str,
    mut on_event: F,
) -> Result<Applied>
where
    F: FnMut(CopyEvent) + Send,
{
    let fail = |e: Error, on_event: &mut F| -> Result<Applied> {
        let retrying = e.is_transient() && op.attempts < MAX_ATTEMPTS;
        on_event(CopyEvent::Failed { op: op.id, error: e.to_string(), retrying });
        Err(e)
    };

    on_event(CopyEvent::Fetching { op: op.id });
    let raw = match cached_raw {
        Some(bytes) => bytes,
        None => {
            let stub = pm_core::MessageMeta {
                id: op.message.clone(),
                account: op.account.clone(),
                mailbox: op.mailbox.clone(),
                uid: op.uid,
                remote_id: op.remote_id.clone(),
                message_id: op.header_id.clone(),
                in_reply_to: None,
                references: Vec::new(),
                thread: pm_core::ThreadId::new(op.message.as_str()),
                from: None,
                to: Vec::new(),
                cc: Vec::new(),
                subject: String::new(),
                snippet: String::new(),
                date: op.created_at,
                flags: op.flags_before,
                size: 0,
                has_attachments: false,
            };
            match source.fetch_raw(&stub).await {
                Ok(b) => b,
                Err(e) => return fail(e, &mut on_event),
            }
        }
    };

    on_event(CopyEvent::Appending { op: op.id, bytes: raw.len() });
    if let Err(e) = target.append_raw(target_remote_name, &raw, true).await {
        return fail(e, &mut on_event);
    }

    on_event(CopyEvent::Archiving { op: op.id });
    let mut single = source.apply(std::slice::from_ref(op)).await;
    match single.pop().unwrap_or(Ok(Applied::Done(None))) {
        Ok(applied) => {
            on_event(CopyEvent::Completed { op: op.id, applied: applied.clone() });
            Ok(applied)
        }
        Err(e) => fail(e, &mut on_event),
    }
}

#[cfg(test)]
mod op_tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn backoff_grows_and_caps() {
        assert_eq!(backoff_secs(1), 5);
        assert_eq!(backoff_secs(2), 10);
        assert_eq!(backoff_secs(4), 40);
        assert_eq!(backoff_secs(20), 300);
    }

    #[test]
    fn transient_errors() {
        assert!(Error::Timeout("x".into()).is_transient());
        assert!(Error::Imap("connection reset".into()).is_transient());
        assert!(!Error::Imap("NO [TRYCREATE] no such mailbox".into()).is_transient());
        assert!(!Error::Login("a".into()).is_transient());
        assert!(
            Error::RateLimited { provider: "Resend".into(), host: "api.resend.com".into(), retry_after_secs: 42, detail: "burst".into() }
                .is_transient()
        );
        assert!(
            !Error::TlsCertChanged {
                host: "mail.northwind.internal".into(),
                port: 993,
                presented_sha256: "AA:BB".into(),
                pinned_sha256: None,
                self_signed: true,
                detail: "self-signed".into(),
            }
            .is_transient()
        );
        assert!(matches!(
            Error::SmtpAuth {
                host: "smtp.fastmail.com".into(),
                port: 465,
                code: Some(535),
                response: "535 5.7.8 Auth credentials invalid".into(),
            }
            .classify(),
            ErrorKind::Auth { code: Some(ref c), .. } if c == "SMTP 535"
        ));
        assert!(matches!(
            Error::DiskFull { available_bytes: 1_400_000_000, total_bytes: 500_000_000_000, percent_used: 94 }.classify(),
            ErrorKind::DiskSpace { percent_used: 94, .. }
        ));
    }

    #[test]
    fn single_request_timeouts_do_not_classify_as_network_loss() {
        assert!(matches!(Error::Timeout("FETCH PART".into()).classify(), ErrorKind::Timeout(ref w) if w == "FETCH PART"));
        assert!(matches!(Error::Timeout("IDLE".into()).classify(), ErrorKind::Timeout(ref w) if w == "IDLE"));
        assert!(matches!(Error::Other("network: error sending request: operation timed out".into()).classify(), ErrorKind::Timeout(_)));
        assert!(matches!(Error::Imap("io error: operation timed out".into()).classify(), ErrorKind::Timeout(_)));
        assert!(matches!(Error::Smtp("operation timed out".into()).classify(), ErrorKind::Timeout(_)));
        assert!(Error::Smtp("operation timed out".into()).is_transient());

        // Real connection failures still classify as Network (handled per-account by the app).
        let connect = Error::Connect {
            host: "imap.northwind.example".into(),
            source: std::io::Error::new(std::io::ErrorKind::ConnectionRefused, "refused"),
        };
        assert_eq!(connect.classify(), ErrorKind::Network);
        assert_eq!(Error::Other("network: dns error: failed to lookup address".into()).classify(), ErrorKind::Network);
    }

    fn seed_cross_account_store() -> (pm_store::Store, pm_core::MessageId, i64) {
        use pm_core::{
            Account, AccountId, Address, Endpoint, Flags, ImapSettings, Mailbox, MailboxId, MailboxRole, MessageMeta, ProviderKind,
            Security, ThreadId,
        };
        let mut store = pm_store::Store::open_in_memory().unwrap();
        let mk_acct = |id: &str, email: &str, host: &str| Account {
            id: AccountId::new(id),
            provider: ProviderKind::Imap,
            email: email.into(),
            display_name: Some(email.into()),
            color: 0,
            imap: Some(ImapSettings {
                imap: Endpoint::new(host, 993, Security::Plain),
                smtp: Endpoint::new(host, 465, Security::Plain),
                username: email.into(),
            }),
            aliases: Vec::new(),
            parent: None,
            send_mode: pm_core::SendMode::Unknown,
        };
        let src = mk_acct("src-acct", "support@fernhill.example", "imap.fernhill.example");
        let dst = mk_acct("dst-acct", "billing@northwind.example", "imap.gmail.com");
        store.upsert_account(&src).unwrap();
        store.upsert_account(&dst).unwrap();

        let src_inbox = Mailbox {
            id: MailboxId::for_remote(&src.id, "INBOX"),
            account: src.id.clone(),
            remote_name: "INBOX".into(),
            name: "Inbox".into(),
            role: MailboxRole::Inbox,
            uid_validity: Some(1),
            unread: 1,
            total: 1,
        };
        let src_archive = Mailbox {
            id: MailboxId::for_remote(&src.id, "Archive"),
            account: src.id.clone(),
            remote_name: "Archive".into(),
            name: "Archive".into(),
            role: MailboxRole::Archive,
            uid_validity: Some(1),
            unread: 0,
            total: 0,
        };
        let dst_invoices = Mailbox {
            id: MailboxId::for_remote(&dst.id, "Invoices"),
            account: dst.id.clone(),
            remote_name: "Invoices".into(),
            name: "Invoices".into(),
            role: MailboxRole::Other,
            uid_validity: Some(1),
            unread: 0,
            total: 0,
        };
        store.upsert_mailbox(&src_inbox).unwrap();
        store.upsert_mailbox(&src_archive).unwrap();
        store.upsert_mailbox(&dst_invoices).unwrap();

        let msg_id = pm_core::MessageId::imap(&src_inbox.id, 1, 42);
        let meta = MessageMeta {
            id: msg_id.clone(),
            account: src.id.clone(),
            mailbox: src_inbox.id.clone(),
            uid: 42,
            remote_id: None,
            message_id: Some("<inv-42@oakline.example>".into()),
            in_reply_to: None,
            references: Vec::new(),
            thread: ThreadId::new("t-42"),
            from: Some(Address::new(Some("Sam Okafor"), "sam@oakline.example")),
            to: vec![Address::new(None, "support@fernhill.example")],
            cc: Vec::new(),
            subject: "Invoice INV-2291".into(),
            snippet: "Attached invoice.".into(),
            date: 1_764_800_000,
            flags: Flags::default(),
            size: 128,
            has_attachments: false,
        };
        store.upsert_messages(&mut [meta]).unwrap();
        let op_id = store
            .apply_action(
                &msg_id,
                &pm_core::MailAction::CopyThenArchive {
                    target_account: dst.id.clone(),
                    target_mailbox: dst_invoices.id.clone(),
                    target_remote_name: "Invoices".into(),
                },
                1_764_800_100,
            )
            .unwrap();
        (store, msg_id, op_id)
    }

    #[tokio::test]
    async fn cross_account_copy_over_fake_imap_emits_progress_and_completion() {
        let (mut store, _msg_id, op_id) = seed_cross_account_store();
        let raw = b"From: Sam Okafor <sam@oakline.example>\r\nTo: support@fernhill.example\r\nSubject: Invoice INV-2291\r\nMessage-ID: <inv-42@oakline.example>\r\n\r\nPlease pay INV-2291.\r\n".to_vec();

        let src_server = fake_imap::FakeImap::new();
        src_server.insert_message("INBOX", 42, raw.clone());
        let dst_server = fake_imap::FakeImap::new();
        dst_server.ensure_mailbox("Invoices");

        let src_provider = src_server.provider(pm_core::AccountId::new("src-acct"), "support@fernhill.example");
        let dst_provider = dst_server.provider(pm_core::AccountId::new("dst-acct"), "billing@northwind.example");

        let ops = store.claim_ops(1_764_800_100, 10).unwrap();
        assert_eq!(ops.len(), 1);
        assert_eq!(ops[0].id, op_id);

        let mut events = Vec::new();
        let res = cross_account_copy(&ops[0], None, &src_provider, &dst_provider, "Invoices", |ev| events.push(ev)).await;
        assert_eq!(res.as_ref().unwrap(), &Applied::Done(Some("Archive".into())));

        assert_eq!(
            events,
            vec![
                CopyEvent::Fetching { op: op_id },
                CopyEvent::Appending { op: op_id, bytes: raw.len() },
                CopyEvent::Archiving { op: op_id },
                CopyEvent::Completed { op: op_id, applied: Applied::Done(Some("Archive".into())) },
            ]
        );

        let appended = dst_server.appended();
        assert_eq!(appended.len(), 1);
        assert_eq!(appended[0].mailbox, "Invoices");
        assert!(appended[0].flags.contains("\\Seen"));
        assert_eq!(appended[0].raw, raw);

        assert!(!src_server.has_uid("INBOX", 42));
        assert_eq!(src_server.moved(), vec![("INBOX".into(), 42, "Archive".into())]);

        let outcomes = record_results(&store, &ops, vec![res], 1_764_800_105).unwrap();
        assert_eq!(outcomes.len(), 1);
        assert!(outcomes[0].result.is_ok());
        assert!(!outcomes[0].retrying);
        assert!(store.open_ops().unwrap().is_empty());
    }

    #[tokio::test]
    async fn cross_account_copy_fake_imap_handles_transient_and_permanent_append_errors() {
        let (mut store, _msg_id, op_id) = seed_cross_account_store();
        let raw = b"From: Sam <sam@oakline.example>\r\nSubject: Retry test\r\n\r\nHello\r\n".to_vec();

        let src_server = fake_imap::FakeImap::new();
        src_server.insert_message("INBOX", 42, raw.clone());
        let dst_server = fake_imap::FakeImap::new();
        dst_server.ensure_mailbox("Invoices");
        dst_server.set_append_fault(fake_imap::AppendFault::DropOnce);

        let src_provider = src_server.provider(pm_core::AccountId::new("src-acct"), "support@fernhill.example");
        let dst_provider = dst_server.provider(pm_core::AccountId::new("dst-acct"), "billing@northwind.example");

        // First attempt: transient disconnect during APPEND -> retrying=true, source stays in INBOX.
        let ops = store.claim_ops(1_764_800_100, 10).unwrap();
        let mut ev1 = Vec::new();
        let res1 = cross_account_copy(&ops[0], None, &src_provider, &dst_provider, "Invoices", |ev| ev1.push(ev)).await;
        assert!(res1.is_err());
        assert!(matches!(ev1.last(), Some(CopyEvent::Failed { op, retrying: true, .. }) if *op == op_id), "ev1 = {ev1:?}");
        assert!(src_server.has_uid("INBOX", 42), "source must not archive when APPEND failed");
        let out1 = record_results(&store, &ops, vec![res1], 1_764_800_100).unwrap();
        assert!(out1[0].retrying);

        // Second attempt: permanent server refusal -> retrying=false, op rolls back, source untouched.
        dst_server.set_append_fault(fake_imap::AppendFault::Reject("Quota exceeded".into()));
        let ops2 = store.claim_ops(1_764_800_200, 10).unwrap();
        assert_eq!(ops2.len(), 1);
        let mut ev2 = Vec::new();
        let res2 = cross_account_copy(&ops2[0], None, &src_provider, &dst_provider, "Invoices", |ev| ev2.push(ev)).await;
        assert!(res2.is_err());
        assert!(matches!(ev2.last(), Some(CopyEvent::Failed { op, retrying: false, .. }) if *op == op_id));
        assert!(src_server.has_uid("INBOX", 42));
        let out2 = record_results(&store, &ops2, vec![res2], 1_764_800_200).unwrap();
        assert!(!out2[0].retrying);
        assert!(out2[0].result.is_err());
        assert!(store.open_ops().unwrap().is_empty());
    }
}
