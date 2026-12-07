//! Morning briefing hero card (`inbox-09-morning-briefing.html`): deterministic counts,
//! 2x3 per-account activity bars, quiet mailboxes footer, Dismiss (`D`) and Triage (`J`),
//! plus an explicit slot for Package I's on-device Apple FoundationModels summary.

use rune::{El, col, el, icon, row, text};

use crate::icons;
use crate::inbox_view::{BriefingSummary, compute_briefing};
use crate::motion::{self, Enter};
use crate::state::AppState;
use crate::theme::{Ink, mono, sans, size};
use crate::ui::parts::{account_dot, kbd, label};

pub(super) fn summary(s: &AppState) -> BriefingSummary {
    let first = s.first_name();
    let deploy_override = s.inbox.smart_counts.get(&pm_store::SmartView::DeploysAlerts).copied();
    compute_briefing(
        &first,
        &s.accounts,
        &s.items,
        &s.inbox.account_unreads,
        s.inbox.needs_reply_count,
        deploy_override,
        s.now_secs(),
        s.snooze_offset(),
        s.inbox.briefing_ai_slot.clone(),
    )
}

pub(super) fn card(s: &AppState, i: &Ink) -> El {
    let b = summary(s);
    let max_count = b.bars.iter().map(|bar| bar.count).max().unwrap_or(1).max(1);

    // Card header: sunrise icon + MORNING · Fri Dec 4 + Dismiss [D].
    let header = row()
        .w_full()
        .py(7.0)
        .px(12.0)
        .gap(6.0)
        .center_y()
        .fill(i.subtle)
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(icon(&icons::SUNRISE, 13.0).color(i.accent))
        .child(label("Morning", i.emphasis))
        .child(text(format!("· {}", b.date_label)).font(mono(size::XS)).color(i.muted))
        .child(el().grow(1.0))
        .child(
            row()
                .key("briefing-dismiss")
                .role("button")
                .label("Dismiss briefing")
                .focusable(true)
                .gap(6.0)
                .center_y()
                .on_press(AppState::dismiss_briefing)
                .child(text("Dismiss").font(mono(size::XS)).color(i.muted))
                .child(kbd(i, "D")),
        );

    // Digest headline + deterministic counts.
    let mut headline = col()
        .w_full()
        .pt(9.0)
        .px(12.0)
        .pb(8.0)
        .child(text(b.greeting.clone()).font(mono(size::BASE).tracking(-0.3)).color(i.ink).truncate())
        .child(
            col()
                .mt(3.0)
                .gap(2.0)
                .child(
                    row().gap(4.0).center_y().child(text(format!("{} new", b.total_new)).font(mono(size::XS)).color(i.emphasis)).child(
                        text(format!("across {} mailbox{}", b.active_mailboxes, if b.active_mailboxes == 1 { "" } else { "es" }))
                            .font(sans(size::XS, 400.0))
                            .color(i.muted),
                    ),
                )
                .child(
                    row()
                        .gap(6.0)
                        .center_y()
                        .child(
                            row()
                                .key("briefing-needs-reply")
                                .role("button")
                                .label("Needs reply")
                                .on_press(|s: &mut AppState| s.set_folder(crate::state::Folder::NeedsReply))
                                .child(text(format!("{} need a reply", b.needs_reply)).font(mono(size::XS)).color(i.accent)),
                        )
                        .child(text("·").font(sans(size::XS, 400.0)).color(i.muted))
                        .child(
                            row()
                                .key("briefing-alerts")
                                .role("button")
                                .label("Deploy alerts")
                                .on_press(|s: &mut AppState| {
                                    s.set_folder(crate::state::Folder::SmartView(pm_store::SmartView::DeploysAlerts))
                                })
                                .child(
                                    text(format!("{} deploy alert{}", b.deploy_alerts, if b.deploy_alerts == 1 { "" } else { "s" }))
                                        .font(mono(size::XS))
                                        .color(i.warning),
                                ),
                        ),
                ),
        );

    // 2x3 per-account mini bars grid (`bar-grow`).
    if !b.bars.is_empty() {
        let mut grid = col().w_full().mt(9.0).pt(8.0).gap(8.0).border_sides([1.0, 0.0, 0.0, 0.0], i.border);
        let bar_w = 158.0_f32;
        for chunk in b.bars.chunks(2) {
            let mut r = row().w_full().gap(18.0);
            for (ci, bar) in chunk.iter().enumerate() {
                let global_idx = b.bars.iter().position(|x| x.account == bar.account).unwrap_or(ci);
                let frac = (bar.count as f32 / max_count as f32).clamp(0.12, 1.0);
                let fill_color = if bar.warn {
                    i.warning
                } else if global_idx < 2 {
                    i.emphasis
                } else {
                    i.muted
                };
                let label_color = if global_idx < 2 { i.emphasis } else { i.text };
                let count_color = if bar.warn {
                    i.warning
                } else if bar.count <= 1 {
                    i.muted
                } else {
                    i.emphasis
                };
                let acct_id = bar.account.clone();
                let cell = col()
                    .key(format!("brief-bar-{}", bar.account))
                    .role("button")
                    .label(format!("{}, {} unread", bar.label, bar.count))
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(4.0)
                    .hover_fill(i.hover)
                    .on_press(move |s: &mut AppState| s.toggle_account_filter(acct_id.clone()))
                    .child(
                        row()
                            .w_full()
                            .gap(6.0)
                            .center_y()
                            .child(account_dot(bar.color, 6.0))
                            .child(text(bar.label.clone()).font(mono(size::XS)).color(label_color).grow(1.0).truncate())
                            .child(text(bar.count.to_string()).font(mono(size::XS)).color(count_color)),
                    )
                    .child(
                        row().w_full().h(3.0).fill(i.subtle).clip_soft(0.0).child(
                            el().key(format!("brief-fill-{}", bar.account))
                                .h_full()
                                .w(bar_w * frac)
                                .fill(fill_color)
                                .frame_motion(motion::spring(0.46)),
                        ),
                    );
                r = r.child(cell);
            }
            if chunk.len() == 1 {
                r = r.child(el().grow(1.0));
            }
            grid = grid.child(r);
        }
        headline = headline.child(grid);
    }

    // Package I's on-device paragraph (Apple FoundationModels), between the bars and the footer
    // so the deterministic counts never move when it lands. Absent where AI isn't available.
    if let Some(ai_text) = &b.ai_summary {
        headline = headline.child(
            col()
                .key("briefing-ai-slot")
                .w_full()
                .mt(9.0)
                .pt(8.0)
                .gap(4.0)
                .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
                .enter(motion::rise(4.0), motion::PANE)
                .child(
                    row()
                        .gap(5.0)
                        .center_y()
                        .child(icon(&icons::CPU, 12.0).color(i.muted))
                        .child(text("Generated on this Mac").font(mono(size::XS)).color(i.muted)),
                )
                .child(text(ai_text.clone()).font(sans(size::XS, 400.0).lh(17.0)).color(i.emphasis).wrap()),
        );
    }

    // Card triage shortcut footer.
    let quiet_text = if b.quiet_count == 0 {
        "all mailboxes active".to_owned()
    } else {
        let preview: Vec<&str> = b.quiet_names.iter().take(2).map(String::as_str).collect();
        format!("{} mailbox{} quiet ({})", b.quiet_count, if b.quiet_count == 1 { "" } else { "es" }, preview.join(", "))
    };
    let footer = row()
        .w_full()
        .h(28.0)
        .px(12.0)
        .gap(10.0)
        .center_y()
        .justify_between()
        .fill(i.subtle)
        .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
        .child(text(quiet_text).font(mono(size::XS)).color(i.muted).truncate())
        .child(
            row()
                .key("briefing-triage")
                .role("button")
                .label("Triage")
                .focusable(true)
                .gap(6.0)
                .center_y()
                .on_press(|s: &mut AppState| {
                    let vis = s.visible();
                    if let Some(&first) = vis.first() {
                        s.select(first);
                    }
                })
                .child(text("Triage").font(mono(size::XS)).color(i.emphasis))
                .child(kbd(i, "J")),
        );

    col()
        .key("morning-briefing")
        .w_full()
        .pt(8.0)
        .px(12.0)
        .pb(2.0)
        .enter(motion::rise(-6.0), 0.28)
        .child(col().w_full().fill(i.bg).border(1.0, i.border_strong).child(header).child(headline).child(footer))
}
