//! The unified inbox, after "Inbox · Unified · Dark (anchor)" (`iswGr-U_BM`): sidebar 240,
//! message list 400, reading pane, 38 pt toolbar row and 24 pt status bar.

use std::borrow::Cow;

use pm_core::{MailboxRole, MessageMeta};
use rune::{Cx, El, GrowthSpec, Key, KeyEvent, ScrollSpec, TextCase, Tx, col, el, icon, memo, row, text};

use crate::icons;
use crate::motion::{self, Enter};
use crate::state::{AppState, Folder};
use crate::theme::{Ink, LABEL, account_hue, mono, sans, size};
use crate::ui::parts::{self, account_dot, avatar, chip, icon_button, kbd, label};

const SIDEBAR_W: f32 = 240.0;
const LIST_W: f32 = 400.0;
const ROW_H: f32 = 104.0;
const HEADER_H: f32 = 30.0;

pub fn inbox(s: &AppState, _cx: &mut Cx<AppState>, i: &Ink) -> El {
    col()
        .w_full()
        .h_full()
        .fill(i.bg)
        .child(toolbar(s, i))
        .child(offline_banner(s, i).unwrap_or_else(el))
        .child(row().w_full().grow(1.0).min_h(0.0).child(sidebar(s, i)).child(list(s, i)).child(reader(s, i)))
        .child(status(s, i))
}

/// "Account · 10 Offline grace notice" (`2VtDJMxUw-`): Penmail can't reach Pentelic and works
/// from the cached plan for up to 30 days. Mail, provider rules and everything local carry on.
fn offline_banner(s: &AppState, i: &Ink) -> Option<El> {
    let (days, left) = s.offline?;
    if s.offline_dismissed {
        return None;
    }
    let body = if left > 0 {
        format!(
            "Sync resumes when you're back online ({left} day{} left). Mail, rules at your providers and everything on this Mac keep working.",
            if left == 1 { "" } else { "s" }
        )
    } else {
        format!("It's been {days} days. Connect once to keep your plan's limits; mail and everything on this Mac keep working.")
    };
    Some(
        row()
            .key("offline-banner")
            .role("status")
            .label("Can't reach Pentelic, working offline")
            .w_full()
            .h(40.0)
            .px(16.0)
            .gap(10.0)
            .center_y()
            .fill(i.surface)
            .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
            .child(icon(&icons::WIFI_OFF, 14.0).color(i.muted))
            .child(text("Can't reach Pentelic, working offline").font(sans(size::SM, 500.0)).color(i.ink))
            .child(text(body).font(sans(size::SM, 400.0)).color(i.muted).truncate().grow(1.0).min_w(0.0))
            .child(icon_button(i, "offline-dismiss", "Dismiss", &icons::CLOSE).on_press(|s: &mut AppState| s.offline_dismissed = true)),
    )
}

// ───────────────────────────── toolbar ─────────────────────────────

fn toolbar(s: &AppState, i: &Ink) -> El {
    let n = s.accounts.len();
    let field = rune::text_input(&s.search, sans(size::SM, 400.0))
        .single_line()
        .key("search")
        .label("Search mail")
        .placeholder(format!("Search all {n} mailbox{}", if n == 1 { "" } else { "es" }), i.icon)
        .caret_color(i.accent)
        .color(i.ink)
        .grow(1.0)
        .min_w(0.0)
        .on_edit(|s: &mut AppState| &mut s.search)
        .on_input_key(search_key);
    let search = row()
        .grow(1.0)
        .h(26.0)
        .px(8.0)
        .gap(8.0)
        .center_y()
        .fill(i.subtle)
        .border(1.0, if s.searching() { i.accent } else { i.border })
        .child(icon(&icons::SEARCH, 14.0).color(if s.searching() { i.accent } else { i.icon }))
        .child(field)
        .child(if s.searching() { kbd(i, "esc") } else { kbd(i, "/") });
    let thread = s.selected_item().map(|it| it.thread_count).unwrap_or(0);
    let thread_label = match thread {
        0 => String::new(),
        1 => "Message".into(),
        n => format!("Thread · {n} messages"),
    };
    row()
        .key("toolbar")
        .h(38.0)
        .w_full()
        .fill(i.bg)
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .window_drag()
        .child(row().w(SIDEBAR_W).h_full().center_y().justify_end().pr(8.0).child(icon_button(
            i,
            "toggle-sidebar",
            "Toggle sidebar",
            &icons::SIDEBAR,
        )))
        .child(
            row()
                .w(LIST_W)
                .h_full()
                .pl(16.0)
                .pr(12.0)
                .gap(8.0)
                .center_y()
                .border_sides([0.0, 0.0, 0.0, 1.0], i.border)
                .child(search)
                .child(icon_button(i, "compose", "New message", &icons::PEN).on_press(AppState::open_new_message)),
        )
        .child(
            row()
                .grow(1.0)
                .min_w(0.0)
                .h_full()
                .pl(16.0)
                .pr(12.0)
                .gap(2.0)
                .center_y()
                .border_sides([0.0, 0.0, 0.0, 1.0], i.border)
                .child(label(thread_label, i.muted).grow(1.0))
                .child(
                    icon_button(i, "reply", "Reply", &icons::REPLY).on_press(|s: &mut AppState| s.open_answer(pm_core::DraftKind::Reply)),
                )
                .child(
                    icon_button(i, "reply-all", "Reply all", &icons::REPLY_ALL)
                        .on_press(|s: &mut AppState| s.open_answer(pm_core::DraftKind::ReplyAll)),
                )
                .child(
                    icon_button(i, "forward", "Forward", &icons::FORWARD)
                        .on_press(|s: &mut AppState| s.open_answer(pm_core::DraftKind::Forward)),
                )
                .child(el().w(1.0).h(16.0).mx(6.0).fill(i.border))
                .child(icon_button(i, "archive", "Archive", &icons::ARCHIVE).on_press(AppState::archive))
                .child(icon_button(i, "snooze", "Snooze", &icons::CLOCK).on_press(AppState::open_snooze))
                .child(star_button(s, i))
                .child(icon_button(i, "unread", "Mark unread", &icons::MAIL).on_press(AppState::toggle_read))
                .child(icon_button(i, "move", "Move to", &icons::FOLDER).on_press(AppState::open_move))
                .child(icon_button(i, "trash", "Delete", &icons::TRASH).on_press(AppState::delete)),
        )
}

fn star_button(s: &AppState, i: &Ink) -> El {
    let on = s.selected_item().is_some_and(|it| it.meta.flags.flagged);
    row()
        .key("star")
        .role("button")
        .label(if on { "Unstar" } else { "Star" })
        .focusable(true)
        .size(28.0, 28.0)
        .center()
        .hover_fill(i.hover)
        .on_press(AppState::toggle_star)
        .child(icon(&icons::STAR, 16.0).color(if on { i.warning } else { i.muted }))
}

/// Keys in the search field: every edit searches (live); Escape clears and goes back; Return or
/// Down moves into the results.
fn search_key(s: &mut AppState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    match ev.key {
        Key::Escape => {
            s.close_search();
            tx.blur();
            true
        }
        Key::Enter | Key::Down => {
            if let Some(it) = s.selected_item().or(s.items.first()) {
                let id = it.meta.id.to_string();
                if s.selected.is_none() {
                    s.select(0);
                }
                tx.focus(id, true);
            }
            true
        }
        _ => false,
    }
}

// ───────────────────────────── sidebar ─────────────────────────────

fn side_item(i: &Ink, key: String, lead: El, label_text: &str, count: Option<u32>, active: bool, folder: Folder) -> El {
    let mut r = row()
        .key(key)
        .role("listitem")
        .label(label_text)
        .focusable(true)
        .focus_selected(active)
        .h(30.0)
        .mx(8.0)
        .px(12.0)
        .gap(10.0)
        .center_y()
        .fill(if active { i.accent_soft } else { rune::Color::TRANSPARENT })
        .hover_fill(if active { i.accent_soft } else { i.hover })
        .border_sides([0.0, 0.0, 0.0, 2.0], if active { i.accent } else { rune::Color::TRANSPARENT })
        .on_press(move |s: &mut AppState| s.set_folder(folder.clone()))
        .child(row().w(16.0).center().child(lead))
        .child(text(label_text).font(sans(size::SM, 400.0)).color(if active { i.ink } else { i.text }).grow(1.0).truncate());
    if let Some(n) = count.filter(|n| *n > 0) {
        r = r.child(text(n.to_string()).font(mono(size::XS)).color(if active { i.accent } else { i.muted }));
    }
    r
}

fn section(i: &Ink, title: &str, right: Option<String>) -> El {
    row()
        .w_full()
        .pt(18.0)
        .pb(6.0)
        .px(20.0)
        .justify_between()
        .child(label(title, i.muted))
        .child(right.map(|r| text(r).font(LABEL).color(i.icon)).unwrap_or_else(el))
}

fn sidebar(s: &AppState, i: &Ink) -> El {
    let lead = |ic: &'static rune::Icon, active: bool| icon(ic, 16.0).color(if active { i.accent } else { i.icon });
    let is = |f: &Folder| &s.folder == f;
    let new = row()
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
        .on_press(AppState::open_new_message)
        .child(icon(&icons::PLUS, 16.0).color(i.on_ink))
        .child(text("New message").font(sans(size::SM, 500.0)).color(i.on_ink).grow(1.0))
        .child(text("C").font(mono(size::XS)).color(i.on_ink.alpha(0.6)));
    let mut nav = col()
        .key("sidebar")
        .role("navigation")
        .label("Mailboxes")
        .w(SIDEBAR_W)
        .h_full()
        .min_h(0.0)
        .pt(12.0)
        .pb(8.0)
        .fill(i.bg)
        .child(new)
        .child(side_item(
            i,
            "f-all".into(),
            lead(&icons::INBOX, is(&Folder::AllInboxes)),
            "All Inboxes",
            Some(s.unread),
            is(&Folder::AllInboxes),
            Folder::AllInboxes,
        ))
        .child(side_item(
            i,
            "f-snoozed".into(),
            lead(&icons::CLOCK, is(&Folder::Snoozed)),
            "Snoozed",
            None,
            is(&Folder::Snoozed),
            Folder::Snoozed,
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
            None,
            is(&Folder::Role(MailboxRole::Drafts)),
            Folder::Role(MailboxRole::Drafts),
        ))
        .child(section(i, "Accounts", Some(s.accounts.len().to_string())));
    for a in &s.accounts {
        let f = Folder::Account(a.id.clone());
        let unread = s.items.iter().filter(|it| it.meta.account == a.id && it.meta.unread()).count() as u32;
        let count = if s.folder == Folder::AllInboxes || s.folder == f { Some(unread) } else { None };
        let failing = s.sync_errors.iter().any(|(id, _)| id == &a.id);
        let lead_el = if failing { icon(&icons::ALERT, 12.0).color(i.warning) } else { account_dot(a.color, 8.0) };
        nav = nav.child(side_item(i, format!("f-acct-{}", a.id), lead_el, a.label(), count, s.folder == f, f.clone()));
    }
    nav = nav.child(
        row()
            .key("add-account")
            .role("button")
            .label("Add mailbox")
            .focusable(true)
            .h(30.0)
            .mx(8.0)
            .px(12.0)
            .gap(10.0)
            .center_y()
            .hover_fill(i.hover)
            .on_press(AppState::open_add_account)
            .child(row().w(16.0).center().child(icon(&icons::PLUS, 14.0).color(i.icon)))
            .child(text("Add mailbox").font(sans(size::SM, 400.0)).color(i.muted)),
    );
    let (name, initials) = match &s.me {
        Some(me) => {
            let n = me.user.name.clone().filter(|n| !n.is_empty()).unwrap_or_else(|| me.user.email.clone());
            let init = pm_core::Address::new(me.user.name.as_deref(), me.user.email.clone()).initials();
            (n, init)
        }
        None if s.sample => ("Alex Rivera".into(), "AR".into()),
        None => ("Pentelic account".into(), "P".into()),
    };
    let plan = s.me.as_ref().map(|m| if m.is_plus() { "Plus" } else { "Free" }).unwrap_or("Free");
    nav.child(el().grow(1.0)).child(
        row()
            .key("me")
            .mx(8.0)
            .px(12.0)
            .py(8.0)
            .gap(10.0)
            .center_y()
            .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
            .child(avatar(i, &initials, 24.0))
            .child(text(name).font(sans(size::SM, 400.0)).color(i.emphasis).grow(1.0).truncate())
            .child(text(plan).font(LABEL).text_case(TextCase::Uppercase).color(i.icon))
            .child(
                row()
                    .key("open-settings")
                    .role("button")
                    .label("Settings")
                    .focusable(true)
                    .size(20.0, 20.0)
                    .center()
                    .child(icon(&icons::GEAR, 14.0).color(i.icon))
                    .on_press(|s: &mut AppState| s.open_settings(crate::settings::Section::Account)),
            )
            .child(
                row()
                    .key("sign-out")
                    .role("button")
                    .label("Sign out")
                    .focusable(true)
                    .size(20.0, 20.0)
                    .center()
                    .child(icon(&icons::LOG_OUT, 14.0).color(i.icon))
                    .on_press(|s: &mut AppState| s.confirm_sign_out = true),
            ),
    )
}

// ───────────────────────────── list ─────────────────────────────

/// "9:41" today, "Thu" this week, "Nov 28" this year, else "2025-11-28".
pub fn short_time(ts: i64, now: i64) -> String {
    let (Ok(t), Ok(n)) = (time::OffsetDateTime::from_unix_timestamp(ts), time::OffsetDateTime::from_unix_timestamp(now)) else {
        return String::new();
    };
    let off = time::UtcOffset::current_local_offset().unwrap_or(time::UtcOffset::UTC);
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

fn day_bucket(ts: i64, now: i64) -> &'static str {
    let (Ok(t), Ok(n)) = (time::OffsetDateTime::from_unix_timestamp(ts), time::OffsetDateTime::from_unix_timestamp(now)) else {
        return "Earlier";
    };
    let off = time::UtcOffset::current_local_offset().unwrap_or(time::UtcOffset::UTC);
    let days = (n.to_offset(off).date() - t.to_offset(off).date()).whole_days();
    match days {
        ..=0 => "Today",
        1 => "Yesterday",
        2..=6 => "This week",
        _ => "Earlier",
    }
}

pub fn now(s: &AppState) -> i64 {
    if s.sample {
        return crate::sample::now();
    }
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn msg_row(s: &AppState, idx: usize) -> El {
    let i = crate::theme::ink();
    let it = &s.items[idx];
    let m = &it.meta;
    let on = s.selected == Some(idx);
    let unread = m.unread();
    let now = now(s);
    let header = if idx == 0 || day_bucket(s.items[idx - 1].meta.date, now) != day_bucket(m.date, now) {
        Some(day_bucket(m.date, now))
    } else {
        None
    };
    memo(m.id.as_str(), (on, unread, m.flags.bits(), header, it.thread_count), || {
        let from = m.from.as_ref().map(|f| f.display().to_owned()).unwrap_or_else(|| "(no sender)".into());
        let mut top = row().w_full().gap(6.0).center_y().child(
            text(from)
                .font(sans(size::MD, if unread { 600.0 } else { 400.0 }))
                .color(if unread || on { i.ink } else { i.emphasis })
                .grow(1.0)
                .truncate(),
        );
        if it.thread_count > 1 {
            top =
                top.child(row().px(4.0).border(1.0, i.border).child(text(it.thread_count.to_string()).font(mono(size::XS)).color(i.muted)));
        }
        if m.flags.flagged {
            top = top.child(icon(&icons::STAR, 12.0).color(i.warning));
        }
        top = top.child(text(short_time(m.date, now)).font(mono(size::XS)).color(i.muted));
        let subject = if m.subject.is_empty() { "(no subject)".to_owned() } else { m.subject.clone() };
        let mut meta =
            row().gap(6.0).mt(4.0).center_y().child(text(format!("→ {}", it.account_email)).font(mono(size::XS)).color(i.icon).truncate());
        if m.has_attachments {
            meta = meta.child(icon(&icons::PAPERCLIP, 12.0).color(i.icon));
        }
        let body = col()
            .grow(1.0)
            .min_w(0.0)
            .gap(2.0)
            .child(top)
            .child(text(subject).font(sans(size::SM, 400.0)).color(if unread || on { i.emphasis } else { i.muted }).truncate())
            .child(text(m.snippet.clone()).font(sans(size::SM, 400.0)).color(i.muted).truncate())
            .child(meta);
        let id = m.id.clone();
        let r = row()
            .role("listitem")
            .label(format!("{}{}, {}", if unread { "Unread, " } else { "" }, m.from.as_ref().map(|f| f.display()).unwrap_or(""), m.subject))
            .focusable(true)
            .focus_selected(on)
            .w_full()
            .h(ROW_H)
            .gap(10.0)
            .pl(14.0)
            .pr(16.0)
            .pt(10.0)
            .pb(12.0)
            .fill(if on { i.accent_soft } else { i.surface })
            .hover_fill(if on { i.accent_soft } else { i.hover })
            .border_sides([0.0, 0.0, 1.0, 2.0], i.border)
            .on_press(move |s: &mut AppState| {
                if let Some(n) = s.items.iter().position(|it| it.meta.id == id) {
                    s.select(n);
                }
            })
            .child(el().size(6.0, 6.0).mt(7.0).radius(3.0).fill(if unread { i.accent } else { rune::Color::TRANSPARENT }))
            .child(body);
        // The account's hue as the 2 pt left rule; the selected row's rule is the accent.
        let r =
            r.child(el().pin(Some(0.0), Some(0.0), None, Some(0.0)).w(2.0).fill(if on { i.accent } else { account_hue(it.account_color) }));
        match header {
            Some(h) => col().w_full().h(ROW_H + HEADER_H).child(row().h(HEADER_H).px(16.0).pt(12.0).child(label(h, i.muted))).child(r),
            None => r,
        }
    })
}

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

fn list(s: &AppState, i: &Ink) -> El {
    let vis = s.visible();
    let n_unread = s.items.iter().filter(|it| it.meta.unread()).count() as u32;
    let mut dots = row().gap(8.0).center_y();
    for a in &s.accounts {
        dots = dots.child(account_dot(a.color, 8.0));
    }
    let n_acc = s.accounts.len();
    if let crate::state::Folder::Search(q) = &s.folder {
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
                    text(format!("{} unread · {n_acc} account{}", s.unread, if n_acc == 1 { "" } else { "s" }))
                        .font(mono(size::XS))
                        .color(i.muted),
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
                .child(chip(i, "Unread", Some(n_unread), false, s.unread_only).key("chip-unread").on_press(|s: &mut AppState| {
                    s.unread_only = !s.unread_only;
                }))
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
        let rows = col()
            .key("rows")
            .role("list")
            .label("Messages")
            .w_full()
            .growth(GrowthSpec::default())
            .virtual_rows(
                vis.len(),
                ROW_H,
                |s: &AppState, n| Cow::Owned(s.visible().get(n).map(|&k| s.items[k].meta.id.to_string()).unwrap_or_default()),
                |s: &AppState, n| match s.visible().get(n) {
                    Some(&k) => msg_row(s, k),
                    None => el(),
                },
            )
            .virtual_row_heights(|s: &AppState, n| {
                let v = s.visible();
                let now = now(s);
                let k = v.get(n).copied()?;
                let first = n == 0 || day_bucket(s.items[v[n - 1]].meta.date, now) != day_bucket(s.items[k].meta.date, now);
                Some(if first { ROW_H + HEADER_H } else { ROW_H })
            })
            .reveal_selected(true)
            .virtual_selected_row(s.selected_item().map(|it| it.meta.id.as_str()))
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

fn result_rows(s: &AppState) -> El {
    let vis = s.visible();
    col()
        .key("rows")
        .role("list")
        .label("Results")
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows(
            vis.len(),
            ROW_H,
            |s: &AppState, n| Cow::Owned(s.visible().get(n).map(|&k| s.items[k].meta.id.to_string()).unwrap_or_default()),
            |s: &AppState, n| match s.visible().get(n) {
                Some(&k) => msg_row(s, k),
                None => el(),
            },
        )
        .virtual_row_heights(|s: &AppState, n| {
            let v = s.visible();
            let now = now(s);
            let k = v.get(n).copied()?;
            let first = n == 0 || day_bucket(s.items[v[n - 1]].meta.date, now) != day_bucket(s.items[k].meta.date, now);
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
        col().key("list-scroll").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(result_rows(s))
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

// ───────────────────────────── reader ─────────────────────────────

fn earlier_row(i: &Ink, m: &MessageMeta, now: i64) -> El {
    let from = m.from.as_ref().map(|f| f.display().to_owned()).unwrap_or_default();
    let initials = m.from.as_ref().map(|f| f.initials()).unwrap_or_default();
    row()
        .w_full()
        .py(12.0)
        .gap(12.0)
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(avatar(i, &initials, 24.0))
        .child(text(from).font(sans(size::SM, 400.0)).color(i.emphasis).w(120.0).truncate())
        .child(text(m.snippet.clone()).font(sans(size::SM, 400.0)).color(i.muted).grow(1.0).truncate())
        .child(text(short_time(m.date, now)).font(mono(size::XS)).color(i.muted))
}

fn reader(s: &AppState, i: &Ink) -> El {
    let Some(it) = s.selected_item() else {
        return col()
            .key("reader")
            .grow(1.0)
            .min_w(0.0)
            .h_full()
            .center()
            .fill(i.surface)
            .child(icon(&icons::MARK, 32.0).color(i.border_strong))
            .child(text("No message selected").font(mono(size::SM)).color(i.muted).mt(12.0));
    };
    let m = &it.meta;
    let now = now(s);
    let provider = match s.account(&m.account) {
        Some(a) if a.provider == pm_core::ProviderKind::Graph => "Microsoft 365".to_owned(),
        Some(a) if a.provider == pm_core::ProviderKind::Resend => "Resend Inboxes".to_owned(),
        Some(a) => a.imap.as_ref().map(|im| format!("IMAP · {}", im.imap.host)).unwrap_or_default(),
        None => String::new(),
    };
    let from = m.from.clone().unwrap_or_else(|| pm_core::Address::new(None, ""));
    let to = m.to.first().map(|a| a.email.clone()).unwrap_or_else(|| it.account_email.clone());
    let route = row()
        .w_full()
        .mt(16.0)
        .py(10.0)
        .px(12.0)
        .gap(10.0)
        .center_y()
        .fill(i.subtle)
        .border(1.0, i.border)
        .child(account_dot(it.account_color, 8.0))
        .child(text("Landed in").font(sans(size::SM, 400.0)).color(i.text))
        .child(text(it.account_email.clone()).font(mono(size::SM)).color(i.emphasis))
        .child(text(format!("· {provider}")).font(sans(size::SM, 400.0)).color(i.text).truncate())
        .child(el().grow(1.0))
        .child(text(format!("replies as {}", it.account_email)).font(mono(size::XS)).color(i.muted).truncate());
    let mut earlier = col().w_full().mt(20.0).border_sides([1.0, 0.0, 0.0, 0.0], i.border);
    for e in &s.body.earlier {
        earlier = earlier.child(earlier_row(i, e, now));
    }
    let head = row()
        .w_full()
        .mt(if s.body.earlier.is_empty() { 20.0 } else { 0.0 })
        .py(20.0)
        .gap(12.0)
        .child(avatar(i, &from.initials(), 40.0))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    row()
                        .gap(8.0)
                        .center_y()
                        .child(text(from.display().to_owned()).font(sans(size::BASE, 600.0)).color(i.ink))
                        .child(text(from.email.clone()).font(sans(size::SM, 400.0)).color(i.muted).truncate()),
                )
                .child(text(format!("to {to}")).font(sans(size::SM, 400.0)).color(i.muted).truncate()),
        )
        .child(text(full_time(m.date, now)).font(mono(size::XS)).color(i.muted));
    let content: El = match (&s.body.html, &s.body.text) {
        // HTML mail: the sandboxed WKWebView is laid over this slot (see `main.rs`).
        (Some(_), _) if !rune::is_headless() => {
            el().key("reader-slot").role("document").label("Message body").w_full().grow(1.0).min_h(240.0).fill(theme_paper())
        }
        (_, Some(t)) => plain_body(i, t),
        _ => text("Loading message…").font(mono(size::XS)).color(i.muted).mt(8.0),
    };
    let blocked = (s.body.blocked_images > 0).then(|| {
        row().w_full().mb(12.0).gap(8.0).center_y().child(icon(&icons::SHIELD, 14.0).color(i.muted)).child(
            text(format!(
                "Blocked {} remote image{} that could track you",
                s.body.blocked_images,
                if s.body.blocked_images == 1 { "" } else { "s" }
            ))
            .font(mono(size::XS))
            .color(i.muted),
        )
    });
    let article = col()
        .key("reader-article")
        .w_full()
        .max_w(680.0)
        .grow(1.0)
        .min_h(0.0)
        .child(
            text(if m.subject.is_empty() { "(no subject)".to_owned() } else { m.subject.clone() })
                .key("reader-subject")
                .font(mono(size::XXL).tracking(-0.48).lh(31.0))
                .color(i.ink)
                .wrap(),
        )
        .child(route)
        .child(if s.body.earlier.is_empty() { el() } else { earlier })
        .child(head)
        .children(blocked)
        .child(content);
    col()
        .key("reader")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .fill(i.surface)
        .child(col().key("reader-scroll").w_full().grow(1.0).min_h(0.0).pt(28.0).px(40.0).pb(24.0).child(article))
}

/// HTML mail is authored for white paper; the reader slot is white until the webview covers it.
fn theme_paper() -> rune::Color {
    rune::Color::WHITE
}

fn plain_body(i: &Ink, t: &str) -> El {
    let mut c = col().key("reader-text").w_full().gap(16.0);
    for para in t.split("\n\n").map(str::trim).filter(|p| !p.is_empty()) {
        let quoted = para.lines().all(|l| l.trim_start().starts_with('>'));
        let body = para.lines().map(|l| l.trim_start_matches('>').trim_start()).collect::<Vec<_>>().join("\n");
        let t = text(body).font(sans(size::BASE, 400.0).lh(26.0)).color(if quoted { i.muted } else { i.emphasis }).wrap().selectable(true);
        c = c.child(if quoted { row().pl(12.0).border_sides([0.0, 0.0, 0.0, 2.0], i.border_strong).child(t) } else { t });
    }
    col().w_full().key("reader-text-scroll").grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(c)
}

/// "Fri, 4 Dec 2026 at 9:41", for reply attributions and forwarded headers.
pub fn long_time(ts: i64) -> String {
    let Ok(t) = time::OffsetDateTime::from_unix_timestamp(ts) else { return String::new() };
    let t = t.to_offset(time::UtcOffset::current_local_offset().unwrap_or(time::UtcOffset::UTC));
    format!("{}, {} {} {} at {}:{:02}", &t.weekday().to_string()[..3], t.day(), &t.month().to_string()[..3], t.year(), t.hour(), t.minute())
}

fn full_time(ts: i64, now: i64) -> String {
    let short = short_time(ts, now);
    if short.contains(':') { format!("Today {short}") } else { short }
}

// ───────────────────────────── status bar ─────────────────────────────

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

/// The 2 pt coverage bar under the list header while backfill runs.
fn coverage_bar(s: &AppState, i: &Ink) -> El {
    let c = &s.coverage;
    let Some(server) = c.server.filter(|n| *n > 0 && !c.complete && c.stored < *n) else {
        // Syncing with no count yet: the indeterminate sweep (canvas `StProgress`).
        if !s.syncing_accounts.is_empty() && !s.items.is_empty() {
            return parts::progress_sweep(i, "coverage", LIST_W);
        }
        return el();
    };
    let frac = (c.stored as f32 / server as f32).clamp(0.02, 1.0);
    row()
        .key("coverage")
        .role("progressbar")
        .label(coverage_label(c).unwrap_or_default())
        .w_full()
        .h(2.0)
        .fill(i.border)
        // `sync-bar-*`: the fill springs to each new fraction.
        .child(el().key("coverage-fill").h_full().w(LIST_W * frac).fill(i.accent).frame_motion(motion::spring(motion::PAGE)))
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

fn status(s: &AppState, i: &Ink) -> El {
    let syncing = !s.syncing_accounts.is_empty();
    let err = s.sync_errors.first();
    let (dot, left) = if let (Some((days, left)), None) = (s.offline, &s.notice) {
        (i.warning, format!("setup sync paused · offline {days} of 30 days{}", if left == 0 { " · connect to refresh limits" } else { "" }))
    } else if let Some((msg, bad)) = &s.notice {
        (if *bad { i.warning } else { i.accent }, msg.clone())
    } else if let Some((id, msg)) = err {
        let who = s.account(id).map(|a| a.label().to_owned()).unwrap_or_default();
        (i.warning, format!("{who}: {msg}"))
    } else if syncing {
        (i.accent, "syncing…".to_owned())
    } else {
        let ago = s.last_sync.and_then(|t| t.elapsed().ok()).map(|d| d.as_secs());
        let when = match ago {
            None => "not synced yet".into(),
            Some(0..=59) => "synced just now".into(),
            Some(n) if n < 3600 => format!("synced {}m ago", n / 60),
            Some(n) => format!("synced {}h ago", n / 3600),
        };
        let accts = format!("{} account{}", s.accounts.len(), if s.accounts.len() == 1 { "" } else { "s" });
        match coverage_label(&s.coverage) {
            Some(c) => (i.accent, c),
            None => (i.success, format!("{when} · {accts}")),
        }
    };
    // The only idle loops: the syncing dot breathes (`sync-glow`), the offline dot pulses (`qpulse`).
    let live = if s.offline.is_some() && s.notice.is_none() {
        Some(motion::PULSE_QUEUE)
    } else if s.notice.is_none() && err.is_none() && (syncing || coverage_label(&s.coverage).is_some()) {
        Some(motion::SYNC_GLOW)
    } else {
        None
    };
    let center = match s.selected_item() {
        Some(it) => format!("{} · replying as {}", s.folder_title(), it.account_email),
        None => s.folder_title(),
    };
    row()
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
                .child(status_dot(dot, live))
                .child(text(left).font(mono(size::XS)).color(i.muted).truncate()),
        )
        .child(text(center).font(mono(size::XS)).color(i.muted).truncate())
        .child(
            row()
                .grow(1.0)
                .min_w(0.0)
                .justify_end()
                .child(text("e archive · h snooze · z undo · ? shortcuts").font(mono(size::XS)).color(i.muted)),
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

    #[test]
    fn time_labels() {
        let now = 1_796_395_260; // Fri 4 Dec 2026 ~14:41 UTC
        assert!(short_time(now, now).contains(':'));
        assert_eq!(short_time(now - 3 * 86_400, now).len(), 3);
        assert!(short_time(now - 40 * 86_400, now).contains(' '));
        assert!(short_time(now - 400 * 86_400, now).starts_with("2025"));
    }
}
