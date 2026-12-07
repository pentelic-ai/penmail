//! The 38 pt inbox toolbar: working sidebar toggle (`⌘\`), scoped search field, context mode /
//! compose button, and message actions.

use rune::{El, el, icon, row};

use crate::icons;
use crate::inbox_view::{Density, snooze_return_pill};
use crate::keys::Command;
use crate::motion;
use crate::state::{AppState, Folder};
use crate::theme::{Ink, mono, sans, size};
use crate::ui::parts::{icon_button, icon_button_active, kbd, label};
use crate::ui::search::{no_results_toolbar_right, search_input_key};
use crate::ui::tooltip;

use super::row::now;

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
    if s.has_bulk_selection() {
        let stats = s.bulk_summary_stats();
        let n = stats.total;
        let accts = stats.accounts.len();
        return format!(
            "Selection · {} thread{} · {} account{}",
            crate::inbox_view::format_thousands(n),
            if n == 1 { "" } else { "s" },
            accts,
            if accts == 1 { "" } else { "s" }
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

pub(super) fn toolbar(s: &AppState, i: &Ink, sb_w: f32, list_w: f32, reader_w: f32) -> El {
    let no_results = s.searching() && s.items.is_empty();
    let field = rune::text_input(&s.search, if no_results { mono(size::SM) } else { sans(size::SM, 400.0) })
        .single_line()
        .key("search")
        .label("Search mail")
        .placeholder(if list_w < 280.0 { "Search mail".into() } else { search_placeholder(s) }, i.muted)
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
        search = search.child(tooltip::keys(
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
            "Clear search",
            ["Esc"],
        ));
    } else {
        let search_cap = s.keymap.shortcut_string(Command::FocusSearch);
        search = search.child(if s.searching() { kbd(i, "esc") } else { kbd(i, &search_cap) });
    }

    let collapsed = s.inbox.sidebar_collapsed;
    let toggle_btn = tooltip::cmd_label(
        icon_button_active(
            i,
            "toggle-sidebar",
            if collapsed { "Expand sidebar" } else { "Toggle sidebar" },
            if collapsed { &icons::SIDEBAR_OPEN } else { &icons::SIDEBAR },
            collapsed,
        )
        .on_press(AppState::toggle_sidebar),
        &s.keymap,
        if collapsed { "Expand sidebar" } else { "Collapse sidebar" },
        Command::ToggleSidebar,
    );

    let list_action_btn = if s.inbox.is_bulk_active() {
        tooltip::cmd_label(
            icon_button_active(i, "toggle-bulk", "Exit bulk select", &icons::CHECK_SQUARE, true).on_press(AppState::toggle_bulk_mode),
            &s.keymap,
            "Exit bulk select",
            Command::ToggleSelect,
        )
    } else if s.inbox.merged_mode && s.folder == Folder::AllInboxes {
        tooltip::cmd_label(
            icon_button_active(i, "toggle-merge", "Merged conversations", &icons::GIT_MERGE, true).on_press(AppState::toggle_merged_mode),
            &s.keymap,
            Command::ToggleMerged.label(),
            Command::ToggleMerged,
        )
    } else if s.folder == Folder::NeedsReply || s.inbox.density == Density::Compact {
        tooltip::cmd(
            icon_button_active(i, "toggle-density", "Toggle compact density", &icons::LIST_DENSE, s.inbox.density == Density::Compact)
                .on_press(AppState::toggle_density),
            &s.keymap,
            Command::ToggleDensity,
        )
    } else {
        tooltip::cmd(
            icon_button(i, "compose", "New message", &icons::PEN).on_press_tx(AppState::open_new_message_tx),
            &s.keymap,
            Command::Compose,
        )
    };

    let left_and_list = if collapsed {
        // Unified left+list toolbar zone so macOS traffic lights stay unobstructed (`inbox-08`).
        row()
            .key("tb-left-collapsed")
            .w(sb_w + list_w)
            .h_full()
            .pl(80.0)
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
            .child(row().key("tb-sb").w(sb_w).h_full().center_y().justify_end().pr(8.0).child(toggle_btn))
            .child(
                row()
                    .key("tb-list")
                    .w(list_w)
                    .h_full()
                    .pl(if list_w < 280.0 { 10.0 } else { 16.0 })
                    .pr(if list_w < 280.0 { 8.0 } else { 12.0 })
                    .gap(6.0)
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
        let full = reader_context_label(s);
        if reader_w < 430.0 { full.strip_prefix("Thread · ").unwrap_or(&full).to_owned() } else { full }
    };

    let bulk_on = s.has_bulk_selection();
    let mut ctx_lbl = label(thread_label, i.muted).key("tb-ctx-label").grow(1.0).truncate();
    if !sync_mode && !zero_mode && !bulk_on && s.selected_item().is_some_and(|it| it.thread_count > 1) {
        ctx_lbl = tooltip::cmd(ctx_lbl, &s.keymap, Command::ToggleExpandThread);
        ctx_lbl = tooltip::cmd_row(ctx_lbl, &s.keymap, Command::NextThreadMessage);
        ctx_lbl = tooltip::cmd_row(ctx_lbl, &s.keymap, Command::PrevThreadMessage);
    }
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
        .child(ctx_lbl);
    if sync_mode {
        right_bar = right_bar.child(
            icon_button_active(i, "reader-overflow", "More actions", &icons::ELLIPSIS, s.reader.overflow_open)
                .on_press(|s: &mut AppState| s.reader.overflow_open = !s.reader.overflow_open),
        );
    } else if zero_mode {
        right_bar = right_bar
            .child(tooltip::cmd(
                icon_button(i, "sync-all", "Sync all", &icons::REFRESH).on_press(AppState::sync_all_accounts),
                &s.keymap,
                Command::SyncAll,
            ))
            .child(el().w(1.0).h(16.0).mx(6.0).fill(i.border))
            .child(
                icon_button_active(i, "reader-overflow", "More actions", &icons::ELLIPSIS, s.reader.overflow_open)
                    .on_press(|s: &mut AppState| s.reader.overflow_open = !s.reader.overflow_open),
            );
    } else {
        let has_msg = bulk_on || s.selected_item().is_some();
        let act = |btn: El, cmd: Command| -> El {
            if has_msg { tooltip::cmd(btn, &s.keymap, cmd) } else { tooltip::disabled(btn, "Select a message first") }
        };
        let act_label = |btn: El, lbl: &str, cmd: Command| -> El {
            if has_msg { tooltip::cmd_label(btn, &s.keymap, lbl, cmd) } else { tooltip::disabled(btn, "Select a message first") }
        };
        let compact_tb = reader_w < 430.0;
        if !bulk_on {
            right_bar = right_bar.child(act(
                icon_button(i, "reply", "Reply", &icons::REPLY).on_press(|s: &mut AppState| s.open_answer(pm_core::DraftKind::Reply)),
                Command::Reply,
            ));
            if !compact_tb {
                right_bar = right_bar
                    .child(act(
                        icon_button(i, "reply-all", "Reply all", &icons::REPLY_ALL)
                            .on_press(|s: &mut AppState| s.open_answer(pm_core::DraftKind::ReplyAll)),
                        Command::ReplyAll,
                    ))
                    .child(act(
                        icon_button(i, "forward", "Forward", &icons::FORWARD)
                            .on_press(|s: &mut AppState| s.open_answer(pm_core::DraftKind::Forward)),
                        Command::Forward,
                    ));
            }
            right_bar = right_bar.child(el().key("tb-div").w(1.0).h(16.0).mx(if compact_tb { 3.0 } else { 6.0 }).fill(i.border));
        }
        let mut archive_btn = act(icon_button(i, "archive", "Archive", &icons::ARCHIVE).on_press(AppState::archive), Command::Archive);
        if s.inbox.forced_tooltip == Some("archive") {
            archive_btn = archive_btn.fill(i.hover).help_open(true);
        }
        let is_unread = if bulk_on { s.bulk_summary_stats().any_unread } else { s.selected_item().is_some_and(|it| !it.meta.flags.seen) };
        let unread_tip = if is_unread { "Mark read" } else { "Mark unread" };
        let reading_tip = if s.reader.reading_mode.is_some() { "Exit reading mode" } else { Command::ToggleReadingMode.label() };
        right_bar = right_bar.child(archive_btn).child(snooze_button(s, i, snooze_active, has_msg)).child(star_button(s, i, has_msg));
        if !compact_tb {
            right_bar = right_bar
                .child(act_label(
                    icon_button(i, "unread", "Mark unread", &icons::MAIL).on_press(AppState::toggle_read),
                    unread_tip,
                    Command::ToggleRead,
                ))
                .child(act(icon_button(i, "move", "Move to", &icons::FOLDER).on_press(AppState::open_move), Command::Move));
        }
        if !s.selected_is_gmail_trash() {
            let trash_lbl = if s.selected_mailbox_role() == Some(pm_core::MailboxRole::Trash) { "Delete forever" } else { "Delete" };
            right_bar = right_bar.child(act_label(
                icon_button(i, "trash", trash_lbl, &icons::TRASH).on_press(AppState::delete),
                trash_lbl,
                Command::Delete,
            ));
        }
        right_bar = right_bar
            .children(crate::ui::ai::toolbar_button(s, i))
            .child(el().w(1.0).h(16.0).mx(if compact_tb { 3.0 } else { 6.0 }).fill(i.border));
        if !compact_tb {
            right_bar = right_bar.child(act_label(
                icon_button_active(i, "reading-mode", "Reading mode", &icons::BOOK_OPEN, s.reader.reading_mode.is_some())
                    .on_press(AppState::toggle_reading_mode),
                reading_tip,
                Command::ToggleReadingMode,
            ));
        }
        right_bar = right_bar.child(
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

fn star_button(s: &AppState, i: &Ink, has_msg: bool) -> El {
    let on = if s.has_bulk_selection() {
        !s.bulk_summary_stats().any_unstarred
    } else {
        s.selected_item().is_some_and(|it| it.meta.flags.flagged)
    };
    let lbl = if on { "Unstar" } else { "Star" };
    let b = row()
        .key("star")
        .role("button")
        .label(lbl)
        .focusable(true)
        .size(28.0, 28.0)
        .center()
        .hover_fill(i.hover)
        .on_press(AppState::toggle_star)
        .press_scale(0.94)
        .press_motion(motion::out(motion::FAST), motion::out(motion::FAST))
        .child(star_glyph(s, i, on));
    if has_msg { tooltip::cmd_label(b, &s.keymap, lbl, Command::ToggleStar) } else { tooltip::disabled(b, "Select a message first") }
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
fn snooze_button(s: &AppState, i: &Ink, active: bool, has_msg: bool) -> El {
    let b = icon_button_active(i, "snooze", "Snooze", &icons::CLOCK, active).on_press(AppState::open_snooze);
    let b = if has_msg { tooltip::cmd(b, &s.keymap, Command::Snooze) } else { tooltip::disabled(b, "Select a message first") };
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
