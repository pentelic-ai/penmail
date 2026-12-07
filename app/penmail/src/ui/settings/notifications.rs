//! Settings > Notifications (`settings-04-notifications`):
//! - Live macOS notification banner preview + "Send test banner"
//! - Delivery & sound (Needs reply filter, sound preview + picker)
//! - Quiet hours (schedule pickers, toggle, 24-hour timeline bar with live now indicator)
//! - Split grid: Per-account notification levels (left) + VIP senders with quiet override (right)
//! - Dock badge & Menu Bar Extra preferences

use rune::{Color, El, Icon, Key, KeyEvent, PopupAnchor, PopupMenu, Shape, TextEdit, Tx, col, el, icon, row, text, text_input};

use crate::icons;
use crate::macos::notify::{self, AccountNotifyLevel, DockBadgeMode, NotifySound, VipSender};
use crate::motion::{self, Enter};
use crate::state::AppState;
use crate::theme::{Ink, mono, sans, size};
use crate::ui::parts::{Size, Tone, account_dot, avatar, button, kbd, label, toggle};

static SPEAKER: Icon = Icon {
    name: "pm-speaker",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><polygon points="11 5 6 9 2 9 2 15 6 15 11 19 11 5"/><path d="M15.54 8.46a5 5 0 0 1 0 7.07"/></g>"#,
};

static USER_PLUS: Icon = Icon {
    name: "pm-user-plus",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2"/><circle cx="9" cy="7" r="4"/><line x1="19" x2="19" y1="8" y2="14"/><line x1="22" x2="16" y1="11" y2="11"/></g>"#,
};

const QUIET_START_CHOICES: &[u16] =
    &[18 * 60, 19 * 60, 20 * 60, 20 * 60 + 30, 21 * 60, 21 * 60 + 30, 22 * 60, 22 * 60 + 30, 23 * 60, 23 * 60 + 30];

const QUIET_END_CHOICES: &[u16] = &[5 * 60, 6 * 60, 6 * 60 + 30, 7 * 60, 7 * 60 + 30, 8 * 60, 8 * 60 + 30, 9 * 60, 9 * 60 + 30, 10 * 60];

pub(super) fn notifications(s: &AppState, i: &Ink) -> El {
    let prefs = &s.macos.notify;
    let now_mins = if s.sample { 9 * 60 + 41 } else { notify::current_local_mins() };
    let header = header_bar(i);
    let preview = banner_preview(s, i);
    let delivery = delivery_section(s, i);
    let quiet = quiet_hours_section(prefs, now_mins, i);
    let split = row()
        .w_full()
        .gap(0.0)
        .child(per_account_section(s, i).grow(1.22).min_w(0.0).pr(24.0))
        .child(vip_section(s, i).grow(1.0).min_w(0.0).pl(24.0).border_sides([0.0, 0.0, 0.0, 1.0], i.border));
    let system_extra = dock_and_menubar_section(s, i);

    col()
        .key("set-notifications-page")
        .w_full()
        .gap(12.0)
        .child(header)
        .child(preview)
        .child(delivery)
        .child(quiet)
        .child(split)
        .child(system_extra)
}

fn header_bar(i: &Ink) -> El {
    let send_test = button(i, "notify-send-test", "Send test banner", None, Tone::Ghost, Size::Sm).on_press(|s: &mut AppState| {
        s.macos.test_banner_seq += 1;
        let sent = notify::post_test_banner(&s.macos.notify);
        s.notice = Some((
            if sent {
                "Sent test notification banner to Notification Center".into()
            } else {
                "Test banner previewed (system banners deliver from Penmail.app)".into()
            },
            false,
        ));
    });
    row()
        .w_full()
        .pb(14.0)
        .gap(20.0)
        .items_end()
        .justify_between()
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(
            col().grow(1.0).min_w(0.0).gap(4.0).child(text("Notifications").font(mono(size::XXL).tracking(-0.48)).color(i.ink)).child(
                text("Filter noise down to messages that need a reply, schedule quiet hours, and tune per-account alerts.")
                    .font(sans(size::SM, 400.0))
                    .color(i.muted)
                    .wrap(),
            ),
        )
        .child(send_test)
}

fn sec_head_compact(i: &Ink, title: &str, meta: &str) -> El {
    row()
        .w_full()
        .pt(6.0)
        .pb(7.0)
        .gap(12.0)
        .justify_between()
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(label(title, i.muted).shrink_by(0.0))
        .child(text(meta).font(mono(size::XS)).color(i.muted).truncate())
}

fn dense_row(i: &Ink, title: &str, desc: &str, control: El) -> El {
    row()
        .w_full()
        .py(7.0)
        .gap(16.0)
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(text(title).font(sans(size::MD, 500.0)).color(i.emphasis).truncate())
                .child(text(desc).font(sans(size::XS, 400.0).lh(16.0)).color(i.muted).wrap()),
        )
        .child(control)
}

fn select_button(i: &Ink, key: &str, value: &str, is_mono: bool, min_w: f32) -> El {
    let font = if is_mono { mono(size::XS) } else { sans(size::SM, 400.0) };
    row()
        .key(key)
        .role("button")
        .label(value)
        .focusable(true)
        .h(26.0)
        .min_w(min_w)
        .px(9.0)
        .gap(8.0)
        .center_y()
        .justify_between()
        .fill(i.subtle)
        .hover_fill(i.hover)
        .border(1.0, i.border)
        .child(text(value).font(font).color(i.emphasis))
        .child(icon(&icons::CHEVRON_DOWN, 12.0).color(i.icon))
}

/// Live macOS Notification Banner Preview card (`settings-04-notifications.html` lines 117-153).
fn banner_preview(s: &AppState, i: &Ink) -> El {
    let prefs = &s.macos.notify;
    let route_shown = prefs.show_route_in_banner;
    let left = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(5.0)
        .child(
            row()
                .w_full()
                .min_w(0.0)
                .gap(7.0)
                .center_y()
                .child(icon(&icons::BELL, 14.0).color(i.muted).shrink_by(0.0))
                .child(label("Live macOS banner preview", i.emphasis).grow(1.0).min_w(0.0).wrap()),
        )
        .child(
            text("Shows sender, subject, receiving mailbox dot, and thread snippet in macOS Notification Center.")
                .font(sans(size::SM, 400.0).lh(18.0))
                .color(i.muted)
                .wrap(),
        )
        .child(
            row()
                .w_full()
                .min_w(0.0)
                .gaps(4.0, 8.0)
                .mt(2.0)
                .center_y()
                .flex_wrap()
                .child(text("Style ").font(mono(size::XS)).color(i.muted))
                .child(text("Banner").font(mono(size::XS)).color(i.emphasis))
                .child(text("·").font(mono(size::XS)).color(i.muted))
                .child(text("Sound ").font(mono(size::XS)).color(i.muted))
                .child(text(prefs.sound.label()).font(mono(size::XS)).color(i.emphasis))
                .child(text("·").font(mono(size::XS)).color(i.muted))
                .child(text("Account dot ").font(mono(size::XS)).color(i.muted))
                .child(text(if route_shown { "Shown" } else { "Hidden" }).font(mono(size::XS)).color(i.emphasis)),
        );

    let app_tile = row().size(36.0, 36.0).radius(8.0).center().fill(i.ink).child(icon(&icons::MARK, 18.0).color(i.on_ink));

    let mut banner_body = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(2.0)
        .child(
            row()
                .w_full()
                .gap(7.0)
                .center_y()
                .child(account_dot(4, 6.0))
                .child(text("Mira Santos").font(sans(size::SM, 600.0)).color(i.ink).grow(1.0).truncate())
                .child(text("now").font(mono(size::XS)).color(i.muted)),
        )
        .child(text("Can't export case to PDF").font(sans(size::SM, 500.0)).color(i.emphasis).truncate())
        .child(text("Export on the Q3 report spins and stalls.").font(sans(size::XS, 400.0)).color(i.muted).truncate());
    if route_shown {
        banner_body = banner_body.child(text("→ support@fernhill.example").font(mono(size::XS)).color(i.muted).mt(1.0).truncate());
    }

    let banner = row()
        .key(format!("notify-preview-banner-{}", s.macos.test_banner_seq))
        .w_full()
        .max_w(388.0)
        .min_w(260.0)
        .py(10.0)
        .px(12.0)
        .gap(12.0)
        .items_start()
        .fill(i.surface)
        .border(1.0, i.border_strong)
        .shadow(4.0, 12.0, i.scrim.alpha(if i.is_dark() { 0.35 } else { 0.10 }))
        .child(app_tile)
        .child(banner_body)
        .enter(rune::Transition::offset(10.0, 0.0).combined(rune::Transition::opacity()), motion::PANE);

    row()
        .key("notify-preview-box")
        .w_full()
        .py(10.0)
        .px(16.0)
        .gaps(12.0, 28.0)
        .center_y()
        .justify_between()
        .flex_wrap()
        .fill(i.bg)
        .border(1.0, i.border)
        .child(left.min_w(220.0))
        .child(banner)
}

fn delivery_section(s: &AppState, i: &Ink) -> El {
    let prefs = &s.macos.notify;
    let needs_reply_toggle =
        toggle(i, "notify-only-needs-reply", "Only notify for Needs reply", prefs.only_needs_reply).on_press(|s: &mut AppState| {
            s.macos.notify.only_needs_reply = !s.macos.notify.only_needs_reply;
            s.persist_notify_prefs();
        });

    let sound = prefs.sound;
    let preview_sound_btn = row()
        .key("notify-sound-preview")
        .role("button")
        .label("Preview notification sound")
        .help("Preview notification sound")
        .focusable(true)
        .size(26.0, 26.0)
        .center()
        .hover_fill(i.hover)
        .on_press(move |s: &mut AppState| {
            notify::play_sound_preview(s.macos.notify.sound);
        })
        .child(icon(&SPEAKER, 15.0).color(i.muted));

    let sound_picker = select_button(i, "notify-sound-select", sound.label(), false, 124.0).on_press_tx(|s: &mut AppState, tx: &mut Tx| {
        let current = s.macos.notify.sound.id();
        let menu = PopupMenu::picker(NotifySound::ALL.into_iter().map(|v| (v.id(), v.label())), current);
        tx.popup_menu(menu, PopupAnchor::Key("notify-sound-select".into()), |s: &mut AppState, picked, _| {
            if let Some(id) = picked
                && let Some(chosen) = NotifySound::parse(id)
            {
                s.macos.notify.sound = chosen;
                s.persist_notify_prefs();
                notify::play_sound_preview(chosen);
            }
        });
    });

    col()
        .w_full()
        .child(sec_head_compact(i, "Delivery & sound", s.macos.notify_permission.meta_label()))
        .child(dense_row(
            i,
            "Only notify for Needs reply",
            "Silence newsletters, automated notifications, and CC-only threads unless a reply is expected.",
            needs_reply_toggle,
        ))
        .child(dense_row(
            i,
            "Notification sound",
            "Played for incoming banners outside quiet hours and for VIP overrides.",
            row().gap(8.0).center_y().child(preview_sound_btn).child(sound_picker),
        ))
}

fn quiet_hours_section(prefs: &notify::NotifyPrefs, now_mins: u16, i: &Ink) -> El {
    let meta = notify::quiet_meta_label(prefs, "EST");
    let legend = row()
        .gap(10.0)
        .center_y()
        .child(
            row()
                .gap(5.0)
                .center_y()
                .child(el().size(10.0, 10.0).fill(i.hover).border_sides([2.0, 1.0, 1.0, 1.0], i.muted))
                .child(text("Quiet").font(mono(size::XS)).color(i.muted)),
        )
        .child(
            row()
                .gap(5.0)
                .center_y()
                .child(el().size(10.0, 10.0).fill(i.bg).border(1.0, i.border_strong))
                .child(text("Active").font(mono(size::XS)).color(i.muted)),
        );

    let start_label = notify::format_hhmm(prefs.quiet_start_mins);
    let end_label = notify::format_hhmm(prefs.quiet_end_mins);

    let start_picker = select_button(i, "notify-quiet-start", &start_label, true, 86.0).on_press_tx(|s: &mut AppState, tx: &mut Tx| {
        let cur = s.macos.notify.quiet_start_mins.to_string();
        let menu = PopupMenu::picker(QUIET_START_CHOICES.iter().map(|m| (m.to_string(), notify::format_hhmm(*m))), &cur);
        tx.popup_menu(menu, PopupAnchor::Key("notify-quiet-start".into()), |s: &mut AppState, picked, _| {
            if let Some(id) = picked
                && let Ok(mins) = id.parse::<u16>()
            {
                s.macos.notify.quiet_start_mins = mins;
                s.persist_notify_prefs();
            }
        });
    });

    let end_picker = select_button(i, "notify-quiet-end", &end_label, true, 86.0).on_press_tx(|s: &mut AppState, tx: &mut Tx| {
        let cur = s.macos.notify.quiet_end_mins.to_string();
        let menu = PopupMenu::picker(QUIET_END_CHOICES.iter().map(|m| (m.to_string(), notify::format_hhmm(*m))), &cur);
        tx.popup_menu(menu, PopupAnchor::Key("notify-quiet-end".into()), |s: &mut AppState, picked, _| {
            if let Some(id) = picked
                && let Ok(mins) = id.parse::<u16>()
            {
                s.macos.notify.quiet_end_mins = mins;
                s.persist_notify_prefs();
            }
        });
    });

    let qh_toggle = toggle(i, "notify-quiet-toggle", "Pause banners overnight", prefs.quiet_hours_enabled).on_press(|s: &mut AppState| {
        s.macos.notify.quiet_hours_enabled = !s.macos.notify.quiet_hours_enabled;
        s.persist_notify_prefs();
    });

    let top = row()
        .w_full()
        .pt(8.0)
        .pb(6.0)
        .gap(12.0)
        .center_y()
        .justify_between()
        .child(
            row().gap(12.0).center_y().child(text("Pause banners overnight").font(sans(size::MD, 500.0)).color(i.emphasis)).child(legend),
        )
        .child(
            row()
                .gap(8.0)
                .center_y()
                .child(start_picker)
                .child(text("to").font(mono(size::XS)).color(i.muted))
                .child(end_picker)
                .child(el().w(6.0))
                .child(qh_toggle),
        );

    let bar = quiet_timeline_bar(prefs, now_mins, i);

    col().w_full().child(sec_head_compact(i, "Quiet hours", &meta)).child(top).child(bar)
}

/// 24-hour quiet-hours timeline bar (`settings-04-notifications.html` lines 184-202).
fn quiet_timeline_bar(prefs: &notify::NotifyPrefs, now_mins: u16, i: &Ink) -> El {
    let enabled = prefs.quiet_hours_enabled;
    let start_frac = f32::from(prefs.quiet_start_mins % 1440) / 1440.0;
    let end_frac = f32::from(prefs.quiet_end_mins % 1440) / 1440.0;
    let now_frac = f32::from(now_mins % 1440) / 1440.0;
    let band_fill = i.hover;
    let band_top = i.muted;
    let grid_line = i.border;
    let now_color = i.accent;

    let canvas = el()
        .key("notify-quiet-bar")
        .role("img")
        .label("24-hour quiet hours timeline")
        .w_full()
        .h(24.0)
        .fill(i.bg)
        .border(1.0, i.border)
        .shape_with(move |[w, h], _| {
            let mut sh = Shape::new();
            let draw_band = |mut s: Shape, x0: f32, x1: f32| -> Shape {
                let bw = (x1 - x0).max(0.0);
                if bw > 0.0 {
                    s = s.rect([x0, 0.0, bw, h], band_fill);
                    s = s.rect([x0, 0.0, bw, 2.0], band_top);
                }
                s
            };
            if enabled && (start_frac - end_frac).abs() > 0.0001 {
                if start_frac < end_frac {
                    sh = draw_band(sh, start_frac * w, end_frac * w);
                } else {
                    sh = draw_band(sh, 0.0, end_frac * w);
                    sh = draw_band(sh, start_frac * w, w);
                }
            }
            for hr in 1..24 {
                let x = (hr as f32 / 24.0) * w;
                sh = sh.rect([x, 0.0, 1.0, h], grid_line);
            }
            let nx = (now_frac * w).clamp(1.0, (w - 2.0).max(1.0));
            sh = sh.rect([nx, 0.0, 2.0, h], now_color);
            sh
        });

    let now_label = format!("{} now", notify::format_hhmm(now_mins));
    let mut axis = el()
        .w_full()
        .h(16.0)
        .child(text("00:00").font(mono(size::XS)).color(i.muted).pin(Some(0.0), Some(0.0), None, None))
        .child(text("24:00").font(mono(size::XS)).color(i.muted).pin(None, Some(0.0), Some(0.0), None));
    for (hr, lbl) in [(3, "03:00"), (6, "06:00"), (12, "12:00"), (15, "15:00"), (18, "18:00"), (21, "21:00")] {
        let frac = hr as f32 / 24.0;
        // Skip a tick if the live `now` label sits right over it.
        if (frac - now_frac).abs() < 0.065 {
            continue;
        }
        axis = axis.child(
            row()
                .pin(Some(0.0), Some(0.0), Some(0.0), None)
                .child(el().w_frac(frac))
                .child(text(lbl).font(mono(size::XS)).color(i.muted).offset(-16.0, 0.0)),
        );
    }
    axis = axis.child(
        row()
            .pin(Some(0.0), Some(0.0), Some(0.0), None)
            .child(el().w_frac(now_frac.clamp(0.06, 0.90)))
            .child(text(now_label).font(mono(size::XS)).color(i.accent).offset(-28.0, 0.0)),
    );

    col().w_full().gap(5.0).pb(8.0).border_sides([0.0, 0.0, 1.0, 0.0], i.border).child(canvas).child(axis)
}

fn per_account_section(s: &AppState, i: &Ink) -> El {
    let prefs = &s.macos.notify;
    let active_count = s.accounts.iter().filter(|a| !prefs.level_for(&a.email).is_muted()).count();
    let muted_count = s.accounts.len().saturating_sub(active_count);
    let meta = format!("{active_count} active · {muted_count} muted");
    let mut list = col().w_full().child(sec_head_compact(i, "Per-account notifications", &meta));

    if s.accounts.is_empty() {
        list = list.child(
            row()
                .w_full()
                .py(16.0)
                .child(text("Connect a mailbox to configure per-account alerts.").font(sans(size::SM, 400.0)).color(i.muted)),
        );
        return list;
    }

    for acct in &s.accounts {
        let level = prefs.level_for(&acct.email);
        let muted = level.is_muted();
        let dot = if muted { account_dot(acct.color, 6.0).opacity(0.42) } else { account_dot(acct.color, 6.0) };
        let key = format!("notify-acct-{}", acct.id.as_str());
        let anchor_key = key.clone();
        let email = acct.email.clone();
        let mode_btn = row()
            .key(key)
            .role("button")
            .label(format!("Notification level for {}: {}", acct.email, level.label()))
            .focusable(true)
            .h(22.0)
            .px(7.0)
            .gap(6.0)
            .center_y()
            .fill(if muted { Color::TRANSPARENT } else { i.subtle })
            .hover_fill(i.hover)
            .border(1.0, if muted { Color::TRANSPARENT } else { i.border })
            .on_press_tx(move |s: &mut AppState, tx: &mut Tx| {
                let current = s.macos.notify.level_for(&email);
                let menu = PopupMenu::picker(AccountNotifyLevel::ALL.into_iter().map(|l| (l.id(), l.label())), current.id());
                let email_pick = email.clone();
                tx.popup_menu(menu, PopupAnchor::Key(anchor_key.clone()), move |s: &mut AppState, picked, _| {
                    if let Some(id) = picked
                        && let Some(next) = AccountNotifyLevel::parse(id)
                    {
                        s.macos.notify.set_level(&email_pick, next);
                        s.persist_notify_prefs();
                    }
                });
            })
            .child(text(level.label()).font(mono(size::XS)).color(if muted { i.muted } else { i.emphasis }))
            .child(icon(&icons::CHEVRON_DOWN, 12.0).color(i.icon));

        let r = row()
            .w_full()
            .h(32.0)
            .gap(10.0)
            .center_y()
            .hover_fill(i.hover)
            .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
            .child(row().w(12.0).center().child(dot))
            .child(text(acct.email.clone()).font(mono(size::XS)).color(if muted { i.muted } else { i.emphasis }).grow(1.0).truncate())
            .child(mode_btn);
        list = list.child(r);
    }
    list
}

fn vip_section(s: &AppState, i: &Ink) -> El {
    let prefs = &s.macos.notify;
    let count = prefs.vips.len();
    let meta = format!("{count} sender{}", if count == 1 { "" } else { "s" });
    let mut list = col().w_full().child(sec_head_compact(i, "VIP senders", &meta));

    for (idx, vip) in prefs.vips.iter().enumerate() {
        let always = vip.schedule == notify::VipSchedule::Always;
        let sched_chip = row()
            .key(format!("vip-sched-{idx}"))
            .role("button")
            .label(format!("{} schedule: {}", vip.name, vip.schedule.label()))
            .focusable(true)
            .h(22.0)
            .px(8.0)
            .center()
            .fill(if always { i.hover } else { i.subtle })
            .hover_fill(i.hover)
            .border(1.0, if always { i.border_strong } else { i.border })
            .on_press(move |s: &mut AppState| {
                if let Some(v) = s.macos.notify.vips.get_mut(idx) {
                    v.schedule = v.schedule.toggle();
                    s.persist_notify_prefs();
                }
            })
            .child(text(vip.schedule.label()).font(sans(size::XS, 400.0)).color(if always { i.ink } else { i.text }));

        let r = row()
            .key(format!("vip-row-{idx}"))
            .w_full()
            .h(44.0)
            .gap(10.0)
            .center_y()
            .hover_fill(i.hover)
            .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
            .child(avatar(i, &vip.initials(), 24.0))
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(1.0)
                    .child(text(vip.name.clone()).font(sans(size::SM, 400.0)).color(i.ink).truncate())
                    .child(text(vip.address.clone()).font(mono(size::XS)).color(i.muted).truncate()),
            )
            .child(sched_chip);
        list = list.child(r);
    }

    // Add VIP sender or domain (click opens inline text input)
    let add_row = if let Some(edit) = &s.macos.vip_input {
        let input = text_input(edit, mono(size::XS))
            .single_line()
            .key("vip-add-input")
            .label("VIP sender email or @domain")
            .placeholder("name@company.example or @domain.example", i.muted)
            .caret_color(i.accent)
            .color(i.ink)
            .grow(1.0)
            .min_w(0.0)
            .px(8.0)
            .py(5.0)
            .fill(i.subtle)
            .border(1.0, i.accent)
            .on_edit(|s: &mut AppState| s.macos.vip_input.get_or_insert_with(|| TextEdit::new("")))
            .on_submit(|s: &mut AppState, _| commit_vip_input(s));
        row()
            .key("vip-add-form")
            .w_full()
            .h(36.0)
            .gap(6.0)
            .center_y()
            .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
            .on_key(|s: &mut AppState, ev: &KeyEvent, _| match ev.key {
                Key::Enter => {
                    commit_vip_input(s);
                    true
                }
                Key::Escape => {
                    s.macos.vip_input = None;
                    true
                }
                _ => false,
            })
            .child(input)
            .child(button(i, "vip-add-confirm", "Add", None, Tone::Ink, Size::Sm).on_press(commit_vip_input))
    } else {
        row()
            .key("vip-add-btn")
            .role("button")
            .label("Add VIP sender or domain")
            .focusable(true)
            .w_full()
            .h(36.0)
            .gap(8.0)
            .center_y()
            .hover_fill(i.hover)
            .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
            .on_press_tx(|s: &mut AppState, tx: &mut Tx| {
                s.macos.vip_input = Some(TextEdit::new(""));
                tx.focus("vip-add-input", false);
            })
            .child(icon(&USER_PLUS, 14.0).color(i.muted))
            .child(text("Add VIP sender or domain").font(sans(size::SM, 400.0)).color(i.muted).grow(1.0).truncate())
            .child(kbd(i, "+"))
    };
    list = list.child(add_row);

    let quiet_override = row()
        .w_full()
        .h(44.0)
        .gap(16.0)
        .center_y()
        .justify_between()
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(text("Allow VIPs during quiet hours").font(sans(size::SM, 400.0)).color(i.emphasis).grow(1.0).min_w(0.0).truncate())
        .child(toggle(i, "notify-vip-quiet", "Allow VIPs during quiet hours", prefs.allow_vips_quiet).on_press(|s: &mut AppState| {
            s.macos.notify.allow_vips_quiet = !s.macos.notify.allow_vips_quiet;
            s.persist_notify_prefs();
        }));
    list.child(quiet_override)
}

fn commit_vip_input(s: &mut AppState) {
    let raw = s.macos.vip_input.as_ref().map(|e| e.text.clone()).unwrap_or_default();
    if let Some(vip) = VipSender::from_input(&raw) {
        if !s.macos.notify.vips.iter().any(|v| v.address.eq_ignore_ascii_case(&vip.address)) {
            s.macos.notify.vips.push(vip);
            s.persist_notify_prefs();
        }
        s.macos.vip_input = None;
    } else if raw.trim().is_empty() {
        s.macos.vip_input = None;
    } else {
        s.notice = Some(("Enter an email address or @domain.example".into(), true));
    }
}

fn dock_and_menubar_section(s: &AppState, i: &Ink) -> El {
    let prefs = &s.macos.notify;
    let badge_picker =
        select_button(i, "notify-dock-badge", prefs.dock_badge_mode.label(), false, 124.0).on_press_tx(|s: &mut AppState, tx: &mut Tx| {
            let cur = s.macos.notify.dock_badge_mode.id();
            let menu = PopupMenu::picker(DockBadgeMode::ALL.into_iter().map(|m| (m.id(), m.label())), cur);
            tx.popup_menu(menu, PopupAnchor::Key("notify-dock-badge".into()), |s: &mut AppState, picked, _| {
                if let Some(id) = picked
                    && let Some(mode) = DockBadgeMode::parse(id)
                {
                    s.macos.notify.dock_badge_mode = mode;
                    s.persist_notify_prefs();
                }
            });
        });

    let route_toggle =
        toggle(i, "notify-show-route", "Show receiving mailbox in banner", prefs.show_route_in_banner).on_press(|s: &mut AppState| {
            s.macos.notify.show_route_in_banner = !s.macos.notify.show_route_in_banner;
            s.persist_notify_prefs();
        });

    let menubar_toggle =
        toggle(i, "notify-keep-menubar", "Keep Menu Bar extra running", prefs.keep_menu_bar_running).on_press(|s: &mut AppState| {
            s.macos.notify.keep_menu_bar_running = !s.macos.notify.keep_menu_bar_running;
            s.persist_notify_prefs();
        });

    col()
        .w_full()
        .pt(56.0)
        .child(sec_head_compact(i, "Dock & menu bar", "macOS"))
        .child(dense_row(
            i,
            "Dock icon badge",
            "Shows Needs reply count by default, or an exclamation mark when a mailbox pauses sync.",
            badge_picker,
        ))
        .child(dense_row(
            i,
            "Show receiving mailbox in banners",
            "Displays which account received the thread on the last line of each notification banner.",
            route_toggle,
        ))
        .child(dense_row(
            i,
            "Keep Menu Bar extra running",
            "Keep the menu bar icon active after closing the main window so global ⌘⇧M stays ready.",
            menubar_toggle,
        ))
}
