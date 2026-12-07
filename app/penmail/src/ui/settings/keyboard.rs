//! Settings > Keyboard (`settings-07-keyboard`):
//! command table with category & conflict filters, Penmail / Superhuman / Gmail presets,
//! conflict warning banner, live click-to-record shortcut remapper with `recpulse`/`recdot`
//! motion, and per-command / Reset all restoration.

use rune::{Color, El, Key, KeyEvent, col, el, icon, row, text};

use crate::icons;
use crate::keys::{Binding, Category, Command, Preset};
use crate::motion;
use crate::settings::{KeyFilter, setting_keys};
use crate::state::AppState;
use crate::theme::{Ink, mono, sans, size};
use crate::ui::parts::{Size, Tone, button, chip, chip_warn, kbd, label};

use super::{page_header, sec_head, segmented};

fn persist_keymap(s: &AppState) {
    if !s.sample {
        crate::worker::save_setting(setting_keys::KEYMAP, s.keymap.to_saved());
    }
}

/// Captures a live key press while recording a shortcut for a command.
pub(super) fn handle_record_key(s: &mut AppState, ev: &KeyEvent) -> bool {
    let Some(cmd) = s.settings.as_ref().and_then(|st| st.kb_recording) else { return false };
    if ev.key == Key::Escape {
        if let Some(st) = &mut s.settings {
            st.kb_recording = None;
        }
        return true;
    }
    let Some(binding) = Binding::from_event(ev) else {
        return true;
    };
    s.keymap.rebind(cmd, binding);
    if let Some(st) = &mut s.settings {
        st.kb_recording = None;
    }
    persist_keymap(s);
    let conflicts = s.keymap.conflicts_for(cmd);
    if let Some(other) = conflicts.first() {
        s.notice = Some((format!("Bound {} to {} (conflicts with {})", cmd.label(), binding.display(), other.label()), true));
    } else {
        s.notice = Some((format!("Bound {} to {}", cmd.label(), binding.display()), false));
    }
    true
}

fn warn_kbd(i: &Ink, cap: &str) -> El {
    row()
        .h(20.0)
        .min_w(20.0)
        .px(6.0)
        .center()
        .fill(i.bg)
        .border_sides([1.0, 1.0, 2.0, 1.0], i.warning)
        .radius(3.0)
        .child(text(cap).font(mono(size::XS)).color(i.warning))
}

fn binding_caps(i: &Ink, bindings: &[Binding], warning: bool) -> El {
    let mut seq = row().gap(4.0).center_y();
    for (bi, b) in bindings.iter().enumerate() {
        if bi > 0 {
            seq = seq.child(text("/").font(mono(size::XS)).color(i.muted).mx(2.0));
        }
        for cap in b.caps() {
            seq = seq.child(if warning { warn_kbd(i, &cap) } else { kbd(i, &cap) });
        }
    }
    seq
}

fn command_row(s: &AppState, i: &Ink, cmd: Command, narrow: bool) -> El {
    let cmd_w = if narrow { 140.0 } else { 176.0 };
    let sc_w = if narrow { 136.0 } else { 220.0 };
    let st_w = if narrow { 82.0 } else { 124.0 };
    let recording = s.settings.as_ref().is_some_and(|st| st.kb_recording == Some(cmd));
    let conflicts = s.keymap.conflicts_for(cmd);
    let has_conflict = !conflicts.is_empty();
    let custom = s.keymap.is_custom(cmd);
    let bindings = s.keymap.bindings_for(cmd);
    let defaults = s.keymap.default_bindings_for(cmd);
    let default_label = defaults.first().map(|b| b.display()).unwrap_or_default();

    let (bg, hover, left_bar) = if recording {
        (i.accent_soft, i.accent_soft, i.accent)
    } else if has_conflict {
        (i.warning.alpha(0.05), i.warning.alpha(0.09), i.warning)
    } else {
        (Color::TRANSPARENT, i.hover, Color::TRANSPARENT)
    };

    let shortcut_cell = if recording {
        // `recpulse` / `recdot` (settings-07): pulsing blue recording dot and focus box.
        let dot = motion::looped(el().key(format!("recdot-{}", cmd.id())).size(6.0, 6.0).radius(3.0).fill(i.accent), motion::PULSE_WAITING);
        let pill = row()
            .key(format!("rec-kbd-{}", cmd.id()))
            .h(26.0)
            .px(12.0)
            .gap(8.0)
            .center_y()
            .radius(3.0)
            .fill(i.bg)
            .border(1.0, i.accent)
            .child(dot)
            .child(text("Press new shortcut…").font(mono(size::XS)).color(i.ink));
        row().w(sc_w).child(motion::looped(pill, motion::PULSE_CHECK))
    } else if has_conflict {
        let other = conflicts[0].label();
        row()
            .w(sc_w)
            .gap(8.0)
            .center_y()
            .child(binding_caps(i, &bindings, true))
            .child(text(format!("Conflicts with {other}")).font(mono(size::XS)).color(i.warning).truncate())
    } else {
        row().w(sc_w).center_y().child(binding_caps(i, &bindings, false))
    };

    let status_cell = if recording {
        row().w(st_w).justify_end().gap(5.0).center_y().child(kbd(i, "Esc")).child(text("cancel").font(mono(size::XS)).color(i.muted))
    } else if has_conflict && custom {
        row().w(st_w).justify_end().child(
            row()
                .key(format!("kb-reset-{}", cmd.id()))
                .role("button")
                .label(format!("Reset {} to {default_label}", cmd.label()))
                .focusable(true)
                .px(4.0)
                .py(2.0)
                .hover_fill(i.hover)
                .on_press(move |s: &mut AppState| {
                    s.keymap.reset_command(cmd);
                    persist_keymap(s);
                })
                .child(text(format!("Reset to {default_label}")).font(mono(size::XS)).color(i.warning)),
        )
    } else if has_conflict {
        row().w(st_w).justify_end().child(
            row()
                .key(format!("kb-rebind-{}", cmd.id()))
                .role("button")
                .label(format!("Rebind {}", cmd.label()))
                .focusable(true)
                .px(4.0)
                .py(2.0)
                .hover_fill(i.hover)
                .on_press(move |s: &mut AppState| {
                    if let Some(st) = &mut s.settings {
                        st.kb_recording = Some(cmd);
                    }
                })
                .child(text("Rebind").font(mono(size::XS)).color(i.emphasis)),
        )
    } else if custom {
        row()
            .w(st_w)
            .justify_end()
            .gap(5.0)
            .center_y()
            .child(text("Custom").font(mono(size::XS)).color(i.muted))
            .child(text("·").font(mono(size::XS)).color(i.muted))
            .child(
                row()
                    .key(format!("kb-reset-{}", cmd.id()))
                    .role("button")
                    .label(format!("Reset {}", cmd.label()))
                    .focusable(true)
                    .px(3.0)
                    .py(2.0)
                    .hover_fill(i.hover)
                    .on_press(move |s: &mut AppState| {
                        s.keymap.reset_command(cmd);
                        persist_keymap(s);
                    })
                    .child(text("Reset").font(mono(size::XS)).color(i.emphasis)),
            )
    } else {
        row().w(st_w).justify_end().child(text("Default").font(mono(size::XS)).color(i.muted))
    };

    row()
        .key(format!("kb-row-{}", cmd.id()))
        .role("button")
        .label(format!("Record shortcut for {}", cmd.label()))
        .focusable(true)
        .w_full()
        .h(37.0)
        .px(12.0)
        .gap(14.0)
        .center_y()
        .fill(bg)
        .hover_fill(hover)
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(el().pin(Some(0.0), Some(0.0), None, Some(0.0)).w(2.0).fill(left_bar))
        .on_press(move |s: &mut AppState| {
            if let Some(st) = &mut s.settings {
                st.kb_recording = if st.kb_recording == Some(cmd) { None } else { Some(cmd) };
            }
        })
        .child(
            text(cmd.label())
                .font(sans(size::SM, 500.0))
                .color(if recording || has_conflict { i.ink } else { i.emphasis })
                .w(cmd_w)
                .truncate(),
        )
        .child(
            text(cmd.description())
                .font(sans(size::SM, 400.0))
                .color(if recording {
                    i.emphasis
                } else if has_conflict {
                    i.text
                } else {
                    i.muted
                })
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        )
        .child(shortcut_cell)
        .child(status_cell)
}

fn table_header(i: &Ink, narrow: bool) -> El {
    let cmd_w = if narrow { 140.0 } else { 176.0 };
    let sc_w = if narrow { 136.0 } else { 220.0 };
    let st_w = if narrow { 82.0 } else { 124.0 };
    row()
        .w_full()
        .h(26.0)
        .px(12.0)
        .gap(14.0)
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(label("Command", i.muted).w(cmd_w))
        .child(label("Description", i.muted).grow(1.0).min_w(0.0).truncate())
        .child(label("Shortcut", i.muted).w(sc_w))
        .child(row().w(st_w).justify_end().child(label("Status", i.muted)))
}

pub(super) fn keyboard(s: &AppState, i: &Ink, narrow: bool) -> El {
    let Some(st) = &s.settings else { return el() };
    let all = Command::ALL;
    let triage_cmds: Vec<Command> = all.iter().copied().filter(|c| c.category() == Category::Triage).collect();
    let nav_cmds: Vec<Command> = all.iter().copied().filter(|c| matches!(c.category(), Category::Navigation | Category::Penmail)).collect();
    let compose_cmds: Vec<Command> = all.iter().copied().filter(|c| c.category() == Category::Compose).collect();
    let conflicts = s.keymap.conflicts();
    let conflict_count = conflicts.len();

    let set_f = |f: KeyFilter| {
        move |s: &mut AppState| {
            if let Some(st) = &mut s.settings {
                st.kb_filter = f;
            }
        }
    };

    let chips = row()
        .gaps(6.0, 6.0)
        .center_y()
        .flex_wrap()
        .child(
            chip(i, "All", Some(all.len() as u32), false, st.kb_filter == KeyFilter::All).key("kb-f-all").on_press(set_f(KeyFilter::All)),
        )
        .child(
            chip(i, "Triage", Some(triage_cmds.len() as u32), false, st.kb_filter == KeyFilter::Triage)
                .key("kb-f-triage")
                .on_press(set_f(KeyFilter::Triage)),
        )
        .child(
            chip(i, "Navigation", Some(nav_cmds.len() as u32), false, st.kb_filter == KeyFilter::Navigation)
                .key("kb-f-nav")
                .on_press(set_f(KeyFilter::Navigation)),
        )
        .child(
            chip(i, "Compose", Some(compose_cmds.len() as u32), false, st.kb_filter == KeyFilter::Compose)
                .key("kb-f-compose")
                .on_press(set_f(KeyFilter::Compose)),
        )
        .child(
            chip_warn(i, "Conflicts", Some(conflict_count as u32), conflict_count > 0, st.kb_filter == KeyFilter::Conflicts)
                .key("kb-f-conflicts")
                .on_press(set_f(KeyFilter::Conflicts)),
        );

    let preset_seg = segmented(
        i,
        "kb-presets",
        vec![
            (
                "kb-preset-penmail",
                "Penmail",
                s.keymap.preset() == Preset::Penmail,
                Box::new(|s: &mut AppState| s.set_keymap_preset(Preset::Penmail)),
            ),
            (
                "kb-preset-superhuman",
                "Superhuman",
                s.keymap.preset() == Preset::Superhuman,
                Box::new(|s: &mut AppState| s.set_keymap_preset(Preset::Superhuman)),
            ),
            (
                "kb-preset-gmail",
                "Gmail",
                s.keymap.preset() == Preset::Gmail,
                Box::new(|s: &mut AppState| s.set_keymap_preset(Preset::Gmail)),
            ),
        ],
        false,
    );

    let filter_bar = row()
        .w_full()
        .justify_between()
        .center_y()
        .gaps(10.0, 12.0)
        .flex_wrap()
        .child(chips)
        .child(row().gap(8.0).center_y().child(label("Preset", i.muted)).child(preset_seg));

    let conflict_banner = if let Some((_, binding, cmds)) = conflicts.first() {
        let a = cmds[0];
        let b = cmds[1];
        let fix_cmd = if s.keymap.is_custom(b) { b } else { a };
        let def_str = s.keymap.default_bindings_for(fix_cmd).first().map(|x| x.display()).unwrap_or_default();
        row()
            .key("kb-conflict-banner")
            .w_full()
            .px(14.0)
            .py(9.0)
            .gap(12.0)
            .center_y()
            .fill(i.warning.alpha(0.06))
            .border(1.0, i.border)
            .child(el().pin(Some(0.0), Some(0.0), None, Some(0.0)).w(2.0).fill(i.warning))
            .child(icon(&icons::ALERT_TRIANGLE, 15.0).color(i.warning))
            .child(
                row()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(8.0)
                    .center_y()
                    .wrap()
                    .child(
                        text(format!("{conflict_count} shortcut conflict{}", if conflict_count == 1 { "" } else { "s" }))
                            .font(sans(size::SM, 500.0))
                            .color(i.warning),
                    )
                    .child(text("·").font(mono(size::XS)).color(i.muted))
                    .child(binding_caps(i, &[*binding], true))
                    .child(
                        text(format!("is bound to both {} and {} in Inbox scope.", a.label(), b.label()))
                            .font(sans(size::SM, 400.0))
                            .color(i.emphasis),
                    ),
            )
            .child(
                button(i, "kb-resolve-conflict", &format!("Reset {} to {def_str}", fix_cmd.label()), None, Tone::Ghost, Size::Sm).on_press(
                    move |s: &mut AppState| {
                        s.keymap.reset_command(fix_cmd);
                        persist_keymap(s);
                    },
                ),
            )
    } else {
        el()
    };

    let matches_filter = |cmd: Command| match st.kb_filter {
        KeyFilter::All => true,
        KeyFilter::Triage => cmd.category() == Category::Triage,
        KeyFilter::Navigation => matches!(cmd.category(), Category::Navigation | Category::Penmail),
        KeyFilter::Compose => cmd.category() == Category::Compose,
        KeyFilter::Conflicts => !s.keymap.conflicts_for(cmd).is_empty(),
    };

    let shown_triage: Vec<Command> = triage_cmds.iter().copied().filter(|c| matches_filter(*c)).collect();
    let shown_other: Vec<Command> = compose_cmds.iter().chain(nav_cmds.iter()).copied().filter(|c| matches_filter(*c)).collect();

    let mut page = col()
        .w_full()
        .gap(14.0)
        .child(page_header(
            i,
            "",
            "Keyboard",
            "Click any binding to record a new key chord. Custom bindings are stored in penmail.json.",
            button(i, "kb-reset-all", "Reset all", None, Tone::Ghost, Size::Sm).on_press(|s: &mut AppState| {
                s.keymap.reset_all();
                if let Some(st) = &mut s.settings {
                    st.kb_recording = None;
                }
                persist_keymap(s);
                s.notice = Some(("Reset all shortcuts to preset defaults".into(), false));
            }),
        ))
        .child(filter_bar);

    if conflict_count > 0 {
        page = page.child(conflict_banner);
    }

    if !shown_triage.is_empty() {
        let rec_part = if st.kb_recording.is_some_and(|c| shown_triage.contains(&c)) { " · 1 recording" } else { "" };
        let conf_part = if conflict_count > 0 { format!(" · {conflict_count} conflict") } else { String::new() };
        let meta = format!("{} of {} shown{rec_part}{conf_part}", shown_triage.len(), triage_cmds.len());
        let mut sec = col().w_full().child(sec_head(i, "Triage & actions", &meta)).child(table_header(i, narrow));
        for cmd in shown_triage {
            sec = sec.child(command_row(s, i, cmd, narrow));
        }
        page = page.child(sec);
    }

    if !shown_other.is_empty() {
        let mut sec = col().w_full().child(sec_head(i, "Navigation & compose", "Global & composer scope"));
        if st.kb_filter != KeyFilter::All {
            sec = sec.child(table_header(i, narrow));
        }
        for cmd in shown_other {
            sec = sec.child(command_row(s, i, cmd, narrow));
        }
        page = page.child(sec);
    }

    if st.kb_filter == KeyFilter::Conflicts && conflict_count == 0 {
        page = page.child(
            col()
                .w_full()
                .py(36.0)
                .items_center()
                .gap(6.0)
                .child(text("No shortcut conflicts").font(mono(size::MD)).color(i.ink))
                .child(text("Every shortcut in this preset maps to a unique command.").font(sans(size::SM, 400.0)).color(i.muted)),
        );
    }

    page
}
