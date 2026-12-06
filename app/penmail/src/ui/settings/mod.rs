//! Settings, after the canvas frames "Account · 05 Settings · Account" (`LSaCJijTVc`), "06 Devices"
//! (`f41hYnDz93`), "08 Plan" (`ytRNHhYIOg`) and "09 Rules" (`EgnQI--KFN`): a 240 pt sidebar of
//! sections, a page header, and the section's content.

mod account;
mod devices;
mod plan;
mod privacy;
mod rules;

use rune::{El, Key, KeyEvent, ScrollSpec, Tx, col, el, icon, row, text};

use crate::icons;
use crate::settings::Section;
use crate::state::AppState;
use crate::theme::{Ink, mono, sans, size};
use crate::ui::limit_sheet::plan_badge;
use crate::ui::parts::{avatar, label};

pub(super) fn open(s: &mut AppState, sec: Section) {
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

pub(super) fn page_header(i: &Ink, eyebrow: &str, title: &str, subtitle: &str, right: El) -> El {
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

pub(super) fn sec_head(i: &Ink, title: &str, meta: &str) -> El {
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
pub(super) fn set_row(i: &Ink, title: &str, desc: &str, control: El) -> El {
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
        Section::Account => account::account(s, i),
        Section::Devices => devices::devices(s, i),
        Section::Plan => plan::plan(s, i),
        Section::Rules => rules::rules(s, i),
        Section::Privacy => privacy::privacy(s, i),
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
        // `panein`: each section rises 4 pt and fades in over `--dur-pane` (keyed by section).
        col().w_full().items_center().py(28.0).px(40.0).child(crate::motion::pane_in(
            body.max_w(if st.section == Section::Rules { 1040.0 } else { 880.0 }).key(format!("settings-pane-{}", st.section.title())),
        )),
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
