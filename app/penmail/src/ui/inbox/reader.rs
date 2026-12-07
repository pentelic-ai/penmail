//! The reading pane: tags, participants / tracker-blocked pill, subject, route bar with
//! SPF/DKIM/DMARC badge, Package I summary-card slot, remote-image privacy bar, expandable
//! earlier messages & collapse gap, plain-text / code-block / quote-folding / HTML email
//! canvas, inline image previews, attachment strip/grid with Quick Look + Finder drag-out,
//! ICS calendar invite card, link card, and Package C docked-reply slot.

use pm_core::{Attachment, AuthTone, CalendarInvite, MessageId, MessageMeta, RsvpStatus};
use rune::{El, ScrollPos, ScrollSource, ScrollSpec, Tx, col, el, icon, row, text};

use crate::icons;
use crate::keys::Command;
use crate::motion::{self, Enter};
use crate::reader_state::{
    CodeLine, ForwardedExcerpt, HtmlCanvasPreview, InlineImagePreview, InlineSchematic, InlineSpan, LinkCard, PlainBlock, SummarySlot,
    ThreadNavTarget, article_key, earlier_row_key, parse_plain_blocks, sender_domain, split_quoted_text,
};
use crate::state::AppState;
use crate::theme::{Ink, account_hue, mono, paper_ink, sans, size};
use crate::ui::parts::{self, ProviderBadgeSize, Size, Tone, account_dot, avatar, button, kbd, label, provider_badge};
use crate::ui::quick_look::file_icon;
use crate::ui::tooltip;

use super::row::{now, short_time};

/// A single collapsed earlier message row (`ReadCollapsedMsg`), or its expanded body when clicked.
fn earlier_row(s: &AppState, i: &Ink, m: &MessageMeta, now: i64) -> El {
    let from = m.from.as_ref().map(|f| f.display().to_owned()).unwrap_or_default();
    let email = m.from.as_ref().map(|f| f.email.clone()).unwrap_or_default();
    let initials = m.from.as_ref().map(|f| f.initials()).unwrap_or_default();
    let expanded = s.reader.expanded_earlier.contains(&m.id);
    let focused = s.reader.focused_thread_item.as_ref() == Some(&ThreadNavTarget::Earlier(m.id.clone()));
    let unread = m.unread();
    let id = m.id.clone();

    let row_key = earlier_row_key(&m.id);
    if !expanded {
        let mut r = row()
            .key(row_key)
            .role("button")
            .label(format!("Expand message from {from}"))
            .focusable(true)
            .w_full()
            .h(36.0)
            .gap(12.0)
            .center_y()
            .fill(if focused { i.hover } else { rune::Color::TRANSPARENT })
            .hover_fill(i.hover)
            .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
            .on_press(move |s: &mut AppState| {
                s.reader.focused_thread_item = Some(ThreadNavTarget::Earlier(id.clone()));
                s.toggle_earlier_message(&id);
            });
        if focused {
            r = r.child(el().pin(Some(0.0), Some(0.0), None, Some(0.0)).w(2.0).fill(i.accent));
        }
        let r = tooltip::cmd_label(r, &s.keymap, format!("Expand message from {from}"), Command::ToggleThreadMessage);
        let r = tooltip::cmd_row(r, &s.keymap, Command::NextThreadMessage);
        let r = tooltip::cmd_row(r, &s.keymap, Command::PrevThreadMessage);
        let sender_el = if unread {
            row()
                .w(104.0)
                .gap(6.0)
                .center_y()
                .child(el().size(6.0, 6.0).radius(3.0).fill(i.accent))
                .child(text(from).font(sans(size::SM, 600.0)).color(i.ink).grow(1.0).min_w(0.0).truncate())
        } else {
            text(from).font(sans(size::SM, 400.0)).color(i.emphasis).w(104.0).truncate()
        };
        return r
            .child(avatar(i, &initials, 24.0))
            .child(sender_el)
            .child(text(m.snippet.clone()).font(sans(size::SM, 400.0)).color(if unread { i.text } else { i.muted }).grow(1.0).truncate())
            .child(text(short_time(m.date, now)).font(mono(size::XS)).color(i.muted));
    }

    let body_text = s.reader.expanded_bodies.get(&m.id).cloned().unwrap_or_else(|| m.snippet.clone());
    let to = m.to.first().map(|a| a.email.clone()).unwrap_or_default();
    let mut header = row()
        .key(row_key)
        .role("button")
        .label(format!("Collapse message from {from}"))
        .focusable(true)
        .w_full()
        .gap(12.0)
        .center_y()
        .fill(if focused { i.hover } else { rune::Color::TRANSPARENT })
        .hover_fill(i.hover)
        .on_press(move |s: &mut AppState| {
            s.reader.focused_thread_item = Some(ThreadNavTarget::Earlier(id.clone()));
            s.toggle_earlier_message(&id);
        });
    if focused {
        header = header.child(el().pin(Some(0.0), Some(0.0), None, Some(0.0)).w(2.0).fill(i.accent));
    }
    let header = tooltip::cmd_label(header, &s.keymap, format!("Collapse message from {from}"), Command::ToggleThreadMessage);
    let header = tooltip::cmd_row(header, &s.keymap, Command::NextThreadMessage);
    let header = tooltip::cmd_row(header, &s.keymap, Command::PrevThreadMessage);
    col()
        .key(format!("earlier-open-{}", m.id.as_str().replace('/', "-")))
        .w_full()
        .py(12.0)
        .gap(10.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .enter(motion::rise(4.0), motion::ROW)
        .child(
            header
                .child(avatar(i, &initials, 32.0))
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(
                            row()
                                .gap(8.0)
                                .center_y()
                                .child(text(from).font(sans(size::SM, 600.0)).color(i.ink))
                                .child(text(email).font(sans(size::XS, 400.0)).color(i.muted).truncate()),
                        )
                        .child(text(format!("to {to}")).font(sans(size::XS, 400.0)).color(i.muted).truncate()),
                )
                .child(text(short_time(m.date, now)).font(mono(size::XS)).color(i.muted)),
        )
        .child(text(body_text).font(sans(size::MD, 400.0).lh(22.0)).color(i.emphasis).pl(44.0).wrap().selectable(true))
}

pub(super) fn reader(s: &AppState, i: &Ink, reader_w: f32) -> El {
    let compact_w = reader_w < 430.0;
    if s.folder == crate::state::Folder::Outbox {
        return outbox_reader(s, i);
    }
    if s.has_bulk_selection() {
        return super::panels::bulk_summary(s, i);
    }
    if s.folder == crate::state::Folder::SmartView(pm_store::SmartView::FollowUps) {
        return super::panels::follow_up_reader(s, i);
    }
    let Some(it) = s.selected_item() else {
        return col()
            .key("reader")
            .grow(1.0)
            .min_w(0.0)
            .h_full()
            .center()
            .fill(i.surface)
            .child(icon(&icons::MARK, 32.0).color(i.border_strong))
            .child(text("No message selected").font(mono(size::SM)).color(i.muted).mt(12.0));
    };
    if s.sys.force_reader_skeleton || s.sys.reader_skeleton_visible {
        return col().key("reader").grow(1.0).min_w(0.0).h_full().min_h(0.0).fill(i.surface).child(
            col()
                .key("reader-scroll")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .pt(28.0)
                .px(40.0)
                .pb(24.0)
                .child(col().w_full().max_w(680.0).child(crate::ui::skeleton::reader_skeleton(i))),
        );
    }
    let m = &it.meta;
    let now = now(s);
    let provider_choice = s.account(&m.account).map(|a| s.provider_choice(a)).unwrap_or(crate::state::ProviderChoice::OtherImap);
    let provider = s
        .reader
        .route_provider_override
        .clone()
        .unwrap_or_else(|| s.account(&m.account).map(|a| s.provider_name(a).to_owned()).unwrap_or_default());
    let from = m.from.clone().unwrap_or_else(|| pm_core::Address::new(None, ""));
    let to_line = {
        let to =
            if m.to.is_empty() { it.account_email.clone() } else { m.to.iter().map(|a| a.email.as_str()).collect::<Vec<_>>().join(", ") };
        if m.cc.is_empty() {
            format!("to {to}")
        } else {
            let cc = m.cc.iter().map(|a| a.email.as_str()).collect::<Vec<_>>().join(", ");
            format!("to {to} · cc {cc}")
        }
    };

    // Optional top meta row: thread tags + right participants stack or tracker-blocked badge.
    let meta_row = (!s.reader.tags.is_empty() || !s.reader.participants.is_empty() || s.reader.blocked_trackers > 0).then(|| {
        let mut left = row().gap(6.0).center_y();
        for t in &s.reader.tags {
            let mut tag = row().h(20.0).px(7.0).gap(5.0).center_y().fill(i.subtle).border(1.0, i.border);
            if t.dot {
                tag = tag.child(el().size(6.0, 6.0).radius(3.0).fill(i.accent));
            }
            tag = tag.child(text(t.label.clone()).font(sans(size::XS, 400.0)).color(i.text));
            left = left.child(tag);
        }
        let mut r = row().w_full().mb(8.0).justify_between().center_y().gap(12.0).child(left);
        if s.reader.blocked_trackers > 0 {
            let n = s.reader.blocked_trackers;
            r = r.child(
                row()
                    .key("tracker-pill")
                    .h(22.0)
                    .px(8.0)
                    .gap(6.0)
                    .center_y()
                    .fill(i.success.alpha(0.10))
                    .border(1.0, i.success.alpha(0.28))
                    .child(icon(&icons::SHIELD_CHECK, 13.0).color(i.success))
                    .child(text(format!("{n} tracker{} blocked", if n == 1 { "" } else { "s" })).font(mono(size::XS)).color(i.success)),
            );
        } else if !s.reader.participants.is_empty() {
            let mut stack = row().gap(2.0).center_y();
            for p in &s.reader.participants {
                stack = stack.child(
                    row()
                        .size(20.0, 20.0)
                        .radius(10.0)
                        .center()
                        .fill(i.hover)
                        .border(1.0, i.border)
                        .child(text(p.initials.clone()).font(mono(10.0)).color(i.emphasis)),
                );
            }
            r = r.child(
                row()
                    .gap(8.0)
                    .center_y()
                    .child(stack)
                    .child(text(format!("{} participants", s.reader.participants.len())).font(mono(size::XS)).color(i.muted)),
            );
        }
        r
    });

    // Route bar (`ReadRouteBar`): provider badge, "Landed in <addr> · <provider>", SPF/DKIM/DMARC badge.
    // F (`states-03`): offline, the route's right side says how fresh the cached copy is.
    let auth_badge: El = match s.reader.auth.as_ref().filter(|_| s.sys.network_online).and_then(|a| a.badge().map(|b| (a, b))) {
        Some((auth, (label_text, AuthTone::Pass))) => tooltip::auth_badge(
            row()
                .key("auth-badge")
                .gap(6.0)
                .center_y()
                .child(icon(&icons::CHECK, 14.0).color(i.success))
                .child(text(label_text).font(mono(size::XS)).color(i.success)),
            auth,
        ),
        Some((auth, (label_text, AuthTone::Warn))) => tooltip::auth_badge(
            row()
                .key("auth-badge")
                .gap(6.0)
                .center_y()
                .child(icon(&icons::ALERT_TRIANGLE, 14.0).color(i.warning))
                .child(text(label_text).font(mono(size::XS)).color(i.warning)),
            auth,
        ),
        Some((auth, (label_text, AuthTone::Neutral))) => tooltip::auth_badge(
            row().key("auth-badge").gap(6.0).center_y().child(text(label_text).font(mono(size::XS)).color(i.muted)),
            auth,
        ),
        // F (`states-03`): offline, the route says how fresh the cached copy is.
        None if !s.sys.network_online => text(s.cached_sync_label()).font(mono(size::XS)).color(i.muted).truncate(),
        None => text(format!("replies as {}", it.account_email)).font(mono(size::XS)).color(i.muted).truncate(),
    };

    let mut route = row()
        .key("reader-route-bar")
        .w_full()
        .mt(10.0)
        .min_h(34.0)
        .py(6.0)
        .px(12.0)
        .gap(8.0)
        .center_y()
        .fill(i.subtle)
        .border(1.0, i.border);
    if crate::onboarding::coach_step(s) == Some(0) {
        route = route.child(account_dot(it.account_color, 8.0));
    }
    route = route
        .child(provider_badge(i, provider_choice, ProviderBadgeSize::Sm))
        .child(
            row()
                .gap(5.0)
                .shrink()
                .center_y()
                .min_w(0.0)
                .children((!compact_w).then(|| text("Landed in").font(sans(size::XS, 400.0)).color(i.text).shrink_by(0.0)))
                .child(text(it.account_email.clone()).font(mono(size::XS)).color(i.emphasis).truncate())
                .children((!compact_w).then(|| text(format!("· {provider}")).font(sans(size::XS, 400.0)).color(i.muted).truncate())),
        )
        .child(el().grow(1.0).min_w(0.0))
        .child(auth_badge);
    if let Some(hue) = s.reader.route_accent_hue {
        route = route.child(el().pin(Some(0.0), Some(0.0), None, Some(0.0)).w(2.0).fill(account_hue(hue)));
    }

    // Slot for Package I (`reading-07` on-device AI summary card).
    // Package I's on-device summary (`reading-07`) where FoundationModels is available; B's
    // fixture slot otherwise (sample scenes). Absent when neither has one.
    let summary_slot = crate::ui::ai::summary_card(s, i).or_else(|| summary_card_slot(s.reader.summary_slot.as_ref(), i));

    // Privacy bar (`reading-06`): single slim row (<= 32 pt) placed directly above the HTML body
    // it applies to, not above the earlier-messages list.
    let privacy_bar = (s.body.blocked_images > 0 && !s.remote_images_allowed()).then(|| {
        let domain = sender_domain(&from.email);
        let mut bar = row()
            .key("privacy-bar")
            .w_full()
            .h(30.0)
            .mb(4.0)
            .pl(10.0)
            .pr(8.0)
            .gap(8.0)
            .center_y()
            .fill(i.subtle)
            .border(1.0, i.border)
            .child(el().pin(Some(0.0), Some(0.0), None, Some(0.0)).w(2.0).fill(i.warning))
            .child(icon(&icons::IMAGE_OFF, 14.0).color(i.warning))
            .child(text("Remote images blocked").font(sans(size::XS, 400.0)).color(i.emphasis).grow(1.0).min_w(0.0).truncate())
            .child(tooltip::cmd_label(
                row()
                    .key("load-images")
                    .role("button")
                    .label("Load images")
                    .focusable(true)
                    .h(22.0)
                    .px(8.0)
                    .shrink_by(0.0)
                    .center()
                    .fill(i.hover)
                    .hover_fill(i.border)
                    .border(1.0, i.border_strong)
                    .on_press(AppState::load_remote_images_once)
                    .child(text("Load images").font(sans(size::XS, 500.0)).color(i.ink)),
                &s.keymap,
                "Load remote images for this message",
                Command::LoadRemoteImages,
            ));
        if let Some(dom) = domain {
            bar = bar.child(text("·").font(mono(size::XS)).color(i.muted)).child(
                row()
                    .key("always-load-images")
                    .role("button")
                    .label(format!("Always load remote images for {dom}"))
                    .help(format!("Always load remote images from {dom}"))
                    .focusable(true)
                    .h(22.0)
                    .px(6.0)
                    .shrink()
                    .min_w(0.0)
                    .center()
                    .hover_fill(i.hover)
                    .on_press(AppState::always_allow_remote_images)
                    .child(text(format!("Always for {dom}")).font(sans(size::XS, 500.0)).color(i.accent).truncate()),
            );
        }
        bar
    });

    // Earlier collapsed messages + optional middle collapse gap (`reading-01`).
    let has_earlier = !s.body.earlier.is_empty() || s.reader.collapse_gap.is_some();
    let earlier_block = has_earlier.then(|| {
        let mut earlier = col().w_full().mt(10.0).border_sides([1.0, 0.0, 0.0, 0.0], i.border);
        if s.reader.collapse_gap.is_some() && s.reader.collapse_gap_expanded {
            for em in s.ordered_earlier_messages() {
                earlier = earlier.child(earlier_row(s, i, &em, now));
            }
        } else {
            let insert_at = s.reader.collapse_gap.as_ref().map(|g| g.insert_at.min(s.body.earlier.len()));
            for (idx, e) in s.body.earlier.iter().enumerate() {
                if insert_at == Some(idx)
                    && let Some(gap) = &s.reader.collapse_gap
                {
                    let gap_focused = s.reader.focused_thread_item == Some(ThreadNavTarget::CollapseGap);
                    let noun = if gap.count == 1 { "message" } else { "messages" };
                    let summary_text = if gap.names.is_empty() {
                        format!("{} earlier {noun} collapsed", gap.count)
                    } else {
                        format!("{} earlier {noun} collapsed · {}", gap.count, gap.names)
                    };
                    let mut gap_row = row()
                        .key("collapse-gap")
                        .role("button")
                        .label(format!("Expand {} collapsed {noun}", gap.count))
                        .focusable(true)
                        .w_full()
                        .h(28.0)
                        .gap(12.0)
                        .center_y()
                        .fill(if gap_focused { i.hover } else { rune::Color::TRANSPARENT })
                        .hover_fill(i.hover)
                        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                        .on_press(|s: &mut AppState| {
                            s.reader.focused_thread_item = Some(ThreadNavTarget::CollapseGap);
                            s.toggle_collapse_gap();
                        });
                    if gap_focused {
                        gap_row = gap_row.child(el().pin(Some(0.0), Some(0.0), None, Some(0.0)).w(2.0).fill(i.accent));
                    }
                    gap_row = gap_row
                        .child(
                            row().w(24.0).center().child(
                                row()
                                    .size(20.0, 20.0)
                                    .center()
                                    .fill(i.subtle)
                                    .border(1.0, if gap.unread_count > 0 { i.accent } else { i.border })
                                    .child(text(gap.count.to_string()).font(mono(size::XS)).color(if gap.unread_count > 0 {
                                        i.accent
                                    } else {
                                        i.emphasis
                                    })),
                            ),
                        )
                        .child(text(summary_text).font(mono(size::XS)).color(i.text).truncate());
                    if gap.unread_count > 0 {
                        gap_row = gap_row.child(
                            row()
                                .key("collapse-gap-unread")
                                .gap(5.0)
                                .shrink_by(0.0)
                                .center_y()
                                .child(el().size(5.0, 5.0).radius(2.5).fill(i.accent))
                                .child(text(format!("{} unread", gap.unread_count)).font(mono(size::XS)).color(i.accent)),
                        );
                    }
                    gap_row = gap_row
                        .child(el().grow(1.0).h(1.0).fill(i.border))
                        .child(text(gap.dates.clone()).font(mono(size::XS)).color(i.muted));
                    let gap_row = tooltip::cmd_label(
                        gap_row,
                        &s.keymap,
                        format!("Expand {} collapsed {noun}", gap.count),
                        Command::ToggleThreadMessage,
                    );
                    let gap_row = tooltip::cmd_row(gap_row, &s.keymap, Command::ToggleExpandThread);
                    earlier = earlier.child(gap_row);
                }
                earlier = earlier.child(earlier_row(s, i, e, now));
            }
        }
        earlier
    });

    // Open message header (`ReadMsgHeader`).
    let sender_avatar = if let Some(preview) = &s.reader.html_preview {
        let p = paper_ink();
        row()
            .size(36.0, 36.0)
            .center()
            .fill(p.surface)
            .border(1.0, p.border_strong)
            .child(text(preview.brand.clone()).font(sans(size::XS, 600.0)).color(p.accent))
    } else {
        avatar(i, &from.initials(), 34.0)
    };

    let open_focused = s.reader.focused_thread_item == Some(ThreadNavTarget::OpenMessage);
    let mut head = row().key("reader-open-head").w_full().mt(if has_earlier { 0.0 } else { 8.0 }).pt(12.0).pb(10.0).gap(12.0).items_start();
    if has_earlier {
        head = tooltip::cmd(head, &s.keymap, Command::PrevThreadMessage);
        head = tooltip::cmd_row(head, &s.keymap, Command::NextThreadMessage);
        head = tooltip::cmd_row(head, &s.keymap, Command::ToggleExpandThread);
    }
    if open_focused {
        head = head.child(el().pin(Some(10.0), Some(10.0), None, Some(-8.0)).w(2.0).fill(i.accent));
    }
    let head = head.child(sender_avatar).child(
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
                    .child(text(from.display().to_owned()).font(sans(size::MD, 600.0)).color(i.ink).truncate())
                    .child(text(from.email.clone()).font(sans(size::SM, 400.0)).color(i.muted).grow(1.0).truncate())
                    .child(text(full_time(m.date, now)).font(mono(size::XS)).color(i.muted)),
            )
            .child(text(to_line).font(sans(size::SM, 400.0)).color(i.muted).truncate()),
    );

    // Message body: live WKWebView HTML slot, headless HTML email canvas preview, or native plain body.
    // F: a bounce (DSN) reads as a recovery card (`states-05`); a reply queued offline sits under
    // the message it answers (`states-03`).
    let bounce = s.sys.bounce.as_ref().filter(|b| b.message_id == m.id);
    let queued_reply = s.sys.queued_reply_for(&m.id);
    let content: El = if let Some(b) = bounce {
        let mut c = col().key("reader-bounce").w_full().gap(16.0).child(crate::ui::banners::bounce_card(i, b, false));
        if b.show_raw
            && let Some(raw_txt) = &s.body.text
        {
            c = c.child(plain_body(s, i, &m.id, raw_txt));
        }
        c
    } else if let Some(preview) = &s.reader.html_preview {
        html_canvas_preview(i, preview, !s.remote_images_allowed())
    } else if s.body.html.is_some() && !rune::is_headless() {
        // HTML mail: the sandboxed WKWebView (themed to match, clipped to `reader-scroll`) sits
        // inside this 1 pt bordered canvas frame (`reading-06-html-email`, see `main.rs`).
        let mut slot = el().key("reader-slot").role("document").label("Message body").focusable(true).w_full().fill(i.surface);
        if let Some(h) = s.reader.html_content_height {
            slot = slot.h(h.clamp(crate::reader_state::HTML_SLOT_MIN_H, crate::reader_state::HTML_SLOT_MAX_H));
        } else {
            slot = slot.grow(1.0).min_h(260.0);
        }
        col()
            .key("reader-slot-frame")
            .w_full()
            .mt(4.0)
            .padding(1.0)
            .fill(i.surface)
            .border(1.0, i.border_strong)
            .shadow(12.0, 32.0, i.shadow)
            .child(slot)
    } else if let Some(t) = &s.body.text {
        plain_body(s, i, &m.id, t)
    } else {
        text("Loading message…").font(mono(size::XS)).color(i.muted).mt(8.0)
    };
    let queued_reply_section = queued_reply.map(|q| {
        let user_initials =
            s.me.as_ref()
                .map(|me| pm_core::Address::new(me.user.name.as_deref(), me.user.email.clone()).initials())
                .unwrap_or_else(|| "AR".into());
        col()
            .key(format!("queued-reply-wrap-{}", q.id))
            .w_full()
            .mt(16.0)
            .pt(16.0)
            .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
            .child(crate::ui::banners::queued_reply_card(s, i, q, &user_initials, &short_time(q.updated_at, now)))
    });

    // A deploy alert (`inbox-09`) reads as structured metadata and the build log, not prose.
    let content = match &s.reader.deploy_alert {
        Some(alert) => deploy_alert_view(i, alert),
        None => content,
    };

    // Optional deployment meta footer (`reading-04`).
    let deploy_footer = s.reader.deploy_meta.as_ref().map(|(left, link_label, url)| {
        let url = url.clone();
        row()
            .w_full()
            .mt(8.0)
            .gap(12.0)
            .justify_between()
            .center_y()
            .child(text(left.clone()).font(mono(size::XS)).color(i.muted).truncate())
            .child(
                row()
                    .key("deploy-open-link")
                    .role("button")
                    .label(link_label.clone())
                    .focusable(true)
                    .gap(4.0)
                    .shrink_by(0.0)
                    .center_y()
                    .hover_fill(i.hover)
                    .on_press_tx(move |_: &mut AppState, tx: &mut Tx| parts::open(tx, &url))
                    .child(text(link_label.clone()).font(mono(size::XS)).color(i.accent))
                    .child(icon(&icons::ARROW_UP_RIGHT, 12.0).color(i.accent)),
            )
    });

    // Inline image preview 3-column grid (`reading-01`).
    let inline_grid = (!s.reader.inline_previews.is_empty()).then(|| inline_image_grid(i, &m.id, &s.reader.inline_previews));

    // File attachments strip or 2-column card grid (`inbox-unified` / `reading-09`).
    let attachments_section = attachments_view(s, i, &m.id);

    // Calendar invite card (`reading-01`).
    let invite_section = s.reader.invite.as_ref().map(|inv| invite_card(s, i, inv));

    // Link preview card (`reading-01`).
    let link_section = s.reader.link_card.as_ref().map(|card| link_card(i, card));

    // `thread-in`: each message's article is its own keyed element, so opening another (J/K, a
    // click) rises the new one 6 pt into place over `--dur-pane` while the old one fades out
    // under it (`thread-prev`). The HTML webview follows the slot's drawn rect.
    // Package A: cross-mailbox merged conversations (`inbox-06`) and the snoozed banner (`inbox-05`).
    let merged = s.inbox.merged_mode.then(|| s.inbox.merged_info.get(&m.id)).flatten().filter(|c| c.is_cross_account());
    let snooze_until = (s.folder == crate::state::Folder::Snoozed).then(|| s.inbox.snoozed_until.get(&m.id).copied()).flatten();
    let mut article = col().key(article_key(&m.id)).w_full().max_w(736.0).min_h(0.0);
    if let Some(mr) = meta_row {
        article = article.child(mr);
    } else if let Some(tags) = super::panels::header_tags(s, i, it, merged) {
        article = article.child(tags);
    }
    article = article.child(
        text(if m.subject.is_empty() { "(no subject)".to_owned() } else { m.subject.clone() })
            .key("reader-subject")
            .font(mono(size::XL).tracking(-0.40).lh(26.0))
            .color(i.ink)
            .wrap(),
    );
    if let Some(conv) = merged {
        article = article.child(super::panels::merged_route_bar(s, i, conv)).child(super::panels::merged_timeline(s, i, conv));
    } else {
        article = article.child(route);
        if let Some(until) = snooze_until {
            article = article.child(super::panels::snooze_banner(s, i, it, until));
        }
        article = article.children(summary_slot).children(earlier_block).child(
            col()
                .key("reader-open-msg")
                .w_full()
                .child(head)
                .children(privacy_bar)
                .child(content)
                .children(deploy_footer)
                .children(inline_grid)
                .children(attachments_section)
                .children(invite_section)
                .children(link_section)
                .children(queued_reply_section),
        );
    }

    let dense = !s.reader.inline_previews.is_empty() || s.reader.invite.is_some();
    let user_scrolled = s.reader.user_scrolled.clone();
    let scroll_pane = col()
        .key("reader-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .items_center()
        .pt(if dense { 14.0 } else { 18.0 })
        .px(if compact_w { 16.0 } else { 32.0 })
        .pb(28.0)
        .scroll(ScrollSpec { stick_bottom: false })
        .on_scroll_offset(move |pos: ScrollPos| {
            if matches!(pos.source, ScrollSource::Direct | ScrollSource::Momentum) {
                user_scrolled.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        })
        .child_exit(rune::Transition::opacity())
        .child_exit_motion(motion::out(motion::FAST))
        .child(article.transition(motion::rise(6.0)).transition_motion(motion::out(motion::PANE), motion::out(motion::FAST)));

    // Docked-reply slot at bottom of reading pane (for Package C inline composer, or compact trigger bar).
    // The bottom slot: Package C's docked inline reply/forward while composing (or lifting away
    // after send), A's cross-mailbox reply bar on a merged conversation, else B's resting bar.
    let composing_inline = s.compose.as_ref().is_some_and(|c| c.surface == crate::compose::ComposeSurface::Inline);
    let sending_here = s.sending_inline.as_ref().is_some_and(|si| si.source.as_ref() == Some(&m.id));
    let docked = if composing_inline || sending_here {
        Some(crate::ui::compose::inline_reply_slot(s, i))
    } else if s.sys.queued_reply_for(&m.id).is_some() {
        // `states-03`: the queued outgoing reply card already sits at the bottom of the thread,
        // leaving clean room for the floating offline toast without overlapping a resting bar.
        None
    } else if s.reader.deploy_alert.is_some() {
        Some(automated_alert_bar(i))
    } else {
        match merged.and_then(|conv| super::panels::merged_reply_bar(s, i, conv)) {
            Some(bar) => Some(bar),
            None => docked_reply_slot(s, i, it.account_color, &it.account_email, compact_w),
        }
    };

    // Quick replies (`reading-07`, keys 1-3) sit above the docked reply bar while composing isn't.
    let quick_replies = if composing_inline { None } else { crate::ui::ai::quick_replies(s, i) };

    // `cmp-grow`: persistent growth stack with a stable-key `fold_glide` row so the resting
    // quick-reply bar expands smoothly upward into the inline composer on `spring(PANE)`.
    let docked_stack = col()
        .key("reader-docked-stack")
        .w_full()
        .growth(rune::GrowthSpec { spring: motion::SPRING_PANE, ..rune::GrowthSpec::default() })
        .children(docked.map(|d| col().key("reader-docked-row").w_full().fold_glide(motion::spring(motion::PANE)).child(d)));

    col()
        .key("reader")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .fill(i.surface)
        .child(scroll_pane)
        .children(quick_replies)
        .child(docked_stack)
        .children(crate::ui::banners::offline_toast(s, i))
}

/// Slot for Package I (`reading-07` on-device AI summary card). Renders nothing when `None`
/// (honouring the product rule that the AI card is hidden where unavailable or turned off).
fn summary_card_slot(slot: Option<&SummarySlot>, i: &Ink) -> Option<El> {
    let slot = slot?;
    let mut card = col()
        .key("reader-summary-slot")
        .w_full()
        .mt(10.0)
        .padding(12.0)
        .gap(6.0)
        .fill(i.subtle)
        .border(1.0, i.border)
        .enter(motion::rise(4.0), motion::PANE)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(icon(&icons::SPARKLES, 14.0).color(i.accent))
                .child(label("On-device summary", i.emphasis))
                .child(el().grow(1.0))
                .child(text(format!("{} messages · Apple Intelligence", slot.message_count)).font(mono(size::XS)).color(i.muted)),
        );
    if !slot.collapsed {
        for b in &slot.bullets {
            card = card.child(text(format!("· {b}")).font(sans(size::SM, 400.0).lh(20.0)).color(i.text).wrap());
        }
    }
    Some(card)
}

/// Reusable collapsible forwarded-message card (`reading-04`, shared with Package C inline forward).
pub fn forwarded_card(i: &Ink, f: &ForwardedExcerpt, accent_hue: u8, expanded: bool) -> El {
    let mut box_el = col()
        .key("forwarded-card")
        .role("button")
        .label("Toggle forwarded message")
        .focusable(true)
        .w_full()
        .py(8.0)
        .pl(12.0)
        .pr(10.0)
        .gap(3.0)
        .fill(i.subtle)
        .hover_fill(i.hover)
        .border(1.0, i.border)
        .on_press(AppState::toggle_forwarded_card)
        .child(el().pin(Some(0.0), Some(0.0), None, Some(0.0)).w(2.0).fill(account_hue(accent_hue)))
        .child(
            row()
                .w_full()
                .justify_between()
                .center_y()
                .gap(8.0)
                .child(text(format!("Forwarded · {} · {}", f.sender, f.when)).font(mono(size::XS)).color(i.muted).truncate())
                .child(
                    row()
                        .shrink()
                        .min_w(0.0)
                        .gap(4.0)
                        .center_y()
                        .child(text("arrived at").font(mono(size::XS)).color(i.muted).shrink_by(0.0))
                        .child(text(f.arrived_at.clone()).font(mono(size::XS)).color(i.text).truncate()),
                ),
        );
    if expanded {
        box_el = box_el.child(text(f.full_body.clone()).font(sans(size::XS, 400.0).lh(18.0)).color(i.emphasis).mt(4.0).wrap());
    } else {
        box_el = box_el.child(text(f.preview.clone()).font(sans(size::XS, 400.0)).color(i.text).truncate());
    }
    box_el
}

/// Docked-reply slot at the bottom of the reader (Package C replaces/expands this for live inline
/// reply/forward; in resting state it shows the compact reply/forward trigger bar from Doop).
fn docked_reply_slot(s: &AppState, i: &Ink, hue: u8, account_email: &str, compact_w: bool) -> Option<El> {
    if let Some(fwd) = &s.reader.forwarded_excerpt {
        let strip = col()
            .key("reader-docked-slot")
            .w_full()
            .items_center()
            .py(10.0)
            .px(32.0)
            .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
            .fill(i.bg)
            .child(
                col()
                    .w_full()
                    .max_w(736.0)
                    .gap(8.0)
                    .child(forwarded_card(i, fwd, s.reader.route_accent_hue.unwrap_or(hue), s.reader.forwarded_expanded))
                    .child(
                        row()
                            .w_full()
                            .gap(12.0)
                            .justify_between()
                            .center_y()
                            .child(
                                row()
                                    .grow(1.0)
                                    .min_w(0.0)
                                    .gap(8.0)
                                    .center_y()
                                    .child(account_dot(hue, 6.0))
                                    .child(text(format!("Forward as {account_email}")).font(mono(size::XS)).color(i.muted).truncate()),
                            )
                            .child(tooltip::cmd(
                                button(
                                    i,
                                    "docked-forward-btn",
                                    "Forward",
                                    Some(&s.keymap.shortcut_string(Command::Forward)),
                                    Tone::Ghost,
                                    Size::Sm,
                                )
                                .on_press(|s: &mut AppState| s.open_answer(pm_core::DraftKind::Forward)),
                                &s.keymap,
                                Command::Forward,
                            )),
                    ),
            );
        return Some(strip);
    }

    let is_receipt_prompt = s.reader.reply_bar_prompt.as_deref().is_some_and(|p| p.starts_with("Forward"));
    let prompt_prefix = s.reader.reply_bar_prompt.as_deref().unwrap_or("Reply as");
    let default_kind = if is_receipt_prompt { pm_core::DraftKind::Forward } else { pm_core::DraftKind::Reply };

    let mut trigger = row()
        .key("docked-reply-trigger")
        .role("button")
        .label(format!("{prompt_prefix} {account_email}"))
        .focusable(true)
        .press_on_return()
        .w_full()
        .max_w(736.0)
        .h(36.0)
        .px(12.0)
        .gap(10.0)
        .center_y()
        .fill(i.subtle)
        .hover_fill(i.hover)
        .border(1.0, i.border)
        .on_press(move |s: &mut AppState| s.open_answer(default_kind))
        .child(account_dot(hue, 6.0))
        .child(
            row()
                .grow(1.0)
                .min_w(0.0)
                .gap(5.0)
                .center_y()
                .child(text(prompt_prefix.to_owned()).font(sans(size::SM, 400.0)).color(i.muted).shrink_by(0.0))
                .child(text(format!("{account_email}…")).font(mono(size::XS)).color(i.emphasis).grow(1.0).min_w(0.0).truncate()),
        );

    let fwd_k = s.keymap.shortcut_string(Command::Forward);
    let arch_k = s.keymap.shortcut_string(Command::Archive);
    let reply_k = s.keymap.shortcut_string(Command::Reply);
    let reply_all_k = s.keymap.shortcut_string(Command::ReplyAll);
    if is_receipt_prompt {
        trigger = trigger
            .child(tooltip::cmd(
                row()
                    .key("docked-hint-forward")
                    .role("button")
                    .label("Forward")
                    .focusable(true)
                    .gap(6.0)
                    .center_y()
                    .on_press(|s: &mut AppState| s.open_answer(pm_core::DraftKind::Forward))
                    .child(kbd(i, &fwd_k))
                    .child(text("Forward").font(sans(size::XS, 400.0)).color(i.muted)),
                &s.keymap,
                Command::Forward,
            ))
            .child(tooltip::cmd(
                row()
                    .key("docked-hint-archive")
                    .role("button")
                    .label("Archive")
                    .focusable(true)
                    .ml(6.0)
                    .gap(6.0)
                    .center_y()
                    .on_press(AppState::archive)
                    .child(kbd(i, &arch_k))
                    .child(text("Archive").font(sans(size::XS, 400.0)).color(i.muted)),
                &s.keymap,
                Command::Archive,
            ));
    } else {
        trigger = trigger.child(tooltip::cmd(
            row()
                .key("docked-hint-reply")
                .role("button")
                .label("Reply")
                .focusable(true)
                .shrink_by(0.0)
                .gap(6.0)
                .center_y()
                .on_press(|s: &mut AppState| s.open_answer(pm_core::DraftKind::Reply))
                .child(kbd(i, &reply_k))
                .child(text("Reply").font(sans(size::XS, 400.0)).color(i.muted)),
            &s.keymap,
            Command::Reply,
        ));
        if !compact_w {
            trigger = trigger
                .child(tooltip::cmd(
                    row()
                        .key("docked-hint-reply-all")
                        .role("button")
                        .label("Reply all")
                        .focusable(true)
                        .shrink_by(0.0)
                        .ml(6.0)
                        .gap(6.0)
                        .center_y()
                        .on_press(|s: &mut AppState| s.open_answer(pm_core::DraftKind::ReplyAll))
                        .child(kbd(i, &reply_all_k))
                        .child(text("Reply all").font(sans(size::XS, 400.0)).color(i.muted)),
                    &s.keymap,
                    Command::ReplyAll,
                ))
                .child(tooltip::cmd(
                    row()
                        .key("docked-hint-forward")
                        .role("button")
                        .label("Forward")
                        .focusable(true)
                        .shrink_by(0.0)
                        .ml(6.0)
                        .gap(6.0)
                        .center_y()
                        .on_press(|s: &mut AppState| s.open_answer(pm_core::DraftKind::Forward))
                        .child(kbd(i, &fwd_k))
                        .child(text("Forward").font(sans(size::XS, 400.0)).color(i.muted)),
                    &s.keymap,
                    Command::Forward,
                ));
        }
    }

    Some(
        col()
            .key("reader-docked-slot")
            .w_full()
            .items_center()
            .pt(8.0)
            // Minimized draft pills dock bottom-right (`compose-08`); the bar sits above them.
            .pb(if s.docked_drafts.is_empty() { 8.0 } else { 44.0 })
            .px(if compact_w { 16.0 } else { 32.0 })
            .border_sides([1.0, 0.0, 0.0, 0.0], i.border)
            .fill(i.bg)
            .child(trigger),
    )
}

/// Renders plain-text bodies with paragraphs, inline code spans, terminal/log code blocks
/// (`reading-04`), and collapsible quoted text (`"14 lines hidden"`, `reading-01`).
fn plain_body(s: &AppState, i: &Ink, msg_id: &MessageId, raw_text: &str) -> El {
    let (visible, quoted) = split_quoted_text(raw_text);
    let blocks = parse_plain_blocks(&visible);
    let compact = !s.reader.inline_previews.is_empty() || s.reader.invite.is_some();
    let mut c =
        col().key("reader-text").role("document").label("Message body").focusable(true).w_full().gap(if compact { 8.0 } else { 12.0 });
    let mut para_idx = 0usize;
    for block in blocks {
        match block {
            PlainBlock::Paragraph(spans) => {
                para_idx += 1;
                c = c.child(with_link_menu(render_paragraph(i, &spans, compact), &spans, para_idx, msg_id));
            }
            PlainBlock::Quote { text: q, .. } => {
                c = c.child(
                    row()
                        .w_full()
                        .pl(12.0)
                        .border_sides([0.0, 0.0, 0.0, 2.0], i.border_strong)
                        .child(text(q).font(sans(size::MD, 400.0).lh(22.0)).color(i.muted).wrap().selectable(true)),
                );
            }
            PlainBlock::CodeBlock { header, status, lines } => {
                c = c.child(render_code_block(i, header.as_deref(), status.as_deref(), &lines));
            }
            PlainBlock::Forwarded(f) => {
                c = c.child(forwarded_card(i, &f, s.reader.route_accent_hue.unwrap_or(0), s.reader.forwarded_expanded));
            }
        }
    }

    if let Some((quoted_raw, count)) = quoted {
        let expanded = s.reader.expanded_quotes.contains(msg_id);
        let id = msg_id.clone();
        let label_text =
            if expanded { "Hide quoted text".to_owned() } else { format!("{count} line{} hidden", if count == 1 { "" } else { "s" }) };
        c = c.child(
            row().w_full().child(
                row()
                    .key("quote-fold-toggle")
                    .role("button")
                    .label(if expanded { "Hide quoted text" } else { "Show quoted text" })
                    .focusable(true)
                    .h(22.0)
                    .px(8.0)
                    .gap(6.0)
                    .center_y()
                    .fill(i.subtle)
                    .hover_fill(i.hover)
                    .border(1.0, i.border)
                    .on_press(move |s: &mut AppState| s.toggle_quote_fold(&id))
                    .child(icon(&icons::ELLIPSIS, 13.0).color(i.muted))
                    .child(text(label_text).font(mono(size::XS)).color(i.muted)),
            ),
        );
        if expanded {
            let quoted_body =
                quoted_raw.lines().map(|l| l.trim_start().trim_start_matches('>').trim_start()).collect::<Vec<_>>().join("\n");
            c = c.child(
                col()
                    .key("quote-fold-content")
                    .w_full()
                    .pl(12.0)
                    .py(4.0)
                    .border_sides([0.0, 0.0, 0.0, 2.0], i.border_strong)
                    .enter(motion::rise(4.0), motion::ROW)
                    .child(text(quoted_body).font(sans(size::SM, 400.0).lh(20.0)).color(i.muted).wrap().selectable(true)),
            );
        }
    }
    c
}

/// G's reader context menu: right-click a paragraph for the link under the pointer (or its first
/// link) — Open, Copy link, Compose to — or the message menu when it has none.
fn with_link_menu(el_: El, spans: &[InlineSpan], idx: usize, msg_id: &MessageId) -> El {
    let body: String = spans
        .iter()
        .map(|sp| match sp {
            InlineSpan::Text(t) | InlineSpan::Code(t) => t.as_str(),
        })
        .collect::<Vec<_>>()
        .join(" ");
    let key = format!("reader-para-{idx}");
    let key_hit = key.clone();
    let id_hit = msg_id.clone();
    el_.key(key).on_secondary_press(move |_s: &mut AppState, p, tx| {
        let text_copy = body.clone();
        let id_copy = id_hit.clone();
        let pos = [p.x, p.y];
        tx.text_offset_at(key_hit.clone(), p.x, p.y, move |s: &mut AppState, offset, _| {
            let url = offset
                .and_then(|off| crate::macos::menus::extract_url_at(&text_copy, off))
                .or_else(|| crate::macos::menus::first_url_in(&text_copy));
            s.macos.context_menu = Some(match url {
                Some(u) => crate::macos::menus::ContextMenu::open_reader_link(pos, u, Some(id_copy)),
                None => crate::macos::menus::ContextMenu::open_reader_body(pos, id_copy),
            });
        });
    })
}

fn render_paragraph(i: &Ink, spans: &[InlineSpan], compact: bool) -> El {
    let (fs, lh) = if compact { (size::MD, 21.0) } else { (size::MD, 22.0) };
    let has_code = spans.iter().any(|sp| matches!(sp, InlineSpan::Code(_)));
    if !has_code {
        let joined: String = spans
            .iter()
            .map(|sp| match sp {
                InlineSpan::Text(t) | InlineSpan::Code(t) => t.as_str(),
            })
            .collect();
        return text(joined).font(sans(fs, 400.0).lh(lh)).color(i.emphasis).wrap().selectable(true);
    }
    // Inline code chips flowing naturally with prose words (`reading-04`), gluing trailing punctuation.
    let mut r = row().w_full().flex_wrap().center_y().gap(4.0);
    let mut idx = 0usize;
    while idx < spans.len() {
        match &spans[idx] {
            InlineSpan::Text(t) => {
                for word in t.split_whitespace() {
                    r = r.child(text(word.to_owned()).font(sans(fs, 400.0).lh(lh)).color(i.emphasis));
                }
            }
            InlineSpan::Code(code) => {
                let chip = row()
                    .px(4.0)
                    .py(1.0)
                    .fill(i.subtle)
                    .border(1.0, i.border)
                    .child(text(code.clone()).font(mono(size::XS)).color(i.emphasis));
                // Glue immediate leading punctuation (e.g. `.` or `,`) from the following Text span.
                if let Some(InlineSpan::Text(next)) = spans.get(idx + 1)
                    && let Some(first_ch) = next.chars().next()
                    && matches!(first_ch, '.' | ',' | ';' | ':' | ')' | ']' | '!' | '?')
                {
                    let punct_len =
                        next.chars().take_while(|c| matches!(c, '.' | ',' | ';' | ':' | ')' | ']' | '!' | '?')).map(char::len_utf8).sum();
                    let (punct, rest) = next.split_at(punct_len);
                    r = r.child(row().center_y().child(chip).child(text(punct.to_owned()).font(sans(fs, 400.0).lh(lh)).color(i.emphasis)));
                    for word in rest.split_whitespace() {
                        r = r.child(text(word.to_owned()).font(sans(fs, 400.0).lh(lh)).color(i.emphasis));
                    }
                    idx += 2;
                    continue;
                }
                r = r.child(chip);
            }
        }
        idx += 1;
    }
    r
}

fn render_code_block(i: &Ink, header: Option<&str>, status: Option<&str>, lines: &[CodeLine]) -> El {
    let mut box_el = col().key("reader-code-block").w_full().border(1.0, i.border).fill(i.bg);
    if header.is_some() || status.is_some() {
        let mut h = row()
            .w_full()
            .py(6.0)
            .px(12.0)
            .gap(12.0)
            .justify_between()
            .center_y()
            .fill(i.subtle)
            .border_sides([0.0, 0.0, 1.0, 0.0], i.border);
        if let Some(hdr) = header {
            h = h.child(text(hdr.to_owned()).font(mono(size::XS)).color(i.muted).truncate());
        }
        if let Some(st) = status {
            let lower = st.to_ascii_lowercase();
            let zero_fail = lower.contains("0 fail") || lower.contains("0 error");
            let st_color = if !zero_fail && (lower.contains("exit code") || lower.contains("fail")) {
                i.danger
            } else if zero_fail || lower.contains("pass") {
                i.success
            } else {
                i.muted
            };
            h = h.child(text(st.to_owned()).font(mono(size::XS)).color(st_color).shrink_by(0.0));
        }
        box_el = box_el.child(h);
    }
    let mut body = col().w_full().py(10.0).px(12.0).gap(3.0);
    for line in lines {
        let msg_color = if line.danger {
            i.danger
        } else if line.muted {
            i.muted
        } else {
            i.text
        };
        let mut r = row().w_full().gap(8.0).items_start();
        if let Some(ts) = &line.timestamp {
            r = r.child(text(ts.clone()).font(mono(size::XS).lh(19.0)).color(i.muted).w(56.0));
        }
        let content_el: El = if let Some(em) = &line.highlight_prefix {
            text(format!("{em} {}", line.text)).font(mono(size::XS).lh(19.0)).color(i.emphasis).wrap().grow(1.0)
        } else {
            text(line.text.clone()).font(mono(size::XS).lh(19.0)).color(msg_color).wrap().grow(1.0)
        };
        body = body.child(r.child(content_el));
    }
    box_el.child(body)
}

/// Dark-framed white-paper HTML email canvas for headless/sample preview (`reading-06-html-email`).
fn html_canvas_preview(i: &Ink, preview: &HtmlCanvasPreview, show_blocked_banner: bool) -> El {
    let p = paper_ink();
    let mut inner = col()
        .key("html-email-canvas")
        .role("document")
        .label("Message body")
        .focusable(true)
        .w_full()
        .fill(p.surface)
        .pt(22.0)
        .px(26.0)
        .pb(18.0)
        .child(
            row()
                .w_full()
                .pb(14.0)
                .justify_between()
                .center_y()
                .border_sides([0.0, 0.0, 1.0, 0.0], p.border)
                .child(text(preview.brand.clone()).font(sans(size::XL, 600.0).tracking(-0.4)).color(p.accent))
                .child(text(preview.ref_id.clone()).font(mono(size::XS)).color(p.muted)),
        );

    if show_blocked_banner && let Some(name) = &preview.blocked_banner_name {
        let dims = preview.blocked_banner_dims.as_deref().unwrap_or("external");
        inner = inner.child(
            row()
                .key("blocked-banner-placeholder")
                .w_full()
                .mt(14.0)
                .py(9.0)
                .px(12.0)
                .justify_between()
                .center_y()
                .gap(10.0)
                .fill(p.subtle)
                .border(1.0, p.border)
                .help("Blocked to protect your privacy. Click Load images above to show.")
                .child(
                    row()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(8.0)
                        .center_y()
                        .child(icon(&icons::IMAGE, 14.0).color(p.icon))
                        .child(text(format!("Blocked remote image · {name}")).font(sans(size::XS, 400.0)).color(p.muted).truncate()),
                )
                .child(text(dims.to_owned()).font(mono(size::XS)).color(p.muted).shrink_by(0.0)),
        );
    }

    // Payout hero block.
    inner = inner.child(
        col()
            .w_full()
            .mt(16.0)
            .child(label(&preview.eyebrow, p.muted))
            .child(
                row()
                    .w_full()
                    .mt(6.0)
                    .justify_between()
                    .center_y()
                    .gap(12.0)
                    .child(text(preview.amount.clone()).font(sans(size::XXXL, 600.0).tracking(-0.64)).color(p.ink))
                    .child(
                        row()
                            .h(22.0)
                            .px(8.0)
                            .gap(6.0)
                            .center_y()
                            .fill(p.success.alpha(0.08))
                            .border(1.0, p.success.alpha(0.28))
                            .child(el().size(6.0, 6.0).radius(3.0).fill(p.success))
                            .child(text(preview.status_pill.clone()).font(mono(size::XS)).color(p.success)),
                    ),
            )
            .child(text(preview.intro.clone()).font(sans(size::SM, 400.0).lh(20.0)).color(p.text).mt(6.0).wrap()),
    );

    // Breakdown ledger.
    let mut ledger = col().w_full().mt(16.0).border_sides([1.0, 0.0, 0.0, 0.0], p.border);
    for (idx, (k, v, bold)) in preview.ledger.iter().enumerate() {
        let last = idx + 1 == preview.ledger.len();
        let before_total = idx + 2 == preview.ledger.len();
        let mut r = row()
            .w_full()
            .py(if *bold { 9.0 } else { 8.0 })
            .justify_between()
            .center_y()
            .child(text(k.clone()).font(sans(size::SM, if *bold { 600.0 } else { 400.0 })).color(if *bold { p.ink } else { p.text }))
            .child(
                text(v.clone())
                    .font(if *bold { rune::TextStyle::new(size::SM, 500.0).mono().features("'calt' 0") } else { mono(size::SM) })
                    .color(if *bold {
                        p.ink
                    } else if idx == 0 {
                        p.emphasis
                    } else {
                        p.muted
                    }),
            );
        if !last {
            r = r.border_sides([0.0, 0.0, 1.0, 0.0], if before_total { p.border_strong } else { p.border });
        }
        ledger = ledger.child(r);
    }
    inner = inner.child(ledger);

    // Branded CTA + Trace ID.
    let cta_url = preview.cta_url.clone();
    inner = inner.child(
        row()
            .w_full()
            .mt(14.0)
            .pt(14.0)
            .justify_between()
            .center_y()
            .gap(12.0)
            .border_sides([1.0, 0.0, 0.0, 0.0], p.border)
            .child(
                row()
                    .key("html-cta-btn")
                    .role("button")
                    .label(preview.cta_label.clone())
                    .focusable(true)
                    .h(34.0)
                    .px(16.0)
                    .gap(6.0)
                    .center_y()
                    .fill(p.accent)
                    .hover_fill(p.accent.alpha(0.9))
                    .on_press_tx(move |_: &mut AppState, tx: &mut Tx| parts::open(tx, &cta_url))
                    .child(text(preview.cta_label.clone()).font(sans(size::SM, 500.0)).color(p.on_accent))
                    .child(icon(&icons::ARROW_UP_RIGHT, 14.0).color(p.on_accent)),
            )
            .child(text(preview.trace_id.clone()).font(mono(size::XS)).color(p.muted)),
    );

    // Footer band (full bleed inside card).
    let footer = row()
        .w_full()
        .py(11.0)
        .px(26.0)
        .justify_between()
        .center_y()
        .fill(p.subtle)
        .border_sides([1.0, 0.0, 0.0, 0.0], p.border)
        .child(text(preview.footer_left.clone()).font(sans(size::XS, 400.0)).color(p.muted))
        .child(text(preview.footer_right.clone()).font(mono(size::XS)).color(p.text));

    col()
        .key("html-canvas-frame")
        .w_full()
        .mt(4.0)
        .padding(1.0)
        .fill(p.surface)
        .border(1.0, i.border_strong)
        .shadow(12.0, 32.0, i.shadow)
        .enter(motion::rise(5.0), motion::PANE)
        .child(inner)
        .child(footer)
}

/// 3-column inline image preview cards (`reading-01`).
fn inline_image_grid(i: &Ink, msg_id: &MessageId, previews: &[InlineImagePreview]) -> El {
    let mut grid = row().w_full().mt(8.0).gap(8.0);
    for (idx, p) in previews.iter().enumerate() {
        let att_id = p.att_id.clone();
        let drag_msg = msg_id.clone();
        let drag_att = p.att_id.clone();
        let thumb = match p.schematic {
            InlineSchematic::RoleMatrix => col()
                .w_full()
                .h(68.0)
                .py(6.0)
                .px(8.0)
                .justify_between()
                .fill(i.subtle)
                .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                .child(
                    row()
                        .w_full()
                        .pb(4.0)
                        .justify_between()
                        .center_y()
                        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                        .child(text("ROLES").font(mono(10.0)).color(i.emphasis))
                        .child(
                            row()
                                .gap(6.0)
                                .child(row().w(14.0).center().child(text("R").font(mono(10.0)).color(i.muted)))
                                .child(row().w(14.0).center().child(text("W").font(mono(10.0)).color(i.muted))),
                        ),
                )
                .child(
                    col()
                        .w_full()
                        .gap(4.0)
                        .child(
                            row().w_full().justify_between().center_y().child(text("Intake").font(sans(10.0, 400.0)).color(i.text)).child(
                                row()
                                    .gap(6.0)
                                    .child(row().w(14.0).center().child(icon(&icons::CHECK, 10.0).color(i.success)))
                                    .child(row().w(14.0).center().child(icon(&icons::CHECK, 10.0).color(i.success))),
                            ),
                        )
                        .child(
                            row().w_full().justify_between().center_y().child(text("Matters").font(sans(10.0, 400.0)).color(i.text)).child(
                                row()
                                    .gap(6.0)
                                    .child(row().w(14.0).center().child(icon(&icons::CHECK, 10.0).color(i.success)))
                                    .child(row().w(14.0).center().child(text("-").font(mono(10.0)).color(i.muted))),
                            ),
                        ),
                ),
            InlineSchematic::IntakeWorkspace => col()
                .w_full()
                .h(68.0)
                .py(6.0)
                .px(8.0)
                .gap(5.0)
                .fill(i.subtle)
                .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                .child(
                    row()
                        .w_full()
                        .pb(4.0)
                        .gap(5.0)
                        .center_y()
                        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                        .child(el().size(5.0, 5.0).radius(2.5).fill(i.border_strong))
                        .child(text("Fernhill / Intake").font(mono(10.0)).color(i.muted).truncate()),
                )
                .child(
                    row()
                        .w_full()
                        .grow(1.0)
                        .gap(6.0)
                        .child(
                            col()
                                .w(52.0)
                                .pr(5.0)
                                .gap(4.0)
                                .justify_center()
                                .border_sides([0.0, 1.0, 0.0, 0.0], i.border)
                                .child(
                                    row()
                                        .pl(4.0)
                                        .border_sides([0.0, 0.0, 0.0, 2.0], i.accent)
                                        .child(text("Queue").font(sans(10.0, 400.0)).color(i.emphasis)),
                                )
                                .child(text("Docs").font(sans(10.0, 400.0)).color(i.muted).pl(6.0)),
                        )
                        .child(
                            row()
                                .grow(1.0)
                                .h_full()
                                .center()
                                .gap(4.0)
                                .fill(i.bg)
                                .border(1.0, i.border_strong)
                                .child(icon(&icons::UPLOAD, 11.0).color(i.muted))
                                .child(text("PDF drop").font(mono(10.0)).color(i.muted)),
                        ),
                ),
            InlineSchematic::SeatUsage => {
                let mut bars = row().w_full().h(11.0).gap(2.0);
                for b in 0..16 {
                    let cell = if b < 12 {
                        el().grow(1.0).h_full().fill(i.text)
                    } else if b < 14 {
                        el().grow(1.0).h_full().fill(i.border_strong)
                    } else {
                        el().grow(1.0).h_full().border(1.0, i.border_strong)
                    };
                    bars = bars.child(cell);
                }
                col()
                    .w_full()
                    .h(68.0)
                    .py(6.0)
                    .px(8.0)
                    .justify_between()
                    .fill(i.subtle)
                    .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                    .child(
                        row()
                            .w_full()
                            .justify_between()
                            .center_y()
                            .child(text("SEATS").font(mono(10.0)).color(i.muted))
                            .child(text("14 / 16").font(mono(10.0)).color(i.ink)),
                    )
                    .child(bars)
                    .child(text("+ m.brooks, t.osei").font(mono(10.0)).color(i.muted).truncate())
            }
            InlineSchematic::Generic => row()
                .w_full()
                .h(68.0)
                .center()
                .fill(i.subtle)
                .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                .child(icon(&icons::IMAGE, 20.0).color(i.icon)),
        };

        grid = grid.child(
            col()
                .key(format!("inline-img-{idx}"))
                .role("button")
                .label(format!("Preview {}", p.filename))
                .help(format!("Quick Look {}", p.filename))
                .focusable(true)
                .grow(1.0)
                .min_w(0.0)
                .fill(i.bg)
                .border(1.0, i.border)
                .hover_fill(i.hover)
                .on_press(move |s: &mut AppState| s.open_quick_look_by_id(&att_id))
                .drag_out(move |s: &AppState| s.drag_out_attachment(&drag_msg, &drag_att))
                .child(thumb)
                .child(
                    row()
                        .w_full()
                        .h(24.0)
                        .px(8.0)
                        .gap(6.0)
                        .justify_between()
                        .center_y()
                        .child(text(p.filename.clone()).font(sans(11.0, 400.0)).color(i.emphasis).grow(1.0).truncate())
                        .child(text(p.size_label.clone()).font(mono(11.0)).color(i.muted)),
                ),
        );
    }
    grid
}

/// File attachments: single inline tile (`inbox-unified`) or 2-column card grid (`reading-09`).
fn attachments_view(s: &AppState, i: &Ink, msg_id: &MessageId) -> Option<El> {
    let files = s.reader.file_attachments();
    if files.is_empty() {
        return None;
    }
    let active_ql = s.reader.quick_look.as_ref().map(|q| q.index);

    if files.len() == 1 {
        let att = files[0];
        let active = active_ql == Some(0);
        let drag_msg = msg_id.clone();
        let drag_att = att.id.clone();
        return Some(
            row().w_full().mt(16.0).gap(8.0).child(tooltip::cmd_label(
                row()
                    .key("att-tile-0")
                    .role("button")
                    .label(format!("Preview {}", att.filename))
                    .focusable(true)
                    .h(34.0)
                    .px(10.0)
                    .gap(8.0)
                    .center_y()
                    .fill(if active { i.accent_soft } else { i.subtle })
                    .hover_fill(if active { i.accent_soft } else { i.hover })
                    .border(1.0, if active { i.accent } else { i.border })
                    .on_press(|s: &mut AppState| s.open_quick_look(0))
                    .drag_out(move |s: &AppState| s.drag_out_attachment(&drag_msg, &drag_att))
                    .child(icon(&icons::PAPERCLIP, 14.0).color(if active { i.accent } else { i.icon }))
                    .child(text(att.filename.clone()).font(sans(size::XS, 400.0)).color(if active { i.ink } else { i.emphasis }))
                    .child(text(pm_core::format_size(att.size)).font(mono(size::XS)).color(i.muted)),
                &s.keymap,
                format!("Quick Look {}", att.filename),
                Command::QuickLook,
            )),
        );
    }

    let total = pm_core::format_size(s.reader.total_attachment_size());
    let mut section =
        col().key("reader-attachments").w_full().mt(18.0).pt(14.0).gap(10.0).border_sides([1.0, 0.0, 0.0, 0.0], i.border).child(
            row().w_full().justify_between().center_y().child(label(format!("{} Attachments · {total}", files.len()), i.muted)).child(
                row()
                    .key("att-download-all")
                    .role("button")
                    .label("Download all attachments")
                    .help("Save all attachments to your Mac")
                    .focusable(true)
                    .px(4.0)
                    .h(20.0)
                    .center()
                    .hover_fill(i.hover)
                    .on_press_tx(|s: &mut AppState, tx: &mut Tx| s.save_all_attachments(tx))
                    .child(text("Download all").font(mono(size::XS)).color(i.accent)),
            ),
        );

    let mut grid = col().w_full().gap(8.0);
    for (row_idx, pair) in files.chunks(2).enumerate() {
        let mut r = row().w_full().gap(8.0);
        for (col_idx, att) in pair.iter().enumerate() {
            let idx = row_idx * 2 + col_idx;
            let active = active_ql == Some(idx);
            let meta = s.reader.attachment_meta_overrides.get(&att.id).cloned().unwrap_or_else(|| att.card_meta());
            r = r.child(attachment_card(i, msg_id, att, idx, &meta, active));
        }
        if pair.len() == 1 {
            r = r.child(el().grow(1.0).min_w(0.0));
        }
        grid = grid.child(r);
    }
    section = section.child(grid);
    Some(section)
}

fn attachment_card(i: &Ink, msg_id: &MessageId, att: &Attachment, idx: usize, meta: &str, active: bool) -> El {
    let drag_msg = msg_id.clone();
    let drag_att = att.id.clone();
    row()
        .key(format!("att-tile-{idx}"))
        .role("button")
        .label(format!("Preview {}", att.filename))
        .help(format!("Quick Look {}", att.filename))
        .focusable(true)
        .grow(1.0)
        .min_w(0.0)
        .h(54.0)
        .px(12.0)
        .gap(10.0)
        .center_y()
        .fill(if active { i.accent_soft } else { i.subtle })
        .hover_fill(if active { i.accent_soft } else { i.hover })
        .border(1.0, if active { i.accent } else { i.border })
        .on_press(move |s: &mut AppState| s.open_quick_look(idx))
        .drag_out(move |s: &AppState| s.drag_out_attachment(&drag_msg, &drag_att))
        .child(icon(file_icon(att), 16.0).color(if active { i.accent } else { i.icon }))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(text(att.filename.clone()).font(sans(size::SM, 400.0)).color(if active { i.ink } else { i.emphasis }).truncate())
                .child(text(meta.to_owned()).font(mono(size::XS)).color(i.muted).truncate()),
        )
}

/// ICS calendar invite card with RSVP buttons and "Add to iCloud calendar" (`reading-01`).
fn invite_card(s: &AppState, i: &Ink, inv: &CalendarInvite) -> El {
    let status = s.reader.effective_rsvp(inv);
    let (day_name, day_num) = inv.day_badge();
    let dot_color = match status {
        RsvpStatus::NeedsAction => i.warning,
        RsvpStatus::Accepted => i.success,
        RsvpStatus::Tentative => i.accent,
        RsvpStatus::Declined => i.danger,
    };

    let accept_tone = if matches!(status, RsvpStatus::NeedsAction | RsvpStatus::Accepted) { Tone::Ink } else { Tone::Ghost };
    let tentative_tone = if status == RsvpStatus::Tentative { Tone::Ink } else { Tone::Ghost };
    let decline_tone = if status == RsvpStatus::Declined { Tone::Ink } else { Tone::Ghost };

    col()
        .key("invite-card")
        .w_full()
        .mt(8.0)
        .border(1.0, i.border)
        .fill(i.subtle)
        .enter(motion::rise(5.0), motion::PANE)
        .child(
            row()
                .w_full()
                .py(8.0)
                .px(12.0)
                .gap(12.0)
                .center_y()
                .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                .child(
                    col()
                        .size(38.0, 38.0)
                        .center()
                        .fill(i.bg)
                        .border(1.0, i.border)
                        .child(text(day_name.to_uppercase()).font(mono(10.0).lh(12.0)).color(i.accent))
                        .child(text(day_num).font(mono(16.0).lh(18.0)).color(i.ink)),
                )
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(
                            row()
                                .w_full()
                                .justify_between()
                                .center_y()
                                .gap(8.0)
                                .child(text(inv.summary.clone()).font(sans(size::SM, 500.0)).color(i.ink).grow(1.0).truncate())
                                .child(
                                    row()
                                        .key("invite-rsvp-status")
                                        .h(20.0)
                                        .px(7.0)
                                        .gap(6.0)
                                        .center_y()
                                        .fill(i.bg)
                                        .border(1.0, i.border)
                                        .child(el().size(6.0, 6.0).radius(3.0).fill(dot_color))
                                        .child(text(status.label()).font(mono(11.0)).color(i.emphasis)),
                                ),
                        )
                        .child(text(inv.summary_line()).font(mono(size::XS)).color(i.muted).truncate()),
                ),
        )
        .child(
            row()
                .w_full()
                .py(7.0)
                .px(12.0)
                .gap(6.0)
                .center_y()
                .child(
                    button(i, "rsvp-accept", "Accept", None, accept_tone, Size::Sm)
                        .on_press(|s: &mut AppState| s.send_rsvp(RsvpStatus::Accepted)),
                )
                .child(
                    button(i, "rsvp-tentative", "Tentative", None, tentative_tone, Size::Sm)
                        .on_press(|s: &mut AppState| s.send_rsvp(RsvpStatus::Tentative)),
                )
                .child(
                    button(i, "rsvp-decline", "Decline", None, decline_tone, Size::Sm)
                        .on_press(|s: &mut AppState| s.send_rsvp(RsvpStatus::Declined)),
                )
                .child(el().grow(1.0))
                .child(
                    row()
                        .key("invite-add-cal")
                        .role("button")
                        .label("Add to iCloud calendar")
                        .focusable(true)
                        .h(26.0)
                        .px(10.0)
                        .gap(8.0)
                        .center_y()
                        .fill(i.bg)
                        .hover_fill(i.hover)
                        .border(1.0, i.border)
                        .on_press(AppState::add_invite_to_calendar)
                        .child(account_dot(7, 6.0))
                        .child(text("Add to iCloud calendar").font(sans(size::XS, 400.0)).color(i.emphasis))
                        .child(icon(&icons::CHEVRON_DOWN, 12.0).color(i.icon)),
                ),
        )
}

/// Link preview card (`reading-01`).
fn link_card(i: &Ink, card: &LinkCard) -> El {
    let url = card.url.clone();
    row()
        .key("link-card")
        .role("button")
        .label(format!("Open {}", card.title))
        .focusable(true)
        .w_full()
        .mt(8.0)
        .py(8.0)
        .px(12.0)
        .gap(12.0)
        .center_y()
        .fill(i.bg)
        .hover_fill(i.subtle)
        .border(1.0, i.border)
        .on_press_tx(move |_: &mut AppState, tx: &mut Tx| parts::open(tx, &url))
        .child(row().size(32.0, 32.0).center().fill(i.subtle).border(1.0, i.border).child(icon(&icons::BOOK, 16.0).color(i.emphasis)))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(1.0)
                .child(text(card.title.clone()).font(sans(size::SM, 500.0)).color(i.emphasis).truncate())
                .child(text(card.url_display.clone()).font(mono(size::XS)).color(i.muted).truncate()),
        )
        .child(icon(&icons::EXTERNAL, 14.0).color(i.icon))
}

/// "Fri, 4 Dec 2026 at 9:41", for reply attributions and forwarded headers.
pub fn long_time(ts: i64) -> String {
    let Ok(t) = time::OffsetDateTime::from_unix_timestamp(ts) else { return String::new() };
    let t = t.to_offset(time::UtcOffset::current_local_offset().unwrap_or(time::UtcOffset::UTC));
    format!("{}, {} {} {} at {}:{:02}", &t.weekday().to_string()[..3], t.day(), &t.month().to_string()[..3], t.year(), t.hour(), t.minute())
}

fn full_time(ts: i64, now: i64) -> String {
    let short = short_time(ts, now);
    if short.contains(':') { format!("Today {short}") } else { short }
}

fn outbox_reader(s: &AppState, i: &Ink) -> El {
    let Some(draft) = s.sys.outbox_selected.and_then(|n| s.sys.outbox.get(n)).or_else(|| s.sys.outbox.first()) else {
        return col()
            .key("reader")
            .grow(1.0)
            .min_w(0.0)
            .h_full()
            .center()
            .fill(i.surface)
            .child(icon(&icons::UPLOAD, 28.0).color(i.border_strong))
            .child(text("No outgoing messages waiting").font(mono(size::SM)).color(i.muted).mt(12.0));
    };
    let now_ts = now(s);
    let user_initials =
        s.me.as_ref()
            .map(|me| pm_core::Address::new(me.user.name.as_deref(), me.user.email.clone()).initials())
            .unwrap_or_else(|| "AR".into());
    let mut article = col()
        .key(format!("outbox-article-{}", draft.id))
        .w_full()
        .max_w(680.0)
        .gap(14.0)
        .child(
            text(if draft.subject.trim().is_empty() { "(no subject)".to_owned() } else { draft.subject.clone() })
                .font(mono(size::XXL).tracking(-0.48).lh(31.0))
                .color(i.ink)
                .wrap(),
        )
        .child(
            row()
                .w_full()
                .py(10.0)
                .px(12.0)
                .gap(10.0)
                .center_y()
                .fill(i.subtle)
                .border(1.0, i.border)
                .child(text("To").font(sans(size::SM, 400.0)).color(i.muted))
                .child(text(draft.to.clone()).font(mono(size::SM)).color(i.emphasis).grow(1.0).truncate())
                .child(text(format!("from {}", draft.from.email)).font(mono(size::XS)).color(i.muted)),
        );
    if draft.state == pm_core::DraftState::Failed {
        if let Some(card) = s.sys.send_failure.as_ref().filter(|f| f.draft_id.as_deref() == Some(&draft.id) || f.account == draft.account) {
            article = article.child(crate::ui::banners::send_failed_card(i, card, false, true));
        } else if let Some(err) = &draft.error {
            let acct = s.account(&draft.account);
            let fallback = crate::system::SendFailureCard {
                draft_id: Some(draft.id.clone()),
                account: draft.account.clone(),
                provider: acct.map(|a| a.provider).unwrap_or(pm_core::ProviderKind::Imap),
                color: acct.map(|a| a.color).unwrap_or(0),
                email: draft.from.email.clone(),
                server: acct
                    .and_then(|a| a.imap.as_ref())
                    .map(|im| format!("{}:{}", im.smtp.host, im.smtp.port))
                    .unwrap_or_else(|| "provider".into()),
                recipient: draft.to.clone(),
                code: "SEND FAILED".into(),
                detail: format!("Message to {} couldn't be sent. It is safely saved in Outbox.", draft.to),
                response: err.clone(),
                log_lines: vec![err.clone()],
                show_log: false,
                auth_error: err.to_ascii_lowercase().contains("535") || err.to_ascii_lowercase().contains("auth"),
            };
            article = article.child(crate::ui::banners::send_failed_card(i, &fallback, false, true));
        }
    }
    let q_time = short_time(draft.updated_at, now_ts);
    article = article.child(crate::ui::banners::queued_reply_card(s, i, draft, &user_initials, &q_time));
    col().key("reader").grow(1.0).min_w(0.0).h_full().min_h(0.0).fill(i.surface).child(
        col()
            .key("outbox-reader-scroll")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .pt(28.0)
            .px(40.0)
            .pb(24.0)
            .scroll(ScrollSpec { stick_bottom: false })
            .child(article),
    )
}

/// `inbox-09`: Branch / Stage / Duration strip, the build-log excerpt, and the alert's actions.
fn deploy_alert_view(i: &Ink, a: &crate::reader_state::DeployAlert) -> El {
    use crate::reader_state::LogTone;
    let mut strip = row().key("deploy-meta").w_full().mt(20.0).fill(i.bg).border(1.0, i.border);
    let n = a.meta.len();
    for (k, (lbl, val, warn)) in a.meta.iter().enumerate() {
        let mut cell = col()
            .grow(1.0)
            .w(0.0)
            .min_w(0.0)
            .py(10.0)
            .px(12.0)
            .gap(3.0)
            .child(label(lbl.clone(), i.muted))
            .child(text(val.clone()).font(mono(size::XS)).color(if *warn { i.warning } else { i.ink }).truncate());
        if k + 1 < n {
            cell = cell.border_sides([0.0, 1.0, 0.0, 0.0], i.border);
        }
        strip = strip.child(cell);
    }
    let mut log = col().key("deploy-log").w_full().mt(14.0).py(14.0).px(16.0).fill(i.bg).border(1.0, i.border).clip_soft(0.0);
    for (tone, line) in &a.log {
        let font = mono(size::XS).lh(19.0);
        let el_ = match tone {
            LogTone::Pointer => {
                let rest = line.strip_prefix('>').unwrap_or(line).to_owned();
                row()
                    .w_full()
                    .min_w(0.0)
                    .child(text(">").font(font).color(i.danger).shrink_by(0.0))
                    .child(text(rest).font(font).color(i.ink).truncate())
            }
            t => {
                let c = match t {
                    LogTone::Muted => i.muted,
                    LogTone::Ink => i.ink,
                    LogTone::Emphasis => i.emphasis,
                    LogTone::Danger => i.danger,
                    _ => i.muted,
                };
                text(line.clone()).font(font).color(c).selectable(true).truncate()
            }
        };
        log = log.child(el_);
    }
    let url = a.logs_url.clone();
    let actions = row()
        .w_full()
        .mt(20.0)
        .gap(10.0)
        .center_y()
        .child(
            button(i, "deploy-open-logs", "Open build logs", None, Tone::Ink, Size::Md)
                .on_press_tx(move |_: &mut AppState, tx: &mut Tx| parts::open(tx, &url)),
        )
        .child(button(i, "deploy-retry", "Retry deploy", None, Tone::Ghost, Size::Md).on_press(|s: &mut AppState| {
            s.notice = Some(("Retry requested from the deploy provider's dashboard".into(), false));
        }))
        .child(el().grow(1.0).min_w(0.0))
        .child(text(a.count_note.clone()).font(mono(size::XS)).color(i.muted).truncate());
    col().key("deploy-alert").w_full().child(strip).child(log).child(actions)
}

/// `inbox-09`: automated alerts can't be replied to; the docked slot offers triage instead.
fn automated_alert_bar(i: &Ink) -> El {
    let quiet = |key: &str, lbl: &str, k: &str| {
        row()
            .key(key.to_owned())
            .role("button")
            .label(lbl.to_owned())
            .focusable(true)
            .gap(6.0)
            .shrink_by(0.0)
            .center_y()
            .hover_fill(i.hover)
            .child(text(lbl.to_owned()).font(sans(size::SM, 400.0)).color(i.emphasis))
            .child(kbd(i, k))
    };
    col().key("reader-docked-slot").w_full().items_center().px(32.0).pb(20.0).child(
        row()
            .key("automated-alert-bar")
            .w_full()
            .max_w(736.0)
            .h(44.0)
            .px(14.0)
            .gap(12.0)
            .center_y()
            .fill(i.bg)
            .border(1.0, i.border)
            .child(
                text("Automated deploy alert · replies disabled")
                    .font(sans(size::SM, 400.0))
                    .color(i.muted)
                    .grow(1.0)
                    .min_w(0.0)
                    .truncate(),
            )
            .child(quiet("alert-archive", "Archive", "E").on_press(AppState::archive))
            .child(el().w(1.0).h(14.0).fill(i.border))
            .child(quiet("alert-snooze", "Snooze", "H").on_press(AppState::open_snooze)),
    )
}
