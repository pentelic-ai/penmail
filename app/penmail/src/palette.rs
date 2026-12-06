//! The ⌘K command palette: every action by name, the folders and accounts to jump to, and
//! "Search mail for …" for whatever is typed. After "Command · 01 Palette" (`command-01`).

use pm_core::{DraftKind, MailboxRole};
use rune::{TextEdit, Tx};

use crate::state::{AppState, Folder};

/// What a palette row does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cmd {
    Compose,
    Answer(DraftKind),
    Archive,
    Delete,
    Star,
    ToggleRead,
    Move,
    Snooze,
    Undo,
    Go(Folder),
    Search(String),
    AddMailbox,
    Shortcuts,
    ToggleTheme,
    ToggleSidebar,
    ToggleDensity,
    TogglePreview,
    ToggleMerged,
    ToggleBulk,
}

/// One row: a group heading, a title, a hint and the shortcut.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub group: &'static str,
    pub title: String,
    pub hint: String,
    pub keys: &'static str,
    pub cmd: Cmd,
}

#[derive(Clone, Debug)]
pub struct Palette {
    pub input: TextEdit,
    /// Index into the filtered rows.
    pub selected: usize,
}

impl Palette {
    pub fn new() -> Self {
        Self { input: TextEdit::new(""), selected: 0 }
    }
}

/// Every command the palette knows, for the current state.
pub fn commands(s: &AppState) -> Vec<Item> {
    let mut v = Vec::new();
    let mut add = |group, title: &str, hint: String, keys, cmd| v.push(Item { group, title: title.to_owned(), hint, keys, cmd });
    if let Some(it) = s.selected_item() {
        let who = it.meta.from.as_ref().map(|f| f.display().to_owned()).unwrap_or_default();
        add(
            "Suggested",
            &format!("Reply as {}", it.account_email),
            format!("{who} · {}", it.meta.subject),
            "R",
            Cmd::Answer(DraftKind::Reply),
        );
        add("Suggested", "Reply all", String::new(), "A", Cmd::Answer(DraftKind::ReplyAll));
        add("Suggested", "Forward", String::new(), "F", Cmd::Answer(DraftKind::Forward));
        add("Actions", "Archive conversation", "Remove it from the inbox".into(), "E", Cmd::Archive);
        add("Actions", "Move to Trash", String::new(), "#", Cmd::Delete);
        add("Actions", if it.meta.flags.flagged { "Unstar" } else { "Star" }, String::new(), "S", Cmd::Star);
        add("Actions", if it.meta.flags.seen { "Mark unread" } else { "Mark read" }, String::new(), "U", Cmd::ToggleRead);
        add("Actions", "Move to folder…", String::new(), "V", Cmd::Move);
        add("Actions", "Snooze…", "Pick a return time".into(), "H", Cmd::Snooze);
    }
    add("Actions", "Compose new message", "Start a draft".into(), "C", Cmd::Compose);
    add("Actions", "Undo last action", String::new(), "Z", Cmd::Undo);
    add("Go to", "All Inboxes", format!("Unified view across {} mailboxes", s.accounts.len()), "G I", Cmd::Go(Folder::AllInboxes));
    add("Go to", "Needs reply", "Threads awaiting your response".into(), "G N", Cmd::Go(Folder::NeedsReply));
    add("Go to", "Snoozed", String::new(), "G S", Cmd::Go(Folder::Snoozed));
    add("Go to", "Starred", String::new(), "G L", Cmd::Go(Folder::Starred));
    add("Go to", "Follow-ups", "Pending no-reply reminders".into(), "G F", Cmd::Go(Folder::SmartView(pm_store::SmartView::FollowUps)));
    add("Go to", "Sent", String::new(), "G T", Cmd::Go(Folder::Role(MailboxRole::Sent)));
    add("Go to", "Drafts", String::new(), "G D", Cmd::Go(Folder::Role(MailboxRole::Drafts)));
    add("Go to", "Archive", String::new(), "", Cmd::Go(Folder::Role(MailboxRole::Archive)));
    add("Go to", "Smart view: Customers", String::new(), "", Cmd::Go(Folder::SmartView(pm_store::SmartView::Customers)));
    add("Go to", "Smart view: Receipts", String::new(), "", Cmd::Go(Folder::SmartView(pm_store::SmartView::Receipts)));
    add("Go to", "Smart view: Deploys & alerts", String::new(), "", Cmd::Go(Folder::SmartView(pm_store::SmartView::DeploysAlerts)));
    add("Go to", "Search all mailboxes", "from: to: subject: has:attachment is:unread in:".into(), "/", Cmd::Search(String::new()));
    add(
        "View",
        if s.inbox.sidebar_collapsed { "Expand sidebar" } else { "Collapse sidebar" },
        "Switch between full sidebar and 56 pt icon rail".into(),
        "⌘ \\",
        Cmd::ToggleSidebar,
    );
    add(
        "View",
        if s.inbox.density == crate::inbox_view::Density::Compact { "Standard list density" } else { "Compact list density" },
        "Toggle single-line compact rows".into(),
        "V",
        Cmd::ToggleDensity,
    );
    add(
        "View",
        if s.inbox.show_preview { "Hide message previews" } else { "Show message previews" },
        "Show or hide 2-line snippets in the list".into(),
        "",
        Cmd::TogglePreview,
    );
    add(
        "View",
        if s.inbox.merged_mode { "Show separate messages" } else { "Merge cross-mailbox conversations" },
        "Combine related threads across accounts".into(),
        "G M",
        Cmd::ToggleMerged,
    );
    add("View", "Bulk select conversations", "Multi-select rows for batch actions".into(), "X", Cmd::ToggleBulk);
    for a in &s.accounts {
        add("Accounts", a.label(), a.email.clone(), "", Cmd::Go(Folder::Account(a.id.clone())));
    }
    add("Penmail", "Add mailbox", String::new(), "", Cmd::AddMailbox);
    add("Penmail", "Keyboard shortcuts", String::new(), "?", Cmd::Shortcuts);
    add(
        "Penmail",
        if s.is_dark() { "Switch to light theme" } else { "Switch to dark theme" },
        "Dark / Light appearance".into(),
        "⌘ ⇧ L",
        Cmd::ToggleTheme,
    );
    v
}

/// A subsequence match score (higher is better), or `None`. Word starts and runs score more.
pub fn score(query: &str, text: &str) -> Option<i32> {
    let q: Vec<char> = query.to_lowercase().chars().filter(|c| !c.is_whitespace()).collect();
    if q.is_empty() {
        return Some(0);
    }
    let t: Vec<char> = text.to_lowercase().chars().collect();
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
    (qi == q.len()).then_some(score - t.len() as i32 / 16)
}

/// The rows for what's typed: matching commands, best first, then "Search mail for …".
pub fn rows(s: &AppState, query: &str) -> Vec<Item> {
    let q = query.trim();
    let mut all: Vec<(i32, usize, Item)> = commands(s)
        .into_iter()
        .enumerate()
        .filter_map(|(n, it)| score(q, &format!("{} {}", it.title, it.hint)).map(|sc| (sc, n, it)))
        .collect();
    if !q.is_empty() {
        all.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    }
    let mut out: Vec<Item> = all.into_iter().map(|(_, _, it)| it).collect();
    if !q.is_empty() {
        let search = Item {
            group: "Search",
            title: format!("Search mail for “{q}”"),
            hint: String::new(),
            keys: "↵",
            cmd: Cmd::Search(q.to_owned()),
        };
        // Operators read as a search first.
        if q.contains(':') || out.is_empty() { out.insert(0, search) } else { out.push(search) }
    }
    out
}

/// Runs a command (the palette closes first).
pub fn run(s: &mut AppState, cmd: Cmd, tx: &mut Tx) {
    s.palette = None;
    match cmd {
        Cmd::Compose => s.open_new_message(),
        Cmd::Answer(k) => s.open_answer(k),
        Cmd::Archive => s.archive(),
        Cmd::Delete => s.delete(),
        Cmd::Star => s.toggle_star(),
        Cmd::ToggleRead => s.toggle_read(),
        Cmd::Move => s.open_move(),
        Cmd::Snooze => s.open_snooze(),
        Cmd::Undo => {
            s.undo_last();
        }
        Cmd::Go(f) => {
            s.search = TextEdit::new("");
            s.before_search = None;
            s.set_folder(f);
        }
        Cmd::Search(q) => {
            s.search_for(&q);
            tx.focus("search", true);
        }
        Cmd::AddMailbox => s.open_add_account(),
        Cmd::Shortcuts => s.shortcuts = true,
        Cmd::ToggleTheme => s.toggle_theme(tx),
        Cmd::ToggleSidebar => s.toggle_sidebar(),
        Cmd::ToggleDensity => s.toggle_density(),
        Cmd::TogglePreview => s.toggle_preview(),
        Cmd::ToggleMerged => s.toggle_merged_mode(),
        Cmd::ToggleBulk => s.toggle_bulk_mode(),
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
