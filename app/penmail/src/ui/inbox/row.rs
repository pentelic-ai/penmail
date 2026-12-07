//! Message rows (Standard, No-Preview, Compact single-line, Bulk-select with Shift-click range
//! border, Merged cross-mailbox split bar, Snoozed return pills) and group headers (Date,
//! Account, Return date).

use rune::{Color, El, Tx, col, el, icon, memo, row, text};

use crate::icons;
use crate::inbox_view::{BulkRangePos, Density, GroupBy, RowTag, RowTagTone, bulk_range_pos, snooze_group_header, snooze_return_pill};
use crate::motion::{self, Enter};
use crate::state::{AppState, Folder};
use crate::theme::{Ink, account_hue, mono, sans, size};
use crate::ui::parts::{self, TagTone, account_dot, label};

use super::{COMPACT_HEADER_H, COMPACT_ROW_H, HEADER_H, NO_PREVIEW_ROW_H, ROW_H, SNOOZE_HEADER_H};

/// "9:41" today, "Thu" this week, "Nov 28" this year, else "2025-11-28".
pub fn short_time(ts: i64, now: i64) -> String {
    let (Ok(t), Ok(n)) = (time::OffsetDateTime::from_unix_timestamp(ts), time::OffsetDateTime::from_unix_timestamp(now)) else {
        return String::new();
    };
    let off = local_offset();
    let (t, n) = (t.to_offset(off), n.to_offset(off));
    if t.date() == n.date() {
        format!("{}:{:02}", t.hour(), t.minute())
    } else if (n.date() - t.date()).whole_days() < 7 && t <= n {
        t.weekday().to_string()[..3].to_owned()
    } else if t.year() == n.year() {
        format!("{} {}", &t.month().to_string()[..3], t.day())
    } else {
        format!("{}-{:02}-{:02}", t.year(), t.month() as u8, t.day())
    }
}

/// The Mac's UTC offset, read once a minute: the virtual list asks for every row's day bucket
/// on each commit, and `current_local_offset` reads the time zone (and the environment) each
/// call, which on a 10k-row list costs more than the frame.
fn local_offset() -> time::UtcOffset {
    use std::cell::Cell;
    thread_local!(static CACHED: Cell<Option<(std::time::Instant, time::UtcOffset)>> = const { Cell::new(None) });
    CACHED.with(|c| match c.get() {
        Some((at, off)) if at.elapsed().as_secs() < 60 => off,
        _ => {
            let off = time::UtcOffset::current_local_offset().unwrap_or(time::UtcOffset::UTC);
            c.set(Some((std::time::Instant::now(), off)));
            off
        }
    })
}

pub(super) fn local_offset_secs() -> i64 {
    i64::from(local_offset().whole_seconds())
}

#[inline]
pub(super) fn day_bucket_with_offset(ts: i64, now_day: i64, off_secs: i64) -> &'static str {
    match now_day - (ts + off_secs).div_euclid(86_400) {
        ..=0 => "Today",
        1 => "Yesterday",
        2..=6 => "Earlier this week",
        _ => "Earlier",
    }
}

pub(super) fn day_bucket(ts: i64, now: i64) -> &'static str {
    let off_secs = local_offset_secs();
    let now_day = (now + off_secs).div_euclid(86_400);
    day_bucket_with_offset(ts, now_day, off_secs)
}

pub fn now(s: &AppState) -> i64 {
    if let Some(t) = s.clock_now {
        return t;
    }
    if s.sample {
        return crate::sample::now();
    }
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// Logical group key for the row at `vis[vis_pos]`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum RowGroup {
    Date(&'static str),
    Account(pm_core::AccountId),
    SnoozeDate(String),
}

pub(super) fn group_for(s: &AppState, item_idx: usize) -> RowGroup {
    let it = &s.items[item_idx];
    if s.folder == Folder::Snoozed {
        let until = s.inbox.snoozed_until.get(&it.meta.id).copied().unwrap_or(it.meta.date);
        return RowGroup::SnoozeDate(snooze_group_header(until, now(s), s.snooze_offset()));
    }
    if s.inbox.group_by == GroupBy::Account {
        return RowGroup::Account(it.meta.account.clone());
    }
    RowGroup::Date(day_bucket(it.meta.date, now(s)))
}

pub(super) fn row_height_for(s: &AppState) -> f32 {
    if s.inbox.density == Density::Compact {
        COMPACT_ROW_H
    } else if !s.inbox.show_preview {
        NO_PREVIEW_ROW_H
    } else {
        ROW_H
    }
}

pub(super) fn header_height_for(s: &AppState) -> f32 {
    if s.folder == Folder::Snoozed {
        SNOOZE_HEADER_H
    } else if s.inbox.density == Density::Compact && s.inbox.group_by == GroupBy::Account {
        COMPACT_HEADER_H
    } else {
        HEADER_H
    }
}

pub(super) fn has_header_at(s: &AppState, vis: &[usize], vis_pos: usize) -> bool {
    if vis_pos == 0 {
        return true;
    }
    group_for(s, vis[vis_pos - 1]) != group_for(s, vis[vis_pos])
}

pub(super) fn total_row_height(s: &AppState, vis: &[usize], vis_pos: usize) -> f32 {
    let base = row_height_for(s);
    if has_header_at(s, vis, vis_pos) { base + header_height_for(s) } else { base }
}

/// Counts `(in_group, checked_in_group)` for the contiguous group starting at `vis_pos`, using
/// O(log N) binary search on large date-ordered lists and O(1) checked counts for query select-all.
fn date_group_counts(s: &AppState, vis: &[usize], vis_pos: usize, group: &RowGroup) -> (usize, usize) {
    let tail = &vis[vis_pos..];
    let len = if tail.len() > crate::inbox_view::QUERY_SELECT_THRESHOLD {
        tail.partition_point(|&idx| group_for(s, idx) == *group)
    } else {
        tail.iter().take_while(|&&idx| group_for(s, idx) == *group).count()
    };
    let slice = &tail[..len];
    let checked = if let Some(q) = &s.inbox.bulk_query {
        if q.excluded.is_empty() {
            len
        } else if q.excluded.len() < len {
            let ex = q
                .excluded
                .iter()
                .filter(|id| {
                    // Check if excluded item lies in this slice by checking date group only for small excluded sets.
                    slice.iter().any(|&idx| &s.items[idx].meta.id == *id)
                })
                .count();
            len.saturating_sub(ex)
        } else {
            slice.iter().filter(|&&idx| s.inbox.is_checked(&s.items[idx].meta.id)).count()
        }
    } else {
        slice.iter().filter(|&&idx| s.inbox.is_checked(&s.items[idx].meta.id)).count()
    };
    (len, checked)
}

fn render_group_header(s: &AppState, i: &Ink, vis: &[usize], vis_pos: usize, group: &RowGroup) -> El {
    let h = header_height_for(s);
    match group {
        RowGroup::Account(acct_id) => {
            let count = vis.iter().filter(|&&idx| &s.items[idx].meta.account == acct_id).count();
            let (email, color, provider) = match s.account(acct_id) {
                Some(a) => (a.email.clone(), a.color, s.provider_name(a)),
                None => (acct_id.to_string(), 0, ""),
            };
            row()
                .w_full()
                .h(h)
                .px(16.0)
                .gap(8.0)
                .center_y()
                .fill(i.bg)
                .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                .child(account_dot(color, 6.0))
                .child(text(email).font(mono(size::XS)).color(i.emphasis).truncate())
                .child(text(format!("· {provider}")).font(mono(size::XS)).color(i.muted).grow(1.0).truncate())
                .child(text(count.to_string()).font(mono(size::XS)).color(i.muted))
        }
        RowGroup::SnoozeDate(title) => {
            let count = vis.iter().filter(|&&idx| group_for(s, idx) == *group).count();
            let ic = if title.starts_with("Tomorrow") || title.starts_with("Today") { &icons::CLOCK } else { &icons::CALENDAR };
            row()
                .w_full()
                .h(h)
                .px(16.0)
                .gap(8.0)
                .center_y()
                .fill(i.bg)
                .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                .child(icon(ic, 13.0).color(i.icon))
                .child(label(title.clone(), i.muted).grow(1.0).truncate())
                .child(text(count.to_string()).font(mono(size::XS)).color(i.muted))
        }
        RowGroup::Date(title) => {
            let mut r = row().w_full().h(h).px(16.0).pt(10.0).pb(4.0).center_y().justify_between().fill(i.surface);
            r = r.child(label(*title, i.muted));
            if s.inbox.is_bulk_active() {
                let (total, checked) = date_group_counts(s, vis, vis_pos, group);
                if checked > 0 {
                    r = r.child(label(
                        format!(
                            "{} of {} checked",
                            crate::inbox_view::format_thousands(checked),
                            crate::inbox_view::format_thousands(total)
                        ),
                        i.accent,
                    ));
                }
            } else if vis_pos == 0 && s.folder == Folder::AllInboxes && s.inbox.show_briefing && !s.inbox.briefing_dismissed {
                let total = s.unread.max(vis.len() as u32);
                let shown = vis.len().min(4);
                r = r.child(label(format!("{shown} shown of {total}"), i.muted));
            }
            r
        }
    }
}

/// What a group header shows beyond its group, for the row memo's version.
fn header_sig(s: &AppState, vis: &[usize], vis_pos: usize, group: &RowGroup) -> (usize, usize, u32) {
    match group {
        RowGroup::Account(acct_id) => (vis.iter().filter(|&&idx| &s.items[idx].meta.account == acct_id).count(), 0, 0),
        RowGroup::SnoozeDate(_) => (vis.iter().filter(|&&idx| group_for(s, idx) == *group).count(), 0, 0),
        RowGroup::Date(_) => {
            if s.inbox.is_bulk_active() {
                let (total, checked) = date_group_counts(s, vis, vis_pos, group);
                (total, checked, 0)
            } else if vis_pos == 0 && s.folder == Folder::AllInboxes && s.inbox.show_briefing && !s.inbox.briefing_dismissed {
                (vis.len(), 0, s.unread)
            } else {
                (0, 0, 0)
            }
        }
    }
}

fn render_tag(i: &Ink, t: &RowTag) -> El {
    let tone = match t.tone {
        RowTagTone::Default => TagTone::Default,
        RowTagTone::Accent => TagTone::Accent,
        RowTagTone::Warning => TagTone::Warning,
        RowTagTone::Success => TagTone::Success,
        RowTagTone::Account(h) => TagTone::Account(h),
    };
    parts::tag(i, &t.label, tone, t.dot, false)
}

fn on_row_click(id: pm_core::MessageId, vis_pos: usize) -> impl Fn(&mut AppState, &mut Tx) + 'static {
    move |s: &mut AppState, tx: &mut Tx| {
        let mods = tx.mods();
        if mods.shift {
            s.range_bulk_select(vis_pos);
            return;
        }
        if mods.cmd {
            s.cmd_click_bulk_select(id.clone(), vis_pos);
            return;
        }
        if s.inbox.is_bulk_active() {
            s.inbox.clear_bulk();
        }
        if let Some(n) = s.items.iter().position(|it| it.meta.id == id) {
            s.onboarding.sync_panel = false;
            s.select(n);
        }
    }
}

/// G's row interactions (`states-09`, context menus): right-click opens the row menu, and a
/// drag past the slop carries the message to a sidebar folder.
fn with_row_gestures(r: El, id: &pm_core::MessageId) -> El {
    let id_ctx = id.clone();
    let id_drag = id.clone();
    r.on_secondary_press(move |s: &mut AppState, p, _| {
        if let Some(n) = s.items.iter().position(|it| it.meta.id == id_ctx) {
            s.select(n);
        }
        s.macos.context_menu = Some(crate::macos::menus::ContextMenu::open_row([p.x, p.y], id_ctx.clone()));
    })
    .on_drag(move |s: &mut AppState, d, tx| crate::macos::drag::handle_row_drag(id_drag.clone(), s, d, tx))
    .drag_threshold(crate::macos::drag::DRAG_START_SLOP)
}

/// Compact single-line row (`inbox-02-compact-needs-reply.html`, `26 pt` tall).
fn compact_row(s: &AppState, i: &Ink, vis_pos: usize, idx: usize) -> El {
    let it = &s.items[idx];
    let m = &it.meta;
    let on = s.selected == Some(idx);
    let unread = m.unread();
    let now_ts = now(s);
    let from = m.from.as_ref().map(|f| f.display().to_owned()).unwrap_or_else(|| "(no sender)".into());
    let subject = if m.subject.is_empty() { "(no subject)".to_owned() } else { m.subject.clone() };

    let mut top = row().w(162.0).gap(8.0).center_y().child(
        text(from)
            .font(sans(size::SM, if unread { 600.0 } else { 400.0 }))
            .color(if unread || on { i.ink } else { i.emphasis })
            .grow(1.0)
            .truncate(),
    );
    let has_queued = s.sys.queued_reply_for(&m.id).is_some();
    let msg_count = it.thread_count + u32::from(has_queued);
    if msg_count > 1 {
        top = top.child(
            row()
                .px(3.0)
                .fill(if on { i.bg } else { Color::TRANSPARENT })
                .border(1.0, if on { i.border_strong } else { i.border })
                .child(text(msg_count.to_string()).font(mono(size::XS)).color(if on { i.emphasis } else { i.muted })),
        );
    }
    top = top.child(text(short_time(m.date, now_ts)).font(mono(size::XS)).color(i.muted));

    let id = m.id.clone();
    let mut r = row()
        .role("listitem")
        .label(format!("{}{}, {}", if unread { "Unread, " } else { "" }, m.from.as_ref().map(|f| f.display()).unwrap_or(""), m.subject))
        .focusable(true)
        .focus_selected(on)
        .w_full()
        .h(COMPACT_ROW_H)
        .pl(14.0)
        .pr(16.0)
        .gap(10.0)
        .center_y()
        .fill(i.surface)
        .hover_fill(if on { i.surface } else { i.hover })
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .on_press_tx(on_row_click(id, vis_pos))
        .children(on.then(|| selection_plane(i)))
        .child(el().size(6.0, 6.0).radius(3.0).fill(if unread { i.accent } else { Color::TRANSPARENT }))
        .child(top)
        .child(text(subject).font(sans(size::XS, 400.0)).color(if unread || on { i.emphasis } else { i.muted }).grow(1.0).truncate())
        .children(s.sys.queued_reply_for(&m.id).map(|qd| {
            let lbl = if crate::system::SystemState::is_draft_retrying(qd) { "retrying" } else { "queued" };
            crate::ui::banners::queued_badge(i, &format!("row-queued-{}", m.id), lbl)
        }));
    if on {
        r = r.child(el().pin(Some(0.0), Some(0.0), None, Some(0.0)).w(2.0).fill(i.accent));
    }
    with_row_gestures(r, &m.id)
}

/// Bulk-select row (`inbox-04-bulk-select.html`, `InbBulkRow`) with checkbox and Shift-click range border.
fn bulk_row(s: &AppState, i: &Ink, vis: &[usize], vis_pos: usize, idx: usize) -> El {
    let it = &s.items[idx];
    let m = &it.meta;
    let checked = s.inbox.is_checked(&m.id);
    let prev_checked = vis_pos > 0 && s.inbox.is_checked(&s.items[vis[vis_pos - 1]].meta.id);
    let next_checked = vis_pos + 1 < vis.len() && s.inbox.is_checked(&s.items[vis[vis_pos + 1]].meta.id);
    let range = bulk_range_pos(vis_pos, checked, s.inbox.bulk_range, prev_checked, next_checked);

    let unread = m.unread();
    let now_ts = now(s);
    let from = m.from.as_ref().map(|f| f.display().to_owned()).unwrap_or_else(|| "(no sender)".into());
    let subject = if m.subject.is_empty() { "(no subject)".to_owned() } else { m.subject.clone() };
    let h = row_height_for(s);

    let chk_id = m.id.clone();
    let mut chk = row()
        .key(format!("chk-{}", m.id))
        .role("checkbox")
        .label(format!("Select {from}"))
        .checked(checked)
        .focusable(true)
        .size(14.0, 14.0)
        .mt(3.0)
        .radius(3.0)
        .center()
        .fill(if checked { i.accent } else { i.bg })
        .border(1.0, if checked { i.accent } else { i.border_strong })
        .on_press(move |s: &mut AppState| s.toggle_bulk_select(chk_id.clone(), vis_pos));
    if checked {
        chk = chk.child(icon(&icons::CHECK, 10.0).color(i.on_accent));
    }

    let mut top = row().w_full().gap(6.0).center_y().child(
        text(from)
            .font(sans(size::MD, if unread { 600.0 } else { 400.0 }))
            .color(if unread || checked { i.ink } else { i.text })
            .grow(1.0)
            .truncate(),
    );
    if it.thread_count > 1 {
        top = top.child(
            row()
                .px(4.0)
                .fill(if checked { i.bg } else { Color::TRANSPARENT })
                .border(1.0, if checked { i.border_strong } else { i.border })
                .child(text(it.thread_count.to_string()).font(mono(size::XS)).color(if checked { i.emphasis } else { i.muted })),
        );
    }
    top = top.child(text(short_time(m.date, now_ts)).font(mono(size::XS)).color(i.muted));

    let meta = row()
        .w_full()
        .gap(6.0)
        .mt(3.0)
        .center_y()
        .child(text(format!("→ {}", it.account_email)).font(mono(size::XS)).color(i.muted).truncate());

    let mut body = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(2.0)
        .child(top)
        .child(text(subject).font(sans(size::SM, 400.0)).color(if unread || checked { i.emphasis } else { i.text }).truncate());
    if s.inbox.show_preview {
        body = body.child(text(m.snippet.clone()).font(sans(size::SM, 400.0)).color(i.muted).truncate());
    }
    body = body.child(meta);

    let click_id = m.id.clone();
    let mut r = row()
        .role("listitem")
        .label(format!("{}{}, {}", if checked { "Selected, " } else { "" }, m.from.as_ref().map(|f| f.display()).unwrap_or(""), m.subject))
        .focusable(true)
        .focus_selected(checked)
        .w_full()
        .h(h)
        .gap(10.0)
        .pl(12.0)
        .pr(16.0)
        .pt(10.0)
        .pb(11.0)
        .fill(if checked { i.accent_soft } else { i.surface })
        .hover_fill(if checked { i.accent_soft } else { i.hover })
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .on_press_tx(move |s: &mut AppState, tx: &mut Tx| {
            let mods = tx.mods();
            if mods.shift {
                s.range_bulk_select(vis_pos);
            } else if mods.cmd {
                s.cmd_click_bulk_select(click_id.clone(), vis_pos);
            } else if s.has_bulk_selection() {
                // Plain click on the row body clears multi-selection and opens the clicked row (Mail.app);
                // clicking the row checkbox directly toggles individual rows.
                s.inbox.clear_bulk();
                if let Some(n) = s.items.iter().position(|it| it.meta.id == click_id) {
                    s.select(n);
                }
            } else {
                s.toggle_bulk_select(click_id.clone(), vis_pos);
            }
        })
        // Outer 2 pt account color stripe.
        .child(el().pin(Some(0.0), Some(0.0), None, Some(0.0)).w(2.0).fill(account_hue(it.account_color)))
        .child(chk)
        .child(body);

    // Continuous cobalt-blue range outline inside the account stripe (`inbox-04`).
    // Rune `El::pin` takes `(left, top, right, bottom)`.
    if range != BulkRangePos::None {
        r = r.child(el().pin(Some(2.0), Some(0.0), None, Some(0.0)).w(2.0).fill(i.accent));
    }
    if matches!(range, BulkRangePos::Start | BulkRangePos::Single) {
        r = r.child(el().pin(Some(2.0), Some(0.0), Some(0.0), None).h(1.0).fill(i.accent));
    }
    if matches!(range, BulkRangePos::End | BulkRangePos::Single) {
        r = r.child(el().pin(Some(2.0), None, Some(0.0), Some(0.0)).h(1.0).fill(i.accent));
    }
    with_row_gestures(r, &m.id)
}

/// Standard / Merged / Snoozed / Labelled message row.
fn standard_row(s: &AppState, i: &Ink, vis_pos: usize, idx: usize) -> El {
    let it = &s.items[idx];
    let m = &it.meta;
    let on = s.selected == Some(idx);
    let unread = m.unread();
    let now_ts = now(s);
    let h = row_height_for(s);
    let merged = s.inbox.merged_mode.then(|| s.inbox.merged_info.get(&m.id)).flatten().filter(|c| c.is_cross_account());

    let from = m.from.as_ref().map(|f| f.display().to_owned()).unwrap_or_else(|| "(no sender)".into());
    // `sender-dim` / `subject-dim`: colours cross-fade over `--dur-row` when read changes.
    let fade = motion::spring(motion::ROW);
    let mut top = row().w_full().gap(6.0).center_y().child(
        text(from)
            .font(sans(size::MD, if unread { 600.0 } else { 400.0 }))
            .color(if unread || on { i.ink } else { i.emphasis })
            .motion(fade)
            .grow(1.0)
            .truncate(),
    );
    let has_queued = s.sys.queued_reply_for(&m.id).is_some();
    let msg_count = it.thread_count + u32::from(has_queued);
    if msg_count > 1 {
        top = top.child(
            row()
                .px(4.0)
                .fill(if on { i.bg } else { Color::TRANSPARENT })
                .border(1.0, if on { i.border_strong } else { i.border })
                .child(text(msg_count.to_string()).font(mono(size::XS)).color(if on { i.emphasis } else { i.muted })),
        );
    }
    // `star-pop`: the star the action just set pops in, with its rays (rows show stars in Starred).
    if m.flags.flagged && s.folder == Folder::Starred {
        let pop = s.fx.star_for(&m.id).and_then(|(on, n)| on.then_some(n));
        top = top.child(star(i, 13.0, pop));
    }
    top = top.child(text(short_time(m.date, now_ts)).font(mono(size::XS)).color(i.muted));

    let subject = if m.subject.is_empty() { "(no subject)".to_owned() } else { m.subject.clone() };

    let mut meta = row().w_full().gap(6.0).mt(4.0).center_y();
    if let Some(conv) = merged {
        // Cross-account merged row (`inbox-06`): two account dots + unboxed "Merged across N mailboxes".
        let mut dots = row().gap(3.0).center_y();
        for a in conv.accounts.iter().take(3) {
            dots = dots.child(account_dot(a.color, 6.0));
        }
        meta = meta
            .child(dots)
            .child(text(format!("Merged across {} mailboxes", conv.accounts.len())).font(mono(size::XS)).color(i.muted).truncate());
    } else {
        meta = meta.child(text(format!("→ {}", it.account_email)).font(mono(size::XS)).color(i.muted).grow(1.0).truncate());
        // Package F (`states-03`): amber queued/retrying tag whenever the outbox holds a draft for this thread.
        if let Some(qd) = s.sys.queued_reply_for(&m.id) {
            let lbl = if crate::system::SystemState::is_draft_retrying(qd) { "retrying" } else { "queued" };
            meta = meta.child(crate::ui::banners::queued_badge(i, &format!("row-queued-{}", m.id), lbl));
        }
        // Package C: threads answered here or elsewhere carry a "Replied" tag.
        if m.flags.answered || s.replied_ids.contains(&m.id) {
            meta = meta.child(
                row()
                    .h(18.0)
                    .px(5.0)
                    .gap(4.0)
                    .center_y()
                    .fill(i.accent_soft)
                    .border(1.0, i.accent)
                    .child(icon(&icons::REPLY, 11.0).color(i.accent))
                    .child(text("Replied").font(mono(11.0)).color(i.accent)),
            );
        }
        if m.has_attachments && s.folder != Folder::Snoozed {
            meta = meta.child(icon(&icons::PAPERCLIP, 12.0).color(i.icon));
        }
        // Snoozed row return-time pill (`inbox-05`), clickable to open row-anchored snooze menu!
        if s.folder == Folder::Snoozed
            && let Some(&until) = s.inbox.snoozed_until.get(&m.id)
        {
            let pill_text = snooze_return_pill(until, now_ts, s.snooze_offset());
            let tone = if on { TagTone::Accent } else { TagTone::Warning };
            let anchor_key = format!("snooze-pill-{}", m.id);
            let msg_id = m.id.clone();
            let ak = anchor_key.clone();
            meta = meta.child(
                row()
                    .key(anchor_key)
                    .on_press(move |s: &mut AppState| {
                        if let Some(n) = s.items.iter().position(|x| x.meta.id == msg_id) {
                            s.select(n);
                        }
                        s.open_snooze_anchored(ak.clone());
                    })
                    .child(parts::tag(i, &pill_text, tone, true, false)),
            );
        } else if let Some(tags) = s.inbox.row_tags.get(&m.id) {
            // Show folder label tags in folder views (`inbox-07`) and warning alerts (`inbox-09`);
            // reader-only tags like Customer/Urgent/Billing/Invoices stay in the reader header (`inbox-unified`/`inbox-03`).
            let show_all_tags = matches!(s.folder, Folder::Mailbox { .. });
            let visible_tags: Vec<&RowTag> = tags.iter().filter(|t| show_all_tags || t.tone == RowTagTone::Warning).take(2).collect();
            if !visible_tags.is_empty() {
                let mut tag_row = row().gap(4.0).center_y();
                for t in visible_tags {
                    tag_row = tag_row.child(render_tag(i, t));
                }
                meta = meta.child(tag_row);
            }
        }
    }

    let mut body =
        col().grow(1.0).min_w(0.0).gap(2.0).child(top).child(
            text(subject).font(sans(size::SM, 400.0)).color(if unread || on { i.emphasis } else { i.muted }).motion(fade).truncate(),
        );
    if s.inbox.show_preview {
        body = body.child(text(m.snippet.clone()).font(sans(size::SM, 400.0)).color(i.muted).truncate());
    }
    body = body.child(meta);

    let id = m.id.clone();
    let read_seq = s.fx.read_for(&m.id).map(|(_, n)| n);
    let mut r = row()
        .role("listitem")
        .label(format!("{}{}, {}", if unread { "Unread, " } else { "" }, m.from.as_ref().map(|f| f.display()).unwrap_or(""), m.subject))
        .focusable(true)
        .focus_selected(on)
        .w_full()
        .h(h)
        .gap(10.0)
        .pl(14.0)
        .pr(16.0)
        .pt(10.0)
        .pb(12.0)
        .fill(i.surface)
        .hover_fill(if on { i.surface } else { i.hover })
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .on_press_tx(on_row_click(id, vis_pos))
        .children(on.then(|| selection_plane(i)))
        .child(unread_dot(i, unread, read_seq).key("dot"))
        .child(body.key("body"));

    // Left account stripe: 50/50 vertical split two-color bar for merged conversations (`inbox-06`),
    // clean 2 pt account hue bar otherwise (`El::pin` takes `(left, top, right, bottom)`).
    if let Some(conv) = merged
        && conv.accounts.len() >= 2
    {
        let top_hue = account_hue(conv.accounts[0].color);
        let bot_hue = account_hue(conv.accounts[1].color);
        r = r
            .child(el().key("rule").pin(Some(0.0), Some(0.0), None, None).w(2.0).h(h * 0.5).fill(top_hue))
            .child(el().key("rule-2").pin(Some(0.0), None, None, Some(0.0)).w(2.0).h(h * 0.5).fill(bot_hue));
    } else {
        r = r.child(el().key("rule").pin(Some(0.0), Some(0.0), None, Some(0.0)).w(2.0).fill(account_hue(it.account_color)));
    }
    with_row_gestures(r, &m.id)
}

/// Arriving message row shown above the backfill skeletons during initial sync (`states-02`).
pub(super) fn arriving_row(s: &AppState, i: &Ink, vis_pos: usize, idx: usize) -> El {
    let id = s.items[idx].meta.id.clone();
    standard_row(s, i, vis_pos, idx).key(format!("arriving-{}", id.as_str())).enter(motion::rise(4.0), motion::PANE)
}

/// One message row in the list: the group header slot (`day`, zero-height when this row opens
/// no group) over the row itself (`msg`), memoized by message id. The version holds everything
/// the row and its header read, including the theme (`i.is_dark()`) and the motion cues.
pub(super) fn msg_row(s: &AppState, i: &Ink, vis: &[usize], vis_pos: usize, idx: usize) -> El {
    let it = &s.items[idx];
    let m = &it.meta;
    let group = group_for(s, idx);
    let header = has_header_at(s, vis, vis_pos).then(|| header_sig(s, vis, vis_pos, &group));
    let bulk = s.inbox.is_bulk_active();
    let checked = s.inbox.is_checked(&m.id);
    let range = bulk.then(|| {
        let prev = vis_pos > 0 && s.inbox.is_checked(&s.items[vis[vis_pos - 1]].meta.id);
        let next = vis_pos + 1 < vis.len() && s.inbox.is_checked(&s.items[vis[vis_pos + 1]].meta.id);
        bulk_range_pos(vis_pos, checked, s.inbox.bulk_range, prev, next)
    });
    let merged = s
        .inbox
        .merged_mode
        .then(|| s.inbox.merged_info.get(&m.id))
        .flatten()
        .filter(|c| c.is_cross_account())
        .map(|c| c.accounts.iter().map(|a| a.color).collect::<Vec<_>>());
    let star_fx = s.fx.star_for(&m.id);
    let read_fx = s.fx.read_for(&m.id);
    let arrived = s.fx.arrived.contains(&m.id).then_some(s.fx.seq);
    let dragging = s.macos.drag.is_dragging_message(&m.id);
    let queued = s.sys.queued_reply_for(&m.id).map(crate::system::SystemState::is_draft_retrying);
    let queued_idle = queued.is_some() && motion::idle_loops_active();
    let version = (
        (s.selected == Some(idx), m.unread(), m.flags.bits(), s.replied_ids.contains(&m.id), it.thread_count, vis_pos, i.is_dark()),
        (star_fx, read_fx, arrived, dragging, queued, queued_idle),
        (s.inbox.density, s.inbox.show_preview, s.inbox.group_by, bulk, checked, range),
        (&s.folder, merged, s.inbox.row_tags.get(&m.id), s.inbox.snoozed_until.get(&m.id)),
        (group.clone(), header),
    );
    memo(m.id.as_str(), version, || {
        let row_el = if dragging {
            // G's drag (`states-09`): the picked-up row leaves a ghosted slot behind.
            let from = m.from.as_ref().map(|f| f.display().to_owned()).unwrap_or_else(|| "(no sender)".into());
            let subject = if m.subject.is_empty() { "(no subject)".to_owned() } else { m.subject.clone() };
            crate::ui::drag::ghost_row(i, &from, &subject, &it.account_email, row_height_for(s))
        } else if bulk {
            bulk_row(s, i, vis, vis_pos, idx)
        } else if s.inbox.density == Density::Compact {
            compact_row(s, i, vis_pos, idx)
        } else {
            standard_row(s, i, vis_pos, idx)
        };
        // One shape with or without the group header, so a header moving to or from this row (an
        // undo above it) restyles it in place instead of swapping its elements.
        let head = match header {
            Some(_) => render_group_header(s, i, vis, vis_pos, &group).key("day"),
            None => el().key("day").h(0.0),
        };
        let r = col().w_full().h(total_row_height(s, vis, vis_pos)).child(head).child(row_el.key("msg"));
        // `rowin`: a row new to the list (back from undo, new mail) rises 4 pt and fades in as
        // the stack opens room for it. Rows a scroll remounts and the first frame never play it.
        match arrived {
            // `arrive-row` / `arrive-flash`: new mail drops in from −10 pt under a 2 pt accent
            // hairline that fades over 600 ms, as the list makes room below it.
            Some(n) => r
                .child(
                    el().key(format!("arrive-{n}"))
                        .pin(Some(0.0), Some(0.0), Some(0.0), None)
                        .h(2.0)
                        .fill(i.accent)
                        .sequence(rune::Sequence::new(motion::ARRIVE_FLASH)),
                )
                .enter(motion::rise(-10.0), motion::PANE),
            None => r.enter(motion::rise(4.0), motion::PANE),
        }
    })
}

/// `jk-slide`: one highlight plane glides between rows on J/K (a matched element that moves to
/// whichever row is selected), behind the row's content.
fn selection_plane(i: &Ink) -> El {
    el().key("sel")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .fill(i.accent_soft)
        .matched("list-selection")
        .matched_in_place()
        .matched_motion(motion::spring(motion::ROW))
}

/// The 6 pt unread dot. When the latest action changed it (`seq`), it pops in (`udot-pop`, 0 →
/// 1.18 → 1 on `--ease-pop`) or shrinks away (`dot-shrink`, 1 → 0 on `--ease-out`).
fn unread_dot(i: &Ink, unread: bool, seq: Option<u64>) -> El {
    let d = el().size(6.0, 6.0).radius(3.0).fill(i.accent);
    let d = match (seq, unread) {
        (Some(n), true) => motion::once(d.key(format!("udot-{n}")), motion::DOT_IN),
        (Some(n), false) => d.key(format!("udot-{n}")).sequence(rune::Sequence::new(motion::DOT_OUT)),
        (None, true) => d,
        (None, false) => d.opacity(0.0),
    };
    // A fixed slot so the pop scales about the dot's own centre.
    el().size(6.0, 6.0).mt(7.0).child(d)
}

/// A star (`star-pop`): `pop` is the action's seq when this star was just set, so it presses,
/// pops 1.15× and fires its four rays once.
pub(crate) fn star(i: &Ink, d: f32, pop: Option<u64>) -> El {
    let glyph = icon(&icons::STAR, d).color(i.warning);
    let Some(n) = pop else { return glyph };
    let r = d * 1.6;
    let c = r / 2.0;
    let rays = rune::Shape::new()
        .line([c, 0.5], [c, r * 0.14], 1.25, rune::LineCap::Round, i.warning)
        .line([c, r * 0.86], [c, r - 0.5], 1.25, rune::LineCap::Round, i.warning)
        .line([0.5, c], [r * 0.14, c], 1.25, rune::LineCap::Round, i.warning)
        .line([r * 0.86, c], [r - 0.5, c], 1.25, rune::LineCap::Round, i.warning);
    el().size(d, d)
        .key(format!("star-{n}"))
        .motion_intent(rune::MotionIntent::BOUNCE)
        .child(motion::once(el().key(format!("star-glyph-{n}")).size(d, d).child(glyph), motion::STAR_ON))
        .child(el().key(format!("star-rays-{n}")).size(r, r).shape(rays).sequence(rune::Sequence::new(motion::STAR_RAYS)).pin(
            Some(-(r - d) / 2.0),
            Some(-(r - d) / 2.0),
            None,
            None,
        ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_labels() {
        let now = 1_796_395_260; // Fri 4 Dec 2026 ~14:41 UTC
        assert!(short_time(now, now).contains(':'));
        assert_eq!(short_time(now - 3 * 86_400, now).len(), 3);
        assert!(short_time(now - 40 * 86_400, now).contains(' '));
        assert!(short_time(now - 400 * 86_400, now).starts_with("2025"));
    }

    #[test]
    fn day_bucket_matches_offset_date_math() {
        let now = 1_796_395_260; // Fri 4 Dec 2026 14:41 UTC
        for off_hours in [-11, -5, 0, 5, 12] {
            let Ok(off) = time::UtcOffset::from_hms(off_hours, 0, 0) else { panic!("valid offset") };
            let off_secs = i64::from(off.whole_seconds());
            let now_day = (now + off_secs).div_euclid(86_400);
            let Ok(n_dt) = time::OffsetDateTime::from_unix_timestamp(now) else { panic!("valid now") };
            let n_date = n_dt.to_offset(off).date();
            for delta_h in [-24, -1, 0, 1, 12, 23, 24, 25, 48, 72, 144, 168, 240, 2400] {
                let ts = now - delta_h * 3600;
                let Ok(t_dt) = time::OffsetDateTime::from_unix_timestamp(ts) else { panic!("valid ts") };
                let t_date = t_dt.to_offset(off).date();
                let expected = match (n_date - t_date).whole_days() {
                    ..=0 => "Today",
                    1 => "Yesterday",
                    2..=6 => "Earlier this week",
                    _ => "Earlier",
                };
                assert_eq!(day_bucket_with_offset(ts, now_day, off_secs), expected, "off={off_hours}h delta={delta_h}h");
            }
        }
    }
}
