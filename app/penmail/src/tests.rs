//! UI behaviour, run headless on Rune's `Runtime` with the sample inbox.

use rune::{Env, Key, KeyEvent, Mods, Runtime};

use crate::state::{AppState, Phase, ProviderChoice, Sheet};

fn rt(setup: fn(&mut AppState)) -> Runtime<AppState> {
    let mut s = AppState::new();
    setup(&mut s);
    let mut rt = Runtime::new(s, crate::ui::view, (1440.0, 900.0), Env { system_dark: true, scale: 2.0 });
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
    // Gmail can't be chosen.
    click(&mut rt, "provider-5");
    assert_ne!(rt.state.add.choice, ProviderChoice::Gmail);
    click(&mut rt, "provider-0");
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
