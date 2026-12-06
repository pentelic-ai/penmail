//! Penmail rules: written once, stored in the encrypted vault, and installed as each provider's
//! own rule so they run 24/7, even when every Mac is asleep.
//!
//! - [`model`]: the rule (conditions from / to / subject / has attachment / list-id; actions move,
//!   label, archive, mark read, star, forward, delete, and cross-account moves).
//! - **Compilers:** [`graph`] (Microsoft Graph `messageRules`), [`sieve`] (Fastmail, Dovecot and
//!   other ManageSieve hosts, through [`managesieve`]). Gmail filters come later.
//! - **Where a rule runs** ([`placement`]): at the provider when it can, else on the person's
//!   Macs while Penmail is open (iCloud, Resend, IMAP without Sieve, cross-account rules).
//! - **Drift** ([`reconcile`]): compares the provider's tagged rules with the vault's and says
//!   which are missing, edited at the provider, or left over, so "Repair" can put them back.
//! - **Local runner** ([`model::Rule::matches`]): what the device-side runner tests messages with.
//!
//! The plan's limit on provider rules is the cloud's call (`POST /v1/limits/rules`).

pub mod graph;
pub mod managesieve;
pub mod model;
pub mod sieve;

pub use model::{Action, Condition, Facts, Rule};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Provider(String),
    #[error("{0}")]
    Auth(String),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Where a rule runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Placement {
    /// Microsoft Graph inbox rule: "Runs 24/7 at Outlook".
    Graph,
    /// A Sieve script installed through ManageSieve: "Runs 24/7 on Fastmail (Sieve)".
    Sieve,
    /// On the person's Macs: "Runs when Penmail is open".
    Device,
}

impl Placement {
    pub fn at_provider(self) -> bool {
        !matches!(self, Placement::Device)
    }
}

/// What a mailbox's provider can run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Host {
    Graph,
    /// IMAP with ManageSieve (Fastmail, Dovecot, …).
    Sieve,
    /// iCloud, Resend, IMAP without Sieve.
    None,
}

/// Where `rule` runs for a mailbox whose provider can run `host` rules.
pub fn placement(rule: &Rule, host: Host) -> Placement {
    if rule.cross_account() {
        return Placement::Device;
    }
    match host {
        Host::Graph => Placement::Graph,
        Host::Sieve => Placement::Sieve,
        Host::None => Placement::Device,
    }
}

/// One rule's state against the provider.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Drift {
    /// Installed and unchanged.
    InSync,
    /// In the vault, enabled, but not at the provider (removed there, or never installed).
    Missing,
    /// At the provider, but edited there since Penmail wrote it.
    Edited,
    /// Disabled in Penmail but still installed at the provider.
    ShouldBeOff,
}

/// A tagged rule found at the provider: its Penmail id and whether it was edited there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub id: String,
    pub edited: bool,
}

impl From<&sieve::Installed> for Found {
    fn from(i: &sieve::Installed) -> Self {
        Self { id: i.id.clone(), edited: i.edited() }
    }
}

impl From<&graph::Installed> for Found {
    fn from(i: &graph::Installed) -> Self {
        Self { id: i.id.clone(), edited: i.edited() }
    }
}

/// The result of comparing a mailbox's provider rules with the vault.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reconcile {
    /// Every vault rule for the mailbox, with its state.
    pub rules: Vec<(String, Drift)>,
    /// Tagged rules at the provider that the vault no longer has (deleted on another Mac).
    pub orphans: Vec<String>,
}

impl Reconcile {
    pub fn needs_repair(&self) -> bool {
        !self.orphans.is_empty() || self.rules.iter().any(|(_, d)| *d != Drift::InSync)
    }

    pub fn attention(&self) -> usize {
        self.rules.iter().filter(|(_, d)| !matches!(d, Drift::InSync)).count() + self.orphans.len()
    }

    pub fn state(&self, id: &str) -> Option<&Drift> {
        self.rules.iter().find(|(r, _)| r == id).map(|(_, d)| d)
    }
}

/// Compares the vault's provider-run rules for one mailbox with what the provider has.
pub fn reconcile(vault: &[Rule], found: &[Found]) -> Reconcile {
    let mut out = Reconcile::default();
    for r in vault {
        let at = found.iter().find(|f| f.id == r.id);
        let d = match (r.enabled, at) {
            (true, None) => Drift::Missing,
            (true, Some(f)) if f.edited => Drift::Edited,
            (true, Some(_)) => Drift::InSync,
            (false, Some(_)) => Drift::ShouldBeOff,
            (false, None) => Drift::InSync,
        };
        out.rules.push((r.id.clone(), d));
    }
    for f in found {
        if !vault.iter().any(|r| r.id == f.id) && !out.orphans.contains(&f.id) {
            out.orphans.push(f.id.clone());
        }
    }
    out
}

/// How many rules count against the plan's provider-rule limit: enabled, at a provider.
pub fn provider_rule_count<'a>(rules: impl IntoIterator<Item = (&'a Rule, Host)>) -> u32 {
    rules.into_iter().filter(|(r, h)| r.enabled && placement(r, *h).at_provider()).count() as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(id: &str, enabled: bool) -> Rule {
        Rule {
            id: id.into(),
            name: id.into(),
            enabled,
            mailbox: "imap:me@alexrivera.example".into(),
            conditions: vec![Condition::From("@github.example".into())],
            actions: vec![Action::Move("Dev".into())],
        }
    }

    #[test]
    fn placement_follows_the_host_and_cross_account_runs_on_devices() {
        assert_eq!(placement(&r("a", true), Host::Graph), Placement::Graph);
        assert_eq!(placement(&r("a", true), Host::Sieve), Placement::Sieve);
        assert_eq!(placement(&r("a", true), Host::None), Placement::Device);
        let mut x = r("x", true);
        x.actions = vec![Action::MoveToMailbox("graph:alex@outlook.example".into(), "Inbox".into())];
        assert_eq!(placement(&x, Host::Graph), Placement::Device);
        assert_eq!(
            provider_rule_count([
                (&r("a", true), Host::Sieve),
                (&r("b", false), Host::Sieve),
                (&x, Host::Graph),
                (&r("c", true), Host::None)
            ]),
            1
        );
    }

    #[test]
    fn reconcile_finds_missing_edited_off_and_orphans() {
        let vault = [r("ok", true), r("gone", true), r("edited", true), r("off", false), r("off-gone", false)];
        let found = [
            Found { id: "ok".into(), edited: false },
            Found { id: "edited".into(), edited: true },
            Found { id: "off".into(), edited: false },
            Found { id: "deleted-elsewhere".into(), edited: false },
        ];
        let rc = reconcile(&vault, &found);
        assert_eq!(rc.state("ok"), Some(&Drift::InSync));
        assert_eq!(rc.state("gone"), Some(&Drift::Missing));
        assert_eq!(rc.state("edited"), Some(&Drift::Edited));
        assert_eq!(rc.state("off"), Some(&Drift::ShouldBeOff));
        assert_eq!(rc.state("off-gone"), Some(&Drift::InSync));
        assert_eq!(rc.orphans, ["deleted-elsewhere"]);
        assert!(rc.needs_repair());
        assert_eq!(rc.attention(), 4);
        assert!(!reconcile(&[r("ok", true)], &[Found { id: "ok".into(), edited: false }]).needs_repair());
    }

    #[test]
    fn the_local_runner_matches_case_insensitively() {
        let mut rule = r("a", true);
        rule.conditions.push(Condition::ListId(String::new()));
        let mut m = Facts {
            from: "GitHub <noreply@GITHUB.example>".into(),
            list_id: Some("<app.example.github.example>".into()),
            ..Facts::default()
        };
        assert!(rule.matches(&m));
        m.list_id = None;
        assert!(!rule.matches(&m));
        rule.enabled = false;
        m.list_id = Some("x".into());
        assert!(!rule.matches(&m));
    }

    #[test]
    fn summaries_read_like_the_canvas() {
        let mut rule = r("a", true);
        rule.conditions = vec![Condition::From("*@receipts.example".into())];
        rule.actions = vec![Action::Move("Receipts".into())];
        assert_eq!(rule.summary(), "from:*@receipts.example → Receipts");
        rule.conditions = vec![Condition::ListId(String::new())];
        rule.actions = vec![Action::Archive];
        assert_eq!(rule.summary(), "has list-id → archive");
    }
}
