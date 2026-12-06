//! The search box's language: free words plus `from:` `to:` `subject:` `has:attachment`
//! `is:unread` `is:read` `is:starred` `in:<folder or role>`. Values may be quoted
//! (`subject:"q3 report"`); a leading `-` negates a word or operator.

/// A parsed query.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Query {
    /// Free words, matched (as prefixes) against subject, people, snippet and body.
    pub words: Vec<String>,
    /// Words that must not appear.
    pub not_words: Vec<String>,
    pub from: Vec<String>,
    pub to: Vec<String>,
    pub subject: Vec<String>,
    pub has_attachment: Option<bool>,
    pub unread: Option<bool>,
    pub starred: Option<bool>,
    /// `in:inbox`, `in:sent`, `in:archive` … or a folder name.
    pub folder: Option<String>,
}

impl Query {
    pub fn is_empty(&self) -> bool {
        self == &Query::default()
    }

    /// The operator chips the search bar shows, as typed.
    pub fn chips(&self) -> Vec<String> {
        let q = |v: &str| if v.contains(' ') { format!("\"{v}\"") } else { v.to_owned() };
        let mut out = Vec::new();
        out.extend(self.from.iter().map(|v| format!("from:{}", q(v))));
        out.extend(self.to.iter().map(|v| format!("to:{}", q(v))));
        out.extend(self.subject.iter().map(|v| format!("subject:{}", q(v))));
        if let Some(f) = &self.folder {
            out.push(format!("in:{}", q(f)));
        }
        match self.has_attachment {
            Some(true) => out.push("has:attachment".into()),
            Some(false) => out.push("-has:attachment".into()),
            None => {}
        }
        match self.unread {
            Some(true) => out.push("is:unread".into()),
            Some(false) => out.push("is:read".into()),
            None => {}
        }
        if let Some(s) = self.starred {
            out.push(if s { "is:starred".into() } else { "-is:starred".into() });
        }
        out
    }
}

/// Splits on spaces, keeping `"quoted strings"` (and `op:"quoted value"`) together.
fn tokens(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    for ch in input.chars() {
        match ch {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

pub fn parse(input: &str) -> Query {
    let mut q = Query::default();
    for tok in tokens(input) {
        let (neg, tok) = match tok.strip_prefix('-') {
            Some(rest) if !rest.is_empty() => (true, rest.to_owned()),
            _ => (false, tok),
        };
        let Some((op, val)) = tok.split_once(':').filter(|(op, v)| !v.is_empty() && !op.is_empty()) else {
            if neg {
                q.not_words.push(tok)
            } else {
                q.words.push(tok)
            }
            continue;
        };
        let val = val.to_owned();
        match op.to_ascii_lowercase().as_str() {
            "from" => q.from.push(val),
            "to" | "cc" => q.to.push(val),
            "subject" => q.subject.push(val),
            "in" => q.folder = Some(val.to_ascii_lowercase()),
            "has" if val.eq_ignore_ascii_case("attachment") || val.eq_ignore_ascii_case("attachments") => q.has_attachment = Some(!neg),
            "is" => match val.to_ascii_lowercase().as_str() {
                "unread" => q.unread = Some(!neg),
                "read" => q.unread = Some(neg),
                "starred" | "flagged" => q.starred = Some(!neg),
                _ => q.words.push(tok.clone()),
            },
            // Not an operator (a time like 9:41, a URL): plain text.
            _ => {
                if neg {
                    q.not_words.push(tok.clone())
                } else {
                    q.words.push(tok.clone())
                }
            }
        }
    }
    q
}

/// An FTS5 string literal: the value's words as one quoted phrase (so `mira@lakeside.example`
/// matches the address's words in order). Quotes inside are doubled.
pub(crate) fn phrase(v: &str) -> Option<String> {
    let words: Vec<String> = v.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(|w| w.replace('"', "\"\"")).collect();
    if words.is_empty() {
        return None;
    }
    Some(format!("\"{}\"", words.join(" ")))
}

/// The FTS5 MATCH expression for the field operators (`from:` `to:` `subject:`) against the
/// header index (`messages_fts`), or `None` when there are none.
pub(crate) fn field_match(q: &Query) -> Option<String> {
    let mut parts = Vec::new();
    for v in &q.from {
        if let Some(p) = phrase(v) {
            parts.push(format!("{{from_name from_email}} : {p}*"));
        }
    }
    for v in &q.to {
        if let Some(p) = phrase(v) {
            parts.push(format!("to_text : {p}*"));
        }
    }
    for v in &q.subject {
        if let Some(p) = phrase(v) {
            parts.push(format!("subject : {p}*"));
        }
    }
    (!parts.is_empty()).then(|| parts.join(" AND "))
}

/// One free word as a prefix phrase, matched against both indexes.
pub(crate) fn word_match(w: &str) -> Option<String> {
    phrase(w).map(|p| format!("{p}*"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_operators_quotes_and_negation() {
        let q = parse(r#"from:mira subject:"q3 report" has:attachment is:unread in:Inbox export -draft -is:starred 9:41"#);
        assert_eq!(q.from, ["mira"]);
        assert_eq!(q.subject, ["q3 report"]);
        assert_eq!(q.has_attachment, Some(true));
        assert_eq!(q.unread, Some(true));
        assert_eq!(q.folder.as_deref(), Some("inbox"));
        assert_eq!(q.words, ["export", "9:41"]);
        assert_eq!(q.not_words, ["draft"]);
        assert_eq!(q.starred, Some(false));
        assert_eq!(q.chips(), ["from:mira", "subject:\"q3 report\"", "in:inbox", "has:attachment", "is:unread", "-is:starred"]);
        assert!(parse("  ").is_empty());
        assert_eq!(parse("is:read").unread, Some(false));
        assert_eq!(parse("to:jordan@brightwater.example").to, ["jordan@brightwater.example"]);
    }

    #[test]
    fn builds_safe_fts_expressions() {
        assert_eq!(phrase("mira@lakeside.example").as_deref(), Some("\"mira lakeside example\""));
        assert_eq!(phrase("\"OR NEAR(").as_deref(), Some("\"OR NEAR\""));
        assert_eq!(phrase("--").as_deref(), None);
        let q = parse("from:mira to:jordan export");
        assert_eq!(field_match(&q).as_deref(), Some("{from_name from_email} : \"mira\"* AND to_text : \"jordan\"*"));
        assert_eq!(field_match(&parse("is:unread export")), None);
        assert_eq!(word_match("export").as_deref(), Some("\"export\"*"));
    }
}
