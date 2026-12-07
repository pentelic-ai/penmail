//! Settings > Accounts (`settings-01-accounts` and `settings-09-accounts-light`):
//! connected mailboxes list with drag-to-reorder, identity colour swatch picker,
//! reconnect action for auth errors, Sync all, Add account row, and Background sync toggle.

use rune::{Color, Drag, El, Phase as DragPhase, Tx, col, el, icon, row, text};

use crate::icons;
use crate::settings::{HUE_NAMES, format_count, hue_name, setting_keys};
use crate::state::AppState;
use crate::theme::{Ink, account_hue, mono, sans, size};
use crate::ui::parts::{ProviderBadgeSize, Size, Tone, account_dot, button, kbd, provider_badge, toggle};

use super::{open_account_detail, page_header, sec_head, set_row_dense};

const ROW_H: f32 = 62.0;

fn set_account_hue(s: &mut AppState, id: &pm_core::AccountId, hue: u8) {
    let mut updated = None;
    if let Some(a) = s.accounts.iter_mut().find(|a| &a.id == id) {
        a.color = hue;
        updated = Some(a.clone());
    }
    if let Some(st) = &mut s.settings {
        st.hue_picker_for = None;
    }
    if let Some(acct) = updated {
        if s.sample {
            for it in &mut s.items {
                if &it.meta.account == id {
                    it.account_color = hue;
                }
            }
            for it in &mut s.sample_items {
                if &it.meta.account == id {
                    it.account_color = hue;
                }
            }
            s.notice = Some((format!("{} colour set to {}", acct.email, hue_name(hue)), false));
        } else {
            crate::worker::update_account(acct);
        }
    }
}

fn reconnect_account(s: &mut AppState, id: &pm_core::AccountId) {
    if s.sample {
        s.sync_errors.retain(|(a, _)| a != id);
        if let Some(a) = s.account(id) {
            s.notice = Some((format!("Reconnected {}", a.email), false));
        }
        return;
    }
    let Some(a) = s.account(id).cloned() else { return };
    s.open_add_account();
    s.add.choice = s.provider_choice(&a);
    s.add.form = true;
    s.add.email = rune::TextEdit::new(a.email);
    s.add.prefill_servers();
}

pub(super) fn accounts(s: &AppState, i: &Ink) -> El {
    let Some(st) = &s.settings else { return el() };
    let total_msgs: u64 = s.accounts.iter().map(|a| st.loaded.account_stats.get(&a.id).map(|x| x.messages).unwrap_or(0)).sum();
    let err_count = s.sync_errors.len();
    let ok_count = s.accounts.len().saturating_sub(err_count);
    let meta = if err_count > 0 {
        format!("{ok_count} synced · {err_count} needs attention · {} messages", format_count(total_msgs))
    } else {
        format!("{ok_count} synced · {} messages", format_count(total_msgs))
    };

    let mut list = col().w_full().child(sec_head(i, "Connected mailboxes", &meta));
    if s.accounts.is_empty() {
        list = list.child(
            col()
                .w_full()
                .py(36.0)
                .items_center()
                .gap(8.0)
                .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                .child(text("No mailboxes connected").font(mono(size::MD)).color(i.ink))
                .child(
                    text("Add a Microsoft 365, iCloud Mail, Fastmail, Resend Inboxes, Proton, Yahoo, Zoho, or custom IMAP account below.")
                        .font(sans(size::SM, 400.0))
                        .color(i.muted),
                ),
        );
    }

    for a in &s.accounts {
        let id = a.id.clone();
        let is_shared = a.is_shared();
        let shared_warn = s.sys.shared_warnings.iter().find(|w| w.account == a.id && !w.dismissed);
        let warning = s.sync_errors.iter().any(|(eid, _)| eid == &a.id) || shared_warn.is_some();
        let syncing = s.sync_visible_for(&a.id);
        let msgs = st.loaded.account_stats.get(&a.id).map(|x| x.messages).unwrap_or(0);
        let dragging = st.dragging_account.as_ref().is_some_and(|(did, _)| did == &a.id);
        let picker_open = st.hue_picker_for.as_ref() == Some(&a.id);

        let row_bg = if dragging {
            i.accent_soft
        } else if warning {
            i.warning.alpha(0.05)
        } else {
            Color::TRANSPARENT
        };
        let row_hover = if warning { i.warning.alpha(0.09) } else { i.hover };
        let left_rule = if dragging {
            i.accent
        } else if warning {
            i.warning
        } else {
            Color::TRANSPARENT
        };

        let drag_id = id.clone();
        let grip = if is_shared {
            row().w(16.0).h(32.0).center().child(el().w(1.0).h(20.0).fill(i.border_strong))
        } else {
            row()
                .key(format!("acct-grip-{}", a.id))
                .role("button")
                .label(format!("Reorder {}", a.email))
                .help("Drag to reorder mailbox")
                .w(16.0)
                .h(32.0)
                .center()
                .on_drag(move |s: &mut AppState, drag: &mut Drag, _: &mut Tx| match drag.phase {
                    DragPhase::Down => {
                        drag.data = 0.0;
                        if let Some(st) = &mut s.settings {
                            st.dragging_account = Some((drag_id.clone(), 0.0));
                        }
                    }
                    DragPhase::Move => {
                        let delta = drag.dy - drag.data;
                        let step = (delta / ROW_H).trunc() as isize;
                        if step != 0
                            && let Some(cur) = s.accounts.iter().position(|x| x.id == drag_id)
                        {
                            let target = (cur as isize + step).clamp(0, s.accounts.len().saturating_sub(1) as isize) as usize;
                            if target != cur {
                                s.reorder_account(cur, target);
                                drag.data += step as f32 * ROW_H;
                            }
                        }
                        if let Some(st) = &mut s.settings {
                            st.dragging_account = Some((drag_id.clone(), drag.dy - drag.data));
                        }
                    }
                    DragPhase::Up => {
                        if let Some(st) = &mut s.settings {
                            st.dragging_account = None;
                        }
                    }
                })
                .child(icon(&icons::GRIP_VERTICAL, 14.0).color(if dragging { i.accent } else { i.icon }))
        };

        let swatch_id = id.clone();
        let swatch = row()
            .key(format!("acct-swatch-{}", a.id))
            .role("button")
            .label(format!("Change colour for {}", a.email))
            .help(format!("Change colour for {}", a.email))
            .focusable(true)
            .size(22.0, 22.0)
            .radius(11.0)
            .center()
            .fill(if picker_open { i.hover } else { Color::TRANSPARENT })
            .hover_fill(i.hover)
            .border(1.0, if picker_open { i.ink } else { i.border })
            .press_scale(0.94)
            .on_press(move |s: &mut AppState| {
                if let Some(st) = &mut s.settings {
                    st.hue_picker_for = if st.hue_picker_for.as_ref() == Some(&swatch_id) { None } else { Some(swatch_id.clone()) };
                }
            })
            .child(account_dot(a.color, 8.0));

        let lead = row().w(64.0).gap(10.0).center_y().child(swatch).child(provider_badge(i, s.provider_choice(a), ProviderBadgeSize::Md));

        let display_name = a.display_name.as_deref().unwrap_or("");
        let mut top_id =
            row().w_full().gap(8.0).center_y().min_w(0.0).child(text(a.email.clone()).font(mono(size::SM)).color(i.ink).truncate());
        if !display_name.is_empty() && display_name != a.email {
            top_id = top_id.child(text(display_name).font(sans(size::SM, 400.0)).color(i.muted).truncate());
        }

        let subtitle = if is_shared {
            if let Some(parent) = a.auth_account(&s.accounts) {
                format!("Microsoft 365 · Shared via {}", parent.email)
            } else {
                crate::provider::protocol_label(a, s.account_provider_choice(a), true)
            }
        } else {
            crate::provider::protocol_label(a, s.account_provider_choice(a), false)
        };
        let ident_col =
            col().grow(1.0).min_w(0.0).gap(2.0).child(top_id).child(text(subtitle).font(mono(size::XS)).color(i.muted).truncate());

        let unreachable = s.sys.unreachable_for(&a.id);
        let (sdot, stext, scolor) = if let Some(w) = shared_warn {
            match w.kind {
                crate::shared::SharedWarningKind::NoAccess => (i.warning, "No access (ask admin)".to_owned(), i.warning),
                crate::shared::SharedWarningKind::NotFound => (i.danger, "Mailbox not found".to_owned(), i.danger),
                crate::shared::SharedWarningKind::Consent { admin: true } => (i.warning, "Needs admin consent".to_owned(), i.warning),
                crate::shared::SharedWarningKind::Consent { admin: false } => (i.warning, "Allow shared access".to_owned(), i.warning),
            }
        } else if warning {
            (i.warning, "Re-authentication required".to_owned(), i.warning)
        } else if let Some(u) = unreachable {
            (i.warning, format!("Can't reach {}", u.host), i.warning)
        } else if syncing {
            (i.accent, "Syncing…".to_owned(), i.accent)
        } else {
            (i.success, format!("Synced · {} messages", format_count(msgs)), i.muted)
        };
        let mut status_col = row()
            .grow(1.0)
            .min_w(0.0)
            .max_w(232.0)
            .gap(8.0)
            .center_y()
            .child(el().size(6.0, 6.0).shrink_by(0.0).radius(3.0).fill(sdot))
            .child(text(stext).font(mono(size::XS)).color(scolor).grow(1.0).min_w(0.0).truncate());
        if let Some(u) = unreachable {
            status_col = status_col.help(u.tooltip(s.now_secs()));
        }

        let detail_id = id.clone();
        let reconn_id = id.clone();
        let action_col = row().w(96.0).justify_end().center_y().child(if warning && !is_shared {
            button(i, &format!("acct-reconnect-{}", a.id), "Reconnect", None, Tone::Ink, Size::Sm)
                .on_press(move |s: &mut AppState| reconnect_account(s, &reconn_id))
        } else {
            row()
                .key(format!("acct-details-{}", a.id))
                .role("button")
                .label(format!("Details for {}", a.email))
                .focusable(true)
                .gap(4.0)
                .center_y()
                .on_press(move |s: &mut AppState| open_account_detail(s, detail_id.clone()))
                .child(text("Details").font(mono(size::XS)).color(i.muted))
                .child(icon(&icons::CHEVRON_RIGHT, 14.0).color(i.muted))
        });

        let open_id = id.clone();
        let acct_row = row()
            .key(format!("acct-row-{}", a.id))
            .frame_motion(rune::Anim::INSTANT)
            .w_full()
            .h(ROW_H)
            .pl(if is_shared { 28.0 } else { 8.0 })
            .pr(12.0)
            .gap(12.0)
            .center_y()
            .fill(row_bg)
            .hover_fill(row_hover)
            .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
            .child(el().pin(Some(0.0), Some(0.0), None, Some(0.0)).w(2.0).fill(left_rule))
            .child(grip)
            .child(lead)
            .child(
                row()
                    .key(format!("acct-open-{}", a.id))
                    .grow(1.0)
                    .min_w(0.0)
                    .h_full()
                    .gap(12.0)
                    .center_y()
                    .on_press(move |s: &mut AppState| open_account_detail(s, open_id.clone()))
                    .child(ident_col)
                    .child(status_col),
            )
            .child(action_col);

        list = list.child(acct_row);

        if picker_open {
            let mut swatches = row().gap(6.0).center_y();
            for h in 0..8u8 {
                let hid = id.clone();
                let selected = a.color == h;
                swatches = swatches.child(
                    row()
                        .key(format!("acct-pick-{}-{h}", a.id))
                        .role("button")
                        .label(HUE_NAMES[h as usize])
                        .help(format!("Account colour: {}", HUE_NAMES[h as usize]))
                        .focusable(true)
                        .size(24.0, 24.0)
                        .radius(12.0)
                        .center()
                        .fill(if selected { i.hover } else { Color::TRANSPARENT })
                        .hover_fill(i.hover)
                        .border(1.0, if selected { i.ink } else { Color::TRANSPARENT })
                        .on_press(move |s: &mut AppState| set_account_hue(s, &hid, h))
                        .child(el().size(10.0, 10.0).radius(5.0).fill(account_hue(h))),
                );
            }
            list = list.child(
                row()
                    .key(format!("acct-hue-bar-{}", a.id))
                    .w_full()
                    .h(40.0)
                    .pl(36.0)
                    .pr(12.0)
                    .gap(12.0)
                    .center_y()
                    .fill(i.subtle)
                    .border_sides([0.0, 0.0, 1.0, 2.0], i.accent)
                    .child(text(format!("Colour · {}", hue_name(a.color))).font(mono(size::XS)).color(i.emphasis).w(120.0))
                    .child(swatches)
                    .child(el().grow(1.0))
                    .child(button(i, "hue-done", "Done", None, Tone::Quiet, Size::Sm).on_press(|s: &mut AppState| {
                        if let Some(st) = &mut s.settings {
                            st.hue_picker_for = None;
                        }
                    })),
            );
        }
    }

    // Add account row
    let add_row = row()
        .key("settings-add-account")
        .role("button")
        .label("Add account")
        .focusable(true)
        .w_full()
        .h(50.0)
        .pl(8.0)
        .pr(12.0)
        .gap(12.0)
        .center_y()
        .hover_fill(i.hover)
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .on_press(AppState::open_add_account)
        .child(el().w(16.0))
        .child(
            row()
                .w(64.0)
                .pl(32.0)
                .center_y()
                .child(row().size(32.0, 32.0).center().fill(i.subtle).border(1.0, i.border).child(icon(&icons::PLUS, 15.0).color(i.muted))),
        )
        .child(
            row().grow(1.0).min_w(0.0).gap(10.0).center_y().child(text("Add account").font(sans(size::SM, 500.0)).color(i.emphasis)).child(
                text("Microsoft 365 · iCloud Mail · Fastmail · Resend Inboxes · IMAP/SMTP").font(mono(size::XS)).color(i.muted).truncate(),
            ),
        )
        .child(kbd(i, "⌘N"));
    list = list.child(add_row);

    let bg_on = s.prefs.privacy.background_sync;
    let bg_sec =
        col().w_full().child(sec_head(i, "Background sync", if bg_on { "Menu bar helper active" } else { "Paused" })).child(set_row_dense(
            i,
            "Keep local index synced in background",
            "Fetch new mail via IDLE push and refresh Resend webhooks every 60 seconds.",
            toggle(i, "bg-sync-toggle", "Keep local index synced in background", bg_on).on_press(|s: &mut AppState| {
                s.prefs.privacy.background_sync = !s.prefs.privacy.background_sync;
                if !s.sample {
                    let on = s.prefs.privacy.background_sync;
                    crate::worker::set_pref(crate::account::keys::BACKGROUND_SYNC, if on { "true" } else { "false" });
                    crate::worker::save_setting(setting_keys::PRIVACY, s.prefs.privacy.clone());
                }
            }),
        ));

    col()
        .w_full()
        .gap(6.0)
        .child(page_header(
            i,
            "",
            "Accounts",
            "Drag to reorder mailboxes in the sidebar. Click any colour swatch to change its identity hue.",
            button(i, "accounts-sync-all", "Sync all", None, Tone::Ghost, Size::Sm).on_press(|s: &mut AppState| {
                if s.sample {
                    s.notice = Some(("Synced all connected mailboxes".into(), false));
                } else {
                    s.sync_all_accounts();
                }
            }),
        ))
        .child(list)
        .child(bg_sec)
}
