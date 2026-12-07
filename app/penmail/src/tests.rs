//! UI behaviour, run headless on Rune's `Runtime` with the sample inbox.
#![allow(clippy::unwrap_used)]

use rune::{Env, Key, KeyEvent, Mods, Runtime};

use crate::state::{AppState, Phase, ProviderChoice, Sheet};

fn new_runtime(
    state: AppState,
    view: fn(&AppState, &mut rune::Cx<AppState>) -> rune::El,
    viewport: (f32, f32),
    env: Env,
) -> Runtime<AppState> {
    crate::theme::ensure_test_fonts();
    Runtime::new(state, view, viewport, env)
}

fn rt(setup: fn(&mut AppState)) -> Runtime<AppState> {
    let mut s = AppState::new();
    setup(&mut s);
    let mut rt = new_runtime(s, crate::ui::view, (1440.0, 900.0), Env { system_dark: true, scale: 2.0 });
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

#[test]
fn clicking_a_row_selects_it_and_j_k_move() {
    let mut rt = rt(crate::sample::inbox);
    assert_eq!(rt.state.selected, Some(0));
    let second = rt.state.items[1].meta.id.to_string();
    click(&mut rt, &second);
    assert_eq!(rt.state.selected, Some(1));
    assert!(rt.state.body.text.as_deref().is_some_and(|t| t.contains("Monday")));
    press(&mut rt, Key::Text("j".into()));
    assert_eq!(rt.state.selected, Some(2));
    press(&mut rt, Key::Text("k".into()));
    press(&mut rt, Key::Text("k".into()));
    assert_eq!(rt.state.selected, Some(0));
}

#[test]
fn unread_chip_filters_the_list() {
    let mut rt = rt(crate::sample::inbox);
    let all = rt.state.visible().len();
    click(&mut rt, "chip-unread");
    let unread = rt.state.visible();
    assert!(unread.len() < all);
    assert!(unread.iter().all(|&n| rt.state.items[n].meta.unread()));
}

#[test]
fn add_mailbox_sheet_offers_imap_and_gmail_is_coming_soon() {
    let mut rt = rt(crate::sample::inbox);
    click(&mut rt, "add-account");
    assert_eq!(rt.state.sheet, Some(Sheet::AddAccount));
    // Microsoft is first and preselected (account-11 order).
    assert_eq!(rt.state.add.choice, ProviderChoice::Microsoft);
    // Gmail (index 8) can't be chosen.
    click(&mut rt, "provider-8");
    assert_ne!(rt.state.add.choice, ProviderChoice::Gmail);
    // Proton (index 4) prefills localhost Bridge STARTTLS ports.
    click(&mut rt, "provider-4");
    assert_eq!(rt.state.add.choice, ProviderChoice::Proton);
    click(&mut rt, "continue");
    assert_eq!(rt.state.add.imap_host.text, "127.0.0.1");
    assert_eq!(rt.state.add.imap_port.text, "1143");
    assert_eq!(rt.state.add.smtp_port.text, "1025");
    assert_eq!(rt.state.add.imap_security, Some(pm_core::Security::StartTls));
    assert_eq!(rt.state.add.smtp_security, Some(pm_core::Security::StartTls));
    click(&mut rt, "back");
    // iCloud is second (index 1).
    click(&mut rt, "provider-1");
    assert_eq!(rt.state.add.choice, ProviderChoice::ICloud);
    click(&mut rt, "continue");
    assert!(rt.state.add.form);
    assert_eq!(rt.state.add.imap_host.text, "imap.mail.me.com");
    // Connect stays disabled until there's an address and a password.
    assert!(!rt.state.add.can_submit());
}

#[test]
fn welcome_starts_sign_in_with_pkce() {
    let mut rt = rt(|s| s.phase = Phase::Welcome);
    click(&mut rt, "sign-in");
    assert_eq!(rt.state.phase, Phase::Waiting);
    let url = rt.state.sign_in_url.clone();
    assert!(url.starts_with("https://pentelic.ai/sign-in?client=penmail"));
    assert!(url.contains("code_challenge="));
    assert!(url.contains("&state="));
    click(&mut rt, "cancel");
    assert_eq!(rt.state.phase, Phase::Welcome);
    assert!(rt.state.sign_in.is_none());
}

#[test]
fn every_scene_renders() {
    for (name, setup) in crate::scenes() {
        let mut rt = rt(*setup);
        for _ in 0..5 {
            rt.frame(1.0 / 60.0);
        }
        assert!(rt.find("root").is_some(), "scene {name}");
    }
}

fn cmd(c: char) -> KeyEvent {
    KeyEvent { key: Key::Command(c), mods: Mods { cmd: true, ..Mods::default() } }
}

fn type_into(rt: &mut Runtime<AppState>, key: &str, s: &str) {
    click(rt, key);
    for ch in s.chars() {
        rt.key(KeyEvent { key: Key::Text(ch.to_string()), mods: Mods::default() });
    }
    rt.frame(1.0 / 60.0);
}

#[test]
fn r_replies_from_the_address_the_thread_landed_on() {
    let mut rt = rt(crate::sample::inbox);
    // Jordan's message landed on support@fernhill.example.
    let jordan = rt.state.items[2].meta.id.to_string();
    click(&mut rt, &jordan);
    press(&mut rt, Key::Text("r".into()));
    let c = rt.state.compose.as_ref().expect("compose open");
    assert_eq!(c.kind, pm_core::DraftKind::Reply);
    assert_eq!(c.choice().unwrap().address.email, "support@fernhill.example");
    assert!(c.to_addresses_string().contains("jordan@brightwater.example"));
    assert!(c.subject.text.starts_with("Re: "));
    // The From picker: 2 switches to the second identity.
    click(&mut rt, "compose-from");
    assert!(rt.state.compose.as_ref().unwrap().from_open);
    press(&mut rt, Key::Text("2".into()));
    let c = rt.state.compose.as_ref().unwrap();
    assert!(!c.from_open);
    assert_eq!(c.choice().unwrap().address.email, "billing@northwind.example");
}

#[test]
fn return_breaks_lines_and_cmd_return_sends_with_undo() {
    let mut rt = rt(|s| {
        crate::sample::inbox(s);
        s.clock_now = Some(crate::sample::now());
    });
    press(&mut rt, Key::Text("c".into()));
    assert!(rt.state.compose.is_some());
    type_into(&mut rt, "compose-to", "jordan@brightwater.example");
    type_into(&mut rt, "compose-subject", "Portal access");
    click(&mut rt, "compose-body");
    rt.key(KeyEvent { key: Key::Text("Hi".into()), mods: Mods::default() });
    rt.key(KeyEvent { key: Key::Enter, mods: Mods::default() });
    rt.key(KeyEvent { key: Key::Text("Done".into()), mods: Mods::default() });
    rt.frame(1.0 / 60.0);
    let body = rt.state.compose.as_ref().unwrap().body.text.clone();
    // The click put the caret after the signature; Return inserted a line break there.
    assert!(body.ends_with("Hi\nDone"), "{body:?}");
    assert!(rt.state.compose.is_some(), "plain Return must not send");
    rt.key(KeyEvent { key: Key::Enter, mods: Mods { cmd: true, ..Mods::default() } });
    rt.frame(1.0 / 60.0);
    assert!(rt.state.compose.is_none(), "⌘Return sends");
    let p = rt.state.pending.clone().expect("in the undo window");
    assert_eq!(p.send_at, crate::sample::now() + crate::compose::UNDO_SECS);
    assert!(rt.find("undo-toast").is_some());
    // z undoes.
    press(&mut rt, Key::Text("z".into()));
    assert!(rt.state.pending.is_none());
}

#[test]
fn send_without_recipients_shows_why() {
    let mut rt = rt(crate::sample::inbox);
    rt.key(cmd('n'));
    rt.frame(1.0 / 60.0);
    click(&mut rt, "compose-send");
    let c = rt.state.compose.as_ref().expect("still open");
    assert_eq!(c.error.as_deref(), Some("add at least one recipient"));
    type_into(&mut rt, "compose-to", "jordan@");
    click(&mut rt, "compose-send");
    assert!(rt.state.compose.as_ref().unwrap().error.as_deref().unwrap().contains("jordan@"));
    // Escape closes and keeps the draft (headless: nothing written).
    press(&mut rt, Key::Escape);
    assert!(rt.state.compose.is_none());
}

#[test]
fn forward_and_reply_all_buttons() {
    let mut rt = rt(crate::sample::inbox);
    click(&mut rt, "forward");
    let c = rt.state.compose.clone().unwrap();
    assert_eq!(c.kind, pm_core::DraftKind::Forward);
    assert!(c.to.text.is_empty());
    press(&mut rt, Key::Escape);
    assert!(rt.state.compose.is_none());
    click(&mut rt, "reply-all");
    assert_eq!(rt.state.compose.as_ref().unwrap().kind, pm_core::DraftKind::ReplyAll);
}

fn key(rt: &mut Runtime<AppState>, t: &str) {
    press(rt, Key::Text(t.into()));
}

#[test]
fn triage_keys_act_on_the_selection_and_z_undoes() {
    let mut rt = rt(crate::sample::inbox);
    let n = rt.state.items.len();
    let first = rt.state.items[0].meta.id.clone();
    // s stars, u toggles read.
    key(&mut rt, "s");
    assert!(rt.state.items[0].meta.flags.flagged);
    key(&mut rt, "u");
    assert!(rt.state.items[0].meta.flags.seen);
    // e archives and selects the next message.
    let second = rt.state.items[1].meta.id.clone();
    key(&mut rt, "e");
    assert_eq!(rt.state.items.len(), n - 1);
    assert_eq!(rt.state.selected_item().map(|i| i.meta.id.clone()), Some(second));
    assert!(rt.state.notice.as_ref().is_some_and(|(m, _)| m.starts_with("Archived")));
    // # deletes.
    key(&mut rt, "#");
    assert_eq!(rt.state.items.len(), n - 2);
    // z takes back the delete, then the archive, then the read, then the star.
    for _ in 0..4 {
        key(&mut rt, "z");
    }
    assert_eq!(rt.state.items.len(), n);
    assert_eq!(rt.state.items[0].meta.id, first);
    assert!(!rt.state.items[0].meta.flags.flagged && !rt.state.items[0].meta.flags.seen);
    // Nothing left to undo.
    assert!(!rt.state.undo_last());
}

#[test]
fn triage_leaves_motion_cues_and_an_undo_toast() {
    use crate::motion::RowExit;
    let mut rt = rt(crate::sample::inbox);
    let first = rt.state.items[0].meta.id.clone();
    key(&mut rt, "s");
    assert_eq!(rt.state.fx.star_for(&first).map(|(on, _)| on), Some(true));
    assert_eq!(rt.state.fx.exit, RowExit::Fade);
    key(&mut rt, "u");
    assert_eq!(rt.state.fx.read_for(&first).map(|(unread, _)| unread), Some(false));
    // Archiving slides the row out and shows the toast with its sender.
    let n = rt.state.items.len();
    key(&mut rt, "e");
    assert_eq!(rt.state.fx.exit, RowExit::Slide);
    let toast = rt.state.fx.toast.clone().expect("toast");
    assert!(toast.text.starts_with("Archived · "), "{}", toast.text);
    for _ in 0..30 {
        rt.frame(1.0 / 60.0);
    }
    // The toast's Undo takes it back and the toast goes.
    click(&mut rt, "toast-undo");
    assert_eq!(rt.state.items.len(), n);
    assert!(rt.state.fx.toast.is_none());
    // Snooze folds the row toward the clock.
    key(&mut rt, "h");
    key(&mut rt, "1");
    assert_eq!(rt.state.fx.exit, RowExit::Fold);
    assert!(rt.state.fx.snooze > 0);
}

#[test]
fn undo_send_rewinds_the_composer_and_taps() {
    let mut rt = rt(crate::sample::inbox);
    key(&mut rt, "r");
    assert!(rt.state.compose.is_some());
    rt.key(KeyEvent { key: Key::Enter, mods: Mods { cmd: true, ..Mods::default() } });
    for _ in 0..30 {
        rt.frame(1.0 / 60.0);
    }
    assert!(rt.state.compose.is_none() && rt.state.pending.is_some());
    assert!(rt.find("undo-ring").is_some());
    let _ = rt.take_haptics();
    key(&mut rt, "z");
    rt.frame(1.0 / 60.0);
    let c = rt.state.compose.as_ref().expect("draft back");
    assert!(c.restored.is_some());
    assert_eq!(rt.take_haptics(), [crate::motion::haptic::UNDO_SEND]);
    for _ in 0..30 {
        rt.frame(1.0 / 60.0);
    }
    // The status slot shows the "draft restored" chip until the draft is edited.
    let c = rt.state.compose.as_ref().unwrap();
    assert_eq!(c.restored.as_deref(), Some(c.fingerprint().as_str()));
    assert!(rt.find("compose-status").is_some());
}

#[test]
fn snooze_and_from_steps_tap() {
    let mut rt = rt(crate::sample::inbox);
    let _ = rt.take_haptics();
    key(&mut rt, "h");
    key(&mut rt, "1");
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.take_haptics(), [crate::motion::haptic::SNOOZE]);
}

#[test]
fn move_picker_moves_with_a_number_key() {
    let mut rt = rt(crate::sample::inbox);
    let n = rt.state.items.len();
    key(&mut rt, "v");
    assert_eq!(rt.state.sheet, Some(crate::state::Sheet::Move));
    assert!(rt.find("move-sheet").is_some());
    key(&mut rt, "2");
    assert_eq!(rt.state.sheet, None);
    assert_eq!(rt.state.items.len(), n - 1);
    // Escape closes without moving.
    key(&mut rt, "v");
    press(&mut rt, Key::Escape);
    assert_eq!(rt.state.sheet, None);
    assert_eq!(rt.state.items.len(), n - 1);
}

#[test]
fn toolbar_buttons_act() {
    let mut rt = rt(crate::sample::inbox);
    click(&mut rt, "star");
    assert!(rt.state.items[0].meta.flags.flagged);
    let n = rt.state.items.len();
    click(&mut rt, "trash");
    assert_eq!(rt.state.items.len(), n - 1);
    click(&mut rt, "archive");
    assert_eq!(rt.state.items.len(), n - 2);
}

#[test]
fn slash_focuses_search_and_typing_filters_live() {
    let mut rt = rt(crate::sample::inbox);
    let all = rt.state.items.len();
    key(&mut rt, "/");
    for ch in "from:jordan".chars() {
        rt.key(KeyEvent { key: Key::Text(ch.to_string()), mods: Mods::default() });
    }
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    assert!(rt.state.searching());
    assert_eq!(rt.state.items.len(), 1);
    assert_eq!(rt.state.items[0].meta.from.as_ref().map(|f| f.email.as_str()), Some("jordan@brightwater.example"));
    // Escape clears and returns to the inbox.
    press(&mut rt, Key::Escape);
    assert!(!rt.state.searching());
    assert_eq!(rt.state.items.len(), all);
    // Operators on the sample inbox.
    rt.state.search_for("is:unread has:attachment");
    assert_eq!(rt.state.items.len(), 1);
    rt.state.search_for("nothing-matches-this");
    rt.frame(1.0 / 60.0);
    assert!(rt.state.items.is_empty());
    assert!(rt.find("list").is_some());
}

#[test]
fn cmd_k_runs_commands_by_name() {
    let mut rt = rt(crate::sample::inbox);
    let n = rt.state.items.len();
    rt.key(cmd('k'));
    rt.frame(1.0 / 60.0);
    assert!(rt.state.palette.is_some());
    assert!(rt.find("palette").is_some());
    for ch in "archive conv".chars() {
        rt.key(KeyEvent { key: Key::Text(ch.to_string()), mods: Mods::default() });
    }
    rt.frame(1.0 / 60.0);
    press(&mut rt, Key::Enter);
    assert!(rt.state.palette.is_none());
    assert_eq!(rt.state.items.len(), n - 1, "archived");
    // An operator query becomes a search.
    rt.key(cmd('k'));
    rt.frame(1.0 / 60.0);
    for ch in "from:stripe".chars() {
        rt.key(KeyEvent { key: Key::Text(ch.to_string()), mods: Mods::default() });
    }
    rt.frame(1.0 / 60.0);
    press(&mut rt, Key::Enter);
    rt.frame(1.0 / 60.0);
    assert!(rt.state.searching());
    assert_eq!(rt.state.items.len(), 1);
    // Escape closes the palette without doing anything.
    rt.key(cmd('k'));
    rt.frame(1.0 / 60.0);
    press(&mut rt, Key::Escape);
    assert!(rt.state.palette.is_none());
}

#[test]
fn h_snoozes_with_a_number_and_z_brings_it_back() {
    let mut rt = rt(|s| {
        crate::sample::inbox(s);
        s.clock_now = Some(crate::sample::now());
    });
    let n = rt.state.items.len();
    let first = rt.state.items[0].meta.id.clone();
    key(&mut rt, "h");
    assert_eq!(rt.state.sheet, Some(crate::state::Sheet::Snooze));
    assert!(rt.find("snooze-sheet").is_some());
    let presets = rt.state.snooze_presets();
    assert!(!presets.is_empty());
    key(&mut rt, "2");
    assert_eq!(rt.state.sheet, None);
    assert_eq!(rt.state.items.len(), n - 1);
    let note = rt.state.notice.clone().unwrap().0;
    assert!(note.starts_with(&format!("Snoozed until {}", presets[1].when)), "{note}");
    key(&mut rt, "z");
    assert_eq!(rt.state.items.len(), n);
    assert_eq!(rt.state.items[0].meta.id, first);
}

#[test]
fn every_triage_key_on_the_shortcuts_sheet_works() {
    let mut rt = rt(crate::sample::inbox);
    // ? opens the sheet; Escape closes it.
    key(&mut rt, "?");
    assert!(rt.state.shortcuts);
    assert!(rt.find("shortcuts").is_some());
    press(&mut rt, Key::Escape);
    assert!(!rt.state.shortcuts);
    // j/k move.
    key(&mut rt, "j");
    assert_eq!(rt.state.selected, Some(1));
    key(&mut rt, "k");
    assert_eq!(rt.state.selected, Some(0));
    // r/a/f open the right compose windows (Escape keeps the draft).
    for (k, kind) in [
        ("r", pm_core::DraftKind::Reply),
        ("a", pm_core::DraftKind::ReplyAll),
        ("f", pm_core::DraftKind::Forward),
        ("c", pm_core::DraftKind::New),
    ] {
        key(&mut rt, k);
        assert_eq!(rt.state.compose.as_ref().map(|c| c.kind), Some(kind), "{k}");
        press(&mut rt, Key::Escape);
        assert!(rt.state.compose.is_none());
    }
    // g then a letter jumps.
    key(&mut rt, "g");
    key(&mut rt, "s");
    assert_eq!(rt.state.folder, crate::state::Folder::Snoozed);
    key(&mut rt, "g");
    key(&mut rt, "i");
    assert_eq!(rt.state.folder, crate::state::Folder::AllInboxes);
    // The sheet lists every key it promises (the canvas's 37 plus Starred, Follow-ups, merged threads, thread navigation, multi-select, and text size across 5 groups).
    assert_eq!(crate::ui::shortcuts::count(), 48);
    let all: Vec<&str> = crate::ui::shortcuts::SECTIONS.iter().flat_map(|(_, r)| r.iter().map(|(_, k)| *k)).collect();
    for k in [
        "J",
        "K",
        "N",
        "P",
        "O",
        ";",
        "E",
        "#",
        "R",
        "A",
        "F",
        "S",
        "U",
        "Z",
        "H",
        "⌘K",
        "/",
        "⇧T",
        "⌘0",
        "⌘A",
        "⌘⇧A",
        "⇧↓",
        "⇧↑",
        "⌘+ ⌘− ⌘0",
    ] {
        assert!(all.contains(&k), "{k} missing from the shortcuts sheet");
    }
}

#[test]
fn device_limit_sheet_shows_over_welcome_and_esc_closes_it() {
    let mut rt = rt(|s| {
        s.phase = Phase::Welcome;
        s.limit = Some(crate::account::Limit::Devices { limit: 2 });
    });
    assert!(rt.find("limit-sheet").is_some());
    assert!(rt.find("limit-devices").is_some(), "offers to sign a device out");
    press(&mut rt, Key::Escape);
    assert!(rt.state.limit.is_none());
}

#[test]
fn mailbox_limit_sheet_not_now() {
    let mut rt = rt(|s| {
        crate::sample::inbox(s);
        s.limit = Some(crate::account::Limit::Mailboxes { used: 3, limit: 3, adding: None });
    });
    // Single-key shortcuts are off while it's open.
    press(&mut rt, Key::Text("e".into()));
    assert_eq!(rt.state.items.len(), rt.state.sample_items.len());
    click(&mut rt, "limit-not-now");
    assert!(rt.state.limit.is_none());
}

#[test]
fn sign_out_asks_first() {
    let mut rt = rt(crate::sample::inbox);
    click(&mut rt, "sign-out");
    assert!(rt.state.confirm_sign_out);
    assert!(rt.find("sign-out-confirm").is_some());
    click(&mut rt, "sign-out-cancel");
    assert!(!rt.state.confirm_sign_out);
    assert_eq!(rt.state.phase, Phase::Inbox);
}

#[test]
fn offline_banner_shows_grace_and_dismisses() {
    let mut rt = rt(|s| {
        crate::sample::inbox(s);
        let me: pm_cloud::Me = serde_json::from_value(serde_json::json!({
            "user": {"id": "u1", "email": "alex@lakeside.example", "name": "Alex Rivera"},
            "plan": "free", "plan_limits": {"devices": 2, "mailboxes": 3, "provider_rules": 10}
        }))
        .unwrap();
        let now = 2_000_000_000;
        s.working_offline(Some(crate::account::CachedMe { me, at: now - 9 * 86_400 }), now);
    });
    assert_eq!(rt.state.offline, Some((9, 21)));
    assert!(rt.state.me.is_some(), "the cached plan stands in");
    assert!(rt.find("offline-banner").is_some());
    click(&mut rt, "offline-dismiss");
    assert!(rt.find("offline-banner").is_none());
}

fn setup_scene(s: &mut AppState) {
    crate::sample::inbox(s);
    s.sample_me();
    let k = pm_crypto::RecoveryKey::parse("K7QFM-2X9PM-4D8RT-VW3HN-6CJBE-YA5GS").unwrap();
    s.vault = crate::encryption::Vault::Setup(crate::encryption::Setup::new(k, false));
}

#[test]
fn recovery_key_screen_needs_the_tick_before_continue() {
    let mut rt = rt(setup_scene);
    assert!(rt.find("recovery-grid").is_some());
    assert!(rt.find("list-scroll").is_none(), "the inbox waits behind the setup");
    click(&mut rt, "setup-continue");
    assert!(matches!(rt.state.vault, crate::encryption::Vault::Setup(_)), "disabled until ticked");
    // Single-key shortcuts don't reach the inbox underneath.
    press(&mut rt, Key::Text("e".into()));
    assert_eq!(rt.state.items.len(), rt.state.sample_items.len());
    click(&mut rt, "copy-key");
    click(&mut rt, "saved-check");
    click(&mut rt, "setup-continue");
    assert!(matches!(rt.state.vault, crate::encryption::Vault::Ready));
    assert!(rt.find("list-scroll").is_some());
}

#[test]
fn unlock_needs_six_groups_and_start_fresh_asks_first() {
    let mut rt = rt(|s| {
        crate::sample::inbox(s);
        s.sample_me();
        s.vault = crate::encryption::Vault::Unlock(Box::new(crate::encryption::Unlock::new(false)));
    });
    assert!(rt.find("pair-code").is_some());
    click(&mut rt, "unlock");
    let busy = |rt: &Runtime<AppState>| matches!(&rt.state.vault, crate::encryption::Vault::Unlock(u) if u.busy);
    assert!(!busy(&rt));
    if let crate::encryption::Vault::Unlock(u) = &mut rt.state.vault {
        u.key = rune::TextEdit::new("k7qfm 2x9pm 4d8rt vw3hn 6cjbe ya5gs");
    }
    rt.invalidate();
    rt.frame(1.0 / 60.0);
    click(&mut rt, "unlock");
    assert!(busy(&rt));
    click(&mut rt, "start-fresh");
    assert!(rt.find("fresh-confirm").is_some());
    click(&mut rt, "fresh-cancel");
    assert!(rt.find("fresh-confirm").is_none());
}

#[test]
fn approving_another_mac_shows_its_code() {
    let mut rt = rt(|s| {
        crate::sample::inbox(s);
        s.approval = Some(crate::encryption::Approval { id: "p1".into(), device: "Studio Mac mini".into(), code: None, busy: false });
    });
    assert!(rt.find("approve-sheet").is_some());
    assert!(rt.find("pair-code").is_none(), "no code until the new Mac reveals its key");
    rt.state.approval.as_mut().unwrap().code = Some("482917".into());
    rt.invalidate();
    rt.frame(1.0 / 60.0);
    assert!(rt.find("pair-code").is_some());
    click(&mut rt, "deny-device");
    assert!(rt.state.approval.is_none());
}

#[test]
fn settings_open_from_the_sidebar_and_switch_sections() {
    let mut rt = rt(crate::sample::inbox);
    click(&mut rt, "open-settings");
    assert_eq!(rt.state.settings.as_ref().map(|s| s.section), Some(crate::settings::Section::Account));
    assert!(rt.find("settings-sign-out").is_some());
    click(&mut rt, "set-devices");
    assert_eq!(rt.state.settings.as_ref().map(|s| s.section), Some(crate::settings::Section::Devices));
    click(&mut rt, "set-plan");
    assert!(rt.find("plan-upgrade").is_some());
    press(&mut rt, Key::Escape);
    assert!(rt.state.settings.is_none());
    rt.key(cmd(','));
    rt.frame(1.0 / 60.0);
    assert!(rt.state.settings.is_some());
}

#[test]
fn signing_out_another_device_asks_first() {
    let mut rt = rt(|s| crate::sample::settings(s, crate::settings::Section::Devices));
    assert!(rt.find("this-mac-sign-out").is_some(), "this Mac signs out the usual way");
    click(&mut rt, "remove-d2");
    assert_eq!(rt.state.settings.as_ref().and_then(|s| s.confirm_remove.clone()).as_deref(), Some("d2"));
    click(&mut rt, "keep-d2");
    assert!(rt.state.settings.as_ref().unwrap().confirm_remove.is_none());
}

#[test]
fn rules_list_filters_repairs_and_adds() {
    let mut rt = rt(|s| crate::sample::settings(s, crate::settings::Section::Rules));
    assert!(rt.find("rule-r7").is_some());
    click(&mut rt, "rf-attention");
    assert!(rt.find("rule-r5").is_some() && rt.find("rule-r1").is_none());
    click(&mut rt, "repair-r5");
    assert!(rt.state.settings.as_ref().unwrap().loaded.rules.iter().all(|r| !r.needs_attention()));
    click(&mut rt, "rf-devices");
    assert!(rt.find("rule-r7").is_some() && rt.find("rule-r4").is_none());
    click(&mut rt, "rf-all");
    click(&mut rt, "new-rule");
    assert!(rt.find("rule-form").is_some());
    click(&mut rt, "rule-save");
    assert_eq!(rt.state.settings.as_ref().unwrap().form.as_ref().and_then(|f| f.error.clone()).as_deref(), Some("Say what to look for."));
    click(&mut rt, "rule-cancel");
    assert!(rt.find("rule-form").is_none());
}

#[test]
fn privacy_crash_reports_are_off_by_default() {
    let mut rt = rt(|s| crate::sample::settings(s, crate::settings::Section::Privacy));
    assert!(!rt.state.crash_reports);
    click(&mut rt, "crash-toggle");
    assert!(rt.state.crash_reports);
}

#[test]
fn send_later_is_plus_with_a_calm_upsell() {
    let mut rt = rt(|s| {
        crate::sample::inbox(s);
        s.sample_me();
        s.clock_now = Some(crate::sample::now());
    });
    press(&mut rt, Key::Text("r".into()));
    settle(&mut rt);
    click(&mut rt, "compose-later");
    assert!(rt.find("compose-later-menu").is_some());
    click(&mut rt, "later-0");
    assert!(matches!(rt.state.limit, Some(crate::account::Limit::Feature { name: "Send later", .. })), "Free sees the upsell");
    assert!(rt.state.compose.is_some(), "the draft is still open");
    rt.state.limit = None;
    rt.state.me.as_mut().unwrap().plan = "plus".into();
    rt.invalidate();
    rt.frame(1.0 / 60.0);
    click(&mut rt, "compose-later");
    assert!(rt.state.compose.as_ref().unwrap().later_open, "menu open again");
    click(&mut rt, "later-1");
    assert!(rt.state.compose.is_none());
    assert!(rt.state.notice.as_ref().is_some_and(|(n, _)| n.starts_with("Scheduled for Tomorrow 09:00")), "{:?}", rt.state.notice);
}

#[test]
fn shared_parts_and_new_icons_render() {
    use crate::ui::parts::{
        self, Banner, BannerLayout, BannerTone, MenuItem, MenuItemState, ProgressSize, ProviderBadgeSize, Size, Spin, TagTone, Tone,
    };

    fn showcase(_s: &AppState, _cx: &mut rune::Cx<AppState>) -> rune::El {
        let i = crate::theme::ink();
        let mut icons_row = rune::row().gap(4.0);
        for ic in crate::icons::BRAND_07_ADDED {
            icons_row = icons_row.child(rune::icon(ic, 16.0).color(i.emphasis));
        }
        rune::col()
            .key("parts-showcase")
            .w_full()
            .h_full()
            .gap(8.0)
            .padding(16.0)
            .fill(i.bg)
            .child(
                rune::row()
                    .gap(8.0)
                    .child(parts::button(&i, "btn-accent", "Connect", None, Tone::Accent, Size::Md))
                    .child(parts::button(&i, "btn-danger", "Delete", None, Tone::Danger, Size::Sm))
                    .child(parts::button_loading(&i, "btn-loading", "Sending", Tone::Ink, Size::Md))
                    .child(parts::icon_button_active(&i, "ib-active", "Star", &crate::icons::STAR, true))
                    .child(parts::toggle(&i, "tgl-on", "Toggle", true))
                    .child(parts::spinner("spin-md", Spin::Md, i.accent)),
            )
            .child(parts::progress(&i, "prog-det", "Progress", 0.55, i.accent, ProgressSize::Sm))
            .child(parts::progress_indeterminate(&i, "prog-ind", 200.0, i.warning, ProgressSize::Xs))
            .child(parts::banner(
                &i,
                Banner {
                    key: "bnr-warn",
                    tone: BannerTone::Warning,
                    layout: BannerLayout::Card,
                    icon: &crate::icons::ALERT_TRIANGLE,
                    title: "Auth expired",
                    code: Some("AUTH EXPIRED"),
                    detail: Some("Sign in again to resume syncing."),
                    extra: None,
                    actions: vec![parts::button(&i, "bnr-act", "Sign in", None, Tone::Ghost, Size::Sm)],
                    dismiss: Some(parts::icon_button(&i, "bnr-x", "Dismiss", &crate::icons::CLOSE)),
                },
            ))
            .child(parts::menu_item(
                &i,
                MenuItem {
                    key: "mi-reply",
                    lead: Some(rune::icon(&crate::icons::REPLY, 15.0).color(i.icon)),
                    label: "Reply",
                    sub: Some("alex@northwind.example"),
                    shortcut: Some("R"),
                    submenu: true,
                    state: MenuItemState::Default,
                },
            ))
            .child(parts::picker_item(&i, "pi-1", None, "Later today", Some("18:00"), Some("1"), true))
            .child(
                rune::row()
                    .gap(6.0)
                    .child(parts::tag(&i, "Needs reply", TagTone::Accent, true, true))
                    .child(parts::tag(&i, "Retry", TagTone::Warning, true, false))
                    .child(parts::tag(&i, "Verified", TagTone::Success, false, false))
                    .child(parts::tag(&i, "Billing", TagTone::Account(2), true, false))
                    .child(parts::provider_badge(&i, ProviderChoice::Microsoft, ProviderBadgeSize::Sm))
                    .child(parts::provider_kind_badge(&i, pm_core::ProviderKind::Resend, ProviderBadgeSize::Md)),
            )
            .child(icons_row)
    }

    let mut s = AppState::new();
    crate::sample::inbox(&mut s);
    let mut rt = new_runtime(s, showcase, (1440.0, 900.0), Env { system_dark: true, scale: 2.0 });
    for _ in 0..3 {
        rt.frame(1.0 / 60.0);
    }
    assert!(rt.find("btn-accent").is_some());
    assert!(rt.find("btn-danger").is_some());
    assert!(rt.find("btn-loading").is_some());
    assert!(rt.find("ib-active").is_some());
    assert!(rt.find("tgl-on").is_some());
    assert!(rt.find("bnr-warn").is_some());
    assert!(rt.find("mi-reply").is_some());
    assert!(rt.find("pi-1").is_some());
}

#[test]
fn keys_preset_swaps_bindings_end_to_end() {
    let mut s = AppState::new();
    crate::sample::inbox(&mut s);
    let mut rt = new_runtime(s, crate::ui::view, (1440.0, 900.0), Env { system_dark: true, scale: 2.0 });
    rt.on_key = Some(|s, ev, tx| crate::keys::handle_with(&crate::keys::Keymap::for_preset(crate::keys::Preset::Gmail), s, ev, tx));
    rt.frame(0.0);
    // In Gmail preset, `h` does not open snooze; `b` does.
    key(&mut rt, "h");
    assert_eq!(rt.state.sheet, None);
    key(&mut rt, "b");
    assert_eq!(rt.state.sheet, Some(Sheet::Snooze));
}

fn fill_of(rt: &Runtime<AppState>, key: &str) -> rune::Color {
    rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key)).unwrap_or_else(|| panic!("no element {key}")).fill
}

/// A message row's visible fill: since motion-02 the row keyed by message id is a column holding
/// the day header and the `msg` row, and the selection is the `sel` plane inside `msg`.
fn row_fill(rt: &Runtime<AppState>, id: &str) -> rune::Color {
    let els = rt.elements();
    let outer = els.iter().find(|e| e.key.as_deref() == Some(id)).unwrap_or_else(|| panic!("no row {id}"));
    let msg_path = format!("{}/msg", outer.path);
    let msg = els.iter().find(|e| e.path == msg_path).unwrap_or_else(|| panic!("no msg row for {id}"));
    els.iter().find(|e| e.key.as_deref() == Some("sel") && e.path.starts_with(&msg.path)).map_or(msg.fill, |sel| sel.fill)
}

fn settle(rt: &mut Runtime<AppState>) {
    rt.frame(1.0 / 60.0);
    for _ in 0..60 {
        if !rt.frame(1.0 / 60.0) {
            break;
        }
    }
}

#[test]
fn live_theme_switching_updates_chrome_rows_and_respects_appearance_pref() {
    use crate::theme::{Appearance, Ink};

    let mut rt = rt(crate::sample::inbox);
    let dark = Ink::dark();
    let light = Ink::light();
    let second_row = rt.state.items[1].meta.id.to_string();

    // Initial System + system_dark=true renders Dark everywhere, including virtual rows.
    assert!(rt.state.is_dark());
    assert_eq!(fill_of(&rt, "root"), dark.bg);
    assert_eq!(fill_of(&rt, "list"), dark.surface);
    assert_eq!(fill_of(&rt, "reader"), dark.surface);
    assert_eq!(row_fill(&rt, &second_row), dark.surface);
    rt.update(|s, _| s.select(1));
    settle(&mut rt);
    assert_eq!(row_fill(&rt, &second_row), dark.accent_soft);

    // Live OS appearance flip to Light updates chrome AND invalidates memoized virtual rows.
    rt.set_system_dark(false);
    settle(&mut rt);
    assert!(!rt.state.is_dark());
    assert_eq!(fill_of(&rt, "root"), light.bg);
    assert_eq!(fill_of(&rt, "list"), light.surface);
    assert_eq!(fill_of(&rt, "reader"), light.surface);
    assert_eq!(row_fill(&rt, &second_row), light.accent_soft);
    rt.update(|s, _| s.select(0));
    settle(&mut rt);
    assert_eq!(row_fill(&rt, &second_row), light.surface);

    // Cmd+Shift+L toggles live to Dark, overriding system_dark=false.
    rt.key(KeyEvent { key: Key::Command('l'), mods: Mods { cmd: true, shift: true, ..Mods::default() } });
    settle(&mut rt);
    assert_eq!(rt.state.appearance, Appearance::Dark);
    assert!(rt.state.is_dark());
    assert_eq!(fill_of(&rt, "root"), dark.bg);
    assert_eq!(row_fill(&rt, &second_row), dark.surface);

    // Explicit Appearance::Light overrides system_dark=true.
    rt.set_system_dark(true);
    rt.update(|s, tx| s.set_appearance(Appearance::Light, tx));
    settle(&mut rt);
    assert!(!rt.state.is_dark());
    assert_eq!(fill_of(&rt, "root"), light.bg);
    assert_eq!(row_fill(&rt, &second_row), light.surface);

    // Switching back to Appearance::System follows system_dark=true again immediately.
    rt.update(|s, tx| s.set_appearance(Appearance::System, tx));
    settle(&mut rt);
    assert!(rt.state.is_dark());
    assert_eq!(fill_of(&rt, "root"), dark.bg);
}

#[test]
fn every_scene_renders_in_light_mode() {
    for (name, setup) in crate::scenes() {
        let mut s = AppState::new();
        setup(&mut s);
        let mut rt = new_runtime(s, crate::ui::view, (1440.0, 900.0), Env { system_dark: false, scale: 2.0 });
        rt.on_key = Some(crate::on_key);
        rt.poll = Some(crate::poll);
        for _ in 0..3 {
            rt.frame(1.0 / 60.0);
        }
        assert!(rt.find("root").is_some(), "light scene {name}");
        assert_eq!(fill_of(&rt, "root"), crate::theme::Ink::light().bg, "light scene {name}");
    }
}

#[test]
fn newsreader_font_registers_and_light_parts_use_light_overrides() {
    use crate::theme::{Ink, READ_FAMILY, leading, read, read_italic, size};
    use crate::ui::parts;

    fn view(_s: &AppState, cx: &mut rune::Cx<AppState>) -> rune::El {
        let i = Ink::for_dark(cx.system_dark());
        rune::col()
            .key("root")
            .w_full()
            .h_full()
            .fill(i.bg)
            .child(parts::kbd(&i, "K").key("kbd-sample"))
            .child(parts::toggle(&i, "tgl-on", "On", true))
            .child(parts::toggle(&i, "tgl-off", "Off", false))
            .child(
                rune::text("Long client threads in Newsreader.")
                    .key("read-reg")
                    .font(read(size::LG).lh(size::LG * leading::READ))
                    .color(i.emphasis),
            )
            .child(rune::text("Unhurried reading.").key("read-ita").font(read_italic(size::LG)).color(i.muted))
    }

    let mut rt = new_runtime(AppState::new(), view, (800.0, 400.0), Env { system_dark: false, scale: 2.0 });
    let mut families = Vec::new();
    for bytes in crate::theme::FONTS {
        families.extend(rt.add_font(*bytes));
    }
    assert!(families.iter().any(|f| f == READ_FAMILY), "Newsreader not registered: {families:?}");
    rt.frame(0.0);
    // Kbd uses surface (#FFFFFF) in Light and hover (#242424) in Dark per components/kbd.css.
    assert_eq!(fill_of(&rt, "kbd-sample"), Ink::light().surface);
    rt.set_system_dark(true);
    settle(&mut rt);
    assert_eq!(fill_of(&rt, "kbd-sample"), Ink::dark().hover);
    assert!(rt.find("read-reg").is_some());
    assert!(rt.find("read-ita").is_some());
}

#[test]
fn reading_01_thread_expand_quote_fold_and_rsvp_work() {
    let mut rt = rt(crate::sample::reading_01);
    assert!(rt.find("auth-badge").is_some());
    assert!(rt.find("collapse-gap").is_some());
    assert!(rt.find("quote-fold-toggle").is_some());
    assert!(rt.find("invite-card").is_some());
    assert!(rt.find("link-card").is_some());

    // Click collapse gap to reveal the 2 collapsed messages.
    click(&mut rt, "collapse-gap");
    assert!(rt.state.reader.collapse_gap_expanded);
    assert!(rt.find("collapse-gap").is_none());

    // Click an earlier message to expand and collapse it.
    let first_id = rt.state.body.earlier[0].id.clone();
    let key_id = crate::reader_state::earlier_row_key(&first_id);
    click(&mut rt, &key_id);
    assert!(rt.state.reader.expanded_earlier.contains(&first_id));
    click(&mut rt, &key_id);
    assert!(!rt.state.reader.expanded_earlier.contains(&first_id));

    // `;` expands every earlier message in the thread, then collapses all on a second press.
    key(&mut rt, ";");
    assert!(rt.state.body.earlier.iter().all(|m| rt.state.reader.expanded_earlier.contains(&m.id)));
    key(&mut rt, ";");
    assert!(rt.state.reader.expanded_earlier.is_empty());
    assert!(!rt.state.reader.collapse_gap_expanded);

    // Quote folding reveals hidden lines and hides them again.
    let open_id = rt.state.items[2].meta.id.clone();
    click(&mut rt, "quote-fold-toggle");
    assert!(rt.state.reader.expanded_quotes.contains(&open_id));
    assert!(rt.find("quote-fold-content").is_some());
    click(&mut rt, "quote-fold-toggle");
    assert!(!rt.state.reader.expanded_quotes.contains(&open_id));

    // Calendar RSVP updates effective status and notice.
    let inv = rt.state.reader.invite.clone().expect("parsed ICS invite");
    assert_eq!(rt.state.reader.effective_rsvp(&inv), pm_core::RsvpStatus::NeedsAction);
    click(&mut rt, "rsvp-accept");
    assert_eq!(rt.state.reader.effective_rsvp(&inv), pm_core::RsvpStatus::Accepted);
    assert!(rt.state.notice.as_ref().is_some_and(|(m, _)| m.contains("Accepted")));
    click(&mut rt, "rsvp-tentative");
    assert_eq!(rt.state.reader.effective_rsvp(&inv), pm_core::RsvpStatus::Tentative);
    click(&mut rt, "rsvp-decline");
    assert_eq!(rt.state.reader.effective_rsvp(&inv), pm_core::RsvpStatus::Declined);
}

#[test]
fn reading_04_code_block_and_forwarded_card_toggle() {
    let mut rt = rt(crate::sample::reading_04);
    assert!(rt.find("reader-code-block").is_some());
    assert!(rt.find("forwarded-card").is_some());
    assert!(!rt.state.reader.forwarded_expanded);
    click(&mut rt, "forwarded-card");
    assert!(rt.state.reader.forwarded_expanded);
    click(&mut rt, "forwarded-card");
    assert!(!rt.state.reader.forwarded_expanded);
}

#[test]
fn reading_05_reading_mode_shortcuts_and_font_stepper() {
    let mut rt = rt(crate::sample::inbox);
    assert!(rt.state.reader.reading_mode.is_none());
    // ⌘⇧R enters Reading Mode.
    rt.key(KeyEvent { key: Key::Command('r'), mods: Mods { cmd: true, shift: true, ..Mods::default() } });
    rt.frame(1.0 / 60.0);
    assert!(rt.state.reader.reading_mode.is_some());
    assert!(rt.find("reading-mode").is_some());
    assert_eq!(rt.state.reader.reading_mode.as_ref().unwrap().font_size, 19.0);

    // A+ and A- buttons adjust font size.
    click(&mut rt, "reading-font-inc");
    assert_eq!(rt.state.reader.reading_mode.as_ref().unwrap().font_size, 20.0);
    click(&mut rt, "reading-font-dec");
    click(&mut rt, "reading-font-dec");
    assert_eq!(rt.state.reader.reading_mode.as_ref().unwrap().font_size, 18.0);

    // j / k scroll progress.
    key(&mut rt, "j");
    assert!(rt.state.reader.reading_mode.as_ref().unwrap().scroll_pct > 0.0);
    key(&mut rt, "k");
    assert_eq!(rt.state.reader.reading_mode.as_ref().unwrap().scroll_pct, 0.0);

    // Escape exits Reading Mode.
    press(&mut rt, Key::Escape);
    assert!(rt.state.reader.reading_mode.is_none());
}

#[test]
fn reading_06_privacy_bar_loads_once_or_allowlists_domain() {
    let mut rt1 = rt(crate::sample::reading_06);
    assert!(rt1.find("tracker-pill").is_some());
    assert!(rt1.find("privacy-bar").is_some());
    assert!(rt1.find("blocked-banner-placeholder").is_some());

    // Pressing `l` loads remote images for this message.
    key(&mut rt1, "l");
    assert!(rt1.state.remote_images_allowed());
    assert!(rt1.find("privacy-bar").is_none());
    assert!(rt1.find("blocked-banner-placeholder").is_none());

    // Fresh scene: clicking "Always for stripe.example" persists domain to allowlist.
    let mut rt2 = rt(crate::sample::reading_06);
    click(&mut rt2, "always-load-images");
    assert!(rt2.state.reader.remote_image_allowlist.contains("stripe.example"));
    assert!(rt2.state.remote_images_allowed());
    assert!(rt2.find("privacy-bar").is_none());
}

#[test]
fn reading_09_quick_look_keyboard_and_filmstrip_navigation() {
    let mut rt = rt(crate::sample::reading_09);
    assert!(rt.find("quick-look-sheet").is_some());
    assert!(rt.find("ql-pdf-page").is_some());
    assert_eq!(rt.state.reader.quick_look.as_ref().unwrap().index, 0);

    // Right / Left cycle across the 5 attachments.
    press(&mut rt, Key::Right);
    assert_eq!(rt.state.reader.quick_look.as_ref().unwrap().index, 1);
    assert!(rt.find("ql-file-preview").is_some());
    press(&mut rt, Key::Left);
    assert_eq!(rt.state.reader.quick_look.as_ref().unwrap().index, 0);

    // Down / Up switch PDF pages, +/- zoom.
    press(&mut rt, Key::Down);
    assert_eq!(rt.state.reader.quick_look.as_ref().unwrap().page, 1);
    press(&mut rt, Key::Up);
    assert_eq!(rt.state.reader.quick_look.as_ref().unwrap().page, 0);
    key(&mut rt, "+");
    assert_eq!(rt.state.reader.quick_look.as_ref().unwrap().zoom, 125);
    key(&mut rt, "-");
    assert_eq!(rt.state.reader.quick_look.as_ref().unwrap().zoom, 100);

    // Space closes Quick Look; Space again reopens it from the attachment grid.
    key(&mut rt, " ");
    assert!(rt.state.reader.quick_look.is_none());
    assert!(rt.find("att-tile-0").is_some());
    key(&mut rt, " ");
    assert!(rt.state.reader.quick_look.is_some());
    press(&mut rt, Key::Escape);
    assert!(rt.state.reader.quick_look.is_none());
}

#[test]
fn toggle_sidebar_button_and_cmd_backslash_collapse_to_rail() {
    let mut rt = rt(crate::sample_inbox::inbox_unified);
    assert!(!rt.state.inbox.sidebar_collapsed);
    assert!(rt.find("sidebar-scroll").is_some());
    click(&mut rt, "toggle-sidebar");
    assert!(rt.state.inbox.sidebar_collapsed);
    assert!(rt.find("sidebar-scroll").is_none());
    assert!(rt.find("f-all").is_some());
    rt.key(cmd('\\'));
    for _ in 0..3 {
        rt.frame(1.0 / 60.0);
    }
    assert!(!rt.state.inbox.sidebar_collapsed);
    assert!(rt.find("sidebar-scroll").is_some());
}

#[test]
fn needs_reply_compact_density_and_preview_prefs() {
    let mut rt = rt(crate::sample_inbox::inbox_unified);
    key(&mut rt, "g");
    key(&mut rt, "n");
    assert_eq!(rt.state.folder, crate::state::Folder::NeedsReply);
    key(&mut rt, "V");
    assert_eq!(rt.state.inbox.density, crate::inbox_view::Density::Compact);
    click(&mut rt, "chip-by-date");
    assert_eq!(rt.state.inbox.group_by, crate::inbox_view::GroupBy::Date);
    click(&mut rt, "chip-by-account");
    assert_eq!(rt.state.inbox.group_by, crate::inbox_view::GroupBy::Account);
    click(&mut rt, "density-seg-left");
    assert_eq!(rt.state.inbox.density, crate::inbox_view::Density::Standard);
    assert!(rt.state.inbox.show_preview);
    rt.state.toggle_preview();
    assert!(!rt.state.inbox.show_preview);
}

#[test]
fn starred_view_shows_starred_messages() {
    let mut rt = rt(crate::sample::inbox);
    assert!(!rt.state.items[0].meta.flags.flagged);
    key(&mut rt, "s");
    assert!(rt.state.items[0].meta.flags.flagged);
    key(&mut rt, "g");
    key(&mut rt, "l");
    assert_eq!(rt.state.folder, crate::state::Folder::Starred);
    let vis = rt.state.visible();
    assert_eq!(vis.len(), 1);
    assert!(rt.state.items[vis[0]].meta.flags.flagged);
}

#[test]
fn account_filter_multi_select_scopes_list_and_esc_resets() {
    let mut rt = rt(crate::sample_inbox::inbox_unified);
    let total = rt.state.visible().len();
    let a1 = rt.state.accounts[1].id.clone();
    let a3 = rt.state.accounts[3].id.clone();
    click(&mut rt, &format!("filter-dot-{a1}"));
    click(&mut rt, &format!("filter-dot-{a3}"));
    assert_eq!(rt.state.inbox.account_filter.len(), 2);
    assert!(rt.find("filter-summary-strip").is_some());
    assert!(rt.find("filter-scope-footer").is_some());
    let filtered = rt.state.visible();
    assert!(filtered.len() < total);
    assert!(filtered.iter().all(|&idx| {
        let acct = &rt.state.items[idx].meta.account;
        *acct == a1 || *acct == a3
    }));
    // Search respects the active account filter.
    rt.state.search_for("export");
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.visible().len(), 1);
    // First Esc clears account filter; second Esc clears search.
    press(&mut rt, Key::Escape);
    assert!(rt.state.inbox.account_filter.is_empty());
    press(&mut rt, Key::Escape);
    assert!(!rt.state.searching());
}

#[test]
fn bulk_select_range_and_batch_archive_with_undo() {
    let mut rt = rt(crate::sample_inbox::inbox_unified);
    let initial = rt.state.items.len();
    key(&mut rt, "x");
    assert_eq!(rt.state.inbox.bulk_selected.len(), 1);
    assert!(rt.find("bulk-dock").is_some());
    assert!(rt.find("bulk-cta-clear").is_some());
    click(&mut rt, "bulk-select-all");
    assert_eq!(rt.state.inbox.bulk_selected.len(), initial);
    key(&mut rt, "e");
    assert!(rt.state.items.is_empty());
    assert!(rt.state.inbox.bulk_selected.is_empty());
    key(&mut rt, "z");
    assert_eq!(rt.state.items.len(), initial);
}

#[test]
fn snoozed_view_chips_and_unsnooze_now() {
    let mut rt = rt(crate::sample_inbox::inbox_snoozed);
    assert!(rt.find("snooze-sheet").is_some());
    assert!(rt.find("reader-snooze-banner").is_some());
    let before = rt.state.items.len();
    click(&mut rt, "snooze-unsnooze-now");
    assert_eq!(rt.state.sheet, None);
    assert_eq!(rt.state.items.len(), before - 1);
    click(&mut rt, "chip-snooze-scheduled");
    assert!(rt.find("scheduled-rows").is_some());
    click(&mut rt, "chip-snooze-all");
    assert!(rt.find("scheduled-rows").is_none());
}

#[test]
fn merged_conversations_toggle_and_mailbox_switch() {
    let mut rt = rt(crate::sample_inbox::inbox_merged);
    assert!(rt.state.inbox.merged_mode);
    assert!(rt.find("merged-route-bar").is_some());
    assert!(rt.find("merged-reply-bar").is_some());
    let before = rt.state.inbox.merged_reply_account.clone();
    click(&mut rt, "merged-switch-from");
    assert_ne!(rt.state.inbox.merged_reply_account, before);
    key(&mut rt, "g");
    key(&mut rt, "m");
    assert!(!rt.state.inbox.merged_mode);
}

#[test]
fn sidebar_tree_expand_and_reorder() {
    let mut rt = rt(crate::sample_inbox::inbox_sidebar_tree);
    let acct3 = rt.state.accounts[3].id.clone();
    let esc_mb = pm_core::MailboxId::for_remote(&acct3, "Escalations");
    assert!(rt.find(&format!("tree-mb-{esc_mb}")).is_some());
    rt.state.reorder_folder(acct3.clone(), esc_mb.clone(), 0);
    let order = rt.state.inbox.folder_orders.get(&acct3).unwrap();
    assert_eq!(order[0], esc_mb);
}

#[test]
fn morning_briefing_counts_and_d_dismisses() {
    let mut rt = rt(crate::sample_inbox::inbox_morning_briefing);
    assert!(rt.find("morning-briefing").is_some());
    assert!(rt.find("briefing-ai-slot").is_none());
    key(&mut rt, "d");
    assert!(rt.state.inbox.briefing_dismissed);
    assert!(rt.find("morning-briefing").is_none());
}

#[test]
fn follow_up_reminder_is_plus_gated_and_creates_entry_on_send() {
    let mut rt = rt(crate::sample_inbox::inbox_unified);
    // Free plan triggers calm Plus upsell.
    rt.state.me.as_mut().unwrap().plan = "free".into();
    key(&mut rt, "r");
    rt.state.set_compose_follow_up(Some(3));
    assert!(matches!(rt.state.limit, Some(crate::account::Limit::Feature { .. })));

    // Plus plan allows follow-up reminder and creates it on send.
    rt.state.limit = None;
    rt.state.me.as_mut().unwrap().plan = "plus".into();
    rt.state.set_compose_follow_up(Some(3));
    assert_eq!(rt.state.compose.as_ref().unwrap().follow_up_days, Some(3));
    rt.state.compose.as_mut().unwrap().body = rune::TextEdit::new("Checking in on the export.");
    rt.state.send_compose();
    assert_eq!(rt.state.inbox.follow_ups.len(), 1);

    // Navigate to Follow-ups smart view via G F and verify reader + reschedule + dismiss.
    key(&mut rt, "g");
    key(&mut rt, "f");
    assert_eq!(rt.state.folder, crate::state::Folder::SmartView(pm_store::SmartView::FollowUps));
    let fu_id = rt.state.inbox.follow_ups[0].id.clone();
    rt.state.inbox.selected_follow_up = Some(fu_id.clone());
    rt.frame(1.0 / 60.0);
    assert!(rt.find("followup-banner").is_some());
    let before_at = rt.state.inbox.follow_ups[0].remind_at;
    rt.state.reschedule_follow_up(&fu_id, 2);
    assert!(rt.state.inbox.follow_ups[0].remind_at >= before_at);
    rt.state.dismiss_follow_up(&fu_id);
    assert!(rt.state.inbox.follow_ups.is_empty());
}

#[test]
fn palette_submenu_cascades_and_snoozes_with_natural_language() {
    let mut rt = rt(crate::cmd_scenes::eight_account_inbox);
    let n = rt.state.items.len();
    rt.key(cmd('k'));
    rt.frame(1.0 / 60.0);
    for ch in "snooze".chars() {
        rt.key(KeyEvent { key: Key::Text(ch.to_string()), mods: Mods::default() });
    }
    rt.frame(1.0 / 60.0);
    press(&mut rt, Key::Enter);
    assert!(rt.state.palette.as_ref().and_then(|p| p.submenu.as_ref()).is_some(), "snooze submenu opens");
    assert!(rt.find("palette-submenu").is_some());
    for ch in "in 3h".chars() {
        rt.key(KeyEvent { key: Key::Text(ch.to_string()), mods: Mods::default() });
    }
    rt.frame(1.0 / 60.0);
    press(&mut rt, Key::Enter);
    assert!(rt.state.palette.is_none());
    assert_eq!(rt.state.items.len(), n - 1, "natural-language snooze removed item");
}

#[test]
fn search_suggest_results_did_you_mean_and_plus_gate() {
    let mut rt = rt(crate::cmd_scenes::eight_account_inbox);
    // `/` opens Search Suggest.
    key(&mut rt, "/");
    assert!(rt.state.search_ui.open);
    assert!(rt.find("search-suggest").is_some());

    // Typo query triggers Did-You-Mean and clicking it recovers results.
    for ch in "stirpe payout".chars() {
        rt.key(KeyEvent { key: Key::Text(ch.to_string()), mods: Mods::default() });
    }
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    assert!(rt.state.items.is_empty());
    assert_eq!(rt.state.search_ui.did_you_mean.as_ref().map(|d| d.query.as_str()), Some("stripe payout"));
    click(&mut rt, "nr-fix-dym");
    assert!(!rt.state.items.is_empty(), "accepting did-you-mean finds Stripe payouts");

    // Save search is Plus-gated on Free plan, succeeds on Plus.
    rt.state.me.as_mut().unwrap().plan = "free".into();
    rt.state.save_current_search();
    assert!(matches!(rt.state.limit, Some(crate::account::Limit::Feature { .. })));
    rt.state.limit = None;
    rt.state.me.as_mut().unwrap().plan = "plus".into();
    let before_saved = rt.state.search_ui.saved.len();
    rt.state.save_current_search();
    assert_eq!(rt.state.search_ui.saved.len(), before_saved + 1);
}

#[test]
fn account_hud_jumps_between_accounts_and_all_inboxes() {
    let mut rt = rt(crate::cmd_scenes::eight_account_inbox);
    // ⌘0 opens HUD.
    rt.key(cmd('0'));
    rt.frame(1.0 / 60.0);
    assert!(rt.state.account_hud.is_some());
    assert!(rt.find("account-hud").is_some());

    // ⌘4 jumps directly to Fernhill support.
    rt.key(cmd('4'));
    rt.frame(1.0 / 60.0);
    assert!(rt.state.account_hud.is_none());
    assert_eq!(rt.state.folder, crate::state::Folder::Account(pm_core::AccountId::new("d-fernhill")));

    // ⌘⇧0 returns to Unified All Inboxes.
    rt.key(KeyEvent { key: Key::Command('0'), mods: Mods { cmd: true, shift: true, ..Mods::default() } });
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.folder, crate::state::Folder::AllInboxes);
}

#[test]
fn triage_mode_archives_skips_undoes_and_unsubscribes() {
    let mut rt = rt(crate::cmd_scenes::eight_account_inbox);
    key(&mut rt, "T");
    assert!(rt.state.triage.is_some());
    assert!(rt.find("triage-screen").is_some());
    let first_id = rt.state.triage.as_ref().unwrap().current().unwrap().meta.id.clone();

    // E archives and populates undo toast.
    key(&mut rt, "e");
    assert_eq!(rt.state.triage.as_ref().unwrap().cleared, 1);
    assert!(rt.state.triage.as_ref().unwrap().toast.is_some());
    assert_ne!(rt.state.triage.as_ref().unwrap().current().unwrap().meta.id, first_id);

    // Z undoes archive and brings the first card back.
    key(&mut rt, "z");
    assert_eq!(rt.state.triage.as_ref().unwrap().cleared, 0);
    assert_eq!(rt.state.triage.as_ref().unwrap().current().unwrap().meta.id, first_id);

    // J skips, K goes back, U triggers one-click unsubscribe in sample mode.
    key(&mut rt, "j");
    assert_eq!(rt.state.triage.as_ref().unwrap().cursor, 1);
    key(&mut rt, "k");
    assert_eq!(rt.state.triage.as_ref().unwrap().cursor, 0);
    key(&mut rt, "u");
    assert_eq!(rt.state.triage.as_ref().unwrap().cleared, 1);

    // Escape exits triage mode.
    press(&mut rt, Key::Escape);
    assert!(rt.state.triage.is_none());
}

#[test]
fn shortcuts_sheet_filters_and_toggles_gmail_keymap() {
    let mut rt = rt(crate::cmd_scenes::eight_account_inbox);
    key(&mut rt, "?");
    assert!(rt.state.shortcuts);
    assert!(rt.find("shortcuts").is_some());
    assert_eq!(rt.state.onboarding.preset, crate::keys::Preset::Penmail);

    click(&mut rt, "shortcuts-gmail-toggle");
    assert_eq!(rt.state.onboarding.preset, crate::keys::Preset::Gmail);

    press(&mut rt, Key::Escape);
    assert!(!rt.state.shortcuts);
    // Gmail keymap is now active: `b` opens snooze.
    key(&mut rt, "b");
    assert_eq!(rt.state.sheet, Some(Sheet::Snooze));
}

#[test]
fn compose_chips_autocomplete_and_from_autoswitch() {
    let mut rt = rt(|s| {
        crate::sample::inbox(s);
        s.clock_now = Some(crate::sample::now());
    });
    key(&mut rt, "c");
    if let Some(c) = rt.state.compose.as_mut() {
        c.set_from(1, false); // billing@northwind.example, unpinned
    }
    rt.invalidate();
    rt.frame(1.0 / 60.0);
    type_into(&mut rt, "compose-to", "mira");
    assert!(rt.find("compose-autocomplete").is_some(), "autocomplete opens while typing");
    click(&mut rt, "ac-row-0");
    let c = rt.state.compose.as_ref().unwrap();
    assert_eq!(c.to_chips.len(), 1);
    assert_eq!(c.to_chips[0].address.email, "mira@lakeside.example");
    assert!(c.to_chips[0].external, "external domain tagged EXT");
    assert_eq!(c.sender_email(), "support@fernhill.example", "auto-switched From to last account used with Mira");
    assert!(rt.find("rec-to-0").is_some());
    click(&mut rt, "rec-rm-to-0");
    assert!(rt.state.compose.as_ref().unwrap().to_chips.is_empty());
}

#[test]
fn compose_format_bar_and_markdown_split_toggle() {
    let mut rt = rt(crate::sample::inbox);
    key(&mut rt, "c");
    if let Some(c) = rt.state.compose.as_mut() {
        c.body = rune::TextEdit::new("hello world").with_return_inserts_newline(true);
        c.body.anchor = 0;
        c.body.focus = 5;
    }
    rt.invalidate();
    rt.frame(1.0 / 60.0);
    click(&mut rt, "fmt-bold");
    assert!(rt.state.compose.as_ref().unwrap().body.text.starts_with("**hello**"));
    click(&mut rt, "compose-md-toggle");
    assert!(rt.state.compose.as_ref().unwrap().markdown);
    assert!(rt.find("compose-live-preview").is_some());
    click(&mut rt, "compose-live-preview");
    assert!(!rt.state.compose.as_ref().unwrap().live_preview);
}

#[test]
fn compose_attachments_add_and_remove() {
    let mut rt = rt(crate::sample::inbox);
    key(&mut rt, "c");
    let dir = std::env::temp_dir().join(format!("penmail-att-test-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("brief.txt");
    std::fs::write(&path, b"hello attachment").unwrap();
    let err = rt.state.compose.as_mut().unwrap().add_files(std::slice::from_ref(&path));
    assert!(err.is_none(), "{err:?}");
    rt.invalidate();
    rt.frame(1.0 / 60.0);
    assert!(rt.find("att-0").is_some());
    click(&mut rt, "att-rm-0");
    assert!(rt.state.compose.as_ref().unwrap().attachments.is_empty());
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_dir(&dir);
}

#[test]
fn compose_templates_plus_gate_autofill_and_tab_jump() {
    let mut rt = rt(|s| {
        crate::sample::inbox(s);
        s.sample_me();
        s.clock_now = Some(crate::sample::now());
    });
    key(&mut rt, "c");
    if let Some(c) = rt.state.compose.as_mut() {
        c.add_chip(crate::compose::RecipientField::To, pm_core::Address::new(Some("Mira Santos"), "mira@lakeside.example"));
    }
    rt.invalidate();
    rt.frame(1.0 / 60.0);
    // Free plan sees calm upsell for Templates.
    click(&mut rt, "compose-templates-btn");
    assert!(matches!(rt.state.limit, Some(crate::account::Limit::Feature { name: "Templates and snippets", .. })));
    rt.state.limit = None;
    rt.state.me.as_mut().unwrap().plan = "plus".into();
    rt.invalidate();
    rt.frame(1.0 / 60.0);
    click(&mut rt, "compose-templates-btn");
    assert!(rt.find("compose-templates").is_some());
    click(&mut rt, "tpl-insert-btn");
    let c = rt.state.compose.as_ref().unwrap();
    assert!(!c.templates.open);
    assert!(c.body.text.contains("Hi Mira,"), "auto-filled recipient first_name");
    assert_eq!(&c.body.text[c.body.anchor..c.body.focus], "{{matter_name}}");
    click(&mut rt, "compose-body");
    if let Some(c) = rt.state.compose.as_mut() {
        c.body.anchor = 0;
        c.body.focus = 0;
    }
    press(&mut rt, Key::Tab);
    let c = rt.state.compose.as_ref().unwrap();
    assert_eq!(&c.body.text[c.body.anchor..c.body.focus], "{{matter_name}}");
    press(&mut rt, Key::Tab);
    let c = rt.state.compose.as_ref().unwrap();
    assert_eq!(&c.body.text[c.body.anchor..c.body.focus], "{{eta_minutes}}");
}

#[test]
fn compose_schedule_calendar_navigates_and_schedules() {
    let mut rt = rt(|s| {
        crate::sample::inbox(s);
        s.sample_me();
        s.me.as_mut().unwrap().plan = "plus".into();
        s.clock_now = Some(crate::sample::now());
    });
    key(&mut rt, "c");
    if let Some(c) = rt.state.compose.as_mut() {
        c.add_chip(crate::compose::RecipientField::To, pm_core::Address::new(Some("Jordan Lee"), "jordan@brightwater.example"));
    }
    rt.invalidate();
    rt.frame(1.0 / 60.0);
    click(&mut rt, "compose-later");
    assert!(rt.find("compose-later-menu").is_some());
    let start_month = rt.state.compose.as_ref().unwrap().schedule.month;
    click(&mut rt, "cal-next");
    assert_ne!(rt.state.compose.as_ref().unwrap().schedule.month, start_month);
    click(&mut rt, "cal-prev");
    assert_eq!(rt.state.compose.as_ref().unwrap().schedule.month, start_month);
    click(&mut rt, "cal-pm");
    assert!(rt.state.compose.as_ref().unwrap().schedule.pm);
    click(&mut rt, "cal-submit");
    assert!(rt.state.compose.is_none());
    assert!(rt.state.notice.as_ref().is_some_and(|(n, _)| n.starts_with("Scheduled for ")));
}

#[test]
fn compose_undo_send_pref_and_offline_queue() {
    let mut rt = rt(|s| {
        crate::sample::inbox(s);
        s.clock_now = Some(crate::sample::now());
    });
    assert_eq!(rt.state.undo_send_secs, 10, "lead decision 2: 10s default");

    // 20s undo pref.
    rt.state.set_undo_send_secs(20);
    key(&mut rt, "c");
    type_into(&mut rt, "compose-to", "jordan@brightwater.example");
    click(&mut rt, "compose-send");
    let p = rt.state.pending.clone().expect("pending with 20s window");
    assert_eq!(p.send_at, crate::sample::now() + 20);
    assert_eq!(p.duration, 20);

    // 0s (Off): sends immediately without undo window.
    rt.state.pending = None;
    rt.state.set_undo_send_secs(0);
    key(&mut rt, "c");
    type_into(&mut rt, "compose-to", "jordan@brightwater.example");
    click(&mut rt, "compose-send");
    assert!(rt.state.pending.is_none());
    assert!(matches!(rt.state.outcome, Some(crate::compose::Outcome::Sent { .. })));

    // Offline queueing: opens in OfflineQueued state and queues to Outbox.
    rt.state.offline = Some((2, 28));
    key(&mut rt, "c");
    assert_eq!(rt.state.compose.as_ref().unwrap().send_state, crate::compose::SendState::OfflineQueued);
    type_into(&mut rt, "compose-to", "jordan@brightwater.example");
    click(&mut rt, "compose-send");
    assert!(rt.state.compose.is_none());
    assert!(rt.state.notice.as_ref().is_some_and(|(n, _)| n.contains("Outbox")));
}

#[test]
fn compose_focus_mode_and_minimized_draft_pills() {
    let mut rt = rt(crate::sample::inbox);
    key(&mut rt, "c");
    type_into(&mut rt, "compose-subject", "Board update");
    click(&mut rt, "compose-focus-btn");
    assert_eq!(rt.state.compose.as_ref().unwrap().surface, crate::compose::ComposeSurface::Focus);
    assert!(rt.find("compose-focus").is_some());
    // Escape in Focus mode minimizes to a docked draft pill.
    press(&mut rt, Key::Escape);
    assert!(rt.state.compose.is_none());
    assert_eq!(rt.state.docked_drafts.len(), 1);
    assert!(rt.find("draft-pill-0").is_some());
    // Clicking the pill restores the draft.
    click(&mut rt, "draft-pill-0");
    assert!(rt.state.docked_drafts.is_empty());
    assert_eq!(rt.state.compose.as_ref().unwrap().subject.text, "Board update");
    // Minimizing again and clicking the pill's close button dismisses it.
    click(&mut rt, "compose-min-btn");
    assert_eq!(rt.state.docked_drafts.len(), 1);
    click(&mut rt, "draft-pill-close-0");
    assert!(rt.state.docked_drafts.is_empty());
}

#[test]
fn inline_reply_switch_kind_and_cross_account_mismatch_fix() {
    let mut rt = rt(|s| {
        crate::sample::inbox(s);
        s.clock_now = Some(crate::sample::now());
        s.select(3); // Deploy bot alert on alerts@harbor.example
    });
    key(&mut rt, "f");
    settle(&mut rt);
    let c = rt.state.compose.as_ref().expect("inline forward open");
    assert_eq!(c.surface, crate::compose::ComposeSurface::Inline);
    assert_eq!(c.kind, pm_core::DraftKind::Forward);
    // Switch From to a different mailbox -> amber mismatch warning appears.
    rt.state.compose.as_mut().unwrap().set_from(1, true);
    rt.invalidate();
    settle(&mut rt);
    assert!(rt.find("inline-mismatch-warn").is_some());
    // One-click fix restores alerts@harbor.example.
    click(&mut rt, "inline-mismatch-fix");
    assert_eq!(rt.state.compose.as_ref().unwrap().sender_email(), "alerts@harbor.example");
    assert!(rt.find("inline-mismatch-warn").is_none());
    // Switching inline tab to Reply works in place.
    click(&mut rt, "inline-tab-reply");
    assert_eq!(rt.state.compose.as_ref().unwrap().kind, pm_core::DraftKind::Reply);
}

#[test]
fn compose_failed_state_offers_retry_and_reauth() {
    let mut rt = rt(|s| {
        crate::sample::inbox(s);
        s.clock_now = Some(crate::sample::now());
    });
    let acct = rt.state.accounts[1].clone();
    let d = pm_core::Draft {
        id: "d-fail".into(),
        account: acct.id.clone(),
        kind: pm_core::DraftKind::New,
        from: pm_core::Address::new(acct.display_name.as_deref(), acct.email.clone()),
        to: "jordan@brightwater.example".into(),
        cc: String::new(),
        bcc: String::new(),
        subject: "Invoice".into(),
        body: "Hello".into(),
        markdown: false,
        attachments: Vec::new(),
        in_reply_to: None,
        references: Vec::new(),
        source: None,
        state: pm_core::DraftState::Failed,
        send_at: None,
        error: Some("SMTP: 535 authentication failed".into()),
        updated_at: crate::sample::now(),
    };
    rt.state.reopen_draft(&d);
    rt.invalidate();
    rt.frame(1.0 / 60.0);
    assert!(rt.find("compose-reauth").is_some());
    assert!(rt.find("compose-retry").is_some());
    click(&mut rt, "compose-retry");
    assert!(rt.state.compose.is_none());
    assert!(rt.state.pending.is_some());
}

#[test]
fn settings_accounts_remove_mailbox_hue_and_reorder() {
    let mut rt = rt(|s| crate::sample::settings(s, crate::settings::Section::Accounts));
    assert_eq!(rt.state.accounts.len(), 8);
    // Inline hue swatch picker changes account colour.
    click(&mut rt, "acct-swatch-set-1");
    assert!(rt.find("acct-hue-bar-set-1").is_some());
    click(&mut rt, "acct-pick-set-1-4");
    assert_eq!(rt.state.accounts[0].color, 4);

    // Reorder helper moves set-2 (index 1) ahead of set-1 (index 0).
    rt.state.reorder_account(1, 0);
    assert_eq!(rt.state.accounts[0].id.as_str(), "set-2");
    rt.invalidate();
    rt.frame(1.0 / 60.0);

    // Warning account renders Reconnect CTA, and clicking the row opens Account Detail to Remove mailbox.
    assert!(rt.find("acct-reconnect-set-3").is_some());
    click(&mut rt, "acct-open-set-3");
    assert_eq!(rt.state.settings.as_ref().map(|st| st.section), Some(crate::settings::Section::AccountDetail));
    click(&mut rt, "detail-remove-account");
    assert!(rt.find("remove-account-sheet").is_some());
    click(&mut rt, "remove-acct-cancel");
    assert!(rt.find("remove-account-sheet").is_none());
    assert_eq!(rt.state.accounts.len(), 8);

    click(&mut rt, "detail-remove-account");
    click(&mut rt, "remove-acct-confirm");
    assert_eq!(rt.state.accounts.len(), 7);
    assert!(!rt.state.accounts.iter().any(|a| a.id.as_str() == "set-3"));
    assert!(rt.state.sync_errors.iter().all(|(id, _)| id.as_str() != "set-3"));
    assert_eq!(rt.state.settings.as_ref().map(|st| st.section), Some(crate::settings::Section::Accounts));
}

#[test]
fn settings_account_detail_edits_name_hue_alias_and_sync_window() {
    let mut rt = rt(|s| crate::sample::settings(s, crate::settings::Section::AccountDetail));
    // Change hue swatch on detail screen.
    click(&mut rt, "detail-hue-5");
    assert_eq!(rt.state.accounts[1].color, 5);

    // Add a new send-as alias and remove it.
    let before = rt.state.accounts[1].aliases.len();
    click(&mut rt, "detail-add-alias");
    assert!(rt.find("alias-form").is_some());
    type_into(&mut rt, "alias-email-input", "finance@northwind.example");
    click(&mut rt, "alias-save");
    assert_eq!(rt.state.accounts[1].aliases.len(), before + 1);
    assert!(rt.state.accounts[1].aliases.iter().any(|a| a == "finance@northwind.example"));

    // Sync window menu selection persists into prefs.
    click(&mut rt, "detail-sw-sel");
    assert!(rt.find("detail-sw-menu").is_some());
    click(&mut rt, "sw-opt-2");
    let key = crate::rules::mailbox_key(&rt.state.accounts[1]);
    assert_eq!(rt.state.prefs.account_prefs(&key).sync_window, crate::settings::SyncWindow::Year1);
}

#[test]
fn settings_identities_routing_toggle_test_and_add_rule() {
    let mut rt = rt(|s| crate::sample::settings(s, crate::settings::Section::Identities));
    let initially = rt.state.prefs.routing_rules[0].enabled;
    click(&mut rt, "routing-toggle-rr1");
    assert_eq!(rt.state.prefs.routing_rules[0].enabled, !initially);
    click(&mut rt, "routing-toggle-rr1");

    // Test against address panel matches rule 1.
    click(&mut rt, "routing-test-btn");
    assert!(rt.find("routing-test-panel").is_some());
    type_into(&mut rt, "routing-test-input", "invoices@northwind.example");
    let hit = crate::settings::evaluate_routing(&rt.state.prefs.routing_rules, "invoices@northwind.example", "");
    assert_eq!(hit.map(|(idx, r)| (idx, r.identity_email.as_str())), Some((0, "billing@northwind.example")));

    // Add a new routing rule via the inline builder.
    let count = rt.state.prefs.routing_rules.len();
    click(&mut rt, "routing-open-builder");
    assert!(rt.find("routing-builder").is_some());
    type_into(&mut rt, "rb-token-input", "@brightwater.example");
    click(&mut rt, "rb-add-token");
    click(&mut rt, "rb-add");
    assert_eq!(rt.state.prefs.routing_rules.len(), count + 1);
}

#[test]
fn settings_signatures_modes_toolbar_and_toggles() {
    let mut rt = rt(|s| crate::sample::settings(s, crate::settings::Section::Signatures));
    assert!(rt.find("sig-editor-box").is_some());
    assert!(rt.find("sig-preview-box").is_some());
    click(&mut rt, "sig-mode-md");
    assert!(rt.find("sig-editor-box").is_some());
    assert!(rt.find("sig-preview-box").is_none());
    click(&mut rt, "sig-mode-prev");
    assert!(rt.find("sig-editor-box").is_none());
    assert!(rt.find("sig-preview-box").is_some());
    click(&mut rt, "sig-mode-split");
    assert!(rt.find("sig-editor-box").is_some() && rt.find("sig-preview-box").is_some());

    // Formatting toolbar inserts Markdown snippet and syncs into prefs.
    click(&mut rt, "sig-fmt-bold");
    assert!(rt.state.prefs.signatures[0].body.contains("**bold**"));

    // Select a different signature from the left list.
    click(&mut rt, "sig-item-sig-minimal");
    assert_eq!(rt.state.settings.as_ref().and_then(|st| st.sig_selected.as_deref()), Some("sig-minimal"));
}

#[test]
fn settings_appearance_persists_prefs_and_gates_alternate_icons_to_plus() {
    let mut rt = rt(|s| crate::sample::settings(s, crate::settings::Section::Appearance));
    click(&mut rt, "app-theme-light");
    assert_eq!(rt.state.appearance, crate::theme::Appearance::Light);
    click(&mut rt, "app-density-compact");
    // One density pref: Settings > Appearance drives the message list's own density.
    assert_eq!(rt.state.inbox.density, crate::inbox_view::Density::Compact);
    click(&mut rt, "app-font-newsreader");
    assert_eq!(rt.state.prefs.appearance.reading_font, crate::settings::ReadingFont::Newsreader);

    // Alternate app icon triggers calm Plus upsell on Free.
    click(&mut rt, "app-icon-pixel");
    assert!(matches!(rt.state.limit, Some(crate::account::Limit::Feature { name: "Alternate app icons", .. })));
    assert_eq!(rt.state.prefs.appearance.app_icon, crate::settings::AppIcon::DarkNib);

    // On Plus, alternate icon applies directly.
    rt.state.limit = None;
    rt.state.me.as_mut().unwrap().plan = "plus".into();
    rt.invalidate();
    rt.frame(1.0 / 60.0);
    click(&mut rt, "app-icon-pixel");
    assert_eq!(rt.state.prefs.appearance.app_icon, crate::settings::AppIcon::Pixel);

    click(&mut rt, "app-reset-defaults");
    assert_eq!(rt.state.prefs.appearance, crate::settings::AppearancePrefs::default());
}

#[test]
fn settings_keyboard_presets_recording_conflicts_and_live_dispatch() {
    let mut rt = rt(|s| crate::sample::settings(s, crate::settings::Section::Keyboard));
    // Switching preset updates AppState::keymap live.
    click(&mut rt, "kb-preset-gmail");
    assert_eq!(rt.state.keymap.preset(), crate::keys::Preset::Gmail);
    assert_eq!(rt.state.keymap.bindings_for(crate::keys::Command::Snooze), vec![crate::keys::Binding::plain('b')]);

    // Click row to record, press conflicting key `e` (bound to Archive), see conflict banner, resolve it.
    click(&mut rt, "kb-preset-penmail");
    click(&mut rt, "kb-row-snooze");
    assert_eq!(rt.state.settings.as_ref().and_then(|st| st.kb_recording), Some(crate::keys::Command::Snooze));
    key(&mut rt, "e");
    assert!(rt.state.settings.as_ref().and_then(|st| st.kb_recording).is_none());
    assert!(rt.find("kb-conflict-banner").is_some());
    click(&mut rt, "kb-resolve-conflict");
    assert!(rt.find("kb-conflict-banner").is_none());
    assert_eq!(rt.state.keymap.bindings_for(crate::keys::Command::Snooze), vec![crate::keys::Binding::plain('h')]);

    // Verify live inbox dispatch honors the chosen Gmail preset (`b` opens Snooze).
    click(&mut rt, "kb-preset-gmail");
    click(&mut rt, "settings-back");
    assert!(rt.state.settings.is_none());
    key(&mut rt, "b");
    assert_eq!(rt.state.sheet, Some(Sheet::Snooze));
}

#[test]
fn settings_privacy_undo_window_ai_toggle_compact_and_no_developer_section() {
    // A Mac that can run Apple FoundationModels (the AI row is hidden everywhere else).
    let mut rt = rt(crate::ai::sample_settings_privacy_ai);
    // Default undo window is 10 s (lead decision 2), AI summaries is ON (lead decision 1).
    assert_eq!(i64::from(rt.state.undo_send_secs), 10);
    assert!(rt.state.prefs.privacy.ai_summaries);

    click(&mut rt, "ai-summaries-toggle");
    assert!(!rt.state.prefs.privacy.ai_summaries);

    click(&mut rt, "undo-win-20");
    assert_eq!(i64::from(rt.state.undo_send_secs), 20);

    let meta_before = rt.state.settings.as_ref().unwrap().loaded.storage.meta_bytes;
    click(&mut rt, "privacy-compact");
    assert!(rt.state.settings.as_ref().unwrap().loaded.storage.meta_bytes < meta_before);

    // Undo window = 0 sends immediately with no pending undo timer.
    click(&mut rt, "undo-win-0");
    assert_eq!(i64::from(rt.state.undo_send_secs), 0);
    click(&mut rt, "settings-back");
    press(&mut rt, Key::Text("r".into()));
    rt.key(KeyEvent { key: Key::Enter, mods: Mods { cmd: true, ..Mods::default() } });
    rt.frame(1.0 / 60.0);
    assert!(rt.state.pending.is_none());
    assert!(matches!(rt.state.outcome, Some(crate::compose::Outcome::Sent { .. })));
}

#[test]
fn settings_rules_apply_existing_is_plus_with_undo() {
    let mut rt = rt(|s| crate::sample::settings(s, crate::settings::Section::Rules));
    // Free plan opens calm Plus upsell.
    click(&mut rt, "rules-apply-existing");
    assert!(matches!(rt.state.limit, Some(crate::account::Limit::Feature { name: "Apply rules to existing mail", .. })));

    // Plus runs retroactively and surfaces Undo.
    rt.state.limit = None;
    rt.state.me.as_mut().unwrap().plan = "plus".into();
    rt.invalidate();
    rt.frame(1.0 / 60.0);
    click(&mut rt, "rules-apply-existing");
    assert!(rt.find("rules-apply-done").is_some());
    assert!(rt.find("rules-apply-undo").is_some());
    click(&mut rt, "rules-apply-undo");
    assert!(rt.find("rules-apply-done").is_none());
}

#[test]
fn settings_account_devices_and_filter_deltas() {
    let mut rt = rt(|s| crate::sample::settings(s, crate::settings::Section::Account));
    // Delete account opens alertdialog modal.
    click(&mut rt, "settings-delete-account");
    assert!(rt.find("delete-account-sheet").is_some());
    press(&mut rt, Key::Escape);
    assert!(rt.find("delete-account-sheet").is_none());

    // Devices shows signed-out history and moves a newly signed-out device into it.
    click(&mut rt, "set-devices");
    assert!(rt.find("device-signed-out-d0").is_some());
    click(&mut rt, "remove-d2");
    click(&mut rt, "remove-yes-d2");
    assert!(rt.find("device-signed-out-d2").is_some());

    // Settings filter finds Keyboard section and jumps cleanly.
    type_into(&mut rt, "settings-filter", "superhuman");
    let hits = crate::settings::filter_hits("superhuman");
    assert!(hits.iter().any(|(sec, _)| *sec == crate::settings::Section::Keyboard));
}

#[test]
fn ai_features_are_hidden_when_unavailable() {
    for avail in [
        pm_ai::Availability::UnsupportedDevice,
        pm_ai::Availability::AppleIntelligenceDisabled,
        pm_ai::Availability::ModelNotReady,
        pm_ai::Availability::Unavailable,
    ] {
        let mut s = AppState::new();
        crate::ai::sample_reading_summary(&mut s);
        s.ai.availability = avail;
        s.inbox.show_briefing = true;
        let mut rt = new_runtime(s, crate::ui::view, (1440.0, 900.0), Env { system_dark: true, scale: 2.0 });
        rt.on_key = Some(crate::on_key);
        rt.poll = Some(crate::poll);
        rt.frame(0.0);
        assert!(rt.find("toggle-summary").is_none(), "{avail:?}");
        assert!(rt.find("ai-summary-toggle").is_none(), "{avail:?}");
        assert!(rt.find("ai-quick-replies").is_none(), "{avail:?}");
        // A's briefing card can still show its deterministic counts; I's paragraph never does.
        assert!(rt.find("briefing-ai-slot").is_none(), "{avail:?}");
        // Quick-reply keys and Shift+S are ignored when unavailable.
        key(&mut rt, "1");
        assert!(rt.state.compose.is_none());
        key(&mut rt, "S");
        assert!(rt.find("ai-summary-toggle").is_none());
        // Settings -> Privacy hides the toggle with no nag.
        rt.state.open_settings(crate::settings::Section::Privacy);
        rt.frame(1.0 / 60.0);
        assert!(rt.find("ai-summaries-toggle").is_none(), "{avail:?}");
    }
}

#[test]
fn ai_summary_card_collapses_toggles_and_quick_reply_opens_compose() {
    let mut rt = rt(crate::ai::sample_reading_summary);
    assert!(rt.find("toggle-summary").is_some());
    assert!(rt.find("ai-summary-toggle").is_some());
    assert!(rt.find("ai-summary-bullets").is_some());
    assert!(rt.find("ai-quick-reply-1").is_some());
    assert!(rt.find("ai-quick-reply-2").is_some());
    assert!(rt.find("ai-quick-reply-3").is_some());

    // Clicking the header strip collapses and re-expands the summary bullets.
    click(&mut rt, "ai-summary-toggle");
    assert!(rt.state.ai.summary_collapsed);
    assert!(rt.find("ai-summary-bullets").is_none());
    click(&mut rt, "ai-summary-toggle");
    assert!(!rt.state.ai.summary_collapsed);
    assert!(rt.find("ai-summary-bullets").is_some());

    // Clicking quick-reply chip 2 opens reply compose pre-filled with that chip's text.
    click(&mut rt, "ai-quick-reply-2");
    let c = rt.state.compose.as_ref().expect("compose opened from chip 2");
    assert_eq!(c.kind, pm_core::DraftKind::Reply);
    assert!(c.body.text.starts_with("Sending bundle manually now\n\n"), "body: {:?}", c.body.text);
    assert_eq!(c.choice().unwrap().address.email, "support@fernhill.example");
    press(&mut rt, Key::Escape);
    assert!(rt.state.compose.is_none());

    // Pressing `1` inserts the first quick reply into compose.
    key(&mut rt, "1");
    let c = rt.state.compose.as_ref().expect("compose opened from key 1");
    assert!(c.body.text.starts_with("Restarted job, link in 5m\n\n"), "body: {:?}", c.body.text);
    press(&mut rt, Key::Escape);

    // Lowercase `s` still stars the message; uppercase `S` toggles the summary card.
    key(&mut rt, "s");
    assert!(rt.state.items[0].meta.flags.flagged);
    key(&mut rt, "S");
    assert!(!rt.state.ai.summary_open);
    assert!(rt.find("ai-summary-toggle").is_none());
    assert!(rt.find("ai-quick-replies").is_none());
    click(&mut rt, "toggle-summary");
    assert!(rt.state.ai.summary_open);
    assert!(rt.find("ai-summary-toggle").is_some());
}

#[test]
fn ai_morning_briefing_renders_triages_and_dismisses() {
    let mut rt = rt(crate::ai::sample_morning_briefing);
    // One briefing card (A's), with I's on-device paragraph in its slot.
    assert!(rt.find("briefing-ai-slot").is_some());
    assert!(rt.find("ai-morning-briefing").is_none(), "no second briefing card");
    assert!(rt.find("briefing-triage").is_some());

    // Pressing d dismisses the briefing cleanly (paragraph included).
    key(&mut rt, "d");
    assert!(rt.state.inbox.briefing_dismissed);
    assert!(rt.find("briefing-ai-slot").is_none());
}

#[test]
fn ai_privacy_toggle_disables_summaries_and_hides_when_unsupported() {
    // Unsupported Mac: Settings -> Privacy has no AI toggle.
    let rt_off = rt(|s| crate::sample::settings(s, crate::settings::Section::Privacy));
    assert!(rt_off.find("ai-summaries-toggle").is_none());

    // Supported Mac: toggle is visible and ON by default; flipping off hides AI surfaces.
    let mut rt = rt(crate::ai::sample_settings_privacy_ai);
    assert!(rt.state.ai.enabled && rt.state.prefs.privacy.ai_summaries);
    assert!(rt.find("ai-summaries-toggle").is_some());
    click(&mut rt, "ai-summaries-toggle");
    assert!(!rt.state.ai.enabled);
    // One pref: the Privacy toggle and the AI state agree.
    assert!(!rt.state.prefs.privacy.ai_summaries);
    assert!(!rt.state.ai.active());
    // Close Settings and verify summary UI stays hidden while disabled.
    click(&mut rt, "settings-back");
    assert!(rt.find("toggle-summary").is_none());
    assert!(rt.find("ai-summary-toggle").is_none());
}

#[test]
fn ai_mock_provider_end_to_end_flows_into_app_state() {
    use pm_ai::AiProvider;

    let provider = pm_ai::MockProvider::available();
    let mut s = AppState::new();
    crate::sample::inbox(&mut s);
    s.ai.availability = provider.availability();
    s.ai.enabled = true;
    s.ai.summary_open = true;
    s.inbox.show_briefing = true;

    let item = s.selected_item().cloned().unwrap();
    let thread_in = crate::ai::build_thread_input(&item, &s.body);
    let summary = provider.summarize_thread(&thread_in);
    s.ai_summary_finished(item.meta.id.clone(), summary);

    let briefing_in = crate::ai::build_briefing_input(&s);
    let briefing = provider.morning_briefing(&briefing_in);
    s.ai_briefing_finished(briefing);

    let mut rt = new_runtime(s, crate::ui::view, (1440.0, 900.0), Env { system_dark: true, scale: 2.0 });
    rt.frame(0.0);
    assert!(rt.find("ai-summary-bullets").is_some());
    assert!(rt.find("ai-quick-reply-1").is_some());
    assert!(rt.find("briefing-ai-slot").is_some());
}

#[test]
fn settings_notifications_toggles_quiet_hours_and_vips() {
    let mut rt = rt(crate::sample::inbox);
    click(&mut rt, "open-settings");
    click(&mut rt, "set-notifications");
    assert_eq!(rt.state.settings.as_ref().map(|s| s.section), Some(crate::settings::Section::Notifications));

    let was_needs = rt.state.macos.notify.only_needs_reply;
    click(&mut rt, "notify-only-needs-reply");
    assert_eq!(rt.state.macos.notify.only_needs_reply, !was_needs);

    let was_quiet = rt.state.macos.notify.quiet_hours_enabled;
    click(&mut rt, "notify-quiet-toggle");
    assert_eq!(rt.state.macos.notify.quiet_hours_enabled, !was_quiet);

    let prev_seq = rt.state.macos.test_banner_seq;
    click(&mut rt, "notify-send-test");
    assert_eq!(rt.state.macos.test_banner_seq, prev_seq + 1);
    assert!(rt.state.notice.is_some());

    let before_vips = rt.state.macos.notify.vips.len();
    click(&mut rt, "vip-add-btn");
    assert!(rt.state.macos.vip_input.is_some());
    type_into(&mut rt, "vip-add-input", "theo@oakline.example");
    press(&mut rt, Key::Enter);
    assert!(rt.state.macos.vip_input.is_none());
    assert_eq!(rt.state.macos.notify.vips.len(), before_vips + 1);
    assert_eq!(rt.state.macos.notify.vips.last().unwrap().address, "theo@oakline.example");

    let idx = rt.state.macos.notify.vips.len() - 1;
    assert_eq!(rt.state.macos.notify.vips[idx].schedule, crate::macos::notify::VipSchedule::Always);
    settle(&mut rt);
    click(&mut rt, &format!("vip-sched-{idx}"));
    assert_eq!(rt.state.macos.notify.vips[idx].schedule, crate::macos::notify::VipSchedule::Daytime);
}

#[test]
fn context_menu_opens_on_right_click_triggers_reply_as_and_dismisses() {
    let mut rt = rt(crate::sample::inbox);
    let first_id = rt.state.items[0].meta.id.to_string();
    let (x, y) = rt.find(&first_id).expect("first row");
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    rt.frame(1.0 / 60.0);
    assert!(matches!(rt.state.macos.context_menu.as_ref().map(|m| &m.kind), Some(crate::macos::menus::ContextMenuKind::MessageRow { .. })));

    // Open Reply as submenu and pick the second sending identity
    click(&mut rt, "ctx-reply-as");
    assert_eq!(rt.state.macos.context_menu.as_ref().and_then(|m| m.submenu), Some(crate::macos::menus::RowSubmenu::ReplyAs));
    click(&mut rt, "ctx-reply-as-1");
    assert!(rt.state.macos.context_menu.is_none());
    assert!(rt.state.compose.is_some());
    assert_eq!(rt.state.compose.as_ref().unwrap().from, 1);

    // Close compose cleanly (C's header: discard), settle exit animation, right-click again, Escape dismisses
    // Reply-as lands in C's inline reply; close it the way its own Esc does.
    rt.update(|s, _| s.close_compose());
    settle(&mut rt);
    assert!(rt.state.compose.is_none());
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    rt.frame(1.0 / 60.0);
    assert!(rt.state.macos.context_menu.is_some());
    press(&mut rt, Key::Escape);
    assert!(rt.state.macos.context_menu.is_none());

    // Right-click a sidebar account and expand its folder tree
    let (ax, ay) = rt.find("f-acct-sample-0").expect("sidebar account");
    rt.secondary_down(ax, ay);
    rt.secondary_up(ax, ay);
    rt.frame(1.0 / 60.0);
    click(&mut rt, "ctx-acct-expand");
    assert!(rt.state.inbox.expanded_accounts.contains(&pm_core::AccountId::new("sample-0")));
}

#[test]
fn cross_account_drop_and_folder_reorder_work_and_undo() {
    let mut rt = rt(crate::sample::inbox);
    let target_acct = rt.state.accounts[1].clone();
    rt.state.expand_account(&target_acct.id);
    rt.frame(1.0 / 60.0);
    let folders = rt.state.account_folders(&target_acct.id);
    let invoices = folders.iter().find(|m| m.name == "Invoices").cloned().expect("Invoices folder");

    // Drag message from sample-0 onto sample-1/Invoices (cross-account copy-then-archive)
    let src_id = rt.state.items[0].meta.id.clone();
    assert_ne!(rt.state.items[0].meta.account, target_acct.id);
    let before_len = rt.state.items.len();
    rt.state.drop_message_on_target(
        &src_id,
        crate::macos::drag::DropTarget::Mailbox {
            account_id: target_acct.id.clone(),
            account_label: target_acct.label().to_owned(),
            account_color: target_acct.color,
            mailbox_id: invoices.id.clone(),
            mailbox_name: invoices.name.clone(),
            remote_name: invoices.remote_name.clone(),
            role: invoices.role,
        },
    );
    assert_eq!(rt.state.items.len(), before_len - 1);
    assert!(rt.state.notice.as_ref().is_some_and(|(msg, _)| msg.contains("Copied to")));

    // Undo restores the archived source item
    assert!(rt.state.undo_last());
    assert_eq!(rt.state.items.len(), before_len);

    // Reordering within the account goes through A's sidebar tree (one folder order).
    let first_id = folders[1].id.clone();
    let last_id = folders.last().unwrap().id.clone();
    rt.state.reorder_folder(target_acct.id.clone(), last_id.clone(), 1);
    let after = rt.state.account_folders(&target_acct.id);
    assert_eq!(after[1].id, last_id);
    assert_eq!(after[2].id, first_id);
}

#[test]
fn mailto_and_message_links_open_compose_and_select() {
    let mut rt = rt(crate::sample::inbox);
    let second_id = rt.state.items[2].meta.id.clone();
    let link = crate::macos::services::format_message_link(&second_id);

    rt.state.open_settings(crate::settings::Section::Notifications);
    rt.update(move |s, tx| crate::on_open_url(s, &link, tx));
    assert!(rt.state.settings.is_none());
    assert_eq!(rt.state.selected, Some(2));

    rt.update(|s, tx| crate::on_open_url(s, "mailto:jordan@brightwater.example?subject=Q3%20Export&body=Ready%20for%20review", tx));
    let compose = rt.state.compose.as_ref().expect("compose opened from mailto");
    assert_eq!(compose.to.text, "jordan@brightwater.example");
    assert_eq!(compose.subject.text, "Q3 Export");
    assert!(compose.body.text.starts_with("Ready for review"));
}

#[test]
fn menubar_popover_filters_accounts_and_archives_in_place() {
    let mut s = AppState::new();
    crate::sample::inbox(&mut s);
    s.macos.menubar.hovered_row = s.items.first().map(|it| it.meta.id.clone());
    let mut rt = new_runtime(s, crate::ui::menubar::window_view, (320.0, 420.0), Env { system_dark: true, scale: 2.0 });
    rt.frame(0.0);
    assert!(rt.find("menubar-popover").is_some());

    // Filter by first account dot, then reset to All
    click(&mut rt, "mb-dot-sample-0");
    assert_eq!(rt.state.macos.menubar.account_filter, Some(pm_core::AccountId::new("sample-0")));
    click(&mut rt, "mb-filter-all");
    assert_eq!(rt.state.macos.menubar.account_filter, None);

    // Hover row 0 quick Archive removes the message
    let before = rt.state.items.len();
    click(&mut rt, "mb-archive-0");
    assert_eq!(rt.state.items.len(), before - 1);
}

#[test]
fn offline_mode_shows_outbox_queued_card_and_queues_replies() {
    let mut rt = rt(crate::system::scene_states_03);
    assert!(!rt.state.sys.network_online);
    assert!(rt.find("f-outbox").is_some());
    assert!(rt.find("queued-card-q-mira").is_some());
    assert!(rt.find("offline-toast").is_some());

    // Clicking "View outbox" on the floating toast switches to Folder::Outbox.
    click(&mut rt, "offline-toast-outbox");
    assert_eq!(rt.state.folder, crate::state::Folder::Outbox);
    assert!(rt.state.sys.offline_toast.is_none());
    assert!(rt.find("outbox-row-q-mira").is_some());

    // Editing a queued reply opens it back in compose with OfflineQueued footer.
    click(&mut rt, "queued-edit-reply");
    assert!(rt.state.compose.is_some());
    // C's footer renders the Offline Queued state (`compose-06` #08).
    assert_eq!(rt.state.compose.as_ref().unwrap().send_state, crate::compose::SendState::OfflineQueued);
    assert!(rt.find("compose-offline-dot").is_some());

    // Clicking Queue puts it back into Outbox and restores the offline toast.
    click(&mut rt, "compose-send");
    assert!(rt.state.compose.is_none());
    assert_eq!(rt.state.sys.outbox.len(), 2);
    assert!(rt.state.sys.offline_toast.is_some());

    // Cancelling a queued reply removes it from Outbox.
    click(&mut rt, "queued-cancel-send");
    assert_eq!(rt.state.sys.outbox.len(), 1);
}

#[test]
fn auth_expired_reconnect_pause_and_dismiss_flows() {
    let mut rt1 = rt(crate::system::scene_states_04);
    assert!(rt1.find("auth-expired-banner").is_some());
    assert_eq!(rt1.state.active_account_counts(), (7, 8));

    // Reconnect opens Microsoft PKCE re-auth sheet.
    click(&mut rt1, "auth-reconnect");
    assert!(rt1.find("reauth-sheet").is_some());
    click(&mut rt1, "reauth-submit");
    assert!(rt1.state.sys.reauth.is_none());
    assert!(rt1.state.sys.auth_expired.is_empty());
    assert_eq!(rt1.state.active_account_counts(), (8, 8));

    // Pause account marks it paused and hides the banner.
    let mut rt2 = rt(crate::system::scene_states_04);
    click(&mut rt2, "auth-pause");
    assert!(rt2.find("auth-expired-banner").is_none());
    assert_eq!(rt2.state.sys.paused_accounts.len(), 1);

    // Dismiss hides banner while keeping the account's auth_expired state in sidebar.
    let mut rt3 = rt(crate::system::scene_states_04);
    click(&mut rt3, "auth-dismiss");
    assert!(rt3.find("auth-expired-banner").is_none());
    assert_eq!(rt3.state.sys.auth_expired.len(), 1);
}

#[test]
fn imap_and_resend_reauth_validate_secret_before_reconnecting() {
    // IMAP password re-entry rejects empty password, accepts non-empty.
    let mut rt_imap = rt(crate::system::scene_reauth_imap);
    click(&mut rt_imap, "reauth-submit");
    assert!(rt_imap.state.sys.reauth.as_ref().unwrap().error.is_some());
    type_into(&mut rt_imap, "reauth-secret", "app-pass-1234");
    click(&mut rt_imap, "reauth-submit");
    assert!(rt_imap.state.sys.reauth.is_none());

    // Resend API key re-entry requires `re_` prefix.
    let mut rt_rs = rt(crate::system::scene_reauth_resend);
    type_into(&mut rt_rs, "reauth-secret", "invalid-key");
    click(&mut rt_rs, "reauth-submit");
    assert!(rt_rs.state.sys.reauth.as_ref().unwrap().error.is_some());
    rt_rs.state.sys.reauth.as_mut().unwrap().secret = rune::TextEdit::new("re_valid_key_999");
    rt_rs.frame(1.0 / 60.0);
    click(&mut rt_rs, "reauth-submit");
    assert!(rt_rs.state.sys.reauth.is_none());
}

#[test]
fn cmd_r_reveals_check_all_drawer_and_collapses_when_done() {
    let mut rt = rt(crate::sample::inbox);
    assert!(rt.find("check-all-drawer").is_none());
    rt.key(cmd('r'));
    // Fast manual checks (< 2 s) must not flash the drawer.
    rt.frame(1.0 / 60.0);
    assert!(rt.find("check-all-drawer").is_none());
    // Past the 2 s threshold while still running, the drawer reveals.
    rt.frame(2.05);
    rt.frame(1.0 / 60.0);
    assert!(rt.find("check-all-drawer").is_some());
    let ids: Vec<_> = rt.state.accounts.iter().map(|a| a.id.clone()).collect();
    for id in ids {
        rt.state.finish_check_all_account(&id);
    }
    rt.invalidate();
    rt.frame(1.0 / 60.0);
    assert!(rt.find("check-all-drawer").is_none());
}

#[test]
fn reader_skeleton_waits_180ms_before_showing() {
    let mut rt = rt(|s| {
        crate::sample::inbox(s);
        s.body = crate::state::Body::default();
        s.sys.begin_body_load();
    });
    // At t = 50 ms, skeleton must NOT flash yet.
    rt.frame(0.05);
    assert!(rt.find("reader-skeleton").is_none());
    // Past 180 ms threshold, skeleton appears.
    rt.frame(0.20);
    rt.frame(0.02);
    assert!(rt.find("reader-skeleton").is_some());
    // Once body arrives, skeleton clears.
    let item = rt.state.items[0].clone();
    rt.state.body = crate::sample::body(&item);
    rt.frame(0.02);
    assert!(rt.find("reader-skeleton").is_none());
}

#[test]
fn error_cards_tls_disk_bounce_and_compose_failed_are_interactive() {
    // Bounce card: Raw notice toggles and Resend opens compose prefilled with closest contact.
    let mut rt_b = rt(crate::system::scene_bounce);
    assert!(rt_b.find("card-bounce").is_some());
    click(&mut rt_b, "err-bounce-raw");
    assert!(rt_b.state.sys.bounce.as_ref().unwrap().show_raw);
    click(&mut rt_b, "err-bounce-resend");
    assert_eq!(rt_b.state.compose.as_ref().unwrap().to.text, "mira@lakeside.example");

    // TLS mismatch: Inspect opens cert sheet, Trust pins & clears issue.
    let mut rt_t = rt(crate::system::scene_tls_warning);
    assert!(rt_t.find("card-tls-mismatch").is_some());
    click(&mut rt_t, "err-tls-inspect");
    assert!(rt_t.find("cert-inspect-sheet").is_some());
    click(&mut rt_t, "cert-trust");
    assert!(rt_t.state.sys.tls_issues.is_empty());
    assert!(rt_t.state.sys.cert_inspect.is_none());

    // Disk full: Trim clears low-disk warning.
    let mut rt_d = rt(crate::system::scene_disk_full);
    assert!(rt_d.find("card-disk-full").is_some());
    click(&mut rt_d, "err-disk-trim");
    assert!(!rt_d.state.sys.disk.as_ref().unwrap().low);

    // Compose failed footer: Re-auth opens reconnect sheet for the failing account.
    let mut rt_c = rt(crate::system::scene_compose_failed);
    assert!(matches!(rt_c.state.compose.as_ref().unwrap().send_state, crate::compose::SendState::Failed { is_auth: true, .. }));
    assert!(rt_c.find("compose-retry").is_some());
    click(&mut rt_c, "compose-reauth");
    assert!(rt_c.state.sys.reauth.is_some());
}

#[test]
fn inbox_09_deploy_alert_card_and_triage_bar_replace_reply() {
    let mut rt = rt(crate::sample_inbox::inbox_morning_briefing);
    assert!(rt.find("deploy-meta").is_some());
    assert!(rt.find("deploy-log").is_some());
    assert!(rt.find("deploy-open-logs").is_some());
    assert!(rt.find("automated-alert-bar").is_some());
    // Automated alerts can't be replied to; the bar triages instead.
    assert!(rt.find("docked-reply-trigger").is_none());
    let before = rt.state.items.len();
    click(&mut rt, "alert-archive");
    assert_eq!(rt.state.items.len(), before - 1);
}

#[test]
fn reading_02_offers_eight_identities_with_received_here() {
    let rt = rt(crate::sample_inbox::reading_02);
    let c = rt.state.compose.as_ref().expect("reply open");
    assert_eq!(c.choices.len(), 8);
    assert!(c.from_open);
    assert_eq!(c.sender_email(), "billing@northwind.example");
}

#[test]
fn states_08_menubar_counts_seven_needing_reply_across_four_mailboxes() {
    let mut s = AppState::new();
    crate::sample_inbox::states_08_needs_reply(&mut s);
    let nr = s.needs_reply_items();
    assert_eq!(nr.len(), 7);
    let accts: std::collections::HashSet<_> = nr.iter().map(|it| it.meta.account.clone()).collect();
    assert_eq!(accts.len(), 4);
}

#[test]
fn cross_account_copy_shows_progress_until_ops_report() {
    let mut rt = rt(crate::sample::inbox);
    rt.update(|s, _| {
        s.macos.copy_progress = Some(crate::macos::drag::CopyProgress {
            op_id: None,
            source_email: "support@fernhill.example".into(),
            source_color: 3,
            dest_label: "billing@northwind / Invoices".into(),
            dest_color: Some(1),
            stage: crate::macos::drag::CopyStage::Queued,
            done_text: "Copied to billing@northwind / Invoices & archived".into(),
        });
    });
    rt.frame(1.0 / 60.0);
    assert!(rt.find("copy-progress").is_some());
    // A transient failure keeps it; the finished copy swaps it for the undo toast.
    rt.update(|s, _| {
        s.ops_finished(vec![pm_sync::OpOutcome {
            op: 1,
            account: pm_core::AccountId::new("sample-0"),
            result: Err("timeout".into()),
            retrying: true,
        }])
    });
    assert!(rt.state.macos.copy_progress.is_some());
    rt.update(|s, _| s.ops_finished(vec![]));
    rt.frame(1.0 / 60.0);
    assert!(rt.state.macos.copy_progress.is_none());
    assert!(rt.state.fx.toast.as_ref().is_some_and(|t| t.text.starts_with("Copied to")));
    assert!(rt.find("copy-progress").is_none());
}

#[test]
fn states_04_replies_from_healthy_mailbox_while_outlook_needs_sign_in() {
    let rt = rt(crate::system::scene_states_04);
    assert!(!rt.state.sys.auth_expired.is_empty());
    let c = rt.state.compose.as_ref().expect("inline reply open");
    assert_eq!(c.surface, crate::compose::ComposeSurface::Inline);
    assert_eq!(c.sender_email(), "support@fernhill.example");
}

#[test]
fn reading_02_from_dropdown_anchors_above_pill_and_shows_product_names() {
    let mut rt = rt(crate::sample_inbox::reading_02);
    settle(&mut rt);
    let els = rt.elements();
    let pill = els.iter().find(|e| e.key.as_deref() == Some("compose-from")).expect("compose-from pill").rect;
    let menu = els.iter().find(|e| e.key.as_deref() == Some("compose-from-menu")).expect("compose-from-menu").rect;
    // ElementInfo.rect is [x, y, w, h]. Menu floats above the From pill (over the message) and aligns with its left edge.
    let menu_bottom = menu[1] + menu[3];
    assert!(menu_bottom < pill[1], "expected menu bottom ({menu_bottom}) above From pill top ({})", pill[1]);
    assert!((menu[0] - pill[0]).abs() <= 2.0, "expected menu left ({}) aligned to From pill left ({})", menu[0], pill[0]);
    assert!((menu[2] - 548.0).abs() <= 2.0, "expected 548 pt width matching Doop, got {}", menu[2]);

    let c = rt.state.compose.as_ref().expect("inline reply open");
    let labels: Vec<&str> = c.choices.iter().map(|ch| ch.provider_label.as_str()).collect();
    assert_eq!(
        labels,
        vec![
            "Google Workspace",
            "Google Workspace",
            "Microsoft Outlook",
            "Microsoft 365",
            "Resend Inboxes",
            "Resend Inboxes",
            "Fastmail · IMAP",
            "iCloud Mail",
        ]
    );
}

#[test]
fn saved_setup_provider_choice_drives_identities_hud_and_sidebar() {
    let mut rt = rt(|s| {
        crate::sample_inbox::inbox_unified(s);
        // Replace account 0's host with a custom proxy host, then record ProviderChoice::Fastmail.
        if let Some(im) = s.accounts[0].imap.as_mut() {
            im.imap.host = "mail.custom-proxy.example".into();
        }
        let key = crate::rules::mailbox_key(&s.accounts[0]);
        s.prefs.account_prefs_mut(&key).provider_choice = Some(ProviderChoice::Fastmail);
    });
    assert_eq!(rt.state.provider_name(&rt.state.accounts[0]), "Fastmail · IMAP");
    let choices = rt.state.sender_choices();
    assert_eq!(choices[0].provider_label, "Fastmail · IMAP");

    // Account HUD shows the resolved product name.
    rt.update(|s, _| s.account_hud = Some(1));
    rt.frame(1.0 / 60.0);
    let hud_texts: Vec<String> = rt.elements().into_iter().filter_map(|e| e.text).collect();
    assert!(hud_texts.iter().any(|t| t.contains("alex@northwind.example · Fastmail · IMAP")), "HUD texts: {hud_texts:?}");

    // Collapsed rail tooltip includes the resolved product name.
    rt.update(|s, _| {
        s.account_hud = None;
        s.inbox.sidebar_collapsed = true;
        s.inbox.rail_hover = Some(crate::inbox_view::RailHover {
            key: format!("f-acct-{}", s.accounts[0].id),
            label: s.accounts[0].label().to_owned(),
            provider: Some(s.provider_name(&s.accounts[0]).to_owned()),
            unread: Some(9),
            dot_hue: Some(0),
            shortcut: Some("⌘1".into()),
            y_hint: 300,
        });
    });
    rt.frame(1.0 / 60.0);
    let tip_texts: Vec<String> = rt.elements().into_iter().filter_map(|e| e.text).collect();
    assert!(tip_texts.iter().any(|t| t.contains("Fastmail · IMAP")), "rail tooltip texts: {tip_texts:?}");
}

#[test]
fn live_cross_account_copy_fake_imap_drives_progress_panel_to_undo_toast() {
    use pm_core::{
        Account, AccountId, Address, Endpoint, Flags, ImapSettings, Mailbox, MailboxId, MailboxRole, MessageMeta, ProviderKind, Security,
        ThreadId,
    };
    use pm_sync::fake_imap::{AppendFault, FakeImap};

    let tokio_rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let (mut store, src_acct, dst_acct, op_id, raw) = {
        let mut store = pm_store::Store::open_in_memory().unwrap();
        let src = Account {
            id: AccountId::new("live-src"),
            provider: ProviderKind::Imap,
            email: "support@fernhill.example".into(),
            display_name: Some("Fernhill support".into()),
            color: 3,
            imap: Some(ImapSettings {
                imap: Endpoint::new("imap.fernhill.example", 993, Security::Plain),
                smtp: Endpoint::new("smtp.fernhill.example", 465, Security::Plain),
                username: "support@fernhill.example".into(),
            }),
            aliases: Vec::new(),
            parent: None,
            send_mode: pm_core::SendMode::Unknown,
        };
        let dst = Account {
            id: AccountId::new("live-dst"),
            provider: ProviderKind::Imap,
            email: "billing@northwind.example".into(),
            display_name: Some("billing@northwind".into()),
            color: 1,
            imap: Some(ImapSettings {
                imap: Endpoint::new("imap.gmail.com", 993, Security::Plain),
                smtp: Endpoint::new("smtp.gmail.com", 465, Security::Plain),
                username: "billing@northwind.example".into(),
            }),
            aliases: Vec::new(),
            parent: None,
            send_mode: pm_core::SendMode::Unknown,
        };
        store.upsert_account(&src).unwrap();
        store.upsert_account(&dst).unwrap();
        let src_inbox = Mailbox {
            id: MailboxId::for_remote(&src.id, "INBOX"),
            account: src.id.clone(),
            remote_name: "INBOX".into(),
            name: "Inbox".into(),
            role: MailboxRole::Inbox,
            uid_validity: Some(1),
            unread: 1,
            total: 1,
        };
        let src_archive = Mailbox {
            id: MailboxId::for_remote(&src.id, "Archive"),
            account: src.id.clone(),
            remote_name: "Archive".into(),
            name: "Archive".into(),
            role: MailboxRole::Archive,
            uid_validity: Some(1),
            unread: 0,
            total: 0,
        };
        let dst_invoices = Mailbox {
            id: MailboxId::for_remote(&dst.id, "Invoices"),
            account: dst.id.clone(),
            remote_name: "Invoices".into(),
            name: "Invoices".into(),
            role: MailboxRole::Other,
            uid_validity: Some(1),
            unread: 0,
            total: 0,
        };
        store.upsert_mailbox(&src_inbox).unwrap();
        store.upsert_mailbox(&src_archive).unwrap();
        store.upsert_mailbox(&dst_invoices).unwrap();
        let msg_id = pm_core::MessageId::imap(&src_inbox.id, 1, 77);
        let meta = MessageMeta {
            id: msg_id.clone(),
            account: src.id.clone(),
            mailbox: src_inbox.id.clone(),
            uid: 77,
            remote_id: None,
            message_id: Some("<live-77@oakline.example>".into()),
            in_reply_to: None,
            references: Vec::new(),
            thread: ThreadId::new("t-live-77"),
            from: Some(Address::new(Some("Sam Okafor"), "sam@oakline.example")),
            to: vec![Address::new(None, "support@fernhill.example")],
            cc: Vec::new(),
            subject: "Invoice INV-2291".into(),
            snippet: "Attached invoice.".into(),
            date: 1_764_800_000,
            flags: Flags::default(),
            size: 140,
            has_attachments: false,
        };
        store.upsert_messages(&mut [meta]).unwrap();
        let op_id = store
            .apply_action(
                &msg_id,
                &pm_core::MailAction::CopyThenArchive {
                    target_account: dst.id.clone(),
                    target_mailbox: dst_invoices.id.clone(),
                    target_remote_name: "Invoices".into(),
                },
                1_764_800_100,
            )
            .unwrap();
        let raw = b"From: Sam Okafor <sam@oakline.example>\r\nTo: support@fernhill.example\r\nSubject: Invoice INV-2291\r\n\r\nRevised PDF attached.\r\n".to_vec();
        (store, src, dst, op_id, raw)
    };

    let mut ui = rt(crate::sample::inbox);
    ui.update(|s, _| {
        s.macos.copy_progress = Some(crate::macos::drag::CopyProgress {
            op_id: Some(op_id),
            source_email: src_acct.email.clone(),
            source_color: src_acct.color,
            dest_label: "billing@northwind / Invoices".into(),
            dest_color: Some(dst_acct.color),
            stage: crate::macos::drag::CopyStage::Queued,
            done_text: "Copied to billing@northwind / Invoices & archived".into(),
        });
    });
    ui.frame(1.0 / 60.0);
    assert!(ui.find("copy-progress").is_some(), "progress panel visible before pm-sync starts");

    // Unrelated op completion must NOT clear this in-flight cross-account copy.
    ui.update(|s, _| {
        s.ops_finished(vec![pm_sync::OpOutcome {
            op: op_id + 999,
            account: src_acct.id.clone(),
            result: Ok(pm_sync::Applied::Done(None)),
            retrying: false,
        }]);
    });
    ui.frame(1.0 / 60.0);
    assert!(ui.find("copy-progress").is_some(), "unrelated op must not dismiss copy progress");

    // Run real pm_sync::cross_account_copy against two in-memory fake IMAP servers (no network).
    let src_server = FakeImap::new();
    src_server.insert_message("INBOX", 77, raw.clone());
    let dst_server = FakeImap::new();
    dst_server.ensure_mailbox("Invoices");

    let ops = store.claim_ops(1_764_800_100, 10).unwrap();
    let (res, emitted) = tokio_rt.block_on(async {
        let src_p = src_server.provider(src_acct.id.clone(), &src_acct.email);
        let dst_p = dst_server.provider(dst_acct.id.clone(), &dst_acct.email);
        let mut events = Vec::new();
        let res = pm_sync::cross_account_copy(&ops[0], None, &src_p, &dst_p, "Invoices", |ev| events.push(ev)).await;
        (res, events)
    });
    assert!(res.is_ok());
    assert_eq!(dst_server.appended().len(), 1);
    assert_eq!(dst_server.appended()[0].raw, raw);
    assert!(!src_server.has_uid("INBOX", 77));

    // Replay every live pm-sync event into AppState and verify the UI transitions through stages -> undo toast.
    for ev in emitted {
        let is_done = matches!(ev, pm_sync::CopyEvent::Completed { .. });
        ui.update(move |s, _| s.on_copy_event(ev));
        ui.frame(1.0 / 60.0);
        if !is_done {
            assert!(ui.find("copy-progress").is_some(), "progress panel stays mounted during intermediate stage");
            assert!(ui.state.fx.toast.is_none(), "no premature undo toast before completion");
        }
    }
    let outcomes = pm_sync::record_results(&store, &ops, vec![res], 1_764_800_105).unwrap();
    ui.update(move |s, _| s.ops_finished(outcomes));
    ui.frame(1.0 / 60.0);

    assert!(ui.state.macos.copy_progress.is_none());
    assert!(ui.find("copy-progress").is_none());
    assert!(ui.find("triage-toast-layer").is_some(), "undo toast replaces progress panel after completion");
    assert!(ui.find("toast-undo").is_some(), "undo button is mounted on the handoff toast");
    assert_eq!(ui.state.fx.toast.as_ref().unwrap().text, "Copied to billing@northwind / Invoices & archived");

    // Permanent IMAP refusal clears progress panel without emitting a false "Copied" undo toast.
    dst_server.set_append_fault(AppendFault::Reject("Mailbox full".into()));
    src_server.insert_message("INBOX", 78, raw);
    let fail_op = pm_store::Op { uid: 78, id: op_id + 1, ..ops[0].clone() };
    ui.update(|s, _| {
        s.fx.toast = None;
        s.macos.copy_progress = Some(crate::macos::drag::CopyProgress {
            op_id: Some(fail_op.id),
            source_email: src_acct.email.clone(),
            source_color: src_acct.color,
            dest_label: "billing@northwind / Invoices".into(),
            dest_color: Some(dst_acct.color),
            stage: crate::macos::drag::CopyStage::Queued,
            done_text: "Copied to billing@northwind / Invoices & archived".into(),
        });
    });
    let fail_events = tokio_rt.block_on(async {
        let src_p = src_server.provider(src_acct.id.clone(), &src_acct.email);
        let dst_p = dst_server.provider(dst_acct.id.clone(), &dst_acct.email);
        let mut events = Vec::new();
        let _ = pm_sync::cross_account_copy(&fail_op, None, &src_p, &dst_p, "Invoices", |ev| events.push(ev)).await;
        events
    });
    for ev in fail_events {
        ui.update(move |s, _| s.on_copy_event(ev));
        ui.frame(1.0 / 60.0);
    }
    assert!(ui.state.macos.copy_progress.is_none());
    assert!(ui.state.fx.toast.is_none(), "refusal must not show a Copied undo toast");
    assert!(ui.state.notice.as_ref().is_some_and(|(m, err)| *err && m.contains("Couldn't copy message")));
}

#[test]
fn m2_drag_counts_conversations_not_messages_inside_thread() {
    let mut rt = rt(crate::sample::inbox);
    settle(&mut rt);
    let idx = rt.state.items.iter().position(|it| it.thread_count > 1).expect("sample has multi-message thread");
    assert!(rt.state.items[idx].thread_count >= 2);
    let msg_key = rt.state.items[idx].meta.id.as_str().to_owned();
    let (x, y) = rt.find(&msg_key).expect("multi-message row mounted");

    // Dragging one multi-message thread counts as 1 dragged conversation.
    rt.pointer_down(x, y);
    rt.pointer_move(x - 30.0, y);
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.macos.drag.row.as_ref().map(|d| d.thread_count), Some(1));
    rt.pointer_up(x - 30.0, y);
    settle(&mut rt);

    // Dragging a checked row in a 3-row bulk selection counts 3 conversations.
    for k in 0..3 {
        let id = rt.state.items[k].meta.id.clone();
        rt.state.inbox.bulk_selected.push(id);
    }
    rt.invalidate();
    settle(&mut rt);
    let first_key = rt.state.items[0].meta.id.as_str().to_owned();
    let (bx, by) = rt.find(&first_key).expect("bulk row mounted");
    rt.pointer_down(bx, by);
    rt.pointer_move(bx - 30.0, by);
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.macos.drag.row.as_ref().map(|d| d.thread_count), Some(3));
    rt.pointer_up(bx - 30.0, by);
}

#[test]
fn m2_states_03_shows_queued_badge_on_row_and_omits_overlapping_reply_bar() {
    let mut rt = rt(crate::system::scene_states_03);
    settle(&mut rt);
    let queued_src = rt
        .state
        .sys
        .outbox
        .iter()
        .find_map(|d| d.source.as_ref().map(|m| m.as_str().to_owned()))
        .expect("states-03 has queued reply tied to a thread");
    assert!(rt.find(&format!("row-queued-{queued_src}")).is_some(), "queued badge should appear on the row");
    assert!(rt.find("docked-reply-trigger").is_none(), "resting docked reply bar omitted while queued card is shown");
    assert!(rt.find("offline-toast").is_some());
}

#[test]
fn m2_states_05_and_06_boards_have_zero_footer_overlap() {
    for (setup, grid_key, footer_key) in [
        (crate::system::scene_states_05 as fn(&mut AppState), "errors-board-grid", "errors-board-footer"),
        (crate::system::scene_states_06 as fn(&mut AppState), "loading-board-grid", "loading-board-footer"),
    ] {
        let mut rt = rt(setup);
        settle(&mut rt);
        let els = rt.elements();
        let grid = els.iter().find(|e| e.key.as_deref() == Some(grid_key)).expect("board grid").rect;
        let footer = els.iter().find(|e| e.key.as_deref() == Some(footer_key)).expect("board footer").rect;
        assert!(
            footer[1] >= grid[1] + grid[3] - 0.5,
            "{footer_key} top ({}) must not overlap {grid_key} bottom ({})",
            footer[1],
            grid[1] + grid[3]
        );
    }
}

#[test]
fn m2_settings_08_privacy_shows_never_collected_and_10s_undo_default() {
    let mut rt = rt(|s| crate::sample::settings(s, crate::settings::Section::Privacy));
    settle(&mut rt);
    assert!(rt.find("priv-never-collected").is_some());
    assert!(rt.find("crash-toggle").is_some());
    assert!(!rt.state.crash_reports);
    assert_eq!(rt.state.undo_send_secs, 10);
}

#[test]
fn m2_states_02_first_sync_summary_pause_and_click_row() {
    let mut rt = rt(crate::onboarding::samples::first_sync);
    settle(&mut rt);
    let sum = crate::onboarding::sync_summary(&rt.state);
    assert_eq!(sum.total_accounts, 8);
    assert_eq!(sum.syncing, 3);
    assert_eq!(sum.ready, 3);
    assert_eq!(sum.queued, 2);
    assert_eq!(sum.indexed, 41_220);
    assert_eq!(sum.overall_pct, 55);
    assert_eq!(sum.eta_label.as_deref(), Some("~2 min remaining"));

    assert!(!rt.state.onboarding.backfill_paused);
    click(&mut rt, "sync-pause-backfill");
    assert!(rt.state.onboarding.backfill_paused);
    click(&mut rt, "sync-pause-backfill");
    assert!(!rt.state.onboarding.backfill_paused);

    let first_id = rt.state.items[0].meta.id.as_str().to_owned();
    click(&mut rt, &format!("arriving-{first_id}"));
    assert!(!rt.state.onboarding.sync_panel);
    assert_eq!(rt.state.selected, Some(0));
}

#[test]
fn m2_motion_cmp_grow_expands_docked_row_from_bottom() {
    let mut rt = rt(|s| {
        crate::sample::inbox(s);
        s.clock_now = Some(crate::sample::now());
    });
    settle(&mut rt);
    let rest_rect = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("reader-docked-row")).expect("docked row").rect;
    let rest_bottom = rest_rect[1] + rest_rect[3];

    press(&mut rt, Key::Text("r".into()));
    rt.frame(1.0 / 60.0);
    let mid_rect = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("reader-docked-row")).expect("gliding docked row").rect;
    settle(&mut rt);
    let open_rect = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("reader-docked-row")).expect("open docked row").rect;
    let open_bottom = open_rect[1] + open_rect[3];

    assert!(open_rect[3] > rest_rect[3] + 100.0, "inline composer grew taller ({} -> {})", rest_rect[3], open_rect[3]);
    assert!(
        mid_rect[3] > rest_rect[3] && mid_rect[3] < open_rect[3],
        "docked row height glides between {} and {}, got {}",
        rest_rect[3],
        open_rect[3],
        mid_rect[3]
    );
    assert!((open_bottom - rest_bottom).abs() < 1.0, "bottom edge stays anchored ({rest_bottom} vs {open_bottom})");
}

#[test]
fn m2_motion_reading_and_focus_modes_tuck_sidebar_and_list() {
    let mut rt = rt(crate::sample::inbox);
    settle(&mut rt);
    let width = |rt: &Runtime<AppState>, key: &str| {
        rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key)).map(|e| e.rect[2]).unwrap_or(-1.0)
    };
    assert!((width(&rt, "sidebar") - 240.0).abs() < 1.0);
    assert!((width(&rt, "list") - 400.0).abs() < 1.0);

    // Enter Reading Mode (Cmd+Shift+R): sidebar and list glide from 240/400 -> 0.
    rt.key(KeyEvent { key: Key::Command('r'), mods: Mods { cmd: true, shift: true, ..Mods::default() } });
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    let mid_sb = width(&rt, "sidebar");
    let mid_list = width(&rt, "list");
    assert!(mid_sb > 1.0 && mid_sb < 239.0, "sidebar width should glide mid-flight, got {mid_sb}");
    assert!(mid_list > 1.0 && mid_list < 399.0, "list width should glide mid-flight, got {mid_list}");
    settle(&mut rt);
    assert!(width(&rt, "sidebar") < 1.0);
    assert!(width(&rt, "list") < 1.0);
    assert!(rt.find("reading-mode").is_some());
    assert!(rt.find("reading-progress-fill").is_some());

    // Escape returns to inbox and glides panes back out.
    press(&mut rt, Key::Escape);
    settle(&mut rt);
    assert!((width(&rt, "sidebar") - 240.0).abs() < 1.0);
    assert!((width(&rt, "list") - 400.0).abs() < 1.0);

    // Focus mode compose also tucks sidebar and list cleanly.
    press(&mut rt, Key::Text("c".into()));
    settle(&mut rt);
    click(&mut rt, "compose-focus-btn");
    settle(&mut rt);
    assert!(rt.find("compose-focus").is_some());
    assert!(width(&rt, "sidebar") < 1.0);
    assert!(width(&rt, "list") < 1.0);
    click(&mut rt, "compose-focus-exit");
    settle(&mut rt);
    assert!((width(&rt, "sidebar") - 240.0).abs() < 1.0);
    assert!((width(&rt, "list") - 400.0).abs() < 1.0);
}

#[test]
fn m2_sample_names_exclude_jules_patel_and_priya() {
    let mut s = AppState::new();
    crate::sample::inbox(&mut s);
    for it in &s.items {
        let from = it.meta.from.as_ref().map(|a| format!("{} {}", a.display(), a.email)).unwrap_or_default();
        assert!(!from.contains("Jules Patel"), "unexpected Jules Patel in sample items");
        assert!(!from.contains("priya.p@"), "unexpected priya.p@ in sample items");
    }
    for c in &s.contacts {
        assert!(!c.name.as_deref().unwrap_or("").contains("Jules Patel"));
        assert!(!c.email.contains("priya.p@"));
    }
    let mut b = AppState::new();
    crate::system::scene_bounce(&mut b);
    let bounce = b.sys.bounce.as_ref().expect("bounce sample");
    assert!(!bounce.report.recipient.contains("priya.p@"));
}

fn find_text(rt: &Runtime<AppState>, needle: &str) -> bool {
    rt.elements().into_iter().any(|e| e.text.as_deref().is_some_and(|t| t.contains(needle)))
}

#[test]
fn microsoft_add_cancel_resets_state_and_stale_results_are_ignored() {
    let mut rt = rt(|s| {
        crate::sample::inbox(s);
        s.open_add_account();
        s.add.choice = ProviderChoice::Microsoft;
        s.add.form = true;
        s.add.email = rune::TextEdit::new("alex@contoso.example");
    });

    assert!(rt.find("connect").is_some());
    assert!(rt.find("cancel-oauth").is_none());
    assert!(find_text(&rt, "↵ connect · esc back"));

    click(&mut rt, "connect");
    assert!(rt.state.add.busy);
    let seq1 = rt.state.add.oauth_seq;
    assert!(seq1 > 0);
    let url1 = rt.state.add.oauth_url.clone().expect("authorize url");
    let parsed = url::Url::parse(&url1).unwrap();
    let q: std::collections::HashMap<_, _> = parsed.query_pairs().into_owned().collect();
    assert_eq!(q.get("login_hint").map(String::as_str), Some("alex@contoso.example"));
    assert!(!q.contains_key("prompt"), "login_hint omits prompt=select_account");

    // Primary button became secondary Cancel, footer reads "esc cancel", utility actions show.
    assert!(rt.find("connect").is_none());
    assert!(rt.find("cancel-oauth").is_some());
    assert!(rt.find("open-microsoft-again").is_some());
    assert!(rt.find("copy-oauth").is_some());
    assert!(find_text(&rt, "esc cancel"));

    // Cancel resets form to clean idle state.
    click(&mut rt, "cancel-oauth");
    assert!(!rt.state.add.busy);
    assert!(rt.state.add.oauth_url.is_none());
    assert!(rt.state.add.error.is_none());
    assert!(rt.state.add.note.is_none());
    assert_eq!(rt.state.add.oauth_seq, 0);
    assert!(rt.find("connect").is_some());

    // Any stale results for the cancelled attempt are ignored.
    assert!(!rt.state.add.apply_oauth_url(seq1, "https://example.invalid/late".into()));
    assert!(!rt.state.add.mark_oauth_received(seq1));
    assert!(!rt.state.add.finish_oauth_timeout(seq1));
    assert!(!rt.state.add.finish_oauth_browser_cancelled(seq1));
    assert!(!rt.state.add.fail_oauth(seq1, "late error".into()));
    assert!(rt.state.add.oauth_url.is_none());
    assert!(rt.state.add.error.is_none());
    assert!(rt.state.add.note.is_none());
}

#[test]
fn microsoft_add_restart_produces_new_url_and_copy_uses_current() {
    let mut rt = rt(|s| {
        crate::sample::inbox(s);
        s.open_add_account();
        s.add.choice = ProviderChoice::Microsoft;
        s.add.form = true;
        s.add.email = rune::TextEdit::new("alex@contoso.example");
    });
    let cb = rune::clipboard::memory();
    rt.use_clipboard(&cb);

    click(&mut rt, "connect");
    let seq1 = rt.state.add.oauth_seq;
    let url1 = rt.state.add.oauth_url.clone().unwrap();
    let state1 = url::Url::parse(&url1).unwrap().query_pairs().find(|(k, _)| k == "state").map(|(_, v)| v.into_owned()).unwrap();

    // Email stays editable while waiting and editing it does NOT auto-restart.
    rt.state.add.email = rune::TextEdit::new("jordan@brightwater.example");
    rt.frame(1.0 / 60.0);
    assert!(rt.state.add.busy);
    assert_eq!(rt.state.add.oauth_seq, seq1);
    assert_eq!(rt.state.add.oauth_url.as_deref(), Some(url1.as_str()));

    // Clicking "Open Microsoft again" cancels seq1 and starts a fresh attempt with a new URL/state.
    click(&mut rt, "open-microsoft-again");
    let seq2 = rt.state.add.oauth_seq;
    let url2 = rt.state.add.oauth_url.clone().unwrap();
    let parsed2 = url::Url::parse(&url2).unwrap();
    let q2: std::collections::HashMap<_, _> = parsed2.query_pairs().into_owned().collect();
    assert!(seq2 > seq1);
    assert_ne!(url2, url1);
    assert_ne!(q2["state"], state1);
    assert_eq!(q2.get("login_hint").map(String::as_str), Some("jordan@brightwater.example"));
    assert!(!q2.contains_key("prompt"));

    // Late results from seq1 cannot clobber seq2.
    assert!(!rt.state.add.fail_oauth(seq1, "stale failure".into()));
    assert!(!rt.state.add.finish_oauth_browser_cancelled(seq1));
    assert!(rt.state.add.busy);
    assert_eq!(rt.state.add.oauth_seq, seq2);

    // "Copy the sign-in link" copies the CURRENT attempt's URL (url2).
    click(&mut rt, "copy-oauth");
    assert!(rt.state.copied);
    assert_eq!(cb.text().as_deref().map(String::as_str), Some(url2.as_str()));
}

#[test]
fn microsoft_add_esc_and_back_cancel_in_sheet_and_onboarding() {
    // 1. Add-mailbox sheet.
    let mut rt = rt(|s| {
        crate::sample::inbox(s);
        s.open_add_account();
        s.add.choice = ProviderChoice::Microsoft;
        s.add.form = true;
        s.add.email = rune::TextEdit::new("alex@contoso.example");
    });
    click(&mut rt, "connect");
    assert!(rt.state.add.busy);

    // Focus the email input, then press Esc: cancels the waiting attempt and keeps the form open.
    click(&mut rt, "email");
    press(&mut rt, Key::Escape);
    assert!(!rt.state.add.busy);
    assert!(rt.state.add.oauth_url.is_none());
    assert!(rt.state.add.form, "first Esc cancels waiting attempt without closing form");

    // Second Esc while idle returns to provider picker.
    press(&mut rt, Key::Escape);
    assert!(!rt.state.add.form);

    // Re-enter form, start waiting, click Back: cancels AND navigates back to picker.
    click(&mut rt, "continue");
    assert!(rt.state.add.form);
    click(&mut rt, "connect");
    assert!(rt.state.add.busy);
    click(&mut rt, "back");
    assert!(!rt.state.add.busy);
    assert!(rt.state.add.oauth_url.is_none());
    assert!(!rt.state.add.form);

    // 2. Onboarding Providers step.
    let mut onb = self::rt(crate::onboarding::samples::microsoft);
    click(&mut onb, "connect");
    assert!(onb.state.add.busy);
    assert!(find_text(&onb, "esc cancel"));
    press(&mut onb, Key::Escape);
    assert!(!onb.state.add.busy);
    assert!(onb.state.add.form);
    click(&mut onb, "connect");
    assert!(onb.state.add.busy);
    click(&mut onb, "back");
    assert!(!onb.state.add.busy);
    assert!(!onb.state.add.form);
}

#[test]
fn onboarding_reconnect_passes_microsoft_address_as_login_hint() {
    let mut rt = rt(|s| {
        crate::onboarding::samples::reconnect(s);
        s.sample = false;
    });
    let ms_id = rt.state.accounts.iter().find(|a| a.provider == pm_core::ProviderKind::Graph).unwrap().id.clone();
    let expected_email = rt.state.account(&ms_id).unwrap().email.clone();
    crate::onboarding::reconnect(&mut rt.state, &ms_id);
    rt.frame(1.0 / 60.0);
    assert!(rt.state.add.form);
    assert!(rt.state.add.busy);
    assert_eq!(rt.state.add.email.text, expected_email);
    let url = rt.state.add.oauth_url.clone().expect("reconnect generates authorize url");
    let q: std::collections::HashMap<_, _> = url::Url::parse(&url).unwrap().query_pairs().into_owned().collect();
    assert_eq!(q.get("login_hint").map(String::as_str), Some(expected_email.as_str()));
    assert!(!q.contains_key("prompt"));
}

#[test]
fn microsoft_access_denied_and_timeout_reset_to_friendly_idle_via_loopback() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let rt_io = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let (query, http_resp, attempt) = rt_io.block_on(async {
        let lb = pm_sync::graph::oauth::Loopback::bind().await.unwrap();
        let attempt =
            pm_sync::graph::oauth::Attempt::new(&lb.redirect_uri, Some("alex@contoso.example"), pm_sync::graph::oauth::SCOPES).unwrap();
        let port: u16 = lb.redirect_uri.rsplit(':').next().unwrap().parse().unwrap();
        let waiter = tokio::spawn(lb.wait_cancellable(std::time::Duration::from_secs(5), std::future::pending()));
        let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let req = format!("GET /?error=access_denied&state={} HTTP/1.1\r\nHost: localhost\r\n\r\n", attempt.state);
        s.write_all(req.as_bytes()).await.unwrap();
        let mut resp = String::new();
        s.read_to_string(&mut resp).await.unwrap();
        let pm_sync::graph::oauth::WaitOutcome::Redirect(q) = waiter.await.unwrap().unwrap() else {
            panic!("expected redirect");
        };
        (q, resp, attempt)
    });

    assert!(http_resp.contains("Sign-in cancelled. You can close this tab."));
    assert_eq!(attempt.accept_redirect(&query).unwrap(), pm_sync::graph::oauth::RedirectOutcome::Cancelled("access_denied".into()));

    let mut ui = rt(|s| {
        crate::sample::inbox(s);
        s.open_add_account();
        s.add.choice = ProviderChoice::Microsoft;
        s.add.form = true;
    });
    click(&mut ui, "connect");
    let seq = ui.state.add.oauth_seq;
    ui.update(|s, _| {
        assert!(s.add.finish_oauth_browser_cancelled(seq));
    });
    ui.frame(1.0 / 60.0);
    assert!(!ui.state.add.busy);
    assert!(ui.state.add.oauth_url.is_none());
    assert!(ui.state.add.error.is_none(), "user cancel must not show an error banner");
    assert_eq!(ui.state.add.note.as_deref(), Some("You cancelled in Microsoft."));
    assert!(ui.find("oauth-note").is_some());

    // Timeout resets to idle with muted timeout note.
    click(&mut ui, "connect");
    let seq2 = ui.state.add.oauth_seq;
    ui.update(|s, _| {
        assert!(s.add.finish_oauth_timeout(seq2));
    });
    ui.frame(1.0 / 60.0);
    assert!(!ui.state.add.busy);
    assert!(ui.state.add.error.is_none());
    assert_eq!(ui.state.add.note.as_deref(), Some("Sign-in timed out. Try again."));
    assert!(ui.find("oauth-note").is_some());
}

#[test]
fn microsoft_focus_return_shows_abandonment_prompt_after_grace() {
    let mut ui = rt(|s| {
        crate::sample::inbox(s);
        s.open_add_account();
        s.add.choice = ProviderChoice::Microsoft;
        s.add.form = true;
        s.add.email = rune::TextEdit::new("alex@contoso.example");
    });

    click(&mut ui, "connect");
    assert!(ui.find("oauth-abandoned").is_none());

    // Browser takes focus, then user closes it and returns to Penmail.
    ui.window_focus(false);
    ui.frame(0.1);
    ui.window_focus(true);
    ui.frame(0.1);
    assert!(!ui.state.add.oauth_abandoned, "grace period has not elapsed yet");
    assert!(ui.find("oauth-abandoned").is_none());

    // Leaving focus again before 2 s cancels the grace timer.
    ui.frame(1.0);
    ui.window_focus(false);
    ui.frame(1.0 / 60.0);
    ui.frame(2.5);
    assert!(!ui.state.add.oauth_abandoned, "leaving app clears focus-return timer");

    // Returning again and waiting past the 2 s grace reveals the calm prompt.
    ui.window_focus(true);
    ui.frame(0.1);
    ui.frame(2.1);
    assert!(ui.state.add.oauth_abandoned);
    assert!(ui.find("oauth-abandoned").is_some());
    assert!(ui.find("abandoned-cancel").is_some());
    assert!(ui.find("abandoned-open-again").is_some());
    assert!(find_text(&ui, "Still signing in? If you closed the browser, cancel or open Microsoft again."));

    // Clicking "Open again" inside the prompt restarts with a fresh attempt and hides the prompt.
    let old_seq = ui.state.add.oauth_seq;
    click(&mut ui, "abandoned-open-again");
    assert!(ui.state.add.oauth_seq > old_seq);
    assert!(!ui.state.add.oauth_abandoned);
    assert!(ui.find("oauth-abandoned").is_none());

    // If the loopback receives a redirect during the grace window, the prompt stays hidden.
    let seq = ui.state.add.oauth_seq;
    ui.window_focus(false);
    ui.frame(0.1);
    ui.window_focus(true);
    ui.frame(0.5);
    ui.update(|s, _| {
        assert!(s.add.mark_oauth_received(seq));
    });
    ui.frame(2.5);
    assert!(!ui.state.add.oauth_abandoned);
    assert!(ui.find("oauth-abandoned").is_none());

    // Fallback: if window focus never bounces (non-sample), prompt still appears after 45 s.
    let mut fallback = rt(|s| {
        crate::sample::inbox(s);
        s.open_add_account();
        s.add.choice = ProviderChoice::Microsoft;
        s.add.form = true;
        s.sample = false;
    });
    click(&mut fallback, "connect");
    fallback.frame(20.0);
    assert!(!fallback.state.add.oauth_abandoned);
    fallback.frame(26.0);
    assert!(fallback.state.add.oauth_abandoned);
    assert!(fallback.find("oauth-abandoned").is_some());
}

#[test]
fn microsoft_reauth_cancel_restart_esc_and_abandonment() {
    let mut ui = rt(|s| {
        crate::system::scene_reauth_microsoft(s);
        s.sample = false;
    });
    let cb = rune::clipboard::memory();
    ui.use_clipboard(&cb);

    click(&mut ui, "reauth-submit");
    let seq1 = ui.state.sys.reauth.as_ref().unwrap().oauth_seq;
    let url1 = ui.state.sys.reauth.as_ref().unwrap().oauth_url.clone().unwrap();
    assert!(seq1 > 0);
    assert!(ui.find("reauth-cancel-oauth").is_some());
    assert!(ui.find("reauth-open-again").is_some());
    assert!(ui.find("reauth-copy-url").is_some());

    // Focus return reveals abandonment prompt on reauth sheet too.
    ui.window_focus(false);
    ui.frame(0.1);
    ui.window_focus(true);
    ui.frame(0.1);
    ui.frame(2.1);
    assert!(ui.find("reauth-abandoned").is_some());

    // Restart produces a new URL and seq; Copy copies the new URL.
    click(&mut ui, "reauth-open-again");
    let seq2 = ui.state.sys.reauth.as_ref().unwrap().oauth_seq;
    let url2 = ui.state.sys.reauth.as_ref().unwrap().oauth_url.clone().unwrap();
    assert!(seq2 > seq1);
    assert_ne!(url2, url1);
    assert!(!ui.state.sys.reauth.as_ref().unwrap().oauth_abandoned);
    click(&mut ui, "reauth-copy-url");
    assert_eq!(cb.text().as_deref().map(String::as_str), Some(url2.as_str()));

    // Stale seq1 result is ignored.
    assert!(!ui.state.finish_reauth_timeout(seq1));
    assert!(ui.state.sys.reauth.as_ref().unwrap().busy);

    // Esc cancels waiting attempt to idle; second Esc closes the reauth sheet.
    press(&mut ui, Key::Escape);
    assert!(ui.state.sys.reauth.is_some());
    assert!(!ui.state.sys.reauth.as_ref().unwrap().busy);
    press(&mut ui, Key::Escape);
    assert!(ui.state.sys.reauth.is_none());

    // Reopen, start, access_denied -> friendly idle note.
    let aid = ui.state.accounts[2].id.clone();
    ui.update(|s, _| s.open_reauth(&aid));
    ui.frame(1.0 / 60.0);
    click(&mut ui, "reauth-submit");
    let seq3 = ui.state.sys.reauth.as_ref().unwrap().oauth_seq;
    ui.update(|s, _| {
        assert!(s.finish_reauth_browser_cancelled(seq3));
    });
    ui.frame(1.0 / 60.0);
    let r = ui.state.sys.reauth.as_ref().unwrap();
    assert!(!r.busy);
    assert!(r.error.is_none());
    assert_eq!(r.note.as_deref(), Some("You cancelled in Microsoft."));
    assert!(ui.find("reauth-note").is_some());
}

#[test]
fn welcome_waiting_open_again_rotates_attempt_and_esc_cancels() {
    let mut ui = rt(|s| s.phase = Phase::Welcome);
    let cb = rune::clipboard::memory();
    ui.use_clipboard(&cb);

    click(&mut ui, "sign-in");
    assert_eq!(ui.state.phase, Phase::Waiting);
    let seq1 = ui.state.sign_in_seq;
    let url1 = ui.state.sign_in_url.clone();
    assert!(seq1 > 0);

    // Focus return shows calm prompt after 2 s grace.
    ui.window_focus(false);
    ui.frame(0.1);
    ui.window_focus(true);
    ui.frame(0.1);
    ui.frame(2.1);
    assert!(ui.state.sign_in_abandoned);
    assert!(ui.find("sign-in-abandoned").is_some());

    // "Open browser again" cancels old attempt and creates a fresh PKCE attempt + URL.
    click(&mut ui, "open-again");
    let seq2 = ui.state.sign_in_seq;
    let url2 = ui.state.sign_in_url.clone();
    assert!(seq2 > seq1);
    assert_ne!(url2, url1);
    assert!(!ui.state.sign_in_abandoned);

    click(&mut ui, "copy-link");
    assert_eq!(cb.text().as_deref().map(String::as_str), Some(url2.as_str()));

    // Esc cancels back to Welcome and invalidates sign_in_seq.
    press(&mut ui, Key::Escape);
    assert_eq!(ui.state.phase, Phase::Welcome);
    assert!(ui.state.sign_in.is_none());
    assert_eq!(ui.state.sign_in_seq, 0);
    assert!(ui.state.sign_in_url.is_empty());
}

#[test]
fn o_long_thread_html_clips_slot_above_quick_replies_docked_and_status() {
    let mut rt = rt(crate::sample::reading_long_thread_html);
    settle(&mut rt);

    // 11 collapsed earlier messages + AI summary + quick replies + docked bar + HTML slot.
    assert_eq!(rt.state.body.earlier.len(), 11);
    assert!(rt.state.body.html.is_some());
    assert!(crate::reader_state::reader_webview_should_show(&rt.state));

    let (slot, _) = rt.presented("reader-slot").expect("reader-slot presented");
    let (scroll, _) = rt.presented("reader-scroll").expect("reader-scroll presented");
    let (quick, _) = rt.presented("ai-quick-replies").expect("ai-quick-replies presented");
    let (docked_stack, _) = rt.presented("reader-docked-stack").expect("reader-docked-stack presented");
    let (docked_slot, _) = rt.presented("reader-docked-slot").expect("reader-docked-slot presented");
    let (status, _) = rt.presented("status").expect("status bar presented");
    let (toolbar, _) = rt.presented("toolbar").expect("toolbar presented");
    let (sidebar, _) = rt.presented("sidebar").expect("sidebar presented");
    let (list, _) = rt.presented("list").expect("list presented");

    // Reproduces the reported long-thread geometry: the unclipped slot runs past the scroll viewport.
    assert!(
        slot[1] + slot[3] > scroll[1] + scroll[3],
        "expected long-thread HTML slot bottom ({}) to extend past reader-scroll bottom ({})",
        slot[1] + slot[3],
        scroll[1] + scroll[3]
    );

    let clip = crate::reader_state::compute_reader_clip(|k| rt.presented(k));
    assert!(clip[2] > 100.0 && clip[3] > 100.0, "expected non-empty reader clip rect, got {clip:?}");

    let clip_left = clip[0];
    let clip_top = clip[1];
    let clip_bottom = clip[1] + clip[3];
    assert!(clip_top >= toolbar[1] + toolbar[3] - 0.5, "clip top {clip_top} overlaps toolbar bottom {}", toolbar[1] + toolbar[3]);
    assert!(clip_left >= sidebar[0] + sidebar[2] - 0.5, "clip left {clip_left} overlaps sidebar right {}", sidebar[0] + sidebar[2]);
    assert!(clip_left >= list[0] + list[2] - 0.5, "clip left {clip_left} overlaps list right {}", list[0] + list[2]);
    assert!(clip_bottom <= scroll[1] + scroll[3] + 0.5, "clip bottom {clip_bottom} exceeds reader-scroll bottom {}", scroll[1] + scroll[3]);
    assert!(clip_bottom <= quick[1] + 0.5, "clip bottom {clip_bottom} overlaps quick replies top {}", quick[1]);
    assert!(clip_bottom <= docked_stack[1] + 0.5, "clip bottom {clip_bottom} overlaps docked stack top {}", docked_stack[1]);
    assert!(clip_bottom <= docked_slot[1] + 0.5, "clip bottom {clip_bottom} overlaps docked slot top {}", docked_slot[1]);
    assert!(clip_bottom <= status[1] + 0.5, "clip bottom {clip_bottom} overlaps status bar top {}", status[1]);

    // Visible clipped container rect stays strictly inside `clip` (or hides if entirely below it).
    let vis = crate::reader_state::intersect_rect(slot, clip);
    if vis[2] > 0.0 && vis[3] > 0.0 {
        assert!(vis[1] + vis[3] <= quick[1] + 0.5, "visible webview bottom {} overlaps quick replies {}", vis[1] + vis[3], quick[1]);
        assert!(
            vis[1] + vis[3] <= docked_slot[1] + 0.5,
            "visible webview bottom {} overlaps docked slot {}",
            vis[1] + vis[3],
            docked_slot[1]
        );
        assert!(vis[1] + vis[3] <= status[1] + 0.5, "visible webview bottom {} overlaps status {}", vis[1] + vis[3], status[1]);
    }
    #[cfg(target_os = "macos")]
    if let Some(frames) = pm_render::reader::compute_view_frames(slot, clip) {
        assert!(frames.container[1] + frames.container[3] <= quick[1] + 0.5);
        assert!(frames.container[1] + frames.container[3] <= status[1] + 0.5);
        assert!((frames.container[1] + frames.web[1] - slot[1]).abs() < 0.01);
    }

    // Quick-reply chip remains clickable while the long HTML thread is open.
    click(&mut rt, "ai-quick-reply-1");
    settle(&mut rt);
    assert!(rt.state.compose.is_some(), "clicking quick-reply chip should open inline reply");
}

#[test]
fn o_scrolling_long_thread_syncs_clip_and_hides_offscreen_slot() {
    let mut rt = rt(crate::sample::reading_long_thread_html);
    settle(&mut rt);

    // Simulate the WebKit layout probe reporting a long 1100 pt HTML body after initial load.
    rt.update(|s, _| {
        s.reader.html_content_height = Some(1100.0);
    });
    settle(&mut rt);

    let (slot_top, _) = rt.presented("reader-slot").expect("reader-slot");
    let clip = crate::reader_state::compute_reader_clip(|k| rt.presented(k));
    assert!((slot_top[3] - 1100.0).abs() < 1.0, "slot should adopt measured content height, got {}", slot_top[3]);

    // When scrolled down so the slot moves up into the viewport and past the top edge,
    // the webview stays clipped to both top and bottom of `reader-scroll`.
    let cx = clip[0] + clip[2] * 0.5;
    let cy = clip[1] + clip[3] * 0.5;
    for _ in 0..24 {
        rt.wheel(cx, cy, -60.0);
        rt.frame(1.0 / 60.0);
    }
    settle(&mut rt);

    let (slot_mid, _) = rt.presented("reader-slot").expect("reader-slot after scroll");
    assert!(slot_mid[1] < slot_top[1] - 200.0, "scrolling reader should move reader-slot upward ({} -> {})", slot_top[1], slot_mid[1]);
    let clip_mid = crate::reader_state::compute_reader_clip(|k| rt.presented(k));
    #[cfg(target_os = "macos")]
    {
        let frames = pm_render::reader::compute_view_frames(slot_mid, clip_mid).expect("visible after scroll");
        assert!(frames.container[1] >= clip_mid[1] - 0.5, "container top must not cross toolbar");
        assert!(frames.container[1] + frames.container[3] <= clip_mid[1] + clip_mid[3] + 0.5, "container bottom must stay inside clip");
        if slot_mid[1] < clip_mid[1] {
            assert!(frames.web[1] < 0.0, "webview y offset should be negative when top is scrolled above clip");
            assert!((frames.container[1] + frames.web[1] - slot_mid[1]).abs() < 0.01);
        }
    }

    // Slot pushed completely below or above viewport hides cleanly (`None`).
    #[cfg(target_os = "macos")]
    {
        let below_slot = [slot_top[0], clip[1] + clip[3] + 24.0, slot_top[2], slot_top[3]];
        assert!(pm_render::reader::compute_view_frames(below_slot, clip).is_none());
        let above_slot = [slot_top[0], clip[1] - slot_top[3] - 24.0, slot_top[2], slot_top[3]];
        assert!(pm_render::reader::compute_view_frames(above_slot, clip).is_none());
    }
}

#[test]
fn o_overlays_never_sit_under_webview() {
    let mut rt = rt(|s| {
        crate::sample::reading_long_thread_html(s);
        s.clock_now = Some(crate::sample::now());
    });
    settle(&mut rt);
    rt.update(|s, _| {
        s.reader.html_content_height = Some(900.0);
    });
    settle(&mut rt);

    // 1. Expanded docked inline composer: webview stays visible (clipped above expanded composer).
    press(&mut rt, Key::Text("r".into()));
    settle(&mut rt);
    assert!(crate::reader_state::reader_webview_should_show(&rt.state));
    let (expanded, _) = rt.presented("inline-slot-expanded").expect("expanded inline composer");
    let clip_expanded = crate::reader_state::compute_reader_clip(|k| rt.presented(k));
    assert!(
        clip_expanded[1] + clip_expanded[3] <= expanded[1] + 0.5,
        "clip bottom {} must stay above expanded inline composer top {}",
        clip_expanded[1] + clip_expanded[3],
        expanded[1]
    );

    // 2. Inline composer floating popovers (From picker, Schedule send) hide the webview.
    rt.update(|s, _| {
        s.compose.as_mut().expect("compose").from_open = true;
    });
    assert!(!crate::reader_state::reader_webview_should_show(&rt.state));
    rt.update(|s, _| {
        let c = s.compose.as_mut().expect("compose");
        c.from_open = false;
        c.later_open = true;
    });
    assert!(!crate::reader_state::reader_webview_should_show(&rt.state));
    rt.update(|s, _| {
        s.compose = None;
    });
    settle(&mut rt);

    // 3. Triage undo toast: clip excludes the toast rect so it never sits under the webview.
    rt.update(|s, _| {
        s.ai.summary_open = false;
        s.toast("Archived · Lakeside Ops");
    });
    settle(&mut rt);
    let (toast_layer, _) = rt.presented("triage-toast-layer").expect("triage toast layer");
    let clip_toast = crate::reader_state::compute_reader_clip(|k| rt.presented(k));
    assert!(
        clip_toast[1] + clip_toast[3] <= toast_layer[1] + 0.5,
        "clip bottom {} must not cover triage undo toast top {}",
        clip_toast[1] + clip_toast[3],
        toast_layer[1]
    );

    // 4. Drag-copy progress pill: clip excludes `copy-progress`.
    rt.update(|s, _| {
        s.fx.toast = None;
        let src = s.items[0].clone();
        s.macos.copy_progress = Some(crate::macos::drag::CopyProgress {
            op_id: None,
            source_email: src.account_email,
            source_color: src.account_color,
            dest_label: "billing / Invoices".into(),
            dest_color: Some(2),
            stage: crate::macos::drag::CopyStage::Queued,
            done_text: "Copied".into(),
        });
    });
    settle(&mut rt);
    let (copy_pill, _) = rt.presented("copy-progress").expect("copy progress pill");
    let clip_copy = crate::reader_state::compute_reader_clip(|k| rt.presented(k));
    assert!(
        clip_copy[1] + clip_copy[3] <= copy_pill[1] + 0.5,
        "clip bottom {} must not cover drag-copy pill top {}",
        clip_copy[1] + clip_copy[3],
        copy_pill[1]
    );

    // 5. Offline queued toast: clip excludes `offline-toast`.
    rt.update(|s, _| {
        s.macos.copy_progress = None;
        s.sys.offline_toast = Some("Reply queued offline".into());
    });
    settle(&mut rt);
    let (off_toast, _) = rt.presented("offline-toast").expect("offline toast");
    let clip_off = crate::reader_state::compute_reader_clip(|k| rt.presented(k));
    assert!(
        clip_off[1] + clip_off[3] <= off_toast[1] + 0.5,
        "clip bottom {} must not cover offline toast top {}",
        clip_off[1] + clip_off[3],
        off_toast[1]
    );

    // 6. Modal sheets & overflow menus hide the webview.
    rt.update(|s, _| {
        s.sys.offline_toast = None;
        s.reader.overflow_open = true;
    });
    assert!(!crate::reader_state::reader_webview_should_show(&rt.state));
    rt.update(|s, _| {
        s.reader.overflow_open = false;
        s.shortcuts = true;
    });
    assert!(!crate::reader_state::reader_webview_should_show(&rt.state));
    rt.update(|s, _| {
        s.shortcuts = false;
        s.sys.cert_inspect = Some(crate::system::TlsIssue {
            account: s.accounts[0].id.clone(),
            host: "imap.northwind.example".into(),
            port: 993,
            presented_sha256: "AA:BB:CC".into(),
            pinned_sha256: None,
            self_signed: true,
            cert_summary: "CN=imap.northwind.example".into(),
            detail: "Self-signed certificate".into(),
        });
    });
    assert!(!crate::reader_state::reader_webview_should_show(&rt.state));
}

const LONG_NAME: &str = "Alexandra Riviera-Montgomery";
const LONG_EMAIL: &str = "alexandra.riviera-montgomery@northwind-industries.example";
const LONG_EMAIL_2: &str = "enterprise.billing.operations@northwind-industries.example";
const LONG_VERSION: &str = "0.1.0-beta.1";

fn apply_long_strings(s: &mut AppState) {
    s.version_override = Some(LONG_VERSION.into());
    if let Some(me) = &mut s.me {
        me.user.name = Some(LONG_NAME.into());
        me.user.email = LONG_EMAIL.into();
    }
    if let Some(a) = s.accounts.first_mut() {
        a.display_name = Some(LONG_NAME.into());
        a.email = LONG_EMAIL.into();
    }
    if let Some(a) = s.accounts.get_mut(1) {
        a.display_name = Some("Northwind Enterprise Billing Department".into());
        a.email = LONG_EMAIL_2.into();
    }
    for (idx, it) in s.items.iter_mut().enumerate().take(4) {
        if idx % 2 == 0 {
            it.meta.from = Some(pm_core::Address::new(Some(LONG_NAME), LONG_EMAIL));
            it.account_email = LONG_EMAIL.into();
            it.thread_count = it.thread_count.max(12);
        } else {
            it.meta.from = Some(pm_core::Address::new(Some("Northwind Enterprise Billing Department"), LONG_EMAIL_2));
            it.account_email = LONG_EMAIL_2.into();
        }
    }
    if let Some(st) = &mut s.settings {
        if let Some(devs) = &mut st.loaded.devices {
            if let Some(d) = devs.first_mut() {
                d.name = format!("{LONG_NAME}'s MacBook Pro 16\"");
                d.app_version = Some(LONG_VERSION.into());
            }
            if let Some(d) = devs.get_mut(1) {
                d.name = "Northwind Engineering Studio Mac mini".into();
                d.app_version = Some(LONG_VERSION.into());
            }
        }
        if let Some(d) = st.loaded.signed_out_devices.first_mut() {
            d.name = format!("{LONG_NAME}'s Retired iMac 24\"");
            d.app_version = Some("0.9.4-beta.2".into());
        }
        for r in &mut st.loaded.rules {
            r.address = LONG_EMAIL.into();
        }
    }
    for rr in &mut s.prefs.routing_rules {
        rr.identity_email = LONG_EMAIL.into();
    }
    s.prefs.default_identity = Some(LONG_EMAIL.into());
    for sig in &mut s.prefs.signatures {
        sig.name = format!("{LONG_NAME} · Northwind");
        sig.account_email = LONG_EMAIL.into();
    }
    for v in &mut s.macos.notify.vips {
        v.name = LONG_NAME.into();
        v.address = LONG_EMAIL.into();
    }
}

fn layout_violations(rt: &Runtime<AppState>) -> Vec<String> {
    use std::collections::HashMap;
    let elems = rt.elements();
    let by_path: HashMap<&str, usize> = elems.iter().enumerate().map(|(i, e)| (e.path.as_str(), i)).collect();
    let parent_of = |i: usize| -> Option<usize> {
        let p = elems[i].path.rsplit_once('/')?.0;
        by_path.get(p).copied()
    };
    let is_ancestor = |anc: usize, mut cur: usize| -> bool {
        while let Some(p) = parent_of(cur) {
            if p == anc {
                return true;
            }
            cur = p;
        }
        false
    };
    let overlay_root = |mut cur: usize| -> usize {
        loop {
            let e = &elems[cur];
            let is_layer = matches!(e.role, "dialog" | "alertdialog" | "menu" | "tooltip")
                || e.key
                    .as_deref()
                    .is_some_and(|k| k.ends_with("-layer") || k.ends_with("-overlay") || k.ends_with("-toast") || k == "bulk-dock");
            if is_layer {
                return cur;
            }
            match parent_of(cur) {
                Some(p) => cur = p,
                None => return cur,
            }
        }
    };
    let visible = |e: &rune::ElementInfo| -> bool {
        !e.exiting
            && e.opacity > 0.01
            && e.layer_opacity > 0.01
            && e.rect[2] > 0.5
            && e.rect[3] > 0.5
            && e.visible[2] > 0.5
            && e.visible[3] > 0.5
            && !e.virtual_extent
            && e.role != "mark"
    };
    let eff_rect = |e: &rune::ElementInfo| -> [f32; 4] {
        let [x, y, mut w, mut h] = e.rect;
        if let Some([tw, th]) = e.text_size
            && e.text.as_deref().is_some_and(|t| !t.is_empty())
            && !e.truncate
            && !e.clips
        {
            w = w.max(e.inset[0] + tw + e.inset[2]);
            h = h.max(e.inset[1] + th + e.inset[3]);
        }
        [x, y, w, h]
    };
    // Clamp the vertical span to `e.visible` when checking cross-element intersections so rows
    // partially clipped by a vertical scroll viewport do not falsely collide with bars outside it,
    // while keeping full horizontal `eff_rect` to catch horizontal text overflow into siblings.
    let vis_y_span = |e: &rune::ElementInfo, r: [f32; 4]| -> (f32, f32) {
        let y0 = r[1].max(e.visible[1]);
        let y1 = (r[1] + r[3]).min(e.visible[1] + e.visible[3]);
        (y0, y1)
    };

    // Mark containers that hold text/icon badges or controls (for sibling collision checks).
    let mut has_child = vec![false; elems.len()];
    let mut child_has_text = vec![false; elems.len()];
    for (i, e) in elems.iter().enumerate() {
        if e.role == "mark" {
            continue;
        }
        if let Some(p) = parent_of(i) {
            has_child[p] = true;
            if e.text.as_deref().is_some_and(|t| !t.is_empty()) {
                child_has_text[p] = true;
            }
        }
    }

    let mut out = Vec::new();
    let eps = 1.5_f32;

    // 1. Every visible text element must stay inside its non-clipping ancestors' horizontal bounds.
    for (i, e) in elems.iter().enumerate() {
        if !visible(e) || e.role == "textbox" {
            continue;
        }
        let Some(txt) = e.text.as_deref().filter(|t| !t.trim().is_empty()) else { continue };
        let [tx, _ty, tw, _th] = eff_rect(e);
        let tr = tx + tw;
        let mut cur = i;
        while let Some(p) = parent_of(cur) {
            let pe = &elems[p];
            if pe.scroll_axes[0] {
                break;
            }
            let pl = pe.rect[0];
            let pr = pe.rect[0] + pe.rect[2];
            if tx < pl - eps || tr > pr + eps {
                out.push(format!(
                    "OVERFLOW text {:?} (key={:?}, eff=[{:.1}..{:.1}], rect_w={:.1}, text_size={:?}, trunc={}) outside ancestor {:?} (path={}, [{:.1}..{:.1}])",
                    txt, e.key, tx, tr, e.rect[2], e.text_size, e.truncate, pe.key, pe.path, pl, pr
                ));
                break;
            }
            if pe.clips {
                break;
            }
            cur = p;
        }
    }

    // 2. No visible text element may intersect another visible text element or sibling badge/keycap/control in the same layer.
    let text_indices: Vec<usize> = elems
        .iter()
        .enumerate()
        .filter(|(_, e)| visible(e) && e.role != "textbox" && e.text.as_deref().is_some_and(|t| !t.trim().is_empty()))
        .map(|(i, _)| i)
        .collect();

    let badge_or_ctrl: Vec<usize> = elems
        .iter()
        .enumerate()
        .filter(|&(i, e)| {
            if !visible(e) || e.rect[2] <= 2.5 || e.rect[3] <= 2.5 {
                return false;
            }
            // Bordered/filled badge/keycap/pill wrapper holding text, or switch/checkbox/button leaf.
            let is_pill = child_has_text[i] && (e.border_color.is_some() || e.fill.a > 0.01);
            let is_switch = matches!(e.role, "switch" | "checkbox");
            let is_leaf_btn = e.role == "button" && !child_has_text[i] && !has_child[i];
            is_pill || is_switch || is_leaf_btn
        })
        .map(|(i, _)| i)
        .collect();

    for (ai, &i) in text_indices.iter().enumerate() {
        let a = &elems[i];
        let ar = eff_rect(a);
        let [ax, _ay, aw, _ah] = ar;
        let (ay0, ay1) = vis_y_span(a, ar);
        if ay1 - ay0 <= eps {
            continue;
        }
        let root_a = overlay_root(i);

        // Text vs Text
        for &j in &text_indices[ai + 1..] {
            if overlay_root(j) != root_a || is_ancestor(i, j) || is_ancestor(j, i) {
                continue;
            }
            let b = &elems[j];
            let br = eff_rect(b);
            let [bx, _by, bw, _bh] = br;
            let (by0, by1) = vis_y_span(b, br);
            let ox = (ax + aw).min(bx + bw) - ax.max(bx);
            let oy = ay1.min(by1) - ay0.max(by0);
            if ox > eps && oy > eps {
                out.push(format!(
                    "TEXT-TEXT OVERLAP {:?} [{:.1},{:.1},{:.1}x{:.1}] vs {:?} [{:.1},{:.1},{:.1}x{:.1}] (ox={:.1}, oy={:.1})",
                    a.text,
                    ax,
                    ay0,
                    aw,
                    ay1 - ay0,
                    b.text,
                    bx,
                    by0,
                    bw,
                    by1 - by0,
                    ox,
                    oy
                ));
            }
        }

        // Text vs sibling badge/keycap/switch container
        for &j in &badge_or_ctrl {
            if i == j || overlay_root(j) != root_a || is_ancestor(i, j) || is_ancestor(j, i) {
                continue;
            }
            let b = &elems[j];
            let br = b.rect;
            let [bx, _by, bw, _bh] = br;
            let (by0, by1) = vis_y_span(b, br);
            let ox = (ax + aw).min(bx + bw) - ax.max(bx);
            let oy = ay1.min(by1) - ay0.max(by0);
            if ox > eps && oy > eps {
                out.push(format!(
                    "TEXT-BADGE OVERLAP {:?} [{:.1},{:.1},{:.1}x{:.1}] vs badge/ctrl (key={:?}, role={}, label={:?}, path={}) [{:.1},{:.1},{:.1}x{:.1}] (ox={:.1}, oy={:.1})",
                    a.text,
                    ax,
                    ay0,
                    aw,
                    ay1 - ay0,
                    b.key,
                    b.role,
                    b.label,
                    b.path,
                    bx,
                    by0,
                    bw,
                    by1 - by0,
                    ox,
                    oy
                ));
            }
        }
    }
    out
}

#[test]
fn settings_and_inbox_sidebar_footers_no_overlap_with_long_strings() {
    use crate::settings::Section;

    // Settings sidebar footer: long display name + "v0.1.0-beta.1 · synced" next to FREE badge.
    let mut s = AppState::new();
    crate::sample::settings(&mut s, Section::Accounts);
    apply_long_strings(&mut s);
    let mut rt = new_runtime(s, crate::ui::view, (1100.0, 700.0), Env { system_dark: true, scale: 2.0 });
    rt.on_key = Some(crate::on_key);
    rt.poll = Some(crate::poll);
    settle(&mut rt);

    let footer = rt.presented("settings-footer").expect("settings footer rendered").0;
    let name_r = rt.presented("settings-footer-name").expect("settings footer name").0;
    let ver_r = rt.presented("settings-footer-version").expect("settings footer version").0;
    let plan_r = rt.presented("settings-footer-plan").expect("settings footer plan badge").0;

    let ver_el = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("settings-footer-version")).expect("version info");
    assert!(ver_el.truncate, "settings footer version line must truncate");
    assert!(plan_r[2] >= 44.0, "FREE plan badge must keep natural width, got {:.1}", plan_r[2]);
    assert!(plan_r[0] + plan_r[2] <= footer[0] + footer[2] + 0.5, "plan badge stays inside footer");
    assert!(ver_r[0] + ver_r[2] <= plan_r[0] - 9.5, "version line keeps 10 pt gap before plan badge");
    assert!(name_r[0] + name_r[2] <= plan_r[0] - 9.5, "name line keeps 10 pt gap before plan badge");
    assert!(layout_violations(&rt).is_empty(), "settings footer violations: {:?}", layout_violations(&rt));

    // Also check an even longer prerelease+build metadata version string on Settings -> Account.
    let mut s = AppState::new();
    crate::sample::settings(&mut s, Section::Account);
    apply_long_strings(&mut s);
    s.version_override = Some("0.1.0-beta.1+20261206".into());
    let mut rt = new_runtime(s, crate::ui::view, (1100.0, 700.0), Env { system_dark: true, scale: 2.0 });
    rt.on_key = Some(crate::on_key);
    rt.poll = Some(crate::poll);
    settle(&mut rt);

    let ver_r = rt.presented("settings-footer-version").expect("settings footer version").0;
    let plan_r = rt.presented("settings-footer-plan").expect("settings footer plan badge").0;
    assert!(plan_r[2] >= 44.0, "plan badge keeps natural width with build metadata version");
    assert!(ver_r[0] + ver_r[2] <= plan_r[0] - 9.5, "version keeps 10 pt gap before plan badge");
    assert!(layout_violations(&rt).is_empty(), "settings account long version violations: {:?}", layout_violations(&rt));

    // Main inbox sidebar footer: long display name next to Settings + Sign-out icons.
    let mut s = AppState::new();
    crate::sample::inbox(&mut s);
    apply_long_strings(&mut s);
    let mut rt = new_runtime(s, crate::ui::view, (1100.0, 700.0), Env { system_dark: true, scale: 2.0 });
    rt.on_key = Some(crate::on_key);
    rt.poll = Some(crate::poll);
    settle(&mut rt);

    let me = rt.presented("me").expect("main sidebar footer rendered").0;
    let gear = rt.presented("open-settings").expect("settings icon button").0;
    let sign_out = rt.presented("sign-out").expect("sign-out icon button").0;
    assert!(gear[2] >= 19.5 && sign_out[2] >= 17.5, "trailing footer icons must not shrink");
    assert!(sign_out[0] + sign_out[2] <= me[0] + me[2] + 0.5, "sign-out icon stays inside footer");
    assert!(layout_violations(&rt).is_empty(), "inbox footer violations: {:?}", layout_violations(&rt));
}

#[test]
fn long_strings_no_text_or_badge_overlap_1100x700_and_1440x900() {
    use crate::settings::Section;
    type SceneCase = (&'static str, fn(&mut AppState));
    let cases: Vec<SceneCase> = vec![
        ("settings-accounts", |s| {
            crate::sample::settings(s, Section::Accounts);
            apply_long_strings(s);
        }),
        ("settings-account-detail", |s| {
            crate::sample::settings(s, Section::AccountDetail);
            apply_long_strings(s);
        }),
        ("settings-identities", |s| {
            crate::sample::settings(s, Section::Identities);
            apply_long_strings(s);
        }),
        ("settings-signatures", |s| {
            crate::sample::settings(s, Section::Signatures);
            apply_long_strings(s);
        }),
        ("settings-appearance", |s| {
            crate::sample::settings(s, Section::Appearance);
            apply_long_strings(s);
        }),
        ("settings-notifications", |s| {
            crate::sample::settings(s, Section::Notifications);
            apply_long_strings(s);
        }),
        ("settings-keyboard", |s| {
            crate::sample::settings(s, Section::Keyboard);
            apply_long_strings(s);
        }),
        ("settings-privacy", |s| {
            crate::sample::settings(s, Section::Privacy);
            apply_long_strings(s);
        }),
        ("settings-account", |s| {
            crate::sample::settings(s, Section::Account);
            apply_long_strings(s);
        }),
        ("settings-account-refreshing", |s| {
            crate::sample::settings(s, Section::Account);
            s.plan_refresh.set_refreshing_for_scene();
            apply_long_strings(s);
        }),
        ("settings-devices", |s| {
            crate::sample::settings(s, Section::Devices);
            apply_long_strings(s);
        }),
        ("settings-plan", |s| {
            crate::sample::settings(s, Section::Plan);
            apply_long_strings(s);
        }),
        ("settings-rules", |s| {
            crate::sample::settings(s, Section::Rules);
            apply_long_strings(s);
        }),
        ("settings-filtered", |s| {
            crate::sample::settings(s, Section::Accounts);
            apply_long_strings(s);
            if let Some(st) = &mut s.settings {
                st.search = rune::TextEdit::new("sync");
            }
        }),
        ("inbox", |s| {
            crate::sample::inbox(s);
            apply_long_strings(s);
        }),
        ("inbox-compact-by-account", |s| {
            crate::sample::inbox(s);
            s.inbox.density = crate::inbox_view::Density::Compact;
            s.inbox.group_by = crate::inbox_view::GroupBy::Account;
            apply_long_strings(s);
        }),
        ("inbox-account-filter", |s| {
            crate::sample::inbox(s);
            apply_long_strings(s);
            let a = s.accounts[0].id.clone();
            let b = s.accounts[1].id.clone();
            s.toggle_account_filter(a);
            s.toggle_account_filter(b);
        }),
        ("inbox-bulk", |s| {
            crate::sample_inbox::inbox_bulk_select(s);
            apply_long_strings(s);
        }),
        ("inbox-select-all", |s| {
            crate::sample_inbox::inbox_select_all(s);
            apply_long_strings(s);
        }),
        ("inbox-snoozed", |s| {
            crate::sample_inbox::inbox_snoozed(s);
            apply_long_strings(s);
        }),
        ("inbox-merged", |s| {
            crate::sample_inbox::inbox_merged(s);
            apply_long_strings(s);
        }),
        ("inbox-sidebar-tree", |s| {
            crate::sample_inbox::inbox_sidebar_tree(s);
            apply_long_strings(s);
        }),
        ("inbox-morning-briefing", |s| {
            crate::sample_inbox::inbox_morning_briefing(s);
            apply_long_strings(s);
        }),
        ("inbox-offline", |s| {
            crate::system::scene_states_03(s);
            apply_long_strings(s);
        }),
        ("palette", |s| {
            crate::sample::inbox(s);
            apply_long_strings(s);
            s.palette = Some(crate::palette::Palette::new());
        }),
        ("palette-filtered", |s| {
            crate::sample::inbox(s);
            apply_long_strings(s);
            let mut p = crate::palette::Palette::new();
            p.input = rune::TextEdit::new("snooze");
            s.palette = Some(p);
        }),
        ("palette-submenu", |s| {
            crate::sample::inbox(s);
            apply_long_strings(s);
            let mut p = crate::palette::Palette::new();
            p.submenu = Some(crate::palette::Submenu::new(crate::palette::SubmenuKind::Snooze));
            s.palette = Some(p);
        }),
        ("go-to-account", |s| {
            crate::sample::inbox(s);
            apply_long_strings(s);
            s.account_hud = Some(1);
        }),
        ("search", |s| {
            crate::cmd_scenes::search(s);
            apply_long_strings(s);
        }),
        ("triage", |s| {
            crate::cmd_scenes::triage(s);
            apply_long_strings(s);
        }),
        ("reading-mode", |s| {
            crate::sample::reading_05(s);
            apply_long_strings(s);
        }),
        ("inline-reply", |s| {
            crate::sample_inbox::reading_02(s);
            apply_long_strings(s);
        }),
        ("reading-mismatch", |s| {
            crate::sample::reading_04(s);
            apply_long_strings(s);
        }),
        ("reading-privacy", |s| {
            crate::sample::reading_06(s);
            apply_long_strings(s);
        }),
        ("reading-long-thread-real", |s| {
            crate::sample::reading_long_thread_real(s);
            apply_long_strings(s);
        }),
        ("compose-focus", |s| {
            crate::sample::inbox(s);
            apply_long_strings(s);
            s.open_new_message();
            if let Some(c) = s.compose.as_mut() {
                c.surface = crate::compose::ComposeSurface::Focus;
            }
        }),
    ];

    let mut all_msgs = Vec::new();
    for (w, h) in [(1100.0_f32, 700.0_f32), (1440.0_f32, 900.0_f32)] {
        for (name, setup) in &cases {
            let mut s = AppState::new();
            setup(&mut s);
            let mut rt = new_runtime(s, crate::ui::view, (w, h), Env { system_dark: true, scale: 2.0 });
            rt.on_key = Some(crate::on_key);
            rt.poll = Some(crate::poll);
            settle(&mut rt);
            let v = layout_violations(&rt);
            if !v.is_empty() {
                all_msgs.push(format!(
                    "=== {name} @ {}x{} ({} violations) ===\n{}",
                    w as u32,
                    h as u32,
                    v.len(),
                    v.iter().take(12).cloned().collect::<Vec<_>>().join("\n")
                ));
            }
        }
    }
    assert!(all_msgs.is_empty(), "\n{}", all_msgs.join("\n\n"));
}

#[test]
fn r_real_ten_message_thread_lands_open_header_within_top_140pt_at_1440x900_and_1100x700() {
    for (w, h) in [(1440.0_f32, 900.0_f32), (1100.0_f32, 700.0_f32)] {
        let (store, bodies) = crate::sample::build_real_thread_store(&[], false);
        let mut s = AppState::new();
        crate::sample::open_real_thread_from_store(&mut s, &store, &bodies, 0);
        let mut rt = new_runtime(s, crate::ui::view, (w, h), Env { system_dark: true, scale: 2.0 });
        rt.on_key = Some(crate::on_key);
        rt.poll = Some(crate::poll);
        // Frame 0 must land instantaneously with zero scroll animation from the top.
        rt.frame(0.0);

        let (scroll, _) = rt.presented("reader-scroll").expect("reader-scroll on frame 0");
        let (head, _) = rt.presented("reader-open-head").expect("reader-open-head on frame 0");
        let offset_from_top_f0 = head[1] - scroll[1];
        assert!(
            (0.0..=140.0).contains(&offset_from_top_f0),
            "@{w}x{h} frame 0: expected open message header within top 140 pt of reader-scroll (scroll_top={}, head_top={}, delta={offset_from_top_f0})",
            scroll[1],
            head[1]
        );

        // After settling, header stays landed within top 140 pt.
        settle(&mut rt);
        let (scroll_s, _) = rt.presented("reader-scroll").expect("reader-scroll settled");
        let (head_s, _) = rt.presented("reader-open-head").expect("reader-open-head settled");
        let offset_settled = head_s[1] - scroll_s[1];
        assert!(
            (0.0..=140.0).contains(&offset_settled),
            "@{w}x{h} settled: expected open message header within top 140 pt, got {offset_settled}"
        );

        // History above remains reachable by scrolling up.
        let cx = scroll_s[0] + scroll_s[2] * 0.5;
        let cy = scroll_s[1] + scroll_s[3] * 0.5;
        for _ in 0..12 {
            rt.wheel(cx, cy, 80.0);
            rt.frame(1.0 / 60.0);
        }
        settle(&mut rt);
        let (subj, _) = rt.presented("reader-subject").expect("reader-subject after scrolling up");
        assert!(
            subj[1] >= scroll_s[1] - 1.0 && subj[1] < scroll_s[1] + 100.0,
            "@{w}x{h}: scrolling up should reveal subject near top of reader (scroll_top={}, subj_top={})",
            scroll_s[1],
            subj[1]
        );
    }
}

#[test]
fn r_real_thread_computes_collapse_gap_count_names_and_dates() {
    let (store, bodies) = crate::sample::build_real_thread_store(&[], false);
    let mut s = AppState::new();
    crate::sample::open_real_thread_from_store(&mut s, &store, &bodies, 0);

    // 9 earlier messages -> 1st earlier + collapse gap of 7 + single most recent earlier message.
    assert_eq!(s.body.earlier.len(), 2, "expected first + last earlier rows visible");
    let gap = s.reader.collapse_gap.as_ref().expect("real 10-message thread must compute collapse gap");
    assert_eq!(gap.count, 7);
    assert_eq!(gap.unread_count, 0);
    assert_eq!(gap.insert_at, 1);
    assert_eq!(gap.messages.len(), 7);
    assert_eq!(gap.names, "You, Mira +4", "unexpected gap names: {:?}", gap.names);
    assert_eq!(gap.dates, "Nov 16 - Wed", "unexpected gap dates: {:?}", gap.dates);

    // 3 or fewer earlier messages produce no collapse gap.
    let short_only = gap.messages[..3].to_vec();
    let part = crate::reader_state::partition_earlier_messages(short_only, &[], crate::sample::now(), time::UtcOffset::UTC);
    assert_eq!(part.visible.len(), 3);
    assert!(part.gap.is_none());
}

#[test]
fn r_unread_earlier_messages_stay_outside_gap_up_to_three() {
    // 2 unread earlier messages (indices 6, 7): both stay visible outside the gap.
    let (store2, bodies2) = crate::sample::build_real_thread_store(&[6, 7], false);
    let mut s2 = AppState::new();
    crate::sample::open_real_thread_from_store(&mut s2, &store2, &bodies2, 0);
    let gap2 = s2.reader.collapse_gap.as_ref().expect("gap with 2 unread");
    assert_eq!(s2.body.earlier.len(), 4, "first + 2 unread + last should stay outside gap");
    assert_eq!(s2.body.earlier.iter().filter(|m| m.unread()).count(), 2);
    assert_eq!(gap2.count, 5);
    assert_eq!(gap2.unread_count, 0);

    // 3 unread earlier messages (indices 6, 7, 8): all 3 stay visible outside the gap.
    let (store3, bodies3) = crate::sample::build_real_thread_store(&[6, 7, 8], false);
    let mut s3 = AppState::new();
    crate::sample::open_real_thread_from_store(&mut s3, &store3, &bodies3, 0);
    let gap3 = s3.reader.collapse_gap.as_ref().expect("gap with 3 unread");
    assert_eq!(s3.body.earlier.len(), 4, "first + 3 unread (including last) stay outside gap");
    assert_eq!(s3.body.earlier.iter().filter(|m| m.unread()).count(), 3);
    assert_eq!(gap3.count, 5);
    assert_eq!(gap3.unread_count, 0);

    // 6 unread earlier messages (indices 3..=8): 3 most recent stay outside, 3 summarized in gap.
    let (store6, bodies6) = crate::sample::build_real_thread_store(&[3, 4, 5, 6, 7, 8], false);
    let mut s6 = AppState::new();
    crate::sample::open_real_thread_from_store(&mut s6, &store6, &bodies6, 0);
    let gap6 = s6.reader.collapse_gap.as_ref().expect("gap with 6 unread");
    assert_eq!(s6.body.earlier.iter().filter(|m| m.unread()).count(), 3, "cap visible unread outside gap at 3");
    assert_eq!(gap6.count, 5);
    assert_eq!(gap6.unread_count, 3, "excess unread messages summarized in gap");

    let mut rt6 = new_runtime(s6, crate::ui::view, (1440.0, 900.0), Env { system_dark: true, scale: 2.0 });
    rt6.on_key = Some(crate::on_key);
    rt6.poll = Some(crate::poll);
    settle(&mut rt6);
    assert!(rt6.find("collapse-gap-unread").is_some(), "gap row should display unread count badge");

    // All 9 earlier messages unread: first + 2 most recent = 3 unread outside, 6 unread inside gap.
    let (store9, bodies9) = crate::sample::build_real_thread_store(&[0, 1, 2, 3, 4, 5, 6, 7, 8], false);
    let mut s9 = AppState::new();
    crate::sample::open_real_thread_from_store(&mut s9, &store9, &bodies9, 0);
    let gap9 = s9.reader.collapse_gap.as_ref().expect("gap with 9 unread");
    assert_eq!(s9.body.earlier.iter().filter(|m| m.unread()).count(), 3);
    assert_eq!(gap9.count, 6);
    assert_eq!(gap9.unread_count, 6);
}

#[test]
fn r_np_navigation_o_enter_expand_and_semicolon_toggle_all() {
    let mut rt = rt(crate::sample::reading_long_thread_real);
    settle(&mut rt);

    let (scroll, _) = rt.presented("reader-scroll").expect("reader-scroll");
    let last_earlier_id = rt.state.body.earlier[1].id.clone();
    let last_earlier_key = crate::reader_state::earlier_row_key(&last_earlier_id);

    // `p` jumps from open message to the most recent earlier row and scrolls it near the top.
    key(&mut rt, "p");
    settle(&mut rt);
    assert_eq!(rt.state.reader.focused_thread_item, Some(crate::reader_state::ThreadNavTarget::Earlier(last_earlier_id.clone())));
    let (row_rect, _) = rt.presented(&last_earlier_key).expect("last earlier row");
    assert!(
        row_rect[1] >= scroll[1] - 1.0 && row_rect[1] <= scroll[1] + 40.0,
        "p should scroll previous message header to top of viewport (scroll_top={}, row_top={})",
        scroll[1],
        row_rect[1]
    );

    // `o` expands the focused collapsed earlier row.
    key(&mut rt, "o");
    settle(&mut rt);
    assert!(rt.state.reader.expanded_earlier.contains(&last_earlier_id));

    // `p` again jumps to the collapse gap row.
    key(&mut rt, "p");
    settle(&mut rt);
    assert_eq!(rt.state.reader.focused_thread_item, Some(crate::reader_state::ThreadNavTarget::CollapseGap));

    // `Enter` on the collapse gap expands it and focuses the first revealed message.
    press(&mut rt, Key::Enter);
    settle(&mut rt);
    assert!(rt.state.reader.collapse_gap_expanded);
    let first_gap_id = rt.state.reader.collapse_gap.as_ref().unwrap().messages[0].id.clone();
    assert_eq!(rt.state.reader.focused_thread_item, Some(crate::reader_state::ThreadNavTarget::Earlier(first_gap_id.clone())));

    // `Enter` on that focused collapsed message expands it too.
    press(&mut rt, Key::Enter);
    settle(&mut rt);
    assert!(rt.state.reader.expanded_earlier.contains(&first_gap_id));

    // `n` moves forward to the next message in the thread and scrolls its header to the top.
    let second_gap_id = rt.state.reader.collapse_gap.as_ref().unwrap().messages[1].id.clone();
    let second_gap_key = crate::reader_state::earlier_row_key(&second_gap_id);
    key(&mut rt, "n");
    settle(&mut rt);
    assert_eq!(rt.state.reader.focused_thread_item, Some(crate::reader_state::ThreadNavTarget::Earlier(second_gap_id.clone())));
    let (second_rect, _) = rt.presented(&second_gap_key).expect("second gap row");
    assert!(
        second_rect[1] >= scroll[1] - 1.0 && second_rect[1] <= scroll[1] + 40.0,
        "n should scroll next message header to top of viewport (scroll_top={}, row_top={})",
        scroll[1],
        second_rect[1]
    );

    // `;` expands all remaining messages, and pressing `;` again collapses all.
    key(&mut rt, ";");
    settle(&mut rt);
    assert_eq!(rt.state.reader.expanded_earlier.len(), 9);
    key(&mut rt, ";");
    settle(&mut rt);
    assert!(rt.state.reader.expanded_earlier.is_empty());
    assert!(!rt.state.reader.collapse_gap_expanded);

    // All 3 keymap presets have zero conflicts and expose palette entries for thread navigation.
    for preset in crate::keys::Preset::ALL {
        let km = crate::keys::Keymap::for_preset(preset);
        assert!(km.conflicts().is_empty(), "{preset:?} preset has key conflicts: {:?}", km.conflicts());
    }
    let cmds = crate::palette::commands(&rt.state);
    assert!(cmds.iter().any(|c| c.cmd == crate::palette::Cmd::NextThreadMessage));
    assert!(cmds.iter().any(|c| c.cmd == crate::palette::Cmd::PrevThreadMessage));
    assert!(cmds.iter().any(|c| c.cmd == crate::palette::Cmd::ToggleThreadMessage));
    assert!(cmds.iter().any(|c| c.cmd == crate::palette::Cmd::ToggleExpandThread));
}

#[test]
fn r_short_thread_does_not_scroll() {
    let (store, bodies) = crate::sample::build_real_thread_store(&[], false);
    let mut s = AppState::new();
    // Item 1 is the short 2-message invoice thread that fits completely in the viewport.
    crate::sample::open_real_thread_from_store(&mut s, &store, &bodies, 1);
    assert_eq!(s.body.earlier.len(), 1);
    assert!(s.reader.collapse_gap.is_none());

    let mut rt = new_runtime(s, crate::ui::view, (1440.0, 900.0), Env { system_dark: true, scale: 2.0 });
    rt.on_key = Some(crate::on_key);
    rt.poll = Some(crate::poll);
    settle(&mut rt);

    let (scroll, _) = rt.presented("reader-scroll").expect("reader-scroll");
    let (subj, _) = rt.presented("reader-subject").expect("reader-subject");
    let (head, _) = rt.presented("reader-open-head").expect("reader-open-head");
    // Subject stays at the natural top padding (18 pt): the viewport did not scroll down.
    assert!(
        subj[1] >= scroll[1] + 14.0 && subj[1] <= scroll[1] + 24.0,
        "short thread must not scroll past subject (scroll_top={}, subj_top={})",
        scroll[1],
        subj[1]
    );
    assert!(head[1] > subj[1] && head[1] < scroll[1] + scroll[3]);
}

#[test]
fn r_real_html_long_thread_lands_visible_with_slim_privacy_bar_and_clipped_webview() {
    let (store, bodies) = crate::sample::build_real_thread_store(&[], true);
    let mut s = AppState::new();
    crate::sample::open_real_thread_from_store(&mut s, &store, &bodies, 0);
    assert!(s.body.html.is_some());
    assert!(s.body.blocked_images > 0);
    assert!(s.reader.reanchor_on_html_height);

    let mut rt = new_runtime(s, crate::ui::view, (1440.0, 900.0), Env { system_dark: true, scale: 2.0 });
    rt.on_key = Some(crate::on_key);
    rt.poll = Some(crate::poll);
    settle(&mut rt);

    // Simulate WebKit measuring a tall 1100 pt HTML body and triggering the re-anchor.
    rt.update(|s, _| {
        s.reader.html_content_height = Some(1100.0);
        if s.reader.reanchor_on_html_height && !s.reader.user_scrolled.load(std::sync::atomic::Ordering::Relaxed) {
            s.reader.reanchor_on_html_height = false;
            if let Some(id) = s.body.id.clone() {
                s.reader.pending_scroll = Some(crate::reader_state::ReaderScrollTarget::LandOnOpen { msg_id: id });
            }
        }
    });
    settle(&mut rt);

    let (scroll, _) = rt.presented("reader-scroll").expect("reader-scroll");
    let (head, _) = rt.presented("reader-open-head").expect("reader-open-head");
    let (privacy, _) = rt.presented("privacy-bar").expect("privacy-bar");
    let (slot, _) = rt.presented("reader-slot").expect("reader-slot");

    // Header landed within top 140 pt of the viewport.
    assert!(head[1] - scroll[1] <= 140.0, "HTML thread open head delta {}", head[1] - scroll[1]);
    // Privacy bar is slim (<= 32 pt) and sits directly above the HTML body (below head, not above earlier list).
    assert!(privacy[3] <= 32.0, "privacy bar height {} exceeds 32 pt", privacy[3]);
    assert!(privacy[1] >= head[1] + head[3] - 1.0, "privacy bar must sit below open message header");
    assert!(privacy[1] + privacy[3] <= slot[1] + 8.0, "privacy bar must sit directly above HTML body");

    // Package O's clipped container keeps the top of the HTML body visible and clipped inside `clip`.
    let clip = crate::reader_state::compute_reader_clip(|k| rt.presented(k));
    assert!(slot[1] >= clip[1] && slot[1] < clip[1] + clip[3], "top of HTML body must be visible on open");
    #[cfg(target_os = "macos")]
    {
        let frames = pm_render::reader::compute_view_frames(slot, clip).expect("HTML webview visible on open");
        assert!(frames.container[1] >= clip[1] - 0.5);
        assert!(frames.container[1] + frames.container[3] <= clip[1] + clip[3] + 0.5);
        assert!(frames.container[3] > 200.0, "top of HTML body should have substantial visible height: {}", frames.container[3]);
    }
}

#[test]
fn r_ai_summary_defaults_and_persists_per_thread_on_device() {
    let (store, bodies) = crate::sample::build_real_thread_store(&[], false);
    let mut s = AppState::new();
    s.ai.availability = pm_ai::Availability::Available;
    s.ai.enabled = true;
    s.ai.summary_open = true;

    // 1. Short thread / short open message collapses summary to one line by default.
    crate::sample::open_real_thread_from_store(&mut s, &store, &bodies, 1);
    assert!(s.ai.summary_collapsed, "short thread/message must collapse AI summary by default");

    // 2. First open of a long thread with substantive body expands summary by default,
    //    and records Read so a subsequent visit collapses it.
    crate::sample::open_real_thread_from_store(&mut s, &store, &bodies, 0);
    let long_thread = s.items[0].meta.thread.clone();
    assert!(!s.ai.summary_collapsed, "first open of long thread should expand AI summary");
    assert_eq!(s.ai.summary_prefs.get(&long_thread), Some(&crate::ai::SummaryThreadPref::Read));

    // 3. Reopening the same long thread collapses the already-read summary by default.
    crate::sample::open_real_thread_from_store(&mut s, &store, &bodies, 1);
    crate::sample::open_real_thread_from_store(&mut s, &store, &bodies, 0);
    assert!(s.ai.summary_collapsed, "already-read summary should collapse to one line on revisit");

    // 4. Explicit click persists the user's choice per thread on this device (`kv`), surviving reload.
    s.toggle_ai_summary_collapsed();
    assert!(!s.ai.summary_collapsed);
    assert_eq!(s.ai.summary_prefs.get(&long_thread), Some(&crate::ai::SummaryThreadPref::Expanded));

    let encoded = crate::ai::encode_summary_prefs(&s.ai.summary_prefs);
    store.set_kv_json(crate::account::keys::AI_SUMMARY_PREFS, &encoded).unwrap();
    let reloaded_prefs = crate::ai::load_summary_prefs(&store);

    let mut s2 = AppState::new();
    s2.ai.availability = pm_ai::Availability::Available;
    s2.ai.enabled = true;
    s2.ai.summary_open = true;
    s2.ai.summary_prefs = reloaded_prefs;
    crate::sample::open_real_thread_from_store(&mut s2, &store, &bodies, 0);
    assert!(!s2.ai.summary_collapsed, "persisted Expanded choice should survive device reload");
}

#[test]
fn r_switching_threads_and_reduce_motion_land_instantly_and_shortcuts_fit() {
    // Switching from short thread to long thread (and under Reduce Motion) lands instantaneously.
    let (store, bodies) = crate::sample::build_real_thread_store(&[], false);
    let mut s = AppState::new();
    crate::sample::open_real_thread_from_store(&mut s, &store, &bodies, 1);
    let mut rt = new_runtime(s, crate::ui::view, (1440.0, 900.0), Env { system_dark: true, scale: 2.0 });
    rt.on_key = Some(crate::on_key);
    rt.poll = Some(crate::poll);
    rt.set_system_reduced_motion(true);
    settle(&mut rt);

    // Open the 10-message thread in place (simulating selection change / notification open).
    rt.update(|s, _| {
        crate::sample::open_real_thread_from_store(s, &store, &bodies, 0);
    });
    // First frame after switch lands instantaneously within top 140 pt with zero animation.
    rt.frame(0.0);
    let (scroll, _) = rt.presented("reader-scroll").expect("reader-scroll");
    let (head, _) = rt.presented("reader-open-head").expect("reader-open-head");
    let delta = head[1] - scroll[1];
    assert!((0.0..=140.0).contains(&delta), "instant switch under Reduce Motion: delta={delta}");

    // Shortcuts sheet fits cleanly inside 1440x900 with the added N/P/O/; entries.
    let mut srt = new_runtime(
        {
            let mut st = AppState::new();
            crate::sample::inbox(&mut st);
            st.shortcuts = true;
            st
        },
        crate::ui::view,
        (1440.0, 900.0),
        Env { system_dark: true, scale: 2.0 },
    );
    srt.on_key = Some(crate::on_key);
    srt.poll = Some(crate::poll);
    settle(&mut srt);
    let (sheet, _) = srt.presented("shortcuts").expect("shortcuts");
    assert!(sheet[1] >= 38.0 && sheet[1] + sheet[3] <= 876.0, "shortcuts sheet clipped: {sheet:?}");
}

#[test]
fn one_account_timeout_leaves_app_online_and_marks_only_that_account() {
    let mut rt = rt(|s| {
        crate::system::scene_account_unreachable(s);
        s.sys.account_unreachable.clear();
        s.clock_now = Some(10_000);
    });
    let acct0 = rt.state.accounts[0].clone();
    let acct1 = rt.state.accounts[1].clone();

    rt.state.record_sync_error_with_retry(&acct0, &pm_sync::Error::Timeout("imap.northwind.example".into()), Some(30));
    rt.invalidate();
    rt.frame(1.0 / 60.0);

    assert!(rt.state.sys.network_online, "single account timeout must leave app online");
    assert_eq!(rt.state.sys.account_unreachable.len(), 1);
    let info = rt.state.sys.unreachable_for(&acct0.id).expect("failing account marked unreachable");
    assert_eq!(info.attempts, 1);
    assert_eq!(info.since, 10_000);
    assert_eq!(info.tooltip(10_000), "Can't reach imap.northwind.example · retrying in 30 s");
    assert!(rt.state.sys.unreachable_for(&acct1.id).is_none(), "healthy accounts stay unmarked");

    // Sidebar shows a small warning dot only for the failing account; no banner yet and no Outbox.
    assert!(rt.find(&format!("acct-unreachable-dot-{}", acct0.id)).is_some());
    assert!(rt.find(&format!("acct-unreachable-dot-{}", acct1.id)).is_none());
    assert!(rt.find("account-unreachable-banner").is_none());
    assert!(rt.find("f-outbox").is_none(), "Outbox must not auto-appear when online");
}

#[test]
fn successful_sync_clears_stale_offline_state() {
    let mut rt = rt(crate::sample::inbox);
    let acct0 = rt.state.accounts[0].clone();

    assert!(!rt.state.apply_reachability(false));
    rt.invalidate();
    rt.frame(1.0 / 60.0);
    assert!(!rt.state.sys.network_online);
    assert!(rt.find("f-outbox").is_some());

    // Any successful sync proves connectivity and immediately heals stale offline state.
    let healed = rt.state.record_sync_success(&acct0.id);
    rt.invalidate();
    rt.frame(1.0 / 60.0);
    assert!(healed);
    assert!(rt.state.sys.network_online);
    assert!(rt.state.sys.offline_since.is_none());
    assert!(rt.state.sys.offline_toast.is_none());
    assert!(rt.find("f-outbox").is_none());
}

#[test]
fn reachability_unsatisfied_offline_then_satisfied_online_flushes_outbox_and_ops() {
    use crate::macos::reachability::PathStatus;

    let mut rt = rt(crate::sample::inbox);
    rt.state.clock_now = Some(20_000);

    // Unsatisfied -> offline.
    assert!(!rt.state.apply_reachability(PathStatus::Unsatisfied.is_online()));
    rt.invalidate();
    rt.frame(1.0 / 60.0);
    assert!(!rt.state.sys.network_online);
    assert!(rt.state.sys.offline_since.is_some());
    assert!(rt.find("f-outbox").is_some());

    // Prepare a deferred offline Outbox draft and a backed-off pending op in a store.
    let mut store = pm_store::Store::open_in_memory().unwrap();
    let acct = rt.state.accounts[0].clone();
    store.upsert_account(&acct).unwrap();
    let mb = pm_core::Mailbox {
        id: pm_core::MailboxId::for_remote(&acct.id, "INBOX"),
        account: acct.id.clone(),
        remote_name: "INBOX".into(),
        name: "Inbox".into(),
        role: pm_core::MailboxRole::Inbox,
        uid_validity: Some(1),
        unread: 1,
        total: 1,
    };
    store.upsert_mailbox(&mb).unwrap();
    let mut m = rt.state.items[0].meta.clone();
    m.account = acct.id.clone();
    m.mailbox = mb.id.clone();
    store.upsert_messages(&mut [m.clone()]).unwrap();
    let op_id = store.apply_action(&m.id, &pm_core::MailAction::Seen { on: true }, 20_000).unwrap();
    assert_eq!(store.claim_ops(20_000, 10).unwrap().len(), 1);
    store.retry_op(op_id, "offline", 20_120).unwrap();

    let draft = pm_core::Draft {
        id: "d-offline".into(),
        account: acct.id.clone(),
        kind: pm_core::DraftKind::Reply,
        from: pm_core::Address::new(Some("Alex Rivera"), acct.email.clone()),
        to: "Mira Santos <mira@lakeside.example>".into(),
        cc: String::new(),
        bcc: String::new(),
        subject: "Re: Status".into(),
        body: "Will send on reconnect.".into(),
        markdown: false,
        attachments: vec![],
        in_reply_to: None,
        references: vec![],
        source: None,
        state: pm_core::DraftState::Queued,
        send_at: Some(20_060),
        error: Some("offline".into()),
        updated_at: 20_000,
    };
    store.save_draft(&draft).unwrap();
    store.defer_draft("d-offline", 20_060, Some("offline")).unwrap();
    assert!(store.claim_due(20_010).unwrap().is_empty());
    assert!(store.claim_ops(20_010, 10).unwrap().is_empty());

    // Satisfied -> online, triggering immediate outbox + ops flush.
    assert!(rt.state.apply_reachability(PathStatus::Satisfied.is_online()));
    assert!(rt.state.sys.network_online);
    assert!(rt.state.sys.offline_since.is_none());
    assert_eq!(store.requeue_deferred_drafts(20_010).unwrap(), 1);
    assert_eq!(store.requeue_pending_ops(20_010).unwrap(), 1);
    assert_eq!(store.claim_due(20_010).unwrap().len(), 1);
    assert_eq!(store.claim_ops(20_010, 10).unwrap().len(), 1);

    // Reconciling a stale false without an external edge still recovers to online.
    rt.state.sys.network_online = false;
    assert!(rt.state.apply_reachability(true));
    assert!(rt.state.sys.network_online);
}

#[test]
fn send_timeout_while_reachable_retries_rather_than_showing_offline() {
    let mut rt = rt(crate::sample::inbox);
    rt.state.clock_now = Some(30_000);
    let acct = rt.state.accounts[0].clone();
    let draft = pm_core::Draft {
        id: "d-retry".into(),
        account: acct.id.clone(),
        kind: pm_core::DraftKind::Reply,
        from: pm_core::Address::new(Some("Alex Rivera"), acct.email.clone()),
        to: "Mira Santos <mira@lakeside.example>".into(),
        cc: String::new(),
        bcc: String::new(),
        subject: "Re: Export".into(),
        body: "Retrying cleanly.".into(),
        markdown: false,
        attachments: vec![],
        in_reply_to: None,
        references: vec![],
        source: None,
        state: pm_core::DraftState::Sending,
        send_at: Some(30_000),
        error: None,
        updated_at: 30_000,
    };
    rt.state.sys.outbox.push(draft);

    let err = pm_sync::Error::Timeout("smtp.northwind.example".into());
    // 1st failure -> 15 s backoff, stays online, no offline toast.
    rt.state.record_send_failure("d-retry", &acct, "mira@lakeside.example", &err);
    assert!(rt.state.sys.network_online);
    assert!(rt.state.sys.offline_toast.is_none());
    assert_eq!(rt.state.sys.outbox[0].state, pm_core::DraftState::Queued);
    assert_eq!(rt.state.sys.outbox[0].send_at, Some(30_015));
    assert_eq!(rt.state.sys.outbox[0].error.as_deref(), Some(crate::system::TRANSIENT_SEND_RETRY_MSG));

    // 2nd failure -> 30 s backoff; 3rd failure -> 60 s backoff.
    rt.state.record_send_failure("d-retry", &acct, "mira@lakeside.example", &err);
    assert_eq!(rt.state.sys.outbox[0].send_at, Some(30_030));
    rt.state.record_send_failure("d-retry", &acct, "mira@lakeside.example", &err);
    assert_eq!(rt.state.sys.outbox[0].send_at, Some(30_060));
    assert!(rt.state.sys.network_online);

    // Outbox row displays "Couldn't reach the server, retrying".
    rt.state.set_folder(crate::state::Folder::Outbox);
    rt.invalidate();
    rt.frame(1.0 / 60.0);
    assert!(rt.find("outbox-row-d-retry").is_some());
    assert!(rt.find("outbox-retry-msg-d-retry").is_some());

    // By contrast, when OS reachability says offline, send failure queues with the offline toast.
    rt.state.apply_reachability(false);
    rt.state.record_send_failure("d-retry", &acct, "mira@lakeside.example", &err);
    assert_eq!(rt.state.sys.offline_toast.as_deref(), Some("Reply queued · sends when you reconnect"));
    assert_eq!(rt.state.sys.outbox[0].error.as_deref(), Some("offline"));
}

#[test]
fn three_consecutive_failures_show_per_account_banner_and_clear_on_success() {
    let mut rt = rt(|s| {
        crate::system::scene_account_unreachable(s);
        s.sys.account_unreachable.clear();
        s.clock_now = Some(10_000);
    });
    let acct = rt.state.accounts[0].clone();
    let err = pm_sync::Error::Timeout("imap.northwind.example".into());

    // 1st failure at t = 10_000: dot only, no banner.
    rt.state.record_sync_error_with_retry(&acct, &err, Some(30));
    rt.invalidate();
    rt.frame(1.0 / 60.0);
    assert!(rt.find(&format!("acct-unreachable-dot-{}", acct.id)).is_some());
    assert!(rt.find("account-unreachable-banner").is_none());

    // 2nd failure at t = 10_060: still no banner.
    rt.state.clock_now = Some(10_060);
    rt.state.record_sync_error_with_retry(&acct, &err, Some(30));
    rt.invalidate();
    rt.frame(1.0 / 60.0);
    assert!(rt.find("account-unreachable-banner").is_none());

    // 3rd failure at t = 10_090 (under 2 minutes): still no banner.
    rt.state.clock_now = Some(10_090);
    rt.state.record_sync_error_with_retry(&acct, &err, Some(30));
    rt.invalidate();
    rt.frame(1.0 / 60.0);
    assert!(rt.find("account-unreachable-banner").is_none());

    // Past 2 minutes (t = 10_120) with 3 consecutive failures: per-account banner appears!
    rt.state.clock_now = Some(10_120);
    rt.invalidate();
    rt.frame(1.0 / 60.0);
    assert!(rt.state.sys.network_online);
    assert!(rt.find("account-unreachable-banner").is_some());
    assert!(rt.find("unreachable-retry").is_some());

    // Dismissing hides the banner while keeping the sidebar warning dot.
    click(&mut rt, "unreachable-dismiss");
    assert!(rt.find("account-unreachable-banner").is_none());
    assert!(rt.find(&format!("acct-unreachable-dot-{}", acct.id)).is_some());

    // Successful sync clears both the banner and the sidebar warning dot.
    rt.state.record_sync_success(&acct.id);
    rt.invalidate();
    rt.frame(1.0 / 60.0);
    assert!(rt.state.sys.account_unreachable.is_empty());
    assert!(rt.find(&format!("acct-unreachable-dot-{}", acct.id)).is_none());
    assert!(rt.find("account-unreachable-banner").is_none());

    // Scene `account-unreachable` Retry button clears the banner and passes layout audit at 1100x700 and 1440x900.
    for (w, h) in [(1100.0_f32, 700.0_f32), (1440.0_f32, 900.0_f32)] {
        for dark in [true, false] {
            let mut s = AppState::new();
            crate::system::scene_account_unreachable(&mut s);
            let mut r = new_runtime(s, crate::ui::view, (w, h), Env { system_dark: dark, scale: 2.0 });
            r.on_key = Some(crate::on_key);
            r.poll = Some(crate::poll);
            settle(&mut r);
            let v = layout_violations(&r);
            assert!(v.is_empty(), "account-unreachable @ {}x{} dark={dark} violations: {v:?}", w as u32, h as u32);
            assert!(r.find("account-unreachable-banner").is_some());
            click(&mut r, "unreachable-retry");
            assert!(r.find("account-unreachable-banner").is_none());
            assert!(r.state.sys.account_unreachable.is_empty());
        }
    }
}

// ───────────────────────────── Package V: live plan & account refresh ─────────────────────────────

#[derive(Clone, Copy)]
enum StubMeMode {
    Free,
    Plus,
    Unavailable,
    SignedOut,
}

struct StubCloud {
    rt: tokio::runtime::Runtime,
    client: pm_cloud::Client,
    tokens: pm_cloud::TokenStore,
    mode: std::sync::Arc<std::sync::Mutex<StubMeMode>>,
    me_calls: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    _server: tokio::task::AbortHandle,
}

impl Drop for StubCloud {
    fn drop(&mut self) {
        self._server.abort();
    }
}

impl StubCloud {
    fn start(initial: StubMeMode) -> Self {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().unwrap();
        let mode = std::sync::Arc::new(std::sync::Mutex::new(initial));
        let me_calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (addr, abort) = rt.block_on({
            let mode = mode.clone();
            let me_calls = me_calls.clone();
            async move {
                let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                let addr = listener.local_addr().unwrap();
                let handle = tokio::spawn(async move {
                    loop {
                        let Ok((mut sock, _)) = listener.accept().await else { break };
                        let mode = mode.clone();
                        let me_calls = me_calls.clone();
                        tokio::spawn(async move {
                            let mut buf = vec![0u8; 8192];
                            let n = sock.read(&mut buf).await.unwrap_or(0);
                            if n == 0 {
                                return;
                            }
                            let req = String::from_utf8_lossy(&buf[..n]);
                            let first = req.lines().next().unwrap_or("");
                            let (status, body) = if first.starts_with("POST /v1/auth/app/exchange ") {
                                (
                                    "200 OK",
                                    r#"{"access_token":"stub-access","refresh_token":"stub-refresh","device_id":"dev-stub","expires_in":900}"#,
                                )
                            } else if first.starts_with("POST /v1/auth/refresh ") {
                                let m = *mode.lock().unwrap();
                                if matches!(m, StubMeMode::SignedOut) {
                                    ("401 Unauthorized", r#"{"error":"token_revoked"}"#)
                                } else {
                                    (
                                        "200 OK",
                                        r#"{"access_token":"stub-access-2","refresh_token":"stub-refresh-2","device_id":"dev-stub","expires_in":900}"#,
                                    )
                                }
                            } else if first.starts_with("GET /v1/me ") {
                                me_calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                                match *mode.lock().unwrap() {
                                    StubMeMode::Free => (
                                        "200 OK",
                                        r#"{"user":{"id":"u-stub","email":"me@alexrivera.example","name":"Alex Rivera","created_at":"2026-12-01T00:00:00Z"},"plan":"free","plan_limits":{"devices":2,"mailboxes":3,"provider_rules":10},"founder":false,"devices_used":2}"#,
                                    ),
                                    StubMeMode::Plus => (
                                        "200 OK",
                                        r#"{"user":{"id":"u-stub","email":"me@alexrivera.example","name":"Alex Rivera","created_at":"2026-12-01T00:00:00Z"},"plan":"plus","plan_limits":{"devices":null,"mailboxes":null,"provider_rules":null},"founder":false,"devices_used":2}"#,
                                    ),
                                    StubMeMode::Unavailable => ("503 Service Unavailable", r#"{"error":"unavailable"}"#),
                                    StubMeMode::SignedOut => ("401 Unauthorized", r#"{"error":"token_revoked"}"#),
                                }
                            } else {
                                ("404 Not Found", r#"{"error":"not_found"}"#)
                            };
                            let resp = format!(
                                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                                body.len()
                            );
                            let _ = sock.write_all(resp.as_bytes()).await;
                        });
                    }
                });
                (addr, handle.abort_handle())
            }
        });
        let base = format!("http://{addr}");
        let tokens = pm_cloud::TokenStore::memory(pm_cloud::Flavor::Staging);
        let client = pm_cloud::Client::with_base(base, tokens.clone()).unwrap();
        let attempt = pm_cloud::SignIn::start(pm_cloud::Flavor::Staging, "Test Mac").unwrap();
        let cb = attempt.accept_callback(&format!("penmail-dev://auth/callback?code=stub-code&state={}", attempt.state)).unwrap();
        let dev =
            pm_cloud::DeviceInfo { name: "Test Mac".into(), model: "Mac16,1".into(), os: "macOS 26.0".into(), app_version: "0.1.0".into() };
        rt.block_on(client.exchange(&attempt, &cb, &dev)).unwrap();
        Self { rt, client, tokens, mode, me_calls, _server: abort }
    }

    fn set_mode(&self, next: StubMeMode) {
        *self.mode.lock().unwrap() = next;
    }

    fn me_calls(&self) -> usize {
        self.me_calls.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn drive_pending(&self, ui: &mut Runtime<AppState>, store: &pm_store::Store, now: i64) -> bool {
        let Some((seq, _)) = ui.state.plan_refresh.take_pending_request() else {
            return false;
        };
        let outcome = self.rt.block_on(crate::worker::fetch_me_with_store(&self.client, store, now));
        ui.update(|s, _| s.finish_me_refresh(seq, outcome, now));
        ui.frame(1.0 / 60.0);
        true
    }
}

fn stub_me(plan: &str) -> pm_cloud::Me {
    if plan == "plus" {
        serde_json::from_value(serde_json::json!({
            "user": {"id": "u-stub", "email": "me@alexrivera.example", "name": "Alex Rivera", "created_at": "2026-12-01T00:00:00Z"},
            "plan": "plus", "plan_limits": {"devices": null, "mailboxes": null, "provider_rules": null},
            "founder": false, "devices_used": 2
        }))
        .unwrap()
    } else {
        serde_json::from_value(serde_json::json!({
            "user": {"id": "u-stub", "email": "me@alexrivera.example", "name": "Alex Rivera", "created_at": "2026-12-01T00:00:00Z"},
            "plan": "free", "plan_limits": {"devices": 2, "mailboxes": 3, "provider_rules": 10},
            "founder": false, "devices_used": 2
        }))
        .unwrap()
    }
}

fn live_account_rt(now: i64, plan: &str) -> Runtime<AppState> {
    let mut s = AppState::new();
    crate::sample::settings(&mut s, crate::settings::Section::Account);
    s.sample = false;
    s.clock_now = Some(now);
    s.plan_refresh.tz_offset = Some(time::UtcOffset::UTC);
    s.set_me_at(stub_me(plan), now);
    let mut ui = new_runtime(s, crate::ui::view, (1440.0, 900.0), Env { system_dark: true, scale: 2.0 });
    ui.on_key = Some(crate::on_key);
    ui.poll = Some(crate::poll);
    ui.frame(0.0);
    ui
}

#[test]
fn plan_refresh_focus_return_after_upgrade_flips_free_to_plus_live() {
    let now = 1_796_380_920; // 2026-12-04 10:42:00 UTC
    let store = pm_store::Store::open_in_memory().unwrap();
    let stub = StubCloud::start(StubMeMode::Free);
    let mut ui = live_account_rt(now, "free");

    // Verify Free starting state: FREE badge, Upgrade + Manage buttons, blocking limit sheet.
    assert!(ui.find("upgrade").is_some());
    assert!(ui.find("manage-sub").is_some());
    assert!(find_text(&ui, "Penmail Free"));
    assert!(find_text(&ui, "Both open pentelic.ai in your browser"));

    // Click Upgrade to Plus -> marks billing pending.
    click(&mut ui, "upgrade");
    assert!(ui.state.plan_refresh.is_billing_pending());

    // Simulate a blocking limit sheet also being open when returning from checkout.
    ui.update(|s, _| {
        s.limit = Some(crate::account::Limit::Mailboxes { used: 3, limit: 3, adding: None });
    });
    ui.frame(1.0 / 60.0);
    assert!(ui.find("limit-sheet").is_some());

    // User switches to browser, upgrades to Plus on pentelic.ai, then returns focus to Penmail.
    ui.window_focus(false);
    ui.frame(0.1);
    stub.set_mode(StubMeMode::Plus);
    ui.window_focus(true);
    ui.frame(0.05);

    assert!(ui.state.plan_refresh.is_spinning(), "returning from checkout should immediately fetch /me");
    assert!(stub.drive_pending(&mut ui, &store, now + 15));
    assert_eq!(stub.me_calls(), 1);

    // Everywhere updates live without restart:
    assert!(ui.state.me.as_ref().is_some_and(pm_cloud::Me::is_plus));
    assert!(ui.state.limit.is_none(), "blocking limit sheet must disappear once Plus unlocks it");
    assert!(ui.find("limit-sheet").is_none());
    assert!(ui.find("upgrade").is_none(), "Upgrade button disappears on Plus");
    assert!(ui.find("manage-sub").is_some(), "Manage subscription remains on Plus");
    assert!(find_text(&ui, "Penmail Plus"));
    assert!(find_text(&ui, "$4.99/mo"));
    assert!(find_text(&ui, "2 · unlimited"));
    assert!(find_text(&ui, "3 · unlimited"));
    assert!(find_text(&ui, "Opens pentelic.ai in your browser"));
    assert!(find_text(&ui, "You're on Penmail Plus. Thanks!"));
    assert!(ui.find("toast-undo").is_none(), "plan change toast must be calm without Undo");

    // Sidebar footer badge flipped to PLUS live.
    let footer_badge_texts: Vec<String> =
        ui.elements().into_iter().filter(|e| e.text.as_deref() == Some("Plus")).filter_map(|e| e.text).collect();
    assert!(footer_badge_texts.len() >= 2, "both profile and sidebar footer badges show Plus");

    // Offline cache (`remember_me`) was updated to Plus.
    let cached: crate::account::CachedMe = store.kv_json(crate::account::keys::ME).unwrap().expect("cached me written");
    assert!(cached.me.is_plus());
    assert_eq!(cached.at, now + 15);

    // Plus-gated features unlock immediately without restart (e.g. saved search & templates).
    ui.update(|s, _| {
        s.search = rune::TextEdit::new("from:mira");
        s.save_current_search();
        assert!(s.limit.is_none(), "saved search should unlock immediately on Plus");
        s.open_new_message();
        s.open_templates(None);
        assert!(s.limit.is_none(), "templates should unlock immediately on Plus");
    });

    // Settings -> Plan also reflects Plus live (Manage subscription only, no Upgrade).
    click(&mut ui, "set-plan");
    assert!(ui.find("plan-upgrade").is_none());
    assert!(ui.find("plan-manage").is_some());

    // Polling stopped immediately once the plan changed.
    assert!(!ui.state.plan_refresh.is_billing_pending());
    for _ in 0..6 {
        ui.frame(5.0);
        assert!(!stub.drive_pending(&mut ui, &store, now + 60), "no polling after plan changed");
    }
    assert_eq!(stub.me_calls(), 1);
}

#[test]
fn plan_refresh_manual_button_and_palette_fetch_once_and_show_checked_state() {
    let now = 1_796_380_920;
    let store = pm_store::Store::open_in_memory().unwrap();
    let stub = StubCloud::start(StubMeMode::Free);
    let mut ui = live_account_rt(now, "free");

    // Account page Refresh button shows the required tooltip on hover.
    settle(&mut ui);
    let (rx, ry) = ui.find("account-plan-refresh").expect("account refresh button");
    ui.pointer_move(rx, ry);
    ui.frame(1.0 / 60.0);
    ui.frame(ui.help_delay + 0.2);
    assert_eq!(ui.help_tooltip().map(|(t, _)| t), Some("Check your plan now"), "Refresh button must show 'Check your plan now' tooltip");

    // Click Refresh -> spins, shows "Checking…", and deduplicates a second click while in flight.
    click(&mut ui, "account-plan-refresh");
    assert!(ui.state.plan_refresh.is_spinning());
    assert!(ui.find("account-plan-refresh-spin").is_some());
    assert!(find_text(&ui, "Checking…"));
    let seq_first = ui.state.plan_refresh.seq;
    ui.update(|s, _| s.refresh_plan_manual());
    assert_eq!(ui.state.plan_refresh.seq, seq_first, "in-flight refresh must not double-fetch");

    // Deliver stub response -> stops spinning and shows "Checked just now" muted next to it.
    assert!(stub.drive_pending(&mut ui, &store, now + 2));
    assert_eq!(stub.me_calls(), 1);
    assert!(!ui.state.plan_refresh.is_spinning());
    assert!(find_text(&ui, "Checked just now"));

    // Settings -> Plan also has Refresh button with tooltip, spins while fetching, shows Checked just now.
    click(&mut ui, "set-plan");
    settle(&mut ui);
    let (px, py) = ui.find("plan-page-refresh").expect("plan refresh button");
    ui.pointer_move(px, py);
    ui.frame(1.0 / 60.0);
    ui.frame(ui.help_delay + 0.2);
    assert_eq!(
        ui.help_tooltip().map(|(t, _)| t),
        Some("Check your plan now"),
        "Settings -> Plan Refresh button must show 'Check your plan now' tooltip"
    );
    ui.update(|s, _| s.plan_refresh.checked_note_at = None);
    ui.frame(1.0 / 60.0);
    click(&mut ui, "plan-page-refresh");
    assert!(ui.state.plan_refresh.is_spinning());
    assert!(find_text(&ui, "Checking…"));
    assert!(stub.drive_pending(&mut ui, &store, now + 4));
    assert_eq!(stub.me_calls(), 2);
    assert!(find_text(&ui, "Checked just now"));

    // Palette command "Refresh account & plan" triggers a manual refresh and updates plan live.
    stub.set_mode(StubMeMode::Plus);
    ui.update(|s, tx| {
        s.settings = None;
        s.palette = Some(crate::palette::Palette::new());
        let rows = crate::palette::rows(s, "Refresh account");
        let cmd =
            rows.iter().find(|r| r.title == "Refresh account & plan").expect("palette must list 'Refresh account & plan'").cmd.clone();
        crate::palette::run(s, cmd, tx);
    });
    ui.frame(1.0 / 60.0);
    assert!(stub.drive_pending(&mut ui, &store, now + 6));
    assert_eq!(stub.me_calls(), 3);
    assert!(ui.state.me.as_ref().is_some_and(pm_cloud::Me::is_plus));
    assert!(find_text(&ui, "You're on Penmail Plus. Thanks!"));

    // Downgrade via Manage subscription -> focus return shows "Plan changed to Free".
    ui.update(|s, _| s.open_settings(crate::settings::Section::Account));
    ui.frame(1.0 / 60.0);
    click(&mut ui, "manage-sub");
    stub.set_mode(StubMeMode::Free);
    ui.window_focus(false);
    ui.frame(0.1);
    ui.window_focus(true);
    ui.frame(0.05);
    assert!(stub.drive_pending(&mut ui, &store, now + 10));
    assert!(!ui.state.me.as_ref().is_some_and(pm_cloud::Me::is_plus));
    assert!(find_text(&ui, "Plan changed to Free"));
    assert!(ui.find("upgrade").is_some());
}

#[test]
fn plan_refresh_polling_stops_after_plan_change_or_two_minutes() {
    let now = 1_796_380_920;
    let store = pm_store::Store::open_in_memory().unwrap();

    // Case A: plan changes on the 3rd poll (t = 10 s); polling stops immediately after.
    let stub = StubCloud::start(StubMeMode::Free);
    let mut ui = live_account_rt(now, "free");
    click(&mut ui, "upgrade");
    ui.window_focus(false);
    ui.frame(0.1);
    ui.window_focus(true);
    ui.frame(0.05);
    // Poll 1 at t = 0 s -> still Free.
    assert!(stub.drive_pending(&mut ui, &store, now + 1));
    assert!(ui.state.plan_refresh.is_billing_pending());
    // Poll 2 at t = 5 s -> still Free.
    ui.frame(5.0);
    assert!(stub.drive_pending(&mut ui, &store, now + 6));
    assert!(ui.state.plan_refresh.is_billing_pending());
    // Polar webhook lands before poll 3 at t = 10 s -> Plus!
    stub.set_mode(StubMeMode::Plus);
    ui.frame(5.0);
    assert!(stub.drive_pending(&mut ui, &store, now + 11));
    assert!(ui.state.me.as_ref().is_some_and(pm_cloud::Me::is_plus));
    assert!(!ui.state.plan_refresh.is_billing_pending(), "polling must stop immediately after plan changes");
    assert_eq!(stub.me_calls(), 3);
    // Further ticks do nothing.
    for step in 1..=10 {
        ui.frame(5.0);
        assert!(!stub.drive_pending(&mut ui, &store, now + 11 + step * 5));
    }
    assert_eq!(stub.me_calls(), 3);

    // Case B: plan never changes -> polling stops at 2 minutes (120 s).
    let stub_b = StubCloud::start(StubMeMode::Free);
    let mut ui_b = live_account_rt(now, "free");
    click(&mut ui_b, "upgrade");
    ui_b.window_focus(false);
    ui_b.frame(0.1);
    ui_b.window_focus(true);
    ui_b.frame(0.05);
    assert!(stub_b.drive_pending(&mut ui_b, &store, now + 1));
    let mut polls_within_2m = 1usize;
    for step in 1..=24 {
        ui_b.frame(5.0);
        if stub_b.drive_pending(&mut ui_b, &store, now + 1 + step * 5) {
            polls_within_2m += 1;
        }
    }
    assert!(!ui_b.state.plan_refresh.is_billing_pending(), "billing polling must stop after 2 minutes");
    assert!((20..=25).contains(&polls_within_2m), "expected ~5 s polling over 2 min, got {polls_within_2m}");
    let calls_at_stop = stub_b.me_calls();
    // Advance another 60 seconds: zero additional fetches.
    for step in 1..=12 {
        ui_b.frame(5.0);
        assert!(!stub_b.drive_pending(&mut ui_b, &store, now + 130 + step * 5));
    }
    assert_eq!(stub_b.me_calls(), calls_at_stop);
    assert!(ui_b.state.fx.toast.is_none(), "no toast when plan did not change");
}

#[test]
fn plan_refresh_focus_staleness_and_deep_link() {
    let now = 1_796_380_920;
    let store = pm_store::Store::open_in_memory().unwrap();
    let stub = StubCloud::start(StubMeMode::Plus);
    let mut ui = live_account_rt(now, "free");

    // Recent check (< 5 min): focus return does NOT fetch.
    ui.update(|s, _| s.clock_now = Some(now + 120));
    ui.window_focus(false);
    ui.frame(0.1);
    ui.window_focus(true);
    ui.frame(0.05);
    assert!(ui.state.plan_refresh.take_pending_request().is_none(), "fresh /me (< 5 min) should not trigger focus fetch");

    // Stale check (> 5 min): focus return quietly triggers a Focus fetch (no button spin).
    ui.update(|s, _| s.clock_now = Some(now + 305));
    ui.window_focus(false);
    ui.frame(0.1);
    ui.window_focus(true);
    ui.frame(0.05);
    assert!(!ui.state.plan_refresh.is_spinning(), "quiet focus refresh should not spin the manual button");
    assert!(stub.drive_pending(&mut ui, &store, now + 305));
    assert_eq!(stub.me_calls(), 1);
    assert!(ui.state.me.as_ref().is_some_and(pm_cloud::Me::is_plus));

    // Deep link `penmail://billing/refresh` (or staging scheme) fetches /me immediately.
    stub.set_mode(StubMeMode::Free);
    let scheme = pm_cloud::Flavor::current().url_scheme();
    let url = format!("{scheme}://billing/refresh");
    ui.update(move |s, tx| crate::on_open_url(s, &url, tx));
    ui.frame(1.0 / 60.0);
    assert!(ui.state.plan_refresh.is_spinning());
    assert!(stub.drive_pending(&mut ui, &store, now + 310));
    assert_eq!(stub.me_calls(), 2);
    assert!(!ui.state.me.as_ref().is_some_and(pm_cloud::Me::is_plus));
    assert!(find_text(&ui, "Plan changed to Free"));

    // Device removed elsewhere (401 SignedOut on stale focus check) returns to Welcome with message.
    stub.set_mode(StubMeMode::SignedOut);
    ui.update(|s, _| s.clock_now = Some(now + 700));
    ui.window_focus(false);
    ui.frame(0.1);
    ui.window_focus(true);
    ui.frame(0.05);
    assert!(stub.drive_pending(&mut ui, &store, now + 700));
    assert_eq!(ui.state.phase, Phase::Welcome);
    assert!(ui.state.me.is_none());
    assert!(ui.state.sign_in_error.as_deref().is_some_and(|e| e.contains("signed out")));
}

#[test]
fn plan_refresh_offline_shows_cached_plan_and_exact_inline_reason() {
    // 2026-12-04 10:42:00 UTC -> formats as "10:42" with UTC offset.
    let cached_at = 1_796_380_920;
    let now = cached_at + 600;
    let store = pm_store::Store::open_in_memory().unwrap();
    let cached = crate::account::CachedMe { me: stub_me("free"), at: cached_at };
    store.set_kv_json(crate::account::keys::ME, &cached).unwrap();

    // Closed port client -> genuine network failure when offline.
    let offline_rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let dead_base = offline_rt.block_on(async {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        drop(listener);
        format!("http://{addr}")
    });
    // Point at closed port using a StubCloud whose server returns 503 AND test connection-refused client.
    let stub = StubCloud::start(StubMeMode::Unavailable);
    let mut ui = live_account_rt(cached_at, "free");
    ui.update(|s, _| s.clock_now = Some(now));

    // Manual refresh while cloud returns 503 keeps cached plan and shows exact inline reason.
    click(&mut ui, "account-plan-refresh");
    assert!(stub.drive_pending(&mut ui, &store, now));
    assert!(!ui.state.plan_refresh.is_spinning());
    assert!(find_text(&ui, "Penmail Free"), "cached plan stays visible offline");
    assert!(
        find_text(&ui, "Couldn't reach pentelic.ai. Using your plan from 10:42."),
        "Account page must show exact inline offline reason"
    );
    assert!(ui.find("account-plan-refresh-error").is_some());

    // Settings -> Plan shows the exact same inline offline reason and cached plan.
    click(&mut ui, "set-plan");
    assert!(ui.find("plan-page-refresh-error").is_some());
    assert!(find_text(&ui, "Couldn't reach pentelic.ai. Using your plan from 10:42."));

    // Also verify real network connection-refused produces Offline with the cached plan.
    let dead_client = pm_cloud::Client::with_base(dead_base, stub.tokens.clone()).unwrap();
    let net_outcome = offline_rt.block_on(crate::worker::fetch_me_with_store(&dead_client, &store, now));
    assert!(matches!(net_outcome, crate::account::MeRefreshOutcome::Offline { cached: Some(c) } if c.at == cached_at));

    // Reconnecting clears the inline error and updates plan live.
    stub.set_mode(StubMeMode::Plus);
    click(&mut ui, "plan-page-refresh");
    assert!(stub.drive_pending(&mut ui, &store, now + 10));
    assert!(ui.find("plan-page-refresh-error").is_none());
    assert!(find_text(&ui, "Checked just now"));
    assert!(ui.state.me.as_ref().is_some_and(pm_cloud::Me::is_plus));
}

#[test]
fn plan_refresh_states_have_zero_layout_violations_at_1100_and_1440() {
    use crate::settings::Section;
    type PlanLayoutCase = (&'static str, Box<dyn Fn(&mut AppState)>);
    let now = 1_796_380_920;
    let cases: Vec<PlanLayoutCase> = vec![
        ("account-idle", Box::new(|s| crate::sample::settings(s, Section::Account))),
        (
            "account-refreshing",
            Box::new(|s| {
                crate::sample::settings(s, Section::Account);
                s.plan_refresh.set_refreshing_for_scene();
            }),
        ),
        (
            "account-checked",
            Box::new(move |s| {
                crate::sample::settings(s, Section::Account);
                s.clock_now = Some(now);
                s.plan_refresh.checked_note_at = Some(now);
            }),
        ),
        (
            "account-offline",
            Box::new(move |s| {
                crate::sample::settings(s, Section::Account);
                s.clock_now = Some(now + 600);
                s.plan_refresh.tz_offset = Some(time::UtcOffset::UTC);
                s.working_offline(Some(crate::account::CachedMe { me: stub_me("free"), at: now }), now + 600);
            }),
        ),
        (
            "account-plus",
            Box::new(move |s| {
                crate::sample::settings(s, Section::Account);
                s.set_me_at(stub_me("plus"), now);
                s.info_toast("You're on Penmail Plus. Thanks!");
            }),
        ),
        (
            "plan-offline",
            Box::new(move |s| {
                crate::sample::settings(s, Section::Plan);
                s.clock_now = Some(now + 600);
                s.plan_refresh.tz_offset = Some(time::UtcOffset::UTC);
                s.working_offline(Some(crate::account::CachedMe { me: stub_me("free"), at: now }), now + 600);
            }),
        ),
        (
            "plan-refreshing",
            Box::new(|s| {
                crate::sample::settings(s, Section::Plan);
                s.plan_refresh.set_refreshing_for_scene();
            }),
        ),
    ];

    for (w, h) in [(1100.0_f32, 700.0_f32), (1440.0_f32, 900.0_f32)] {
        for (name, setup) in &cases {
            let mut s = AppState::new();
            setup(&mut s);
            let mut rt = new_runtime(s, crate::ui::view, (w, h), Env { system_dark: true, scale: 2.0 });
            rt.on_key = Some(crate::on_key);
            rt.poll = Some(crate::poll);
            settle(&mut rt);
            let v = layout_violations(&rt);
            assert!(v.is_empty(), "{name} @ {}x{} violations: {v:?}", w as u32, h as u32);
        }
    }
}

#[test]
fn icon_only_buttons_always_have_tooltips() {
    let mut missing = Vec::new();
    let mut audited = std::collections::HashSet::new();
    for &(name, setup) in crate::scenes() {
        audited.insert(name);
        let mut s = AppState::new();
        setup(&mut s);
        let mut rt = new_runtime(s, crate::ui::view, (1440.0, 900.0), Env { system_dark: true, scale: 2.0 });
        rt.on_key = Some(crate::on_key);
        rt.poll = Some(crate::poll);
        rt.frame(1.0 / 60.0);
        rt.frame(1.0 / 60.0);
        let els = rt.elements();
        let mut has_text = vec![false; els.len()];
        for (idx, e) in els.iter().enumerate() {
            if e.text.as_deref().is_some_and(|t| !t.trim().is_empty()) {
                let mut cur = Some(idx);
                while let Some(i) = cur {
                    has_text[i] = true;
                    cur = els[i].parent;
                }
            }
        }
        for (idx, e) in els.iter().enumerate() {
            if e.role != "button" || e.exiting || e.inert || e.rect[2] <= 0.0 || e.rect[3] <= 0.0 {
                continue;
            }
            if has_text[idx] {
                continue;
            }
            let tip = e.help.as_deref().map(str::trim).unwrap_or("");
            if tip.is_empty() {
                missing.push(format!("{name}: key={:?} label={:?} path={}", e.key, e.label, e.path));
            }
        }
    }
    // Also audit the detached menu bar popover window and standalone compose window.
    {
        let mut s = AppState::new();
        crate::sample::inbox(&mut s);
        let mut rt = new_runtime(s, crate::ui::menubar::window_view, (320.0, 420.0), Env { system_dark: true, scale: 2.0 });
        rt.frame(1.0 / 60.0);
        let els = rt.elements();
        let mut has_text = vec![false; els.len()];
        for (idx, e) in els.iter().enumerate() {
            if e.text.as_deref().is_some_and(|t| !t.trim().is_empty()) {
                let mut cur = Some(idx);
                while let Some(i) = cur {
                    has_text[i] = true;
                    cur = els[i].parent;
                }
            }
        }
        for (idx, e) in els.iter().enumerate() {
            if e.role != "button" || e.exiting || e.inert || e.rect[2] <= 0.0 || e.rect[3] <= 0.0 || has_text[idx] {
                continue;
            }
            if e.help.as_deref().map(str::trim).unwrap_or("").is_empty() {
                missing.push(format!("menubar-window: key={:?} label={:?}", e.key, e.label));
            }
        }
    }
    {
        let mut s = AppState::new();
        crate::sample::inbox(&mut s);
        s.open_new_message();
        let mut rt = new_runtime(s, crate::ui::compose::standalone_window_view, (760.0, 640.0), Env { system_dark: true, scale: 2.0 });
        rt.frame(1.0 / 60.0);
        let els = rt.elements();
        let mut has_text = vec![false; els.len()];
        for (idx, e) in els.iter().enumerate() {
            if e.text.as_deref().is_some_and(|t| !t.trim().is_empty()) {
                let mut cur = Some(idx);
                while let Some(i) = cur {
                    has_text[i] = true;
                    cur = els[i].parent;
                }
            }
        }
        for (idx, e) in els.iter().enumerate() {
            if e.role != "button" || e.exiting || e.inert || e.rect[2] <= 0.0 || e.rect[3] <= 0.0 || has_text[idx] {
                continue;
            }
            if e.help.as_deref().map(str::trim).unwrap_or("").is_empty() {
                missing.push(format!("compose-standalone: key={:?} label={:?}", e.key, e.label));
            }
        }
    }
    for required in [
        "reading-long-thread-real",
        "account-unreachable",
        "settings-account-refreshing",
        "tooltip-toolbar",
        "inbox-bulk-select",
        "inbox-select-all",
    ] {
        assert!(audited.contains(required), "expected scene {required:?} to be audited by icon_only_buttons_always_have_tooltips");
    }
    assert!(missing.is_empty(), "icon-only buttons without tooltips:\n{}", missing.join("\n"));
}

#[test]
fn tooltips_include_active_preset_shortcut_and_update_on_preset_change() {
    let mut app_rt = rt(crate::sample_inbox::inbox_unified);
    let help_of = |r: &Runtime<AppState>, key: &str| -> String {
        r.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .and_then(|e| e.help)
            .unwrap_or_else(|| panic!("missing help on {key:?}"))
    };

    // Penmail default preset: Archive E, Snooze H, Reply all A, Delete #, Sidebar ⌘\, Reading mode ⌘⇧R.
    assert!(
        help_of(&app_rt, "archive").contains("Archive") && help_of(&app_rt, "archive").contains('E'),
        "archive: {}",
        help_of(&app_rt, "archive")
    );
    assert!(
        help_of(&app_rt, "snooze").contains("Snooze") && help_of(&app_rt, "snooze").contains('H'),
        "snooze: {}",
        help_of(&app_rt, "snooze")
    );
    assert!(
        help_of(&app_rt, "reply-all").contains("Reply all") && help_of(&app_rt, "reply-all").contains('A'),
        "reply-all: {}",
        help_of(&app_rt, "reply-all")
    );
    assert!(
        help_of(&app_rt, "trash").contains("Delete") && help_of(&app_rt, "trash").contains('#'),
        "trash: {}",
        help_of(&app_rt, "trash")
    );
    assert!(help_of(&app_rt, "toggle-sidebar").contains("⌘\\"), "sidebar: {}", help_of(&app_rt, "toggle-sidebar"));
    assert!(help_of(&app_rt, "reading-mode").contains("⌘⇧R"), "reading-mode: {}", help_of(&app_rt, "reading-mode"));

    // Switch to Gmail preset: Snooze changes from H to B across toolbar tooltips, palette, and shortcuts sheet.
    app_rt.update(|s, _| s.set_keymap_preset(crate::keys::Preset::Gmail));
    app_rt.frame(1.0 / 60.0);
    let gmail_snooze = help_of(&app_rt, "snooze");
    assert!(gmail_snooze.contains("Snooze") && gmail_snooze.contains('B'), "gmail snooze: {gmail_snooze}");
    assert!(!gmail_snooze.ends_with(" H"), "gmail snooze should no longer show H: {gmail_snooze}");

    let pal_cmds = crate::palette::commands(&app_rt.state);
    let pal_snooze = pal_cmds.iter().find(|it| it.title == crate::keys::Command::Snooze.label()).expect("Snooze in palette");
    assert_eq!(pal_snooze.keys, "B");
    let pal_archive = pal_cmds.iter().find(|it| it.title == crate::keys::Command::Archive.label()).expect("Archive in palette");
    assert_eq!(pal_archive.keys, "E");
    let pal_delete = pal_cmds.iter().find(|it| it.title == crate::keys::Command::Delete.label()).expect("Delete in palette");
    assert_eq!(pal_delete.keys, "#");

    // Custom rebind updates tooltips live too.
    app_rt.update(|s, _| s.keymap.rebind(crate::keys::Command::Archive, crate::keys::Binding::plain('y')));
    app_rt.frame(1.0 / 60.0);
    let rebound_archive = help_of(&app_rt, "archive");
    assert!(rebound_archive.contains("Archive") && rebound_archive.contains('Y'), "rebound archive: {rebound_archive}");
}

#[test]
fn tooltip_hover_delay_skip_delay_placement_and_dismissal() {
    let mut app_rt = rt(crate::sample_inbox::inbox_unified);
    let center = |r: &Runtime<AppState>, key: &str| -> (f32, f32, [f32; 4]) {
        let rect = r.elements().into_iter().find(|e| e.key.as_deref() == Some(key)).unwrap_or_else(|| panic!("missing {key}")).rect;
        (rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5, rect)
    };

    // 1. Hovering Archive waits ~500 ms before showing, then anchors below the toolbar inside window bounds.
    let (ax, ay, ar) = center(&app_rt, "archive");
    app_rt.pointer_move(ax, ay);
    app_rt.frame(0.0);
    app_rt.frame(0.20);
    assert!(app_rt.help_tooltip().is_none(), "tooltip must wait ~500 ms on first hover");
    app_rt.frame(0.35);
    let (tip_txt, tip_rect) = app_rt.help_tooltip().expect("Archive tooltip open after 500 ms");
    assert!(tip_txt.contains("Archive") && tip_txt.contains('E'), "tip: {tip_txt}");
    assert!(tip_rect[1] >= ar[1] + ar[3], "toolbar tooltip placed below button: tip={tip_rect:?} btn={ar:?}");
    assert!(tip_rect[0] >= 0.0 && tip_rect[0] + tip_rect[2] <= 1440.0, "tooltip clamped inside window width: {tip_rect:?}");

    // 2. Moving to neighbouring Snooze opens immediately (warm skip-delay).
    let (sx, sy, _) = center(&app_rt, "snooze");
    app_rt.pointer_move(sx, sy);
    app_rt.frame(0.01);
    let (snz_txt, _) = app_rt.help_tooltip().expect("neighbour tooltip opens instantly while warm");
    assert!(snz_txt.contains("Snooze") && snz_txt.contains('H'), "snooze tip: {snz_txt}");

    // 3. Leaving toolbar for >1 s resets the warm skip-delay.
    app_rt.pointer_move(720.0, 450.0);
    app_rt.frame(0.05);
    assert!(app_rt.help_tooltip().is_none());
    app_rt.frame(1.10);
    let (tx, ty, _) = center(&app_rt, "trash");
    app_rt.pointer_move(tx, ty);
    app_rt.frame(0.05);
    assert!(app_rt.help_tooltip().is_none(), "skip-delay resets after 1 s off toolbar");
    app_rt.frame(0.50);
    let (del_txt, _) = app_rt.help_tooltip().expect("Delete tooltip opens after 500 ms cool wait");
    assert!(del_txt.contains("Delete") && del_txt.contains('#'), "delete tip: {del_txt}");

    // 4. Keyboard input hides the open tooltip.
    app_rt.key(KeyEvent { key: Key::Escape, mods: Mods::default() });
    app_rt.frame(0.01);
    assert!(app_rt.help_tooltip().is_none(), "keyboard input dismisses tooltip");
}

#[test]
fn route_bar_auth_and_disabled_controls_have_plain_tooltips() {
    let help_of = |r: &Runtime<AppState>, key: &str| -> Option<String> {
        r.elements().into_iter().find(|e| e.key.as_deref() == Some(key)).and_then(|e| e.help)
    };
    // SPF/DMARC failure explains the risk in plain language.
    let mut app_rt = rt(|s| {
        crate::sample_inbox::inbox_unified(s);
        s.reader.auth = Some(pm_core::AuthResults::from_verdicts(Some("fail"), Some("pass"), Some("fail")));
    });
    let auth_help = help_of(&app_rt, "auth-badge").expect("auth-badge tooltip");
    assert!(auth_help.contains("The sender's domain couldn't be verified. Be careful with links."), "auth fail tooltip: {auth_help}");
    assert!(auth_help.contains("SPF fail") && auth_help.contains("DMARC fail"), "auth breakdown: {auth_help}");

    // Empty folder disables reader toolbar buttons with "Select a message first".
    app_rt.update(|s, _| {
        s.items.clear();
        s.selected = None;
        s.inbox.bulk_selected.clear();
        s.folder = crate::state::Folder::Role(pm_core::MailboxRole::Drafts);
    });
    app_rt.frame(1.0 / 60.0);
    assert_eq!(help_of(&app_rt, "archive").as_deref(), Some("Select a message first"));
    assert_eq!(help_of(&app_rt, "reply").as_deref(), Some("Select a message first"));

    // Disabled Gmail provider card explains why it is disabled.
    let rt_add = rt(|s| {
        crate::sample::inbox(s);
        s.open_add_account();
    });
    let gmail_help =
        rt_add.elements().into_iter().find(|e| e.label.as_deref().is_some_and(|l| l.starts_with("Gmail"))).and_then(|e| e.help);
    assert_eq!(gmail_help.as_deref(), Some("Gmail support is coming soon"));
}

#[test]
fn tooltips_cover_r_thread_keys_x_unreachable_and_v_refresh() {
    let help_of = |r: &Runtime<AppState>, key: &str| -> String {
        r.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .and_then(|e| e.help)
            .unwrap_or_else(|| panic!("missing help on {key:?}"))
    };

    // 1. R: thread navigation and expand/collapse keys (n, p, o, ;) have live tooltips in reader,
    // toolbar, overflow menu, palette, and shortcuts sheet.
    let mut r_rt = rt(crate::sample::reading_long_thread_real);
    let first_id = r_rt.state.body.earlier.first().expect("earlier message").id.clone();
    let first_key = crate::reader_state::earlier_row_key(&first_id);
    let earlier_tip = help_of(&r_rt, &first_key);
    assert!(
        earlier_tip.contains("Expand message") && earlier_tip.contains('O') && earlier_tip.contains('N') && earlier_tip.contains('P'),
        "collapsed earlier row tooltip: {earlier_tip}"
    );
    let gap_tip = help_of(&r_rt, "collapse-gap");
    assert!(gap_tip.contains("Expand") && gap_tip.contains('O') && gap_tip.contains(';'), "collapse-gap tooltip: {gap_tip}");
    let open_tip = help_of(&r_rt, "reader-open-head");
    assert!(open_tip.contains('P') && open_tip.contains('N') && open_tip.contains(';'), "reader-open-head tooltip: {open_tip}");
    let ctx_tip = help_of(&r_rt, "tb-ctx-label");
    assert!(ctx_tip.contains(';') && ctx_tip.contains('N') && ctx_tip.contains('P'), "tb-ctx-label tooltip: {ctx_tip}");

    // Expanding the earlier row flips its tooltip to Collapse, and custom rebinds update live.
    r_rt.update(|s, _| {
        s.toggle_earlier_message(&first_id);
        s.reader.overflow_open = true;
    });
    r_rt.frame(1.0 / 60.0);
    let expanded_tip = help_of(&r_rt, &first_key);
    assert!(expanded_tip.contains("Collapse message") && expanded_tip.contains('O'), "expanded earlier row tooltip: {expanded_tip}");
    let ov_tip = help_of(&r_rt, "ov-expand-thread");
    assert!(ov_tip.contains(crate::keys::Command::ToggleExpandThread.label()) && ov_tip.contains(';'), "overflow expand tooltip: {ov_tip}");
    r_rt.update(|s, _| {
        s.keymap.rebind(crate::keys::Command::ToggleThreadMessage, crate::keys::Binding::plain('i'));
        s.keymap.rebind(crate::keys::Command::ToggleExpandThread, crate::keys::Binding::plain('\''));
    });
    r_rt.frame(1.0 / 60.0);
    assert!(help_of(&r_rt, &first_key).contains('I'), "rebound ToggleThreadMessage in earlier row: {}", help_of(&r_rt, &first_key));
    assert!(help_of(&r_rt, "collapse-gap").contains('\''), "rebound ToggleExpandThread in gap: {}", help_of(&r_rt, "collapse-gap"));
    let pal = crate::palette::commands(&r_rt.state);
    let pal_exp = pal.iter().find(|it| it.cmd == crate::palette::Cmd::ToggleExpandThread).expect("ToggleExpandThread in palette");
    assert_eq!(pal_exp.title, crate::keys::Command::ToggleExpandThread.label());
    assert_eq!(pal_exp.keys, "'");

    // Shortcuts sheet density binding matches keys.rs verbatim (Shift+V).
    let km_default = crate::keys::Keymap::default();
    let density_row = crate::ui::shortcuts::SECTIONS
        .iter()
        .flat_map(|(_, rows)| rows.iter())
        .find(|(title, _)| *title == crate::keys::Command::ToggleDensity.label())
        .expect("ToggleDensity row in shortcuts");
    assert_eq!(density_row.1, km_default.shortcut_string(crate::keys::Command::ToggleDensity));

    // 2. X: unreachable account rows carry unreachable tooltips across expanded sidebar,
    // collapsed rail (with preset-aware shortcut), list filter dots, banner, and Settings.
    let mut x_rt = rt(crate::system::scene_account_unreachable);
    let unreach_id = x_rt.state.sys.account_unreachable.keys().next().expect("unreachable account").clone();
    let sb_key = format!("f-acct-{unreach_id}");
    let sb_el = x_rt.elements().into_iter().find(|e| e.key.as_deref() == Some(sb_key.as_str())).expect("unreachable sidebar row");
    assert!(sb_el.label.as_deref().is_some_and(|l| l.contains("can't connect")), "sidebar label: {:?}", sb_el.label);
    let sb_tip = sb_el.help.as_deref().unwrap_or("");
    assert!(sb_tip.contains("Can't reach") && sb_tip.contains("retrying"), "sidebar unreachable tooltip: {sb_tip}");

    let dot_tip = help_of(&x_rt, &format!("filter-dot-{unreach_id}"));
    assert!(dot_tip.contains("Can't reach"), "filter dot unreachable tooltip: {dot_tip}");
    assert!(help_of(&x_rt, "unreachable-retry").contains("Retry connecting to"));
    assert_eq!(help_of(&x_rt, "unreachable-dismiss"), "Dismiss");

    // Collapsed rail keeps unreachable tooltip text and uses the keymap's JumpAccount shortcut.
    let unreach_idx = x_rt.state.accounts.iter().position(|a| a.id == unreach_id).expect("account index");
    x_rt.update(|s, _| {
        s.inbox.sidebar_collapsed = true;
        s.keymap.rebind(crate::keys::Command::JumpAccount((unreach_idx + 1) as u8), crate::keys::Binding::cmd_shift('9'));
    });
    x_rt.frame(1.0 / 60.0);
    let (rx, ry) = x_rt.find(&sb_key).expect("collapsed rail unreachable item");
    x_rt.pointer_move(rx, ry);
    x_rt.frame(1.0 / 60.0);
    let rh = x_rt.state.inbox.rail_hover.as_ref().expect("rail hover active");
    assert!(rh.provider.as_deref().is_some_and(|p| p.contains("Can't reach")), "rail hover unreachable text: {:?}", rh.provider);
    assert_eq!(rh.shortcut.as_deref(), Some("⌘⇧9"), "rail hover uses active JumpAccount keybinding");

    // Settings -> Account Detail also carries the unreachable tooltip.
    x_rt.update(|s, _| {
        s.open_settings(crate::settings::Section::AccountDetail);
        if let Some(st) = &mut s.settings {
            st.detail_account = Some(unreach_id.clone());
        }
    });
    x_rt.frame(1.0 / 60.0);
    assert!(help_of(&x_rt, "detail-unreachable-status").contains("Can't reach"));

    // 3. V: Refresh button has tooltips idle and while refreshing, and palette keeps Refresh command.
    let v_idle = rt(|s| crate::sample::settings(s, crate::settings::Section::Account));
    assert_eq!(help_of(&v_idle, "account-plan-refresh"), "Check your plan now");
    let v_plan = rt(|s| crate::sample::settings(s, crate::settings::Section::Plan));
    assert_eq!(help_of(&v_plan, "plan-page-refresh"), "Check your plan now");
    let v_spin = rt(|s| {
        crate::sample::settings(s, crate::settings::Section::Account);
        s.plan_refresh.set_refreshing_for_scene();
    });
    assert_eq!(help_of(&v_spin, "account-plan-refresh"), "Checking your plan…");
    let v_pal = crate::palette::commands(&v_idle.state);
    assert!(v_pal.iter().any(|it| it.title == "Refresh account & plan" && it.cmd == crate::palette::Cmd::RefreshPlan));
}

// ───────────────────────────── Package U: silent background sync ─────────────────────────────

fn all_texts(rt: &Runtime<AppState>) -> Vec<String> {
    rt.elements().into_iter().filter_map(|e| e.text).collect()
}

#[test]
fn u_background_delta_cycle_is_invisible_across_inbox_settings_and_menubar() {
    use crate::state::SyncReason;

    let mut rt = rt(|s| {
        crate::sample::inbox(s);
        s.sys.last_sync_ago_secs = Some(120);
        // Simulate an incomplete background backfill after initial sync already completed.
        s.coverage = pm_store::Coverage { stored: 1240, server: Some(3812), complete: false };
    });
    settle(&mut rt);

    // Start a routine background delta poll on every account.
    let ids: Vec<_> = rt.state.accounts.iter().map(|a| a.id.clone()).collect();
    for id in &ids {
        rt.state.start_sync(id, SyncReason::Background);
    }
    rt.invalidate();
    rt.frame(1.0 / 60.0);

    // Raw state tracks the running sync, but nothing is shown in the UI.
    assert_eq!(rt.state.syncing_accounts.len(), ids.len());
    assert!(!rt.state.sync_visible());
    assert!(rt.find("coverage").is_none(), "background poll must not render sweep or coverage bar");
    assert!(rt.find("coverage-fill").is_none());
    let cov_slot_h = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("list-coverage")).map(|e| e.rect[3]).unwrap_or(-1.0);
    assert_eq!(cov_slot_h, 0.0, "list-coverage slot must collapse to 0 pt during background poll");
    assert!(rt.find("status-dot-sync").is_none(), "background poll must not start SYNC_GLOW");
    assert!(rt.find("status-dot").is_some(), "status bar keeps static synced dot");
    assert!(rt.find("check-all-drawer").is_none());
    assert!(rt.find("skeleton").is_none());
    let texts = all_texts(&rt);
    assert!(!texts.iter().any(|t| t.to_ascii_lowercase().contains("syncing")), "no syncing text during background poll: {texts:?}");
    assert!(texts.iter().any(|t| t.contains("synced 2m ago")), "status bar stays 'synced 2m ago': {texts:?}");

    // Empty folder (e.g. Starred) and Inbox Zero must not flash skeletons or first-sync panel.
    rt.state.folder = crate::state::Folder::Starred;
    rt.state.items.clear();
    rt.invalidate();
    rt.frame(1.0 / 60.0);
    assert!(rt.find("skeleton").is_none(), "empty folder must not flash skeleton during background poll");
    assert!(rt.find("sync-panel").is_none());

    rt.state.folder = crate::state::Folder::AllInboxes;
    rt.invalidate();
    rt.frame(1.0 / 60.0);
    assert!(crate::onboarding::zero_visible(&rt.state), "Inbox Zero stays visible during background poll");
    assert!(!crate::onboarding::sync_panel_visible(&rt.state));

    // Settings -> Accounts rows must not show "Syncing…" during a background poll.
    let mut srt = self::rt(|s| {
        crate::sample::settings(s, crate::settings::Section::Accounts);
        for a in s.accounts.clone() {
            s.start_sync(&a.id, SyncReason::Background);
        }
    });
    settle(&mut srt);
    let set_texts = all_texts(&srt);
    assert!(
        !set_texts.iter().any(|t| t.contains("Syncing…")),
        "settings accounts must not show Syncing… during background sync: {set_texts:?}"
    );

    // Menu bar extra popover follows the same rule (non-sample mode).
    let mut ms = AppState::new();
    crate::sample::inbox(&mut ms);
    ms.sample = false;
    ms.sys.last_sync_ago_secs = Some(120);
    for a in ms.accounts.clone() {
        ms.start_sync(&a.id, SyncReason::Background);
    }
    let mut mrt = new_runtime(ms, crate::ui::menubar::window_view, (320.0, 420.0), Env { system_dark: true, scale: 2.0 });
    mrt.frame(0.0);
    let mb_texts = all_texts(&mrt);
    assert!(
        !mb_texts.iter().any(|t| t.to_ascii_lowercase().contains("syncing")),
        "menu bar popover must stay quiet during background poll: {mb_texts:?}"
    );
    assert!(mb_texts.iter().any(|t| t == "synced 2m ago"), "menu bar shows relative last sync: {mb_texts:?}");

    // Completing the background poll quietly updates last_sync without any visual flash.
    for id in &ids {
        rt.state.finish_sync(id, SyncReason::Background);
    }
    rt.state.last_sync = Some(std::time::SystemTime::now());
    rt.state.sys.last_sync_ago_secs = None;
    rt.state.items = rt.state.sample_items.clone();
    rt.invalidate();
    rt.frame(1.0 / 60.0);
    let after = all_texts(&rt);
    assert!(after.iter().any(|t| t.contains("synced just now")), "status bar updates quietly to synced just now: {after:?}");
}

#[test]
fn u_cmd_r_shows_progress_only_after_two_seconds_and_synced_just_now_when_done() {
    // Part 1: Fast ⌘R (< 2 s) never flashes progress UI and lands on "synced just now".
    let mut rt = rt(|s| {
        crate::sample::inbox(s);
        s.sys.last_sync_ago_secs = Some(300);
    });
    settle(&mut rt);

    rt.key(cmd('r'));
    rt.frame(0.05);
    assert!(!rt.state.syncing_accounts.is_empty(), "raw syncing_accounts tracks running check-all");
    assert!(!rt.state.sync_visible(), "must not show progress before 2 s");
    assert!(rt.find("check-all-drawer").is_none());
    assert!(rt.find("coverage").is_none());
    assert!(rt.find("status-dot-sync").is_none());
    assert!(all_texts(&rt).iter().any(|t| t.contains("synced 5m ago")));

    // A second ⌘R inside the 2 s window is ignored (raw syncing state guards it) and does not reset the timer.
    let started_before = rt.state.sys.sync_user_started_at;
    rt.frame(0.5);
    rt.key(cmd('r'));
    rt.frame(0.05);
    assert_eq!(rt.state.sys.sync_user_started_at, started_before, "duplicate ⌘R must not reset timer");
    assert!(rt.find("check-all-drawer").is_none());

    // Complete all accounts before 2 s elapse -> status bar reads "synced just now".
    let ids: Vec<_> = rt.state.accounts.iter().map(|a| a.id.clone()).collect();
    for id in &ids {
        rt.state.finish_check_all_account(id);
    }
    rt.invalidate();
    rt.frame(1.0 / 60.0);
    assert!(rt.state.syncing_accounts.is_empty());
    assert!(rt.find("check-all-drawer").is_none());
    assert!(all_texts(&rt).iter().any(|t| t.contains("synced just now")));

    // Part 2: Slow ⌘R (>= 2 s) reveals progress only after 2 s, then clears to "synced just now".
    rt.state.sys.last_sync_ago_secs = Some(300);
    rt.invalidate();
    rt.frame(1.0 / 60.0);

    rt.key(cmd('r'));
    rt.frame(0.05);
    rt.frame(1.0);
    assert!(!rt.state.sync_visible(), "still hidden at ~1.0 s");
    assert!(rt.find("check-all-drawer").is_none());
    assert!(rt.find("status-dot-sync").is_none());

    rt.frame(0.9);
    assert!(!rt.state.sync_visible(), "still hidden at ~1.9 s");
    assert!(rt.find("check-all-drawer").is_none());

    // Cross the 2.0 s mark -> check-all drawer and status bar progress appear.
    rt.frame(0.2);
    rt.frame(1.0 / 60.0);
    assert!(rt.state.sync_visible(), "visible after 2 s");
    assert!(rt.find("check-all-drawer").is_some(), "check-all drawer appears after 2 s");
    assert!(rt.find("status-dot-sync").is_some(), "SYNC_GLOW starts once visible");
    let checking_texts = all_texts(&rt);
    assert!(
        checking_texts.iter().any(|t| t.contains("checking ") && t.contains("accounts")),
        "status bar reports checking accounts: {checking_texts:?}"
    );

    // Finish all accounts -> drawer collapses, SYNC_GLOW stops, "synced just now" appears.
    for id in &ids {
        rt.state.finish_check_all_account(id);
    }
    rt.invalidate();
    rt.frame(1.0 / 60.0);
    assert!(!rt.state.sync_visible());
    assert!(rt.find("check-all-drawer").is_none());
    assert!(rt.find("status-dot-sync").is_none());
    let done_texts = all_texts(&rt);
    assert!(done_texts.iter().any(|t| t.contains("synced just now")), "status bar shows synced just now: {done_texts:?}");
}

#[test]
fn u_initial_sync_and_backfill_still_show_panel_and_coverage() {
    use crate::state::SyncReason;

    // 1. Newly added account with empty inbox: first-sync panel shows immediately (no 2 s delay).
    let rt_init = rt(|s| {
        crate::sample::inbox(s);
        s.items.clear();
        s.selected = None;
        s.body = crate::state::Body::default();
        s.last_sync = None;
        if let Some(a) = s.accounts.first().cloned() {
            s.start_sync(&a.id, SyncReason::Initial);
        }
    });
    assert!(rt_init.state.sync_visible());
    assert!(crate::onboarding::sync_panel_visible(&rt_init.state));
    assert!(rt_init.find("sync-panel").is_some());
    assert!(rt_init.find("status-dot-sync").is_some());

    // 2. Initial backfill of a newly added mailbox shows coverage bar + real progress + Pause button.
    let mut rt_bf = rt(|s| {
        crate::sample::inbox(s);
        s.coverage = pm_store::Coverage { stored: 1240, server: Some(3812), complete: false };
        s.onboarding.eta_minutes = Some(2);
        if let Some(a) = s.accounts.first().cloned() {
            s.start_sync(&a.id, SyncReason::Backfill);
        }
    });
    assert!(rt_bf.state.sync_visible());
    assert!(rt_bf.state.backfill_visible());
    assert!(rt_bf.find("coverage").is_some(), "initial backfill shows coverage bar");
    assert!(rt_bf.find("coverage-fill").is_some());
    assert!(rt_bf.find("status-pause-backfill").is_some());
    assert!(rt_bf.find("status-dot-sync").is_some());
    let bf_texts = all_texts(&rt_bf);
    assert!(bf_texts.iter().any(|t| t.contains("1,240 of 3,812 on this Mac")), "status bar reports real backfill progress: {bf_texts:?}");

    // Finishing initial backfill clears coverage bar and stops SYNC_GLOW.
    let id = rt_bf.state.accounts[0].id.clone();
    rt_bf.state.finish_sync(&id, SyncReason::Backfill);
    rt_bf.invalidate();
    rt_bf.frame(1.0 / 60.0);
    assert!(!rt_bf.state.sync_visible());
    assert!(rt_bf.find("coverage").is_none());
    assert!(rt_bf.find("status-dot-sync").is_none());

    // 3. Single-account user sync past 2 s reveals the indeterminate sweep bar and "syncing…".
    let mut rt_user = self::rt(crate::sample::inbox);
    settle(&mut rt_user);
    let first_id = rt_user.state.accounts[0].id.clone();
    rt_user.state.start_sync(&first_id, SyncReason::User);
    rt_user.invalidate();
    rt_user.frame(1.0 / 60.0);
    rt_user.frame(1.0);
    assert!(rt_user.find("coverage").is_none(), "single-account user sync stays hidden before 2 s");
    rt_user.frame(1.1);
    rt_user.frame(1.0 / 60.0);
    assert!(rt_user.find("coverage").is_some(), "single-account user sync reveals sweep after 2 s");
    assert!(rt_user.find("status-dot-sync").is_some());
    assert!(all_texts(&rt_user).iter().any(|t| t == "syncing…"));
}

#[test]
fn u_errors_still_show_during_invisible_background_sync() {
    use crate::state::SyncReason;

    // Auth-expired banner + status text stay visible even while another account polls in background.
    let rt_auth = rt(|s| {
        crate::system::scene_states_04(s);
        if let Some(a) = s.accounts.first().cloned() {
            s.start_sync(&a.id, SyncReason::Background);
        }
    });
    assert!(rt_auth.find("auth-expired-banner").is_some());
    let texts = all_texts(&rt_auth);
    assert!(texts.iter().any(|t| t.contains("needs sign-in")), "auth status text preserved: {texts:?}");

    // Generic sync error stays visible even if a background retry kicks off for the same account.
    let rt_err = rt(|s| {
        crate::sample::inbox(s);
        let id = s.accounts[0].id.clone();
        s.sync_error(&id, "connection timed out".into());
        s.start_sync(&id, SyncReason::Background);
    });
    let err_texts = all_texts(&rt_err);
    assert!(
        err_texts.iter().any(|t| t.contains("connection timed out")),
        "sync error remains visible during background retry: {err_texts:?}"
    );
    assert!(rt_err.find("status-dot-sync").is_none());

    // Offline banner/status stays visible.
    let rt_off = rt(crate::system::scene_states_03);
    let off_texts = all_texts(&rt_off);
    assert!(off_texts.iter().any(|t| t.contains("offline")), "offline status preserved: {off_texts:?}");
}

#[test]
fn u_minute_of_background_polls_requests_zero_idle_animation_frames() {
    use crate::state::SyncReason;

    let mut rt = rt(|s| {
        crate::sample::inbox(s);
        s.clock_now = Some(crate::sample::now());
        s.sys.last_sync_ago_secs = Some(60);
    });
    settle(&mut rt);

    // Baseline idle: zero animation frames and no scheduled wake timer.
    assert!(!rt.frame(1.0 / 60.0), "settled inbox must not animate at idle");
    assert!(!rt.animating);
    assert!(rt.ambient.is_none());
    assert!(rt.wake_deadline().is_none());

    let ids: Vec<_> = rt.state.accounts.iter().map(|a| a.id.clone()).collect();
    let mut animation_frames_requested = 0usize;
    let fixed_sync_time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(crate::sample::now() as u64);

    // Simulate 60 seconds with periodic background delta polls (every 10 s, running for 1 s each).
    for sec in 0..60usize {
        if sec % 10 == 0 {
            for id in &ids {
                rt.state.start_sync(id, SyncReason::Background);
            }
            rt.invalidate();
        } else if sec % 10 == 1 {
            for id in &ids {
                rt.state.finish_sync(id, SyncReason::Background);
            }
            rt.state.last_sync = Some(fixed_sync_time);
            rt.state.sys.last_sync_ago_secs = Some(0);
            rt.invalidate();
        }
        let animating = rt.frame(1.0);
        if animating || rt.animating || rt.ambient.is_some() {
            animation_frames_requested += 1;
        }
        assert!(rt.wake_deadline().is_none(), "no idle wake timer at t={sec}s");
        assert!(rt.find("coverage").is_none(), "no sweep bar at t={sec}s");
        assert!(rt.find("status-dot-sync").is_none(), "no SYNC_GLOW at t={sec}s");
    }

    assert_eq!(animation_frames_requested, 0, "expected 0 animation frames over 60 s of background polls");
}

#[test]
fn u_overlapping_background_and_user_sync_and_settings_visibility() {
    use crate::state::SyncReason;

    // 1. Background poll in flight when user presses ⌘R: background finishing must not clear User sync.
    let mut rt = self::rt(crate::sample::inbox);
    settle(&mut rt);
    let ids: Vec<_> = rt.state.accounts.iter().map(|a| a.id.clone()).collect();
    rt.state.start_sync(&ids[0], SyncReason::Background);
    assert!(!rt.state.sync_visible());

    rt.key(cmd('r'));
    rt.frame(1.0 / 60.0);
    // Background finishes early while User check is still running.
    rt.state.finish_sync(&ids[0], SyncReason::Background);
    assert!(rt.state.syncing_accounts.contains(&ids[0]), "raw syncing_accounts keeps account while User runs");
    assert!(!rt.state.sync_visible(), "still below 2 s threshold");

    rt.frame(2.05);
    rt.frame(1.0 / 60.0);
    assert!(rt.state.sync_visible(), "User check still reveals after 2 s even though Background ended");
    assert!(rt.find("check-all-drawer").is_some());

    // Conversely, if a Background poll overlaps when User finishes, UI clears immediately while raw state remains.
    rt.state.start_sync(&ids[0], SyncReason::Background);
    for id in &ids {
        rt.state.finish_check_all_account(id);
    }
    rt.invalidate();
    rt.frame(1.0 / 60.0);
    assert!(rt.state.syncing_accounts.contains(&ids[0]), "Background poll still tracked in raw syncing_accounts");
    assert!(!rt.state.sync_visible(), "UI hides sync immediately when User check finishes");
    assert!(rt.find("check-all-drawer").is_none());
    assert!(rt.find("status-dot-sync").is_none());

    // 2. Settings -> Accounts shows "Syncing…" for Initial or revealed User sync, never Background.
    let mut srt = self::rt(|s| {
        crate::sample::settings(s, crate::settings::Section::Accounts);
        let a0 = s.accounts[0].id.clone();
        let a1 = s.accounts[1].id.clone();
        s.start_sync(&a0, SyncReason::Initial);
        s.start_sync(&a1, SyncReason::Background);
    });
    settle(&mut srt);
    let syncing_labels = all_texts(&srt).into_iter().filter(|t| t == "Syncing…").count();
    assert_eq!(syncing_labels, 1, "only the Initial-syncing account shows Syncing… in Settings");

    // 3. Menu bar popover shows "syncing…" when User sync crosses 2 s and "sync paused" on error.
    let mut ms = AppState::new();
    crate::sample::inbox(&mut ms);
    ms.sample = false;
    let first = ms.accounts[0].id.clone();
    ms.start_sync(&first, SyncReason::User);
    ms.sys.sync_user_visible = true;
    let mut mrt = new_runtime(ms, crate::ui::menubar::window_view, (320.0, 420.0), Env { system_dark: true, scale: 2.0 });
    mrt.frame(0.0);
    assert!(all_texts(&mrt).iter().any(|t| t == "syncing…"), "menu bar shows syncing… when sync_visible()");
    mrt.state.sync_error(&first, "auth expired".into());
    mrt.invalidate();
    mrt.frame(0.0);
    assert!(all_texts(&mrt).iter().any(|t| t == "sync paused"), "menu bar shows sync paused on error");
}

#[test]
fn u_x_integration_account_detail_precedence_and_overlap_self_heal() {
    use crate::state::SyncReason;

    // 1. Overlapping Background success self-heals offline and clears unreachable without
    //    dropping a concurrent User check-all sync.
    let mut rt = self::rt(crate::sample::inbox);
    settle(&mut rt);
    let acct0 = rt.state.accounts[0].clone();
    rt.state.start_sync(&acct0.id, SyncReason::Background);
    rt.key(cmd('r'));
    rt.frame(1.0 / 60.0);
    rt.state.record_sync_error_with_retry(&acct0, &pm_sync::Error::Timeout("imap.northwind.example".into()), Some(30));
    // Re-start both Background and User after error to test concurrent completion.
    rt.state.start_sync(&acct0.id, SyncReason::Background);
    rt.state.start_sync(&acct0.id, SyncReason::User);
    assert!(!rt.state.apply_reachability(false));
    assert!(!rt.state.sys.network_online);

    // Background pass completes: finishes Background reason and calls record_sync_success.
    rt.state.finish_sync(&acct0.id, SyncReason::Background);
    let healed = rt.state.record_sync_success(&acct0.id);
    assert!(healed, "background sync success must self-heal stale offline state");
    assert!(rt.state.sys.network_online);
    assert!(rt.state.sys.unreachable_for(&acct0.id).is_none());
    assert!(rt.state.syncing_accounts.contains(&acct0.id), "concurrent User sync stays tracked");
    assert!(rt.state.has_user_sync(), "concurrent User sync is not cleared by Background completion");

    // 2. Settings -> Account detail status precedence:
    //    auth issue -> TLS issue -> Can't reach {host} -> visible Syncing… -> idle.
    let mut drt = self::rt(|s| {
        crate::sample::settings(s, crate::settings::Section::AccountDetail);
        s.sample = false;
        s.sys.last_sync_ago_secs = Some(120);
    });
    settle(&mut drt);
    let id = drt.state.settings.as_ref().and_then(|st| st.detail_account.clone()).unwrap_or_else(|| drt.state.accounts[0].id.clone());
    let acct = drt.state.account(&id).cloned().unwrap();

    // Idle with Background sync running stays quiet ("Synced 2m ago").
    drt.state.start_sync(&id, SyncReason::Background);
    drt.invalidate();
    drt.frame(1.0 / 60.0);
    let t_bg = all_texts(&drt);
    assert!(!t_bg.iter().any(|t| t == "Syncing…"), "background sync must stay hidden on account detail: {t_bg:?}");
    assert!(t_bg.iter().any(|t| t == "Synced 2m ago"), "idle label shown during background sync: {t_bg:?}");

    // Visible User sync shows "Syncing…".
    drt.state.start_sync(&id, SyncReason::User);
    drt.state.sys.sync_user_visible = true;
    drt.invalidate();
    drt.frame(1.0 / 60.0);
    assert!(all_texts(&drt).iter().any(|t| t == "Syncing…"));

    // Unreachable overrides visible sync ("Can't reach {host}").
    drt.state.sys.account_unreachable.insert(
        id.clone(),
        crate::system::UnreachableInfo {
            since: 1000,
            attempts: 1,
            last_error: "timeout".into(),
            host: "imap.northwind.example".into(),
            retry_at: Some(1030),
            dismissed: false,
        },
    );
    drt.invalidate();
    drt.frame(1.0 / 60.0);
    assert!(all_texts(&drt).iter().any(|t| t == "Can't reach imap.northwind.example"));

    // TLS issue overrides unreachable.
    drt.state.sys.tls_issues.push(crate::system::TlsIssue {
        account: id.clone(),
        host: "imap.northwind.example".into(),
        port: 993,
        presented_sha256: "AA:BB".into(),
        pinned_sha256: Some("CC:DD".into()),
        self_signed: false,
        cert_summary: "certificate changed".into(),
        detail: "mismatch".into(),
    });
    drt.invalidate();
    drt.frame(1.0 / 60.0);
    assert!(all_texts(&drt).iter().any(|t| t == "Certificate changed on imap.northwind.example"));

    // Auth issue overrides TLS issue.
    drt.state.sys.auth_expired.push(crate::system::AuthIssue {
        account: id.clone(),
        provider_name: "IMAP".into(),
        email: acct.email.clone(),
        provider: acct.provider,
        color: acct.color,
        since: 1000,
        detail: "rejected".into(),
        dismissed: false,
    });
    drt.invalidate();
    drt.frame(1.0 / 60.0);
    assert!(all_texts(&drt).iter().any(|t| t == "Re-authentication required"));
}

// ───────────────────────────── Package T: Standard multi-select tests ─────────────────────────────

fn press_mods(rt: &mut Runtime<AppState>, key: Key, mods: Mods) {
    rt.key(KeyEvent { key, mods });
    rt.frame(1.0 / 60.0);
}

fn click_with_mods(rt: &mut Runtime<AppState>, key: &str, mods: Mods) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no element {key}"));
    rt.physical_input(rune::PhysicalInput::Modifiers(mods));
    rt.frame(1.0 / 60.0);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    for _ in 0..3 {
        rt.frame(1.0 / 60.0);
    }
    rt.physical_input(rune::PhysicalInput::Modifiers(Mods::default()));
    rt.frame(1.0 / 60.0);
}

#[test]
fn cmd_a_selects_all_visible_rows_and_respects_filters() {
    let mut rt = rt(crate::sample::inbox);
    let total = rt.state.visible().len();
    assert!(total >= 5);
    assert!(!rt.state.has_bulk_selection());

    // ⌘A selects all visible messages, showing checkboxes, floating bulk bar, and reader summary.
    press_mods(&mut rt, Key::Command('a'), Mods { cmd: true, ..Mods::default() });
    assert_eq!(rt.state.bulk_count(), total);
    assert!(rt.find("bulk-dock").is_some());
    assert!(rt.find("bulk-cta-clear").is_some());
    assert!(!crate::reader_state::reader_webview_should_show(&rt.state));

    // Esc clears selection; applying the Unread filter then pressing ⌘A selects only visible unread rows.
    press(&mut rt, Key::Escape);
    assert!(!rt.state.has_bulk_selection());
    click(&mut rt, "chip-unread");
    let unread_n = rt.state.visible().len();
    assert!(unread_n > 0 && unread_n < total);
    press_mods(&mut rt, Key::Command('a'), Mods { cmd: true, ..Mods::default() });
    assert_eq!(rt.state.bulk_count(), unread_n);

    // Search results (when focus is on the result list, not the search input): ⌘A selects all search hits.
    press(&mut rt, Key::Escape);
    key(&mut rt, "/");
    for ch in "lakeside".chars() {
        press(&mut rt, Key::Text(ch.to_string()));
    }
    rt.frame(1.0 / 60.0);
    press(&mut rt, Key::Enter);
    let hits = rt.state.items.len();
    assert!(hits >= 1);
    press_mods(&mut rt, Key::Command('a'), Mods { cmd: true, ..Mods::default() });
    assert_eq!(rt.state.bulk_count(), hits);
    assert!(rt.find("bulk-dock").is_some());
    assert!(rt.find("bulk-cta-clear").is_some());
    // First Esc clears the bulk selection while staying on search results.
    press(&mut rt, Key::Escape);
    assert!(!rt.state.has_bulk_selection());
    assert!(rt.state.searching());
}

#[test]
fn cmd_a_in_search_compose_and_palette_selects_text_not_rows() {
    // 1. Search field focused: ⌘A selects text inside the search field, not inbox rows.
    let mut r = rt(crate::sample::inbox);
    key(&mut r, "/");
    for ch in "export".chars() {
        press(&mut r, Key::Text(ch.to_string()));
    }
    r.frame(1.0 / 60.0);
    assert_eq!(r.state.search.text, "export");
    press_mods(&mut r, Key::Command('a'), Mods { cmd: true, ..Mods::default() });
    assert!(!r.state.has_bulk_selection(), "⌘A in focused search input must not select rows");
    assert_eq!(r.state.search.selected(), "export", "⌘A in focused search input must select all text");

    // 2. Command palette focused: ⌘A selects palette text, not inbox rows.
    let mut r = rt(crate::sample::inbox);
    press_mods(&mut r, Key::Command('k'), Mods { cmd: true, ..Mods::default() });
    for ch in "archive".chars() {
        press(&mut r, Key::Text(ch.to_string()));
    }
    press_mods(&mut r, Key::Command('a'), Mods { cmd: true, ..Mods::default() });
    assert!(!r.state.has_bulk_selection(), "⌘A in command palette must not select rows");
    assert_eq!(r.state.palette.as_ref().unwrap().input.selected(), "archive");

    // 3. Compose focused: ⌘A selects compose field text, not inbox rows.
    let mut r = rt(crate::sample::inbox);
    key(&mut r, "c");
    click(&mut r, "compose-subject");
    for ch in "Quarterly review".chars() {
        press(&mut r, Key::Text(ch.to_string()));
    }
    press_mods(&mut r, Key::Command('a'), Mods { cmd: true, ..Mods::default() });
    assert!(!r.state.has_bulk_selection(), "⌘A in compose must not select rows");
    assert_eq!(r.state.compose.as_ref().unwrap().subject.selected(), "Quarterly review");
}

#[test]
fn shift_arrows_and_shift_jk_extend_and_shrink_and_plain_arrows_clear() {
    let mut rt = rt(crate::sample::inbox);
    assert_eq!(rt.state.selected, Some(0));

    // Shift+↓ extends from anchor 0 -> {0,1} -> {0,1,2}.
    let shift = Mods { shift: true, ..Mods::default() };
    press_mods(&mut rt, Key::Down, shift);
    assert_eq!(rt.state.bulk_count(), 2);
    assert!(rt.state.inbox.is_checked(&rt.state.items[0].meta.id));
    assert!(rt.state.inbox.is_checked(&rt.state.items[1].meta.id));
    assert!(!rt.state.inbox.is_checked(&rt.state.items[2].meta.id));

    press_mods(&mut rt, Key::Down, shift);
    assert_eq!(rt.state.bulk_count(), 3);
    assert!(rt.state.inbox.is_checked(&rt.state.items[2].meta.id));

    // Shift+↑ shrinks back toward anchor -> {0,1}.
    press_mods(&mut rt, Key::Up, shift);
    assert_eq!(rt.state.bulk_count(), 2);
    assert!(!rt.state.inbox.is_checked(&rt.state.items[2].meta.id));

    // Shift+J extends again -> {0,1,2}, Shift+K shrinks -> {0,1}.
    press_mods(&mut rt, Key::Text("J".into()), shift);
    assert_eq!(rt.state.bulk_count(), 3);
    press_mods(&mut rt, Key::Text("K".into()), shift);
    assert_eq!(rt.state.bulk_count(), 2);
    assert_eq!(rt.state.selected, Some(1));

    // Plain ↓ clears selection and moves focus to row 2.
    press(&mut rt, Key::Down);
    assert!(!rt.state.has_bulk_selection());
    assert!(!rt.state.inbox.bulk_mode);
    assert_eq!(rt.state.selected, Some(2));

    // Same for plain k after Shift+J.
    press_mods(&mut rt, Key::Text("J".into()), shift);
    assert_eq!(rt.state.bulk_count(), 2);
    key(&mut rt, "k");
    assert!(!rt.state.has_bulk_selection());
    assert_eq!(rt.state.selected, Some(2));
}

#[test]
fn cmd_click_toggles_rows_and_shift_click_selects_range() {
    let mut rt = rt(crate::sample::inbox);
    assert_eq!(rt.state.selected, Some(0));
    let id0 = rt.state.items[0].meta.id.clone();
    let id2 = rt.state.items[2].meta.id.clone();
    let id3 = rt.state.items[3].meta.id.clone();
    let cmd = Mods { cmd: true, ..Mods::default() };
    let shift = Mods { shift: true, ..Mods::default() };

    // ⌘-click row 2 while row 0 is focused selects {0, 2} (Mail.app behavior).
    click_with_mods(&mut rt, &id2.to_string(), cmd);
    assert_eq!(rt.state.bulk_count(), 2);
    assert!(rt.state.inbox.is_checked(&id0));
    assert!(rt.state.inbox.is_checked(&id2));

    // ⌘-click row 3 adds row 3 -> {0, 2, 3}.
    click_with_mods(&mut rt, &id3.to_string(), cmd);
    assert_eq!(rt.state.bulk_count(), 3);
    assert!(rt.state.inbox.is_checked(&id3));

    // ⌘-click row 2 again toggles row 2 OFF -> {0, 3}.
    click_with_mods(&mut rt, &id2.to_string(), cmd);
    assert_eq!(rt.state.bulk_count(), 2);
    assert!(!rt.state.inbox.is_checked(&id2));
    assert!(rt.state.inbox.is_checked(&id0));
    assert!(rt.state.inbox.is_checked(&id3));

    // Plain click on row 0 clears multi-selection and opens row 0.
    click(&mut rt, &id0.to_string());
    assert!(!rt.state.has_bulk_selection());
    assert_eq!(rt.state.selected, Some(0));

    // Shift-click row 3 selects contiguous range 0..=3 (4 rows).
    click_with_mods(&mut rt, &id3.to_string(), shift);
    assert_eq!(rt.state.bulk_count(), 4);
    assert!(rt.state.inbox.is_checked(&id0));
    assert!(rt.state.inbox.is_checked(&id2));
    assert!(rt.state.inbox.is_checked(&id3));
}

#[test]
fn esc_and_cmd_shift_a_clear_selection() {
    let mut rt = rt(crate::sample::inbox);
    let total = rt.state.items.len();

    // ⌘A then Esc clears selection.
    press_mods(&mut rt, Key::Command('a'), Mods { cmd: true, ..Mods::default() });
    assert_eq!(rt.state.bulk_count(), total);
    press(&mut rt, Key::Escape);
    assert!(!rt.state.has_bulk_selection());
    assert!(!rt.state.inbox.bulk_mode);

    // ⌘A then ⌘⇧A clears selection.
    press_mods(&mut rt, Key::Command('a'), Mods { cmd: true, ..Mods::default() });
    assert_eq!(rt.state.bulk_count(), total);
    press_mods(&mut rt, Key::Command('a'), Mods { cmd: true, shift: true, ..Mods::default() });
    assert!(!rt.state.has_bulk_selection());
    assert!(!rt.state.inbox.bulk_mode);
}

#[test]
fn archive_five_selected_shows_single_toast_and_cmd_z_restores_all_five() {
    let mut rt = rt(crate::sample::inbox);
    let initial = rt.state.items.len();
    assert!(initial >= 5);
    let first_five: Vec<pm_core::MessageId> = rt.state.items[..5].iter().map(|it| it.meta.id.clone()).collect();

    // Select 5 rows via Shift+↓ four times from row 0.
    let shift = Mods { shift: true, ..Mods::default() };
    for _ in 0..4 {
        press_mods(&mut rt, Key::Down, shift);
    }
    assert_eq!(rt.state.bulk_count(), 5);

    // Press E to archive all 5 with a single undo toast.
    key(&mut rt, "e");
    assert_eq!(rt.state.items.len(), initial - 5);
    assert!(!rt.state.has_bulk_selection());
    let toast = rt.state.fx.toast.as_ref().expect("single undo toast shown after bulk archive");
    assert_eq!(toast.text, "Archived 5 threads");
    assert!(rt.find("toast-undo").is_some());

    // ⌘Z undoes the whole batch and restores all 5 messages in order.
    press_mods(&mut rt, Key::Command('z'), Mods { cmd: true, ..Mods::default() });
    assert_eq!(rt.state.items.len(), initial);
    let restored_five: Vec<pm_core::MessageId> = rt.state.items[..5].iter().map(|it| it.meta.id.clone()).collect();
    assert_eq!(restored_five, first_five);
}

#[test]
fn bulk_triage_star_read_delete_snooze_and_select_all_in_folder() {
    let mut r = rt(crate::sample_inbox::inbox_select_all);
    // Scene starts with 37 visible selected and 142 in folder.
    assert_eq!(r.state.bulk_count(), 37);
    assert!(r.find("bulk-select-all-folder").is_some());

    // Clicking "Select all 142 in this folder" expands query selection without materialising 142 IDs.
    click(&mut r, "bulk-select-all-folder");
    assert_eq!(r.state.bulk_count(), 142);
    assert!(r.state.inbox.entire_folder_selected());
    assert!(r.state.inbox.bulk_selected.is_empty());

    // Test S (star), U (read/unread), # (delete), H (snooze), V (move) on 3 selected rows.
    let mut r = rt(crate::sample::inbox);
    let shift = Mods { shift: true, ..Mods::default() };
    press_mods(&mut r, Key::Down, shift);
    press_mods(&mut r, Key::Down, shift);
    assert_eq!(r.state.bulk_count(), 3);

    // S stars all 3 with single toast and ⌘Z unstars all 3.
    key(&mut r, "s");
    assert!(r.state.items[..3].iter().all(|it| it.meta.flags.flagged));
    assert_eq!(r.state.fx.toast.as_ref().unwrap().text, "Starred 3 threads");
    press_mods(&mut r, Key::Command('z'), Mods { cmd: true, ..Mods::default() });
    assert!(r.state.items[..3].iter().all(|it| !it.meta.flags.flagged));

    // U marks all 3 read with single toast.
    r.state.select(0);
    r.frame(1.0 / 60.0);
    press_mods(&mut r, Key::Down, shift);
    press_mods(&mut r, Key::Down, shift);
    key(&mut r, "u");
    assert!(r.state.items[..3].iter().all(|it| !it.meta.unread()));
    assert_eq!(r.state.fx.toast.as_ref().unwrap().text, "Marked 3 threads read");

    // # moves all 3 to Trash and ⌘Z restores them.
    let before = r.state.items.len();
    r.state.select(0);
    r.frame(1.0 / 60.0);
    press_mods(&mut r, Key::Down, shift);
    press_mods(&mut r, Key::Down, shift);
    key(&mut r, "#");
    assert_eq!(r.state.items.len(), before - 3);
    assert_eq!(r.state.fx.toast.as_ref().unwrap().text, "Moved 3 threads to Trash");
    press_mods(&mut r, Key::Command('z'), Mods { cmd: true, ..Mods::default() });
    assert_eq!(r.state.items.len(), before);

    // H opens snooze picker and snoozes all 3 with a single undo toast.
    r.state.select(0);
    r.frame(1.0 / 60.0);
    press_mods(&mut r, Key::Down, shift);
    press_mods(&mut r, Key::Down, shift);
    key(&mut r, "h");
    assert_eq!(r.state.sheet, Some(Sheet::Snooze));
    let until = r.state.snooze_presets()[0].until;
    r.state.snooze_selected(until);
    r.frame(1.0 / 60.0);
    assert_eq!(r.state.items.len(), before - 3);
    assert_eq!(r.state.fx.toast.as_ref().unwrap().text, "Snoozed 3 threads");
    press_mods(&mut r, Key::Command('z'), Mods { cmd: true, ..Mods::default() });
    assert_eq!(r.state.items.len(), before);

    // V opens move picker and moves all 3 with a single undo toast.
    r.state.select(0);
    r.frame(1.0 / 60.0);
    press_mods(&mut r, Key::Down, shift);
    press_mods(&mut r, Key::Down, shift);
    key(&mut r, "v");
    assert_eq!(r.state.sheet, Some(Sheet::Move));
    r.state.move_to(1);
    r.frame(1.0 / 60.0);
    assert_eq!(r.state.items.len(), before - 3);
    assert_eq!(r.state.fx.toast.as_ref().unwrap().text, "Moved 3 threads");
    press_mods(&mut r, Key::Command('z'), Mods { cmd: true, ..Mods::default() });
    assert_eq!(r.state.items.len(), before);
}

#[test]
fn select_all_over_10k_rows_stays_within_frame_budget_and_batches_with_progress_pill() {
    let mut rt = rt(|s| {
        crate::sample::inbox(s);
        let template = s.items.clone();
        let mut big = Vec::with_capacity(10_000);
        for k in 0..10_000_usize {
            let mut it = template[k % template.len()].clone();
            it.meta.id = pm_core::MessageId::new(format!("bulk-10k-{k:05}"));
            it.meta.thread = pm_core::ThreadId::new(format!("t-10k-{k:05}"));
            it.meta.uid = (k + 1) as u32;
            it.meta.date = crate::sample::now() - (k as i64) * 30;
            big.push(it);
        }
        s.items = big;
        s.sample_items = s.items.clone();
        s.selected = Some(0);
    });
    assert_eq!(rt.state.items.len(), 10_000);

    // ⌘A selects all 10,000 rows by query without materialising 10,000 IDs.
    let t0 = std::time::Instant::now();
    press_mods(&mut rt, Key::Command('a'), Mods { cmd: true, ..Mods::default() });
    let elapsed_ms = t0.elapsed().as_millis();
    assert_eq!(rt.state.bulk_count(), 10_000);
    assert!(rt.state.inbox.bulk_selected.is_empty(), "10k select-all must select by query, not materialise every row");
    assert!(rt.state.inbox.bulk_query.is_some());
    assert!(rt.find("bulk-dock").is_some());

    // Measure a settled steady-state frame over 10k selected rows; debug builds allow headroom
    // while catching any O(N^2) regression (which would take seconds).
    let t_frame = std::time::Instant::now();
    rt.frame(1.0 / 60.0);
    let frame_ms = t_frame.elapsed().as_millis();
    assert!(
        elapsed_ms < 250 && frame_ms < 250,
        "10k select-all ({elapsed_ms}ms) and frame ({frame_ms}ms) must stay responsive without O(N^2) blowup"
    );

    // Archiving 10k rows starts a batched job with the progress pill visible immediately.
    key(&mut rt, "e");
    assert!(rt.state.inbox.bulk_progress.is_some(), "large bulk action must show progress pill");
    assert!(rt.find("bulk-progress").is_some(), "progress pill must render in view tree");
    assert!(!rt.state.items.is_empty(), "batched execution must not freeze by draining all 10k synchronously in one tick");

    // Step frames until the batched job completes.
    for _ in 0..80 {
        if rt.state.inbox.bulk_progress.is_none() {
            break;
        }
        rt.frame(1.0 / 60.0);
    }
    assert!(rt.state.inbox.bulk_progress.is_none());
    assert!(rt.state.items.is_empty());
    assert_eq!(rt.state.fx.toast.as_ref().unwrap().text, "Archived 10,000 threads");

    // One ⌘Z restores all 10,000 rows.
    press_mods(&mut rt, Key::Command('z'), Mods { cmd: true, ..Mods::default() });
    assert_eq!(rt.state.items.len(), 10_000);
}

#[test]
fn bulk_select_tooltips_labels_palette_and_shortcuts_follow_keymap() {
    let help_of = |r: &Runtime<AppState>, key: &str| -> String {
        r.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .and_then(|e| e.help)
            .unwrap_or_else(|| panic!("missing help on {key:?}"))
    };

    let mut r = rt(crate::sample_inbox::inbox_select_all);
    assert!(help_of(&r, "toggle-bulk").contains("Exit bulk select") && help_of(&r, "toggle-bulk").contains('X'));
    assert!(help_of(&r, "bulk-master-check").contains("Clear selection") && help_of(&r, "bulk-master-check").contains("⌘⇧A"));
    assert!(help_of(&r, "bulk-deselect-all").contains("Deselect all") && help_of(&r, "bulk-deselect-all").contains("⌘⇧A"));
    assert!(help_of(&r, "bulk-dock-clear").contains("Clear selection") && help_of(&r, "bulk-dock-clear").contains("Esc"));
    assert!(help_of(&r, "bulk-archive").contains("Archive") && help_of(&r, "bulk-archive").contains('E'));
    assert!(help_of(&r, "bulk-snooze").contains("Snooze") && help_of(&r, "bulk-snooze").contains('H'));
    assert!(help_of(&r, "bulk-move").contains("Move to folder") && help_of(&r, "bulk-move").contains('V'));
    assert!(help_of(&r, "bulk-label").contains("Label or move") && help_of(&r, "bulk-label").contains('V'));
    assert!(help_of(&r, "bulk-mark-read").contains("Mark read") && help_of(&r, "bulk-mark-read").contains('U'));

    // Switching to Gmail preset updates Snooze tooltip on the bulk dock live.
    r.update(|s, _| s.set_keymap_preset(crate::keys::Preset::Gmail));
    r.frame(1.0 / 60.0);
    let gmail_snz = help_of(&r, "bulk-snooze");
    assert!(gmail_snz.contains("Snooze") && gmail_snz.contains('B'), "bulk-snooze gmail: {gmail_snz}");

    // Palette and shortcuts sheet use Command::*.label() and live keymap bindings for T's selection commands.
    let km = crate::keys::Keymap::default();
    for cmd in [
        crate::keys::Command::SelectAll,
        crate::keys::Command::DeselectAll,
        crate::keys::Command::ExtendSelectionDown,
        crate::keys::Command::ExtendSelectionUp,
    ] {
        let row = crate::ui::shortcuts::SECTIONS
            .iter()
            .flat_map(|(_, rows)| rows.iter())
            .find(|(title, _)| *title == cmd.label())
            .unwrap_or_else(|| panic!("{cmd:?} missing from shortcuts::SECTIONS"));
        assert_eq!(row.1, km.shortcut_string(cmd), "shortcuts sheet key mismatch for {cmd:?}");
    }

    r.update(|s, _| s.keymap.rebind(crate::keys::Command::SelectAll, crate::keys::Binding::cmd_shift('s')));
    r.frame(1.0 / 60.0);
    let pal = crate::palette::commands(&r.state);
    let sel_all = pal.iter().find(|it| it.cmd == crate::palette::Cmd::SelectAll).expect("SelectAll in palette");
    assert_eq!(sel_all.title, crate::keys::Command::SelectAll.label());
    assert_eq!(sel_all.keys, "⌘⇧S");
    let desel_all = pal.iter().find(|it| it.cmd == crate::palette::Cmd::DeselectAll).expect("DeselectAll in palette");
    assert_eq!(desel_all.title, crate::keys::Command::DeselectAll.label());
    assert_eq!(desel_all.keys, "⌘⇧A");
}

#[test]
fn gmail_reauth_cancel_restart_esc_consent_and_abandonment() {
    let mut ui = rt(|s| {
        crate::system::scene_reauth_gmail(s);
        s.sample = false;
    });
    let cb = rune::clipboard::memory();
    ui.use_clipboard(&cb);

    // First attempt: login_hint set, 127.0.0.1 redirect, NO prompt=consent.
    click(&mut ui, "reauth-submit");
    let seq1 = ui.state.sys.reauth.as_ref().unwrap().oauth_seq;
    let url1 = ui.state.sys.reauth.as_ref().unwrap().oauth_url.clone().unwrap();
    assert!(seq1 > 0);
    let q1: std::collections::HashMap<_, _> = url::Url::parse(&url1).unwrap().query_pairs().into_owned().collect();
    assert_eq!(q1.get("redirect_uri").map(String::as_str), Some("http://127.0.0.1:53682"));
    assert_eq!(q1.get("login_hint").map(String::as_str), Some("alex@northwind.example"));
    assert!(!q1.contains_key("prompt"));
    assert!(ui.find("reauth-cancel-oauth").is_some());
    assert!(ui.find("reauth-open-again").is_some());
    assert!(ui.find("reauth-copy-url").is_some());

    // Focus return reveals abandonment prompt after 2 s grace.
    ui.window_focus(false);
    ui.frame(0.1);
    ui.window_focus(true);
    ui.frame(0.1);
    ui.frame(2.1);
    assert!(ui.find("reauth-abandoned").is_some());
    assert!(find_text(&ui, "Still signing in? If you closed the browser, cancel or open Google again."));

    // Restart produces a fresh URL and seq; Copy copies it.
    click(&mut ui, "reauth-open-again");
    let seq2 = ui.state.sys.reauth.as_ref().unwrap().oauth_seq;
    let url2 = ui.state.sys.reauth.as_ref().unwrap().oauth_url.clone().unwrap();
    assert!(seq2 > seq1);
    assert_ne!(url2, url1);
    click(&mut ui, "reauth-copy-url");
    assert_eq!(cb.text().as_deref().map(String::as_str), Some(url2.as_str()));

    // No refresh_token -> consent needed ("Continue") -> restarts with prompt=consent.
    ui.update(|s, _| {
        assert!(s.reauth_consent_needed_for_seq(seq2, "Google needs you to approve Penmail again".into(), "Continue", false));
    });
    ui.frame(1.0 / 60.0);
    assert!(!ui.state.sys.reauth.as_ref().unwrap().busy);
    assert!(ui.find("reauth-consent-needed").is_some());
    assert!(find_text(&ui, "Google needs you to approve Penmail again"));
    assert!(find_text(&ui, "Continue"));

    click(&mut ui, "reauth-submit");
    let seq3 = ui.state.sys.reauth.as_ref().unwrap().oauth_seq;
    let url3 = ui.state.sys.reauth.as_ref().unwrap().oauth_url.clone().unwrap();
    let q3: std::collections::HashMap<_, _> = url::Url::parse(&url3).unwrap().query_pairs().into_owned().collect();
    assert_eq!(q3.get("prompt").map(String::as_str), Some("consent"));

    // Browser cancel -> calm idle note for Google.
    ui.update(|s, _| {
        assert!(s.finish_reauth_browser_cancelled(seq3));
    });
    ui.frame(1.0 / 60.0);
    let r = ui.state.sys.reauth.as_ref().unwrap();
    assert!(!r.busy);
    assert!(r.error.is_none());
    assert_eq!(r.note.as_deref(), Some("You cancelled in Google."));
    assert!(ui.find("reauth-note").is_some());

    // Start again, then Esc cancels to idle, second Esc closes sheet.
    click(&mut ui, "reauth-submit");
    assert!(ui.state.sys.reauth.as_ref().unwrap().busy);
    press(&mut ui, Key::Escape);
    assert!(ui.state.sys.reauth.is_some());
    assert!(!ui.state.sys.reauth.as_ref().unwrap().busy);
    press(&mut ui, Key::Escape);
    assert!(ui.state.sys.reauth.is_none());
}

#[test]
fn gmail_add_form_consent_escalation_and_abandonment() {
    let mut ui = rt(|s| {
        crate::sample::inbox(s);
        s.open_add_account();
        s.add.choice = ProviderChoice::Gmail;
        s.add.form = true;
        s.add.email = rune::TextEdit::new("alex@northwind.example");
        s.sample = false;
    });

    click(&mut ui, "connect");
    let seq1 = ui.state.add.oauth_seq;
    let url1 = ui.state.add.oauth_url.clone().unwrap();
    let q1: std::collections::HashMap<_, _> = url::Url::parse(&url1).unwrap().query_pairs().into_owned().collect();
    assert_eq!(q1.get("scope").map(String::as_str), Some(pm_sync::gmail::oauth::SCOPES));
    assert!(!q1.contains_key("prompt"));

    // Missing gmail.modify -> error-styled consent prompt ("Try again") -> prompt=consent.
    ui.update(|s, _| {
        assert!(s.add.need_oauth_consent(seq1, "Penmail needs permission to read, organise and send your Gmail".into(), "Try again", true));
    });
    ui.frame(1.0 / 60.0);
    assert!(ui.find("oauth-consent-needed").is_some());
    assert!(find_text(&ui, "Penmail needs permission to read, organise and send your Gmail"));
    assert!(find_text(&ui, "Try again"));

    click(&mut ui, "connect");
    let url2 = ui.state.add.oauth_url.clone().unwrap();
    let q2: std::collections::HashMap<_, _> = url::Url::parse(&url2).unwrap().query_pairs().into_owned().collect();
    assert_eq!(q2.get("prompt").map(String::as_str), Some("consent"));

    // Focus return shows Google abandonment prompt after 2 s grace.
    ui.window_focus(false);
    ui.frame(0.1);
    ui.window_focus(true);
    ui.frame(0.1);
    ui.frame(2.1);
    assert!(ui.state.add.oauth_abandoned);
    assert!(find_text(&ui, "Still signing in? If you closed the browser, cancel or open Google again."));
}

#[test]
fn gmail_remove_account_sheet_has_revoke_checkbox_off_by_default_and_permissions_link() {
    let mut ui = rt(|s| {
        crate::sample::settings(s, crate::settings::Section::Accounts);
        let gmail_id = pm_core::AccountId::new("g-rem-1");
        s.accounts.insert(
            0,
            pm_core::Account {
                id: gmail_id.clone(),
                provider: pm_core::ProviderKind::Gmail,
                email: "alex@northwind.example".into(),
                display_name: None,
                color: 0,
                imap: None,
                aliases: vec![],
                parent: None,
                send_mode: pm_core::SendMode::Unknown,
            },
        );
        if let Some(st) = &mut s.settings {
            st.confirm_remove_account = Some(gmail_id);
        }
    });
    settle(&mut ui);
    assert!(ui.find("remove-acct-revoke-google").is_some());
    assert!(ui.find("remove-acct-google-permissions").is_some());
    assert!(!ui.state.settings.as_ref().unwrap().confirm_remove_revoke_google, "checkbox starts off");
    assert!(find_text(&ui, "Also remove Penmail's access in your Google Account (your other Macs will need to reconnect)"));

    // Ticking turns it on; Esc closes and resets it to off.
    click(&mut ui, "remove-acct-revoke-google");
    assert!(ui.state.settings.as_ref().unwrap().confirm_remove_revoke_google);
    press(&mut ui, Key::Escape);
    assert!(ui.state.settings.as_ref().unwrap().confirm_remove_account.is_none());
    assert!(!ui.state.settings.as_ref().unwrap().confirm_remove_revoke_google);

    // Non-Gmail accounts do not show the Google revoke checkbox.
    let non_gmail_id = ui.state.accounts[1].id.clone();
    ui.update(|s, _| {
        if let Some(st) = &mut s.settings {
            st.confirm_remove_account = Some(non_gmail_id);
        }
    });
    ui.frame(1.0 / 60.0);
    assert!(ui.find("remove-acct-revoke-google").is_none());
}

#[test]
fn gmail_rules_missing_filter_scope_banner_reauthorises_with_consent() {
    let mut ui = rt(|s| {
        crate::sample::settings(s, crate::settings::Section::Rules);
        s.sample = false;
        let gmail_id = pm_core::AccountId::new("g-rules-1");
        s.accounts.insert(
            0,
            pm_core::Account {
                id: gmail_id.clone(),
                provider: pm_core::ProviderKind::Gmail,
                email: "alex@northwind.example".into(),
                display_name: None,
                color: 0,
                imap: None,
                aliases: vec![],
                parent: None,
                send_mode: pm_core::SendMode::Unknown,
            },
        );
        if let Some(st) = &mut s.settings {
            st.loaded.gmail_rules_needs_scope = vec![gmail_id];
        }
    });
    settle(&mut ui);
    assert!(find_text(&ui, "Allow Penmail to manage Gmail filters to run rules 24/7"));
    click(&mut ui, "gmail-rules-scope-allow-g-rules-1");

    let reauth = ui.state.sys.reauth.as_ref().expect("reauth sheet opened over Settings -> Rules");
    assert!(reauth.busy);
    assert!(reauth.oauth_consent);
    let url = reauth.oauth_url.as_ref().expect("authorize URL populated");
    let q: std::collections::HashMap<_, _> = url::Url::parse(url).unwrap().query_pairs().into_owned().collect();
    assert_eq!(q.get("prompt").map(String::as_str), Some("consent"));
    assert_eq!(q.get("login_hint").map(String::as_str), Some("alex@northwind.example"));
    assert!(ui.find("reauth-sheet").is_some(), "reauth sheet renders over Settings -> Rules");
}

#[test]
fn looks_needs_reply_matches_case_insensitively_without_allocating() {
    let own = vec!["alex@northwind.example".to_owned(), "team@harbor.example".to_owned()];
    let make = |from: Option<&str>, subject: &str, flags: pm_core::Flags| pm_core::MessageMeta {
        id: pm_core::MessageId::imap(&pm_core::MailboxId::new("mb-1"), 1, 1),
        account: pm_core::AccountId::new("acct-1"),
        mailbox: pm_core::MailboxId::new("mb-1"),
        uid: 1,
        remote_id: None,
        thread: pm_core::ThreadId::new("t-1"),
        message_id: None,
        in_reply_to: None,
        references: Vec::new(),
        from: from.map(|e| pm_core::Address::new(None, e)),
        to: Vec::new(),
        cc: Vec::new(),
        subject: subject.to_owned(),
        date: 1_700_000_000,
        flags,
        snippet: String::new(),
        has_attachments: false,
        size: 0,
    };
    let clean = pm_core::Flags::default();

    assert!(crate::macos::notify::looks_needs_reply(&make(Some("Jordan@lakeside.example"), "Q4 budget review", clean), &own));
    assert!(crate::macos::notify::looks_needs_reply(&make(Some("mira@studio.example"), "Café invoice - follow up", clean), &own));
    assert!(!crate::macos::notify::looks_needs_reply(&make(None, "No sender", clean), &own));
    assert!(!crate::macos::notify::looks_needs_reply(&make(Some("  ALEX@Northwind.Example  "), "From self", clean), &own));
    assert!(!crate::macos::notify::looks_needs_reply(&make(Some("  NoReply@vendor.example "), "Update", clean), &own));
    assert!(!crate::macos::notify::looks_needs_reply(&make(Some("MAILER-DAEMON@mail.example"), "Delivery", clean), &own));
    assert!(!crate::macos::notify::looks_needs_reply(&make(Some("mira@studio.example"), "YOUR PAYOUT OF $420", clean), &own));
    assert!(!crate::macos::notify::looks_needs_reply(&make(Some("mira@studio.example"), "SSL Certificate Renews soon", clean), &own));
    assert!(!crate::macos::notify::looks_needs_reply(&make(Some("mira@studio.example"), "DOMAIN harbor.example VERIFIED", clean), &own));
    assert!(crate::macos::notify::looks_needs_reply(&make(Some("mira@studio.example"), "Domain renewal question", clean), &own));
    assert!(!crate::macos::notify::looks_needs_reply(
        &make(Some("mira@studio.example"), "Already answered", pm_core::Flags { answered: true, ..clean }),
        &own,
    ));
    assert!(!crate::macos::notify::looks_needs_reply(
        &make(Some("mira@studio.example"), "Draft note", pm_core::Flags { draft: true, ..clean }),
        &own,
    ));
    assert!(!crate::macos::notify::looks_needs_reply(
        &make(Some("mira@studio.example"), "Deleted note", pm_core::Flags { deleted: true, ..clean }),
        &own,
    ));
}

#[test]
fn needs_reply_count_cache_recomputes_only_on_list_or_account_changes() {
    let mut s = AppState::new();
    crate::sample::inbox(&mut s);

    let initial = s.needs_reply_count();
    assert_eq!(initial, s.needs_reply_items().len() as u32);
    assert!(initial > 0);

    // Selection and filter toggles do not alter the cached count.
    s.select(1);
    s.unread_only = true;
    assert_eq!(s.needs_reply_count(), initial);
    s.unread_only = false;

    // Archiving a needs-reply item updates the cached count immediately.
    let target_idx = s
        .items
        .iter()
        .position(|it| crate::macos::notify::looks_needs_reply_with_own(&it.meta, s.accounts.iter().map(|a| a.email.as_str())))
        .expect("at least one needs-reply sample item");
    s.select(target_idx);
    s.archive();
    assert_eq!(s.needs_reply_count(), initial - 1);
    assert_eq!(s.needs_reply_count(), s.needs_reply_items().len() as u32);

    // Undo restores it.
    assert!(s.undo_last());
    assert_eq!(s.needs_reply_count(), initial);

    // Direct vector replacement (without bump_list_version) is also caught by the cache guard.
    s.items.clear();
    assert_eq!(s.needs_reply_count(), 0);
}

#[test]
fn idle_loops_rest_when_window_is_not_key_and_nib_plays_once() {
    let check_quiet_after_2s = |name: &str, setup: fn(&mut AppState)| {
        let mut s = AppState::new();
        setup(&mut s);
        s.clock_now.get_or_insert_with(crate::sample::now);
        s.sys.last_sync_ago_secs.get_or_insert(0);
        let mut rt = new_runtime(s, crate::ui::view, (1440.0, 900.0), Env { system_dark: true, scale: 2.0 });
        rt.on_key = Some(crate::on_key);
        rt.poll = Some(crate::poll);
        rt.frame(0.0);
        rt.window_focus(false);
        // Step 2.0 s so entrance animations and any loop cooling finish.
        for _ in 0..120 {
            rt.frame(1.0 / 60.0);
        }
        let mut animating_after_2s = 0usize;
        for _ in 0..120 {
            if rt.frame(1.0 / 60.0) {
                animating_after_2s += 1;
            }
        }
        assert_eq!(animating_after_2s, 0, "{name}: expected 0 animating frames after 2 s when not key");
    };

    check_quiet_after_2s("offline", |s| {
        crate::sample::inbox(s);
        s.offline = Some((9, 21));
    });
    check_quiet_after_2s("states-03", crate::system::scene_states_03);
    check_quiet_after_2s("syncing", |s| {
        crate::sample::inbox(s);
        if let Some(a) = s.accounts.first().cloned() {
            s.start_sync(&a.id, crate::state::SyncReason::User);
            s.sys.sync_user_visible = true;
        }
    });
    check_quiet_after_2s("inbox-zero", crate::onboarding::samples::inbox_zero);
    check_quiet_after_2s("first-sync", |s| {
        crate::sample::inbox(s);
        s.items.clear();
        s.sample_items.clear();
        if let Some(a) = s.accounts.first().cloned() {
            s.start_sync(&a.id, crate::state::SyncReason::Initial);
        }
        s.onboarding.sync_panel = true;
    });

    // When key, a visibly active sync resumes animating; when unfocused, it rests.
    let mut s = AppState::new();
    crate::sample::inbox(&mut s);
    s.clock_now = Some(crate::sample::now());
    s.sys.last_sync_ago_secs = Some(0);
    if let Some(a) = s.accounts.first().cloned() {
        s.start_sync(&a.id, crate::state::SyncReason::User);
        s.sys.sync_user_visible = true;
    }
    let mut rt = new_runtime(s, crate::ui::view, (1440.0, 900.0), Env { system_dark: true, scale: 2.0 });
    rt.frame(0.0);
    rt.window_focus(false);
    for _ in 0..120 {
        rt.frame(1.0 / 60.0);
    }
    assert!(!rt.frame(1.0 / 60.0), "syncing must rest while unfocused");
    rt.window_focus(true);
    rt.frame(1.0 / 60.0);
    assert!(rt.frame(1.0 / 60.0), "syncing must animate again while key");

    // Even when key, an invisible background sync runs zero loops (U's rule).
    let mut bs = AppState::new();
    crate::sample::inbox(&mut bs);
    bs.clock_now = Some(crate::sample::now());
    bs.sys.last_sync_ago_secs = Some(0);
    if let Some(a) = bs.accounts.first().cloned() {
        bs.start_sync(&a.id, crate::state::SyncReason::Background);
    }
    let mut brt = new_runtime(bs, crate::ui::view, (1440.0, 900.0), Env { system_dark: true, scale: 2.0 });
    brt.frame(0.0);
    for _ in 0..120 {
        brt.frame(1.0 / 60.0);
    }
    assert!(!brt.frame(1.0 / 60.0), "invisible background sync must not animate even while key");

    // Inbox-zero nib plays once even while key, then rests.
    let mut zs = AppState::new();
    crate::onboarding::samples::inbox_zero(&mut zs);
    zs.clock_now.get_or_insert_with(crate::sample::now);
    zs.sys.last_sync_ago_secs.get_or_insert(0);
    let mut zrt = new_runtime(zs, crate::ui::view, (1440.0, 900.0), Env { system_dark: true, scale: 2.0 });
    zrt.frame(0.0);
    for _ in 0..240 {
        zrt.frame(1.0 / 60.0);
    }
    let mut after_4s = 0usize;
    for _ in 0..60 {
        if zrt.frame(1.0 / 60.0) {
            after_4s += 1;
        }
    }
    assert_eq!(after_4s, 0, "inbox-zero nib must play once and rest even while key");
}

#[test]
fn shared_consent_card_keeps_n_cancel_restart_and_abandonment_behaviour() {
    let pid = pm_core::AccountId::new("m365-parent");
    let mut ui = rt(|s| {
        crate::sample::shared_settings_consent(s);
        s.sample = false;
    });
    settle(&mut ui);

    // Clicking "Allow in browser" starts Waiting state with cancel + open again.
    click(&mut ui, "shared-allow-browser");
    let first_seq = match &ui.state.shared.parent_meta(&pid).consent {
        crate::shared::SharedConsentState::Waiting { seq, abandoned, .. } => {
            assert!(!abandoned);
            *seq
        }
        other => panic!("expected Waiting consent state, got {other:?}"),
    };
    assert!(ui.find("shared-consent-cancel").is_some());
    assert!(ui.find("shared-consent-open-again").is_some());

    // Cancel resets back to NotConsented cleanly.
    click(&mut ui, "shared-consent-cancel");
    assert_eq!(ui.state.shared.parent_meta(&pid).consent, crate::shared::SharedConsentState::NotConsented);

    // Start again, simulate browser focus loss + return, wait 2 s grace -> abandoned callout appears.
    click(&mut ui, "shared-allow-browser");
    let second_seq = match &ui.state.shared.parent_meta(&pid).consent {
        crate::shared::SharedConsentState::Waiting { seq, .. } => *seq,
        other => panic!("expected Waiting consent state, got {other:?}"),
    };
    assert!(second_seq > first_seq);
    ui.window_focus(false);
    ui.frame(0.1);
    ui.window_focus(true);
    ui.frame(0.1);
    assert!(
        matches!(ui.state.shared.parent_meta(&pid).consent, crate::shared::SharedConsentState::Waiting { abandoned: false, .. }),
        "grace period has not elapsed yet"
    );
    ui.frame(2.1);
    assert!(
        matches!(ui.state.shared.parent_meta(&pid).consent, crate::shared::SharedConsentState::Waiting { abandoned: true, .. }),
        "focus return after 2 s grace should mark shared consent abandoned"
    );
    assert!(ui.find("shared-consent-abandoned").is_some());

    // Clicking "Open again" restarts with a fresh seq and clears abandonment.
    click(&mut ui, "shared-abandoned-open-again");
    match &ui.state.shared.parent_meta(&pid).consent {
        crate::shared::SharedConsentState::Waiting { seq, abandoned, .. } => {
            assert!(*seq > second_seq, "restart must advance seq");
            assert!(!abandoned, "restart must clear abandoned flag");
        }
        other => panic!("expected fresh Waiting consent state after restart, got {other:?}"),
    }
}

#[test]
fn w8_text_size_150_no_overlap_at_1080x640() {
    use crate::settings::Section;
    type SceneCase = (&'static str, fn(&mut AppState));
    let cases: Vec<SceneCase> = vec![
        ("inbox", crate::sample::inbox),
        ("loading", |s| s.phase = crate::state::Phase::Loading),
        ("settings-accounts", |s| crate::sample::settings(s, Section::Accounts)),
        ("settings-account-detail", |s| crate::sample::settings(s, Section::AccountDetail)),
        ("settings-identities", |s| crate::sample::settings(s, Section::Identities)),
        ("settings-signatures", |s| crate::sample::settings(s, Section::Signatures)),
        ("settings-appearance", |s| crate::sample::settings(s, Section::Appearance)),
        ("settings-notifications", |s| crate::sample::settings(s, Section::Notifications)),
        ("settings-keyboard", |s| crate::sample::settings(s, Section::Keyboard)),
        ("settings-privacy", |s| crate::sample::settings(s, Section::Privacy)),
        ("settings-account", |s| crate::sample::settings(s, Section::Account)),
        ("settings-devices", |s| crate::sample::settings(s, Section::Devices)),
        ("settings-plan", |s| crate::sample::settings(s, Section::Plan)),
        ("settings-rules", |s| crate::sample::settings(s, Section::Rules)),
    ];
    let mut failures = Vec::new();
    for (name, setup) in cases {
        let mut s = AppState::new();
        setup(&mut s);
        s.prefs.appearance.text_scale = crate::settings::TEXT_SCALE_MAX;
        let mut rt = new_runtime(s, crate::ui::view, (1080.0, 640.0), Env { system_dark: true, scale: 2.0 });
        rt.on_key = Some(crate::on_key);
        rt.poll = Some(crate::poll);
        settle(&mut rt);
        assert!((rt.zoom() - 1.5).abs() < 1e-3, "{name}: expected zoom 1.5, got {}", rt.zoom());
        let v = layout_violations(&rt);
        if !v.is_empty() {
            failures.push(format!("{name} @ 1080x640 (150%): {} violation(s):\n  {}", v.len(), v.join("\n  ")));
        }
    }
    assert!(failures.is_empty(), "150% text size overlap violations at 1080x640:\n\n{}", failures.join("\n\n"));
}

#[test]
fn w8_text_size_shortcuts_and_appearance_controls() {
    use crate::settings::{Section, TEXT_SCALE_DEFAULT, TEXT_SCALE_MAX, TEXT_SCALE_MIN};

    let cmd_k = |rt: &mut Runtime<AppState>, ch: char| {
        rt.key(KeyEvent { key: Key::Command(ch), mods: Mods { cmd: true, ..Mods::default() } });
        rt.frame(1.0 / 60.0);
    };

    let mut rt_in = rt(crate::sample::inbox);
    assert_eq!(rt_in.state.text_scale_pct(), TEXT_SCALE_DEFAULT);
    assert!((rt_in.zoom() - 1.0).abs() < 1e-3);

    // ⌘+ zooms up in 10% steps and clamps at 150%.
    cmd_k(&mut rt_in, '=');
    assert_eq!(rt_in.state.text_scale_pct(), 110);
    assert!((rt_in.zoom() - 1.1).abs() < 1e-3);
    for _ in 0..10 {
        cmd_k(&mut rt_in, '+');
    }
    assert_eq!(rt_in.state.text_scale_pct(), TEXT_SCALE_MAX);
    assert!((rt_in.zoom() - 1.5).abs() < 1e-3);

    // ⌘0 resets to 100% when zoomed instead of opening Account HUD.
    cmd_k(&mut rt_in, '0');
    assert_eq!(rt_in.state.text_scale_pct(), TEXT_SCALE_DEFAULT);
    assert!(rt_in.state.account_hud.is_none());
    assert!((rt_in.zoom() - 1.0).abs() < 1e-3);

    // ⌘− zooms down and clamps at 90%.
    cmd_k(&mut rt_in, '-');
    assert_eq!(rt_in.state.text_scale_pct(), TEXT_SCALE_MIN);
    assert!((rt_in.zoom() - 0.9).abs() < 1e-3);
    cmd_k(&mut rt_in, '-');
    assert_eq!(rt_in.state.text_scale_pct(), TEXT_SCALE_MIN);

    // ⌘0 resets back to 100%.
    cmd_k(&mut rt_in, '0');
    assert_eq!(rt_in.state.text_scale_pct(), TEXT_SCALE_DEFAULT);

    // System text scale is honored when user scale is 100%.
    rt_in.set_system_text_scale(1.25);
    rt_in.frame(1.0 / 60.0);
    assert!((rt_in.zoom() - 1.25).abs() < 1e-3);

    // Appearance settings buttons step and reset the text size.
    let mut srt = {
        let mut s = AppState::new();
        crate::sample::settings(&mut s, Section::Appearance);
        let mut r = new_runtime(s, crate::ui::view, (1440.0, 1100.0), Env { system_dark: true, scale: 2.0 });
        r.on_key = Some(crate::on_key);
        r.poll = Some(crate::poll);
        r.frame(0.0);
        r
    };
    click(&mut srt, "app-text-scale-inc");
    settle(&mut srt);
    assert_eq!(srt.state.text_scale_pct(), 110);
    click(&mut srt, "app-text-scale-dec");
    settle(&mut srt);
    assert_eq!(srt.state.text_scale_pct(), 100);
    click(&mut srt, "app-text-scale-inc");
    settle(&mut srt);
    click(&mut srt, "app-text-scale-inc");
    settle(&mut srt);
    assert_eq!(srt.state.text_scale_pct(), 120);
    click(&mut srt, "app-text-scale-reset");
    settle(&mut srt);
    assert_eq!(srt.state.text_scale_pct(), 100);
}

#[test]
fn w8_increase_contrast_promotes_borders_and_muted_live() {
    let mut rt = rt(crate::sample::inbox);
    rt.set_system_increased_contrast(true);
    settle(&mut rt);
    assert!(layout_violations(&rt).is_empty(), "increased contrast must render cleanly without overlap");

    let mut lrt = new_runtime(
        {
            let mut s = AppState::new();
            crate::sample::inbox(&mut s);
            s
        },
        crate::ui::view,
        (1440.0, 900.0),
        Env { system_dark: false, scale: 2.0 },
    );
    lrt.set_system_increased_contrast(true);
    settle(&mut lrt);
    assert!(layout_violations(&lrt).is_empty(), "light increased contrast must render cleanly without overlap");
}

#[test]
fn w8_sidebar_tree_a11y_and_keyboard_navigation() {
    fn walk<'a>(node: &'a serde_json::Value, out: &mut Vec<&'a serde_json::Value>) {
        out.push(node);
        if let Some(children) = node.get("children").and_then(|c| c.as_array()) {
            for ch in children {
                walk(ch, out);
            }
        }
    }

    // 1. Audit inbox accessibility tree: 0 unlabeled interactive controls, tree-item selected/expanded, Message body document.
    let mut rt_in = rt(crate::sample::inbox);
    let tree_val = rt_in.accessibility_json();
    let mut nodes = Vec::new();
    walk(&tree_val, &mut nodes);
    for n in &nodes {
        let actions: Vec<&str> =
            n.get("actions").and_then(|a| a.as_array()).map(|arr| arr.iter().filter_map(|v| v.as_str()).collect()).unwrap_or_default();
        let interactive = actions.iter().any(|a| matches!(*a, "click" | "focus" | "increment" | "decrement" | "set-value"));
        if interactive {
            let name = n.get("name").and_then(|v| v.as_str()).unwrap_or("").trim();
            assert!(!name.is_empty(), "interactive control without accessible name: {n}");
        }
    }
    let f_all = nodes.iter().find(|n| n.get("key").and_then(|v| v.as_str()) == Some("f-all")).expect("f-all node");
    assert_eq!(f_all.get("role").and_then(|v| v.as_str()), Some("tree-item"));
    let f_all_states: Vec<&str> =
        f_all.get("states").and_then(|s| s.as_array()).map(|a| a.iter().filter_map(|v| v.as_str()).collect()).unwrap_or_default();
    assert!(f_all_states.contains(&"selected"), "active sidebar item must report selected, got {f_all_states:?}");

    let acct0 = nodes.iter().find(|n| n.get("key").and_then(|v| v.as_str()) == Some("f-acct-sample-0")).expect("account row");
    assert_eq!(acct0.get("role").and_then(|v| v.as_str()), Some("tree-item"));
    let acct0_states: Vec<&str> =
        acct0.get("states").and_then(|s| s.as_array()).map(|a| a.iter().filter_map(|v| v.as_str()).collect()).unwrap_or_default();
    assert!(acct0_states.contains(&"collapsed") && acct0_states.contains(&"unselected"), "account row states: {acct0_states:?}");

    let body_doc = nodes.iter().find(|n| n.get("role").and_then(|v| v.as_str()) == Some("document")).expect("Message body document");
    assert_eq!(body_doc.get("name").and_then(|v| v.as_str()), Some("Message body"));

    // 2. Expanded sidebar tree reports expanded + nested tree-item levels.
    let rt_tree = rt(crate::sample_inbox::inbox_sidebar_tree);
    let tree_val2 = rt_tree.accessibility_json();
    let mut nodes2 = Vec::new();
    walk(&tree_val2, &mut nodes2);
    let expanded_acct = nodes2.iter().find(|n| n.get("key").and_then(|v| v.as_str()) == Some("f-acct-acct-1")).expect("expanded account");
    let exp_states: Vec<&str> =
        expanded_acct.get("states").and_then(|s| s.as_array()).map(|a| a.iter().filter_map(|v| v.as_str()).collect()).unwrap_or_default();
    assert!(exp_states.contains(&"expanded"), "expanded account must report expanded, got {exp_states:?}");
    let nested = nodes2.iter().find(|n| n.get("key").and_then(|v| v.as_str()) == Some("tree-mb-acct-1/Clients")).expect("nested folder");
    assert_eq!(nested.get("role").and_then(|v| v.as_str()), Some("tree-item"));
    assert_eq!(nested.get("level").and_then(|v| v.as_u64()), Some(2));
    let nested_states: Vec<&str> =
        nested.get("states").and_then(|s| s.as_array()).map(|a| a.iter().filter_map(|v| v.as_str()).collect()).unwrap_or_default();
    assert!(nested_states.contains(&"selected"), "active folder must report selected, got {nested_states:?}");

    // 3. Keyboard-only navigation: sidebar -> list -> reader ("Message body") -> reply composer.
    // Focus sidebar active item, verify Tab reaches list, reader, and reply.
    click(&mut rt_in, "f-all");

    let mut saw_list = false;
    let mut saw_reader = false;
    let mut saw_reply = false;
    for _ in 0..40 {
        press(&mut rt_in, Key::Tab);
        let cur = rt_in.accessibility_json();
        let mut flat = Vec::new();
        walk(&cur, &mut flat);
        if let Some(focused) = flat
            .iter()
            .find(|n| n.get("states").and_then(|s| s.as_array()).is_some_and(|a| a.iter().any(|v| v.as_str() == Some("focused"))))
        {
            let role = focused.get("role").and_then(|v| v.as_str()).unwrap_or("");
            let key = focused.get("key").and_then(|v| v.as_str()).unwrap_or("");
            if role == "list-item" {
                saw_list = true;
            }
            if key == "reader-text" || focused.get("name").and_then(|v| v.as_str()) == Some("Message body") {
                saw_reader = true;
            }
            if key == "docked-reply-trigger" {
                saw_reply = true;
                press(&mut rt_in, Key::Enter);
                break;
            }
        }
    }
    assert!(saw_list, "Tab traversal from sidebar must reach message list");
    assert!(saw_reader, "Tab traversal from list must reach Message body reader");
    assert!(saw_reply, "Tab traversal from reader must reach reply trigger");
    assert!(rt_in.state.compose.is_some(), "pressing Enter on docked reply trigger must open inline reply");
}

#[test]
fn w8_provider_error_plain_language_and_reconnect_action() {
    use crate::system::friendly_provider_error;

    let auth_smtp = friendly_provider_error(Some("Fastmail"), "SMTP: 535 5.7.8 authentication failed");
    assert!(auth_smtp.reconnect);
    assert!(!auth_smtp.summary.contains("535"), "raw SMTP code must not leak into summary: {}", auth_smtp.summary);
    assert!(auth_smtp.summary.contains("Fastmail") && auth_smtp.summary.contains("Reconnect"));

    let resend_key = friendly_provider_error(Some("Resend"), "HTTP 401 unauthorized: invalid API key");
    assert!(resend_key.reconnect);
    assert!(resend_key.summary.contains("API key"));

    let rate = friendly_provider_error(Some("Microsoft 365"), "HTTP 429 Too Many Requests");
    assert!(!rate.reconnect);
    assert!(rate.summary.contains("retry"));

    let recip = friendly_provider_error(Some("Fastmail"), "SMTP 550 5.1.1 user unknown");
    assert!(!recip.reconnect);
    assert!(recip.summary.contains("recipient"));

    let size = friendly_provider_error(Some("Fastmail"), "SMTP 552 5.3.4 message size exceeds maximum");
    assert!(!size.reconnect);
    assert!(size.summary.contains("too large"));

    let timeout = friendly_provider_error(Some("iCloud"), "IMAP connection timed out");
    assert!(!timeout.reconnect);
    assert!(timeout.summary.contains("too long"));

    let net = friendly_provider_error(Some("Fastmail"), "network: connection refused");
    assert!(!net.reconnect);
    assert!(net.summary.contains("Couldn't reach"));

    // UI integration: failed-toast displays plain language and clicking Reconnect opens the reauth sheet.
    let mut rt_err = rt(|s| {
        crate::sample::inbox(s);
        s.outcome = Some(crate::compose::Outcome::Failed {
            from: "billing@northwind.example".into(),
            error: "SMTP: 535 authentication failed".into(),
        });
    });
    assert!(rt_err.find("failed-toast").is_some(), "failed toast should render");
    assert!(rt_err.find("failed-toast-reconnect").is_some(), "auth error toast must offer Reconnect");
    let tree_json = rt_err.accessibility_json().to_string();
    assert!(!tree_json.contains("SMTP: 535"), "raw SMTP 535 must not appear in failed-toast accessibility label");
    click(&mut rt_err, "failed-toast-reconnect");
    assert!(rt_err.state.outcome.is_none(), "clicking Reconnect should dismiss the toast");
    assert!(rt_err.state.sys.reauth.is_some(), "clicking Reconnect should open the reauth sheet");
}

#[test]
fn w8_loading_phase_renders_skeleton_shell() {
    let rt_load = rt(|s| s.phase = crate::state::Phase::Loading);
    assert!(rt_load.find("loading-shell").is_some(), "Phase::Loading must render skeleton shell");
    assert!(rt_load.find("loading-sidebar").is_some());
    assert!(rt_load.find("loading-list").is_some());
    assert!(rt_load.find("loading-reader").is_some());
    assert!(rt_load.find("reader-skeleton").is_some());
    assert!(rt_load.find("loading-status").is_some());
    assert!(layout_violations(&rt_load).is_empty(), "loading shell at 1440x900 must have 0 layout violations");
}

#[test]
fn phase_loading_renders_app_chrome_with_skeleton_list_and_zero_layout_violations() {
    for (w, h) in [(1440.0, 900.0), (1080.0, 640.0)] {
        for system_dark in [true, false] {
            let s = AppState::new();
            assert_eq!(s.phase, Phase::Loading);
            let mut rt = new_runtime(s, crate::ui::view, (w, h), Env { system_dark, scale: 2.0 });
            rt.on_key = Some(crate::on_key);
            rt.poll = Some(crate::poll);
            settle(&mut rt);
            let els = rt.elements();
            for key in [
                "loading-shell",
                "loading-toolbar",
                "loading-sidebar",
                "loading-list",
                "loading-reader",
                "skeleton",
                "reader-skeleton",
                "loading-status",
            ] {
                let el = els
                    .iter()
                    .find(|e| e.key.as_deref() == Some(key))
                    .unwrap_or_else(|| panic!("missing {key} in Phase::Loading @ {}x{}", w as u32, h as u32));
                assert!(el.rect[2] > 0.0 && el.rect[3] > 0.0, "{key} has empty rect: {:?}", el.rect);
            }
            let violations = layout_violations(&rt);
            assert!(violations.is_empty(), "Phase::Loading @ {}x{} dark={system_dark} violations: {violations:?}", w as u32, h as u32);
            assert!(!crate::reader_state::reader_webview_should_show(&rt.state));
        }
    }
}

#[test]
fn classify_launch_me_signs_out_only_on_definite_auth_refusal() {
    use crate::worker::{LaunchMeOutcome, classify_launch_me};

    let stub_me: pm_cloud::Me = serde_json::from_value(serde_json::json!({
        "user": {"id": "u-1", "email": "alex@lakeside.example", "name": "Alex Rivera", "created_at": "2026-12-01T00:00:00Z"},
        "plan": "free",
        "plan_limits": {"devices": 2, "mailboxes": 3, "provider_rules": 10},
        "founder": false,
        "devices_used": 1
    }))
    .unwrap();

    assert!(matches!(classify_launch_me(Ok(stub_me)), LaunchMeOutcome::Ok(_)));
    assert!(matches!(classify_launch_me(Err(pm_cloud::Error::SignedOut)), LaunchMeOutcome::SignedOut));
    assert!(matches!(classify_launch_me(Err(pm_cloud::Error::DeviceLimit { limit: 2 })), LaunchMeOutcome::SignedOut));
    assert!(matches!(
        classify_launch_me(Err(pm_cloud::Error::Api { status: 401, code: Some("unauthorized".into()), message: "expired".into() })),
        LaunchMeOutcome::SignedOut
    ));
    assert!(matches!(
        classify_launch_me(Err(pm_cloud::Error::Api { status: 403, code: Some("revoked".into()), message: "revoked".into() })),
        LaunchMeOutcome::SignedOut
    ));

    // Offline, 5xx, rate-limits, captive portals (decode or uncoded 403) keep the inbox open.
    assert!(matches!(classify_launch_me(Err(pm_cloud::Error::Network("dns failed".into()))), LaunchMeOutcome::Offline));
    assert!(matches!(
        classify_launch_me(Err(pm_cloud::Error::Api { status: 503, code: None, message: "maintenance".into() })),
        LaunchMeOutcome::Offline
    ));
    assert!(matches!(
        classify_launch_me(Err(pm_cloud::Error::Api { status: 429, code: Some("rate_limited".into()), message: "slow down".into() })),
        LaunchMeOutcome::Offline
    ));
    assert!(matches!(
        classify_launch_me(Err(pm_cloud::Error::Api { status: 403, code: None, message: "captive portal".into() })),
        LaunchMeOutcome::Offline
    ));
    assert!(matches!(classify_launch_me(Err(pm_cloud::Error::Decode("<html>login</html>".into()))), LaunchMeOutcome::Offline));
}

#[test]
fn launch_marks_formatter_anchors_marks_to_process_age() {
    let boot = rune::time::now();
    let age = std::time::Duration::from_millis(24);
    let marks = [
        ("penmail.main", boot),
        ("window.shown", boot + std::time::Duration::from_millis(190)),
        ("penmail.inbox.frame", boot + std::time::Duration::from_millis(260)),
    ];
    let metrics = [("text.glyphs", 128u64)];
    let notes = [("uber", "metal")];
    let out = crate::format_launch_marks(boot, age, &marks, &metrics, &notes, false);
    assert!(out.contains("[launch-marks] process_age=24.0ms reader_attached=false"), "{out}");
    assert!(out.contains("launch-mark penmail.main"), "{out}");
    assert!(out.contains("24.0ms"), "{out}");
    assert!(out.contains("launch-mark window.shown"), "{out}");
    assert!(out.contains("214.0ms"), "{out}");
    assert!(out.contains("launch-mark penmail.inbox.frame"), "{out}");
    assert!(out.contains("284.0ms"), "{out}");
    assert!(out.contains("[launch-metrics] text.glyphs=128"), "{out}");
    assert!(out.contains("[launch-notes] uber=metal"), "{out}");
}

#[test]
fn lazy_reader_stays_unattached_before_html_body() {
    let mut s = AppState::new();
    assert!(!crate::reader_state::reader_webview_should_show(&s));
    s.phase = Phase::Welcome;
    assert!(!crate::reader_state::reader_webview_should_show(&s));
    crate::sample::inbox(&mut s);
    s.body.html = None;
    assert!(!crate::reader_state::reader_webview_should_show(&s));
    #[cfg(target_os = "macos")]
    {
        assert!(!pm_render::reader::is_attached());
        assert!(!std::thread::spawn(pm_render::reader::is_attached).join().unwrap());
    }
}

#[test]
fn idle_animating_frames_stay_zero_when_fonts_re_register_mid_loop() {
    let mut s = AppState::new();
    crate::system::scene_states_03(&mut s);
    let mut rt = new_runtime(s, crate::ui::view, (1440.0, 900.0), Env { system_dark: true, scale: 2.0 });
    rt.on_key = Some(crate::on_key);
    rt.poll = Some(crate::poll);
    rt.frame(0.0);
    rt.window_focus(false);
    for _ in 0..120 {
        rt.frame(1.0 / 60.0);
    }

    // Re-registering bundled fonts mid-run (as another parallel test calling `rt.add_font` does)
    // must be a no-op once `ensure_test_fonts` has run, so 0 animating frames occur.
    let mut animating = 0usize;
    for step in 0..120 {
        if step == 10 {
            for bytes in crate::theme::FONTS {
                let _ = rune::text::add_font(*bytes);
            }
        }
        if rt.frame(1.0 / 60.0) {
            animating += 1;
        }
    }
    assert_eq!(animating, 0, "re-registering bundled fonts must not wake idle states-03");
}

#[test]
fn error_knock_and_drag_auto_expand_advance_on_frame_clock() {
    let mut rt = rt(|s| {
        crate::sample::inbox(s);
        s.clock_now = Some(crate::sample::now());
        s.sys.last_sync_ago_secs = Some(0);
    });
    settle(&mut rt);
    let _ = rt.take_haptics();

    // Error knock: first tap fires immediately, second tap fires after 140 ms of stepped frames
    // with zero wall-clock sleeps.
    rt.state.fx.haptics.push(crate::motion::haptic::ERROR);
    rt.state.fx.knock = true;
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.take_haptics(), [crate::motion::haptic::ERROR]);
    for _ in 0..7 {
        rt.frame(1.0 / 60.0);
    }
    assert!(rt.take_haptics().is_empty(), "second error tap must wait for 140 ms on frame clock");
    for _ in 0..3 {
        rt.frame(1.0 / 60.0);
    }
    assert_eq!(rt.take_haptics(), [crate::motion::haptic::ERROR]);
    assert!(!rt.state.fx.knock);

    // Drag hover auto-expand: expands a collapsed account after 400 ms on the frame clock.
    let acct = rt.state.accounts[0].id.clone();
    rt.state.inbox.expanded_accounts.remove(&acct);
    let msg_id = rt.state.items[0].meta.id.clone();
    let started_at = rt.clock;
    rt.state.macos.drag.row = Some(crate::macos::drag::RowDrag {
        message_id: msg_id,
        source_email: rt.state.accounts[0].email.clone(),
        source_color: rt.state.accounts[0].color,
        sender: "Alex".into(),
        subject: "Test".into(),
        thread_count: 1,
        pointer: [0.0, 0.0],
        target: None,
        hover_collapsed: Some((acct.clone(), started_at)),
    });
    for _ in 0..20 {
        rt.frame(1.0 / 60.0);
    }
    assert!(!rt.state.inbox.expanded_accounts.contains(&acct), "must not expand before 400 ms");
    for _ in 0..6 {
        rt.frame(1.0 / 60.0);
    }
    assert!(rt.state.inbox.expanded_accounts.contains(&acct), "must expand after 400 ms on frame clock");
}

// ───────────────────────────── Package SYNCLABEL tests ─────────────────────────────

fn step_idle_animation_active(rt: &mut Runtime<AppState>, dt: f64) -> bool {
    let animating = rt.frame(dt);
    animating || rt.animating || rt.ambient.is_some()
}

#[test]
fn synclabel_unchanged_background_pass_updates_label_quietly_with_zero_animation_frames() {
    use crate::state::SyncReason;
    use crate::worker::QuietSyncGate;

    let mut rt = rt(|s| {
        crate::sample::inbox(s);
        s.sample = false;
        s.clock_now = Some(crate::sample::now());
        s.last_sync = None;
        s.sys.last_sync_ago_secs = None;
    });
    settle(&mut rt);

    // Before the first pass completes: status bar shows "not synced yet" and rests with 0 frames.
    assert!(rt.state.last_sync.is_none());
    assert!(all_texts(&rt).iter().any(|t| t.contains("not synced yet")), "expected 'not synced yet' before first pass");
    assert!(!step_idle_animation_active(&mut rt, 1.0 / 60.0), "settled inbox must not animate");
    assert!(rt.wake_deadline().is_none());

    let ids: Vec<_> = rt.state.accounts.iter().map(|a| a.id.clone()).collect();
    let list_ver_before = rt.state.list_version();
    let gate = QuietSyncGate::default();
    let now_unix = crate::compose::now();
    let now_st = std::time::SystemTime::now();

    // First unchanged Background pass: label transitions "not synced yet" -> "synced just now",
    // list_version does not bump, no sync indicators run, and 0 animation frames are requested.
    assert!(gate.take_quiet_update(&ids[0], now_unix, true), "first pass transitions Never -> JustNow");
    let mut updated = false;
    let mut healed = false;
    let first_id = ids[0].clone();
    rt.update(|s, tx| {
        tx.instant();
        (updated, healed) = s.record_quiet_sync_success(&first_id, now_st);
    });
    assert!(updated);
    assert!(!healed);
    assert!(rt.state.last_sync.is_some());
    assert_eq!(rt.state.list_version(), list_ver_before, "quiet success must not bump list_version");
    assert!(rt.state.syncing_accounts.is_empty(), "quiet success must not start sync indicators");
    assert!(!rt.state.sync_visible());

    let mut animation_frames_requested = 0usize;
    if step_idle_animation_active(&mut rt, 1.0 / 60.0) {
        animation_frames_requested += 1;
    }
    assert!(all_texts(&rt).iter().any(|t| t.contains("synced just now")), "label must transition to 'synced just now'");
    assert!(rt.wake_deadline().is_none());
    assert!(rt.find("coverage").is_none());
    assert!(rt.find("status-dot-sync").is_none());

    // Subsequent unchanged Background passes across all accounts inside the same minute:
    // QuietSyncGate suppresses handle.update, state stays unchanged, 0 animation frames over 59 s.
    for sec in 1..60u64 {
        if sec % 10 == 0 {
            for id in &ids {
                assert!(
                    !gate.take_quiet_update(id, now_unix + sec as i64, true),
                    "pass at +{sec}s inside same minute must not emit handle.update"
                );
                let (u, h) = rt.state.record_quiet_sync_success(id, now_st + std::time::Duration::from_secs(sec));
                assert!(!u && !h);
            }
        }
        if step_idle_animation_active(&mut rt, 1.0) {
            animation_frames_requested += 1;
        }
        assert!(rt.wake_deadline().is_none(), "no idle wake timer at +{sec}s");
        assert!(rt.find("coverage").is_none(), "no sweep bar at +{sec}s");
        assert!(rt.find("status-dot-sync").is_none(), "no SYNC_GLOW at +{sec}s");
    }
    assert_eq!(animation_frames_requested, 0, "expected 0 animation frames across unchanged background passes");

    // Crossing the 60 s minute bucket refreshes last_sync quietly without bumping list_version
    // or touching a concurrent User sync indicator.
    rt.state.start_sync(&ids[0], SyncReason::User);
    assert!(gate.take_quiet_update(&ids[0], now_unix + 60, true), "minute boundary must trigger quiet update");
    let (u60, h60) = rt.state.record_quiet_sync_success(&ids[0], now_st + std::time::Duration::from_secs(60));
    assert!(u60 && !h60);
    assert_eq!(rt.state.list_version(), list_ver_before);
    assert!(rt.state.has_user_sync(), "quiet success must not finish an active User sync indicator");
    assert!(rt.state.syncing_accounts.contains(&ids[0]));
}

#[test]
fn synclabel_unchanged_pass_clears_account_error_and_heals_offline() {
    use crate::worker::QuietSyncGate;

    let mut rt = rt(|s| {
        crate::sample::inbox(s);
        s.sample = false;
        s.clock_now = Some(crate::sample::now());
        s.sys.last_sync_ago_secs = None;
    });
    settle(&mut rt);

    let acct0 = rt.state.accounts[0].clone();
    let list_ver_before = rt.state.list_version();
    let now_unix = crate::compose::now();
    let now_st = std::time::SystemTime::now();
    rt.state.last_sync = Some(now_st);
    let gate = QuietSyncGate::default();
    gate.seed_last_sync(Some(now_unix));

    // Record a sync error on acct0 while still inside the JustNow minute bucket.
    rt.state.record_sync_error_with_retry(&acct0, &pm_sync::Error::Timeout("imap.northwind.example".into()), Some(30));
    rt.state.sync_error(&acct0.id, "connection timed out".into());
    gate.note_error(&acct0.id);
    rt.invalidate();
    rt.frame(1.0 / 60.0);
    assert!(rt.state.has_account_errors(&acct0.id));
    assert!(all_texts(&rt).iter().any(|t| t.contains("connection timed out")));

    // 5 s later (same minute bucket), an unchanged Background pass clears the error quietly.
    assert!(gate.take_quiet_update(&acct0.id, now_unix + 5, true), "clearing an error must emit quiet update");
    let mut updated = false;
    let mut healed = false;
    rt.update(|s, tx| {
        tx.instant();
        (updated, healed) = s.record_quiet_sync_success(&acct0.id, now_st + std::time::Duration::from_secs(5));
    });
    assert!(updated && !healed);
    assert!(!rt.state.has_account_errors(&acct0.id));
    assert!(rt.state.sync_errors.is_empty());
    assert!(rt.state.sys.unreachable_for(&acct0.id).is_none());
    assert_eq!(rt.state.list_version(), list_ver_before);
    assert!(!step_idle_animation_active(&mut rt, 1.0 / 60.0));
    assert!(all_texts(&rt).iter().any(|t| t.contains("synced just now")));

    // Stale offline state inside the same minute bucket heals back to online on an unchanged pass.
    assert!(!rt.state.apply_reachability(false));
    gate.set_online(false);
    assert!(!rt.state.sys.network_online);
    assert!(gate.take_quiet_update(&acct0.id, now_unix + 10, false), "offline -> online must emit quiet update");
    let (u_off, h_off) = rt.state.record_quiet_sync_success(&acct0.id, now_st + std::time::Duration::from_secs(10));
    assert!(u_off && h_off);
    assert!(rt.state.sys.network_online);
    assert_eq!(rt.state.list_version(), list_ver_before);
}

#[test]
fn synclabel_persisted_last_sync_shows_on_next_launch_and_stays_device_only() {
    let dir = tempfile::tempdir().unwrap();
    let store = pm_store::Store::open(dir.path(), pm_store::StoreKey::from_bytes([7u8; 32])).unwrap();

    // Persist a last sync timestamp 5m15s ago (safely inside the "synced 5m ago" bucket).
    let now_unix = crate::compose::now();
    let saved_unix = now_unix - 315;
    store.set_kv(crate::account::keys::LAST_SYNC_AT, &saved_unix.to_string()).unwrap();

    // Must never leak into encrypted cloud vault snapshots.
    let snap = crate::vault::snapshot(&store).unwrap();
    let serialized = serde_json::to_string(&snap).unwrap();
    assert!(!serialized.contains(crate::account::keys::LAST_SYNC_AT), "LAST_SYNC_AT must stay device-only");

    // Without accounts, boot restore leaves last_sync = None.
    let mut empty_state = AppState::new();
    assert_eq!(crate::worker::restore_boot_last_sync(&mut empty_state, &store, false), None);
    assert!(empty_state.last_sync.is_none());

    // On next launch with cached accounts, status bar shows "synced 5m ago" before any network pass.
    let mut s = AppState::new();
    crate::sample::inbox(&mut s);
    s.sample = false;
    s.clock_now = Some(crate::sample::now());
    s.last_sync = None;
    s.sys.last_sync_ago_secs = None;
    let restored = crate::worker::restore_boot_last_sync(&mut s, &store, true);
    assert_eq!(restored, Some(saved_unix));
    let mut rt = new_runtime(s, crate::ui::view, (1440.0, 900.0), Env { system_dark: true, scale: 2.0 });
    rt.on_key = Some(crate::on_key);
    rt.poll = Some(crate::poll);
    settle(&mut rt);

    assert!(rt.state.last_sync.is_some());
    let texts = all_texts(&rt);
    assert!(texts.iter().any(|t| t.contains("synced 5m ago")), "expected persisted 'synced 5m ago' on launch: {texts:?}");

    // Deterministic bucket boundary checks via last_sync_label_at.
    let base = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_796_500_000);
    rt.state.last_sync = None;
    assert_eq!(rt.state.last_sync_label_at(base), "not synced yet");
    rt.state.last_sync = Some(base);
    assert_eq!(rt.state.last_sync_label_at(base), "synced just now");
    assert_eq!(rt.state.last_sync_label_at(base + std::time::Duration::from_secs(59)), "synced just now");
    assert_eq!(rt.state.last_sync_label_at(base + std::time::Duration::from_secs(60)), "synced 1m ago");
    assert_eq!(rt.state.last_sync_label_at(base + std::time::Duration::from_secs(300)), "synced 5m ago");
    assert_eq!(rt.state.last_sync_label_at(base + std::time::Duration::from_secs(3600)), "synced 1h ago");

    // First unchanged Background pass after launch transitions "synced 5m ago" -> "synced just now" quietly.
    rt.state.last_sync = crate::worker::system_time_from_unix(saved_unix);
    let gate = crate::worker::QuietSyncGate::default();
    gate.seed_last_sync(Some(saved_unix));
    let acct0 = rt.state.accounts[0].id.clone();
    assert!(gate.take_quiet_update(&acct0, now_unix, true), "5m ago -> just now must trigger quiet update");
    let mut updated = false;
    rt.update(|s, tx| {
        tx.instant();
        (updated, _) = s.record_quiet_sync_success(&acct0, std::time::SystemTime::now());
    });
    assert!(updated);
    assert!(!step_idle_animation_active(&mut rt, 1.0 / 60.0));
    assert!(all_texts(&rt).iter().any(|t| t.contains("synced just now")));
}

#[test]
fn gmail_send_as_merges_into_from_menu_counts_snapshot_and_refuses_unaccepted_sender() {
    use pm_core::{AccountId, MailboxId, MessageId};

    let store = pm_store::Store::open_in_memory().unwrap();
    let acct = pm_core::Account {
        id: AccountId::new("g-acct"),
        provider: pm_core::ProviderKind::Gmail,
        email: "alex@northwind.example".into(),
        display_name: None,
        color: 1,
        imap: None,
        aliases: vec![],
        parent: None,
        send_mode: pm_core::SendMode::Unknown,
    };
    store.upsert_account(&acct).unwrap();
    store
        .upsert_identity(&pm_core::Identity {
            id: 0,
            account: acct.id.clone(),
            email: acct.email.clone(),
            name: None,
            signature: Some("Local Sig".into()),
            is_default: true,
        })
        .unwrap();
    let aliases = vec![
        pm_sync::gmail::SendAsAlias {
            send_as_email: "alex@northwind.example".into(),
            display_name: Some("Alex From Google".into()),
            is_primary: true,
            is_default: false,
            verification_status: Some("accepted".into()),
        },
        pm_sync::gmail::SendAsAlias {
            send_as_email: "billing@northwind.example".into(),
            display_name: Some("Northwind Billing".into()),
            is_primary: false,
            is_default: true,
            verification_status: Some("accepted".into()),
        },
        pm_sync::gmail::SendAsAlias {
            send_as_email: "pending@northwind.example".into(),
            display_name: Some("Pending Alias".into()),
            is_primary: false,
            is_default: false,
            verification_status: Some("pending".into()),
        },
    ];
    store.set_kv(&pm_sync::gmail::sendas_kv_key(&acct.id), &serde_json::to_string(&aliases).unwrap()).unwrap();

    // CountsSnapshot loads device-only send-as without touching SQLite identities.
    let counts = crate::store_service::CountsSnapshot::load(&store);
    assert_eq!(counts.identities[&acct.id].len(), 1);
    assert!(counts.identities[&acct.id][0].name.is_none());
    assert_eq!(counts.gmail_send_as[&acct.id].len(), 3);

    let mut s = AppState::new();
    s.sample = false;
    s.accounts = counts.accounts;
    s.account_identities = counts.identities;
    s.gmail_send_as = counts.gmail_send_as;

    // Runtime From menu merges accepted send-as (promoting isDefault first), excludes pending,
    // and preserves local signatures.
    let choices = s.sender_choices();
    let emails: Vec<&str> = choices.iter().map(|c| c.address.email.as_str()).collect();
    assert_eq!(emails, vec!["billing@northwind.example", "alex@northwind.example"]);
    assert_eq!(choices[0].address.name.as_deref(), Some("Northwind Billing"));
    assert_eq!(choices[1].address.name.as_deref(), Some("Alex From Google"));
    assert_eq!(choices[1].signature.as_deref(), Some("Local Sig"));

    // Replying to a message addressed to billing@ picks the accepted send-as alias automatically.
    let incoming = pm_core::MessageMeta {
        id: MessageId::new("g-acct/gmail/INBOX/m1"),
        account: acct.id.clone(),
        mailbox: MailboxId::for_remote(&acct.id, "INBOX"),
        uid: 0,
        remote_id: Some("m1".into()),
        message_id: Some("m1@lakeside.example".into()),
        in_reply_to: None,
        references: vec![],
        thread: pm_core::ThreadId::new("gthr:t1"),
        from: Some(pm_core::Address::new(Some("Mira Santos"), "mira@lakeside.example")),
        to: vec![pm_core::Address::new(None, "billing@northwind.example")],
        cc: vec![],
        subject: "Invoice".into(),
        snippet: "Attached.".into(),
        date: 1_796_395_000,
        flags: pm_core::Flags::default(),
        size: 128,
        has_attachments: false,
    };
    s.items = vec![pm_store::ListItem { meta: incoming, account_color: 1, account_email: acct.email.clone(), thread_count: 1 }];
    s.selected = Some(0);
    s.open_answer(pm_core::DraftKind::Reply);
    assert_eq!(s.compose.as_ref().unwrap().sender_email(), "billing@northwind.example");

    // Attempting to send from an unaccepted / non-send-as Gmail address is refused in Compose.
    let mut bad_choice = choices[0].clone();
    bad_choice.address = pm_core::Address::new(None, "spoof@other.example");
    let c = s.compose.as_mut().unwrap();
    c.choices.push(bad_choice);
    c.from = c.choices.len() - 1;
    s.send_compose();
    assert_eq!(
        s.compose.as_ref().and_then(|c| c.error.as_deref()),
        Some("Gmail only sends from addresses added in Gmail → Settings → Accounts")
    );
}

#[test]
fn gmail_trash_hides_delete_forever_in_toolbar_and_palette_and_blocks_expunge() {
    use pm_core::{AccountId, MailboxId, MessageId};

    let gmail_acct = pm_core::Account {
        id: AccountId::new("g-1"),
        provider: pm_core::ProviderKind::Gmail,
        email: "alex@northwind.example".into(),
        display_name: None,
        color: 0,
        imap: None,
        aliases: vec![],
        parent: None,
        send_mode: pm_core::SendMode::Unknown,
    };
    let imap_acct = pm_core::Account {
        id: AccountId::new("i-1"),
        provider: pm_core::ProviderKind::Imap,
        email: "support@fernhill.example".into(),
        display_name: None,
        color: 1,
        imap: None,
        aliases: vec![],
        parent: None,
        send_mode: pm_core::SendMode::Unknown,
    };
    let mk_item = |acct: &pm_core::Account, remote_box: &str, id: &str| pm_store::ListItem {
        meta: pm_core::MessageMeta {
            id: MessageId::new(id),
            account: acct.id.clone(),
            mailbox: MailboxId::for_remote(&acct.id, remote_box),
            uid: 0,
            remote_id: Some(id.into()),
            message_id: None,
            in_reply_to: None,
            references: vec![],
            thread: pm_core::ThreadId::new(id),
            from: Some(pm_core::Address::new(Some("Sam Okafor"), "sam@oakline.example")),
            to: vec![pm_core::Address::new(None, acct.email.clone())],
            cc: vec![],
            subject: "Trashed message".into(),
            snippet: "Old".into(),
            date: 1_796_395_000,
            flags: pm_core::Flags::default(),
            size: 64,
            has_attachments: false,
        },
        account_color: acct.color,
        account_email: acct.email.clone(),
        thread_count: 1,
    };
    let help_of = |r: &Runtime<AppState>, key: &str| -> String {
        r.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .and_then(|e| e.help)
            .unwrap_or_else(|| panic!("missing help on {key:?}"))
    };

    // 1. Gmail message in Trash: toolbar hides "trash", palette hides Cmd::Delete, delete() shows calm toast.
    let mut s = AppState::new();
    s.phase = Phase::Inbox;
    s.sample = false;
    s.accounts = vec![gmail_acct.clone(), imap_acct.clone()];
    s.inbox.mailboxes = vec![
        pm_core::Mailbox {
            id: MailboxId::for_remote(&gmail_acct.id, "TRASH"),
            account: gmail_acct.id.clone(),
            remote_name: "TRASH".into(),
            name: "Trash".into(),
            role: pm_core::MailboxRole::Trash,
            uid_validity: None,
            unread: 0,
            total: 1,
        },
        pm_core::Mailbox {
            id: MailboxId::for_remote(&imap_acct.id, "Trash"),
            account: imap_acct.id.clone(),
            remote_name: "Trash".into(),
            name: "Trash".into(),
            role: pm_core::MailboxRole::Trash,
            uid_validity: None,
            unread: 0,
            total: 1,
        },
    ];
    s.folder = crate::state::Folder::Role(pm_core::MailboxRole::Trash);
    s.items = vec![mk_item(&gmail_acct, "TRASH", "g-trash-1"), mk_item(&imap_acct, "Trash", "i-trash-1")];
    s.selected = Some(0);

    let mut rt_gmail = new_runtime(s, crate::ui::view, (1440.0, 900.0), Env { system_dark: true, scale: 2.0 });
    rt_gmail.on_key = Some(crate::on_key);
    rt_gmail.poll = Some(crate::poll);
    rt_gmail.frame(0.0);

    assert!(rt_gmail.state.selected_is_gmail_trash());
    assert!(rt_gmail.find("trash").is_none(), "Gmail Trash must hide Delete forever button");
    let cmds_gmail = crate::palette::commands(&rt_gmail.state);
    assert!(!cmds_gmail.iter().any(|c| c.cmd == crate::palette::Cmd::Delete), "Palette must hide Delete forever for Gmail Trash");
    rt_gmail.state.delete();
    assert_eq!(rt_gmail.state.items.len(), 2, "delete() in Gmail Trash must not remove/expunge the Gmail message");
    assert_eq!(rt_gmail.state.fx.toast.as_ref().map(|t| t.text.as_str()), Some("Gmail empties Trash after 30 days"));

    // 2. Selecting the IMAP message in Trash restores Delete forever in both toolbar and palette.
    rt_gmail.update(|s, _| s.selected = Some(1));
    rt_gmail.frame(1.0 / 60.0);
    assert!(!rt_gmail.state.selected_is_gmail_trash());
    assert!(rt_gmail.find("trash").is_some(), "IMAP Trash keeps Delete forever button");
    assert!(help_of(&rt_gmail, "trash").contains("Delete forever"));
    let cmds_imap = crate::palette::commands(&rt_gmail.state);
    assert!(cmds_imap.iter().any(|c| c.cmd == crate::palette::Cmd::Delete && c.title == "Delete forever"));
}
