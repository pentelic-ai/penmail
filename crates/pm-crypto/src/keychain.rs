//! Secrets in the macOS Keychain.
//!
//! Two scopes:
//!
//! - [`Scope::Device`]: stays on this Mac. Mailbox app passwords and the cloud refresh token.
//!   ACCOUNTS.md: "Mailbox credentials never leave the device."
//! - [`Scope::Synced`]: an iCloud Keychain (synchronizable) item in the team access group
//!   [`ACCESS_GROUP`]. Only the vault key, so a person's other Macs can open the vault.
//!
//! Both use the data protection keychain when the binary carries the `keychain-access-groups`
//! entitlement (signed builds, see `scripts/bundle.sh`). An unsigned development build lacks it
//! (`errSecMissingEntitlement`); [`Keychain`] then falls back to the login keychain for
//! device items, and refuses synced items with [`Error::Keychain`] rather than silently keeping
//! the vault key on one Mac.
//!
//! [`Memory`] is an in-process store for tests and headless runs, which must never touch the
//! person's Keychain.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use zeroize::Zeroizing;

use crate::{Error, Result};

/// The keychain access group shared by every Penmail build signed by team P3299KUW6U.
pub const ACCESS_GROUP: &str = "P3299KUW6U.ai.pentelic.penmail";

/// Where a secret may live.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Scope {
    /// This device only.
    Device,
    /// iCloud Keychain, synced to the person's other devices.
    Synced,
}

/// A secret store. Implementations are cheap to clone and safe to share across threads; calls
/// may block (the Keychain can show a prompt), so never call them on the UI thread.
pub trait SecretStore: Send + Sync + std::fmt::Debug {
    fn set(&self, service: &str, account: &str, secret: &[u8], scope: Scope) -> Result<()>;
    /// `Ok(None)` when there is no such item.
    fn get(&self, service: &str, account: &str, scope: Scope) -> Result<Option<Zeroizing<Vec<u8>>>>;
    /// Deleting a missing item is not an error.
    fn delete(&self, service: &str, account: &str, scope: Scope) -> Result<()>;
}

/// A shared, type-erased store.
pub type Shared = Arc<dyn SecretStore>;

type Items = HashMap<(String, String, Scope), Zeroizing<Vec<u8>>>;

/// An in-memory store: tests, headless snapshots and `PENMAIL_KEYCHAIN=memory`.
#[derive(Debug, Default, Clone)]
pub struct Memory {
    items: Arc<Mutex<Items>>,
}

impl Memory {
    pub fn new() -> Self {
        Self::default()
    }
}

impl SecretStore for Memory {
    fn set(&self, service: &str, account: &str, secret: &[u8], scope: Scope) -> Result<()> {
        let mut m = self.items.lock().map_err(|_| Error::Keychain("poisoned".into()))?;
        m.insert((service.into(), account.into(), scope), Zeroizing::new(secret.to_vec()));
        Ok(())
    }

    fn get(&self, service: &str, account: &str, scope: Scope) -> Result<Option<Zeroizing<Vec<u8>>>> {
        let m = self.items.lock().map_err(|_| Error::Keychain("poisoned".into()))?;
        Ok(m.get(&(service.into(), account.into(), scope)).cloned())
    }

    fn delete(&self, service: &str, account: &str, scope: Scope) -> Result<()> {
        let mut m = self.items.lock().map_err(|_| Error::Keychain("poisoned".into()))?;
        m.remove(&(service.into(), account.into(), scope));
        Ok(())
    }
}

/// A store that prefixes every service name, so two Penmail profiles on one Mac keep separate
/// secrets (staging test runs that play two devices).
#[derive(Debug, Clone)]
pub struct Prefixed {
    inner: Shared,
    prefix: String,
}

impl Prefixed {
    pub fn new(inner: Shared, prefix: impl Into<String>) -> Self {
        Self { inner, prefix: prefix.into() }
    }

    fn svc(&self, service: &str) -> String {
        format!("{}.{service}", self.prefix)
    }
}

impl SecretStore for Prefixed {
    fn set(&self, service: &str, account: &str, secret: &[u8], scope: Scope) -> Result<()> {
        self.inner.set(&self.svc(service), account, secret, scope)
    }

    fn get(&self, service: &str, account: &str, scope: Scope) -> Result<Option<Zeroizing<Vec<u8>>>> {
        self.inner.get(&self.svc(service), account, scope)
    }

    fn delete(&self, service: &str, account: &str, scope: Scope) -> Result<()> {
        self.inner.delete(&self.svc(service), account, scope)
    }
}

/// The system store: the real Keychain on macOS, unavailable elsewhere.
pub fn system() -> Shared {
    if std::env::var("PENMAIL_KEYCHAIN").is_ok_and(|v| v == "memory") {
        return Arc::new(Memory::new());
    }
    #[cfg(target_os = "macos")]
    {
        Arc::new(Keychain::new(ACCESS_GROUP))
    }
    #[cfg(not(target_os = "macos"))]
    {
        Arc::new(Memory::new())
    }
}

#[cfg(target_os = "macos")]
pub use mac::Keychain;

#[cfg(target_os = "macos")]
mod mac {
    use security_framework::passwords::{PasswordOptions, delete_generic_password_options, generic_password, set_generic_password_options};
    use zeroize::Zeroizing;

    use super::{Scope, SecretStore};
    use crate::{Error, Result};

    const ITEM_NOT_FOUND: i32 = -25300;
    const MISSING_ENTITLEMENT: i32 = -34018;

    /// The macOS Keychain.
    #[derive(Debug, Clone)]
    pub struct Keychain {
        group: String,
    }

    impl Keychain {
        pub fn new(group: impl Into<String>) -> Self {
            Self { group: group.into() }
        }

        /// Options for the data protection keychain in our access group.
        fn protected(&self, service: &str, account: &str, scope: Scope) -> PasswordOptions {
            let mut o = PasswordOptions::new_generic_password(service, account);
            o.use_protected_keychain();
            o.set_access_group(&self.group);
            o.set_access_synchronized(Some(scope == Scope::Synced));
            o.set_label(&label(service));
            o
        }

        /// Options for the legacy login keychain (unsigned development builds).
        fn legacy(service: &str, account: &str) -> PasswordOptions {
            let mut o = PasswordOptions::new_generic_password(service, account);
            o.set_label(&label(service));
            o
        }
    }

    fn label(service: &str) -> String {
        format!("Penmail · {service}")
    }

    fn err(e: security_framework::base::Error) -> Error {
        Error::Keychain(format!("{e} ({})", e.code()))
    }

    fn unsigned_synced() -> Error {
        Error::Keychain("iCloud Keychain needs a signed Penmail build (missing keychain-access-groups entitlement)".into())
    }

    impl SecretStore for Keychain {
        fn set(&self, service: &str, account: &str, secret: &[u8], scope: Scope) -> Result<()> {
            match set_generic_password_options(secret, self.protected(service, account, scope)) {
                Ok(()) => Ok(()),
                Err(e) if e.code() == MISSING_ENTITLEMENT => match scope {
                    Scope::Device => set_generic_password_options(secret, Self::legacy(service, account)).map_err(err),
                    Scope::Synced => Err(unsigned_synced()),
                },
                Err(e) => Err(err(e)),
            }
        }

        fn get(&self, service: &str, account: &str, scope: Scope) -> Result<Option<Zeroizing<Vec<u8>>>> {
            let found = match generic_password(self.protected(service, account, scope)) {
                Err(e) if e.code() == MISSING_ENTITLEMENT => match scope {
                    Scope::Device => generic_password(Self::legacy(service, account)),
                    Scope::Synced => return Err(unsigned_synced()),
                },
                other => other,
            };
            match found {
                Ok(v) => Ok(Some(Zeroizing::new(v))),
                Err(e) if e.code() == ITEM_NOT_FOUND => Ok(None),
                Err(e) => Err(err(e)),
            }
        }

        fn delete(&self, service: &str, account: &str, scope: Scope) -> Result<()> {
            let res = match delete_generic_password_options(self.protected(service, account, scope)) {
                Err(e) if e.code() == MISSING_ENTITLEMENT => match scope {
                    Scope::Device => delete_generic_password_options(Self::legacy(service, account)),
                    Scope::Synced => return Err(unsigned_synced()),
                },
                other => other,
            };
            match res {
                Ok(()) => Ok(()),
                Err(e) if e.code() == ITEM_NOT_FOUND => Ok(()),
                Err(e) => Err(err(e)),
            }
        }
    }
}

/// Well-known item names.
pub mod items {
    /// The cloud refresh token (device scope), per flavour.
    pub fn refresh_token(flavor: &str) -> String {
        format!("ai.pentelic.penmail.cloud.{flavor}")
    }
    /// The vault key (synced scope), per Pentelic user.
    pub const VAULT_KEY: &str = "ai.pentelic.penmail.vault-key";
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_store_round_trip_and_scopes_are_separate() {
        let m = Memory::new();
        m.set("svc", "acct", b"hunter2", Scope::Device).expect("set");
        assert_eq!(m.get("svc", "acct", Scope::Device).expect("get").as_deref().map(Vec::as_slice), Some(&b"hunter2"[..]));
        assert!(m.get("svc", "acct", Scope::Synced).expect("get").is_none());
        m.set("svc", "acct", b"new", Scope::Device).expect("replace");
        assert_eq!(m.get("svc", "acct", Scope::Device).expect("get").as_deref().map(Vec::as_slice), Some(&b"new"[..]));
        m.delete("svc", "acct", Scope::Device).expect("delete");
        m.delete("svc", "acct", Scope::Device).expect("delete twice");
        assert!(m.get("svc", "acct", Scope::Device).expect("get").is_none());
    }

    #[test]
    fn prefixed_stores_are_separate() {
        let m: Shared = Arc::new(Memory::new());
        let a = Prefixed::new(m.clone(), "a");
        let b = Prefixed::new(m.clone(), "b");
        a.set("svc", "acct", b"one", Scope::Device).expect("set");
        assert!(b.get("svc", "acct", Scope::Device).expect("get").is_none());
        assert!(m.get("a.svc", "acct", Scope::Device).expect("get").is_some());
        a.delete("svc", "acct", Scope::Device).expect("delete");
        assert!(m.get("a.svc", "acct", Scope::Device).expect("get").is_none());
    }

    /// Touches the real login keychain; run by hand: `cargo test -p pm-crypto -- --ignored`.
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "writes to the real Keychain"]
    fn real_keychain_device_round_trip() {
        let k = Keychain::new(ACCESS_GROUP);
        let svc = "ai.pentelic.penmail.test";
        k.set(svc, "test", b"secret", Scope::Device).expect("set");
        assert_eq!(k.get(svc, "test", Scope::Device).expect("get").as_deref().map(Vec::as_slice), Some(&b"secret"[..]));
        k.delete(svc, "test", Scope::Device).expect("delete");
        assert!(k.get(svc, "test", Scope::Device).expect("get").is_none());
    }
}
