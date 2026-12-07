//! The ⌘K command palette: every action by name, Go to, Accounts with ⌘1-⌘8 + unread counts,
//! fuzzy match highlights, cascading submenus (Snooze until… with natural-language time input,
//! Move to folder…), and Currently snoozed threads (`command-01`, `command-02`, `command-07`).

use pm_core::{DraftKind, MailboxRole, MessageId};
use rune::{TextEdit, Tx};

use crate::settings;
use crate::state::{AppState, Folder};

/// Which nested cascading submenu is open on the right of the palette (`command-02`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubmenuKind {
    Snooze,
    Move,
}

/// Active submenu state inside the command palette.
#[derive(Clone, Debug)]
pub struct Submenu {
    pub kind: SubmenuKind,
    pub input: TextEdit,
    pub selected: usize,
}

impl Submenu {
    pub fn new(kind: SubmenuKind) -> Self {
        Self { kind, input: TextEdit::new(""), selected: 0 }
    }

    pub const fn breadcrumb(&self) -> &'static str {
        match self.kind {
            SubmenuKind::Snooze => "Snooze",
            SubmenuKind::Move => "Move",
        }
    }

    pub const fn placeholder(&self) -> &'static str {
        match self.kind {
            SubmenuKind::Snooze => "Type a time, e.g. Mon 9am, in 3h…",
            SubmenuKind::Move => "Filter folders…",
        }
    }
}

/// What a palette row does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cmd {
    Compose,
    Answer(DraftKind),
    Archive,
    Delete,
    Star,
    ToggleRead,
    Unsnooze,
    SnoozeSettings,
    Undo,
    StartTriage,
    Unsubscribe,
    AccountHud,
    GoNeedsReply,
    Go(Folder),
    JumpAccount(usize),
    OpenSnoozed(MessageId),
    Search(String),
    AddMailbox,
    SyncAll,
    RefreshPlan,
    Shortcuts,
    ToggleTheme,
    ToggleSidebar,
    ToggleDensity,
    TogglePreview,
    ToggleMerged,
    ToggleBulk,
    OpenSettings(settings::Section),
    ToggleUnreadFilter,
    ToggleAttachmentsFilter,
    ClearFilters,
    OpenSubmenu(SubmenuKind),
    ToggleSummary,
    ToggleBriefing,
    NextThreadMessage,
    PrevThreadMessage,
    ToggleThreadMessage,
    ToggleExpandThread,
}

/// Leading glyph category for `ui/palette.rs`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowIcon {
    Reply,
    ReplyAll,
    Forward,
    Clock,
    Inbox,
    Search,
    Pen,
    Archive,
    Zap,
    Trash,
    Star,
    Mail,
    Folder,
    ArrowRight,
    RotateCcw,
    Gear,
    Plus,
    Keyboard,
    Layers,
    Filter,
    AccountDot(u8),
}

/// One row: a group heading, a title, secondary hint, optional tabular meta, shortcut keycaps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub group: &'static str,
    pub title: String,
    pub hint: String,
    pub meta: String,
    pub keys: String,
    pub icon: RowIcon,
    pub has_submenu: bool,
    pub cmd: Cmd,
}

/// One row inside the Snooze or Move cascading submenu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubRow {
    pub title: String,
    pub hint: String,
    pub meta: String,
    pub key: String,
    pub icon: SubIcon,
    pub action: SubAction,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubIcon {
    Sun,
    Sunrise,
    Calendar,
    Moon,
    Clock,
    Folder,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SubAction {
    SnoozeUntil(i64),
    SnoozeCustomHint,
    MoveTo(usize),
}

#[derive(Clone, Debug)]
pub struct Palette {
    pub input: TextEdit,
    /// Index into the visible rows.
    pub selected: usize,
    /// Optional cascading submenu opened from the selected row (`Tab` or `Enter`).
    pub submenu: Option<Submenu>,
}

impl Palette {
    pub fn new() -> Self {
        Self { input: TextEdit::new(""), selected: 0, submenu: None }
    }
}

/// Curated default palette rows when the input is empty (`command-01-palette.html`).
pub fn default_rows(s: &AppState) -> Vec<Item> {
    let mut v = Vec::new();
    if let Some(it) = s.selected_item() {
        let who = it.meta.from.as_ref().map(|f| f.display().to_owned()).unwrap_or_default();
        v.push(Item {
            group: "Suggested",
            title: format!("Reply as {}", it.account_email),
            hint: format!("{who} · {}", it.meta.subject),
            meta: String::new(),
            keys: "R".into(),
            icon: RowIcon::Reply,
            has_submenu: false,
            cmd: Cmd::Answer(DraftKind::Reply),
        });
        v.push(Item {
            group: "Suggested",
            title: "Snooze conversation…".into(),
            hint: "Pick a return time".into(),
            meta: String::new(),
            keys: "H".into(),
            icon: RowIcon::Clock,
            has_submenu: true,
            cmd: Cmd::OpenSubmenu(SubmenuKind::Snooze),
        });
    }
    let n_acc = s.accounts.len();
    v.push(Item {
        group: "Go to",
        title: "All Inboxes".into(),
        hint: format!("Unified view across {n_acc} mailbox{}", if n_acc == 1 { "" } else { "es" }),
        meta: if s.unread > 0 { s.unread.to_string() } else { String::new() },
        keys: "G I".into(),
        icon: RowIcon::Inbox,
        has_submenu: false,
        cmd: Cmd::Go(Folder::AllInboxes),
    });
    let nr = s.needs_reply_badge_count();
    v.push(Item {
        group: "Go to",
        title: "Needs reply".into(),
        hint: "Threads waiting on you".into(),
        meta: if nr > 0 { nr.to_string() } else { String::new() },
        keys: "G N".into(),
        icon: RowIcon::Reply,
        has_submenu: false,
        cmd: Cmd::GoNeedsReply,
    });
    v.push(Item {
        group: "Go to",
        title: "Search all mailboxes".into(),
        hint: "Operators, facets and local index".into(),
        meta: String::new(),
        keys: "/".into(),
        icon: RowIcon::Search,
        has_submenu: false,
        cmd: Cmd::Search(String::new()),
    });
    v.push(Item {
        group: "Actions",
        title: "Compose new message".into(),
        hint: "Start a draft from active mailbox".into(),
        meta: String::new(),
        keys: "C".into(),
        icon: RowIcon::Pen,
        has_submenu: false,
        cmd: Cmd::Compose,
    });
    v.push(Item {
        group: "Actions",
        title: "Archive conversation".into(),
        hint: "Remove thread from All Inboxes".into(),
        meta: String::new(),
        keys: "E".into(),
        icon: RowIcon::Archive,
        has_submenu: false,
        cmd: Cmd::Archive,
    });
    let triage_left = s.items.len();
    v.push(Item {
        group: "Actions",
        title: "Start keyboard triage".into(),
        hint: format!("Inbox zero sprint · {triage_left} left"),
        meta: String::new(),
        keys: "⇧T".into(),
        icon: RowIcon::Zap,
        has_submenu: false,
        cmd: Cmd::StartTriage,
    });
    // Up to 3 accounts with unread mail first (matching command-01), keeping their true ⌘1-⌘8 slot!
    let mut picks: Vec<(usize, &pm_core::Account, u32)> =
        s.accounts.iter().enumerate().map(|(idx, a)| (idx, a, s.account_unread(&a.id))).collect();
    let unread_picks: Vec<_> = picks.iter().copied().filter(|(_, _, u)| *u > 0).collect();
    let shown = if unread_picks.len() >= 3 { &unread_picks[..3] } else { &picks[..picks.len().min(3)] };
    for &(idx, a, unread) in shown {
        v.push(Item {
            group: "Accounts",
            title: a.label().to_owned(),
            hint: a.email.clone(),
            meta: if unread > 0 { format!("{unread} unread") } else { String::new() },
            keys: if idx < 8 { format!("⌘{}", idx + 1) } else { String::new() },
            icon: RowIcon::AccountDot(a.color),
            has_submenu: false,
            cmd: Cmd::JumpAccount(idx + 1),
        });
    }
    let _ = &mut picks;
    v
}

/// Every command the palette knows, for fuzzy filtering and the total command count in the footer.
pub fn commands(s: &AppState) -> Vec<Item> {
    let mut v = Vec::new();
    let mut add = |group, title: &str, hint: String, meta: String, keys: &str, icon, has_submenu, cmd| {
        v.push(Item { group, title: title.to_owned(), hint, meta, keys: keys.to_owned(), icon, has_submenu, cmd });
    };
    let snoozed_meta = if s.snoozed_items.is_empty() { String::new() } else { s.snoozed_items.len().to_string() };
    if let Some(it) = s.selected_item() {
        let who = it.meta.from.as_ref().map(|f| f.display().to_owned()).unwrap_or_default();
        add(
            "Commands",
            &format!("Reply as {}", it.account_email),
            format!("{who} · {}", it.meta.subject),
            String::new(),
            "R",
            RowIcon::Reply,
            false,
            Cmd::Answer(DraftKind::Reply),
        );
        add(
            "Commands",
            "Reply all",
            "Include every recipient on this thread".into(),
            String::new(),
            "A",
            RowIcon::ReplyAll,
            false,
            Cmd::Answer(DraftKind::ReplyAll),
        );
        add(
            "Commands",
            "Forward conversation",
            "Send this thread to someone else".into(),
            String::new(),
            "F",
            RowIcon::Forward,
            false,
            Cmd::Answer(DraftKind::Forward),
        );
        add(
            "Commands",
            "Archive conversation",
            "Remove thread from All Inboxes".into(),
            String::new(),
            "E",
            RowIcon::Archive,
            false,
            Cmd::Archive,
        );
        add(
            "Commands",
            "Snooze until…",
            "Pick a return time".into(),
            String::new(),
            "H",
            RowIcon::Clock,
            true,
            Cmd::OpenSubmenu(SubmenuKind::Snooze),
        );
        add(
            "Commands",
            "Unsnooze conversation",
            "Return thread to All Inboxes".into(),
            String::new(),
            "⇧H",
            RowIcon::RotateCcw,
            false,
            Cmd::Unsnooze,
        );
        add(
            "Commands",
            "Move to folder…",
            "File conversation into a mailbox folder".into(),
            String::new(),
            "V",
            RowIcon::Folder,
            true,
            Cmd::OpenSubmenu(SubmenuKind::Move),
        );
        add("Commands", "Move to Trash", "Send thread to Trash".into(), String::new(), "#", RowIcon::Trash, false, Cmd::Delete);
        add(
            "Commands",
            if it.meta.flags.flagged { "Unstar conversation" } else { "Star conversation" },
            "Toggle star flag".into(),
            String::new(),
            "S",
            RowIcon::Star,
            false,
            Cmd::Star,
        );
        add(
            "Commands",
            if it.meta.flags.seen { "Mark unread" } else { "Mark read" },
            "Toggle read state".into(),
            String::new(),
            "U",
            RowIcon::Mail,
            false,
            Cmd::ToggleRead,
        );
        add(
            "Commands",
            "Unsubscribe sender",
            "RFC 8058 one-click List-Unsubscribe".into(),
            String::new(),
            "⇧X",
            RowIcon::RotateCcw,
            false,
            Cmd::Unsubscribe,
        );
    }
    add(
        "Commands",
        "Go to Snoozed",
        "Open Snoozed folder".into(),
        snoozed_meta,
        "G S",
        RowIcon::ArrowRight,
        false,
        Cmd::Go(Folder::Snoozed),
    );
    add(
        "Commands",
        "Set default snooze presets",
        "Customize morning and evening slots".into(),
        String::new(),
        "⌘,",
        RowIcon::Gear,
        false,
        Cmd::SnoozeSettings,
    );
    add(
        "Commands",
        "Compose new message",
        "Start a draft from active mailbox".into(),
        String::new(),
        "C",
        RowIcon::Pen,
        false,
        Cmd::Compose,
    );
    add(
        "Commands",
        "Start keyboard triage",
        format!("Inbox zero sprint · {} left", s.items.len()),
        String::new(),
        "⇧T",
        RowIcon::Zap,
        false,
        Cmd::StartTriage,
    );
    add(
        "Commands",
        "Undo last action",
        "Revert the most recent triage or send".into(),
        String::new(),
        "Z",
        RowIcon::RotateCcw,
        false,
        Cmd::Undo,
    );
    add(
        "Commands",
        "Switch account HUD",
        "Quick-jump across connected accounts".into(),
        String::new(),
        "⌘0",
        RowIcon::Layers,
        false,
        Cmd::AccountHud,
    );
    add(
        "Commands",
        "All Inboxes",
        format!("Unified view across {} mailboxes", s.accounts.len()),
        if s.unread > 0 { s.unread.to_string() } else { String::new() },
        "G I",
        RowIcon::Inbox,
        false,
        Cmd::Go(Folder::AllInboxes),
    );
    let nr = s.needs_reply_badge_count();
    add(
        "Commands",
        "Needs reply",
        "Threads waiting on you".into(),
        if nr > 0 { nr.to_string() } else { String::new() },
        "G N",
        RowIcon::Reply,
        false,
        Cmd::GoNeedsReply,
    );
    if !s.sys.network_online || s.sys.outbox_count() > 0 {
        add(
            "Commands",
            "Go to Outbox",
            "Queued, failed and scheduled sends".into(),
            format!("{} queued", s.sys.outbox_count()),
            "G O",
            RowIcon::ArrowRight,
            false,
            Cmd::Go(Folder::Outbox),
        );
    }
    add(
        "Commands",
        "Go to Sent",
        "View sent messages".into(),
        String::new(),
        "G T",
        RowIcon::ArrowRight,
        false,
        Cmd::Go(Folder::Role(MailboxRole::Sent)),
    );
    add(
        "Commands",
        "Go to Drafts",
        "View saved drafts".into(),
        String::new(),
        "G D",
        RowIcon::ArrowRight,
        false,
        Cmd::Go(Folder::Role(MailboxRole::Drafts)),
    );
    add(
        "Commands",
        "Go to Archive",
        "View archived conversations".into(),
        String::new(),
        "G A",
        RowIcon::Archive,
        false,
        Cmd::Go(Folder::Role(MailboxRole::Archive)),
    );
    add(
        "Commands",
        "Search all mailboxes",
        "Operators, facets and local index".into(),
        String::new(),
        "/",
        RowIcon::Search,
        false,
        Cmd::Search(String::new()),
    );
    add(
        "Commands",
        "Filter unread messages",
        "Show only unread conversations".into(),
        String::new(),
        "",
        RowIcon::Filter,
        false,
        Cmd::ToggleUnreadFilter,
    );
    add(
        "Commands",
        "Filter messages with attachments",
        "Show conversations with files".into(),
        String::new(),
        "",
        RowIcon::Filter,
        false,
        Cmd::ToggleAttachmentsFilter,
    );
    add(
        "Commands",
        "Clear inbox filters",
        "Reset Unread and Attachments chips".into(),
        String::new(),
        "",
        RowIcon::Filter,
        false,
        Cmd::ClearFilters,
    );
    for (idx, a) in s.accounts.iter().enumerate() {
        let unread = s.account_unread(&a.id);
        let key_str = if idx < 8 { format!("⌘{}", idx + 1) } else { String::new() };
        add(
            "Accounts",
            a.label(),
            a.email.clone(),
            if unread > 0 { format!("{unread} unread") } else { String::new() },
            &key_str,
            RowIcon::AccountDot(a.color),
            false,
            Cmd::JumpAccount(idx + 1),
        );
    }
    add(
        "Penmail",
        "Add mailbox",
        "Connect iCloud, Fastmail, IMAP, Microsoft or Resend".into(),
        String::new(),
        "⌘⇧N",
        RowIcon::Plus,
        false,
        Cmd::AddMailbox,
    );
    add(
        "Penmail",
        "Check all accounts",
        format!("Sync {} accounts now", s.accounts.len()),
        String::new(),
        "⌘R",
        RowIcon::RotateCcw,
        false,
        Cmd::SyncAll,
    );
    add(
        "Penmail",
        "Refresh account & plan",
        "Check your Pentelic plan and limits now".into(),
        String::new(),
        "",
        RowIcon::RotateCcw,
        false,
        Cmd::RefreshPlan,
    );
    add(
        "Penmail",
        "Keyboard shortcuts",
        "Browse and filter every shortcut".into(),
        String::new(),
        "?",
        RowIcon::Keyboard,
        false,
        Cmd::Shortcuts,
    );
    add(
        "Penmail",
        "Settings: Account",
        "Manage Pentelic account and encryption".into(),
        String::new(),
        "⌘,",
        RowIcon::Gear,
        false,
        Cmd::OpenSettings(settings::Section::Account),
    );
    add(
        "Penmail",
        "Settings: Devices",
        "View signed-in Macs and approvals".into(),
        String::new(),
        "",
        RowIcon::Gear,
        false,
        Cmd::OpenSettings(settings::Section::Devices),
    );
    add(
        "Penmail",
        "Settings: Rules",
        "Configure server and cross-account rules".into(),
        String::new(),
        "",
        RowIcon::Gear,
        false,
        Cmd::OpenSettings(settings::Section::Rules),
    );
    add(
        "Penmail",
        "Settings: Privacy",
        "Crash reports and local-first privacy".into(),
        String::new(),
        "",
        RowIcon::Gear,
        false,
        Cmd::OpenSettings(settings::Section::Privacy),
    );
    add(
        "Penmail",
        "Settings: Plan & billing",
        "Free tier and Penmail Plus".into(),
        String::new(),
        "",
        RowIcon::Gear,
        false,
        Cmd::OpenSettings(settings::Section::Plan),
    );
    add(
        "Commands",
        "Go to Starred",
        "Flagged messages across mailboxes".into(),
        String::new(),
        "G L",
        RowIcon::Star,
        false,
        Cmd::Go(Folder::Starred),
    );
    add(
        "Commands",
        "Go to Follow-ups",
        "Pending no-reply reminders".into(),
        String::new(),
        "G F",
        RowIcon::Clock,
        false,
        Cmd::Go(Folder::SmartView(pm_store::SmartView::FollowUps)),
    );
    for (title, sv) in [
        ("Smart view: Customers", pm_store::SmartView::Customers),
        ("Smart view: Receipts", pm_store::SmartView::Receipts),
        ("Smart view: Deploys & alerts", pm_store::SmartView::DeploysAlerts),
    ] {
        add(
            "Commands",
            title,
            "Cross-account smart view".into(),
            String::new(),
            "",
            RowIcon::Layers,
            false,
            Cmd::Go(Folder::SmartView(sv)),
        );
    }
    add(
        "View",
        if s.inbox.sidebar_collapsed { "Expand sidebar" } else { "Collapse sidebar" },
        "Switch between full sidebar and 56 pt icon rail".into(),
        String::new(),
        "⌘\\",
        RowIcon::Layers,
        false,
        Cmd::ToggleSidebar,
    );
    add(
        "View",
        if s.inbox.density == crate::inbox_view::Density::Compact { "Standard list density" } else { "Compact list density" },
        "Toggle single-line compact rows".into(),
        String::new(),
        "V",
        RowIcon::Filter,
        false,
        Cmd::ToggleDensity,
    );
    add(
        "View",
        if s.inbox.show_preview { "Hide message previews" } else { "Show message previews" },
        "Show or hide 2-line snippets in the list".into(),
        String::new(),
        "",
        RowIcon::Filter,
        false,
        Cmd::TogglePreview,
    );
    add(
        "View",
        if s.inbox.merged_mode { "Show separate messages" } else { "Merge cross-mailbox conversations" },
        "Combine related threads across accounts".into(),
        String::new(),
        "G M",
        RowIcon::Layers,
        false,
        Cmd::ToggleMerged,
    );
    add(
        "View",
        "Bulk select conversations",
        "Multi-select rows for batch actions".into(),
        String::new(),
        "X",
        RowIcon::Mail,
        false,
        Cmd::ToggleBulk,
    );
    add(
        "Penmail",
        if s.is_dark() { "Switch to light theme" } else { "Switch to dark theme" },
        "Dark / Light appearance".into(),
        String::new(),
        "⌘⇧L",
        RowIcon::Gear,
        false,
        Cmd::ToggleTheme,
    );
    if s.ai.active() {
        add(
            "View",
            if s.ai.summary_open { "Hide on-device summary" } else { "Show on-device summary" },
            "Generated on this Mac".into(),
            String::new(),
            "⇧S",
            RowIcon::Layers,
            false,
            Cmd::ToggleSummary,
        );
    }
    let briefing_on = s.inbox.show_briefing && !s.inbox.briefing_dismissed;
    add(
        "View",
        if briefing_on { "Dismiss morning briefing" } else { "Show morning briefing" },
        "Today's counts across mailboxes".into(),
        String::new(),
        "D",
        RowIcon::Inbox,
        false,
        Cmd::ToggleBriefing,
    );
    if s.selected_item().is_some() {
        add(
            "Navigation",
            "Next message in thread",
            "Jump to the next message within the open thread".into(),
            String::new(),
            "N",
            RowIcon::ArrowRight,
            false,
            Cmd::NextThreadMessage,
        );
        add(
            "Navigation",
            "Previous message in thread",
            "Jump to the previous message within the open thread".into(),
            String::new(),
            "P",
            RowIcon::ArrowRight,
            false,
            Cmd::PrevThreadMessage,
        );
        add(
            "View",
            "Expand or collapse focused message",
            "Toggle the focused collapsed row in this thread".into(),
            String::new(),
            "O",
            RowIcon::Layers,
            false,
            Cmd::ToggleThreadMessage,
        );
        add(
            "View",
            "Expand or collapse all messages in thread",
            "Toggle every earlier message and collapse gap".into(),
            String::new(),
            ";",
            RowIcon::Layers,
            false,
            Cmd::ToggleExpandThread,
        );
    }
    v
}

/// A subsequence match score (higher is better), or `None`. Exact substrings and word starts
/// score highest.
pub fn score(query: &str, text: &str) -> Option<i32> {
    let q: Vec<char> = query.to_lowercase().chars().filter(|c| !c.is_whitespace()).collect();
    if q.is_empty() {
        return Some(0);
    }
    let q_str: String = q.iter().collect();
    let t_low = text.to_lowercase();
    let t: Vec<char> = t_low.chars().collect();
    let (mut qi, mut score, mut prev) = (0, 0, None::<usize>);
    for (ti, c) in t.iter().enumerate() {
        if qi < q.len() && *c == q[qi] {
            score += 1;
            if ti == 0 || !t[ti - 1].is_alphanumeric() {
                score += 4;
            }
            if prev == Some(ti.wrapping_sub(1)) {
                score += 3;
            }
            prev = Some(ti);
            qi += 1;
        }
    }
    if qi != q.len() {
        return None;
    }
    if t_low.contains(&q_str) {
        score += 12;
        if t_low.starts_with(&q_str) {
            score += 10;
        }
    }
    Some(score - t.len() as i32 / 16)
}

/// The rows for what's typed: curated groups when empty, or fuzzy-matched `Commands` +
/// `Currently snoozed` + `"Search mail for …"` when filtering.
pub fn rows(s: &AppState, query: &str) -> Vec<Item> {
    let q = query.trim();
    if q.is_empty() {
        return default_rows(s);
    }
    let mut scored: Vec<(i32, usize, Item)> = commands(s)
        .into_iter()
        .enumerate()
        .filter_map(|(n, mut it)| {
            let title_sc = score(q, &it.title);
            let full_sc = score(q, &format!("{} {}", it.title, it.hint));
            let sc = match (title_sc, full_sc) {
                (Some(ts), _) => {
                    let bonus = if matches!(it.cmd, Cmd::OpenSubmenu(SubmenuKind::Snooze)) {
                        30
                    } else if matches!(it.cmd, Cmd::Go(Folder::Snoozed)) {
                        22
                    } else if matches!(it.cmd, Cmd::Unsnooze) {
                        16
                    } else {
                        0
                    };
                    ts + 20 + bonus
                }
                (None, Some(fs)) => fs,
                (None, None) => return None,
            };
            it.group = "Commands";
            Some((sc, n, it))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    let mut out: Vec<Item> = scored.into_iter().take(6).map(|(_, _, it)| it).collect();

    // Currently snoozed group (`command-02`): matches snoozed threads when query mentions "snooze"
    // or matches sender/subject/account.
    let now = s.now_secs();
    let off = s.snooze_offset();
    let ql = q.to_ascii_lowercase();
    for (it, until) in &s.snoozed_items {
        let who = it.meta.from.as_ref().map(|f| f.display().to_owned()).unwrap_or_default();
        let title = format!("{who} · {}", it.meta.subject);
        let matches = "snoozed".contains(&ql) || score(q, &format!("{title} {}", it.account_email)).is_some();
        if matches {
            let when = crate::snooze::until_label(*until, now, off);
            out.push(Item {
                group: "Currently snoozed",
                title,
                hint: it.account_email.clone(),
                meta: when,
                keys: "↵".into(),
                icon: RowIcon::AccountDot(it.account_color),
                has_submenu: false,
                cmd: Cmd::OpenSnoozed(it.meta.id.clone()),
            });
        }
    }

    let search = Item {
        group: "Search",
        title: format!("Search mail for “{q}”"),
        hint: String::new(),
        meta: String::new(),
        keys: "↵".into(),
        icon: RowIcon::Search,
        has_submenu: false,
        cmd: Cmd::Search(q.to_owned()),
    };
    if q.contains(':') || out.is_empty() {
        out.insert(0, search);
    } else if out.len() < 6 {
        out.push(search);
    }
    out
}

/// Builds the rows for an open cascading submenu (Snooze until… or Move to folder…).
pub fn submenu_rows(s: &AppState, sub: &Submenu) -> Vec<SubRow> {
    match sub.kind {
        SubmenuKind::Snooze => {
            let now = s.now_secs();
            let off = s.snooze_offset();
            let typed = sub.input.text.trim();
            let mut out = Vec::new();
            if !typed.is_empty()
                && let Some((when, until)) = crate::snooze::parse_natural(typed, now, off)
            {
                out.push(SubRow {
                    title: format!("Snooze until {when}"),
                    hint: format!("Parsed from “{typed}”"),
                    meta: when,
                    key: "↵".into(),
                    icon: SubIcon::Clock,
                    action: SubAction::SnoozeUntil(until),
                });
            }
            // Standard 5 snooze options matching command-02-palette-filtered.html.
            let presets = s.snooze_presets();
            let specs: &[(&str, &str, SubIcon)] = &[
                ("Later today", "Return before end of day", SubIcon::Sun),
                ("Tomorrow morning", "Start of workday", SubIcon::Sunrise),
                ("Next week", "Monday morning inbox", SubIcon::Calendar),
                ("Next weekend", "Saturday morning", SubIcon::Moon),
            ];
            let mut idx = 1usize;
            for (label, desc, ic) in specs {
                if !typed.is_empty() && score(typed, label).is_none() && score(typed, desc).is_none() {
                    continue;
                }
                let matched = presets.iter().find(|p| p.label.eq_ignore_ascii_case(label));
                let (when, until) = match matched {
                    Some(p) => (p.when.clone(), p.until),
                    None => {
                        // Compute sensible fallback timestamp for weekend/evening slots.
                        let fallback = match *label {
                            "Later today" => crate::snooze::parse_natural("18:00", now, off),
                            "Tomorrow morning" => crate::snooze::parse_natural("tomorrow 8am", now, off),
                            "Next week" => crate::snooze::parse_natural("mon 8am", now, off),
                            _ => crate::snooze::parse_natural("sat 9am", now, off).map(|(_, u)| {
                                // When tomorrow is already Saturday (e.g. Friday), "Next weekend"
                                // targets the following Saturday so it never duplicates Tomorrow.
                                let target = if u - now < 36 * 3600 { u + 7 * 86_400 } else { u };
                                (crate::snooze::until_label(target, now, off), target)
                            }),
                        };
                        fallback.unwrap_or_else(|| ("Later".into(), now + 3600 * 3))
                    }
                };
                out.push(SubRow {
                    title: (*label).to_owned(),
                    hint: (*desc).to_owned(),
                    meta: when,
                    key: idx.to_string(),
                    icon: *ic,
                    action: SubAction::SnoozeUntil(until),
                });
                idx += 1;
            }
            if typed.is_empty() || score(typed, "Pick date and time").is_some() {
                out.push(SubRow {
                    title: "Pick date and time…".into(),
                    hint: "Natural language or calendar".into(),
                    meta: "custom".into(),
                    key: idx.to_string(),
                    icon: SubIcon::Clock,
                    action: SubAction::SnoozeCustomHint,
                });
            }
            out
        }
        SubmenuKind::Move => {
            let typed = sub.input.text.trim();
            let targets: Vec<String> = if s.move_targets.is_empty() {
                ["Archive", "Receipts", "Projects/Fernhill", "Junk", "Trash"].iter().map(|n| (*n).to_owned()).collect()
            } else {
                s.move_targets.iter().map(|(_, n)| n.clone()).collect()
            };
            targets
                .into_iter()
                .enumerate()
                .filter(|(_, name)| typed.is_empty() || score(typed, name).is_some())
                .enumerate()
                .map(|(shown, (orig_idx, name))| SubRow {
                    title: name,
                    hint: "Move conversation".into(),
                    meta: String::new(),
                    key: if shown < 9 { (shown + 1).to_string() } else { String::new() },
                    icon: SubIcon::Folder,
                    action: SubAction::MoveTo(orig_idx),
                })
                .collect()
        }
    }
}

/// Runs a submenu action (closing the palette).
pub fn run_subaction(s: &mut AppState, action: SubAction, tx: &mut Tx) {
    match action {
        SubAction::SnoozeUntil(until) => {
            s.palette = None;
            s.snooze_selected(until);
        }
        SubAction::SnoozeCustomHint => {
            tx.focus("palette-submenu-input", true);
        }
        SubAction::MoveTo(idx) => {
            s.palette = None;
            if s.move_targets.is_empty() {
                s.open_move();
            }
            s.move_to(idx);
        }
    }
}

/// Runs a command (opening a submenu stays in the palette; all other commands close it first).
pub fn run(s: &mut AppState, cmd: Cmd, tx: &mut Tx) {
    if let Cmd::OpenSubmenu(kind) = cmd {
        if kind == SubmenuKind::Move && s.move_targets.is_empty() {
            let had_sheet = s.sheet;
            s.open_move();
            s.sheet = had_sheet;
        }
        if let Some(p) = s.palette.as_mut() {
            p.submenu = Some(Submenu::new(kind));
        }
        tx.focus("palette-submenu-input", false);
        return;
    }
    s.palette = None;
    match cmd {
        Cmd::Compose => s.open_new_message(),
        Cmd::Answer(k) => s.open_answer(k),
        Cmd::Archive => s.archive(),
        Cmd::Delete => s.delete(),
        Cmd::Star => s.toggle_star(),
        Cmd::ToggleRead => s.toggle_read(),
        Cmd::Unsnooze => s.unsnooze_selected(),
        Cmd::SnoozeSettings => s.open_settings(settings::Section::Account),
        Cmd::Undo => {
            s.undo_last();
        }
        Cmd::StartTriage => s.start_triage(),
        Cmd::Unsubscribe => s.unsubscribe_current(tx),
        Cmd::AccountHud => s.open_account_hud(),
        Cmd::GoNeedsReply => {
            s.search = TextEdit::new("");
            s.search_ui.open = false;
            s.before_search = None;
            s.set_folder(Folder::NeedsReply);
        }
        Cmd::Go(f) => {
            s.search = TextEdit::new("");
            s.search_ui.open = false;
            s.before_search = None;
            s.set_folder(f);
        }
        Cmd::JumpAccount(slot) => s.jump_to_account_slot(slot),
        Cmd::OpenSnoozed(id) => {
            s.search = TextEdit::new("");
            s.search_ui.open = false;
            s.set_folder(Folder::Snoozed);
            if let Some(pos) = s.items.iter().position(|it| it.meta.id == id) {
                s.select(pos);
            }
        }
        Cmd::Search(q) => {
            if q.is_empty() {
                s.open_search_suggest();
                tx.focus("search", true);
            } else {
                s.search_for(&q);
                tx.focus("search", true);
            }
        }
        Cmd::AddMailbox => s.open_add_account(),
        Cmd::SyncAll => s.start_check_all(),
        Cmd::RefreshPlan => s.refresh_plan_manual(),
        Cmd::Shortcuts => {
            s.shortcuts = true;
            s.shortcuts_filter = TextEdit::new("");
        }
        Cmd::OpenSettings(sec) => s.open_settings(sec),
        Cmd::ToggleUnreadFilter => s.unread_only = !s.unread_only,
        Cmd::ToggleAttachmentsFilter => s.attachments_only = !s.attachments_only,
        Cmd::ClearFilters => {
            s.unread_only = false;
            s.attachments_only = false;
        }
        Cmd::OpenSubmenu(_) => {}
        Cmd::ToggleTheme => s.toggle_theme(tx),
        Cmd::ToggleSidebar => s.toggle_sidebar(),
        Cmd::ToggleDensity => s.toggle_density(),
        Cmd::TogglePreview => s.toggle_preview(),
        Cmd::ToggleMerged => s.toggle_merged_mode(),
        Cmd::ToggleBulk => s.toggle_bulk_mode(),
        Cmd::ToggleSummary => {
            s.toggle_ai_summary();
        }
        Cmd::ToggleBriefing => s.toggle_briefing(),
        Cmd::NextThreadMessage => {
            s.step_thread_message(1, tx);
        }
        Cmd::PrevThreadMessage => {
            s.step_thread_message(-1, tx);
        }
        Cmd::ToggleThreadMessage => {
            s.toggle_focused_thread_item(tx);
        }
        Cmd::ToggleExpandThread => s.toggle_expand_thread(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fuzzy_scores_prefer_word_starts() {
        assert!(score("arch", "Archive conversation").is_some());
        assert!(score("ac", "Archive conversation").is_some());
        assert!(score("xyz", "Archive").is_none());
        assert!(score("arc", "Archive").unwrap_or(0) > score("arc", "Search all mailboxes").unwrap_or(0));
        assert_eq!(score("", "anything"), Some(0));
    }
}
