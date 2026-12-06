//! RFC 8601 `Authentication-Results` parsing for SPF, DKIM and DMARC badges.

use serde::{Deserialize, Serialize};

/// Outcome of a single email authentication check (SPF, DKIM, or DMARC).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthVerdict {
    Pass,
    Fail,
    SoftFail,
    Neutral,
    None,
}

impl AuthVerdict {
    pub fn parse(s: &str) -> Option<Self> {
        let token = s.trim().trim_matches(|c: char| matches!(c, ';' | ',' | ')' | '(')).to_ascii_lowercase();
        match token.as_str() {
            "pass" | "bestguesspass" => Some(Self::Pass),
            "fail" | "hardfail" | "permerror" | "policy" => Some(Self::Fail),
            "softfail" | "temperror" => Some(Self::SoftFail),
            "neutral" => Some(Self::Neutral),
            "none" => Some(Self::None),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::Fail => "fail",
            Self::SoftFail => "softfail",
            Self::Neutral => "neutral",
            Self::None => "none",
        }
    }

    pub const fn is_fail(self) -> bool {
        matches!(self, Self::Fail | Self::SoftFail)
    }
}

/// Visual tone for the route-bar authentication badge (`ReadRouteBar`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AuthTone {
    Pass,
    Warn,
    Neutral,
}

/// Parsed SPF, DKIM and DMARC verdicts from a message's `Authentication-Results` headers.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthResults {
    pub spf: Option<AuthVerdict>,
    pub dkim: Option<AuthVerdict>,
    pub dmarc: Option<AuthVerdict>,
    pub raw: Option<String>,
}

impl AuthResults {
    /// Parses one or more `Authentication-Results` header values (joined by newlines if multiple).
    pub fn parse(header: &str) -> Self {
        let stripped = strip_comments(header);
        let mut out = Self { raw: Some(header.trim().to_owned()), ..Self::default() };
        for segment in stripped.split([';', '\n']) {
            for token in segment.split_whitespace() {
                let Some((k, v)) = token.split_once('=') else { continue };
                let Some(verdict) = AuthVerdict::parse(v) else { continue };
                match k.to_ascii_lowercase().as_str() {
                    "spf" => merge_verdict(&mut out.spf, verdict),
                    "dkim" => merge_verdict(&mut out.dkim, verdict),
                    "dmarc" => merge_verdict(&mut out.dmarc, verdict),
                    _ => {}
                }
            }
        }
        out
    }

    /// Builds from explicit provider strings (e.g. Resend's `authentication` JSON object).
    pub fn from_verdicts(spf: Option<&str>, dkim: Option<&str>, dmarc: Option<&str>) -> Self {
        let mut parts = Vec::new();
        if let Some(v) = spf {
            parts.push(format!("spf={v}"));
        }
        if let Some(v) = dkim {
            parts.push(format!("dkim={v}"));
        }
        if let Some(v) = dmarc {
            parts.push(format!("dmarc={v}"));
        }
        Self {
            spf: spf.and_then(AuthVerdict::parse),
            dkim: dkim.and_then(AuthVerdict::parse),
            dmarc: dmarc.and_then(AuthVerdict::parse),
            raw: (!parts.is_empty()).then(|| parts.join("; ")),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.spf.is_none() && self.dkim.is_none() && self.dmarc.is_none()
    }

    /// Concise route-bar badge label and tone (`ReadRouteBar`).
    pub fn badge(&self) -> Option<(String, AuthTone)> {
        if self.is_empty() {
            return None;
        }
        if self.dmarc.is_some_and(AuthVerdict::is_fail)
            || self.spf.is_some_and(AuthVerdict::is_fail)
            || self.dkim.is_some_and(AuthVerdict::is_fail)
        {
            let mut failed = Vec::new();
            if self.spf.is_some_and(AuthVerdict::is_fail) {
                failed.push("SPF fail");
            }
            if self.dkim.is_some_and(AuthVerdict::is_fail) {
                failed.push("DKIM fail");
            }
            if self.dmarc.is_some_and(AuthVerdict::is_fail) {
                failed.push("DMARC fail");
            }
            return Some((failed.join(" · "), AuthTone::Warn));
        }
        let spf_ok = self.spf == Some(AuthVerdict::Pass);
        let dkim_ok = self.dkim == Some(AuthVerdict::Pass);
        let dmarc_ok = self.dmarc == Some(AuthVerdict::Pass);
        if spf_ok && dkim_ok {
            return Some(("SPF · DKIM pass".into(), AuthTone::Pass));
        }
        let mut passed = Vec::new();
        if spf_ok {
            passed.push("SPF");
        }
        if dkim_ok {
            passed.push("DKIM");
        }
        if dmarc_ok {
            passed.push("DMARC");
        }
        if !passed.is_empty() {
            return Some((format!("{} pass", passed.join(" · ")), AuthTone::Pass));
        }
        Some(("Unverified".into(), AuthTone::Neutral))
    }

    /// Detailed breakdown for tooltips (e.g. `"SPF pass · DKIM pass · DMARC pass"`).
    pub fn detail(&self) -> Option<String> {
        let mut parts = Vec::new();
        if let Some(v) = self.spf {
            parts.push(format!("SPF {}", v.as_str()));
        }
        if let Some(v) = self.dkim {
            parts.push(format!("DKIM {}", v.as_str()));
        }
        if let Some(v) = self.dmarc {
            parts.push(format!("DMARC {}", v.as_str()));
        }
        (!parts.is_empty()).then(|| parts.join(" · "))
    }
}

/// Pass takes precedence when multiple signatures or headers are evaluated for the same mechanism.
fn merge_verdict(slot: &mut Option<AuthVerdict>, next: AuthVerdict) {
    match (*slot, next) {
        (Some(AuthVerdict::Pass), _) => {}
        (_, AuthVerdict::Pass) => *slot = Some(AuthVerdict::Pass),
        (None, v) => *slot = Some(v),
        (Some(AuthVerdict::None | AuthVerdict::Neutral), v) => *slot = Some(v),
        _ => {}
    }
}

fn strip_comments(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut depth = 0usize;
    let mut escaped = false;
    for ch in input.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if depth > 0 => escaped = true,
            '(' => {
                depth += 1;
                out.push(' ');
            }
            ')' if depth > 0 => depth -= 1,
            _ if depth == 0 => out.push(ch),
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rfc8601_authentication_results() {
        let hdr = "mx.northwind.example;\r\n \
            dkim=pass header.i=@brightwater.example header.s=s1;\r\n \
            spf=pass (mx.northwind.example: domain of jlee@brightwater.example designates 198.51.100.4 as permitted) smtp.mailfrom=jlee@brightwater.example;\r\n \
            dmarc=pass (p=REJECT sp=REJECT dis=NONE) header.from=brightwater.example";
        let auth = AuthResults::parse(hdr);
        assert_eq!(auth.spf, Some(AuthVerdict::Pass));
        assert_eq!(auth.dkim, Some(AuthVerdict::Pass));
        assert_eq!(auth.dmarc, Some(AuthVerdict::Pass));
        assert_eq!(auth.badge(), Some(("SPF · DKIM pass".into(), AuthTone::Pass)));
        assert_eq!(auth.detail().as_deref(), Some("SPF pass · DKIM pass · DMARC pass"));
    }

    #[test]
    fn dmarc_or_spf_failure_warns() {
        let hdr = "mx.northwind.example; spf=softfail (fail comment spf=pass); dkim=pass; dmarc=fail";
        let auth = AuthResults::parse(hdr);
        assert_eq!(auth.spf, Some(AuthVerdict::SoftFail));
        assert_eq!(auth.dkim, Some(AuthVerdict::Pass));
        assert_eq!(auth.dmarc, Some(AuthVerdict::Fail));
        assert_eq!(auth.badge(), Some(("SPF fail · DMARC fail".into(), AuthTone::Warn)));
    }

    #[test]
    fn multiple_dkim_signatures_pass_if_any_passes() {
        let hdr = "mx.example; dkim=fail header.d=fwd.example; dkim=pass header.d=stripe.com; spf=pass";
        let auth = AuthResults::parse(hdr);
        assert_eq!(auth.dkim, Some(AuthVerdict::Pass));
        assert_eq!(auth.badge(), Some(("SPF · DKIM pass".into(), AuthTone::Pass)));
    }

    #[test]
    fn builds_from_resend_verdicts() {
        let auth = AuthResults::from_verdicts(Some("pass"), Some("pass"), Some("pass"));
        assert_eq!(auth.badge(), Some(("SPF · DKIM pass".into(), AuthTone::Pass)));
        assert_eq!(auth.detail().as_deref(), Some("SPF pass · DKIM pass · DMARC pass"));
    }
}
