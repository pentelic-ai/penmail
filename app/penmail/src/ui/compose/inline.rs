//! Docked inline reply & forward slot inside the reading pane (`reading-02`, `reading-03`,
//! `reading-04`, `reading-08`) plus the resting quick-reply bar (`compose-08`).

use pm_core::DraftKind;
use rune::{Color, El, KeyEvent, TextCase, Tx, col, el, icon, row, text, text_input};

use crate::compose::{Compose, ComposeSurface, RecipientField, SendingInline, format_inline_to};
use crate::icons;
use crate::keys::Command;
use crate::motion::{self, Enter};
use crate::state::AppState;
use crate::theme::{Ink, LABEL, mono, sans, size};
use crate::ui::parts::{self, Size, Tone, account_dot, kbd};
use crate::ui::tooltip;

use super::parts::{
    MINUS, TYPE_ICO, acct_rule_color, attachment_chip, format_bar, from_pill, open_attach_dialog, recipient_row, shared_from_strip,
    signature_preview_lines, status_chip,
};
use super::popovers::schedule_popover;

/// Mounted at the bottom of `ui/inbox/reader.rs`.
pub fn inline_reply_slot(s: &AppState, i: &Ink) -> El {
    if let Some(c) = s.compose.as_ref().filter(|c| c.surface == ComposeSurface::Inline) {
        return expanded_inline(s, i, c);
    }
    let active_sel = s.selected_item().map(|it| &it.meta.id);
    if let Some(sending) = s.sending_inline.as_ref().filter(|si| si.source.as_ref() == active_sel) {
        return sending_inline_slot(s, i, sending);
    }
    resting_quick_reply(s, i)
}

/// Compact resting 44 pt quick-reply bar at the bottom of the reading pane.
fn resting_quick_reply(s: &AppState, i: &Ink) -> El {
    let Some(it) = s.selected_item() else { return el() };
    let first = it
        .meta
        .from
        .as_ref()
        .map(|f| f.display().split_whitespace().next().unwrap_or(f.display()).to_owned())
        .unwrap_or_else(|| "sender".into());
    let pb = if s.docked_drafts.is_empty() { 18.0 } else { 56.0 };
    let reply_k = s.keymap.shortcut_string(Command::Reply);
    col().key("inline-slot-resting").w_full().px(40.0).pb(pb).child(tooltip::cmd_label(
        row()
            .key("inline-quick-reply")
            .role("button")
            .label(format!("Reply to {first} as {}", it.account_email))
            .focusable(true)
            .w_full()
            .max_w(680.0)
            .h(44.0)
            .px(12.0)
            .gap(10.0)
            .center_y()
            .fill(i.bg)
            .hover_fill(i.subtle)
            .border(1.0, i.border)
            .on_press(|s: &mut AppState| s.open_answer(DraftKind::Reply))
            .child(account_dot(it.account_color, 7.0))
            .child(
                row()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(5.0)
                    .center_y()
                    .child(text(format!("Reply to {first} as")).font(sans(size::SM, 400.0)).color(i.muted).truncate())
                    .child(text(it.account_email.clone()).font(mono(size::SM)).color(i.text).truncate()),
            )
            .child(row().gap(6.0).center_y().child(kbd(i, &reply_k)).child(text("reply").font(mono(size::XS)).color(i.muted))),
        &s.keymap,
        format!("Reply to {first}"),
        Command::Reply,
    ))
}

/// Expanded docked inline Reply / Reply all / Forward composer (`reading-02`, `reading-04`).
fn expanded_inline(s: &AppState, i: &Ink, c: &Compose) -> El {
    let is_forward = c.kind == DraftKind::Forward;
    let mismatch = c.is_cross_account_mismatch();

    let tab = |key: &'static str, lbl: &'static str, kind: DraftKind, sep_left: bool| {
        let on = c.kind == kind;
        row()
            .key(key)
            .role("button")
            .label(lbl)
            .focusable(true)
            .h(24.0)
            .px(8.0)
            .center()
            .fill(if on { i.hover } else { Color::TRANSPARENT })
            .hover_fill(i.hover)
            .border_sides([0.0, 0.0, 0.0, if sep_left { 1.0 } else { 0.0 }], i.border)
            .on_press(move |s: &mut AppState| {
                let now = s.now_secs();
                let off = s.snooze_offset();
                let contacts = s.contacts.clone();
                if let Some(c) = s.compose.as_mut() {
                    c.switch_kind(kind);
                    c.refresh_schedule(now, off, &contacts);
                }
            })
            .child(text(lbl).font(mono(size::XS)).color(if on { i.ink } else { i.muted }))
    };

    let mut mode_tabs = row().border(1.0, i.border).child(tab("inline-tab-reply", "Reply", DraftKind::Reply, false)).child(tab(
        "inline-tab-reply-all",
        "Reply all",
        DraftKind::ReplyAll,
        true,
    ));
    if is_forward {
        mode_tabs = mode_tabs.child(tab("inline-tab-forward", "Forward", DraftKind::Forward, true));
    }

    let mut hdr = row()
        .w_full()
        .py(8.0)
        .px(12.0)
        .gap(8.0)
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(text("From").font(LABEL).text_case(TextCase::Uppercase).color(i.muted).w(if is_forward { 42.0 } else { 36.0 }))
        .child(from_pill(i, c, false));
    if !is_forward {
        let to_summary = format_inline_to(c);
        hdr = hdr.child(text(format!("to {to_summary}")).font(sans(size::XS, 400.0)).color(i.muted).truncate());
    }
    hdr = hdr
        .child(el().grow(1.0))
        .child(mode_tabs)
        .child(
            row()
                .key("inline-popout")
                .role("button")
                .label("Open in separate window")
                .help("Open in separate window")
                .focusable(true)
                .size(24.0, 24.0)
                .center()
                .hover_fill(i.hover)
                .on_press_tx(AppState::pop_out_inline_compose)
                .child(icon(&icons::EXTERNAL, 13.0).color(i.muted)),
        )
        .child(tooltip::keys(
            row()
                .key("inline-minimize")
                .role("button")
                .label("Minimize draft")
                .focusable(true)
                .size(24.0, 24.0)
                .center()
                .hover_fill(i.hover)
                .on_press(AppState::minimize_compose)
                .child(icon(&MINUS, 13.0).color(i.muted)),
            "Minimize draft",
            ["Esc"],
        ));

    let mut card = col()
        .key("inline-composer")
        .w_full()
        .max_w(680.0)
        .padding(1.0)
        .fill(i.bg)
        .border(1.0, if is_forward || c.drop_hover { i.accent } else { i.border_strong })
        .on_drop_hover(|s: &mut AppState, over, _| {
            if let Some(c) = s.compose.as_mut() {
                c.drop_hover = over;
            }
        })
        .on_drop_files(|s: &mut AppState, files, _| {
            if let Some(c) = s.compose.as_mut() {
                c.drop_hover = false;
                if let Some(err) = c.add_files(files) {
                    c.error = Some(err);
                }
            }
        })
        .enter(rune::Transition::opacity(), motion::FAST)
        .child(hdr.key("inline-hdr"));
    if let Some(strip) = shared_from_strip(i, c, 12.0) {
        card = card.child(strip);
    }

    // Editable To row in Forward mode (and Cc/Bcc rows when revealed, `cmp-extra`).
    if is_forward {
        card = card.child(recipient_row(i, c, RecipientField::To, "To", 42.0, 12.0, true).key("inline-to-row"));
    }
    if c.show_cc {
        card = card.child(
            recipient_row(i, c, RecipientField::Cc, "Cc", 42.0, 12.0, false).key("inline-cc-row").enter(motion::rise(4.0), motion::ROW),
        );
    }
    if c.show_bcc {
        card = card.child(
            recipient_row(i, c, RecipientField::Bcc, "Bcc", 42.0, 12.0, false).key("inline-bcc-row").enter(motion::rise(4.0), motion::ROW),
        );
    }

    // Cross-account amber warning bar with one-click identity fix (`reading-04`).
    if mismatch && let Some(rec) = &c.received_on {
        let rec_hue = c.choices.iter().find(|ch| ch.address.email.eq_ignore_ascii_case(rec)).map(|ch| ch.color).unwrap_or(0);
        let warn_bar = row()
            .key("inline-mismatch-warn")
            .w_full()
            .py(6.0)
            .px(10.0)
            .gap(8.0)
            .center_y()
            .fill(i.warning.alpha(0.10))
            .border(1.0, i.warning.alpha(0.45))
            .enter(motion::rise(4.0), motion::ROW)
            .child(icon(&icons::ALERT_TRIANGLE, 14.0).color(i.warning))
            .child(
                text("Sending from a different mailbox than it arrived").font(sans(size::XS, 400.0)).color(i.emphasis).grow(1.0).truncate(),
            )
            .child(
                row()
                    .key("inline-mismatch-fix")
                    .role("button")
                    .label(format!("Use {rec}"))
                    .focusable(true)
                    .h(22.0)
                    .px(8.0)
                    .gap(6.0)
                    .shrink()
                    .min_w(0.0)
                    .center_y()
                    .fill(i.bg)
                    .hover_fill(i.hover)
                    .border(1.0, i.border_strong)
                    .on_press(|s: &mut AppState| {
                        if let Some(c) = s.compose.as_mut() {
                            c.use_received_identity();
                        }
                    })
                    .child(account_dot(rec_hue, 6.0))
                    .child(text("Use").font(sans(size::XS, 400.0)).color(i.emphasis).shrink_by(0.0))
                    .child(text(rec.clone()).font(mono(size::XS)).color(i.ink).truncate()),
            );
        card = card.child(col().key("inline-warn-wrap").w_full().pt(10.0).px(12.0).child(warn_bar));
    }

    if c.show_format_bar {
        card = card.child(format_bar(i, c, false, false).key("inline-fmt-bar"));
    }

    // Body editor + auto-switched signature OR folded forwarded excerpt.
    let mut body_section = col().w_full().py(10.0).px(12.0).gap(8.0);
    let body_h = if is_forward { 56.0 } else { 96.0 };
    body_section = body_section.child(
        col().w_full().h(body_h).scroll(rune::ScrollSpec { stick_bottom: false }).child(
            text_input(&c.body, sans(size::BASE, 400.0).lh(23.0))
                .key("compose-body")
                .label("Reply body")
                .placeholder(if is_forward { "Add a note..." } else { "Write a reply..." }, i.muted)
                .caret_color(i.accent)
                .color(i.emphasis)
                .w_full()
                .min_h(body_h)
                .on_edit(|s: &mut AppState| &mut s.compose.as_mut().expect("compose open while editing body").body)
                .on_input_key(|s: &mut AppState, ev: &KeyEvent, tx: &mut Tx| super::body_key(s, ev, tx)),
        ),
    );

    if let Some(fwd) = &c.forwarded {
        let mut excerpt = col()
            .key("inline-forwarded-excerpt")
            .role("button")
            .label("Toggle forwarded message")
            .focusable(true)
            .w_full()
            .mt(4.0)
            .py(8.0)
            .px(10.0)
            .gap(3.0)
            .fill(i.subtle)
            .border(1.0, i.border)
            .child(el().key("fwd-acct-rule").pin(Some(0.0), Some(0.0), None, Some(0.0)).w(2.0).fill(acct_rule_color(fwd.account_color)))
            .on_press(|s: &mut AppState| {
                if let Some(c) = s.compose.as_mut()
                    && let Some(f) = c.forwarded.as_mut()
                {
                    f.expanded = !f.expanded;
                }
            })
            .child(
                row()
                    .w_full()
                    .justify_between()
                    .center_y()
                    .child(text(format!("Forwarded · {} · {}", fwd.sender, fwd.time)).font(mono(size::XS)).color(i.muted))
                    .child(
                        row()
                            .gap(4.0)
                            .child(text("arrived at").font(mono(size::XS)).color(i.muted))
                            .child(text(fwd.arrived_at.clone()).font(mono(size::XS)).color(i.text)),
                    ),
            )
            .child(text(fwd.summary.clone()).font(sans(size::XS, 400.0)).color(i.text).truncate());
        if fwd.expanded {
            excerpt = excerpt.child(text(fwd.full_block.clone()).font(mono(size::XS).lh(18.0)).color(i.muted).mt(6.0).wrap());
        }
        body_section = body_section.child(excerpt);
    } else if let Some((sig_title, sig_detail)) = signature_preview_lines(c) {
        let hue = c.choice().map(|ch| ch.color).unwrap_or(0);
        let pill_name = c.choice().map(|ch| ch.sig_label.clone()).unwrap_or_default();
        let in_edge = if c.from_dir < 0 { rune::Edge::Top } else { rune::Edge::Bottom };
        let out_edge = if c.from_dir < 0 { rune::Edge::Bottom } else { rune::Edge::Top };
        // `sig-roll`: signature text and auto chip roll through clipped slots in step with From.
        body_section = body_section.child(
            row()
                .key("inline-sig-bar")
                .w_full()
                .pt(9.0)
                .gap(12.0)
                .justify_between()
                .center_y()
                .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
                .child(
                    row()
                        .key("inline-sig-slot")
                        .grow(1.0)
                        .min_w(0.0)
                        .h(36.0)
                        .center_y()
                        .clip_soft(0.0)
                        .child_exit(rune::Transition::roll(out_edge))
                        .child(
                            col()
                                .key(format!("inline-sig-{}", c.from))
                                .grow(1.0)
                                .min_w(0.0)
                                .gap(2.0)
                                .transition(rune::Transition::roll(in_edge))
                                .transition_motion(motion::out(motion::ROW), motion::out(motion::ROW))
                                .child(text(sig_title).font(sans(size::XS, 500.0)).color(i.emphasis).truncate())
                                .child(text(sig_detail).font(mono(size::XS)).color(i.muted).truncate()),
                        ),
                )
                .child(
                    row()
                        .key("inline-sig-pill")
                        .h(22.0)
                        .px(8.0)
                        .gap(6.0)
                        .center_y()
                        .fill(i.subtle)
                        .border(1.0, i.border)
                        .child(account_dot(hue, 6.0).key("inline-sig-dot").motion(motion::spring(motion::ROW)))
                        .child(
                            row()
                                .key("inline-sig-label-slot")
                                .h(16.0)
                                .center_y()
                                .clip_soft(0.0)
                                .animate_layout()
                                .frame_motion(motion::spring(motion::ROW))
                                .child_exit(rune::Transition::roll(out_edge))
                                .child(
                                    text(format!("{pill_name} signature"))
                                        .key(format!("inline-sig-lbl-{}", c.from))
                                        .font(mono(size::XS))
                                        .color(i.emphasis)
                                        .transition(rune::Transition::roll(in_edge))
                                        .transition_motion(motion::out(motion::ROW), motion::out(motion::ROW)),
                                ),
                        )
                        .child(text("· auto").font(mono(size::XS)).color(i.muted)),
                ),
        );
    }
    card = card.child(body_section.key("inline-body-section"));

    // Inline composer footer
    let mut footer = row()
        .w_full()
        .py(8.0)
        .pl(6.0)
        .pr(12.0)
        .gaps(6.0, 4.0)
        .center_y()
        .flex_wrap()
        .fill(i.subtle)
        .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
        .child(tooltip::keys(
            parts::icon_button(i, "compose-attach", "Attach files", &icons::PAPERCLIP)
                .on_press_tx(|_: &mut AppState, tx: &mut Tx| open_attach_dialog(tx)),
            "Attach files",
            ["⌘⇧A"],
        ))
        .child(tooltip::keys(
            parts::icon_button_active(i, "compose-later", "Schedule send", &icons::CLOCK, c.later_open).on_press(|s: &mut AppState| {
                let now = s.now_secs();
                let off = s.snooze_offset();
                let contacts = s.contacts.clone();
                if let Some(c) = s.compose.as_mut() {
                    c.later_open = !c.later_open;
                    if c.later_open {
                        c.from_open = false;
                        c.refresh_schedule(now, off, &contacts);
                    }
                }
            }),
            "Schedule send",
            ["⌘⇧↵"],
        ))
        .child(
            parts::icon_button_active(i, "inline-fmt-toggle", "Formatting", &TYPE_ICO, c.show_format_bar)
                .help("Toggle formatting toolbar")
                .on_press(|s: &mut AppState| {
                    if let Some(c) = s.compose.as_mut() {
                        c.show_format_bar = !c.show_format_bar;
                    }
                }),
        );

    for (idx, a) in c.attachments.iter().enumerate() {
        footer = footer.child(attachment_chip(i, idx, &a.filename, a.size, true, true));
    }
    if is_forward
        && c.attachments.is_empty()
        && let Some(ch) = c.choice()
    {
        let in_edge = if c.from_dir < 0 { rune::Edge::Top } else { rune::Edge::Bottom };
        let out_edge = if c.from_dir < 0 { rune::Edge::Bottom } else { rune::Edge::Top };
        footer = footer.child(
            row()
                .key("inline-fwd-sig-pill")
                .h(22.0)
                .px(8.0)
                .ml(4.0)
                .gap(6.0)
                .center_y()
                .fill(i.bg)
                .border(1.0, i.border)
                .child(account_dot(ch.color, 6.0).key("inline-fwd-sig-dot").motion(motion::spring(motion::ROW)))
                .child(
                    row()
                        .key("inline-fwd-sig-slot")
                        .h(16.0)
                        .center_y()
                        .clip_soft(0.0)
                        .animate_layout()
                        .frame_motion(motion::spring(motion::ROW))
                        .child_exit(rune::Transition::roll(out_edge))
                        .child(
                            text(format!("{} signature", ch.sig_label))
                                .key(format!("inline-fwd-sig-{}", c.from))
                                .font(mono(size::XS))
                                .color(i.muted)
                                .transition(rune::Transition::roll(in_edge))
                                .transition_motion(motion::out(motion::ROW), motion::out(motion::ROW)),
                        ),
                ),
        );
    }

    let status_txt = c.saved_label(s.now_secs());
    let status_col = if c.error.is_some() { i.danger } else { i.muted };
    let send_label = if is_forward { "Send forward" } else { "Send" };
    footer = footer.child(el().grow(1.0).min_w(0.0)).child(
        row()
            .gap(8.0)
            .shrink_by(0.0)
            .center_y()
            .child(status_chip(i, c, status_txt, status_col))
            .child(parts::button(i, "compose-send", send_label, Some("⌘↵"), Tone::Ink, Size::Sm).on_press(AppState::send_compose)),
    );
    card = card.child(footer.key("inline-footer"));

    // Anchored upward schedule popover for inline composer (From menu anchors inside `hdr`).
    if c.later_open {
        card = card.child(schedule_popover(s, i, c));
    }

    col().key("inline-slot-expanded").w_full().px(40.0).pt(6.0).pb(16.0).child(card)
}

/// Lifted & fading inline reply card shown right after ⌘↵ during the undo window (`reading-03`).
fn sending_inline_slot(s: &AppState, i: &Ink, sending: &SendingInline) -> El {
    let prog_w = match &s.pending {
        Some(p) => {
            let left = (p.send_at - s.now_secs()).max(0);
            let dur = p.duration.max(1);
            let done = (1.0 - (left as f32 / dur as f32)).clamp(0.28, 0.92);
            680.0 * done
        }
        None => 260.0,
    };
    let mut lifted = col()
        .key("inline-sending")
        .w_full()
        .max_w(680.0)
        .fill(i.bg)
        .border(1.0, i.border_strong)
        .enter(motion::rise(-6.0), motion::PANE)
        .child(
            row()
                .key("inline-send-track")
                .w_full()
                .h(2.0)
                .fill(i.border)
                .child(motion::looped(el().key("inline-send-bar").h_full().w(prog_w).fill(i.accent), motion::PULSE_SEND)),
        )
        .child(
            row()
                .w_full()
                .py(8.0)
                .px(12.0)
                .gap(8.0)
                .center_y()
                .opacity(0.82)
                .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                .child(text("From").font(LABEL).text_case(TextCase::Uppercase).color(i.muted))
                .child(
                    row()
                        .h(24.0)
                        .px(8.0)
                        .gap(8.0)
                        .center_y()
                        .fill(i.subtle)
                        .border(1.0, i.border)
                        .child(account_dot(sending.from_color, 7.0))
                        .child(text(sending.from_email.clone()).font(mono(size::XS)).color(i.emphasis)),
                )
                .child(text(format!("to {}", sending.to_summary)).font(sans(size::XS, 400.0)).color(i.muted).truncate())
                .child(el().grow(1.0))
                .child(parts::live_label("inline-sending-txt", i.accent, "Sending...", motion::PULSE_PROGRESS)),
        );

    let mut body_col = col().w_full().py(10.0).px(12.0).gap(6.0).opacity(0.54);
    for para in sending.body_preview.split("\n\n").filter(|p| !p.trim().is_empty()).take(3) {
        body_col = body_col.child(text(para.trim().to_owned()).font(sans(size::BASE, 400.0).lh(22.0)).color(i.emphasis).wrap());
    }
    if let Some(title) = &sending.sig_title {
        let mut sig = col().w_full().mt(4.0).pt(8.0).gap(2.0).border_sides([1.0, 0.0, 0.0, 0.0], i.border);
        sig = sig.child(text(title.clone()).font(sans(size::XS, 400.0)).color(i.text));
        if let Some(det) = &sending.sig_detail {
            sig = sig.child(text(det.clone()).font(mono(size::XS)).color(i.muted));
        }
        body_col = body_col.child(sig);
    }
    lifted = lifted.child(body_col);

    let mut foot =
        row().w_full().py(7.0).px(12.0).gap(6.0).center_y().fill(i.subtle).opacity(0.54).border_sides([1.0, 0.0, 0.0, 0.0], i.border);
    for (idx, a) in sending.attachments.iter().enumerate() {
        foot = foot.child(attachment_chip(i, idx, &a.filename, a.size, true, false));
    }
    let queued_lbl = if sending.undo_secs > 0 { format!("Queued · {}s undo window", sending.undo_secs) } else { "Dispatching...".into() };
    foot = foot.child(el().grow(1.0)).child(text(queued_lbl).font(mono(size::XS)).color(i.muted));
    lifted = lifted.child(foot);

    // Faint resting reply bar re-emerging underneath (`reading-03`).
    let faint_reply = row().w_full().py(8.0).px(40.0).fill(i.bg).border_sides([1.0, 0.0, 0.0, 0.0], i.border).child(
        row()
            .w_full()
            .max_w(680.0)
            .h(38.0)
            .px(12.0)
            .gap(8.0)
            .center_y()
            .opacity(0.55)
            .fill(i.subtle)
            .border(1.0, i.border)
            .on_press(|s: &mut AppState| s.open_answer(DraftKind::Reply))
            .child(account_dot(sending.from_color, 7.0))
            .child(
                row()
                    .grow(1.0)
                    .gap(5.0)
                    .center_y()
                    .child(text("Reply as").font(sans(size::SM, 400.0)).color(i.muted))
                    .child(text(format!("{}...", sending.from_email)).font(mono(size::XS)).color(i.text)),
            )
            .child(row().gap(6.0).center_y().child(kbd(i, "R")).child(text("Reply").font(sans(size::XS, 400.0)).color(i.muted))),
    );

    let _ = s;
    col().w_full().gap(64.0).child(col().w_full().px(40.0).child(lifted)).child(faint_reply)
}
