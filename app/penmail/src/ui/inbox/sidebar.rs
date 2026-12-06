//! The 240 pt inbox sidebar: New message button, folders, accounts and account footer.

use pm_core::MailboxRole;
use rune::{El, TextCase, col, el, icon, row, text};

use crate::icons;
use crate::motion;
use crate::state::{AppState, Folder};
use crate::theme::{Ink, LABEL, mono, sans, size};
use crate::ui::parts::{account_dot, avatar, label};

use super::SIDEBAR_W;

pub(super) fn side_item(i: &Ink, key: String, lead: El, label_text: &str, count: Option<u32>, active: bool, folder: Folder) -> El {
    let mut r = row()
        .key(key)
        .role("listitem")
        .label(label_text)
        .focusable(true)
        .focus_selected(active)
        .h(30.0)
        .mx(8.0)
        .px(12.0)
        .gap(10.0)
        .center_y()
        .fill(if active { i.accent_soft } else { rune::Color::TRANSPARENT })
        .hover_fill(if active { i.accent_soft } else { i.hover })
        .border_sides([0.0, 0.0, 0.0, 2.0], if active { i.accent } else { rune::Color::TRANSPARENT })
        .on_press(move |s: &mut AppState| s.set_folder(folder.clone()))
        .child(row().w(16.0).center().child(lead))
        .child(text(label_text).font(sans(size::SM, 400.0)).color(if active { i.ink } else { i.text }).grow(1.0).truncate());
    if let Some(n) = count.filter(|n| *n > 0) {
        r = r.child(text(n.to_string()).font(mono(size::XS)).color(if active { i.accent } else { i.muted }));
    }
    r
}

fn section(i: &Ink, title: &str, right: Option<String>) -> El {
    row()
        .w_full()
        .pt(18.0)
        .pb(6.0)
        .px(20.0)
        .justify_between()
        .child(label(title, i.muted))
        .child(right.map(|r| text(r).font(LABEL).color(i.icon)).unwrap_or_else(el))
}

pub(super) fn sidebar(s: &AppState, i: &Ink) -> El {
    let lead = |ic: &'static rune::Icon, active: bool| icon(ic, 16.0).color(if active { i.accent } else { i.icon });
    let is = |f: &Folder| &s.folder == f;
    let new = row()
        .key("new-message")
        .role("button")
        .label("New message")
        .focusable(true)
        .mx(8.0)
        .mb(12.0)
        .h(32.0)
        .px(10.0)
        .gap(8.0)
        .center_y()
        .fill(i.ink)
        .on_press(AppState::open_new_message)
        .child(icon(&icons::PLUS, 16.0).color(i.on_ink))
        .child(text("New message").font(sans(size::SM, 500.0)).color(i.on_ink).grow(1.0))
        .child(text("C").font(mono(size::XS)).color(i.on_ink.alpha(0.6)));
    let mut nav = col()
        .key("sidebar-items")
        .w(SIDEBAR_W)
        .h_full()
        .min_h(0.0)
        .pt(12.0)
        .pb(8.0)
        .fill(i.bg)
        .child(new)
        .child(side_item(
            i,
            "f-all".into(),
            lead(&icons::INBOX, is(&Folder::AllInboxes)),
            "All Inboxes",
            Some(s.unread),
            is(&Folder::AllInboxes),
            Folder::AllInboxes,
        ))
        .child(side_item(
            i,
            "f-snoozed".into(),
            lead(&icons::CLOCK, is(&Folder::Snoozed)),
            "Snoozed",
            None,
            is(&Folder::Snoozed),
            Folder::Snoozed,
        ))
        .child(side_item(
            i,
            "f-sent".into(),
            lead(&icons::SEND, is(&Folder::Role(MailboxRole::Sent))),
            "Sent",
            None,
            is(&Folder::Role(MailboxRole::Sent)),
            Folder::Role(MailboxRole::Sent),
        ))
        .child(side_item(
            i,
            "f-drafts".into(),
            lead(&icons::FILE, is(&Folder::Role(MailboxRole::Drafts))),
            "Drafts",
            None,
            is(&Folder::Role(MailboxRole::Drafts)),
            Folder::Role(MailboxRole::Drafts),
        ))
        .child(section(i, "Accounts", Some(s.accounts.len().to_string())));
    for a in &s.accounts {
        let f = Folder::Account(a.id.clone());
        let unread = s.items.iter().filter(|it| it.meta.account == a.id && it.meta.unread()).count() as u32;
        let count = if s.folder == Folder::AllInboxes || s.folder == f { Some(unread) } else { None };
        let failing = s.sync_errors.iter().any(|(id, _)| id == &a.id);
        let lead_el = match &s.fx.connected {
            // `prov-*` (motion-06): the mailbox that just connected draws its ring and pops a tick
            // over its dot, then settles back to the dot.
            Some((id, n)) if id == &a.id && !failing => row()
                .key(format!("connected-slot-{n}"))
                .fill(rune::Color::TRANSPARENT)
                .size(14.0, 14.0)
                .center()
                .child(motion::once(account_dot(a.color, 8.0).key(format!("connected-dot-{n}")), motion::CONNECTED_DOT))
                .child(motion::connected_badge(14.0, i.success, i.success, *n).pin(Some(0.0), Some(0.0), None, None)),
            _ if failing => icon(&icons::ALERT, 12.0).color(i.warning),
            _ => account_dot(a.color, 8.0),
        };
        nav = nav.child(side_item(i, format!("f-acct-{}", a.id), lead_el, a.label(), count, s.folder == f, f.clone()));
    }
    nav = nav.child(
        row()
            .key("add-account")
            .role("button")
            .label("Add mailbox")
            .focusable(true)
            .h(30.0)
            .mx(8.0)
            .px(12.0)
            .gap(10.0)
            .center_y()
            .hover_fill(i.hover)
            .on_press(AppState::open_add_account)
            .child(row().w(16.0).center().child(icon(&icons::PLUS, 14.0).color(i.icon)))
            .child(text("Add mailbox").font(sans(size::SM, 400.0)).color(i.muted)),
    );
    let (name, initials) = match &s.me {
        Some(me) => {
            let n = me.user.name.clone().filter(|n| !n.is_empty()).unwrap_or_else(|| me.user.email.clone());
            let init = pm_core::Address::new(me.user.name.as_deref(), me.user.email.clone()).initials();
            (n, init)
        }
        None if s.sample => ("Alex Rivera".into(), "AR".into()),
        None => ("Pentelic account".into(), "P".into()),
    };
    let plan = s.me.as_ref().map(|m| if m.is_plus() { "Plus" } else { "Free" }).unwrap_or("Free");
    let nav = nav.child(el().grow(1.0)).child(
        row()
            .key("me")
            .mx(8.0)
            .px(12.0)
            .py(8.0)
            .gap(10.0)
            .center_y()
            .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
            .child(avatar(i, &initials, 24.0))
            .child(text(name).font(sans(size::SM, 400.0)).color(i.emphasis).grow(1.0).truncate())
            .child(text(plan).font(LABEL).text_case(TextCase::Uppercase).color(i.icon))
            .child(
                row()
                    .key("open-settings")
                    .role("button")
                    .label("Settings")
                    .focusable(true)
                    .size(20.0, 20.0)
                    .center()
                    .child(icon(&icons::GEAR, 14.0).color(i.icon))
                    .on_press(|s: &mut AppState| s.open_settings(crate::settings::Section::Account)),
            )
            .child(
                row()
                    .key("sign-out")
                    .role("button")
                    .label("Sign out")
                    .focusable(true)
                    .size(20.0, 20.0)
                    .center()
                    .child(icon(&icons::LOG_OUT, 14.0).color(i.icon))
                    .on_press(|s: &mut AppState| s.confirm_sign_out = true),
            ),
    );
    // `sb-width` / `sb-inner` (motion-04): the column springs 240 → 0 on `--dur-page`, width
    // leading, while its items slide 16 pt left and fade; the list and reader take the room.
    // The items keep their width, clipped, so nothing re-wraps on the way.
    let hidden = s.sidebar_hidden;
    col()
        .key("sidebar")
        .role("navigation")
        .label("Mailboxes")
        .w(if hidden { 0.0 } else { SIDEBAR_W })
        .h_full()
        .min_h(0.0)
        .fill(i.bg)
        .clip_soft(0.0)
        .frame_motion(motion::spring(motion::PAGE))
        .width_leads()
        .child({
            let nav = nav
                .offset(if hidden { -16.0 } else { 0.0 }, 0.0)
                .offset_motion(motion::in_out(motion::PAGE))
                .opacity(if hidden { 0.0 } else { 1.0 })
                .opacity_motion(motion::in_out(if hidden { motion::ROW } else { motion::PAGE }));
            if hidden { nav.inert() } else { nav }
        })
}
