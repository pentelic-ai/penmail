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
pub mod welcome;

use rune::{Cx, El, col};

use crate::state::{AppState, Phase, Sheet};
use crate::theme::ink;

pub fn view(s: &AppState, cx: &mut Cx<AppState>) -> El {
    let i = ink();
    let screen = match s.phase {
        Phase::Loading => parts::window(&i, "Penmail", None, col().grow(1.0), parts::status_plain(&i, "", "")),
        Phase::Welcome => welcome::welcome(s, &i),
        Phase::Waiting => welcome::waiting(s, &i),
        Phase::Inbox if matches!(s.vault, crate::encryption::Vault::Setup(_)) => encryption::setup(s, &i),
        Phase::Inbox if matches!(s.vault, crate::encryption::Vault::Unlock(_)) => encryption::unlock(s, &i),
        Phase::Inbox if s.settings.is_some() => settings::view(s, &i),
        Phase::Inbox => inbox::inbox(s, cx, &i),
    };
    let mut root = col().key("root").w_full().h_full().fill(i.bg).child(screen);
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
            root = root.child(compose::window(s, &i));
        }
        if let Some(t) = compose::toast(s, &i) {
            root = root.child(t);
        }
        if s.palette.is_some() {
            root = root.child(palette::palette(s, &i));
        }
        if s.shortcuts {
            root = root.child(shortcuts::sheet(s, &i));
        }
    }
    if s.phase == Phase::Inbox && !s.vault.needs_screen() && s.approval.is_some() {
        root = root.child(encryption::approval_sheet(s, &i));
    }
    if s.limit.is_some() {
        root = root.child(limit_sheet::sheet(s, &i));
    }
    if s.confirm_sign_out {
        root = root.child(limit_sheet::sign_out_sheet(s, &i));
    }
    root
}
