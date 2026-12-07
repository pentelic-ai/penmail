//! "Onboarding · 08 Shortcuts tour": six keys, each with a tiny live demo. Pressing the key (or
//! clicking the card) plays it: J/K move the highlight (`stepdown`, `stepup`), E archives the row
//! (`archivego`), R types a reply, C lifts a new message (`composelift`), ⌘K opens a palette
//! (`cmdpop`). Keys follow the preset chosen on the personalize step.

use rune::{Beat, El, col, el, icon, row, text};

use super::{back_button, footer, stagger};
use crate::icons;
use crate::keys::Command;
use crate::motion::{self, Enter};
use crate::onboarding::{self, Step, TOUR};
use crate::state::AppState;
use crate::theme::{Ink, account_hue, mono, sans, size};
use crate::ui::parts::{self, Size, Tone, button, kbd, label};

/// `stepdown` / `stepup`: the highlight travels one row, 420 ms on `--ease-out`.
const STEP_DOWN: &[Beat] = &[Beat::new(0.0).translate(0.0, -34.0), Beat::new(0.42).translate(0.0, 0.0).easing(motion::EASE_OUT)];
const STEP_UP: &[Beat] = &[Beat::new(0.0).translate(0.0, 34.0), Beat::new(0.42).translate(0.0, 0.0).easing(motion::EASE_OUT)];
/// `archivego`: the archived row slides out right and fades.
const ARCHIVE_GO: &[Beat] = &[Beat::new(0.0), Beat::new(0.42).translate(40.0, 0.0).opacity(0.35).easing(motion::EASE_OUT)];
/// `composelift` / `cmdpop`: rises in from 6 pt at .98.
const LIFT: &[Beat] = &[Beat::new(0.0).translate(0.0, 6.0).scale(0.98).opacity(0.0), Beat::new(0.32).easing(motion::EASE_OUT)];

pub(super) fn view(s: &AppState, i: &Ink) -> (El, El) {
    let km = onboarding::keymap(s);
    let mut grid = col().w_full().gap(12.0).mt(28.0);
    for (r, cmds) in TOUR.chunks(3).enumerate() {
        let mut line = row().w_full().gap(12.0);
        for (c, cmd) in cmds.iter().enumerate() {
            let n = r * 3 + c;
            line = line.child(stagger(card(s, i, n, *cmd, onboarding::caps(&km, *cmd)), n, 0.05));
        }
        grid = grid.child(line);
    }
    let open = button(i, "onb-open", "Open Penmail", Some("↵"), Tone::Ink, Size::Lg)
        .default_button()
        .on_press(|s: &mut AppState| onboarding::go(s, Step::FirstInbox));
    let n = s.accounts.len();
    let tried = s.onboarding.tried.len();
    let note = format!(
        "{} · {tried} of 6 tried · press ? any time for all shortcuts",
        if n == 0 { "no mailboxes yet".to_owned() } else { format!("{n} mailbox{} ready", if n == 1 { "" } else { "es" }) }
    );
    let scheme = row()
        .py(6.0)
        .px(10.0)
        .gap(8.0)
        .center_y()
        .border(1.0, i.border)
        .child(icon(&icons::KEYBOARD, 14.0).color(i.accent))
        .child(text(format!("{} scheme active", s.onboarding.preset.name())).font(mono(size::XS)).color(i.emphasis));
    let body = col()
        .w_full()
        .max_w(920.0)
        .child(label("Step 06 · Keyboard primer", i.muted).mb(10.0))
        .child(text("Learn 6 keys, save an hour a day").font(mono(size::XXXL).tracking(-0.64).lh(38.0)).color(i.ink))
        .child(
            row()
                .w_full()
                .mt(8.0)
                .center_y()
                .child(
                    text("Everything in Penmail works without the trackpad. Press any key below to try it.")
                        .font(sans(size::BASE, 400.0))
                        .color(i.muted)
                        .grow(1.0),
                )
                .child(scheme),
        )
        .child(grid)
        .child(footer(i, Some(back_button(i)), &note, open));
    let keys: Vec<String> = TOUR.iter().map(|c| onboarding::caps(&km, *c).join("")).collect();
    (body, parts::status_plain(i, "Shortcuts work when no text field has focus", &format!("{} · ↵ open Penmail", keys.join(" "))))
}

fn card(s: &AppState, i: &Ink, n: usize, cmd: Command, caps: Vec<String>) -> El {
    let (title, sub) = match cmd {
        Command::NextMessage => ("Next thread", "Move down the list"),
        Command::PrevMessage => ("Previous thread", "Move up the list"),
        Command::Archive => ("Archive", "Clear the thread out of the inbox"),
        Command::Reply => ("Quick reply", "Reply from the address it landed in"),
        Command::Compose => ("Compose", "Start a new message anywhere"),
        _ => ("Command palette", "Jump to any mailbox or action"),
    };
    let last = s.onboarding.last.filter(|(c, _)| *c == cmd).map(|(_, k)| k);
    let active = last.is_some();
    let tried = s.onboarding.tried.contains(&cmd);
    let mut cap = row()
        .h(40.0)
        .min_w(40.0)
        .px(10.0)
        .gap(4.0)
        .center()
        .fill(if active { i.accent_soft } else { i.hover })
        .border_sides([1.0, 1.0, 2.0, 1.0], if active { i.accent } else { i.border_strong });
    for c in &caps {
        cap = cap.child(text(c.clone()).font(mono(size::MD)).color(i.ink));
    }
    // The demo replays each time its key is pressed: keyed by the press count.
    let demo_key = format!("demo-{n}-{}", last.unwrap_or(0));
    col()
        .key(format!("tour-{n}"))
        .role("button")
        .label(format!("{title}, {}", caps.join(" ")))
        .focusable(true)
        .grow(1.0)
        .min_w(0.0)
        .padding(20.0)
        .gap(16.0)
        .fill(if active { i.accent_soft } else { i.surface })
        .hover_fill(if active { i.accent_soft } else { i.subtle })
        .border(1.0, if active { i.accent } else { i.border })
        .on_press(move |s: &mut AppState| onboarding::tried(s, cmd))
        .child(
            row()
                .w_full()
                .gap(14.0)
                .center_y()
                .child(cap)
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(4.0)
                        .child(text(title).font(mono(size::MD)).color(i.ink))
                        .child(text(sub).font(sans(size::SM, 400.0)).color(i.muted).truncate()),
                )
                .child(if tried { icon(&icons::CHECK, 14.0).color(i.success) } else { el() }),
        )
        .child(demo(i, cmd, demo_key, last.is_some()))
}

fn mini_row(i: &Ink, from: &str, right: El, hue: u8, on: bool) -> El {
    row()
        .w_full()
        .h(34.0)
        .px(12.0)
        .gap(8.0)
        .center_y()
        .fill(if on { i.accent_soft } else { rune::Color::TRANSPARENT })
        .border_sides([0.0, 0.0, 0.0, 2.0], if on { i.accent } else { account_hue(hue) })
        .child(
            text(from.to_owned())
                .font(sans(size::SM, if on { 500.0 } else { 400.0 }))
                .color(if on { i.ink } else { i.text })
                .grow(1.0)
                .truncate(),
        )
        .child(right)
}

fn demo(i: &Ink, cmd: Command, key: String, play: bool) -> El {
    let t = |s: &str| text(s.to_owned()).font(mono(size::XS)).color(i.muted);
    let accent = |s: &str| text(s.to_owned()).font(mono(size::XS)).color(i.accent);
    let frame = || col().w_full().h(70.0).fill(i.bg).border(1.0, i.border).clip_soft(0.0);
    let run = |e: El, beats: &'static [Beat]| if play { motion::once(e.key(key.clone()), beats) } else { e };
    match cmd {
        Command::NextMessage => frame().child(mini_row(i, "Mira Santos", t("9:41"), 3, false)).child(run(
            mini_row(
                i,
                "Stripe",
                row().gap(4.0).center_y().child(icon(&icons::ARROW_DOWN, 12.0).color(i.accent)).child(accent("next")),
                1,
                true,
            ),
            STEP_DOWN,
        )),
        Command::PrevMessage => frame()
            .child(run(
                mini_row(
                    i,
                    "Jordan Lee",
                    row().gap(4.0).center_y().child(icon(&icons::ARROW_UP, 12.0).color(i.accent)).child(accent("prev")),
                    0,
                    true,
                ),
                STEP_UP,
            ))
            .child(mini_row(i, "Deploy bot", t("8:02"), 5, false)),
        Command::Archive => frame()
            .child(run(
                row()
                    .w_full()
                    .h(34.0)
                    .px(12.0)
                    .gap(8.0)
                    .center_y()
                    .border_sides([0.0, 0.0, 0.0, 2.0], account_hue(1))
                    .child(icon(&icons::ARCHIVE, 12.0).color(i.icon))
                    .child(text("Stripe · Payout sent").font(sans(size::SM, 400.0)).color(i.muted).grow(1.0))
                    .child(accent("archived")),
                ARCHIVE_GO,
            ))
            .child(mini_row(i, "Resend · Domain verified", t("7:30"), 4, true)),
        Command::Reply => frame().padding(10.0).gap(6.0).child(
            col()
                .w_full()
                .gap(6.0)
                .child(
                    row()
                        .gap(6.0)
                        .center_y()
                        .child(t("From"))
                        .child(parts::account_dot(3, 6.0))
                        .child(text("support@fernhill.example").font(mono(size::XS)).color(i.emphasis)),
                )
                .child(run(text("I've restarted the export job.").font(sans(size::SM, 400.0)).color(i.ink), LIFT)),
        ),
        Command::Compose => frame().padding(10.0).gap(6.0).child(run(
            col()
                .w_full()
                .gap(6.0)
                .child(
                    row()
                        .w_full()
                        .gap(6.0)
                        .center_y()
                        .child(text("New message").font(sans(size::SM, 500.0)).color(i.ink).grow(1.0))
                        .child(parts::account_dot(1, 6.0))
                        .child(t("billing@northwind.example")),
                )
                .child(
                    row().gap(8.0).child(t("To")).child(text("jordan@brightwater.example").font(sans(size::SM, 400.0)).color(i.emphasis)),
                ),
            LIFT,
        )),
        _ => frame().padding(10.0).gap(4.0).child(run(
            col()
                .w_full()
                .border(1.0, i.border_strong)
                .child(
                    row()
                        .h(26.0)
                        .px(8.0)
                        .gap(6.0)
                        .center_y()
                        .child(icon(&icons::SEARCH, 12.0).color(i.muted))
                        .child(text("snooze").font(sans(size::SM, 400.0)).color(i.ink)),
                )
                .child(
                    row()
                        .h(26.0)
                        .px(8.0)
                        .center_y()
                        .fill(i.accent_soft)
                        .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
                        .child(text("Snooze until tomorrow 9:00").font(sans(size::SM, 400.0)).color(i.ink).grow(1.0))
                        .child(kbd(i, "↵")),
                ),
            LIFT,
        )),
    }
    .enter(motion::rise(2.0), motion::ROW)
}
