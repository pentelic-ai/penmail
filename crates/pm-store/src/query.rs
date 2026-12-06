//! The search box's language: free words plus `from:` `to:` `subject:` `account:` `filename:`
//! `label:` `after:` `before:` `has:attachment|pdf|calendar` `is:unread|read|starred|needs-reply`
//! `in:<folder or role>`. Values may be quoted (`subject:"q3 report"`); a leading `-` negates a
//! word or operator; uppercase `OR` joins alternative branches.

/// A structured operator chip for display and one-click removal in the search bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChipItem {
    /// Operator prefix including colon (e.g. `"from:"`, `"-in:"`).
    pub prefix: String,
    /// Unquoted value (e.g. `"stripe"`, `"billing"`).
    pub value: String,
    /// Raw token representation (e.g. `"from:stripe"`, `"subject:\"q3 report\""`).
    pub raw: String,
}

/// A spelling correction from the local FTS vocabulary index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suggestion {
    /// The typed term that had no matches (e.g. `"stirpe"`).
    pub from_term: String,
    /// The closest term found in the local vocabulary (e.g. `"stripe"`).
    pub to_term: String,
    /// The full query with `from_term` replaced by `to_term`.
    pub query: String,
    /// Number of matching messages for the suggested query (or vocabulary doc count).
    pub hits: usize,
}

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
    /// `account:<address|name|provider>` filters.
    pub account: Vec<String>,
    /// Negated `-account:<val>` filters.
    pub not_account: Vec<String>,
    /// `filename:<name|ext>` attachment filename filters.
    pub filename: Vec<String>,
    /// `label:<name>` folder/label filters.
    pub label: Vec<String>,
    /// Negated `-label:<name>` filters.
    pub not_label: Vec<String>,
    pub has_attachment: Option<bool>,
    /// `has:pdf` filter.
    pub has_pdf: Option<bool>,
    /// `has:calendar` filter.
    pub has_calendar: Option<bool>,
    pub unread: Option<bool>,
    pub starred: Option<bool>,
    /// `is:needs-reply` filter.
    pub needs_reply: Option<bool>,
    /// `in:inbox`, `in:sent`, `in:archive`, `in:snoozed` ... or a folder name.
    pub folder: Option<String>,
    /// Negated `-in:<folder>` exclusions (e.g. `-in:archive`).
    pub not_folder: Vec<String>,
    /// `after:<YYYY | YYYY-MM | YYYY-MM-DD | Nd | Nw | Nm | today | yesterday>`.
    pub after: Option<String>,
    /// `before:<YYYY | YYYY-MM | YYYY-MM-DD | Nd | Nw | Nm | today | yesterday>`.
    pub before: Option<String>,
    /// Non-empty when top-level `OR` separated two or more sub-queries.
    pub or_branches: Vec<Query>,
}

impl Query {
    pub fn is_empty(&self) -> bool {
        self == &Query::default()
    }

    /// Structured operator chips for the search bar (with prefix, value and raw token).
    pub fn chip_items(&self) -> Vec<ChipItem> {
        if !self.or_branches.is_empty() {
            let mut out = Vec::new();
            for b in &self.or_branches {
                out.extend(b.chip_items());
            }
            return out;
        }
        let q = |v: &str| if v.contains(' ') { format!("\"{v}\"") } else { v.to_owned() };
        let mut out = Vec::new();
        let mut push = |prefix: &str, value: &str| {
            let raw = format!("{prefix}{}", q(value));
            out.push(ChipItem { prefix: prefix.to_owned(), value: value.to_owned(), raw });
        };
        for v in &self.from {
            push("from:", v);
        }
        for v in &self.to {
            push("to:", v);
        }
        for v in &self.subject {
            push("subject:", v);
        }
        for v in &self.account {
            push("account:", v);
        }
        for v in &self.not_account {
            push("-account:", v);
        }
        if let Some(f) = &self.folder {
            push("in:", f);
        }
        for f in &self.not_folder {
            push("-in:", f);
        }
        for v in &self.label {
            push("label:", v);
        }
        for v in &self.not_label {
            push("-label:", v);
        }
        for v in &self.filename {
            push("filename:", v);
        }
        match self.has_attachment {
            Some(true) => push("has:", "attachment"),
            Some(false) => push("-has:", "attachment"),
            None => {}
        }
        match self.has_pdf {
            Some(true) => push("has:", "pdf"),
            Some(false) => push("-has:", "pdf"),
            None => {}
        }
        match self.has_calendar {
            Some(true) => push("has:", "calendar"),
            Some(false) => push("-has:", "calendar"),
            None => {}
        }
        match self.unread {
            Some(true) => push("is:", "unread"),
            Some(false) => push("is:", "read"),
            None => {}
        }
        if let Some(s) = self.starred {
            if s {
                push("is:", "starred");
            } else {
                push("-is:", "starred");
            }
        }
        if let Some(nr) = self.needs_reply {
            if nr {
                push("is:", "needs-reply");
            } else {
                push("-is:", "needs-reply");
            }
        }
        if let Some(a) = &self.after {
            push("after:", a);
        }
        if let Some(b) = &self.before {
            push("before:", b);
        }
        out
    }

    /// The operator chips the search bar shows, as typed.
    pub fn chips(&self) -> Vec<String> {
        self.chip_items().into_iter().map(|c| c.raw).collect()
    }

    /// All positive search terms to highlight in search results and previews.
    pub fn highlight_terms(&self) -> Vec<String> {
        let mut terms = Vec::new();
        let mut collect = |q: &Query| {
            for v in q.words.iter().chain(&q.from).chain(&q.to).chain(&q.subject).chain(&q.filename).chain(&q.label).chain(&q.folder) {
                let t = v.trim();
                if t.len() >= 2 && !terms.iter().any(|existing: &String| existing.eq_ignore_ascii_case(t)) {
                    terms.push(t.to_owned());
                }
            }
        };
        if self.or_branches.is_empty() {
            collect(self);
        } else {
            for b in &self.or_branches {
                collect(b);
            }
        }
        terms
    }
}

/// Splits on spaces, keeping `"quoted strings"` (and `op:"quoted value"`) together.
/// Returns `(unquoted_value, had_quotes, raw_slice)` for each token.
fn raw_tokens(input: &str) -> Vec<(String, bool, String)> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut raw = String::new();
    let mut quoted = false;
    let mut had_quotes = false;
    for ch in input.chars() {
        match ch {
            '"' => {
                quoted = !quoted;
                had_quotes = true;
                raw.push(ch);
            }
            c if c.is_whitespace() && !quoted => {
                if !cur.is_empty() {
                    out.push((std::mem::take(&mut cur), had_quotes, std::mem::take(&mut raw)));
                    had_quotes = false;
                }
            }
            c => {
                cur.push(c);
                raw.push(c);
            }
        }
    }
    if !cur.is_empty() {
        out.push((cur, had_quotes, raw));
    }
    out
}

fn parse_branch(toks: &[(String, bool, String)]) -> Query {
    let mut q = Query::default();
    for (tok, _, _) in toks {
        let (neg, tok) = match tok.strip_prefix('-') {
            Some(rest) if !rest.is_empty() => (true, rest.to_owned()),
            _ => (false, tok.clone()),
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
            "account" | "acct" => {
                if neg {
                    q.not_account.push(val);
                } else {
                    q.account.push(val);
                }
            }
            "filename" | "file" => q.filename.push(val),
            "label" | "tag" => {
                let low = val.to_ascii_lowercase();
                if neg {
                    q.not_label.push(low);
                } else {
                    q.label.push(low);
                }
            }
            "in" => {
                let low = val.to_ascii_lowercase();
                if neg {
                    q.not_folder.push(low);
                } else {
                    q.folder = Some(low);
                }
            }
            "after" | "since" => q.after = Some(val),
            "before" | "until" => q.before = Some(val),
            "has" => match val.to_ascii_lowercase().as_str() {
                "attachment" | "attachments" => q.has_attachment = Some(!neg),
                "pdf" => q.has_pdf = Some(!neg),
                "calendar" | "invite" | "ics" => q.has_calendar = Some(!neg),
                _ => {
                    if neg {
                        q.not_words.push(tok.clone())
                    } else {
                        q.words.push(tok.clone())
                    }
                }
            },
            "is" => match val.to_ascii_lowercase().as_str() {
                "unread" => q.unread = Some(!neg),
                "read" => q.unread = Some(neg),
                "starred" | "flagged" => q.starred = Some(!neg),
                "needs-reply" | "needs_reply" | "needsreply" => q.needs_reply = Some(!neg),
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

pub fn parse(input: &str) -> Query {
    let toks = raw_tokens(input);
    if toks.is_empty() {
        return Query::default();
    }
    // Split on top-level unquoted uppercase `OR` when both sides are non-empty.
    let mut branches: Vec<Vec<(String, bool, String)>> = Vec::new();
    let mut cur = Vec::new();
    for item in toks {
        if !item.1 && item.0 == "OR" && !cur.is_empty() {
            branches.push(std::mem::take(&mut cur));
        } else {
            cur.push(item);
        }
    }
    if !cur.is_empty() {
        branches.push(cur);
    }
    if branches.len() <= 1 {
        branches.first().map(|b| parse_branch(b)).unwrap_or_default()
    } else {
        Query { or_branches: branches.iter().map(|b| parse_branch(b)).filter(|q| !q.is_empty()).collect(), ..Default::default() }
    }
}

/// Removes `token` (case-insensitive operator match) from `input`.
pub fn remove_token(input: &str, token: &str) -> String {
    let target = token.trim().to_ascii_lowercase();
    let mut kept = Vec::new();
    let mut removed = false;
    for (unquoted, _, raw) in raw_tokens(input) {
        if !removed && (raw.to_ascii_lowercase() == target || unquoted.to_ascii_lowercase() == target) {
            removed = true;
            continue;
        }
        kept.push(raw);
    }
    kept.join(" ")
}

/// Toggles `token` in `input`: removes it if present, otherwise appends it.
pub fn toggle_token(input: &str, token: &str) -> String {
    let target = token.trim();
    let after_rm = remove_token(input, target);
    let orig_len = raw_tokens(input).len();
    let new_len = raw_tokens(&after_rm).len();
    if new_len < orig_len {
        after_rm
    } else if after_rm.is_empty() {
        target.to_owned()
    } else {
        format!("{after_rm} {target}")
    }
}

/// Replaces any existing token starting with `op_prefix` (e.g. `"after:"` or `"in:"`) with
/// `op_prefix + value`, or removes it when `value` is `None`.
pub fn set_operator(input: &str, op_prefix: &str, value: Option<&str>) -> String {
    let pfx = op_prefix.to_ascii_lowercase();
    let mut kept: Vec<String> = raw_tokens(input)
        .into_iter()
        .filter(|(unquoted, _, _)| !unquoted.to_ascii_lowercase().starts_with(&pfx))
        .map(|(_, _, raw)| raw)
        .collect();
    if let Some(v) = value {
        let tok = if v.contains(' ') { format!("{op_prefix}\"{v}\"") } else { format!("{op_prefix}{v}") };
        kept.push(tok);
    }
    kept.join(" ")
}

/// Removes account and folder scope operators so a search expands across all mailboxes + Archive.
pub fn expand_scope(input: &str) -> String {
    raw_tokens(input)
        .into_iter()
        .filter(|(u, _, _)| {
            let l = u.to_ascii_lowercase();
            !(l.starts_with("account:")
                || l.starts_with("-account:")
                || l.starts_with("acct:")
                || l.starts_with("in:")
                || l.starts_with("-in:"))
        })
        .map(|(_, _, raw)| raw)
        .collect::<Vec<_>>()
        .join(" ")
}

/// Tab-completes a trailing partial operator or operator value in the search input.
pub fn autocomplete_operator(input: &str) -> Option<String> {
    const OPS: &[&str] = &["from:", "to:", "subject:", "in:", "has:", "is:", "account:", "after:", "before:", "filename:", "label:"];
    const VALUES: &[(&str, &[&str])] = &[
        ("has:", &["attachment", "pdf", "calendar"]),
        ("is:", &["unread", "starred", "needs-reply", "read"]),
        ("in:", &["inbox", "archive", "snoozed", "sent", "drafts", "billing"]),
        ("after:", &["7d", "30d", "yesterday", "today"]),
        ("before:", &["7d", "30d", "yesterday"]),
    ];
    if input.ends_with(char::is_whitespace) || input.is_empty() {
        return None;
    }
    let split = input.rfind(char::is_whitespace).map(|i| i + 1).unwrap_or(0);
    let head = &input[..split];
    let tail = &input[split..];
    let (neg, body) = match tail.strip_prefix('-') {
        Some(r) => ("-", r),
        None => ("", tail),
    };
    let lower = body.to_ascii_lowercase();
    if let Some((op, val)) = lower.split_once(':') {
        let pfx = format!("{op}:");
        for (k, vals) in VALUES {
            if *k == pfx {
                for v in *vals {
                    if v.starts_with(val) && *v != val {
                        return Some(format!("{head}{neg}{pfx}{v} "));
                    }
                }
            }
        }
        return None;
    }
    if lower.is_empty() {
        return None;
    }
    for op in OPS {
        if op.starts_with(&lower) && *op != lower {
            return Some(format!("{head}{neg}{op}"));
        }
    }
    None
}

// ───────────────────────────── date parsing ─────────────────────────────

/// Civil date (UTC) to days since 1970-01-01 (Howard Hinnant's algorithm, zero deps).
fn days_from_civil(year: i64, month: u32, day: u32) -> Option<i64> {
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let y = year - if month <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let m = month as u64;
    let d = day as u64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + doe as i64 - 719_468)
}

fn parse_date_start(val: &str, now: i64) -> Option<i64> {
    let v = val.trim().to_ascii_lowercase();
    let start_of_today = now - now.rem_euclid(86_400);
    match v.as_str() {
        "today" => return Some(start_of_today),
        "yesterday" => return Some(start_of_today - 86_400),
        _ => {}
    }
    if let Some(n) = v.strip_suffix('d').and_then(|s| s.parse::<i64>().ok()) {
        return Some(now - n.max(0) * 86_400);
    }
    if let Some(n) = v.strip_suffix('w').and_then(|s| s.parse::<i64>().ok()) {
        return Some(now - n.max(0) * 7 * 86_400);
    }
    if let Some(n) = v.strip_suffix('m').and_then(|s| s.parse::<i64>().ok()) {
        return Some(now - n.max(0) * 30 * 86_400);
    }
    if let Some(n) = v.strip_suffix('y').and_then(|s| s.parse::<i64>().ok()) {
        return Some(now - n.max(0) * 365 * 86_400);
    }
    let parts: Vec<&str> = v.split('-').collect();
    match parts.as_slice() {
        [y] if y.len() == 4 => {
            let y: i64 = y.parse().ok()?;
            Some(days_from_civil(y, 1, 1)? * 86_400)
        }
        [y, m] => {
            let y: i64 = y.parse().ok()?;
            let m: u32 = m.parse().ok()?;
            Some(days_from_civil(y, m, 1)? * 86_400)
        }
        [y, m, d] => {
            let y: i64 = y.parse().ok()?;
            let m: u32 = m.parse().ok()?;
            let d: u32 = d.parse().ok()?;
            Some(days_from_civil(y, m, d)? * 86_400)
        }
        _ => None,
    }
}

/// Resolves an `after:` value to an inclusive Unix timestamp (`date >= ts`).
pub fn resolve_after(val: &str, now: i64) -> Option<i64> {
    parse_date_start(val, now)
}

/// Resolves a `before:` value to an exclusive Unix timestamp (`date < ts`).
pub fn resolve_before(val: &str, now: i64) -> Option<i64> {
    parse_date_start(val, now)
}

// ───────────────────────────── did-you-mean ─────────────────────────────

/// Optimal String Alignment (Damerau-Levenshtein) distance between two strings (case-insensitive).
/// Treats adjacent transpositions (`stirpe` -> `stripe`) as distance 1.
pub fn edit_distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.to_lowercase().chars().collect();
    let b: Vec<char> = b.to_lowercase().chars().collect();
    let (n, m) = (a.len(), b.len());
    if n == 0 {
        return m;
    }
    if m == 0 {
        return n;
    }
    let mut d = vec![vec![0usize; m + 1]; n + 1];
    for (i, row) in d.iter_mut().enumerate().take(n + 1) {
        row[0] = i;
    }
    for (j, cell) in d[0].iter_mut().enumerate().take(m + 1) {
        *cell = j;
    }
    for i in 1..=n {
        for j in 1..=m {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut best = (d[i - 1][j] + 1).min(d[i][j - 1] + 1).min(d[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(d[i - 2][j - 2] + 1);
            }
            d[i][j] = best;
        }
    }
    d[n][m]
}

/// Suggests a spelling correction for `raw_query` against a vocabulary of `(term, doc_count)`.
/// Inspects free words and `from:`/`subject:` values with length >= 3.
pub fn suggest_correction(raw_query: &str, vocab: &[(String, usize)]) -> Option<Suggestion> {
    let toks = raw_tokens(raw_query);
    if toks.is_empty() || vocab.is_empty() {
        return None;
    }
    let mut best_overall: Option<(usize, usize, usize, String, String)> = None;
    // Track (edit_dist, neg_hits_for_sort, token_index, from_term, to_term)
    for (idx, (unq, _, raw)) in toks.iter().enumerate() {
        let candidate = if let Some((op, val)) = unq.split_once(':') {
            if matches!(op.to_ascii_lowercase().as_str(), "from" | "subject") {
                val
            } else {
                continue;
            }
        } else if unq.starts_with('-') || unq == "OR" {
            continue;
        } else {
            unq.as_str()
        };
        let lower = candidate.to_ascii_lowercase();
        let len = lower.chars().count();
        if len < 3 {
            continue;
        }
        // Skip words already present verbatim in the vocabulary.
        if vocab.iter().any(|(t, c)| *c > 0 && t.eq_ignore_ascii_case(&lower)) {
            continue;
        }
        let max_dist = if len <= 5 { 1 } else { 2 };
        let mut best_for_tok: Option<(usize, usize, &str)> = None;
        for (term, docs) in vocab {
            if *docs == 0 {
                continue;
            }
            let tlen = term.chars().count();
            if tlen.abs_diff(len) > max_dist {
                continue;
            }
            let dist = edit_distance(&lower, term);
            if dist == 0 || dist > max_dist {
                continue;
            }
            let better = match best_for_tok {
                None => true,
                Some((bd, bh, _)) => dist < bd || (dist == bd && *docs > bh),
            };
            if better {
                best_for_tok = Some((dist, *docs, term.as_str()));
            }
        }
        if let Some((dist, docs, term)) = best_for_tok {
            let better = match &best_overall {
                None => true,
                Some((bd, bh, _, _, _)) => dist < *bd || (dist == *bd && docs > *bh),
            };
            if better {
                best_overall = Some((dist, docs, idx, raw.clone(), term.to_owned()));
            }
        }
    }
    let (_, hits, idx, _raw, to_term) = best_overall?;
    let mut rebuilt = Vec::with_capacity(toks.len());
    let mut from_term = String::new();
    for (i, (unq, _, raw)) in toks.into_iter().enumerate() {
        if i == idx {
            if let Some((op, val)) = unq.split_once(':') {
                from_term = val.to_owned();
                rebuilt.push(format!("{op}:{to_term}"));
            } else {
                from_term = unq;
                rebuilt.push(to_term.clone());
            }
        } else {
            rebuilt.push(raw);
        }
    }
    Some(Suggestion { from_term, to_term, query: rebuilt.join(" "), hits })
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
    fn parses_extended_package_d_operators_and_or_branches() {
        let q = parse(
            "account:fernhill after:2026-10 before:2026-12-01 filename:pdf label:customers has:pdf has:calendar is:needs-reply -in:archive",
        );
        assert_eq!(q.account, ["fernhill"]);
        assert_eq!(q.after.as_deref(), Some("2026-10"));
        assert_eq!(q.before.as_deref(), Some("2026-12-01"));
        assert_eq!(q.filename, ["pdf"]);
        assert_eq!(q.label, ["customers"]);
        assert_eq!(q.has_pdf, Some(true));
        assert_eq!(q.has_calendar, Some(true));
        assert_eq!(q.needs_reply, Some(true));
        assert_eq!(q.not_folder, ["archive"]);

        let or_q = parse("from:hetzner OR from:cloudflare");
        assert_eq!(or_q.or_branches.len(), 2);
        assert_eq!(or_q.or_branches[0].from, ["hetzner"]);
        assert_eq!(or_q.or_branches[1].from, ["cloudflare"]);
    }

    #[test]
    fn resolves_dates_and_relative_windows() {
        // 2026-12-04 09:41:00 UTC
        let now = 1_796_377_260;
        let oct = resolve_after("2026-10", now).unwrap_or(0);
        let nov = resolve_before("2026-11-01", now).unwrap_or(0);
        assert!(oct < nov);
        assert_eq!(nov - oct, 31 * 86_400);
        assert_eq!(resolve_after("7d", now), Some(now - 7 * 86_400));
        assert_eq!(resolve_before("30d", now), Some(now - 30 * 86_400));
        assert!(resolve_after("yesterday", now).unwrap_or(0) < resolve_after("today", now).unwrap_or(0));
    }

    #[test]
    fn edit_distance_and_did_you_mean_catch_transpositions() {
        assert_eq!(edit_distance("stirpe", "stripe"), 1);
        assert_eq!(edit_distance("invioce", "invoice"), 1);
        let vocab = vec![("stripe".into(), 14), ("payout".into(), 9), ("invoice".into(), 12)];
        let sug = suggest_correction("stirpe payout", &vocab);
        assert_eq!(sug, Some(Suggestion { from_term: "stirpe".into(), to_term: "stripe".into(), query: "stripe payout".into(), hits: 14 }));
        assert!(suggest_correction("stripe payout", &vocab).is_none());
    }

    #[test]
    fn chip_editing_and_operator_autocomplete() {
        assert_eq!(remove_token("from:stripe in:billing has:attachment", "in:billing"), "from:stripe has:attachment");
        assert_eq!(toggle_token("from:stripe", "has:attachment"), "from:stripe has:attachment");
        assert_eq!(toggle_token("from:stripe has:attachment", "has:attachment"), "from:stripe");
        assert_eq!(set_operator("from:stripe after:7d", "after:", Some("30d")), "from:stripe after:30d");
        assert_eq!(expand_scope("account:northwind in:inbox stripe"), "stripe");
        assert_eq!(autocomplete_operator("fr"), Some("from:".into()));
        assert_eq!(autocomplete_operator("from:stripe has:p"), Some("from:stripe has:pdf ".into()));
        assert_eq!(autocomplete_operator("is:n"), Some("is:needs-reply ".into()));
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
