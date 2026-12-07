//! Settings > Rules (`Account · 09 Settings · Rules`).

use rune::{El, Key, KeyEvent, TextCase, Tx, col, el, icon, row, text};

use crate::icons;
use crate::settings::{RuleFilter, THEN, WHEN};
use crate::state::AppState;
use crate::theme::{Ink, LABEL, account_hue, mono, sans, size};
use crate::ui::limit_sheet::meter;
use crate::ui::parts::{ProgressSize, Size, Tone, button, chip, chip_warn, progress, toggle};

use super::{page_header, sec_head};

fn trigger_apply_existing(s: &mut AppState) {
    let is_plus = s.me.as_ref().is_some_and(|m| m.is_plus());
    if !is_plus {
        let (name, blurb) = crate::account::features::APPLY_RULES;
        s.limit = Some(crate::account::Limit::Feature { name, blurb });
        return;
    }
    if s.sample {
        let total = s.items.len();
        let enabled = s.settings.as_ref().map(|st| st.loaded.rules.iter().filter(|r| r.rule.enabled).count()).unwrap_or(0);
        let matched = if enabled == 0 { 0 } else { total.min(4) };
        if let Some(st) = &mut s.settings {
            st.loaded.apply_rules = crate::settings::ApplyRulesState {
                running: false,
                scanned: total,
                total,
                matched,
                undo_ops: if matched > 0 { vec![1] } else { vec![] },
                done_message: Some(format!("Applied rules to {matched} of {total} inbox messages.")),
            };
        }
        return;
    }
    if let Some(st) = &mut s.settings {
        if st.loaded.apply_rules.running {
            return;
        }
        st.loaded.apply_rules = crate::settings::ApplyRulesState { running: true, ..Default::default() };
    }
    crate::rules::apply_existing();
}

fn undo_apply_existing(s: &mut AppState) {
    let ops = match &mut s.settings {
        Some(st) => {
            let ops = std::mem::take(&mut st.loaded.apply_rules.undo_ops);
            st.loaded.apply_rules.done_message = None;
            st.loaded.apply_rules.matched = 0;
            ops
        }
        None => return,
    };
    if ops.is_empty() {
        return;
    }
    if s.sample {
        s.toast("Undid applied rule actions");
        return;
    }
    crate::rules::undo_applied(ops);
}

fn set_filter(f: RuleFilter) -> impl Fn(&mut AppState) + 'static {
    move |s: &mut AppState| {
        if let Some(st) = &mut s.settings {
            st.filter = f;
        }
    }
}

pub(super) fn rules(s: &AppState, i: &Ink) -> El {
    let Some(st) = &s.settings else { return el() };
    let all = &st.loaded.rules;
    let at = all.iter().filter(|r| r.placement.at_provider()).count();
    let dev = all.len() - at;
    let att = all.iter().filter(|r| r.needs_attention()).count();
    let used = all.iter().filter(|r| r.rule.enabled && r.placement.at_provider()).count() as u32;
    let limit = s.me.as_ref().and_then(|m| m.plan_limits.provider_rules);
    let chips = row()
        .gaps(6.0, 6.0)
        .flex_wrap()
        .child(
            chip(i, "All", Some(all.len() as u32), false, st.filter == RuleFilter::All).key("rf-all").on_press(set_filter(RuleFilter::All)),
        )
        .child(
            chip(i, "At provider", Some(at as u32), false, st.filter == RuleFilter::AtProvider)
                .key("rf-provider")
                .on_press(set_filter(RuleFilter::AtProvider)),
        )
        .child(
            chip(i, "On your devices", Some(dev as u32), false, st.filter == RuleFilter::OnDevices)
                .key("rf-devices")
                .on_press(set_filter(RuleFilter::OnDevices)),
        )
        .child(
            chip_warn(i, "Needs attention", Some(att as u32), att > 0, st.filter == RuleFilter::Attention)
                .key("rf-attention")
                .on_press(set_filter(RuleFilter::Attention)),
        );
    let lim = match limit {
        Some(l) => meter(i, "Provider rules", &format!("{used} of {l} rules on Free"), if l == 0 { 1.0 } else { used as f32 / l as f32 }),
        None => meter(i, "Provider rules", &format!("{used} · unlimited on Plus"), 0.0),
    };
    let checked = match (st.loaded.rules_busy, st.loaded.rules_checked) {
        (true, _) => "Checking your providers…".to_owned(),
        (false, Some(t)) => {
            let m = (s.now_secs() - t) / 60;
            format!("Checked {} · stored in your encrypted setup", if m < 1 { "just now".to_owned() } else { format!("{m} min ago") })
        }
        (false, None) => "Stored in your encrypted setup".into(),
    };
    let mut list = col().w_full().child(sec_head(i, "Rules", &checked));
    let shown: Vec<_> = all
        .iter()
        .filter(|r| match st.filter {
            RuleFilter::All => true,
            RuleFilter::AtProvider => r.placement.at_provider(),
            RuleFilter::OnDevices => !r.placement.at_provider(),
            RuleFilter::Attention => r.needs_attention(),
        })
        .collect();
    if shown.is_empty() {
        list = list.child(
            col()
                .w_full()
                .py(40.0)
                .items_center()
                .gap(8.0)
                .child(text(if all.is_empty() { "No rules yet" } else { "Nothing here" }).font(mono(size::MD)).color(i.ink))
                .child(
                    text("Rules you make run at your provider when it can, so they work even when your Mac is asleep.")
                        .font(sans(size::SM, 400.0))
                        .color(i.muted),
                ),
        );
    }
    for r in shown {
        let attention = r.needs_attention();
        let badge_icon = match r.placement {
            _ if attention => &icons::ALERT,
            pm_rules::Placement::Device => &icons::LAPTOP,
            _ => &icons::SERVER,
        };
        let mut badge = row()
            .h(24.0)
            .px(8.0)
            .gap(8.0)
            .shrink()
            .min_w(0.0)
            .center_y()
            .border(1.0, if attention { i.warning } else { i.border_strong })
            .child(icon(badge_icon, 14.0).color(if attention {
                i.warning
            } else if r.placement.at_provider() {
                i.success
            } else {
                i.muted
            }))
            .child(text(r.badge()).font(mono(size::XS)).color(if attention { i.warning } else { i.emphasis }).truncate());
        if attention {
            badge = badge.child(el().w(1.0).h(14.0).fill(i.warning)).child(
                text("Repair")
                    .key(format!("repair-{}", r.rule.id))
                    .role("button")
                    .focusable(true)
                    .font(mono(size::XS))
                    .color(i.accent)
                    .on_press(|s: &mut AppState| {
                        if let Some(st) = &mut s.settings {
                            st.loaded.rules_busy = true;
                        }
                        if s.sample {
                            if let Some(st) = &mut s.settings {
                                for r in &mut st.loaded.rules {
                                    r.drift = Some(pm_rules::Drift::InSync);
                                }
                                st.loaded.rules_busy = false;
                            }
                            return;
                        }
                        crate::rules::refresh(true, true);
                    }),
            );
        }
        let id = r.rule.id.clone();
        list = list.child(
            row()
                .key(format!("rule-{}", r.rule.id))
                .w_full()
                .h(58.0)
                .gap(16.0)
                .center_y()
                .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                .child(el().size(8.0, 8.0).radius(4.0).fill(account_hue(r.hue)).mx(4.0))
                .child(
                    col()
                        .grow(1.3)
                        .min_w(140.0)
                        .max_w(320.0)
                        .gap(3.0)
                        .child(
                            text(r.rule.name.clone())
                                .font(sans(size::BASE, 400.0))
                                .color(if r.rule.enabled { i.ink } else { i.muted })
                                .truncate(),
                        )
                        .child(text(r.rule.summary()).font(mono(size::XS)).color(i.muted).truncate()),
                )
                .child(text(r.address.clone()).font(mono(size::XS)).color(i.text).grow(0.9).min_w(120.0).max_w(210.0).truncate())
                .child(row().grow(1.0).min_w(0.0).child(badge))
                .child(
                    toggle(i, &format!("rule-on-{}", r.rule.id), "Enabled", r.rule.enabled)
                        .on_press(move |s: &mut AppState| toggle_rule(s, &id)),
                ),
        );
    }
    let foot = if all.iter().any(|r| !r.placement.at_provider()) {
        "Providers without rules of their own (iCloud, Resend, IMAP without Sieve) and cross-account rules run on your Macs while Penmail is open. Gmail filters arrive when Gmail support does."
    } else {
        "Penmail tags the rules it installs, so it can tell them from yours and put them back if they change."
    };
    let attn = if att > 0 { format!("{att} needs attention") } else { String::new() };
    let apply_busy = st.loaded.apply_rules.running;
    let header_actions = row()
        .gap(8.0)
        .center_y()
        .child(
            button(i, "rules-apply-existing", if apply_busy { "Applying…" } else { "Apply to existing mail" }, None, Tone::Ghost, Size::Sm)
                .on_press(trigger_apply_existing),
        )
        .child(button(i, "new-rule", "New rule", Some("⌘N"), Tone::Ink, Size::Sm).on_press(|s: &mut AppState| {
            if let Some(st) = &mut s.settings {
                st.form = Some(crate::settings::RuleForm::default());
            }
        }));
    let mut content = col()
        .w_full()
        .child(page_header(
            i,
            "Mailboxes",
            "Rules",
            "Penmail installs each rule as your provider's own, so it runs 24/7 even when your Mac is asleep.",
            header_actions,
        ))
        .child(row().w_full().pt(20.0).gaps(12.0, 16.0).justify_between().items_end().flex_wrap().child(chips).child(lim.w(288.0)));
    if st.loaded.apply_rules.running {
        let ar = &st.loaded.apply_rules;
        let frac = if ar.total == 0 { 0.0 } else { ar.scanned as f32 / ar.total as f32 };
        content = content.child(
            col()
                .key("rules-apply-progress")
                .mt(14.0)
                .w_full()
                .px(16.0)
                .py(12.0)
                .gap(8.0)
                .fill(i.bg)
                .border(1.0, i.border_strong)
                .child(
                    row()
                        .w_full()
                        .justify_between()
                        .center_y()
                        .child(text("Applying rules to existing inbox mail…").font(sans(size::SM, 500.0)).color(i.ink))
                        .child(
                            text(format!("{} / {} scanned · {} matched", ar.scanned, ar.total, ar.matched))
                                .font(mono(size::XS))
                                .color(i.muted),
                        ),
                )
                .child(progress(i, "rules-apply-bar", "Applying rules", frac, i.accent, ProgressSize::Sm)),
        );
    } else if let Some(msg) = &st.loaded.apply_rules.done_message {
        let has_undo = !st.loaded.apply_rules.undo_ops.is_empty();
        let mut bar = row()
            .key("rules-apply-done")
            .mt(14.0)
            .w_full()
            .px(16.0)
            .py(10.0)
            .gap(12.0)
            .center_y()
            .fill(i.bg)
            .border(1.0, i.border_strong)
            .child(icon(&icons::CHECK, 14.0).color(i.success))
            .child(text(msg.clone()).font(sans(size::SM, 400.0)).color(i.emphasis).grow(1.0).truncate());
        if has_undo {
            bar = bar.child(button(i, "rules-apply-undo", "Undo", None, Tone::Ghost, Size::Sm).on_press(undo_apply_existing));
        }
        bar = bar.child(button(i, "rules-apply-dismiss", "Dismiss", None, Tone::Quiet, Size::Sm).on_press(|s: &mut AppState| {
            if let Some(st) = &mut s.settings {
                st.loaded.apply_rules.done_message = None;
                st.loaded.apply_rules.undo_ops.clear();
            }
        }));
        content = content.child(bar);
    }
    for acct_id in &st.loaded.gmail_rules_needs_scope {
        let email = s.account(acct_id).map(|a| a.email.clone()).unwrap_or_default();
        let reauth_id = acct_id.clone();
        content = content.child(
            row()
                .key(format!("gmail-rules-scope-banner-{acct_id}"))
                .mt(14.0)
                .w_full()
                .px(16.0)
                .py(12.0)
                .gap(12.0)
                .center_y()
                .fill(i.subtle)
                .border(1.0, i.border_strong)
                .child(el().pin(Some(0.0), Some(0.0), None, Some(0.0)).w(2.0).fill(i.accent))
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(3.0)
                        .child(
                            text("Allow Penmail to manage Gmail filters to run rules 24/7").font(sans(size::SM, 500.0)).color(i.ink).wrap(),
                        )
                        .child(text(email).font(mono(size::XS)).color(i.muted).truncate()),
                )
                .child(button(i, &format!("gmail-rules-scope-allow-{acct_id}"), "Allow in Google", None, Tone::Ink, Size::Sm).on_press_tx(
                    move |s: &mut AppState, tx: &mut Tx| {
                        s.open_reauth_google_consent(&reauth_id, Some(tx.clock()));
                    },
                )),
        );
    }
    if let Some(f) = &st.form {
        content = content.child(rule_form(s, i, f));
    }
    content.child(list).child(
        row()
            .w_full()
            .pt(14.0)
            .gap(24.0)
            .justify_between()
            .child(text(foot).font(sans(size::SM, 400.0).lh(19.0)).color(i.muted).grow(1.0).min_w(0.0).wrap().max_w(640.0))
            .child(text(attn).font(mono(size::XS)).color(i.warning).shrink_by(0.0)),
    )
}

fn toggle_rule(s: &mut AppState, id: &str) {
    let Some(st) = &mut s.settings else { return };
    let mut next: Vec<pm_rules::Rule> = st.loaded.rules.iter().map(|r| r.rule.clone()).collect();
    if let Some(r) = next.iter_mut().find(|r| r.id == id) {
        r.enabled = !r.enabled;
    }
    if s.sample {
        for r in &mut st.loaded.rules {
            if r.rule.id == id {
                r.rule.enabled = !r.rule.enabled;
            }
        }
        return;
    }
    crate::rules::change(next);
}

fn pick(i: &Ink, key: &str, options: &[&str], at: usize, f: fn(&mut AppState, usize)) -> El {
    let mut r = row().key(key).w_full().min_w(0.0).gap(4.0).flex_wrap();
    for (n, o) in options.iter().enumerate() {
        r = r.child(chip(i, o, None, false, n == at).key(format!("{key}-{n}")).on_press(move |s: &mut AppState| f(s, n)));
    }
    r
}

fn form_mut(s: &mut AppState) -> Option<&mut crate::settings::RuleForm> {
    s.settings.as_mut().and_then(|st| st.form.as_mut())
}

/// The form's text fields. `on_edit` needs a field to write to even when the form just closed, so
/// the search field stands in (it's never visible at the same time).
fn edit_name(s: &mut AppState) -> &mut rune::TextEdit {
    let AppState { settings, search, .. } = s;
    match settings.as_mut().and_then(|st| st.form.as_mut()) {
        Some(f) => &mut f.name,
        None => search,
    }
}

fn edit_value(s: &mut AppState) -> &mut rune::TextEdit {
    let AppState { settings, search, .. } = s;
    match settings.as_mut().and_then(|st| st.form.as_mut()) {
        Some(f) => &mut f.value,
        None => search,
    }
}

fn edit_target(s: &mut AppState) -> &mut rune::TextEdit {
    let AppState { settings, search, .. } = s;
    match settings.as_mut().and_then(|st| st.form.as_mut()) {
        Some(f) => &mut f.target,
        None => search,
    }
}

fn rule_form(s: &AppState, i: &Ink, f: &crate::settings::RuleForm) -> El {
    let names: Vec<String> = s.accounts.iter().map(|a| a.email.clone()).collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let input = |key: &str, edit: &rune::TextEdit, ph: &str, access: fn(&mut AppState) -> &mut rune::TextEdit| {
        rune::text_input(edit, sans(size::SM, 400.0))
            .single_line()
            .key(key)
            .label(ph)
            .placeholder(ph, i.muted)
            .caret_color(i.accent)
            .color(i.ink)
            .w(320.0)
            .px(10.0)
            .py(7.0)
            .fill(i.subtle)
            .border(1.0, i.border)
            .focus_border(i.accent)
            .on_edit(access)
    };
    let line = |name: &str, c: El| {
        row()
            .w_full()
            .gap(16.0)
            .items_start()
            .child(text(name).font(LABEL).text_case(TextCase::Uppercase).color(i.muted).w(90.0).pt(4.0))
            .child(c.grow(1.0).min_w(0.0))
    };
    let save = button(i, "rule-save", "Save rule", Some("↵"), Tone::Ink, Size::Sm).on_press(save_form);
    let mut c = col()
        .key("rule-form")
        .mt(20.0)
        .w_full()
        .padding(20.0)
        .gap(14.0)
        .fill(i.surface)
        .border(1.0, i.border_strong)
        .on_key(|s: &mut AppState, ev: &KeyEvent, _: &mut Tx| {
            match ev.key {
                Key::Escape => {
                    if let Some(st) = &mut s.settings {
                        st.form = None;
                    }
                }
                Key::Enter => save_form(s),
                _ => return false,
            }
            true
        })
        .child(line("Name", input("rule-name", &f.name, "Optional, e.g. Receipts to Receipts", edit_name)))
        .child(line(
            "Mailbox",
            if refs.is_empty() {
                text("Add a mailbox first").font(sans(size::SM, 400.0)).color(i.muted)
            } else {
                pick(i, "rule-mailbox", &refs, f.mailbox, |s, n| {
                    if let Some(f) = form_mut(s) {
                        f.mailbox = n;
                    }
                })
            },
        ))
        .child(line(
            "When",
            pick(i, "rule-when", &WHEN, f.when, |s, n| {
                if let Some(f) = form_mut(s) {
                    f.when = n;
                }
            }),
        ));
    if f.needs_value() {
        c = c.child(line("", input("rule-value", &f.value, "e.g. @receipts.example", edit_value)));
    }
    c = c.child(line(
        "Then",
        pick(i, "rule-then", &THEN, f.then, |s, n| {
            if let Some(f) = form_mut(s) {
                f.then = n;
            }
        }),
    ));
    if f.needs_target() {
        let ph = match f.then {
            5 => "name@example.com",
            1 => "Label",
            _ => "Folder, e.g. Receipts",
        };
        c = c.child(line("", input("rule-target", &f.target, ph, edit_target)));
    }
    if let Some(e) = &f.error {
        c = c.child(text(e.clone()).font(sans(size::SM, 400.0)).color(i.danger));
    }
    c.child(
        row()
            .w_full()
            .pt(8.0)
            .gap(8.0)
            .justify_end()
            .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
            .child(button(i, "rule-cancel", "Cancel", Some("esc"), Tone::Quiet, Size::Sm).on_press(|s: &mut AppState| {
                if let Some(st) = &mut s.settings {
                    st.form = None;
                }
            }))
            .child(if refs.is_empty() { crate::ui::tooltip::disabled(save, "Choose a condition and action first") } else { save }),
    )
}

fn save_form(s: &mut AppState) {
    let Some(a) = s.settings.as_ref().and_then(|st| st.form.as_ref()).and_then(|f| s.accounts.get(f.mailbox)).cloned() else { return };
    let id = pm_crypto::random_token(8).unwrap_or_else(|_| "rule".into());
    let Some(st) = &mut s.settings else { return };
    let Some(f) = &mut st.form else { return };
    match f.build(id, crate::rules::mailbox_key(&a)) {
        Ok(rule) => {
            let mut next: Vec<pm_rules::Rule> = st.loaded.rules.iter().map(|r| r.rule.clone()).collect();
            next.push(rule);
            st.form = None;
            if s.sample {
                return;
            }
            crate::rules::change(next);
        }
        Err(e) => f.error = Some(e),
    }
}
