//! Account quick-jump HUD (`⌘0`..`⌘8`), after "Command · 06 Go to account" (`command-06`):
//! compact 528 pt centered overlay over the active account inbox.

use rune::{Color, El, Transition, col, el, icon, row, text};

use crate::icons;
use crate::motion::{self, Enter};
use crate::state::{AppState, Folder};
use crate::theme::{Ink, mono, sans, size};
use crate::ui::cmd_parts::{self, kbd_cap};
use crate::ui::parts::{account_dot, label};

const HUD_W: f32 = 528.0;

pub fn hud(s: &AppState, i: &Ink) -> El {
    let sel = s.account_hud.unwrap_or(0);
    let shown_accounts: Vec<_> = s.accounts.iter().take(8).collect();
    let n_acc = shown_accounts.len();
    let total_unread: u32 = if s.unread > 0 { s.unread } else { shown_accounts.iter().map(|a| s.account_unread(&a.id)).sum() };

    let header = row()
        .w_full()
        .h(44.0)
        .px(16.0)
        .center_y()
        .justify_between()
        .fill(i.bg)
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(
            row()
                .gap(10.0)
                .center_y()
                .child(icon(&cmd_parts::LAYERS, 16.0).color(i.muted))
                .child(text("Switch account").font(mono(size::MD)).color(i.ink)),
        )
        .child(
            text(format!("{total_unread} unread · {n_acc} account{}", if n_acc == 1 { "" } else { "s" }))
                .font(mono(size::XS))
                .color(i.muted),
        );

    let all_cur = sel == 0;
    let all_strip = row()
        .key("hud-slot-0")
        .role("option")
        .label("All Inboxes unified")
        .focusable(true)
        .w_full()
        .h(38.0)
        .pl(14.0)
        .pr(16.0)
        .gap(12.0)
        .center_y()
        .fill(if all_cur { i.accent_soft } else { i.subtle })
        .hover_fill(if all_cur { i.accent_soft } else { i.hover })
        .border_sides([0.0, 0.0, 0.0, 2.0], if all_cur { i.accent } else { Color::TRANSPARENT })
        .on_press(|s: &mut AppState| s.jump_to_account_slot(0))
        .child(icon(&icons::INBOX, 16.0).color(if all_cur { i.accent } else { i.muted }))
        .child(
            row()
                .grow(1.0)
                .min_w(0.0)
                .gap(6.0)
                .center_y()
                .child(text("All Inboxes").font(sans(size::SM, if all_cur { 500.0 } else { 400.0 })).color(if all_cur {
                    i.ink
                } else {
                    i.emphasis
                }))
                .child(text("unified").font(mono(size::XS)).color(i.muted)),
        )
        .child(row().w(24.0).justify_end().child(if total_unread > 0 {
            text(total_unread.to_string()).font(mono(size::XS)).color(if all_cur { i.ink } else { i.muted })
        } else {
            el()
        }))
        .child(row().ml(4.0).child(kbd_cap(i, "⌘0", all_cur, 34.0)));

    let mut list = col().w_full();
    for (idx, a) in shown_accounts.iter().enumerate() {
        let slot = idx + 1;
        let cur = sel == slot;
        let active_folder = matches!(&s.folder, Folder::Account(id) if id == &a.id);
        let unread = s.account_unread(&a.id);
        if idx > 0 {
            list = list.child(el().w_full().h(1.0).fill(i.border));
        }
        let mut top = row().w_full().gap(8.0).center_y().min_w(0.0).child(
            text(a.label()).font(sans(size::MD, if cur { 500.0 } else { 400.0 })).color(if cur { i.ink } else { i.emphasis }).truncate(),
        );
        if cur || active_folder {
            top = top.child(label("ACTIVE", i.accent).shrink_by(0.0));
        }
        let subtitle = if a.is_shared() {
            if let Some(p) = a.auth_account(&s.accounts) {
                let local = p.email.split('@').next().unwrap_or(&p.email);
                format!("{} · shared via {}@", a.email, local)
            } else {
                format!("{} · Shared mailbox", a.email)
            }
        } else {
            format!("{} · {}", a.email, s.provider_name(a))
        };
        let row_el = row()
            .key(format!("hud-slot-{slot}"))
            .role("option")
            .label(format!("{} {}", a.label(), a.email))
            .focusable(true)
            .w_full()
            .h(48.0)
            .pl(14.0)
            .pr(16.0)
            .gap(12.0)
            .center_y()
            .fill(if cur { i.accent_soft } else { Color::TRANSPARENT })
            .hover_fill(if cur { i.accent_soft } else { i.hover })
            .border_sides([0.0, 0.0, 0.0, 2.0], if cur { i.accent } else { Color::TRANSPARENT })
            .on_press(move |s: &mut AppState| s.jump_to_account_slot(slot))
            .child(row().w(16.0).center().child(account_dot(a.color, 8.0)))
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(2.0)
                    .child(top)
                    .child(text(subtitle).font(mono(size::XS)).color(if cur { i.text } else { i.muted }).truncate()),
            )
            .child(row().min_w(24.0).shrink_by(0.0).justify_end().child(if unread > 0 {
                text(unread.to_string()).font(mono(size::XS)).color(if cur { i.ink } else { i.muted })
            } else {
                el()
            }))
            .child(row().ml(4.0).child(kbd_cap(i, &format!("⌘{slot}"), cur, 34.0)));
        list = list.child(row_el);
    }

    let max_cap = format!("⌘{}", n_acc.max(1));
    let foot_item = |k: &str, caption: &str| {
        row().gap(5.0).center_y().child(kbd_cap(i, k, false, 20.0)).child(text(caption).font(mono(size::XS)).color(i.muted))
    };
    let footer = row()
        .w_full()
        .h(34.0)
        .px(16.0)
        .center_y()
        .justify_between()
        .fill(i.subtle)
        .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
        .child(
            row()
                .gap(8.0)
                .center_y()
                .child(
                    row()
                        .gap(5.0)
                        .center_y()
                        .child(row().gap(3.0).child(kbd_cap(i, "↑", false, 20.0)).child(kbd_cap(i, "↓", false, 20.0)))
                        .child(text("move").font(mono(size::XS)).color(i.muted)),
                )
                .child(text("·").font(mono(size::XS)).color(i.border_strong))
                .child(foot_item("↵", "open"))
                .child(text("·").font(mono(size::XS)).color(i.border_strong))
                .child(
                    row()
                        .gap(5.0)
                        .center_y()
                        .child(kbd_cap(i, "⌘0", false, 28.0))
                        .child(text("to").font(mono(size::XS)).color(i.muted))
                        .child(kbd_cap(i, &max_cap, false, 28.0))
                        .child(text("jump").font(mono(size::XS)).color(i.muted)),
                ),
        )
        .child(foot_item("esc", "close"));

    let panel = col()
        .key("account-hud")
        .role("dialog")
        .label("Account quick-jump HUD")
        .modal(true, |s: &mut AppState| s.account_hud = None)
        .w(HUD_W)
        .fill(i.surface)
        .border(1.0, i.border_strong)
        .border_layout()
        .shadow(28.0, 56.0, i.shadow)
        .enter(motion::lift(-6.0, 0.975), 0.160)
        .child(header)
        .child(all_strip)
        .child(el().w_full().h(1.0).fill(i.border_strong))
        .child(list)
        .child(footer);

    el().key("account-hud-layer")
        .pin(Some(0.0), Some(38.0), Some(0.0), Some(24.0))
        .fill(i.scrim)
        .enter(Transition::opacity(), 0.160)
        .child(col().w_full().h_full().items_center().pt(118.0).child(panel))
}
