//! Sieve (RFC 5228) for Fastmail, Dovecot and other ManageSieve hosts.
//!
//! Penmail owns one script, [`SCRIPT_NAME`]. Each rule is a block between tag comments, so it can
//! be recognised and compared later:
//!
//! ```sieve
//! # penmail:rule <id> <fingerprint>
//! if allof (address :contains "from" "@receipts.example") { fileinto "Receipts"; }
//! # penmail:end <id>
//! ```
//!
//! The fingerprint is a hash of the block's body, so an edit made at the provider (in Fastmail's
//! rule editor, say) shows up as drift. If the person already had an active script of their own,
//! Penmail's script `include`s it rather than replacing it ([`with_include`]).

use crate::model::{Action, Condition, Rule};

/// The name of the script Penmail manages.
pub const SCRIPT_NAME: &str = "penmail";
const TAG: &str = "# penmail:rule ";
const END: &str = "# penmail:end ";

/// A Sieve string literal.
fn q(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            '\r' | '\n' => out.push(' '),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn test(c: &Condition) -> String {
    match c {
        Condition::From(v) => format!("anyof (address :contains \"from\" {0}, header :contains \"from\" {0})", q(v)),
        Condition::To(v) => format!("address :contains [\"to\", \"cc\"] {}", q(v)),
        Condition::SubjectContains(v) => format!("header :contains \"subject\" {}", q(v)),
        Condition::HasAttachment => "header :contains \"content-type\" \"multipart/mixed\"".into(),
        Condition::ListId(v) if v.is_empty() => "exists \"list-id\"".into(),
        Condition::ListId(v) => format!("header :contains \"list-id\" {}", q(v)),
    }
}

/// The extensions a rule needs.
fn requires(rules: &[Rule]) -> Vec<&'static str> {
    let mut r = Vec::new();
    let mut need = |x: &'static str| {
        if !r.contains(&x) {
            r.push(x);
        }
    };
    for rule in rules {
        for a in &rule.actions {
            match a {
                Action::Move(_) | Action::Archive => {
                    need("fileinto");
                    need("mailbox");
                }
                Action::Label(_) | Action::MarkRead | Action::Star => need("imap4flags"),
                _ => {}
            }
        }
    }
    r.sort_unstable();
    r
}

/// The body of one rule's block (between the tags), for compiling and fingerprinting.
pub fn block_body(rule: &Rule, archive_folder: &str) -> String {
    let tests: Vec<String> = rule.conditions.iter().map(test).collect();
    let cond = match tests.len() {
        0 => "true".to_owned(),
        _ => format!("allof ({})", tests.join(", ")),
    };
    let mut acts = Vec::new();
    // Flags first, so a fileinto carries them.
    for a in &rule.actions {
        match a {
            Action::MarkRead => acts.push("addflag \"\\\\Seen\";".to_owned()),
            Action::Star => acts.push("addflag \"\\\\Flagged\";".to_owned()),
            Action::Label(l) => acts.push(format!("addflag {};", q(l))),
            _ => {}
        }
    }
    for a in &rule.actions {
        match a {
            // `:create` (RFC 5490) makes the folder when it doesn't exist yet.
            Action::Move(f) => acts.push(format!("fileinto :create {};", q(f))),
            Action::Archive => acts.push(format!("fileinto :create {};", q(archive_folder))),
            Action::Forward(to) => acts.push(format!("redirect :copy {};", q(to))),
            Action::Delete => acts.push("discard;".to_owned()),
            _ => {}
        }
    }
    if rule.actions.iter().any(|a| matches!(a, Action::Move(_) | Action::Archive | Action::Delete)) {
        acts.push("stop;".to_owned());
    }
    format!("if {cond} {{ {} }}", acts.join(" "))
}

/// A short, stable fingerprint of a block body (FNV-1a, hex).
pub fn fingerprint(body: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in body.trim().bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// The whole script for these rules (disabled ones are left out).
pub fn compile(rules: &[Rule], archive_folder: &str) -> String {
    let live: Vec<&Rule> = rules.iter().filter(|r| r.enabled).collect();
    let owned: Vec<Rule> = live.iter().map(|r| (*r).clone()).collect();
    let mut req: Vec<&str> = requires(&owned);
    if owned.iter().any(|r| r.actions.iter().any(|a| matches!(a, Action::Forward(_)))) {
        req.push("copy");
        req.sort_unstable();
    }
    let mut out = String::from("# Managed by Penmail. Edit these rules in Penmail; changes made here show as \"needs attention\".\n");
    if !req.is_empty() {
        out.push_str(&format!("require [{}];\n", req.iter().map(|r| q(r)).collect::<Vec<_>>().join(", ")));
    }
    for r in live {
        let body = block_body(r, archive_folder);
        out.push_str(&format!("{TAG}{} {}\n{body}\n{END}{}\n", r.id, fingerprint(&body), r.id));
    }
    out
}

/// Adds `include :personal "<name>";` for a script the person already had active.
pub fn with_include(script: &str, theirs: &str) -> String {
    let mut lines: Vec<String> = script.lines().map(str::to_owned).collect();
    let inc = format!("include :personal {};", q(theirs));
    match lines.iter().position(|l| l.starts_with("require [")) {
        Some(i) => {
            let l = lines[i].trim_end_matches("];").to_owned();
            lines[i] = format!("{l}, \"include\"];");
            lines.insert(i + 1, inc);
        }
        None => {
            lines.insert(1, "require [\"include\"];".into());
            lines.insert(2, inc);
        }
    }
    lines.join("\n") + "\n"
}

/// A rule block found in an installed script.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installed {
    pub id: String,
    /// The fingerprint recorded when Penmail wrote it.
    pub recorded: String,
    /// The fingerprint of what's there now.
    pub actual: String,
}

impl Installed {
    pub fn edited(&self) -> bool {
        self.recorded != self.actual
    }
}

/// Finds Penmail's tagged blocks in a script.
pub fn parse(script: &str) -> Vec<Installed> {
    let mut out = Vec::new();
    let mut cur: Option<(String, String, Vec<&str>)> = None;
    for line in script.lines() {
        if let Some(rest) = line.strip_prefix(TAG) {
            let mut it = rest.split_whitespace();
            if let (Some(id), Some(fp)) = (it.next(), it.next()) {
                cur = Some((id.to_owned(), fp.to_owned(), Vec::new()));
            }
        } else if let Some(id) = line.strip_prefix(END) {
            if let Some((cid, fp, body)) = cur.take()
                && cid == id.trim()
            {
                out.push(Installed { actual: fingerprint(&body.join("\n")), id: cid, recorded: fp });
            }
        } else if let Some((_, _, body)) = cur.as_mut() {
            body.push(line);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn receipts() -> Rule {
        Rule {
            id: "r1".into(),
            name: "Receipts to Receipts".into(),
            enabled: true,
            mailbox: "imap:me@alexrivera.example".into(),
            conditions: vec![Condition::From("@receipts.example".into())],
            actions: vec![Action::Move("Receipts".into())],
        }
    }

    #[test]
    fn compiles_tagged_blocks_with_requires() {
        let mut news = receipts();
        news.id = "r2".into();
        news.conditions = vec![Condition::ListId(String::new())];
        news.actions = vec![Action::MarkRead, Action::Move("Reading".into())];
        let mut fwd = receipts();
        fwd.id = "r3".into();
        fwd.conditions = vec![Condition::SubjectContains("invoice \"Q4\"".into()), Condition::HasAttachment];
        fwd.actions = vec![Action::Forward("books@lakeside.example".into()), Action::Label("Finance".into())];
        let mut off = receipts();
        off.id = "r4".into();
        off.enabled = false;
        let s = compile(&[receipts(), news, fwd, off], "Archive");
        assert!(s.starts_with("# Managed by Penmail"));
        assert!(s.contains("require [\"copy\", \"fileinto\", \"imap4flags\", \"mailbox\"];"), "{s}");
        assert!(s.contains("if allof (anyof (address :contains \"from\" \"@receipts.example\", header :contains \"from\" \"@receipts.example\")) { fileinto :create \"Receipts\"; stop; }"));
        assert!(s.contains("if allof (exists \"list-id\") { addflag \"\\\\Seen\"; fileinto :create \"Reading\"; stop; }"));
        assert!(s.contains("header :contains \"subject\" \"invoice \\\"Q4\\\"\""), "quotes are escaped: {s}");
        assert!(s.contains("addflag \"Finance\"; redirect :copy \"books@lakeside.example\";"));
        assert!(!s.contains("r4"), "disabled rules aren't installed");
        let found = parse(&s);
        assert_eq!(found.iter().map(|f| f.id.as_str()).collect::<Vec<_>>(), ["r1", "r2", "r3"]);
        assert!(found.iter().all(|f| !f.edited()));
    }

    #[test]
    fn an_edit_at_the_provider_changes_the_fingerprint() {
        let s = compile(&[receipts()], "Archive");
        let edited = s.replace("fileinto :create \"Receipts\"", "fileinto :create \"Receipts/2026\"");
        let found = parse(&edited);
        assert!(found[0].edited());
        // Whitespace around the block doesn't count.
        assert!(!parse(&s.replace("\n# penmail:end", "  \n# penmail:end"))[0].edited());
    }

    #[test]
    fn includes_an_existing_script() {
        let s = with_include(&compile(&[receipts()], "Archive"), "my rules");
        assert!(s.contains("require [\"fileinto\", \"mailbox\", \"include\"];\ninclude :personal \"my rules\";"), "{s}");
        let bare = with_include("# Managed by Penmail.\n", "old");
        assert!(bare.contains("require [\"include\"];\ninclude :personal \"old\";"));
    }
}
