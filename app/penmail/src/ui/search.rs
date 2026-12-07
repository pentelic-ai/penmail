//! Search surfaces for Package D:
//! - `command-03-search`: dedicated 3-column Search workspace (Facets, Grouped Results, Preview)
//! - `command-04-search-suggest`: 2-column Search Suggestions (Recent, Saved, Scope, Operator Reference)
//! - `states-07-search-no-results`: zero-result recovery pane + inline Did-You-Mean strip

use std::ops::Range;

use pm_core::{AccountId, DraftKind};
use pm_store::ListItem;
use pm_store::query;
use rune::{Color, El, Key, KeyEvent, ScrollSpec, Tx, col, el, icon, row, text, text_input};

use crate::icons;
use crate::keys::Command;
use crate::motion::{self, Enter};
use crate::search::{SearchFacet, thousands_u64};
use crate::state::AppState;
use crate::theme::{Ink, account_hue, mono, sans, size};
use crate::ui::cmd_parts::{self, cmd_facet_row, cmd_query_chip, highlighted_text, kbd_cap, query_syntax_text, term_highlight_ranges};
use crate::ui::inbox::{now as inbox_now, short_time};
use crate::ui::parts::{self, ProviderBadgeSize, Size, Tone, account_dot, avatar, button, chip, icon_button, kbd, label, provider_badge};
use crate::ui::tooltip;

/// Keys inside the search bar across Suggest, Results and No-Results.
pub fn search_input_key(s: &mut AppState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let empty = s.search.text.trim().is_empty();
    if ev.is_command('s') {
        s.save_current_search();
        return true;
    }
    // ⌥1..⌥4 runs saved searches 1..4 directly from the search input.
    if ev.mods.alt
        && !ev.mods.cmd
        && let Key::Text(t) = &ev.key
        && let Ok(n @ 1..=4) = t.parse::<usize>()
        && let Some(saved) = s.search_ui.saved.get(n - 1).cloned()
    {
        s.search_for(&saved.query);
        return true;
    }
    // ⌘1..⌘8 in Suggest mode inserts `account:<email> ` into the search bar.
    if empty
        && ev.mods.cmd
        && !ev.mods.shift
        && let Key::Command(ch) = ev.key
        && ('1'..='8').contains(&ch)
    {
        let idx = (ch as u8 - b'1') as usize;
        if let Some(a) = s.accounts.get(idx) {
            s.search_for(&format!("account:{} ", a.email));
            return true;
        }
    }
    match ev.key {
        Key::Escape => {
            s.close_search();
            tx.blur();
            true
        }
        Key::Tab => {
            if let Some(completed) = query::autocomplete_operator(&s.search.text) {
                s.search = rune::TextEdit::new(completed);
                s.run_search();
            }
            true
        }
        Key::Backspace if ev.mods.cmd && empty => {
            let idx = s.search_ui.suggest_selected;
            s.remove_recent_search(idx);
            true
        }
        Key::Down => {
            if empty {
                let total = s.search_ui.recent.len() + s.search_ui.saved.len();
                if total > 0 {
                    s.search_ui.suggest_selected = (s.search_ui.suggest_selected + 1) % total;
                }
            } else if !s.items.is_empty() {
                let next = s.selected.map(|n| (n + 1).min(s.items.len() - 1)).unwrap_or(0);
                s.select(next);
            }
            true
        }
        Key::Up => {
            if empty {
                let total = s.search_ui.recent.len() + s.search_ui.saved.len();
                if total > 0 {
                    s.search_ui.suggest_selected = (s.search_ui.suggest_selected + total - 1) % total;
                }
            } else if !s.items.is_empty() {
                let prev = s.selected.map(|n| n.saturating_sub(1)).unwrap_or(0);
                s.select(prev);
            }
            true
        }
        Key::Enter => {
            if empty {
                if let Some(q) = s.search_ui.selected_suggestion_query() {
                    s.search_for(&q);
                }
            } else if s.items.is_empty() {
                if let Some(sug) = s.search_ui.did_you_mean.clone() {
                    s.search_ui.scope_account = None;
                    s.search_ui.inbox_only = false;
                    s.search_for(&sug.query);
                }
            } else {
                s.commit_recent_search();
                if let Some(it) = s.selected_item().or(s.items.first()) {
                    let id = format!("srow-{}", it.meta.id);
                    if s.selected.is_none() {
                        s.select(0);
                    }
                    tx.focus(id, true);
                }
            }
            true
        }
        _ => false,
    }
}

/// Full-window Search view: dispatches between `command-04` (Search Suggest when empty) and
/// `command-03` (3-column Search Workspace when results exist).
pub fn workspace(s: &AppState, i: &Ink) -> El {
    if s.search.text.trim().is_empty() { suggest_screen(s, i) } else { results_screen(s, i) }
}

// ───────────────────────────── command-04 Search Suggest ─────────────────────────────

fn suggest_screen(s: &AppState, i: &Ink) -> El {
    let n_acc = s.accounts.len();
    let titlebar = row()
        .key("toolbar")
        .h(38.0)
        .w_full()
        .fill(i.bg)
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .window_drag()
        .child(row().w(240.0).h_full().center_y().justify_end().pr(8.0).child(tooltip::cmd(
            icon_button(i, "toggle-sidebar", "Toggle sidebar", &icons::SIDEBAR),
            &s.keymap,
            Command::ToggleSidebar,
        )))
        .child(
            row()
                .grow(1.0)
                .h_full()
                .pl(16.0)
                .pr(12.0)
                .gap(10.0)
                .center_y()
                .border_sides([0.0, 0.0, 0.0, 1.0], i.border)
                .child(icon(&icons::SEARCH, 14.0).color(i.accent))
                .child(label("Search", i.emphasis))
                .child(label(format!("· All {n_acc} mailbox{}", if n_acc == 1 { "" } else { "es" }), i.muted))
                .child(el().grow(1.0))
                .child(tooltip::cmd(
                    icon_button(i, "search-close", "Close search", &icons::CLOSE).on_press(AppState::close_search),
                    &s.keymap,
                    Command::CloseSearch,
                )),
        );

    let input = text_input(&s.search, sans(size::BASE, 400.0))
        .single_line()
        .key("search")
        .label("Search mail")
        .placeholder("Search messages, people, or type an operator (from:, in:, has:)…", i.muted)
        .caret_color(i.accent)
        .color(i.ink)
        .grow(1.0)
        .min_w(0.0)
        .on_edit(|s: &mut AppState| &mut s.search)
        .on_input_key(search_input_key);

    let search_bar = row()
        .w_full()
        .h(54.0)
        .px(16.0)
        .gap(12.0)
        .center_y()
        .fill(i.bg)
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(
            row()
                .grow(1.0)
                .min_w(0.0)
                .h(38.0)
                .pl(14.0)
                .pr(10.0)
                .gap(10.0)
                .center_y()
                .fill(i.surface)
                .border(1.0, i.accent)
                .focus_ring(3.0, 0.0, i.accent_soft)
                .child(icon(&icons::SEARCH, 16.0).color(i.accent))
                .child(input)
                .child(kbd(i, "esc")),
        )
        .child(tooltip::disabled(button(i, "save-search", "Save search", Some("⌘S"), Tone::Ghost, Size::Sm), "Type a search query first"));

    // Left column: Recent searches + Saved searches + Scope to mailbox (588px).
    let mut recent_box = col().w_full().pb(8.0).border_sides([0.0, 0.0, 1.0, 0.0], i.border).child(
        row()
            .w_full()
            .pt(14.0)
            .px(16.0)
            .pb(6.0)
            .justify_between()
            .center_y()
            .child(label("Recent searches", i.muted))
            .child(text(format!("{} recent", s.search_ui.recent.len())).font(mono(size::XS)).color(i.muted)),
    );
    if s.search_ui.recent.is_empty() {
        recent_box = recent_box.child(
            text("Your recent searches on this Mac appear here. They never leave your device.")
                .font(sans(size::SM, 400.0))
                .color(i.muted)
                .px(16.0)
                .py(10.0)
                .wrap(),
        );
    } else {
        for (idx, r) in s.search_ui.recent.iter().take(5).enumerate() {
            let on = s.search_ui.suggest_selected == idx;
            let q_clone = r.query.clone();
            let op_col = if on { i.text } else { i.muted };
            let val_col = if on { i.ink } else { i.emphasis };
            recent_box = recent_box.child(
                row()
                    .key(format!("recent-{idx}"))
                    .role("option")
                    .label(r.query.clone())
                    .w_full()
                    .h(36.0)
                    .pl(14.0)
                    .pr(16.0)
                    .gap(10.0)
                    .center_y()
                    .fill(if on { i.accent_soft } else { Color::TRANSPARENT })
                    .hover_fill(if on { i.accent_soft } else { i.hover })
                    .border_sides([0.0, 0.0, 0.0, 2.0], if on { i.accent } else { Color::TRANSPARENT })
                    .on_press(move |s: &mut AppState| s.search_for(&q_clone))
                    .child(icon(&icons::CLOCK, 16.0).color(if on { i.accent } else { i.icon }))
                    .child(query_syntax_text(&r.query, op_col, val_col).grow(1.0).min_w(0.0).truncate())
                    .child(text(format!("{} result{}", r.hits, if r.hits == 1 { "" } else { "s" })).font(mono(size::XS)).color(if on {
                        i.emphasis
                    } else {
                        i.muted
                    }))
                    .child(row().min_w(34.0).ml(8.0).justify_end().child(if on { kbd_cap(i, "↵", true, 20.0) } else { el().w(20.0) })),
            );
        }
    }

    let mut saved_box = col().w_full().pb(8.0).border_sides([0.0, 0.0, 1.0, 0.0], i.border).child(
        row()
            .w_full()
            .pt(14.0)
            .px(16.0)
            .pb(6.0)
            .justify_between()
            .center_y()
            .child(label("Saved searches", i.muted))
            .child(text(format!("{} pinned", s.search_ui.saved.len())).font(mono(size::XS)).color(i.muted)),
    );
    if s.search_ui.saved.is_empty() {
        saved_box = saved_box.child(
            text("Pin frequent queries with ⌘S (Penmail Plus, synced in your encrypted vault).")
                .font(sans(size::SM, 400.0))
                .color(i.muted)
                .px(16.0)
                .py(10.0)
                .wrap(),
        );
    } else {
        let base_idx = s.search_ui.recent.len().min(5);
        for (idx, sv) in s.search_ui.saved.iter().take(4).enumerate() {
            let on = s.search_ui.suggest_selected == base_idx + idx;
            let q_clone = sv.query.clone();
            let hits_str = sv.hits.map(|h| h.to_string()).unwrap_or_default();
            saved_box = saved_box.child(
                row()
                    .key(format!("saved-{idx}"))
                    .role("option")
                    .label(sv.name.clone())
                    .w_full()
                    .py(9.0)
                    .pl(14.0)
                    .pr(16.0)
                    .gap(10.0)
                    .center_y()
                    .fill(if on { i.accent_soft } else { Color::TRANSPARENT })
                    .hover_fill(if on { i.accent_soft } else { i.hover })
                    .border_sides([0.0, 0.0, 0.0, 2.0], if on { i.accent } else { Color::TRANSPARENT })
                    .on_press(move |s: &mut AppState| s.search_for(&q_clone))
                    .child(icon(&cmd_parts::BOOKMARK, 16.0).color(if on { i.accent } else { i.icon }))
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(2.0)
                            .child(text(sv.name.clone()).font(sans(size::SM, 400.0)).color(i.ink).truncate())
                            .child(text(sv.query.clone()).font(mono(size::XS)).color(i.muted).truncate()),
                    )
                    .child(text(hits_str).font(mono(size::XS)).color(i.muted))
                    .child(row().min_w(34.0).justify_end().child(kbd_cap(i, &format!("⌥{}", idx + 1), on, 28.0))),
            );
        }
    }

    // Scope to mailbox 2-column grid (up to 8 accounts).
    let mut scope_grid = col().w_full().gap(8.0);
    for pair in s.accounts.chunks(2).take(4) {
        let mut r = row().w_full().gap(8.0);
        for a in pair {
            let slot = s.accounts.iter().position(|x| x.id == a.id).unwrap_or(0) + 1;
            let email = a.email.clone();
            r = r.child(
                row()
                    .key(format!("scope-acct-{slot}"))
                    .role("button")
                    .label(format!("Scope to {}", a.email))
                    .grow(1.0)
                    .min_w(0.0)
                    .h(34.0)
                    .px(10.0)
                    .gap(8.0)
                    .center_y()
                    .fill(i.bg)
                    .hover_fill(i.hover)
                    .border(1.0, i.border)
                    .on_press_tx(move |s: &mut AppState, tx: &mut Tx| {
                        s.search = rune::TextEdit::new(format!("account:{email} "));
                        s.run_search();
                        tx.focus("search", false);
                    })
                    .child(account_dot(a.color, 8.0))
                    .child(text(a.email.clone()).font(mono(size::XS)).color(i.emphasis).grow(1.0).min_w(0.0).truncate())
                    .child(text(format!("⌘{slot}")).font(mono(size::XS)).color(i.muted)),
            );
        }
        if pair.len() == 1 {
            r = r.child(el().grow(1.0));
        }
        scope_grid = scope_grid.child(r);
    }

    let left_col =
        col().w(588.0).h_full().fill(i.surface).border_sides([0.0, 1.0, 0.0, 0.0], i.border).child(recent_box).child(saved_box).child(
            col()
                .grow(1.0)
                .w_full()
                .pt(16.0)
                .px(16.0)
                .pb(14.0)
                .child(
                    row()
                        .w_full()
                        .mb(12.0)
                        .justify_between()
                        .center_y()
                        .child(label("Scope to mailbox", i.muted))
                        .child(text("inserts account: token").font(mono(size::XS)).color(i.muted)),
                )
                .child(scope_grid)
                .child(el().grow(1.0))
                .child(
                    row()
                        .w_full()
                        .pt(12.0)
                        .justify_between()
                        .center_y()
                        .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
                        .child(
                            row()
                                .gap(6.0)
                                .center_y()
                                .child(kbd(i, "↑"))
                                .child(kbd(i, "↓"))
                                .child(text("choose recent or saved").font(mono(size::XS)).color(i.muted)),
                        )
                        .child(row().gap(6.0).center_y().child(kbd(i, "⌘⌫")).child(text("remove").font(mono(size::XS)).color(i.muted))),
                ),
        );

    // Right column: Operator reference 2x4 grid + Combining queries + local index footer.
    type OpSpec<'a> = (&'a str, &'a str, &'a [&'a str]);
    let op_pairs: &[(OpSpec<'_>, OpSpec<'_>)] = &[
        (
            ("from:", "Sender name or email address", &["from:stripe", "from:mira@lakeside.example"]),
            ("has:", "Attachment, file type, or calendar invite", &["has:attachment", "has:pdf", "has:calendar"]),
        ),
        (
            ("to:", "Recipient address or alias", &["to:billing@northwind.example", "to:me"]),
            ("is:", "Message state or triage flag", &["is:unread", "is:starred", "is:needs-reply"]),
        ),
        (
            ("in:", "Folder, label, or smart view", &["in:billing", "in:snoozed", "in:archive"]),
            ("before:", "Sent before date or relative window", &["before:2026-11-01", "before:30d", "before:7d"]),
        ),
        (
            ("account:", "Specific connected mailbox", &["account:fernhill", "account:northwind", "account:icloud"]),
            ("after:", "Sent after date or relative window", &["after:2026-10", "after:7d", "after:yesterday"]),
        ),
    ];

    let op_cell = |(op, desc, examples): (&str, &str, &[&str]), right_border: bool, bottom_border: bool| {
        let op_insert = op.to_owned();
        let mut ex_row = row().w_full().min_w(0.0).gap(4.0).mt(2.0).flex_wrap();
        for &ex in examples {
            let ex_str = ex.to_owned();
            ex_row = ex_row.child(
                row()
                    .key(format!("op-ex-{ex}"))
                    .role("button")
                    .label(format!("Insert {ex}"))
                    .h(22.0)
                    .px(5.0)
                    .center_y()
                    .fill(i.subtle)
                    .hover_fill(i.hover)
                    .border(1.0, i.border)
                    .on_press_tx(move |s: &mut AppState, tx: &mut Tx| {
                        s.search_for(&ex_str);
                        tx.focus("search", false);
                    })
                    .child(text(ex).font(mono(11.0)).color(i.emphasis)),
            );
        }
        col()
            .grow(1.0)
            .min_w(0.0)
            .py(14.0)
            .px(16.0)
            .gap(6.0)
            .hover_fill(i.hover)
            .border_sides([0.0, if right_border { 1.0 } else { 0.0 }, if bottom_border { 1.0 } else { 0.0 }, 0.0], i.border)
            .on_press_tx(move |s: &mut AppState, tx: &mut Tx| {
                let cur = s.search.text.trim();
                let next = if cur.is_empty() { op_insert.clone() } else { format!("{cur} {op_insert}") };
                s.search = rune::TextEdit::new(next);
                tx.focus("search", false);
            })
            .child(text(op).font(mono(size::MD)).color(i.accent))
            .child(text(desc).font(sans(size::SM, 400.0)).color(i.muted))
            .child(ex_row)
    };

    let mut op_grid = col().w_full().mt(18.0).fill(i.surface).border(1.0, i.border);
    for (ri, (left, right)) in op_pairs.iter().enumerate() {
        let bot = ri + 1 < op_pairs.len();
        op_grid = op_grid.child(row().w_full().child(op_cell(*left, true, bot)).child(op_cell(*right, false, bot)));
    }

    let combine_cell = |syntax: &str, desc: &str, example: &str, right_border: bool| {
        let ex_str = example.to_owned();
        col()
            .grow(1.0)
            .min_w(0.0)
            .py(14.0)
            .px(16.0)
            .gap(6.0)
            .hover_fill(i.hover)
            .border_sides([0.0, if right_border { 1.0 } else { 0.0 }, 0.0, 0.0], i.border)
            .on_press_tx(move |s: &mut AppState, tx: &mut Tx| {
                s.search_for(&ex_str);
                tx.focus("search", false);
            })
            .child(text(syntax).font(mono(size::XS)).color(i.accent))
            .child(text(desc).font(sans(size::SM, 400.0)).color(i.muted))
            .child(text(example).font(mono(size::XS)).color(i.emphasis).truncate())
    };

    let combining = col()
        .w_full()
        .mt(20.0)
        .fill(i.surface)
        .border(1.0, i.border)
        .child(
            row()
                .w_full()
                .py(9.0)
                .px(16.0)
                .justify_between()
                .center_y()
                .fill(i.subtle)
                .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                .child(label("Combining queries", i.muted))
                .child(text("SQLite FTS5 syntax").font(mono(size::XS)).color(i.muted)),
        )
        .child(
            row()
                .w_full()
                .child(combine_cell("\"exact phrase\"", "Match words in order", "\"Q3 report\" has:pdf", true))
                .child(combine_cell("-exclude", "Omit sender or folder", "from:stripe -in:archive", true))
                .child(combine_cell("OR", "Match either branch", "from:hetzner OR from:cloudflare", false)),
        );

    let indexed = s.search_ui.indexed_total.max(s.sample_items.len() as u64);
    let disk = s.search_ui.sample_disk_note.as_deref().unwrap_or("works offline");
    let index_line = if s.search_ui.sample_disk_note.is_some() {
        format!("· {} messages · {disk} · works offline", thousands_u64(indexed))
    } else {
        format!("· {} messages · works offline", thousands_u64(indexed))
    };

    let right_col = col()
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .fill(i.bg)
        .pt(20.0)
        .px(28.0)
        .pb(14.0)
        .child(
            row()
                .w_full()
                .pb(14.0)
                .justify_between()
                .items_end()
                .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                .child(
                    col().gap(4.0).child(label("Operator reference", i.muted)).child(
                        text(format!("Filter across all {n_acc} mailbox{}", if n_acc == 1 { "" } else { "es" }))
                            .font(mono(size::XL).tracking(-0.4))
                            .color(i.ink),
                    ),
                )
                .child(
                    row()
                        .gap(6.0)
                        .center_y()
                        .child(text("Press").font(mono(size::XS)).color(i.muted))
                        .child(kbd(i, "tab"))
                        .child(text("to complete operator").font(mono(size::XS)).color(i.muted)),
                ),
        )
        .child(op_grid)
        .child(combining)
        .child(el().grow(1.0))
        .child(
            row()
                .w_full()
                .pt(12.0)
                .justify_between()
                .center_y()
                .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
                .child(
                    row()
                        .gap(8.0)
                        .center_y()
                        .child(icon(&cmd_parts::DATABASE, 14.0).color(i.muted))
                        .child(text("Local index ready").font(mono(size::XS)).color(i.emphasis))
                        .child(text(index_line).font(mono(size::XS)).color(i.muted)),
                )
                .child(text("local SQLite FTS5").font(mono(size::XS)).color(i.muted)),
        );

    let status_bar = search_status_bar(
        i,
        format!("synced · {n_acc} account{}", if n_acc == 1 { "" } else { "s" }),
        "Search · type a query or pick an operator".into(),
        "⌘K commands · tab autocomplete · esc close".into(),
    );

    col()
        .key("search-suggest")
        .w_full()
        .h_full()
        .fill(i.bg)
        .child(titlebar)
        .child(search_bar)
        .child(row().grow(1.0).min_h(0.0).w_full().enter(motion::rise(4.0), 0.18).child(left_col).child(right_col))
        .child(status_bar)
}

// ───────────────────────────── command-03 Search Results ─────────────────────────────

fn conceal_operator_ranges(text_val: &str, chips: &[query::ChipItem]) -> Vec<Range<usize>> {
    if chips.is_empty() {
        return Vec::new();
    }
    let mut ranges = Vec::new();
    let bytes = text_val.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let start = i;
        let mut quoted = false;
        while i < bytes.len() {
            if bytes[i] == b'"' {
                quoted = !quoted;
            } else if bytes[i].is_ascii_whitespace() && !quoted {
                break;
            }
            i += 1;
        }
        let end = i;
        let tok = &text_val[start..end];
        if chips.iter().any(|c| c.raw.eq_ignore_ascii_case(tok)) {
            let mut hide_end = end;
            while hide_end < bytes.len() && bytes[hide_end].is_ascii_whitespace() {
                hide_end += 1;
            }
            ranges.push(start..hide_end);
        }
    }
    ranges
}

fn results_screen(s: &AppState, i: &Ink) -> El {
    let raw_q = s.search.text.trim();
    let parsed = query::parse(raw_q);
    let chips = parsed.chip_items();
    let terms = parsed.highlight_terms();
    let n_acc = s.accounts.len();
    let total = s.search_ui.sample_total_hits.unwrap_or(s.items.len());
    let sel_idx = s.selected.unwrap_or(0).min(s.items.len().saturating_sub(1));
    let match_num = if s.items.is_empty() { 0 } else { sel_idx + 1 };
    let now = inbox_now(s);

    let star_on = s.selected_item().is_some_and(|it| it.meta.flags.flagged);
    let titlebar = row()
        .key("toolbar")
        .h(38.0)
        .w_full()
        .fill(i.bg)
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .window_drag()
        .child(
            row().w(240.0).h_full().center_y().justify_end().pr(8.0).child(
                icon_button(i, "toggle-filters", "Toggle filters", &icons::SIDEBAR)
                    .on_press(|s: &mut AppState| s.search_ui.filters_open = !s.search_ui.filters_open),
            ),
        )
        .child(
            row()
                .w(440.0)
                .h_full()
                .px(16.0)
                .gap(10.0)
                .center_y()
                .border_sides([0.0, 0.0, 0.0, 1.0], i.border)
                .child(icon(&icons::SEARCH, 14.0).color(i.accent))
                .child(label("Search", i.emphasis))
                .child(label(format!("· All {n_acc} mailbox{}", if n_acc == 1 { "" } else { "es" }), i.muted)),
        )
        .child(
            row()
                .grow(1.0)
                .min_w(0.0)
                .h_full()
                .pl(16.0)
                .pr(12.0)
                .gap(2.0)
                .center_y()
                .border_sides([0.0, 0.0, 0.0, 1.0], i.border)
                .child(label(format!("Preview · Match {match_num} of {total}"), i.muted).grow(1.0))
                .child(tooltip::cmd(
                    icon_button(i, "search-archive", "Archive", &icons::ARCHIVE).on_press(AppState::archive),
                    &s.keymap,
                    Command::Archive,
                ))
                .child(tooltip::cmd(
                    icon_button(i, "search-snooze", "Snooze", &icons::CLOCK).on_press(AppState::open_snooze),
                    &s.keymap,
                    Command::Snooze,
                ))
                .child(tooltip::cmd_label(
                    parts::icon_button_active(i, "search-star", "Star", &icons::STAR, star_on).on_press(AppState::toggle_star),
                    &s.keymap,
                    if star_on { "Unstar" } else { "Star" },
                    Command::ToggleStar,
                ))
                .child(el().w(1.0).h(16.0).mx(6.0).fill(i.border))
                .child(tooltip::cmd(
                    icon_button(i, "search-close", "Close search", &icons::CLOSE).on_press(AppState::close_search),
                    &s.keymap,
                    Command::CloseSearch,
                )),
        );

    // Search query bar with removable operator chips + live concealed input + timing + Save search.
    let mut chip_strip = row().grow(1.0).min_w(0.0).gap(6.0).center_y();
    for (ci, c) in chips.iter().enumerate() {
        let raw_tok = c.raw.clone();
        chip_strip = chip_strip.child(
            cmd_query_chip(i, format!("qchip-{ci}"), &c.prefix, &c.value, false, true)
                .on_press(move |s: &mut AppState| s.remove_search_chip(&raw_tok)),
        );
    }
    let concealed = conceal_operator_ranges(&s.search.text, &chips);
    let all_chips_only = !chips.is_empty() && parsed.words.is_empty() && parsed.not_words.is_empty();
    let mut input = text_input(&s.search, sans(size::SM, 400.0))
        .single_line()
        .key("search")
        .label("Search mail")
        .placeholder("Add keyword or operator…", i.muted)
        .caret_color(i.accent)
        .color(i.ink)
        .grow(1.0)
        .min_w(if all_chips_only { 16.0 } else { 80.0 })
        .on_edit(|s: &mut AppState| &mut s.search)
        .on_input_key(search_input_key);
    if !concealed.is_empty() {
        input = input.conceal(concealed);
    }
    if all_chips_only {
        chip_strip = chip_strip.child(
            row()
                .grow(1.0)
                .min_w(80.0)
                .gap(4.0)
                .center_y()
                .on_press_tx(|_: &mut AppState, tx: &mut Tx| tx.focus("search", false))
                .child(el().w(1.5).h(15.0).fill(i.accent))
                .child(text("Add keyword or operator…").font(sans(size::SM, 400.0)).color(i.muted).truncate())
                .child(input.w(1.0)),
        );
    } else {
        chip_strip = chip_strip.child(input);
    }

    let timing = format!("{total} result{} · {}ms · local index", if total == 1 { "" } else { "s" }, s.search_ui.elapsed_ms.max(1));
    let search_bar = row()
        .w_full()
        .h(54.0)
        .px(16.0)
        .gap(12.0)
        .center_y()
        .fill(i.bg)
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(
            row()
                .grow(1.0)
                .min_w(0.0)
                .h(38.0)
                .pl(12.0)
                .pr(10.0)
                .gap(8.0)
                .center_y()
                .fill(i.surface)
                .border(1.0, i.accent)
                .focus_ring(3.0, 0.0, i.accent_soft)
                .child(icon(&icons::SEARCH, 16.0).color(i.accent))
                .child(chip_strip)
                .child(text(timing).font(mono(size::XS)).color(i.muted).pr(4.0))
                .child(kbd(i, "esc")),
        )
        .child(button(i, "save-search", "Save search", Some("⌘S"), Tone::Ghost, Size::Sm).on_press(AppState::save_current_search));

    // 1) Left Facets Column (240px).
    let facets_col = if s.search_ui.filters_open { facets_sidebar(s, i) } else { el() };

    // 2) Middle Grouped Results Column (440px).
    let results_col = grouped_results_col(s, i, &terms, now);

    // 3) Right Preview Pane (flex-1).
    let preview_col = preview_pane(s, i, &terms, chips.len(), now);

    let active_acct = s.selected_item().map(|it| it.account_email.as_str()).unwrap_or("All Inboxes");
    let status_bar = search_status_bar(
        i,
        format!("synced · {n_acc} account{}", if n_acc == 1 { "" } else { "s" }),
        format!("Search · {active_acct} · match {match_num} of {total}"),
        "⌘K commands · / refine · esc close".into(),
    );

    col()
        .key("search-workspace")
        .w_full()
        .h_full()
        .fill(i.bg)
        .child(titlebar)
        .child(search_bar)
        .child(row().grow(1.0).min_h(0.0).w_full().child(facets_col).child(results_col).child(preview_col))
        .child(status_bar)
}

fn facets_sidebar(s: &AppState, i: &Ink) -> El {
    let f = &s.search_ui.facets;
    let sec_hd = |title: &str, right: Option<String>, top_border: bool| {
        let mut r = row().w_full().pt(if top_border { 14.0 } else { 10.0 }).px(12.0).pb(6.0).justify_between().center_y();
        if top_border {
            r = r.mt(8.0).border_sides([1.0, 0.0, 0.0, 0.0], i.border);
        }
        r = r.child(label(title, i.muted));
        if let Some(rt) = right {
            r = r.child(text(rt).font(mono(size::XS)).color(i.muted));
        }
        r
    };

    let render_facet = |item: &SearchFacet, replace_pfx: Option<&'static str>| {
        let tok = item.token.clone();
        cmd_facet_row(i, item.key.clone(), &item.label, item.count, item.checked, item.hue)
            .on_press(move |s: &mut AppState| s.apply_search_facet(&tok, replace_pfx))
    };

    let mut body = col().w_full().pb(8.0);
    if !f.accounts.is_empty() {
        body = body.child(sec_hd("Accounts", Some(f.total.to_string()), false));
        for a in &f.accounts {
            body = body.child(render_facet(a, None));
        }
    }
    body = body.child(sec_hd("Date", None, !f.accounts.is_empty()));
    for d in &f.dates {
        body = body.child(render_facet(d, Some("after:")));
    }
    body = body.child(sec_hd("Has", None, true));
    for h in &f.has {
        body = body.child(render_facet(h, None));
    }
    body = body.child(sec_hd("Folder", None, true));
    for fl in &f.folders {
        body = body.child(render_facet(fl, Some("in:")));
    }

    let indexed = s.search_ui.indexed_total.max(s.sample_items.len() as u64);
    col()
        .key("search-facets")
        .w(240.0)
        .h_full()
        .fill(i.bg)
        .border_sides([0.0, 1.0, 0.0, 0.0], i.border)
        .child(
            row()
                .w_full()
                .h(36.0)
                .px(12.0)
                .justify_between()
                .center_y()
                .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                .child(label("Facets", i.muted))
                .child(
                    row()
                        .gap(4.0)
                        .center_y()
                        .child(text(format!("{} active ·", f.active_count)).font(mono(size::XS)).color(i.muted))
                        .child(
                            row()
                                .key("facets-reset")
                                .role("button")
                                .label("Reset facets")
                                .on_press(|s: &mut AppState| {
                                    let parsed = query::parse(&s.search.text);
                                    let keep = parsed.words.join(" ");
                                    if keep.is_empty() {
                                        s.search = rune::TextEdit::new("");
                                        s.run_search();
                                    } else {
                                        s.search_for(&keep);
                                    }
                                })
                                .child(text("reset").font(mono(size::XS)).color(i.accent)),
                        ),
                ),
        )
        .child(col().grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(body))
        .child(
            col()
                .mx(12.0)
                .pt(10.0)
                .pb(12.0)
                .gap(4.0)
                .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
                .child(
                    row()
                        .gap(6.0)
                        .center_y()
                        .child(icon(&cmd_parts::DATABASE, 14.0).color(i.muted))
                        .child(text("Local FTS5").font(mono(size::XS)).color(i.emphasis)),
                )
                .child(text(format!("{} messages indexed", thousands_u64(indexed))).font(mono(size::XS)).color(i.muted)),
        )
}

fn grouped_results_col(s: &AppState, i: &Ink, terms: &[String], now: i64) -> El {
    // Group items by account id, preserving order of first appearance (highest-volume/newest first).
    let mut groups: Vec<(AccountId, Vec<(usize, &ListItem)>)> = Vec::new();
    for (idx, it) in s.items.iter().enumerate() {
        if let Some((_, list)) = groups.iter_mut().find(|(aid, _)| *aid == it.meta.account) {
            list.push((idx, it));
        } else {
            groups.push((it.meta.account.clone(), vec![(idx, it)]));
        }
    }

    let mut content = col().w_full();
    let mut anim_rank = 0usize;
    for (aid, items) in groups {
        let acct = s.account(&aid);
        let hue = acct.map(|a| a.color).unwrap_or(items[0].1.account_color);
        let email = acct.map(|a| a.email.as_str()).unwrap_or(items[0].1.account_email.as_str());
        let prov = acct.map(|a| s.provider_name(a)).unwrap_or("IMAP");
        let grp_count = s.search_ui.sample_account_totals.get(&aid).copied().unwrap_or(items.len());
        content = content.child(
            row()
                .w_full()
                .h(32.0)
                .px(16.0)
                .gap(8.0)
                .center_y()
                .fill(i.subtle)
                .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                .child(account_dot(hue, 8.0))
                .child(text(email).font(mono(size::XS)).color(i.ink).truncate())
                .child(text(format!("· {prov}")).font(mono(size::XS)).color(i.muted).truncate())
                .child(el().grow(1.0))
                .child(text(format!("{grp_count} result{}", if grp_count == 1 { "" } else { "s" })).font(mono(size::XS)).color(i.muted)),
        );

        let bulk_active = s.inbox.is_bulk_active();
        for (idx, it) in items {
            let on = s.selected == Some(idx);
            let m = &it.meta;
            let checked = s.inbox.is_checked(&m.id);
            let unread = m.unread();
            let from = m.from.as_ref().map(|f| f.display().to_owned()).unwrap_or_else(|| "(no sender)".into());
            let from_ranges = term_highlight_ranges(&from, terms);
            let subj_text = if m.subject.is_empty() { "(no subject)".to_owned() } else { m.subject.clone() };
            let subj_ranges = term_highlight_ranges(&subj_text, terms);
            let snip_ranges = term_highlight_ranges(&m.snippet, terms);
            let active_fill = checked || (!bulk_active && on);
            let hl_bg = if active_fill { i.hover } else { i.accent_soft };
            let click_id = m.id.clone();

            let chk_id = m.id.clone();
            let mut sender_row = row().w_full().justify_between().gap(8.0).center_y();
            if bulk_active {
                let mut cb = el()
                    .key(format!("schk-{}", m.id))
                    .role("checkbox")
                    .label(format!("Select {}", m.subject))
                    .size(14.0, 14.0)
                    .shrink_by(0.0)
                    .center()
                    .fill(if checked { i.accent } else { i.bg })
                    .border(1.0, if checked { i.accent } else { i.border_strong })
                    .on_press_tx(move |s: &mut AppState, tx: &mut Tx| {
                        if tx.mods().shift {
                            s.range_bulk_select(idx);
                        } else {
                            s.toggle_bulk_select(chk_id.clone(), idx);
                        }
                    });
                if checked {
                    cb = cb.child(icon(&icons::CHECK, 10.0).color(i.on_accent));
                }
                sender_row = sender_row.child(cb);
            }
            sender_row = sender_row
                .child(
                    highlighted_text(
                        from.clone(),
                        &from_ranges,
                        sans(size::MD, if unread { 600.0 } else { 500.0 }),
                        if unread || on { i.ink } else { i.emphasis },
                        i.ink,
                        None,
                        Some(hl_bg),
                    )
                    .grow(1.0)
                    .min_w(0.0)
                    .truncate(),
                )
                .child(text(full_short_time(m.date, now)).font(mono(size::XS)).color(i.muted).shrink_by(0.0));

            let mut card = col()
                .key(format!("srow-{}", m.id))
                .role("listitem")
                .label(format!("{from}, {}", m.subject))
                .focusable(true)
                .w_full()
                .pt(10.0)
                .pb(11.0)
                .pl(14.0)
                .pr(16.0)
                .gap(3.0)
                .fill(if active_fill { i.accent_soft } else { i.surface })
                .hover_fill(if active_fill { i.accent_soft } else { i.hover })
                .border_sides([0.0, 0.0, 1.0, 2.0], i.border)
                .on_press_tx(move |s: &mut AppState, tx: &mut Tx| {
                    let mods = tx.mods();
                    if mods.shift {
                        s.range_bulk_select(idx);
                    } else if mods.cmd {
                        s.cmd_click_bulk_select(click_id.clone(), idx);
                    } else {
                        if s.inbox.is_bulk_active() {
                            s.inbox.clear_bulk();
                        }
                        s.select(idx);
                    }
                })
                .child(sender_row)
                .child(
                    highlighted_text(
                        subj_text,
                        &subj_ranges,
                        sans(size::SM, 400.0),
                        if on { i.emphasis } else { i.text },
                        i.ink,
                        None,
                        Some(hl_bg),
                    )
                    .truncate(),
                )
                .child(
                    highlighted_text(
                        m.snippet.clone(),
                        &snip_ranges,
                        sans(size::SM, 400.0),
                        if on { i.text } else { i.muted },
                        i.ink,
                        None,
                        Some(hl_bg),
                    )
                    .truncate(),
                );

            if m.has_attachments {
                let (fname, fsize) =
                    s.search_ui.sample_attachments.get(&m.id).map(|(n, sz)| (n.as_str(), sz.as_str())).unwrap_or(("attachment.pdf", "PDF"));
                card = card.child(
                    row()
                        .w_full()
                        .mt(3.0)
                        .gap(6.0)
                        .center_y()
                        .child(icon(&icons::PAPERCLIP, 12.0).color(if on { i.accent } else { i.icon }))
                        .child(text(fname).font(mono(size::XS)).color(if on { i.emphasis } else { i.muted }).truncate())
                        .child(el().grow(1.0))
                        .child(text(fsize).font(mono(size::XS)).color(if on { i.text } else { i.muted })),
                );
            }
            // 2px left account hue rule (accent when selected).
            card = card.child(el().pin(Some(0.0), Some(0.0), None, Some(0.0)).w(2.0).fill(if on { i.accent } else { account_hue(hue) }));
            if anim_rank < 8 {
                card = card.enter(motion::rise(3.0), 0.20).enter_delay(anim_rank as f32 * 0.035);
            }
            anim_rank += 1;
            content = content.child(card);
        }
    }

    let mut pane = col()
        .key("list")
        .w(440.0)
        .h_full()
        .fill(i.surface)
        .border_sides([0.0, 1.0, 0.0, 0.0], i.border)
        .on_key(crate::ui::inbox::list_key)
        .child(
            row()
                .w_full()
                .h(36.0)
                .px(16.0)
                .justify_between()
                .center_y()
                .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                .child(label("Grouped by account", i.muted))
                .child(
                    row()
                        .key("search-sort")
                        .role("button")
                        .label("Toggle sort order")
                        .gap(4.0)
                        .center_y()
                        .on_press(|s: &mut AppState| {
                            s.search_ui.sort = s.search_ui.sort.toggle();
                            s.run_search();
                        })
                        .child(text(s.search_ui.sort.label()).font(mono(size::XS)).color(i.muted))
                        .child(icon(&icons::CHEVRON_DOWN, 12.0).color(i.muted)),
                ),
        )
        .child(col().grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(content));
    if s.has_bulk_selection() {
        pane = pane.child(crate::ui::inbox::bulk_floating_bar(s, i, s.items.len()));
    }
    pane
}

fn preview_pane(s: &AppState, i: &Ink, terms: &[String], chip_count: usize, now: i64) -> El {
    if s.has_bulk_selection() {
        return crate::ui::inbox::bulk_summary(s, i);
    }
    let Some(it) = s.selected_item() else {
        return col().grow(1.0).h_full().center().fill(i.surface).child(text("Select a result").font(mono(size::SM)).color(i.muted));
    };
    let m = &it.meta;
    let acct = s.account(&m.account);
    let prov = acct.map(|a| s.provider_name(a)).unwrap_or("IMAP");
    let prov_choice = acct.map(|a| s.provider_choice(a)).unwrap_or(crate::state::ProviderChoice::OtherImap);
    let from = m.from.clone().unwrap_or_else(|| pm_core::Address::new(None, ""));
    let to_addr = m.to.first().map(|a| a.email.clone()).unwrap_or_else(|| it.account_email.clone());

    let matched_label = if chip_count > 0 { format!("{chip_count} of {chip_count} filters matched") } else { "Local FTS5 match".into() };

    let sub_header = row()
        .w_full()
        .h(36.0)
        .px(36.0)
        .gap(12.0)
        .justify_between()
        .center_y()
        .fill(i.bg)
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(text(matched_label).font(mono(size::XS)).color(i.muted).truncate())
        .child(
            row()
                .gap(10.0)
                .shrink_by(0.0)
                .center_y()
                .child(
                    row().gap(4.0).center_y().child(kbd(i, "J")).child(kbd(i, "K")).child(text("step").font(mono(size::XS)).color(i.muted)),
                )
                .child(row().gap(4.0).center_y().child(kbd(i, "↵")).child(text("open thread").font(mono(size::XS)).color(i.muted))),
        );

    let mut tag_row = row().gap(8.0).mb(12.0).center_y();
    let sample_tags = s.search_ui.sample_labels.get(&m.id).cloned().unwrap_or_default();
    if !sample_tags.is_empty() {
        for (ti, t) in sample_tags.iter().enumerate() {
            tag_row = tag_row.child(chip(i, t, None, ti == 0, false));
        }
    } else if m.has_attachments {
        tag_row = tag_row.child(chip(i, "Attachment", None, false, false));
    }

    let route_bar = row()
        .w_full()
        .mt(16.0)
        .py(10.0)
        .px(12.0)
        .gap(10.0)
        .center_y()
        .fill(i.subtle)
        .border(1.0, i.border)
        .child(provider_badge(i, prov_choice, ProviderBadgeSize::Sm))
        .child(
            row()
                .grow(1.0)
                .min_w(0.0)
                .gap(6.0)
                .center_y()
                .child(text("Landed in").font(sans(size::SM, 400.0)).color(i.text).shrink_by(0.0))
                .child(text(it.account_email.clone()).font(mono(size::SM)).color(i.emphasis).truncate())
                .child(text(format!("· {prov}")).font(sans(size::SM, 400.0)).color(i.text).truncate()),
        )
        .child(tooltip::auth_pass(
            row()
                .gap(6.0)
                .shrink_by(0.0)
                .center_y()
                .child(icon(&icons::CHECK, 14.0).color(i.success))
                .child(text("SPF · DKIM pass").font(mono(size::XS)).color(i.success)),
        ));

    let from_ranges = term_highlight_ranges(from.display(), terms);
    let to_ranges = term_highlight_ranges(&to_addr, terms);
    let from_initials = {
        let base = from.initials();
        if base.len() == 1 {
            let mut cs = from.display().chars().filter(|c| c.is_ascii_alphanumeric());
            let a = cs.next().map(|c| c.to_ascii_uppercase());
            let b = cs.next().map(|c| c.to_ascii_uppercase());
            match (a, b) {
                (Some(x), Some(y)) => format!("{x}{y}"),
                _ => base,
            }
        } else {
            base
        }
    };
    let sender_row = row()
        .w_full()
        .mt(20.0)
        .pb(16.0)
        .gap(12.0)
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(avatar(i, &from_initials, 32.0))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    row()
                        .w_full()
                        .min_w(0.0)
                        .gap(8.0)
                        .center_y()
                        .child(
                            highlighted_text(
                                from.display().to_owned(),
                                &from_ranges,
                                sans(size::MD, 600.0),
                                i.ink,
                                i.ink,
                                None,
                                Some(i.accent_soft),
                            )
                            .truncate(),
                        )
                        .child(text(from.email.clone()).font(mono(size::XS)).color(i.muted).grow(1.0).truncate()),
                )
                .child(
                    row()
                        .w_full()
                        .min_w(0.0)
                        .gap(4.0)
                        .center_y()
                        .child(text("to").font(sans(size::SM, 400.0)).color(i.muted).shrink_by(0.0))
                        .child(
                            highlighted_text(to_addr, &to_ranges, sans(size::SM, 400.0), i.text, i.ink, None, Some(i.accent_soft))
                                .truncate(),
                        ),
                ),
        )
        .child(text(full_preview_time(m.date, now)).font(mono(size::XS)).color(i.muted));

    let body_text = s.body.text.clone().unwrap_or_else(|| m.snippet.clone());
    let mut body_col = col().w_full().mt(18.0).gap(14.0);
    for para in body_text.split("\n\n").map(str::trim).filter(|p| !p.is_empty()) {
        // Render key/value ledger blocks formatted as `Label | Value` lines cleanly (`command-03`).
        if para.lines().all(|l| l.contains(" | ")) {
            let mut tbl = col().w_full().fill(i.bg).border(1.0, i.border);
            let lines: Vec<&str> = para.lines().collect();
            for (li, line) in lines.iter().enumerate() {
                if let Some((k, v)) = line.split_once(" | ") {
                    let last = li + 1 == lines.len();
                    let kr = term_highlight_ranges(k, terms);
                    let mut r = row()
                        .w_full()
                        .py(10.0)
                        .px(14.0)
                        .justify_between()
                        .center_y()
                        .fill(if last { i.subtle } else { i.bg })
                        .child(highlighted_text(
                            k.to_owned(),
                            &kr,
                            if last { mono(size::SM) } else { sans(size::SM, 400.0) },
                            if last { i.ink } else { i.muted },
                            i.ink,
                            None,
                            Some(i.accent_soft),
                        ))
                        .child(text(v).font(mono(size::SM)).color(if last {
                            i.ink
                        } else if v.starts_with('-') {
                            i.muted
                        } else {
                            i.emphasis
                        }));
                    if !last {
                        r = r.border_sides([0.0, 0.0, 1.0, 0.0], i.border);
                    }
                    tbl = tbl.child(r);
                }
            }
            body_col = body_col.child(tbl);
        } else {
            let pr = term_highlight_ranges(para, terms);
            body_col = body_col.child(
                highlighted_text(para.to_owned(), &pr, sans(size::BASE, 400.0).lh(25.0), i.emphasis, i.ink, None, Some(i.accent_soft))
                    .wrap(),
            );
        }
    }

    let mut article = col().w_full().max_w(680.0);
    if !sample_tags.is_empty() || m.has_attachments {
        article = article.child(tag_row);
    }
    article = article
        .child(
            text(if m.subject.is_empty() { "(no subject)".to_owned() } else { m.subject.clone() })
                .font(mono(size::XXL).tracking(-0.48).lh(31.0))
                .color(i.ink)
                .wrap(),
        )
        .child(route_bar)
        .child(sender_row)
        .child(body_col);

    if m.has_attachments {
        let (fname, fsize) =
            s.search_ui.sample_attachments.get(&m.id).map(|(n, sz)| (n.as_str(), sz.as_str())).unwrap_or(("attachment.pdf", "142 KB"));
        let fname_owned = fname.to_owned();
        article = article.child(
            row()
                .key("search-matched-attachment")
                .w_full()
                .mt(18.0)
                .py(12.0)
                .px(14.0)
                .gap(12.0)
                .center_y()
                .fill(i.subtle)
                .border(1.0, i.border_strong)
                .child(el().pin(Some(0.0), Some(0.0), None, Some(0.0)).w(2.0).fill(i.accent))
                .child(icon(&icons::PAPERCLIP, 16.0).color(i.accent))
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(text(fname).font(mono(size::SM)).color(i.ink).truncate())
                        .child(text(format!("{fsize} · matched has:attachment")).font(mono(size::XS)).color(i.muted)),
                )
                .child(button(i, "search-quick-look", "Quick Look", Some("Space"), Tone::Ghost, Size::Sm).on_press(
                    move |s: &mut AppState| {
                        s.notice = Some((format!("Quick Look preview · {fname_owned}"), false));
                    },
                )),
        );
    }

    let action_bar = row()
        .w_full()
        .py(12.0)
        .px(36.0)
        .gaps(8.0, 8.0)
        .center_y()
        .flex_wrap()
        .fill(i.bg)
        .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
        .child(
            row()
                .shrink()
                .min_w(0.0)
                .gap(8.0)
                .center_y()
                .child(
                    button(i, "search-open-thread", "Open thread", Some("↵"), Tone::Ink, Size::Sm)
                        .on_press(AppState::open_thread_from_search),
                )
                .child(
                    button(i, "search-reply", &format!("Reply as {}", it.account_email), Some("R"), Tone::Ghost, Size::Sm)
                        .shrink()
                        .min_w(120.0)
                        .on_press(|s: &mut AppState| s.open_answer(DraftKind::Reply)),
                ),
        )
        .child(
            row()
                .grow(1.0)
                .min_w(160.0)
                .gap(8.0)
                .center_y()
                .child(button(i, "search-archive-btn", "Archive", Some("E"), Tone::Quiet, Size::Sm).on_press(AppState::archive))
                .child(el().grow(1.0).min_w(0.0))
                .child(
                    text(format!("{} message{}", it.thread_count, if it.thread_count == 1 { "" } else { "s" }))
                        .font(mono(size::XS))
                        .color(i.muted)
                        .shrink_by(0.0),
                ),
        );

    col()
        .key("search-preview")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .fill(i.surface)
        .child(sub_header)
        .child(col().grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).pt(24.0).px(36.0).pb(24.0).child(article))
        .child(action_bar)
}

// ───────────────────────────── states-07 Search No Results ─────────────────────────────

/// Right-hand titlebar strip for `states-07-search-no-results`.
pub fn no_results_toolbar_right(s: &AppState, i: &Ink) -> El {
    let scope = scope_label(s);
    row()
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .pl(16.0)
        .pr(12.0)
        .gap(8.0)
        .center_y()
        .border_sides([0.0, 0.0, 0.0, 1.0], i.border)
        .child(label(format!("Search · 0 results in {scope}"), i.muted).grow(1.0))
        .child(kbd(i, "Esc"))
        .child(text("clear").font(mono(size::XS)).color(i.muted).mr(4.0))
}

/// 400 pt middle pane for `states-07-search-no-results`.
pub fn no_results_list(s: &AppState, i: &Ink, q: &str) -> El {
    let scope_name = scope_label(s);
    let scope_email = scope_email(s);
    let scope_hue = s.search_ui.scope_account.as_ref().and_then(|aid| s.account(aid)).map(|a| a.color).unwrap_or(0);

    let mut chips_row = row().mt(12.0).gap(6.0);
    if s.search_ui.scope_account.is_some() {
        let mut acct_chip = row()
            .key("nr-chip-scope")
            .h(24.0)
            .px(8.0)
            .gap(6.0)
            .center_y()
            .fill(i.accent_soft)
            .border(1.0, i.accent)
            .on_press(|s: &mut AppState| {
                s.search_ui.scope_account = None;
                s.run_search();
            })
            .child(account_dot(scope_hue, 6.0))
            .child(text(scope_name.clone()).font(sans(size::XS, 400.0)).color(i.ink));
        acct_chip = acct_chip.role("button").label("Clear account scope");
        chips_row = chips_row.child(acct_chip);
    }
    chips_row = chips_row
        .child(chip(i, "Inbox only", None, false, s.search_ui.inbox_only).key("nr-chip-inbox").on_press(|s: &mut AppState| {
            s.search_ui.inbox_only = !s.search_ui.inbox_only;
            s.run_search();
        }))
        .child(chip(i, "Unread", None, false, s.unread_only).key("nr-chip-unread").on_press(|s: &mut AppState| {
            s.unread_only = !s.unread_only;
        }))
        .child(chip(i, "Attachments", None, false, s.attachments_only).key("nr-chip-attach").on_press(|s: &mut AppState| {
            s.attachments_only = !s.attachments_only;
        }));

    let head = col()
        .w_full()
        .pt(16.0)
        .px(16.0)
        .pb(12.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(
            row()
                .w_full()
                .justify_between()
                .items_end()
                .child(text("Search").font(mono(size::XL).tracking(-0.4)).color(i.ink))
                .child(text(format!("0 results · {}ms", s.search_ui.elapsed_ms.max(1))).font(mono(size::XS)).color(i.muted)),
        )
        .child(chips_row);

    let dym_strip = if let Some(sug) = &s.search_ui.did_you_mean {
        let fixed = sug.query.clone();
        row()
            .key("did-you-mean-strip")
            .role("button")
            .label(format!("Did you mean {}?", sug.to_term))
            .w_full()
            .py(11.0)
            .pl(14.0)
            .pr(16.0)
            .gap(10.0)
            .center_y()
            .fill(i.surface.mix(i.accent, 0.08))
            .hover_fill(i.surface.mix(i.accent, 0.13))
            .border_sides([0.0, 0.0, 1.0, 2.0], i.border)
            .on_press(move |s: &mut AppState| {
                s.search_ui.scope_account = None;
                s.search_ui.inbox_only = false;
                s.search_for(&fixed);
            })
            .child(el().pin(Some(0.0), Some(0.0), None, Some(0.0)).w(2.0).fill(i.accent))
            .child(icon(&cmd_parts::CORNER_DOWN_RIGHT, 15.0).color(i.accent))
            .child(
                row()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(4.0)
                    .center_y()
                    .child(text("Did you mean").font(sans(size::SM, 400.0)).color(i.emphasis))
                    .child(
                        row()
                            .center_y()
                            .child(text(sug.to_term.clone()).font(mono(size::SM)).color(i.accent))
                            .child(text("?").font(sans(size::SM, 400.0)).color(i.emphasis)),
                    ),
            )
            .child(text(format!("{} hit{}", sug.hits, if sug.hits == 1 { "" } else { "s" })).font(mono(size::XS)).color(i.muted))
            .child(kbd(i, "↵"))
    } else {
        el()
    };

    let scope_target = if s.search_ui.scope_account.is_some() {
        if s.search_ui.inbox_only { format!("{scope_email} Inbox") } else { scope_email.clone() }
    } else if s.search_ui.inbox_only {
        "Inbox across all accounts".into()
    } else {
        "all connected mailboxes".into()
    };
    let empty_body = col()
        .grow(1.0)
        .w_full()
        .center()
        .py(16.0)
        .px(28.0)
        .enter(motion::rise(5.0), 0.28)
        .child(
            row()
                .size(44.0, 44.0)
                .center()
                .mb(14.0)
                .fill(i.bg)
                .border(1.0, i.border)
                .child(icon(&cmd_parts::SEARCH_X, 20.0).color(i.muted)),
        )
        .child(text(format!("No results for \"{q}\"")).font(mono(size::LG).tracking(-0.3)).color(i.ink).align(rune::Align::Center).wrap())
        .child(
            text(format!("Nothing in {scope_target} matched this query."))
                .font(sans(size::SM, 400.0))
                .color(i.muted)
                .mt(8.0)
                .max_w(310.0)
                .wrap()
                .align(rune::Align::Center),
        )
        .child(
            col()
                .w_full()
                .max_w(304.0)
                .mt(16.0)
                .gap(8.0)
                .child(
                    button(i, "nr-expand-all", "Search in all accounts including Archive", None, Tone::Ink, Size::Sm)
                        .w_full()
                        .justify_center()
                        .on_press(AppState::expand_search_scope),
                )
                .child(
                    button(i, "nr-reset", "Reset filters", Some("Esc"), Tone::Ghost, Size::Sm)
                        .w_full()
                        .justify_center()
                        .on_press(AppState::close_search),
                ),
        );

    let mut recent_foot = col().w_full().pb(10.0).fill(i.bg).border_sides([1.0, 0.0, 0.0, 0.0], i.border).child(
        row()
            .w_full()
            .py(8.0)
            .px(16.0)
            .justify_between()
            .fill(i.subtle)
            .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
            .child(label("Recent searches", i.muted))
            .child(label("hits", i.muted)),
    );
    for (idx, r) in s.search_ui.recent.iter().take(3).enumerate() {
        let q_clone = r.query.clone();
        let last = idx + 1 == s.search_ui.recent.len().min(3);
        let mut rr = row()
            .key(format!("nr-recent-{idx}"))
            .role("button")
            .label(r.query.clone())
            .w_full()
            .py(7.0)
            .px(16.0)
            .gap(10.0)
            .center_y()
            .hover_fill(i.hover)
            .on_press(move |s: &mut AppState| s.search_for(&q_clone))
            .child(icon(&icons::CLOCK, 14.0).color(i.muted))
            .child(text(r.query.clone()).font(mono(size::XS)).color(i.emphasis).grow(1.0).min_w(0.0).truncate())
            .child(text(r.hits.to_string()).font(mono(size::XS)).color(i.muted));
        if !last {
            rr = rr.border_sides([0.0, 0.0, 1.0, 0.0], i.border);
        }
        recent_foot = recent_foot.child(rr);
    }

    col()
        .key("list")
        .w(400.0)
        .h_full()
        .min_h(0.0)
        .fill(i.surface)
        .border_sides([0.0, 0.0, 0.0, 1.0], i.border)
        .child(head)
        .child(dym_strip)
        .child(empty_body)
        .child(if s.search_ui.recent.is_empty() { el() } else { recent_foot })
}

/// Right recovery pane for `states-07-search-no-results`.
pub fn no_results_pane(s: &AppState, i: &Ink) -> El {
    let indexed = s.search_ui.indexed_total.max(s.sample_items.len() as u64);
    let scope_name = scope_label(s);
    let scope_email = scope_email(s);
    let n_acc = s.accounts.len();

    let mut actions_card = col().key("nr-actions").w_full().mt(20.0).fill(i.bg).border(1.0, i.border);
    if let Some(sug) = &s.search_ui.did_you_mean {
        let fixed = sug.query.clone();
        actions_card = actions_card.child(
            row()
                .w_full()
                .py(14.0)
                .px(16.0)
                .gap(14.0)
                .center_y()
                .hover_fill(i.hover)
                .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                .child(
                    row()
                        .size(28.0, 28.0)
                        .center()
                        .fill(i.subtle)
                        .border(1.0, i.border)
                        .child(icon(&cmd_parts::CORNER_DOWN_RIGHT, 14.0).color(i.accent)),
                )
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(
                            row().gap(4.0).center_y().child(text("Did you mean").font(sans(size::MD, 500.0)).color(i.ink)).child(
                                row()
                                    .center_y()
                                    .child(text(sug.to_term.clone()).font(mono(size::MD)).color(i.accent))
                                    .child(text("?").font(sans(size::MD, 500.0)).color(i.ink)),
                            ),
                        )
                        .child(text(format!("{} matches across all mailboxes", sug.hits)).font(sans(size::XS, 400.0)).color(i.muted)),
                )
                .child(
                    button(i, "nr-fix-dym", &format!("Search {}", sug.to_term), None, Tone::Ink, Size::Sm)
                        .min_w(116.0)
                        .justify_center()
                        .on_press(move |s: &mut AppState| {
                            s.search_ui.scope_account = None;
                            s.search_ui.inbox_only = false;
                            s.search_for(&fixed);
                        }),
                ),
        );
    }
    actions_card = actions_card.child(
        row()
            .w_full()
            .py(14.0)
            .px(16.0)
            .gap(14.0)
            .center_y()
            .hover_fill(i.hover)
            .child(
                row().size(28.0, 28.0).center().fill(i.subtle).border(1.0, i.border).child(icon(&icons::ARCHIVE, 14.0).color(i.emphasis)),
            )
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(2.0)
                    .child(text("Search in all accounts including Archive").font(sans(size::MD, 500.0)).color(i.ink))
                    .child(
                        text(if s.search_ui.scope_account.is_some() {
                            format!("Expand beyond {scope_name} Inbox to all {n_acc} accounts & Archive")
                        } else {
                            format!("Search across all {n_acc} accounts, Archive, Snoozed & Sent")
                        })
                        .font(sans(size::XS, 400.0))
                        .color(i.muted),
                    ),
            )
            .child(
                button(i, "nr-fix-scope", "Expand scope", None, Tone::Ghost, Size::Sm)
                    .min_w(116.0)
                    .justify_center()
                    .on_press(AppState::expand_search_scope),
            ),
    );

    type NrOpSpec<'a> = (&'a str, &'a str, &'a str);
    let ops: &[(NrOpSpec<'_>, NrOpSpec<'_>)] = &[
        (
            ("from:", "stripe.example", "Sender name, address or domain"),
            ("to:", "billing@northwind.example", "Mailbox that received the message"),
        ),
        (("in:", "archive", "Include Archive, Snoozed or Sent"), ("has:", "attachment", "Messages with files or inline images")),
        (("filename:", "pdf", "Match attachment file names or types"), ("after:", "2026-11-01", "Filter by date (or before:YYYY-MM-DD)")),
        (("is:", "unread", "unread, starred or needs-reply"), ("label:", "customers", "Filter by label or smart view")),
    ];
    let op_cell = |(k, ex, desc): (&str, &str, &str), right_b: bool, bot_b: bool| {
        let insert = format!("{k}{ex}");
        col()
            .key(format!("nr-op-{k}"))
            .role("button")
            .label(format!("Insert {k}{ex}"))
            .grow(1.0)
            .min_w(0.0)
            .py(10.0)
            .px(14.0)
            .gap(3.0)
            .hover_fill(i.hover)
            .border_sides([0.0, if right_b { 1.0 } else { 0.0 }, if bot_b { 1.0 } else { 0.0 }, 0.0], i.border)
            .on_press_tx(move |s: &mut AppState, tx: &mut Tx| {
                s.search_ui.scope_account = None;
                s.search_for(&insert);
                tx.focus("search", false);
            })
            .child(row().child(text(k).font(mono(size::XS)).color(i.ink)).child(text(ex).font(mono(size::XS)).color(i.text).truncate()))
            .child(text(desc).font(sans(size::XS, 400.0)).color(i.muted).truncate())
    };
    let mut op_grid =
        col().key("nr-ops").w_full().mt(22.0).fill(i.bg).border(1.0, i.border).enter(motion::rise(5.0), 0.28).enter_delay(0.08).child(
            row()
                .w_full()
                .py(10.0)
                .px(14.0)
                .justify_between()
                .center_y()
                .fill(i.subtle)
                .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                .child(label("Search operators", i.muted))
                .child(text("click any operator to insert").font(mono(size::XS)).color(i.muted)),
        );
    for (ri, (l, r)) in ops.iter().enumerate() {
        let bot = ri + 1 < ops.len();
        op_grid = op_grid.child(row().w_full().child(op_cell(*l, true, bot)).child(op_cell(*r, false, bot)));
    }

    let hints = row()
        .key("nr-hints")
        .mt(20.0)
        .gap(18.0)
        .center_y()
        .enter(motion::rise(5.0), 0.28)
        .enter_delay(0.08)
        .child(row().gap(6.0).center_y().child(kbd(i, "/")).child(text("Focus search").font(sans(size::XS, 400.0)).color(i.muted)))
        .child(
            row().gap(6.0).center_y().child(kbd(i, "Tab")).child(text("Autocomplete operator").font(sans(size::XS, 400.0)).color(i.muted)),
        )
        .child(row().gap(6.0).center_y().child(kbd(i, "Esc")).child(text("Return to inbox").font(sans(size::XS, 400.0)).color(i.muted)));

    col()
        .key("search-no-results-pane")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .center()
        .fill(i.surface)
        .border_sides([0.0, 0.0, 0.0, 1.0], i.border)
        .py(28.0)
        .px(48.0)
        .child(
            col()
                .key("nr-inner")
                .w_full()
                .max_w(600.0)
                .enter(motion::rise(5.0), 0.28)
                .child(label(format!("Search suggestions · {} messages indexed", thousands_u64(indexed)), i.muted).mb(8.0))
                .child(text("Try broadening your query").font(mono(size::XXL).tracking(-0.48)).color(i.ink))
                .child(
                    text(if s.search_ui.scope_account.is_some() {
                        format!("Your current search is limited to {scope_email} Inbox. Try checking spelling or expanding across every connected mailbox.")
                    } else {
                        "No messages matched across your connected mailboxes. Try checking spelling or refining operators below.".into()
                    })
                        .font(sans(size::MD, 400.0))
                        .color(i.muted)
                        .mt(8.0)
                        .wrap(),
                )
                .child(actions_card)
                .child(op_grid)
                .child(hints),
        )
}

fn scope_label(s: &AppState) -> String {
    s.search_ui.scope_account.as_ref().and_then(|aid| s.account(aid)).map(|a| a.label().to_owned()).unwrap_or_else(|| "All Inboxes".into())
}

fn scope_email(s: &AppState) -> String {
    s.search_ui.scope_account.as_ref().and_then(|aid| s.account(aid)).map(|a| a.email.clone()).unwrap_or_else(|| "all accounts".into())
}

fn search_status_bar(i: &Ink, left: String, center: String, right: String) -> El {
    row()
        .key("status")
        .h(24.0)
        .w_full()
        .px(12.0)
        .gap(16.0)
        .center_y()
        .fill(i.bg)
        .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
        .child(
            row()
                .grow(1.0)
                .min_w(200.0)
                .gap(6.0)
                .center_y()
                .child(parts::dot(i.success, None))
                .child(text(left).font(mono(size::XS)).color(i.muted).truncate()),
        )
        .child(text(center).font(mono(size::XS)).color(i.muted).truncate())
        .child(row().grow(1.0).min_w(200.0).justify_end().child(text(right).font(mono(size::XS)).color(i.muted).truncate()))
}

fn full_short_time(ts: i64, now: i64) -> String {
    let short = short_time(ts, now);
    if short.contains(':') { format!("Today {short}") } else { short }
}

fn full_preview_time(ts: i64, now: i64) -> String {
    let Ok(t) = time::OffsetDateTime::from_unix_timestamp(ts) else {
        return full_short_time(ts, now);
    };
    let off = time::UtcOffset::current_local_offset().unwrap_or(time::UtcOffset::UTC);
    let t = t.to_offset(off);
    format!("{} {}, {} · {}:{:02}", &t.month().to_string()[..3], t.day(), t.year(), t.hour(), t.minute())
}
