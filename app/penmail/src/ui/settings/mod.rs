//! Settings shell and shared layout primitives, after Doop frames `settings-01..09` and
//! `account-05/06/08/09`: 38 pt titlebar with Inbox back link and `⌘F` filter, 240 pt sidebar
//! with Quick jump, centred content pane with `panein` motion, and 24 pt status bar.

mod account;
mod account_detail;
mod accounts;
mod appearance;
mod devices;
mod identities;
mod keyboard;
mod notifications;
mod plan;
mod privacy;
mod rules;
mod signatures;

use rune::{Color, Cx, El, Key, KeyEvent, ScrollSpec, TextEdit, Tx, col, el, icon, row, text, text_input};

use crate::icons;
use crate::settings::{Section, filter_hits, format_bytes};
use crate::state::AppState;
use crate::theme::{Ink, mono, sans, size};
use crate::ui::limit_sheet::plan_badge;
use crate::ui::parts::{Size, Tone, account_dot, avatar, button, kbd, label};

pub(super) fn open(s: &mut AppState, sec: Section) {
    if let Some(st) = &mut s.settings {
        st.section = sec;
        st.form = None;
        st.hue_picker_for = None;
        st.detail_menu = None;
        st.routing_default_menu = false;
        st.sig_scope_menu = false;
        st.kb_recording = None;
        if sec == Section::Signatures
            && st.sig_selected.is_none()
            && let Some(sig) = s.prefs.signatures.first()
        {
            st.select_signature(sig);
        }
    }
    if !s.sample {
        crate::worker::settings_opened(sec);
    }
}

pub(super) fn open_account_detail(s: &mut AppState, id: pm_core::AccountId) {
    let acct = s.account(&id).cloned();
    if let (Some(st), Some(a)) = (&mut s.settings, acct) {
        st.open_detail(&a);
    }
    if !s.sample {
        crate::worker::settings_opened(Section::AccountDetail);
    }
}

fn nav_item(i: &Ink, s: &AppState, sec: Option<Section>, key: &str, ic: &'static rune::Icon, name: &str, count: Option<String>) -> El {
    let active = sec.is_some() && s.settings.as_ref().map(|st| Some(st.section)) == Some(sec);
    let mut r = row()
        .key(key)
        .role("treeitem")
        .label(name)
        .focusable(sec.is_some())
        .focus_selected(active)
        .level(1)
        .h(30.0)
        .mx(8.0)
        .px(12.0)
        .gap(10.0)
        .center_y()
        .fill(if active { i.accent_soft } else { Color::TRANSPARENT })
        .hover_fill(if active { i.accent_soft } else { i.hover })
        .border_sides([0.0, 0.0, 0.0, 2.0], if active { i.accent } else { Color::TRANSPARENT })
        .child(icon(ic, 16.0).color(if active { i.accent } else { i.icon }))
        .child(
            text(name)
                .font(sans(size::SM, 400.0))
                .color(if active {
                    i.ink
                } else if sec.is_some() {
                    i.text
                } else {
                    i.muted
                })
                .grow(1.0)
                .truncate(),
        );
    if let Some(n) = count {
        r = r.child(text(n).font(mono(size::XS)).color(if active { i.accent } else { i.muted }));
    }
    if let Some(sec) = sec {
        r = r.on_press(move |s: &mut AppState| open(s, sec));
    }
    r
}

fn quick_jump_item(i: &Ink, s: &AppState, a: &pm_core::Account) -> El {
    let active = s.settings.as_ref().is_some_and(|st| st.section == Section::AccountDetail && st.detail_account.as_ref() == Some(&a.id));
    let failing = s.sync_errors.iter().any(|(id, _)| id == &a.id);
    let id = a.id.clone();
    let display = a.label();
    let mut r = row()
        .key(format!("set-qj-{}", a.id))
        .role("treeitem")
        .label(display)
        .focusable(true)
        .focus_selected(active)
        .level(1)
        .h(28.0)
        .mx(8.0)
        .px(12.0)
        .gap(10.0)
        .center_y()
        .fill(if active { i.accent_soft } else { Color::TRANSPARENT })
        .hover_fill(if active { i.accent_soft } else { i.hover })
        .border_sides([0.0, 0.0, 0.0, 2.0], if active { i.accent } else { Color::TRANSPARENT })
        .on_press(move |s: &mut AppState| open_account_detail(s, id.clone()))
        .child(row().w(16.0).center().child(account_dot(a.color, 8.0)))
        .child(text(display).font(sans(size::SM, 400.0)).color(if active { i.ink } else { i.text }).grow(1.0).truncate());
    if failing {
        r = r.child(text("!").font(mono(size::XS)).color(i.warning));
    }
    r
}

fn nav_head(i: &Ink, t: &str, right: Option<String>) -> El {
    let mut r = row().w_full().pt(16.0).pb(6.0).px(20.0).justify_between().center_y().child(label(t, i.muted));
    if let Some(c) = right {
        r = r.child(text(c).font(mono(size::XS)).color(i.muted));
    }
    r
}

fn sidebar(s: &AppState, i: &Ink, sb_w: f32) -> El {
    let query = s.settings.as_ref().map(|st| st.search.text.trim().to_owned()).unwrap_or_default();
    let filtering = !query.is_empty();
    let show = |sec: Section| !filtering || sec.matches_filter(&query);
    let rules_count = s.settings.as_ref().map(|st| st.loaded.rules.len()).unwrap_or(0);
    let devices_count = s
        .settings
        .as_ref()
        .and_then(|st| st.loaded.devices.as_ref().map(|d| d.len() as u32))
        .or_else(|| s.me.as_ref().map(|m| m.devices_used));
    let routing_count = s.prefs.routing_rules.len();
    let sig_count = s.prefs.signatures.len();
    let kb_count = crate::keys::Command::ALL.len();
    let (name, initials) = match &s.me {
        Some(me) => (
            me.user.name.clone().filter(|n| !n.is_empty()).unwrap_or_else(|| me.user.email.clone()),
            pm_core::Address::new(me.user.name.as_deref(), me.user.email.clone()).initials(),
        ),
        None => ("Alex Rivera".into(), "AR".into()),
    };
    let plan = s.me.as_ref().map(|m| m.plan_name()).unwrap_or("Free");

    let mut items = col().key("settings-tree").role("tree").label("Settings").focus_group().w_full().pb(10.0);

    // Mailboxes group
    let mb_any = show(Section::Accounts) || show(Section::Identities) || show(Section::Signatures) || show(Section::Rules);
    if mb_any {
        items = items.child(row().w_full().pt(6.0).pb(6.0).px(20.0).child(label("Mailboxes", i.muted)));
        if show(Section::Accounts) {
            items = items.child(nav_item(
                i,
                s,
                Some(Section::Accounts),
                Section::Accounts.nav_key(),
                &icons::AT_SIGN,
                "Accounts",
                Some(s.accounts.len().to_string()),
            ));
        }
        if show(Section::Identities) {
            items = items.child(nav_item(
                i,
                s,
                Some(Section::Identities),
                Section::Identities.nav_key(),
                &icons::GIT_BRANCH,
                "Identities & routing",
                (routing_count > 0).then(|| routing_count.to_string()),
            ));
        }
        if show(Section::Signatures) {
            items = items.child(nav_item(
                i,
                s,
                Some(Section::Signatures),
                Section::Signatures.nav_key(),
                &icons::PEN,
                "Signatures",
                (sig_count > 0).then(|| sig_count.to_string()),
            ));
        }
        if show(Section::Rules) {
            items = items.child(nav_item(
                i,
                s,
                Some(Section::Rules),
                Section::Rules.nav_key(),
                &icons::FILTER,
                "Rules",
                (rules_count > 0).then(|| rules_count.to_string()),
            ));
        }
    }

    // Preferences group
    let pref_any = show(Section::Appearance) || show(Section::Notifications) || show(Section::Keyboard);
    if pref_any {
        items = items.child(nav_head(i, "Preferences", None));
        if show(Section::Appearance) {
            items =
                items.child(nav_item(i, s, Some(Section::Appearance), Section::Appearance.nav_key(), &icons::MONITOR, "Appearance", None));
        }
        if show(Section::Notifications) {
            items = items.child(nav_item(
                i,
                s,
                Some(Section::Notifications),
                Section::Notifications.nav_key(),
                &icons::BELL,
                "Notifications",
                None,
            ));
        }
        if show(Section::Keyboard) {
            items = items.child(nav_item(
                i,
                s,
                Some(Section::Keyboard),
                Section::Keyboard.nav_key(),
                &icons::KEYBOARD,
                "Keyboard",
                Some(kb_count.to_string()),
            ));
        }
    }

    // System group (Developer is deferred per lead decision #3)
    if show(Section::Privacy) {
        items = items.child(nav_head(i, "System", None)).child(nav_item(
            i,
            s,
            Some(Section::Privacy),
            Section::Privacy.nav_key(),
            &icons::SHIELD,
            "Privacy & advanced",
            None,
        ));
    }

    // Pentelic account group
    let acc_any = show(Section::Account) || show(Section::Devices) || show(Section::Plan);
    if acc_any {
        items = items.child(nav_head(i, "Pentelic account", None));
        if show(Section::Account) {
            items = items.child(nav_item(i, s, Some(Section::Account), Section::Account.nav_key(), &icons::USER, "Account", None));
        }
        if show(Section::Devices) {
            items = items.child(nav_item(
                i,
                s,
                Some(Section::Devices),
                Section::Devices.nav_key(),
                &icons::LAPTOP,
                "Devices",
                devices_count.map(|d| d.to_string()),
            ));
        }
        if show(Section::Plan) {
            items = items.child(nav_item(i, s, Some(Section::Plan), Section::Plan.nav_key(), &icons::CARD, "Plan", None));
        }
    }

    // Quick jump group (every connected mailbox)
    let ql = query.to_lowercase();
    let matching_accounts: Vec<&pm_core::Account> = s
        .accounts
        .iter()
        .filter(|a| !filtering || a.email.to_lowercase().contains(&ql) || a.label().to_lowercase().contains(&ql))
        .collect();
    if !matching_accounts.is_empty() {
        items = items.child(nav_head(i, "Quick jump", Some(matching_accounts.len().to_string())));
        for a in matching_accounts {
            items = items.child(quick_jump_item(i, s, a));
        }
    } else if filtering && !mb_any && !pref_any && !show(Section::Privacy) && !acc_any {
        items =
            items.child(row().w_full().px(20.0).pt(16.0).child(text("No matching settings").font(sans(size::XS, 400.0)).color(i.muted)));
    }

    let version_line = format!("v{} · {}", s.display_version(), sync_word(s));
    col()
        .key("settings-nav")
        .role("navigation")
        .label("Settings")
        .w(sb_w)
        .h_full()
        .min_h(0.0)
        .pt(8.0)
        .pb(8.0)
        .fill(i.bg)
        .border_sides([0.0, 1.0, 0.0, 0.0], i.border)
        .child(col().w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(items))
        .child(
            row()
                .key("settings-footer")
                .mx(8.0)
                .px(12.0)
                .pt(10.0)
                .gap(10.0)
                .center_y()
                .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
                .child(avatar(i, &initials, 24.0))
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(1.0)
                        .child(text(name).key("settings-footer-name").font(sans(size::SM, 400.0)).color(i.emphasis).truncate())
                        .child(
                            text(version_line.clone())
                                .key("settings-footer-version")
                                .help(version_line)
                                .font(mono(size::XS))
                                .color(i.muted)
                                .truncate(),
                        ),
                )
                .child(plan_badge(i, plan).key("settings-footer-plan").shrink_by(0.0)),
        )
}

pub(super) fn sync_word(s: &AppState) -> &'static str {
    match (&s.vault, s.offline) {
        (_, Some(_)) => "offline",
        (crate::encryption::Vault::Ready, _) => "synced",
        _ => "local",
    }
}

pub(super) fn page_header(i: &Ink, eyebrow: &str, title: &str, subtitle: &str, right: El) -> El {
    let mut copy = col().grow(1.0).min_w(0.0).gap(4.0);
    if !eyebrow.is_empty() {
        copy = copy.child(label(eyebrow, i.muted));
    }
    copy = copy
        .child(text(title).font(mono(size::XXL).tracking(-0.48)).color(i.ink).truncate())
        .child(text(subtitle).font(sans(size::SM, 400.0).lh(18.0)).color(i.muted).wrap());
    row().w_full().pb(18.0).gap(20.0).items_end().justify_between().border_sides([0.0, 0.0, 1.0, 0.0], i.border).child(copy).child(right)
}

pub(super) fn sec_head(i: &Ink, title: &str, meta: &str) -> El {
    row()
        .w_full()
        .pt(18.0)
        .pb(8.0)
        .gap(16.0)
        .items_end()
        .justify_between()
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(label(title, i.muted).shrink_by(0.0))
        .child(text(meta).font(mono(size::XS)).color(i.muted).truncate())
}

/// Compact section header (12 pt top gap) for dense multi-section pages like Account detail.
pub(super) fn sec_head_sm(i: &Ink, title: &str, meta: &str) -> El {
    row()
        .w_full()
        .pt(12.0)
        .pb(6.0)
        .gap(16.0)
        .items_end()
        .justify_between()
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(label(title, i.muted).shrink_by(0.0))
        .child(text(meta).font(mono(size::XS)).color(i.muted).truncate())
}

/// First section header directly below a card or page header (no extra top gap).
pub(super) fn sec_head_tight(i: &Ink, title: &str, meta: &str) -> El {
    row()
        .w_full()
        .pb(8.0)
        .gap(16.0)
        .items_end()
        .justify_between()
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(label(title, i.muted).shrink_by(0.0))
        .child(text(meta).font(mono(size::XS)).color(i.muted).truncate())
}

/// Dense settings row (`data-dense="true"`, 9 pt vertical padding).
pub(super) fn set_row_dense(i: &Ink, title: &str, desc: &str, control: El) -> El {
    set_row_styled(i, title, desc, control, 9.0, i.emphasis, true)
}

/// Compact settings row (7 pt vertical padding) for tall multi-section detail pages.
pub(super) fn set_row_compact(i: &Ink, title: &str, desc: &str, control: El) -> El {
    set_row_styled(i, title, desc, control, 7.0, i.emphasis, true)
}

pub(super) fn set_row_styled(i: &Ink, title: &str, desc: &str, control: El, py: f32, title_color: Color, border_bottom: bool) -> El {
    let mut r = row().w_full().py(py).gap(20.0).center_y();
    if border_bottom {
        r = r.border_sides([0.0, 0.0, 1.0, 0.0], i.border);
    }
    r.child(
        col()
            .grow(1.0)
            .min_w(0.0)
            .gap(2.0)
            .child(text(title).font(sans(size::MD, 500.0)).color(title_color).truncate())
            .child(text(desc).font(sans(size::SM, 400.0).lh(18.0)).color(i.muted).wrap()),
    )
    .child(control)
}

/// Dropdown button matching canvas `SetSelect`.
pub(super) fn select_btn(i: &Ink, key: &str, value: &str, width: Option<f32>, small: bool) -> El {
    let h = if small { 26.0 } else { 30.0 };
    let px = if small { 8.0 } else { 10.0 };
    let fs = if small { size::XS } else { size::SM };
    let mut b = row()
        .key(key)
        .role("button")
        .label(value)
        .focusable(true)
        .h(h)
        .px(px)
        .gap(10.0)
        .center_y()
        .justify_between()
        .fill(i.subtle)
        .hover_fill(i.hover)
        .border(1.0, i.border)
        .press_scale(0.98)
        .child(text(value).font(sans(fs, 400.0)).color(i.emphasis).truncate().grow(1.0))
        .child(icon(&icons::CHEVRON_DOWN, 14.0).color(i.icon));
    if let Some(w) = width {
        b = b.w(w);
    } else {
        b = b.min_w(if small { 116.0 } else { 168.0 });
    }
    b
}

/// Inline segmented button strip (canvas `.seg` / `.seg-btn`).
pub(super) type SegmentedItem<'a> = (&'a str, &'a str, bool, Box<dyn Fn(&mut AppState)>);

pub(super) fn segmented(i: &Ink, key: &str, items: Vec<SegmentedItem<'_>>, mono_labels: bool) -> El {
    let mut r = row().key(key).fill(i.bg).border(1.0, i.border);
    let len = items.len();
    for (idx, (k, label_text, active, action)) in items.into_iter().enumerate() {
        let mut btn = row()
            .key(k)
            .role("button")
            .label(label_text)
            .focusable(true)
            .h(26.0)
            .px(if mono_labels { 10.0 } else { 12.0 })
            .center()
            .fill(if active { i.border } else { Color::TRANSPARENT })
            .hover_fill(if active { i.border } else { i.hover })
            .on_press(move |s: &mut AppState| action(s))
            .child(
                text(label_text)
                    .font(if mono_labels {
                        rune::TextStyle::new(size::XS, if active { 600.0 } else { 400.0 }).mono().features("'calt' 0")
                    } else {
                        sans(size::XS, if active { 500.0 } else { 400.0 })
                    })
                    .color(if active { i.ink } else { i.muted }),
            );
        if idx + 1 < len {
            btn = btn.border_sides([0.0, 1.0, 0.0, 0.0], i.border);
        }
        r = r.child(btn);
    }
    r
}

fn edit_filter(s: &mut AppState) -> &mut TextEdit {
    let AppState { settings, search, .. } = s;
    match settings.as_mut() {
        Some(st) => &mut st.search,
        None => search,
    }
}

fn filter_banner(s: &AppState, i: &Ink) -> El {
    let query = s.settings.as_ref().map(|st| st.search.text.trim().to_owned()).unwrap_or_default();
    if query.is_empty() {
        return el();
    }
    let hits = filter_hits(&query);
    if hits.is_empty() {
        return row()
            .key("settings-filter-empty")
            .w_full()
            .mb(14.0)
            .px(14.0)
            .py(10.0)
            .gap(12.0)
            .justify_between()
            .center_y()
            .fill(i.subtle)
            .border(1.0, i.border)
            .child(
                text(format!("No settings matching \"{query}\""))
                    .font(sans(size::SM, 400.0))
                    .color(i.muted)
                    .grow(1.0)
                    .min_w(0.0)
                    .truncate(),
            )
            .child(button(i, "filter-reset", "Clear filter", None, Tone::Quiet, Size::Sm).on_press(|s: &mut AppState| {
                if let Some(st) = &mut s.settings {
                    st.search = TextEdit::new("");
                }
            }));
    }
    let mut chips = row().gap(6.0).flex_wrap();
    for (n, (sec, lbl)) in hits.into_iter().take(6).enumerate() {
        let active = s.settings.as_ref().is_some_and(|st| st.section == sec);
        chips = chips.child(
            row()
                .key(format!("sf-hit-{n}"))
                .role("button")
                .label(format!("{} · {lbl}", sec.title()))
                .focusable(true)
                .h(24.0)
                .px(8.0)
                .gap(6.0)
                .center_y()
                .fill(if active { i.accent_soft } else { i.bg })
                .hover_fill(i.hover)
                .border(1.0, if active { i.accent } else { i.border_strong })
                .on_press(move |s: &mut AppState| open(s, sec))
                .child(text(sec.title()).font(mono(size::XS)).color(if active { i.accent } else { i.muted }))
                .child(text("·").font(mono(size::XS)).color(i.muted))
                .child(text(lbl).font(sans(size::XS, 400.0)).color(i.ink)),
        );
    }
    col()
        .key("settings-filter-hits")
        .w_full()
        .mb(16.0)
        .px(14.0)
        .py(10.0)
        .gap(8.0)
        .fill(i.subtle)
        .border(1.0, i.border)
        .border_sides([1.0, 1.0, 1.0, 2.0], i.accent)
        .child(
            row()
                .w_full()
                .gap(12.0)
                .justify_between()
                .center_y()
                .child(label(format!("Matches for \"{query}\""), i.muted).grow(1.0).min_w(0.0).truncate())
                .child(text("Click to jump · Esc clears").font(mono(size::XS)).color(i.muted)),
        )
        .child(chips)
}

fn confirm_remove_account_sheet(s: &AppState, i: &Ink, id: &pm_core::AccountId) -> [El; 2] {
    let Some(a) = s.account(id) else { return [el(), el()] };
    let email = a.email.clone();
    let provider = s.provider_name(a);
    let is_shared = a.is_shared();
    let children = s.shared_children_of(id);
    let child_count = children.len();
    let child_list = children.iter().take(3).map(|c| c.email.as_str()).collect::<Vec<_>>().join(", ");
    let cache = s
        .settings
        .as_ref()
        .and_then(|st| st.loaded.account_stats.get(id))
        .map(|st| format_bytes(st.local_bytes))
        .unwrap_or_else(|| "local".into());
    let is_gmail = a.provider == pm_core::ProviderKind::Gmail;
    let revoke_on = s.settings.as_ref().is_some_and(|st| st.confirm_remove_revoke_google);
    let remove_id = id.clone();
    let close = |s: &mut AppState| {
        if let Some(st) = &mut s.settings {
            st.confirm_remove_account = None;
            st.confirm_remove_revoke_google = false;
        }
    };
    let (eyebrow, body_text, confirm_label) = if is_shared {
        (
            "Remove shared mailbox",
            "Removes it from Penmail on this Mac and your other Macs. Nothing changes in Microsoft 365.".to_owned(),
            "Remove shared mailbox".to_owned(),
        )
    } else if child_count > 0 {
        let extra = if child_count > 3 { format!("{child_list}, and {} more", child_count - 3) } else { child_list };
        (
            "Remove mailbox",
            format!(
                "Penmail will stop syncing {email}, clear its {cache} local cache, and remove its credentials from this Mac's Keychain. Also removes {child_count} shared mailbox{} ({extra}) and their cached local mail. Your mail on {provider} is never touched.",
                if child_count == 1 { "" } else { "es" }
            ),
            format!("Remove account & {child_count} shared"),
        )
    } else {
        (
            "Remove mailbox",
            format!(
                "Penmail will stop syncing {email}, clear its {cache} local cache, and remove its credentials from this Mac's Keychain. Your mail on {provider} is never touched."
            ),
            "Remove account".to_owned(),
        )
    };
    let mut body = col()
        .padding(28.0)
        .child(label(eyebrow, i.danger))
        .child(text(format!("Remove {email}?")).font(mono(size::XL).tracking(-0.4)).color(i.ink).wrap().mt(12.0))
        .child(text(body_text).font(sans(size::SM, 400.0).lh(20.0)).color(i.muted).wrap().mt(8.0));
    if is_gmail {
        let revoke_box = row()
            .key("remove-acct-revoke-box")
            .size(16.0, 16.0)
            .shrink_by(0.0)
            .center()
            .border(1.0, if revoke_on { i.accent } else { i.border_strong })
            .fill(if revoke_on { i.accent } else { i.subtle })
            .motion(crate::motion::spring(crate::motion::ROW));
        let revoke_box = if revoke_on {
            revoke_box.child(crate::motion::draw_on(icon(&icons::CHECK, 12.0).color(i.on_accent).key("remove-acct-revoke-tick")))
        } else {
            revoke_box
        };
        body = body
            .child(
                row()
                    .key("remove-acct-revoke-google")
                    .role("checkbox")
                    .checked(revoke_on)
                    .label("Also remove Penmail's access in your Google Account (your other Macs will need to reconnect)")
                    .focusable(true)
                    .w_full()
                    .mt(16.0)
                    .pt(14.0)
                    .gap(10.0)
                    .items_start()
                    .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
                    .on_press(|s: &mut AppState| {
                        if let Some(st) = &mut s.settings {
                            st.confirm_remove_revoke_google = !st.confirm_remove_revoke_google;
                        }
                    })
                    .child(revoke_box.mt(2.0))
                    .child(
                        text("Also remove Penmail's access in your Google Account (your other Macs will need to reconnect)")
                            .font(sans(size::SM, 400.0).lh(19.0))
                            .color(i.text)
                            .wrap()
                            .grow(1.0),
                    ),
            )
            .child(
                row()
                    .key("remove-acct-google-permissions")
                    .role("link")
                    .label("Manage permissions in Google Account")
                    .focusable(true)
                    .mt(10.0)
                    .gap(5.0)
                    .center_y()
                    .px(4.0)
                    .py(2.0)
                    .ml(-4.0)
                    .hover_fill(i.subtle)
                    .focus_ring(2.0, 2.0, i.accent)
                    .on_press_tx(|_: &mut AppState, tx: &mut Tx| {
                        crate::ui::parts::open(tx, pm_sync::gmail::oauth::PERMISSIONS_URL);
                    })
                    .child(text("myaccount.google.com/permissions").font(mono(size::XS)).color(i.accent))
                    .child(icon(&icons::EXTERNAL, 13.0).color(i.accent)),
            );
    }
    let panel = col()
        .key("remove-account-sheet")
        .role("alertdialog")
        .label(format!("Remove {email}?"))
        .modal(true, close)
        .w(480.0)
        .fill(i.surface)
        .border(1.0, i.border_strong)
        .shadow(12.0, 32.0, i.shadow)
        .child(body)
        .child(
            row()
                .w_full()
                .px(28.0)
                .py(14.0)
                .gap(8.0)
                .justify_end()
                .fill(i.bg)
                .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
                .child(button(i, "remove-acct-cancel", "Cancel", Some("esc"), Tone::Ghost, Size::Md).on_press(close))
                .child(button(i, "remove-acct-confirm", &confirm_label, None, Tone::Danger, Size::Md).on_press(move |s: &mut AppState| {
                    s.remove_account(&remove_id);
                })),
        );
    crate::motion::overlay(
        "remove-acct-layer",
        i,
        0.45,
        |p| col().items_center().justify_center().child(p),
        panel,
        crate::motion::sheet_in,
        (0.5, 0.5),
    )
}

fn confirm_delete_account_sheet(s: &AppState, i: &Ink) -> [El; 2] {
    let email = s.me.as_ref().map(|m| m.user.email.clone()).unwrap_or_else(|| "your Pentelic account".into());
    let close = |s: &mut AppState| {
        if let Some(st) = &mut s.settings {
            st.confirm_delete_account = false;
        }
    };
    let panel = col()
        .key("delete-account-sheet")
        .role("alertdialog")
        .label("Delete your Pentelic account?")
        .modal(true, close)
        .w(480.0)
        .fill(i.surface)
        .border(1.0, i.border_strong)
        .shadow(12.0, 32.0, i.shadow)
        .child(
            col()
                .padding(28.0)
                .child(label("Danger zone", i.danger))
                .child(text("Delete your Pentelic account?").font(mono(size::XL).tracking(-0.4)).color(i.ink).mt(12.0))
                .child(
                    text(format!(
                        "This permanently deletes {email}, your encrypted synced setup, and your device list from Pentelic. Your mailboxes and email on your providers are never touched."
                    ))
                    .font(sans(size::SM, 400.0).lh(20.0))
                    .color(i.muted)
                    .wrap()
                    .mt(8.0),
                ),
        )
        .child(
            row()
                .w_full()
                .px(28.0)
                .py(14.0)
                .gap(8.0)
                .justify_end()
                .fill(i.bg)
                .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
                .child(button(i, "delete-acct-cancel", "Cancel", Some("esc"), Tone::Ghost, Size::Md).on_press(close))
                .child(button(i, "delete-acct-confirm", "Delete account", None, Tone::Danger, Size::Md).on_press(|s: &mut AppState| {
                    if let Some(st) = &mut s.settings {
                        st.confirm_delete_account = false;
                    }
                    if s.sample {
                        s.settings = None;
                        s.me = None;
                        s.phase = crate::state::Phase::Welcome;
                        return;
                    }
                    crate::worker::delete_account();
                })),
        );
    crate::motion::overlay(
        "delete-acct-layer",
        i,
        0.45,
        |p| col().items_center().justify_center().child(p),
        panel,
        crate::motion::sheet_in,
        (0.5, 0.5),
    )
}

fn keys(s: &mut AppState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if s.settings.as_ref().is_some_and(|st| st.section == Section::Keyboard && st.kb_recording.is_some()) {
        return keyboard::handle_record_key(s, ev);
    }
    if ev.is_command('f') {
        tx.focus("settings-filter", true);
        return true;
    }
    if ev.is_command('n')
        && let Some(sec) = s.settings.as_ref().map(|st| st.section)
    {
        match sec {
            Section::Accounts => {
                s.open_add_account();
                return true;
            }
            Section::Rules => {
                if let Some(st) = &mut s.settings {
                    st.form = Some(crate::settings::RuleForm::default());
                }
                return true;
            }
            Section::Signatures => {
                signatures::start_new_signature(s);
                return true;
            }
            _ => {}
        }
    }
    if ev.key == Key::Escape {
        let Some(st) = &mut s.settings else { return false };
        if st.confirm_remove_account.is_some() {
            st.confirm_remove_account = None;
            st.confirm_remove_revoke_google = false;
            return true;
        }
        if st.confirm_delete_account {
            st.confirm_delete_account = false;
            return true;
        }
        if st.hue_picker_for.is_some() || st.detail_menu.is_some() || st.routing_default_menu || st.sig_scope_menu {
            st.hue_picker_for = None;
            st.detail_menu = None;
            st.routing_default_menu = false;
            st.sig_scope_menu = false;
            return true;
        }
        if st.form.is_some() {
            st.form = None;
            return true;
        }
        if st.routing_builder_open || st.routing_test_open || st.detail_adding_alias || st.sig_adding {
            st.routing_builder_open = false;
            st.routing_test_open = false;
            st.detail_adding_alias = false;
            st.sig_adding = false;
            return true;
        }
        if !st.search.text.is_empty() {
            st.search = TextEdit::new("");
            return true;
        }
        if st.section == Section::AccountDetail {
            st.section = Section::Accounts;
            st.detail_account = None;
            return true;
        }
        s.settings = None;
        return true;
    }
    false
}

fn status_copy(s: &AppState, i: &Ink) -> (Color, String, String, &'static str) {
    let Some(st) = &s.settings else {
        return (i.success, String::new(), "Settings".into(), "Esc inbox");
    };
    let center = match st.section {
        Section::AccountDetail => {
            let email = st.detail_account.as_ref().and_then(|id| s.account(id)).map(|a| a.email.as_str()).unwrap_or("Account");
            format!("Settings · Accounts / {email}")
        }
        sec => format!("Settings · {}", sec.title()),
    };
    if let Some((msg, err)) = &s.notice {
        return (if *err { i.warning } else { i.success }, msg.clone(), center, "Esc inbox · ⌘F filter");
    }
    match st.section {
        Section::Accounts => {
            let err_n = s.sync_errors.len();
            let ok_n = s.accounts.len().saturating_sub(err_n);
            if err_n > 0 {
                (i.warning, format!("{ok_n} synced · {err_n} needs reconnect"), center, "Esc inbox · ⌘F filter")
            } else {
                (i.success, format!("{ok_n} synced · {}", sync_word(s)), center, "Esc inbox · ⌘F filter")
            }
        }
        Section::AccountDetail => {
            let prov = st.detail_account.as_ref().and_then(|id| s.account(id)).map(|a| s.provider_name(a)).unwrap_or("Mailbox");
            (i.success, format!("synced · {prov}"), center, "Esc back · ⌘F filter")
        }
        Section::Appearance => {
            let ap = &s.prefs.appearance;
            (
                i.success,
                format!("{} · theme {} · {}% {}", sync_word(s), s.appearance.as_str(), s.text_scale_pct(), ap.reading_font.label()),
                center,
                "Esc inbox · ⌘F filter",
            )
        }
        Section::Signatures => {
            (i.success, format!("{} · {} signatures configured", sync_word(s), s.prefs.signatures.len()), center, "Esc inbox · ⌘F filter")
        }
        Section::Keyboard => {
            let conflicts = s.keymap.conflicts().len();
            let rec = st.kb_recording.is_some();
            if conflicts > 0 && rec {
                (i.warning, format!("{conflicts} conflict · recording shortcut"), center, "Esc cancel · ? cheatsheet")
            } else if rec {
                (i.accent, "Recording shortcut…".into(), center, "Esc cancel · ? cheatsheet")
            } else if conflicts > 0 {
                (i.warning, format!("{conflicts} shortcut conflict"), center, "Esc inbox · ⌘F filter")
            } else {
                (
                    i.success,
                    format!("Preset {} · {} shortcuts", s.keymap.preset().name(), crate::keys::Command::ALL.len()),
                    center,
                    "Esc inbox · ⌘F filter",
                )
            }
        }
        Section::Privacy => {
            let total = format_bytes(st.loaded.storage.total_bytes());
            (i.success, format!("{} · {total} local · undo {}s", sync_word(s), s.undo_send_secs), center, "Esc inbox · ⌘F filter")
        }
        Section::Notifications if s.macos.notify.quiet_hours_enabled => (
            i.success,
            format!(
                "{} · quiet hours {}–{}",
                sync_word(s),
                crate::macos::notify::format_hhmm(s.macos.notify.quiet_start_mins),
                crate::macos::notify::format_hhmm(s.macos.notify.quiet_end_mins),
            ),
            center,
            "Esc inbox · ⌘F filter",
        ),
        Section::Rules => {
            let at = st.loaded.rules.iter().filter(|r| r.placement.at_provider()).count();
            let att = st.loaded.rules.iter().filter(|r| r.needs_attention()).count();
            if att > 0 {
                (i.warning, format!("{} · {at} rules at provider · {att} needs repair", sync_word(s)), center, "Esc inbox · ⌘F filter")
            } else {
                (i.success, format!("{} · {at} rules at provider", sync_word(s)), center, "Esc inbox · ⌘F filter")
            }
        }
        _ => (
            i.success,
            format!(
                "{} · {} mailbox{} · setup sync {}",
                sync_word(s),
                s.accounts.len(),
                if s.accounts.len() == 1 { "" } else { "es" },
                if matches!(s.vault, crate::encryption::Vault::Ready) { "on" } else { "off" }
            ),
            center,
            "Esc inbox · ⌘F filter",
        ),
    }
}

pub fn view(s: &AppState, cx: &mut Cx<AppState>, i: &Ink) -> El {
    let Some(st) = &s.settings else { return el() };
    let (vw, _) = cx.window_size();
    let narrow = vw < 900.0;
    let sb_w = if narrow { 172.0 } else { 240.0 };
    let content_px = if narrow { 16.0 } else { 40.0 };
    let filter_w = if narrow { 156.0 } else { 236.0 };
    let body = match st.section {
        Section::Accounts => accounts::accounts(s, i),
        Section::AccountDetail => account_detail::account_detail(s, i),
        Section::Identities => identities::identities(s, i),
        Section::Signatures => signatures::signatures(s, i, narrow),
        Section::Rules => rules::rules(s, i),
        Section::Appearance => appearance::appearance(s, i),
        Section::Keyboard => keyboard::keyboard(s, i, narrow),
        Section::Privacy => privacy::privacy(s, i),
        Section::Notifications => notifications::notifications(s, i),
        Section::Account => account::account(s, i),
        Section::Devices => devices::devices(s, i),
        Section::Plan => plan::plan(s, i, narrow),
    };
    let breadcrumb = match st.section {
        Section::AccountDetail => {
            let email = st.detail_account.as_ref().and_then(|id| s.account(id)).map(|a| a.email.as_str()).unwrap_or("Account");
            row()
                .grow(1.0)
                .min_w(0.0)
                .gap(8.0)
                .center_y()
                .child(
                    row()
                        .key("detail-back")
                        .role("button")
                        .label("Back to Accounts")
                        .focusable(true)
                        .h(24.0)
                        .px(6.0)
                        .gap(4.0)
                        .shrink_by(0.0)
                        .center_y()
                        .hover_fill(i.hover)
                        .on_press(|s: &mut AppState| open(s, Section::Accounts))
                        .child(icon(&icons::CHEVRON_LEFT, 13.0).color(i.muted))
                        .child(label("Settings · Accounts", i.muted)),
                )
                .child(text("/").font(mono(size::XS)).color(i.muted))
                .child(label(email, i.emphasis).truncate())
        }
        sec => label(format!("Settings · {}", sec.title()), i.muted).grow(1.0).min_w(0.0).truncate(),
    };
    let filter_box = row()
        .w(filter_w)
        .shrink_by(0.0)
        .h(26.0)
        .px(8.0)
        .gap(8.0)
        .center_y()
        .fill(i.subtle)
        .border(1.0, if !st.search.text.is_empty() { i.accent } else { i.border })
        .child(icon(&icons::SEARCH, 14.0).color(i.icon))
        .child(
            text_input(&st.search, sans(size::XS, 400.0))
                .single_line()
                .key("settings-filter")
                .label("Filter settings")
                .placeholder("Filter settings", i.muted)
                .caret_color(i.accent)
                .color(i.ink)
                .grow(1.0)
                .min_w(0.0)
                .on_edit(edit_filter),
        )
        .child(if st.search.text.is_empty() {
            kbd(i, "⌘F")
        } else {
            row()
                .key("settings-filter-clear")
                .role("button")
                .label("Clear filter")
                .help("Clear filter")
                .focusable(true)
                .size(18.0, 18.0)
                .center()
                .hover_fill(i.hover)
                .on_press(|s: &mut AppState| {
                    if let Some(st) = &mut s.settings {
                        st.search = TextEdit::new("");
                    }
                })
                .child(icon(&icons::CLOSE, 12.0).color(i.muted))
        });

    let top = row()
        .key("settings-bar")
        .h(38.0)
        .w_full()
        .center_y()
        .fill(i.bg)
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .window_drag()
        .child(
            row().w(sb_w).h_full().pl(16.0).pr(10.0).justify_end().center_y().border_sides([0.0, 1.0, 0.0, 0.0], i.border).child(
                row()
                    .key("settings-back")
                    .role("button")
                    .label("Back to inbox")
                    .focusable(true)
                    .h(26.0)
                    .px(8.0)
                    .gap(6.0)
                    .center_y()
                    .hover_fill(i.hover)
                    .on_press(|s: &mut AppState| s.settings = None)
                    .child(icon(&icons::ARROW_LEFT, 14.0).color(i.muted))
                    .child(text("Inbox").font(sans(size::XS, 400.0)).color(i.muted)),
            ),
        )
        .child(row().grow(1.0).min_w(0.0).h_full().px(20.0).gap(12.0).center_y().justify_between().child(breadcrumb).child(filter_box));

    let max_w = match st.section {
        Section::Rules => 1040.0,
        Section::Signatures | Section::Privacy => 980.0,
        _ => 960.0,
    };
    let pane_key = match st.section {
        Section::AccountDetail => format!("settings-pane-detail-{}", st.detail_account.as_ref().map(|a| a.as_str()).unwrap_or("")),
        sec => format!("settings-pane-{}", sec.title()),
    };
    let content = col().w_full().max_w(max_w).child(filter_banner(s, i)).child(body);
    let main = col().grow(1.0).min_w(0.0).h_full().fill(i.surface).scroll(ScrollSpec { stick_bottom: false }).child(
        // `panein`: each section rises 4 pt and fades in over `--dur-pane` (keyed by section).
        col()
            .w_full()
            .items_center()
            .py(if st.section == Section::Notifications { 16.0 } else { 22.0 })
            .px(content_px)
            .child(crate::motion::pane_in(content.key(pane_key))),
    );

    let (dot_color, left_text, center_text, right_text) = status_copy(s, i);
    let status = row()
        .key("settings-status")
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
                .min_w(0.0)
                .gap(6.0)
                .center_y()
                .child(el().size(6.0, 6.0).shrink_by(0.0).radius(3.0).fill(dot_color))
                .child(text(left_text).font(mono(size::XS)).color(if dot_color == i.warning { i.warning } else { i.muted }).truncate()),
        )
        .child(text(center_text).font(mono(size::XS)).color(i.muted).truncate())
        .child(row().grow(1.0).min_w(0.0).justify_end().child(text(right_text).font(mono(size::XS)).color(i.muted).truncate()));

    let mut shell = col()
        .key("settings")
        .w_full()
        .h_full()
        .fill(i.bg)
        .on_key(keys)
        .child(top)
        .child(row().w_full().grow(1.0).min_h(0.0).child(sidebar(s, i, sb_w)).child(main))
        .child(status);

    if let Some(id) = &st.confirm_remove_account {
        shell = shell.children(confirm_remove_account_sheet(s, i, id));
    }
    if st.confirm_delete_account {
        shell = shell.children(confirm_delete_account_sheet(s, i));
    }
    shell
}
