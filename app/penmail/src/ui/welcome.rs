//! "Account · 01 Welcome / Sign in" (`uvn6IVZwpp`) and "Account · 02 Waiting for browser"
//! (`gop5-NTfwv`).

use rune::{El, Tx, col, el, icon, row, text};

use crate::icons;
use crate::motion;
use crate::state::{AppState, Phase};
use crate::theme::{Ink, mono, pixel, sans, size};
use crate::ui::parts::{self, Size, Tone, button, label, status_plain, window};

const PRIVACY: &str = "https://pentelic.ai/privacy";
const TERMS: &str = "https://pentelic.ai/terms";
const SOURCE: &str = "https://github.com/pentelic-ai/penmail";

/// Starts (or restarts) sign-in: cancels any prior pending wait, makes a fresh PKCE attempt,
/// opens the browser, and shows the waiting screen.
pub fn start_sign_in(s: &mut AppState, tx: &mut Tx) {
    crate::worker::cancel_sign_in();
    let Some(attempt) = crate::worker::begin_sign_in(crate::state::device_name()) else { return };
    s.sign_in_seq = crate::state::next_oauth_seq();
    s.sign_in_url = attempt.url();
    s.sign_in = Some(attempt);
    s.sign_in_error = None;
    s.sign_in_received = false;
    s.sign_in_started_at = Some(tx.clock());
    s.sign_in_focus_returned_at = None;
    s.sign_in_abandoned = false;
    s.copied = false;
    s.phase = Phase::Waiting;
    if !rune::is_headless() {
        parts::open(tx, &s.sign_in_url);
    }
}

fn feature(i: &Ink, ic: &'static rune::Icon, title: &str, body: &str, first: bool) -> El {
    col()
        .grow(1.0)
        .gap(8.0)
        .px(22.0)
        .py(20.0)
        .border_sides([0.0, 0.0, 0.0, if first { 0.0 } else { 1.0 }], i.border)
        .child(icon(ic, 16.0).color(i.muted))
        .child(text(title).font(mono(size::SM)).color(i.ink))
        .child(text(body).font(sans(size::SM, 400.0).lh(17.0)).color(i.muted).wrap())
}

fn link(i: &Ink, key: &'static str, label_text: &str, url: &'static str) -> El {
    text(label_text)
        .key(key)
        .role("link")
        .focusable(true)
        .font(mono(size::XS))
        .color(i.accent)
        .on_press_tx(move |_: &mut AppState, tx: &mut Tx| parts::open(tx, url))
}

pub fn welcome(_s: &AppState, i: &Ink) -> El {
    let sep = || text("·").font(mono(size::XS)).color(i.muted);
    let cta =
        button(i, "sign-in", "Continue with Pentelic account", Some("↵"), Tone::Ink, Size::Lg).default_button().on_press_tx(start_sign_in);
    let content = col()
        .w_full()
        .max_w(760.0)
        .items_center()
        .child(icon(&icons::MARK, 64.0).color(i.ink))
        .child(text("Penmail").font(pixel(size::XL5)).color(i.ink).mt(28.0))
        .child(text("Every inbox. One window.").font(mono(size::XL).tracking(-0.4)).color(i.emphasis).mt(18.0))
        .child(
            text("Reply from the address each message was sent to, without switching accounts.")
                .font(sans(size::MD, 400.0))
                .color(i.muted)
                .mt(8.0),
        )
        .child(
            col().mt(40.0).items_center().gap(14.0).child(cta).child(
                row()
                    .gap(6.0)
                    .center_y()
                    .child(icon(&icons::EXTERNAL, 14.0).color(i.muted))
                    .child(text("Opens pentelic.ai/sign-in in your browser").font(mono(size::XS)).color(i.muted)),
            ),
        )
        .child(
            row()
                .mt(44.0)
                .w_full()
                .fill(i.surface)
                .border(1.0, i.border)
                .child(feature(
                    i,
                    &icons::REFRESH,
                    "Your setup on every Mac",
                    "Identities, signatures, rules, snoozes and settings sync between your devices.",
                    true,
                ))
                .child(feature(
                    i,
                    &icons::SHIELD,
                    "End-to-end encrypted",
                    "The key stays on your devices and in a recovery key you keep. We hold no keys.",
                    false,
                ))
                .child(feature(
                    i,
                    &icons::MAIL,
                    "Mail stays direct",
                    "Penmail talks to your providers from this Mac. Mail never touches Pentelic servers.",
                    false,
                )),
        )
        .child(
            text("A Pentelic account is free. It signs you in and keeps your setup in sync. Sign in with Apple, Google, Microsoft, GitHub, or your email (a one-time code or a password).")
                .font(sans(size::SM, 400.0).lh(20.0))
                .color(i.muted)
                .max_w(560.0)
                .wrap()
                .align(rune::Align::Center)
                .mt(28.0),
        )
        .child(
            row()
                .mt(12.0)
                .gap(10.0)
                .center_y()
                .child(link(i, "privacy", "Privacy", PRIVACY))
                .child(sep())
                .child(link(i, "terms", "Terms", TERMS))
                .child(sep())
                .child(link(i, "source", "Source on GitHub", SOURCE)),
        );
    let main = col().w_full().items_center().justify_center().px(48.0).pb(24.0).child(content);
    let version = format!("v{} · macOS", env!("PENMAIL_VERSION"));
    window(i, "Welcome", None, main, status_plain(i, "Open source · MIT · Your mail never touches our servers", &version))
}

pub fn waiting(s: &AppState, i: &Ink) -> El {
    let url = if s.sign_in_url.is_empty() { "https://pentelic.ai/sign-in?client=penmail".to_owned() } else { s.sign_in_url.clone() };
    let status = match &s.sign_in_error {
        Some(_) => row()
            .gap(6.0)
            .center_y()
            .child(el().size(6.0, 6.0).radius(3.0).fill(i.danger))
            .child(text("sign-in failed").font(mono(size::XS)).color(i.danger)),
        None => parts::live_label("waiting-label", i.accent, "waiting for browser", motion::PULSE_WAITING),
    };
    let link_box = col()
        .mt(36.0)
        .w_full()
        .fill(i.surface)
        .border(1.0, i.border)
        .border_layout()
        .child(
            row()
                .h(32.0)
                .px(14.0)
                .center_y()
                .justify_between()
                .fill(i.bg)
                .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                .child(label("Sign-in link", i.muted))
                .child(status),
        )
        .child(
            row()
                .padding(14.0)
                .gap(12.0)
                .center_y()
                .child(text(url.clone()).key("sign-in-url").font(mono(size::SM)).color(i.emphasis).truncate().grow(1.0).selectable(true))
                .child(parts::copy_button(i, "copy-link", "Copy link", s.copied, None, Size::Sm).on_press_tx(
                    move |s: &mut AppState, tx: &mut Tx| {
                        tx.copy(s.sign_in_url.clone());
                        s.copied = true;
                        s.fx.copied_at = Some(tx.clock());
                    },
                )),
        );
    let note = match &s.sign_in_error {
        Some(e) => text(format!("{e} Try again, or copy the link into any browser on this Mac."))
            .font(sans(size::SM, 400.0))
            .color(i.danger)
            .wrap()
            .align(rune::Align::Center),
        None if s.sign_in_abandoned => text("Still signing in? If you closed the browser, cancel or open the browser again.")
            .key("sign-in-abandoned")
            .font(sans(size::SM, 400.0))
            .color(i.emphasis)
            .wrap()
            .align(rune::Align::Center),
        None => {
            text("Browser didn't open? Copy the link and paste it into any browser on this Mac.").font(sans(size::SM, 400.0)).color(i.muted)
        }
    };
    let content = col()
        .w_full()
        .max_w(620.0)
        .items_center()
        .child(parts::spinner("sign-in-spinner", parts::Spin::Lg, i.emphasis))
        .child(text("Finish signing in in your browser").font(mono(size::XXXL).tracking(-0.64).lh(36.0)).color(i.ink).mt(28.0))
        .child(
            text("We opened pentelic.ai in your default browser. Sign in there and Penmail picks up where you left off.")
                .font(sans(size::BASE, 400.0).lh(22.0))
                .color(i.muted)
                .max_w(520.0)
                .wrap()
                .align(rune::Align::Center)
                .mt(12.0),
        )
        .child(link_box)
        .child(note.mt(14.0))
        .child(
            row()
                .mt(32.0)
                .gap(12.0)
                .center_y()
                .child(button(i, "cancel", "Cancel", Some("esc"), Tone::Quiet, Size::Md).on_press(cancel))
                .child(button(i, "open-again", "Open browser again", None, Tone::Ghost, Size::Md).on_press_tx(start_sign_in)),
        );
    let main =
        col().w_full().items_center().justify_center().px(48.0).pb(24.0).child(content).on_escape(|s: &mut AppState, _: &mut Tx| cancel(s));
    window(
        i,
        "Sign in",
        Some("Step 1 of 3"),
        main,
        status_plain(i, "Signed in with a private browser session · PKCE, no password stored in Penmail", "esc cancel"),
    )
}

pub fn cancel(s: &mut AppState) {
    crate::worker::cancel_sign_in();
    s.sign_in = None;
    s.sign_in_seq = 0;
    s.sign_in_url.clear();
    s.sign_in_error = None;
    s.sign_in_received = false;
    s.sign_in_started_at = None;
    s.sign_in_focus_returned_at = None;
    s.sign_in_abandoned = false;
    s.copied = false;
    s.phase = Phase::Welcome;
}
