//! "Onboarding · 02 Providers" and the provider forms (03–05), reusing the add-mailbox sheet's
//! tiles and forms (`ui::add_account`). On a new Mac whose synced setup already lists mailboxes,
//! this step is "Reconnect your mailboxes": one row per mailbox, each re-approved once (passwords
//! and tokens never sync).

use rune::{El, col, row, text};

use super::{back_button, footer, heading, stagger};
use crate::onboarding;
use crate::state::{AppState, ProviderChoice};
use crate::theme::{Ink, mono, sans, size};
use crate::ui::add_account;
use crate::ui::parts::{self, ProviderBadgeSize, Size, Tone, account_dot, button, kbd, label, provider_badge};

pub(super) fn view(s: &AppState, i: &Ink) -> (El, El) {
    if s.add.form {
        let status = match s.add.choice {
            ProviderChoice::Microsoft => "Microsoft sign-in token stored in macOS Keychain · Direct to Microsoft Graph",
            ProviderChoice::Gmail => "Google sign-in token stored in macOS Keychain · Direct to Gmail API",
            ProviderChoice::Resend => "API key stored in macOS Keychain · Direct to api.resend.com",
            ProviderChoice::Proton => "Bridge password stored in macOS Keychain · Local Proton Bridge (127.0.0.1)",
            _ => "App password stored in macOS Keychain · Direct IMAP/SMTP",
        };
        let hint = if matches!(s.add.choice, ProviderChoice::Microsoft | ProviderChoice::Gmail) && s.add.busy {
            "esc cancel"
        } else {
            "↵ connect · esc back"
        };
        return (add_account::form(s, i), parts::status_plain(i, status, hint));
    }
    if !onboarding::to_reconnect(s).is_empty() && !s.onboarding.picker {
        return (reconnect(s, i), parts::status_plain(i, "Credentials never sync · Each mailbox is approved once per Mac", "esc back"));
    }
    (
        picker(s, i),
        parts::status_plain(
            i,
            "Direct connections only · Passwords and tokens stay in macOS Keychain",
            "1-8 select · ↵ continue · esc back",
        ),
    )
}

fn picker(s: &AppState, i: &Ink) -> El {
    let p = ProviderChoice::ALL;
    let first = s.accounts.is_empty();
    let grid = col()
        .mt(24.0)
        .w_full()
        .gap(12.0)
        .child(
            row()
                .w_full()
                .gap(12.0)
                .child(stagger(add_account::tile(s, i, 0, p[0]), 0, 0.035))
                .child(stagger(add_account::tile(s, i, 1, p[1]), 1, 0.035))
                .child(stagger(add_account::tile(s, i, 2, p[2]), 2, 0.035)),
        )
        .child(
            row()
                .w_full()
                .gap(12.0)
                .child(stagger(add_account::tile(s, i, 3, p[3]), 3, 0.035))
                .child(stagger(add_account::tile(s, i, 4, p[4]), 4, 0.035))
                .child(stagger(add_account::tile(s, i, 5, p[5]), 5, 0.035)),
        )
        .child(
            row()
                .w_full()
                .gap(12.0)
                .child(stagger(add_account::tile(s, i, 6, p[6]), 6, 0.035))
                .child(stagger(add_account::tile(s, i, 7, p[7]), 7, 0.035))
                .child(stagger(add_account::tile(s, i, 8, p[8]), 8, 0.035)),
        );
    let cont = button(i, "continue", &format!("Continue with {}", add_account::short_name(s.add.choice)), Some("↵"), Tone::Ink, Size::Md)
        .default_button()
        .on_press(add_account::proceed);
    let hint = row()
        .gap(6.0)
        .center_y()
        .child(kbd(i, "1"))
        .child(text("-").font(mono(size::XS)).color(i.muted))
        .child(kbd(i, "8"))
        .child(text("quick pick").font(mono(size::XS)).color(i.muted));
    col()
        .w_full()
        .max_w(912.0)
        .child(
            row()
                .w_full()
                .items_end()
                .gap(24.0)
                .child(
                    heading(
                        i,
                        &format!("Step 02 · Provider · Mailbox {}", mailbox_line(s)),
                        if first { "Add your first mailbox" } else { "Add another mailbox" },
                        "Connect one now and add the rest right after. Every account syncs directly from your Mac.",
                    )
                    .grow(1.0),
                )
                .child(hint),
        )
        .child(grid)
        .child(add_account::shared_mailbox_entry(s, i).mt(10.0))
        .child(add_account::gmail_note(i).mt(10.0))
        .child(footer(i, Some(back_button(i)), &format!("Selected · {}", s.add.choice.name()), cont))
}

fn reconnect(s: &AppState, i: &Ink) -> El {
    let waiting = onboarding::to_reconnect(s);
    let mut list = col().key("reconnect-list").mt(28.0).w_full().fill(i.surface).border(1.0, i.border);
    for (n, a) in waiting.iter().enumerate() {
        let id = a.id.clone();
        let choice = s.provider_choice(a);
        let go = button(i, &format!("reconnect-{n}"), onboarding::reconnect_label(a), None, Tone::Ghost, Size::Sm);
        let go = if choice.available() {
            go.on_press(move |s: &mut AppState| onboarding::reconnect(s, &id))
        } else {
            crate::ui::tooltip::disabled(go, "Gmail support is coming soon")
        };
        list = list.child(stagger(
            row()
                .key(format!("reconnect-row-{n}"))
                .h(56.0)
                .w_full()
                .px(16.0)
                .gap(12.0)
                .center_y()
                .border_sides([0.0, 0.0, if n + 1 < waiting.len() { 1.0 } else { 0.0 }, 0.0], i.border)
                .child(account_dot(a.color, 8.0))
                .child(provider_badge(i, choice, ProviderBadgeSize::Md))
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(text(a.email.clone()).font(mono(size::SM)).color(i.ink).truncate())
                        .child(text(s.provider_name(a)).font(sans(size::XS, 400.0)).color(i.muted)),
                )
                .child(text("needs approval on this Mac").font(mono(size::XS)).color(i.warning))
                .child(row().w(148.0).justify_end().child(go)),
            n,
            0.06,
        ));
    }
    let n = waiting.len();
    let other = text("Add a different mailbox")
        .key("reconnect-other")
        .role("button")
        .focusable(true)
        .font(sans(size::SM, 500.0))
        .color(i.accent)
        .on_press(|s: &mut AppState| s.onboarding.picker = true);
    let later = button(i, "reconnect-later", "Continue", Some("↵"), Tone::Ink, Size::Md)
        .default_button()
        .on_press(|s: &mut AppState| onboarding::go(s, onboarding::Step::Accounts));
    let from_config = !s.onboarding.imported.is_empty();
    let (eyebrow, sub) = if from_config {
        (
            "Step 02 · From penmail.json",
            "These came from your penmail.json config. Passwords and keys are never exported, so approve each one once here and its mail starts syncing.",
        )
    } else {
        (
            "Step 02 · From your other Mac",
            "These came with your synced setup. Passwords and tokens never leave a Mac, so approve each one once here and its mail starts syncing.",
        )
    };
    col()
        .w_full()
        .max_w(760.0)
        .child(heading(i, eyebrow, "Reconnect your mailboxes", sub))
        .child(list)
        .child(row().mt(14.0).w_full().gap(12.0).center_y().child(label("Not on the list?", i.muted)).child(other))
        .child(footer(i, Some(back_button(i)), &format!("{n} to reconnect · you can finish later in Settings"), later))
}

/// "1 of 3 on Free" for the mailbox being added.
fn mailbox_line(s: &AppState) -> String {
    let next = s.accounts.len() + 1;
    match s.me.as_ref() {
        Some(me) if me.is_plus() => format!("{next} · Plus"),
        Some(me) => match me.plan_limits.mailboxes {
            Some(l) => format!("{next} of {l} on Free"),
            None => next.to_string(),
        },
        None => format!("{next} of 3 on Free"),
    }
}
