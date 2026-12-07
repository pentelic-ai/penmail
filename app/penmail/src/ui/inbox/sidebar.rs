//! The inbox sidebar: 240 pt expanded navigation (primary views, accounts with expandable
//! folder trees and drag-to-reorder, smart views, user footer) and the 56 pt collapsed icon rail
//! with live hover tooltips (`inbox-unified`, `inbox-03`, `inbox-07`, `inbox-08`).

use pm_core::{Account, MailboxRole};
use pm_store::SmartView;
use rune::{Align, Color, El, Key, KeyEvent, ScrollSpec, Side, Transition, Tx, col, el, icon, row, text};

use crate::icons;
use crate::inbox_view::{RailHover, TreeNode, build_account_tree};
use crate::keys::Command;
use crate::motion::{self, Enter};
use crate::state::{AppState, Folder};
use crate::theme::{Ink, LABEL, account_hue, mono, sans, size};
use crate::ui::parts::{self, ProgressSize, TagTone, account_dot, avatar, icon_button, kbd, label};
use crate::ui::tooltip;

use super::RAIL_W;

pub(super) fn side_item(i: &Ink, key: String, lead: El, label_text: &str, count: Option<u32>, active: bool, folder: Folder) -> El {
    let f_ctx = folder.clone();
    let lbl_ctx = label_text.to_owned();
    let mut r = row()
        .key(key)
        .role("treeitem")
        .label(label_text)
        .focusable(true)
        .focus_selected(active)
        .level(1)
        .h(30.0)
        .mx(8.0)
        .px(12.0)
        .gap(10.0)
        .center_y()
        .fill(if active { i.accent_soft } else { Color::TRANSPARENT })
        .hover_fill(if active { i.accent_soft } else { i.hover })
        .on_press(move |s: &mut AppState| s.set_folder(folder.clone()))
        .on_secondary_press(move |s: &mut AppState, p, _| {
            s.macos.context_menu = Some(crate::macos::menus::ContextMenu::open_sidebar_smart([p.x, p.y], f_ctx.clone(), lbl_ctx.clone()));
        })
        .child(row().w(16.0).center().child(lead))
        .child(text(label_text).font(sans(size::SM, 400.0)).color(if active { i.ink } else { i.text }).grow(1.0).truncate());
    if let Some(n) = count.filter(|n| *n > 0) {
        r = r.child(text(n.to_string()).font(mono(size::XS)).color(if active { i.accent } else { i.muted }));
    }
    r
}

fn section_accounts(s: &AppState, i: &Ink) -> El {
    let filtering = !s.inbox.account_filter.is_empty();
    let paused = s.sys.paused_or_expired_count();
    let initial_sync = crate::onboarding::sync_panel_visible(s);
    let syncing_n = if initial_sync { crate::onboarding::sync_summary(s).syncing } else { 0 };
    let count_text = if filtering {
        format!("{} / {}", s.inbox.account_filter.len(), s.accounts.len())
    } else if initial_sync {
        if s.onboarding.backfill_paused { "paused".into() } else { format!("{syncing_n} syncing") }
    } else if paused > 0 {
        // F (`states-04`): mailboxes waiting on sign-in, a certificate or a rate limit.
        format!("{paused} paused")
    } else {
        s.accounts.len().to_string()
    };
    let count_color = if filtering {
        i.accent
    } else if initial_sync && s.onboarding.backfill_paused {
        i.warning
    } else if initial_sync {
        i.muted
    } else if paused > 0 {
        i.warning
    } else {
        i.muted
    };
    let add_btn = tooltip::cmd(
        row()
            .key("add-account")
            .role("button")
            .label("Add mailbox")
            .focusable(true)
            .size(16.0, 16.0)
            .center()
            .hover_fill(i.hover)
            .on_press(AppState::open_add_account)
            .child(icon(&icons::PLUS, 11.0).color(i.icon)),
        &s.keymap,
        Command::AddMailbox,
    )
    .help_side(Side::Right);
    let right = if initial_sync {
        row().gap(4.0).center_y().child(label(count_text, count_color))
    } else {
        row().gap(4.0).center_y().child(text(count_text).font(LABEL).color(count_color)).child(add_btn)
    };
    row().w_full().pt(16.0).pb(6.0).pl(20.0).pr(16.0).center_y().justify_between().child(label("Accounts", i.muted)).child(right)
}

fn section_smart(s: &AppState, i: &Ink, count: usize) -> El {
    if s.inbox.smart_views_collapsed {
        return row()
            .key("toggle-smart-views")
            .role("button")
            .label("Smart views")
            .focusable(true)
            .expanded(false)
            .w_full()
            .pt(14.0)
            .pb(4.0)
            .pl(18.0)
            .pr(20.0)
            .gap(8.0)
            .center_y()
            .hover_fill(i.hover)
            .on_press(|s: &mut AppState| s.inbox.smart_views_collapsed = false)
            .child(icon(&icons::CHEVRON_RIGHT, 12.0).color(i.icon))
            .child(label("Smart views", i.muted).grow(1.0))
            .child(text(count.to_string()).font(LABEL).color(i.muted));
    }
    row()
        .key("toggle-smart-views")
        .role("button")
        .label("Smart views")
        .focusable(true)
        .expanded(true)
        .w_full()
        .pt(18.0)
        .pb(6.0)
        .px(20.0)
        .center_y()
        .justify_between()
        .on_press(|s: &mut AppState| s.inbox.smart_views_collapsed = true)
        .child(label("Smart views", i.muted))
}

fn account_unread(s: &AppState, a: &Account) -> u32 {
    match s.inbox.account_unreads.get(&a.id) {
        Some(&n) => n,
        None => s.account_unread(&a.id),
    }
}

fn account_sync_row(s: &AppState, i: &Ink, a: &Account) -> Option<El> {
    if !crate::onboarding::sync_panel_visible(s) {
        return None;
    }
    match crate::onboarding::sync_state(s, a) {
        crate::onboarding::Sync::Syncing { stored, server } => {
            let frac = server.filter(|&n| n > 0 && stored > 0).map(|n| (stored as f32 / n as f32).clamp(0.02, 1.0));
            let pct_txt = match frac {
                Some(f) => format!("{}%", (f * 100.0).round() as u32),
                None => "…".into(),
            };
            let bar = match frac {
                Some(f) => parts::progress(i, &format!("sb-prog-{}", a.id), a.label(), f, account_hue(a.color), ProgressSize::Xs),
                None => parts::progress_indeterminate(i, &format!("sb-prog-ind-{}", a.id), 0.0, account_hue(a.color), ProgressSize::Xs),
            };
            Some(
                col()
                    .key(format!("f-acct-{}", a.id))
                    .role("treeitem")
                    .label(format!("{} {}", a.label(), pct_txt))
                    .focusable(true)
                    .focus_selected(false)
                    .level(1)
                    .mx(8.0)
                    .pl(12.0)
                    .pr(12.0)
                    .pt(6.0)
                    .pb(7.0)
                    .gap(5.0)
                    .hover_fill(i.hover)
                    .child(
                        row()
                            .w_full()
                            .gap(10.0)
                            .center_y()
                            .child(row().w(16.0).center().child(account_dot(a.color, 8.0)))
                            .child(text(a.label()).font(sans(size::SM, 400.0)).color(i.emphasis).grow(1.0).truncate())
                            .child(text(pct_txt).font(mono(size::XS)).color(i.muted)),
                    )
                    .child(row().w_full().pl(26.0).child(bar)),
            )
        }
        crate::onboarding::Sync::Queued => Some(
            row()
                .key(format!("f-acct-{}", a.id))
                .role("treeitem")
                .label(format!("{} queued", a.label()))
                .focusable(true)
                .focus_selected(false)
                .level(1)
                .h(30.0)
                .mx(8.0)
                .px(12.0)
                .gap(10.0)
                .center_y()
                .hover_fill(i.hover)
                .child(row().w(16.0).center().child(account_dot(a.color, 8.0)))
                .child(text(a.label()).font(sans(size::SM, 400.0)).color(i.muted).grow(1.0).truncate())
                .child(text("queued").font(mono(size::XS)).color(i.muted)),
        ),
        _ => None,
    }
}

fn parent_short(a: &Account, accounts: &[Account]) -> Option<String> {
    if !a.is_shared() {
        return None;
    }
    a.auth_account(accounts).map(|p| {
        let local = p.email.split('@').next().unwrap_or(&p.email);
        format!("{local}@")
    })
}

fn shared_child_display(a: &Account) -> String {
    let default_name = crate::shared::default_display_name(&a.email);
    if let Some(dn) = a.display_name.as_deref().map(str::trim).filter(|n| !n.is_empty())
        && !dn.eq_ignore_ascii_case(&default_name)
        && !dn.eq_ignore_ascii_case(&a.email)
    {
        return dn.to_owned();
    }
    let local = a.email.split('@').next().unwrap_or(&a.email);
    format!("{local}@")
}

fn account_row(s: &AppState, i: &Ink, a: &Account, tree_mode: bool) -> El {
    let f = Folder::Account(a.id.clone());
    let is_shared = a.is_shared();
    // A search scoped to this mailbox (D) keeps its row highlighted.
    let active = s.folder == f || (s.searching() && s.search_ui.scope_account.as_ref() == Some(&a.id));
    let expanded = s.inbox.expanded_accounts.contains(&a.id);
    let unread = account_unread(s, a);
    let count = if unread > 0 { Some(unread) } else { None };
    let failing = s.sync_errors.iter().any(|(id, _)| id == &a.id);
    let unreachable = s.sys.unreachable_for(&a.id);
    let help_text = if let Some(u) = unreachable {
        u.tooltip(s.now_secs())
    } else if is_shared {
        let via = parent_short(a, &s.accounts).unwrap_or_else(|| "parent".into());
        let ro = if a.send_mode == pm_core::SendMode::None { " · Read only" } else { "" };
        format!("{} · shared via {via}{ro}", a.email)
    } else {
        format!("{} · {}", a.email, s.provider_name(a))
    };
    let display_name = if is_shared { shared_child_display(a) } else { a.label().to_owned() };
    let row_label = if unreachable.is_some() { format!("{display_name}, can't connect") } else { display_name.clone() };
    let lead_el = match &s.fx.connected {
        // `prov-*` (motion-06): the mailbox that just connected draws its ring and pops a tick
        // over its dot, then settles back to the dot.
        Some((id, n)) if id == &a.id && !failing => row()
            .key(format!("connected-slot-{n}"))
            .fill(Color::TRANSPARENT)
            .size(14.0, 14.0)
            .center()
            .child(motion::once(account_dot(a.color, 8.0).key(format!("connected-dot-{n}")), motion::CONNECTED_DOT))
            .child(motion::connected_badge(14.0, i.success, i.success, *n).pin(Some(0.0), Some(0.0), None, None)),
        _ if failing => icon(&icons::ALERT, 12.0).color(i.warning),
        _ => account_dot(a.color, 8.0),
    };

    let filtering = !s.inbox.account_filter.is_empty();
    let in_filter = filtering && s.inbox.account_filter.contains(&a.id);
    let dimmed = filtering && !in_filter;

    if tree_mode {
        let acct_id = a.id.clone();
        let key_id = a.id.clone();
        let chev_id = a.id.clone();
        let chev_lbl = if expanded { "Collapse folders" } else { "Expand folders" };
        let chev = row()
            .key(format!("chev-{}", a.id))
            .role("button")
            .label(chev_lbl)
            .expanded(expanded)
            .help(chev_lbl)
            .help_side(Side::Right)
            .size(16.0, 20.0)
            .center()
            .on_press(move |s: &mut AppState| s.toggle_expand_account(chev_id.clone()))
            .child(icon(if expanded { &icons::CHEVRON_DOWN } else { &icons::CHEVRON_RIGHT }, 12.0).color(if expanded {
                i.muted
            } else {
                i.icon
            }));
        let mut r = row()
            .key(format!("f-acct-{}", a.id))
            .role("treeitem")
            .label(row_label)
            .help(help_text)
            .help_side(Side::Right)
            .focusable(true)
            .focus_selected(active)
            .expanded(expanded)
            .level(1)
            .h(30.0)
            .mx(8.0)
            .pl(if is_shared { 20.0 } else { 8.0 })
            .pr(12.0)
            .gap(8.0)
            .center_y()
            .fill(if active {
                i.accent_soft
            } else if in_filter {
                i.subtle
            } else {
                Color::TRANSPARENT
            })
            .hover_fill(if active { i.accent_soft } else { i.hover })
            .border_sides([0.0, 0.0, 0.0, 2.0], if active { i.accent } else { Color::TRANSPARENT })
            .on_key(move |s: &mut AppState, ev: &KeyEvent, _: &mut Tx| {
                let plain = !ev.mods.cmd && !ev.mods.ctrl && !ev.mods.alt && !ev.mods.shift;
                if plain && ev.key == Key::Right && !s.inbox.expanded_accounts.contains(&key_id) {
                    s.toggle_expand_account(key_id.clone());
                    return true;
                }
                if plain && ev.key == Key::Left && s.inbox.expanded_accounts.contains(&key_id) {
                    s.toggle_expand_account(key_id.clone());
                    return true;
                }
                false
            })
            .on_press(move |s: &mut AppState| {
                if s.inbox.expanded_accounts.contains(&acct_id) {
                    s.set_folder(Folder::Account(acct_id.clone()));
                } else {
                    s.toggle_expand_account(acct_id.clone());
                }
            })
            .child(chev)
            .child(lead_el)
            .child(
                text(display_name)
                    .font(sans(size::SM, if expanded || in_filter { 500.0 } else { 400.0 }))
                    .color(if active || expanded || in_filter { i.ink } else { i.text })
                    .grow(1.0)
                    .truncate(),
            );
        if unreachable.is_some() {
            r = r.child(el().key(format!("acct-unreachable-dot-{}", a.id)).size(6.0, 6.0).radius(3.0).shrink_by(0.0).fill(i.warning));
        }
        if let Some(n) = count {
            r = r.child(text(n.to_string()).font(mono(size::XS)).color(if active { i.accent } else { i.muted }));
        } else if is_shared {
            r = r.child(text("-").font(mono(size::XS)).color(i.muted));
        }
        let r = account_drop_and_menu(r, s, i, a);
        return if dimmed { r.opacity(0.5) } else { r };
    }

    let acct_id = a.id.clone();
    let key_id = a.id.clone();
    let mut r = row()
        .key(format!("f-acct-{}", a.id))
        .role("treeitem")
        .label(row_label)
        .help(help_text)
        .help_side(Side::Right)
        .focusable(true)
        .focus_selected(active)
        .expanded(expanded)
        .level(1)
        .h(30.0)
        .mx(8.0)
        .pl(if is_shared { 24.0 } else { 12.0 })
        .pr(12.0)
        .gap(10.0)
        .center_y()
        .fill(if active {
            i.accent_soft
        } else if in_filter {
            i.subtle
        } else {
            Color::TRANSPARENT
        })
        .hover_fill(if active { i.accent_soft } else { i.hover })
        .on_key(move |s: &mut AppState, ev: &KeyEvent, _: &mut Tx| {
            let plain = !ev.mods.cmd && !ev.mods.ctrl && !ev.mods.alt && !ev.mods.shift;
            if plain && ev.key == Key::Right && !s.inbox.expanded_accounts.contains(&key_id) {
                s.toggle_expand_account(key_id.clone());
                return true;
            }
            if plain && ev.key == Key::Left && s.inbox.expanded_accounts.contains(&key_id) {
                s.toggle_expand_account(key_id.clone());
                return true;
            }
            false
        })
        .on_press(move |s: &mut AppState| {
            if !s.inbox.account_filter.is_empty() {
                s.toggle_account_filter(acct_id.clone());
            } else if s.folder == Folder::Account(acct_id.clone()) {
                s.toggle_expand_account(acct_id.clone());
            } else {
                s.set_folder(Folder::Account(acct_id.clone()));
            }
        })
        .child(row().w(16.0).center().child(lead_el))
        .child(
            text(display_name)
                .font(sans(size::SM, if in_filter { 500.0 } else { 400.0 }))
                .color(if active || in_filter { i.ink } else { i.text })
                .grow(1.0)
                .truncate(),
        );
    if unreachable.is_some() {
        r = r.child(el().key(format!("acct-unreachable-dot-{}", a.id)).size(6.0, 6.0).radius(3.0).shrink_by(0.0).fill(i.warning));
    }
    if let Some(n) = count {
        r = r.child(text(n.to_string()).font(mono(size::XS)).color(if active { i.accent } else { i.muted }));
    } else if is_shared {
        r = r.child(text("-").font(mono(size::XS)).color(i.muted));
    }
    let r = account_drop_and_menu(r, s, i, a);
    if dimmed { r.opacity(0.5) } else { r }
}

/// G on an account row: right-click opens the account menu; during a message drag the row it's
/// over lights up as the drop target (`states-09`) and expands after 400 ms.
fn account_drop_and_menu(r: El, s: &AppState, i: &Ink, a: &Account) -> El {
    let id_ctx = a.id.clone();
    let drop = s.macos.drag.row.as_ref().and_then(|d| d.target.as_ref()).is_some_and(|t| t.matches_account(&a.id));
    let r = r.on_secondary_press(move |s: &mut AppState, p, _| {
        s.macos.context_menu = Some(crate::macos::menus::ContextMenu::open_sidebar_account([p.x, p.y], id_ctx.clone()));
    });
    if drop { r.fill(i.accent_soft).border(1.0, i.accent).child(text("Move").font(mono(size::XS)).color(i.accent)) } else { r }
}

/// F (`states-04`): a mailbox that needs sign-in, has a changed certificate, is rate-limited,
/// paused, or has a shared-mailbox access warning shows a 42 pt row with the reason under its name.
/// Shared-mailbox warnings never open the parent reconnect sheet.
fn account_warning_row(s: &AppState, i: &Ink, a: &Account) -> Option<El> {
    let shared_warn = s.sys.shared_warnings.iter().find(|w| w.account == a.id && !w.dismissed);
    let auth_issue = s.sys.auth_issue_for(&a.id);
    let tls_issue = s.sys.tls_issue_for(&a.id);
    let rate_issue = s.sys.rate_limits.iter().find(|r| r.account == a.id);
    let is_paused = s.sys.paused_accounts.contains(&a.id);
    if shared_warn.is_none() && auth_issue.is_none() && tls_issue.is_none() && rate_issue.is_none() && !is_paused {
        return None;
    }
    let is_shared = a.is_shared();
    let display = if is_shared { shared_child_display(a) } else { a.label().to_owned() };
    let (sub, tone, ic, open_parent_settings) = if let Some(w) = shared_warn {
        match w.kind {
            crate::shared::SharedWarningKind::NoAccess => ("no access", i.warning, &icons::ALERT_TRIANGLE, false),
            crate::shared::SharedWarningKind::NotFound => ("not found", i.danger, &icons::ALERT, false),
            crate::shared::SharedWarningKind::Consent { admin: true } => ("needs admin", i.warning, &icons::ALERT_TRIANGLE, true),
            crate::shared::SharedWarningKind::Consent { admin: false } => ("allow access", i.warning, &icons::ALERT_TRIANGLE, true),
        }
    } else if auth_issue.is_some() {
        ("sign in required", i.warning, &icons::ALERT_TRIANGLE, false)
    } else if tls_issue.is_some() {
        ("certificate changed", i.danger, &icons::SHIELD_ALERT, false)
    } else if rate_issue.is_some() {
        ("rate-limited", i.warning, &icons::CLOCK, false)
    } else {
        ("sync paused", i.warning, &icons::ALERT_TRIANGLE, false)
    };
    let aid = a.id.clone();
    let parent_id = a.parent.clone();
    let is_auth = auth_issue.is_some() && !is_shared;
    let active = s.folder == Folder::Account(a.id.clone());
    Some(
        row()
            .key(format!("f-acct-{}", a.id))
            .role("treeitem")
            .label(format!("{display}, {sub}"))
            .focusable(true)
            .focus_selected(active)
            .level(1)
            .h(42.0)
            .mx(8.0)
            .pl(if is_shared { 24.0 } else { 10.0 })
            .pr(12.0)
            .gap(10.0)
            .center_y()
            .fill(crate::theme::srgb_mix(i.bg, tone, 0.08))
            .hover_fill(crate::theme::srgb_mix(i.bg, tone, 0.14))
            .border_sides([0.0, 0.0, 0.0, 2.0], tone)
            .on_press(move |s: &mut AppState| {
                if open_parent_settings && let Some(pid) = &parent_id {
                    s.open_settings(crate::settings::Section::AccountDetail);
                    if let Some(st) = &mut s.settings {
                        st.detail_account = Some(pid.clone());
                    }
                } else if is_auth {
                    s.open_reauth(&aid);
                } else {
                    s.set_folder(Folder::Account(aid.clone()));
                }
            })
            .child(row().w(16.0).center().child(account_dot(a.color, 8.0)))
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(1.0)
                    .child(text(display).font(sans(size::SM, 400.0)).color(i.ink).truncate())
                    .child(text(sub).font(mono(size::XS)).color(tone).truncate()),
            )
            .child(icon(ic, 15.0).color(tone)),
    )
}

fn drop_line(i: &Ink) -> El {
    row()
        .key("tree-drop-line")
        .ml(26.0)
        .mr(14.0)
        .my(4.0)
        .h(2.0)
        .fill(i.accent)
        .child(el().pin(Some(-3.0), Some(-2.0), None, None).size(6.0, 6.0).radius(3.0).fill(i.accent))
}

fn tree_item(s: &AppState, i: &Ink, a: &Account, node: &TreeNode, idx: usize) -> El {
    let mb = &node.mailbox;
    let active = matches!(&s.folder, Folder::Mailbox { mailbox, .. } if mailbox == &mb.id);
    let dragging = s.inbox.dragging_folder.as_ref().is_some_and(|(_, id)| id == &mb.id);
    let hovered = s.inbox.hover_tree_folder.as_ref() == Some(&mb.id);
    let g_drop = s.macos.drag.row.as_ref().and_then(|d| d.target.as_ref()).is_some_and(|t| t.matches_folder(&a.id, &mb.id));
    let drop_target = s.inbox.drop_target_folder.as_ref() == Some(&mb.id) || g_drop;
    let pl = if node.indent >= 2 { 42.0 } else { 28.0 };

    let provider_label = format!("{} folder", s.provider_name(a));
    let breadcrumb = format!("{} / {provider_label}", a.email);
    let target_folder = Folder::Mailbox { account: a.id.clone(), mailbox: mb.id.clone(), name: mb.name.clone(), breadcrumb };

    let fill = if dragging {
        i.surface
    } else if active || drop_target {
        i.accent_soft
    } else if hovered {
        i.hover
    } else {
        Color::TRANSPARENT
    };

    let parent_id = a.id.clone();
    let mut r = row()
        .key(format!("tree-mb-{}", mb.id))
        .role("treeitem")
        .label(mb.name.clone())
        .focusable(true)
        .focus_selected(active)
        .level(if node.indent >= 2 { 3 } else { 2 })
        .h(28.0)
        .mx(8.0)
        .pl(pl)
        .pr(12.0)
        .gap(8.0)
        .center_y()
        .fill(fill)
        .hover_fill(if active || dragging { fill } else { i.hover })
        .on_key(move |s: &mut AppState, ev: &KeyEvent, tx: &mut Tx| {
            let plain = !ev.mods.cmd && !ev.mods.ctrl && !ev.mods.alt && !ev.mods.shift;
            if plain && ev.key == Key::Left {
                if s.inbox.expanded_accounts.contains(&parent_id) {
                    s.toggle_expand_account(parent_id.clone());
                }
                tx.focus(format!("f-acct-{parent_id}"), true);
                return true;
            }
            false
        })
        .on_press(move |s: &mut AppState| {
            if let Some(msg_id) = s.inbox.dragging_message.take() {
                s.inbox.drop_target_folder = None;
                if let Folder::Mailbox { mailbox, .. } = &target_folder {
                    s.move_message_to_folder(msg_id, mailbox.clone());
                }
                return;
            }
            s.set_folder(target_folder.clone());
        });

    if dragging {
        r = r.border(1.0, i.accent).shadow(10.0, 24.0, i.shadow);
    } else if drop_target {
        // `dropglow` (states-09): the folder under a dragged message pulses gently.
        r = motion::looped(r.border(1.0, i.accent), motion::DROP_GLOW);
    } else {
        r = r.border_sides([0.0, 0.0, 0.0, 2.0], if active { i.accent } else { Color::TRANSPARENT });
    }

    // Vertical tree hairline guide (`El::pin` is `(left, top, right, bottom)`).
    if !dragging && !(hovered && node.draggable) {
        let guide_x = if node.indent >= 2 { 26.0 } else { 14.0 };
        r = r.child(el().pin(Some(guide_x), Some(0.0), None, Some(0.0)).w(1.0).fill(i.border));
    }

    // 6-dot drag grip handle tucked in the left indent gutter so folder icons stay aligned.
    if dragging || (hovered && node.draggable) {
        r = r.child(
            el().pin(Some(6.0), Some(8.0), None, None).size(12.0, 12.0).child(icon(&icons::GRIP_VERTICAL, 12.0).color(if dragging {
                i.accent
            } else {
                i.icon
            })),
        );
    }

    if let Some(hue) = node.tag_hue {
        let tag_el = parts::tag(i, &mb.name, TagTone::Account(hue), true, false).shrink().min_w(0.0);
        r = r.child(row().grow(1.0).min_w(0.0).child(tag_el));
    } else {
        let ic = if mb.role == MailboxRole::Inbox {
            &icons::INBOX
        } else if node.indent >= 2 {
            &icons::TAG
        } else {
            &icons::FOLDER
        };
        let ic_sz = if node.indent >= 2 { 13.0 } else { 14.0 };
        r = r.child(row().size(14.0, 14.0).center().child(icon(ic, ic_sz).color(if active { i.accent } else { i.icon }))).child(
            text(mb.name.clone()).font(sans(size::SM, 400.0)).color(if active || dragging { i.ink } else { i.text }).grow(1.0).truncate(),
        );
    }

    if g_drop {
        // `states-09`: the folder under a dragged message shows where it will land.
        r = r.child(row().h(18.0).px(6.0).center().fill(i.accent).child(text("Move").font(mono(size::XS)).color(i.on_accent)));
    } else if mb.unread > 0 {
        r = r.child(text(mb.unread.to_string()).font(mono(size::XS)).color(if active { i.accent } else { i.muted }));
    }

    // G: right-click a folder for Open / Sync.
    let (ctx_acct, ctx_mb, ctx_name) = (a.id.clone(), mb.id.clone(), mb.name.clone());
    r = r.on_secondary_press(move |s: &mut AppState, p, _| {
        s.macos.context_menu =
            Some(crate::macos::menus::ContextMenu::open_sidebar_folder([p.x, p.y], ctx_acct.clone(), ctx_mb.clone(), ctx_name.clone()));
    });

    if node.draggable {
        let drag_acct = a.id.clone();
        let drag_mb = mb.id.clone();
        let hover_mb = mb.id.clone();
        r = r
            .on_hover_change(move |s: &mut AppState, inside, _| {
                if inside {
                    s.inbox.hover_tree_folder = Some(hover_mb.clone());
                } else if s.inbox.hover_tree_folder.as_ref() == Some(&hover_mb) {
                    s.inbox.hover_tree_folder = None;
                }
            })
            .on_drag(move |s: &mut AppState, drag, _| match drag.phase {
                rune::Phase::Down => {
                    s.inbox.dragging_folder = Some((drag_acct.clone(), drag_mb.clone()));
                }
                rune::Phase::Move => {
                    let dy = drag.y - drag.start_y;
                    let delta = (dy / 28.0).round() as isize;
                    let target = (idx as isize + delta).max(0) as usize;
                    s.inbox.drop_before_folder = Some((drag_acct.clone(), target));
                }
                rune::Phase::Up => {
                    if let Some((_, target)) = s.inbox.drop_before_folder.take()
                        && target != idx
                    {
                        s.reorder_folder(drag_acct.clone(), drag_mb.clone(), target);
                    }
                    s.inbox.dragging_folder = None;
                }
            });
    }
    r
}

fn user_identity(s: &AppState) -> (String, String) {
    match &s.me {
        Some(me) => {
            let n = me.user.name.clone().filter(|n| !n.is_empty()).unwrap_or_else(|| me.user.email.clone());
            let init = pm_core::Address::new(me.user.name.as_deref(), me.user.email.clone()).initials();
            (n, init)
        }
        None if s.sample => ("Alex Rivera".into(), "AR".into()),
        None => ("Pentelic account".into(), "P".into()),
    }
}

fn smart_view_count(s: &AppState, sv: SmartView) -> Option<u32> {
    if let Some(&n) = s.inbox.smart_counts.get(&sv) {
        return (n > 0).then_some(n);
    }
    if sv == SmartView::FollowUps {
        let n = s.inbox.active_follow_up_count();
        return (n > 0).then_some(n);
    }
    let own = s.own_emails();
    let src = if s.sample && !s.sample_items.is_empty() { &s.sample_items } else { &s.items };
    let n = src.iter().filter(|it| pm_store::matches_smart_view(sv, it, &own)).count() as u32;
    (n > 0).then_some(n)
}

fn smart_views_list(s: &AppState) -> Vec<SmartView> {
    let mut views = vec![SmartView::Customers, SmartView::Receipts, SmartView::DeploysAlerts];
    // Always show Follow-ups in live mode and whenever follow-ups exist or are selected.
    if !s.sample || !s.inbox.follow_ups.is_empty() || s.folder == Folder::SmartView(SmartView::FollowUps) {
        views.push(SmartView::FollowUps);
    }
    views
}

fn smart_view_icon(sv: SmartView) -> &'static rune::Icon {
    match sv {
        SmartView::Customers => &icons::USERS,
        SmartView::Receipts => &icons::RECEIPT,
        SmartView::DeploysAlerts => &icons::BELL,
        SmartView::FollowUps => &icons::REFRESH,
    }
}

/// The 56 pt collapsed icon rail (`inbox-08-collapsed-rail.html`).
fn collapsed_rail(s: &AppState, i: &Ink) -> El {
    let is = |f: &Folder| &s.folder == f;
    let rail_item = |key: String, h: f32, ic: El, active: bool, badge_dot: bool, hover_info: RailHover, folder: Folder| -> El {
        let h_info = hover_info.clone();
        let h_key = key.clone();
        let is_hovered = s.inbox.rail_hover.as_ref().is_some_and(|rh| rh.key == key);
        let fill = if active {
            i.accent_soft
        } else if is_hovered {
            i.hover
        } else {
            Color::TRANSPARENT
        };
        let mut r = row()
            .key(key)
            .role("treeitem")
            .label(hover_info.label.clone())
            .focusable(true)
            .focus_selected(active)
            .level(1)
            .size(36.0, h)
            .center()
            .fill(fill)
            .hover_fill(if active { i.accent_soft } else { i.hover })
            .border_sides([0.0, 0.0, 0.0, 2.0], if active { i.accent } else { Color::TRANSPARENT })
            .on_press(move |s: &mut AppState| {
                s.inbox.rail_hover = None;
                s.set_folder(folder.clone());
            })
            .on_hover_change(move |s: &mut AppState, inside, _| {
                if inside {
                    s.inbox.rail_hover = Some(h_info.clone());
                } else if s.inbox.rail_hover.as_ref().is_some_and(|rh| rh.key == h_key) {
                    s.inbox.rail_hover = None;
                }
            })
            .child(ic);
        if badge_dot {
            r = r.child(el().pin(None, Some(6.0), Some(6.0), None).size(5.0, 5.0).radius(2.5).fill(i.accent).border(1.0, i.bg));
        }
        r
    };

    let new_btn = tooltip::cmd(
        row()
            .key("new-message")
            .role("button")
            .label("New message")
            .focusable(true)
            .size(36.0, 34.0)
            .mb(10.0)
            .center()
            .fill(i.ink)
            .press_scale(0.96)
            .on_press_tx(AppState::open_new_message_tx)
            .child(icon(&icons::PLUS, 16.0).color(i.on_ink)),
        &s.keymap,
        Command::Compose,
    )
    .help_side(Side::Right);

    let ic_for = |glyph: &'static rune::Icon, active: bool| icon(glyph, 16.0).color(if active { i.accent } else { i.icon });

    let key_opt = |cmd: Command| {
        let sc = s.keymap.shortcut_string(cmd);
        (!sc.is_empty()).then_some(sc)
    };
    let primary = col()
        .w_full()
        .items_center()
        .child(rail_item(
            "f-all".into(),
            32.0,
            ic_for(&icons::INBOX, is(&Folder::AllInboxes)),
            is(&Folder::AllInboxes),
            false,
            RailHover {
                key: "f-all".into(),
                label: "All Inboxes".into(),
                provider: None,
                unread: (s.unread > 0).then_some(s.unread),
                dot_hue: None,
                shortcut: key_opt(Command::GoInbox),
                y_hint: 94,
            },
            Folder::AllInboxes,
        ))
        .child(rail_item(
            "f-needs-reply".into(),
            32.0,
            ic_for(&icons::REPLY, is(&Folder::NeedsReply)),
            is(&Folder::NeedsReply),
            s.inbox.needs_reply_count > 0,
            RailHover {
                key: "f-needs-reply".into(),
                label: "Needs reply".into(),
                provider: None,
                unread: (s.inbox.needs_reply_count > 0).then_some(s.inbox.needs_reply_count),
                dot_hue: None,
                shortcut: key_opt(Command::GoNeedsReply),
                y_hint: 126,
            },
            Folder::NeedsReply,
        ))
        .child(rail_item(
            "f-snoozed".into(),
            32.0,
            ic_for(&icons::CLOCK, is(&Folder::Snoozed)),
            is(&Folder::Snoozed),
            s.inbox.snoozed_count > 0,
            RailHover {
                key: "f-snoozed".into(),
                label: "Snoozed".into(),
                provider: None,
                unread: (s.inbox.snoozed_count > 0).then_some(s.inbox.snoozed_count),
                dot_hue: None,
                shortcut: key_opt(Command::GoSnoozed),
                y_hint: 158,
            },
            Folder::Snoozed,
        ))
        .child(rail_item(
            "f-starred".into(),
            32.0,
            ic_for(&icons::STAR, is(&Folder::Starred)),
            is(&Folder::Starred),
            false,
            RailHover {
                key: "f-starred".into(),
                label: "Starred".into(),
                provider: None,
                unread: (s.inbox.starred_count > 0).then_some(s.inbox.starred_count),
                dot_hue: None,
                shortcut: key_opt(Command::GoStarred),
                y_hint: 190,
            },
            Folder::Starred,
        ))
        .child(rail_item(
            "f-sent".into(),
            32.0,
            ic_for(&icons::SEND, is(&Folder::Role(MailboxRole::Sent))),
            is(&Folder::Role(MailboxRole::Sent)),
            false,
            RailHover {
                key: "f-sent".into(),
                label: "Sent".into(),
                provider: None,
                unread: None,
                dot_hue: None,
                shortcut: key_opt(Command::GoSent),
                y_hint: 222,
            },
            Folder::Role(MailboxRole::Sent),
        ))
        .child(rail_item(
            "f-drafts".into(),
            32.0,
            ic_for(&icons::FILE, is(&Folder::Role(MailboxRole::Drafts))),
            is(&Folder::Role(MailboxRole::Drafts)),
            s.inbox.drafts_count > 0,
            RailHover {
                key: "f-drafts".into(),
                label: "Drafts".into(),
                provider: None,
                unread: (s.inbox.drafts_count > 0).then_some(s.inbox.drafts_count),
                dot_hue: None,
                shortcut: key_opt(Command::GoDrafts),
                y_hint: 254,
            },
            Folder::Role(MailboxRole::Drafts),
        ));

    let mut accts = col().w_full().items_center();
    for (idx, a) in s.accounts.iter().enumerate() {
        let f = Folder::Account(a.id.clone());
        let unread = account_unread(s, a);
        let key = format!("f-acct-{}", a.id);
        let shortcut = (idx < 8).then(|| key_opt(Command::JumpAccount((idx + 1) as u8))).flatten();
        let unreachable = s.sys.unreachable_for(&a.id);
        let provider = if let Some(u) = unreachable {
            u.tooltip(s.now_secs())
        } else if let Some(via) = parent_short(a, &s.accounts) {
            format!("shared via {via}")
        } else {
            s.provider_name(a).to_owned()
        };
        let label = if a.is_shared() { shared_child_display(a) } else { a.label().to_owned() };
        let mut item = rail_item(
            key.clone(),
            28.0,
            account_dot(a.color, 8.0),
            s.folder == f,
            false,
            RailHover {
                key,
                label,
                provider: Some(provider),
                unread: (unread > 0).then_some(unread),
                dot_hue: Some(a.color),
                shortcut,
                y_hint: 300 + (idx as u32) * 28,
            },
            f,
        );
        if unreachable.is_some() {
            item = item.child(
                el().key(format!("acct-unreachable-dot-{}", a.id))
                    .pin(None, Some(5.0), Some(6.0), None)
                    .size(5.0, 5.0)
                    .radius(2.5)
                    .fill(i.warning)
                    .border(1.0, i.bg),
            );
        }
        accts = accts.child(item);
    }

    let mut smarts = col().w_full().items_center();
    for (idx, sv) in smart_views_list(s).into_iter().enumerate() {
        let f = Folder::SmartView(sv);
        let cnt = smart_view_count(s, sv);
        let key = format!("f-smart-{}", sv.slug());
        smarts = smarts.child(rail_item(
            key.clone(),
            30.0,
            ic_for(smart_view_icon(sv), s.folder == f),
            s.folder == f,
            cnt.is_some(),
            RailHover {
                key,
                label: sv.title().to_owned(),
                provider: None,
                unread: cnt,
                dot_hue: None,
                shortcut: None,
                y_hint: 540 + (idx as u32) * 30,
            },
            f,
        ));
    }

    let (_, initials) = user_identity(s);
    let footer = col()
        .w(36.0)
        .pt(10.0)
        .gap(8.0)
        .items_center()
        .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
        .child(avatar(i, &initials, 24.0))
        .child(
            tooltip::cmd(
                icon_button(i, "open-settings", "Settings", &icons::GEAR)
                    .on_press(|s: &mut AppState| s.open_settings(crate::settings::Section::Account)),
                &s.keymap,
                Command::OpenSettings,
            )
            .help_side(Side::Right),
        );

    col()
        .key("sidebar")
        .role("navigation")
        .label("Primary rail")
        .w(RAIL_W)
        .h_full()
        .min_h(0.0)
        .pt(12.0)
        .pb(8.0)
        .items_center()
        .fill(i.bg)
        .opacity(1.0)
        .frame_motion(motion::spring(motion::PAGE))
        .width_leads()
        .opacity_motion(motion::in_out(motion::PAGE))
        .child(new_btn)
        .child(
            col()
                .key("sidebar-tree")
                .role("tree")
                .label("Mailboxes")
                .focus_group()
                .w_full()
                .items_center()
                .child(primary)
                .child(el().w(24.0).h(1.0).my(6.0).fill(i.border))
                .child(accts)
                .child(el().w(24.0).h(1.0).my(8.0).fill(i.border))
                .child(smarts),
        )
        .child(el().grow(1.0))
        .child(footer)
}

/// Floating hover tooltip anchored to a rail item (`inbox-08-collapsed-rail.html`).
pub(super) fn rail_tooltip(s: &AppState, i: &Ink) -> Option<El> {
    if !s.inbox.sidebar_collapsed {
        return None;
    }
    let h = s.inbox.rail_hover.as_ref()?;
    let mut tip = row()
        .key(format!("rail-tip-{}", h.key))
        .role("tooltip")
        .h(30.0)
        .px(10.0)
        .gap(8.0)
        .center_y()
        .fill(i.surface)
        .border(1.0, i.border_strong)
        .shadow(16.0, 40.0, i.shadow)
        .anchored(&h.key, Side::Right, Align::Center, 10.0)
        .enter(Transition::offset(-4.0, 0.0).combined(Transition::opacity()), 0.14);
    if let Some(hue) = h.dot_hue {
        tip = tip.child(account_dot(hue, 6.0));
    }
    tip = tip.child(text(h.label.clone()).font(sans(size::XS, 500.0)).color(i.ink));
    if let Some(p) = &h.provider {
        tip = tip.child(text(format!("· {p}")).font(mono(size::XS)).color(i.muted));
    }
    if let Some(n) = h.unread {
        tip = tip.child(text(format!("· {n} unread")).font(mono(size::XS)).color(i.muted));
    }
    if let Some(sc) = &h.shortcut {
        tip = tip.child(kbd(i, sc));
    }
    Some(tip)
}

pub(super) fn sidebar(s: &AppState, i: &Ink, sb_w: f32) -> El {
    if s.inbox.sidebar_collapsed {
        return collapsed_rail(s, i);
    }
    let lead = |ic: &'static rune::Icon, active: bool| icon(ic, 16.0).color(if active { i.accent } else { i.icon });
    let is = |f: &Folder| &s.folder == f;
    let compose_cap = s.keymap.shortcut_string(Command::Compose);
    let new = tooltip::cmd(
        row()
            .key("new-message")
            .role("button")
            .label("New message")
            .focusable(true)
            .mx(8.0)
            .mb(12.0)
            .h(32.0)
            .px(10.0)
            .gap(8.0)
            .center_y()
            .fill(i.ink)
            .press_scale(0.98)
            .on_press_tx(AppState::open_new_message_tx)
            .child(icon(&icons::PLUS, 16.0).color(i.on_ink))
            .child(text("New message").font(sans(size::SM, 500.0)).color(i.on_ink).grow(1.0))
            .child(text(compose_cap).font(mono(size::XS)).color(i.on_ink.alpha(0.6))),
        &s.keymap,
        Command::Compose,
    )
    .help_side(Side::Right);

    let all_inboxes_count = (crate::onboarding::sync_panel_visible(s) && s.unread > 0).then_some(s.unread);
    let mut items = col()
        .key("sidebar-tree")
        .role("tree")
        .label("Mailboxes")
        .focus_group()
        .on_key(|s: &mut AppState, ev: &KeyEvent, tx: &mut Tx| {
            // Let single-letter app shortcuts (c, r, e, g, …) run before tree typeahead steals them.
            if matches!(ev.key, Key::Text(_)) && !ev.mods.cmd && !ev.mods.ctrl && !ev.mods.alt {
                return crate::keys::handle(s, ev, tx);
            }
            false
        })
        .w_full()
        .child(side_item(
            i,
            "f-all".into(),
            lead(&icons::INBOX, is(&Folder::AllInboxes)),
            "All Inboxes",
            all_inboxes_count,
            is(&Folder::AllInboxes),
            Folder::AllInboxes,
        ))
        .child(side_item(
            i,
            "f-needs-reply".into(),
            lead(&icons::REPLY, is(&Folder::NeedsReply)),
            "Needs reply",
            Some(s.inbox.needs_reply_count),
            is(&Folder::NeedsReply),
            Folder::NeedsReply,
        ))
        .child(side_item(
            i,
            "f-snoozed".into(),
            lead(&icons::CLOCK, is(&Folder::Snoozed)),
            "Snoozed",
            Some(s.inbox.snoozed_count),
            is(&Folder::Snoozed),
            Folder::Snoozed,
        ));
    if !s.sys.network_online || s.sys.outbox_count() > 0 || is(&Folder::Outbox) {
        let outbox_active = is(&Folder::Outbox);
        let outbox_count = s.sys.outbox_count() as u32;
        let outbox_row = row()
            .key("f-outbox")
            .role("treeitem")
            .label("Outbox")
            .focusable(true)
            .focus_selected(outbox_active)
            .level(1)
            .h(30.0)
            .mx(8.0)
            .px(12.0)
            .gap(10.0)
            .center_y()
            .fill(if outbox_active { i.accent_soft } else { rune::Color::TRANSPARENT })
            .hover_fill(if outbox_active { i.accent_soft } else { i.hover })
            .border_sides([0.0, 0.0, 0.0, 2.0], if outbox_active { i.accent } else { rune::Color::TRANSPARENT })
            .on_press(|s: &mut AppState| s.set_folder(Folder::Outbox))
            .child(row().w(16.0).center().child(icon(&icons::UPLOAD, 16.0).color(i.warning)))
            .child(text("Outbox").font(sans(size::SM, 400.0)).color(if outbox_active { i.ink } else { i.text }).grow(1.0).truncate())
            .children((outbox_count > 0).then(|| text(outbox_count.to_string()).font(mono(size::XS)).color(i.warning)));
        items = items.child(outbox_row);
    }
    items = items
        .child(side_item(
            i,
            "f-starred".into(),
            lead(&icons::STAR, is(&Folder::Starred)),
            "Starred",
            None,
            is(&Folder::Starred),
            Folder::Starred,
        ))
        .child(side_item(
            i,
            "f-sent".into(),
            lead(&icons::SEND, is(&Folder::Role(MailboxRole::Sent))),
            "Sent",
            None,
            is(&Folder::Role(MailboxRole::Sent)),
            Folder::Role(MailboxRole::Sent),
        ))
        .child(side_item(
            i,
            "f-drafts".into(),
            lead(&icons::FILE, is(&Folder::Role(MailboxRole::Drafts))),
            "Drafts",
            Some(s.inbox.drafts_count.max(s.docked_drafts.len() as u32)),
            is(&Folder::Role(MailboxRole::Drafts)),
            Folder::Role(MailboxRole::Drafts),
        ))
        .child(section_accounts(s, i));

    let tree_mode = !s.inbox.expanded_accounts.is_empty();

    let render_acct_and_tree = |items: El, a: &Account| -> El {
        let mut out = items;
        if let Some(warn) = account_warning_row(s, i, a) {
            return out.child(warn);
        }
        if let Some(sync_el) = account_sync_row(s, i, a) {
            return out.child(sync_el);
        }
        out = out.child(account_row(s, i, a, tree_mode));
        if s.inbox.expanded_accounts.contains(&a.id) {
            let ord = s.inbox.folder_orders.get(&a.id).map(Vec::as_slice).unwrap_or(&[]);
            let nodes = build_account_tree(a, &s.inbox.mailboxes, ord);
            let mut tree = col().key(format!("tree-{}", a.id)).w_full().enter(motion::rise(-3.0), motion::ROW);
            for (idx, node) in nodes.iter().enumerate() {
                if s.inbox.drop_before_folder.as_ref() == Some(&(a.id.clone(), idx)) {
                    tree = tree.child(drop_line(i));
                }
                tree = tree.child(tree_item(s, i, a, node, idx));
            }
            if s.inbox.drop_before_folder.as_ref() == Some(&(a.id.clone(), nodes.len())) {
                tree = tree.child(drop_line(i));
            }
            out = out.child(tree);
        }
        out
    };

    let mut rendered_children = std::collections::HashSet::new();
    for a in s.accounts.iter().filter(|a| !a.is_shared()) {
        items = render_acct_and_tree(items, a);
        let children = s.shared_children_of(&a.id);
        if children.is_empty() {
            continue;
        }
        for ch in &children {
            rendered_children.insert(ch.id.clone());
        }
        let collapsed = s.shared.is_group_collapsed(&a.id, children.len());
        if children.len() > 3 {
            let pid = a.id.clone();
            let summed_unread: u32 = children.iter().map(|ch| account_unread(s, ch)).sum();
            let group_label = format!("{} shared mailboxes", children.len());
            let mut group_row = row()
                .key(format!("shared-group-{}", a.id))
                .role("button")
                .label(group_label.clone())
                .focusable(true)
                .h(28.0)
                .mx(8.0)
                .pl(24.0)
                .pr(12.0)
                .gap(6.0)
                .center_y()
                .hover_fill(i.hover)
                .on_press(move |s: &mut AppState| s.toggle_shared_group(&pid))
                .child(icon(if collapsed { &icons::CHEVRON_RIGHT } else { &icons::CHEVRON_DOWN }, 12.0).color(i.muted))
                .child(text(group_label).font(mono(size::XS)).color(i.muted).grow(1.0).truncate());
            if summed_unread > 0 {
                group_row = group_row.child(text(summed_unread.to_string()).font(mono(size::XS)).color(i.muted));
            }
            items = items.child(group_row);
        }
        if !collapsed {
            for ch in children {
                items = render_acct_and_tree(items, ch);
            }
        }
    }
    for orphan in s.accounts.iter().filter(|a| a.is_shared() && !rendered_children.contains(&a.id)) {
        items = render_acct_and_tree(items, orphan);
    }

    let smarts = smart_views_list(s);
    items = items.child(section_smart(s, i, smarts.len()));
    if !s.inbox.smart_views_collapsed {
        for sv in smarts {
            let f = Folder::SmartView(sv);
            let active = s.folder == f;
            items = items.child(side_item(
                i,
                format!("f-smart-{}", sv.slug()),
                lead(smart_view_icon(sv), active),
                sv.title(),
                smart_view_count(s, sv),
                active,
                f,
            ));
        }
    }

    let (name, initials) = user_identity(s);
    let me_row = row()
        .key("me")
        .mx(8.0)
        .px(10.0)
        .py(8.0)
        .gap(8.0)
        .center_y()
        .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
        .child(avatar(i, &initials, 24.0))
        .child(text(name).font(sans(size::SM, 400.0)).color(i.emphasis).grow(1.0).truncate())
        .child(
            tooltip::cmd(
                row()
                    .key("open-settings")
                    .role("button")
                    .label("Settings")
                    .focusable(true)
                    .size(20.0, 20.0)
                    .shrink_by(0.0)
                    .center()
                    .hover_fill(i.hover)
                    .child(icon(&icons::GEAR, 14.0).color(i.icon))
                    .on_press(|s: &mut AppState| s.open_settings(crate::settings::Section::Account)),
                &s.keymap,
                Command::OpenSettings,
            )
            .help_side(Side::Right),
        )
        .child(
            row()
                .key("sign-out")
                .role("button")
                .label("Sign out")
                .help("Sign out")
                .help_side(Side::Right)
                .focusable(true)
                .size(18.0, 18.0)
                .shrink_by(0.0)
                .center()
                .hover_fill(i.hover)
                .child(icon(&icons::LOG_OUT, 13.0).color(i.icon))
                .on_press(|s: &mut AppState| s.confirm_sign_out = true),
        );

    col()
        .key("sidebar")
        .role("navigation")
        .label("Mailboxes")
        .w(sb_w)
        .h_full()
        .min_h(0.0)
        .pt(12.0)
        .pb(8.0)
        .fill(i.bg)
        .opacity(1.0)
        .frame_motion(motion::spring(motion::PAGE))
        .width_leads()
        .opacity_motion(motion::in_out(motion::PAGE))
        .child(new)
        .child(col().key("sidebar-scroll").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(items))
        .child(me_row)
}
