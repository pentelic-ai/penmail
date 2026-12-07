//! The 400 pt message list pane: headers for All Inboxes, Needs reply, Snoozed & Scheduled,
//! Folder tree views, Follow-ups, Search, Account filter bar + footer, Bulk selection mode +
//! floating batch bar, Morning briefing hero card, virtualized rows, and empty/first-sync states.

use std::borrow::Cow;
use std::collections::HashSet;

use pm_core::MailboxRole;
use pm_store::SmartView;
use rune::{Color, El, GrowthSpec, Key, KeyEvent, ScrollSpec, Tx, col, el, icon, row, text};

use crate::icons;
use crate::inbox_view::{Density, GroupBy, SnoozeFilter, follow_up_pill, snooze_return_pill};
use crate::keys::Command;
use crate::motion::{self, Enter};
use crate::state::{AppState, Folder};
use crate::theme::{Ink, account_hue, mono, sans, size};
use crate::ui::parts::{self, TagTone, account_dot, chip, kbd, label};
use crate::ui::tooltip;

use super::ROW_H;
use super::briefing;
use super::row::{arriving_row, header_height_for, local_offset_secs, msg_row, now, row_height_for, total_row_height};
use super::status::coverage_bar;

pub(crate) fn list_key(s: &mut AppState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if tx.text_focused() {
        return false;
    }
    let plain = !ev.mods.cmd && !ev.mods.ctrl && !ev.mods.alt;
    let focus_idx = |s: &AppState, tx: &mut Tx, item_idx: Option<usize>| {
        if let Some(n) = item_idx
            && let Some(it) = s.items.get(n)
        {
            tx.focus(it.meta.id.to_string(), true);
        }
    };
    if ev.is_command('a') && !ev.mods.ctrl && !ev.mods.alt {
        if ev.mods.shift {
            if s.inbox.is_bulk_active() {
                s.deselect_all();
                return true;
            }
            return false;
        }
        s.select_all_visible();
        return true;
    }
    match &ev.key {
        Key::Down if plain && ev.mods.shift => {
            let n = s.extend_bulk_select(1);
            focus_idx(s, tx, n);
        }
        Key::Up if plain && ev.mods.shift => {
            let n = s.extend_bulk_select(-1);
            focus_idx(s, tx, n);
        }
        Key::Text(t) if plain && (t == "J" || (ev.mods.shift && t == "j")) => {
            let n = s.extend_bulk_select(1);
            focus_idx(s, tx, n);
        }
        Key::Text(t) if plain && (t == "K" || (ev.mods.shift && t == "k")) => {
            let n = s.extend_bulk_select(-1);
            focus_idx(s, tx, n);
        }
        Key::Down if plain => {
            let n = s.move_focus(1);
            focus_idx(s, tx, n);
        }
        Key::Up if plain => {
            let n = s.move_focus(-1);
            focus_idx(s, tx, n);
        }
        Key::Text(t) if plain && !ev.mods.shift && t == "j" => {
            let n = s.move_focus(1);
            focus_idx(s, tx, n);
        }
        Key::Text(t) if plain && !ev.mods.shift && t == "k" => {
            let n = s.move_focus(-1);
            focus_idx(s, tx, n);
        }
        Key::Text(t) if plain && !ev.mods.shift && t == "x" => {
            let vis = s.visible();
            if let Some(p) = s.selected.and_then(|sel| vis.iter().position(|&v| v == sel)) {
                let id = s.items[vis[p]].meta.id.clone();
                s.toggle_bulk_select(id, p);
            }
        }
        Key::Escape if plain && !ev.mods.shift && s.inbox.is_bulk_active() => {
            s.deselect_all();
        }
        Key::Home if plain => {
            let vis = s.visible();
            if let Some(&n) = vis.first() {
                if ev.mods.shift {
                    s.range_bulk_select(0);
                } else {
                    s.inbox.clear_bulk();
                    s.select(n);
                }
                focus_idx(s, tx, Some(n));
            }
        }
        Key::End if plain => {
            let vis = s.visible();
            if let Some(&n) = vis.last() {
                if ev.mods.shift {
                    s.range_bulk_select(vis.len() - 1);
                } else {
                    s.inbox.clear_bulk();
                    s.select(n);
                }
                focus_idx(s, tx, Some(n));
            }
        }
        Key::Tab if plain && !ev.mods.shift => {
            #[cfg(target_os = "macos")]
            if pm_render::reader::focus() {
                s.reader_focused = true;
                tx.blur();
                return true;
            }
            if s.reader.html_preview.is_some() {
                tx.focus("html-email-canvas", true);
                return true;
            }
            if s.body.text.is_some() {
                tx.focus("reader-text", true);
                return true;
            }
            if s.body.html.is_some() {
                tx.focus("reader-slot", true);
                return true;
            }
            return false;
        }
        _ => return false,
    }
    true
}

/// Compact segmented control (`Standard | Compact`, `Messages | Conversations`).
fn segmented(i: &Ink, key: &str, left_label: &str, right_label: &str, right_active: bool, h: f32) -> (El, El, El) {
    let seg_btn = |k: String, lbl: &str, active: bool, left_border: bool| {
        let mut b = row()
            .key(k)
            .role("tab")
            .label(lbl)
            .focusable(true)
            .h(h - 2.0)
            .px(7.0)
            .center()
            .fill(if active { i.accent_soft } else { Color::TRANSPARENT })
            .hover_fill(if active { i.accent_soft } else { i.hover })
            .child(text(lbl).font(mono(size::XS)).color(if active { i.ink } else { i.muted }));
        if left_border && active {
            b = b.border_sides([0.0, 0.0, 0.0, 1.0], i.border_strong);
        }
        b
    };
    let shell = row().key(key).h(h).fill(i.bg).border(1.0, i.border).center_y();
    let l = seg_btn(format!("{key}-left"), left_label, !right_active, false);
    let r = seg_btn(format!("{key}-right"), right_label, right_active, true);
    (shell, l, r)
}

/// Clickable `InbAccountFilterDot` row (`inbox-unified`, `inbox-03`, `inbox-06`).
fn account_filter_row(s: &AppState, i: &Ink) -> El {
    let filtering = !s.inbox.account_filter.is_empty();
    let mut dots = row().gap(if filtering { 3.0 } else { 8.0 }).center_y();
    for a in &s.accounts {
        let id = a.id.clone();
        let selected = filtering && s.inbox.account_filter.contains(&a.id);
        let dimmed = filtering && !selected;
        let has_auth_issue = s.sys.auth_issue_for(&a.id).is_some();
        let has_tls_issue = s.sys.tls_issue_for(&a.id).is_some();
        let unreachable = s.sys.unreachable_for(&a.id);
        let mut tip = if selected {
            format!("Stop filtering by {} ({})", a.label(), a.email)
        } else {
            format!("Filter by {} ({})", a.label(), a.email)
        };
        if has_auth_issue {
            tip.push_str(" · Sign-in required");
        } else if has_tls_issue {
            tip.push_str(" · Certificate warning");
        } else if let Some(u) = unreachable {
            tip.push_str(" · ");
            tip.push_str(&u.tooltip(s.now_secs()));
        }
        let mut dot_btn = row()
            .key(format!("filter-dot-{}", a.id))
            .role("button")
            .label(format!("Filter by {}", a.label()))
            .help(tip)
            .focusable(true)
            .size(if filtering { 18.0 } else { 14.0 }, if filtering { 18.0 } else { 14.0 })
            .radius(9.0)
            .center()
            .fill(if selected { i.accent_soft } else { Color::TRANSPARENT })
            .hover_fill(if selected { i.accent_soft } else { i.hover })
            .border(1.0, if selected { i.accent } else { Color::TRANSPARENT })
            .on_press(move |s: &mut AppState| s.toggle_account_filter(id.clone()))
            .child(account_dot(a.color, 8.0));
        // F (`states-04`) / X: a mailbox that needs sign-in, has a changed certificate, or can't connect wears a warning ring.
        if !selected && (has_auth_issue || has_tls_issue || unreachable.is_some()) {
            dot_btn = dot_btn.border(1.0, i.warning);
        }
        if dimmed {
            dot_btn = dot_btn.opacity(0.36);
        }
        dots = dots.child(dot_btn);
    }

    let right: El = if filtering {
        row()
            .key("filter-reset")
            .role("button")
            .label("Reset account filter")
            .focusable(true)
            .on_press(AppState::clear_account_filter)
            .child(text("Reset").font(mono(size::XS)).color(i.accent))
    } else if s.inbox.merged_mode {
        row()
            .gap(4.0)
            .center_y()
            .child(text("cross-mailbox").font(mono(size::XS)).color(i.muted))
            .child(text("on").font(mono(size::XS)).color(i.accent))
    } else {
        let multi = matches!(s.folder, Folder::AllInboxes | Folder::Starred | Folder::NeedsReply | Folder::SmartView(_));
        let txt = if !s.sys.network_online {
            "cached locally"
        } else if multi {
            "all mailboxes"
        } else {
            "one mailbox"
        };
        text(txt).font(mono(size::XS)).color(i.muted)
    };

    row()
        .w_full()
        .mt(10.0)
        .pb(if filtering { 10.0 } else { 0.0 })
        .gaps(6.0, 10.0)
        .justify_between()
        .center_y()
        .flex_wrap()
        .child(row().gap(if filtering { 6.0 } else { 10.0 }).center_y().child(label("From", i.muted)).child(dots))
        .child(right)
}

/// Active account filter summary strip (`inbox-03-account-filter.html`).
fn account_filter_strip(s: &AppState, i: &Ink) -> El {
    let n_sel = s.inbox.account_filter.len();
    let n_tot = s.accounts.len();
    let mut labels = row().grow(1.0).min_w(0.0).gap(10.0).justify_end().center_y();
    for id in s.inbox.account_filter.iter().take(2) {
        if let Some(a) = s.account(id) {
            let local = a.email.split_once('@').map(|(l, _)| format!("{l}@")).unwrap_or_else(|| a.email.clone());
            labels = labels.child(
                row()
                    .shrink()
                    .min_w(0.0)
                    .gap(4.0)
                    .center_y()
                    .child(account_dot(a.color, 6.0))
                    .child(text(local).font(mono(size::XS)).color(i.muted).truncate()),
            );
        }
    }
    row()
        .key("filter-summary-strip")
        .w_full()
        .py(7.0)
        .px(16.0)
        .gap(8.0)
        .center_y()
        .justify_between()
        .fill(i.bg)
        .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
        .enter(motion::rise(-3.0), motion::ROW)
        .child(
            row()
                .key("filter-clear-tag")
                .role("button")
                .label("Clear mailbox filter")
                .shrink_by(0.0)
                .on_press(AppState::clear_account_filter)
                .child(parts::tag(i, &format!("Showing {n_sel} of {n_tot} mailboxes"), TagTone::Accent, false, true)),
        )
        .child(labels)
}

/// Filtered scope footer pinned at the bottom of the list (`inbox-03-account-filter.html`).
fn account_filter_footer(s: &AppState, i: &Ink) -> El {
    let other_accts = s.accounts.len().saturating_sub(s.inbox.account_filter.len());
    let other_unread: u32 = s
        .accounts
        .iter()
        .filter(|a| !s.inbox.account_filter.contains(&a.id))
        .map(|a| {
            s.inbox
                .account_unreads
                .get(&a.id)
                .copied()
                .unwrap_or_else(|| s.items.iter().filter(|it| it.meta.account == a.id && it.meta.unread()).count() as u32)
        })
        .sum();
    row()
        .key("filter-scope-footer")
        .w_full()
        .py(10.0)
        .px(16.0)
        .gap(8.0)
        .center_y()
        .justify_between()
        .fill(i.bg)
        .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
        .child(
            text(format!("{other_unread} unread in {other_accts} other mailbox{}", if other_accts == 1 { "" } else { "es" }))
                .font(mono(size::XS))
                .color(i.muted)
                .truncate(),
        )
        .child(
            row()
                .key("filter-show-all")
                .role("button")
                .label("Show all mailboxes")
                .gap(6.0)
                .center_y()
                .on_press(AppState::clear_account_filter)
                .child(text("Show all").font(mono(size::XS)).color(i.accent))
                .child(kbd(i, "Esc")),
        )
}

/// Bulk multi-select range bar (`inbox-04-bulk-select.html`).
fn bulk_mode_strip(s: &AppState, i: &Ink, vis_len: usize) -> El {
    let selected_n = s.bulk_count();
    let all_checked = s.inbox.all_visible_selected(vis_len);
    let entire_folder = s.inbox.entire_folder_selected();
    let sel_all_k = s.keymap.shortcut_string(Command::SelectAll);
    let (range_text, hint_tag) = if entire_folder {
        (format!("All {} in folder", crate::inbox_view::format_thousands(selected_n)), sel_all_k.as_str())
    } else if s.inbox.bulk_query.is_some() && all_checked {
        (format!("All {} visible", crate::inbox_view::format_thousands(selected_n)), sel_all_k.as_str())
    } else if let Some((lo, hi)) = s.inbox.bulk_range {
        (format!("Range {}-{}", lo + 1, hi + 1), "⇧ Shift-click")
    } else {
        (format!("{} selected", crate::inbox_view::format_thousands(selected_n)), "⇧ Shift-click")
    };
    let right_btn = if all_checked {
        tooltip::cmd(
            row()
                .key("bulk-deselect-all")
                .role("button")
                .label("Deselect all")
                .on_press(AppState::deselect_all)
                .child(text("Deselect all").font(mono(size::XS)).color(i.muted)),
            &s.keymap,
            Command::DeselectAll,
        )
    } else {
        tooltip::cmd(
            row()
                .key("bulk-select-all")
                .role("button")
                .label("Select all")
                .on_press(AppState::select_all_visible)
                .child(text("Select all").font(mono(size::XS)).color(i.muted)),
            &s.keymap,
            Command::SelectAll,
        )
    };
    let master_check = row()
        .key("bulk-master-check")
        .role("checkbox")
        .label("Toggle select all")
        .size(14.0, 14.0)
        .radius(3.0)
        .center()
        .fill(if selected_n == 0 { i.surface } else { i.accent })
        .border(1.0, if selected_n == 0 { i.border_strong } else { i.accent })
        .on_press(|s: &mut AppState| {
            if s.has_bulk_selection() {
                s.deselect_all();
            } else {
                s.select_all_visible();
            }
        })
        .children((selected_n > 0).then(|| icon(if all_checked { &icons::CHECK } else { &icons::MINUS }, 10.0).color(i.on_accent)));
    let master_check = if s.has_bulk_selection() {
        tooltip::cmd_label(master_check, &s.keymap, "Clear selection", Command::DeselectAll)
    } else {
        tooltip::cmd_label(master_check, &s.keymap, "Select all visible conversations", Command::SelectAll)
    };
    row()
        .key("bulk-strip")
        .w_full()
        .py(7.0)
        .pl(14.0)
        .pr(16.0)
        .gap(10.0)
        .center_y()
        .fill(i.bg)
        .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
        .child(master_check)
        .child(text(range_text).font(mono(size::XS)).color(i.emphasis))
        .child(parts::tag(i, hint_tag, TagTone::Accent, false, false))
        .child(el().grow(1.0))
        .child(right_btn)
}

/// Floating bulk action dock pinned at bottom of the message list (`inbox-04-bulk-select.html`).
pub(crate) fn bulk_floating_bar(s: &AppState, i: &Ink, vis_len: usize) -> El {
    let stats = s.bulk_summary_stats();
    let n = stats.total;
    let n_accts = stats.accounts.len();
    let mut dots = row().gap(4.0).center_y();
    for acct in stats.accounts.iter().take(4) {
        dots = dots.child(account_dot(acct.color, 6.0));
    }

    let dock_btn = |key: &str, lbl: &str, hint: Option<&str>, primary: bool| {
        let mut r = row()
            .key(key)
            .role("button")
            .label(lbl)
            .focusable(true)
            .h(28.0)
            .px(7.0)
            .gap(5.0)
            .center_y()
            .fill(if primary { i.subtle } else { Color::TRANSPARENT })
            .hover_fill(i.hover)
            .border(1.0, if primary { i.border } else { Color::TRANSPARENT })
            .press_scale(0.98)
            .child(text(lbl).font(sans(size::XS, 500.0)).color(if primary { i.ink } else { i.emphasis }));
        if let Some(k) = hint {
            r = r.child(kbd(i, k));
        }
        r
    };

    let status_text = if n_accts > 0 {
        format!("{} selected · {} account{}", crate::inbox_view::format_thousands(n), n_accts, if n_accts == 1 { "" } else { "s" })
    } else {
        format!("{} selected", crate::inbox_view::format_thousands(n))
    };

    let mut dock = col()
        .key("bulk-dock")
        .w_full()
        .fill(i.bg)
        .border(1.0, i.border_strong)
        .shadow(12.0, 32.0, i.shadow)
        .enter(motion::rise(10.0), motion::PANE)
        .child(
            row()
                .w_full()
                .h(30.0)
                .px(12.0)
                .gap(8.0)
                .center_y()
                .fill(i.subtle)
                .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                .child(dots)
                .child(text(status_text).font(mono(size::XS)).color(i.ink).shrink().min_w(0.0).truncate())
                .child(el().grow(1.0).min_w(0.0))
                .child(tooltip::keys(
                    row()
                        .key("bulk-dock-clear")
                        .role("button")
                        .label("Clear selection")
                        .gap(5.0)
                        .shrink_by(0.0)
                        .center_y()
                        .on_press(AppState::deselect_all)
                        .child(text("Clear").font(mono(size::XS)).color(i.muted))
                        .child(kbd(i, "Esc")),
                    "Clear selection",
                    ["Esc"],
                )),
        );

    if s.can_select_all_in_folder(vis_len) {
        let folder_total = s.effective_folder_total(vis_len);
        let action_label = format!("Select all {} in this folder", crate::inbox_view::format_thousands(folder_total));
        dock = dock.child(
            row()
                .key("bulk-folder-banner")
                .w_full()
                .h(28.0)
                .px(12.0)
                .gap(8.0)
                .center_y()
                .justify_between()
                .fill(i.accent_soft)
                .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                .child(
                    text(format!("All {} loaded", crate::inbox_view::format_thousands(vis_len)))
                        .font(mono(size::XS))
                        .color(i.muted)
                        .shrink_by(0.0),
                )
                .child(
                    row()
                        .key("bulk-select-all-folder")
                        .role("button")
                        .label(action_label.clone())
                        .focusable(true)
                        .px(4.0)
                        .py(2.0)
                        .shrink()
                        .min_w(0.0)
                        .hover_fill(i.hover)
                        .on_press(AppState::select_all_in_folder)
                        .child(text(action_label).font(mono(size::XS)).color(i.accent).truncate()),
                ),
        );
    } else if s.inbox.entire_folder_selected() {
        dock = dock.child(
            row()
                .key("bulk-folder-banner")
                .w_full()
                .h(26.0)
                .px(12.0)
                .gap(8.0)
                .center_y()
                .justify_between()
                .fill(i.accent_soft)
                .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                .child(
                    text(format!("All {} in this folder selected", crate::inbox_view::format_thousands(n)))
                        .font(mono(size::XS))
                        .color(i.accent)
                        .truncate(),
                ),
        );
    }

    let arch_k = s.keymap.shortcut_string(Command::Archive);
    let snz_k = s.keymap.shortcut_string(Command::Snooze);
    let read_lbl = if stats.any_unread { "Mark read" } else { "Mark unread" };
    let dock = dock.child(
        row()
            .w_full()
            .h(38.0)
            .px(5.0)
            .gap(2.0)
            .center_y()
            .justify_between()
            .child(tooltip::cmd(
                dock_btn("bulk-archive", "Archive", Some(&arch_k), true).on_press(AppState::archive),
                &s.keymap,
                Command::Archive,
            ))
            .child(tooltip::cmd(
                dock_btn("bulk-snooze", "Snooze", Some(&snz_k), false).on_press(AppState::open_snooze),
                &s.keymap,
                Command::Snooze,
            ))
            .child(el().w(1.0).h(16.0).fill(i.border))
            .child(tooltip::cmd(dock_btn("bulk-move", "Move", None, false).on_press(AppState::open_move), &s.keymap, Command::Move))
            .child(tooltip::cmd_label(
                dock_btn("bulk-label", "Label", None, false).on_press(AppState::open_move),
                &s.keymap,
                "Label or move",
                Command::Move,
            ))
            .child(tooltip::cmd_label(
                dock_btn("bulk-mark-read", read_lbl, None, false).on_press(AppState::toggle_read),
                &s.keymap,
                read_lbl,
                Command::ToggleRead,
            )),
    );
    col().key("bulk-dock-wrap").w_full().px(10.0).pt(8.0).pb(12.0).fill(i.surface).child(dock)
}

/// Header for Needs reply (`inbox-02-compact-needs-reply.html`): compact rhythm, By account /
/// By date chips, Standard | Compact density toggle, and preview toggle.
fn needs_reply_header(s: &AppState, i: &Ink, vis_len: usize) -> El {
    let (seg_shell, seg_std, seg_cmp) = segmented(i, "density-seg", "Standard", "Compact", s.inbox.density == Density::Compact, 22.0);
    let seg = seg_shell
        .child(seg_std.on_press(|s: &mut AppState| s.set_density(Density::Standard)))
        .child(seg_cmp.on_press(|s: &mut AppState| s.set_density(Density::Compact)));

    col()
        .w_full()
        .pt(8.0)
        .px(16.0)
        .pb(7.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(
            row()
                .w_full()
                .justify_between()
                .items_end()
                .child(text("Needs reply").font(mono(size::XL).tracking(-0.4)).color(i.ink).truncate())
                .child(
                    row().key("toggle-preview").role("button").label("Toggle preview").on_press(AppState::toggle_preview).child(
                        text(format!("{vis_len} open · preview {}", if s.inbox.show_preview { "on" } else { "off" }))
                            .font(mono(size::XS))
                            .color(i.muted),
                    ),
                ),
        )
        .child(
            row()
                .w_full()
                .mt(6.0)
                .gap(6.0)
                .center_y()
                .child(
                    chip(i, "By account", None, false, s.inbox.group_by == GroupBy::Account)
                        .key("chip-by-account")
                        .on_press(|s: &mut AppState| s.set_group_by(GroupBy::Account)),
                )
                .child(
                    chip(i, "By date", None, false, s.inbox.group_by == GroupBy::Date)
                        .key("chip-by-date")
                        .on_press(|s: &mut AppState| s.set_group_by(GroupBy::Date)),
                )
                .child(el().grow(1.0))
                .child(seg),
        )
}

/// Header for Snoozed & Scheduled (`inbox-05-snoozed-scheduled.html`).
fn snoozed_header(s: &AppState, i: &Ink) -> El {
    let n_all = s.items.len() as u32;
    let now_ts = now(s);
    let n_72h =
        s.items.iter().filter(|it| s.inbox.snoozed_until.get(&it.meta.id).copied().unwrap_or(0) <= now_ts + 72 * 3600).count() as u32;
    let n_sched = s.inbox.scheduled_drafts.len() as u32;
    let distinct_accts: HashSet<&pm_core::AccountId> = s.items.iter().map(|it| &it.meta.account).collect();

    col()
        .w_full()
        .pt(14.0)
        .px(16.0)
        .pb(10.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(
            row().w_full().justify_between().items_end().child(text("Snoozed").font(mono(size::XL).tracking(-0.4)).color(i.ink)).child(
                text(format!(
                    "{n_all} thread{} · {} account{}",
                    if n_all == 1 { "" } else { "s" },
                    distinct_accts.len(),
                    if distinct_accts.len() == 1 { "" } else { "s" }
                ))
                .font(mono(size::XS))
                .color(i.muted),
            ),
        )
        .child(
            row()
                .mt(10.0)
                .gap(6.0)
                .child(
                    chip(i, "All", Some(n_all), false, s.inbox.snooze_filter == SnoozeFilter::All)
                        .key("chip-snooze-all")
                        .on_press(|s: &mut AppState| s.inbox.snooze_filter = SnoozeFilter::All),
                )
                .child(
                    chip(i, "Next 72h", Some(n_72h), false, s.inbox.snooze_filter == SnoozeFilter::Next72h)
                        .key("chip-snooze-72h")
                        .on_press(|s: &mut AppState| s.inbox.snooze_filter = SnoozeFilter::Next72h),
                )
                .child(
                    chip(i, "Scheduled send", Some(n_sched), false, s.inbox.snooze_filter == SnoozeFilter::ScheduledSend)
                        .key("chip-snooze-scheduled")
                        .on_press(|s: &mut AppState| s.inbox.snooze_filter = SnoozeFilter::ScheduledSend),
                ),
        )
}

/// Scheduled drafts list when the "Scheduled send" chip is active in Snoozed (`inbox-05`).
fn scheduled_drafts_list(s: &AppState, i: &Ink) -> El {
    if s.inbox.scheduled_drafts.is_empty() {
        return col()
            .w_full()
            .grow(1.0)
            .center()
            .gap(8.0)
            .px(32.0)
            .child(text("No scheduled sends").font(mono(size::MD)).color(i.emphasis))
            .child(
                text("Use the clock button in Compose to schedule a message for later.")
                    .font(sans(size::SM, 400.0))
                    .color(i.muted)
                    .wrap()
                    .align(rune::Align::Center),
            );
    }
    let now_ts = now(s);
    let mut c = col().key("scheduled-rows").w_full();
    for d in &s.inbox.scheduled_drafts {
        let color = s.account(&d.account).map(|a| a.color).unwrap_or(0);
        let when = d
            .send_at
            .map(|t| snooze_return_pill(t, now_ts, s.snooze_offset()).replace("Returns", "Sends"))
            .unwrap_or_else(|| "Scheduled".into());
        let draft_id = d.id.clone();
        c = c.child(
            row()
                .key(format!("sched-{}", d.id))
                .w_full()
                .h(ROW_H)
                .pl(14.0)
                .pr(16.0)
                .py(10.0)
                .gap(10.0)
                .fill(i.surface)
                .hover_fill(i.hover)
                .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                .child(el().pin(Some(0.0), Some(0.0), None, Some(0.0)).w(2.0).fill(account_hue(color)))
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(
                            row()
                                .w_full()
                                .gap(6.0)
                                .center_y()
                                .child(text(format!("To: {}", d.to)).font(sans(size::MD, 500.0)).color(i.ink).grow(1.0).truncate())
                                .child(
                                    row()
                                        .key(format!("sched-cancel-{}", d.id))
                                        .role("button")
                                        .label("Cancel send")
                                        .on_press(move |s: &mut AppState| {
                                            s.inbox.scheduled_drafts.retain(|x| x.id != draft_id);
                                            if !s.sample {
                                                crate::worker::undo_send(draft_id.clone());
                                            }
                                            s.notice = Some(("Scheduled send cancelled and returned to Drafts".into(), false));
                                        })
                                        .child(text("Cancel").font(mono(size::XS)).color(i.accent)),
                                ),
                        )
                        .child(
                            text(if d.subject.is_empty() { "(no subject)".into() } else { d.subject.clone() })
                                .font(sans(size::SM, 400.0))
                                .color(i.emphasis)
                                .truncate(),
                        )
                        .child(text(pm_core::snippet_of(&d.body, 120)).font(sans(size::SM, 400.0)).color(i.muted).truncate())
                        .child(
                            row()
                                .w_full()
                                .mt(4.0)
                                .gap(6.0)
                                .center_y()
                                .child(text(format!("from {}", d.from.email)).font(mono(size::XS)).color(i.muted).grow(1.0).truncate())
                                .child(parts::tag(i, &when, TagTone::Accent, true, false)),
                        ),
                ),
        );
    }
    col().key("list-scroll").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(c)
}

/// Follow-ups smart view list (Plus, lead decision 6).
fn follow_ups_view(s: &AppState, i: &Ink, list_w: f32) -> El {
    let now_ts = now(s);
    let n_due = s.inbox.follow_ups.iter().filter(|f| f.triggered || f.remind_at <= now_ts).count();
    let n_all = s.inbox.follow_ups.len();
    let head = col()
        .w_full()
        .pt(14.0)
        .px(16.0)
        .pb(10.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(
            row()
                .w_full()
                .justify_between()
                .items_end()
                .child(text("Follow-ups").font(mono(size::XL).tracking(-0.4)).color(i.ink))
                .child(text(format!("{n_due} due · {n_all} tracked")).font(mono(size::XS)).color(i.muted)),
        )
        .child(row().mt(10.0).gap(6.0).child(chip(i, "All", Some(n_all as u32), false, true)).child(chip(
            i,
            "Resurfaced",
            Some(n_due as u32),
            true,
            false,
        )));

    let body = if s.inbox.follow_ups.is_empty() {
        col()
            .w_full()
            .grow(1.0)
            .center()
            .gap(8.0)
            .px(32.0)
            .child(icon(&icons::BELL, 22.0).color(i.border_strong))
            .child(text("No pending follow-ups").font(mono(size::MD)).color(i.emphasis))
            .child(
                text("Turn on \"Remind if no reply\" when sending a message to resurface it unread if nobody replies.")
                    .font(sans(size::SM, 400.0))
                    .color(i.muted)
                    .wrap()
                    .align(rune::Align::Center),
            )
    } else {
        let mut c = col().key("followup-rows").w_full();
        let mut wrote_due = false;
        let mut wrote_wait = false;
        for f in &s.inbox.follow_ups {
            let due = f.triggered || f.remind_at <= now_ts;
            if due && !wrote_due {
                wrote_due = true;
                c = c.child(
                    row()
                        .w_full()
                        .h(26.0)
                        .px(16.0)
                        .gap(8.0)
                        .center_y()
                        .fill(i.bg)
                        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                        .child(icon(&icons::BELL, 13.0).color(i.accent))
                        .child(label("Due · resurfaced unread", i.accent)),
                );
            } else if !due && !wrote_wait {
                wrote_wait = true;
                c = c.child(
                    row()
                        .w_full()
                        .h(26.0)
                        .px(16.0)
                        .gap(8.0)
                        .center_y()
                        .fill(i.bg)
                        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                        .child(icon(&icons::CLOCK, 13.0).color(i.icon))
                        .child(label("Waiting for reply", i.muted)),
                );
            }
            let color = s.account(&f.account).map(|a| a.color).unwrap_or(0);
            let email = s.account(&f.account).map(|a| a.email.clone()).unwrap_or_default();
            let on = s.inbox.selected_follow_up.as_deref() == Some(f.id.as_str());
            let pill = follow_up_pill(f, now_ts, s.snooze_offset());
            let fu_id = f.id.clone();
            c = c.child(
                row()
                    .key(format!("fu-row-{}", f.id))
                    .role("listitem")
                    .label(format!("{}, {}", f.recipient, f.subject))
                    .focusable(true)
                    .w_full()
                    .h(ROW_H)
                    .gap(10.0)
                    .pl(14.0)
                    .pr(16.0)
                    .pt(10.0)
                    .pb(12.0)
                    .fill(if on { i.accent_soft } else { i.surface })
                    .hover_fill(if on { i.accent_soft } else { i.hover })
                    .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                    .on_press(move |s: &mut AppState| s.inbox.selected_follow_up = Some(fu_id.clone()))
                    .child(el().pin(Some(0.0), Some(0.0), None, Some(0.0)).w(2.0).fill(account_hue(color)))
                    .child(el().size(6.0, 6.0).mt(7.0).radius(3.0).fill(if due { i.accent } else { Color::TRANSPARENT }))
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(2.0)
                            .child(
                                row().w_full().gap(6.0).center_y().child(
                                    text(f.recipient.clone())
                                        .font(sans(size::MD, if due { 600.0 } else { 400.0 }))
                                        .color(i.ink)
                                        .grow(1.0)
                                        .truncate(),
                                ),
                            )
                            .child(text(f.subject.clone()).font(sans(size::SM, 400.0)).color(i.emphasis).truncate())
                            .child(text(f.snippet.clone()).font(sans(size::SM, 400.0)).color(i.muted).truncate())
                            .child(
                                row()
                                    .w_full()
                                    .mt(4.0)
                                    .gap(6.0)
                                    .center_y()
                                    .child(text(format!("↗ {email}")).font(mono(size::XS)).color(i.muted).grow(1.0).truncate())
                                    .child(parts::tag(i, &pill, if due { TagTone::Accent } else { TagTone::Warning }, true, false)),
                            ),
                    ),
            );
        }
        col().key("list-scroll").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(c)
    };

    col()
        .key("list")
        .w(list_w)
        .h_full()
        .min_h(0.0)
        .fill(i.surface)
        .border_sides([0.0, 1.0, 0.0, 1.0], i.border)
        .opacity(1.0)
        .frame_motion(motion::spring(motion::PAGE))
        .width_leads()
        .opacity_motion(motion::in_out(motion::PAGE))
        .child(head)
        .child(body)
}

/// Header for an individual folder selected from the sidebar tree (`inbox-07-sidebar-tree.html`).
fn mailbox_folder_header(s: &AppState, i: &Ink, account: &pm_core::AccountId, name: &str, breadcrumb: &str) -> El {
    let color = s.account(account).map(|a| a.color).unwrap_or(0);
    let total = s.items.len() as u32;
    let unread = s.items.iter().filter(|it| it.meta.unread()).count() as u32;

    // Offer child subfolder chips if any mailboxes nest beneath this folder.
    let prefix = format!("{name}/");
    let children: Vec<(String, u32)> = s
        .inbox
        .mailboxes
        .iter()
        .filter(|m| &m.account == account && m.remote_name.starts_with(&prefix))
        .map(|m| (m.name.clone(), m.unread))
        .collect();

    let mut chips = row()
        .mt(10.0)
        .gap(6.0)
        .child(chip(i, "All", Some(total), false, !s.unread_only && s.inbox.folder_subfilter.is_none()).key("chip-all").on_press(
            |s: &mut AppState| {
                s.unread_only = false;
                s.inbox.folder_subfilter = None;
            },
        ))
        .child(chip(i, "Unread", Some(unread), false, s.unread_only).key("chip-unread").on_press(|s: &mut AppState| {
            s.unread_only = !s.unread_only;
        }));
    for (sub_name, sub_cnt) in children.into_iter().take(2) {
        let active = s.inbox.folder_subfilter.as_deref() == Some(sub_name.as_str());
        let sn = sub_name.clone();
        chips =
            chips.child(chip(i, &sub_name, (sub_cnt > 0).then_some(sub_cnt), false, active).key(format!("chip-sub-{sub_name}")).on_press(
                move |s: &mut AppState| {
                    if s.inbox.folder_subfilter.as_deref() == Some(sn.as_str()) {
                        s.inbox.folder_subfilter = None;
                    } else {
                        s.inbox.folder_subfilter = Some(sn.clone());
                    }
                },
            ));
    }

    col()
        .w_full()
        .pt(14.0)
        .px(16.0)
        .pb(10.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(
            row()
                .gap(6.0)
                .mb(4.0)
                .center_y()
                .child(account_dot(color, 6.0))
                .child(text(breadcrumb.to_owned()).font(mono(size::XS)).color(i.muted).truncate()),
        )
        .child(
            row()
                .w_full()
                .gap(10.0)
                .justify_between()
                .items_end()
                .child(text(name.to_owned()).font(mono(size::XL).tracking(-0.4)).color(i.ink).truncate())
                .child(text(format!("{total} threads · {unread} unread")).font(mono(size::XS)).color(i.muted)),
        )
        .child(chips)
}

/// One mailbox's list header (`command-06` jump target): its dot, name, unread · provider, the
/// usual chips, and the address with its ⌘ slot.
fn account_header(s: &AppState, i: &Ink, acct_id: &pm_core::AccountId) -> El {
    let Some((slot_idx, acct)) = s.accounts.iter().enumerate().find(|(_, a)| &a.id == acct_id) else { return el() };
    let acct_unread = s.account_unread(&acct.id);
    let provider = s.provider_name(acct);
    let slot = slot_idx + 1;
    col()
        .w_full()
        .pt(14.0)
        .px(16.0)
        .pb(10.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(
            row()
                .w_full()
                .gap(10.0)
                .justify_between()
                .items_end()
                .child(
                    row()
                        .grow(1.0)
                        .gap(8.0)
                        .center_y()
                        .min_w(0.0)
                        .child(account_dot(acct.color, 8.0))
                        .shrink()
                        .child(text(acct.label()).font(mono(size::XL).tracking(-0.4)).color(i.ink).max_w(180.0).truncate()),
                )
                .child(text(format!("{acct_unread} unread · {provider}")).font(mono(size::XS)).color(i.muted)),
        )
        .child(
            row()
                .mt(10.0)
                .gap(6.0)
                .child(chip(i, "All", None, false, !s.unread_only && !s.attachments_only).key("chip-all").on_press(|s: &mut AppState| {
                    s.unread_only = false;
                    s.attachments_only = false;
                }))
                .child(parts::chip_rolling(i, "chip-unread", "Unread", acct_unread, s.fx.unread_rose, s.unread_only).on_press(
                    |s: &mut AppState| {
                        s.unread_only = !s.unread_only;
                    },
                ))
                .child(chip(i, "Attachments", None, false, s.attachments_only).key("chip-attach").on_press(|s: &mut AppState| {
                    s.attachments_only = !s.attachments_only;
                })),
        )
        .child(
            row()
                .mt(10.0)
                .gap(8.0)
                .center_y()
                .justify_between()
                .child(text(acct.email.clone()).font(mono(size::XS)).color(i.muted).truncate())
                .child(text(format!("⌘{slot}")).font(mono(size::XS)).color(i.muted)),
        )
}

pub(super) fn list(s: &AppState, i: &Ink, list_w: f32) -> El {
    if let Folder::Search(q) = &s.folder {
        return search_list(s, i, q, list_w);
    }
    if s.folder == Folder::SmartView(SmartView::FollowUps) {
        return follow_ups_view(s, i, list_w);
    }
    if s.folder == Folder::Outbox {
        return outbox_list(s, i, list_w);
    }
    let vis = s.visible();
    let vis_len = vis.len();
    let filtering_accts = !s.inbox.account_filter.is_empty();
    let bulk_active = s.inbox.is_bulk_active();
    let briefing_visible =
        s.folder == Folder::AllInboxes && s.inbox.show_briefing && !s.inbox.briefing_dismissed && !bulk_active && !filtering_accts;

    let n_unread: u32 = if filtering_accts {
        s.accounts
            .iter()
            .filter(|a| s.inbox.account_filter.contains(&a.id))
            .map(|a| {
                s.inbox
                    .account_unreads
                    .get(&a.id)
                    .copied()
                    .unwrap_or_else(|| s.items.iter().filter(|it| it.meta.account == a.id && it.meta.unread()).count() as u32)
            })
            .sum()
    } else if s.folder == Folder::AllInboxes && s.unread > 0 {
        s.unread
    } else {
        s.items.iter().filter(|it| it.meta.unread()).count() as u32
    };

    let n_nr: u32 = if filtering_accts {
        let own = s.own_emails();
        s.items
            .iter()
            .filter(|it| s.inbox.account_filter.contains(&it.meta.account) && pm_store::is_needs_reply(&it.meta, &own, false))
            .count() as u32
    } else if s.folder == Folder::AllInboxes && s.inbox.needs_reply_count > 0 {
        s.inbox.needs_reply_count
    } else {
        let own = s.own_emails();
        s.items.iter().filter(|it| pm_store::is_needs_reply(&it.meta, &own, false)).count() as u32
    };

    let head = match &s.folder {
        Folder::NeedsReply => {
            let h = needs_reply_header(s, i, vis_len);
            if bulk_active { col().w_full().child(h).child(bulk_mode_strip(s, i, vis_len)) } else { h }
        }
        Folder::Snoozed => {
            let h = snoozed_header(s, i);
            if bulk_active { col().w_full().child(h).child(bulk_mode_strip(s, i, vis_len)) } else { h }
        }
        Folder::Mailbox { account, name, breadcrumb, .. } => {
            let h = mailbox_folder_header(s, i, account, name, breadcrumb);
            if bulk_active { col().w_full().child(h).child(bulk_mode_strip(s, i, vis_len)) } else { h }
        }
        Folder::Account(acct_id) if !filtering_accts && !bulk_active && s.accounts.iter().any(|a| &a.id == acct_id) => {
            account_header(s, i, acct_id)
        }
        _ => {
            let n_acc = if filtering_accts { s.inbox.account_filter.len() } else { s.accounts.len() };
            let title_right: El = if bulk_active && s.has_bulk_selection() {
                let stats = s.bulk_summary_stats();
                text(format!(
                    "{} selected · {} account{}",
                    crate::inbox_view::format_thousands(stats.total),
                    stats.accounts.len(),
                    if stats.accounts.len() == 1 { "" } else { "s" }
                ))
                .font(mono(size::XS))
                .color(i.accent)
            } else if crate::onboarding::sync_panel_visible(s) {
                let sum = crate::onboarding::sync_summary(s);
                let paused = s.onboarding.backfill_paused;
                let txt = if paused { "backfill paused".to_owned() } else { format!("syncing {} of {}", sum.syncing, sum.total_accounts) };
                text(txt).font(mono(size::XS)).color(if paused { i.warning } else { i.accent })
            } else if !s.sys.network_online {
                // F (`states-03`): offline, with what's waiting to go out.
                let q = s.sys.queued_count();
                row().gap(6.0).center_y().child(icon(&icons::WIFI_OFF, 13.0).color(i.warning)).child(
                    text(if q > 0 { format!("offline · {q} queued") } else { "offline".into() }).font(mono(size::XS)).color(i.warning),
                )
            } else if let Some(drag) = &s.macos.drag.row {
                // G's drag (`states-09`): the header counts what's in flight.
                text(format!("moving {} thread{}", drag.thread_count, if drag.thread_count == 1 { "" } else { "s" }))
                    .font(mono(size::XS))
                    .color(i.accent)
            } else if s.inbox.merged_mode && s.folder == Folder::AllInboxes {
                let (seg_shell, seg_msg, seg_conv) = segmented(i, "view-mode-seg", "Messages", "Conversations", true, 24.0);
                seg_shell
                    .child(seg_msg.on_press(|s: &mut AppState| s.set_merged_mode(false)))
                    .child(seg_conv.on_press(|s: &mut AppState| s.set_merged_mode(true)))
            } else if briefing_visible {
                let active_n = briefing::summary(s).active_mailboxes;
                text(format!("{n_unread} unread · {active_n} active")).font(mono(size::XS)).color(i.muted)
            } else if s.folder == Folder::Starred {
                let distinct: HashSet<&pm_core::AccountId> = s.items.iter().map(|it| &it.meta.account).collect();
                text(format!("{} starred · {} account{}", s.items.len(), distinct.len(), if distinct.len() == 1 { "" } else { "s" }))
                    .font(mono(size::XS))
                    .color(i.muted)
            } else if s.sys.paused_or_expired_count() > 0 {
                // F (`states-04`): unread across the mailboxes that are still syncing.
                let (active, total) = s.active_account_counts();
                row()
                    .child(crate::ui::parts::rolling_number("head-unread", i64::from(n_unread), mono(size::XS), i.muted, s.fx.unread_rose))
                    .child(text(format!(" unread · {active} of {total} active")).font(mono(size::XS)).color(i.muted))
            } else {
                row()
                    .child(crate::ui::parts::rolling_number("head-unread", i64::from(n_unread), mono(size::XS), i.muted, s.fx.unread_rose))
                    .child(
                        text(format!(" unread · {n_acc} account{}", if n_acc == 1 { "" } else { "s" })).font(mono(size::XS)).color(i.muted),
                    )
            };

            let all_selected = !s.unread_only && !s.attachments_only && !s.inbox.needs_reply_only && !s.inbox.merged_only;
            let chips = if s.inbox.merged_mode && s.folder == Folder::AllInboxes {
                let n_merged = s.inbox.merged_info.values().filter(|c| c.is_cross_account()).count() as u32;
                row()
                    .mt(10.0)
                    .gap(6.0)
                    .child(chip(i, "All", None, false, all_selected).key("chip-all").help("Show all conversations").on_press(
                        |s: &mut AppState| {
                            s.unread_only = false;
                            s.attachments_only = false;
                            s.inbox.needs_reply_only = false;
                            s.inbox.merged_only = false;
                        },
                    ))
                    .child(
                        chip(i, "Merged", Some(n_merged), true, s.inbox.merged_only)
                            .key("chip-merged")
                            .help("Show cross-mailbox merged conversations")
                            .on_press(|s: &mut AppState| {
                                s.inbox.merged_only = !s.inbox.merged_only;
                            }),
                    )
                    .child(
                        crate::ui::parts::chip_rolling(i, "chip-unread", "Unread", n_unread, s.fx.unread_rose, s.unread_only)
                            .help("Show only unread conversations")
                            .on_press(|s: &mut AppState| {
                                s.unread_only = !s.unread_only;
                            }),
                    )
                    .child(
                        chip(i, "Needs reply", Some(n_nr), false, s.inbox.needs_reply_only)
                            .key("chip-needs-reply")
                            .help("Show threads waiting on your reply")
                            .on_press(|s: &mut AppState| {
                                s.inbox.needs_reply_only = !s.inbox.needs_reply_only;
                            }),
                    )
            } else {
                row()
                    .w_full()
                    .mt(if briefing_visible { 8.0 } else { 10.0 })
                    .gaps(6.0, 6.0)
                    .flex_wrap()
                    .child(chip(i, "All", None, false, all_selected).key("chip-all").help("Show all messages in this view").on_press(
                        |s: &mut AppState| {
                            s.unread_only = false;
                            s.attachments_only = false;
                            s.inbox.needs_reply_only = false;
                        },
                    ))
                    .child(
                        crate::ui::parts::chip_rolling(i, "chip-unread", "Unread", n_unread, s.fx.unread_rose, s.unread_only)
                            .help("Show only unread messages")
                            .on_press(|s: &mut AppState| {
                                s.unread_only = !s.unread_only;
                            }),
                    )
                    .child(
                        chip(i, "Needs reply", (n_nr > 0).then_some(n_nr), true, s.inbox.needs_reply_only)
                            .key("chip-needs-reply")
                            .help("Show threads waiting on your reply")
                            .on_press(|s: &mut AppState| {
                                s.inbox.needs_reply_only = !s.inbox.needs_reply_only;
                            }),
                    )
                    .child(
                        chip(i, "Attachments", None, false, s.attachments_only)
                            .key("chip-attach")
                            .help("Show messages with attachments")
                            .on_press(|s: &mut AppState| {
                                s.attachments_only = !s.attachments_only;
                            }),
                    )
            };

            let mut hdr_inner = col()
                .w_full()
                .pt(if briefing_visible { 12.0 } else { 14.0 })
                .px(16.0)
                .pb(if filtering_accts || bulk_active {
                    0.0
                } else if briefing_visible {
                    8.0
                } else {
                    10.0
                })
                .child(
                    row()
                        .w_full()
                        .gaps(2.0, 10.0)
                        .justify_between()
                        .items_end()
                        .flex_wrap()
                        .child(text(s.folder_title()).font(mono(size::XL).tracking(-0.4)).color(i.ink).shrink_by(0.0))
                        .child(title_right),
                )
                .child(chips);

            if !briefing_visible && !bulk_active {
                hdr_inner = hdr_inner.child(account_filter_row(s, i));
            }
            let mut hdr =
                col().key("list-head-std").w_full().border_sides([0.0, 0.0, 1.0, 0.0], i.border).child(hdr_inner.key("list-hdr-inner"));
            if bulk_active {
                hdr = hdr.child(bulk_mode_strip(s, i, vis_len).mt(12.0));
            } else if filtering_accts {
                hdr = hdr.child(account_filter_strip(s, i));
            }
            hdr
        }
    };

    let initial_sync = crate::onboarding::sync_panel_visible(s);
    let body = if initial_sync {
        initial_sync_list(s, i, &vis)
    } else if s.folder == Folder::Snoozed && s.inbox.snooze_filter == SnoozeFilter::ScheduledSend {
        scheduled_drafts_list(s, i)
    } else if vis.is_empty() {
        empty_list(s, i)
    } else {
        let rows = message_rows(s, i, vis.clone(), "Messages");
        // `arch-slide` / `snz-fold`: a row the action removed leaves its way while the stack
        // closes the gap on its growth spring (`arch-collapse`).
        let rows = match motion::row_exit(s.fx.exit) {
            Some((t, curve)) => rows.child_exit(t).child_exit_motion(curve),
            None => rows,
        };
        col().key("list-scroll").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(rows)
    };

    let mut pane = col()
        .key("list")
        .w(list_w)
        .h_full()
        .min_h(0.0)
        .fill(i.surface)
        .border_sides([0.0, 1.0, 0.0, 1.0], i.border)
        .opacity(1.0)
        .frame_motion(motion::spring(motion::PAGE))
        .width_leads()
        .opacity_motion(motion::in_out(motion::PAGE))
        .child(head.key("list-head"))
        .child(if initial_sync {
            if s.onboarding.backfill_paused {
                el().key("list-coverage").w_full().h(2.0).fill(i.border)
            } else {
                parts::progress_indeterminate(i, "sync-list-prog", 0.0, i.accent, parts::ProgressSize::Xs).key("list-coverage")
            }
        } else {
            match crate::ui::skeleton::check_all_drawer(s, i, list_w) {
                // F (`states-06`): ⌘R's "Checking N accounts…" drawer takes the coverage bar's place.
                Some(drawer) => col().key("list-coverage").w_full().child(drawer),
                None => match coverage_bar(s, i, list_w) {
                    Some(bar) => col().key("list-coverage").w_full().child(bar),
                    None => el().key("list-coverage"),
                },
            }
        });
    // F's account-level recovery cards (`states-04`, `states-05`), most urgent first.
    if let Some(auth) = s.sys.active_auth_banner() {
        pane = pane.child(crate::ui::banners::auth_expired_banner(s, i, auth));
    }
    if let Some(tls) = s.sys.active_tls_banner() {
        pane = pane.child(crate::ui::banners::tls_mismatch_card(i, tls, false, true));
    }
    if let Some(rl) = s.sys.rate_limits.first() {
        pane = pane.child(crate::ui::banners::rate_limited_card(i, rl, s.now_secs(), false, true));
    }
    if let Some((acct, info)) = s.active_unreachable_banner() {
        pane = pane.child(crate::ui::banners::account_unreachable_banner(s, i, acct, info));
    }
    if let Some(prompt) = s.sys.send_denied.as_ref() {
        pane = pane.child(crate::ui::banners::send_denied_banner(i, prompt));
    }
    if let Some(sw) = s.sys.shared_warnings.iter().find(|w| !w.dismissed) {
        pane = pane.child(crate::ui::banners::shared_warning_banner(s, i, sw));
    }
    if let Some(disk) = s.sys.disk.as_ref().filter(|d| d.low && !s.sys.disk_dismissed) {
        pane = pane.child(crate::ui::banners::disk_full_card(i, disk, false, true));
    }
    if briefing_visible {
        pane = pane.child(briefing::card(s, i));
    }
    pane = pane.child(body);
    if filtering_accts {
        pane = pane.child(account_filter_footer(s, i));
    }
    if s.has_bulk_selection() {
        pane = pane.child(bulk_floating_bar(s, i, vis_len));
    }
    pane
}

fn result_rows(s: &AppState, i: &Ink) -> El {
    message_rows(s, i, s.visible(), "Results")
}

/// The virtual message list. `vis` (the visible item indices) is computed once per view and
/// shared by the row closures, so a 10k-row list doesn't refilter once per row; rows read their
/// neighbours from it for group headers and bulk ranges.
fn message_rows(s: &AppState, i: &Ink, vis: Vec<usize>, label: &str) -> El {
    let vis = std::rc::Rc::new(vis);
    let row_ink = *i;
    let (v_key, v_row, v_h) = (vis.clone(), vis.clone(), vis.clone());
    let base_h = row_height_for(s);
    let hdr_h = header_height_for(s);
    let date_grouped = s.folder != Folder::Snoozed && s.inbox.group_by == GroupBy::Date;
    let off_secs = local_offset_secs();
    let now_day = (now(s) + off_secs).div_euclid(86_400);
    let idle_active = motion::idle_loops_active();
    col()
        .key("rows")
        .role("list")
        .label(label)
        .w_full()
        .growth(GrowthSpec { spring: motion::SPRING_PANE, ..GrowthSpec::default() })
        .virtual_rows(
            vis.len(),
            base_h,
            move |s: &AppState, n| match v_key.get(n).and_then(|&k| s.items.get(k)) {
                Some(it) => Cow::Borrowed(it.meta.id.as_str()),
                None => Cow::Borrowed(""),
            },
            move |s: &AppState, n| match v_row.get(n) {
                Some(&k) if k < s.items.len() => motion::with_idle_loops(idle_active, || msg_row(s, &row_ink, &v_row, n, k)),
                _ => el(),
            },
        )
        .virtual_row_heights(move |s: &AppState, n| {
            let &idx = v_h.get(n)?;
            let it = s.items.get(idx)?;
            if date_grouped {
                let has_hdr = if n == 0 {
                    true
                } else {
                    let prev = s.items.get(v_h[n - 1])?;
                    let bucket = |ts: i64| match now_day - (ts + off_secs).div_euclid(86_400) {
                        ..=0 => 0u8,
                        1 => 1,
                        2..=6 => 2,
                        _ => 3,
                    };
                    bucket(prev.meta.date) != bucket(it.meta.date)
                };
                Some(if has_hdr { base_h + hdr_h } else { base_h })
            } else {
                Some(total_row_height(s, &v_h, n))
            }
        })
        .reveal_selected(true)
        .virtual_selected_row(s.selected_item().map(|it| it.meta.id.as_str()))
        .on_key(list_key)
}

/// The list in search mode, after "Command · 03 Search": the operators as chips, the count,
/// and the matches (scoped to `account_filter` when active).
fn search_list(s: &AppState, i: &Ink, q: &str, list_w: f32) -> El {
    if s.items.is_empty() {
        return crate::ui::search::no_results_list(s, i, q);
    }
    let parsed = pm_store::query::parse(q);
    let mut chips = row().w_full().min_w(0.0).mt(12.0).gap(6.0).flex_wrap();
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
    let scope =
        if s.inbox.account_filter.is_empty() { "local index".to_owned() } else { format!("{} filtered", s.inbox.account_filter.len()) };
    let mut head = col()
        .key("search-list-head")
        .w_full()
        .pt(16.0)
        .px(16.0)
        .pb(if s.inbox.is_bulk_active() { 0.0 } else { 12.0 })
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(
            row().w_full().justify_between().items_end().child(text("Search").font(mono(size::XL).tracking(-0.4)).color(i.ink)).child(
                text(format!("{}{n} result{} · {scope}", if n >= 500 { "500+ " } else { "" }, if n == 1 { "" } else { "s" }))
                    .font(mono(size::XS))
                    .color(i.muted),
            ),
        )
        .child(chips);
    if s.inbox.is_bulk_active() {
        head = head.child(bulk_mode_strip(s, i, n).mt(12.0));
    }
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
    let mut pane = col()
        .key("list")
        .w(list_w)
        .h_full()
        .min_h(0.0)
        .fill(i.surface)
        .border_sides([0.0, 1.0, 0.0, 1.0], i.border)
        .opacity(1.0)
        .frame_motion(motion::spring(motion::PAGE))
        .width_leads()
        .opacity_motion(motion::in_out(motion::PAGE))
        .child(head)
        .child(body);
    if s.has_bulk_selection() {
        pane = pane.child(bulk_floating_bar(s, i, n));
    }
    pane
}

/// Initial sync list body (`states-02`): newest arriving rows on top, skeleton backfill rows
/// below, and a pinned streaming footer with overall percentage.
fn initial_sync_list(s: &AppState, i: &Ink, vis: &[usize]) -> El {
    let sum = crate::onboarding::sync_summary(s);
    let paused = s.onboarding.backfill_paused;
    let mut stack = col().w_full();
    if !vis.is_empty() {
        stack = stack.child(
            row()
                .w_full()
                .pt(12.0)
                .px(16.0)
                .pb(6.0)
                .justify_between()
                .center_y()
                .fill(i.surface)
                .child(label("Today · Arriving", i.muted))
                .child(label("newest first", i.muted)),
        );
        for (vis_pos, &idx) in vis.iter().enumerate() {
            stack = stack.child(arriving_row(s, i, vis_pos, idx));
        }
    }
    stack = stack.child(
        row()
            .w_full()
            .pt(12.0)
            .px(16.0)
            .pb(6.0)
            .justify_between()
            .center_y()
            .fill(i.surface)
            .child(label("Fetching threads", i.muted))
            .child(label(if paused { "paused" } else { "backfilling" }, i.muted)),
    );
    let skel_count = if vis.is_empty() { 8 } else { 4 };
    for k in 0..skel_count {
        stack = stack.child(crate::ui::skeleton::skeleton_row(i, k, s.sys.list_compact));
    }
    let foot_left = if paused {
        "Backfill paused · newest mail ready".to_owned()
    } else {
        let n = sum.syncing.max(1);
        format!("Streaming older threads from {n} account{}…", if n == 1 { "" } else { "s" })
    };
    let foot_right = if sum.overall_pct > 0 { format!("{}%", sum.overall_pct) } else { "…".into() };
    let footer = row()
        .key("sync-list-footer")
        .w_full()
        .py(10.0)
        .px(16.0)
        .justify_between()
        .center_y()
        .fill(i.bg)
        .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
        .child(text(foot_left).font(mono(size::XS)).color(i.muted).truncate())
        .child(text(foot_right).font(mono(size::XS)).color(i.muted));
    col()
        .key("initial-sync-list")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(col().w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(stack))
        .child(footer)
}

fn empty_list(s: &AppState, i: &Ink) -> El {
    // First sync (`states-02` / `states-06`) or an empty list waiting on a visible fetch:
    // skeleton rows with the highlight sweeping down the list.
    if !s.accounts.is_empty() && s.sync_visible() {
        return crate::ui::skeleton::skeleton_list(i, s.sys.list_compact, 8);
    }
    let (title, body) = if s.accounts.is_empty() {
        ("No mailboxes yet", "Add an IMAP mailbox to bring its mail here. Gmail is coming soon.")
    } else if s.sync_visible() {
        ("Syncing", "Fetching the newest mail from your servers.")
    } else if s.folder == Folder::NeedsReply {
        ("All caught up", "No threads are waiting for your reply.")
    } else if s.folder == Folder::Starred {
        ("Nothing starred", "Press S on any message to star it here.")
    } else if s.folder == Folder::Snoozed {
        ("Nothing snoozed", "Press H on any message to snooze it until later.")
    } else if s.folder == Folder::Role(MailboxRole::Drafts) {
        ("No drafts", "Press C to start a new message.")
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
        .child(zero(
            motion::once_if_active(icon(&icons::MARK, 24.0).key("empty-list-nib").color(i.border_strong).mb(8.0), motion::NIB_GLOW),
            0.0,
        ))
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

fn outbox_list(s: &AppState, i: &Ink, list_w: f32) -> El {
    let n = s.sys.outbox.len();
    let status_txt = if !s.sys.network_online {
        format!("{n} queued · offline")
    } else if n == 0 {
        "empty".into()
    } else {
        format!("{n} message{}", if n == 1 { "" } else { "s" })
    };
    let head = col().w_full().pt(16.0).px(16.0).pb(12.0).border_sides([0.0, 0.0, 1.0, 0.0], i.border).child(
        row()
            .w_full()
            .justify_between()
            .items_end()
            .child(text("Outbox").font(mono(size::XL).tracking(-0.4)).color(i.ink))
            .child(text(status_txt).font(mono(size::XS)).color(if !s.sys.network_online { i.warning } else { i.muted })),
    );
    let mut pane = col()
        .key("list")
        .w(list_w)
        .h_full()
        .min_h(0.0)
        .fill(i.surface)
        .border_sides([0.0, 1.0, 0.0, 1.0], i.border)
        .opacity(1.0)
        .frame_motion(motion::spring(motion::PAGE))
        .width_leads()
        .opacity_motion(motion::in_out(motion::PAGE))
        .child(head);
    if let Some(rl) = s.sys.rate_limits.first() {
        pane = pane.child(crate::ui::banners::rate_limited_card(i, rl, s.now_secs(), false, true));
    }
    if s.sys.outbox.is_empty() {
        return pane.child(
            col()
                .key("outbox-empty")
                .w_full()
                .grow(1.0)
                .center()
                .gap(8.0)
                .px(32.0)
                .child(icon(&icons::UPLOAD, 24.0).color(i.border_strong))
                .child(text("Outbox is empty").font(mono(size::MD)).color(i.emphasis))
                .child(
                    text("Messages queued offline, rate-limited, or waiting to retry appear here.")
                        .font(sans(size::SM, 400.0))
                        .color(i.muted)
                        .wrap()
                        .align(rune::Align::Center),
                ),
        );
    }
    let mut rows = col().key("outbox-rows").role("list").label("Outbox messages").w_full();
    let now_ts = now(s);
    for (idx, d) in s.sys.outbox.iter().enumerate() {
        let on = s.sys.outbox_selected == Some(idx);
        let acct_color = s.account(&d.account).map(|a| a.color).unwrap_or(0);
        let retrying = crate::system::SystemState::is_draft_retrying(d);
        let badge = match d.state {
            pm_core::DraftState::Queued if retrying => crate::ui::banners::queued_badge(i, &format!("ob-q-{idx}"), "retrying"),
            pm_core::DraftState::Queued => crate::ui::banners::queued_badge(i, &format!("ob-q-{idx}"), "queued"),
            pm_core::DraftState::Sending => row()
                .h(17.0)
                .px(6.0)
                .gap(5.0)
                .center_y()
                .fill(i.accent_soft)
                .border(1.0, i.accent)
                .child(parts::spinner(&format!("ob-sp-{idx}"), parts::Spin::Sm, i.accent))
                .child(text("sending").font(mono(size::XS)).color(i.accent)),
            pm_core::DraftState::Failed => row()
                .h(17.0)
                .px(6.0)
                .center_y()
                .fill(crate::theme::srgb_mix(i.bg, i.danger, 0.12))
                .border(1.0, crate::theme::srgb_mix(i.border, i.danger, 0.5))
                .child(text("failed").font(mono(size::XS)).color(i.danger)),
            pm_core::DraftState::Scheduled => row()
                .h(17.0)
                .px(6.0)
                .center_y()
                .fill(i.accent_soft)
                .border(1.0, i.accent)
                .child(text("scheduled").font(mono(size::XS)).color(i.accent)),
            pm_core::DraftState::Draft => el(),
        };
        let to_lbl = if d.to.trim().is_empty() { "(no recipient)".to_owned() } else { d.to.clone() };
        let subj = if d.subject.trim().is_empty() { "(no subject)".to_owned() } else { d.subject.clone() };
        let snip = pm_core::snippet_of(&d.body, 120);
        let retry_msg = retrying.then(|| d.error.clone().unwrap_or_else(|| crate::system::TRANSIENT_SEND_RETRY_MSG.to_owned()));
        let mut body_col = col()
            .grow(1.0)
            .min_w(0.0)
            .gap(3.0)
            .child(
                row()
                    .w_full()
                    .gap(6.0)
                    .center_y()
                    .child(text(to_lbl.clone()).font(sans(size::MD, 500.0)).color(i.ink).grow(1.0).truncate())
                    .child(text(super::row::short_time(d.updated_at, now_ts)).font(mono(size::XS)).color(i.muted)),
            )
            .child(text(subj.clone()).font(sans(size::SM, 400.0)).color(i.emphasis).truncate())
            .child(text(snip).font(sans(size::SM, 400.0)).color(i.muted).truncate());
        if let Some(msg) = retry_msg {
            body_col = body_col.child(text(msg).key(format!("outbox-retry-msg-{}", d.id)).font(mono(size::XS)).color(i.warning).truncate());
        }
        body_col = body_col.child(
            row()
                .mt(3.0)
                .gap(6.0)
                .center_y()
                .child(text(format!("as {}", d.from.email)).font(mono(size::XS)).color(i.muted).truncate())
                .child(badge),
        );
        let r = row()
            .key(format!("outbox-row-{}", d.id))
            .role("listitem")
            .label(format!("{to_lbl}, {subj}"))
            .focusable(true)
            .focus_selected(on)
            .w_full()
            .gap(10.0)
            .pl(14.0)
            .pr(16.0)
            .py(12.0)
            .fill(if on { i.accent_soft } else { i.surface })
            .hover_fill(if on { i.accent_soft } else { i.hover })
            .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
            .on_press(move |s: &mut AppState| {
                s.sys.outbox_selected = Some(idx);
            })
            .child(el().pin(Some(0.0), Some(0.0), None, Some(0.0)).w(2.0).fill(if on {
                i.accent
            } else {
                crate::theme::account_hue(acct_color)
            }))
            .child(body_col);
        rows = rows.child(r);
    }
    pane.child(col().key("outbox-scroll").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(rows))
}
