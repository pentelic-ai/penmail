//! Package A reader-pane panels:
//! - Multi-select bulk summary (`inbox-04`)
//! - Snooze schedule banner (`inbox-05`)
//! - Cross-account merged dual-mailbox route bar & timeline (`inbox-06`)
//! - Follow-up reminder reader & banner (Plus, lead decision 6)

use pm_store::{ListItem, MergedConversation};
use rune::{El, ScrollSpec, col, el, icon, row, text};

use crate::icons;
use crate::inbox_view::{RowTag, RowTagTone, follow_up_pill, format_thousands, snooze_banner_when};
use crate::keys::Command;
use crate::motion::{self, Enter};
use crate::state::AppState;
use crate::theme::{Ink, account_hue, mono, sans, size};
use crate::ui::parts::{self, ProviderBadgeSize, Size, TagTone, Tone, account_dot, avatar, button, kbd, label, provider_badge};
use crate::ui::tooltip;

use super::row::{now, short_time};

/// Reader pane in Bulk Select mode (`inbox-04-bulk-select.html`).
pub(crate) fn bulk_summary(s: &AppState, i: &Ink) -> El {
    let stats = s.bulk_summary_stats();
    let n = stats.total;
    let n_accts = stats.accounts.len();
    let total_accts = s.accounts.len();
    let vis_len = s.inbox.bulk_query.as_ref().map(|q| q.visible_count).unwrap_or_else(|| s.items.len());
    let can_expand_folder = s.can_select_all_in_folder(vis_len);
    let folder_total = s.effective_folder_total(vis_len);

    let subtitle = if s.inbox.entire_folder_selected() {
        format!(
            "All {} threads in {} selected. Batch actions run in background chunks and sync natively to each provider.",
            format_thousands(n),
            s.folder_title()
        )
    } else if let Some(note) = &s.inbox.bulk_range_note {
        format!("Batch actions sync natively to each provider. {note}")
    } else if s.inbox.bulk_query.is_some() {
        format!(
            "All {} visible threads in {} selected. Batch actions sync natively to each provider.",
            format_thousands(n),
            s.folder_title()
        )
    } else {
        "Batch actions sync natively to each provider.".to_owned()
    };

    let mut acct_card = col().w_full().mt(24.0).fill(i.bg).border(1.0, i.border).child(
        row()
            .w_full()
            .py(8.0)
            .px(14.0)
            .center_y()
            .justify_between()
            .fill(i.subtle)
            .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
            .child(label("Mailboxes affected", i.muted))
            .child(text(format!("{n_accts} of {total_accts} accounts")).font(mono(size::XS)).color(i.muted)),
    );
    let total_rows = stats.accounts.len();
    let max_shown = if total_rows > 4 { 4 } else { total_rows };
    let hidden_accts = total_rows.saturating_sub(max_shown);
    let visible_acct_rows = max_shown + usize::from(hidden_accts > 0);
    for (idx, stat) in stats.accounts.iter().take(max_shown).enumerate() {
        let Some(acct) = s.account(&stat.account) else { continue };
        let senders_text = if stat.extra_senders > 0 {
            format!("{} +{}", stat.senders.join(", "), format_thousands(stat.extra_senders))
        } else {
            stat.senders.join(", ")
        };
        let mut r = row()
            .w_full()
            .py(10.0)
            .px(14.0)
            .gap(10.0)
            .center_y()
            .child(provider_badge(i, s.provider_choice(acct), ProviderBadgeSize::Sm))
            .child(
                row()
                    .shrink()
                    .min_w(0.0)
                    .gap(6.0)
                    .center_y()
                    .child(account_dot(acct.color, 6.0))
                    .child(text(acct.email.clone()).font(mono(size::XS)).color(i.ink).truncate()),
            )
            .child(text(senders_text).font(sans(size::XS, 400.0)).color(i.muted).grow(1.0).min_w(48.0).truncate().align(rune::Align::End))
            .child(
                text(format_thousands(stat.count))
                    .font(mono(size::XS))
                    .color(i.emphasis)
                    .min_w(20.0)
                    .shrink_by(0.0)
                    .align(rune::Align::End),
            );
        if idx + 1 < visible_acct_rows {
            r = r.border_sides([0.0, 0.0, 1.0, 0.0], i.border);
        }
        acct_card = acct_card.child(r);
    }
    if hidden_accts > 0 {
        let rest_count: usize = stats.accounts.iter().skip(max_shown).map(|a| a.count).sum();
        let mut dots = row().gap(4.0).center_y();
        for stat in stats.accounts.iter().skip(max_shown).take(4) {
            dots = dots.child(account_dot(stat.color, 6.0));
        }
        acct_card = acct_card.child(
            row()
                .w_full()
                .py(9.0)
                .px(14.0)
                .gap(10.0)
                .center_y()
                .child(dots)
                .child(
                    text(format!("+{hidden_accts} more account{}", if hidden_accts == 1 { "" } else { "s" }))
                        .font(mono(size::XS))
                        .color(i.muted)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                )
                .child(
                    text(format_thousands(rest_count))
                        .font(mono(size::XS))
                        .color(i.emphasis)
                        .min_w(20.0)
                        .shrink_by(0.0)
                        .align(rune::Align::End),
                ),
        );
    }

    let act_row = |key: &str, ic: &'static rune::Icon, title: String, shortcut: &str, last: bool| {
        let mut r = row()
            .key(key)
            .role("button")
            .label(title.clone())
            .focusable(true)
            .w_full()
            .h(38.0)
            .px(14.0)
            .gap(12.0)
            .center_y()
            .hover_fill(i.hover)
            .child(icon(ic, 16.0).color(i.icon))
            .child(text(title).font(sans(size::SM, 400.0)).color(i.emphasis).grow(1.0).min_w(0.0).truncate())
            .child(kbd(i, shortcut));
        if !last {
            r = r.border_sides([0.0, 0.0, 1.0, 0.0], i.border);
        }
        r
    };

    let n_str = format_thousands(n);
    let archive_lbl = format!("Archive {n_str} thread{}", if n == 1 { "" } else { "s" });
    let read_lbl = if stats.any_unread { "Mark all as read" } else { "Mark all as unread" };
    let arch_k = s.keymap.shortcut_string(Command::Archive);
    let snz_k = s.keymap.shortcut_string(Command::Snooze);
    let move_k = s.keymap.shortcut_string(Command::Move);
    let read_k = s.keymap.shortcut_string(Command::ToggleRead);
    let actions_card = col()
        .w_full()
        .mt(20.0)
        .fill(i.bg)
        .border(1.0, i.border)
        .child(
            row()
                .w_full()
                .py(8.0)
                .px(14.0)
                .center_y()
                .justify_between()
                .fill(i.subtle)
                .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                .child(label("Batch actions", i.muted))
                .child(text("Keyboard").font(mono(size::XS)).color(i.muted)),
        )
        .child(act_row("bulk-act-archive", &icons::ARCHIVE, archive_lbl.clone(), &arch_k, false).on_press(AppState::archive))
        .child(act_row("bulk-act-snooze", &icons::CLOCK, "Snooze until later".into(), &snz_k, false).on_press(AppState::open_snooze))
        .child(act_row("bulk-act-move", &icons::FOLDER, "Move to folder".into(), &move_k, false).on_press(AppState::open_move))
        .child(act_row("bulk-act-label", &icons::TAG, "Apply label across providers".into(), "L", false).on_press(AppState::open_move))
        .child(act_row("bulk-act-read", &icons::MAIL_CHECK, read_lbl.into(), &read_k, true).on_press(AppState::toggle_read));

    let ctas = row()
        .w_full()
        .mt(20.0)
        .gaps(8.0, 10.0)
        .center_y()
        .flex_wrap()
        .child(button(i, "bulk-cta-archive", &archive_lbl, Some(&arch_k), Tone::Ink, Size::Md).on_press(AppState::archive))
        .child(button(i, "bulk-cta-snooze", "Snooze", Some(&snz_k), Tone::Ghost, Size::Md).on_press(AppState::open_snooze))
        .child(el().grow(1.0).min_w(0.0))
        .child(tooltip::keys(
            row()
                .key("bulk-cta-clear")
                .role("button")
                .label("Clear selection")
                .gap(6.0)
                .shrink_by(0.0)
                .center_y()
                .on_press(AppState::deselect_all)
                .child(text("Clear selection").font(mono(size::XS)).color(i.muted))
                .child(kbd(i, "Esc")),
            "Clear selection",
            ["Esc"],
        ));

    let mut panel = col()
        .w_full()
        .max_w(500.0)
        .child(label("Bulk selection", i.accent).mb(8.0))
        .child(text(format!("{n_str} thread{} selected", if n == 1 { "" } else { "s" })).font(mono(size::XXL).tracking(-0.48)).color(i.ink))
        .child(text(subtitle).font(sans(size::SM, 400.0)).color(i.muted).mt(6.0).wrap());
    if can_expand_folder {
        let expand_lbl = format!("Select all {} in this folder", format_thousands(folder_total));
        panel = panel.child(
            row()
                .key("bulk-summary-folder-banner")
                .w_full()
                .mt(14.0)
                .py(8.0)
                .px(12.0)
                .gap(10.0)
                .center_y()
                .justify_between()
                .fill(i.accent_soft)
                .border(1.0, i.border)
                .child(
                    text(format!("All {} loaded threads are selected.", format_thousands(vis_len)))
                        .font(sans(size::XS, 400.0))
                        .color(i.emphasis)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                )
                .child(
                    row()
                        .key("bulk-summary-select-all-folder")
                        .role("button")
                        .label(expand_lbl.clone())
                        .focusable(true)
                        .px(6.0)
                        .py(3.0)
                        .shrink_by(0.0)
                        .hover_fill(i.hover)
                        .on_press(AppState::select_all_in_folder)
                        .child(text(expand_lbl).font(mono(size::XS)).color(i.accent)),
                ),
        );
    }
    panel = panel.child(acct_card).child(actions_card).child(ctas);

    if visible_acct_rows > 3 || can_expand_folder {
        col()
            .key("reader")
            .grow(1.0)
            .min_w(0.0)
            .h_full()
            .min_h(0.0)
            .fill(i.surface)
            .scroll(ScrollSpec { stick_bottom: false })
            .items_center()
            .px(40.0)
            .py(28.0)
            .child(panel)
    } else {
        col().key("reader").grow(1.0).min_w(0.0).h_full().min_h(0.0).center().px(40.0).pb(40.0).fill(i.surface).child(panel)
    }
}

/// Floating bottom-centre progress pill for large batched bulk actions (10k+ selections).
pub fn bulk_progress_pill(s: &AppState, i: &Ink) -> Option<El> {
    let p = s.inbox.bulk_progress.as_ref()?;
    let total = p.total.max(1);
    let frac = (p.done as f32 / total as f32).clamp(0.02, 1.0);
    let label_text = format!("{} {} of {} threads", p.verb, format_thousands(p.done), format_thousands(p.total));
    let bar = parts::progress(i, "bulk-progress-bar", &label_text, frac, i.accent, parts::ProgressSize::Xs);
    let body = col()
        .key("bulk-progress")
        .role("status")
        .label(label_text)
        .w(400.0)
        .fill(i.surface)
        .border(1.0, i.border)
        .shadow(12.0, 32.0, i.shadow)
        .child(
            row()
                .h(40.0)
                .pl(14.0)
                .pr(14.0)
                .gap(10.0)
                .center_y()
                .child(parts::spinner("bulk-progress-spin", parts::Spin::Sm, i.accent))
                .child(text(format!("{} threads…", p.verb)).font(sans(size::SM, 400.0)).color(i.emphasis).grow(1.0).truncate())
                .child(
                    text(format!("{} / {}", format_thousands(p.done), format_thousands(p.total)))
                        .font(mono(size::XS))
                        .color(i.muted)
                        .shrink_by(0.0),
                ),
        )
        .child(bar)
        .enter(motion::rise(8.0), motion::PANE);
    Some(el().key("bulk-progress-layer").pin(Some(0.0), None, Some(0.0), Some(40.0)).child(row().w_full().justify_center().child(body)))
}

/// Snooze schedule banner inside the reader pane (`inbox-05-snoozed-scheduled.html`).
pub(super) fn snooze_banner(s: &AppState, i: &Ink, item: &ListItem, until: i64) -> El {
    let when = snooze_banner_when(until, s.snooze_offset());
    let first = item
        .meta
        .from
        .as_ref()
        .map(|f| f.display().split_whitespace().next().unwrap_or("they").to_owned())
        .unwrap_or_else(|| "they".into());
    let quiet_btn = |key: &str, lbl: &str, k: &str| {
        row()
            .key(key)
            .role("button")
            .label(lbl)
            .focusable(true)
            .h(26.0)
            .px(8.0)
            .gap(6.0)
            .shrink_by(0.0)
            .center_y()
            .border(1.0, i.border)
            .hover_fill(i.hover)
            .child(text(lbl).font(sans(size::XS, 400.0)).color(i.emphasis))
            .child(kbd(i, k))
    };
    row()
        .key("reader-snooze-banner")
        .w_full()
        .mt(8.0)
        .py(10.0)
        .px(12.0)
        .gaps(8.0, 10.0)
        .center_y()
        .flex_wrap()
        .fill(i.bg)
        .border(1.0, i.border_strong)
        .child(
            row().grow(1.0).min_w(200.0).gap(10.0).center_y().child(icon(&icons::CLOCK, 16.0).color(i.warning)).child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(2.0)
                    .child(
                        row()
                            .w_full()
                            .min_w(0.0)
                            .gaps(2.0, 4.0)
                            .center_y()
                            .flex_wrap()
                            .child(text("Returns").font(sans(size::SM, 400.0)).color(i.ink))
                            .child(text(when).font(mono(size::XS)).color(i.warning))
                            .child(text("to All Inboxes").font(sans(size::SM, 400.0)).color(i.ink)),
                    )
                    .child(
                        text(format!("Cancels automatically if {first} replies before then"))
                            .font(sans(size::XS, 400.0))
                            .color(i.muted)
                            .wrap(),
                    ),
            ),
        )
        .child(
            row()
                .gap(8.0)
                .shrink_by(0.0)
                .center_y()
                .child(quiet_btn("snooze-reschedule", "Reschedule", "H").on_press(AppState::open_snooze))
                .child(quiet_btn("snooze-unsnooze", "Unsnooze", "U").on_press(AppState::unsnooze_selected)),
        )
}

/// Dual-mailbox route bar for cross-account merged conversations (`inbox-06`).
pub(super) fn merged_route_bar(s: &AppState, i: &Ink, conv: &MergedConversation) -> El {
    let mut r = row().key("merged-route-bar").w_full().mt(14.0).py(9.0).px(12.0).gap(10.0).center_y().fill(i.subtle).border(1.0, i.border);
    for (idx, ma) in conv.accounts.iter().take(2).enumerate() {
        if idx > 0 {
            r = r.child(el().w(1.0).h(14.0).mx(4.0).fill(i.border_strong));
        }
        let choice = s.account(&ma.account).map(|a| s.provider_choice(a)).unwrap_or(crate::state::ProviderChoice::OtherImap);
        r = r.child(
            row()
                .shrink()
                .min_w(0.0)
                .gap(6.0)
                .center_y()
                .child(provider_badge(i, choice, ProviderBadgeSize::Sm))
                .child(account_dot(ma.color, 6.0))
                .child(text(ma.email.clone()).font(mono(size::XS)).color(i.emphasis).truncate())
                .child(text(format!("({})", ma.count)).font(mono(size::XS)).color(i.muted).shrink_by(0.0)),
        );
    }
    r.child(el().grow(1.0).min_w(0.0)).child(crate::ui::tooltip::auth_pass(
        row()
            .gap(5.0)
            .shrink_by(0.0)
            .center_y()
            .child(icon(&icons::CHECK, 13.0).color(i.success))
            .child(text("SPF · DKIM").font(mono(size::XS)).color(i.success)),
    ))
}

/// Cross-account merged conversation timeline + mailbox-switch bar (`inbox-06`).
pub(super) fn merged_timeline(s: &AppState, i: &Ink, _conv: &MergedConversation) -> El {
    let now_ts = now(s);
    let msgs = &s.inbox.merged_timeline;
    let split = msgs.len().saturating_sub(2);
    let (earlier, open) = msgs.split_at(split);

    let mut stack = col().w_full().mt(16.0);
    if !earlier.is_empty() {
        let mut col_el = col().w_full().border_sides([1.0, 0.0, 0.0, 0.0], i.border);
        for tm in earlier {
            let from = tm.meta.from.as_ref().map(|f| f.display().to_owned()).unwrap_or_default();
            let initials = tm.meta.from.as_ref().map(|f| f.initials()).unwrap_or_default();
            let local = tm.account_email.split_once('@').map(|(l, _)| format!("{l}@")).unwrap_or_else(|| tm.account_email.clone());
            col_el = col_el.child(
                row()
                    .w_full()
                    .py(10.0)
                    .pl(14.0)
                    .pr(8.0)
                    .gap(10.0)
                    .center_y()
                    .border_sides([0.0, 0.0, 1.0, 2.0], i.border)
                    .child(el().pin(Some(0.0), Some(0.0), None, Some(0.0)).w(2.0).fill(account_hue(tm.account_color)))
                    .child(avatar(i, &initials, 24.0))
                    .child(text(from).font(sans(size::SM, 400.0)).color(i.emphasis).w(78.0).truncate())
                    .child(text(tm.meta.snippet.clone()).font(sans(size::SM, 400.0)).color(i.muted).grow(1.0).truncate())
                    .child(parts::tag(i, &local, TagTone::Account(tm.account_color), true, false).shrink().min_w(0.0))
                    .child(text(short_time(tm.meta.date, now_ts)).font(mono(size::XS)).color(i.muted).shrink_by(0.0)),
            );
        }
        stack = stack.child(col_el);
    }

    for (idx, tm) in open.iter().enumerate() {
        let from = tm.meta.from.as_ref().map(|f| f.display().to_owned()).unwrap_or_default();
        let initials = tm.meta.from.as_ref().map(|f| f.initials()).unwrap_or_default();
        let mut sender_row = row()
            .grow(1.0)
            .min_w(0.0)
            .gap(8.0)
            .center_y()
            .child(text(from).font(sans(size::MD, 600.0)).color(i.ink).truncate())
            .child(parts::tag(i, &tm.account_email, TagTone::Account(tm.account_color), true, false).shrink().min_w(0.0));
        if tm.merged_by_ref {
            sender_row = sender_row.child(
                row()
                    .shrink()
                    .min_w(0.0)
                    .gap(5.0)
                    .center_y()
                    .child(icon(&icons::GIT_MERGE, 12.0).color(i.accent))
                    .child(text("merged via Message-ID").font(mono(size::XS)).color(i.muted).truncate()),
            );
        }
        let mut art =
            col()
                .w_full()
                .py(16.0)
                .pl(14.0)
                .gap(10.0)
                .child(el().pin(Some(0.0), Some(0.0), None, Some(0.0)).w(2.0).fill(account_hue(tm.account_color)))
                .child(
                    row().w_full().gap(10.0).center_y().child(avatar(i, &initials, 32.0)).child(sender_row).child(
                        text(format!("Today {}", short_time(tm.meta.date, now_ts))).font(mono(size::XS)).color(i.muted).shrink_by(0.0),
                    ),
                )
                .child(text(tm.meta.snippet.clone()).font(sans(size::BASE, 400.0).lh(24.0)).color(i.emphasis).wrap());
        if idx + 1 < open.len() {
            art = art.border_sides([0.0, 0.0, 1.0, 0.0], i.border);
        }
        stack = stack.child(art);
    }
    stack
}

/// Docked reply identity switch bar at the bottom of a cross-account merged conversation (`inbox-06`).
pub(super) fn merged_reply_bar(s: &AppState, i: &Ink, conv: &MergedConversation) -> Option<El> {
    if conv.accounts.len() < 2 {
        return None;
    }
    let active_acct = s.inbox.merged_reply_account.as_ref().unwrap_or(&conv.accounts[0].account);
    let primary = conv.accounts.iter().find(|a| &a.account == active_acct).unwrap_or(&conv.accounts[0]);
    let other = conv.accounts.iter().find(|a| a.account != primary.account).unwrap_or(&conv.accounts[1]);
    let other_id = other.account.clone();
    let card = col()
        .key("merged-reply-bar")
        .w_full()
        .max_w(680.0)
        .fill(i.bg)
        .border(1.0, i.accent)
        .child(
            row()
                .w_full()
                .py(8.0)
                .px(12.0)
                .gap(8.0)
                .center_y()
                .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                .child(label("From", i.muted).shrink_by(0.0))
                .child(
                    row()
                        .h(24.0)
                        .px(8.0)
                        .gap(6.0)
                        .shrink()
                        .min_w(0.0)
                        .center_y()
                        .fill(i.surface)
                        .border(1.0, i.border_strong)
                        .child(account_dot(primary.color, 6.0))
                        .child(text(primary.email.clone()).font(mono(size::XS)).color(i.ink).truncate()),
                )
                .child(
                    row()
                        .key("merged-switch-from")
                        .role("button")
                        .label(format!("Switch to {}", other.email))
                        .focusable(true)
                        .h(24.0)
                        .px(8.0)
                        .gap(6.0)
                        .shrink()
                        .min_w(0.0)
                        .center_y()
                        .border(1.0, i.border)
                        .hover_fill(i.hover)
                        .on_press(move |s: &mut AppState| s.inbox.merged_reply_account = Some(other_id.clone()))
                        .child(account_dot(other.color, 6.0))
                        .child(text(format!("switch to {}", other.email)).font(mono(size::XS)).color(i.muted).truncate()),
                ),
        )
        .child(
            row()
                .w_full()
                .py(8.0)
                .px(12.0)
                .gap(10.0)
                .center_y()
                .child(
                    text(format!("Replying across {} merged mailboxes", conv.accounts.len()))
                        .font(sans(size::SM, 400.0))
                        .color(i.muted)
                        .grow(1.0)
                        .truncate(),
                )
                .child(text("closes both threads").font(mono(size::XS)).color(i.muted))
                .child(
                    button(i, "merged-reply-btn", "Reply", Some("R"), Tone::Ink, Size::Sm)
                        .on_press(|s: &mut AppState| s.open_answer(pm_core::DraftKind::Reply)),
                ),
        );
    Some(row().w_full().px(40.0).pb(20.0).child(card))
}

/// Reader pane for the Follow-ups smart view (Plus, lead decision 6).
pub(super) fn follow_up_reader(s: &AppState, i: &Ink) -> El {
    let selected = s
        .inbox
        .selected_follow_up
        .as_deref()
        .and_then(|id| s.inbox.follow_ups.iter().find(|f| f.id == id))
        .or_else(|| s.inbox.follow_ups.first());
    let Some(f) = selected else {
        return col()
            .key("reader")
            .grow(1.0)
            .min_w(0.0)
            .h_full()
            .center()
            .fill(i.surface)
            .child(icon(&icons::BELL, 28.0).color(i.border_strong))
            .child(text("No follow-up selected").font(mono(size::SM)).color(i.muted).mt(12.0));
    };

    let now_ts = now(s);
    let due = f.triggered || f.remind_at <= now_ts;
    let pill = follow_up_pill(f, now_ts, s.snooze_offset());
    let when = snooze_banner_when(f.remind_at, s.snooze_offset());
    let acct = s.account(&f.account);
    let acct_email = acct.map(|a| a.email.clone()).unwrap_or_default();
    let acct_color = acct.map(|a| a.color).unwrap_or(0);
    let id_dismiss = f.id.clone();
    let id_resched = f.id.clone();

    let banner = row()
        .key("followup-banner")
        .w_full()
        .mt(14.0)
        .py(10.0)
        .px(12.0)
        .gap(10.0)
        .center_y()
        .fill(i.bg)
        .border(1.0, if due { i.accent } else { i.border_strong })
        .child(icon(&icons::BELL, 16.0).color(if due { i.accent } else { i.warning }))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text(if due {
                        format!("No reply from {}: resurfaced as unread", f.recipient)
                    } else {
                        format!("Reminds {when} if {} hasn't replied", f.recipient)
                    })
                    .font(sans(size::SM, 500.0))
                    .color(i.ink),
                )
                .child(text("Automatically cancels as soon as a reply lands in this thread.").font(sans(size::XS, 400.0)).color(i.muted)),
        )
        .child(
            button(i, "followup-snooze", "+2 days", None, Tone::Ghost, Size::Sm)
                .on_press(move |s: &mut AppState| s.reschedule_follow_up(&id_resched, 2)),
        )
        .child(
            button(i, "followup-clear", "Clear", None, Tone::Ghost, Size::Sm)
                .on_press(move |s: &mut AppState| s.dismiss_follow_up(&id_dismiss)),
        );

    let article = col()
        .w_full()
        .max_w(680.0)
        .child(
            row()
                .gap(8.0)
                .mb(12.0)
                .child(parts::tag(i, &pill, if due { TagTone::Accent } else { TagTone::Warning }, true, false))
                .child(parts::tag(i, "Follow-up", TagTone::Account(acct_color), true, false)),
        )
        .child(text(f.subject.clone()).font(mono(size::XXL).tracking(-0.48).lh(31.0)).color(i.ink).wrap())
        .child(
            row()
                .w_full()
                .mt(14.0)
                .py(10.0)
                .px(12.0)
                .gap(10.0)
                .center_y()
                .fill(i.subtle)
                .border(1.0, i.border)
                .child(account_dot(acct_color, 8.0))
                .child(text("Sent from").font(sans(size::SM, 400.0)).color(i.text))
                .child(text(acct_email).font(mono(size::SM)).color(i.emphasis))
                .child(el().grow(1.0))
                .child(text(format!("to {}", f.recipient)).font(mono(size::XS)).color(i.muted).truncate()),
        )
        .child(banner)
        .child(
            col()
                .w_full()
                .mt(20.0)
                .pt(16.0)
                .gap(12.0)
                .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
                .child(label("Your sent message", i.muted))
                .child(text(f.snippet.clone()).font(sans(size::BASE, 400.0).lh(26.0)).color(i.emphasis).wrap()),
        );

    col().key("reader").grow(1.0).min_w(0.0).h_full().min_h(0.0).fill(i.surface).child(
        col()
            .key("reader-scroll")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .pt(28.0)
            .px(40.0)
            .pb(24.0)
            .scroll(ScrollSpec { stick_bottom: false })
            .child(article),
    )
}

/// Helper to render reader header tags (e.g. Needs reply, Merged across 2 mailboxes, row labels).
pub(super) fn header_tags(s: &AppState, i: &Ink, item: &ListItem, merged: Option<&MergedConversation>) -> Option<El> {
    let mut r = row().gap(8.0).mb(12.0).center_y();
    let mut any = false;
    if let Some(conv) = merged {
        r = r.child(parts::tag(i, &format!("Merged across {} mailboxes", conv.accounts.len()), TagTone::Accent, true, false));
        any = true;
    }
    if s.folder == crate::state::Folder::NeedsReply {
        r = r.child(parts::chip(i, "Needs reply", None, true, false));
        any = true;
    }
    if s.folder == crate::state::Folder::Snoozed
        && let Some(&until) = s.inbox.snoozed_until.get(&item.meta.id)
    {
        let pill = crate::inbox_view::snooze_return_pill(until, now(s), s.snooze_offset());
        r = r.child(parts::tag(i, &pill, TagTone::Warning, true, false));
        any = true;
    }
    if let Some(tags) = s.inbox.row_tags.get(&item.meta.id) {
        for RowTag { label, tone, dot } in tags {
            let t = match tone {
                RowTagTone::Default => TagTone::Default,
                RowTagTone::Accent => TagTone::Accent,
                RowTagTone::Warning => TagTone::Warning,
                RowTagTone::Success => TagTone::Success,
                RowTagTone::Account(h) => TagTone::Account(*h),
            };
            r = r.child(parts::tag(i, label, t, *dot, false));
            any = true;
        }
    }
    any.then_some(r)
}
