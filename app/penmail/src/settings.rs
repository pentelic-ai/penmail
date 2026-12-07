//! Settings state, preferences, vault-synced models (identities, routing, signatures,
//! appearance, privacy, keymap), portable `penmail.json` config, and the `⌘F` filter index.

use std::collections::{BTreeMap, HashMap};

use pm_cloud::Device;
use pm_core::{Account, AccountId, Identity, ProviderKind};
use serde::{Deserialize, Serialize};

use crate::keys::{Command, Keymap, SavedKeymap};
use crate::state::ProviderChoice;

/// Every section in the Settings sidebar (plus the Account Detail sub-page).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Section {
    Accounts,
    AccountDetail,
    Identities,
    Signatures,
    Notifications,
    Rules,
    Appearance,
    Keyboard,
    Privacy,
    Account,
    Devices,
    Plan,
}

impl Section {
    pub const ALL_NAV: [Section; 11] = [
        Self::Accounts,
        Self::Identities,
        Self::Signatures,
        Self::Rules,
        Self::Appearance,
        Self::Notifications,
        Self::Keyboard,
        Self::Privacy,
        Self::Account,
        Self::Devices,
        Self::Plan,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Accounts => "Accounts",
            Self::AccountDetail => "Account detail",
            Self::Identities => "Identities & routing",
            Self::Signatures => "Signatures",
            Self::Notifications => "Notifications",
            Self::Rules => "Rules",
            Self::Appearance => "Appearance",
            Self::Keyboard => "Keyboard",
            Self::Privacy => "Privacy & advanced",
            Self::Account => "Account",
            Self::Devices => "Devices",
            Self::Plan => "Plan",
        }
    }

    pub fn nav_key(self) -> &'static str {
        match self {
            Self::Accounts | Self::AccountDetail => "set-accounts",
            Self::Identities => "set-identities",
            Self::Signatures => "set-signatures",
            Self::Rules => "set-rules",
            Self::Appearance => "set-appearance",
            Self::Notifications => "set-notifications",
            Self::Keyboard => "set-keyboard",
            Self::Privacy => "set-privacy",
            Self::Account => "set-account",
            Self::Devices => "set-devices",
            Self::Plan => "set-plan",
        }
    }

    /// Keywords and labels indexed by the Settings `⌘F` filter.
    pub fn index_entries(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::Accounts | Self::AccountDetail => &[
                ("Connected mailboxes", "accounts mailboxes reconnect sync all reorder colour hue"),
                ("Background sync", "idle push background sync menu bar helper"),
                ("Display name & aliases", "display name send-as alias primary verified"),
                ("Delivery", "delivery instant push polling doorbell imap turn on admin approval"),
                ("Privacy diagnostics", "privacy diagnostics imap read-only microsoft new-mail signal"),
                ("Sync window", "sync window last 2 years 30 days 6 months 1 year all mail"),
                ("Remove account", "remove disconnect delete mailbox local cache danger"),
            ],
            Self::Identities => &[
                ("Automatic reply matching", "reply matching receiving address from"),
                ("Routing rules", "routing rules when sent to replying to subject has hits"),
                ("Fallback default identity", "default identity new threads"),
                ("Warn on identity mismatch", "warn manual identity mismatch banner"),
            ],
            Self::Signatures => &[
                ("Signatures by identity", "signatures markdown split preview wysiwyg"),
                ("Use on scope", "new and replies replies only"),
                ("RFC 3676 delimiter", "insertion behavior delimiter above quoted text"),
            ],
            Self::Rules => &[
                ("Mail rules", "rules provider sieve graph outlook fastmail icloud repair drift"),
                ("Apply to existing mail", "apply existing mail retroactive plus undo"),
            ],
            Self::Appearance => &[
                ("Theme & colour", "theme dark light system monochrome link blue accent"),
                ("Message list density", "density comfortable compact"),
                ("List preview lines", "preview lines snippet 1 2 3"),
                ("Text size", "text size font size zoom scale 90 100 110 120 130 140 150 bigger smaller"),
                ("Reading pane font", "reading font inter newsreader"),
                ("App icon", "app icon dock dark nib light paper pixel"),
            ],
            Self::Notifications => &[
                ("Notify me for", "notifications banners all new mail needs reply vip only"),
                ("Quiet hours", "quiet hours do not disturb focus schedule"),
                ("VIP senders", "vip senders domain always notify"),
                ("Sound & badge", "sound badge dock unread count menu bar"),
            ],
            Self::Keyboard => &[
                ("Keyboard shortcuts", "keyboard shortcuts rebind record conflict reset"),
                ("Keymap presets", "preset penmail superhuman gmail"),
            ],
            Self::Privacy => &[
                ("Block remote images", "privacy remote images external"),
                ("Tracker & UTM blocking", "tracker utm pixel strip"),
                ("Read receipts", "read receipts mdn never"),
                ("Undo send window", "undo send window off 5 10 20 30 seconds"),
                ("On-device AI summaries", "ai summaries apple foundation models on-device"),
                ("Crash reports", "crash reports stack trace opt-in"),
                ("Local storage & compact", "local storage sqlite cache compact vacuum"),
                ("Config penmail.json", "config penmail.json import export portable copy"),
            ],
            Self::Account => &[
                ("Sign-in methods", "sign in apple email code two-step verification"),
                ("Encrypted sync & recovery key", "recovery key setup sync encrypted"),
                ("Plan usage & billing", "plan free plus polar upgrade subscription refresh"),
                ("Sign out & delete account", "session sign out delete account"),
            ],
            Self::Devices => &[
                ("Signed-in devices", "devices signed in active this mac"),
                ("Signed-out devices", "signed out removed last 30 days"),
                ("Approve new devices", "approve new devices 6-digit code"),
            ],
            Self::Plan => &[("Compare Free & Plus", "plan pricing free plus founder 0.99 4.99 polar refresh")],
        }
    }

    pub fn matches_filter(self, query: &str) -> bool {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return true;
        }
        if self.title().to_lowercase().contains(&q) {
            return true;
        }
        self.index_entries().iter().any(|(label, kw)| label.to_lowercase().contains(&q) || kw.contains(&q))
    }
}

/// Every matching `(Section, setting_label)` for a non-empty `⌘F` filter query.
pub fn filter_hits(query: &str) -> Vec<(Section, &'static str)> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    let mut hits = Vec::new();
    for sec in Section::ALL_NAV {
        let sec_hit = sec.title().to_lowercase().contains(&q);
        let mut added = false;
        for &(label, kw) in sec.index_entries() {
            if label.to_lowercase().contains(&q) || kw.contains(&q) {
                hits.push((sec, label));
                added = true;
            }
        }
        if sec_hit && !added {
            hits.push((sec, sec.title()));
        }
    }
    hits
}

/// Names for the eight account hues (`theme::account_hue(0..8)`).
pub const HUE_NAMES: [&str; 8] = ["Coral", "Amber", "Moss", "Teal", "Sky", "Violet", "Rose", "Slate"];

pub fn hue_name(i: u8) -> &'static str {
    HUE_NAMES[(i % 8) as usize]
}

/// Infers the UI provider choice (for logos and labels) from a stored [`Account`].
pub fn provider_choice_for_account(a: &Account) -> ProviderChoice {
    crate::provider::choice_for(a, None)
}

/// Formats a byte count cleanly ("412 MB", "1.5 GB", "24 KB").
pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.1} GB", b / GB)
    } else if b >= MB {
        let mb = b / MB;
        if mb >= 100.0 { format!("{mb:.0} MB") } else { format!("{mb:.1} MB") }
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

/// Formats an integer with thousands commas ("12,408").
pub fn format_count(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (idx, ch) in s.chars().rev().enumerate() {
        if idx > 0 && idx % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out.chars().rev().collect()
}

// ───────────────────────────── per-account prefs ─────────────────────────────

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncWindow {
    Days30,
    Months6,
    Year1,
    #[default]
    Years2,
    All,
}

impl SyncWindow {
    pub const ALL: [SyncWindow; 5] = [Self::Days30, Self::Months6, Self::Year1, Self::Years2, Self::All];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Days30 => "Last 30 days",
            Self::Months6 => "Last 6 months",
            Self::Year1 => "Last year",
            Self::Years2 => "Last 2 years",
            Self::All => "All mail",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReplyRule {
    #[default]
    MatchReceiving,
    AlwaysPrimary,
}

impl ReplyRule {
    pub const ALL: [ReplyRule; 2] = [Self::MatchReceiving, Self::AlwaysPrimary];

    pub const fn label(self) -> &'static str {
        match self {
            Self::MatchReceiving => "Match receiving address",
            Self::AlwaysPrimary => "Always use primary address",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountPrefs {
    #[serde(default)]
    pub sync_window: SyncWindow,
    #[serde(default)]
    pub reply_rule: ReplyRule,
    #[serde(default)]
    pub default_signature: Option<String>,
    #[serde(default = "yes")]
    pub notifications: bool,
    #[serde(default)]
    pub shared_mailbox: bool,
    #[serde(default = "yes")]
    pub in_all_inboxes: bool,
    #[serde(default)]
    pub provider_choice: Option<ProviderChoice>,
}

impl Default for AccountPrefs {
    fn default() -> Self {
        Self {
            sync_window: SyncWindow::Years2,
            reply_rule: ReplyRule::MatchReceiving,
            default_signature: None,
            notifications: true,
            shared_mailbox: false,
            in_all_inboxes: true,
            provider_choice: None,
        }
    }
}

impl AccountPrefs {
    /// Default preferences for a newly added mailbox (shared mailboxes default to
    /// notifications off and a 6-month sync window).
    pub fn for_account(is_shared: bool) -> Self {
        Self {
            sync_window: if is_shared { SyncWindow::Months6 } else { SyncWindow::Years2 },
            notifications: !is_shared,
            in_all_inboxes: true,
            ..Self::default()
        }
    }
}

fn yes() -> bool {
    true
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AccountStats {
    pub messages: u64,
    pub local_bytes: u64,
    pub synced_at: Option<i64>,
}

// ───────────────────────────── identities & routing ─────────────────────────────

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoutingConditionKind {
    #[default]
    SentTo,
    ReplyingTo,
    SubjectHas,
}

impl RoutingConditionKind {
    pub const ALL: [RoutingConditionKind; 3] = [Self::SentTo, Self::ReplyingTo, Self::SubjectHas];

    pub const fn table_prefix(self) -> &'static str {
        match self {
            Self::SentTo => "When mail is sent to",
            Self::ReplyingTo => "When replying to",
            Self::SubjectHas => "When subject has",
        }
    }

    pub const fn short_label(self) -> &'static str {
        match self {
            Self::SentTo => "Sent to",
            Self::ReplyingTo => "Replying to",
            Self::SubjectHas => "Subject has",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoutingRule {
    pub id: String,
    pub kind: RoutingConditionKind,
    pub tokens: Vec<String>,
    pub identity_email: String,
    pub signature_name: String,
    #[serde(default)]
    pub hits_30d: u32,
    #[serde(default = "yes")]
    pub enabled: bool,
}

impl RoutingRule {
    /// Checks whether a rule matches a recipient/sender address or subject line.
    pub fn matches(&self, address: &str, subject: &str) -> bool {
        if !self.enabled || self.tokens.is_empty() {
            return false;
        }
        let target = match self.kind {
            RoutingConditionKind::SentTo | RoutingConditionKind::ReplyingTo => address,
            RoutingConditionKind::SubjectHas => subject,
        };
        let hay = target.trim().to_lowercase();
        if hay.is_empty() {
            return false;
        }
        self.tokens.iter().any(|tok| match_token(tok, &hay))
    }
}

fn match_token(pattern: &str, hay_lower: &str) -> bool {
    let p = pattern.trim().to_lowercase();
    if p.is_empty() {
        return false;
    }
    if let Some(suffix) = p.strip_prefix('*') { hay_lower.ends_with(suffix) || hay_lower.contains(suffix) } else { hay_lower.contains(&p) }
}

/// Evaluates routing rules top-to-bottom for a test address (or incoming message).
pub fn evaluate_routing<'a>(rules: &'a [RoutingRule], address: &str, subject: &str) -> Option<(usize, &'a RoutingRule)> {
    rules.iter().enumerate().find(|(_, r)| r.matches(address, subject))
}

#[derive(Clone, Debug)]
pub struct RoutingBuilder {
    pub kind: RoutingConditionKind,
    pub tokens: Vec<String>,
    pub token_input: rune::TextEdit,
    pub identity_idx: usize,
    pub sig_idx: usize,
    pub open_menu: Option<RoutingMenu>,
    pub error: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoutingMenu {
    Kind,
    Identity,
    Signature,
}

impl Default for RoutingBuilder {
    fn default() -> Self {
        Self {
            kind: RoutingConditionKind::ReplyingTo,
            tokens: Vec::new(),
            token_input: rune::TextEdit::new(""),
            identity_idx: 0,
            sig_idx: 0,
            open_menu: None,
            error: None,
        }
    }
}

impl RoutingBuilder {
    pub fn push_current_token(&mut self) {
        let t = self.token_input.text.trim().to_owned();
        if !t.is_empty() && !self.tokens.iter().any(|x| x.eq_ignore_ascii_case(&t)) {
            self.tokens.push(t);
            self.token_input = rune::TextEdit::new("");
            self.error = None;
        }
    }

    pub fn build(&self, id: String, identity_email: String, signature_name: String) -> Result<RoutingRule, String> {
        let mut tokens = self.tokens.clone();
        let pending = self.token_input.text.trim().to_owned();
        if !pending.is_empty() && !tokens.iter().any(|x| x.eq_ignore_ascii_case(&pending)) {
            tokens.push(pending);
        }
        if tokens.is_empty() {
            return Err("Add a domain, address, or keyword to match.".into());
        }
        if identity_email.trim().is_empty() {
            return Err("Pick a sending identity.".into());
        }
        Ok(RoutingRule { id, kind: self.kind, tokens, identity_email, signature_name, hits_30d: 0, enabled: true })
    }
}

// ───────────────────────────── signatures ─────────────────────────────

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignatureScope {
    #[default]
    NewAndReplies,
    RepliesOnly,
}

impl SignatureScope {
    pub const ALL: [SignatureScope; 2] = [Self::NewAndReplies, Self::RepliesOnly];

    pub const fn label(self) -> &'static str {
        match self {
            Self::NewAndReplies => "New & replies",
            Self::RepliesOnly => "Replies only",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SignatureMode {
    Markdown,
    #[default]
    Split,
    Preview,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignatureDoc {
    pub id: String,
    pub name: String,
    pub account_email: String,
    pub body: String,
    #[serde(default)]
    pub scope: SignatureScope,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub updated_at: Option<i64>,
}

// ───────────────────────────── appearance ─────────────────────────────

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReadingFont {
    #[default]
    Inter,
    Newsreader,
}

impl ReadingFont {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Inter => "Inter",
            Self::Newsreader => "Newsreader",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppIcon {
    #[default]
    DarkNib,
    LightPaper,
    Pixel,
}

impl AppIcon {
    pub const fn is_plus(self) -> bool {
        !matches!(self, Self::DarkNib)
    }
}

/// Minimum UI text scale percentage (Settings > Appearance > Text size, `⌘−`).
pub const TEXT_SCALE_MIN: u16 = 90;
/// Maximum UI text scale percentage (Settings > Appearance > Text size, `⌘+`).
pub const TEXT_SCALE_MAX: u16 = 150;
/// Default UI text scale percentage (`⌘0`).
pub const TEXT_SCALE_DEFAULT: u16 = 100;
/// Step per `⌘+` / `⌘−` keypress or slider tick (10 %).
pub const TEXT_SCALE_STEP: u16 = 10;

/// Clamps a requested UI text scale percentage to `90..=150`.
pub const fn clamp_text_scale(pct: u16) -> u16 {
    if pct < TEXT_SCALE_MIN {
        TEXT_SCALE_MIN
    } else if pct > TEXT_SCALE_MAX {
        TEXT_SCALE_MAX
    } else {
        pct
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppearancePrefs {
    // Theme and density aren't here: they're `AppState::appearance` (H, `pref.appearance`) and
    // `InboxExtra::density` (A, `pref.density`), the one source each.
    #[serde(default = "default_preview_lines")]
    pub preview_lines: u8,
    #[serde(default = "default_font_size")]
    pub font_size: u8,
    #[serde(default = "default_text_scale")]
    pub text_scale: u16,
    #[serde(default)]
    pub reading_font: ReadingFont,
    #[serde(default)]
    pub app_icon: AppIcon,
}

fn default_preview_lines() -> u8 {
    1
}

fn default_font_size() -> u8 {
    14
}

fn default_text_scale() -> u16 {
    TEXT_SCALE_DEFAULT
}

impl AppearancePrefs {
    /// Clamped text-size scale factor (`0.90..=1.50`).
    pub fn text_scale_factor(&self) -> f32 {
        f32::from(clamp_text_scale(self.text_scale)) / 100.0
    }
}

impl Default for AppearancePrefs {
    fn default() -> Self {
        Self {
            preview_lines: 1,
            font_size: 14,
            text_scale: TEXT_SCALE_DEFAULT,
            reading_font: ReadingFont::Inter,
            app_icon: AppIcon::DarkNib,
        }
    }
}

// ───────────────────────────── privacy & sending ─────────────────────────────

/// Valid Undo Send window choices (lead decision #2: default 10 s).
pub const UNDO_WINDOW_OPTIONS: [u16; 5] = crate::compose::UNDO_SEND_CHOICES;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrivacyPrefs {
    #[serde(default = "yes")]
    pub block_remote_images: bool,
    #[serde(default = "yes")]
    pub strip_trackers: bool,
    /// On-device AI summaries via Apple FoundationModels (lead decision #1: on by default).
    #[serde(default = "yes")]
    pub ai_summaries: bool,
    /// Keep local index synced in background (Settings -> Accounts).
    #[serde(default = "yes")]
    pub background_sync: bool,
}

fn default_undo_secs() -> i64 {
    crate::compose::UNDO_SECS
}

impl Default for PrivacyPrefs {
    fn default() -> Self {
        Self { block_remote_images: true, strip_trackers: true, ai_summaries: true, background_sync: true }
    }
}

/// All persisted preferences held on `AppState` (synced via vault `setting.*` and exported in
/// `penmail.json` with zero secrets).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Prefs {
    #[serde(default)]
    pub appearance: AppearancePrefs,
    #[serde(default)]
    pub privacy: PrivacyPrefs,
    #[serde(default)]
    pub routing_rules: Vec<RoutingRule>,
    #[serde(default)]
    pub default_identity: Option<String>,
    #[serde(default = "yes")]
    pub warn_identity_mismatch: bool,
    #[serde(default)]
    pub signatures: Vec<SignatureDoc>,
    #[serde(default = "yes")]
    pub sig_delimiter: bool,
    #[serde(default = "yes")]
    pub sig_above_quote: bool,
    #[serde(default)]
    pub account_prefs: BTreeMap<String, AccountPrefs>,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            appearance: AppearancePrefs::default(),
            privacy: PrivacyPrefs::default(),
            routing_rules: Vec::new(),
            default_identity: None,
            warn_identity_mismatch: true,
            signatures: Vec::new(),
            sig_delimiter: true,
            sig_above_quote: true,
            account_prefs: BTreeMap::new(),
        }
    }
}

impl Prefs {
    pub fn account_prefs(&self, key: &str) -> AccountPrefs {
        self.account_prefs.get(key).cloned().unwrap_or_default()
    }

    pub fn account_prefs_mut(&mut self, key: &str) -> &mut AccountPrefs {
        self.account_prefs.entry(key.to_owned()).or_default()
    }
}

/// Vault setting keys (stored in `kv` under `setting.<name>` and synced end-to-end encrypted).
pub mod setting_keys {
    pub const APPEARANCE: &str = "appearance";
    pub const PRIVACY: &str = "privacy";
    pub const KEYMAP: &str = "keymap";
    pub const ROUTING_RULES: &str = "routing_rules";
    pub const DEFAULT_IDENTITY: &str = "default_identity";
    pub const WARN_MISMATCH: &str = "warn_identity_mismatch";
    pub const SIGNATURES: &str = "signatures";
    pub const SIG_OPTIONS: &str = "sig_options";
    pub const ACCOUNT_PREFS: &str = "account_prefs";
}

// ───────────────────────────── portable penmail.json ─────────────────────────────

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortablePrivacy {
    #[serde(rename = "blockRemoteImages", default = "yes")]
    pub block_remote_images: bool,
    #[serde(rename = "stripTrackers", default = "yes")]
    pub strip_trackers: bool,
    #[serde(rename = "readReceipts", default = "never_str")]
    pub read_receipts: String,
    #[serde(rename = "undoSendSeconds", default = "default_undo_secs")]
    pub undo_send_secs: i64,
    #[serde(rename = "aiSummaries", default = "yes")]
    pub ai_summaries: bool,
}

fn system_str() -> String {
    "system".into()
}

fn standard_str() -> String {
    "standard".into()
}

/// The settings that live outside [`Prefs`] on `AppState`, carried through `penmail.json`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PortableCore {
    pub appearance: crate::theme::Appearance,
    pub density: crate::inbox_view::Density,
    pub undo_send_secs: u16,
}

impl PortableCore {
    pub fn of(s: &crate::state::AppState) -> Self {
        Self { appearance: s.appearance, density: s.inbox.density, undo_send_secs: s.undo_send_secs }
    }
}

fn never_str() -> String {
    "never".into()
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortableRouting {
    #[serde(default)]
    pub rules: Vec<RoutingRule>,
    #[serde(rename = "defaultIdentity", default)]
    pub default_identity: Option<String>,
    #[serde(rename = "warnOnMismatch", default = "yes")]
    pub warn_identity_mismatch: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortableSignatures {
    #[serde(default)]
    pub items: Vec<SignatureDoc>,
    #[serde(rename = "rfc3676Delimiter", default = "yes")]
    pub rfc3676_delimiter: bool,
    #[serde(rename = "aboveQuotedText", default = "yes")]
    pub above_quoted_text: bool,
}

/// Non-secret mailbox connection metadata exported in `penmail.json`.
/// Never contains passwords, OAuth tokens, or API keys.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortableMailbox {
    pub provider: ProviderKind,
    pub address: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imap_host: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imap_port: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imap_security: Option<pm_core::Security>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smtp_host: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smtp_port: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smtp_security: Option<pm_core::Security>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
}

impl PortableMailbox {
    pub fn from_account(a: &Account) -> Self {
        let im = a.imap.as_ref();
        Self {
            provider: a.provider,
            address: a.email.clone(),
            display_name: a.display_name.clone(),
            aliases: a.aliases.clone(),
            imap_host: im.map(|s| s.imap.host.clone()),
            imap_port: im.map(|s| s.imap.port),
            imap_security: im.map(|s| s.imap.security),
            smtp_host: im.map(|s| s.smtp.host.clone()),
            smtp_port: im.map(|s| s.smtp.port),
            smtp_security: im.map(|s| s.smtp.security),
            username: im.map(|s| s.username.clone()),
        }
    }

    pub fn to_imap_settings(&self) -> Option<pm_core::ImapSettings> {
        if self.provider != ProviderKind::Imap {
            return None;
        }
        let mut s = pm_core::ImapSettings::guess(&self.address)?;
        if let Some(h) = &self.imap_host
            && !h.trim().is_empty()
        {
            s.imap.host = h.trim().to_owned();
        }
        if let Some(p) = self.imap_port {
            s.imap.port = p;
        }
        if let Some(sec) = self.imap_security {
            s.imap.security = sec;
        }
        if let Some(h) = &self.smtp_host
            && !h.trim().is_empty()
        {
            s.smtp.host = h.trim().to_owned();
        }
        if let Some(p) = self.smtp_port {
            s.smtp.port = p;
        }
        if let Some(sec) = self.smtp_security {
            s.smtp.security = sec;
        }
        if let Some(u) = &self.username
            && !u.trim().is_empty()
        {
            s.username = u.trim().to_owned();
        }
        Some(s)
    }
}

/// Plain-JSON settings export/import (`penmail.json`). Never contains passwords, OAuth tokens,
/// API keys, or local developer endpoints.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortableConfig {
    pub version: u32,
    /// "dark" | "light" | "system" (`pref.appearance`).
    #[serde(default = "system_str")]
    pub theme: String,
    /// "standard" | "compact" (`pref.density`).
    #[serde(default = "standard_str")]
    pub density: String,
    #[serde(default)]
    pub appearance: AppearancePrefs,
    pub privacy: PortablePrivacy,
    #[serde(default)]
    pub keymap: SavedKeymap,
    #[serde(default)]
    pub routing: PortableRouting,
    #[serde(default)]
    pub signatures: PortableSignatures,
    #[serde(default)]
    pub accounts: BTreeMap<String, AccountPrefs>,
    /// Optional non-secret mailbox server settings so a new Mac can prefill reconnect forms.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mailboxes: Vec<PortableMailbox>,
}

impl PortableConfig {
    pub fn from_prefs(prefs: &Prefs, keymap: &Keymap, core: PortableCore) -> Self {
        Self {
            version: 1,
            theme: core.appearance.as_str().into(),
            density: core.density.as_str().into(),
            appearance: prefs.appearance.clone(),
            privacy: PortablePrivacy {
                block_remote_images: prefs.privacy.block_remote_images,
                strip_trackers: prefs.privacy.strip_trackers,
                read_receipts: "never".into(),
                undo_send_secs: i64::from(core.undo_send_secs),
                ai_summaries: prefs.privacy.ai_summaries,
            },
            keymap: keymap.to_saved(),
            routing: PortableRouting {
                rules: prefs.routing_rules.clone(),
                default_identity: prefs.default_identity.clone(),
                warn_identity_mismatch: prefs.warn_identity_mismatch,
            },
            signatures: PortableSignatures {
                items: prefs.signatures.clone(),
                rfc3676_delimiter: prefs.sig_delimiter,
                above_quoted_text: prefs.sig_above_quote,
            },
            accounts: prefs.account_prefs.clone(),
            mailboxes: Vec::new(),
        }
    }

    /// Attaches non-secret mailbox connection metadata from `accounts` for export.
    pub fn with_accounts(mut self, accounts: &[Account]) -> Self {
        self.mailboxes = accounts.iter().map(PortableMailbox::from_account).collect();
        self
    }

    pub fn to_pretty_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_else(|_| "{}".into())
    }

    /// Compact summary lines for the Settings -> Privacy code preview box (no secrets, no API).
    pub fn preview_json(&self) -> Vec<String> {
        let undo = self.privacy.undo_send_secs;
        let theme = self.theme.as_str();
        let text_scale = clamp_text_scale(self.appearance.text_scale);
        let preset = self.keymap.preset.name().to_lowercase();
        let sigs = self.signatures.items.len();
        let rules = self.routing.rules.len();
        vec![
            "{".into(),
            format!("  \"version\": {},", self.version),
            format!("  \"theme\": \"{theme}\", \"textScale\": {text_scale},"),
            "  \"privacy\": {".into(),
            format!("    \"blockRemoteImages\": {},", self.privacy.block_remote_images),
            format!("    \"stripTrackers\": {},", self.privacy.strip_trackers),
            "    \"readReceipts\": \"never\",".into(),
            format!("    \"undoSendSeconds\": {undo},"),
            format!("    \"aiSummaries\": {}", self.privacy.ai_summaries),
            "  },".into(),
            format!("  \"keymap\": {{ \"preset\": \"{preset}\" }},"),
            format!("  \"signatures\": {sigs}, \"routingRules\": {rules}"),
            "}".into(),
        ]
    }

    /// Applies the file to `prefs`/`keymap` and returns the core settings it carries.
    pub fn apply_into(self, prefs: &mut Prefs, keymap: &mut Keymap) -> PortableCore {
        prefs.appearance = self.appearance;
        prefs.privacy.block_remote_images = self.privacy.block_remote_images;
        prefs.privacy.strip_trackers = self.privacy.strip_trackers;
        prefs.privacy.ai_summaries = self.privacy.ai_summaries;
        prefs.routing_rules = self.routing.rules;
        prefs.default_identity = self.routing.default_identity;
        prefs.warn_identity_mismatch = self.routing.warn_identity_mismatch;
        prefs.signatures = self.signatures.items;
        prefs.sig_delimiter = self.signatures.rfc3676_delimiter;
        prefs.sig_above_quote = self.signatures.above_quoted_text;
        prefs.account_prefs = self.accounts;
        *keymap = Keymap::from_saved(&self.keymap);
        PortableCore {
            appearance: crate::theme::Appearance::parse(&self.theme).unwrap_or_default(),
            density: crate::inbox_view::Density::parse(&self.density),
            undo_send_secs: crate::compose::parse_undo_secs(Some(&self.privacy.undo_send_secs.to_string())),
        }
    }
}

// ───────────────────────────── rules & devices ─────────────────────────────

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

/// Live progress and undo tracking for Rules -> "Apply to existing mail" (Plus).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ApplyRulesState {
    pub running: bool,
    pub scanned: usize,
    pub total: usize,
    pub matched: usize,
    /// Op log IDs written by the run, so Undo reverts every action cleanly.
    pub undo_ops: Vec<i64>,
    pub done_message: Option<String>,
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

/// A device signed out within the last 30 days (Settings -> Devices).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedOutDevice {
    pub id: String,
    pub name: String,
    pub model: Option<String>,
    pub os: Option<String>,
    pub app_version: Option<String>,
    /// Human-readable date label ("Signed out Nov 21") or RFC 3339 timestamp.
    pub signed_out_at: String,
    /// Unix timestamp for 30-day retention pruning.
    #[serde(default)]
    pub revoked_unix: i64,
}

/// Filter tabs on Settings -> Keyboard.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum KeyFilter {
    #[default]
    All,
    Triage,
    Navigation,
    Compose,
    Conflicts,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DetailMenu {
    Signature,
    ReplyRule,
    SyncWindow,
}

/// What Settings loaded from the store and cloud.
#[derive(Clone, Debug, Default)]
pub struct Loaded {
    pub devices: Option<Vec<Device>>,
    pub signed_out_devices: Vec<SignedOutDevice>,
    pub devices_error: Option<String>,
    pub rules: Vec<RuleRow>,
    /// When the provider rules were last checked (unix seconds).
    pub rules_checked: Option<i64>,
    pub rules_busy: bool,
    pub account_stats: HashMap<AccountId, AccountStats>,
    pub identities: HashMap<AccountId, Vec<Identity>>,
    pub storage: pm_store::StorageStats,
    pub storage_compacting: bool,
    pub apply_rules: ApplyRulesState,
    /// Gmail accounts connected without `gmail.settings.basic` (rules run on device until granted).
    pub gmail_rules_needs_scope: Vec<AccountId>,
}

#[derive(Clone, Debug)]
pub struct Settings {
    pub section: Section,
    /// Active mailbox when `section == Section::AccountDetail`.
    pub detail_account: Option<AccountId>,
    /// Topbar `Filter settings (⌘F)` query.
    pub search: rune::TextEdit,
    pub loaded: Loaded,
    pub filter: RuleFilter,
    pub form: Option<RuleForm>,
    /// A device asked to be signed out (confirm).
    pub confirm_remove: Option<String>,
    /// A mailbox asked to be removed (confirm modal).
    pub confirm_remove_account: Option<AccountId>,
    /// Gmail remove-account modal: also revoke Penmail's grant in Google Account (off by default).
    pub confirm_remove_revoke_google: bool,
    /// Pentelic account deletion confirmation modal.
    pub confirm_delete_account: bool,
    /// Inline hue swatch picker open for a mailbox row in Settings -> Accounts.
    pub hue_picker_for: Option<AccountId>,
    /// Account currently being dragged to reorder: `(account_id, accumulated_dy)`.
    pub dragging_account: Option<(AccountId, f32)>,
    // Account detail inline controls.
    pub detail_name: rune::TextEdit,
    pub detail_adding_alias: bool,
    pub detail_alias_email: rune::TextEdit,
    pub detail_alias_name: rune::TextEdit,
    pub detail_alias_error: Option<String>,
    pub detail_menu: Option<DetailMenu>,
    pub detail_admin_url_copied: bool,
    // Identities & routing controls.
    pub routing_builder_open: bool,
    pub routing_builder: RoutingBuilder,
    pub routing_test_open: bool,
    pub routing_test_input: rune::TextEdit,
    pub routing_default_menu: bool,
    // Signatures editor controls.
    pub sig_selected: Option<String>,
    pub sig_mode: SignatureMode,
    pub sig_body: rune::TextEdit,
    pub sig_name: rune::TextEdit,
    pub sig_scope_menu: bool,
    pub sig_adding: bool,
    // Keyboard remapper controls.
    pub kb_filter: KeyFilter,
    pub kb_recording: Option<Command>,
    // Privacy copy feedback.
    pub json_copied: bool,
}

impl Settings {
    pub fn new(section: Section) -> Self {
        Self {
            section,
            detail_account: None,
            search: rune::TextEdit::new(""),
            loaded: Loaded::default(),
            filter: RuleFilter::All,
            form: None,
            confirm_remove: None,
            confirm_remove_account: None,
            confirm_remove_revoke_google: false,
            confirm_delete_account: false,
            hue_picker_for: None,
            dragging_account: None,
            detail_name: rune::TextEdit::new(""),
            detail_adding_alias: false,
            detail_alias_email: rune::TextEdit::new(""),
            detail_alias_name: rune::TextEdit::new(""),
            detail_alias_error: None,
            detail_menu: None,
            detail_admin_url_copied: false,
            routing_builder_open: false,
            routing_builder: RoutingBuilder::default(),
            routing_test_open: false,
            routing_test_input: rune::TextEdit::new(""),
            routing_default_menu: false,
            sig_selected: None,
            sig_mode: SignatureMode::Split,
            sig_body: rune::TextEdit::new("").with_return_inserts_newline(true),
            sig_name: rune::TextEdit::new(""),
            sig_scope_menu: false,
            sig_adding: false,
            kb_filter: KeyFilter::All,
            kb_recording: None,
            json_copied: false,
        }
    }

    pub fn select_signature(&mut self, sig: &SignatureDoc) {
        self.sig_selected = Some(sig.id.clone());
        self.sig_name = rune::TextEdit::new(sig.name.clone());
        self.sig_body = rune::TextEdit::new(sig.body.clone()).with_return_inserts_newline(true);
        self.sig_scope_menu = false;
        self.sig_adding = false;
    }

    pub fn open_detail(&mut self, account: &Account) {
        self.section = Section::AccountDetail;
        self.detail_account = Some(account.id.clone());
        self.detail_name = rune::TextEdit::new(account.display_name.clone().unwrap_or_else(|| account.label().to_owned()));
        self.detail_adding_alias = false;
        self.detail_alias_email = rune::TextEdit::new("");
        self.detail_alias_name = rune::TextEdit::new("");
        self.detail_alias_error = None;
        self.detail_menu = None;
        self.detail_admin_url_copied = false;
        self.hue_picker_for = None;
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::keys::{Binding, Preset};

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

    #[test]
    fn routing_rules_match_domains_and_subjects_top_to_bottom() {
        let rules = vec![
            RoutingRule {
                id: "1".into(),
                kind: RoutingConditionKind::SentTo,
                tokens: vec!["*@fernhill.example".into()],
                identity_email: "support@fernhill.example".into(),
                signature_name: "Fernhill Support".into(),
                hits_30d: 142,
                enabled: true,
            },
            RoutingRule {
                id: "2".into(),
                kind: RoutingConditionKind::SubjectHas,
                tokens: vec!["Invoice".into(), "Receipt".into()],
                identity_email: "billing@northwind.example".into(),
                signature_name: "Northwind Billing".into(),
                hits_30d: 29,
                enabled: true,
            },
            RoutingRule {
                id: "3".into(),
                kind: RoutingConditionKind::SentTo,
                tokens: vec!["*@harbor.example".into()],
                identity_email: "hello@harbor.example".into(),
                signature_name: "Penmail OSS".into(),
                hits_30d: 64,
                enabled: false,
            },
        ];
        assert_eq!(evaluate_routing(&rules, "mira@fernhill.example", "Hello").map(|(i, _)| i), Some(0));
        assert_eq!(evaluate_routing(&rules, "someone@other.example", "October invoice #42").map(|(i, _)| i), Some(1));
        assert_eq!(evaluate_routing(&rules, "team@harbor.example", "Hi"), None, "disabled rule skipped");
    }

    #[test]
    fn portable_config_round_trips_without_secrets() {
        let mut prefs = Prefs::default();
        prefs.appearance.font_size = 15;
        prefs.appearance.reading_font = ReadingFont::Newsreader;
        prefs.privacy.ai_summaries = false;
        let core =
            PortableCore { appearance: crate::theme::Appearance::Light, density: crate::inbox_view::Density::Compact, undo_send_secs: 20 };
        let mut km = Keymap::for_preset(Preset::Gmail);
        km.rebind(Command::Archive, Binding::plain('y'));

        let exported = PortableConfig::from_prefs(&prefs, &km, core);
        let json = exported.to_pretty_json();
        assert!(!json.contains("password") && !json.contains("token") && !json.contains("webhooks"));
        assert!(json.contains("\"undoSendSeconds\": 20"));
        assert!(json.contains("\"aiSummaries\": false"));

        let parsed: PortableConfig = serde_json::from_str(&json).unwrap();
        let mut prefs2 = Prefs::default();
        let mut km2 = Keymap::default();
        let core2 = parsed.apply_into(&mut prefs2, &mut km2);
        assert_eq!(core2, core);
        assert_eq!(prefs2.appearance.font_size, 15);
        assert!(!prefs2.privacy.ai_summaries);
        assert_eq!(km2.preset(), Preset::Gmail);
        assert_eq!(km2.bindings_for(Command::Archive), vec![Binding::plain('y')]);

        // Export with non-secret mailboxes round-trips without secrets and preserves server info.
        let sample_accounts = vec![
            Account {
                id: AccountId::new("a1"),
                provider: ProviderKind::Imap,
                email: "me@alexrivera.example".into(),
                display_name: Some("Alex Personal".into()),
                color: 6,
                imap: Some(pm_core::ImapSettings {
                    imap: pm_core::Endpoint::new("imap.fastmail.com", 993, pm_core::Security::Tls),
                    smtp: pm_core::Endpoint::new("smtp.fastmail.com", 465, pm_core::Security::Tls),
                    username: "me@alexrivera.example".into(),
                }),
                aliases: vec![],
                parent: None,
                send_mode: pm_core::SendMode::Unknown,
            },
            Account {
                id: AccountId::new("a2"),
                provider: ProviderKind::Resend,
                email: "hello@harbor.example".into(),
                display_name: Some("Harbor".into()),
                color: 4,
                imap: None,
                aliases: vec!["alerts@harbor.example".into()],
                parent: None,
                send_mode: pm_core::SendMode::Unknown,
            },
        ];
        let with_mb = PortableConfig::from_prefs(&prefs, &km, core).with_accounts(&sample_accounts);
        let mb_json = with_mb.to_pretty_json();
        assert!(!mb_json.contains("password") && !mb_json.contains("token") && !mb_json.contains("api_key"));
        assert!(mb_json.contains("\"imap.fastmail.com\""));
        let parsed_mb: PortableConfig = serde_json::from_str(&mb_json).unwrap();
        assert_eq!(parsed_mb.mailboxes.len(), 2);
        assert_eq!(parsed_mb.mailboxes[0].imap_port, Some(993));
        assert_eq!(parsed_mb.mailboxes[1].aliases, vec!["alerts@harbor.example"]);
    }

    #[test]
    fn settings_filter_finds_sections_and_items() {
        let hits = filter_hits("undo");
        assert!(hits.iter().any(|(s, _)| *s == Section::Privacy));
        let hits = filter_hits("superhuman");
        assert!(hits.iter().any(|(s, _)| *s == Section::Keyboard));
        let hits = filter_hits("newsreader");
        assert!(hits.iter().any(|(s, _)| *s == Section::Appearance));
        assert_eq!(format_count(40_568), "40,568");
        assert_eq!(format_bytes(412 * 1024 * 1024), "412 MB");
    }
}
