//! The "Add a mailbox" sheet over the inbox: provider tiles after "Account · 11 Add account
//! picker" (`agvmTWCw1W`), then the IMAP form after "Onboarding · 04 Manual IMAP". Gmail shows
//! as coming soon; Microsoft and Resend arrive in M2.

use rune::{El, Icon, Key, KeyEvent, Tx, col, el, icon, row, text};

use crate::icons;
use crate::state::{AppState, ProviderChoice};
use crate::theme::{Ink, mono, sans, size};
use crate::ui::parts::{Size, Tone, button, disabled, field, kbd, label};

fn badge(i: &Ink, p: ProviderChoice) -> El {
    let (ic, tint): (&'static Icon, Option<rune::Color>) = match p {
        ProviderChoice::ICloud => (&icons::ICLOUD, Some(i.ink)),
        ProviderChoice::Fastmail => (&icons::MAIL, Some(crate::theme::c("#4C7BF3"))),
        ProviderChoice::OtherImap => (&icons::SERVER, Some(i.emphasis)),
        ProviderChoice::Microsoft => (&icons::MICROSOFT, None),
        ProviderChoice::Resend => (&icons::RESEND, Some(i.ink)),
        ProviderChoice::Gmail => (&icons::GMAIL, None),
    };
    let mut g = icon(ic, 24.0);
    if let Some(t) = tint {
        g = g.color(t);
    }
    row().size(48.0, 48.0).center().fill(i.bg).border(1.0, i.border).child(g)
}

fn tile(s: &AppState, i: &Ink, n: usize, p: ProviderChoice) -> El {
    let selected = s.add.choice == p && p.available();
    let avail = p.available();
    let mut right = row().gap(8.0).center_y();
    if selected {
        right = right.child(row().size(20.0, 20.0).center().fill(i.accent).child(icon(&icons::CHECK, 14.0).color(i.ink)));
    }
    if avail {
        right = right.child(kbd(i, &(n + 1).to_string()));
    }
    let t = col()
        .key(format!("provider-{n}"))
        .role("button")
        .label(format!("{}, {}", p.name(), p.protocol()))
        .focusable(avail)
        .grow(1.0)
        .min_w(0.0)
        .gap(20.0)
        .padding(20.0)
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
    if avail {
        t.on_press(move |s: &mut AppState| choose(s, p)).on_double_press(move |s: &mut AppState| {
            choose(s, p);
            proceed(s);
        })
    } else {
        t.disabled(true)
    }
}

fn choose(s: &mut AppState, p: ProviderChoice) {
    if p.available() {
        s.add.choice = p;
        s.add.error = None;
    }
}

fn proceed(s: &mut AppState) {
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
    crate::worker::add_imap_account(crate::worker::NewImap { email, name: None, settings, password });
}

fn picker_key(s: &mut AppState, ev: &KeyEvent, _: &mut Tx) -> bool {
    if ev.mods.cmd || ev.mods.ctrl || ev.mods.alt {
        return false;
    }
    match &ev.key {
        Key::Text(t) => match t.parse::<usize>() {
            Ok(n @ 1..=6) => {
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
        .mt(32.0)
        .w_full()
        .gap(12.0)
        .child(row().w_full().gap(12.0).child(tile(s, i, 0, p[0])).child(tile(s, i, 1, p[1])).child(tile(s, i, 2, p[2])))
        .child(row().w_full().gap(12.0).child(tile(s, i, 3, p[3])).child(tile(s, i, 4, p[4])).child(tile(s, i, 5, p[5])));
    let note = row()
        .mt(16.0)
        .w_full()
        .py(14.0)
        .px(16.0)
        .gap(12.0)
        .fill(i.subtle)
        .border(1.0, i.border)
        .border_sides([1.0, 1.0, 1.0, 2.0], i.border_strong)
        .child(icon(&icons::ALERT, 16.0).color(i.icon).mt(2.0))
        .child(
            text("Gmail needs Google's security review before we can switch it on. We'll let you know in the app when it's ready. Until then, any address can forward to an IMAP or Microsoft mailbox.")
                .font(sans(size::SM, 400.0).lh(19.0))
                .color(i.text)
                .wrap()
                .grow(1.0),
        );
    let cont =
        button(i, "continue", &format!("Continue with {}", short_name(s.add.choice)), Some("↵"), Tone::Ink, Size::Md).on_press(proceed);
    let footer = row()
        .mt(32.0)
        .pt(20.0)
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
        .max_w(864.0)
        .on_key(picker_key)
        .child(label(eyebrow, i.muted))
        .child(text("Add a mailbox").font(mono(size::XXXL).tracking(-0.64).lh(36.0)).color(i.ink).mt(10.0))
        .child(
            text("Penmail connects from this Mac straight to your provider. Passwords and tokens stay in your Keychain.")
                .font(sans(size::BASE, 400.0))
                .color(i.muted)
                .mt(10.0),
        )
        .child(grid)
        .child(note)
        .child(footer)
}

fn short_name(p: ProviderChoice) -> &'static str {
    match p {
        ProviderChoice::ICloud => "iCloud",
        ProviderChoice::Fastmail => "Fastmail",
        ProviderChoice::OtherImap => "IMAP",
        ProviderChoice::Microsoft => "Microsoft",
        ProviderChoice::Resend => "Resend",
        ProviderChoice::Gmail => "Gmail",
    }
}

fn start_microsoft(s: &mut AppState) {
    if s.add.busy {
        return;
    }
    s.add.busy = true;
    s.add.error = None;
    let hint = s.add.email.text.trim().to_owned();
    crate::worker::add_microsoft_account((!hint.is_empty()).then_some(hint));
}

/// Microsoft: one button that signs in in the browser; nothing to type.
fn microsoft(s: &AppState, i: &Ink) -> El {
    let a = &s.add;
    let state_line = match (&a.error, a.busy) {
        (Some(e), _) => row()
            .gap(8.0)
            .center_y()
            .child(el().size(6.0, 6.0).radius(3.0).fill(i.danger))
            .child(text(e.clone()).font(mono(size::XS)).color(i.danger).wrap().grow(1.0)),
        (None, true) => row()
            .gap(8.0)
            .center_y()
            .child(crate::ui::parts::spinner("add-busy", crate::ui::parts::Spin::Sm, i.accent))
            .child(text("waiting for Microsoft in your browser").font(mono(size::XS)).color(i.accent)),
        (None, false) => row()
            .gap(8.0)
            .center_y()
            .child(el().size(6.0, 6.0).radius(3.0).fill(i.icon))
            .child(text("nothing sent yet").font(mono(size::XS)).color(i.muted)),
    };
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
                .child(row().w_full().mt(8.0).pt(10.0).border_sides([1.0, 0.0, 0.0, 0.0], i.border).child(state_line)),
        );
    if let (true, Some(u)) = (a.busy, &a.oauth_url) {
        let url = u.clone();
        card = card.child(
            row()
                .key("copy-oauth")
                .role("button")
                .label("Copy the sign-in link")
                .focusable(true)
                .w_full()
                .h(42.0)
                .px(24.0)
                .gap(8.0)
                .center_y()
                .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
                .hover_fill(i.subtle)
                .on_press_tx(move |_: &mut AppState, tx: &mut rune::Tx| {
                    tx.copy(url.clone());
                })
                .child(icon(&icons::EXTERNAL, 14.0).color(i.icon))
                .child(text("Browser didn't open? Copy the sign-in link").font(mono(size::XS)).color(i.emphasis)),
        );
    }
    let go_label = if a.busy { "Waiting for Microsoft…" } else { "Sign in with Microsoft" };
    let go = button(i, "connect", go_label, Some("↵"), Tone::Ink, Size::Md);
    let go = if a.busy { disabled(go) } else { go.on_press(start_microsoft).default_button() };
    col()
        .w_full()
        .max_w(600.0)
        .child(row().gap(12.0).center_y().child(badge(i, ProviderChoice::Microsoft).size(32.0, 32.0)).child(label("Outlook / Microsoft 365 · Microsoft Graph", i.muted)))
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
                .child(button(i, "back", "Back", None, Tone::Quiet, Size::Md).on_press(|s: &mut AppState| {
                    if !s.add.busy {
                        s.add.form = false;
                        s.add.error = None;
                    }
                }))
                .child(go),
        )
}

fn resend_ready(a: &crate::state::AddAccount) -> bool {
    !a.busy && pm_core::compose::valid_email(a.email.text.trim()) && a.password.text.trim().starts_with("re_") && resend_aliases(a).is_ok()
}

fn resend_aliases(a: &crate::state::AddAccount) -> Result<Vec<String>, String> {
    Ok(pm_core::compose::parse_addresses(&a.aliases.text)?.into_iter().map(|x| x.email).collect())
}

fn submit_resend(s: &mut AppState) {
    if !resend_ready(&s.add) {
        return;
    }
    let Ok(aliases) = resend_aliases(&s.add) else { return };
    s.add.busy = true;
    s.add.error = None;
    crate::worker::add_resend_account(crate::worker::NewResend {
        email: s.add.email.text.trim().to_owned(),
        aliases,
        key: s.add.password.text.trim().to_owned(),
    });
}

/// Resend Inboxes: an address on the verified domain, more addresses, and an API key with
/// sending and receiving access. After pentelic.ai/docs/connect-resend-inboxes.
fn resend(s: &AppState, i: &Ink) -> El {
    let a = &s.add;
    let state_line = match (&a.error, a.busy) {
        (Some(e), _) => row()
            .gap(8.0)
            .center_y()
            .child(el().size(6.0, 6.0).radius(3.0).fill(i.danger))
            .child(text(e.clone()).font(mono(size::XS)).color(i.danger).wrap().grow(1.0)),
        (None, true) => row()
            .gap(8.0)
            .center_y()
            .child(crate::ui::parts::spinner("add-busy", crate::ui::parts::Spin::Sm, i.accent))
            .child(text("checking the key with Resend").font(mono(size::XS)).color(i.accent)),
        (None, false) => row()
            .gap(8.0)
            .center_y()
            .child(el().size(6.0, 6.0).radius(3.0).fill(i.icon))
            .child(text("ready to connect · nothing sent yet").font(mono(size::XS)).color(i.muted)),
    };
    let line = |l: &str, v: String| {
        row()
            .w_full()
            .h(22.0)
            .center_y()
            .child(text(l.to_owned()).font(mono(size::XS)).color(i.muted).w(180.0))
            .child(text(v).font(mono(size::XS)).color(i.emphasis).grow(1.0).truncate())
    };
    let domain = a
        .email
        .text
        .trim()
        .rsplit_once('@')
        .map(|(_, d)| d.to_owned())
        .filter(|d| !d.is_empty())
        .unwrap_or_else(|| "harbor.example".into());
    let card = col()
        .mt(22.0)
        .w_full()
        .fill(i.surface)
        .border(1.0, i.border)
        .border_layout()
        .child(
            col()
                .w_full()
                .py(22.0)
                .px(24.0)
                .gap(18.0)
                .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                .child(field(i, "email", "Address", &a.email, "hello@harbor.example", None, false, |s| &mut s.add.email))
                .child(field(
                    i,
                    "aliases",
                    "More addresses on this domain",
                    &a.aliases,
                    &format!("alerts@{domain}, support@{domain}"),
                    Some("Optional. Mail to any of them lands here, and replies go out as the address it was sent to."),
                    false,
                    |s| &mut s.add.aliases,
                ))
                .child(field(
                    i,
                    "password",
                    "Resend API key",
                    &a.password,
                    "re_••••••••••••••••",
                    Some("Create one in Resend › API Keys with Sending and Receiving access, limited to this domain."),
                    true,
                    |s| &mut s.add.password,
                )),
        )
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
                .child(line("Receiving", "api.resend.com/emails/receiving".into()))
                .child(line("Sending", "api.resend.com/emails".into()))
                .child(line("API key", "macOS Keychain · this Mac only".into()))
                .child(line("New mail", "checked every 60 s while Penmail is open".into()))
                .child(row().w_full().mt(8.0).pt(10.0).border_sides([1.0, 0.0, 0.0, 0.0], i.border).child(state_line)),
        );
    let go = button(i, "connect", if a.busy { "Connecting…" } else { "Connect Resend" }, Some("↵"), Tone::Ink, Size::Md);
    let go = if resend_ready(a) { go.on_press(submit_resend).default_button() } else { disabled(go) };
    col()
        .w_full()
        .max_w(600.0)
        .child(
            row()
                .gap(12.0)
                .center_y()
                .child(badge(i, ProviderChoice::Resend).size(32.0, 32.0))
                .child(label("Resend Inboxes · Receiving API", i.muted)),
        )
        .child(text("Connect Resend Inboxes").font(mono(size::XXL).tracking(-0.48)).color(i.ink).mt(16.0))
        .child(
            text("Read mail received on a domain verified with Resend, and reply through the Resend API. Your key stays on this Mac.")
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
                .child(button(i, "back", "Back", None, Tone::Quiet, Size::Md).on_press(|s: &mut AppState| {
                    if !s.add.busy {
                        s.add.form = false;
                        s.add.error = None;
                    }
                }))
                .child(go),
        )
}

fn form(s: &AppState, i: &Ink) -> El {
    if s.add.choice == ProviderChoice::Microsoft {
        return microsoft(s, i);
    }
    if s.add.choice == ProviderChoice::Resend {
        return resend(s, i);
    }
    let a = &s.add;
    let p = a.choice;
    let email = a.email.text.trim();
    let settings = a.settings();
    let mut card = col().mt(22.0).w_full().fill(i.surface).border(1.0, i.border).border_layout();
    let mut inputs = col()
        .w_full()
        .py(22.0)
        .px(24.0)
        .gap(18.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(field(i, "email", "Email address", &a.email, "you@lakeside.example", None, false, |s| &mut s.add.email))
        .child(field(
            i,
            "password",
            "App password",
            &a.password,
            "••••••••••••••••",
            Some(p.password_hint()),
            true,
            |s| &mut s.add.password,
        ));
    if a.advanced || p == ProviderChoice::OtherImap {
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
        let domain =
            email.rsplit_once('@').map(|(_, d)| d.to_owned()).filter(|d| !d.is_empty()).unwrap_or_else(|| "lakeside.example".into());
        inputs = inputs
            .child(host_port(
                "imap-host",
                "imap-port",
                "IMAP server",
                &a.imap_host,
                &a.imap_port,
                |s| &mut s.add.imap_host,
                |s| &mut s.add.imap_port,
                format!("imap.{domain}"),
            ))
            .child(host_port(
                "smtp-host",
                "smtp-port",
                "SMTP server",
                &a.smtp_host,
                &a.smtp_port,
                |s| &mut s.add.smtp_host,
                |s| &mut s.add.smtp_port,
                format!("smtp.{domain}"),
            ));
    }
    card = card.child(inputs);
    // What Penmail will connect to, as a short log.
    let line = |l: &str, v: String, ok: &str| {
        row()
            .w_full()
            .h(22.0)
            .center_y()
            .child(text(l.to_owned()).font(mono(size::XS)).color(i.muted).w(180.0))
            .child(text(v).font(mono(size::XS)).color(i.emphasis).grow(1.0).truncate())
            .child(text(ok.to_owned()).font(mono(size::XS)).color(i.muted))
    };
    let (imap, smtp) = match &settings {
        Some(st) => (format!("{}:{}", st.imap.host, st.imap.port), format!("{}:{}", st.smtp.host, st.smtp.port)),
        None => ("—".into(), "—".into()),
    };
    let tls = |sec: Option<pm_core::Security>| match sec {
        Some(pm_core::Security::Tls) => "TLS",
        Some(pm_core::Security::StartTls) => "STARTTLS",
        Some(pm_core::Security::Plain) => "plain",
        None => "",
    };
    let state_line = match (&a.error, a.busy) {
        (Some(e), _) => row()
            .gap(8.0)
            .center_y()
            .child(el().size(6.0, 6.0).radius(3.0).fill(i.danger))
            .child(text(e.clone()).font(mono(size::XS)).color(i.danger).wrap().grow(1.0)),
        (None, true) => row()
            .gap(8.0)
            .center_y()
            .child(crate::ui::parts::spinner("add-busy", crate::ui::parts::Spin::Sm, i.accent))
            .child(text("connecting · checking the password").font(mono(size::XS)).color(i.accent)),
        (None, false) => row()
            .gap(8.0)
            .center_y()
            .child(el().size(6.0, 6.0).radius(3.0).fill(i.icon))
            .child(text("ready to connect · nothing sent yet").font(mono(size::XS)).color(i.muted)),
    };
    card = card.child(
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
            .child(line("IMAP", imap, tls(settings.as_ref().map(|s| s.imap.security))))
            .child(line("SMTP", smtp, tls(settings.as_ref().map(|s| s.smtp.security))))
            .child(line("Password", "macOS Keychain · this Mac only".into(), ""))
            .child(row().w_full().mt(8.0).pt(10.0).border_sides([1.0, 0.0, 0.0, 0.0], i.border).child(state_line)),
    );
    if p != ProviderChoice::OtherImap {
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
                .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
                .hover_fill(i.subtle)
                .on_press(|s: &mut AppState| s.add.advanced = !s.add.advanced)
                .child(icon(if a.advanced { &icons::CHEVRON_DOWN } else { &icons::CHEVRON_RIGHT }, 14.0).color(i.icon))
                .child(text("Advanced server settings").font(mono(size::XS)).color(i.emphasis).grow(1.0))
                .child(
                    text(settings.as_ref().map(|s| format!("{} · {} · TLS", s.imap.port, s.smtp.port)).unwrap_or_default())
                        .font(mono(size::XS))
                        .color(i.muted),
                ),
        );
    }
    let connect_label = if a.busy { "Connecting…".to_owned() } else { format!("Connect {}", short_name(p)) };
    let connect = button(i, "connect", &connect_label, Some("↵"), Tone::Ink, Size::Md);
    let connect = if a.can_submit() { connect.on_press(submit).default_button() } else { disabled(connect) };
    let header =
        row().w_full().justify_between().center_y().child(row().gap(12.0).center_y().child(badge(i, p).size(32.0, 32.0)).child(label(
            if p == ProviderChoice::OtherImap { "Custom server · IMAP / SMTP".to_owned() } else { format!("{} · IMAP / SMTP", p.name()) },
            i.muted,
        )));
    col()
        .w_full()
        .max_w(600.0)
        .child(header)
        .child(
            text(format!("Sign in to {}", if p == ProviderChoice::OtherImap { "your mail server" } else { short_name(p) }))
                .font(mono(size::XXL).tracking(-0.48))
                .color(i.ink)
                .mt(16.0),
        )
        .child(
            text(if p == ProviderChoice::OtherImap {
                "Enter your address, an app password and your servers. Penmail checks them before saving anything."
            } else {
                "Enter your email and an app password. Penmail checks them before saving anything."
            })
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
                .child(button(i, "back", "Back", None, Tone::Quiet, Size::Md).on_press(|s: &mut AppState| {
                    if !s.add.busy {
                        s.add.form = false;
                        s.add.error = None;
                    }
                }))
                .child(connect),
        )
}

pub fn sheet(s: &AppState, i: &Ink) -> El {
    let body = if s.add.form { form(s, i) } else { picker(s, i) };
    let panel = col()
        .key("add-sheet")
        .role("dialog")
        .label("Add a mailbox")
        .modal(false, |s: &mut AppState| {
            if s.add.form {
                if !s.add.busy {
                    s.add.form = false;
                }
            } else {
                close(s);
            }
        })
        .w_full()
        .h_full()
        .fill(i.bg)
        .child(crate::ui::parts::titlebar(i, "Add mailbox", None))
        .child(col().w_full().grow(1.0).min_h(0.0).items_center().justify_center().px(48.0).pb(24.0).child(body))
        .child(crate::ui::parts::status_plain(
            i,
            if s.add.form && s.add.choice == ProviderChoice::Microsoft {
                "Microsoft sign-in token stored in macOS Keychain · Direct to Microsoft Graph"
            } else if s.add.form && s.add.choice == ProviderChoice::Resend {
                "API key stored in macOS Keychain · Direct to the Resend API"
            } else if s.add.form {
                "App password stored in macOS Keychain · Direct IMAP/SMTP"
            } else {
                "Direct connections only · Mail never touches Pentelic servers"
            },
            if s.add.form { "↵ connect · esc back" } else { "1-5 select · ↵ continue · esc cancel" },
        ));
    el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).child(panel)
}
