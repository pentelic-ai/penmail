//! Penmail's cryptography: the end-to-end encrypted vault, recovery keys and the Keychain.
//!
//! - [`VaultKey`]: a random 256-bit key. The vault blob is sealed with XChaCha20-Poly1305
//!   ([`seal`], [`open`]); the cloud only ever sees ciphertext.
//! - [`RecoveryKey`]: 30 base32 characters in six groups of five, shown to the person once. An
//!   argon2id key-wrapping key derived from it wraps the vault key ([`KeyWrap`]), so a new device
//!   can unlock the vault without any other device.
//! - [`pairing`]: hands the vault key to a new device over an X25519 exchange the person
//!   confirms with a 6-digit code.
//! - [`keychain`]: secrets stored in the macOS Keychain. The vault key is an iCloud Keychain
//!   (synchronizable) item in the team access group; account passwords and the cloud refresh
//!   token stay on this device.

mod b32;
pub mod keychain;
pub mod pairing;
mod recovery;
mod vault;

pub use recovery::{KdfParams, KeyWrap, RecoveryKey};
pub use vault::{NONCE_LEN, VaultKey, open, seal};

/// Everything that can go wrong in this crate.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("the system random number generator failed")]
    Random,
    #[error("couldn't decrypt: wrong key or damaged data")]
    Decrypt,
    #[error("couldn't encrypt")]
    Encrypt,
    #[error("unknown format (version {0})")]
    Format(u8),
    #[error("data is too short to be valid")]
    Truncated,
    #[error("a recovery key is 30 letters and digits; this one has {0}")]
    RecoveryLength(usize),
    #[error("'{0}' isn't used in recovery keys")]
    RecoveryChar(char),
    #[error("key derivation failed: {0}")]
    Kdf(String),
    #[error("keychain: {0}")]
    Keychain(String),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Fills `buf` from the operating system's CSPRNG.
pub fn random_bytes(buf: &mut [u8]) -> Result<()> {
    getrandom::fill(buf).map_err(|_| Error::Random)
}

/// A random token of `n` bytes, base64url without padding (PKCE verifiers, OAuth state).
pub fn random_token(n: usize) -> Result<String> {
    let mut b = vec![0u8; n];
    random_bytes(&mut b)?;
    Ok(b64url(&b))
}

/// Base64url without padding (RFC 4648 §5), as PKCE and JWTs use.
pub fn b64url(bytes: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (chunk[0] as u32) << 16 | (*chunk.get(1).unwrap_or(&0) as u32) << 8 | *chunk.get(2).unwrap_or(&0) as u32;
        let chars = chunk.len() + 1;
        for i in 0..chars {
            out.push(A[(n >> (18 - 6 * i) & 63) as usize] as char);
        }
    }
    out
}

/// SHA-256 of `data`.
pub fn sha256(data: &[u8]) -> [u8; 32] {
    use sha2::Digest;
    sha2::Sha256::digest(data).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn b64url_matches_rfc4648_vectors() {
        assert_eq!(b64url(b""), "");
        assert_eq!(b64url(b"f"), "Zg");
        assert_eq!(b64url(b"fo"), "Zm8");
        assert_eq!(b64url(b"foo"), "Zm9v");
        assert_eq!(b64url(b"foob"), "Zm9vYg");
        assert_eq!(b64url(&[0xfb, 0xff]), "-_8");
    }

    #[test]
    fn random_tokens_differ() {
        let a = random_token(32).expect("rng");
        let b = random_token(32).expect("rng");
        assert_eq!(a.len(), 43);
        assert_ne!(a, b);
    }
}
