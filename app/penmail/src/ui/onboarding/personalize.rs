//! "Onboarding · 07 Personalize": theme (Dark, Light, System) with a small preview of the window
//! in each, message list density (Comfortable, Compact) with sample rows, and the keyboard scheme
//! (Penmail, Superhuman, Gmail presets from `keys.rs`, three of each preset's keys shown).
//!
//! The appearance syncs (`setting.appearance`); density is the message list's `pref.density`; the
//! preset is a device pref (`pref.keymap`). They're saved when the step moves on.

use rune::{Color, El, col, el, row, text};

use super::{back_button, footer, stagger};
use crate::keys::{Command, Keymap, Preset};
use crate::onboarding::{self, Density, Step};
use crate::state::AppState;
use crate::theme::Appearance as Look;
use crate::theme::{Ink, account_hue, c, mono, sans, size};
use crate::ui::parts::{self, Size, Tone, button, kbd, label};

pub(super) fn view(s: &AppState, i: &Ink) -> (El, El) {
    let o = &s.onboarding;
    let cont =
        button(i, "onb-continue", "Continue to shortcuts", Some("↵"), Tone::Ink, Size::Md).default_button().on_press(|s: &mut AppState| {
            onboarding::save_choices(s);
            onboarding::go(s, Step::Shortcuts);
        });
    let mut looks = row().w_full().gap(12.0);
    for (n, l) in Look::ALL.into_iter().enumerate() {
        looks = looks.child(stagger(look_card(i, n, l, s.appearance == l), n, 0.04));
    }
    let mut dens = row().w_full().gap(12.0);
    for (n, d) in Density::ALL.into_iter().enumerate() {
        dens = dens.child(stagger(density_card(i, n, d, o.density == d), n + 3, 0.04));
    }
    let mut keys = row().w_full().gap(12.0);
    for (n, p) in Preset::ALL.into_iter().enumerate() {
        keys = keys.child(stagger(preset_card(i, n, p, o.preset == p), n + 5, 0.04));
    }
    let section = |t: &str, right: &str| {
        row()
            .w_full()
            .mt(24.0)
            .mb(10.0)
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
                        .child(text("Personalize your workspace").font(mono(size::XXXL).tracking(-0.64).lh(38.0)).color(i.ink))
                        .child(
                            text("Choose how Penmail looks and feels. Every option can be changed any time in Settings.")
                                .font(sans(size::BASE, 400.0))
                                .color(i.muted)
                                .mt(8.0),
                        ),
                )
                .child(
                    text(format!("{} · {} · {}", look_name(s.appearance), o.density.name(), o.preset.name()))
                        .key("onb-choices")
                        .font(mono(size::XS))
                        .color(i.muted),
                ),
        )
        .child(section("Theme", "syncs to your other Macs"))
        .child(looks)
        .child(section("Message list density", "rows 104 pt or 40 pt"))
        .child(dens)
        .child(section("Keyboard scheme", "remap any key in Settings"))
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
    if on { b.child(el().size(8.0, 8.0).fill(i.accent)) } else { b }
}

/// A 3-pane window in a theme's colours.
fn preview(look: Look) -> El {
    // The light scale from brand-03; dark from the canvas tokens.
    let (bg, side, line, ink, sel, mute) = match look {
        Look::Light => (c("#FFFFFF"), c("#F5F5F5"), c("#E0E0E0"), c("#161616"), c("#3B5CF6"), c("#D2D2D2")),
        _ => (c("#0C0C0C"), c("#161616"), c("#2E2E2E"), c("#FAFAFA"), c("#6B8FFF"), c("#4B4B4B")),
    };
    let pane = |w: Option<f32>, fill: Color, rows: &[(f32, Color)]| {
        let mut p = col().h_full().py(10.0).px(8.0).gap(6.0).fill(fill).border_sides([0.0, 1.0, 0.0, 0.0], line);
        p = match w {
            Some(w) => p.w(w),
            None => p.grow(1.0),
        };
        for (f, col_) in rows {
            p = p.child(el().h(3.0).w_frac(*f).fill(*col_));
        }
        p
    };
    let dots = row()
        .gap(3.0)
        .child(el().size(4.0, 4.0).radius(2.0).fill(c("#FF5F57")))
        .child(el().size(4.0, 4.0).radius(2.0).fill(c("#FEBC2E")))
        .child(el().size(4.0, 4.0).radius(2.0).fill(c("#28C840")));
    let main = row()
        .w_full()
        .grow(1.0)
        .child(pane(Some(52.0), side, &[(0.8, ink), (0.6, sel), (0.5, account_hue(0)), (0.55, account_hue(3)), (0.45, account_hue(4))]))
        .child(pane(Some(84.0), bg, &[(0.8, ink), (0.55, mute), (0.7, mute), (0.5, mute)]))
        .child(pane(None, bg, &[(0.7, ink), (0.9, mute), (0.8, mute), (0.6, mute)]));
    let window = col().w_full().h(92.0).fill(bg).border(1.0, line).child(row().h(12.0).px(6.0).center_y().child(dots)).child(main);
    match look {
        Look::System => row().w_full().h(92.0).child(window.w_frac(0.5).clip_soft(0.0)).child(preview(Look::Light).w_frac(0.5)),
        _ => window,
    }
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
        .gap(12.0)
        .on_press_tx(move |s: &mut AppState, tx: &mut rune::Tx| s.set_appearance(l, tx))
        .child(preview(l))
        .child(
            row()
                .w_full()
                .center_y()
                .child(
                    col()
                        .grow(1.0)
                        .gap(2.0)
                        .child(text(look_name(l)).font(sans(size::SM, 500.0)).color(i.ink))
                        .child(text(sub).font(mono(size::XS)).color(i.muted)),
                )
                .child(check(i, on)),
        )
}

fn density_card(i: &Ink, n: usize, d: Density, on: bool) -> El {
    let rows: &[(&str, &str, &str, u8)] = &[
        ("Mira Santos", "Can't export report to PDF", "9:41", 3),
        ("Stripe", "Your payout of $4,218.40 is on the way", "9:12", 1),
        ("Jordan Lee", "Re: Portal access for new team members", "8:47", 0),
    ];
    let mut sample = col().w_full().fill(i.bg).border(1.0, i.border);
    for (k, (from, subj, t, hue)) in rows.iter().enumerate() {
        let r = match d {
            Density::Comfortable if k < 2 => {
                row().w_full().py(8.0).px(12.0).gap(8.0).child(el().size(5.0, 5.0).mt(5.0).radius(2.5).fill(i.accent)).child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(
                            row()
                                .w_full()
                                .child(text(*from).font(sans(size::SM, 600.0)).color(i.ink).grow(1.0))
                                .child(text(*t).font(mono(size::XS)).color(i.muted)),
                        )
                        .child(text(*subj).font(sans(size::XS, 400.0)).color(i.emphasis).truncate()),
                )
            }
            Density::Comfortable => continue,
            Density::Compact => row()
                .w_full()
                .h(30.0)
                .px(12.0)
                .gap(8.0)
                .center_y()
                .child(el().size(5.0, 5.0).radius(2.5).fill(i.accent))
                .child(text(*from).font(sans(size::XS, 600.0)).color(i.ink).w(78.0).truncate())
                .child(text(*subj).font(sans(size::XS, 400.0)).color(i.emphasis).grow(1.0).truncate())
                .child(text(*t).font(mono(size::XS)).color(i.muted)),
        };
        sample = sample.child(
            r.border_sides([if k > 0 { 1.0 } else { 0.0 }, 0.0, 0.0, 2.0], i.border)
                .child(el().pin(Some(0.0), Some(0.0), None, Some(0.0)).w(2.0).fill(account_hue(*hue))),
        );
    }
    let (sub, meta) = match d {
        Density::Comfortable => ("preview and route", "104 pt"),
        Density::Compact => ("high volume", "40 pt"),
    };
    card(i, format!("density-{n}"), on)
        .label(format!("{} density", d.name()))
        .padding(14.0)
        .gap(12.0)
        .on_press(move |s: &mut AppState| s.onboarding.density = d)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(text(d.name()).font(sans(size::SM, 500.0)).color(i.ink))
                .child(text(format!("{meta} · {sub}")).font(mono(size::XS)).color(i.muted).grow(1.0))
                .child(check(i, on)),
        )
        .child(sample)
}

fn preset_card(i: &Ink, n: usize, p: Preset, on: bool) -> El {
    let km = Keymap::for_preset(p);
    let sub = match p {
        Preset::Penmail => "Single-key triage and the command bar",
        Preset::Superhuman => "Superhuman's triage keys",
        Preset::Gmail => "Gmail's web shortcuts",
    };
    let mut keys = col().w_full().gap(6.0).mt(4.0).pt(12.0).border_sides([1.0, 0.0, 0.0, 0.0], i.border);
    for cmd in [Command::Archive, Command::FocusSearch, Command::Snooze] {
        let mut caps = row().gap(4.0);
        for cap in onboarding::caps(&km, cmd) {
            caps = caps.child(kbd(i, &cap));
        }
        keys = keys.child(
            row().w_full().h(24.0).center_y().child(text(cmd.label()).font(sans(size::SM, 400.0)).color(i.text).grow(1.0)).child(caps),
        );
    }
    card(i, format!("preset-{n}"), on)
        .label(format!("{} keyboard scheme", p.name()))
        .padding(16.0)
        .gap(8.0)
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
                        .child(
                            text(if p == Preset::Penmail { "Penmail default".to_owned() } else { p.name().to_owned() })
                                .font(sans(size::SM, 500.0))
                                .color(i.ink),
                        )
                        .child(text(sub).font(sans(size::XS, 400.0)).color(i.muted).truncate()),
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
