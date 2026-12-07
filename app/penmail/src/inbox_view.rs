//! Package A inbox state types and pure helpers: density/preview prefs, grouping, snooze buckets,
//! folder tree builder, morning briefing calculator, bulk selection ranges, and follow-up display.

#![allow(dead_code)]

use std::collections::{HashMap, HashSet};

use pm_core::{Account, AccountId, Mailbox, MailboxId, MailboxRole, MessageId};
use pm_store::{FollowUp, ListItem, MergedConversation, SmartView, ThreadMessage, matches_smart_view};
use time::{OffsetDateTime, UtcOffset};

/// Row density preference (persisted in `kv` as `pref.density`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Density {
    #[default]
    Standard,
    Compact,
}

impl Density {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::Compact => "compact",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "compact" => Self::Compact,
            _ => Self::Standard,
        }
    }

    pub const fn toggle(self) -> Self {
        match self {
            Self::Standard => Self::Compact,
            Self::Compact => Self::Standard,
        }
    }
}

/// Grouping mode for message lists (especially Needs reply: By account vs By date).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum GroupBy {
    #[default]
    Date,
    Account,
}

/// Chip filter inside the Snoozed & Scheduled view (`inbox-05`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SnoozeFilter {
    #[default]
    All,
    Next72h,
    ScheduledSend,
}

/// Tone for an inline row / header tag (`InbTag`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RowTagTone {
    Default,
    Accent,
    Warning,
    Success,
    Account(u8),
}

/// Inline tag displayed on a message row or reader header.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct RowTag {
    pub label: String,
    pub tone: RowTagTone,
    pub dot: bool,
}

impl RowTag {
    pub fn new(label: impl Into<String>, tone: RowTagTone, dot: bool) -> Self {
        Self { label: label.into(), tone, dot }
    }
}

/// Hovered item in the 56 pt collapsed sidebar rail (`inbox-08`), for rendering its tooltip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RailHover {
    pub key: String,
    pub label: String,
    pub provider: Option<String>,
    pub unread: Option<u32>,
    pub dot_hue: Option<u8>,
    pub shortcut: Option<String>,
    /// Approximate vertical offset inside the rail (in pt from window top) for fallback positioning.
    pub y_hint: u32,
}

/// One node in an account's expanded sidebar folder tree (`inbox-07`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeNode {
    pub mailbox: Mailbox,
    pub indent: u8,
    pub tag_hue: Option<u8>,
    pub draggable: bool,
}

/// Builds the ordered, indented folder tree for one account from its stored mailboxes and optional
/// custom order (`pref.folder_order.<account>`).
pub fn build_account_tree(account: &Account, mailboxes: &[Mailbox], custom_order: &[MailboxId]) -> Vec<TreeNode> {
    let mut owned: Vec<&Mailbox> = mailboxes
        .iter()
        .filter(|m| {
            m.account == account.id
                && !matches!(
                    m.role,
                    MailboxRole::Sent
                        | MailboxRole::Drafts
                        | MailboxRole::Trash
                        | MailboxRole::Junk
                        | MailboxRole::All
                        | MailboxRole::Flagged
                )
        })
        .collect();

    if !custom_order.is_empty() {
        let pos: HashMap<&MailboxId, usize> = custom_order.iter().enumerate().map(|(i, id)| (id, i)).collect();
        owned.sort_by_key(|m| (pos.get(&m.id).copied().unwrap_or(usize::MAX), m.remote_name.clone()));
    } else {
        owned.sort_by_key(|m| {
            let role_rank = match m.role {
                MailboxRole::Inbox => 0,
                MailboxRole::Other => 1,
                MailboxRole::Archive => 2,
                _ => 3,
            };
            (role_rank, m.remote_name.clone())
        });
    }

    let mut nodes = Vec::with_capacity(owned.len());
    for mb in owned {
        let depth = mb.remote_name.matches('/').count().min(2) as u8;
        let indent = 1 + depth;
        // Top-level user folders can be reordered by dragging; Inbox stays pinned unless explicitly dragged.
        let draggable = mb.role == MailboxRole::Other && depth == 0;
        let tag_hue = if mb.role == MailboxRole::Other && depth == 0 {
            let lc = mb.name.to_ascii_lowercase();
            if lc.contains("billing") {
                Some(1)
            } else if lc.contains("deploy") || lc.contains("alert") {
                Some(5)
            } else if lc.contains("client") {
                Some(account.color)
            } else {
                None
            }
        } else {
            None
        };
        nodes.push(TreeNode { mailbox: mb.clone(), indent, tag_hue, draggable });
    }
    nodes
}

/// One bar inside the Morning Briefing card's 2x3 account activity grid (`inbox-09`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BriefingBar {
    pub account: AccountId,
    pub label: String,
    pub color: u8,
    pub count: u32,
    pub warn: bool,
}

/// Deterministic Morning Briefing summary computed from accounts and inbox items (NO AI).
/// Leaves `ai_summary` as an explicit slot for Package I's on-device FoundationModels card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BriefingSummary {
    pub date_label: String,
    pub greeting: String,
    pub total_new: u32,
    pub active_mailboxes: usize,
    pub needs_reply: u32,
    pub deploy_alerts: u32,
    pub bars: Vec<BriefingBar>,
    pub quiet_count: usize,
    pub quiet_names: Vec<String>,
    /// Slot reserved for Package I's Apple FoundationModels summary (None unless I populates it).
    pub ai_summary: Option<String>,
}

/// Computes the deterministic Morning Briefing digest from current inbox state.
#[allow(clippy::too_many_arguments)]
pub fn compute_briefing(
    first_name: &str,
    accounts: &[Account],
    items: &[ListItem],
    account_unreads: &HashMap<AccountId, u32>,
    needs_reply: u32,
    deploy_alerts_override: Option<u32>,
    now: i64,
    offset: UtcOffset,
    ai_summary: Option<String>,
) -> BriefingSummary {
    let own: Vec<String> = accounts.iter().map(|a| a.email.clone()).collect();
    let mut counts: HashMap<AccountId, u32> = HashMap::new();
    let mut warn_accounts: HashSet<AccountId> = HashSet::new();
    let mut alert_count = 0u32;

    for it in items {
        let is_alert = matches_smart_view(SmartView::DeploysAlerts, it, &own);
        if is_alert && it.meta.unread() {
            alert_count += 1;
            warn_accounts.insert(it.meta.account.clone());
        }
        if it.meta.unread() {
            *counts.entry(it.meta.account.clone()).or_default() += 1;
        }
    }
    // Prefer authoritative per-account unread counts when present.
    for a in accounts {
        if let Some(&n) = account_unreads.get(&a.id) {
            counts.insert(a.id.clone(), n);
        }
        if a.email.to_ascii_lowercase().starts_with("alerts@") && counts.get(&a.id).copied().unwrap_or(0) > 0 {
            warn_accounts.insert(a.id.clone());
        }
    }

    let mut active: Vec<BriefingBar> = Vec::new();
    let mut quiet_names: Vec<String> = Vec::new();
    let mut total_new = 0u32;
    for a in accounts {
        let c = counts.get(&a.id).copied().unwrap_or(0);
        if c > 0 {
            total_new += c;
            active.push(BriefingBar {
                account: a.id.clone(),
                label: short_account_name(a),
                color: a.color,
                count: c,
                warn: warn_accounts.contains(&a.id),
            });
        } else {
            quiet_names.push(short_quiet_name(a));
        }
    }
    active.sort_by_key(|b| std::cmp::Reverse(b.count));
    let active_mailboxes = active.len();
    active.truncate(6);

    let date_label = OffsetDateTime::from_unix_timestamp(now)
        .map(|t| {
            let t = t.to_offset(offset);
            format!("{} {} {}", &t.weekday().to_string()[..3], &t.month().to_string()[..3], t.day())
        })
        .unwrap_or_else(|_| "Today".into());

    let deploy_alerts = deploy_alerts_override.unwrap_or(alert_count);
    BriefingSummary {
        date_label,
        greeting: format!("Good morning, {first_name}"),
        total_new,
        active_mailboxes,
        needs_reply,
        deploy_alerts,
        bars: active,
        quiet_count: quiet_names.len(),
        quiet_names,
        ai_summary,
    }
}

fn short_account_name(a: &Account) -> String {
    let lbl = a.label();
    if let Some(short) = lbl.strip_suffix(" support") {
        return short.to_owned();
    }
    if let Some(short) = lbl.strip_suffix(".example")
        && short.contains('@')
    {
        return short.to_owned();
    }
    lbl.to_owned()
}

fn short_quiet_name(a: &Account) -> String {
    let lbl = a.label();
    if lbl.eq_ignore_ascii_case("icloud") {
        return "iCloud".into();
    }
    if let Some((local, _)) = a.email.split_once('@') {
        return format!("{local}@");
    }
    lbl.to_owned()
}

/// Return-date group header for the Snoozed & Scheduled list (`inbox-05`):
/// e.g. `"Today · Fri Dec 4"`, `"Tomorrow · Sat Dec 5"`, `"Monday · Dec 7"`, `"Next week · Thu Dec 10"`.
pub fn snooze_group_header(until: i64, now: i64, offset: UtcOffset) -> String {
    let (Ok(t), Ok(n)) = (OffsetDateTime::from_unix_timestamp(until), OffsetDateTime::from_unix_timestamp(now)) else {
        return "Later".into();
    };
    let (t, n) = (t.to_offset(offset), n.to_offset(offset));
    let days = (t.date() - n.date()).whole_days();
    let wd_short = &t.weekday().to_string()[..3];
    let wd_full = t.weekday().to_string();
    let mon = &t.month().to_string()[..3];
    let day = t.day();
    if days <= 0 {
        format!("Today · {wd_short} {mon} {day}")
    } else if days == 1 {
        format!("Tomorrow · {wd_short} {mon} {day}")
    } else if days <= 4 {
        format!("{wd_full} · {mon} {day}")
    } else {
        format!("Next week · {wd_short} {mon} {day}")
    }
}

/// Short pill label for a snoozed row (`"Returns Mon 9:00"` or `"Returns Sat 9:00"`).
pub fn snooze_return_pill(until: i64, now: i64, offset: UtcOffset) -> String {
    let (Ok(t), Ok(n)) = (OffsetDateTime::from_unix_timestamp(until), OffsetDateTime::from_unix_timestamp(now)) else {
        return "Snoozed".into();
    };
    let (t, n) = (t.to_offset(offset), n.to_offset(offset));
    let day = if t.date() == n.date() { "Today".to_owned() } else { t.weekday().to_string()[..3].to_owned() };
    format!("Returns {day} {}:{:02}", t.hour(), t.minute())
}

/// Detailed banner timestamp for the reader pane (`"Mon Dec 7 · 9:00"`).
pub fn snooze_banner_when(until: i64, offset: UtcOffset) -> String {
    let Ok(t) = OffsetDateTime::from_unix_timestamp(until) else {
        return String::new();
    };
    let t = t.to_offset(offset);
    format!("{} {} {} · {}:{:02}", &t.weekday().to_string()[..3], &t.month().to_string()[..3], t.day(), t.hour(), t.minute())
}

/// Short pill label for a follow-up reminder row.
pub fn follow_up_pill(f: &FollowUp, now: i64, offset: UtcOffset) -> String {
    if f.triggered || f.remind_at <= now {
        let days = ((now - f.sent_at).max(86_400)) / 86_400;
        format!("No reply · {days}d")
    } else {
        let Ok(t) = OffsetDateTime::from_unix_timestamp(f.remind_at) else {
            return "Waiting".into();
        };
        let t = t.to_offset(offset);
        format!("Reminds {} {}:{:02}", &t.weekday().to_string()[..3], t.hour(), t.minute())
    }
}

/// Computes the visual range-border role for a bulk-selected row at visual position `vis_pos`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BulkRangePos {
    None,
    Single,
    Start,
    Mid,
    End,
}

pub fn bulk_range_pos(
    vis_pos: usize,
    checked: bool,
    range: Option<(usize, usize)>,
    prev_checked: bool,
    next_checked: bool,
) -> BulkRangePos {
    if !checked {
        return BulkRangePos::None;
    }
    if let Some((lo, hi)) = range
        && vis_pos >= lo
        && vis_pos <= hi
    {
        return match (vis_pos == lo, vis_pos == hi) {
            (true, true) => BulkRangePos::Single,
            (true, false) => BulkRangePos::Start,
            (false, false) => BulkRangePos::Mid,
            (false, true) => BulkRangePos::End,
        };
    }
    match (prev_checked, next_checked) {
        (false, false) => BulkRangePos::Single,
        (false, true) => BulkRangePos::Start,
        (true, true) => BulkRangePos::Mid,
        (true, false) => BulkRangePos::End,
    }
}

/// Groups all Package A inbox view state so `AppState` stays clean and merge-friendly.
#[derive(Clone, Debug, Default)]
pub struct InboxExtra {
    pub needs_reply_only: bool,
    pub merged_only: bool,
    pub account_filter: Vec<AccountId>,
    pub density: Density,
    pub show_preview: bool,
    pub group_by: GroupBy,
    pub merged_mode: bool,
    pub snooze_filter: SnoozeFilter,
    pub folder_subfilter: Option<String>,
    pub sidebar_collapsed: bool,
    pub smart_views_collapsed: bool,
    pub rail_hover: Option<RailHover>,
    /// Static scene hook: holds a single control's tooltip open for `--snap` captures.
    pub forced_tooltip: Option<&'static str>,
    pub needs_reply_count: u32,
    pub snoozed_count: u32,
    pub starred_count: u32,
    pub drafts_count: u32,
    pub account_unreads: HashMap<AccountId, u32>,
    pub smart_counts: HashMap<SmartView, u32>,
    pub mailboxes: Vec<Mailbox>,
    pub expanded_accounts: HashSet<AccountId>,
    pub folder_orders: HashMap<AccountId, Vec<MailboxId>>,
    pub dragging_folder: Option<(AccountId, MailboxId)>,
    pub drop_before_folder: Option<(AccountId, usize)>,
    pub hover_tree_folder: Option<MailboxId>,
    pub dragging_message: Option<MessageId>,
    pub drop_target_folder: Option<MailboxId>,
    pub bulk_mode: bool,
    pub bulk_selected: Vec<MessageId>,
    pub bulk_anchor: Option<usize>,
    pub bulk_range: Option<(usize, usize)>,
    pub bulk_range_note: Option<String>,
    pub snoozed_until: HashMap<MessageId, i64>,
    pub scheduled_drafts: Vec<pm_core::Draft>,
    pub snooze_anchor: Option<String>,
    pub snooze_custom_open: bool,
    pub snooze_custom_date: rune::TextEdit,
    pub snooze_custom_time: rune::TextEdit,
    pub merged_info: HashMap<MessageId, MergedConversation>,
    pub merged_timeline: Vec<ThreadMessage>,
    pub merged_reply_account: Option<AccountId>,
    pub row_tags: HashMap<MessageId, Vec<RowTag>>,
    pub show_briefing: bool,
    pub briefing_dismissed: bool,
    /// Slot reserved for Package I's Apple FoundationModels morning summary.
    pub briefing_ai_slot: Option<String>,
    pub follow_ups: Vec<FollowUp>,
    /// Selected follow-up id when viewing the Follow-ups smart view.
    pub selected_follow_up: Option<String>,
}

impl InboxExtra {
    pub fn new() -> Self {
        Self {
            show_preview: true,
            snooze_custom_date: rune::TextEdit::new("2026-12-08"),
            snooze_custom_time: rune::TextEdit::new("09:00"),
            ..Self::default()
        }
    }

    pub fn is_checked(&self, id: &MessageId) -> bool {
        self.bulk_selected.contains(id)
    }

    pub fn clear_bulk(&mut self) {
        self.bulk_selected.clear();
        self.bulk_anchor = None;
        self.bulk_range = None;
        self.bulk_range_note = None;
        self.bulk_mode = false;
    }

    pub fn active_follow_up_count(&self) -> u32 {
        self.follow_ups.len() as u32
    }
}

/// Parses a custom snooze date (`YYYY-MM-DD`) and time (`HH:MM`) in `offset` into unix seconds.
pub fn parse_custom_datetime(date_str: &str, time_str: &str, offset: UtcOffset) -> Option<i64> {
    let mut d = date_str.trim().split('-');
    let y: i32 = d.next()?.parse().ok()?;
    let m: u8 = d.next()?.parse().ok()?;
    let day: u8 = d.next()?.parse().ok()?;
    let mut t = time_str.trim().split(':');
    let h: u8 = t.next()?.parse().ok()?;
    let min: u8 = t.next()?.parse().ok()?;
    let month = time::Month::try_from(m).ok()?;
    let date = time::Date::from_calendar_date(y, month, day).ok()?;
    let tm = time::Time::from_hms(h, min, 0).ok()?;
    Some(date.with_time(tm).assume_offset(offset).unix_timestamp())
}
