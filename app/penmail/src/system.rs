//! System states (Package F): network reachability & offline Outbox, auth-expired banners &
//! reconnect flows, classified error cards (SMTP 535, DSN bounce, attachment cap, HTTP 429,
//! TLS certificate change, disk space), ⌘R check-all drawer, and 180ms reader skeleton gate.

use std::collections::{HashMap, HashSet};

use pm_core::{Account, AccountId, Draft, DraftKind, DraftState, MessageId, ProviderKind};
use pm_sync::disk::DiskStatus;
use pm_sync::dsn::BounceReport;
use rune::{TextEdit, Tx};

use crate::compose::{Compose, Outcome, SendState};
use crate::state::{AppState, Folder};

/// Threshold before showing the reading-pane skeleton on a cold body fetch (`states-06` #03).
pub const READER_SKELETON_DELAY_SECS: f64 = 0.180;
/// Threshold before revealing progress UI for a user-initiated sync (⌘R, "Sync all", "Sync now").
pub const USER_SYNC_REVEAL_SECS: f64 = 2.0;

/// Consecutive network failures before an unreachable account escalates to a list banner.
pub const UNREACHABLE_BANNER_ATTEMPTS: u32 = 3;

/// Minimum elapsed seconds since first failure before an unreachable account escalates to a banner.
pub const UNREACHABLE_BANNER_SECS: i64 = 120;

/// Outbox row message shown when a send fails transiently while the Mac is online.
pub const TRANSIENT_SEND_RETRY_MSG: &str = "Couldn't reach the server, retrying";

/// Per-account transient network failure state (`Package X`).
/// Kept per-account so one unreachable server never flips the whole app offline.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnreachableInfo {
    /// Unix seconds of the first consecutive failure in this streak.
    pub since: i64,
    /// Consecutive network or timeout failures for this account.
    pub attempts: u32,
    /// Last error string from the provider.
    pub last_error: String,
    /// Server hostname shown in sidebar tooltips and banners (e.g. `imap.northwind.example`).
    pub host: String,
    /// Unix seconds when the next automatic retry is scheduled.
    pub retry_at: Option<i64>,
    /// True once the user dismissed the escalated banner (sidebar warning dot remains until sync).
    pub dismissed: bool,
}

impl UnreachableInfo {
    /// True once the account has failed at least 3 consecutive times over at least 2 minutes.
    pub fn is_escalated(&self, now: i64) -> bool {
        self.attempts >= UNREACHABLE_BANNER_ATTEMPTS && now.saturating_sub(self.since) >= UNREACHABLE_BANNER_SECS
    }

    /// True when the per-account error banner should be rendered above the list.
    pub fn should_show_banner(&self, now: i64) -> bool {
        !self.dismissed && self.is_escalated(now)
    }

    /// Short countdown phrase for tooltips and banners (e.g. `"retrying in 30 s"`).
    pub fn retry_phrase(&self, now: i64) -> String {
        match self.retry_at.map(|t| t - now) {
            Some(rem) if rem > 0 => format!("retrying in {rem} s"),
            _ => "retrying soon".into(),
        }
    }

    /// Sidebar account row tooltip (`"Can't reach imap.example.com · retrying in 30 s"`).
    pub fn tooltip(&self, now: i64) -> String {
        format!("Can't reach {} · {}", self.host, self.retry_phrase(now))
    }
}

/// Backoff schedule for transient send failures while the Mac is online (15 s, 30 s, 60 s).
pub const fn send_retry_backoff_secs(attempt: u32) -> i64 {
    match attempt {
        0 | 1 => 15,
        2 => 30,
        _ => 60,
    }
}

/// Default retry interval displayed when a sync failure is recorded without an explicit timer.
pub const fn sync_unreachable_default_retry_secs(attempt: u32) -> u64 {
    match attempt {
        0 | 1 => 15,
        2 => 30,
        3 => 60,
        4 => 120,
        _ => 300,
    }
}

/// Primary mail server hostname for an account, used in unreachable tooltips and banners.
pub fn account_server_host(account: &Account) -> String {
    match account.provider {
        ProviderKind::Imap => account.imap.as_ref().map(|im| im.imap.host.clone()).unwrap_or_else(|| "mail server".into()),
        ProviderKind::Graph => "graph.microsoft.com".into(),
        ProviderKind::Resend => "api.resend.com".into(),
        ProviderKind::Gmail => "gmail.googleapis.com".into(),
    }
}

/// Per-account authentication expiration (`states-04`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthIssue {
    pub account: AccountId,
    pub provider_name: String,
    pub email: String,
    pub provider: ProviderKind,
    pub color: u8,
    pub since: i64,
    pub detail: String,
    pub dismissed: bool,
}

/// Active re-authentication sheet for an existing account (Graph/Gmail PKCE, IMAP password, or Resend key).
#[derive(Clone, Debug)]
pub struct ReauthFlow {
    pub account: Account,
    pub secret: TextEdit,
    pub oauth_url: Option<String>,
    pub busy: bool,
    pub error: Option<String>,
    /// Calm non-error note (e.g. sign-in timeout or user cancelled in Microsoft/Google).
    pub note: Option<String>,
    /// Monotonic id of the active browser sign-in attempt (0 when idle).
    pub oauth_seq: u64,
    /// True once the loopback received a redirect and Penmail is exchanging tokens.
    pub oauth_received: bool,
    /// UI clock when the active browser sign-in attempt started.
    pub oauth_started_at: Option<f64>,
    /// UI clock when the Penmail window regained focus while waiting on the browser.
    pub oauth_focus_returned_at: Option<f64>,
    /// True once the grace period elapsed after returning to Penmail with no redirect.
    pub oauth_abandoned: bool,
    /// Whether the active OAuth reconnect attempt requests extra consent (`prompt=consent` for
    /// Google, or incremental `IMAP.AccessAsUser.All` for Microsoft instant delivery).
    pub oauth_consent: bool,
    /// Prompt shown when Google requires explicit consent ("Continue" or "Try again").
    pub oauth_consent_needed: Option<crate::state::OAuthConsentNeeded>,
    /// Copyable Entra admin-consent URL shown when Microsoft returns "Need admin approval".
    pub admin_consent_url: Option<String>,
}

impl ReauthFlow {
    pub fn is_oauth_provider(&self) -> bool {
        matches!(self.account.provider, ProviderKind::Graph | ProviderKind::Gmail)
    }

    pub fn is_active_oauth(&self, seq: u64) -> bool {
        seq != 0 && self.is_oauth_provider() && self.busy && self.oauth_seq == seq
    }

    pub fn reset_oauth_idle(&mut self) {
        self.busy = false;
        self.oauth_seq = 0;
        self.oauth_url = None;
        self.error = None;
        self.note = None;
        self.oauth_received = false;
        self.oauth_started_at = None;
        self.oauth_focus_returned_at = None;
        self.oauth_abandoned = false;
        self.oauth_consent = false;
        self.oauth_consent_needed = None;
        self.admin_consent_url = None;
    }
}

/// Active HTTP 429 rate-limit pause (`states-05` #04).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RateLimitIssue {
    pub account: AccountId,
    pub provider: String,
    pub provider_kind: ProviderKind,
    pub email: String,
    pub color: u8,
    pub host: String,
    pub retry_until: i64,
    pub total_secs: u64,
    pub queued_count: usize,
    pub detail: String,
}

/// Self-signed or rotated TLS certificate warning (`states-05` #05).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TlsIssue {
    pub account: AccountId,
    pub host: String,
    pub port: u16,
    pub presented_sha256: String,
    pub pinned_sha256: Option<String>,
    pub self_signed: bool,
    pub cert_summary: String,
    pub detail: String,
}

/// Rich send-failure card (`states-05` #01).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SendFailureCard {
    pub draft_id: Option<String>,
    pub account: AccountId,
    pub provider: ProviderKind,
    pub color: u8,
    pub email: String,
    pub server: String,
    pub recipient: String,
    pub code: String,
    pub detail: String,
    pub response: String,
    pub log_lines: Vec<String>,
    pub show_log: bool,
    pub auth_error: bool,
}

/// Parsed Mailer-Daemon bounce card shown in the reading pane (`states-05` #02).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BounceCard {
    pub message_id: MessageId,
    pub report: BounceReport,
    pub suggested: Option<String>,
    pub thread_meta: String,
    pub show_raw: bool,
}

/// Pre-send attachment size limit warning (`states-05` #03, hook for Package C).
#[derive(Clone, Debug, PartialEq)]
pub struct OversizeWarning {
    pub filename: String,
    pub size_mb: f32,
    pub limit_mb: u32,
    pub provider_name: String,
    pub provider: ProviderKind,
    pub email: String,
    pub dismissed: bool,
}

/// State of the ⌘R "Checking N accounts…" drawer (`states-06` #02).
#[derive(Clone, Debug, PartialEq)]
pub struct CheckAllState {
    pub accounts: Vec<AccountId>,
    pub completed: HashSet<AccountId>,
    pub started_at: f64,
    pub active: bool,
}

/// Spec-board display mode (headless `--scene states-05 | states-06 | compose-06`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoardView {
    Errors,
    Loading,
}

/// All Package F system state attached to [`AppState`].
#[derive(Clone, Debug)]
pub struct SystemState {
    /// Whether the Mac currently has network reachability (mail servers reachable).
    pub network_online: bool,
    /// Unix seconds when network reachability dropped.
    pub offline_since: Option<i64>,
    /// Optional fixed elapsed seconds since last sync (sample scenes).
    pub last_sync_ago_secs: Option<u64>,
    /// Drafts currently in Outbox (`queued`, `sending`, `failed`, `scheduled`).
    pub outbox: Vec<Draft>,
    /// Selected index when viewing `Folder::Outbox`.
    pub outbox_selected: Option<usize>,
    /// Floating offline queue toast message (with "View outbox" action).
    pub offline_toast: Option<String>,
    /// Accounts whose auth tokens/passwords expired or were rejected.
    pub auth_expired: Vec<AuthIssue>,
    /// Accounts explicitly paused by the user (or held on TLS mismatch).
    pub paused_accounts: HashSet<AccountId>,
    /// Active reconnect sheet for an account.
    pub reauth: Option<ReauthFlow>,
    /// Active HTTP 429 rate-limit pauses.
    pub rate_limits: Vec<RateLimitIssue>,
    /// Active TLS certificate mismatch issues.
    pub tls_issues: Vec<TlsIssue>,
    /// Certificate detail inspector sheet, when open.
    pub cert_inspect: Option<TlsIssue>,
    /// Local disk storage status (low-disk banner when `low == true`).
    pub disk: Option<DiskStatus>,
    /// User dismissed the low-disk banner for this session.
    pub disk_dismissed: bool,
    /// Structured send-failure card (composer footer / Outbox row).
    pub send_failure: Option<SendFailureCard>,
    /// Parsed bounce card for the currently selected message, if it is a DSN.
    pub bounce: Option<BounceCard>,
    /// Pre-send attachment size limit warning (hook for Package C).
    pub attachment_oversize: Option<OversizeWarning>,
    /// ⌘R check-all accounts drawer state.
    pub check_all: Option<CheckAllState>,
    /// Window clock timestamp when the current user-initiated sync began (2 s reveal threshold).
    pub sync_user_started_at: Option<f64>,
    /// True once a user-initiated sync has been running for >= 2 s (or forced in a sample scene).
    pub sync_user_visible: bool,
    /// Window clock timestamp when the selected body started cold-fetching.
    pub body_loading_since: Option<f64>,
    /// True once 180 ms have passed since `body_loading_since` without the body arriving.
    pub reader_skeleton_visible: bool,
    /// Force the reading-pane skeleton in headless scenes / tests.
    pub force_reader_skeleton: bool,
    /// Compact skeleton density flag.
    pub list_compact: bool,
    /// Per-account transient network failures while the Mac itself is online.
    pub account_unreachable: HashMap<AccountId, UnreachableInfo>,
    /// Consecutive transient send retry counts keyed by draft id (backoff: 15 s, 30 s, 60 s).
    pub send_retry_attempts: HashMap<String, u32>,
    /// Per-account warning rows for shared mailboxes (NoAccess, NotFound, Consent). Never opens
    /// the parent's reconnect sheet.
    pub shared_warnings: Vec<crate::shared::SharedWarning>,
    /// Pre-confirmation banner after `ErrorSendAsDenied` on a shared mailbox.
    pub send_denied: Option<crate::shared::SendDeniedPrompt>,
    /// Device-local push/doorbell delivery states by account (never synced to the vault).
    pub push_states: HashMap<AccountId, pm_core::PushState>,
    /// Headless spec-board view (`None` in normal app usage).
    pub board: Option<BoardView>,
}

impl Default for SystemState {
    fn default() -> Self {
        Self {
            network_online: true,
            offline_since: None,
            last_sync_ago_secs: None,
            outbox: Vec::new(),
            outbox_selected: None,
            offline_toast: None,
            auth_expired: Vec::new(),
            paused_accounts: HashSet::new(),
            reauth: None,
            rate_limits: Vec::new(),
            tls_issues: Vec::new(),
            cert_inspect: None,
            disk: None,
            disk_dismissed: false,
            send_failure: None,
            bounce: None,
            attachment_oversize: None,
            check_all: None,
            sync_user_started_at: None,
            sync_user_visible: false,
            body_loading_since: None,
            reader_skeleton_visible: false,
            force_reader_skeleton: false,
            list_compact: false,
            account_unreachable: HashMap::new(),
            send_retry_attempts: HashMap::new(),
            shared_warnings: Vec::new(),
            send_denied: None,
            push_states: HashMap::new(),
            board: None,
        }
    }
}

impl SystemState {
    /// Number of queued/sending/failed messages currently in Outbox.
    pub fn outbox_count(&self) -> usize {
        self.outbox.len()
    }

    /// Number of queued replies waiting for network reconnect.
    pub fn queued_count(&self) -> usize {
        self.outbox.iter().filter(|d| matches!(d.state, DraftState::Queued | DraftState::Sending)).count()
    }

    /// Number of accounts currently paused or needing re-authentication/TLS approval.
    pub fn paused_or_expired_count(&self) -> usize {
        let mut set: HashSet<&AccountId> = self.paused_accounts.iter().collect();
        for a in &self.auth_expired {
            set.insert(&a.account);
        }
        for t in &self.tls_issues {
            set.insert(&t.account);
        }
        set.len()
    }

    /// Whether `id` has an active auth-expired issue.
    pub fn auth_issue_for(&self, id: &AccountId) -> Option<&AuthIssue> {
        self.auth_expired.iter().find(|a| &a.account == id)
    }

    /// Whether `id` has an active TLS certificate warning.
    pub fn tls_issue_for(&self, id: &AccountId) -> Option<&TlsIssue> {
        self.tls_issues.iter().find(|t| &t.account == id)
    }

    /// First non-dismissed auth-expired banner to show at the top of the list.
    pub fn active_auth_banner(&self) -> Option<&AuthIssue> {
        self.auth_expired.iter().find(|a| !a.dismissed && !self.paused_accounts.contains(&a.account))
    }

    /// First active TLS warning banner to show at the top of the list.
    pub fn active_tls_banner(&self) -> Option<&TlsIssue> {
        self.tls_issues.iter().find(|t| !self.paused_accounts.contains(&t.account))
    }

    /// Whether `msg_id` has a queued outgoing reply waiting in Outbox.
    pub fn queued_reply_for(&self, msg_id: &MessageId) -> Option<&Draft> {
        self.outbox.iter().find(|d| matches!(d.state, DraftState::Queued | DraftState::Sending) && d.source.as_ref() == Some(msg_id))
    }

    /// Whether `id` is currently unable to reach its server while the Mac is online.
    pub fn unreachable_for(&self, id: &AccountId) -> Option<&UnreachableInfo> {
        if !self.network_online {
            return None;
        }
        self.account_unreachable.get(id)
    }

    /// True when `draft` is queued in Outbox for a transient server retry (not global offline).
    pub fn is_draft_retrying(draft: &Draft) -> bool {
        draft.state == DraftState::Queued && draft.error.as_deref().is_some_and(|e| !e.is_empty() && e != "offline")
    }

    /// Increments and returns the transient retry attempt count for `draft_id`.
    pub fn bump_send_retry(&mut self, draft_id: &str) -> u32 {
        let entry = self.send_retry_attempts.entry(draft_id.to_owned()).or_insert(0);
        *entry = entry.saturating_add(1);
        *entry
    }

    /// Clears transient send retry tracking for `draft_id`.
    pub fn clear_send_retry(&mut self, draft_id: &str) {
        self.send_retry_attempts.remove(draft_id);
    }

    /// Marks that a cold body fetch just began; the skeleton waits for 180 ms before showing.
    pub fn begin_body_load(&mut self) {
        self.body_loading_since = None;
        self.reader_skeleton_visible = false;
    }

    /// Marks that the selected body is ready; hides any loading skeleton.
    pub fn finish_body_load(&mut self) {
        self.body_loading_since = None;
        self.reader_skeleton_visible = false;
    }
}

/// Short elapsed label (`just now`, `14m ago`, `2h ago`, `3d ago`).
pub fn ago_short(secs: i64) -> String {
    let s = secs.max(0);
    if s < 60 {
        "just now".into()
    } else if s < 3600 {
        format!("{}m ago", s / 60)
    } else if s < 86_400 {
        format!("{}h ago", s / 3600)
    } else {
        format!("{}d ago", s / 86_400)
    }
}

/// Human-friendly provider short name for banners and error cards.
pub fn provider_short_name(account: &Account) -> String {
    let name = crate::provider::product_name(account, None);
    if name != "IMAP" {
        return name.to_owned();
    }
    let host = account.imap.as_ref().map(|im| im.imap.host.to_ascii_lowercase()).unwrap_or_default();
    if host.contains("yahoo") {
        "Yahoo".into()
    } else if host.contains("zoho") {
        "Zoho".into()
    } else {
        "IMAP".into()
    }
}

/// Plain-language mapping of a provider/transport error with whether a `Reconnect` action applies.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FriendlyError {
    pub summary: String,
    pub reconnect: bool,
    pub code: Option<String>,
}

fn extract_error_code(lc: &str) -> Option<String> {
    for code in ["535", "530", "550", "552", "554", "421", "450", "451", "452", "401", "403", "429", "500", "502", "503", "504"] {
        if lc.contains(code) {
            return Some(code.to_owned());
        }
    }
    None
}

/// Maps raw SMTP, IMAP, HTTP, TLS, or network provider errors into calm plain English and flags
/// whether the user should be offered a `Reconnect` action.
pub fn friendly_provider_error(provider: Option<&str>, raw: &str) -> FriendlyError {
    let who = provider.map(str::trim).filter(|p| !p.is_empty()).unwrap_or("Your mail provider");
    let lc = raw.to_ascii_lowercase();
    let code = extract_error_code(&lc);
    let is_resend = who.eq_ignore_ascii_case("Resend") || lc.contains("api key");

    if lc.contains("535")
        || lc.contains("5.7.8")
        || lc.contains("5.7.3")
        || lc.contains("authentication failed")
        || lc.contains("authenticationfailed")
        || lc.contains("invalid credentials")
        || lc.contains("wrong password")
        || lc.contains("bad username")
        || lc.contains("app password")
        || lc.contains("app-specific password")
    {
        let summary = if is_resend {
            format!("{who} rejected your API key. Reconnect to keep syncing and sending.")
        } else {
            format!("{who} rejected your sign-in. Reconnect to keep syncing and sending.")
        };
        return FriendlyError { summary, reconnect: true, code };
    }

    if lc.contains("401")
        || lc.contains("403")
        || lc.contains("invalid_grant")
        || lc.contains("unauthorized")
        || lc.contains("token expired")
        || lc.contains("token revoked")
        || lc.contains("session expired")
        || lc.contains("no credentials")
        || lc.contains("access denied")
        || lc.contains("re-auth")
        || lc.contains("reauth")
        || lc.contains("sign in required")
        || lc.contains("sign-in required")
        || (lc.contains("expired") && (lc.contains("auth") || lc.contains("token") || lc.contains("session")))
    {
        let summary = if is_resend {
            format!("{who} rejected your API key. Reconnect to resume.")
        } else {
            format!("{who} session expired. Reconnect to resume.")
        };
        return FriendlyError { summary, reconnect: true, code };
    }

    if lc.contains("530") || lc.contains("authentication required") || lc.contains("must issue a starttls") {
        return FriendlyError { summary: format!("{who} requires sign-in. Reconnect to continue."), reconnect: true, code };
    }

    if lc.contains("429")
        || lc.contains("rate limit")
        || lc.contains("rate-limit")
        || lc.contains("too many requests")
        || lc.contains("throttl")
    {
        return FriendlyError {
            summary: format!("{who} paused requests for a moment. We'll retry automatically."),
            reconnect: false,
            code,
        };
    }

    if lc.contains("550")
        || lc.contains("5.1.1")
        || lc.contains("user unknown")
        || lc.contains("no such user")
        || lc.contains("mailbox unavailable")
        || lc.contains("recipient rejected")
        || lc.contains("does not exist")
        || lc.contains("invalid recipient")
    {
        return FriendlyError {
            summary: "The recipient address wasn't found. Check the address and try again.".into(),
            reconnect: false,
            code,
        };
    }

    if lc.contains("552")
        || lc.contains("5.2.2")
        || lc.contains("5.3.4")
        || lc.contains("too large")
        || lc.contains("message size")
        || lc.contains("exceeds maximum")
        || lc.contains("mailbox full")
        || lc.contains("over quota")
    {
        return FriendlyError { summary: "This message is too large or the recipient's mailbox is full.".into(), reconnect: false, code };
    }

    if lc.contains("554")
        || lc.contains("5.7.1")
        || lc.contains("relay")
        || lc.contains("rejected")
        || lc.contains("spam")
        || lc.contains("policy")
    {
        return FriendlyError {
            summary: format!("{who} refused to deliver this message. Check the recipients and try again."),
            reconnect: false,
            code,
        };
    }

    if lc.contains("421")
        || lc.contains("450")
        || lc.contains("451")
        || lc.contains("452")
        || lc.contains("temporarily")
        || lc.contains("try again later")
    {
        return FriendlyError { summary: format!("{who} is temporarily busy. Try again in a moment."), reconnect: false, code };
    }

    if lc.contains("certificate") || lc.contains("tls") || lc.contains("ssl") || lc.contains("x509") || lc.contains("self-signed") {
        return FriendlyError {
            summary: format!("{who} presented an untrusted security certificate. Reconnect to review."),
            reconnect: true,
            code,
        };
    }

    if lc.contains("timed out") || lc.contains("timeout") {
        return FriendlyError {
            summary: format!("{who} took too long to respond. Check your connection and try again."),
            reconnect: false,
            code,
        };
    }

    if lc.contains("connection refused")
        || lc.contains("connection reset")
        || lc.contains("broken pipe")
        || lc.contains("dns")
        || lc.contains("unreachable")
        || lc.contains("network")
        || lc.contains("offline")
        || lc.contains("unexpected eof")
    {
        return FriendlyError { summary: format!("Couldn't reach {who}. Check your connection and try again."), reconnect: false, code };
    }

    if lc.contains("500")
        || lc.contains("502")
        || lc.contains("503")
        || lc.contains("504")
        || lc.contains("internal server error")
        || lc.contains("bad gateway")
        || lc.contains("service unavailable")
        || lc.contains("gateway timeout")
    {
        return FriendlyError { summary: format!("{who} is having a temporary outage. Try again in a moment."), reconnect: false, code };
    }

    let mut cleaned = raw.trim();
    for prefix in
        ["SMTP:", "smtp:", "IMAP:", "imap:", "JMAP:", "jmap:", "HTTP:", "http:", "Graph:", "Resend:", "network:", "Error:", "error:"]
    {
        if let Some(rest) = cleaned.strip_prefix(prefix) {
            cleaned = rest.trim();
        }
    }
    if cleaned.is_empty() {
        FriendlyError { summary: format!("{who} returned an unexpected error. Try again in a moment."), reconnect: false, code }
    } else {
        let mut chars = cleaned.chars();
        let summary = match chars.next() {
            Some(c) => format!("{}{}", c.to_uppercase(), chars.as_str()),
            None => format!("{who} returned an unexpected error."),
        };
        FriendlyError { summary, reconnect: false, code }
    }
}

/// Per-identity attachment size limit in MB (`states-05` #03, hook for Package C).
#[allow(dead_code)]
pub fn attachment_limit_mb(provider: ProviderKind, host_or_email: &str) -> u32 {
    let lc = host_or_email.to_ascii_lowercase();
    match provider {
        ProviderKind::Gmail => 25,
        ProviderKind::Resend => 40,
        ProviderKind::Graph => 35,
        ProviderKind::Imap => {
            if lc.contains("fastmail") {
                50
            } else if lc.contains("icloud") || lc.contains("me.com") {
                20
            } else {
                25
            }
        }
    }
}

impl AppState {
    /// Reconciles global network reachability from the OS path monitor (`NWPathMonitor`) or a
    /// self-healing successful sync. Returns `true` iff reachability transitioned `false -> true`.
    pub fn apply_reachability(&mut self, online: bool) -> bool {
        if self.sys.network_online == online {
            return false;
        }
        self.sys.network_online = online;
        if online {
            self.sys.offline_since = None;
            self.sys.offline_toast = None;
            if let Some(c) = self.compose.as_mut()
                && c.send_state == SendState::OfflineQueued
            {
                c.send_state = SendState::Idle;
            }
            if !self.sample {
                self.notice = Some(("Back online · syncing queued changes".into(), false));
            }
            true
        } else {
            self.sys.offline_since = Some(self.now_secs());
            if let Some(c) = self.compose.as_mut()
                && c.send_state == SendState::Idle
            {
                c.send_state = SendState::OfflineQueued;
            }
            false
        }
    }

    /// Records a successful network sync or send for `id`: updates `last_sync`, clears per-account
    /// errors (including any unreachable streak), and self-heals a stale global offline state.
    /// Returns `true` if global reachability healed from offline to online.
    ///
    /// Callers ending a specific sync pass should also call `finish_sync(id, reason)` (and
    /// `finish_check_all_account(id)` for `SyncReason::User`) so overlapping sync reasons stay
    /// accurate.
    pub fn record_sync_success(&mut self, id: &AccountId) -> bool {
        self.record_sync_success_at(id, std::time::SystemTime::now())
    }

    /// Records a successful network sync or send for `id` at `at`: updates `last_sync`, clears
    /// per-account errors, and self-heals a stale global offline state.
    pub fn record_sync_success_at(&mut self, id: &AccountId, at: std::time::SystemTime) -> bool {
        self.last_sync = Some(at);
        self.sys.last_sync_ago_secs = None;
        self.clear_account_errors(id);
        if !self.sys.network_online { self.apply_reachability(true) } else { false }
    }

    /// Quietly records an unchanged background sync pass for `id` at `now` only when something
    /// visible changes: the label's minute bucket, an error on `id` being cleared, or stale
    /// offline state healing to online.
    ///
    /// Never starts or finishes sync indicators and never bumps `list_version`.
    /// Returns `(updated, healed_offline)`.
    #[cfg(test)]
    pub fn record_quiet_sync_success(&mut self, id: &AccountId, now: std::time::SystemTime) -> (bool, bool) {
        let bucket_changed = self.last_sync_bucket_at(now) != crate::state::SyncLabelBucket::JustNow;
        let had_error = self.has_account_errors(id);
        let offline = !self.sys.network_online;
        if !bucket_changed && !had_error && !offline {
            return (false, false);
        }
        let healed = self.record_sync_success_at(id, now);
        (true, healed)
    }

    /// Classifies and records a sync error for `account`.
    pub fn record_sync_error(&mut self, account: &Account, err: &pm_sync::Error) {
        self.record_sync_error_with_retry(account, err, None);
    }

    /// Classifies and records a sync error for `account`, optionally supplying the next retry delay
    /// in seconds for per-account unreachable tooltips.
    pub fn record_sync_error_with_retry(&mut self, account: &Account, err: &pm_sync::Error, retry_in_secs: Option<u64>) {
        use pm_sync::ErrorKind;
        let now = self.now_secs();
        self.clear_sync(&account.id);
        self.finish_check_all_account_outcome(&account.id, false);
        match err.classify() {
            ErrorKind::Network | ErrorKind::Timeout(_) => {
                // Per-account failure never flips global `network_online` offline.
                if self.sys.network_online {
                    let host = account_server_host(account);
                    let entry = self.sys.account_unreachable.entry(account.id.clone()).or_insert_with(|| UnreachableInfo {
                        since: now,
                        attempts: 0,
                        last_error: String::new(),
                        host: host.clone(),
                        retry_at: None,
                        dismissed: false,
                    });
                    entry.attempts = entry.attempts.saturating_add(1);
                    entry.last_error = err.to_string();
                    entry.host = host;
                    let wait = retry_in_secs.unwrap_or_else(|| sync_unreachable_default_retry_secs(entry.attempts));
                    entry.retry_at = Some(now + wait as i64);
                }
            }
            ErrorKind::Auth { .. } => {
                // Auth errors always belong to the signing-in account (never a shared child alone).
                // If a child hit 401/invalid_grant, surface the reconnect banner on its parent and
                // pause both the parent and its children.
                let target = account.auth_account(&self.accounts).cloned().unwrap_or_else(|| account.clone());
                self.sys.account_unreachable.remove(&target.id);
                let provider_name = provider_short_name(&target);
                let friendly = match target.provider {
                    ProviderKind::Graph => "Microsoft needs you to sign in again.".into(),
                    ProviderKind::Resend => "Resend rejected your API key. Enter a new key to resume syncing.".into(),
                    ProviderKind::Imap => format!("{provider_name} rejected your app password. Update it to resume syncing."),
                    ProviderKind::Gmail => "Google needs you to sign in again.".into(),
                };
                self.sys.auth_expired.retain(|a| a.account != target.id);
                self.sys.auth_expired.push(AuthIssue {
                    account: target.id.clone(),
                    provider_name,
                    email: target.email.clone(),
                    provider: target.provider,
                    color: target.color,
                    since: now,
                    detail: friendly,
                    dismissed: false,
                });
                let child_ids: Vec<AccountId> =
                    self.accounts.iter().filter(|a| a.parent.as_ref() == Some(&target.id)).map(|a| a.id.clone()).collect();
                for cid in child_ids {
                    self.sys.paused_accounts.insert(cid);
                }
                self.fx.haptics.push(crate::motion::haptic::ERROR);
                self.fx.knock = true;
                self.sync_error(&target.id, "sign in required".into());
            }
            ErrorKind::NoAccess { .. } => {
                // Shared mailbox access error: never pause the parent or open the reconnect sheet.
                self.sys.account_unreachable.remove(&account.id);
                if let Some(pid) = account.parent.clone() {
                    let parent_email = self.account(&pid).map(|p| p.email.clone()).unwrap_or_default();
                    self.sys.shared_warnings.retain(|w| w.account != account.id);
                    self.sys.shared_warnings.push(crate::shared::SharedWarning {
                        account: account.id.clone(),
                        parent: pid,
                        email: account.email.clone(),
                        parent_email,
                        color: account.color,
                        kind: crate::shared::SharedWarningKind::NoAccess,
                        dismissed: false,
                    });
                }
                self.sync_error(&account.id, "no access".into());
            }
            ErrorKind::NotFound { .. } => {
                self.sys.account_unreachable.remove(&account.id);
                if let Some(pid) = account.parent.clone() {
                    let parent_email = self.account(&pid).map(|p| p.email.clone()).unwrap_or_default();
                    self.sys.shared_warnings.retain(|w| w.account != account.id);
                    self.sys.shared_warnings.push(crate::shared::SharedWarning {
                        account: account.id.clone(),
                        parent: pid,
                        email: account.email.clone(),
                        parent_email,
                        color: account.color,
                        kind: crate::shared::SharedWarningKind::NotFound,
                        dismissed: false,
                    });
                }
                self.sync_error(&account.id, "mailbox not found".into());
            }
            ErrorKind::Consent { admin } => {
                self.sys.account_unreachable.remove(&account.id);
                if let Some(pid) = account.parent.clone() {
                    let parent_email = self.account(&pid).map(|p| p.email.clone()).unwrap_or_default();
                    self.sys.shared_warnings.retain(|w| w.account != account.id);
                    self.sys.shared_warnings.push(crate::shared::SharedWarning {
                        account: account.id.clone(),
                        parent: pid.clone(),
                        email: account.email.clone(),
                        parent_email,
                        color: account.color,
                        kind: crate::shared::SharedWarningKind::Consent { admin },
                        dismissed: false,
                    });
                    if let Some(meta) = self.shared.parents.get_mut(&pid) {
                        meta.has_shared_scopes = false;
                        meta.consent = if admin {
                            crate::shared::SharedConsentState::NeedsAdmin { tenant: meta.tenant.clone() }
                        } else {
                            crate::shared::SharedConsentState::NotConsented
                        };
                    }
                }
                self.sync_error(&account.id, "allow shared access".into());
            }
            ErrorKind::SendDenied { .. } => {
                self.sync_error(&account.id, "read only".into());
            }
            ErrorKind::RateLimited { provider, host, retry_after_secs, detail } => {
                self.sys.account_unreachable.remove(&account.id);
                let queued_count = self.sys.outbox.iter().filter(|d| d.account == account.id).count().max(1);
                self.sys.rate_limits.retain(|r| r.account != account.id);
                self.sys.rate_limits.push(RateLimitIssue {
                    account: account.id.clone(),
                    provider,
                    provider_kind: account.provider,
                    email: account.email.clone(),
                    color: account.color,
                    host,
                    retry_until: now + retry_after_secs as i64,
                    total_secs: retry_after_secs.max(1),
                    queued_count,
                    detail,
                });
                self.sync_error(&account.id, format!("rate limited ({retry_after_secs}s)"));
            }
            ErrorKind::TlsCertChanged { host, port, presented_sha256, pinned_sha256, self_signed, detail } => {
                self.sys.account_unreachable.remove(&account.id);
                self.sys.tls_issues.retain(|t| t.account != account.id);
                let cert_summary = if self_signed { "self-signed certificate".into() } else { "certificate changed".into() };
                self.sys.tls_issues.push(TlsIssue {
                    account: account.id.clone(),
                    host,
                    port,
                    presented_sha256,
                    pinned_sha256,
                    self_signed,
                    cert_summary,
                    detail,
                });
                self.fx.haptics.push(crate::motion::haptic::ERROR);
                self.fx.knock = true;
                self.sync_error(&account.id, "certificate changed".into());
            }
            ErrorKind::DiskSpace { available_bytes, total_bytes, percent_used } => {
                let cache = self.sys.disk.as_ref().map(|d| d.cache_bytes).unwrap_or(0);
                self.sys.disk = Some(DiskStatus::from_usage("Macintosh HD".into(), total_bytes, available_bytes, percent_used, cache));
                self.sys.disk_dismissed = false;
            }
            ErrorKind::SendFailed { response, .. } | ErrorKind::Other(response) => {
                let prov = provider_short_name(account);
                let friendly = friendly_provider_error(Some(&prov), &response);
                self.sync_error(&account.id, friendly.summary);
            }
        }
    }

    /// Clears active sending indicators when a draft is deferred for offline or transient retry.
    pub fn clear_sending_progress(&mut self, draft_id: &str) {
        if self.pending.as_ref().is_some_and(|p| p.draft == draft_id) {
            self.pending = None;
        }
        self.sending_inline = None;
    }

    /// Records a transient send retry while the Mac is online (never flips the app offline).
    pub fn record_transient_send_retry(&mut self, draft_id: &str, retry_at: i64) {
        self.clear_sending_progress(draft_id);
        if let Some(d) = self.sys.outbox.iter_mut().find(|d| d.id == draft_id) {
            d.state = DraftState::Queued;
            d.send_at = Some(retry_at);
            d.error = Some(TRANSIENT_SEND_RETRY_MSG.into());
        }
    }

    /// Classifies and records a failed send (SMTP 535, HTTP 429, transient retry, or general error).
    pub fn record_send_failure(&mut self, draft_id: &str, account: &Account, recipient: &str, err: &pm_sync::Error) {
        use pm_sync::ErrorKind;
        let kind = err.classify();
        let (code, response, auth_error) = match &kind {
            ErrorKind::Auth { code, detail } => (code.clone().unwrap_or_else(|| "SMTP 535".into()), detail.clone(), true),
            ErrorKind::SendFailed { code, response } => (code.clone().unwrap_or_else(|| "SEND FAILED".into()), response.clone(), false),
            ErrorKind::RateLimited { .. } => {
                self.record_sync_error(account, err);
                return;
            }
            ErrorKind::Network | ErrorKind::Timeout(_) => {
                if !self.sys.network_online {
                    self.clear_sending_progress(draft_id);
                    self.sys.offline_toast = Some("Reply queued · sends when you reconnect".into());
                    if let Some(d) = self.sys.outbox.iter_mut().find(|d| d.id == draft_id) {
                        d.state = DraftState::Queued;
                        d.error = Some("offline".into());
                    }
                } else {
                    let attempt = self.sys.bump_send_retry(draft_id);
                    let retry_at = self.now_secs() + send_retry_backoff_secs(attempt);
                    self.record_transient_send_retry(draft_id, retry_at);
                }
                return;
            }
            other => ("SEND FAILED".into(), format!("{other:?}"), false),
        };
        let server = match account.provider {
            ProviderKind::Imap => {
                account.imap.as_ref().map(|im| format!("{}:{}", im.smtp.host, im.smtp.port)).unwrap_or_else(|| "smtp".into())
            }
            ProviderKind::Graph => "graph.microsoft.com".into(),
            ProviderKind::Resend => "api.resend.com".into(),
            ProviderKind::Gmail => "gmail.googleapis.com".into(),
        };
        let prov = provider_short_name(account);
        let detail = if auth_error {
            format!("{prov} rejected your credentials for {}. Your message to {recipient} is safely saved in Outbox.", account.email)
        } else {
            format!("{prov} couldn't deliver your message to {recipient}. It is safely saved in Outbox.")
        };
        self.sys.send_failure = Some(SendFailureCard {
            draft_id: Some(draft_id.to_owned()),
            account: account.id.clone(),
            provider: account.provider,
            color: account.color,
            email: account.email.clone(),
            server: server.clone(),
            recipient: recipient.to_owned(),
            code: code.clone(),
            detail,
            response: response.clone(),
            log_lines: vec![format!("C: CONNECT {server}"), format!("C: AUTH LOGIN {}", account.email), format!("S: {response}")],
            show_log: false,
            auth_error,
        });
        if auth_error {
            self.record_sync_error(account, err);
        }
        let friendly = friendly_provider_error(Some(&prov), &response);
        if let Some(c) = self.compose.as_mut()
            && c.id == draft_id
        {
            c.send_state = SendState::Failed { message: friendly.summary, code: Some(code), is_auth: auth_error || friendly.reconnect };
        }
        self.send_finished(draft_id, Outcome::Failed { from: account.email.clone(), error: response });
    }

    /// Whether `id` currently has any visible per-account error or paused state.
    #[cfg(test)]
    pub fn has_account_errors(&self, id: &AccountId) -> bool {
        self.sync_errors.iter().any(|(a, _)| a == id)
            || self.sys.account_unreachable.contains_key(id)
            || self.sys.auth_expired.iter().any(|a| &a.account == id)
            || self.sys.tls_issues.iter().any(|t| &t.account == id)
            || self.sys.rate_limits.iter().any(|r| &r.account == id)
            || self.sys.shared_warnings.iter().any(|w| &w.account == id)
            || self.sys.paused_accounts.contains(id)
            || self.sys.send_failure.as_ref().is_some_and(|f| &f.account == id)
    }

    /// Clears sync/auth/TLS/rate-limit/unreachable/shared-warning errors for `id` after a successful sync or reconnect.
    pub fn clear_account_errors(&mut self, id: &AccountId) {
        self.sync_errors.retain(|(a, _)| a != id);
        self.sys.account_unreachable.remove(id);
        self.sys.auth_expired.retain(|a| &a.account != id);
        self.sys.tls_issues.retain(|t| &t.account != id);
        self.sys.rate_limits.retain(|r| &r.account != id);
        self.sys.shared_warnings.retain(|w| &w.account != id);
        self.sys.paused_accounts.remove(id);
        if self.sys.send_failure.as_ref().is_some_and(|f| &f.account == id) {
            self.sys.send_failure = None;
        }
    }

    /// First non-dismissed unreachable account that crossed the escalation threshold
    /// (3 consecutive failures over 2 minutes) while the Mac is online.
    pub fn active_unreachable_banner(&self) -> Option<(&Account, &UnreachableInfo)> {
        if !self.sys.network_online {
            return None;
        }
        let now = self.now_secs();
        self.accounts.iter().find_map(|a| {
            if self.sys.paused_accounts.contains(&a.id)
                || self.sys.auth_issue_for(&a.id).is_some()
                || self.sys.tls_issue_for(&a.id).is_some()
            {
                return None;
            }
            let info = self.sys.account_unreachable.get(&a.id)?;
            info.should_show_banner(now).then_some((a, info))
        })
    }

    /// First escalated unreachable account (including dismissed banners) for the status bar.
    pub fn first_escalated_unreachable(&self) -> Option<(&Account, &UnreachableInfo)> {
        if !self.sys.network_online {
            return None;
        }
        let now = self.now_secs();
        self.accounts.iter().find_map(|a| {
            let info = self.sys.account_unreachable.get(&a.id)?;
            info.is_escalated(now).then_some((a, info))
        })
    }

    /// Retries syncing an unreachable account immediately from its per-account banner.
    pub fn retry_unreachable_account(&mut self, id: &AccountId) {
        let email = self.account(id).map(|a| a.email.clone()).unwrap_or_else(|| "Account".into());
        if self.sample {
            self.record_sync_success(id);
            self.notice = Some((format!("Reconnected {email}"), false));
            return;
        }
        self.start_sync(id, crate::state::SyncReason::User);
        crate::worker::sync_account_id(id.clone());
    }

    /// Dismisses the escalated unreachable banner while keeping the sidebar warning dot visible.
    pub fn dismiss_unreachable_banner(&mut self, id: &AccountId) {
        if let Some(info) = self.sys.account_unreachable.get_mut(id) {
            info.dismissed = true;
        }
    }

    /// Returns the device-local push/doorbell delivery state for `id`, if known.
    pub fn push_state_for(&self, id: &AccountId) -> Option<&pm_core::PushState> {
        self.sys.push_states.get(id)
    }

    /// Updates the cached UI push/doorbell delivery state for `id`.
    pub fn set_push_state(&mut self, id: &AccountId, state: Option<pm_core::PushState>) {
        match state {
            Some(st) => {
                self.sys.push_states.insert(id.clone(), st);
            }
            None => {
                self.sys.push_states.remove(id);
            }
        }
    }

    /// Opens the provider-specific reconnect sheet for `id`.
    pub fn open_reauth(&mut self, id: &AccountId) {
        let Some(account) = self.account(id).cloned() else { return };
        crate::worker::cancel_reauth_oauth();
        self.sys.reauth = Some(ReauthFlow {
            account,
            secret: TextEdit::new(""),
            oauth_url: None,
            busy: false,
            error: None,
            note: None,
            oauth_seq: 0,
            oauth_received: false,
            oauth_started_at: None,
            oauth_focus_returned_at: None,
            oauth_abandoned: false,
            oauth_consent: false,
            oauth_consent_needed: None,
            admin_consent_url: None,
        });
    }

    /// Opens the Microsoft reconnect sheet for `id` and starts incremental OAuth consent for
    /// `IMAP.AccessAsUser.All` (used by Settings -> Account detail -> "Turn on instant delivery").
    pub fn open_reauth_microsoft_instant_delivery(&mut self, id: &AccountId, clock: Option<f64>) {
        self.open_reauth(id);
        if self.sys.reauth.as_ref().is_some_and(|r| r.account.provider == ProviderKind::Graph) {
            self.start_reauth_oauth(clock, true);
        }
    }

    /// Opens the Gmail reconnect sheet for `id` and immediately starts Google OAuth with
    /// `prompt=consent` (used by Settings -> Rules to grant `gmail.settings.basic`).
    pub fn open_reauth_google_consent(&mut self, id: &AccountId, clock: Option<f64>) {
        self.open_reauth(id);
        if self.sys.reauth.as_ref().is_some_and(|r| r.account.provider == ProviderKind::Gmail) {
            self.start_reauth_oauth(clock, true);
        }
    }

    pub fn close_reauth(&mut self) {
        if let Some(r) = &self.sys.reauth {
            if r.busy && !r.is_oauth_provider() {
                return;
            }
            if r.is_oauth_provider() {
                crate::worker::cancel_reauth_oauth();
            }
        }
        self.copied = false;
        self.sys.reauth = None;
    }

    /// Escape on the reauth sheet: cancels a waiting browser OAuth attempt back to idle;
    /// when idle, closes the sheet.
    pub fn reauth_escape(&mut self) {
        if self.sys.reauth.as_ref().is_some_and(|r| r.busy && r.is_oauth_provider()) {
            self.cancel_reauth_oauth();
        } else {
            self.close_reauth();
        }
    }

    /// Cancels an active Microsoft or Google re-authentication attempt and returns the sheet to idle.
    pub fn cancel_reauth_oauth(&mut self) {
        crate::worker::cancel_reauth_oauth();
        self.copied = false;
        if let Some(r) = self.sys.reauth.as_mut() {
            r.reset_oauth_idle();
        }
    }

    /// Starts or restarts a Microsoft Graph or Google Gmail PKCE re-authentication attempt.
    pub fn start_reauth_oauth(&mut self, clock: Option<f64>, consent: bool) {
        let Some(flow) = self.sys.reauth.as_mut() else { return };
        if !flow.is_oauth_provider() {
            return;
        }
        crate::worker::cancel_reauth_oauth();
        let account = flow.account.clone();
        let seq = crate::state::next_oauth_seq();
        flow.busy = true;
        flow.oauth_seq = seq;
        flow.oauth_url = None;
        flow.error = None;
        flow.note = None;
        flow.oauth_received = false;
        flow.oauth_started_at = clock;
        flow.oauth_focus_returned_at = None;
        flow.oauth_abandoned = false;
        flow.oauth_consent = consent;
        flow.oauth_consent_needed = None;
        flow.admin_consent_url = None;
        self.copied = false;
        match account.provider {
            ProviderKind::Graph => {
                if crate::worker::ctx().is_some() {
                    crate::worker::reauth_microsoft(seq, account, consent);
                } else if let Ok(attempt) =
                    pm_sync::graph::oauth::Attempt::new_with_consent("http://localhost:53682", Some(&account.email), consent)
                    && let Some(r) = self.sys.reauth.as_mut()
                {
                    r.oauth_url = Some(attempt.url);
                }
            }
            ProviderKind::Gmail => {
                if crate::worker::ctx().is_some() {
                    crate::worker::reauth_google(seq, account, consent);
                } else {
                    let client = pm_sync::gmail::oauth::GoogleClient::built_in()
                        .unwrap_or_else(|| pm_sync::gmail::oauth::GoogleClient::new("test-google-client", "test-google-secret"));
                    if let Ok(attempt) =
                        pm_sync::gmail::oauth::Attempt::new(&client, "http://127.0.0.1:53682", Some(&account.email), consent)
                        && let Some(r) = self.sys.reauth.as_mut()
                    {
                        r.oauth_url = Some(attempt.url);
                    }
                }
            }
            _ => {}
        }
    }

    /// Restarts the active browser OAuth re-authentication attempt from UI, preserving `consent`.
    pub fn restart_reauth_oauth(&mut self, tx: &mut Tx) {
        let consent = self.sys.reauth.as_ref().is_some_and(|r| r.oauth_consent || r.oauth_consent_needed.is_some());
        self.start_reauth_oauth(Some(tx.clock()), consent);
    }

    /// Continues a Google reconnect with explicit `prompt=consent` after missing refresh token or scope.
    pub fn continue_reauth_consent(&mut self, tx: &mut Tx) {
        self.start_reauth_oauth(Some(tx.clock()), true);
    }

    /// Submits the active reconnect flow from a UI press with access to the UI clock.
    pub fn submit_reauth_tx(&mut self, tx: &mut Tx) {
        let is_oauth = self.sys.reauth.as_ref().is_some_and(|r| !r.busy && r.is_oauth_provider());
        if is_oauth && !self.sample {
            let consent = self.sys.reauth.as_ref().is_some_and(|r| r.oauth_consent_needed.is_some());
            self.start_reauth_oauth(Some(tx.clock()), consent);
        } else {
            self.submit_reauth();
        }
    }

    /// Submits the active reconnect flow (Graph/Gmail PKCE, IMAP password, or Resend API key).
    pub fn submit_reauth(&mut self) {
        let Some(flow) = self.sys.reauth.as_mut() else { return };
        if flow.busy {
            return;
        }
        let account = flow.account.clone();
        let consent = flow.oauth_consent_needed.is_some();
        let secret = flow.secret.text.trim().to_owned();
        match account.provider {
            ProviderKind::Imap if secret.is_empty() => {
                flow.error = Some("Enter an app password.".into());
                return;
            }
            ProviderKind::Resend if !secret.starts_with("re_") => {
                flow.error = Some("Resend API keys start with re_.".into());
                return;
            }
            _ => {}
        }
        flow.error = None;
        flow.note = None;
        if self.sample {
            let id = account.id.clone();
            self.reauth_succeeded(&id);
            return;
        }
        if matches!(account.provider, ProviderKind::Graph | ProviderKind::Gmail) {
            self.start_reauth_oauth(None, consent);
            return;
        }
        flow.busy = true;
        match account.provider {
            ProviderKind::Imap => crate::worker::reauth_imap(account, secret),
            ProviderKind::Resend => crate::worker::reauth_resend(account, secret),
            ProviderKind::Graph | ProviderKind::Gmail => {}
        }
    }

    pub fn apply_reauth_oauth_url(&mut self, seq: u64, url: String) -> bool {
        let Some(r) = self.sys.reauth.as_mut() else { return false };
        if !r.is_active_oauth(seq) {
            return false;
        }
        r.oauth_url = Some(url);
        true
    }

    pub fn mark_reauth_oauth_received(&mut self, seq: u64) -> bool {
        let Some(r) = self.sys.reauth.as_mut() else { return false };
        if !r.is_active_oauth(seq) {
            return false;
        }
        r.oauth_received = true;
        r.oauth_abandoned = false;
        r.oauth_focus_returned_at = None;
        true
    }

    pub fn finish_reauth_timeout(&mut self, seq: u64) -> bool {
        let Some(r) = self.sys.reauth.as_mut() else { return false };
        if !r.is_active_oauth(seq) {
            return false;
        }
        r.reset_oauth_idle();
        r.note = Some(crate::state::OAUTH_TIMED_OUT_NOTE.into());
        true
    }

    pub fn finish_reauth_browser_cancelled(&mut self, seq: u64) -> bool {
        let Some(r) = self.sys.reauth.as_mut() else { return false };
        if !r.is_active_oauth(seq) {
            return false;
        }
        let note = if r.account.provider == ProviderKind::Gmail {
            crate::state::GOOGLE_OAUTH_CANCELLED_NOTE
        } else {
            crate::state::OAUTH_CANCELLED_NOTE
        };
        r.reset_oauth_idle();
        r.note = Some(note.into());
        true
    }

    pub fn reauth_consent_needed_for_seq(&mut self, seq: u64, msg: String, action_label: &'static str, is_error: bool) -> bool {
        let Some(r) = self.sys.reauth.as_mut() else { return false };
        if !r.is_active_oauth(seq) {
            return false;
        }
        r.reset_oauth_idle();
        r.oauth_consent_needed = Some(crate::state::OAuthConsentNeeded { message: msg, action_label, is_error });
        true
    }

    /// Handles Microsoft's "Need admin approval" response during instant-delivery consent:
    /// records `PushState::AdminApproval`, surfaces the copyable admin-consent URL calmly, and
    /// keeps polling without any nag banner.
    pub fn reauth_admin_approval_for_seq(&mut self, seq: u64, id: &AccountId, admin_url: String) -> bool {
        let Some(r) = self.sys.reauth.as_mut() else { return false };
        if !r.is_active_oauth(seq) {
            return false;
        }
        r.reset_oauth_idle();
        r.admin_consent_url = Some(admin_url);
        r.note = Some(
            "Your organisation requires an admin to approve IMAP access. Share the link below with your admin; Penmail will keep checking every 10 s while in front."
                .into(),
        );
        self.set_push_state(id, Some(pm_core::PushState::AdminApproval));
        true
    }

    pub fn reauth_succeeded_for_seq(&mut self, seq: u64, id: &AccountId) -> bool {
        if !self.sys.reauth.as_ref().is_some_and(|r| r.is_active_oauth(seq)) {
            return false;
        }
        self.reauth_succeeded(id);
        true
    }

    pub fn reauth_failed_for_seq(&mut self, seq: u64, msg: String) -> bool {
        let Some(r) = self.sys.reauth.as_mut() else { return false };
        if !r.is_active_oauth(seq) {
            return false;
        }
        r.reset_oauth_idle();
        r.error = Some(msg);
        true
    }

    pub fn reauth_succeeded(&mut self, id: &AccountId) {
        crate::worker::cancel_reauth_oauth();
        let label = self.account(id).map(|a| a.label().to_owned()).unwrap_or_else(|| "Account".into());
        self.sys.reauth = None;
        self.clear_account_errors(id);
        // Reconnecting a parent resumes its shared children too.
        let child_ids: Vec<AccountId> = self.accounts.iter().filter(|a| a.parent.as_ref() == Some(id)).map(|a| a.id.clone()).collect();
        for cid in child_ids {
            self.sys.paused_accounts.remove(&cid);
            self.sys.shared_warnings.retain(|w| w.account != cid || !matches!(w.kind, crate::shared::SharedWarningKind::Consent { .. }));
        }
        if let Some(c) = self.compose.as_mut()
            && matches!(c.send_state, SendState::Failed { .. })
            && c.choice().is_some_and(|ch| &ch.account == id)
        {
            c.send_state = SendState::Idle;
        }
        let n = self.fx.next();
        self.fx.connected = Some((id.clone(), n));
        self.notice = Some((format!("{label} reconnected · resuming sync"), false));
        self.request_snapshot(crate::store_service::Scope::ALL);
    }

    pub fn reauth_failed(&mut self, msg: String) {
        if let Some(r) = self.sys.reauth.as_mut() {
            r.busy = false;
            r.error = Some(msg);
            r.note = None;
        }
    }

    /// Pauses syncing for an account (dismisses its inline auth/TLS banner without losing its sidebar status).
    pub fn pause_account(&mut self, id: &AccountId) {
        self.sys.paused_accounts.insert(id.clone());
        for a in &mut self.sys.auth_expired {
            if &a.account == id {
                a.dismissed = true;
            }
        }
        let who = self.account(id).map(|a| a.label().to_owned()).unwrap_or_else(|| "Account".into());
        self.notice = Some((format!("{who} paused · other mailboxes keep syncing"), false));
    }

    /// Dismisses the inline auth-expired banner while keeping the sidebar warning visible.
    pub fn dismiss_auth_banner(&mut self, id: &AccountId) {
        for a in &mut self.sys.auth_expired {
            if &a.account == id {
                a.dismissed = true;
            }
        }
    }

    /// Pins the presented SHA-256 TLS fingerprint to Keychain and resumes syncing.
    pub fn trust_tls_cert(&mut self, id: &AccountId) {
        let Some(issue) = self.sys.tls_issues.iter().find(|t| &t.account == id).cloned() else { return };
        self.sys.cert_inspect = None;
        self.clear_account_errors(id);
        if self.sample {
            self.notice = Some((format!("Trusted certificate for {}", issue.host), false));
            return;
        }
        if let Some(account) = self.account(id).cloned() {
            crate::worker::trust_tls_fingerprint(account, issue.host, issue.port, issue.presented_sha256);
        }
    }

    /// Retries a rate-limited account immediately.
    pub fn retry_rate_limited(&mut self, id: &AccountId) {
        self.sys.rate_limits.retain(|r| &r.account != id);
        if self.sample {
            self.notice = Some(("Retrying queued messages…".into(), false));
            return;
        }
        crate::worker::retry_outbox_now(id.clone());
    }

    /// Trims cached raw message bodies older than 90 days while keeping headers and search intact.
    pub fn trim_local_cache(&mut self) {
        if self.sample {
            if let Some(d) = self.sys.disk.as_mut() {
                d.cache_bytes /= 10;
                d.percent_used = 78;
                d.available_bytes = 15_600_000_000;
                d.low = false;
            }
            self.sys.disk_dismissed = true;
            self.notice = Some(("Trimmed cached attachments older than 90 days".into(), false));
            return;
        }
        crate::worker::trim_cache(90);
    }

    /// ⌘R: starts a user-initiated sync across all non-paused accounts.
    /// The "Checking N accounts…" drawer reveals only if still running after 2 s.
    pub fn start_check_all(&mut self) {
        let active: Vec<AccountId> =
            self.accounts.iter().filter(|a| !self.sys.paused_accounts.contains(&a.id)).map(|a| a.id.clone()).collect();
        if active.is_empty() {
            return;
        }
        if !self.sys.network_online {
            self.notice = Some(("Offline · will check accounts when reconnected".into(), true));
            return;
        }
        // Ignore a second ⌘R while a user check is already running (uses raw state, not
        // `sync_visible()`, so presses within the 2 s reveal window don't double-trigger).
        if self.sys.check_all.as_ref().is_some_and(|c| c.active)
            || active.iter().all(|id| self.syncing_accounts.contains(id) && self.sync_reasons.get(id).is_some_and(|r| r.user))
        {
            return;
        }
        for id in &active {
            self.start_sync(id, crate::state::SyncReason::User);
        }
        self.sys.check_all = Some(CheckAllState { accounts: active, completed: HashSet::new(), started_at: 0.0, active: true });
        if !self.sample {
            crate::worker::check_all_accounts();
        }
    }

    /// Marks one account done in the active ⌘R check-all pass; collapses drawer once all complete.
    pub fn finish_check_all_account(&mut self, id: &AccountId) {
        self.finish_check_all_account_outcome(id, true);
    }

    /// Marks one account done in the active ⌘R check-all pass, updating `last_sync` only on success.
    pub fn finish_check_all_account_outcome(&mut self, id: &AccountId, ok: bool) {
        self.finish_sync(id, crate::state::SyncReason::User);
        if ok {
            self.last_sync = Some(std::time::SystemTime::now());
            self.sys.last_sync_ago_secs = None;
        }
        let done = if let Some(ch) = self.sys.check_all.as_mut() {
            ch.completed.insert(id.clone());
            ch.completed.len() >= ch.accounts.len()
        } else {
            false
        };
        if done {
            self.sys.check_all = None;
            if !self.has_user_sync() {
                self.sys.sync_user_started_at = None;
                self.sys.sync_user_visible = false;
            }
        }
    }

    /// Queues the open composer directly into Outbox when offline (`compose-06` #08 / `states-03`).
    pub fn queue_offline_send(&mut self) {
        let now = self.now_secs();
        let Some(c) = self.compose.as_mut() else { return };
        if let Err(e) = c.validate() {
            c.error = Some(e);
            return;
        }
        let Some(mut d) = c.draft(now) else { return };
        d.state = DraftState::Queued;
        d.send_at = Some(now);
        self.compose = None;
        self.sys.offline_toast = Some("Reply queued · sends when you reconnect".into());
        if self.sample {
            self.sys.outbox.insert(0, d);
            return;
        }
        crate::worker::queue_send(d, now);
    }

    /// Opens an Outbox draft back in the composer for editing.
    pub fn edit_outbox_draft(&mut self, draft_id: &str) {
        let Some(d) = self.sys.outbox.iter().find(|d| d.id == draft_id).cloned() else { return };
        self.sys.outbox.retain(|x| x.id != draft_id);
        self.sys.clear_send_retry(draft_id);
        if !self.sample {
            crate::worker::unqueue_for_edit(draft_id.to_owned());
        }
        self.reopen_draft(&d);
    }

    /// Cancels a queued Outbox draft and removes it from Outbox.
    pub fn cancel_outbox_draft(&mut self, draft_id: &str) {
        self.sys.outbox.retain(|d| d.id != draft_id);
        self.sys.clear_send_retry(draft_id);
        if self.sys.outbox.is_empty() {
            self.sys.outbox_selected = None;
        } else if let Some(sel) = self.sys.outbox_selected {
            self.sys.outbox_selected = Some(sel.min(self.sys.outbox.len() - 1));
        }
        if !self.sample {
            crate::worker::discard_draft(draft_id.to_owned());
        }
        self.notice = Some(("Cancelled queued send".into(), false));
    }

    /// Inspects raw RFC 5322 bytes for a bounce / DSN and populates `sys.bounce` with a closest
    /// contact suggestion from the local store (or sample inbox).
    pub fn check_bounce_for_raw(&mut self, msg_id: &MessageId, raw: &[u8], store: Option<&pm_store::Store>) {
        let Some(report) = pm_sync::dsn::parse_bounce(raw) else {
            if self.sys.bounce.as_ref().is_some_and(|b| &b.message_id == msg_id) {
                self.sys.bounce = None;
            }
            return;
        };
        let known: Vec<String> = match store {
            Some(s) => s.known_contact_emails(500).unwrap_or_default(),
            None => self.sample_items.iter().filter_map(|it| it.meta.from.as_ref().map(|a| a.email.clone())).collect(),
        };
        let suggested = pm_sync::dsn::suggest_contact(&report.recipient, &known);
        let subj = report.original_subject.as_deref().unwrap_or("Original message");
        let via = report.original_from.as_deref().unwrap_or("");
        let thread_meta = if via.is_empty() { subj.to_owned() } else { format!("{subj} · via {via}") };
        self.sys.bounce = Some(BounceCard { message_id: msg_id.clone(), report, suggested, thread_meta, show_raw: false });
    }

    /// Opens a composer prefilled to resend a bounced message to the suggested closest contact.
    pub fn resend_bounce_to_suggested(&mut self) {
        let Some(b) = self.sys.bounce.clone() else { return };
        let recipient = b.suggested.unwrap_or_else(|| b.report.recipient.clone());
        let account = self.selected_item().map(|it| it.meta.account.clone());
        let mut c = Compose::new_message(self.sender_choices(), account.as_ref());
        c.to = TextEdit::new(recipient);
        if let Some(subj) = b.report.original_subject {
            c.subject = TextEdit::new(subj);
        }
        self.compose = Some(c);
    }

    /// Periodic UI tick called from `main.rs::poll`:
    /// - reveals the reading-pane skeleton only after 180 ms of cold fetch
    /// - updates live HTTP 429 Retry-After countdowns
    pub fn tick_system(&mut self, now_clock: f64, tx: &mut Tx) -> bool {
        let mut changed = false;

        // 180 ms threshold before showing the reading-pane skeleton on cold fetches.
        let body_loading =
            self.selected_item().is_some() && self.body.text.is_none() && self.body.html.is_none() && self.folder != Folder::Outbox;
        if body_loading && !self.sys.force_reader_skeleton {
            let started = *self.sys.body_loading_since.get_or_insert(now_clock);
            let elapsed = now_clock - started;
            if elapsed >= READER_SKELETON_DELAY_SECS {
                if !self.sys.reader_skeleton_visible {
                    self.sys.reader_skeleton_visible = true;
                    changed = true;
                }
            } else {
                let rem = (READER_SKELETON_DELAY_SECS - elapsed).max(0.01);
                tx.wake_after_key(rune::WakeKey::new(6), std::time::Duration::from_secs_f64(rem));
            }
        } else if !body_loading && (self.sys.body_loading_since.is_some() || self.sys.reader_skeleton_visible) {
            self.sys.body_loading_since = None;
            self.sys.reader_skeleton_visible = false;
            changed = true;
        }

        // 2 s threshold before showing progress UI for a user-initiated sync (driven by poll
        // clock via a single wake timer, never a frame loop).
        if self.has_user_sync() {
            if !self.sys.sync_user_visible {
                let started = *self.sys.sync_user_started_at.get_or_insert(now_clock);
                if let Some(ch) = self.sys.check_all.as_mut()
                    && ch.started_at == 0.0
                {
                    ch.started_at = started;
                }
                let elapsed = now_clock - started;
                if elapsed >= USER_SYNC_REVEAL_SECS {
                    self.sys.sync_user_visible = true;
                    changed = true;
                } else {
                    let rem = (USER_SYNC_REVEAL_SECS - elapsed).max(0.01);
                    tx.wake_after_key(rune::WakeKey::new(49), std::time::Duration::from_secs_f64(rem));
                }
            }
        } else if self.sys.sync_user_started_at.is_some() || self.sys.sync_user_visible {
            self.sys.sync_user_started_at = None;
            self.sys.sync_user_visible = false;
            changed = true;
        }

        // Live 1 s countdown for any active HTTP 429 rate-limit banner.
        if !self.sys.rate_limits.is_empty() && !self.sample {
            let now = self.now_secs();
            let before = self.sys.rate_limits.len();
            self.sys.rate_limits.retain(|r| r.retry_until > now);
            if self.sys.rate_limits.len() != before {
                changed = true;
            }
            if !self.sys.rate_limits.is_empty() {
                tx.wake_after_key(rune::WakeKey::new(7), std::time::Duration::from_millis(500));
                changed = true;
            }
        }

        // Live 1 s refresh while any account has an active unreachable retry countdown or
        // is approaching the 2-minute banner escalation threshold.
        if !self.sys.account_unreachable.is_empty() && self.sys.network_online && !self.sample {
            let now = self.now_secs();
            let needs_tick = self.sys.account_unreachable.values().any(|u| {
                u.retry_at.is_some_and(|t| t > now)
                    || (u.attempts >= UNREACHABLE_BANNER_ATTEMPTS && now.saturating_sub(u.since) < UNREACHABLE_BANNER_SECS)
            });
            if needs_tick {
                tx.wake_after_key(rune::WakeKey::new(47), std::time::Duration::from_secs(1));
                changed = true;
            }
        }

        // Microsoft and Google re-auth browser abandonment check (2 s focus-return grace, 45 s fallback).
        if let Some(r) = self.sys.reauth.as_mut()
            && r.is_oauth_provider()
            && r.busy
            && !r.oauth_received
            && !r.oauth_abandoned
        {
            if let Some(ret) = r.oauth_focus_returned_at {
                let elapsed = now_clock - ret;
                if elapsed >= crate::state::OAUTH_FOCUS_GRACE_SECS {
                    r.oauth_abandoned = true;
                    r.oauth_focus_returned_at = None;
                    changed = true;
                } else {
                    let rem = (crate::state::OAUTH_FOCUS_GRACE_SECS - elapsed).max(0.05);
                    tx.wake_after_key(rune::WakeKey::new(45), std::time::Duration::from_secs_f64(rem));
                }
            } else if !self.sample {
                let started = *r.oauth_started_at.get_or_insert(now_clock);
                let elapsed = now_clock - started;
                if elapsed >= crate::state::OAUTH_ABANDON_FALLBACK_SECS {
                    r.oauth_abandoned = true;
                    changed = true;
                } else {
                    let rem = (crate::state::OAUTH_ABANDON_FALLBACK_SECS - elapsed).max(0.1);
                    tx.wake_after_key(rune::WakeKey::new(45), std::time::Duration::from_secs_f64(rem));
                }
            }
        }

        // Pentelic account browser sign-in abandonment check (2 s focus-return grace, 45 s fallback).
        if self.phase == crate::state::Phase::Waiting
            && self.sign_in.is_some()
            && !self.sign_in_received
            && self.sign_in_error.is_none()
            && !self.sign_in_abandoned
        {
            if let Some(ret) = self.sign_in_focus_returned_at {
                let elapsed = now_clock - ret;
                if elapsed >= crate::state::OAUTH_FOCUS_GRACE_SECS {
                    self.sign_in_abandoned = true;
                    self.sign_in_focus_returned_at = None;
                    changed = true;
                } else {
                    let rem = (crate::state::OAUTH_FOCUS_GRACE_SECS - elapsed).max(0.05);
                    tx.wake_after_key(rune::WakeKey::new(46), std::time::Duration::from_secs_f64(rem));
                }
            } else if !self.sample {
                let started = *self.sign_in_started_at.get_or_insert(now_clock);
                let elapsed = now_clock - started;
                if elapsed >= crate::state::OAUTH_ABANDON_FALLBACK_SECS {
                    self.sign_in_abandoned = true;
                    changed = true;
                } else {
                    let rem = (crate::state::OAUTH_ABANDON_FALLBACK_SECS - elapsed).max(0.1);
                    tx.wake_after_key(rune::WakeKey::new(46), std::time::Duration::from_secs_f64(rem));
                }
            }
        }

        // Shared-mailbox step-up consent abandonment check (2 s focus-return grace, 45 s fallback).
        for meta in self.shared.parents.values_mut() {
            if let crate::shared::SharedConsentState::Waiting { received: false, started_at, focus_returned_at, abandoned, .. } =
                &mut meta.consent
                && !*abandoned
            {
                if let Some(ret) = *focus_returned_at {
                    let elapsed = now_clock - ret;
                    if elapsed >= crate::state::OAUTH_FOCUS_GRACE_SECS {
                        *abandoned = true;
                        *focus_returned_at = None;
                        changed = true;
                    } else {
                        let rem = (crate::state::OAUTH_FOCUS_GRACE_SECS - elapsed).max(0.05);
                        tx.wake_after_key(rune::WakeKey::new(50), std::time::Duration::from_secs_f64(rem));
                    }
                } else if !self.sample {
                    let started = *started_at.get_or_insert(now_clock);
                    let elapsed = now_clock - started;
                    if elapsed >= crate::state::OAUTH_ABANDON_FALLBACK_SECS {
                        *abandoned = true;
                        changed = true;
                    } else {
                        let rem = (crate::state::OAUTH_ABANDON_FALLBACK_SECS - elapsed).max(0.1);
                        tx.wake_after_key(rune::WakeKey::new(50), std::time::Duration::from_secs_f64(rem));
                    }
                }
            }
        }

        changed
    }

    /// Formats the cached sync age label for offline reading pane route bar (`cached · last sync 14m ago`).
    pub fn cached_sync_label(&self) -> String {
        let secs = if let Some(s) = self.sys.last_sync_ago_secs {
            s as i64
        } else if let Some(t) = self.last_sync {
            t.elapsed().map(|d| d.as_secs() as i64).unwrap_or(0)
        } else if let Some(since) = self.sys.offline_since {
            (self.now_secs() - since).max(0)
        } else {
            0
        };
        format!("cached · last sync {}", ago_short(secs))
    }

    /// Active (non-paused) account count out of total accounts.
    pub fn active_account_counts(&self) -> (usize, usize) {
        let total = self.accounts.len();
        let paused = self.sys.paused_or_expired_count().min(total);
        (total.saturating_sub(paused), total)
    }

    /// Sample helper: opens a bounce message in the reader to test DSN card + resend.
    #[allow(dead_code)]
    pub fn load_sample_bounce(&mut self, msg_id: MessageId, raw: &[u8]) {
        self.check_bounce_for_raw(&msg_id, raw, None);
    }

    /// Ensures `open_answer` marks compose as `OfflineQueued` immediately when offline.
    pub fn sync_compose_offline_state(&mut self) {
        if !self.sys.network_online
            && let Some(c) = self.compose.as_mut()
            && c.send_state == SendState::Idle
        {
            c.send_state = SendState::OfflineQueued;
        }
    }

    /// Opens reply for an account / draft in sample or live mode.
    #[allow(dead_code)]
    pub fn open_outbox_reply_in_composer(&mut self, kind: DraftKind) {
        self.open_answer(kind);
        self.sync_compose_offline_state();
    }
}

// ───────────────────────────── Headless scenes for Package F ─────────────────────────────

/// Eight sample mailboxes (all `.example` domains) matching the Doop `states-03` / `states-04` cast.
fn eight_sample_accounts() -> Vec<Account> {
    use pm_core::{Endpoint, ImapSettings, Security};
    let imap = |host: &str, email: &str| {
        Some(ImapSettings {
            imap: Endpoint::new(host, 993, Security::Tls),
            smtp: Endpoint::new(host.replace("imap", "smtp"), 465, Security::Tls),
            username: email.to_owned(),
        })
    };
    vec![
        Account {
            id: AccountId::new("s-0"),
            provider: ProviderKind::Imap,
            email: "alex@northwind.example".into(),
            display_name: Some("northwind.example".into()),
            color: 0,
            imap: imap("imap.northwind.example", "alex@northwind.example"),
            aliases: vec![],
            parent: None,
            send_mode: pm_core::SendMode::Unknown,
        },
        Account {
            id: AccountId::new("s-1"),
            provider: ProviderKind::Imap,
            email: "billing@northwind.example".into(),
            display_name: Some("billing@northwind".into()),
            color: 1,
            imap: imap("imap.northwind.example", "billing@northwind.example"),
            aliases: vec![],
            parent: None,
            send_mode: pm_core::SendMode::Unknown,
        },
        Account {
            id: AccountId::new("s-2"),
            provider: ProviderKind::Graph,
            email: "alex.rivera@outlook.example".into(),
            display_name: Some("Outlook · personal".into()),
            color: 2,
            imap: None,
            aliases: vec![],
            parent: None,
            send_mode: pm_core::SendMode::Unknown,
        },
        Account {
            id: AccountId::new("s-3"),
            provider: ProviderKind::Graph,
            email: "support@fernhill.example".into(),
            display_name: Some("Fernhill support".into()),
            color: 3,
            imap: None,
            aliases: vec![],
            parent: None,
            send_mode: pm_core::SendMode::Unknown,
        },
        Account {
            id: AccountId::new("s-4"),
            provider: ProviderKind::Resend,
            email: "hello@harbor.example".into(),
            display_name: Some("hello@harbor.example".into()),
            color: 4,
            imap: None,
            aliases: vec![],
            parent: None,
            send_mode: pm_core::SendMode::Unknown,
        },
        Account {
            id: AccountId::new("s-5"),
            provider: ProviderKind::Resend,
            email: "alerts@harbor.example".into(),
            display_name: Some("alerts@harbor.example".into()),
            color: 5,
            imap: None,
            aliases: vec![],
            parent: None,
            send_mode: pm_core::SendMode::Unknown,
        },
        Account {
            id: AccountId::new("s-6"),
            provider: ProviderKind::Imap,
            email: "me@alexrivera.example".into(),
            display_name: Some("me@alexrivera.example".into()),
            color: 6,
            imap: imap("imap.fastmail.com", "me@alexrivera.example"),
            aliases: vec![],
            parent: None,
            send_mode: pm_core::SendMode::Unknown,
        },
        Account {
            id: AccountId::new("s-7"),
            provider: ProviderKind::Imap,
            email: "alex@icloud.example".into(),
            display_name: Some("iCloud".into()),
            color: 7,
            imap: imap("imap.mail.me.com", "alex@icloud.example"),
            aliases: vec![],
            parent: None,
            send_mode: pm_core::SendMode::Unknown,
        },
    ]
}

fn seed_eight_inbox(s: &mut AppState) {
    crate::sample::inbox(s);
    s.clock_now = Some(crate::sample::now());
    let accts = eight_sample_accounts();
    // Remap the sample messages onto the matching 8 accounts so dots and route bars align.
    for it in &mut s.items {
        let target = match it.account_email.as_str() {
            "support@fernhill.example" => &accts[3],
            "billing@northwind.example" => &accts[1],
            "alerts@harbor.example" => &accts[5],
            _ => &accts[0],
        };
        it.meta.account = target.id.clone();
        it.account_color = target.color;
        it.account_email = target.email.clone();
    }
    s.accounts = accts;
    s.sample_items = s.items.clone();
}

/// Scene `states-03`: Offline mode with Outbox count, queued row tags, cached route bar, inline
/// queued reply card, floating toast, and amber offline status bar.
pub fn scene_states_03(s: &mut AppState) {
    seed_eight_inbox(s);
    let now = crate::sample::now();
    s.sys.network_online = false;
    s.sys.offline_since = Some(now - 14 * 60);
    s.sys.last_sync_ago_secs = Some(14 * 60);
    let mira_id = s.items[0].meta.id.clone();
    let jordan_id = s.items[2].meta.id.clone();
    s.items[0].meta.flags.seen = true;
    s.items[2].meta.flags.seen = true;
    s.items[2].meta.account = s.accounts[0].id.clone();
    s.items[2].account_color = s.accounts[0].color;
    s.items[2].account_email = s.accounts[0].email.clone();
    s.items[0].meta.snippet = "You: Hi Mira, I can see the export job stalled on page 311. I've restarted it and bumped it…".into();
    s.items[2].meta.snippet = "You: Both accounts are provisioned and ready for Monday morning. Credentials are in 1Password.".into();
    s.unread = s.items.iter().filter(|it| it.meta.unread()).count() as u32;
    s.sys.outbox = vec![
        Draft {
            id: "q-mira".into(),
            account: s.accounts[3].id.clone(),
            kind: DraftKind::Reply,
            from: pm_core::Address::new(Some("Alex Rivera"), "support@fernhill.example"),
            to: "Mira Santos <mira@lakeside.example>".into(),
            cc: String::new(),
            bcc: String::new(),
            subject: "Re: Can't export report to PDF".into(),
            body: "Hi Mira, I can see the export job stalled on page 311. I've restarted it and bumped it to the front of the queue. You should receive the download link in about three minutes.".into(),
            in_reply_to: None,
            references: vec![],
            source: Some(mira_id),
            state: DraftState::Queued,
            send_at: Some(now + 10),
            error: None,
            updated_at: now,
            markdown: false,
            attachments: vec![],
        },
        Draft {
            id: "q-jordan".into(),
            account: s.accounts[0].id.clone(),
            kind: DraftKind::Reply,
            from: pm_core::Address::new(Some("Alex Rivera"), "alex@northwind.example"),
            to: "Jordan Lee <jordan@brightwater.example>".into(),
            cc: String::new(),
            bcc: String::new(),
            subject: "Re: Portal access for new team members".into(),
            body: "Both accounts are provisioned and ready for Monday morning. Credentials are in 1Password.".into(),
            in_reply_to: None,
            references: vec![],
            source: Some(jordan_id),
            state: DraftState::Queued,
            send_at: Some(now + 10),
            error: None,
            updated_at: now - 3 * 60,
            markdown: false,
            attachments: vec![],
        },
    ];
    s.sys.offline_toast = Some("Reply queued · sends when you reconnect".into());
}

/// Scene `states-04`: Auth expired on Outlook with 2-line sidebar warning row, dismissible inline
/// re-auth banner, 7 of 8 active header, and uninterrupted reader workflow.
pub fn scene_states_04(s: &mut AppState) {
    seed_eight_inbox(s);
    let now = crate::sample::now();
    let outlook = s.accounts[2].clone();
    s.unread = 24;
    s.sys.auth_expired.push(AuthIssue {
        account: outlook.id,
        provider_name: "Outlook".into(),
        email: outlook.email,
        provider: ProviderKind::Graph,
        color: outlook.color,
        since: now - 2 * 3600,
        detail: "Microsoft needs you to sign in again.".into(),
        dismissed: false,
    });
    // Doop's states-04: replying to Mira from the healthy mailbox while Outlook waits on sign-in.
    s.open_answer(DraftKind::Reply);
    if let Some(c) = s.compose.as_mut() {
        c.body = TextEdit::new(
            "Hi Mira, I can see the export job stalled on page 311. I've restarted it and bumped it to the front of the queue",
        )
        .with_return_inserts_newline(true);
        c.saved = Some(c.fingerprint());
        c.saved_at = Some(now - 1);
    }
}

/// Scene `states-05`: Errors & feedback 2x3 spec board (all 6 inline recovery cards).
pub fn scene_states_05(s: &mut AppState) {
    crate::sample::inbox(s);
    s.clock_now = Some(crate::sample::now());
    s.sys.board = Some(BoardView::Errors);
}

/// Scene `states-06`: Loading & skeleton spec board (all 6 loading/skeleton primitives).
pub fn scene_states_06(s: &mut AppState) {
    crate::sample::inbox(s);
    s.clock_now = Some(crate::sample::now());
    s.sys.board = Some(BoardView::Loading);
}

/// Scene `compose-06`: Composer send states 2x5 spec board (including failed & offline variants).
pub fn scene_compose_06(s: &mut AppState) {
    crate::sample::inbox(s);
    s.clock_now = Some(crate::sample::now());
    // C owns the send-states board (`ui::compose::send_states_board`); F's failed/offline cells live there.
    s.compose_spec_board = true;
}

/// Scene `outbox`: Outbox folder view with a failed SMTP 535 draft and a queued offline reply.
pub fn scene_outbox(s: &mut AppState) {
    scene_states_03(s);
    s.sys.network_online = true;
    s.sys.offline_toast = None;
    let now = crate::sample::now();
    let fm = s.accounts[6].clone();
    s.sys.outbox.insert(
        0,
        Draft {
            id: "f-sam".into(),
            account: fm.id.clone(),
            kind: DraftKind::Reply,
            from: pm_core::Address::new(Some("Alex Rivera"), fm.email.clone()),
            to: "Sam Okafor <sam@oakline.example>".into(),
            cc: String::new(),
            bcc: String::new(),
            subject: "Re: Q4 renewal schedule".into(),
            body: "Hi Sam, attaching the revised schedule for Monday.".into(),
            in_reply_to: None,
            references: vec![],
            source: None,
            state: DraftState::Failed,
            send_at: None,
            error: Some("535 5.7.8 Auth credentials invalid".into()),
            updated_at: now - 60,
            markdown: false,
            attachments: vec![],
        },
    );
    s.sys.send_failure = Some(SendFailureCard {
        draft_id: Some("f-sam".into()),
        account: fm.id,
        provider: ProviderKind::Imap,
        color: fm.color,
        email: fm.email,
        server: "smtp.fastmail.com:465".into(),
        recipient: "Sam Okafor".into(),
        code: "SMTP 535".into(),
        detail: "Fastmail rejected your app password for me@alexrivera.example. Your reply to Sam Okafor is safely saved in Outbox.".into(),
        response: "535 5.7.8 Auth credentials invalid".into(),
        log_lines: vec![
            "C: CONNECT smtp.fastmail.com:465".into(),
            "C: AUTH LOGIN me@alexrivera.example".into(),
            "S: 535 5.7.8 Auth credentials invalid".into(),
        ],
        show_log: false,
        auth_error: true,
    });
    s.set_folder(Folder::Outbox);
}

/// Scene `reauth-microsoft`: Microsoft PKCE reconnect sheet over the auth-expired inbox.
pub fn scene_reauth_microsoft(s: &mut AppState) {
    scene_states_04(s);
    let id = s.accounts[2].id.clone();
    s.open_reauth(&id);
}

/// Scene `reauth-gmail`: Google PKCE reconnect sheet for a sample Gmail account.
pub fn scene_reauth_gmail(s: &mut AppState) {
    seed_eight_inbox(s);
    let gmail_id = AccountId::new("sample-gmail-reauth");
    let gmail = Account {
        id: gmail_id.clone(),
        provider: ProviderKind::Gmail,
        email: "alex@northwind.example".into(),
        display_name: None,
        color: 0,
        imap: None,
        aliases: vec![],
        parent: None,
        send_mode: pm_core::SendMode::Unknown,
    };
    s.accounts.insert(0, gmail);
    s.open_reauth(&gmail_id);
}

/// Scene `reauth-imap`: IMAP app-password reconnect sheet.
pub fn scene_reauth_imap(s: &mut AppState) {
    seed_eight_inbox(s);
    let id = s.accounts[6].id.clone();
    s.open_reauth(&id);
}

/// Scene `reauth-resend`: Resend API key reconnect sheet.
pub fn scene_reauth_resend(s: &mut AppState) {
    seed_eight_inbox(s);
    let id = s.accounts[4].id.clone();
    s.open_reauth(&id);
}

/// Scene `check-all`: ⌘R "Checking 8 accounts…" drawer revealed over the inbox (past 2 s threshold).
pub fn scene_check_all(s: &mut AppState) {
    seed_eight_inbox(s);
    s.start_check_all();
    s.sys.sync_user_visible = true;
}

/// Scene `reader-skeleton`: Cold-fetch reading-pane skeleton (past 180 ms threshold).
pub fn scene_reader_skeleton(s: &mut AppState) {
    seed_eight_inbox(s);
    s.body = crate::state::Body::default();
    s.sys.force_reader_skeleton = true;
}

/// Scene `bounce`: Parsed Mailer-Daemon bounce card replacing raw body in reader.
pub fn scene_bounce(s: &mut AppState) {
    seed_eight_inbox(s);
    let msg_id = s.items[0].meta.id.clone();
    let raw = b"From: Mail Delivery System <MAILER-DAEMON@fernhill.example>\r\n\
To: support@fernhill.example\r\n\
Subject: Undelivered Mail Returned to Sender\r\n\
MIME-Version: 1.0\r\n\
Content-Type: multipart/report; report-type=delivery-status; boundary=\"b1\"\r\n\
\r\n\
--b1\r\n\
Content-Type: text/plain; charset=utf-8\r\n\
\r\n\
Your message could not be delivered to m.santos@lakeside.example.\r\n\
\r\n\
--b1\r\n\
Content-Type: message/delivery-status\r\n\
\r\n\
Final-Recipient: rfc822; m.santos@lakeside.example\r\n\
Action: failed\r\n\
Status: 5.1.1\r\n\
Diagnostic-Code: smtp; 550 5.1.1 User unknown\r\n\
\r\n\
--b1\r\n\
Content-Type: text/rfc822-headers\r\n\
\r\n\
From: support@fernhill.example\r\n\
To: m.santos@lakeside.example\r\n\
Subject: Can't export report to PDF\r\n\
\r\n\
--b1--\r\n";
    s.items[0].meta.from = Some(pm_core::Address::new(Some("Mail Delivery System"), "MAILER-DAEMON@fernhill.example"));
    s.items[0].meta.subject = "Undelivered Mail Returned to Sender".into();
    s.items[0].meta.snippet = "Your message could not be delivered to m.santos@lakeside.example.".into();
    s.check_bounce_for_raw(&msg_id, raw, None);
}

/// Scene `rate-limited`: HTTP 429 Resend rate-limit banner with Retry-After countdown.
pub fn scene_rate_limited(s: &mut AppState) {
    seed_eight_inbox(s);
    let now = crate::sample::now();
    let rs = s.accounts[4].clone();
    s.sys.rate_limits.push(RateLimitIssue {
        account: rs.id,
        provider: "Resend".into(),
        provider_kind: ProviderKind::Resend,
        email: rs.email,
        color: rs.color,
        host: "api.resend.com".into(),
        retry_until: now + 42,
        total_secs: 64,
        queued_count: 4,
        detail: "2 requests per second".into(),
    });
}

/// Scene `tls-warning`: TLS certificate changed card in inbox list.
pub fn scene_tls_warning(s: &mut AppState) {
    seed_eight_inbox(s);
    let acct = s.accounts[0].clone();
    s.sys.tls_issues.push(TlsIssue {
        account: acct.id,
        host: "mail.northwind.internal".into(),
        port: 993,
        presented_sha256: "4F:9A:21:E8:0C:77:B2:19:D3:54:8A:11:6E:02:F0:4C".into(),
        pinned_sha256: Some("00:11:22:33:44:55".into()),
        self_signed: true,
        cert_summary: "self-signed (exp Dec 2027)".into(),
        detail: "The server presented a self-signed certificate that does not match the pinned fingerprint.".into(),
    });
}

/// Scene `disk-full`: Local cache 94% full banner in inbox list.
pub fn scene_disk_full(s: &mut AppState) {
    seed_eight_inbox(s);
    s.sys.disk = Some(DiskStatus::from_usage("Macintosh HD".into(), 256 * 1024 * 1024 * 1024, 1_503_238_553, 94, 15_891_378_995));
}

/// Scene `compose-failed`: Compose window with inline `07 · Failed · SMTP Auth Error` footer.
pub fn scene_compose_failed(s: &mut AppState) {
    seed_eight_inbox(s);
    s.open_new_message();
    let fm = s.accounts[6].clone();
    if let Some(c) = s.compose.as_mut() {
        if let Some(idx) = c.choices.iter().position(|ch| ch.account == fm.id) {
            c.from = idx;
        }
        c.to = TextEdit::new("Sam Okafor <sam@oakline.example>");
        c.subject = TextEdit::new("Q4 renewal schedule");
        c.body = TextEdit::new("Hi Sam,\n\nSharing the updated schedule ahead of Monday.").with_return_inserts_newline(true);
        let prov = provider_short_name(&fm);
        let friendly = friendly_provider_error(Some(&prov), "SMTP: 535 authentication failed");
        c.send_state = SendState::Failed { message: friendly.summary, code: Some("535".into()), is_auth: true };
    }
}

/// Scene `compose-offline`: Compose window with inline `08 · Offline Queued` footer.
pub fn scene_compose_offline(s: &mut AppState) {
    seed_eight_inbox(s);
    s.sys.network_online = false;
    s.open_answer(DraftKind::Reply);
    if let Some(c) = s.compose.as_mut() {
        c.body = TextEdit::new("Hi Mira,\n\nRestarted the export job for you.").with_return_inserts_newline(true);
        c.send_state = SendState::OfflineQueued;
    }
}

/// Scene `account-unreachable`: one IMAP account failed 3 consecutive times over 2+ minutes while
/// the Mac remains online and the other 7 mailboxes keep syncing normally.
pub fn scene_account_unreachable(s: &mut AppState) {
    seed_eight_inbox(s);
    let now = crate::sample::now();
    s.unread = 24;
    let acct = s.accounts[0].clone();
    s.inbox.account_unreads.insert(acct.id.clone(), 3);
    s.sys.account_unreachable.insert(
        acct.id.clone(),
        UnreachableInfo {
            since: now - 3 * 60,
            attempts: 3,
            last_error: "timed out talking to imap.northwind.example".into(),
            host: account_server_host(&acct),
            retry_at: Some(now + 30),
            dismissed: false,
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn send_retry_backoff_steps_15_30_60() {
        assert_eq!(send_retry_backoff_secs(1), 15);
        assert_eq!(send_retry_backoff_secs(2), 30);
        assert_eq!(send_retry_backoff_secs(3), 60);
        assert_eq!(send_retry_backoff_secs(8), 60);
    }

    #[test]
    fn unreachable_tooltip_and_escalation_window() {
        let info = UnreachableInfo {
            since: 1_000,
            attempts: 2,
            last_error: "timed out".into(),
            host: "imap.northwind.example".into(),
            retry_at: Some(1_150),
            dismissed: false,
        };
        assert_eq!(info.tooltip(1_120), "Can't reach imap.northwind.example · retrying in 30 s");
        assert!(!info.should_show_banner(1_120), "2 failures must not escalate");

        let three_early = UnreachableInfo { attempts: 3, ..info.clone() };
        assert!(!three_early.should_show_banner(1_090), "under 2 minutes must not escalate");
        assert!(three_early.should_show_banner(1_120), "3 failures spanning 2 minutes escalates");
    }

    #[test]
    fn formats_short_ages() {
        assert_eq!(ago_short(12), "just now");
        assert_eq!(ago_short(14 * 60), "14m ago");
        assert_eq!(ago_short(2 * 3600 + 120), "2h ago");
        assert_eq!(ago_short(3 * 86_400), "3d ago");
    }

    #[test]
    fn attachment_caps_adapt_per_provider() {
        assert_eq!(attachment_limit_mb(ProviderKind::Gmail, "alex@northwind.example"), 25);
        assert_eq!(attachment_limit_mb(ProviderKind::Resend, "hello@harbor.example"), 40);
        assert_eq!(attachment_limit_mb(ProviderKind::Graph, "alex@outlook.example"), 35);
        assert_eq!(attachment_limit_mb(ProviderKind::Imap, "smtp.fastmail.com"), 50);
        assert_eq!(attachment_limit_mb(ProviderKind::Imap, "imap.mail.me.com"), 20);
    }
}
