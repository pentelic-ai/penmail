use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

/// `/auth/app/exchange` and `/auth/refresh`.
#[derive(Clone, Deserialize)]
pub struct Tokens {
    pub access_token: String,
    pub refresh_token: String,
    #[serde(default)]
    pub device_id: Option<String>,
    /// Seconds the access token lives; BUILD.md says 15 minutes.
    #[serde(default = "default_expires_in")]
    pub expires_in: u64,
}

fn default_expires_in() -> u64 {
    15 * 60
}

impl std::fmt::Debug for Tokens {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tokens").field("device_id", &self.device_id).field("expires_in", &self.expires_in).finish_non_exhaustive()
    }
}

impl Tokens {
    pub(crate) fn refresh_secret(&self) -> Zeroizing<String> {
        Zeroizing::new(self.refresh_token.clone())
    }
}

/// What the app tells the cloud about this Mac. No identifiers beyond these.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceInfo {
    pub name: String,
    pub model: String,
    pub os: String,
    pub app_version: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct User {
    pub id: String,
    pub email: String,
    #[serde(default)]
    pub name: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
pub struct PlanLimits {
    /// `null` means unlimited (Plus).
    pub devices: Option<u32>,
    pub mailboxes: Option<u32>,
    pub provider_rules: Option<u32>,
}

/// `GET /v1/me`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Me {
    pub user: User,
    /// `free` or `plus`.
    pub plan: String,
    pub plan_limits: PlanLimits,
    #[serde(default)]
    pub founder: bool,
    #[serde(default)]
    pub devices_used: u32,
}

impl Me {
    pub fn is_plus(&self) -> bool {
        self.plan == "plus"
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Device {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub os: Option<String>,
    #[serde(default)]
    pub app_version: Option<String>,
    #[serde(default)]
    pub last_seen_at: Option<String>,
    #[serde(default)]
    pub current: bool,
}

/// `GET /v1/vault`: the end-to-end encrypted blob, opaque to the server.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Vault {
    pub version: i64,
    pub blob_b64: String,
    #[serde(default)]
    pub key_wrap_b64: Option<String>,
}

/// `POST /v1/limits/mailbox` and `/limits/rules`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
pub struct LimitCheck {
    pub allowed: bool,
    pub limit: Option<u32>,
}
