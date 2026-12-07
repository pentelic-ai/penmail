//! On-device AI views: reader summary card and quick-reply chips (`reading-07`), morning
//! briefing paragraph (into A's `inbox-09` card), and the toolbar summary toggle. The Settings ->
//! Privacy switch is E's row, shown only where FoundationModels is available.
//!
//! Every function returns `None` or an empty `Vec` whenever Apple FoundationModels is unavailable
//! on this Mac (or turned off in Settings -> Privacy): zero nag, zero empty placeholders.

use rune::{El, col, el, icon, row, text};

use crate::ai::ThreadSummaryState;
use crate::icons;
use crate::keys::Command;
use crate::motion::{self, Enter};
use crate::state::AppState;
use crate::theme::{Ink, mono, sans, size};
use crate::ui::parts::{self, icon_button_active, kbd, label};
use crate::ui::tooltip;

/// Toolbar icon button to toggle the on-device summary card (`reading-07`). Hidden when unavailable.
pub fn toolbar_button(s: &AppState, i: &Ink) -> Option<El> {
    if !s.ai.active() {
        return None;
    }
    let has_msg = !s.inbox.bulk_selected.is_empty() || s.selected_item().is_some();
    let tip_lbl = if s.ai.summary_open { "Hide on-device summary" } else { Command::ToggleSummary.label() };
    let mut btn = icon_button_active(i, "toggle-summary", "Toggle on-device summary", &icons::ALIGN_LEFT, s.ai.summary_open).on_press(
        |s: &mut AppState| {
            s.toggle_ai_summary();
        },
    );
    if s.ai.summary_open {
        btn = btn.border(1.0, i.accent);
    }
    let btn = if has_msg {
        tooltip::cmd_label(btn, &s.keymap, tip_lbl, Command::ToggleSummary)
    } else {
        tooltip::disabled(btn, "Select a message first")
    };
    Some(btn)
}

/// Collapsible on-device thread summary card placed directly below the reader route bar (`reading-07`).
pub fn summary_card(s: &AppState, i: &Ink) -> Option<El> {
    if !s.ai.active() || !s.ai.summary_open {
        return None;
    }
    let item = s.selected_item()?;
    let state = s.ai.summary_for(&item.meta.id)?;
    if matches!(state, ThreadSummaryState::Failed) {
        return None;
    }
    let collapsed = s.ai.summary_collapsed;
    let chev = if collapsed { &icons::CHEVRON_RIGHT } else { &icons::CHEVRON_DOWN };
    let mut header = row()
        .key("ai-summary-toggle")
        .role("button")
        .label(if collapsed { "Expand thread summary" } else { "Collapse thread summary" })
        .help(if collapsed { "Expand on-device summary" } else { "Collapse on-device summary" })
        .focusable(true)
        .w_full()
        .py(7.0)
        .px(12.0)
        .gap(8.0)
        .center_y()
        .fill(i.subtle)
        .hover_fill(i.hover)
        .on_press(AppState::toggle_ai_summary_collapsed)
        .child(icon(chev, 14.0).color(i.emphasis))
        .child(label("Summary", i.ink));
    if item.thread_count > 1 {
        header = header.child(text(format!("· {} messages", item.thread_count)).font(mono(size::XS)).color(i.muted));
    }
    header = header.child(el().grow(1.0)).child(
        row()
            .gap(6.0)
            .center_y()
            .child(icon(&icons::CPU, 13.0).color(i.muted))
            .child(text("Generated on this Mac").font(mono(size::XS)).color(i.muted)),
    );
    if !collapsed {
        header = header.border_sides([0.0, 0.0, 1.0, 0.0], i.border);
    }

    let mut card = col().w_full().fill(i.bg).border_sides([1.0, 1.0, 1.0, 2.0], i.border).border_layout().child(header);

    if !collapsed {
        match state {
            ThreadSummaryState::Loading => {
                card = card.child(
                    row()
                        .key("ai-summary-loading")
                        .w_full()
                        .py(9.0)
                        .px(12.0)
                        .gap(8.0)
                        .center_y()
                        .child(parts::spinner("ai-sum-spin", parts::Spin::Sm, i.muted))
                        .child(text("Summarizing on this Mac...").font(mono(size::XS)).color(i.muted)),
                );
            }
            ThreadSummaryState::Ready(sum) => {
                let mut list = col().key("ai-summary-bullets").w_full().py(9.0).px(12.0).gap(5.0);
                for b in &sum.bullets {
                    list = list.child(
                        row()
                            .w_full()
                            .gap(8.0)
                            .child(text("-").font(mono(size::XS).lh(19.0)).color(i.muted).w(10.0))
                            .child(text(b.clone()).font(sans(size::SM, 400.0).lh(19.0)).color(i.emphasis).grow(1.0).min_w(0.0).wrap()),
                    );
                }
                card = card.child(list);
            }
            ThreadSummaryState::Failed => {}
        }
    }

    // Full-height 2 pt left accent rule over the 2 pt left border inset, matching
    // `.sum-card { border: 1px solid var(--color-border); border-left: 2px solid var(--color-border-strong) }`.
    Some(
        col()
            .key(format!("ai-summary-{}", item.meta.id.as_str()))
            .role("region")
            .label("On-device thread summary")
            .w_full()
            .mt(10.0)
            // `sumin` (reading-07): drops 3 pt into place and fades in over `--dur-pane`.
            .enter(motion::rise(-3.0), motion::PANE)
            .child(card)
            .child(el().pin(Some(0.0), Some(0.0), None, Some(0.0)).w(2.0).fill(i.border_strong)),
    )
}

/// Three equal-width quick-reply ghost chips pinned to the bottom of the reading pane (`reading-07`).
pub fn quick_replies(s: &AppState, i: &Ink) -> Option<El> {
    if !s.ai.active() || !s.ai.summary_open {
        return None;
    }
    let item = s.selected_item()?;
    let sum = s.ai.ready_summary(&item.meta.id)?;
    if sum.quick_replies.is_empty() {
        return None;
    }

    let mut chips = row().w_full().gap(8.0);
    for (idx, reply) in sum.quick_replies.iter().take(3).enumerate() {
        let num = idx + 1;
        chips = chips.child(
            row()
                .key(format!("ai-quick-reply-{num}"))
                .role("button")
                .label(format!("Quick reply {num}: {reply}"))
                .focusable(true)
                .grow(1.0)
                .min_w(0.0)
                .h(30.0)
                .pl(6.0)
                .pr(10.0)
                .gap(8.0)
                .center_y()
                .fill(rune::Color::TRANSPARENT)
                .hover_fill(i.hover)
                .border(1.0, i.border_strong)
                .press_scale(0.98)
                .press_motion(motion::out(motion::FAST), motion::out(motion::FAST))
                .on_press(move |s: &mut AppState| {
                    s.open_quick_reply(idx);
                })
                .child(kbd(i, &num.to_string()))
                .child(text(reply.clone()).font(sans(size::XS, 400.0)).color(i.emphasis).grow(1.0).min_w(0.0).truncate()),
        );
    }

    Some(
        col().key("ai-quick-replies").w_full().px(40.0).pt(6.0).pb(14.0).fill(i.surface).child(
            col()
                .w_full()
                .max_w(680.0)
                .child(
                    row()
                        .w_full()
                        .mb(6.0)
                        .justify_between()
                        .center_y()
                        .child(label("Quick reply", i.muted))
                        .child(text("Press 1-3 to insert").font(mono(size::XS)).color(i.muted)),
                )
                .child(chips),
        ),
    )
}
