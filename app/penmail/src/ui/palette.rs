//! The ⌘K command palette over the inbox (`command-01`, `command-02`, `command-07`):
//! 640 pt panel (or 620 + 44 + 620 cascading submenu), current reply identity chip,
//! grouped sections, match highlights, and motion tokens (`scrimin`, `palin`, `subin`).

use rune::{Color, El, Key, KeyEvent, Tx, col, el, icon, row, text, text_input};

use crate::icons;
use crate::motion::{self, Enter};
use crate::palette::{self, Item, RowIcon, SubIcon, SubRow, Submenu};
use crate::state::AppState;
use crate::theme::{Ink, mono, sans, size};
use crate::ui::cmd_parts::{self, cmd_query_chip, fuzzy_match_ranges, highlighted_text, kbd_cap};
use crate::ui::parts::{account_dot, label};

const W: f32 = 640.0;
const W_CASCADE: f32 = 620.0;
const MAX_ROWS: usize = 12;

fn keys(s: &mut AppState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(p) = s.palette.as_ref() else { return false };
    let rows = palette::rows(s, &p.input.text);
    let n = rows.len().min(MAX_ROWS);
    let sel = p.selected.min(n.saturating_sub(1));
    match ev.key {
        Key::Escape => {
            if !p.input.text.is_empty() {
                if let Some(p) = s.palette.as_mut() {
                    p.input = rune::TextEdit::new("");
                    p.selected = 0;
                    p.submenu = None;
                }
            } else {
                s.palette = None;
            }
        }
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
        Key::Tab => {
            if let Some(it) = rows.into_iter().nth(sel)
                && it.has_submenu
            {
                palette::run(s, it.cmd, tx);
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

fn submenu_keys(s: &mut AppState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(sub) = s.palette.as_ref().and_then(|p| p.submenu.as_ref()).cloned() else {
        return false;
    };
    let rows = palette::submenu_rows(s, &sub);
    let n = rows.len();
    let sel = sub.selected.min(n.saturating_sub(1));
    match &ev.key {
        Key::Escape => s.palette = None,
        Key::Backspace if sub.input.text.is_empty() => {
            if let Some(p) = s.palette.as_mut() {
                p.submenu = None;
            }
            tx.focus("palette-input", false);
        }
        Key::Down => {
            if let Some(sub) = s.palette.as_mut().and_then(|p| p.submenu.as_mut()) {
                sub.selected = if n == 0 { 0 } else { (sel + 1) % n };
            }
        }
        Key::Up => {
            if let Some(sub) = s.palette.as_mut().and_then(|p| p.submenu.as_mut()) {
                sub.selected = if n == 0 { 0 } else { (sel + n - 1) % n };
            }
        }
        Key::Enter => {
            if let Some(r) = rows.into_iter().nth(sel) {
                palette::run_subaction(s, r.action, tx);
            }
        }
        Key::Text(t) if sub.input.text.is_empty() && !ev.mods.cmd => {
            if let Ok(k @ 1..=9) = t.parse::<usize>()
                && let Some(r) = rows.into_iter().nth(k - 1)
            {
                palette::run_subaction(s, r.action, tx);
                return true;
            }
            return false;
        }
        _ => return false,
    }
    true
}

fn row_lead(i: &Ink, ic: RowIcon, on: bool) -> El {
    let col_fg = if on { i.accent } else { i.icon };
    let glyph = match ic {
        RowIcon::AccountDot(hue) => return row().size(16.0, 16.0).center().child(account_dot(hue, 8.0)),
        RowIcon::Reply => &icons::REPLY,
        RowIcon::ReplyAll => &icons::REPLY_ALL,
        RowIcon::Forward => &icons::FORWARD,
        RowIcon::Clock => &icons::CLOCK,
        RowIcon::Inbox => &icons::INBOX,
        RowIcon::Search => &icons::SEARCH,
        RowIcon::Pen => &icons::PEN,
        RowIcon::Archive => &icons::ARCHIVE,
        RowIcon::Zap => &cmd_parts::ZAP,
        RowIcon::Trash => &icons::TRASH,
        RowIcon::Star => &icons::STAR,
        RowIcon::Mail => &icons::MAIL,
        RowIcon::Folder => &icons::FOLDER,
        RowIcon::ArrowRight => &cmd_parts::ARROW_RIGHT,
        RowIcon::RotateCcw => &cmd_parts::ROTATE_CCW,
        RowIcon::Gear => &icons::GEAR,
        RowIcon::Plus => &icons::PLUS,
        RowIcon::Keyboard => &icons::KEYBOARD,
        RowIcon::Layers => &cmd_parts::LAYERS,
        RowIcon::Filter => &icons::FILTER,
    };
    row().size(16.0, 16.0).center().child(icon(glyph, 16.0).color(col_fg))
}

fn item_row(i: &Ink, n: usize, it: &Item, on: bool, filter_q: &str, dim_unselected: bool) -> El {
    let cmd = it.cmd.clone();
    let ranges = fuzzy_match_ranges(filter_q, &it.title);
    let title_style = sans(size::MD, if on { 500.0 } else { 400.0 });
    let title_color = if on { i.ink } else { i.emphasis };
    let mut title_el = highlighted_text(
        it.title.clone(),
        &ranges,
        title_style,
        title_color,
        i.accent,
        Some(500.0),
        if on { None } else { Some(i.accent_soft) },
    )
    .truncate();
    if !it.hint.is_empty() {
        title_el = title_el.max_w(265.0);
    }

    let mut main = row().grow(1.0).min_w(0.0).gap(8.0).center_y().child(title_el);
    if !it.hint.is_empty() {
        main = main.child(
            text(it.hint.clone()).font(sans(size::SM, 400.0)).color(if on { i.text } else { i.muted }).grow(1.0).min_w(0.0).truncate(),
        );
    }

    let mut keys_box = row().min_w(if filter_q.is_empty() { 60.0 } else { 48.0 }).ml(8.0).gap(4.0).center_y().justify_end();
    for k in it.keys.split(' ').filter(|k| !k.is_empty()) {
        keys_box = keys_box.child(kbd_cap(i, k, on, 20.0));
    }
    if it.has_submenu && !filter_q.is_empty() {
        keys_box = keys_box.child(icon(&icons::CHEVRON_RIGHT, 14.0).color(if on { i.accent } else { i.muted }).ml(2.0));
    }

    let mut r = row()
        .key(format!("palette-{n}"))
        .role("option")
        .label(it.title.clone())
        .w_full()
        .h(36.0)
        .pl(14.0)
        .pr(16.0)
        .gap(10.0)
        .center_y()
        .fill(if on { i.accent_soft } else { Color::TRANSPARENT })
        .hover_fill(if on { i.accent_soft } else { i.hover })
        .border_sides([0.0, 0.0, 0.0, 2.0], if on { i.accent } else { Color::TRANSPARENT })
        .on_press_tx(move |s: &mut AppState, tx: &mut Tx| palette::run(s, cmd.clone(), tx))
        .child(row_lead(i, it.icon, on))
        .child(main);
    if !it.meta.is_empty() {
        r = r.child(text(it.meta.clone()).font(mono(size::XS)).color(if on { i.emphasis } else { i.muted }).truncate());
    }
    if !it.keys.is_empty() || (it.has_submenu && !filter_q.is_empty()) {
        r = r.child(keys_box);
    }
    if dim_unselected && !on {
        r = r.opacity(0.86);
    }
    r
}

fn sub_row_el(i: &Ink, n: usize, sr: &SubRow, on: bool) -> El {
    let action = sr.action.clone();
    let ic = match sr.icon {
        SubIcon::Sun => &cmd_parts::SUN,
        SubIcon::Sunrise => &cmd_parts::SUNRISE,
        SubIcon::Calendar => &cmd_parts::CALENDAR,
        SubIcon::Moon => &cmd_parts::MOON,
        SubIcon::Clock => &icons::CLOCK,
        SubIcon::Folder => &icons::FOLDER,
    };
    let mut r = row()
        .key(format!("palette-sub-{n}"))
        .role("option")
        .label(sr.title.clone())
        .w_full()
        .h(36.0)
        .pl(14.0)
        .pr(16.0)
        .gap(10.0)
        .center_y()
        .fill(if on { i.accent_soft } else { Color::TRANSPARENT })
        .hover_fill(if on { i.accent_soft } else { i.hover })
        .border_sides([0.0, 0.0, 0.0, 2.0], if on { i.accent } else { Color::TRANSPARENT })
        .on_press_tx(move |s: &mut AppState, tx: &mut Tx| palette::run_subaction(s, action.clone(), tx))
        .child(row().size(16.0, 16.0).center().child(icon(ic, 16.0).color(if on { i.accent } else { i.icon })))
        .child(
            row()
                .grow(1.0)
                .min_w(0.0)
                .gap(12.0)
                .center_y()
                .child(
                    text(sr.title.clone())
                        .font(sans(size::MD, if on { 500.0 } else { 400.0 }))
                        .color(if on { i.ink } else { i.emphasis })
                        .truncate(),
                )
                .child(text(sr.hint.clone()).font(sans(size::SM, 400.0)).color(if on { i.text } else { i.muted }).grow(1.0).truncate()),
        );
    if !sr.meta.is_empty() {
        r = r.child(text(sr.meta.clone()).font(mono(size::XS)).color(if on { i.emphasis } else { i.muted }).truncate());
    }
    if !sr.key.is_empty() {
        r = r.child(row().min_w(36.0).ml(8.0).justify_end().child(kbd_cap(i, &sr.key, on, 20.0)));
    }
    r
}

fn foot_item(i: &Ink, caps: &[&str], caption: &str) -> El {
    let mut g = row().gap(6.0).center_y();
    let mut kbds = row().gap(3.0).center_y();
    for cap in caps {
        kbds = kbds.child(kbd_cap(i, cap, false, 20.0));
    }
    g = g.child(kbds).child(text(caption).font(mono(size::XS)).color(i.muted));
    g
}

fn submenu_panel(s: &AppState, i: &Ink, sub: &Submenu) -> El {
    let rows = palette::submenu_rows(s, sub);
    let sel = sub.selected.min(rows.len().saturating_sub(1));
    let input = text_input(&sub.input, sans(size::BASE, 400.0))
        .single_line()
        .key("palette-submenu-input")
        .label(sub.breadcrumb())
        .placeholder(sub.placeholder(), i.icon)
        .caret_color(i.accent)
        .color(i.ink)
        .grow(1.0)
        .min_w(0.0)
        .on_edit(|s: &mut AppState| &mut s.palette.as_mut().and_then(|p| p.submenu.as_mut()).expect("submenu").input)
        .on_input_key(submenu_keys);

    let mut header = row()
        .w_full()
        .h(48.0)
        .px(16.0)
        .gap(8.0)
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(text(">").font(mono(size::LG)).color(i.accent).w(16.0).align(rune::Align::Center))
        .child(cmd_query_chip(i, "palette-sub-crumb".into(), "", sub.breadcrumb(), true, false))
        .child(input);

    if let Some(it) = s.selected_item() {
        let who = it.meta.from.as_ref().map(|f| f.display().to_owned()).unwrap_or_else(|| it.account_email.clone());
        header = header.child(
            row()
                .h(24.0)
                .px(8.0)
                .gap(6.0)
                .max_w(220.0)
                .shrink()
                .min_w(0.0)
                .center_y()
                .fill(i.subtle)
                .border(1.0, i.border)
                .child(account_dot(it.account_color, 6.0))
                .child(text(who).font(mono(size::XS)).color(i.icon).truncate()),
        );
    }

    let sec_title = match sub.kind {
        palette::SubmenuKind::Snooze => "Snooze until",
        palette::SubmenuKind::Move => "Move to folder",
    };
    let mut list = col()
        .key("palette-submenu-rows")
        .role("listbox")
        .label(sec_title)
        .w_full()
        .pb(4.0)
        .child(row().w_full().pt(8.0).px(16.0).pb(3.0).child(label(sec_title, i.muted)));
    for (n, sr) in rows.iter().enumerate() {
        list = list.child(sub_row_el(i, n, sr, n == sel));
    }

    let tz = crate::snooze::tz_label(s.snooze_offset());
    let foot = row()
        .w_full()
        .h(34.0)
        .px(16.0)
        .gap(10.0)
        .center_y()
        .fill(i.subtle)
        .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
        .child(foot_item(i, &["⌫"], "back"))
        .child(text("·").font(mono(size::XS)).color(i.border_strong))
        .child(foot_item(i, &["↑", "↓"], "select"))
        .child(text("·").font(mono(size::XS)).color(i.border_strong))
        .child(foot_item(i, &["↵"], if sub.kind == palette::SubmenuKind::Snooze { "snooze" } else { "move" }))
        .child(text("·").font(mono(size::XS)).color(i.border_strong))
        .child(foot_item(i, &["esc"], "close"))
        .child(el().grow(1.0).min_w(0.0))
        .child(text(tz).font(mono(size::XS)).color(i.muted).truncate());

    col()
        .key("palette-submenu")
        .role("dialog")
        .label(format!("{} submenu", sub.breadcrumb()))
        .grow(1.0)
        .max_w(W_CASCADE)
        .min_w(0.0)
        .mt(68.0)
        .fill(i.surface)
        .border(1.0, i.border_strong)
        .border_layout()
        .shadow(28.0, 56.0, i.shadow)
        // `subin` (`command-02`): slides from -8 pt X at scale 0.98 (origin 0% 20%) over 200 ms, 60 ms after palette.
        .enter(rune::Transition::offset(-8.0, 0.0).combined(rune::Transition::scale_anchor(0.98, rune::Vec2::new(0.0, 0.2))), 0.20)
        .enter_delay(0.06)
        .child(header)
        .child(list)
        .child(foot)
}

pub fn palette(s: &AppState, i: &Ink) -> [El; 2] {
    let Some(p) = &s.palette else { return [el(), el()] };
    let rows = palette::rows(s, &p.input.text);
    let shown = rows.len().min(MAX_ROWS);
    let sel = p.selected.min(shown.saturating_sub(1));
    let filter_q = p.input.text.trim();
    let filtering = !filter_q.is_empty();
    let has_sub = p.submenu.is_some();

    let mut input = text_input(&p.input, if filtering { mono(size::BASE) } else { sans(size::BASE, 400.0) })
        .single_line()
        .key("palette-input")
        .label("Command")
        .placeholder("Search commands, mail, or accounts…", i.icon)
        .caret_color(i.accent)
        .color(if has_sub { i.emphasis } else { i.ink })
        .grow(1.0)
        .min_w(0.0)
        .on_edit(|s: &mut AppState| &mut s.palette.as_mut().expect("palette").input)
        .on_input_key(keys);
    if has_sub {
        input = input.focusable(false);
    }

    let mut input_bar = row()
        .w_full()
        .h(48.0)
        .px(16.0)
        .gap(10.0)
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(text(">").font(mono(size::LG)).color(if has_sub { i.muted } else { i.accent }).w(16.0).align(rune::Align::Center))
        .child(input);

    if filtering {
        let count = rows.len();
        input_bar =
            input_bar.child(text(format!("{count} match{}", if count == 1 { "" } else { "es" })).font(mono(size::XS)).color(i.muted));
    } else if let Some(it) = s.selected_item() {
        input_bar = input_bar.child(
            row()
                .key("palette-identity-chip")
                .h(24.0)
                .px(8.0)
                .gap(6.0)
                .max_w(240.0)
                .shrink()
                .min_w(0.0)
                .center_y()
                .fill(i.subtle)
                .border(1.0, i.border)
                .child(account_dot(it.account_color, 6.0))
                .child(text(it.account_email.clone()).font(mono(size::XS)).color(i.icon).truncate()),
        );
    }

    // Group rows cleanly with 1px hairline divider between groups (`pal-group`).
    let mut groups: Vec<(&'static str, Vec<(usize, &Item)>)> = Vec::new();
    for (n, it) in rows.iter().take(MAX_ROWS).enumerate() {
        if let Some(last) = groups.last_mut()
            && last.0 == it.group
        {
            last.1.push((n, it));
        } else {
            groups.push((it.group, vec![(n, it)]));
        }
    }

    let mut list = col().key("palette-rows").role("listbox").label("Commands").w_full();
    let num_groups = groups.len();
    for (gi, (gname, items)) in groups.into_iter().enumerate() {
        let mut grp = col().w_full().pb(4.0);
        if gi + 1 < num_groups {
            grp = grp.border_sides([0.0, 0.0, 1.0, 0.0], i.border);
        }
        grp = grp.child(row().w_full().pt(8.0).px(16.0).pb(3.0).child(label(gname, i.muted)));
        for (n, it) in items {
            grp = grp.child(item_row(i, n, it, n == sel, filter_q, has_sub));
        }
        list = list.child(grp);
    }
    if rows.is_empty() {
        list = list.child(text("Nothing matches").font(sans(size::SM, 400.0)).color(i.muted).padding(16.0));
    }

    let selected_has_sub = rows.get(sel).is_some_and(|it| it.has_submenu);
    let foot = if filtering {
        row()
            .w_full()
            .h(34.0)
            .px(16.0)
            .gap(10.0)
            .center_y()
            .fill(i.subtle)
            .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
            .child(foot_item(i, &["↑", "↓"], "navigate"))
            .child(text("·").font(mono(size::XS)).color(i.border_strong))
            .child(foot_item(i, &["↵"], if selected_has_sub { "submenu" } else { "run" }))
            .child(text("·").font(mono(size::XS)).color(i.border_strong))
            .child(foot_item(i, &["esc"], "clear"))
            .child(el().grow(1.0).min_w(0.0))
            .child(text("fuzzy match").font(mono(size::XS)).color(i.icon).truncate())
    } else {
        row()
            .w_full()
            .h(34.0)
            .px(16.0)
            .gap(10.0)
            .center_y()
            .fill(i.subtle)
            .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
            .child(foot_item(i, &["↑", "↓"], "navigate"))
            .child(text("·").font(mono(size::XS)).color(i.border_strong))
            .child(foot_item(i, &["↵"], "open"))
            .child(text("·").font(mono(size::XS)).color(i.border_strong))
            .child(foot_item(i, &["⇥"], "actions"))
            .child(text("·").font(mono(size::XS)).color(i.border_strong))
            .child(foot_item(i, &["esc"], "close"))
            .child(el().grow(1.0).min_w(0.0))
            .child(text(format!("{} commands", palette::commands(s).len())).font(mono(size::XS)).color(i.icon).truncate())
    };

    let mut panel = col()
        .key("palette")
        .role("dialog")
        .label("Command palette")
        .fill(i.surface)
        .border(1.0, if has_sub { i.border } else { i.border_strong })
        .border_layout()
        .shadow(24.0, 48.0, i.shadow)
        .child(input_bar)
        .child(list)
        .child(foot);
    panel = if has_sub { panel.grow(1.0).max_w(W_CASCADE).min_w(0.0) } else { panel.w(W) };
    if !has_sub {
        panel = panel.modal(true, |s: &mut AppState| s.palette = None);
    }

    // `motion-04`: the scrim fades in as the palette settles from the top third, −6 pt and 0.98
    // to rest in 160 ms; both leave 25 % faster. With a submenu open the palette and its cascade
    // (`command-02`) sit side by side, joined by a hairline from the selected row.
    match &p.submenu {
        Some(sub) => {
            let connector = row()
                .w(44.0)
                .shrink_by(0.0)
                .pt(90.0)
                .center_y()
                .child(el().size(5.0, 5.0).radius(2.5).fill(i.accent))
                .child(el().grow(1.0).h(1.0).fill(i.accent))
                .child(el().size(5.0, 5.0).radius(2.5).fill(i.accent));
            let cascade = row()
                .key("palette-cascade")
                .w_full()
                .max_w(W_CASCADE * 2.0 + 44.0)
                .items_start()
                .modal(true, |s: &mut AppState| s.palette = None)
                .child(panel)
                .child(connector)
                .child(submenu_panel(s, i, sub));
            motion::overlay(
                "palette-layer",
                i,
                0.56,
                |c| row().w_full().px(24.0).justify_center().items_start().pt(38.0 + 96.0).child(c),
                cascade,
                motion::palette_in,
                (0.5, 0.18),
            )
        }
        None => motion::overlay(
            "palette-layer",
            i,
            0.56,
            |p| col().items_center().pt(38.0 + 38.0).child(p),
            panel,
            motion::palette_in,
            (0.5, 0.18),
        ),
    }
}
