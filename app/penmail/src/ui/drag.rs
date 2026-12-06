//! Drag-and-drop visuals: floating dragged message card (`states-09` Panel 02), ghosted source
//! row slot, sidebar folder reorder insertion line with left dot cap (`inbox-07`), and 6-dot grip.

use rune::{El, Icon, col, el, icon, row, text};

use crate::macos::drag::{DropTarget, RowDrag};
use crate::motion::{self, Enter};
use crate::state::AppState;
use crate::theme::{Ink, account_hue, mono, sans, size};
use crate::ui::parts::account_dot;

static ARROW_RIGHT: Icon = Icon {
    name: "pm-arrow-right",
    view: 24.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M5 12h14"/><path d="m12 5 7 7-7 7"/></g>"#,
};

/// Ghosted source placeholder slot where the dragged message row was picked up (`states-09`).
pub fn ghost_row(i: &Ink, sender: &str, subject: &str, route: &str, h: f32) -> El {
    row().w_full().h(h).py(8.0).px(10.0).fill(i.bg).border_sides([0.0, 0.0, 1.0, 0.0], i.border).child(
        col()
            .w_full()
            .grow(1.0)
            .gap(4.0)
            .py(10.0)
            .px(12.0)
            .fill(i.bg)
            .border(1.0, i.border_strong)
            .opacity(0.72)
            .child(
                row()
                    .w_full()
                    .justify_between()
                    .center_y()
                    .child(text(sender).font(sans(size::SM, 400.0)).color(i.emphasis).truncate())
                    .child(text("dragging…").font(mono(size::XS)).color(i.muted)),
            )
            .child(text(subject).font(sans(size::XS, 400.0)).color(i.muted).truncate())
            .child(text(format!("→ {route}")).font(mono(size::XS)).color(i.muted).truncate()),
    )
}

/// Floating drag overlay: the dragged message card.
pub fn overlay(s: &AppState, i: &Ink) -> Option<El> {
    if let Some(drag) = &s.macos.drag.row {
        return Some(row_drag_card(drag, i));
    }
    None
}

fn short_account_name(input: &str) -> String {
    if let Some((local, domain)) = input.split_once('@') {
        if local == "alex" || local == "me" || local == "support" {
            domain.split('.').next().unwrap_or(domain).to_owned()
        } else {
            local.to_owned()
        }
    } else {
        input.split_whitespace().next().unwrap_or(input).to_ascii_lowercase()
    }
}

fn row_drag_card(drag: &RowDrag, i: &Ink) -> El {
    let x = (drag.pointer[0] - 12.0).clamp(8.0, 1120.0);
    let y = (drag.pointer[1] + 16.0).clamp(44.0, 760.0);
    let thread_badge = format!("{} thread{}", drag.thread_count, if drag.thread_count == 1 { "" } else { "s" });

    let src_short = short_account_name(&drag.source_email);
    let route_bar = match &drag.target {
        Some(target) => {
            let mut r = row()
                .w_full()
                .mt(8.0)
                .py(5.0)
                .px(8.0)
                .gap(6.0)
                .center_y()
                .fill(i.bg)
                .border(1.0, i.border)
                .child(account_dot(drag.source_color, 6.0))
                .child(text(src_short).font(mono(size::XS)).color(i.muted))
                .child(icon(&ARROW_RIGHT, 12.0).color(i.accent));
            if let Some(dst_color) = target.target_color() {
                r = r.child(account_dot(dst_color, 6.0));
            }
            let dst_label = match target {
                DropTarget::Mailbox { account_label, mailbox_name, .. } => {
                    let short = short_account_name(account_label);
                    format!("{short} / {mailbox_name}")
                }
                _ => target.destination_label(),
            };
            r.child(text(dst_label).font(mono(size::XS)).color(i.ink).truncate())
        }
        None => row()
            .w_full()
            .mt(8.0)
            .py(5.0)
            .px(8.0)
            .gap(6.0)
            .center_y()
            .fill(i.bg)
            .border(1.0, i.border)
            .child(account_dot(drag.source_color, 6.0))
            .child(text(src_short).font(mono(size::XS)).color(i.muted))
            .child(icon(&ARROW_RIGHT, 12.0).color(i.muted))
            .child(text("Drop onto a folder").font(mono(size::XS)).color(i.muted)),
    };

    let card = col()
        .key("drag-floating-card")
        .w(292.0)
        .py(10.0)
        .pl(14.0)
        .pr(12.0)
        .fill(i.surface)
        .border(1.0, i.accent)
        .shadow(10.0, 28.0, i.scrim.alpha(if i.is_dark() { 0.45 } else { 0.14 }))
        .child(el().pin(Some(0.0), Some(0.0), None, Some(0.0)).w(2.0).fill(account_hue(drag.source_color)))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .justify_between()
                .child(text(drag.sender.clone()).font(sans(size::SM, 600.0)).color(i.ink).grow(1.0).truncate())
                .child(row().h(18.0).px(5.0).center().fill(i.accent_soft).child(text(thread_badge).font(mono(size::XS)).color(i.accent))),
        )
        .child(text(drag.subject.clone()).font(sans(size::XS, 400.0)).color(i.emphasis).mt(2.0).truncate())
        .child(route_bar);

    motion::looped(card, motion::DRAG_FLOAT).pin(Some(x), Some(y), None, None).inert()
}

/// Cross-account copy in flight (`states-09`): the drag card's route (source → destination) with
/// a spinner and the hairline sweep, where the undo toast lands once the copy finishes.
pub fn copy_progress(s: &AppState, i: &Ink) -> Option<El> {
    let p = s.macos.copy_progress.as_ref()?;
    let mut route = row()
        .gap(6.0)
        .center_y()
        .child(account_dot(p.source_color, 6.0))
        .child(text(short_account_name(&p.source_email)).font(mono(size::XS)).color(i.muted))
        .child(icon(&ARROW_RIGHT, 12.0).color(i.accent));
    if let Some(c) = p.dest_color {
        route = route.child(account_dot(c, 6.0));
    }
    route = route.child(text(p.dest_label.clone()).font(mono(size::XS)).color(i.ink).truncate());
    let label_text = format!("{} to {}", p.status_label(), p.dest_label);
    let bar = match p.fraction() {
        Some(frac) => crate::ui::parts::progress(i, "copy-progress-bar", &label_text, frac, i.accent, crate::ui::parts::ProgressSize::Xs),
        None => crate::ui::parts::progress_indeterminate(i, "copy-progress-bar", 0.0, i.accent, crate::ui::parts::ProgressSize::Xs),
    };
    let body = col()
        .key("copy-progress")
        .role("status")
        .label(label_text)
        .w(440.0)
        .fill(i.surface)
        .border(1.0, i.border)
        .shadow(12.0, 32.0, i.shadow)
        .child(
            row()
                .h(40.0)
                .pl(14.0)
                .pr(12.0)
                .gap(10.0)
                .center_y()
                .child(crate::ui::parts::spinner("copy-progress-spin", crate::ui::parts::Spin::Sm, i.accent))
                .child(text(p.status_label()).font(sans(size::SM, 400.0)).color(i.emphasis))
                .child(route.grow(1.0).min_w(0.0)),
        )
        .child(bar)
        .enter(motion::rise(8.0), motion::PANE);
    Some(el().key("copy-progress-layer").pin(Some(0.0), None, Some(0.0), Some(40.0)).child(row().w_full().justify_center().child(body)))
}
