//! IMAP + SMTP with an app password.
//!
//! - IMAP: `async-imap` over tokio, TLS through the system's own stack (`native-tls`, which is
//!   Security.framework on macOS, so the system trust store and policies apply).
//! - SMTP: `lettre`'s async transport, implicit TLS (465) or STARTTLS (587).
//! - [`ImapProvider::idle`] holds an IDLE on INBOX and reports changes.
//!
//! [`Security::Plain`] exists for local test servers only; the app never offers it.

use std::time::Duration;

use async_imap::imap_proto::{BodyContentCommon, BodyContentSinglePart, BodyStructure, ContentEncoding, MessageSection, SectionPath};
use async_imap::types::{Fetch, NameAttribute};
use async_imap::{Client, Session};
use async_trait::async_trait;
use futures::TryStreamExt;
use pm_core::{AccountId, Attachment, Flags, ImapSettings, Mailbox, MailboxId, MailboxRole, MessageId, MessageMeta, Security};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio_native_tls::TlsStream;

use crate::{Change, Error, FetchBatch, Outgoing, Provider, Result, parse};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
const COMMAND_TIMEOUT: Duration = Duration::from_secs(60);
/// Re-issue IDLE every 10 minutes (well inside RFC 2177's 29 min and typical NAT timeouts).
pub const IDLE_KEEPALIVE: Duration = Duration::from_secs(10 * 60);
/// Messages up to this size are fetched whole during sync.
const PREFETCH_MAX: u32 = 64 * 1024;

/// Enables TCP keepalive (60 s idle, 15 s interval, 3 probes) so silently dead sockets are
/// detected within ~2 minutes instead of waiting for IDLE keepalive timeout.
pub(crate) fn apply_tcp_keepalive(tcp: &TcpStream) {
    let keepalive = socket2::TcpKeepalive::new().with_time(Duration::from_secs(60)).with_interval(Duration::from_secs(15)).with_retries(3);
    let _ = socket2::SockRef::from(tcp).set_tcp_keepalive(&keepalive);
}

/// Either side of the TLS choice, plus an in-memory duplex stream for offline fake-IMAP tests.
#[derive(Debug)]
pub enum Stream {
    Tls(Box<TlsStream<TcpStream>>),
    Plain(TcpStream),
    Duplex(tokio::io::DuplexStream),
}

impl AsyncRead for Stream {
    fn poll_read(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        match self.get_mut() {
            Stream::Tls(s) => std::pin::Pin::new(s.as_mut()).poll_read(cx, buf),
            Stream::Plain(s) => std::pin::Pin::new(s).poll_read(cx, buf),
            Stream::Duplex(s) => std::pin::Pin::new(s).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for Stream {
    fn poll_write(self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>, buf: &[u8]) -> std::task::Poll<std::io::Result<usize>> {
        match self.get_mut() {
            Stream::Tls(s) => std::pin::Pin::new(s.as_mut()).poll_write(cx, buf),
            Stream::Plain(s) => std::pin::Pin::new(s).poll_write(cx, buf),
            Stream::Duplex(s) => std::pin::Pin::new(s).poll_write(cx, buf),
        }
    }
    fn poll_flush(self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<std::io::Result<()>> {
        match self.get_mut() {
            Stream::Tls(s) => std::pin::Pin::new(s.as_mut()).poll_flush(cx),
            Stream::Plain(s) => std::pin::Pin::new(s).poll_flush(cx),
            Stream::Duplex(s) => std::pin::Pin::new(s).poll_flush(cx),
        }
    }
    fn poll_shutdown(self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<std::io::Result<()>> {
        match self.get_mut() {
            Stream::Tls(s) => std::pin::Pin::new(s.as_mut()).poll_shutdown(cx),
            Stream::Plain(s) => std::pin::Pin::new(s).poll_shutdown(cx),
            Stream::Duplex(s) => std::pin::Pin::new(s).poll_shutdown(cx),
        }
    }
}

pub type ImapSession = Session<Stream>;

type StreamFactory = std::sync::Arc<dyn Fn() -> Result<Stream> + Send + Sync>;

/// SASL XOAUTH2 authenticator (`user=<email>\x01auth=Bearer <token>\x01\x01`), shared by IMAP
/// providers and the Microsoft Exchange Online read-only doorbell.
pub struct Xoauth2Authenticator {
    payload: zeroize::Zeroizing<String>,
    sent: bool,
}

impl std::fmt::Debug for Xoauth2Authenticator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Xoauth2Authenticator").field("sent", &self.sent).finish_non_exhaustive()
    }
}

impl Xoauth2Authenticator {
    /// Builds the XOAUTH2 SASL response for `user` and `access_token`.
    pub fn new(user: &str, access_token: &str) -> Self {
        Self { payload: zeroize::Zeroizing::new(format!("user={user}\x01auth=Bearer {access_token}\x01\x01")), sent: false }
    }

    /// Base64-encoded SASL Initial Response (RFC 4959 `SASL-IR`) for `AUTHENTICATE XOAUTH2 <b64>`.
    pub fn initial_response(&mut self) -> zeroize::Zeroizing<String> {
        use base64::Engine as _;
        self.sent = true;
        zeroize::Zeroizing::new(base64::engine::general_purpose::STANDARD.encode(self.payload.as_bytes()))
    }
}

impl async_imap::Authenticator for Xoauth2Authenticator {
    type Response = Vec<u8>;

    fn process(&mut self, _challenge: &[u8]) -> Self::Response {
        if self.sent {
            // After an XOAUTH2 error continuation challenge, send an empty response so the server
            // completes with its tagged `NO` error line.
            Vec::new()
        } else {
            self.sent = true;
            self.payload.as_bytes().to_vec()
        }
    }
}

/// An IMAP/SMTP account.
pub struct ImapProvider {
    account: AccountId,
    settings: ImapSettings,
    password: zeroize::Zeroizing<String>,
    /// Capabilities to ignore even when the server offers them (tests of the fallbacks).
    without: Caps,
    /// Optional Keychain-pinned SHA-256 certificate fingerprint for the IMAP host.
    pinned_sha256: Option<String>,
    /// Optional custom stream factory (in-memory fake IMAP sessions for offline tests).
    connector: Option<StreamFactory>,
}

impl std::fmt::Debug for ImapProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ImapProvider").field("account", &self.account).field("settings", &self.settings).finish_non_exhaustive()
    }
}

fn imap_err(e: async_imap::error::Error) -> Error {
    match e {
        async_imap::error::Error::Io(io) if io.kind() == std::io::ErrorKind::TimedOut => Error::Timeout(format!("IMAP: {io}")),
        async_imap::error::Error::Io(io) => Error::Imap(format!("io error: {io}")),
        async_imap::error::Error::ConnectionLost => Error::Imap("connection lost".into()),
        other => Error::Imap(other.to_string()),
    }
}

/// True when an IMAP IDLE wait ended because of a timeout or a normal server/NAT idle disconnect.
pub(crate) fn is_idle_timeout_or_drop(e: &async_imap::error::Error) -> bool {
    match e {
        async_imap::error::Error::ConnectionLost => true,
        async_imap::error::Error::Io(io) => matches!(
            io.kind(),
            std::io::ErrorKind::TimedOut
                | std::io::ErrorKind::UnexpectedEof
                | std::io::ErrorKind::ConnectionReset
                | std::io::ErrorKind::BrokenPipe
                | std::io::ErrorKind::ConnectionAborted
        ),
        other => {
            let lc = other.to_string().to_ascii_lowercase();
            lc.contains("timed out") || lc.contains("timeout") || lc.contains("autologout") || lc.contains("idle")
        }
    }
}

async fn timed<T>(what: &str, fut: impl std::future::Future<Output = Result<T>>) -> Result<T> {
    tokio::time::timeout(COMMAND_TIMEOUT, fut).await.map_err(|_| Error::Timeout(what.to_owned()))?
}

impl ImapProvider {
    pub fn new(account: AccountId, settings: ImapSettings, password: String) -> Self {
        Self {
            account,
            settings,
            password: zeroize::Zeroizing::new(password),
            without: Caps::default(),
            pinned_sha256: None,
            connector: None,
        }
    }

    /// Uses a custom stream factory instead of TCP (for offline in-memory fake IMAP tests).
    pub fn with_stream_factory<F>(mut self, f: F) -> Self
    where
        F: Fn() -> Result<Stream> + Send + Sync + 'static,
    {
        self.connector = Some(std::sync::Arc::new(f));
        self
    }

    /// Sets an optional Keychain-pinned SHA-256 fingerprint for this IMAP host.
    pub fn with_pinned_sha256(mut self, sha256: Option<String>) -> Self {
        self.pinned_sha256 = sha256;
        self
    }

    /// Ignores the capabilities set in `caps` (to exercise the fallbacks against servers that
    /// have them).
    pub fn without(mut self, caps: Caps) -> Self {
        self.without = caps;
        self
    }

    pub fn settings(&self) -> &ImapSettings {
        &self.settings
    }

    async fn open_stream(&self) -> Result<Stream> {
        if let Some(factory) = &self.connector {
            return factory();
        }
        let ep = &self.settings.imap;
        let host = ep.host.clone();
        let tcp = tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect((ep.host.as_str(), ep.port)))
            .await
            .map_err(|_| Error::Timeout(host.clone()))?
            .map_err(|source| Error::Connect { host: host.clone(), source })?;
        apply_tcp_keepalive(&tcp);
        match ep.security {
            Security::Plain => Ok(Stream::Plain(tcp)),
            Security::Tls => Ok(Stream::Tls(Box::new(tls_wrap(&host, ep.port, tcp, self.pinned_sha256.as_deref(), false).await?))),
            Security::StartTls => {
                // Read the greeting, ask for STARTTLS, then hand the socket to TLS.
                let mut client = Client::new(tcp);
                client.read_response().await.map_err(|e| Error::Imap(e.to_string()))?;
                client.run_command_and_check_ok("STARTTLS", None).await.map_err(imap_err)?;
                let tcp = client.into_inner();
                Ok(Stream::Tls(Box::new(tls_wrap(&host, ep.port, tcp, self.pinned_sha256.as_deref(), true).await?)))
            }
        }
    }

    /// Connects and logs in.
    pub async fn session(&self) -> Result<ImapSession> {
        timed(&self.settings.imap.host, async {
            let stream = self.open_stream().await?;
            let mut client = Client::new(stream);
            if self.settings.imap.security != Security::StartTls {
                // The greeting; STARTTLS already consumed it on the plain socket.
                client.read_response().await.map_err(|e| Error::Imap(e.to_string()))?;
            }
            client.login(&self.settings.username, self.password.as_str()).await.map_err(|(e, _)| match e {
                async_imap::error::Error::No(_) | async_imap::error::Error::Bad(_) => Error::Login(self.settings.username.clone()),
                other => imap_err(other),
            })
        })
        .await
    }

    fn mailbox_id(&self, remote: &str) -> MailboxId {
        MailboxId::for_remote(&self.account, remote)
    }

    /// Waits on INBOX with IDLE until the server reports a change, the keep-alive passes, or
    /// `stop` resolves. If `known_uid_next` is provided and SELECT reports a higher `UIDNEXT`,
    /// returns [`Change::MailboxChanged`] at once to close the sync-to-IDLE race window.
    pub async fn idle(&self, stop: impl std::future::Future<Output = ()> + Send, known_uid_next: Option<u32>) -> Result<Change> {
        let mut session = self.session().await?;
        let info = timed("SELECT INBOX", async { session.select("INBOX").await.map_err(imap_err) }).await?;
        if let (Some(known), Some(server_next)) = (known_uid_next, info.uid_next)
            && server_next > known
        {
            let _ = tokio::time::timeout(Duration::from_secs(2), session.logout()).await;
            return Ok(Change::MailboxChanged);
        }
        let mut handle = session.idle();
        if let Err(e) = handle.init().await {
            if is_idle_timeout_or_drop(&e) {
                return Ok(Change::Timeout);
            }
            return Err(imap_err(e));
        }
        let (wait, interrupt) = handle.wait_with_timeout(IDLE_KEEPALIVE);
        tokio::pin!(stop);
        let mut stopped = false;
        let mut dropped = false;
        let res = tokio::select! {
            r = wait => match r {
                Ok(resp) => resp,
                Err(e) if is_idle_timeout_or_drop(&e) => {
                    dropped = true;
                    async_imap::extensions::idle::IdleResponse::Timeout
                }
                Err(e) => return Err(imap_err(e)),
            },
            () = &mut stop => {
                stopped = true;
                drop(interrupt);
                async_imap::extensions::idle::IdleResponse::ManualInterrupt
            }
        };
        let change = if stopped {
            Change::Stopped
        } else {
            match res {
                async_imap::extensions::idle::IdleResponse::NewData(data) => {
                    if matches!(data.parsed(), async_imap::imap_proto::Response::Data { status: async_imap::imap_proto::Status::Bye, .. }) {
                        dropped = true;
                        Change::Timeout
                    } else {
                        Change::MailboxChanged
                    }
                }
                async_imap::extensions::idle::IdleResponse::Timeout => Change::Timeout,
                // `async-imap` also yields `ManualInterrupt` when the server closes the stream
                // silently (EOF); since `stop` did not fire, treat it as a normal IDLE reconnect.
                async_imap::extensions::idle::IdleResponse::ManualInterrupt => {
                    dropped = true;
                    Change::Timeout
                }
            }
        };
        let cleanup_timeout = if stopped { Duration::from_millis(500) } else { Duration::from_secs(5) };
        if !dropped && let Ok(Ok(mut s)) = tokio::time::timeout(cleanup_timeout, handle.done()).await {
            let _ = tokio::time::timeout(cleanup_timeout, s.logout()).await;
        }
        Ok(change)
    }

    /// Appends a raw message to a mailbox (used for Sent copies and by tests to seed mail).
    pub async fn append(&self, mailbox: &str, raw: &[u8], seen: bool) -> Result<()> {
        let mut s = self.session().await?;
        timed("APPEND", async { s.append(mailbox, if seen { Some("(\\Seen)") } else { None }, None, raw).await.map_err(imap_err) }).await?;
        let _ = s.logout().await;
        Ok(())
    }

    /// Sets or clears `\Seen` on the server.
    pub async fn set_seen(&self, msg: &MessageMeta, seen: bool) -> Result<()> {
        let mut s = self.session().await?;
        let remote = remote_name(&msg.mailbox, &self.account);
        timed("STORE", async {
            s.select(&remote).await.map_err(imap_err)?;
            let q = if seen { "+FLAGS.SILENT (\\Seen)" } else { "-FLAGS.SILENT (\\Seen)" };
            let st = s.uid_store(msg.uid.to_string(), q).await.map_err(imap_err)?;
            let _: Vec<_> = st.try_collect().await.map_err(imap_err)?;
            Ok(())
        })
        .await?;
        let _ = s.logout().await;
        Ok(())
    }
}

/// The remote name back from a mailbox id (`<account>/<remote>`).
fn remote_name(id: &MailboxId, account: &AccountId) -> String {
    id.as_str().strip_prefix(account.as_str()).and_then(|s| s.strip_prefix('/')).unwrap_or(id.as_str()).to_owned()
}

pub(crate) async fn tls_wrap(
    host: &str,
    port: u16,
    tcp: TcpStream,
    pinned_sha256: Option<&str>,
    starttls: bool,
) -> Result<TlsStream<TcpStream>> {
    let connector = native_tls::TlsConnector::builder()
        .min_protocol_version(Some(native_tls::Protocol::Tlsv12))
        .build()
        .map_err(|e| Error::Tls { host: host.to_owned(), detail: e.to_string() })?;
    match tokio_native_tls::TlsConnector::from(connector).connect(host, tcp).await {
        Ok(stream) => {
            if let Some(expected) = pinned_sha256
                && let Ok(Some(cert)) = stream.get_ref().peer_certificate()
                && let Ok(der) = cert.to_der()
            {
                crate::tls::verify_peer_der(host, port, &der, Some(expected), true)?;
            }
            Ok(stream)
        }
        Err(first_err) => {
            // Reconnect once purely to read the peer's DER certificate for SHA-256 verification.
            // Never sends IMAP LOGIN or credentials unless the presented SHA-256 matches the Keychain pin.
            let probe_tcp = tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect((host, port)))
                .await
                .map_err(|_| Error::Tls { host: host.to_owned(), detail: first_err.to_string() })?
                .map_err(|_| Error::Tls { host: host.to_owned(), detail: first_err.to_string() })?;
            let probe_tcp = if starttls {
                let mut client = Client::new(probe_tcp);
                client.read_response().await.map_err(|_| Error::Tls { host: host.to_owned(), detail: first_err.to_string() })?;
                client
                    .run_command_and_check_ok("STARTTLS", None)
                    .await
                    .map_err(|_| Error::Tls { host: host.to_owned(), detail: first_err.to_string() })?;
                client.into_inner()
            } else {
                probe_tcp
            };
            let probe_conn = native_tls::TlsConnector::builder()
                .min_protocol_version(Some(native_tls::Protocol::Tlsv12))
                .danger_accept_invalid_certs(true)
                .build()
                .map_err(|_| Error::Tls { host: host.to_owned(), detail: first_err.to_string() })?;
            let probe_stream = tokio_native_tls::TlsConnector::from(probe_conn)
                .connect(host, probe_tcp)
                .await
                .map_err(|_| Error::Tls { host: host.to_owned(), detail: first_err.to_string() })?;
            let der = probe_stream
                .get_ref()
                .peer_certificate()
                .ok()
                .flatten()
                .and_then(|c| c.to_der().ok())
                .ok_or_else(|| Error::Tls { host: host.to_owned(), detail: first_err.to_string() })?;
            crate::tls::verify_peer_der(host, port, &der, pinned_sha256, false)?;
            Ok(probe_stream)
        }
    }
}

/// Maps LIST attributes (RFC 6154 SPECIAL-USE) and common names to a role.
pub fn role_of(name: &str, attrs: &[NameAttribute<'_>]) -> MailboxRole {
    if name.eq_ignore_ascii_case("INBOX") {
        return MailboxRole::Inbox;
    }
    for a in attrs {
        match a {
            NameAttribute::Sent => return MailboxRole::Sent,
            NameAttribute::Drafts => return MailboxRole::Drafts,
            NameAttribute::Archive => return MailboxRole::Archive,
            NameAttribute::Junk => return MailboxRole::Junk,
            NameAttribute::Trash => return MailboxRole::Trash,
            NameAttribute::All => return MailboxRole::All,
            NameAttribute::Flagged => return MailboxRole::Flagged,
            _ => {}
        }
    }
    let leaf = name.rsplit(['/', '.']).next().unwrap_or(name).to_ascii_lowercase();
    match leaf.as_str() {
        "sent" | "sent messages" | "sent items" | "sent mail" => MailboxRole::Sent,
        "drafts" | "draft" => MailboxRole::Drafts,
        "archive" | "archives" => MailboxRole::Archive,
        "junk" | "spam" | "junk e-mail" | "bulk mail" => MailboxRole::Junk,
        "trash" | "deleted messages" | "deleted items" | "bin" => MailboxRole::Trash,
        _ => MailboxRole::Other,
    }
}

fn flags_of(f: &Fetch) -> Flags {
    use async_imap::types::Flag;
    let mut out = Flags::default();
    for flag in f.flags() {
        match flag {
            Flag::Seen => out.seen = true,
            Flag::Flagged => out.flagged = true,
            Flag::Answered => out.answered = true,
            Flag::Draft => out.draft = true,
            Flag::Deleted => out.deleted = true,
            _ => {}
        }
    }
    out
}

#[async_trait]
impl Provider for ImapProvider {
    async fn verify(&self) -> Result<()> {
        let mut s = self.session().await?;
        let _ = s.logout().await;
        Ok(())
    }

    async fn list_mailboxes(&self) -> Result<Vec<Mailbox>> {
        let mut s = self.session().await?;
        let names = timed("LIST", async {
            let stream = s.list(Some(""), Some("*")).await.map_err(imap_err)?;
            stream.try_collect::<Vec<_>>().await.map_err(imap_err)
        })
        .await?;
        let mut out = Vec::new();
        for n in &names {
            if n.attributes().iter().any(|a| matches!(a, NameAttribute::NoSelect)) {
                continue;
            }
            let remote = n.name().to_owned();
            let leaf = n.delimiter().and_then(|d| remote.rsplit(d).next()).unwrap_or(&remote).to_owned();
            let role = role_of(&remote, n.attributes());
            out.push(Mailbox {
                id: self.mailbox_id(&remote),
                account: self.account.clone(),
                name: if role == MailboxRole::Inbox { "Inbox".into() } else { leaf },
                remote_name: remote,
                role,
                uid_validity: None,
                unread: 0,
                total: 0,
            });
        }
        let _ = s.logout().await;
        Ok(out)
    }

    async fn fetch_recent(&self, mailbox: &Mailbox, limit: u32) -> Result<FetchBatch> {
        let mut s = self.session().await?;
        let batch = timed("FETCH", async {
            let info = s.examine(&mailbox.remote_name).await.map_err(imap_err)?;
            let mut batch = FetchBatch { uid_validity: info.uid_validity, uid_next: info.uid_next, ..FetchBatch::default() };
            if info.exists == 0 || limit == 0 {
                return Ok(batch);
            }
            let first = info.exists.saturating_sub(limit.saturating_sub(1)).max(1);
            let h = self.headers(&mut s, mailbox, info.uid_validity.unwrap_or(0), &format!("{first}:*"), false).await?;
            batch.present_uids = h.uids;
            batch.messages = h.messages;
            batch.bodies = h.bodies;
            batch.attachments = h.attachments;
            batch.auth_results = h.auth_results;
            Ok(batch)
        })
        .await?;
        let _ = s.logout().await;
        Ok(batch)
    }

    async fn sync_deltas(&self, reqs: &[crate::DeltaRequest], window: u32) -> Result<Vec<crate::Delta>> {
        let mut s = self.session().await?;
        let caps = self.caps(&mut s).await.unwrap_or_default();
        if caps.qresync {
            timed("ENABLE", async { s.run_command_and_check_ok("ENABLE QRESYNC").await.map_err(imap_err) }).await?;
        }
        let mut out = Vec::with_capacity(reqs.len());
        for r in reqs {
            out.push(timed("sync", self.delta(&mut s, caps, r, window)).await?);
        }
        let _ = s.logout().await;
        Ok(out)
    }

    async fn backfill(&self, req: &crate::DeltaRequest, batch: u32) -> Result<crate::Delta> {
        let (mailbox, below) = (&req.mailbox, req.lowest_uid);
        let mut s = self.session().await?;
        let d = timed("backfill", async {
            let info = s.examine(&mailbox.remote_name).await.map_err(imap_err)?;
            let uidv = info.uid_validity.unwrap_or(0);
            let mut d = crate::Delta { server_total: Some(info.exists), ..crate::Delta::default() };
            let Some(below) = below.filter(|b| *b > 1) else {
                d.backfill_done = Some(true);
                return Ok(d);
            };
            let mut older: Vec<u32> =
                s.uid_search(format!("UID 1:{}", below - 1)).await.map_err(imap_err)?.into_iter().filter(|u| *u < below).collect();
            older.sort_unstable();
            if older.len() <= batch as usize {
                d.backfill_done = Some(true);
            }
            let take: Vec<String> = older.iter().rev().take(batch as usize).map(u32::to_string).collect();
            if !take.is_empty() {
                let h = self.headers(&mut s, mailbox, uidv, &take.join(","), true).await?;
                d.messages = h.messages;
                d.bodies = h.bodies;
                d.attachments = h.attachments;
                d.auth_results = h.auth_results;
            }
            d.backfill_done.get_or_insert(false);
            Ok(d)
        })
        .await?;
        let _ = s.logout().await;
        Ok(d)
    }

    async fn fetch_raw(&self, msg: &MessageMeta) -> Result<Vec<u8>> {
        let mut s = self.session().await?;
        let remote = remote_name(&msg.mailbox, &self.account);
        let raw = timed("FETCH BODY", async {
            s.examine(&remote).await.map_err(imap_err)?;
            let fetches: Vec<Fetch> =
                s.uid_fetch(msg.uid.to_string(), "(UID BODY.PEEK[])").await.map_err(imap_err)?.try_collect().await.map_err(imap_err)?;
            fetches.iter().find_map(|f| f.body().map(<[u8]>::to_vec)).ok_or_else(|| Error::Imap(format!("message {} is gone", msg.uid)))
        })
        .await?;
        let _ = s.logout().await;
        Ok(raw)
    }

    async fn fetch_raw_batch(&self, msgs: &[MessageMeta], max_bytes: usize, max_total_bytes: u64) -> crate::PrefetchBatch {
        let mut batch = crate::PrefetchBatch::default();
        if msgs.is_empty() || max_total_bytes == 0 {
            return batch;
        }
        let mut groups: Vec<(String, Vec<&MessageMeta>)> = Vec::new();
        for msg in msgs {
            if msg.uid == 0 {
                continue;
            }
            if msg.size > 0 && msg.size as usize > max_bytes {
                batch.oversized.push((msg.id.clone(), msg.size));
                continue;
            }
            let remote = remote_name(&msg.mailbox, &self.account);
            if let Some((_, list)) = groups.iter_mut().find(|(r, _)| r == &remote) {
                list.push(msg);
            } else {
                groups.push((remote, vec![msg]));
            }
        }
        if groups.is_empty() {
            return batch;
        }
        let Ok(mut s) = self.session().await else {
            batch.stopped_early = true;
            return batch;
        };
        let mut total = 0u64;
        'outer: for (remote, group) in groups {
            if timed("EXAMINE PREFETCH", async { s.examine(&remote).await.map_err(imap_err) }).await.is_err() {
                continue;
            }
            for chunk in group.chunks(10) {
                if total >= max_total_bytes {
                    break 'outer;
                }
                let mut planned = 0u64;
                let mut wanted: Vec<&MessageMeta> = Vec::with_capacity(chunk.len());
                for m in chunk {
                    let est = u64::from(m.size);
                    if est > 0 && total.saturating_add(planned).saturating_add(est) > max_total_bytes {
                        continue;
                    }
                    planned = planned.saturating_add(est);
                    wanted.push(m);
                }
                if wanted.is_empty() {
                    continue;
                }
                let set: Vec<String> = wanted.iter().map(|m| m.uid.to_string()).collect();
                let fetches: Vec<Fetch> = match timed("PREFETCH BODY", async {
                    s.uid_fetch(set.join(","), "(UID BODY.PEEK[])").await.map_err(imap_err)?.try_collect().await.map_err(imap_err)
                })
                .await
                {
                    Ok(f) => f,
                    Err(_) => {
                        batch.stopped_early = true;
                        break 'outer;
                    }
                };
                for f in &fetches {
                    let (Some(uid), Some(raw)) = (f.uid, f.body()) else { continue };
                    let Some(m) = wanted.iter().find(|m| m.uid == uid) else { continue };
                    if raw.len() > max_bytes {
                        let recorded = (raw.len() as u64).min(u64::from(u32::MAX)) as u32;
                        batch.oversized.push((m.id.clone(), recorded));
                        continue;
                    }
                    let len = raw.len() as u64;
                    if total.saturating_add(len) > max_total_bytes {
                        continue;
                    }
                    total = total.saturating_add(len);
                    batch.fetched.push((m.id.clone(), raw.to_vec()));
                }
            }
        }
        let _ = s.logout().await;
        batch
    }

    async fn fetch_attachment(&self, msg: &MessageMeta, att: &Attachment) -> Result<Vec<u8>> {
        if let Some(section) = att.part_id.as_deref()
            && let Some(nums) = parse_section_nums(section)
        {
            let mut s = self.session().await?;
            let remote = remote_name(&msg.mailbox, &self.account);
            let fetched = timed("FETCH PART", async {
                s.examine(&remote).await.map_err(imap_err)?;
                let query = format!("(UID BODY.PEEK[{section}.MIME] BODY.PEEK[{section}])");
                let fetches: Vec<Fetch> =
                    s.uid_fetch(msg.uid.to_string(), &query).await.map_err(imap_err)?.try_collect().await.map_err(imap_err)?;
                let mime_path = SectionPath::Part(nums.clone(), Some(MessageSection::Mime));
                let body_path = SectionPath::Part(nums, None);
                for f in &fetches {
                    if let Some(body) = f.section(&body_path) {
                        let mime = f.section(&mime_path).unwrap_or(b"Content-Type: application/octet-stream\r\n\r\n");
                        let mut combined = Vec::with_capacity(mime.len() + 4 + body.len());
                        combined.extend_from_slice(mime);
                        if !combined.ends_with(b"\r\n\r\n") && !combined.ends_with(b"\n\n") {
                            combined.extend_from_slice(b"\r\n");
                        }
                        combined.extend_from_slice(body);
                        if let Some(parsed) = mail_parser::MessageParser::new().parse(&combined)
                            && let Some(part) = parsed.root().parts().next()
                        {
                            return Ok(Some(part.decoded().into_owned()));
                        }
                        return Ok(Some(body.to_vec()));
                    }
                }
                Ok::<Option<Vec<u8>>, Error>(None)
            })
            .await?;
            let _ = s.logout().await;
            if let Some(bytes) = fetched {
                return Ok(bytes);
            }
        }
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
            .ok_or_else(|| Error::Imap(format!("attachment {} not found", att.filename)))
    }

    async fn send(&self, msg: &Outgoing) -> Result<String> {
        let (id, message) = smtp::build(msg)?;
        let raw = message.formatted();
        smtp::submit(&self.settings, &self.password, message).await?;
        // The message is out; a failed Sent copy must not look like a failed send.
        if let Err(e) = self.save_sent(&raw).await {
            tracing::warn!("sent, but couldn't save to Sent: {e}");
        }
        Ok(id)
    }

    async fn apply(&self, ops: &[pm_store::Op]) -> Vec<Result<crate::Applied>> {
        if ops.is_empty() {
            return Vec::new();
        }
        let needs_boxes =
            ops.iter().any(|o| matches!(o.action, pm_core::MailAction::MoveToRole { .. } | pm_core::MailAction::CopyThenArchive { .. }));
        let boxes = if needs_boxes {
            match self.list_mailboxes().await {
                Ok(b) => b,
                Err(e) => return ops.iter().map(|_| Err(Error::Imap(e.to_string()))).collect(),
            }
        } else {
            Vec::new()
        };
        let mut s = match self.session().await {
            Ok(s) => s,
            Err(e) => {
                let msg = e.to_string();
                let transient = e.is_transient();
                return ops.iter().map(|_| Err(if transient { Error::Timeout(msg.clone()) } else { Error::Imap(msg.clone()) })).collect();
            }
        };
        let caps = self.caps(&mut s).await.unwrap_or_default();
        let mut out = Vec::with_capacity(ops.len());
        for op in ops {
            out.push(timed("apply", self.apply_one(&mut s, caps, &boxes, op)).await);
        }
        let _ = s.logout().await;
        out
    }

    async fn append_raw(&self, mailbox: &str, raw: &[u8], seen: bool) -> Result<()> {
        self.append(mailbox, raw, seen).await
    }
}

/// Headers fetched for a UID or sequence set.
struct Headers {
    messages: Vec<MessageMeta>,
    bodies: Vec<(pm_core::MessageId, Vec<u8>, String)>,
    attachments: Vec<(pm_core::MessageId, Vec<Attachment>)>,
    auth_results: Vec<(pm_core::MessageId, String)>,
    uids: Vec<u32>,
}

impl ImapProvider {
    /// Headers, flags, BODYSTRUCTURE and sizes for `set` (sequence numbers, or UIDs when `by_uid`),
    /// plus whole sources of the small ones: snippets, an instant reader and body search without
    /// partial fetches (which some servers format incorrectly).
    async fn headers(&self, s: &mut ImapSession, mailbox: &Mailbox, uid_validity: u32, set: &str, by_uid: bool) -> Result<Headers> {
        const Q: &str = "(UID FLAGS RFC822.SIZE INTERNALDATE BODYSTRUCTURE BODY.PEEK[HEADER])";
        let fetches: Vec<Fetch> = if by_uid {
            s.uid_fetch(set, Q).await.map_err(imap_err)?.try_collect().await.map_err(imap_err)?
        } else {
            s.fetch(set, Q).await.map_err(imap_err)?.try_collect().await.map_err(imap_err)?
        };
        let mut h =
            Headers { messages: Vec::new(), bodies: Vec::new(), attachments: Vec::new(), auth_results: Vec::new(), uids: Vec::new() };
        for f in &fetches {
            let Some(uid) = f.uid else { continue };
            h.uids.push(uid);
            let Some(head) = f.header() else { continue };
            let parsed_head = parse::parse(head);
            let mut m = parse::imap_meta(
                &self.account,
                &mailbox.id,
                uid_validity,
                uid,
                head,
                None,
                flags_of(f),
                f.size.unwrap_or(0),
                f.internal_date().map(|d| d.timestamp()),
            );
            if let Some(auth) = parsed_head.auth_results {
                h.auth_results.push((m.id.clone(), auth));
            }
            if let Some(bs) = f.bodystructure() {
                let atts = parse_bodystructure(&m.id, bs);
                if atts.iter().any(|a| !a.inline) {
                    m.has_attachments = true;
                }
                if !atts.is_empty() {
                    h.attachments.push((m.id.clone(), atts));
                }
            }
            h.messages.push(m);
        }
        let small: Vec<String> = h.messages.iter().filter(|m| m.size > 0 && m.size <= PREFETCH_MAX).map(|m| m.uid.to_string()).collect();
        if !small.is_empty() {
            let bodies: Vec<Fetch> =
                s.uid_fetch(small.join(","), "(UID BODY.PEEK[])").await.map_err(imap_err)?.try_collect().await.map_err(imap_err)?;
            for f in &bodies {
                let (Some(uid), Some(raw)) = (f.uid, f.body()) else { continue };
                if let Some(m) = h.messages.iter_mut().find(|m| m.uid == uid) {
                    let text = parse::body(raw).text;
                    m.snippet = pm_core::snippet_of(&text, parse::SNIPPET);
                    h.bodies.push((m.id.clone(), raw.to_vec(), text));
                }
            }
        }
        Ok(h)
    }

    /// One mailbox's delta in an open session:
    /// - no stored state, or a new UIDVALIDITY: the newest `window` from scratch;
    /// - QRESYNC: `UID FETCH … (CHANGEDSINCE m VANISHED)` gives changed flags and expunged UIDs;
    /// - CONDSTORE: `CHANGEDSINCE` for flags, a UID search of the stored window for expunges;
    /// - neither: a UID search and a FLAGS fetch of the stored window.
    ///
    /// New messages are the UIDs at or above the stored UIDNEXT, in every mode.
    async fn delta(&self, s: &mut ImapSession, caps: Caps, r: &crate::DeltaRequest, window: u32) -> Result<crate::Delta> {
        use crate::{Delta, SyncMode};
        let condstore = caps.condstore || caps.qresync;
        let info = if condstore {
            s.select_condstore(&r.mailbox.remote_name).await.map_err(imap_err)?
        } else {
            s.examine(&r.mailbox.remote_name).await.map_err(imap_err)?
        };
        let uidv = info.uid_validity.unwrap_or(0);
        let mut d = Delta {
            uid_validity: info.uid_validity,
            uid_next: info.uid_next,
            highest_modseq: info.highest_modseq,
            server_total: Some(info.exists),
            ..Delta::default()
        };
        let (Some(old_v), Some(old_next)) = (r.state.uid_validity, r.state.uid_next) else {
            return self.full(s, r, window, uidv, info.exists, d).await;
        };
        if Some(old_v) != info.uid_validity {
            return self.full(s, r, window, uidv, info.exists, d).await;
        }
        // New messages.
        if info.uid_next.is_none_or(|n| n > old_next) {
            let new: Vec<u32> =
                s.uid_search(format!("UID {old_next}:*")).await.map_err(imap_err)?.into_iter().filter(|u| *u >= old_next).collect();
            if !new.is_empty() {
                let set: Vec<String> = new.iter().map(u32::to_string).collect();
                let h = self.headers(s, &r.mailbox, uidv, &set.join(","), true).await?;
                d.messages = h.messages;
                d.bodies = h.bodies;
                d.attachments = h.attachments;
                d.auth_results = h.auth_results;
            }
        }
        let Some(lowest) = r.lowest_uid else {
            d.mode = SyncMode::Uid;
            return Ok(d);
        };
        let range = format!("{lowest}:{}", old_next.saturating_sub(1).max(lowest));
        match (caps.qresync, condstore, r.state.highest_modseq, info.highest_modseq) {
            (_, true, Some(old_m), Some(new_m)) if old_m == new_m => {
                d.mode = if caps.qresync { SyncMode::Qresync } else { SyncMode::Condstore };
            }
            (true, _, Some(old_m), Some(_)) => {
                d.mode = SyncMode::Qresync;
                while s.unsolicited_responses.try_recv().is_ok() {}
                let changed: Vec<Fetch> = s
                    .uid_fetch(&range, format!("(UID FLAGS) (CHANGEDSINCE {old_m} VANISHED)"))
                    .await
                    .map_err(imap_err)?
                    .try_collect()
                    .await
                    .map_err(imap_err)?;
                d.flags = changed.iter().filter_map(|f| Some((f.uid?, flags_of(f)))).collect();
                while let Ok(u) = s.unsolicited_responses.try_recv() {
                    if let async_imap::types::UnsolicitedResponse::Other(rd) = u
                        && let async_imap::imap_proto::Response::Vanished { uids, .. } = rd.parsed()
                    {
                        d.vanished.extend(uids.iter().flat_map(|r| r.clone()));
                    }
                }
            }
            (false, true, Some(old_m), Some(_)) => {
                d.mode = SyncMode::Condstore;
                let changed: Vec<Fetch> = s
                    .uid_fetch(&range, format!("(UID FLAGS) (CHANGEDSINCE {old_m})"))
                    .await
                    .map_err(imap_err)?
                    .try_collect()
                    .await
                    .map_err(imap_err)?;
                d.flags = changed.iter().filter_map(|f| Some((f.uid?, flags_of(f)))).collect();
                d.present = Some(self.present(s, &range, &d).await?);
            }
            _ => {
                d.mode = SyncMode::Uid;
                let all: Vec<Fetch> = s.uid_fetch(&range, "(UID FLAGS)").await.map_err(imap_err)?.try_collect().await.map_err(imap_err)?;
                d.flags = all.iter().filter_map(|f| Some((f.uid?, flags_of(f)))).collect();
                let mut present: Vec<u32> = d.flags.iter().map(|(u, _)| *u).filter(|u| *u >= lowest).collect();
                present.extend(d.messages.iter().map(|m| m.uid));
                d.present = Some(present);
            }
        }
        if condstore && d.mode != SyncMode::Uid && d.highest_modseq.is_none() {
            d.highest_modseq = r.state.highest_modseq;
        }
        Ok(d)
    }

    /// Every UID at or above the bottom of `range`, plus the new ones.
    async fn present(&self, s: &mut ImapSession, range: &str, d: &crate::Delta) -> Result<Vec<u32>> {
        let lowest: u32 = range.split(':').next().and_then(|v| v.parse().ok()).unwrap_or(1);
        let mut v: Vec<u32> = s.uid_search(format!("UID {range}")).await.map_err(imap_err)?.into_iter().filter(|u| *u >= lowest).collect();
        v.extend(d.messages.iter().map(|m| m.uid));
        Ok(v)
    }

    async fn full(
        &self,
        s: &mut ImapSession,
        r: &crate::DeltaRequest,
        window: u32,
        uidv: u32,
        exists: u32,
        mut d: crate::Delta,
    ) -> Result<crate::Delta> {
        d.mode = crate::SyncMode::Full;
        if exists == 0 || window == 0 {
            d.present = Some(Vec::new());
            d.backfill_done = Some(true);
            return Ok(d);
        }
        let first = exists.saturating_sub(window.saturating_sub(1)).max(1);
        let h = self.headers(s, &r.mailbox, uidv, &format!("{first}:*"), false).await?;
        d.present = Some(h.uids);
        d.messages = h.messages;
        d.bodies = h.bodies;
        d.attachments = h.attachments;
        d.auth_results = h.auth_results;
        d.backfill_done = Some(first == 1);
        Ok(d)
    }
}

/// Extracts incoming attachment metadata from an IMAP `BODYSTRUCTURE` tree (RFC 3501 §7.4.2).
pub fn parse_bodystructure(msg_id: &MessageId, bs: &BodyStructure<'_>) -> Vec<Attachment> {
    let mut out = Vec::new();
    walk_bodystructure(msg_id, bs, "", false, &mut out);
    out
}

fn walk_bodystructure(msg_id: &MessageId, bs: &BodyStructure<'_>, prefix: &str, in_related: bool, out: &mut Vec<Attachment>) {
    match bs {
        BodyStructure::Multipart { common, bodies, .. } => {
            let related = in_related || common.ty.subtype.eq_ignore_ascii_case("related");
            for (idx, child) in bodies.iter().enumerate() {
                let part_num = if prefix.is_empty() { format!("{}", idx + 1) } else { format!("{prefix}.{}", idx + 1) };
                walk_bodystructure(msg_id, child, &part_num, related, out);
            }
        }
        BodyStructure::Basic { common, other, .. } | BodyStructure::Text { common, other, .. } => {
            let section = if prefix.is_empty() { "1".to_owned() } else { prefix.to_owned() };
            if let Some(att) = attachment_from_part(msg_id, &section, common, other, in_related) {
                out.push(att);
            }
        }
        BodyStructure::Message { common, other, body, .. } => {
            let section = if prefix.is_empty() { "1".to_owned() } else { prefix.to_owned() };
            if let Some(att) = attachment_from_part(msg_id, &section, common, other, in_related) {
                out.push(att);
            } else {
                walk_bodystructure(msg_id, body, &section, in_related, out);
            }
        }
    }
}

fn attachment_from_part(
    msg_id: &MessageId,
    section: &str,
    common: &BodyContentCommon<'_>,
    other: &BodyContentSinglePart<'_>,
    in_related: bool,
) -> Option<Attachment> {
    let ty = common.ty.ty.to_ascii_lowercase();
    let sub = common.ty.subtype.to_ascii_lowercase();
    let content_type = format!("{ty}/{sub}");
    let disp_ty = common.disposition.as_ref().map(|d| d.ty.to_ascii_lowercase());
    let disp_filename = common
        .disposition
        .as_ref()
        .and_then(|d| d.params.as_ref())
        .and_then(|ps| ps.iter().find(|(k, _)| k.eq_ignore_ascii_case("filename")).map(|(_, v)| v.to_string()));
    let ct_name =
        common.ty.params.as_ref().and_then(|ps| ps.iter().find(|(k, _)| k.eq_ignore_ascii_case("name")).map(|(_, v)| v.to_string()));
    let filename = disp_filename.or(ct_name);
    let content_id = other.id.as_deref().map(parse::bare_id).filter(|s| !s.is_empty());

    let is_plain_or_html = ty == "text" && matches!(sub.as_str(), "plain" | "html");
    let explicit_attachment = disp_ty.as_deref() == Some("attachment");
    let explicit_inline = disp_ty.as_deref() == Some("inline");
    let is_calendar = content_type == "text/calendar" || content_type == "application/ics";
    if is_plain_or_html && !explicit_attachment && filename.is_none() {
        return None;
    }
    if !explicit_attachment && !explicit_inline && !is_calendar && filename.is_none() && content_id.is_none() && ty == "text" {
        return None;
    }

    let inline = !explicit_attachment && (explicit_inline || (in_related && content_id.is_some()));
    let decoded_size = match other.transfer_encoding {
        ContentEncoding::Base64 => (u64::from(other.octets) * 3) / 4,
        _ => u64::from(other.octets),
    };
    let name = filename.unwrap_or_else(|| if is_calendar { "invite.ics".into() } else { format!("part-{section}.{sub}") });
    Some(Attachment {
        id: section.to_owned(),
        message: msg_id.clone(),
        filename: name,
        content_type,
        size: decoded_size,
        content_id,
        inline,
        part_id: Some(section.to_owned()),
    })
}

fn parse_section_nums(section: &str) -> Option<Vec<u32>> {
    let nums: std::result::Result<Vec<u32>, _> = section.split('.').map(str::parse::<u32>).collect();
    nums.ok().filter(|v| !v.is_empty())
}

/// What the server can do, from CAPABILITY.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Caps {
    pub mv: bool,
    pub uidplus: bool,
    pub condstore: bool,
    pub qresync: bool,
}

impl Caps {
    pub fn parse(c: &async_imap::types::Capabilities) -> Self {
        Self { mv: c.has_str("MOVE"), uidplus: c.has_str("UIDPLUS"), condstore: c.has_str("CONDSTORE"), qresync: c.has_str("QRESYNC") }
    }
}

impl ImapProvider {
    pub async fn caps(&self, s: &mut ImapSession) -> Result<Caps> {
        let c = timed("CAPABILITY", async { s.capabilities().await.map(|c| Caps::parse(&c)).map_err(imap_err) }).await?;
        let w = self.without;
        Ok(Caps {
            mv: c.mv && !w.mv,
            uidplus: c.uidplus && !w.uidplus,
            condstore: c.condstore && !w.condstore,
            qresync: c.qresync && !w.qresync,
        })
    }

    /// Runs one op in an open session.
    async fn apply_one(&self, s: &mut ImapSession, caps: Caps, boxes: &[Mailbox], op: &pm_store::Op) -> Result<crate::Applied> {
        use pm_core::MailAction as A;
        let dest_of = |role: MailboxRole| boxes.iter().find(|m| m.role == role).map(|m| m.remote_name.clone());
        // Find the message: by UID where the op saw it, else by Message-ID (after a move).
        s.select(&op.remote_name).await.map_err(imap_err)?;
        let uid = if op.uid > 0 {
            let found = s.uid_search(format!("UID {}", op.uid)).await.map_err(imap_err)?;
            found.contains(&op.uid).then_some(op.uid)
        } else {
            None
        };
        let uid = match uid {
            Some(u) => Some(u),
            None => match &op.header_id {
                Some(h) if !h.contains(['"', '\\', '\r', '\n']) => {
                    s.uid_search(format!("HEADER Message-ID \"{h}\"")).await.map_err(imap_err)?.into_iter().max()
                }
                _ => None,
            },
        };
        let Some(uid) = uid else { return Ok(crate::Applied::Gone) };
        let set = uid.to_string();
        match &op.action {
            A::Seen { on } | A::Flagged { on } => {
                let flag = if matches!(op.action, A::Seen { .. }) { "\\Seen" } else { "\\Flagged" };
                let q = format!("{}FLAGS.SILENT ({flag})", if *on { "+" } else { "-" });
                let st = s.uid_store(&set, q).await.map_err(imap_err)?;
                let _: Vec<_> = st.try_collect().await.map_err(imap_err)?;
                Ok(crate::Applied::Done(None))
            }
            A::MoveToRole { .. } | A::MoveTo { .. } | A::Restore { .. } | A::CopyThenArchive { .. } => {
                let dest = match &op.action {
                    A::MoveToRole { role } => match dest_of(*role) {
                        Some(d) => d,
                        // No Archive or Trash folder: create one (as Apple Mail and Thunderbird do).
                        None if matches!(role, MailboxRole::Archive | MailboxRole::Trash) => {
                            let name = if *role == MailboxRole::Archive { "Archive" } else { "Trash" };
                            s.create(name).await.map_err(imap_err)?;
                            name.to_owned()
                        }
                        None => return Err(Error::Imap(format!("this account has no {} folder", role.as_str()))),
                    },
                    A::CopyThenArchive { .. } => match dest_of(MailboxRole::Archive) {
                        Some(d) => d,
                        None => {
                            s.create("Archive").await.map_err(imap_err)?;
                            "Archive".to_owned()
                        }
                    },
                    A::MoveTo { mailbox } | A::Restore { to: mailbox } => remote_name(mailbox, &self.account),
                    _ => unreachable!(),
                };
                if dest == op.remote_name {
                    return Ok(crate::Applied::Done(Some(dest)));
                }
                if caps.mv {
                    s.uid_mv(&set, &dest).await.map_err(imap_err)?;
                } else {
                    s.uid_copy(&set, &dest).await.map_err(imap_err)?;
                    self.delete_uid(s, caps, &set).await?;
                }
                Ok(crate::Applied::Done(Some(dest)))
            }
            A::Expunge => {
                self.delete_uid(s, caps, &set).await?;
                Ok(crate::Applied::Done(None))
            }
        }
    }

    /// `\Deleted` + expunge of one UID. Without UIDPLUS a plain EXPUNGE would also remove other
    /// clients' `\Deleted` messages, so it only runs when nothing else in the folder is marked.
    async fn delete_uid(&self, s: &mut ImapSession, caps: Caps, set: &str) -> Result<()> {
        let st = s.uid_store(set, "+FLAGS.SILENT (\\Deleted)").await.map_err(imap_err)?;
        let _: Vec<_> = st.try_collect().await.map_err(imap_err)?;
        if caps.uidplus {
            let st = s.uid_expunge(set).await.map_err(imap_err)?;
            let _: Vec<_> = st.try_collect().await.map_err(imap_err)?;
        } else {
            let others = s.uid_search("DELETED").await.map_err(imap_err)?;
            if others.iter().all(|u| u.to_string() == set) {
                let st = s.expunge().await.map_err(imap_err)?;
                let _: Vec<_> = st.try_collect().await.map_err(imap_err)?;
            }
        }
        Ok(())
    }
}

impl ImapProvider {
    /// Appends a sent message to the account's Sent folder (`\Seen`), creating `Sent` when the
    /// server has no folder with that role.
    pub async fn save_sent(&self, raw: &[u8]) -> Result<String> {
        let boxes = self.list_mailboxes().await?;
        let name = match boxes.iter().find(|m| m.role == MailboxRole::Sent) {
            Some(m) => m.remote_name.clone(),
            None => {
                let mut s = self.session().await?;
                timed("CREATE", async { s.create("Sent").await.map_err(imap_err) }).await?;
                let _ = s.logout().await;
                "Sent".to_owned()
            }
        };
        self.append(&name, raw, true).await?;
        Ok(name)
    }
}

/// SMTP submission with lettre.
pub mod smtp {
    use lettre::message::{Attachment, Mailbox as LMailbox, MultiPart, SinglePart, header::ContentType};
    use lettre::transport::smtp::authentication::Credentials;
    use lettre::transport::smtp::client::{Tls, TlsParameters};
    use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};
    use pm_core::{Address, ImapSettings, Security};

    use crate::{Error, Outgoing, Result};

    fn mailbox(a: &Address) -> Result<LMailbox> {
        let email = a.email.parse().map_err(|e| Error::Smtp(format!("bad address {}: {e}", a.email)))?;
        Ok(LMailbox::new(a.name.clone(), email))
    }

    /// Builds the RFC 5322 message: returns (Message-ID without brackets, message).
    pub fn build(msg: &Outgoing) -> Result<(String, Message)> {
        let domain = msg.from.email.rsplit_once('@').map(|(_, d)| d).unwrap_or("penmail.invalid");
        let id = format!("{}@{domain}", pm_crypto::random_token(18)?);
        let mut b =
            Message::builder().from(mailbox(&msg.from)?).subject(msg.subject.clone()).message_id(Some(format!("<{id}>"))).date_now();
        for a in &msg.to {
            b = b.to(mailbox(a)?);
        }
        for a in &msg.cc {
            b = b.cc(mailbox(a)?);
        }
        for a in &msg.bcc {
            b = b.bcc(mailbox(a)?);
        }
        if let Some(irt) = &msg.in_reply_to {
            b = b.in_reply_to(format!("<{irt}>"));
        }
        if !msg.references.is_empty() {
            b = b.references(msg.references.iter().map(|r| format!("<{r}>")).collect::<Vec<_>>().join(" "));
        }
        let m = match (&msg.html, msg.attachments.is_empty()) {
            (None, true) => b.header(ContentType::TEXT_PLAIN).body(msg.text.clone()),
            (Some(html), true) => b.multipart(MultiPart::alternative_plain_html(msg.text.clone(), html.clone())),
            (html_opt, false) => {
                let mut mixed = match html_opt {
                    Some(html) => MultiPart::mixed().multipart(MultiPart::alternative_plain_html(msg.text.clone(), html.clone())),
                    None => MultiPart::mixed().singlepart(SinglePart::plain(msg.text.clone())),
                };
                for att in &msg.attachments {
                    let ct = att
                        .content_type
                        .parse::<ContentType>()
                        .unwrap_or(ContentType::parse("application/octet-stream").unwrap_or(ContentType::TEXT_PLAIN));
                    mixed = mixed.singlepart(Attachment::new(att.filename.clone()).body(att.data.clone(), ct));
                }
                b.multipart(mixed)
            }
        }
        .map_err(|e| Error::Smtp(e.to_string()))?;
        Ok((id, m))
    }

    pub async fn send(settings: &ImapSettings, password: &str, msg: &Outgoing) -> Result<String> {
        let (id, message) = build(msg)?;
        submit(settings, password, message).await?;
        Ok(id)
    }

    /// Tests SMTP connection and authentication without sending a message.
    pub async fn test_connection(settings: &ImapSettings, password: &str) -> Result<()> {
        let ep = &settings.smtp;
        let tls = |host: &str| TlsParameters::new(host.to_owned()).map_err(|e| Error::Tls { host: host.to_owned(), detail: e.to_string() });
        let tls = match ep.security {
            Security::Tls => Tls::Wrapper(tls(&ep.host)?),
            Security::StartTls => Tls::Required(tls(&ep.host)?),
            Security::Plain => Tls::None,
        };
        let transport: AsyncSmtpTransport<Tokio1Executor> = AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(ep.host.clone())
            .port(ep.port)
            .tls(tls)
            .credentials(Credentials::new(settings.username.clone(), password.to_owned()))
            .timeout(Some(std::time::Duration::from_secs(15)))
            .build();
        let ok = transport.test_connection().await.map_err(|e| Error::Smtp(e.to_string()))?;
        if ok { Ok(()) } else { Err(Error::Smtp("server closed connection".into())) }
    }

    /// Submits a built message over SMTP.
    pub async fn submit(settings: &ImapSettings, password: &str, message: Message) -> Result<()> {
        let ep = &settings.smtp;
        let tls = |host: &str| TlsParameters::new(host.to_owned()).map_err(|e| Error::Tls { host: host.to_owned(), detail: e.to_string() });
        let tls = match ep.security {
            Security::Tls => Tls::Wrapper(tls(&ep.host)?),
            Security::StartTls => Tls::Required(tls(&ep.host)?),
            Security::Plain => Tls::None,
        };
        let transport: AsyncSmtpTransport<Tokio1Executor> = AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(ep.host.clone())
            .port(ep.port)
            .tls(tls)
            .credentials(Credentials::new(settings.username.clone(), password.to_owned()))
            .timeout(Some(std::time::Duration::from_secs(60)))
            .build();
        transport.send(message).await.map_err(|e| {
            let msg = e.to_string();
            let lc = msg.to_ascii_lowercase();
            let code = e.status().map(|c| {
                let s = c.severity as u16;
                let cat = c.category as u16;
                let det = c.detail as u16;
                s * 100 + cat * 10 + det
            });
            if code == Some(535) || lc.contains("535") || lc.contains("5.7.8") || lc.contains("authentication") {
                Error::SmtpAuth { host: ep.host.clone(), port: ep.port, code: code.or(Some(535)), response: msg }
            } else if e.is_timeout() || lc.contains("timed out") || lc.contains("timeout") {
                Error::Timeout(ep.host.clone())
            } else {
                Error::Smtp(msg)
            }
        })?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use pm_core::Address;

    #[test]
    fn roles_from_attributes_and_names() {
        assert_eq!(role_of("INBOX", &[]), MailboxRole::Inbox);
        assert_eq!(role_of("Whatever", &[NameAttribute::Sent]), MailboxRole::Sent);
        assert_eq!(role_of("[Gmail]/Spam", &[]), MailboxRole::Junk);
        assert_eq!(role_of("INBOX.Deleted Messages", &[]), MailboxRole::Trash);
        assert_eq!(role_of("Projects/Fernhill", &[]), MailboxRole::Other);
    }

    #[test]
    fn remote_names_round_trip() {
        let a = AccountId::new("acc");
        assert_eq!(remote_name(&MailboxId::for_remote(&a, "Archive/2026"), &a), "Archive/2026");
    }

    #[test]
    fn builds_a_reply() {
        let out = Outgoing {
            from: Address::new(Some("Fernhill Support"), "support@fernhill.example"),
            to: vec![Address::new(Some("Mira Santos"), "mira@lakeside.example")],
            cc: vec![],
            bcc: vec![Address::new(None, "audit@fernhill.example")],
            subject: "Re: Can't export report to PDF".into(),
            text: "Restarted the job.".into(),
            html: None,
            attachments: vec![],
            in_reply_to: Some("m2@lakeside.example".into()),
            references: vec!["m1@lakeside.example".into(), "m2@lakeside.example".into()],
            send_at: None,
        };
        let (id, m) = smtp::build(&out).unwrap();
        assert!(id.ends_with("@fernhill.example"));
        let raw = String::from_utf8(m.formatted()).unwrap();
        assert!(raw.contains("In-Reply-To: <m2@lakeside.example>"));
        assert!(raw.contains("References: <m1@lakeside.example> <m2@lakeside.example>"));
        assert!(!raw.contains("audit@"), "Bcc must not appear in the headers");
        assert_eq!(m.envelope().to().len(), 2);
    }

    #[test]
    fn builds_multipart_markdown_and_attachment_message() {
        let out = Outgoing {
            from: Address::new(Some("Harbor"), "hello@harbor.example"),
            to: vec![Address::new(Some("Jordan Lee"), "jordan@brightwater.example")],
            cc: vec![],
            bcc: vec![],
            subject: "Release notes".into(),
            text: "## Ready\n\nAll green.".into(),
            html: Some("<html><body><h2>Ready</h2><p>All green.</p></body></html>".into()),
            attachments: vec![pm_core::OutgoingAttachment {
                filename: "checklist.pdf".into(),
                content_type: "application/pdf".into(),
                data: b"%PDF-1.7 test".to_vec(),
            }],
            in_reply_to: None,
            references: vec![],
            send_at: None,
        };
        let (_, m) = smtp::build(&out).unwrap();
        let raw = String::from_utf8(m.formatted()).unwrap();
        assert!(raw.contains("multipart/mixed"));
        assert!(raw.contains("multipart/alternative"));
        assert!(raw.contains("text/html"));
        assert!(raw.contains("checklist.pdf"));
    }

    #[test]
    fn debug_hides_the_password() {
        let p = ImapProvider::new(AccountId::new("a"), ImapSettings::guess("a@b.example").unwrap(), "hunter2".into());
        assert!(!format!("{p:?}").contains("hunter2"));
    }

    #[test]
    fn parses_bodystructure_attachments_and_inline_parts() {
        use async_imap::imap_proto::{ContentDisposition, ContentType};
        use std::borrow::Cow;

        let text = BodyStructure::Text {
            common: BodyContentCommon {
                ty: ContentType { ty: Cow::Borrowed("TEXT"), subtype: Cow::Borrowed("PLAIN"), params: None },
                disposition: None,
                language: None,
                location: None,
            },
            other: BodyContentSinglePart {
                id: None,
                md5: None,
                octets: 200,
                description: None,
                transfer_encoding: ContentEncoding::SevenBit,
            },
            lines: 5,
            extension: None,
        };
        let inline_png = BodyStructure::Basic {
            common: BodyContentCommon {
                ty: ContentType {
                    ty: Cow::Borrowed("IMAGE"),
                    subtype: Cow::Borrowed("PNG"),
                    params: Some(vec![(Cow::Borrowed("name"), Cow::Borrowed("role-matrix.png"))]),
                },
                disposition: Some(ContentDisposition {
                    ty: Cow::Borrowed("INLINE"),
                    params: Some(vec![(Cow::Borrowed("filename"), Cow::Borrowed("role-matrix.png"))]),
                }),
                language: None,
                location: None,
            },
            other: BodyContentSinglePart {
                id: Some(Cow::Borrowed("<img1@brightwater.example>")),
                md5: None,
                octets: 245_760,
                description: None,
                transfer_encoding: ContentEncoding::Base64,
            },
            extension: None,
        };
        let pdf = BodyStructure::Basic {
            common: BodyContentCommon {
                ty: ContentType { ty: Cow::Borrowed("APPLICATION"), subtype: Cow::Borrowed("PDF"), params: None },
                disposition: Some(ContentDisposition {
                    ty: Cow::Borrowed("ATTACHMENT"),
                    params: Some(vec![(Cow::Borrowed("filename"), Cow::Borrowed("Brightwater-MSA-2027-v3.pdf"))]),
                }),
                language: None,
                location: None,
            },
            other: BodyContentSinglePart {
                id: None,
                md5: None,
                octets: 2_000_000,
                description: None,
                transfer_encoding: ContentEncoding::Base64,
            },
            extension: None,
        };
        let root = BodyStructure::Multipart {
            common: BodyContentCommon {
                ty: ContentType { ty: Cow::Borrowed("MULTIPART"), subtype: Cow::Borrowed("MIXED"), params: None },
                disposition: None,
                language: None,
                location: None,
            },
            bodies: vec![
                BodyStructure::Multipart {
                    common: BodyContentCommon {
                        ty: ContentType { ty: Cow::Borrowed("MULTIPART"), subtype: Cow::Borrowed("RELATED"), params: None },
                        disposition: None,
                        language: None,
                        location: None,
                    },
                    bodies: vec![text, inline_png],
                    extension: None,
                },
                pdf,
            ],
            extension: None,
        };
        let atts = parse_bodystructure(&MessageId::new("m1"), &root);
        assert_eq!(atts.len(), 2);
        assert_eq!(atts[0].filename, "role-matrix.png");
        assert_eq!(atts[0].part_id.as_deref(), Some("1.2"));
        assert!(atts[0].inline);
        assert_eq!(atts[0].content_id.as_deref(), Some("img1@brightwater.example"));
        assert_eq!(atts[0].size, 184_320);
        assert_eq!(atts[1].filename, "Brightwater-MSA-2027-v3.pdf");
        assert_eq!(atts[1].part_id.as_deref(), Some("2"));
        assert!(!atts[1].inline);
        assert_eq!(atts[1].size, 1_500_000);
    }

    #[tokio::test]
    async fn idle_server_timeout_drop_returns_timeout_change_not_error() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

        let settings = ImapSettings {
            imap: pm_core::Endpoint::new("imap.northwind.example", 993, Security::Plain),
            smtp: pm_core::Endpoint::new("smtp.northwind.example", 465, Security::Plain),
            username: "alex@northwind.example".into(),
        };
        let provider = ImapProvider::new(AccountId::new("acc-idle"), settings, "pw".into()).with_stream_factory(|| {
            let (client, server) = tokio::io::duplex(4096);
            tokio::spawn(async move {
                let (r, mut w) = tokio::io::split(server);
                let mut lines = BufReader::new(r).lines();
                let _ = w.write_all(b"* OK fake IMAP ready\r\n").await;
                while let Ok(Some(line)) = lines.next_line().await {
                    let mut parts = line.split_whitespace();
                    let tag = parts.next().unwrap_or("");
                    let cmd = parts.next().unwrap_or("").to_ascii_uppercase();
                    match cmd.as_str() {
                        "LOGIN" => {
                            let _ = w.write_all(format!("{tag} OK LOGIN completed\r\n").as_bytes()).await;
                        }
                        "SELECT" => {
                            let _ = w.write_all(b"* 1 EXISTS\r\n* FLAGS (\\Seen)\r\n").await;
                            let _ = w.write_all(format!("{tag} OK [READ-WRITE] SELECT completed\r\n").as_bytes()).await;
                        }
                        "IDLE" => {
                            let _ = w.write_all(b"+ idling\r\n").await;
                            // Simulate server autologout / NAT idle drop by closing the connection.
                            let _ = w.write_all(b"* BYE Autologout; idle for too long\r\n").await;
                            let _ = w.shutdown().await;
                            break;
                        }
                        _ => {
                            let _ = w.write_all(format!("{tag} OK\r\n").as_bytes()).await;
                        }
                    }
                }
            });
            Ok(Stream::Duplex(client))
        });

        let change = provider.idle(std::future::pending(), None).await.unwrap();
        assert_eq!(change, Change::Timeout);
    }

    #[tokio::test]
    async fn idle_silent_eof_drop_returns_timeout_change_not_error() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

        let settings = ImapSettings {
            imap: pm_core::Endpoint::new("imap.northwind.example", 993, Security::Plain),
            smtp: pm_core::Endpoint::new("smtp.northwind.example", 465, Security::Plain),
            username: "alex@northwind.example".into(),
        };
        let provider = ImapProvider::new(AccountId::new("acc-idle-eof"), settings, "pw".into()).with_stream_factory(|| {
            let (client, server) = tokio::io::duplex(4096);
            tokio::spawn(async move {
                let (r, mut w) = tokio::io::split(server);
                let mut lines = BufReader::new(r).lines();
                let _ = w.write_all(b"* OK fake IMAP ready\r\n").await;
                while let Ok(Some(line)) = lines.next_line().await {
                    let mut parts = line.split_whitespace();
                    let tag = parts.next().unwrap_or("");
                    let cmd = parts.next().unwrap_or("").to_ascii_uppercase();
                    match cmd.as_str() {
                        "LOGIN" => {
                            let _ = w.write_all(format!("{tag} OK LOGIN completed\r\n").as_bytes()).await;
                        }
                        "SELECT" => {
                            let _ = w.write_all(b"* 1 EXISTS\r\n* FLAGS (\\Seen)\r\n").await;
                            let _ = w.write_all(format!("{tag} OK [READ-WRITE] SELECT completed\r\n").as_bytes()).await;
                        }
                        "IDLE" => {
                            let _ = w.write_all(b"+ idling\r\n").await;
                            // Simulate NAT/firewall silently dropping an idle socket.
                            let _ = w.shutdown().await;
                            break;
                        }
                        _ => {
                            let _ = w.write_all(format!("{tag} OK\r\n").as_bytes()).await;
                        }
                    }
                }
            });
            Ok(Stream::Duplex(client))
        });

        let change = provider.idle(std::future::pending(), None).await.unwrap();
        assert_eq!(change, Change::Timeout);
    }

    #[test]
    fn idle_keepalive_is_ten_minutes() {
        assert_eq!(IDLE_KEEPALIVE, Duration::from_secs(10 * 60));
    }

    #[tokio::test]
    async fn idle_returns_mailbox_changed_immediately_when_uidnext_advanced() {
        let fake = crate::fake_imap::FakeImap::new();
        fake.insert_message(
            "INBOX",
            100,
            b"From: Mira <mira@lakeside.example>\r\nSubject: Hi\r\nMessage-ID: <m1@lakeside.example>\r\n\r\nBody\r\n".to_vec(),
        );
        let provider = fake.provider(AccountId::new("acc-race"), "alex@northwind.example");
        // Stored uid_next was 100, server now has uid 100 (so SELECT reports UIDNEXT 101 > 100).
        let change = provider.idle(std::future::pending(), Some(100)).await.unwrap();
        assert_eq!(change, Change::MailboxChanged);
        assert_eq!(fake.idle_count(), 0);
    }
}
