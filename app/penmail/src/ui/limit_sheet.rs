//! The plan-limit sheet, after "Account · 07 Plan limit sheet" (`oEbqlHQpFa`): what the limit is,
//! a meter, what Plus adds, and "Upgrade in browser". Calm: it explains and steps aside.

use rune::{El, Key, KeyEvent, Tx, col, el, icon, row, text};

use crate::account::Limit;
use crate::icons;
use crate::state::AppState;
use crate::theme::{Ink, LABEL, mono, sans, size};
use crate::ui::parts::{Size, Tone, button, label};

const PLUS: [&str; 6] = [
    "Unlimited mailboxes",
    "Unlimited devices and rules",
    "Send later",
    "Follow-up reminders",
    "Templates and snippets",
    "Smart folders across accounts",
];

fn close(s: &mut AppState) {
    s.limit = None;
}

fn keys(s: &mut AppState, ev: &KeyEvent, _: &mut Tx) -> bool {
    if ev.key == Key::Escape {
        close(s);
        return true;
    }
    false
}

/// A 2 pt meter with its label and count (canvas `AccLimitMeter`).
pub fn meter(i: &Ink, name: &str, value: &str, fill: f32) -> El {
    col()
        .w_full()
        .gap(8.0)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .justify_between()
                .child(label(name, i.muted).shrink_by(0.0))
                .child(text(value).font(mono(size::XS)).color(i.emphasis).min_w(0.0).truncate()),
        )
        .child(row().w_full().h(2.0).fill(i.border).child(el().h_full().w_frac(fill.clamp(0.0, 1.0)).fill(i.ink)))
}

/// The FREE / PLUS badge (canvas `AccPlanBadge`).
pub fn plan_badge(i: &Ink, plan: &str) -> El {
    let plus = plan.eq_ignore_ascii_case("plus");
    row()
        .h(20.0)
        .px(7.0)
        .shrink_by(0.0)
        .center()
        .fill(if plus { i.ink } else { i.subtle })
        .border(1.0, if plus { i.ink } else { i.border_strong })
        .child(text(plan).font(LABEL).text_case(rune::TextCase::Uppercase).color(if plus { i.on_ink } else { i.text }))
}

pub fn sheet(s: &AppState, i: &Ink) -> [El; 2] {
    let Some(limit) = s.limit.clone() else { return [el(), el()] };
    let mut top = col()
        .px(28.0)
        .pt(28.0)
        .child(row().w_full().justify_between().center_y().child(label(limit.eyebrow(), i.muted)).child(plan_badge(i, "Free")))
        .child(text(limit.title()).font(mono(size::XXL).tracking(-0.48).lh(30.0)).color(i.ink).mt(14.0))
        .child(text(limit.body()).font(sans(size::SM, 400.0).lh(20.0)).color(i.muted).wrap().mt(8.0));
    if let Some((name, value, fill)) = limit.meter() {
        top = top.child(meter(i, name, &value, fill).mt(20.0));
    }
    let mut perks = col().w_full().gap(10.0).mt(14.0);
    for pair in PLUS.chunks(2) {
        let mut r = row().w_full().gap(16.0);
        for p in pair {
            r = r.child(
                row()
                    .grow(1.0)
                    .w(1.0)
                    .gap(10.0)
                    .center_y()
                    .child(icon(&icons::CHECK, 14.0).color(i.muted))
                    .child(text(*p).font(sans(size::SM, 400.0)).color(i.emphasis)),
            );
        }
        perks = perks.child(r);
    }
    let plus = col()
        .mx(28.0)
        .mt(24.0)
        .pt(20.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
        .child(row().w_full().justify_between().center_y().child(text("Penmail Plus").font(mono(size::MD)).color(i.ink)).child(
            row().center_y().child(text("$4.99").font(mono(size::MD)).color(i.ink)).child(text("/mo").font(mono(size::XS)).color(i.muted)),
        ))
        .child(perks)
        .child(
            text("Founder offer. The first 100 subscribers pay $0.99/mo for 3 months.").font(sans(size::SM, 400.0)).color(i.text).mt(18.0),
        );
    let devices = matches!(limit, Limit::Devices { .. });
    let mut actions =
        row().gap(8.0).center_y().child(button(i, "limit-not-now", "Not now", Some("esc"), Tone::Ghost, Size::Md).on_press(close));
    if devices {
        actions = actions.child(button(i, "limit-devices", "Sign out a device", None, Tone::Ghost, Size::Md).on_press_tx(
            |s: &mut AppState, tx: &mut Tx| {
                crate::ui::parts::open(tx, "https://pentelic.ai/account");
                close(s);
            },
        ));
    }
    actions = actions.child(button(i, "limit-upgrade", "Upgrade in browser", None, Tone::Ink, Size::Md).default_button().on_press(
        |s: &mut AppState| {
            s.open_billing_checkout();
            close(s);
        },
    ));
    let footer = row()
        .mt(24.0)
        .w_full()
        .px(28.0)
        .py(14.0)
        .justify_between()
        .center_y()
        .fill(i.bg)
        .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
        .child(if devices {
            el()
        } else {
            row()
                .gap(6.0)
                .center_y()
                .child(icon(&icons::EXTERNAL, 12.0).color(i.muted))
                .child(text("Opens in your browser").font(mono(size::XS)).color(i.muted))
        })
        .child(actions);
    let panel = col()
        .key("limit-sheet")
        .role("dialog")
        .label(limit.title())
        .modal(true, close)
        .key_layer(keys)
        .w(560.0)
        .fill(i.surface)
        .border(1.0, i.border)
        .shadow(12.0, 32.0, i.shadow)
        .child(top)
        .child(plus)
        .child(footer);
    crate::motion::overlay("limit-layer", i, 0.55, |p| col().items_center().pt(38.0).child(p), panel, crate::motion::sheet_in, (0.5, 0.3))
}

/// "Sign out of Penmail?": what happens, then Cancel / Sign out.
pub fn sign_out_sheet(s: &AppState, i: &Ink) -> [El; 2] {
    let close = |s: &mut AppState| s.confirm_sign_out = false;
    let email = s.me.as_ref().map(|m| m.user.email.clone()).unwrap_or_else(|| "your Pentelic account".into());
    let panel = col()
        .key("sign-out-sheet")
        .role("alertdialog")
        .label("Sign out of Penmail?")
        .modal(true, close)
        .key_layer(|s: &mut AppState, ev: &KeyEvent, _: &mut Tx| {
            if ev.key == Key::Escape {
                s.confirm_sign_out = false;
                return true;
            }
            false
        })
        .w(480.0)
        .fill(i.surface)
        .border(1.0, i.border)
        .shadow(12.0, 32.0, i.shadow)
        .child(
            col()
                .padding(28.0)
                .child(label("Session", i.muted))
                .child(text("Sign out of Penmail?").font(mono(size::XXL).tracking(-0.48)).color(i.ink).mt(14.0))
                .child(
                    text(format!(
                        "This Mac leaves {email} and its device slot frees up. Setup sync stops here; mail already on this Mac stays until you remove it."
                    ))
                    .font(sans(size::SM, 400.0).lh(20.0))
                    .color(i.muted)
                    .wrap()
                    .mt(8.0),
                ),
        )
        .child(
            row()
                .w_full()
                .px(28.0)
                .py(14.0)
                .gap(8.0)
                .justify_end()
                .fill(i.bg)
                .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
                .child(button(i, "sign-out-cancel", "Cancel", Some("esc"), Tone::Ghost, Size::Md).on_press(close))
                .child(button(i, "sign-out-confirm", "Sign out", None, Tone::Ink, Size::Md).default_button().on_press(
                    |s: &mut AppState| {
                        s.confirm_sign_out = false;
                        crate::worker::sign_out();
                    },
                )),
        );
    crate::motion::overlay(
        "sign-out-layer",
        i,
        0.55,
        |p| col().items_center().justify_center().child(p),
        panel,
        crate::motion::sheet_in,
        (0.5, 0.5),
    )
}
