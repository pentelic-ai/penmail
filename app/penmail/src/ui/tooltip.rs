//! Shared tooltip styling and helpers, matching Doop's `tip-in` pill (`inbox-08-collapsed-rail`):
//! 30 pt tall on `--color-surface`, 1 pt `--color-border-strong` border, square corners,
//! Inter 12 pt medium `--color-ink` label, OpenMono 12 pt `--color-muted` keycaps,
//! multi-layer drop shadow, 500 ms open delay, 1 s warm skip-delay along toolbars,
//! and `--dur-fast` fade-in / 75% fade-out.

use pm_core::{AuthResults, AuthTone};
use rune::{El, HelpKey, HelpLook, Shadow, Side};

use crate::keys::{Command, Keymap};
use crate::motion;
use crate::theme::{Ink, mono, sans, size};

/// Penmail's [`HelpLook`] for Rune's built-in tooltip layer (`Cx::help_look`).
///
/// When `instant_for_scene` is true (static `--snap` scenes holding one tooltip open with
/// `El::help_open`), fade duration is set to 0 so frame 0 settles at full opacity.
pub fn look(i: &Ink, instant_for_scene: bool) -> HelpLook {
    let mut h = HelpLook::system(i.is_dark())
        .fill(i.surface)
        .ink(i.ink)
        .ring(1.0, i.border_strong)
        .radius(0.0)
        .padding(10.0, 6.0)
        .font(sans(size::XS, 500.0).lh(18.0))
        .keycaps(i.hover, i.muted, mono(size::XS).lh(12.0), false)
        .keycap_shape(18.0, 5.0, 0.0, 3.0, 8.0)
        .row_gap(4.0)
        .max_width(Some(280.0))
        .gap(8.0)
        .margin(8.0)
        .side(Side::Bottom)
        .delay(0.5)
        .skip_delay(1.0)
        .shadows([
            Shadow { x: 0.0, y: 12.0, blur: 24.0, spread: -4.0, color: i.shadow, inset: false },
            Shadow { x: 0.0, y: 4.0, blur: 10.0, spread: -2.0, color: i.shadow, inset: false },
        ]);
    if instant_for_scene {
        h = h.fade(0.0, 0.0, 1.0);
    } else {
        h = h.fade(f64::from(motion::FAST), f64::from(motion::exit(motion::FAST)), 0.97);
    }
    h
}

/// Attaches a command's canonical name from [`Command::label`] and its active preset keycaps.
pub fn cmd(el: El, km: &Keymap, command: Command) -> El {
    cmd_label(el, km, command.label(), command)
}

/// Attaches a custom contextual label (for example `"Unstar"` or `"Expand sidebar"`) together
/// with `command`'s active preset keycaps.
pub fn cmd_label(el: El, km: &Keymap, label: impl Into<String>, command: Command) -> El {
    let caps = km.tooltip_caps(command);
    if caps.is_empty() { el.help(label) } else { el.help(label).help_keys(caps) }
}

/// Appends a secondary tooltip row with `command`'s canonical name and active preset keycaps.
pub fn cmd_row(el: El, km: &Keymap, command: Command) -> El {
    cmd_row_label(el, km, command.label(), command)
}

/// Appends a secondary tooltip row with a custom label and `command`'s active preset keycaps.
pub fn cmd_row_label(el: El, km: &Keymap, label: impl Into<String>, command: Command) -> El {
    let caps = km.tooltip_caps(command);
    if caps.is_empty() { el.help_row(label) } else { el.help_row(label).help_keys(caps) }
}

/// Attaches a label and static keycap tokens (for compose-local or modal-local shortcuts).
pub fn keys<K: Into<HelpKey>>(el: El, label: impl Into<String>, caps: impl IntoIterator<Item = K>) -> El {
    el.help(label).help_keys(caps)
}

/// Disables a control visually and interactively, with a tooltip explaining why.
pub fn disabled(el: El, reason: impl Into<String>) -> El {
    crate::ui::parts::disabled(el).help(reason)
}

/// Plain-language explanation for an SPF/DKIM/DMARC authentication badge in the route bar.
pub fn auth_explanation(auth: &AuthResults) -> &'static str {
    match auth.badge().map(|(_, tone)| tone) {
        Some(AuthTone::Warn) => "The sender's domain couldn't be verified. Be careful with links.",
        Some(AuthTone::Pass) => "The sender's domain passed email authentication checks.",
        Some(AuthTone::Neutral) | None => "No sender authentication record was provided for this message.",
    }
}

/// Attaches a plain-language tooltip (plus raw SPF/DKIM/DMARC breakdown) to an auth badge.
pub fn auth_badge(el: El, auth: &AuthResults) -> El {
    let tip = el.help(auth_explanation(auth));
    match auth.detail() {
        Some(detail) => tip.help_row(detail),
        None => tip,
    }
}

/// Attaches a plain-language tooltip to a static `SPF · DKIM pass` badge.
pub fn auth_pass(el: El) -> El {
    el.help("The sender's domain passed email authentication checks.").help_row("SPF pass · DKIM pass")
}
