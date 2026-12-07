//! "Onboarding · 01 Welcome" (and 10, light): the wordmark, the line, and the hero, with
//! mailboxes on the left converging into one unified list on the right, each reply routed back
//! out through the address it arrived at.
//!
//! Motion: the wires carry a travelling packet (`wireflow`, `pkt-travel`), rows stagger in
//! 140 ms apart (`--dur-hero`), live dots pulse. Rune reduces it to the still composition.

use rune::{El, col, el, icon, row, text};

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
const WIRES_W: f32 = 84.0;
/// One wire's time in flight (`pkt-travel`, 3.6 s).
const FLIGHT: f64 = 3.6;

/// The wires between the mailboxes and the list, in the column's own points: from the middle of
/// each mailbox row on the left to the middle of the list on the right.
fn wire(k: usize, n: usize) -> Vec<[f32; 2]> {
    let y0 = ROW_H * (k as f32 + 0.5);
    let y1 = ROW_H * n as f32 / 2.0;
    motion::bezier([0.0, y0], [WIRES_W * 0.41, y0], [WIRES_W * 0.61, y1], [WIRES_W - 2.0, y1], 32)
}

/// The convergence: hairlines, marching hue dashes, travelling envelopes and the hub port.
fn convergence(i: &Ink) -> El {
    let n = SOURCES.len();
    let size = [WIRES_W, ROW_H * n as f32];
    let mut base = rune::Shape::new();
    for k in 0..n {
        base = base.stroke(wire(k, n), 1.0, i.border_strong);
    }
    let hub = [WIRES_W - 4.0, ROW_H * n as f32 / 2.0];
    let mut c = el().key("hero-convergence").size(size[0], size[1]).clip_soft(0.0).shape(base);
    for (k, (_, _, hue)) in SOURCES.iter().enumerate() {
        let pts = wire(k, n);
        c = c.child(motion::marching_dashes(&pts, size, 5.0, 5.0, 6.25, 1.25, account_hue(*hue).alpha(0.75)).key(format!("wire-{k}")).pin(
            Some(0.0),
            Some(0.0),
            None,
            None,
        ));
    }
    // Envelopes on four of the lanes, as the frame shows four in flight (idle loop, key only).
    if motion::idle_loops_active() {
        for (slot, k) in [0usize, 2, 3, 5].into_iter().enumerate() {
            let pts = wire(k, n);
            let at = [-7.0, ROW_H * (k as f32 + 0.5) - 5.5];
            let beats = envelope_beats(k, &pts, at);
            c = c.child(
                row()
                    .key(format!("envelope-{k}"))
                    .pin(Some(at[0]), Some(at[1]), None, None)
                    .size(14.0, 11.0)
                    .center()
                    .fill(i.surface)
                    .border(1.0, account_hue(SOURCES[k].2))
                    .child(icon(&crate::icons::MAIL, 9.0).color(i.ink))
                    .sequence(rune::Sequence::new(beats).repeating().delay(slot as f64 * FLIGHT / 4.0)),
            );
        }
    }
    c.child(el().key("hero-hub").pin(Some(hub[0] - 3.0), Some(hub[1] - 3.0), None, None).size(6.0, 6.0).radius(3.0).fill(i.accent))
}

/// The travel beats for lane `k`, built once (the loop engine keeps `'static` beats).
fn envelope_beats(k: usize, pts: &[[f32; 2]], at: [f32; 2]) -> &'static [rune::Beat] {
    use std::sync::OnceLock;
    static LANES: OnceLock<std::sync::Mutex<Vec<Option<&'static [rune::Beat]>>>> = OnceLock::new();
    let lanes = LANES.get_or_init(|| std::sync::Mutex::new(vec![None; 8]));
    let mut lanes = lanes.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    lanes[k].get_or_insert_with(|| motion::travel_beats(pts, at, FLIGHT))
}

pub(super) fn view(s: &AppState, i: &Ink) -> (El, El) {
    let begin = parts::button(i, "onb-begin", "Get started", None, parts::Tone::Ink, parts::Size::Lg)
        .default_button()
        .on_press(|s: &mut AppState| onboarding::go(s, Step::Providers));
    let import_btn = parts::button(i, "onb-import", "I have a config file", None, parts::Tone::Ghost, parts::Size::Lg)
        .on_press_tx(|_s: &mut AppState, tx| onboarding::open_config_file(tx));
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
        .child(row().mt(32.0).gap(12.0).child(begin).child(import_btn))
        .child(
            row()
                .mt(14.0)
                .gap(8.0)
                .center_y()
                .child(text("Press").font(mono(size::XS)).color(i.muted))
                .child(kbd(i, "↵"))
                .child(text("to begin ·").font(mono(size::XS)).color(i.muted))
                .child(kbd(i, "⌘ I"))
                .child(text("import config").font(mono(size::XS)).color(i.muted)),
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
    // The wires (motion-06): a curved hairline from each mailbox converges on the unified list's
    // middle; over each, its account hue in dashes marching inward (`flow-dash`), and an
    // envelope travelling it (`pkt-travel`), the lanes staggered.
    let wires = col().key("hero-wires").w(WIRES_W).border_sides([0.0, 1.0, 0.0, 0.0], i.border).child(
        row()
            .h(30.0)
            .w_full()
            .center()
            .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
            .child(icon(&crate::icons::ARROW_RIGHT, 13.0).color(i.icon)),
    );
    let wires = wires.child(convergence(i));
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
            .center_y()
            .fill(if hl { i.accent_soft } else { rune::Color::TRANSPARENT })
            .border_sides([0.0, 0.0, if k + 1 < MAIL.len() { 1.0 } else { 0.0 }, 2.0], i.border)
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(4.0)
                    .child(
                        row()
                            .w_full()
                            .gap(8.0)
                            .center_y()
                            .child(el().size(6.0, 6.0).radius(3.0).fill(if *unread { i.accent } else { rune::Color::TRANSPARENT }))
                            .child(text(*from).font(sans(size::SM, if *unread { 600.0 } else { 400.0 })).color(i.ink).grow(1.0).truncate())
                            .child(text(*time).font(mono(size::XS)).color(i.muted)),
                    )
                    .child(
                        row()
                            .w_full()
                            .pl(14.0)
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
    // `inbox-pulse`: the unified list's edge brightens toward ink as each envelope lands.
    let right = motion::looped_shadow(right.key("hero-inbox-edge"), i.accent);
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
