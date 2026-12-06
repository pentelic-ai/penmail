//! Client for the Pentelic cloud API (`/v1`), per `pentelic.ai/docs/BUILD.md`.
//!
//! **Sign-in** (OAuth-style, public client with PKCE):
//!
//! 1. [`SignIn::start`] makes a PKCE verifier, its S256 challenge and a random `state`, and gives
//!    the URL to open in the browser: `https://pentelic.ai/sign-in?client=penmail&state=…&code_challenge=…&device=…`.
//! 2. After sign-in the site redirects to `penmail://auth/callback?code=…&state=…` (staging:
//!    `penmail-dev://`). The app receives it as an Apple Event and calls
//!    [`SignIn::accept_callback`], which checks the scheme, path and `state`.
//! 3. [`Client::exchange`] posts the code with the verifier to `/v1/auth/app/exchange` and gets
//!    an access token (15 min) and a rotating refresh token.
//! 4. The refresh token goes to the Keychain (this device only); [`Client`] refreshes the
//!    access token on its own before it expires, and once on a 401.
//!
//! The flavour ([`Flavor`]) fixes the API, the site, the URL scheme and the client id. The
//! `CLOUD_URL` environment variable overrides the API base (local servers, tests).

mod client;
mod flavor;
mod pkce;
mod types;

pub use client::{Client, Session, TokenStore};
pub use flavor::Flavor;
pub use pkce::{Callback, SignIn};
pub use types::{Device, DeviceInfo, LimitCheck, Me, Pairing, PairingState, PlanLimits, Tokens, User, Vault};

/// The version Penmail reports to the cloud (User-Agent, activity ping): `PENMAIL_VERSION` at
/// build time (set by `scripts/bundle.sh` and `scripts/release.sh`), else the crate version.
pub const APP_VERSION: &str = match option_env!("PENMAIL_VERSION") {
    Some(v) => v,
    None => env!("CARGO_PKG_VERSION"),
};

/// Errors from the cloud client.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("couldn't reach Pentelic: {0}")]
    Network(String),
    #[error("Pentelic answered {status}: {message}")]
    Api { status: u16, code: Option<String>, message: String },
    #[error("you're signed out")]
    SignedOut,
    #[error("the sign-in link didn't match this attempt")]
    StateMismatch,
    #[error("that isn't a Penmail sign-in link")]
    BadCallback,
    #[error("sign-in was cancelled or refused: {0}")]
    Denied(String),
    #[error("someone else changed the vault first")]
    VaultConflict,
    /// `403 device_limit` at sign-in: the plan's devices are all signed in.
    #[error("your plan allows {limit} devices, and they're all signed in")]
    DeviceLimit { limit: u32 },
    #[error("keychain: {0}")]
    Keychain(#[from] pm_crypto::Error),
    #[error("unexpected response: {0}")]
    Decode(String),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

impl From<reqwest::Error> for Error {
    fn from(e: reqwest::Error) -> Self {
        if e.is_decode() { Error::Decode(e.to_string()) } else { Error::Network(e.to_string()) }
    }
}

impl From<Error> for pm_core::Error {
    fn from(e: Error) -> Self {
        match e {
            Error::Network(s) => Self::Network(s),
            Error::SignedOut | Error::StateMismatch | Error::BadCallback | Error::Denied(_) => Self::Auth(e.to_string()),
            other => Self::Other(other.to_string()),
        }
    }
}
