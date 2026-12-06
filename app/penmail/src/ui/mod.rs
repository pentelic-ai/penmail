//! The views, one module per screen, built from the small parts in [`parts`]. Every screen is
//! drawn after a frame on the Doop canvas `AuTr-Z_6FV`.

pub mod add_account;
pub mod compose;
pub mod encryption;
pub mod inbox;
pub mod limit_sheet;
pub mod move_sheet;
pub mod palette;
pub mod parts;
pub mod settings;
pub mod shortcuts;
pub mod snooze_sheet;
pub mod toast;
pub mod welcome;

use rune::{Cx, El, col};

use crate::state::{AppState, Phase, Sheet};
use crate::theme::Ink;

pub fn view(s: &AppState, cx: &mut Cx<AppState>) -> El {
    // Rune follows System Settings › Accessibility › Reduce motion on its own; this forces it on
    // for headless recordings of the reduced variant.
    if std::env::var_os("PENMAIL_REDUCE_MOTION").is_some() {
        cx.reduced_motion(true);
    }
    let system_dark = cx.system_dark();
    s.record_system_dark(system_dark);
    let i = Ink::for_dark(s.effective_dark(system_dark));
    let screen = match s.phase {
        Phase::Loading => parts::window(&i, "Penmail", None, col().grow(1.0), parts::status_plain(&i, "", "")),
        Phase::Welcome => welcome::welcome(s, &i),
        Phase::Waiting => welcome::waiting(s, &i),
        Phase::Inbox if matches!(s.vault, crate::encryption::Vault::Setup(_)) => encryption::setup(s, &i),
        Phase::Inbox if matches!(s.vault, crate::encryption::Vault::Unlock(_)) => encryption::unlock(s, &i),
        Phase::Inbox if s.settings.is_some() => settings::view(s, &i),
        Phase::Inbox => inbox::inbox(s, cx, &i),
    };
    // Hover fills and colours ease in over `--dur-fast` and out a little slower (motion-05).
    let (hover_in, hover_out) = (crate::motion::out(crate::motion::FAST), crate::motion::out(crate::motion::ROW));
    let mut root = col().key("root").w_full().h_full().fill(i.bg).hover_motion_within(hover_in, hover_out).child(screen);
    // The recovery key and unlock screens come first; sheets wait behind them.
    let inbox = s.phase == Phase::Inbox && !s.vault.needs_screen() && s.settings.is_none();
    if inbox && s.sheet == Some(Sheet::AddAccount) {
        root = root.child(add_account::sheet(s, &i));
    }
    if inbox && s.sheet == Some(Sheet::Move) {
        root = root.child(move_sheet::sheet(s, &i));
    }
    if inbox && s.sheet == Some(Sheet::Snooze) {
        root = root.child(snooze_sheet::sheet(s, &i));
    }
    if inbox {
        if s.compose.is_some() {
            root = root.children(compose::window(s, &i));
        }
        if let Some(t) = compose::toast(s, &i) {
            root = root.child(t);
        }
        if let Some(t) = toast::toast(s, &i) {
            root = root.child(t);
        }
        if s.palette.is_some() {
            root = root.children(palette::palette(s, &i));
        }
        if s.shortcuts {
            root = root.children(shortcuts::sheet(s, &i));
        }
    }
    if s.phase == Phase::Inbox && !s.vault.needs_screen() && s.approval.is_some() {
        root = root.children(encryption::approval_sheet(s, &i));
    }
    if s.limit.is_some() {
        root = root.children(limit_sheet::sheet(s, &i));
    }
    if s.confirm_sign_out {
        root = root.children(limit_sheet::sign_out_sheet(s, &i));
    }
    root
}
