//! The 38 pt inbox toolbar: sidebar toggle, search field, compose button and message actions.

use rune::{El, Key, KeyEvent, Tx, el, icon, row};

use crate::icons;
use crate::motion;
use crate::state::AppState;
use crate::theme::{Ink, sans, size};
use crate::ui::parts::{icon_button, icon_button_active, kbd, label};

use super::{LIST_W, SIDEBAR_W};

pub(super) fn toolbar(s: &AppState, i: &Ink) -> El {
    let n = s.accounts.len();
    let field = rune::text_input(&s.search, sans(size::SM, 400.0))
        .single_line()
        .key("search")
        .label("Search mail")
        .placeholder(format!("Search all {n} mailbox{}", if n == 1 { "" } else { "es" }), i.icon)
        .caret_color(i.accent)
        .color(i.ink)
        .grow(1.0)
        .min_w(0.0)
        .on_edit(|s: &mut AppState| &mut s.search)
        .on_input_key(search_key);
    let search = row()
        .grow(1.0)
        .h(26.0)
        .px(8.0)
        .gap(8.0)
        .center_y()
        .fill(i.subtle)
        .border(1.0, if s.searching() { i.accent } else { i.border })
        .child(icon(&icons::SEARCH, 14.0).color(if s.searching() { i.accent } else { i.icon }))
        .child(field)
        .child(if s.searching() { kbd(i, "esc") } else { kbd(i, "/") });
    let thread = s.selected_item().map(|it| it.thread_count).unwrap_or(0);
    let thread_label = s.reader.toolbar_label_override.clone().unwrap_or_else(|| match thread {
        0 => String::new(),
        1 => "Message".into(),
        n => format!("Thread · {n} messages"),
    });
    row()
        .key("toolbar")
        .h(38.0)
        .w_full()
        .fill(i.bg)
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .window_drag()
        // The toolbar's first column tracks the sidebar's width as it tucks away (`sb-width`).
        .child(
            row()
                .key("toolbar-side")
                .w(if s.sidebar_hidden { 76.0 } else { SIDEBAR_W })
                .frame_motion(motion::spring(motion::PAGE))
                .h_full()
                .center_y()
                .justify_end()
                .pr(8.0)
                .child(
                    crate::ui::parts::icon_button_active(i, "toggle-sidebar", "Toggle sidebar", &icons::SIDEBAR, s.sidebar_hidden)
                        .on_press(|s: &mut AppState| s.sidebar_hidden = !s.sidebar_hidden),
                ),
        )
        .child(
            row()
                .key("toolbar-list")
                // Keeps its right border over the list's while the sidebar tucks away.
                .w(if s.sidebar_hidden { LIST_W - 76.0 } else { LIST_W })
                .frame_motion(motion::spring(motion::PAGE))
                .h_full()
                .pl(16.0)
                .pr(12.0)
                .gap(8.0)
                .center_y()
                .border_sides([0.0, 0.0, 0.0, 1.0], i.border)
                .child(search)
                .child(icon_button(i, "compose", "New message", &icons::PEN).on_press(AppState::open_new_message)),
        )
        .child(
            row()
                .grow(1.0)
                .min_w(0.0)
                .h_full()
                .pl(16.0)
                .pr(12.0)
                .gap(2.0)
                .center_y()
                .border_sides([0.0, 0.0, 0.0, 1.0], i.border)
                .child(label(thread_label, i.muted).grow(1.0))
                .child(
                    icon_button(i, "reply", "Reply", &icons::REPLY).on_press(|s: &mut AppState| s.open_answer(pm_core::DraftKind::Reply)),
                )
                .child(
                    icon_button(i, "reply-all", "Reply all", &icons::REPLY_ALL)
                        .on_press(|s: &mut AppState| s.open_answer(pm_core::DraftKind::ReplyAll)),
                )
                .child(
                    icon_button(i, "forward", "Forward", &icons::FORWARD)
                        .on_press(|s: &mut AppState| s.open_answer(pm_core::DraftKind::Forward)),
                )
                .child(el().w(1.0).h(16.0).mx(6.0).fill(i.border))
                .child(icon_button(i, "archive", "Archive", &icons::ARCHIVE).on_press(AppState::archive))
                .child(snooze_button(s, i))
                .child(star_button(s, i))
                .child(icon_button(i, "unread", "Mark unread", &icons::MAIL).on_press(AppState::toggle_read))
                .child(icon_button(i, "move", "Move to", &icons::FOLDER).on_press(AppState::open_move))
                .child(icon_button(i, "trash", "Delete", &icons::TRASH).on_press(AppState::delete))
                .child(el().w(1.0).h(16.0).mx(6.0).fill(i.border))
                .child(
                    icon_button_active(i, "reading-mode", "Reading mode", &icons::BOOK_OPEN, s.reader.reading_mode.is_some())
                        .on_press(AppState::toggle_reading_mode),
                )
                .child(
                    icon_button_active(i, "reader-overflow", "More message actions", &icons::ELLIPSIS, s.reader.overflow_open)
                        .on_press(|s: &mut AppState| s.reader.overflow_open = !s.reader.overflow_open),
                ),
        )
}

fn star_button(s: &AppState, i: &Ink) -> El {
    let on = s.selected_item().is_some_and(|it| it.meta.flags.flagged);
    row()
        .key("star")
        .role("button")
        .label(if on { "Unstar" } else { "Star" })
        .focusable(true)
        .size(28.0, 28.0)
        .center()
        .hover_fill(i.hover)
        .on_press(AppState::toggle_star)
        .press_scale(0.94)
        .press_motion(motion::out(motion::FAST), motion::out(motion::FAST))
        .child(star_glyph(s, i, on))
}

/// The toolbar star: pops with its rays when starred (`star-pop`), settles flat when unstarred.
fn star_glyph(s: &AppState, i: &Ink, on: bool) -> El {
    let fx = s.selected_item().and_then(|it| s.fx.star_for(&it.meta.id));
    match fx {
        Some((true, n)) if on => super::row::star(i, 16.0, Some(n)),
        Some((false, n)) => motion::once(el().key(format!("unstar-{n}")).child(icon(&icons::STAR, 16.0).color(i.muted)), motion::STAR_OFF),
        _ => icon(&icons::STAR, 16.0).color(if on { i.warning } else { i.muted }),
    }
}

/// The toolbar clock: pops 1.12× with a ring as a snoozed row arrives (`snz-clock`, `snz-ring`).
fn snooze_button(s: &AppState, i: &Ink) -> El {
    let b = icon_button(i, "snooze", "Snooze", &icons::CLOCK).on_press(AppState::open_snooze);
    let n = s.fx.snooze;
    if n == 0 {
        return b;
    }
    let ring = el()
        .key(format!("snooze-ring-{n}"))
        .pin(Some(2.0), Some(2.0), Some(2.0), Some(2.0))
        .radius(12.0)
        .border(1.0, i.accent)
        .sequence(rune::Sequence::new(motion::CLOCK_RING));
    // The pop plays on a wrapper keyed by the snooze, so the button keeps the key the picker
    // anchors to.
    motion::once(el().key(format!("snooze-pop-{n}")).child(b.child(ring)), motion::CLOCK_POP).motion_intent(rune::MotionIntent::BOUNCE)
}

/// Keys in the search field: every edit searches (live); Escape clears and goes back; Return or
/// Down moves into the results.
fn search_key(s: &mut AppState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    match ev.key {
        Key::Escape => {
            s.close_search();
            tx.blur();
            true
        }
        Key::Enter | Key::Down => {
            if let Some(it) = s.selected_item().or(s.items.first()) {
                let id = it.meta.id.to_string();
                if s.selected.is_none() {
                    s.select(0);
                }
                tx.focus(id, true);
            }
            true
        }
        _ => false,
    }
}
