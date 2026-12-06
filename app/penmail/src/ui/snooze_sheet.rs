//! The snooze picker (`h`): presets anchored under the toolbar's clock button, keys 1–5.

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
                if let Some(p) = s.snooze_presets().get(n - 1) {
                    s.snooze_selected(p.until);
                }
                true
            }
            _ => false,
        },
        _ => false,
    }
}

pub fn sheet(s: &AppState, i: &Ink) -> El {
    let presets = s.snooze_presets();
    let mut list = col()
        .key("snooze-sheet")
        .role("listbox")
        .label("Snooze until")
        .modal(true, |s: &mut AppState| s.sheet = None)
        .key_layer(keys)
        .w(320.0)
        .fill(i.surface)
        .border(1.0, i.border_strong)
        .shadow(12.0, 32.0, i.shadow)
        .anchored("snooze", Side::Bottom, Align::End, 4.0)
        .child(
            row()
                .w_full()
                .h(32.0)
                .px(14.0)
                .center_y()
                .justify_between()
                .fill(i.subtle)
                .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                .child(label("Snooze until", i.muted))
                .child(label(format!("1-{} · esc", presets.len().max(1)), i.icon)),
        );
    for (n, p) in presets.into_iter().enumerate() {
        let until = p.until;
        list = list.child(
            row()
                .key(format!("snooze-{n}"))
                .role("option")
                .label(format!("{}, {}", p.label, p.when))
                .focusable(true)
                .w_full()
                .h(34.0)
                .px(14.0)
                .gap(10.0)
                .center_y()
                .hover_fill(i.hover)
                .on_press(move |s: &mut AppState| s.snooze_selected(until))
                .child(icon(&icons::CLOCK, 14.0).color(i.icon))
                .child(text(p.label).font(sans(size::SM, 400.0)).color(i.ink).grow(1.0))
                .child(text(p.when).font(mono(size::XS)).color(i.muted))
                .child(kbd(i, &(n + 1).to_string())),
        );
    }
    list = list.child(
        row()
            .w_full()
            .px(14.0)
            .py(10.0)
            .fill(i.subtle)
            .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
            .child(text("Snoozes are kept on this Mac and come back unread.").font(sans(size::XS, 400.0)).color(i.muted).wrap()),
    );
    el().key("snooze-layer").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).child(crate::motion::menu_in(list))
}
