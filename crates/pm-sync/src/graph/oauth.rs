//! Microsoft identity platform sign-in for Graph, as a public native client with PKCE: no client
//! secret exists for Penmail.
//!
//! - App registration "Pentelic" (`9e2676ab-23b1-4a89-a324-cacd2295ec93`), work/school and
//!   personal accounts (`/common`), public-client redirects `http://localhost` (any port, RFC 8252
//!   loopback) and `msauth.ai.pentelic.penmail://auth`.
//! - Delegated scopes: `Mail.ReadWrite Mail.Send MailboxSettings.ReadWrite User.Read
//!   offline_access`.
//! - The browser opens the authorize URL; [`Loopback`] receives the redirect on 127.0.0.1;
//!   [`exchange`] trades the code (with the verifier) for tokens.
//! - The refresh token goes to the Keychain (device scope) under the account's credential
//!   service; access tokens live in memory only and are refreshed a minute before expiry.

use base64::Engine as _;
use serde::Deserialize;
use zeroize::Zeroizing;

pub use crate::oauth_loopback::{Loopback, OAUTH_TIMEOUT, RedirectOutcome, TokenSource, WaitOutcome, loopback_html};
use crate::{Error, Result};

pub const CLIENT_ID: &str = "9e2676ab-23b1-4a89-a324-cacd2295ec93";
pub const AUTHORITY: &str = "https://login.microsoftonline.com/common";
/// Base scopes requested on initial sign-in (`openid` supplies `id_token` with `tid`).
pub const SCOPES: &str = "openid offline_access User.Read Mail.ReadWrite Mail.Send MailboxSettings.ReadWrite";
/// Additional delegated scopes for Microsoft 365 shared mailboxes (work or school accounts only).
pub const SHARED_SCOPES: &str = "Mail.ReadWrite.Shared Mail.Send.Shared";
/// Microsoft's tenant ID for personal (consumer) Microsoft accounts (Outlook.com / Live / Hotmail).
pub const CONSUMER_TENANT: &str = "9188040d-6c67-4c5b-b112-36a304b66dad";

/// Scope string for Microsoft sign-in or step-up shared-mailbox consent.
pub fn scopes(shared: bool) -> String {
    if shared { format!("{SCOPES} {SHARED_SCOPES}") } else { SCOPES.to_owned() }
}

/// True when `granted` (a space-separated scope string) includes both shared-mailbox scopes.
pub fn has_shared_scopes(granted: &str) -> bool {
    let has = |want: &str| granted.split_whitespace().any(|s| s.eq_ignore_ascii_case(want));
    has("Mail.ReadWrite.Shared") && has("Mail.Send.Shared")
}

/// True when `tid` belongs to a Microsoft 365 work or school tenant (not the personal consumer tenant).
pub fn is_work_or_school(tid: Option<&str>) -> bool {
    match tid.map(str::trim).filter(|s| !s.is_empty()) {
        Some(t) => !t.eq_ignore_ascii_case(CONSUMER_TENANT),
        None => false,
    }
}

/// Extracts the `tid` (tenant id) claim from an unverified OIDC `id_token` JWT payload.
/// Used only to distinguish personal accounts from work/school accounts for UI and step-up consent.
pub fn tid_from_id_token(id_token: &str) -> Option<String> {
    let mut parts = id_token.split('.');
    let _header = parts.next()?;
    let payload = parts.next()?;
    let _sig = parts.next()?;
    if parts.next().is_some() || payload.is_empty() {
        return None;
    }
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload)
        .or_else(|_| base64::engine::general_purpose::URL_SAFE.decode(payload))
        .ok()?;
    let val: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    let tid = val.get("tid")?.as_str()?.trim();
    if tid.is_empty() { None } else { Some(tid.to_owned()) }
}

/// The tenant admin-consent URL shown when an organization restricts user consent.
pub fn admin_consent_url(tenant: Option<&str>) -> String {
    let t = tenant.map(str::trim).filter(|s| !s.is_empty()).unwrap_or("organizations");
    format!("https://login.microsoftonline.com/{t}/adminconsent?client_id={CLIENT_ID}")
}

/// One sign-in attempt.
pub struct Attempt {
    verifier: Zeroizing<String>,
    pub state: String,
    pub redirect_uri: String,
    pub url: String,
}

impl std::fmt::Debug for Attempt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Attempt").field("redirect_uri", &self.redirect_uri).finish_non_exhaustive()
    }
}

impl Attempt {
    /// A new attempt redirecting to `redirect_uri` (the loopback listener's) with `scopes`. A valid
    /// `login_hint` prefills the address and omits `prompt=select_account` so Microsoft goes
    /// straight to that account; without a valid hint, `prompt=select_account` is sent.
    pub fn new(redirect_uri: &str, login_hint: Option<&str>, scopes: &str) -> Result<Self> {
        let verifier = Zeroizing::new(pm_crypto::random_token(32)?);
        let challenge = pm_crypto::b64url(&pm_crypto::sha256(verifier.as_bytes()));
        let state = pm_crypto::random_token(16)?;
        let valid_hint = login_hint.map(str::trim).filter(|h| pm_core::compose::valid_email(h));
        let mut u = url::Url::parse(&format!("{AUTHORITY}/oauth2/v2.0/authorize")).map_err(|e| Error::Other(e.to_string()))?;
        {
            let mut q = u.query_pairs_mut();
            q.append_pair("client_id", CLIENT_ID)
                .append_pair("response_type", "code")
                .append_pair("redirect_uri", redirect_uri)
                .append_pair("response_mode", "query")
                .append_pair("scope", scopes)
                .append_pair("state", &state)
                .append_pair("code_challenge", &challenge)
                .append_pair("code_challenge_method", "S256");
            if let Some(h) = valid_hint {
                q.append_pair("login_hint", h);
            } else {
                q.append_pair("prompt", "select_account");
            }
        }
        Ok(Self { verifier, state, redirect_uri: redirect_uri.to_owned(), url: u.into() })
    }

    pub fn verifier(&self) -> &str {
        &self.verifier
    }

    /// Checks a redirect's query (`code=…&state=…`, or `error=…`), distinguishing user cancellation
    /// (`access_denied` / `consent_required`) from hard errors.
    pub fn accept_redirect(&self, query: &str) -> Result<RedirectOutcome> {
        let pairs: Vec<(String, String)> = url::form_urlencoded::parse(query.as_bytes()).into_owned().collect();
        let get = |k: &str| pairs.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
        if let Some(st) = get("state")
            && st != self.state
        {
            return Err(Error::Login("Microsoft sign-in: the reply didn't match this attempt".into()));
        }
        if let Some(e) = get("error") {
            let desc = get("error_description").unwrap_or_default();
            if desc.contains("AADSTS90094") || desc.to_ascii_lowercase().contains("admin approval") {
                return Err(Error::ConsentNeeded { admin: true });
            }
            if matches!(e.as_str(), "access_denied" | "consent_required") {
                return Ok(RedirectOutcome::Cancelled(e));
            }
            return Err(Error::Login(format!("Microsoft sign-in: {e} {}", desc.lines().next().unwrap_or(""))));
        }
        if get("state").as_deref() != Some(self.state.as_str()) {
            return Err(Error::Login("Microsoft sign-in: the reply didn't match this attempt".into()));
        }
        get("code")
            .map(|c| RedirectOutcome::Code(Zeroizing::new(c)))
            .ok_or_else(|| Error::Login("Microsoft sign-in: no code in the reply".into()))
    }

    /// Checks a redirect's query (`code=…&state=…`, or `error=…`) and returns the code.
    pub fn accept(&self, query: &str) -> Result<Zeroizing<String>> {
        let pairs: Vec<(String, String)> = url::form_urlencoded::parse(query.as_bytes()).into_owned().collect();
        let get = |k: &str| pairs.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
        if let Some(e) = get("error") {
            let desc = get("error_description").unwrap_or_default();
            return Err(Error::Login(format!("Microsoft sign-in: {e} {}", desc.lines().next().unwrap_or(""))));
        }
        if get("state").as_deref() != Some(self.state.as_str()) {
            return Err(Error::Login("Microsoft sign-in: the reply didn't match this attempt".into()));
        }
        get("code").map(Zeroizing::new).ok_or_else(|| Error::Login("Microsoft sign-in: no code in the reply".into()))
    }
}

#[derive(Deserialize)]
struct TokenResponse {
    #[serde(default)]
    access_token: Option<String>,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    expires_in: i64,
    #[serde(default)]
    scope: Option<String>,
    #[serde(default)]
    id_token: Option<String>,
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    error_description: Option<String>,
}

/// Tokens from the token endpoint.
pub struct Tokens {
    pub access: Zeroizing<String>,
    pub refresh: Option<Zeroizing<String>>,
    /// Unix seconds.
    pub expires_at: i64,
    /// Granted scopes from the token response's `scope` field.
    pub granted: Vec<String>,
    /// Tenant id (`tid`) decoded from `id_token`, if present.
    pub tenant: Option<String>,
}

impl Tokens {
    /// Space-separated granted scopes as recorded by the token endpoint.
    pub fn scope_string(&self) -> String {
        self.granted.join(" ")
    }

    /// True when both `.Shared` delegated scopes are present in `granted`.
    pub fn has_shared_scopes(&self) -> bool {
        let has = |want: &str| self.granted.iter().any(|s| s.eq_ignore_ascii_case(want));
        has("Mail.ReadWrite.Shared") && has("Mail.Send.Shared")
    }
}

impl std::fmt::Debug for Tokens {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tokens")
            .field("expires_at", &self.expires_at)
            .field("granted", &self.granted)
            .field("tenant", &self.tenant)
            .finish_non_exhaustive()
    }
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn classify_consent_error(err: &str, desc: &str) -> Option<bool> {
    let lc = desc.to_ascii_lowercase();
    let is_consent = err == "consent_required" || desc.contains("AADSTS65001") || desc.contains("AADSTS90094");
    if !is_consent {
        return None;
    }
    let admin = desc.contains("AADSTS90094") || lc.contains("admin approval") || lc.contains("needs admin") || lc.contains("admin consent");
    Some(admin)
}

async fn token_request(http: &reqwest::Client, token_url: &str, form: &[(&str, &str)]) -> Result<Tokens> {
    let res = http.post(token_url).form(form).send().await.map_err(|e| crate::reqwest_err("Microsoft sign-in", e))?;
    let status = res.status();
    let body: TokenResponse = res.json().await.map_err(|e| Error::Other(format!("Microsoft sign-in: {e}")))?;
    if let Some(err) = body.error.or_else(|| (!status.is_success()).then(|| format!("HTTP {status}"))) {
        let desc = body.error_description.unwrap_or_default();
        if let Some(admin) = classify_consent_error(&err, &desc) {
            return Err(Error::ConsentNeeded { admin });
        }
        return Err(match err.as_str() {
            "invalid_grant" | "interaction_required" => Error::Login(format!("Microsoft needs you to sign in again ({err})")),
            _ => Error::Other(format!("Microsoft sign-in: {err} {}", desc.lines().next().unwrap_or(""))),
        });
    }
    let access = body.access_token.ok_or_else(|| Error::Other("Microsoft sign-in: no access token".into()))?;
    let granted = body.scope.as_deref().map(|s| s.split_whitespace().map(str::to_owned).collect()).unwrap_or_default();
    let tenant = body.id_token.as_deref().and_then(tid_from_id_token);
    Ok(Tokens {
        access: Zeroizing::new(access),
        refresh: body.refresh_token.map(Zeroizing::new),
        expires_at: now() + body.expires_in,
        granted,
        tenant,
    })
}

/// Trades an authorization code for tokens.
pub async fn exchange(http: &reqwest::Client, token_url: &str, attempt: &Attempt, code: &str, scopes: &str) -> Result<Tokens> {
    token_request(
        http,
        token_url,
        &[
            ("client_id", CLIENT_ID),
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", &attempt.redirect_uri),
            ("code_verifier", attempt.verifier()),
            ("scope", scopes),
        ],
    )
    .await
}

pub async fn refresh(http: &reqwest::Client, token_url: &str, refresh_token: &str, scopes: &str) -> Result<Tokens> {
    token_request(
        http,
        token_url,
        &[("client_id", CLIENT_ID), ("grant_type", "refresh_token"), ("refresh_token", refresh_token), ("scope", scopes)],
    )
    .await
}

pub fn token_url() -> String {
    format!("{AUTHORITY}/oauth2/v2.0/token")
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use std::time::Duration;

    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    use super::*;

    #[test]
    fn authorize_url_is_pkce_public_client() {
        let a = Attempt::new("http://localhost:53682", Some("  mira@lakeside.example  "), SCOPES).unwrap();
        let u = url::Url::parse(&a.url).unwrap();
        assert_eq!(u.host_str(), Some("login.microsoftonline.com"));
        assert_eq!(u.path(), "/common/oauth2/v2.0/authorize");
        let q: std::collections::HashMap<_, _> = u.query_pairs().into_owned().collect();
        assert_eq!(q["client_id"], CLIENT_ID);
        assert_eq!(q["code_challenge_method"], "S256");
        assert_eq!(q["code_challenge"], pm_crypto::b64url(&pm_crypto::sha256(a.verifier().as_bytes())));
        assert_eq!(q["redirect_uri"], "http://localhost:53682");
        assert!(q["scope"].contains("Mail.ReadWrite") && q["scope"].contains("offline_access") && q["scope"].contains("openid"));
        assert_eq!(q.get("login_hint").map(String::as_str), Some("mira@lakeside.example"));
        assert!(!q.contains_key("prompt"), "login_hint omits prompt=select_account");
        assert!(!a.url.contains("client_secret"));
        assert!(!format!("{a:?}").contains(a.verifier()));
    }

    #[test]
    fn authorize_url_omits_invalid_hint_and_keeps_select_account() {
        for hint in [None, Some(""), Some("   "), Some("not-an-email"), Some("bad@localhost")] {
            let a = Attempt::new("http://localhost:53682", hint, SCOPES).unwrap();
            let u = url::Url::parse(&a.url).unwrap();
            let q: std::collections::HashMap<_, _> = u.query_pairs().into_owned().collect();
            assert!(!q.contains_key("login_hint"), "hint {hint:?} should not be sent");
            assert_eq!(q.get("prompt").map(String::as_str), Some("select_account"), "hint {hint:?} keeps prompt=select_account");
        }
    }

    #[test]
    fn accepts_only_matching_state() {
        let a = Attempt::new("http://localhost:1", None, SCOPES).unwrap();
        let ok = a.accept(&format!("code=abc&state={}", a.state)).unwrap();
        assert_eq!(ok.as_str(), "abc");
        assert!(a.accept("code=abc&state=nope").is_err());
        let e = a.accept("error=access_denied&error_description=The+user+declined").unwrap_err();
        assert!(e.to_string().contains("access_denied"), "{e}");
    }

    #[test]
    fn accept_redirect_distinguishes_user_cancel_and_state_mismatch() {
        let a = Attempt::new("http://localhost:1", None, SCOPES).unwrap();
        assert_eq!(
            a.accept_redirect(&format!("error=access_denied&state={}", a.state)).unwrap(),
            RedirectOutcome::Cancelled("access_denied".into())
        );
        assert_eq!(a.accept_redirect("error=consent_required").unwrap(), RedirectOutcome::Cancelled("consent_required".into()));
        assert!(a.accept_redirect("error=access_denied&state=wrong").is_err());
        assert!(a.accept_redirect(&format!("error=server_error&state={}", a.state)).is_err());
        assert_eq!(a.accept_redirect(&format!("code=tok&state={}", a.state)).unwrap(), RedirectOutcome::Code(Zeroizing::new("tok".into())));
    }

    #[tokio::test]
    async fn loopback_receives_the_redirect() {
        let lb = Loopback::bind().await.unwrap();
        let port: u16 = lb.redirect_uri.rsplit(':').next().unwrap().parse().unwrap();
        let waiter = tokio::spawn(lb.wait(std::time::Duration::from_secs(5)));
        let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        s.write_all(b"GET /?code=xyz&state=s1 HTTP/1.1\r\nHost: localhost\r\n\r\n").await.unwrap();
        let mut resp = String::new();
        s.read_to_string(&mut resp).await.unwrap();
        assert!(resp.starts_with("HTTP/1.1 200"));
        assert!(resp.contains("Signed in to Microsoft. You can close this tab and go back to Penmail."));
        assert!(resp.contains("prefers-color-scheme:light"));
        assert_eq!(waiter.await.unwrap().unwrap(), "code=xyz&state=s1");
    }

    #[tokio::test]
    async fn loopback_serves_cancelled_page_for_error_redirects() {
        let lb = Loopback::bind().await.unwrap();
        let port: u16 = lb.redirect_uri.rsplit(':').next().unwrap().parse().unwrap();
        let waiter = tokio::spawn(lb.wait(std::time::Duration::from_secs(5)));
        let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        s.write_all(b"GET /?error=access_denied&state=s1 HTTP/1.1\r\nHost: localhost\r\n\r\n").await.unwrap();
        let mut resp = String::new();
        s.read_to_string(&mut resp).await.unwrap();
        assert!(resp.starts_with("HTTP/1.1 200"));
        assert!(resp.contains("Sign-in cancelled. You can close this tab."));
        assert!(!resp.contains("Signed in to Microsoft"));
        assert_eq!(waiter.await.unwrap().unwrap(), "error=access_denied&state=s1");
    }

    #[tokio::test]
    async fn loopback_cancel_stops_listener_and_frees_port() {
        let lb = Loopback::bind().await.unwrap();
        let port: u16 = lb.redirect_uri.rsplit(':').next().unwrap().parse().unwrap();
        let (tx, rx) = tokio::sync::oneshot::channel();
        let waiter = tokio::spawn(lb.wait_cancellable(Duration::from_secs(60), async move {
            let _ = rx.await;
        }));
        let _ = tx.send(());
        assert_eq!(waiter.await.unwrap().unwrap(), WaitOutcome::Cancelled);
        // Port is freed immediately when the loopback listener drops.
        let rebound = tokio::net::TcpListener::bind(("127.0.0.1", port)).await;
        assert!(rebound.is_ok(), "loopback port {port} should be freed after cancel");
    }

    #[tokio::test]
    async fn loopback_timeout_returns_timeout_error() {
        let lb = Loopback::bind().await.unwrap();
        let err = lb.wait_cancellable(Duration::from_millis(25), std::future::pending()).await.unwrap_err();
        assert!(matches!(err, Error::Timeout(_)), "{err:?}");
    }

    #[tokio::test]
    async fn exchange_and_refresh_rotate_the_keychain_token() {
        use wiremock::matchers::{body_string_contains, method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/token"))
            .and(body_string_contains("grant_type=authorization_code"))
            .and(body_string_contains("code_verifier="))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "token_type": "Bearer", "expires_in": 3600, "access_token": "at-1", "refresh_token": "rt-1", "scope": SCOPES
            })))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/token"))
            .and(body_string_contains("refresh_token=rt-1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "token_type": "Bearer", "expires_in": 3600, "access_token": "at-2", "refresh_token": "rt-2"
            })))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/token"))
            .and(body_string_contains("refresh_token=rt-2"))
            .respond_with(ResponseTemplate::new(400).set_body_json(serde_json::json!({
                "error": "invalid_grant", "error_description": "AADSTS70000: revoked"
            })))
            .mount(&server)
            .await;
        let http = reqwest::Client::new();
        let url = format!("{}/token", server.uri());
        let a = Attempt::new("http://localhost:1", None, SCOPES).unwrap();
        let t = exchange(&http, &url, &a, "code-1", SCOPES).await.unwrap();
        assert_eq!(t.access.as_str(), "at-1");
        let secrets: pm_crypto::keychain::Shared = std::sync::Arc::new(pm_crypto::keychain::Memory::new());
        secrets.set("svc", "mira@lakeside.example", b"rt-1", pm_crypto::keychain::Scope::Device).unwrap();
        let src = TokenSource::new(http, url, secrets.clone(), "svc".into(), "mira@lakeside.example".into(), SCOPES.into());
        assert_eq!(src.access(false).await.unwrap().as_str(), "at-2");
        // Cached: no second refresh.
        assert_eq!(src.access(false).await.unwrap().as_str(), "at-2");
        let stored = secrets.get("svc", "mira@lakeside.example", pm_crypto::keychain::Scope::Device).unwrap().unwrap();
        assert_eq!(stored.as_slice(), b"rt-2", "rotated refresh token saved");
        // A revoked token asks for sign-in again.
        let e = src.access(true).await.unwrap_err();
        assert!(matches!(e, Error::Login(_)), "{e:?}");
    }

    #[test]
    fn authorize_url_carries_requested_scopes() {
        let base = Attempt::new("http://localhost:53682", Some("alex@northwind.example"), &scopes(false)).unwrap();
        let base_q: std::collections::HashMap<_, _> = url::Url::parse(&base.url).unwrap().query_pairs().into_owned().collect();
        assert!(base_q["scope"].contains("openid"));
        assert!(base_q["scope"].contains("Mail.ReadWrite"));
        assert!(!base_q["scope"].contains("Mail.ReadWrite.Shared"));
        assert!(!base_q["scope"].contains("Mail.Send.Shared"));

        let shared = Attempt::new("http://localhost:53682", Some("alex@northwind.example"), &scopes(true)).unwrap();
        let shared_q: std::collections::HashMap<_, _> = url::Url::parse(&shared.url).unwrap().query_pairs().into_owned().collect();
        assert!(shared_q["scope"].contains("Mail.ReadWrite.Shared"));
        assert!(shared_q["scope"].contains("Mail.Send.Shared"));
        assert_eq!(shared_q.get("login_hint").map(String::as_str), Some("alex@northwind.example"));
    }

    #[tokio::test]
    async fn refresh_sends_recorded_scopes() {
        use wiremock::matchers::{body_string_contains, method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};
        let server = MockServer::start().await;
        // First refresh expects ONLY base scopes (no .Shared).
        Mock::given(method("POST"))
            .and(path("/token"))
            .and(body_string_contains("refresh_token=rt-base"))
            .and(body_string_contains("Mail.ReadWrite"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "token_type": "Bearer", "expires_in": 3600, "access_token": "at-base", "scope": SCOPES
            })))
            .expect(1)
            .mount(&server)
            .await;
        // Second refresh expects .Shared scopes.
        Mock::given(method("POST"))
            .and(path("/token"))
            .and(body_string_contains("refresh_token=rt-shared"))
            .and(body_string_contains("Mail.ReadWrite.Shared"))
            .and(body_string_contains("Mail.Send.Shared"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "token_type": "Bearer", "expires_in": 3600, "access_token": "at-shared", "scope": scopes(true)
            })))
            .expect(1)
            .mount(&server)
            .await;

        let http = reqwest::Client::new();
        let url = format!("{}/token", server.uri());
        let secrets: pm_crypto::keychain::Shared = std::sync::Arc::new(pm_crypto::keychain::Memory::new());
        secrets.set("svc-b", "a@northwind.example", b"rt-base", pm_crypto::keychain::Scope::Device).unwrap();
        let base_src =
            TokenSource::new(http.clone(), url.clone(), secrets.clone(), "svc-b".into(), "a@northwind.example".into(), scopes(false));
        assert_eq!(base_src.access(false).await.unwrap().as_str(), "at-base");

        secrets.set("svc-s", "b@northwind.example", b"rt-shared", pm_crypto::keychain::Scope::Device).unwrap();
        let shared_src = TokenSource::new(http, url, secrets, "svc-s".into(), "b@northwind.example".into(), scopes(true));
        assert_eq!(shared_src.access(false).await.unwrap().as_str(), "at-shared");

        // Confirm the first request did not include .Shared.
        let reqs = server.received_requests().await.unwrap();
        let base_body = String::from_utf8_lossy(&reqs[0].body);
        assert!(!base_body.contains("Mail.ReadWrite.Shared"), "base refresh must not ask for .Shared: {base_body}");
    }

    #[tokio::test]
    async fn consent_errors_map_to_consent_needed() {
        use wiremock::matchers::{body_string_contains, method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/token"))
            .and(body_string_contains("refresh_token=rt-user"))
            .respond_with(ResponseTemplate::new(400).set_body_json(serde_json::json!({
                "error": "invalid_grant",
                "error_description": "AADSTS65001: The user or administrator has not consented to use the application."
            })))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/token"))
            .and(body_string_contains("refresh_token=rt-admin"))
            .respond_with(ResponseTemplate::new(400).set_body_json(serde_json::json!({
                "error": "invalid_grant",
                "error_description": "AADSTS90094: This application requires admin approval."
            })))
            .mount(&server)
            .await;

        let http = reqwest::Client::new();
        let url = format!("{}/token", server.uri());
        let e1 = refresh(&http, &url, "rt-user", &scopes(true)).await.unwrap_err();
        assert!(matches!(e1, Error::ConsentNeeded { admin: false }), "{e1:?}");
        assert!(matches!(e1.classify(), crate::ErrorKind::Consent { admin: false }));

        let e2 = refresh(&http, &url, "rt-admin", &scopes(true)).await.unwrap_err();
        assert!(matches!(e2, Error::ConsentNeeded { admin: true }), "{e2:?}");
        assert!(matches!(e2.classify(), crate::ErrorKind::Consent { admin: true }));
    }

    #[test]
    fn tid_from_id_token() {
        let mk_jwt = |payload: &serde_json::Value| {
            let hdr = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(r#"{"alg":"RS256"}"#);
            let body = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(payload.to_string());
            format!("{hdr}.{body}.sig")
        };
        let consumer = mk_jwt(&serde_json::json!({"tid": CONSUMER_TENANT}));
        let tid_c = super::tid_from_id_token(&consumer);
        assert_eq!(tid_c.as_deref(), Some(CONSUMER_TENANT));
        assert!(!is_work_or_school(tid_c.as_deref()));

        let work = mk_jwt(&serde_json::json!({"tid": "11111111-2222-3333-4444-555555555555"}));
        let tid_w = super::tid_from_id_token(&work);
        assert_eq!(tid_w.as_deref(), Some("11111111-2222-3333-4444-555555555555"));
        assert!(is_work_or_school(tid_w.as_deref()));

        assert_eq!(super::tid_from_id_token("not-a-jwt"), None);
        assert_eq!(super::tid_from_id_token("a.!!!.c"), None);
        assert_eq!(super::tid_from_id_token("a.e30.c"), None);
        assert!(!is_work_or_school(None));
    }

    #[tokio::test]
    async fn consent_loss_falls_back_to_base_scopes() {
        use wiremock::matchers::{body_string_contains, method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};
        let server = MockServer::start().await;
        // Requesting .Shared fails with AADSTS65001 (revoked consent).
        Mock::given(method("POST"))
            .and(path("/token"))
            .and(body_string_contains("Mail.ReadWrite.Shared"))
            .respond_with(ResponseTemplate::new(400).set_body_json(serde_json::json!({
                "error": "invalid_grant",
                "error_description": "AADSTS65001: The user or administrator has not consented."
            })))
            .expect(1)
            .mount(&server)
            .await;
        // Fallback request with base scopes succeeds.
        Mock::given(method("POST"))
            .and(path("/token"))
            .and(body_string_contains("refresh_token=rt-1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "token_type": "Bearer", "expires_in": 3600, "access_token": "at-fallback", "scope": SCOPES
            })))
            .expect(1)
            .mount(&server)
            .await;

        let http = reqwest::Client::new();
        let url = format!("{}/token", server.uri());
        let secrets: pm_crypto::keychain::Shared = std::sync::Arc::new(pm_crypto::keychain::Memory::new());
        secrets.set("svc", "alex@northwind.example", b"rt-1", pm_crypto::keychain::Scope::Device).unwrap();
        let src = TokenSource::new(http, url, secrets, "svc".into(), "alex@northwind.example".into(), scopes(true));
        let tok = src.access(false).await.unwrap();
        assert_eq!(tok.as_str(), "at-fallback");
        assert!(src.shared_lost(), "shared_lost must be set after fallback");
        assert!(!has_shared_scopes(&src.current_scopes()));
    }
}
