use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{Key, XChaCha20Poly1305, XNonce};
use zeroize::{Zeroize, ZeroizeOnDrop};

use crate::{Error, Result, random_bytes};

/// XChaCha20's extended nonce: 192 bits, so random nonces never collide in practice.
pub const NONCE_LEN: usize = 24;
const MAGIC: &[u8; 4] = b"PMV\x01";

/// The vault's 256-bit symmetric key. Zeroed on drop; `Debug` never shows it.
#[derive(Clone, Zeroize, ZeroizeOnDrop, PartialEq, Eq)]
pub struct VaultKey([u8; 32]);

impl std::fmt::Debug for VaultKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("VaultKey(..)")
    }
}

impl VaultKey {
    /// A fresh random key from the OS CSPRNG.
    pub fn generate() -> Result<Self> {
        let mut k = [0u8; 32];
        random_bytes(&mut k)?;
        Ok(Self(k))
    }

    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    pub fn from_slice(bytes: &[u8]) -> Result<Self> {
        let arr: [u8; 32] = bytes.try_into().map_err(|_| Error::Truncated)?;
        Ok(Self(arr))
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    fn cipher(&self) -> XChaCha20Poly1305 {
        XChaCha20Poly1305::new(&Key::from(self.0))
    }
}

/// Encrypts `plaintext` under `key`. Output: `MAGIC (4) ‖ nonce (24) ‖ ciphertext+tag`.
/// `aad` is authenticated but not encrypted (Penmail binds the user id to the vault so a blob
/// can't be swapped between accounts); the magic header is authenticated too.
pub fn seal(key: &VaultKey, plaintext: &[u8], aad: &[u8]) -> Result<Vec<u8>> {
    let mut nonce = [0u8; NONCE_LEN];
    random_bytes(&mut nonce)?;
    let ad = [MAGIC.as_slice(), aad].concat();
    let ct = key.cipher().encrypt(&XNonce::from(nonce), Payload { msg: plaintext, aad: &ad }).map_err(|_| Error::Encrypt)?;
    let mut out = Vec::with_capacity(MAGIC.len() + NONCE_LEN + ct.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ct);
    Ok(out)
}

/// Decrypts a blob made by [`seal`] with the same `aad`.
pub fn open(key: &VaultKey, blob: &[u8], aad: &[u8]) -> Result<Vec<u8>> {
    if blob.len() < MAGIC.len() + NONCE_LEN + 16 {
        return Err(Error::Truncated);
    }
    if &blob[..3] != b"PMV" {
        return Err(Error::Format(0));
    }
    if blob[3] != MAGIC[3] {
        return Err(Error::Format(blob[3]));
    }
    let nonce: [u8; NONCE_LEN] = blob[4..4 + NONCE_LEN].try_into().map_err(|_| Error::Truncated)?;
    let ad = [MAGIC.as_slice(), aad].concat();
    key.cipher().decrypt(&XNonce::from(nonce), Payload { msg: &blob[4 + NONCE_LEN..], aad: &ad }).map_err(|_| Error::Decrypt)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let key = VaultKey::generate().expect("rng");
        let blob = seal(&key, b"{\"identities\":[]}", b"user-1").expect("seal");
        assert_eq!(open(&key, &blob, b"user-1").expect("open"), b"{\"identities\":[]}");
    }

    #[test]
    fn nonces_are_fresh() {
        let key = VaultKey::generate().expect("rng");
        let a = seal(&key, b"same", b"").expect("seal");
        let b = seal(&key, b"same", b"").expect("seal");
        assert_ne!(a, b);
    }

    #[test]
    fn rejects_wrong_key_aad_and_tampering() {
        let key = VaultKey::generate().expect("rng");
        let blob = seal(&key, b"secret", b"user-1").expect("seal");
        let other = VaultKey::generate().expect("rng");
        assert!(matches!(open(&other, &blob, b"user-1"), Err(Error::Decrypt)));
        assert!(matches!(open(&key, &blob, b"user-2"), Err(Error::Decrypt)));
        let mut bad = blob.clone();
        let last = bad.len() - 1;
        bad[last] ^= 1;
        assert!(matches!(open(&key, &bad, b"user-1"), Err(Error::Decrypt)));
        assert!(matches!(open(&key, &blob[..20], b"user-1"), Err(Error::Truncated)));
        let mut v2 = blob;
        v2[3] = 2;
        assert!(matches!(open(&key, &v2, b"user-1"), Err(Error::Format(2))));
    }

    #[test]
    fn debug_hides_key() {
        let key = VaultKey::from_bytes([7; 32]);
        assert_eq!(format!("{key:?}"), "VaultKey(..)");
    }
}
