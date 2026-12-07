//! The 24 pt inbox status bar and the 2 pt backfill coverage bar under the list header.

use rune::{El, el, row, text};

use crate::motion;
use crate::state::AppState;
use crate::theme::{Ink, mono, size};
use crate::ui::parts;

/// "1,240 of 3,812 messages on this Mac · fetching older" while backfill runs; `None` once
/// everything is stored.
pub fn coverage_label(c: &pm_store::Coverage) -> Option<String> {
    let server = c.server?;
    if c.complete || c.stored >= server {
        return None;
    }
    Some(format!("{} of {} on this Mac · fetching older", thousands(c.stored), thousands(server)))
}

fn thousands(n: u32) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (k, ch) in s.chars().enumerate() {
        if k > 0 && (s.len() - k).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// The 2 pt coverage bar under the list header while a visible sync or initial backfill runs.
pub(super) fn coverage_bar(s: &AppState, i: &Ink, list_w: f32) -> Option<El> {
    if !s.sync_visible() {
        return None;
    }
    let c = &s.coverage;
    if s.backfill_visible()
        && let Some(server) = c.server.filter(|n| *n > 0 && !c.complete && c.stored < *n)
    {
        let frac = (c.stored as f32 / server as f32).clamp(0.02, 1.0);
        return Some(
            row()
                .key("coverage")
                .role("progressbar")
                .label(coverage_label(c).unwrap_or_default())
                .w_full()
                .h(2.0)
                .fill(i.border)
                // `sync-bar-*`: the fill springs to each new fraction.
                .child(el().key("coverage-fill").h_full().w(list_w * frac).fill(i.accent).frame_motion(motion::spring(motion::PAGE))),
        );
    }
    // Visible sync with no count yet: the indeterminate sweep (canvas `StProgress`).
    if !s.items.is_empty() && !s.onboarding.backfill_paused {
        return Some(parts::progress_sweep(i, "coverage", list_w));
    }
    None
}

fn status_dot(c: rune::Color, live: Option<&'static [rune::Beat]>) -> El {
    // Keyed by the loop so a state change starts the right one.
    let key = match live {
        Some(b) if std::ptr::eq(b, motion::SYNC_GLOW) => "status-dot-sync",
        Some(_) => "status-dot-queue",
        None => "status-dot",
    };
    parts::dot(c, live).key(key)
}

pub(super) fn status(s: &AppState, i: &Ink) -> El {
    if s.searching() && s.items.is_empty() {
        let indexed = crate::search::thousands_u64(s.search_ui.indexed_total.max(s.sample_items.len() as u64));
        let ms = s.search_ui.elapsed_ms.max(1);
        let scope = if let Some(ref acct) = s.search_ui.scope_account {
            s.account(acct).map(|a| a.label().to_owned()).unwrap_or_else(|| "1 account".into())
        } else if s.search_ui.inbox_only {
            "Inbox only".to_owned()
        } else {
            format!("all {} accounts", s.accounts.len().max(1))
        };
        return row()
            .key("status")
            .h(24.0)
            .w_full()
            .px(12.0)
            .gap(16.0)
            .center_y()
            .fill(i.bg)
            .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
            .child(
                row()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(6.0)
                    .center_y()
                    .child(status_dot(i.success, None))
                    .child(text(format!("local index · {indexed} messages · {ms}ms")).font(mono(size::XS)).color(i.muted).truncate()),
            )
            .child(text(format!("Search · 0 results in {scope}")).font(mono(size::XS)).color(i.muted).truncate())
            .child(
                row()
                    .grow(1.0)
                    .min_w(0.0)
                    .justify_end()
                    .child(text("⌘K commands · esc clear search").font(mono(size::XS)).color(i.muted).truncate()),
            );
    }
    let syncing = s.sync_visible();
    let mail_offline = !s.sys.network_online;
    let err = s.sync_errors.first();
    let initial_sync = crate::onboarding::sync_panel_visible(s);
    let paused = s.onboarding.backfill_paused;
    let cov_active = s.backfill_visible() && coverage_label(&s.coverage).is_some();
    let (dot, left, left_color) = if mail_offline && s.notice.is_none() {
        let q = s.sys.queued_count();
        let msg = match q {
            0 => "offline · changes will sync".to_owned(),
            1 => "offline · 1 message queued · changes will sync".to_owned(),
            n => format!("offline · {n} messages queued · changes will sync"),
        };
        (i.warning, msg, i.warning)
    } else if initial_sync && s.notice.is_none() {
        let sum = crate::onboarding::sync_summary(s);
        if paused {
            (i.warning, format!("backfill paused · {} messages", thousands(sum.indexed)), i.muted)
        } else {
            (i.accent, format!("syncing {} of {} accounts · {} messages", sum.syncing, sum.total_accounts, thousands(sum.indexed)), i.muted)
        }
    } else if let (Some((days, left)), None) = (s.offline, &s.notice) {
        (
            i.warning,
            format!("setup sync paused · offline {days} of 30 days{}", if left == 0 { " · connect to refresh limits" } else { "" }),
            i.muted,
        )
    } else if let Some((msg, bad)) = &s.notice {
        (if *bad { i.warning } else { i.accent }, msg.clone(), i.muted)
    } else if let Some(auth) = s.sys.auth_expired.first() {
        let (active, total) = s.active_account_counts();
        (i.warning, format!("{active} of {total} synced · {} needs sign-in", auth.provider_name), i.muted)
    } else if let Some(tls) = s.sys.tls_issues.first() {
        let (active, total) = s.active_account_counts();
        (i.danger, format!("{active} of {total} synced · certificate changed on {}", tls.host), i.muted)
    } else if let Some(rl) = s.sys.rate_limits.first() {
        let left = (rl.retry_until - s.now_secs()).max(0);
        (i.warning, format!("{} paused · retry in {left}s", rl.provider), i.muted)
    } else if s.check_all_visible()
        && let Some(ch) = s.sys.check_all.as_ref().filter(|c| c.active)
    {
        (i.accent, format!("checking {} accounts…", ch.accounts.len()), i.muted)
    } else if let Some((acct, _)) = s.first_escalated_unreachable() {
        let total = s.accounts.len();
        let ok = total.saturating_sub(s.sys.account_unreachable.len());
        (i.warning, format!("{ok} of {total} synced · {} can't connect", acct.label()), i.muted)
    } else if let Some((id, msg)) = err {
        let acct = s.account(id);
        let prov = acct.map(crate::system::provider_short_name);
        let lc = msg.to_ascii_lowercase();
        let raw_proto = lc.contains("smtp")
            || lc.contains("imap")
            || lc.contains("http")
            || lc.contains("535")
            || lc.contains("401")
            || lc.contains("403")
            || lc.contains("429")
            || lc.contains("550")
            || lc.contains("552")
            || lc.contains("554")
            || lc.contains("invalid_grant")
            || lc.contains("authenticationfailed");
        let display = if raw_proto { crate::system::friendly_provider_error(prov.as_deref(), msg).summary } else { msg.clone() };
        let who = acct.map(|a| a.label().to_owned()).unwrap_or_default();
        let summary = if who.is_empty() { display } else { format!("{who}: {display}") };
        (i.warning, summary, i.muted)
    } else if cov_active {
        if paused {
            let server = s.coverage.server.unwrap_or(0);
            (i.warning, format!("{} of {} on this Mac · backfill paused", thousands(s.coverage.stored), thousands(server)), i.muted)
        } else {
            let c = coverage_label(&s.coverage).unwrap_or_default();
            let with_eta = match s.onboarding.eta_minutes {
                Some(m) => format!("{c} · ~{m} min remaining"),
                None => c,
            };
            (i.accent, with_eta, i.muted)
        }
    } else if syncing {
        (i.accent, "syncing…".to_owned(), i.muted)
    } else {
        let when = s.last_sync_label();
        let accts = format!("{} account{}", s.accounts.len(), if s.accounts.len() == 1 { "" } else { "s" });
        (i.success, format!("{when} · {accts}"), i.muted)
    };
    // Idle loops run only while the window is key and the state is visibly active:
    // the syncing dot breathes (`sync-glow`) during visible sync, and the offline dot
    // pulses (`qpulse`). Unfocused windows and invisible background syncs run zero loops.
    let live = if !s.window_active {
        None
    } else if (mail_offline || s.offline.is_some()) && s.notice.is_none() {
        Some(motion::PULSE_QUEUE)
    } else if !paused
        && s.notice.is_none()
        && err.is_none()
        && s.sys.auth_expired.is_empty()
        && s.sys.tls_issues.is_empty()
        && s.sys.rate_limits.is_empty()
        && (s.check_all_visible() || s.first_escalated_unreachable().is_none())
        && (syncing || initial_sync || cov_active)
    {
        Some(motion::SYNC_GLOW)
    } else {
        None
    };
    let center = if mail_offline {
        format!("{} · local cache active", s.folder_title())
    } else if initial_sync {
        if crate::onboarding::sync_summary(s).indexed == 0 {
            "All Inboxes · waiting for first messages".into()
        } else {
            "All Inboxes · newest mail ready".into()
        }
    } else if s.folder == crate::state::Folder::Outbox {
        match s.sys.outbox_selected.and_then(|idx| s.sys.outbox.get(idx)) {
            Some(d) => format!("Outbox · from {}", d.from.email),
            None => "Outbox".into(),
        }
    } else if let Some(slot) = s.account_hud {
        if slot == 0 {
            format!("All Inboxes · {} unread · ⌘0", s.unread)
        } else if let Some(a) = s.accounts.get(slot - 1) {
            format!("{} · {} unread · ⌘{slot}", a.label(), s.account_unread(&a.id))
        } else {
            s.folder_title()
        }
    } else if !s.docked_drafts.is_empty() {
        let total = s.docked_drafts.len();
        let unsaved = s.docked_drafts.iter().filter(|d| d.dirty()).count();
        let suffix = if unsaved > 0 { format!(" ({unsaved} unsaved)") } else { String::new() };
        format!("{} · {total} draft{} docked{suffix}", s.folder_title(), if total == 1 { "" } else { "s" })
    } else if let Some(sending) = &s.sending_inline {
        format!("{} · sent as {}", s.folder_title(), sending.from_email)
    } else if let Some(c) = s.compose.as_ref().filter(|c| c.kind == pm_core::DraftKind::Forward) {
        format!("{} · forwarding as {}", s.folder_title(), c.sender_email())
    } else if let Some(ql) = &s.reader.quick_look {
        let files = s.reader.file_attachments();
        let name = files.get(ql.index).map(|a| a.filename.as_str()).unwrap_or("Attachment");
        format!("Quick Look · {name} ({} of {})", ql.index + 1, files.len().max(1))
    } else if s.has_bulk_selection() {
        let stats = s.bulk_summary_stats();
        let n = crate::inbox_view::format_thousands(stats.total);
        let accts = stats.accounts.len();
        format!("{} · {n} selected · {accts} account{}", s.folder_title(), if accts == 1 { "" } else { "s" })
    } else if !s.inbox.account_filter.is_empty() {
        let k = s.inbox.account_filter.len();
        match s.selected_item() {
            Some(it) => {
                format!("{} · {k} mailbox{} filtered · replying as {}", s.folder_title(), if k == 1 { "" } else { "es" }, it.account_email)
            }
            None => format!("{} · {k} mailbox{} filtered", s.folder_title(), if k == 1 { "" } else { "es" }),
        }
    } else if s.folder == crate::state::Folder::NeedsReply {
        let dens = if s.inbox.density == crate::inbox_view::Density::Compact { "compact" } else { "standard" };
        let prev = if s.inbox.show_preview { "preview on" } else { "preview off" };
        match s.selected_item() {
            Some(it) => format!("Needs reply · {dens} · {prev} · replying as {}", it.account_email),
            None => format!("Needs reply · {dens} · {prev}"),
        }
    } else if s.folder == crate::state::Folder::Snoozed {
        let next = s
            .inbox
            .snoozed_until
            .values()
            .min()
            .map(|&t| crate::inbox_view::snooze_return_pill(t, super::row::now(s), s.snooze_offset()).replace("Returns ", ""))
            .unwrap_or_else(|| "none".into());
        format!("Snoozed · {} thread{} · next return {next}", s.items.len(), if s.items.len() == 1 { "" } else { "s" })
    } else if s.inbox.merged_mode && s.folder == crate::state::Folder::AllInboxes {
        match s.selected_item() {
            Some(it) => format!("Conversations · merged across mailboxes · replying as {}", it.account_email),
            None => "Conversations · cross-mailbox merge on".into(),
        }
    } else if s.inbox.sidebar_collapsed {
        match s.selected_item() {
            Some(it) => format!("{} · 56px rail · replying as {}", s.folder_title(), it.account_email),
            None => format!("{} · 56px rail", s.folder_title()),
        }
    } else if s.folder == crate::state::Folder::AllInboxes && s.inbox.show_briefing && !s.inbox.briefing_dismissed {
        let b = super::briefing::summary(s);
        format!("All Inboxes · morning briefing · {} new across {} mailboxes", b.total_new, b.active_mailboxes)
    } else if let crate::state::Folder::Mailbox { account, name, .. } = &s.folder {
        let acct = s.account(account).map(|a| a.label()).unwrap_or("Mailbox");
        let drag = s
            .inbox
            .dragging_folder
            .as_ref()
            .and_then(|(_, mb_id)| s.inbox.mailboxes.iter().find(|m| &m.id == mb_id))
            .map(|m| format!(" · dragging {}", m.name))
            .unwrap_or_default();
        match s.selected_item() {
            Some(it) => format!("{acct} / {name}{drag} · replying as {}", it.account_email),
            None => format!("{acct} / {name}{drag}"),
        }
    } else if let Some(it) = s.selected_item() {
        if s.ai.active() && s.ai.summary_open && s.ai.ready_summary(&it.meta.id).is_some() {
            format!("{} · {} · on-device ready", s.folder_title(), it.account_email)
        } else if s.reader.blocked_trackers > 0 {
            let n = s.reader.blocked_trackers;
            format!("{} · {} · {n} tracker{} blocked", s.folder_title(), it.account_email, if n == 1 { "" } else { "s" })
        } else if s.reader.forwarded_excerpt.is_some() {
            format!("{} · forwarding as {}", s.folder_title(), it.account_email)
        } else if it.thread_count > 1 && !s.reader.participants.is_empty() {
            format!("{} · {} · {} messages", s.folder_title(), it.account_email, it.thread_count)
        } else {
            format!("{} · replying as {}", s.folder_title(), it.account_email)
        }
    } else if crate::onboarding::zero_visible(s) && !s.accounts.is_empty() {
        "All Inboxes · 0 unread".into()
    } else {
        s.folder_title()
    };
    let from_keys =
        s.compose.as_ref().filter(|c| c.from_open).map(|c| format!("1-{} switch identity · ⌘↵ send · ⌘K commands", c.choices.len().min(9)));
    let right = if let Some(k) = from_keys.as_deref() {
        k
    } else if s.pending.is_some() {
        "Z undo send · ⌘K commands"
    } else if s.account_hud.is_some() {
        "⌘0-8 switch account · esc close"
    } else if s.shortcuts {
        "⌘K commands · esc close shortcuts"
    } else if let Some(p) = &s.palette {
        if p.submenu.is_some() { "⌘K commands · ⌫ back · esc close" } else { "⌘K commands · esc close" }
    } else if s.reader.quick_look.is_some() {
        "Space close · ← → next file · ⌘K commands"
    } else if s.has_bulk_selection() {
        "E archive · H snooze · Esc clear"
    } else if !s.inbox.account_filter.is_empty() {
        "⌘K commands · Esc clear filter"
    } else if s.folder == crate::state::Folder::NeedsReply {
        "⌘K commands · V density"
    } else if s.folder == crate::state::Folder::Snoozed {
        "H reschedule · U unsnooze · ⌘K"
    } else if s.inbox.merged_mode && s.folder == crate::state::Folder::AllInboxes {
        "⌘K commands · G M toggle merge"
    } else if s.inbox.sidebar_collapsed {
        "⌘\\ expand sidebar · ⌘K commands"
    } else if !s.inbox.expanded_accounts.is_empty() {
        "⌘\\ collapse sidebar · ⌘K commands"
    } else if s.folder == crate::state::Folder::AllInboxes && s.inbox.show_briefing && !s.inbox.briefing_dismissed {
        "J triage · D dismiss · ⌘K commands"
    } else if s.selected_item().is_some_and(|it| s.ai.active() && s.ai.summary_open && s.ai.ready_summary(&it.meta.id).is_some()) {
        "⇧S summary · 1-3 quick reply · ⌘K commands"
    } else if s.body.blocked_images > 0 && !s.remote_images_allowed() {
        "L load images · E archive · ⌘K commands"
    } else if s.reader.forwarded_excerpt.is_some() {
        "⌘↵ send · ⌘K commands"
    } else if s.selected_item().is_some_and(|it| it.thread_count > 1 && !s.reader.participants.is_empty()) {
        "R reply · F forward · ⌘K commands"
    } else {
        "⌘K commands · ? shortcuts"
    };
    let center_color = if mail_offline { i.emphasis } else { i.muted };
    // Offline (`states-03`): the bar warms with the warning ink so it reads at a glance.
    let (bar_fill, bar_border) = if mail_offline {
        (crate::theme::srgb_mix(i.bg, i.warning, 0.18), crate::theme::srgb_mix(i.border, i.warning, 0.50))
    } else {
        (i.bg, i.border)
    };
    row()
        .key("status")
        .h(24.0)
        .w_full()
        .px(12.0)
        .gap(16.0)
        .center_y()
        .fill(bar_fill)
        .border_sides([1.0, 0.0, 0.0, 0.0], bar_border)
        .child(
            row()
                .grow(1.0)
                .min_w(0.0)
                .gap(6.0)
                .center_y()
                .child(status_dot(dot, live))
                .child(text(left).font(mono(size::XS)).color(left_color).truncate())
                .children({
                    let show_err_status = !mail_offline && !initial_sync && s.offline.is_none() && s.notice.is_none();
                    let reconnect_aid = if !show_err_status {
                        None
                    } else if let Some(auth) = s.sys.auth_expired.first() {
                        Some(auth.account.clone())
                    } else if let Some((id, msg)) = err {
                        let prov = s.account(id).map(crate::system::provider_short_name);
                        crate::system::friendly_provider_error(prov.as_deref(), msg).reconnect.then(|| id.clone())
                    } else {
                        None
                    };
                    reconnect_aid.map(|aid| {
                        row()
                            .key("status-reconnect")
                            .role("button")
                            .label("Reconnect")
                            .focusable(true)
                            .h(18.0)
                            .px(6.0)
                            .shrink_by(0.0)
                            .center_y()
                            .fill(i.subtle)
                            .hover_fill(i.hover)
                            .border(1.0, i.border_strong)
                            .on_press(move |s: &mut AppState| s.open_reauth(&aid))
                            .child(text("Reconnect").font(mono(size::XS)).color(i.emphasis))
                    })
                }),
        )
        .child(row().grow(1.0).min_w(0.0).justify_center().child(text(center).font(mono(size::XS)).color(center_color).truncate()))
        .child(
            row()
                .grow(1.0)
                .min_w(0.0)
                .justify_end()
                .gap(10.0)
                .center_y()
                .children((cov_active && !initial_sync).then(|| {
                    row()
                        .key("status-pause-backfill")
                        .role("button")
                        .label(if paused { "Resume backfill" } else { "Pause backfill" })
                        .focusable(true)
                        .h(18.0)
                        .px(6.0)
                        .shrink_by(0.0)
                        .center_y()
                        .fill(if paused { i.accent_soft } else { i.subtle })
                        .hover_fill(i.hover)
                        .border(1.0, if paused { i.accent } else { i.border })
                        .on_press(crate::onboarding::toggle_backfill_paused)
                        .child(text(if paused { "Resume backfill" } else { "Pause backfill" }).font(mono(size::XS)).color(if paused {
                            i.accent
                        } else {
                            i.emphasis
                        }))
                }))
                .child(text(right).font(mono(size::XS)).color(i.muted).truncate()),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coverage_labels() {
        let c = pm_store::Coverage { stored: 1240, server: Some(3812), complete: false };
        assert_eq!(coverage_label(&c).as_deref(), Some("1,240 of 3,812 on this Mac · fetching older"));
        assert_eq!(coverage_label(&pm_store::Coverage { complete: true, ..c }), None);
        assert_eq!(coverage_label(&pm_store::Coverage { server: None, ..c }), None);
        assert_eq!(thousands(1_000_000), "1,000,000");
        assert_eq!(thousands(999), "999");
    }
}
