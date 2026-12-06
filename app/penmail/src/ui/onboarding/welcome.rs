//! "Onboarding · 01 Welcome" (and 10, light): the wordmark, the line, and the hero, with
//! mailboxes on the left converging into one unified list on the right, each reply routed back
//! out through the address it arrived at.
//!
//! Motion: the wires carry a travelling packet (`wireflow`, `pkt-travel`), rows stagger in
//! 140 ms apart (`--dur-hero`), live dots pulse. Rune reduces it to the still composition.

use rune::{El, LoopSpec, col, el, icon, row, text};

use super::stagger;
use crate::motion::{self, Enter};
use crate::onboarding::{self, Step};
use crate::state::{AppState, ProviderChoice};
use crate::theme::{Ink, account_hue, mono, pixel, sans, size};
use crate::ui::parts::{self, ProviderBadgeSize, dot, kbd, label, provider_badge};

/// The hero's mailboxes: (provider, address, hue).
const SOURCES: [(ProviderChoice, &str, u8); 6] = [
    (ProviderChoice::Microsoft, "support@fernhill.example", 3),
    (ProviderChoice::OtherImap, "billing@northwind.example", 1),
    (ProviderChoice::Microsoft, "alex.rivera@outlook.example", 2),
    (ProviderChoice::Resend, "hello@harbor.example", 4),
    (ProviderChoice::Fastmail, "me@alexrivera.example", 6),
    (ProviderChoice::ICloud, "alex@icloud.example", 7),
];

/// The unified list: (from, subject, time, received at, unread).
const MAIL: [(&str, &str, &str, usize, bool); 6] = [
    ("Mira Santos", "Can't export report to PDF", "9:41", 0, true),
    ("Stripe", "Your payout of $4,218.40 is on the way", "9:12", 1, true),
    ("Jordan Lee · Brightwater", "Re: Portal access for new team members", "8:47", 2, true),
    ("Resend", "Domain lakeside.example verified", "8:15", 3, false),
    ("GitHub", "[example/app] PR #8812 review requested", "7:54", 4, false),
    ("Apple", "Your receipt from Apple", "7:18", 5, false),
];

const ROW_H: f32 = 52.0;

pub(super) fn view(s: &AppState, i: &Ink) -> (El, El) {
    let begin = parts::button(i, "onb-begin", "Get started", None, parts::Tone::Ink, parts::Size::Lg)
        .default_button()
        .on_press(|s: &mut AppState| onboarding::go(s, Step::Providers));
    let reconnecting = !onboarding::to_reconnect(s).is_empty();
    let sub = if reconnecting {
        "Your setup arrived from your other Mac. Reconnect its mailboxes once on this Mac and everything is where you left it."
    } else {
        "Connect every mailbox once. Reply automatically from the address each thread landed in."
    };
    let body = col()
        .w_full()
        .max_w(920.0)
        .items_center()
        .child(text("Penmail").font(pixel(size::XL5)).color(i.ink).enter(motion::rise(6.0), motion::HERO))
        .child(text("Every inbox. One window.").font(mono(size::XL).tracking(-0.4)).color(i.emphasis).mt(18.0))
        .child(text(sub).font(sans(size::MD, 400.0)).color(i.muted).mt(10.0))
        .child(hero(i).mt(36.0))
        .child(row().mt(32.0).gap(12.0).child(begin))
        .child(
            row()
                .mt(14.0)
                .gap(8.0)
                .center_y()
                .child(text("Press").font(mono(size::XS)).color(i.muted))
                .child(kbd(i, "↵"))
                .child(text("to begin · about two minutes").font(mono(size::XS)).color(i.muted)),
        );
    let version = format!("v{} · macOS", env!("PENMAIL_VERSION"));
    (body, parts::status_plain(i, "Open source · MIT · Your mail never touches our servers", &version))
}

fn hero(i: &Ink) -> El {
    let n = SOURCES.len();
    let mut left = col().key("hero-sources").w(280.0).border_sides([0.0, 1.0, 0.0, 0.0], i.border);
    left = left.child(head(i, &format!("{n} mailboxes"), Some(("sync", i.success))));
    for (k, (p, addr, hue)) in SOURCES.iter().enumerate() {
        left = left.child(stagger(
            row()
                .h(ROW_H)
                .w_full()
                .px(14.0)
                .gap(10.0)
                .center_y()
                .border_sides([0.0, 0.0, if k + 1 < n { 1.0 } else { 0.0 }, 0.0], i.border)
                .child(parts::account_dot(*hue, 8.0))
                .child(provider_badge(i, *p, ProviderBadgeSize::Sm))
                .child(text(*addr).font(mono(size::XS)).color(i.emphasis).truncate().grow(1.0)),
            k,
            0.14,
        ));
    }
    // The wires: one lane per mailbox into a single trunk, a packet travelling each.
    let mut wires = col().key("hero-wires").w(84.0).border_sides([0.0, 1.0, 0.0, 0.0], i.border);
    wires = wires.child(
        row()
            .h(30.0)
            .w_full()
            .center()
            .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
            .child(icon(&crate::icons::CHEVRON_RIGHT, 12.0).color(i.icon)),
    );
    for (k, (_, _, hue)) in SOURCES.iter().enumerate() {
        let lane = row()
            .h(ROW_H)
            .w_full()
            .center_y()
            .child(el().w(42.0).h(1.0).fill(i.border_strong))
            .child(el().w(1.0).h(ROW_H).fill(i.border))
            .child(el().grow(1.0).h(1.0).fill(i.border));
        let packet = el()
            .pin(Some(0.0), Some(ROW_H / 2.0 - 1.5), None, None)
            .size(10.0, 3.0)
            .fill(account_hue(*hue))
            .looping(LoopSpec { delay: k as f64 * 0.42, ..LoopSpec::slide(2.8, [0.0, 0.0], [7.4, 0.0]).easing(motion::EASE_IN_OUT) });
        wires = wires.child(col().w_full().child(lane).child(packet).clip_soft(0.0));
    }
    let mut right = col().key("hero-inbox").grow(1.0).min_w(0.0);
    right = right.child(head(i, "All inboxes", None).child(text("unified · auto-route replies").font(mono(size::XS)).color(i.muted)));
    for (k, (from, subject, time, via, unread)) in MAIL.iter().enumerate() {
        let (_, addr, hue) = SOURCES[*via];
        let hl = k == 0;
        let r = row()
            .h(ROW_H)
            .w_full()
            .pl(14.0)
            .pr(14.0)
            .gap(10.0)
            .center_y()
            .fill(if hl { i.accent_soft } else { rune::Color::TRANSPARENT })
            .border_sides([0.0, 0.0, if k + 1 < MAIL.len() { 1.0 } else { 0.0 }, 2.0], i.border)
            .child(el().size(6.0, 6.0).radius(3.0).fill(if *unread { i.accent } else { rune::Color::TRANSPARENT }))
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(4.0)
                    .child(
                        row()
                            .w_full()
                            .child(text(*from).font(sans(size::SM, if *unread { 600.0 } else { 400.0 })).color(i.ink).grow(1.0).truncate())
                            .child(text(*time).font(mono(size::XS)).color(i.muted)),
                    )
                    .child(
                        row()
                            .w_full()
                            .gap(8.0)
                            .center_y()
                            .child(
                                text(*subject)
                                    .font(sans(size::SM, 400.0))
                                    .color(if *unread { i.emphasis } else { i.muted })
                                    .grow(1.0)
                                    .truncate(),
                            )
                            .child(parts::account_dot(hue, 6.0))
                            .child(
                                text(if hl { format!("reply via {addr}") } else { addr.to_owned() }).font(mono(size::XS)).color(if hl {
                                    i.emphasis
                                } else {
                                    i.muted
                                }),
                            ),
                    ),
            )
            .child(el().pin(Some(0.0), Some(0.0), None, Some(0.0)).w(2.0).fill(if hl { i.accent } else { account_hue(hue) }));
        right = right.child(stagger(r, k, 0.14));
    }
    row().key("hero").w_full().fill(i.surface).border(1.0, i.border).child(left).child(wires).child(right)
}

fn head(i: &Ink, title: &str, live: Option<(&str, rune::Color)>) -> El {
    let mut r = row()
        .h(30.0)
        .w_full()
        .px(14.0)
        .gap(8.0)
        .center_y()
        .justify_between()
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(label(title, i.muted));
    if let Some((t, c)) = live {
        r = r.child(row().gap(6.0).center_y().child(dot(c, Some(motion::PULSE_LIVE))).child(text(t).font(mono(size::XS)).color(i.muted)));
    }
    r
}
