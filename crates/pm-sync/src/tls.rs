//! TLS certificate SHA-256 fingerprinting and Keychain pinning for self-hosted IMAP servers.

use pm_crypto::keychain::{Scope, SecretStore};

use crate::{Error, Result};

/// Keychain service name where trusted per-host SHA-256 fingerprints are stored.
pub const PIN_SERVICE: &str = "ai.pentelic.penmail.tls-pin";

/// Formats a 32-byte SHA-256 digest as colon-separated uppercase hex (`4F:9A:21:...`).
pub fn format_sha256(digest: &[u8; 32]) -> String {
    let mut out = String::with_capacity(32 * 3 - 1);
    for (idx, b) in digest.iter().enumerate() {
        if idx > 0 {
            out.push(':');
        }
        use std::fmt::Write;
        let _ = write!(out, "{b:02X}");
    }
    out
}

/// Computes the colon-separated uppercase SHA-256 fingerprint of a DER-encoded X.509 certificate.
pub fn fingerprint_der(der: &[u8]) -> String {
    format_sha256(&pm_crypto::sha256(der))
}

/// Keychain account key for a `(host, port)` pair.
pub fn pin_key(host: &str, port: u16) -> String {
    format!("{}:{port}", host.trim().to_ascii_lowercase())
}

/// Reads the pinned SHA-256 fingerprint for `(host, port)` from the Keychain, if any.
pub fn pinned_fingerprint(secrets: &dyn SecretStore, host: &str, port: u16) -> Option<String> {
    let bytes = secrets.get(PIN_SERVICE, &pin_key(host, port), Scope::Device).ok()??;
    let s = String::from_utf8(bytes.to_vec()).ok()?;
    let trimmed = s.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

/// Stores a trusted SHA-256 fingerprint for `(host, port)` in the Keychain.
pub fn trust_fingerprint(secrets: &dyn SecretStore, host: &str, port: u16, sha256: &str) -> Result<()> {
    secrets.set(PIN_SERVICE, &pin_key(host, port), sha256.trim().as_bytes(), Scope::Device)?;
    Ok(())
}

/// Checks a peer certificate's DER bytes against OS trust and any Keychain-pinned fingerprint.
///
/// - If a pin exists: the presented fingerprint must match it (otherwise returns `TlsCertChanged`).
/// - If no pin exists: OS trust must have passed (otherwise returns `TlsCertChanged` with
///   `self_signed: true` so the user can inspect and explicitly pin the SHA-256).
pub fn verify_peer_der(host: &str, port: u16, der: &[u8], pinned: Option<&str>, trusted_by_os: bool) -> Result<String> {
    let presented = fingerprint_der(der);
    match pinned {
        Some(expected) if presented.eq_ignore_ascii_case(expected.trim()) => Ok(presented),
        Some(expected) => Err(Error::TlsCertChanged {
            host: host.to_owned(),
            port,
            presented_sha256: presented,
            pinned_sha256: Some(expected.trim().to_owned()),
            self_signed: !trusted_by_os,
            detail: "The server presented a certificate that does not match the pinned fingerprint.".into(),
        }),
        None if trusted_by_os => Ok(presented),
        None => Err(Error::TlsCertChanged {
            host: host.to_owned(),
            port,
            presented_sha256: presented,
            pinned_sha256: None,
            self_signed: true,
            detail: "The server presented a self-signed or untrusted certificate.".into(),
        }),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use pm_crypto::keychain::Memory;

    #[test]
    fn formats_sha256_uppercase_colons() {
        let fp = fingerprint_der(b"test-der-certificate");
        assert_eq!(fp.len(), 32 * 3 - 1);
        assert_eq!(fp.matches(':').count(), 31);
        assert!(fp.chars().all(|c| c == ':' || c.is_ascii_hexdigit() && !c.is_ascii_lowercase()));
    }

    #[test]
    fn trust_and_verify_pin_round_trip() {
        let store = Memory::new();
        let der_a = b"cert-a";
        let der_b = b"cert-b";
        let fp_a = fingerprint_der(der_a);

        // Self-signed without pin fails with TlsCertChanged.
        let err = verify_peer_der("mail.northwind.internal", 993, der_a, None, false).unwrap_err();
        assert!(matches!(err, Error::TlsCertChanged { self_signed: true, pinned_sha256: None, .. }));

        // Pinning cert A allows cert A even when not OS-trusted.
        trust_fingerprint(&store, "mail.northwind.internal", 993, &fp_a).unwrap();
        let loaded = pinned_fingerprint(&store, "mail.northwind.internal", 993).unwrap();
        assert_eq!(loaded, fp_a);
        assert_eq!(verify_peer_der("mail.northwind.internal", 993, der_a, Some(&loaded), false).unwrap(), fp_a);

        // Rotating to cert B triggers TlsCertChanged with both fingerprints.
        let err = verify_peer_der("mail.northwind.internal", 993, der_b, Some(&loaded), true).unwrap_err();
        assert!(matches!(err, Error::TlsCertChanged { pinned_sha256: Some(_), .. }));
    }
}
