//! Compose window layouts:
//! - Floating 760×640 (or 960×696 split Markdown) compose window (`compose-01..05`)
//! - Detached native secondary macOS window via `SharedWindowSpec<AppState>` (lead decision 5)
//! - Fullscreen Focus Mode (`compose-07`)
//! - Minimized bottom-right draft pills dock (`compose-08`)
//! - Interactive Send States Spec Board (`compose-06`).

use pm_core::ProviderKind;
use rune::{Color, El, TextCase, Tx, col, el, icon, row, text, text_input};

use crate::compose::{Compose, ComposeSurface, RecipientField};
use crate::icons;
use crate::motion::{self, Enter};
use crate::state::AppState;
use crate::theme::{Ink, LABEL, mono, sans, size};
use crate::ui::parts::{self, Size, Spin, Tone, account_dot, kbd};
use crate::ui::tooltip;

use super::parts::{
    MAXIMIZE_2, MINIMIZE_2, MINUS, attachments_strip, bottom_bar, format_bar, from_pill, markdown_preview, recipient_row,
    shared_from_strip, signature_preview_lines, traffic_lights,
};
use super::popovers::{autocomplete_popover, follow_up_menu, from_menu, schedule_popover, signature_menu, templates_popover};

/// Centered floating compose window with scrim (`compose-01..05`, headless & in-window mode).
pub(super) fn floating_window(s: &AppState, i: &Ink, c: &Compose) -> [El; 2] {
    let split = c.markdown && c.live_preview;
    let (w, h) = if split { (960.0, 696.0) } else { (760.0, 640.0) };
    let win = compose_body_shell(s, i, c, false).size(w, h).radius(10.0).border(1.0, i.border_strong).shadow(24.0, 64.0, i.shadow);
    // `winin`: the window rises 8 pt from 0.985 as the scrim fades in; on send it lifts away
    // 8 pt (`send-lift`) as the toast rises (`send-toast-rise`). Undo send rewinds the window
    // back down from where it lifted (`undo-composer-in`).
    let enter = if c.restored.is_some() { motion::window_rewind } else { motion::window_in };
    motion::overlay("compose-layer", i, 0.45, |p| row().center().child(p), win, enter, (0.5, 0.5))
}

/// Detached native secondary macOS window (`SharedWindowSpec<AppState>`).
pub(super) fn standalone_window(s: &AppState, i: &Ink, c: &Compose) -> El {
    compose_body_shell(s, i, c, true).w_full().h_full()
}

fn compose_body_shell(s: &AppState, i: &Ink, c: &Compose, native_chrome: bool) -> El {
    let split = c.markdown && c.live_preview;
    let side_w = if split { 200.0 } else { 160.0 };

    // Titlebar (38 pt)
    let left_hdr = if native_chrome { el().w(side_w) } else { row().w(side_w).center_y().child(traffic_lights(i, true)) };
    let titlebar = row()
        .w_full()
        .h(38.0)
        .pl(16.0)
        .pr(12.0)
        .center_y()
        .justify_between()
        .fill(i.bg)
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .window_drag()
        .child(left_hdr)
        .child(text(c.title()).font(LABEL).text_case(TextCase::Uppercase).color(i.emphasis).truncate())
        .child(
            row()
                .w(side_w)
                .justify_end()
                .gap(2.0)
                .center_y()
                .child(tooltip::keys(
                    parts::icon_button(i, "compose-focus-btn", "Focus mode", &MAXIMIZE_2)
                        .on_press_tx(|s: &mut AppState, tx: &mut Tx| s.toggle_focus_mode(Some(tx))),
                    "Focus mode",
                    ["⌘⇧F"],
                ))
                .child(tooltip::keys(
                    parts::icon_button(i, "compose-min-btn", "Minimize draft", &MINUS).on_press(AppState::minimize_compose),
                    "Minimize draft",
                    ["Esc"],
                ))
                .child(tooltip::keys(
                    parts::icon_button(i, "compose-discard", "Discard draft", &icons::TRASH_2).on_press(AppState::discard_compose),
                    "Discard draft",
                    ["⌘⌫"],
                )),
        );

    // From row (with optional right-side hint, auto-switch indicator, or Resend SPF/DKIM status)
    let from_right: El = if let Some(ac) = &c.autocomplete
        && let Some(row_sel) = ac.suggestions.get(ac.selected)
        && !c.from_pinned
    {
        row()
            .shrink()
            .min_w(0.0)
            .gap(6.0)
            .center_y()
            .child(text("Auto-switches to").font(mono(size::XS)).color(i.muted).shrink_by(0.0))
            .child(account_dot(row_sel.from_color, 7.0))
            .child(text(row_sel.from_email.clone()).font(mono(size::XS)).color(i.emphasis).truncate())
    } else if c.markdown && c.choice().is_some_and(|ch| ch.provider_kind == ProviderKind::Resend) {
        row()
            .shrink()
            .min_w(0.0)
            .gap(8.0)
            .center_y()
            .child(icon(&icons::RESEND, 13.0).color(i.emphasis))
            .child(text("Sending via Resend").font(mono(size::XS)).color(i.muted).truncate())
            .child(el().w(1.0).h(12.0).fill(i.border))
            .child(tooltip::auth_pass(
                row()
                    .gap(5.0)
                    .shrink_by(0.0)
                    .center_y()
                    .child(icon(&icons::CHECK, 13.0).color(i.success))
                    .child(text("SPF · DKIM pass").font(mono(size::XS)).color(i.success)),
            ))
    } else if let Some(hint) = &c.from_hint {
        row()
            .shrink()
            .min_w(0.0)
            .gap(6.0)
            .center_y()
            .child(icon(&icons::REPLY, 13.0).color(i.icon))
            .child(text(hint.clone()).font(mono(size::XS)).color(i.muted).truncate())
    } else {
        el()
    };

    let show_prov_in_pill = c.autocomplete.is_none() && c.from_hint.is_none();
    let from_row = row()
        .w_full()
        .min_h(44.0)
        .py(8.0)
        .px(20.0)
        .gap(12.0)
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(text("From").font(LABEL).text_case(TextCase::Uppercase).color(i.muted).w(56.0))
        .child(from_pill(i, c, show_prov_in_pill))
        .child(el().grow(1.0))
        .child(from_right);

    let mut headers = col().w_full().fill(i.surface).child(from_row.key("compose-from-row"));
    if let Some(strip) = shared_from_strip(i, c, 20.0) {
        headers = headers.child(strip);
    }
    headers = headers.child(recipient_row(i, c, RecipientField::To, "To", 56.0, 20.0, true).key("compose-to-row"));
    if c.show_cc {
        headers = headers.child(
            recipient_row(i, c, RecipientField::Cc, "Cc", 56.0, 20.0, false).key("compose-cc-row").enter(motion::rise(4.0), motion::ROW),
        );
    }
    if c.show_bcc {
        headers = headers.child(
            recipient_row(i, c, RecipientField::Bcc, "Bcc", 56.0, 20.0, false).key("compose-bcc-row").enter(motion::rise(4.0), motion::ROW),
        );
    }

    let subject_row = row()
        .w_full()
        .h(44.0)
        .px(20.0)
        .gap(12.0)
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(text("Subject").font(LABEL).text_case(TextCase::Uppercase).color(i.muted).w(56.0))
        .child(
            text_input(&c.subject, mono(size::BASE).tracking(-0.2))
                .single_line()
                .key("compose-subject")
                .label("Subject")
                .placeholder("Add a subject", i.muted)
                .caret_color(i.accent)
                .color(i.ink)
                .grow(1.0)
                .min_w(0.0)
                .on_edit(|s: &mut AppState| &mut s.compose.as_mut().expect("compose open").subject)
                .on_input_key(super::compose_key),
        );
    headers = headers.child(subject_row);

    // Body: either split Markdown + Live Preview (`compose-03`) or normal rich body editor.
    let body_area: El = if split {
        let lines = c.body.text.lines().count().max(1);
        let left_md = col()
            .grow(1.0)
            .min_w(0.0)
            .h_full()
            .min_h(0.0)
            .fill(i.bg)
            .border_sides([0.0, 1.0, 0.0, 0.0], i.border)
            .child(
                row()
                    .w_full()
                    .h(30.0)
                    .px(20.0)
                    .justify_between()
                    .center_y()
                    .fill(i.subtle)
                    .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                    .child(text("Raw markdown").font(LABEL).text_case(TextCase::Uppercase).color(i.muted))
                    .child(text(format!("UTF-8 · {lines} line{}", if lines == 1 { "" } else { "s" })).font(mono(size::XS)).color(i.muted)),
            )
            .child(
                col().w_full().grow(1.0).min_h(0.0).scroll(rune::ScrollSpec { stick_bottom: false }).child(
                    col().w_full().px(20.0).py(14.0).child(
                        col().w_full().clip_soft(0.0).child(crate::ui::markdown_raw::apply_to_input(
                            text_input(&c.body, mono(size::SM).lh(19.0))
                                .key("compose-body")
                                .label("Raw markdown body")
                                .placeholder("## Heading\n\nWrite Markdown here...", i.muted)
                                .caret_color(i.accent)
                                .color(i.emphasis)
                                .w_full()
                                .min_h(352.0)
                                .on_edit(|s: &mut AppState| &mut s.compose.as_mut().expect("compose open").body)
                                .on_input_key(super::body_key),
                            &c.body.text,
                            i,
                            19.0,
                            "compose-md",
                        )),
                    ),
                ),
            );

        let right_prev = col()
            .grow(1.0)
            .min_w(0.0)
            .h_full()
            .min_h(0.0)
            .fill(i.surface)
            .child(
                row()
                    .w_full()
                    .h(30.0)
                    .px(24.0)
                    .justify_between()
                    .center_y()
                    .fill(i.subtle)
                    .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                    .child(text("Live preview").font(LABEL).text_case(TextCase::Uppercase).color(i.muted))
                    .child(text("HTML + Plaintext").font(mono(size::XS)).color(i.muted)),
            )
            .child(markdown_preview(i, &c.body.text));

        row().w_full().grow(1.0).min_h(0.0).child(left_md).child(right_prev)
    } else if c.markdown {
        col().w_full().grow(1.0).min_h(0.0).fill(i.bg).scroll(rune::ScrollSpec { stick_bottom: false }).child(
            col().w_full().px(20.0).py(18.0).child(
                col().w_full().clip_soft(0.0).child(crate::ui::markdown_raw::apply_to_input(
                    text_input(&c.body, mono(size::SM).lh(20.0))
                        .key("compose-body")
                        .label("Raw markdown body")
                        .placeholder("## Heading\n\nWrite Markdown here...", i.muted)
                        .caret_color(i.accent)
                        .color(i.emphasis)
                        .w_full()
                        .min_h(284.0)
                        .on_edit(|s: &mut AppState| &mut s.compose.as_mut().expect("compose open").body)
                        .on_input_key(super::body_key),
                    &c.body.text,
                    i,
                    20.0,
                    "compose-md-single",
                )),
            ),
        )
    } else {
        col().w_full().grow(1.0).min_h(0.0).fill(i.surface).child(
            text_input(&c.body, sans(size::BASE, 400.0).lh(25.0))
                .key("compose-body")
                .label("Message body")
                .placeholder("Write a message, or press ; to insert a template", i.muted)
                .caret_color(i.accent)
                .color(i.emphasis)
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .px(20.0)
                .py(18.0)
                .on_edit(|s: &mut AppState| &mut s.compose.as_mut().expect("compose open").body)
                .on_input_key(super::body_key),
        )
    };

    let mut shell = col()
        .key("compose")
        .role("dialog")
        .label(c.title())
        .fill(i.surface)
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
        .child(titlebar)
        .child(headers)
        .child(format_bar(i, c, false, false))
        .child(body_area)
        .children(attachments_strip(i, c, false))
        .child(bottom_bar(s, i, c, false));

    // Floating popovers anchored inside the compose window
    if c.from_open {
        shell = shell.child(from_menu(i, c, false));
    }
    if let Some(ac) = autocomplete_popover(s, i, c) {
        shell = shell.child(ac);
    }
    if c.later_open {
        shell = shell.child(schedule_popover(s, i, c));
    }
    if c.templates.open {
        shell = shell.child(templates_popover(s, i, c));
    }
    if c.sig_open {
        shell = shell.child(signature_menu(i, c));
    }
    if c.follow_up_open {
        shell = shell.child(follow_up_menu(s, i, c));
    }

    shell
}

/// Minimal 38 pt Focus Mode titlebar (`compose-07`, `fm-badge`).
pub fn focus_titlebar(s: &AppState, i: &Ink, c: &Compose) -> El {
    row()
        .key("focus-titlebar")
        .w_full()
        .h(38.0)
        .pl(16.0)
        .pr(12.0)
        .gap(12.0)
        .center_y()
        .fill(i.bg)
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .window_drag()
        .child(
            row()
                .grow(1.0)
                .min_w(180.0)
                .gap(14.0)
                .center_y()
                .child(if rune::is_headless() || s.sample { traffic_lights(i, true) } else { el().w(68.0) })
                .child(
                    text("Focus mode").key("focus-mode-badge").font(mono(size::XS)).color(i.muted).enter(motion::rise(-4.0), motion::PANE),
                ),
        )
        .child(text(c.title()).font(LABEL).text_case(TextCase::Uppercase).color(i.emphasis).truncate())
        .child(
            row()
                .grow(1.0)
                .min_w(180.0)
                .justify_end()
                .gap(8.0)
                .center_y()
                .child(
                    row()
                        .gap(6.0)
                        .shrink_by(0.0)
                        .center_y()
                        .child(kbd(i, "Esc"))
                        .child(text("to minimize").font(mono(size::XS)).color(i.muted)),
                )
                .child(el().w(1.0).h(14.0).fill(i.border))
                .child(tooltip::keys(
                    parts::icon_button(i, "compose-focus-exit", "Exit focus mode", &MINIMIZE_2)
                        .on_press_tx(|s: &mut AppState, tx: &mut Tx| s.toggle_focus_mode(Some(tx))),
                    "Exit focus mode",
                    ["Esc"],
                )),
        )
}

/// Centered 680 pt Focus Mode writing canvas (`compose-07`), mounted inside the inbox shell so
/// sidebar and message list tuck away on `spring(PAGE)` (`fm-sb`, `fm-list`).
pub fn focus_canvas(s: &AppState, i: &Ink, c: &Compose) -> El {
    let from_row = row()
        .w_full()
        .min_h(42.0)
        .py(6.0)
        .gap(12.0)
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(text("From").font(LABEL).text_case(TextCase::Uppercase).color(i.muted).w(52.0))
        .child(from_pill(i, c, true))
        .child(el().grow(1.0).min_w(0.0))
        .children(c.from_hint.as_ref().map(|h| text(h.clone()).font(mono(size::XS)).color(i.muted).truncate()));

    let mut env = col().w_full().child(from_row).child(recipient_row(i, c, RecipientField::To, "To", 52.0, 0.0, true));
    if c.show_cc {
        env = env.child(
            recipient_row(i, c, RecipientField::Cc, "Cc", 52.0, 0.0, false).key("focus-cc-row").enter(motion::rise(4.0), motion::ROW),
        );
    }
    if c.show_bcc {
        env = env.child(
            recipient_row(i, c, RecipientField::Bcc, "Bcc", 52.0, 0.0, false).key("focus-bcc-row").enter(motion::rise(4.0), motion::ROW),
        );
    }

    let subject_block = row().w_full().pt(24.0).pb(18.0).border_sides([0.0, 0.0, 1.0, 0.0], i.border).child(
        text_input(&c.subject, mono(size::XXL).tracking(-0.48))
            .single_line()
            .key("compose-subject")
            .label("Subject")
            .placeholder("Add a subject", i.muted)
            .caret_color(i.accent)
            .color(i.ink)
            .w_full()
            .on_edit(|s: &mut AppState| &mut s.compose.as_mut().expect("compose open").subject)
            .on_input_key(super::compose_key),
    );

    let mut prose = col().w_full().grow(1.0).min_h(0.0).pt(24.0).pb(22.0).child(
        text_input(&c.body, sans(size::BASE, 400.0).lh(26.0))
            .key("compose-body")
            .label("Message body")
            .placeholder("Write a message...", i.muted)
            .caret_color(i.accent)
            .color(i.emphasis)
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .on_edit(|s: &mut AppState| &mut s.compose.as_mut().expect("compose open").body)
            .on_input_key(super::body_key),
    );
    if let Some((sig_first, sig_rest)) = signature_preview_lines(c)
        && !c.body.text.contains("-- ")
    {
        let in_edge = if c.from_dir < 0 { rune::Edge::Top } else { rune::Edge::Bottom };
        let out_edge = if c.from_dir < 0 { rune::Edge::Bottom } else { rune::Edge::Top };
        prose = prose.child(
            row()
                .key("focus-sig-slot")
                .w_full()
                .mt(12.0)
                .mb(8.0)
                .h(56.0)
                .clip_soft(0.0)
                .child_exit(rune::Transition::roll(out_edge))
                .child(
                    col()
                        .key(format!("focus-sig-{}", c.from))
                        .w_full()
                        .gap(3.0)
                        .transition(rune::Transition::roll(in_edge))
                        .transition_motion(motion::out(motion::ROW), motion::out(motion::ROW))
                        .child(text("--").font(mono(size::XS)).color(i.muted))
                        .child(text(sig_first).font(sans(size::SM, 400.0)).color(i.text))
                        .child(text(sig_rest).font(mono(size::XS)).color(i.muted)),
                ),
        );
    }

    let mut column = col()
        .w_full()
        .max_w(680.0)
        .grow(1.0)
        .min_h(0.0)
        .enter(motion::rise(6.0), motion::PAGE)
        .child(env)
        .child(subject_block)
        .child(format_bar(i, c, true, true))
        .child(prose)
        .children(attachments_strip(i, c, true))
        .child(bottom_bar(s, i, c, true));

    if c.from_open {
        column = column.child(from_menu(i, c, false));
    }
    if c.later_open {
        column = column.child(schedule_popover(s, i, c));
    }
    if c.templates.open {
        column = column.child(templates_popover(s, i, c));
    }
    if c.sig_open {
        column = column.child(signature_menu(i, c));
    }
    if c.follow_up_open {
        column = column.child(follow_up_menu(s, i, c));
    }

    col()
        .key("compose-focus")
        .role("dialog")
        .label("Focus mode compose")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .items_center()
        .fill(i.surface)
        .pt(40.0)
        .px(32.0)
        .pb(16.0)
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
        .child(column)
}

/// 24 pt Focus Mode status bar (`compose-07`).
pub fn focus_status(s: &AppState, i: &Ink, c: &Compose) -> El {
    let (words, chars, _) = c.word_stats();
    let from_email = c.sender_email().to_owned();
    let saved_lbl = c.saved_label(s.now_secs());
    row()
        .key("focus-status")
        .w_full()
        .h(24.0)
        .px(12.0)
        .gap(16.0)
        .center_y()
        .fill(i.bg)
        .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
        .child(
            row()
                .grow(1.0)
                .min_w(200.0)
                .gap(6.0)
                .center_y()
                .child(parts::dot(i.success, None).key("focus-saved-dot"))
                .child(text(format!("{saved_lbl} · {from_email}")).font(mono(size::XS)).color(i.muted).truncate()),
        )
        .child(text(format!("{words} words · {chars} chars · Focus mode")).font(mono(size::XS)).color(i.muted).truncate())
        .child(
            row()
                .grow(1.0)
                .min_w(200.0)
                .justify_end()
                .child(text("Esc to minimize · ⌘↵ send").font(mono(size::XS)).color(i.muted).truncate()),
        )
}

/// Fallback fullscreen Focus Mode overlay when opened above non-inbox screens (`triage` / `search`).
pub(super) fn focus_window(s: &AppState, i: &Ink, c: &Compose) -> El {
    col()
        .key("compose-focus-overlay")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .fill(i.bg)
        .child(focus_titlebar(s, i, c))
        .child(focus_canvas(s, i, c))
        .child(focus_status(s, i, c))
}

/// Bottom-right minimized draft pills dock (`compose-08`, `CmpDraftPill` 304×36).
pub fn docked_pills(s: &AppState, i: &Ink) -> El {
    let mut dock = row().key("compose-drafts-dock").pin(None, None, Some(20.0), Some(24.0)).gap(8.0).enter(motion::rise(10.0), 0.220);

    for (idx, draft) in s.docked_drafts.iter().enumerate() {
        let unsaved = draft.dirty();
        let hue = draft.choice().map(|ch| ch.color).unwrap_or(0);
        let subj = draft.pill_label();

        let mut body_click = row()
            .key(format!("draft-pill-{idx}"))
            .role("button")
            .label(format!("Restore draft {subj}"))
            .focusable(true)
            .grow(1.0)
            .min_w(0.0)
            .h_full()
            .gap(8.0)
            .center_y()
            .on_press_tx(move |s: &mut AppState, tx: &mut Tx| s.restore_docked_draft(idx, Some(tx)))
            .child(account_dot(hue, 7.0))
            .child(text(subj).font(sans(size::SM, 400.0)).color(i.ink).grow(1.0).truncate());
        if unsaved {
            body_click = body_click.child(
                row()
                    .gap(5.0)
                    .center_y()
                    .child(parts::dot(i.warning, Some(motion::PULSE_LIVE)).key(format!("dpill-udot-{idx}")))
                    .child(text("unsaved").font(mono(size::XS)).color(i.warning)),
            );
        }

        let mut pill = row()
            .key(format!("draft-pill-shell-{idx}"))
            .size(292.0, 36.0)
            .pl(12.0)
            .pr(8.0)
            .gap(8.0)
            .center_y()
            .fill(i.subtle)
            .hover_fill(i.hover)
            .border_sides([1.0, 1.0, 0.0, 1.0], i.border_strong)
            .shadow(-6.0, 20.0, i.shadow)
            .child(body_click);
        if unsaved {
            pill = pill.child(el().key(format!("dpill-top-{idx}")).pin(Some(0.0), Some(0.0), Some(0.0), None).h(2.0).fill(i.warning));
        }

        pill = pill.child(
            row()
                .gap(2.0)
                .center_y()
                .child(
                    row()
                        .key(format!("draft-pill-expand-{idx}"))
                        .role("button")
                        .label("Expand draft")
                        .help("Restore draft")
                        .focusable(true)
                        .size(22.0, 22.0)
                        .center()
                        .hover_fill(i.subtle)
                        .on_press_tx(move |s: &mut AppState, tx: &mut Tx| s.restore_docked_draft(idx, Some(tx)))
                        .child(icon(&MAXIMIZE_2, 12.0).color(i.icon)),
                )
                .child(
                    row()
                        .key(format!("draft-pill-close-{idx}"))
                        .role("button")
                        .label("Close draft")
                        .help("Discard draft")
                        .focusable(true)
                        .size(22.0, 22.0)
                        .center()
                        .hover_fill(i.subtle)
                        .on_press(move |s: &mut AppState| s.close_docked_draft(idx))
                        .child(icon(&icons::CLOSE, 12.0).color(i.icon)),
                ),
        );
        dock = dock.child(pill);
    }
    dock
}

/// Interactive Send States Spec Board (`compose-06`): renders all 10 states of the compose bottom
/// bar using Penmail's real components and the configured undo-send delay (10 s default).
pub fn send_states_board(s: &AppState, i: &Ink) -> El {
    let undo_s = s.undo_send_secs.max(1);
    let undo_ms = u32::from(undo_s) * 1000;

    let spec_card = |num: &str, num_color: Color, title: &str, timing: &str, stage: El, annot: &str, subtle_bg: bool| {
        col()
            .w_full()
            .grow(1.0)
            .py(12.0)
            .px(16.0)
            .justify_between()
            .fill(if subtle_bg { i.subtle } else { i.surface })
            .border(1.0, i.border)
            .child(
                row()
                    .w_full()
                    .justify_between()
                    .center_y()
                    .child(
                        row()
                            .gap(6.0)
                            .center_y()
                            .child(text(num.to_owned()).font(LABEL).color(num_color))
                            .child(text(format!("· {title}")).font(LABEL).text_case(TextCase::Uppercase).color(i.muted)),
                    )
                    .child(text(timing.to_owned()).font(mono(size::XS)).color(i.muted)),
            )
            .child(stage)
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .child(el().size(14.0, 10.0).border_sides([0.0, 0.0, 1.0, 1.0], i.border_strong))
                    .child(text(annot.to_owned()).font(LABEL).text_case(TextCase::Uppercase).color(i.muted).truncate()),
            )
    };

    let stage_bar = |border_c: Color, left: El, right: El| {
        row().w_full().h(46.0).pl(10.0).pr(14.0).justify_between().center_y().fill(i.bg).border(1.0, border_c).child(left).child(right)
    };

    let sample_left = |dimmed: bool| {
        let mut r = row()
            .gap(4.0)
            .center_y()
            .child(icon(&icons::PAPERCLIP, 15.0).color(i.muted).mx(5.0))
            .child(icon(&icons::CLOCK, 15.0).color(i.muted).mx(5.0))
            .child(el().w(1.0).h(14.0).mx(4.0).fill(i.border))
            .child(
                row()
                    .h(26.0)
                    .px(8.0)
                    .gap(6.0)
                    .center_y()
                    .border(1.0, i.border)
                    .child(text("Sig · Northwind").font(mono(size::XS)).color(i.text))
                    .child(icon(&icons::CHEVRON_DOWN, 12.0).color(i.icon)),
            );
        if dimmed {
            r = r.opacity(0.4);
        }
        r
    };

    let chev = |accent: bool| {
        row()
            .size(24.0, 26.0)
            .center()
            .fill(if accent { i.accent } else { i.ink })
            .border_sides([0.0, 0.0, 0.0, 1.0], if accent { i.border } else { i.border_strong })
            .child(icon(&icons::CHEVRON_DOWN, 12.0).color(if accent { i.on_accent } else { i.on_ink }))
    };

    // 01 Idle
    let c01 = spec_card(
        "01",
        i.ink,
        "Idle",
        "default resting state",
        stage_bar(
            i.border,
            sample_left(false),
            row()
                .gap(12.0)
                .center_y()
                .child(text("draft saved 2s ago").font(mono(size::XS)).color(i.muted))
                .child(row().center_y().child(parts::button(i, "ss-01", "Send", Some("⌘ ↵"), Tone::Ink, Size::Sm)).child(chev(false))),
        ),
        "Ink primary fill · ⌘↵ hint at 0.6 opacity · split send-later chevron",
        false,
    );

    // 02 Hover
    let c02 = spec_card(
        "02",
        i.ink,
        "Hover",
        "120ms · --ease-out",
        stage_bar(
            i.border,
            sample_left(false),
            row().gap(12.0).center_y().child(text("draft saved 2s ago").font(mono(size::XS)).color(i.muted)).child(
                row()
                    .center_y()
                    .child(parts::button(i, "ss-02", "Send", Some("⌘ ↵"), Tone::Ink, Size::Sm).opacity(0.88))
                    .child(chev(false)),
            ),
        ),
        "Send surface dims to opacity 0.90 · split chevron keeps independent target",
        false,
    );

    // 03 Pressed
    let c03 = spec_card(
        "03",
        i.ink,
        "Pressed",
        "120ms · scale(0.98)",
        stage_bar(
            i.border,
            sample_left(false),
            row().gap(12.0).center_y().child(text("draft saved 2s ago").font(mono(size::XS)).color(i.muted)).child(
                row()
                    .border(2.0, i.accent)
                    .padding(1.0)
                    .center_y()
                    .child(parts::button(i, "ss-03", "Send", Some("⌘ ↵"), Tone::Ink, Size::Sm))
                    .child(chev(false)),
            ),
        ),
        "Active scale(0.98) + 2px --color-accent ring · fires on pointerdown or ⌘↵",
        false,
    );

    // 04 Sending & 05 Sent reuse the live `SendState` enum variants so every state shares one model.
    let _live_states = [crate::compose::SendState::Sending, crate::compose::SendState::Sent];
    let c04 = spec_card(
        "04",
        i.accent,
        "Sending",
        "180ms morph · 720ms spin",
        stage_bar(
            i.border,
            sample_left(true),
            row().gap(12.0).center_y().child(text("sending via alex@northwind.example").font(mono(size::XS)).color(i.accent)).child(
                row()
                    .h(26.0)
                    .min_w(112.0)
                    .px(12.0)
                    .gap(8.0)
                    .center()
                    .fill(i.ink)
                    .child(parts::spinner("ss-04-spin", Spin::Sm, i.on_ink))
                    .child(text("Sending").font(sans(size::SM, 500.0)).color(i.on_ink)),
            ),
        ),
        "Button width locked (0px reflow) · left tools disabled at 0.40 opacity",
        false,
    );

    // 05 Sent
    let c05 = spec_card(
        "05",
        i.success,
        "Sent (Check Morph)",
        "180ms morph · 240ms lift 8px",
        stage_bar(
            i.success,
            row()
                .gap(8.0)
                .center_y()
                .child(account_dot(0, 7.0))
                .child(text("dispatched · IMAP · smtp.northwind.example").font(mono(size::XS)).color(i.success)),
            row().gap(12.0).center_y().child(text("lift ↑ 8px · fade").font(mono(size::XS)).color(i.muted)).child(
                row()
                    .h(26.0)
                    .min_w(112.0)
                    .px(12.0)
                    .gap(6.0)
                    .center()
                    .fill(i.success)
                    .child(icon(&icons::CHECK, 14.0).color(i.on_ink))
                    .child(text("Sent").font(sans(size::SM, 500.0)).color(i.on_ink)),
            ),
        ),
        "Spinner morphs to --color-success check · composer lifts 8px & fades 240ms",
        false,
    );

    // 06 Undo-Send Countdown Toast (lead decision 2: 10s default!)
    let toast_demo = col()
        .fill(i.surface)
        .border(1.0, i.border)
        .child(
            row()
                .h(38.0)
                .pl(14.0)
                .pr(12.0)
                .gap(14.0)
                .center_y()
                .child(text("Sent as alex@northwind.example").font(sans(size::SM, 400.0)).color(i.emphasis))
                .child(text("Undo send").font(sans(size::SM, 500.0)).color(i.accent))
                .child(
                    row()
                        .size(20.0, 20.0)
                        .radius(10.0)
                        .center()
                        .border(1.0, i.border)
                        .child(text((undo_s.saturating_sub(2)).to_string()).font(mono(size::XS)).color(i.muted)),
                ),
        )
        .child(row().w_full().h(2.0).fill(i.subtle).child(el().h_full().w(240.0).fill(i.accent)));
    let c06 = spec_card(
        "06",
        i.accent,
        "Undo-Send Countdown Toast",
        &format!("240ms rise · {undo_ms}ms hold"),
        row()
            .w_full()
            .h(52.0)
            .px(14.0)
            .justify_between()
            .center_y()
            .fill(i.bg)
            .border(1.0, i.border)
            .child(toast_demo)
            .child(row().gap(6.0).center_y().child(kbd(i, "⌘Z")).child(text("re-opens draft").font(mono(size::XS)).color(i.muted))),
        &format!("Rises translateY(8px -> 0) · 2px countdown hairline drains {undo_s}s -> 0s"),
        false,
    );

    // 07 Failed (SMTP Auth Error)
    let c07 =
        spec_card(
            "07",
            i.danger,
            "Failed · SMTP Auth Error",
            "180ms border · draft preserved",
            stage_bar(
                i.danger,
                row()
                    .gap(8.0)
                    .center_y()
                    .child(icon(&icons::ALERT, 15.0).color(i.danger))
                    .child(text("SMTP auth failed on me@alexrivera.example · 535").font(mono(size::XS)).color(i.danger).truncate()),
                row()
                    .gap(8.0)
                    .center_y()
                    .child(parts::button(i, "ss-07-reauth", "Re-auth", None, Tone::Ghost, Size::Sm))
                    .child(parts::button(i, "ss-07-retry", "Retry", None, Tone::Danger, Size::Sm)),
            ),
            "Window stays open · --color-danger 1px stroke · Retry or OAuth/IMAP re-auth",
            false,
        );

    // 08 Offline Queued
    let c08 = spec_card(
        "08",
        i.warning,
        "Offline Queued",
        "local outbox · auto-flush",
        stage_bar(
            i.border,
            row()
                .gap(8.0)
                .center_y()
                .child(parts::dot(i.warning, Some(motion::PULSE_QUEUE)).key("ss-08-dot"))
                .child(text("Will send when online").font(sans(size::SM, 400.0)).color(i.emphasis))
                .child(text("· Outbox").font(mono(size::XS)).color(i.muted)),
            row().gap(10.0).center_y().child(text("offline").font(mono(size::XS)).color(i.warning)).child(parts::button(
                i,
                "ss-08-queue",
                "Queue",
                Some("⌘ ↵"),
                Tone::Ghost,
                Size::Sm,
            )),
        ),
        "--color-warning dot · queues locally to Outbox & flushes on reconnect",
        false,
    );

    // 09 Scheduled
    let c09 = spec_card(
        "09",
        i.accent,
        "Scheduled",
        "180ms badge · accent CTA",
        stage_bar(
            i.border,
            row()
                .gap(8.0)
                .center_y()
                .child(
                    row()
                        .h(26.0)
                        .px(8.0)
                        .gap(6.0)
                        .center_y()
                        .fill(i.accent_soft)
                        .border(1.0, i.accent)
                        .child(icon(&icons::CLOCK, 13.0).color(i.accent))
                        .child(text("Sends Mon 9:00 AM").font(mono(size::XS)).color(i.accent))
                        .child(icon(&icons::CLOSE, 12.0).color(i.accent)),
                )
                .child(text("EST").font(mono(size::XS)).color(i.muted)),
            row().gap(12.0).center_y().child(text("draft saved").font(mono(size::XS)).color(i.muted)).child(
                row().center_y().child(parts::button(i, "ss-09-sched", "Schedule", Some("⌘ ↵"), Tone::Accent, Size::Sm)).child(chev(true)),
            ),
        ),
        "--color-accent-soft chip + accent CTA · editable in Scheduled until T-60s",
        false,
    );

    // 10 Send Motion Timeline
    let step_box = |grow: f32, ms: &str, caption: &str, fill_c: Color, border_c: Color, txt_c: Color| {
        col()
            .grow(grow)
            .gap(4.0)
            .child(
                row()
                    .w_full()
                    .h(22.0)
                    .px(8.0)
                    .center_y()
                    .fill(fill_c)
                    .border(1.0, border_c)
                    .child(text(ms.to_owned()).font(mono(size::XS)).color(txt_c)),
            )
            .child(text(caption.to_owned()).font(mono(size::XS)).color(i.muted))
    };
    let c10 = spec_card(
        "10",
        i.ink,
        "Send Motion Timeline",
        &format!("total handoff 540ms + {undo_s}s undo"),
        row()
            .w_full()
            .gap(4.0)
            .child(step_box(15.0, "120ms", "Press 0.98", i.hover, i.border_strong, i.ink))
            .child(step_box(22.0, "180ms", "Spin -> Check", i.accent_soft, i.accent, i.accent))
            .child(step_box(28.0, "240ms", "Lift 8px + Toast", i.bg, i.success, i.success))
            .child(step_box(35.0, &format!("{undo_ms}ms"), "Undo hold -> Commit", i.bg, i.border, i.emphasis)),
        "All curves --ease-out (0.32, 0.72, 0, 1) · zero bounce · 0px shift on reduce",
        true,
    );

    let header = row()
        .w_full()
        .pb(14.0)
        .mb(16.0)
        .justify_between()
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(
            col()
                .gap(4.0)
                .child(text("Penmail · 04 Compose · Interaction & Motion Spec").font(LABEL).text_case(TextCase::Uppercase).color(i.muted))
                .child(text("Composer Bottom Bar & Send States").font(mono(size::XXL).tracking(-0.48)).color(i.ink)),
        )
        .child(
            row()
                .fill(i.surface)
                .border(1.0, i.border)
                .child(
                    col()
                        .py(6.0)
                        .px(12.0)
                        .gap(2.0)
                        .child(text("Easing").font(LABEL).text_case(TextCase::Uppercase).color(i.muted))
                        .child(text("cubic-bezier(0.32, 0.72, 0, 1)").font(mono(size::XS)).color(i.emphasis)),
                )
                .child(
                    col()
                        .py(6.0)
                        .px(12.0)
                        .gap(2.0)
                        .border_sides([0.0, 0.0, 0.0, 1.0], i.border)
                        .child(text("Timing").font(LABEL).text_case(TextCase::Uppercase).color(i.muted))
                        .child(text("120ms press · 180ms morph · 240ms toast").font(mono(size::XS)).color(i.emphasis)),
                )
                .child(
                    col()
                        .py(6.0)
                        .px(12.0)
                        .gap(2.0)
                        .border_sides([0.0, 0.0, 0.0, 1.0], i.border)
                        .child(text("Reduced motion").font(LABEL).text_case(TextCase::Uppercase).color(i.muted))
                        .child(text("crossfade only · 0px shift").font(mono(size::XS)).color(i.emphasis)),
                ),
        );

    let left_col = col().grow(1.0).min_w(0.0).h_full().gap(12.0).child(c01).child(c02).child(c03).child(c04).child(c05);
    let right_col = col().grow(1.0).min_w(0.0).h_full().gap(12.0).child(c06).child(c07).child(c08).child(c09).child(c10);

    col()
        .key("send-states-board")
        .w_full()
        .h_full()
        .pt(24.0)
        .pb(22.0)
        .px(36.0)
        .fill(i.bg)
        .child(header)
        .child(row().w_full().grow(1.0).min_h(0.0).gap(20.0).child(left_col).child(right_col))
}

/// Used by `ui/mod.rs` to check whether the active compose should take over as an overlay.
pub(super) fn should_render_overlay(c: &Compose) -> bool {
    match c.surface {
        ComposeSurface::Focus => true,
        ComposeSurface::Window => !c.window_detached,
        ComposeSurface::Inline => false,
    }
}
