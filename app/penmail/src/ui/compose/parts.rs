//! Reusable Doop compose primitives: `CmpFromPill`, `CmpRecipient`, `CmpFormatBar`,
//! `CmpAttachment`, Markdown live preview renderer, and the send-state bottom bar (`compose-06`).

use pm_core::compose::{FormatAction, MdBlock, MdSpan, format_bytes, markdown_blocks};
use rune::{Color, El, FileDialogOptions, Icon, Key, KeyEvent, ScrollSpec, TextCase, Tx, col, el, icon, row, text, text_input};

use crate::compose::{Compose, RecipientChip, RecipientField, SendState, scheduled_chip_label};
use crate::icons;
use crate::motion::{self, Enter};
use crate::state::AppState;
use crate::theme::{Ink, LABEL, account_hue, mono, sans, size};
use crate::ui::parts::{self, Size, Spin, Tone, account_dot, kbd};
use crate::ui::tooltip;

// Local Lucide icons used only inside Compose chrome (keeps shared `icons.rs` untouched).
pub(super) static LIST: Icon = Icon {
    name: "pm-list",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><line x1="8" x2="21" y1="6" y2="6"/><line x1="8" x2="21" y1="12" y2="12"/><line x1="8" x2="21" y1="18" y2="18"/><line x1="3" x2="3.01" y1="6" y2="6"/><line x1="3" x2="3.01" y1="12" y2="12"/><line x1="3" x2="3.01" y1="18" y2="18"/></g>"#,
};
pub(super) static CHEVRON_LEFT: Icon = Icon {
    name: "pm-chevron-left",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="m15 18-6-6 6-6"/></g>"#,
};
pub(super) static CHEVRON_UP: Icon = Icon {
    name: "pm-chevron-up",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="m18 15-6-6-6 6"/></g>"#,
};
pub(super) static MAXIMIZE_2: Icon = Icon {
    name: "pm-maximize-2",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><polyline points="15 3 21 3 21 9"/><polyline points="9 21 3 21 3 15"/><line x1="21" x2="14" y1="3" y2="10"/><line x1="3" x2="10" y1="21" y2="14"/></g>"#,
};
pub(super) static MINIMIZE_2: Icon = Icon {
    name: "pm-minimize-2",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><polyline points="4 14 10 14 10 20"/><polyline points="20 10 14 10 14 4"/><line x1="14" x2="21" y1="10" y2="3"/><line x1="3" x2="10" y1="21" y2="14"/></g>"#,
};
pub(super) static MINUS: Icon = Icon {
    name: "pm-minus",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M5 12h14"/></g>"#,
};
pub(super) static TYPE_ICO: Icon = Icon {
    name: "pm-type",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M4 7V4h16v3"/><path d="M9 20h6"/><path d="M12 4v16"/></g>"#,
};
pub(super) static INFO: Icon = Icon {
    name: "pm-info",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="10"/><path d="M12 16v-4"/><path d="M12 8h.01"/></g>"#,
};

/// Decorative macOS traffic lights for in-window floating overlays & headless snapshots.
pub(super) fn traffic_lights(i: &Ink, active: bool) -> El {
    let dot = |hex: &str| el().size(12.0, 12.0).radius(6.0).fill(if active { crate::theme::c(hex) } else { i.border_strong });
    row()
        .gap(8.0)
        .center_y()
        .child(dot("#FF5F57").label("Close draft").help("Close draft").on_press(AppState::close_compose))
        .child(dot("#FEBC2E").label("Minimize draft").help("Minimize draft").on_press(AppState::minimize_compose))
        .child(
            dot("#28C840")
                .label("Toggle focus mode")
                .help("Toggle focus mode")
                .on_press_tx(|s: &mut AppState, tx: &mut Tx| s.toggle_focus_mode(Some(tx))),
        )
}

/// `CmpFromPill`: 26 pt pill showing account dot, mono email, optional muted provider, chevron.
pub(super) fn from_pill(i: &Ink, c: &Compose, show_provider: bool) -> El {
    let Some(ch) = c.choice() else {
        return text("No mailbox").font(mono(size::XS)).color(i.warning);
    };
    let mut pill = row()
        .key("compose-from")
        .role("button")
        .label(format!("From {}", ch.address.email))
        .focusable(true)
        .h(26.0)
        .px(8.0)
        .gap(8.0)
        .shrink()
        .min_w(0.0)
        .center_y()
        .fill(if c.from_open { i.accent_soft } else { i.subtle })
        .hover_fill(if c.from_open { i.accent_soft } else { i.hover })
        .border(1.0, if c.from_open { i.accent } else { i.border })
        .on_press(|s: &mut AppState| {
            if let Some(c) = s.compose.as_mut() {
                c.from_open = !c.from_open;
                c.later_open = false;
                c.autocomplete = None;
                c.templates.open = false;
                c.sig_open = false;
            }
        })
        // `dot-crossfade`: the account dot's colour cross-fades to the new identity's hue.
        .child(account_dot(ch.color, 7.0).key("from-dot").motion(motion::spring(motion::ROW)))
        // `slot-roll`: the address rolls through a clipped slot, up when picking a later
        // identity and down for an earlier one.
        .child(
            row()
                .key("from-slot")
                .h(18.0)
                .shrink()
                .min_w(0.0)
                .center_y()
                .clip_soft(0.0)
                .animate_layout()
                .frame_motion(motion::spring(motion::ROW))
                .child_exit(rune::Transition::roll(if c.from_dir < 0 { rune::Edge::Bottom } else { rune::Edge::Top }))
                .child(
                    text(ch.address.email.clone())
                        .key(format!("from-{}", c.from))
                        .font(mono(size::XS))
                        .color(i.ink)
                        .truncate()
                        .transition(rune::Transition::roll(if c.from_dir < 0 { rune::Edge::Top } else { rune::Edge::Bottom }))
                        .transition_motion(motion::out(motion::ROW), motion::out(motion::ROW)),
                ),
        );
    if show_provider {
        pill = pill.child(text(ch.provider_label.clone()).font(sans(size::XS, 400.0)).color(i.muted).pl(2.0).truncate());
    }
    pill.child(icon(if c.from_open { &CHEVRON_UP } else { &icons::CHEVRON_DOWN }, 12.0).color(if c.from_open { i.accent } else { i.icon }))
}

/// `CmpRecipient`: 28 pt chip with 20 pt circular initials avatar, display name, email on hover,
/// amber `EXT` tag for external domains, and `×` remove button.
pub(super) fn recipient_chip(i: &Ink, field: RecipientField, idx: usize, chip: &RecipientChip, highlighted: bool) -> El {
    let name = chip.address.display().to_owned();
    let show_email = highlighted && chip.address.name.is_some();
    let initials = chip.address.initials();
    let mut label_area = row()
        .h_full()
        .gap(6.0)
        .center_y()
        .on_press(move |s: &mut AppState| {
            if let Some(c) = s.compose.as_mut() {
                let target = (field, idx);
                c.highlighted_chip = if c.highlighted_chip == Some(target) { None } else { Some(target) };
            }
        })
        .child(
            row()
                .size(20.0, 20.0)
                .radius(10.0)
                .center()
                .fill(if highlighted { i.bg } else { i.hover })
                .border(1.0, if highlighted { i.border_strong } else { i.border })
                .child(text(initials).font(mono(10.5)).color(i.emphasis)),
        )
        .child(text(name).font(sans(size::SM, 400.0)).color(i.ink));
    if show_email {
        label_area = label_area.child(text(chip.address.email.clone()).font(mono(size::XS)).color(i.muted).pl(2.0));
    }
    if chip.external {
        label_area = label_area.child(
            row()
                .h(18.0)
                .px(5.0)
                .center_y()
                .fill(i.bg)
                .border(1.0, i.border)
                .child(text("EXT").font(LABEL).text_case(TextCase::Uppercase).color(i.warning)),
        );
    }
    row()
        .key(format!("rec-{}-{idx}", field.key()))
        .h(28.0)
        .pl(4.0)
        .pr(6.0)
        .gap(6.0)
        .center_y()
        .fill(if highlighted { i.hover } else { i.subtle })
        .hover_fill(i.hover)
        .border(1.0, if highlighted { i.border_strong } else { i.border })
        .child(label_area)
        .child(
            row()
                .key(format!("rec-rm-{}-{idx}", field.key()))
                .role("button")
                .label(format!("Remove {}", chip.address.email))
                .help(format!("Remove {}", chip.address.email))
                .focusable(true)
                .size(16.0, 16.0)
                .center()
                .on_press(move |s: &mut AppState| {
                    if let Some(c) = s.compose.as_mut() {
                        c.remove_chip(field, idx);
                    }
                })
                .child(icon(&icons::CLOSE, 11.0).color(if highlighted { i.emphasis } else { i.icon })),
        )
}

/// Editable recipient header row (`To` / `Cc` / `Bcc`) with chips, live autocomplete input, and
/// optional `Cc` / `Bcc` reveal toggles.
pub(super) fn recipient_row(
    i: &Ink,
    c: &Compose,
    field: RecipientField,
    label_text: &str,
    label_w: f32,
    px_h: f32,
    show_cc_bcc: bool,
) -> El {
    let active_ac = c.autocomplete.as_ref().is_some_and(|a| a.field == field);
    let chips = c.chips(field);
    let edit = c.field_edit(field);
    let placeholder = if chips.is_empty() {
        match field {
            RecipientField::To => "name@domain.example",
            RecipientField::Cc | RecipientField::Bcc => "Add recipient",
        }
    } else {
        ""
    };
    let input_key = match field {
        RecipientField::To => "compose-to",
        RecipientField::Cc => "compose-cc",
        RecipientField::Bcc => "compose-bcc",
    };
    let mut flow = row().grow(1.0).min_w(0.0).gap(6.0).flex_wrap().center_y();
    for (idx, chip) in chips.iter().enumerate() {
        let hi = c.highlighted_chip == Some((field, idx));
        flow = flow.child(recipient_chip(i, field, idx, chip, hi));
    }
    let input = text_input(edit, sans(size::MD, 400.0))
        .single_line()
        .key(input_key)
        .label(label_text)
        .placeholder(placeholder, i.muted)
        .caret_color(i.accent)
        .color(i.ink)
        .grow(1.0)
        .min_w(if chips.is_empty() || !edit.text.is_empty() { 110.0 } else { 24.0 })
        .h(26.0)
        .frame_motion(rune::Anim::INSTANT)
        .on_edit(move |s: &mut AppState| {
            let c = s.compose.as_mut().expect("compose open while editing recipient");
            c.field_edit_mut(field)
        })
        .on_input_key(move |s: &mut AppState, ev: &KeyEvent, tx: &mut Tx| recipient_input_key(s, field, ev, tx));
    flow = flow.child(input);

    let mut r = row()
        .w_full()
        .min_h(44.0)
        .py(7.0)
        .px(px_h)
        .gap(12.0)
        .center_y()
        .fill(if active_ac { i.subtle } else { rune::Color::TRANSPARENT })
        .border_sides([0.0, 0.0, 1.0, 0.0], if active_ac { i.accent } else { i.border })
        .child(text(label_text).font(LABEL).text_case(TextCase::Uppercase).color(if active_ac { i.accent } else { i.muted }).w(label_w))
        .child(flow);

    if active_ac {
        r = r.child(el().key("rec-ac-rule").pin(Some(0.0), Some(0.0), None, Some(0.0)).w(2.0).fill(i.accent));
    }

    if show_cc_bcc {
        let rev = |key: &'static str, lbl: &'static str, on: bool, toggle_cc: bool| {
            row()
                .key(key)
                .role("button")
                .label(lbl)
                .focusable(true)
                .h(22.0)
                .px(6.0)
                .center_y()
                .fill(if on { i.subtle } else { Color::TRANSPARENT })
                .hover_fill(i.hover)
                .border(1.0, if on { i.border } else { Color::TRANSPARENT })
                .on_press(move |s: &mut AppState| {
                    if let Some(c) = s.compose.as_mut() {
                        if toggle_cc {
                            c.show_cc = !c.show_cc;
                        } else {
                            c.show_bcc = !c.show_bcc;
                        }
                    }
                })
                .child(text(lbl).font(mono(size::XS)).color(if on { i.emphasis } else { i.muted }))
        };
        r = r.child(row().gap(4.0).center_y().child(rev("toggle-cc", "Cc", c.show_cc, true)).child(rev(
            "toggle-bcc",
            "Bcc",
            c.show_bcc,
            false,
        )));
    }
    r
}

fn recipient_input_key(s: &mut AppState, field: RecipientField, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if ev.mods.cmd {
        return super::compose_key(s, ev, tx);
    }
    match ev.key {
        Key::Down => {
            if let Some(c) = s.compose.as_mut()
                && let Some(ac) = c.autocomplete.as_mut()
                && !ac.suggestions.is_empty()
            {
                ac.selected = (ac.selected + 1).min(ac.suggestions.len() - 1);
                return true;
            }
            false
        }
        Key::Up => {
            if let Some(c) = s.compose.as_mut()
                && let Some(ac) = c.autocomplete.as_mut()
            {
                ac.selected = ac.selected.saturating_sub(1);
                return true;
            }
            false
        }
        Key::Enter | Key::Tab => {
            let mut handled = false;
            if let Some(c) = s.compose.as_mut() {
                if let Some(ac) = c.autocomplete.as_ref()
                    && ac.field == field
                    && !ac.suggestions.is_empty()
                {
                    let idx = ac.selected;
                    handled = c.pick_autocomplete(idx);
                } else if c.commit_input_chips(field) {
                    handled = true;
                }
            }
            if handled {
                let now = s.now_secs();
                let off = s.snooze_offset();
                let contacts = s.contacts.clone();
                if let Some(c) = s.compose.as_mut() {
                    c.refresh_schedule(now, off, &contacts);
                    c.refresh_from_hint(&contacts);
                }
                return true;
            }
            false
        }
        Key::Text(ref t) if t == "," => {
            if let Some(c) = s.compose.as_mut()
                && c.commit_input_chips(field)
            {
                return true;
            }
            false
        }
        Key::Backspace => {
            if let Some(c) = s.compose.as_mut()
                && c.field_edit(field).text.is_empty()
                && !c.chips(field).is_empty()
            {
                let last = c.chips(field).len() - 1;
                c.remove_chip(field, last);
                return true;
            }
            false
        }
        Key::Escape => super::compose_key(s, ev, tx),
        _ => false,
    }
}

/// `CmpFormatBar`: 36 pt toolbar with Bold/Italic | Link/List | Code/Quote and right-side controls.
pub(super) fn format_bar(i: &Ink, c: &Compose, flush: bool, focus_mode: bool) -> El {
    let fbtn =
        |key: &'static str, lbl: &'static str, shortcut: Option<&'static str>, ic: &'static Icon, action: FormatAction, active: bool| {
            let btn = row()
                .key(key)
                .role("button")
                .label(lbl)
                .focusable(true)
                .size(26.0, 26.0)
                .center()
                .fill(if active { i.accent_soft } else { Color::TRANSPARENT })
                .hover_fill(if active { i.accent_soft } else { i.hover })
                .on_press(move |s: &mut AppState| {
                    if let Some(c) = s.compose.as_mut() {
                        c.apply_format_action(action);
                    }
                })
                .child(icon(ic, 15.0).color(if active { i.accent } else { i.muted }));
            match shortcut {
                Some(sc) => tooltip::keys(btn, lbl, [sc]),
                None => btn.help(lbl),
            }
        };
    let sep = || el().w(1.0).h(14.0).mx(6.0).fill(i.border_strong.alpha(0.65));

    let mut right = row().gap(12.0).center_y();
    if focus_mode {
        let (words, _, mins) = c.word_stats();
        right = right.child(
            text(format!("{words} word{} · {mins} min read", if words == 1 { "" } else { "s" })).font(mono(size::XS)).color(i.muted),
        );
    } else if c.markdown {
        let md_pill = tooltip::keys(
            row()
                .key("compose-md-toggle")
                .role("button")
                .label("Turn off Markdown mode")
                .focusable(true)
                .h(22.0)
                .px(8.0)
                .gap(6.0)
                .center_y()
                .fill(i.accent_soft)
                .border(1.0, i.accent)
                .on_press(|s: &mut AppState| toggle_markdown(s))
                .child(el().size(6.0, 6.0).radius(3.0).fill(i.accent))
                .child(text("Markdown on · ⌘⇧M").font(mono(size::XS)).color(i.accent)),
            "Turn off Markdown mode",
            ["⌘⇧M"],
        );
        let preview_toggle = row().gap(8.0).center_y().child(text("Live preview").font(mono(size::XS)).color(i.emphasis)).child(
            parts::toggle(i, "compose-live-preview", "Live preview", c.live_preview).help("Show rendered Markdown side by side").on_press(
                |s: &mut AppState| {
                    if let Some(c) = s.compose.as_mut() {
                        c.live_preview = !c.live_preview;
                        let sz = if c.markdown && c.live_preview { (960.0, 696.0) } else { (760.0, 640.0) };
                        if let Some(h) = &s.compose_window {
                            h.resize(sz);
                        }
                    }
                },
            ),
        );
        right = right.child(md_pill).child(el().w(1.0).h(14.0).fill(i.border)).child(preview_toggle);
    } else {
        let md_btn = tooltip::keys(
            row()
                .key("compose-md-toggle")
                .role("button")
                .label("Markdown mode")
                .focusable(true)
                .gap(6.0)
                .center_y()
                .on_press(|s: &mut AppState| toggle_markdown(s))
                .child(text("Markdown").font(mono(size::XS)).color(i.muted))
                .child(kbd(i, "⌘⇧M")),
            "Turn on Markdown mode",
            ["⌘⇧M"],
        );
        let tpl_open = c.templates.open;
        let tpl_btn = tooltip::keys(
            row()
                .key("compose-templates-btn")
                .role("button")
                .label("Insert template")
                .focusable(true)
                .gap(6.0)
                .center_y()
                .on_press(|s: &mut AppState| {
                    let open = s.compose.as_ref().is_some_and(|c| c.templates.open);
                    if open {
                        if let Some(c) = s.compose.as_mut() {
                            c.templates.open = false;
                        }
                    } else {
                        s.open_templates(None);
                    }
                })
                .child(kbd(i, ";"))
                .child(text(if tpl_open { "templates open" } else { "templates" }).font(mono(size::XS)).color(if tpl_open {
                    i.accent
                } else {
                    i.muted
                })),
            "Insert template",
            [";"],
        );
        right = right.child(md_btn).child(el().w(1.0).h(12.0).fill(i.border)).child(tpl_btn);
    }

    row()
        .key("compose-format-bar")
        .w_full()
        .h(36.0)
        .pl(if flush { 0.0 } else { 14.0 })
        .pr(if flush { 0.0 } else { 20.0 })
        .gap(2.0)
        .center_y()
        .fill(if flush { Color::TRANSPARENT } else { i.subtle })
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(fbtn("fmt-bold", "Bold", Some("⌘B"), &icons::BOLD, FormatAction::Bold, false))
        .child(fbtn("fmt-italic", "Italic", Some("⌘I"), &icons::ITALIC, FormatAction::Italic, false))
        .child(sep())
        .child(fbtn("fmt-link", "Insert link", Some("⌘K"), &icons::LINK_2, FormatAction::Link, false))
        .child(fbtn("fmt-list", "Bulleted list", None, &LIST, FormatAction::List, false))
        .child(sep())
        .child(fbtn("fmt-code", "Code", None, &icons::CODE, FormatAction::Code, c.markdown))
        .child(fbtn("fmt-quote", "Quote", None, &icons::QUOTE, FormatAction::Quote, false))
        .child(el().grow(1.0))
        .child(right)
}

pub(super) fn toggle_markdown(s: &mut AppState) {
    if let Some(c) = s.compose.as_mut() {
        c.markdown = !c.markdown;
        let sz = if c.markdown && c.live_preview { (960.0, 696.0) } else { (760.0, 640.0) };
        if let Some(h) = &s.compose_window {
            h.resize(sz);
        }
    }
}

/// `CmpAttachment`: 30 pt attachment chip + total size summary.
pub(super) fn attachments_strip(i: &Ink, c: &Compose, flush: bool) -> Option<El> {
    if c.attachments.is_empty() && !c.drop_hover {
        return None;
    }
    let mut r = row()
        .key("compose-attachments")
        .w_full()
        .py(if flush { 12.0 } else { 10.0 })
        .px(if flush { 0.0 } else { 20.0 })
        .gap(8.0)
        .center_y()
        .flex_wrap()
        .fill(if c.drop_hover {
            i.accent_soft
        } else if flush {
            Color::TRANSPARENT
        } else {
            i.subtle
        })
        .border_sides([1.0, 0.0, 0.0, 0.0], if c.drop_hover { i.accent } else { i.border });

    if c.drop_hover && c.attachments.is_empty() {
        return Some(
            r.child(icon(&icons::PAPERCLIP, 14.0).color(i.accent))
                .child(text("Drop files here to attach (up to 25 MB)").font(mono(size::XS)).color(i.accent)),
        );
    }

    for (idx, a) in c.attachments.iter().enumerate() {
        r = r.child(attachment_chip(i, idx, &a.filename, a.size, false, true));
    }
    if c.drop_hover {
        r = r.child(text("Drop to attach").font(mono(size::XS)).color(i.accent));
    }
    r = r.child(el().grow(1.0)).child(text(c.attachment_summary()).font(mono(size::XS)).color(i.muted));
    Some(r)
}

pub(super) fn attachment_chip(i: &Ink, idx: usize, name: &str, size_bytes: u64, compact: bool, removable: bool) -> El {
    let h = if compact { 24.0 } else { 30.0 };
    let mut chip = row()
        .key(format!("att-{idx}"))
        .h(h)
        .pl(if compact { 8.0 } else { 10.0 })
        .pr(if compact && !removable {
            8.0
        } else if compact {
            6.0
        } else {
            8.0
        })
        .gap(if compact { 6.0 } else { 8.0 })
        .center_y()
        .fill(i.bg)
        .hover_fill(i.hover)
        .border(1.0, i.border)
        .child(icon(if compact { &icons::FILE_TEXT } else { &icons::PAPERCLIP }, if compact { 12.0 } else { 14.0 }).color(i.icon))
        .child(text(name.to_owned()).font(sans(if compact { size::XS } else { size::SM }, 400.0)).color(i.emphasis))
        .child(text(format_bytes(size_bytes)).font(mono(size::XS)).color(i.muted));
    if removable {
        chip = chip.child(
            row()
                .key(format!("att-rm-{idx}"))
                .role("button")
                .label(format!("Remove {name}"))
                .help(format!("Remove {name}"))
                .focusable(true)
                .size(16.0, 16.0)
                .center()
                .on_press(move |s: &mut AppState| {
                    if let Some(c) = s.compose.as_mut() {
                        c.remove_attachment(idx);
                    }
                })
                .child(icon(&icons::CLOSE, 12.0).color(i.icon)),
        );
    }
    chip
}

/// Opens the native OS multi-file picker to attach files to the active compose.
pub(super) fn open_attach_dialog(tx: &mut Tx) {
    let opts = FileDialogOptions { title: "Attach files".into(), ..Default::default() };
    tx.open_files(opts, |s: &mut AppState, res, _| {
        if let Ok(Some(paths)) = res
            && let Some(c) = s.compose.as_mut()
            && let Some(err) = c.add_files(&paths)
        {
            c.error = Some(err);
        }
    });
}

/// Renders `pm_core::compose::markdown_blocks` inside the Live Preview pane (`compose-03`).
pub(super) fn markdown_preview(i: &Ink, raw: &str) -> El {
    let blocks = markdown_blocks(raw);
    let mut stack = col().w_full().gap(12.0);
    if blocks.is_empty() {
        stack = stack.child(text("Preview updates as you type Markdown.").font(sans(size::SM, 400.0)).color(i.muted));
    }
    for block in blocks {
        let node = match block {
            MdBlock::Heading { level, text: heading } => {
                let sz = match level {
                    1 => size::XL,
                    2 => size::LG,
                    _ => size::BASE,
                };
                text(heading).font(mono(sz).tracking(-0.3)).color(i.ink).wrap()
            }
            MdBlock::Paragraph(spans) => render_spans(i, &spans, size::MD, i.emphasis),
            MdBlock::CodeBlock { lang, code } => {
                let mut box_col = col().w_full().fill(i.bg).border(1.0, i.border).px(14.0).py(12.0).gap(4.0);
                if !lang.trim().is_empty() {
                    box_col = box_col.child(
                        el().pin(None, Some(8.0), Some(10.0), None).child(text(lang.to_ascii_uppercase()).font(LABEL).color(i.muted)),
                    );
                }
                for line in code.lines() {
                    box_col = box_col.child(text(line.to_owned()).font(mono(size::XS).lh(20.0)).color(i.text).wrap());
                }
                box_col
            }
            MdBlock::ListItem { ordered, spans } => {
                let marker: El = match ordered {
                    Some(n) => text(format!("{n}.")).font(mono(size::XS)).color(i.muted).w(18.0),
                    None => el().size(5.0, 5.0).mt(7.0).fill(i.muted),
                };
                row().w_full().pl(4.0).gap(10.0).child(marker).child(render_spans(i, &spans, size::MD, i.emphasis).grow(1.0))
            }
            MdBlock::Blockquote(spans) => row()
                .w_full()
                .pl(12.0)
                .py(2.0)
                .border_sides([0.0, 0.0, 0.0, 2.0], i.border_strong)
                .child(render_spans(i, &spans, size::SM, i.muted).grow(1.0)),
            MdBlock::Rule => el().w_full().h(1.0).fill(i.border),
        };
        stack = stack.child(node);
    }
    col().w_full().grow(1.0).min_h(0.0).px(24.0).py(16.0).scroll(ScrollSpec { stick_bottom: false }).child(stack)
}

fn spans_plain(spans: &[MdSpan]) -> String {
    let mut out = String::new();
    for s in spans {
        out.push_str(&s.text);
    }
    out
}

fn render_spans(i: &Ink, spans: &[MdSpan], sz: f32, default_color: Color) -> El {
    let has_rich = spans.iter().any(|s| s.code || s.link || s.bold);
    if !has_rich {
        return text(spans_plain(spans)).font(sans(sz, 400.0).lh(sz * 1.55)).color(default_color).wrap();
    }
    let mut line = row().w_full().min_w(0.0).flex_wrap().gap(4.0).center_y();
    for sp in spans {
        if sp.code {
            line = line.child(
                row().px(5.0).py(1.0).fill(i.subtle).border(1.0, i.border).child(text(sp.text.clone()).font(mono(size::XS)).color(i.ink)),
            );
        } else if sp.link {
            line = line.child(text(sp.text.clone()).font(mono(size::SM)).color(i.accent));
        } else if sp.bold {
            for word in sp.text.split_whitespace() {
                line = line.child(text(word.to_owned()).font(sans(sz, 600.0).lh(sz * 1.55)).color(i.ink));
            }
        } else {
            for word in sp.text.split_whitespace() {
                line = line.child(text(word.to_owned()).font(sans(sz, 400.0).lh(sz * 1.55)).color(default_color));
            }
        }
    }
    line
}

/// Renders the compose bottom action bar for the active [`SendState`] (`compose-01`..`07`).
pub(super) fn bottom_bar(s: &AppState, i: &Ink, c: &Compose, focus_mode: bool) -> El {
    let now = s.now_secs();
    let offset = s.snooze_offset();
    let bar_h = if focus_mode { 56.0 } else { 48.0 };
    let (pl, pr) = if focus_mode { (0.0, 0.0) } else { (14.0, 20.0) };
    let sig_label = c
        .choice()
        .map(|ch| if c.sig_enabled { format!("Sig · {}", ch.sig_label) } else { "Sig · Off".into() })
        .unwrap_or_else(|| "Sig · Off".into());

    let border_top = match &c.send_state {
        SendState::Sent => i.success,
        SendState::Failed { .. } => i.danger,
        _ => i.border,
    };

    let mut footer = row()
        .key("compose-footer")
        .w_full()
        .h(bar_h)
        .pl(pl)
        .pr(pr)
        .center_y()
        .justify_between()
        .fill(if focus_mode { Color::TRANSPARENT } else { i.bg })
        .border_sides([1.0, 0.0, 0.0, 0.0], border_top);

    let left_tools = |dimmed: bool| {
        let mut r = row()
            .gap(4.0)
            .center_y()
            .child(tooltip::keys(
                parts::icon_button(i, "compose-attach", "Attach files", &icons::PAPERCLIP)
                    .on_press_tx(|_: &mut AppState, tx: &mut Tx| open_attach_dialog(tx)),
                "Attach files",
                ["⌘⇧A"],
            ))
            .child(tooltip::keys(
                parts::icon_button_active(i, "compose-schedule-icon", "Schedule send", &icons::CLOCK, c.later_open).on_press(
                    |s: &mut AppState| {
                        let now = s.now_secs();
                        let off = s.snooze_offset();
                        let contacts = s.contacts.clone();
                        if let Some(c) = s.compose.as_mut() {
                            c.later_open = !c.later_open;
                            if c.later_open {
                                c.from_open = false;
                                c.autocomplete = None;
                                c.templates.open = false;
                                c.sig_open = false;
                                c.refresh_schedule(now, off, &contacts);
                            }
                        }
                    },
                ),
                "Schedule send",
                ["⌘⇧↵"],
            ))
            .child(el().w(1.0).h(16.0).mx(6.0).fill(i.border))
            .child(
                row()
                    .key("compose-sig")
                    .role("button")
                    .label("Signature options")
                    .help("Choose signature")
                    .focusable(true)
                    .h(26.0)
                    .px(8.0)
                    .gap(6.0)
                    .center_y()
                    .fill(if c.sig_open { i.hover } else { Color::TRANSPARENT })
                    .hover_fill(i.hover)
                    .border(1.0, if c.sig_open { i.border_strong } else { i.border })
                    .on_press(|s: &mut AppState| {
                        if let Some(c) = s.compose.as_mut() {
                            c.sig_open = !c.sig_open;
                            c.from_open = false;
                            c.later_open = false;
                            c.templates.open = false;
                        }
                    })
                    .child(icon(&icons::PEN, 13.0).color(i.icon))
                    // `sig-roll`: signature name rolls through a clipped slot with From changes.
                    .child(
                        row()
                            .key("compose-sig-slot")
                            .h(16.0)
                            .center_y()
                            .clip_soft(0.0)
                            .animate_layout()
                            .frame_motion(motion::spring(motion::ROW))
                            .child_exit(rune::Transition::roll(if c.from_dir < 0 { rune::Edge::Bottom } else { rune::Edge::Top }))
                            .child(
                                text(sig_label.clone())
                                    .key(format!("compose-sig-{}-{}", c.from, c.sig_enabled))
                                    .font(mono(size::XS))
                                    .color(i.text)
                                    .transition(rune::Transition::roll(if c.from_dir < 0 { rune::Edge::Top } else { rune::Edge::Bottom }))
                                    .transition_motion(motion::out(motion::ROW), motion::out(motion::ROW)),
                            ),
                    )
                    .child(icon(&icons::CHEVRON_DOWN, 12.0).color(i.icon)),
            );
        if dimmed {
            r = r.opacity(0.4);
        }
        r
    };

    match &c.send_state {
        SendState::Idle => {
            let status_txt = c.saved_label(now);
            let status_col = if c.error.is_some() { i.danger } else { i.muted };
            let read_only = c.choice().is_some_and(|ch| ch.is_shared && ch.send_mode == pm_core::SendMode::None);
            let can_send = !read_only
                && (!c.to_addresses_string().is_empty() || !c.cc_addresses_string().is_empty() || !c.bcc_addresses_string().is_empty());
            let send_btn = parts::button(i, "compose-send", "Send", Some("⌘ ↵"), Tone::Ink, Size::Sm).on_press(AppState::send_compose);
            let send_btn = if can_send {
                tooltip::keys(send_btn, "Send message", ["⌘↵"])
            } else {
                send_btn.help("Add at least one recipient to send")
            };
            let chev = tooltip::keys(
                row()
                    .key("compose-later")
                    .role("button")
                    .label("Send later")
                    .focusable(true)
                    .size(24.0, 26.0)
                    .center()
                    .fill(if c.later_open { i.accent } else { i.ink })
                    .hover_fill(if c.later_open { i.accent } else { i.emphasis })
                    .border_sides([0.0, 0.0, 0.0, 1.0], if c.later_open { i.accent } else { i.border_strong })
                    .press_scale(0.98)
                    .on_press(|s: &mut AppState| {
                        let now = s.now_secs();
                        let off = s.snooze_offset();
                        let contacts = s.contacts.clone();
                        if let Some(c) = s.compose.as_mut() {
                            c.later_open = !c.later_open;
                            if c.later_open {
                                c.from_open = false;
                                c.autocomplete = None;
                                c.templates.open = false;
                                c.sig_open = false;
                                c.refresh_schedule(now, off, &contacts);
                            }
                        }
                    })
                    .child(icon(if c.later_open { &CHEVRON_UP } else { &icons::CHEVRON_DOWN }, 13.0).color(if c.later_open {
                        i.on_accent
                    } else {
                        i.on_ink
                    })),
                "Send options and schedule send",
                ["⌘⇧↵"],
            );
            let mut split = row().center_y().child(send_btn).child(chev);
            if read_only {
                split = split.opacity(0.45);
            } else if !can_send && c.error.is_none() {
                split = split.opacity(0.65);
            }
            let status_el = status_chip(i, c, status_txt, status_col);
            footer = footer
                .child(left_tools(false))
                .child(row().gap(12.0).center_y().child(status_el).child(follow_up_button(i, c)).child(split));
        }
        SendState::Sending => {
            let from = c.sender_email().to_owned();
            let sending_btn = row()
                .key("compose-send")
                .h(26.0)
                .min_w(112.0)
                .px(12.0)
                .gap(8.0)
                .center()
                .fill(i.ink)
                .child(parts::spinner("compose-send-spin", Spin::Sm, i.on_ink))
                .child(parts::live_label("compose-sending-lbl", i.on_ink, "Sending", motion::PULSE_PROGRESS));
            footer = footer.child(left_tools(true)).child(
                row()
                    .gap(12.0)
                    .center_y()
                    .child(text(format!("sending via {from}")).font(mono(size::XS)).color(i.accent))
                    .child(sending_btn),
            );
        }
        SendState::Sent => {
            let hue = c.choice().map(|ch| ch.color).unwrap_or(0);
            let provider = c.choice().map(|ch| ch.provider_label.clone()).unwrap_or_else(|| "SMTP".into());
            let sent_btn = row()
                .key("compose-send")
                .h(26.0)
                .min_w(112.0)
                .px(12.0)
                .gap(6.0)
                .center()
                .fill(i.success)
                .child(icon(&icons::CHECK, 14.0).color(i.on_ink).enter(motion::lift(0.0, 0.75), motion::ROW))
                .child(text("Sent").font(sans(size::SM, 500.0)).color(i.on_ink));
            footer = footer
                .child(
                    row()
                        .gap(8.0)
                        .center_y()
                        .child(account_dot(hue, 7.0))
                        .child(text(format!("dispatched · {provider}")).font(mono(size::XS)).color(i.success)),
                )
                .child(row().gap(12.0).center_y().child(text("lift ↑ 8px · fade").font(mono(size::XS)).color(i.muted)).child(sent_btn));
        }
        SendState::OfflineQueued => {
            let queue_btn = parts::button(i, "compose-send", "Queue", Some("⌘ ↵"), Tone::Ghost, Size::Sm).on_press(AppState::send_compose);
            footer = footer
                .child(
                    row()
                        .gap(8.0)
                        .center_y()
                        .child(parts::dot(i.warning, Some(motion::PULSE_QUEUE)).key("compose-offline-dot"))
                        .child(text("Will send when online").font(sans(size::SM, 400.0)).color(i.emphasis))
                        .child(text("· Outbox").font(mono(size::XS)).color(i.muted)),
                )
                .child(row().gap(10.0).center_y().child(text("offline").font(mono(size::XS)).color(i.warning)).child(queue_btn));
        }
        SendState::Scheduled { at } => {
            let chip_lbl = scheduled_chip_label(*at, offset);
            let tz = c.schedule.tz_short.clone();
            let sched_chip = row()
                .key("compose-scheduled-chip")
                .h(26.0)
                .px(8.0)
                .gap(6.0)
                .center_y()
                .fill(i.accent_soft)
                .border(1.0, i.accent)
                .enter(motion::rise(4.0), motion::ROW)
                .child(icon(&icons::CLOCK, 13.0).color(i.accent))
                .child(text(chip_lbl).font(mono(size::XS)).color(i.accent))
                .child(
                    row()
                        .key("compose-clear-schedule")
                        .role("button")
                        .label("Clear scheduled time")
                        .help("Clear scheduled time")
                        .focusable(true)
                        .size(16.0, 16.0)
                        .center()
                        .on_press(|s: &mut AppState| {
                            if let Some(c) = s.compose.as_mut() {
                                c.send_state = SendState::Idle;
                            }
                        })
                        .child(icon(&icons::CLOSE, 12.0).color(i.accent)),
                );
            let sched_btn =
                parts::button(i, "compose-send", "Schedule", Some("⌘ ↵"), Tone::Accent, Size::Sm).on_press(AppState::send_compose);
            let chev = row()
                .key("compose-later")
                .role("button")
                .label("Edit schedule")
                .help("Edit scheduled send time")
                .focusable(true)
                .size(24.0, 26.0)
                .center()
                .fill(i.accent)
                .border_sides([0.0, 0.0, 0.0, 1.0], i.border)
                .on_press(|s: &mut AppState| {
                    if let Some(c) = s.compose.as_mut() {
                        c.later_open = !c.later_open;
                    }
                })
                .child(icon(&icons::CHEVRON_DOWN, 12.0).color(i.on_accent));
            footer = footer.child(row().gap(8.0).center_y().child(sched_chip).child(text(tz).font(mono(size::XS)).color(i.muted))).child(
                row()
                    .gap(12.0)
                    .center_y()
                    .child(text(c.saved_label(now)).font(mono(size::XS)).color(i.muted))
                    .child(row().center_y().child(sched_btn).child(chev)),
            );
        }
        SendState::Failed { message, is_auth, .. } => {
            let mut actions = row().gap(8.0).center_y();
            if *is_auth {
                actions = actions.child(
                    parts::button(i, "compose-reauth", "Reconnect", None, Tone::Ghost, Size::Sm).on_press(AppState::reauth_compose_account),
                );
            }
            actions = actions
                .child(parts::button(i, "compose-retry", "Retry", None, Tone::Danger, Size::Sm).on_press(AppState::retry_compose_send));
            footer = footer
                .child(
                    row()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(8.0)
                        .center_y()
                        .child(icon(&icons::ALERT, 15.0).color(i.danger))
                        .child(text(message.clone()).font(mono(size::XS)).color(i.danger).truncate()),
                )
                .child(actions);
        }
    }
    footer
}

/// The footer status: the draft's save state, or, right after undo send, the `DRAFT RESTORED`
/// chip (`undo-chip-in`), which stays until the draft is edited.
pub(super) fn status_chip(i: &Ink, c: &Compose, status_txt: String, status_col: Color) -> El {
    if c.error.is_none() && c.restored.as_deref().is_some_and(|f| f == c.fingerprint()) {
        row()
            .key("compose-status")
            .h(20.0)
            .px(8.0)
            .center_y()
            .fill(i.accent_soft)
            .border(1.0, i.accent)
            .child(text("DRAFT RESTORED").font(mono(size::XS)).color(i.accent))
            .enter(motion::rise(4.0), motion::ROW)
            .enter_delay(0.16)
    } else {
        text(status_txt).font(mono(size::XS)).color(status_col).key("compose-status")
    }
}

/// The follow-up reminder toggle (Plus, lead decision 6): "remind me if no reply in N days".
fn follow_up_button(i: &Ink, c: &Compose) -> El {
    let toggle = |s: &mut AppState| {
        if let Some(c) = s.compose.as_mut() {
            c.follow_up_open = !c.follow_up_open;
            c.from_open = false;
            c.later_open = false;
            c.templates.open = false;
            c.sig_open = false;
        }
    };
    match c.follow_up_days {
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
            .on_press(toggle)
            .child(icon(&icons::BELL, 13.0).color(i.accent))
            .child(text(format!("No reply · {days}d")).font(mono(size::XS)).color(i.ink)),
        None => parts::icon_button(i, "compose-follow-up", "Remind if no reply", &icons::BELL).on_press(toggle),
    }
}

/// Visual helper for signature block displayed under body in Focus/Inline scenes.
pub(super) fn signature_preview_lines(c: &Compose) -> Option<(String, String)> {
    let ch = c.choice()?;
    let sig = c.active_signature_text()?;
    let mut lines = sig.lines().map(str::trim).filter(|l| !l.is_empty());
    let first_line = lines.next().unwrap_or(ch.address.display());
    let rest = lines.collect::<Vec<_>>().join(" · ");
    if !rest.is_empty() {
        return Some((first_line.to_owned(), rest));
    }
    let title = if first_line.eq_ignore_ascii_case(&ch.sig_label) { "Alex Rivera".to_owned() } else { first_line.to_owned() };
    Some((title, format!("{} · {}", ch.sig_label, ch.address.email)))
}

/// Account hue lookup helper for forwarded excerpts.
pub(super) fn acct_rule_color(hue: u8) -> Color {
    account_hue(hue)
}

/// Shared-mailbox From status strip rendered below the From row in both Compose Window and Inline Reply:
/// - `SendMode::OnBehalf`: slim neutral note ("Alex Rivera on behalf of Support") with hover tooltip.
/// - `SendMode::None`: pre-send warning banner asking whether to send from the parent address instead.
pub(super) fn shared_from_strip(i: &Ink, c: &Compose, pad_x: f32) -> Option<El> {
    let ch = c.choice()?;
    if !ch.is_shared {
        return None;
    }
    match ch.send_mode {
        pm_core::SendMode::OnBehalf => {
            let parent_name = ch.parent_name.as_deref().or(ch.parent_email.as_deref()).unwrap_or("Your account");
            let shared_lbl = ch.address.display();
            let tip = format!("Recipients see that you sent it for {shared_lbl}.");
            Some(
                row()
                    .key("compose-shared-on-behalf")
                    .w_full()
                    .px(pad_x)
                    .py(6.0)
                    .gap(8.0)
                    .center_y()
                    .fill(i.subtle)
                    .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                    .help(tip)
                    .child(icon(&INFO, 13.0).color(i.muted))
                    .child(text(format!("{parent_name} on behalf of {shared_lbl}")).font(mono(size::XS)).color(i.muted).truncate()),
            )
        }
        pm_core::SendMode::None => {
            let parent_email = ch.parent_email.as_deref().unwrap_or("your own mailbox");
            let msg = format!(
                "You can't send as {}. Send from {parent_email} instead? Recipients will see your own address, and the copy goes to your Sent Items.",
                ch.address.email
            );
            let btn_lbl = format!("Send from {parent_email}");
            Some(
                col()
                    .key("compose-shared-readonly-warn")
                    .w_full()
                    .px(pad_x)
                    .py(10.0)
                    .gap(8.0)
                    .fill(crate::theme::srgb_mix(i.surface, i.warning, 0.08))
                    .border_sides([0.0, 0.0, 1.0, 2.0], i.warning)
                    .child(
                        row()
                            .w_full()
                            .gap(8.0)
                            .items_start()
                            .child(icon(&icons::ALERT_TRIANGLE, 14.0).color(i.warning).mt(2.0))
                            .child(text(msg).font(sans(size::XS, 400.0).lh(18.0)).color(i.emphasis).wrap().grow(1.0)),
                    )
                    .child(
                        row()
                            .gap(8.0)
                            .center_y()
                            .child(
                                parts::button(i, "compose-send-parent", &btn_lbl, None, Tone::Ink, Size::Sm)
                                    .on_press(AppState::switch_compose_to_parent_and_send),
                            )
                            .child(parts::button(i, "compose-readonly-cancel", "Cancel", None, Tone::Quiet, Size::Sm).on_press(
                                |s: &mut AppState| {
                                    if let Some(c) = s.compose.as_mut() {
                                        c.from_open = true;
                                        c.error = None;
                                    }
                                },
                            )),
                    ),
            )
        }
        _ => None,
    }
}
