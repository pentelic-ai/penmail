//! Pure helpers for writing mail: recipient lists as typed, reply and forward subjects, quoting,
//! and who a reply-all goes to.

use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};

use crate::{Address, MessageMeta, Template};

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

// ───────────────────────────── domains, sizes, MIME ─────────────────────────────

/// Lowercased domain portion of an email address, if valid.
pub fn email_domain(email: &str) -> Option<&str> {
    let (_, domain) = email.trim().rsplit_once('@')?;
    let d = domain.trim();
    (!d.is_empty()).then_some(d)
}

/// Whether `recipient` belongs to a different domain than `sender` (for the `EXT` chip badge).
pub fn is_external(sender_email: &str, recipient_email: &str) -> bool {
    match (email_domain(sender_email), email_domain(recipient_email)) {
        (Some(a), Some(b)) => !a.eq_ignore_ascii_case(b),
        _ => false,
    }
}

/// Human-readable file size: "820 B", "412 KB", "2.4 MB".
pub fn format_bytes(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = 1024 * 1024;
    if bytes >= MB {
        let tenths = (bytes * 10 + MB / 2) / MB;
        if tenths.is_multiple_of(10) { format!("{} MB", tenths / 10) } else { format!("{}.{} MB", tenths / 10, tenths % 10) }
    } else if bytes >= KB {
        format!("{} KB", (bytes + KB / 2) / KB)
    } else {
        format!("{bytes} B")
    }
}

/// Infers a MIME content-type from a filename's extension.
pub fn mime_for_filename(name: &str) -> &'static str {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    match ext.as_deref() {
        Some("pdf") => "application/pdf",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("svg") => "image/svg+xml",
        Some("txt") => "text/plain; charset=utf-8",
        Some("md" | "markdown") => "text/markdown; charset=utf-8",
        Some("html" | "htm") => "text/html; charset=utf-8",
        Some("csv") => "text/csv; charset=utf-8",
        Some("json") => "application/json",
        Some("xml") => "application/xml",
        Some("zip") => "application/zip",
        Some("gz" | "tgz") => "application/gzip",
        Some("doc") => "application/msword",
        Some("docx") => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        Some("xls") => "application/vnd.ms-excel",
        Some("xlsx") => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        Some("ppt" | "pptx") => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        Some("ics") => "text/calendar; charset=utf-8",
        Some("mp4") => "video/mp4",
        Some("mp3") => "audio/mpeg",
        _ => "application/octet-stream",
    }
}

/// Counts words, characters and estimated read time in minutes (at 200 wpm) for focus mode.
pub fn word_stats(text: &str) -> (usize, usize, usize) {
    let body = text.split("\n-- \n").next().unwrap_or(text).trim();
    let words = body.split_whitespace().count();
    let chars = body.chars().count();
    let mins = if words == 0 { 0 } else { words.div_ceil(200).max(1) };
    (words, chars, mins)
}

// ───────────────────────────── markdown & formatting ─────────────────────────────

/// Format bar actions applied to the compose body text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormatAction {
    Bold,
    Italic,
    Link,
    List,
    Code,
    Quote,
}

/// Applies a Markdown formatting action to `text` over the byte selection `[a, b]`.
/// Returns `(new_text, new_anchor, new_focus)`.
pub fn apply_format(text: &str, anchor: usize, focus: usize, action: FormatAction) -> (String, usize, usize) {
    let len = text.len();
    let (mut start, mut end) = (anchor.min(focus).min(len), anchor.max(focus).min(len));
    while start > 0 && !text.is_char_boundary(start) {
        start -= 1;
    }
    while end < len && !text.is_char_boundary(end) {
        end += 1;
    }
    let selected = &text[start..end];
    let (before, after) = (&text[..start], &text[end..]);
    match action {
        FormatAction::Bold => wrap_inline(before, selected, after, "**", "**", "bold"),
        FormatAction::Italic => wrap_inline(before, selected, after, "*", "*", "italic"),
        FormatAction::Code => {
            if selected.contains('\n') {
                let inner = format!("```\n{selected}\n```");
                let out = format!("{before}{inner}{after}");
                let pos = start + 4;
                (out, pos, pos + selected.len())
            } else {
                wrap_inline(before, selected, after, "`", "`", "code")
            }
        }
        FormatAction::Link => {
            let label = if selected.is_empty() { "link" } else { selected };
            let insert = format!("[{label}](https://)");
            let out = format!("{before}{insert}{after}");
            let url_start = start + label.len() + 3;
            let url_end = url_start + "https://".len();
            (out, url_start, url_end)
        }
        FormatAction::List => prefix_lines(text, start, end, "- "),
        FormatAction::Quote => prefix_lines(text, start, end, "> "),
    }
}

fn wrap_inline(before: &str, selected: &str, after: &str, open: &str, close: &str, fallback: &str) -> (String, usize, usize) {
    let body = if selected.is_empty() { fallback } else { selected };
    let out = format!("{before}{open}{body}{close}{after}");
    let s = before.len() + open.len();
    (out, s, s + body.len())
}

fn prefix_lines(text: &str, start: usize, end: usize, prefix: &str) -> (String, usize, usize) {
    let line_start = text[..start].rfind('\n').map(|i| i + 1).unwrap_or(0);
    let line_end = text[end..].find('\n').map(|i| end + i).unwrap_or(text.len());
    let chunk = &text[line_start..line_end];
    let replaced: String = chunk.split('\n').map(|l| format!("{prefix}{l}")).collect::<Vec<_>>().join("\n");
    let out = format!("{}{}{}", &text[..line_start], replaced, &text[line_end..]);
    let caret = line_start + replaced.len();
    (out, caret, caret)
}

fn md_options() -> Options {
    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_STRIKETHROUGH);
    opts.insert(Options::ENABLE_TABLES);
    opts.insert(Options::ENABLE_TASKLISTS);
    opts
}

/// Compiles Markdown source to clean email-safe HTML using `pulldown-cmark`.
pub fn markdown_to_html(md: &str) -> String {
    let parser = Parser::new_ext(md, md_options());
    let mut body = String::new();
    pulldown_cmark::html::push_html(&mut body, parser);
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><style>\
body{{font-family:-apple-system,BlinkMacSystemFont,'Inter',sans-serif;font-size:15px;line-height:1.6;color:#141414}}\
h1,h2,h3{{font-family:ui-monospace,SFMono-Regular,Menlo,monospace;font-weight:500;letter-spacing:-0.02em;margin:18px 0 10px}}\
code{{font-family:ui-monospace,SFMono-Regular,Menlo,monospace;font-size:13px;background:#f3f3f3;border:1px solid #e0e0e0;padding:1px 5px}}\
pre{{background:#f5f5f5;border:1px solid #e0e0e0;padding:12px 14px;overflow-x:auto}}\
pre code{{background:transparent;border:0;padding:0}}\
blockquote{{border-left:2px solid #999;margin:12px 0;padding:2px 0 2px 12px;color:#555}}\
ul,ol{{padding-left:20px;margin:10px 0}}\
a{{color:#3B5CF6}}\
</style></head><body>{body}</body></html>"
    )
}

/// Inline styled span inside a parsed Markdown block (for live preview rendering in Rune).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MdSpan {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    pub link: bool,
}

/// Block-level element produced from Markdown for the live preview pane.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MdBlock {
    Heading { level: u8, text: String },
    Paragraph(Vec<MdSpan>),
    CodeBlock { lang: String, code: String },
    ListItem { ordered: Option<u64>, spans: Vec<MdSpan> },
    Blockquote(Vec<MdSpan>),
    Rule,
}

/// Parses Markdown into structured blocks using `pulldown-cmark` for the live preview pane.
pub fn markdown_blocks(md: &str) -> Vec<MdBlock> {
    let mut blocks = Vec::new();
    let mut spans: Vec<MdSpan> = Vec::new();
    let mut heading: Option<u8> = None;
    let mut in_code_block: Option<String> = None;
    let mut code_buf = String::new();
    let mut in_quote = false;
    let mut list_order: Option<u64> = None;
    let mut in_item = false;
    let mut bold = false;
    let mut italic = false;
    let mut link = false;

    let flush_spans = |spans: &mut Vec<MdSpan>, blocks: &mut Vec<MdBlock>, in_quote: bool, in_item: bool, list_order: &mut Option<u64>| {
        if spans.is_empty() {
            return;
        }
        let taken = std::mem::take(spans);
        if in_item {
            let ord = *list_order;
            if let Some(n) = list_order.as_mut() {
                *n += 1;
            }
            blocks.push(MdBlock::ListItem { ordered: ord, spans: taken });
        } else if in_quote {
            blocks.push(MdBlock::Blockquote(taken));
        } else {
            blocks.push(MdBlock::Paragraph(taken));
        }
    };

    for ev in Parser::new_ext(md, md_options()) {
        match ev {
            Event::Start(Tag::Heading { level, .. }) => {
                flush_spans(&mut spans, &mut blocks, in_quote, in_item, &mut list_order);
                heading = Some(match level {
                    HeadingLevel::H1 => 1,
                    HeadingLevel::H2 => 2,
                    HeadingLevel::H3 => 3,
                    HeadingLevel::H4 => 4,
                    HeadingLevel::H5 => 5,
                    HeadingLevel::H6 => 6,
                });
            }
            Event::End(TagEnd::Heading(_)) => {
                if let Some(lvl) = heading.take() {
                    let t: String = spans.drain(..).map(|s| s.text).collect();
                    blocks.push(MdBlock::Heading { level: lvl, text: t });
                }
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                flush_spans(&mut spans, &mut blocks, in_quote, in_item, &mut list_order);
                let lang = match kind {
                    CodeBlockKind::Fenced(l) => l.trim().to_owned(),
                    CodeBlockKind::Indented => String::new(),
                };
                in_code_block = Some(lang);
                code_buf.clear();
            }
            Event::End(TagEnd::CodeBlock) => {
                if let Some(lang) = in_code_block.take() {
                    blocks.push(MdBlock::CodeBlock { lang, code: code_buf.trim_end_matches('\n').to_owned() });
                    code_buf.clear();
                }
            }
            Event::Start(Tag::BlockQuote(_)) => {
                flush_spans(&mut spans, &mut blocks, in_quote, in_item, &mut list_order);
                in_quote = true;
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                flush_spans(&mut spans, &mut blocks, in_quote, in_item, &mut list_order);
                in_quote = false;
            }
            Event::Start(Tag::List(start)) => {
                flush_spans(&mut spans, &mut blocks, in_quote, in_item, &mut list_order);
                list_order = start;
            }
            Event::End(TagEnd::List(_)) => {
                flush_spans(&mut spans, &mut blocks, in_quote, in_item, &mut list_order);
                list_order = None;
            }
            Event::Start(Tag::Item) => {
                flush_spans(&mut spans, &mut blocks, in_quote, in_item, &mut list_order);
                in_item = true;
            }
            Event::End(TagEnd::Item) => {
                flush_spans(&mut spans, &mut blocks, in_quote, in_item, &mut list_order);
                in_item = false;
            }
            Event::End(TagEnd::Paragraph) => {
                flush_spans(&mut spans, &mut blocks, in_quote, in_item, &mut list_order);
            }
            Event::Start(Tag::Strong) => bold = true,
            Event::End(TagEnd::Strong) => bold = false,
            Event::Start(Tag::Emphasis) => italic = true,
            Event::End(TagEnd::Emphasis) => italic = false,
            Event::Start(Tag::Link { .. }) => link = true,
            Event::End(TagEnd::Link) => link = false,
            Event::Text(t) => {
                if in_code_block.is_some() {
                    code_buf.push_str(&t);
                } else {
                    spans.push(MdSpan { text: t.into_string(), bold, italic, code: false, link });
                }
            }
            Event::Code(c) => {
                spans.push(MdSpan { text: c.into_string(), bold: false, italic: false, code: true, link: false });
            }
            Event::SoftBreak => {
                if in_code_block.is_some() {
                    code_buf.push('\n');
                } else {
                    spans.push(MdSpan { text: " ".into(), bold, italic, code: false, link });
                }
            }
            Event::HardBreak => {
                if in_code_block.is_some() {
                    code_buf.push('\n');
                } else {
                    spans.push(MdSpan { text: "\n".into(), bold, italic, code: false, link });
                }
            }
            Event::Rule => {
                flush_spans(&mut spans, &mut blocks, in_quote, in_item, &mut list_order);
                blocks.push(MdBlock::Rule);
            }
            _ => {}
        }
    }
    flush_spans(&mut spans, &mut blocks, in_quote, in_item, &mut list_order);
    blocks
}

// ───────────────────────────── templates & variables ─────────────────────────────

/// Extracts unique `{{variable}}` names from a template body, in order of appearance.
pub fn template_vars(body: &str) -> Vec<String> {
    let mut vars = Vec::new();
    let mut rest = body;
    while let Some(open) = rest.find("{{") {
        let after = &rest[open + 2..];
        let Some(close) = after.find("}}") else { break };
        let name = after[..close].trim();
        if !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && !vars.iter().any(|v: &String| v == name) {
            vars.push(name.to_owned());
        }
        rest = &after[close + 2..];
    }
    vars
}

/// Fills known template variables from the primary recipient and sender.
/// Returns `(filled_body, filled_var_names)`. Unfilled variables stay as `{{var}}` for Tab jumps.
pub fn fill_template(body: &str, recipient: Option<&Address>, sender: Option<&Address>) -> (String, Vec<String>) {
    let mut out = body.to_owned();
    let mut filled = Vec::new();
    let mut apply = |var: &str, value: Option<String>| {
        let Some(v) = value.filter(|s| !s.trim().is_empty()) else { return };
        let pat = format!("{{{{{var}}}}}");
        if out.contains(&pat) {
            out = out.replace(&pat, &v);
            filled.push(var.to_owned());
        }
    };
    if let Some(rec) = recipient {
        let first = rec
            .name
            .as_deref()
            .and_then(|n| n.split_whitespace().next())
            .map(str::to_owned)
            .or_else(|| rec.email.split('@').next().map(title_case_token));
        let last = rec.name.as_deref().and_then(|n| n.split_whitespace().nth(1)).map(str::to_owned);
        let company = email_domain(&rec.email).and_then(|d| d.split('.').next()).map(title_case_token);
        apply("first_name", first);
        apply("last_name", last);
        apply("full_name", rec.name.clone());
        apply("email", Some(rec.email.clone()));
        apply("company", company);
    }
    if let Some(snd) = sender {
        apply("sender_name", snd.name.clone());
        apply("sender_email", Some(snd.email.clone()));
    }
    (out, filled)
}

fn title_case_token(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

/// Finds the byte range `(start, end)` of the next `{{variable}}` placeholder at or after
/// `from_byte`, wrapping around to the start if needed.
pub fn next_template_var(text: &str, from_byte: usize) -> Option<(usize, usize)> {
    let start = from_byte.min(text.len());
    let find_from = |offset: usize| -> Option<(usize, usize)> {
        let mut cursor = offset;
        while cursor < text.len() {
            let rel = text[cursor..].find("{{")?;
            let open = cursor + rel;
            let after = open + 2;
            let close_rel = text[after..].find("}}")?;
            let close = after + close_rel;
            let inner = text[after..close].trim();
            if !inner.is_empty() && inner.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                return Some((open, close + 2));
            }
            cursor = after;
        }
        None
    };
    find_from(start).or_else(|| find_from(0))
}

/// Starter templates for Plus users and headless scenes (matching canvas `compose-05`).
pub fn default_templates() -> Vec<Template> {
    vec![
        Template {
            id: "tpl-export".into(),
            title: "Support · export issue".into(),
            shortcut: ";export".into(),
            body: "Hi {{first_name}},\n\nI checked the export worker for {{matter_name}} and cleared the stalled PDF bundle. Your fresh link will arrive in {{eta_minutes}} minutes.\n\nReply here if it stalls again for a direct link.".into(),
            updated_at: 1,
        },
        Template {
            id: "tpl-invoice".into(),
            title: "Invoice reminder".into(),
            shortcut: ";invoice".into(),
            body: "Hi {{first_name}},\n\nFriendly reminder that invoice {{invoice_number}} for {{amount}} is due {{due_date}}. Let me know if accounting needs an updated PDF.".into(),
            updated_at: 2,
        },
        Template {
            id: "tpl-portal".into(),
            title: "Portal onboarding".into(),
            shortcut: ";portal".into(),
            body: "Hi {{first_name}},\n\nYour {{company}} portal account is live. Sign in with your email and finish MFA setup before {{start_day}}.".into(),
            updated_at: 3,
        },
        Template {
            id: "tpl-nudge".into(),
            title: "Follow-up · gentle nudge".into(),
            shortcut: ";nudge".into(),
            body: "Hi {{first_name}},\n\nBumping this up in case it got buried. Happy to jump on a quick call {{proposed_day}} if helpful.".into(),
            updated_at: 4,
        },
    ]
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

    #[test]
    fn markdown_compiles_to_html_and_preview_blocks() {
        let md = "## Webhook update\n\nShipped `v0.4.2`.\n\n```json\n{\"dkim\": \"pass\"}\n```\n\n- Tested\n\n> Live now";
        let html = markdown_to_html(md);
        assert!(html.contains("<h2>Webhook update</h2>"));
        assert!(html.contains("<code>v0.4.2</code>"));
        assert!(html.contains("<pre><code class=\"language-json\">"));
        assert!(html.contains("<blockquote>"));
        let blocks = markdown_blocks(md);
        assert!(matches!(blocks[0], MdBlock::Heading { level: 2, ref text } if text == "Webhook update"));
        assert!(blocks.iter().any(|b| matches!(b, MdBlock::CodeBlock { lang, .. } if lang == "json")));
        assert!(blocks.iter().any(|b| matches!(b, MdBlock::ListItem { ordered: None, .. })));
        assert!(blocks.iter().any(|b| matches!(b, MdBlock::Blockquote(_))));
    }

    #[test]
    fn format_bar_wraps_selection_and_prefixes_lines() {
        let (out, a, b) = apply_format("hello world", 6, 11, FormatAction::Bold);
        assert_eq!(out, "hello **world**");
        assert_eq!(&out[a..b], "world");
        let (out, _, _) = apply_format("first\nsecond", 0, 12, FormatAction::List);
        assert_eq!(out, "- first\n- second");
        let (out, _, _) = apply_format("note", 0, 4, FormatAction::Quote);
        assert_eq!(out, "> note");
    }

    #[test]
    fn templates_extract_autofill_and_jump_variables() {
        let tpl = &default_templates()[0];
        assert_eq!(template_vars(&tpl.body), ["first_name", "matter_name", "eta_minutes"]);
        let rec = Address::new(Some("Mira Santos"), "mira@lakeside.example");
        let (filled, names) = fill_template(&tpl.body, Some(&rec), None);
        assert_eq!(names, ["first_name"]);
        assert!(filled.starts_with("Hi Mira,"));
        let (s1, e1) = next_template_var(&filled, 0).expect("matter_name");
        assert_eq!(&filled[s1..e1], "{{matter_name}}");
        let (s2, e2) = next_template_var(&filled, e1).expect("eta_minutes");
        assert_eq!(&filled[s2..e2], "{{eta_minutes}}");
        let (s3, e3) = next_template_var(&filled, e2).expect("wraps");
        assert_eq!((s3, e3), (s1, e1));
    }

    #[test]
    fn domains_sizes_mime_and_word_stats() {
        assert!(is_external("alex@northwind.example", "jordan@brightwater.example"));
        assert!(!is_external("alex@northwind.example", "ops@NORTHWIND.example"));
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(412 * 1024), "412 KB");
        assert_eq!(format_bytes(2 * 1024 * 1024 + 400 * 1024), "2.4 MB");
        assert_eq!(mime_for_filename("guide.PDF"), "application/pdf");
        assert_eq!(mime_for_filename("unknown.bin"), "application/octet-stream");
        let (w, c, m) = word_stats("Hi Sam,\n\nThanks for checking.\n\n-- \nAlex Rivera");
        assert_eq!((w, c, m), (5, 29, 1));
    }
}
