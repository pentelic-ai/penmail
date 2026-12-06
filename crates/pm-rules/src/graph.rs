//! Microsoft Graph inbox rules (`/me/mailFolders/inbox/messageRules`, `MailboxSettings.ReadWrite`).
//!
//! Each Penmail rule becomes one `messageRule`. Graph has no free-form metadata on rules, so the
//! tag lives in the display name: `<name> · penmail:<id>:<fingerprint>`. Outlook shows that name in
//! its own rules list, which also tells people where the rule came from.
//!
//! Folder moves need folder ids: [`compile`] takes a resolver from folder path to id.

use serde_json::{Value, json};

use crate::model::{Action, Condition, Rule};

const MARK: &str = " · penmail:";

/// The `messageRule` body for a rule. `folder` resolves a folder path (or "Archive") to its id;
/// `None` means the rule can't be installed as-is (the folder doesn't exist).
pub fn compile(rule: &Rule, sequence: u32, folder: &dyn Fn(&str) -> Option<String>) -> Option<Value> {
    let mut conds = serde_json::Map::new();
    let mut from = Vec::new();
    let mut to = Vec::new();
    let mut subject = Vec::new();
    let mut headers = Vec::new();
    for c in &rule.conditions {
        match c {
            Condition::From(v) => from.push(json!(v)),
            Condition::To(v) => to.push(json!(v)),
            Condition::SubjectContains(v) => subject.push(json!(v)),
            Condition::HasAttachment => {
                conds.insert("hasAttachments".into(), json!(true));
            }
            Condition::ListId(v) => headers.push(json!(if v.is_empty() { "List-Id".to_owned() } else { format!("List-Id: {v}") })),
        }
    }
    if !from.is_empty() {
        conds.insert("senderContains".into(), Value::Array(from));
    }
    if !to.is_empty() {
        conds.insert("recipientContains".into(), Value::Array(to));
    }
    if !subject.is_empty() {
        conds.insert("subjectContains".into(), Value::Array(subject));
    }
    if !headers.is_empty() {
        conds.insert("headerContains".into(), Value::Array(headers));
    }
    let mut acts = serde_json::Map::new();
    for a in &rule.actions {
        match a {
            Action::Move(f) => {
                acts.insert("moveToFolder".into(), json!(folder(f)?));
            }
            Action::Archive => {
                acts.insert("moveToFolder".into(), json!(folder("Archive")?));
            }
            Action::Label(l) => {
                let list = acts.entry("assignCategories").or_insert_with(|| json!([]));
                if let Some(arr) = list.as_array_mut() {
                    arr.push(json!(l));
                }
            }
            Action::MarkRead => {
                acts.insert("markAsRead".into(), json!(true));
            }
            Action::Star => {
                acts.insert("markImportance".into(), json!("high"));
            }
            Action::Forward(to) => {
                acts.insert("forwardTo".into(), json!([{ "emailAddress": { "address": to } }]));
            }
            Action::Delete => {
                acts.insert("delete".into(), json!(true));
            }
            Action::MoveToMailbox(..) => return None,
        }
    }
    if rule.actions.iter().any(|a| matches!(a, Action::Move(_) | Action::Archive | Action::Delete)) {
        acts.insert("stopProcessingRules".into(), json!(true));
    }
    let core = json!({ "conditions": conds, "actions": acts, "isEnabled": rule.enabled });
    Some(json!({
        "displayName": format!("{}{MARK}{}:{}", rule.name, rule.id, fingerprint(&core)),
        "sequence": sequence,
        "isEnabled": rule.enabled,
        "conditions": core["conditions"],
        "actions": core["actions"],
    }))
}

/// A fingerprint of a rule's conditions, actions and enabled state, as Graph returns them (with
/// empty or null fields dropped, keys sorted), so an edit in Outlook changes it.
pub fn fingerprint(v: &Value) -> String {
    fn clean(v: &Value) -> Value {
        match v {
            Value::Object(m) => {
                let mut out = serde_json::Map::new();
                let mut keys: Vec<_> = m.keys().collect();
                keys.sort();
                for k in keys {
                    let c = clean(&m[k]);
                    let empty = c.is_null() || c.as_array().is_some_and(Vec::is_empty) || c.as_object().is_some_and(|o| o.is_empty());
                    if !empty && !k.starts_with('@') {
                        out.insert(k.clone(), c);
                    }
                }
                Value::Object(out)
            }
            Value::Array(a) => Value::Array(a.iter().map(clean).collect()),
            other => other.clone(),
        }
    }
    let core = json!({ "conditions": v["conditions"], "actions": v["actions"], "isEnabled": v["isEnabled"] });
    let s = clean(&core).to_string();
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// A Penmail rule found among a mailbox's Graph rules.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installed {
    /// Graph's rule id (for PATCH/DELETE).
    pub graph_id: String,
    pub id: String,
    pub recorded: String,
    pub actual: String,
}

impl Installed {
    pub fn edited(&self) -> bool {
        self.recorded != self.actual
    }
}

/// Picks Penmail's rules out of `GET …/messageRules` (`value` array).
pub fn parse(rules: &[Value]) -> Vec<Installed> {
    rules
        .iter()
        .filter_map(|r| {
            let name = r["displayName"].as_str()?;
            let (_, tag) = name.rsplit_once(MARK)?;
            let (id, recorded) = tag.split_once(':')?;
            Some(Installed {
                graph_id: r["id"].as_str()?.to_owned(),
                id: id.to_owned(),
                recorded: recorded.to_owned(),
                actual: fingerprint(r),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule() -> Rule {
        Rule {
            id: "r1".into(),
            name: "Newsletters skip the inbox".into(),
            enabled: true,
            mailbox: "graph:alex.rivera@outlook.example".into(),
            conditions: vec![Condition::ListId(String::new()), Condition::From("@news.example".into())],
            actions: vec![Action::MarkRead, Action::Move("Reading".into()), Action::Label("News".into())],
        }
    }

    fn folders(p: &str) -> Option<String> {
        match p {
            "Reading" => Some("AAMkRead".into()),
            "Archive" => Some("AAMkArch".into()),
            _ => None,
        }
    }

    #[test]
    fn compiles_to_a_tagged_message_rule() {
        let v = compile(&rule(), 3, &folders).unwrap_or_default();
        let want = serde_json::json!({
            "senderContains": ["@news.example"], "headerContains": ["List-Id"]
        });
        assert_eq!(v["conditions"], want);
        assert_eq!(v["actions"]["moveToFolder"], "AAMkRead");
        assert_eq!(v["actions"]["markAsRead"], true);
        assert_eq!(v["actions"]["assignCategories"], serde_json::json!(["News"]));
        assert_eq!(v["actions"]["stopProcessingRules"], true);
        assert_eq!(v["sequence"], 3);
        let name = v["displayName"].as_str().unwrap_or_default();
        assert!(name.starts_with("Newsletters skip the inbox · penmail:r1:"));
        // A folder that doesn't exist, or a cross-account move, can't be installed.
        let mut r = rule();
        r.actions = vec![Action::Move("Nowhere".into())];
        assert!(compile(&r, 1, &folders).is_none());
        r.actions = vec![Action::MoveToMailbox("imap:x@y.example".into(), "INBOX".into())];
        assert!(compile(&r, 1, &folders).is_none());
    }

    /// What Graph sends back: the same rule with ids, nulls and empty fields added.
    #[test]
    fn recognises_its_rules_and_spots_edits_in_outlook() {
        let mine = compile(&rule(), 1, &folders).unwrap_or_default();
        let mut returned = mine.clone();
        returned["id"] = serde_json::json!("AQAAAJ5dZqA=");
        returned["@odata.etag"] = serde_json::json!("W/\"x\"");
        returned["conditions"]["bodyContains"] = serde_json::Value::Null;
        returned["actions"]["copyToFolder"] = serde_json::Value::Null;
        returned["actions"]["forwardTo"] = serde_json::json!([]);
        let theirs = serde_json::json!({ "id": "AQAAAJ5dZqB=", "displayName": "From boss", "sequence": 2 });
        let found = parse(&[theirs, returned.clone()]);
        assert_eq!(found.len(), 1, "only Penmail's rule");
        assert_eq!((found[0].id.as_str(), found[0].graph_id.as_str()), ("r1", "AQAAAJ5dZqA="));
        assert!(!found[0].edited(), "Graph's extra nulls don't count as an edit");
        returned["actions"]["moveToFolder"] = serde_json::json!("AAMkOther");
        assert!(parse(&[returned.clone()])[0].edited());
        returned["actions"]["moveToFolder"] = serde_json::json!("AAMkRead");
        returned["isEnabled"] = serde_json::json!(false);
        assert!(parse(&[returned])[0].edited(), "turned off in Outlook");
    }
}
