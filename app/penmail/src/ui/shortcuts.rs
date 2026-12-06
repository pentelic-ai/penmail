//! The keyboard shortcuts sheet (`?`), after "Command · 05 Shortcuts" (`command-05`): every key
//! Penmail answers, in columns.

use rune::{El, col, el, icon, row, text};

use crate::icons;
use crate::state::AppState;
use crate::theme::{Ink, mono, sans, size};
use crate::ui::parts::{icon_button, kbd, label};

/// (section, [(what, keys)]). Keys are space-separated keycaps; "/" between alternatives.
pub const SECTIONS: [(&str, &[(&str, &str)]); 4] = [
    (
        "Navigation",
        &[
            ("Next message", "J"),
            ("Previous message", "K"),
            ("Go to All Inboxes", "G I"),
            ("Go to Needs reply", "G N"),
            ("Go to Snoozed", "G S"),
            ("Go to Starred", "G L"),
            ("Go to Follow-ups", "G F"),
            ("Go to Sent", "G T"),
            ("Go to Drafts", "G D"),
            ("Toggle merged threads", "G M"),
            ("Toggle sidebar", "⌘ \\"),
            ("Compact density", "⇧ V"),
            ("Command palette", "⌘ K"),
            ("Search all mailboxes", "/"),
            ("Reader", "Tab"),
        ],
    ),
    (
        "Triage",
        &[
            ("Archive", "E"),
            ("Move to Trash", "#"),
            ("Star or unstar", "S"),
            ("Read or unread", "U"),
            ("Snooze", "H"),
            ("Move to folder", "V"),
            ("Select conversation", "X"),
            ("Undo", "Z"),
        ],
    ),
    (
        "Compose",
        &[
            ("New message", "C"),
            ("Reply", "R"),
            ("Reply all", "A"),
            ("Forward", "F"),
            ("Send", "⌘ ↵"),
            ("New line", "↵"),
            ("Save draft", "⌘ S"),
            ("Close, keep draft", "Esc"),
        ],
    ),
    ("Penmail", &[("Keyboard shortcuts", "?"), ("Add mailbox", "⌘ ⇧ N"), ("Close a sheet", "Esc")]),
];

pub fn count() -> usize {
    SECTIONS.iter().map(|(_, r)| r.len()).sum()
}

fn column(i: &Ink, title: &str, rows: &[(&str, &str)]) -> El {
    let mut c = col().grow(1.0).min_w(0.0).px(20.0).py(16.0).gap(2.0).child(
        row()
            .w_full()
            .mb(8.0)
            .justify_between()
            .child(label(title, i.muted))
            .child(text(rows.len().to_string()).font(mono(size::XS)).color(i.icon)),
    );
    for (what, keys) in rows {
        let mut k = row().gap(4.0).center_y();
        for cap in keys.split(' ') {
            k = k.child(kbd(i, cap));
        }
        c = c.child(
            row().w_full().h(30.0).center_y().child(text(*what).font(sans(size::SM, 400.0)).color(i.text).grow(1.0).truncate()).child(k),
        );
    }
    c
}

pub fn sheet(_s: &AppState, i: &Ink) -> [El; 2] {
    let mut cols = row().w_full().items_start();
    for (n, (title, rows)) in SECTIONS.iter().enumerate() {
        let c = column(i, title, rows);
        cols = cols.child(if n > 0 { c.border_sides([0.0, 0.0, 0.0, 1.0], i.border) } else { c });
    }
    let panel = col()
        .key("shortcuts")
        .role("dialog")
        .label("Keyboard shortcuts")
        .modal(true, |s: &mut AppState| s.shortcuts = false)
        .w(1040.0)
        .fill(i.surface)
        .border(1.0, i.border_strong)
        .shadow(24.0, 64.0, i.shadow)
        .child(
            row()
                .w_full()
                .h(56.0)
                .px(20.0)
                .gap(12.0)
                .center_y()
                .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                .child(icon(&icons::KEYBOARD, 18.0).color(i.accent))
                .child(text("Keyboard shortcuts").font(mono(size::XL).tracking(-0.4)).color(i.ink))
                .child(kbd(i, "?"))
                .child(el().grow(1.0))
                .child(icon_button(i, "shortcuts-close", "Close", &icons::CLOSE).on_press(|s: &mut AppState| s.shortcuts = false)),
        )
        .child(cols)
        .child(
            row()
                .w_full()
                .h(36.0)
                .px(20.0)
                .gap(8.0)
                .center_y()
                .fill(i.subtle)
                .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
                .child(
                    text("Single keys work when no text field has focus · G then a letter jumps")
                        .font(mono(size::XS))
                        .color(i.muted)
                        .grow(1.0),
                )
                .child(text(format!("{} shortcuts", count())).font(mono(size::XS)).color(i.icon))
                .child(kbd(i, "esc"))
                .child(text("close").font(mono(size::XS)).color(i.muted)),
        );
    crate::motion::overlay(
        "shortcuts-layer",
        i,
        0.45,
        |p| col().items_center().justify_center().child(p),
        panel,
        crate::motion::sheet_in,
        (0.5, 0.5),
    )
}
