//! Menu Bar Extra 320 pt popover (`states-08-macos-notifications-menu-bar`) and reusable
//! `StNotification` macOS banner card component.

use pm_core::{AccountId, DraftKind, MailAction, MailboxRole};
use rune::{Color, Cx, El, col, el, icon, row, text};

use crate::icons;
use crate::macos::tray::{self, POPOVER_W};
use crate::motion;
use crate::state::AppState;
use crate::theme::{Ink, account_hue, mono, sans, size};
use crate::ui::inbox::{now, short_time};
use crate::ui::parts::{account_dot, icon_button, label, toggle};

/// Shared-window root view for the native macOS Menu Bar Extra popover window.
pub fn window_view(s: &AppState, cx: &mut Cx<AppState>) -> El {
    if !s.macos.menubar.open && !cfg!(test) {
        return col().key("menubar-window-root").w(POPOVER_W).fill(Color::TRANSPARENT);
    }
    let system_dark = cx.system_dark();
    s.record_system_dark(system_dark);
    let zoom = s.effective_zoom(cx.system_text_scale());
    cx.zoom(zoom);
    let increased_contrast = crate::theme::effective_increased_contrast(cx.system_increased_contrast());
    let i = Ink::resolve(s.effective_dark(system_dark), increased_contrast);
    cx.help_look(crate::ui::tooltip::look(&i, false));
    let (hover_in, hover_out) = (motion::out(motion::FAST), motion::out(motion::ROW));
    col().key("menubar-window-root").w(POPOVER_W).fill(Color::TRANSPARENT).hover_motion_within(hover_in, hover_out).child(popover(s, &i))
}

/// The exact 320 pt Menu Bar Extra dropdown popover (`states-08-macos-notifications-menu-bar`).
pub fn popover(s: &AppState, i: &Ink) -> El {
    let active_filter = s.macos.menubar.account_filter.clone();
    let mut total_count = 0usize;
    let mut filtered_count = 0usize;
    let mut shown: Vec<&pm_store::ListItem> = Vec::with_capacity(4);
    // Distinct accounts represented in Needs reply (preserving account order).
    let mut filter_accounts: Vec<(AccountId, u8, String)> = Vec::new();
    for it in s.iter_needs_reply() {
        total_count += 1;
        if !filter_accounts.iter().any(|(id, _, _)| id == &it.meta.account) {
            filter_accounts.push((it.meta.account.clone(), it.account_color, it.account_email.clone()));
        }
        if active_filter.as_ref().is_none_or(|a| &it.meta.account == a) {
            filtered_count += 1;
            if shown.len() < 4 {
                shown.push(it);
            }
        }
    }
    let shown = shown.into_iter();
    let remaining = filtered_count.saturating_sub(4);

    let compose_btn = crate::ui::tooltip::cmd(
        icon_button(i, "mb-compose", "New message", &icons::PEN).on_press(|s: &mut AppState| {
            tray::hide_popover(s);
            s.settings = None;
            s.open_new_message();
            tray::open_main_window();
        }),
        &s.keymap,
        crate::keys::Command::Compose,
    );
    let open_btn = icon_button(i, "mb-open-app", "Open Penmail", &icons::EXTERNAL).on_press(|s: &mut AppState| {
        tray::hide_popover(s);
        s.settings = None;
        tray::open_main_window();
    });

    let header = row()
        .w_full()
        .pt(10.0)
        .pb(10.0)
        .pl(14.0)
        .pr(10.0)
        .gap(8.0)
        .center_y()
        .fill(i.bg)
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(text("Needs reply").font(mono(size::MD)).color(i.ink))
        .child(row().h(18.0).px(6.0).center().fill(i.accent_soft).child(text(total_count.to_string()).font(mono(size::XS)).color(i.accent)))
        .child(el().grow(1.0))
        .child(compose_btn)
        .child(open_btn);

    let all_chip = row()
        .key("mb-filter-all")
        .role("button")
        .label(format!("All ({total_count})"))
        .focusable(true)
        .px(4.0)
        .py(2.0)
        .hover_fill(i.hover)
        .on_press(|s: &mut AppState| {
            s.macos.menubar.account_filter = None;
        })
        .child(text(format!("All ({total_count})")).font(mono(size::XS)).color(if active_filter.is_none() { i.ink } else { i.muted }));

    let mut dots = row().gap(5.0).center_y();
    for (acct_id, color, email) in &filter_accounts {
        let selected = active_filter.as_ref() == Some(acct_id);
        let id_click = acct_id.clone();
        dots = dots.child(
            row()
                .key(format!("mb-dot-{}", acct_id.as_str()))
                .role("button")
                .label(format!("Filter by {email}"))
                .help(if selected { format!("Stop filtering by {email}") } else { format!("Filter by {email}") })
                .focusable(true)
                .size(16.0, 16.0)
                .center()
                .fill(if selected { i.accent_soft } else { Color::TRANSPARENT })
                .border(1.0, if selected { i.accent } else { Color::TRANSPARENT })
                .hover_fill(i.hover)
                .on_press(move |s: &mut AppState| {
                    if s.macos.menubar.account_filter.as_ref() == Some(&id_click) {
                        s.macos.menubar.account_filter = None;
                    } else {
                        s.macos.menubar.account_filter = Some(id_click.clone());
                    }
                })
                .child(account_dot(*color, 6.0)),
        );
    }

    let acct_count = filter_accounts.len();
    let strip = row()
        .w_full()
        .py(7.0)
        .px(14.0)
        .gap(8.0)
        .center_y()
        .fill(i.subtle)
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(all_chip)
        .child(el().size(1.0, 12.0).fill(i.border))
        .child(dots)
        .child(el().grow(1.0))
        .child(text(format!("{acct_count} account{}", if acct_count == 1 { "" } else { "s" })).font(mono(size::XS)).color(i.muted));

    let now_ts = now(s);
    let mut rows = col().w_full();
    if filtered_count == 0 {
        rows = rows.child(
            row()
                .w_full()
                .py(28.0)
                .px(16.0)
                .center()
                .child(text("All caught up: nothing awaiting a reply").font(mono(size::XS)).color(i.muted)),
        );
    } else {
        for (idx, it) in shown.enumerate() {
            let m = &it.meta;
            let unread = m.unread();
            let hovered = s.macos.menubar.hovered_row.as_ref() == Some(&m.id);
            let from = m.from.as_ref().map(|f| f.display().to_owned()).unwrap_or_else(|| "(no sender)".into());
            let subject = if m.subject.is_empty() { "(no subject)".to_owned() } else { m.subject.clone() };
            let id_open = m.id.clone();
            let id_hover = m.id.clone();
            let id_reply = m.id.clone();
            let id_arch = m.id.clone();
            let id_snz = m.id.clone();

            let mut item_body = col()
                .w_full()
                .gap(3.0)
                .py(10.0)
                .pl(14.0)
                .pr(12.0)
                .child(
                    row()
                        .w_full()
                        .gap(6.0)
                        .center_y()
                        .child(el().size(6.0, 6.0).radius(3.0).fill(if unread { i.accent } else { Color::TRANSPARENT }))
                        .child(
                            text(from)
                                .font(sans(size::SM, if unread { 600.0 } else { 400.0 }))
                                .color(if unread { i.ink } else { i.emphasis })
                                .grow(1.0)
                                .truncate(),
                        )
                        .child(text(short_time(m.date, now_ts)).font(mono(size::XS)).color(i.muted)),
                )
                .child(text(subject).font(sans(size::XS, 400.0)).color(if unread { i.emphasis } else { i.text }).pl(12.0).truncate())
                .child(text(format!("→ {}", it.account_email)).font(mono(size::XS)).color(i.muted).pl(12.0).truncate());

            if hovered {
                let actions = row()
                    .pl(12.0)
                    .mt(5.0)
                    .gap(6.0)
                    .center_y()
                    .child(
                        row()
                            .key(format!("mb-reply-{idx}"))
                            .role("button")
                            .label("Reply")
                            .focusable(true)
                            .h(22.0)
                            .px(8.0)
                            .center()
                            .fill(i.ink)
                            .hover_fill(i.emphasis)
                            .border(1.0, i.ink)
                            .on_press(move |s: &mut AppState| {
                                s.select_message_id(&id_reply);
                                s.open_answer(DraftKind::Reply);
                                tray::hide_popover(s);
                                tray::open_main_window();
                            })
                            .child(text("Reply").font(sans(size::XS, 500.0)).color(i.on_ink)),
                    )
                    .child(
                        row()
                            .key(format!("mb-archive-{idx}"))
                            .role("button")
                            .label("Archive")
                            .focusable(true)
                            .h(22.0)
                            .px(8.0)
                            .center()
                            .fill(i.bg)
                            .hover_fill(i.subtle)
                            .border(1.0, i.border)
                            .on_press(move |s: &mut AppState| {
                                s.act_on_message(&id_arch, MailAction::MoveToRole { role: MailboxRole::Archive });
                            })
                            .child(text("Archive").font(sans(size::XS, 400.0)).color(i.emphasis)),
                    )
                    .child(
                        row()
                            .key(format!("mb-snooze-{idx}"))
                            .role("button")
                            .label("Snooze")
                            .focusable(true)
                            .h(22.0)
                            .px(8.0)
                            .center()
                            .fill(i.bg)
                            .hover_fill(i.subtle)
                            .border(1.0, i.border)
                            .on_press(move |s: &mut AppState| {
                                let until = s.now_secs() + 3600;
                                s.snooze_message(&id_snz, until);
                            })
                            .child(text("Snooze").font(sans(size::XS, 400.0)).color(i.emphasis)),
                    );
                item_body = item_body.child(actions);
            }

            let r = row()
                .key(format!("mb-row-{}", m.id.as_str()))
                .role("listitem")
                .w_full()
                .fill(if hovered { i.hover } else { i.surface })
                .hover_fill(i.hover)
                .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                .on_hover_change(move |s: &mut AppState, on: bool, _| {
                    if on {
                        s.macos.menubar.hovered_row = Some(id_hover.clone());
                    } else if s.macos.menubar.hovered_row.as_ref() == Some(&id_hover) {
                        s.macos.menubar.hovered_row = None;
                    }
                })
                .on_press(move |s: &mut AppState| {
                    s.select_message_id(&id_open);
                    s.settings = None;
                    tray::hide_popover(s);
                    tray::open_main_window();
                })
                .child(el().pin(Some(0.0), Some(0.0), None, Some(0.0)).w(2.0).fill(account_hue(it.account_color)))
                .child(item_body);

            rows = rows.child(r);
        }
    }

    let has_err = !s.sync_errors.is_empty() || !s.sys.auth_expired.is_empty() || !s.sys.tls_issues.is_empty();
    let sync_text = if !s.sys.network_online {
        "offline".to_owned()
    } else if has_err {
        "sync paused".to_owned()
    } else if s.sync_visible() {
        "syncing…".to_owned()
    } else if s.sample {
        "synced 12s ago".to_owned()
    } else {
        s.last_sync_label()
    };
    let sync_dot_color = if !s.sys.network_online || has_err {
        i.warning
    } else if s.sync_visible() {
        i.accent
    } else {
        i.success
    };
    let more_label = if remaining > 0 { format!("{remaining} more · ⌘⇧M") } else { "Open Penmail · ⌘⇧M".into() };

    let footer = row()
        .w_full()
        .py(8.0)
        .px(14.0)
        .center_y()
        .justify_between()
        .fill(i.bg)
        .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
        .child(
            row()
                .gap(6.0)
                .center_y()
                .child(el().size(6.0, 6.0).radius(3.0).fill(sync_dot_color))
                .child(text(sync_text).font(mono(size::XS)).color(i.muted)),
        )
        .child(
            row()
                .key("mb-footer-open")
                .role("button")
                .label(&more_label)
                .focusable(true)
                .on_press(|s: &mut AppState| {
                    tray::hide_popover(s);
                    s.settings = None;
                    tray::open_main_window();
                })
                .child(text(more_label).font(mono(size::XS)).color(i.emphasis)),
        );

    col()
        .key("menubar-popover")
        .w(POPOVER_W)
        .fill(i.surface)
        .border(1.0, i.border_strong)
        .shadow(10.0, 28.0, i.scrim.alpha(if i.is_dark() { 0.45 } else { 0.14 }))
        .child(header)
        .child(strip)
        .child(rows)
        .child(footer)
}

/// Spec for [`notification_card`] (`StNotification` from `states-08-macos-notifications-menu-bar`).
#[derive(Clone, Copy, Debug)]
pub struct NotificationCard<'a> {
    pub key: &'a str,
    pub hue: u8,
    pub sender: &'a str,
    pub time_label: &'a str,
    pub subject: &'a str,
    pub body: &'a str,
    pub route: &'a str,
    pub badge: Option<&'a str>,
    pub show_actions: bool,
}

/// Reusable macOS notification card (`StNotification` from `states-08-macos-notifications-menu-bar`).
pub fn notification_card(i: &Ink, spec: NotificationCard<'_>) -> El {
    let mut header = row()
        .w_full()
        .gap(6.0)
        .center_y()
        .child(account_dot(spec.hue, 6.0))
        .child(text(spec.sender).font(sans(size::SM, 600.0)).color(i.ink).grow(1.0).truncate());
    if let Some(b) = spec.badge {
        header = header.child(
            row()
                .h(16.0)
                .px(5.0)
                .center()
                .fill(i.accent_soft)
                .border(1.0, i.accent.alpha(0.35))
                .child(text(b).font(mono(10.0)).color(i.accent)),
        );
    }
    header = header.child(text(spec.time_label).font(mono(size::XS)).color(i.muted));

    let app_tile = row().size(32.0, 32.0).radius(7.0).center().fill(i.ink).child(icon(&icons::MARK, 16.0).color(i.on_ink));

    let content = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(3.0)
        .child(header)
        .child(text(spec.subject).font(sans(size::SM, 500.0)).color(i.emphasis).truncate())
        .child(text(spec.body).font(sans(size::XS, 400.0).lh(17.0)).color(i.muted).wrap())
        .child(text(spec.route).font(mono(size::XS)).color(i.muted).mt(2.0).truncate());

    let mut card = col()
        .key(spec.key)
        .w(344.0)
        .fill(i.surface)
        .border(1.0, i.border_strong)
        .shadow(6.0, 18.0, i.scrim.alpha(if i.is_dark() { 0.35 } else { 0.12 }))
        .child(
            row()
                .w_full()
                .py(11.0)
                .pl(14.0)
                .pr(12.0)
                .gap(10.0)
                .items_start()
                .child(el().pin(Some(0.0), Some(0.0), None, Some(0.0)).w(2.0).fill(account_hue(spec.hue)))
                .child(app_tile)
                .child(content),
        );

    if spec.show_actions {
        let act_btn = |lbl: &str, primary: bool, border_r: bool| {
            row()
                .grow(1.0)
                .h(32.0)
                .center()
                .hover_fill(i.hover)
                .border_sides([0.0, if border_r { 1.0 } else { 0.0 }, 0.0, 0.0], i.border)
                .child(text(lbl).font(sans(size::XS, 500.0)).color(if primary { i.accent } else { i.emphasis }))
        };
        card = card.child(
            row()
                .w_full()
                .h(32.0)
                .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
                .child(act_btn("Quick reply", true, true))
                .child(act_btn("Archive", false, true))
                .child(act_btn("Snooze 1h", false, false)),
        );
    }
    card
}

/// Headless showcase view for `--scene menubar` matching `states-08-macos-notifications-menu-bar.html`.
pub fn preview_screen(s: &AppState, i: &Ink) -> El {
    let needs_count = s.count_needs_reply() as usize;
    let badge_text = needs_count.to_string();

    // Top macOS menu bar (28 pt) with active Penmail item pinned flush-right above col 2 popover (x = 948..996)
    let menu_bar = row()
        .key("menubar-preview-bar")
        .w_full()
        .h(28.0)
        .px(16.0)
        .center_y()
        .fill(i.surface)
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(
            row()
                .gap(16.0)
                .center_y()
                .child(icon(&icons::MARK, 13.0).color(i.ink))
                .child(text("Penmail").font(sans(size::XS, 600.0)).color(i.ink))
                .child(text("File").font(sans(size::XS, 400.0)).color(i.text))
                .child(text("Edit").font(sans(size::XS, 400.0)).color(i.text))
                .child(text("Mailbox").font(sans(size::XS, 400.0)).color(i.text))
                .child(text("Message").font(sans(size::XS, 400.0)).color(i.text))
                .child(text("View").font(sans(size::XS, 400.0)).color(i.text))
                .child(text("Window").font(sans(size::XS, 400.0)).color(i.text))
                .child(text("Help").font(sans(size::XS, 400.0)).color(i.text)),
        )
        .child(el().grow(1.0))
        .child(
            row()
                .gap(12.0)
                .center_y()
                .child(text("94%").font(mono(size::XS)).color(i.text))
                .child(text("Fri Dec 4  9:41").font(mono(size::XS)).color(i.emphasis)),
        )
        .child(
            row()
                .key("menubar-active-item")
                .pin(Some(948.0), Some(0.0), None, Some(0.0))
                .w(48.0)
                .center()
                .gap(6.0)
                .fill(i.hover)
                .border_sides([0.0, 1.0, 0.0, 1.0], i.border)
                .child(icon(&icons::MARK, 12.0).color(i.ink))
                .child(text(badge_text.clone()).font(mono(size::XS)).color(i.ink)),
        );

    let dock_tile = |title: &str, sub: &str, badge: Option<(&str, bool)>| {
        let mut tile =
            row().size(48.0, 48.0).radius(10.0).center().fill(i.ink).border(1.0, i.ink).child(icon(&icons::MARK, 22.0).color(i.on_ink));
        if let Some((b, warn)) = badge {
            tile = tile.child(
                row()
                    .pin(None, Some(-6.0), Some(-6.0), None)
                    .min_w(20.0)
                    .h(20.0)
                    .px(5.0)
                    .radius(10.0)
                    .center()
                    .fill(if warn { i.warning } else { i.danger })
                    .border(2.0, i.bg)
                    .child(text(b).font(mono(size::XS)).color(if warn { i.on_ink } else { i.on_accent })),
            );
        }
        col().grow(1.0).min_w(0.0).items_center().gap(10.0).py(14.0).px(8.0).fill(i.bg).border(1.0, i.border).child(tile).child(
            col()
                .items_center()
                .gap(2.0)
                .child(text(title).font(mono(size::XS)).color(i.ink))
                .child(text(sub).font(sans(size::XS, 400.0)).color(i.muted)),
        )
    };

    let spec_head =
        |idx: &str, place: &str| row().w_full().mb(10.0).justify_between().child(label(idx, i.emphasis)).child(label(place, i.muted));

    let col1 = col()
        .w(576.0)
        .gap(22.0)
        .child(
            col()
                .gap(6.0)
                .child(label("Penmail · 07 States & Edge Cases · macOS Integration", i.muted))
                .child(text("Notifications, Menu Bar & Dock").font(mono(size::XXL).tracking(-0.48)).color(i.ink))
                .child(
                    text("Native macOS surfaces rendered in Penmail's monochrome palette. Every alert carries the receiving mailbox hue so you know which account was hit before opening the window.")
                        .font(sans(size::SM, 400.0).lh(19.0))
                        .color(i.muted)
                        .wrap(),
                ),
        )
        .child(
            col()
                .w_full()
                .child(spec_head("01 · Dock icon & badge states", "NSApplication.dockTile"))
                .child(
                    row()
                        .w_full()
                        .gap(14.0)
                        .py(18.0)
                        .px(20.0)
                        .fill(i.surface)
                        .border(1.0, i.border)
                        .child(dock_tile("Needs reply", "Default", Some((&badge_text, false))))
                        .child(dock_tile("All unread", "Optional", Some(("24", false))))
                        .child(dock_tile("Auth paused", "1 account", Some(("!", true))))
                        .child(dock_tile("Inbox zero", "Clear", None)),
                ),
        )
        .child(
            col()
                .w_full()
                .child(spec_head("02 · Per-account alert routing", "Preferences · Notifications"))
                .child(
                    col()
                        .w_full()
                        .fill(i.surface)
                        .border(1.0, i.border)
                        .child(rule_row(
                            i,
                            "Notify only for Needs reply & VIPs",
                            "Silences newsletters, receipts and automated alerts",
                            toggle(i, "mb-rule-1", "Needs reply only", s.macos.notify.only_needs_reply),
                            true,
                        ))
                        .child(rule_row(
                            i,
                            "Show receiving mailbox route in banner",
                            "Appends → address and 2px account hue rule",
                            toggle(i, "mb-rule-2", "Show route", s.macos.notify.show_route_in_banner),
                            true,
                        ))
                        .child(rule_row(
                            i,
                            "Keep Menu Bar extra running when closed",
                            "Global toggle ⌘⇧M · stays ready in background",
                            toggle(i, "mb-rule-3", "Keep running", s.macos.notify.keep_menu_bar_running),
                            false,
                        )),
                ),
        );

    let col2 = col()
        .w(POPOVER_W)
        .child(row().w_full().h(16.0).pr(24.0).justify_end().child(el().size(1.0, 16.0).fill(i.border_strong)))
        .child(popover(s, i))
        .child(row().w_full().mt(10.0).child(label("03 · Menu bar extra · 320pt · ⌘⇧M", i.muted)));

    let col3 = col().w(344.0).pt(24.0).child(spec_head("04 · macOS banners", "344pt · top-right")).child(
        col()
            .gap(14.0)
            .child(notification_card(
                i,
                NotificationCard {
                    key: "st-notif-1",
                    hue: 3,
                    sender: "Mira Santos",
                    time_label: "now",
                    subject: "Can't export report to PDF",
                    body: "Every time I click Export on the Q3 report it spins for about a minute and then nothing downloads.",
                    route: "→ support@fernhill.example",
                    badge: None,
                    show_actions: true,
                },
            ))
            .child(notification_card(
                i,
                NotificationCard {
                    key: "st-notif-2",
                    hue: 3,
                    sender: "Jordan Lee",
                    time_label: "54m ago",
                    subject: "Re: Portal access for new team members",
                    body: "Thanks Alex, the two new hires start Monday. Could you set them up before then?",
                    route: "→ support@fernhill.example",
                    badge: None,
                    show_actions: false,
                },
            ))
            .child(notification_card(
                i,
                NotificationCard {
                    key: "st-notif-3",
                    hue: 1,
                    sender: "Theo Marsh",
                    time_label: "29m ago",
                    subject: "Invoice #1042 question",
                    body: "Quick one on the October invoice: is the hosting line monthly or annual?",
                    route: "→ billing@northwind.example",
                    badge: Some("Billing"),
                    show_actions: false,
                },
            )),
    );

    let stage = row().w_full().grow(1.0).min_h(0.0).px(44.0).gap(56.0).items_start().child(col1.pt(24.0)).child(col2).child(col3);

    // Bottom macOS Dock strip (`states-08` lines 315-350)
    let dock_app = |ic: &'static rune::Icon, active: bool, penmail: bool| {
        let mut tile = row()
            .size(48.0, 48.0)
            .radius(10.0)
            .center()
            .fill(if penmail { i.ink } else { i.subtle })
            .border(1.0, if penmail { i.ink } else { i.border })
            .child(icon(ic, 20.0).color(if penmail { i.on_ink } else { i.muted }));
        if penmail {
            tile = tile.child(
                row()
                    .pin(None, Some(-6.0), Some(-6.0), None)
                    .min_w(20.0)
                    .h(20.0)
                    .px(5.0)
                    .radius(10.0)
                    .center()
                    .fill(i.danger)
                    .border(2.0, i.surface)
                    .child(text(badge_text.clone()).font(mono(size::XS)).color(i.on_accent)),
            );
        }
        col().items_center().gap(5.0).child(tile).child(el().size(4.0, 4.0).radius(2.0).fill(if penmail {
            i.ink
        } else if active {
            i.muted
        } else {
            Color::TRANSPARENT
        }))
    };

    let dock_bar = row().w_full().pb(18.0).justify_center().child(
        row()
            .key("macos-dock-strip")
            .gap(12.0)
            .pt(10.0)
            .pb(6.0)
            .px(16.0)
            .radius(12.0)
            .center_y()
            .fill(i.surface)
            .border(1.0, i.border_strong)
            .shadow(10.0, 28.0, i.scrim.alpha(if i.is_dark() { 0.45 } else { 0.14 }))
            .child(dock_app(&icons::FOLDER, true, false))
            .child(dock_app(&icons::GLOBE, true, false))
            .child(dock_app(&icons::MARK, true, true))
            .child(dock_app(&icons::CODE, true, false))
            .child(dock_app(&icons::FILE_TEXT, true, false))
            .child(dock_app(&icons::CLOCK, false, false))
            .child(el().size(1.0, 32.0).mx(2.0).fill(i.border))
            .child(dock_app(&icons::ARCHIVE, false, false)),
    );

    col().key("menubar-preview-screen").w_full().h_full().fill(i.bg).child(menu_bar).child(stage).child(dock_bar)
}

fn rule_row(i: &Ink, title: &str, sub: &str, ctrl: El, border_b: bool) -> El {
    row()
        .w_full()
        .py(11.0)
        .px(14.0)
        .gap(12.0)
        .center_y()
        .justify_between()
        .border_sides([0.0, 0.0, if border_b { 1.0 } else { 0.0 }, 0.0], i.border)
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(text(title).font(sans(size::SM, 400.0)).color(i.ink))
                .child(text(sub).font(sans(size::XS, 400.0)).color(i.muted)),
        )
        .child(ctrl)
}
