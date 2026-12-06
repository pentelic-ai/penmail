//! Penmail: every inbox, one window.
//!
//! The Rune UI shell. Mail sync, storage, crypto and the cloud client live in the `pm-*`
//! crates; this binary draws the screens and runs a background worker for the network.
//!
//! Headless (agents, CI, screenshots):
//! `penmail --scene welcome|waiting|inbox|add|add-imap --snap shot.png --size 1440x900 --settle`.
//! Headless runs use sample data and never touch the network or the Keychain.

mod compose;
mod icons;
mod sample;
mod state;
mod theme;
mod ui;
mod worker;

use rune::{App, AppSpec, Tx};

use state::{AppState, Phase};

type Scene = (&'static str, fn(&mut AppState));

fn scenes() -> &'static [Scene] {
    &[
        ("welcome", |s| s.phase = Phase::Welcome),
        ("waiting", |s| {
            s.phase = Phase::Waiting;
            s.sign_in_url = "https://pentelic.ai/sign-in?client=penmail&state=Zq3…&code_challenge=E9Mel…".into();
        }),
        ("inbox", sample::inbox),
        ("add", |s| {
            sample::inbox(s);
            s.open_add_account();
            s.add.choice = state::ProviderChoice::ICloud;
        }),
        ("add-imap", |s| {
            sample::inbox(s);
            s.open_add_account();
            s.add.form = true;
            s.add.email = rune::TextEdit::new("support@fernhill.example");
            s.add.password = rune::TextEdit::new("abcd-efgh-ijkl-mnop");
            s.add.imap_host = rune::TextEdit::new("imap.fernhill.example");
            s.add.smtp_host = rune::TextEdit::new("smtp.fernhill.example");
        }),
        ("compose", |s| {
            sample::inbox(s);
            s.open_new_message();
            if let Some(c) = s.compose.as_mut() {
                c.to = rune::TextEdit::new("Jordan Lee <jordan@brightwater.example>, Casey Reyes <casey@brightwater.example>");
                c.subject = rune::TextEdit::new("Portal access ready for Monday's new hires");
                c.body = rune::TextEdit::new(format!(
                    "Hi Jordan,\n\nBoth new hire accounts are set up with the same permissions as Casey. Their sign-in links are live now and will ask for MFA on first sign-in Monday morning.\n\nLet me know if either of them also needs billing access.{}",
                    c.body.text
                ))
                .with_return_inserts_newline(true);
            }
        }),
        ("reply", |s| {
            sample::inbox(s);
            s.open_answer(pm_core::DraftKind::Reply);
            if let Some(c) = s.compose.as_mut() {
                c.body = rune::TextEdit::new(format!(
                    "Hi Mira,\n\nI can see the export job stalled on page 311. I've restarted it and bumped it to the front of the queue; the PDF should land in your inbox within ten minutes.{}",
                    c.body.text
                ))
                .with_return_inserts_newline(true);
            }
        }),
        ("reply-from", |s| {
            sample::inbox(s);
            s.select(2);
            s.open_answer(pm_core::DraftKind::ReplyAll);
            if let Some(c) = s.compose.as_mut() {
                c.from_open = true;
            }
        }),
        ("forward", |s| {
            sample::inbox(s);
            s.select(6);
            s.open_answer(pm_core::DraftKind::Forward);
        }),
        ("undo", |s| {
            sample::inbox(s);
            s.clock_now = Some(sample::now());
            s.pending =
                Some(compose::Pending { draft: "sample".into(), from: "support@fernhill.example".into(), send_at: sample::now() + 7 });
        }),
        ("send-failed", |s| {
            sample::inbox(s);
            s.outcome = Some(compose::Outcome::Failed {
                from: "billing@northwind.example".into(),
                error: "SMTP: 535 authentication failed".into(),
            });
        }),
        ("move", |s| {
            sample::inbox(s);
            s.open_move();
        }),
        ("archived", |s| {
            sample::inbox(s);
            s.act(pm_core::MailAction::Flagged { on: true });
            s.select(1);
            s.archive();
        }),
        ("empty", |s| {
            s.sample = true;
            s.phase = Phase::Inbox;
        }),
    ]
}

/// The sign-in callback (`penmail://auth/callback?…`, staging `penmail-dev://`), delivered by
/// Rune's `kAEGetURL` Apple Event handler.
fn on_open_url(s: &mut AppState, url: &str, _: &mut Tx) {
    let Some(attempt) = s.sign_in.clone() else { return };
    let scheme = pm_cloud::Flavor::current().url_scheme();
    if !url.starts_with(&format!("{scheme}://auth/callback")) {
        return;
    }
    worker::finish_sign_in(attempt, url.to_owned());
}

fn on_key(s: &mut AppState, ev: &rune::KeyEvent, _: &mut Tx) -> bool {
    if s.phase == Phase::Welcome && ev.key == rune::Key::Enter && !ev.mods.cmd {
        return false;
    }
    if s.phase != Phase::Inbox || s.sheet.is_some() || s.compose.is_some() {
        return false;
    }
    if ev.is_command('n') {
        s.open_new_message();
        return true;
    }
    if ev.is_command('z') && s.undo_last() {
        return true;
    }
    let plain = !ev.mods.cmd && !ev.mods.ctrl && !ev.mods.alt;
    let rune::Key::Text(t) = &ev.key else { return false };
    if !plain {
        return false;
    }
    use pm_core::DraftKind as K;
    match t.as_str() {
        "c" => s.open_new_message(),
        "r" => s.open_answer(K::Reply),
        "a" => s.open_answer(K::ReplyAll),
        "f" => s.open_answer(K::Forward),
        "z" => return s.undo_last(),
        "j" | "k" => {
            let vis = s.visible();
            let pos = s.selected.and_then(|sel| vis.iter().position(|&v| v == sel));
            let next = match (t.as_str(), pos) {
                ("j", Some(p)) => vis.get(p + 1).or(vis.last()),
                ("k", Some(p)) => vis.get(p.saturating_sub(1)),
                _ => vis.first(),
            };
            if let Some(&n) = next {
                s.select(n);
            }
        }
        "e" => s.archive(),
        "#" => s.delete(),
        "s" => s.toggle_star(),
        "u" => s.toggle_read(),
        "v" => s.open_move(),
        _ => return false,
    }
    true
}

/// Autosave: a changed draft is written at most every two seconds.
const AUTOSAVE: std::time::Duration = std::time::Duration::from_secs(2);

fn poll(s: &mut AppState, _now: f64, tx: &mut Tx) -> bool {
    let mut changed = false;
    // The undo countdown ticks once a second while a send is pending.
    if let Some(p) = &s.pending {
        let left = p.send_at - s.now_secs();
        if left < -30 {
            // The outbox never reported back (it's offline, say): stop counting.
            s.pending = None;
        } else {
            tx.wake_after_key(rune::WakeKey::new(1), std::time::Duration::from_millis(250));
        }
        changed = true;
    }
    if s.compose.as_ref().is_some_and(compose::Compose::dirty) {
        let last = s.compose.as_ref().and_then(|c| c.saved_at).unwrap_or(0);
        if s.now_secs() - last >= AUTOSAVE.as_secs() as i64 {
            s.save_draft();
            changed = true;
        } else {
            tx.wake_after_key(rune::WakeKey::new(2), AUTOSAVE);
        }
    }
    changed | poll_reader(s)
}

fn poll_reader(s: &mut AppState) -> bool {
    #[cfg(target_os = "macos")]
    {
        // Show the selected message's HTML in the webview once per selection; hide the webview
        // under sheets and when there's no HTML to show.
        let want = if s.phase == Phase::Inbox && s.sheet.is_none() && s.compose.is_none() {
            s.body.html.as_ref().and(s.body.id.clone())
        } else {
            None
        };
        pm_render::reader::set_visible(want.is_some());
        if want.is_some() && s.shown != want {
            if let Some(html) = &s.body.html {
                pm_render::reader::load(html);
            }
            s.shown = want;
        }
        let f = pm_render::reader::has_focus();
        if f != s.reader_focused {
            s.reader_focused = f;
            return true;
        }
    }
    let _ = s;
    false
}

/// `penmail --keychain-selftest`: writes, reads back and deletes one synchronizable (iCloud
/// Keychain) item in the team access group, then one device item, and exits. Proves a signed
/// bundle carries a working `keychain-access-groups` entitlement (see `scripts/bundle.sh`).
fn keychain_selftest() -> std::process::ExitCode {
    use pm_crypto::keychain::{self, Scope};
    let secrets = keychain::system();
    let service = "ai.pentelic.penmail.selftest";
    let mut ok = true;
    for scope in [Scope::Synced, Scope::Device] {
        let value = pm_crypto::random_token(16).unwrap_or_default();
        let res = secrets
            .set(service, "selftest", value.as_bytes(), scope)
            .and_then(|()| secrets.get(service, "selftest", scope))
            .and_then(|got| {
                secrets.delete(service, "selftest", scope)?;
                Ok(got.as_deref().map(Vec::as_slice) == Some(value.as_bytes()))
            });
        match res {
            Ok(true) => println!("{scope:?}: write, read back and delete ok"),
            Ok(false) => {
                ok = false;
                println!("{scope:?}: read back a different value");
            }
            Err(e) => {
                ok = false;
                println!("{scope:?}: {e}");
            }
        }
    }
    if ok { std::process::ExitCode::SUCCESS } else { std::process::ExitCode::FAILURE }
}

fn main() -> std::process::ExitCode {
    if std::env::args().any(|a| a == "--keychain-selftest") {
        return keychain_selftest();
    }
    #[cfg(target_os = "macos")]
    rune::prewarm_gpu();
    let spec = AppSpec {
        fonts: theme::FONTS,
        families: theme::FAMILIES,
        min_size: Some((1080.0, 640.0)),
        poll: Some(poll),
        on_key: Some(on_key),
        scenes: scenes(),
        ..AppSpec::new("Penmail", (1440.0, 900.0), AppState::new, ui::view)
    };
    let mut app = App::new(spec)
        .chrome(rune::Chrome { full_size_content: true, traffic_lights: Some((16.0, 13.0)), drag_regions: true })
        .on_open_url(on_open_url);
    if !rune::is_headless() {
        let handle = app.handle();
        app = app.on_ready(move |_| worker::start(handle.clone()));
    }
    #[cfg(target_os = "macos")]
    {
        let handle = app.handle();
        pm_render::reader::install_key_monitor(move |_| {
            handle.update(|s: &mut AppState, tx: &mut Tx| {
                s.reader_focused = false;
                if let Some(it) = s.selected_item() {
                    tx.focus(it.meta.id.to_string(), true);
                }
            });
        });
        app = app
            .on_window(|w| {
                let _ = w.with_raw_handle(|h| {
                    if let rune::raw_window_handle::RawWindowHandle::AppKit(a) = h.as_raw() {
                        pm_render::reader::attach(a.ns_view.as_ptr());
                    }
                });
            })
            .on_window_released(|_| pm_render::reader::detach())
            .on_frame_drawn(|rt| match rt.presented("reader-slot") {
                Some((r, _)) => pm_render::reader::set_frame(r),
                None => pm_render::reader::set_frame([0.0; 4]),
            });
    }
    app.run();
    std::process::ExitCode::SUCCESS
}

#[cfg(test)]
mod tests;
