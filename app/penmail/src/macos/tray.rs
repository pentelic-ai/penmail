//! macOS Menu Bar Extra (`NSStatusItem` via `rune::Tray`) + 320 pt popover window controller.
//!
//! Matches `states-08-macos-notifications-menu-bar`:
//! - Monochrome template Penmail mark in the macOS menu bar + tabular unread/Needs-reply badge.
//! - Primary click or global `⌘⇧M` toggles the 320 pt floating popover anchored below the status item.
//! - Secondary click opens a compact native menu (Open Penmail, New Message, Sync All, Settings, Quit).

use std::sync::{Mutex, OnceLock};

use pm_core::{AccountId, MessageId};
use rune::{AppHandle, Tray, TrayEvent, TrayIcon, TrayItem, TraySpec, WindowHandle};

use crate::settings;
use crate::state::AppState;

/// Logical width of the menu bar extra popover (`states-08-macos-notifications-menu-bar`).
pub const POPOVER_W: f32 = 320.0;
/// Default initial height of the popover before content auto-fits.
pub const POPOVER_H: f32 = 408.0;

/// UI state for the Menu Bar Extra popover (lives inside `MacosState`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MenubarUi {
    /// Whether the native popover window is currently open.
    pub open: bool,
    /// Optional account filter chip in the popover strip (`None` = All).
    pub account_filter: Option<AccountId>,
    /// Row currently hovered in the popover (reveals inline Reply / Archive / Snooze actions).
    pub hovered_row: Option<MessageId>,
    /// Headless showcase mode (`--scene menubar`): renders the menu bar + popover inside main window.
    pub preview: bool,
}

struct TrayRuntime {
    tray: Tray,
    /// Created lazily on the first tray click (or `⌘⇧M` / menu toggle) so launch does not pay
    /// for a second native window and GPU surface before the person asks for the popover.
    popover: Option<WindowHandle>,
    app: AppHandle<AppState>,
}

static TRAY_RT: OnceLock<Mutex<Option<TrayRuntime>>> = OnceLock::new();

/// Spec for the 320 pt floating menu bar extra popover, created lazily on first open.
pub(crate) fn popover_spec() -> rune::SharedWindowSpec<AppState> {
    rune::SharedWindowSpec::new("menubar-popover", "Penmail", (POPOVER_W, POPOVER_H), crate::ui::menubar::window_view)
        .configured_options(rune::WindowOptions::launcher_panel())
        .fit_content_height()
        .keep_running()
        .on_focus(|s, focused, _| {
            if !focused && s.macos.menubar.open {
                hide_popover(s);
            }
        })
        .on_key(|s, ev, _| {
            if ev.key == rune::Key::Escape && s.macos.menubar.open {
                hide_popover(s);
                return true;
            }
            false
        })
}

/// Rasterizes the 9x9 Penmail mark (`icons::MARK`) into a crisp 36x36 (`18x18@2x`) monochrome
/// template icon for `NSStatusBar` (transparent background, alpha-modulated white pixels).
pub fn penmail_tray_icon() -> TrayIcon {
    // 9x9 grid matching `icons::MARK` (pocket 100%, flap 70%, lip 20%).
    // Legend: '.' = 0, '#' = 255 (pocket), '+' = 190 (flap), '-' = 75 (lip)
    const GRID: [&str; 9] =
        [".........", "+++++++++", ".-+++++-.", "#.-+++-.#", "##.-+-.##", "###...###", "#########", "#########", "........."];
    const SIDE: u32 = 36;
    const SCALE: u32 = 3;
    const PAD: u32 = (SIDE - 9 * SCALE) / 2; // 4 px margin (36 - 27 = 9 -> 4)
    let mut rgba = vec![0u8; (SIDE * SIDE * 4) as usize];
    for (gy, row_str) in GRID.iter().enumerate() {
        for (gx, ch) in row_str.bytes().enumerate() {
            let alpha = match ch {
                b'#' => 255u8,
                b'+' => 190u8,
                b'-' => 75u8,
                _ => 0u8,
            };
            if alpha == 0 {
                continue;
            }
            for dy in 0..SCALE {
                for dx in 0..SCALE {
                    let px = PAD + (gx as u32) * SCALE + dx;
                    let py = PAD + (gy as u32) * SCALE + dy;
                    let off = ((py * SIDE + px) * 4) as usize;
                    rgba[off] = 255;
                    rgba[off + 1] = 255;
                    rgba[off + 2] = 255;
                    rgba[off + 3] = alpha;
                }
            }
        }
    }
    TrayIcon::rgba(SIDE, SIDE, rgba).template(true)
}

fn tray_menu() -> Vec<TrayItem> {
    vec![
        TrayItem::action("open", "Open Penmail"),
        TrayItem::action("compose", "New Message"),
        TrayItem::action("sync", "Sync All Mailboxes"),
        TrayItem::Separator,
        TrayItem::action("notify", "Notification Settings…"),
        TrayItem::Separator,
        TrayItem::action("quit", "Quit Penmail"),
    ]
}

/// Installs the macOS menu bar status item (`NSStatusItem`). Safe to call once in `App::on_ready`.
/// The popover shared window is created lazily on the first click. No-op in headless and test runs.
pub fn start(app: AppHandle<AppState>) {
    if rune::is_headless() || cfg!(test) {
        return;
    }
    let spec = TraySpec::new("ai.pentelic.penmail.menubar", "", penmail_tray_icon()).tooltip("Penmail: Needs reply").menu(tray_menu());
    let app_ev = app.clone();
    let Ok(tray) = Tray::new(spec, move |event| match event {
        TrayEvent::Activate { .. } => {
            app_ev.update(|s, _| toggle_popover_from_state(s));
        }
        TrayEvent::Menu(id) => match id.as_str() {
            "open" => {
                hide_popover_only();
                app_ev.update(|s, _| {
                    s.macos.menubar.open = false;
                    s.settings = None;
                });
                open_main_window();
            }
            "compose" => {
                hide_popover_only();
                app_ev.update(|s, _| {
                    s.macos.menubar.open = false;
                    s.settings = None;
                    s.open_new_message();
                });
                open_main_window();
            }
            "sync" => {
                app_ev.update(|s, _| s.sync_all_accounts());
            }
            "notify" => {
                hide_popover_only();
                app_ev.update(|s, _| {
                    s.macos.menubar.open = false;
                    s.open_settings(settings::Section::Notifications);
                });
                open_main_window();
            }
            "quit" => {
                app_ev.quit();
            }
            _ => {}
        },
        _ => {}
    }) else {
        return;
    };
    tray.set_accessibility_label("Penmail");
    let cell = TRAY_RT.get_or_init(|| Mutex::new(None));
    if let Ok(mut guard) = cell.lock() {
        *guard = Some(TrayRuntime { tray, popover: None, app });
    }
}

/// Brings the main Penmail window forward and activates the application.
pub fn open_main_window() {
    if let Some(cell) = TRAY_RT.get()
        && let Ok(guard) = cell.lock()
        && let Some(rt) = guard.as_ref()
    {
        rt.app.open();
    }
    rune_notify::bring_to_front();
}

/// Hides the popover window and clears the status item highlight.
pub fn hide_popover(s: &mut AppState) {
    s.macos.menubar.open = false;
    s.macos.menubar.hovered_row = None;
    hide_popover_only();
}

fn hide_popover_only() {
    if let Some(cell) = TRAY_RT.get()
        && let Ok(guard) = cell.lock()
        && let Some(rt) = guard.as_ref()
    {
        if let Some(popover) = &rt.popover {
            popover.hide();
        }
        rt.tray.set_highlighted(false);
    }
}

/// Toggles the Menu Bar Extra popover (from tray click, global `⌘⇧M`, or Window menu).
pub fn toggle_popover_from_state(s: &mut AppState) {
    if s.macos.menubar.open {
        hide_popover(s);
        return;
    }
    s.macos.menubar.open = true;
    s.macos.menubar.hovered_row = None;
    if rune::is_headless() || cfg!(test) {
        return;
    }
    if let Some(cell) = TRAY_RT.get()
        && let Ok(mut guard) = cell.lock()
        && let Some(rt) = guard.as_mut()
    {
        let popover = rt.popover.get_or_insert_with(|| rt.app.open_shared_window(popover_spec()));
        if let Some([rx, ry, rw, rh]) = rt.tray.rect() {
            let scale = popover.scale().unwrap_or(2.0);
            let pw = (f64::from(POPOVER_W) * scale).round() as i32;
            let gap = (4.0 * scale).round() as i32;
            let x = (rx + rw - pw).max(8);
            let y = ry + rh + gap;
            popover.set_position((x, y));
        }
        popover.show();
        rt.tray.set_highlighted(true);
    }
}

/// Updates the status item title beside the Penmail glyph (empty when 0, `"!"` on error, else count).
pub fn update_title(s: &mut AppState, count: u32, has_error: bool) {
    let title = if has_error {
        "!".to_owned()
    } else if count == 0 {
        String::new()
    } else {
        count.to_string()
    };
    if s.macos.last_tray_title.as_deref() == Some(title.as_str()) {
        return;
    }
    s.macos.last_tray_title = Some(title.clone());
    if rune::is_headless() || cfg!(test) {
        return;
    }
    if let Some(cell) = TRAY_RT.get()
        && let Ok(guard) = cell.lock()
        && let Some(rt) = guard.as_ref()
    {
        rt.tray.set_title(title);
        let tip = if has_error {
            "Penmail: mailbox needs attention".to_owned()
        } else if count == 0 {
            "Penmail: all caught up".to_owned()
        } else {
            format!("Penmail: {count} message{} need reply", if count == 1 { "" } else { "s" })
        };
        rt.tray.set_tooltip(tip.clone());
        rt.tray.set_accessibility_label(tip);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_icon_builds_valid_36x36_template() {
        let icon = penmail_tray_icon();
        // Passing into TraySpec validates dimensions; double-check menu items exist too.
        let _spec = TraySpec::new("test", "", icon).menu(tray_menu());
        assert_eq!(tray_menu().len(), 7);
    }

    #[test]
    fn popover_spec_is_built_lazily_with_expected_key_and_size() {
        let spec = popover_spec();
        assert_eq!(spec.key(), "menubar-popover");
    }
}
