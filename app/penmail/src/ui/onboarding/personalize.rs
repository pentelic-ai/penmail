//! "Onboarding · 07 Personalize": theme (Dark, Light, System) with a small preview of the window
//! in each, message list density (Comfortable, Compact) with sample rows, and the keyboard scheme
//! (Penmail default, Gmail, Superhuman presets from `keys.rs`, each with distinct sample keys).
//!
//! The appearance syncs (`setting.appearance`); density is the message list's `pref.density`; the
//! preset is a device pref (`pref.keymap`). They're saved when the step moves on.

use rune::{Color, El, col, el, row, text};

use super::{back_button, footer, stagger};
use crate::keys::{Keymap, Preset};
use crate::onboarding::{self, Density, Step};
use crate::state::AppState;
use crate::theme::Appearance as Look;
use crate::theme::{Ink, account_hue, c, mono, sans, size};
use crate::ui::parts::{self, Size, Tone, button, kbd, label};

/// Keyboard scheme card order matching Doop `onboarding-07-personalize`.
const PRESETS: [Preset; 3] = [Preset::Penmail, Preset::Gmail, Preset::Superhuman];

pub(super) fn view(s: &AppState, i: &Ink) -> (El, El) {
    let o = &s.onboarding;
    let cont =
        button(i, "onb-continue", "Continue to shortcuts", Some("↵"), Tone::Ink, Size::Md).default_button().on_press(|s: &mut AppState| {
            onboarding::save_choices(s);
            onboarding::go(s, Step::Shortcuts);
        });
    let shown_look = if o.sample_match_theme && s.appearance == Look::System {
        if s.is_dark() { Look::Dark } else { Look::Light }
    } else {
        s.appearance
    };
    let mut looks = row().w_full().gap(12.0);
    for (n, l) in Look::ALL.into_iter().enumerate() {
        looks = looks.child(stagger(look_card(i, n, l, shown_look == l), n, 0.04));
    }
    let mut dens = row().w_full().gap(12.0);
    for (n, d) in Density::ALL.into_iter().enumerate() {
        dens = dens.child(stagger(density_card(i, n, d, o.density == d), n + 3, 0.04));
    }
    let mut keys = row().w_full().gap(12.0);
    for (n, p) in PRESETS.into_iter().enumerate() {
        keys = keys.child(stagger(preset_card(i, n, p, o.preset == p), n + 5, 0.04));
    }
    let section = |t: &str, right: &str| {
        row()
            .w_full()
            .mt(20.0)
            .mb(8.0)
            .justify_between()
            .child(label(t, i.muted))
            .child(text(right.to_owned()).font(mono(size::XS)).color(i.muted))
    };
    let body = col()
        .w_full()
        .max_w(864.0)
        .child(
            row()
                .w_full()
                .items_end()
                .child(
                    col()
                        .grow(1.0)
                        .child(text("Personalize your workspace").font(mono(size::XXL).tracking(-0.48).lh(32.0)).color(i.ink))
                        .child(
                            text("Choose how Penmail looks and feels. Every option can be changed any time in Settings.")
                                .font(sans(size::MD, 400.0))
                                .color(i.muted)
                                .mt(6.0),
                        ),
                )
                .child(
                    text(format!("{} · {} · {}", look_name(shown_look), o.density.name(), o.preset.name()))
                        .key("onb-choices")
                        .font(mono(size::XS))
                        .color(i.muted),
                ),
        )
        .child(section("Theme", "Live preview"))
        .child(looks)
        .child(section("Message list density", "rows 104 pt or 40 pt"))
        .child(dens)
        .child(section("Keyboard scheme", "Remappable in settings"))
        .child(keys)
        .child(footer(i, Some(back_button(i)), "", cont));
    (
        body,
        parts::status_plain(i, "Theme and density sync with your setup · The keyboard scheme stays on this Mac", "↵ continue · esc back"),
    )
}

fn card(i: &Ink, key: String, on: bool) -> El {
    col()
        .key(key)
        .role("radio")
        .checked(on)
        .focusable(true)
        .grow(1.0)
        .min_w(0.0)
        .fill(if on { i.accent_soft } else { i.surface })
        .hover_fill(if on { i.accent_soft } else { i.subtle })
        .border(1.0, if on { i.accent } else { i.border })
}

fn check(i: &Ink, on: bool) -> El {
    let b = row().size(16.0, 16.0).center().border(1.0, if on { i.accent } else { i.border_strong });
    if on { b.child(el().size(6.0, 6.0).fill(i.accent)) } else { b }
}

fn mini_dots() -> El {
    row()
        .gap(3.0)
        .child(el().size(4.0, 4.0).radius(2.0).fill(c("#FF5F57")))
        .child(el().size(4.0, 4.0).radius(2.0).fill(c("#FEBC2E")))
        .child(el().size(4.0, 4.0).radius(2.0).fill(c("#28C840")))
}

fn mini_sidebar(p: &Ink, w: f32) -> El {
    let dot_row = |hue: u8, mt: f32| {
        row()
            .w_full()
            .mt(mt)
            .gap(4.0)
            .center_y()
            .child(el().size(4.0, 4.0).radius(2.0).fill(account_hue(hue)))
            .child(el().h(3.0).grow(1.0).fill(p.border))
    };
    col()
        .w(w)
        .h_full()
        .padding(6.0)
        .gap(4.0)
        .fill(p.bg)
        .border_sides([0.0, 1.0, 0.0, 0.0], p.border)
        .child(el().w_full().h(5.0).fill(p.ink))
        .child(el().w_frac(0.78).h(4.0).fill(p.accent))
        .child(dot_row(0, 2.0))
        .child(dot_row(1, 0.0))
        .child(dot_row(3, 0.0))
        .child(dot_row(4, 0.0))
}

fn mini_list(p: &Ink, w: Option<f32>, right_border: bool) -> El {
    let item = |selected: bool, hue: u8, w1: f32, w2: f32, bottom: bool| {
        col()
            .w_full()
            .px(6.0)
            .py(5.0)
            .gap(4.0)
            .fill(if selected { p.accent_soft } else { Color::TRANSPARENT })
            .border_sides([0.0, 0.0, if bottom { 1.0 } else { 0.0 }, 0.0], p.border)
            .child(el().pin(Some(0.0), Some(0.0), None, Some(0.0)).w(2.0).fill(account_hue(hue)))
            .child(el().h(4.0).w_frac(w1).fill(if selected { p.ink } else { p.border_strong }))
            .child(el().h(3.0).w_frac(w2).fill(p.border))
    };
    let mut l = col()
        .h_full()
        .min_w(0.0)
        .fill(p.surface)
        .clip_soft(0.0)
        .child(item(true, 3, 0.72, 0.92, true))
        .child(item(false, 1, 0.58, 0.86, true))
        .child(item(false, 0, 0.66, 0.78, false));
    l = match w {
        Some(width) => l.w(width),
        None => l.grow(1.0),
    };
    if right_border {
        l = l.border_sides([0.0, 1.0, 0.0, 0.0], p.border);
    }
    l
}

fn mini_reader(p: &Ink) -> El {
    col()
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .px(9.0)
        .py(7.0)
        .gap(5.0)
        .fill(p.surface)
        .clip_soft(0.0)
        .child(el().h(5.0).w_frac(0.72).fill(p.emphasis))
        .child(el().h(9.0).w_full().fill(p.subtle).border(1.0, p.border))
        .child(el().h(3.0).w_frac(0.94).mt(2.0).fill(p.border))
        .child(el().h(3.0).w_frac(0.84).fill(p.border))
        .child(el().grow(1.0))
        .child(el().h(13.0).w_full().fill(p.bg).border(1.0, p.accent))
}

/// A 3-pane window in a theme's colours, clipped inside its card (`onboarding-07-personalize`).
fn preview(i: &Ink, look: Look, on: bool) -> El {
    let outer_border = if on { i.border_strong } else { i.border };
    if look == Look::System {
        let dk = Ink::dark();
        let lt = Ink::light();
        let left_half = col()
            .grow(1.0)
            .min_w(0.0)
            .h_full()
            .fill(dk.bg)
            .border_sides([0.0, 1.0, 0.0, 0.0], dk.border_strong)
            .clip_soft(0.0)
            .child(row().w_full().h(14.0).px(6.0).center_y().border_sides([0.0, 0.0, 1.0, 0.0], dk.border).child(mini_dots()))
            .child(row().w_full().grow(1.0).min_h(0.0).child(mini_sidebar(&dk, 46.0)).child(mini_list(&dk, None, false)));
        let right_half = col()
            .grow(1.0)
            .min_w(0.0)
            .h_full()
            .fill(lt.surface)
            .clip_soft(0.0)
            .child(row().w_full().h(14.0).fill(lt.bg).border_sides([0.0, 0.0, 1.0, 0.0], lt.border))
            .child(mini_reader(&lt));
        return row().w_full().h(96.0).border(1.0, outer_border).clip_soft(0.0).child(left_half).child(right_half);
    }
    let p = match look {
        Look::Light => Ink::light(),
        _ => Ink::dark(),
    };
    col()
        .w_full()
        .h(96.0)
        .fill(p.bg)
        .border(1.0, outer_border)
        .clip_soft(0.0)
        .child(row().w_full().h(14.0).px(6.0).center_y().fill(p.bg).border_sides([0.0, 0.0, 1.0, 0.0], p.border).child(mini_dots()))
        .child(
            row().w_full().grow(1.0).min_h(0.0).child(mini_sidebar(&p, 50.0)).child(mini_list(&p, Some(88.0), true)).child(mini_reader(&p)),
        )
}

fn look_card(i: &Ink, n: usize, l: Look, on: bool) -> El {
    let sub = match l {
        Look::Dark => "Obsidian monochrome",
        Look::Light => "Paper crisp",
        Look::System => "Follows macOS",
    };
    card(i, format!("look-{n}"), on)
        .label(format!("{} theme", look_name(l)))
        .padding(12.0)
        .gap(10.0)
        .on_press_tx(move |s: &mut AppState, tx: &mut rune::Tx| {
            s.onboarding.sample_match_theme = false;
            s.set_appearance(l, tx);
        })
        .child(preview(i, l, on))
        .child(
            row()
                .w_full()
                .center_y()
                .child(
                    col()
                        .grow(1.0)
                        .gap(2.0)
                        .child(text(look_name(l)).font(sans(size::SM, 500.0)).color(i.ink))
                        .child(text(sub).font(mono(size::XS)).color(if on { i.text } else { i.muted })),
                )
                .child(check(i, on)),
        )
}

fn density_card(i: &Ink, n: usize, d: Density, on: bool) -> El {
    // (from, subject, route, time, hue, unread)
    let rows: &[(&str, &str, &str, &str, u8, bool)] = &[
        ("Mira Santos", "Can't export report to PDF", "→ support@fernhill.example", "9:41", 3, true),
        ("Stripe", "Your payout of $4,218.40 is on the way", "→ billing@northwind.example", "9:12", 1, true),
        ("Jordan Lee", "Re: Portal access for new team members", "→ alex@northwind.example", "8:47", 0, true),
        ("Resend", "Domain harbor.example verified", "→ hello@harbor.example", "8:15", 4, false),
    ];
    let mut sample = col().w_full().h(126.0).fill(i.surface).border(1.0, i.border).clip_soft(0.0);
    for (k, (from, subj, route, t, hue, unread)) in rows.iter().enumerate() {
        let dot = el().size(5.0, 5.0).radius(2.5).fill(if *unread { i.accent } else { Color::TRANSPARENT });
        let r = match d {
            Density::Comfortable if k < 2 => row().w_full().grow(1.0).min_h(0.0).py(7.0).px(10.0).gap(8.0).child(dot.mt(5.0)).child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(1.0)
                    .child(
                        row()
                            .w_full()
                            .child(text(*from).font(sans(size::XS, 600.0)).color(i.ink).grow(1.0))
                            .child(text(*t).font(mono(size::XS)).color(i.muted)),
                    )
                    .child(text(*subj).font(sans(size::XS, 400.0)).color(i.emphasis).truncate())
                    .child(text(*route).font(mono(size::XS)).color(i.muted).truncate()),
            ),
            Density::Comfortable => continue,
            Density::Compact => row()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .px(10.0)
                .gap(8.0)
                .center_y()
                .child(dot)
                .child(
                    text(*from)
                        .font(sans(size::XS, if *unread { 600.0 } else { 400.0 }))
                        .color(if *unread { i.ink } else { i.text })
                        .w(78.0)
                        .truncate(),
                )
                .child(
                    text(*subj)
                        .font(sans(size::XS, 400.0))
                        .color(if *unread { i.emphasis } else { i.muted })
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                )
                .child(text(*t).font(mono(size::XS)).color(i.muted)),
        };
        sample = sample.child(
            r.border_sides([if k > 0 { 1.0 } else { 0.0 }, 0.0, 0.0, 0.0], i.border)
                .child(el().pin(Some(0.0), Some(0.0), None, Some(0.0)).w(2.0).fill(account_hue(*hue))),
        );
    }
    let (sub, meta) = match d {
        Density::Comfortable => ("preview and route", "104 pt"),
        Density::Compact => ("high volume", "40 pt"),
    };
    card(i, format!("density-{n}"), on)
        .label(format!("{} density", d.name()))
        .px(16.0)
        .py(14.0)
        .gap(12.0)
        .on_press(move |s: &mut AppState| s.onboarding.density = d)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(text(d.name()).font(sans(size::SM, 500.0)).color(i.ink))
                .child(text(format!("{meta} · {sub}")).font(mono(size::XS)).color(if on { i.text } else { i.muted }).grow(1.0))
                .child(check(i, on)),
        )
        .child(sample)
}

fn preset_card(i: &Ink, n: usize, p: Preset, on: bool) -> El {
    let (title, sub, sample_rows): (&str, &str, &[(&str, &str)]) = match p {
        Preset::Penmail => {
            ("Penmail default", "Single-key triage and command bar", &[("Archive thread", "E"), ("Command palette", "⌘K"), ("Snooze", "H")])
        }
        Preset::Gmail => ("Gmail", "Familiar Gmail web muscle memory", &[("Archive thread", "E"), ("Search mail", "/"), ("Snooze", "B")]),
        Preset::Superhuman => {
            ("Superhuman", "Split inbox and rapid triage bindings", &[("Mark done", "E"), ("Switch split", "Tab"), ("Remind me", "H")])
        }
    };
    let mut keys = col().w_full().gap(6.0).pt(10.0).border_sides([1.0, 0.0, 0.0, 0.0], i.border);
    for &(action, cap) in sample_rows {
        keys = keys.child(
            row()
                .w_full()
                .h(22.0)
                .center_y()
                .child(text(action).font(sans(size::XS, 400.0)).color(if on { i.emphasis } else { i.text }).grow(1.0))
                .child(kbd(i, cap)),
        );
    }
    card(i, format!("preset-{n}"), on)
        .label(format!("{} keyboard scheme", p.name()))
        .px(16.0)
        .py(14.0)
        .gap(12.0)
        .on_press(move |s: &mut AppState| {
            s.onboarding.preset = p;
            s.keymap = Keymap::for_preset(p);
        })
        .child(
            row()
                .w_full()
                .items_start()
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(text(title).font(sans(size::SM, 500.0)).color(i.ink))
                        .child(text(sub).font(sans(size::XS, 400.0)).color(if on { i.text } else { i.muted }).truncate()),
                )
                .child(check(i, on)),
        )
        .child(keys)
}

fn look_name(l: Look) -> &'static str {
    match l {
        Look::Dark => "Dark",
        Look::Light => "Light",
        Look::System => "System",
    }
}
