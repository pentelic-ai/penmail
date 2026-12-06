//! Shared pieces, after the canvas components: AccTitlebar, StatusBar, Button, Input, Kbd,
//! AccountDot, Avatar, Chip.

use rune::{Color, El, Icon, TextCase, TextEdit, Tx, col, el, icon, row, text, text_input};

use crate::motion;
use crate::state::AppState;
use crate::theme::{Ink, LABEL, mono, sans, size};

/// Uppercase mono label (`.label`).
pub fn label(s: impl Into<String>, c: Color) -> El {
    text(s).font(LABEL).text_case(TextCase::Uppercase).color(c)
}

/// The 38 pt titlebar (canvas `AccTitlebar`): room for the traffic lights, a centred uppercase
/// title and an optional step on the right. The whole bar drags the window.
pub fn titlebar(i: &Ink, title: &str, meta: Option<&str>) -> El {
    let side = |e: El| row().grow(1.0).h_full().center_y().child(e);
    row()
        .key("titlebar")
        .h(38.0)
        .w_full()
        .px(16.0)
        .center_y()
        .fill(i.bg)
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .window_drag()
        .child(side(el()))
        .child(label(title, i.muted))
        .child(side(meta.map(|m| label(m, i.icon)).unwrap_or_else(el)).justify_end())
}

/// A full-window screen: titlebar, content, 24 pt status bar.
pub fn window(i: &Ink, title: &str, meta: Option<&str>, content: El, status: El) -> El {
    col().w_full().h_full().fill(i.bg).child(titlebar(i, title, meta)).child(content.grow(1.0).min_h(0.0)).child(status)
}

/// The status bar with a lock icon on the left (onboarding screens).
pub fn status_plain(i: &Ink, left: &str, right: &str) -> El {
    let mut l = row().center_y().gap(6.0);
    if !left.is_empty() {
        l = l.child(icon(&crate::icons::LOCK, 12.0).color(i.icon)).child(text(left).font(mono(size::XS)).color(i.muted));
    }
    row()
        .key("status")
        .h(24.0)
        .w_full()
        .px(16.0)
        .center_y()
        .justify_between()
        .fill(i.bg)
        .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
        .child(l)
        .child(text(right).font(mono(size::XS)).color(i.muted))
}

/// Button tones (canvas `Button`).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Ink,
    Ghost,
    Quiet,
}

/// Button sizes: sm 26, md 32, lg 44.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Size {
    Sm,
    Md,
    Lg,
}

pub fn button(i: &Ink, key: &str, label_text: &str, hint: Option<&str>, tone: Tone, sz: Size) -> El {
    let (h, px, fs) = match sz {
        Size::Sm => (26.0, 12.0, size::SM),
        Size::Md => (32.0, 16.0, size::MD),
        Size::Lg => (44.0, 24.0, size::BASE),
    };
    let (fill, fg, border, hover) = match tone {
        Tone::Ink => (i.ink, i.on_ink, Color::TRANSPARENT, i.emphasis),
        Tone::Ghost => (Color::TRANSPARENT, i.emphasis, i.border_strong, i.hover),
        Tone::Quiet => (Color::TRANSPARENT, i.text, Color::TRANSPARENT, i.hover),
    };
    let mut b = row()
        .key(key)
        .role("button")
        .label(label_text)
        .focusable(true)
        .h(h)
        .px(px)
        .gap(8.0)
        .center_y()
        .fill(fill)
        .hover_fill(hover)
        .border(1.0, border)
        .focus_ring(2.0, 2.0, i.accent)
        // `btn-press`: `:active` scale(0.98) inside the resting frame, back on --ease-out.
        .press_scale(0.98)
        .press_motion(motion::out(motion::FAST), motion::out(motion::FAST))
        .child(text(label_text).font(sans(fs, 500.0)).color(fg));
    if let Some(hint) = hint {
        let hint_el = if hint == "↵" {
            icon(&crate::icons::ENTER, 14.0).color(fg.alpha(0.8))
        } else {
            text(hint).font(mono(size::XS)).color(fg.alpha(0.72))
        };
        b = b.child(hint_el);
    }
    b
}

/// A disabled look for a button: dimmed and inert.
pub fn disabled(e: El) -> El {
    e.opacity(0.4).disabled(true)
}

/// A labelled text field (canvas `Input`): uppercase label, 36 pt field, optional hint.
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
    let mut input = text_input(edit, sans(size::MD, 400.0))
        .single_line()
        .key(key)
        .label(label_text)
        .placeholder(placeholder, i.icon)
        .caret_color(i.accent)
        .color(i.ink)
        .w_full()
        .px(12.0)
        .py(9.0)
        .fill(i.subtle)
        .border(1.0, i.border)
        .focus_border(i.accent)
        .focus_ring(3.0, 0.0, i.accent_soft)
        .on_edit(access);
    if secure {
        input = input.secure();
    }
    let mut c = col().w_full().gap(6.0).child(label(label_text, i.muted)).child(input);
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
        .center()
        .fill(i.hover)
        .border_sides([1.0, 1.0, 2.0, 1.0], i.border_strong)
        .radius(3.0)
        .child(text(k).font(mono(size::XS)).color(i.text))
}

/// The 8 pt account dot.
pub fn account_dot(hue: u8, d: f32) -> El {
    el().size(d, d).radius(d / 2.0).fill(crate::theme::account_hue(hue))
}

/// A round avatar with initials (canvas `Avatar`).
pub fn avatar(i: &Ink, initials: &str, d: f32) -> El {
    row()
        .size(d, d)
        .radius(d / 2.0)
        .center()
        .fill(i.hover)
        .border(1.0, i.border)
        .child(text(initials).font(mono(size::XS)).color(i.emphasis))
}

/// A filter chip (canvas `Chip`).
pub fn chip(i: &Ink, label_text: &str, count: Option<u32>, dot: bool, selected: bool) -> El {
    let mut c = row()
        .h(24.0)
        .px(8.0)
        .gap(6.0)
        .center_y()
        .fill(if selected { i.accent_soft } else { i.subtle })
        .border(1.0, if selected { i.accent } else { i.border });
    if dot {
        c = c.child(el().size(6.0, 6.0).radius(3.0).fill(i.accent));
    }
    c = c.child(text(label_text).font(sans(size::XS, 400.0)).color(if selected { i.ink } else { i.text }));
    if let Some(n) = count {
        c = c.child(text(n.to_string()).font(mono(size::XS)).color(i.muted));
    }
    c
}

/// A 28 pt icon button (canvas `IconButton`).
pub fn icon_button(i: &Ink, key: &str, label_text: &str, ic: &'static Icon) -> El {
    row()
        .key(key)
        .role("button")
        .label(label_text)
        .focusable(true)
        .size(28.0, 28.0)
        .center()
        .hover_fill(i.hover)
        .press_scale(0.94)
        .press_motion(motion::out(motion::FAST), motion::out(motion::FAST))
        .child(icon(ic, 16.0).color(i.muted))
}

/// Loader sizes (canvas `StSpinner`): sm 12, lg 24 pt (md 16 is unused in the app).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Spin {
    Sm,
    Lg,
}

/// The 2×2 loader (canvas `StSpinner`): four square cells light in turn, clockwise, every
/// 720 ms. Under Reduce Motion it holds still with the first cell lit.
pub fn spinner(key: &str, sz: Spin, c: Color) -> El {
    let (d, gap) = match sz {
        Spin::Sm => (12.0, 2.0),
        Spin::Lg => (24.0, 3.0),
    };
    let cell = (d - gap) / 2.0;
    let sq = |n: usize| el().key(format!("{key}-{n}")).size(cell, cell).fill(c).cycle(motion::spin_cell(n));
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
    el().w(w).h(h).fill(i.border).clip_soft(0.0).child(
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

/// An indeterminate 2 pt progress bar (canvas `StProgress`): a 30 % segment sweeps across.
pub fn progress_sweep(i: &Ink, key: &str, w: f32) -> El {
    row()
        .key(key)
        .role("progressbar")
        .w(w)
        .h(2.0)
        .fill(i.border)
        .clip_soft(0.0)
        .child(el().h_full().w(w * 0.3).fill(i.accent).looping(motion::progress_sweep()))
}

/// Opens a URL in the browser; ignores failure (the link is shown to copy). `PENMAIL_NO_OPEN=1`
/// skips it, for scripted sign-in tests that play the browser's part themselves.
pub fn open(tx: &mut Tx, url: &str) {
    if std::env::var_os("PENMAIL_NO_OPEN").is_some() {
        return;
    }
    let _ = tx.open_url(url);
}
