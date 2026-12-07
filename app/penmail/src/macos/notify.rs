//! Native macOS notifications (`UNUserNotificationCenter` via `rune-notify` + per-account
//! `threadIdentifier` grouping) and notification preferences (`pref.notify.*`).

use std::collections::{HashMap, HashSet};

use pm_core::{MessageMeta, ThreadId};
use serde::{Deserialize, Serialize};

/// Device preference keys under `pref.notify.*` (never synced to cloud).
pub mod pref_keys {
    pub const CONFIG: &str = "pref.notify.config";
    pub const MUTED_THREADS: &str = "pref.notify.muted_threads";
    pub const BLOCKED_SENDERS: &str = "pref.notify.blocked_senders";
}

/// Notification sound choices (Settings > Notifications).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotifySound {
    #[default]
    SubtleTap,
    Default,
    Glass,
    Tink,
    None,
}

impl NotifySound {
    pub const ALL: [Self; 5] = [Self::SubtleTap, Self::Default, Self::Glass, Self::Tink, Self::None];

    pub const fn id(self) -> &'static str {
        match self {
            Self::SubtleTap => "subtle_tap",
            Self::Default => "default",
            Self::Glass => "glass",
            Self::Tink => "tink",
            Self::None => "none",
        }
    }

    pub fn parse(id: &str) -> Option<Self> {
        match id {
            "subtle_tap" => Some(Self::SubtleTap),
            "default" => Some(Self::Default),
            "glass" => Some(Self::Glass),
            "tink" => Some(Self::Tink),
            "none" => Some(Self::None),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::SubtleTap => "Subtle tap",
            Self::Default => "Default",
            Self::Glass => "Glass",
            Self::Tink => "Tink",
            Self::None => "None",
        }
    }

    /// macOS system sound name for preview playback (`NSSound(named:)`).
    pub const fn macos_sound_name(self) -> Option<&'static str> {
        match self {
            Self::SubtleTap => Some("Pop"),
            Self::Default => Some("Hero"),
            Self::Glass => Some("Glass"),
            Self::Tink => Some("Tink"),
            Self::None => None,
        }
    }
}

/// Per-account notification level (`settings-04-notifications`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountNotifyLevel {
    #[default]
    NeedsReply,
    AllMail,
    Failures,
    Muted,
}

impl AccountNotifyLevel {
    pub const ALL: [Self; 4] = [Self::NeedsReply, Self::AllMail, Self::Failures, Self::Muted];

    pub const fn id(self) -> &'static str {
        match self {
            Self::NeedsReply => "needs_reply",
            Self::AllMail => "all_mail",
            Self::Failures => "failures",
            Self::Muted => "muted",
        }
    }

    pub fn parse(id: &str) -> Option<Self> {
        match id {
            "needs_reply" => Some(Self::NeedsReply),
            "all_mail" => Some(Self::AllMail),
            "failures" => Some(Self::Failures),
            "muted" => Some(Self::Muted),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::NeedsReply => "Needs reply",
            Self::AllMail => "All mail",
            Self::Failures => "Failures",
            Self::Muted => "Muted",
        }
    }

    pub const fn is_muted(self) -> bool {
        matches!(self, Self::Muted)
    }
}

/// When a VIP sender breaks through notification filters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VipSchedule {
    #[default]
    Always,
    Daytime,
}

impl VipSchedule {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Always => "Always",
            Self::Daytime => "Daytime",
        }
    }

    pub const fn toggle(self) -> Self {
        match self {
            Self::Always => Self::Daytime,
            Self::Daytime => Self::Always,
        }
    }
}

/// One VIP sender entry (address or `@domain`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VipSender {
    pub name: String,
    pub address: String,
    pub schedule: VipSchedule,
}

impl VipSender {
    pub fn from_input(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        let lower = trimmed.to_ascii_lowercase();
        let (name, address) = if let Some(domain) = lower.strip_prefix('@') {
            if domain.is_empty() || !domain.contains('.') {
                return None;
            }
            (domain.to_owned(), format!("@{domain}"))
        } else if let Some((local, domain)) = lower.split_once('@') {
            if local.is_empty() || domain.is_empty() || !domain.contains('.') {
                return None;
            }
            let display = local
                .split(['.', '_', '-'])
                .filter(|s| !s.is_empty())
                .map(|w| {
                    let mut chars = w.chars();
                    match chars.next() {
                        Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
                        None => String::new(),
                    }
                })
                .collect::<Vec<_>>()
                .join(" ");
            (if display.is_empty() { lower.clone() } else { display }, lower)
        } else if lower.contains('.') {
            (lower.clone(), format!("@{lower}"))
        } else {
            return None;
        };
        Some(Self { name, address, schedule: VipSchedule::Always })
    }

    pub fn initials(&self) -> String {
        pm_core::Address::new(Some(&self.name), self.address.clone()).initials()
    }

    /// Matches either an exact email address or a `@domain` suffix.
    pub fn matches(&self, sender_email: &str) -> bool {
        let email = sender_email.trim().to_ascii_lowercase();
        let target = self.address.trim().to_ascii_lowercase();
        if let Some(domain) = target.strip_prefix('@') { email.rsplit_once('@').is_some_and(|(_, d)| d == domain) } else { email == target }
    }
}

/// What the Dock badge counts (`states-08-macos-notifications-menu-bar`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DockBadgeMode {
    #[default]
    NeedsReply,
    AllUnread,
    Off,
}

impl DockBadgeMode {
    pub const ALL: [Self; 3] = [Self::NeedsReply, Self::AllUnread, Self::Off];

    pub const fn id(self) -> &'static str {
        match self {
            Self::NeedsReply => "needs_reply",
            Self::AllUnread => "all_unread",
            Self::Off => "off",
        }
    }

    pub fn parse(id: &str) -> Option<Self> {
        match id {
            "needs_reply" => Some(Self::NeedsReply),
            "all_unread" => Some(Self::AllUnread),
            "off" => Some(Self::Off),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::NeedsReply => "Needs reply",
            Self::AllUnread => "All unread",
            Self::Off => "Off",
        }
    }
}

/// Notification and macOS integration preferences (stored in SQLite `kv` under `pref.notify.config`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NotifyPrefs {
    pub only_needs_reply: bool,
    pub show_route_in_banner: bool,
    pub sound: NotifySound,
    pub quiet_hours_enabled: bool,
    /// Minutes since midnight (0..1440), e.g. `21 * 60` = `21:00`.
    pub quiet_start_mins: u16,
    /// Minutes since midnight (0..1440), e.g. `7 * 60 + 30` = `07:30`.
    pub quiet_end_mins: u16,
    /// Per-account delivery level keyed by lowercased email address.
    pub per_account: HashMap<String, AccountNotifyLevel>,
    pub vips: Vec<VipSender>,
    pub allow_vips_quiet: bool,
    pub dock_badge_mode: DockBadgeMode,
    pub keep_menu_bar_running: bool,
}

impl Default for NotifyPrefs {
    fn default() -> Self {
        Self {
            only_needs_reply: true,
            show_route_in_banner: true,
            sound: NotifySound::SubtleTap,
            quiet_hours_enabled: true,
            quiet_start_mins: 21 * 60,
            quiet_end_mins: 7 * 60 + 30,
            per_account: HashMap::new(),
            vips: Vec::new(),
            allow_vips_quiet: true,
            dock_badge_mode: DockBadgeMode::NeedsReply,
            keep_menu_bar_running: true,
        }
    }
}

impl NotifyPrefs {
    pub fn level_for(&self, account_email: &str) -> AccountNotifyLevel {
        self.per_account.get(&account_email.to_ascii_lowercase()).copied().unwrap_or(AccountNotifyLevel::NeedsReply)
    }

    pub fn set_level(&mut self, account_email: &str, level: AccountNotifyLevel) {
        self.per_account.insert(account_email.to_ascii_lowercase(), level);
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    pub fn from_json(s: &str) -> Option<Self> {
        serde_json::from_str(s).ok()
    }

    /// Sample defaults matching `settings-04-notifications.html` (all `.example` domains).
    pub fn sample() -> Self {
        let mut p = Self::default();
        p.set_level("alex@northwind.example", AccountNotifyLevel::NeedsReply);
        p.set_level("billing@northwind.example", AccountNotifyLevel::AllMail);
        p.set_level("alex.rivera@outlook.example", AccountNotifyLevel::Muted);
        p.set_level("support@fernhill.example", AccountNotifyLevel::AllMail);
        p.set_level("hello@harbor.example", AccountNotifyLevel::NeedsReply);
        p.set_level("alerts@harbor.example", AccountNotifyLevel::Failures);
        p.set_level("me@alexrivera.example", AccountNotifyLevel::Muted);
        p.set_level("alex@icloud.example", AccountNotifyLevel::Muted);
        p.vips = vec![
            VipSender { name: "Jordan Lee".into(), address: "jordan@brightwater.example".into(), schedule: VipSchedule::Always },
            VipSender { name: "Mira Santos".into(), address: "mira@lakeside.example".into(), schedule: VipSchedule::Always },
            VipSender { name: "Sam Okafor".into(), address: "sam@oakline.example".into(), schedule: VipSchedule::Daytime },
            VipSender { name: "Nina Okoro".into(), address: "nina@harbor.example".into(), schedule: VipSchedule::Daytime },
        ];
        p
    }
}

/// System notification authorization status.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PermissionState {
    #[default]
    Allowed,
    Provisional,
    NotDetermined,
    Denied,
    Unavailable,
}

impl PermissionState {
    pub fn from_rune(p: rune_notify::Permission) -> Self {
        match p {
            rune_notify::Permission::Allowed => Self::Allowed,
            rune_notify::Permission::Provisional => Self::Provisional,
            rune_notify::Permission::NotDetermined => Self::NotDetermined,
            rune_notify::Permission::Denied => Self::Denied,
            _ => Self::Unavailable,
        }
    }

    pub const fn meta_label(self) -> &'static str {
        match self {
            Self::Allowed => "System Notification Center allowed",
            Self::Provisional => "Delivered quietly to Notification Center",
            Self::NotDetermined => "Notification permission not requested",
            Self::Denied => "Notifications off in System Settings",
            Self::Unavailable => "Active in bundled Penmail.app",
        }
    }
}

/// Returns whether `now_mins` (0..1440) falls inside the quiet-hours window `[start, end)`.
/// Handles both overnight spans (`21:00` to `07:30`) and same-day spans (`13:00` to `15:00`).
pub fn is_quiet_time(now_mins: u16, start_mins: u16, end_mins: u16) -> bool {
    let now = now_mins % 1440;
    let start = start_mins % 1440;
    let end = end_mins % 1440;
    if start == end {
        return false;
    }
    if start < end { now >= start && now < end } else { now >= start || now < end }
}

/// Quiet window length in hours (e.g. `21:00` to `07:30` = `10.5`).
pub fn quiet_duration_hours(start_mins: u16, end_mins: u16) -> f32 {
    let start = start_mins % 1440;
    let end = end_mins % 1440;
    let mins = if end >= start { end - start } else { 1440 - start + end };
    mins as f32 / 60.0
}

/// Formats minutes since midnight as `"HH:MM"`.
pub fn format_hhmm(mins: u16) -> String {
    let m = mins % 1440;
    format!("{:02}:{:02}", m / 60, m % 60)
}

/// Formats the quiet-hours section metadata string (`"Daily · 21:00 to 07:30 EST · 10.5h quiet"`).
pub fn quiet_meta_label(prefs: &NotifyPrefs, tz_label: &str) -> String {
    if !prefs.quiet_hours_enabled {
        return "Off".into();
    }
    let hrs = quiet_duration_hours(prefs.quiet_start_mins, prefs.quiet_end_mins);
    let hrs_str = if (hrs - hrs.round()).abs() < 0.05 { format!("{}h", hrs.round() as u32) } else { format!("{hrs:.1}h") };
    format!("Daily · {} to {} {tz_label} · {hrs_str} quiet", format_hhmm(prefs.quiet_start_mins), format_hhmm(prefs.quiet_end_mins))
}

/// Current local time in minutes since midnight (0..1440).
pub fn current_local_mins() -> u16 {
    let now = time::OffsetDateTime::now_utc();
    let off = time::UtcOffset::current_local_offset().unwrap_or(time::UtcOffset::UTC);
    let local = now.to_offset(off);
    u16::from(local.hour()) * 60 + u16::from(local.minute())
}

const AUTOMATED_PREFIXES: [&[u8]; 8] =
    [b"noreply@", b"no-reply@", b"donotreply@", b"notifications@", b"mailer-daemon@", b"postmaster@", b"newsletter@", b"bounce@"];

#[inline]
fn starts_with_ascii_ci(haystack: &[u8], prefix: &[u8]) -> bool {
    haystack.len() >= prefix.len() && haystack[..prefix.len()].eq_ignore_ascii_case(prefix)
}

#[inline]
fn contains_ascii_ci(haystack: &[u8], needle: &[u8]) -> bool {
    let Some(&first) = needle.first() else {
        return true;
    };
    let len = needle.len();
    if haystack.len() < len {
        return false;
    }
    let upper = first.to_ascii_uppercase();
    let limit = haystack.len() - len;
    let mut i = 0;
    while i <= limit {
        let b = haystack[i];
        if (b == first || b == upper) && haystack[i..i + len].eq_ignore_ascii_case(needle) {
            return true;
        }
        i += 1;
    }
    false
}

/// Deterministic heuristic for whether a message likely needs a human reply (not AI).
/// Matches the design audit heuristic: unread/unanswered, not from self, addressed to us,
/// and not an automated/noreply/notification sender.
pub fn looks_needs_reply(msg: &MessageMeta, own_emails: &[String]) -> bool {
    looks_needs_reply_with_own(msg, own_emails.iter().map(String::as_str))
}

/// Allocation-free core of [`looks_needs_reply`] accepting any iterator of owned addresses.
pub fn looks_needs_reply_with_own<'a>(msg: &MessageMeta, own_emails: impl IntoIterator<Item = &'a str>) -> bool {
    if msg.flags.answered || msg.flags.draft || msg.flags.deleted {
        return false;
    }
    let Some(from) = &msg.from else { return false };
    let email = from.email.trim();
    if own_emails.into_iter().any(|o| o.eq_ignore_ascii_case(email)) {
        return false;
    }
    let email_bytes = email.as_bytes();
    if AUTOMATED_PREFIXES.iter().any(|p| starts_with_ascii_ci(email_bytes, p)) {
        return false;
    }
    let subj = msg.subject.as_bytes();
    if contains_ascii_ci(subj, b"your payout of")
        || contains_ascii_ci(subj, b"ssl certificate renews")
        || (contains_ascii_ci(subj, b"domain ") && contains_ascii_ci(subj, b" verified"))
    {
        return false;
    }
    true
}

/// Decision returned by [`should_notify`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotifyDecision {
    pub play_sound: bool,
    pub is_vip: bool,
}

/// Evaluates whether `msg` arriving on `account_email` should trigger a macOS notification.
pub fn should_notify(
    prefs: &NotifyPrefs,
    msg: &MessageMeta,
    account_email: &str,
    own_emails: &[String],
    muted_threads: &HashSet<ThreadId>,
    blocked_senders: &HashSet<String>,
    now_mins: u16,
) -> Option<NotifyDecision> {
    if !msg.unread() || muted_threads.contains(&msg.thread) {
        return None;
    }
    let sender_email = msg.from.as_ref().map(|a| a.email.trim().to_ascii_lowercase()).unwrap_or_default();
    if !sender_email.is_empty() && blocked_senders.contains(&sender_email) {
        return None;
    }
    let vip = prefs.vips.iter().find(|v| v.matches(&sender_email));
    let in_quiet = prefs.quiet_hours_enabled && is_quiet_time(now_mins, prefs.quiet_start_mins, prefs.quiet_end_mins);

    // Quiet hours: only VIPs with `Always` schedule pass when `allow_vips_quiet` is enabled.
    if in_quiet {
        let vip_breaks_through = prefs.allow_vips_quiet && vip.is_some_and(|v| v.schedule == VipSchedule::Always);
        if !vip_breaks_through {
            return None;
        }
        return Some(NotifyDecision { play_sound: prefs.sound != NotifySound::None, is_vip: true });
    }

    // Outside quiet hours: VIPs always notify regardless of per-account muting.
    if vip.is_some() {
        return Some(NotifyDecision { play_sound: prefs.sound != NotifySound::None, is_vip: true });
    }

    let level = prefs.level_for(account_email);
    let subj_lower = msg.subject.to_ascii_lowercase();
    let is_failure =
        subj_lower.contains("failed") || subj_lower.contains("error") || subj_lower.contains("alert") || subj_lower.contains("down");
    let needs_reply = looks_needs_reply(msg, own_emails);

    let allowed = match level {
        AccountNotifyLevel::Muted => false,
        AccountNotifyLevel::Failures => is_failure,
        AccountNotifyLevel::NeedsReply => needs_reply,
        AccountNotifyLevel::AllMail => !prefs.only_needs_reply || needs_reply,
    };
    if !allowed {
        return None;
    }
    Some(NotifyDecision { play_sound: prefs.sound != NotifySound::None, is_vip: false })
}

/// Notification action identifiers registered on macOS `UNNotificationCategory`.
pub mod actions {
    pub const CATEGORY: &str = "ai.pentelic.penmail.message";
    pub const REPLY: &str = "reply";
    pub const ARCHIVE: &str = "archive";
    pub const MARK_READ: &str = "mark_read";
    pub const SNOOZE: &str = "snooze";
}

/// Installs the `rune-notify` click & action handler and queries initial notification permission.
pub fn install(handle: rune::AppHandle<crate::state::AppState>) {
    let click_handle = handle.clone();
    rune_notify::on_click(move |click| {
        let msg_id = click.get("message_id").map(pm_core::MessageId::new);
        let action = click.action().map(str::to_owned);
        let reply_text = click.input(actions::REPLY).map(str::to_owned);
        let h = click_handle.clone();
        click_handle.update(move |s, _tx| match action.as_deref() {
            Some(actions::ARCHIVE) => {
                if let Some(id) = msg_id {
                    s.act_on_message(&id, pm_core::MailAction::MoveToRole { role: pm_core::MailboxRole::Archive });
                }
            }
            Some(actions::MARK_READ) => {
                if let Some(id) = msg_id {
                    s.act_on_message(&id, pm_core::MailAction::Seen { on: true });
                }
            }
            Some(actions::SNOOZE) => {
                if let Some(id) = msg_id {
                    let until = s.now_secs() + 3600;
                    s.snooze_message(&id, until);
                }
            }
            Some(actions::REPLY) => {
                if let Some(id) = msg_id {
                    let text = reply_text.unwrap_or_default();
                    if !text.trim().is_empty() {
                        s.send_quick_reply(&id, &text);
                    } else {
                        s.select_message_id(&id);
                        s.open_answer(pm_core::DraftKind::Reply);
                        h.open();
                        rune_notify::bring_to_front();
                    }
                }
            }
            _ => {
                if let Some(id) = msg_id {
                    s.select_message_id(&id);
                }
                s.settings = None;
                h.open();
                rune_notify::bring_to_front();
            }
        });
    });

    refresh_permission(handle);
}

/// Queries system notification permission asynchronously without prompting.
pub fn refresh_permission(handle: rune::AppHandle<crate::state::AppState>) {
    rune_notify::permission(move |perm| {
        let state = PermissionState::from_rune(perm);
        handle.update(move |s, _| {
            s.macos.notify_permission = state;
        });
    });
}

/// Plays a short preview of `sound` on macOS (used by the speaker button in Settings > Notifications).
pub fn play_sound_preview(sound: NotifySound) {
    #[cfg(target_os = "macos")]
    {
        if rune::is_headless() || cfg!(test) {
            return;
        }
        if let Some(name) = sound.macos_sound_name() {
            mac::play_sound(name);
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = sound;
}

/// Posts a grouped macOS notification for an incoming mail message.
pub fn post_mail(prefs: &NotifyPrefs, msg: &MessageMeta, account_email: &str, play_sound: bool) -> bool {
    let sender = msg.from.as_ref().map(|f| f.display().to_owned()).unwrap_or_else(|| "New message".into());
    let subject = if msg.subject.is_empty() { "(no subject)".into() } else { msg.subject.clone() };
    let body = if prefs.show_route_in_banner { format!("{}\n→ {account_email}", msg.snippet) } else { msg.snippet.clone() };
    let posted = post_grouped(
        msg.id.as_str(),
        &sender,
        &subject,
        &body,
        msg.account.as_str(),
        account_email,
        play_sound && prefs.sound != NotifySound::None,
    );
    crate::latency::record_banner_posted(msg);
    posted
}

/// Posts the sample test notification banner from Settings > Notifications.
pub fn post_test_banner(prefs: &NotifyPrefs) -> bool {
    play_sound_preview(prefs.sound);
    let body = if prefs.show_route_in_banner {
        "Export on the Q3 report spins and stalls.\n→ support@fernhill.example"
    } else {
        "Export on the Q3 report spins and stalls."
    };
    post_grouped(
        "penmail-test-banner",
        "Mira Santos",
        "Can't export case to PDF",
        body,
        "test-fernhill",
        "support@fernhill.example",
        prefs.sound != NotifySound::None,
    )
}

/// Removes a delivered notification from macOS Notification Center (e.g. after reading/archiving).
pub fn remove_message(id: &pm_core::MessageId) {
    rune_notify::remove(&[id.as_str()]);
}

fn post_grouped(id: &str, title: &str, subtitle: &str, body: &str, thread_id: &str, account_email: &str, sound: bool) -> bool {
    if !rune_notify::available() {
        return false;
    }
    #[cfg(target_os = "macos")]
    {
        mac::post_grouped(id, title, subtitle, body, thread_id, account_email, sound);
        true
    }
    #[cfg(not(target_os = "macos"))]
    {
        let notif = rune_notify::Notification::new(id, title)
            .body(format!("{subtitle}\n{body}"))
            .info("message_id", id)
            .info("account_id", thread_id)
            .info("account_email", account_email)
            .reply(actions::REPLY, "Write a quick reply…", "Reply")
            .action(actions::ARCHIVE, "Archive")
            .action(actions::MARK_READ, "Mark read")
            .sound(sound);
        rune_notify::post(&notif)
    }
}

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
mod mac {
    use std::sync::Once;

    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, Bool};
    use objc2::{class, msg_send};
    use objc2_app_kit::NSSound;
    use objc2_foundation::NSString;

    use super::actions;

    #[link(name = "UserNotifications", kind = "framework")]
    unsafe extern "C" {}

    pub(super) fn play_sound(name: &str) {
        if let Some(s) = NSSound::soundNamed(&NSString::from_str(name)) {
            let _ = s.play();
        }
    }

    unsafe fn ns(s: &str) -> *mut AnyObject {
        let c = std::ffi::CString::new(s.replace('\0', "")).unwrap_or_default();
        // SAFETY: `c` is NUL-terminated UTF-8; caller holds an autorelease pool.
        unsafe { msg_send![class!(NSString), stringWithUTF8String: c.as_ptr()] }
    }

    unsafe fn register_category(center: *mut AnyObject) {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            // SAFETY: caller holds an autorelease pool and verified `rune_notify::available()`.
            unsafe {
                let reply: *mut AnyObject = msg_send![
                    class!(UNTextInputNotificationAction),
                    actionWithIdentifier: ns(actions::REPLY),
                    title: ns("Reply"),
                    options: 0usize,
                    textInputButtonTitle: ns("Send"),
                    textInputPlaceholder: ns("Write a quick reply…")
                ];
                let archive: *mut AnyObject = msg_send![
                    class!(UNNotificationAction),
                    actionWithIdentifier: ns(actions::ARCHIVE),
                    title: ns("Archive"),
                    options: 0usize
                ];
                let mark_read: *mut AnyObject = msg_send![
                    class!(UNNotificationAction),
                    actionWithIdentifier: ns(actions::MARK_READ),
                    title: ns("Mark read"),
                    options: 0usize
                ];
                let snooze: *mut AnyObject = msg_send![
                    class!(UNNotificationAction),
                    actionWithIdentifier: ns(actions::SNOOZE),
                    title: ns("Snooze 1h"),
                    options: 0usize
                ];
                let items = [reply, archive, mark_read, snooze];
                let arr: *mut AnyObject = msg_send![class!(NSArray), arrayWithObjects: items.as_ptr(), count: items.len()];
                let empty: *mut AnyObject = msg_send![class!(NSArray), array];
                let cat: Retained<AnyObject> = msg_send![
                    class!(UNNotificationCategory),
                    categoryWithIdentifier: ns(actions::CATEGORY),
                    actions: arr,
                    intentIdentifiers: empty,
                    options: 0usize
                ];
                let cat_ptr = Retained::as_ptr(&cat).cast_mut();
                let set: *mut AnyObject = msg_send![class!(NSSet), setWithObjects: &cat_ptr as *const *mut AnyObject, count: 1usize];
                let _: () = msg_send![center, setNotificationCategories: set];
            }
        });
    }

    pub(super) fn post_grouped(id: &str, title: &str, subtitle: &str, body: &str, thread_id: &str, account_email: &str, sound: bool) {
        let (id, title, subtitle, body, thread_id, account_email) =
            (id.to_owned(), title.to_owned(), subtitle.to_owned(), body.to_owned(), thread_id.to_owned(), account_email.to_owned());
        // UNAuthorizationOptionBadge | Alert (| Sound when enabled).
        let opts: usize = (1 << 0) | (1 << 2) | if sound { 1 << 1 } else { 0 };
        let done = RcBlock::new(move |granted: Bool, _err: *mut AnyObject| {
            if !granted.as_bool() {
                return;
            }
            objc2::rc::autoreleasepool(|_| {
                // SAFETY: `rune_notify::available()` was verified before calling, inside an autorelease pool.
                unsafe {
                    let center: *mut AnyObject = msg_send![class!(UNUserNotificationCenter), currentNotificationCenter];
                    register_category(center);
                    let content: Retained<AnyObject> = msg_send![class!(UNMutableNotificationContent), new];
                    let ptr = Retained::as_ptr(&content).cast_mut();
                    let _: () = msg_send![ptr, setTitle: ns(&title)];
                    let _: () = msg_send![ptr, setSubtitle: ns(&subtitle)];
                    let _: () = msg_send![ptr, setBody: ns(&body)];
                    let _: () = msg_send![ptr, setThreadIdentifier: ns(&thread_id)];
                    let _: () = msg_send![ptr, setCategoryIdentifier: ns(actions::CATEGORY)];
                    let keys = [ns("message_id"), ns("account_id"), ns("account_email")];
                    let vals = [ns(&id), ns(&thread_id), ns(&account_email)];
                    let dict: *mut AnyObject = msg_send![
                        class!(NSDictionary),
                        dictionaryWithObjects: vals.as_ptr(),
                        forKeys: keys.as_ptr(),
                        count: keys.len()
                    ];
                    let _: () = msg_send![ptr, setUserInfo: dict];
                    if sound {
                        let s: *mut AnyObject = msg_send![class!(UNNotificationSound), defaultSound];
                        let _: () = msg_send![ptr, setSound: s];
                    }
                    let req: *mut AnyObject = msg_send![
                        class!(UNNotificationRequest),
                        requestWithIdentifier: ns(&id),
                        content: ptr,
                        trigger: std::ptr::null::<AnyObject>()
                    ];
                    let _: () = msg_send![
                        center,
                        addNotificationRequest: req,
                        withCompletionHandler: std::ptr::null::<block2::Block<dyn Fn(*mut AnyObject)>>()
                    ];
                }
            });
        });
        // SAFETY: `rune_notify::available()` is checked by caller; `center` is a valid singleton.
        unsafe {
            let center: *mut AnyObject = msg_send![class!(UNUserNotificationCenter), currentNotificationCenter];
            let _: () = msg_send![center, requestAuthorizationWithOptions: opts, completionHandler: &*done];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pm_core::{AccountId, Address, Flags, MailboxId, MessageId};

    fn msg(from: &str, subject: &str, seen: bool) -> MessageMeta {
        MessageMeta {
            id: MessageId::new("m1"),
            account: AccountId::new("a1"),
            mailbox: MailboxId::new("a1/INBOX"),
            uid: 1,
            remote_id: None,
            message_id: None,
            in_reply_to: None,
            references: vec![],
            thread: ThreadId::new("t1"),
            from: Some(Address::new(Some("Sender"), from)),
            to: vec![Address::new(None, "alex@northwind.example")],
            cc: vec![],
            subject: subject.into(),
            snippet: "Hello".into(),
            date: 1_796_395_260,
            flags: Flags { seen, ..Flags::default() },
            size: 100,
            has_attachments: false,
        }
    }

    #[test]
    fn quiet_hours_handles_overnight_and_same_day() {
        // Overnight 21:00 -> 07:30
        assert!(is_quiet_time(21 * 60, 21 * 60, 7 * 60 + 30));
        assert!(is_quiet_time(23 * 60 + 59, 21 * 60, 7 * 60 + 30));
        assert!(is_quiet_time(0, 21 * 60, 7 * 60 + 30));
        assert!(is_quiet_time(7 * 60 + 29, 21 * 60, 7 * 60 + 30));
        assert!(!is_quiet_time(7 * 60 + 30, 21 * 60, 7 * 60 + 30));
        assert!(!is_quiet_time(12 * 60, 21 * 60, 7 * 60 + 30));
        assert!((quiet_duration_hours(21 * 60, 7 * 60 + 30) - 10.5).abs() < 0.01);

        // Same-day 13:00 -> 15:00
        assert!(is_quiet_time(14 * 60, 13 * 60, 15 * 60));
        assert!(!is_quiet_time(15 * 60, 13 * 60, 15 * 60));
        assert!(!is_quiet_time(12 * 60, 13 * 60, 15 * 60));
    }

    #[test]
    fn should_notify_respects_quiet_hours_vips_muted_and_levels() {
        let mut prefs = NotifyPrefs::sample();
        let own = vec!["alex@northwind.example".into()];
        let muted = HashSet::new();
        let blocked = HashSet::new();

        // Daytime (10:00), Needs reply message on NeedsReply account -> notifies.
        let m = msg("casey@brightwater.example", "Quick question", false);
        assert!(should_notify(&prefs, &m, "alex@northwind.example", &own, &muted, &blocked, 10 * 60).is_some());

        // Newsletter on NeedsReply account -> silenced.
        let news = msg("noreply@digest.example", "Weekly digest", false);
        assert!(should_notify(&prefs, &news, "alex@northwind.example", &own, &muted, &blocked, 10 * 60).is_none());

        // Muted account -> silenced for normal sender.
        assert!(should_notify(&prefs, &m, "alex.rivera@outlook.example", &own, &muted, &blocked, 10 * 60).is_none());

        // Failures-only account notifies on failure subjects, silences non-failures.
        let fail = msg("bot@harbor.example", "Deployment failed on main", false);
        assert!(should_notify(&prefs, &fail, "alerts@harbor.example", &own, &muted, &blocked, 10 * 60).is_some());
        assert!(should_notify(&prefs, &m, "alerts@harbor.example", &own, &muted, &blocked, 10 * 60).is_none());

        // Quiet hours (22:30): regular sender silenced, VIP Always breaks through, VIP Daytime silenced.
        let vip_always = msg("jordan@brightwater.example", "Urgent", false);
        let vip_daytime = msg("sam@oakline.example", "Note", false);
        assert!(should_notify(&prefs, &m, "alex@northwind.example", &own, &muted, &blocked, 22 * 60 + 30).is_none());
        assert!(should_notify(&prefs, &vip_always, "alex@northwind.example", &own, &muted, &blocked, 22 * 60 + 30).is_some());
        assert!(should_notify(&prefs, &vip_daytime, "alex@northwind.example", &own, &muted, &blocked, 22 * 60 + 30).is_none());

        // Disabling allow_vips_quiet silences even VIP Always during quiet hours.
        prefs.allow_vips_quiet = false;
        assert!(should_notify(&prefs, &vip_always, "alex@northwind.example", &own, &muted, &blocked, 22 * 60 + 30).is_none());
    }

    #[test]
    fn vip_input_parses_email_and_domain() {
        let v1 = VipSender::from_input("Jordan@Brightwater.example").expect("email");
        assert_eq!(v1.address, "jordan@brightwater.example");
        assert!(v1.matches("JORDAN@brightwater.example"));

        let v2 = VipSender::from_input("@lakeside.example").expect("domain");
        assert_eq!(v2.address, "@lakeside.example");
        assert!(v2.matches("mira@lakeside.example"));
        assert!(!v2.matches("mira@other.example"));

        assert!(VipSender::from_input("notanemail").is_none());
    }
}
