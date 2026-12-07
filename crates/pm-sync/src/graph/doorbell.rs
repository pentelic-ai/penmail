//! Exchange Online read-only IMAP IDLE doorbell for Microsoft 365 and Outlook.com.
//!
//! Opens one TLS connection to `outlook.office365.com:993`, authenticates via SASL-IR
//! `AUTHENTICATE XOAUTH2` using `https://outlook.office.com/IMAP.AccessAsUser.All`, runs
//! read-only `EXAMINE INBOX`, and holds `IDLE`. Any untagged `EXISTS`, `EXPUNGE` or `FETCH`
//! rings the account loop's coalesced channel so Microsoft Graph runs an immediate inbox delta.
//!
//! By design, this module exposes no FETCH, STORE, APPEND, COPY, MOVE or SELECT API. Every
//! network connection stays strictly between this Mac and Microsoft.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use async_imap::Client;
use async_imap::extensions::idle::IdleResponse;
use async_imap::imap_proto::{MailboxDatum, Response, Status};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot};

use crate::graph::oauth::{Resource, TokenSource};
use crate::imap::{Stream, Xoauth2Authenticator, apply_tcp_keepalive, is_idle_timeout_or_drop, tls_wrap};
use crate::{Error, Result};

/// Default Exchange Online IMAPS host (serves Microsoft 365 and Outlook.com).
pub const DEFAULT_HOST: &str = "outlook.office365.com";
/// Default Exchange Online IMAPS port.
pub const DEFAULT_PORT: u16 = 993;
/// Re-issue `IDLE` every 10 minutes on the same connection (`DONE` then `IDLE`).
pub const REIDLE_INTERVAL: Duration = Duration::from_secs(10 * 60);
/// Reconnect with a fresh bearer token 5 minutes before access-token expiry.
pub const TOKEN_REFRESH_LEAD: Duration = Duration::from_secs(5 * 60);

const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
const COMMAND_TIMEOUT: Duration = Duration::from_secs(30);

type StreamFactory = Arc<dyn Fn() -> Result<Stream> + Send + Sync>;
type WaitObserver = Arc<dyn Fn(DoorbellWaitState) + Send + Sync>;

/// Deterministic quiescence signal emitted by [`Doorbell`] for paused-time tests.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DoorbellWaitState {
    Busy,
    Parked(Option<tokio::time::Instant>),
}

/// Why the Exchange Online doorbell is unavailable for this account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnavailableReason {
    /// Organisation or mailbox has IMAP turned off (Security Defaults, CASMailbox, LOGINDISABLED).
    ImapDisabled,
    /// User has not consented to `IMAP.AccessAsUser.All`.
    NoConsent,
    /// Organisation requires an administrator to approve `IMAP.AccessAsUser.All`.
    AdminApproval,
    /// Another permanent or unclassified refusal.
    Other(String),
}

/// How [`Doorbell::run`] ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DoorbellEnd {
    /// Stopped via the caller's `stop` future (sleep, wake, path change, removal, ⌘R).
    Stopped,
    /// Access token reached its refresh lead window.
    TokenExpiring,
    /// Server `BYE`, EOF, reset, or timeout: caller reconnects with backoff and runs a gap delta.
    Dropped(String),
    /// Permanent unavailability: caller records `push_state` and falls back to I1 polling tiers.
    Unavailable(UnavailableReason),
}

/// Read-only IMAP IDLE doorbell for a single Microsoft Graph parent account.
pub struct Doorbell {
    host: String,
    port: u16,
    user: String,
    tokens: Arc<TokenSource>,
    connector: Option<StreamFactory>,
    wait_observer: Option<WaitObserver>,
}

impl std::fmt::Debug for Doorbell {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Doorbell").field("host", &self.host).field("port", &self.port).field("user", &self.user).finish_non_exhaustive()
    }
}

impl Doorbell {
    /// Creates a doorbell connecting to `outlook.office365.com:993` for `user`.
    pub fn new(user: impl Into<String>, tokens: Arc<TokenSource>) -> Self {
        Self { host: DEFAULT_HOST.into(), port: DEFAULT_PORT, user: user.into(), tokens, connector: None, wait_observer: None }
    }

    /// Overrides the IMAP host and port (useful for testing against a local server).
    pub fn with_host(mut self, host: impl Into<String>, port: u16) -> Self {
        self.host = host.into();
        self.port = port;
        self
    }

    /// Uses an in-memory stream factory instead of TCP/TLS (offline fake-IMAP tests).
    pub fn with_stream_factory<F>(mut self, factory: F) -> Self
    where
        F: Fn() -> Result<Stream> + Send + Sync + 'static,
    {
        self.connector = Some(Arc::new(factory));
        self
    }

    /// Registers a quiescence observer for deterministic paused-time tests.
    #[doc(hidden)]
    pub fn with_wait_observer<F>(mut self, observer: F) -> Self
    where
        F: Fn(DoorbellWaitState) + Send + Sync + 'static,
    {
        self.wait_observer = Some(Arc::new(observer));
        self
    }

    fn notify_wait_state(&self, state: DoorbellWaitState) {
        if let Some(obs) = &self.wait_observer {
            obs(state);
        }
    }

    async fn open_stream(&self) -> Result<Stream> {
        if let Some(factory) = &self.connector {
            return factory();
        }
        let host = self.host.clone();
        let tcp = tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect((self.host.as_str(), self.port)))
            .await
            .map_err(|_| Error::Timeout(host.clone()))?
            .map_err(|source| Error::Connect { host: host.clone(), source })?;
        apply_tcp_keepalive(&tcp);
        Ok(Stream::Tls(Box::new(tls_wrap(&host, self.port, tcp, None, false).await?)))
    }

    /// Runs the read-only doorbell until `stop` resolves, the connection drops, or IMAP is
    /// permanently unavailable. Seamless token rollover (5 min before expiry) reconnects
    /// internally with a fresh bearer token.
    pub async fn run(&self, ring: mpsc::Sender<()>, stop: impl Future<Output = ()> + Send) -> DoorbellEnd {
        self.run_with_ready(ring, stop, None).await
    }

    /// Same as [`Self::run`], firing `on_ready` once `EXAMINE INBOX` and `IDLE` succeed on the
    /// first connection so the account loop can switch immediately to the safety-delta tier.
    pub async fn run_with_ready(
        &self,
        ring: mpsc::Sender<()>,
        stop: impl Future<Output = ()> + Send,
        on_ready: Option<oneshot::Sender<()>>,
    ) -> DoorbellEnd {
        self.run_with_ready_callback(
            ring,
            stop,
            on_ready.map(|tx| {
                move || {
                    let _ = tx.send(());
                }
            }),
        )
        .await
    }

    /// Same as [`Self::run_with_ready`], invoking `on_ready` synchronously immediately before
    /// entering the IDLE wait loop.
    pub async fn run_with_ready_callback<R>(
        &self,
        ring: mpsc::Sender<()>,
        stop: impl Future<Output = ()> + Send,
        mut on_ready: Option<R>,
    ) -> DoorbellEnd
    where
        R: FnOnce() + Send,
    {
        tokio::pin!(stop);
        let mut force_refresh = false;
        loop {
            let end = self.run_one_session(&ring, &mut stop, force_refresh, &mut on_ready).await;
            match end {
                DoorbellEnd::TokenExpiring => {
                    force_refresh = true;
                }
                other => return other,
            }
        }
    }

    async fn run_one_session<F: Future<Output = ()> + Send, R: FnOnce() + Send>(
        &self,
        ring: &mpsc::Sender<()>,
        stop: &mut std::pin::Pin<&mut F>,
        mut force_refresh: bool,
        on_ready: &mut Option<R>,
    ) -> DoorbellEnd {
        // 1. Obtain a fresh-enough IMAP access token.
        let tok = loop {
            let fetched = tokio::select! {
                biased;
                () = stop.as_mut() => return DoorbellEnd::Stopped,
                res = self.tokens.access_for(Resource::Imap, force_refresh) => res,
            };
            match fetched {
                Ok(t) => {
                    let now = tokio::time::Instant::now();
                    if t.from_cache && !force_refresh && t.expires_at <= now + TOKEN_REFRESH_LEAD {
                        force_refresh = true;
                        continue;
                    }
                    break t;
                }
                Err(e) => return classify_token_error(e),
            }
        };

        // 2. Open TLS + keepalive stream (or test duplex stream).
        let stream = tokio::select! {
            biased;
            () = stop.as_mut() => return DoorbellEnd::Stopped,
            res = self.open_stream() => match res {
                Ok(s) => s,
                Err(e) => return DoorbellEnd::Dropped(e.to_string()),
            },
        };

        // 3. Read greeting.
        let mut client = Client::new(stream);
        let greeting = tokio::select! {
            biased;
            () = stop.as_mut() => return DoorbellEnd::Stopped,
            res = tokio::time::timeout(COMMAND_TIMEOUT, client.read_response()) => res,
        };
        match greeting {
            Ok(Ok(Some(_))) => {}
            Ok(Ok(None)) => return DoorbellEnd::Dropped("closed before greeting".into()),
            Ok(Err(e)) => return DoorbellEnd::Dropped(e.to_string()),
            Err(_) => return DoorbellEnd::Dropped("greeting timed out".into()),
        }

        // 4. AUTHENTICATE XOAUTH2 using RFC 4959 SASL-IR.
        let mut auth = Xoauth2Authenticator::new(&self.user, tok.token.as_str());
        let initial = auth.initial_response();
        let auth_res = tokio::select! {
            biased;
            () = stop.as_mut() => return DoorbellEnd::Stopped,
            res = tokio::time::timeout(COMMAND_TIMEOUT, client.authenticate(format!("XOAUTH2 {}", initial.as_str()), auth)) => res,
        };
        let mut session = match auth_res {
            Ok(Ok(s)) => s,
            Ok(Err((e, _))) => {
                return classify_auth_error(e, tok.from_cache && !force_refresh);
            }
            Err(_) => return DoorbellEnd::Dropped("AUTHENTICATE timed out".into()),
        };

        // 5. EXAMINE INBOX (strictly read-only; never SELECT).
        let examine_res = tokio::select! {
            biased;
            () = stop.as_mut() => {
                let _ = tokio::time::timeout(Duration::from_millis(500), session.logout()).await;
                return DoorbellEnd::Stopped;
            }
            res = tokio::time::timeout(COMMAND_TIMEOUT, session.examine("INBOX")) => res,
        };
        match examine_res {
            Ok(Ok(_)) => {}
            Ok(Err(e)) => {
                let _ = tokio::time::timeout(Duration::from_millis(500), session.logout()).await;
                return classify_examine_error(e);
            }
            Err(_) => return DoorbellEnd::Dropped("EXAMINE INBOX timed out".into()),
        }

        // 6. Enter IDLE.
        let mut handle = session.idle();
        let init_res = tokio::select! {
            biased;
            () = stop.as_mut() => return DoorbellEnd::Stopped,
            res = tokio::time::timeout(COMMAND_TIMEOUT, handle.init()) => res,
        };
        match init_res {
            Ok(Ok(())) => {}
            Ok(Err(e)) => return DoorbellEnd::Dropped(e.to_string()),
            Err(_) => return DoorbellEnd::Dropped("IDLE init timed out".into()),
        }
        if let Some(cb) = on_ready.take() {
            cb();
        }

        let now = tokio::time::Instant::now();
        let token_reconnect_at = if tok.expires_at > now + TOKEN_REFRESH_LEAD {
            tok.expires_at - TOKEN_REFRESH_LEAD
        } else {
            let half = tok.expires_at.saturating_duration_since(now) / 2;
            now + half.max(Duration::from_secs(15))
        };
        let mut reidle_at = now + REIDLE_INTERVAL;

        // 7. IDLE event loop: ring on EXISTS/EXPUNGE/FETCH, re-IDLE every 10 min on the same
        //    connection, reconnect 5 min before token expiry.
        loop {
            let now = tokio::time::Instant::now();
            if now >= token_reconnect_at {
                graceful_close(handle, Duration::from_secs(2)).await;
                return DoorbellEnd::TokenExpiring;
            }

            let wake_at = reidle_at.min(token_reconnect_at);
            let wait_dur = wake_at.saturating_duration_since(now).max(Duration::from_millis(1));
            let wait_deadline = now + wait_dur;
            enum WaitExit {
                Stopped,
                Deadline,
                Idle(async_imap::error::Result<IdleResponse>),
            }

            self.notify_wait_state(DoorbellWaitState::Parked(Some(wait_deadline)));
            let exit = {
                let (wait, interrupt) = handle.wait_with_timeout(wait_dur);
                tokio::select! {
                    biased;
                    () = stop.as_mut() => {
                        drop(interrupt);
                        WaitExit::Stopped
                    }
                    () = tokio::time::sleep_until(wake_at) => {
                        drop(interrupt);
                        WaitExit::Deadline
                    }
                    r = wait => WaitExit::Idle(r),
                }
            };
            self.notify_wait_state(DoorbellWaitState::Busy);

            match exit {
                WaitExit::Stopped => {
                    graceful_close(handle, Duration::from_millis(500)).await;
                    return DoorbellEnd::Stopped;
                }
                WaitExit::Idle(Ok(IdleResponse::NewData(data))) => match data.parsed() {
                    Response::Data { status: Status::Bye, .. } => {
                        return DoorbellEnd::Dropped("server sent BYE".into());
                    }
                    Response::MailboxData(MailboxDatum::Exists(_)) | Response::Expunge(_) | Response::Fetch(_, _) => {
                        let _ = ring.try_send(());
                    }
                    _ => {}
                },
                WaitExit::Deadline | WaitExit::Idle(Ok(IdleResponse::Timeout)) => {
                    let now = tokio::time::Instant::now();
                    if now >= token_reconnect_at {
                        graceful_close(handle, Duration::from_secs(2)).await;
                        return DoorbellEnd::TokenExpiring;
                    }
                    // 10-minute keepalive rollover: DONE then IDLE on the SAME connection.
                    let s = tokio::select! {
                        biased;
                        () = stop.as_mut() => return DoorbellEnd::Stopped,
                        res = tokio::time::timeout(COMMAND_TIMEOUT, handle.done()) => match res {
                            Ok(Ok(s)) => s,
                            Ok(Err(e)) => return DoorbellEnd::Dropped(e.to_string()),
                            Err(_) => return DoorbellEnd::Dropped("DONE timed out".into()),
                        },
                    };
                    handle = s.idle();
                    let reinit = tokio::select! {
                        biased;
                        () = stop.as_mut() => return DoorbellEnd::Stopped,
                        res = tokio::time::timeout(COMMAND_TIMEOUT, handle.init()) => res,
                    };
                    match reinit {
                        Ok(Ok(())) => {
                            reidle_at = tokio::time::Instant::now() + REIDLE_INTERVAL;
                        }
                        Ok(Err(e)) => return DoorbellEnd::Dropped(e.to_string()),
                        Err(_) => return DoorbellEnd::Dropped("re-IDLE timed out".into()),
                    }
                }
                WaitExit::Idle(Ok(IdleResponse::ManualInterrupt)) => {
                    // `stop` did not fire, so the server closed the connection (EOF).
                    return DoorbellEnd::Dropped("connection closed (EOF)".into());
                }
                WaitExit::Idle(Err(e)) => {
                    return DoorbellEnd::Dropped(e.to_string());
                }
            }
        }
    }
}

async fn graceful_close(handle: async_imap::extensions::idle::Handle<Stream>, timeout: Duration) {
    if let Ok(Ok(mut session)) = tokio::time::timeout(timeout, handle.done()).await {
        let _ = tokio::time::timeout(timeout, session.logout()).await;
    }
}

fn classify_token_error(err: Error) -> DoorbellEnd {
    match err {
        Error::ConsentNeeded { admin } => {
            if admin {
                DoorbellEnd::Unavailable(UnavailableReason::AdminApproval)
            } else {
                DoorbellEnd::Unavailable(UnavailableReason::NoConsent)
            }
        }
        Error::ImapNotGranted(_) => DoorbellEnd::Unavailable(UnavailableReason::NoConsent),
        Error::Login(msg) => DoorbellEnd::Unavailable(UnavailableReason::Other(msg)),
        Error::NoCredentials => DoorbellEnd::Unavailable(UnavailableReason::Other("no credentials".into())),
        other => DoorbellEnd::Dropped(other.to_string()),
    }
}

fn looks_like_imap_disabled(msg: &str) -> bool {
    let lc = msg.to_ascii_lowercase();
    lc.contains("not connected")
        || lc.contains("logindisabled")
        || lc.contains("disabled")
        || lc.contains("authenticate failed")
        || lc.contains("protocol is disabled")
}

fn classify_auth_error(err: async_imap::error::Error, can_retry_fresh_token: bool) -> DoorbellEnd {
    if is_idle_timeout_or_drop(&err) {
        return DoorbellEnd::Dropped(err.to_string());
    }
    match err {
        async_imap::error::Error::No(msg) => {
            let lc = msg.to_ascii_lowercase();
            // "User is authenticated but not connected" and LOGINDISABLED are always permanent
            // IMAP-disabled refusals even when using a cached token.
            if lc.contains("not connected") || lc.contains("logindisabled") || lc.contains("protocol is disabled") {
                return DoorbellEnd::Unavailable(UnavailableReason::ImapDisabled);
            }
            if can_retry_fresh_token {
                // Retry once with a newly minted bearer before declaring IMAP disabled.
                return DoorbellEnd::TokenExpiring;
            }
            if looks_like_imap_disabled(&msg) {
                DoorbellEnd::Unavailable(UnavailableReason::ImapDisabled)
            } else {
                DoorbellEnd::Unavailable(UnavailableReason::Other(msg))
            }
        }
        async_imap::error::Error::Bad(msg) => {
            if looks_like_imap_disabled(&msg) {
                DoorbellEnd::Unavailable(UnavailableReason::ImapDisabled)
            } else {
                DoorbellEnd::Unavailable(UnavailableReason::Other(msg))
            }
        }
        other => DoorbellEnd::Dropped(other.to_string()),
    }
}

fn classify_examine_error(err: async_imap::error::Error) -> DoorbellEnd {
    if is_idle_timeout_or_drop(&err) {
        return DoorbellEnd::Dropped(err.to_string());
    }
    match err {
        async_imap::error::Error::No(msg) if looks_like_imap_disabled(&msg) => DoorbellEnd::Unavailable(UnavailableReason::ImapDisabled),
        other => DoorbellEnd::Dropped(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use std::collections::BTreeSet;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use pm_crypto::keychain::{Memory, Scope, Shared};
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

    use super::*;
    use crate::fake_imap::FakeImap;

    async fn mock_token_source(tokens: Vec<(String, i64)>) -> (MockServer, Arc<TokenSource>) {
        struct SeqResponder {
            items: Vec<(String, i64)>,
            idx: AtomicUsize,
        }
        impl Respond for SeqResponder {
            fn respond(&self, _req: &Request) -> ResponseTemplate {
                let i = self.idx.fetch_add(1, Ordering::SeqCst);
                let (tok, exp) = self.items.get(i).or_else(|| self.items.last()).unwrap();
                ResponseTemplate::new(200).set_body_json(serde_json::json!({
                    "token_type": "Bearer",
                    "expires_in": exp,
                    "access_token": tok,
                    "refresh_token": format!("rt-{}", i + 2),
                    "scope": crate::graph::oauth::IMAP_SCOPES,
                }))
            }
        }
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/token"))
            .respond_with(SeqResponder { items: tokens, idx: AtomicUsize::new(0) })
            .mount(&server)
            .await;
        let secrets: Shared = Arc::new(Memory::new());
        secrets.set("svc", "support@fernhill.example", b"rt-1", Scope::Device).unwrap();
        let http = reqwest::Client::builder().pool_idle_timeout(None).no_proxy().build().unwrap();
        let src = Arc::new(TokenSource::new(
            http,
            format!("{}/token", server.uri()),
            secrets,
            "svc".into(),
            "support@fernhill.example".into(),
            crate::graph::oauth::SCOPES.into(),
        ));
        (server, src)
    }

    #[tokio::test(start_paused = true)]
    async fn doorbell_reidle_10min() {
        let (_server, tokens) = mock_token_source(vec![("at-imap".into(), 3600)]).await;
        let fake = FakeImap::new();
        let doorbell = Doorbell::new("support@fernhill.example", tokens).with_stream_factory(fake.stream_factory());

        let (ring_tx, _ring_rx) = mpsc::channel(1);
        let (stop_tx, stop_rx) = oneshot::channel();
        let task = tokio::spawn(async move {
            doorbell
                .run(ring_tx, async move {
                    let _ = stop_rx.await;
                })
                .await
        });

        fake.wait_for_idle(1).await;
        assert_eq!(fake.connection_count(), 1);
        assert_eq!(fake.done_count(), 0);

        tokio::time::advance(Duration::from_secs(10 * 60)).await;
        fake.wait_for_idle(2).await;

        assert_eq!(fake.connection_count(), 1, "re-IDLE must reuse the same connection");
        assert_eq!(fake.done_count(), 1, "expected DONE before re-IDLE");
        assert_eq!(fake.idle_count(), 2, "expected second IDLE on the same connection");

        let _ = stop_tx.send(());
        assert_eq!(task.await.unwrap(), DoorbellEnd::Stopped);
    }

    #[tokio::test(start_paused = true)]
    async fn doorbell_token_expiry() {
        let (_server, tokens) = mock_token_source(vec![("at-imap-1".into(), 600), ("at-imap-2".into(), 3600)]).await;
        let fake = FakeImap::new();
        let doorbell = Doorbell::new("support@fernhill.example", tokens).with_stream_factory(fake.stream_factory());

        let (ring_tx, _ring_rx) = mpsc::channel(1);
        let (stop_tx, stop_rx) = oneshot::channel();
        let task = tokio::spawn(async move {
            doorbell
                .run(ring_tx, async move {
                    let _ = stop_rx.await;
                })
                .await
        });

        fake.wait_for_idle(1).await;
        assert_eq!(fake.xoauth2_payloads(), vec!["user=support@fernhill.example\x01auth=Bearer at-imap-1\x01\x01"]);

        // Token expires_in=600 -> must reconnect before 300 s remain, with the new bearer.
        tokio::time::advance(Duration::from_secs(300)).await;
        fake.wait_for_idle(2).await;

        assert_eq!(fake.connection_count(), 2, "expected a fresh connection before 300 s remain");
        assert_eq!(
            fake.xoauth2_payloads(),
            vec![
                "user=support@fernhill.example\x01auth=Bearer at-imap-1\x01\x01",
                "user=support@fernhill.example\x01auth=Bearer at-imap-2\x01\x01",
            ]
        );

        let _ = stop_tx.send(());
        assert_eq!(task.await.unwrap(), DoorbellEnd::Stopped);
    }

    #[tokio::test(start_paused = true)]
    async fn doorbell_is_read_only() {
        let (_server, tokens) = mock_token_source(vec![("at-imap".into(), 3600)]).await;
        let fake = FakeImap::new();
        let doorbell = Doorbell::new("support@fernhill.example", tokens).with_stream_factory(fake.stream_factory());

        let (ring_tx, mut ring_rx) = mpsc::channel(1);
        let (stop_tx, stop_rx) = oneshot::channel();
        let task = tokio::spawn(async move {
            doorbell
                .run(ring_tx, async move {
                    let _ = stop_rx.await;
                })
                .await
        });

        fake.wait_for_idle(1).await;
        fake.inject_exists(3);
        tokio::time::timeout(Duration::from_millis(50), ring_rx.recv()).await.unwrap().unwrap();

        tokio::time::advance(Duration::from_secs(10 * 60)).await;
        fake.wait_for_idle(2).await;

        let _ = stop_tx.send(());
        assert_eq!(task.await.unwrap(), DoorbellEnd::Stopped);

        let allowed: BTreeSet<&str> = ["CAPABILITY", "AUTHENTICATE", "EXAMINE", "IDLE", "DONE", "LOGOUT", "NOOP"].into_iter().collect();
        let recorded = fake.commands();
        assert!(!recorded.is_empty());
        for cmd in &recorded {
            assert!(allowed.contains(cmd.as_str()), "disallowed command recorded on doorbell: {cmd} (all: {recorded:?})");
        }
        assert!(recorded.iter().any(|c| c == "AUTHENTICATE"));
        assert!(recorded.iter().any(|c| c == "EXAMINE"));
        assert!(recorded.iter().any(|c| c == "IDLE"));
        assert!(recorded.iter().any(|c| c == "DONE"));
    }
}
