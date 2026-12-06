//! Penmail's mail providers, behind one trait.
//!
//! - [`imap::ImapProvider`]: any IMAP/SMTP server with an app password (iCloud, Fastmail,
//!   Proton Bridge, Yahoo, Zoho, self-hosted). Lists folders, fetches recent headers into the
//!   store, IDLEs on the inbox, sends with SMTP.
//! - [`graph::GraphProvider`] and [`resend::ResendProvider`]: stubs until milestone M2.
//!
//! Every provider talks to the mail service directly from this Mac. Nothing here sends mail
//! data, addresses or credentials anywhere else.
//!
//! Credentials are read from the Keychain ([`pm_crypto::keychain`]) by the account's
//! [`pm_core::Account::credential_service`]; they are never stored in the database.

pub mod graph;
pub mod imap;
pub mod parse;
pub mod resend;

use async_trait::async_trait;
use pm_core::{Account, Mailbox, MessageMeta};

/// Errors from a provider.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("couldn't connect to {host}: {source}")]
    Connect { host: String, source: std::io::Error },
    #[error("TLS with {host} failed: {detail}")]
    Tls { host: String, detail: String },
    #[error("the server refused the password for {0}")]
    Login(String),
    #[error("no password saved for this mailbox")]
    NoCredentials,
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
            Error::NoCredentials => pm_core::Error::Auth(e.to_string()),
            Error::Unsupported(s) => pm_core::Error::Unsupported(s),
            Error::Connect { .. } | Error::Tls { .. } | Error::Timeout(_) => pm_core::Error::Network(e.to_string()),
            other => pm_core::Error::Other(other.to_string()),
        }
    }
}

/// A message to send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outgoing {
    pub from: pm_core::Address,
    pub to: Vec<pm_core::Address>,
    pub cc: Vec<pm_core::Address>,
    pub bcc: Vec<pm_core::Address>,
    pub subject: String,
    pub text: String,
    /// The Message-ID being replied to, without angle brackets.
    pub in_reply_to: Option<String>,
    pub references: Vec<String>,
}

impl Outgoing {
    /// Turns a draft into a message to send: parses its recipient lists, which must name at
    /// least one recipient.
    pub fn from_draft(d: &pm_core::Draft) -> Result<Self> {
        use pm_core::compose::parse_addresses;
        let parse = |field: &str, s: &str| parse_addresses(s).map_err(|bad| Error::Invalid(format!("{field}: “{bad}” isn't an address")));
        let out = Self {
            from: d.from.clone(),
            to: parse("To", &d.to)?,
            cc: parse("Cc", &d.cc)?,
            bcc: parse("Bcc", &d.bcc)?,
            subject: d.subject.trim().to_owned(),
            text: d.body.clone(),
            in_reply_to: d.in_reply_to.clone(),
            references: d.references.clone(),
        };
        if out.to.is_empty() && out.cc.is_empty() && out.bcc.is_empty() {
            return Err(Error::Invalid("add at least one recipient".into()));
        }
        Ok(out)
    }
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
    /// No news before the keep-alive timeout; re-enter IDLE.
    Timeout,
    /// Stopped from outside.
    Stopped,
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

    /// Sends a message, returning its Message-ID.
    async fn send(&self, msg: &Outgoing) -> Result<String>;

    /// Replays mail actions from the op log on the server, in order, one result per op. A move's
    /// result is the folder it landed in. Every op must be safe to repeat: a crash between the
    /// server's OK and the log's update replays it.
    async fn apply(&self, ops: &[pm_store::Op]) -> Vec<Result<Applied>>;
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

impl Error {
    /// Worth retrying later (network trouble), as opposed to the server refusing.
    pub fn is_transient(&self) -> bool {
        match self {
            Error::Connect { .. } | Error::Tls { .. } | Error::Timeout(_) => true,
            Error::Imap(m) => {
                let m = m.to_ascii_lowercase();
                m.contains("connection") || m.contains("broken pipe") || m.contains("io error") || m.contains("eof")
            }
            Error::Other(m) => m.contains("HTTP 5") || m.contains("HTTP 429") || m.contains("network"),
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

/// Writes what a sync fetched: the folder list (dropping folders that are gone) and each
/// mailbox's batch. For callers that fetch on an async task and write on a blocking one.
pub fn store_batches(
    store: &mut pm_store::Store,
    account: &Account,
    boxes: &[Mailbox],
    batches: Vec<(Mailbox, FetchBatch)>,
) -> Result<SyncReport> {
    for m in boxes {
        store.upsert_mailbox(m)?;
    }
    let ids: Vec<_> = boxes.iter().map(|m| m.id.clone()).collect();
    store.retain_mailboxes(&account.id, &ids)?;
    let mut report = SyncReport { mailboxes: boxes.len(), ..SyncReport::default() };
    for (m, batch) in batches {
        report_add(&mut report, store_batch(store, &m, batch)?);
    }
    Ok(report)
}

/// Writes one mailbox's batch. Returns (new, removed).
pub fn store_batch(store: &mut pm_store::Store, mailbox: &Mailbox, mut batch: FetchBatch) -> Result<(usize, usize)> {
    let before = store.sync_state(&mailbox.id)?;
    store.set_sync_state(
        &mailbox.id,
        pm_store::SyncState { uid_validity: batch.uid_validity, uid_next: batch.uid_next, highest_modseq: None },
    )?;
    let new = batch.messages.iter().filter(|m| before.uid_next.is_none_or(|n| m.uid >= n)).count();
    store.upsert_messages(&mut batch.messages)?;
    for (id, raw, text) in &batch.bodies {
        store.put_body(id, raw, text)?;
    }
    let removed = if batch.present_uids.is_empty() && batch.messages.is_empty() {
        store.retain_uids(&mailbox.id, &[])?
    } else {
        let min = batch.present_uids.iter().copied().min().unwrap_or(0);
        let keep: Vec<u32> = store_uids_below(store, &mailbox.id, min)?.into_iter().chain(batch.present_uids.iter().copied()).collect();
        store.retain_uids(&mailbox.id, &keep)?
    };
    store.recount(&mailbox.id)?;
    Ok((new, removed))
}

/// UIDs older than the fetched window: kept, since this pass didn't look at them.
fn store_uids_below(store: &pm_store::Store, mailbox: &pm_core::MailboxId, min: u32) -> Result<Vec<u32>> {
    Ok(store.uids(mailbox)?.into_iter().filter(|u| *u < min).collect())
}

/// Builds the provider for an account, reading its secret from `secrets`.
pub fn provider_for(account: &Account, secrets: &dyn pm_crypto::keychain::SecretStore) -> Result<Box<dyn Provider>> {
    use pm_core::ProviderKind as K;
    match account.provider {
        K::Imap => {
            let settings = account.imap.clone().ok_or(Error::NoSettings)?;
            let secret = secrets
                .get(&account.credential_service(), &settings.username, pm_crypto::keychain::Scope::Device)?
                .ok_or(Error::NoCredentials)?;
            let password = String::from_utf8(secret.to_vec()).map_err(|_| Error::NoCredentials)?;
            Ok(Box::new(imap::ImapProvider::new(account.id.clone(), settings, password)))
        }
        K::Graph => Ok(Box::new(graph::GraphProvider)),
        K::Resend => Ok(Box::new(resend::ResendProvider)),
        K::Gmail => Err(Error::Unsupported("Gmail")),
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
    }
}
