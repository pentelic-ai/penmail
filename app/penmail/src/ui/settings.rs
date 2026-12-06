//! Settings, after the canvas frames "Account · 05 Settings · Account" (`LSaCJijTVc`), "06 Devices"
//! (`f41hYnDz93`), "08 Plan" (`ytRNHhYIOg`) and "09 Rules" (`EgnQI--KFN`): a 240 pt sidebar of
//! sections, a page header, and the section's content.

use rune::{El, Key, KeyEvent, ScrollSpec, TextCase, Tx, col, el, icon, row, text};

use crate::icons;
use crate::settings::{RuleFilter, Section, THEN, WHEN};
use crate::state::AppState;
use crate::theme::{Ink, LABEL, account_hue, mono, sans, size};
use crate::ui::limit_sheet::{meter, plan_badge};
use crate::ui::parts::{self, Size, Tone, avatar, button, chip, disabled, label};

fn open(s: &mut AppState, sec: Section) {
    if let Some(st) = &mut s.settings {
        st.section = sec;
        st.form = None;
    }
    if !s.sample {
        crate::worker::settings_opened(sec);
    }
}

fn nav_item(i: &Ink, s: &AppState, sec: Option<Section>, ic: &'static rune::Icon, name: &str, count: Option<String>) -> El {
    let active = sec.is_some() && s.settings.as_ref().map(|st| Some(st.section)) == Some(sec);
    let mut r = row()
        .key(format!("set-{}", name.to_lowercase().replace([' ', '&'], "-")))
        .role("listitem")
        .label(name)
        .focusable(sec.is_some())
        .h(30.0)
        .mx(8.0)
        .px(12.0)
        .gap(10.0)
        .center_y()
        .fill(if active { i.accent_soft } else { rune::Color::TRANSPARENT })
        .hover_fill(if active { i.accent_soft } else { i.hover })
        .border_sides([0.0, 0.0, 0.0, 2.0], if active { i.accent } else { rune::Color::TRANSPARENT })
        .child(icon(ic, 16.0).color(if active { i.accent } else { i.icon }))
        .child(
            text(name)
                .font(sans(size::SM, 400.0))
                .color(if active {
                    i.ink
                } else if sec.is_some() {
                    i.text
                } else {
                    i.icon
                })
                .grow(1.0),
        );
    if let Some(n) = count {
        r = r.child(text(n).font(mono(size::XS)).color(if active { i.accent } else { i.muted }));
    }
    if let Some(sec) = sec {
        r = r.on_press(move |s: &mut AppState| open(s, sec));
    }
    r
}

fn nav_head(i: &Ink, t: &str) -> El {
    row().w_full().pt(18.0).pb(6.0).px(20.0).child(label(t, i.muted))
}

fn sidebar(s: &AppState, i: &Ink) -> El {
    let rules = s.settings.as_ref().map(|st| st.loaded.rules.len()).unwrap_or(0);
    let devices = s.me.as_ref().map(|m| m.devices_used);
    let (name, initials) = match &s.me {
        Some(me) => (
            me.user.name.clone().filter(|n| !n.is_empty()).unwrap_or_else(|| me.user.email.clone()),
            pm_core::Address::new(me.user.name.as_deref(), me.user.email.clone()).initials(),
        ),
        None => ("Alex Rivera".into(), "AR".into()),
    };
    let plan = s.me.as_ref().map(|m| m.plan_name()).unwrap_or("Free");
    col()
        .key("settings-nav")
        .role("navigation")
        .label("Settings")
        .w(240.0)
        .h_full()
        .pt(6.0)
        .pb(8.0)
        .fill(i.bg)
        .border_sides([0.0, 1.0, 0.0, 0.0], i.border)
        .child(nav_head(i, "Mailboxes"))
        .child(nav_item(i, s, None, &icons::MAIL, "Accounts", Some(s.accounts.len().to_string())))
        .child(nav_item(i, s, Some(Section::Rules), &icons::FILTER, "Rules", Some(rules.to_string()).filter(|n| n != "0")))
        .child(nav_head(i, "System"))
        .child(nav_item(i, s, Some(Section::Privacy), &icons::SHIELD, "Privacy & advanced", None))
        .child(nav_head(i, "Pentelic account"))
        .child(nav_item(i, s, Some(Section::Account), &icons::USER, "Account", None))
        .child(nav_item(i, s, Some(Section::Devices), &icons::LAPTOP, "Devices", devices.map(|d| d.to_string())))
        .child(nav_item(i, s, Some(Section::Plan), &icons::CARD, "Plan", None))
        .child(el().grow(1.0))
        .child(
            row()
                .mx(8.0)
                .px(12.0)
                .pt(10.0)
                .gap(10.0)
                .center_y()
                .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
                .child(avatar(i, &initials, 24.0))
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .child(text(name).font(sans(size::SM, 400.0)).color(i.emphasis).truncate())
                        .child(text(format!("v{} · {}", env!("PENMAIL_VERSION"), sync_word(s))).font(mono(size::XS)).color(i.muted)),
                )
                .child(plan_badge(i, plan)),
        )
}

fn sync_word(s: &AppState) -> &'static str {
    match (&s.vault, s.offline) {
        (_, Some(_)) => "offline",
        (crate::encryption::Vault::Ready, _) => "synced",
        _ => "sync off",
    }
}

fn page_header(i: &Ink, eyebrow: &str, title: &str, subtitle: &str, right: El) -> El {
    row()
        .w_full()
        .pb(20.0)
        .items_end()
        .justify_between()
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(
            col()
                .gap(6.0)
                .child(label(eyebrow, i.muted))
                .child(text(title).font(mono(size::XXL).tracking(-0.48)).color(i.ink))
                .child(text(subtitle).font(sans(size::SM, 400.0)).color(i.muted)),
        )
        .child(right)
}

fn sec_head(i: &Ink, title: &str, meta: &str) -> El {
    row()
        .w_full()
        .pt(20.0)
        .pb(10.0)
        .justify_between()
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(label(title, i.muted))
        .child(text(meta).font(mono(size::XS)).color(i.icon))
}

/// A settings row: title, description, and a control on the right.
fn set_row(i: &Ink, title: &str, desc: &str, control: El) -> El {
    row()
        .w_full()
        .py(12.0)
        .gap(16.0)
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(3.0)
                .child(text(title).font(sans(size::BASE, 400.0)).color(i.ink))
                .child(text(desc).font(sans(size::SM, 400.0).lh(18.0)).color(i.muted).wrap()),
        )
        .child(control)
}

/// The square-cornered toggle (canvas `Toggle`).
fn toggle(i: &Ink, key: &str, label_text: &str, on: bool, f: fn(&mut AppState)) -> El {
    row()
        .key(key)
        .role("switch")
        .label(label_text)
        .checked(on)
        .focusable(true)
        .size(32.0, 18.0)
        .px(2.0)
        .center_y()
        .radius(9.0)
        .fill(if on { i.accent } else { i.border_strong })
        .on_press(f)
        .child(if on { el().grow(1.0) } else { el() })
        .child(el().size(14.0, 14.0).radius(7.0).fill(i.ink))
}

fn ago(ts: Option<&str>, now: i64) -> String {
    let Some(t) = ts.and_then(|t| time::OffsetDateTime::parse(t, &time::format_description::well_known::Rfc3339).ok()) else {
        return String::new();
    };
    let d = now - t.unix_timestamp();
    match d {
        ..120 => "Active now".into(),
        120..3600 => format!("Last active {} min ago", d / 60),
        3600..86_400 => format!("Last active {} h ago", d / 3600),
        _ => format!("Last active {} days ago", d / 86_400),
    }
}

// ───────────────────────────── Account ─────────────────────────────

fn account(s: &AppState, i: &Ink) -> El {
    let me = s.me.as_ref();
    let email = me.map(|m| m.user.email.clone()).unwrap_or_default();
    let name = me.and_then(|m| m.user.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| email.clone());
    let initials = pm_core::Address::new(me.and_then(|m| m.user.name.as_deref()), email.clone()).initials();
    let plan = me.map(|m| m.plan_name()).unwrap_or("Free");
    let limits = me.map(|m| m.plan_limits);
    let used_mb = s.accounts.len() as u32;
    let used_rules = s
        .settings
        .as_ref()
        .map(|st| st.loaded.rules.iter().filter(|r| r.rule.enabled && r.placement.at_provider()).count() as u32)
        .unwrap_or(0);
    let lim = |used: u32, l: Option<u32>, name: &str| match l {
        Some(l) => meter(i, name, &format!("{used} of {l}"), if l == 0 { 1.0 } else { used as f32 / l as f32 }),
        None => meter(i, name, &format!("{used} · unlimited"), 0.0),
    };
    let synced = match (&s.vault, s.vault_synced_at) {
        (crate::encryption::Vault::Ready, Some(t)) => {
            let secs = t.elapsed().map(|d| d.as_secs()).unwrap_or(0);
            if secs < 60 { "Synced just now".to_owned() } else { format!("Synced {} min ago", secs / 60) }
        }
        (crate::encryption::Vault::Ready, None) => "On".into(),
        _ => "Off".into(),
    };
    let left = col()
        .grow(1.0)
        .w(1.0)
        .child(sec_head(i, "Sign-in methods", "Managed at pentelic.ai"))
        .child(set_row(
            i,
            "Sign-in",
            "Apple, Google, Microsoft, GitHub, an email code or a password. Two-step codes are optional.",
            button(i, "edit-signin", "Manage", None, Tone::Ghost, Size::Sm)
                .on_press_tx(|_: &mut AppState, tx: &mut Tx| parts::open(tx, "https://pentelic.ai/account")),
        ))
        .child(sec_head(i, "Encrypted sync", "We hold no keys"))
        .child(set_row(
            i,
            "Recovery key",
            "Unlocks your setup on a new device when no other device is with you. We can't recover it for you.",
            button(i, "new-recovery", "Start fresh…", None, Tone::Ghost, Size::Sm).on_press(|s: &mut AppState| {
                s.settings = None;
                s.vault = crate::encryption::Vault::Unlock(Box::new({
                    let mut u = crate::encryption::Unlock::new(false);
                    u.confirm_fresh = true;
                    u
                }));
            }),
        ))
        .child(set_row(
            i,
            "Setup sync",
            "Identities, signatures, rules, snoozes, settings",
            text(synced).font(mono(size::XS)).color(if matches!(s.vault, crate::encryption::Vault::Ready) { i.success } else { i.muted }),
        ));
    let plus = me.is_some_and(|m| m.is_plus());
    let right = col()
        .grow(1.0)
        .w(1.0)
        .child(sec_head(i, "Plan", "Billed by Polar"))
        .child(
            row()
                .w_full()
                .py(12.0)
                .justify_between()
                .child(text(format!("Penmail {plan}")).font(sans(size::BASE, 500.0)).color(i.ink))
                .child(text(if plus { "$4.99/mo" } else { "$0" }).font(mono(size::XS)).color(i.muted)),
        )
        .child(
            col()
                .w_full()
                .gap(16.0)
                .pb(16.0)
                .child(lim(s.me.as_ref().map(|m| m.devices_used).unwrap_or(1), limits.and_then(|l| l.devices), "Devices"))
                .child(lim(used_mb, limits.and_then(|l| l.mailboxes), "Mailboxes"))
                .child(lim(used_rules, limits.and_then(|l| l.provider_rules), "Provider rules")),
        )
        .child(
            row()
                .w_full()
                .pt(16.0)
                .gap(8.0)
                .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
                .child(if plus {
                    el()
                } else {
                    button(i, "upgrade", "Upgrade to Plus", None, Tone::Ink, Size::Sm)
                        .on_press(|s: &mut AppState| crate::worker::open_checkout(s.me.is_some()))
                })
                .child(
                    button(i, "manage-sub", "Manage subscription", None, Tone::Ghost, Size::Sm)
                        .on_press(|_: &mut AppState| crate::worker::open_portal()),
                ),
        )
        .child(
            row()
                .pt(8.0)
                .gap(6.0)
                .center_y()
                .child(icon(&icons::EXTERNAL, 12.0).color(i.muted))
                .child(text("Both open pentelic.ai in your browser").font(mono(size::XS)).color(i.muted)),
        )
        .child(sec_head(i, "Session", ""))
        .child(set_row(
            i,
            "Sign out",
            "Sync stops on this Mac. Mail already here stays until you remove it.",
            button(i, "settings-sign-out", "Sign out", None, Tone::Ghost, Size::Sm).on_press(|s: &mut AppState| s.confirm_sign_out = true),
        ));
    col()
        .w_full()
        .child(page_header(
            i,
            "Pentelic account",
            "Account",
            "One free account signs you in and keeps your setup in sync across your devices.",
            button(i, "edit-profile", "Edit profile in browser", None, Tone::Ghost, Size::Sm)
                .on_press_tx(|_: &mut AppState, tx: &mut Tx| parts::open(tx, "https://pentelic.ai/account")),
        ))
        .child(
            row()
                .w_full()
                .py(24.0)
                .gap(16.0)
                .center_y()
                .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                .child(avatar(i, &initials, 40.0))
                .child(
                    col()
                        .gap(4.0)
                        .child(row().gap(10.0).center_y().child(text(name).font(mono(size::XL)).color(i.ink)).child(plan_badge(i, plan)))
                        .child(text(email).font(mono(size::SM)).color(i.muted)),
                ),
        )
        .child(row().w_full().gap(32.0).items_start().child(left).child(right))
}

// ───────────────────────────── Devices ─────────────────────────────

fn devices(s: &AppState, i: &Ink) -> El {
    let st = s.settings.as_ref();
    let list = st.and_then(|st| st.loaded.devices.clone()).unwrap_or_default();
    let limit = s.me.as_ref().and_then(|m| m.plan_limits.devices);
    let plan = s.me.as_ref().map(|m| m.plan_name()).unwrap_or("Free");
    let used = list.len() as u32;
    let now = s.now_secs();
    let mut body = col().w_full();
    if let Some(l) = limit {
        body = body.child(
            row()
                .mt(20.0)
                .w_full()
                .px(20.0)
                .py(16.0)
                .gap(32.0)
                .center_y()
                .fill(i.surface)
                .border(1.0, i.border)
                .child(
                    meter(i, "Devices", &format!("{used} of {l} devices on {plan}"), if l == 0 { 1.0 } else { used as f32 / l as f32 })
                        .w(400.0),
                )
                .child(el().w(1.0).h(32.0).fill(i.border))
                .child(
                    text(if used >= l {
                        "To add another, sign one out or move to Plus."
                    } else {
                        "Each device keeps its own mailbox passwords in its Keychain."
                    })
                    .font(sans(size::SM, 400.0))
                    .color(i.text)
                    .grow(1.0)
                    .wrap(),
                )
                .child(button(i, "see-plus", "See Plus", None, Tone::Ghost, Size::Sm).on_press(|s: &mut AppState| open(s, Section::Plan))),
        );
    }
    body = body.child(sec_head(i, "Signed in", &format!("{used} device{}", if used == 1 { "" } else { "s" })));
    if let Some(e) = st.and_then(|st| st.loaded.devices_error.clone()) {
        body = body.child(text(e).font(sans(size::SM, 400.0)).color(i.warning).mt(12.0));
    }
    for d in list {
        let model = [d.model.clone(), d.os.clone(), d.app_version.clone().map(|v| format!("Penmail {v}"))]
            .into_iter()
            .flatten()
            .filter(|x| !x.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        let id = d.id.clone();
        let confirm = st.and_then(|st| st.confirm_remove.clone()).as_deref() == Some(d.id.as_str());
        let control = if d.current {
            button(i, "this-mac-sign-out", "Sign out", None, Tone::Quiet, Size::Sm).on_press(|s: &mut AppState| s.confirm_sign_out = true)
        } else if confirm {
            row()
                .gap(6.0)
                .child(button(i, &format!("keep-{id}"), "Keep", None, Tone::Quiet, Size::Sm).on_press(|s: &mut AppState| {
                    if let Some(st) = &mut s.settings {
                        st.confirm_remove = None;
                    }
                }))
                .child(button(i, &format!("remove-yes-{id}"), "Sign it out", None, Tone::Ink, Size::Sm).on_press(
                    move |s: &mut AppState| {
                        if let Some(st) = &mut s.settings {
                            st.confirm_remove = None;
                        }
                        if !s.sample {
                            crate::worker::remove_device(id.clone());
                        }
                    },
                ))
        } else {
            button(i, &format!("remove-{}", d.id), "Sign out device", None, Tone::Ghost, Size::Sm).on_press(move |s: &mut AppState| {
                if let Some(st) = &mut s.settings {
                    st.confirm_remove = Some(id.clone());
                }
            })
        };
        body = body.child(
            row()
                .key(format!("device-{}", d.id))
                .w_full()
                .py(14.0)
                .gap(14.0)
                .center_y()
                .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                .child(
                    row()
                        .size(32.0, 32.0)
                        .center()
                        .fill(i.bg)
                        .border(1.0, i.border_strong)
                        .child(icon(&icons::LAPTOP, 16.0).color(i.emphasis)),
                )
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(4.0)
                        .child(row().gap(8.0).center_y().child(text(d.name.clone()).font(sans(size::BASE, 400.0)).color(i.ink)).child(
                            if d.current {
                                row()
                                    .h(18.0)
                                    .px(6.0)
                                    .center()
                                    .fill(i.accent_soft)
                                    .border(1.0, i.accent)
                                    .child(text("This Mac").font(mono(size::XS)).color(i.accent))
                            } else {
                                el()
                            },
                        ))
                        .child(text(model).font(mono(size::XS)).color(i.muted)),
                )
                .child(
                    text(if d.current { "Active now".to_owned() } else { ago(d.last_seen_at.as_deref(), now) })
                        .font(mono(size::XS))
                        .color(if d.current { i.success } else { i.muted })
                        .w(200.0),
                )
                .child(row().w(200.0).justify_end().child(control)),
        );
    }
    let approve_on = s.approve_devices;
    body = body
        .child(sec_head(i, "New devices", "End-to-end encrypted"))
        .child(set_row(
            i,
            "Approve new devices from this Mac",
            "A new device shows a 6-digit code. Approve it here when both codes match.",
            toggle(i, "approve-toggle", "Approve new devices from this Mac", approve_on, |s: &mut AppState| {
                s.approve_devices = !s.approve_devices;
                if !s.sample {
                    crate::worker::set_pref(crate::account::keys::APPROVE_DEVICES, if s.approve_devices { "true" } else { "false" });
                }
            }),
        ))
        .child(set_row(
            i,
            "Signing out a device",
            "Its slot frees up right away. It stops syncing next time it goes online; mail already on it stays there.",
            text("Frees a slot now").font(mono(size::XS)).color(i.muted),
        ));
    col()
        .w_full()
        .child(page_header(
            i,
            "Pentelic account",
            "Devices",
            "Devices signed in to your account. Each device keeps its own mailbox passwords in its Keychain.",
            plan_badge(i, plan),
        ))
        .child(body)
}

// ───────────────────────────── Plan ─────────────────────────────

const COMPARE: [(&str, &str, &str); 12] = [
    ("Full Mac app, unified inbox, every provider", "✓", "✓"),
    ("Reply from the right address, identities, signatures", "✓", "✓"),
    ("Local search, shortcuts, command palette, snooze", "✓", "✓"),
    ("Account sync", "2 devices", "Unlimited"),
    ("Mailboxes", "3", "Unlimited"),
    ("Provider-native rules (run 24/7 on Outlook, Sieve)", "10", "Unlimited"),
    ("Cross-account rules, apply rules to existing mail, iCloud rules", "–", "✓"),
    ("Send later", "–", "✓"),
    ("Follow-up reminders", "–", "✓"),
    ("Templates and snippets", "–", "✓"),
    ("Smart folders and saved searches across accounts", "–", "✓"),
    ("Extra themes and app icons, early-access builds", "–", "✓"),
];

fn plan(s: &AppState, i: &Ink) -> El {
    let plus = s.me.as_ref().is_some_and(|m| m.is_plus());
    let cell = |t: &str, emph: bool| {
        let c = if t == "✓" {
            icon(&icons::CHECK, 14.0).color(i.emphasis)
        } else {
            text(t).font(mono(size::SM)).color(if emph { i.ink } else { i.muted })
        };
        row().w(180.0).px(16.0).h_full().center_y().border_sides([0.0, 0.0, 0.0, 1.0], i.border).child(c)
    };
    let head = |name: &str, price: &str, note: &str, mine: bool| {
        col()
            .w(180.0)
            .px(16.0)
            .py(16.0)
            .gap(6.0)
            .border_sides([0.0, 0.0, 0.0, 1.0], i.border)
            .child(text(name).font(mono(size::MD)).color(i.ink))
            .child(text(price).font(mono(size::XL)).color(i.ink))
            .child(text(note).font(mono(size::XS)).color(if mine { i.accent } else { i.muted }))
    };
    let mut table = col().mt(20.0).w_full().border(1.0, i.border).child(
        row()
            .w_full()
            .items_end()
            .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
            .child(row().grow(1.0).px(16.0).pb(16.0).child(label("Compare plans", i.muted)))
            .child(head("Free", "$0", if plus { "" } else { "Your plan" }, !plus))
            .child(head("Plus", "$4.99/mo", if plus { "Your plan" } else { "Billed monthly" }, plus)),
    );
    for (what, free, p) in COMPARE {
        table = table.child(
            row()
                .w_full()
                .h(36.0)
                .center_y()
                .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                .child(text(what).font(sans(size::SM, 400.0)).color(i.text).grow(1.0).px(16.0).truncate())
                .child(cell(free, false))
                .child(cell(p, true)),
        );
    }
    let cta = row()
        .mt(20.0)
        .w_full()
        .padding(20.0)
        .gap(16.0)
        .center_y()
        .fill(i.surface)
        .border(1.0, i.border)
        .child(
            col()
                .grow(1.0)
                .gap(6.0)
                .child(
                    text("Founder offer. The first 100 subscribers pay $0.99/mo for their first 3 months, then $4.99/mo.")
                        .font(sans(size::SM, 400.0))
                        .color(i.ink)
                        .wrap(),
                )
                .child(
                    text("Cancel anytime. If you go back to Free, nothing is deleted and your provider rules keep running.")
                        .font(sans(size::SM, 400.0))
                        .color(i.muted)
                        .wrap(),
                ),
        )
        .child(
            col()
                .items_end()
                .gap(6.0)
                .child(if plus {
                    button(i, "plan-manage", "Manage subscription", None, Tone::Ghost, Size::Md)
                        .on_press(|_: &mut AppState| crate::worker::open_portal())
                } else {
                    button(i, "plan-upgrade", "Upgrade in browser", None, Tone::Ink, Size::Md)
                        .on_press(|s: &mut AppState| crate::worker::open_checkout(s.me.is_some()))
                })
                .child(
                    row()
                        .gap(6.0)
                        .center_y()
                        .child(icon(&icons::EXTERNAL, 12.0).color(i.muted))
                        .child(text("Checkout by Polar").font(mono(size::XS)).color(i.muted)),
                ),
        );
    col()
        .w_full()
        .child(page_header(
            i,
            "Pentelic account",
            "Plan",
            "Monthly only, no trial. The free plan is the full app.",
            plan_badge(i, if plus { "Plus" } else { "Free" }),
        ))
        .child(table)
        .child(cta)
}

// ───────────────────────────── Privacy ─────────────────────────────

fn privacy(s: &AppState, i: &Ink) -> El {
    col()
        .w_full()
        .child(page_header(i, "System", "Privacy & advanced", "What Penmail sends, and what it never does.", el()))
        .child(sec_head(i, "Crash reports", "Off by default"))
        .child(set_row(
            i,
            "Send crash reports",
            "If Penmail crashes, send the stack trace, app version, macOS version and Mac model to Pentelic. Nothing personal: no mail, addresses, account or IP. Kept 90 days.",
            toggle(i, "crash-toggle", "Send crash reports", s.crash_reports, |s: &mut AppState| {
                s.crash_reports = !s.crash_reports;
                if !s.sample {
                    crate::worker::set_pref(crate::account::keys::CRASH_REPORTS, if s.crash_reports { "true" } else { "false" });
                }
            }),
        ))
        .child(sec_head(i, "Activity", "Once a day"))
        .child(set_row(
            i,
            "Active-today flag",
            "Once a day Penmail tells Pentelic this account was active, for daily and monthly user counts. It carries only the app version.",
            text("Always on").font(mono(size::XS)).color(i.muted),
        ))
        .child(sec_head(i, "Never collected", ""))
        .child(
            col()
                .w_full()
                .py(12.0)
                .gap(8.0)
                .child(text("Mail, subjects, addresses, contacts, which mailboxes you connect, provider tokens, rules or folder names (except inside your encrypted setup).").font(sans(size::SM, 400.0).lh(20.0)).color(i.text).wrap()),
        )
}

// ───────────────────────────── Rules ─────────────────────────────

fn set_filter(f: RuleFilter) -> impl Fn(&mut AppState) + 'static {
    move |s: &mut AppState| {
        if let Some(st) = &mut s.settings {
            st.filter = f;
        }
    }
}

fn rules(s: &AppState, i: &Ink) -> El {
    let Some(st) = &s.settings else { return el() };
    let all = &st.loaded.rules;
    let at = all.iter().filter(|r| r.placement.at_provider()).count();
    let dev = all.len() - at;
    let att = all.iter().filter(|r| r.needs_attention()).count();
    let used = all.iter().filter(|r| r.rule.enabled && r.placement.at_provider()).count() as u32;
    let limit = s.me.as_ref().and_then(|m| m.plan_limits.provider_rules);
    let chips = row()
        .gap(6.0)
        .child(
            chip(i, "All", Some(all.len() as u32), false, st.filter == RuleFilter::All).key("rf-all").on_press(set_filter(RuleFilter::All)),
        )
        .child(
            chip(i, "At provider", Some(at as u32), false, st.filter == RuleFilter::AtProvider)
                .key("rf-provider")
                .on_press(set_filter(RuleFilter::AtProvider)),
        )
        .child(
            chip(i, "On your devices", Some(dev as u32), false, st.filter == RuleFilter::OnDevices)
                .key("rf-devices")
                .on_press(set_filter(RuleFilter::OnDevices)),
        )
        .child(
            chip(i, "Needs attention", Some(att as u32), att > 0, st.filter == RuleFilter::Attention)
                .key("rf-attention")
                .on_press(set_filter(RuleFilter::Attention)),
        );
    let lim = match limit {
        Some(l) => meter(i, "Provider rules", &format!("{used} of {l} rules on Free"), if l == 0 { 1.0 } else { used as f32 / l as f32 }),
        None => meter(i, "Provider rules", &format!("{used} · unlimited on Plus"), 0.0),
    };
    let checked = match (st.loaded.rules_busy, st.loaded.rules_checked) {
        (true, _) => "Checking your providers…".to_owned(),
        (false, Some(t)) => {
            let m = (s.now_secs() - t) / 60;
            format!("Checked {} · stored in your encrypted setup", if m < 1 { "just now".to_owned() } else { format!("{m} min ago") })
        }
        (false, None) => "Stored in your encrypted setup".into(),
    };
    let mut list = col().w_full().child(sec_head(i, "Rules", &checked));
    let shown: Vec<_> = all
        .iter()
        .filter(|r| match st.filter {
            RuleFilter::All => true,
            RuleFilter::AtProvider => r.placement.at_provider(),
            RuleFilter::OnDevices => !r.placement.at_provider(),
            RuleFilter::Attention => r.needs_attention(),
        })
        .collect();
    if shown.is_empty() {
        list = list.child(
            col()
                .w_full()
                .py(40.0)
                .items_center()
                .gap(8.0)
                .child(text(if all.is_empty() { "No rules yet" } else { "Nothing here" }).font(mono(size::MD)).color(i.ink))
                .child(
                    text("Rules you make run at your provider when it can, so they work even when your Mac is asleep.")
                        .font(sans(size::SM, 400.0))
                        .color(i.muted),
                ),
        );
    }
    for r in shown {
        let attention = r.needs_attention();
        let badge_icon = match r.placement {
            _ if attention => &icons::ALERT,
            pm_rules::Placement::Device => &icons::LAPTOP,
            _ => &icons::SERVER,
        };
        let mut badge = row()
            .h(24.0)
            .px(8.0)
            .gap(8.0)
            .center_y()
            .border(1.0, if attention { i.warning } else { i.border_strong })
            .child(icon(badge_icon, 14.0).color(if attention {
                i.warning
            } else if r.placement.at_provider() {
                i.success
            } else {
                i.muted
            }))
            .child(text(r.badge()).font(mono(size::XS)).color(if attention { i.warning } else { i.emphasis }));
        if attention {
            badge = badge.child(el().w(1.0).h(14.0).fill(i.warning)).child(
                text("Repair")
                    .key(format!("repair-{}", r.rule.id))
                    .role("button")
                    .focusable(true)
                    .font(mono(size::XS))
                    .color(i.accent)
                    .on_press(|s: &mut AppState| {
                        if let Some(st) = &mut s.settings {
                            st.loaded.rules_busy = true;
                        }
                        if s.sample {
                            if let Some(st) = &mut s.settings {
                                for r in &mut st.loaded.rules {
                                    r.drift = Some(pm_rules::Drift::InSync);
                                }
                                st.loaded.rules_busy = false;
                            }
                            return;
                        }
                        crate::rules::refresh(true, true);
                    }),
            );
        }
        let id = r.rule.id.clone();
        list = list.child(
            row()
                .key(format!("rule-{}", r.rule.id))
                .w_full()
                .h(58.0)
                .gap(16.0)
                .center_y()
                .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                .child(el().size(8.0, 8.0).radius(4.0).fill(account_hue(r.hue)).mx(4.0))
                .child(
                    col()
                        .w(320.0)
                        .gap(3.0)
                        .child(
                            text(r.rule.name.clone())
                                .font(sans(size::BASE, 400.0))
                                .color(if r.rule.enabled { i.ink } else { i.muted })
                                .truncate(),
                        )
                        .child(text(r.rule.summary()).font(mono(size::XS)).color(i.muted).truncate()),
                )
                .child(text(r.address.clone()).font(mono(size::XS)).color(i.text).w(210.0).truncate())
                .child(row().grow(1.0).child(badge))
                .child(
                    toggle(i, &format!("rule-on-{}", r.rule.id), "Enabled", r.rule.enabled, |_: &mut AppState| {})
                        .on_press(move |s: &mut AppState| toggle_rule(s, &id)),
                ),
        );
    }
    let foot = if all.iter().any(|r| !r.placement.at_provider()) {
        "Providers without rules of their own (iCloud, Resend, IMAP without Sieve) and cross-account rules run on your Macs while Penmail is open. Gmail filters arrive when Gmail support does."
    } else {
        "Penmail tags the rules it installs, so it can tell them from yours and put them back if they change."
    };
    let attn = if att > 0 { format!("{att} needs attention") } else { String::new() };
    let mut content = col()
        .w_full()
        .child(page_header(
            i,
            "Mailboxes",
            "Rules",
            "Penmail installs each rule as your provider's own, so it runs 24/7 even when your Mac is asleep.",
            button(i, "new-rule", "New rule", Some("⌘N"), Tone::Ink, Size::Sm).on_press(|s: &mut AppState| {
                if let Some(st) = &mut s.settings {
                    st.form = Some(crate::settings::RuleForm::default());
                }
            }),
        ))
        .child(row().w_full().pt(20.0).justify_between().items_end().child(chips).child(lim.w(300.0)));
    if let Some(f) = &st.form {
        content = content.child(rule_form(s, i, f));
    }
    content.child(list).child(
        row()
            .w_full()
            .pt(14.0)
            .gap(24.0)
            .justify_between()
            .child(text(foot).font(sans(size::SM, 400.0).lh(19.0)).color(i.muted).wrap().max_w(640.0))
            .child(text(attn).font(mono(size::XS)).color(i.warning)),
    )
}

fn toggle_rule(s: &mut AppState, id: &str) {
    let Some(st) = &mut s.settings else { return };
    let mut next: Vec<pm_rules::Rule> = st.loaded.rules.iter().map(|r| r.rule.clone()).collect();
    if let Some(r) = next.iter_mut().find(|r| r.id == id) {
        r.enabled = !r.enabled;
    }
    if s.sample {
        for r in &mut st.loaded.rules {
            if r.rule.id == id {
                r.rule.enabled = !r.rule.enabled;
            }
        }
        return;
    }
    crate::rules::change(next);
}

fn pick(i: &Ink, key: &str, options: &[&str], at: usize, f: fn(&mut AppState, usize)) -> El {
    let mut r = row().key(key).gap(4.0).wrap();
    for (n, o) in options.iter().enumerate() {
        r = r.child(chip(i, o, None, false, n == at).key(format!("{key}-{n}")).on_press(move |s: &mut AppState| f(s, n)));
    }
    r
}

fn form_mut(s: &mut AppState) -> Option<&mut crate::settings::RuleForm> {
    s.settings.as_mut().and_then(|st| st.form.as_mut())
}

/// The form's text fields. `on_edit` needs a field to write to even when the form just closed, so
/// the search field stands in (it's never visible at the same time).
fn edit_name(s: &mut AppState) -> &mut rune::TextEdit {
    let AppState { settings, search, .. } = s;
    match settings.as_mut().and_then(|st| st.form.as_mut()) {
        Some(f) => &mut f.name,
        None => search,
    }
}

fn edit_value(s: &mut AppState) -> &mut rune::TextEdit {
    let AppState { settings, search, .. } = s;
    match settings.as_mut().and_then(|st| st.form.as_mut()) {
        Some(f) => &mut f.value,
        None => search,
    }
}

fn edit_target(s: &mut AppState) -> &mut rune::TextEdit {
    let AppState { settings, search, .. } = s;
    match settings.as_mut().and_then(|st| st.form.as_mut()) {
        Some(f) => &mut f.target,
        None => search,
    }
}

fn rule_form(s: &AppState, i: &Ink, f: &crate::settings::RuleForm) -> El {
    let names: Vec<String> = s.accounts.iter().map(|a| a.email.clone()).collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let input = |key: &str, edit: &rune::TextEdit, ph: &str, access: fn(&mut AppState) -> &mut rune::TextEdit| {
        rune::text_input(edit, sans(size::SM, 400.0))
            .single_line()
            .key(key)
            .label(ph)
            .placeholder(ph, i.icon)
            .caret_color(i.accent)
            .color(i.ink)
            .w(320.0)
            .px(10.0)
            .py(7.0)
            .fill(i.subtle)
            .border(1.0, i.border)
            .focus_border(i.accent)
            .on_edit(access)
    };
    let line = |name: &str, c: El| {
        row()
            .w_full()
            .gap(16.0)
            .items_start()
            .child(text(name).font(LABEL).text_case(TextCase::Uppercase).color(i.muted).w(90.0).pt(4.0))
            .child(c.grow(1.0).min_w(0.0))
    };
    let save = button(i, "rule-save", "Save rule", Some("↵"), Tone::Ink, Size::Sm).on_press(save_form);
    let mut c = col()
        .key("rule-form")
        .mt(20.0)
        .w_full()
        .padding(20.0)
        .gap(14.0)
        .fill(i.surface)
        .border(1.0, i.border_strong)
        .on_key(|s: &mut AppState, ev: &KeyEvent, _: &mut Tx| {
            match ev.key {
                Key::Escape => {
                    if let Some(st) = &mut s.settings {
                        st.form = None;
                    }
                }
                Key::Enter => save_form(s),
                _ => return false,
            }
            true
        })
        .child(line("Name", input("rule-name", &f.name, "Optional, e.g. Receipts to Receipts", edit_name)))
        .child(line(
            "Mailbox",
            if refs.is_empty() {
                text("Add a mailbox first").font(sans(size::SM, 400.0)).color(i.muted)
            } else {
                pick(i, "rule-mailbox", &refs, f.mailbox, |s, n| {
                    if let Some(f) = form_mut(s) {
                        f.mailbox = n;
                    }
                })
            },
        ))
        .child(line(
            "When",
            pick(i, "rule-when", &WHEN, f.when, |s, n| {
                if let Some(f) = form_mut(s) {
                    f.when = n;
                }
            }),
        ));
    if f.needs_value() {
        c = c.child(line("", input("rule-value", &f.value, "e.g. @receipts.example", edit_value)));
    }
    c = c.child(line(
        "Then",
        pick(i, "rule-then", &THEN, f.then, |s, n| {
            if let Some(f) = form_mut(s) {
                f.then = n;
            }
        }),
    ));
    if f.needs_target() {
        let ph = match f.then {
            5 => "name@example.com",
            1 => "Label",
            _ => "Folder, e.g. Receipts",
        };
        c = c.child(line("", input("rule-target", &f.target, ph, edit_target)));
    }
    if let Some(e) = &f.error {
        c = c.child(text(e.clone()).font(sans(size::SM, 400.0)).color(i.danger));
    }
    c.child(
        row()
            .w_full()
            .pt(8.0)
            .gap(8.0)
            .justify_end()
            .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
            .child(button(i, "rule-cancel", "Cancel", Some("esc"), Tone::Quiet, Size::Sm).on_press(|s: &mut AppState| {
                if let Some(st) = &mut s.settings {
                    st.form = None;
                }
            }))
            .child(if refs.is_empty() { disabled(save) } else { save }),
    )
}

fn save_form(s: &mut AppState) {
    let Some(a) = s.settings.as_ref().and_then(|st| st.form.as_ref()).and_then(|f| s.accounts.get(f.mailbox)).cloned() else { return };
    let id = pm_crypto::random_token(8).unwrap_or_else(|_| "rule".into());
    let Some(st) = &mut s.settings else { return };
    let Some(f) = &mut st.form else { return };
    match f.build(id, crate::rules::mailbox_key(&a)) {
        Ok(rule) => {
            let mut next: Vec<pm_rules::Rule> = st.loaded.rules.iter().map(|r| r.rule.clone()).collect();
            next.push(rule);
            st.form = None;
            if s.sample {
                return;
            }
            crate::rules::change(next);
        }
        Err(e) => f.error = Some(e),
    }
}

// ───────────────────────────── the window ─────────────────────────────

fn keys(s: &mut AppState, ev: &KeyEvent, _: &mut Tx) -> bool {
    if ev.key == Key::Escape && s.settings.as_ref().is_some_and(|st| st.form.is_none()) {
        s.settings = None;
        return true;
    }
    false
}

pub fn view(s: &AppState, i: &Ink) -> El {
    let Some(st) = &s.settings else { return el() };
    let body = match st.section {
        Section::Account => account(s, i),
        Section::Devices => devices(s, i),
        Section::Plan => plan(s, i),
        Section::Rules => rules(s, i),
        Section::Privacy => privacy(s, i),
    };
    let top = row()
        .key("settings-bar")
        .h(38.0)
        .w_full()
        .center_y()
        .fill(i.bg)
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .window_drag()
        .child(
            row().w(240.0).h_full().px(16.0).justify_end().center_y().border_sides([0.0, 1.0, 0.0, 0.0], i.border).child(
                row()
                    .key("settings-back")
                    .role("button")
                    .label("Back to inbox")
                    .focusable(true)
                    .gap(6.0)
                    .center_y()
                    .on_press(|s: &mut AppState| s.settings = None)
                    .child(icon(&icons::ARROW_LEFT, 14.0).color(i.muted))
                    .child(text("Inbox").font(sans(size::SM, 400.0)).color(i.muted)),
            ),
        )
        .child(row().px(20.0).child(label(format!("Settings · {}", st.section.title()), i.muted)));
    let main = col().grow(1.0).min_w(0.0).h_full().fill(i.surface).scroll(ScrollSpec { stick_bottom: false }).child(
        col().w_full().items_center().py(28.0).px(40.0).child(body.max_w(if st.section == Section::Rules { 1040.0 } else { 880.0 })),
    );
    let status = row()
        .h(24.0)
        .w_full()
        .px(12.0)
        .center_y()
        .justify_between()
        .fill(i.bg)
        .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
        .child(
            text(s.notice.as_ref().map(|n| n.0.clone()).unwrap_or_else(|| {
                format!("{} · {} mailbox{}", sync_word(s), s.accounts.len(), if s.accounts.len() == 1 { "" } else { "es" })
            }))
            .font(mono(size::XS))
            .color(i.muted),
        )
        .child(text(format!("Settings · {}", st.section.title())).font(mono(size::XS)).color(i.muted))
        .child(text("Esc inbox").font(mono(size::XS)).color(i.muted));
    col()
        .key("settings")
        .w_full()
        .h_full()
        .fill(i.bg)
        .on_key(keys)
        .child(top)
        .child(row().w_full().grow(1.0).min_h(0.0).child(sidebar(s, i)).child(main))
        .child(status)
}
