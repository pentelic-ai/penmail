//! Full-window distraction-free Reading Mode (`reading-05-reading-mode`, toggled with `⌘⇧R`).
//!
//! Collapses the sidebar and message list to show a centered 680 pt Newsreader editorial column
//! with adjustable text size (`A-` / `A+`), animated accent reading progress hairline, and
//! keyboard navigation (`J`/`K` scroll, `E` archive, `R` reply, `Esc` exit).

use rune::{El, ScrollSpec, col, el, icon, row, text};

use crate::icons;
use crate::keys::Command;
use crate::motion::{self, Enter};
use crate::reader_state::ReadingSection;
use crate::state::AppState;
use crate::theme::{Ink, leading, mono, read, read_italic, sans, size};
use crate::ui::parts::{ProviderBadgeSize, account_dot, avatar, icon_button, icon_button_active, kbd, label, provider_badge};
use crate::ui::tooltip;

/// 38 pt focus-mode titlebar with centered Reading Mode pill (`fm-badge`), A-/size/A+ stepper,
/// and animated accent progress hairline (`progin`).
pub fn titlebar(s: &AppState, i: &Ink) -> El {
    let Some(rm) = &s.reader.reading_mode else {
        return el();
    };
    let Some(it) = s.selected_item() else {
        return el();
    };
    let m = &it.meta;
    let from = m.from.clone().unwrap_or_else(|| pm_core::Address::new(None, ""));
    let sender_crumb = rm
        .eyebrow
        .split('·')
        .next()
        .and_then(|s| s.split_whitespace().next())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| from.display())
        .to_owned();
    let pct = rm.scroll_pct.clamp(0.02, 1.0);
    let starred = m.flags.flagged;

    // 38 pt focus-mode titlebar with centered Reading Mode pill, A-/size/A+ stepper, and progress hairline.
    let size_ctrl = row()
        .h(28.0)
        .mr(4.0)
        .fill(i.subtle)
        .border(1.0, i.border)
        .center_y()
        .child(tooltip::keys(
            row()
                .key("reading-font-dec")
                .role("button")
                .label("Decrease text size")
                .focusable(true)
                .h_full()
                .px(8.0)
                .center()
                .hover_fill(i.hover)
                .on_press(|s: &mut AppState| {
                    if let Some(rm) = s.reader.reading_mode.as_mut() {
                        rm.decrease_font();
                    }
                })
                .child(text("A-").font(mono(size::XS)).color(i.muted)),
            "Decrease text size",
            ["-"],
        ))
        .child(
            row()
                .key("reading-font-size")
                .h_full()
                .px(8.0)
                .center()
                .border_sides([0.0, 1.0, 0.0, 1.0], i.border)
                .child(text(format!("{}px", rm.font_size.round() as i32)).font(mono(size::XS)).color(i.emphasis)),
        )
        .child(tooltip::keys(
            row()
                .key("reading-font-inc")
                .role("button")
                .label("Increase text size")
                .focusable(true)
                .h_full()
                .px(8.0)
                .center()
                .hover_fill(i.hover)
                .on_press(|s: &mut AppState| {
                    if let Some(rm) = s.reader.reading_mode.as_mut() {
                        rm.increase_font();
                    }
                })
                .child(text("A+").font(mono(size::XS)).color(i.muted)),
            "Increase text size",
            ["+"],
        ));

    let exit_pill = row()
        .key("reading-exit-pill")
        .role("button")
        .label("Reading mode, press Escape to exit")
        .focusable(true)
        .h(26.0)
        .px(10.0)
        .gap(8.0)
        .center_y()
        .fill(i.subtle)
        .hover_fill(i.hover)
        .border(1.0, i.border)
        .enter(motion::rise(-4.0), motion::PANE)
        .on_press(AppState::exit_reading_mode)
        .child(text("Reading mode").font(mono(size::XS)).color(i.emphasis))
        .child(text("·").font(mono(size::XS)).color(i.muted))
        .child(text("Esc to exit").font(mono(size::XS)).color(i.muted));

    let star_lbl = if starred { "Unstar" } else { "Star" };
    let star_btn = tooltip::cmd_label(
        row()
            .key("reading-star")
            .role("button")
            .label(star_lbl)
            .focusable(true)
            .size(28.0, 28.0)
            .center()
            .hover_fill(i.hover)
            .on_press(AppState::toggle_star)
            .child(icon(&icons::STAR, 16.0).color(if starred { i.warning } else { i.muted })),
        &s.keymap,
        star_lbl,
        Command::ToggleStar,
    );

    // `progin` (`reading-05`): draws 0 -> scroll_pct over 500 ms on `--ease-out` on enter,
    // then springs to each new scroll position on `spring(HERO)`.
    let accent = i.accent;
    let progress_bar = row()
        .key("reading-progress")
        .pin(Some(0.0), None, Some(0.0), Some(0.0))
        .h(2.0)
        .clip_soft(0.0)
        .child(
            el().key("reading-progress-fill")
                .h_full()
                .grow(pct)
                .clip_soft(0.0)
                .shape_with(move |[w, h], _| rune::Shape::new().line([0.0, h * 0.5], [w, h * 0.5], h, rune::LineCap::Butt, accent))
                .transition(rune::Transition::draw())
                .transition_motion(motion::out(0.5), motion::out(motion::FAST))
                .frame_motion(motion::spring(motion::HERO)),
        )
        .child(el().h_full().grow((1.0 - pct).max(0.0)));

    row()
        .key("reading-titlebar")
        .w_full()
        .h(38.0)
        .px(12.0)
        .center_y()
        .fill(i.bg)
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .window_drag()
        .child(
            row().grow(1.0).min_w(0.0).gap(12.0).center_y().child(el().w(66.0)).child(el().w(1.0).h(16.0).fill(i.border)).child(
                row()
                    .gap(6.0)
                    .center_y()
                    .child(tooltip::keys(
                        icon_button(i, "reading-show-sidebar", "Show sidebar and list", &icons::SIDEBAR)
                            .on_press(AppState::exit_reading_mode),
                        "Show sidebar and list",
                        ["Esc"],
                    ))
                    .child(text(s.folder_title()).font(mono(size::XS)).color(i.muted))
                    .child(text("/").font(mono(size::XS)).color(i.muted))
                    .child(text(sender_crumb).font(mono(size::XS)).color(i.text).truncate()),
            ),
        )
        .child(exit_pill)
        .child(
            row()
                .grow(1.0)
                .min_w(0.0)
                .justify_end()
                .gap(2.0)
                .center_y()
                .child(size_ctrl)
                .child(tooltip::cmd_label(
                    icon_button_active(i, "reading-mode-toggle", "Exit reading mode", &icons::BOOK_OPEN, true)
                        .border(1.0, i.accent.alpha(0.35))
                        .on_press(AppState::exit_reading_mode),
                    &s.keymap,
                    "Exit reading mode",
                    Command::ToggleReadingMode,
                ))
                .child(el().w(1.0).h(16.0).mx(6.0).fill(i.border))
                .child(tooltip::cmd(
                    icon_button(i, "reading-archive", "Archive", &icons::ARCHIVE).on_press(|s: &mut AppState| {
                        s.exit_reading_mode();
                        s.archive();
                    }),
                    &s.keymap,
                    Command::Archive,
                ))
                .child(star_btn)
                .child(tooltip::cmd(
                    icon_button(i, "reading-reply", "Reply", &icons::REPLY).on_press(|s: &mut AppState| {
                        s.exit_reading_mode();
                        s.open_answer(pm_core::DraftKind::Reply);
                    }),
                    &s.keymap,
                    Command::Reply,
                )),
        )
        .child(progress_bar)
}

/// Centered 680 pt editorial column mounted inside the inbox shell while sidebar and list tuck out.
pub fn canvas(s: &AppState, i: &Ink) -> El {
    let Some(rm) = &s.reader.reading_mode else {
        return el();
    };
    let Some(it) = s.selected_item() else {
        return el();
    };
    let m = &it.meta;
    let from = m.from.clone().unwrap_or_else(|| pm_core::Address::new(None, ""));
    let provider_choice = s.account(&m.account).map(|a| s.provider_choice(a)).unwrap_or(crate::state::ProviderChoice::OtherImap);

    // Editorial eyebrow + read time.
    let eyebrow = row()
        .w_full()
        .justify_between()
        .center_y()
        .gap(12.0)
        .child(
            row().gap(10.0).center_y().child(provider_badge(i, provider_choice, ProviderBadgeSize::Sm)).child(label(&rm.eyebrow, i.muted)),
        )
        .child(text(format!("{} min read", rm.read_minutes)).font(mono(size::XS)).color(i.muted));

    let headline = text(if m.subject.is_empty() { "(no subject)".to_owned() } else { m.subject.clone() })
        .key("reading-headline")
        .font(mono(size::XXXL).tracking(-0.64).lh(size::XXXL * leading::TIGHT))
        .color(i.ink)
        .wrap()
        .mt(14.0);

    let date_str = short_date_label(m.date);
    let byline = row()
        .w_full()
        .mt(14.0)
        .pb(20.0)
        .justify_between()
        .center_y()
        .gap(12.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(
            row()
                .gap(10.0)
                .center_y()
                .child(avatar(i, &from.initials(), 24.0))
                .child(text(from.display().to_owned()).font(sans(size::SM, 400.0)).color(i.emphasis))
                .child(text(from.email.clone()).font(mono(size::XS)).color(i.muted).truncate()),
        )
        .child(
            row()
                .gap(8.0)
                .center_y()
                .child(account_dot(it.account_color, 6.0))
                .child(text(format!("{} · {date_str}", it.account_email)).font(mono(size::XS)).color(i.muted)),
        );

    // Newsreader editorial body.
    let fs = rm.font_size;
    let lh = fs * leading::READ;
    let mut body_col = col().key("reading-body").w_full().pb(14.0).gap(20.0);
    let mut idx = 0usize;
    while idx < rm.sections.len() {
        match &rm.sections[idx] {
            ReadingSection::Heading { number, title } => {
                let mut h = row().w_full().gap(6.0).center_y();
                if let Some(num) = number {
                    h = h.child(text(format!("{num} ·")).font(mono(size::LG).tracking(-0.34)).color(i.muted));
                }
                h = h.child(text(title.clone()).font(mono(size::LG).tracking(-0.34)).color(i.ink).wrap().grow(1.0));
                let mut group = col().w_full().mt(6.0).gap(10.0).child(h);
                if let Some(ReadingSection::Paragraph(next_p)) = rm.sections.get(idx + 1) {
                    group = group.child(text(next_p.clone()).font(read(fs).lh(lh)).color(i.emphasis).wrap().selectable(true));
                    idx += 1;
                }
                body_col = body_col.child(group);
            }
            ReadingSection::Paragraph(p) => {
                body_col = body_col.child(text(p.clone()).font(read(fs).lh(lh)).color(i.emphasis).wrap().selectable(true));
            }
            ReadingSection::Blockquote { quote, attribution } => {
                let mut bq = col()
                    .w_full()
                    .my(4.0)
                    .py(6.0)
                    .pl(20.0)
                    .border_sides([0.0, 0.0, 0.0, 2.0], i.accent)
                    .child(text(quote.clone()).font(read_italic(fs).lh(lh)).color(i.ink).wrap().selectable(true));
                if let Some(attr) = attribution {
                    bq = bq.child(text(attr.clone()).font(mono(size::XS)).color(i.muted).mt(10.0));
                }
                body_col = body_col.child(bq);
            }
        }
        idx += 1;
    }

    let scroll_body =
        col().key("reading-body-scroll").w_full().grow(1.0).min_h(0.0).mt(20.0).scroll(ScrollSpec { stick_bottom: false }).child(body_col);

    // Quiet bottom reader bar.
    let footer = row()
        .w_full()
        .pt(12.0)
        .justify_between()
        .center_y()
        .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
        .child(
            text(format!("Section {} of {} · {} min left", rm.section_index, rm.section_count(), rm.minutes_left()))
                .font(mono(size::XS))
                .color(i.muted),
        )
        .child(
            row()
                .gap(14.0)
                .center_y()
                .child(
                    row()
                        .gap(6.0)
                        .center_y()
                        .child(row().gap(3.0).child(kbd(i, "J")).child(kbd(i, "K")))
                        .child(text("scroll").font(sans(size::XS, 400.0)).color(i.muted)),
                )
                .child(row().gap(6.0).center_y().child(kbd(i, "E")).child(text("archive").font(sans(size::XS, 400.0)).color(i.muted)))
                .child(row().gap(6.0).center_y().child(kbd(i, "R")).child(text("reply").font(sans(size::XS, 400.0)).color(i.muted)))
                .child(row().gap(6.0).center_y().child(kbd(i, "Esc")).child(text("exit").font(sans(size::XS, 400.0)).color(i.muted))),
        );

    let article = col()
        .key("reading-article")
        .w_full()
        .max_w(680.0)
        .grow(1.0)
        .min_h(0.0)
        .enter(motion::rise(6.0), motion::PAGE)
        .child(eyebrow)
        .child(headline)
        .child(byline)
        .child(scroll_body)
        .child(footer);

    col()
        .key("reading-mode")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .fill(i.surface)
        .items_center()
        .pt(30.0)
        .px(40.0)
        .pb(18.0)
        .child(article)
}

/// 24 pt status bar for Reading Mode.
pub fn status(s: &AppState, i: &Ink) -> El {
    let Some(rm) = &s.reader.reading_mode else {
        return el();
    };
    let pct_int = (rm.scroll_pct * 100.0).round() as u32;
    let accts = format!("{} account{}", s.accounts.len(), if s.accounts.len() == 1 { "" } else { "s" });
    row()
        .key("reading-status")
        .h(24.0)
        .w_full()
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
                .child(el().size(6.0, 6.0).shrink_by(0.0).radius(3.0).fill(i.success))
                .child(text(format!("synced just now · {accts}")).font(mono(size::XS)).color(i.muted).truncate()),
        )
        .child(text(format!("Reading mode · {} · {pct_int}%", rm.short_title)).font(mono(size::XS)).color(i.muted).truncate())
        .child(
            row()
                .grow(1.0)
                .min_w(200.0)
                .justify_end()
                .child(text("⌘K commands · ? shortcuts").font(mono(size::XS)).color(i.muted).truncate()),
        )
}

fn short_date_label(ts: i64) -> String {
    let Ok(t) = time::OffsetDateTime::from_unix_timestamp(ts) else {
        return String::new();
    };
    let off = time::UtcOffset::current_local_offset().unwrap_or(time::UtcOffset::UTC);
    let t = t.to_offset(off);
    format!("{}, {} {}", &t.weekday().to_string()[..3], &t.month().to_string()[..3], t.day())
}
