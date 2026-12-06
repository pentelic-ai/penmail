//! Turning RFC 5322 headers and bodies into Penmail's types with `mail-parser`.

use mail_parser::{AddressList, MessageParser};
use pm_core::{AccountId, Address, Flags, MailboxId, MessageId, MessageMeta, ThreadId, snippet_of};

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
}

/// Parses a header block, or a whole message.
pub fn parse(raw: &[u8]) -> Parsed {
    let Some(msg) = MessageParser::new().parse(raw) else {
        return Parsed::default();
    };
    let m = msg.root();
    let h = m.headers();
    let snippet = m.body_preview(SNIPPET * 2).map(|t| snippet_of(&t, SNIPPET)).unwrap_or_default();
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
    }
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

pub fn body(raw: &[u8]) -> Body {
    let Some(msg) = MessageParser::new().parse(raw) else {
        return Body::default();
    };
    let m = msg.root();
    // Only a real text/html part counts as HTML (mail-parser converts plain text to HTML too).
    let html = m.html_body().find(|p| matches!(p.kind(), mail_parser::PartKind::Html)).and_then(|p| p.text()).map(|s| s.into_owned());
    let text = m.body_text(0).map(|s| s.into_owned()).or_else(|| html.as_deref().map(mail_parser::html_to_text)).unwrap_or_default();
    Body { text, html }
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
}
