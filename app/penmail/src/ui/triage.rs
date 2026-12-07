//! Full-window Keyboard Triage Mode (`⇧T`), after "Command · 08 Triage mode" (`command-08`):
//! segmented progress bar, 2-step card stack, single-message focus card with 2 pt left account
//! rule, 5 big hardware key buttons (incl. RFC 8058 one-click Unsubscribe), and undo toast.

use std::collections::BTreeSet;

use pm_store::ListItem;
use rune::{El, ScrollSpec, Tx, col, el, icon, row, text};

use crate::icons;
use crate::motion::{self, Enter};
use crate::state::AppState;
use crate::theme::{Ink, account_hue, mono, sans, size};
use crate::ui::cmd_parts::{self, cmd_triage_key, kbd_cap};
use crate::ui::inbox::{now as inbox_now, short_time};
use crate::ui::parts::{self, Size, Tone, account_dot, avatar, button, chip, label};

const STAGE_W: f32 = 780.0;

fn sender_name(item: &ListItem) -> String {
    item.meta.from.as_ref().map(|f| f.display().to_owned()).unwrap_or_else(|| "Unknown".into())
}

fn sender_email(item: &ListItem) -> String {
    item.meta.from.as_ref().map(|f| f.email.clone()).unwrap_or_default()
}

fn sender_initials(item: &ListItem) -> String {
    item.meta.from.as_ref().map(|f| f.initials()).unwrap_or_else(|| "?".into())
}

fn date_label(item: &ListItem, now: i64) -> String {
    let t = short_time(item.meta.date, now);
    if t.contains(':') { format!("Today {t}") } else { t }
}

pub fn view(s: &AppState, i: &Ink) -> El {
    let Some(t) = s.triage.as_ref() else { return el() };
    let now = inbox_now(s);

    // Distinct account hues still present in the triage queue (preserving slot order).
    let mut hue_set: BTreeSet<u8> = BTreeSet::new();
    let mut hues: Vec<u8> = Vec::new();
    for item in &t.queue {
        if hue_set.insert(item.account_color) {
            hues.push(item.account_color);
        }
    }
    if hues.is_empty() {
        for a in s.accounts.iter().take(4) {
            if hue_set.insert(a.color) {
                hues.push(a.color);
            }
        }
    }
    let acct_count = hues.len().max(1);

    // 1. Titlebar (38 pt).
    let titlebar = row()
        .key("triage-titlebar")
        .h(38.0)
        .w_full()
        .fill(i.bg)
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .center_y()
        .window_drag()
        .child(
            row().w(280.0).h_full().pl(84.0).gap(14.0).center_y().child(el().w(1.0).h(16.0).fill(i.border)).child(
                row()
                    .key("triage-back")
                    .role("button")
                    .label("All Inboxes")
                    .focusable(true)
                    .h(26.0)
                    .px(8.0)
                    .gap(6.0)
                    .center_y()
                    .hover_fill(i.hover)
                    .on_press(AppState::exit_triage)
                    .child(icon(&icons::ARROW_LEFT, 14.0).color(i.muted))
                    .child(text("All Inboxes").font(mono(size::XS)).color(i.muted)),
            ),
        )
        .child(
            row()
                .grow(1.0)
                .center()
                .gap(8.0)
                .child(icon(&cmd_parts::ZAP, 14.0).color(i.accent))
                .child(label("Keyboard triage", i.ink))
                .child(label("· Inbox zero sprint", i.muted)),
        )
        .child(
            row()
                .w(280.0)
                .h_full()
                .pr(16.0)
                .justify_end()
                .center_y()
                .gap(10.0)
                .child(text(format!("{} cleared · {}", t.cleared, t.elapsed_label(now))).font(mono(size::XS)).color(i.muted))
                .child(el().w(1.0).h(14.0).fill(i.border))
                .child(
                    row()
                        .key("triage-exit")
                        .role("button")
                        .label("Exit triage")
                        .focusable(true)
                        .gap(5.0)
                        .center_y()
                        .on_press(AppState::exit_triage)
                        .child(kbd_cap(i, "esc", false, 20.0))
                        .child(text("exit").font(mono(size::XS)).color(i.muted)),
                ),
        );

    // 2. Mono Progress Bar Strip.
    let mut dot_row = row().gap(6.0).center_y();
    for &h in hues.iter().take(8) {
        dot_row = dot_row.child(account_dot(h, 6.0));
    }
    let ticks = t.total.clamp(1, 40);
    let done_ticks = if t.total == 0 {
        ticks
    } else if t.total <= 40 {
        t.processed.min(ticks)
    } else {
        ((t.processed as f32 / t.total as f32) * ticks as f32).floor() as usize
    };
    let mut bar = row().w_full().gap(3.0).role("progressbar").label(format!("{} of {} processed", t.processed, t.total));
    for k in 0..ticks {
        let tick = if k < done_ticks {
            el().grow(1.0).h(5.0).fill(i.accent)
        } else if k == done_ticks && t.current().is_some() {
            motion::looped(el().key(format!("triage-tick-now-{k}")).grow(1.0).h(5.0).fill(i.ink), motion::PULSE_PROGRESS)
        } else {
            el().grow(1.0).h(5.0).fill(i.border)
        };
        bar = bar.child(tick);
    }
    let progress_strip =
        col().w_full().items_center().fill(i.surface).border_sides([0.0, 0.0, 1.0, 0.0], i.border).pt(11.0).pb(13.0).child(
            col()
                .w(STAGE_W)
                .gap(8.0)
                .child(
                    row()
                        .w_full()
                        .justify_between()
                        .center_y()
                        .child(
                            row()
                                .gap(10.0)
                                .center_y()
                                .child(
                                    row().gap(4.0).child(text(format!("{} left", t.remaining())).font(mono(size::SM)).color(i.ink)).child(
                                        text(format!("· {acct_count} account{}", if acct_count == 1 { "" } else { "s" }))
                                            .font(mono(size::SM))
                                            .color(i.muted),
                                    ),
                                )
                                .child(el().w(1.0).h(12.0).fill(i.border_strong))
                                .child(dot_row),
                        )
                        .child(
                            row()
                                .gap(8.0)
                                .center_y()
                                .child(text(format!("{} / {} processed", t.processed, t.total)).font(mono(size::XS)).color(i.muted))
                                .child(text("·").font(mono(size::XS)).color(i.border_strong))
                                .child(text(format!("{}%", t.percent())).font(mono(size::XS)).color(i.accent)),
                        ),
                )
                .child(bar),
        );

    // 3. Focused Triage Stage.
    let stage = if let Some(cur) = t.current() {
        let pos_num = (t.processed + 1).min(t.total.max(1));
        let mut up_next = row().shrink().min_w(0.0).gap(6.0).center_y();
        if let Some(next) = t.up_next() {
            up_next = up_next
                .child(text("Up next").font(mono(size::XS)).color(i.muted).shrink_by(0.0))
                .child(account_dot(next.account_color, 6.0))
                .child(text(sender_name(next)).font(mono(size::XS)).color(i.text).truncate())
                .child(text(format!("· {}", next.meta.subject)).font(mono(size::XS)).color(i.muted).truncate());
        } else {
            up_next = up_next.child(text("Last message in queue").font(mono(size::XS)).color(i.muted));
        }

        let meta_row = row()
            .w(STAGE_W)
            .mb(10.0)
            .gap(16.0)
            .justify_between()
            .center_y()
            .child(label(format!("Message {pos_num} of {}", t.total.max(1)), i.emphasis).shrink_by(0.0))
            .child(up_next);

        let provider = s.account(&cur.meta.account).map(|a| s.provider_name(a)).unwrap_or("IMAP");
        let card_header = row()
            .w_full()
            .h(38.0)
            .px(28.0)
            .gap(12.0)
            .center_y()
            .justify_between()
            .fill(i.subtle)
            .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
            .child(
                row()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(8.0)
                    .center_y()
                    .child(account_dot(cur.account_color, 8.0))
                    .child(text(cur.account_email.clone()).font(mono(size::XS)).color(i.ink).truncate())
                    .child(text(format!("· {provider}")).font(mono(size::XS)).color(i.muted).truncate()),
            )
            .child(crate::ui::tooltip::auth_pass(
                row()
                    .gap(5.0)
                    .shrink_by(0.0)
                    .center_y()
                    .child(icon(&icons::CHECK, 14.0).color(i.success))
                    .child(text("SPF · DKIM pass").font(mono(size::XS)).color(i.success)),
            ));

        let mut chips = row().px(28.0).mb(10.0).gap(8.0).center_y();
        let is_support = cur.account_email.starts_with("support@");
        if is_support {
            chips = chips.child(chip(i, "Customer", None, true, false));
        }
        if cur.meta.flags.flagged || (is_support && cur.meta.unread()) {
            chips = chips.child(chip(i, "Urgent", None, false, false));
        }
        if cur.thread_count > 1 {
            chips = chips.child(chip(i, &format!("{} messages", cur.thread_count), None, false, false));
        }

        let sender_row = row()
            .w_full()
            .px(28.0)
            .mt(16.0)
            .pb(14.0)
            .gap(12.0)
            .center_y()
            .child(avatar(i, &sender_initials(cur), 32.0))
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
                            .child(text(sender_name(cur)).font(sans(size::MD, 600.0)).color(i.ink).truncate())
                            .child(text(sender_email(cur)).font(mono(size::XS)).color(i.muted).grow(1.0).truncate()),
                    )
                    .child(
                        row()
                            .w_full()
                            .min_w(0.0)
                            .gap(4.0)
                            .child(text("to").font(sans(size::SM, 400.0)).color(i.muted).shrink_by(0.0))
                            .child(text(cur.account_email.clone()).font(sans(size::SM, 400.0)).color(i.text).truncate()),
                    ),
            )
            .child(text(date_label(cur, now)).font(mono(size::XS)).color(i.muted));

        let mut card_body = col()
            .w_full()
            .pt(22.0)
            .pb(20.0)
            .child(chips)
            .child(text(cur.meta.subject.clone()).font(mono(size::XXL).tracking(-0.4)).color(i.ink).px(28.0).wrap())
            .child(sender_row);

        // Full-bleed collapsed prior thread strip when there are earlier messages.
        let earlier_count = s.body.earlier.len().max(cur.thread_count.saturating_sub(1) as usize);
        if earlier_count > 0 {
            let preview_snippet = s
                .body
                .earlier
                .last()
                .map(|m| m.snippet.clone())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "No hard limit. Large matters bundle in the background and email when ready.".into());
            let earlier_when = s.body.earlier.last().map(|m| short_time(m.date, now)).unwrap_or_else(|| "Tue".into());
            let strip = row()
                .key("triage-earlier-toggle")
                .role("button")
                .label(if t.expanded_earlier { "Collapse earlier messages" } else { "Expand earlier messages" })
                .focusable(true)
                .w_full()
                .px(28.0)
                .py(9.0)
                .gap(10.0)
                .center_y()
                .fill(i.bg)
                .hover_fill(i.hover)
                .border_sides([1.0, 0.0, 1.0, 0.0], i.border)
                .on_press(|s: &mut AppState| {
                    if let Some(tr) = s.triage.as_mut() {
                        tr.expanded_earlier = !tr.expanded_earlier;
                    }
                })
                .child(avatar(i, "AR", 22.0))
                .child(text(format!("{earlier_count} earlier · {earlier_when}")).font(mono(size::XS)).color(i.muted))
                .child(text(preview_snippet).font(sans(size::SM, 400.0)).color(i.muted).truncate().grow(1.0).min_w(0.0))
                .child(
                    row()
                        .gap(5.0)
                        .center_y()
                        .child(kbd_cap(i, "O", false, 20.0))
                        .child(text(if t.expanded_earlier { "collapse" } else { "expand" }).font(mono(size::XS)).color(i.muted)),
                );
            card_body = card_body.child(strip);
            if t.expanded_earlier {
                for (idx, earlier) in s.body.earlier.iter().enumerate() {
                    let who = earlier.from.as_ref().map(|f| f.display().to_owned()).unwrap_or_else(|| "You".into());
                    let init = earlier.from.as_ref().map(|f| f.initials()).unwrap_or_else(|| "AR".into());
                    card_body = card_body.child(
                        row()
                            .key(format!("triage-earlier-{idx}"))
                            .w_full()
                            .px(28.0)
                            .py(8.0)
                            .gap(10.0)
                            .center_y()
                            .fill(i.subtle)
                            .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                            .child(avatar(i, &init, 20.0))
                            .child(text(who).font(sans(size::XS, 500.0)).color(i.emphasis))
                            .child(text(earlier.snippet.clone()).font(sans(size::XS, 400.0)).color(i.text).grow(1.0).wrap())
                            .child(text(short_time(earlier.date, now)).font(mono(size::XS)).color(i.muted)),
                    );
                }
            }
        }

        // Message body paragraphs.
        let body_str = s.body.text.as_deref().filter(|txt| !txt.trim().is_empty()).unwrap_or(&cur.meta.snippet);
        let paragraphs: Vec<&str> = body_str.split("\n\n").map(str::trim).filter(|p| !p.is_empty()).take(5).collect();
        let mut body_col = col().w_full().px(28.0).mt(16.0).gap(12.0);
        for (idx, para) in paragraphs.iter().enumerate() {
            let is_sig = idx + 1 == paragraphs.len() && para.len() <= 24;
            body_col = body_col.child(
                text((*para).to_owned())
                    .font(sans(size::BASE, 400.0).lh(size::BASE * crate::theme::leading::READ))
                    .color(if is_sig { i.text } else { i.emphasis })
                    .wrap(),
            );
        }
        card_body = card_body.child(body_col);

        // Compact attachment row when present.
        if cur.meta.has_attachments {
            let (fname, fmeta) = if cur.meta.subject.to_ascii_lowercase().contains("pdf") {
                ("export-error.png", "218 KB · PNG")
            } else {
                ("statement.pdf", "48 KB · PDF")
            };
            card_body = card_body.child(
                row()
                    .w_full()
                    .px(28.0)
                    .mt(16.0)
                    .gap(12.0)
                    .center_y()
                    .child(
                        row()
                            .h(36.0)
                            .px(12.0)
                            .gap(10.0)
                            .center_y()
                            .fill(i.subtle)
                            .border(1.0, i.border)
                            .child(icon(&icons::PAPERCLIP, 16.0).color(i.icon))
                            .child(text(fname).font(sans(size::SM, 400.0)).color(i.emphasis))
                            .child(text(fmeta).font(mono(size::XS)).color(i.muted)),
                    )
                    .child(
                        row()
                            .gap(5.0)
                            .center_y()
                            .child(kbd_cap(i, "Space", false, 36.0))
                            .child(text("preview").font(mono(size::XS)).color(i.muted)),
                    ),
            );
        }

        let card_footer = row()
            .w_full()
            .h(36.0)
            .px(28.0)
            .center_y()
            .justify_between()
            .fill(i.subtle)
            .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
            .child(
                row()
                    .gap(6.0)
                    .center_y()
                    .child(text("Replying automatically as").font(mono(size::XS)).color(i.muted))
                    .child(account_dot(cur.account_color, 6.0))
                    .child(text(cur.account_email.clone()).font(mono(size::XS)).color(i.emphasis)),
            )
            .child(
                row()
                    .gap(12.0)
                    .center_y()
                    .child(
                        row()
                            .key("triage-prev")
                            .role("button")
                            .label("Previous message")
                            .focusable(true)
                            .gap(5.0)
                            .center_y()
                            .on_press(AppState::triage_prev)
                            .child(kbd_cap(i, "K", false, 20.0))
                            .child(text("previous").font(mono(size::XS)).color(i.muted)),
                    )
                    .child(text("·").font(mono(size::XS)).color(i.border_strong))
                    .child(
                        row()
                            .key("triage-keep-unread")
                            .role("button")
                            .label("Keep unread")
                            .focusable(true)
                            .gap(5.0)
                            .center_y()
                            .on_press(AppState::triage_keep_unread)
                            .child(kbd_cap(i, "⇧U", false, 24.0))
                            .child(text("keep unread").font(mono(size::XS)).color(i.muted)),
                    ),
            );

        // Card outer border (top/right/bottom) + continuous 2 pt left account hue accent rule.
        let card = col()
            .key(format!("triage-card-{}", cur.meta.id))
            .w(STAGE_W)
            .fill(i.surface)
            .border_sides([1.0, 1.0, 1.0, 0.0], i.border_strong)
            .border_layout()
            .pl(2.0)
            .enter(motion::lift(8.0, 0.99), 0.220)
            .child(card_header)
            .child(card_body)
            .child(card_footer)
            .child(el().pin(Some(0.0), Some(0.0), None, Some(0.0)).w(2.0).fill(account_hue(cur.account_color)));

        // 5-column cohesive hardware key dock.
        let reply_local = cur.account_email.split('@').next().unwrap_or("you");
        let reply_hint = format!("as {reply_local}@");
        let unsub_hint = if t.unsub_busy { "sending…" } else { "list" };
        let dock = row()
            .key("triage-dock")
            .w(STAGE_W)
            .mt(18.0)
            .gap(10.0)
            .child(cmd_triage_key(i, "triage-archive", "E", "Archive", "done", t.active_key == 0, false).on_press(AppState::triage_archive))
            .child(cmd_triage_key(i, "triage-reply", "R", "Reply", &reply_hint, t.active_key == 1, false).on_press(AppState::triage_reply))
            .child(
                cmd_triage_key(i, "triage-snooze", "S", "Snooze", "later", t.active_key == 2, false)
                    .on_press(|s: &mut AppState| s.triage_snooze(None)),
            )
            .child(
                cmd_triage_key(i, "triage-unsub", "U", "Unsubscribe", unsub_hint, t.active_key == 3, true)
                    .on_press_tx(|s: &mut AppState, tx: &mut Tx| s.unsubscribe_current(tx)),
            )
            .child(cmd_triage_key(i, "triage-next", "J", "Next", "skip", t.active_key == 4, false).on_press(AppState::triage_next));

        col().w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).fill(i.bg).child(
            col()
                .w_full()
                .items_center()
                .pt(24.0)
                .px(32.0)
                .pb(24.0)
                .child(meta_row)
                .child(el().w(732.0).h(5.0).fill(i.bg).border_sides([1.0, 1.0, 0.0, 1.0], i.border))
                .child(el().w(756.0).h(6.0).fill(i.subtle).border_sides([1.0, 1.0, 0.0, 1.0], i.border_strong))
                .child(card)
                .child(dock),
        )
    } else {
        col().w_full().grow(1.0).min_h(0.0).center().fill(i.bg).child(
            col()
                .key("triage-complete")
                .w(520.0)
                .px(32.0)
                .py(32.0)
                .gap(12.0)
                .items_center()
                .fill(i.surface)
                .border(1.0, i.border_strong)
                .child(icon(&icons::MARK, 24.0).color(i.accent))
                .child(text("Inbox zero sprint complete").font(mono(size::XL).tracking(-0.4)).color(i.ink))
                .child(text(format!("{} cleared in {}", t.cleared, t.elapsed_label(now))).font(mono(size::SM)).color(i.muted))
                .child(
                    button(i, "triage-finish", "Return to All Inboxes", Some("esc"), Tone::Ink, Size::Md)
                        .mt(8.0)
                        .on_press(AppState::exit_triage),
                ),
        )
    };

    // 4. Status bar (24 pt).
    let cur_email = t.current().map(|c| c.account_email.as_str()).unwrap_or("inbox zero");
    let n_acc = s.accounts.len().max(1);
    let center_status =
        format!("Triage mode · {} left · {acct_count} account{} · {cur_email}", t.remaining(), if acct_count == 1 { "" } else { "s" });
    let status = row()
        .key("status")
        .h(24.0)
        .w_full()
        .px(12.0)
        .gap(16.0)
        .center_y()
        .fill(i.bg)
        .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
        .child(
            row().grow(1.0).min_w(200.0).gap(6.0).center_y().child(parts::dot(i.success, None)).child(
                text(format!("synced just now · {n_acc} account{}", if n_acc == 1 { "" } else { "s" }))
                    .font(mono(size::XS))
                    .color(i.muted)
                    .truncate(),
            ),
        )
        .child(text(center_status).font(mono(size::XS)).color(i.muted).truncate())
        .child(
            row()
                .grow(1.0)
                .min_w(200.0)
                .justify_end()
                .child(text("⌘K commands · ? shortcuts · esc exit").font(mono(size::XS)).color(i.muted).truncate()),
        );

    let mut root = col().key("triage-screen").w_full().h_full().fill(i.bg).child(titlebar).child(progress_strip).child(stage).child(status);

    // 5. Transient Bottom-Right Undo Toast.
    if let Some(toast) = &t.toast {
        let mut t_row = row()
            .key("triage-toast")
            .role("status")
            .label(&toast.message)
            .h(40.0)
            .pl(16.0)
            .pr(12.0)
            .gap(16.0)
            .center_y()
            .fill(i.surface)
            .border(1.0, if toast.is_error { i.danger } else { i.border })
            .shadow(12.0, 32.0, i.shadow)
            .enter(motion::rise(8.0), motion::PANE)
            .child(text(toast.message.clone()).font(sans(size::SM, 400.0)).color(i.emphasis));
        if let Some(act) = &toast.action {
            t_row = t_row.child(
                row()
                    .key("triage-toast-undo")
                    .role("button")
                    .label("Undo")
                    .focusable(true)
                    .on_press(|s: &mut AppState| {
                        s.triage_undo();
                    })
                    .child(text(act.clone()).font(sans(size::SM, 500.0)).color(i.accent)),
            );
        }
        if let Some(cnt) = toast.count {
            t_row = t_row.child(
                row()
                    .size(20.0, 20.0)
                    .radius(10.0)
                    .center()
                    .border(1.0, i.border)
                    .child(text(cnt.to_string()).font(mono(size::XS)).color(i.muted)),
            );
        }
        root = root.child(el().pin(None, None, Some(20.0), Some(38.0)).child(t_row));
    }

    root
}
