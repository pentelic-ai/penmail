//! The "Add a mailbox" sheet over the inbox: provider tiles after "Account · 11 Add account
//! picker" (`agvmTWCw1W`), then the IMAP form after "Onboarding · 04 Manual IMAP". Gmail shows
//! as coming soon; Microsoft and Resend arrive in M2.

use pm_sync::discover::StepStatus;
use rune::{El, Key, KeyEvent, Tx, col, el, icon, row, text};

use crate::icons;
use crate::motion::{self, Enter};
use crate::state::{AppState, LogMode, ProviderChoice, ResendAddress, Sheet};
use crate::theme::{Ink, mono, sans, size};
use crate::ui::parts::{
    self, ProviderBadgeSize, Size, Tone, account_dot, button, button_loading, field, field_mono, kbd, label, provider_badge, toggle,
};

fn badge(i: &Ink, p: ProviderChoice) -> El {
    provider_badge(i, p, ProviderBadgeSize::Lg).fill(i.bg)
}

pub(crate) fn tile(s: &AppState, i: &Ink, n: usize, p: ProviderChoice) -> El {
    let selected = s.add.choice == p && p.available();
    let avail = p.available();
    let mut right = row().gap(8.0).center_y();
    if selected {
        right = right.child(row().size(20.0, 20.0).center().fill(i.accent).child(icon(&icons::CHECK, 14.0).color(i.on_accent)));
    }
    if avail {
        right = right.child(kbd(i, &(n + 1).to_string()));
    }
    let mut t = col()
        .key(format!("provider-{n}"))
        .role("button")
        .label(format!("{}, {}", p.name(), p.protocol()))
        .focusable(avail)
        .grow(1.0)
        .min_w(0.0)
        .gap(16.0)
        .px(16.0)
        .py(16.0)
        .fill(if selected {
            i.accent_soft
        } else if avail {
            i.surface
        } else {
            i.bg
        })
        .hover_fill(if selected {
            i.accent_soft
        } else if avail {
            i.subtle
        } else {
            i.bg
        })
        .border(1.0, if selected { i.accent } else { i.border })
        .child(row().w_full().justify_between().items_start().child(badge(i, p).opacity(if avail { 1.0 } else { 0.45 })).child(right))
        .child(
            col()
                .gap(4.0)
                .child(text(p.name()).font(sans(size::BASE, 500.0)).color(i.ink).truncate().opacity(if avail { 1.0 } else { 0.45 }))
                .child(text(p.protocol()).font(mono(size::XS)).color(if selected { i.emphasis } else { i.muted }).truncate()),
        );
    if !avail {
        t = t.border_dash(4.0, 3.0);
    }
    if avail {
        t.on_press(move |s: &mut AppState| choose(s, p)).on_double_press(move |s: &mut AppState| {
            choose(s, p);
            proceed(s);
        })
    } else {
        t.disabled(true).help("Gmail support is coming soon")
    }
}

pub(crate) fn choose(s: &mut AppState, p: ProviderChoice) {
    if p.available() {
        s.add.choice = p;
        s.add.error = None;
    }
}

pub(crate) fn proceed(s: &mut AppState) {
    if s.add.choice.available() {
        s.add.form = true;
        s.add.prefill_servers();
    }
}

fn close(s: &mut AppState) {
    if !s.add.busy {
        s.sheet = None;
    }
}

fn submit(s: &mut AppState) {
    if !s.add.can_submit() {
        return;
    }
    let Some(settings) = s.add.settings() else { return };
    s.add.busy = true;
    s.add.error = None;
    let email = s.add.email.text.trim().to_owned();
    let password = s.add.password.text.clone();
    let name = s.add.display_name.clone();
    crate::worker::add_imap_account(crate::worker::NewImap { email, name, settings, password, choice: Some(s.add.choice) });
}

fn run_test_connection(s: &mut AppState) {
    if s.add.busy || s.add.discover.running || !s.add.can_submit() {
        return;
    }
    let Some(settings) = s.add.settings() else { return };
    s.add.error = None;
    s.add.discover.seq += 1;
    let seq = s.add.discover.seq;
    s.add.discover.mode = LogMode::Test;
    s.add.discover.steps.clear();
    s.add.discover.elapsed_ms = None;
    s.add.discover.test_ok = false;
    if s.sample {
        use pm_sync::discover::Step;
        s.add.discover.running = false;
        s.add.discover.tls_verified = true;
        s.add.discover.test_ok = true;
        s.add.discover.elapsed_ms = Some(42);
        s.add.discover.steps = vec![
            Step::new("DNS RESOLVE", format!("{} (103.168.172.60)", settings.imap.host), StepStatus::Ok, "resolved", 6),
            Step::new("IMAP TLS", format!("{}:{}", settings.imap.host, settings.imap.port), StepStatus::Ok, "TLS 1.3", 12),
            Step::new("IMAP LOGIN", settings.username.clone(), StepStatus::Ok, "authenticated", 11),
            Step::new("IMAP CAPABILITY", "IDLE supported", StepStatus::Ok, "push ready", 4),
            Step::new("SMTP AUTH", format!("{}:{}", settings.smtp.host, settings.smtp.port), StepStatus::Ok, "TLS", 9),
        ];
        return;
    }
    s.add.discover.running = true;
    let password = s.add.password.text.clone();
    crate::worker::test_imap_connection(settings, password, seq);
}

/// Debounced live autodiscovery (IMAP), domain loading (Resend), and browser sign-in
/// abandonment timers (Microsoft) while the form is open.
pub fn poll(s: &mut AppState, now: f64, tx: &mut Tx) -> bool {
    let open = s.add.form && (s.sheet == Some(Sheet::AddAccount) || s.onboarding.flow == Some(crate::onboarding::Step::Providers));
    if !open {
        return false;
    }
    if matches!(s.add.choice, ProviderChoice::Microsoft | ProviderChoice::Gmail) && s.add.busy {
        if !s.add.oauth_received && !s.add.oauth_abandoned {
            if let Some(ret) = s.add.oauth_focus_returned_at {
                let elapsed = now - ret;
                if elapsed >= crate::state::OAUTH_FOCUS_GRACE_SECS {
                    s.add.oauth_abandoned = true;
                    s.add.oauth_focus_returned_at = None;
                    return true;
                }
                let rem = (crate::state::OAUTH_FOCUS_GRACE_SECS - elapsed).max(0.05);
                tx.wake_after_key(rune::WakeKey::new(44), std::time::Duration::from_secs_f64(rem));
            } else if !s.sample {
                let started = *s.add.oauth_started_at.get_or_insert(now);
                let elapsed = now - started;
                if elapsed >= crate::state::OAUTH_ABANDON_FALLBACK_SECS {
                    s.add.oauth_abandoned = true;
                    return true;
                }
                let rem = (crate::state::OAUTH_ABANDON_FALLBACK_SECS - elapsed).max(0.1);
                tx.wake_after_key(rune::WakeKey::new(44), std::time::Duration::from_secs_f64(rem));
            }
        }
        return false;
    }
    if s.sample || s.add.busy {
        return false;
    }
    match s.add.choice {
        ProviderChoice::ICloud | ProviderChoice::Fastmail | ProviderChoice::Yahoo | ProviderChoice::Zoho | ProviderChoice::OtherImap => {
            let email = s.add.email.text.trim().to_owned();
            let valid = pm_core::compose::valid_email(&email)
                && email.rsplit_once('@').is_some_and(|(_, d)| d.contains('.') && d.rsplit('.').next().is_some_and(|t| t.len() >= 2));
            if !valid || email == s.add.discover.for_email {
                return false;
            }
            if s.add.discover.pending_email != email {
                s.add.discover.pending_email = email;
                s.add.discover.pending_since = Some(now);
                tx.wake_after_key(rune::WakeKey::new(42), std::time::Duration::from_millis(400));
                return false;
            }
            if s.add.discover.pending_since.is_some_and(|t| now - t < 0.40) {
                tx.wake_after_key(rune::WakeKey::new(42), std::time::Duration::from_millis(200));
                return false;
            }
            s.add.discover.for_email = email.clone();
            s.add.discover.pending_since = None;
            s.add.discover.seq += 1;
            let seq = s.add.discover.seq;
            s.add.discover.running = true;
            s.add.discover.mode = LogMode::Discover;
            s.add.discover.steps.clear();
            s.add.discover.mx_hint = None;
            s.add.discover.elapsed_ms = None;
            s.add.discover.test_ok = false;
            crate::worker::discover_imap(email, seq);
            true
        }
        ProviderChoice::Resend => {
            let key = s.add.password.text.trim();
            if !key.starts_with("re_") || key.len() < 10 {
                return false;
            }
            let hash = pm_crypto::sha256(key.as_bytes());
            if s.add.resend.fetched_key_hash == Some(hash) {
                return false;
            }
            if s.add.resend.pending_key_hash != Some(hash) {
                s.add.resend.pending_key_hash = Some(hash);
                s.add.resend.pending_since = Some(now);
                tx.wake_after_key(rune::WakeKey::new(43), std::time::Duration::from_millis(450));
                return false;
            }
            if s.add.resend.pending_since.is_some_and(|t| now - t < 0.45) {
                tx.wake_after_key(rune::WakeKey::new(43), std::time::Duration::from_millis(200));
                return false;
            }
            s.add.resend.fetched_key_hash = Some(hash);
            s.add.resend.pending_since = None;
            s.add.resend.seq += 1;
            let seq = s.add.resend.seq;
            s.add.resend.loading = true;
            s.add.resend.error = None;
            let mut prefill = Vec::new();
            let e = s.add.email.text.trim();
            if pm_core::compose::valid_email(e) {
                prefill.push(e.to_owned());
            }
            if let Ok(extra) = pm_core::compose::parse_addresses(&s.add.aliases.text) {
                for a in extra {
                    prefill.push(a.email);
                }
            }
            let base_hue = ((s.accounts.len() + 4) % 8) as u8;
            crate::worker::fetch_resend_domains(key.to_owned(), seq, prefill, base_hue);
            true
        }
        _ => false,
    }
}

fn picker_key(s: &mut AppState, ev: &KeyEvent, _: &mut Tx) -> bool {
    if ev.mods.cmd || ev.mods.ctrl || ev.mods.alt {
        return false;
    }
    match &ev.key {
        Key::Text(t) => match t.parse::<usize>() {
            Ok(n @ 1..=8) => {
                choose(s, ProviderChoice::ALL[n - 1]);
                true
            }
            _ => false,
        },
        Key::Enter => {
            proceed(s);
            true
        }
        _ => false,
    }
}

fn picker(s: &AppState, i: &Ink) -> El {
    let used = s.accounts.len();
    let limit = s.me.as_ref().and_then(|m| m.plan_limits.mailboxes);
    let eyebrow = match limit {
        Some(l) => format!("Mailbox {} of {l} on Free", used + 1),
        None if s.me.as_ref().is_some_and(|m| m.is_plus()) => format!("Mailbox {} · Plus", used + 1),
        None => format!("Mailbox {}", used + 1),
    };
    let p = ProviderChoice::ALL;
    let grid = col()
        .mt(18.0)
        .w_full()
        .gap(10.0)
        .child(row().w_full().gap(12.0).child(tile(s, i, 0, p[0])).child(tile(s, i, 1, p[1])).child(tile(s, i, 2, p[2])))
        .child(row().w_full().gap(12.0).child(tile(s, i, 3, p[3])).child(tile(s, i, 4, p[4])).child(tile(s, i, 5, p[5])))
        .child(row().w_full().gap(12.0).child(tile(s, i, 6, p[6])).child(tile(s, i, 7, p[7])).child(tile(s, i, 8, p[8])));
    let shared_entry = shared_mailbox_entry(s, i).mt(10.0);
    let note = gmail_note(i).mt(10.0);
    let cont =
        button(i, "continue", &format!("Continue with {}", short_name(s.add.choice)), Some("↵"), Tone::Ink, Size::Md).on_press(proceed);
    let footer = row()
        .mt(16.0)
        .pt(14.0)
        .w_full()
        .justify_between()
        .center_y()
        .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
        .child(button(i, "cancel", "Cancel", Some("esc"), Tone::Quiet, Size::Md).on_press(close))
        .child(
            row()
                .gap(16.0)
                .center_y()
                .child(text(format!("Selected · {}", s.add.choice.name())).font(mono(size::XS)).color(i.muted))
                .child(cont),
        );
    col()
        .w_full()
        .max_w(912.0)
        .on_key(picker_key)
        .child(label(eyebrow, i.muted))
        .child(text("Add a mailbox").font(mono(size::XXXL).tracking(-0.64).lh(36.0)).color(i.ink).mt(8.0))
        .child(
            text("Penmail connects from this Mac straight to your provider. Passwords and tokens stay in your Keychain.")
                .font(sans(size::BASE, 400.0))
                .color(i.muted)
                .mt(8.0),
        )
        .child(grid)
        .child(shared_entry)
        .child(note)
        .child(footer)
}

/// Secondary entry under the provider grid for Microsoft 365 shared mailboxes.
/// Active only when a work or school Microsoft 365 account is already connected.
pub(crate) fn shared_mailbox_entry(s: &AppState, i: &Ink) -> El {
    if let Some(parent) = s.first_work_graph_parent() {
        let pid = parent.id.clone();
        let has_scopes = s.shared.parent_meta(&pid).has_shared_scopes;
        let sub = format!("via {}'s sign-in", parent.email);
        row()
            .key("provider-shared-mailbox")
            .role("button")
            .label("Shared mailbox (Microsoft 365)")
            .focusable(true)
            .w_full()
            .h(38.0)
            .px(14.0)
            .gap(10.0)
            .center_y()
            .fill(i.surface)
            .hover_fill(i.hover)
            .border(1.0, i.border)
            .on_press_tx(move |s: &mut AppState, tx: &mut rune::Tx| {
                s.sheet = None;
                if has_scopes {
                    s.open_shared_sheet(&pid);
                } else {
                    s.start_allow_shared(&pid, true, tx);
                }
            })
            .child(icon(&icons::USERS, 15.0).color(i.ink))
            .child(text("Shared mailbox (Microsoft 365)").font(sans(size::SM, 500.0)).color(i.ink))
            .child(text(sub).font(mono(size::XS)).color(i.muted).grow(1.0).truncate())
            .child(text(if has_scopes { "Add by address" } else { "Allow & add" }).font(mono(size::XS)).color(i.accent))
            .child(icon(&icons::CHEVRON_RIGHT, 14.0).color(i.muted))
    } else {
        row()
            .key("provider-shared-mailbox-disabled")
            .w_full()
            .h(38.0)
            .px(14.0)
            .gap(10.0)
            .center_y()
            .fill(i.subtle)
            .border(1.0, i.border)
            .opacity(0.72)
            .child(icon(&icons::USERS, 15.0).color(i.muted))
            .child(text("Shared mailbox (Microsoft 365)").font(sans(size::SM, 500.0)).color(i.muted))
            .child(text("Sign in to your Microsoft 365 account first").font(mono(size::XS)).color(i.muted).grow(1.0).truncate())
    }
}

/// The Gmail "coming soon" note under the provider tiles (account-11, onboarding-02).
pub(crate) fn gmail_note(i: &Ink) -> El {
    row()
        .w_full()
        .py(14.0)
        .px(16.0)
        .gap(12.0)
        .fill(i.subtle)
        .border(1.0, i.border)
        .child(el().pin(Some(0.0), Some(0.0), None, Some(0.0)).w(2.0).fill(i.border_strong))
        .child(icon(&icons::GOOGLE, 16.0).opacity(0.75).mt(2.0))
        .child(
            text("Gmail needs Google's security review before we can switch it on. We'll let you know in the app when it's ready. Until then, any address can forward to an IMAP or Microsoft mailbox.")
                .font(sans(size::SM, 400.0).lh(19.0))
                .color(i.text)
                .wrap()
                .grow(1.0),
        )
}

pub(crate) fn short_name(p: ProviderChoice) -> &'static str {
    match p {
        ProviderChoice::Microsoft => "Microsoft",
        ProviderChoice::ICloud => "iCloud",
        ProviderChoice::Fastmail => "Fastmail",
        ProviderChoice::Resend => "Resend",
        ProviderChoice::Proton => "Proton",
        ProviderChoice::Yahoo => "Yahoo",
        ProviderChoice::Zoho => "Zoho",
        ProviderChoice::OtherImap => "IMAP",
        ProviderChoice::Gmail => "Gmail",
    }
}

/// Starts or restarts a Microsoft browser sign-in attempt, cancelling any prior attempt.
pub(crate) fn start_microsoft_attempt(s: &mut AppState, clock: Option<f64>) {
    crate::worker::cancel_add_microsoft();
    let seq = s.add.begin_oauth(clock);
    s.copied = false;
    let hint = s.add.email.text.trim().to_owned();
    let hint = (!hint.is_empty()).then_some(hint);
    if crate::worker::ctx().is_some() && !s.sample {
        crate::worker::add_microsoft_account(seq, hint);
    } else if let Ok(attempt) =
        pm_sync::graph::oauth::Attempt::new("http://localhost:53682", hint.as_deref(), pm_sync::graph::oauth::SCOPES)
    {
        s.add.apply_oauth_url(seq, attempt.url);
    }
}

fn start_microsoft(s: &mut AppState, tx: &mut Tx) {
    if s.add.busy {
        return;
    }
    start_microsoft_attempt(s, Some(tx.clock()));
}

fn restart_microsoft(s: &mut AppState, tx: &mut Tx) {
    start_microsoft_attempt(s, Some(tx.clock()));
}

/// Cancels an active Microsoft browser sign-in attempt, frees the loopback listener, and returns
/// the form to its idle state.
pub(crate) fn cancel_microsoft(s: &mut AppState) {
    crate::worker::cancel_add_microsoft();
    s.copied = false;
    s.add.cancel_oauth();
}

fn back_from_microsoft(s: &mut AppState) {
    if s.add.busy {
        cancel_microsoft(s);
    }
    s.add.form = false;
    s.add.error = None;
    s.add.note = None;
}

/// Starts or restarts a Google browser sign-in attempt, cancelling any prior attempt.
pub(crate) fn start_google_attempt(s: &mut AppState, clock: Option<f64>, consent: bool) {
    crate::worker::cancel_add_google();
    let seq = s.add.begin_oauth(clock);
    s.add.oauth_consent = consent;
    s.copied = false;
    let hint = s.add.email.text.trim().to_owned();
    let hint = (!hint.is_empty()).then_some(hint);
    if crate::worker::ctx().is_some() && !s.sample {
        crate::worker::add_google_account(seq, hint, consent);
    } else {
        let client = pm_sync::gmail::oauth::GoogleClient::built_in()
            .unwrap_or_else(|| pm_sync::gmail::oauth::GoogleClient::new("test-google-client", "test-google-secret"));
        if let Ok(attempt) = pm_sync::gmail::oauth::Attempt::new(&client, "http://127.0.0.1:53682", hint.as_deref(), consent) {
            s.add.apply_oauth_url(seq, attempt.url);
        }
    }
}

fn start_google(s: &mut AppState, tx: &mut Tx) {
    if s.add.busy {
        return;
    }
    let consent = s.add.oauth_consent_needed.is_some();
    start_google_attempt(s, Some(tx.clock()), consent);
}

fn restart_google(s: &mut AppState, tx: &mut Tx) {
    let consent = s.add.oauth_consent || s.add.oauth_consent_needed.is_some();
    start_google_attempt(s, Some(tx.clock()), consent);
}

/// Cancels an active Google browser sign-in attempt, frees the loopback listener, and returns
/// the form to its idle state.
pub(crate) fn cancel_google(s: &mut AppState) {
    crate::worker::cancel_add_google();
    s.copied = false;
    s.add.cancel_oauth();
}

fn back_from_google(s: &mut AppState) {
    if s.add.busy {
        cancel_google(s);
    }
    s.add.form = false;
    s.add.error = None;
    s.add.note = None;
    s.add.oauth_consent_needed = None;
}

/// Google: browser PKCE sign-in with optional email prefill, consent escalation, cancel/restart,
/// and abandonment prompt. G5 adds the approved-only gate and verification disclosure copy.
fn google(s: &AppState, i: &Ink) -> El {
    let a = &s.add;
    let state_line = match (&a.error, a.busy, &a.note) {
        (Some(e), _, _) => row()
            .gap(8.0)
            .center_y()
            .child(el().size(6.0, 6.0).radius(3.0).fill(i.danger))
            .child(text(e.clone()).font(mono(size::XS)).color(i.danger).wrap().grow(1.0)),
        (None, true, _) => {
            row().gap(8.0).center_y().child(crate::ui::parts::spinner("add-busy", crate::ui::parts::Spin::Sm, i.accent)).child(
                text(if a.oauth_received { "finishing sign-in with Google" } else { "waiting for Google in your browser" })
                    .font(mono(size::XS))
                    .color(i.accent),
            )
        }
        (None, false, Some(n)) => row()
            .key("oauth-note")
            .gap(8.0)
            .center_y()
            .child(el().size(6.0, 6.0).radius(3.0).fill(i.muted))
            .child(text(n.clone()).font(mono(size::XS)).color(i.muted).wrap().grow(1.0)),
        (None, false, None) => row()
            .gap(8.0)
            .center_y()
            .child(el().size(6.0, 6.0).radius(3.0).fill(i.icon))
            .child(text("nothing sent yet").font(mono(size::XS)).color(i.muted)),
    };
    let mut status_section = col().w_full().mt(8.0).pt(10.0).border_sides([1.0, 0.0, 0.0, 0.0], i.border).child(state_line);
    if !a.busy
        && let Some(consent_prompt) = &a.oauth_consent_needed
    {
        let bar_color = if consent_prompt.is_error { i.danger } else { i.accent };
        let bg_color = if consent_prompt.is_error { crate::theme::srgb_mix(i.surface, i.danger, 0.08) } else { i.subtle };
        status_section = status_section.child(
            row()
                .key("oauth-consent-needed")
                .mt(12.0)
                .w_full()
                .py(12.0)
                .px(14.0)
                .gap(12.0)
                .fill(bg_color)
                .border(1.0, if consent_prompt.is_error { i.danger } else { i.border })
                .child(el().pin(Some(0.0), Some(0.0), None, Some(0.0)).w(2.0).fill(bar_color))
                .child(
                    text(consent_prompt.message.clone())
                        .font(sans(size::SM, 400.0).lh(18.0))
                        .color(if consent_prompt.is_error { i.danger } else { i.text })
                        .wrap()
                        .grow(1.0),
                ),
        );
    }
    if a.busy && !a.oauth_received && a.oauth_abandoned {
        status_section = status_section.child(
            row()
                .key("oauth-abandoned")
                .mt(12.0)
                .w_full()
                .py(12.0)
                .px(14.0)
                .gap(12.0)
                .fill(i.subtle)
                .border(1.0, i.border)
                .enter(motion::rise(4.0), motion::PANE)
                .child(el().pin(Some(0.0), Some(0.0), None, Some(0.0)).w(2.0).fill(i.accent))
                .child(
                    col()
                        .grow(1.0)
                        .gap(10.0)
                        .child(
                            text("Still signing in? If you closed the browser, cancel or open Google again.")
                                .font(sans(size::SM, 400.0).lh(18.0))
                                .color(i.text)
                                .wrap(),
                        )
                        .child(
                            row()
                                .gap(8.0)
                                .center_y()
                                .child(
                                    button(i, "abandoned-cancel", "Cancel", None, Tone::Quiet, Size::Sm).ml(-12.0).on_press(cancel_google),
                                )
                                .child(
                                    button(i, "abandoned-open-again", "Open again", None, Tone::Ghost, Size::Sm)
                                        .on_press_tx(restart_google),
                                ),
                        ),
                ),
        );
    }
    let line = |l: &str, v: &str| {
        row()
            .w_full()
            .h(22.0)
            .center_y()
            .child(text(l.to_owned()).font(mono(size::XS)).color(i.muted).w(180.0))
            .child(text(v.to_owned()).font(mono(size::XS)).color(i.emphasis).grow(1.0).truncate())
    };
    let mut card = col()
        .mt(22.0)
        .w_full()
        .fill(i.surface)
        .border(1.0, i.border)
        .border_layout()
        .child(col().w_full().py(22.0).px(24.0).gap(18.0).border_sides([0.0, 0.0, 1.0, 0.0], i.border).child(field(
            i,
            "email",
            "Email address (optional)",
            &a.email,
            "you@northwind.example",
            Some("Prefills the Google sign-in page."),
            false,
            |s| &mut s.add.email,
        )))
        .child(
            col()
                .w_full()
                .pt(16.0)
                .pb(18.0)
                .px(24.0)
                .fill(i.bg)
                .child(
                    row()
                        .w_full()
                        .mb(10.0)
                        .justify_between()
                        .child(label("Connection", i.muted))
                        .child(text("direct from this Mac").font(mono(size::XS)).color(i.muted)),
                )
                .child(line("Sign-in", "Google, in your browser (no password here)"))
                .child(line("Access", "Read, organise, draft, send, Gmail filters"))
                .child(line("Token", "macOS Keychain · this Mac only"))
                .child(line("New mail", "checked every 60 s while Penmail is open"))
                .child(status_section),
        );
    if a.busy {
        let open_again = row()
            .key("open-google-again")
            .role("button")
            .label("Open Google again")
            .focusable(true)
            .gap(5.0)
            .center_y()
            .px(4.0)
            .py(2.0)
            .hover_fill(i.subtle)
            .focus_ring(2.0, 2.0, i.accent)
            .on_press_tx(restart_google)
            .child(text("Open Google again").font(sans(size::SM, 500.0)).color(i.accent))
            .child(icon(&icons::EXTERNAL, 13.0).color(i.accent));
        let mut bar =
            row().w_full().py(12.0).px(24.0).gap(12.0).center_y().justify_between().border_sides([1.0, 0.0, 0.0, 0.0], i.border).child(
                row().gap(4.0).center_y().child(text("Didn't finish?").font(sans(size::SM, 400.0)).color(i.muted)).child(open_again),
            );
        if a.oauth_url.is_some() {
            bar = bar.child(parts::copy_button(i, "copy-oauth", "Copy the sign-in link", s.copied, None, Size::Sm).on_press_tx(
                |s: &mut AppState, tx: &mut Tx| {
                    if let Some(url) = s.add.oauth_url.clone() {
                        tx.copy(url);
                        s.copied = true;
                        s.fx.copied_at = Some(tx.clock());
                    }
                },
            ));
        }
        card = card.child(bar);
    }
    let cta_label = a.oauth_consent_needed.as_ref().map(|c| c.action_label).unwrap_or("Sign in with Google");
    let go = if a.busy {
        button(i, "cancel-oauth", "Cancel", Some("esc"), Tone::Ghost, Size::Md).on_press(cancel_google)
    } else {
        button(i, "connect", cta_label, Some("↵"), Tone::Ink, Size::Md).on_press_tx(start_google).default_button()
    };
    let mut view = col()
        .w_full()
        .max_w(600.0)
        .child(
            row()
                .gap(12.0)
                .center_y()
                .child(badge(i, ProviderChoice::Gmail).size(32.0, 32.0))
                .child(label("Gmail / Google Workspace · Gmail API", i.muted)),
        )
        .child(text("Connect Gmail").font(mono(size::XXL).tracking(-0.48)).color(i.ink).mt(16.0))
        .child(
            text("Penmail talks to Google directly from this Mac; your mail never touches Pentelic servers.")
                .font(sans(size::MD, 400.0))
                .color(i.muted)
                .mt(6.0)
                .wrap(),
        )
        .child(card)
        .child(
            row()
                .mt(22.0)
                .w_full()
                .justify_between()
                .center_y()
                .child(button(i, "back", "Back", None, Tone::Quiet, Size::Md).ml(-16.0).on_press(back_from_google))
                .child(go),
        );
    if a.busy {
        view = view.on_escape(|s: &mut AppState, _: &mut Tx| cancel_google(s));
    }
    view
}

/// Microsoft: browser PKCE sign-in with optional email prefill, cancel/restart, and abandonment prompt.
fn microsoft(s: &AppState, i: &Ink) -> El {
    let a = &s.add;
    let state_line = match (&a.error, a.busy, &a.note) {
        (Some(e), _, _) => row()
            .gap(8.0)
            .center_y()
            .child(el().size(6.0, 6.0).radius(3.0).fill(i.danger))
            .child(text(e.clone()).font(mono(size::XS)).color(i.danger).wrap().grow(1.0)),
        (None, true, _) => {
            row().gap(8.0).center_y().child(crate::ui::parts::spinner("add-busy", crate::ui::parts::Spin::Sm, i.accent)).child(
                text(if a.oauth_received { "finishing sign-in with Microsoft" } else { "waiting for Microsoft in your browser" })
                    .font(mono(size::XS))
                    .color(i.accent),
            )
        }
        (None, false, Some(n)) => row()
            .key("oauth-note")
            .gap(8.0)
            .center_y()
            .child(el().size(6.0, 6.0).radius(3.0).fill(i.muted))
            .child(text(n.clone()).font(mono(size::XS)).color(i.muted).wrap().grow(1.0)),
        (None, false, None) => row()
            .gap(8.0)
            .center_y()
            .child(el().size(6.0, 6.0).radius(3.0).fill(i.icon))
            .child(text("nothing sent yet").font(mono(size::XS)).color(i.muted)),
    };
    let mut status_section = col().w_full().mt(8.0).pt(10.0).border_sides([1.0, 0.0, 0.0, 0.0], i.border).child(state_line);
    if a.busy && !a.oauth_received && a.oauth_abandoned {
        status_section = status_section.child(
            row()
                .key("oauth-abandoned")
                .mt(12.0)
                .w_full()
                .py(12.0)
                .px(14.0)
                .gap(12.0)
                .fill(i.subtle)
                .border(1.0, i.border)
                .enter(motion::rise(4.0), motion::PANE)
                .child(el().pin(Some(0.0), Some(0.0), None, Some(0.0)).w(2.0).fill(i.accent))
                .child(
                    col()
                        .grow(1.0)
                        .gap(10.0)
                        .child(
                            text("Still signing in? If you closed the browser, cancel or open Microsoft again.")
                                .font(sans(size::SM, 400.0).lh(18.0))
                                .color(i.text)
                                .wrap(),
                        )
                        .child(
                            row()
                                .gap(8.0)
                                .center_y()
                                .child(
                                    button(i, "abandoned-cancel", "Cancel", None, Tone::Quiet, Size::Sm)
                                        .ml(-12.0)
                                        .on_press(cancel_microsoft),
                                )
                                .child(
                                    button(i, "abandoned-open-again", "Open again", None, Tone::Ghost, Size::Sm)
                                        .on_press_tx(restart_microsoft),
                                ),
                        ),
                ),
        );
    }
    let line = |l: &str, v: &str| {
        row()
            .w_full()
            .h(22.0)
            .center_y()
            .child(text(l.to_owned()).font(mono(size::XS)).color(i.muted).w(180.0))
            .child(text(v.to_owned()).font(mono(size::XS)).color(i.emphasis).grow(1.0).truncate())
    };
    let mut card = col()
        .mt(22.0)
        .w_full()
        .fill(i.surface)
        .border(1.0, i.border)
        .border_layout()
        .child(col().w_full().py(22.0).px(24.0).gap(18.0).border_sides([0.0, 0.0, 1.0, 0.0], i.border).child(field(
            i,
            "email",
            "Email address (optional)",
            &a.email,
            "you@contoso.example",
            Some("Prefills the Microsoft sign-in page."),
            false,
            |s| &mut s.add.email,
        )))
        .child(
            col()
                .w_full()
                .pt(16.0)
                .pb(18.0)
                .px(24.0)
                .fill(i.bg)
                .child(
                    row()
                        .w_full()
                        .mb(10.0)
                        .justify_between()
                        .child(label("Connection", i.muted))
                        .child(text("direct from this Mac").font(mono(size::XS)).color(i.muted)),
                )
                .child(line("Sign-in", "Microsoft, in your browser (no password here)"))
                .child(line("Access", "Mail, send, mailbox settings, your profile"))
                .child(line("Token", "macOS Keychain · this Mac only"))
                .child(line("New mail", "checked every 60 s while Penmail is open"))
                .child(status_section),
        );
    if a.busy {
        let open_again = row()
            .key("open-microsoft-again")
            .role("button")
            .label("Open Microsoft again")
            .focusable(true)
            .gap(5.0)
            .center_y()
            .px(4.0)
            .py(2.0)
            .hover_fill(i.subtle)
            .focus_ring(2.0, 2.0, i.accent)
            .on_press_tx(restart_microsoft)
            .child(text("Open Microsoft again").font(sans(size::SM, 500.0)).color(i.accent))
            .child(icon(&icons::EXTERNAL, 13.0).color(i.accent));
        let mut bar =
            row().w_full().py(12.0).px(24.0).gap(12.0).center_y().justify_between().border_sides([1.0, 0.0, 0.0, 0.0], i.border).child(
                row().gap(4.0).center_y().child(text("Didn't finish?").font(sans(size::SM, 400.0)).color(i.muted)).child(open_again),
            );
        if a.oauth_url.is_some() {
            bar = bar.child(parts::copy_button(i, "copy-oauth", "Copy the sign-in link", s.copied, None, Size::Sm).on_press_tx(
                |s: &mut AppState, tx: &mut Tx| {
                    if let Some(url) = s.add.oauth_url.clone() {
                        tx.copy(url);
                        s.copied = true;
                        s.fx.copied_at = Some(tx.clock());
                    }
                },
            ));
        }
        card = card.child(bar);
    }
    let go = if a.busy {
        button(i, "cancel-oauth", "Cancel", Some("esc"), Tone::Ghost, Size::Md).on_press(cancel_microsoft)
    } else {
        button(i, "connect", "Sign in with Microsoft", Some("↵"), Tone::Ink, Size::Md).on_press_tx(start_microsoft).default_button()
    };
    let mut view = col()
        .w_full()
        .max_w(600.0)
        .child(row().gap(12.0).center_y().child(badge(i, ProviderChoice::Microsoft).size(32.0, 32.0)).child(label("Microsoft 365 / Outlook · Microsoft Graph", i.muted)))
        .child(text("Sign in to Microsoft").font(mono(size::XXL).tracking(-0.48)).color(i.ink).mt(16.0))
        .child(
            text("Works with Microsoft 365 work and school accounts and with Outlook.com. Penmail talks to Microsoft from this Mac; your mail never touches Pentelic servers.")
                .font(sans(size::MD, 400.0))
                .color(i.muted)
                .mt(6.0)
                .wrap(),
        )
        .child(card)
        .child(
            row()
                .mt(22.0)
                .w_full()
                .justify_between()
                .center_y()
                .child(button(i, "back", "Back", None, Tone::Quiet, Size::Md).ml(-16.0).on_press(back_from_microsoft))
                .child(go),
        );
    if a.busy {
        view = view.on_escape(|s: &mut AppState, _: &mut Tx| cancel_microsoft(s));
    }
    view
}

fn resend_selected_addresses(a: &crate::state::AddAccount) -> Vec<String> {
    let from_domains = a.resend.enabled_addresses();
    if !from_domains.is_empty() {
        return from_domains;
    }
    let mut out = Vec::new();
    let primary = a.email.text.trim();
    if pm_core::compose::valid_email(primary) {
        out.push(primary.to_owned());
    }
    if let Ok(extra) = pm_core::compose::parse_addresses(&a.aliases.text) {
        for x in extra {
            if !out.iter().any(|e| e.eq_ignore_ascii_case(&x.email)) {
                out.push(x.email);
            }
        }
    }
    out
}

fn resend_ready(a: &crate::state::AddAccount) -> bool {
    !a.busy && !a.resend.loading && a.password.text.trim().starts_with("re_") && !resend_selected_addresses(a).is_empty()
}

fn submit_resend(s: &mut AppState) {
    if !resend_ready(&s.add) {
        return;
    }
    let mut addrs = resend_selected_addresses(&s.add);
    if addrs.is_empty() {
        return;
    }
    let email = addrs.remove(0);
    s.add.busy = true;
    s.add.error = None;
    crate::worker::add_resend_account(crate::worker::NewResend { email, aliases: addrs, key: s.add.password.text.trim().to_owned() });
}

fn check_resend_dns(s: &mut AppState, domain_idx: usize) {
    let Some(card) = s.add.resend.domains.get_mut(domain_idx) else { return };
    if card.checking_dns {
        return;
    }
    if s.sample {
        card.show_records = !card.show_records;
        return;
    }
    let key = s.add.password.text.trim().to_owned();
    if !key.starts_with("re_") {
        return;
    }
    card.checking_dns = true;
    card.dns_error = None;
    let id = card.domain.id.clone();
    let seq = s.add.resend.seq;
    crate::worker::verify_resend_domain(key, id, seq);
}

fn commit_custom_resend_address(s: &mut AppState, domain_idx: usize) {
    let raw = s.add.resend.new_addr.text.trim().to_ascii_lowercase();
    let Some(card) = s.add.resend.domains.get_mut(domain_idx) else { return };
    if raw.is_empty() {
        s.add.resend.adding_for = None;
        return;
    }
    let full = if raw.contains('@') { raw } else { format!("{raw}@{}", card.domain.name) };
    if !pm_core::compose::valid_email(&full) {
        return;
    }
    if !card.addresses.iter().any(|a| a.email.eq_ignore_ascii_case(&full)) {
        let hue = ((s.accounts.len() + card.addresses.len() + 4) % 8) as u8;
        card.addresses.push(ResendAddress { email: full, note: "Inbound & replies".into(), hue, enabled: true });
    }
    s.add.resend.new_addr = rune::TextEdit::new("");
    s.add.resend.adding_for = None;
}

/// Resend Inboxes (`onboarding-05-resend-inboxes`): API key with reveal toggle, account domains
/// with verification status, per-address toggles, and "Check DNS" with per-record results.
fn resend(s: &AppState, i: &Ink) -> El {
    let a = &s.add;
    let rs = &a.resend;
    let domain_count = rs.domains.len();
    let total_addrs = rs.total_addresses();
    let enabled_addrs = rs.enabled_addresses().len();

    let key_hint = if rs.loading {
        "Verifying API key and fetching domains…"
    } else {
        rs.permissions_hint.as_deref().unwrap_or("Create one in Resend › API Keys with Sending and Receiving access.")
    };

    let mut key_block = col().w_full().py(20.0).px(24.0).gap(10.0).border_sides([0.0, 0.0, 1.0, 0.0], i.border).child(field_mono(
        i,
        "password",
        "Resend API key",
        &a.password,
        "re_••••••••••••••••••••••••••••8f2a",
        Some(key_hint),
        true,
        |s| &mut s.add.password,
    ));
    if let Some(err) = a.error.as_ref().or(rs.error.as_ref()) {
        key_block = key_block.child(
            row()
                .gap(8.0)
                .center_y()
                .child(el().size(6.0, 6.0).radius(3.0).fill(i.danger))
                .child(text(err.clone()).font(mono(size::XS)).color(i.danger).wrap().grow(1.0)),
        );
    }

    let sync_right: El = if rs.loading {
        row()
            .gap(6.0)
            .center_y()
            .child(parts::spinner("resend-spin", parts::Spin::Sm, i.accent))
            .child(text("fetching domains…").font(mono(size::XS)).color(i.accent))
    } else if rs.verified {
        row()
            .gap(6.0)
            .center_y()
            .child(parts::dot(i.success, Some(motion::PULSE_CHECK)))
            .child(text(rs.synced_label.as_deref().unwrap_or("synced just now")).font(mono(size::XS)).color(i.muted))
    } else {
        text("enter key to load domains").font(mono(size::XS)).color(i.muted)
    };

    let mut domains_col = col().w_full().pt(18.0).pb(20.0).px(24.0).fill(i.bg).border_sides([0.0, 0.0, 1.0, 0.0], i.border).child(
        row().w_full().mb(12.0).justify_between().center_y().child(label("Domains on your Resend account", i.muted)).child(sync_right),
    );

    if rs.domains.is_empty() && !rs.loading {
        domains_col = domains_col.child(
            row().w_full().py(18.0).px(16.0).fill(i.surface).border(1.0, i.border).child(
                text("Paste a Resend API key above to list your domains and pick inbound addresses.")
                    .font(sans(size::SM, 400.0))
                    .color(i.muted)
                    .wrap(),
            ),
        );
    }

    for (d_idx, card) in rs.domains.iter().enumerate() {
        let mut box_el = col()
            .key(format!("resend-domain-{d_idx}"))
            .w_full()
            .mt(if d_idx > 0 { 10.0 } else { 0.0 })
            .fill(i.surface)
            .border(1.0, i.border)
            .border_layout();

        if card.domain.is_verified() {
            let header = row()
                .w_full()
                .h(38.0)
                .px(14.0)
                .justify_between()
                .center_y()
                .fill(i.subtle)
                .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                .child(
                    row()
                        .gap(8.0)
                        .center_y()
                        .child(icon(&icons::GLOBE, 14.0).color(i.muted))
                        .child(text(card.domain.name.clone()).font(mono(size::SM)).color(i.ink))
                        .child(text(card.domain.region.clone()).font(mono(size::XS)).color(i.muted)),
                )
                .child(
                    row()
                        .gap(6.0)
                        .center_y()
                        .child(
                            icon(&icons::CHECK, 13.0)
                                .key(format!("resend-verified-chk-{d_idx}"))
                                .color(i.success)
                                .enter(rune::Transition::scale(0.8), motion::ROW),
                        )
                        .child(text(card.domain.verified_label()).font(mono(size::XS)).color(i.success)),
                );
            box_el = box_el.child(header);

            let addr_len = card.addresses.len();
            for (a_idx, addr) in card.addresses.iter().enumerate() {
                let is_last = a_idx + 1 == addr_len && rs.adding_for.as_deref() != Some(card.domain.id.as_str());
                let dot_el = if addr.enabled { account_dot(addr.hue, 8.0) } else { el().size(8.0, 8.0).radius(4.0).fill(i.border_strong) };
                let note_text = if addr.enabled { addr.note.as_str() } else { "Not synced" };
                let row_el = row()
                    .key(format!("resend-addr-{d_idx}-{a_idx}"))
                    .w_full()
                    .h(44.0)
                    .px(14.0)
                    .gap(12.0)
                    .justify_between()
                    .center_y()
                    .fill(i.surface)
                    .hover_fill(i.hover)
                    .border_sides([0.0, 0.0, if is_last { 0.0 } else { 1.0 }, 0.0], i.border)
                    .child(
                        row()
                            .gap(10.0)
                            .center_y()
                            .grow(1.0)
                            .min_w(0.0)
                            .child(dot_el)
                            .child(
                                text(addr.email.clone())
                                    .font(mono(size::SM))
                                    .color(if addr.enabled { i.ink } else { i.muted })
                                    .min_w(184.0),
                            )
                            .child(text(note_text).font(sans(size::XS, 400.0)).color(i.muted).truncate()),
                    )
                    .child(toggle(i, &format!("resend-toggle-{d_idx}-{a_idx}"), &addr.email, addr.enabled).on_press(
                        move |s: &mut AppState| {
                            if let Some(d) = s.add.resend.domains.get_mut(d_idx)
                                && let Some(ad) = d.addresses.get_mut(a_idx)
                            {
                                ad.enabled = !ad.enabled;
                            }
                        },
                    ));
                box_el = box_el.child(row_el);
            }

            if rs.adding_for.as_deref() == Some(card.domain.id.as_str()) {
                let dom = card.domain.name.clone();
                let add_row = row()
                    .key(format!("resend-add-row-{d_idx}"))
                    .w_full()
                    .h(44.0)
                    .px(14.0)
                    .gap(8.0)
                    .center_y()
                    .fill(i.bg)
                    .child(
                        rune::text_input(&rs.new_addr, mono(size::XS))
                            .single_line()
                            .key(format!("resend-new-addr-{d_idx}"))
                            .label("New Resend address")
                            .placeholder(format!("team@{dom}"), i.muted)
                            .caret_color(i.accent)
                            .color(i.ink)
                            .grow(1.0)
                            .px(10.0)
                            .py(6.0)
                            .fill(i.subtle)
                            .border(1.0, i.border)
                            .focus_border(i.accent)
                            .on_edit(|s: &mut AppState| &mut s.add.resend.new_addr),
                    )
                    .child(
                        button(i, &format!("resend-add-save-{d_idx}"), "Add", None, Tone::Ink, Size::Sm)
                            .on_press(move |s: &mut AppState| commit_custom_resend_address(s, d_idx)),
                    )
                    .child(button(i, &format!("resend-add-cancel-{d_idx}"), "Cancel", None, Tone::Quiet, Size::Sm).on_press(
                        |s: &mut AppState| {
                            s.add.resend.adding_for = None;
                            s.add.resend.new_addr = rune::TextEdit::new("");
                        },
                    ));
                box_el = box_el.child(add_row);
            }
        } else {
            let status_color = if card.domain.status.is_failed() { i.danger } else { i.warning };
            let status_icon = if card.domain.status.is_failed() { &icons::ALERT } else { &icons::CLOCK };
            let check_btn = if card.checking_dns {
                button_loading(i, &format!("check-dns-{d_idx}"), "Checking…", Tone::Ghost, Size::Sm)
            } else {
                button(i, &format!("check-dns-{d_idx}"), "Check DNS", None, Tone::Ghost, Size::Sm)
                    .on_press(move |s: &mut AppState| check_resend_dns(s, d_idx))
            };
            let header = row()
                .w_full()
                .h(44.0)
                .px(14.0)
                .justify_between()
                .center_y()
                .child(
                    row()
                        .gap(10.0)
                        .center_y()
                        .min_w(0.0)
                        .child(icon(&icons::GLOBE, 14.0).color(i.muted))
                        .child(text(card.domain.name.clone()).font(mono(size::SM)).color(i.emphasis))
                        .child(text(card.domain.pending_reason()).font(sans(size::XS, 400.0)).color(i.muted).truncate()),
                )
                .child(
                    row()
                        .gap(12.0)
                        .center_y()
                        .child(
                            row()
                                .gap(6.0)
                                .center_y()
                                .child(icon(status_icon, 13.0).color(status_color))
                                .child(text(card.domain.status.label()).font(mono(size::XS)).color(status_color)),
                        )
                        .child(check_btn),
                );
            box_el = box_el.child(header);

            if card.show_records && !card.domain.records.is_empty() {
                let mut rec_box = col()
                    .key(format!("resend-records-{d_idx}"))
                    .w_full()
                    .py(10.0)
                    .px(14.0)
                    .gap(4.0)
                    .fill(i.bg)
                    .border_sides([1.0, 0.0, 0.0, 0.0], i.border);
                for (r_idx, rec) in card.domain.records.iter().enumerate() {
                    let (st_icon, st_color, st_text) = if rec.is_verified() {
                        (&icons::CHECK, i.success, "verified")
                    } else if rec.is_failed() {
                        (&icons::ALERT, i.danger, rec.status.as_str())
                    } else {
                        (&icons::CLOCK, i.warning, if rec.status == "not_started" { "missing" } else { rec.status.as_str() })
                    };
                    let rec_row = row()
                        .key(format!("resend-rec-{d_idx}-{r_idx}"))
                        .w_full()
                        .h(24.0)
                        .gap(12.0)
                        .center_y()
                        .child(text(format!("{} · {}", rec.record, rec.kind)).font(mono(size::XS)).color(i.muted).w(116.0).truncate())
                        .child(
                            text(if rec.name.is_empty() { rec.value.clone() } else { rec.name.clone() })
                                .font(mono(size::XS))
                                .color(i.emphasis)
                                .grow(1.0)
                                .truncate(),
                        )
                        .child(
                            row()
                                .w(116.0)
                                .gap(6.0)
                                .center_y()
                                .child(icon(st_icon, 12.0).color(st_color))
                                .child(text(st_text).font(mono(size::XS)).color(st_color).truncate()),
                        )
                        .enter(motion::rise(4.0), motion::ROW)
                        .enter_delay(r_idx as f32 * 0.04);
                    rec_box = rec_box.child(rec_row);
                }
                box_el = box_el.child(rec_box);
            }

            if let Some(err) = &card.dns_error {
                box_el = box_el.child(
                    row()
                        .w_full()
                        .py(8.0)
                        .px(14.0)
                        .gap(8.0)
                        .center_y()
                        .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
                        .child(el().size(6.0, 6.0).radius(3.0).fill(i.danger))
                        .child(text(err.clone()).font(mono(size::XS)).color(i.danger).wrap()),
                );
            }
        }

        domains_col = domains_col.child(box_el.enter(motion::rise(4.0), motion::ROW).enter_delay(d_idx as f32 * 0.05));
    }

    let outbound =
        row().w_full().py(14.0).px(24.0).gap(12.0).fill(i.surface).child(icon(&icons::SEND, 15.0).color(i.emphasis).mt(2.0)).child(
            rune::rich(
                "Replies send through the Resend API from the address each message arrived at. No SMTP setup needed.",
                vec![rune::Span::new(25, 35).mono().size(size::XS).color(i.emphasis)],
            )
            .font(sans(size::SM, 400.0).lh(19.0))
            .color(i.text)
            .wrap()
            .grow(1.0)
            .min_w(0.0),
        );

    let card =
        col().mt(20.0).w_full().fill(i.surface).border(1.0, i.border).border_layout().child(key_block).child(domains_col).child(outbound);

    let connect_label = if a.busy {
        "Connecting…".to_owned()
    } else if enabled_addrs == 1 {
        "Connect 1 inbox".to_owned()
    } else if enabled_addrs > 1 {
        format!("Connect {enabled_addrs} inboxes")
    } else {
        "Connect Resend".to_owned()
    };
    let go = button(i, "connect", &connect_label, Some("↵"), Tone::Ink, Size::Md);
    let go = if resend_ready(a) {
        go.on_press(submit_resend).default_button()
    } else {
        crate::ui::tooltip::disabled(go, "Enter an API key and select a sending domain first")
    };

    let mut header = row().w_full().justify_between().center_y().child(
        row()
            .gap(12.0)
            .center_y()
            .child(provider_badge(i, ProviderChoice::Resend, ProviderBadgeSize::Md))
            .child(label("Resend Inboxes · API", i.muted)),
    );
    if domain_count > 0 {
        header = header.child(
            text(format!(
                "{domain_count} domain{} · {total_addrs} address{}",
                if domain_count == 1 { "" } else { "s" },
                if total_addrs == 1 { "" } else { "es" }
            ))
            .font(mono(size::XS))
            .color(i.muted),
        );
    }

    let mut right_foot = row().gap(14.0).center_y();
    if total_addrs > 0 {
        right_foot = right_foot
            .child(text(format!("{enabled_addrs} of {total_addrs} inbound addresses enabled")).font(mono(size::XS)).color(i.muted));
    }
    right_foot = right_foot.child(go);

    col()
        .w_full()
        .max_w(660.0)
        .child(header)
        .child(text("Connect Resend Inboxes").font(mono(size::XXL).tracking(-0.48)).color(i.ink).mt(14.0))
        .child(
            text("Paste a Resend API key to fetch verified domains and choose which addresses to sync.")
                .font(sans(size::MD, 400.0))
                .color(i.muted)
                .mt(6.0)
                .wrap(),
        )
        .child(card)
        .child(
            row()
                .mt(20.0)
                .w_full()
                .justify_between()
                .center_y()
                .child(button(i, "back", "Back", None, Tone::Quiet, Size::Md).ml(-16.0).on_press(|s: &mut AppState| {
                    if !s.add.busy {
                        s.add.form = false;
                        s.add.error = None;
                    }
                }))
                .child(right_foot),
        )
}

pub(crate) fn form(s: &AppState, i: &Ink) -> El {
    if s.add.choice == ProviderChoice::Microsoft {
        return microsoft(s, i);
    }
    if s.add.choice == ProviderChoice::Gmail {
        return google(s, i);
    }
    if s.add.choice == ProviderChoice::Resend {
        return resend(s, i);
    }
    let a = &s.add;
    let p = a.choice;
    let email = a.email.text.trim();
    let settings = a.settings();
    let mut card = col().mt(22.0).w_full().fill(i.surface).border(1.0, i.border).border_layout();

    let inputs = col()
        .w_full()
        .py(if a.advanced { 16.0 } else { 22.0 })
        .px(24.0)
        .gap(if a.advanced { 12.0 } else { 18.0 })
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(field(i, "email", "Email address", &a.email, "me@alexrivera.example", a.discover.mx_hint.as_deref(), false, |s| {
            &mut s.add.email
        }))
        .child(field(
            i,
            "password",
            if p == ProviderChoice::Proton { "Bridge password" } else { "App password" },
            &a.password,
            "••••••••••••••••",
            Some(p.password_hint()),
            true,
            |s| &mut s.add.password,
        ));
    card = card.child(inputs);

    // Autodiscovery / Connection test log (3-column grid: 168px / 1fr / 104px, 26px rows).
    let log_title = match a.discover.mode {
        LogMode::Discover => "Autodiscovery log",
        LogMode::Test => "Connection test",
    };
    let steps = &a.discover.steps;
    let total_steps = steps.len();
    let ok_steps = steps.iter().filter(|st| st.status == StepStatus::Ok).count();
    let any_fail = steps.iter().any(|st| st.status == StepStatus::Fail);

    let log_badge: El = if a.discover.running {
        row()
            .gap(6.0)
            .center_y()
            .child(parts::spinner("disc-spin", parts::Spin::Sm, i.accent))
            .child(text("checking…").font(mono(size::XS)).color(i.accent))
    } else if total_steps > 0 {
        let color = if any_fail {
            i.danger
        } else if ok_steps == total_steps {
            i.success
        } else {
            i.muted
        };
        let mut r = row().gap(6.0).center_y();
        if ok_steps == total_steps && !any_fail {
            r = r.child(icon(&icons::CHECK, 13.0).key("log-hdr-chk").color(i.success).enter(rune::Transition::scale(0.8), motion::ROW));
        } else if any_fail {
            r = r.child(icon(&icons::ALERT, 13.0).color(i.danger));
        }
        r.child(text(format!("{ok_steps} of {total_steps} verified")).font(mono(size::XS)).color(color))
    } else {
        text("direct from this Mac").font(mono(size::XS)).color(i.muted)
    };

    let mut log_rows = col().w_full().gap(4.0);
    if !steps.is_empty() {
        for (k, st) in steps.iter().enumerate() {
            let status_cell: El = match st.status {
                StepStatus::Ok => row()
                    .w(116.0)
                    .gap(6.0)
                    .center_y()
                    .child(
                        icon(&icons::CHECK, 13.0)
                            .key(format!("log-chk-{k}"))
                            .color(i.success)
                            .enter(rune::Transition::scale(0.8), motion::ROW),
                    )
                    .child(text(st.detail.clone()).font(mono(size::XS)).color(i.success)),
                StepStatus::Pending => row()
                    .w(116.0)
                    .gap(6.0)
                    .center_y()
                    .child(parts::spinner(&format!("step-spin-{k}"), parts::Spin::Sm, i.accent))
                    .child(text(st.detail.clone()).font(mono(size::XS)).color(i.accent)),
                StepStatus::Fail => row()
                    .w(116.0)
                    .gap(6.0)
                    .center_y()
                    .child(icon(&icons::ALERT, 13.0).color(i.danger))
                    .child(text(st.detail.clone()).font(mono(size::XS)).color(i.danger).truncate()),
                StepStatus::Skip => row().w(116.0).gap(6.0).center_y().child(text(st.detail.clone()).font(mono(size::XS)).color(i.muted)),
            };
            let r = row()
                .key(format!("log-row-{k}"))
                .w_full()
                .h(26.0)
                .gap(12.0)
                .center_y()
                .child(text(st.label.clone()).font(mono(size::XS)).color(i.muted).w(152.0).truncate())
                .child(
                    text(st.value.clone())
                        .font(mono(size::XS))
                        .color(if st.status == StepStatus::Fail { i.danger } else { i.emphasis })
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                )
                .child(status_cell)
                .enter(motion::rise(4.0), motion::ROW)
                .enter_delay(k as f32 * 0.04);
            log_rows = log_rows.child(r);
        }
    } else {
        let (imap, smtp) = match &settings {
            Some(st) => (format!("{}:{}", st.imap.host, st.imap.port), format!("{}:{}", st.smtp.host, st.smtp.port)),
            None => ("enter email to detect".into(), "enter email to detect".into()),
        };
        let tls = |sec: Option<pm_core::Security>| match sec {
            Some(pm_core::Security::Tls) => "TLS",
            Some(pm_core::Security::StartTls) => "STARTTLS",
            Some(pm_core::Security::Plain) => "plain",
            None => "",
        };
        let fallback_row = |l: &str, v: String, ok: &str| {
            row()
                .w_full()
                .h(26.0)
                .gap(12.0)
                .center_y()
                .child(text(l.to_owned()).font(mono(size::XS)).color(i.muted).w(168.0))
                .child(text(v).font(mono(size::XS)).color(i.emphasis).grow(1.0).truncate())
                .child(text(ok.to_owned()).font(mono(size::XS)).color(i.muted).w(104.0))
        };
        log_rows = log_rows
            .child(fallback_row("IMAP", imap, tls(settings.as_ref().map(|s| s.imap.security))))
            .child(fallback_row("SMTP", smtp, tls(settings.as_ref().map(|s| s.smtp.security))))
            .child(fallback_row("IMAP CAPABILITY", "pending lookup".into(), ""));
    }

    let state_left: El = match (&a.error, a.busy, a.discover.running) {
        (Some(e), _, _) => row()
            .gap(8.0)
            .center_y()
            .child(el().size(6.0, 6.0).radius(3.0).fill(i.danger))
            .child(text(e.clone()).font(mono(size::XS)).color(i.danger).wrap().grow(1.0)),
        (None, true, _) => row()
            .gap(8.0)
            .center_y()
            .child(parts::spinner("add-busy", parts::Spin::Sm, i.accent))
            .child(text("connecting · checking the password").font(mono(size::XS)).color(i.accent)),
        (None, false, true) => row().gap(8.0).center_y().child(parts::spinner("disc-foot-spin", parts::Spin::Sm, i.accent)).child(
            text(if a.discover.mode == LogMode::Test {
                "testing IMAP and SMTP credentials…"
            } else {
                "resolving mail servers and TLS…"
            })
            .font(mono(size::XS))
            .color(i.accent),
        ),
        (None, false, false) if a.discover.test_ok => row()
            .gap(8.0)
            .center_y()
            .child(parts::dot(i.success, Some(motion::PULSE_CHECK)))
            .child(text("authenticated · IMAP & SMTP verified").font(mono(size::XS)).color(i.muted)),
        (None, false, false) if a.discover.tls_verified => row()
            .gap(8.0)
            .center_y()
            .child(parts::dot(i.success, Some(motion::PULSE_CHECK)))
            .child(text("tls verified · ready to authenticate").font(mono(size::XS)).color(i.muted)),
        (None, false, false) => row()
            .gap(8.0)
            .center_y()
            .child(el().size(6.0, 6.0).radius(3.0).fill(i.icon))
            .child(text("ready to connect · nothing sent yet").font(mono(size::XS)).color(i.muted)),
    };
    let mut state_bar = row().w_full().justify_between().center_y().child(state_left);
    if let Some(ms) = a.discover.elapsed_ms {
        state_bar = state_bar.child(text(format!("{ms}ms")).font(mono(size::XS)).color(i.muted));
    }

    card = card.child(
        col()
            .w_full()
            .pt(16.0)
            .pb(18.0)
            .px(24.0)
            .fill(i.bg)
            .child(row().w_full().mb(10.0).justify_between().center_y().child(label(log_title, i.muted)).child(log_badge))
            .child(log_rows)
            .child(el().w_full().h(1.0).fill(i.border).mt(8.0).mb(10.0))
            .child(state_bar),
    );

    // Collapsible advanced server settings (collapsed by default per onboarding-04).
    let adv_summary = settings
        .as_ref()
        .map(|s| {
            let sec = match s.imap.security {
                pm_core::Security::Tls => "TLS",
                pm_core::Security::StartTls => "STARTTLS",
                pm_core::Security::Plain => "plain",
            };
            format!("{} · {} · {sec}", s.imap.port, s.smtp.port)
        })
        .unwrap_or_else(|| "993 · 465 · TLS".into());
    card = card.child(
        row()
            .key("advanced")
            .role("button")
            .label("Advanced server settings")
            .focusable(true)
            .w_full()
            .h(42.0)
            .px(24.0)
            .gap(8.0)
            .center_y()
            .fill(i.surface)
            .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
            .hover_fill(i.hover)
            .on_press(|s: &mut AppState| s.add.advanced = !s.add.advanced)
            .child(icon(if a.advanced { &icons::CHEVRON_DOWN } else { &icons::CHEVRON_RIGHT }, 14.0).color(i.muted))
            .child(text("Advanced server settings").font(mono(size::XS)).color(i.emphasis).grow(1.0))
            .child(text(adv_summary).font(mono(size::XS)).color(i.muted)),
    );

    if a.advanced {
        let domain =
            email.rsplit_once('@').map(|(_, d)| d.to_owned()).filter(|d| !d.is_empty()).unwrap_or_else(|| "lakeside.example".into());
        let host_port = |key_h: &'static str,
                         key_p: &'static str,
                         l: &'static str,
                         h: &rune::TextEdit,
                         pt: &rune::TextEdit,
                         ah: fn(&mut AppState) -> &mut rune::TextEdit,
                         ap: fn(&mut AppState) -> &mut rune::TextEdit,
                         ph: String| {
            row()
                .w_full()
                .gap(12.0)
                .child(field(i, key_h, l, h, &ph, None, false, ah).grow(1.0))
                .child(field(i, key_p, "Port", pt, "993", None, false, ap).w(96.0))
        };
        card = card.child(
            col()
                .key("advanced-fields")
                .w_full()
                .py(14.0)
                .px(24.0)
                .gap(10.0)
                .fill(i.surface)
                .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
                .child(host_port(
                    "imap-host",
                    "imap-port",
                    "IMAP server",
                    &a.imap_host,
                    &a.imap_port,
                    |s| {
                        s.add.discover.manual_override = true;
                        &mut s.add.imap_host
                    },
                    |s| {
                        s.add.discover.manual_override = true;
                        s.add.imap_security = None;
                        &mut s.add.imap_port
                    },
                    format!("imap.{domain}"),
                ))
                .child(host_port(
                    "smtp-host",
                    "smtp-port",
                    "SMTP server",
                    &a.smtp_host,
                    &a.smtp_port,
                    |s| {
                        s.add.discover.manual_override = true;
                        &mut s.add.smtp_host
                    },
                    |s| {
                        s.add.discover.manual_override = true;
                        s.add.smtp_security = None;
                        &mut s.add.smtp_port
                    },
                    format!("smtp.{domain}"),
                ))
                .child(field(
                    i,
                    "imap-username",
                    "Username (optional)",
                    &a.username,
                    if email.is_empty() { "Defaults to email address" } else { email },
                    None,
                    false,
                    |s| &mut s.add.username,
                )),
        );
    }

    let test_btn = if a.discover.running && a.discover.mode == LogMode::Test {
        button_loading(i, "test-connection", "Testing…", Tone::Ghost, Size::Md)
    } else {
        let b = button(i, "test-connection", "Test connection", None, Tone::Ghost, Size::Md);
        if a.can_submit() && !a.discover.running {
            b.on_press(run_test_connection)
        } else {
            crate::ui::tooltip::disabled(
                b,
                if a.discover.running {
                    "Connection test already in progress"
                } else {
                    "Enter your email, password, and server hosts first"
                },
            )
        }
    };

    let connect_label = if a.busy { "Connecting…".to_owned() } else { format!("Connect {}", short_name(p)) };
    let connect = button(i, "connect", &connect_label, Some("↵"), Tone::Ink, Size::Md);
    let connect = if a.can_submit() {
        connect.on_press(submit).default_button()
    } else {
        crate::ui::tooltip::disabled(connect, "Enter your email, password, and server hosts first")
    };

    let pill_hue = s.accounts.iter().find(|acct| acct.email.eq_ignore_ascii_case(email)).map(|acct| acct.color).unwrap_or(6);
    let mut header = row().w_full().justify_between().center_y().child(
        row().gap(12.0).center_y().child(provider_badge(i, p, ProviderBadgeSize::Md)).child(label(
            if p == ProviderChoice::OtherImap { "Custom server · IMAP / SMTP".to_owned() } else { format!("{} · IMAP / SMTP", p.name()) },
            i.muted,
        )),
    );
    if !email.is_empty() {
        header = header.child(
            row()
                .key("imap-email-pill")
                .h(24.0)
                .px(10.0)
                .gap(8.0)
                .center_y()
                .fill(i.surface)
                .border(1.0, i.border)
                .child(account_dot(pill_hue, 6.0))
                .child(text(email.to_owned()).font(mono(size::XS)).color(i.muted)),
        );
    }

    let subtitle = match p {
        ProviderChoice::Fastmail => "Enter your email and a Fastmail app password. Servers resolve automatically.",
        ProviderChoice::ICloud => "Enter your email and an iCloud app password. Servers resolve automatically.",
        ProviderChoice::Proton => "Enter your Proton address and the bridge password from Proton Mail Bridge on this Mac.",
        ProviderChoice::Yahoo => "Enter your Yahoo email and an app password. Yahoo IMAP and SMTP servers are prefilled.",
        ProviderChoice::Zoho => "Enter your Zoho email and an app password. Zoho IMAP and SMTP servers are prefilled.",
        _ => "Enter your email and an app password. Servers resolve automatically.",
    };

    let form_target = match p {
        ProviderChoice::OtherImap => "your mail server",
        ProviderChoice::Proton => "Proton Bridge",
        _ => short_name(p),
    };

    col()
        .w_full()
        .max_w(600.0)
        .child(header)
        .child(text(format!("Sign in to {form_target}")).font(mono(size::XXL).tracking(-0.48)).color(i.ink).mt(16.0))
        .child(text(subtitle).font(sans(size::MD, 400.0)).color(i.muted).mt(6.0).wrap())
        .child(card)
        .child(
            row()
                .mt(if a.advanced { 14.0 } else { 22.0 })
                .w_full()
                .justify_between()
                .center_y()
                .child(button(i, "back", "Back", None, Tone::Quiet, Size::Md).ml(-16.0).on_press(|s: &mut AppState| {
                    if !s.add.busy {
                        s.add.form = false;
                        s.add.error = None;
                    }
                }))
                .child(row().gap(10.0).center_y().child(test_btn).child(connect)),
        )
}

pub fn sheet(s: &AppState, i: &Ink) -> El {
    let body = if s.add.form { form(s, i).key("add-form") } else { picker(s, i).key("add-picker") };
    let tall = s.add.form && (s.add.advanced || s.add.resend.domains.len() > 2 || s.add.resend.domains.iter().any(|d| d.show_records));
    let mut main = col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .items_center()
        .px(48.0)
        .py(if tall { 16.0 } else { 24.0 })
        .scroll(rune::ScrollSpec { stick_bottom: false });
    if !tall {
        main = main.justify_center();
    }
    main = main.child(body);
    let panel = col()
        .key("add-sheet")
        .role("dialog")
        .label("Add a mailbox")
        .modal(false, |s: &mut AppState| {
            if s.add.form {
                if s.add.choice == ProviderChoice::Microsoft && s.add.busy {
                    cancel_microsoft(s);
                } else if s.add.choice == ProviderChoice::Gmail && s.add.busy {
                    cancel_google(s);
                } else if !s.add.busy {
                    s.add.form = false;
                    s.add.error = None;
                    s.add.note = None;
                    s.add.oauth_consent_needed = None;
                }
            } else {
                close(s);
            }
        })
        .w_full()
        .h_full()
        .fill(i.bg)
        .child(crate::ui::parts::titlebar(i, "Add mailbox", None))
        .child(main)
        .child(crate::ui::parts::status_plain(
            i,
            if s.add.form && s.add.choice == ProviderChoice::Microsoft {
                "Microsoft sign-in token stored in macOS Keychain · Direct to Microsoft Graph"
            } else if s.add.form && s.add.choice == ProviderChoice::Gmail {
                "Google sign-in token stored in macOS Keychain · Direct to Gmail API"
            } else if s.add.form && s.add.choice == ProviderChoice::Resend {
                "API key stored in macOS Keychain · Direct to api.resend.com"
            } else if s.add.form && s.add.choice == ProviderChoice::Proton {
                "Bridge password stored in macOS Keychain · Local Proton Bridge (127.0.0.1)"
            } else if s.add.form {
                "App password stored in macOS Keychain · Direct IMAP/SMTP"
            } else {
                "Direct connections only · Mail never touches Pentelic servers"
            },
            if s.add.form && matches!(s.add.choice, ProviderChoice::Microsoft | ProviderChoice::Gmail) && s.add.busy {
                "esc cancel"
            } else if s.add.form {
                "↵ connect · esc back"
            } else {
                "1-8 select · ↵ continue · esc cancel"
            },
        ));
    // A full-window sheet: it rises in over the inbox (`panein`).
    el().key("add-layer").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).child(crate::motion::pane_in(panel))
}
