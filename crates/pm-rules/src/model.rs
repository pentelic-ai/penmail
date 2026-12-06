use serde::{Deserialize, Serialize};

/// One rule, written once in Penmail and kept in the encrypted vault.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rule {
    /// Stable across Macs (random), and the tag that marks the installed provider rule.
    pub id: String,
    pub name: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    /// The mailbox it runs for (`provider:address`, the vault's mailbox key). Cross-account rules
    /// name another mailbox in a `MoveTo` action.
    pub mailbox: String,
    /// All must match (AND). An empty list matches everything.
    pub conditions: Vec<Condition>,
    pub actions: Vec<Action>,
}

fn yes() -> bool {
    true
}

/// What a message is tested on. Text matches are case-insensitive "contains".
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum Condition {
    /// The sender's address or name contains this (`*@receipts.example` style is written as
    /// `@receipts.example`).
    From(String),
    /// Any To/Cc address contains this.
    To(String),
    SubjectContains(String),
    HasAttachment,
    /// The List-Id header contains this (mailing lists, newsletters).
    ListId(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum Action {
    /// Move to a folder of the same mailbox (by its path, e.g. `Receipts` or `Archive/2026`).
    Move(String),
    /// Add a label/keyword (a Graph category, an IMAP keyword).
    Label(String),
    Archive,
    MarkRead,
    Star,
    /// Forward a copy to this address.
    Forward(String),
    Delete,
    /// Move into another mailbox (cross-account): `(mailbox key, folder)`. Runs on devices only.
    MoveToMailbox(String, String),
}

impl Rule {
    /// A short "from:*@receipts… → Receipts" summary for the rules list.
    pub fn summary(&self) -> String {
        let cond = self
            .conditions
            .iter()
            .map(|c| match c {
                Condition::From(v) => format!("from:{v}"),
                Condition::To(v) => format!("to:{v}"),
                Condition::SubjectContains(v) => format!("subject:{v}"),
                Condition::HasAttachment => "has attachment".into(),
                Condition::ListId(v) if v.is_empty() => "has list-id".into(),
                Condition::ListId(v) => format!("list-id:{v}"),
            })
            .collect::<Vec<_>>()
            .join(" ");
        let act = self
            .actions
            .iter()
            .map(|a| match a {
                Action::Move(f) => f.clone(),
                Action::Label(l) => format!("label {l}"),
                Action::Archive => "archive".into(),
                Action::MarkRead => "mark read".into(),
                Action::Star => "flag".into(),
                Action::Forward(a) => format!("forward {a}"),
                Action::Delete => "delete".into(),
                Action::MoveToMailbox(m, f) => format!("{} › {f}", m.split_once(':').map(|(_, a)| a).unwrap_or(m)),
            })
            .collect::<Vec<_>>()
            .join(", ");
        format!("{} → {}", if cond.is_empty() { "everything".into() } else { cond }, act)
    }

    /// Whether the rule needs another mailbox (so it can only run on a device).
    pub fn cross_account(&self) -> bool {
        self.actions.iter().any(|a| matches!(a, Action::MoveToMailbox(..)))
    }
}

/// What a message offers the local runner.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Facts {
    pub from: String,
    pub to: Vec<String>,
    pub subject: String,
    pub has_attachment: bool,
    pub list_id: Option<String>,
}

impl Condition {
    pub fn matches(&self, m: &Facts) -> bool {
        let has = |hay: &str, needle: &str| hay.to_lowercase().contains(&needle.to_lowercase());
        match self {
            Condition::From(v) => has(&m.from, v),
            Condition::To(v) => m.to.iter().any(|t| has(t, v)),
            Condition::SubjectContains(v) => has(&m.subject, v),
            Condition::HasAttachment => m.has_attachment,
            Condition::ListId(v) => m.list_id.as_deref().is_some_and(|l| v.is_empty() || has(l, v)),
        }
    }
}

impl Rule {
    pub fn matches(&self, m: &Facts) -> bool {
        self.enabled && self.conditions.iter().all(|c| c.matches(m))
    }
}
