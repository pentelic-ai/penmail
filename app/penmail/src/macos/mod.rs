//! macOS integration (Package G): native notifications, Dock badge, menu bar extra,
//! app menus, context menus, cross-account drag-and-drop, `mailto:` URL handling and Services.

pub mod dock;
pub mod drag;
pub mod menus;
pub mod notify;
#[cfg(target_os = "macos")]
pub mod quicklook;
pub mod reachability;
pub mod services;
pub mod tray;

use std::collections::{HashMap, HashSet};

use pm_core::{MessageId, ThreadId};

/// Package G's UI and platform state, embedded as one additive field on `AppState`.
#[derive(Clone, Debug, Default)]
pub struct MacosState {
    /// Notification preferences (persisted locally under `pref.notify.config`).
    pub notify: notify::NotifyPrefs,
    /// System notification permission status from `UNUserNotificationCenter`.
    pub notify_permission: notify::PermissionState,
    /// Inline "Add VIP sender or domain" field in Settings > Notifications, when open.
    pub vip_input: Option<rune::TextEdit>,
    /// Sequence counter bumped on "Send test banner" so the live preview pulses.
    pub test_banner_seq: u64,
    /// Active floating context menu (message row, sidebar item, or plain-text reader link).
    pub context_menu: Option<menus::ContextMenu>,
    /// Active drag-and-drop session (message row to folder, or sidebar folder reorder).
    pub drag: drag::DragState,
    /// Menu bar extra popover state (filter, hovered row, open flag, headless preview mode).
    pub menubar: tray::MenubarUi,
    /// Muted threads (silences notifications; persisted under `pref.notify.muted_threads`).
    pub muted_threads: HashSet<ThreadId>,
    /// Blocked sender addresses (lowercased; persisted under `pref.notify.blocked_senders`).
    pub blocked_senders: HashSet<String>,
    /// Local labels per message id (for the context menu Label submenu).
    pub message_labels: HashMap<MessageId, Vec<String>>,
    /// A cross-account drop being copied (IMAP APPEND / provider upload) before the source archives.
    pub copy_progress: Option<drag::CopyProgress>,
    /// Last Dock badge pushed to AppKit (prevents redundant updates).
    pub last_dock_badge: Option<Option<String>>,
    /// Last status-item title pushed to macOS tray.
    pub last_tray_title: Option<String>,
    /// Last menu bar signature pushed to AppKit.
    pub last_menu_sig: Option<menus::MenuSignature>,
}
