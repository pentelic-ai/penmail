//! "Approve from another device": an unlocked Mac hands the vault key to a new one through the
//! cloud's pairing slot, which only ever relays public keys and ciphertext.
//!
//! Each side makes an ephemeral X25519 key. The new device first publishes only a commitment
//! (SHA-256 of its public key), the old device answers with its key, then the new device
//! reveals. Both screens show the same 6-digit [`code`] derived from the two keys, and the
//! person approves only when they match. Because the new device committed first, nobody in the
//! middle (the server included) can choose keys that make the codes collide.
//!
//! The old device then seals the vault key with a key derived from the X25519 shared secret
//! and both public keys ([`Ephemeral::seal_vault_key`]); the new device opens it
//! ([`Ephemeral::open_vault_key`]).

use x25519_dalek::{PublicKey, StaticSecret};
use zeroize::Zeroize;

use crate::vault::{VaultKey, open, seal};
use crate::{Error, Result, random_bytes, sha256};

const KDF_LABEL: &[u8] = b"penmail pairing v1";

/// One side's ephemeral key pair, kept in memory for the few minutes a pairing lasts.
pub struct Ephemeral {
    secret: StaticSecret,
    public: [u8; 32],
}

impl std::fmt::Debug for Ephemeral {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ephemeral").field("public", &crate::b64url(&self.public)).finish_non_exhaustive()
    }
}

impl Ephemeral {
    pub fn generate() -> Result<Self> {
        let mut seed = [0u8; 32];
        random_bytes(&mut seed)?;
        let secret = StaticSecret::from(seed);
        seed.zeroize();
        let public = PublicKey::from(&secret).to_bytes();
        Ok(Self { secret, public })
    }

    pub fn public(&self) -> [u8; 32] {
        self.public
    }

    /// What the new device publishes first: SHA-256 of its public key.
    pub fn commitment(&self) -> [u8; 32] {
        sha256(&self.public)
    }

    /// The key that seals the vault key: SHA-256 over a label, the shared secret and both public
    /// keys (new device's first), so it binds this exact exchange.
    fn wrapping_key(&self, initiator: &[u8; 32], responder: &[u8; 32], other: &[u8; 32]) -> Result<VaultKey> {
        let shared = self.secret.diffie_hellman(&PublicKey::from(*other));
        if !shared.was_contributory() {
            return Err(Error::Decrypt);
        }
        let mut input = Vec::with_capacity(KDF_LABEL.len() + 96);
        input.extend_from_slice(KDF_LABEL);
        input.extend_from_slice(shared.as_bytes());
        input.extend_from_slice(initiator);
        input.extend_from_slice(responder);
        let key = VaultKey::from_bytes(sha256(&input));
        input.zeroize();
        Ok(key)
    }

    /// Old device (responder): seals `vault` to the new device's revealed key.
    pub fn seal_vault_key(&self, vault: &VaultKey, initiator_public: &[u8; 32]) -> Result<Vec<u8>> {
        let k = self.wrapping_key(initiator_public, &self.public, initiator_public)?;
        seal(&k, vault.as_bytes(), KDF_LABEL)
    }

    /// New device (initiator): opens what the responder sealed.
    pub fn open_vault_key(&self, sealed: &[u8], responder_public: &[u8; 32]) -> Result<VaultKey> {
        let k = self.wrapping_key(&self.public, responder_public, responder_public)?;
        let mut raw = open(&k, sealed, KDF_LABEL)?;
        let key = VaultKey::from_slice(&raw);
        raw.zeroize();
        key
    }
}

/// Whether `public` is what `commitment` promised.
pub fn matches_commitment(public: &[u8; 32], commitment: &[u8]) -> bool {
    sha256(public).as_slice() == commitment
}

/// The 6-digit code both devices show: from SHA-256 of both public keys (new device first).
pub fn code(initiator_public: &[u8; 32], responder_public: &[u8; 32]) -> String {
    let mut input = Vec::with_capacity(KDF_LABEL.len() + 69);
    input.extend_from_slice(KDF_LABEL);
    input.extend_from_slice(b" code");
    input.extend_from_slice(initiator_public);
    input.extend_from_slice(responder_public);
    let h = sha256(&input);
    let n = u64::from_be_bytes([h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]]) % 1_000_000;
    format!("{n:06}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_new_device_opens_what_the_old_one_sealed() {
        let new = Ephemeral::generate().expect("rng");
        let old = Ephemeral::generate().expect("rng");
        assert!(matches_commitment(&new.public(), &new.commitment()));
        assert!(!matches_commitment(&old.public(), &new.commitment()));

        let vault = VaultKey::generate().expect("rng");
        let sealed = old.seal_vault_key(&vault, &new.public()).expect("seal");
        assert_eq!(new.open_vault_key(&sealed, &old.public()).expect("open"), vault);

        // Anyone else (a third key, or the server swapping the responder key) can't.
        let mallory = Ephemeral::generate().expect("rng");
        assert!(mallory.open_vault_key(&sealed, &old.public()).is_err());
        assert!(new.open_vault_key(&sealed, &mallory.public()).is_err());
    }

    #[test]
    fn codes_match_on_both_sides_and_differ_per_exchange() {
        let (a, b, c) = (Ephemeral::generate().expect("rng"), Ephemeral::generate().expect("rng"), Ephemeral::generate().expect("rng"));
        let shown = code(&a.public(), &b.public());
        assert_eq!(shown.len(), 6);
        assert!(shown.chars().all(|ch| ch.is_ascii_digit()));
        assert_eq!(shown, code(&a.public(), &b.public()));
        assert_ne!(shown, code(&a.public(), &c.public()));
        assert_ne!(shown, code(&b.public(), &a.public()), "order matters");
        assert_eq!(code(&[0; 32], &[0; 32]), code(&[0; 32], &[0; 32]));
    }

    #[test]
    fn a_low_order_key_is_refused() {
        let new = Ephemeral::generate().expect("rng");
        let vault = VaultKey::generate().expect("rng");
        assert!(new.seal_vault_key(&vault, &[0u8; 32]).is_err());
    }
}
