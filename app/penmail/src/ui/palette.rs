//! The ⌘K command palette over the inbox, after "Command · 01 Palette" (`command-01`): a 640 pt
//! panel with the input, grouped rows with their shortcut keys, and a hint footer.

use rune::{El, Key, KeyEvent, Tx, col, el, icon, row, text, text_input};

use crate::icons;
use crate::palette::{self, Item};
use crate::state::AppState;
use crate::theme::{Ink, mono, sans, size};
use crate::ui::parts::{kbd, label};

const W: f32 = 640.0;
const MAX_ROWS: usize = 12;

fn keys(s: &mut AppState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(p) = s.palette.as_ref() else { return false };
    let rows = palette::rows(s, &p.input.text);
    let n = rows.len().min(MAX_ROWS);
    let sel = p.selected.min(n.saturating_sub(1));
    match ev.key {
        Key::Escape => s.palette = None,
        Key::Down => {
            if let Some(p) = s.palette.as_mut() {
                p.selected = if n == 0 { 0 } else { (sel + 1) % n };
            }
        }
        Key::Up => {
            if let Some(p) = s.palette.as_mut() {
                p.selected = if n == 0 { 0 } else { (sel + n - 1) % n };
            }
        }
        Key::Enter => {
            if let Some(it) = rows.into_iter().nth(sel) {
                palette::run(s, it.cmd, tx);
            }
        }
        _ => return false,
    }
    true
}

fn item_row(i: &Ink, n: usize, it: &Item, on: bool) -> El {
    let cmd = it.cmd.clone();
    let ic = match &it.cmd {
        palette::Cmd::Answer(_) => &icons::REPLY,
        palette::Cmd::Archive => &icons::ARCHIVE,
        palette::Cmd::Delete => &icons::TRASH,
        palette::Cmd::Star => &icons::STAR,
        palette::Cmd::ToggleRead => &icons::MAIL,
        palette::Cmd::Move | palette::Cmd::Go(_) => &icons::FOLDER,
        palette::Cmd::Search(_) => &icons::SEARCH,
        palette::Cmd::Compose => &icons::PEN,
        palette::Cmd::AddMailbox => &icons::PLUS,
        _ => &icons::CHEVRON_RIGHT,
    };
    let mut r = row()
        .key(format!("palette-{n}"))
        .role("option")
        .label(it.title.clone())
        .w_full()
        .h(36.0)
        .px(16.0)
        .gap(12.0)
        .center_y()
        .fill(if on { i.accent_soft } else { rune::Color::TRANSPARENT })
        .hover_fill(if on { i.accent_soft } else { i.hover })
        .border_sides([0.0, 0.0, 0.0, 2.0], if on { i.accent } else { rune::Color::TRANSPARENT })
        .on_press_tx(move |s: &mut AppState, tx: &mut Tx| palette::run(s, cmd.clone(), tx))
        .child(icon(ic, 16.0).color(if on { i.accent } else { i.icon }))
        .child(text(it.title.clone()).font(sans(size::MD, if on { 500.0 } else { 400.0 })).color(i.ink))
        .child(text(it.hint.clone()).font(sans(size::SM, 400.0)).color(i.muted).grow(1.0).truncate());
    for k in it.keys.split(' ').filter(|k| !k.is_empty()) {
        if on {
            r = r.child(
                row()
                    .h(20.0)
                    .min_w(20.0)
                    .px(6.0)
                    .center()
                    .fill(i.surface)
                    .border_sides([1.0, 1.0, 2.0, 1.0], i.accent)
                    .radius(3.0)
                    .child(text(k).font(mono(size::XS)).color(i.ink)),
            );
        } else {
            r = r.child(kbd(i, k));
        }
    }
    r
}

pub fn palette(s: &AppState, i: &Ink) -> [El; 2] {
    let Some(p) = &s.palette else { return [el(), el()] };
    let rows = palette::rows(s, &p.input.text);
    let sel = p.selected.min(rows.len().min(MAX_ROWS).saturating_sub(1));
    let input = text_input(&p.input, sans(size::BASE, 400.0))
        .single_line()
        .key("palette-input")
        .label("Command")
        .placeholder("Search commands, mail, or accounts…", i.icon)
        .caret_color(i.accent)
        .color(i.ink)
        .grow(1.0)
        .on_edit(|s: &mut AppState| &mut s.palette.as_mut().expect("palette").input)
        .on_input_key(keys);
    let mut list = col().key("palette-rows").role("listbox").label("Commands").w_full().py(4.0);
    let mut group = "";
    let filtering = !p.input.text.trim().is_empty();
    if filtering {
        list = list.child(row().w_full().h(28.0).px(16.0).pt(8.0).center_y().child(label("Best matches", i.muted)));
    }
    for (n, it) in rows.iter().take(MAX_ROWS).enumerate() {
        if !filtering && it.group != group {
            group = it.group;
            list = list.child(row().w_full().h(28.0).px(16.0).pt(8.0).center_y().child(label(group, i.muted)));
        }
        list = list.child(item_row(i, n, it, n == sel));
    }
    if rows.is_empty() {
        list = list.child(text("Nothing matches").font(sans(size::SM, 400.0)).color(i.muted).padding(16.0));
    }
    let foot = row()
        .w_full()
        .h(36.0)
        .px(16.0)
        .gap(8.0)
        .center_y()
        .fill(i.subtle)
        .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
        .child(kbd(i, "↑"))
        .child(kbd(i, "↓"))
        .child(text("navigate").font(mono(size::XS)).color(i.muted))
        .child(kbd(i, "↵").ml(8.0))
        .child(text("run").font(mono(size::XS)).color(i.muted))
        .child(kbd(i, "esc").ml(8.0))
        .child(text("close").font(mono(size::XS)).color(i.muted))
        .child(el().grow(1.0))
        .child(text(format!("{} commands", palette::commands(s).len())).font(mono(size::XS)).color(i.icon));
    let panel = col()
        .key("palette")
        .role("dialog")
        .label("Command palette")
        .modal(true, |s: &mut AppState| s.palette = None)
        .w(W)
        .fill(i.surface)
        .border(1.0, i.border_strong)
        .shadow(24.0, 64.0, i.shadow)
        .child(
            row()
                .w_full()
                .h(48.0)
                .px(16.0)
                .gap(12.0)
                .center_y()
                .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                .child(icon(&icons::CHEVRON_RIGHT, 16.0).color(i.accent))
                .child(input),
        )
        .child(list)
        .child(foot);
    // `motion-04`: the scrim fades in as the palette settles from the top third, −6 pt and 0.98
    // to rest in 160 ms; both leave 25 % faster.
    crate::motion::overlay(
        "palette-layer",
        i,
        0.35,
        |p| col().items_center().pt(80.0).child(p),
        panel,
        crate::motion::palette_in,
        (0.5, 0.18),
    )
}
