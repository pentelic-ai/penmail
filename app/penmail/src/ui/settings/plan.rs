//! Settings > Plan (`Account · 08 Settings · Plan`).

use rune::{El, col, icon, row, text};

use crate::icons;
use crate::state::AppState;
use crate::theme::{Ink, mono, sans, size};
use crate::ui::limit_sheet::plan_badge;
use crate::ui::parts::{Size, Tone, button, label};

use super::page_header;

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

pub(super) fn plan(s: &AppState, i: &Ink, narrow: bool) -> El {
    let plus = s.me.as_ref().is_some_and(|m| m.is_plus());
    let col_w = if narrow { 132.0 } else { 180.0 };
    let cell_px = if narrow { 10.0 } else { 16.0 };
    let cell = |t: &str, emph: bool| {
        let c = if t == "✓" {
            icon(&icons::CHECK, 14.0).color(i.emphasis)
        } else {
            text(t).font(mono(size::SM)).color(if emph { i.ink } else { i.muted }).truncate()
        };
        row().w(col_w).px(cell_px).h_full().center_y().border_sides([0.0, 0.0, 0.0, 1.0], i.border).child(c)
    };
    let head = |name: &str, price: &str, note: &str, mine: bool| {
        col()
            .w(col_w)
            .px(cell_px)
            .py(16.0)
            .gap(6.0)
            .border_sides([0.0, 0.0, 0.0, 1.0], i.border)
            .child(text(name).font(mono(size::MD)).color(i.ink))
            .child(text(price).font(mono(size::XL)).color(i.ink))
            .child(text(note).font(mono(size::XS)).color(if mine { i.accent } else { i.muted }).truncate())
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
                .min_w(0.0)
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
                        .on_press(|s: &mut AppState| s.open_billing_portal())
                } else {
                    button(i, "plan-upgrade", "Upgrade in browser", None, Tone::Ink, Size::Md)
                        .on_press(|s: &mut AppState| s.open_billing_checkout())
                })
                .child(
                    row()
                        .gap(6.0)
                        .center_y()
                        .child(icon(&icons::EXTERNAL, 12.0).color(i.muted))
                        .child(text("Checkout by Polar").font(mono(size::XS)).color(i.muted)),
                ),
        );
    let header_right = row()
        .gap(10.0)
        .center_y()
        .shrink_by(0.0)
        .children(super::account::plan_refresh_status(s, i, "plan-page", None))
        .child(super::account::plan_refresh_button(s, i, "plan-page"))
        .child(plan_badge(i, if plus { "Plus" } else { "Free" }).key("plan-page-badge"));
    col()
        .w_full()
        .child(page_header(i, "Pentelic account", "Plan", "Monthly only, no trial. The free plan is the full app.", header_right))
        .children(super::account::plan_refresh_error_row(s, i, "plan-page").map(|e| e.mt(14.0)))
        .child(table)
        .child(cta)
}
