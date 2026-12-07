//! Settings > Account (`Account · 05 Settings · Account`).
//!
//! Per-method sign-in rows without passkeys (lead decision 7), member-since date, recovery key
//! rotation, plan meters, and Danger-zone Delete account confirmation.

use rune::{El, Tx, col, el, icon, row, text};

use crate::icons;
use crate::state::AppState;
use crate::theme::{Ink, mono, sans, size};
use crate::ui::limit_sheet::{meter, plan_badge};
use crate::ui::parts::{self, Size, Tone, avatar, button};

use super::{page_header, sec_head, set_row_dense, set_row_styled};

fn member_since(created: Option<&str>) -> Option<String> {
    let raw = created?;
    let dt = time::OffsetDateTime::parse(raw, &time::format_description::well_known::Rfc3339).ok()?;
    let m = match dt.month() {
        time::Month::January => "Jan",
        time::Month::February => "Feb",
        time::Month::March => "Mar",
        time::Month::April => "Apr",
        time::Month::May => "May",
        time::Month::June => "Jun",
        time::Month::July => "Jul",
        time::Month::August => "Aug",
        time::Month::September => "Sep",
        time::Month::October => "Oct",
        time::Month::November => "Nov",
        time::Month::December => "Dec",
    };
    Some(format!("{m} {}", dt.year()))
}

pub(super) fn account(s: &AppState, i: &Ink) -> El {
    let me = s.me.as_ref();
    let email = me.map(|m| m.user.email.clone()).unwrap_or_default();
    let since = member_since(me.and_then(|m| m.user.created_at.as_deref()));
    let email_line = match since {
        Some(dt) => format!("{email} · member since {dt}"),
        None => email.clone(),
    };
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
        .min_w(0.0)
        .child(sec_head(i, "Sign-in methods", "Managed at pentelic.ai"))
        .child(set_row_dense(i, "Sign in with Apple", &email, text("Connected").font(mono(size::XS)).color(i.success)))
        .child(set_row_dense(i, "Email code", "A one-time code sent to your email", text("On").font(mono(size::XS)).color(i.muted)))
        .child(set_row_styled(
            i,
            "Two-step verification",
            "Optional. Asks for a code from an authenticator app.",
            button(i, "turn-on-2fa", "Turn on", None, Tone::Ghost, Size::Sm)
                .on_press_tx(|_: &mut AppState, tx: &mut Tx| parts::open(tx, "https://pentelic.ai/account")),
            9.0,
            i.emphasis,
            false,
        ))
        .child(sec_head(i, "Encrypted sync", "We hold no keys"))
        .child(set_row_dense(
            i,
            "Recovery key",
            "Saved Dec 5. We can't recover it for you.",
            button(i, "new-recovery", "Make a new key", None, Tone::Ghost, Size::Sm).on_press(|s: &mut AppState| {
                s.settings = None;
                s.vault = crate::encryption::Vault::Unlock(Box::new({
                    let mut u = crate::encryption::Unlock::new(false);
                    u.confirm_fresh = true;
                    u
                }));
            }),
        ))
        .child(set_row_styled(
            i,
            "Setup sync",
            "Identities, signatures, rules, snoozes, settings",
            text(synced).font(mono(size::XS)).color(if matches!(s.vault, crate::encryption::Vault::Ready) { i.success } else { i.muted }),
            9.0,
            i.emphasis,
            false,
        ));
    let plus = me.is_some_and(|m| m.is_plus());
    let right = col()
        .grow(1.0)
        .w(1.0)
        .min_w(0.0)
        .child(sec_head(i, "Plan", "Billed by Polar"))
        .child(
            row()
                .w_full()
                .py(12.0)
                .justify_between()
                .child(text(format!("Penmail {plan}")).font(sans(size::MD, 500.0)).color(i.emphasis))
                .child(text(if plus { "$4.99/mo" } else { "$0" }).font(mono(size::XS)).color(i.muted)),
        )
        .child(
            col()
                .w_full()
                .gap(14.0)
                .pb(16.0)
                .child(lim(s.me.as_ref().map(|m| m.devices_used).unwrap_or(1), limits.and_then(|l| l.devices), "Devices"))
                .child(lim(used_mb, limits.and_then(|l| l.mailboxes), "Mailboxes"))
                .child(lim(used_rules, limits.and_then(|l| l.provider_rules), "Provider rules")),
        )
        .child(
            row()
                .w_full()
                .pt(14.0)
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
        .child(set_row_dense(
            i,
            "Sign out",
            "Sync stops on this Mac. Mail already here stays until you remove it.",
            button(i, "settings-sign-out", "Sign out", None, Tone::Ghost, Size::Sm).on_press(|s: &mut AppState| s.confirm_sign_out = true),
        ))
        .child(set_row_styled(
            i,
            "Delete account",
            "Deletes your account, encrypted setup and device list. Your mailboxes are not touched.",
            button(i, "settings-delete-account", "Delete account", None, Tone::Danger, Size::Sm).on_press(|s: &mut AppState| {
                if let Some(st) = &mut s.settings {
                    st.confirm_delete_account = true;
                }
            }),
            10.0,
            i.danger,
            false,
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
            row().w_full().py(18.0).gap(16.0).center_y().child(avatar(i, &initials, 40.0)).child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(4.0)
                    .child(
                        row()
                            .w_full()
                            .min_w(0.0)
                            .gap(10.0)
                            .center_y()
                            .child(text(name).font(mono(size::XL)).color(i.ink).truncate())
                            .child(plan_badge(i, plan)),
                    )
                    .child(text(email_line).font(mono(size::SM)).color(i.muted).truncate()),
            ),
        )
        .child(row().w_full().gap(32.0).items_start().child(left).child(right))
}
