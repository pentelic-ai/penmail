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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct User {
    pub id: String,
    pub email: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub created_at: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanLimits {
    /// `null` means unlimited (Plus).
    pub devices: Option<u32>,
    pub mailboxes: Option<u32>,
    pub provider_rules: Option<u32>,
}

/// `GET /v1/me`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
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

    /// "Free" or "Plus", for badges.
    pub fn plan_name(&self) -> &'static str {
        if self.is_plus() { "Plus" } else { "Free" }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Device {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub created_at: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub os: Option<String>,
    #[serde(default)]
    pub app_version: Option<String>,
    #[serde(default)]
    pub last_seen_at: Option<String>,
    #[serde(default)]
    pub revoked_at: Option<String>,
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

/// Where a pairing slot is (`/v1/pairing`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PairingState {
    /// The new device opened it with its commitment.
    Waiting,
    /// An unlocked device posted its public key.
    Responded,
    /// The new device revealed its public key.
    Revealed,
    /// The unlocked device sealed the vault key to the new one.
    Approved,
}

/// A pairing slot: "Approve from another device". Keys and the sealed vault key are base64.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Pairing {
    pub id: String,
    pub state: PairingState,
    #[serde(default)]
    pub device_name: String,
    #[serde(default)]
    pub commitment: Option<String>,
    #[serde(default)]
    pub responder_key: Option<String>,
    #[serde(default)]
    pub initiator_key: Option<String>,
    /// Only ever returned to the device that opened the slot.
    #[serde(default)]
    pub sealed: Option<String>,
    #[serde(default)]
    pub expires_in: i64,
}
