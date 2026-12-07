//! The Pentelic account on this Mac: the cached `/me` (so plan limits keep working offline for
//! up to 30 days), the limit sheet's state, and the once-a-day activity ping.

use pm_cloud::Me;
use serde::{Deserialize, Serialize};

/// How long cached plan limits are trusted without reaching the cloud.
pub const OFFLINE_GRACE_SECS: i64 = 30 * 86_400;
/// Polling cadence for `/me` after returning from Upgrade or Manage subscription.
pub const BILLING_POLL_INTERVAL_SECS: f64 = 5.0;
/// Maximum duration to keep polling `/me` after returning from billing before giving up.
pub const BILLING_POLL_MAX_SECS: f64 = 120.0;
/// Ignore a stale waiting-for-focus billing mark if the user never came back within 30 minutes.
pub const BILLING_WAIT_FOCUS_MAX_SECS: i64 = 30 * 60;
/// Quietly refresh `/me` on window focus when the last live check is older than 5 minutes.
pub const FOCUS_REFRESH_STALE_SECS: i64 = 5 * 60;
/// Cooldown between automatic focus retries when the cloud is unreachable.
pub const FOCUS_RETRY_COOLDOWN_SECS: i64 = 30;
/// Background `/me` refresh base interval: 15 minutes.
pub const BACKGROUND_REFRESH_BASE_SECS: u64 = 15 * 60;
/// Jitter half-range around the 15-minute background refresh (+/- 90 s: 13.5..=16.5 min).
pub const BACKGROUND_REFRESH_JITTER_SECS: u64 = 90;

/// Keys in the store's key/value table (device-only; never synced).
pub mod keys {
    pub const ME: &str = "account.me";
    pub const LAST_PING_DAY: &str = "account.last_ping_day";
    /// Opt-in crash reports (Settings → Privacy). Off unless set to "true".
    pub const CRASH_REPORTS: &str = "pref.crash_reports";
    /// "Approve new devices from this Mac" (Settings -> Devices). On unless set to "false".
    pub const APPROVE_DEVICES: &str = "pref.approve_devices";
    /// Theme preference (Settings > Appearance): "dark", "light" or "system".
    pub const APPEARANCE: &str = "pref.appearance";
    /// Message list density: "standard" or "compact".
    pub const DENSITY: &str = "pref.density";
    /// Message list snippet previews: "true" or "false".
    pub const PREVIEW: &str = "pref.preview";
    /// Collapsed 56 pt icon rail: "true" or "false".
    pub const SIDEBAR_COLLAPSED: &str = "pref.sidebar_collapsed";
    /// Cross-account merged conversations mode: "true" or "false".
    pub const MERGED_CONVERSATIONS: &str = "pref.merged_conversations";
    /// Local recent searches (device-only, never synced to the vault).
    pub const RECENT_SEARCHES: &str = "pref.recent_searches";
    /// Undo-send delay in seconds: 0 (Off), 5, 10 (default), 20, or 30. Exposed in Settings (E).
    pub const UNDO_SEND_SECS: &str = "pref.undo_send_secs";
    /// On-device AI summaries (Settings -> Privacy). On by default where available.
    pub const AI_SUMMARIES: &str = "pref.ai_summaries";
    /// Per-thread AI summary collapsed/read state (device-only, never synced).
    pub const AI_SUMMARY_PREFS: &str = "pref.ai_summary_prefs";
    /// Keep local index synced in background (Settings -> Accounts). On unless set to "false".
    pub const BACKGROUND_SYNC: &str = "pref.background_sync";
    /// Locally recorded signed-out devices from the last 30 days (Settings -> Devices).
    pub const SIGNED_OUT_DEVICES: &str = "account.signed_out_devices";
    /// Unix seconds of the last successful mail sync on this Mac (device-only; never synced).
    pub const LAST_SYNC_AT: &str = "sync.last_success_at";
}

/// `/me` as last seen, and when.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CachedMe {
    pub me: Me,
    /// Unix seconds of the last successful `/me`.
    pub at: i64,
}

impl CachedMe {
    /// Days of offline grace left at `now` (0 when it ran out).
    pub fn grace_days_left(&self, now: i64) -> i64 {
        ((self.at + OFFLINE_GRACE_SECS - now).max(0) + 86_399) / 86_400
    }

    pub fn days_offline(&self, now: i64) -> i64 {
        ((now - self.at).max(0)) / 86_400
    }

    /// Whether the cached plan still counts.
    pub fn usable(&self, now: i64) -> bool {
        now - self.at <= OFFLINE_GRACE_SECS
    }
}

/// Which plan limit a sheet is about (canvas "Account · 07 Plan limit sheet").
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Limit {
    /// Adding a mailbox past the plan's count; `adding` is the address being added.
    Mailboxes { used: u32, limit: u32, adding: Option<String> },
    /// Signing in on one device too many (`403 device_limit`).
    Devices { limit: u32 },
    /// Installing a provider rule past the plan's count.
    Rules { used: u32, limit: u32 },
    /// A Plus feature (send later, follow-ups, templates, smart folders, cross-account rules).
    Feature { name: &'static str, blurb: &'static str },
}

impl Limit {
    pub fn eyebrow(&self) -> &'static str {
        match self {
            Self::Mailboxes { .. } => "Add mailbox",
            Self::Devices { .. } => "Sign in",
            Self::Rules { .. } => "New rule",
            Self::Feature { .. } => "Penmail Plus",
        }
    }

    pub fn title(&self) -> String {
        match self {
            Self::Mailboxes { limit, .. } => format!("Free includes {limit} mailboxes"),
            Self::Devices { limit } => format!("Free includes {limit} devices"),
            Self::Rules { limit, .. } => format!("Free includes {limit} provider rules"),
            Self::Feature { name, .. } => format!("{name} is part of Plus"),
        }
    }

    pub fn body(&self) -> String {
        match self {
            Self::Mailboxes { used, adding: Some(a), .. } => format!("You have {used} connected. To add {a}, remove one or move to Plus."),
            Self::Mailboxes { used, .. } => format!("You have {used} connected. To add another, remove one or move to Plus."),
            Self::Devices { limit } => format!(
                "Your account is signed in on {limit} devices already. Sign one out at pentelic.ai/account, or move to Plus, then sign in again."
            ),
            Self::Rules { used, .. } => {
                format!(
                    "You have {used} rules running at your providers. To add another, turn one off or move to Plus. Rules that run on your Macs don't count."
                )
            }
            Self::Feature { blurb, .. } => (*blurb).to_owned(),
        }
    }

    /// (label, "n of m", fill 0..1) for the meter, when there is one.
    pub fn meter(&self) -> Option<(&'static str, String, f32)> {
        match self {
            Self::Mailboxes { used, limit, .. } => Some(("Mailboxes", format!("{used} of {limit}"), frac(*used, *limit))),
            Self::Devices { limit } => Some(("Devices", format!("{limit} of {limit}"), 1.0)),
            Self::Rules { used, limit } => Some(("Provider rules", format!("{used} of {limit}"), frac(*used, *limit))),
            Self::Feature { .. } => None,
        }
    }

    /// Whether this limit sheet still blocks the action under `me`.
    pub fn is_still_blocking(&self, me: &Me, current_mailboxes: u32, current_provider_rules: u32) -> bool {
        match self {
            Self::Feature { .. } => !me.is_plus(),
            Self::Mailboxes { used, .. } => me.plan_limits.mailboxes.is_some_and(|l| (*used).max(current_mailboxes) >= l),
            Self::Devices { .. } => me.plan_limits.devices.is_some_and(|l| me.devices_used >= l),
            Self::Rules { used, .. } => me.plan_limits.provider_rules.is_some_and(|l| (*used).max(current_provider_rules) >= l),
        }
    }
}

fn frac(a: u32, b: u32) -> f32 {
    if b == 0 { 1.0 } else { (a as f32 / b as f32).min(1.0) }
}

/// The Plus features gated in this build, for the calm upsell. Only send later is built so far;
/// the rest get their gate when they arrive.
pub mod features {
    pub const SEND_LATER: (&str, &str) = (
        "Send later",
        "Schedule a message for the right moment. Penmail Plus adds send later, follow-up reminders, templates and smart folders across your mailboxes.",
    );
    pub const FOLLOW_UPS: (&str, &str) = (
        "Follow-up reminders",
        "Remind yourself if nobody replies in a few days and resurface the thread unread. Penmail Plus adds follow-up reminders, send later, templates and smart folders.",
    );
    pub const SAVED_SEARCHES: (&str, &str) = (
        "Saved searches",
        "Pin complex queries and smart folders across every mailbox, synced privately in your encrypted vault with Penmail Plus.",
    );
    pub const TEMPLATES: (&str, &str) = (
        "Templates and snippets",
        "Insert reusable responses with ; shortcuts and auto-filled recipient variables. Penmail Plus adds templates, send later, follow-up reminders and smart folders across your mailboxes.",
    );
    pub const APPLY_RULES: (&str, &str) = (
        "Apply rules to existing mail",
        "Run your rules retroactively over messages already in your inboxes, with full undo. Penmail Plus adds retroactive rules, cross-account rules, send later and templates.",
    );
    pub const APP_ICONS: (&str, &str) = (
        "Alternate app icons",
        "Choose Light paper or Pixel for your Dock icon. Penmail Plus adds extra themes and app icons, unlimited mailboxes, send later and templates.",
    );
}

/// Today's date (UTC) as `YYYY-MM-DD`, for the once-a-day ping.
pub fn day(now: i64) -> String {
    time::OffsetDateTime::from_unix_timestamp(now).map(|t| t.date().to_string()).unwrap_or_default()
}

/// Computes a jittered background `/me` refresh delay in seconds from an entropy seed
/// (15 min +/- 90 s, i.e. 810..=990 s).
pub fn background_refresh_delay_secs(seed: u64) -> u64 {
    let span = BACKGROUND_REFRESH_JITTER_SECS * 2 + 1;
    BACKGROUND_REFRESH_BASE_SECS - BACKGROUND_REFRESH_JITTER_SECS + (seed % span)
}

fn short_month(m: time::Month) -> &'static str {
    match m {
        time::Month::January => "Jan",
        time::Month::February => "Feb",
        time::Month::March => "Mar",
        time::Month::April => "Apr",
        time::Month::May => "May",
        time::Month::June => "Jun",
        time::Month::July => "Jul",
        time::Month::August => "Aug",
        time::Month::September => "Sep",
        time::Month::October => "Oct",
        time::Month::November => "Nov",
        time::Month::December => "Dec",
    }
}

/// Formats a cached `/me` timestamp as `HH:MM` when today, else `Dec 4, HH:MM`.
pub fn format_cached_time(ts: i64, now: i64, offset: time::UtcOffset) -> Option<String> {
    let t = time::OffsetDateTime::from_unix_timestamp(ts).ok()?.to_offset(offset);
    let n = time::OffsetDateTime::from_unix_timestamp(now).ok()?.to_offset(offset);
    if t.date() == n.date() {
        Some(format!("{:02}:{:02}", t.hour(), t.minute()))
    } else {
        Some(format!("{} {}, {:02}:{:02}", short_month(t.month()), t.day(), t.hour(), t.minute()))
    }
}

/// Inline offline reason shown in Settings -> Account and Settings -> Plan when `/me` cannot be
/// reached.
pub fn offline_plan_error(cached_at: Option<i64>, now: i64, offset: time::UtcOffset) -> String {
    match cached_at.and_then(|ts| format_cached_time(ts, now, offset)) {
        Some(when) => format!("Couldn't reach pentelic.ai. Using your plan from {when}."),
        None => "Couldn't reach pentelic.ai. Using your saved plan.".into(),
    }
}

/// How a `/me` refresh was initiated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefreshTrigger {
    /// Manual Refresh button or "Refresh account & plan" command palette action.
    Manual,
    /// Focus return after Upgrade / Manage subscription, billing poll, or `penmail://billing/refresh`.
    Billing,
    /// Quiet refresh when window regains focus and `/me` is older than 5 minutes.
    Focus,
    /// Periodic background refresh (15 min + jitter).
    Background,
}

/// Active browser billing flow waiting for a plan change.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BillingPending {
    /// User clicked Upgrade or Manage subscription; waiting to return to Penmail.
    WaitingForFocus { marked_at: i64 },
    /// Penmail regained focus (or received `penmail://billing/refresh`); polling `/me` every 5 s
    /// for up to 2 minutes until the plan changes.
    Polling { started_at: f64, next_poll_at: f64 },
}

/// Result of a `/v1/me` fetch delivered back to `AppState`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MeRefreshOutcome {
    Ok(Me),
    Offline { cached: Option<CachedMe> },
    SignedOut,
}

/// Live plan and account refresh state (Settings -> Account, Settings -> Plan, focus/billing polling).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlanRefreshState {
    /// True while a `/me` fetch is currently in flight.
    pub fetching: bool,
    /// Why the in-flight fetch was started (only `Manual` and `Billing` spin the Refresh icon).
    pub in_flight_trigger: Option<RefreshTrigger>,
    /// Monotonic sequence number for deduplicating and tracking `/me` fetches.
    pub seq: u64,
    /// Pending browser checkout / customer portal trip.
    pub billing_pending: Option<BillingPending>,
    /// Unix seconds of the last successful live `/me` response.
    pub last_live_check_at: Option<i64>,
    /// Unix seconds of the last `/me` attempt (guards focus retries while offline).
    pub last_attempt_at: Option<i64>,
    /// Unix seconds of the cached `/me` currently shown (for offline error timestamping).
    pub cached_at: Option<i64>,
    /// Unix seconds when a user-visible check succeeded (drives "Checked just now").
    pub checked_note_at: Option<i64>,
    /// Inline offline error shown under the Plan header when pentelic.ai cannot be reached.
    pub error: Option<String>,
    /// Last refresh request dispatched by UI/state (consumed by tests; worker runs directly in app).
    pub pending_request: Option<(u64, RefreshTrigger)>,
    /// Optional local timezone offset override for deterministic formatting in tests and scenes.
    pub tz_offset: Option<time::UtcOffset>,
}

impl PlanRefreshState {
    /// Whether the Refresh icon in Settings -> Account / Plan should spin right now.
    pub fn is_spinning(&self) -> bool {
        self.fetching && matches!(self.in_flight_trigger, Some(RefreshTrigger::Manual | RefreshTrigger::Billing))
    }

    /// Whether a billing checkout / portal refresh cycle is currently pending.
    #[cfg(test)]
    pub fn is_billing_pending(&self) -> bool {
        self.billing_pending.is_some()
    }

    /// Marks the app as waiting for the user to return from pentelic.ai billing.
    pub fn mark_billing_pending(&mut self, now_unix: i64) {
        self.billing_pending = Some(BillingPending::WaitingForFocus { marked_at: now_unix });
    }

    /// True when `/me` is older than 5 minutes (or has never been live-checked) and we haven't
    /// just attempted a check within the offline retry cooldown.
    pub fn is_stale_for_focus(&self, now_unix: i64) -> bool {
        if self.last_attempt_at.is_some_and(|a| now_unix - a < FOCUS_RETRY_COOLDOWN_SECS) {
            return false;
        }
        match self.last_live_check_at {
            Some(at) => now_unix - at > FOCUS_REFRESH_STALE_SECS,
            None => true,
        }
    }

    /// Muted status label shown next to the Refresh button after a check completes.
    pub fn checked_label(&self, now_unix: i64) -> Option<String> {
        if self.is_spinning() || self.error.is_some() {
            return None;
        }
        let at = self.checked_note_at?;
        let age = (now_unix - at).max(0);
        if age < 60 {
            Some("Checked just now".into())
        } else if age < 5 * 60 {
            Some(format!("Checked {} min ago", age / 60))
        } else {
            None
        }
    }

    /// Effective UTC offset for formatting the cached plan timestamp.
    pub fn effective_offset(&self) -> time::UtcOffset {
        self.tz_offset.unwrap_or_else(|| time::UtcOffset::current_local_offset().unwrap_or(time::UtcOffset::UTC))
    }

    /// Consumes the pending refresh request queued by UI/state (for deterministic tests).
    #[cfg(test)]
    pub fn take_pending_request(&mut self) -> Option<(u64, RefreshTrigger)> {
        self.pending_request.take()
    }

    /// Configures the refreshing visual state for the `settings-account-refreshing` headless scene.
    pub fn set_refreshing_for_scene(&mut self) {
        self.fetching = true;
        self.in_flight_trigger = Some(RefreshTrigger::Manual);
        self.error = None;
        self.checked_note_at = None;
    }

    /// Clears in-flight state if the cloud reports the device was signed out.
    pub fn finish_signed_out(&mut self, seq: u64) {
        if self.seq == seq || seq == 0 {
            self.fetching = false;
            self.in_flight_trigger = None;
        }
        self.billing_pending = None;
        self.pending_request = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn me() -> Me {
        serde_json::from_value(serde_json::json!({
            "user": {"id": "u1", "email": "alex@lakeside.example", "name": "Alex Rivera"},
            "plan": "free", "plan_limits": {"devices": 2, "mailboxes": 3, "provider_rules": 10},
            "founder": false, "devices_used": 2
        }))
        .unwrap_or_else(|e| panic!("{e}"))
    }

    fn me_plus() -> Me {
        serde_json::from_value(serde_json::json!({
            "user": {"id": "u1", "email": "alex@lakeside.example", "name": "Alex Rivera"},
            "plan": "plus", "plan_limits": {"devices": null, "mailboxes": null, "provider_rules": null},
            "founder": false, "devices_used": 2
        }))
        .unwrap_or_else(|e| panic!("{e}"))
    }

    #[test]
    fn grace_counts_down_from_the_last_contact() {
        let c = CachedMe { me: me(), at: 1_000_000 };
        assert!(c.usable(1_000_000 + 29 * 86_400));
        assert_eq!(c.days_offline(1_000_000 + 9 * 86_400 + 5), 9);
        assert_eq!(c.grace_days_left(1_000_000 + 9 * 86_400), 21);
        assert!(!c.usable(1_000_000 + 31 * 86_400));
        assert_eq!(c.grace_days_left(1_000_000 + 31 * 86_400), 0);
    }

    #[test]
    fn sheet_copy_matches_the_canvas() {
        let l = Limit::Mailboxes { used: 3, limit: 3, adding: Some("support@fernhill.example".into()) };
        assert_eq!(l.title(), "Free includes 3 mailboxes");
        assert_eq!(l.body(), "You have 3 connected. To add support@fernhill.example, remove one or move to Plus.");
        assert_eq!(l.meter(), Some(("Mailboxes", "3 of 3".into(), 1.0)));
        assert_eq!(Limit::Devices { limit: 2 }.title(), "Free includes 2 devices");
        assert_eq!(day(1_796_395_260), "2026-12-04");
    }

    #[test]
    fn background_refresh_delay_stays_within_15m_jitter_window() {
        for seed in 0..500 {
            let d = background_refresh_delay_secs(seed);
            assert!((810..=990).contains(&d), "delay {d} out of 15m +/- 90s range");
        }
        assert_eq!(background_refresh_delay_secs(0), 810);
        assert_eq!(background_refresh_delay_secs(90), 900);
        assert_eq!(background_refresh_delay_secs(180), 990);
    }

    #[test]
    fn offline_plan_error_formats_same_day_time_and_fallback() {
        let utc = time::UtcOffset::UTC;
        // 2026-12-04 10:42:00 UTC
        let at = 1_796_380_920;
        let now = at + 600;
        assert_eq!(offline_plan_error(Some(at), now, utc), "Couldn't reach pentelic.ai. Using your plan from 10:42.");
        assert_eq!(offline_plan_error(Some(at), at + 2 * 86_400, utc), "Couldn't reach pentelic.ai. Using your plan from Dec 4, 10:42.");
        assert_eq!(offline_plan_error(None, now, utc), "Couldn't reach pentelic.ai. Using your saved plan.");
    }

    #[test]
    fn limit_blocking_clears_when_upgraded_to_plus() {
        let free = me();
        let plus = me_plus();
        let mb = Limit::Mailboxes { used: 3, limit: 3, adding: None };
        let dev = Limit::Devices { limit: 2 };
        let rules = Limit::Rules { used: 10, limit: 10 };
        let feat = Limit::Feature { name: "Send later", blurb: "Schedule sends." };
        assert!(mb.is_still_blocking(&free, 3, 0));
        assert!(dev.is_still_blocking(&free, 3, 0));
        assert!(rules.is_still_blocking(&free, 3, 10));
        assert!(feat.is_still_blocking(&free, 3, 0));
        assert!(!mb.is_still_blocking(&plus, 3, 0));
        assert!(!dev.is_still_blocking(&plus, 3, 0));
        assert!(!rules.is_still_blocking(&plus, 3, 10));
        assert!(!feat.is_still_blocking(&plus, 3, 0));
    }
}
