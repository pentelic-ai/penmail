//! "Move to…" (`v`): a folder list anchored under the toolbar's Move button. 1–9 or a click
//! picks, Escape closes.

use rune::{Align, El, Key, KeyEvent, Side, Tx, col, el, icon, row, text};

use crate::icons;
use crate::state::AppState;
use crate::theme::{Ink, mono, sans, size};
use crate::ui::parts::{kbd, label};

fn keys(s: &mut AppState, ev: &KeyEvent, _: &mut Tx) -> bool {
    match &ev.key {
        Key::Escape => {
            s.sheet = None;
            true
        }
        Key::Text(t) if !ev.mods.cmd => match t.parse::<usize>() {
            Ok(n @ 1..=9) => {
                s.move_to(n - 1);
                true
            }
            _ => false,
        },
        _ => false,
    }
}

pub fn sheet(s: &AppState, i: &Ink) -> El {
    let mut list = col()
        .key("move-sheet")
        .role("listbox")
        .label("Move to")
        .modal(true, |s: &mut AppState| s.sheet = None)
        .key_layer(keys)
        .w(300.0)
        .fill(i.surface)
        .border(1.0, i.border_strong)
        .shadow(12.0, 32.0, i.shadow)
        .anchored("move", Side::Bottom, Align::End, 4.0)
        .child(
            row()
                .w_full()
                .h(32.0)
                .px(14.0)
                .center_y()
                .justify_between()
                .fill(i.subtle)
                .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                .child(label("Move to", i.muted))
                .child(label("1-9 · esc", i.muted)),
        );
    if s.move_targets.is_empty() {
        list = list.child(text("No other folders on this account").font(sans(size::SM, 400.0)).color(i.muted).padding(14.0));
    }
    for (n, (_, name)) in s.move_targets.iter().enumerate() {
        let mut r = row()
            .key(format!("move-{n}"))
            .role("option")
            .label(name.clone())
            .focusable(true)
            .w_full()
            .h(32.0)
            .px(14.0)
            .gap(10.0)
            .center_y()
            .hover_fill(i.hover)
            .on_press(move |s: &mut AppState| s.move_to(n))
            .child(icon(&icons::FOLDER, 14.0).color(i.icon))
            .child(text(name.clone()).font(mono(size::SM)).color(i.ink).grow(1.0).truncate());
        if n < 9 {
            r = r.child(kbd(i, &(n + 1).to_string()));
        }
        list = list.child(r);
    }
    el().key("move-layer").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).child(crate::motion::menu_in(list))
}
