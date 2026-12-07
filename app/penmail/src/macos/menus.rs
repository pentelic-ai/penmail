//! Native macOS application menu bar (Penmail, File, Edit, Mailbox, Message, View, Window, Help,
//! Dock) plus floating context menu state for message rows, sidebar items, and reader links.

use pm_core::{AccountId, DraftKind, MailboxId, MessageId};
use rune::{MenuItem, Shortcut, Tx};

use crate::keys::{self, Binding, Command, KeyMatch, Keymap};
use crate::settings;
use crate::state::{AppState, Folder, Phase};

/// Labels offered in the message context menu's Label submenu.
pub const DEFAULT_LABELS: &[&str] = &["Clients", "Invoices", "Legal", "Follow-up", "Waiting"];

/// Snapshot of state that affects native app menu labels, enabled flags, or checkmarks.
/// Used by `poll` to avoid pushing redundant `set_menu` updates every frame.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MenuSignature {
    pub in_inbox: bool,
    pub has_selection: bool,
    pub has_bulk_selection: bool,
    pub bulk_count: usize,
    pub selected_unread: bool,
    pub selected_starred: bool,
    pub selected_muted: bool,
    pub sidebar_hidden: bool,
    pub unread_only: bool,
    pub attachments_only: bool,
    pub is_dark: bool,
    pub is_default_mail: bool,
    pub keep_menu_bar: bool,
    pub updater_linked: bool,
    pub preset: keys::Preset,
    pub text_scale: u16,
}

impl MenuSignature {
    pub fn from_state(s: &AppState) -> Self {
        let sel = s.selected_item();
        let bulk_count = s.bulk_count();
        let has_bulk_selection = bulk_count > 0;
        let (selected_unread, selected_starred, selected_muted) = if has_bulk_selection {
            let stats = s.bulk_summary_stats();
            let all_muted = !s.macos.muted_threads.is_empty()
                && s.items.iter().filter(|it| s.inbox.is_checked(&it.meta.id)).all(|it| s.macos.muted_threads.contains(&it.meta.thread));
            (stats.any_unread, !stats.any_unstarred, all_muted)
        } else {
            (
                sel.is_some_and(|it| it.meta.unread()),
                sel.is_some_and(|it| it.meta.flags.flagged),
                sel.is_some_and(|it| s.macos.muted_threads.contains(&it.meta.thread)),
            )
        };
        #[cfg(target_os = "macos")]
        let updater_linked = crate::updater::linked();
        #[cfg(not(target_os = "macos"))]
        let updater_linked = false;
        Self {
            in_inbox: s.phase == Phase::Inbox && s.settings.is_none() && !s.vault.needs_screen(),
            has_selection: sel.is_some() || has_bulk_selection,
            has_bulk_selection,
            bulk_count,
            selected_unread,
            selected_starred,
            selected_muted,
            sidebar_hidden: s.inbox.sidebar_collapsed,
            unread_only: s.unread_only,
            attachments_only: s.attachments_only,
            is_dark: s.is_dark(),
            is_default_mail: super::services::is_default_mail_app(),
            keep_menu_bar: s.macos.notify.keep_menu_bar_running,
            updater_linked,
            preset: s.keymap.preset(),
            text_scale: s.text_scale_pct(),
        }
    }
}

/// Converts a Cmd-modified binding from `keys.rs` into a Rune [`Shortcut`].
/// Bare plain keys (e.g. `e`, `r`) are intentionally omitted from native `NSMenuItem`s so AppKit
/// never hijacks typing inside text inputs.
fn cmd_shortcut_for(keymap: &Keymap, cmd: Command) -> Option<Shortcut> {
    for binding in keymap.bindings_for(cmd) {
        if let Binding::Single { key: KeyMatch::Cmd { ch, shift } } = binding {
            let accel = if shift { format!("cmd+shift+{ch}") } else { format!("cmd+{ch}") };
            if let Ok(sc) = accel.parse::<Shortcut>() {
                return Some(sc);
            }
        }
    }
    None
}

fn accel(input: &str) -> Option<Shortcut> {
    input.parse::<Shortcut>().ok()
}

fn with_key(item: MenuItem<AppState>, sc: Option<Shortcut>) -> MenuItem<AppState> {
    match sc {
        Some(s) => item.key_equivalent(s).keys_first(),
        None => item,
    }
}

fn run_cmd(cmd: Command) -> impl Fn(&mut AppState, &mut Tx) + Send + Sync + 'static {
    move |s: &mut AppState, tx: &mut Tx| {
        if matches!(cmd, Command::SelectAll | Command::DeselectAll) && tx.text_focused() {
            return;
        }
        if s.phase == Phase::Inbox {
            if s.settings.is_some() && cmd.scope() == keys::Scope::Inbox {
                s.settings = None;
            }
            keys::execute(cmd, s, tx);
        }
    }
}

/// Builds the full macOS application menu bar + Dock menu for `sig` using shortcuts from `keymap`.
/// Assumes `App::standard_menus()` provides standard `Edit` (including `Select All` ⌘A routing
/// through the first responder to focused text fields, reader webview, or the message list) and
/// `Window` menus.
pub fn build_app_menus(keymap: &Keymap, sig: &MenuSignature) -> Vec<MenuItem<AppState>> {
    let inbox = sig.in_inbox;
    let msg = inbox && sig.has_selection;
    let single_msg = msg && sig.bulk_count <= 1;
    let sc = |cmd: Command| cmd_shortcut_for(keymap, cmd);

    let mut items: Vec<MenuItem<AppState>> = Vec::with_capacity(64);

    // ── App menu (Penmail) ──
    items.push(
        MenuItem::new("Check for Updates…", |_, _| {
            #[cfg(target_os = "macos")]
            crate::updater::check();
        })
        .id("app-check-updates")
        .enabled(sig.updater_linked),
    );
    items.push(MenuItem::separator());
    items.push(with_key(
        MenuItem::new("Settings…", |s: &mut AppState, _| {
            if s.phase == Phase::Inbox {
                s.open_settings(settings::Section::Account);
            }
        })
        .id("app-settings")
        .enabled(sig.in_inbox || sig.has_selection),
        sc(Command::OpenSettings).or_else(|| accel("cmd+,")),
    ));
    items.push(
        MenuItem::new("Notification Settings…", |s: &mut AppState, _| {
            if s.phase == Phase::Inbox {
                s.open_settings(settings::Section::Notifications);
            }
        })
        .id("app-notification-settings")
        .enabled(sig.in_inbox || sig.has_selection),
    );

    // ── File ──
    items.push(with_key(
        MenuItem::with_action("New Message", run_cmd(Command::Compose)).id("file-new-message").menu("File").enabled(inbox),
        sc(Command::Compose).or_else(|| accel("cmd+n")),
    ));
    items.push(with_key(
        MenuItem::with_action("Add Mailbox…", run_cmd(Command::AddMailbox)).id("file-add-mailbox").menu("File").enabled(inbox),
        sc(Command::AddMailbox).or_else(|| accel("cmd+shift+n")),
    ));
    items.push(with_key(
        MenuItem::with_action("Command Palette…", run_cmd(Command::OpenPalette)).id("file-palette").menu("File").enabled(inbox),
        sc(Command::OpenPalette).or_else(|| accel("cmd+k")),
    ));
    items.push(MenuItem::separator().menu("File"));
    items.push(
        MenuItem::new("Set Penmail as Default Mail App", |s: &mut AppState, _| {
            s.request_default_mail_app();
        })
        .id("file-default-mail")
        .menu("File")
        .checked(sig.is_default_mail),
    );

    // ── Edit (standard macOS Select All ⌘A routes through the first responder; Deselect All sits right after it) ──
    items.push(with_key(
        MenuItem::with_action("Deselect All", run_cmd(Command::DeselectAll))
            .id("edit-deselect-all")
            .menu("Edit")
            .after("selectAll:")
            .enabled(inbox && sig.has_bulk_selection),
        sc(Command::DeselectAll).or_else(|| accel("cmd+shift+a")),
    ));
    items.push(MenuItem::separator().menu("Edit"));
    items.push(with_key(
        MenuItem::with_action("Find in Mailboxes…", run_cmd(Command::FocusSearch)).id("edit-find-mailboxes").menu("Edit").enabled(inbox),
        sc(Command::FocusSearch).or_else(|| accel("cmd+f")),
    ));

    // ── Mailbox ──
    items.push(MenuItem::with_action("All Inboxes", run_cmd(Command::GoInbox)).id("mailbox-all").menu("Mailbox").enabled(inbox));
    items.push(MenuItem::with_action("Snoozed", run_cmd(Command::GoSnoozed)).id("mailbox-snoozed").menu("Mailbox").enabled(inbox));
    items.push(MenuItem::with_action("Sent", run_cmd(Command::GoSent)).id("mailbox-sent").menu("Mailbox").enabled(inbox));
    items.push(MenuItem::with_action("Drafts", run_cmd(Command::GoDrafts)).id("mailbox-drafts").menu("Mailbox").enabled(inbox));
    items.push(MenuItem::with_action("Archive", run_cmd(Command::GoArchive)).id("mailbox-archive").menu("Mailbox").enabled(inbox));
    items.push(MenuItem::separator().menu("Mailbox"));
    items.push(with_key(
        MenuItem::with_action("Sync All Mailboxes", run_cmd(Command::SyncAll)).id("mailbox-sync-all").menu("Mailbox").enabled(inbox),
        accel("cmd+r"),
    ));
    items.push(
        MenuItem::new("Mark All as Read", |s: &mut AppState, _| s.mark_all_visible_read())
            .id("mailbox-mark-all-read")
            .menu("Mailbox")
            .enabled(inbox),
    );

    // ── Message (actions apply to the focused message or the active multi-selection) ──
    items.push(MenuItem::with_action("Reply", run_cmd(Command::Reply)).id("msg-reply").menu("Message").enabled(single_msg));
    items.push(MenuItem::with_action("Reply All", run_cmd(Command::ReplyAll)).id("msg-reply-all").menu("Message").enabled(single_msg));
    items.push(MenuItem::with_action("Forward", run_cmd(Command::Forward)).id("msg-forward").menu("Message").enabled(single_msg));
    items.push(MenuItem::separator().menu("Message"));
    items.push(MenuItem::with_action("Archive", run_cmd(Command::Archive)).id("msg-archive").menu("Message").enabled(msg));
    items.push(MenuItem::with_action("Snooze…", run_cmd(Command::Snooze)).id("msg-snooze").menu("Message").enabled(msg));
    items.push(MenuItem::with_action("Move to Folder…", run_cmd(Command::Move)).id("msg-move").menu("Message").enabled(msg));
    items.push(MenuItem::with_action("Move to Trash", run_cmd(Command::Delete)).id("msg-trash").menu("Message").enabled(msg));
    items.push(MenuItem::separator().menu("Message"));
    items.push(
        MenuItem::with_action(if sig.selected_starred { "Remove Star" } else { "Star" }, run_cmd(Command::ToggleStar))
            .id("msg-star")
            .menu("Message")
            .enabled(msg),
    );
    items.push(
        MenuItem::with_action(if sig.selected_unread { "Mark as Read" } else { "Mark as Unread" }, run_cmd(Command::ToggleRead))
            .id("msg-read")
            .menu("Message")
            .enabled(msg),
    );
    let mute_label = if sig.bulk_count > 1 {
        if sig.selected_muted { "Unmute Threads" } else { "Mute Threads" }
    } else if sig.selected_muted {
        "Unmute Thread"
    } else {
        "Mute Thread"
    };
    items.push(MenuItem::new(mute_label, |s: &mut AppState, _| s.toggle_mute_selected()).id("msg-mute").menu("Message").enabled(msg));
    items.push(with_key(
        MenuItem::new("Copy Message Link", |s: &mut AppState, tx: &mut Tx| {
            if let Some(it) = s.selected_item() {
                let link = super::services::format_message_link(&it.meta.id);
                tx.copy(link);
                s.toast("Message link copied");
            }
        })
        .id("msg-copy-link")
        .menu("Message")
        .enabled(single_msg),
        accel("cmd+shift+c"),
    ));
    items.push(MenuItem::separator().menu("Message"));
    let block_label = if sig.bulk_count > 1 { "Block Senders" } else { "Block Sender" };
    items.push(
        MenuItem::new(block_label, |s: &mut AppState, _| s.block_selected_sender()).id("msg-block-sender").menu("Message").enabled(msg),
    );

    // ── View ──
    items.push(with_key(
        MenuItem::new(if sig.sidebar_hidden { "Show Sidebar" } else { "Hide Sidebar" }, |s: &mut AppState, _| {
            s.toggle_sidebar();
        })
        .id("view-toggle-sidebar")
        .menu("View")
        .enabled(inbox),
        accel("cmd+\\"),
    ));
    items.push(with_key(
        MenuItem::with_action("Toggle Dark / Light Appearance", run_cmd(Command::ToggleTheme)).id("view-toggle-theme").menu("View"),
        sc(Command::ToggleTheme).or_else(|| accel("cmd+shift+l")),
    ));
    items.push(MenuItem::separator().menu("View"));
    items.push(with_key(
        MenuItem::new("Bigger Text", |s: &mut AppState, _| s.increase_text_size())
            .id("view-text-size-inc")
            .menu("View")
            .enabled(sig.text_scale < settings::TEXT_SCALE_MAX),
        accel("cmd+plus"),
    ));
    items.push(with_key(
        MenuItem::new("Smaller Text", |s: &mut AppState, _| s.decrease_text_size())
            .id("view-text-size-dec")
            .menu("View")
            .enabled(sig.text_scale > settings::TEXT_SCALE_MIN),
        accel("cmd+minus"),
    ));
    items.push(with_key(
        MenuItem::new("Actual Text Size", |s: &mut AppState, _| s.reset_text_size())
            .id("view-text-size-reset")
            .menu("View")
            .enabled(sig.text_scale != settings::TEXT_SCALE_DEFAULT),
        (sig.text_scale != settings::TEXT_SCALE_DEFAULT).then(|| accel("cmd+0")).flatten(),
    ));
    items.push(MenuItem::separator().menu("View"));
    items.push(MenuItem::with_action("Next Message", run_cmd(Command::NextMessage)).id("view-next").menu("View").enabled(inbox));
    items.push(MenuItem::with_action("Previous Message", run_cmd(Command::PrevMessage)).id("view-prev").menu("View").enabled(inbox));
    items.push(MenuItem::separator().menu("View"));
    items.push(
        MenuItem::new("Unread Only", |s: &mut AppState, _| {
            s.unread_only = !s.unread_only;
        })
        .id("view-filter-unread")
        .menu("View")
        .checked(sig.unread_only)
        .enabled(inbox),
    );
    items.push(
        MenuItem::new("With Attachments", |s: &mut AppState, _| {
            s.attachments_only = !s.attachments_only;
        })
        .id("view-filter-attachments")
        .menu("View")
        .checked(sig.attachments_only)
        .enabled(inbox),
    );
    items.push(MenuItem::separator().menu("View"));
    items.push(with_key(
        MenuItem::new("Toggle Menu Bar Popover", |s: &mut AppState, _| super::tray::toggle_popover_from_state(s))
            .id("view-menubar-popover")
            .menu("View"),
        accel("cmd+shift+m"),
    ));

    // ── Window (appended after standard macOS Window items) ──
    items.push(MenuItem::separator().menu("Window"));
    items.push(with_key(
        MenuItem::new("Main Inbox Window", |s: &mut AppState, _| {
            s.settings = None;
            super::tray::open_main_window();
        })
        .id("window-main-inbox")
        .menu("Window"),
        accel("cmd+0"),
    ));
    items.push(
        MenuItem::new("Menu Bar Extra", |s: &mut AppState, _| super::tray::toggle_popover_from_state(s))
            .id("window-menubar-extra")
            .menu("Window")
            .checked(sig.keep_menu_bar),
    );

    // ── Help ──
    items.push(with_key(
        MenuItem::with_action("Keyboard Shortcuts", run_cmd(Command::ToggleShortcuts)).id("help-shortcuts").menu("Help").enabled(inbox),
        accel("cmd+/"),
    ));
    items.push(MenuItem::separator().menu("Help"));
    items.push(
        MenuItem::new("Penmail Website", |_, tx| crate::ui::parts::open(tx, "https://pentelic.ai/penmail")).id("help-website").menu("Help"),
    );
    items.push(
        MenuItem::new("Privacy & Security", |s: &mut AppState, _| {
            if s.phase == Phase::Inbox {
                s.open_settings(settings::Section::Privacy);
            }
        })
        .id("help-privacy")
        .menu("Help")
        .enabled(sig.in_inbox || sig.has_selection),
    );

    // ── Dock menu ──
    items.push(
        MenuItem::new("New Message", |s: &mut AppState, _| {
            s.settings = None;
            s.open_new_message();
            super::tray::open_main_window();
        })
        .id("dock-new-message")
        .dock(),
    );
    items.push(MenuItem::new("Sync All Mailboxes", |s: &mut AppState, _| s.sync_all_accounts()).id("dock-sync").dock());
    items.push(
        MenuItem::new("Notification Settings…", |s: &mut AppState, _| {
            s.open_settings(settings::Section::Notifications);
            super::tray::open_main_window();
        })
        .id("dock-notifications")
        .dock(),
    );

    items
}

/// Keeps the native macOS menu bar synced with `AppState` (only calls `set_menu` when changed).
pub fn sync_menus(handle: &rune::AppHandle<AppState>, s: &mut AppState) {
    let sig = MenuSignature::from_state(s);
    if s.macos.last_menu_sig.as_ref() == Some(&sig) {
        return;
    }
    s.macos.last_menu_sig = Some(sig.clone());
    if rune::is_headless() || cfg!(test) {
        return;
    }
    let keymap = Keymap::for_preset(sig.preset);
    let _ = handle.set_menu(build_app_menus(&keymap, &sig));
}

// ───────────────────────────── Floating Context Menu Model ─────────────────────────────

/// Cascading submenu open beside the message row context menu (`states-09`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowSubmenu {
    ReplyAs,
    MoveTo,
    Label,
}

/// What surface was right-clicked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ContextMenuKind {
    MessageRow { message_id: MessageId },
    SidebarAccount { account_id: AccountId },
    SidebarFolder { account_id: AccountId, mailbox_id: MailboxId, name: String },
    SidebarSmart { folder: Folder, name: String },
    ReaderLink { url: String, message_id: Option<MessageId> },
    ReaderBody { message_id: MessageId },
}

/// Active floating context menu (drawn by `ui::context_menu`).
#[derive(Clone, Debug, PartialEq)]
pub struct ContextMenu {
    pub pos: [f32; 2],
    pub kind: ContextMenuKind,
    pub submenu: Option<RowSubmenu>,
    pub active_index: usize,
    pub sub_index: usize,
}

impl ContextMenu {
    pub fn open_row(pos: [f32; 2], message_id: MessageId) -> Self {
        Self { pos, kind: ContextMenuKind::MessageRow { message_id }, submenu: None, active_index: 0, sub_index: 0 }
    }

    pub fn open_sidebar_account(pos: [f32; 2], account_id: AccountId) -> Self {
        Self { pos, kind: ContextMenuKind::SidebarAccount { account_id }, submenu: None, active_index: 0, sub_index: 0 }
    }

    pub fn open_sidebar_folder(pos: [f32; 2], account_id: AccountId, mailbox_id: MailboxId, name: String) -> Self {
        Self { pos, kind: ContextMenuKind::SidebarFolder { account_id, mailbox_id, name }, submenu: None, active_index: 0, sub_index: 0 }
    }

    pub fn open_sidebar_smart(pos: [f32; 2], folder: Folder, name: String) -> Self {
        Self { pos, kind: ContextMenuKind::SidebarSmart { folder, name }, submenu: None, active_index: 0, sub_index: 0 }
    }

    pub fn open_reader_link(pos: [f32; 2], url: String, message_id: Option<MessageId>) -> Self {
        Self { pos, kind: ContextMenuKind::ReaderLink { url, message_id }, submenu: None, active_index: 0, sub_index: 0 }
    }

    pub fn open_reader_body(pos: [f32; 2], message_id: MessageId) -> Self {
        Self { pos, kind: ContextMenuKind::ReaderBody { message_id }, submenu: None, active_index: 0, sub_index: 0 }
    }
}

/// Finds an `http://`, `https://`, or `mailto:` URL spanning `byte_offset` in plain-text mail.
pub fn extract_url_at(text: &str, byte_offset: usize) -> Option<String> {
    if text.is_empty() {
        return None;
    }
    let idx = byte_offset.min(text.len());
    // Walk left and right to whitespace boundaries (respecting UTF-8 char boundaries).
    let mut start = idx;
    while start > 0 && !text.is_char_boundary(start) {
        start -= 1;
    }
    while start > 0 {
        let prev = text[..start].chars().next_back()?;
        if prev.is_whitespace() || matches!(prev, '<' | '(' | '[' | '"' | '\'') {
            break;
        }
        start -= prev.len_utf8();
    }
    let mut end = idx;
    while end < text.len() && !text.is_char_boundary(end) {
        end += 1;
    }
    while end < text.len() {
        let next = text[end..].chars().next()?;
        if next.is_whitespace() || matches!(next, '>' | ')' | ']' | '"' | '\'') {
            break;
        }
        end += next.len_utf8();
    }
    let token = text[start..end].trim_end_matches(['.', ',', ';', ':', '!', '?']);
    let lower = token.to_ascii_lowercase();
    if lower.starts_with("https://") || lower.starts_with("http://") || lower.starts_with("mailto:") {
        Some(token.to_owned())
    } else {
        None
    }
}

/// First URL anywhere in `text`, used as a fallback if hit offset misses a short link.
pub fn first_url_in(text: &str) -> Option<String> {
    for token in text.split_whitespace() {
        let clean = token.trim_matches(|c: char| matches!(c, '<' | '>' | '(' | ')' | '[' | ']' | '"' | '\'' | '.' | ',' | ';'));
        let lower = clean.to_ascii_lowercase();
        if lower.starts_with("https://") || lower.starts_with("http://") || lower.starts_with("mailto:") {
            return Some(clean.to_owned());
        }
    }
    None
}

/// Handles a context menu action coming back from the native macOS `WKWebView` HTML reader.
#[cfg(target_os = "macos")]
pub fn handle_reader_menu_action(s: &mut AppState, action: pm_render::reader::ContextAction, tx: &mut Tx) {
    match action {
        pm_render::reader::ContextAction::OpenLink(url) => {
            if let Some(mailto) = super::services::parse_mailto(&url) {
                s.open_mailto(&mailto);
            } else {
                crate::ui::parts::open(tx, &url);
            }
        }
        pm_render::reader::ContextAction::CopyLink(url) => {
            tx.copy(url);
            s.toast("Link copied");
        }
        pm_render::reader::ContextAction::ComposeMailto(url) => {
            if let Some(mailto) = super::services::parse_mailto(&url) {
                s.open_mailto(&mailto);
            }
        }
        pm_render::reader::ContextAction::Reply => s.open_answer(DraftKind::Reply),
        pm_render::reader::ContextAction::ReplyAll => s.open_answer(DraftKind::ReplyAll),
        pm_render::reader::ContextAction::Forward => s.open_answer(DraftKind::Forward),
        pm_render::reader::ContextAction::Archive => s.archive(),
        pm_render::reader::ContextAction::Snooze => s.open_snooze(),
        pm_render::reader::ContextAction::ToggleRead => s.toggle_read(),
        pm_render::reader::ContextAction::CopyMessageLink => {
            if let Some(it) = s.selected_item() {
                let link = super::services::format_message_link(&it.meta.id);
                tx.copy(link);
                s.toast("Message link copied");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_menu_builds_all_top_level_menus_with_keys_rs_shortcuts() {
        let sig = MenuSignature { in_inbox: true, has_selection: true, ..Default::default() };
        let items = build_app_menus(&Keymap::default(), &sig);
        assert!(items.len() >= 36, "expected complete macOS menu bar, got {}", items.len());
    }

    #[test]
    fn menu_signature_tracks_bulk_selection_state() {
        let mut s = AppState::new();
        crate::sample::inbox(&mut s);
        let single = MenuSignature::from_state(&s);
        assert!(single.has_selection);
        assert!(!single.has_bulk_selection);
        assert_eq!(single.bulk_count, 0);

        s.select_all_visible();
        let bulk = MenuSignature::from_state(&s);
        assert!(bulk.has_selection);
        assert!(bulk.has_bulk_selection);
        assert_eq!(bulk.bulk_count, s.items.len());
        assert!(bulk.selected_unread);

        let items = build_app_menus(&Keymap::default(), &bulk);
        assert!(items.len() >= 36);
    }

    #[test]
    fn extracts_urls_at_cursor_offset() {
        let body = "See https://lakeside.example/export/q3.pdf, or email mailto:mira@lakeside.example.";
        let pos = body.find("lakeside.example/export").expect("url");
        assert_eq!(extract_url_at(body, pos).as_deref(), Some("https://lakeside.example/export/q3.pdf"));
        let mpos = body.find("mailto:").expect("mailto");
        assert_eq!(extract_url_at(body, mpos + 4).as_deref(), Some("mailto:mira@lakeside.example"));
        assert_eq!(extract_url_at(body, 1), None);
    }
}
