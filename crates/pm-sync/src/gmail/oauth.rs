//! Google OAuth 2.0 sign-in for Gmail, as an installed Desktop client with PKCE (S256) and
//! loopback redirect on `http://127.0.0.1:<port>`.
//!
//! - Build-time injection: `PENMAIL_GOOGLE_CLIENT_ID` and `PENMAIL_GOOGLE_CLIENT_SECRET` are
//!   compiled in by `scripts/bundle.sh` (never committed to git). Without them, [`built_in`]
//!   returns `false` and Gmail stays unavailable.
//! - Scopes are fixed to `openid email https://www.googleapis.com/auth/gmail.modify
//!   https://www.googleapis.com/auth/gmail.settings.basic` (GOOGLE_VERIFICATION.md §4).
//! - Refresh tokens live in the macOS Keychain (device scope) only; `sub` and granted scope
//!   flags live in device-only `kv` under `acct.{id}.gmail.*` and never enter the vault.
//! - Error messages never include mail text, addresses, queries, tokens, or secrets.

use std::collections::BTreeSet;

use base64::Engine as _;
use serde::Deserialize;
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

pub use crate::oauth_loopback::{Loopback, OAUTH_TIMEOUT, RedirectOutcome, TokenSource, WaitOutcome, loopback_html};
use crate::{Error, Result};

/// Build-time Google Desktop OAuth client id (injected by `scripts/bundle.sh`).
pub const CLIENT_ID: Option<&str> = option_env!("PENMAIL_GOOGLE_CLIENT_ID");
/// Build-time Google Desktop OAuth client secret (injected by `scripts/bundle.sh`).
pub const CLIENT_SECRET: Option<&str> = option_env!("PENMAIL_GOOGLE_CLIENT_SECRET");

/// True when both Google Desktop OAuth credentials were compiled into this build.
pub const fn built_in() -> bool {
    matches!((CLIENT_ID, CLIENT_SECRET), (Some(id), Some(sec)) if !id.is_empty() && !sec.is_empty())
}

pub const AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
pub const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
pub const REVOKE_URL: &str = "https://oauth2.googleapis.com/revoke";
pub const PROFILE_URL: &str = "https://gmail.googleapis.com/gmail/v1/users/me/profile";
pub const PERMISSIONS_URL: &str = "https://myaccount.google.com/permissions";

pub const SCOPE_MODIFY: &str = "https://www.googleapis.com/auth/gmail.modify";
pub const SCOPE_SETTINGS_BASIC: &str = "https://www.googleapis.com/auth/gmail.settings.basic";
/// Fixed scope string (GOOGLE_VERIFICATION.md §4 rule 5). Never request `https://mail.google.com/`
/// or `gmail.settings.sharing`.
pub const SCOPES: &str = "openid email https://www.googleapis.com/auth/gmail.modify https://www.googleapis.com/auth/gmail.settings.basic";

/// Device-only `kv` key storing Google's stable `sub` identifier for an account.
pub fn sub_kv_key(id: &pm_core::AccountId) -> String {
    format!("acct.{id}.gmail.sub")
}

/// Device-only `kv` key recording whether `gmail.settings.basic` was granted (`"yes"` or `"no"`).
pub fn rules_scope_kv_key(id: &pm_core::AccountId) -> String {
    format!("acct.{id}.gmail.rules_scope")
}

/// Google Desktop OAuth client credentials. Tests inject fakes; production reads [`GoogleClient::built_in`].
#[derive(Clone, PartialEq, Eq, Zeroize, ZeroizeOnDrop)]
pub struct GoogleClient {
    pub id: String,
    pub secret: String,
}

impl std::fmt::Debug for GoogleClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GoogleClient").field("id", &self.id).field("secret", &"[redacted]").finish()
    }
}

impl GoogleClient {
    pub fn new(id: impl Into<String>, secret: impl Into<String>) -> Self {
        Self { id: id.into(), secret: secret.into() }
    }

    /// Returns the build-time Google Desktop client when compiled in.
    pub fn built_in() -> Option<Self> {
        match (CLIENT_ID, CLIENT_SECRET) {
            (Some(id), Some(sec)) if !id.is_empty() && !sec.is_empty() => Some(Self::new(id, sec)),
            _ => None,
        }
    }
}

/// Binds a local loopback listener on `127.0.0.1` (`http://127.0.0.1:<port>`) branded for Google.
pub async fn bind_loopback() -> Result<Loopback> {
    Loopback::bind_ip("Google").await
}

/// One Google sign-in attempt.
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

/// Keeps only safe OAuth error codes (ASCII alphanumeric, `_`, `-`), preventing any echoed query,
/// address, or arbitrary text from leaking into errors or logs.
fn sanitize_oauth_error(code: &str) -> &str {
    if !code.is_empty() && code.len() <= 64 && code.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') {
        code
    } else {
        "unexpected_error"
    }
}

impl Attempt {
    /// Builds a Google OAuth 2.0 authorization URL with PKCE (S256), `access_type=offline`,
    /// `include_granted_scopes=true`, optional valid `login_hint`, and `prompt=consent` only when
    /// `consent` is true.
    pub fn new(client: &GoogleClient, redirect_uri: &str, login_hint: Option<&str>, consent: bool) -> Result<Self> {
        let verifier = Zeroizing::new(pm_crypto::random_token(32)?);
        let challenge = pm_crypto::b64url(&pm_crypto::sha256(verifier.as_bytes()));
        let state = pm_crypto::random_token(16)?;
        let valid_hint = login_hint.map(str::trim).filter(|h| pm_core::compose::valid_email(h));
        let mut u = url::Url::parse(AUTH_URL).map_err(|_| Error::Other("Google sign-in: invalid auth URL".into()))?;
        {
            let mut q = u.query_pairs_mut();
            q.append_pair("client_id", &client.id)
                .append_pair("redirect_uri", redirect_uri)
                .append_pair("response_type", "code")
                .append_pair("scope", SCOPES)
                .append_pair("state", &state)
                .append_pair("code_challenge", &challenge)
                .append_pair("code_challenge_method", "S256")
                .append_pair("access_type", "offline")
                .append_pair("include_granted_scopes", "true");
            if let Some(h) = valid_hint {
                q.append_pair("login_hint", h);
            }
            if consent {
                q.append_pair("prompt", "consent");
            }
        }
        Ok(Self { verifier, state, redirect_uri: redirect_uri.to_owned(), url: u.into() })
    }

    pub fn verifier(&self) -> &str {
        &self.verifier
    }

    /// Validates a redirect query (`code=...&state=...` or `error=...`):
    /// - `access_denied` maps to [`RedirectOutcome::Cancelled`]
    /// - mismatched or missing `state` returns an error
    /// - `error_description` is never echoed
    pub fn accept_redirect(&self, query: &str) -> Result<RedirectOutcome> {
        let pairs: Vec<(String, String)> = url::form_urlencoded::parse(query.as_bytes()).into_owned().collect();
        let get = |k: &str| pairs.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
        if let Some(st) = get("state")
            && st != self.state
        {
            return Err(Error::Login("Google sign-in: the reply didn't match this attempt".into()));
        }
        if let Some(e) = get("error") {
            if e == "access_denied" {
                return Ok(RedirectOutcome::Cancelled(e));
            }
            let safe = sanitize_oauth_error(&e);
            return Err(Error::Login(format!("Google sign-in: {safe}")));
        }
        if get("state").as_deref() != Some(self.state.as_str()) {
            return Err(Error::Login("Google sign-in: the reply didn't match this attempt".into()));
        }
        get("code")
            .filter(|c| !c.is_empty())
            .map(|c| RedirectOutcome::Code(Zeroizing::new(c)))
            .ok_or_else(|| Error::Login("Google sign-in: no code in the reply".into()))
    }
}

#[derive(Deserialize)]
struct TokenResponse {
    #[serde(default)]
    access_token: Option<String>,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    id_token: Option<String>,
    #[serde(default)]
    expires_in: i64,
    #[serde(default)]
    scope: Option<String>,
    #[serde(default)]
    error: Option<String>,
}

/// Tokens returned by Google's OAuth token endpoint.
pub struct Tokens {
    pub access: Zeroizing<String>,
    pub refresh: Option<Zeroizing<String>>,
    pub id_token: Option<Zeroizing<String>>,
    /// Unix seconds.
    pub expires_at: i64,
    /// Granted scopes parsed from Google's `scope` field.
    pub granted: BTreeSet<String>,
}

impl std::fmt::Debug for Tokens {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tokens")
            .field("expires_at", &self.expires_at)
            .field("has_refresh", &self.refresh.is_some())
            .field("has_id_token", &self.id_token.is_some())
            .field("granted", &self.granted)
            .finish_non_exhaustive()
    }
}

impl Tokens {
    pub fn has_scope(&self, scope: &str) -> bool {
        self.granted.contains(scope)
    }

    pub fn has_modify(&self) -> bool {
        self.has_scope(SCOPE_MODIFY)
    }

    pub fn has_settings_basic(&self) -> bool {
        self.has_scope(SCOPE_SETTINGS_BASIC)
    }
}

async fn token_request(http: &reqwest::Client, token_url: &str, form: &[(&str, &str)]) -> Result<Tokens> {
    let res = http.post(token_url).form(form).send().await.map_err(|e| crate::reqwest_err("Google sign-in", e))?;
    let status = res.status();
    let bytes = res.bytes().await.map_err(|e| crate::reqwest_err("Google sign-in", e))?;
    let body: TokenResponse = serde_json::from_slice(&bytes)
        .map_err(|_| Error::Other(format!("Google sign-in: unexpected response (HTTP {})", status.as_u16())))?;
    if let Some(err) = body.error.or_else(|| (!status.is_success()).then(|| format!("http_{}", status.as_u16()))) {
        return Err(match err.as_str() {
            "invalid_grant" => Error::Login("Google needs you to sign in again".into()),
            "invalid_client" => Error::Other("this build's Google client is invalid".into()),
            other => Error::Other(format!("Google sign-in: {}", sanitize_oauth_error(other))),
        });
    }
    let access = body.access_token.filter(|s| !s.is_empty()).ok_or_else(|| Error::Other("Google sign-in: no access token".into()))?;
    let granted: BTreeSet<String> = body.scope.unwrap_or_default().split_whitespace().map(str::to_owned).collect();
    Ok(Tokens {
        access: Zeroizing::new(access),
        refresh: body.refresh_token.filter(|s| !s.is_empty()).map(Zeroizing::new),
        id_token: body.id_token.filter(|s| !s.is_empty()).map(Zeroizing::new),
        expires_at: crate::oauth_loopback::now_unix() + body.expires_in,
        granted,
    })
}

/// Trades a Google authorization code for tokens.
pub async fn exchange(http: &reqwest::Client, token_url: &str, client: &GoogleClient, attempt: &Attempt, code: &str) -> Result<Tokens> {
    token_request(
        http,
        token_url,
        &[
            ("client_id", &client.id),
            ("client_secret", &client.secret),
            ("code", code),
            ("code_verifier", attempt.verifier()),
            ("redirect_uri", &attempt.redirect_uri),
            ("grant_type", "authorization_code"),
        ],
    )
    .await
}

/// Exchanges a stored Google refresh token for a fresh access token.
pub async fn refresh(http: &reqwest::Client, token_url: &str, client: &GoogleClient, refresh_token: &str) -> Result<Tokens> {
    token_request(
        http,
        token_url,
        &[("client_id", &client.id), ("client_secret", &client.secret), ("refresh_token", refresh_token), ("grant_type", "refresh_token")],
    )
    .await
}

pub fn token_url() -> String {
    TOKEN_URL.into()
}

pub fn revoke_url() -> String {
    REVOKE_URL.into()
}

pub fn profile_url() -> String {
    PROFILE_URL.into()
}

/// Claims extracted from the OIDC `id_token` returned directly by Google's token endpoint over TLS
/// (OIDC Core §3.1.3.7: signature verification is not required for direct token-endpoint responses).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdClaims {
    pub sub: String,
    pub email: Option<String>,
    pub email_verified: bool,
}

#[derive(Deserialize)]
struct RawIdClaims {
    #[serde(default)]
    sub: Option<String>,
    #[serde(default)]
    email: Option<String>,
    #[serde(default, deserialize_with = "de_boolish")]
    email_verified: bool,
}

fn de_boolish<'de, D>(de: D) -> std::result::Result<bool, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Boolish {
        Bool(bool),
        Str(String),
        Null,
    }
    match Option::<Boolish>::deserialize(de)? {
        Some(Boolish::Bool(b)) => Ok(b),
        Some(Boolish::Str(s)) => Ok(s.eq_ignore_ascii_case("true")),
        Some(Boolish::Null) | None => Ok(false),
    }
}

/// Decodes the payload segment of a Google OIDC `id_token`.
pub fn decode_id_token(id_token: &str) -> Result<IdClaims> {
    let mut parts = id_token.split('.');
    let Some(header) = parts.next() else {
        return Err(Error::Other("Google sign-in: invalid ID token".into()));
    };
    let Some(payload) = parts.next() else {
        return Err(Error::Other("Google sign-in: invalid ID token".into()));
    };
    let Some(sig) = parts.next() else {
        return Err(Error::Other("Google sign-in: invalid ID token".into()));
    };
    if header.is_empty() || payload.is_empty() || sig.is_empty() || parts.next().is_some() {
        return Err(Error::Other("Google sign-in: invalid ID token".into()));
    }
    let trimmed = payload.trim_end_matches('=');
    let raw = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(trimmed)
        .map_err(|_| Error::Other("Google sign-in: invalid ID token".into()))?;
    let parsed: RawIdClaims = serde_json::from_slice(&raw).map_err(|_| Error::Other("Google sign-in: invalid ID token".into()))?;
    let sub = parsed
        .sub
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| Error::Other("Google sign-in: missing account id".into()))?;
    Ok(IdClaims { sub, email: parsed.email.filter(|s| !s.trim().is_empty()), email_verified: parsed.email_verified })
}

/// Response from `GET gmail/v1/users/me/profile` (1 quota unit).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GmailProfile {
    pub email_address: String,
    pub history_id: String,
}

#[derive(Deserialize)]
struct GoogleApiErrorEnvelope {
    error: Option<GoogleApiErrorBody>,
}

#[derive(Deserialize)]
struct GoogleApiErrorBody {
    #[serde(default)]
    message: Option<String>,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    errors: Vec<GoogleApiErrorItem>,
}

#[derive(Deserialize)]
struct GoogleApiErrorItem {
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    message: Option<String>,
}

/// Calls `GET users/me/profile` (1 unit) for the canonical Gmail address and initial `historyId`.
/// Maps HTTP 400 `failedPrecondition` ("Mail service not enabled") to a clear user-facing error.
pub async fn fetch_profile(http: &reqwest::Client, profile_url: &str, access_token: &str) -> Result<GmailProfile> {
    let res = http.get(profile_url).bearer_auth(access_token).send().await.map_err(|e| crate::reqwest_err("Gmail", e))?;
    let status = res.status();
    let headers = res.headers().clone();
    let bytes = res.bytes().await.map_err(|e| crate::reqwest_err("Gmail", e))?;
    if !status.is_success() {
        let parsed = serde_json::from_slice::<GoogleApiErrorEnvelope>(&bytes).ok().and_then(|e| e.error);
        let reasons: Vec<&str> = parsed.as_ref().map(|b| b.errors.iter().filter_map(|i| i.reason.as_deref()).collect()).unwrap_or_default();
        let api_status = parsed.as_ref().and_then(|b| b.status.as_deref());
        let no_gmail = status.as_u16() == 400
            && (reasons.contains(&"failedPrecondition")
                || api_status == Some("FAILED_PRECONDITION")
                || parsed.as_ref().is_some_and(|b| {
                    b.message.as_deref().is_some_and(|m| m.to_ascii_lowercase().contains("mail service not enabled"))
                        || b.errors
                            .iter()
                            .any(|i| i.message.as_deref().is_some_and(|m| m.to_ascii_lowercase().contains("mail service not enabled")))
                }));
        if no_gmail {
            return Err(Error::Invalid("This Google account has no Gmail mailbox".into()));
        }
        if status.as_u16() == 401 {
            return Err(Error::Login("Google needs you to sign in again".into()));
        }
        if status.as_u16() == 429
            || (status.as_u16() == 403 && reasons.iter().any(|r| matches!(*r, "rateLimitExceeded" | "userRateLimitExceeded")))
        {
            return Err(Error::RateLimited {
                provider: "Gmail".into(),
                host: "gmail.googleapis.com".into(),
                retry_after_secs: crate::parse_retry_after(&headers, 60),
                detail: "rate limit exceeded".into(),
            });
        }
        if status.as_u16() == 403
            && (reasons.iter().any(|r| matches!(*r, "insufficientPermissions" | "ACCESS_TOKEN_SCOPE_INSUFFICIENT"))
                || api_status == Some("PERMISSION_DENIED"))
        {
            return Err(Error::Other("Penmail needs permission to read, organise and send your Gmail".into()));
        }
        // Never copy Google's `error.message` into Error strings (rule 7: it may echo request data).
        return Err(Error::Other(format!("Gmail profile request failed (HTTP {})", status.as_u16())));
    }
    let profile: GmailProfile = serde_json::from_slice(&bytes).map_err(|_| Error::Other("Gmail: invalid profile response".into()))?;
    if profile.email_address.trim().is_empty() {
        return Err(Error::Other("Gmail: profile response had no email address".into()));
    }
    Ok(profile)
}

/// Verified identity of a Google account that just signed in to Gmail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoogleIdentity {
    pub sub: String,
    pub email: String,
    pub email_verified: bool,
    pub history_id: String,
}

/// Identifies the signed-in Google account by decoding `id_token` (`sub`, `email`, `email_verified`)
/// and calling `GET users/me/profile` (`emailAddress`, `historyId`).
pub async fn identify(http: &reqwest::Client, profile_url: &str, tokens: &Tokens) -> Result<GoogleIdentity> {
    let raw_id = tokens.id_token.as_deref().ok_or_else(|| Error::Other("Google sign-in: missing ID token".into()))?;
    let claims = decode_id_token(raw_id)?;
    let profile = fetch_profile(http, profile_url, tokens.access.as_str()).await?;
    Ok(GoogleIdentity {
        sub: claims.sub,
        email: profile.email_address,
        email_verified: claims.email_verified,
        history_id: profile.history_id,
    })
}

/// Checks that a Google reconnect signed into the same account (`sub` when stored locally, or
/// case-insensitive email match when reconnecting a mailbox synced from another Mac).
pub fn verify_reconnect_account(
    stored_sub: Option<&str>,
    expected_email: &str,
    identity: &GoogleIdentity,
) -> std::result::Result<(), String> {
    if let Some(sub) = stored_sub {
        if sub != identity.sub {
            return Err(format!("You signed in as {}. This mailbox is {}.", identity.email, expected_email));
        }
    } else if !identity.email.eq_ignore_ascii_case(expected_email) {
        return Err(format!("You signed in as {}. This mailbox is {}.", identity.email, expected_email));
    }
    Ok(())
}

/// Revokes a Google OAuth grant (`POST https://oauth2.googleapis.com/revoke` with `token=<refresh>`).
/// Revoking cancels the whole grant across devices. Already-invalid tokens (`invalid_token`) are
/// treated as succeeded so account removal remains idempotent.
pub async fn revoke(http: &reqwest::Client, revoke_url: &str, token: &str) -> Result<()> {
    let res = http.post(revoke_url).form(&[("token", token)]).send().await.map_err(|e| crate::reqwest_err("Google revoke", e))?;
    let status = res.status();
    if status.is_success() {
        return Ok(());
    }
    let bytes = res.bytes().await.map_err(|e| crate::reqwest_err("Google revoke", e))?;
    if status.as_u16() == 400
        && serde_json::from_slice::<TokenResponse>(&bytes).ok().and_then(|b| b.error).as_deref() == Some("invalid_token")
    {
        return Ok(());
    }
    Err(Error::Other(format!("Google revoke failed (HTTP {})", status.as_u16())))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use std::collections::HashMap;
    use std::sync::Arc;
    use std::time::Duration;

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use wiremock::matchers::{body_string_contains, header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;

    fn test_client() -> GoogleClient {
        GoogleClient::new("12345-test.apps.googleusercontent.com", "GOCSPX-top-secret-value")
    }

    fn fake_jwt(payload: serde_json::Value) -> String {
        let hdr = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(br#"{"alg":"RS256","typ":"JWT"}"#);
        let body = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(serde_json::to_vec(&payload).unwrap());
        format!("{hdr}.{body}.fakesig")
    }

    #[test]
    fn exact_scope_string_matches_verification_rules() {
        assert_eq!(
            SCOPES,
            "openid email https://www.googleapis.com/auth/gmail.modify https://www.googleapis.com/auth/gmail.settings.basic"
        );
        assert!(!SCOPES.contains("mail.google.com"));
        assert!(!SCOPES.contains("gmail.settings.sharing"));
    }

    #[test]
    fn built_in_is_false_without_compile_time_env_vars() {
        let expected = option_env!("PENMAIL_GOOGLE_CLIENT_ID").is_some_and(|s| !s.is_empty())
            && option_env!("PENMAIL_GOOGLE_CLIENT_SECRET").is_some_and(|s| !s.is_empty());
        assert_eq!(built_in(), expected);
        assert_eq!(GoogleClient::built_in().is_some(), expected);
        assert_eq!(crate::provider_available(pm_core::ProviderKind::Gmail), expected);
        if !expected {
            assert!(!built_in());
            assert!(!crate::provider_available(pm_core::ProviderKind::Gmail));
        }
    }

    #[test]
    fn authorize_url_shape_defaults_consent_hints_and_redaction() {
        let client = test_client();
        let a = Attempt::new(&client, "http://127.0.0.1:53682", Some("  alex@northwind.example  "), false).unwrap();
        let u = url::Url::parse(&a.url).unwrap();
        assert_eq!(u.scheme(), "https");
        assert_eq!(u.host_str(), Some("accounts.google.com"));
        assert_eq!(u.path(), "/o/oauth2/v2/auth");
        let q: HashMap<_, _> = u.query_pairs().into_owned().collect();
        assert_eq!(q["client_id"], client.id);
        assert_eq!(q["redirect_uri"], "http://127.0.0.1:53682");
        assert_eq!(q["response_type"], "code");
        assert_eq!(q["scope"], SCOPES);
        assert_eq!(q["state"], a.state);
        assert_eq!(q["code_challenge_method"], "S256");
        assert_eq!(q["code_challenge"], pm_crypto::b64url(&pm_crypto::sha256(a.verifier().as_bytes())));
        assert_eq!(q["access_type"], "offline");
        assert_eq!(q["include_granted_scopes"], "true");
        assert_eq!(q.get("login_hint").map(String::as_str), Some("alex@northwind.example"));
        assert!(!q.contains_key("prompt"), "no prompt by default");
        // No secret in URL or Debug output.
        assert!(!a.url.contains(&client.secret));
        assert!(!a.url.contains("client_secret"));
        assert!(!format!("{client:?}").contains(&client.secret));
        assert!(format!("{client:?}").contains("[redacted]"));
        assert!(!format!("{a:?}").contains(a.verifier()));
        assert!(!format!("{a:?}").contains(&client.secret));
        assert!(!format!("{a:?}").contains("alex@northwind.example"));

        // consent = true sets prompt=consent.
        let with_consent = Attempt::new(&client, "http://127.0.0.1:53682", None, true).unwrap();
        let q2: HashMap<_, _> = url::Url::parse(&with_consent.url).unwrap().query_pairs().into_owned().collect();
        assert_eq!(q2.get("prompt").map(String::as_str), Some("consent"));
        assert!(!q2.contains_key("login_hint"));

        // Invalid hints are omitted cleanly.
        for bad in [None, Some(""), Some("   "), Some("not-an-email"), Some("bad@localhost")] {
            let att = Attempt::new(&client, "http://127.0.0.1:53682", bad, false).unwrap();
            let qb: HashMap<_, _> = url::Url::parse(&att.url).unwrap().query_pairs().into_owned().collect();
            assert!(!qb.contains_key("login_hint"), "invalid hint {bad:?} must not be sent");
            assert!(!qb.contains_key("prompt"), "no prompt without consent=true");
        }
    }

    #[test]
    fn accept_redirect_handles_code_cancel_state_mismatch_and_errors() {
        let client = test_client();
        let a = Attempt::new(&client, "http://127.0.0.1:1234", None, false).unwrap();

        assert_eq!(
            a.accept_redirect(&format!("code=auth-code-1&state={}", a.state)).unwrap(),
            RedirectOutcome::Code(Zeroizing::new("auth-code-1".into()))
        );
        assert_eq!(
            a.accept_redirect(&format!("error=access_denied&state={}", a.state)).unwrap(),
            RedirectOutcome::Cancelled("access_denied".into())
        );
        // State mismatch fails even on access_denied.
        assert!(a.accept_redirect("error=access_denied&state=wrong").is_err());
        assert!(a.accept_redirect("code=auth-code-1&state=wrong").is_err());
        // Missing state fails on code.
        assert!(a.accept_redirect("code=auth-code-1").is_err());
        // Empty code fails.
        assert!(a.accept_redirect(&format!("code=&state={}", a.state)).is_err());
        // Other error does not echo error_description.
        let err = a
            .accept_redirect(&format!("error=server_error&error_description=Very+long+secret+for+alex@northwind.example&state={}", a.state))
            .unwrap_err()
            .to_string();
        assert!(err.contains("server_error"), "{err}");
        assert!(!err.contains("Very long"), "{err}");
        assert!(!err.contains("alex@northwind.example"), "{err}");
    }

    #[tokio::test]
    async fn loopback_binds_127_0_0_1_and_renders_google_page() {
        let lb = bind_loopback().await.unwrap();
        assert!(lb.redirect_uri.starts_with("http://127.0.0.1:"), "redirect_uri={}", lb.redirect_uri);
        let port: u16 = lb.redirect_uri.rsplit(':').next().unwrap().parse().unwrap();
        let waiter = tokio::spawn(lb.wait(Duration::from_secs(5)));
        let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        s.write_all(b"GET /?code=g-code&state=g-state HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").await.unwrap();
        let mut resp = String::new();
        s.read_to_string(&mut resp).await.unwrap();
        assert!(resp.starts_with("HTTP/1.1 200"));
        assert!(resp.contains("Penmail · Google"), "{resp}");
        assert!(resp.contains("Signed in to Google"), "{resp}");
        assert!(resp.contains("Signed in to Google. You can close this tab and go back to Penmail."), "{resp}");
        assert_eq!(waiter.await.unwrap().unwrap(), "code=g-code&state=g-state");

        // Error redirect serves cancelled page branded Google.
        let lb2 = bind_loopback().await.unwrap();
        let port2: u16 = lb2.redirect_uri.rsplit(':').next().unwrap().parse().unwrap();
        let waiter2 = tokio::spawn(lb2.wait(Duration::from_secs(5)));
        let mut s2 = tokio::net::TcpStream::connect(("127.0.0.1", port2)).await.unwrap();
        s2.write_all(b"GET /?error=access_denied&state=g2 HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").await.unwrap();
        let mut resp2 = String::new();
        s2.read_to_string(&mut resp2).await.unwrap();
        assert!(resp2.contains("Penmail · Google"), "{resp2}");
        assert!(resp2.contains("Sign-in cancelled"), "{resp2}");
        assert!(!resp2.contains("Signed in to Google"), "{resp2}");
        assert_eq!(waiter2.await.unwrap().unwrap(), "error=access_denied&state=g2");
    }

    #[tokio::test]
    async fn token_exchange_refresh_invalid_grant_partial_scope_and_token_source() {
        let server = MockServer::start().await;
        let client = test_client();
        let id_tok = fake_jwt(serde_json::json!({
            "sub": "109876543210",
            "email": "alex@northwind.example",
            "email_verified": true
        }));

        // 1. Exchange WITH refresh_token and full scopes.
        Mock::given(method("POST"))
            .and(path("/token"))
            .and(body_string_contains("grant_type=authorization_code"))
            .and(body_string_contains("code=code-full"))
            .and(body_string_contains("client_secret=GOCSPX-top-secret-value"))
            .and(body_string_contains("code_verifier="))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "access_token": "ya29.access-1",
                "refresh_token": "1//refresh-1",
                "id_token": id_tok,
                "expires_in": 3600,
                "token_type": "Bearer",
                "scope": SCOPES
            })))
            .mount(&server)
            .await;

        // 2. Exchange WITHOUT refresh_token (triggers consent escalation in worker).
        Mock::given(method("POST"))
            .and(path("/token"))
            .and(body_string_contains("code=code-no-rt"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "access_token": "ya29.access-no-rt",
                "expires_in": 3600,
                "scope": SCOPES
            })))
            .mount(&server)
            .await;

        // 3. Exchange with PARTIAL scope (missing gmail.settings.basic, then missing gmail.modify).
        Mock::given(method("POST"))
            .and(path("/token"))
            .and(body_string_contains("code=code-no-filters"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "access_token": "ya29.access-nofilt",
                "refresh_token": "1//refresh-nofilt",
                "expires_in": 3600,
                "scope": "openid email https://www.googleapis.com/auth/gmail.modify"
            })))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/token"))
            .and(body_string_contains("code=code-no-modify"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "access_token": "ya29.access-nomod",
                "refresh_token": "1//refresh-nomod",
                "expires_in": 3600,
                "scope": "openid email"
            })))
            .mount(&server)
            .await;

        // 4. Refresh succeeds and rotates token.
        Mock::given(method("POST"))
            .and(path("/token"))
            .and(body_string_contains("grant_type=refresh_token"))
            .and(body_string_contains("refresh_token=1%2F%2Frefresh-1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "access_token": "ya29.access-2",
                "refresh_token": "1//refresh-2",
                "expires_in": 3600,
                "scope": SCOPES
            })))
            .mount(&server)
            .await;

        // 5. Refresh with revoked/expired Testing token -> invalid_grant -> Error::Login.
        Mock::given(method("POST"))
            .and(path("/token"))
            .and(body_string_contains("refresh_token=1%2F%2Frefresh-2"))
            .respond_with(ResponseTemplate::new(400).set_body_json(serde_json::json!({
                "error": "invalid_grant",
                "error_description": "Token has been expired or revoked."
            })))
            .mount(&server)
            .await;

        // 6. invalid_client error mapping.
        Mock::given(method("POST"))
            .and(path("/token"))
            .and(body_string_contains("code=code-bad-client"))
            .respond_with(ResponseTemplate::new(401).set_body_json(serde_json::json!({
                "error": "invalid_client",
                "error_description": "Unauthorized"
            })))
            .mount(&server)
            .await;

        let http = reqwest::Client::new();
        let url = format!("{}/token", server.uri());
        let attempt = Attempt::new(&client, "http://127.0.0.1:4321", None, false).unwrap();

        let t1 = exchange(&http, &url, &client, &attempt, "code-full").await.unwrap();
        assert_eq!(t1.access.as_str(), "ya29.access-1");
        assert_eq!(t1.refresh.as_deref().map(String::as_str), Some("1//refresh-1"));
        assert!(t1.has_modify());
        assert!(t1.has_settings_basic());
        let dbg = format!("{t1:?}");
        assert!(!dbg.contains("ya29.access-1"));
        assert!(!dbg.contains("1//refresh-1"));

        let t_no_rt = exchange(&http, &url, &client, &attempt, "code-no-rt").await.unwrap();
        assert!(t_no_rt.refresh.is_none());

        let t_no_filt = exchange(&http, &url, &client, &attempt, "code-no-filters").await.unwrap();
        assert!(t_no_filt.has_modify());
        assert!(!t_no_filt.has_settings_basic());

        let t_no_mod = exchange(&http, &url, &client, &attempt, "code-no-modify").await.unwrap();
        assert!(!t_no_mod.has_modify());

        let bad_client = exchange(&http, &url, &client, &attempt, "code-bad-client").await.unwrap_err();
        assert_eq!(bad_client.to_string(), "this build's Google client is invalid");

        // TokenSource: refresh, cache, write-back rotated refresh token, and invalid_grant -> Login.
        let secrets: pm_crypto::keychain::Shared = Arc::new(pm_crypto::keychain::Memory::new());
        secrets.set("svc", "alex@northwind.example", b"1//refresh-1", pm_crypto::keychain::Scope::Device).unwrap();
        let src = TokenSource::google(http, url, client, secrets.clone(), "svc".into(), "alex@northwind.example".into());
        assert!(!format!("{src:?}").contains("GOCSPX"));
        assert_eq!(src.access(false).await.unwrap().as_str(), "ya29.access-2");
        // Cached within 60 s window: second call does not hit endpoint again.
        assert_eq!(src.access(false).await.unwrap().as_str(), "ya29.access-2");
        let stored = secrets.get("svc", "alex@northwind.example", pm_crypto::keychain::Scope::Device).unwrap().unwrap();
        assert_eq!(stored.as_slice(), b"1//refresh-2");
        // Forced refresh hits invalid_grant -> Error::Login("Google needs you to sign in again").
        let err = src.access(true).await.unwrap_err();
        match err {
            Error::Login(msg) => assert_eq!(msg, "Google needs you to sign in again"),
            other => panic!("expected Error::Login, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn identify_decodes_id_token_checks_profile_and_no_gmail_and_sub_mismatch() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/profile-ok"))
            .and(header("authorization", "Bearer ya29.good"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "emailAddress": "alex@northwind.example",
                "historyId": "90210"
            })))
            .mount(&server)
            .await;

        Mock::given(method("GET"))
            .and(path("/profile-no-gmail"))
            .respond_with(ResponseTemplate::new(400).set_body_json(serde_json::json!({
                "error": {
                    "code": 400,
                    "message": "Mail service not enabled",
                    "status": "FAILED_PRECONDITION",
                    "errors": [{
                        "domain": "global",
                        "reason": "failedPrecondition",
                        "message": "Mail service not enabled"
                    }]
                }
            })))
            .mount(&server)
            .await;

        let http = reqwest::Client::new();
        let id_tok = fake_jwt(serde_json::json!({
            "sub": "sub-alice-1",
            "email": "alex@northwind.example",
            "email_verified": "true"
        }));
        let tokens = Tokens {
            access: Zeroizing::new("ya29.good".into()),
            refresh: Some(Zeroizing::new("1//rt".into())),
            id_token: Some(Zeroizing::new(id_tok)),
            expires_at: 9999999999,
            granted: BTreeSet::new(),
        };

        let ident = identify(&http, &format!("{}/profile-ok", server.uri()), &tokens).await.unwrap();
        assert_eq!(ident.sub, "sub-alice-1");
        assert_eq!(ident.email, "alex@northwind.example");
        assert!(ident.email_verified);
        assert_eq!(ident.history_id, "90210");

        // Reconnect sub match vs mismatch.
        assert!(verify_reconnect_account(Some("sub-alice-1"), "alex@northwind.example", &ident).is_ok());
        let mismatch = verify_reconnect_account(Some("sub-other-2"), "jordan@brightwater.example", &ident).unwrap_err();
        assert_eq!(mismatch, "You signed in as alex@northwind.example. This mailbox is jordan@brightwater.example.");
        // Without a local sub (synced from another Mac), falls back to case-insensitive email match.
        assert!(verify_reconnect_account(None, "ALEX@NORTHWIND.EXAMPLE", &ident).is_ok());
        assert!(verify_reconnect_account(None, "jordan@brightwater.example", &ident).is_err());

        // Google account without Gmail (e.g. Workspace account with Gmail disabled).
        let no_gmail = identify(&http, &format!("{}/profile-no-gmail", server.uri()), &tokens).await.unwrap_err();
        assert_eq!(no_gmail.to_string(), "This Google account has no Gmail mailbox");
    }

    #[tokio::test]
    async fn revoke_posts_token_and_treats_invalid_token_as_ok() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/revoke"))
            .and(body_string_contains("token=1%2F%2Factive-rt"))
            .respond_with(ResponseTemplate::new(200))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/revoke"))
            .and(body_string_contains("token=1%2F%2Falready-gone"))
            .respond_with(ResponseTemplate::new(400).set_body_json(serde_json::json!({
                "error": "invalid_token"
            })))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/revoke"))
            .and(body_string_contains("token=1%2F%2Fboom"))
            .respond_with(ResponseTemplate::new(500).set_body_string("internal error"))
            .mount(&server)
            .await;

        let http = reqwest::Client::new();
        let url = format!("{}/revoke", server.uri());
        revoke(&http, &url, "1//active-rt").await.unwrap();
        revoke(&http, &url, "1//already-gone").await.unwrap();
        assert!(revoke(&http, &url, "1//boom").await.is_err());
    }

    #[tokio::test]
    async fn no_mail_text_or_address_leaks_through_any_error_path() {
        let server = MockServer::start().await;
        let client = test_client();
        let canary_subject = "QuarterlyMergerCanary94821";
        let canary_email = "canary-mailbox@secret-firm.example";
        let canary_query = "rfc822msgid:canary-id-7731";

        Mock::given(method("POST"))
            .and(path("/token-err"))
            .respond_with(ResponseTemplate::new(400).set_body_json(serde_json::json!({
                "error": format!("bad_{canary_email}"),
                "error_description": format!("Failed for {canary_subject} from {canary_email}")
            })))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/token-garbage"))
            .respond_with(ResponseTemplate::new(502).set_body_string(format!("<html>{canary_subject} {canary_email}</html>")))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/profile-err"))
            .respond_with(ResponseTemplate::new(500).set_body_json(serde_json::json!({
                "error": {
                    "code": 500,
                    "message": format!("Backend failure for {canary_email} subject={canary_subject} q={canary_query}")
                }
            })))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/revoke-err"))
            .respond_with(ResponseTemplate::new(500).set_body_string(format!("Revoke failed: {canary_email} {canary_subject}")))
            .mount(&server)
            .await;

        let http = reqwest::Client::new();
        let attempt = Attempt::new(&client, "http://127.0.0.1:4321", Some(canary_email), false).unwrap();

        let mut errors: Vec<Error> = Vec::new();
        // 1. Redirect error with canary in error & error_description.
        errors.push(
            attempt
                .accept_redirect(&format!("error={canary_email}&error_description={canary_subject}+{canary_query}&state={}", attempt.state))
                .unwrap_err(),
        );
        // 2. Token endpoint OAuth error.
        errors.push(exchange(&http, &format!("{}/token-err?q={canary_query}", server.uri()), &client, &attempt, "c").await.unwrap_err());
        // 3. Token endpoint non-JSON body.
        errors.push(
            exchange(&http, &format!("{}/token-garbage?from={canary_email}", server.uri()), &client, &attempt, "c").await.unwrap_err(),
        );
        // 4. Network error carrying canary in URL query (verifies reqwest::Error::without_url()).
        errors.push(
            fetch_profile(&http, &format!("http://127.0.0.1:1/profile?q=from:{canary_email}+{canary_subject}+{canary_query}"), "tok")
                .await
                .unwrap_err(),
        );
        // 5. Profile 500 echoing canary in error.message.
        errors.push(fetch_profile(&http, &format!("{}/profile-err?q={canary_query}", server.uri()), "tok").await.unwrap_err());
        // 6. Malformed ID token containing canary.
        errors.push(decode_id_token(&format!("bad.{canary_subject}.{canary_email}")).unwrap_err());
        // 7. Revoke error echoing canary.
        errors.push(revoke(&http, &format!("{}/revoke-err?email={canary_email}", server.uri()), canary_subject).await.unwrap_err());

        for err in errors {
            let disp = err.to_string();
            let dbg = format!("{err:?}");
            for needle in [canary_subject, canary_email, canary_query, client.secret.as_str()] {
                assert!(!disp.contains(needle), "leaked `{needle}` in Display: {disp}");
                assert!(!dbg.contains(needle), "leaked `{needle}` in Debug: {dbg}");
            }
        }
    }
}
