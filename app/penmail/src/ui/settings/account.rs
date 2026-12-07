//! Settings > Account (`Account · 05 Settings · Account`).
//!
//! Per-method sign-in rows without passkeys (lead decision 7), member-since date, recovery key
//! rotation, plan meters, and Danger-zone Delete account confirmation.

use rune::{Color, El, Tx, col, icon, row, text};

use crate::icons;
use crate::motion;
use crate::state::AppState;
use crate::theme::{Ink, mono, sans, size};
use crate::ui::limit_sheet::{meter, plan_badge};
use crate::ui::parts::{self, Size, Tone, avatar, button, label};

use super::{page_header, sec_head, set_row_dense, set_row_styled};

/// Small muted Refresh text button with a refresh glyph that spins while `/me` is fetching.
pub(super) fn plan_refresh_button(s: &AppState, i: &Ink, key_prefix: &str) -> El {
    let spinning = s.plan_refresh.is_spinning();
    let refresh_ic = if spinning {
        motion::looped(
            row().key(format!("{key_prefix}-refresh-spin")).size(12.0, 12.0).center().child(icon(&icons::REFRESH, 12.0).color(i.accent)),
            motion::SPIN_ICON,
        )
    } else {
        row().key(format!("{key_prefix}-refresh-icon")).size(12.0, 12.0).center().child(icon(&icons::REFRESH, 12.0).color(i.muted))
    };
    let mut btn = row()
        .key(format!("{key_prefix}-refresh"))
        .role("button")
        .label("Refresh")
        .help(if spinning { "Checking your plan…" } else { "Check your plan now" })
        .focusable(!spinning)
        .disabled(spinning)
        .h(18.0)
        .pl(5.0)
        .pr(1.0)
        .gap(5.0)
        .shrink_by(0.0)
        .center_y()
        .hover_fill(if spinning { Color::TRANSPARENT } else { i.hover })
        .focus_ring(2.0, 2.0, i.accent)
        .press_scale(0.98)
        .press_motion(motion::out(motion::FAST), motion::out(motion::FAST))
        .child(refresh_ic)
        .child(text("Refresh").font(mono(size::XS)).color(if spinning { i.accent } else { i.muted }));
    if !spinning {
        btn = btn.on_press(|s: &mut AppState| s.refresh_plan_manual());
    }
    btn
}

/// Muted status label shown next to the Refresh button ("Checking…", "Checked just now", or
/// optional idle metadata like "Billed by Polar").
pub(super) fn plan_refresh_status(s: &AppState, i: &Ink, key_prefix: &str, fallback_meta: Option<&str>) -> Option<El> {
    if s.plan_refresh.is_spinning() {
        Some(text("Checking…").key(format!("{key_prefix}-refresh-status")).font(mono(size::XS)).color(i.muted).shrink_by(0.0))
    } else if let Some(checked) = s.plan_refresh.checked_label(s.now_secs()) {
        Some(text(checked).key(format!("{key_prefix}-refresh-status")).font(mono(size::XS)).color(i.muted).shrink_by(0.0))
    } else {
        fallback_meta.map(|meta| text(meta).font(mono(size::XS)).color(i.muted).truncate())
    }
}

/// Inline offline reason shown when pentelic.ai cannot be reached.
pub(super) fn plan_refresh_error_row(s: &AppState, i: &Ink, key_prefix: &str) -> Option<El> {
    let err = s.plan_refresh.error.as_ref()?;
    Some(
        row()
            .key(format!("{key_prefix}-refresh-error"))
            .role("status")
            .label(err.clone())
            .w_full()
            .px(10.0)
            .py(8.0)
            .gap(8.0)
            .items_start()
            .fill(crate::theme::srgb_mix(i.surface, i.warning, 0.06))
            .border(1.0, i.border)
            .border_sides([1.0, 1.0, 1.0, 2.0], i.warning)
            .child(row().pt(1.0).shrink_by(0.0).child(icon(&icons::WIFI_OFF, 13.0).color(i.warning)))
            .child(text(err.clone()).font(sans(size::XS, 400.0).lh(16.0)).color(i.warning).wrap().grow(1.0).min_w(0.0)),
    )
}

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
    let plan_head = row()
        .key("account-plan-head")
        .w_full()
        .pt(17.0)
        .pb(6.0)
        .gap(12.0)
        .center_y()
        .justify_between()
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(label("Plan", i.muted).shrink_by(0.0))
        .child(
            row()
                .gap(8.0)
                .center_y()
                .min_w(0.0)
                .shrink()
                .children(plan_refresh_status(s, i, "account-plan", Some("Billed by Polar")))
                .child(plan_refresh_button(s, i, "account-plan")),
        );
    let right = col()
        .grow(1.0)
        .w(1.0)
        .min_w(0.0)
        .child(plan_head)
        .children(plan_refresh_error_row(s, i, "account-plan").map(|e| e.mt(10.0)))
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
                .children((!plus).then(|| {
                    button(i, "upgrade", "Upgrade to Plus", None, Tone::Ink, Size::Sm)
                        .on_press(|s: &mut AppState| s.open_billing_checkout())
                }))
                .child(
                    button(i, "manage-sub", "Manage subscription", None, Tone::Ghost, Size::Sm)
                        .on_press(|s: &mut AppState| s.open_billing_portal()),
                ),
        )
        .child(
            row().pt(8.0).gap(6.0).center_y().child(icon(&icons::EXTERNAL, 12.0).color(i.muted)).child(
                text(if plus { "Opens pentelic.ai in your browser" } else { "Both open pentelic.ai in your browser" })
                    .font(mono(size::XS))
                    .color(i.muted),
            ),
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
