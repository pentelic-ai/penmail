//! Hand-rolled parser for Mozilla Thunderbird ISPDB / autoconfig `config-v1.1.xml` files.
//!
//! Keeps zero extra crate dependencies while extracting `<displayShortName>` / `<displayName>`,
//! `<incomingServer type="imap">`, and `<outgoingServer type="smtp">`.

use pm_core::{Endpoint, ImapSettings, Security};

/// Parsed autoconfig XML result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Autoconfig {
    pub display_name: Option<String>,
    pub imap: Option<Endpoint>,
    pub smtp: Option<Endpoint>,
    pub username: Option<String>,
}

impl Autoconfig {
    pub fn into_settings(self, email: &str) -> Option<(ImapSettings, Option<String>)> {
        let (imap, smtp) = (self.imap?, self.smtp?);
        let username = self.username.unwrap_or_else(|| email.trim().to_owned());
        Some((ImapSettings { imap, smtp, username }, self.display_name))
    }
}

/// Parses a Mozilla `config-v1.1.xml` payload for `email`.
pub fn parse(xml: &str, email: &str) -> Option<Autoconfig> {
    let cleaned = strip_comments(xml);
    if !cleaned.contains("<clientConfig") && !cleaned.contains("<emailProvider") {
        return None;
    }
    let display_name = tag_text(&cleaned, "displayShortName").or_else(|| tag_text(&cleaned, "displayName"));

    let mut best_imap: Option<(Endpoint, Option<String>)> = None;
    for block in blocks(&cleaned, "incomingServer", Some(("type", "imap"))) {
        if let Some((ep, user)) = parse_server(block, email)
            && better_endpoint(best_imap.as_ref().map(|(e, _)| e), &ep)
        {
            best_imap = Some((ep, user));
        }
    }

    let mut best_smtp: Option<(Endpoint, Option<String>)> = None;
    for block in blocks(&cleaned, "outgoingServer", Some(("type", "smtp"))) {
        if let Some((ep, user)) = parse_server(block, email)
            && better_endpoint(best_smtp.as_ref().map(|(e, _)| e), &ep)
        {
            best_smtp = Some((ep, user));
        }
    }

    if best_imap.is_none() && best_smtp.is_none() {
        return None;
    }
    let username = best_imap.as_ref().and_then(|(_, u)| u.clone()).or_else(|| best_smtp.as_ref().and_then(|(_, u)| u.clone()));
    Some(Autoconfig { display_name, imap: best_imap.map(|(e, _)| e), smtp: best_smtp.map(|(e, _)| e), username })
}

fn better_endpoint(current: Option<&Endpoint>, candidate: &Endpoint) -> bool {
    let rank = |s: Security| match s {
        Security::Tls => 2,
        Security::StartTls => 1,
        Security::Plain => 0,
    };
    match current {
        None => true,
        Some(cur) => rank(candidate.security) > rank(cur.security),
    }
}

fn parse_server(block: &str, email: &str) -> Option<(Endpoint, Option<String>)> {
    let host = tag_text(block, "hostname")?;
    let port: u16 = tag_text(block, "port")?.parse().ok()?;
    let socket = tag_text(block, "socketType")?;
    let security = match socket.trim().to_ascii_uppercase().as_str() {
        "SSL" | "TLS" => Security::Tls,
        "STARTTLS" => Security::StartTls,
        // Never select plaintext IMAP/SMTP from autoconfig.
        _ => return None,
    };
    let username = tag_text(block, "username").map(|u| substitute_placeholders(&u, email));
    Some((Endpoint::new(host, port, security), username))
}

fn substitute_placeholders(template: &str, email: &str) -> String {
    let email = email.trim();
    let (local, domain) = email.rsplit_once('@').unwrap_or((email, ""));
    template.replace("%EMAILADDRESS%", email).replace("%EMAILLOCALPART%", local).replace("%EMAILDOMAIN%", domain)
}

fn strip_comments(xml: &str) -> String {
    let mut out = String::with_capacity(xml.len());
    let mut rest = xml;
    while let Some(start) = rest.find("<!--") {
        out.push_str(&rest[..start]);
        match rest[start + 4..].find("-->") {
            Some(end) => rest = &rest[start + 4 + end + 3..],
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

fn blocks<'a>(xml: &'a str, tag: &str, required_attr: Option<(&str, &str)>) -> Vec<&'a str> {
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find(&open) {
        let after = &rest[start + open.len()..];
        // Ensure tag boundary (space, '>', or '/').
        let Some(first) = after.bytes().next() else { break };
        if !matches!(first, b' ' | b'\t' | b'\r' | b'\n' | b'>' | b'/') {
            rest = after;
            continue;
        }
        let Some(gt) = after.find('>') else { break };
        let attrs = &after[..gt];
        let body_start = &after[gt + 1..];
        let Some(end) = body_start.find(&close) else { break };
        let body = &body_start[..end];
        let attr_ok = match required_attr {
            None => true,
            Some((k, v)) => attr_matches(attrs, k, v),
        };
        if attr_ok {
            out.push(body);
        }
        rest = &body_start[end + close.len()..];
    }
    out
}

fn attr_matches(attrs: &str, key: &str, val: &str) -> bool {
    let double = format!("{key}=\"{val}\"");
    let single = format!("{key}='{val}'");
    attrs.to_ascii_lowercase().contains(&double.to_ascii_lowercase()) || attrs.to_ascii_lowercase().contains(&single.to_ascii_lowercase())
}

fn tag_text(xml: &str, tag: &str) -> Option<String> {
    let body = blocks(xml, tag, None).into_iter().next()?;
    let decoded = unescape(body.trim());
    (!decoded.is_empty()).then_some(decoded)
}

fn unescape(s: &str) -> String {
    s.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'")
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn fixture(name: &str) -> String {
        std::fs::read_to_string(format!("{}/tests/fixtures/autoconfig/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
    }

    #[test]
    fn parses_fastmail_ssl_autoconfig() {
        let cfg = parse(&fixture("fastmail.xml"), "me@alexrivera.example").unwrap();
        assert_eq!(cfg.display_name.as_deref(), Some("Fastmail"));
        let (settings, name) = cfg.into_settings("me@alexrivera.example").unwrap();
        assert_eq!(name.as_deref(), Some("Fastmail"));
        assert_eq!(settings.imap, Endpoint::new("imap.fastmail.com", 993, Security::Tls));
        assert_eq!(settings.smtp, Endpoint::new("smtp.fastmail.com", 465, Security::Tls));
        assert_eq!(settings.username, "me@alexrivera.example");
    }

    #[test]
    fn prefers_starttls_over_plain_and_substitutes_localpart() {
        let cfg = parse(&fixture("starttls.xml"), "billing@northwind.example").unwrap();
        assert_eq!(cfg.display_name.as_deref(), Some("Northwind"));
        let (settings, _) = cfg.into_settings("billing@northwind.example").unwrap();
        assert_eq!(settings.imap, Endpoint::new("imap.northwind.example", 143, Security::StartTls));
        assert_eq!(settings.smtp, Endpoint::new("smtp.northwind.example", 587, Security::StartTls));
        assert_eq!(settings.username, "billing");
    }

    #[test]
    fn rejects_non_autoconfig_html() {
        assert!(parse("<html><body>404 Not Found</body></html>", "a@b.example").is_none());
    }
}
