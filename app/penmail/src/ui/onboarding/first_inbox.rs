//! The first inbox (canvas "Onboarding · 09 First inbox", "States · 02 First sync", "States · 01
//! Inbox zero"):
//!
//! - **First sync:** while mail is still arriving, the reading pane is the account sync queue
//!   (per-mailbox progress, messages so far, "Go to inbox").
//! - **Tour:** a three-step coach card anchored to the route bar, the list and the search field.
//! - **Inbox zero:** All Inboxes with nothing in it: the illustration, the mailbox count, today's
//!   quiet stats, the next snoozed threads and the four keys that matter. With no mailboxes yet it
//!   is the "Add a mailbox" empty state instead.

use rune::{Align, Beat, Cx, El, Shadow, Side, Span, TextHighlight, col, el, icon, rich, row, text};

use crate::icons;
use crate::keys::Command;
use crate::motion::{self, Enter};
use crate::onboarding::{self, Sync};
use crate::state::AppState;
use crate::theme::{Ink, account_hue, mono, pixel, sans, size};
use crate::ui::parts::{self, Size, Tone, account_dot, button, kbd, label};

// ───────────────────────────── first sync ─────────────────────────────

/// The reading pane while the first sync runs (`states-02`).
pub fn sync_panel(s: &AppState, i: &Ink) -> El {
    let paused = s.onboarding.backfill_paused;
    let sum = onboarding::sync_summary(s);
    let mut states: Vec<(usize, Sync)> = s.accounts.iter().enumerate().map(|(n, a)| (n, onboarding::sync_state(s, a))).collect();
    // Order matching Doop `states-02`: syncing first, then synced, then queued, then errors.
    states.sort_by_key(|(n, st)| {
        let bucket = match st {
            Sync::Syncing { .. } => 0u8,
            Sync::Synced { .. } => 1,
            Sync::Queued => 2,
            Sync::NeedsCredentials | Sync::Failed => 3,
        };
        (bucket, *n)
    });

    let right_meta = if paused {
        format!("paused · {} of {} ready", sum.ready, sum.total_accounts)
    } else if let Some(eta) = &sum.eta_label {
        format!("{eta} · {} of {} active", sum.syncing, sum.total_accounts)
    } else {
        format!("{} of {} active", sum.syncing, sum.total_accounts)
    };

    let overall = col()
        .w_full()
        .mt(24.0)
        .py(14.0)
        .px(16.0)
        .gap(10.0)
        .fill(i.subtle)
        .border(1.0, i.border)
        .child(
            row()
                .w_full()
                .center_y()
                .child(
                    text(format!("{} messages indexed", onboarding::thousands(sum.indexed)))
                        .key("sync-indexed")
                        .font(mono(size::SM))
                        .color(i.ink)
                        .grow(1.0),
                )
                .child(text(right_meta).font(mono(size::XS)).color(if paused { i.warning } else { i.muted })),
        )
        .child(if sum.server_total > 0 && sum.indexed > 0 {
            row().w_full().h(4.0).fill(i.border).child(
                el().key("sync-overall")
                    .h_full()
                    .w_frac(sum.overall_frac)
                    .fill(if paused { i.warning } else { i.accent })
                    .frame_motion(motion::spring(motion::PAGE)),
            )
        } else if paused {
            row().w_full().h(4.0).fill(i.border)
        } else {
            parts::progress_sweep(i, "sync-overall-sweep", 548.0)
        });

    let mut queue = col().key("sync-queue").w_full().mt(20.0).fill(i.bg).border(1.0, i.border).child(
        row()
            .w_full()
            .py(9.0)
            .px(14.0)
            .center_y()
            .justify_between()
            .fill(i.subtle)
            .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
            .child(label("Account sync queue", i.muted))
            .child(
                text(format!("{} ready · {} syncing · {} queued", sum.ready, sum.syncing, sum.queued)).font(mono(size::XS)).color(i.muted),
            ),
    );
    for (k, (n, st)) in states.iter().enumerate() {
        let a = &s.accounts[*n];
        let email_color = if matches!(st, Sync::Syncing { .. }) { i.emphasis } else { i.text };
        let (mid_el, count_el): (El, El) = match st {
            Sync::Synced { stored } => (
                row()
                    .w(84.0)
                    .gap(5.0)
                    .center_y()
                    .child(icon(&icons::CHECK, 12.0).color(i.success))
                    .child(text("synced").font(mono(size::XS)).color(i.success)),
                text(onboarding::thousands(*stored)).font(mono(size::XS)).color(i.muted).w(62.0).align(Align::End),
            ),
            Sync::Syncing { stored, server } => {
                let f = server.filter(|n| *n > 0).map(|n| *stored as f32 / n as f32).unwrap_or(0.0);
                let bar = if server.is_some_and(|n| n > 0) {
                    row().w(84.0).h(2.0).fill(i.border).child(
                        el().key(format!("q-bar-{k}"))
                            .h_full()
                            .w_frac(f.clamp(0.04, 1.0))
                            .fill(account_hue(a.color))
                            .frame_motion(motion::spring(motion::PAGE)),
                    )
                } else {
                    parts::progress_indeterminate(i, &format!("q-bar-ind-{k}"), 0.0, account_hue(a.color), parts::ProgressSize::Xs).w(84.0)
                };
                (bar, text(onboarding::thousands(*stored)).font(mono(size::XS)).color(i.emphasis).w(62.0).align(Align::End))
            }
            Sync::Queued => (
                text("queued").font(mono(size::XS)).color(i.muted).w(84.0),
                text("-").font(mono(size::XS)).color(i.muted).w(62.0).align(Align::End),
            ),
            Sync::NeedsCredentials | Sync::Failed => {
                let id = a.id.clone();
                (
                    row().w(84.0).justify_end().child(button(i, &format!("q-fix-{k}"), "Fix", None, Tone::Ghost, Size::Sm).on_press(
                        move |s: &mut AppState| {
                            onboarding::reconnect(s, &id);
                            s.onboarding.flow = Some(onboarding::Step::Providers);
                        },
                    )),
                    text("-").font(mono(size::XS)).color(i.muted).w(62.0).align(Align::End),
                )
            }
        };
        queue = queue.child(
            row()
                .h(36.0)
                .w_full()
                .px(14.0)
                .gap(12.0)
                .center_y()
                .border_sides([if k > 0 { 1.0 } else { 0.0 }, 0.0, 0.0, 0.0], i.border)
                .child(account_dot(a.color, 6.0))
                .child(text(a.email.clone()).font(mono(size::XS)).color(email_color).grow(1.0).min_w(0.0).truncate())
                .child(text(s.provider_name(a)).font(sans(size::XS, 400.0)).color(i.muted).w(128.0).truncate())
                .child(mid_el)
                .child(count_el)
                .enter(motion::rise(4.0), motion::PANE)
                .enter_delay(k as f32 * 0.04),
        );
    }

    let pause_lbl = if paused { "Resume backfill" } else { "Pause backfill" };
    let foot = row()
        .w_full()
        .mt(20.0)
        .gap(16.0)
        .center_y()
        .justify_between()
        .child(
            text(format!("Local index · {} · resumes automatically after sleep", sum.index_size_label))
                .font(mono(size::XS))
                .color(i.muted)
                .truncate(),
        )
        .child(
            button(i, "sync-pause-backfill", pause_lbl, None, if paused { Tone::Accent } else { Tone::Ghost }, Size::Sm)
                .on_press(onboarding::toggle_backfill_paused),
        );

    let eyebrow = if paused {
        row().gap(10.0).center_y().child(el().size(8.0, 8.0).radius(4.0).fill(i.warning)).child(label("Backfill paused", i.warning))
    } else {
        row()
            .gap(10.0)
            .center_y()
            .child(parts::spinner("sync-spin", parts::Spin::Sm, i.accent))
            .child(label("Initial sync in progress", i.accent))
    };

    let has_syncing_gmail = states
        .iter()
        .any(|(n, st)| s.accounts[*n].provider == pm_core::ProviderKind::Gmail && matches!(st, Sync::Syncing { .. } | Sync::Queued));

    let mut body = col()
        .w_full()
        .max_w(580.0)
        .child(eyebrow)
        .child(text("Your newest mail appears first").font(mono(size::XXL).tracking(-0.48)).color(i.ink).mt(14.0))
        .child(
            text("Penmail streams your latest conversations first so you can read and reply right away while older threads, folders and full-text search index in the background.")
                .font(sans(size::MD, 400.0).lh(21.0))
                .color(i.muted)
                .wrap()
                .mt(10.0),
        );
    if has_syncing_gmail {
        body = body.child(
            text("Gmail limits how fast mail can be fetched, so a large inbox can take a few minutes to finish catching up.")
                .font(sans(size::SM, 400.0).lh(19.0))
                .color(i.muted)
                .wrap()
                .mt(8.0),
        );
    }
    let body = body.child(overall).child(queue).child(foot);
    col()
        .key("sync-panel")
        .role("status")
        .label("Initial sync in progress")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .fill(i.surface)
        .items_center()
        .justify_center()
        .px(48.0)
        .py(32.0)
        .child(body.enter(motion::rise(6.0), motion::PAGE))
}

// ───────────────────────────── the tour ─────────────────────────────

/// Formats a coach paragraph with inline keycap pills and optional mono tokens.
fn coach_body(i: &Ink, parts: &[(&str, CoachToken)]) -> El {
    let mut full = String::new();
    let mut spans = Vec::new();
    let mut keys = Vec::new();
    for (part, kind) in parts {
        let start = full.len();
        full.push_str(part);
        let end = full.len();
        match kind {
            CoachToken::Plain => {}
            CoachToken::Key => {
                spans.push(Span::new(start, end).mono().size(size::XS).color(i.ink));
                keys.push(start..end);
            }
            CoachToken::Mono => {
                spans.push(Span::new(start, end).mono().size(size::XS).color(i.emphasis));
            }
        }
    }
    let mut el = rich(full, spans).font(sans(size::SM, 400.0).lh(20.0)).color(i.text).wrap().mt(8.0);
    for r in keys {
        el = el.text_highlight(TextHighlight::new(r, i.hover).color(i.ink).pad(3.0).radius(0.0));
    }
    el
}

#[derive(Clone, Copy)]
enum CoachToken {
    Plain,
    Key,
    Mono,
}

/// `coachin`: dimmed scrim with a spotlight cut-out around the active tour anchor and the coach
/// card rising in 6 pt beside/beneath it (Doop `onboarding-09-first-inbox`).
pub fn coach(s: &AppState, cx: &Cx<AppState>, i: &Ink) -> Vec<El> {
    let Some(n) = onboarding::coach_step(s) else {
        return Vec::new();
    };
    let Some(it) = s.selected_item() else {
        return Vec::new();
    };
    let km = onboarding::keymap(s);
    let key = |c: Command| onboarding::caps(&km, c).join(" ");

    let (eyebrow, title, body_el, anchor, fallback_anchor, side): (&str, &str, El, &str, Option<&str>, Side) = match n {
        0 => {
            let reply_key = key(Command::Reply);
            (
                "Route badge",
                "This tells you which mailbox it landed in",
                coach_body(
                    i,
                    &[
                        ("Every thread shows its receiving address and account dot. Press ", CoachToken::Plain),
                        (&reply_key, CoachToken::Key),
                        (" to reply and Penmail sends from ", CoachToken::Plain),
                        (&it.account_email, CoachToken::Mono),
                        (" automatically.", CoachToken::Plain),
                    ],
                ),
                "reader-route-bar",
                None,
                Side::Bottom,
            )
        }
        1 => {
            let next_k = key(Command::NextMessage);
            let prev_k = key(Command::PrevMessage);
            let arch_k = key(Command::Archive);
            let snz_k = key(Command::Snooze);
            let undo_k = key(Command::Undo);
            (
                "Triage",
                "Move through the list from the keyboard",
                coach_body(
                    i,
                    &[
                        (&next_k, CoachToken::Key),
                        (" and ", CoachToken::Plain),
                        (&prev_k, CoachToken::Key),
                        (" step through threads, ", CoachToken::Plain),
                        (&arch_k, CoachToken::Key),
                        (" archives, ", CoachToken::Plain),
                        (&snz_k, CoachToken::Key),
                        (" snoozes. ", CoachToken::Plain),
                        (&undo_k, CoachToken::Key),
                        (" undoes the last one.", CoachToken::Plain),
                    ],
                ),
                "list",
                None,
                Side::Right,
            )
        }
        _ => {
            let search_k = key(Command::FocusSearch);
            let pal_k = key(Command::OpenPalette);
            (
                "Find anything",
                "Search every mailbox at once",
                coach_body(
                    i,
                    &[
                        (&search_k, CoachToken::Key),
                        (" searches all of them on this Mac, even offline. ", CoachToken::Plain),
                        (&pal_k, CoachToken::Key),
                        (" opens the command palette for everything else.", CoachToken::Plain),
                    ],
                ),
                "search-box",
                Some("search"),
                Side::Bottom,
            )
        }
    };

    let (resolved_anchor, spot) = match cx.window_layout(anchor) {
        Some(r) if r[2] > 0.0 && r[3] > 0.0 => (anchor, Some(r)),
        _ => match fallback_anchor.and_then(|fb| cx.window_layout(fb).map(|r| (fb, r))) {
            Some((fb, r)) if r[2] > 0.0 && r[3] > 0.0 => (fb, Some(r)),
            _ => (anchor, None),
        },
    };

    let mut out = Vec::with_capacity(3);

    // Full-window scrim with a rectangular cut-out around the spotlit element (4 non-overlapping
    // strips inside one keyed container so opacity enter/exit plays cleanly without seams).
    let mut scrim_layer = el().key("coach-scrim").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0));
    if let Some([x, y, w, h]) = spot {
        let x0 = x.floor().max(0.0);
        let y0 = y.floor().max(0.0);
        let x1 = (x + w).ceil();
        let y1 = (y + h).ceil();
        let sw = (x1 - x0).max(0.0);
        let sh = (y1 - y0).max(0.0);

        if y0 > 0.0 {
            scrim_layer = scrim_layer.child(el().pin(Some(0.0), Some(0.0), Some(0.0), None).h(y0).fill(i.scrim));
        }
        scrim_layer = scrim_layer.child(el().pin(Some(0.0), Some(y1), Some(0.0), Some(0.0)).fill(i.scrim));
        if x0 > 0.0 && sh > 0.0 {
            scrim_layer = scrim_layer.child(el().pin(Some(0.0), Some(y0), None, None).w(x0).h(sh).fill(i.scrim));
        }
        if sh > 0.0 {
            scrim_layer = scrim_layer.child(el().pin(Some(x1), Some(y0), Some(0.0), None).h(sh).fill(i.scrim));
        }
        out.push(motion::scrim(scrim_layer));

        // 1 pt accent outline + 3 pt soft accent halo around the cut-out.
        out.push(el().key("coach-spotlight").pin(Some(x0), Some(y0), None, None).size(sw, sh).border(1.0, i.accent).box_shadow(Shadow {
            x: 0.0,
            y: 0.0,
            blur: 0.0,
            spread: 3.0,
            color: i.accent_soft,
            inset: false,
        }));
    } else {
        scrim_layer = scrim_layer.child(el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).fill(i.scrim));
        out.push(motion::scrim(scrim_layer));
    }

    let mut dots = row().gap(6.0).center_y();
    for k in 0..3u8 {
        dots = dots.child(
            el().h(6.0)
                .w(if k == n { 16.0 } else { 6.0 })
                .radius(3.0)
                .fill(if k == n { i.accent } else { i.border_strong })
                .frame_motion(motion::spring(motion::ROW)),
        );
    }

    let arrow = match side {
        Side::Right => el()
            .pin(Some(-5.0), Some(26.0), None, None)
            .size(10.0, 10.0)
            .fill(i.surface)
            .border_sides([0.0, 0.0, 1.0, 1.0], i.border_strong)
            .rotate(std::f32::consts::FRAC_PI_4),
        _ => el()
            .pin(Some(26.0), Some(-5.0), None, None)
            .size(10.0, 10.0)
            .fill(i.surface)
            .border_sides([1.0, 0.0, 0.0, 1.0], i.border_strong)
            .rotate(std::f32::consts::FRAC_PI_4),
    };

    let card = col()
        .key(format!("coach-{n}"))
        .role("dialog")
        .label(title)
        .w(486.0)
        .fill(i.surface)
        .border(1.0, i.border_strong)
        .shadow(16.0, 40.0, i.shadow)
        .child(arrow)
        .child(
            col()
                .w_full()
                .pt(18.0)
                .px(20.0)
                .pb(16.0)
                .child(label(format!("Quick tour · {eyebrow}"), i.accent))
                .child(text(title).font(mono(size::BASE)).color(i.ink).mt(8.0))
                .child(body_el),
        )
        .child(
            row()
                .w_full()
                .py(12.0)
                .px(20.0)
                .gap(10.0)
                .center_y()
                .fill(i.bg)
                .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
                .child(dots)
                .child(text(format!("{} of 3", n + 1)).font(mono(size::XS)).color(i.text).grow(1.0))
                .child(
                    row()
                        .gap(8.0)
                        .center_y()
                        .child(button(i, "coach-skip", "Skip tour", None, Tone::Quiet, Size::Sm).on_press(onboarding::coach_skip))
                        .child(
                            button(i, "coach-next", if n < 2 { "Next" } else { "Done" }, Some("↵"), Tone::Ink, Size::Sm)
                                .default_button()
                                .on_press(onboarding::coach_next),
                        ),
                ),
        )
        .anchored(resolved_anchor, side, Align::Start, 14.0)
        .enter(motion::rise(6.0), motion::PANE);
    out.push(card);
    out
}

// ───────────────────────────── inbox zero ─────────────────────────────

/// `nib-glow`: the accent pixel at the pen's nib breathes.
const NIB: &[Beat] = motion::NIB_GLOW;

/// The list and reader's place when All Inboxes is empty (states-01), or the first-run empty
/// state when there are no mailboxes.
pub fn zero(s: &AppState, i: &Ink) -> El {
    let rise = |e: El, n: f32| e.enter(motion::rise(6.0), 0.38).enter_delay(n * 0.09);
    let n = s.accounts.len();
    let (title, body) = if n == 0 {
        (
            "No mailboxes yet".to_owned(),
            "Add your first mailbox to bring its mail here: Microsoft 365, iCloud Mail, Fastmail, Resend Inboxes, Proton, Yahoo, Zoho, or any IMAP server. Gmail is coming soon.".to_owned(),
        )
    } else {
        let kinds = providers(s);
        (
            format!("Inbox zero across {n} mailbox{}", if n == 1 { "" } else { "es" }),
            format!("Every message across {kinds} is filed or answered."),
        )
    };
    let mut body_col = col()
        .grow(1.0)
        .w_full()
        .min_h(0.0)
        .items_center()
        .justify_center()
        .px(48.0)
        .child(rise(illustration(i), 0.0))
        .child(rise(text(title).font(mono(size::XXL).tracking(-0.48)).color(i.ink).mt(28.0), 1.0))
        .child(rise(text(body).font(sans(size::MD, 400.0).lh(21.0)).color(i.muted).max_w(480.0).wrap().align(Align::Center).mt(10.0), 2.0));
    if n == 0 {
        body_col = body_col.child(rise(
            button(i, "empty-add", "Add a mailbox", Some("⌘⇧N"), Tone::Ink, Size::Md).mt(24.0).on_press(AppState::open_add_account),
            3.0,
        ));
    } else {
        if let Some(bar) = stats(s, i) {
            body_col = body_col.child(rise(bar.mt(24.0), 3.0));
        }
        if !s.onboarding.zero.next.is_empty() {
            body_col = body_col.child(rise(next_up(s, i).mt(32.0), 4.0));
        }
    }
    let km = onboarding::keymap(s);
    let mut hints = row().gap(28.0).center_y().mt(32.0);
    for (cmd, what) in [
        (Command::Compose, "New message"),
        (Command::FocusSearch, "Search archive"),
        (Command::GoSnoozed, "Snoozed"),
        (Command::OpenPalette, "Command palette"),
    ] {
        let caps = if cmd == Command::OpenPalette { vec!["⌘ K".to_owned()] } else { onboarding::caps(&km, cmd) };
        let mut k = row().gap(3.0);
        for cap in caps {
            k = k.child(kbd(i, &cap));
        }
        hints = hints.child(row().gap(8.0).center_y().child(k).child(text(what).font(sans(size::XS, 400.0)).color(i.muted)));
    }
    body_col = body_col.child(rise(hints, 5.0));

    let mut outer =
        col().key(format!("zero-{}", n.min(1))).grow(1.0).min_w(0.0).h_full().fill(i.surface).border_sides([0.0, 0.0, 0.0, 1.0], i.border);
    if n > 0 {
        let mut dots = row().gap(7.0).center_y();
        for a in &s.accounts {
            dots = dots.child(account_dot(a.color, 6.0));
        }
        let header =
            row()
                .key("zero-header")
                .w_full()
                .py(12.0)
                .px(16.0)
                .gap(20.0)
                .center_y()
                .fill(i.surface)
                .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                .child(
                    row().gap(12.0).center_y().child(text("All Inboxes").font(mono(size::XL).tracking(-0.4)).color(i.ink)).child(
                        text(format!("0 unread · {n} account{}", if n == 1 { "" } else { "s" })).font(mono(size::XS)).color(i.muted),
                    ),
                )
                .child(
                    row()
                        .gap(6.0)
                        .center_y()
                        .child(parts::chip(i, "All", None, false, true))
                        .child(parts::chip(i, "Unread", None, false, false))
                        .child(parts::chip(i, "Needs reply", None, false, false))
                        .child(parts::chip(i, "Attachments", None, false, false)),
                )
                .child(el().grow(1.0))
                .child(row().gap(10.0).center_y().child(label("Mailboxes", i.muted)).child(dots));
        outer = outer.child(header);
    }
    outer.child(body_col)
}

fn providers(s: &AppState) -> String {
    let mut names: Vec<&str> = Vec::new();
    for a in &s.accounts {
        let n = s.provider_name(a);
        if !names.contains(&n) {
            names.push(n);
        }
    }
    match names.as_slice() {
        [] => "your mailboxes".into(),
        [one] => (*one).into(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// The envelope stack and pen (states-01), drawn from the frame's SVG with the theme's colours,
/// with the pixel numeral watermark and the breathing nib.
fn illustration(i: &Ink) -> El {
    col().w(280.0).h(144.0).center().child(
        el().size(260.0, 140.0)
            .clip_soft(0.0)
            // The drawing is 260×140 inside a square 260 pt icon box, centred: lift it 60 pt.
            .child(rune::icon(art(i), 260.0).pin(Some(0.0), Some(-60.0), None, None))
            .child(motion::once_if_active(
                el().key("inbox-zero-nib").pin(Some(169.0), Some(113.0), None, None).size(3.0, 3.0).fill(i.accent),
                NIB,
            ))
            .child(
                text("00")
                    .font(pixel(size::XL4))
                    .color(if i.is_dark() { i.border_strong } else { i.muted })
                    .opacity(if i.is_dark() { 0.72 } else { 0.45 })
                    .pin(None, Some(4.0), Some(16.0), None),
            ),
    )
}

/// The drawing in `i`'s colours. Rune icons are static, so each palette's is built once and kept.
fn art(i: &Ink) -> &'static rune::Icon {
    use std::sync::Mutex;
    static CACHE: Mutex<Vec<(String, &'static rune::Icon)>> = Mutex::new(Vec::new());
    let hex = |c: rune::Color| c.hex()[..7].to_owned();
    let (b, bs, bg, su, sf, em, ink) =
        (hex(i.border), hex(i.border_strong), hex(i.bg), hex(i.subtle), hex(i.surface), hex(i.emphasis), hex(i.ink));
    let id = format!("{b}{bs}{bg}{su}{sf}{em}{ink}");
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, icon)) = cache.iter().find(|(k, _)| *k == id) {
        return icon;
    }
    let svg = format!(
        r##"<svg viewBox="0 -60 260 260" fill="none"><g stroke="{b}" stroke-width="1"><path d="M4 12h8M8 8v8M248 12h8M252 8v8M4 128h8M8 124v8M248 128h8M252 124v8"/></g><line x1="24" y1="116" x2="236" y2="116" stroke="{b}"/><rect x="46" y="46" width="120" height="70" fill="{bg}" stroke="{b}" stroke-width="1.25"/><rect x="38" y="38" width="120" height="70" fill="{su}" stroke="{bs}" stroke-width="1.25"/><rect x="30" y="30" width="120" height="70" fill="{sf}" stroke="{em}" stroke-width="1.25"/><polyline points="30,30 90,70 150,30" stroke="{em}" stroke-width="1.25"/><line x1="30" y1="100" x2="74" y2="62" stroke="{b}"/><line x1="150" y1="100" x2="106" y2="62" stroke="{b}"/><g transform="translate(184 105) rotate(-35)"><rect x="0" y="-4.5" width="56" height="9" fill="{su}" stroke="{ink}" stroke-width="1.25"/><line x1="38" y1="-4.5" x2="38" y2="4.5" stroke="{bs}"/><line x1="42" y1="-4.5" x2="42" y2="4.5" stroke="{bs}"/><path d="M40 -7.5H54V-4.5" stroke="{em}" stroke-width="1.25"/><polygon points="0,-4.5 -14,0 0,4.5" fill="{sf}" stroke="{ink}" stroke-width="1.25"/><line x1="-12" y1="0" x2="-4" y2="0" stroke="{em}"/></g></svg>"##
    );
    let name: &'static str = Box::leak(format!("pm-inbox-zero-{}", cache.len()).into_boxed_str());
    let icon: &'static rune::Icon = Box::leak(Box::new(rune::Icon::svg(name, Box::leak(svg.into_boxed_str()))));
    cache.push((id, icon));
    icon
}

fn stats(s: &AppState, i: &Ink) -> Option<El> {
    let z = &s.onboarding.zero;
    let archived = z.archived_today.filter(|&n| n > 0);
    let has_snoozed = z.snoozed > 0;
    let avg_reply = z.avg_reply_secs.filter(|&secs| secs > 0);
    if archived.is_none() && !has_snoozed && avg_reply.is_none() {
        return None;
    }
    let num = |v: String| text(v).font(mono(size::XS)).color(i.ink);
    let t = |v: &str| text(v.to_owned()).font(mono(size::XS)).color(i.muted);

    let mut bar = row()
        .key("zero-stats")
        .py(10.0)
        .px(16.0)
        .gap(14.0)
        .center_y()
        .fill(i.subtle)
        .border(1.0, i.border)
        .child(parts::dot(i.success, None));

    let has_left = archived.is_some() || has_snoozed;
    if has_left {
        let mut left = row().gap(5.0).center_y();
        if let Some(n) = archived {
            left = left.child(num(onboarding::thousands(n))).child(t("archived today"));
        }
        if archived.is_some() && has_snoozed {
            left = left.child(t("·"));
        }
        if has_snoozed {
            let phrase = z
                .next
                .first()
                .and_then(|u| onboarding::snoozed_until_phrase(u.until, s.now_secs(), s.snooze_offset()))
                .map(|p| format!("snoozed {p}"))
                .unwrap_or_else(|| "snoozed".into());
            left = left.child(num(z.snoozed.to_string())).child(t(&phrase));
        }
        bar = bar.child(left);
    }

    if let Some(secs) = avg_reply {
        if has_left {
            bar = bar.child(el().w(1.0).h(14.0).fill(i.border));
        }
        bar = bar.child(row().gap(6.0).center_y().child(t("avg reply")).child(num(onboarding::format_reply_duration(secs))));
    }

    Some(bar)
}

fn next_up(s: &AppState, i: &Ink) -> El {
    let z = &s.onboarding.zero;
    let now = s.now_secs();
    let header_title = z
        .next
        .first()
        .and_then(|u| onboarding::snoozed_until_phrase(u.until, now, s.snooze_offset()))
        .map(|p| format!("Next up · Snoozed {p}"))
        .unwrap_or_else(|| "Next up · Snoozed".into());
    let mut card = col().key("zero-next").w(540.0).fill(i.bg).border(1.0, i.border).child(
        row()
            .w_full()
            .py(10.0)
            .px(14.0)
            .justify_between()
            .fill(i.subtle)
            .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
            .child(label(header_title, i.muted))
            .child(text(format!("{} thread{}", z.snoozed, if z.snoozed == 1 { "" } else { "s" })).font(mono(size::XS)).color(i.muted)),
    );
    for (k, u) in z.next.iter().enumerate() {
        let when = crate::snooze::until_label(u.until, now, s.snooze_offset());
        card = card.child(
            row()
                .w_full()
                .h(40.0)
                .px(14.0)
                .gap(12.0)
                .center_y()
                .border_sides([if k > 0 { 1.0 } else { 0.0 }, 0.0, 0.0, 0.0], i.border)
                .child(account_dot(u.color, 6.0))
                .child(text(u.from.clone()).font(sans(size::SM, 400.0)).color(i.emphasis).w(110.0).truncate())
                .child(text(u.subject.clone()).font(sans(size::SM, 400.0)).color(i.muted).grow(1.0).truncate())
                .child(text(when).font(mono(size::XS)).color(i.muted)),
        );
    }
    card.on_press(|s: &mut AppState| s.set_folder(crate::state::Folder::Snoozed))
}
