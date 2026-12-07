//! Turning RFC 5322 headers and bodies into Penmail's types with `mail-parser`.

use base64::Engine as _;
use mail_parser::{AddressList, HeaderName, MessageParser};
use pm_core::{
    AccountId, Address, Attachment, AuthResults, CalendarInvite, Flags, MailboxId, MessageId, MessageMeta, ThreadId, snippet_of,
};

pub const SNIPPET: usize = 180;

fn addresses(list: Option<AddressList<'_>>) -> Vec<Address> {
    let Some(list) = list else { return Vec::new() };
    list.mailboxes().filter_map(|m| m.address().map(|a| Address::new(m.name(), a))).collect()
}

/// Strips `<…>` from a Message-ID.
pub fn bare_id(s: &str) -> String {
    s.trim().trim_start_matches('<').trim_end_matches('>').to_owned()
}

/// Header fields parsed from a message's header block (and, when present, the start of its
/// body for the snippet).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Parsed {
    pub message_id: Option<String>,
    pub in_reply_to: Option<String>,
    pub references: Vec<String>,
    pub from: Option<Address>,
    pub to: Vec<Address>,
    pub cc: Vec<Address>,
    pub subject: String,
    pub date: Option<i64>,
    pub snippet: String,
    pub has_attachments: bool,
    pub auth_results: Option<String>,
}

/// Complete single-pass parse of an RFC 5322 message for the reader: headers, readable body,
/// attachment metadata (measured without base64-decoding file attachments), only the inline
/// `cid:` images referenced by the HTML body, any calendar invite, and a DSN bounce flag.
#[derive(Debug, Clone, Default)]
pub struct FullMessage {
    pub headers: Parsed,
    pub body: Body,
    pub attachments: Vec<Attachment>,
    pub inline_images: Vec<(Attachment, Vec<u8>)>,
    pub invite: Option<CalendarInvite>,
    pub has_dsn_part: bool,
}

fn parse_headers_from(m: mail_parser::MessageRef<'_>) -> Parsed {
    let h = m.headers();
    let snippet = m.body_preview(SNIPPET * 2).map(|t| snippet_of(&t, SNIPPET)).unwrap_or_default();
    let auth_results = extract_auth_header(h);
    Parsed {
        message_id: h.message_id().map(bare_id),
        in_reply_to: h.in_reply_to().and_then(|l| l.first().map(bare_id)),
        references: h.references().map(|l| l.iter().map(bare_id).collect()).unwrap_or_default(),
        from: addresses(h.from()).into_iter().next(),
        to: addresses(h.to()),
        cc: addresses(h.cc()),
        subject: h.subject().unwrap_or_default().trim().to_owned(),
        date: h.date().map(|d| d.to_timestamp()),
        snippet,
        has_attachments: m.has_attachments(),
        auth_results,
    }
}

/// Parses a header block, or a whole message.
pub fn parse(raw: &[u8]) -> Parsed {
    let Some(msg) = MessageParser::new().parse(raw) else {
        return Parsed::default();
    };
    parse_headers_from(msg.root())
}

fn extract_auth_header(h: mail_parser::Headers<'_>) -> Option<String> {
    let mut vals: Vec<String> = Vec::new();
    for name in [HeaderName::AuthenticationResults, HeaderName::ArcAuthenticationResults, HeaderName::XMsExchangeAuthenticationResults] {
        for hdr in h.all(name) {
            let s = String::from_utf8_lossy(hdr.raw_value()).trim().to_owned();
            if !s.is_empty() {
                vals.push(s);
            }
        }
        if !vals.is_empty() {
            break;
        }
    }
    (!vals.is_empty()).then(|| vals.join("\n"))
}

/// Parses SPF/DKIM/DMARC verdicts from a raw message's `Authentication-Results` headers.
pub fn auth_results(raw: &[u8]) -> Option<AuthResults> {
    let p = parse(raw);
    let hdr = p.auth_results.as_deref()?;
    let res = AuthResults::parse(hdr);
    (!res.is_empty()).then_some(res)
}

/// Builds the stored metadata for an IMAP message.
#[allow(clippy::too_many_arguments)]
pub fn imap_meta(
    account: &AccountId,
    mailbox: &MailboxId,
    uid_validity: u32,
    uid: u32,
    raw_headers: &[u8],
    body_start: Option<&[u8]>,
    flags: Flags,
    size: u32,
    internal_date: Option<i64>,
) -> MessageMeta {
    let p = parse(raw_headers);
    // The snippet comes from the first bytes of the body, parsed with the headers so the
    // transfer encoding and charset are honoured.
    let snippet = match body_start {
        Some(body) if p.snippet.is_empty() => {
            let mut whole = raw_headers.to_vec();
            if !whole.ends_with(b"\r\n\r\n") && !whole.ends_with(b"\n\n") {
                whole.extend_from_slice(b"\r\n");
            }
            whole.extend_from_slice(body);
            parse(&whole).snippet
        }
        _ => p.snippet.clone(),
    };
    let id = MessageId::imap(mailbox, uid_validity, uid);
    MessageMeta {
        thread: ThreadId::new(p.message_id.clone().unwrap_or_else(|| id.to_string())),
        id,
        account: account.clone(),
        mailbox: mailbox.clone(),
        uid,
        remote_id: None,
        message_id: p.message_id,
        in_reply_to: p.in_reply_to,
        references: p.references,
        from: p.from,
        to: p.to,
        cc: p.cc,
        subject: p.subject,
        snippet,
        date: p.date.or(internal_date).unwrap_or(0),
        flags,
        size,
        has_attachments: p.has_attachments,
    }
}

/// The readable parts of a full message: plain text (for search and plain readers) and HTML
/// (for the reader, still unsanitised).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Body {
    pub text: String,
    pub html: Option<String>,
}

fn parse_body_from(m: mail_parser::MessageRef<'_>) -> Body {
    // Only a real text/html part counts as HTML (mail-parser converts plain text to HTML too).
    let html = m.html_body().find(|p| matches!(p.kind(), mail_parser::PartKind::Html)).and_then(|p| p.text()).map(|s| s.into_owned());
    let text = m.body_text(0).map(|s| s.into_owned()).or_else(|| html.as_deref().map(mail_parser::html_to_text)).unwrap_or_default();
    Body { text, html }
}

pub fn body(raw: &[u8]) -> Body {
    let Some(msg) = MessageParser::new().parse(raw) else {
        return Body::default();
    };
    parse_body_from(msg.root())
}

fn build_attachment_meta(message_id: &MessageId, part: &mail_parser::MessagePart<'_>, idx: usize, size: u64) -> Attachment {
    let ct = part
        .content_type()
        .map(|c| match c.subtype() {
            Some(sub) => format!("{}/{sub}", c.ctype()).to_ascii_lowercase(),
            None => c.ctype().to_ascii_lowercase(),
        })
        .unwrap_or_else(|| "application/octet-stream".into());
    let filename = part.attachment_name().map(str::to_owned).unwrap_or_else(|| {
        if ct == "text/calendar" {
            "invite.ics".into()
        } else {
            let ext = ct.split_once('/').map(|(_, s)| s).unwrap_or("bin");
            format!("attachment-{}.{ext}", idx + 1)
        }
    });
    let content_id = part.content_id().map(bare_id).filter(|s| !s.is_empty());
    let explicit_att = part.content_disposition().is_some_and(|d| d.ctype().eq_ignore_ascii_case("attachment"));
    let inline = !explicit_att && (part.is_inline() || content_id.is_some());
    Attachment {
        id: format!("mime-{idx}"),
        message: message_id.clone(),
        filename,
        content_type: ct,
        size,
        content_id,
        inline,
        part_id: Some(format!("mime-{idx}")),
    }
}

fn is_attachment_like(part: &mail_parser::MessagePart<'_>) -> bool {
    if part.is_multipart() {
        return false;
    }
    let is_cal = part.is_content_type("text", "calendar") || part.is_content_type("application", "ics");
    let is_media = matches!(part.kind(), mail_parser::PartKind::Binary | mail_parser::PartKind::InlineBinary);
    part.is_attachment() || is_media || is_cal
}

fn attachment_matches(candidate: &Attachment, target: &Attachment) -> bool {
    candidate.id == target.id
        || (target.content_id.is_some() && candidate.content_id == target.content_id)
        || (!target.filename.is_empty() && candidate.filename == target.filename)
}

fn parse_calendar_invite_from(root: mail_parser::MessageRef<'_>) -> Option<CalendarInvite> {
    // Check attachments first, then any text/calendar MIME part in the tree.
    for part in root.attachments() {
        let is_cal = part.is_content_type("text", "calendar")
            || part.is_content_type("application", "ics")
            || part.attachment_name().is_some_and(|n| n.to_ascii_lowercase().ends_with(".ics"));
        if is_cal {
            let decoded = part.decoded();
            if let Ok(s) = std::str::from_utf8(&decoded)
                && let Some(inv) = CalendarInvite::parse_ics(s)
            {
                return Some(inv);
            }
        }
    }
    for part in root.parts() {
        if part.is_content_type("text", "calendar") {
            let decoded = part.decoded();
            if let Ok(s) = std::str::from_utf8(&decoded)
                && let Some(inv) = CalendarInvite::parse_ics(s)
            {
                return Some(inv);
            }
        }
    }
    None
}

fn has_dsn_part_from(root: mail_parser::MessageRef<'_>) -> bool {
    let check_part = |part: &mail_parser::MessagePart<'_>| {
        part.is_content_type("message", "delivery-status")
            || (part.is_content_type("multipart", "report")
                && part.content_type().and_then(|c| c.attribute("report-type")).is_some_and(|v| v.eq_ignore_ascii_case("delivery-status")))
    };
    root.parts().any(|p| check_part(&p))
}

/// Parses an RFC 5322 message in a single pass for the reader.
///
/// File attachments are measured with `decoded_len()` without allocating or base64-decoding their
/// payload; only inline `cid:` images referenced by the HTML body and small calendar invites are
/// decoded.
pub fn parse_for_reader(message_id: &MessageId, raw: &[u8]) -> FullMessage {
    let Some(msg) = MessageParser::new().parse(raw) else {
        return FullMessage::default();
    };
    let root = msg.root();
    let headers = parse_headers_from(root);
    let body = parse_body_from(root);
    let invite = parse_calendar_invite_from(root);
    let has_dsn_part = has_dsn_part_from(root);

    let mut attachments = Vec::new();
    let mut inline_images = Vec::new();
    let mut idx = 0usize;
    for part in root.parts() {
        if !is_attachment_like(&part) {
            continue;
        }
        let att = build_attachment_meta(message_id, &part, idx, part.decoded_len() as u64);
        idx += 1;
        let need_cid = body.html.as_deref().is_some_and(|html| {
            att.content_type.starts_with("image/") && att.content_id.as_deref().is_some_and(|cid| html.contains(&format!("cid:{cid}")))
        });
        if need_cid {
            let bytes = part.decoded().into_owned();
            let mut inline_att = att.clone();
            inline_att.size = bytes.len() as u64;
            inline_images.push((inline_att, bytes));
        }
        attachments.push(att);
    }

    FullMessage { headers, body, attachments, inline_images, invite, has_dsn_part }
}

/// Extracts attachment metadata from a raw RFC 5322 message without decoding file payloads.
pub fn attachment_metas(message_id: &MessageId, raw: &[u8]) -> Vec<Attachment> {
    let Some(msg) = MessageParser::new().parse(raw) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut idx = 0usize;
    for part in msg.root().parts() {
        if !is_attachment_like(&part) {
            continue;
        }
        out.push(build_attachment_meta(message_id, &part, idx, part.decoded_len() as u64));
        idx += 1;
    }
    out
}

/// Decodes the raw bytes of a single requested attachment from an RFC 5322 message without
/// decoding unrelated attachments.
pub fn attachment_bytes(message_id: &MessageId, raw: &[u8], target: &Attachment) -> Option<Vec<u8>> {
    let msg = MessageParser::new().parse(raw)?;
    let mut idx = 0usize;
    for part in msg.root().parts() {
        if !is_attachment_like(&part) {
            continue;
        }
        let meta = build_attachment_meta(message_id, &part, idx, 0);
        idx += 1;
        if attachment_matches(&meta, target) {
            return Some(part.decoded().into_owned());
        }
    }
    None
}

/// Extracts every attachment and inline media part (metadata + decoded bytes) from a raw RFC 5322 message.
pub fn attachments(message_id: &MessageId, raw: &[u8]) -> Vec<(Attachment, Vec<u8>)> {
    let Some(msg) = MessageParser::new().parse(raw) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut idx = 0usize;
    for part in msg.root().parts() {
        if !is_attachment_like(&part) {
            continue;
        }
        let bytes = part.decoded().into_owned();
        let att = build_attachment_meta(message_id, &part, idx, bytes.len() as u64);
        idx += 1;
        out.push((att, bytes));
    }
    out
}

/// Finds and parses the first `text/calendar` part or `.ics` attachment in a raw RFC 5322 message.
pub fn calendar_invite(raw: &[u8]) -> Option<CalendarInvite> {
    let msg = MessageParser::new().parse(raw)?;
    parse_calendar_invite_from(msg.root())
}

/// Rewrites `cid:<id>` image references in HTML to `data:<mime>;base64,...` URIs so inline
/// attachments render inside WKWebView with `baseURL: nil` without any network loads.
pub fn resolve_cid_images(html: &str, parts: &[(Attachment, Vec<u8>)]) -> String {
    let mut out = html.to_owned();
    for (att, bytes) in parts {
        let Some(cid) = att.content_id.as_deref() else { continue };
        if !att.content_type.starts_with("image/") || bytes.is_empty() {
            continue;
        }
        let needle = format!("cid:{cid}");
        if out.contains(&needle) {
            let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
            let data_uri = format!("data:{};base64,{b64}", att.content_type);
            out = out.replace(&needle, &data_uri);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    const RAW: &[u8] = b"From: Mira Santos <mira@lakeside.example>\r\n\
To: Fernhill Support <support@fernhill.example>, ops@fernhill.example\r\n\
Cc: =?UTF-8?Q?Jos=C3=A9?= <jose@lakeside.example>\r\n\
Subject: =?UTF-8?Q?Can=E2=80=99t_export?= report to PDF\r\n\
Date: Fri, 04 Dec 2026 09:41:00 -0500\r\n\
Message-ID: <m2@lakeside.example>\r\n\
In-Reply-To: <m1@fernhill.example>\r\n\
References: <m0@lakeside.example> <m1@fernhill.example>\r\n\
Content-Type: text/plain; charset=utf-8\r\n\
\r\n\
Hi Alex,\r\n\r\nEvery time I click Export it spins.\r\n> earlier\r\n";

    #[test]
    fn parses_headers() {
        let p = parse(RAW);
        assert_eq!(p.message_id.as_deref(), Some("m2@lakeside.example"));
        assert_eq!(p.in_reply_to.as_deref(), Some("m1@fernhill.example"));
        assert_eq!(p.references, vec!["m0@lakeside.example", "m1@fernhill.example"]);
        assert_eq!(p.from, Some(Address::new(Some("Mira Santos"), "mira@lakeside.example")));
        assert_eq!(p.to.len(), 2);
        assert_eq!(p.cc[0].name.as_deref(), Some("José"));
        assert_eq!(p.subject, "Can’t export report to PDF");
        assert_eq!(p.date, Some(1_796_395_260));
        assert_eq!(p.snippet, "Hi Alex, Every time I click Export it spins.");
    }

    #[test]
    fn builds_imap_meta_with_body_snippet() {
        let split = RAW.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
        let (head, body) = RAW.split_at(split);
        let a = AccountId::new("a");
        let mb = MailboxId::for_remote(&a, "INBOX");
        let m = imap_meta(&a, &mb, 9, 42, head, Some(body), Flags::default(), 512, None);
        assert_eq!(m.id.as_str(), "a/INBOX/9/42");
        assert_eq!(m.snippet, "Hi Alex, Every time I click Export it spins.");
        assert!(m.unread());
    }

    #[test]
    fn html_only_body_gets_text() {
        let raw = b"Subject: x\r\nContent-Type: text/html\r\n\r\n<p>Hello <b>there</b></p>";
        let b = body(raw);
        assert!(b.html.is_some());
        assert!(b.text.contains("Hello"));
    }

    #[test]
    fn plain_text_is_not_html() {
        let b = body(b"Subject: x\r\nContent-Type: text/plain\r\n\r\nHello");
        assert!(b.html.is_none());
        assert_eq!(b.text.trim(), "Hello");
    }

    #[test]
    fn garbage_does_not_panic() {
        let _ = parse(b"\x00\xff\xfe not a message");
        let _ = body(b"");
    }

    #[test]
    fn extracts_attachments_auth_results_cid_and_calendar_invite() {
        let raw = b"From: Jordan Lee <jlee@brightwater.example>\r\n\
To: Alex Rivera <alex@northwind.example>\r\n\
Subject: Kickoff + MSA\r\n\
Authentication-Results: mx.northwind.example; spf=pass; dkim=pass; dmarc=pass\r\n\
MIME-Version: 1.0\r\n\
Content-Type: multipart/mixed; boundary=\"bnd\"\r\n\
\r\n\
--bnd\r\n\
Content-Type: text/html; charset=utf-8\r\n\
\r\n\
<p>See <img src=\"cid:logo@bw\"></p>\r\n\
--bnd\r\n\
Content-Type: image/png; name=\"logo.png\"\r\n\
Content-ID: <logo@bw>\r\n\
Content-Disposition: inline; filename=\"logo.png\"\r\n\
Content-Transfer-Encoding: base64\r\n\
\r\n\
iVBORw0KGgo=\r\n\
--bnd\r\n\
Content-Type: application/pdf; name=\"msa.pdf\"\r\n\
Content-Disposition: attachment; filename=\"msa.pdf\"\r\n\
Content-Transfer-Encoding: base64\r\n\
\r\n\
JVBERi0xLjc=\r\n\
--bnd\r\n\
Content-Type: text/calendar; method=REQUEST; name=\"invite.ics\"\r\n\
Content-Disposition: attachment; filename=\"invite.ics\"\r\n\
\r\n\
BEGIN:VCALENDAR\r\nVERSION:2.0\r\nMETHOD:REQUEST\r\nBEGIN:VEVENT\r\nUID:k1@bw\r\nSUMMARY:Kickoff\r\nDTSTART:20261207T150000Z\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n\
--bnd--\r\n";
        let auth = auth_results(raw).expect("auth");
        assert_eq!(auth.badge(), Some(("SPF · DKIM pass".into(), pm_core::AuthTone::Pass)));
        let id = MessageId::new("m1");
        let atts = attachments(&id, raw);
        assert_eq!(atts.len(), 3);
        assert!(atts.iter().any(|(a, b)| a.filename == "msa.pdf" && b == b"%PDF-1.7" && !a.inline));
        assert!(atts.iter().any(|(a, _)| a.filename == "logo.png" && a.inline && a.content_id.as_deref() == Some("logo@bw")));
        let b = body(raw);
        let resolved = resolve_cid_images(b.html.as_deref().unwrap(), &atts);
        assert!(resolved.contains("data:image/png;base64,iVBORw0KGgo="));
        let inv = calendar_invite(raw).expect("invite");
        assert_eq!(inv.summary, "Kickoff");

        // Single-pass parse_for_reader matches every separate extractor and decodes only CID images.
        let full = parse_for_reader(&id, raw);
        assert_eq!(full.headers.auth_results.as_deref(), parse(raw).auth_results.as_deref());
        assert_eq!(full.body, b);
        assert_eq!(full.attachments.len(), 3);
        let msa = full.attachments.iter().find(|a| a.filename == "msa.pdf").expect("msa");
        assert_eq!(msa.size, b"%PDF-1.7".len() as u64);
        assert_eq!(full.inline_images.len(), 1);
        assert_eq!(full.inline_images[0].0.filename, "logo.png");
        assert_eq!(full.invite.as_ref().map(|v| v.summary.as_str()), Some("Kickoff"));
        assert!(!full.has_dsn_part);

        // On-demand single-attachment decode extracts just the requested attachment.
        let pdf_bytes = attachment_bytes(&id, raw, msa).expect("msa bytes");
        assert_eq!(pdf_bytes, b"%PDF-1.7");
    }

    #[test]
    fn parse_for_reader_measures_5mb_attachment_without_decoding_and_decodes_on_demand() {
        let payload = vec![b'P'; 5 * 1024 * 1024];
        let b64 = base64::engine::general_purpose::STANDARD.encode(&payload);
        let raw = format!(
            "From: Jordan Lee <jordan@brightwater.example>\r\n\
To: Alex Rivera <alex@northwind.example>\r\n\
Subject: Q4 report\r\n\
MIME-Version: 1.0\r\n\
Content-Type: multipart/mixed; boundary=\"b5m\"\r\n\
\r\n\
--b5m\r\n\
Content-Type: text/plain; charset=utf-8\r\n\
\r\n\
Attached is the 5 MB report.\r\n\
--b5m\r\n\
Content-Type: application/pdf; name=\"q4-report.pdf\"\r\n\
Content-Disposition: attachment; filename=\"q4-report.pdf\"\r\n\
Content-Transfer-Encoding: base64\r\n\
\r\n\
{b64}\r\n\
--b5m--\r\n"
        );
        let id = MessageId::new("m-5mb");
        let full = parse_for_reader(&id, raw.as_bytes());
        assert_eq!(full.attachments.len(), 1);
        assert_eq!(full.attachments[0].filename, "q4-report.pdf");
        assert_eq!(full.attachments[0].size, payload.len() as u64);
        assert!(full.inline_images.is_empty());
        assert!(full.body.text.contains("5 MB report"));
        assert!(!full.has_dsn_part);

        let decoded = attachment_bytes(&id, raw.as_bytes(), &full.attachments[0]).expect("decoded");
        assert_eq!(decoded.len(), payload.len());
    }
}
