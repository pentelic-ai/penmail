//! The 400 pt message list pane: folder header, filter chips, virtualized rows, search mode
//! and empty / first-sync states.

use std::borrow::Cow;

use rune::{El, GrowthSpec, Key, KeyEvent, ScrollSpec, Tx, col, el, icon, row, text};

use crate::icons;
use crate::motion::{self, Enter};
use crate::state::{AppState, Folder};
use crate::theme::{Ink, mono, sans, size};
use crate::ui::parts::{self, account_dot, chip, label};

use super::row::{day_bucket, msg_row, now};
use super::status::coverage_bar;
use super::{HEADER_H, LIST_W, ROW_H};

fn list_key(s: &mut AppState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let plain = !ev.mods.cmd && !ev.mods.ctrl && !ev.mods.alt;
    let vis = s.visible();
    let pos = s.selected.and_then(|sel| vis.iter().position(|&v| v == sel));
    let go = |s: &mut AppState, tx: &mut Tx, p: usize| {
        if let Some(&n) = vis.get(p) {
            s.select(n);
            tx.focus(s.items[n].meta.id.to_string(), true);
        }
    };
    match &ev.key {
        Key::Down => go(s, tx, pos.map_or(0, |p| p + 1)),
        Key::Up => go(s, tx, pos.map_or(0, |p| p.saturating_sub(1))),
        Key::Text(t) if plain && t == "j" => go(s, tx, pos.map_or(0, |p| p + 1)),
        Key::Text(t) if plain && t == "k" => go(s, tx, pos.map_or(0, |p| p.saturating_sub(1))),
        Key::Home => go(s, tx, 0),
        Key::End => go(s, tx, vis.len().saturating_sub(1)),
        #[cfg(target_os = "macos")]
        Key::Tab if !ev.mods.shift && pm_render::reader::focus() => {
            s.reader_focused = true;
            tx.blur();
        }
        _ => return false,
    }
    true
}

pub(super) fn list(s: &AppState, i: &Ink) -> El {
    let vis = s.visible();
    let n_unread = s.items.iter().filter(|it| it.meta.unread()).count() as u32;
    let mut dots = row().gap(8.0).center_y();
    for a in &s.accounts {
        dots = dots.child(account_dot(a.color, 8.0));
    }
    let n_acc = s.accounts.len();
    if let Folder::Search(q) = &s.folder {
        return search_list(s, i, q);
    }
    let head = col()
        .w_full()
        .pt(16.0)
        .px(16.0)
        .pb(10.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(
            row()
                .w_full()
                .justify_between()
                .items_end()
                .child(text(s.folder_title()).font(mono(size::XL).tracking(-0.4)).color(i.ink).truncate())
                .child(
                    row()
                        .child(crate::ui::parts::rolling_number(
                            "head-unread",
                            i64::from(s.unread),
                            mono(size::XS),
                            i.muted,
                            s.fx.unread_rose,
                        ))
                        .child(
                            text(format!(" unread · {n_acc} account{}", if n_acc == 1 { "" } else { "s" }))
                                .font(mono(size::XS))
                                .color(i.muted),
                        ),
                ),
        )
        .child(
            row()
                .mt(12.0)
                .gap(6.0)
                .child(chip(i, "All", None, false, !s.unread_only && !s.attachments_only).key("chip-all").on_press(|s: &mut AppState| {
                    s.unread_only = false;
                    s.attachments_only = false;
                }))
                .child(crate::ui::parts::chip_rolling(i, "chip-unread", "Unread", n_unread, s.fx.unread_rose, s.unread_only).on_press(
                    |s: &mut AppState| {
                        s.unread_only = !s.unread_only;
                    },
                ))
                .child(chip(i, "Attachments", None, false, s.attachments_only).key("chip-attach").on_press(|s: &mut AppState| {
                    s.attachments_only = !s.attachments_only;
                })),
        )
        .child(
            row().mt(12.0).gap(10.0).center_y().child(label("From", i.muted)).child(dots).child(el().grow(1.0)).child(
                text(if s.folder == Folder::AllInboxes { "all mailboxes" } else { "one mailbox" }).font(mono(size::XS)).color(i.icon),
            ),
        );
    let body = if vis.is_empty() {
        empty_list(s, i)
    } else {
        let row_ink = *i;
        let rows = col()
            .key("rows")
            .role("list")
            .label("Messages")
            .w_full()
            .growth(GrowthSpec { spring: motion::SPRING_PANE, ..GrowthSpec::default() })
            .virtual_rows(
                vis.len(),
                ROW_H,
                |s: &AppState, n| s.visible_at(n).map_or(Cow::Borrowed(""), |k| Cow::Borrowed(s.items[k].meta.id.as_str())),
                move |s: &AppState, n| match s.visible_at(n) {
                    Some(k) => msg_row(s, &row_ink, k),
                    None => el(),
                },
            )
            .virtual_row_heights(|s: &AppState, n| {
                let now = now(s);
                let k = s.visible_at(n)?;
                let first = n == 0
                    || s.visible_at(n - 1).is_none_or(|p| day_bucket(s.items[p].meta.date, now) != day_bucket(s.items[k].meta.date, now));
                Some(if first { ROW_H + HEADER_H } else { ROW_H })
            })
            .reveal_selected(true)
            .virtual_selected_row(s.selected_item().map(|it| it.meta.id.as_str()));
        // `arch-slide` / `snz-fold`: a row the action removed leaves its way while the stack
        // closes the gap on its growth spring (`arch-collapse`).
        let rows = match motion::row_exit(s.fx.exit) {
            Some((t, curve)) => rows.child_exit(t).child_exit_motion(curve),
            None => rows,
        }
        .on_key(list_key);
        col().key("list-scroll").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(rows)
    };
    col()
        .key("list")
        .w(LIST_W)
        .h_full()
        .min_h(0.0)
        .fill(i.surface)
        .border_sides([0.0, 1.0, 0.0, 1.0], i.border)
        .child(head)
        .child(coverage_bar(s, i))
        .child(body)
}

fn result_rows(s: &AppState, i: &Ink) -> El {
    let vis = s.visible();
    let row_ink = *i;
    col()
        .key("rows")
        .role("list")
        .label("Results")
        .w_full()
        .growth(GrowthSpec { spring: motion::SPRING_PANE, ..GrowthSpec::default() })
        .virtual_rows(
            vis.len(),
            ROW_H,
            |s: &AppState, n| s.visible_at(n).map_or(Cow::Borrowed(""), |k| Cow::Borrowed(s.items[k].meta.id.as_str())),
            move |s: &AppState, n| match s.visible_at(n) {
                Some(k) => msg_row(s, &row_ink, k),
                None => el(),
            },
        )
        .virtual_row_heights(|s: &AppState, n| {
            let now = now(s);
            let k = s.visible_at(n)?;
            let first = n == 0
                || s.visible_at(n - 1).is_none_or(|p| day_bucket(s.items[p].meta.date, now) != day_bucket(s.items[k].meta.date, now));
            Some(if first { ROW_H + HEADER_H } else { ROW_H })
        })
        .reveal_selected(true)
        .virtual_selected_row(s.selected_item().map(|it| it.meta.id.as_str()))
        .on_key(list_key)
}

/// The list in search mode, after "Command · 03 Search": the operators as chips, the count,
/// and the matches.
fn search_list(s: &AppState, i: &Ink, q: &str) -> El {
    let parsed = pm_store::query::parse(q);
    let mut chips = row().mt(12.0).gap(6.0).wrap();
    for c in parsed.chips() {
        let (op, val) = c.split_once(':').unwrap_or((c.as_str(), ""));
        chips = chips.child(
            row()
                .h(24.0)
                .px(8.0)
                .gap(2.0)
                .center_y()
                .fill(i.subtle)
                .border(1.0, i.border_strong)
                .child(text(format!("{op}:")).font(mono(size::XS)).color(i.muted))
                .child(text(val.to_owned()).font(mono(size::XS)).color(i.ink)),
        );
    }
    for w in &parsed.words {
        chips = chips
            .child(row().h(24.0).px(8.0).center_y().border(1.0, i.border).child(text(w.clone()).font(sans(size::XS, 400.0)).color(i.text)));
    }
    let n = s.items.len();
    let head = col()
        .w_full()
        .pt(16.0)
        .px(16.0)
        .pb(12.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(
            row().w_full().justify_between().items_end().child(text("Search").font(mono(size::XL).tracking(-0.4)).color(i.ink)).child(
                text(format!("{}{n} result{} · local index", if n >= 500 { "500+ " } else { "" }, if n == 1 { "" } else { "s" }))
                    .font(mono(size::XS))
                    .color(i.muted),
            ),
        )
        .child(chips);
    let body = if s.items.is_empty() {
        col().w_full().grow(1.0).center().gap(8.0).px(32.0).child(text("No matches").font(mono(size::MD)).color(i.emphasis)).child(
            text("Try fewer words, or an operator: from: to: subject: has:attachment is:unread in:")
                .font(sans(size::SM, 400.0))
                .color(i.muted)
                .wrap()
                .align(rune::Align::Center),
        )
    } else {
        col().key("list-scroll").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(result_rows(s, i))
    };
    col().key("list").w(LIST_W).h_full().min_h(0.0).fill(i.surface).border_sides([0.0, 1.0, 0.0, 1.0], i.border).child(head).child(body)
}

fn empty_list(s: &AppState, i: &Ink) -> El {
    // First sync (`states-02`): skeleton rows with the highlight sweeping down the list.
    if !s.accounts.is_empty() && !s.syncing_accounts.is_empty() {
        let mut c = col().key("skeleton").role("status").label("Syncing").w_full().grow(1.0).min_h(0.0).clip_soft(0.0);
        for n in 0..8 {
            c = c.child(parts::skeleton_row(i, n, LIST_W));
        }
        return c;
    }
    let (title, body) = if s.accounts.is_empty() {
        ("No mailboxes yet", "Add an IMAP mailbox to bring its mail here. Gmail is coming soon.")
    } else if !s.syncing_accounts.is_empty() {
        ("Syncing", "Fetching the newest mail from your servers.")
    } else {
        ("Nothing here", "No messages match.")
    };
    // `states-01`: the mark breathes (`nib-glow`); title and body rise in 90 ms apart (`zero-in`).
    let zero = |e: El, n: f32| e.enter(motion::rise(6.0), 0.38).enter_delay(n * 0.09);
    let mut c = col()
        .key(format!("empty-{title}"))
        .w_full()
        .grow(1.0)
        .center()
        .gap(8.0)
        .px(32.0)
        .child(zero(motion::looped(icon(&icons::MARK, 24.0).color(i.border_strong).mb(8.0), motion::NIB_GLOW), 0.0))
        .child(zero(text(title).font(mono(size::MD)).color(i.emphasis), 1.0))
        .child(zero(text(body).font(sans(size::SM, 400.0)).color(i.muted).wrap().align(rune::Align::Center), 2.0));
    if s.accounts.is_empty() {
        c = c.child(
            parts::button(i, "empty-add", "Add mailbox", None, parts::Tone::Ghost, parts::Size::Sm)
                .mt(8.0)
                .on_press(AppState::open_add_account),
        );
    }
    c
}
