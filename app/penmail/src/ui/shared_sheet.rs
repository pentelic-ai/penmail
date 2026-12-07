//! "Add shared mailbox" modal sheet (DESIGN.md §4.2): paste one or more addresses, verify each
//! against Microsoft Graph (200 Opens, 403 No access, 404 No mailbox, Already added, Invalid),
//! show plan-limit count when on Free, and add only the verified mailboxes.

use rune::{El, Key, KeyEvent, TextEdit, Tx, col, el, icon, row, text, text_input};

use crate::icons;
use crate::settings::format_count;
use crate::shared::{ProbeRow, ProbeStatus, parse_address_list, plan_batch};
use crate::state::AppState;
use crate::theme::{Ink, mono, sans, size};
use crate::ui::limit_sheet::plan_badge;
use crate::ui::parts::{Size, Spin, Tone, button, button_loading, label, spinner};

fn edit_sheet_input(s: &mut AppState) -> &mut TextEdit {
    let AppState { shared, search, .. } = s;
    match shared.sheet.as_mut() {
        Some(sh) => &mut sh.input,
        None => search,
    }
}

fn close(s: &mut AppState) {
    s.close_shared_sheet();
}

fn submit_add(s: &mut AppState) {
    let Some(sh) = s.shared.sheet.as_ref() else { return };
    if sh.adding {
        return;
    }
    let verified = sh.verified_addresses();
    if verified.is_empty() {
        s.probe_shared_sheet_input();
        return;
    }
    let parent_id = sh.parent_id.clone();
    s.add_shared_mailboxes(&parent_id, verified.into_iter().map(|e| (e, None)).collect());
}

fn keys(s: &mut AppState, ev: &KeyEvent, _: &mut Tx) -> bool {
    if ev.key == Key::Escape {
        close(s);
        return true;
    }
    if ev.key == Key::Enter && ev.mods.cmd {
        submit_add(s);
        return true;
    }
    false
}

fn probe_row(i: &Ink, idx: usize, r: &ProbeRow) -> El {
    let (badge, status_text, status_color, addr_color) = match &r.status {
        ProbeStatus::Checking => {
            (spinner(&format!("shared-probe-spin-{idx}"), Spin::Sm, i.accent), "Checking...".to_owned(), i.muted, i.ink)
        }
        ProbeStatus::Opens { total, .. } => {
            (icon(&icons::CHECK, 14.0).color(i.success), format!("Opens · {} messages", format_count(u64::from(*total))), i.muted, i.ink)
        }
        ProbeStatus::NoAccess => (
            icon(&icons::ALERT_TRIANGLE, 14.0).color(i.warning),
            "No access: ask your admin for Full Access".to_owned(),
            i.warning,
            i.emphasis,
        ),
        ProbeStatus::NotFound { domain } => {
            (icon(&icons::ALERT, 14.0).color(i.danger), format!("No mailbox with that address in {domain}"), i.danger, i.emphasis)
        }
        ProbeStatus::AlreadyAdded { via } => (
            icon(&icons::CHECK, 14.0).color(i.muted),
            if via.is_empty() { "Already in Penmail".to_owned() } else { format!("Already in Penmail via {via}") },
            i.muted,
            i.muted,
        ),
        ProbeStatus::Invalid => (icon(&icons::ALERT, 14.0).color(i.danger), "Enter a valid email address".to_owned(), i.danger, i.emphasis),
        ProbeStatus::Failed(msg) => (icon(&icons::ALERT, 14.0).color(i.danger), msg.clone(), i.danger, i.emphasis),
    };
    row()
        .key(format!("shared-probe-{idx}"))
        .w_full()
        .py(8.0)
        .px(10.0)
        .gap(10.0)
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(row().size(16.0, 16.0).center().shrink_by(0.0).child(badge))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(text(r.email.clone()).font(mono(size::XS)).color(addr_color).truncate())
                .child(text(status_text).font(sans(size::XS, 400.0)).color(status_color).wrap()),
        )
}

pub fn sheet(s: &AppState, i: &Ink) -> [El; 2] {
    let Some(sh) = s.shared.sheet.as_ref() else { return [el(), el()] };
    let parsed = parse_address_list(&sh.input.text);
    let verified = sh.verified_addresses();
    let verified_count = verified.len();
    let limit = s.me.as_ref().and_then(|m| m.plan_limits.mailboxes);
    let used = s.accounts.len() as u32;
    let batch = plan_batch(used, limit, verified_count);

    let mut eyebrow_row = row().w_full().justify_between().center_y().child(label("Shared mailboxes", i.muted));
    if limit.is_some() {
        eyebrow_row = eyebrow_row.child(plan_badge(i, "Free"));
    }

    let input_box = col().w_full().mt(16.0).fill(i.bg).border(1.0, i.border).child(
        text_input(&sh.input, mono(size::SM).lh(20.0))
            .key("shared-sheet-input")
            .label("Shared mailbox addresses")
            .placeholder("support@fernhill.example\nbilling@fernhill.example", i.muted)
            .caret_color(i.accent)
            .color(i.ink)
            .w_full()
            .min_h(84.0)
            .max_h(132.0)
            .px(12.0)
            .py(10.0)
            .on_edit(edit_sheet_input),
    );

    let check_btn = if sh.busy {
        button_loading(i, "shared-sheet-check", "Checking", Tone::Ghost, Size::Sm)
    } else {
        button(i, "shared-sheet-check", "Check addresses", None, Tone::Ghost, Size::Sm).on_press(AppState::probe_shared_sheet_input)
    };
    let parsed_hint = if parsed.is_empty() {
        "Paste one or more addresses".to_owned()
    } else if parsed.len() == 1 {
        "1 address entered".to_owned()
    } else {
        format!("{} addresses entered", parsed.len())
    };
    let check_bar =
        row().w_full().mt(10.0).justify_between().center_y().child(text(parsed_hint).font(mono(size::XS)).color(i.muted)).child(check_btn);

    let mut body = col()
        .px(28.0)
        .pt(26.0)
        .child(eyebrow_row)
        .child(text("Add shared mailboxes").font(mono(size::XXL).tracking(-0.48).lh(30.0)).color(i.ink).mt(12.0))
        .child(
            text(format!("Opened with {}'s sign-in. Paste one address per line, or comma separated.", sh.parent_email))
                .font(sans(size::SM, 400.0).lh(20.0))
                .color(i.muted)
                .wrap()
                .mt(6.0),
        )
        .child(input_box)
        .child(check_bar);

    if let Some(err) = &sh.error {
        body = body.child(
            row()
                .w_full()
                .mt(12.0)
                .px(12.0)
                .py(8.0)
                .gap(8.0)
                .center_y()
                .fill(crate::theme::srgb_mix(i.surface, i.danger, 0.06))
                .border(1.0, i.border)
                .border_sides([1.0, 1.0, 1.0, 2.0], i.danger)
                .child(icon(&icons::ALERT, 14.0).color(i.danger))
                .child(text(err.clone()).font(sans(size::XS, 400.0)).color(i.danger).wrap().grow(1.0)),
        );
    }

    if !sh.rows.is_empty() {
        let mut list =
            col().w_full().fill(i.bg).border(1.0, i.border).mt(14.0).max_h(216.0).scroll(rune::ScrollSpec { stick_bottom: false });
        for (idx, r) in sh.rows.iter().enumerate() {
            list = list.child(probe_row(i, idx, r));
        }
        body = body.child(list);
    }

    if let Some(lim) = limit {
        let plan_note = if verified_count == 0 {
            format!("Shared mailboxes count toward your plan. You have {used} of {lim} mailboxes on Free.")
        } else if batch.overflow == 0 {
            format!("Adds {verified_count}. You will have {} of {lim} mailboxes on Free.", used + verified_count as u32)
        } else if batch.fits > 0 {
            format!("You have {used} of {lim} mailboxes on Free. Adding {} fits now; {} more requires Plus.", batch.fits, batch.overflow)
        } else {
            format!("You have {used} of {lim} mailboxes on Free. Move to Plus to add shared mailboxes.")
        };
        body = body.child(text(plan_note).font(sans(size::XS, 400.0).lh(18.0)).color(i.muted).wrap().mt(12.0));
    }

    let add_label = if verified_count == 0 {
        "Add".to_owned()
    } else if verified_count == 1 {
        "Add 1 mailbox".to_owned()
    } else {
        format!("Add {verified_count} mailboxes")
    };
    let add_btn = if sh.adding {
        button_loading(i, "shared-sheet-add", "Adding", Tone::Ink, Size::Md)
    } else if verified_count == 0 || sh.busy {
        crate::ui::parts::disabled(button(i, "shared-sheet-add", &add_label, None, Tone::Ink, Size::Md))
    } else {
        button(i, "shared-sheet-add", &add_label, Some("⌘↩"), Tone::Ink, Size::Md).default_button().on_press(submit_add)
    };

    let footer = row()
        .mt(20.0)
        .w_full()
        .px(28.0)
        .py(14.0)
        .justify_between()
        .center_y()
        .fill(i.bg)
        .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
        .child(
            text(if verified_count > 0 {
                format!("{verified_count} of {} verified", sh.rows.len())
            } else {
                "Verified directly with Microsoft 365".to_owned()
            })
            .font(mono(size::XS))
            .color(i.muted),
        )
        .child(
            row()
                .gap(8.0)
                .center_y()
                .child(button(i, "shared-sheet-cancel", "Cancel", Some("esc"), Tone::Ghost, Size::Md).on_press(close))
                .child(add_btn),
        );

    let panel = col()
        .key("shared-sheet")
        .role("dialog")
        .label("Add shared mailboxes")
        .modal(true, close)
        .key_layer(keys)
        .w(560.0)
        .fill(i.surface)
        .border(1.0, i.border_strong)
        .shadow(12.0, 32.0, i.shadow)
        .child(body)
        .child(footer);

    crate::motion::overlay(
        "shared-sheet-layer",
        i,
        0.55,
        |p| col().items_center().pt(56.0).child(p),
        panel,
        crate::motion::sheet_in,
        (0.5, 0.3),
    )
}
