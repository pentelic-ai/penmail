//! Floating popovers anchored inside Compose and docked inline reply:
//! - From identity picker (`ReadIdentityOption`, `reading-02`/`08`)
//! - Recipient autocomplete grouped by last-used account (`compose-02`)
//! - 2-column Schedule Send calendar with local recipient-online suggestion (`compose-04`)
//! - `;` Templates / snippets palette with `{{variable}}` preview & manager (`compose-05`)
//! - Signature toggle/picker menu.

use pm_core::Template;
use pm_core::compose::template_vars;
use rune::{Color, El, Icon, Key, KeyEvent, ScrollSpec, TextCase, TextEdit, col, el, icon, row, text, text_input};
use time::{Date, OffsetDateTime};

use crate::compose::{Compose, ComposeSurface, contact_recent_label, filter_templates};
use crate::icons;
use crate::motion::{self, Enter};
use crate::state::AppState;
use crate::theme::{Ink, LABEL, mono, sans, size};
use crate::ui::parts::{self, Size, Tone, account_dot, avatar, kbd};

use super::parts::{CHEVRON_LEFT, INFO};

/// From identity picker (`reading-02` / `compose-01`). `anchor_up` opens upwards from the docked
/// inline reply header; `false` opens downwards under the Compose window From row.
pub(super) fn from_menu(i: &Ink, c: &Compose, anchor_up: bool) -> El {
    let n = c.choices.len();
    let menu_bg = if i.is_dark() { i.subtle } else { i.surface };
    let chrome_bg = if i.is_dark() { i.bg } else { i.subtle };

    let header = row()
        .w_full()
        .py(7.0)
        .px(12.0)
        .justify_between()
        .center_y()
        .fill(chrome_bg)
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(
            text(format!("Send from · {n} identit{}", if n == 1 { "y" } else { "ies" }))
                .font(LABEL)
                .text_case(TextCase::Uppercase)
                .color(i.muted),
        )
        .child(text(if n > 1 { format!("Keys 1-{}", n.min(9)) } else { String::new() }).font(mono(size::XS)).color(i.muted));

    let mut rows = col().w_full().py(4.0);
    for (idx, ch) in c.choices.iter().enumerate() {
        let on = idx == c.from;
        let received_here = c.received_on.as_deref().is_some_and(|r| r.eq_ignore_ascii_case(&ch.address.email));
        let read_only = ch.is_shared && ch.send_mode == pm_core::SendMode::None;
        let email_color = if read_only {
            i.muted
        } else if on {
            i.ink
        } else {
            i.emphasis
        };
        let mut info_top = row()
            .grow(1.0)
            .min_w(0.0)
            .gap(8.0)
            .center_y()
            .child(text(ch.address.email.clone()).font(mono(size::XS)).color(email_color).truncate());
        if ch.is_shared {
            let suffix = match ch.send_mode {
                pm_core::SendMode::SendAs => None,
                pm_core::SendMode::OnBehalf => Some("· on behalf of you"),
                pm_core::SendMode::Unknown => Some("(send rights not checked)"),
                pm_core::SendMode::None => Some("(read only)"),
            };
            if let Some(suf) = suffix {
                info_top = info_top.child(text(suf).font(sans(size::XS, 400.0)).color(i.muted).truncate());
            }
        }
        if received_here {
            info_top = info_top.child(
                row()
                    .h(18.0)
                    .px(6.0)
                    .center_y()
                    .fill(i.accent_soft)
                    .border(1.0, i.accent.alpha(if i.is_dark() { 0.55 } else { 0.35 }))
                    .child(text("Received here").font(mono(size::XS)).color(i.accent)),
            );
        }
        let mut r = row()
            .key(format!("from-{idx}"))
            .role("menuitem")
            .label(format!("Send from {}", ch.address.email))
            .focusable(true)
            .w_full()
            .h(32.0)
            .px(12.0)
            .gap(10.0)
            .center_y()
            .fill(if on { i.accent_soft } else { Color::TRANSPARENT })
            .hover_fill(if on { i.accent_soft } else { i.hover })
            .border_sides([0.0, 0.0, 0.0, 2.0], if on { i.accent } else { Color::TRANSPARENT })
            .on_press(move |s: &mut AppState| s.pick_compose_from(idx))
            .child(row().w(10.0).center().child(account_dot(ch.color, 8.0)))
            .child(info_top)
            .child(text(ch.provider_label.clone()).font(sans(size::XS, 400.0)).color(i.muted).w(116.0).truncate())
            .child(row().w(16.0).center().child(if on { icon(&icons::CHECK, 14.0).color(i.accent) } else { el() }));
        if idx < 9 {
            r = r.child(kbd(i, &(idx + 1).to_string()));
        }
        rows = rows.child(r);
    }

    let mut box_col = col()
        .key("compose-from-menu")
        .role("menu")
        .label("Send from identity")
        .w(if anchor_up { 548.0 } else { 520.0 })
        .padding(1.0)
        .fill(menu_bg)
        .border(1.0, i.border_strong)
        .shadow(16.0, 36.0, i.shadow)
        .child(header)
        .child(rows);

    if let Some(rec) = &c.received_on {
        box_col = box_col.child(
            row()
                .w_full()
                .py(8.0)
                .px(12.0)
                .gap(8.0)
                .center_y()
                .fill(chrome_bg)
                .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
                .child(icon(&INFO, 14.0).color(i.accent))
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(4.0)
                        .items_start()
                        .child(text("Penmail picked this because the message was sent to").font(sans(size::XS, 400.0)).color(i.text).wrap())
                        .child(
                            row()
                                .px(5.0)
                                .py(1.0)
                                .fill(menu_bg)
                                .border(1.0, i.border)
                                .child(text(rec.clone()).font(mono(size::XS)).color(i.ink)),
                        ),
                ),
        );
    }

    let side = if anchor_up { rune::Side::Top } else { rune::Side::Bottom };
    let gap = if anchor_up { 10.0 } else { 6.0 };
    motion::menu_in(box_col.anchored("compose-from", side, rune::Align::Start, gap))
}

/// Recipient autocomplete popover (`compose-02`): grouped by last-used account with `CmpGroupHeader`,
/// `CmpContactRow`, and keyboard footer.
pub(super) fn autocomplete_popover(s: &AppState, i: &Ink, c: &Compose) -> Option<El> {
    let ac = c.autocomplete.as_ref()?;
    if ac.suggestions.is_empty() {
        return None;
    }
    let now = s.now_secs();
    let offset = s.snooze_offset();
    let mut list = col().w_full();
    let mut last_group: Option<String> = None;

    for (idx, item) in ac.suggestions.iter().enumerate() {
        let grp_key = item.from_email.clone();
        if last_group.as_deref() != Some(grp_key.as_str()) {
            let first = last_group.is_none();
            last_group = Some(grp_key.clone());
            let hdr_label = format!("Last talked via {}", item.from_email);
            let hdr = row()
                .w_full()
                .h(28.0)
                .px(12.0)
                .gap(8.0)
                .center_y()
                .fill(i.subtle)
                .border_sides([if first { 0.0 } else { 1.0 }, 0.0, 1.0, 0.0], i.border)
                .child(account_dot(item.from_color, 7.0))
                .child(text(hdr_label).font(LABEL).text_case(TextCase::Uppercase).color(i.text).grow(1.0).truncate())
                .child(text(item.provider.clone()).font(mono(size::XS)).color(i.muted));
            list = list.child(hdr);
        }

        let selected = idx == ac.selected;
        let addr = pm_core::Address::new(item.contact.name.as_deref(), item.contact.email.clone());
        let initials = addr.initials();
        let display = addr.display().to_owned();
        let recent = contact_recent_label(item.contact.last_seen, now, offset);
        let via = format!("via {}", item.from_email);

        let row_el = row()
            .key(format!("ac-row-{idx}"))
            .role("option")
            .label(format!("{display} {}", item.contact.email))
            .focusable(true)
            .w_full()
            .py(8.0)
            .px(12.0)
            .gap(10.0)
            .center_y()
            .fill(if selected { i.accent_soft } else { Color::TRANSPARENT })
            .hover_fill(if selected { i.accent_soft } else { i.hover })
            .border_sides([0.0, 0.0, 0.0, 2.0], if selected { i.accent } else { Color::TRANSPARENT })
            .on_press(move |s: &mut AppState| {
                let now = s.now_secs();
                let off = s.snooze_offset();
                let contacts = s.contacts.clone();
                if let Some(c) = s.compose.as_mut()
                    && c.pick_autocomplete(idx)
                {
                    c.refresh_schedule(now, off, &contacts);
                    c.refresh_from_hint(&contacts);
                }
            })
            .child(avatar(i, &initials, 24.0))
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(2.0)
                    .child(
                        row()
                            .gap(8.0)
                            .center_y()
                            .child(text(display).font(sans(size::SM, 500.0)).color(i.ink))
                            .child(text(item.contact.email.clone()).font(mono(size::XS)).color(i.muted).truncate()),
                    )
                    .child(
                        row()
                            .gap(6.0)
                            .center_y()
                            .child(account_dot(item.from_color, 6.0))
                            .child(text(via).font(mono(size::XS)).color(if selected { i.text } else { i.muted })),
                    ),
            )
            .child(text(recent).font(mono(size::XS)).color(i.muted));
        list = list.child(row_el);
    }

    let count = ac.suggestions.len();
    let footer = row()
        .w_full()
        .h(34.0)
        .px(12.0)
        .justify_between()
        .center_y()
        .fill(i.bg)
        .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
        .child(
            row()
                .gap(14.0)
                .center_y()
                .child(
                    row()
                        .gap(4.0)
                        .center_y()
                        .child(kbd(i, "↑"))
                        .child(kbd(i, "↓"))
                        .child(text("navigate").font(mono(size::XS)).color(i.muted)),
                )
                .child(row().gap(5.0).center_y().child(kbd(i, "↵")).child(text("select").font(mono(size::XS)).color(i.muted)))
                .child(row().gap(5.0).center_y().child(kbd(i, "Esc")).child(text("dismiss").font(mono(size::XS)).color(i.muted))),
        )
        .child(text(format!("{count} contact{}", if count == 1 { "" } else { "s" })).font(mono(size::XS)).color(i.muted));

    let top = match ac.field {
        crate::compose::RecipientField::To => 127.0,
        crate::compose::RecipientField::Cc => 171.0,
        crate::compose::RecipientField::Bcc => {
            if c.show_cc {
                215.0
            } else {
                171.0
            }
        }
    };

    Some(
        col()
            .key("compose-autocomplete")
            .pin(Some(88.0), Some(top), None, None)
            .w(568.0)
            .fill(i.surface)
            .border(1.0, i.border_strong)
            .shadow(12.0, 32.0, i.shadow)
            .enter(motion::lift(-4.0, 0.985), 0.160)
            .child(list)
            .child(footer),
    )
}

/// 2-column Schedule Send calendar popover (`compose-04`, key `"compose-later-menu"`).
/// Preserves keys `later-0`, `later-1`, ... on the quick presets for existing tests and keyboard flow.
pub(super) fn schedule_popover(s: &AppState, i: &Ink, c: &Compose) -> El {
    let now = s.now_secs();
    let offset = s.snooze_offset();
    let presets = crate::snooze::presets(now, offset);
    let holds = s.compose_provider_holds();
    let sched = &c.schedule;

    let header = row()
        .w_full()
        .h(36.0)
        .px(14.0)
        .justify_between()
        .center_y()
        .fill(i.bg)
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(text("Schedule send").font(LABEL).text_case(TextCase::Uppercase).color(i.emphasis))
        .child(row().gap(8.0).center_y().child(text(sched.header_summary()).font(mono(size::XS)).color(i.muted)).child(kbd(i, "⌘⇧L")));

    // Left column: Quick options + smart suggestion + timezone info.
    let mut left = col()
        .w(268.0)
        .border_sides([0.0, 1.0, 0.0, 0.0], i.border)
        .fill(i.surface)
        .child(text("Quick options").font(LABEL).text_case(TextCase::Uppercase).color(i.muted).pt(10.0).pb(6.0).px(14.0));

    for (idx, p) in presets.iter().take(3).enumerate() {
        let at = p.until;
        left = left.child(
            row()
                .key(format!("later-{idx}"))
                .role("menuitem")
                .label(format!("{} {}", p.label, p.when))
                .focusable(true)
                .w_full()
                .py(9.0)
                .px(14.0)
                .justify_between()
                .center_y()
                .hover_fill(i.hover)
                .border_sides([if idx == 0 { 0.0 } else { 1.0 }, 0.0, 0.0, 0.0], i.border)
                .on_press(move |s: &mut AppState| s.send_later(at))
                .child(text(p.label).font(sans(size::SM, 400.0)).color(i.emphasis))
                .child(text(p.when.clone()).font(mono(size::XS)).color(i.muted)),
        );
    }

    if let Some(smart) = &sched.smart {
        let on = sched.smart_selected;
        let smart_at = smart.at;
        let mut smart_row = row()
            .key("later-smart")
            .role("menuitem")
            .label(format!("When {} is usually online", smart.first_name))
            .focusable(true)
            .w_full()
            .py(10.0)
            .pl(14.0)
            .pr(14.0)
            .gap(10.0)
            .fill(if on { i.accent_soft } else { Color::TRANSPARENT })
            .hover_fill(if on { i.accent_soft } else { i.hover })
            .border_sides([1.0, 0.0, 1.0, 0.0], i.border)
            .on_press(move |s: &mut AppState| {
                let off = s.snooze_offset();
                let _ = smart_at;
                if let Some(c) = s.compose.as_mut() {
                    c.schedule.select_smart(off);
                }
            })
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(3.0)
                    .child(text(format!("When {} is usually online", smart.first_name)).font(sans(size::SM, 500.0)).color(i.ink))
                    .child(text(smart.their_time.clone()).font(mono(size::XS)).color(i.accent))
                    .child(text(smart.local_note.clone()).font(mono(size::XS)).color(i.muted)),
            )
            .child(if on { icon(&icons::CHECK, 15.0).color(i.accent).mt(2.0) } else { el() });
        if on {
            smart_row = smart_row.child(el().key("later-smart-rule").pin(Some(0.0), Some(0.0), None, Some(0.0)).w(2.0).fill(i.accent));
        }
        left = left.child(smart_row);
    }

    let caveat =
        if holds { format!("{} · sends with Mac off", sched.tz_short) } else { format!("{} · Mac must be awake (IMAP)", sched.tz_short) };
    left = left.child(el().grow(1.0)).child(
        col()
            .w_full()
            .py(10.0)
            .px(14.0)
            .gap(4.0)
            .fill(i.subtle)
            .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
            .child(
                row()
                    .gap(6.0)
                    .center_y()
                    .child(icon(&icons::GLOBE, 13.0).color(i.icon))
                    .child(text(sched.tz_name.clone()).font(mono(size::XS)).color(i.emphasis)),
            )
            .child(text(caveat).font(mono(size::XS)).color(i.muted).pl(19.0)),
    );

    // Right column: Month nav, 7-col square calendar grid, Time input + AM/PM.
    let nav_btn = |key: &'static str, lbl: &'static str, ic: &'static Icon, next: bool| {
        row()
            .key(key)
            .role("button")
            .label(lbl)
            .help(lbl)
            .focusable(true)
            .size(24.0, 24.0)
            .center()
            .hover_fill(i.hover)
            .border(1.0, i.border)
            .on_press(move |s: &mut AppState| {
                if let Some(c) = s.compose.as_mut() {
                    if next {
                        c.schedule.next_month();
                    } else {
                        c.schedule.prev_month();
                    }
                }
            })
            .child(icon(ic, 14.0).color(i.muted))
    };

    let month_hdr = row()
        .w_full()
        .justify_between()
        .center_y()
        .child(nav_btn("cal-prev", "Previous month", &CHEVRON_LEFT, false))
        .child(text(sched.month_label()).font(mono(size::SM)).color(i.ink))
        .child(nav_btn("cal-next", "Next month", &icons::CHEVRON_RIGHT, true));

    let mut wk_row = row().w_full().gap(2.0);
    for wd in ["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"] {
        wk_row = wk_row.child(row().grow(1.0).h(20.0).center().child(text(wd).font(mono(size::XS)).color(i.muted)));
    }

    let today: Date = OffsetDateTime::from_unix_timestamp(now).unwrap_or(OffsetDateTime::UNIX_EPOCH).to_offset(offset).date();
    let cells = sched.calendar_cells();
    let mut grid = col().w_full().gap(2.0);
    for week in cells.chunks(7) {
        let mut wrow = row().w_full().gap(2.0);
        for &(y, m, d, in_month) in week {
            let is_today = y == today.year() && m == (today.month() as u8) && d == today.day();
            let is_sel = in_month && y == sched.year && m == sched.month && d == sched.day;
            let cell = row()
                .key(format!("cal-{y}-{m}-{d}"))
                .role("button")
                .label(format!("{y}-{m:02}-{d:02}"))
                .focusable(in_month)
                .grow(1.0)
                .h(28.0)
                .center()
                .fill(if is_sel { i.accent } else { Color::TRANSPARENT })
                .hover_fill(if is_sel {
                    i.accent
                } else if in_month {
                    i.hover
                } else {
                    Color::TRANSPARENT
                })
                .border(1.0, if is_today && !is_sel { i.border_strong } else { Color::TRANSPARENT })
                .on_press(move |s: &mut AppState| {
                    if in_month && let Some(c) = s.compose.as_mut() {
                        c.schedule.select_day(y, m, d);
                    }
                })
                .child(text(d.to_string()).font(mono(size::XS)).color(if is_sel {
                    i.on_accent
                } else if !in_month {
                    i.muted
                } else if is_today {
                    i.ink
                } else {
                    i.emphasis
                }));
            wrow = wrow.child(cell);
        }
        grid = grid.child(wrow);
    }

    let time_box = row().h(28.0).w(68.0).px(8.0).center_y().fill(i.bg).border(1.0, i.border_strong).child(
        text_input(&sched.time_input, mono(size::SM))
            .single_line()
            .key("cal-time")
            .label("Schedule time")
            .caret_color(i.accent)
            .color(i.ink)
            .w_full()
            .on_edit(|s: &mut AppState| &mut s.compose.as_mut().expect("compose open").schedule.time_input)
            .on_input_key(|s: &mut AppState, ev: &KeyEvent, _| {
                if let Some(c) = s.compose.as_mut() {
                    c.schedule.sync_time_from_input();
                }
                if ev.key == Key::Enter {
                    if let Some(at) = s.compose.as_ref().and_then(|c| c.schedule.selected_timestamp(s.snooze_offset())) {
                        s.send_later(at);
                    }
                    return true;
                }
                false
            }),
    );

    let ampm_btn = |key: &'static str, lbl: &'static str, is_pm: bool, active: bool| {
        row()
            .key(key)
            .role("button")
            .label(lbl)
            .focusable(true)
            .h(28.0)
            .px(8.0)
            .center()
            .fill(if active { i.hover } else { Color::TRANSPARENT })
            .border_sides([0.0, 0.0, 0.0, if is_pm { 1.0 } else { 0.0 }], i.border)
            .on_press(move |s: &mut AppState| {
                if let Some(c) = s.compose.as_mut() {
                    c.schedule.pm = is_pm;
                    c.schedule.smart_selected = false;
                }
            })
            .child(text(lbl).font(mono(size::XS)).color(if active { i.ink } else { i.muted }))
    };

    let time_row = row()
        .w_full()
        .pt(8.0)
        .justify_between()
        .center_y()
        .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
        .child(text("Time").font(LABEL).text_case(TextCase::Uppercase).color(i.muted))
        .child(
            row().gap(6.0).center_y().child(time_box).child(
                row()
                    .fill(i.bg)
                    .border(1.0, i.border)
                    .child(ampm_btn("cal-am", "AM", false, !sched.pm))
                    .child(ampm_btn("cal-pm", "PM", true, sched.pm)),
            ),
        );

    let right =
        col().grow(1.0).min_w(0.0).py(12.0).px(14.0).gap(8.0).fill(i.surface).child(month_hdr).child(wk_row).child(grid).child(time_row);

    let footer = row()
        .w_full()
        .h(42.0)
        .px(14.0)
        .justify_between()
        .center_y()
        .fill(i.bg)
        .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
        .child(parts::button(i, "cal-cancel", "Cancel", None, Tone::Quiet, Size::Sm).on_press(|s: &mut AppState| {
            if let Some(c) = s.compose.as_mut() {
                c.later_open = false;
            }
        }))
        .child(parts::button(i, "cal-submit", "Schedule send", Some("⌘ ↵"), Tone::Ink, Size::Sm).on_press(|s: &mut AppState| {
            let off = s.snooze_offset();
            if let Some(c) = s.compose.as_mut() {
                c.schedule.sync_time_from_input();
            }
            let at = s.compose.as_ref().and_then(|c| c.schedule.selected_timestamp(off));
            if let Some(at) = at {
                s.send_later(at);
            }
        }));

    let bottom = if c.surface == ComposeSurface::Inline { 46.0 } else { 54.0 };
    let right_pin = if c.surface == ComposeSurface::Inline { 12.0 } else { 20.0 };

    col()
        .key("compose-later-menu")
        .pin(None, None, Some(right_pin), Some(bottom))
        .w(580.0)
        .fill(i.surface)
        .border(1.0, i.border_strong)
        .shadow(12.0, 32.0, i.shadow)
        .enter(motion::lift(6.0, 0.985), 0.180)
        .child(header)
        .child(row().w_full().child(left).child(right))
        .child(footer)
}

/// `;` Templates / snippets palette (`compose-05`, 720×308) with live variable chips, recipient
/// auto-fill indicator, and inline create/edit/delete manager (`⌘⇧T`).
pub(super) fn templates_popover(s: &AppState, i: &Ink, c: &Compose) -> El {
    let matches = filter_templates(&s.templates, &c.templates.query.text);
    let sel_idx = if matches.is_empty() { 0 } else { c.templates.selected.min(matches.len() - 1) };
    let active = matches.get(sel_idx).copied();

    // Top search bar
    let search_bar = row()
        .w_full()
        .h(36.0)
        .px(12.0)
        .gap(10.0)
        .center_y()
        .fill(i.bg)
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(
            row().size(20.0, 20.0).center().fill(i.accent_soft).border(1.0, i.accent).child(text(";").font(mono(size::XS)).color(i.accent)),
        )
        .child(
            text_input(&c.templates.query, sans(size::SM, 400.0))
                .single_line()
                .key("tpl-query")
                .label("Filter templates")
                .placeholder("Filter snippets & templates by name or shortcut", i.muted)
                .caret_color(i.accent)
                .color(i.ink)
                .grow(1.0)
                .min_w(0.0)
                .on_edit(|s: &mut AppState| &mut s.compose.as_mut().expect("compose open").templates.query)
                .on_input_key(|s: &mut AppState, ev: &KeyEvent, _| tpl_query_key(s, ev)),
        )
        .child(
            text(format!("{} template{}", matches.len(), if matches.len() == 1 { "" } else { "s" })).font(mono(size::XS)).color(i.muted),
        );

    // Left list (256 pt)
    let mut list_col = col().w(256.0).h_full().min_h(0.0).border_sides([0.0, 1.0, 0.0, 0.0], i.border).fill(i.surface).child(
        row()
            .w_full()
            .pt(8.0)
            .pb(4.0)
            .px(12.0)
            .justify_between()
            .center_y()
            .child(text("Snippets").font(LABEL).text_case(TextCase::Uppercase).color(i.muted))
            .child(
                row()
                    .key("tpl-new")
                    .role("button")
                    .label("New template")
                    .focusable(true)
                    .px(5.0)
                    .h(18.0)
                    .center()
                    .hover_fill(i.hover)
                    .on_press(|s: &mut AppState| {
                        if let Some(c) = s.compose.as_mut() {
                            c.templates.managing = true;
                            c.templates.edit_id = None;
                            c.templates.edit_title = TextEdit::new("");
                            c.templates.edit_shortcut = TextEdit::new(";");
                            c.templates.edit_body = TextEdit::new("").with_return_inserts_newline(true);
                        }
                    })
                    .child(text("+ New").font(mono(size::XS)).color(i.accent)),
            ),
    );

    let mut rows_wrap = col().w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false });
    for (idx, tpl) in matches.iter().enumerate() {
        let on = idx == sel_idx && !c.templates.managing;
        let vars = template_vars(&tpl.body).len();
        let meta = if vars == 0 { String::new() } else { format!("{vars} var{}", if vars == 1 { "" } else { "s" }) };
        let tpl_owned = (*tpl).clone();
        rows_wrap = rows_wrap.child(
            row()
                .key(format!("tpl-row-{idx}"))
                .role("option")
                .label(format!("{} {}", tpl.title, tpl.shortcut))
                .focusable(true)
                .w_full()
                .py(7.0)
                .px(12.0)
                .gap(8.0)
                .justify_between()
                .center_y()
                .fill(if on { i.accent_soft } else { Color::TRANSPARENT })
                .hover_fill(if on { i.accent_soft } else { i.hover })
                .border_sides([0.0, 0.0, 0.0, 2.0], if on { i.accent } else { Color::TRANSPARENT })
                .on_press(move |s: &mut AppState| {
                    if let Some(c) = s.compose.as_mut() {
                        if c.templates.managing {
                            c.templates.edit_id = Some(tpl_owned.id.clone());
                            c.templates.edit_title = TextEdit::new(tpl_owned.title.clone());
                            c.templates.edit_shortcut = TextEdit::new(tpl_owned.shortcut.clone());
                            c.templates.edit_body = TextEdit::new(tpl_owned.body.clone()).with_return_inserts_newline(true);
                        } else if c.templates.selected == idx {
                            c.insert_template(&tpl_owned);
                        } else {
                            c.templates.selected = idx;
                        }
                    }
                })
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(
                            text(tpl.title.clone())
                                .font(sans(size::SM, if on { 500.0 } else { 400.0 }))
                                .color(if on { i.ink } else { i.emphasis })
                                .truncate(),
                        )
                        .child(text(tpl.shortcut.clone()).font(mono(size::XS)).color(if on { i.accent } else { i.muted })),
                )
                .child(text(meta).font(mono(size::XS)).color(i.muted)),
        );
    }
    list_col = list_col.child(rows_wrap);

    // Right pane: either template preview or template editor (manage mode).
    let right_col = if c.templates.managing {
        let mut form = col()
            .grow(1.0)
            .min_w(0.0)
            .py(10.0)
            .px(14.0)
            .gap(8.0)
            .fill(i.surface)
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .child(
                        row().grow(1.0).h(26.0).px(8.0).center_y().fill(i.bg).border(1.0, i.border).child(
                            text_input(&c.templates.edit_title, sans(size::SM, 400.0))
                                .single_line()
                                .key("tpl-edit-title")
                                .placeholder("Template title", i.muted)
                                .caret_color(i.accent)
                                .color(i.ink)
                                .w_full()
                                .on_edit(|s: &mut AppState| &mut s.compose.as_mut().expect("compose open").templates.edit_title),
                        ),
                    )
                    .child(
                        row().w(110.0).h(26.0).px(8.0).center_y().fill(i.bg).border(1.0, i.border).child(
                            text_input(&c.templates.edit_shortcut, mono(size::XS))
                                .single_line()
                                .key("tpl-edit-shortcut")
                                .placeholder(";short", i.muted)
                                .caret_color(i.accent)
                                .color(i.accent)
                                .w_full()
                                .on_edit(|s: &mut AppState| &mut s.compose.as_mut().expect("compose open").templates.edit_shortcut),
                        ),
                    ),
            )
            .child(
                col().grow(1.0).w_full().padding(8.0).fill(i.bg).border(1.0, i.border).child(
                    text_input(&c.templates.edit_body, sans(size::SM, 400.0))
                        .key("tpl-edit-body")
                        .placeholder("Hi {{first_name}},\n\nBody text...", i.muted)
                        .caret_color(i.accent)
                        .color(i.emphasis)
                        .w_full()
                        .grow(1.0)
                        .on_edit(|s: &mut AppState| &mut s.compose.as_mut().expect("compose open").templates.edit_body),
                ),
            );
        let mut btns = row().w_full().justify_end().gap(8.0);
        if let Some(edit_id) = c.templates.edit_id.clone() {
            btns = btns.child(parts::button(i, "tpl-delete", "Delete", None, Tone::Danger, Size::Sm).on_press(move |s: &mut AppState| {
                s.delete_template(&edit_id);
                if let Some(c) = s.compose.as_mut() {
                    c.templates.managing = false;
                    c.templates.edit_id = None;
                }
            }));
        }
        btns = btns
            .child(parts::button(i, "tpl-cancel", "Cancel", None, Tone::Quiet, Size::Sm).on_press(|s: &mut AppState| {
                if let Some(c) = s.compose.as_mut() {
                    c.templates.managing = false;
                }
            }))
            .child(parts::button(i, "tpl-save", "Save template", None, Tone::Ink, Size::Sm).on_press(|s: &mut AppState| {
                let now = s.now_secs();
                let tpl = s.compose.as_ref().and_then(|c| {
                    let title = c.templates.edit_title.text.trim();
                    let body = c.templates.edit_body.text.trim();
                    if title.is_empty() || body.is_empty() {
                        return None;
                    }
                    let raw_sc = c.templates.edit_shortcut.text.trim();
                    let shortcut = if raw_sc.starts_with(';') { raw_sc.to_owned() } else { format!(";{raw_sc}") };
                    let id = c.templates.edit_id.clone().unwrap_or_else(|| format!("tpl-{}", crate::compose::new_id()));
                    Some(Template { id, title: title.to_owned(), shortcut, body: body.to_owned(), updated_at: now })
                });
                if let Some(tpl) = tpl {
                    s.save_template(tpl);
                    if let Some(c) = s.compose.as_mut() {
                        c.templates.managing = false;
                        c.templates.edit_id = None;
                    }
                }
            }));
        form = form.child(btns);
        form
    } else if let Some(tpl) = active {
        let vars = template_vars(&tpl.body);
        let mut var_strip = row()
            .w_full()
            .min_w(0.0)
            .gap(6.0)
            .center_y()
            .flex_wrap()
            .child(text("Vars").font(LABEL).text_case(TextCase::Uppercase).color(i.muted).mr(2.0));
        for v in &vars {
            var_strip = var_strip.child(
                row()
                    .h(20.0)
                    .px(5.0)
                    .center_y()
                    .fill(i.subtle)
                    .border(1.0, i.border)
                    .child(text(format!("{{{{{v}}}}}")).font(mono(size::XS)).color(i.text)),
            );
        }

        let mut body_preview = col().grow(1.0).w_full().min_w(0.0).py(8.0).px(12.0).gap(6.0).fill(i.bg).border(1.0, i.border);
        for para in tpl.body.split("\n\n").filter(|p| !p.trim().is_empty()) {
            body_preview = body_preview.child(render_template_para(i, para.trim()));
        }

        let rec_first = c.primary_recipient().map(|a| a.display().split_whitespace().next().unwrap_or(a.display()).to_owned());
        let autofill = (vars.iter().any(|v| v == "first_name") && rec_first.is_some()).then(|| {
            let first = rec_first.unwrap_or_default();
            row()
                .gap(6.0)
                .center_y()
                .child(icon(&icons::CHECK, 13.0).color(i.success))
                .child(text("Auto-fills").font(mono(size::XS)).color(i.muted))
                .child(text("{{first_name}}").font(mono(size::XS)).color(i.success))
                .child(text("from recipient").font(mono(size::XS)).color(i.muted))
                .child(text(first).font(mono(size::XS)).color(i.emphasis))
        });

        let tpl_insert = tpl.clone();
        col()
            .grow(1.0)
            .min_w(0.0)
            .py(10.0)
            .px(16.0)
            .gap(8.0)
            .fill(i.surface)
            .child(
                row().w_full().justify_between().center_y().child(text(tpl.title.clone()).font(mono(size::SM)).color(i.ink)).child(
                    row().gap(8.0).center_y().child(text(tpl.shortcut.clone()).font(mono(size::XS)).color(i.accent)).child(
                        row()
                            .key("tpl-insert-btn")
                            .role("button")
                            .label("Insert template")
                            .focusable(true)
                            .h(20.0)
                            .px(6.0)
                            .center()
                            .fill(i.accent_soft)
                            .border(1.0, i.accent)
                            .on_press(move |s: &mut AppState| {
                                if let Some(c) = s.compose.as_mut() {
                                    c.insert_template(&tpl_insert);
                                }
                            })
                            .child(text("Insert").font(mono(size::XS)).color(i.accent)),
                    ),
                ),
            )
            .children((!vars.is_empty()).then_some(var_strip))
            .child(body_preview)
            .children(autofill)
    } else {
        col().grow(1.0).center().fill(i.surface).child(text("No matching templates").font(mono(size::XS)).color(i.muted))
    };

    let footer = row()
        .w_full()
        .h(32.0)
        .px(12.0)
        .justify_between()
        .center_y()
        .fill(i.bg)
        .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
        .child(
            row()
                .gap(12.0)
                .center_y()
                .child(
                    row()
                        .gap(4.0)
                        .center_y()
                        .child(kbd(i, "↑"))
                        .child(kbd(i, "↓"))
                        .child(text("select").font(mono(size::XS)).color(i.muted)),
                )
                .child(row().gap(5.0).center_y().child(kbd(i, "↵")).child(text("insert").font(mono(size::XS)).color(i.muted)))
                .child(row().gap(5.0).center_y().child(kbd(i, "⇥")).child(text("next variable").font(mono(size::XS)).color(i.muted)))
                .child(row().gap(5.0).center_y().child(kbd(i, "Esc")).child(text("dismiss").font(mono(size::XS)).color(i.muted))),
        )
        .child(
            row()
                .key("tpl-manage-toggle")
                .role("button")
                .label("Manage templates")
                .focusable(true)
                .gap(5.0)
                .center_y()
                .on_press(|s: &mut AppState| {
                    if let Some(c) = s.compose.as_mut() {
                        c.templates.managing = !c.templates.managing;
                    }
                })
                .child(kbd(i, "⌘⇧T"))
                .child(text("manage").font(mono(size::XS)).color(i.muted)),
        );

    col()
        .key("compose-templates")
        .pin(Some(20.0), Some(272.0), None, None)
        .size(720.0, 308.0)
        .fill(i.surface)
        .border(1.0, i.border_strong)
        .shadow(12.0, 32.0, i.shadow)
        .enter(motion::lift(-4.0, 0.985), 0.160)
        .child(search_bar)
        .child(row().w_full().grow(1.0).min_h(0.0).child(list_col).child(right_col))
        .child(footer)
}

fn render_template_para(i: &Ink, para: &str) -> El {
    if !para.contains("{{") {
        return text(para.to_owned()).font(sans(size::SM, 400.0).lh(22.0)).color(i.text).wrap();
    }
    let mut line = row().w_full().min_w(0.0).flex_wrap().gap(4.0).center_y();
    let mut rest = para;
    while let Some(s) = rest.find("{{") {
        if s > 0 {
            for word in rest[..s].split_whitespace() {
                line = line.child(text(word.to_owned()).font(sans(size::SM, 400.0).lh(22.0)).color(i.emphasis));
            }
        }
        let after = &rest[s + 2..];
        if let Some(e) = after.find("}}") {
            let token = format!("{{{{{}}}}}", &after[..e]);
            line = line.child(
                row()
                    .h(20.0)
                    .px(5.0)
                    .center_y()
                    .fill(i.accent_soft)
                    .border(1.0, i.accent)
                    .child(text(token).font(mono(size::XS)).color(i.accent)),
            );
            rest = &after[e + 2..];
        } else {
            for word in rest[s..].split_whitespace() {
                line = line.child(text(word.to_owned()).font(sans(size::SM, 400.0).lh(22.0)).color(i.emphasis));
            }
            rest = "";
            break;
        }
    }
    if !rest.is_empty() {
        for word in rest.split_whitespace() {
            line = line.child(text(word.to_owned()).font(sans(size::SM, 400.0).lh(22.0)).color(i.emphasis));
        }
    }
    line
}

fn tpl_query_key(s: &mut AppState, ev: &KeyEvent) -> bool {
    let matches: Vec<Template> = s
        .compose
        .as_ref()
        .map(|c| filter_templates(&s.templates, &c.templates.query.text).into_iter().cloned().collect())
        .unwrap_or_default();
    match ev.key {
        Key::Down => {
            if let Some(c) = s.compose.as_mut()
                && !matches.is_empty()
            {
                c.templates.selected = (c.templates.selected + 1).min(matches.len() - 1);
            }
            true
        }
        Key::Up => {
            if let Some(c) = s.compose.as_mut() {
                c.templates.selected = c.templates.selected.saturating_sub(1);
            }
            true
        }
        Key::Enter => {
            if let Some(c) = s.compose.as_mut()
                && let Some(tpl) = matches.get(c.templates.selected.min(matches.len().saturating_sub(1)))
            {
                c.insert_template(tpl);
            }
            true
        }
        Key::Escape => {
            if let Some(c) = s.compose.as_mut() {
                c.templates.open = false;
                c.templates.managing = false;
            }
            true
        }
        _ => false,
    }
}

/// Compact signature popover anchored above the bottom-bar `Sig · <name>` button.
pub(super) fn signature_menu(i: &Ink, c: &Compose) -> El {
    let active_lbl = c.choice().map(|ch| ch.sig_label.clone()).unwrap_or_else(|| "Default".into());
    col()
        .key("compose-sig-menu")
        .pin(Some(82.0), None, None, Some(52.0))
        .w(220.0)
        .py(4.0)
        .fill(i.subtle)
        .border(1.0, i.border_strong)
        .shadow(10.0, 24.0, i.shadow)
        .enter(motion::lift(6.0, 0.985), 0.160)
        .child(
            row()
                .key("sig-on")
                .role("menuitem")
                .label("Use account signature")
                .focusable(true)
                .w_full()
                .h(30.0)
                .px(12.0)
                .justify_between()
                .center_y()
                .fill(if c.sig_enabled { i.accent_soft } else { Color::TRANSPARENT })
                .hover_fill(i.hover)
                .on_press(|s: &mut AppState| {
                    if let Some(c) = s.compose.as_mut() {
                        c.sig_enabled = true;
                        c.sig_open = false;
                    }
                })
                .child(text(format!("{active_lbl} (auto)")).font(sans(size::SM, 400.0)).color(i.ink))
                .child(if c.sig_enabled { icon(&icons::CHECK, 14.0).color(i.accent) } else { el() }),
        )
        .child(
            row()
                .key("sig-off")
                .role("menuitem")
                .label("No signature")
                .focusable(true)
                .w_full()
                .h(30.0)
                .px(12.0)
                .justify_between()
                .center_y()
                .fill(if !c.sig_enabled { i.accent_soft } else { Color::TRANSPARENT })
                .hover_fill(i.hover)
                .on_press(|s: &mut AppState| {
                    if let Some(c) = s.compose.as_mut() {
                        c.sig_enabled = false;
                        c.sig_open = false;
                    }
                })
                .child(text("No signature").font(sans(size::SM, 400.0)).color(i.emphasis))
                .child(if !c.sig_enabled { icon(&icons::CHECK, 14.0).color(i.accent) } else { el() }),
        )
}

/// The follow-up reminder picker (Plus, lead decision 6), anchored over the footer's bell.
pub(super) fn follow_up_menu(s: &AppState, i: &Ink, c: &Compose) -> El {
    let plus = s.me.as_ref().is_some_and(|m| m.is_plus());
    let mut list = col()
        .key("compose-follow-up-menu")
        .role("listbox")
        .label("Follow-up reminder")
        .w(300.0)
        .fill(i.bg)
        .border(1.0, i.border_strong)
        .shadow(16.0, 40.0, i.shadow)
        .anchored("compose-follow-up", rune::Side::Top, rune::Align::End, 12.0)
        .enter(motion::lift(6.0, 0.985), 0.180)
        .child(
            row()
                .w_full()
                .h(32.0)
                .px(14.0)
                .center_y()
                .justify_between()
                .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                .child(text("Remind if no reply").font(LABEL).text_case(TextCase::Uppercase).color(i.muted))
                .child(if plus {
                    text("esc").font(mono(size::XS)).color(i.muted)
                } else {
                    row().h(18.0).px(6.0).center().border(1.0, i.accent).child(text("Plus").font(mono(size::XS)).color(i.accent))
                }),
        );
    let choices: &[(Option<u32>, &str, &str)] = &[
        (None, "Off", ""),
        (Some(1), "If no reply in 1 day", "24h"),
        (Some(2), "If no reply in 2 days", "2d"),
        (Some(3), "If no reply in 3 days", "3d"),
        (Some(5), "If no reply in 5 days", "5d"),
        (Some(7), "If no reply in 7 days", "1w"),
        (Some(14), "If no reply in 14 days", "2w"),
    ];
    for (n, &(days, title, detail)) in choices.iter().enumerate() {
        let active = c.follow_up_days == days;
        let ic = if days.is_none() { &icons::MINUS } else { &icons::BELL };
        list = list.child(
            row()
                .key(format!("follow-up-opt-{n}"))
                .role("option")
                .label(title)
                .focusable(true)
                .w_full()
                .h(30.0)
                .px(14.0)
                .gap(10.0)
                .center_y()
                .fill(if active { i.accent_soft } else { Color::TRANSPARENT })
                .hover_fill(if active { i.accent_soft } else { i.hover })
                .border_sides([0.0, 0.0, 0.0, 2.0], if active { i.accent } else { Color::TRANSPARENT })
                .on_press(move |s: &mut AppState| s.set_compose_follow_up(days))
                .child(icon(ic, 14.0).color(if active { i.accent } else { i.muted }))
                .child(text(title).font(sans(size::SM, 400.0)).color(if active { i.ink } else { i.emphasis }).grow(1.0))
                .child(text(detail).font(mono(size::XS)).color(i.muted)),
        );
    }
    list.child(
        col().w_full().px(14.0).py(10.0).border_sides([1.0, 0.0, 0.0, 0.0], i.border).child(
            text("Resurfaces unread in your inbox if nobody replies by then. Cancels automatically when a reply lands.")
                .font(sans(size::XS, 400.0).lh(16.0))
                .color(i.muted)
                .wrap()
                .w(272.0),
        ),
    )
}
