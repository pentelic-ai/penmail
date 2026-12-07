//! The undo toast after a triage action, after the canvas `Toast` in "Motion · 02 Inbox triage":
//! "Archived · Stripe   Undo ⌘Z   5s", bottom centre. It rises 8 pt into place 140 ms after the
//! row starts leaving (`arch-toast`), and drops 8 pt as it goes.

use rune::{El, el, icon, row, text};

use crate::icons;
use crate::motion::{self, Enter};
use crate::state::AppState;
use crate::theme::{Ink, mono, sans, size};

pub fn toast(s: &AppState, i: &Ink) -> Option<El> {
    let t = s.fx.toast.as_ref()?;
    // The send toasts take the spot while they show in the inbox.
    if s.settings.is_none() && (s.pending.is_some() || s.outcome.is_some()) {
        return None;
    }
    if !t.undoable {
        let accent = if t.text.contains("Plus") { i.success } else { i.muted };
        let body = row()
            .key(format!("info-toast-{}", t.seq))
            .role("status")
            .label(t.text.clone())
            .h(40.0)
            .pl(14.0)
            .pr(16.0)
            .gap(10.0)
            .center_y()
            .fill(i.surface)
            .border(1.0, i.border_strong)
            .shadow(12.0, 32.0, i.shadow)
            .child(motion::draw_on(icon(&icons::CHECK, 14.0).color(accent).key(format!("info-toast-chk-{}", t.seq))))
            .child(text(t.text.clone()).font(sans(size::SM, 400.0)).color(i.emphasis))
            .enter(motion::rise(8.0), motion::PANE);
        return Some(
            el().key("triage-toast-layer").pin(Some(0.0), None, Some(0.0), Some(40.0)).child(row().w_full().justify_center().child(body)),
        );
    }
    let left = (t.until - s.now_secs()).clamp(0, motion::TOAST_SECS);
    let undo = crate::ui::tooltip::cmd(
        row()
            .key("toast-undo")
            .role("button")
            .label("Undo")
            .focusable(true)
            .h(24.0)
            .px(6.0)
            .center_y()
            .hover_fill(i.hover)
            .press_scale(0.96)
            .on_press(|s: &mut AppState| {
                s.undo_last();
            })
            .child(text("Undo ⌘Z").font(sans(size::SM, 500.0)).color(i.accent)),
        &s.keymap,
        crate::keys::Command::Undo,
    );
    let count = row()
        .size(20.0, 20.0)
        .center()
        .radius(10.0)
        .border(1.0, i.border)
        .child(text(format!("{left}s")).font(mono(size::XS)).color(i.muted));
    let body = row()
        .key(format!("triage-toast-{}", t.seq))
        .role("status")
        .label(format!("{}, undo with Command Z", t.text))
        .h(40.0)
        .pl(16.0)
        .pr(12.0)
        .gap(16.0)
        .center_y()
        .fill(i.surface)
        .border(1.0, i.border)
        .shadow(12.0, 32.0, i.shadow)
        .child(text(t.text.clone()).font(sans(size::SM, 400.0)).color(i.emphasis))
        .child(undo)
        .child(count)
        .enter(motion::rise(8.0), motion::PANE)
        .enter_delay(0.14);
    Some(el().key("triage-toast-layer").pin(Some(0.0), None, Some(0.0), Some(40.0)).child(row().w_full().justify_center().child(body)))
}

/// Drops the toast once its time is up and ticks its count. Reports a change only when the
/// shown second changes: a poll that changes nothing would still be an unprompted commit, and
/// those land layout at once (the list closing up after an archive would jump).
pub fn expire(s: &mut AppState, tx: &mut rune::Tx) -> bool {
    let now = s.now_secs();
    let Some(t) = &mut s.fx.toast else { return false };
    let left = t.until - now;
    if left <= 0 {
        s.fx.toast = None;
        return true;
    }
    tx.wake_after_key(rune::WakeKey::new(3), std::time::Duration::from_millis(250));
    if t.shown == left {
        return false;
    }
    t.shown = left;
    true
}
