//! Floating context menus for message rows, sidebar items, and plain-text reader links
//! (`states-09-context-menus-drag-and-drop`).

use pm_core::{AccountId, DraftKind, MailAction, MailboxId, MailboxRole, MessageId};
use rune::{Color, El, Icon, Key, KeyEvent, PointerButton, PointerEvent, Tx, col, el, icon, row, text};

use crate::icons;
use crate::macos::menus::{ContextMenuKind, DEFAULT_LABELS, RowSubmenu};
use crate::macos::services;
use crate::motion;
use crate::settings;
use crate::state::{AppState, Folder};
use crate::theme::{Ink, mono, sans, size};
use crate::ui::parts::{self, MenuItem, MenuItemState, account_dot, label};

static BELL_OFF: Icon = Icon {
    name: "pm-bell-off",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M8.7 3A6 6 0 0 1 18 8a21.3 21.3 0 0 0 .6 5"/><path d="M17 17H3s3-2 3-9a4.67 4.67 0 0 1 .3-1.7"/><path d="M10.3 21a1.94 1.94 0 0 0 3.4 0"/><path d="m2 2 20 20"/></g>"#,
};

static BAN: Icon = Icon {
    name: "pm-ban",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="10"/><path d="m4.9 4.9 14.2 14.2"/></g>"#,
};

static USER_CHECK: Icon = Icon {
    name: "pm-user-check",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2"/><circle cx="9" cy="7" r="4"/><polyline points="16 11 18 13 22 9"/></g>"#,
};

const MENU_W: f32 = 246.0;
const SUBMENU_W: f32 = 326.0;

/// Handles Escape and submenu keyboard navigation while a floating context menu is open.
pub fn handle_key(s: &mut AppState, ev: &KeyEvent, _tx: &mut Tx) -> bool {
    let Some(menu) = s.macos.context_menu.as_mut() else {
        return false;
    };
    match ev.key {
        Key::Escape => {
            if menu.submenu.is_some() {
                menu.submenu = None;
            } else {
                s.macos.context_menu = None;
            }
            true
        }
        Key::Left if menu.submenu.is_some() => {
            menu.submenu = None;
            true
        }
        _ => false,
    }
}

/// Renders the active floating context menu (and any open cascading submenu).
pub fn view(s: &AppState, i: &Ink) -> Option<El> {
    let menu = s.macos.context_menu.as_ref()?;
    let [raw_x, raw_y] = menu.pos;
    // Clamp inside typical window bounds so menus near right/bottom edges remain fully visible.
    let x = raw_x.clamp(12.0, 1170.0);
    let y = raw_y.clamp(42.0, 480.0);

    let (primary, submenu_el) = match &menu.kind {
        ContextMenuKind::MessageRow { message_id } => row_menu(s, i, message_id, menu.submenu, x, y),
        ContextMenuKind::SidebarAccount { account_id } => (sidebar_account_menu(s, i, account_id), None),
        ContextMenuKind::SidebarFolder { account_id, mailbox_id, name } => (sidebar_folder_menu(i, account_id, mailbox_id, name), None),
        ContextMenuKind::SidebarSmart { folder, name } => (sidebar_smart_menu(i, folder, name), None),
        ContextMenuKind::ReaderLink { url, message_id } => (reader_link_menu(i, url, message_id.as_ref()), None),
        ContextMenuKind::ReaderBody { message_id } => (reader_body_menu(s, i, message_id), None),
    };

    let menu_shadow = i.scrim.alpha(if i.is_dark() { 0.45 } else { 0.14 });
    let primary_box = motion::menu_in(
        primary
            .key("ctx-menu-primary")
            .role("menu")
            .w(MENU_W)
            .padding(4.0)
            .fill(i.surface)
            .border(1.0, i.border_strong)
            .shadow(10.0, 28.0, menu_shadow)
            .pin(Some(x), Some(y), None, None),
    );

    // Dismiss on any press outside the primary + submenu bounding boxes.
    let sub_rect = submenu_el.as_ref().map(|(sx, sy, sw, _)| (*sx, *sy, *sw, 360.0));
    let mut layer = el()
        .key("ctx-menu-layer")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .on_any_press(move |s: &mut AppState, _btn: PointerButton, p: PointerEvent, _| {
            let in_primary = p.window_x >= x && p.window_x <= x + MENU_W && p.window_y >= y && p.window_y <= y + 400.0;
            let in_sub = sub_rect
                .is_some_and(|(sx, sy, sw, sh)| p.window_x >= sx && p.window_x <= sx + sw && p.window_y >= sy && p.window_y <= sy + sh);
            if !in_primary && !in_sub {
                s.macos.context_menu = None;
            }
        })
        .child(primary_box);

    if let Some((sx, sy, sw, sub_body)) = submenu_el {
        layer = layer.child(motion::menu_in(
            sub_body
                .key("ctx-menu-sub")
                .role("menu")
                .w(sw)
                .padding(4.0)
                .fill(i.surface)
                .border(1.0, i.border_strong)
                .shadow(10.0, 28.0, menu_shadow)
                .pin(Some(sx), Some(sy), None, None),
        ));
    }

    Some(layer)
}

fn sep(i: &Ink) -> El {
    el().w_full().h(1.0).my(4.0).fill(i.border)
}

fn row_menu(s: &AppState, i: &Ink, msg_id: &MessageId, sub: Option<RowSubmenu>, x: f32, y: f32) -> (El, Option<(f32, f32, f32, El)>) {
    let item = s.items.iter().find(|it| &it.meta.id == msg_id);
    let unread = item.is_some_and(|it| it.meta.unread());
    let muted = item.is_some_and(|it| s.macos.muted_threads.contains(&it.meta.thread));
    let matched_email = item.map(|it| it.account_email.clone()).unwrap_or_default();

    let mi = |key: &str, ic: &'static Icon, title: &str, sc: Option<&str>, has_sub: bool, state: MenuItemState| {
        let ic_color = match state {
            MenuItemState::Danger => i.danger,
            MenuItemState::Hover => i.ink,
            _ => i.icon,
        };
        parts::menu_item(
            i,
            MenuItem { key, lead: Some(icon(ic, 15.0).color(ic_color)), label: title, sub: None, shortcut: sc, submenu: has_sub, state },
        )
    };

    let id_reply = msg_id.clone();
    let id_fwd = msg_id.clone();
    let id_arch = msg_id.clone();
    let id_snz = msg_id.clone();
    let id_read = msg_id.clone();
    let id_mute = msg_id.clone();
    let id_link = msg_id.clone();
    let id_block = msg_id.clone();

    let close_sub = |s: &mut AppState, on: bool, _: &mut Tx| {
        if on && let Some(m) = s.macos.context_menu.as_mut() {
            m.submenu = None;
        }
    };

    let primary = col()
        .w_full()
        .child(mi("ctx-reply", &icons::REPLY, "Reply", Some("R"), false, MenuItemState::Default).on_hover_change(close_sub).on_press(
            move |s: &mut AppState| {
                s.macos.context_menu = None;
                s.select_message_id(&id_reply);
                s.open_answer(DraftKind::Reply);
            },
        ))
        .child(
            mi(
                "ctx-reply-as",
                &USER_CHECK,
                "Reply as…",
                None,
                true,
                if sub == Some(RowSubmenu::ReplyAs) { MenuItemState::Hover } else { MenuItemState::Default },
            )
            .on_hover_change(|s: &mut AppState, on: bool, _| {
                if on && let Some(m) = s.macos.context_menu.as_mut() {
                    m.submenu = Some(RowSubmenu::ReplyAs);
                }
            })
            .on_press(|s: &mut AppState| {
                if let Some(m) = s.macos.context_menu.as_mut() {
                    m.submenu = Some(RowSubmenu::ReplyAs);
                }
            }),
        )
        .child(mi("ctx-forward", &icons::FORWARD, "Forward", Some("F"), false, MenuItemState::Default).on_hover_change(close_sub).on_press(
            move |s: &mut AppState| {
                s.macos.context_menu = None;
                s.select_message_id(&id_fwd);
                s.open_answer(DraftKind::Forward);
            },
        ))
        .child(sep(i))
        .child(mi("ctx-archive", &icons::ARCHIVE, "Archive", Some("E"), false, MenuItemState::Default).on_hover_change(close_sub).on_press(
            move |s: &mut AppState| {
                s.macos.context_menu = None;
                s.act_on_message(&id_arch, MailAction::MoveToRole { role: MailboxRole::Archive });
            },
        ))
        .child(mi("ctx-snooze", &icons::CLOCK, "Snooze", Some("H"), false, MenuItemState::Default).on_hover_change(close_sub).on_press(
            move |s: &mut AppState| {
                s.macos.context_menu = None;
                s.select_message_id(&id_snz);
                s.open_snooze();
            },
        ))
        .child(
            mi(
                "ctx-move-to",
                &icons::FOLDER,
                "Move to…",
                Some("V"),
                true,
                if sub == Some(RowSubmenu::MoveTo) { MenuItemState::Hover } else { MenuItemState::Default },
            )
            .on_hover_change(|s: &mut AppState, on: bool, _| {
                if on && let Some(m) = s.macos.context_menu.as_mut() {
                    m.submenu = Some(RowSubmenu::MoveTo);
                }
            })
            .on_press(|s: &mut AppState| {
                if let Some(m) = s.macos.context_menu.as_mut() {
                    m.submenu = Some(RowSubmenu::MoveTo);
                }
            }),
        )
        .child(
            mi(
                "ctx-label",
                &icons::TAG,
                "Label",
                Some("L"),
                true,
                if sub == Some(RowSubmenu::Label) { MenuItemState::Hover } else { MenuItemState::Default },
            )
            .on_hover_change(|s: &mut AppState, on: bool, _| {
                if on && let Some(m) = s.macos.context_menu.as_mut() {
                    m.submenu = Some(RowSubmenu::Label);
                }
            })
            .on_press(|s: &mut AppState| {
                if let Some(m) = s.macos.context_menu.as_mut() {
                    m.submenu = Some(RowSubmenu::Label);
                }
            }),
        )
        .child(sep(i))
        .child(
            mi("ctx-toggle-read", &icons::MAIL, if unread { "Mark read" } else { "Mark unread" }, Some("U"), false, MenuItemState::Default)
                .on_hover_change(close_sub)
                .on_press(move |s: &mut AppState| {
                    s.macos.context_menu = None;
                    s.act_on_message(&id_read, MailAction::Seen { on: unread });
                }),
        )
        .child(
            mi("ctx-mute", &BELL_OFF, if muted { "Unmute thread" } else { "Mute thread" }, Some("M"), false, MenuItemState::Default)
                .on_hover_change(close_sub)
                .on_press(move |s: &mut AppState| {
                    s.macos.context_menu = None;
                    s.toggle_mute_message(&id_mute);
                }),
        )
        .child(
            mi("ctx-copy-link", &icons::LINK_2, "Copy message link", Some("⌘⇧C"), false, MenuItemState::Default)
                .on_hover_change(close_sub)
                .on_press_tx(move |s: &mut AppState, tx: &mut Tx| {
                    s.macos.context_menu = None;
                    tx.copy(services::format_message_link(&id_link));
                    s.toast("Message link copied");
                }),
        )
        .child(sep(i))
        .child(mi("ctx-block", &BAN, "Block sender", None, false, MenuItemState::Danger).on_hover_change(close_sub).on_press(
            move |s: &mut AppState| {
                s.macos.context_menu = None;
                s.block_message_sender(&id_block);
            },
        ));

    let sub_x = if x + MENU_W + 4.0 + SUBMENU_W <= 1428.0 { x + MENU_W + 4.0 } else { (x - SUBMENU_W - 4.0).max(12.0) };
    let submenu = match sub {
        Some(RowSubmenu::ReplyAs) => Some((sub_x, y + 34.0, SUBMENU_W, reply_as_submenu(s, i, msg_id, &matched_email))),
        Some(RowSubmenu::MoveTo) => Some((sub_x, y + 150.0, 264.0, move_to_submenu(s, i, msg_id))),
        Some(RowSubmenu::Label) => Some((sub_x, y + 180.0, 224.0, label_submenu(s, i, msg_id))),
        None => None,
    };
    (primary, submenu)
}

fn reply_as_submenu(s: &AppState, i: &Ink, msg_id: &MessageId, matched_email: &str) -> El {
    let choices = s.sender_choices();
    let count = choices.len();
    let head = row()
        .w_full()
        .py(6.0)
        .px(10.0)
        .mb(4.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(label(format!("Reply as · {count} identit{}", if count == 1 { "y" } else { "ies" }), i.muted));

    let mut body = col().w_full().child(head);
    for (idx, ch) in choices.iter().enumerate() {
        let is_matched = ch.address.email.eq_ignore_ascii_case(matched_email);
        let provider_tag = if is_matched {
            "matched".to_owned()
        } else {
            s.account(&ch.account)
                .map(|a| match a.provider {
                    pm_core::ProviderKind::Graph => "Outlook".to_owned(),
                    pm_core::ProviderKind::Resend => "Resend".to_owned(),
                    pm_core::ProviderKind::Gmail => "Workspace".to_owned(),
                    pm_core::ProviderKind::Imap => {
                        if a.email.contains("icloud") {
                            "iCloud".to_owned()
                        } else if a.email.starts_with("billing@") {
                            "Shared".to_owned()
                        } else if a.email.contains("alexrivera") {
                            "Fastmail".to_owned()
                        } else {
                            "IMAP".to_owned()
                        }
                    }
                })
                .unwrap_or_else(|| "Account".to_owned())
        };
        let id_click = msg_id.clone();
        let acct_click = ch.account.clone();
        let email_click = ch.address.email.clone();

        let r = row()
            .key(format!("ctx-reply-as-{idx}"))
            .role("menuitem")
            .label(ch.address.email.clone())
            .focusable(true)
            .w_full()
            .h(30.0)
            .px(10.0)
            .gap(10.0)
            .center_y()
            .fill(if is_matched { i.hover } else { Color::TRANSPARENT })
            .hover_fill(i.hover)
            .on_press(move |s: &mut AppState| {
                s.macos.context_menu = None;
                s.open_reply_as(&id_click, &acct_click, &email_click);
            })
            .child(row().size(16.0, 16.0).center().child(account_dot(ch.color, 6.0)))
            .child(
                text(ch.address.email.clone())
                    .font(sans(size::SM, 400.0))
                    .color(if is_matched { i.ink } else { i.emphasis })
                    .grow(1.0)
                    .truncate(),
            )
            .child(text(provider_tag).font(mono(size::XS)).color(if is_matched { i.accent } else { i.muted }));
        body = body.child(r);
    }
    body
}

fn move_to_submenu(s: &AppState, i: &Ink, msg_id: &MessageId) -> El {
    let head = row().w_full().py(6.0).px(10.0).mb(4.0).border_sides([0.0, 0.0, 1.0, 0.0], i.border).child(label("Move to folder", i.muted));

    let mut body = col().w_full().child(head);
    for (ai, acct) in s.accounts.iter().take(4).enumerate() {
        let folders = s.account_folders(&acct.id);
        if folders.is_empty() {
            let id_m = msg_id.clone();
            let target = crate::macos::drag::DropTarget::AccountInbox {
                account_id: acct.id.clone(),
                account_label: acct.label().to_owned(),
                account_color: acct.color,
            };
            body = body.child(
                parts::menu_item(
                    i,
                    MenuItem {
                        key: &format!("ctx-move-acct-{ai}"),
                        lead: Some(account_dot(acct.color, 6.0)),
                        label: acct.label(),
                        sub: Some("Inbox"),
                        shortcut: None,
                        submenu: false,
                        state: MenuItemState::Default,
                    },
                )
                .on_press(move |s: &mut AppState| {
                    s.macos.context_menu = None;
                    s.drop_message_on_target(&id_m, target.clone());
                }),
            );
        } else {
            for (fi, mb) in folders.iter().take(3).enumerate() {
                let id_m = msg_id.clone();
                let target = crate::macos::drag::DropTarget::Mailbox {
                    account_id: acct.id.clone(),
                    account_label: acct.label().to_owned(),
                    account_color: acct.color,
                    mailbox_id: mb.id.clone(),
                    mailbox_name: mb.name.clone(),
                    remote_name: mb.remote_name.clone(),
                    role: mb.role,
                };
                body = body.child(
                    parts::menu_item(
                        i,
                        MenuItem {
                            key: &format!("ctx-move-{ai}-{fi}"),
                            lead: Some(account_dot(acct.color, 6.0)),
                            label: &mb.name,
                            sub: Some(acct.label()),
                            shortcut: None,
                            submenu: false,
                            state: MenuItemState::Default,
                        },
                    )
                    .on_press(move |s: &mut AppState| {
                        s.macos.context_menu = None;
                        s.drop_message_on_target(&id_m, target.clone());
                    }),
                );
            }
        }
    }
    let id_more = msg_id.clone();
    body.child(sep(i)).child(
        parts::menu_item(
            i,
            MenuItem {
                key: "ctx-move-picker",
                lead: Some(icon(&icons::FOLDER, 14.0).color(i.icon)),
                label: "All folders…",
                sub: None,
                shortcut: Some("V"),
                submenu: false,
                state: MenuItemState::Default,
            },
        )
        .on_press(move |s: &mut AppState| {
            s.macos.context_menu = None;
            s.select_message_id(&id_more);
            s.open_move();
        }),
    )
}

fn label_submenu(s: &AppState, i: &Ink, msg_id: &MessageId) -> El {
    let active_labels = s.macos.message_labels.get(msg_id);
    let head = row().w_full().py(6.0).px(10.0).mb(4.0).border_sides([0.0, 0.0, 1.0, 0.0], i.border).child(label("Labels", i.muted));

    let mut body = col().w_full().child(head);
    for (idx, lbl) in DEFAULT_LABELS.iter().enumerate() {
        let on = active_labels.is_some_and(|list| list.iter().any(|x| x == lbl));
        let id_m = msg_id.clone();
        let lbl_str = (*lbl).to_owned();
        body = body.child(
            parts::menu_item(
                i,
                MenuItem {
                    key: &format!("ctx-label-{idx}"),
                    lead: Some(if on { icon(&icons::CHECK, 14.0).color(i.accent) } else { icon(&icons::TAG, 14.0).color(i.icon) }),
                    label: lbl,
                    sub: if on { Some("on") } else { None },
                    shortcut: None,
                    submenu: false,
                    state: MenuItemState::Default,
                },
            )
            .on_press(move |s: &mut AppState| {
                s.toggle_message_label(&id_m, &lbl_str);
            }),
        );
    }
    body
}

fn sidebar_account_menu(s: &AppState, i: &Ink, account_id: &AccountId) -> El {
    let expanded = s.inbox.expanded_accounts.contains(account_id);
    let a1 = account_id.clone();
    let a2 = account_id.clone();
    let a3 = account_id.clone();
    let a4 = account_id.clone();

    col()
        .w_full()
        .child(
            parts::menu_item(
                i,
                MenuItem {
                    key: "ctx-acct-open",
                    lead: Some(icon(&icons::INBOX, 15.0).color(i.icon)),
                    label: "Open inbox",
                    sub: None,
                    shortcut: None,
                    submenu: false,
                    state: MenuItemState::Default,
                },
            )
            .on_press(move |s: &mut AppState| {
                s.macos.context_menu = None;
                s.set_folder(Folder::Account(a1.clone()));
            }),
        )
        .child(
            parts::menu_item(
                i,
                MenuItem {
                    key: "ctx-acct-expand",
                    lead: Some(icon(if expanded { &icons::CHEVRON_DOWN } else { &icons::CHEVRON_RIGHT }, 15.0).color(i.icon)),
                    label: if expanded { "Collapse folders" } else { "Expand folders" },
                    sub: None,
                    shortcut: None,
                    submenu: false,
                    state: MenuItemState::Default,
                },
            )
            .on_press(move |s: &mut AppState| {
                s.macos.context_menu = None;
                s.ensure_account_folders(&a2);
                s.toggle_expand_account(a2.clone());
            }),
        )
        .child(
            parts::menu_item(
                i,
                MenuItem {
                    key: "ctx-acct-sync",
                    lead: Some(icon(&icons::REFRESH, 15.0).color(i.icon)),
                    label: "Sync mailbox",
                    sub: None,
                    shortcut: None,
                    submenu: false,
                    state: MenuItemState::Default,
                },
            )
            .on_press(move |s: &mut AppState| {
                s.macos.context_menu = None;
                s.sync_account(&a3);
            }),
        )
        .child(sep(i))
        .child(
            parts::menu_item(
                i,
                MenuItem {
                    key: "ctx-acct-read",
                    lead: Some(icon(&icons::CHECK, 15.0).color(i.icon)),
                    label: "Mark all as read",
                    sub: None,
                    shortcut: None,
                    submenu: false,
                    state: MenuItemState::Default,
                },
            )
            .on_press(move |s: &mut AppState| {
                s.macos.context_menu = None;
                s.mark_account_read(&a4);
            }),
        )
        .child(
            parts::menu_item(
                i,
                MenuItem {
                    key: "ctx-acct-notify",
                    lead: Some(icon(&icons::BELL, 15.0).color(i.icon)),
                    label: "Notification settings…",
                    sub: None,
                    shortcut: None,
                    submenu: false,
                    state: MenuItemState::Default,
                },
            )
            .on_press(|s: &mut AppState| {
                s.macos.context_menu = None;
                s.open_settings(settings::Section::Notifications);
            }),
        )
}

fn sidebar_folder_menu(i: &Ink, account_id: &AccountId, _mailbox_id: &MailboxId, name: &str) -> El {
    let a1 = account_id.clone();
    let a2 = account_id.clone();
    let label_open = format!("Open {name}");
    col()
        .w_full()
        .child(
            parts::menu_item(
                i,
                MenuItem {
                    key: "ctx-folder-open",
                    lead: Some(icon(&icons::FOLDER, 15.0).color(i.icon)),
                    label: &label_open,
                    sub: None,
                    shortcut: None,
                    submenu: false,
                    state: MenuItemState::Default,
                },
            )
            .on_press(move |s: &mut AppState| {
                s.macos.context_menu = None;
                s.set_folder(Folder::Account(a1.clone()));
            }),
        )
        .child(
            parts::menu_item(
                i,
                MenuItem {
                    key: "ctx-folder-sync",
                    lead: Some(icon(&icons::REFRESH, 15.0).color(i.icon)),
                    label: "Sync account",
                    sub: None,
                    shortcut: None,
                    submenu: false,
                    state: MenuItemState::Default,
                },
            )
            .on_press(move |s: &mut AppState| {
                s.macos.context_menu = None;
                s.sync_account(&a2);
            }),
        )
}

fn sidebar_smart_menu(i: &Ink, folder: &Folder, name: &str) -> El {
    let f = folder.clone();
    let open_lbl = format!("Open {name}");
    col()
        .w_full()
        .child(
            parts::menu_item(
                i,
                MenuItem {
                    key: "ctx-smart-open",
                    lead: Some(icon(&icons::INBOX, 15.0).color(i.icon)),
                    label: &open_lbl,
                    sub: None,
                    shortcut: None,
                    submenu: false,
                    state: MenuItemState::Default,
                },
            )
            .on_press(move |s: &mut AppState| {
                s.macos.context_menu = None;
                s.set_folder(f.clone());
            }),
        )
        .child(
            parts::menu_item(
                i,
                MenuItem {
                    key: "ctx-smart-sync",
                    lead: Some(icon(&icons::REFRESH, 15.0).color(i.icon)),
                    label: "Sync all mailboxes",
                    sub: None,
                    shortcut: Some("⌘R"),
                    submenu: false,
                    state: MenuItemState::Default,
                },
            )
            .on_press(|s: &mut AppState| {
                s.macos.context_menu = None;
                s.sync_all_accounts();
            }),
        )
        .child(sep(i))
        .child(
            parts::menu_item(
                i,
                MenuItem {
                    key: "ctx-smart-read",
                    lead: Some(icon(&icons::CHECK, 15.0).color(i.icon)),
                    label: "Mark all as read",
                    sub: None,
                    shortcut: None,
                    submenu: false,
                    state: MenuItemState::Default,
                },
            )
            .on_press(|s: &mut AppState| {
                s.macos.context_menu = None;
                s.mark_all_visible_read();
            }),
        )
}

fn reader_link_menu(i: &Ink, url: &str, msg_id: Option<&MessageId>) -> El {
    let is_mailto = url.trim().to_ascii_lowercase().starts_with("mailto:");
    let u1 = url.to_owned();
    let u2 = url.to_owned();
    let mut c = col()
        .w_full()
        .child(
            parts::menu_item(
                i,
                MenuItem {
                    key: "ctx-link-open",
                    lead: Some(icon(&icons::EXTERNAL, 15.0).color(i.icon)),
                    label: if is_mailto { "New message in Penmail" } else { "Open link in browser" },
                    sub: None,
                    shortcut: None,
                    submenu: false,
                    state: MenuItemState::Default,
                },
            )
            .on_press_tx(move |s: &mut AppState, tx: &mut Tx| {
                s.macos.context_menu = None;
                if let Some(draft) = services::parse_mailto(&u1) {
                    s.open_mailto(&draft);
                } else {
                    parts::open(tx, &u1);
                }
            }),
        )
        .child(
            parts::menu_item(
                i,
                MenuItem {
                    key: "ctx-link-copy",
                    lead: Some(icon(&icons::COPY, 15.0).color(i.icon)),
                    label: "Copy link address",
                    sub: None,
                    shortcut: None,
                    submenu: false,
                    state: MenuItemState::Default,
                },
            )
            .on_press_tx(move |s: &mut AppState, tx: &mut Tx| {
                s.macos.context_menu = None;
                tx.copy(u2.clone());
                s.toast("Link copied");
            }),
        );
    if let Some(id) = msg_id.cloned() {
        c = c.child(sep(i)).child(
            parts::menu_item(
                i,
                MenuItem {
                    key: "ctx-link-msg-link",
                    lead: Some(icon(&icons::LINK_2, 15.0).color(i.icon)),
                    label: "Copy message link",
                    sub: None,
                    shortcut: Some("⌘⇧C"),
                    submenu: false,
                    state: MenuItemState::Default,
                },
            )
            .on_press_tx(move |s: &mut AppState, tx: &mut Tx| {
                s.macos.context_menu = None;
                tx.copy(services::format_message_link(&id));
                s.toast("Message link copied");
            }),
        );
    }
    c
}

fn reader_body_menu(s: &AppState, i: &Ink, msg_id: &MessageId) -> El {
    let unread = s.items.iter().find(|it| &it.meta.id == msg_id).is_some_and(|it| it.meta.unread());
    let id1 = msg_id.clone();
    let id2 = msg_id.clone();
    let id3 = msg_id.clone();
    let id4 = msg_id.clone();
    let id5 = msg_id.clone();
    let id6 = msg_id.clone();

    col()
        .w_full()
        .child(
            parts::menu_item(
                i,
                MenuItem {
                    key: "ctx-body-reply",
                    lead: Some(icon(&icons::REPLY, 15.0).color(i.icon)),
                    label: "Reply",
                    sub: None,
                    shortcut: Some("R"),
                    submenu: false,
                    state: MenuItemState::Default,
                },
            )
            .on_press(move |s: &mut AppState| {
                s.macos.context_menu = None;
                s.select_message_id(&id1);
                s.open_answer(DraftKind::Reply);
            }),
        )
        .child(
            parts::menu_item(
                i,
                MenuItem {
                    key: "ctx-body-reply-all",
                    lead: Some(icon(&icons::REPLY_ALL, 15.0).color(i.icon)),
                    label: "Reply all",
                    sub: None,
                    shortcut: Some("A"),
                    submenu: false,
                    state: MenuItemState::Default,
                },
            )
            .on_press(move |s: &mut AppState| {
                s.macos.context_menu = None;
                s.select_message_id(&id2);
                s.open_answer(DraftKind::ReplyAll);
            }),
        )
        .child(
            parts::menu_item(
                i,
                MenuItem {
                    key: "ctx-body-fwd",
                    lead: Some(icon(&icons::FORWARD, 15.0).color(i.icon)),
                    label: "Forward",
                    sub: None,
                    shortcut: Some("F"),
                    submenu: false,
                    state: MenuItemState::Default,
                },
            )
            .on_press(move |s: &mut AppState| {
                s.macos.context_menu = None;
                s.select_message_id(&id3);
                s.open_answer(DraftKind::Forward);
            }),
        )
        .child(sep(i))
        .child(
            parts::menu_item(
                i,
                MenuItem {
                    key: "ctx-body-arch",
                    lead: Some(icon(&icons::ARCHIVE, 15.0).color(i.icon)),
                    label: "Archive",
                    sub: None,
                    shortcut: Some("E"),
                    submenu: false,
                    state: MenuItemState::Default,
                },
            )
            .on_press(move |s: &mut AppState| {
                s.macos.context_menu = None;
                s.act_on_message(&id4, MailAction::MoveToRole { role: MailboxRole::Archive });
            }),
        )
        .child(
            parts::menu_item(
                i,
                MenuItem {
                    key: "ctx-body-read",
                    lead: Some(icon(&icons::MAIL, 15.0).color(i.icon)),
                    label: if unread { "Mark read" } else { "Mark unread" },
                    sub: None,
                    shortcut: Some("U"),
                    submenu: false,
                    state: MenuItemState::Default,
                },
            )
            .on_press(move |s: &mut AppState| {
                s.macos.context_menu = None;
                s.act_on_message(&id5, MailAction::Seen { on: unread });
            }),
        )
        .child(
            parts::menu_item(
                i,
                MenuItem {
                    key: "ctx-body-link",
                    lead: Some(icon(&icons::LINK_2, 15.0).color(i.icon)),
                    label: "Copy message link",
                    sub: None,
                    shortcut: Some("⌘⇧C"),
                    submenu: false,
                    state: MenuItemState::Default,
                },
            )
            .on_press_tx(move |s: &mut AppState, tx: &mut Tx| {
                s.macos.context_menu = None;
                tx.copy(services::format_message_link(&id6));
                s.toast("Message link copied");
            }),
        )
}
