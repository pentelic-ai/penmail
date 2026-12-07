//! Loading states, skeleton rows (comfortable & compact), 180ms reading-pane skeleton,
//! ⌘R "Checking N accounts…" drawer, and the `states-06` Loading & Skeleton spec board.

use rune::{Color, El, ScrollSpec, col, el, row, text};

use crate::motion::{self, Enter};
use crate::state::AppState;
use crate::theme::{Ink, LABEL, account_hue, mono, sans, size};
use crate::ui::parts::{
    ProgressSize, Size, Spin, Tone, account_dot, button, button_loading, label, progress, progress_indeterminate, spinner,
};

// ───────────────────────────── shimmer bones ─────────────────────────────

fn shimmer_bone(w_el: El, bg: Color, hi: Color, h: f32, delay: f64, pill: bool) -> El {
    let mut b = w_el.h(h).fill(bg).clip_soft(0.0);
    if pill {
        b = b.radius(h / 2.0);
    }
    if !motion::idle_loops_active() {
        return b;
    }
    b.child(
        el().pin(Some(0.0), Some(0.0), None, Some(0.0))
            .w_frac(0.55)
            .linear_gradient(std::f32::consts::FRAC_PI_2, [(0.0, Color::TRANSPARENT), (0.5, hi.alpha(0.65)), (1.0, Color::TRANSPARENT)])
            .looping(motion::shimmer(delay)),
    )
}

/// Primary skeleton bone (`--color-border` fill) of fixed width `w`.
pub fn bone(i: &Ink, w: f32, h: f32, delay: f64) -> El {
    shimmer_bone(el().w(w), i.border, i.border_strong, h, delay, false)
}

/// Secondary skeleton bone (`--color-hover` fill) of fixed width `w`.
pub fn bone_sub(i: &Ink, w: f32, h: f32, delay: f64) -> El {
    shimmer_bone(el().w(w), i.hover, i.border_strong, h, delay, false)
}

/// Fractional-width bone (`0.0..=1.0` of parent) with optional secondary fill.
pub fn bone_frac(i: &Ink, frac: f32, h: f32, delay: f64, sub: bool) -> El {
    shimmer_bone(el().w_frac(frac), if sub { i.hover } else { i.border }, i.border_strong, h, delay, false)
}

/// Flex-growing bone (`grow(1.0)`).
pub fn bone_grow(i: &Ink, h: f32, delay: f64, sub: bool) -> El {
    shimmer_bone(el().grow(1.0).min_w(0.0), if sub { i.hover } else { i.border }, i.border_strong, h, delay, false)
}

/// Circular pill bone for avatar placeholders.
pub fn bone_pill(i: &Ink, d: f32, delay: f64) -> El {
    shimmer_bone(el().w(d), i.border, i.border_strong, d, delay, true)
}

// ───────────────────────────── 01 · Skeleton list rows ─────────────────────────────

/// Comfortable (88px) or Compact (46px) skeleton message row (`StSkeletonRow` in `states-06`),
/// matching exact `MessageRow` lanes with a 120ms staggered shimmer wave.
pub fn skeleton_row(i: &Ink, n: usize, compact: bool) -> El {
    let v = [(0.42, 0.76, 0.92, 0.38), (0.54, 0.64, 0.84, 0.46), (0.34, 0.86, 0.70, 0.32)][n % 3];
    let delay = (n % 5) as f64 * 0.12;
    let top = row()
        .w_full()
        .justify_between()
        .gap(12.0)
        .center_y()
        .child(bone_frac(i, v.0, 12.0, delay, false))
        .child(bone_sub(i, 32.0, 10.0, delay));
    let mut body = col().grow(1.0).min_w(0.0).gap(if compact { 5.0 } else { 7.0 }).child(top).child(bone_frac(i, v.1, 11.0, delay, false));
    if !compact {
        body = body.child(bone_frac(i, v.2, 10.0, delay, true)).child(bone_frac(i, v.3, 9.0, delay, true).mt(2.0));
    }
    row()
        .key(format!("skeleton-{}-{n}", if compact { "c" } else { "f" }))
        .w_full()
        .h(if compact { 46.0 } else { 88.0 })
        .gap(10.0)
        .pl(14.0)
        .pr(16.0)
        .pt(if compact { 8.0 } else { 12.0 })
        .pb(if compact { 8.0 } else { 13.0 })
        .fill(i.surface)
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(el().pin(Some(0.0), Some(0.0), None, Some(0.0)).w(2.0).fill(i.hover))
        .child(el().size(6.0, 6.0).mt(4.0).radius(3.0).fill(i.border))
        .child(body)
}

/// Full list of skeleton rows during initial sync (`states-02` / `states-06`).
pub fn skeleton_list(i: &Ink, compact: bool, count: usize) -> El {
    let mut c = col().key("skeleton").role("status").label("Loading messages").w_full().grow(1.0).min_h(0.0).clip_soft(0.0);
    for n in 0..count {
        c = c.child(skeleton_row(i, n, compact));
    }
    c
}

// ───────────────────────────── 02 · ⌘R Check-all accounts drawer ─────────────────────────────

/// Inline drawer revealed on ⌘R between the list header and the first message row (`states-06` #02).
/// Replaces the list header's bottom divider with an active 2px accent indeterminate sweep so double
/// hairlines never stack.
pub fn check_all_drawer(s: &AppState, i: &Ink, _width: f32) -> Option<El> {
    if !s.check_all_visible() {
        return None;
    }
    let ch = s.sys.check_all.as_ref().filter(|c| c.active)?;
    let n = ch.accounts.len().max(1);
    let label_text = format!("Checking {n} account{}…", if n == 1 { "" } else { "s" });
    let mut dots = row().gap(5.0).center_y();
    for (idx, aid) in ch.accounts.iter().enumerate() {
        let color = s.account(aid).map(|a| a.color).unwrap_or(idx as u8);
        let done = ch.completed.contains(aid);
        let dot = el().key(format!("check-dot-{idx}")).size(6.0, 6.0).radius(3.0).fill(account_hue(color));
        dots = dots.child(if done {
            dot
        } else if motion::idle_loops_active() {
            dot.cycle(motion::dot_wave(idx))
        } else {
            dot.opacity(0.75)
        });
    }
    Some(
        col()
            .key("check-all-drawer")
            .role("status")
            .label(label_text.clone())
            .w_full()
            .child(
                row()
                    .w_full()
                    .py(10.0)
                    .px(16.0)
                    .gap(10.0)
                    .center_y()
                    .fill(i.subtle)
                    .child(spinner("check-all-spin", Spin::Sm, i.accent))
                    .child(text(label_text).font(mono(size::XS)).color(i.ink))
                    .child(el().grow(1.0))
                    .child(dots),
            )
            .child(progress_indeterminate(i, "check-all-prog", 0.0, i.accent, ProgressSize::Xs))
            .enter(motion::rise(-6.0), motion::ROW),
    )
}

// ───────────────────────────── 03 · Skeleton reading pane ─────────────────────────────

/// Reading-pane cold-fetch skeleton (`states-06` #03), shown only after the 180 ms threshold so
/// cached SQLite threads (<20 ms) never flash.
pub fn reader_skeleton(i: &Ink) -> El {
    let chips = row().gap(8.0).mb(14.0).child(bone_sub(i, 74.0, 22.0, 0.0)).child(bone_sub(i, 58.0, 22.0, 0.11));
    let subject = bone_frac(i, 0.62, 24.0, 0.0, false);
    let route = row()
        .w_full()
        .mt(16.0)
        .py(10.0)
        .px(12.0)
        .gap(12.0)
        .center_y()
        .fill(i.subtle)
        .border(1.0, i.border)
        .child(bone(i, 20.0, 20.0, 0.11).shrink_by(0.0))
        .child(bone_grow(i, 12.0, 0.11, false).max_w(240.0))
        .child(el().grow(0.3).min_w(0.0))
        .child(bone(i, 72.0, 12.0, 0.22).shrink_by(0.0));
    let earlier = row()
        .w_full()
        .mt(16.0)
        .py(11.0)
        .gap(12.0)
        .center_y()
        .border_sides([1.0, 0.0, 1.0, 0.0], i.border)
        .child(bone_pill(i, 20.0, 0.11).shrink_by(0.0))
        .child(bone(i, 78.0, 11.0, 0.11).shrink_by(0.0))
        .child(bone_grow(i, 11.0, 0.22, true))
        .child(bone_sub(i, 36.0, 11.0, 0.22).shrink_by(0.0));
    let sender = row()
        .w_full()
        .mt(18.0)
        .gap(12.0)
        .center_y()
        .child(bone_pill(i, 38.0, 0.22).shrink_by(0.0))
        .child(col().grow(1.0).min_w(0.0).gap(7.0).child(bone_frac(i, 0.56, 13.0, 0.22, false)).child(bone_frac(i, 0.42, 10.0, 0.33, true)))
        .child(bone_sub(i, 58.0, 11.0, 0.33).shrink_by(0.0));
    let para = col()
        .w_full()
        .mt(18.0)
        .gap(10.0)
        .child(bone_frac(i, 0.18, 12.0, 0.22, true))
        .child(bone_frac(i, 0.94, 12.0, 0.33, true))
        .child(bone_frac(i, 0.88, 12.0, 0.33, true))
        .child(bone_frac(i, 0.71, 12.0, 0.44, true));
    let footer = row()
        .w_full()
        .mt(18.0)
        .pt(16.0)
        .gap(10.0)
        .justify_between()
        .center_y()
        .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
        .child(
            row()
                .grow(1.0)
                .min_w(0.0)
                .max_w(260.0)
                .h(36.0)
                .px(12.0)
                .gap(10.0)
                .center_y()
                .fill(i.subtle)
                .border(1.0, i.border)
                .child(bone(i, 14.0, 14.0, 0.33).shrink_by(0.0))
                .child(bone_grow(i, 11.0, 0.44, false)),
        )
        .child(row().gap(8.0).shrink_by(0.0).center_y().child(bone_sub(i, 56.0, 26.0, 0.33)).child(bone(i, 68.0, 26.0, 0.44)));

    let top_group = col().w_full().min_h(0.0).child(chips).child(subject).child(route).child(earlier).child(sender).child(para);

    col()
        .key("reader-skeleton")
        .role("status")
        .label("Loading message")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .justify_between()
        .child(top_group)
        .child(footer)
        .enter(motion::rise(4.0), motion::ROW)
}

/// Startup skeleton shell for `Phase::Loading` (replaces a blank window while local state and
/// mailboxes initialize). Uses the same 3-pane responsive geometry as the live inbox.
pub fn loading_shell(cx: &mut rune::Cx<AppState>, i: &Ink) -> El {
    let (vw, _) = cx.window_size();
    let (sb_w, list_w, reader_w) = crate::ui::inbox::pane_widths(vw, false);
    let compact_r = reader_w < 430.0;

    let toolbar = row()
        .key("loading-toolbar")
        .w_full()
        .h(38.0)
        .fill(i.bg)
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .window_drag()
        .child(
            row()
                .w(sb_w)
                .h_full()
                .pl(78.0)
                .pr(12.0)
                .center_y()
                .justify_end()
                .border_sides([0.0, 1.0, 0.0, 0.0], i.border)
                .child(bone_sub(i, 18.0, 18.0, 0.0)),
        )
        .child(
            row().w(list_w).h_full().px(16.0).gap(8.0).center_y().border_sides([0.0, 1.0, 0.0, 0.0], i.border).child(
                row()
                    .grow(1.0)
                    .min_w(0.0)
                    .h(26.0)
                    .px(10.0)
                    .center_y()
                    .fill(i.subtle)
                    .border(1.0, i.border)
                    .child(bone_frac(i, 0.45, 10.0, 0.06, true)),
            ),
        )
        .child(
            row()
                .grow(1.0)
                .min_w(0.0)
                .h_full()
                .px(16.0)
                .gap(8.0)
                .center_y()
                .justify_end()
                .child(bone_sub(i, 20.0, 20.0, 0.08))
                .child(bone_sub(i, 20.0, 20.0, 0.14))
                .child(bone_sub(i, 20.0, 20.0, 0.20)),
        );

    let mut sb_items = col().w_full().grow(1.0).min_h(0.0).clip_soft(0.0);
    for (idx, frac) in [0.62_f32, 0.54, 0.46, 0.42, 0.50].into_iter().enumerate() {
        let d = idx as f64 * 0.08;
        sb_items = sb_items.child(
            row().h(30.0).mx(8.0).px(12.0).gap(10.0).center_y().child(bone_sub(i, 14.0, 14.0, d).shrink_by(0.0)).child(bone_frac(
                i,
                frac,
                10.0,
                d,
                idx != 0,
            )),
        );
    }
    sb_items = sb_items.child(row().w_full().pt(16.0).pb(6.0).px(20.0).child(bone_sub(i, 58.0, 9.0, 0.2)));
    for (idx, frac) in [0.66_f32, 0.58, 0.52].into_iter().enumerate() {
        let d = 0.24 + idx as f64 * 0.08;
        sb_items = sb_items.child(
            row()
                .h(30.0)
                .mx(8.0)
                .px(12.0)
                .gap(10.0)
                .center_y()
                .child(row().w(16.0).center().child(bone_pill(i, 8.0, d)))
                .child(bone_frac(i, frac, 10.0, d, true)),
        );
    }

    let sidebar = col()
        .key("loading-sidebar")
        .role("navigation")
        .label("Loading mailboxes")
        .w(sb_w)
        .h_full()
        .min_h(0.0)
        .pt(12.0)
        .pb(8.0)
        .fill(i.bg)
        .border_sides([0.0, 1.0, 0.0, 0.0], i.border)
        .child(row().mx(8.0).mb(12.0).child(bone_grow(i, 32.0, 0.0, false)))
        .child(sb_items)
        .child(
            row()
                .mx(8.0)
                .px(10.0)
                .py(8.0)
                .gap(8.0)
                .center_y()
                .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
                .child(bone_pill(i, 24.0, 0.2).shrink_by(0.0))
                .child(bone_grow(i, 10.0, 0.26, true)),
        );

    let list_hdr = col()
        .w_full()
        .px(16.0)
        .py(14.0)
        .gap(10.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(bone_frac(i, 0.44, 18.0, 0.0, false))
        .child(
            row()
                .w_full()
                .gaps(6.0, 6.0)
                .flex_wrap()
                .child(bone_sub(i, 44.0, 22.0, 0.06))
                .child(bone_sub(i, 64.0, 22.0, 0.12))
                .child(bone_sub(i, 72.0, 22.0, 0.18)),
        );

    let list_pane = col()
        .key("loading-list")
        .w(list_w)
        .h_full()
        .min_h(0.0)
        .fill(i.surface)
        .border_sides([0.0, 1.0, 0.0, 0.0], i.border)
        .child(list_hdr)
        .child(skeleton_list(i, false, 9));

    let reader_pane = col()
        .key("loading-reader")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .fill(i.surface)
        .px(if compact_r { 18.0 } else { 36.0 })
        .py(24.0)
        .clip_soft(0.0)
        .child(col().w_full().max_w(736.0).grow(1.0).min_h(0.0).child(reader_skeleton(i)));

    let status_bar = row()
        .key("loading-status")
        .role("status")
        .label("Loading mailboxes")
        .w_full()
        .h(24.0)
        .px(12.0)
        .gap(12.0)
        .center_y()
        .justify_between()
        .fill(i.bg)
        .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
        .child(
            row()
                .grow(1.0)
                .min_w(0.0)
                .gap(6.0)
                .center_y()
                .child(spinner("loading-shell-spin", Spin::Sm, i.accent))
                .child(text("Loading mailboxes…").font(mono(size::XS)).color(i.muted).truncate()),
        )
        .child(text("Penmail").font(mono(size::XS)).color(i.muted).shrink_by(0.0));

    col()
        .key("loading-shell")
        .w_full()
        .h_full()
        .min_h(0.0)
        .fill(i.bg)
        .child(toolbar)
        .child(row().w_full().grow(1.0).min_h(0.0).child(sidebar).child(list_pane).child(reader_pane))
        .child(status_bar)
}

// ───────────────────────────── states-06 Loading & Skeleton Board ─────────────────────────────

fn spec_annot(i: &Ink, text_str: &str) -> El {
    row().w_full().min_h(34.0).pl(14.0).child(
        row()
            .w_full()
            .pl(18.0)
            .pt(8.0)
            .child(el().pin(Some(0.0), Some(0.0), None, None).size(12.0, 15.0).border_sides([0.0, 0.0, 1.0, 1.0], i.border_strong))
            .child(text(text_str).font(LABEL).text_case(rune::TextCase::Uppercase).color(i.muted).wrap().grow(1.0)),
    )
}

fn spec_head(i: &Ink, idx: &str, place: &str) -> El {
    row().w_full().justify_between().gap(10.0).mb(8.0).child(label(idx, i.emphasis)).child(label(place, i.muted))
}

/// Full `states-06-loading-skeleton-board` built from our live skeleton, spinner, progress,
/// check-all drawer, and loading-button primitives.
pub fn loading_board(_s: &AppState, i: &Ink) -> El {
    let header = row()
        .w_full()
        .pb(16.0)
        .justify_between()
        .items_end()
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(
            col()
                .gap(4.0)
                .child(label("Penmail · 07 States & Edge Cases · Spec Board", i.muted))
                .child(text("Loading & skeleton components").font(mono(size::XXL).tracking(-0.48)).color(i.ink)),
        )
        .child(
            row()
                .gap(18.0)
                .center_y()
                .child(
                    row()
                        .py(6.0)
                        .px(12.0)
                        .gap(8.0)
                        .center_y()
                        .fill(i.surface)
                        .border(1.0, i.border)
                        .child(spinner("board-hdr-spin", Spin::Sm, i.accent))
                        .child(label("Live motion primitives · Rune", i.emphasis)),
                )
                .child(label("6 motion primitives", i.muted)),
        );

    // 01 · Skeleton list rows (3 comfortable + 2 compact)
    let cell_01 = col()
        .w(424.0)
        .child(spec_head(i, "01 · Skeleton list rows", "StSkeletonRow · 2 densities"))
        .child(
            col()
                .w_full()
                .border(1.0, i.border)
                .fill(i.surface)
                .clip_soft(0.0)
                .child(
                    row()
                        .w_full()
                        .py(6.0)
                        .px(14.0)
                        .justify_between()
                        .fill(i.subtle)
                        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                        .child(label("Comfortable · 88px", i.muted))
                        .child(text("stagger 120ms").font(mono(size::XS)).color(i.muted)),
                )
                .child(skeleton_row(i, 0, false))
                .child(skeleton_row(i, 1, false))
                .child(skeleton_row(i, 2, false))
                .child(
                    row()
                        .w_full()
                        .py(6.0)
                        .px(14.0)
                        .justify_between()
                        .fill(i.subtle)
                        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                        .child(label("Compact · 46px", i.muted))
                        .child(text("sender + subject").font(mono(size::XS)).color(i.muted)),
                )
                .child(skeleton_row(i, 3, true))
                .child(skeleton_row(i, 4, true)),
        )
        .child(spec_annot(i, "Staggered 120ms shimmer wave · Exact MessageRow lanes · Zero layout jump on hydrate"));

    // 03 · Skeleton reading pane
    let cell_03 = col()
        .grow(1.0)
        .min_w(0.0)
        .child(spec_head(i, "03 · Skeleton reading pane", "Thread cold-fetch placeholder"))
        .child(col().w_full().grow(1.0).py(20.0).px(28.0).fill(i.surface).border(1.0, i.border).child(reader_skeleton(i)))
        .child(spec_annot(i, "180ms delay threshold before showing skeleton · Never flashes on cached SQLite threads (< 20ms)"));

    // 02 · Checking 8 accounts (Pull-to-refresh · ⌘R)
    let mut wave_dots = row().gap(5.0).center_y();
    for idx in 0..8usize {
        let dot = el().key(format!("b-dot-{idx}")).size(6.0, 6.0).radius(3.0).fill(account_hue(idx as u8));
        wave_dots = wave_dots.child(if motion::idle_loops_active() { dot.cycle(motion::dot_wave(idx)) } else { dot.opacity(0.75) });
    }
    let mini_row = |from: &str, time_str: &str, subj: &str, snip: &str, route: &str, hue: u8, sel: bool| {
        row()
            .w_full()
            .h(88.0)
            .gap(10.0)
            .pl(14.0)
            .pr(16.0)
            .py(12.0)
            .fill(if sel { i.accent_soft } else { i.surface })
            .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
            .child(el().pin(Some(0.0), Some(0.0), None, Some(0.0)).w(2.0).fill(if sel { i.accent } else { account_hue(hue) }))
            .child(el().size(6.0, 6.0).mt(5.0).radius(3.0).fill(i.accent))
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(2.0)
                    .child(
                        row()
                            .w_full()
                            .gap(6.0)
                            .center_y()
                            .child(text(from).font(sans(size::MD, 600.0)).color(i.ink).grow(1.0).truncate())
                            .child(text(time_str).font(mono(size::XS)).color(i.muted)),
                    )
                    .child(text(subj).font(sans(size::SM, 400.0)).color(i.emphasis).truncate())
                    .child(text(snip).font(sans(size::SM, 400.0)).color(i.muted).truncate())
                    .child(text(route).font(mono(size::XS)).color(i.muted).mt(2.0).truncate()),
            )
    };
    let cell_02 = col()
        .w(424.0)
        .child(spec_head(i, "02 · Checking 8 accounts", "Pull-to-refresh · ⌘R"))
        .child(
            col()
                .w_full()
                .grow(1.0)
                .border(1.0, i.border)
                .fill(i.surface)
                .clip_soft(0.0)
                .child(
                    row()
                        .w_full()
                        .py(10.0)
                        .px(16.0)
                        .justify_between()
                        .items_end()
                        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                        .child(text("All Inboxes").font(mono(size::LG).tracking(-0.3)).color(i.ink))
                        .child(text("24 unread · 8 accounts").font(mono(size::XS)).color(i.muted)),
                )
                .child(
                    row()
                        .w_full()
                        .py(9.0)
                        .px(16.0)
                        .gap(10.0)
                        .center_y()
                        .fill(i.subtle)
                        .child(spinner("b02-spin", Spin::Sm, i.accent))
                        .child(text("Checking 8 accounts…").font(mono(size::XS)).color(i.ink))
                        .child(el().grow(1.0))
                        .child(wave_dots),
                )
                .child(progress_indeterminate(i, "b02-prog", 0.0, i.accent, ProgressSize::Xs))
                .child(mini_row(
                    "Mira Santos",
                    "9:41",
                    "Can't export report to PDF",
                    "Every time I click Export on the Q3 report it spins and then nothing downloads.",
                    "→ support@fernhill.example",
                    3,
                    true,
                ))
                .child(mini_row(
                    "Stripe",
                    "9:12",
                    "Your payout of $4,218.40 is on the way",
                    "Expected to arrive Monday, Dec 7 in your account ending 4421.",
                    "→ billing@northwind.example",
                    1,
                    false,
                )),
        )
        .child(spec_annot(i, "180ms ease-out drawer reveal on pull or ⌘R · Sequential account dot pulse · Collapses on done"));

    // 04 · Square spinner
    let spin_scale_tile = |k: &str, sz: Spin, c: Color, name: &str, px_lbl: &str| {
        col()
            .grow(1.0)
            .py(10.0)
            .px(6.0)
            .gap(5.0)
            .items_center()
            .fill(i.bg)
            .border(1.0, i.border)
            .child(row().h(26.0).center().child(spinner(k, sz, c)))
            .child(text(name).font(mono(size::XS)).color(i.emphasis))
            .child(text(px_lbl).font(mono(size::XS)).color(i.muted))
    };
    let spin_tone_tile = |k: &str, c: Color, name: &str, bg: Color, border: Color, fg: Color| {
        row()
            .grow(1.0)
            .h(34.0)
            .px(8.0)
            .gap(8.0)
            .center()
            .fill(bg)
            .border(1.0, border)
            .child(spinner(k, Spin::Sm, c))
            .child(text(name).font(mono(size::XS)).color(fg))
    };
    let cell_04 = col()
        .grow(1.0)
        .min_w(0.0)
        .child(spec_head(i, "04 · Square spinner", "StSpinner"))
        .child(
            col()
                .w_full()
                .grow(1.0)
                .justify_between()
                .py(14.0)
                .px(16.0)
                .fill(i.surface)
                .border(1.0, i.border)
                .child(
                    col().w_full().gap(8.0).child(label("Scale · 2x2 pixel grid", i.muted)).child(
                        row()
                            .w_full()
                            .gap(8.0)
                            .child(spin_scale_tile("sp-sm", Spin::Sm, i.emphasis, "sm", "12px"))
                            .child(spin_scale_tile("sp-md", Spin::Md, i.accent, "md", "16px"))
                            .child(spin_scale_tile("sp-lg", Spin::Lg, i.emphasis, "lg", "24px")),
                    ),
                )
                .child(
                    col()
                        .w_full()
                        .gap(8.0)
                        .child(label("Tones", i.muted))
                        .child(
                            row()
                                .w_full()
                                .gap(8.0)
                                .child(spin_tone_tile("sp-t1", i.emphasis, "default", i.bg, i.border, i.muted))
                                .child(spin_tone_tile("sp-t2", i.accent, "accent", i.bg, i.border, i.muted)),
                        )
                        .child(
                            row()
                                .w_full()
                                .gap(8.0)
                                .child(spin_tone_tile("sp-t3", i.muted, "muted", i.bg, i.border, i.muted))
                                .child(spin_tone_tile("sp-t4", i.on_ink, "on-ink", i.ink, i.ink, i.on_ink)),
                        ),
                ),
        )
        .child(spec_annot(i, "Pure 2x2 clockwise chase · 720ms · Square corners"));

    // 05 · Hairline progress
    let hue_track = |k: &str, hue: u8, name: &str, pct: u8| {
        col()
            .w_full()
            .gap(5.0)
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .child(account_dot(hue, 6.0))
                    .child(text(name).font(mono(size::XS)).color(i.text).grow(1.0).truncate())
                    .child(text(format!("{pct}%")).font(mono(size::XS)).color(i.muted)),
            )
            .child(progress(i, k, name, f32::from(pct) / 100.0, account_hue(hue), ProgressSize::Xs))
    };
    let cell_05 = col()
        .grow(1.0)
        .min_w(0.0)
        .child(spec_head(i, "05 · Hairline progress", "StProgress"))
        .child(
            col()
                .w_full()
                .grow(1.0)
                .justify_between()
                .py(14.0)
                .px(16.0)
                .fill(i.surface)
                .border(1.0, i.border)
                .child(
                    col()
                        .w_full()
                        .gap(12.0)
                        .child(label("Indeterminate sweep", i.muted))
                        .child(
                            col()
                                .w_full()
                                .gap(6.0)
                                .child(
                                    row()
                                        .w_full()
                                        .justify_between()
                                        .child(text("Hairline · 2px").font(mono(size::XS)).color(i.emphasis))
                                        .child(text("1.35s").font(mono(size::XS)).color(i.muted)),
                                )
                                .child(progress_indeterminate(i, "b05-p2", 0.0, i.accent, ProgressSize::Xs)),
                        )
                        .child(
                            col()
                                .w_full()
                                .gap(6.0)
                                .child(
                                    row()
                                        .w_full()
                                        .justify_between()
                                        .child(text("Panel bar · 4px").font(mono(size::XS)).color(i.emphasis))
                                        .child(text("1.35s").font(mono(size::XS)).color(i.muted)),
                                )
                                .child(progress_indeterminate(i, "b05-p4", 0.0, i.accent, ProgressSize::Sm)),
                        ),
                )
                .child(
                    col()
                        .w_full()
                        .pt(12.0)
                        .gap(10.0)
                        .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
                        .child(label("Account hue tracks", i.muted))
                        .child(hue_track("b05-h1", 0, "northwind.example", 72))
                        .child(hue_track("b05-h4", 3, "fernhill.example", 55))
                        .child(hue_track("b05-h7", 6, "me@alexrivera.example", 35)),
                ),
        )
        .child(spec_annot(i, "Replaces list header divider · Never stacks double hairlines"));

    // 06 · Button loading
    let load_row = |name: &str, key: &str, text_lbl: &str, tone: Tone| {
        row()
            .w_full()
            .justify_between()
            .gap(10.0)
            .center_y()
            .child(text(name).font(mono(size::XS)).color(i.muted))
            .child(button_loading(i, key, text_lbl, tone, Size::Md).w(176.0))
    };
    let cell_06 = col()
        .grow(1.12)
        .min_w(0.0)
        .child(spec_head(i, "06 · Button loading", "Button + StSpinner"))
        .child(
            col()
                .w_full()
                .grow(1.0)
                .justify_between()
                .py(14.0)
                .px(16.0)
                .fill(i.surface)
                .border(1.0, i.border)
                .child(
                    col()
                        .w_full()
                        .gap(10.0)
                        .child(load_row("ink", "bl-ink", "Sending…", Tone::Ink))
                        .child(load_row("ghost", "bl-ghost", "Verifying IMAP…", Tone::Ghost))
                        .child(load_row("accent", "bl-accent", "Connecting…", Tone::Accent))
                        .child(load_row("danger", "bl-danger", "Revoking…", Tone::Danger)),
                )
                .child(
                    col()
                        .w_full()
                        .pt(12.0)
                        .gap(8.0)
                        .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
                        .child(
                            row()
                                .w_full()
                                .justify_between()
                                .child(label("Width lock · 104px", i.muted))
                                .child(text("idle → busy").font(mono(size::XS)).color(i.muted)),
                        )
                        .child(
                            row()
                                .w_full()
                                .justify_between()
                                .center_y()
                                .child(button(i, "bl-idle", "Send", Some("⌘ ↵"), Tone::Ink, Size::Sm).w(104.0).justify_center())
                                .child(text("→").font(mono(size::XS)).color(i.muted))
                                .child(button_loading(i, "bl-busy", "Sending…", Tone::Ink, Size::Sm).w(104.0)),
                        ),
                ),
        )
        .child(spec_annot(i, "Locks width on click · Replaces Kbd hint · aria-busy true"));

    let row1 = row().w_full().items_stretch().gap(32.0).child(cell_01).child(cell_03);
    let row2 = row()
        .w_full()
        .items_stretch()
        .gap(32.0)
        .child(cell_02)
        .child(row().grow(1.0).min_w(0.0).items_stretch().gap(20.0).child(cell_04).child(cell_05).child(cell_06));

    let footer = row()
        .key("loading-board-footer")
        .w_full()
        .pt(14.0)
        .mt(12.0)
        .justify_between()
        .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
        .child(label("Easing · --ease-out cubic-bezier(0.32,0.72,0,1) · --ease-in-out cubic-bezier(0.65,0,0.35,1)", i.muted))
        .child(label("Reduced motion · pauses shimmer sweep & locks spinner to static quadrant", i.muted));

    let board = col()
        .w_full()
        .pt(28.0)
        .px(44.0)
        .pb(24.0)
        .child(header)
        .child(col().key("loading-board-grid").w_full().pt(20.0).gap(18.0).child(row1).child(row2))
        .child(footer);

    col().key("loading-board").w_full().h_full().fill(i.bg).scroll(ScrollSpec { stick_bottom: false }).child(board)
}
