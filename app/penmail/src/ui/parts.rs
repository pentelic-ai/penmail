//! Shared pieces, after the canvas components: AccTitlebar, StatusBar, Button, IconButton,
//! Input, Kbd, AccountDot, Avatar, Chip, Toggle, ProviderBadge, StSpinner, StProgress,
//! StBanner, StMenuItem, InbMenuItem, InbTag, StSkeletonRow.

// All shared parts live here for downstream packages, whether or not every screen uses them yet.
#![allow(dead_code)]

use rune::{Color, El, Icon, TextCase, TextEdit, Tx, col, el, icon, row, text, text_input};

use crate::icons;
use crate::motion;
use crate::state::{AppState, ProviderChoice};
use crate::theme::{Ink, LABEL, account_hue, mono, sans, size};

/// Uppercase mono label (`.label`).
pub fn label(s: impl Into<String>, c: Color) -> El {
    text(s).font(LABEL).text_case(TextCase::Uppercase).color(c)
}

/// The 38 pt titlebar (canvas `AccTitlebar`): room for the traffic lights, a centred uppercase
/// title and an optional step on the right. The whole bar drags the window.
pub fn titlebar(i: &Ink, title: &str, meta: Option<&str>) -> El {
    let side = |e: El| row().grow(1.0).min_w(0.0).h_full().center_y().child(e);
    row()
        .key("titlebar")
        .h(38.0)
        .w_full()
        .px(16.0)
        .gap(12.0)
        .center_y()
        .fill(i.bg)
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .window_drag()
        .child(side(el()))
        .child(label(title, i.muted).truncate())
        .child(side(meta.map(|m| label(m, i.muted).truncate()).unwrap_or_else(el)).justify_end())
}

/// A full-window screen: titlebar, content, 24 pt status bar.
pub fn window(i: &Ink, title: &str, meta: Option<&str>, content: El, status: El) -> El {
    col().w_full().h_full().fill(i.bg).child(titlebar(i, title, meta)).child(content.grow(1.0).min_h(0.0)).child(status)
}

/// The status bar with a lock icon on the left (onboarding screens).
pub fn status_plain(i: &Ink, left: &str, right: &str) -> El {
    let mut l = row().grow(1.0).min_w(0.0).center_y().gap(6.0);
    if !left.is_empty() {
        l = l.child(icon(&crate::icons::LOCK, 12.0).color(i.icon)).child(text(left).font(mono(size::XS)).color(i.muted).truncate());
    }
    row()
        .key("status")
        .h(24.0)
        .w_full()
        .px(16.0)
        .gap(16.0)
        .center_y()
        .justify_between()
        .fill(i.bg)
        .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
        .child(l)
        .child(text(right).font(mono(size::XS)).color(i.muted).truncate())
}

/// Button tones (canvas `Button`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tone {
    Ink,
    Ghost,
    Quiet,
    Accent,
    Danger,
}

/// Button sizes: sm 26, md 32, lg 44.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Size {
    Sm,
    Md,
    Lg,
}

fn button_metrics(sz: Size) -> (f32, f32, f32) {
    match sz {
        Size::Sm => (26.0, 12.0, size::SM),
        Size::Md => (32.0, 16.0, size::MD),
        Size::Lg => (44.0, 24.0, size::BASE),
    }
}

fn button_colors(i: &Ink, tone: Tone) -> (Color, Color, Color, Color) {
    match tone {
        Tone::Ink => (i.ink, i.on_ink, Color::TRANSPARENT, i.emphasis),
        Tone::Ghost => (Color::TRANSPARENT, i.emphasis, i.border_strong, i.hover),
        Tone::Quiet => (Color::TRANSPARENT, i.text, Color::TRANSPARENT, i.hover),
        Tone::Accent => (i.accent, i.on_accent, Color::TRANSPARENT, i.accent.alpha(0.9)),
        Tone::Danger => (Color::TRANSPARENT, i.danger, i.danger, i.danger.alpha(0.12)),
    }
}

pub fn button(i: &Ink, key: &str, label_text: &str, hint: Option<&str>, tone: Tone, sz: Size) -> El {
    let (h, px, fs) = button_metrics(sz);
    let (fill, fg, border, hover) = button_colors(i, tone);
    let mut b = row()
        .key(key)
        .role("button")
        .label(label_text)
        .focusable(true)
        .h(h)
        .px(px)
        .gap(8.0)
        .shrink_by(0.0)
        .center_y()
        .fill(fill)
        .hover_fill(hover)
        .border(1.0, border)
        .focus_ring(2.0, 2.0, i.accent)
        // `btn-press`: `:active` scale(0.98) inside the resting frame, back on --ease-out.
        .press_scale(0.98)
        .press_motion(motion::out(motion::FAST), motion::out(motion::FAST))
        .child(text(label_text).font(sans(fs, 500.0)).color(fg).truncate());
    if let Some(hint) = hint {
        let hint_el = if hint == "↵" {
            icon(&icons::ENTER, 14.0).color(fg.alpha(0.8))
        } else if hint == "⌘ ↵" || hint == "⌘↵" {
            row()
                .gap(2.0)
                .shrink_by(0.0)
                .center_y()
                .child(text("⌘").font(mono(size::XS)).color(fg.alpha(0.72)))
                .child(icon(&icons::ENTER, 11.0).color(fg.alpha(0.72)))
        } else {
            text(hint).font(mono(size::XS)).color(fg.alpha(0.72)).shrink_by(0.0)
        };
        b = b.child(hint_el);
    }
    b
}

/// A copy button (`copy-icon` → `check-icon`, motion-05): "Copy" with a copy glyph, morphing
/// once pressed into "Copied" with a tick that pops in on `--ease-pop` while the old glyph
/// shrinks to .65 and fades. Holds until the caller resets `copied`.
pub fn copy_button(i: &Ink, key: &str, idle: &str, copied: bool, hint: Option<&str>, sz: Size) -> El {
    let (h, px, fs) = button_metrics(sz);
    let (fill, fg, border, hover) = button_colors(i, Tone::Ghost);
    let glyph = |ic: &'static Icon, k: &str| {
        icon(ic, 14.0)
            .color(if copied { i.success } else { fg })
            .key(k.to_owned())
            .transition(rune::Transition::scale(0.65).allow_small_scale())
            .transition_motion(motion::pop(motion::PANE), motion::out(motion::FAST))
    };
    let label_text = if copied { "Copied" } else { idle };
    let mut b = row()
        .key(key)
        .role("button")
        .label(label_text)
        .focusable(true)
        .h(h)
        .px(px)
        .gap(8.0)
        .shrink_by(0.0)
        .center_y()
        .fill(fill)
        .hover_fill(hover)
        .border(1.0, border)
        .focus_ring(2.0, 2.0, i.accent)
        .press_scale(0.98)
        .press_motion(motion::out(motion::FAST), motion::out(motion::FAST))
        .motion_intent(rune::MotionIntent::OVERSHOOT)
        .child(row().size(14.0, 14.0).center().child(if copied { glyph(&icons::CHECK, "copied") } else { glyph(&icons::COPY, "copy") }))
        .child(
            text(label_text)
                .key(label_text.to_owned())
                .font(sans(fs, 500.0))
                .color(fg)
                .transition(rune::Transition::roll(rune::Edge::Bottom))
                .transition_motion(motion::out(motion::ROW), motion::out(motion::FAST)),
        );
    if let Some(hint) = hint {
        b = b.child(text(hint).font(mono(size::XS)).color(fg.alpha(0.72)));
    }
    b
}

/// A number that rolls digit by digit when it changes (the odometer in `motion-06`, `tick-1`,
/// `tick-2`): each digit sits in its own clipped slot of tabular OpenMono, and a digit that
/// changes rolls out as its replacement rolls in, up when the number grows and down when it
/// shrinks, over `--dur-row`. Digits that don't change hold still; the right edge stays put.
pub fn rolling_number(key: &str, n: i64, font: rune::TextStyle, c: Color, rising: bool) -> El {
    let s = n.to_string();
    let (enter, leave) = if rising { (rune::Edge::Bottom, rune::Edge::Top) } else { (rune::Edge::Top, rune::Edge::Bottom) };
    let mut r = row().key(key).role("text").label(s.clone());
    // Keyed by place from the right, so 9 → 10 keeps the ones wheel and adds a tens one.
    let len = s.chars().count();
    for (k, ch) in s.chars().enumerate() {
        let place = len - 1 - k;
        r = r.child(
            row()
                .key(format!("{key}-p{place}"))
                .clip_soft(0.0)
                .child_exit(rune::Transition::roll(leave))
                .child_exit_motion(motion::out(motion::ROW))
                .child(
                    text(ch.to_string())
                        .key(format!("{key}-p{place}-{ch}"))
                        .font(font)
                        .color(c)
                        .transition(rune::Transition::roll(enter))
                        .transition_motion(motion::out(motion::ROW), motion::out(motion::ROW)),
                ),
        );
    }
    r
}

/// A loading button: same geometry and tone as [`button`], with a leading 2x2 spinner and
/// interactions disabled while the action is in flight (`states-06` #06).
pub fn button_loading(i: &Ink, key: &str, label_text: &str, tone: Tone, sz: Size) -> El {
    let (h, px, fs) = button_metrics(sz);
    let (fill, fg, border, alpha) = match tone {
        Tone::Ink => (i.ink, i.on_ink, Color::TRANSPARENT, 0.90),
        Tone::Ghost => (i.subtle, i.emphasis, i.border_strong, 1.0),
        Tone::Quiet => (Color::TRANSPARENT, i.text, Color::TRANSPARENT, 0.90),
        Tone::Accent => (i.accent, i.on_accent, Color::TRANSPARENT, 0.94),
        Tone::Danger => (crate::theme::srgb_mix(i.surface, i.danger, 0.08), i.danger, i.danger, 1.0),
    };
    row()
        .key(key)
        .role("button")
        .label(label_text)
        .disabled(true)
        .h(h)
        .px(px)
        .gap(8.0)
        .center()
        .fill(fill)
        .border(1.0, border)
        .opacity(alpha)
        .child(spinner(&format!("{key}-spin"), Spin::Sm, fg))
        .child(text(label_text).font(sans(fs, 500.0)).color(fg))
}

/// A disabled look for a button: dimmed and inert.
pub fn disabled(e: El) -> El {
    e.opacity(0.4).disabled(true)
}

/// A labelled text field (canvas `Input`): uppercase label, 36 pt field, optional hint.
/// When `secure` is true, masks the input and renders an eye / eye-off reveal toggle on the right;
/// the revealed state lives on [`TextEdit`] while accessibility value stays hidden and `Debug`
/// stays redacted.
#[allow(clippy::too_many_arguments)]
pub fn field(
    i: &Ink,
    key: &str,
    label_text: &str,
    edit: &TextEdit,
    placeholder: &str,
    hint: Option<&str>,
    secure: bool,
    access: fn(&mut AppState) -> &mut TextEdit,
) -> El {
    field_styled(i, key, label_text, edit, placeholder, hint, secure, false, access)
}

/// Same as [`field`] using OpenMono text (for API keys and technical identifiers).
#[allow(clippy::too_many_arguments)]
pub fn field_mono(
    i: &Ink,
    key: &str,
    label_text: &str,
    edit: &TextEdit,
    placeholder: &str,
    hint: Option<&str>,
    secure: bool,
    access: fn(&mut AppState) -> &mut TextEdit,
) -> El {
    field_styled(i, key, label_text, edit, placeholder, hint, secure, true, access)
}

#[allow(clippy::too_many_arguments)]
fn field_styled(
    i: &Ink,
    key: &str,
    label_text: &str,
    edit: &TextEdit,
    placeholder: &str,
    hint: Option<&str>,
    secure: bool,
    is_mono: bool,
    access: fn(&mut AppState) -> &mut TextEdit,
) -> El {
    let font = if is_mono { mono(size::SM) } else { sans(size::MD, 400.0) };
    let mut input = text_input(edit, font)
        .single_line()
        .key(key)
        .label(label_text)
        .placeholder(placeholder, i.muted)
        .caret_color(i.accent)
        .color(i.ink)
        .w_full()
        .pl(12.0)
        .pr(if secure { 38.0 } else { 12.0 })
        .py(9.0)
        .fill(i.subtle)
        .border(1.0, i.border)
        .focus_border(i.accent)
        .focus_ring(3.0, 0.0, i.accent_soft)
        .on_edit(access);
    let field_el = if secure {
        let revealed = edit.is_revealed();
        input = input.secure().revealed(revealed);
        let toggle_label =
            if revealed { format!("Hide {}", label_text.to_lowercase()) } else { format!("Show {}", label_text.to_lowercase()) };
        let eye = row()
            .key(format!("{key}-reveal"))
            .role("button")
            .label(toggle_label.clone())
            .help(toggle_label)
            .focusable(true)
            .size(24.0, 24.0)
            .center()
            .hover_fill(i.hover)
            .on_press(move |s: &mut AppState| {
                let e = access(s);
                e.set_revealed(!e.is_revealed());
            })
            .child(icon(if revealed { &icons::EYE_OFF } else { &icons::EYE }, 14.0).color(i.muted));
        el().w_full().child(input).child(row().pin(None, Some(0.0), Some(8.0), Some(0.0)).center_y().child(eye))
    } else {
        input
    };
    let mut c = col().w_full().gap(6.0).child(label(label_text, i.muted)).child(field_el);
    if let Some(h) = hint {
        c = c.child(text(h).font(sans(size::XS, 400.0)).color(i.muted).wrap());
    }
    c
}

/// A keycap (canvas `Kbd`).
pub fn kbd(i: &Ink, k: &str) -> El {
    row()
        .h(20.0)
        .min_w(20.0)
        .px(6.0)
        .shrink_by(0.0)
        .center()
        .fill(if i.is_dark() { i.hover } else { i.surface })
        .border_sides([1.0, 1.0, 2.0, 1.0], i.border_strong)
        .radius(3.0)
        // `kbd-depress`: a clicked keycap sinks 1 pt into its lip.
        .press_offset(0.0, 1.0)
        .press_motion(motion::out(motion::FAST), motion::out(motion::FAST))
        .child(text(k).font(mono(size::XS)).color(i.text))
}

/// The 8 pt account dot.
pub fn account_dot(hue: u8, d: f32) -> El {
    el().size(d, d).shrink_by(0.0).radius(d / 2.0).fill(crate::theme::account_hue(hue))
}

/// A round avatar with initials (canvas `Avatar`).
pub fn avatar(i: &Ink, initials: &str, d: f32) -> El {
    row()
        .size(d, d)
        .shrink_by(0.0)
        .radius(d / 2.0)
        .center()
        .fill(i.hover)
        .border(1.0, i.border)
        .child(text(initials).font(mono(size::XS)).color(i.emphasis))
}

/// A filter chip (canvas `Chip`).
pub fn chip(i: &Ink, label_text: &str, count: Option<u32>, dot: bool, selected: bool) -> El {
    chip_colored(i, label_text, count, dot.then_some(i.accent), selected)
}

/// A filter chip whose optional indicator dot uses amber warning color (attention / conflicts).
pub fn chip_warn(i: &Ink, label_text: &str, count: Option<u32>, dot: bool, selected: bool) -> El {
    chip_colored(i, label_text, count, dot.then_some(i.warning), selected)
}

fn chip_colored(i: &Ink, label_text: &str, count: Option<u32>, dot: Option<Color>, selected: bool) -> El {
    let mut c = row()
        .h(24.0)
        .px(8.0)
        .gap(6.0)
        .shrink_by(0.0)
        .center_y()
        .fill(if selected { i.accent_soft } else { i.subtle })
        .border(1.0, if selected { i.accent } else { i.border });
    if let Some(dot_color) = dot {
        c = c.child(el().size(6.0, 6.0).radius(3.0).fill(dot_color));
    }
    c = c.child(text(label_text).font(sans(size::XS, 400.0)).color(if selected { i.ink } else { i.text }));
    if let Some(n) = count {
        c = c.child(text(n.to_string()).font(mono(size::XS)).color(i.muted));
    }
    c
}

/// [`chip`] whose count rolls (`tick-*`). `rising` is whether it just went up.
pub fn chip_rolling(i: &Ink, key: &str, label_text: &str, count: u32, rising: bool, selected: bool) -> El {
    row()
        .key(key)
        .h(24.0)
        .px(8.0)
        .gap(6.0)
        .center_y()
        .fill(if selected { i.accent_soft } else { i.subtle })
        .border(1.0, if selected { i.accent } else { i.border })
        .motion(motion::spring(motion::FAST))
        .press_scale(0.97)
        .press_motion(motion::out(motion::FAST), motion::out(motion::FAST))
        .child(text(label_text).font(sans(size::XS, 400.0)).color(if selected { i.ink } else { i.text }))
        .child(rolling_number(&format!("{key}-n"), i64::from(count), mono(size::XS), i.muted, rising))
}

/// A 28 pt icon button (canvas `IconButton`).
pub fn icon_button(i: &Ink, key: &str, label_text: &str, ic: &'static Icon) -> El {
    icon_button_active(i, key, label_text, ic, false)
}

/// A 28 pt icon button with an `active` toggle state (canvas `IconButton[data-active="true"]`).
pub fn icon_button_active(i: &Ink, key: &str, label_text: &str, ic: &'static Icon, active: bool) -> El {
    let mut r = row()
        .key(key)
        .role("button")
        .label(label_text)
        .help(label_text)
        .focusable(true)
        .size(28.0, 28.0)
        .shrink_by(0.0)
        .center()
        .hover_fill(if active { i.accent_soft } else { i.hover })
        .press_scale(0.94)
        .press_motion(motion::out(motion::FAST), motion::out(motion::FAST))
        .child(icon(ic, 16.0).color(if active { i.accent } else { i.muted }));
    if active {
        r = r.fill(i.accent_soft);
    }
    r
}

/// A pill switch toggle (canvas `Toggle`): 32x18 track, 14x14 knob. The knob slides 14 pt on
/// `--dur-row` (`tgl-knob-move`) as the track's colour eases (`tgl-track`); press dips it.
pub fn toggle(i: &Ink, key: &str, label_text: &str, on: bool) -> El {
    row()
        .key(key)
        .role("switch")
        .label(label_text)
        .checked(on)
        .focusable(true)
        .size(32.0, 18.0)
        .shrink_by(0.0)
        .px(2.0)
        .center_y()
        .radius(9.0)
        .fill(if on { i.accent } else { i.border_strong })
        .motion(motion::spring(motion::ROW))
        .press_scale(0.96)
        .press_motion(motion::out(motion::FAST), motion::out(motion::FAST))
        .child(
            el().key("knob")
                .size(14.0, 14.0)
                .radius(7.0)
                .fill(if on { i.on_accent } else { i.muted })
                .offset(if on { 14.0 } else { 0.0 }, 0.0)
                .offset_motion(motion::spring(motion::ROW)),
        )
}

/// Loader sizes (canvas `StSpinner`): sm 12, md 16, lg 24 pt.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Spin {
    Sm,
    Md,
    Lg,
}

/// The 2×2 loader (canvas `StSpinner`): four square cells light in turn, clockwise, every
/// 720 ms. Under Reduce Motion it holds still with the first cell lit.
pub fn spinner(key: &str, sz: Spin, c: Color) -> El {
    let (d, gap) = match sz {
        Spin::Sm => (12.0, 2.0),
        Spin::Md => (16.0, 2.0),
        Spin::Lg => (24.0, 3.0),
    };
    let cell = (d - gap) / 2.0;
    let active = motion::idle_loops_active();
    let sq = |n: usize| {
        let e = el().key(format!("{key}-{n}")).size(cell, cell).fill(c);
        if active { e.cycle(motion::spin_cell(n)) } else { e.opacity(if n == 0 { 1.0 } else { 0.7 }) }
    };
    col()
        .key(key)
        .role("progressbar")
        .label("Loading")
        .size(d, d)
        .gap(gap)
        .child(row().gap(gap).child(sq(0)).child(sq(1)))
        .child(row().gap(gap).child(sq(2)).child(sq(3)))
}

/// A 6 pt status dot; `live` pulses it (`livepulse`, `stbp`).
pub fn dot(c: Color, live: Option<&'static [rune::Beat]>) -> El {
    let d = el().size(6.0, 6.0).radius(3.0).fill(c);
    match live {
        Some(beats) => motion::looped(d, beats),
        None => d,
    }
}

/// A dot and a mono label that pulse together (account-02 "waiting for browser", `pl`).
pub fn live_label(key: &str, c: Color, t: impl Into<String>, beats: &'static [rune::Beat]) -> El {
    motion::looped(row().key(key).gap(6.0).center_y().child(dot(c, None)).child(text(t).font(mono(size::XS)).color(c)), beats)
}

/// A skeleton bone (canvas `StSkeletonRow`): a flat block with a highlight sweeping across.
pub fn bone(i: &Ink, w: f32, h: f32, delay: f64) -> El {
    let base = el().w(w).h(h).fill(i.border).clip_soft(0.0);
    if !motion::idle_loops_active() {
        return base;
    }
    base.child(
        el().pin(Some(0.0), Some(0.0), None, Some(0.0))
            .w(w * 0.55)
            .linear_gradient(
                std::f32::consts::FRAC_PI_2,
                [(0.0, Color::TRANSPARENT), (0.5, i.border_strong.alpha(0.65)), (1.0, Color::TRANSPARENT)],
            )
            .looping(motion::shimmer(delay)),
    )
}

/// A list row's skeleton (canvas `StSkeletonRow`), for the first sync: the bone widths vary by
/// row, and `n` staggers the sweep 120 ms a row.
pub fn skeleton_row(i: &Ink, n: usize, w: f32) -> El {
    let v = [(0.42, 0.76, 0.92, 0.38), (0.54, 0.64, 0.84, 0.46), (0.34, 0.86, 0.70, 0.32)][n % 3];
    let delay = (n % 5) as f64 * 0.12;
    let body = w - 14.0 - 16.0 - 16.0;
    row()
        .key(format!("skeleton-{n}"))
        .w_full()
        .gap(10.0)
        .pl(14.0)
        .pr(16.0)
        .pt(12.0)
        .pb(13.0)
        .fill(i.surface)
        .border_sides([0.0, 0.0, 1.0, 2.0], i.border)
        .child(el().size(6.0, 6.0).mt(4.0).radius(3.0).fill(i.border))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(7.0)
                .child(row().w_full().justify_between().child(bone(i, body * v.0, 12.0, delay)).child(bone(i, 32.0, 10.0, delay)))
                .child(bone(i, body * v.1, 11.0, delay))
                .child(bone(i, body * v.2, 10.0, delay))
                .child(bone(i, body * v.3, 9.0, delay).mt(2.0)),
        )
}

/// Progress bar heights (canvas `StProgress`): xs 2 pt (default hairline), sm 4 pt.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ProgressSize {
    Xs,
    Sm,
}

impl ProgressSize {
    const fn height(self) -> f32 {
        match self {
            ProgressSize::Xs => 2.0,
            ProgressSize::Sm => 4.0,
        }
    }
}

/// A determinate progress bar (canvas `StProgress`): 2 pt or 4 pt track in any tone/hue color.
pub fn progress(i: &Ink, key: &str, label_text: &str, fill_frac: f32, bar_color: Color, sz: ProgressSize) -> El {
    row()
        .key(key)
        .role("progressbar")
        .label(label_text)
        .w_full()
        .h(sz.height())
        .fill(i.border)
        .child(el().h_full().w_frac(fill_frac.clamp(0.0, 1.0)).fill(bar_color))
}

/// An indeterminate progress bar (canvas `StProgress`): a 30 % segment sweeps across.
/// Pass `w <= 0.0` to fill the parent width (`w_full`).
pub fn progress_indeterminate(i: &Ink, key: &str, w: f32, bar_color: Color, sz: ProgressSize) -> El {
    let bar = if rune::is_headless() || !motion::idle_loops_active() {
        row().w_full().h_full().child(el().w_frac(0.32).h_full()).child(el().w_frac(0.30).h_full().fill(bar_color))
    } else {
        row().w_full().h_full().child(el().h_full().w_frac(0.30).fill(bar_color).looping(motion::progress_sweep()))
    };
    let track = row().key(key).role("progressbar").h(sz.height()).fill(i.border).clip_soft(0.0).child(bar);
    if w > 0.0 { track.w(w) } else { track.w_full() }
}

/// An indeterminate 2 pt accent progress bar (canvas `StProgress`).
pub fn progress_sweep(i: &Ink, key: &str, w: f32) -> El {
    progress_indeterminate(i, key, w, i.accent, ProgressSize::Xs)
}

/// Banner tone (canvas `StBanner`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BannerTone {
    Warning,
    Danger,
    Info,
    Neutral,
}

/// Banner layout (canvas `StBanner`): standalone bordered card or full-width pane banner.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BannerLayout {
    Card,
    Banner,
}

/// Fields for [`banner`] (canvas `StBanner`).
pub struct Banner<'a> {
    pub key: &'a str,
    pub tone: BannerTone,
    pub layout: BannerLayout,
    pub icon: &'static Icon,
    pub title: &'a str,
    pub code: Option<&'a str>,
    pub detail: Option<&'a str>,
    pub extra: Option<El>,
    pub actions: Vec<El>,
    pub dismiss: Option<El>,
}

/// A status / error / notice banner or card (canvas `StBanner`).
pub fn banner(i: &Ink, spec: Banner<'_>) -> El {
    let (bg, rule, ic_color, code_fg, code_border) = match spec.tone {
        BannerTone::Warning => (
            crate::theme::srgb_mix(i.surface, i.warning, 0.06),
            i.warning,
            i.warning,
            i.warning,
            crate::theme::srgb_mix(i.border, i.warning, 0.35),
        ),
        BannerTone::Danger => (
            crate::theme::srgb_mix(i.surface, i.danger, 0.06),
            i.danger,
            i.danger,
            i.danger,
            crate::theme::srgb_mix(i.border, i.danger, 0.35),
        ),
        BannerTone::Info => (
            crate::theme::srgb_mix(i.surface, i.accent, 0.07),
            i.accent,
            i.accent,
            i.accent,
            crate::theme::srgb_mix(i.border, i.accent, 0.35),
        ),
        BannerTone::Neutral => (i.subtle, i.border_strong, i.muted, i.muted, i.border),
    };
    let title_el = match spec.layout {
        BannerLayout::Card => text(spec.title).font(mono(size::MD)).color(i.ink).wrap(),
        BannerLayout::Banner => text(spec.title).font(sans(size::SM, 500.0)).color(i.ink).wrap(),
    };
    let code_el = spec.code.map(|code| row().h(18.0).px(6.0).center().fill(i.bg).border(1.0, code_border).child(label(code, code_fg)));
    let head = if spec.layout == BannerLayout::Banner {
        row().w_full().min_w(0.0).gap(8.0).items_start().child(title_el.grow(1.0).min_w(0.0)).children(code_el)
    } else {
        row().w_full().min_w(0.0).gap(8.0).center_y().flex_wrap().child(title_el).children(code_el)
    };
    let mut body = col().grow(1.0).min_w(0.0).h_full().gap(if spec.layout == BannerLayout::Banner { 4.0 } else { 6.0 }).child(head);
    if let Some(detail) = spec.detail {
        body = body.child(text(detail).font(sans(size::SM, 400.0)).color(i.text).wrap());
    }
    if let Some(extra) = spec.extra {
        body = body.child(extra.mt(if spec.layout == BannerLayout::Banner { 2.0 } else { 4.0 }));
    }
    if !spec.actions.is_empty() {
        if spec.layout == BannerLayout::Card {
            body = body.child(el().grow(1.0));
        }
        let mut act = row().w_full().gap(8.0).center_y().flex_wrap().mt(if spec.layout == BannerLayout::Banner { 4.0 } else { 6.0 });
        for a in spec.actions {
            act = act.child(a);
        }
        body = body.child(act);
    }
    let mut r = row().key(spec.key).role("status").label(spec.title).w_full().gap(12.0).items_start().fill(bg);
    r = match spec.layout {
        BannerLayout::Card => r.padding(16.0).border(1.0, i.border),
        BannerLayout::Banner => r.pt(10.0).pb(10.0).pr(12.0).pl(14.0).border_sides([0.0, 0.0, 1.0, 0.0], i.border),
    };
    r = r
        .child(el().pin(Some(0.0), Some(0.0), None, Some(0.0)).w(2.0).fill(rule))
        .child(row().size(16.0, 20.0).center().child(icon(spec.icon, 16.0).color(ic_color)))
        .child(body);
    if let Some(dismiss) = spec.dismiss {
        r = r.child(dismiss);
    }
    r
}

/// Visual state for a context menu row (canvas `StMenuItem`).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum MenuItemState {
    #[default]
    Default,
    Hover,
    Danger,
    Disabled,
}

/// Fields for [`menu_item`] (canvas `StMenuItem`).
pub struct MenuItem<'a> {
    pub key: &'a str,
    pub lead: Option<El>,
    pub label: &'a str,
    pub sub: Option<&'a str>,
    pub shortcut: Option<&'a str>,
    pub submenu: bool,
    pub state: MenuItemState,
}

/// A 30 pt menu row for context menus and dropdowns (canvas `StMenuItem`).
pub fn menu_item(i: &Ink, item: MenuItem<'_>) -> El {
    let (fill, hover, fg, lead_color) = match item.state {
        MenuItemState::Default => (Color::TRANSPARENT, i.hover, i.emphasis, i.icon),
        MenuItemState::Hover => (i.hover, i.hover, i.ink, i.ink),
        MenuItemState::Danger => (Color::TRANSPARENT, crate::theme::srgb_mix(i.surface, i.danger, 0.12), i.danger, i.danger),
        MenuItemState::Disabled => (Color::TRANSPARENT, Color::TRANSPARENT, i.muted, i.icon),
    };
    let mut r = row()
        .key(item.key)
        .role("menuitem")
        .label(item.label)
        .focusable(item.state != MenuItemState::Disabled)
        .w_full()
        .h(30.0)
        .px(10.0)
        .gap(10.0)
        .center_y()
        .fill(fill)
        .hover_fill(hover);
    if item.state == MenuItemState::Disabled {
        r = r.opacity(0.55).disabled(true);
    }
    if let Some(lead) = item.lead {
        r = r.child(row().size(16.0, 16.0).center().color(lead_color).child(lead));
    }
    r = r.child(text(item.label).font(sans(size::SM, 400.0)).color(fg).grow(1.0).truncate());
    if let Some(sub) = item.sub {
        r = r.child(text(sub).font(mono(size::XS)).color(i.muted).ml(8.0));
    }
    if let Some(shortcut) = item.shortcut {
        r = r.child(text(shortcut).font(mono(size::XS)).color(i.muted).ml(12.0));
    }
    if item.submenu {
        r = r.child(icon(&icons::CHEVRON_RIGHT, 14.0).color(i.icon).ml(4.0));
    }
    r
}

/// A 32 pt picker row for snooze, move and identity popovers (canvas `InbMenuItem`).
pub fn picker_item(
    i: &Ink,
    key: &str,
    lead: Option<El>,
    label_text: &str,
    detail: Option<&str>,
    kbd_hint: Option<&str>,
    active: bool,
) -> El {
    let mut r = row()
        .key(key)
        .role("option")
        .label(label_text)
        .focusable(true)
        .w_full()
        .h(32.0)
        .px(10.0)
        .gap(10.0)
        .center_y()
        .fill(if active { i.accent_soft } else { Color::TRANSPARENT })
        .hover_fill(if active { i.accent_soft } else { i.hover })
        .border_sides([0.0, 0.0, 0.0, 2.0], if active { i.accent } else { Color::TRANSPARENT });
    if let Some(lead) = lead {
        r = r.child(row().size(16.0, 16.0).center().child(lead));
    }
    r = r.child(text(label_text).font(sans(size::SM, 400.0)).color(if active { i.ink } else { i.emphasis }).grow(1.0).truncate());
    if let Some(detail) = detail {
        r = r.child(text(detail).font(mono(size::XS)).color(i.muted));
    }
    if let Some(k) = kbd_hint {
        r = r.child(kbd(i, k));
    }
    r
}

/// Tag tones (canvas `InbTag`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TagTone {
    Default,
    Accent,
    Warning,
    Success,
    Account(u8),
}

/// A 20 pt square-cornered inline tag (canvas `InbTag`), with optional 6 pt dot and remove icon.
pub fn tag(i: &Ink, label_text: &str, tone: TagTone, show_dot: bool, removable: bool) -> El {
    let (fg, bg, border, dot_color, x_color) = match tone {
        TagTone::Default => (i.muted, i.subtle, i.border, i.accent, i.muted),
        TagTone::Accent => (i.ink, i.accent_soft, i.accent, i.accent, i.accent),
        TagTone::Warning => (i.warning, i.subtle, i.border_strong, i.warning, i.muted),
        TagTone::Success => (i.success, i.subtle, i.border_strong, i.success, i.muted),
        TagTone::Account(hue) => (i.emphasis, i.subtle, i.border, account_hue(hue), i.muted),
    };
    let mut r = row().h(20.0).px(6.0).gap(5.0).shrink_by(0.0).center_y().fill(bg).border(1.0, border);
    if show_dot {
        r = r.child(el().size(6.0, 6.0).shrink_by(0.0).radius(3.0).fill(dot_color));
    }
    r = r.child(text(label_text).font(mono(size::XS)).color(fg).truncate());
    if removable {
        r = r.child(icon(&icons::CLOSE, 10.0).color(x_color).ml(1.0));
    }
    r
}

/// Provider badge sizes (canvas `ProviderBadge`): sm 20 (12 pt icon), md 32 (16), lg 48 (24).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ProviderBadgeSize {
    Sm,
    Md,
    Lg,
}

impl ProviderBadgeSize {
    const fn dims(self) -> (f32, f32) {
        match self {
            ProviderBadgeSize::Sm => (20.0, 12.0),
            ProviderBadgeSize::Md => (32.0, 16.0),
            ProviderBadgeSize::Lg => (48.0, 24.0),
        }
    }
}

/// Square framed provider glyph (canvas `ProviderBadge`).
pub fn provider_badge(i: &Ink, p: ProviderChoice, sz: ProviderBadgeSize) -> El {
    let (ic, tint, wide): (&'static Icon, Option<Color>, bool) = match p {
        ProviderChoice::Microsoft => (&icons::MICROSOFT, None, false),
        ProviderChoice::ICloud => (&icons::ICLOUD, Some(i.ink), false),
        ProviderChoice::Fastmail => (&icons::FASTMAIL, None, false),
        ProviderChoice::Resend => (&icons::RESEND, Some(i.ink), false),
        ProviderChoice::Proton => (&icons::PROTON, Some(i.ink), false),
        ProviderChoice::Yahoo => (&icons::YAHOO, Some(if i.is_dark() { i.ink } else { crate::theme::c("#5F01D1") }), true),
        ProviderChoice::Zoho => (&icons::ZOHO, None, true),
        ProviderChoice::OtherImap => (&icons::SERVER, Some(i.emphasis), false),
        ProviderChoice::Gmail => (&icons::GMAIL, None, false),
    };
    let (box_sz, base_icon_sz) = sz.dims();
    let icon_sz = if wide { (base_icon_sz * 1.42).min(box_sz - 10.0) } else { base_icon_sz };
    let mut g = icon(ic, icon_sz);
    if let Some(t) = tint {
        g = g.color(t);
    }
    row().size(box_sz, box_sz).shrink_by(0.0).center().fill(i.surface).border(1.0, i.border).child(g)
}

/// Provider badge from a stored account's [`pm_core::ProviderKind`] (for route bars and settings).
pub fn provider_kind_badge(i: &Ink, kind: pm_core::ProviderKind, sz: ProviderBadgeSize) -> El {
    let choice = match kind {
        pm_core::ProviderKind::Graph => ProviderChoice::Microsoft,
        pm_core::ProviderKind::Resend => ProviderChoice::Resend,
        pm_core::ProviderKind::Imap => ProviderChoice::OtherImap,
        pm_core::ProviderKind::Gmail => ProviderChoice::Gmail,
    };
    provider_badge(i, choice, sz)
}

/// Provider badge from a stored [`pm_core::Account`] (distinguishes Fastmail and iCloud IMAP).
pub fn account_badge(i: &Ink, a: &pm_core::Account, sz: ProviderBadgeSize) -> El {
    provider_badge(i, crate::settings::provider_choice_for_account(a), sz)
}

/// Opens a URL in the browser; ignores failure (the link is shown to copy). `PENMAIL_NO_OPEN=1`
/// skips it, for scripted sign-in tests that play the browser's part themselves.
pub fn open(tx: &mut Tx, url: &str) {
    if std::env::var_os("PENMAIL_NO_OPEN").is_some() {
        return;
    }
    let _ = tx.open_url(url);
}
