//! Shared loopback HTTP redirect listener and OAuth token source for browser-based PKCE flows
//! (Microsoft Graph and Google Gmail).

use std::future::Future;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
pub use zeroize::Zeroizing;

use crate::{Error, Result};

/// Hard timeout for waiting on the browser redirect.
pub const OAUTH_TIMEOUT: Duration = Duration::from_secs(300);

/// Result of validating an OAuth redirect query string.
#[derive(Debug, PartialEq, Eq)]
pub enum RedirectOutcome {
    /// Authorization code ready to exchange for tokens.
    Code(Zeroizing<String>),
    /// The user cancelled or declined consent on the provider's sign-in page.
    Cancelled(String),
    /// The tenant blocks user consent and requires an administrator to approve the requested scope.
    AdminApprovalRequired(String),
}

/// Result of waiting on the local loopback listener.
#[derive(Debug, PartialEq, Eq)]
pub enum WaitOutcome {
    /// Browser redirected back with this query string.
    Redirect(String),
    /// Cancelled locally before a redirect arrived.
    Cancelled,
}

/// A one-shot HTTP listener on `127.0.0.1` for the OAuth redirect (RFC 8252 §7.3).
#[derive(Debug)]
pub struct Loopback {
    listener: tokio::net::TcpListener,
    pub redirect_uri: String,
    brand: &'static str,
}

impl Loopback {
    /// Binds on `127.0.0.1:0` with `http://localhost:<port>` for Microsoft Graph public clients.
    pub async fn bind() -> Result<Self> {
        Self::bind_localhost("Microsoft").await
    }

    /// Binds on `127.0.0.1:0` and advertises `http://localhost:<port>` as `redirect_uri`.
    pub async fn bind_localhost(brand: &'static str) -> Result<Self> {
        Self::bind_with_host("localhost", brand).await
    }

    /// Binds on `127.0.0.1:0` and advertises `http://127.0.0.1:<port>` as `redirect_uri`.
    /// Google recommends the loopback IP over `localhost` for Desktop OAuth clients.
    pub async fn bind_ip(brand: &'static str) -> Result<Self> {
        Self::bind_with_host("127.0.0.1", brand).await
    }

    async fn bind_with_host(host: &str, brand: &'static str) -> Result<Self> {
        let listener =
            tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.map_err(|source| Error::Connect { host: "127.0.0.1".into(), source })?;
        let port = listener.local_addr().map_err(|source| Error::Connect { host: "127.0.0.1".into(), source })?.port();
        Ok(Self { listener, redirect_uri: format!("http://{host}:{port}"), brand })
    }

    /// Waits for the browser's redirect and answers it with a short page. Returns the query.
    pub async fn wait(self, timeout: Duration) -> Result<String> {
        let brand = self.brand;
        match self.wait_cancellable(timeout, std::future::pending()).await? {
            WaitOutcome::Redirect(q) => Ok(q),
            WaitOutcome::Cancelled => Err(Error::Other(format!("{brand} sign-in cancelled"))),
        }
    }

    /// Waits for the browser's redirect until `timeout` or `cancel` resolves. Dropping `self`
    /// closes the loopback socket immediately and frees the port.
    pub async fn wait_cancellable<F: Future<Output = ()>>(self, timeout: Duration, cancel: F) -> Result<WaitOutcome> {
        let brand = self.brand;
        let fut = async {
            loop {
                let (mut sock, _) = self.listener.accept().await.map_err(|e| Error::Other(e.to_string()))?;
                let mut buf = vec![0u8; 8192];
                let n = sock.read(&mut buf).await.map_err(|e| Error::Other(e.to_string()))?;
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req.lines().next().and_then(|l| l.split_whitespace().nth(1)).unwrap_or("/").to_owned();
                let Some(query) = path.split_once('?').map(|(_, q)| q.to_owned()) else {
                    // favicon and friends
                    let _ = sock.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
                    continue;
                };
                let ok = !url::form_urlencoded::parse(query.as_bytes()).any(|(k, _)| k == "error");
                let body = loopback_html(brand, ok);
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
                return Ok(WaitOutcome::Redirect(query));
            }
        };
        tokio::select! {
            biased;
            () = cancel => Ok(WaitOutcome::Cancelled),
            res = tokio::time::timeout(timeout, fut) => {
                res.map_err(|_| Error::Timeout(format!("{brand} sign-in")))?
            }
        }
    }
}

fn escape_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Self-contained loopback confirmation page in Penmail's house style (dark and light neutral
/// scales, square corners, 1 px hairlines, monospace eyebrow/heading, system sans body).
pub fn loopback_html(brand: &str, ok: bool) -> String {
    let brand_esc = escape_html(brand);
    let (title, dot_dark, dot_light, heading, message) = if ok {
        (
            "Penmail · Signed in",
            "#4FB477",
            "#1F8A4C",
            format!("Signed in to {brand_esc}"),
            format!("Signed in to {brand_esc}. You can close this tab and go back to Penmail."),
        )
    } else {
        (
            "Penmail · Sign-in cancelled",
            "#8F8F8F",
            "#888888",
            "Sign-in cancelled".into(),
            "Sign-in cancelled. You can close this tab.".into(),
        )
    };
    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"color-scheme\" content=\"dark light\"><title>{title}</title><style>:root{{--bg:#0C0C0C;--surface:#161616;--border:#2E2E2E;--ink:#FAFAFA;--text:#AEAEAE;--muted:#8F8F8F;--dot:{dot_dark}}}@media(prefers-color-scheme:light){{:root{{--bg:#FBFBFB;--surface:#FFFFFF;--border:#E0E0E0;--ink:#161616;--text:#5C5C5C;--muted:#6B6B6B;--dot:{dot_light}}}}}*{{box-sizing:border-box;margin:0}}html,body{{height:100%}}body{{background:var(--bg);color:var(--text);font:400 14px/1.55 -apple-system,BlinkMacSystemFont,\"Inter\",sans-serif;display:grid;place-items:center;padding:24px;-webkit-font-smoothing:antialiased}}.card{{width:100%;max-width:440px;background:var(--surface);border:1px solid var(--border);border-radius:0;padding:24px 28px}}.meta{{display:flex;align-items:center;gap:8px;font:500 11px/1 ui-monospace,SFMono-Regular,Menlo,monospace;letter-spacing:.08em;text-transform:uppercase;color:var(--muted)}}.dot{{width:6px;height:6px;border-radius:999px;background:var(--dot);flex:none}}h1{{margin-top:16px;font:400 18px/1.3 ui-monospace,SFMono-Regular,Menlo,monospace;letter-spacing:-.02em;color:var(--ink)}}p{{margin-top:8px;color:var(--text)}}</style></head><body><main class=\"card\"><div class=\"meta\"><span class=\"dot\"></span><span>Penmail · {brand_esc}</span></div><h1>{heading}</h1><p>{message}</p></main></body></html>"
    )
}

pub(crate) fn now_unix() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

#[derive(Clone)]
enum TokenEndpoint {
    Microsoft { token_url: String },
    Google { token_url: String, client: crate::gmail::oauth::GoogleClient },
}

/// Target OAuth resource for Microsoft token refreshes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Resource {
    /// Microsoft Graph (`/v1.0/me` mail, folders, send, rules, and shared mailboxes).
    Graph,
    /// Exchange Online IMAP (`https://outlook.office.com/IMAP.AccessAsUser.All`).
    Imap,
}

/// An access token together with its monotonic expiry instant (tracks `tokio::time::Instant`).
#[derive(Clone)]
pub struct AccessToken {
    pub token: Zeroizing<String>,
    pub expires_at: tokio::time::Instant,
    pub expires_in: i64,
    /// True if served from the in-memory cache without contacting the token endpoint.
    pub from_cache: bool,
}

impl std::fmt::Debug for AccessToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AccessToken").field("expires_in", &self.expires_in).field("from_cache", &self.from_cache).finish_non_exhaustive()
    }
}

#[derive(Default)]
struct CachedTokens {
    graph: Option<AccessToken>,
    imap: Option<AccessToken>,
}

/// Access tokens for one OAuth account (Microsoft Graph + Exchange IMAP + any shared mailboxes
/// opened under it, or Google Gmail), refreshed from the Keychain's refresh token 60 s before
/// expiry with single-flight locking. Rotated refresh tokens are written back in order.
pub struct TokenSource {
    http: reqwest::Client,
    endpoint: TokenEndpoint,
    secrets: pm_crypto::keychain::Shared,
    service: String,
    account: String,
    scopes: Mutex<String>,
    shared_lost: AtomicBool,
    generation_graph: AtomicU64,
    generation_imap: AtomicU64,
    cached: Mutex<CachedTokens>,
    refresh_lock: tokio::sync::Mutex<()>,
}

impl std::fmt::Debug for TokenSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TokenSource").field("service", &self.service).field("shared_lost", &self.shared_lost()).finish_non_exhaustive()
    }
}

impl TokenSource {
    /// Creates a Microsoft Graph/IMAP token source backed by the Keychain.
    pub fn new(
        http: reqwest::Client,
        token_url: String,
        secrets: pm_crypto::keychain::Shared,
        service: String,
        account: String,
        scopes: String,
    ) -> Self {
        let scopes = if scopes.trim().is_empty() { crate::graph::oauth::SCOPES.to_owned() } else { scopes };
        Self {
            http,
            endpoint: TokenEndpoint::Microsoft { token_url },
            secrets,
            service,
            account,
            scopes: Mutex::new(scopes),
            shared_lost: AtomicBool::new(false),
            generation_graph: AtomicU64::new(0),
            generation_imap: AtomicU64::new(0),
            cached: Mutex::new(CachedTokens::default()),
            refresh_lock: tokio::sync::Mutex::new(()),
        }
    }

    /// Creates a Google Gmail token source backed by the Keychain.
    pub fn google(
        http: reqwest::Client,
        token_url: String,
        client: crate::gmail::oauth::GoogleClient,
        secrets: pm_crypto::keychain::Shared,
        service: String,
        account: String,
    ) -> Self {
        Self {
            http,
            endpoint: TokenEndpoint::Google { token_url, client },
            secrets,
            service,
            account,
            scopes: Mutex::new(String::new()),
            shared_lost: AtomicBool::new(false),
            generation_graph: AtomicU64::new(0),
            generation_imap: AtomicU64::new(0),
            cached: Mutex::new(CachedTokens::default()),
            refresh_lock: tokio::sync::Mutex::new(()),
        }
    }

    /// True if a Microsoft refresh requesting `.Shared` scopes lost consent and fell back to base scopes.
    pub fn shared_lost(&self) -> bool {
        self.shared_lost.load(Ordering::SeqCst)
    }

    /// Current Graph scope string sent on Microsoft refresh.
    pub fn current_scopes(&self) -> String {
        self.scopes.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn generation_for(&self, resource: Resource) -> &AtomicU64 {
        match resource {
            Resource::Graph => &self.generation_graph,
            Resource::Imap => &self.generation_imap,
        }
    }

    fn try_cached(&self, resource: Resource) -> Option<AccessToken> {
        let guard = self.cached.lock().ok()?;
        let entry = match resource {
            Resource::Graph => guard.graph.as_ref(),
            Resource::Imap => guard.imap.as_ref(),
        }?;
        if entry.expires_at > tokio::time::Instant::now() + Duration::from_secs(60) {
            let mut hit = entry.clone();
            hit.from_cache = true;
            Some(hit)
        } else {
            None
        }
    }

    /// A valid access token for `resource`, refreshing when within 60 s of expiry (or `force`).
    /// Concurrent callers across Graph, shared mailboxes, and Exchange IMAP share one
    /// single-flight mutex so rotated refresh tokens are saved in order.
    pub async fn access_for(&self, resource: Resource, force: bool) -> Result<AccessToken> {
        if !force && let Some(hit) = self.try_cached(resource) {
            return Ok(hit);
        }
        let gen_slot = self.generation_for(resource);
        let gen_before = gen_slot.load(Ordering::SeqCst);
        let _flight = self.refresh_lock.lock().await;
        // Double-check after acquiring the single-flight lock: another caller for this resource
        // may have just refreshed.
        if (!force || gen_slot.load(Ordering::SeqCst) != gen_before)
            && let Some(hit) = self.try_cached(resource)
        {
            return Ok(hit);
        }
        let stored = self.secrets.get(&self.service, &self.account, pm_crypto::keychain::Scope::Device)?.ok_or(Error::NoCredentials)?;
        let rt = String::from_utf8(stored.to_vec()).map_err(|_| Error::NoCredentials)?;
        let (access, refresh, expires_in) = match &self.endpoint {
            TokenEndpoint::Microsoft { token_url } => match resource {
                Resource::Graph => {
                    let requested_scopes = self.current_scopes();
                    let wanted_shared = crate::graph::oauth::has_shared_scopes(&requested_scopes);
                    let t = match crate::graph::oauth::refresh(&self.http, token_url, &rt, &requested_scopes).await {
                        Ok(t) => {
                            if wanted_shared && !t.granted.is_empty() && !t.has_shared_scopes() {
                                self.shared_lost.store(true, Ordering::SeqCst);
                                if let Ok(mut s) = self.scopes.lock() {
                                    *s = crate::graph::oauth::SCOPES.to_owned();
                                }
                            }
                            t
                        }
                        Err(Error::ConsentNeeded { .. }) if wanted_shared => {
                            let fallback = crate::graph::oauth::refresh(&self.http, token_url, &rt, crate::graph::oauth::SCOPES).await?;
                            self.shared_lost.store(true, Ordering::SeqCst);
                            if let Ok(mut s) = self.scopes.lock() {
                                *s = crate::graph::oauth::SCOPES.to_owned();
                            }
                            fallback
                        }
                        Err(e) => return Err(e),
                    };
                    (t.access, t.refresh, t.expires_in)
                }
                Resource::Imap => {
                    let t = crate::graph::oauth::refresh_imap(&self.http, token_url, &rt).await?;
                    (t.access, t.refresh, t.expires_in)
                }
            },
            TokenEndpoint::Google { token_url, client } => {
                if resource != Resource::Graph {
                    return Err(Error::Unsupported("IMAP OAuth for Gmail"));
                }
                let t = crate::gmail::oauth::refresh(&self.http, token_url, client, &rt).await?;
                let ttl = (t.expires_at - now_unix()).max(0);
                (t.access, t.refresh, ttl)
            }
        };
        if let Some(new_rt) = &refresh {
            self.secrets.set(&self.service, &self.account, new_rt.as_bytes(), pm_crypto::keychain::Scope::Device)?;
        }
        let fresh = AccessToken {
            token: access,
            expires_at: tokio::time::Instant::now() + Duration::from_secs(expires_in.max(0) as u64),
            expires_in,
            from_cache: false,
        };
        if let Ok(mut guard) = self.cached.lock() {
            match resource {
                Resource::Graph => guard.graph = Some(fresh.clone()),
                Resource::Imap => guard.imap = Some(fresh.clone()),
            }
        }
        gen_slot.fetch_add(1, Ordering::SeqCst);
        Ok(fresh)
    }

    /// A valid primary (Graph or Gmail) access token, refreshing when within 60 s of expiry (or `force`).
    pub async fn access(&self, force: bool) -> Result<Zeroizing<String>> {
        self.access_for(Resource::Graph, force).await.map(|t| t.token)
    }
}
