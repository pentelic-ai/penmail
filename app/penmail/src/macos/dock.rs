//! macOS Dock badge (`NSApplication.dockTile` + Rune `WindowHandle::set_taskbar`).
//!
//! Matches `states-08-macos-notifications-menu-bar`:
//! - Auth paused / sync error: `"!"`
//! - Needs reply (default, falling back to unread until Package A's count is wired)
//! - All unread (optional)
//! - Inbox zero / Off: clear

use std::sync::Mutex;

use super::notify::DockBadgeMode;

/// Computed Dock badge state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DockBadge {
    Clear,
    Count(u32),
    AuthAlert,
}

impl DockBadge {
    pub fn label(self) -> Option<String> {
        match self {
            Self::Clear => None,
            Self::Count(0) => None,
            Self::Count(n) => Some(n.to_string()),
            Self::AuthAlert => Some("!".into()),
        }
    }
}

/// Computes the Dock badge from sync errors, badge mode, optional Needs-reply count, and unread count.
/// When `needs_reply` is `None` (before Package A merges its Needs-reply counter), `NeedsReply`
/// mode falls back to `unread`.
pub fn compute(mode: DockBadgeMode, needs_reply: Option<u32>, unread: u32, has_sync_error: bool) -> DockBadge {
    if has_sync_error {
        return DockBadge::AuthAlert;
    }
    let count = match mode {
        DockBadgeMode::Off => 0,
        DockBadgeMode::AllUnread => unread,
        DockBadgeMode::NeedsReply => needs_reply.unwrap_or(unread),
    };
    if count == 0 { DockBadge::Clear } else { DockBadge::Count(count) }
}

static MAIN_WINDOW: Mutex<Option<rune::WindowHandle>> = Mutex::new(None);

/// Stores the main window handle so Dock badge updates can drive `WindowHandle::set_taskbar`.
pub fn set_window(handle: Option<rune::WindowHandle>) {
    if let Ok(mut slot) = MAIN_WINDOW.lock() {
        *slot = handle;
    }
}

/// Applies `badge` to the macOS Dock icon (and Rune taskbar state). No-op in headless/test runs.
pub fn apply(badge: DockBadge) {
    if rune::is_headless() || cfg!(test) {
        return;
    }
    if let Ok(slot) = MAIN_WINDOW.lock()
        && let Some(win) = slot.as_ref()
    {
        let taskbar = match badge {
            DockBadge::Count(n) if n > 0 => {
                rune::Taskbar::new().badge(n, format!("{n} message{} awaiting attention", if n == 1 { "" } else { "s" }))
            }
            DockBadge::AuthAlert => rune::Taskbar::new().progress(rune::TaskbarProgress::Paused),
            _ => rune::Taskbar::new(),
        };
        win.set_taskbar(taskbar);
    }
    #[cfg(target_os = "macos")]
    mac::set_dock_label(badge.label().as_deref());
}

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
mod mac {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSApplication;
    use objc2_foundation::NSString;

    pub(super) fn set_dock_label(label: Option<&str>) {
        let Some(mtm) = MainThreadMarker::new() else { return };
        let app = NSApplication::sharedApplication(mtm);
        let tile = app.dockTile();
        match label {
            Some(text) if !text.is_empty() => tile.setBadgeLabel(Some(&NSString::from_str(text))),
            _ => tile.setBadgeLabel(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dock_badge_covers_all_four_states_08_variants() {
        // Needs reply (default) with A's count present
        assert_eq!(compute(DockBadgeMode::NeedsReply, Some(7), 24, false).label().as_deref(), Some("7"));
        // Needs reply fallback to unread when A's count isn't provided
        assert_eq!(compute(DockBadgeMode::NeedsReply, None, 24, false).label().as_deref(), Some("24"));
        // All unread
        assert_eq!(compute(DockBadgeMode::AllUnread, Some(7), 24, false).label().as_deref(), Some("24"));
        // Auth paused takes precedence
        assert_eq!(compute(DockBadgeMode::NeedsReply, Some(7), 24, true).label().as_deref(), Some("!"));
        // Inbox zero / clear
        assert_eq!(compute(DockBadgeMode::NeedsReply, Some(0), 0, false).label(), None);
        // Off
        assert_eq!(compute(DockBadgeMode::Off, Some(7), 24, false).label(), None);
    }
}
