//! Pure helpers for writing mail: recipient lists as typed, reply and forward subjects, quoting,
//! and who a reply-all goes to.

use crate::{Address, MessageMeta};

/// Parses recipients as a person types them: `Name <a@b.example>, c@d.example; "Last, First"
/// <e@f.example>`. Commas and semicolons separate; quoted names may contain them. Empty input is
/// an empty list. Returns the first entry that isn't an address as the error.
pub fn parse_addresses(input: &str) -> Result<Vec<Address>, String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut angle = false;
    let mut parts = Vec::new();
    for ch in input.chars() {
        match ch {
            '"' => {
                quoted = !quoted;
                cur.push(ch);
            }
            '<' if !quoted => {
                angle = true;
                cur.push(ch);
            }
            '>' if !quoted => {
                angle = false;
                cur.push(ch);
            }
            ',' | ';' | '\n' if !quoted && !angle => parts.push(std::mem::take(&mut cur)),
            _ => cur.push(ch),
        }
    }
    parts.push(cur);
    for p in parts.iter().map(|p| p.trim()).filter(|p| !p.is_empty()) {
        out.push(parse_one(p).ok_or_else(|| p.to_owned())?);
    }
    Ok(out)
}

fn parse_one(p: &str) -> Option<Address> {
    let (name, email) = match (p.rfind('<'), p.rfind('>')) {
        (Some(l), Some(r)) if l < r => (Some(p[..l].trim().trim_matches('"').trim()), p[l + 1..r].trim()),
        _ => (None, p.trim_matches(['<', '>'])),
    };
    valid_email(email).then(|| Address::new(name, email.to_owned()))
}

/// A light check: one `@`, something on each side, a dot in the domain, no spaces.
pub fn valid_email(e: &str) -> bool {
    let Some((local, domain)) = e.split_once('@') else { return false };
    !local.is_empty()
        && !domain.is_empty()
        && !domain.contains('@')
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && !e.chars().any(|c| c.is_whitespace() || c == ',' || c == '<' || c == '>')
}

/// Formats addresses back into an editable list.
pub fn format_addresses(list: &[Address]) -> String {
    list.iter().map(format_address).collect::<Vec<_>>().join(", ")
}

pub fn format_address(a: &Address) -> String {
    match &a.name {
        Some(n) if n.contains([',', ';', '"', '<', '>']) => format!("\"{}\" <{}>", n.replace('"', ""), a.email),
        Some(n) => format!("{n} <{}>", a.email),
        None => a.email.clone(),
    }
}

fn strip_prefixes(s: &str) -> &str {
    let mut s = s.trim();
    loop {
        let lower = s.to_ascii_lowercase();
        let cut = ["re:", "fwd:", "fw:", "aw:", "sv:"].iter().find(|p| lower.starts_with(*p)).map(|p| p.len());
        match cut {
            Some(n) => s = s[n..].trim_start(),
            None => return s,
        }
    }
}

/// `Re: <subject>`, without stacking prefixes.
pub fn reply_subject(s: &str) -> String {
    let base = strip_prefixes(s);
    if base.is_empty() { "Re:".into() } else { format!("Re: {base}") }
}

/// `Fwd: <subject>`, without stacking prefixes.
pub fn forward_subject(s: &str) -> String {
    let base = strip_prefixes(s);
    if base.is_empty() { "Fwd:".into() } else { format!("Fwd: {base}") }
}

/// The text below a reply: an attribution line and the original quoted with `> `.
pub fn quote(attribution: &str, text: &str) -> String {
    let mut out = format!("{attribution}\n");
    for line in text.trim_end().lines() {
        if line.is_empty() || line.starts_with('>') {
            out.push('>');
            if !line.is_empty() {
                out.push_str(line);
            }
        } else {
            out.push_str("> ");
            out.push_str(line);
        }
        out.push('\n');
    }
    out
}

/// The forwarded-message block placed below a forward.
pub fn forward_block(m: &MessageMeta, date: &str, text: &str) -> String {
    let from = m.from.as_ref().map(format_address).unwrap_or_default();
    let mut out = String::from("---------- Forwarded message ----------\n");
    out.push_str(&format!("From: {from}\nDate: {date}\nSubject: {}\nTo: {}\n", m.subject, format_addresses(&m.to)));
    if !m.cc.is_empty() {
        out.push_str(&format!("Cc: {}\n", format_addresses(&m.cc)));
    }
    out.push('\n');
    out.push_str(text.trim_end());
    out.push('\n');
    out
}

/// References for a reply: the original's References plus its own Message-ID.
pub fn reply_references(m: &MessageMeta) -> Vec<String> {
    let mut refs = m.references.clone();
    if let Some(id) = &m.message_id
        && !refs.contains(id)
    {
        refs.push(id.clone());
    }
    refs
}

/// Who a reply-all goes to: the sender plus every To, and every Cc, minus the person's own
/// addresses (`own`) and duplicates. A message the person sent themselves replies to its To.
pub fn reply_all_recipients(m: &MessageMeta, own: &[&str]) -> (Vec<Address>, Vec<Address>) {
    let mine = |a: &Address| own.iter().any(|o| o.eq_ignore_ascii_case(&a.email));
    let mut seen: Vec<String> = Vec::new();
    let mut take = |a: &Address| {
        let k = a.email.to_ascii_lowercase();
        if mine(a) || seen.contains(&k) {
            return None;
        }
        seen.push(k);
        Some(a.clone())
    };
    let from_me = m.from.as_ref().is_some_and(mine);
    let mut to: Vec<Address> = Vec::new();
    if let Some(f) = m.from.as_ref().filter(|_| !from_me) {
        to.extend(take(f));
    }
    for a in &m.to {
        to.extend(take(a));
    }
    let cc = m.cc.iter().filter_map(&mut take).collect();
    (to, cc)
}

/// Who a plain reply goes to: the sender, or for a message the person sent, its To.
pub fn reply_recipients(m: &MessageMeta, own: &[&str]) -> Vec<Address> {
    let mine = |a: &Address| own.iter().any(|o| o.eq_ignore_ascii_case(&a.email));
    match &m.from {
        Some(f) if !mine(f) => vec![f.clone()],
        _ => m.to.iter().filter(|a| !mine(a)).cloned().collect(),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::{AccountId, Flags, MailboxId, MessageId, ThreadId};

    fn msg() -> MessageMeta {
        MessageMeta {
            id: MessageId::new("m"),
            account: AccountId::new("a"),
            mailbox: MailboxId::new("a/INBOX"),
            uid: 1,
            remote_id: None,
            message_id: Some("m2@lakeside.example".into()),
            in_reply_to: None,
            references: vec!["m1@fernhill.example".into()],
            thread: ThreadId::new("t"),
            from: Some(Address::new(Some("Mira Santos"), "mira@lakeside.example")),
            to: vec![Address::new(Some("Fernhill Support"), "support@fernhill.example"), Address::new(None, "ops@fernhill.example")],
            cc: vec![Address::new(None, "Mira@Lakeside.example"), Address::new(Some("José"), "jose@lakeside.example")],
            subject: "Re: RE: Can't export".into(),
            snippet: String::new(),
            date: 0,
            flags: Flags::default(),
            size: 0,
            has_attachments: false,
        }
    }

    #[test]
    fn parses_typed_recipients() {
        let l =
            parse_addresses("Mira Santos <mira@lakeside.example>, jordan@brightwater.example; \"Okoro, Nina\" <nina@lakeside.example>,")
                .expect("parse");
        assert_eq!(l.len(), 3);
        assert_eq!(l[0], Address::new(Some("Mira Santos"), "mira@lakeside.example"));
        assert_eq!(l[1].name, None);
        assert_eq!(l[2].name.as_deref(), Some("Okoro, Nina"));
        assert_eq!(parse_addresses("  ").expect("empty"), vec![]);
        assert_eq!(parse_addresses("mira@lakeside.example, nope").unwrap_err(), "nope");
        assert!(parse_addresses("a@b").is_err());
        // Round trip through the editable form.
        assert_eq!(parse_addresses(&format_addresses(&l)).expect("again"), l);
    }

    #[test]
    fn subjects_do_not_stack() {
        assert_eq!(reply_subject("Re: RE: Can't export"), "Re: Can't export");
        assert_eq!(reply_subject("Invoice #1042"), "Re: Invoice #1042");
        assert_eq!(forward_subject("Fw: Re: Invoice"), "Fwd: Invoice");
        assert_eq!(reply_subject(""), "Re:");
    }

    #[test]
    fn quotes_lines() {
        let q = quote("On Fri, Mira Santos wrote:", "Hi Alex,\n\n> earlier\nThanks");
        assert_eq!(q, "On Fri, Mira Santos wrote:\n> Hi Alex,\n>\n>> earlier\n> Thanks\n");
    }

    #[test]
    fn reply_all_drops_own_addresses_and_duplicates() {
        let (to, cc) = reply_all_recipients(&msg(), &["support@fernhill.example"]);
        let emails: Vec<_> = to.iter().map(|a| a.email.as_str()).collect();
        assert_eq!(emails, ["mira@lakeside.example", "ops@fernhill.example"]);
        assert_eq!(cc.len(), 1);
        assert_eq!(cc[0].email, "jose@lakeside.example");
    }

    #[test]
    fn replying_to_your_own_message_goes_to_its_recipients() {
        let mut m = msg();
        m.from = Some(Address::new(None, "support@fernhill.example"));
        let to = reply_recipients(&m, &["support@fernhill.example"]);
        assert_eq!(to.len(), 1);
        assert_eq!(to[0].email, "ops@fernhill.example");
        assert_eq!(reply_recipients(&msg(), &["support@fernhill.example"])[0].email, "mira@lakeside.example");
        assert_eq!(reply_references(&msg()), ["m1@fernhill.example", "m2@lakeside.example"]);
    }

    #[test]
    fn forward_block_has_headers() {
        let b = forward_block(&msg(), "Fri, 4 Dec 2026 09:41", "Body");
        assert!(b.starts_with("---------- Forwarded message"));
        assert!(b.contains("From: Mira Santos <mira@lakeside.example>"));
        assert!(b.contains("Cc: Mira@Lakeside.example, José <jose@lakeside.example>"));
        assert!(b.ends_with("Body\n"));
    }
}
