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

use std::sync::Mutex;

use serde::Deserialize;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use zeroize::Zeroizing;

use crate::{Error, Result};

pub const CLIENT_ID: &str = "9e2676ab-23b1-4a89-a324-cacd2295ec93";
pub const AUTHORITY: &str = "https://login.microsoftonline.com/common";
pub const SCOPES: &str = "offline_access User.Read Mail.ReadWrite Mail.Send MailboxSettings.ReadWrite";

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
    /// A new attempt redirecting to `redirect_uri` (the loopback listener's). `login_hint`
    /// prefills the address.
    pub fn new(redirect_uri: &str, login_hint: Option<&str>) -> Result<Self> {
        let verifier = Zeroizing::new(pm_crypto::random_token(32)?);
        let challenge = pm_crypto::b64url(&pm_crypto::sha256(verifier.as_bytes()));
        let state = pm_crypto::random_token(16)?;
        let mut u = url::Url::parse(&format!("{AUTHORITY}/oauth2/v2.0/authorize")).map_err(|e| Error::Other(e.to_string()))?;
        {
            let mut q = u.query_pairs_mut();
            q.append_pair("client_id", CLIENT_ID)
                .append_pair("response_type", "code")
                .append_pair("redirect_uri", redirect_uri)
                .append_pair("response_mode", "query")
                .append_pair("scope", SCOPES)
                .append_pair("state", &state)
                .append_pair("code_challenge", &challenge)
                .append_pair("code_challenge_method", "S256")
                .append_pair("prompt", "select_account");
            if let Some(h) = login_hint {
                q.append_pair("login_hint", h);
            }
        }
        Ok(Self { verifier, state, redirect_uri: redirect_uri.to_owned(), url: u.into() })
    }

    pub fn verifier(&self) -> &str {
        &self.verifier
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

/// A one-shot HTTP listener on 127.0.0.1 for the redirect (RFC 8252 §7.3).
#[derive(Debug)]
pub struct Loopback {
    listener: tokio::net::TcpListener,
    pub redirect_uri: String,
}

impl Loopback {
    pub async fn bind() -> Result<Self> {
        let listener =
            tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.map_err(|source| Error::Connect { host: "127.0.0.1".into(), source })?;
        let port = listener.local_addr().map_err(|source| Error::Connect { host: "127.0.0.1".into(), source })?.port();
        // Entra matches `http://localhost` with any port for public clients.
        Ok(Self { listener, redirect_uri: format!("http://localhost:{port}") })
    }

    /// Waits for the browser's redirect and answers it with a short page. Returns the query.
    pub async fn wait(self, timeout: std::time::Duration) -> Result<String> {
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
                let body = "<!doctype html><meta charset=utf-8><title>Penmail</title><body style=\"font:15px -apple-system,sans-serif;background:#0c0c0c;color:#dbdbdb;display:grid;place-items:center;height:90vh\"><p>Signed in to Microsoft. You can close this tab and go back to Penmail.</p>";
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
                return Ok(query);
            }
        };
        tokio::time::timeout(timeout, fut).await.map_err(|_| Error::Timeout("Microsoft sign-in".into()))?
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
}

impl std::fmt::Debug for Tokens {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tokens").field("expires_at", &self.expires_at).finish_non_exhaustive()
    }
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

async fn token_request(http: &reqwest::Client, token_url: &str, form: &[(&str, &str)]) -> Result<Tokens> {
    let res = http.post(token_url).form(form).send().await.map_err(|e| Error::Other(format!("network: {e}")))?;
    let status = res.status();
    let body: TokenResponse = res.json().await.map_err(|e| Error::Other(format!("Microsoft sign-in: {e}")))?;
    if let Some(err) = body.error.or_else(|| (!status.is_success()).then(|| format!("HTTP {status}"))) {
        let desc = body.error_description.unwrap_or_default();
        return Err(match err.as_str() {
            "invalid_grant" | "interaction_required" | "consent_required" => {
                Error::Login(format!("Microsoft needs you to sign in again ({err})"))
            }
            _ => Error::Other(format!("Microsoft sign-in: {err} {}", desc.lines().next().unwrap_or(""))),
        });
    }
    let access = body.access_token.ok_or_else(|| Error::Other("Microsoft sign-in: no access token".into()))?;
    Ok(Tokens { access: Zeroizing::new(access), refresh: body.refresh_token.map(Zeroizing::new), expires_at: now() + body.expires_in })
}

/// Trades an authorization code for tokens.
pub async fn exchange(http: &reqwest::Client, token_url: &str, attempt: &Attempt, code: &str) -> Result<Tokens> {
    token_request(
        http,
        token_url,
        &[
            ("client_id", CLIENT_ID),
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", &attempt.redirect_uri),
            ("code_verifier", attempt.verifier()),
            ("scope", SCOPES),
        ],
    )
    .await
}

pub async fn refresh(http: &reqwest::Client, token_url: &str, refresh_token: &str) -> Result<Tokens> {
    token_request(
        http,
        token_url,
        &[("client_id", CLIENT_ID), ("grant_type", "refresh_token"), ("refresh_token", refresh_token), ("scope", SCOPES)],
    )
    .await
}

pub fn token_url() -> String {
    format!("{AUTHORITY}/oauth2/v2.0/token")
}

/// Access tokens for one account, refreshed from the Keychain's refresh token. Rotated refresh
/// tokens are written back.
pub struct TokenSource {
    http: reqwest::Client,
    token_url: String,
    secrets: pm_crypto::keychain::Shared,
    service: String,
    account: String,
    cached: Mutex<Option<(Zeroizing<String>, i64)>>,
}

impl std::fmt::Debug for TokenSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TokenSource").field("service", &self.service).finish_non_exhaustive()
    }
}

impl TokenSource {
    pub fn new(http: reqwest::Client, token_url: String, secrets: pm_crypto::keychain::Shared, service: String, account: String) -> Self {
        Self { http, token_url, secrets, service, account, cached: Mutex::new(None) }
    }

    /// A valid access token, refreshing when it's within a minute of expiry (or `force`).
    pub async fn access(&self, force: bool) -> Result<Zeroizing<String>> {
        if !force
            && let Ok(c) = self.cached.lock()
            && let Some((tok, exp)) = c.as_ref()
            && *exp - 60 > now()
        {
            return Ok(tok.clone());
        }
        let stored = self.secrets.get(&self.service, &self.account, pm_crypto::keychain::Scope::Device)?.ok_or(Error::NoCredentials)?;
        let rt = String::from_utf8(stored.to_vec()).map_err(|_| Error::NoCredentials)?;
        let t = refresh(&self.http, &self.token_url, &rt).await?;
        if let Some(new_rt) = &t.refresh {
            self.secrets.set(&self.service, &self.account, new_rt.as_bytes(), pm_crypto::keychain::Scope::Device)?;
        }
        if let Ok(mut c) = self.cached.lock() {
            *c = Some((t.access.clone(), t.expires_at));
        }
        Ok(t.access)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn authorize_url_is_pkce_public_client() {
        let a = Attempt::new("http://localhost:53682", Some("mira@lakeside.example")).unwrap();
        let u = url::Url::parse(&a.url).unwrap();
        assert_eq!(u.host_str(), Some("login.microsoftonline.com"));
        assert_eq!(u.path(), "/common/oauth2/v2.0/authorize");
        let q: std::collections::HashMap<_, _> = u.query_pairs().into_owned().collect();
        assert_eq!(q["client_id"], CLIENT_ID);
        assert_eq!(q["code_challenge_method"], "S256");
        assert_eq!(q["code_challenge"], pm_crypto::b64url(&pm_crypto::sha256(a.verifier().as_bytes())));
        assert_eq!(q["redirect_uri"], "http://localhost:53682");
        assert!(q["scope"].contains("Mail.ReadWrite") && q["scope"].contains("offline_access"));
        assert!(!a.url.contains("client_secret"));
        assert!(!format!("{a:?}").contains(a.verifier()));
    }

    #[test]
    fn accepts_only_matching_state() {
        let a = Attempt::new("http://localhost:1", None).unwrap();
        let ok = a.accept(&format!("code=abc&state={}", a.state)).unwrap();
        assert_eq!(ok.as_str(), "abc");
        assert!(a.accept("code=abc&state=nope").is_err());
        let e = a.accept("error=access_denied&error_description=The+user+declined").unwrap_err();
        assert!(e.to_string().contains("access_denied"), "{e}");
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
        assert_eq!(waiter.await.unwrap().unwrap(), "code=xyz&state=s1");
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
        let a = Attempt::new("http://localhost:1", None).unwrap();
        let t = exchange(&http, &url, &a, "code-1").await.unwrap();
        assert_eq!(t.access.as_str(), "at-1");
        let secrets: pm_crypto::keychain::Shared = std::sync::Arc::new(pm_crypto::keychain::Memory::new());
        secrets.set("svc", "mira@lakeside.example", b"rt-1", pm_crypto::keychain::Scope::Device).unwrap();
        let src = TokenSource::new(http, url, secrets.clone(), "svc".into(), "mira@lakeside.example".into());
        assert_eq!(src.access(false).await.unwrap().as_str(), "at-2");
        // Cached: no second refresh.
        assert_eq!(src.access(false).await.unwrap().as_str(), "at-2");
        let stored = secrets.get("svc", "mira@lakeside.example", pm_crypto::keychain::Scope::Device).unwrap().unwrap();
        assert_eq!(stored.as_slice(), b"rt-2", "rotated refresh token saved");
        // A revoked token asks for sign-in again.
        let e = src.access(true).await.unwrap_err();
        assert!(matches!(e, Error::Login(_)), "{e:?}");
    }
}
