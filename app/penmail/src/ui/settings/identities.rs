//! Settings > Identities & routing (`settings-03-identities-routing`):
//! automatic reply-matching explainer card, ordered routing rules table with 30d hit counts,
//! inline New Rule builder, live "Test against address" evaluator, and fallback defaults.

use rune::{Color, El, Key, KeyEvent, TextEdit, Tx, col, el, icon, row, text, text_input};

use crate::icons;
use crate::settings::{RoutingConditionKind, RoutingMenu, evaluate_routing, setting_keys};
use crate::state::AppState;
use crate::theme::{Ink, mono, sans, size};
use crate::ui::parts::{Size, Tone, account_dot, button, kbd, label, toggle};

use super::{page_header, sec_head, select_btn, set_row_dense};

fn hue_for_email(s: &AppState, email: &str) -> u8 {
    s.accounts
        .iter()
        .find(|a| a.email.eq_ignore_ascii_case(email) || a.aliases.iter().any(|al| al.eq_ignore_ascii_case(email)))
        .map(|a| a.color)
        .unwrap_or(0)
}

fn identity_options(s: &AppState) -> Vec<(String, u8)> {
    let mut out = Vec::new();
    for a in &s.accounts {
        out.push((a.email.clone(), a.color));
        for al in &a.aliases {
            out.push((al.clone(), a.color));
        }
    }
    if out.is_empty() {
        out.push(("alex@northwind.example".into(), 0));
    }
    out
}

fn signature_options(s: &AppState) -> Vec<String> {
    let mut out: Vec<String> = s.prefs.signatures.iter().map(|sg| sg.name.clone()).collect();
    if out.is_empty() {
        out.push("Default".into());
    }
    out.push("None".into());
    out
}

fn edit_token_input(s: &mut AppState) -> &mut TextEdit {
    let AppState { settings, search, .. } = s;
    match settings.as_mut() {
        Some(st) => &mut st.routing_builder.token_input,
        None => search,
    }
}

fn edit_test_input(s: &mut AppState) -> &mut TextEdit {
    let AppState { settings, search, .. } = s;
    match settings.as_mut() {
        Some(st) => &mut st.routing_test_input,
        None => search,
    }
}

fn commit_routing_rule(s: &mut AppState) {
    let ids = identity_options(s);
    let sigs = signature_options(s);
    let Some(st) = &mut s.settings else { return };
    let identity_email = ids.get(st.routing_builder.identity_idx).or(ids.first()).map(|(e, _)| e.clone()).unwrap_or_default();
    let sig_name = sigs.get(st.routing_builder.sig_idx).cloned().unwrap_or_else(|| "None".into());
    let id = pm_crypto::random_token(6).unwrap_or_else(|_| format!("rr-{}", s.prefs.routing_rules.len() + 1));
    match st.routing_builder.build(id, identity_email, sig_name) {
        Ok(rule) => {
            s.prefs.routing_rules.push(rule);
            st.routing_builder = crate::settings::RoutingBuilder::default();
            st.routing_builder_open = false;
            if !s.sample {
                crate::worker::save_setting(setting_keys::ROUTING_RULES, s.prefs.routing_rules.clone());
            }
            s.notice = Some(("Added routing rule".into(), false));
        }
        Err(e) => {
            st.routing_builder.error = Some(e);
        }
    }
}

fn cond_chip(i: &Ink, tok: &str) -> El {
    row()
        .h(24.0)
        .px(8.0)
        .shrink()
        .min_w(0.0)
        .center_y()
        .fill(i.subtle)
        .border(1.0, i.border_strong)
        .child(text(tok).font(mono(size::XS)).color(i.emphasis).truncate())
}

fn test_panel(s: &AppState, i: &Ink) -> El {
    let Some(st) = &s.settings else { return el() };
    let q = st.routing_test_input.text.trim();
    let result = if q.is_empty() {
        text("Enter a recipient address or subject to see which identity Penmail picks.").font(sans(size::XS, 400.0)).color(i.muted)
    } else if let Some((idx, rule)) = evaluate_routing(&s.prefs.routing_rules, q, q) {
        let hue = hue_for_email(s, &rule.identity_email);
        row()
            .w_full()
            .min_w(0.0)
            .gap(8.0)
            .center_y()
            .child(text(format!("Matched rule {:02}", idx + 1)).font(mono(size::XS)).color(i.accent))
            .child(icon(&icons::ARROW_RIGHT, 13.0).color(i.icon))
            .child(account_dot(hue, 6.0))
            .child(text(rule.identity_email.clone()).font(mono(size::XS)).color(i.ink).truncate())
            .child(text(format!("· {}", rule.signature_name)).font(sans(size::XS, 400.0)).color(i.muted).truncate())
    } else {
        let fallback = s
            .prefs
            .default_identity
            .clone()
            .or_else(|| s.accounts.first().map(|a| a.email.clone()))
            .unwrap_or_else(|| "default mailbox".into());
        row()
            .w_full()
            .min_w(0.0)
            .gap(8.0)
            .center_y()
            .child(text("No rule override").font(mono(size::XS)).color(i.muted))
            .child(icon(&icons::ARROW_RIGHT, 13.0).color(i.icon))
            .child(text(format!("Automatic reply match or fallback ({fallback})")).font(sans(size::XS, 400.0)).color(i.emphasis).truncate())
    };

    col()
        .key("routing-test-panel")
        .w_full()
        .px(14.0)
        .py(12.0)
        .gap(10.0)
        .fill(i.subtle)
        .border(1.0, i.border_strong)
        .border_sides([1.0, 1.0, 1.0, 2.0], i.accent)
        .child(
            row()
                .w_full()
                .gap(10.0)
                .center_y()
                .child(label("Test address", i.emphasis))
                .child(
                    text_input(&st.routing_test_input, mono(size::XS))
                        .single_line()
                        .key("routing-test-input")
                        .label("Test address or subject")
                        .placeholder("mira@fernhill.example or Invoice #1042", i.muted)
                        .caret_color(i.accent)
                        .color(i.ink)
                        .grow(1.0)
                        .min_w(0.0)
                        .h(26.0)
                        .px(8.0)
                        .py(4.0)
                        .fill(i.bg)
                        .border(1.0, i.border)
                        .focus_border(i.accent)
                        .on_edit(edit_test_input),
                )
                .child(button(i, "routing-test-close", "Done", None, Tone::Quiet, Size::Sm).on_press(|s: &mut AppState| {
                    if let Some(st) = &mut s.settings {
                        st.routing_test_open = false;
                    }
                })),
        )
        .child(result)
}

fn builder_box(s: &AppState, i: &Ink) -> El {
    let Some(st) = &s.settings else { return el() };
    let b = &st.routing_builder;
    let ids = identity_options(s);
    let sigs = signature_options(s);
    let (sel_email, sel_hue) = ids.get(b.identity_idx).or(ids.first()).cloned().unwrap_or_else(|| ("alex@northwind.example".into(), 0));
    let sel_sig = sigs.get(b.sig_idx).cloned().unwrap_or_else(|| "None".into());
    let next_num = s.prefs.routing_rules.len() + 1;

    let mut if_tokens = row().grow(1.0).min_w(0.0).gap(8.0).center_y().flex_wrap();
    if_tokens = if_tokens.child(select_btn(i, "rb-kind", b.kind.short_label(), None, true).on_press(|s: &mut AppState| {
        if let Some(st) = &mut s.settings {
            st.routing_builder.open_menu =
                if st.routing_builder.open_menu == Some(RoutingMenu::Kind) { None } else { Some(RoutingMenu::Kind) };
        }
    }));
    for (idx, tok) in b.tokens.iter().enumerate() {
        if_tokens = if_tokens.child(
            row()
                .key(format!("rb-tok-{idx}"))
                .h(26.0)
                .px(8.0)
                .gap(6.0)
                .center_y()
                .fill(i.bg)
                .border(1.0, i.border_strong)
                .child(text(tok.clone()).font(mono(size::XS)).color(i.ink))
                .child(
                    row()
                        .key(format!("rb-tok-rm-{idx}"))
                        .role("button")
                        .label("Remove token")
                        .help("Remove token")
                        .focusable(true)
                        .size(14.0, 14.0)
                        .center()
                        .on_press(move |s: &mut AppState| {
                            if let Some(st) = &mut s.settings
                                && idx < st.routing_builder.tokens.len()
                            {
                                st.routing_builder.tokens.remove(idx);
                            }
                        })
                        .child(icon(&icons::CLOSE, 10.0).color(i.icon)),
                ),
        );
    }
    if_tokens = if_tokens
        .child(
            text_input(&b.token_input, mono(size::XS))
                .single_line()
                .key("rb-token-input")
                .label("Match pattern")
                .placeholder("*@lakeside.example", i.muted)
                .caret_color(i.accent)
                .color(i.ink)
                .w(188.0)
                .h(26.0)
                .px(8.0)
                .py(4.0)
                .fill(i.bg)
                .border(1.0, i.accent)
                .focus_border(i.accent)
                .on_edit(edit_token_input),
        )
        .child(
            row()
                .key("rb-add-token")
                .role("button")
                .label("Add token")
                .focusable(true)
                .h(26.0)
                .px(8.0)
                .center_y()
                .hover_fill(i.hover)
                .border(1.0, i.border_strong)
                .border_dash(3.0, 2.0)
                .on_press(|s: &mut AppState| {
                    if let Some(st) = &mut s.settings {
                        st.routing_builder.push_current_token();
                    }
                })
                .child(text("+ Add token").font(sans(size::XS, 400.0)).color(i.muted)),
        );

    let acct_btn = row()
        .key("rb-identity")
        .role("button")
        .label(sel_email.clone())
        .focusable(true)
        .h(26.0)
        .px(8.0)
        .gap(8.0)
        .shrink()
        .min_w(0.0)
        .center_y()
        .fill(i.bg)
        .hover_fill(i.hover)
        .border(1.0, i.border_strong)
        .on_press(|s: &mut AppState| {
            if let Some(st) = &mut s.settings {
                st.routing_builder.open_menu =
                    if st.routing_builder.open_menu == Some(RoutingMenu::Identity) { None } else { Some(RoutingMenu::Identity) };
            }
        })
        .child(account_dot(sel_hue, 6.0))
        .child(text(sel_email).font(mono(size::XS)).color(i.emphasis).truncate())
        .child(icon(&icons::CHEVRON_DOWN, 13.0).color(i.icon));

    let sig_btn = select_btn(i, "rb-sig", &sel_sig, None, true).fill(i.bg).border(1.0, i.border_strong).on_press(|s: &mut AppState| {
        if let Some(st) = &mut s.settings {
            st.routing_builder.open_menu =
                if st.routing_builder.open_menu == Some(RoutingMenu::Signature) { None } else { Some(RoutingMenu::Signature) };
        }
    });

    let mut box_el = col()
        .key("routing-builder")
        .w_full()
        .px(12.0)
        .py(14.0)
        .gap(10.0)
        .fill(i.subtle)
        .border_sides([0.0, 0.0, 1.0, 2.0], i.accent)
        .on_key(|s: &mut AppState, ev: &KeyEvent, _: &mut Tx| {
            if ev.key == Key::Enter && ev.mods.cmd {
                commit_routing_rule(s);
                return true;
            }
            false
        })
        .child(
            row()
                .w_full()
                .justify_between()
                .center_y()
                .child(row().gap(6.0).center_y().child(label("New rule", i.emphasis)).child(label(format!("· {next_num:02}"), i.muted)))
                .child(
                    row()
                        .gap(6.0)
                        .center_y()
                        .child(kbd(i, "Esc"))
                        .child(text("cancel").font(mono(size::XS)).color(i.muted))
                        .child(text("·").font(mono(size::XS)).color(i.muted))
                        .child(kbd(i, "⌘↵"))
                        .child(text("add rule").font(mono(size::XS)).color(i.muted)),
                ),
        )
        .child(row().w_full().gap(12.0).center_y().child(label("If", i.muted).w(28.0)).child(if_tokens))
        .child(
            row().w_full().gap(12.0).center_y().child(label("Then", i.muted).w(28.0)).child(
                row()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(8.0)
                    .center_y()
                    .child(text("Reply as").font(sans(size::XS, 400.0)).color(i.muted))
                    .child(acct_btn)
                    .child(text("Signature").font(sans(size::XS, 400.0)).color(i.muted).ml(4.0))
                    .child(sig_btn)
                    .child(el().grow(1.0))
                    .child(button(i, "rb-cancel", "Cancel", None, Tone::Quiet, Size::Sm).on_press(|s: &mut AppState| {
                        if let Some(st) = &mut s.settings {
                            st.routing_builder_open = false;
                            st.routing_builder.open_menu = None;
                        }
                    }))
                    .child(button(i, "rb-add", "Add rule", None, Tone::Ink, Size::Sm).on_press(commit_routing_rule)),
            ),
        );

    // Inline picker strip when a builder dropdown is open
    match b.open_menu {
        Some(RoutingMenu::Kind) => {
            let mut opts = row().gap(6.0).pl(40.0);
            for (n, k) in RoutingConditionKind::ALL.into_iter().enumerate() {
                opts = opts.child(
                    button(i, &format!("rb-k-{n}"), k.short_label(), None, if b.kind == k { Tone::Accent } else { Tone::Ghost }, Size::Sm)
                        .on_press(move |s: &mut AppState| {
                            if let Some(st) = &mut s.settings {
                                st.routing_builder.kind = k;
                                st.routing_builder.open_menu = None;
                            }
                        }),
                );
            }
            box_el = box_el.child(opts);
        }
        Some(RoutingMenu::Identity) => {
            let mut opts = row().w_full().min_w(0.0).gap(6.0).pl(40.0).flex_wrap();
            for (n, (email, hue)) in ids.into_iter().enumerate() {
                let active = b.identity_idx == n;
                opts = opts.child(
                    row()
                        .key(format!("rb-id-{n}"))
                        .role("option")
                        .label(email.clone())
                        .focusable(true)
                        .h(26.0)
                        .px(8.0)
                        .gap(6.0)
                        .center_y()
                        .fill(if active { i.accent_soft } else { i.bg })
                        .hover_fill(i.hover)
                        .border(1.0, if active { i.accent } else { i.border_strong })
                        .on_press(move |s: &mut AppState| {
                            if let Some(st) = &mut s.settings {
                                st.routing_builder.identity_idx = n;
                                st.routing_builder.open_menu = None;
                            }
                        })
                        .child(account_dot(hue, 6.0))
                        .child(text(email).font(mono(size::XS)).color(if active { i.ink } else { i.emphasis })),
                );
            }
            box_el = box_el.child(opts);
        }
        Some(RoutingMenu::Signature) => {
            let mut opts = row().w_full().min_w(0.0).gap(6.0).pl(40.0).flex_wrap();
            for (n, name) in sigs.into_iter().enumerate() {
                let active = b.sig_idx == n;
                opts = opts.child(
                    button(i, &format!("rb-sg-{n}"), &name, None, if active { Tone::Accent } else { Tone::Ghost }, Size::Sm).on_press(
                        move |s: &mut AppState| {
                            if let Some(st) = &mut s.settings {
                                st.routing_builder.sig_idx = n;
                                st.routing_builder.open_menu = None;
                            }
                        },
                    ),
                );
            }
            box_el = box_el.child(opts);
        }
        None => {}
    }

    if let Some(err) = &b.error {
        box_el = box_el.child(text(err.clone()).font(sans(size::XS, 400.0)).color(i.danger).pl(40.0));
    }
    box_el
}

pub(super) fn identities(s: &AppState, i: &Ink) -> El {
    let Some(st) = &s.settings else { return el() };
    let rules = &s.prefs.routing_rules;
    let active_n = rules.iter().filter(|r| r.enabled).count();

    // Explainer card
    let explainer = row()
        .key("routing-explainer")
        .w_full()
        .px(16.0)
        .py(13.0)
        .gap(16.0)
        .center_y()
        .fill(i.subtle)
        .border(1.0, i.border)
        .child(icon(&icons::GIT_BRANCH, 16.0).color(i.muted))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(3.0)
                .child(text("Automatic reply matching is always on").font(sans(size::MD, 500.0)).color(i.ink).wrap())
                .child(
                    text("By default, Penmail replies from the exact address or alias where mail arrived. Rules below run top to bottom when you need a domain or recipient override.")
                        .font(sans(size::SM, 400.0).lh(18.0))
                        .color(i.muted)
                        .wrap(),
                ),
        )
        .child(
            row()
                .px(10.0)
                .py(6.0)
                .gap(8.0)
                .center_y()
                .fill(i.bg)
                .border(1.0, i.border)
                .child(
                    row()
                        .gap(4.0)
                        .child(text("to:").font(mono(size::XS)).color(i.muted))
                        .child(text("X").font(mono(size::XS)).color(i.ink)),
                )
                .child(icon(&icons::ARROW_RIGHT, 13.0).color(i.muted))
                .child(
                    row()
                        .gap(4.0)
                        .child(text("from:").font(mono(size::XS)).color(i.muted))
                        .child(text("X").font(mono(size::XS)).color(i.ink)),
                ),
        );

    // Routing rules table
    let mut table = col()
        .key("routing-table")
        .w_full()
        .child(sec_head(i, "Routing rules", &format!("{active_n} of {} active · evaluated top to bottom", rules.len())))
        .child(
            row()
                .w_full()
                .h(30.0)
                .px(12.0)
                .gap(12.0)
                .center_y()
                .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                .child(label("#", i.muted).w(28.0))
                .child(label("Condition", i.muted).grow(1.45).w(1.0).min_w(0.0).truncate())
                .child(el().w(24.0))
                .child(label("Reply as & signature", i.muted).grow(1.0).w(1.0).min_w(0.0).truncate())
                .child(row().w(64.0).justify_end().child(label("30d hits", i.muted)))
                .child(row().w(44.0).justify_end().child(label("On", i.muted))),
        );

    for (idx, r) in rules.iter().enumerate() {
        let hue = hue_for_email(s, &r.identity_email);
        let dim = if r.enabled { 1.0 } else { 0.52 };
        let total_tok_chars: usize = r.tokens.iter().map(|t| t.len()).sum();
        let cond = if r.tokens.len() > 1 && total_tok_chars > 24 {
            let mut lines = col().grow(1.45).w(1.0).min_w(0.0).gap(5.0).opacity(dim);
            lines = lines.child(
                row()
                    .w_full()
                    .min_w(0.0)
                    .gap(6.0)
                    .center_y()
                    .child(text(r.kind.table_prefix()).font(sans(size::SM, 400.0)).color(i.muted).shrink_by(0.0))
                    .child(cond_chip(i, &r.tokens[0])),
            );
            let mut rest = row().w_full().min_w(0.0).gaps(4.0, 6.0).center_y().flex_wrap();
            for tok in &r.tokens[1..] {
                rest = rest.child(text("or").font(mono(size::XS)).color(i.muted)).child(cond_chip(i, tok));
            }
            lines.child(rest)
        } else {
            let mut single = row()
                .grow(1.45)
                .w(1.0)
                .min_w(0.0)
                .gaps(4.0, 6.0)
                .center_y()
                .flex_wrap()
                .opacity(dim)
                .child(text(r.kind.table_prefix()).font(sans(size::SM, 400.0)).color(i.muted));
            for (ti, tok) in r.tokens.iter().enumerate() {
                if ti > 0 {
                    single = single.child(text("or").font(mono(size::XS)).color(i.muted));
                }
                single = single.child(cond_chip(i, tok));
            }
            single
        };

        let sig_sub = if r.enabled { r.signature_name.clone() } else { format!("{} · paused", r.signature_name) };
        let reply_col = col()
            .grow(1.0)
            .w(1.0)
            .min_w(0.0)
            .gap(2.0)
            .opacity(dim)
            .child(
                row()
                    .w_full()
                    .min_w(0.0)
                    .gap(8.0)
                    .center_y()
                    .child(account_dot(hue, 6.0))
                    .child(text(r.identity_email.clone()).font(mono(size::SM)).color(i.ink).truncate()),
            )
            .child(text(sig_sub).font(sans(size::XS, 400.0)).color(i.muted).pl(14.0).truncate());

        let rid = r.id.clone();
        let row_el = row()
            .key(format!("routing-row-{}", r.id))
            .w_full()
            .min_h(54.0)
            .px(12.0)
            .py(10.0)
            .gap(12.0)
            .center_y()
            .hover_fill(i.hover)
            .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
            .child(text(format!("{:02}", idx + 1)).font(mono(size::XS)).color(i.muted).w(28.0).opacity(dim))
            .child(cond)
            .child(row().w(24.0).center().opacity(dim).child(icon(&icons::ARROW_RIGHT, 14.0).color(i.icon)))
            .child(reply_col)
            .child(row().w(64.0).justify_end().opacity(dim).child(text(r.hits_30d.to_string()).font(mono(size::XS)).color(i.muted)))
            .child(row().w(44.0).justify_end().child(
                toggle(i, &format!("routing-toggle-{}", r.id), &format!("Rule {}", idx + 1), r.enabled).on_press(
                    move |s: &mut AppState| {
                        if let Some(rule) = s.prefs.routing_rules.iter_mut().find(|x| x.id == rid) {
                            rule.enabled = !rule.enabled;
                        }
                        if !s.sample {
                            crate::worker::save_setting(setting_keys::ROUTING_RULES, s.prefs.routing_rules.clone());
                        }
                    },
                ),
            ));
        table = table.child(row_el);
    }

    if st.routing_builder_open {
        table = table.child(builder_box(s, i));
    } else {
        table = table.child(
            row()
                .key("routing-open-builder")
                .role("button")
                .label("Add routing rule")
                .focusable(true)
                .w_full()
                .h(42.0)
                .px(12.0)
                .gap(8.0)
                .center_y()
                .hover_fill(i.hover)
                .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                .on_press(|s: &mut AppState| {
                    if let Some(st) = &mut s.settings {
                        st.routing_builder_open = true;
                    }
                })
                .child(icon(&icons::PLUS, 14.0).color(i.muted))
                .child(text("Add routing rule").font(sans(size::SM, 500.0)).color(i.emphasis)),
        );
    }

    // Fallback defaults section
    let fallback_email = s
        .prefs
        .default_identity
        .clone()
        .or_else(|| s.accounts.first().map(|a| a.email.clone()))
        .unwrap_or_else(|| "alex@northwind.example".into());
    let fallback_hue = hue_for_email(s, &fallback_email);
    let fallback_btn = row()
        .key("routing-default-id")
        .role("button")
        .label(fallback_email.clone())
        .focusable(true)
        .w(232.0)
        .h(30.0)
        .px(10.0)
        .gap(8.0)
        .center_y()
        .justify_between()
        .fill(i.subtle)
        .hover_fill(i.hover)
        .border(1.0, i.border)
        .on_press(|s: &mut AppState| {
            if let Some(st) = &mut s.settings {
                st.routing_default_menu = !st.routing_default_menu;
            }
        })
        .child(
            row()
                .grow(1.0)
                .gap(8.0)
                .center_y()
                .min_w(0.0)
                .child(account_dot(fallback_hue, 6.0))
                .child(text(fallback_email.clone()).font(mono(size::XS)).color(i.emphasis).truncate()),
        )
        .child(icon(&icons::CHEVRON_DOWN, 14.0).color(i.icon));

    let fallback_menu = if st.routing_default_menu {
        let mut m = col().key("routing-default-menu").w(232.0).fill(i.bg).border(1.0, i.border_strong).mt(4.0);
        for (n, (email, hue)) in identity_options(s).into_iter().enumerate() {
            let active = email.eq_ignore_ascii_case(&fallback_email);
            let chosen = email.clone();
            m = m.child(
                row()
                    .key(format!("rd-opt-{n}"))
                    .role("option")
                    .label(email.clone())
                    .focusable(true)
                    .w_full()
                    .h(28.0)
                    .px(10.0)
                    .gap(8.0)
                    .center_y()
                    .fill(if active { i.accent_soft } else { Color::TRANSPARENT })
                    .hover_fill(i.hover)
                    .on_press(move |s: &mut AppState| {
                        s.prefs.default_identity = Some(chosen.clone());
                        if let Some(st) = &mut s.settings {
                            st.routing_default_menu = false;
                        }
                        if !s.sample {
                            crate::worker::save_setting(setting_keys::DEFAULT_IDENTITY, s.prefs.default_identity.clone());
                        }
                    })
                    .child(account_dot(hue, 6.0))
                    .child(text(email).font(mono(size::XS)).color(if active { i.ink } else { i.emphasis }).truncate()),
            );
        }
        m
    } else {
        el()
    };

    let fallback_sec = col()
        .key("routing-fallback")
        .w_full()
        .child(sec_head(i, "Fallback defaults", "Applied when no rule matches"))
        .child(set_row_dense(
            i,
            "Default identity for new threads",
            "Selected when composing a fresh message from All Inboxes.",
            col().items_end().child(fallback_btn).child(fallback_menu),
        ))
        .child(set_row_dense(
            i,
            "Warn on manual identity mismatch",
            "Show an inline banner if you switch From away from the receiving address on a reply.",
            toggle(i, "routing-mismatch-toggle", "Warn on manual identity mismatch", s.prefs.warn_identity_mismatch).on_press(
                |s: &mut AppState| {
                    s.prefs.warn_identity_mismatch = !s.prefs.warn_identity_mismatch;
                    if !s.sample {
                        crate::worker::save_setting(setting_keys::WARN_MISMATCH, s.prefs.warn_identity_mismatch);
                    }
                },
            ),
        ));

    let mut page = col()
        .w_full()
        .gap(16.0)
        .child(page_header(
            i,
            "",
            "Identities & routing",
            "Choose which From address and signature Penmail picks automatically, without switching accounts.",
            button(i, "routing-test-btn", "Test against address", None, Tone::Ghost, Size::Sm).on_press(|s: &mut AppState| {
                if let Some(st) = &mut s.settings {
                    st.routing_test_open = !st.routing_test_open;
                }
            }),
        ))
        .child(explainer);
    if st.routing_test_open {
        page = page.child(test_panel(s, i));
    }
    page.child(table).child(fallback_sec)
}
