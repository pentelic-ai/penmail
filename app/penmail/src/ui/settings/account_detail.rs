//! Settings > Account detail (`settings-02-account-detail`):
//! per-mailbox header, display name, 8-hue identity colour picker, send-as aliases,
//! default signature, reply-from rule, connection details grid, sync window,
//! per-account notifications, and Danger zone -> Remove account.

use rune::{Color, El, Key, KeyEvent, TextEdit, Tx, col, el, icon, row, text, text_input};

use crate::icons;
use crate::settings::{DetailMenu, HUE_NAMES, ReplyRule, SyncWindow, format_bytes, format_count, hue_name, setting_keys};
use crate::state::AppState;
use crate::theme::{Ink, account_hue, mono, sans, size};
use crate::ui::parts::{ProviderBadgeSize, Size, Tone, account_dot, button, chip, label, provider_badge, toggle};

use super::{open, sec_head_sm, select_btn, set_row_compact, set_row_styled};

fn save_display_name(s: &mut AppState, id: &pm_core::AccountId) {
    let name = s.settings.as_ref().map(|st| st.detail_name.text.trim().to_owned()).filter(|n| !n.is_empty());
    let mut updated = None;
    if let Some(a) = s.accounts.iter_mut().find(|a| &a.id == id)
        && a.display_name != name
    {
        a.display_name = name;
        updated = Some(a.clone());
    }
    if let Some(acct) = updated
        && !s.sample
    {
        crate::worker::update_account(acct);
    }
}

fn edit_detail_name(s: &mut AppState) -> &mut TextEdit {
    let AppState { settings, search, .. } = s;
    match settings.as_mut() {
        Some(st) => &mut st.detail_name,
        None => search,
    }
}

fn edit_alias_email(s: &mut AppState) -> &mut TextEdit {
    let AppState { settings, search, .. } = s;
    match settings.as_mut() {
        Some(st) => &mut st.detail_alias_email,
        None => search,
    }
}

fn edit_alias_name(s: &mut AppState) -> &mut TextEdit {
    let AppState { settings, search, .. } = s;
    match settings.as_mut() {
        Some(st) => &mut st.detail_alias_name,
        None => search,
    }
}

fn add_alias(s: &mut AppState, id: &pm_core::AccountId) {
    let (email, name) = {
        let Some(st) = &mut s.settings else { return };
        let e = st.detail_alias_email.text.trim().to_owned();
        let n = st.detail_alias_name.text.trim().to_owned();
        if e.is_empty() || !e.contains('@') {
            st.detail_alias_error = Some("Enter a valid alias email address.".into());
            return;
        }
        st.detail_alias_error = None;
        (e, (!n.is_empty()).then_some(n))
    };
    let mut updated_acct = None;
    if let Some(a) = s.accounts.iter_mut().find(|a| &a.id == id)
        && !a.email.eq_ignore_ascii_case(&email)
        && !a.aliases.iter().any(|x| x.eq_ignore_ascii_case(&email))
    {
        a.aliases.push(email.clone());
        updated_acct = Some(a.clone());
    }
    let ident = pm_core::Identity { id: 0, account: id.clone(), email: email.clone(), name, signature: None, is_default: false };
    if let Some(st) = &mut s.settings {
        let list = st.loaded.identities.entry(id.clone()).or_default();
        if !list.iter().any(|x| x.email.eq_ignore_ascii_case(&email)) {
            list.push(ident.clone());
        }
        st.detail_adding_alias = false;
        st.detail_alias_email = TextEdit::new("");
        st.detail_alias_name = TextEdit::new("");
    }
    if !s.sample {
        if let Some(acct) = updated_acct {
            crate::worker::update_account(acct);
        }
        crate::worker::upsert_identity(ident);
    }
    s.notice = Some((format!("Added send-as alias {email}"), false));
}

fn remove_alias(s: &mut AppState, id: &pm_core::AccountId, alias_email: &str) {
    let mut updated_acct = None;
    if let Some(a) = s.accounts.iter_mut().find(|a| &a.id == id) {
        a.aliases.retain(|x| !x.eq_ignore_ascii_case(alias_email));
        updated_acct = Some(a.clone());
    }
    if let Some(st) = &mut s.settings
        && let Some(list) = st.loaded.identities.get_mut(id)
    {
        list.retain(|x| !x.email.eq_ignore_ascii_case(alias_email));
    }
    if !s.sample {
        if let Some(acct) = updated_acct {
            crate::worker::update_account(acct);
        }
        crate::worker::delete_identity(id.clone(), alias_email.to_owned());
    }
    s.notice = Some((format!("Removed alias {alias_email}"), false));
}

fn connection_cells(a: &pm_core::Account, choice: crate::state::ProviderChoice, has_error: bool) -> [(&'static str, String, bool); 4] {
    match a.provider {
        pm_core::ProviderKind::Graph => [
            ("Auth", "Microsoft OAuth 2.0".into(), false),
            ("Incoming", "graph.microsoft.com".into(), false),
            ("Outgoing", "Graph /sendMail".into(), false),
            ("Token scope", if has_error { "expired".into() } else { "Mail.ReadWrite · valid".into() }, !has_error),
        ],
        pm_core::ProviderKind::Resend => [
            ("Auth", "Resend API key".into(), false),
            ("Receiving", "api.resend.com".into(), false),
            ("Outgoing", "Resend /emails".into(), false),
            ("Key scope", if has_error { "re-check key".into() } else { "full_access · valid".into() }, !has_error),
        ],
        pm_core::ProviderKind::Imap | pm_core::ProviderKind::Gmail => {
            let imap_ep = a.imap.as_ref().map(|s| format!("{}:{}", s.imap.host, s.imap.port)).unwrap_or_else(|| "imap:993".into());
            let smtp_ep = a.imap.as_ref().map(|s| format!("{}:{}", s.smtp.host, s.smtp.port)).unwrap_or_else(|| "smtp:465".into());
            let auth = match choice {
                crate::state::ProviderChoice::ICloud => "iCloud app password",
                crate::state::ProviderChoice::Fastmail => "Fastmail app password",
                crate::state::ProviderChoice::Gmail => "Google app password",
                crate::state::ProviderChoice::Microsoft => "Microsoft 365 password",
                _ => "IMAP password · Keychain",
            };
            [
                ("Auth", auth.into(), false),
                ("Incoming IMAP", imap_ep, false),
                ("Outgoing SMTP", smtp_ep, false),
                ("Transport", if has_error { "auth required".into() } else { "TLS 1.3 · valid".into() }, !has_error),
            ]
        }
    }
}

type DropdownItem = (String, String, bool, Box<dyn Fn(&mut AppState)>);

fn dropdown_list(i: &Ink, key: &str, items: Vec<DropdownItem>) -> El {
    let mut c = col().key(key).w(240.0).fill(i.bg).border(1.0, i.border_strong).mt(4.0);
    for (k, lbl, active, action) in items {
        c = c.child(
            row()
                .key(k)
                .role("option")
                .label(lbl.clone())
                .focusable(true)
                .w_full()
                .h(28.0)
                .px(10.0)
                .justify_between()
                .center_y()
                .fill(if active { i.accent_soft } else { Color::TRANSPARENT })
                .hover_fill(if active { i.accent_soft } else { i.hover })
                .on_press(move |s: &mut AppState| action(s))
                .child(
                    text(lbl)
                        .font(sans(size::XS, if active { 500.0 } else { 400.0 }))
                        .color(if active { i.ink } else { i.emphasis })
                        .truncate(),
                )
                .child(if active { icon(&icons::CHECK, 12.0).color(i.accent) } else { el() }),
        );
    }
    c
}

pub(super) fn account_detail(s: &AppState, i: &Ink) -> El {
    let Some(st) = &s.settings else { return el() };
    let Some(id) = st.detail_account.clone().or_else(|| s.accounts.first().map(|a| a.id.clone())) else {
        return col().w_full().py(40.0).items_center().gap(12.0).child(text("Mailbox not found").font(mono(size::MD)).color(i.ink)).child(
            button(i, "back-accts", "Back to Accounts", None, Tone::Ghost, Size::Sm).on_press(|s: &mut AppState| {
                open(s, crate::settings::Section::Accounts);
            }),
        );
    };
    let Some(a) = s.account(&id) else { return el() };

    let acct_key = crate::rules::mailbox_key(a);
    let ap = s.prefs.account_prefs(&acct_key);
    let stats = st.loaded.account_stats.get(&id).copied().unwrap_or_default();
    let auth_issue = s.sys.auth_issue_for(&id);
    let tls_issue = s.sys.tls_issue_for(&id);
    let has_error = auth_issue.is_some() || tls_issue.is_some() || s.sync_errors.iter().any(|(eid, _)| eid == &id);
    let provider_choice = s.provider_choice(a);
    let provider_name = s.provider_name(a);

    // Header
    let mut title_line = row()
        .w_full()
        .min_w(0.0)
        .gap(10.0)
        .center_y()
        .child(account_dot(a.color, 10.0))
        .child(text(a.email.clone()).font(mono(size::XXL).tracking(-0.48)).color(i.ink).truncate());
    if ap.shared_mailbox {
        title_line = title_line.child(chip(i, "Shared mailbox", None, false, false));
    }
    let sync_status = if auth_issue.is_some() {
        row()
            .gap(6.0)
            .center_y()
            .child(el().size(6.0, 6.0).radius(3.0).fill(i.warning))
            .child(text("Re-authentication required").font(mono(size::XS)).color(i.warning))
    } else if let Some(tls) = tls_issue {
        row()
            .gap(6.0)
            .center_y()
            .child(el().size(6.0, 6.0).radius(3.0).fill(i.danger))
            .child(text(format!("Certificate changed on {}", tls.host)).font(mono(size::XS)).color(i.danger))
    } else if let Some(u) = s.sys.unreachable_for(&id) {
        row()
            .key("detail-unreachable-status")
            .help(u.tooltip(s.now_secs()))
            .gap(6.0)
            .center_y()
            .child(el().size(6.0, 6.0).radius(3.0).fill(i.warning))
            .child(text(format!("Can't reach {}", u.host)).font(mono(size::XS)).color(i.warning))
    } else if has_error {
        row()
            .gap(6.0)
            .center_y()
            .child(el().size(6.0, 6.0).radius(3.0).fill(i.warning))
            .child(text("Re-authentication required").font(mono(size::XS)).color(i.warning))
    } else if s.sync_visible_for(&id) {
        row()
            .gap(6.0)
            .center_y()
            .child(el().size(6.0, 6.0).radius(3.0).fill(i.accent))
            .child(text("Syncing…").font(mono(size::XS)).color(i.accent))
    } else {
        let lbl = if s.sample {
            "Synced 14s ago".to_owned()
        } else {
            let raw = s.last_sync_label();
            let mut chars = raw.chars();
            match chars.next() {
                Some(c) => c.to_uppercase().collect::<String>() + chars.as_str(),
                None => raw,
            }
        };
        row()
            .gap(6.0)
            .center_y()
            .child(el().size(6.0, 6.0).radius(3.0).fill(i.success))
            .child(text(lbl).font(mono(size::XS)).color(i.success))
    };

    let reauth_id = id.clone();
    let sync_id = id.clone();
    let header = row()
        .w_full()
        .pb(10.0)
        .gap(16.0)
        .center_y()
        .justify_between()
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(
            row().gap(14.0).center_y().grow(1.0).min_w(0.0).child(provider_badge(i, provider_choice, ProviderBadgeSize::Md)).child(
                col().grow(1.0).gap(4.0).min_w(0.0).child(title_line).child(
                    row()
                        .w_full()
                        .min_w(0.0)
                        .gap(8.0)
                        .center_y()
                        .child(sync_status)
                        .child(text("·").font(mono(size::XS)).color(i.icon))
                        .child(text(provider_name).font(mono(size::XS)).color(i.muted).truncate())
                        .child(text("·").font(mono(size::XS)).color(i.icon))
                        .child(
                            text(format!("{} messages · {} local", format_count(stats.messages), format_bytes(stats.local_bytes)))
                                .font(mono(size::XS))
                                .color(i.muted)
                                .truncate(),
                        ),
                ),
            ),
        )
        .child(
            row()
                .gap(8.0)
                .shrink_by(0.0)
                .center_y()
                .child(button(i, "detail-reauth", "Re-authorise", None, Tone::Ghost, Size::Sm).on_press(move |s: &mut AppState| {
                    if s.sample {
                        s.sync_errors.retain(|(e, _)| e != &reauth_id);
                        s.notice = Some(("Re-authorised mailbox".into(), false));
                        return;
                    }
                    if let Some(acct) = s.account(&reauth_id).cloned() {
                        s.open_add_account();
                        s.add.choice = s.provider_choice(&acct);
                        s.add.form = true;
                        s.add.email = TextEdit::new(acct.email);
                        s.add.prefill_servers();
                    }
                }))
                .child(button(i, "detail-sync-now", "Sync now", None, Tone::Ghost, Size::Sm).on_press(move |s: &mut AppState| {
                    if s.sample {
                        s.notice = Some(("Synced mailbox just now".into(), false));
                    } else {
                        s.sync_account(&sync_id);
                    }
                })),
        );

    // Build list of send-as identities (always includes primary)
    let mut alias_rows: Vec<(String, String, bool)> = Vec::new();
    let stored_ids = st.loaded.identities.get(&id).cloned().unwrap_or_default();
    if stored_ids.is_empty() {
        alias_rows.push((a.email.clone(), a.label().to_owned(), true));
        for al in &a.aliases {
            alias_rows.push((al.clone(), a.label().to_owned(), false));
        }
    } else {
        for ident in &stored_ids {
            let primary = ident.is_default || ident.email.eq_ignore_ascii_case(&a.email);
            alias_rows.push((ident.email.clone(), ident.name.clone().unwrap_or_else(|| a.label().to_owned()), primary));
        }
        for al in &a.aliases {
            if !alias_rows.iter().any(|(e, _, _)| e.eq_ignore_ascii_case(al)) {
                alias_rows.push((al.clone(), a.label().to_owned(), false));
            }
        }
    }

    // Identity & aliases section
    let name_save_id = id.clone();
    let name_input = text_input(&st.detail_name, sans(size::SM, 400.0))
        .single_line()
        .key("detail-display-name")
        .label("Display name")
        .placeholder("Display name", i.icon)
        .caret_color(i.accent)
        .color(i.ink)
        .w(240.0)
        .h(30.0)
        .px(10.0)
        .py(6.0)
        .fill(i.subtle)
        .border(1.0, i.border)
        .focus_border(i.accent)
        .on_edit(edit_detail_name)
        .on_submit(move |s: &mut AppState, _: &mut Tx| save_display_name(s, &name_save_id));

    let name_btn_id = id.clone();
    let name_changed = a.display_name.as_deref().unwrap_or(a.label()) != st.detail_name.text.trim();
    let name_ctrl = row()
        .gap(6.0)
        .center_y()
        .child(if name_changed {
            button(i, "detail-name-save", "Save", None, Tone::Ink, Size::Sm)
                .on_press(move |s: &mut AppState| save_display_name(s, &name_btn_id))
        } else {
            el()
        })
        .child(name_input);

    let mut swatches = row().gap(4.0).center_y().child(text(hue_name(a.color)).font(mono(size::XS)).color(i.emphasis).mr(6.0));
    for h in 0..8u8 {
        let hid = id.clone();
        let on = a.color == h;
        swatches = swatches.child(
            row()
                .key(format!("detail-hue-{h}"))
                .role("button")
                .label(HUE_NAMES[h as usize])
                .help(format!("Account colour: {}", HUE_NAMES[h as usize]))
                .focusable(true)
                .size(24.0, 24.0)
                .radius(12.0)
                .center()
                .fill(if on { i.hover } else { Color::TRANSPARENT })
                .hover_fill(i.hover)
                .border(1.0, if on { i.ink } else { Color::TRANSPARENT })
                .press_scale(0.92)
                .on_press(move |s: &mut AppState| {
                    let mut updated = None;
                    if let Some(acct) = s.accounts.iter_mut().find(|x| x.id == hid) {
                        acct.color = h;
                        updated = Some(acct.clone());
                    }
                    if let Some(acct) = updated
                        && !s.sample
                    {
                        crate::worker::update_account(acct);
                    }
                })
                .child(el().size(10.0, 10.0).radius(5.0).fill(account_hue(h))),
        );
    }

    let mut alias_table = col().w_full().border_sides([1.0, 0.0, 1.0, 0.0], i.border);
    for (idx, (addr, dname, is_primary)) in alias_rows.iter().enumerate() {
        let rm_id = id.clone();
        let rm_addr = addr.clone();
        let mut r = row()
            .key(format!("alias-row-{idx}"))
            .w_full()
            .h(30.0)
            .px(12.0)
            .gap(12.0)
            .center_y()
            .fill(i.subtle)
            .hover_fill(i.hover)
            .child(account_dot(a.color, 6.0))
            .child(text(addr.clone()).font(mono(size::SM)).color(if *is_primary { i.ink } else { i.emphasis }).w(210.0).truncate())
            .child(text(dname.clone()).font(sans(size::SM, 400.0)).color(i.muted).grow(1.0).truncate())
            .child(row().w(72.0).child(chip(i, if *is_primary { "Primary" } else { "Alias" }, None, false, false)))
            .child(row().w(104.0).gap(8.0).justify_end().center_y().child(if *is_primary {
                crate::ui::tooltip::auth_pass(text("SPF · DKIM").font(mono(size::XS)).color(i.success))
            } else {
                row().gap(6.0).center_y().child(text("Verified").font(mono(size::XS)).color(i.muted)).child(
                    row()
                        .key(format!("alias-del-{idx}"))
                        .role("button")
                        .label(format!("Remove alias {addr}"))
                        .help(format!("Remove alias {addr}"))
                        .focusable(true)
                        .size(18.0, 18.0)
                        .center()
                        .hover_fill(i.hover)
                        .on_press(move |s: &mut AppState| remove_alias(s, &rm_id, &rm_addr))
                        .child(icon(&icons::CLOSE, 11.0).color(i.icon)),
                )
            }));
        if idx > 0 {
            r = r.border_sides([1.0, 0.0, 0.0, 0.0], i.border);
        }
        alias_table = alias_table.child(r);
    }

    let add_id = id.clone();
    let alias_block = {
        let mut b = col()
            .w_full()
            .py(7.0)
            .gap(6.0)
            .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
            .child(
                row()
                    .w_full()
                    .gap(20.0)
                    .justify_between()
                    .center_y()
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(2.0)
                            .child(text("Send-as addresses").font(sans(size::MD, 500.0)).color(i.emphasis).truncate())
                            .child(
                                text("Addresses available in the From picker when composing or replying from this mailbox.")
                                    .font(sans(size::SM, 400.0))
                                    .color(i.muted)
                                    .wrap(),
                            ),
                    )
                    .child(button(i, "detail-add-alias", "Add alias", None, Tone::Ghost, Size::Sm).on_press(|s: &mut AppState| {
                        if let Some(st) = &mut s.settings {
                            st.detail_adding_alias = !st.detail_adding_alias;
                            st.detail_alias_error = None;
                        }
                    })),
            )
            .child(alias_table);
        if st.detail_adding_alias {
            let enter_id = add_id.clone();
            let mut form = col()
                .key("alias-form")
                .w_full()
                .padding(12.0)
                .gap(8.0)
                .fill(i.bg)
                .border(1.0, i.border_strong)
                .border_sides([1.0, 1.0, 1.0, 2.0], i.accent)
                .on_key(move |s: &mut AppState, ev: &KeyEvent, _: &mut Tx| {
                    if ev.key == Key::Enter {
                        add_alias(s, &enter_id);
                        return true;
                    }
                    false
                })
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .center_y()
                        .child(
                            text_input(&st.detail_alias_email, mono(size::XS))
                                .single_line()
                                .key("alias-email-input")
                                .label("Alias email")
                                .placeholder("invoices@northwind.example", i.icon)
                                .caret_color(i.accent)
                                .color(i.ink)
                                .w(240.0)
                                .h(28.0)
                                .px(8.0)
                                .py(5.0)
                                .fill(i.subtle)
                                .border(1.0, i.border)
                                .focus_border(i.accent)
                                .on_edit(edit_alias_email),
                        )
                        .child(
                            text_input(&st.detail_alias_name, sans(size::XS, 400.0))
                                .single_line()
                                .key("alias-name-input")
                                .label("Alias display name")
                                .placeholder("Display name (optional)", i.icon)
                                .caret_color(i.accent)
                                .color(i.ink)
                                .grow(1.0)
                                .min_w(0.0)
                                .h(28.0)
                                .px(8.0)
                                .py(5.0)
                                .fill(i.subtle)
                                .border(1.0, i.border)
                                .focus_border(i.accent)
                                .on_edit(edit_alias_name),
                        )
                        .child(button(i, "alias-cancel", "Cancel", None, Tone::Quiet, Size::Sm).on_press(|s: &mut AppState| {
                            if let Some(st) = &mut s.settings {
                                st.detail_adding_alias = false;
                            }
                        }))
                        .child(
                            button(i, "alias-save", "Add", None, Tone::Ink, Size::Sm)
                                .on_press(move |s: &mut AppState| add_alias(s, &add_id)),
                        ),
                );
            if let Some(err) = &st.detail_alias_error {
                form = form.child(text(err.clone()).font(sans(size::XS, 400.0)).color(i.danger));
            }
            b = b.child(form);
        }
        b
    };

    let identity_sec = col()
        .w_full()
        .child(sec_head_sm(
            i,
            "Identity & aliases",
            &format!("{} verified send-as address{}", alias_rows.len(), if alias_rows.len() == 1 { "" } else { "es" }),
        ))
        .child(set_row_compact(i, "Display name", &format!("Shown to recipients alongside {} in outgoing mail.", a.email), name_ctrl))
        .child(set_row_compact(i, "Identity colour", "Used as an 8px dot and 2px left rule to identify this mailbox.", swatches))
        .child(alias_block);

    // Composing & reply behaviour section
    let current_sig = ap
        .default_signature
        .clone()
        .or_else(|| s.prefs.signatures.iter().find(|sg| sg.account_email.eq_ignore_ascii_case(&a.email)).map(|sg| sg.name.clone()))
        .unwrap_or_else(|| "None".into());

    let sig_menu = if st.detail_menu == Some(DetailMenu::Signature) {
        let mut opts: Vec<DropdownItem> = Vec::new();
        let k_none = acct_key.clone();
        opts.push((
            "sig-opt-none".into(),
            "None".into(),
            current_sig == "None",
            Box::new(move |s: &mut AppState| {
                s.prefs.account_prefs_mut(&k_none).default_signature = None;
                if let Some(st) = &mut s.settings {
                    st.detail_menu = None;
                }
                if !s.sample {
                    crate::worker::save_setting(setting_keys::ACCOUNT_PREFS, s.prefs.account_prefs.clone());
                }
            }),
        ));
        for (n, sg) in s.prefs.signatures.iter().enumerate() {
            let k = acct_key.clone();
            let nm = sg.name.clone();
            let active = current_sig == sg.name;
            opts.push((
                format!("sig-opt-{n}"),
                sg.name.clone(),
                active,
                Box::new(move |s: &mut AppState| {
                    s.prefs.account_prefs_mut(&k).default_signature = Some(nm.clone());
                    if let Some(st) = &mut s.settings {
                        st.detail_menu = None;
                    }
                    if !s.sample {
                        crate::worker::save_setting(setting_keys::ACCOUNT_PREFS, s.prefs.account_prefs.clone());
                    }
                }),
            ));
        }
        dropdown_list(i, "detail-sig-menu", opts)
    } else {
        el()
    };

    let reply_menu = if st.detail_menu == Some(DetailMenu::ReplyRule) {
        let mut opts: Vec<DropdownItem> = Vec::new();
        for (n, rr) in ReplyRule::ALL.into_iter().enumerate() {
            let k = acct_key.clone();
            opts.push((
                format!("rr-opt-{n}"),
                rr.label().into(),
                ap.reply_rule == rr,
                Box::new(move |s: &mut AppState| {
                    s.prefs.account_prefs_mut(&k).reply_rule = rr;
                    if let Some(st) = &mut s.settings {
                        st.detail_menu = None;
                    }
                    if !s.sample {
                        crate::worker::save_setting(setting_keys::ACCOUNT_PREFS, s.prefs.account_prefs.clone());
                    }
                }),
            ));
        }
        dropdown_list(i, "detail-rr-menu", opts)
    } else {
        el()
    };

    let compose_sec = col()
        .w_full()
        .child(sec_head_sm(i, "Composing & reply behaviour", "Per-account defaults"))
        .child(set_row_compact(
            i,
            "Default signature",
            &format!("Inserted below replies sent from {}.", a.email),
            col()
                .items_end()
                .child(select_btn(i, "detail-sig-sel", &current_sig, Some(240.0), false).on_press(|s: &mut AppState| {
                    if let Some(st) = &mut s.settings {
                        st.detail_menu = if st.detail_menu == Some(DetailMenu::Signature) { None } else { Some(DetailMenu::Signature) };
                    }
                }))
                .child(sig_menu),
        ))
        .child(set_row_compact(
            i,
            "Reply from rule",
            "Automatically match the receiving alias instead of falling back to primary.",
            col()
                .items_end()
                .child(select_btn(i, "detail-rr-sel", ap.reply_rule.label(), Some(240.0), false).on_press(|s: &mut AppState| {
                    if let Some(st) = &mut s.settings {
                        st.detail_menu = if st.detail_menu == Some(DetailMenu::ReplyRule) { None } else { Some(DetailMenu::ReplyRule) };
                    }
                }))
                .child(reply_menu),
        ));

    // Connection, sync & alerts section
    let cells = connection_cells(a, provider_choice, has_error);
    let mut conn_grid = row().w_full().border_sides([0.0, 0.0, 1.0, 0.0], i.border);
    for (idx, (lbl, val, is_ok)) in cells.into_iter().enumerate() {
        let mut cell = col()
            .grow(1.0)
            .min_w(0.0)
            .py(8.0)
            .pl(if idx == 0 { 0.0 } else { 12.0 })
            .pr(if idx == 3 { 0.0 } else { 12.0 })
            .gap(2.0)
            .child(label(lbl, i.muted))
            .child(text(val).font(mono(size::XS)).color(if is_ok { i.success } else { i.emphasis }).truncate());
        if idx < 3 {
            cell = cell.border_sides([0.0, 1.0, 0.0, 0.0], i.border);
        }
        conn_grid = conn_grid.child(cell);
    }

    let sync_win_menu = if st.detail_menu == Some(DetailMenu::SyncWindow) {
        let mut opts: Vec<DropdownItem> = Vec::new();
        for (n, sw) in SyncWindow::ALL.into_iter().enumerate() {
            let k = acct_key.clone();
            opts.push((
                format!("sw-opt-{n}"),
                sw.label().into(),
                ap.sync_window == sw,
                Box::new(move |s: &mut AppState| {
                    s.prefs.account_prefs_mut(&k).sync_window = sw;
                    if let Some(st) = &mut s.settings {
                        st.detail_menu = None;
                    }
                    if !s.sample {
                        crate::worker::save_setting(setting_keys::ACCOUNT_PREFS, s.prefs.account_prefs.clone());
                    }
                }),
            ));
        }
        dropdown_list(i, "detail-sw-menu", opts)
    } else {
        el()
    };

    let notify_key = acct_key.clone();
    let conn_meta = match a.provider {
        pm_core::ProviderKind::Graph => "OAuth 2.0 · TLS 1.3",
        pm_core::ProviderKind::Resend => "API · TLS 1.3",
        _ => "IMAP / SMTP · TLS 1.3",
    };
    let conn_sec = col()
        .w_full()
        .child(sec_head_sm(i, "Connection, sync & alerts", conn_meta))
        .child(conn_grid)
        .child(set_row_compact(
            i,
            "Sync window",
            "Messages older than this window remain searchable remotely via your provider.",
            col()
                .items_end()
                .child(select_btn(i, "detail-sw-sel", ap.sync_window.label(), Some(240.0), false).on_press(|s: &mut AppState| {
                    if let Some(st) = &mut s.settings {
                        st.detail_menu = if st.detail_menu == Some(DetailMenu::SyncWindow) { None } else { Some(DetailMenu::SyncWindow) };
                    }
                }))
                .child(sync_win_menu),
        ))
        .child(set_row_compact(
            i,
            "Notifications for this account",
            &format!("Deliver desktop banners and dock badge counts for new {} mail.", a.label()),
            toggle(i, "detail-notify-toggle", "Notifications for this account", ap.notifications).on_press(move |s: &mut AppState| {
                let p = s.prefs.account_prefs_mut(&notify_key);
                p.notifications = !p.notifications;
                if !s.sample {
                    crate::worker::save_setting(setting_keys::ACCOUNT_PREFS, s.prefs.account_prefs.clone());
                }
            }),
        ));

    // Danger zone -> Remove account
    let remove_id = id.clone();
    let danger_sec = col().w_full().child(sec_head_sm(i, "Danger zone", "Local data only")).child(set_row_styled(
        i,
        "Remove account",
        &format!(
            "Disconnect {} and clear its {} local cache. Messages stay on {}.",
            a.email,
            format_bytes(stats.local_bytes),
            provider_name
        ),
        button(i, "detail-remove-account", "Remove account", None, Tone::Danger, Size::Sm).on_press(move |s: &mut AppState| {
            if let Some(st) = &mut s.settings {
                st.confirm_remove_account = Some(remove_id.clone());
                st.confirm_remove_revoke_google = false;
            }
        }),
        8.0,
        i.danger,
        false,
    ));

    col().w_full().child(header).child(identity_sec).child(compose_sec).child(conn_sec).child(danger_sec)
}
