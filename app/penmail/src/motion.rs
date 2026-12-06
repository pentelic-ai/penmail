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

use rune::{Anim, Beat, Curve, Cycle, Easing, El, LoopSpec, Sequence, Spring, SpringPair, Transition};

/// `--dur-fast`: hover, press, keycap tap.
pub const FAST: f32 = 0.120;
/// `--dur-row`: row and list changes (archive slide and collapse, J/K highlight, toggles).
pub const ROW: f32 = 0.180;
/// `--dur-pane`: panes, sheets, toasts.
pub const PANE: f32 = 0.240;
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

/// The command palette (`palin`, `pal-dialog`): from −6 pt and 0.98 over 160 ms, out in 120 ms.
pub fn palette_in(e: El) -> El {
    e.transition(lift(-6.0, 0.98)).transition_motion(out(0.16), out(FAST))
}

/// Sheets and dialogs (`sheetin`, `cardin`): from −8 pt and 0.985 over `--dur-pane`.
pub fn sheet_in(e: El) -> El {
    e.enter(lift(-8.0, 0.985), PANE)
}

/// Anchored menus and pickers (`popin`, `hudin`, `mpop`): from −4 pt and 0.985 over 160 ms.
pub fn menu_in(e: El) -> El {
    e.enter(lift(-4.0, 0.985), 0.16)
}

/// A menu that opens upward from its anchor (`popup`): from +6 pt.
pub fn menu_up(e: El) -> El {
    e.enter(lift(6.0, 0.985), 0.18)
}

/// The compose window (`winin`): from +8 pt and 0.985 over `--dur-pane`.
pub fn window_in(e: El) -> El {
    e.enter(lift(8.0, 0.985), PANE)
}

/// Settings and full-window panes (`panein`): rises 4 pt and fades in over `--dur-pane`.
pub fn pane_in(e: El) -> El {
    e.enter(rise(4.0), PANE)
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

/// Runs a repeating keyframe loop on `e`.
pub fn looped(e: El, beats: &'static [Beat]) -> El {
    e.sequence(Sequence::new(beats).repeating())
}

/// Plays a keyframe sequence once, holding the element's own pose before and after (CSS
/// `animation-fill-mode: none`). Key the element by what triggers it so a change replays it.
pub fn once(e: El, beats: &'static [Beat]) -> El {
    e.sequence(Sequence::new(beats).release())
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

/// The undo toast after a triage action (`arch-toast`, canvas `Toast`).
#[derive(Clone, Debug, PartialEq)]
pub struct Toast {
    pub text: String,
    /// UI-clock second it leaves at.
    pub until: i64,
    /// Seconds left when the view last drew it.
    pub shown: i64,
    /// The action it belongs to (keys its entrance).
    pub seq: u64,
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
