//! The unified inbox, after "Inbox · Unified · Dark (anchor)" (`iswGr-U_BM`): sidebar 240,
//! message list 400, reading pane, 38 pt toolbar row and 24 pt status bar.

mod briefing;
mod list;
mod panels;
mod reader;
mod row;
mod sidebar;
mod status;
mod toolbar;

use rune::{Cx, El, col, el, icon, row as hrow, text};

use crate::icons;
use crate::state::AppState;
use crate::theme::{Ink, sans, size};
use crate::ui::parts::icon_button;

#[allow(unused_imports)]
pub use reader::forwarded_card;
pub use reader::long_time;
#[allow(unused_imports)]
pub use row::{now, short_time};
#[allow(unused_imports)]
pub use status::coverage_label;

pub(crate) const SIDEBAR_W: f32 = 240.0;
pub(crate) const RAIL_W: f32 = 56.0;
pub(crate) const LIST_W: f32 = 400.0;
pub(crate) const ROW_H: f32 = 104.0;
pub(crate) const NO_PREVIEW_ROW_H: f32 = 82.0;
pub(crate) const COMPACT_ROW_H: f32 = 26.0;
pub(crate) const HEADER_H: f32 = 30.0;
pub(crate) const COMPACT_HEADER_H: f32 = 22.0;
pub(crate) const SNOOZE_HEADER_H: f32 = 26.0;

pub fn inbox(s: &AppState, _cx: &mut Cx<AppState>, i: &Ink) -> El {
    let mut shell = col()
        .w_full()
        .h_full()
        .fill(i.bg)
        .child(toolbar::toolbar(s, i))
        .child(offline_banner(s, i).unwrap_or_else(el))
        .child(hrow().w_full().grow(1.0).min_h(0.0).child(sidebar::sidebar(s, i)).child(panes(s, i)))
        .child(status::status(s, i));
    if let Some(tip) = sidebar::rail_tooltip(s, i) {
        shell = shell.child(tip);
    }
    shell
}

/// The list and reader, or what takes their place: inbox zero (states-01) and the first-sync
/// queue in the reader's place (states-02).
fn panes(s: &AppState, i: &Ink) -> El {
    use crate::ui::onboarding::first_inbox;
    if crate::onboarding::zero_visible(s) {
        return first_inbox::zero(s, i);
    }
    let right = if crate::onboarding::sync_panel_visible(s) {
        first_inbox::sync_panel(s, i)
    } else if s.searching() && s.items.is_empty() {
        crate::ui::search::no_results_pane(s, i)
    } else {
        reader::reader(s, i)
    };
    hrow().grow(1.0).min_w(0.0).h_full().child(list::list(s, i)).child(right)
}

/// "Account · 10 Offline grace notice" (`2VtDJMxUw-`): Penmail can't reach Pentelic and works
/// from the cached plan for up to 30 days. Mail, provider rules and everything local carry on.
fn offline_banner(s: &AppState, i: &Ink) -> Option<El> {
    let (days, left) = s.offline?;
    if s.offline_dismissed {
        return None;
    }
    let body = if left > 0 {
        format!(
            "Sync resumes when you're back online ({left} day{} left). Mail, rules at your providers and everything on this Mac keep working.",
            if left == 1 { "" } else { "s" }
        )
    } else {
        format!("It's been {days} days. Connect once to keep your plan's limits; mail and everything on this Mac keep working.")
    };
    Some(
        hrow()
            .key("offline-banner")
            .role("status")
            .label("Can't reach Pentelic, working offline")
            .w_full()
            .h(40.0)
            .px(16.0)
            .gap(10.0)
            .center_y()
            .fill(i.subtle)
            .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
            .child(el().pin(Some(0.0), Some(0.0), None, Some(0.0)).w(2.0).fill(i.border_strong))
            .child(icon(&icons::WIFI_OFF, 14.0).color(i.muted))
            .child(text("Can't reach Pentelic, working offline").font(sans(size::SM, 500.0)).color(i.ink))
            .child(text(body).font(sans(size::SM, 400.0)).color(i.muted).truncate().grow(1.0).min_w(0.0))
            .child(icon_button(i, "offline-dismiss", "Dismiss", &icons::CLOSE).on_press(|s: &mut AppState| s.offline_dismissed = true)),
    )
}
