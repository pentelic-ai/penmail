use std::sync::Arc;
use std::time::{Duration, Instant};

use pm_crypto::keychain::{Scope, SecretStore, items};
use reqwest::{Method, StatusCode};
use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio::sync::Mutex;
use zeroize::Zeroizing;

use crate::types::{Device, DeviceInfo, LimitCheck, Me, Pairing, Tokens, Vault};
use crate::{Callback, Error, Flavor, Result, SignIn};

/// Refresh this long before the access token's stated expiry.
const REFRESH_EARLY: Duration = Duration::from_secs(60);
const TIMEOUT: Duration = Duration::from_secs(30);

/// Where the refresh token is kept. [`TokenStore::keychain`] in the app; [`TokenStore::memory`]
/// in tests and headless runs.
#[derive(Clone, Debug)]
pub struct TokenStore {
    secrets: Arc<dyn SecretStore>,
    service: String,
}

impl TokenStore {
    pub fn new(secrets: Arc<dyn SecretStore>, flavor: Flavor) -> Self {
        Self { secrets, service: items::refresh_token(flavor.name()) }
    }

    pub fn keychain(flavor: Flavor) -> Self {
        Self::new(pm_crypto::keychain::system(), flavor)
    }

    pub fn memory(flavor: Flavor) -> Self {
        Self::new(Arc::new(pm_crypto::keychain::Memory::new()), flavor)
    }

    fn load(&self) -> Result<Option<(Zeroizing<String>, Option<String>)>> {
        let Some(raw) = self.secrets.get(&self.service, "refresh", Scope::Device)? else {
            return Ok(None);
        };
        let s = String::from_utf8(raw.to_vec()).map_err(|_| Error::Decode("stored token".into()))?;
        // Stored as `<device id>\n<refresh token>`.
        Ok(Some(match s.split_once('\n') {
            Some((dev, tok)) => (Zeroizing::new(tok.to_owned()), Some(dev.to_owned()).filter(|d| !d.is_empty())),
            None => (Zeroizing::new(s), None),
        }))
    }

    fn save(&self, refresh: &str, device_id: Option<&str>) -> Result<()> {
        let v = Zeroizing::new(format!("{}\n{refresh}", device_id.unwrap_or("")));
        Ok(self.secrets.set(&self.service, "refresh", v.as_bytes(), Scope::Device)?)
    }

    fn clear(&self) -> Result<()> {
        Ok(self.secrets.delete(&self.service, "refresh", Scope::Device)?)
    }

    /// Whether a refresh token is stored (the app was signed in).
    pub fn has_session(&self) -> bool {
        matches!(self.load(), Ok(Some(_)))
    }
}

/// The signed-in state in memory.
#[derive(Default)]
pub struct Session {
    access: Option<Zeroizing<String>>,
    expires: Option<Instant>,
    pub device_id: Option<String>,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session").field("device_id", &self.device_id).field("has_access", &self.access.is_some()).finish()
    }
}

/// The cloud API client. Cheap to clone; clones share the session.
#[derive(Clone, Debug)]
pub struct Client {
    http: reqwest::Client,
    base: String,
    tokens: TokenStore,
    session: Arc<Mutex<Session>>,
}

#[derive(serde::Deserialize)]
struct ApiError {
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    message: Option<String>,
}

impl Client {
    /// A client for `flavor` (honours `CLOUD_URL`).
    pub fn new(flavor: Flavor, tokens: TokenStore) -> Result<Self> {
        Self::with_base(flavor.api_base(), tokens)
    }

    /// A client for an explicit API origin (tests, local servers).
    pub fn with_base(base: impl Into<String>, tokens: TokenStore) -> Result<Self> {
        let http = reqwest::Client::builder()
            .timeout(TIMEOUT)
            .user_agent(format!("Penmail/{}", crate::APP_VERSION))
            .build()
            .map_err(|e| Error::Network(e.to_string()))?;
        Ok(Self { http, base: base.into().trim_end_matches('/').to_owned(), tokens, session: Arc::new(Mutex::new(Session::default())) })
    }

    pub fn base(&self) -> &str {
        &self.base
    }

    fn url(&self, path: &str) -> String {
        format!("{}/v1{path}", self.base)
    }

    /// `GET /v1/healthz` (public).
    pub async fn healthz(&self) -> Result<bool> {
        let r = self.http.get(self.url("/healthz")).send().await?;
        Ok(r.status().is_success())
    }

    /// Whether a refresh token is stored.
    pub fn has_session(&self) -> bool {
        self.tokens.has_session()
    }

    async fn adopt(&self, t: &Tokens) -> Result<()> {
        let mut s = self.session.lock().await;
        if t.device_id.is_some() {
            s.device_id = t.device_id.clone();
        }
        self.tokens.save(&t.refresh_secret(), s.device_id.as_deref())?;
        s.access = Some(Zeroizing::new(t.access_token.clone()));
        s.expires = Some(Instant::now() + Duration::from_secs(t.expires_in).saturating_sub(REFRESH_EARLY));
        Ok(())
    }

    /// Step 3 of sign-in: trades the callback's code for tokens and stores the refresh token.
    pub async fn exchange(&self, attempt: &SignIn, callback: &Callback, device: &DeviceInfo) -> Result<()> {
        #[derive(Serialize)]
        struct Body<'a> {
            code: &'a str,
            code_verifier: &'a str,
            device: &'a DeviceInfo,
        }
        let r = self
            .http
            .post(self.url("/auth/app/exchange"))
            .json(&Body { code: &callback.code, code_verifier: attempt.verifier(), device })
            .send()
            .await?;
        let t: Tokens = decode(r).await?;
        self.adopt(&t).await
    }

    /// Swaps the stored refresh token for a new pair (rotation). A refused refresh signs out.
    pub async fn refresh(&self) -> Result<()> {
        let Some((refresh, device)) = self.tokens.load()? else {
            return Err(Error::SignedOut);
        };
        {
            let mut s = self.session.lock().await;
            if s.device_id.is_none() {
                s.device_id = device;
            }
        }
        let r = self.http.post(self.url("/auth/refresh")).json(&serde_json::json!({ "refresh_token": refresh.as_str() })).send().await?;
        if matches!(r.status(), StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN | StatusCode::BAD_REQUEST) {
            // Revoked, expired or reused: the family is gone server-side.
            self.forget().await?;
            return Err(Error::SignedOut);
        }
        let t: Tokens = decode(r).await?;
        self.adopt(&t).await
    }

    /// A valid access token, refreshing first when it's missing or about to expire.
    async fn access_token(&self) -> Result<Zeroizing<String>> {
        {
            let s = self.session.lock().await;
            if let (Some(a), Some(exp)) = (&s.access, s.expires)
                && Instant::now() < exp
            {
                return Ok(a.clone());
            }
        }
        self.refresh().await?;
        let s = self.session.lock().await;
        s.access.clone().ok_or(Error::SignedOut)
    }

    /// An authorised request: refreshes before expiry and retries once after a 401.
    async fn authed<B: Serialize + ?Sized>(
        &self,
        method: Method,
        path: &str,
        body: Option<&B>,
        if_match: Option<i64>,
    ) -> Result<reqwest::Response> {
        let mut retried = false;
        loop {
            let token = self.access_token().await?;
            let mut req = self.http.request(method.clone(), self.url(path)).bearer_auth(token.as_str());
            if let Some(b) = body {
                req = req.json(b);
            }
            if let Some(v) = if_match {
                req = req.header(reqwest::header::IF_MATCH, v.to_string());
            }
            let r = req.send().await?;
            if r.status() == StatusCode::UNAUTHORIZED && !retried {
                retried = true;
                self.session.lock().await.access = None;
                continue;
            }
            return Ok(r);
        }
    }

    async fn get_json<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        decode(self.authed::<()>(Method::GET, path, None, None).await?).await
    }

    async fn post_json<B: Serialize, T: DeserializeOwned>(&self, path: &str, body: &B) -> Result<T> {
        decode(self.authed(Method::POST, path, Some(body), None).await?).await
    }

    /// `GET /v1/me`.
    pub async fn me(&self) -> Result<Me> {
        self.get_json("/me").await
    }

    /// `GET /v1/devices`.
    pub async fn devices(&self) -> Result<Vec<Device>> {
        #[derive(serde::Deserialize)]
        #[serde(untagged)]
        enum Devices {
            Wrapped { devices: Vec<Device> },
            Bare(Vec<Device>),
        }
        Ok(match self.get_json::<Devices>("/devices").await? {
            Devices::Wrapped { devices } | Devices::Bare(devices) => devices,
        })
    }

    /// `DELETE /v1/devices/{id}`: signs another device out (its slot frees at once).
    pub async fn remove_device(&self, id: &str) -> Result<()> {
        let r = self.authed::<()>(Method::DELETE, &format!("/devices/{id}"), None, None).await?;
        check(r).await.map(|_| ())
    }

    /// `POST /v1/limits/mailbox`: may this account have `count` mailboxes?
    pub async fn check_mailbox_limit(&self, count: u32) -> Result<LimitCheck> {
        self.post_json("/limits/mailbox", &serde_json::json!({ "count": count })).await
    }

    /// `POST /v1/limits/rules`: may this account have `count` provider rules?
    pub async fn check_rules_limit(&self, count: u32) -> Result<LimitCheck> {
        self.post_json("/limits/rules", &serde_json::json!({ "count": count })).await
    }

    /// `POST /v1/billing/checkout`: the Polar checkout URL for Penmail Plus.
    pub async fn checkout_url(&self) -> Result<String> {
        self.post_json::<_, UrlBody>("/billing/checkout", &serde_json::json!({})).await.map(|u| u.url)
    }

    /// `POST /v1/billing/portal`: the Polar customer portal (404 `no_billing_account` before the
    /// first checkout).
    pub async fn portal_url(&self) -> Result<String> {
        self.post_json::<_, UrlBody>("/billing/portal", &serde_json::json!({})).await.map(|u| u.url)
    }

    /// `POST /v1/crash` (anonymous, opt-in): no token is sent. The server refuses anything with
    /// an `@` in it.
    pub async fn crash(&self, report: &serde_json::Value) -> Result<()> {
        let r = self.http.post(self.url("/crash")).json(report).send().await?;
        check(r).await.map(|_| ())
    }

    // ── pairing ("Approve from another device") ──

    /// New device: opens a slot with the commitment to its ephemeral key. Returns its id.
    pub async fn pairing_open(&self, commitment: &[u8; 32], device_name: &str) -> Result<String> {
        #[derive(serde::Deserialize)]
        struct Id {
            id: String,
        }
        let body = serde_json::json!({ "commitment": b64(commitment), "device_name": device_name });
        self.post_json::<_, Id>("/pairing", &body).await.map(|i| i.id)
    }

    /// Open slots from this account's other devices.
    pub async fn pairings(&self) -> Result<Vec<Pairing>> {
        self.get_json("/pairing").await
    }

    /// One slot. `None` once it expired or was cleared.
    pub async fn pairing(&self, id: &str) -> Result<Option<Pairing>> {
        let r = self.authed::<()>(Method::GET, &format!("/pairing/{id}"), None, None).await?;
        if r.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        decode(r).await.map(Some)
    }

    /// Unlocked device: posts its ephemeral public key.
    pub async fn pairing_respond(&self, id: &str, public: &[u8; 32]) -> Result<Pairing> {
        self.post_json(&format!("/pairing/{id}/respond"), &serde_json::json!({ "public_key": b64(public) })).await
    }

    /// New device: reveals its public key.
    pub async fn pairing_reveal(&self, id: &str, public: &[u8; 32]) -> Result<Pairing> {
        self.post_json(&format!("/pairing/{id}/reveal"), &serde_json::json!({ "public_key": b64(public) })).await
    }

    /// Unlocked device, after the person compared codes: the vault key sealed to the new device.
    pub async fn pairing_approve(&self, id: &str, sealed: &[u8]) -> Result<Pairing> {
        self.post_json(&format!("/pairing/{id}/approve"), &serde_json::json!({ "sealed": b64(sealed) })).await
    }

    /// Either side cancels, or the new device clears the slot once unlocked.
    pub async fn pairing_cancel(&self, id: &str) -> Result<()> {
        let r = self.authed::<()>(Method::DELETE, &format!("/pairing/{id}"), None, None).await?;
        if r.status() == StatusCode::NOT_FOUND {
            return Ok(());
        }
        check(r).await.map(|_| ())
    }

    /// `GET /v1/vault`. `None` when the account has no vault yet.
    pub async fn vault(&self) -> Result<Option<Vault>> {
        let r = self.authed::<()>(Method::GET, "/vault", None, None).await?;
        if r.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        decode(r).await.map(Some)
    }

    /// `PUT /v1/vault` with `If-Match`; [`Error::VaultConflict`] on 409. Returns the new version.
    pub async fn put_vault(&self, expected_version: i64, blob_b64: &str, key_wrap_b64: Option<&str>) -> Result<i64> {
        let body = serde_json::json!({ "blob_b64": blob_b64, "key_wrap_b64": key_wrap_b64 });
        let r = self.authed(Method::PUT, "/vault", Some(&body), Some(expected_version)).await?;
        if r.status() == StatusCode::CONFLICT {
            return Err(Error::VaultConflict);
        }
        #[derive(serde::Deserialize)]
        struct V {
            version: i64,
        }
        Ok(decode::<V>(r).await?.version)
    }

    /// `POST /v1/activity/ping`: the once-a-day active flag.
    pub async fn ping(&self) -> Result<()> {
        let body = serde_json::json!({ "app_version": crate::APP_VERSION });
        let r = self.authed(Method::POST, "/activity/ping", Some(&body), None).await?;
        check(r).await.map(|_| ())
    }

    /// `POST /v1/auth/logout` (revokes this device), then forgets the tokens either way.
    pub async fn sign_out(&self) -> Result<()> {
        let res = match self.access_token().await {
            Ok(_) => self.authed(Method::POST, "/auth/logout", Some(&serde_json::json!({})), None).await.map(|_| ()),
            Err(e) => Err(e),
        };
        self.forget().await?;
        match res {
            Ok(()) | Err(Error::SignedOut) => Ok(()),
            Err(Error::Network(_)) => Ok(()),
            Err(e) => Err(e),
        }
    }

    /// `DELETE /v1/me`: permanently deletes the Pentelic account, vault blob and device list,
    /// then forgets local tokens. Mailboxes on providers are never touched.
    pub async fn delete_account(&self) -> Result<()> {
        let r = self.authed::<()>(Method::DELETE, "/me", None, None).await?;
        check(r).await?;
        self.forget().await
    }

    /// Clears the in-memory access token and deletes the stored refresh token locally (no network).
    pub async fn forget(&self) -> Result<()> {
        *self.session.lock().await = Session::default();
        self.tokens.clear()
    }
}

#[derive(serde::Deserialize)]
struct UrlBody {
    url: String,
}

fn b64(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

async fn check(r: reqwest::Response) -> Result<reqwest::Response> {
    let status = r.status();
    if status.is_success() {
        return Ok(r);
    }
    let text = r.text().await.unwrap_or_default();
    let parsed: Option<ApiError> = serde_json::from_str(&text).ok();
    let code = parsed.as_ref().and_then(|e| e.error.clone());
    let message =
        parsed.and_then(|e| e.message.or(e.error)).unwrap_or_else(|| text.chars().take(200).collect::<String>()).trim().to_owned();
    if status == StatusCode::UNAUTHORIZED {
        return Err(Error::SignedOut);
    }
    if status == StatusCode::FORBIDDEN && code.as_deref() == Some("device_limit") {
        let limit = serde_json::from_str::<serde_json::Value>(&text).ok().and_then(|v| v["limit"].as_u64()).unwrap_or(2) as u32;
        return Err(Error::DeviceLimit { limit });
    }
    Err(Error::Api { status: status.as_u16(), code, message: if message.is_empty() { status.to_string() } else { message } })
}

async fn decode<T: DeserializeOwned>(r: reqwest::Response) -> Result<T> {
    let r = check(r).await?;
    let bytes = r.bytes().await?;
    serde_json::from_slice(&bytes).map_err(|e| Error::Decode(e.to_string()))
}

#[cfg(test)]
mod tests;
