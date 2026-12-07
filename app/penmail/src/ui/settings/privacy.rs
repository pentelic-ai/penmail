//! Settings > Privacy & advanced (`settings-08`).
//!
//! Local-first assurance card, privacy toggles (including On-device AI summaries), SQLite storage
//! usage + Compact, Undo send window (Off / 5 / 10 / 20 / 30 s, default 10 s), crash reports,
//! and portable `penmail.json` export/import (no secrets). The Developer section is intentionally
//! deferred out of 1.0 (lead decision 3).

use rune::{El, FileDialogOptions, Tx, col, el, icon, row, text};

use crate::icons;
use crate::settings::{PortableConfig, UNDO_WINDOW_OPTIONS, format_bytes};
use crate::state::AppState;
use crate::theme::{Ink, mono, sans, size};
use crate::ui::parts::{Size, Tone, button, toggle};

use super::{SegmentedItem, page_header, sec_head_sm, sec_head_tight, segmented, set_row_compact, set_row_styled};

fn persist_privacy(s: &AppState) {
    if !s.sample {
        crate::worker::save_setting(crate::settings::setting_keys::PRIVACY, s.prefs.privacy.clone());
        crate::worker::set_pref(crate::account::keys::AI_SUMMARIES, if s.prefs.privacy.ai_summaries { "true" } else { "false" });
    }
}

fn export_config(s: &mut AppState, tx: &mut Tx) {
    let json =
        PortableConfig::from_prefs(&s.prefs, &s.keymap, crate::settings::PortableCore::of(s)).with_accounts(&s.accounts).to_pretty_json();
    let opts = FileDialogOptions { title: "Export penmail.json".into(), file_name: Some("penmail.json".into()), ..Default::default() }
        .filter("JSON", &["json"]);
    tx.save_file(opts, move |s: &mut AppState, res, _| match res {
        Ok(Some(path)) => match std::fs::write(&path, &json) {
            Ok(()) => s.toast("Exported penmail.json"),
            Err(e) => s.toast(&format!("Export failed: {e}")),
        },
        Ok(None) => {}
        Err(e) => s.toast(&format!("Export failed: {e}")),
    });
}

fn import_config(tx: &mut Tx) {
    let opts = FileDialogOptions { title: "Import penmail.json".into(), ..Default::default() }.filter("JSON", &["json"]);
    tx.open_file(opts, |s: &mut AppState, res, tx| match res {
        Ok(Some(path)) => match std::fs::read_to_string(&path) {
            Ok(raw) => match serde_json::from_str::<PortableConfig>(&raw) {
                Ok(cfg) => {
                    let core = cfg.apply_into(&mut s.prefs, &mut s.keymap);
                    s.set_density(core.density);
                    s.set_undo_send_secs(core.undo_send_secs);
                    s.onboarding.preset = s.keymap.preset();
                    if !s.sample {
                        crate::worker::save_all_prefs(s.prefs.clone(), s.keymap.clone());
                    }
                    s.set_appearance(core.appearance, tx);
                    s.toast("Imported penmail.json");
                }
                Err(e) => s.toast(&format!("Invalid penmail.json: {e}")),
            },
            Err(e) => s.toast(&format!("Could not read file: {e}")),
        },
        Ok(None) => {}
        Err(e) => s.toast(&format!("Import failed: {e}")),
    });
}

fn code_line(i: &Ink, ln: usize, raw: &str) -> El {
    let mut body = row().grow(1.0).min_w(0.0).clip_soft(0.0);
    let bytes = raw.as_bytes();
    let mut pos = 0usize;
    while pos < bytes.len() {
        let b = bytes[pos];
        if b == b'"' {
            let start = pos;
            pos += 1;
            while pos < bytes.len() && bytes[pos] != b'"' {
                if bytes[pos] == b'\\' && pos + 1 < bytes.len() {
                    pos += 2;
                } else {
                    pos += 1;
                }
            }
            if pos < bytes.len() {
                pos += 1;
            }
            let tok = &raw[start..pos];
            // A JSON object key is immediately followed by optional spaces and ':'.
            let rest = raw[pos..].trim_start();
            let colr = if rest.starts_with(':') { i.muted } else { i.ink };
            body = body.child(text(tok).font(mono(size::XS).lh(19.0)).color(colr));
        } else if b.is_ascii_digit() || (b == b'-' && bytes.get(pos + 1).is_some_and(u8::is_ascii_digit)) {
            let start = pos;
            pos += 1;
            while pos < bytes.len() && (bytes[pos].is_ascii_digit() || bytes[pos] == b'.') {
                pos += 1;
            }
            body = body.child(text(&raw[start..pos]).font(mono(size::XS).lh(19.0)).color(i.accent));
        } else if raw[pos..].starts_with("true") {
            body = body.child(text("true").font(mono(size::XS).lh(19.0)).color(i.accent));
            pos += 4;
        } else if raw[pos..].starts_with("false") {
            body = body.child(text("false").font(mono(size::XS).lh(19.0)).color(i.accent));
            pos += 5;
        } else if raw[pos..].starts_with("null") {
            body = body.child(text("null").font(mono(size::XS).lh(19.0)).color(i.accent));
            pos += 4;
        } else {
            let start = pos;
            pos += 1;
            while pos < bytes.len()
                && bytes[pos] != b'"'
                && !bytes[pos].is_ascii_digit()
                && !raw[pos..].starts_with("true")
                && !raw[pos..].starts_with("false")
                && !raw[pos..].starts_with("null")
            {
                pos += 1;
            }
            body = body.child(text(&raw[start..pos]).font(mono(size::XS).lh(19.0)).color(i.muted));
        }
    }
    row()
        .w_full()
        .gap(10.0)
        .child(row().w(22.0).justify_end().child(text(ln.to_string()).font(mono(size::XS).lh(19.0)).color(i.muted)))
        .child(body)
}

pub(super) fn privacy(s: &AppState, i: &Ink) -> El {
    let Some(st) = &s.settings else { return el() };
    let priv_prefs = &s.prefs.privacy;
    let accts = s.accounts.len().max(1);

    let assurance = row()
        .mt(12.0)
        .w_full()
        .px(14.0)
        .py(10.0)
        .gap(14.0)
        .center_y()
        .fill(i.subtle)
        .border(1.0, i.border)
        .child(
            row()
                .size(28.0, 28.0)
                .center()
                .fill(i.success.alpha(0.10))
                .border(1.0, i.success.alpha(0.28))
                .child(icon(&icons::SHIELD_CHECK, 15.0).color(i.success)),
        )
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(text("Your mail never touches our servers").font(sans(size::MD, 500.0)).color(i.ink).wrap())
                .child(
                    text("Penmail talks directly to Microsoft, Resend, Fastmail, iCloud, and IMAP. Credentials stay in macOS Keychain, and your setup syncs end-to-end encrypted with keys Pentelic never holds.")
                        .font(sans(size::SM, 400.0).lh(18.0))
                        .color(i.muted)
                        .wrap(),
                ),
        )
        .child(
            row()
                .gap(6.0)
                .center_y()
                .child(icon(&icons::CHECK, 14.0).color(i.success))
                .child(text("E2E sync · MIT").font(mono(size::XS)).color(i.success)),
        );

    // Left column: Privacy toggles + Local storage bar.
    let read_receipts = row()
        .gap(6.0)
        .center_y()
        .child(icon(&icons::LOCK, 12.0).color(i.muted))
        .child(text("Never").font(mono(size::XS)).color(i.emphasis));

    let privacy_sec = col()
        .w_full()
        .child(sec_head_tight(i, "Privacy", &format!("Enforced on all {accts} accounts")))
        .child(set_row_compact(
            i,
            "Block remote images",
            "Load external images only when you click.",
            toggle(i, "block-images-toggle", "Block remote images", priv_prefs.block_remote_images).on_press(|s: &mut AppState| {
                s.prefs.privacy.block_remote_images = !s.prefs.privacy.block_remote_images;
                persist_privacy(s);
            }),
        ))
        .child(set_row_compact(
            i,
            "Tracker & UTM blocking",
            "Strip open-tracking pixels and UTM parameters.",
            toggle(i, "strip-trackers-toggle", "Tracker & UTM blocking", priv_prefs.strip_trackers).on_press(|s: &mut AppState| {
                s.prefs.privacy.strip_trackers = !s.prefs.privacy.strip_trackers;
                persist_privacy(s);
            }),
        ))
        .child(set_row_compact(i, "Read receipts", "Ignore MDN headers and never confirm opens.", read_receipts))
        // On-device AI (I): Apple FoundationModels only. Hidden entirely where this Mac can't run
        // it (macOS < 26, Intel, or Apple Intelligence off): no nag.
        .children(s.ai.availability.is_available().then(|| {
            set_row_compact(
                i,
                "On-device AI summaries",
                "Summarize threads, quick replies and morning briefings on-device with Apple FoundationModels. Never leaves your Mac.",
                toggle(i, "ai-summaries-toggle", "On-device AI summaries", priv_prefs.ai_summaries).on_press(AppState::toggle_ai_enabled),
            )
        }));

    // Local storage bar (10 GB cap).
    let stats = &st.loaded.storage;
    let cap_bytes: f32 = 10.0 * 1_073_741_824.0;
    let idx_frac = (stats.index_bytes as f32 / cap_bytes).clamp(0.0, 1.0);
    let att_frac = (stats.files_bytes as f32 / cap_bytes).clamp(0.0, (1.0 - idx_frac).max(0.0));
    let meta_frac = (stats.meta_bytes as f32 / cap_bytes).clamp(0.0, (1.0 - idx_frac - att_frac).max(0.0));
    let mut seg_bar = row().w_full().h(10.0).gap(2.0).padding(1.0).fill(i.bg).border(1.0, i.border);
    if idx_frac > 0.002 {
        seg_bar = seg_bar.child(el().h_full().w_frac(idx_frac).fill(i.ink));
    }
    if att_frac > 0.002 {
        seg_bar = seg_bar.child(el().h_full().w_frac(att_frac).fill(i.muted));
    }
    if meta_frac > 0.002 {
        seg_bar = seg_bar.child(el().h_full().w_frac(meta_frac).fill(i.icon));
    }
    let swatch = |colr: rune::Color, lbl: String| {
        row().gap(5.0).center_y().child(el().size(8.0, 8.0).fill(colr)).child(text(lbl).font(mono(size::XS)).color(i.muted))
    };
    let compact_label = if st.loaded.storage_compacting { "Compacting…" } else { "Compact" };
    let storage_sec = col().w_full().mt(10.0).child(sec_head_tight(i, "Local storage", "SQLite · 10 GB cap")).child(
        col()
            .w_full()
            .pt(12.0)
            .gap(10.0)
            .child(
                row()
                    .w_full()
                    .justify_between()
                    .center_y()
                    .child(text("Local index & attachment cache").font(sans(size::SM, 400.0)).color(i.emphasis))
                    .child(
                        row()
                            .gap(4.0)
                            .center_y()
                            .child(text(format_bytes(stats.total_bytes())).font(mono(size::XS)).color(i.ink))
                            .child(text("/ 10 GB").font(mono(size::XS)).color(i.muted)),
                    ),
            )
            .child(seg_bar)
            .child(
                row()
                    .w_full()
                    .pt(2.0)
                    .gap(12.0)
                    .justify_between()
                    .center_y()
                    .child(
                        row()
                            .grow(1.0)
                            .min_w(0.0)
                            .gaps(4.0, 12.0)
                            .center_y()
                            .flex_wrap()
                            .child(swatch(i.ink, format!("Index {}", format_bytes(stats.index_bytes))))
                            .child(swatch(i.muted, format!("Files {}", format_bytes(stats.files_bytes))))
                            .child(swatch(i.icon, format!("Meta {}", format_bytes(stats.meta_bytes)))),
                    )
                    .child(button(i, "privacy-compact", compact_label, None, Tone::Ghost, Size::Sm).on_press(|s: &mut AppState| {
                        if let Some(st) = &mut s.settings {
                            if st.loaded.storage_compacting {
                                return;
                            }
                            if s.sample {
                                st.loaded.storage.meta_bytes /= 2;
                                s.toast("Local database compacted");
                                return;
                            }
                            st.loaded.storage_compacting = true;
                        }
                        crate::worker::compact_storage();
                    })),
            ),
    );

    let left_col = col().grow(1.0).w(1.0).min_w(0.0).pr(28.0).child(privacy_sec).child(storage_sec);

    // Right column: Portable config penmail.json.
    let portable = PortableConfig::from_prefs(&s.prefs, &s.keymap, crate::settings::PortableCore::of(s)).with_accounts(&s.accounts);
    let preview_lines = portable.preview_json();
    let full_json = portable.to_pretty_json();
    let mut code_body = col().w_full().px(12.0).py(10.0).gap(1.0).grow(1.0);
    for (idx, line) in preview_lines.iter().enumerate() {
        code_body = code_body.child(code_line(i, idx + 1, line));
    }
    let copy_label = if st.json_copied { "Copied" } else { "Copy" };
    let code_box = col()
        .w_full()
        .grow(1.0)
        .fill(i.bg)
        .border(1.0, i.border)
        .child(
            row()
                .w_full()
                .h(28.0)
                .px(10.0)
                .gap(8.0)
                .justify_between()
                .center_y()
                .fill(i.subtle)
                .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                .child(text("~/.config/penmail/penmail.json").font(mono(size::XS)).color(i.emphasis).truncate())
                .child(
                    row()
                        .key("config-copy")
                        .role("button")
                        .label("Copy penmail.json")
                        .focusable(true)
                        .h(20.0)
                        .px(6.0)
                        .gap(5.0)
                        .center_y()
                        .hover_fill(i.hover)
                        .on_press_tx(move |s: &mut AppState, tx: &mut Tx| {
                            tx.copy(full_json.clone());
                            if let Some(st) = &mut s.settings {
                                st.json_copied = true;
                            }
                            s.toast("Copied penmail.json to clipboard");
                        })
                        .child(icon(&icons::COPY, 12.0).color(if st.json_copied { i.success } else { i.muted }))
                        .child(text(copy_label).font(mono(size::XS)).color(if st.json_copied { i.success } else { i.muted })),
                ),
        )
        .child(code_body);

    let right_col = col()
        .grow(1.06)
        .w(1.0)
        .min_w(0.0)
        .pl(28.0)
        .border_sides([0.0, 0.0, 0.0, 1.0], i.border)
        .child(sec_head_tight(i, "Config · penmail.json", "Portable · secrets excluded"))
        .child(
            row()
                .w_full()
                .py(10.0)
                .gap(10.0)
                .justify_between()
                .center_y()
                .child(
                    text("Sync rules, signatures, and shortcuts in Git.").font(sans(size::SM, 400.0)).color(i.muted).grow(1.0).truncate(),
                )
                .child(
                    row()
                        .gap(6.0)
                        .child(
                            button(i, "config-import", "Import", None, Tone::Ghost, Size::Sm)
                                .on_press_tx(|_: &mut AppState, tx: &mut Tx| import_config(tx)),
                        )
                        .child(
                            button(i, "config-export", "Export", None, Tone::Ghost, Size::Sm)
                                .on_press_tx(|s: &mut AppState, tx: &mut Tx| export_config(s, tx)),
                        ),
                ),
        )
        .child(code_box);

    // Bottom full-width section: Composing & diagnostics (replaces deferred Developer section).
    let undo_items: Vec<SegmentedItem<'_>> = UNDO_WINDOW_OPTIONS
        .iter()
        .map(|&secs| {
            let key: &'static str = match secs {
                0 => "undo-win-0",
                5 => "undo-win-5",
                10 => "undo-win-10",
                20 => "undo-win-20",
                _ => "undo-win-30",
            };
            let label: &'static str = match secs {
                0 => "Off",
                5 => "5s",
                10 => "10s",
                20 => "20s",
                _ => "30s",
            };
            (
                key,
                label,
                s.undo_send_secs == secs,
                Box::new(move |s: &mut AppState| s.set_undo_send_secs(secs)) as Box<dyn Fn(&mut AppState)>,
            )
        })
        .collect();

    let never_collected = row()
        .gap(6.0)
        .center_y()
        .child(icon(&icons::LOCK, 12.0).color(i.muted))
        .child(text("Never").font(mono(size::XS)).color(i.emphasis));

    let crash_control = row().gap(8.0).center_y().child(text("Off by default").font(mono(size::XS)).color(i.muted)).child(
        toggle(i, "crash-toggle", "Send crash reports", s.crash_reports).on_press(|s: &mut AppState| {
            s.crash_reports = !s.crash_reports;
            if !s.sample {
                crate::worker::set_pref(crate::account::keys::CRASH_REPORTS, if s.crash_reports { "true" } else { "false" });
            }
        }),
    );

    let bottom_sec = col()
        .w_full()
        .mt(4.0)
        .child(sec_head_sm(i, "Diagnostics", "Nothing personal · no mail, addresses or IP"))
        .child(set_row_compact(
            i,
            "Undo send window",
            "Hold outgoing mail briefly so you can cancel before it leaves your Mac. Default is 10s.",
            segmented(i, "undo-send-seg", undo_items, true),
        ))
        .child(set_row_compact(
            i,
            "Send crash reports",
            "If Penmail crashes, send the stack trace, app version, macOS version and Mac model to Pentelic. Kept 90 days.",
            crash_control,
        ))
        .child(set_row_compact(
            i,
            "Active-today flag",
            "Once a day Penmail tells Pentelic this account was active, for user counts. It carries only the app version.",
            text("Always on").font(mono(size::XS)).color(i.muted),
        ))
        .child(
            set_row_styled(
                i,
                "Never collected",
                "Mail, subjects, addresses, contacts, connected mailboxes, provider tokens, rules or folder names.",
                never_collected,
                7.0,
                i.emphasis,
                false,
            )
            .key("priv-never-collected"),
        );

    col()
        .w_full()
        .child(page_header(
            i,
            "",
            "Privacy & advanced",
            "Direct server connections, local SQLite cache, portable JSON configuration, and what Penmail sends.",
            button(i, "open-data-folder", "Open data folder", None, Tone::Ghost, Size::Sm).on_press(|s: &mut AppState| {
                if !s.sample {
                    crate::worker::open_data_folder();
                } else {
                    s.toast("Data folder: ~/Library/Application Support/Penmail");
                }
            }),
        ))
        .child(assurance)
        .child(row().mt(12.0).w_full().items_stretch().child(left_col).child(right_col))
        .child(bottom_sec)
}
