//! The keyboard shortcuts sheet (`?`), after "Command · 05 Shortcuts" (`command-05`):
//! 960 pt modal with 3-zone header (title + live filter input + Gmail-style keys toggle),
//! 3-column top band (Navigation, Triage, Compose) and 2-column bottom band (Accounts, View).

use rune::{Color, El, Key, KeyEvent, TextEdit, Tx, col, el, icon, row, text, text_input};

use crate::icons;
use crate::keys::{Command, Keymap, Preset};
use crate::motion;
use crate::state::AppState;
use crate::theme::{Ink, mono, sans, size};
use crate::ui::cmd_parts::{fuzzy_match_ranges, highlighted_text, kbd_shortcut};
use crate::ui::parts::{self, icon_button, kbd, label};
use crate::ui::tooltip;

/// One row on the `?` shortcuts sheet. Keycap tokens are space-separated; `"to"` renders as a
/// muted separator between two keycaps (`⌘1 to ⌘8`).
pub type ShortcutEntry = (&'static str, &'static str);

/// All 5 shortcut groups matching `command-05-shortcuts.html` (37 shortcuts) plus package A's
/// Starred, Follow-ups and merged-threads keys. Command names come straight from `keys.rs`.
pub const SECTIONS: [(&str, &[ShortcutEntry]); 5] = [
    (
        "Navigation",
        &[
            (Command::NextMessage.label(), "J"),
            (Command::PrevMessage.label(), "K"),
            (Command::NextThreadMessage.label(), "N"),
            (Command::PrevThreadMessage.label(), "P"),
            ("Open conversation", "↵"),
            ("Back to list", "U"),
            (Command::GoInbox.label(), "G I"),
            (Command::GoNeedsReply.label(), "G N"),
            (Command::GoSnoozed.label(), "G S"),
            (Command::GoStarred.label(), "G L"),
            (Command::GoFollowUps.label(), "G F"),
            (Command::ToggleMerged.label(), "G M"),
            (Command::OpenPalette.label(), "⌘K"),
            (Command::FocusSearch.label(), "/"),
        ],
    ),
    (
        "Triage",
        &[
            (Command::Archive.label(), "E"),
            (Command::Snooze.label(), "H"),
            (Command::ToggleStar.label(), "S"),
            (Command::ToggleRead.label(), "U"),
            (Command::Delete.label(), "#"),
            (Command::Unsubscribe.label(), "⇧X"),
            (Command::ToggleSelect.label(), "X"),
            (Command::SelectAll.label(), "⌘A"),
            (Command::DeselectAll.label(), "⌘⇧A"),
            (Command::ExtendSelectionDown.label(), "⇧↓"),
            (Command::ExtendSelectionUp.label(), "⇧↑"),
            (Command::StartTriage.label(), "⇧T"),
            (Command::Undo.label(), "Z"),
        ],
    ),
    (
        "Compose",
        &[
            (Command::Compose.label(), "C"),
            (Command::Reply.label(), "R"),
            (Command::ReplyAll.label(), "A"),
            (Command::Forward.label(), "F"),
            ("Send message", "⌘↵"),
            ("Schedule send…", "⌘⇧↵"),
            ("Attach file", "⌘⇧A"),
            ("Insert snippet", ";"),
            ("Discard draft", "⌘⌫"),
        ],
    ),
    (
        "Accounts",
        &[
            ("Jump to account 1 through 8", "⌘1 to ⌘8"),
            (Command::OpenAccountHud.label(), "⌘0"),
            (Command::JumpAllInboxes.label(), "⌘⇧0"),
            ("Cycle reply From address", "⌘⇧F"),
            (Command::SyncAll.label(), "⌘R"),
        ],
    ),
    (
        "View",
        &[
            (Command::ToggleSidebar.label(), "⌘\\"),
            (Command::ToggleReadingMode.label(), "⌘⇧R"),
            (Command::ToggleDensity.label(), "⇧V"),
            (Command::ToggleTheme.label(), "⌘⇧L"),
            ("Text size (bigger / smaller / reset)", "⌘+ ⌘− ⌘0"),
            (Command::ToggleThreadMessage.label(), "O"),
            (Command::ToggleExpandThread.label(), ";"),
        ],
    ),
];

pub fn count() -> usize {
    SECTIONS.iter().map(|(_, r)| r.len()).sum()
}

/// Resolves live shortcut keycaps from the active [`Keymap`] (preset plus user overrides),
/// falling back to the static default string for compose-local and range rows.
fn live_keys(km: &Keymap, title: &str, default_keys: &'static str) -> String {
    if let Some(cmd) = Command::ALL.into_iter().find(|c| c.label() == title) {
        let sc = km.shortcut_string(cmd);
        if !sc.is_empty() {
            return sc;
        }
    }
    default_keys.to_owned()
}

fn filter_key(s: &mut AppState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if ev.key == Key::Escape {
        if !s.shortcuts_filter.text.is_empty() {
            s.shortcuts_filter = TextEdit::new("");
        } else {
            s.shortcuts = false;
            tx.blur();
        }
        return true;
    }
    false
}

fn toggle_gmail_keymap(s: &mut AppState) {
    let next = if s.onboarding.preset == Preset::Gmail { Preset::Penmail } else { Preset::Gmail };
    s.set_keymap_preset(next);
}

fn shortcut_row(i: &Ink, what: &str, keys: &str, query: &str, bottom_sep: bool) -> El {
    let mut key_group = row().gap(4.0).center_y();
    for tok in keys.split(' ') {
        if tok == "to" {
            key_group = key_group.child(text("to").font(mono(size::XS)).color(i.muted).px(2.0));
        } else {
            key_group = key_group.child(kbd_shortcut(i, tok));
        }
    }
    let ranges = fuzzy_match_ranges(query, what);
    let highlight = !query.is_empty() && !ranges.is_empty();
    let label_el = if highlight {
        highlighted_text(what, &ranges, sans(size::SM, 400.0), i.ink, i.accent, Some(500.0), Some(i.accent_soft))
            .grow(1.0)
            .min_w(0.0)
            .truncate()
    } else {
        text(what).font(sans(size::SM, 400.0)).color(i.emphasis).grow(1.0).min_w(0.0).truncate()
    };
    let mut r = row()
        .w_full()
        .min_h(30.0)
        .py(4.0)
        .pl(6.0)
        .pr(8.0)
        .gap(12.0)
        .center_y()
        .fill(if highlight { i.accent_soft } else { Color::TRANSPARENT })
        .hover_fill(i.hover)
        .border_sides([0.0, 0.0, 0.0, 2.0], if highlight { i.accent } else { Color::TRANSPARENT })
        .child(label_el)
        .child(key_group);
    if bottom_sep {
        r = col().w_full().child(r).child(el().w_full().h(1.0).fill(i.subtle));
    }
    r
}

fn column(i: &Ink, title: &str, rows: &[(&str, String)], query: &str, with_row_seps: bool) -> El {
    let mut c = col().grow(1.0).w(0.0).min_w(0.0).pt(10.0).pr(14.0).pb(10.0).pl(12.0).child(
        row()
            .w_full()
            .px(8.0)
            .pb(8.0)
            .justify_between()
            .center_y()
            .child(label(title, i.muted))
            .child(text(rows.len().to_string()).font(mono(size::XS)).color(i.muted)),
    );
    if rows.is_empty() {
        c = c.child(text("No matching shortcuts").font(mono(size::XS)).color(i.muted).px(8.0).py(8.0));
    } else {
        for (idx, (what, keys)) in rows.iter().enumerate() {
            let sep = with_row_seps && idx + 1 < rows.len();
            c = c.child(shortcut_row(i, what, keys, query, sep));
        }
    }
    c
}

pub fn sheet(s: &AppState, i: &Ink) -> [El; 2] {
    let q = s.shortcuts_filter.text.trim();
    let ql = q.to_ascii_lowercase();
    let preset = s.keymap.preset();
    let gmail_on = preset == Preset::Gmail;

    let filter_section = |rows: &[ShortcutEntry]| -> Vec<(&'static str, String)> {
        rows.iter()
            .map(|(what, k)| (*what, live_keys(&s.keymap, what, k)))
            .filter(|(what, k)| ql.is_empty() || what.to_ascii_lowercase().contains(&ql) || k.to_ascii_lowercase().contains(&ql))
            .collect()
    };

    let nav_rows = filter_section(SECTIONS[0].1);
    let tri_rows = filter_section(SECTIONS[1].1);
    let cmp_rows = filter_section(SECTIONS[2].1);
    let acc_rows = filter_section(SECTIONS[3].1);
    let view_rows = filter_section(SECTIONS[4].1);
    let shown_count = nav_rows.len() + tri_rows.len() + cmp_rows.len() + acc_rows.len() + view_rows.len();

    // Header: 3 equal zones locking the filter input onto the middle Triage column.
    let filter_box = row()
        .w_full()
        .h(32.0)
        .pl(10.0)
        .pr(8.0)
        .gap(8.0)
        .center_y()
        .fill(i.bg)
        .border(1.0, i.border_strong)
        .child(icon(&icons::SEARCH, 14.0).color(i.muted))
        .child(
            text_input(&s.shortcuts_filter, sans(size::SM, 400.0))
                .single_line()
                .key("shortcuts-filter")
                .label("Filter shortcuts")
                .placeholder("Filter shortcuts…", i.muted)
                .caret_color(i.accent)
                .color(i.ink)
                .grow(1.0)
                .min_w(0.0)
                .on_edit(|s: &mut AppState| &mut s.shortcuts_filter)
                .on_input_key(filter_key),
        )
        .child(if q.is_empty() {
            kbd(i, "/")
        } else {
            row()
                .key("shortcuts-filter-clear")
                .role("button")
                .label("Clear filter")
                .help("Clear filter")
                .focusable(true)
                .size(18.0, 18.0)
                .center()
                .hover_fill(i.hover)
                .on_press(|s: &mut AppState| s.shortcuts_filter = TextEdit::new(""))
                .child(icon(&icons::CLOSE, 12.0).color(i.muted))
        });

    let header = row()
        .w_full()
        .h(56.0)
        .center_y()
        .fill(i.surface)
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(
            row()
                .grow(1.0)
                .w(0.0)
                .min_w(0.0)
                .pl(20.0)
                .gap(10.0)
                .center_y()
                .child(icon(&icons::KEYBOARD, 16.0).color(i.accent))
                .child(text("Keyboard shortcuts").font(mono(size::LG).tracking(-0.4)).color(i.ink))
                .child(kbd(i, "?")),
        )
        .child(row().grow(1.0).w(0.0).min_w(0.0).px(12.0).center_y().child(filter_box))
        .child(
            row()
                .grow(1.0)
                .w(0.0)
                .min_w(0.0)
                .pr(16.0)
                .justify_end()
                .center_y()
                .gap(12.0)
                .child(
                    row()
                        .gap(10.0)
                        .center_y()
                        .child(text("Gmail-style keys").font(sans(size::SM, 400.0)).color(i.emphasis))
                        .child(parts::toggle(i, "shortcuts-gmail-toggle", "Gmail-style keys", gmail_on).on_press(toggle_gmail_keymap)),
                )
                .child(el().w(1.0).h(18.0).fill(i.border))
                .child(tooltip::keys(
                    icon_button(i, "shortcuts-close", "Close", &icons::CLOSE).on_press(|s: &mut AppState| s.shortcuts = false),
                    "Close shortcuts",
                    ["Esc"],
                )),
        );

    let top_band = row()
        .w_full()
        .items_stretch()
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(column(i, SECTIONS[0].0, &nav_rows, q, false))
        .child(column(i, SECTIONS[1].0, &tri_rows, q, false).border_sides([0.0, 0.0, 0.0, 1.0], i.border))
        .child(column(i, SECTIONS[2].0, &cmp_rows, q, false).border_sides([0.0, 0.0, 0.0, 1.0], i.border));

    let bottom_band = row()
        .w_full()
        .items_stretch()
        .child(column(i, SECTIONS[3].0, &acc_rows, q, true))
        .child(column(i, SECTIONS[4].0, &view_rows, q, true).border_sides([0.0, 0.0, 0.0, 1.0], i.border));

    let (keymap_title, keymap_summary) = match preset {
        Preset::Gmail => ("Gmail-style keymap active", "· E archive · B snooze · J/K move · G chords"),
        Preset::Superhuman => ("Superhuman-style keymap active", "· E archive · H snooze · J/K move · G chords"),
        Preset::Penmail => ("Penmail default keymap", "· E archive · H snooze · J/K move · G chords"),
    };
    let count_label = if q.is_empty() { format!("{} shortcuts", count()) } else { format!("{shown_count} of {} shortcuts", count()) };
    let footer = row()
        .w_full()
        .h(36.0)
        .px(20.0)
        .center_y()
        .justify_between()
        .fill(i.bg)
        .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
        .child(
            row()
                .gap(10.0)
                .center_y()
                .child(el().size(6.0, 6.0).radius(3.0).fill(i.accent))
                .child(text(keymap_title).font(mono(size::XS)).color(i.ink))
                .child(text(keymap_summary).font(mono(size::XS)).color(i.text)),
        )
        .child(
            row()
                .gap(12.0)
                .center_y()
                .child(text(count_label).font(mono(size::XS)).color(i.text))
                .child(text("·").font(mono(size::XS)).color(i.muted))
                .child(row().gap(6.0).center_y().child(kbd(i, "esc")).child(text("close").font(mono(size::XS)).color(i.text))),
        );

    let panel = col()
        .key("shortcuts")
        .role("dialog")
        .label("Keyboard shortcuts")
        .modal(true, |s: &mut AppState| s.shortcuts = false)
        .w(960.0)
        .fill(i.surface)
        .border(1.0, i.border_strong)
        .border_layout()
        .shadow(28.0, 56.0, i.shadow)
        .child(header)
        .child(top_band)
        .child(bottom_band)
        .child(footer);

    motion::overlay("shortcuts-layer", i, 0.45, |p| col().items_center().justify_center().child(p), panel, motion::sheet_in, (0.5, 0.5))
}
