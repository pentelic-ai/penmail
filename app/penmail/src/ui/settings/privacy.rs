//! Settings > Privacy & advanced.

use rune::{El, col, el, text};

use crate::state::AppState;
use crate::theme::{Ink, mono, sans, size};
use crate::ui::parts::toggle;

use super::{page_header, sec_head, set_row};

pub(super) fn privacy(s: &AppState, i: &Ink) -> El {
    col()
        .w_full()
        .child(page_header(i, "System", "Privacy & advanced", "What Penmail sends, and what it never does.", el()))
        .child(sec_head(i, "Crash reports", "Off by default"))
        .child(set_row(
            i,
            "Send crash reports",
            "If Penmail crashes, send the stack trace, app version, macOS version and Mac model to Pentelic. Nothing personal: no mail, addresses, account or IP. Kept 90 days.",
            toggle(i, "crash-toggle", "Send crash reports", s.crash_reports).on_press(|s: &mut AppState| {
                s.crash_reports = !s.crash_reports;
                if !s.sample {
                    crate::worker::set_pref(crate::account::keys::CRASH_REPORTS, if s.crash_reports { "true" } else { "false" });
                }
            }),
        ))
        .child(sec_head(i, "Activity", "Once a day"))
        .child(set_row(
            i,
            "Active-today flag",
            "Once a day Penmail tells Pentelic this account was active, for daily and monthly user counts. It carries only the app version.",
            text("Always on").font(mono(size::XS)).color(i.muted),
        ))
        .child(sec_head(i, "Never collected", ""))
        .child(
            col()
                .w_full()
                .py(12.0)
                .gap(8.0)
                .child(text("Mail, subjects, addresses, contacts, which mailboxes you connect, provider tokens, rules or folder names (except inside your encrypted setup).").font(sans(size::SM, 400.0).lh(20.0)).color(i.text).wrap()),
        )
}
