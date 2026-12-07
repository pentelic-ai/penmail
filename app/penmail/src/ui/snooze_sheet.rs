//! The snooze picker (`h`): presets anchored under the toolbar clock or a snoozed row's return
//! pill (`inbox-05-snoozed-scheduled.html`), keys 1-5 and T / M / W / P / U, custom date & time,
//! and Unsnooze now.

use rune::{Align, El, Key, KeyEvent, Side, Tx, col, el, icon, row, text, text_input};

use crate::icons;
use crate::motion;
use crate::state::{AppState, Folder};
use crate::theme::{Ink, mono, sans, size};
use crate::ui::parts::{Size, Tone, button, kbd, label, picker_item};

fn keys(s: &mut AppState, ev: &KeyEvent, _: &mut Tx) -> bool {
    if s.inbox.snooze_custom_open {
        if ev.key == Key::Escape {
            s.inbox.snooze_custom_open = false;
            return true;
        }
        return false;
    }
    match &ev.key {
        Key::Escape => {
            s.sheet = None;
            true
        }
        Key::Text(t) if !ev.mods.cmd => {
            if let Ok(n @ 1..=9) = t.parse::<usize>() {
                if let Some(p) = s.snooze_presets().get(n - 1) {
                    s.snooze_selected(p.until);
                }
                return true;
            }
            let presets = s.snooze_presets();
            match t.to_ascii_lowercase().as_str() {
                "t" => {
                    if let Some(p) = presets.iter().find(|p| p.label.contains("today") || p.label.contains("evening")) {
                        s.snooze_selected(p.until);
                    }
                    true
                }
                "m" => {
                    if let Some(p) = presets.iter().find(|p| p.label.contains("Tomorrow")) {
                        s.snooze_selected(p.until);
                    }
                    true
                }
                "w" => {
                    if let Some(p) = presets.iter().find(|p| p.label.contains("Next week")) {
                        s.snooze_selected(p.until);
                    }
                    true
                }
                "p" => {
                    s.inbox.snooze_custom_open = true;
                    true
                }
                "u" if s.folder == Folder::Snoozed => {
                    s.unsnooze_selected();
                    true
                }
                _ => false,
            }
        }
        _ => false,
    }
}

pub fn sheet(s: &AppState, i: &Ink) -> El {
    let presets = s.snooze_presets();
    let is_snoozed = s.folder == Folder::Snoozed || s.selected_item().is_some_and(|it| s.inbox.snoozed_until.contains_key(&it.meta.id));
    let anchor = s.inbox.snooze_anchor.as_deref().unwrap_or("snooze");
    let current_until = s.selected_item().and_then(|it| s.inbox.snoozed_until.get(&it.meta.id).copied());

    let mut list = col()
        .key("snooze-sheet")
        .role("listbox")
        .label("Snooze until")
        .modal(true, |s: &mut AppState| {
            s.sheet = None;
            s.inbox.snooze_custom_open = false;
        })
        .key_layer(keys)
        .w(236.0)
        .fill(i.bg)
        .border(1.0, i.border_strong)
        .shadow(16.0, 36.0, i.shadow)
        .anchored(anchor, Side::Bottom, Align::End, 4.0)
        .child(
            row()
                .w_full()
                .h(30.0)
                .pl(12.0)
                .pr(10.0)
                .center_y()
                .justify_between()
                .fill(i.subtle)
                .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                .child(label("Snooze until", i.emphasis))
                .child(kbd(i, "H")),
        );

    let strip_zero = |s: String| s.replace(" 0", " ");
    let mut body = col().w_full().py(4.0);
    for (n, p) in presets.into_iter().enumerate() {
        let until = p.until;
        let (ic, hint, display_label, detail) = if p.label.contains("Later today") {
            (&icons::SUN, "T", "Later today", p.when.trim_start_matches("Today ").trim_start_matches('0').to_owned())
        } else if p.label.contains("Tomorrow") {
            (&icons::SUNRISE, "M", "Tomorrow", strip_zero(p.when.replace("Tomorrow ", "Sat ")))
        } else if p.label.contains("Next week") {
            (&icons::CALENDAR, "W", "Next week", strip_zero(p.when.clone()))
        } else {
            (&icons::CLOCK, "", p.label, strip_zero(p.when.clone()))
        };
        let active = current_until.is_some_and(|u| (u - until).abs() < 3600);
        let key_cap = if hint.is_empty() { (n + 1).to_string() } else { hint.to_owned() };
        body = body.child(
            picker_item(
                i,
                &format!("snooze-{n}"),
                Some(icon(ic, 15.0).color(if active { i.accent } else { i.icon })),
                display_label,
                Some(&detail),
                Some(&key_cap),
                active,
            )
            .on_press(move |s: &mut AppState| s.snooze_selected(until)),
        );
    }

    body = body.child(
        picker_item(
            i,
            "snooze-custom",
            Some(icon(&icons::CALENDAR_CLOCK, 15.0).color(if s.inbox.snooze_custom_open { i.accent } else { i.icon })),
            "Pick date & time",
            Some("Custom"),
            Some("P"),
            s.inbox.snooze_custom_open,
        )
        .on_press(|s: &mut AppState| s.inbox.snooze_custom_open = !s.inbox.snooze_custom_open),
    );
    list = list.child(body);

    if s.inbox.snooze_custom_open {
        list =
            list.child(
                col()
                    .key("snooze-custom-form")
                    .w_full()
                    .px(12.0)
                    .py(10.0)
                    .gap(8.0)
                    .fill(i.surface)
                    .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
                    .child(
                        row()
                            .w_full()
                            .gap(6.0)
                            .child(
                                text_input(&s.inbox.snooze_custom_date, mono(size::XS))
                                    .single_line()
                                    .key("snooze-date-input")
                                    .label("Date")
                                    .placeholder("YYYY-MM-DD", i.muted)
                                    .caret_color(i.accent)
                                    .color(i.ink)
                                    .grow(1.0)
                                    .h(26.0)
                                    .px(8.0)
                                    .fill(i.subtle)
                                    .border(1.0, i.border)
                                    .on_edit(|s: &mut AppState| &mut s.inbox.snooze_custom_date),
                            )
                            .child(
                                text_input(&s.inbox.snooze_custom_time, mono(size::XS))
                                    .single_line()
                                    .key("snooze-time-input")
                                    .label("Time")
                                    .placeholder("09:00", i.muted)
                                    .caret_color(i.accent)
                                    .color(i.ink)
                                    .w(72.0)
                                    .h(26.0)
                                    .px(8.0)
                                    .fill(i.subtle)
                                    .border(1.0, i.border)
                                    .on_edit(|s: &mut AppState| &mut s.inbox.snooze_custom_time),
                            ),
                    )
                    .child(row().w_full().justify_end().child(
                        button(i, "snooze-custom-apply", "Snooze", None, Tone::Ink, Size::Sm).on_press(AppState::snooze_custom_apply),
                    )),
            );
    }

    if is_snoozed {
        list = list.child(
            col().w_full().py(4.0).border_sides([1.0, 0.0, 0.0, 0.0], i.border).child(
                picker_item(
                    i,
                    "snooze-unsnooze-now",
                    Some(icon(&icons::REPLY, 15.0).color(i.icon)),
                    "Unsnooze now",
                    Some("Inbox"),
                    Some("U"),
                    false,
                )
                .on_press(AppState::unsnooze_selected),
            ),
        );
    } else {
        list = list.child(
            row()
                .w_full()
                .px(12.0)
                .py(8.0)
                .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
                .child(text("Snoozes are kept on this Mac and come back unread.").font(sans(size::XS, 400.0)).color(i.muted).wrap()),
        );
    }
    el().key("snooze-layer").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).child(motion::menu_in(list))
}
