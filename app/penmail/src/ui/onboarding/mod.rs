//! First-run onboarding, after "Onboarding · 01–09" on the canvas: a titlebar with the step and a
//! progress hairline and "Skip for now", the step's content, and a status bar. The first inbox's
//! sync panel, tour card and the inbox-zero state live in [`first_inbox`] and draw inside the inbox.
//!
//! Motion (motion-06, onboarding frames): steps rise in on `--dur-page`, the progress hairline
//! springs to the step's width, cards and rows stagger 35–60 ms, live dots pulse. Rune handles
//! Reduce Motion.

pub mod first_inbox;
mod personalize;
mod providers;
mod setup;
mod tour;
mod welcome;

use rune::{El, col, el, row, text};

use crate::motion::{self, Enter};
use crate::onboarding::{self, Step};
use crate::state::AppState;
use crate::theme::{Ink, mono, sans, size};
use crate::ui::parts::{self, label};

/// The full-window onboarding screen for the current step.
pub fn view(s: &AppState, i: &Ink) -> El {
    let Some(step) = s.onboarding.flow else { return el() };
    let (body, status) = match step {
        Step::Welcome => welcome::view(s, i),
        Step::Providers => providers::view(s, i),
        Step::Accounts => setup::view(s, i),
        Step::Personalize => personalize::view(s, i),
        Step::Shortcuts => tour::view(s, i),
        Step::FirstInbox => return el(),
    };
    let tall = s.add.form && (s.add.advanced || s.add.resend.domains.len() > 2 || s.add.resend.domains.iter().any(|d| d.show_records));
    let mut main = col()
        .key(format!("onb-{}{}", step.id(), if s.add.form { format!("-{}", s.add.choice.name()) } else { String::new() }))
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .items_center()
        .px(48.0)
        .py(24.0)
        .scroll(rune::ScrollSpec { stick_bottom: false });
    if !tall {
        main = main.justify_center();
    }
    let main = main.child(body).enter(motion::rise(8.0), motion::PAGE);
    col().key("onboarding").w_full().h_full().fill(i.bg).child(titlebar(s, i, step)).child(main).child(status)
}

/// "02 / 06 · ADD MAILBOX", PENMAIL centred, Skip for now; a 1 pt accent hairline under it
/// fills with each step.
fn titlebar(s: &AppState, i: &Ink, step: Step) -> El {
    let title = match step {
        Step::Welcome => "Welcome",
        Step::Providers if s.add.form => match s.add.choice {
            crate::state::ProviderChoice::Resend => "Resend Inboxes",
            crate::state::ProviderChoice::Microsoft => "Microsoft 365",
            crate::state::ProviderChoice::Fastmail => "Fastmail IMAP",
            crate::state::ProviderChoice::ICloud => "iCloud IMAP",
            crate::state::ProviderChoice::Proton => "Proton Bridge",
            crate::state::ProviderChoice::Yahoo => "Yahoo IMAP",
            crate::state::ProviderChoice::Zoho => "Zoho IMAP",
            crate::state::ProviderChoice::OtherImap => "Manual IMAP",
            c => c.name(),
        },
        Step::Providers if !onboarding::to_reconnect(s).is_empty() && !s.onboarding.picker => "Reconnect",
        Step::Providers => "Add mailbox",
        Step::Accounts => "Accounts",
        Step::Personalize => "Personalize",
        Step::Shortcuts | Step::FirstInbox => "Shortcuts",
    };
    let n = if step == Step::Providers && s.add.form { 3 } else { step.number() };
    let frac = f32::from(n) / 6.0;
    let left = row()
        .grow(1.0)
        .h_full()
        .pl(72.0)
        .gap(12.0)
        .center_y()
        .child(el().w(1.0).h(14.0).fill(i.border))
        .child(
            row()
                .gap(4.0)
                .center_y()
                .child(text(format!("{n:02}")).font(mono(size::XS)).color(i.emphasis))
                .child(text("/ 06").font(mono(size::XS)).color(i.muted)),
        )
        .child(text("·").font(mono(size::XS)).color(i.muted))
        .child(label(title, i.muted));
    let skip = text("Skip for now")
        .key("onb-skip")
        .role("button")
        .label("Skip for now")
        .focusable(true)
        .font(sans(size::SM, 400.0))
        .color(i.muted)
        .on_press(onboarding::skip);
    let bar = row()
        .key("onb-titlebar")
        .h(38.0)
        .w_full()
        .px(16.0)
        .center_y()
        .fill(i.bg)
        .window_drag()
        .child(left)
        .child(label(if step == Step::Welcome { "" } else { "Penmail" }, i.muted))
        .child(row().grow(1.0).h_full().center_y().justify_end().child(skip));
    let progress = row()
        .w_full()
        .h(1.0)
        .fill(i.border)
        .child(el().key("onb-progress").h_full().w_frac(frac).fill(i.accent).frame_motion(motion::spring(motion::PAGE)));
    col().w_full().child(bar).child(progress)
}

/// Eyebrow, mono title and the line under it, as every step opens.
fn heading(i: &Ink, eyebrow: &str, title: &str, sub: &str) -> El {
    let mut c = col().w_full();
    if !eyebrow.is_empty() {
        c = c.child(label(eyebrow, i.muted).mb(10.0));
    }
    c.child(text(title.to_owned()).font(mono(size::XXXL).tracking(-0.64).lh(38.0)).color(i.ink))
        .child(text(sub.to_owned()).font(sans(size::BASE, 400.0).lh(22.0)).color(i.muted).wrap().mt(8.0))
}

/// Back on the left; a mono note and the primary action on the right.
fn footer(i: &Ink, back: Option<El>, note: &str, primary: El) -> El {
    row()
        .w_full()
        .mt(24.0)
        .pt(20.0)
        .justify_between()
        .center_y()
        .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
        .child(back.unwrap_or_else(el))
        .child(row().gap(16.0).center_y().child(text(note.to_owned()).font(mono(size::XS)).color(i.muted)).child(primary))
}

fn back_button(i: &Ink) -> El {
    parts::button(i, "onb-back", "Back", None, parts::Tone::Quiet, parts::Size::Md).ml(-16.0).on_press(onboarding::back)
}

/// A stagger for the `n`th card or row (`rowin`, 35–60 ms apart).
fn stagger(e: El, n: usize, gap: f32) -> El {
    e.enter(motion::rise(4.0), motion::PANE).enter_delay(n as f32 * gap)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use rune::{Env, Key, KeyEvent, Mods, Runtime};

    use crate::onboarding::{Density, Step, samples};
    use crate::state::{AppState, ProviderChoice};
    use crate::theme::Appearance as Look;

    fn rt(setup: fn(&mut AppState)) -> Runtime<AppState> {
        let mut s = AppState::new();
        setup(&mut s);
        crate::theme::ensure_test_fonts();
        let mut rt = Runtime::new(s, crate::ui::view, (1440.0, 900.0), Env { system_dark: true, scale: 2.0 });
        rt.on_key = Some(crate::on_key);
        rt.poll = Some(crate::poll);
        rt.frame(0.0);
        rt
    }

    fn click(rt: &mut Runtime<AppState>, key: &str) {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no element {key}"));
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        for _ in 0..3 {
            rt.frame(1.0 / 60.0);
        }
    }

    fn press(rt: &mut Runtime<AppState>, key: Key) {
        rt.key(KeyEvent { key, mods: Mods::default() });
        rt.frame(1.0 / 60.0);
    }

    fn text(s: &str) -> Key {
        Key::Text(s.into())
    }

    #[test]
    fn welcome_to_providers_and_back_with_gmail_coming_soon() {
        let mut rt = rt(samples::welcome);
        assert!(rt.find("hero").is_some());
        click(&mut rt, "onb-begin");
        assert_eq!(rt.state.onboarding.flow, Some(Step::Providers));
        assert_eq!(
            ProviderChoice::ALL,
            [
                ProviderChoice::Microsoft,
                ProviderChoice::ICloud,
                ProviderChoice::Fastmail,
                ProviderChoice::Resend,
                ProviderChoice::Proton,
                ProviderChoice::Yahoo,
                ProviderChoice::Zoho,
                ProviderChoice::OtherImap,
                ProviderChoice::Gmail,
            ]
        );
        // The inbox's single keys don't run behind onboarding: `c` doesn't open compose.
        press(&mut rt, text("c"));
        assert!(rt.state.compose.is_none());
        // Gmail (index 8) can't be chosen; number keys 1-8 pick providers and prefill IMAP presets.
        click(&mut rt, "provider-8");
        assert_ne!(rt.state.add.choice, ProviderChoice::Gmail);
        // Proton (key 5) prefills Bridge localhost ports with STARTTLS.
        press(&mut rt, text("5"));
        assert_eq!(rt.state.add.choice, ProviderChoice::Proton);
        click(&mut rt, "continue");
        assert!(rt.state.add.form);
        assert_eq!(rt.state.add.imap_host.text, "127.0.0.1");
        assert_eq!(rt.state.add.imap_port.text, "1143");
        assert_eq!(rt.state.add.smtp_port.text, "1025");
        assert_eq!(rt.state.add.imap_security, Some(pm_core::Security::StartTls));
        assert_eq!(rt.state.add.smtp_security, Some(pm_core::Security::StartTls));
        press(&mut rt, Key::Escape);
        // Yahoo (key 6) and Zoho (key 7) prefill their IMAP presets.
        press(&mut rt, text("6"));
        assert_eq!(rt.state.add.choice, ProviderChoice::Yahoo);
        click(&mut rt, "continue");
        assert_eq!(rt.state.add.imap_host.text, "imap.mail.yahoo.com");
        press(&mut rt, Key::Escape);
        press(&mut rt, text("7"));
        assert_eq!(rt.state.add.choice, ProviderChoice::Zoho);
        click(&mut rt, "continue");
        assert_eq!(rt.state.add.imap_host.text, "imap.zoho.com");
        press(&mut rt, Key::Escape);
        // iCloud's number key picks it, Return opens its form.
        let icloud = ProviderChoice::ALL.iter().position(|p| *p == ProviderChoice::ICloud).unwrap() + 1;
        press(&mut rt, text(&icloud.to_string()));
        assert_eq!(rt.state.add.choice, ProviderChoice::ICloud);
        click(&mut rt, "continue");
        assert!(rt.state.add.form);
        assert_eq!(rt.state.add.imap_host.text, "imap.mail.me.com");
        // Escape: the form, then the step.
        press(&mut rt, Key::Escape);
        assert!(!rt.state.add.form);
        press(&mut rt, Key::Escape);
        assert_eq!(rt.state.onboarding.flow, Some(Step::Welcome));
    }

    #[test]
    fn skip_lands_on_the_empty_inbox() {
        let mut rt = rt(samples::providers);
        click(&mut rt, "onb-skip");
        assert_eq!(rt.state.onboarding.flow, None);
        assert!(rt.find("empty-add").is_some(), "the no-mailboxes state");
    }

    #[test]
    fn accounts_show_the_plan_and_the_limit_stops_a_fourth() {
        let mut rt = rt(samples::accounts);
        assert!(rt.find("account-row-2").is_some());
        click(&mut rt, "add-another");
        assert!(rt.state.limit.is_some(), "3 of 3 on Free opens the plan sheet");
        click(&mut rt, "limit-not-now");
        for _ in 0..40 {
            rt.frame(1.0 / 60.0);
        }
        assert!(rt.state.limit.is_none());
        click(&mut rt, "onb-continue");
        assert_eq!(rt.state.onboarding.flow, Some(Step::Personalize));
    }

    #[test]
    fn personalize_picks_theme_density_and_keymap() {
        let mut rt = rt(samples::personalize);
        assert!(rt.state.onboarding.sample_match_theme);
        click(&mut rt, "look-1");
        assert!(!rt.state.onboarding.sample_match_theme);
        click(&mut rt, "density-1");
        // Keyboard scheme order matches Doop: Penmail default (0), Gmail (1), Superhuman (2).
        click(&mut rt, "preset-2");
        assert_eq!(rt.state.onboarding.preset, crate::keys::Preset::Superhuman);
        click(&mut rt, "preset-1");
        let o = &rt.state.onboarding;
        assert_eq!((rt.state.appearance, o.density, o.preset), (Look::Light, Density::Compact, crate::keys::Preset::Gmail));
        click(&mut rt, "onb-continue");
        assert_eq!(rt.state.onboarding.flow, Some(Step::Shortcuts));
        // The primer follows the chosen preset: Gmail's archive is still E.
        press(&mut rt, text("e"));
        assert!(rt.state.onboarding.tried.contains(&crate::keys::Command::Archive));
    }

    #[test]
    fn open_penmail_then_the_tour_ends_onboarding() {
        let mut rt = rt(samples::shortcuts);
        press(&mut rt, text("k"));
        assert!(rt.state.onboarding.tried.contains(&crate::keys::Command::PrevMessage));
        click(&mut rt, "onb-open");
        assert_eq!(rt.state.onboarding.flow, Some(Step::FirstInbox));
        // Mail is still arriving: the first-sync panel first, with Pause backfill + Esc dismissal.
        assert!(rt.find("sync-panel").is_some());
        click(&mut rt, "sync-pause-backfill");
        assert!(rt.state.onboarding.backfill_paused);
        click(&mut rt, "sync-pause-backfill");
        assert!(!rt.state.onboarding.backfill_paused);
        press(&mut rt, Key::Escape);
        rt.state.select(0);
        for _ in 0..3 {
            rt.frame(1.0 / 60.0);
        }
        for n in 0..3 {
            assert!(rt.find("coach-scrim").is_some(), "tour scrim on step {n}");
            assert!(rt.find("coach-spotlight").is_some(), "tour spotlight on step {n}");
            assert!(rt.find(&format!("coach-{n}")).is_some(), "tour card {n}");
            click(&mut rt, "coach-next");
        }
        assert_eq!(rt.state.onboarding.flow, None);
    }

    #[test]
    fn a_new_mac_reconnects_synced_mailboxes() {
        let mut rt = rt(samples::reconnect);
        assert!(rt.find("reconnect-row-2").is_some());
        click(&mut rt, "reconnect-1");
        assert!(rt.state.add.form);
        assert_eq!(rt.state.add.email.text, "me@alexrivera.example");
        press(&mut rt, Key::Escape);
        assert!(!rt.state.add.form);
        click(&mut rt, "reconnect-other");
        assert!(rt.find("provider-0").is_some(), "the tiles, for a mailbox that isn't on the list");
    }

    #[test]
    fn welcome_has_import_config_button() {
        let rt = rt(samples::welcome);
        assert!(rt.find("onb-import").is_some());
    }

    #[test]
    fn imap_form_has_eye_toggle_advanced_collapse_and_test_connection() {
        let mut rt = rt(samples::imap);
        assert!(rt.find("imap-email-pill").is_some());
        assert!(rt.find("log-row-0").is_some());
        assert!(rt.find("advanced-fields").is_none(), "advanced settings start collapsed");
        assert!(!rt.state.add.password.is_revealed());
        assert!(rt.state.add.password.is_secure());

        // Clicking eye toggle reveals password while preserving secure protections.
        click(&mut rt, "password-reveal");
        assert!(rt.state.add.password.is_revealed());
        assert!(rt.state.add.password.is_secure());
        click(&mut rt, "password-reveal");
        assert!(!rt.state.add.password.is_revealed());

        // Expanding advanced server settings shows host/port/username fields.
        click(&mut rt, "advanced");
        assert!(rt.state.add.advanced);
        assert!(rt.find("advanced-fields").is_some());

        // Clicking "Test connection" runs credentialed IMAP+SMTP steps.
        click(&mut rt, "test-connection");
        assert_eq!(rt.state.add.discover.mode, crate::state::LogMode::Test);
        assert!(rt.state.add.discover.test_ok);
        assert_eq!(rt.state.add.discover.steps.len(), 5);
    }

    #[test]
    fn resend_form_toggles_addresses_reveals_key_and_checks_dns() {
        let mut rt = rt(samples::resend);
        assert_eq!(rt.state.add.resend.enabled_addresses().len(), 2);
        assert!(rt.find("resend-records-1").is_none());

        // Eye toggle reveals API key while keeping secure mode.
        assert!(!rt.state.add.password.is_revealed());
        click(&mut rt, "password-reveal");
        assert!(rt.state.add.password.is_revealed());
        assert!(rt.state.add.password.is_secure());

        // Toggling an address updates enabled addresses.
        click(&mut rt, "resend-toggle-0-2");
        assert_eq!(rt.state.add.resend.enabled_addresses().len(), 3);
        click(&mut rt, "resend-toggle-0-1");
        assert_eq!(rt.state.add.resend.enabled_addresses().len(), 2);

        // Clicking Check DNS expands per-record DNS verification rows.
        click(&mut rt, "check-dns-1");
        assert!(rt.state.add.resend.domains[1].show_records);
        assert!(rt.find("resend-records-1").is_some());
    }

    #[test]
    fn inbox_zero_shows_stats_when_present_and_hides_when_empty() {
        let rt_full = rt(samples::inbox_zero);
        assert!(rt_full.find("zero-stats").is_some());

        let rt_empty = rt(|s| {
            samples::inbox_zero(s);
            s.onboarding.zero = crate::onboarding::Zero::default();
        });
        assert!(rt_empty.find("zero-stats").is_none(), "stats bar hidden when there is no data yet");
    }
}
