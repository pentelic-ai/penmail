//! Return in a rune-kit `TextArea`: found while scripting the compose window. rune-edit's
//! multi-line editor treats plain Return in a paragraph as *submit* (a chat composer); only
//! Shift/Option+Return inserts a line break. These tests pin that behaviour and prove the
//! spike's `on_key_preview` workaround gives mail-style Return.

use rune::{Env, Key, KeyEvent, Mods, Runtime, TextEdit, Tx, col};
use rune_kit::{Kit, TextArea};

struct S {
    body: TextEdit,
    workaround: bool,
}

fn view(s: &S, _: &mut rune::Cx<S>) -> rune::El {
    let k = Kit::neutral(true);
    let mut area = TextArea::new(&s.body).plain().width(None).rows(6).on_edit(|s: &mut S| &mut s.body);
    if s.workaround {
        area = area.on_key_preview(|s: &mut S, ev: &KeyEvent, _: &mut Tx| {
            if ev.key == Key::Enter && !ev.mods.cmd && !ev.mods.shift && !ev.mods.alt && s.body.preedit().is_none() {
                s.body.key(&KeyEvent { key: Key::Enter, mods: Mods { alt: true, ..Mods::default() } }, None);
                return true;
            }
            false
        });
    }
    col().w_full().h_full().child(area.build(&k).key("body"))
}

fn run(workaround: bool) -> String {
    let mut rt = Runtime::new(S { body: TextEdit::new("Hello"), workaround }, view, (400.0, 300.0), Env { system_dark: true, scale: 2.0 });
    rt.frame(0.0);
    let (x, y) = rt.find("body").expect("body");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1.0 / 60.0);
    let end = rt.state.body.text.len();
    rt.state.body.set_caret(end);
    for key in [Key::Text("a".into()), Key::Enter, Key::Text("b".into())] {
        rt.key(KeyEvent { key, mods: Mods::default() });
        rt.frame(1.0 / 60.0);
    }
    rt.state.body.text.clone()
}

#[test]
fn stock_textarea_return_does_not_break_the_line() {
    assert_eq!(run(false), "Helloab", "rune-edit: plain Return submits in a paragraph");
}

#[test]
fn workaround_return_breaks_the_line() {
    assert_eq!(run(true), "Helloa\nb");
}
