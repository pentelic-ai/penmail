//! Settings state: which section shows, and what it loaded from the cloud and the store.

use pm_cloud::Device;

/// The sections built so far (the rest of the canvas sidebar shows, inactive).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Rules,
    Privacy,
    Account,
    Devices,
    Plan,
}

impl Section {
    pub fn title(self) -> &'static str {
        match self {
            Self::Rules => "Rules",
            Self::Privacy => "Privacy & advanced",
            Self::Account => "Account",
            Self::Devices => "Devices",
            Self::Plan => "Plan",
        }
    }
}

/// One rule as the list shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuleRow {
    pub rule: pm_rules::Rule,
    /// The mailbox's address, for the middle column.
    pub address: String,
    /// The mailbox's hue (its dot).
    pub hue: u8,
    pub placement: pm_rules::Placement,
    /// The provider's name for the badge ("Outlook", "Fastmail").
    pub host: String,
    pub drift: Option<pm_rules::Drift>,
}

impl RuleRow {
    pub fn badge(&self) -> String {
        match (&self.drift, self.placement) {
            (Some(pm_rules::Drift::Edited), _) => "Needs attention: changed at provider".into(),
            (Some(pm_rules::Drift::Missing), _) => "Needs attention: missing at provider".into(),
            (Some(pm_rules::Drift::ShouldBeOff), _) => "Needs attention: still on at provider".into(),
            (_, pm_rules::Placement::Graph) => format!("Runs 24/7 at {}", self.host),
            (_, pm_rules::Placement::Sieve) => format!("Runs 24/7 on {} (Sieve)", self.host),
            (_, pm_rules::Placement::Device) => "Runs when Penmail is open".into(),
        }
    }

    pub fn needs_attention(&self) -> bool {
        self.drift.as_ref().is_some_and(|d| *d != pm_rules::Drift::InSync)
    }
}

/// The rules list filter chips.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuleFilter {
    All,
    AtProvider,
    OnDevices,
    Attention,
}

/// The "New rule" form.
#[derive(Clone, Debug)]
pub struct RuleForm {
    pub name: rune::TextEdit,
    /// Index into the account list.
    pub mailbox: usize,
    pub when: usize,
    pub value: rune::TextEdit,
    pub then: usize,
    pub target: rune::TextEdit,
    pub error: Option<String>,
}

impl Default for RuleForm {
    fn default() -> Self {
        Self {
            name: rune::TextEdit::new(""),
            mailbox: 0,
            when: 0,
            value: rune::TextEdit::new(""),
            then: 0,
            target: rune::TextEdit::new(""),
            error: None,
        }
    }
}

/// The form's condition choices.
pub const WHEN: [&str; 5] = ["From contains", "To contains", "Subject contains", "Has an attachment", "Is from a mailing list"];
/// The form's action choices.
pub const THEN: [&str; 7] = ["Move to folder", "Label", "Archive", "Mark read", "Star", "Forward to", "Delete"];

impl RuleForm {
    pub fn needs_value(&self) -> bool {
        self.when < 3
    }

    pub fn needs_target(&self) -> bool {
        matches!(self.then, 0 | 1 | 5)
    }

    /// The rule this form describes, for `mailbox` (its vault key), or why it can't be made.
    pub fn build(&self, id: String, mailbox: String) -> Result<pm_rules::Rule, String> {
        use pm_rules::{Action as A, Condition as C};
        let v = self.value.text.trim().to_owned();
        let t = self.target.text.trim().to_owned();
        if self.needs_value() && v.is_empty() {
            return Err("Say what to look for.".into());
        }
        if self.needs_target() && t.is_empty() {
            return Err(match self.then {
                5 => "Say where to forward it.".into(),
                1 => "Name the label.".into(),
                _ => "Name the folder.".into(),
            });
        }
        if self.then == 5 && !t.contains('@') {
            return Err("Forward to an email address.".into());
        }
        let cond = match self.when {
            0 => C::From(v.clone()),
            1 => C::To(v.clone()),
            2 => C::SubjectContains(v.clone()),
            3 => C::HasAttachment,
            _ => C::ListId(String::new()),
        };
        let act = match self.then {
            0 => A::Move(t.clone()),
            1 => A::Label(t.clone()),
            2 => A::Archive,
            3 => A::MarkRead,
            4 => A::Star,
            5 => A::Forward(t.clone()),
            _ => A::Delete,
        };
        let name = match self.name.text.trim() {
            "" => {
                let what = if v.is_empty() { WHEN[self.when].to_lowercase() } else { v };
                match &act {
                    A::Move(f) => format!("{what} to {f}"),
                    _ => format!("{what}: {}", THEN[self.then].to_lowercase()),
                }
            }
            n => n.to_owned(),
        };
        Ok(pm_rules::Rule { id, name, enabled: true, mailbox, conditions: vec![cond], actions: vec![act] })
    }
}

/// What Settings loaded.
#[derive(Clone, Debug, Default)]
pub struct Loaded {
    pub devices: Option<Vec<Device>>,
    pub devices_error: Option<String>,
    pub rules: Vec<RuleRow>,
    /// When the provider rules were last checked (unix seconds).
    pub rules_checked: Option<i64>,
    pub rules_busy: bool,
}

#[derive(Clone, Debug)]
pub struct Settings {
    pub section: Section,
    pub loaded: Loaded,
    pub filter: RuleFilter,
    pub form: Option<RuleForm>,
    /// A device asked to be signed out (confirm).
    pub confirm_remove: Option<String>,
}

impl Settings {
    pub fn new(section: Section) -> Self {
        Self { section, loaded: Loaded::default(), filter: RuleFilter::All, form: None, confirm_remove: None }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn the_form_builds_rules_and_names_them() {
        let mut f = RuleForm::default();
        assert!(f.build("r".into(), "imap:a@b.example".into()).is_err());
        f.value = rune::TextEdit::new("@receipts.example");
        assert_eq!(f.build("r".into(), "m".into()).expect_err("no folder"), "Name the folder.");
        f.target = rune::TextEdit::new("Receipts");
        let r = f.build("r1".into(), "imap:me@alexrivera.example".into()).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(r.name, "@receipts.example to Receipts");
        assert_eq!(r.summary(), "from:@receipts.example → Receipts");
        f.when = 4;
        f.then = 3;
        let r = f.build("r2".into(), "m".into()).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(r.summary(), "has list-id → mark read");
        f.then = 5;
        f.target = rune::TextEdit::new("books");
        assert_eq!(f.build("r".into(), "m".into()).expect_err("not an address"), "Forward to an email address.");
    }
}
