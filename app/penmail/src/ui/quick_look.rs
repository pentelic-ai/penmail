//! In-window Quick Look sheet (`reading-09-attachments-quick-look`): a 900x640 sheet over a
//! dimmed scrim (leaving the 24 pt status bar crisp) with Download, Share, Open in Preview,
//! page thumbnails, PDF/file viewport, attachment filmstrip, and zoom controls.

use pm_core::Attachment;
use rune::{El, Icon, Tx, col, el, icon, row, text};

use crate::icons;
use crate::motion::{self, Enter};
use crate::reader_state::QuickLookPage;
use crate::state::AppState;
use crate::theme::{Ink, mono, paper_ink, sans, size};
use crate::ui::parts::{icon_button, label};
use crate::ui::tooltip;

pub fn overlay(s: &AppState, i: &Ink) -> El {
    let Some(ql) = &s.reader.quick_look else {
        return el();
    };
    let files = s.reader.file_attachments();
    let Some(att) = files.get(ql.index).copied() else {
        return el();
    };
    let active_idx = ql.index;
    let is_pdf = att.is_pdf();
    let total_pages = ql.total_pages.max(1);
    let page_idx = ql.page.min(total_pages - 1);

    let meta = if is_pdf {
        format!("· {} · Page {} of {}", pm_core::format_size(att.size), page_idx + 1, total_pages)
    } else {
        format!("· {} · {}", pm_core::format_size(att.size), att.ext_label())
    };

    let ql_btn = |key: &str, lbl: &str, ic: &'static Icon, primary: bool| {
        let mut b = row()
            .key(key)
            .role("button")
            .label(lbl)
            .focusable(true)
            .h(28.0)
            .px(10.0)
            .gap(6.0)
            .center_y()
            .fill(if primary { i.ink } else { i.subtle })
            .hover_fill(if primary { i.emphasis } else { i.hover })
            .border(1.0, if primary { i.ink } else { i.border })
            .press_scale(0.98)
            .press_motion(motion::out(motion::FAST), motion::out(motion::FAST));
        let fg = if primary { i.on_ink } else { i.emphasis };
        b = b.child(icon(ic, 14.0).color(fg)).child(text(lbl).font(sans(size::XS, 500.0)).color(fg));
        b
    };

    let toolbar = row()
        .key("ql-toolbar")
        .w_full()
        .h(44.0)
        .pl(14.0)
        .pr(8.0)
        .gap(8.0)
        .center_y()
        .fill(i.bg)
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(icon(file_icon(att), 16.0).color(i.accent))
        .child(text(att.filename.clone()).font(mono(size::SM)).color(i.ink).truncate())
        .child(text(meta).font(mono(size::XS)).color(i.muted))
        .child(el().grow(1.0))
        .child(
            ql_btn("ql-download", "Download", &icons::DOWNLOAD, false)
                .help("Save attachment to your Mac")
                .on_press_tx(move |s: &mut AppState, tx: &mut Tx| s.save_attachment(active_idx, tx)),
        )
        .child(
            ql_btn("ql-share", "Share", &icons::SHARE, false)
                .help("Share attachment via macOS Share Sheet")
                .on_press_tx(move |s: &mut AppState, tx: &mut Tx| s.share_attachment(active_idx, "ql-share", tx)),
        )
        .child(
            ql_btn("ql-open-preview", "Open in Preview", &icons::EXTERNAL, true)
                .help("Open attachment in macOS Preview")
                .on_press(move |s: &mut AppState| s.open_attachment_in_preview(active_idx)),
        )
        .child(el().w(1.0).h(18.0).mx(2.0).fill(i.border))
        .child(tooltip::keys(
            icon_button(i, "ql-close", "Close Quick Look", &icons::CLOSE).on_press(AppState::close_quick_look),
            "Close Quick Look",
            ["Esc"],
        ));

    // Left page thumbnails rail (for PDFs).
    let p = paper_ink();
    let thumb_rail = is_pdf.then(|| {
        let mut rail = col()
            .key("ql-thumbs")
            .w(148.0)
            .h_full()
            .fill(i.bg)
            .border_sides([0.0, 1.0, 0.0, 0.0], i.border)
            .py(10.0)
            .px(12.0)
            .gap(8.0)
            .items_center()
            .child(
                row()
                    .w_full()
                    .justify_between()
                    .center_y()
                    .child(label("Pages", i.muted))
                    .child(text(format!("{} / {}", page_idx + 1, total_pages)).font(mono(size::XS)).color(i.muted)),
            );
        for pg in 0..total_pages.min(4) {
            let active = pg == page_idx;
            rail = rail.child(
                col()
                    .key(format!("ql-thumb-{pg}"))
                    .role("button")
                    .label(format!("Page {}", pg + 1))
                    .focusable(true)
                    .gap(4.0)
                    .items_center()
                    .on_press(move |s: &mut AppState| {
                        if let Some(q) = s.reader.quick_look.as_mut() {
                            q.page = pg;
                        }
                    })
                    .child(thumbnail_page(&p, i, pg, active))
                    .child(text(format!("{:02}", pg + 1)).font(mono(size::XS)).color(if active { i.accent } else { i.muted })),
            );
        }
        rail
    });

    // Right main viewport.
    let viewport_inner = if is_pdf && let Some(page) = ql.pages.get(page_idx).or_else(|| ql.pages.first()) {
        pdf_page_view(&p, page, page_idx + 1, total_pages, ql.zoom)
    } else {
        generic_file_preview(i, att, active_idx, ql.zoom)
    };

    let viewport = col().key("ql-viewport").grow(1.0).min_w(0.0).h_full().fill(i.subtle).py(14.0).px(28.0).center().child(viewport_inner);

    let mut split = row().w_full().grow(1.0).min_h(0.0);
    if let Some(rail) = thumb_rail {
        split = split.child(rail);
    }
    split = split.child(viewport);

    // Bottom filmstrip + zoom control.
    let mut strip =
        row().key("ql-filmstrip").w_full().h(44.0).px(12.0).gap(6.0).center_y().fill(i.bg).border_sides([1.0, 0.0, 0.0, 0.0], i.border);
    for (idx, file) in files.iter().enumerate() {
        let on = idx == active_idx;
        strip = strip.child(
            row()
                .key(format!("ql-tab-{idx}"))
                .role("button")
                .label(file.filename.clone())
                .focusable(true)
                .h(28.0)
                .px(7.0)
                .gap(5.0)
                .center_y()
                .fill(if on { i.accent_soft } else { i.subtle })
                .hover_fill(if on { i.accent_soft } else { i.hover })
                .border(1.0, if on { i.accent } else { i.border })
                .on_press(move |s: &mut AppState| s.open_quick_look(idx))
                .child(icon(file_icon(file), 13.0).color(if on { i.accent } else { i.icon }))
                .child(text(file.filename.clone()).font(sans(size::XS, 400.0)).color(if on { i.ink } else { i.muted })),
        );
    }
    strip = strip.child(el().grow(1.0)).child(el().w(1.0).h(16.0).mr(4.0).fill(i.border)).child(
        row()
            .gap(8.0)
            .center_y()
            .child(tooltip::keys(
                row()
                    .key("ql-zoom-out")
                    .role("button")
                    .label("Zoom out")
                    .focusable(true)
                    .px(4.0)
                    .h(22.0)
                    .center()
                    .hover_fill(i.hover)
                    .on_press(|s: &mut AppState| {
                        if let Some(q) = s.reader.quick_look.as_mut() {
                            q.zoom_out();
                        }
                    })
                    .child(text("-").font(mono(size::XS)).color(i.muted)),
                "Zoom out",
                ["-"],
            ))
            .child(text(format!("{}%", ql.zoom)).font(mono(size::XS)).color(i.emphasis))
            .child(tooltip::keys(
                row()
                    .key("ql-zoom-in")
                    .role("button")
                    .label("Zoom in")
                    .focusable(true)
                    .px(4.0)
                    .h(22.0)
                    .center()
                    .hover_fill(i.hover)
                    .on_press(|s: &mut AppState| {
                        if let Some(q) = s.reader.quick_look.as_mut() {
                            q.zoom_in();
                        }
                    })
                    .child(text("+").font(mono(size::XS)).color(i.muted)),
                "Zoom in",
                ["+"],
            )),
    );

    let sheet = col()
        .key("quick-look-sheet")
        .role("dialog")
        .label(format!("Quick Look: {}", att.filename))
        .modal(true, AppState::close_quick_look)
        .on_key_preview(crate::keys::handle_quick_look_key_layer)
        .key_layer(crate::keys::handle_quick_look_key_layer)
        .size(900.0, 640.0)
        .padding(1.0)
        .fill(i.surface)
        .border(1.0, i.border_strong)
        .shadow(24.0, 64.0, i.shadow)
        .enter(motion::lift(6.0, 0.985), motion::PANE)
        .child(toolbar)
        .child(split)
        .child(strip);

    // Pin scrim above the 24 pt status bar so StatusBar stays completely crisp (`inset: 0 0 24px 0`).
    el().key("quick-look-layer")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(24.0))
        .fill(i.scrim)
        .child(col().w_full().h_full().pt(38.0).items_center().justify_center().child(sheet))
}

fn thumbnail_page(p: &Ink, dark: &Ink, pg: usize, active: bool) -> El {
    let mut box_el = col()
        .size(78.0, 92.0)
        .fill(p.surface)
        .border(if active { 2.0 } else { 1.0 }, if active { dark.accent } else { dark.border })
        .padding(6.0)
        .gap(3.0);
    match pg {
        0 => {
            box_el = box_el
                .child(
                    row()
                        .w_full()
                        .pb(3.0)
                        .justify_between()
                        .border_sides([0.0, 0.0, 1.0, 0.0], p.border)
                        .child(el().w(26.0).h(3.0).fill(p.emphasis))
                        .child(el().w(14.0).h(3.0).fill(p.border_strong)),
                )
                .child(el().w(48.0).h(4.0).mt(2.0).fill(p.emphasis))
                .child(
                    col()
                        .w_full()
                        .mt(2.0)
                        .padding(3.0)
                        .gap(3.0)
                        .fill(p.subtle)
                        .border(1.0, p.border)
                        .child(
                            row()
                                .w_full()
                                .gap(3.0)
                                .child(el().grow(1.0).h(3.0).fill(p.border_strong))
                                .child(el().grow(1.0).h(3.0).fill(p.border_strong)),
                        )
                        .child(
                            row()
                                .w_full()
                                .gap(3.0)
                                .child(el().grow(1.0).h(3.0).fill(p.border_strong))
                                .child(el().grow(1.0).h(3.0).fill(p.border_strong)),
                        ),
                )
                .child(el().w_full().h(2.0).mt(3.0).fill(p.border_strong))
                .child(el().w(58.0).h(2.0).fill(p.border_strong))
                .child(el().w(52.0).h(2.0).fill(p.border_strong))
                .child(
                    col()
                        .w_full()
                        .mt(3.0)
                        .py(2.0)
                        .pl(4.0)
                        .pr(2.0)
                        .gap(2.0)
                        .fill(p.accent_soft)
                        .border_sides([0.0, 0.0, 0.0, 2.0], p.accent)
                        .child(el().w(50.0).h(2.0).fill(p.text))
                        .child(el().w(40.0).h(2.0).fill(p.text)),
                )
                .child(el().w(54.0).h(2.0).mt(3.0).fill(p.border_strong))
                .child(el().w(40.0).h(2.0).fill(p.border_strong));
        }
        1 => {
            box_el = box_el
                .child(el().w(36.0).h(3.0).fill(p.emphasis))
                .child(el().w_full().h(2.0).mt(3.0).fill(p.border_strong))
                .child(el().w(58.0).h(2.0).fill(p.border_strong))
                .child(el().w(50.0).h(2.0).fill(p.border_strong))
                .child(
                    col()
                        .w_full()
                        .mt(4.0)
                        .padding(4.0)
                        .gap(3.0)
                        .border(1.0, p.border)
                        .child(
                            row()
                                .w_full()
                                .justify_between()
                                .child(el().w(26.0).h(2.0).fill(p.text))
                                .child(el().w(14.0).h(2.0).fill(p.text)),
                        )
                        .child(
                            row()
                                .w_full()
                                .justify_between()
                                .child(el().w(30.0).h(2.0).fill(p.border_strong))
                                .child(el().w(14.0).h(2.0).fill(p.border_strong)),
                        )
                        .child(
                            row()
                                .w_full()
                                .justify_between()
                                .child(el().w(22.0).h(2.0).fill(p.border_strong))
                                .child(el().w(14.0).h(2.0).fill(p.border_strong)),
                        ),
                )
                .child(el().w(56.0).h(2.0).mt(4.0).fill(p.border_strong))
                .child(el().w(44.0).h(2.0).fill(p.border_strong));
        }
        2 => {
            box_el = box_el
                .child(el().w(32.0).h(3.0).fill(p.emphasis))
                .child(el().w(60.0).h(2.0).mt(3.0).fill(p.border_strong))
                .child(el().w_full().h(2.0).fill(p.border_strong))
                .child(el().w(54.0).h(2.0).fill(p.border_strong))
                .child(el().w(40.0).h(3.0).mt(6.0).fill(p.emphasis))
                .child(el().w(58.0).h(2.0).mt(2.0).fill(p.border_strong))
                .child(el().w(54.0).h(2.0).fill(p.border_strong))
                .child(el().w(44.0).h(2.0).fill(p.border_strong));
        }
        _ => {
            box_el = box_el
                .child(el().w(34.0).h(3.0).fill(p.emphasis))
                .child(el().w(58.0).h(2.0).mt(3.0).fill(p.border_strong))
                .child(el().w(50.0).h(2.0).fill(p.border_strong))
                .child(el().grow(1.0))
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .pt(6.0)
                        .child(
                            col()
                                .grow(1.0)
                                .pt(3.0)
                                .border_sides([1.0, 0.0, 0.0, 0.0], p.text)
                                .child(el().w(22.0).h(2.0).fill(p.border_strong)),
                        )
                        .child(
                            col()
                                .grow(1.0)
                                .pt(3.0)
                                .border_sides([1.0, 0.0, 0.0, 0.0], p.text)
                                .child(el().w(22.0).h(2.0).fill(p.border_strong)),
                        ),
                );
        }
    }
    box_el
}

fn pdf_page_view(p: &Ink, page: &QuickLookPage, page_num: usize, total_pages: usize, zoom: u16) -> El {
    let scale = (zoom as f32 / 100.0).clamp(0.75, 1.25);
    let page_w = (500.0 * scale).min(640.0);

    let mut terms_grid = row().w_full().mt(10.0).fill(p.subtle).border(1.0, p.border);
    for (idx, (k, v)) in page.terms.iter().enumerate() {
        let mut cell = col()
            .grow(1.0)
            .min_w(0.0)
            .py(5.0)
            .px(9.0)
            .child(text(k.clone()).font(mono(size::XS)).color(p.muted))
            .child(text(v.clone()).font(sans(size::XS, 600.0)).color(p.ink).mt(2.0));
        if idx + 1 < page.terms.len() {
            cell = cell.border_sides([0.0, 1.0, 0.0, 0.0], p.border);
        }
        terms_grid = terms_grid.child(cell);
    }

    let mut sheet = col()
        .key("ql-pdf-page")
        .w(page_w)
        .h_full()
        .fill(p.surface)
        .border(1.0, p.border_strong)
        .shadow(14.0, 36.0, p.shadow)
        .pt(18.0)
        .px(26.0)
        .pb(14.0)
        .child(
            row()
                .w_full()
                .pb(8.0)
                .justify_between()
                .center_y()
                .border_sides([0.0, 0.0, 1.0, 0.0], p.border)
                .child(label(&page.doc_eyebrow, p.muted))
                .child(text(page.doc_code.clone()).font(mono(size::XS)).color(p.muted)),
        )
        .child(
            col()
                .w_full()
                .mt(10.0)
                .child(text(page.title.clone()).font(sans(size::LG, 600.0).tracking(-0.34).lh(22.0)).color(p.ink).wrap())
                .child(text(page.subtitle.clone()).font(sans(size::XS, 400.0)).color(p.muted).mt(2.0).wrap()),
        );

    if !page.terms.is_empty() {
        sheet = sheet.child(terms_grid);
    }

    for clause in &page.clauses {
        let mut block = col().w_full().mt(10.0).child(text(clause.heading.clone()).font(sans(size::XS, 600.0)).color(p.ink));
        if let Some(rl) = &clause.redline_label {
            let mut rl_head =
                row().w_full().justify_between().center_y().mb(2.0).child(text(rl.clone()).font(mono(size::XS)).color(p.accent));
            if let Some(init) = &clause.redline_initials {
                rl_head = rl_head.child(text(init.clone()).font(mono(size::XS)).color(p.muted));
            }
            block = block.child(
                col()
                    .w_full()
                    .mt(4.0)
                    .py(6.0)
                    .px(10.0)
                    .fill(p.accent_soft)
                    .border_sides([0.0, 0.0, 0.0, 2.0], p.accent)
                    .child(rl_head)
                    .child(text(clause.body.clone()).font(sans(size::XS, 400.0).lh(17.5)).color(p.emphasis).wrap()),
            );
        } else {
            block = block.child(text(clause.body.clone()).font(sans(size::XS, 400.0).lh(17.5)).color(p.text).mt(3.0).wrap());
        }
        sheet = sheet.child(block);
    }

    sheet.child(el().grow(1.0)).child(
        row()
            .w_full()
            .pt(8.0)
            .gap(12.0)
            .justify_between()
            .center_y()
            .border_sides([1.0, 0.0, 0.0, 0.0], p.border)
            .child(text(page.footer_left.clone()).font(mono(10.0)).color(p.muted).truncate())
            .child(text(format!("Page {page_num} of {total_pages}")).font(mono(10.0)).color(p.emphasis)),
    )
}

fn generic_file_preview(i: &Ink, att: &Attachment, idx: usize, zoom: u16) -> El {
    col()
        .key("ql-file-preview")
        .w(460.0)
        .padding(32.0)
        .gap(12.0)
        .center()
        .fill(i.surface)
        .border(1.0, i.border_strong)
        .child(row().size(56.0, 56.0).center().fill(i.subtle).border(1.0, i.border).child(icon(file_icon(att), 24.0).color(i.accent)))
        .child(text(att.filename.clone()).font(mono(size::LG)).color(i.ink))
        .child(
            text(format!("{} · {} · {}% zoom", att.ext_label(), pm_core::format_size(att.size), zoom)).font(mono(size::XS)).color(i.muted),
        )
        .child(text(att.content_type.clone()).font(mono(size::XS)).color(i.muted))
        .child(
            row()
                .key("ql-native-open")
                .role("button")
                .label("Open in macOS Quick Look")
                .focusable(true)
                .mt(8.0)
                .h(32.0)
                .px(14.0)
                .gap(8.0)
                .center_y()
                .fill(i.subtle)
                .hover_fill(i.hover)
                .border(1.0, i.border_strong)
                .on_press(move |s: &mut AppState| s.open_native_quick_look(idx))
                .child(icon(&icons::EXTERNAL, 14.0).color(i.emphasis))
                .child(text("Open in macOS Quick Look").font(sans(size::SM, 500.0)).color(i.emphasis)),
        )
}

pub fn file_icon(att: &Attachment) -> &'static Icon {
    if att.is_image() {
        &icons::IMAGE
    } else if att.is_archive() {
        &icons::ARCHIVE_ZIP
    } else if att.is_pdf() {
        &icons::FILE
    } else {
        &icons::PAPERCLIP
    }
}
