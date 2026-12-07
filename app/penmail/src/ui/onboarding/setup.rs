//! "Onboarding · 06 Accounts added": every mailbox on this Mac with its first sync (messages
//! fetched, a bar while it runs, a fix-it when it needs a password), "Add another mailbox" with
//! the plan's count ("1 of 3 on Free"), and the reply-routing explainer.
//!
//! Motion: rows stagger in (`rowin`), bars spring to each new fraction on `--dur-page`
//! (`sync-bar-*`), the synced check pops on `--ease-pop`, the route arrow hops (`routehop`).

use rune::{Beat, El, col, el, icon, row, text};

use super::{back_button, footer, heading, stagger};
use crate::icons;
use crate::motion::{self, Enter};
use crate::onboarding::{self, Step, Sync};
use crate::state::AppState;
use crate::theme::{Ink, mono, sans, size};
use crate::ui::parts::{self, ProviderBadgeSize, Size, Tone, account_dot, button, kbd, label, provider_badge};

/// `routehop`: the routing arrow nudges right and back.
const ROUTE_HOP: &[Beat] = &[
    Beat::new(0.0),
    Beat::new(1.2).translate(3.0, 0.0).easing(motion::EASE_IN_OUT),
    Beat::new(2.4).translate(0.0, 0.0).easing(motion::EASE_IN_OUT),
];

pub(super) fn view(s: &AppState, i: &Ink) -> (El, El) {
    let states: Vec<Sync> = s.accounts.iter().map(|a| onboarding::sync_state(s, a)).collect();
    let synced = states.iter().filter(|x| matches!(x, Sync::Synced { .. })).count();
    let syncing = states.iter().filter(|x| matches!(x, Sync::Syncing { .. } | Sync::Queued)).count();
    let attention = states.iter().filter(|x| matches!(x, Sync::NeedsCredentials | Sync::Failed)).count();
    let n = s.accounts.len();
    let mut summary = row().gap(8.0).center_y();
    let mut sep = false;
    for (count, word, c) in [(synced, "synced", i.success), (syncing, "syncing", i.accent), (attention, "attention", i.warning)] {
        if count == 0 {
            continue;
        }
        if sep {
            summary = summary.child(text("·").font(mono(size::XS)).color(i.icon));
        }
        sep = true;
        summary = summary.child(text(format!("{count} {word}")).font(mono(size::XS)).color(c));
    }
    let mut list = col().key("accounts-list").mt(16.0).w_full().fill(i.surface).border(1.0, i.border);
    for (k, (a, st)) in s.accounts.iter().zip(&states).enumerate() {
        list = list.child(stagger(account_row(s, i, k, a, *st), k, 0.05));
    }
    let more = onboarding::plan_line(s);
    let add = row()
        .key("add-another")
        .role("button")
        .label("Add another mailbox")
        .focusable(true)
        .h(44.0)
        .w_full()
        .px(16.0)
        .gap(12.0)
        .center_y()
        .hover_fill(i.hover)
        .on_press(onboarding::add_another)
        .child(el().w(8.0))
        .child(row().size(20.0, 20.0).center().border(1.0, i.border_strong).child(icon(&icons::PLUS, 12.0).color(i.muted)))
        .child(text("Add another mailbox").font(sans(size::SM, 400.0)).color(i.emphasis).grow(1.0))
        .child(text(more).font(mono(size::XS)).color(i.muted))
        .child(kbd(i, "A"));
    list = list.child(add.border_sides([if n > 0 { 1.0 } else { 0.0 }, 0.0, 0.0, 0.0], i.border));
    let cont = button(i, "onb-continue", "Continue", Some("↵"), Tone::Ink, Size::Md)
        .default_button()
        .on_press(|s: &mut AppState| onboarding::go(s, Step::Personalize));
    let note = format!("{} messages on this Mac so far", onboarding::thousands(s.onboarding.indexed));
    let body = col()
        .w_full()
        .max_w(820.0)
        .child(
            row()
                .w_full()
                .items_end()
                .child(
                    heading(
                        i,
                        "Step 04 · Sync overview",
                        "You're all set up",
                        &format!(
                            "{n} mailbox{} on this Mac. The first sync runs in the background, newest mail first.",
                            if n == 1 { "" } else { "es" }
                        ),
                    )
                    .grow(1.0),
                )
                .child(summary),
        )
        .child(converge_rail(s, i).mt(16.0))
        .child(list)
        .child(routing(s, i).mt(16.0))
        .child(footer(i, Some(back_button(i)), &note, cont));
    (
        body,
        parts::status_plain(i, "Local encrypted index · Passwords and tokens in macOS Keychain", "A add account · ↵ continue · esc back"),
    )
}

fn account_row(s: &AppState, i: &Ink, k: usize, a: &pm_core::Account, st: Sync) -> El {
    let right: El = match st {
        Sync::Synced { stored } => row()
            .gap(8.0)
            .center_y()
            // `prov-ring-draw` + `prov-check-pop`: the ring draws on and the tick pops 1.12×.
            .child(motion::verified_badge(14.0, i.success, k as u64).key(format!("ok-{k}")))
            .child(text(format!("{} messages", onboarding::thousands(stored))).font(mono(size::XS)).color(i.muted)),
        Sync::Syncing { stored, server } => {
            let frac = server.filter(|n| *n > 0).map(|n| stored as f32 / n as f32).unwrap_or(0.0);
            let bar = row().w(88.0).h(2.0).fill(i.border).child(
                el().key(format!("sync-bar-{k}"))
                    .h_full()
                    .w_frac(frac.clamp(0.02, 1.0))
                    .fill(i.accent)
                    .frame_motion(motion::spring(motion::PAGE)),
            );
            let bar = if server.is_none() { parts::progress_sweep(i, &format!("sync-sweep-{k}"), 88.0) } else { bar };
            let count = match server {
                Some(n) => format!("{} / {}", onboarding::thousands(stored), onboarding::thousands(n)),
                None => "fetching".into(),
            };
            row().gap(12.0).center_y().child(bar).child(text(count).font(mono(size::XS)).color(i.accent))
        }
        Sync::Queued => row()
            .gap(8.0)
            .center_y()
            .child(parts::spinner(&format!("q-{k}"), parts::Spin::Sm, i.muted))
            .child(text("queued").font(mono(size::XS)).color(i.muted)),
        Sync::NeedsCredentials | Sync::Failed => {
            let id = a.id.clone();
            let msg = if st == Sync::Failed { "Couldn't sync" } else { "Needs approval on this Mac" };
            row()
                .gap(10.0)
                .center_y()
                .child(icon(&icons::ALERT, 14.0).color(i.warning))
                .child(text(msg).font(mono(size::XS)).color(i.warning))
                .child(
                    button(i, &format!("fix-{k}"), "Fix", None, Tone::Ghost, Size::Sm)
                        .on_press(move |s: &mut AppState| onboarding::reconnect(s, &id)),
                )
        }
    };
    let prov = match s.provider_choice(a) {
        crate::state::ProviderChoice::OtherImap => "IMAP / SMTP",
        _ => s.provider_name(a),
    };
    row()
        .key(format!("account-row-{k}"))
        .h(48.0)
        .w_full()
        .px(16.0)
        .gap(12.0)
        .center_y()
        .border_sides([if k > 0 { 1.0 } else { 0.0 }, 0.0, 0.0, 0.0], i.border)
        .child(account_dot(a.color, 8.0))
        .child(provider_badge(i, s.provider_choice(a), ProviderBadgeSize::Sm))
        .child(text(a.email.clone()).font(mono(size::SM)).color(i.ink))
        .child(text(prov).font(sans(size::SM, 400.0)).color(i.muted).grow(1.0).truncate())
        .child(right)
}

/// "8 mailbox hues -> single horizontal axis" (motion-06 `conv-*`): every mailbox's dot starts on
/// its own rail, off a hairline axis, and settles onto it with a 35 ms wave as the screen
/// arrives; in the settled state every mailbox dot rests on the line at full opacity.
fn converge_rail(s: &AppState, i: &Ink) -> El {
    let mut dots = row().gap(34.0).center_y();
    for (k, a) in s.accounts.iter().enumerate() {
        dots = dots.child(
            col().key(format!("conv-{k}")).size(14.0, 44.0).center().child(
                parts::account_dot(a.color, 10.0)
                    .key(format!("conv-dot-{k}"))
                    .enter(motion::converge_enter(k), motion::HERO)
                    .enter_delay(k as f32 * 0.035),
            ),
        );
    }
    row()
        .key("converge-rail")
        .w_full()
        .h(44.0)
        .center()
        .child(el().pin(Some(0.0), Some(21.5), Some(0.0), None).h(1.0).fill(i.border))
        .child(dots)
}

/// "Automatic reply routing": received at → reply as, with the newest mailbox.
fn routing(s: &AppState, i: &Ink) -> El {
    let (addr, hue) = s.accounts.first().map(|a| (a.email.clone(), a.color)).unwrap_or_else(|| ("support@fernhill.example".into(), 3));
    let end = |l: &str| {
        col()
            .gap(6.0)
            .child(text(l.to_owned()).font(mono(size::XS)).color(i.muted))
            .child(row().gap(8.0).center_y().child(account_dot(hue, 6.0)).child(text(addr.clone()).font(mono(size::XS)).color(i.ink)))
    };
    row()
        .w_full()
        .padding(20.0)
        .gap(24.0)
        .center_y()
        .fill(i.surface)
        .border(1.0, i.border)
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(6.0)
                .child(label("Automatic reply routing", i.muted))
                .child(text("Replies go out from the address the mail was sent to.").font(sans(size::MD, 500.0)).color(i.ink).wrap())
                .child(
                    text("Never switch accounts by hand. Change it any time in the composer.")
                        .font(sans(size::SM, 400.0))
                        .color(i.muted)
                        .wrap(),
                ),
        )
        .child(
            row()
                .py(12.0)
                .px(16.0)
                .gap(16.0)
                .center_y()
                .fill(i.bg)
                .border(1.0, i.border)
                .child(end("received at"))
                .child(motion::looped(icon(&icons::ARROW_RIGHT, 14.0).color(i.accent), ROUTE_HOP))
                .child(end("reply as")),
        )
}
