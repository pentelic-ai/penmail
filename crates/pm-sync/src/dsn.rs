//! RFC 3464 Delivery Status Notification (DSN) and Mailer-Daemon bounce parsing, plus
//! closest-contact suggestion from known addresses.

use crate::parse;

/// Parsed details of a bounced email (RFC 3464 DSN or Mailer-Daemon notice).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BounceReport {
    /// The address that bounced (e.g. `m.santos@lakeside.example`).
    pub recipient: String,
    /// Domain of the bounced recipient (e.g. `lakeside.example`).
    pub domain: String,
    /// SMTP enhanced status code (e.g. `550 5.1.1` or `5.1.1`).
    pub status_code: String,
    /// Short heading for the inline bounce card (e.g. `Address not found at lakeside.example`).
    pub title: String,
    /// Human-readable explanation of why delivery failed.
    pub detail: String,
    /// Raw diagnostic line from the server, when present.
    pub diagnostic: Option<String>,
    /// Subject of the original message that bounced, when recovered.
    pub original_subject: Option<String>,
    /// Sender identity used on the original message, when recovered.
    pub original_from: Option<String>,
    /// RFC 3464 Action value (`failed`, `delayed`, etc.).
    pub action: String,
}

/// Parses an RFC 5322 message as a delivery bounce / DSN. Returns `None` for normal mail.
pub fn parse_bounce(raw: &[u8]) -> Option<BounceReport> {
    let full = parse::parse_for_reader(&pm_core::MessageId::new("dsn"), raw);
    parse_bounce_from_full(raw, &full)
}

/// Parses a delivery bounce / DSN using an already-parsed [`parse::FullMessage`].
///
/// Normal mail returns `None` without re-parsing MIME or scanning/lowercasing the raw payload.
pub fn parse_bounce_from_full(raw: &[u8], full: &parse::FullMessage) -> Option<BounceReport> {
    let parsed = &full.headers;
    let body = &full.body;

    let has_dsn_part = full.has_dsn_part;
    let from_daemon = parsed.from.as_ref().is_some_and(|f| {
        let e = f.email.to_ascii_lowercase();
        let n = f.name.as_deref().unwrap_or("").to_ascii_lowercase();
        e.contains("mailer-daemon")
            || e.starts_with("postmaster@")
            || e.contains("mail-daemon")
            || e.contains("bounce")
            || n.contains("mail delivery")
            || n.contains("mailer-daemon")
    });
    let subj_lc = parsed.subject.to_ascii_lowercase();
    let bounce_subject = subj_lc.contains("undelivered")
        || subj_lc.contains("undeliverable")
        || subj_lc.contains("delivery status notification")
        || subj_lc.contains("mail delivery failed")
        || subj_lc.contains("returned mail")
        || subj_lc.contains("failure notice");

    if !has_dsn_part && !(from_daemon && (bounce_subject || body_looks_like_bounce(&body.text))) {
        return None;
    }

    let raw_str = String::from_utf8_lossy(raw);

    let mut action = String::from("failed");
    let mut enhanced_status: Option<String> = None;
    let mut smtp_code: Option<String> = None;
    let mut recipient: Option<String> = None;
    let mut diagnostic: Option<String> = None;
    let mut orig_subject: Option<String> = None;
    let mut orig_from: Option<String> = None;

    // Scan RFC 3464 fields across the raw source (unfolding continuation lines).
    let unfolded = unfold_headers(&raw_str);
    for line in unfolded.lines() {
        let trimmed = line.trim();
        let Some((k, v)) = trimmed.split_once(':') else { continue };
        let key = k.trim().to_ascii_lowercase();
        let val = v.trim();
        match key.as_str() {
            "action" if !val.is_empty() => {
                action = val.to_ascii_lowercase();
            }
            "status" if enhanced_status.is_none() => {
                if let Some(code) = extract_enhanced_status(val) {
                    enhanced_status = Some(code);
                }
            }
            "final-recipient" | "original-recipient" if recipient.is_none() => {
                if let Some(addr) = extract_dsn_recipient(val) {
                    recipient = Some(addr);
                }
            }
            "diagnostic-code" if diagnostic.is_none() => {
                let cleaned = val.split_once(';').map(|(_, rest)| rest.trim()).unwrap_or(val);
                if !cleaned.is_empty() {
                    diagnostic = Some(cleaned.to_owned());
                    if smtp_code.is_none() {
                        smtp_code = extract_smtp_3digit(cleaned);
                    }
                    if enhanced_status.is_none() {
                        enhanced_status = extract_enhanced_status(cleaned);
                    }
                }
            }
            _ => {}
        }
    }

    // Recover original Subject / From from embedded message/rfc822 or text/rfc822-headers.
    if let Some(embedded) = extract_embedded_rfc822(&raw_str) {
        let inner = parse::parse(embedded.as_bytes());
        if !inner.subject.is_empty() {
            orig_subject = Some(inner.subject);
        }
        if let Some(f) = inner.from {
            orig_from = Some(f.email);
        }
        if recipient.is_none()
            && let Some(t) = inner.to.first()
        {
            recipient = Some(t.email.clone());
        }
    }

    // Heuristic fallback from plain-text body when RFC 3464 fields were absent.
    let search_text = if body.text.is_empty() { raw_str.as_ref() } else { body.text.as_str() };
    if recipient.is_none() {
        recipient = extract_email_from_text(search_text);
    }
    if smtp_code.is_none() {
        smtp_code = extract_smtp_3digit(search_text);
    }
    if enhanced_status.is_none() {
        enhanced_status = extract_enhanced_status(search_text);
    }
    if orig_subject.is_none() {
        orig_subject = strip_bounce_subject_prefix(&parsed.subject);
    }

    let recipient = recipient?;
    let domain = recipient.rsplit_once('@').map(|(_, d)| d.to_ascii_lowercase()).unwrap_or_default();
    let status_code = match (&smtp_code, &enhanced_status) {
        (Some(s3), Some(enh)) => format!("{s3} {enh}"),
        (Some(s3), None) => s3.clone(),
        (None, Some(enh)) => enh.clone(),
        (None, None) => "550 5.1.1".into(),
    };
    let (title, detail) = describe_bounce(&status_code, &domain, diagnostic.as_deref());

    Some(BounceReport {
        recipient,
        domain,
        status_code,
        title,
        detail,
        diagnostic,
        original_subject: orig_subject,
        original_from: orig_from,
        action,
    })
}

/// Suggests the closest known email address for a bounced recipient, preferring addresses on the
/// same domain with the smallest edit distance.
pub fn suggest_contact(bounced: &str, known: &[String]) -> Option<String> {
    let bounced_lc = bounced.trim().to_ascii_lowercase();
    let (b_local, b_domain) = bounced_lc.split_once('@')?;
    let mut best: Option<(usize, usize, String)> = None;
    for candidate in known {
        let cand_lc = candidate.trim().to_ascii_lowercase();
        if cand_lc == bounced_lc || cand_lc.is_empty() {
            continue;
        }
        let Some((c_local, c_domain)) = cand_lc.split_once('@') else { continue };
        if c_local.starts_with("noreply") || c_local.starts_with("no-reply") || c_local.starts_with("mailer-daemon") {
            continue;
        }
        let same_domain = c_domain == b_domain;
        let dist = levenshtein(b_local, c_local);
        let full_dist = levenshtein(&bounced_lc, &cand_lc);
        if same_domain {
            // Same domain is always a strong candidate (prefer closest local part).
            let rank = (0usize, dist);
            if best.as_ref().is_none_or(|b| rank < (b.0, b.1)) {
                best = Some((rank.0, rank.1, cand_lc));
            }
        } else if full_dist <= 3 {
            // Cross-domain typo (e.g. `lakeside.exmaple`).
            let rank = (1usize, full_dist);
            if best.as_ref().is_none_or(|b| rank < (b.0, b.1)) {
                best = Some((rank.0, rank.1, cand_lc));
            }
        }
    }
    best.map(|(_, _, addr)| addr)
}

fn describe_bounce(status_code: &str, domain: &str, diagnostic: Option<&str>) -> (String, String) {
    let diag_lc = diagnostic.unwrap_or("").to_ascii_lowercase();
    if status_code.contains("5.1.1") || status_code.starts_with("550") || diag_lc.contains("user unknown") || diag_lc.contains("no such") {
        let title = if domain.is_empty() { "Address not found".into() } else { format!("Address not found at {domain}") };
        return (title, "Mailer-Daemon returned your message because no mailbox exists at this address. Nothing was delivered.".into());
    }
    if status_code.contains("5.2.2") || diag_lc.contains("over quota") || diag_lc.contains("mailbox full") {
        let title = if domain.is_empty() { "Recipient mailbox is full".into() } else { format!("Mailbox full at {domain}") };
        return (title, "The recipient's mailbox is out of storage and rejected the message. Nothing was delivered.".into());
    }
    if status_code.contains("5.2.3") || diag_lc.contains("too large") || diag_lc.contains("size limit") {
        return (
            "Message rejected for size".into(),
            "The recipient's mail server rejected this message because it exceeded its size limit.".into(),
        );
    }
    let title = if domain.is_empty() { "Message could not be delivered".into() } else { format!("Delivery failed at {domain}") };
    let detail = diagnostic
        .map(|d| format!("Mailer-Daemon returned your message: {d}"))
        .unwrap_or_else(|| "Mailer-Daemon returned your message because the recipient server rejected it.".into());
    (title, detail)
}

fn body_looks_like_bounce(text: &str) -> bool {
    let lc = text.to_ascii_lowercase();
    lc.contains("550 ")
        || lc.contains("5.1.1")
        || lc.contains("user unknown")
        || lc.contains("does not exist")
        || lc.contains("delivery failed")
}

fn unfold_headers(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for line in raw.lines() {
        if (line.starts_with(' ') || line.starts_with('\t')) && !out.is_empty() {
            out.push(' ');
            out.push_str(line.trim());
        } else {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(line.trim_end_matches('\r'));
        }
    }
    out
}

fn extract_dsn_recipient(val: &str) -> Option<String> {
    let after = val.split_once(';').map(|(_, r)| r).unwrap_or(val).trim();
    let cleaned = after.trim_matches(|c| c == '<' || c == '>' || c == '"' || c == '\'');
    if cleaned.contains('@') && !cleaned.contains(' ') { Some(cleaned.to_ascii_lowercase()) } else { extract_email_from_text(after) }
}

fn extract_enhanced_status(s: &str) -> Option<String> {
    for tok in s.split(|c: char| !(c.is_ascii_digit() || c == '.')) {
        let mut parts = tok.split('.');
        if let (Some(a), Some(b), Some(c), None) = (parts.next(), parts.next(), parts.next(), parts.next())
            && matches!(a, "2" | "4" | "5")
            && !b.is_empty()
            && !c.is_empty()
            && b.len() <= 3
            && c.len() <= 3
        {
            return Some(tok.to_owned());
        }
    }
    None
}

fn extract_smtp_3digit(s: &str) -> Option<String> {
    for tok in s.split(|c: char| !c.is_ascii_digit()) {
        if tok.len() == 3 && (tok.starts_with('4') || tok.starts_with('5')) {
            return Some(tok.to_owned());
        }
    }
    None
}

fn extract_email_from_text(text: &str) -> Option<String> {
    for tok in text.split_whitespace() {
        let cleaned = tok.trim_matches(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '@' | '.' | '_' | '-' | '+'));
        if let Some((local, dom)) = cleaned.split_once('@')
            && !local.is_empty()
            && dom.contains('.')
            && !local.eq_ignore_ascii_case("mailer-daemon")
            && !local.eq_ignore_ascii_case("postmaster")
        {
            return Some(cleaned.to_ascii_lowercase());
        }
    }
    None
}

fn extract_embedded_rfc822(raw: &str) -> Option<&str> {
    let lc = raw.to_ascii_lowercase();
    let idx = lc.find("content-type: message/rfc822").or_else(|| lc.find("content-type: text/rfc822-headers"))?;
    let rest = &raw[idx..];
    let sep = rest.find("\r\n\r\n").map(|i| i + 4).or_else(|| rest.find("\n\n").map(|i| i + 2))?;
    Some(&rest[sep..])
}

fn strip_bounce_subject_prefix(subject: &str) -> Option<String> {
    let s = subject.trim();
    for prefix in
        ["Undelivered Mail Returned to Sender:", "Undeliverable:", "Mail delivery failed:", "Delivery Status Notification (Failure):"]
    {
        if let Some(rest) = s.strip_prefix(prefix) {
            let trimmed = rest.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_owned());
            }
        }
    }
    None
}

fn levenshtein(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut curr = vec![0; b.len() + 1];
    for (i, ca) in a.iter().enumerate() {
        curr[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cost = usize::from(ca != cb);
            curr[j + 1] = (prev[j + 1] + 1).min(curr[j] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[b.len()]
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    const RFC3464_DSN: &[u8] = b"From: Mail Delivery System <MAILER-DAEMON@fernhill.example>\r\n\
To: support@fernhill.example\r\n\
Subject: Undelivered Mail Returned to Sender\r\n\
MIME-Version: 1.0\r\n\
Content-Type: multipart/report; report-type=delivery-status; boundary=\"b1\"\r\n\
\r\n\
--b1\r\n\
Content-Type: text/plain; charset=utf-8\r\n\
\r\n\
Your message could not be delivered to m.santos@lakeside.example.\r\n\
\r\n\
--b1\r\n\
Content-Type: message/delivery-status\r\n\
\r\n\
Reporting-MTA: dns; mx.fernhill.example\r\n\
\r\n\
Final-Recipient: rfc822; m.santos@lakeside.example\r\n\
Action: failed\r\n\
Status: 5.1.1\r\n\
Diagnostic-Code: smtp; 550 5.1.1 <m.santos@lakeside.example>: Recipient address rejected: User unknown\r\n\
\r\n\
--b1\r\n\
Content-Type: text/rfc822-headers\r\n\
\r\n\
From: support@fernhill.example\r\n\
To: m.santos@lakeside.example\r\n\
Subject: Can't export case to PDF\r\n\
\r\n\
--b1--\r\n";

    #[test]
    fn parses_rfc3464_dsn() {
        let r = parse_bounce(RFC3464_DSN).expect("should parse DSN");
        assert_eq!(r.recipient, "m.santos@lakeside.example");
        assert_eq!(r.domain, "lakeside.example");
        assert_eq!(r.status_code, "550 5.1.1");
        assert_eq!(r.title, "Address not found at lakeside.example");
        assert_eq!(r.original_subject.as_deref(), Some("Can't export case to PDF"));
        assert_eq!(r.original_from.as_deref(), Some("support@fernhill.example"));
        assert_eq!(r.action, "failed");
    }

    #[test]
    fn parses_plain_mailer_daemon_bounce() {
        let raw = b"From: MAILER-DAEMON@mx.example\r\n\
To: alex@northwind.example\r\n\
Subject: Mail delivery failed: Invoice #1042\r\n\
Content-Type: text/plain\r\n\
\r\n\
Delivery failed to <theo.m@oakline.example>: 550 5.1.1 User unknown.\r\n";
        let r = parse_bounce(raw).expect("should parse plain bounce");
        assert_eq!(r.recipient, "theo.m@oakline.example");
        assert_eq!(r.domain, "oakline.example");
        assert_eq!(r.status_code, "550 5.1.1");
        assert_eq!(r.original_subject.as_deref(), Some("Invoice #1042"));
    }

    #[test]
    fn normal_mail_is_not_a_bounce() {
        let raw = b"From: Mira Santos <mira@lakeside.example>\r\n\
To: support@fernhill.example\r\n\
Subject: Can't export case to PDF\r\n\
Content-Type: text/plain\r\n\
\r\n\
Hi Alex, every time I click Export it spins.\r\n";
        assert!(parse_bounce(raw).is_none());
    }

    #[test]
    fn suggests_closest_contact_on_same_domain() {
        let known = vec![
            "jordan@brightwater.example".into(),
            "mira@lakeside.example".into(),
            "nina@lakeside.example".into(),
            "noreply@lakeside.example".into(),
        ];
        assert_eq!(suggest_contact("m.santos@lakeside.example", &known).as_deref(), Some("mira@lakeside.example"));
        assert_eq!(suggest_contact("mir@lakeside.example", &known).as_deref(), Some("mira@lakeside.example"));
        assert_eq!(suggest_contact("jordan@brightwatr.example", &known).as_deref(), Some("jordan@brightwater.example"));
    }
}
