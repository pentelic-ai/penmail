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
use crate::motion;
use crate::state::AppState;
use crate::theme::{Ink, sans, size};
use crate::ui::parts::icon_button;

pub(crate) use list::{bulk_floating_bar, list_key};
pub use panels::bulk_progress_pill;
pub(crate) use panels::bulk_summary;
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

/// Responsive `(sidebar_w, list_w, reader_w)` for the current zoomed viewport width.
/// Keeps exact Doop dimensions (`240 / 400`) at 100% (`>= 1040` view pt) and scales panes down
/// proportionally when zoomed (e.g. 150% at 1080x640 = 720 view pt) so all three panes stay usable
/// with zero overlap.
pub(crate) fn pane_widths(viewport_w: f32, collapsed: bool) -> (f32, f32, f32) {
    let vw = if viewport_w.is_finite() && viewport_w > 0.0 { viewport_w } else { 1440.0 };
    if vw >= 1040.0 {
        let sb = if collapsed { RAIL_W } else { SIDEBAR_W };
        return (sb, LIST_W, (vw - sb - LIST_W).max(240.0));
    }
    let sb = if collapsed { RAIL_W } else { (vw * 0.22).clamp(158.0, SIDEBAR_W).round() };
    let list = (vw * 0.328).clamp(236.0, LIST_W).round();
    let reader = (vw - sb - list).max(240.0);
    (sb, list, reader)
}

pub fn inbox(s: &AppState, cx: &mut Cx<AppState>, i: &Ink) -> El {
    let reading = s.reader.reading_mode.is_some();
    let focus_c = if reading { None } else { s.compose.as_ref().filter(|c| c.surface == crate::compose::ComposeSurface::Focus) };
    let focused = reading || focus_c.is_some();
    let (vw, _) = cx.window_size();
    let (sb_w, list_w, reader_w) = pane_widths(vw, s.inbox.sidebar_collapsed);

    let top_bar = if reading {
        crate::ui::reading_mode::titlebar(s, i)
    } else if let Some(c) = focus_c {
        crate::ui::compose::focus_titlebar(s, i, c)
    } else {
        toolbar::toolbar(s, i, sb_w, list_w, reader_w)
    };

    // `fm-sb`: keep the sidebar mounted at width 0 in Reading / Focus mode so entering and
    // exiting tuck it out and glide it back in on `spring(PAGE)`.
    let sb = if focused {
        col()
            .key("sidebar")
            .w(0.0)
            .h_full()
            .min_h(0.0)
            .opacity(0.0)
            .clip_soft(0.0)
            .frame_motion(motion::spring(motion::PAGE))
            .width_leads()
            .opacity_motion(motion::in_out(motion::PAGE))
            .inert()
    } else {
        sidebar::sidebar(s, i, sb_w)
    };

    let bottom_bar = if reading {
        crate::ui::reading_mode::status(s, i)
    } else if let Some(c) = focus_c {
        crate::ui::compose::focus_status(s, i, c)
    } else {
        status::status(s, i)
    };

    let mut shell = col()
        .w_full()
        .h_full()
        .fill(i.bg)
        .child(top_bar)
        .child(if focused { el() } else { offline_banner(s, i).unwrap_or_else(el) })
        .child(hrow().w_full().grow(1.0).min_h(0.0).child(sb).child(panes(s, i, reading, focus_c, list_w, reader_w)))
        .child(bottom_bar);
    if !focused && let Some(tip) = sidebar::rail_tooltip(s, i) {
        shell = shell.child(tip);
    }
    shell
}

/// The list and reader, or what takes their place: inbox zero (states-01), the first-sync queue
/// (states-02), and Reading / Focus mode (with the list tucked to width 0 on `spring(PAGE)`).
fn panes(s: &AppState, i: &Ink, reading: bool, focus_c: Option<&crate::compose::Compose>, list_w: f32, reader_w: f32) -> El {
    use crate::ui::onboarding::first_inbox;
    let focused = reading || focus_c.is_some();
    if !focused && crate::onboarding::zero_visible(s) {
        return first_inbox::zero(s, i);
    }
    let list_el = if focused {
        col()
            .key("list")
            .w(0.0)
            .h_full()
            .min_h(0.0)
            .opacity(0.0)
            .clip_soft(0.0)
            .frame_motion(motion::spring(motion::PAGE))
            .width_leads()
            .opacity_motion(motion::in_out(motion::PAGE))
            .inert()
    } else {
        list::list(s, i, list_w)
    };
    let right = if reading {
        crate::ui::reading_mode::canvas(s, i)
    } else if let Some(c) = focus_c {
        crate::ui::compose::focus_canvas(s, i, c)
    } else if crate::onboarding::sync_panel_visible(s) {
        first_inbox::sync_panel(s, i)
    } else if s.searching() && s.items.is_empty() {
        crate::ui::search::no_results_pane(s, i)
    } else {
        reader::reader(s, i, reader_w)
    };
    hrow().grow(1.0).min_w(0.0).h_full().child(list_el).child(right)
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
