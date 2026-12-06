//! The compose window over the inbox, after "Compose · 01 New Window" (`compose-01`) and the
//! From picker in "Reading · 02 Reply Identity": a 760 pt panel with From / To / Cc / Subject
//! rows, the body, and a bottom bar with Send ⌘↵. Also the undo-send toast after "Compose · 06
//! Send States" (06 undo countdown, 07 failed).
//!
//! The body is a Rune TextArea with `return_inserts_newline(true)`: Return breaks lines and ⌘Return
//! sends. docs/compose-body.md has the plan for a native NSTextView island.

use rune::{Align, El, Key, KeyEvent, Side, TextEdit, Tx, col, el, icon, row, text, text_input};

use crate::compose::{Compose, Outcome, UNDO_SECS};
use crate::icons;
use crate::motion::Enter;
use crate::state::AppState;
use crate::theme::{Ink, mono, sans, size};
use crate::ui::parts::{Size, Tone, account_dot, button, icon_button, kbd, label};

const W: f32 = 760.0;
const ROW_H: f32 = 44.0;
const LABEL_W: f32 = 68.0;

fn field_row(i: &Ink, name: &str, content: El) -> El {
    row()
        .w_full()
        .min_h(ROW_H)
        .px(20.0)
        .gap(12.0)
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(label(name, i.muted).w(LABEL_W))
        .child(content.grow(1.0).min_w(0.0))
}

fn line_input(
    i: &Ink,
    key: &str,
    label_text: &str,
    edit: &TextEdit,
    placeholder: &str,
    font: rune::TextStyle,
    access: fn(&mut AppState) -> &mut TextEdit,
) -> El {
    text_input(edit, font)
        .single_line()
        .key(key)
        .label(label_text)
        .placeholder(placeholder, i.icon)
        .caret_color(i.accent)
        .color(i.ink)
        .w_full()
        .py(6.0)
        .on_edit(access)
        .on_input_key(compose_key)
}

fn from_pill(i: &Ink, c: &Compose) -> El {
    let Some(ch) = c.choice() else { return text("No mailbox to send from").font(sans(size::SM, 400.0)).color(i.danger) };
    let mut r = row()
        .key("compose-from")
        .role("button")
        .label(format!("From {}", ch.address.email))
        .focusable(true)
        .h(28.0)
        .px(10.0)
        .gap(8.0)
        .center_y()
        .fill(i.subtle)
        .border(1.0, if c.from_open { i.accent } else { i.border })
        .hover_fill(i.hover)
        .on_press(|s: &mut AppState| {
            if let Some(c) = s.compose.as_mut() {
                c.from_open = !c.from_open;
            }
        })
        // `dot-crossfade`: the account dot's colour cross-fades to the new identity's hue.
        .child(account_dot(ch.color, 8.0).key("from-dot").motion(crate::motion::spring(crate::motion::ROW)))
        // `slot-roll`: the address rolls through a clipped slot, up when picking a later
        // identity and down for an earlier one (`sig-roll` will follow it once signatures land).
        .child(
            row()
                .key("from-slot")
                .h(20.0)
                .center_y()
                .clip_soft(0.0)
                .animate_layout()
                .frame_motion(crate::motion::spring(crate::motion::ROW))
                .child_exit(rune::Transition::roll(if c.from_dir < 0 { rune::Edge::Bottom } else { rune::Edge::Top }))
                .child(
                    text(ch.address.email.clone())
                        .key(format!("from-{}", c.from))
                        .font(mono(size::SM))
                        .color(i.ink)
                        .transition(rune::Transition::roll(if c.from_dir < 0 { rune::Edge::Top } else { rune::Edge::Bottom }))
                        .transition_motion(crate::motion::out(crate::motion::ROW), crate::motion::out(crate::motion::ROW)),
                ),
        )
        .child(icon(&icons::CHEVRON_RIGHT, 12.0).color(i.icon).icon_rotation(if c.from_open { std::f32::consts::FRAC_PI_2 } else { 0.0 }));
    if c.choices.len() < 2 {
        r = r.disabled(true);
    }
    let note = match &c.received_on {
        Some(addr) if addr.eq_ignore_ascii_case(&ch.address.email) => "matched to where it landed".to_owned(),
        Some(addr) => format!("received on {addr}"),
        None => String::new(),
    };
    row().w_full().gap(12.0).center_y().child(r).child(el().grow(1.0)).child(text(note).font(mono(size::XS)).color(i.muted).truncate())
}

/// The identity list under the From pill (keys 1–9 pick).
/// The send-later menu (Plus): the snooze presets as send times, and where it will be held.
fn later_menu(s: &AppState, i: &Ink) -> El {
    let mut presets = crate::snooze::presets(s.now_secs(), s.snooze_offset());
    // Debug builds: `PENMAIL_SEND_LATER_SECS=n` adds an "In n seconds" choice for live tests.
    if cfg!(debug_assertions)
        && let Some(n) = std::env::var("PENMAIL_SEND_LATER_SECS").ok().and_then(|v| v.parse::<i64>().ok())
    {
        presets.insert(0, crate::snooze::Preset { label: "In a moment (test)", when: format!("+{n}s"), until: s.now_secs() + n });
    }
    let plus =
        s.me.as_ref().is_some_and(|m| m.is_plus()) || (cfg!(debug_assertions) && std::env::var_os("PENMAIL_SEND_LATER_SECS").is_some());
    let mut list = col()
        .key("compose-later-menu")
        .role("listbox")
        .label("Send later")
        .w(340.0)
        .fill(i.surface)
        .border(1.0, i.border_strong)
        .shadow(12.0, 32.0, i.shadow)
        .anchored("compose-later", Side::Top, Align::End, 4.0)
        .child(
            row()
                .w_full()
                .h(32.0)
                .px(14.0)
                .center_y()
                .justify_between()
                .fill(i.subtle)
                .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                .child(label("Send later", i.muted))
                .child(if plus {
                    label("esc", i.icon)
                } else {
                    row().h(18.0).px(6.0).center().border(1.0, i.accent).child(text("Plus").font(mono(size::XS)).color(i.accent))
                }),
        );
    for (n, p) in presets.into_iter().enumerate() {
        let at = p.until;
        list = list.child(
            row()
                .key(format!("later-{n}"))
                .role("option")
                .label(format!("{}, {}", p.label, p.when))
                .focusable(true)
                .w_full()
                .h(32.0)
                .px(14.0)
                .gap(10.0)
                .center_y()
                .hover_fill(i.hover)
                .on_press(move |s: &mut AppState| s.send_later(at))
                .child(icon(&icons::CLOCK, 14.0).color(i.icon))
                .child(text(p.label).font(sans(size::SM, 400.0)).color(i.ink).grow(1.0))
                .child(text(p.when).font(mono(size::XS)).color(i.muted)),
        );
    }
    let note = if s.compose_provider_holds() {
        "Your provider holds it and sends it on time, even with this Mac off."
    } else {
        "IMAP can't hold mail for later: Penmail sends it at that time, so leave Penmail running (it catches up when it next opens)."
    };
    list.child(
        col()
            .w_full()
            .px(14.0)
            .py(10.0)
            .fill(i.subtle)
            .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
            .child(text(note).font(sans(size::XS, 400.0).lh(16.0)).color(i.muted).wrap().w(312.0)),
    )
}

/// The follow-up reminder picker (Plus, lead decision 6): "remind me if no reply in N days".
fn follow_up_menu(s: &AppState, i: &Ink, c: &Compose) -> El {
    let plus = s.me.as_ref().is_some_and(|m| m.is_plus());
    let mut list = col()
        .key("compose-follow-up-menu")
        .role("listbox")
        .label("Follow-up reminder")
        .w(300.0)
        .fill(i.bg)
        .border(1.0, i.border_strong)
        .shadow(16.0, 40.0, i.shadow)
        .anchored("compose-follow-up", Side::Top, Align::End, 12.0)
        .child(
            row()
                .w_full()
                .h(32.0)
                .px(14.0)
                .center_y()
                .justify_between()
                .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                .child(label("Remind if no reply", i.muted))
                .child(if plus {
                    label("esc", i.icon)
                } else {
                    row().h(18.0).px(6.0).center().border(1.0, i.accent).child(text("Plus").font(mono(size::XS)).color(i.accent))
                }),
        );
    let choices: &[(Option<u32>, &str, &str)] = &[
        (None, "Off", ""),
        (Some(1), "If no reply in 1 day", "24h"),
        (Some(2), "If no reply in 2 days", "2d"),
        (Some(3), "If no reply in 3 days", "3d"),
        (Some(5), "If no reply in 5 days", "5d"),
        (Some(7), "If no reply in 7 days", "1w"),
        (Some(14), "If no reply in 14 days", "2w"),
    ];
    for (n, &(days, title, detail)) in choices.iter().enumerate() {
        let active = c.follow_up_days == days;
        let ic = if days.is_none() { &icons::MINUS } else { &icons::BELL };
        list = list.child(
            row()
                .key(format!("follow-up-opt-{n}"))
                .role("option")
                .label(title)
                .focusable(true)
                .w_full()
                .h(30.0)
                .px(14.0)
                .gap(10.0)
                .center_y()
                .fill(if active { i.accent_soft } else { rune::Color::TRANSPARENT })
                .hover_fill(if active { i.accent_soft } else { i.hover })
                .border_sides([0.0, 0.0, 0.0, 2.0], if active { i.accent } else { rune::Color::TRANSPARENT })
                .on_press(move |s: &mut AppState| s.set_compose_follow_up(days))
                .child(icon(ic, 14.0).color(if active { i.accent } else { i.muted }))
                .child(text(title).font(sans(size::SM, 400.0)).color(if active { i.ink } else { i.emphasis }).grow(1.0))
                .child(text(detail).font(mono(size::XS)).color(i.muted)),
        );
    }
    list.child(
        col().w_full().px(14.0).py(10.0).border_sides([1.0, 0.0, 0.0, 0.0], i.border).child(
            text("Resurfaces unread in your inbox if nobody replies by then. Cancels automatically when a reply lands.")
                .font(sans(size::XS, 400.0).lh(16.0))
                .color(i.muted)
                .wrap()
                .w(272.0),
        ),
    )
}

fn from_menu(i: &Ink, c: &Compose) -> El {
    let mut list = col()
        .key("compose-from-menu")
        .role("listbox")
        .label("Send from")
        .w(520.0)
        .fill(i.surface)
        .border(1.0, i.border_strong)
        .shadow(12.0, 32.0, i.shadow)
        .anchored("compose-from", Side::Bottom, Align::Start, 4.0)
        .child(
            row()
                .w_full()
                .h(32.0)
                .px(14.0)
                .center_y()
                .justify_between()
                .fill(i.subtle)
                .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                .child(label(format!("Send from · {} identities", c.choices.len()), i.muted))
                .child(label("Keys 1-9", i.icon)),
        );
    for (n, ch) in c.choices.iter().enumerate() {
        let on = n == c.from;
        let here = c.received_on.as_deref().is_some_and(|r| r.eq_ignore_ascii_case(&ch.address.email));
        let mut r = row()
            .key(format!("compose-from-{n}"))
            .role("option")
            .label(ch.address.email.clone())
            .focusable(true)
            .w_full()
            .h(32.0)
            .px(14.0)
            .gap(10.0)
            .center_y()
            .fill(if on { i.accent_soft } else { rune::Color::TRANSPARENT })
            .hover_fill(if on { i.accent_soft } else { i.hover })
            .on_press(move |s: &mut AppState| pick_from(s, n))
            .child(account_dot(ch.color, 8.0))
            .child(text(ch.address.email.clone()).font(mono(size::SM)).color(i.ink).truncate());
        if here {
            r = r.child(
                row()
                    .px(6.0)
                    .fill(if on { i.surface } else { i.subtle })
                    .border(1.0, i.border_strong)
                    .child(text("Received here").font(mono(size::XS)).color(i.accent)),
            );
        }
        r = r.child(el().grow(1.0)).child(text(ch.detail.clone()).font(sans(size::XS, 400.0)).color(i.muted).truncate());
        if on {
            r = r.child(icon(&icons::CHECK, 14.0).color(i.accent));
        }
        if n < 9 {
            r = r.child(kbd(i, &(n + 1).to_string()));
        }
        list = list.child(r);
    }
    if let Some(addr) = &c.received_on {
        list = list.child(
            row()
                .w_full()
                .px(14.0)
                .py(10.0)
                .gap(8.0)
                .fill(i.subtle)
                .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
                .child(icon(&icons::ALERT, 14.0).color(i.icon))
                .child(
                    text(format!("Penmail picked this because the message was sent to {addr}"))
                        .font(sans(size::XS, 400.0))
                        .color(i.text)
                        .wrap()
                        .grow(1.0),
                ),
        );
    }
    list
}

fn pick_from(s: &mut AppState, n: usize) {
    if let Some(c) = s.compose.as_mut()
        && n < c.choices.len()
    {
        c.from_dir = (n as i32 - c.from as i32).signum() as i8;
        if n != c.from {
            s.fx.haptics.push(crate::motion::haptic::FROM_STEP);
        }
        c.from = n;
        c.from_open = false;
    }
}

/// Keys anywhere in the compose window: ⌘Return sends, Escape closes the From menu or the
/// window (keeping the draft), 1–9 pick a From address while its menu is open.
fn compose_key(s: &mut AppState, ev: &KeyEvent, _: &mut Tx) -> bool {
    if ev.key == Key::Enter && ev.mods.cmd {
        s.send_compose();
        return true;
    }
    let Some(c) = s.compose.as_mut() else { return false };
    if c.from_open {
        match &ev.key {
            Key::Escape => {
                c.from_open = false;
                return true;
            }
            Key::Text(t) if !ev.mods.cmd => {
                if let Ok(n @ 1..=9) = t.parse::<usize>() {
                    pick_from(s, n - 1);
                    return true;
                }
            }
            _ => {}
        }
    }
    if ev.is_command('s') {
        s.save_draft();
        return true;
    }
    false
}

pub fn window(s: &AppState, i: &Ink) -> [El; 2] {
    let Some(c) = &s.compose else { return [el(), el()] };
    let head = row()
        .key("compose-titlebar")
        .h(38.0)
        .w_full()
        .px(12.0)
        .center_y()
        .fill(i.bg)
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(
            row().grow(1.0).child(icon_button(i, "compose-close", "Close and keep draft", &icons::CLOSE).on_press(AppState::close_compose)),
        )
        .child(label(c.title(), i.muted))
        .child(
            row()
                .grow(1.0)
                .justify_end()
                .child(icon_button(i, "compose-discard", "Discard draft", &icons::TRASH).on_press(AppState::discard_compose)),
        );
    let cc_toggle = row()
        .key("compose-show-cc")
        .role("button")
        .label("Cc and Bcc")
        .focusable(true)
        .h(24.0)
        .px(8.0)
        .center()
        .border(1.0, i.border)
        .hover_fill(i.hover)
        .on_press(|s: &mut AppState| {
            if let Some(c) = s.compose.as_mut() {
                c.show_cc = !c.show_cc;
            }
        })
        .child(text("Cc Bcc").font(mono(size::XS)).color(i.text));
    let mut fields = col().w_full().child(field_row(i, "From", from_pill(i, c))).child(field_row(
        i,
        "To",
        row()
            .w_full()
            .gap(8.0)
            .center_y()
            .child(
                line_input(i, "compose-to", "To", &c.to, "Name <address>, …", sans(size::MD, 400.0), |s| {
                    &mut s.compose.as_mut().expect("compose").to
                })
                .grow(1.0),
            )
            .child(if c.show_cc { el() } else { cc_toggle }),
    ));
    if c.show_cc {
        fields = fields
            .child(field_row(
                i,
                "Cc",
                line_input(i, "compose-cc", "Cc", &c.cc, "", sans(size::MD, 400.0), |s| &mut s.compose.as_mut().expect("compose").cc),
            ))
            .child(field_row(
                i,
                "Bcc",
                line_input(i, "compose-bcc", "Bcc", &c.bcc, "", sans(size::MD, 400.0), |s| &mut s.compose.as_mut().expect("compose").bcc),
            ));
    }
    fields = fields.child(field_row(
        i,
        "Subject",
        line_input(i, "compose-subject", "Subject", &c.subject, "Subject", mono(size::BASE), |s| {
            &mut s.compose.as_mut().expect("compose").subject
        }),
    ));
    let body = text_input(&c.body, sans(size::BASE, 400.0).lh(24.0))
        .key("compose-body")
        .label("Message")
        .placeholder("Write your message", i.icon)
        .caret_color(i.accent)
        .color(i.emphasis)
        .return_inserts_newline(true)
        .w_full()
        .min_h(260.0)
        .px(20.0)
        .py(16.0)
        .on_edit(|s: &mut AppState| &mut s.compose.as_mut().expect("compose").body)
        .on_submit(|s: &mut AppState, _: &mut Tx| s.send_compose())
        .on_input_key(compose_key);
    let body = col().key("compose-body-scroll").w_full().grow(1.0).min_h(0.0).scroll(rune::ScrollSpec { stick_bottom: false }).child(body);
    let status = match (&c.error, c.saved_at) {
        (Some(e), _) => text(e.clone()).font(mono(size::XS)).color(i.danger).truncate(),
        // `undo-chip-in`: undo send put the draft back.
        (None, _) if c.restored.as_deref().is_some_and(|f| f == c.fingerprint()) => row()
            .key("draft-restored")
            .h(20.0)
            .px(8.0)
            .center_y()
            .fill(i.accent_soft)
            .border(1.0, i.accent)
            .child(text("DRAFT RESTORED").font(mono(size::XS)).color(i.accent))
            .enter(crate::motion::rise(4.0), crate::motion::ROW)
            .enter_delay(0.16),
        (None, Some(_)) if !c.dirty() => text("draft saved on this Mac").font(mono(size::XS)).color(i.muted),
        _ => text("draft · not sent").font(mono(size::XS)).color(i.icon),
    };
    let send = button(i, "compose-send", "Send", Some("⌘ ↵"), Tone::Ink, Size::Sm).on_press(AppState::send_compose);
    let follow_up = match c.follow_up_days {
        Some(days) => row()
            .key("compose-follow-up")
            .role("button")
            .label(format!("Remind if no reply in {days} days"))
            .focusable(true)
            .h(26.0)
            .px(8.0)
            .gap(6.0)
            .center_y()
            .fill(i.accent_soft)
            .border(1.0, i.accent)
            .on_press(|s: &mut AppState| {
                if let Some(c) = s.compose.as_mut() {
                    c.follow_up_open = !c.follow_up_open;
                    c.from_open = false;
                    c.later_open = false;
                }
            })
            .child(icon(&icons::BELL, 13.0).color(i.accent))
            .child(text(format!("No reply · {days}d")).font(mono(size::XS)).color(i.ink)),
        None => icon_button(i, "compose-follow-up", "Remind if no reply", &icons::BELL).on_press(|s: &mut AppState| {
            if let Some(c) = s.compose.as_mut() {
                c.follow_up_open = !c.follow_up_open;
                c.from_open = false;
                c.later_open = false;
            }
        }),
    };
    let later = icon_button(i, "compose-later", "Send later", &icons::CLOCK).on_press(|s: &mut AppState| {
        if let Some(c) = s.compose.as_mut() {
            c.later_open = !c.later_open;
            c.from_open = false;
            c.follow_up_open = false;
        }
    });
    let bar = row()
        .w_full()
        .h(52.0)
        .px(20.0)
        .gap(12.0)
        .center_y()
        .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
        .child(text(format!("Undo for {UNDO_SECS}s after sending")).font(mono(size::XS)).color(i.muted))
        .child(el().grow(1.0))
        .child(status.key("compose-status"))
        .child(follow_up)
        .child(later)
        .child(send);
    let panel = col()
        .key("compose")
        .role("dialog")
        .label(c.title())
        .modal(false, |s: &mut AppState| {
            if let Some(c) = s.compose.as_mut()
                && (c.from_open || c.later_open || c.follow_up_open)
            {
                c.from_open = false;
                c.later_open = false;
                c.follow_up_open = false;
                return;
            }
            s.close_compose();
        })
        .on_key_preview(compose_key)
        .w(W)
        .h(620.0)
        .max_h(820.0)
        .fill(i.surface)
        .border(1.0, i.border_strong)
        .shadow(24.0, 64.0, i.shadow)
        .child(head)
        .child(fields)
        .child(body)
        .child(bar);
    // `winin`: the window rises 8 pt from 0.985 as the scrim fades in; on send it lifts away
    // 8 pt (`send-lift`) as the toast rises (`send-toast-rise`).
    // Undo send rewinds the window back down from where it lifted (`undo-composer-in`).
    let enter = if c.restored.is_some() { crate::motion::window_rewind } else { crate::motion::window_in };
    let [scrim, mut layer] =
        crate::motion::overlay("compose-layer", i, 0.45, |p| col().items_center().pt(72.0).child(p), panel, enter, (0.5, 0.42));
    if c.from_open {
        layer = layer.child(crate::motion::menu_in(from_menu(i, c)));
    }
    if c.later_open {
        layer = layer.child(crate::motion::menu_up(later_menu(s, i)));
    }
    if c.follow_up_open {
        layer = layer.child(crate::motion::menu_up(follow_up_menu(s, i, c)));
    }
    [scrim, layer]
}

/// The undo-send toast (bottom centre) and the result of the last send, after the canvas
/// `Toast` in "Motion · 03 Reply & send": it rises 8 pt as the compose window lifts away
/// (`send-toast-rise`), the ring around the count drains with the undo window (`ring-drain`),
/// and it drops 8 pt as it goes (`undo-toast-out`).
pub fn toast(s: &AppState, i: &Ink) -> Option<El> {
    let shell = |key: &str, accent: rune::Color| {
        row()
            .key(key)
            .role("status")
            .h(44.0)
            .px(16.0)
            .gap(14.0)
            .center_y()
            .fill(i.surface)
            .border(1.0, accent)
            .shadow(12.0, 32.0, i.shadow)
            .enter(crate::motion::rise(8.0), crate::motion::PANE)
    };
    let t = if let Some(p) = &s.pending {
        let left = (p.send_at - s.now_secs()).clamp(0, UNDO_SECS);
        // The ring drains smoothly between the once-a-second updates: each second's arc eases
        // to the next on a linear curve (`ring-drain`, `5s linear`).
        let frac = left as f32 / UNDO_SECS as f32;
        let ring = row()
            .key("undo-ring")
            .size(24.0, 24.0)
            .center()
            .child(crate::motion::ring(24.0, frac, i.border, i.accent).pin(Some(0.0), Some(0.0), None, None))
            .child(
                text(left.to_string())
                    .key(format!("undo-left-{left}"))
                    .font(mono(size::XS))
                    .color(i.text)
                    .enter(rune::Transition::roll(rune::Edge::Bottom), crate::motion::FAST),
            );
        shell("undo-toast", i.border_strong)
            .label(format!("Sending as {}, undo within {left} seconds", p.from))
            .child(text(format!("Sending as {}", p.from)).font(sans(size::SM, 400.0)).color(i.emphasis))
            .child(
                row()
                    .key("undo-send")
                    .role("button")
                    .label("Undo send")
                    .focusable(true)
                    .px(6.0)
                    .h(26.0)
                    .center_y()
                    .hover_fill(i.hover)
                    .press_scale(0.96)
                    .on_press(|s: &mut AppState| {
                        s.undo_send();
                    })
                    .child(text("Undo send").font(sans(size::SM, 500.0)).color(i.accent)),
            )
            .child(ring)
            .child(kbd(i, "Z"))
    } else {
        match s.outcome.as_ref()? {
            // `chk`: the tick draws on as the sent toast lands.
            Outcome::Sent { from } => shell("sent-toast", i.border)
                .child(crate::motion::draw_on(icon(&icons::CHECK, 14.0).color(i.success).key("sent-check")))
                .child(text(format!("Sent as {from}")).font(sans(size::SM, 400.0)).color(i.emphasis))
                .child(icon_button(i, "toast-close", "Dismiss", &icons::CLOSE).on_press(|s: &mut AppState| s.outcome = None)),
            Outcome::Failed { from, error } => shell("failed-toast", i.danger)
                .child(icon(&icons::ALERT, 14.0).color(i.danger))
                .child(
                    text(format!("Couldn't send as {from}: {error}")).font(sans(size::SM, 400.0)).color(i.emphasis).max_w(520.0).truncate(),
                )
                .child(button(i, "retry-send", "Open draft", None, Tone::Ghost, Size::Sm).on_press(AppState::retry_failed))
                .child(icon_button(i, "toast-close", "Dismiss", &icons::CLOSE).on_press(|s: &mut AppState| s.outcome = None)),
        }
    };
    Some(el().key("send-toast-layer").pin(Some(0.0), None, Some(0.0), Some(40.0)).child(row().w_full().justify_center().child(t)))
}
