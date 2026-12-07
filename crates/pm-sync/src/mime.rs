//! Shared RFC 5322 MIME message builder backed by `lettre`.
//!
//! - IMAP/SMTP calls [`build`] with `keep_bcc = false` so `Bcc` stays in the SMTP envelope only
//!   and is stripped from the formatted headers.
//! - Gmail REST (`messages.send`, `drafts.create`, `drafts.update`, `drafts.send`) calls
//!   [`build`] / [`build_with_id`] / [`build_draft`] with `keep_bcc = true`, because Gmail reads
//!   recipients from the `To`/`Cc`/`Bcc` headers of the raw RFC 5322 upload and strips `Bcc`
//!   itself on delivery.

use lettre::address::Envelope;
use lettre::message::{Attachment, Mailbox as LMailbox, MultiPart, SinglePart, header::ContentType};
use lettre::{Address as LAddress, Message};
use pm_core::Address;

use crate::{Error, Outgoing, Result};

fn parse_addr(a: &Address) -> Result<LAddress> {
    // Never include the address itself in the error string (GOOGLE_VERIFICATION.md §4 rule 7).
    a.email.trim().parse().map_err(|_| Error::Invalid("invalid email address".into()))
}

fn mailbox(a: &Address) -> Result<LMailbox> {
    Ok(LMailbox::new(a.name.clone(), parse_addr(a)?))
}

/// Generates a fresh RFC 5322 Message-ID (without angle brackets) using the sender's domain.
pub fn generate_message_id(from_email: &str) -> Result<String> {
    let domain = from_email.trim().rsplit_once('@').map(|(_, d)| d).filter(|d| !d.is_empty()).unwrap_or("penmail.invalid");
    Ok(format!("{}@{domain}", pm_crypto::random_token(18)?))
}

/// Builds an RFC 5322 message for sending: returns `(message_id_without_brackets, Message)`.
///
/// Pass `keep_bcc = false` for SMTP submission and `keep_bcc = true` for Gmail REST uploads.
pub fn build(msg: &Outgoing, keep_bcc: bool) -> Result<(String, Message)> {
    build_inner(msg, keep_bcc, msg.message_id.as_deref(), false)
}

/// Builds an RFC 5322 message with an explicit `message_id` (without angle brackets) when
/// provided, or generates a fresh one.
pub fn build_with_id(msg: &Outgoing, keep_bcc: bool, message_id: Option<&str>) -> Result<(String, Message)> {
    build_inner(msg, keep_bcc, message_id.or(msg.message_id.as_deref()), false)
}

/// Builds an RFC 5322 message for a work-in-progress draft, allowing empty `To`/`Cc`/`Bcc`
/// recipient lists without inserting synthetic recipient headers.
pub fn build_draft(msg: &Outgoing, keep_bcc: bool) -> Result<(String, Message)> {
    build_inner(msg, keep_bcc, msg.message_id.as_deref(), true)
}

fn build_inner(msg: &Outgoing, keep_bcc: bool, explicit_id: Option<&str>, allow_empty_recipients: bool) -> Result<(String, Message)> {
    let id = match explicit_id.map(crate::parse::bare_id).filter(|s| !s.is_empty()) {
        Some(existing) => existing,
        None => generate_message_id(&msg.from.email)?,
    };
    let from_addr = parse_addr(&msg.from)?;
    let mut b = Message::builder()
        .from(LMailbox::new(msg.from.name.clone(), from_addr.clone()))
        .subject(msg.subject.clone())
        .message_id(Some(format!("<{id}>")))
        .date_now();
    if keep_bcc {
        b = b.keep_bcc();
    }
    for a in &msg.to {
        b = b.to(mailbox(a)?);
    }
    for a in &msg.cc {
        b = b.cc(mailbox(a)?);
    }
    for a in &msg.bcc {
        b = b.bcc(mailbox(a)?);
    }
    if allow_empty_recipients && msg.to.is_empty() && msg.cc.is_empty() && msg.bcc.is_empty() {
        // lettre's Message::build requires an envelope with at least one recipient, even though
        // the envelope is never serialized into formatted() headers.
        let env = Envelope::new(Some(from_addr.clone()), vec![from_addr]).map_err(|_| Error::Invalid("invalid email address".into()))?;
        b = b.envelope(env);
    }
    if let Some(irt) = msg.in_reply_to.as_deref().map(crate::parse::bare_id).filter(|s| !s.is_empty()) {
        b = b.in_reply_to(format!("<{irt}>"));
    }
    let refs: Vec<String> =
        msg.references.iter().map(|r| crate::parse::bare_id(r)).filter(|s| !s.is_empty()).map(|r| format!("<{r}>")).collect();
    if !refs.is_empty() {
        b = b.references(refs.join(" "));
    }
    let m = match (&msg.html, msg.attachments.is_empty()) {
        (None, true) => b.header(ContentType::TEXT_PLAIN).body(msg.text.clone()),
        (Some(html), true) => b.multipart(MultiPart::alternative_plain_html(msg.text.clone(), html.clone())),
        (html_opt, false) => {
            let mut mixed = match html_opt {
                Some(html) => MultiPart::mixed().multipart(MultiPart::alternative_plain_html(msg.text.clone(), html.clone())),
                None => MultiPart::mixed().singlepart(SinglePart::plain(msg.text.clone())),
            };
            for att in &msg.attachments {
                let ct = att
                    .content_type
                    .parse::<ContentType>()
                    .unwrap_or(ContentType::parse("application/octet-stream").unwrap_or(ContentType::TEXT_PLAIN));
                mixed = mixed.singlepart(Attachment::new(att.filename.clone()).body(att.data.clone(), ct));
            }
            b.multipart(mixed)
        }
    }
    .map_err(|_| Error::Smtp("couldn't build MIME message".into()))?;
    Ok((id, m))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn sample_outgoing() -> Outgoing {
        Outgoing {
            from: Address::new(Some("Alex Rivera"), "alex@northwind.example"),
            to: vec![Address::new(Some("Mira Santos"), "mira@lakeside.example")],
            cc: vec![Address::new(Some("Jordan Lee"), "jordan@brightwater.example")],
            bcc: vec![Address::new(Some("Audit"), "audit@northwind.example")],
            subject: "Quarterly review".into(),
            text: "Looks good.".into(),
            html: None,
            attachments: vec![],
            in_reply_to: Some("parent@lakeside.example".into()),
            references: vec!["root@lakeside.example".into(), "parent@lakeside.example".into()],
            send_at: None,
            provider_thread: None,
            message_id: None,
        }
    }

    #[test]
    fn keep_bcc_false_strips_bcc_header_and_keep_bcc_true_preserves_it() {
        let out = sample_outgoing();

        let (id_smtp, msg_smtp) = build(&out, false).unwrap();
        let raw_smtp = String::from_utf8(msg_smtp.formatted()).unwrap();
        assert!(id_smtp.ends_with("@northwind.example"));
        assert!(!raw_smtp.contains("audit@northwind.example"), "SMTP must strip Bcc header");
        assert_eq!(msg_smtp.envelope().to().len(), 3);

        let (id_gmail, msg_gmail) = build(&out, true).unwrap();
        let raw_gmail = String::from_utf8(msg_gmail.formatted()).unwrap();
        assert!(id_gmail.ends_with("@northwind.example"));
        assert!(raw_gmail.contains("Bcc: Audit <audit@northwind.example>"), "Gmail must keep Bcc header: {raw_gmail}");
        assert!(raw_gmail.contains("In-Reply-To: <parent@lakeside.example>"));
        assert!(raw_gmail.contains("References: <root@lakeside.example> <parent@lakeside.example>"));
    }

    #[test]
    fn build_draft_allows_empty_recipients_without_adding_to_header() {
        let mut out = sample_outgoing();
        out.to.clear();
        out.cc.clear();
        out.bcc.clear();

        assert!(build(&out, true).is_err());
        let (_, draft_msg) = build_draft(&out, true).unwrap();
        let raw = String::from_utf8(draft_msg.formatted()).unwrap();
        assert!(raw.contains("<alex@northwind.example>"), "draft must keep From header: {raw}");
        assert!(!raw.contains("\r\nTo:"), "draft with no recipients must not synthesize a To header: {raw}");
    }

    #[test]
    fn bad_address_error_never_leaks_the_address() {
        let mut out = sample_outgoing();
        out.to = vec![Address::new(None, "canary-bad-addr-991-missing-at")];
        let err = build(&out, true).unwrap_err();
        assert!(!err.to_string().contains("canary-bad-addr-991"));
        assert!(!format!("{err:?}").contains("canary-bad-addr-991"));
    }
}
