//! Compose UI: separate native window, floating overlay, fullscreen focus mode, docked inline
//! reply/forward, minimized draft pills, and undo-send / outcome toasts.

mod inline;
mod parts;
mod popovers;
mod window;

use rune::{Cx, El, Key, KeyEvent, Tx, col, el, icon, row, text};

use crate::compose::{ComposeSurface, Outcome, RecipientField};
use crate::icons;
use crate::motion::{self, Enter};
use crate::state::AppState;
use crate::theme::{Ink, mono, sans, size};
use crate::ui::parts::{self as ui_parts, Size, Tone};

pub use inline::inline_reply_slot;
pub use window::{docked_pills, focus_canvas, focus_status, focus_titlebar, send_states_board};

/// Renders the compose overlay (floating window or fallback fullscreen Focus mode) inside the
/// primary window when compose is active and not hosted in a detached native window or inline in
/// the inbox shell. Two root children (scrim and layer, see [`motion::overlay`]) so each plays
/// its own exit; empty when hidden.
pub fn window(s: &AppState, i: &Ink, focus_inline: bool) -> Vec<El> {
    let Some(c) = s.compose.as_ref() else { return Vec::new() };
    if !window::should_render_overlay(c) {
        return Vec::new();
    }
    match c.surface {
        ComposeSurface::Focus if focus_inline => Vec::new(),
        ComposeSurface::Focus => vec![window::focus_window(s, i, c)],
        ComposeSurface::Window => window::floating_window(s, i, c).into(),
        ComposeSurface::Inline => Vec::new(),
    }
}

/// Anchored From identity picker for the docked inline reply composer (`reading-02` / `08`),
/// mounted at the window root so it floats over the message above `"compose-from"`.
pub fn inline_from_menu(s: &AppState, i: &Ink) -> Option<El> {
    let c = s.compose.as_ref().filter(|c| c.surface == ComposeSurface::Inline && c.from_open)?;
    Some(popovers::from_menu(i, c, true))
}

/// View function for the detached secondary native Compose window (`SharedWindowSpec<AppState>`).
pub fn standalone_window_view(s: &AppState, cx: &mut Cx<AppState>) -> El {
    if std::env::var_os("PENMAIL_REDUCE_MOTION").is_some() {
        cx.reduced_motion(true);
    }
    let zoom = s.effective_zoom(cx.system_text_scale());
    cx.zoom(zoom);
    let increased_contrast = crate::theme::effective_increased_contrast(cx.system_increased_contrast());
    let i = Ink::resolve(s.effective_dark(cx.system_dark()), increased_contrast);
    cx.help_look(crate::ui::tooltip::look(&i, false));
    let Some(c) = s.compose.as_ref() else {
        return col().w_full().h_full().fill(i.bg);
    };
    let (hover_in, hover_out) = (motion::out(motion::FAST), motion::out(motion::ROW));
    motion::with_idle_loops(!cx.is_reduced_motion(), || {
        col()
            .key("compose-standalone-root")
            .w_full()
            .h_full()
            .fill(i.surface)
            .hover_motion_within(hover_in, hover_out)
            .child(window::standalone_window(s, &i, c))
    })
}

/// Top-level key handler for the detached secondary native Compose window.
pub fn standalone_window_key(s: &mut AppState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    compose_key(s, ev, tx)
}

/// Called when the user closes the detached native Compose window via its traffic light or ⌘W.
pub fn on_standalone_close(s: &mut AppState, _tx: &mut Tx) {
    s.compose_window = None;
    if s.compose.as_ref().is_some_and(|c| c.window_detached) {
        s.save_draft();
        s.compose = None;
    }
}

/// Syncs recipient autocomplete suggestions whenever the user edits To/Cc/Bcc (called from `poll`).
pub fn sync_autocomplete(s: &mut AppState) -> bool {
    let Some(c) = s.compose.as_ref() else { return false };
    let candidates =
        [(RecipientField::To, c.to.text.as_str()), (RecipientField::Cc, c.cc.text.as_str()), (RecipientField::Bcc, c.bcc.text.as_str())];
    let active = candidates.iter().find(|(_, t)| !t.trim().is_empty()).map(|&(f, t)| (f, t.trim().to_owned()));
    if active == c.autocomplete_synced {
        return false;
    }
    let contacts = s.contacts.clone();
    let accounts = s.accounts.clone();
    let acct_prefs = s.prefs.account_prefs.clone();
    if let Some(c) = s.compose.as_mut() {
        c.autocomplete_synced = active.clone();
        match active {
            Some((field, _)) => c.update_autocomplete_with(field, &contacts, &accounts, |a| {
                acct_prefs.get(&crate::rules::mailbox_key(a)).and_then(|p| p.provider_choice)
            }),
            None => c.autocomplete = None,
        }
        return true;
    }
    false
}

/// Keys inside the compose body editor: handles `;` template trigger, `Tab` jump to next
/// `{{variable}}`, plus all shared compose shortcuts.
pub(super) fn body_key(s: &mut AppState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if ev.mods.cmd {
        return compose_key(s, ev, tx);
    }
    if ev.key == Key::Escape {
        return compose_key(s, ev, tx);
    }
    if ev.key == Key::Tab && !ev.mods.shift && !ev.mods.ctrl && !ev.mods.alt {
        if let Some(c) = s.compose.as_mut()
            && c.jump_next_variable()
        {
            return true;
        }
        return false;
    }
    if let Key::Text(ref t) = ev.key
        && t == ";"
        && !ev.mods.ctrl
        && !ev.mods.alt
    {
        let trigger_pos = s.compose.as_ref().and_then(|c| {
            let pos = c.body.anchor.min(c.body.focus).min(c.body.text.len());
            let prev_ok = pos == 0 || c.body.text[..pos].chars().next_back().is_some_and(|ch| ch.is_whitespace());
            prev_ok.then_some(pos)
        });
        if let Some(pos) = trigger_pos {
            if let Some(c) = s.compose.as_mut() {
                let mut next = c.body.text.clone();
                let end = c.body.anchor.max(c.body.focus).min(next.len());
                next.replace_range(pos..end, ";");
                c.body = rune::TextEdit::new(next).with_return_inserts_newline(true);
                c.body.set_caret(pos + 1);
            }
            s.open_templates(Some(pos));
            return true;
        }
    }
    false
}

/// Keys handled inside compose fields and popovers (`⌘Enter`, `⌘⇧M`, `⌘⇧L`, `⌘⇧T`, `Escape`, From `1-9`).
pub fn compose_key(s: &mut AppState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(c) = s.compose.as_ref() else { return false };

    if ev.mods.cmd && matches!(ev.key, Key::Enter) {
        if c.later_open {
            let off = s.snooze_offset();
            if let Some(c) = s.compose.as_mut() {
                c.schedule.sync_time_from_input();
            }
            if let Some(at) = s.compose.as_ref().and_then(|c| c.schedule.selected_timestamp(off)) {
                s.send_later(at);
            }
        } else {
            s.send_compose();
        }
        return true;
    }

    if ev.mods.cmd
        && ev.mods.shift
        && let Key::Text(ref t) = ev.key
    {
        match t.to_ascii_lowercase().as_str() {
            "m" => {
                parts::toggle_markdown(s);
                return true;
            }
            "l" => {
                let now = s.now_secs();
                let off = s.snooze_offset();
                let contacts = s.contacts.clone();
                if let Some(c) = s.compose.as_mut() {
                    c.later_open = !c.later_open;
                    if c.later_open {
                        c.from_open = false;
                        c.templates.open = false;
                        c.autocomplete = None;
                        c.refresh_schedule(now, off, &contacts);
                    }
                }
                return true;
            }
            "t" => {
                let already = s.compose.as_ref().is_some_and(|c| c.templates.open);
                if already {
                    if let Some(c) = s.compose.as_mut() {
                        c.templates.managing = !c.templates.managing;
                    }
                } else {
                    s.open_templates(None);
                }
                return true;
            }
            _ => {}
        }
    }

    if c.from_open {
        match &ev.key {
            Key::Escape => {
                if let Some(c) = s.compose.as_mut() {
                    c.from_open = false;
                }
                return true;
            }
            Key::Text(t) => {
                if let Some(d) = t.chars().next().filter(|d| ('1'..='9').contains(d))
                    && t.len() == 1
                {
                    s.pick_compose_from((d as u8 - b'1') as usize);
                    return true;
                }
            }
            _ => {}
        }
    }

    if c.templates.open && ev.key == Key::Escape {
        if let Some(c) = s.compose.as_mut() {
            c.templates.open = false;
            c.templates.managing = false;
        }
        return true;
    }

    if c.autocomplete.is_some() && ev.key == Key::Escape {
        if let Some(c) = s.compose.as_mut() {
            c.autocomplete = None;
        }
        return true;
    }

    if c.later_open && ev.key == Key::Escape {
        if let Some(c) = s.compose.as_mut() {
            c.later_open = false;
        }
        return true;
    }

    if c.sig_open && ev.key == Key::Escape {
        if let Some(c) = s.compose.as_mut() {
            c.sig_open = false;
        }
        return true;
    }

    if ev.key == Key::Escape {
        let is_focus = s.compose.as_ref().is_some_and(|c| c.surface == ComposeSurface::Focus);
        if is_focus {
            s.minimize_compose();
        } else {
            s.close_compose();
        }
        tx.blur();
        return true;
    }

    false
}

/// The bottom-centre toast: undo-send countdown with draining 2 pt accent hairline, sent confirmation,
/// or send failure with Retry / Open draft.
pub fn toast(s: &AppState, i: &Ink) -> Option<El> {
    let (left_pin, bottom) = if s.sending_inline.is_some() {
        (640.0, 90.0)
    } else if s.selected_item().is_some() {
        (640.0, 98.0)
    } else {
        (0.0, 40.0)
    };

    if let Some(p) = &s.pending {
        let left = (p.send_at - s.now_secs()).max(0);
        let dur = p.duration.max(1);
        let frac = (left as f32 / dur as f32).clamp(0.0, 1.0);
        let toast_w = 360.0_f32;
        let card = col()
            .key("undo-toast")
            .role("status")
            .label(format!("Sent as {}, {left} seconds to undo", p.from))
            .min_w(toast_w)
            .fill(i.surface)
            .border(1.0, i.border_strong)
            .shadow(12.0, 32.0, i.shadow)
            .enter(motion::rise(8.0), motion::PANE)
            .child(
                row()
                    .w_full()
                    .h(38.0)
                    .pl(16.0)
                    .pr(12.0)
                    .gap(16.0)
                    .center_y()
                    .child(text(format!("Sent as {}", p.from)).font(sans(size::SM, 400.0)).color(i.emphasis).grow(1.0))
                    .child(crate::ui::tooltip::cmd_label(
                        row()
                            .key("undo-send")
                            .role("button")
                            .label("Undo send")
                            .focusable(true)
                            .press_scale(0.96)
                            .on_press(|s: &mut AppState| {
                                s.undo_send();
                            })
                            .child(text("Undo send").font(sans(size::SM, 500.0)).color(i.accent)),
                        &s.keymap,
                        "Undo send",
                        crate::keys::Command::Undo,
                    ))
                    // `ring-drain`: the arc round the count drains with the undo window; the count
                    // rolls each second.
                    .child(
                        row()
                            .key("undo-ring")
                            .size(24.0, 24.0)
                            .center()
                            .child(motion::ring(24.0, frac, i.border, i.accent).pin(Some(0.0), Some(0.0), None, None))
                            .child(
                                text(left.to_string())
                                    .key(format!("undo-left-{left}"))
                                    .font(mono(size::XS))
                                    .color(i.text)
                                    .enter(rune::Transition::roll(rune::Edge::Bottom), motion::FAST),
                            ),
                    ),
            )
            .child(row().w_full().h(2.0).fill(i.subtle).child(el().h_full().w(toast_w * frac).fill(i.accent)));
        return Some(row().pin(Some(left_pin), None, Some(0.0), Some(bottom)).justify_center().child(card));
    }

    let out = s.outcome.as_ref()?;
    let card = match out {
        Outcome::Sent { from } => row()
            .key("sent-toast")
            .role("status")
            .label(format!("Sent from {from}"))
            .h(40.0)
            .pl(16.0)
            .pr(12.0)
            .gap(12.0)
            .center_y()
            .fill(i.surface)
            .border(1.0, i.border)
            .shadow(12.0, 32.0, i.shadow)
            .enter(motion::rise(8.0), motion::PANE)
            // `chk`: the tick draws on as the sent toast lands.
            .child(motion::draw_on(icon(&icons::CHECK, 14.0).color(i.success).key("sent-check")))
            .child(text(format!("Sent as {from}")).font(sans(size::SM, 400.0)).color(i.emphasis))
            .child(
                row()
                    .key("dismiss-toast")
                    .role("button")
                    .label("Dismiss")
                    .help("Dismiss")
                    .focusable(true)
                    .size(24.0, 24.0)
                    .center()
                    .hover_fill(i.hover)
                    .on_press(|s: &mut AppState| s.outcome = None)
                    .child(icon(&icons::CLOSE, 12.0).color(i.icon)),
            ),
        Outcome::Failed { from, error } => {
            let acct = s.accounts.iter().find(|a| a.email.eq_ignore_ascii_case(from));
            let provider = acct.map(crate::system::provider_short_name);
            let friendly = crate::system::friendly_provider_error(provider.as_deref(), error);
            let reconnect_id = friendly.reconnect.then(|| acct.map(|a| a.id.clone())).flatten();
            let mut bar = row()
                .key("failed-toast")
                .role("alert")
                .label(friendly.summary.clone())
                .max_w(720.0)
                .min_h(40.0)
                .pl(16.0)
                .pr(12.0)
                .py(6.0)
                .gap(10.0)
                .center_y()
                .fill(i.surface)
                .border(1.0, i.danger)
                .shadow(12.0, 32.0, i.shadow)
                .enter(motion::rise(8.0), motion::PANE)
                .child(icon(&icons::ALERT, 14.0).color(i.danger))
                .child(text(friendly.summary).font(sans(size::SM, 400.0)).color(i.emphasis).min_w(0.0).truncate());
            if let Some(aid) = reconnect_id {
                bar = bar
                    .child(ui_parts::button(i, "failed-toast-reconnect", "Reconnect", None, Tone::Danger, Size::Sm).on_press(
                        move |s: &mut AppState| {
                            s.outcome = None;
                            s.open_reauth(&aid);
                        },
                    ))
                    .child(ui_parts::button(i, "retry-send", "Open draft", None, Tone::Ghost, Size::Sm).on_press(AppState::retry_failed));
            } else {
                bar = bar
                    .child(ui_parts::button(i, "retry-send", "Open draft", None, Tone::Danger, Size::Sm).on_press(AppState::retry_failed));
            }
            bar.child(
                row()
                    .key("dismiss-toast")
                    .role("button")
                    .label("Dismiss")
                    .help("Dismiss")
                    .focusable(true)
                    .size(24.0, 24.0)
                    .center()
                    .hover_fill(i.hover)
                    .on_press(|s: &mut AppState| s.outcome = None)
                    .child(icon(&icons::CLOSE, 12.0).color(i.icon)),
            )
        }
    };
    Some(row().pin(Some(left_pin), None, Some(0.0), Some(bottom)).justify_center().child(card))
}
