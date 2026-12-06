use zeroize::{Zeroize, ZeroizeOnDrop};

use crate::b32;
use crate::vault::{VaultKey, open, seal};
use crate::{Error, Result, random_bytes};

const CHARS: usize = 30;
const GROUP: usize = 5;
const WRAP_VERSION: u8 = 1;
const WRAP_AAD: &[u8] = b"penmail recovery key wrap v1";

/// A recovery key: 30 Crockford base32 characters (150 random bits), shown as six groups of
/// five (`7Q4KM-2XHB9-…`). Zeroed on drop; `Debug` never shows it.
#[derive(Clone, Zeroize, ZeroizeOnDrop, PartialEq, Eq)]
pub struct RecoveryKey(String);

impl std::fmt::Debug for RecoveryKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RecoveryKey(..)")
    }
}

impl RecoveryKey {
    /// A fresh key with 150 bits of entropy.
    pub fn generate() -> Result<Self> {
        let mut raw = [0u8; CHARS];
        random_bytes(&mut raw)?;
        let s: String = raw.iter().map(|b| b32::char_of(*b)).collect();
        raw.zeroize();
        Ok(Self(s))
    }

    /// Parses what a person typed or pasted: any case, with or without dashes and spaces, with
    /// the look-alike letters O, I and L read as digits.
    pub fn parse(input: &str) -> Result<Self> {
        let mut s = String::with_capacity(CHARS);
        for c in input.chars() {
            if c.is_whitespace() || c == '-' {
                continue;
            }
            let v = b32::value_of(c).ok_or(Error::RecoveryChar(c))?;
            s.push(b32::char_of(v));
        }
        if s.len() != CHARS {
            return Err(Error::RecoveryLength(s.len()));
        }
        Ok(Self(s))
    }

    /// The six groups, for the recovery key grid.
    pub fn groups(&self) -> [&str; CHARS / GROUP] {
        std::array::from_fn(|i| &self.0[i * GROUP..(i + 1) * GROUP])
    }

    /// `XXXXX-XXXXX-XXXXX-XXXXX-XXXXX-XXXXX`.
    pub fn display(&self) -> String {
        self.groups().join("-")
    }

    /// Derives the 256-bit key-wrapping key with argon2id.
    fn kek(&self, salt: &[u8], params: KdfParams) -> Result<VaultKey> {
        let p = argon2::Params::new(params.m_kib, params.t, params.p, Some(32)).map_err(|e| Error::Kdf(e.to_string()))?;
        let a = argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, p);
        let mut out = [0u8; 32];
        a.hash_password_into(self.0.as_bytes(), salt, &mut out).map_err(|e| Error::Kdf(e.to_string()))?;
        let key = VaultKey::from_bytes(out);
        out.zeroize();
        Ok(key)
    }
}

/// argon2id cost parameters, stored with each wrap so they can be raised later.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KdfParams {
    /// Memory in KiB.
    pub m_kib: u32,
    /// Passes.
    pub t: u32,
    /// Lanes.
    pub p: u32,
}

impl KdfParams {
    /// 64 MiB, 3 passes, 1 lane: about half a second on a 2020 MacBook Air. The recovery key
    /// already carries 150 bits, so this is defence in depth, not the main barrier.
    pub const DEFAULT: Self = Self { m_kib: 64 * 1024, t: 3, p: 1 };
    /// Cheap parameters for tests only.
    pub const TEST: Self = Self { m_kib: 8, t: 1, p: 1 };
}

/// The vault key wrapped under a recovery key, as stored in the cloud (`key_wrap_b64`).
///
/// Bytes: `version (1) ‖ m_kib (4, BE) ‖ t (4, BE) ‖ p (4, BE) ‖ salt (16) ‖ sealed vault key`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyWrap {
    pub params: KdfParams,
    pub salt: [u8; 16],
    pub sealed: Vec<u8>,
}

impl KeyWrap {
    /// Wraps `vault` under `recovery`.
    pub fn wrap(vault: &VaultKey, recovery: &RecoveryKey, params: KdfParams) -> Result<Self> {
        let mut salt = [0u8; 16];
        random_bytes(&mut salt)?;
        let kek = recovery.kek(&salt, params)?;
        let sealed = seal(&kek, vault.as_bytes(), WRAP_AAD)?;
        Ok(Self { params, salt, sealed })
    }

    /// Recovers the vault key; fails with [`Error::Decrypt`] when the recovery key is wrong.
    pub fn unwrap_key(&self, recovery: &RecoveryKey) -> Result<VaultKey> {
        let kek = recovery.kek(&self.salt, self.params)?;
        let mut raw = open(&kek, &self.sealed, WRAP_AAD)?;
        let key = VaultKey::from_slice(&raw);
        raw.zeroize();
        key
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(29 + self.sealed.len());
        out.push(WRAP_VERSION);
        out.extend_from_slice(&self.params.m_kib.to_be_bytes());
        out.extend_from_slice(&self.params.t.to_be_bytes());
        out.extend_from_slice(&self.params.p.to_be_bytes());
        out.extend_from_slice(&self.salt);
        out.extend_from_slice(&self.sealed);
        out
    }

    pub fn from_bytes(b: &[u8]) -> Result<Self> {
        let (&version, rest) = b.split_first().ok_or(Error::Truncated)?;
        if version != WRAP_VERSION {
            return Err(Error::Format(version));
        }
        if rest.len() < 12 + 16 {
            return Err(Error::Truncated);
        }
        let u = |i: usize| u32::from_be_bytes([rest[i], rest[i + 1], rest[i + 2], rest[i + 3]]);
        let params = KdfParams { m_kib: u(0), t: u(4), p: u(8) };
        let salt: [u8; 16] = rest[12..28].try_into().map_err(|_| Error::Truncated)?;
        Ok(Self { params, salt, sealed: rest[28..].to_vec() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_six_groups_of_five() {
        let k = RecoveryKey::generate().expect("rng");
        let shown = k.display();
        assert_eq!(shown.len(), 35);
        assert_eq!(shown.split('-').count(), 6);
        assert!(shown.split('-').all(|g| g.len() == 5));
        assert!(shown.chars().all(|c| c == '-' || b32::ALPHABET.contains(&(c as u8))));
        assert_ne!(k, RecoveryKey::generate().expect("rng"));
    }

    #[test]
    fn parses_what_people_type() {
        let k = RecoveryKey::generate().expect("rng");
        let typed = k.display().to_lowercase().replace('-', " ");
        assert_eq!(RecoveryKey::parse(&typed).expect("parse"), k);
        assert_eq!(
            RecoveryKey::parse("OOOOO-IIIII-LLLLL-00000-11111-22222").expect("parse").display(),
            "00000-11111-11111-00000-11111-22222"
        );
        assert!(matches!(RecoveryKey::parse("ABC"), Err(Error::RecoveryLength(3))));
        assert!(matches!(RecoveryKey::parse("UUUUU-00000-00000-00000-00000-00000"), Err(Error::RecoveryChar('U'))));
    }

    #[test]
    fn wrap_unwrap_and_wrong_key() {
        let vault = VaultKey::generate().expect("rng");
        let rk = RecoveryKey::generate().expect("rng");
        let wrap = KeyWrap::wrap(&vault, &rk, KdfParams::TEST).expect("wrap");
        let bytes = wrap.to_bytes();
        let back = KeyWrap::from_bytes(&bytes).expect("parse");
        assert_eq!(back, wrap);
        assert_eq!(back.unwrap_key(&rk).expect("unwrap"), vault);
        let wrong = RecoveryKey::generate().expect("rng");
        assert!(matches!(back.unwrap_key(&wrong), Err(Error::Decrypt)));
        assert!(matches!(KeyWrap::from_bytes(&bytes[..10]), Err(Error::Truncated)));
        assert!(matches!(KeyWrap::from_bytes(&[9]), Err(Error::Format(9))));
    }

    #[test]
    fn default_params_are_valid() {
        let p = KdfParams::DEFAULT;
        assert!(argon2::Params::new(p.m_kib, p.t, p.p, Some(32)).is_ok());
    }
}
