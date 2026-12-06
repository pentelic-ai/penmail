use url::Url;
use zeroize::Zeroizing;

use crate::{Error, Flavor, Result};

/// One sign-in attempt: the PKCE verifier and `state` stay in memory until the callback.
#[derive(Clone)]
pub struct SignIn {
    pub flavor: Flavor,
    verifier: Zeroizing<String>,
    pub challenge: String,
    pub state: String,
    pub device_name: String,
}

impl std::fmt::Debug for SignIn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SignIn").field("flavor", &self.flavor).field("state", &self.state).finish_non_exhaustive()
    }
}

/// The `code` from a verified callback.
#[derive(Clone, PartialEq, Eq)]
pub struct Callback {
    pub code: Zeroizing<String>,
}

impl std::fmt::Debug for Callback {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Callback(..)")
    }
}

/// S256: base64url(SHA-256(verifier)), RFC 7636 §4.2.
pub fn challenge_for(verifier: &str) -> String {
    pm_crypto::b64url(&pm_crypto::sha256(verifier.as_bytes()))
}

impl SignIn {
    /// A new attempt: 32 random bytes of verifier (43 chars, RFC 7636 §4.1) and 16 of state.
    pub fn start(flavor: Flavor, device_name: impl Into<String>) -> Result<Self> {
        let verifier = Zeroizing::new(pm_crypto::random_token(32)?);
        let challenge = challenge_for(&verifier);
        Ok(Self { flavor, verifier, challenge, state: pm_crypto::random_token(16)?, device_name: device_name.into() })
    }

    pub fn verifier(&self) -> &str {
        &self.verifier
    }

    /// The URL to open in the person's browser.
    pub fn url(&self) -> String {
        let mut u = Url::parse(&format!("{}/sign-in", self.flavor.site_base())).unwrap_or_else(|_| {
            #[allow(clippy::unwrap_used)] // A literal that always parses.
            Url::parse("https://pentelic.ai/sign-in").unwrap()
        });
        u.query_pairs_mut()
            .append_pair("client", self.flavor.client_id())
            .append_pair("state", &self.state)
            .append_pair("code_challenge", &self.challenge)
            .append_pair("code_challenge_method", "S256")
            .append_pair("device", &self.device_name);
        u.into()
    }

    /// Checks a callback URL (`penmail://auth/callback?code=…&state=…`) against this attempt.
    pub fn accept_callback(&self, url: &str) -> Result<Callback> {
        let u = Url::parse(url.trim()).map_err(|_| Error::BadCallback)?;
        if u.scheme() != self.flavor.url_scheme() {
            return Err(Error::BadCallback);
        }
        // `penmail://auth/callback`: host "auth", path "/callback".
        let path_ok = u.host_str() == Some("auth") && u.path().trim_end_matches('/') == "/callback";
        if !path_ok {
            return Err(Error::BadCallback);
        }
        let get = |k: &str| u.query_pairs().find(|(key, _)| key == k).map(|(_, v)| v.into_owned());
        let state = get("state").ok_or(Error::BadCallback)?;
        if !constant_time_eq(state.as_bytes(), self.state.as_bytes()) {
            return Err(Error::StateMismatch);
        }
        if let Some(err) = get("error") {
            return Err(Error::Denied(get("error_description").unwrap_or(err)));
        }
        let code = get("code").filter(|c| !c.is_empty()).ok_or(Error::BadCallback)?;
        Ok(Callback { code: Zeroizing::new(code) })
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn rfc7636_appendix_b_vector() {
        assert_eq!(challenge_for("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
    }

    #[test]
    fn url_carries_client_state_challenge_and_device() {
        let s = SignIn::start(Flavor::Staging, "Alex's MacBook Pro").unwrap();
        let u = Url::parse(&s.url()).unwrap();
        assert_eq!(u.path(), "/sign-in");
        let q: std::collections::HashMap<_, _> = u.query_pairs().into_owned().collect();
        assert_eq!(q["client"], "penmail-dev");
        assert_eq!(q["state"], s.state);
        assert_eq!(q["code_challenge"], challenge_for(s.verifier()));
        assert_eq!(q["code_challenge_method"], "S256");
        assert_eq!(q["device"], "Alex's MacBook Pro");
        assert_eq!(s.verifier().len(), 43);
    }

    #[test]
    fn accepts_only_the_matching_callback() {
        let s = SignIn::start(Flavor::Production, "Mac").unwrap();
        let ok = format!("penmail://auth/callback?code=abc123&state={}", s.state);
        assert_eq!(s.accept_callback(&ok).unwrap().code.as_str(), "abc123");
        assert!(matches!(s.accept_callback("penmail://auth/callback?code=abc&state=nope"), Err(Error::StateMismatch)));
        let wrong_scheme = format!("penmail-dev://auth/callback?code=abc&state={}", s.state);
        assert!(matches!(s.accept_callback(&wrong_scheme), Err(Error::BadCallback)));
        let wrong_path = format!("penmail://auth/other?code=abc&state={}", s.state);
        assert!(matches!(s.accept_callback(&wrong_path), Err(Error::BadCallback)));
        let no_code = format!("penmail://auth/callback?state={}", s.state);
        assert!(matches!(s.accept_callback(&no_code), Err(Error::BadCallback)));
        let denied = format!("penmail://auth/callback?error=access_denied&state={}", s.state);
        assert!(matches!(s.accept_callback(&denied), Err(Error::Denied(_))));
        assert!(matches!(s.accept_callback("not a url"), Err(Error::BadCallback)));
    }

    #[test]
    fn debug_hides_secrets() {
        let s = SignIn::start(Flavor::Production, "Mac").unwrap();
        assert!(!format!("{s:?}").contains(s.verifier()));
    }
}
