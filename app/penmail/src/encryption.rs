//! Encrypted sync on this Mac, as the UI sees it: first-device setup (the recovery key), unlocking
//! on a new Mac (recovery key, approval from another Mac, or starting fresh), and approving a new
//! Mac from this one.

use pm_crypto::RecoveryKey;
use rune::TextEdit;

/// Where encrypted sync stands.
#[derive(Clone, Debug, Default)]
pub enum Vault {
    /// Not signed in, or not checked yet (offline at launch).
    #[default]
    Unknown,
    /// First device: show the recovery key ("Account · 03 Set up encryption").
    Setup(Setup),
    /// A vault exists but this Mac has no key ("Account · 04 New device · Unlock sync").
    Unlock(Box<Unlock>),
    /// Unlocked and syncing.
    Ready,
}

impl Vault {
    pub fn needs_screen(&self) -> bool {
        matches!(self, Self::Setup(_) | Self::Unlock(_))
    }
}

#[derive(Clone, Debug)]
pub struct Setup {
    /// Shown once; kept in memory only until Continue.
    pub recovery: Option<RecoveryKey>,
    pub saved: bool,
    pub copied: bool,
    /// Written to a file with "Save as file".
    pub saved_to: Option<String>,
    pub busy: bool,
    pub error: Option<String>,
    /// "Start fresh": the new vault replaces the old one on the server.
    pub fresh: bool,
}

impl Setup {
    pub fn new(recovery: RecoveryKey, fresh: bool) -> Self {
        Self { recovery: Some(recovery), saved: false, copied: false, saved_to: None, busy: false, error: None, fresh }
    }
}

/// The new device's side of "Approve from another device".
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pairing {
    /// Opening a slot.
    Opening,
    /// Waiting for an unlocked Mac to answer.
    Waiting,
    /// Both keys are known: the code to compare, and which Mac answered.
    Code {
        code: String,
        from: String,
    },
    Failed(String),
}

#[derive(Clone, Debug)]
pub struct Unlock {
    pub key: TextEdit,
    pub busy: bool,
    pub error: Option<String>,
    pub pairing: Pairing,
    /// The vault was replaced on another Mac ("Start fresh" there).
    pub reset_elsewhere: bool,
    /// "Start fresh?" is showing.
    pub confirm_fresh: bool,
}

impl Unlock {
    pub fn new(reset_elsewhere: bool) -> Self {
        Self { key: TextEdit::new(""), busy: false, error: None, pairing: Pairing::Opening, reset_elsewhere, confirm_fresh: false }
    }

    /// "3 of 6 groups" as the person types.
    pub fn groups_typed(&self) -> usize {
        let n = self.key.text.chars().filter(|c| c.is_ascii_alphanumeric()).count();
        (n / 5).min(6)
    }
}

/// This Mac is asked to approve a new one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Approval {
    pub id: String,
    pub device: String,
    /// Known once the new Mac revealed its key.
    pub code: Option<String>,
    pub busy: bool,
}

/// "K7QFM-2X9PM-…" groups for the grid.
pub fn groups(k: &RecoveryKey) -> Vec<String> {
    k.groups().iter().map(|g| (*g).to_owned()).collect()
}

/// The text written by "Save as file".
pub fn recovery_file(k: &RecoveryKey, email: &str) -> String {
    format!(
        "Penmail recovery key\n\nAccount: {email}\nKey: {}\n\nThis key unlocks your synced Penmail setup (identities, signatures, rules, snoozes and settings) on a new device when no other device is with you.\nPentelic never sees it and can't recover it for you. Keep it somewhere safe and private.\n",
        k.display()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_typed_groups() {
        let mut u = Unlock::new(false);
        u.key = TextEdit::new("K7QFM-2X9PM-4D8RT-");
        assert_eq!(u.groups_typed(), 3);
        u.key = TextEdit::new("k7qfm 2x9pm 4d8rt vw3hn 6cjbe ya5gs extra");
        assert_eq!(u.groups_typed(), 6);
    }

    #[test]
    fn the_file_holds_the_key_and_the_warning() {
        let k = RecoveryKey::parse("K7QFM-2X9PM-4D8RT-VW3HN-6CJBE-YA5GS").unwrap_or_else(|e| panic!("{e}"));
        let f = recovery_file(&k, "alex@lakeside.example");
        assert!(f.contains("K7QFM-2X9PM-4D8RT-VW3HN-6CJBE-YA5GS"));
        assert!(f.contains("can't recover it"));
        assert_eq!(groups(&k)[5], "YA5GS");
    }
}
