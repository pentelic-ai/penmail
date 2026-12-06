//! Penmail: every inbox, one window.
//!
//! The Rune UI shell. Mail sync, storage, crypto and the cloud client live in the `pm-*`
//! crates; this binary draws the screens and runs a background worker for the network.
//!
//! Headless (agents, CI, screenshots):
//! `penmail --scene welcome|waiting|inbox|add|add-imap --snap shot.png --size 1440x900 --settle`.
//! Headless runs use sample data and never touch the network or the Keychain.

mod account;
mod compose;
mod crash;
mod encryption;
mod icons;
mod motion;
mod palette;
mod rules;
mod sample;
mod settings;
mod snooze;
mod state;
mod sync;
mod theme;
mod ui;
#[cfg(target_os = "macos")]
mod updater;
mod vault;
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
        ("add-microsoft", |s| {
            sample::inbox(s);
            s.open_add_account();
            s.add.choice = state::ProviderChoice::Microsoft;
            s.add.form = true;
            s.add.email = rune::TextEdit::new("alex@contoso.example");
        }),
        ("add-resend", |s| {
            sample::inbox(s);
            s.open_add_account();
            s.add.choice = state::ProviderChoice::Resend;
            s.add.form = true;
            s.add.email = rune::TextEdit::new("hello@harbor.example");
            s.add.aliases = rune::TextEdit::new("alerts@harbor.example");
            s.add.password = rune::TextEdit::new("re_8a9f2c1d0e3b4a5f6789");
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
        ("backfill", |s| {
            sample::inbox(s);
            s.coverage = pm_store::Coverage { stored: 1240, server: Some(3812), complete: false };
        }),
        ("search", |s| {
            sample::inbox(s);
            s.search_for("from:mira has:attachment export");
        }),
        ("palette", |s| {
            sample::inbox(s);
            s.palette = Some(palette::Palette::new());
        }),
        ("palette-filtered", |s| {
            sample::inbox(s);
            s.palette = Some(palette::Palette { input: rune::TextEdit::new("arch"), selected: 0 });
        }),
        ("snooze", |s| {
            sample::inbox(s);
            s.clock_now = Some(sample::now());
            s.open_snooze();
        }),
        ("shortcuts", |s| {
            sample::inbox(s);
            s.shortcuts = true;
        }),
        ("limit-mailboxes", |s| {
            sample::inbox(s);
            s.limit = Some(account::Limit::Mailboxes { used: 3, limit: 3, adding: Some("support@fernhill.example".into()) });
        }),
        ("limit-devices", |s| {
            s.phase = Phase::Welcome;
            s.limit = Some(account::Limit::Devices { limit: 2 });
        }),
        ("offline", |s| {
            sample::inbox(s);
            s.offline = Some((9, 21));
        }),
        ("sign-out", |s| {
            sample::inbox(s);
            s.confirm_sign_out = true;
        }),
        ("encryption-setup", |s| {
            sample::inbox(s);
            s.sample_me();
            let k = pm_crypto::RecoveryKey::parse("K7QFM-2X9PM-4D8RT-VW3HN-6CJBE-YA5GS").unwrap_or_else(|_| unreachable!());
            s.vault = encryption::Vault::Setup(encryption::Setup::new(k, false));
        }),
        ("encryption-unlock", |s| {
            sample::inbox(s);
            s.sample_me();
            let mut u = encryption::Unlock::new(false);
            u.key = rune::TextEdit::new("K7QFM-2X9PM-4D8RT-");
            u.pairing = encryption::Pairing::Code { code: "482917".into(), from: "Alex's MacBook Pro".into() };
            s.vault = encryption::Vault::Unlock(Box::new(u));
        }),
        ("approve-device", |s| {
            sample::inbox(s);
            s.approval =
                Some(encryption::Approval { id: "p1".into(), device: "Studio Mac mini".into(), code: Some("482917".into()), busy: false });
        }),
        ("settings-account", |s| sample::settings(s, settings::Section::Account)),
        ("settings-devices", |s| sample::settings(s, settings::Section::Devices)),
        ("settings-plan", |s| sample::settings(s, settings::Section::Plan)),
        ("settings-rules", |s| sample::settings(s, settings::Section::Rules)),
        ("settings-privacy", |s| sample::settings(s, settings::Section::Privacy)),
        ("rules-new", |s| {
            sample::settings(s, settings::Section::Rules);
            if let Some(st) = &mut s.settings {
                st.form = Some(settings::RuleForm {
                    value: rune::TextEdit::new("@harbor.example"),
                    target: rune::TextEdit::new("Billing"),
                    ..Default::default()
                });
            }
        }),
        ("send-later", |s| {
            sample::inbox(s);
            s.sample_me();
            if let Some(me) = &mut s.me {
                me.plan = "plus".into();
            }
            s.clock_now = Some(sample::now());
            s.open_answer(pm_core::DraftKind::Reply);
            if let Some(c) = s.compose.as_mut() {
                c.later_open = true;
            }
        }),
        ("send-later-free", |s| {
            sample::inbox(s);
            s.sample_me();
            s.limit = Some(account::Limit::Feature { name: account::features::SEND_LATER.0, blurb: account::features::SEND_LATER.1 });
        }),
        ("limit-rules", |s| {
            sample::settings(s, settings::Section::Rules);
            s.limit = Some(account::Limit::Rules { used: 10, limit: 10 });
        }),
        ("first-sync", |s| {
            sample::inbox(s);
            s.items.clear();
            s.selected = None;
            s.body = state::Body::default();
            for a in s.accounts.clone() {
                s.syncing_accounts.insert(a.id);
            }
        }),
        ("syncing", |s| {
            sample::inbox(s);
            if let Some(a) = s.accounts.first().cloned() {
                s.syncing_accounts.insert(a.id);
            }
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

fn on_key(s: &mut AppState, ev: &rune::KeyEvent, tx: &mut Tx) -> bool {
    if s.phase == Phase::Welcome && ev.key == rune::Key::Enter && !ev.mods.cmd {
        return false;
    }
    if s.limit.is_some() || s.confirm_sign_out || s.vault.needs_screen() || s.approval.is_some() {
        return false;
    }
    if s.phase == Phase::Inbox && ev.is_command(',') {
        s.open_settings(settings::Section::Account);
        return true;
    }
    if s.settings.is_some() {
        return false;
    }
    if s.phase != Phase::Inbox || s.sheet.is_some() || s.compose.is_some() || s.palette.is_some() {
        return false;
    }
    if s.shortcuts {
        if matches!(ev.key, rune::Key::Escape) || ev.key == rune::Key::Text("?".into()) {
            s.shortcuts = false;
            return true;
        }
        return false;
    }
    if s.go_chord {
        s.go_chord = false;
        if let rune::Key::Text(t) = &ev.key {
            use pm_core::MailboxRole as R;
            let f = match t.as_str() {
                "i" => Some(state::Folder::AllInboxes),
                "s" => Some(state::Folder::Snoozed),
                "t" => Some(state::Folder::Role(R::Sent)),
                "d" => Some(state::Folder::Role(R::Drafts)),
                "a" => Some(state::Folder::Role(R::Archive)),
                _ => None,
            };
            if let Some(f) = f {
                s.search = rune::TextEdit::new("");
                s.before_search = None;
                s.set_folder(f);
                return true;
            }
        }
    }
    if ev.is_command('n') && ev.mods.shift {
        s.open_add_account();
        return true;
    }
    if ev.is_command('k') {
        s.palette = Some(palette::Palette::new());
        tx.focus("palette-input", false);
        return true;
    }
    if ev.is_command('f') || (ev.key == rune::Key::Text("/".into()) && !ev.mods.cmd) {
        tx.focus("search", true);
        return true;
    }
    if ev.key == rune::Key::Escape && s.searching() {
        s.close_search();
        return true;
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
        "h" => s.open_snooze(),
        "?" => s.shortcuts = true,
        "g" => s.go_chord = true,
        _ => return false,
    }
    true
}

/// Autosave: a changed draft is written at most every two seconds.
const AUTOSAVE: std::time::Duration = std::time::Duration::from_secs(2);

fn poll(s: &mut AppState, _now: f64, tx: &mut Tx) -> bool {
    let mut changed = false;
    // Live search: run the field's query when it changes.
    let typed = s.search.text.trim();
    let current = match &s.folder {
        state::Folder::Search(q) => q.as_str(),
        _ => "",
    };
    if typed != current {
        s.run_search();
        changed = true;
    }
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
        let want = if s.phase == Phase::Inbox
            && s.sheet.is_none()
            && s.compose.is_none()
            && s.limit.is_none()
            && !s.confirm_sign_out
            && !s.vault.needs_screen()
            && s.approval.is_none()
        {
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

/// Debug builds: `penmail --dump-store KEYFILE` prints each mailbox's sync state and coverage
/// from `PENMAIL_DATA_DIR`, opened with the 32-byte store key in KEYFILE (live test runs write it
/// with `PENMAIL_STORE_KEY_OUT`). For checking live runs against the local test servers.
fn dump_store(keyfile: &str) -> std::process::ExitCode {
    let Ok(bytes) = std::fs::read(keyfile) else { return std::process::ExitCode::FAILURE };
    let Ok(key) = <[u8; 32]>::try_from(bytes.as_slice()) else { return std::process::ExitCode::FAILURE };
    let dir = worker::data_dir(pm_cloud::Flavor::current());
    let Ok(store) = pm_store::Store::open(&dir, pm_store::StoreKey::from_bytes(key)) else { return std::process::ExitCode::FAILURE };
    for a in store.accounts().unwrap_or_default() {
        for m in store.mailboxes(&a.id).unwrap_or_default() {
            let st = store.sync_state(&m.id).unwrap_or_default();
            let c = store.coverage(&m.id).unwrap_or_default();
            println!(
                "{} {:<8} stored={} server={:?} complete={} unread={} uidnext={:?} modseq={:?}",
                a.email, m.remote_name, c.stored, c.server, c.complete, m.unread, st.uid_next, st.highest_modseq
            );
        }
    }
    for (key, _, until) in store.snoozes().unwrap_or_default() {
        println!("snoozed {key} until {until}");
    }
    if let Ok(q) = std::env::var("PENMAIL_DUMP_QUERY") {
        let hits = store.search_query(&pm_store::query::parse(&q), 50).unwrap_or_default();
        println!("search {q:?}: {} hit(s)", hits.len());
        for h in hits {
            println!("  {} | {}", h.meta.from.map(|f| f.email).unwrap_or_default(), h.meta.subject);
        }
    }
    std::process::ExitCode::SUCCESS
}

fn main() -> std::process::ExitCode {
    if std::env::args().any(|a| a == "--keychain-selftest") {
        return keychain_selftest();
    }
    if cfg!(debug_assertions)
        && let Some(k) = std::env::args().skip_while(|a| a != "--dump-store").nth(1)
    {
        return dump_store(&k);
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
    #[cfg(target_os = "macos")]
    {
        // The app menu, right after About Penmail.
        app = app.menu_item(
            rune::MenuItem::new("Check for Updates…", |_, _| updater::check()).id("check-for-updates").enabled(updater::linked()),
        );
    }
    // `--scene NAME` in a debug build opens a live window on sample data (e.g. to check a native
    // dialog): no sync worker, no Keychain, no network.
    let sample_scene = cfg!(debug_assertions) && std::env::args().any(|a| a == "--scene");
    if !rune::is_headless() && !sample_scene {
        let handle = app.handle();
        app = app.on_ready(move |_| {
            #[cfg(target_os = "macos")]
            updater::start();
            worker::start(handle.clone());
        });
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
