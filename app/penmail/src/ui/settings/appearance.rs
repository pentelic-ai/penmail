//! Settings > Appearance (`settings-05-appearance`):
//! Dark / Light / System miniature 3-pane preview cards, fixed Link Blue accent note,
//! density, preview lines, interactive 12..16 px font-size slider, reading pane font,
//! and Dark nib / Light paper / Pixel app icon picker (alternate icons gated to Plus).

use rune::{Color, Drag, El, Family, Phase as DragPhase, TextStyle, Tx, col, el, icon, row, text};

use crate::icons;
use crate::inbox_view::Density;
use crate::settings::{AppIcon, AppearancePrefs, ReadingFont, setting_keys};
use crate::state::AppState;
use crate::theme::Appearance as ThemeChoice;
use crate::theme::{Ink, account_hue, c, mono, sans, size};
use crate::ui::parts::{Size, Tone, button};

use super::{page_header, sec_head, segmented, set_row_dense};

#[derive(Clone, Copy)]
struct MiniPalette {
    stage: Color,
    bg: Color,
    surface: Color,
    subtle: Color,
    border: Color,
    border_strong: Color,
    emphasis: Color,
    ink: Color,
    accent: Color,
    accent_soft: Color,
}

/// The Dark and Light theme cards preview their own theme whatever the app's is, so they take
/// their colours from that theme's [`Ink`], never copies of it.
fn mini_from(t: Ink) -> MiniPalette {
    MiniPalette {
        stage: t.subtle,
        bg: t.bg,
        surface: t.surface,
        subtle: t.subtle,
        border: t.border,
        border_strong: t.border_strong,
        emphasis: t.emphasis,
        ink: t.ink,
        accent: t.accent,
        accent_soft: t.accent_soft,
    }
}

fn dark_mini() -> MiniPalette {
    mini_from(Ink::dark())
}

fn light_mini() -> MiniPalette {
    MiniPalette { stage: Ink::light().hover, ..mini_from(Ink::light()) }
}

fn mini_traffic_bar(p: MiniPalette, show_dots: bool) -> El {
    let mut b = row().w_full().h(14.0).px(6.0).gap(3.0).center_y().fill(p.bg).border_sides([0.0, 0.0, 1.0, 0.0], p.border);
    if show_dots {
        b = b
            .child(el().size(4.0, 4.0).radius(2.0).fill(c("#FF5F56")))
            .child(el().size(4.0, 4.0).radius(2.0).fill(c("#FFBD2E")))
            .child(el().size(4.0, 4.0).radius(2.0).fill(c("#27C93F")));
    }
    b
}

fn mini_sidebar(p: MiniPalette) -> El {
    let dot_row = |hue: u8, w_frac: f32| {
        row()
            .w_full()
            .gap(4.0)
            .center_y()
            .child(el().size(4.0, 4.0).radius(2.0).fill(account_hue(hue)))
            .child(el().h(3.0).w_frac(w_frac).fill(p.border_strong))
    };
    col()
        .w(46.0)
        .h_full()
        .padding(5.0)
        .gap(4.0)
        .fill(p.bg)
        .border_sides([0.0, 1.0, 0.0, 0.0], p.border)
        .child(el().w_full().h(6.0).fill(p.ink))
        .child(el().w_full().h(7.0).fill(p.accent_soft).border_sides([0.0, 0.0, 0.0, 2.0], p.accent))
        .child(el().w_frac(0.76).h(3.0).fill(p.border))
        .child(col().w_full().gap(4.0).mt(4.0).child(dot_row(0, 0.72)).child(dot_row(1, 0.58)).child(dot_row(3, 0.68)))
}

fn mini_list(p: MiniPalette, right_border: bool) -> El {
    let msg_row = |selected: bool, hue: u8, w1: f32, w2: f32, bottom: bool| {
        let mut r = col()
            .w_full()
            .px(6.0)
            .py(5.0)
            .gap(3.0)
            .fill(if selected { p.accent_soft } else { Color::TRANSPARENT })
            .border_sides([0.0, 0.0, if bottom { 1.0 } else { 0.0 }, 0.0], p.border)
            .child(el().pin(Some(0.0), Some(0.0), None, Some(0.0)).w(2.0).fill(if selected { p.accent } else { account_hue(hue) }))
            .child(el().h(if selected { 4.0 } else { 3.0 }).w_frac(w1).fill(if selected { p.emphasis } else { p.border_strong }))
            .child(el().h(3.0).w_frac(w2).fill(p.border));
        if !bottom {
            r = r.grow(1.0);
        }
        r
    };
    let mut l = col()
        .w(84.0)
        .h_full()
        .fill(p.surface)
        .child(msg_row(true, 0, 0.74, 0.92, true))
        .child(msg_row(false, 1, 0.62, 0.86, true))
        .child(msg_row(false, 3, 0.80, 0.70, true))
        .child(msg_row(false, 4, 0.55, 0.88, false));
    if right_border {
        l = l.border_sides([0.0, 1.0, 0.0, 0.0], p.border);
    }
    l
}

fn mini_reader(p: MiniPalette) -> El {
    col()
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .px(8.0)
        .py(7.0)
        .gap(5.0)
        .fill(p.surface)
        .child(el().w_frac(0.68).h(5.0).fill(p.emphasis))
        .child(el().w_full().h(10.0).fill(p.subtle).border(1.0, p.border))
        .child(el().w_frac(0.94).h(3.0).fill(p.border_strong))
        .child(el().w_frac(0.84).h(3.0).fill(p.border_strong))
        .child(el().w_frac(0.60).h(3.0).fill(p.border))
        .child(el().grow(1.0))
        .child(
            row()
                .w_full()
                .h(15.0)
                .padding(2.0)
                .items_end()
                .justify_end()
                .fill(p.bg)
                .border(1.0, p.accent)
                .child(el().size(14.0, 5.0).fill(p.ink)),
        )
}

fn full_mini_stage(p: MiniPalette) -> El {
    col().w_full().h(122.0).pt(10.0).px(10.0).fill(p.stage).clip_soft(0.0).child(
        col()
            .w_full()
            .h(112.0)
            .fill(p.bg)
            .border_sides([1.0, 1.0, 0.0, 1.0], p.border_strong)
            .child(mini_traffic_bar(p, true))
            .child(row().w_full().grow(1.0).min_h(0.0).child(mini_sidebar(p)).child(mini_list(p, true)).child(mini_reader(p))),
    )
}

fn split_system_stage() -> El {
    let dk = dark_mini();
    let lt = light_mini();
    row()
        .w_full()
        .h(122.0)
        .clip_soft(0.0)
        .child(
            col().grow(1.0).w(1.0).h_full().pt(10.0).pl(10.0).fill(dk.stage).clip_soft(0.0).child(
                col()
                    .w_full()
                    .h(112.0)
                    .fill(dk.bg)
                    .border_sides([1.0, 0.0, 0.0, 1.0], dk.border_strong)
                    .child(mini_traffic_bar(dk, true))
                    .child(row().w_full().grow(1.0).min_h(0.0).child(mini_sidebar(dk)).child(mini_list(dk, false).grow(1.0).min_w(0.0))),
            ),
        )
        .child(
            col()
                .grow(1.0)
                .w(1.0)
                .h_full()
                .pt(10.0)
                .pr(10.0)
                .fill(lt.stage)
                .border_sides([0.0, 0.0, 0.0, 1.0], lt.border_strong)
                .clip_soft(0.0)
                .child(
                    col()
                        .w_full()
                        .h(112.0)
                        .fill(lt.bg)
                        .border_sides([1.0, 1.0, 0.0, 0.0], lt.border_strong)
                        .child(mini_traffic_bar(lt, false))
                        .child(mini_reader(lt)),
                ),
        )
}

fn save_appearance(s: &AppState) {
    if s.sample {
        return;
    }
    crate::worker::save_setting(setting_keys::APPEARANCE, s.prefs.appearance.clone());
}

fn theme_card(i: &Ink, key: &str, choice: ThemeChoice, title: &str, note: &str, active: bool, stage: El) -> El {
    let mut foot_left = row().gap(7.0).center_y();
    if active {
        foot_left = foot_left.child(icon(&icons::CHECK, 14.0).color(i.accent));
    }
    foot_left = foot_left.child(text(title).font(sans(size::SM, if active { 500.0 } else { 400.0 })).color(if active {
        i.ink
    } else {
        i.emphasis
    }));
    col()
        .key(key)
        .role("button")
        .label(format!("{title} theme"))
        .focusable(true)
        .grow(1.0)
        .w(1.0)
        .min_w(0.0)
        .fill(i.bg)
        .border(1.0, if active { i.accent } else { i.border })
        .border_layout()
        .press_scale(0.99)
        .on_press_tx(move |s: &mut AppState, tx: &mut rune::Tx| s.set_appearance(choice, tx))
        .child(stage.border_sides([0.0, 0.0, 1.0, 0.0], i.border))
        .child(
            row()
                .w_full()
                .px(12.0)
                .py(9.0)
                .gap(8.0)
                .justify_between()
                .center_y()
                .fill(i.bg)
                .child(foot_left)
                .child(text(note).font(mono(size::XS)).color(i.muted).truncate()),
        )
}

fn app_icon_card(i: &Ink, key: &str, choice: AppIcon, title: &str, sub: &str, active: bool, squircle: El) -> El {
    let title_owned = title.to_owned();
    let mut card = row()
        .key(key)
        .role("button")
        .label(format!("{title} app icon"))
        .focusable(true)
        .grow(1.0)
        .w(1.0)
        .min_w(0.0)
        .px(14.0)
        .py(12.0)
        .gap(14.0)
        .center_y()
        .fill(if active { i.bg } else { i.subtle })
        .hover_fill(if active { i.bg } else { i.hover })
        .border(1.0, if active { i.accent } else { i.border })
        .press_scale(0.99)
        .on_press(move |s: &mut AppState| {
            let plus = s.me.as_ref().is_some_and(|m| m.is_plus());
            if choice.is_plus() && !plus {
                let (name, blurb) = crate::account::features::APP_ICONS;
                s.limit = Some(crate::account::Limit::Feature { name, blurb });
                return;
            }
            s.prefs.appearance.app_icon = choice;
            save_appearance(s);
            s.notice = Some((format!("App icon set to {title_owned}"), false));
        })
        .child(squircle)
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(text(title).font(sans(size::MD, 500.0)).color(if active { i.ink } else { i.emphasis }).truncate())
                .child(text(sub).font(mono(size::XS)).color(i.muted).truncate()),
        );
    if active {
        card = card.child(icon(&icons::CHECK, 15.0).color(i.accent));
    }
    card
}

pub(super) fn appearance(s: &AppState, i: &Ink) -> El {
    let ap = &s.prefs.appearance;

    // 1. Theme & colour
    let themes = row()
        .w_full()
        .py(12.0)
        .gap(14.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(theme_card(
            i,
            "app-theme-dark",
            ThemeChoice::Dark,
            "Dark",
            "Default",
            s.appearance == ThemeChoice::Dark,
            full_mini_stage(dark_mini()),
        ))
        .child(theme_card(
            i,
            "app-theme-light",
            ThemeChoice::Light,
            "Light",
            "Paper",
            s.appearance == ThemeChoice::Light,
            full_mini_stage(light_mini()),
        ))
        .child(theme_card(
            i,
            "app-theme-system",
            ThemeChoice::System,
            "System",
            "Follows macOS",
            s.appearance == ThemeChoice::System,
            split_system_stage(),
        ));

    let accent_ctrl = row()
        .gap(8.0)
        .py(4.0)
        .center_y()
        .child(el().size(8.0, 8.0).radius(4.0).fill(i.accent))
        .child(text("Link Blue").font(mono(size::XS)).color(i.emphasis))
        .child(el().w(1.0).h(12.0).fill(i.border))
        .child(icon(&icons::LOCK, 12.0).color(i.icon))
        .child(text("Fixed").font(mono(size::XS)).color(i.muted));

    let theme_sec = col().w_full().child(sec_head(i, "Theme & colour", "Monochrome greyscale")).child(themes).child(set_row_dense(
        i,
        "Accent colour",
        "Fixed to Penmail Link Blue so selection, unread dots, and focus rings stay distinct from all 8 mailbox hues.",
        accent_ctrl,
    ));

    // 2. Layout & typography
    let density_seg = segmented(
        i,
        "app-density",
        vec![
            (
                "app-density-comfortable",
                "Comfortable",
                s.inbox.density == Density::Standard,
                Box::new(|s: &mut AppState| s.set_density(Density::Standard)),
            ),
            (
                "app-density-compact",
                "Compact",
                s.inbox.density == Density::Compact,
                Box::new(|s: &mut AppState| s.set_density(Density::Compact)),
            ),
        ],
        false,
    );

    let preview_seg = segmented(
        i,
        "app-preview-lines",
        vec![
            (
                "app-preview-1",
                "1",
                ap.preview_lines == 1,
                Box::new(|s: &mut AppState| {
                    s.prefs.appearance.preview_lines = 1;
                    save_appearance(s);
                }),
            ),
            (
                "app-preview-2",
                "2",
                ap.preview_lines == 2,
                Box::new(|s: &mut AppState| {
                    s.prefs.appearance.preview_lines = 2;
                    save_appearance(s);
                }),
            ),
            (
                "app-preview-3",
                "3",
                ap.preview_lines == 3,
                Box::new(|s: &mut AppState| {
                    s.prefs.appearance.preview_lines = 3;
                    save_appearance(s);
                }),
            ),
        ],
        true,
    );

    // Interactive stepped Text size slider 90%..=150% (steps of 10%, also ⌘+ / ⌘− / ⌘0).
    let cur_pct = s.text_scale_pct();
    let step_idx = (cur_pct.saturating_sub(crate::settings::TEXT_SCALE_MIN) / crate::settings::TEXT_SCALE_STEP).min(6);
    let frac = f32::from(cur_pct.saturating_sub(crate::settings::TEXT_SCALE_MIN)) / 60.0;
    let track_w = 132.0f32;
    let thumb_x = frac * track_w - 6.0;
    let mut rail = el()
        .w(track_w)
        .h(2.0)
        .fill(i.border_strong)
        .child(el().pin(Some(0.0), Some(0.0), None, Some(0.0)).w(frac * track_w).fill(i.accent));
    for step in 0..=6u16 {
        let sx = (f32::from(step) / 6.0) * track_w;
        let on = step <= step_idx;
        rail =
            rail.child(el().pin(Some(sx - 0.5), Some(-3.0), None, None).size(1.0, 8.0).fill(if on { i.accent } else { i.border_strong }));
    }
    let slider_track = row()
        .key("app-text-scale-slider")
        .role("slider")
        .label(format!("Text size {cur_pct}%"))
        .range_value(f64::from(cur_pct), f64::from(crate::settings::TEXT_SCALE_MIN), f64::from(crate::settings::TEXT_SCALE_MAX))
        .range_step(f64::from(crate::settings::TEXT_SCALE_STEP))
        .focusable(true)
        .w(track_w)
        .h(20.0)
        .shrink_by(0.0)
        .center_y()
        .on_step(|s: &mut AppState, delta: i32, _: &mut Tx| {
            if delta > 0 {
                s.increase_text_size();
            } else if delta < 0 {
                s.decrease_text_size();
            }
        })
        .on_drag(move |s: &mut AppState, drag: &mut Drag, _: &mut Tx| {
            if matches!(drag.phase, DragPhase::Down | DragPhase::Move) {
                let ratio = (drag.x / track_w).clamp(0.0, 1.0);
                let step = (ratio * 6.0).round() as u16;
                let val = crate::settings::TEXT_SCALE_MIN + step * crate::settings::TEXT_SCALE_STEP;
                s.set_text_scale(val);
            }
        })
        .child(rail)
        .child(el().pin(Some(thumb_x), Some(4.0), None, None).size(12.0, 12.0).radius(6.0).fill(i.ink).border(2.0, i.accent));

    let dec_btn = row()
        .key("app-text-scale-dec")
        .role("button")
        .label("Decrease text size")
        .help("Smaller text (⌘−)")
        .focusable(true)
        .disabled(cur_pct <= crate::settings::TEXT_SCALE_MIN)
        .size(24.0, 24.0)
        .shrink_by(0.0)
        .center()
        .fill(i.bg)
        .hover_fill(i.hover)
        .border(1.0, i.border)
        .on_press(AppState::decrease_text_size)
        .child(icon(&icons::MINUS, 12.0).color(if cur_pct <= crate::settings::TEXT_SCALE_MIN { i.icon } else { i.emphasis }));
    let inc_btn = row()
        .key("app-text-scale-inc")
        .role("button")
        .label("Increase text size")
        .help("Bigger text (⌘+)")
        .focusable(true)
        .disabled(cur_pct >= crate::settings::TEXT_SCALE_MAX)
        .size(24.0, 24.0)
        .shrink_by(0.0)
        .center()
        .fill(i.bg)
        .hover_fill(i.hover)
        .border(1.0, i.border)
        .on_press(AppState::increase_text_size)
        .child(icon(&icons::PLUS, 12.0).color(if cur_pct >= crate::settings::TEXT_SCALE_MAX { i.icon } else { i.emphasis }));

    let mut slider_ctrl = row()
        .gap(8.0)
        .shrink_by(0.0)
        .center_y()
        .child(dec_btn)
        .child(slider_track)
        .child(inc_btn)
        .child(row().w(38.0).shrink_by(0.0).justify_end().child(text(format!("{cur_pct}%")).font(mono(size::XS)).color(i.ink)));
    if cur_pct != crate::settings::TEXT_SCALE_DEFAULT {
        slider_ctrl = slider_ctrl.child(
            button(i, "app-text-scale-reset", "Reset", None, Tone::Quiet, Size::Sm)
                .help("Actual text size (⌘0)")
                .on_press(AppState::reset_text_size),
        );
    }

    let font_seg = row()
        .key("app-reading-font")
        .fill(i.bg)
        .border(1.0, i.border)
        .child(
            row()
                .key("app-font-inter")
                .role("button")
                .label("Inter reading font")
                .focusable(true)
                .h(28.0)
                .px(14.0)
                .gap(6.0)
                .center_y()
                .fill(if ap.reading_font == ReadingFont::Inter { i.hover } else { Color::TRANSPARENT })
                .hover_fill(i.hover)
                .border_sides([0.0, 1.0, 0.0, 0.0], i.border)
                .on_press(|s: &mut AppState| {
                    s.prefs.appearance.reading_font = ReadingFont::Inter;
                    save_appearance(s);
                })
                .child(text("Aa").font(sans(size::SM, 500.0)).color(if ap.reading_font == ReadingFont::Inter { i.ink } else { i.muted }))
                .child(
                    text("Inter")
                        .font(sans(size::SM, if ap.reading_font == ReadingFont::Inter { 500.0 } else { 400.0 }))
                        .color(if ap.reading_font == ReadingFont::Inter { i.ink } else { i.muted }),
                ),
        )
        .child(
            row()
                .key("app-font-newsreader")
                .role("button")
                .label("Newsreader reading font")
                .focusable(true)
                .h(28.0)
                .px(14.0)
                .gap(6.0)
                .center_y()
                .fill(if ap.reading_font == ReadingFont::Newsreader { i.hover } else { Color::TRANSPARENT })
                .hover_fill(i.hover)
                .on_press(|s: &mut AppState| {
                    s.prefs.appearance.reading_font = ReadingFont::Newsreader;
                    save_appearance(s);
                })
                .child(
                    text("Aa")
                        .font(TextStyle::new(size::MD, 400.0).family(Family::Named("Georgia")))
                        .color(if ap.reading_font == ReadingFont::Newsreader { i.ink } else { i.muted }),
                )
                .child(
                    text("Newsreader")
                        .font(sans(size::SM, if ap.reading_font == ReadingFont::Newsreader { 500.0 } else { 400.0 }))
                        .color(if ap.reading_font == ReadingFont::Newsreader { i.ink } else { i.muted }),
                ),
        );

    let layout_sec = col()
        .w_full()
        .child(sec_head(i, "Layout & typography", "Live inbox proportions"))
        .child(set_row_dense(
            i,
            "Message list density",
            "Comfortable shows snippet and route; Compact uses 40px single-line rows.",
            density_seg,
        ))
        .child(set_row_dense(
            i,
            "List preview lines",
            "Number of body snippet lines displayed beneath each subject in Comfortable view.",
            preview_seg,
        ))
        .child(set_row_dense(i, "Text size", "Scale UI and message text from 90% to 150%. Use ⌘+ / ⌘− / ⌘0 anywhere.", slider_ctrl))
        .child(set_row_dense(i, "Reading pane font", "Typeface used for email body paragraphs inside threads and Reading mode.", font_seg));

    // 3. App icon
    let sq_dark = row()
        .size(52.0, 52.0)
        .radius(12.0)
        .center()
        .fill(Ink::dark().bg)
        .border(1.0, i.border_strong)
        .child(icon(&icons::APP_ICON_NIB, 30.0).color(Ink::dark().ink));
    let sq_light = row()
        .size(52.0, 52.0)
        .radius(12.0)
        .center()
        .fill(Ink::light().surface)
        .border(1.0, Ink::light().border_strong)
        .child(icon(&icons::APP_ICON_NIB, 30.0).color(Ink::light().ink));
    let sq_pixel = row()
        .size(52.0, 52.0)
        .radius(12.0)
        .center()
        .fill(Ink::dark().bg)
        .border(1.0, i.border_strong)
        .child(icon(&icons::APP_ICON_PIXEL, 30.0).color(Ink::dark().ink));

    let icons_sec = col().w_full().child(sec_head(i, "App icon", "Dock, Command-Tab, and Notification Center")).child(
        row()
            .w_full()
            .pt(12.0)
            .gap(14.0)
            .child(app_icon_card(
                i,
                "app-icon-dark",
                AppIcon::DarkNib,
                "Dark nib",
                "Default · mono mark",
                ap.app_icon == AppIcon::DarkNib,
                sq_dark,
            ))
            .child(app_icon_card(
                i,
                "app-icon-light",
                AppIcon::LightPaper,
                "Light paper",
                "Inverted · matte",
                ap.app_icon == AppIcon::LightPaper,
                sq_light,
            ))
            .child(app_icon_card(
                i,
                "app-icon-pixel",
                AppIcon::Pixel,
                "Pixel",
                "Bitmap · 14×14 grid",
                ap.app_icon == AppIcon::Pixel,
                sq_pixel,
            )),
    );

    col()
        .w_full()
        .gap(10.0)
        .child(page_header(
            i,
            "",
            "Appearance",
            "Tune theme, list density, reading typography, and dock icon. Changes apply live without restarting.",
            button(i, "app-reset-defaults", "Reset defaults", None, Tone::Ghost, Size::Sm).on_press(|s: &mut AppState| {
                s.prefs.appearance = AppearancePrefs::default();
                save_appearance(s);
                s.notice = Some(("Appearance reset to defaults".into(), false));
            }),
        ))
        .child(theme_sec)
        .child(layout_sec)
        .child(icons_sec)
}
