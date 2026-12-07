//! The Penmail motion system, from "Motion · 01 Principles & Tokens" (`motion-01`) on the Doop
//! canvas: five durations, three curves, and the loops the canvas components run. `docs/MOTION.md`
//! lists every animation in the designs and where it lives here.
//!
//! - Timed changes use the canvas curves as written ([`out`], [`in_out`], [`pop`]).
//! - Things that get retargeted mid-flight (selection, panes, widths) use springs tuned to land
//!   with the same feel ([`spring`]): a critically damped spring of 0.68× the token's duration
//!   matches `--ease-out` to within a frame at 50 % and 98 % of travel.
//! - Reduce Motion (System Settings › Accessibility › Display) is honoured by Rune: travel,
//!   scale and size land at once, opacity and colour cross-fade, loops hold a calm pose.

// The whole token set lives here, whether or not every screen uses every token yet.
#![allow(dead_code)]

use std::cell::Cell;

use rune::{Anim, Beat, Curve, Cycle, Easing, El, LoopSpec, Sequence, Spring, SpringPair, Transition};

thread_local! {
    static IDLE_LOOPS_ACTIVE: Cell<bool> = const { Cell::new(true) };
}

/// Whether idle loops should animate during the current view build (`true` while the main window
/// is key and Reduce Motion is off; defaults to `true` outside [`with_idle_loops`]).
pub fn idle_loops_active() -> bool {
    IDLE_LOOPS_ACTIVE.with(Cell::get)
}

/// Runs `f` with [`idle_loops_active`] set to `active`, restoring the previous value on exit.
pub fn with_idle_loops<R>(active: bool, f: impl FnOnce() -> R) -> R {
    struct Reset(bool);
    impl Drop for Reset {
        fn drop(&mut self) {
            IDLE_LOOPS_ACTIVE.with(|c| c.set(self.0));
        }
    }
    let prev = IDLE_LOOPS_ACTIVE.with(|c| c.replace(active));
    let _guard = Reset(prev);
    f()
}

/// `--dur-fast`: hover, press, keycap tap.
pub const FAST: f32 = 0.120;
/// `--dur-row`: row and list changes (archive slide and collapse, J/K highlight, toggles).
pub const ROW: f32 = 0.180;
/// `--dur-pane`: panes, sheets, toasts.
pub const PANE: f32 = 0.240;
/// Inline banners and queued cards (`bnrin`, `qin`, states-03/04): 260 ms ease-out.
pub const BANNER_IN: f32 = 0.260;
/// `--dur-page`: layout transitions (sidebar collapse, focus mode, staggered rows).
pub const PAGE: f32 = 0.320;
/// `--dur-hero`: onboarding heroes.
pub const HERO: f32 = 0.600;

/// `--ease-out` `cubic-bezier(0.32, 0.72, 0, 1)`: immediate launch, long glide. The default.
pub const EASE_OUT: Easing = Easing::cubic(0.32, 0.72, 0.0, 1.0);
/// `--ease-in-out` `cubic-bezier(0.65, 0, 0.35, 1)`: anchored layout shifts, pulses, crossfades.
pub const EASE_IN_OUT: Easing = Easing::cubic(0.65, 0.0, 0.35, 1.0);
/// `--ease-pop` `cubic-bezier(0.34, 1.56, 0.64, 1)`: micro only (unread dot, star, verified
/// check). Never rows or panes.
pub const EASE_POP: Easing = Easing::cubic(0.34, 1.56, 0.64, 1.0);

/// `d` seconds on `--ease-out`.
pub const fn out(d: f32) -> Curve {
    Curve::tween(d, EASE_OUT)
}
/// `d` seconds on `--ease-in-out`.
pub const fn in_out(d: f32) -> Curve {
    Curve::tween(d, EASE_IN_OUT)
}
/// `d` seconds on `--ease-pop`.
pub const fn pop(d: f32) -> Curve {
    Curve::tween(d, EASE_POP)
}

/// A critically damped spring that lands like `--ease-out` over `d` seconds.
pub const fn spring(d: f32) -> Spring {
    Spring::new(d * 0.68, 0.0)
}
/// Springs for the five tokens.
pub const SPRING_FAST: Spring = spring(FAST);
pub const SPRING_ROW: Spring = spring(ROW);
pub const SPRING_PANE: Spring = spring(PANE);
pub const SPRING_PAGE: Spring = spring(PAGE);
/// `--ease-pop` as a spring: about 10 % overshoot, for retargetable micro pops.
pub const SPRING_POP: Spring = Spring::new(0.24, 0.4);

/// Exits run 25 % faster than entrances (`motion-04`: the palette dismisses in 120 ms).
pub const fn exit(d: f32) -> f32 {
    d * 0.75
}

/// A presence pair on `--ease-out`: in over `d`, out over 75 % of it.
pub fn presence(d: f32) -> (Anim, Anim) {
    (out(d).into(), out(exit(d)).into())
}

/// `rowin`, `panein`, `coachin`, `fadein`: in from `dy` points below, fading.
pub fn rise(dy: f32) -> Transition {
    Transition::offset(0.0, dy).combined(Transition::opacity())
}

/// `palin`, `sheetin`, `hudin`, `popin`, `winin`, `cardin`: from `dy` points and `scale`, fading.
pub fn lift(dy: f32, scale: f32) -> Transition {
    Transition::offset(0.0, dy).combined(Transition::scale(scale))
}

/// Applies an enter/exit transition on the canvas curves.
pub trait Enter {
    /// Enters with `t` over `d` seconds of `--ease-out`, exits in 75 % of that.
    fn enter(self, t: Transition, d: f32) -> Self;
}

impl Enter for El {
    fn enter(self, t: Transition, d: f32) -> El {
        let (i, o) = presence(d);
        self.transition(t).transition_motion(i, o)
    }
}

/// Springs for overlays that may be retargeted (open then quickly closed).
pub const PANE_PAIR: SpringPair = SpringPair::new(SPRING_PANE, Spring::new(PANE * 0.68 * 0.75, 0.0));

// ───────────────────────────── overlays (motion-04) ─────────────────────────────

/// A full-window scrim (`scrimin`, `pal-scrim`): fades in over 200 ms, out in 120 ms.
pub fn scrim(e: El) -> El {
    e.transition(Transition::opacity()).transition_motion(out(0.20), out(FAST))
}

/// A modal overlay as two root children: a dimming scrim of `alpha`, and a full-window layer
/// holding `panel` (placed by `place`) above it. They stay siblings so each plays its own exit
/// (a removed element takes its subtree with it). The layer carries the panel's entrance, built
/// by `enter` with the scale origin `origin` (where the panel sits, in window fractions), so
/// scaling the transparent layer looks like scaling the panel about it. Add both with
/// `El::children`.
/// The dark theme's scrim alpha (theme.rs), the reference the overlays' strengths are set on.
const DARK_SCRIM_A: f32 = 0.56;

pub fn overlay(
    key: &str,
    ink: &crate::theme::Ink,
    alpha: f32,
    place: impl FnOnce(El) -> El,
    panel: El,
    enter: fn(El, rune::Vec2) -> El,
    origin: (f32, f32),
) -> [El; 2] {
    let full = |e: El| e.pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0));
    [
        // `alpha` is the overlay's strength on the dark theme; the light theme's softer scrim
        // (brand-03) scales it by the same ratio.
        scrim(full(rune::el().key(format!("{key}-scrim")).fill(ink.scrim.alpha(alpha * ink.scrim.a / DARK_SCRIM_A)))),
        enter(full(place(panel).key(key.to_owned())), rune::Vec2::new(origin.0, origin.1)),
    ]
}

fn lift_at(dy: f32, scale: f32, origin: rune::Vec2) -> Transition {
    Transition::offset(0.0, dy).combined(Transition::scale_anchor(scale, origin))
}

/// The command palette (`palin`, `pal-dialog`): from −6 pt and 0.98 over 160 ms, out in 120 ms.
pub fn palette_in(e: El, origin: rune::Vec2) -> El {
    e.transition(lift_at(-6.0, 0.98, origin)).transition_motion(out(0.16), out(FAST))
}

/// Sheets and dialogs (`sheetin`, `cardin`): from −8 pt and 0.985 over `--dur-pane`.
pub fn sheet_in(e: El, origin: rune::Vec2) -> El {
    e.transition(lift_at(-8.0, 0.985, origin)).transition_motion(out(PANE), out(exit(PANE)))
}

/// The compose window (`winin`): from +8 pt and 0.985 over `--dur-pane`; on its way out (sent)
/// it lifts 8 pt (`send-lift`).
pub fn window_in(e: El, origin: rune::Vec2) -> El {
    e.transition(Transition::asymmetric(lift_at(8.0, 0.985, origin), lift_at(-8.0, 0.985, origin))).transition_motion(out(PANE), out(PANE))
}

/// The compose window coming back after undo send (`undo-composer-in`): down from −8 pt, where
/// it lifted away to.
pub fn window_rewind(e: El, origin: rune::Vec2) -> El {
    e.transition(lift_at(-8.0, 0.985, origin)).transition_motion(out(PANE), out(PANE))
}

/// Anchored menus and pickers (`popin`, `hudin`, `mpop`): from −4 pt and 0.985 over 160 ms.
pub fn menu_in(e: El) -> El {
    e.enter(lift(-4.0, 0.985), 0.16)
}

/// A menu that opens upward from its anchor (`popup`): from +6 pt.
pub fn menu_up(e: El) -> El {
    e.enter(lift(6.0, 0.985), 0.18)
}

/// Settings and full-window panes (`panein`): rises 4 pt and fades in over `--dur-pane`.
pub fn pane_in(e: El) -> El {
    e.enter(rise(4.0), PANE)
}

// ───────────────────────────── send (motion-03) ─────────────────────────────

/// The undo ring (`ring-drain`): an arc from 12 o'clock, clockwise, `frac` of the way round.
pub fn ring(d: f32, frac: f32, track: rune::Color, fill: rune::Color) -> El {
    let frac = frac.clamp(0.0, 1.0);
    el_ring(d, frac, track, fill)
}

fn el_ring(d: f32, frac: f32, track: rune::Color, fill: rune::Color) -> El {
    rune::el().size(d, d).shape_with(move |[w, h], _| {
        let r = w.min(h) / 2.0 - 1.5;
        let (cx, cy) = (w / 2.0, h / 2.0);
        let n = 48;
        let pts = |a: f32| -> Vec<[f32; 2]> {
            (0..=((n as f32 * a).ceil() as usize).max(1))
                .map(|k| {
                    let t = (k as f32 / n as f32).min(a) * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
                    [cx + r * t.cos(), cy + r * t.sin()]
                })
                .collect()
        };
        let s = rune::Shape::new().stroke(pts(1.0), 1.5, track);
        if frac > 0.0 { s.stroke(pts(frac), 2.0, fill) } else { s }
    })
}

/// `chk` / `chk-draw`: a tick that draws on.
pub fn draw_on(e: El) -> El {
    e.transition(Transition::draw()).transition_motion(out(PAGE), out(FAST))
}

// ───────────────────────────── haptics (motion-07) ─────────────────────────────

/// "Motion · 07 Haptics & sound": what each moment feels like on a Force Touch trackpad. macOS
/// has three patterns (level change, alignment, generic); Rune maps these onto them and skips
/// them where the hardware or the user's settings don't allow. Sounds are off: the frame keeps
/// them opt-in, and Penmail has no sound setting yet.
pub mod haptic {
    use rune::{Haptic, ImpactStrength};
    /// Send commits after the undo window (`levelChange`, a snap).
    pub const SENT: Haptic = Haptic::Selection;
    /// Snooze lands (`generic`, a soft click).
    pub const SNOOZE: Haptic = Haptic::Impact(ImpactStrength::Medium);
    /// One detent per From identity step (`alignment`, a wheel tick).
    pub const FROM_STEP: Haptic = Haptic::Impact(ImpactStrength::Light);
    /// Undo send rewinds (`generic`, a soft tap).
    pub const UNDO_SEND: Haptic = Haptic::Impact(ImpactStrength::Medium);
    /// An SMTP or auth error (`generic` ×2, a knock); the second follows 140 ms later.
    pub const ERROR: Haptic = Haptic::Impact(ImpactStrength::Heavy);
    /// Message row or folder lifts into a drag (`alignment`, a crisp pick-up detent).
    pub const DRAG_LIFT: Haptic = Haptic::Impact(ImpactStrength::Light);
    /// Dragged message crosses onto a valid sidebar drop folder (`levelChange`).
    pub const DROP_TARGET: Haptic = Haptic::Selection;
}

/// Gap between the two taps of the error haptic knock (motion-07: 140 ms).
const KNOCK_GAP_SECS: f64 = 0.140;

/// Plays the haptics state asked for since the last frame. Call from `poll`.
pub fn play_haptics(fx: &mut Fx, tx: &mut rune::Tx) -> bool {
    if fx.haptics.is_empty() {
        if fx.knock
            && let Some(at) = fx.knock_at
        {
            let left = at + KNOCK_GAP_SECS - tx.clock();
            if left <= 0.0 {
                fx.knock = false;
                fx.knock_at = None;
                tx.haptic(haptic::ERROR);
            } else {
                tx.wake_after_key(rune::WakeKey::new(4), std::time::Duration::from_secs_f64(left));
            }
        }
        return false;
    }
    for h in fx.haptics.drain(..) {
        tx.haptic(h);
    }
    if fx.knock {
        fx.knock_at = Some(tx.clock());
        tx.wake_after_key(rune::WakeKey::new(4), std::time::Duration::from_secs_f64(KNOCK_GAP_SECS));
    }
    false
}

// ───────────────────────────── paths (motion-06) ─────────────────────────────

/// A cubic bezier sampled into a polyline of `n + 1` points.
pub fn bezier(p0: [f32; 2], c1: [f32; 2], c2: [f32; 2], p3: [f32; 2], n: usize) -> Vec<[f32; 2]> {
    (0..=n)
        .map(|k| {
            let t = k as f32 / n as f32;
            let u = 1.0 - t;
            let w = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
            [w[0] * p0[0] + w[1] * c1[0] + w[2] * c2[0] + w[3] * p3[0], w[0] * p0[1] + w[1] * c1[1] + w[2] * c2[1] + w[3] * p3[1]]
        })
        .collect()
}

/// Cumulative arc length at each point of `pts`.
pub fn arc_lengths(pts: &[[f32; 2]]) -> Vec<f32> {
    let mut acc = 0.0;
    let mut out = Vec::with_capacity(pts.len());
    out.push(0.0);
    for w in pts.windows(2) {
        acc += ((w[1][0] - w[0][0]).powi(2) + (w[1][1] - w[0][1]).powi(2)).sqrt();
        out.push(acc);
    }
    out
}

/// The point `d` points along `pts` (with `len` from [`arc_lengths`]).
pub fn point_at(pts: &[[f32; 2]], len: &[f32], d: f32) -> [f32; 2] {
    let d = d.clamp(0.0, *len.last().unwrap_or(&0.0));
    let k = len.partition_point(|&l| l < d).clamp(1, pts.len() - 1);
    let (a, b) = (pts[k - 1], pts[k]);
    let span = (len[k] - len[k - 1]).max(1e-4);
    let t = (d - len[k - 1]) / span;
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}

/// The stretch of `pts` from `from` to `to` points along it.
pub fn slice_path(pts: &[[f32; 2]], len: &[f32], from: f32, to: f32) -> Vec<[f32; 2]> {
    let mut out = vec![point_at(pts, len, from)];
    for (k, p) in pts.iter().enumerate() {
        if len[k] > from && len[k] < to {
            out.push(*p);
        }
    }
    out.push(point_at(pts, len, to));
    out
}

/// `flow-dash` (motion-06): a dashed wire whose dashes march along it (`dash` on, `gap` off, at
/// `speed` points a second), drawn as `PHASES` copies of the dash pattern a fraction of a period
/// apart, cross-faded on the shared wall clock so the dashes glide. Under Reduce Motion the first
/// copy holds still.
pub fn marching_dashes(pts: &[[f32; 2]], size: [f32; 2], dash: f32, gap: f32, speed: f32, width: f32, color: rune::Color) -> El {
    const PHASES: usize = 8;
    // A triangle window per copy: copy k is fully shown at k / PHASES of the period and hands
    // over to its neighbours linearly, so the copies always sum to one.
    const STOPS: &[(f32, f32)] = &[(0.0, 1.0), (0.125, 0.0), (0.875, 0.0), (1.0, 1.0)];
    let len = arc_lengths(pts);
    let total = *len.last().unwrap_or(&0.0);
    let period = dash + gap;
    let active = idle_loops_active();
    let count = if active { PHASES } else { 1 };
    let mut layer = rune::el().size(size[0], size[1]);
    for k in 0..count {
        let shift = period * k as f32 / PHASES as f32;
        let mut shape = rune::Shape::new();
        let mut s = shift - period;
        while s < total {
            let (a, b) = (s.max(0.0), (s + dash).min(total));
            if b > a {
                shape = shape.stroke(slice_path(pts, &len, a, b), width, color);
            }
            s += period;
        }
        let mut child = rune::el().size(size[0], size[1]).pin(Some(0.0), Some(0.0), None, None).shape(shape);
        if active {
            let cycle = rune::Cycle {
                period: period / speed,
                phase: k as f32 / PHASES as f32,
                stops: STOPS,
                still: if k == 0 { 1.0 } else { 0.0 },
                fps: rune::Cycle::DISPLAY_RATE,
            };
            child = child.cycle(cycle);
        }
        layer = layer.child(child);
    }
    layer
}

/// `pkt-travel`: beats that carry an element along `pts` once every `period` seconds, at a
/// constant speed, fading in over the first 8 % and out over the last 10 %. `at` is where the
/// element's own origin sits; built once and kept for the life of the app (the loop engine
/// takes `'static` beats).
pub fn travel_beats(pts: &[[f32; 2]], at: [f32; 2], period: f64) -> &'static [Beat] {
    let len = arc_lengths(pts);
    let total = *len.last().unwrap_or(&1.0);
    let n = 24;
    let mut beats = Vec::with_capacity(n + 3);
    for k in 0..=n {
        let f = k as f32 / n as f32;
        // The CSS runs 6 % → 94 % of the path; the fades sit at its ends.
        let d = total * (0.06 + 0.88 * f);
        let p = point_at(pts, &len, d);
        let opacity = if f < 0.09 {
            f / 0.09
        } else if f > 0.89 {
            ((1.0 - f) / 0.11).max(0.0)
        } else {
            1.0
        };
        let b = Beat::new(period * f as f64).translate(p[0] - at[0], p[1] - at[1]).opacity(opacity).easing(Easing::LINEAR);
        beats.push(b);
    }
    Box::leak(beats.into_boxed_slice())
}

// ───────────────────────────── loops ─────────────────────────────

/// `st-spin-cell`: `0%,100% .2 · 25% 1 · 55% .2` on `--ease-in-out`, sampled at 40 points so the
/// eased segments ride the wall clock exactly.
const SPIN_STOPS: &[(f32, f32)] = &[
    (0.000, 0.200),
    (0.025, 0.207),
    (0.050, 0.233),
    (0.075, 0.290),
    (0.100, 0.402),
    (0.125, 0.600),
    (0.150, 0.798),
    (0.175, 0.910),
    (0.200, 0.967),
    (0.225, 0.993),
    (0.250, 1.000),
    (0.280, 0.993),
    (0.310, 0.967),
    (0.340, 0.910),
    (0.370, 0.798),
    (0.400, 0.600),
    (0.430, 0.402),
    (0.460, 0.290),
    (0.490, 0.233),
    (0.520, 0.207),
    (0.550, 0.200),
    (1.000, 0.200),
];
/// The spinner's period: 720 ms.
pub const SPIN_PERIOD: f32 = 0.72;

/// One cell of the 2×2 loader (canvas `StSpinner`): cells light clockwise from the top left,
/// 180 ms apart. Under Reduce Motion the first cell holds at full and the rest at 0.7.
pub fn spin_cell(n: usize) -> Cycle {
    // Clockwise: top-left, top-right, bottom-right, bottom-left.
    let delay = [0.0, 0.18, 0.54, 0.36][n % 4];
    Cycle {
        period: SPIN_PERIOD,
        phase: delay / SPIN_PERIOD,
        stops: SPIN_STOPS,
        still: if n == 0 { 1.0 } else { 0.7 },
        fps: Cycle::DISPLAY_RATE,
    }
}

/// `dotpulse` (`states-06` 02 Checking N accounts): sequential wave of account dots pulsing
/// opacity 0.35 -> 1.0 -> 0.35 over 1.6 s with 140 ms per-dot stagger.
const DOT_WAVE_STOPS: &[(f32, f32)] = &[(0.00, 0.35), (0.10, 0.55), (0.22, 0.88), (0.35, 1.00), (0.55, 0.72), (0.75, 0.42), (1.00, 0.35)];

pub fn dot_wave(n: usize) -> Cycle {
    let period = 1.6_f32;
    let delay = ((n % 8) as f32) * 0.14;
    Cycle { period, phase: delay / period, stops: DOT_WAVE_STOPS, still: 0.75, fps: Cycle::DISPLAY_RATE }
}

/// A repeating opacity pulse (`pl`, `livepulse`, `pulsedot`, `okpulse`, `apipulse`, `qpulse`,
/// `stbp`, `cmpupulse`, …): full → `low` at half the period → full, on `--ease-in-out`.
macro_rules! pulse {
    ($name:ident, $period:expr, $low:expr) => {
        pub const $name: &[Beat] = &[
            Beat::new(0.0),
            Beat::new($period / 2.0).opacity($low).easing(EASE_IN_OUT),
            Beat::new($period).opacity(1.0).easing(EASE_IN_OUT),
        ];
    };
}
// account-02 `pl`: the "waiting for browser" label.
pulse!(PULSE_WAITING, 1.6, 0.35);
// onboarding `livepulse` / marketing `pulseDot`: live dots.
pulse!(PULSE_LIVE, 2.0, 0.35);
// onboarding-04 `okpulse`, onboarding-05 `livep`, settings-08 `apipulse`: checking/connected.
pulse!(PULSE_CHECK, 2.2, 0.45);
// states-03 `qpulse`: offline / queued.
pulse!(PULSE_QUEUE, 2.2, 0.3);
// command-08 `progpulse`, MoSpecHeader `mshpulse`.
pulse!(PULSE_PROGRESS, 1.8, 0.45);
// reading-03 `sendpulse`: the sending hairline pulses softly to 0.72 over 2.2 s.
pulse!(PULSE_SEND, 2.2, 0.72);

/// `sync-glow` (motion-05): the syncing dot breathes, opacity 1 ↔ .30 and scale 1 ↔ .85 over
/// 1.2 s. The only idle loop the principles allow.
pub const SYNC_GLOW: &[Beat] = &[
    Beat::new(0.0),
    Beat::new(0.6).opacity(0.30).scale(0.85).easing(EASE_IN_OUT),
    Beat::new(1.2).opacity(1.0).scale(1.0).easing(EASE_IN_OUT),
];

/// `nib-glow` (states-01): the inbox-zero nib, 2.8 s.
pub const NIB_GLOW: &[Beat] = &[
    Beat::new(0.0),
    Beat::new(1.4).opacity(0.35).scale(0.85).easing(EASE_IN_OUT),
    Beat::new(2.8).opacity(1.0).scale(1.0).easing(EASE_IN_OUT),
];

/// `inbox-pulse` (motion-06): a 1 pt ring of `c` round `e` that brightens and fades every 3 s, in
/// step with the envelopes landing (a box-shadow loop, so the border itself stays put).
pub fn looped_shadow(e: El, c: rune::Color) -> El {
    if !idle_loops_active() {
        return e;
    }
    const PULSE: &[rune::ShadowBeat] = &[
        rune::ShadowBeat::new(0.0).spread(1.0).alpha(0.0),
        rune::ShadowBeat::new(1.8).spread(1.0).alpha(0.0),
        rune::ShadowBeat::new(2.16).spread(1.0).alpha(1.0).easing(EASE_IN_OUT),
        rune::ShadowBeat::new(3.0).spread(1.0).alpha(0.0).easing(EASE_OUT),
    ];
    e.box_shadow(rune::Shadow { x: 0.0, y: 0.0, blur: 0.0, spread: 0.0, color: c, inset: true })
        .shadow_sequence(rune::ShadowSequence::new(PULSE).repeating())
}
/// `dragfloat` (states-09): floating dragged message card gently bobs 3 pt over 2.6 s.
pub const DRAG_FLOAT: &[Beat] =
    &[Beat::new(0.0), Beat::new(1.3).translate(0.0, -3.0).easing(EASE_IN_OUT), Beat::new(2.6).translate(0.0, 0.0).easing(EASE_IN_OUT)];

/// `dropglow` (states-09): active sidebar folder drop target pulses gently over 1.8 s.
pub const DROP_GLOW: &[Beat] =
    &[Beat::new(0.0).opacity(1.0), Beat::new(0.9).opacity(0.78).easing(EASE_IN_OUT), Beat::new(1.8).opacity(1.0).easing(EASE_IN_OUT)];

/// Continuous clockwise 360-degree spin for the plan Refresh icon while fetching (900 ms linear).
pub const SPIN_ICON: &[Beat] = &[Beat::new(0.0).rotate(0.0), Beat::new(0.9).rotate(std::f32::consts::TAU).easing(Easing::LINEAR)];

/// Runs a repeating keyframe loop on `e` while the window is key (and Reduce Motion is off);
/// otherwise holds `e` in its calm pose.
pub fn looped(e: El, beats: &'static [Beat]) -> El {
    if idle_loops_active() { e.sequence(Sequence::new(beats).repeating()) } else { e }
}

/// Plays a keyframe sequence once, holding the element's own pose before and after (CSS
/// `animation-fill-mode: none`). Key the element by what triggers it so a change replays it.
pub fn once(e: El, beats: &'static [Beat]) -> El {
    e.sequence(Sequence::new(beats).release())
}

/// Plays a decorative one-shot sequence once while the window is key (and Reduce Motion is off);
/// otherwise holds `e` in its calm pose.
pub fn once_if_active(e: El, beats: &'static [Beat]) -> El {
    if idle_loops_active() { once(e, beats) } else { e }
}

/// `sk-sweep` / `st-shimmer`: the skeleton highlight sweeps from -100 % to +220 % of its own
/// width every 1.65 s on `--ease-in-out`, each row `delay` later.
pub fn shimmer(delay: f64) -> LoopSpec {
    LoopSpec { delay, ..LoopSpec::slide(1.65, [-1.0, 0.0], [2.2, 0.0]).easing(EASE_IN_OUT) }
}

/// `st-prog-sweep`: the indeterminate progress segment (30 % wide) travels -110 % → 340 % of
/// its width every 1.35 s.
pub fn progress_sweep() -> LoopSpec {
    LoopSpec::slide(1.35, [-1.1, 0.0], [3.4, 0.0]).easing(EASE_IN_OUT)
}

// ───────────────────────────── triage (motion-02) ─────────────────────────────

/// How rows removed by the latest action leave the list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RowExit {
    /// Not a triage action (a folder change, a reload): rows fade.
    #[default]
    Fade,
    /// Archive, delete, move (`arch-slide`): 24 pt to the left, fading, over `--dur-row`.
    Slide,
    /// Snooze (`snz-fold`): folds up toward the toolbar clock.
    Fold,
}

/// The bottom-centre toast: either a triage undo toast (`undoable = true`) or a calm status note
/// (`undoable = false`, e.g. plan change confirmation).
#[derive(Clone, Debug, PartialEq)]
pub struct Toast {
    pub text: String,
    /// UI-clock second it leaves at.
    pub until: i64,
    /// Seconds left when the view last drew it.
    pub shown: i64,
    /// The action it belongs to (keys its entrance).
    pub seq: u64,
    /// Shows "Undo ⌘Z" and countdown ring when true; calm check confirmation when false.
    pub undoable: bool,
}

/// One-shot motion cues the latest action left for the view: which row pops what. Each carries
/// the sequence number of the action, so the element keyed by it replays when a new one comes.
#[derive(Clone, Debug, Default)]
pub struct Fx {
    pub seq: u64,
    pub exit: RowExit,
    /// (message, starred now, seq): the star pops in or settles out.
    pub star: Option<(pm_core::MessageId, bool, u64)>,
    /// (message, unread now, seq): the unread dot pops in or shrinks away.
    pub read: Option<(pm_core::MessageId, bool, u64)>,
    /// Seq of the last snooze: the toolbar clock pops as the row arrives.
    pub snooze: u64,
    pub toast: Option<Toast>,
    /// Trackpad haptics the latest actions asked for (`motion-07`), played on the next frame.
    pub haptics: Vec<rune::Haptic>,
    /// The error knock's second tap is owed, 140 ms after the first (on `Tx::clock`).
    pub knock: bool,
    pub knock_at: Option<f64>,
    /// (account, seq): a mailbox just connected; its sidebar row plays `prov-*`.
    pub connected: Option<(pm_core::AccountId, u64)>,
    /// Rows the last sync brought in at the top (`arrive-row`).
    pub arrived: Vec<pm_core::MessageId>,
    /// Whether the unread count last went up (its digits roll up) or down.
    pub unread_rose: bool,
    /// When (on the window's clock, `Tx::clock`) a Copy button last copied: it reads "Copied"
    /// for `COPIED_HOLD` (`check-icon`).
    pub copied_at: Option<f64>,
}

/// How long a Copy button holds "Copied" before turning back (motion-05: 1.4 s).
pub const COPIED_HOLD: f64 = 1.4;

/// Clears the copy buttons' "Copied" once the hold is up; call from `poll`.
pub fn expire_copied(s: &mut crate::state::AppState, tx: &mut rune::Tx) -> bool {
    let Some(at) = s.fx.copied_at else { return false };
    let left = at + COPIED_HOLD - tx.clock();
    if left > 0.0 {
        tx.wake_after_key(rune::WakeKey::new(5), std::time::Duration::from_secs_f64(left));
        return false;
    }
    s.fx.copied_at = None;
    s.copied = false;
    if let crate::encryption::Vault::Setup(st) = &mut s.vault {
        st.copied = false;
    }
    true
}

impl Fx {
    pub fn next(&mut self) -> u64 {
        self.seq += 1;
        self.seq
    }
    /// The seq to key `id`'s star with when it just changed.
    pub fn star_for(&self, id: &pm_core::MessageId) -> Option<(bool, u64)> {
        self.star.as_ref().filter(|(m, ..)| m == id).map(|(_, on, n)| (*on, *n))
    }
    pub fn read_for(&self, id: &pm_core::MessageId) -> Option<(bool, u64)> {
        self.read.as_ref().filter(|(m, ..)| m == id).map(|(_, on, n)| (*on, *n))
    }
}

/// How long the undo toast stays.
pub const TOAST_SECS: i64 = 5;

/// The transition and curve for rows leaving under `exit`.
pub fn row_exit(exit: RowExit) -> Option<(Transition, Anim)> {
    match exit {
        RowExit::Fade => None,
        RowExit::Slide => Some((Transition::offset(-24.0, 0.0), out(ROW).into())),
        // Up and right toward the clock, shrinking from its top-right corner. Rune keeps exit
        // scale at or above 0.9 (the canvas folds to .16 inside a demo card).
        RowExit::Fold => {
            Some((Transition::offset(48.0, -42.0).combined(Transition::scale_anchor(0.9, rune::Vec2::new(0.92, 0.14))), out(0.36).into()))
        }
    }
}

/// `arrive-flash`: the 2 pt accent hairline over a new row, fading over 600 ms.
pub const ARRIVE_FLASH: &[Beat] = &[Beat::new(0.0), Beat::new(0.12), Beat::new(HERO as f64).opacity(0.0).easing(EASE_OUT)];

/// `prov-ring-draw` + `prov-check-pop`: a mailbox just connected. A ring draws round its row's
/// dot from 12 o'clock as the dot shrinks out, a tick pops 1.12× inside, then the badge settles
/// back to the account dot.
pub const CONNECTED_BADGE: &[Beat] = &[
    Beat::new(0.0).scale(0.92).opacity(0.0),
    Beat::new(0.10).scale(0.92).opacity(1.0).easing(EASE_OUT),
    Beat::new(0.42).scale(1.12).easing(EASE_POP),
    Beat::new(0.56).scale(1.0).easing(EASE_OUT),
    Beat::new(1.6).scale(1.0),
    Beat::new(1.84).scale(0.4).opacity(0.0).easing(EASE_OUT),
];
/// The account dot under the badge: shrinks out (`prov-logo-out`), then returns.
pub const CONNECTED_DOT: &[Beat] =
    &[Beat::new(0.0), Beat::new(0.16).scale(0.0).easing(EASE_OUT), Beat::new(1.76).scale(0.0), Beat::new(2.0).scale(1.0).easing(EASE_POP)];

/// `prov-check-pop` held: the tick pops 1.12× and stays.
pub const VERIFIED_POP: &[Beat] = &[
    Beat::new(0.0).scale(0.92).opacity(0.0),
    Beat::new(0.10).scale(0.92).opacity(1.0).easing(EASE_OUT),
    Beat::new(0.42).scale(1.12).easing(EASE_POP),
    Beat::new(0.56).scale(1.0).easing(EASE_OUT),
];

/// A verified mark that stays (the onboarding accounts step): the ring draws on from 12 o'clock
/// and the tick pops on `--ease-pop` (`prov-ring-draw`, `prov-check-pop`). Uses an enter
/// transition so settled snapshots show the badge at full opacity while live completions animate.
pub fn verified_badge(d: f32, c: rune::Color, n: u64) -> El {
    badge(d, c, c, n).transition(Transition::scale(0.85).combined(Transition::opacity())).transition_motion(pop(0.42), out(FAST))
}

/// The connected badge: a ring that draws on and a tick that pops (`prov-*`), over the dot.
pub fn connected_badge(d: f32, ring: rune::Color, tick: rune::Color, n: u64) -> El {
    badge(d, ring, tick, n).sequence(Sequence::new(CONNECTED_BADGE))
}

fn badge(d: f32, ring: rune::Color, tick: rune::Color, n: u64) -> El {
    let r = d / 2.0 - 1.0;
    let ring_shape = move |frac: f32| {
        let pts: Vec<[f32; 2]> = (0..=40)
            .map(|k| {
                let t = (k as f32 / 40.0) * frac * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
                [d / 2.0 + r * t.cos(), d / 2.0 + r * t.sin()]
            })
            .collect();
        rune::Shape::new().stroke(pts, 1.25, ring)
    };
    rune::el()
        .key(format!("connected-{n}"))
        .size(d, d)
        .motion_intent(rune::MotionIntent::BOUNCE)
        .child(
            rune::el()
                .key(format!("connected-ring-{n}"))
                .size(d, d)
                .shape(ring_shape(1.0))
                .transition(Transition::draw())
                .transition_motion(out(0.46), out(FAST)),
        )
        .child(rune::icon(&crate::icons::CHECK, d * 0.62).color(tick).pin(Some(d * 0.19), Some(d * 0.19), None, None))
}

/// The convergence moment (`conv-*`, motion-06): each mailbox's dot starts on its own rail
/// `from` points off the shared axis (alternating above and below, further out for later ones),
/// then settles onto it over `--dur-hero` with a 35 ms wave, all hues on one line.
pub fn converge(n: usize, k: usize) -> rune::Sequence {
    // Three tiers of start height, as the frame's settled / mid / high pairs.
    const SETTLED_UP: &[Beat] =
        &[Beat::new(0.0).translate(0.0, -26.0).opacity(0.0), Beat::new(0.12).translate(0.0, -26.0), Beat::new(0.72).easing(EASE_OUT)];
    const SETTLED_DN: &[Beat] =
        &[Beat::new(0.0).translate(0.0, 26.0).opacity(0.0), Beat::new(0.12).translate(0.0, 26.0), Beat::new(0.72).easing(EASE_OUT)];
    const MID_UP: &[Beat] =
        &[Beat::new(0.0).translate(0.0, -14.0).opacity(0.0), Beat::new(0.12).translate(0.0, -14.0), Beat::new(0.72).easing(EASE_OUT)];
    const MID_DN: &[Beat] =
        &[Beat::new(0.0).translate(0.0, 16.0).opacity(0.0), Beat::new(0.12).translate(0.0, 16.0), Beat::new(0.72).easing(EASE_OUT)];
    const HIGH_UP: &[Beat] =
        &[Beat::new(0.0).translate(0.0, -22.0).opacity(0.0), Beat::new(0.12).translate(0.0, -22.0), Beat::new(0.72).easing(EASE_OUT)];
    const HIGH_DN: &[Beat] =
        &[Beat::new(0.0).translate(0.0, 24.0).opacity(0.0), Beat::new(0.12).translate(0.0, 24.0), Beat::new(0.72).easing(EASE_OUT)];
    let beats = match (k % 8, n) {
        (0 | 2, _) => SETTLED_UP,
        (1 | 3, _) => SETTLED_DN,
        (4, _) => MID_UP,
        (5, _) => MID_DN,
        (6, _) => HIGH_UP,
        _ => HIGH_DN,
    };
    rune::Sequence::new(beats).delay(k as f64 * 0.035)
}

/// Enter transition for the convergence dots (`conv-*`, motion-06): each dot starts on its own
/// vertical rail off the horizontal axis and glides onto `y = 0` over `--dur-hero`, while
/// resting at full opacity on the line in settled captures.
pub fn converge_enter(k: usize) -> Transition {
    let dy = match k % 8 {
        0 | 2 => -20.0,
        1 | 3 => 20.0,
        4 => -14.0,
        5 => 16.0,
        6 => -18.0,
        _ => 18.0,
    };
    Transition::offset(0.0, dy).combined(Transition::opacity())
}

/// `star-pop`: a 0.84 press, a 1.15 fill peak on `--ease-pop`, then rest.
pub const STAR_ON: &[Beat] = &[
    Beat::new(0.0),
    Beat::new(0.09).scale(0.84).easing(EASE_OUT),
    Beat::new(0.27).scale(1.15).easing(EASE_POP),
    Beat::new(0.42).scale(1.0).easing(EASE_OUT),
];
/// Unstar: 120 ms flat, no bounce.
pub const STAR_OFF: &[Beat] = &[Beat::new(0.0), Beat::new(0.06).scale(0.92).easing(EASE_OUT), Beat::new(0.12).scale(1.0).easing(EASE_OUT)];
/// `star-rays`: four ticks burst from .65 to 1.32 as the star peaks, then fade.
pub const STAR_RAYS: &[Beat] = &[
    Beat::new(0.0).opacity(0.0).scale(0.65),
    Beat::new(0.12).opacity(0.0).scale(0.65),
    Beat::new(0.30).opacity(1.0).scale(1.12).easing(EASE_OUT),
    Beat::new(0.57).opacity(0.0).scale(1.32).easing(EASE_OUT),
];
/// `dot-shrink`: read, the dot scales 1 → 0 on `--ease-out`.
pub const DOT_OUT: &[Beat] = &[Beat::new(0.0), Beat::new(ROW as f64).scale(0.0).opacity(0.0).easing(EASE_OUT)];
/// `udot-pop`: unread, 0 → 1.18 → 1.
pub const DOT_IN: &[Beat] = &[
    Beat::new(0.0).scale(0.0).opacity(0.0),
    Beat::new(0.16).scale(1.18).opacity(1.0).easing(EASE_POP),
    Beat::new(0.30).scale(1.0).easing(EASE_OUT),
];
/// `snz-clock`: the clock pops 1.12× as the snoozed row arrives.
pub const CLOCK_POP: &[Beat] = &[Beat::new(0.0), Beat::new(0.14).scale(1.12).easing(EASE_POP), Beat::new(0.40).scale(1.0).easing(EASE_OUT)];
/// `snz-ring`: a ring scales out from the clock and fades.
pub const CLOCK_RING: &[Beat] = &[
    Beat::new(0.0).opacity(0.0).scale(0.88),
    Beat::new(0.14).opacity(0.85).scale(1.18).easing(EASE_OUT),
    Beat::new(0.42).opacity(0.0).scale(1.4).easing(EASE_OUT),
];

#[cfg(test)]
mod tests {
    use super::*;

    /// The spinner cells light in order 0 → 1 → 3 → 2 (clockwise), 180 ms apart.
    #[test]
    fn spinner_runs_clockwise() {
        let peak = |n: usize| {
            let c = spin_cell(n);
            (0..720).map(|ms| (ms, c.sample(f64::from(ms) / 1000.0))).fold((0, 0.0), |a, b| if b.1 > a.1 { b } else { a }).0
        };
        assert_eq!(peak(0), 180);
        assert_eq!(peak(1), 360);
        assert_eq!(peak(3), 540);
        // The bottom-left cell wraps round: 180 + 540.
        assert!(peak(2) < 5 || peak(2) > 715);
    }

    /// The ease-out spring lands with the curve: past half by 22 % of the token, settled by 70 %.
    #[test]
    fn springs_track_ease_out() {
        for d in [FAST, ROW, PANE, PAGE] {
            let s = spring(d);
            let w = std::f32::consts::TAU / s.duration;
            let x = |t: f32| 1.0 - (1.0 + w * t) * (-w * t).exp();
            assert!(x(0.22 * d) > 0.5, "{d}");
            assert!(x(0.70 * d) > 0.97, "{d}");
            let e = EASE_OUT;
            assert!((x(0.4 * d) - e.eval(0.4)).abs() < 0.08, "{d}");
        }
    }
}
