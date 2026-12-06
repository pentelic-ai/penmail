//! Real-window frame timing for the big-list test.
//!
//! Two sources, both from Rune:
//! - `rune-perf`'s `Recorder` (bounded local diagnostics) gets every encoded frame's update and
//!   encode times, writing `perf.json` / incidents to `PENMAIL_PERF_DIR` (default
//!   `target/perf`).
//! - We also keep our own samples so the app can print p50/p95 of (a) CPU work per frame
//!   (update + encode, from `FrameEncoded`) and (b) present-to-present intervals (from
//!   `FramePresented::presented_at`, the real display timestamp on Metal) while the list is
//!   being flung. (b) is what a person sees as smoothness.

use std::cell::RefCell;
use std::time::Instant;

thread_local! {
    static STATE: RefCell<Meter> = RefCell::new(Meter::default());
}

#[derive(Default)]
struct Meter {
    recorder: Option<rune_perf::Recorder>,
    /// Only frames between `start` and `stop` are kept.
    on: bool,
    work_ms: Vec<f64>,
    last_present: Option<Instant>,
    interval_ms: Vec<f64>,
    rests: usize,
    refresh_hz: Option<f64>,
}

pub fn install() {
    let dir = std::env::var("PENMAIL_PERF_DIR").unwrap_or_else(|_| "target/perf".into());
    let config = rune_perf::Config::new(dir, "Penmail Spike").build(env!("CARGO_PKG_VERSION"));
    let recorder = rune_perf::Recorder::start(config).ok();
    STATE.with(|s| s.borrow_mut().recorder = recorder);
}

pub fn on_encoded(f: &rune::FrameEncoded) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let outcome = match f.outcome() {
            rune::FrameOutcome::Drawn => rune_perf::Outcome::Drawn,
            rune::FrameOutcome::Unchanged => rune_perf::Outcome::Unchanged,
            _ => rune_perf::Outcome::Skipped,
        };
        if let Some(r) = &s.recorder {
            r.record(rune_perf::Frame::new(1, f.seq(), outcome).update_ms(f.update_ms()).render_ms(f.encode_ms()));
        }
        if s.on && f.outcome() == rune::FrameOutcome::Drawn
            && let (Some(u), Some(e)) = (f.update_ms(), f.encode_ms())
        {
            s.work_ms.push(u + e);
            s.refresh_hz = f.refresh_hz().or(s.refresh_hz);
        }
    });
}

pub fn on_presented(p: &rune::FramePresented) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let Some(at) = p.presented_at() else { return };
        if s.on && let Some(prev) = s.last_present {
            let ms = at.duration_since(prev).as_secs_f64() * 1000.0;
            // A gap over 100 ms means the list was at rest (nothing to draw), not a dropped
            // frame: the window only presents while something moves. Those aren't counted.
            if ms < 100.0 { s.interval_ms.push(ms); } else { s.rests += 1; }
        }
        s.last_present = Some(at);
    });
}

pub fn start() {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.on = true;
        s.work_ms.clear();
        s.interval_ms.clear();
        s.rests = 0;
        s.last_present = None;
    });
}

fn pct(v: &mut [f64], p: f64) -> f64 {
    if v.is_empty() { return f64::NAN; }
    v.sort_by(f64::total_cmp);
    v[((v.len() - 1) as f64 * p).round() as usize]
}

/// Stops sampling and returns a one-line report (also printed to stderr).
pub fn stop() -> String {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.on = false;
        let hz = s.refresh_hz.unwrap_or(0.0);
        let budget = if hz > 0.0 { 1000.0 / hz } else { 1000.0 / 120.0 };
        let over = s.interval_ms.iter().filter(|&&v| v > budget * 1.5).count();
        let rests = s.rests;
        let n_i = s.interval_ms.len();
        let n_w = s.work_ms.len();
        let (w50, w95, wmax) = (pct(&mut s.work_ms, 0.5), pct(&mut s.work_ms, 0.95), pct(&mut s.work_ms, 1.0));
        let (i50, i95, imax) = (pct(&mut s.interval_ms, 0.5), pct(&mut s.interval_ms, 0.95), pct(&mut s.interval_ms, 1.0));
        let line = format!(
            "fling: display {hz:.0} Hz; frame CPU (update+encode) p50 {w50:.2} ms p95 {w95:.2} ms max {wmax:.2} ms over {n_w} frames; \
             present interval p50 {i50:.2} ms p95 {i95:.2} ms max {imax:.2} ms over {n_i} intervals, {over} longer than 1.5x budget ({budget:.2} ms); {rests} rest gaps excluded"
        );
        eprintln!("perf: {line}");
        line
    })
}
