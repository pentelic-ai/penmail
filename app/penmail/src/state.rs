//! The app's state: which screen shows, what the inbox lists, and the forms.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::SystemTime;

use pm_cloud::{Me, SignIn};
use pm_core::{Account, AccountId, Endpoint, ImapSettings, MailboxRole, MessageId, Security};
use pm_store::{ListFilter, ListItem};
use rune::TextEdit;

use crate::compose::{Compose, FromChoice, Outcome, Pending};

/// Grace period (seconds) after the Penmail window regains focus before showing the
/// browser sign-in abandonment prompt.
pub const OAUTH_FOCUS_GRACE_SECS: f64 = 2.0;
/// Fallback delay (seconds) before showing the abandonment prompt if focus never bounced.
pub const OAUTH_ABANDON_FALLBACK_SECS: f64 = 45.0;
/// Muted status note shown after a browser sign-in attempt times out.
pub const OAUTH_TIMED_OUT_NOTE: &str = "Sign-in timed out. Try again.";
/// Friendly status note shown when the user cancels in Microsoft's browser page.
pub const OAUTH_CANCELLED_NOTE: &str = "You cancelled in Microsoft.";
/// Friendly status note shown when the user cancels in Google's browser page.
pub const GOOGLE_OAUTH_CANCELLED_NOTE: &str = "You cancelled in Google.";

/// Prompt shown when Google requires explicit consent (`prompt=consent`), e.g. missing
/// `refresh_token` ("Continue") or missing `gmail.modify` scope ("Try again").
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OAuthConsentNeeded {
    pub message: String,
    pub action_label: &'static str,
    pub is_error: bool,
}

/// Discrete relative-time bucket rendered by [`AppState::last_sync_label`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SyncLabelBucket {
    Never,
    JustNow,
    Minutes(u64),
    Hours(u64),
}

impl SyncLabelBucket {
    pub(crate) fn from_ago_secs(ago: Option<u64>) -> Self {
        match ago {
            None => Self::Never,
            Some(0..=59) => Self::JustNow,
            Some(n) if n < 3600 => Self::Minutes(n / 60),
            Some(n) => Self::Hours(n / 3600),
        }
    }

    pub(crate) fn between_unix(last_unix: Option<i64>, now_unix: i64) -> Self {
        let ago = last_unix.map(|prev| now_unix.saturating_sub(prev).max(0) as u64);
        Self::from_ago_secs(ago)
    }

    pub(crate) fn label(self) -> String {
        match self {
            Self::Never => "not synced yet".into(),
            Self::JustNow => "synced just now".into(),
            Self::Minutes(m) => format!("synced {m}m ago"),
            Self::Hours(h) => format!("synced {h}h ago"),
        }
    }
}

static NEXT_OAUTH_SEQ: AtomicU64 = AtomicU64::new(1);

/// Allocates a process-wide monotonic id for a browser sign-in attempt so stale callbacks
/// or results from a cancelled attempt never match a newer attempt across form resets.
pub fn next_oauth_seq() -> u64 {
    NEXT_OAUTH_SEQ.fetch_add(1, Ordering::Relaxed)
}

/// Which full-window screen shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Before the worker has looked for a stored session.
    Loading,
    Welcome,
    /// The browser is open on pentelic.ai/sign-in.
    Waiting,
    Inbox,
}

/// A sheet over the inbox.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sheet {
    AddAccount,
    /// The "Move to…" folder picker for the selected message.
    Move,
    /// The snooze picker for the selected message.
    Snooze,
}

/// One step `z` can take back.
#[derive(Clone, Debug)]
pub enum Undo {
    /// A mail action in the op log.
    Op { op: i64, what: &'static str },
    /// A mail action queued on the worker writer thread, awaiting its op id.
    PendingOp { token: u64, what: &'static str },
    /// A batch of mail actions in the op log (bulk select or merged conversation).
    BatchOps { ops: Vec<i64>, what: String },
    /// A batch of mail actions queued on the worker writer thread, awaiting op ids.
    PendingBatch { token: u64, what: String },
    /// A snooze (undo wakes it).
    Snooze { message: MessageId },
    /// A batch snooze (undo wakes all).
    BatchSnooze { messages: Vec<MessageId> },
    /// Sample data (headless): the item as it was, and where.
    Sample { index: usize, item: Box<ListItem>, what: &'static str },
    /// Sample data batch (headless): multiple items modified or removed together.
    BatchSample { items: Vec<(usize, ListItem)>, what: String, moved: bool },
}

/// The provider tiles on the add-account sheet and onboarding picker.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderChoice {
    Microsoft,
    ICloud,
    Fastmail,
    Resend,
    Proton,
    Yahoo,
    Zoho,
    OtherImap,
    Gmail,
}

impl ProviderChoice {
    pub const ALL: [ProviderChoice; 9] = [
        ProviderChoice::Microsoft,
        ProviderChoice::ICloud,
        ProviderChoice::Fastmail,
        ProviderChoice::Resend,
        ProviderChoice::Proton,
        ProviderChoice::Yahoo,
        ProviderChoice::Zoho,
        ProviderChoice::OtherImap,
        ProviderChoice::Gmail,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Microsoft => "Microsoft 365 / Outlook",
            Self::ICloud => "iCloud Mail",
            Self::Fastmail => "Fastmail",
            Self::Resend => "Resend Inboxes",
            Self::Proton => "Proton (Bridge)",
            Self::Yahoo => "Yahoo",
            Self::Zoho => "Zoho",
            Self::OtherImap => "Other IMAP / SMTP",
            Self::Gmail => "Gmail / Google Workspace",
        }
    }

    pub fn protocol(self) -> &'static str {
        match self {
            Self::Microsoft => "Sign in · Microsoft Graph",
            Self::ICloud => "App password · IMAP",
            Self::Fastmail => "App password · IMAP",
            Self::Resend => "API key · Resend Receiving",
            Self::Proton => "Local bridge · IMAP",
            Self::Yahoo => "App password · IMAP",
            Self::Zoho => "App password · IMAP / SMTP",
            Self::OtherImap => "Manual · Custom server",
            Self::Gmail => "Coming soon · after Google's review",
        }
    }

    /// Everything but Gmail works in this build.
    pub fn available(self) -> bool {
        !matches!(self, Self::Gmail)
    }

    pub fn default_servers(self) -> Option<(Endpoint, Endpoint)> {
        match self {
            Self::ICloud => {
                Some((Endpoint::new("imap.mail.me.com", 993, Security::Tls), Endpoint::new("smtp.mail.me.com", 587, Security::StartTls)))
            }
            Self::Fastmail => {
                Some((Endpoint::new("imap.fastmail.com", 993, Security::Tls), Endpoint::new("smtp.fastmail.com", 465, Security::Tls)))
            }
            Self::Proton => {
                Some((Endpoint::new("127.0.0.1", 1143, Security::StartTls), Endpoint::new("127.0.0.1", 1025, Security::StartTls)))
            }
            Self::Yahoo => {
                Some((Endpoint::new("imap.mail.yahoo.com", 993, Security::Tls), Endpoint::new("smtp.mail.yahoo.com", 465, Security::Tls)))
            }
            Self::Zoho => Some((Endpoint::new("imap.zoho.com", 993, Security::Tls), Endpoint::new("smtp.zoho.com", 465, Security::Tls))),
            _ => None,
        }
    }

    pub fn password_hint(self) -> &'static str {
        match self {
            Self::ICloud => "Make one at account.apple.com › Sign-In and Security › App-Specific Passwords",
            Self::Fastmail => "Generate an IMAP app password under Fastmail Settings › Privacy & Security",
            Self::Proton => "Copy the mailbox password from Proton Mail Bridge on this Mac",
            Self::Yahoo => "Generate an app password under Yahoo Account Security › App password",
            Self::Zoho => "Generate an application-specific password under Zoho Accounts › Security",
            _ => "Use an app password if your provider offers one",
        }
    }
}

/// Whether the IMAP log card is displaying autodiscovery or a credentialed connection test.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LogMode {
    #[default]
    Discover,
    Test,
}

/// Live state for IMAP autodiscovery and "Test connection" (`onboarding-04`).
#[derive(Clone, Debug, Default)]
pub struct ImapDiscoverState {
    pub for_email: String,
    pub pending_email: String,
    pub pending_since: Option<f64>,
    pub seq: u64,
    pub running: bool,
    pub mode: LogMode,
    pub mx_hint: Option<String>,
    pub provider_name: Option<String>,
    pub steps: Vec<pm_sync::discover::Step>,
    pub tls_verified: bool,
    pub test_ok: bool,
    pub elapsed_ms: Option<u64>,
    pub manual_override: bool,
}

/// One toggleable receiving/sending address on a verified Resend domain (`onboarding-05`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResendAddress {
    pub email: String,
    pub note: String,
    pub hue: u8,
    pub enabled: bool,
}

/// One Resend domain card with its verification status, addresses, and DNS records.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResendDomainCard {
    pub domain: pm_sync::resend::Domain,
    pub addresses: Vec<ResendAddress>,
    pub checking_dns: bool,
    pub show_records: bool,
    pub dns_error: Option<String>,
}

/// Live state for Resend domain listing, address toggles, and DNS checks (`onboarding-05`).
#[derive(Clone, Debug, Default)]
pub struct ResendSetupState {
    /// SHA-256 fingerprint of the API key currently fetched (never holds the raw key).
    pub fetched_key_hash: Option<[u8; 32]>,
    pub pending_key_hash: Option<[u8; 32]>,
    pub pending_since: Option<f64>,
    pub seq: u64,
    pub loading: bool,
    pub verified: bool,
    pub permissions_hint: Option<String>,
    pub synced_label: Option<String>,
    pub domains: Vec<ResendDomainCard>,
    pub error: Option<String>,
    pub adding_for: Option<String>,
    pub new_addr: TextEdit,
}

impl ResendSetupState {
    /// Total number of addresses listed across all domains.
    pub fn total_addresses(&self) -> usize {
        self.domains.iter().map(|d| d.addresses.len()).sum()
    }

    /// Enabled inbound/sending addresses across verified domains, in display order.
    pub fn enabled_addresses(&self) -> Vec<String> {
        self.domains
            .iter()
            .filter(|d| d.domain.is_verified())
            .flat_map(|d| d.addresses.iter().filter(|a| a.enabled).map(|a| a.email.clone()))
            .collect()
    }
}

/// The add-account sheet.
#[derive(Clone, Debug)]
pub struct AddAccount {
    pub choice: ProviderChoice,
    /// Past the provider tiles, on the credentials form.
    pub form: bool,
    pub email: TextEdit,
    pub password: TextEdit,
    pub imap_host: TextEdit,
    pub imap_port: TextEdit,
    pub smtp_host: TextEdit,
    pub smtp_port: TextEdit,
    pub username: TextEdit,
    pub imap_security: Option<Security>,
    pub smtp_security: Option<Security>,
    pub display_name: Option<String>,
    pub advanced: bool,
    pub busy: bool,
    pub error: Option<String>,
    /// Calm non-error note on the form (e.g. sign-in timeout or user cancelled in Microsoft).
    pub note: Option<String>,
    /// The Microsoft sign-in URL while the browser is open (to copy if it didn't open).
    pub oauth_url: Option<String>,
    /// Monotonic id of the active Microsoft browser sign-in attempt (0 when idle).
    pub oauth_seq: u64,
    /// True once the loopback received a redirect and Penmail is exchanging tokens.
    pub oauth_received: bool,
    /// UI clock when the active browser sign-in attempt started.
    pub oauth_started_at: Option<f64>,
    /// UI clock when the Penmail window regained focus while still waiting on the browser.
    pub oauth_focus_returned_at: Option<f64>,
    /// True once the grace period elapsed after returning to Penmail with no redirect.
    pub oauth_abandoned: bool,
    /// Whether the active Google browser sign-in attempt requests `prompt=consent`.
    pub oauth_consent: bool,
    /// When Google requires explicit consent before continuing ("Continue" or "Try again").
    pub oauth_consent_needed: Option<OAuthConsentNeeded>,
    /// Resend: more receiving addresses on the domain, comma-separated (legacy/reconnect seed).
    pub aliases: TextEdit,
    pub discover: ImapDiscoverState,
    pub resend: ResendSetupState,
}

impl Default for AddAccount {
    fn default() -> Self {
        Self {
            choice: ProviderChoice::Microsoft,
            form: false,
            email: TextEdit::new(""),
            password: TextEdit::new("").secure(),
            imap_host: TextEdit::new(""),
            imap_port: TextEdit::new("993"),
            smtp_host: TextEdit::new(""),
            smtp_port: TextEdit::new("465"),
            username: TextEdit::new(""),
            imap_security: None,
            smtp_security: None,
            display_name: None,
            advanced: false,
            busy: false,
            error: None,
            note: None,
            oauth_url: None,
            oauth_seq: 0,
            oauth_received: false,
            oauth_started_at: None,
            oauth_focus_returned_at: None,
            oauth_abandoned: false,
            oauth_consent: false,
            oauth_consent_needed: None,
            aliases: TextEdit::new(""),
            discover: ImapDiscoverState::default(),
            resend: ResendSetupState::default(),
        }
    }
}

impl AddAccount {
    pub fn fail(&mut self, msg: String) {
        self.busy = false;
        self.error = Some(msg);
        self.note = None;
    }

    /// Whether `seq` still matches the active Microsoft or Google browser sign-in attempt.
    pub fn is_active_oauth(&self, seq: u64) -> bool {
        seq != 0 && self.busy && matches!(self.choice, ProviderChoice::Microsoft | ProviderChoice::Gmail) && self.oauth_seq == seq
    }

    /// Starts a new browser sign-in attempt and returns its unique sequence id.
    pub fn begin_oauth(&mut self, clock: Option<f64>) -> u64 {
        let seq = next_oauth_seq();
        self.busy = true;
        self.error = None;
        self.note = None;
        self.oauth_url = None;
        self.oauth_seq = seq;
        self.oauth_received = false;
        self.oauth_started_at = clock;
        self.oauth_focus_returned_at = None;
        self.oauth_abandoned = false;
        self.oauth_consent = false;
        self.oauth_consent_needed = None;
        seq
    }

    /// Resets the browser sign-in state to idle and invalidates the active seq.
    pub fn cancel_oauth(&mut self) {
        self.busy = false;
        self.error = None;
        self.note = None;
        self.oauth_url = None;
        self.oauth_seq = 0;
        self.oauth_received = false;
        self.oauth_started_at = None;
        self.oauth_focus_returned_at = None;
        self.oauth_abandoned = false;
        self.oauth_consent = false;
        self.oauth_consent_needed = None;
    }

    /// Records the authorize URL for `seq`, ignoring stale attempts.
    pub fn apply_oauth_url(&mut self, seq: u64, url: String) -> bool {
        if !self.is_active_oauth(seq) {
            return false;
        }
        self.oauth_url = Some(url);
        true
    }

    /// Records that the loopback received a redirect for `seq` so abandonment prompts stop.
    pub fn mark_oauth_received(&mut self, seq: u64) -> bool {
        if !self.is_active_oauth(seq) {
            return false;
        }
        self.oauth_received = true;
        self.oauth_abandoned = false;
        self.oauth_focus_returned_at = None;
        true
    }

    /// Resets to idle with a calm timeout note if `seq` is still current.
    pub fn finish_oauth_timeout(&mut self, seq: u64) -> bool {
        if !self.is_active_oauth(seq) {
            return false;
        }
        self.cancel_oauth();
        self.note = Some(OAUTH_TIMED_OUT_NOTE.into());
        true
    }

    /// Resets to idle with a friendly cancellation note if `seq` is still current.
    pub fn finish_oauth_browser_cancelled(&mut self, seq: u64) -> bool {
        if !self.is_active_oauth(seq) {
            return false;
        }
        let note = if self.choice == ProviderChoice::Gmail { GOOGLE_OAUTH_CANCELLED_NOTE } else { OAUTH_CANCELLED_NOTE };
        self.cancel_oauth();
        self.note = Some(note.into());
        true
    }

    /// Resets to idle with a consent escalation prompt ("Continue" or "Try again") if `seq` is still current.
    pub fn need_oauth_consent(&mut self, seq: u64, msg: String, action_label: &'static str, is_error: bool) -> bool {
        if !self.is_active_oauth(seq) {
            return false;
        }
        self.cancel_oauth();
        self.oauth_consent_needed = Some(OAuthConsentNeeded { message: msg, action_label, is_error });
        true
    }

    /// Resets to idle with an error if `seq` is still current.
    pub fn fail_oauth(&mut self, seq: u64, msg: String) -> bool {
        if !self.is_active_oauth(seq) {
            return false;
        }
        self.cancel_oauth();
        self.error = Some(msg);
        true
    }

    /// The servers the form will use: the provider's, the person's, or a guess from the address.
    pub fn settings(&self) -> Option<ImapSettings> {
        let email = self.email.text.trim();
        if !email.contains('@') {
            return None;
        }
        let mut s = ImapSettings::guess(email)?;
        if let Some((imap, smtp)) = self.choice.default_servers() {
            s.imap = imap;
            s.smtp = smtp;
        }
        let host = self.imap_host.text.trim();
        if !host.is_empty() {
            s.imap.host = host.to_owned();
        }
        if let Ok(p) = self.imap_port.text.trim().parse::<u16>() {
            s.imap.port = p;
            s.imap.security = self.imap_security.unwrap_or(if p == 143 { Security::StartTls } else { Security::Tls });
        } else if let Some(sec) = self.imap_security {
            s.imap.security = sec;
        }
        let host = self.smtp_host.text.trim();
        if !host.is_empty() {
            s.smtp.host = host.to_owned();
        }
        if let Ok(p) = self.smtp_port.text.trim().parse::<u16>() {
            s.smtp.port = p;
            s.smtp.security = self.smtp_security.unwrap_or(if p == 465 { Security::Tls } else { Security::StartTls });
        } else if let Some(sec) = self.smtp_security {
            s.smtp.security = sec;
        }
        let user = self.username.text.trim();
        if !user.is_empty() {
            s.username = user.to_owned();
        }
        // The dev (staging) build talks plaintext to local test servers on loopback (GreenMail,
        // Dovecot); production never does. Keep STARTTLS for the Proton Bridge preset.
        if cfg!(feature = "dev") && self.choice != ProviderChoice::Proton {
            for (e, tls_port) in [(&mut s.imap, 993), (&mut s.smtp, 465)] {
                let loopback = matches!(e.host.as_str(), "127.0.0.1" | "localhost" | "::1");
                if loopback && e.port != tls_port && e.port != 143 && e.port != 587 {
                    e.security = Security::Plain;
                }
            }
        }
        Some(s)
    }

    pub fn can_submit(&self) -> bool {
        !self.busy && self.settings().is_some() && !self.password.text.is_empty()
    }

    /// Fills the server fields from the provider preset, or clears stale preset values for custom IMAP.
    pub fn prefill_servers(&mut self) {
        if let Some((imap, smtp)) = self.choice.default_servers() {
            self.imap_host = TextEdit::new(imap.host);
            self.imap_port = TextEdit::new(imap.port.to_string());
            self.imap_security = Some(imap.security);
            self.smtp_host = TextEdit::new(smtp.host);
            self.smtp_port = TextEdit::new(smtp.port.to_string());
            self.smtp_security = Some(smtp.security);
        } else {
            self.imap_host = TextEdit::new("");
            self.imap_port = TextEdit::new("993");
            self.imap_security = None;
            self.smtp_host = TextEdit::new("");
            self.smtp_port = TextEdit::new("465");
            self.smtp_security = None;
        }
    }
}

/// Sidebar selection.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Folder {
    AllInboxes,
    NeedsReply,
    Snoozed,
    Starred,
    Role(MailboxRole),
    Account(AccountId),
    /// A specific folder inside an account's sidebar tree (`inbox-07`).
    Mailbox {
        account: AccountId,
        mailbox: pm_core::MailboxId,
        name: String,
        breadcrumb: String,
    },
    /// A cross-account smart view (`Customers`, `Receipts`, `Deploys & alerts`, `Follow-ups`).
    SmartView(pm_store::SmartView),
    /// Search results for a query (as typed).
    Search(String),
    /// Outgoing messages queued, sending, failed, or scheduled locally.
    Outbox,
}

impl Folder {
    pub fn filter(&self) -> ListFilter {
        match self {
            Folder::AllInboxes | Folder::Search(_) | Folder::Outbox => ListFilter::AllInboxes,
            Folder::NeedsReply => ListFilter::NeedsReply,
            Folder::Snoozed => ListFilter::Snoozed,
            Folder::Starred => ListFilter::Starred,
            Folder::Role(r) => ListFilter::Role(*r),
            Folder::Account(a) => ListFilter::AccountInbox(a.clone()),
            Folder::Mailbox { mailbox, .. } => ListFilter::Mailbox(mailbox.clone()),
            Folder::SmartView(sv) => ListFilter::SmartView(*sv),
        }
    }
}

/// The reader's content for the selected message.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Body {
    pub id: Option<MessageId>,
    /// HTML mail as a full, sanitized document for the WKWebView reader.
    pub html: Option<String>,
    /// The plain text. Plain-text mail is drawn natively from this; for HTML mail it is the
    /// fallback (headless runs, search).
    pub text: Option<String>,
    pub blocked_images: usize,
    /// Earlier messages of the thread, oldest first, shown collapsed above this one.
    pub earlier: Vec<pm_core::MessageMeta>,
}

/// Why a mailbox sync cycle is running.
///
/// Routine background cycles (`Background`) stay invisible in the UI; only initial sync/backfill
/// of a newly added mailbox or a user-initiated sync (once past its 2 s reveal threshold) shows
/// progress indicators.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyncReason {
    /// First sync of a newly added or never-synced mailbox.
    Initial,
    /// Historical backfill right after a newly added mailbox's initial sync.
    Backfill,
    /// User-initiated sync (⌘R, "Sync all", "Sync now", tray/dock/context sync).
    User,
    /// Routine background sync (delta poll, IDLE/push catch-up, post-send/op refresh,
    /// reconnect catch-up, or background backfill after initial sync has completed).
    Background,
}

/// Active sync reasons currently running for one mailbox. Multiple reasons can overlap
/// (for instance a background delta poll in flight when the user presses ⌘R).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SyncReasons {
    pub initial: bool,
    pub backfill: bool,
    pub user: bool,
    pub background: bool,
}

impl SyncReasons {
    pub fn set(&mut self, reason: SyncReason, on: bool) {
        match reason {
            SyncReason::Initial => self.initial = on,
            SyncReason::Backfill => self.backfill = on,
            SyncReason::User => self.user = on,
            SyncReason::Background => self.background = on,
        }
    }

    pub fn any(self) -> bool {
        self.initial || self.backfill || self.user || self.background
    }
}

pub struct AppState {
    pub phase: Phase,
    pub me: Option<Me>,
    pub sign_in: Option<SignIn>,
    pub sign_in_seq: u64,
    pub sign_in_url: String,
    pub sign_in_error: Option<String>,
    pub sign_in_received: bool,
    pub sign_in_started_at: Option<f64>,
    pub sign_in_focus_returned_at: Option<f64>,
    pub sign_in_abandoned: bool,
    pub copied: bool,
    pub sheet: Option<Sheet>,
    pub add: AddAccount,
    pub accounts: Vec<Account>,
    pub folder: Folder,
    pub items: Vec<ListItem>,
    pub unread: u32,
    pub selected: Option<usize>,
    pub body: Body,
    pub last_sync: Option<SystemTime>,
    pub syncing_accounts: HashSet<AccountId>,
    /// Active sync reasons per account (separates "sync running" from "sync should be shown").
    pub sync_reasons: HashMap<AccountId, SyncReasons>,
    pub sync_errors: Vec<(AccountId, String)>,
    /// Set by `--scene` sample data: the view reads these instead of the store.
    pub sample: bool,
    /// List filters.
    pub unread_only: bool,
    pub attachments_only: bool,
    /// The reader webview has keyboard focus.
    pub reader_focused: bool,
    /// The reader shows this message id (the webview loaded it).
    pub shown: Option<MessageId>,
    /// The theme last loaded into the HTML reader webview.
    pub shown_theme: Option<pm_render::Theme>,
    /// The compose window, when open.
    pub compose: Option<Compose>,
    /// A sent message inside its undo window.
    pub pending: Option<Pending>,
    /// The last send's result, shown as a toast until dismissed or replaced.
    pub outcome: Option<Outcome>,
    /// Seconds on the UI clock (for the undo countdown in headless runs and tests).
    pub clock_now: Option<i64>,
    /// Mail actions `z` can undo, newest last.
    pub undo: Vec<Undo>,
    /// A one-line note in the status bar ("Archived · z to undo", an error).
    pub notice: Option<(String, bool)>,
    /// Folders offered by the move picker: (mailbox id, label).
    pub move_targets: Vec<(pm_core::MailboxId, String)>,
    /// How much of the inboxes is stored locally (the sync-coverage indicator).
    pub coverage: pm_store::Coverage,
    /// The toolbar search field.
    pub search: TextEdit,
    /// Where to go back to when search closes.
    pub before_search: Option<Folder>,
    /// The ⌘K command palette, when open.
    pub palette: Option<crate::palette::Palette>,
    /// The keyboard shortcuts sheet (`?`).
    pub shortcuts: bool,
    /// The sample inbox, for searching headless scenes.
    pub sample_items: Vec<ListItem>,
    /// `g` was pressed: the next letter picks a folder.
    pub go_chord: bool,
    /// The plan-limit sheet, when one is showing.
    pub limit: Option<crate::account::Limit>,
    /// Working from cached limits: (days since the cloud last answered, days of grace left).
    pub offline: Option<(i64, i64)>,
    /// Encrypted setup sync on this Mac.
    pub vault: crate::encryption::Vault,
    /// Another Mac asks this one to approve it.
    pub approval: Option<crate::encryption::Approval>,
    /// When the setup last synced.
    pub vault_synced_at: Option<SystemTime>,
    /// Settings, when open (over the inbox).
    pub settings: Option<crate::settings::Settings>,
    /// Settings → Privacy: opt-in crash reports (device preference).
    pub crash_reports: bool,
    /// Settings → Devices: approve new devices from this Mac (device preference).
    pub approve_devices: bool,
    /// Settings > Appearance: Dark, Light or System (device preference).
    pub appearance: crate::theme::Appearance,
    /// Last `cx.system_dark()` observed by the view, so key/poll handlers know the live theme.
    last_system_dark: AtomicBool,
    /// "Sign out of Penmail?" is showing.
    pub confirm_sign_out: bool,
    /// The offline banner was dismissed for this launch.
    pub offline_dismissed: bool,
    /// One-shot motion cues from the latest triage action (row exits, star and dot pops, the
    /// undo toast).
    pub fx: crate::motion::Fx,
    /// Sample runs: the last sent draft, which undo send hands back.
    pub sample_sent: Option<Compose>,
    /// Reading-pane state: attachments, Quick Look, Reading Mode, auth badge, invites, thread fold.
    pub reader: crate::reader_state::ReaderState,
    /// First-run onboarding (`onboarding.rs`).
    pub onboarding: crate::onboarding::Onboarding,
    /// Package A inbox views, filters, density, bulk select, tree, rail, briefing and follow-ups.
    pub inbox: crate::inbox_view::InboxExtra,
    /// Search workspace, facets, history, saved searches and did-you-mean (Package D).
    pub search_ui: crate::search::SearchState,
    /// ⌘0-8 Account Switcher HUD: selected row (0 = All Inboxes, 1..=n = account slot).
    pub account_hud: Option<usize>,
    /// Full-window Keyboard Triage sprint (`⇧T`).
    pub triage: Option<crate::triage::TriageState>,
    /// Live filter field inside the `?` Keyboard Shortcuts sheet.
    pub shortcuts_filter: TextEdit,
    /// Cached snoozed messages with return timestamps (for palette "Currently snoozed").
    pub snoozed_items: Vec<(ListItem, i64)>,
    /// Settings -> Compose: undo-send delay in seconds (0 = Off, default 10).
    pub undo_send_secs: u16,
    /// Minimized drafts docked as bottom-right pills (`compose-08`).
    pub docked_drafts: Vec<Compose>,
    /// Local contacts index derived from stored mail headers (never uploaded).
    pub contacts: Vec<pm_core::Contact>,
    /// Saved compose templates (Plus, synced in the encrypted vault).
    pub templates: Vec<pm_core::Template>,
    /// Messages replied to in this session (shows the `Replied` badge in the list).
    pub replied_ids: HashSet<MessageId>,
    /// Inline reply lifting out right after send while the undo window runs (`reading-03`).
    pub sending_inline: Option<crate::compose::SendingInline>,
    /// Detached native secondary compose window handle (lead decision 5), when open.
    pub compose_window: Option<rune::WindowHandle>,
    /// Renders the interactive Send States Spec Board (`compose-06` scene).
    pub compose_spec_board: bool,
    /// Synced and device settings preferences (Appearance, Privacy, Routing, Signatures, Accounts).
    pub prefs: crate::settings::Prefs,
    /// Active keyboard shortcut map (preset + custom overrides).
    pub keymap: crate::keys::Keymap,
    /// On-device AI (Apple FoundationModels): thread summaries, quick replies, morning briefing.
    pub ai: crate::ai::AiState,
    /// macOS integration state (notifications, Dock badge, menu bar extra, context menus, drag-and-drop).
    pub macos: crate::macos::MacosState,
    /// System states: offline reachability, Outbox, auth-expired, error cards, check-all, skeletons.
    pub sys: crate::system::SystemState,
    /// Optional version string override for headless layout tests (defaults to `PENMAIL_VERSION`).
    pub version_override: Option<String>,
    /// Live plan and account refresh state (manual Refresh, focus refresh, billing polling).
    pub plan_refresh: crate::account::PlanRefreshState,
    /// True while the main window is key (focused). Idle loops run only while active.
    pub window_active: bool,
    /// Monotonic version bumped whenever `items` or `accounts` change.
    list_version: u64,
    /// Cached `needs_reply_count` keyed by `(list_version, items.len(), accounts.len(), items_ptr, accounts_ptr)`.
    needs_reply_cache: Option<(u64, usize, usize, usize, usize, u32)>,
    /// Microsoft 365 shared mailboxes UI state (consent, suggestions, add sheet, sidebar collapse).
    pub shared: crate::shared::SharedUiState,
    /// Cached per-account sending identities/aliases (refreshed by counts snapshots and identity edits).
    pub account_identities: HashMap<AccountId, Vec<pm_core::Identity>>,
    /// Device-only Gmail send-as aliases from `kv acct.{id}.gmail.sendas` (merged into From at runtime; never synced to vault).
    pub gmail_send_as: HashMap<AccountId, Vec<pm_sync::gmail::SendAsAlias>>,
    /// Debounced off-thread live search (120 ms debounce, latest-wins, never triggers counts).
    pub search_latest: rune::Latest<Option<crate::store_service::SearchOutput>>,
    /// Monotonic sequence for folder/list changes so stale async list snapshots never overwrite newer ones.
    pub store_list_seq: u64,
    /// Optional injected store service for unit/integration tests (live runs use `worker::store_service`).
    #[cfg(test)]
    pub test_store_service: Option<std::sync::Arc<crate::store_service::StoreService>>,
}

impl AppState {
    pub fn new() -> Self {
        Self {
            phase: Phase::Loading,
            me: None,
            sign_in: None,
            sign_in_seq: 0,
            sign_in_url: String::new(),
            sign_in_error: None,
            sign_in_received: false,
            sign_in_started_at: None,
            sign_in_focus_returned_at: None,
            sign_in_abandoned: false,
            copied: false,
            sheet: None,
            add: AddAccount::default(),
            accounts: Vec::new(),
            folder: Folder::AllInboxes,
            items: Vec::new(),
            unread: 0,
            selected: None,
            body: Body::default(),
            last_sync: None,
            syncing_accounts: HashSet::new(),
            sync_reasons: HashMap::new(),
            sync_errors: Vec::new(),
            sample: false,
            unread_only: false,
            attachments_only: false,
            reader_focused: false,
            shown: None,
            shown_theme: None,
            compose: None,
            pending: None,
            outcome: None,
            clock_now: None,
            undo: Vec::new(),
            notice: None,
            move_targets: Vec::new(),
            coverage: pm_store::Coverage::default(),
            search: TextEdit::new(""),
            before_search: None,
            palette: None,
            shortcuts: false,
            sample_items: Vec::new(),
            go_chord: false,
            limit: None,
            offline: None,
            offline_dismissed: false,
            fx: crate::motion::Fx::default(),
            sample_sent: None,
            ai: crate::ai::AiState::default(),
            sys: crate::system::SystemState::default(),
            confirm_sign_out: false,
            vault: crate::encryption::Vault::Unknown,
            settings: None,
            crash_reports: false,
            approve_devices: true,
            appearance: crate::theme::cli_appearance().unwrap_or_default(),
            last_system_dark: AtomicBool::new(true),
            approval: None,
            vault_synced_at: None,
            reader: crate::reader_state::ReaderState::default(),
            onboarding: Default::default(),
            inbox: crate::inbox_view::InboxExtra::new(),
            search_ui: crate::search::SearchState::default(),
            account_hud: None,
            triage: None,
            shortcuts_filter: TextEdit::new(""),
            snoozed_items: Vec::new(),
            undo_send_secs: crate::compose::UNDO_SECS as u16,
            docked_drafts: Vec::new(),
            contacts: Vec::new(),
            templates: Vec::new(),
            replied_ids: HashSet::new(),
            sending_inline: None,
            compose_window: None,
            compose_spec_board: false,
            prefs: crate::settings::Prefs::default(),
            keymap: crate::keys::Keymap::default(),
            macos: crate::macos::MacosState::default(),
            version_override: None,
            plan_refresh: crate::account::PlanRefreshState::default(),
            window_active: rune::is_headless() || cfg!(test),
            list_version: 0,
            needs_reply_cache: None,
            shared: crate::shared::SharedUiState::default(),
            account_identities: HashMap::new(),
            gmail_send_as: HashMap::new(),
            search_latest: rune::Latest::default().debounce(crate::store_service::SEARCH_DEBOUNCE),
            store_list_seq: 0,
            #[cfg(test)]
            test_store_service: None,
        }
    }

    /// Returns the active off-thread store service handle (if started).
    pub fn store_service(&self) -> Option<std::sync::Arc<crate::store_service::StoreService>> {
        #[cfg(test)]
        if let Some(svc) = &self.test_store_service {
            return Some(svc.clone());
        }
        crate::worker::store_service()
    }

    fn bump_list_seq(&mut self) -> u64 {
        let seq = self.store_service().map(|s| s.next_list_seq()).unwrap_or_else(|| self.store_list_seq.saturating_add(1));
        self.store_list_seq = seq;
        seq
    }

    /// Version string displayed in chrome (e.g. settings footer); defaults to `PENMAIL_VERSION`.
    pub fn display_version(&self) -> &str {
        self.version_override.as_deref().unwrap_or(env!("PENMAIL_VERSION"))
    }

    /// Applies `/v1/me` fetched at `now`, clears offline state, and dismisses any limit sheet
    /// that is no longer blocking under the new plan.
    pub fn set_me_at(&mut self, me: Me, now: i64) {
        let used_rules = self
            .settings
            .as_ref()
            .map(|st| st.loaded.rules.iter().filter(|r| r.rule.enabled && r.placement.at_provider()).count() as u32)
            .unwrap_or(0);
        if let Some(lim) = &self.limit
            && !lim.is_still_blocking(&me, self.accounts.len() as u32, used_rules)
        {
            self.limit = None;
        }
        if me.plan_limits.mailboxes.is_none_or(|l| (self.accounts.len() as u32) < l)
            && self.add.error.as_deref().is_some_and(|e| e.contains("mailboxes") && e.contains("Plus"))
        {
            self.add.error = None;
        }
        self.me = Some(me);
        self.offline = None;
        self.plan_refresh.last_live_check_at = Some(now);
        self.plan_refresh.cached_at = Some(now);
        self.plan_refresh.error = None;
    }

    /// Opens Polar checkout in the browser and marks billing pending so focus return refreshes `/me`.
    pub fn open_billing_checkout(&mut self) {
        if self.me.is_some() || self.phase == Phase::Inbox {
            self.plan_refresh.mark_billing_pending(self.now_secs());
        }
        if !self.sample {
            crate::worker::open_checkout(self.me.is_some());
        }
    }

    /// Opens the Polar customer portal in the browser and marks billing pending so focus return
    /// refreshes `/me`.
    pub fn open_billing_portal(&mut self) {
        if self.me.is_some() || self.phase == Phase::Inbox {
            self.plan_refresh.mark_billing_pending(self.now_secs());
        }
        if !self.sample {
            crate::worker::open_portal();
        }
    }

    /// Triggers a manual `/me` check from Settings -> Account, Settings -> Plan, or the palette.
    pub fn refresh_plan_manual(&mut self) {
        self.request_me_refresh(crate::account::RefreshTrigger::Manual);
    }

    /// Starts a `/me` refresh if one is not already in flight.
    pub fn request_me_refresh(&mut self, trigger: crate::account::RefreshTrigger) {
        if self.plan_refresh.fetching {
            if trigger == crate::account::RefreshTrigger::Manual
                || (trigger == crate::account::RefreshTrigger::Billing
                    && !matches!(self.plan_refresh.in_flight_trigger, Some(crate::account::RefreshTrigger::Manual)))
            {
                self.plan_refresh.in_flight_trigger = Some(trigger);
            }
            return;
        }
        let now = self.now_secs();
        self.plan_refresh.last_attempt_at = Some(now);
        if self.sample {
            self.plan_refresh.error = None;
            if matches!(trigger, crate::account::RefreshTrigger::Manual | crate::account::RefreshTrigger::Billing) {
                self.plan_refresh.checked_note_at = Some(now);
            }
            return;
        }
        self.plan_refresh.seq += 1;
        let seq = self.plan_refresh.seq;
        self.plan_refresh.fetching = true;
        self.plan_refresh.in_flight_trigger = Some(trigger);
        if trigger == crate::account::RefreshTrigger::Manual {
            self.plan_refresh.error = None;
        }
        self.plan_refresh.pending_request = Some((seq, trigger));
        crate::worker::refresh_me(seq, trigger);
    }

    /// Applies a refreshed `/me` response, updating limits and showing a calm toast if the plan
    /// changed.
    pub fn apply_me_refresh(&mut self, me: Me, trigger: crate::account::RefreshTrigger, now: i64) {
        let prev_plus = self.me.as_ref().map(Me::is_plus);
        let next_plus = me.is_plus();
        let plan_changed = prev_plus.is_some_and(|was| was != next_plus);

        self.set_me_at(me, now);

        if matches!(trigger, crate::account::RefreshTrigger::Manual | crate::account::RefreshTrigger::Billing) {
            self.plan_refresh.checked_note_at = Some(now);
        }
        if plan_changed {
            self.plan_refresh.billing_pending = None;
            if next_plus {
                self.info_toast("You're on Penmail Plus. Thanks!");
            } else {
                self.info_toast("Plan changed to Free");
            }
        } else if trigger == crate::account::RefreshTrigger::Manual && self.settings.is_none() {
            let plan_name = self.me.as_ref().map(Me::plan_name).unwrap_or("Free");
            self.notice = Some((format!("Account & plan checked · Penmail {plan_name}"), false));
        }
    }

    /// Completes an in-flight `/me` fetch started by [`Self::request_me_refresh`].
    pub fn finish_me_refresh(&mut self, seq: u64, outcome: crate::account::MeRefreshOutcome, now: i64) {
        let trigger = if self.plan_refresh.seq == seq || seq == 0 {
            self.plan_refresh.fetching = false;
            self.plan_refresh.in_flight_trigger.take().unwrap_or(crate::account::RefreshTrigger::Manual)
        } else {
            return;
        };
        match outcome {
            crate::account::MeRefreshOutcome::Ok(me) => {
                self.apply_me_refresh(me, trigger, now);
            }
            crate::account::MeRefreshOutcome::Offline { cached } => {
                self.working_offline(cached, now);
                if trigger == crate::account::RefreshTrigger::Manual
                    && self.settings.is_none()
                    && let Some(err) = self.plan_refresh.error.clone()
                {
                    self.notice = Some((err, true));
                }
            }
            crate::account::MeRefreshOutcome::SignedOut => {
                self.plan_refresh.finish_signed_out(seq);
                self.me = None;
                self.phase = Phase::Welcome;
                self.sign_in_error =
                    Some("This Mac was signed out of your Pentelic account. Sign in again to keep your setup in sync.".into());
            }
        }
    }

    /// Handles window focus regaining: triggers immediate `/me` refresh + 5 s polling after
    /// Upgrade / Manage subscription, or a quiet refresh if `/me` is older than 5 minutes.
    pub fn on_window_focus_plan_refresh(&mut self, tx: &mut rune::Tx) {
        if self.sample || (self.phase != Phase::Inbox && self.me.is_none()) {
            return;
        }
        let now_clock = tx.clock();
        let now_unix = self.now_secs();
        match self.plan_refresh.billing_pending {
            Some(crate::account::BillingPending::WaitingForFocus { marked_at }) => {
                if now_unix - marked_at <= crate::account::BILLING_WAIT_FOCUS_MAX_SECS {
                    self.plan_refresh.billing_pending = Some(crate::account::BillingPending::Polling {
                        started_at: now_clock,
                        next_poll_at: now_clock + crate::account::BILLING_POLL_INTERVAL_SECS,
                    });
                    self.request_me_refresh(crate::account::RefreshTrigger::Billing);
                    tx.wake_after_key(
                        rune::WakeKey::new(47),
                        std::time::Duration::from_secs_f64(crate::account::BILLING_POLL_INTERVAL_SECS),
                    );
                    return;
                }
                self.plan_refresh.billing_pending = None;
            }
            Some(crate::account::BillingPending::Polling { started_at, .. }) => {
                if now_clock - started_at >= crate::account::BILLING_POLL_MAX_SECS {
                    self.plan_refresh.billing_pending = None;
                } else {
                    self.plan_refresh.billing_pending = Some(crate::account::BillingPending::Polling {
                        started_at,
                        next_poll_at: now_clock + crate::account::BILLING_POLL_INTERVAL_SECS,
                    });
                    self.request_me_refresh(crate::account::RefreshTrigger::Billing);
                    let remaining = (crate::account::BILLING_POLL_MAX_SECS - (now_clock - started_at)).max(0.05);
                    tx.wake_after_key(
                        rune::WakeKey::new(47),
                        std::time::Duration::from_secs_f64(crate::account::BILLING_POLL_INTERVAL_SECS.min(remaining)),
                    );
                    return;
                }
            }
            None => {}
        }
        if self.plan_refresh.is_stale_for_focus(now_unix) {
            self.request_me_refresh(crate::account::RefreshTrigger::Focus);
        }
    }

    /// Handles `penmail://billing/refresh` (or `penmail-dev://billing/refresh`) deep links from
    /// checkout success pages by fetching `/me` immediately and polling briefly if needed.
    pub fn on_billing_refresh_link(&mut self, tx: &mut rune::Tx) {
        if self.phase != Phase::Inbox && self.me.is_none() {
            return;
        }
        let now_clock = tx.clock();
        if !matches!(self.plan_refresh.billing_pending, Some(crate::account::BillingPending::Polling { .. })) {
            self.plan_refresh.billing_pending = Some(crate::account::BillingPending::Polling {
                started_at: now_clock,
                next_poll_at: now_clock + crate::account::BILLING_POLL_INTERVAL_SECS,
            });
        }
        self.request_me_refresh(crate::account::RefreshTrigger::Billing);
        tx.wake_after_key(rune::WakeKey::new(47), std::time::Duration::from_secs_f64(crate::account::BILLING_POLL_INTERVAL_SECS));
    }

    /// Drives the 5 s billing poll (up to 2 minutes) and "Checked just now" label aging from `poll`.
    pub fn tick_plan_refresh(&mut self, now_clock: f64, tx: &mut rune::Tx) -> bool {
        let mut changed = false;
        if let Some(crate::account::BillingPending::Polling { started_at, next_poll_at }) = self.plan_refresh.billing_pending {
            let elapsed = now_clock - started_at;
            if elapsed >= crate::account::BILLING_POLL_MAX_SECS {
                self.plan_refresh.billing_pending = None;
                changed = true;
            } else if now_clock >= next_poll_at {
                let next = now_clock + crate::account::BILLING_POLL_INTERVAL_SECS;
                self.plan_refresh.billing_pending = Some(crate::account::BillingPending::Polling { started_at, next_poll_at: next });
                if !self.plan_refresh.fetching {
                    self.request_me_refresh(crate::account::RefreshTrigger::Billing);
                }
                let remaining = (crate::account::BILLING_POLL_MAX_SECS - elapsed).max(0.05);
                let wait = crate::account::BILLING_POLL_INTERVAL_SECS.min(remaining);
                tx.wake_after_key(rune::WakeKey::new(47), std::time::Duration::from_secs_f64(wait));
                changed = true;
            } else {
                let until_next = (next_poll_at - now_clock).max(0.05);
                let until_max = (crate::account::BILLING_POLL_MAX_SECS - elapsed).max(0.05);
                tx.wake_after_key(rune::WakeKey::new(47), std::time::Duration::from_secs_f64(until_next.min(until_max)));
            }
        }
        if let Some(checked_at) = self.plan_refresh.checked_note_at
            && !self.sample
            && self
                .settings
                .as_ref()
                .is_some_and(|st| matches!(st.section, crate::settings::Section::Account | crate::settings::Section::Plan))
        {
            let age = (self.now_secs() - checked_at).max(0);
            if age < 60 {
                let rem = (60 - age).max(1) as u64;
                tx.wake_after_key(rune::WakeKey::new(48), std::time::Duration::from_secs(rem));
            }
        }
        changed
    }

    /// Records the latest OS/Rune `system_dark` value seen during `ui::view`.
    pub fn record_system_dark(&self, dark: bool) {
        self.last_system_dark.store(dark, Ordering::Relaxed);
    }

    /// Whether the UI should render in Dark mode given `system_dark`.
    pub fn effective_dark(&self, system_dark: bool) -> bool {
        self.appearance.is_dark(system_dark)
    }

    /// Whether the UI is currently rendered in Dark mode (using the last observed `system_dark`).
    pub fn is_dark(&self) -> bool {
        self.effective_dark(self.last_system_dark.load(Ordering::Relaxed))
    }

    /// Switches the appearance preference live without restarting, updates native window/app
    /// chrome, and persists `pref.appearance` in the local store.
    pub fn set_appearance(&mut self, appearance: crate::theme::Appearance, tx: &mut rune::Tx) {
        self.appearance = appearance;
        let scheme = appearance.color_scheme();
        tx.set_color_scheme(scheme);
        if !self.sample {
            crate::worker::set_color_scheme(scheme);
            crate::worker::set_pref(crate::account::keys::APPEARANCE, appearance.as_str());
        }
    }

    /// Toggles live between Dark and Light based on the currently rendered theme.
    pub fn toggle_theme(&mut self, tx: &mut rune::Tx) {
        let next = if self.is_dark() { crate::theme::Appearance::Light } else { crate::theme::Appearance::Dark };
        self.set_appearance(next, tx);
    }

    /// Current UI text-size percentage (`90..=150`).
    pub fn text_scale_pct(&self) -> u16 {
        crate::settings::clamp_text_scale(self.prefs.appearance.text_scale)
    }

    /// Effective Rune `Cx::zoom` scale combining the Appearance text-size preference with the
    /// system text scale (`RUNE_TEXT_SCALE` / OS text scale).
    pub fn effective_zoom(&self, system_text_scale: f32) -> f32 {
        let user = self.prefs.appearance.text_scale_factor();
        let sys = if system_text_scale.is_finite() && system_text_scale > 0.0 { system_text_scale } else { 1.0 };
        (user * sys).clamp(0.9, 1.5)
    }

    /// Sets the UI text-size percentage (`90..=150`) and persists `AppearancePrefs`.
    pub fn set_text_scale(&mut self, pct: u16) {
        let clamped = crate::settings::clamp_text_scale(pct);
        if self.prefs.appearance.text_scale == clamped {
            return;
        }
        self.prefs.appearance.text_scale = clamped;
        if !self.sample {
            crate::worker::save_setting(crate::settings::setting_keys::APPEARANCE, self.prefs.appearance.clone());
        }
    }

    /// Steps UI text size up by 10 % (up to 150 %, `⌘+`).
    pub fn increase_text_size(&mut self) {
        let cur = self.text_scale_pct();
        let next =
            ((cur / crate::settings::TEXT_SCALE_STEP) * crate::settings::TEXT_SCALE_STEP).saturating_add(crate::settings::TEXT_SCALE_STEP);
        self.set_text_scale(next);
    }

    /// Steps UI text size down by 10 % (down to 90 %, `⌘−`).
    pub fn decrease_text_size(&mut self) {
        let cur = self.text_scale_pct();
        let snapped = (cur / crate::settings::TEXT_SCALE_STEP) * crate::settings::TEXT_SCALE_STEP;
        let next = if snapped < cur { snapped } else { cur.saturating_sub(crate::settings::TEXT_SCALE_STEP) };
        self.set_text_scale(next);
    }

    /// Resets UI text size to 100 % (`⌘0`).
    pub fn reset_text_size(&mut self) {
        self.set_text_scale(crate::settings::TEXT_SCALE_DEFAULT);
    }

    /// Opens Settings at `section` and loads what it shows.
    pub fn open_settings(&mut self, section: crate::settings::Section) {
        let mut st = crate::settings::Settings::new(section);
        if let Some(sig) = self.prefs.signatures.first() {
            st.select_signature(sig);
        }
        self.settings = Some(st);
        if !self.sample {
            crate::worker::settings_opened(section);
        }
    }

    /// The sample account for headless scenes.
    pub fn sample_me(&mut self) {
        self.me = serde_json::from_value(serde_json::json!({
            "user": {"id": "u-sample", "email": "me@alexrivera.example", "name": "Alex Rivera", "created_at": "2026-12-01T00:00:00Z"},
            "plan": "free", "plan_limits": {"devices": 2, "mailboxes": 3, "provider_rules": 10},
            "founder": false, "devices_used": 2
        }))
        .ok();
    }

    /// Installs the keymap loaded from the vault (Settings > Keyboard: preset + overrides). The
    /// onboarding preset (device `pref.keymap`) is the fallback when nothing was customised.
    pub fn set_keymap_loaded(&mut self, keymap: crate::keys::Keymap) {
        if keymap == crate::keys::Keymap::default() && self.onboarding.preset != crate::keys::Preset::Penmail {
            self.keymap = crate::keys::Keymap::for_preset(self.onboarding.preset);
        } else {
            self.onboarding.preset = keymap.preset();
            self.keymap = keymap;
        }
    }

    /// Picks a keymap preset (onboarding personalize, the shortcuts sheet's Gmail toggle,
    /// Settings > Keyboard) and saves it both ways: device `pref.keymap` and the synced keymap.
    pub fn set_keymap_preset(&mut self, preset: crate::keys::Preset) {
        self.onboarding.preset = preset;
        self.keymap = crate::keys::Keymap::for_preset(preset);
        if !self.sample {
            crate::onboarding::save_preset(self);
            crate::worker::save_setting(crate::settings::setting_keys::KEYMAP, self.keymap.to_saved());
        }
    }

    /// Removes a connected mailbox: cancels sync, deletes Keychain credentials, clears local cache,
    /// updates vault tombstones, and refreshes UI state. Removing a parent also cascades over its
    /// shared-mailbox children.
    pub fn remove_account(&mut self, id: &AccountId) {
        let email = self.account(id).map(|a| a.email.clone()).unwrap_or_default();
        let is_gmail = self.account(id).is_some_and(|a| a.provider == pm_core::ProviderKind::Gmail);
        let mut revoke_google = false;
        let removed_ids: HashSet<AccountId> =
            self.accounts.iter().filter(|a| &a.id == id || a.parent.as_ref() == Some(id)).map(|a| a.id.clone()).collect();
        self.accounts.retain(|a| !removed_ids.contains(&a.id));
        self.bump_list_version();
        for rid in &removed_ids {
            self.clear_sync(rid);
            self.finish_check_all_account_outcome(rid, false);
            self.sync_errors.retain(|(a, _)| a != rid);
            self.sys.shared_warnings.retain(|w| &w.account != rid && &w.parent != rid);
            self.sys.auth_expired.retain(|a| &a.account != rid);
            self.sys.paused_accounts.remove(rid);
        }
        if matches!(&self.folder, Folder::Account(a) if removed_ids.contains(a)) {
            self.folder = Folder::AllInboxes;
        }
        self.shared.confirm_remove_parent = None;
        self.shared.confirm_remove_child = None;
        self.shared.row_menu = None;
        if let Some(st) = &mut self.settings {
            if st.confirm_remove_account.as_ref().is_some_and(|a| removed_ids.contains(a)) {
                revoke_google = is_gmail && st.confirm_remove_revoke_google;
                st.confirm_remove_account = None;
                st.confirm_remove_revoke_google = false;
            }
            if st.detail_account.as_ref().is_some_and(|a| removed_ids.contains(a)) {
                st.detail_account = None;
                st.section = crate::settings::Section::Accounts;
            }
            for rid in &removed_ids {
                st.loaded.account_stats.remove(rid);
                st.loaded.identities.remove(rid);
                st.loaded.gmail_rules_needs_scope.retain(|a| a != rid);
            }
        }
        if self.sample {
            self.items.retain(|it| !removed_ids.contains(&it.meta.account));
            self.sample_items.retain(|it| !removed_ids.contains(&it.meta.account));
            self.bump_list_version();
            self.unread = self.items.iter().filter(|it| it.meta.unread()).count() as u32;
            self.selected = if self.items.is_empty() { None } else { Some(0) };
            self.body = self.items.first().map(crate::sample::body).unwrap_or_default();
            self.notice = Some((format!("Removed {email}"), false));
            return;
        }
        self.notice = Some((format!("Removing {email}…"), false));
        crate::worker::remove_account(id.clone(), revoke_google);
    }

    /// True when `id` is included in unified All Inboxes (`AccountPrefs.in_all_inboxes`, default true).
    pub fn account_in_all_inboxes(&self, id: &AccountId) -> bool {
        let Some(acct) = self.account(id) else { return true };
        let key = crate::rules::mailbox_key(acct);
        self.prefs.account_prefs(&key).in_all_inboxes
    }

    /// Direct shared-mailbox children of `parent_id`, in account order.
    pub fn shared_children_of(&self, parent_id: &AccountId) -> Vec<&Account> {
        self.accounts.iter().filter(|a| a.parent.as_ref() == Some(parent_id)).collect()
    }

    /// True when `a` is a Microsoft 365 work or school top-level account (never personal Outlook.com
    /// and never itself a shared child).
    pub fn is_work_or_school_graph(&self, a: &Account) -> bool {
        if a.provider != pm_core::ProviderKind::Graph || a.is_shared() {
            return false;
        }
        if let Some(meta) = self.shared.parents.get(&a.id) {
            return meta.is_work_or_school;
        }
        // Fallback before tenant metadata is populated (e.g., sample scenes): personal consumer
        // domains are never work/school.
        crate::provider::product_name(a, self.account_provider_choice(a)) == "Microsoft 365"
    }

    /// First work or school Microsoft 365 parent account, if one is connected.
    pub fn first_work_graph_parent(&self) -> Option<&Account> {
        self.accounts.iter().find(|a| self.is_work_or_school_graph(a))
    }

    /// Toggles sidebar collapse for a parent's shared-mailbox group and persists the preference.
    pub fn toggle_shared_group(&mut self, parent_id: &AccountId) {
        let child_count = self.shared_children_of(parent_id).len();
        let next = !self.shared.is_group_collapsed(parent_id, child_count);
        self.shared.sidebar_collapsed.insert(parent_id.clone(), next);
        if !self.sample {
            crate::worker::save_shared_collapsed(self.shared.sidebar_collapsed.clone());
        }
    }

    /// Opens the "Add shared mailbox" modal sheet for `parent_id`.
    pub fn open_shared_sheet(&mut self, parent_id: &AccountId) {
        let Some(parent) = self.account(parent_id).cloned() else { return };
        self.sheet = None;
        self.shared.sheet = Some(crate::shared::SharedSheetState::new(parent.id, parent.email));
    }

    /// Closes the "Add shared mailbox" modal sheet.
    pub fn close_shared_sheet(&mut self) {
        self.shared.sheet = None;
    }

    /// Triggers probing of every address currently typed or pasted into the Add Shared Mailbox sheet.
    pub fn probe_shared_sheet_input(&mut self) {
        let Some(sheet) = self.shared.sheet.as_mut() else { return };
        let addrs = crate::shared::parse_address_list(&sheet.input.text);
        if addrs.is_empty() {
            sheet.rows.clear();
            sheet.busy = false;
            sheet.error = None;
            return;
        }
        let parent_id = sheet.parent_id.clone();
        let seq = next_oauth_seq();
        sheet.probe_seq = seq;
        sheet.error = None;
        if self.sample {
            let domain = sheet.parent_email.rsplit_once('@').map(|(_, d)| d.to_owned()).unwrap_or_else(|| "fernhill.example".into());
            sheet.rows = addrs
                .into_iter()
                .map(|email| {
                    let status = if !pm_core::compose::valid_email(&email) {
                        crate::shared::ProbeStatus::Invalid
                    } else if let Some(existing) = self.accounts.iter().find(|a| a.is_shared() && a.email.eq_ignore_ascii_case(&email)) {
                        let via = existing.auth_account(&self.accounts).map(|p| p.email.clone()).unwrap_or_default();
                        crate::shared::ProbeStatus::AlreadyAdded { via }
                    } else if email.starts_with("denied@") || email.starts_with("private@") {
                        crate::shared::ProbeStatus::NoAccess
                    } else if email.starts_with("missing@") || email.starts_with("nope@") {
                        crate::shared::ProbeStatus::NotFound { domain: domain.clone() }
                    } else {
                        crate::shared::ProbeStatus::Opens { total: 4210, unread: 12 }
                    };
                    crate::shared::ProbeRow { email, status }
                })
                .collect();
            sheet.busy = false;
            return;
        }
        sheet.rows = addrs
            .iter()
            .map(|email| crate::shared::ProbeRow {
                email: email.clone(),
                status: if pm_core::compose::valid_email(email) {
                    crate::shared::ProbeStatus::Checking
                } else {
                    crate::shared::ProbeStatus::Invalid
                },
            })
            .collect();
        sheet.busy = true;
        crate::worker::probe_shared_addresses(parent_id, seq, addrs);
    }

    /// Starts step-up browser consent ("Allow access to shared mailboxes") for `parent_id`.
    pub fn start_allow_shared(&mut self, parent_id: &AccountId, open_sheet_on_grant: bool, tx: &mut rune::Tx) {
        let Some(parent) = self.account(parent_id).cloned() else { return };
        let seq = next_oauth_seq();
        let meta = self.shared.parents.entry(parent.id.clone()).or_default();
        meta.is_work_or_school = true;
        meta.consent = crate::shared::SharedConsentState::Waiting {
            seq,
            url: None,
            received: false,
            started_at: Some(tx.clock()),
            focus_returned_at: None,
            abandoned: false,
            open_sheet_on_grant,
        };
        if self.sample {
            meta.has_shared_scopes = true;
            meta.consent = crate::shared::SharedConsentState::Granted;
            if open_sheet_on_grant {
                self.open_shared_sheet(&parent.id);
            }
            return;
        }
        tx.wake_after_key(rune::WakeKey::new(50), std::time::Duration::from_secs_f64(OAUTH_ABANDON_FALLBACK_SECS));
        crate::worker::allow_shared(seq, parent, open_sheet_on_grant);
    }

    /// Cancels an active step-up browser consent attempt for `parent_id`.
    pub fn cancel_allow_shared(&mut self, parent_id: &AccountId) {
        if let Some(m) = self.shared.parents.get_mut(parent_id) {
            m.consent = crate::shared::SharedConsentState::NotConsented;
        }
        if !self.sample {
            crate::worker::cancel_allow_shared();
        }
    }

    /// Restarts an active or abandoned step-up browser consent attempt for `parent_id`.
    pub fn restart_allow_shared(&mut self, parent_id: &AccountId, tx: &mut rune::Tx) {
        let open_sheet = match self.shared.parents.get(parent_id).map(|m| &m.consent) {
            Some(crate::shared::SharedConsentState::Waiting { open_sheet_on_grant, .. }) => *open_sheet_on_grant,
            _ => true,
        };
        self.start_allow_shared(parent_id, open_sheet, tx);
    }

    /// User clicked "Send from <parent>" on a `SendDeniedPrompt` banner: switches the failed draft
    /// to the parent's default identity and sends through `/me/sendMail`.
    pub fn send_denied_use_parent(&mut self) {
        let Some(prompt) = self.sys.send_denied.take() else { return };
        if self.sample {
            self.sys.outbox.retain(|d| d.id != prompt.draft_id);
            self.notice = Some((format!("Sent from {}", prompt.parent_email), false));
            return;
        }
        crate::worker::retry_send_from_parent(prompt.draft_id, prompt.parent_account);
    }

    /// Adds one or more verified shared mailboxes under `parent_id`, respecting plan limits
    /// (1 : 1) in both live mode (via `worker::add_shared_mailboxes`) and sample mode.
    pub fn add_shared_mailboxes(&mut self, parent_id: &AccountId, items: Vec<(String, Option<String>)>) {
        if items.is_empty() {
            return;
        }
        if !self.sample {
            if let Some(sh) = self.shared.sheet.as_mut() {
                sh.adding = true;
            }
            crate::worker::add_shared_mailboxes(parent_id.clone(), items);
            return;
        }
        let fresh: Vec<(String, Option<String>)> = items
            .into_iter()
            .map(|(e, n)| (e.trim().to_ascii_lowercase(), n))
            .filter(|(e, _)| !e.is_empty() && !self.accounts.iter().any(|a| a.is_shared() && a.email.eq_ignore_ascii_case(e)))
            .collect();
        let used = self.accounts.len() as u32;
        let limit = self.me.as_ref().and_then(|m| m.plan_limits.mailboxes);
        let batch = crate::shared::plan_batch(used, limit, fresh.len());
        let to_add = &fresh[..batch.fits];
        let overflow_first = fresh.get(batch.fits).map(|(e, _)| e.clone());

        let insert_at = self
            .accounts
            .iter()
            .rposition(|a| &a.id == parent_id || a.parent.as_ref() == Some(parent_id))
            .map(|idx| idx + 1)
            .unwrap_or(self.accounts.len());
        for (cursor, (email, name)) in (insert_at..).zip(to_add.iter()) {
            let color = (self.accounts.len() as u8) % 8;
            let acct = pm_core::Account {
                id: AccountId::new(format!("shared-{}", self.accounts.len() + 1)),
                provider: pm_core::ProviderKind::Graph,
                email: email.clone(),
                display_name: Some(
                    name.clone().filter(|s| !s.trim().is_empty()).unwrap_or_else(|| crate::shared::default_display_name(email)),
                ),
                color,
                imap: None,
                aliases: vec![],
                parent: Some(parent_id.clone()),
                send_mode: pm_core::SendMode::Unknown,
            };
            let key = crate::rules::mailbox_key(&acct);
            let mut prefs = crate::settings::AccountPrefs::for_account(true);
            prefs.provider_choice = Some(ProviderChoice::Microsoft);
            self.prefs.account_prefs.insert(key, prefs);
            self.accounts.insert(cursor, acct);
            if let Some(list) = self.shared.suggestions.get_mut(parent_id) {
                list.retain(|sug| !sug.email.eq_ignore_ascii_case(email));
            }
        }
        self.shared.sheet = None;
        if batch.overflow > 0
            && let Some(lim) = limit
        {
            self.limit = Some(crate::account::Limit::Mailboxes { used: used + to_add.len() as u32, limit: lim, adding: overflow_first });
        }
        if !to_add.is_empty() {
            self.bump_list_version();
            self.notice = Some((format!("Added {} shared mailbox{}", to_add.len(), if to_add.len() == 1 { "" } else { "es" }), false));
        }
    }

    /// Updates a shared mailbox's `send_mode` (user override or learned from Sent Items).
    pub fn set_shared_send_mode(&mut self, id: &AccountId, mode: pm_core::SendMode) {
        if let Some(a) = self.accounts.iter_mut().find(|a| &a.id == id) {
            a.send_mode = mode;
            let updated = a.clone();
            if !self.sample {
                crate::worker::update_account(updated);
            }
        }
    }

    /// Toggles whether `id` appears in unified All Inboxes (`AccountPrefs.in_all_inboxes`).
    pub fn toggle_account_in_all_inboxes(&mut self, id: &AccountId) {
        let Some(key) = self.account(id).map(crate::rules::mailbox_key) else { return };
        let entry = self.prefs.account_prefs_mut(&key);
        entry.in_all_inboxes = !entry.in_all_inboxes;
        if !self.sample {
            crate::worker::save_all_prefs(self.prefs.clone(), self.keymap.clone());
        }
        let f = self.folder.clone();
        self.set_folder(f);
    }

    /// Reorders accounts in memory and persists the new order to SQLite and the vault.
    pub fn reorder_account(&mut self, from: usize, to: usize) {
        if from >= self.accounts.len() || to >= self.accounts.len() || from == to {
            return;
        }
        let acct = self.accounts.remove(from);
        self.accounts.insert(to, acct);
        self.bump_list_version();
        if !self.sample {
            let ids: Vec<AccountId> = self.accounts.iter().map(|a| a.id.clone()).collect();
            crate::worker::reorder_accounts(ids);
        }
    }

    /// A vault sync finished; changes from other Macs are in the store.
    pub fn vault_synced(&mut self, applied: crate::vault::Applied, loaded_prefs: Option<(crate::settings::Prefs, crate::keys::Keymap)>) {
        self.vault_synced_at = Some(SystemTime::now());
        if !applied.mailboxes_added.is_empty() {
            let n = applied.mailboxes_added.len();
            self.notice = Some((
                format!(
                    "{n} mailbox{} arrived from your other Mac. Sign in to {} once on this Mac to start syncing mail.",
                    if n == 1 { "" } else { "es" },
                    if n == 1 { "it" } else { "each" }
                ),
                false,
            ));
        }
        if applied.changes > 0 {
            if let Some((prefs, keymap)) = loaded_prefs {
                self.prefs = prefs;
                self.set_keymap_loaded(keymap);
            }
            self.request_snapshot(crate::store_service::Scope::ALL);
        }
    }

    /// The cloud can't be reached: carry on with the cached plan and say so.
    pub fn working_offline(&mut self, cached: Option<crate::account::CachedMe>, now: i64) {
        let cached_at = cached.as_ref().map(|c| c.at).or(self.plan_refresh.cached_at).or(self.plan_refresh.last_live_check_at);
        self.plan_refresh.cached_at = cached_at;
        self.plan_refresh.error = Some(crate::account::offline_plan_error(cached_at, now, self.plan_refresh.effective_offset()));
        if let Some(c) = cached {
            self.offline = Some((c.days_offline(now), c.grace_days_left(now)));
            if self.me.is_none() {
                self.me = Some(c.me);
            }
        } else {
            self.offline = Some((0, 30));
        }
    }

    pub fn open_add_account(&mut self) {
        crate::worker::cancel_add_oauth();
        self.add = AddAccount::default();
        self.sheet = Some(Sheet::AddAccount);
    }

    /// Marks `id` as syncing for `reason` while keeping raw `syncing_accounts` up to date.
    pub fn start_sync(&mut self, id: &AccountId, reason: SyncReason) {
        let was_user = self.has_user_sync();
        self.syncing_accounts.insert(id.clone());
        self.sync_reasons.entry(id.clone()).or_default().set(reason, true);
        if reason == SyncReason::User && !was_user {
            self.sys.sync_user_started_at = None;
            self.sys.sync_user_visible = false;
        }
        if reason != SyncReason::Background {
            self.sync_errors.retain(|(a, _)| a != id);
        }
    }

    /// Ends the `reason` sync pass on `id`. Removes `id` from `syncing_accounts` only once no
    /// other sync reason remains active for that mailbox.
    pub fn finish_sync(&mut self, id: &AccountId, reason: SyncReason) {
        let mut keep = false;
        if let Some(r) = self.sync_reasons.get_mut(id) {
            r.set(reason, false);
            keep = r.any();
        }
        if !keep {
            self.sync_reasons.remove(id);
            self.syncing_accounts.remove(id);
        }
        if !self.has_user_sync() {
            self.sys.sync_user_started_at = None;
            self.sys.sync_user_visible = false;
        }
    }

    /// Clears all sync state for `id` (errors, account removal, or legacy `syncing(id, false)`).
    pub fn clear_sync(&mut self, id: &AccountId) {
        self.syncing_accounts.remove(id);
        self.sync_reasons.remove(id);
        if !self.has_user_sync() {
            self.sys.sync_user_started_at = None;
            self.sys.sync_user_visible = false;
        }
    }

    pub fn sync_error(&mut self, id: &AccountId, msg: String) {
        self.clear_sync(id);
        self.sync_errors.retain(|(a, _)| a != id);
        self.sync_errors.push((id.clone(), msg));
    }

    /// Whether any account is running an initial sync pass.
    pub fn has_initial_sync(&self) -> bool {
        self.sync_reasons.values().any(|r| r.initial)
    }

    /// Whether any account is running a visible initial backfill pass.
    pub fn has_initial_backfill(&self) -> bool {
        self.sync_reasons.values().any(|r| r.backfill)
    }

    /// Whether any account is running a user-initiated sync (⌘R, "Sync all", "Sync now", etc.).
    pub fn has_user_sync(&self) -> bool {
        self.sync_reasons.values().any(|r| r.user) || self.sys.check_all.as_ref().is_some_and(|c| c.active)
    }

    /// Whether a user-initiated sync has crossed the 2 s visibility threshold.
    pub fn user_sync_visible(&self) -> bool {
        self.has_user_sync() && self.sys.sync_user_visible
    }

    /// Whether the ⌘R "Checking N accounts…" drawer should be shown now.
    pub fn check_all_visible(&self) -> bool {
        self.sys.check_all.as_ref().is_some_and(|c| c.active) && self.sys.sync_user_visible
    }

    /// Whether historical backfill coverage progress should be shown (initial sync / backfill of
    /// a newly added mailbox only, not routine background backfill).
    pub fn backfill_visible(&self) -> bool {
        self.has_initial_sync() || self.has_initial_backfill() || (self.onboarding.first_inbox() && self.onboarding.sync_panel)
    }

    /// Whether sync activity for a specific account should be shown in the UI.
    pub fn sync_visible_for(&self, id: &AccountId) -> bool {
        let Some(r) = self.sync_reasons.get(id) else {
            return false;
        };
        r.initial || r.backfill || (r.user && self.sys.sync_user_visible)
    }

    /// Whether any sync progress indicator should be visible in the UI right now.
    ///
    /// True only when the user needs to know or wait:
    /// 1. Initial sync or initial backfill of a newly added mailbox;
    /// 2. A user-initiated sync still running after the 2 s threshold (driven by `poll` time);
    /// 3. The onboarding first-sync panel while mail is arriving.
    ///
    /// Routine background syncs (delta polls, IDLE/push catch-up, periodic refresh, background
    /// backfill after first sync completes) return `false`.
    pub fn sync_visible(&self) -> bool {
        self.has_initial_sync()
            || self.has_initial_backfill()
            || self.user_sync_visible()
            || (self.onboarding.first_inbox() && self.onboarding.sync_panel)
    }

    /// Bucket of the last completed sync evaluated at `now`.
    pub(crate) fn last_sync_bucket_at(&self, now: SystemTime) -> SyncLabelBucket {
        let ago = self.sys.last_sync_ago_secs.or_else(|| self.last_sync.map(|t| now.duration_since(t).map(|d| d.as_secs()).unwrap_or(0)));
        SyncLabelBucket::from_ago_secs(ago)
    }

    /// Relative time of the last completed sync evaluated at `now`.
    pub(crate) fn last_sync_label_at(&self, now: SystemTime) -> String {
        self.last_sync_bucket_at(now).label()
    }

    /// Relative time of the last completed sync ("synced just now", "synced 2m ago", …).
    pub fn last_sync_label(&self) -> String {
        self.last_sync_label_at(SystemTime::now())
    }

    pub fn account(&self, id: &AccountId) -> Option<&Account> {
        self.accounts.iter().find(|a| &a.id == id)
    }

    pub fn selected_item(&self) -> Option<&ListItem> {
        self.selected.and_then(|i| self.items.get(i))
    }

    /// Every email address owned by this user across connected accounts and aliases.
    pub fn own_emails(&self) -> Vec<String> {
        let mut out = Vec::new();
        for a in &self.accounts {
            out.push(a.email.clone());
            out.extend(a.aliases.iter().cloned());
        }
        out
    }

    /// Whether `it` matches the deterministic Needs-reply heuristic (not AI).
    #[allow(dead_code)]
    pub fn item_needs_reply(&self, it: &ListItem) -> bool {
        let own = self.own_emails();
        pm_store::is_needs_reply(&it.meta, &own, false)
    }

    /// Whether every item in `self.items` is visible with no active filter predicates.
    fn is_unfiltered(&self) -> bool {
        if self.searching() {
            return self.inbox.account_filter.is_empty();
        }
        let snooze_filtered = self.folder == Folder::Snoozed && self.inbox.snooze_filter != crate::inbox_view::SnoozeFilter::All;
        !self.unread_only
            && !self.attachments_only
            && !self.inbox.needs_reply_only
            && !self.inbox.merged_only
            && self.inbox.account_filter.is_empty()
            && !snooze_filtered
            && self.inbox.folder_subfilter.is_none()
    }

    /// Indices of `items` the list shows under the active chip, account, snooze and folder filters.
    pub fn visible(&self) -> Vec<usize> {
        if self.is_unfiltered() {
            return (0..self.items.len()).collect();
        }
        if self.searching() {
            return (0..self.items.len()).filter(|&n| self.inbox.account_filter.contains(&self.items[n].meta.account)).collect();
        }
        let snooze_filtered = self.folder == Folder::Snoozed && self.inbox.snooze_filter != crate::inbox_view::SnoozeFilter::All;
        let own = self.inbox.needs_reply_only.then(|| self.own_emails());
        let now = if snooze_filtered { self.now_secs() } else { 0 };
        (0..self.items.len())
            .filter(|&n| {
                let it = &self.items[n];
                let m = &it.meta;
                if self.unread_only && !m.unread() {
                    return false;
                }
                if self.attachments_only && !m.has_attachments {
                    return false;
                }
                if let Some(own) = own.as_deref()
                    && !pm_store::is_needs_reply(m, own, false)
                {
                    return false;
                }
                if self.inbox.merged_only && !self.inbox.merged_info.get(&m.id).is_some_and(pm_store::MergedConversation::is_cross_account)
                {
                    return false;
                }
                if !self.inbox.account_filter.is_empty() && !self.inbox.account_filter.contains(&m.account) {
                    return false;
                }
                if self.folder == Folder::Snoozed {
                    match self.inbox.snooze_filter {
                        crate::inbox_view::SnoozeFilter::All => {}
                        crate::inbox_view::SnoozeFilter::Next72h => {
                            if let Some(&until) = self.inbox.snoozed_until.get(&m.id)
                                && until > now + 72 * 3600
                            {
                                return false;
                            }
                        }
                        crate::inbox_view::SnoozeFilter::ScheduledSend => return false,
                    }
                }
                if let Some(sub) = &self.inbox.folder_subfilter {
                    let has_tag = self.inbox.row_tags.get(&m.id).is_some_and(|tags| tags.iter().any(|t| t.label == *sub));
                    let sender_match = m.from.as_ref().is_some_and(|f| f.display().contains(sub.as_str()));
                    if !has_tag && !sender_match {
                        return false;
                    }
                }
                true
            })
            .collect()
    }

    pub fn folder_title(&self) -> String {
        match &self.folder {
            Folder::AllInboxes => "All Inboxes".into(),
            Folder::NeedsReply => "Needs reply".into(),
            Folder::Starred => "Starred".into(),
            Folder::Role(MailboxRole::Sent) => "Sent".into(),
            Folder::Role(MailboxRole::Drafts) => "Drafts".into(),
            Folder::Role(r) => format!("{r:?}"),
            Folder::Account(a) => self.account(a).map(|a| a.label().to_owned()).unwrap_or_else(|| "Inbox".into()),
            Folder::Mailbox { name, .. } => name.clone(),
            Folder::SmartView(sv) => sv.title().into(),
            Folder::Search(_) => "Search".into(),
            Folder::Snoozed => "Snoozed".into(),
            Folder::Outbox => "Outbox".into(),
        }
    }

    pub fn set_folder(&mut self, f: Folder) {
        self.set_folder_keep(f, None);
    }

    pub fn set_folder_keep(&mut self, f: Folder, keep: Option<MessageId>) {
        self.fx.exit = crate::motion::RowExit::Fade;
        self.folder = f.clone();
        self.selected = None;
        self.body = Body::default();
        self.inbox.clear_bulk();
        self.inbox.folder_total = None;
        self.inbox.folder_subfilter = None;
        self.inbox.needs_reply_only = false;
        self.inbox.merged_only = false;
        self.unread_only = false;
        self.attachments_only = false;
        self.inbox.group_by = match f {
            Folder::NeedsReply => crate::inbox_view::GroupBy::Account,
            _ => crate::inbox_view::GroupBy::Date,
        };
        if self.sample {
            let own = self.own_emails();
            match &self.folder {
                Folder::Snoozed => {
                    self.items =
                        self.sample_items.iter().filter(|it| self.inbox.snoozed_until.contains_key(&it.meta.id)).cloned().collect();
                    self.items.sort_by_key(|it| self.inbox.snoozed_until.get(&it.meta.id).copied().unwrap_or(i64::MAX));
                }
                Folder::NeedsReply => {
                    self.items = self.sample_items.iter().filter(|it| pm_store::is_needs_reply(&it.meta, &own, false)).cloned().collect();
                    self.sort_items_for_grouping();
                }
                Folder::Starred => {
                    self.items = self.sample_items.iter().filter(|it| it.meta.flags.flagged).cloned().collect();
                }
                Folder::Account(a) => {
                    self.items = self.sample_items.iter().filter(|it| &it.meta.account == a).cloned().collect();
                }
                Folder::Mailbox { account, mailbox, .. } => {
                    let exact: Vec<ListItem> = self.sample_items.iter().filter(|it| &it.meta.mailbox == mailbox).cloned().collect();
                    self.items = if exact.is_empty() {
                        self.sample_items.iter().filter(|it| &it.meta.account == account).cloned().collect()
                    } else {
                        exact
                    };
                }
                Folder::SmartView(pm_store::SmartView::FollowUps) => {
                    self.items.clear();
                    self.inbox.selected_follow_up = self.inbox.follow_ups.first().map(|fu| fu.id.clone());
                }
                Folder::SmartView(sv) => {
                    self.items = self.sample_items.iter().filter(|it| pm_store::matches_smart_view(*sv, it, &own)).cloned().collect();
                }
                Folder::Search(_) => {}
                Folder::Outbox => {
                    self.sys.outbox_selected = (!self.sys.outbox.is_empty()).then_some(0);
                }
                Folder::AllInboxes => {
                    self.items = self.sample_items.iter().filter(|it| self.account_in_all_inboxes(&it.meta.account)).cloned().collect();
                }
                Folder::Role(_) => {
                    self.items = self.sample_items.clone();
                }
            }
            self.bump_list_version();
            if !self.items.is_empty() {
                self.select(0);
            }
            return;
        }
        self.search_latest.cancel();
        self.bump_list_seq();
        let write_seq = self.store_service().map(|s| s.current_ui_write_seq()).unwrap_or(0);
        self.request_snapshot_keep(crate::store_service::Scope::LIST_AND_BODY, keep, write_seq);
    }

    /// Re-orders `self.items` to match `self.inbox.group_by` (Account vs Date).
    pub fn sort_items_for_grouping(&mut self) {
        match self.inbox.group_by {
            crate::inbox_view::GroupBy::Date => {
                self.items.sort_by_key(|it| std::cmp::Reverse(it.meta.date));
            }
            crate::inbox_view::GroupBy::Account => {
                let order: std::collections::HashMap<AccountId, usize> =
                    self.accounts.iter().enumerate().map(|(idx, a)| (a.id.clone(), idx)).collect();
                self.items.sort_by_key(|it| (order.get(&it.meta.account).copied().unwrap_or(usize::MAX), std::cmp::Reverse(it.meta.date)));
            }
        }
    }

    /// Queues an asynchronous full snapshot from the off-thread store service (zero UI-thread SQL).
    #[allow(dead_code)]
    pub fn reload_from_store(&mut self) {
        self.request_snapshot(crate::store_service::Scope::ALL);
    }

    /// Requests a scoped asynchronous snapshot from the store service thread; answers land via
    /// `AppHandle::update` -> [`AppState::apply_snapshot`].
    pub fn request_snapshot(&mut self, scope: crate::store_service::Scope) {
        let write_seq = self.store_service().map(|s| s.current_ui_write_seq()).unwrap_or(0);
        let keep = self.selected_item().map(|i| i.meta.id.clone());
        self.request_snapshot_internal(scope, keep, write_seq, false, None, false);
    }

    pub fn request_snapshot_with_write_seq(&mut self, scope: crate::store_service::Scope, ui_write_seq: u64) {
        let keep = self.selected_item().map(|i| i.meta.id.clone());
        self.request_snapshot_internal(scope, keep, ui_write_seq, false, None, false);
    }

    pub fn request_snapshot_keep(&mut self, scope: crate::store_service::Scope, keep: Option<MessageId>, ui_write_seq: u64) {
        self.request_snapshot_internal(scope, keep, ui_write_seq, false, None, false);
    }

    pub(crate) fn request_body_snapshot(&mut self, msg_id: MessageId) {
        let write_seq = self.store_service().map(|s| s.current_ui_write_seq()).unwrap_or(0);
        self.request_snapshot_internal(crate::store_service::Scope::BODY, Some(msg_id), write_seq, false, None, true);
    }

    fn request_snapshot_internal(
        &mut self,
        scope: crate::store_service::Scope,
        keep_selected: Option<MessageId>,
        ui_write_seq: u64,
        track_arrivals: bool,
        arrivals_before: Option<(MessageId, usize)>,
        force_body: bool,
    ) {
        if self.sample {
            return;
        }
        let Some(svc) = self.store_service() else { return };
        let selected_item = self.selected_item().cloned();
        let selected_is_cross_account = selected_item.as_ref().is_some_and(|it| {
            self.inbox.merged_mode && self.inbox.merged_info.get(&it.meta.id).is_some_and(pm_store::MergedConversation::is_cross_account)
        });
        let offset = if self.clock_now.is_some() || self.sample { time::UtcOffset::UTC } else { crate::snooze::local_offset() };
        let excluded_all_inboxes_keys: HashSet<String> =
            self.prefs.account_prefs.iter().filter(|(_, p)| !p.in_all_inboxes).map(|(k, _)| k.clone()).collect();
        let req = crate::store_service::SnapshotRequest {
            scope,
            folder: self.folder.clone(),
            merged_mode: self.inbox.merged_mode,
            account_filter: self.inbox.account_filter.clone(),
            search_sort: self.search_ui.sort,
            keep_selected,
            selected_item,
            loaded_body_id: self.body.id.clone(),
            selected_is_cross_account,
            list_seq: self.store_list_seq,
            ui_write_seq,
            track_arrivals,
            arrivals_before,
            remote_images_loaded: self.reader.remote_images_loaded.clone(),
            own_emails: self.own_emails(),
            now: self.now_secs(),
            offset,
            accounts_for_search: self.accounts.clone(),
            search_ui_for_search: self.search_ui.clone(),
            excluded_all_inboxes_keys,
            force_body,
        };
        svc.request_snapshot(req);
    }

    /// Applies a counts/metadata snapshot produced off the main thread.
    pub fn apply_counts_snapshot(&mut self, c: crate::store_service::CountsSnapshot) {
        self.accounts = c.accounts;
        self.sys.push_states = c.push_states;
        self.bump_list_version();
        let prev_parents = std::mem::take(&mut self.shared.parents);
        for (pid, mut meta) in c.shared_parents {
            if let Some(prev) = prev_parents.get(&pid) {
                meta.banner_dismissed |= prev.banner_dismissed;
                if !meta.has_shared_scopes
                    && matches!(
                        prev.consent,
                        crate::shared::SharedConsentState::Waiting { .. }
                            | crate::shared::SharedConsentState::NeedsAdmin { .. }
                            | crate::shared::SharedConsentState::Failed(_)
                    )
                {
                    meta.consent = prev.consent.clone();
                }
            }
            self.shared.parents.insert(pid, meta);
        }
        self.shared.sidebar_collapsed.retain(|id, _| self.accounts.iter().any(|a| &a.id == id));
        for (pid, collapsed) in c.shared_collapsed {
            self.shared.sidebar_collapsed.entry(pid).or_insert(collapsed);
        }
        self.inbox.mailboxes = c.mailboxes;
        self.inbox.folder_orders = c.folder_orders;
        self.account_identities = c.identities;
        self.gmail_send_as = c.gmail_send_as;
        self.inbox.follow_ups = c.follow_ups;
        self.inbox.scheduled_drafts = c.scheduled_drafts;
        self.inbox.needs_reply_count = c.needs_reply_count;
        self.inbox.snoozed_count = c.snoozed_count;
        self.inbox.starred_count = c.starred_count;
        self.inbox.drafts_count = c.drafts_count;
        self.inbox.account_unreads = c.account_unreads;
        self.inbox.smart_counts = c.smart_counts;
        self.unread = c.unread;
        self.sys.outbox = c.outbox;
        if self.folder == Folder::Outbox {
            self.sys.outbox_selected =
                self.sys.outbox_selected.filter(|&n| n < self.sys.outbox.len()).or((!self.sys.outbox.is_empty()).then_some(0));
        }
        self.snoozed_items = c.snoozed_items;
        self.search_ui.indexed_total = c.indexed_total;
        self.search_ui.saved = c.saved_searches;
        self.coverage = c.coverage;
        self.contacts = c.contacts;
        self.templates = c.templates;
        self.reader.remote_image_allowlist = c.remote_image_allowlist;
        if self.folder == Folder::SmartView(pm_store::SmartView::FollowUps) && self.inbox.selected_follow_up.is_none() {
            self.inbox.selected_follow_up = self.inbox.follow_ups.first().map(|f| f.id.clone());
        }
    }

    /// Applies an off-thread [`SnapshotPayload`] onto `AppState` (zero SQL on the UI thread).
    pub fn apply_snapshot(&mut self, payload: crate::store_service::SnapshotPayload, tx: &mut rune::Tx) {
        if let Some(counts) = payload.counts {
            self.apply_counts_snapshot(counts);
        }
        let current_write_seq = self.store_service().map(|s| s.current_ui_write_seq()).unwrap_or(0);
        let mut list_applied = false;
        if let Some(list) = payload.list {
            let folder_ok = list.folder == self.folder && list.list_seq >= self.store_list_seq;
            let write_ok = list.ui_write_seq >= current_write_seq;
            if folder_ok && write_ok {
                list_applied = true;
                self.inbox.merged_info = list.merged_info;
                self.inbox.snoozed_until = list.snoozed_until;
                self.inbox.folder_total = list.folder_total;
                if let Some(sm) = list.search_meta {
                    self.search_ui.elapsed_ms = sm.elapsed_ms;
                    self.search_ui.did_you_mean = sm.did_you_mean;
                    self.search_ui.facets = sm.facets;
                }
                if let Some(outbox) = list.outbox_override {
                    self.sys.outbox = outbox;
                    if self.folder == Folder::Outbox {
                        self.sys.outbox_selected =
                            self.sys.outbox_selected.filter(|&n| n < self.sys.outbox.len()).or((!self.sys.outbox.is_empty()).then_some(0));
                    }
                }
                if let Some(follow_ups) = list.follow_ups_override {
                    self.inbox.follow_ups = follow_ups;
                }
                if self.folder == Folder::SmartView(pm_store::SmartView::FollowUps) && self.inbox.selected_follow_up.is_none() {
                    self.inbox.selected_follow_up = self.inbox.follow_ups.first().map(|f| f.id.clone());
                }
                let keep = list.keep_selected.or_else(|| self.selected_item().map(|i| i.meta.id.clone()));
                self.items = list.items;
                self.bump_list_version();
                if self.folder == Folder::NeedsReply {
                    self.sort_items_for_grouping();
                }
                self.selected = keep.and_then(|id| self.items.iter().position(|i| i.meta.id == id)).or(if self.items.is_empty() {
                    None
                } else {
                    Some(0)
                });
                if list.track_arrivals
                    && let Some((before, had)) = list.arrivals_before
                    && had > 0
                {
                    let new: Vec<MessageId> = self.items.iter().take_while(|i| i.meta.id != before).map(|i| i.meta.id.clone()).collect();
                    if !new.is_empty() {
                        self.fx.next();
                        self.fx.exit = crate::motion::RowExit::Fade;
                        self.fx.arrived = new;
                        tx.animated();
                        tx.scroll_to("list-scroll", 0.0, 0.0);
                    }
                }
            }
        }
        if payload.clear_body && payload.body_for_write_seq >= current_write_seq && self.selected_item().is_none() {
            self.body = Body::default();
            self.reader.reset_for_message();
            self.reader.loading_sig = None;
        } else if let Some(prepared) = payload.body
            && payload.body_for_write_seq >= current_write_seq
        {
            if self.selected_item().is_some_and(|it| it.meta.id == prepared.item.meta.id) {
                self.apply_prepared_reader_body(prepared, true);
            } else if let Some(cached) = prepared.into_cached()
                && !self.reader.body_cache.contains(&cached.id)
            {
                self.reader.body_cache.insert(cached);
            }
        } else if list_applied
            && let Some(cur) = self.selected_item()
            && self.body.id.as_ref() != Some(&cur.meta.id)
        {
            self.request_selected_body();
        }
        if self.phase == Phase::Inbox
            && !self.inbox.show_briefing
            && !self.inbox.briefing_dismissed
            && matches!(self.ai.briefing, crate::ai::BriefingState::Idle)
        {
            self.maybe_start_briefing();
        }
    }

    pub fn resolve_pending_undo_op(&mut self, token: u64, op: i64, what: &'static str) {
        if let Some(slot) = self.undo.iter_mut().find(|u| matches!(u, Undo::PendingOp { token: t, .. } if *t == token)) {
            *slot = Undo::Op { op, what };
        }
        if let Some(p) = self.macos.copy_progress.as_mut()
            && p.op_id.is_none()
        {
            p.op_id = Some(op);
        }
    }

    pub fn resolve_pending_undo_batch(&mut self, token: u64, ops: Vec<i64>, what: String) {
        if let Some(slot) = self.undo.iter_mut().find(|u| matches!(u, Undo::PendingBatch { token: t, .. } if *t == token)) {
            *slot = Undo::BatchOps { ops, what };
        }
    }

    pub fn drop_pending_undo(&mut self, token: u64) {
        self.undo.retain(|u| !matches!(u, Undo::PendingOp { token: t, .. } | Undo::PendingBatch { token: t, .. } if *t == token));
    }

    /// Reloads the list after a sync and marks rows new above the old first one as arrivals
    /// (they enter from −10 pt with a flash of accent hairline). In sample mode returns whether
    /// any arrived immediately; in live mode schedules an async snapshot whose callback plays the
    /// arrival motion.
    pub fn reload_arrivals(&mut self) -> bool {
        if self.sample {
            return self.sample_arrival();
        }
        let arrivals_before = self.items.first().map(|i| (i.meta.id.clone(), self.items.len()));
        let write_seq = self.store_service().map(|s| s.current_ui_write_seq()).unwrap_or(0);
        let keep = self.selected_item().map(|i| i.meta.id.clone());
        self.request_snapshot_internal(crate::store_service::Scope::ALL, keep, write_seq, true, arrivals_before, false);
        false
    }

    /// Sample runs: a new message lands at the top, as a sync would bring it (the `arrive`
    /// scene plays it on F12 for recordings).
    fn sample_arrival(&mut self) -> bool {
        let Some(mut it) = self.sample_items.get(1).cloned() else { return false };
        let n = self.items.len() as u32 + 1000;
        it.meta.id = MessageId::imap(&it.meta.mailbox, 9, n);
        it.meta.thread = pm_core::ThreadId::new(it.meta.id.as_str());
        it.meta.date = crate::sample::now();
        it.meta.from = Some(pm_core::Address::new(Some("Nina Okoro"), "nina@lakeside.example"));
        it.meta.subject = "Signed contract attached".into();
        it.meta.snippet = "Countersigned copy attached. Kick-off on the 14th works for us.".into();
        it.meta.flags.seen = false;
        let sel = self.selected.map(|k| k + 1);
        self.items.insert(0, it.clone());
        self.bump_list_version();
        self.selected = sel;
        self.unread += 1;
        self.fx.next();
        self.fx.unread_rose = true;
        self.fx.exit = crate::motion::RowExit::Fade;
        self.fx.arrived = vec![it.meta.id];
        true
    }

    pub fn body_loaded(&mut self, id: &MessageId) {
        self.reader.body_cache.remove(id);
        if self.selected_item().is_some_and(|i| &i.meta.id == id) {
            self.body.id = None;
            self.reader.loaded_sig = None;
            self.reader.loading_sig = None;
            self.request_selected_body();
        }
    }

    pub fn select(&mut self, idx: usize) {
        if idx >= self.items.len() {
            return;
        }
        self.selected = Some(idx);
        if self.sample {
            self.body = crate::sample::body(&self.items[idx]);
            crate::sample::apply_reader(self, idx);
            self.schedule_land_on_open();
            return;
        }
        self.request_selected_body();
    }
}

// ───────────────────────────── snooze ─────────────────────────────

impl AppState {
    /// `h`: the snooze picker for the selected message(s).
    pub fn open_snooze(&mut self) {
        self.open_snooze_anchored("snooze".into());
    }

    /// Opens the snooze popover anchored to a toolbar button or a row's return-time pill.
    pub fn open_snooze_anchored(&mut self, anchor: String) {
        if self.selected_item().is_some() || self.has_bulk_selection() {
            self.inbox.snooze_anchor = Some(anchor);
            self.inbox.snooze_custom_open = false;
            self.sheet = Some(Sheet::Snooze);
        }
    }

    /// Sample scenes use UTC so snapshots don't depend on the Mac's time zone.
    pub fn snooze_offset(&self) -> time::UtcOffset {
        if self.sample { time::UtcOffset::UTC } else { crate::snooze::local_offset() }
    }

    pub fn snooze_presets(&self) -> Vec<crate::snooze::Preset> {
        crate::snooze::presets(self.now_secs(), self.snooze_offset())
    }

    /// Snoozes the selected message (or bulk selection) until `until`: it leaves the inbox and
    /// comes back unread.
    pub fn snooze_selected(&mut self, until: i64) {
        self.sheet = None;
        self.inbox.snooze_custom_open = false;
        if self.has_bulk_selection() {
            self.bulk_snooze(until);
            return;
        }
        let Some(idx) = self.selected else { return };
        let Some(item) = self.items.get(idx).cloned() else { return };
        let when = crate::snooze::until_label(until, self.now_secs(), self.snooze_offset());
        let n = self.fx.next();
        self.fx.exit = crate::motion::RowExit::Fold;
        self.fx.snooze = n;
        self.fx.haptics.push(crate::motion::haptic::SNOOZE);
        self.toast(&format!("Snoozed until {when}"));
        if self.sample {
            if self.folder == Folder::Snoozed {
                self.inbox.snoozed_until.insert(item.meta.id.clone(), until);
                self.items.sort_by_key(|it| self.inbox.snoozed_until.get(&it.meta.id).copied().unwrap_or(i64::MAX));
                self.selected = self.items.iter().position(|it| it.meta.id == item.meta.id);
                self.notice = Some((format!("Rescheduled until {when}"), false));
                return;
            }
            self.undo.push(Undo::Sample { index: idx, item: Box::new(item.clone()), what: "Snoozed" });
            self.inbox.snoozed_until.insert(item.meta.id.clone(), until);
            self.inbox.snoozed_count += 1;
            self.items.remove(idx);
            self.bump_list_version();
            self.after_remove(idx);
            self.notice = Some((format!("Snoozed until {when} · z to undo"), false));
            return;
        }
        let Some(svc) = self.store_service() else { return };
        let write_seq = svc.begin_ui_write();
        self.undo.push(Undo::Snooze { message: item.meta.id.clone() });
        if self.folder == Folder::Snoozed {
            self.inbox.snoozed_until.insert(item.meta.id.clone(), until);
            self.items.sort_by_key(|it| self.inbox.snoozed_until.get(&it.meta.id).copied().unwrap_or(i64::MAX));
            self.bump_list_version();
            self.selected = self.items.iter().position(|it| it.meta.id == item.meta.id);
            self.notice = Some((format!("Rescheduled until {when}"), false));
        } else {
            self.inbox.snoozed_until.insert(item.meta.id.clone(), until);
            self.inbox.snoozed_count += 1;
            if item.meta.unread() {
                self.unread = self.unread.saturating_sub(1);
            }
            self.items.remove(idx);
            self.bump_list_version();
            self.after_remove(idx);
            if self.selected.is_some() {
                self.request_snapshot(crate::store_service::Scope::BODY);
            }
            self.notice = Some((format!("Snoozed until {when} · z to undo"), false));
        }
        svc.send_write(crate::store_service::WriteCmd::Snooze { write_seq, msg_id: item.meta.id, until, now: self.now_secs() });
    }

    /// Parses custom date/time fields in the snooze popover and applies the snooze.
    pub fn snooze_custom_apply(&mut self) {
        let off = self.snooze_offset();
        if let Some(until) =
            crate::inbox_view::parse_custom_datetime(&self.inbox.snooze_custom_date.text, &self.inbox.snooze_custom_time.text, off)
            && until > self.now_secs()
        {
            self.snooze_selected(until);
        } else {
            self.notice = Some(("Enter a future date (YYYY-MM-DD) and time (HH:MM)".into(), true));
        }
    }

    /// Unsnoozes the selected snoozed message (or bulk selection) immediately back to Inbox.
    pub fn unsnooze_selected(&mut self) {
        self.sheet = None;
        if self.has_bulk_selection() {
            let ids = self.collect_selected_loaded_ids();
            if ids.is_empty() {
                return;
            }
            let n = ids.len();
            let what = format!("Unsnoozed {} thread{}", crate::inbox_view::format_thousands(n), if n == 1 { "" } else { "s" });
            self.fx.next();
            self.fx.exit = crate::motion::RowExit::Slide;
            if self.sample {
                let id_set: std::collections::HashSet<&MessageId> = ids.iter().collect();
                for id in &ids {
                    self.inbox.snoozed_until.remove(id);
                }
                self.inbox.snoozed_count = self.inbox.snoozed_count.saturating_sub(n as u32);
                self.snoozed_items.retain(|(it, _)| !id_set.contains(&it.meta.id));
                if self.folder == Folder::Snoozed {
                    self.items.retain(|it| !id_set.contains(&it.meta.id));
                    self.bump_list_version();
                    self.after_remove(0);
                }
                self.inbox.clear_bulk();
                self.toast(&what);
                self.notice = Some((what, false));
                return;
            }
            let Some(svc) = self.store_service() else { return };
            let write_seq = svc.begin_ui_write();
            let id_set: std::collections::HashSet<&MessageId> = ids.iter().collect();
            for id in &ids {
                self.inbox.snoozed_until.remove(id);
            }
            self.inbox.snoozed_count = self.inbox.snoozed_count.saturating_sub(n as u32);
            self.snoozed_items.retain(|(it, _)| !id_set.contains(&it.meta.id));
            if self.folder == Folder::Snoozed {
                self.items.retain(|it| !id_set.contains(&it.meta.id));
                self.bump_list_version();
                self.after_remove(0);
                if self.selected.is_some() {
                    self.request_snapshot(crate::store_service::Scope::BODY);
                }
            }
            self.inbox.clear_bulk();
            self.toast(&what);
            self.notice = Some((what, false));
            svc.send_write(crate::store_service::WriteCmd::UnsnoozeBatch { write_seq, ids });
            return;
        }
        let Some(idx) = self.selected else { return };
        let Some(item) = self.items.get(idx).cloned() else { return };
        if self.sample {
            self.inbox.snoozed_until.remove(&item.meta.id);
            self.inbox.snoozed_count = self.inbox.snoozed_count.saturating_sub(1);
            self.snoozed_items.retain(|(it, _)| it.meta.id != item.meta.id);
            if self.folder == Folder::Snoozed {
                self.items.remove(idx);
                self.bump_list_version();
                self.after_remove(idx);
            }
            self.notice = Some(("Unsnoozed to All Inboxes".into(), false));
            return;
        }
        let Some(svc) = self.store_service() else { return };
        let write_seq = svc.begin_ui_write();
        self.inbox.snoozed_until.remove(&item.meta.id);
        self.inbox.snoozed_count = self.inbox.snoozed_count.saturating_sub(1);
        self.snoozed_items.retain(|(it, _)| it.meta.id != item.meta.id);
        if self.folder == Folder::Snoozed {
            self.items.remove(idx);
            self.bump_list_version();
            self.after_remove(idx);
            if self.selected.is_some() {
                self.request_snapshot(crate::store_service::Scope::BODY);
            }
        }
        self.notice = Some(("Unsnoozed to All Inboxes".into(), false));
        svc.send_write(crate::store_service::WriteCmd::Unsnooze { write_seq, msg_id: item.meta.id, keep_selected: None, is_undo: false });
    }

    /// Snoozes ended: they're back in the inbox.
    pub fn snoozes_woke(&mut self, n: usize) {
        if n > 0 {
            self.notice = Some((format!("{n} snoozed message{} back in your inbox", if n == 1 { " is" } else { "s are" }), false));
        }
        self.request_snapshot(crate::store_service::Scope::LIST_AND_COUNTS);
    }

    /// Follow-up reminders came due without a reply: their threads resurfaced unread.
    pub fn follow_ups_woke(&mut self, n: usize) {
        if n > 0 {
            self.notice = Some((format!("{n} follow-up reminder{} resurfaced as unread", if n == 1 { "" } else { "s" }), false));
        }
        self.request_snapshot(crate::store_service::Scope::LIST_AND_COUNTS);
    }
}

// ───────────────────────────── search ─────────────────────────────

impl AppState {
    pub fn searching(&self) -> bool {
        matches!(self.folder, Folder::Search(_))
    }

    /// Opens the dedicated empty Search Suggest screen (`/` or `⌘F`).
    pub fn open_search_suggest(&mut self) {
        if !self.searching() && self.before_search.is_none() {
            if let Folder::Account(a) = &self.folder {
                self.search_ui.scope_account = Some(a.clone());
            }
            self.before_search = Some(self.folder.clone());
        }
        self.search_ui.open = true;
        self.search_ui.suggest_selected = 0;
        self.triage = None;
        self.account_hud = None;
    }

    /// Runs what's in the search field (live, as it's typed). An empty field returns to the
    /// Search Suggest screen if search is open, or to the previous folder otherwise.
    /// Live mode routes through `rune::Latest` with a 120 ms debounce and never triggers counts.
    pub fn run_search(&mut self) {
        let q = self.search.text.trim().to_owned();
        if q.is_empty() {
            self.search_latest.cancel();
            self.search_ui.did_you_mean = None;
            if self.search_ui.open {
                if self.searching() {
                    self.folder = self.before_search.clone().unwrap_or(Folder::AllInboxes);
                    self.bump_list_seq();
                }
                return;
            }
            if let Some(f) = self.before_search.take() {
                self.set_folder(f);
            }
            return;
        }
        if !self.searching() && self.before_search.is_none() {
            if let Folder::Account(a) = &self.folder {
                self.search_ui.scope_account = Some(a.clone());
            }
            self.before_search = Some(self.folder.clone());
        }
        self.search_ui.open = true;
        self.folder = Folder::Search(q.clone());
        self.inbox.clear_bulk();
        if self.sample {
            self.selected = None;
            self.body = Body::default();
            self.inbox.folder_total = None;
            let t0 = std::time::Instant::now();
            let now = self.now_secs();
            let parsed = pm_store::query::parse(&q);
            let mut hits: Vec<ListItem> = self
                .sample_items
                .iter()
                .filter(|i| {
                    if parsed.account.is_empty()
                        && let Some(scope) = &self.search_ui.scope_account
                        && &i.meta.account != scope
                    {
                        return false;
                    }
                    (self.inbox.account_filter.is_empty() || self.inbox.account_filter.contains(&i.meta.account))
                        && crate::search::sample_matches(&parsed, i, &self.accounts, now, &self.search_ui)
                })
                .cloned()
                .collect();
            if self.search_ui.sort == crate::search::SearchSort::Oldest {
                hits.reverse();
            }
            if self.search_ui.elapsed_ms == 0 {
                self.search_ui.elapsed_ms = t0.elapsed().as_millis().max(1) as u32;
            }
            self.search_ui.did_you_mean = if hits.is_empty() {
                crate::search::sample_did_you_mean(&q, &self.sample_items, &self.accounts, now, &self.search_ui)
            } else {
                None
            };
            self.search_ui.facets =
                crate::search::compute_facets(&q, &hits, Some(&self.sample_items), &self.accounts, now, &self.search_ui);
            self.items = hits;
            self.bump_list_version();
            if !self.items.is_empty() {
                self.select(0);
            }
            return;
        }
        self.bump_list_seq();
        let req = crate::store_service::SearchRequest {
            query: q,
            sort: self.search_ui.sort,
            account_filter: self.inbox.account_filter.clone(),
            now: self.now_secs(),
            accounts: self.accounts.clone(),
            search_ui: self.search_ui.clone(),
        };
        let key = req.key();
        let svc = self.store_service();
        self.search_latest.request_if_changed(&key, move |_| match svc {
            Some(s) => s.search_blocking(req),
            None => crate::store_service::run_search_blocking(req),
        });
    }

    /// Drains debounced off-thread search results from `search_latest` on `poll`.
    pub fn poll_search_results(&mut self) -> bool {
        let Some(maybe_out) = self.search_latest.take() else { return false };
        let Some(out) = maybe_out else { return false };
        let still_matches = matches!(&self.folder, Folder::Search(q) if q == &out.query)
            && self.search_ui.sort == out.sort
            && self.inbox.account_filter == out.account_filter
            && self.search_ui.scope_account == out.scope_account
            && self.search_ui.inbox_only == out.inbox_only;
        if !still_matches {
            return false;
        }
        let keep = self.selected_item().map(|i| i.meta.id.clone());
        self.inbox.merged_info.clear();
        self.inbox.snoozed_until.clear();
        self.inbox.folder_total = out.folder_total;
        self.search_ui.elapsed_ms = out.elapsed_ms;
        self.search_ui.did_you_mean = out.did_you_mean;
        self.search_ui.facets = out.facets;
        self.items = out.hits;
        self.bump_list_version();
        self.selected =
            keep.and_then(|id| self.items.iter().position(|i| i.meta.id == id)).or(if self.items.is_empty() { None } else { Some(0) });
        if let Some(idx) = self.selected {
            if self.body.id.as_ref() != Some(&self.items[idx].meta.id) {
                self.request_snapshot(crate::store_service::Scope::BODY);
            }
        } else {
            self.body = Body::default();
            self.reader.reset_for_message();
        }
        true
    }

    /// Escape in the field: clears it and goes back.
    pub fn close_search(&mut self) {
        self.search_latest.cancel();
        self.search = TextEdit::new("");
        self.search_ui.open = false;
        self.search_ui.did_you_mean = None;
        self.search_ui.scope_account = None;
        self.search_ui.inbox_only = false;
        if let Some(f) = self.before_search.take() {
            self.set_folder(f);
        } else if self.searching() {
            self.set_folder(Folder::AllInboxes);
        }
    }

    /// Search from the palette, a chip, or a recent/saved search: puts `q` in the field and runs it.
    pub fn search_for(&mut self, q: &str) {
        self.search_ui.open = true;
        self.search = TextEdit::new(q);
        self.run_search();
        if !q.trim().is_empty() {
            self.commit_recent_search();
        }
    }

    /// Commits the current search query to device-only recent search history.
    pub fn commit_recent_search(&mut self) {
        let q = self.search.text.trim().to_owned();
        if q.is_empty() {
            return;
        }
        let hits = self.search_ui.sample_total_hits.unwrap_or(self.items.len());
        self.search_ui.record_recent(&q, hits);
        if !self.sample {
            crate::worker::save_recent_searches(self.search_ui.recent.clone());
        }
    }

    /// Removes the recent search at `idx` (`⌘⌫` in search suggest).
    pub fn remove_recent_search(&mut self, idx: usize) {
        if self.search_ui.remove_recent(idx) && !self.sample {
            crate::worker::save_recent_searches(self.search_ui.recent.clone());
        }
    }

    /// Saves the current query as a Plus saved search (synced via the encrypted vault).
    pub fn save_current_search(&mut self) {
        let q = self.search.text.trim().to_owned();
        if q.is_empty() {
            return;
        }
        if !self.me.as_ref().is_some_and(|m| m.is_plus()) {
            let (name, blurb) = crate::account::features::SAVED_SEARCHES;
            self.limit = Some(crate::account::Limit::Feature { name, blurb });
            return;
        }
        let name = crate::search::SearchState::default_saved_name(&q);
        let saved = self.search_ui.upsert_saved(name.clone(), q);
        self.notice = Some((format!("Saved search “{name}”"), false));
        if !self.sample {
            crate::worker::save_saved_search(saved);
        }
    }

    /// Toggles or replaces a facet operator token in the search bar and re-runs search.
    pub fn apply_search_facet(&mut self, token: &str, replace_prefix: Option<&str>) {
        let cur = self.search.text.clone();
        let next = match replace_prefix {
            Some(pfx) => {
                let already = cur.split_whitespace().any(|t| t.eq_ignore_ascii_case(token));
                if already {
                    pm_store::query::set_operator(&cur, pfx, None)
                } else {
                    let val = token.strip_prefix(pfx).unwrap_or(token);
                    pm_store::query::set_operator(&cur, pfx, Some(val))
                }
            }
            None => pm_store::query::toggle_token(&cur, token),
        };
        self.search_ui.sample_total_hits = None;
        self.search_ui.sample_account_totals.clear();
        self.search = TextEdit::new(next);
        self.run_search();
    }

    /// Removes a single operator chip (`×`) from the active query and re-runs search.
    pub fn remove_search_chip(&mut self, raw_token: &str) {
        let next = pm_store::query::remove_token(&self.search.text, raw_token);
        self.search_ui.sample_total_hits = None;
        self.search_ui.sample_account_totals.clear();
        self.search = TextEdit::new(next);
        self.run_search();
    }

    /// Removes account/folder restrictions so a zero-result search expands across all mailboxes.
    pub fn expand_search_scope(&mut self) {
        self.search_ui.scope_account = None;
        self.search_ui.inbox_only = false;
        let expanded = pm_store::query::expand_scope(&self.search.text);
        self.search = TextEdit::new(expanded);
        self.run_search();
    }

    /// Closes search and opens the currently previewed message in the inbox.
    pub fn open_thread_from_search(&mut self) {
        let Some(target) = self.selected_item().map(|it| it.meta.id.clone()) else {
            self.close_search();
            return;
        };
        self.search = TextEdit::new("");
        self.search_ui.open = false;
        self.search_ui.did_you_mean = None;
        self.search_ui.scope_account = None;
        self.before_search = None;
        self.set_folder_keep(Folder::AllInboxes, Some(target.clone()));
        if self.sample
            && let Some(pos) = self.items.iter().position(|it| it.meta.id == target)
        {
            self.select(pos);
        }
    }
}

// ───────────────────────────── mail actions ─────────────────────────────

impl AppState {
    /// Applies `action` to the selected message (or bulk selection / merged conversation): the
    /// store changes at once, the op log carries it to the server, and `z` can take it back.
    pub fn act(&mut self, action: pm_core::MailAction) {
        if self.has_bulk_selection() {
            self.bulk_act(action);
            return;
        }
        let Some(idx) = self.selected else { return };
        let Some(item) = self.items.get(idx).cloned() else { return };
        // In merged conversations mode, moves/triage act on every participating thread ("closes both threads").
        if self.inbox.merged_mode
            && let Some(conv) = self.inbox.merged_info.get(&item.meta.id).cloned()
            && conv.message_ids.len() > 1
            && !self.sample
        {
            let Some(svc) = self.store_service() else { return };
            let what = format!("{} ({} threads)", action.describe(), conv.accounts.len());
            self.cue(&item.meta.id, &action);
            let token = svc.next_undo_token();
            let write_seq = svc.begin_ui_write();
            self.undo.push(Undo::PendingBatch { token, what: what.clone() });
            self.undo.truncate_front(50);
            self.notice = Some((format!("{what} · z to undo"), false));
            if action.moves() {
                self.inbox.merged_info.remove(&item.meta.id);
                if item.meta.unread() {
                    self.unread = self.unread.saturating_sub(1);
                }
                self.items.remove(idx);
                self.bump_list_version();
                self.after_remove(idx);
                if self.selected.is_some() {
                    self.request_snapshot(crate::store_service::Scope::BODY);
                }
            } else {
                self.items[idx].meta.flags = action.apply_flags(item.meta.flags);
                self.bump_list_version();
            }
            svc.send_write(crate::store_service::WriteCmd::ApplyBatchAction {
                token,
                write_seq,
                ids: conv.message_ids,
                action,
                now: crate::compose::now(),
                what,
            });
            return;
        }
        let what = action.describe();
        self.cue(&item.meta.id, &action);
        if self.sample {
            self.undo.push(Undo::Sample { index: idx, item: Box::new(item.clone()), what });
            if action.moves() {
                self.items.remove(idx);
                self.sample_items.retain(|it| it.meta.id != item.meta.id);
                self.after_remove(idx);
            } else {
                let flags = action.apply_flags(item.meta.flags);
                self.items[idx].meta.flags = flags;
                if let Some(orig) = self.sample_items.iter_mut().find(|it| it.meta.id == item.meta.id) {
                    orig.meta.flags = flags;
                }
            }
            self.bump_list_version();
            self.unread = self.items.iter().filter(|i| i.meta.unread()).count() as u32;
            self.inbox.starred_count = self.sample_items.iter().filter(|i| i.meta.flags.flagged).count() as u32;
            self.notice = Some((format!("{what} · z to undo"), false));
            return;
        }
        let Some(svc) = self.store_service() else { return };
        let token = svc.next_undo_token();
        let write_seq = svc.begin_ui_write();
        self.undo.push(Undo::PendingOp { token, what });
        self.undo.truncate_front(50);
        self.notice = Some((format!("{what} · z to undo"), false));
        if action.moves() {
            if item.meta.unread() {
                self.unread = self.unread.saturating_sub(1);
            }
            self.items.remove(idx);
            self.bump_list_version();
            self.after_remove(idx);
            if self.selected.is_some() {
                self.request_snapshot(crate::store_service::Scope::BODY);
            }
        } else {
            let was_unread = item.meta.unread();
            let was_starred = item.meta.flags.flagged;
            let flags = action.apply_flags(item.meta.flags);
            self.items[idx].meta.flags = flags;
            if was_unread && flags.seen {
                self.unread = self.unread.saturating_sub(1);
            } else if !was_unread && !flags.seen {
                self.unread = self.unread.saturating_add(1);
            }
            if was_starred && !flags.flagged {
                self.inbox.starred_count = self.inbox.starred_count.saturating_sub(1);
                if self.folder == Folder::Starred {
                    self.items.remove(idx);
                    self.after_remove(idx);
                    if self.selected.is_some() {
                        self.request_snapshot(crate::store_service::Scope::BODY);
                    }
                }
            } else if !was_starred && flags.flagged {
                self.inbox.starred_count = self.inbox.starred_count.saturating_add(1);
            }
            self.bump_list_version();
        }
        svc.send_write(crate::store_service::WriteCmd::ApplyAction {
            token,
            write_seq,
            msg_id: item.meta.id,
            action,
            now: crate::compose::now(),
            what,
        });
    }

    /// Leaves the motion cues for `action` on `id`: how the row leaves, what pops, the toast.
    fn cue(&mut self, id: &MessageId, action: &pm_core::MailAction) {
        use crate::motion::RowExit;
        let n = self.fx.next();
        self.fx.unread_rose = matches!(action, pm_core::MailAction::Seen { on: false });
        self.fx.exit = if action.moves() { RowExit::Slide } else { RowExit::Fade };
        match action {
            pm_core::MailAction::Flagged { on } => self.fx.star = Some((id.clone(), *on, n)),
            pm_core::MailAction::Seen { on } => self.fx.read = Some((id.clone(), !*on, n)),
            _ => {}
        }
        if action.moves() && (self.sample || !matches!(action, pm_core::MailAction::CopyThenArchive { .. })) {
            let who = self.selected_item().and_then(|it| it.meta.from.as_ref()).map(|f| f.display().to_owned()).unwrap_or_default();
            let what = action.describe();
            self.toast(&if who.is_empty() { what.to_owned() } else { format!("{what} · {who}") });
        }
    }

    /// Shows the undo toast for a triage action.
    pub fn toast(&mut self, what: &str) {
        self.fx.toast = Some(crate::motion::Toast {
            text: what.to_owned(),
            until: self.now_secs() + crate::motion::TOAST_SECS,
            shown: crate::motion::TOAST_SECS,
            seq: self.fx.seq,
            undoable: true,
        });
    }

    /// Shows a calm non-undoable status toast (e.g. after a live plan change).
    pub fn info_toast(&mut self, what: &str) {
        let seq = self.fx.next();
        self.fx.toast = Some(crate::motion::Toast {
            text: what.to_owned(),
            until: self.now_secs() + crate::motion::TOAST_SECS,
            shown: crate::motion::TOAST_SECS,
            seq,
            undoable: false,
        });
    }

    fn after_remove(&mut self, idx: usize) {
        self.selected = if self.items.is_empty() { None } else { Some(idx.min(self.items.len() - 1)) };
        self.body = match self.selected {
            Some(n) if self.sample => crate::sample::body(&self.items[n]),
            _ => Body::default(),
        };
        if self.sample && self.selected.is_some() {
            self.schedule_land_on_open();
        }
    }

    pub fn archive(&mut self) {
        if self.selected_mailbox_role() == Some(MailboxRole::Archive) {
            self.act(pm_core::MailAction::MoveToRole { role: MailboxRole::Inbox });
        } else {
            self.act(pm_core::MailAction::MoveToRole { role: MailboxRole::Archive });
        }
    }

    /// `#`: to Trash, or for good when it's already there (except Gmail, which empties Trash after 30 days).
    pub fn delete(&mut self) {
        if self.selected_mailbox_role() == Some(MailboxRole::Trash) {
            if self.selected_is_gmail_trash() {
                self.info_toast(pm_sync::gmail::UNSUPPORTED_EXPUNGE_MSG);
                return;
            }
            if self.has_bulk_selection() {
                let non_gmail: Vec<pm_core::MessageId> = self
                    .items
                    .iter()
                    .filter(|it| self.inbox.is_checked(&it.meta.id))
                    .filter(|it| self.account(&it.meta.account).is_none_or(|a| a.provider != pm_core::ProviderKind::Gmail))
                    .map(|it| it.meta.id.clone())
                    .collect();
                if non_gmail.len() < self.inbox.bulk_selected.len() {
                    for id in non_gmail {
                        self.act_on_message(&id, pm_core::MailAction::Expunge);
                    }
                    self.info_toast(pm_sync::gmail::UNSUPPORTED_EXPUNGE_MSG);
                    return;
                }
            }
            self.act(pm_core::MailAction::Expunge);
        } else {
            self.act(pm_core::MailAction::MoveToRole { role: MailboxRole::Trash });
        }
    }

    /// True when the active selection is in Trash and belongs solely to Gmail account(s), where
    /// permanent deletion is unavailable (GOOGLE_VERIFICATION.md §4 rule 6).
    pub fn selected_is_gmail_trash(&self) -> bool {
        if self.selected_mailbox_role() != Some(MailboxRole::Trash) {
            return false;
        }
        if self.has_bulk_selection() {
            let mut any = false;
            for it in self.items.iter().filter(|it| self.inbox.is_checked(&it.meta.id)) {
                any = true;
                if !self.account(&it.meta.account).is_some_and(|a| a.provider == pm_core::ProviderKind::Gmail) {
                    return false;
                }
            }
            return any;
        }
        self.selected_item().and_then(|it| self.account(&it.meta.account)).is_some_and(|a| a.provider == pm_core::ProviderKind::Gmail)
    }

    pub fn toggle_star(&mut self) {
        if self.has_bulk_selection() {
            let stats = self.bulk_summary_stats();
            let on = stats.any_unstarred;
            self.bulk_act(pm_core::MailAction::Flagged { on });
            return;
        }
        if let Some(it) = self.selected_item() {
            let on = !it.meta.flags.flagged;
            self.act(pm_core::MailAction::Flagged { on });
        }
    }

    pub fn toggle_read(&mut self) {
        if self.has_bulk_selection() {
            let stats = self.bulk_summary_stats();
            self.bulk_act(pm_core::MailAction::Seen { on: stats.any_unread });
            return;
        }
        if self.folder == Folder::Snoozed {
            self.unsnooze_selected();
            return;
        }
        if let Some(it) = self.selected_item() {
            let on = !it.meta.flags.seen;
            self.act(pm_core::MailAction::Seen { on });
        }
    }

    pub fn selected_mailbox_role(&self) -> Option<MailboxRole> {
        if let Folder::Role(role) = self.folder {
            return Some(role);
        }
        let it = self
            .selected_item()
            .or_else(|| self.has_bulk_selection().then(|| self.items.iter().find(|it| self.inbox.is_checked(&it.meta.id))).flatten())?;
        if self.sample {
            return Some(MailboxRole::Inbox);
        }
        self.inbox.mailboxes.iter().find(|m| m.id == it.meta.mailbox).map(|m| m.role)
    }

    /// `v`: the folder picker for the selected message (or bulk selection).
    pub fn open_move(&mut self) {
        let target_item =
            self.selected_item().cloned().or_else(|| self.items.iter().find(|it| self.inbox.is_checked(&it.meta.id)).cloned());
        let Some(it) = target_item else { return };
        let is_gmail = self.account(&it.meta.account).is_some_and(|a| a.provider == pm_core::ProviderKind::Gmail);
        self.move_targets = if self.sample {
            ["Archive", "Receipts", "Projects/Fernhill", "Junk", "Trash"]
                .iter()
                .map(|n| (pm_core::MailboxId::for_remote(&it.meta.account, n), (*n).to_owned()))
                .collect()
        } else {
            self.inbox
                .mailboxes
                .iter()
                .filter(|m| {
                    m.account == it.meta.account
                        && m.id != it.meta.mailbox
                        && !matches!(m.role, MailboxRole::Drafts | MailboxRole::All | MailboxRole::Flagged)
                })
                .map(|m| (m.id.clone(), if is_gmail { m.name.clone() } else { m.remote_name.clone() }))
                .collect()
        };
        self.sheet = Some(Sheet::Move);
    }

    pub fn move_to(&mut self, n: usize) {
        self.sheet = None;
        if let Some((id, _)) = self.move_targets.get(n).cloned() {
            self.act(pm_core::MailAction::MoveTo { mailbox: id });
        }
    }

    /// `z`: undoes the newest action (an undo-send countdown comes first).
    pub fn undo_last(&mut self) -> bool {
        if self.pending.is_some() {
            return self.undo_send();
        }
        let Some(u) = self.undo.pop() else { return false };
        self.fx.next();
        self.fx.exit = crate::motion::RowExit::Fade;
        self.fx.toast = None;
        match u {
            Undo::Sample { index, item, what } => {
                let index = index.min(self.items.len());
                if self.items.get(index).is_some_and(|i| i.meta.id == item.meta.id) {
                    self.items[index] = *item;
                } else {
                    self.items.insert(index, *item);
                }
                self.bump_list_version();
                self.selected = Some(index);
                self.body = crate::sample::body(&self.items[index]);
                self.unread = self.items.iter().filter(|i| i.meta.unread()).count() as u32;
                self.notice = Some((format!("Undid: {what}"), false));
            }
            Undo::BatchSample { mut items, what, moved } => {
                items.sort_by_key(|(idx, _)| *idx);
                for (index, item) in items {
                    let pos = index.min(self.items.len());
                    let id = item.meta.id.clone();
                    if !moved && self.items.get(pos).is_some_and(|i| i.meta.id == id) {
                        self.items[pos] = item.clone();
                    } else if moved {
                        self.items.insert(pos, item.clone());
                    } else if let Some(slot) = self.items.iter_mut().find(|i| i.meta.id == id) {
                        *slot = item.clone();
                    }
                    if let Some(slot) = self.sample_items.iter_mut().find(|i| i.meta.id == id) {
                        *slot = item;
                    } else if moved {
                        let sp = index.min(self.sample_items.len());
                        self.sample_items.insert(sp, item);
                    }
                }
                self.bump_list_version();
                if !self.items.is_empty() && self.selected.is_none() {
                    self.selected = Some(0);
                }
                if let Some(n) = self.selected.filter(|&n| n < self.items.len()) {
                    self.body = crate::sample::body(&self.items[n]);
                }
                self.unread = self.items.iter().filter(|i| i.meta.unread()).count() as u32;
                self.inbox.starred_count = self.sample_items.iter().filter(|i| i.meta.flags.flagged).count() as u32;
                self.notice = Some((format!("Undid: {what}"), false));
            }
            Undo::Snooze { message } => {
                let Some(svc) = self.store_service() else { return false };
                let write_seq = svc.begin_ui_write();
                self.notice = Some(("Undid: Snoozed".into(), false));
                svc.send_write(crate::store_service::WriteCmd::Unsnooze {
                    write_seq,
                    msg_id: message.clone(),
                    keep_selected: Some(message),
                    is_undo: true,
                });
            }
            Undo::BatchSnooze { messages } => {
                let Some(svc) = self.store_service() else { return false };
                let write_seq = svc.begin_ui_write();
                let n = messages.len();
                self.notice = Some((format!("Undid: Snoozed {n} threads"), false));
                svc.send_write(crate::store_service::WriteCmd::UnsnoozeBatch { write_seq, ids: messages });
            }
            Undo::Op { op, what } => {
                let Some(svc) = self.store_service() else { return false };
                let write_seq = svc.begin_ui_write();
                self.notice = Some((format!("Undid: {what}"), false));
                svc.send_write(crate::store_service::WriteCmd::UndoOp { write_seq, op, now: crate::compose::now() });
            }
            Undo::PendingOp { token, what } => {
                let Some(svc) = self.store_service() else { return false };
                let write_seq = svc.begin_ui_write();
                self.notice = Some((format!("Undid: {what}"), false));
                svc.send_write(crate::store_service::WriteCmd::UndoPendingOp { write_seq, token, now: crate::compose::now() });
            }
            Undo::BatchOps { ops, what } => {
                let Some(svc) = self.store_service() else { return false };
                let write_seq = svc.begin_ui_write();
                self.notice = Some((format!("Undid: {what}"), false));
                svc.send_write(crate::store_service::WriteCmd::UndoBatchOps { write_seq, ops, now: crate::compose::now() });
            }
            Undo::PendingBatch { token, what } => {
                let Some(svc) = self.store_service() else { return false };
                let write_seq = svc.begin_ui_write();
                self.notice = Some((format!("Undid: {what}"), false));
                svc.send_write(crate::store_service::WriteCmd::UndoPendingBatch { write_seq, token, now: crate::compose::now() });
            }
        }
        true
    }

    /// Receives live progress and completion events from [`pm_sync::cross_account_copy`] and
    /// swaps the progress pill for the undo toast once the copy lands.
    pub fn on_copy_event(&mut self, ev: pm_sync::CopyEvent) {
        use crate::macos::drag::CopyStage;
        use pm_sync::CopyEvent;
        let matches_active = |op: i64, p: &crate::macos::drag::CopyProgress| p.op_id.is_none() || p.op_id == Some(op);
        match ev {
            CopyEvent::Fetching { op } => {
                if let Some(p) = self.macos.copy_progress.as_mut().filter(|p| matches_active(op, p)) {
                    p.op_id = Some(op);
                    p.stage = CopyStage::Fetching;
                }
            }
            CopyEvent::Appending { op, bytes } => {
                if let Some(p) = self.macos.copy_progress.as_mut().filter(|p| matches_active(op, p)) {
                    p.op_id = Some(op);
                    p.stage = CopyStage::Appending { bytes };
                }
            }
            CopyEvent::Archiving { op } => {
                if let Some(p) = self.macos.copy_progress.as_mut().filter(|p| matches_active(op, p)) {
                    p.op_id = Some(op);
                    p.stage = CopyStage::Archiving;
                }
            }
            CopyEvent::Completed { op, .. } => {
                if self.macos.copy_progress.as_ref().is_some_and(|p| matches_active(op, p))
                    && let Some(p) = self.macos.copy_progress.take()
                {
                    self.toast(&p.done_text);
                    self.notice = Some((format!("{} · z to undo", p.done_text), false));
                }
            }
            CopyEvent::Failed { op, error, retrying } => {
                if self.macos.copy_progress.as_ref().is_some_and(|p| matches_active(op, p)) {
                    if retrying {
                        if let Some(p) = self.macos.copy_progress.as_mut() {
                            p.stage = CopyStage::Queued;
                        }
                    } else {
                        self.macos.copy_progress = None;
                        self.notice = Some((format!("Couldn't copy message: {error}"), true));
                    }
                }
            }
        }
    }

    /// The op runner finished some ops: refresh, and say so when the server refused one.
    pub fn ops_finished(&mut self, outcomes: Vec<pm_sync::OpOutcome>) {
        if let Some(active_op) = self.macos.copy_progress.as_ref().map(|p| p.op_id) {
            match active_op {
                Some(id) => {
                    if let Some(o) = outcomes.iter().find(|o| o.op == id)
                        && !o.retrying
                        && let Some(p) = self.macos.copy_progress.take()
                        && o.result.is_ok()
                    {
                        self.toast(&p.done_text);
                        self.notice = Some((format!("{} · z to undo", p.done_text), false));
                    }
                }
                None => {
                    let refused = outcomes.iter().any(|o| o.result.is_err() && !o.retrying);
                    let retrying = outcomes.iter().any(|o| o.retrying);
                    if !retrying
                        && let Some(p) = self.macos.copy_progress.take()
                        && !refused
                    {
                        self.toast(&p.done_text);
                        self.notice = Some((format!("{} · z to undo", p.done_text), false));
                    }
                }
            }
        }
        if let Some(e) = outcomes.iter().find_map(|o| o.result.as_ref().err().filter(|_| !o.retrying)) {
            self.notice = Some((format!("The server refused a change, so it was undone: {e}"), true));
        } else if outcomes.iter().any(|o| o.retrying) {
            self.notice = Some(("Offline · changes will sync when the server is back".into(), true));
        }
        self.request_snapshot(crate::store_service::Scope::LIST_AND_COUNTS);
    }
}

trait TruncateFront {
    fn truncate_front(&mut self, n: usize);
}

impl<T> TruncateFront for Vec<T> {
    fn truncate_front(&mut self, n: usize) {
        if self.len() > n {
            self.drain(..self.len() - n);
        }
    }
}

// ───────────────────────────── compose ─────────────────────────────

impl AppState {
    /// Unix seconds; tests and headless scenes pin it.
    pub fn now_secs(&self) -> i64 {
        self.clock_now.unwrap_or_else(crate::compose::now)
    }

    /// The [`ProviderChoice`] saved when `a` was set up, if known.
    pub fn account_provider_choice(&self, a: &Account) -> Option<ProviderChoice> {
        let key = crate::rules::mailbox_key(a);
        self.prefs.account_prefs.get(&key).and_then(|p| p.provider_choice)
    }

    /// Product name for `a` ("Google Workspace", "Fastmail", "iCloud", "Microsoft 365", "Resend", or "IMAP").
    pub fn provider_name(&self, a: &Account) -> &'static str {
        crate::provider::product_name(a, self.account_provider_choice(a))
    }

    /// Resolved [`ProviderChoice`] for `a` (for provider badges and reconnect forms).
    pub fn provider_choice(&self, a: &Account) -> ProviderChoice {
        crate::provider::choice_for(a, self.account_provider_choice(a))
    }

    fn runtime_identities(&self, account_id: &AccountId) -> Vec<pm_core::Identity> {
        let local = self.account_identities.get(account_id).map(Vec::as_slice).unwrap_or(&[]);
        let Some(acct) = self.account(account_id) else {
            return local.to_vec();
        };
        let aliases = self.gmail_send_as.get(account_id).map(Vec::as_slice).unwrap_or(&[]);
        crate::compose::merge_gmail_send_as(acct, local, aliases)
    }

    /// Every address the person can send from (uses cached identities + device-only Gmail send-as;
    /// zero SQL on the UI thread).
    pub fn sender_choices(&self) -> Vec<FromChoice> {
        if self.sample {
            return crate::compose::from_choices_with(&self.accounts, |_| Vec::new(), |a| self.account_provider_choice(a));
        }
        crate::compose::from_choices_with(&self.accounts, |a| self.runtime_identities(a), |a| self.account_provider_choice(a))
    }

    fn cached_reply_identity(&self, msg: &pm_core::MessageMeta) -> Option<pm_core::Identity> {
        let ids = self.runtime_identities(&msg.account);
        if ids.is_empty() {
            return None;
        }
        let to: Vec<&str> = msg.to.iter().chain(&msg.cc).map(|a| a.email.as_str()).collect();
        ids.iter()
            .find(|i| to.iter().any(|t| t.eq_ignore_ascii_case(&i.email)))
            .or_else(|| ids.iter().find(|i| i.is_default))
            .or(ids.first())
            .cloned()
    }

    pub fn open_new_message(&mut self) {
        if self.accounts.is_empty() {
            return;
        }
        if self.compose.is_some() {
            self.minimize_compose();
        }
        let account = match &self.folder {
            Folder::Account(a) => Some(a.clone()),
            _ => self.selected_item().map(|i| i.meta.account.clone()),
        };
        let mut c = Compose::new_message(self.sender_choices(), account.as_ref());
        if self.offline.is_some() {
            c.send_state = crate::compose::SendState::OfflineQueued;
        }
        c.refresh_schedule(self.now_secs(), self.snooze_offset(), &self.contacts);
        self.compose = Some(c);
        self.sync_compose_offline_state();
    }

    /// Opens Compose in a separate native macOS window in live desktop mode (lead decision 5),
    /// or as an in-window floating overlay in headless scenes and tests.
    /// Picks the draft's From identity by index, with the `alignment` trackpad detent when it
    /// changes (motion-07).
    pub fn pick_compose_from(&mut self, idx: usize) {
        let Some(c) = self.compose.as_mut() else { return };
        if idx >= c.choices.len() {
            return;
        }
        if idx != c.from {
            self.fx.haptics.push(crate::motion::haptic::FROM_STEP);
        }
        if let Some(c) = self.compose.as_mut() {
            c.set_from(idx, true);
        }
    }

    pub fn open_new_message_tx(&mut self, tx: &mut rune::Tx) {
        self.open_new_message();
        self.maybe_detach_compose_window(tx);
    }

    /// Reply, reply-all or forward to the selected message (opens docked inline in the reader).
    pub fn open_answer(&mut self, kind: pm_core::DraftKind) {
        let now = self.now_secs();
        let off = self.snooze_offset();
        let sel_id = self.selected_item().map(|i| i.meta.id.clone());
        if let Some(c) = self.compose.as_mut()
            && c.surface == crate::compose::ComposeSurface::Inline
            && c.source == sel_id
        {
            c.switch_kind(kind);
            c.refresh_schedule(now, off, &self.contacts);
            return;
        }
        if self.compose.is_some() {
            self.minimize_compose();
        }
        let Some(item) = self.selected_item().cloned() else { return };
        let body = self.body.text.clone().unwrap_or_else(|| item.meta.snippet.clone());
        let identity = if self.sample { None } else { self.cached_reply_identity(&item.meta) };
        let when = crate::ui::inbox::long_time(item.meta.date);
        let mut c = Compose::answer(kind, self.sender_choices(), &item.meta, &body, identity.as_ref(), &when);
        if self.offline.is_some() {
            c.send_state = crate::compose::SendState::OfflineQueued;
        }
        c.refresh_schedule(self.now_secs(), self.snooze_offset(), &self.contacts);
        c.refresh_from_hint(&self.contacts);
        self.sending_inline = None;
        self.compose = Some(c);
        self.sync_compose_offline_state();
    }

    pub fn reopen_draft(&mut self, d: &pm_core::Draft) {
        let mut c = Compose::from_draft(self.sender_choices(), d);
        c.refresh_schedule(self.now_secs(), self.snooze_offset(), &self.contacts);
        c.refresh_from_hint(&self.contacts);
        self.compose = Some(c);
        self.sync_compose_offline_state();
    }

    /// Spawns or focuses the separate native compose window when running live on desktop.
    pub fn maybe_detach_compose_window(&mut self, tx: &mut rune::Tx) {
        if rune::is_headless() || self.sample {
            return;
        }
        let Some(c) = self.compose.as_mut() else { return };
        if c.surface != crate::compose::ComposeSurface::Window {
            return;
        }
        c.window_detached = true;
        let size = if c.markdown && c.live_preview { (960.0, 696.0) } else { (760.0, 640.0) };
        let title = c.title();
        if let Some(h) = &self.compose_window {
            h.resize(size);
            h.focus();
            return;
        }
        let spec = rune::SharedWindowSpec::new("compose", title, size, crate::ui::compose::standalone_window_view)
            .min_size((620.0, 520.0))
            .centered()
            .chrome(rune::Chrome { full_size_content: true, traffic_lights: Some((16.0, 13.0)), drag_regions: true })
            .color_scheme(rune::ColorScheme::Dark)
            .on_key(crate::ui::compose::standalone_window_key)
            .on_close(crate::ui::compose::on_standalone_close);
        self.compose_window = Some(tx.open_shared_window(spec));
    }

    /// Closes the detached native compose window handle if open.
    pub fn close_compose_window(&mut self) {
        if let Some(h) = self.compose_window.take() {
            h.close();
        }
    }

    /// Minimizes the active compose window or inline reply into a bottom-right docked pill (`compose-08`).
    pub fn minimize_compose(&mut self) {
        self.save_draft();
        self.close_compose_window();
        let Some(mut c) = self.compose.take() else { return };
        c.window_detached = false;
        c.surface = crate::compose::ComposeSurface::Window;
        c.from_open = false;
        c.later_open = false;
        c.autocomplete = None;
        c.templates.open = false;
        c.sig_open = false;
        self.docked_drafts.retain(|d| d.id != c.id);
        self.docked_drafts.push(c);
    }

    /// Restores minimized draft `idx` from the bottom-right dock.
    pub fn restore_docked_draft(&mut self, idx: usize, tx: Option<&mut rune::Tx>) {
        if idx >= self.docked_drafts.len() {
            return;
        }
        let draft = self.docked_drafts.remove(idx);
        if self.compose.is_some() {
            self.minimize_compose();
        }
        self.compose = Some(draft);
        if let Some(tx) = tx {
            self.maybe_detach_compose_window(tx);
        }
    }

    /// Dismisses minimized draft pill `idx` (saves any non-empty draft to Drafts first).
    pub fn close_docked_draft(&mut self, idx: usize) {
        if idx >= self.docked_drafts.len() {
            return;
        }
        let c = self.docked_drafts.remove(idx);
        let empty = c.to_addresses_string().is_empty() && c.subject.text.trim().is_empty() && c.body.text.trim().is_empty();
        if !self.sample {
            if empty {
                crate::worker::discard_draft(c.id);
            } else if let Some(d) = c.draft(self.now_secs()) {
                crate::worker::save_draft(d);
            }
        }
    }

    /// Pops a docked inline reply out into the separate Compose window.
    pub fn pop_out_inline_compose(&mut self, tx: &mut rune::Tx) {
        if let Some(c) = self.compose.as_mut() {
            c.surface = crate::compose::ComposeSurface::Window;
            c.from_open = false;
            c.later_open = false;
        }
        self.maybe_detach_compose_window(tx);
    }

    /// Toggles fullscreen focus mode (`compose-07`).
    pub fn toggle_focus_mode(&mut self, tx: Option<&mut rune::Tx>) {
        let Some(c) = self.compose.as_mut() else { return };
        if c.surface == crate::compose::ComposeSurface::Focus {
            c.surface = crate::compose::ComposeSurface::Window;
            if let Some(tx) = tx {
                self.maybe_detach_compose_window(tx);
            }
        } else {
            c.surface = crate::compose::ComposeSurface::Focus;
            c.window_detached = false;
            c.from_open = false;
            c.later_open = false;
            self.close_compose_window();
        }
    }

    /// Opens the `;` templates palette (Plus feature, calm upsell on Free).
    pub fn open_templates(&mut self, trigger_byte: Option<usize>) {
        let plus = self.me.as_ref().is_some_and(|m| m.is_plus()) || (self.sample && self.me.is_none());
        if !plus {
            let (name, blurb) = crate::account::features::TEMPLATES;
            self.limit = Some(crate::account::Limit::Feature { name, blurb });
            return;
        }
        if self.templates.is_empty() {
            self.templates = pm_core::compose::default_templates();
        }
        if let Some(c) = self.compose.as_mut() {
            c.from_open = false;
            c.later_open = false;
            c.autocomplete = None;
            c.templates.open = true;
            c.templates.managing = false;
            c.templates.query = TextEdit::new("");
            c.templates.selected = 0;
            c.templates.trigger_byte = trigger_byte;
        }
    }

    /// Creates or updates a saved compose template (Plus, vault-synced).
    pub fn save_template(&mut self, tpl: pm_core::Template) {
        if let Some(slot) = self.templates.iter_mut().find(|t| t.id == tpl.id) {
            *slot = tpl.clone();
        } else {
            self.templates.push(tpl.clone());
        }
        if !self.sample {
            crate::worker::save_template(tpl);
        }
    }

    /// Deletes a saved compose template by id (Plus, vault-synced).
    pub fn delete_template(&mut self, id: &str) {
        self.templates.retain(|t| t.id != id);
        if !self.sample {
            crate::worker::delete_template(id.to_owned());
        }
    }

    /// Updates the configured undo-send delay (Off / 5 / 10 / 20 / 30 s) and persists it.
    /// Settings > Privacy & sending (E) and `penmail.json` import.
    pub fn set_undo_send_secs(&mut self, secs: u16) {
        let valid = if crate::compose::UNDO_SEND_CHOICES.contains(&secs) { secs } else { crate::compose::UNDO_SECS as u16 };
        self.undo_send_secs = valid;
        if !self.sample {
            crate::worker::set_undo_send_secs(valid);
        }
    }

    /// Undo send handed the draft back: reopen it, rewinding into place (`undo-composer-in`).
    fn restore_draft(&mut self, d: &pm_core::Draft) {
        let mut c = Compose::from_draft(self.sender_choices(), d);
        c.restored = Some(c.fingerprint());
        self.compose = Some(c);
    }

    /// Writes the draft to the store when it changed.
    pub fn save_draft(&mut self) {
        let now = self.now_secs();
        let sample = self.sample;
        let Some(c) = self.compose.as_mut() else { return };
        if !c.dirty() {
            return;
        }
        let Some(d) = c.draft(now) else { return };
        c.saved = Some(c.fingerprint());
        c.saved_at = Some(now);
        if !sample {
            crate::worker::save_draft(d);
        }
    }

    /// Closes the window, keeping the draft (Escape, the close button).
    pub fn close_compose(&mut self) {
        self.save_draft();
        self.close_compose_window();
        self.compose = None;
    }

    pub fn discard_compose(&mut self) {
        self.close_compose_window();
        if let Some(c) = self.compose.take()
            && !self.sample
        {
            crate::worker::discard_draft(c.id);
        }
    }

    /// ⌘Return: validates recipients & attachments, handles scheduled/offline states, then queues
    /// the message for the configured undo delay (default 10 s) and closes compose.
    pub fn send_compose(&mut self) {
        // F: the Mac has no network, so the draft goes straight to the Outbox (`states-03`).
        if !self.sys.network_online {
            self.queue_offline_send();
            return;
        }
        let now = self.now_secs();
        let scheduled_at = match self.compose.as_ref().map(|c| &c.send_state) {
            Some(crate::compose::SendState::Scheduled { at }) => Some(*at),
            _ => None,
        };
        if let Some(at) = scheduled_at {
            self.send_later(at);
            return;
        }
        let undo_secs = self.undo_send_secs;
        let offline = self.offline.is_some();
        let (d, inline_snap, source_id, follow_up_days) = {
            let Some(c) = self.compose.as_mut() else { return };
            c.from_open = false;
            c.later_open = false;
            c.autocomplete = None;
            c.templates.open = false;
            c.sig_open = false;
            if let Some(ch) = c.choice()
                && ch.is_shared
                && ch.send_mode == pm_core::SendMode::None
            {
                let via = ch.parent_email.as_deref().unwrap_or("your own mailbox");
                c.error = Some(format!("You can't send as {}. Use Send from {via} or pick another address.", ch.address.email));
                return;
            }
            if let Some(ch) = c.choice()
                && ch.provider_kind == pm_core::ProviderKind::Gmail
                && !self.sample
            {
                let primary = self.accounts.iter().find(|a| a.id == ch.account).map(|a| a.email.as_str());
                let aliases = self.gmail_send_as.get(&ch.account).map(Vec::as_slice).unwrap_or(&[]);
                if !pm_sync::gmail::can_send_from(primary, aliases, &ch.address.email) {
                    c.error = Some(pm_sync::gmail::SEND_AS_REFUSED_MSG.into());
                    return;
                }
            }
            if let Err(e) = c.validate() {
                c.error = Some(e);
                return;
            }
            let Some(d) = c.draft(now) else { return };
            let inline_snap = (c.surface == crate::compose::ComposeSurface::Inline).then(|| c.to_sending_inline(undo_secs));
            let source_id = c.source.clone();
            (d, inline_snap, source_id, c.follow_up_days)
        };
        self.close_compose_window();
        if offline {
            self.compose = None;
            self.notice = Some(("Queued in Outbox · will send when online".into(), false));
            if !self.sample {
                crate::worker::queue_send(d, now);
            }
            return;
        }
        let undo = i64::from(undo_secs);
        let send_at = now + undo;
        if let Some(days) = follow_up_days {
            self.create_follow_up_for_draft(&d, send_at, days);
        }
        if let Some(src) = &source_id {
            self.replied_ids.insert(src.clone());
        }
        self.sending_inline = inline_snap;
        if undo > 0 {
            self.pending = Some(Pending { draft: d.id.clone(), from: d.from.email.clone(), send_at, duration: undo, source: source_id });
            self.outcome = None;
            if self.sample {
                // Sample runs have no outbox to hand the draft back: keep it for undo.
                self.sample_sent = self.compose.clone();
            }
        } else {
            self.pending = None;
            if self.sample {
                self.sending_inline = None;
                self.outcome = Some(Outcome::Sent { from: d.from.email.clone() });
            }
        }
        self.compose = None;
        if !self.sample {
            crate::worker::queue_send(d, send_at);
        }
    }

    /// Switches an open composer from a read-only shared mailbox to its parent's default identity
    /// and immediately triggers `send_compose()` (called only on explicit user confirmation).
    pub fn switch_compose_to_parent_and_send(&mut self) {
        let switched = if let Some(c) = self.compose.as_mut()
            && let Some(parent_id) = c.choice().and_then(|ch| ch.parent_account.clone())
            && let Some(parent_idx) = c.choices.iter().position(|ch| ch.account == parent_id)
        {
            c.set_from(parent_idx, true);
            c.error = None;
            true
        } else {
            false
        };
        if switched {
            self.send_compose();
        }
    }

    /// Send later (Plus): queues the message for `at`. Free accounts get the calm upsell instead.
    pub fn send_later(&mut self, at: i64) {
        let test = cfg!(debug_assertions) && std::env::var_os("PENMAIL_SEND_LATER_SECS").is_some();
        if !self.me.as_ref().is_some_and(|m| m.is_plus()) && !test {
            let (name, blurb) = crate::account::features::SEND_LATER;
            if let Some(c) = self.compose.as_mut() {
                c.later_open = false;
            }
            self.limit = Some(crate::account::Limit::Feature { name, blurb });
            return;
        }
        let now = self.now_secs();
        let Some(c) = self.compose.as_mut() else { return };
        c.later_open = false;
        if let Err(e) = c.validate() {
            c.error = Some(e);
            return;
        }
        let Some(d) = c.draft(now) else { return };
        let follow_up_days = c.follow_up_days;
        let from = d.from.email.clone();
        self.close_compose_window();
        self.compose = None;
        if let Some(days) = follow_up_days {
            self.create_follow_up_for_draft(&d, at, days);
        }
        let when = crate::snooze::until_label(at, now, self.snooze_offset());
        self.notice = Some((format!("Scheduled for {when} from {from}"), false));
        if !self.sample {
            crate::worker::schedule_send(d, at);
        }
    }

    /// Clears a failed state on the open compose and retries sending.
    pub fn retry_compose_send(&mut self) {
        if let Some(c) = self.compose.as_mut() {
            c.send_state = crate::compose::SendState::Idle;
            c.error = None;
        }
        self.send_compose();
    }

    /// Opens the mailbox settings / re-auth sheet for a failed compose send (`compose-06`).
    pub fn reauth_compose_account(&mut self) {
        // F's reconnect sheet for the draft's sending account (`states-04`), over the composer.
        if let Some(id) = self.compose.as_ref().and_then(|c| c.choice()).map(|ch| ch.account.clone()) {
            self.open_reauth(&id);
        }
    }

    /// Whether the account behind the open draft can hold mail itself (so it goes out with the
    /// Mac off): Microsoft Graph and Resend.
    pub fn compose_provider_holds(&self) -> bool {
        let Some(c) = &self.compose else { return false };
        let Some(ch) = c.choice() else { return false };
        self.account(&ch.account).is_some_and(|a| matches!(a.provider, pm_core::ProviderKind::Graph | pm_core::ProviderKind::Resend))
    }

    /// Undo send from the toast (or `z`/⌘Z).
    pub fn undo_send(&mut self) -> bool {
        let Some(p) = self.pending.clone() else { return false };
        if self.now_secs() >= p.send_at + 2 {
            return false;
        }
        self.fx.haptics.push(crate::motion::haptic::UNDO_SEND);
        self.sending_inline = None;
        if let Some(src) = &p.source {
            self.replied_ids.remove(src);
        }
        if self.sample {
            self.pending = None;
            if let Some(mut c) = self.sample_sent.take() {
                c.restored = Some(c.fingerprint());
                self.compose = Some(c);
            }
            return true;
        }
        crate::worker::undo_send(p.draft);
        true
    }

    /// The worker took the draft back (`Some`) or found it already on its way (`None`).
    pub fn undo_finished(&mut self, draft: Option<pm_core::Draft>) {
        if let Some(d) = draft {
            self.pending = None;
            self.sending_inline = None;
            if let Some(src) = &d.source {
                self.replied_ids.remove(src);
            }
            if self.compose.is_none() {
                self.restore_draft(&d);
            }
        }
    }

    pub fn send_finished(&mut self, draft: &str, outcome: Outcome) {
        match &outcome {
            Outcome::Sent { .. } => self.fx.haptics.push(crate::motion::haptic::SENT),
            Outcome::Failed { .. } => {
                self.fx.haptics.push(crate::motion::haptic::ERROR);
                self.fx.knock = true;
            }
        }
        if self.pending.as_ref().is_some_and(|p| p.draft == draft) {
            self.pending = None;
        }
        self.sending_inline = None;
        if let Outcome::Failed { ref from, ref error } = outcome
            && let Some(c) = self.compose.as_mut()
            && c.id == draft
        {
            c.send_state = crate::compose::SendState::failed_from_error(from, error);
            c.error = Some(error.clone());
        }
        self.outcome = Some(outcome);
        self.request_snapshot(crate::store_service::Scope::LIST_AND_COUNTS);
    }

    /// Reopens a failed send to fix and retry.
    pub fn retry_failed(&mut self) {
        let Some(Outcome::Failed { .. }) = &self.outcome else { return };
        if self.sample || self.compose.is_some() {
            return;
        }
        if let Some(d) = self.sys.outbox.iter().find(|d| d.state == pm_core::DraftState::Failed).cloned() {
            self.outcome = None;
            self.reopen_draft(&d);
            return;
        }
        if let Some(svc) = self.store_service() {
            svc.request_failed_draft();
        }
    }
}

// ───────────────────────────── Package A: inbox views, bulk, filters, rail, tree, follow-ups ─────────────────────────────

impl AppState {
    /// Toggles the sidebar between 240 pt expanded and the 56 pt collapsed icon rail (`⌘\`).
    pub fn toggle_sidebar(&mut self) {
        self.inbox.sidebar_collapsed = !self.inbox.sidebar_collapsed;
        self.inbox.rail_hover = None;
        if !self.sample {
            crate::worker::set_pref(crate::account::keys::SIDEBAR_COLLAPSED, if self.inbox.sidebar_collapsed { "true" } else { "false" });
        }
    }

    /// Sets list density (`Standard` or `Compact`) and persists the preference.
    pub fn set_density(&mut self, density: crate::inbox_view::Density) {
        self.inbox.density = density;
        self.inbox.show_preview = density != crate::inbox_view::Density::Compact;
        if !self.sample {
            crate::worker::set_pref(crate::account::keys::DENSITY, density.as_str());
            crate::worker::set_pref(crate::account::keys::PREVIEW, if self.inbox.show_preview { "true" } else { "false" });
        }
    }

    /// `V`: flips between Standard and Compact density.
    pub fn toggle_density(&mut self) {
        self.set_density(self.inbox.density.toggle());
    }

    /// Toggles one-line snippet previews in Standard density.
    pub fn toggle_preview(&mut self) {
        self.inbox.show_preview = !self.inbox.show_preview;
        if !self.sample {
            crate::worker::set_pref(crate::account::keys::PREVIEW, if self.inbox.show_preview { "true" } else { "false" });
        }
    }

    /// Switches list grouping (`By account` vs `By date`).
    pub fn set_group_by(&mut self, group_by: crate::inbox_view::GroupBy) {
        self.inbox.group_by = group_by;
        self.sort_items_for_grouping();
    }

    /// Toggles cross-account merged conversations mode (`G M`).
    pub fn toggle_merged_mode(&mut self) {
        self.set_merged_mode(!self.inbox.merged_mode);
    }

    pub fn set_merged_mode(&mut self, on: bool) {
        self.inbox.merged_mode = on;
        if !on {
            self.inbox.merged_only = false;
        }
        if !self.sample {
            crate::worker::set_pref(crate::account::keys::MERGED_CONVERSATIONS, if on { "true" } else { "false" });
            self.bump_list_seq();
            self.request_snapshot(crate::store_service::Scope::LIST_AND_BODY);
        }
    }

    /// Toggles one account inside the multi-select `From` account filter (`inbox-03`).
    pub fn toggle_account_filter(&mut self, account: AccountId) {
        if let Some(pos) = self.inbox.account_filter.iter().position(|a| a == &account) {
            self.inbox.account_filter.remove(pos);
        } else {
            self.inbox.account_filter.push(account);
        }
        if self.searching() {
            self.run_search();
            return;
        }
        let vis = self.visible();
        if self.selected.is_none_or(|sel| !vis.contains(&sel)) {
            if let Some(&first) = vis.first() {
                self.select(first);
            } else {
                self.selected = None;
                self.body = Body::default();
            }
        }
    }

    pub fn clear_account_filter(&mut self) {
        if self.inbox.account_filter.is_empty() {
            return;
        }
        self.inbox.account_filter.clear();
        if self.searching() {
            self.run_search();
        }
    }

    /// Expands or collapses an account's folder tree in the sidebar (`inbox-07`).
    pub fn toggle_expand_account(&mut self, account: AccountId) {
        if !self.inbox.expanded_accounts.remove(&account) {
            self.inbox.expanded_accounts.insert(account);
        }
    }

    /// Reorders a folder inside an account's sidebar tree and persists the order.
    pub fn reorder_folder(&mut self, account: AccountId, folder_id: pm_core::MailboxId, target_idx: usize) {
        let Some(acct) = self.account(&account).cloned() else { return };
        let existing = self.inbox.folder_orders.get(&account).cloned().unwrap_or_default();
        let tree = crate::inbox_view::build_account_tree(&acct, &self.inbox.mailboxes, &existing);
        let mut ids: Vec<pm_core::MailboxId> = tree.into_iter().map(|n| n.mailbox.id).collect();
        if let Some(from) = ids.iter().position(|id| id == &folder_id) {
            let moved = ids.remove(from);
            let dst = target_idx.min(ids.len());
            ids.insert(dst, moved);
            self.inbox.folder_orders.insert(account.clone(), ids.clone());
            if !self.sample {
                crate::worker::save_folder_order(account, ids);
            }
        }
    }

    /// Moves a specific message to a folder (used by drag-row-onto-folder in the sidebar tree).
    pub fn move_message_to_folder(&mut self, id: MessageId, mailbox: pm_core::MailboxId) {
        if let Some(idx) = self.items.iter().position(|it| it.meta.id == id) {
            self.selected = Some(idx);
            self.act(pm_core::MailAction::MoveTo { mailbox });
        }
    }

    /// Current list-level subfilter matching active chips and account filter.
    pub fn current_subfilter(&self) -> pm_store::ListSubfilter {
        let searching = self.searching();
        pm_store::ListSubfilter {
            unread_only: !searching && self.unread_only,
            attachments_only: !searching && self.attachments_only,
            accounts: self.inbox.account_filter.clone(),
        }
    }

    /// Total messages matching the current folder/filter/search query (may exceed the loaded window).
    pub fn effective_folder_total(&self, vis_len: usize) -> usize {
        let no_extra_chips = !self.unread_only
            && !self.attachments_only
            && !self.inbox.needs_reply_only
            && !self.inbox.merged_only
            && self.inbox.account_filter.is_empty()
            && self.inbox.folder_subfilter.is_none();
        if no_extra_chips || matches!(self.folder, Folder::Search(_)) {
            self.inbox.folder_total.unwrap_or(vis_len).max(vis_len)
        } else if self.unread_only
            && self.folder == Folder::AllInboxes
            && !self.attachments_only
            && !self.inbox.needs_reply_only
            && !self.inbox.merged_only
            && self.inbox.account_filter.is_empty()
            && self.inbox.folder_subfilter.is_none()
        {
            (self.unread as usize).max(vis_len)
        } else {
            vis_len
        }
    }

    pub fn bulk_count(&self) -> usize {
        self.inbox.bulk_count()
    }

    pub fn has_bulk_selection(&self) -> bool {
        self.inbox.has_bulk_selection()
    }

    /// True when all currently loaded visible rows are selected and more messages exist in the folder.
    pub fn can_select_all_in_folder(&self, vis_len: usize) -> bool {
        self.inbox.all_visible_selected(vis_len) && !self.inbox.entire_folder_selected() && self.effective_folder_total(vis_len) > vis_len
    }

    /// Computes (or returns cached) compact per-account stats for the active bulk selection.
    pub fn bulk_summary_stats(&self) -> crate::inbox_view::BulkSummaryStats {
        let expected = self.inbox.bulk_count();
        if let Some(cached) = &self.inbox.bulk_stats
            && cached.total == expected
        {
            return cached.clone();
        }
        self.compute_bulk_stats(&self.visible())
    }

    fn compute_bulk_stats(&self, vis: &[usize]) -> crate::inbox_view::BulkSummaryStats {
        use crate::inbox_view::{BulkAccountStat, BulkSummaryStats};
        use std::collections::BTreeMap;

        let total = self.inbox.bulk_count();
        if total == 0 {
            return BulkSummaryStats::default();
        }
        let acct_pos: std::collections::HashMap<&AccountId, usize> =
            self.accounts.iter().enumerate().map(|(pos, a)| (&a.id, pos)).collect();
        let mut by_acct: BTreeMap<usize, BulkAccountStat> = BTreeMap::new();
        let mut any_unread = false;
        let mut any_unstarred = false;

        let all_vis_checked = self.inbox.bulk_query.as_ref().is_some_and(|q| q.excluded.is_empty());
        let iter_indices: Box<dyn Iterator<Item = usize> + '_> =
            if self.inbox.bulk_query.is_some() { Box::new(vis.iter().copied()) } else { Box::new(0..self.items.len()) };
        for idx in iter_indices {
            let it = &self.items[idx];
            if !all_vis_checked && !self.inbox.is_checked(&it.meta.id) {
                continue;
            }
            if it.meta.unread() {
                any_unread = true;
            }
            if !it.meta.flags.flagged {
                any_unstarred = true;
            }
            let pos = acct_pos.get(&it.meta.account).copied().unwrap_or(usize::MAX);
            let entry = by_acct.entry(pos).or_insert_with(|| BulkAccountStat {
                account_pos: pos,
                account: it.meta.account.clone(),
                color: it.account_color,
                count: 0,
                senders: Vec::new(),
                extra_senders: 0,
            });
            entry.count += 1;
            if entry.senders.len() < 3 {
                let sender = it
                    .meta
                    .from
                    .as_ref()
                    .map(|f| f.display().split(" · ").next().unwrap_or(f.display()).to_owned())
                    .unwrap_or_else(|| "(sender)".into());
                if !entry.senders.contains(&sender) {
                    entry.senders.push(sender);
                }
            } else {
                entry.extra_senders += 1;
            }
        }
        let mut accounts: Vec<BulkAccountStat> = by_acct.into_values().collect();
        accounts.sort_by(|a, b| b.count.cmp(&a.count).then(a.account_pos.cmp(&b.account_pos)));
        BulkSummaryStats { total, accounts, any_unread, any_unstarred }
    }

    fn refresh_bulk_stats(&mut self, vis: &[usize]) {
        if self.inbox.has_bulk_selection() {
            self.inbox.bulk_stats = Some(self.compute_bulk_stats(vis));
        } else {
            self.inbox.bulk_stats = None;
        }
    }

    /// Plain `↓`/`↑` or `J`/`K`: moves focus and clears any active multi-selection (Mail.app).
    pub fn move_focus(&mut self, delta: isize) -> Option<usize> {
        if self.is_unfiltered() {
            let len = self.items.len();
            if len == 0 {
                return None;
            }
            let pos = self.inbox.bulk_focus.or_else(|| self.selected.filter(|&sel| sel < len));
            if self.inbox.is_bulk_active() {
                self.inbox.clear_bulk();
            }
            let next_pos = match pos {
                Some(p) if delta > 0 => (p + 1).min(len - 1),
                Some(p) if delta < 0 => p.saturating_sub(1),
                Some(p) => p.min(len - 1),
                None => 0,
            };
            self.select(next_pos);
            return Some(next_pos);
        }
        let vis = self.visible();
        if vis.is_empty() {
            return None;
        }
        let pos = self.inbox.bulk_focus.or_else(|| self.selected.and_then(|sel| vis.iter().position(|&v| v == sel)));
        if self.inbox.is_bulk_active() {
            self.inbox.clear_bulk();
        }
        let next_pos = match pos {
            Some(p) if delta > 0 => (p + 1).min(vis.len() - 1),
            Some(p) if delta < 0 => p.saturating_sub(1),
            Some(p) => p,
            None => 0,
        };
        let item_idx = vis[next_pos];
        self.select(item_idx);
        Some(item_idx)
    }

    /// Toggles checkbox multi-select mode (`inbox-04`).
    pub fn toggle_bulk_mode(&mut self) {
        if self.inbox.is_bulk_active() {
            self.inbox.clear_bulk();
        } else {
            self.inbox.bulk_mode = true;
        }
    }

    /// Toggles selection of a single row (`x` key or checkbox click).
    pub fn toggle_bulk_select(&mut self, id: MessageId, vis_pos: usize) {
        if let Some(q) = &mut self.inbox.bulk_query {
            self.inbox.bulk_range = None;
            self.inbox.bulk_range_note = None;
            if q.excluded.remove(&id) {
                self.inbox.bulk_anchor = Some(vis_pos);
                self.inbox.bulk_focus = Some(vis_pos);
                if !self.inbox.bulk_selected.is_empty() && !self.inbox.bulk_selected_set.contains(&id) {
                    self.inbox.bulk_selected.push(id.clone());
                    self.inbox.bulk_selected_set.insert(id);
                }
            } else {
                q.excluded.insert(id.clone());
                if self.inbox.bulk_selected_set.remove(&id) {
                    self.inbox.bulk_selected.retain(|x| x != &id);
                }
            }
            if self.inbox.bulk_count() == 0 {
                self.inbox.clear_bulk();
            } else {
                let vis = self.visible();
                self.refresh_bulk_stats(&vis);
            }
            return;
        }
        self.inbox.bulk_mode = true;
        self.inbox.bulk_range = None;
        self.inbox.bulk_range_note = None;
        if self.inbox.bulk_selected_set.len() != self.inbox.bulk_selected.len() {
            self.inbox.bulk_selected_set = self.inbox.bulk_selected.iter().cloned().collect();
        }
        if self.inbox.bulk_selected_set.remove(&id) {
            self.inbox.bulk_selected.retain(|x| x != &id);
            if self.inbox.bulk_selected.is_empty() {
                self.inbox.bulk_anchor = None;
                self.inbox.bulk_focus = None;
                self.inbox.bulk_stats = None;
            } else {
                let vis = self.visible();
                self.refresh_bulk_stats(&vis);
            }
        } else {
            self.inbox.bulk_selected.push(id.clone());
            self.inbox.bulk_selected_set.insert(id);
            self.inbox.bulk_anchor = Some(vis_pos);
            self.inbox.bulk_focus = Some(vis_pos);
            let vis = self.visible();
            self.refresh_bulk_stats(&vis);
        }
    }

    /// `⌘-click` on a row: Mail.app / Finder style toggle. When starting from a single focused
    /// message and ⌘-clicking a different row, includes the focused message so both stay selected.
    pub fn cmd_click_bulk_select(&mut self, id: MessageId, vis_pos: usize) {
        let clicked_idx = self.items.iter().position(|it| it.meta.id == id);
        if !self.inbox.is_bulk_active()
            && let Some(prev_idx) = self.selected
            && Some(prev_idx) != clicked_idx
            && let Some(prev_item) = self.items.get(prev_idx)
        {
            let prev_id = prev_item.meta.id.clone();
            self.inbox.bulk_selected.push(prev_id.clone());
            self.inbox.bulk_selected_set.insert(prev_id);
        }
        self.toggle_bulk_select(id, vis_pos);
        if !self.inbox.has_bulk_selection() {
            self.inbox.clear_bulk();
        }
        if let Some(idx) = clicked_idx {
            self.selected = Some(idx);
        }
    }

    fn apply_bulk_range(&mut self, vis: &[usize], anchor: usize, head: usize, gesture: &str) {
        let last = vis.len().saturating_sub(1);
        let anchor = anchor.min(last);
        let head = head.min(last);
        let (lo, hi) = (anchor.min(head), anchor.max(head));
        let span = hi - lo + 1;
        self.inbox.bulk_mode = true;
        self.inbox.bulk_anchor = Some(anchor);
        self.inbox.bulk_focus = Some(head);
        self.inbox.bulk_range = Some((lo, hi));
        self.inbox.bulk_query = None;
        self.inbox.bulk_selected.clear();
        self.inbox.bulk_selected_set.clear();
        if span == vis.len() && vis.len() > crate::inbox_view::QUERY_SELECT_THRESHOLD {
            let folder_total = self.effective_folder_total(vis.len());
            self.inbox.bulk_query = Some(crate::inbox_view::BulkQuerySelection {
                entire_folder: false,
                folder_total,
                visible_count: vis.len(),
                excluded: std::collections::HashSet::new(),
            });
        } else {
            self.inbox.bulk_selected.reserve(span);
            self.inbox.bulk_selected_set.reserve(span);
            for &item_idx in &vis[lo..=hi] {
                let id = self.items[item_idx].meta.id.clone();
                self.inbox.bulk_selected_set.insert(id.clone());
                self.inbox.bulk_selected.push(id);
            }
        }
        let start_name = self.items[vis[lo]].meta.from.as_ref().map(|f| f.display().to_owned()).unwrap_or_default();
        let end_name = self.items[vis[hi]].meta.from.as_ref().map(|f| f.display().to_owned()).unwrap_or_default();
        self.inbox.bulk_range_note =
            if lo != hi { Some(format!("{gesture} extended the range from {start_name} to {end_name}.")) } else { None };
        self.selected = Some(vis[head]);
        self.refresh_bulk_stats(vis);
    }

    /// Shift-click range selection from `bulk_anchor` (or `selected`) through `vis_pos`.
    pub fn range_bulk_select(&mut self, vis_pos: usize) {
        let vis = self.visible();
        if vis.is_empty() {
            return;
        }
        let target = vis_pos.min(vis.len() - 1);
        let anchor = self.inbox.bulk_anchor.or_else(|| self.selected.and_then(|s| vis.iter().position(|&v| v == s))).unwrap_or(target);
        self.apply_bulk_range(&vis, anchor, target, "Shift-click");
    }

    /// `Shift+↓/↑` and `Shift+J/K`: extends or shrinks the selection from the anchor (Finder / Mail.app).
    pub fn extend_bulk_select(&mut self, delta: isize) -> Option<usize> {
        let vis = self.visible();
        if vis.is_empty() {
            return None;
        }
        let last = vis.len() - 1;
        let (anchor, cur_head) = if self.inbox.has_bulk_selection() {
            let a = self.inbox.bulk_anchor.or_else(|| self.selected.and_then(|s| vis.iter().position(|&v| v == s))).unwrap_or(0).min(last);
            let h = self.inbox.bulk_focus.or_else(|| self.selected.and_then(|s| vis.iter().position(|&v| v == s))).unwrap_or(a).min(last);
            (a, h)
        } else {
            let a = self.selected.and_then(|s| vis.iter().position(|&v| v == s)).unwrap_or(0).min(last);
            (a, a)
        };
        let next_head = (cur_head as isize + delta).clamp(0, last as isize) as usize;
        // O(1) shrink/extend when a 10k+ query select-all is active from the top anchor.
        if self.inbox.bulk_query.is_some() && vis.len() > crate::inbox_view::QUERY_SELECT_THRESHOLD && anchor == 0 {
            if let Some(q) = &mut self.inbox.bulk_query {
                q.entire_folder = false;
                if next_head < cur_head {
                    for &item_idx in &vis[(next_head + 1)..=cur_head] {
                        q.excluded.insert(self.items[item_idx].meta.id.clone());
                    }
                } else if next_head > cur_head {
                    for &item_idx in &vis[(cur_head + 1)..=next_head] {
                        q.excluded.remove(&self.items[item_idx].meta.id);
                    }
                }
            }
            self.inbox.bulk_focus = Some(next_head);
            self.inbox.bulk_range = Some((0, next_head));
            self.selected = Some(vis[next_head]);
            self.refresh_bulk_stats(&vis);
            return self.selected;
        }
        self.apply_bulk_range(&vis, anchor, next_head, "Shift+arrows");
        self.selected
    }

    /// Selects every currently visible row by query (avoids materialising 10k+ row IDs).
    pub fn select_all_visible(&mut self) {
        let vis = self.visible();
        if vis.is_empty() {
            return;
        }
        let folder_total = self.effective_folder_total(vis.len());
        self.inbox.bulk_mode = true;
        self.inbox.bulk_anchor = Some(0);
        self.inbox.bulk_focus = Some(vis.len() - 1);
        self.inbox.bulk_range = Some((0, vis.len() - 1));
        self.inbox.bulk_range_note = None;
        self.inbox.bulk_query = Some(crate::inbox_view::BulkQuerySelection {
            entire_folder: false,
            folder_total,
            visible_count: vis.len(),
            excluded: std::collections::HashSet::new(),
        });
        self.inbox.bulk_selected.clear();
        self.inbox.bulk_selected_set.clear();
        if vis.len() <= crate::inbox_view::QUERY_SELECT_THRESHOLD {
            self.inbox.bulk_selected.reserve(vis.len());
            self.inbox.bulk_selected_set.reserve(vis.len());
            for &idx in &vis {
                let id = self.items[idx].meta.id.clone();
                self.inbox.bulk_selected_set.insert(id.clone());
                self.inbox.bulk_selected.push(id);
            }
        }
        self.refresh_bulk_stats(&vis);
    }

    /// Expands an active select-all to every matching message in the current folder/search query
    /// ("Select all N in this folder") without materialising every row.
    pub fn select_all_in_folder(&mut self) {
        let vis = self.visible();
        let folder_total = self.effective_folder_total(vis.len());
        if folder_total == 0 {
            return;
        }
        self.inbox.bulk_mode = true;
        self.inbox.bulk_selected.clear();
        self.inbox.bulk_selected_set.clear();
        self.inbox.bulk_range_note = None;
        self.inbox.bulk_query = Some(crate::inbox_view::BulkQuerySelection {
            entire_folder: true,
            folder_total,
            visible_count: vis.len(),
            excluded: std::collections::HashSet::new(),
        });
        self.refresh_bulk_stats(&vis);
    }

    /// `⌘⇧A`: deselects all messages and leaves bulk mode.
    pub fn deselect_all(&mut self) {
        self.inbox.clear_bulk();
    }

    fn collect_selected_loaded_ids(&self) -> Vec<MessageId> {
        if let Some(q) = &self.inbox.bulk_query {
            self.visible().into_iter().map(|idx| self.items[idx].meta.id.clone()).filter(|id| !q.excluded.contains(id)).collect()
        } else {
            self.inbox.bulk_selected.clone()
        }
    }

    fn build_worker_bulk_target(&self) -> crate::worker::BulkTarget {
        if let Some(q) = &self.inbox.bulk_query
            && q.entire_folder
        {
            return crate::worker::BulkTarget::Query {
                filter: self.folder.filter(),
                sub: self.current_subfilter(),
                search_query: match &self.folder {
                    Folder::Search(s) => Some(s.clone()),
                    _ => None,
                },
                search_now: self.now_secs(),
                excluded: q.excluded.clone(),
            };
        }
        crate::worker::BulkTarget::Ids(self.collect_selected_loaded_ids())
    }

    /// Advances an in-flight sample-mode batched bulk job by one chunk per frame so 10k+ bulk
    /// operations keep the UI responsive with a live progress pill and one atomic undo step.
    pub fn tick_bulk_job(&mut self, tx: &mut rune::Tx) -> bool {
        use crate::inbox_view::{BULK_BATCH_SIZE, SampleBulkKind};
        let Some(mut job) = self.inbox.bulk_job.take() else {
            return false;
        };
        let end = (job.cursor + BULK_BATCH_SIZE).min(job.ids.len());
        let chunk: std::collections::HashSet<&MessageId> = job.ids[job.cursor..end].iter().collect();
        match &job.kind {
            SampleBulkKind::Action(action) => {
                for (idx, it) in self.items.iter().enumerate() {
                    if chunk.contains(&it.meta.id) {
                        job.snapshot.push((idx, it.clone()));
                    }
                }
                if action.moves() {
                    self.items.retain(|it| !chunk.contains(&it.meta.id));
                    self.sample_items.retain(|it| !chunk.contains(&it.meta.id));
                } else {
                    for it in &mut self.items {
                        if chunk.contains(&it.meta.id) {
                            it.meta.flags = action.apply_flags(it.meta.flags);
                        }
                    }
                    for it in &mut self.sample_items {
                        if chunk.contains(&it.meta.id) {
                            it.meta.flags = action.apply_flags(it.meta.flags);
                        }
                    }
                }
            }
            SampleBulkKind::Snooze { until, .. } => {
                for (idx, it) in self.items.iter().enumerate() {
                    if chunk.contains(&it.meta.id) {
                        job.snapshot.push((idx, it.clone()));
                        self.inbox.snoozed_until.insert(it.meta.id.clone(), *until);
                    }
                }
                self.inbox.snoozed_count += (end - job.cursor) as u32;
                self.items.retain(|it| !chunk.contains(&it.meta.id));
                self.sample_items.retain(|it| !chunk.contains(&it.meta.id));
            }
        }
        self.bump_list_version();
        job.cursor = end;
        if job.cursor < job.total {
            if let Some(p) = self.inbox.bulk_progress.as_mut() {
                p.done = job.cursor;
            }
            self.inbox.bulk_job = Some(job);
            tx.wake_after_key(rune::WakeKey::new(47), std::time::Duration::from_millis(16));
        } else {
            self.inbox.bulk_progress = None;
            if job.moved {
                self.after_remove(0);
            }
            self.unread = self.items.iter().filter(|i| i.meta.unread()).count() as u32;
            self.inbox.starred_count = self.sample_items.iter().filter(|i| i.meta.flags.flagged).count() as u32;
            self.fx.next();
            self.toast(&job.what);
            let notice = match &job.kind {
                SampleBulkKind::Snooze { when, .. } => format!("{} until {when} · ⌘Z to undo", job.what),
                SampleBulkKind::Action(_) => format!("{} · ⌘Z to undo", job.what),
            };
            self.notice = Some((notice, false));
            self.undo.push(Undo::BatchSample { items: job.snapshot, what: job.what, moved: job.moved });
        }
        true
    }

    /// Applies `action` to every selected row through the op log (batched with progress pill for
    /// large selections; single undo toast + atomic `⌘Z` undo).
    pub fn bulk_act(&mut self, action: pm_core::MailAction) {
        let count = self.inbox.bulk_count();
        if count == 0 {
            return;
        }
        let what = crate::inbox_view::bulk_action_label(&action, count);
        let verb = crate::inbox_view::bulk_action_verb(&action).to_owned();
        let moves = action.moves();
        self.fx.next();
        self.fx.unread_rose = matches!(action, pm_core::MailAction::Seen { on: false });
        self.fx.exit = if moves { crate::motion::RowExit::Slide } else { crate::motion::RowExit::Fade };

        if self.sample {
            let ids = self.collect_selected_loaded_ids();
            if ids.is_empty() {
                self.inbox.clear_bulk();
                return;
            }
            self.inbox.clear_bulk();
            if ids.len() > crate::inbox_view::BULK_BATCH_SIZE {
                let total = ids.len();
                self.inbox.bulk_progress = Some(crate::inbox_view::BulkProgress { verb, done: 0, total });
                self.inbox.bulk_job = Some(crate::inbox_view::SampleBulkJob {
                    kind: crate::inbox_view::SampleBulkKind::Action(action),
                    ids,
                    cursor: 0,
                    total,
                    what,
                    moved: moves,
                    snapshot: Vec::with_capacity(total),
                });
                return;
            }
            let id_set: std::collections::HashSet<&MessageId> = ids.iter().collect();
            let mut snapshot = Vec::with_capacity(ids.len());
            for (idx, it) in self.items.iter().enumerate() {
                if id_set.contains(&it.meta.id) {
                    snapshot.push((idx, it.clone()));
                }
            }
            if moves {
                self.items.retain(|it| !id_set.contains(&it.meta.id));
                self.sample_items.retain(|it| !id_set.contains(&it.meta.id));
                self.after_remove(0);
            } else {
                for it in &mut self.items {
                    if id_set.contains(&it.meta.id) {
                        it.meta.flags = action.apply_flags(it.meta.flags);
                    }
                }
                for it in &mut self.sample_items {
                    if id_set.contains(&it.meta.id) {
                        it.meta.flags = action.apply_flags(it.meta.flags);
                    }
                }
            }
            self.bump_list_version();
            self.undo.push(Undo::BatchSample { items: snapshot, what: what.clone(), moved: moves });
            self.unread = self.items.iter().filter(|i| i.meta.unread()).count() as u32;
            self.inbox.starred_count = self.sample_items.iter().filter(|i| i.meta.flags.flagged).count() as u32;
            self.toast(&what);
            self.notice = Some((format!("{what} · ⌘Z to undo"), false));
            return;
        }

        let entire = self.inbox.bulk_query.as_ref().is_some_and(|q| q.entire_folder);
        if entire || count > crate::inbox_view::BULK_BATCH_SIZE {
            let target = self.build_worker_bulk_target();
            self.inbox.clear_bulk();
            self.inbox.bulk_progress = Some(crate::inbox_view::BulkProgress { verb: verb.clone(), done: 0, total: count });
            crate::worker::run_bulk_action(target, action, verb, count);
            return;
        }

        let ids = self.collect_selected_loaded_ids();
        if ids.is_empty() {
            self.inbox.clear_bulk();
            return;
        }
        let Some(svc) = self.store_service() else { return };
        let token = svc.next_undo_token();
        let write_seq = svc.begin_ui_write();
        let id_set: std::collections::HashSet<&MessageId> = ids.iter().collect();
        if action.moves() {
            let unread_dropped = self.items.iter().filter(|it| id_set.contains(&it.meta.id) && it.meta.unread()).count() as u32;
            self.unread = self.unread.saturating_sub(unread_dropped);
            self.items.retain(|it| !id_set.contains(&it.meta.id));
            self.bump_list_version();
            self.after_remove(0);
            if self.selected.is_some() {
                self.request_snapshot(crate::store_service::Scope::BODY);
            }
        } else {
            for it in &mut self.items {
                if id_set.contains(&it.meta.id) {
                    it.meta.flags = action.apply_flags(it.meta.flags);
                }
            }
            self.bump_list_version();
        }
        self.undo.push(Undo::PendingBatch { token, what: what.clone() });
        self.undo.truncate_front(50);
        self.inbox.clear_bulk();
        self.toast(&what);
        self.notice = Some((format!("{what} · ⌘Z to undo"), false));
        svc.send_write(crate::store_service::WriteCmd::ApplyBatchAction {
            token,
            write_seq,
            ids,
            action,
            now: crate::compose::now(),
            what,
        });
    }

    /// Snoozes every selected message until `until` (batched with progress pill for large selections).
    pub fn bulk_snooze(&mut self, until: i64) {
        let count = self.inbox.bulk_count();
        if count == 0 {
            return;
        }
        let when = crate::snooze::until_label(until, self.now_secs(), self.snooze_offset());
        let what = format!("Snoozed {} thread{}", crate::inbox_view::format_thousands(count), if count == 1 { "" } else { "s" });
        let n_fx = self.fx.next();
        self.fx.exit = crate::motion::RowExit::Fold;
        self.fx.snooze = n_fx;
        self.fx.haptics.push(crate::motion::haptic::SNOOZE);

        if self.sample {
            let ids = self.collect_selected_loaded_ids();
            if ids.is_empty() {
                self.inbox.clear_bulk();
                return;
            }
            self.inbox.clear_bulk();
            if ids.len() > crate::inbox_view::BULK_BATCH_SIZE {
                let total = ids.len();
                self.inbox.bulk_progress = Some(crate::inbox_view::BulkProgress { verb: "Snoozing".into(), done: 0, total });
                self.inbox.bulk_job = Some(crate::inbox_view::SampleBulkJob {
                    kind: crate::inbox_view::SampleBulkKind::Snooze { until, when },
                    ids,
                    cursor: 0,
                    total,
                    what,
                    moved: true,
                    snapshot: Vec::with_capacity(total),
                });
                return;
            }
            let id_set: std::collections::HashSet<&MessageId> = ids.iter().collect();
            let snapshot: Vec<(usize, ListItem)> =
                self.items.iter().enumerate().filter(|(_, it)| id_set.contains(&it.meta.id)).map(|(i, it)| (i, it.clone())).collect();
            for id in &ids {
                self.inbox.snoozed_until.insert(id.clone(), until);
            }
            self.inbox.snoozed_count += ids.len() as u32;
            self.items.retain(|it| !id_set.contains(&it.meta.id));
            self.sample_items.retain(|it| !id_set.contains(&it.meta.id));
            self.bump_list_version();
            self.after_remove(0);
            self.undo.push(Undo::BatchSample { items: snapshot, what: what.clone(), moved: true });
            self.toast(&what);
            self.notice = Some((format!("{what} until {when} · ⌘Z to undo"), false));
            return;
        }

        let entire = self.inbox.bulk_query.as_ref().is_some_and(|q| q.entire_folder);
        if entire || count > crate::inbox_view::BULK_BATCH_SIZE {
            let target = self.build_worker_bulk_target();
            let now = self.now_secs();
            let off = self.snooze_offset();
            self.inbox.clear_bulk();
            self.inbox.bulk_progress = Some(crate::inbox_view::BulkProgress { verb: "Snoozing".into(), done: 0, total: count });
            crate::worker::run_bulk_snooze(target, until, now, off, count);
            return;
        }

        let ids = self.collect_selected_loaded_ids();
        if ids.is_empty() {
            self.inbox.clear_bulk();
            return;
        }
        let Some(svc) = self.store_service() else { return };
        let write_seq = svc.begin_ui_write();
        let id_set: std::collections::HashSet<&MessageId> = ids.iter().collect();
        for id in &ids {
            self.inbox.snoozed_until.insert(id.clone(), until);
        }
        self.inbox.snoozed_count += ids.len() as u32;
        let unread_dropped = self.items.iter().filter(|it| id_set.contains(&it.meta.id) && it.meta.unread()).count() as u32;
        self.unread = self.unread.saturating_sub(unread_dropped);
        self.items.retain(|it| !id_set.contains(&it.meta.id));
        self.bump_list_version();
        self.after_remove(0);
        if self.selected.is_some() {
            self.request_snapshot(crate::store_service::Scope::BODY);
        }
        self.undo.push(Undo::BatchSnooze { messages: ids.clone() });
        self.inbox.clear_bulk();
        self.toast(&what);
        self.notice = Some((format!("{what} until {when} · ⌘Z to undo"), false));
        svc.send_write(crate::store_service::WriteCmd::SnoozeBatch { write_seq, ids, until, now: self.now_secs() });
    }

    /// Dismisses the Morning Briefing card (`D`).
    pub fn dismiss_briefing(&mut self) {
        self.inbox.briefing_dismissed = true;
        self.inbox.show_briefing = false;
    }

    /// `Esc` in inbox: clears bulk select first, then account filter, then active search.
    pub fn handle_escape(&mut self) -> bool {
        if self.inbox.is_bulk_active() {
            self.inbox.clear_bulk();
            return true;
        }
        if !self.inbox.account_filter.is_empty() {
            self.clear_account_filter();
            return true;
        }
        if self.searching() {
            self.close_search();
            return true;
        }
        false
    }

    /// Sets or clears the compose follow-up reminder (Plus, lead decision 6).
    pub fn set_compose_follow_up(&mut self, days: Option<u32>) {
        if days.is_some() && !self.me.as_ref().is_some_and(|m| m.is_plus()) {
            let (name, blurb) = crate::account::features::FOLLOW_UPS;
            if let Some(c) = self.compose.as_mut() {
                c.follow_up_open = false;
            }
            self.limit = Some(crate::account::Limit::Feature { name, blurb });
            return;
        }
        if let Some(c) = self.compose.as_mut() {
            c.follow_up_days = days;
            c.follow_up_open = false;
        }
    }

    /// Records a follow-up reminder for a sent or scheduled draft.
    pub fn create_follow_up_for_draft(&mut self, d: &pm_core::Draft, send_at: i64, days: u32) {
        let remind_at = send_at + i64::from(days) * 86_400;
        let thread = d
            .source
            .as_ref()
            .and_then(|sid| self.items.iter().find(|it| &it.meta.id == sid).map(|it| it.meta.thread.clone()))
            .or_else(|| d.in_reply_to.as_deref().map(pm_core::ThreadId::new))
            .unwrap_or_else(|| pm_core::ThreadId::new(&d.id));
        let fu = pm_store::FollowUp {
            id: format!("fu-{}", d.id),
            account: d.account.clone(),
            thread,
            message_id: d.source.clone(),
            header_id: d.in_reply_to.clone(),
            recipient: d.to.clone(),
            subject: if d.subject.is_empty() { "(no subject)".into() } else { d.subject.clone() },
            snippet: pm_core::snippet_of(&d.body, 140),
            sent_at: send_at,
            remind_at,
            triggered: false,
        };
        self.inbox.follow_ups.push(fu.clone());
        self.inbox.follow_ups.sort_by_key(|f| (!f.triggered, f.remind_at));
        self.inbox.smart_counts.insert(pm_store::SmartView::FollowUps, self.inbox.follow_ups.len() as u32);
        if !self.sample {
            crate::worker::save_follow_up(fu);
        }
    }

    /// Dismisses a follow-up reminder by id.
    pub fn dismiss_follow_up(&mut self, id: &str) {
        self.inbox.follow_ups.retain(|f| f.id != id);
        self.inbox.smart_counts.insert(pm_store::SmartView::FollowUps, self.inbox.follow_ups.len() as u32);
        if self.inbox.selected_follow_up.as_deref() == Some(id) {
            self.inbox.selected_follow_up = self.inbox.follow_ups.first().map(|f| f.id.clone());
        }
        if !self.sample {
            crate::worker::delete_follow_up(id.to_owned());
        }
        self.notice = Some(("Follow-up reminder cleared".into(), false));
    }

    /// Reschedules a follow-up reminder by pushing it out `days` from `max(now, current remind_at)`.
    pub fn reschedule_follow_up(&mut self, id: &str, days: u32) {
        let now = self.now_secs();
        let mut new_at = now + i64::from(days) * 86_400;
        if let Some(f) = self.inbox.follow_ups.iter_mut().find(|f| f.id == id) {
            new_at = f.remind_at.max(now) + i64::from(days) * 86_400;
            f.remind_at = new_at;
            f.triggered = false;
        }
        self.inbox.follow_ups.sort_by_key(|f| (!f.triggered, f.remind_at));
        if !self.sample {
            crate::worker::reschedule_follow_up(id.to_owned(), new_at);
        }
        self.notice = Some((format!("Follow-up rescheduled for +{days} day{}", if days == 1 { "" } else { "s" }), false));
    }

    /// User's first name for the Morning Briefing greeting.
    pub fn first_name(&self) -> String {
        let full = self.me.as_ref().and_then(|m| m.user.name.as_deref()).filter(|n| !n.is_empty()).unwrap_or("Alex Rivera");
        full.split_whitespace().next().unwrap_or("Alex").to_owned()
    }
}

/// Parses and sanitizes a cached source for the reader.
///
/// `Body.html` keeps the sanitized body fragment so the reader can wrap it dynamically for Dark
/// or Light mode and re-render live when the appearance changes.
#[allow(dead_code)]
pub fn render_body(id: &MessageId, raw: &[u8]) -> Body {
    let parsed = pm_sync::parse::body(raw);
    let (html, blocked) = match &parsed.html {
        Some(h) => {
            let s = pm_render::sanitize(h, pm_render::Options::default());
            (Some(s.html), s.blocked_images)
        }
        None => (None, 0),
    };
    Body { id: Some(id.clone()), html, text: Some(parsed.text), blocked_images: blocked, earlier: Vec::new() }
}

// ───────────────────────────── accounts HUD, triage & unsubscribe (Package D) ─────────────────────────────

impl AppState {
    /// Per-account unread count for the Account Switcher HUD, palette and sidebar.
    pub fn account_unread(&self, id: &AccountId) -> u32 {
        if let Some(&n) = self.inbox.account_unreads.get(id) {
            return n;
        }
        let pool = if self.sample && !self.sample_items.is_empty() { &self.sample_items } else { &self.items };
        pool.iter().filter(|it| &it.meta.account == id && it.meta.unread()).count() as u32
    }

    /// Count of awake inbox messages waiting on a reply (uses sample heuristic when in sample mode).
    pub fn needs_reply_badge_count(&self) -> u32 {
        if self.inbox.needs_reply_count > 0 || !self.sample {
            return self.inbox.needs_reply_count;
        }
        let q = pm_store::query::parse("is:needs-reply");
        let now = self.now_secs();
        self.sample_items.iter().filter(|it| crate::search::sample_matches(&q, it, &self.accounts, now, &self.search_ui)).count() as u32
    }

    /// Opens or toggles the ⌘0-8 "Switch account" HUD.
    pub fn open_account_hud(&mut self) {
        if self.account_hud.is_some() {
            self.account_hud = None;
            return;
        }
        let active_slot = match &self.folder {
            Folder::Account(id) => self.accounts.iter().position(|a| &a.id == id).map(|idx| idx + 1).unwrap_or(0),
            _ => 0,
        };
        self.palette = None;
        self.shortcuts = false;
        self.account_hud = Some(active_slot);
    }

    /// Jumps to slot `0` (All Inboxes) or `1..=8` (account index `slot - 1`) and closes the HUD.
    pub fn jump_to_account_slot(&mut self, slot: usize) {
        self.account_hud = None;
        self.triage = None;
        self.search = TextEdit::new("");
        self.search_ui.open = false;
        self.before_search = None;
        if slot == 0 {
            self.set_folder(Folder::AllInboxes);
            return;
        }
        if let Some(a) = self.accounts.get(slot - 1).cloned() {
            self.set_folder(Folder::Account(a.id));
        }
    }

    /// Starts full-window Keyboard Triage mode (`⇧T`) over the current inbox list.
    pub fn start_triage(&mut self) {
        self.palette = None;
        self.account_hud = None;
        self.shortcuts = false;
        self.search_ui.open = false;
        if self.sample {
            self.finish_start_triage(self.sample_items.clone());
        } else if !self.items.is_empty() && !self.searching() {
            self.finish_start_triage(self.items.clone());
        } else if let Some(svc) = self.store_service() {
            svc.request_triage_queue();
        } else {
            self.finish_start_triage(Vec::new());
        }
    }

    pub fn finish_start_triage(&mut self, queue: Vec<ListItem>) {
        let now = self.now_secs();
        let mut t = crate::triage::TriageState::start(queue, now);
        if let Some(first) = t.current().cloned() {
            self.select_item_for_triage(&first);
        }
        t.active_key = 0;
        self.triage = Some(t);
    }

    pub fn exit_triage(&mut self) {
        self.triage = None;
    }

    fn select_item_for_triage(&mut self, item: &ListItem) {
        if let Some(pos) = self.items.iter().position(|i| i.meta.id == item.meta.id) {
            self.select(pos);
        } else if self.sample {
            self.body = crate::sample::body(item);
        } else if let Some(svc) = self.store_service() {
            svc.request_triage_body(item.clone());
        }
    }

    /// Triage `E`: archives the current card and advances.
    pub fn triage_archive(&mut self) {
        let Some(cur) = self.triage.as_ref().and_then(|t| t.current()).cloned() else { return };
        let who = cur.meta.from.as_ref().map(|f| f.display().to_owned()).unwrap_or_else(|| cur.meta.subject.clone());
        if let Some(pos) = self.items.iter().position(|i| i.meta.id == cur.meta.id) {
            self.selected = Some(pos);
            self.archive();
        }
        if let Some(t) = self.triage.as_mut() {
            t.active_key = 0;
            t.clear_current(crate::triage::TriageStepKind::Archived, format!("Archived {who}"));
        }
        if let Some(next) = self.triage.as_ref().and_then(|t| t.current()).cloned() {
            self.select_item_for_triage(&next);
        }
    }

    /// Triage `R`: opens Reply matched to the current card's landing address.
    pub fn triage_reply(&mut self) {
        let Some(cur) = self.triage.as_ref().and_then(|t| t.current()).cloned() else { return };
        if let Some(pos) = self.items.iter().position(|i| i.meta.id == cur.meta.id) {
            self.selected = Some(pos);
        }
        if let Some(t) = self.triage.as_mut() {
            t.active_key = 1;
        }
        self.open_answer(pm_core::DraftKind::Reply);
    }

    /// Triage `S` / `H`: snoozes the current card (uses default first preset or opens picker).
    pub fn triage_snooze(&mut self, until: Option<i64>) {
        let Some(cur) = self.triage.as_ref().and_then(|t| t.current()).cloned() else { return };
        let target_until = until.or_else(|| self.snooze_presets().first().map(|p| p.until));
        let Some(u) = target_until else { return };
        let when = crate::snooze::until_label(u, self.now_secs(), self.snooze_offset());
        let who = cur.meta.from.as_ref().map(|f| f.display().to_owned()).unwrap_or_else(|| cur.meta.subject.clone());
        if let Some(pos) = self.items.iter().position(|i| i.meta.id == cur.meta.id) {
            self.selected = Some(pos);
            self.snooze_selected(u);
        }
        if let Some(t) = self.triage.as_mut() {
            t.active_key = 2;
            t.clear_current(crate::triage::TriageStepKind::Snoozed, format!("Snoozed {who} · {when}"));
        }
        if let Some(next) = self.triage.as_ref().and_then(|t| t.current()).cloned() {
            self.select_item_for_triage(&next);
        }
    }

    /// Triage `U` or inbox `⇧X`: executes RFC 8058 one-click List-Unsubscribe POST directly from
    /// this device (or falls back to `mailto:` compose / browser HTTPS).
    pub fn unsubscribe_current(&mut self, tx: &mut rune::Tx) {
        let in_triage = self.triage.is_some();
        let item = if in_triage { self.triage.as_ref().and_then(|t| t.current()).cloned() } else { self.selected_item().cloned() };
        let Some(item) = item else { return };
        let sender = item.meta.from.as_ref().map(|f| f.display().to_owned()).unwrap_or_else(|| "sender".into());

        if self.sample {
            if let Some(t) = self.triage.as_mut() {
                t.active_key = 3;
                t.clear_current(crate::triage::TriageStepKind::Unsubscribed, format!("Unsubscribed from {sender}"));
            }
            if let Some(next) = self.triage.as_ref().and_then(|t| t.current()).cloned() {
                self.select_item_for_triage(&next);
            }
            self.notice = Some((format!("Unsubscribed from {sender} (RFC 8058 one-click)"), false));
            return;
        }

        if let Some((cached_id, info)) = self.reader.cached_unsubscribe.clone()
            && cached_id == item.meta.id
        {
            self.apply_unsubscribe_info(&item, sender, Some(info), tx);
            return;
        }
        if let Some(svc) = self.store_service() {
            svc.request_unsubscribe_headers(item, sender);
        } else {
            self.notice = Some(("Message headers not cached yet · open it once to unsubscribe".into(), true));
        }
    }

    pub fn apply_unsubscribe_info(
        &mut self,
        item: &ListItem,
        sender: String,
        info: Option<crate::unsubscribe::UnsubscribeInfo>,
        tx: &mut rune::Tx,
    ) {
        let Some(info) = info else {
            self.notice = Some(("Message headers not cached yet · open it once to unsubscribe".into(), true));
            return;
        };
        if let Some(url) = info.one_click_url {
            if let Some(t) = self.triage.as_mut() {
                t.active_key = 3;
                t.unsub_busy = true;
                t.clear_current(crate::triage::TriageStepKind::Unsubscribed, format!("Unsubscribing from {sender}…"));
            }
            if let Some(next) = self.triage.as_ref().and_then(|t| t.current()).cloned() {
                self.select_item_for_triage(&next);
            }
            crate::worker::unsubscribe_one_click(url, sender);
        } else if let Some(mailto) = info.mailto {
            let mut c = Compose::new_message(self.sender_choices(), Some(&item.meta.account));
            c.to = TextEdit::new(mailto.to);
            c.subject = TextEdit::new(mailto.subject);
            if !mailto.body.is_empty() {
                c.body = TextEdit::new(mailto.body).with_return_inserts_newline(true);
            }
            self.compose = Some(c);
            self.notice = Some((format!("Prepared unsubscribe email for {sender}"), false));
        } else if let Some(url) = info.http_url {
            crate::ui::parts::open(tx, &url);
            self.notice = Some((format!("Opened unsubscribe link for {sender}"), false));
        } else {
            let msg = format!("No List-Unsubscribe header on {sender}");
            if let Some(t) = self.triage.as_mut() {
                t.toast = Some(crate::triage::TriageToast { message: msg.clone(), action: None, count: None, is_error: true });
            }
            self.notice = Some((msg, true));
        }
    }

    /// Triage `J`: skips current message and moves to next.
    pub fn triage_next(&mut self) {
        if let Some(t) = self.triage.as_mut() {
            t.active_key = 4;
            t.advance(false);
        }
        if let Some(next) = self.triage.as_ref().and_then(|t| t.current()).cloned() {
            self.select_item_for_triage(&next);
        }
    }

    /// Triage `K`: returns to the previous card.
    pub fn triage_prev(&mut self) {
        if let Some(t) = self.triage.as_mut() {
            t.prev();
        }
        if let Some(cur) = self.triage.as_ref().and_then(|t| t.current()).cloned() {
            self.select_item_for_triage(&cur);
        }
    }

    /// Triage `⇧U`: keeps the message unread and moves to the next card.
    pub fn triage_keep_unread(&mut self) {
        let Some(cur) = self.triage.as_ref().and_then(|t| t.current()).cloned() else { return };
        if cur.meta.flags.seen
            && let Some(pos) = self.items.iter().position(|i| i.meta.id == cur.meta.id)
        {
            self.selected = Some(pos);
            self.act(pm_core::MailAction::Seen { on: false });
        }
        if let Some(t) = self.triage.as_mut() {
            t.advance(true);
        }
        if let Some(next) = self.triage.as_ref().and_then(|t| t.current()).cloned() {
            self.select_item_for_triage(&next);
        }
    }

    /// Triage `Z`: undoes the newest triage step and reverses the underlying mail action.
    pub fn triage_undo(&mut self) -> bool {
        let Some(step) = self.triage.as_mut().and_then(|t| t.undo()) else { return false };
        if matches!(step.kind, crate::triage::TriageStepKind::Archived | crate::triage::TriageStepKind::Snoozed) {
            let _ = self.undo_last();
        }
        self.select_item_for_triage(&step.item);
        true
    }
}

/// The Mac's name for the device list ("Alex's MacBook Pro").
pub fn device_name() -> String {
    // Headless scenes and tests never show the real machine's name.
    if rune::is_headless() || cfg!(test) {
        return "Mac mini".into();
    }
    #[cfg(target_os = "macos")]
    if let Ok(out) = std::process::Command::new("/usr/sbin/scutil").args(["--get", "ComputerName"]).output() {
        let n = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        if !n.is_empty() {
            return n;
        }
    }
    "Mac".into()
}

/// Package G (macOS integration) helpers on [`AppState`].
impl AppState {
    /// Selects a message by id if present in the current list.
    pub fn select_message_id(&mut self, id: &MessageId) -> bool {
        if let Some(idx) = self.items.iter().position(|it| &it.meta.id == id) {
            self.select(idx);
            true
        } else {
            false
        }
    }

    /// Applies `action` to an explicit `message_id` (used by context menus, notifications, and menu bar extra).
    pub fn act_on_message(&mut self, id: &MessageId, action: pm_core::MailAction) {
        let prev = self.selected;
        if self.select_message_id(id) {
            if matches!(
                action,
                pm_core::MailAction::Seen { on: true }
                    | pm_core::MailAction::MoveToRole { .. }
                    | pm_core::MailAction::CopyThenArchive { .. }
            ) {
                crate::macos::notify::remove_message(id);
            }
            self.act(action);
            if let Some(p) = prev
                && p < self.items.len()
                && self.items[p].meta.id != *id
                && !self.items.is_empty()
            {
                self.selected = Some(p.min(self.items.len() - 1));
            }
        }
    }

    /// Snoozes an explicit `message_id` until Unix timestamp `until`.
    pub fn snooze_message(&mut self, id: &MessageId, until: i64) {
        if self.select_message_id(id) {
            crate::macos::notify::remove_message(id);
            self.snooze_selected(until);
        }
    }

    /// Opens the composer pre-populated from a `mailto:` URL or macOS Services selection.
    pub fn open_mailto(&mut self, draft: &crate::macos::services::MailtoDraft) {
        self.settings = None;
        self.phase = Phase::Inbox;
        if self.accounts.is_empty() {
            self.notice = Some(("Add a mailbox before composing a message".into(), true));
            return;
        }
        let mut c = Compose::new_message(self.sender_choices(), self.accounts.first().map(|a| &a.id));
        if !draft.to.is_empty() {
            c.to = TextEdit::new(draft.to.join(", "));
        }
        if !draft.cc.is_empty() {
            c.cc = TextEdit::new(draft.cc.join(", "));
            c.show_cc = true;
        }
        if !draft.bcc.is_empty() {
            c.bcc = TextEdit::new(draft.bcc.join(", "));
            c.show_cc = true;
        }
        if let Some(subj) = &draft.subject {
            c.subject = TextEdit::new(subj.clone());
        }
        if let Some(body) = &draft.body {
            c.body = TextEdit::new(format!("{body}{}", c.body.text)).with_return_inserts_newline(true);
        }
        c.in_reply_to = draft.in_reply_to.clone();
        self.compose = Some(c);
    }

    /// Opens a reply to `msg_id` with a specific sending identity pre-selected (`Reply as…`).
    pub fn open_reply_as(&mut self, msg_id: &MessageId, account_id: &AccountId, email: &str) {
        self.compose = None;
        if !self.select_message_id(msg_id) {
            return;
        }
        self.open_answer(pm_core::DraftKind::Reply);
        if let Some(c) = self.compose.as_mut()
            && let Some(pos) = c.choices.iter().position(|ch| &ch.account == account_id && ch.address.email.eq_ignore_ascii_case(email))
        {
            c.from = pos;
        }
    }

    /// Sends a quick inline reply from a macOS Notification Center inline-reply action.
    pub fn send_quick_reply(&mut self, msg_id: &MessageId, reply_text: &str) {
        if !self.select_message_id(msg_id) {
            return;
        }
        self.compose = None;
        self.open_answer(pm_core::DraftKind::Reply);
        if let Some(c) = self.compose.as_mut() {
            c.body = TextEdit::new(format!("{}{}", reply_text.trim(), c.body.text)).with_return_inserts_newline(true);
        }
        self.send_compose();
        crate::macos::notify::remove_message(msg_id);
    }

    /// Executes a drag-and-drop onto a sidebar folder target (same-account move, or cross-account
    /// copy-then-archive through the op log).
    pub fn drop_message_on_target(&mut self, msg_id: &MessageId, target: crate::macos::drag::DropTarget) {
        let Some(item) = self.items.iter().find(|it| &it.meta.id == msg_id).cloned() else {
            return;
        };
        let cross = target.is_cross_account(&item.meta.account);
        let dst_label = target.destination_label();
        let dst_color = target.target_color();
        let action = match target {
            crate::macos::drag::DropTarget::Role { role, .. } => pm_core::MailAction::MoveToRole { role },
            crate::macos::drag::DropTarget::AccountInbox { account_id, .. } => {
                let target_mb = pm_core::MailboxId::for_remote(&account_id, "INBOX");
                if cross {
                    pm_core::MailAction::CopyThenArchive {
                        target_account: account_id,
                        target_mailbox: target_mb,
                        target_remote_name: "INBOX".into(),
                    }
                } else {
                    pm_core::MailAction::MoveToRole { role: MailboxRole::Inbox }
                }
            }
            crate::macos::drag::DropTarget::Mailbox { account_id, mailbox_id, remote_name, .. } => {
                if cross {
                    pm_core::MailAction::CopyThenArchive {
                        target_account: account_id,
                        target_mailbox: mailbox_id,
                        target_remote_name: remote_name,
                    }
                } else {
                    pm_core::MailAction::MoveTo { mailbox: mailbox_id }
                }
            }
        };
        self.act_on_message(msg_id, action);
        if cross {
            let done = format!("Copied to {dst_label} & archived");
            if self.sample {
                self.toast(&done);
                self.notice = Some((format!("{done} · z to undo"), false));
            } else {
                // The copy runs through the op log; the pill shows until pm-sync reports back.
                let op_id = match self.undo.last() {
                    Some(Undo::Op { op, .. }) => Some(*op),
                    _ => None,
                };
                self.macos.copy_progress = Some(crate::macos::drag::CopyProgress {
                    op_id,
                    source_email: item.account_email.clone(),
                    source_color: item.account_color,
                    dest_label: dst_label,
                    dest_color: dst_color,
                    stage: crate::macos::drag::CopyStage::Queued,
                    done_text: done,
                });
            }
        } else {
            self.toast(&format!("Moved to {dst_label}"));
            self.notice = Some((format!("Moved to {dst_label} · z to undo"), false));
        }
    }

    /// Toggles mute on the currently selected thread (or every thread in the bulk selection).
    pub fn toggle_mute_selected(&mut self) {
        if self.has_bulk_selection() {
            let threads: Vec<pm_core::ThreadId> =
                self.items.iter().filter(|it| self.inbox.is_checked(&it.meta.id)).map(|it| it.meta.thread.clone()).collect();
            if threads.is_empty() {
                return;
            }
            let any_unmuted = threads.iter().any(|t| !self.macos.muted_threads.contains(t));
            for t in &threads {
                if any_unmuted {
                    self.macos.muted_threads.insert(t.clone());
                } else {
                    self.macos.muted_threads.remove(t);
                }
            }
            let n = threads.len();
            let what = if any_unmuted {
                format!("Muted {n} thread{}", if n == 1 { "" } else { "s" })
            } else {
                format!("Unmuted {n} thread{}", if n == 1 { "" } else { "s" })
            };
            self.toast(&what);
            if !self.sample {
                let list: Vec<String> = self.macos.muted_threads.iter().map(|t| t.as_str().to_owned()).collect();
                if let Ok(json) = serde_json::to_string(&list) {
                    crate::worker::set_pref_owned(crate::macos::notify::pref_keys::MUTED_THREADS, json);
                }
            }
            return;
        }
        if let Some(id) = self.selected_item().map(|it| it.meta.id.clone()) {
            self.toggle_mute_message(&id);
        }
    }

    /// Toggles notification mute on `msg_id`'s thread and persists locally.
    pub fn toggle_mute_message(&mut self, msg_id: &MessageId) {
        let Some(thread) = self.items.iter().find(|it| &it.meta.id == msg_id).map(|it| it.meta.thread.clone()) else {
            return;
        };
        if self.macos.muted_threads.remove(&thread) {
            self.toast("Thread unmuted");
        } else {
            self.macos.muted_threads.insert(thread);
            self.toast("Thread muted");
        }
        if !self.sample {
            let list: Vec<String> = self.macos.muted_threads.iter().map(|t| t.as_str().to_owned()).collect();
            if let Ok(json) = serde_json::to_string(&list) {
                crate::worker::set_pref_owned(crate::macos::notify::pref_keys::MUTED_THREADS, json);
            }
        }
    }

    /// Blocks the sender of the selected message (or every sender in the bulk selection).
    pub fn block_selected_sender(&mut self) {
        if self.has_bulk_selection() {
            let senders: Vec<String> = self
                .items
                .iter()
                .filter(|it| self.inbox.is_checked(&it.meta.id))
                .filter_map(|it| it.meta.from.as_ref().map(|a| a.email.trim().to_ascii_lowercase()))
                .collect();
            if senders.is_empty() {
                return;
            }
            for addr in &senders {
                self.macos.blocked_senders.insert(addr.clone());
            }
            if !self.sample {
                let list: Vec<String> = self.macos.blocked_senders.iter().cloned().collect();
                if let Ok(json) = serde_json::to_string(&list) {
                    crate::worker::set_pref_owned(crate::macos::notify::pref_keys::BLOCKED_SENDERS, json);
                }
            }
            self.bulk_act(pm_core::MailAction::MoveToRole { role: MailboxRole::Trash });
            return;
        }
        if let Some(id) = self.selected_item().map(|it| it.meta.id.clone()) {
            self.block_message_sender(&id);
        }
    }

    /// Blocks the sender of `msg_id` (silences future notifications and moves message to Trash).
    pub fn block_message_sender(&mut self, msg_id: &MessageId) {
        let Some(addr) = self
            .items
            .iter()
            .find(|it| &it.meta.id == msg_id)
            .and_then(|it| it.meta.from.as_ref())
            .map(|a| a.email.trim().to_ascii_lowercase())
        else {
            return;
        };
        self.macos.blocked_senders.insert(addr.clone());
        if !self.sample {
            let list: Vec<String> = self.macos.blocked_senders.iter().cloned().collect();
            if let Ok(json) = serde_json::to_string(&list) {
                crate::worker::set_pref_owned(crate::macos::notify::pref_keys::BLOCKED_SENDERS, json);
            }
        }
        self.act_on_message(msg_id, pm_core::MailAction::MoveToRole { role: MailboxRole::Trash });
        self.toast(&format!("Blocked {addr}"));
    }

    /// Toggles a local label on `msg_id` (context menu Label submenu).
    pub fn toggle_message_label(&mut self, msg_id: &MessageId, label: &str) {
        let entry = self.macos.message_labels.entry(msg_id.clone()).or_default();
        if let Some(pos) = entry.iter().position(|l| l == label) {
            entry.remove(pos);
            self.toast(&format!("Removed label {label}"));
        } else {
            entry.push(label.to_owned());
            self.toast(&format!("Labeled {label}"));
        }
    }

    /// An account's sidebar folders in A's tree order (`inbox.folder_orders`), for G's drop
    /// targets and the context menu's Move to submenu.
    pub fn account_folders(&self, account_id: &AccountId) -> Vec<pm_core::Mailbox> {
        let Some(acct) = self.account(account_id) else { return Vec::new() };
        let ord = self.inbox.folder_orders.get(account_id).map(Vec::as_slice).unwrap_or(&[]);
        crate::inbox_view::build_account_tree(acct, &self.inbox.mailboxes, ord).into_iter().map(|n| n.mailbox).collect()
    }

    /// Expands an account's folder tree (G's drag auto-expand and context menu).
    pub fn expand_account(&mut self, account_id: &AccountId) {
        self.ensure_account_folders(account_id);
        self.inbox.expanded_accounts.insert(account_id.clone());
    }

    /// Sample scenes only: gives an account that has just an Inbox a few user folders so the
    /// drag-to-folder and Move to scenes have targets. Live accounts read `inbox.mailboxes` from
    /// the store (`reload_from_store`).
    pub fn ensure_account_folders(&mut self, account_id: &AccountId) {
        if !self.sample || self.inbox.mailboxes.iter().any(|m| &m.account == account_id && m.role == MailboxRole::Other) {
            return;
        }
        let names: &[(&str, MailboxRole, u32)] = if account_id.as_str().contains('1') {
            &[("Invoices", MailboxRole::Other, 3), ("Payouts", MailboxRole::Other, 18), ("Tax 2026", MailboxRole::Other, 12)]
        } else {
            &[("Clients", MailboxRole::Other, 5), ("Escalations", MailboxRole::Other, 2), ("Archive · FY25", MailboxRole::Archive, 0)]
        };
        if !self.inbox.mailboxes.iter().any(|m| &m.account == account_id && m.role == MailboxRole::Inbox) {
            self.inbox.mailboxes.push(pm_core::Mailbox {
                id: pm_core::MailboxId::for_remote(account_id, "INBOX"),
                account: account_id.clone(),
                remote_name: "INBOX".into(),
                name: "Inbox".into(),
                role: MailboxRole::Inbox,
                uid_validity: Some(1),
                unread: 0,
                total: 4,
            });
        }
        for (name, role, unread) in names {
            self.inbox.mailboxes.push(pm_core::Mailbox {
                id: pm_core::MailboxId::for_remote(account_id, name),
                account: account_id.clone(),
                remote_name: (*name).into(),
                name: (*name).into(),
                role: *role,
                uid_validity: Some(1),
                unread: *unread,
                total: *unread + 4,
            });
        }
    }

    /// Persists `s.macos.notify` to the local encrypted SQLite `kv` store (`pref.notify.config`).
    pub fn persist_notify_prefs(&mut self) {
        if !self.sample {
            crate::worker::set_pref_owned(crate::macos::notify::pref_keys::CONFIG, self.macos.notify.to_json());
        }
        self.macos.last_dock_badge = None;
        self.macos.last_menu_sig = None;
    }

    /// Requests macOS to set Penmail as the default `mailto:` handler.
    pub fn request_default_mail_app(&mut self) {
        if self.sample {
            self.notice = Some(("Registered Penmail as default mail app".into(), false));
            return;
        }
        let handle = crate::worker::handle();
        crate::macos::services::set_as_default_mail_app(move |res| {
            if let Some(h) = handle {
                h.update(move |s, _| {
                    s.macos.last_menu_sig = None;
                    s.notice = Some(match res {
                        Ok(()) => ("Penmail is now your default mail app".into(), false),
                        Err(e) => (e, true),
                    });
                });
            }
        });
    }

    /// Triggers an immediate user-initiated sync pass across all connected accounts.
    pub fn sync_all_accounts(&mut self) {
        if self.sample {
            self.toast("All mailboxes synced");
            return;
        }
        self.start_check_all();
    }

    /// Triggers an immediate user-initiated sync pass for one account.
    pub fn sync_account(&mut self, account_id: &AccountId) {
        if self.sample {
            self.toast("Mailbox synced");
            return;
        }
        if !self.sys.network_online {
            self.notice = Some(("Offline · will sync when reconnected".into(), true));
            return;
        }
        if self.syncing_accounts.contains(account_id) && self.sync_reasons.get(account_id).is_some_and(|r| r.user) {
            return;
        }
        self.start_sync(account_id, SyncReason::User);
        crate::worker::sync_account_now(account_id.clone());
    }

    /// Marks every currently visible unread message as read.
    pub fn mark_all_visible_read(&mut self) {
        let ids: Vec<MessageId> = self
            .visible()
            .into_iter()
            .filter_map(|idx| {
                let it = &self.items[idx];
                it.meta.unread().then(|| it.meta.id.clone())
            })
            .collect();
        for id in ids {
            self.act_on_message(&id, pm_core::MailAction::Seen { on: true });
        }
    }

    /// Marks every unread message in `account_id` as read.
    pub fn mark_account_read(&mut self, account_id: &AccountId) {
        let ids: Vec<MessageId> =
            self.items.iter().filter(|it| &it.meta.account == account_id && it.meta.unread()).map(|it| it.meta.id.clone()).collect();
        for id in ids {
            self.act_on_message(&id, pm_core::MailAction::Seen { on: true });
        }
    }

    /// Bumps the list version counter and clears cached list aggregates when `items` or
    /// `accounts` change.
    pub fn bump_list_version(&mut self) {
        self.list_version = self.list_version.wrapping_add(1);
        self.needs_reply_cache = None;
    }

    #[cfg(test)]
    pub fn list_version(&self) -> u64 {
        self.list_version
    }

    /// Allocation-free count of `self.items` awaiting a human reply.
    pub fn count_needs_reply(&self) -> u32 {
        self.items
            .iter()
            .filter(|it| crate::macos::notify::looks_needs_reply_with_own(&it.meta, self.accounts.iter().map(|a| a.email.as_str())))
            .count() as u32
    }

    /// Cached count of `self.items` awaiting a human reply (used by Dock badge and Menu Bar Extra).
    /// Recomputes only when `items` or `accounts` change.
    pub fn needs_reply_count(&mut self) -> u32 {
        let key = (self.list_version, self.items.len(), self.accounts.len(), self.items.as_ptr() as usize, self.accounts.as_ptr() as usize);
        if let Some((ver, ilen, alen, iptr, aptr, count)) = self.needs_reply_cache
            && (ver, ilen, alen, iptr, aptr) == key
        {
            return count;
        }
        let count = self.count_needs_reply();
        self.needs_reply_cache = Some((key.0, key.1, key.2, key.3, key.4, count));
        count
    }

    /// Borrows `self.items` awaiting a human reply without allocating or cloning.
    pub fn iter_needs_reply(&self) -> impl Iterator<Item = &ListItem> {
        self.items
            .iter()
            .filter(|it| crate::macos::notify::looks_needs_reply_with_own(&it.meta, self.accounts.iter().map(|a| a.email.as_str())))
    }

    /// Messages awaiting a human reply (used by Menu Bar Extra popover and tests).
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn needs_reply_items(&self) -> Vec<ListItem> {
        self.iter_needs_reply().cloned().collect()
    }
}
