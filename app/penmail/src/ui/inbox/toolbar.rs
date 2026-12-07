//! The 38 pt inbox toolbar: working sidebar toggle (`⌘\`), scoped search field, context mode /
//! compose button, and message actions.

use std::collections::HashSet;

use rune::{El, el, icon, row};

use crate::icons;
use crate::inbox_view::{Density, snooze_return_pill};
use crate::motion;
use crate::state::{AppState, Folder};
use crate::theme::{Ink, mono, sans, size};
use crate::ui::parts::{icon_button, icon_button_active, kbd, label};
use crate::ui::search::{no_results_toolbar_right, search_input_key};

use super::row::now;
use super::{LIST_W, RAIL_W, SIDEBAR_W};

fn search_placeholder(s: &AppState) -> String {
    let n = s.accounts.len();
    if crate::onboarding::sync_panel_visible(s) {
        return format!("Indexing {n} mailbox{}…", if n == 1 { "" } else { "es" });
    }
    if !s.sys.network_online {
        return "Search local cache".into();
    }
    if !s.inbox.account_filter.is_empty() {
        let k = s.inbox.account_filter.len();
        return format!("Search {k} filtered mailbox{}", if k == 1 { "" } else { "es" });
    }
    match &s.folder {
        Folder::NeedsReply => "Filter Needs reply".into(),
        Folder::Snoozed => "Search snoozed threads".into(),
        Folder::Starred => "Search Starred".into(),
        Folder::Mailbox { name, .. } => format!("Search folder:{name}"),
        Folder::SmartView(sv) => format!("Search {}", sv.title()),
        _ => format!("Search all {n} mailbox{}", if n == 1 { "" } else { "es" }),
    }
}

fn reader_context_label(s: &AppState) -> String {
    // F: Outbox and a reply queued offline under the open thread (`states-03`).
    if s.folder == Folder::Outbox {
        let q = s.sys.outbox_count();
        return if q == 0 { "Outbox".into() } else { format!("Outbox · {q} message{}", if q == 1 { "" } else { "s" }) };
    }
    if let Some(it) = s.selected_item()
        && s.sys.queued_reply_for(&it.meta.id).is_some()
    {
        return format!("Thread · {} messages (1 queued)", it.thread_count + 1);
    }
    if !s.inbox.bulk_selected.is_empty() {
        let n = s.inbox.bulk_selected.len();
        let accts: HashSet<&pm_core::AccountId> =
            s.items.iter().filter(|it| s.inbox.is_checked(&it.meta.id)).map(|it| &it.meta.account).collect();
        return format!(
            "Selection · {n} thread{} · {} account{}",
            if n == 1 { "" } else { "s" },
            accts.len(),
            if accts.len() == 1 { "" } else { "s" }
        );
    }
    if let Some(l) = &s.reader.toolbar_label_override {
        return l.clone();
    }
    if let Folder::Mailbox { account, name, .. } = &s.folder {
        let acct_lbl = s.account(account).map(|a| a.label()).unwrap_or("Mailbox");
        let n = s.selected_item().map(|it| it.thread_count).unwrap_or(s.items.len() as u32);
        return format!("{acct_lbl} / {name} · {n} message{}", if n == 1 { "" } else { "s" });
    }
    if s.folder == Folder::NeedsReply {
        let vis = s.visible();
        let pos = s.selected.and_then(|sel| vis.iter().position(|&v| v == sel)).map(|p| p + 1).unwrap_or(0);
        return format!("Needs reply · {pos} of {}", vis.len());
    }
    if s.folder == Folder::Snoozed
        && let Some(it) = s.selected_item()
        && let Some(&until) = s.inbox.snoozed_until.get(&it.meta.id)
    {
        return format!("Snoozed · {}", snooze_return_pill(until, now(s), s.snooze_offset()));
    }
    if s.folder == Folder::SmartView(pm_store::SmartView::FollowUps) {
        let selected = s
            .inbox
            .selected_follow_up
            .as_deref()
            .and_then(|id| s.inbox.follow_ups.iter().find(|f| f.id == id))
            .or_else(|| s.inbox.follow_ups.first());
        return match selected {
            Some(f) if f.triggered || f.remind_at <= now(s) => "Follow-up · due".into(),
            Some(_) => "Follow-up · waiting".into(),
            None => "Follow-ups".into(),
        };
    }
    if s.inbox.merged_mode
        && let Some(it) = s.selected_item()
        && let Some(conv) = s.inbox.merged_info.get(&it.meta.id)
        && conv.is_cross_account()
    {
        return format!("Conversation · {} messages · {} mailboxes", conv.item.thread_count, conv.accounts.len());
    }
    if let Some(it) = s.selected_item() {
        let own: Vec<String> = s.accounts.iter().map(|a| a.email.clone()).collect();
        if pm_store::matches_smart_view(pm_store::SmartView::DeploysAlerts, it, &own) {
            return format!("Deploy alert · {} message{}", it.thread_count.max(1), if it.thread_count <= 1 { "" } else { "s" });
        }
    }
    let thread = s.selected_item().map(|it| it.thread_count).unwrap_or(0);
    match thread {
        0 => String::new(),
        1 => "Message".into(),
        n => format!("Thread · {n} messages"),
    }
}

pub(super) fn toolbar(s: &AppState, i: &Ink) -> El {
    let no_results = s.searching() && s.items.is_empty();
    let field = rune::text_input(&s.search, if no_results { mono(size::SM) } else { sans(size::SM, 400.0) })
        .single_line()
        .key("search")
        .label("Search mail")
        .placeholder(search_placeholder(s), i.icon)
        .caret_color(i.accent)
        .color(i.ink)
        .grow(1.0)
        .min_w(0.0)
        .on_edit(|s: &mut AppState| &mut s.search)
        .on_input_key(search_input_key);
    let mut search = row()
        .key("search-box")
        .grow(1.0)
        .min_w(0.0)
        .h(26.0)
        .px(8.0)
        .gap(8.0)
        .center_y()
        .fill(i.subtle)
        .border(1.0, if s.searching() { i.accent } else { i.border })
        .child(icon(&icons::SEARCH, 14.0).color(if s.searching() { i.accent } else { i.icon }))
        .child(field);
    if no_results {
        search = search.child(
            row()
                .key("search-clear")
                .role("button")
                .label("Clear search")
                .focusable(true)
                .size(18.0, 18.0)
                .center()
                .hover_fill(i.hover)
                .on_press(AppState::close_search)
                .child(icon(&icons::CLOSE, 12.0).color(i.muted)),
        );
    } else {
        search = search.child(if s.searching() { kbd(i, "esc") } else { kbd(i, "/") });
    }

    let collapsed = s.inbox.sidebar_collapsed;
    let toggle_btn = icon_button_active(
        i,
        "toggle-sidebar",
        if collapsed { "Expand sidebar" } else { "Toggle sidebar" },
        if collapsed { &icons::SIDEBAR_OPEN } else { &icons::SIDEBAR },
        collapsed,
    )
    .help(if collapsed { "Expand sidebar (⌘\\)" } else { "Collapse sidebar (⌘\\)" })
    .on_press(AppState::toggle_sidebar);

    let list_action_btn = if s.inbox.bulk_mode || !s.inbox.bulk_selected.is_empty() {
        icon_button_active(i, "toggle-bulk", "Exit bulk select", &icons::CHECK_SQUARE, true).on_press(AppState::toggle_bulk_mode)
    } else if s.inbox.merged_mode && s.folder == Folder::AllInboxes {
        icon_button_active(i, "toggle-merge", "Merged conversations", &icons::GIT_MERGE, true).on_press(AppState::toggle_merged_mode)
    } else if s.folder == Folder::NeedsReply || s.inbox.density == Density::Compact {
        icon_button_active(i, "toggle-density", "Toggle compact density", &icons::LIST_DENSE, s.inbox.density == Density::Compact)
            .on_press(AppState::toggle_density)
    } else {
        icon_button(i, "compose", "New message", &icons::PEN).on_press_tx(AppState::open_new_message_tx)
    };

    let left_and_list = if collapsed {
        // Unified 456 pt (56 + 400) left+list toolbar zone so macOS traffic lights stay unobstructed (`inbox-08`).
        row()
            .key("tb-left-collapsed")
            .w(RAIL_W + LIST_W)
            .h_full()
            .pl(78.0)
            .pr(12.0)
            .gap(8.0)
            .center_y()
            .child(toggle_btn)
            .child(search)
            .child(list_action_btn)
    } else {
        row()
            .key("tb-left-expanded")
            .h_full()
            .child(row().key("tb-sb").w(SIDEBAR_W).h_full().center_y().justify_end().pr(8.0).child(toggle_btn))
            .child(
                row()
                    .key("tb-list")
                    .w(LIST_W)
                    .h_full()
                    .pl(16.0)
                    .pr(12.0)
                    .gap(8.0)
                    .center_y()
                    .border_sides([0.0, 0.0, 0.0, 1.0], i.border)
                    .child(search)
                    .child(list_action_btn),
            )
    };

    let sync_mode = crate::onboarding::sync_panel_visible(s);
    let zero_mode = crate::onboarding::zero_visible(s) && !s.accounts.is_empty();
    let snooze_active = s.folder == Folder::Snoozed || s.sheet == Some(crate::state::Sheet::Snooze);
    let thread_label = if sync_mode {
        let sum = crate::onboarding::sync_summary(s);
        format!("Initial sync · {} messages", crate::onboarding::thousands(sum.indexed))
    } else if zero_mode {
        "All Inboxes · 0 messages".into()
    } else {
        reader_context_label(s)
    };

    let bulk_on = !s.inbox.bulk_selected.is_empty();
    let mut right_bar = row()
        .key("tb-reader")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .pl(16.0)
        .pr(12.0)
        .gap(if sync_mode { 8.0 } else { 2.0 })
        .center_y()
        .border_sides([0.0, 0.0, 0.0, 1.0], i.border)
        .children(
            (sync_mode && !s.onboarding.backfill_paused)
                .then(|| crate::ui::parts::spinner("tb-sync-spin", crate::ui::parts::Spin::Sm, i.muted)),
        )
        .child(label(thread_label, i.muted).key("tb-ctx-label").grow(1.0).truncate());
    if sync_mode {
        right_bar = right_bar.child(
            icon_button_active(i, "reader-overflow", "More actions", &icons::ELLIPSIS, s.reader.overflow_open)
                .on_press(|s: &mut AppState| s.reader.overflow_open = !s.reader.overflow_open),
        );
    } else if zero_mode {
        right_bar = right_bar
            .child(icon_button(i, "sync-all", "Sync all", &icons::REFRESH).on_press(|s: &mut AppState| {
                if !s.sample {
                    crate::worker::sync_all_accounts();
                }
            }))
            .child(el().w(1.0).h(16.0).mx(6.0).fill(i.border))
            .child(
                icon_button_active(i, "reader-overflow", "More actions", &icons::ELLIPSIS, s.reader.overflow_open)
                    .on_press(|s: &mut AppState| s.reader.overflow_open = !s.reader.overflow_open),
            );
    } else {
        if !bulk_on {
            right_bar = right_bar
                .child(
                    icon_button(i, "reply", "Reply", &icons::REPLY).on_press(|s: &mut AppState| s.open_answer(pm_core::DraftKind::Reply)),
                )
                .child(
                    icon_button(i, "reply-all", "Reply all", &icons::REPLY_ALL)
                        .on_press(|s: &mut AppState| s.open_answer(pm_core::DraftKind::ReplyAll)),
                )
                .child(
                    icon_button(i, "forward", "Forward", &icons::FORWARD)
                        .on_press(|s: &mut AppState| s.open_answer(pm_core::DraftKind::Forward)),
                )
                .child(el().key("tb-div").w(1.0).h(16.0).mx(6.0).fill(i.border));
        }
        right_bar = right_bar
            .child(icon_button(i, "archive", "Archive", &icons::ARCHIVE).on_press(AppState::archive))
            .child(snooze_button(s, i, snooze_active))
            .child(star_button(s, i))
            .child(icon_button(i, "unread", "Mark unread", &icons::MAIL).on_press(AppState::toggle_read))
            .child(icon_button(i, "move", "Move to", &icons::FOLDER).on_press(AppState::open_move))
            .child(icon_button(i, "trash", "Delete", &icons::TRASH).on_press(AppState::delete))
            .children(crate::ui::ai::toolbar_button(s, i))
            .child(el().w(1.0).h(16.0).mx(6.0).fill(i.border))
            .child(
                icon_button_active(i, "reading-mode", "Reading mode", &icons::BOOK_OPEN, s.reader.reading_mode.is_some())
                    .on_press(AppState::toggle_reading_mode),
            )
            .child(
                icon_button_active(i, "reader-overflow", "More message actions", &icons::ELLIPSIS, s.reader.overflow_open)
                    .on_press(|s: &mut AppState| s.reader.overflow_open = !s.reader.overflow_open),
            );
    }

    row()
        .key("toolbar")
        .h(38.0)
        .w_full()
        .fill(i.bg)
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .window_drag()
        .child(left_and_list)
        .child(if no_results { no_results_toolbar_right(s, i) } else { right_bar })
}

fn star_button(s: &AppState, i: &Ink) -> El {
    let on = s.selected_item().is_some_and(|it| it.meta.flags.flagged);
    row()
        .key("star")
        .role("button")
        .label(if on { "Unstar" } else { "Star" })
        .focusable(true)
        .size(28.0, 28.0)
        .center()
        .hover_fill(i.hover)
        .on_press(AppState::toggle_star)
        .press_scale(0.94)
        .press_motion(motion::out(motion::FAST), motion::out(motion::FAST))
        .child(star_glyph(s, i, on))
}

/// The toolbar star: pops with its rays when starred (`star-pop`), settles flat when unstarred.
fn star_glyph(s: &AppState, i: &Ink, on: bool) -> El {
    let fx = s.selected_item().and_then(|it| s.fx.star_for(&it.meta.id));
    match fx {
        Some((true, n)) if on => super::row::star(i, 16.0, Some(n)),
        Some((false, n)) => motion::once(el().key(format!("unstar-{n}")).child(icon(&icons::STAR, 16.0).color(i.muted)), motion::STAR_OFF),
        _ => icon(&icons::STAR, 16.0).color(if on { i.warning } else { i.muted }),
    }
}

/// The toolbar clock: pops 1.12× with a ring as a snoozed row arrives (`snz-clock`, `snz-ring`).
fn snooze_button(s: &AppState, i: &Ink, active: bool) -> El {
    let b = icon_button_active(i, "snooze", "Snooze", &icons::CLOCK, active).on_press(AppState::open_snooze);
    let n = s.fx.snooze;
    if n == 0 {
        return b;
    }
    let ring = el()
        .key(format!("snooze-ring-{n}"))
        .pin(Some(2.0), Some(2.0), Some(2.0), Some(2.0))
        .radius(12.0)
        .border(1.0, i.accent)
        .sequence(rune::Sequence::new(motion::CLOCK_RING));
    // The pop plays on a wrapper keyed by the snooze, so the button keeps the key the picker
    // anchors to.
    motion::once(el().key(format!("snooze-pop-{n}")).child(b.child(ring)), motion::CLOCK_POP).motion_intent(rune::MotionIntent::BOUNCE)
}
