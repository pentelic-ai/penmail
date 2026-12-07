//! The Pentelic account on this Mac: the cached `/me` (so plan limits keep working offline for
//! up to 30 days), the limit sheet's state, and the once-a-day activity ping.

use pm_cloud::Me;
use serde::{Deserialize, Serialize};

/// How long cached plan limits are trusted without reaching the cloud.
pub const OFFLINE_GRACE_SECS: i64 = 30 * 86_400;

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
}
