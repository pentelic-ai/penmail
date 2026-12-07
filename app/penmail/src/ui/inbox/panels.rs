//! Package A reader-pane panels:
//! - Multi-select bulk summary (`inbox-04`)
//! - Snooze schedule banner (`inbox-05`)
//! - Cross-account merged dual-mailbox route bar & timeline (`inbox-06`)
//! - Follow-up reminder reader & banner (Plus, lead decision 6)

use std::collections::BTreeMap;

use pm_store::{ListItem, MergedConversation};
use rune::{El, ScrollSpec, col, el, icon, row, text};

use crate::icons;
use crate::inbox_view::{RowTag, RowTagTone, follow_up_pill, snooze_banner_when};
use crate::state::AppState;
use crate::theme::{Ink, account_hue, mono, sans, size};
use crate::ui::parts::{self, ProviderBadgeSize, Size, TagTone, Tone, account_dot, avatar, button, kbd, label, provider_badge};

use super::row::{now, short_time};

/// Reader pane in Bulk Select mode (`inbox-04-bulk-select.html`).
pub(super) fn bulk_summary(s: &AppState, i: &Ink) -> El {
    let selected: Vec<&ListItem> = s.items.iter().filter(|it| s.inbox.is_checked(&it.meta.id)).collect();
    let n = selected.len();

    // Group selected items by account preserving account order.
    let mut by_acct: BTreeMap<usize, (&pm_core::Account, Vec<String>)> = BTreeMap::new();
    for it in &selected {
        if let Some((pos, acct)) = s.accounts.iter().enumerate().find(|(_, a)| a.id == it.meta.account) {
            let sender = it
                .meta
                .from
                .as_ref()
                .map(|f| f.display().split(" · ").next().unwrap_or(f.display()).to_owned())
                .unwrap_or_else(|| "(sender)".into());
            by_acct.entry(pos).or_insert_with(|| (acct, Vec::new())).1.push(sender);
        }
    }
    let n_accts = by_acct.len();
    let total_accts = s.accounts.len();

    let mut subtitle = "Batch actions sync natively to each provider.".to_owned();
    if let Some(note) = &s.inbox.bulk_range_note {
        subtitle.push(' ');
        subtitle.push_str(note);
    }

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
    let mut acct_rows: Vec<(usize, &pm_core::Account, Vec<String>)> =
        by_acct.into_iter().map(|(pos, (acct, senders))| (pos, acct, senders)).collect();
    acct_rows.sort_by(|a, b| b.2.len().cmp(&a.2.len()).then(a.0.cmp(&b.0)));
    let rows_len = acct_rows.len();
    for (idx, (_, acct, senders)) in acct_rows.into_iter().enumerate() {
        let count = senders.len();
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
            .child(
                text(senders.join(", "))
                    .font(sans(size::XS, 400.0))
                    .color(i.muted)
                    .grow(1.0)
                    .min_w(48.0)
                    .truncate()
                    .align(rune::Align::End),
            )
            .child(text(count.to_string()).font(mono(size::XS)).color(i.emphasis).w(20.0).shrink_by(0.0).align(rune::Align::End));
        if idx + 1 < rows_len {
            r = r.border_sides([0.0, 0.0, 1.0, 0.0], i.border);
        }
        acct_card = acct_card.child(r);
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

    let archive_lbl = format!("Archive {n} thread{}", if n == 1 { "" } else { "s" });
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
        .child(act_row("bulk-act-archive", &icons::ARCHIVE, archive_lbl.clone(), "E", false).on_press(AppState::archive))
        .child(act_row("bulk-act-snooze", &icons::CLOCK, "Snooze until later".into(), "H", false).on_press(AppState::open_snooze))
        .child(act_row("bulk-act-move", &icons::FOLDER, "Move to folder".into(), "V", false).on_press(AppState::open_move))
        .child(act_row("bulk-act-label", &icons::TAG, "Apply label across providers".into(), "L", false).on_press(AppState::open_move))
        .child(act_row("bulk-act-read", &icons::MAIL_CHECK, "Mark all as read".into(), "U", true).on_press(AppState::toggle_read));

    let ctas = row()
        .w_full()
        .mt(20.0)
        .gaps(8.0, 10.0)
        .center_y()
        .flex_wrap()
        .child(button(i, "bulk-cta-archive", &archive_lbl, Some("E"), Tone::Ink, Size::Md).on_press(AppState::archive))
        .child(button(i, "bulk-cta-snooze", "Snooze", Some("H"), Tone::Ghost, Size::Md).on_press(AppState::open_snooze))
        .child(el().grow(1.0).min_w(0.0))
        .child(
            row()
                .key("bulk-cta-clear")
                .role("button")
                .label("Clear selection")
                .gap(6.0)
                .shrink_by(0.0)
                .center_y()
                .on_press(|s: &mut AppState| s.inbox.clear_bulk())
                .child(text("Clear selection").font(mono(size::XS)).color(i.muted))
                .child(kbd(i, "Esc")),
        );

    let panel = col()
        .w_full()
        .max_w(500.0)
        .child(label("Bulk selection", i.accent).mb(8.0))
        .child(text(format!("{n} thread{} selected", if n == 1 { "" } else { "s" })).font(mono(size::XXL).tracking(-0.48)).color(i.ink))
        .child(text(subtitle).font(sans(size::SM, 400.0)).color(i.muted).mt(6.0).wrap())
        .child(acct_card)
        .child(actions_card)
        .child(ctas);

    col().key("reader").grow(1.0).min_w(0.0).h_full().center().px(40.0).pb(40.0).fill(i.surface).child(panel)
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
