//! Penmail: every inbox, one window.
//!
//! The Rune UI shell. Mail sync, storage, crypto and the cloud client live in the `pm-*`
//! crates; this binary draws the screens and runs a background worker for the network.
//!
//! Headless (agents, CI, screenshots):
//! `penmail --scene welcome|waiting|inbox|add|add-imap --snap shot.png --size 1440x900 --settle`.
//! Headless runs use sample data and never touch the network or the Keychain.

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
    if s.phase == Phase::Inbox && ev.is_command('n') && s.sheet.is_none() {
        s.open_add_account();
        return true;
    }
    false
}

fn poll(s: &mut AppState, _now: f64, _tx: &mut Tx) -> bool {
    #[cfg(target_os = "macos")]
    {
        // Show the selected message's HTML in the webview once per selection; hide the webview
        // under sheets and when there's no HTML to show.
        let want = if s.phase == Phase::Inbox && s.sheet.is_none() { s.body.html.as_ref().and(s.body.id.clone()) } else { None };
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
