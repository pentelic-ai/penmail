//! Keyboard commands, bindings and presets.
//!
//! Packages register new shortcuts by appending to [`Command`] and the preset tables here.
//! Settings > Keyboard (remapping and presets) swaps the active [`Keymap`] without touching
//! command execution.

// Presets and remapping helpers live here ready for Settings > Keyboard and downstream packages.
#![allow(dead_code)]

use std::collections::{BTreeMap, HashMap};

use pm_core::{DraftKind, MailboxRole};
use rune::{Key, KeyEvent, TextEdit, Tx};
use serde::{Deserialize, Serialize};

use crate::palette;
use crate::settings;
use crate::state::{AppState, Folder, Phase};

/// Where a binding is active.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Scope {
    /// Active across the inbox window (even when Settings is open).
    Global,
    /// Active in the inbox workspace when no sheet, composer or palette is open.
    Inbox,
}

/// Grouping for the shortcuts sheet and Settings > Keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Category {
    Navigation,
    Triage,
    Compose,
    Accounts,
    View,
    Penmail,
}

/// Built-in keymap presets (lead decision #4: Penmail default, Superhuman-style, Gmail-style).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Preset {
    #[default]
    Penmail,
    Superhuman,
    Gmail,
}

impl Preset {
    pub const ALL: [Preset; 3] = [Preset::Penmail, Preset::Superhuman, Preset::Gmail];

    pub const fn name(self) -> &'static str {
        match self {
            Preset::Penmail => "Penmail",
            Preset::Superhuman => "Superhuman",
            Preset::Gmail => "Gmail",
        }
    }
}

/// Every named command handled by the top-level key dispatcher.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Command {
    OpenSettings,
    AddMailbox,
    OpenPalette,
    FocusSearch,
    CloseSearch,
    Compose,
    Reply,
    ReplyAll,
    Forward,
    Undo,
    NextMessage,
    PrevMessage,
    Archive,
    Delete,
    ToggleStar,
    ToggleRead,
    Move,
    Snooze,
    ToggleShortcuts,
    GoInbox,
    GoSnoozed,
    GoSent,
    GoDrafts,
    GoArchive,
    GoOutbox,
    SyncAll,
    ToggleTheme,
    ToggleReadingMode,
    ToggleExpandThread,
    LoadRemoteImages,
    QuickLook,
    ToggleSidebar,
    ToggleDensity,
    ToggleSelect,
    DismissBriefing,
    GoNeedsReply,
    GoStarred,
    GoFollowUps,
    ToggleMerged,
    // Package D additions (appended, never reordered):
    OpenAccountHud,
    JumpAllInboxes,
    JumpAccount(u8),
    StartTriage,
    Unsnooze,
    Unsubscribe,
    SaveSearch,
    ToggleSummary,
    // Package R additions (appended, never reordered):
    NextThreadMessage,
    PrevThreadMessage,
    ToggleThreadMessage,
    // Package T additions (appended, never reordered):
    SelectAll,
    DeselectAll,
    ExtendSelectionDown,
    ExtendSelectionUp,
    // WP-8 accessibility additions (appended, never reordered):
    TextSizeIncrease,
    TextSizeDecrease,
    TextSizeReset,
}

impl Command {
    /// Every command, for Settings > Keyboard and saved overrides (keyed by [`Command::id`]).
    pub const ALL: [Command; 64] = [
        Command::Archive,
        Command::Reply,
        Command::ReplyAll,
        Command::Forward,
        Command::Snooze,
        Command::ToggleStar,
        Command::ToggleRead,
        Command::Move,
        Command::Delete,
        Command::Undo,
        Command::OpenPalette,
        Command::FocusSearch,
        Command::CloseSearch,
        Command::NextMessage,
        Command::PrevMessage,
        Command::GoInbox,
        Command::GoSnoozed,
        Command::GoSent,
        Command::GoDrafts,
        Command::GoArchive,
        Command::Compose,
        Command::OpenSettings,
        Command::AddMailbox,
        Command::ToggleShortcuts,
        Command::ToggleTheme,
        Command::ToggleReadingMode,
        Command::ToggleExpandThread,
        Command::LoadRemoteImages,
        Command::QuickLook,
        Command::ToggleSidebar,
        Command::ToggleDensity,
        Command::ToggleSelect,
        Command::DismissBriefing,
        Command::GoNeedsReply,
        Command::GoStarred,
        Command::GoFollowUps,
        Command::ToggleMerged,
        Command::OpenAccountHud,
        Command::JumpAllInboxes,
        Command::JumpAccount(1),
        Command::JumpAccount(2),
        Command::JumpAccount(3),
        Command::JumpAccount(4),
        Command::JumpAccount(5),
        Command::JumpAccount(6),
        Command::JumpAccount(7),
        Command::JumpAccount(8),
        Command::StartTriage,
        Command::Unsnooze,
        Command::Unsubscribe,
        Command::SaveSearch,
        Command::ToggleSummary,
        Command::GoOutbox,
        Command::SyncAll,
        Command::NextThreadMessage,
        Command::PrevThreadMessage,
        Command::ToggleThreadMessage,
        Command::SelectAll,
        Command::DeselectAll,
        Command::ExtendSelectionDown,
        Command::ExtendSelectionUp,
        Command::TextSizeIncrease,
        Command::TextSizeDecrease,
        Command::TextSizeReset,
    ];

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.id() == id)
    }

    pub const fn id(self) -> &'static str {
        match self {
            Command::OpenSettings => "open-settings",
            Command::AddMailbox => "add-mailbox",
            Command::OpenPalette => "open-palette",
            Command::FocusSearch => "focus-search",
            Command::CloseSearch => "close-search",
            Command::Compose => "compose",
            Command::Reply => "reply",
            Command::ReplyAll => "reply-all",
            Command::Forward => "forward",
            Command::Undo => "undo",
            Command::NextMessage => "next-message",
            Command::PrevMessage => "prev-message",
            Command::Archive => "archive",
            Command::Delete => "delete",
            Command::ToggleStar => "toggle-star",
            Command::ToggleRead => "toggle-read",
            Command::Move => "move",
            Command::Snooze => "snooze",
            Command::ToggleShortcuts => "toggle-shortcuts",
            Command::GoInbox => "go-inbox",
            Command::GoSnoozed => "go-snoozed",
            Command::GoSent => "go-sent",
            Command::GoDrafts => "go-drafts",
            Command::GoArchive => "go-archive",
            Command::GoOutbox => "go-outbox",
            Command::SyncAll => "sync-all",
            Command::ToggleTheme => "toggle-theme",
            Command::ToggleReadingMode => "toggle-reading-mode",
            Command::ToggleExpandThread => "toggle-expand-thread",
            Command::LoadRemoteImages => "load-remote-images",
            Command::QuickLook => "quick-look",
            Command::ToggleSidebar => "toggle-sidebar",
            Command::ToggleDensity => "toggle-density",
            Command::ToggleSelect => "toggle-select",
            Command::DismissBriefing => "dismiss-briefing",
            Command::GoNeedsReply => "go-needs-reply",
            Command::GoStarred => "go-starred",
            Command::GoFollowUps => "go-follow-ups",
            Command::ToggleMerged => "toggle-merged",
            Command::OpenAccountHud => "open-account-hud",
            Command::JumpAllInboxes => "jump-all-inboxes",
            Command::JumpAccount(1) => "jump-account-1",
            Command::JumpAccount(2) => "jump-account-2",
            Command::JumpAccount(3) => "jump-account-3",
            Command::JumpAccount(4) => "jump-account-4",
            Command::JumpAccount(5) => "jump-account-5",
            Command::JumpAccount(6) => "jump-account-6",
            Command::JumpAccount(7) => "jump-account-7",
            Command::JumpAccount(_) => "jump-account-8",
            Command::StartTriage => "start-triage",
            Command::Unsnooze => "unsnooze",
            Command::Unsubscribe => "unsubscribe",
            Command::SaveSearch => "save-search",
            Command::ToggleSummary => "toggle-summary",
            Command::NextThreadMessage => "next-thread-message",
            Command::PrevThreadMessage => "prev-thread-message",
            Command::ToggleThreadMessage => "toggle-thread-message",
            Command::SelectAll => "select-all",
            Command::DeselectAll => "deselect-all",
            Command::ExtendSelectionDown => "extend-selection-down",
            Command::ExtendSelectionUp => "extend-selection-up",
            Command::TextSizeIncrease => "text-size-increase",
            Command::TextSizeDecrease => "text-size-decrease",
            Command::TextSizeReset => "text-size-reset",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Command::OpenSettings => "Open settings",
            Command::AddMailbox => "Add mailbox",
            Command::OpenPalette => "Command palette",
            Command::FocusSearch => "Search all mailboxes",
            Command::CloseSearch => "Close search",
            Command::Compose => "New message",
            Command::Reply => "Reply",
            Command::ReplyAll => "Reply all",
            Command::Forward => "Forward",
            Command::Undo => "Undo",
            Command::NextMessage => "Next message",
            Command::PrevMessage => "Previous message",
            Command::Archive => "Archive",
            Command::Delete => "Delete",
            Command::ToggleStar => "Star or unstar",
            Command::ToggleRead => "Read or unread",
            Command::Move => "Move to folder",
            Command::Snooze => "Snooze",
            Command::ToggleShortcuts => "Keyboard shortcuts",
            Command::GoInbox => "Go to All Inboxes",
            Command::GoSnoozed => "Go to Snoozed",
            Command::GoSent => "Go to Sent",
            Command::GoDrafts => "Go to Drafts",
            Command::GoArchive => "Go to Archive",
            Command::GoOutbox => "Go to Outbox",
            Command::SyncAll => "Check all accounts",
            Command::ToggleTheme => "Toggle light / dark theme",
            Command::ToggleReadingMode => "Reading mode",
            Command::ToggleExpandThread => "Expand or collapse thread",
            Command::LoadRemoteImages => "Load remote images",
            Command::QuickLook => "Quick Look attachment",
            Command::ToggleSidebar => "Toggle sidebar",
            Command::ToggleDensity => "Toggle compact density",
            Command::ToggleSelect => "Select conversation",
            Command::DismissBriefing => "Dismiss morning briefing",
            Command::GoNeedsReply => "Go to Needs reply",
            Command::GoStarred => "Go to Starred",
            Command::GoFollowUps => "Go to Follow-ups",
            Command::ToggleMerged => "Toggle merged conversations",
            Command::OpenAccountHud => "Open account quick-jump HUD",
            Command::JumpAllInboxes => "Return to Unified All Inboxes",
            Command::JumpAccount(_) => "Jump to account",
            Command::StartTriage => "Start keyboard triage",
            Command::Unsnooze => "Unsnooze conversation",
            Command::Unsubscribe => "Unsubscribe sender",
            Command::SaveSearch => "Save search",
            Command::ToggleSummary => "Toggle on-device summary",
            Command::NextThreadMessage => "Next message in thread",
            Command::PrevThreadMessage => "Previous message in thread",
            Command::ToggleThreadMessage => "Expand or collapse message",
            Command::SelectAll => "Select all messages",
            Command::DeselectAll => "Deselect all",
            Command::ExtendSelectionDown => "Extend selection down",
            Command::ExtendSelectionUp => "Extend selection up",
            Command::TextSizeIncrease => "Increase text size",
            Command::TextSizeDecrease => "Decrease text size",
            Command::TextSizeReset => "Reset text size",
        }
    }

    pub const fn description(self) -> &'static str {
        match self {
            Command::OpenSettings => "Open the Settings window",
            Command::AddMailbox => "Connect another mailbox",
            Command::OpenPalette => "Jump to any mailbox, rule, or command",
            Command::FocusSearch => "Search messages across all accounts",
            Command::CloseSearch => "Clear selection, account filter, or search",
            Command::Compose => "Open composer with your default identity",
            Command::Reply => "Reply automatically from the receiving address",
            Command::ReplyAll => "Include all recipients on the active thread",
            Command::Forward => "Forward the active message",
            Command::Undo => "Undo the last triage or send action",
            Command::NextMessage => "Move selection down the message list",
            Command::PrevMessage => "Move selection up the message list",
            Command::Archive => "Archive thread while keeping it searchable",
            Command::Delete => "Move selected thread to Trash",
            Command::ToggleStar => "Flag message for quick access in Starred",
            Command::ToggleRead => "Toggle read status on the selected message",
            Command::Move => "Move selected message to another folder",
            Command::Snooze => "Defer thread until later today or next week",
            Command::ToggleShortcuts => "Show all keyboard shortcuts",
            Command::GoInbox => "Switch to All Inboxes",
            Command::GoSnoozed => "Switch to Snoozed",
            Command::GoSent => "Switch to Sent",
            Command::GoDrafts => "Switch to Drafts",
            Command::GoArchive => "Switch to Archive",
            Command::GoOutbox => "Switch to Outbox",
            Command::SyncAll => "Check every connected account for new mail",
            Command::ToggleTheme => "Switch between Dark and Light appearance live",
            Command::ToggleReadingMode => "Toggle distraction-free Newsreader reading mode",
            Command::ToggleExpandThread => "Expand or collapse earlier messages in this thread",
            Command::LoadRemoteImages => "Load blocked remote images for this message",
            Command::QuickLook => "Preview the selected message's attachments",
            Command::ToggleSidebar => "Collapse or expand the sidebar rail",
            Command::ToggleDensity => "Switch between Standard and Compact message rows",
            Command::ToggleSelect => "Toggle multi-select on the active conversation",
            Command::DismissBriefing => "Hide the morning briefing digest card",
            Command::GoNeedsReply => "Switch to conversations awaiting your reply",
            Command::GoStarred => "Switch to Starred messages",
            Command::GoFollowUps => "Switch to pending follow-up reminders",
            Command::ToggleMerged => "Merge cross-mailbox threads into single timelines",
            Command::OpenAccountHud => "Open the account switcher HUD",
            Command::JumpAllInboxes => "Return immediately to All Inboxes",
            Command::JumpAccount(_) => "Jump directly to a connected account",
            Command::StartTriage => "Start a full-window inbox-zero sprint",
            Command::Unsnooze => "Return a snoozed thread to All Inboxes",
            Command::Unsubscribe => "One-click List-Unsubscribe from the sender",
            Command::SaveSearch => "Save the active search query (Plus)",
            Command::ToggleSummary => "Show or hide the on-device thread summary card",
            Command::NextThreadMessage => "Jump to the next message within the open thread",
            Command::PrevThreadMessage => "Jump to the previous message within the open thread",
            Command::ToggleThreadMessage => "Expand or collapse the focused message in the thread",
            Command::SelectAll => "Select every visible conversation in the current list",
            Command::DeselectAll => "Clear the active multi-selection",
            Command::ExtendSelectionDown => "Extend or shrink multi-select toward the next conversation",
            Command::ExtendSelectionUp => "Extend or shrink multi-select toward the previous conversation",
            Command::TextSizeIncrease => "Scale UI and message text up by 10% (up to 150%)",
            Command::TextSizeDecrease => "Scale UI and message text down by 10% (down to 90%)",
            Command::TextSizeReset => "Reset UI and message text size back to 100%",
        }
    }

    pub const fn category(self) -> Category {
        match self {
            Command::OpenPalette
            | Command::FocusSearch
            | Command::CloseSearch
            | Command::NextMessage
            | Command::PrevMessage
            | Command::GoInbox
            | Command::GoSnoozed
            | Command::GoSent
            | Command::GoDrafts
            | Command::GoArchive
            | Command::ToggleReadingMode
            | Command::ToggleExpandThread
            | Command::NextThreadMessage
            | Command::PrevThreadMessage
            | Command::ToggleThreadMessage
            | Command::QuickLook
            | Command::ToggleSidebar
            | Command::ToggleDensity
            | Command::DismissBriefing
            | Command::GoNeedsReply
            | Command::GoStarred
            | Command::GoFollowUps
            | Command::ToggleMerged
            | Command::SaveSearch
            | Command::GoOutbox => Category::Navigation,
            Command::Archive
            | Command::Delete
            | Command::ToggleStar
            | Command::ToggleRead
            | Command::Move
            | Command::Snooze
            | Command::Undo
            | Command::LoadRemoteImages
            | Command::ToggleSelect
            | Command::StartTriage
            | Command::Unsnooze
            | Command::Unsubscribe
            | Command::SelectAll
            | Command::DeselectAll
            | Command::ExtendSelectionDown
            | Command::ExtendSelectionUp => Category::Triage,
            Command::Compose | Command::Reply | Command::ReplyAll | Command::Forward => Category::Compose,
            Command::OpenAccountHud | Command::JumpAllInboxes | Command::JumpAccount(_) => Category::Accounts,
            Command::OpenSettings
            | Command::AddMailbox
            | Command::ToggleShortcuts
            | Command::SyncAll
            | Command::ToggleTheme
            | Command::ToggleSummary
            | Command::TextSizeIncrease
            | Command::TextSizeDecrease
            | Command::TextSizeReset => Category::Penmail,
        }
    }

    pub const fn scope(self) -> Scope {
        match self {
            Command::OpenSettings
            | Command::ToggleTheme
            | Command::TextSizeIncrease
            | Command::TextSizeDecrease
            | Command::TextSizeReset => Scope::Global,
            _ => Scope::Inbox,
        }
    }
}

/// A single key press pattern.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum KeyMatch {
    /// Printable character with no Cmd, Ctrl or Alt held (Shift is allowed so `#` and `?` match).
    Plain { ch: char },
    /// Command-modified character (`ev.is_command(ch)`), with exact Shift state.
    Cmd { ch: char, shift: bool },
    /// Escape key.
    Escape,
    /// Down arrow key (with exact Shift state, no Cmd/Ctrl/Alt).
    Down { shift: bool },
    /// Up arrow key (with exact Shift state, no Cmd/Ctrl/Alt).
    Up { shift: bool },
}

impl KeyMatch {
    pub fn matches(self, ev: &KeyEvent) -> bool {
        match self {
            KeyMatch::Plain { ch } => {
                if ev.mods.cmd || ev.mods.ctrl || ev.mods.alt {
                    return false;
                }
                match &ev.key {
                    Key::Text(t) if t.len() == ch.len_utf8() => {
                        if ch.is_ascii_lowercase() {
                            !ev.mods.shift && t.starts_with(ch)
                        } else if ch.is_ascii_uppercase() {
                            t.starts_with(ch) || (ev.mods.shift && t.eq_ignore_ascii_case(&ch.to_string()))
                        } else {
                            t.starts_with(ch)
                        }
                    }
                    _ => false,
                }
            }
            KeyMatch::Cmd { ch, shift } => ev.is_command(ch) && ev.mods.shift == shift,
            KeyMatch::Escape => ev.key == Key::Escape,
            KeyMatch::Down { shift } => !ev.mods.cmd && !ev.mods.ctrl && !ev.mods.alt && ev.mods.shift == shift && ev.key == Key::Down,
            KeyMatch::Up { shift } => !ev.mods.cmd && !ev.mods.ctrl && !ev.mods.alt && ev.mods.shift == shift && ev.key == Key::Up,
        }
    }
}

/// Either a single key press or a two-key plain chord (e.g. `g` then `i`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Binding {
    Single { key: KeyMatch },
    Chord { first: char, second: char },
}

impl Binding {
    pub const fn plain(ch: char) -> Self {
        Self::Single { key: KeyMatch::Plain { ch } }
    }

    pub const fn cmd(ch: char) -> Self {
        Self::Single { key: KeyMatch::Cmd { ch, shift: false } }
    }

    pub const fn cmd_shift(ch: char) -> Self {
        Self::Single { key: KeyMatch::Cmd { ch, shift: true } }
    }

    pub const fn escape() -> Self {
        Self::Single { key: KeyMatch::Escape }
    }

    pub const fn down() -> Self {
        Self::Single { key: KeyMatch::Down { shift: false } }
    }

    pub const fn up() -> Self {
        Self::Single { key: KeyMatch::Up { shift: false } }
    }

    pub const fn shift_down() -> Self {
        Self::Single { key: KeyMatch::Down { shift: true } }
    }

    pub const fn shift_up() -> Self {
        Self::Single { key: KeyMatch::Up { shift: true } }
    }

    pub const fn chord(first: char, second: char) -> Self {
        Self::Chord { first, second }
    }

    /// Formats the binding as keycap tokens for `parts::kbd` (e.g. `["⌘", "⇧", "N"]` or `["G", "I"]`).
    pub fn caps(self) -> Vec<String> {
        let cap = |ch: char| ch.to_ascii_uppercase().to_string();
        match self {
            Binding::Single { key: KeyMatch::Plain { ch: ' ' } } => vec!["Space".into()],
            Binding::Single { key: KeyMatch::Plain { ch } } if ch.is_ascii_uppercase() => vec!["⇧".into(), ch.to_string()],
            Binding::Single { key: KeyMatch::Plain { ch } } => vec![cap(ch)],
            Binding::Single { key: KeyMatch::Cmd { ch, shift: false } } => vec!["⌘".into(), cap(ch)],
            Binding::Single { key: KeyMatch::Cmd { ch, shift: true } } => vec!["⌘".into(), "⇧".into(), cap(ch)],
            Binding::Single { key: KeyMatch::Escape } => vec!["Esc".into()],
            Binding::Single { key: KeyMatch::Down { shift: false } } => vec!["↓".into()],
            Binding::Single { key: KeyMatch::Down { shift: true } } => vec!["⇧".into(), "↓".into()],
            Binding::Single { key: KeyMatch::Up { shift: false } } => vec!["↑".into()],
            Binding::Single { key: KeyMatch::Up { shift: true } } => vec!["⇧".into(), "↑".into()],
            Binding::Chord { first, second } => vec![cap(first), cap(second)],
        }
    }

    /// Compact display string (e.g. "E", "⌘K", "G I") for banners and status labels.
    pub fn display(self) -> String {
        self.caps().join(" ")
    }

    /// Builds a single-key binding from a recorded key event (ignores Escape and bare modifiers).
    pub fn from_event(ev: &KeyEvent) -> Option<Self> {
        if ev.key == Key::Escape {
            return None;
        }
        match &ev.key {
            Key::Command(ch) if ev.mods.cmd => {
                Some(Self::Single { key: KeyMatch::Cmd { ch: ch.to_ascii_lowercase(), shift: ev.mods.shift } })
            }
            Key::Text(t) => {
                let mut chars = t.chars();
                let ch = chars.next()?;
                if chars.next().is_some() || ch.is_control() || ch.is_whitespace() {
                    return None;
                }
                if ev.mods.cmd {
                    Some(Self::Single { key: KeyMatch::Cmd { ch: ch.to_ascii_lowercase(), shift: ev.mods.shift } })
                } else if !ev.mods.ctrl && !ev.mods.alt {
                    let normalized = if ch.is_ascii_alphabetic() { ch.to_ascii_lowercase() } else { ch };
                    Some(Self::plain(normalized))
                } else {
                    None
                }
            }
            _ => None,
        }
    }
}

/// One row in a keymap table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    pub command: Command,
    pub binding: Binding,
    pub scope: Scope,
}

impl Entry {
    pub const fn new(command: Command, binding: Binding) -> Self {
        Self { command, binding, scope: command.scope() }
    }
}

/// The default Penmail keybindings. Matches the historical `main.rs::on_key` table one-for-one.
pub const DEFAULT_BINDINGS: &[Entry] = &[
    Entry::new(Command::OpenSettings, Binding::cmd(',')),
    Entry::new(Command::AddMailbox, Binding::cmd_shift('n')),
    Entry::new(Command::OpenPalette, Binding::cmd('k')),
    Entry::new(Command::FocusSearch, Binding::cmd('f')),
    Entry::new(Command::FocusSearch, Binding::plain('/')),
    Entry::new(Command::CloseSearch, Binding::escape()),
    Entry::new(Command::Compose, Binding::cmd('n')),
    Entry::new(Command::Compose, Binding::plain('c')),
    Entry::new(Command::Reply, Binding::plain('r')),
    Entry::new(Command::ReplyAll, Binding::plain('a')),
    Entry::new(Command::Forward, Binding::plain('f')),
    Entry::new(Command::Undo, Binding::cmd('z')),
    Entry::new(Command::Undo, Binding::plain('z')),
    Entry::new(Command::NextMessage, Binding::plain('j')),
    Entry::new(Command::PrevMessage, Binding::plain('k')),
    Entry::new(Command::Archive, Binding::plain('e')),
    Entry::new(Command::Delete, Binding::plain('#')),
    Entry::new(Command::ToggleStar, Binding::plain('s')),
    Entry::new(Command::ToggleRead, Binding::plain('u')),
    Entry::new(Command::Move, Binding::plain('v')),
    Entry::new(Command::Snooze, Binding::plain('h')),
    Entry::new(Command::ToggleShortcuts, Binding::plain('?')),
    Entry::new(Command::GoInbox, Binding::chord('g', 'i')),
    Entry::new(Command::GoSnoozed, Binding::chord('g', 's')),
    Entry::new(Command::GoSent, Binding::chord('g', 't')),
    Entry::new(Command::GoDrafts, Binding::chord('g', 'd')),
    Entry::new(Command::GoArchive, Binding::chord('g', 'a')),
    Entry::new(Command::GoOutbox, Binding::chord('g', 'o')),
    Entry::new(Command::SyncAll, Binding::cmd('r')),
    Entry::new(Command::ToggleTheme, Binding::cmd_shift('l')),
    Entry::new(Command::ToggleReadingMode, Binding::cmd_shift('r')),
    Entry::new(Command::ToggleExpandThread, Binding::plain(';')),
    Entry::new(Command::ToggleExpandThread, Binding::plain('O')),
    Entry::new(Command::NextThreadMessage, Binding::plain('n')),
    Entry::new(Command::PrevThreadMessage, Binding::plain('p')),
    Entry::new(Command::ToggleThreadMessage, Binding::plain('o')),
    Entry::new(Command::LoadRemoteImages, Binding::plain('l')),
    Entry::new(Command::QuickLook, Binding::plain(' ')),
    Entry::new(Command::ToggleSidebar, Binding::cmd('\\')),
    Entry::new(Command::ToggleDensity, Binding::plain('V')),
    Entry::new(Command::ToggleSelect, Binding::plain('x')),
    Entry::new(Command::DismissBriefing, Binding::plain('d')),
    Entry::new(Command::GoNeedsReply, Binding::chord('g', 'n')),
    Entry::new(Command::GoStarred, Binding::chord('g', 'l')),
    Entry::new(Command::GoFollowUps, Binding::chord('g', 'f')),
    Entry::new(Command::ToggleMerged, Binding::chord('g', 'm')),
    Entry::new(Command::OpenAccountHud, Binding::cmd('0')),
    Entry::new(Command::JumpAllInboxes, Binding::cmd_shift('0')),
    Entry::new(Command::JumpAccount(1), Binding::cmd('1')),
    Entry::new(Command::JumpAccount(2), Binding::cmd('2')),
    Entry::new(Command::JumpAccount(3), Binding::cmd('3')),
    Entry::new(Command::JumpAccount(4), Binding::cmd('4')),
    Entry::new(Command::JumpAccount(5), Binding::cmd('5')),
    Entry::new(Command::JumpAccount(6), Binding::cmd('6')),
    Entry::new(Command::JumpAccount(7), Binding::cmd('7')),
    Entry::new(Command::JumpAccount(8), Binding::cmd('8')),
    Entry::new(Command::StartTriage, Binding::plain('T')),
    Entry::new(Command::Unsnooze, Binding::plain('H')),
    Entry::new(Command::Unsubscribe, Binding::plain('X')),
    Entry::new(Command::SaveSearch, Binding::cmd('s')),
    Entry::new(Command::ToggleSummary, Binding::plain('S')),
    // Package T additions (appended, never reordered):
    Entry::new(Command::NextMessage, Binding::down()),
    Entry::new(Command::PrevMessage, Binding::up()),
    Entry::new(Command::SelectAll, Binding::cmd('a')),
    Entry::new(Command::DeselectAll, Binding::cmd_shift('a')),
    Entry::new(Command::ExtendSelectionDown, Binding::shift_down()),
    Entry::new(Command::ExtendSelectionDown, Binding::plain('J')),
    Entry::new(Command::ExtendSelectionUp, Binding::shift_up()),
    Entry::new(Command::ExtendSelectionUp, Binding::plain('K')),
    // WP-8 text size zoom (global):
    Entry::new(Command::TextSizeIncrease, Binding::cmd('+')),
    Entry::new(Command::TextSizeIncrease, Binding::cmd('=')),
    Entry::new(Command::TextSizeIncrease, Binding::cmd_shift('=')),
    Entry::new(Command::TextSizeIncrease, Binding::cmd_shift('+')),
    Entry::new(Command::TextSizeDecrease, Binding::cmd('-')),
    Entry::new(Command::TextSizeReset, Binding::cmd('0')),
];

/// Superhuman-style preset: identical core triage with `h` snooze, `s` star, `g e` archive.
pub const SUPERHUMAN_BINDINGS: &[Entry] = &[
    Entry::new(Command::OpenSettings, Binding::cmd(',')),
    Entry::new(Command::AddMailbox, Binding::cmd_shift('n')),
    Entry::new(Command::OpenPalette, Binding::cmd('k')),
    Entry::new(Command::FocusSearch, Binding::cmd('f')),
    Entry::new(Command::FocusSearch, Binding::plain('/')),
    Entry::new(Command::CloseSearch, Binding::escape()),
    Entry::new(Command::Compose, Binding::cmd('n')),
    Entry::new(Command::Compose, Binding::plain('c')),
    Entry::new(Command::Reply, Binding::plain('r')),
    Entry::new(Command::ReplyAll, Binding::plain('a')),
    Entry::new(Command::Forward, Binding::plain('f')),
    Entry::new(Command::Undo, Binding::cmd('z')),
    Entry::new(Command::Undo, Binding::plain('z')),
    Entry::new(Command::NextMessage, Binding::plain('j')),
    Entry::new(Command::PrevMessage, Binding::plain('k')),
    Entry::new(Command::Archive, Binding::plain('e')),
    Entry::new(Command::Delete, Binding::plain('#')),
    Entry::new(Command::ToggleStar, Binding::plain('s')),
    Entry::new(Command::ToggleRead, Binding::plain('u')),
    Entry::new(Command::Move, Binding::plain('v')),
    Entry::new(Command::Snooze, Binding::plain('h')),
    Entry::new(Command::ToggleShortcuts, Binding::plain('?')),
    Entry::new(Command::GoInbox, Binding::chord('g', 'i')),
    Entry::new(Command::GoSnoozed, Binding::chord('g', 'h')),
    Entry::new(Command::GoSent, Binding::chord('g', 't')),
    Entry::new(Command::GoDrafts, Binding::chord('g', 'd')),
    Entry::new(Command::GoArchive, Binding::chord('g', 'e')),
    Entry::new(Command::GoOutbox, Binding::chord('g', 'o')),
    Entry::new(Command::SyncAll, Binding::cmd('r')),
    Entry::new(Command::ToggleTheme, Binding::cmd_shift('l')),
    Entry::new(Command::ToggleReadingMode, Binding::cmd_shift('r')),
    Entry::new(Command::ToggleExpandThread, Binding::plain(';')),
    Entry::new(Command::ToggleExpandThread, Binding::plain('O')),
    Entry::new(Command::NextThreadMessage, Binding::plain('n')),
    Entry::new(Command::PrevThreadMessage, Binding::plain('p')),
    Entry::new(Command::ToggleThreadMessage, Binding::plain('o')),
    Entry::new(Command::LoadRemoteImages, Binding::plain('l')),
    Entry::new(Command::QuickLook, Binding::plain(' ')),
    Entry::new(Command::ToggleSidebar, Binding::cmd('\\')),
    Entry::new(Command::ToggleDensity, Binding::plain('V')),
    Entry::new(Command::ToggleSelect, Binding::plain('x')),
    Entry::new(Command::DismissBriefing, Binding::plain('d')),
    Entry::new(Command::GoNeedsReply, Binding::chord('g', 'n')),
    Entry::new(Command::GoStarred, Binding::chord('g', 'l')),
    Entry::new(Command::GoFollowUps, Binding::chord('g', 'f')),
    Entry::new(Command::ToggleMerged, Binding::chord('g', 'm')),
    Entry::new(Command::OpenAccountHud, Binding::cmd('0')),
    Entry::new(Command::JumpAllInboxes, Binding::cmd_shift('0')),
    Entry::new(Command::JumpAccount(1), Binding::cmd('1')),
    Entry::new(Command::JumpAccount(2), Binding::cmd('2')),
    Entry::new(Command::JumpAccount(3), Binding::cmd('3')),
    Entry::new(Command::JumpAccount(4), Binding::cmd('4')),
    Entry::new(Command::JumpAccount(5), Binding::cmd('5')),
    Entry::new(Command::JumpAccount(6), Binding::cmd('6')),
    Entry::new(Command::JumpAccount(7), Binding::cmd('7')),
    Entry::new(Command::JumpAccount(8), Binding::cmd('8')),
    Entry::new(Command::StartTriage, Binding::plain('T')),
    Entry::new(Command::Unsnooze, Binding::plain('H')),
    Entry::new(Command::Unsubscribe, Binding::plain('X')),
    Entry::new(Command::SaveSearch, Binding::cmd('s')),
    Entry::new(Command::ToggleSummary, Binding::plain('S')),
    // Package T additions (appended, never reordered):
    Entry::new(Command::NextMessage, Binding::down()),
    Entry::new(Command::PrevMessage, Binding::up()),
    Entry::new(Command::SelectAll, Binding::cmd('a')),
    Entry::new(Command::DeselectAll, Binding::cmd_shift('a')),
    Entry::new(Command::ExtendSelectionDown, Binding::shift_down()),
    Entry::new(Command::ExtendSelectionDown, Binding::plain('J')),
    Entry::new(Command::ExtendSelectionUp, Binding::shift_up()),
    Entry::new(Command::ExtendSelectionUp, Binding::plain('K')),
    // WP-8 text size zoom (global):
    Entry::new(Command::TextSizeIncrease, Binding::cmd('+')),
    Entry::new(Command::TextSizeIncrease, Binding::cmd('=')),
    Entry::new(Command::TextSizeIncrease, Binding::cmd_shift('=')),
    Entry::new(Command::TextSizeIncrease, Binding::cmd_shift('+')),
    Entry::new(Command::TextSizeDecrease, Binding::cmd('-')),
    Entry::new(Command::TextSizeReset, Binding::cmd('0')),
];

/// Gmail-style preset: `b` snoozes, `g b` goes to Snoozed, `g a` goes to Archive.
pub const GMAIL_BINDINGS: &[Entry] = &[
    Entry::new(Command::OpenSettings, Binding::cmd(',')),
    Entry::new(Command::AddMailbox, Binding::cmd_shift('n')),
    Entry::new(Command::OpenPalette, Binding::cmd('k')),
    Entry::new(Command::FocusSearch, Binding::cmd('f')),
    Entry::new(Command::FocusSearch, Binding::plain('/')),
    Entry::new(Command::CloseSearch, Binding::escape()),
    Entry::new(Command::Compose, Binding::cmd('n')),
    Entry::new(Command::Compose, Binding::plain('c')),
    Entry::new(Command::Reply, Binding::plain('r')),
    Entry::new(Command::ReplyAll, Binding::plain('a')),
    Entry::new(Command::Forward, Binding::plain('f')),
    Entry::new(Command::Undo, Binding::cmd('z')),
    Entry::new(Command::Undo, Binding::plain('z')),
    Entry::new(Command::NextMessage, Binding::plain('j')),
    Entry::new(Command::PrevMessage, Binding::plain('k')),
    Entry::new(Command::Archive, Binding::plain('e')),
    Entry::new(Command::Delete, Binding::plain('#')),
    Entry::new(Command::ToggleStar, Binding::plain('s')),
    Entry::new(Command::ToggleRead, Binding::plain('u')),
    Entry::new(Command::Move, Binding::plain('v')),
    Entry::new(Command::Snooze, Binding::plain('b')),
    Entry::new(Command::ToggleShortcuts, Binding::plain('?')),
    Entry::new(Command::GoInbox, Binding::chord('g', 'i')),
    Entry::new(Command::GoSnoozed, Binding::chord('g', 'b')),
    Entry::new(Command::GoSent, Binding::chord('g', 't')),
    Entry::new(Command::GoDrafts, Binding::chord('g', 'd')),
    Entry::new(Command::GoArchive, Binding::chord('g', 'a')),
    Entry::new(Command::GoOutbox, Binding::chord('g', 'o')),
    Entry::new(Command::SyncAll, Binding::cmd('r')),
    Entry::new(Command::ToggleTheme, Binding::cmd_shift('l')),
    Entry::new(Command::ToggleReadingMode, Binding::cmd_shift('r')),
    Entry::new(Command::ToggleExpandThread, Binding::plain(';')),
    Entry::new(Command::ToggleExpandThread, Binding::plain('O')),
    Entry::new(Command::NextThreadMessage, Binding::plain('n')),
    Entry::new(Command::PrevThreadMessage, Binding::plain('p')),
    Entry::new(Command::ToggleThreadMessage, Binding::plain('o')),
    Entry::new(Command::LoadRemoteImages, Binding::plain('l')),
    Entry::new(Command::QuickLook, Binding::plain(' ')),
    Entry::new(Command::ToggleSidebar, Binding::cmd('\\')),
    Entry::new(Command::ToggleDensity, Binding::plain('V')),
    Entry::new(Command::ToggleSelect, Binding::plain('x')),
    Entry::new(Command::DismissBriefing, Binding::plain('d')),
    Entry::new(Command::GoNeedsReply, Binding::chord('g', 'n')),
    Entry::new(Command::GoStarred, Binding::chord('g', 'l')),
    Entry::new(Command::GoFollowUps, Binding::chord('g', 'f')),
    Entry::new(Command::ToggleMerged, Binding::chord('g', 'm')),
    Entry::new(Command::OpenAccountHud, Binding::cmd('0')),
    Entry::new(Command::JumpAllInboxes, Binding::cmd_shift('0')),
    Entry::new(Command::JumpAccount(1), Binding::cmd('1')),
    Entry::new(Command::JumpAccount(2), Binding::cmd('2')),
    Entry::new(Command::JumpAccount(3), Binding::cmd('3')),
    Entry::new(Command::JumpAccount(4), Binding::cmd('4')),
    Entry::new(Command::JumpAccount(5), Binding::cmd('5')),
    Entry::new(Command::JumpAccount(6), Binding::cmd('6')),
    Entry::new(Command::JumpAccount(7), Binding::cmd('7')),
    Entry::new(Command::JumpAccount(8), Binding::cmd('8')),
    Entry::new(Command::StartTriage, Binding::plain('T')),
    Entry::new(Command::Unsnooze, Binding::plain('H')),
    Entry::new(Command::Unsubscribe, Binding::plain('X')),
    Entry::new(Command::SaveSearch, Binding::cmd('s')),
    Entry::new(Command::ToggleSummary, Binding::plain('S')),
    // Package T additions (appended, never reordered):
    Entry::new(Command::NextMessage, Binding::down()),
    Entry::new(Command::PrevMessage, Binding::up()),
    Entry::new(Command::SelectAll, Binding::cmd('a')),
    Entry::new(Command::DeselectAll, Binding::cmd_shift('a')),
    Entry::new(Command::ExtendSelectionDown, Binding::shift_down()),
    Entry::new(Command::ExtendSelectionDown, Binding::plain('J')),
    Entry::new(Command::ExtendSelectionUp, Binding::shift_up()),
    Entry::new(Command::ExtendSelectionUp, Binding::plain('K')),
    // WP-8 text size zoom (global):
    Entry::new(Command::TextSizeIncrease, Binding::cmd('+')),
    Entry::new(Command::TextSizeIncrease, Binding::cmd('=')),
    Entry::new(Command::TextSizeIncrease, Binding::cmd_shift('=')),
    Entry::new(Command::TextSizeIncrease, Binding::cmd_shift('+')),
    Entry::new(Command::TextSizeDecrease, Binding::cmd('-')),
    Entry::new(Command::TextSizeReset, Binding::cmd('0')),
];

pub fn preset_entries(preset: Preset) -> &'static [Entry] {
    match preset {
        Preset::Penmail => DEFAULT_BINDINGS,
        Preset::Superhuman => SUPERHUMAN_BINDINGS,
        Preset::Gmail => GMAIL_BINDINGS,
    }
}

/// Compact persisted representation of a [`Keymap`] for the vault and `penmail.json`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedKeymap {
    #[serde(default)]
    pub preset: Preset,
    #[serde(default)]
    pub overrides: BTreeMap<String, Vec<Binding>>,
}
/// Active keymap built from a preset plus optional per-command overrides.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Keymap {
    preset: Preset,
    entries: Vec<Entry>,
}

impl Default for Keymap {
    fn default() -> Self {
        Self::for_preset(Preset::Penmail)
    }
}

impl Keymap {
    pub fn for_preset(preset: Preset) -> Self {
        Self { preset, entries: preset_entries(preset).to_vec() }
    }

    pub fn preset(&self) -> Preset {
        self.preset
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// Replaces the bindings for `command` with a single custom binding.
    pub fn rebind(&mut self, command: Command, binding: Binding) {
        self.entries.retain(|e| e.command != command);
        self.entries.push(Entry::new(command, binding));
    }

    /// Restores a single command to its preset defaults.
    pub fn reset_command(&mut self, command: Command) {
        self.entries.retain(|e| e.command != command);
        for &e in preset_entries(self.preset) {
            if e.command == command {
                self.entries.push(e);
            }
        }
    }

    /// Restores all commands to the active preset.
    pub fn reset_all(&mut self) {
        self.entries = preset_entries(self.preset).to_vec();
    }

    pub fn bindings_for(&self, command: Command) -> Vec<Binding> {
        self.entries.iter().filter(|e| e.command == command).map(|e| e.binding).collect()
    }

    /// Primary display binding for tooltips, shortcuts, and the command palette. When a command
    /// has both a Command-chord and a single plain key (for example `⌘N` and `C`), prefers the
    /// plain key so hints stay compact; a custom single binding is returned verbatim.
    pub fn primary_binding(&self, command: Command) -> Option<Binding> {
        let all = self.bindings_for(command);
        all.iter()
            .copied()
            .find(|b| matches!(b, Binding::Single { key: KeyMatch::Plain { .. } | KeyMatch::Down { .. } | KeyMatch::Up { .. } }))
            .or_else(|| all.into_iter().next())
    }

    /// Keycap tokens for tooltips and menus, honouring the active preset and custom overrides
    /// (for example `["E"]`, `["⌘\\"]`, `["⌘⇧R"]`, `["⇧S"]`, `["G", "B"]`).
    pub fn tooltip_caps(&self, command: Command) -> Vec<String> {
        let Some(b) = self.primary_binding(command) else {
            return Vec::new();
        };
        match b {
            Binding::Single { key: KeyMatch::Plain { ch: ' ' } } => vec!["Space".into()],
            Binding::Single { key: KeyMatch::Plain { ch } } if ch.is_ascii_uppercase() => vec![format!("⇧{ch}")],
            Binding::Single { key: KeyMatch::Plain { ch } } => vec![ch.to_ascii_uppercase().to_string()],
            Binding::Single { key: KeyMatch::Cmd { ch, shift: false } } => vec![format!("⌘{}", ch.to_ascii_uppercase())],
            Binding::Single { key: KeyMatch::Cmd { ch, shift: true } } => vec![format!("⌘⇧{}", ch.to_ascii_uppercase())],
            Binding::Single { key: KeyMatch::Escape } => vec!["Esc".into()],
            Binding::Single { key: KeyMatch::Down { shift: false } } => vec!["↓".into()],
            Binding::Single { key: KeyMatch::Down { shift: true } } => vec!["⇧↓".into()],
            Binding::Single { key: KeyMatch::Up { shift: false } } => vec!["↑".into()],
            Binding::Single { key: KeyMatch::Up { shift: true } } => vec!["⇧↑".into()],
            Binding::Chord { first, second } => {
                vec![first.to_ascii_uppercase().to_string(), second.to_ascii_uppercase().to_string()]
            }
        }
    }

    /// Space-separated shortcut label for the active preset (for example `"E"`, `"B"`, `"G B"`).
    pub fn shortcut_string(&self, command: Command) -> String {
        self.tooltip_caps(command).join(" ")
    }

    /// Preset default bindings for `command`.
    pub fn default_bindings_for(&self, command: Command) -> Vec<Binding> {
        preset_entries(self.preset).iter().filter(|e| e.command == command).map(|e| e.binding).collect()
    }

    /// Whether `command` differs from its active preset default.
    pub fn is_custom(&self, command: Command) -> bool {
        self.bindings_for(command) != self.default_bindings_for(command)
    }

    /// Other commands in the same scope sharing any binding with `command`.
    pub fn conflicts_for(&self, command: Command) -> Vec<Command> {
        let mine = self.bindings_for(command);
        let mut out = Vec::new();
        for (scope, binding, cmds) in self.conflicts() {
            if scope == command.scope() && mine.contains(&binding) && cmds.contains(&command) {
                for c in cmds {
                    if c != command && !out.contains(&c) {
                        out.push(c);
                    }
                }
            }
        }
        out
    }

    pub fn to_saved(&self) -> SavedKeymap {
        let mut overrides = BTreeMap::new();
        for cmd in Command::ALL {
            if self.is_custom(cmd) {
                overrides.insert(cmd.id().to_owned(), self.bindings_for(cmd));
            }
        }
        SavedKeymap { preset: self.preset, overrides }
    }

    pub fn from_saved(saved: &SavedKeymap) -> Self {
        let mut km = Self::for_preset(saved.preset);
        for (id, bindings) in &saved.overrides {
            if let Some(cmd) = Command::from_id(id)
                && !bindings.is_empty()
            {
                km.entries.retain(|e| e.command != cmd);
                for &b in bindings {
                    km.entries.push(Entry::new(cmd, b));
                }
            }
        }
        km
    }

    /// Finds the single-key command matching `ev` in `scope`.
    pub fn lookup(&self, ev: &KeyEvent, scope: Scope) -> Option<Command> {
        self.entries.iter().find_map(|e| {
            if e.scope != scope {
                return None;
            }
            match e.binding {
                Binding::Single { key: km } if km.matches(ev) => Some(e.command),
                _ => None,
            }
        })
    }

    /// Finds the two-key chord command for `(prefix, ev)` in `scope`.
    pub fn lookup_chord(&self, prefix: char, ev: &KeyEvent, scope: Scope) -> Option<Command> {
        let Key::Text(t) = &ev.key else { return None };
        let mut chars = t.chars();
        let ch = chars.next()?;
        if chars.next().is_some() {
            return None;
        }
        self.entries.iter().find_map(|e| {
            if e.scope != scope {
                return None;
            }
            match e.binding {
                Binding::Chord { first: a, second: b } if a == prefix && b == ch => Some(e.command),
                _ => None,
            }
        })
    }

    /// Returns the prefix character if `ev` starts any chord binding in `scope`.
    pub fn chord_prefix(&self, ev: &KeyEvent, scope: Scope) -> Option<char> {
        if ev.mods.cmd || ev.mods.ctrl || ev.mods.alt {
            return None;
        }
        let Key::Text(t) = &ev.key else { return None };
        let mut chars = t.chars();
        let ch = chars.next()?;
        if chars.next().is_some() {
            return None;
        }
        self.entries.iter().any(|e| e.scope == scope && matches!(e.binding, Binding::Chord { first: a, .. } if a == ch)).then_some(ch)
    }

    /// Returns every `(scope, binding)` bound to more than one distinct command.
    pub fn conflicts(&self) -> Vec<(Scope, Binding, Vec<Command>)> {
        let mut seen: HashMap<(Scope, Binding), Vec<Command>> = HashMap::new();
        for e in &self.entries {
            let list = seen.entry((e.scope, e.binding)).or_default();
            if !list.contains(&e.command) {
                list.push(e.command);
            }
        }
        seen.into_iter().filter(|(_, cmds)| cmds.len() > 1).map(|((scope, binding), cmds)| (scope, binding, cmds)).collect()
    }
}

/// Runs a resolved command against `AppState`. Returns `true` if the key event was handled.
pub fn execute(cmd: Command, s: &mut AppState, tx: &mut Tx) -> bool {
    let go = |s: &mut AppState, f: Folder| {
        s.search = TextEdit::new("");
        s.before_search = None;
        s.set_folder(f);
    };
    match cmd {
        Command::OpenSettings => s.open_settings(settings::Section::Account),
        Command::AddMailbox => s.open_add_account(),
        Command::OpenPalette => {
            s.account_hud = None;
            s.palette = Some(palette::Palette::new());
            tx.focus("palette-input", false);
        }
        Command::FocusSearch => {
            s.open_search_suggest();
            tx.focus("search", true);
        }
        Command::CloseSearch => {
            if s.inbox.is_bulk_active() {
                s.deselect_all();
                return true;
            }
            if s.search_ui.open && !s.searching() {
                s.close_search();
                return true;
            }
            return s.handle_escape();
        }
        Command::Compose => s.open_new_message_tx(tx),
        Command::Reply => s.open_answer(DraftKind::Reply),
        Command::ReplyAll => s.open_answer(DraftKind::ReplyAll),
        Command::Forward => s.open_answer(DraftKind::Forward),
        Command::Undo => return s.undo_last(),
        Command::NextMessage => {
            s.move_focus(1);
        }
        Command::PrevMessage => {
            s.move_focus(-1);
        }
        Command::Archive => s.archive(),
        Command::Delete => s.delete(),
        Command::ToggleStar => s.toggle_star(),
        Command::ToggleRead => s.toggle_read(),
        Command::Move => s.open_move(),
        Command::Snooze => s.open_snooze(),
        Command::ToggleShortcuts => {
            s.account_hud = None;
            s.shortcuts = true;
            s.shortcuts_filter = TextEdit::new("");
        }
        Command::GoInbox => go(s, Folder::AllInboxes),
        Command::GoSnoozed => go(s, Folder::Snoozed),
        Command::GoSent => go(s, Folder::Role(MailboxRole::Sent)),
        Command::GoDrafts => go(s, Folder::Role(MailboxRole::Drafts)),
        Command::GoArchive => go(s, Folder::Role(MailboxRole::Archive)),
        Command::GoOutbox => go(s, Folder::Outbox),
        Command::SyncAll => s.start_check_all(),
        Command::ToggleTheme => s.toggle_theme(tx),
        Command::ToggleReadingMode => s.toggle_reading_mode(),
        Command::ToggleExpandThread => s.toggle_expand_thread(),
        Command::NextThreadMessage => return s.step_thread_message(1, tx),
        Command::PrevThreadMessage => return s.step_thread_message(-1, tx),
        Command::ToggleThreadMessage => return s.toggle_focused_thread_item(tx),
        Command::LoadRemoteImages => {
            if s.body.blocked_images > 0 && !s.remote_images_allowed() {
                s.load_remote_images_once();
            } else {
                return false;
            }
        }
        Command::QuickLook => {
            if !s.reader.file_attachments().is_empty() {
                s.open_quick_look(0);
            } else {
                return false;
            }
        }
        Command::ToggleSidebar => s.toggle_sidebar(),
        Command::ToggleDensity => s.toggle_density(),
        Command::ToggleSelect => {
            if let Some(sel) = s.selected
                && let Some(it) = s.items.get(sel)
            {
                let id = it.meta.id.clone();
                let vis = s.visible();
                let vis_pos = vis.iter().position(|&v| v == sel).unwrap_or(0);
                s.toggle_bulk_select(id, vis_pos);
            }
        }
        Command::DismissBriefing => {
            if s.folder == Folder::AllInboxes && s.inbox.show_briefing && !s.inbox.briefing_dismissed {
                s.dismiss_briefing();
            } else {
                return false;
            }
        }
        Command::GoNeedsReply => go(s, Folder::NeedsReply),
        Command::GoStarred => go(s, Folder::Starred),
        Command::GoFollowUps => go(s, Folder::SmartView(pm_store::SmartView::FollowUps)),
        Command::ToggleMerged => s.toggle_merged_mode(),
        Command::OpenAccountHud => s.open_account_hud(),
        Command::JumpAllInboxes => s.jump_to_account_slot(0),
        Command::JumpAccount(n) => s.jump_to_account_slot(n as usize),
        Command::StartTriage => s.start_triage(),
        Command::Unsnooze => s.unsnooze_selected(),
        Command::Unsubscribe => s.unsubscribe_current(tx),
        Command::SaveSearch => {
            if !s.searching() && !s.search_ui.open {
                return false;
            }
            s.save_current_search();
        }
        Command::ToggleSummary => return s.toggle_ai_summary(),
        Command::SelectAll => {
            if tx.text_focused() || (s.search_ui.open && !s.searching()) {
                return false;
            }
            s.select_all_visible();
        }
        Command::DeselectAll => {
            if tx.text_focused() || !s.inbox.is_bulk_active() {
                return false;
            }
            s.deselect_all();
        }
        Command::ExtendSelectionDown => {
            if tx.text_focused() || (s.search_ui.open && !s.searching()) {
                return false;
            }
            s.extend_bulk_select(1);
        }
        Command::ExtendSelectionUp => {
            if tx.text_focused() || (s.search_ui.open && !s.searching()) {
                return false;
            }
            s.extend_bulk_select(-1);
        }
        Command::TextSizeIncrease => s.increase_text_size(),
        Command::TextSizeDecrease => s.decrease_text_size(),
        Command::TextSizeReset => s.reset_text_size(),
    }
    true
}

/// Top-level key handler using the active keymap on `AppState` (preset from onboarding-07 or
/// Settings > Keyboard, plus any custom overrides).
pub fn handle(s: &mut AppState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let km = s.keymap.clone();
    handle_with(&km, s, ev, tx)
}

/// Top-level key handler parameterized by a [`Keymap`] so presets and custom overrides can swap
/// bindings without changing dispatch logic.
pub fn handle_with(keymap: &Keymap, s: &mut AppState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    // Sample runs (headless recordings): F11 plays a mailbox connecting, F12 a new message.
    if s.sample && ev.key == Key::Function(11) {
        if let Some(a) = s.accounts.last() {
            let n = s.fx.next();
            s.fx.connected = Some((a.id.clone(), n));
        }
        return true;
    }
    if s.sample && ev.key == Key::Function(12) {
        if s.reload_arrivals() {
            // At the top of the list, new mail slides in where the reader is looking; scrolled
            // down, the anchor holds and nothing jumps.
            tx.scroll_to("list-scroll", 0.0, 0.0);
        }
        return true;
    }
    if s.phase == Phase::Welcome && ev.key == Key::Enter && !ev.mods.cmd {
        return false;
    }
    if s.limit.is_some() || s.confirm_sign_out || s.vault.needs_screen() || s.approval.is_some() {
        return false;
    }
    if let Some(handled) = crate::onboarding::on_key(s, ev, tx) {
        return handled;
    }
    if s.phase == Phase::Inbox
        && let Some(cmd) = keymap.lookup(ev, Scope::Global)
    {
        // At default 100 % text size in the main inbox, let ⌘0 fall through to OpenAccountHud.
        let fallthrough_hud = cmd == Command::TextSizeReset
            && s.text_scale_pct() == crate::settings::TEXT_SCALE_DEFAULT
            && s.settings.is_none()
            && s.compose.is_none()
            && s.sheet.is_none()
            && s.palette.is_none()
            && s.account_hud.is_none();
        if !fallthrough_hud {
            return execute(cmd, s, tx);
        }
    } else if s.phase != Phase::Inbox
        && let Some(cmd @ (Command::TextSizeIncrease | Command::TextSizeDecrease | Command::TextSizeReset)) =
            keymap.lookup(ev, Scope::Global)
    {
        return execute(cmd, s, tx);
    }
    if s.settings.is_some() {
        return false;
    }
    if s.phase != Phase::Inbox || s.sheet.is_some() || s.palette.is_some() || s.sys.reauth.is_some() || s.sys.cert_inspect.is_some() {
        return false;
    }
    if s.compose.is_some() {
        return crate::ui::compose::compose_key(s, ev, tx);
    }
    if s.shortcuts {
        if matches!(ev.key, Key::Escape) {
            if !s.shortcuts_filter.text.is_empty() {
                s.shortcuts_filter = TextEdit::new("");
            } else {
                s.shortcuts = false;
            }
            return true;
        }
        if ev.key == Key::Text("?".into()) && s.shortcuts_filter.text.is_empty() {
            s.shortcuts = false;
            return true;
        }
        if ev.key == Key::Text("/".into()) && !ev.mods.cmd && !ev.mods.ctrl && !ev.mods.alt {
            tx.focus("shortcuts-filter", true);
            return true;
        }
        return false;
    }
    if let Some(sel) = s.account_hud {
        let total = s.accounts.len() + 1;
        match &ev.key {
            Key::Escape => {
                s.account_hud = None;
                return true;
            }
            Key::Down => {
                s.account_hud = Some((sel + 1) % total);
                return true;
            }
            Key::Up => {
                s.account_hud = Some((sel + total - 1) % total);
                return true;
            }
            Key::Enter => {
                s.jump_to_account_slot(sel);
                return true;
            }
            Key::Command(ch) if ch.is_ascii_digit() => {
                let d = (*ch as u8 - b'0') as usize;
                if d <= 8 {
                    s.jump_to_account_slot(d);
                    return true;
                }
            }
            Key::Text(t) if !ev.mods.cmd && !ev.mods.ctrl && !ev.mods.alt => match t.as_str() {
                "j" => {
                    s.account_hud = Some((sel + 1) % total);
                    return true;
                }
                "k" => {
                    s.account_hud = Some((sel + total - 1) % total);
                    return true;
                }
                _ if t.len() == 1 && t.as_bytes()[0].is_ascii_digit() => {
                    let d = (t.as_bytes()[0] - b'0') as usize;
                    if d <= 8 {
                        s.jump_to_account_slot(d);
                        return true;
                    }
                }
                _ => {}
            },
            _ => {}
        }
        return false;
    }
    if s.triage.is_some() {
        if ev.is_command('k') {
            return execute(Command::OpenPalette, s, tx);
        }
        if ev.key == Key::Text("?".into()) && !ev.mods.cmd {
            return execute(Command::ToggleShortcuts, s, tx);
        }
        let plain = !ev.mods.cmd && !ev.mods.ctrl && !ev.mods.alt;
        match &ev.key {
            Key::Escape => {
                s.exit_triage();
                return true;
            }
            Key::Text(t) if plain => match t.as_str() {
                "e" | "E" => {
                    s.triage_archive();
                    return true;
                }
                "r" | "R" => {
                    s.triage_reply();
                    return true;
                }
                "s" | "S" | "h" => {
                    s.triage_snooze(None);
                    return true;
                }
                "u" => {
                    s.unsubscribe_current(tx);
                    return true;
                }
                "U" => {
                    s.triage_keep_unread();
                    return true;
                }
                "j" | "J" => {
                    s.triage_next();
                    return true;
                }
                "k" | "K" => {
                    s.triage_prev();
                    return true;
                }
                "o" | "O" => {
                    if let Some(tr) = s.triage.as_mut() {
                        tr.expanded_earlier = !tr.expanded_earlier;
                    }
                    return true;
                }
                "z" | "Z" => return s.triage_undo(),
                _ => {}
            },
            _ if ev.is_command('z') => return s.triage_undo(),
            _ => {}
        }
        return false;
    }
    if s.reader.quick_look.is_some() {
        return handle_quick_look_key(s, ev);
    }
    if s.reader.reading_mode.is_some() {
        return handle_reading_mode_key(s, ev);
    }
    if s.reader.overflow_open && ev.key == Key::Escape {
        s.reader.overflow_open = false;
        return true;
    }
    if s.search_ui.open || s.searching() {
        // ⌥1..⌥4 runs saved searches 1..4 in Search Suggest.
        if ev.mods.alt
            && !ev.mods.cmd
            && let Key::Text(t) = &ev.key
            && let Ok(n @ 1..=4) = t.parse::<usize>()
            && let Some(saved) = s.search_ui.saved.get(n - 1).cloned()
        {
            s.search_for(&saved.query);
            return true;
        }
        // Enter on Search results opens the selected thread (when focus is not in search input).
        if s.searching() && !s.items.is_empty() && ev.key == Key::Enter && !ev.mods.cmd {
            s.open_thread_from_search();
            return true;
        }
        // Enter on Search no-results with Did-You-Mean runs the suggested spelling correction.
        if s.searching()
            && s.items.is_empty()
            && ev.key == Key::Enter
            && !ev.mods.cmd
            && let Some(sug) = s.search_ui.did_you_mean.clone()
        {
            s.search_ui.scope_account = None;
            s.search_ui.inbox_only = false;
            s.search_for(&sug.query);
            return true;
        }
    }
    if s.go_chord {
        s.go_chord = false;
        if let Some(cmd) = keymap.lookup_chord('g', ev, Scope::Inbox) {
            return execute(cmd, s, tx);
        }
    }
    if ev.key == Key::Enter && !ev.mods.cmd && !ev.mods.ctrl && !ev.mods.alt && s.toggle_focused_thread_item(tx) {
        return true;
    }
    if let Some(cmd) = keymap.lookup(ev, Scope::Inbox) {
        return execute(cmd, s, tx);
    }
    if !ev.mods.cmd
        && !ev.mods.ctrl
        && !ev.mods.alt
        && let Key::Text(t) = &ev.key
    {
        match t.as_str() {
            "1" => return s.open_quick_reply(0),
            "2" => return s.open_quick_reply(1),
            "3" => return s.open_quick_reply(2),
            _ => {}
        }
    }
    if keymap.chord_prefix(ev, Scope::Inbox) == Some('g') {
        s.go_chord = true;
        return true;
    }
    false
}

pub fn handle_quick_look_key_layer(s: &mut AppState, ev: &KeyEvent, _tx: &mut Tx) -> bool {
    handle_quick_look_key(s, ev)
}

fn handle_quick_look_key(s: &mut AppState, ev: &KeyEvent) -> bool {
    let count = s.reader.file_attachments().len();
    match &ev.key {
        Key::Escape => {
            s.close_quick_look();
            true
        }
        Key::Text(t) if t == " " => {
            s.close_quick_look();
            true
        }
        Key::Right => {
            if let Some(ql) = s.reader.quick_look.as_mut() {
                ql.next_file(count);
            }
            true
        }
        Key::Left => {
            if let Some(ql) = s.reader.quick_look.as_mut() {
                ql.prev_file(count);
            }
            true
        }
        Key::Down => {
            if let Some(ql) = s.reader.quick_look.as_mut()
                && ql.page + 1 < ql.total_pages
            {
                ql.page += 1;
            }
            true
        }
        Key::Up => {
            if let Some(ql) = s.reader.quick_look.as_mut() {
                ql.page = ql.page.saturating_sub(1);
            }
            true
        }
        Key::Text(t) if t == "+" || t == "=" => {
            if let Some(ql) = s.reader.quick_look.as_mut() {
                ql.zoom_in();
            }
            true
        }
        Key::Text(t) if t == "-" => {
            if let Some(ql) = s.reader.quick_look.as_mut() {
                ql.zoom_out();
            }
            true
        }
        _ => false,
    }
}

fn handle_reading_mode_key(s: &mut AppState, ev: &KeyEvent) -> bool {
    if ev.is_command('r') && ev.mods.shift {
        s.exit_reading_mode();
        return true;
    }
    if ev.mods.cmd || ev.mods.ctrl || ev.mods.alt {
        return false;
    }
    match &ev.key {
        Key::Escape => {
            s.exit_reading_mode();
            true
        }
        Key::Down => {
            if let Some(rm) = s.reader.reading_mode.as_mut() {
                rm.scroll_step(0.15);
            }
            true
        }
        Key::Up => {
            if let Some(rm) = s.reader.reading_mode.as_mut() {
                rm.scroll_step(-0.15);
            }
            true
        }
        Key::Text(t) if t == "j" => {
            if let Some(rm) = s.reader.reading_mode.as_mut() {
                rm.scroll_step(0.15);
            }
            true
        }
        Key::Text(t) if t == "k" => {
            if let Some(rm) = s.reader.reading_mode.as_mut() {
                rm.scroll_step(-0.15);
            }
            true
        }
        Key::Text(t) if t == "+" || t == "=" => {
            if let Some(rm) = s.reader.reading_mode.as_mut() {
                rm.increase_font();
            }
            true
        }
        Key::Text(t) if t == "-" => {
            if let Some(rm) = s.reader.reading_mode.as_mut() {
                rm.decrease_font();
            }
            true
        }
        Key::Text(t) if t == "e" => {
            s.exit_reading_mode();
            s.archive();
            true
        }
        Key::Text(t) if t == "r" => {
            s.exit_reading_mode();
            s.open_answer(DraftKind::Reply);
            true
        }
        Key::Text(t) if t == "s" => {
            s.toggle_star();
            true
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use rune::Mods;

    use super::*;

    fn plain_ev(s: &str) -> KeyEvent {
        KeyEvent { key: Key::Text(s.into()), mods: Mods::default() }
    }

    fn cmd_ev(c: char, shift: bool) -> KeyEvent {
        KeyEvent { key: Key::Command(c), mods: Mods { cmd: true, shift, ..Mods::default() } }
    }

    #[test]
    fn default_keymap_has_no_conflicts_and_matches_core_bindings() {
        let km = Keymap::default();
        assert!(km.conflicts().is_empty());
        assert_eq!(km.lookup(&cmd_ev(',', false), Scope::Global), Some(Command::OpenSettings));
        assert_eq!(km.lookup(&cmd_ev('n', true), Scope::Inbox), Some(Command::AddMailbox));
        assert_eq!(km.lookup(&cmd_ev('n', false), Scope::Inbox), Some(Command::Compose));
        assert_eq!(km.lookup(&cmd_ev('k', false), Scope::Inbox), Some(Command::OpenPalette));
        assert_eq!(km.lookup(&cmd_ev('f', false), Scope::Inbox), Some(Command::FocusSearch));
        assert_eq!(km.lookup(&plain_ev("/"), Scope::Inbox), Some(Command::FocusSearch));
        assert_eq!(km.lookup(&plain_ev("e"), Scope::Inbox), Some(Command::Archive));
        assert_eq!(km.lookup(&plain_ev("#"), Scope::Inbox), Some(Command::Delete));
        assert_eq!(km.lookup(&plain_ev("h"), Scope::Inbox), Some(Command::Snooze));
        assert_eq!(km.lookup_chord('g', &plain_ev("i"), Scope::Inbox), Some(Command::GoInbox));
        assert_eq!(km.lookup_chord('g', &plain_ev("s"), Scope::Inbox), Some(Command::GoSnoozed));
        assert_eq!(km.lookup_chord('g', &plain_ev("t"), Scope::Inbox), Some(Command::GoSent));
        assert_eq!(km.lookup_chord('g', &plain_ev("d"), Scope::Inbox), Some(Command::GoDrafts));
        assert_eq!(km.lookup_chord('g', &plain_ev("a"), Scope::Inbox), Some(Command::GoArchive));
        assert_eq!(km.chord_prefix(&plain_ev("g"), Scope::Inbox), Some('g'));
    }

    #[test]
    fn presets_swap_bindings_cleanly_without_conflicts() {
        for preset in Preset::ALL {
            let km = Keymap::for_preset(preset);
            assert!(km.conflicts().is_empty(), "{preset:?} has conflicts");
        }
        let gmail = Keymap::for_preset(Preset::Gmail);
        assert_eq!(gmail.lookup(&plain_ev("b"), Scope::Inbox), Some(Command::Snooze));
        assert_eq!(gmail.lookup(&plain_ev("h"), Scope::Inbox), None);
        assert_eq!(gmail.lookup_chord('g', &plain_ev("b"), Scope::Inbox), Some(Command::GoSnoozed));

        let sh = Keymap::for_preset(Preset::Superhuman);
        assert_eq!(sh.lookup_chord('g', &plain_ev("h"), Scope::Inbox), Some(Command::GoSnoozed));
        assert_eq!(sh.lookup_chord('g', &plain_ev("e"), Scope::Inbox), Some(Command::GoArchive));
    }

    #[test]
    fn rebind_detects_conflicts_and_resets() {
        let mut km = Keymap::default();
        km.rebind(Command::Snooze, Binding::plain('s'));
        let conflicts = km.conflicts();
        assert_eq!(conflicts.len(), 1);
        assert_eq!(conflicts[0].0, Scope::Inbox);
        assert_eq!(conflicts[0].1, Binding::plain('s'));
        assert!(conflicts[0].2.contains(&Command::ToggleStar));
        assert!(conflicts[0].2.contains(&Command::Snooze));

        km.reset_command(Command::Snooze);
        assert!(km.conflicts().is_empty());
        assert_eq!(km.bindings_for(Command::Snooze), vec![Binding::plain('h')]);
    }

    #[test]
    fn caps_format_bindings() {
        assert_eq!(Binding::cmd_shift('n').caps(), vec!["⌘", "⇧", "N"]);
        assert_eq!(Binding::cmd('k').caps(), vec!["⌘", "K"]);
        assert_eq!(Binding::chord('g', 'i').caps(), vec!["G", "I"]);
        assert_eq!(Binding::escape().caps(), vec!["Esc"]);
        assert_eq!(Binding::cmd('a').caps(), vec!["⌘", "A"]);
        assert_eq!(Binding::cmd_shift('a').caps(), vec!["⌘", "⇧", "A"]);
        assert_eq!(Binding::shift_down().caps(), vec!["⇧", "↓"]);
        assert_eq!(Binding::shift_up().caps(), vec!["⇧", "↑"]);
    }

    #[test]
    fn multi_select_commands_present_in_all_three_presets() {
        let down = |shift| KeyEvent { key: Key::Down, mods: Mods { shift, ..Mods::default() } };
        let up = |shift| KeyEvent { key: Key::Up, mods: Mods { shift, ..Mods::default() } };
        let shift_j = KeyEvent { key: Key::Text("J".into()), mods: Mods { shift: true, ..Mods::default() } };
        let shift_k = KeyEvent { key: Key::Text("K".into()), mods: Mods { shift: true, ..Mods::default() } };
        for preset in Preset::ALL {
            let km = Keymap::for_preset(preset);
            assert!(km.conflicts().is_empty(), "{preset:?} conflicts");
            assert_eq!(km.lookup(&cmd_ev('a', false), Scope::Inbox), Some(Command::SelectAll));
            assert_eq!(km.lookup(&cmd_ev('a', true), Scope::Inbox), Some(Command::DeselectAll));
            assert_eq!(km.lookup(&down(true), Scope::Inbox), Some(Command::ExtendSelectionDown));
            assert_eq!(km.lookup(&up(true), Scope::Inbox), Some(Command::ExtendSelectionUp));
            assert_eq!(km.lookup(&shift_j, Scope::Inbox), Some(Command::ExtendSelectionDown));
            assert_eq!(km.lookup(&shift_k, Scope::Inbox), Some(Command::ExtendSelectionUp));
            assert_eq!(km.lookup(&down(false), Scope::Inbox), Some(Command::NextMessage));
            assert_eq!(km.lookup(&up(false), Scope::Inbox), Some(Command::PrevMessage));
        }
    }
}
