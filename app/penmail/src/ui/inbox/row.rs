//! Message rows, day-bucket headers and short relative timestamps.

use rune::{El, col, el, icon, memo, row, text};

use crate::icons;
use crate::motion::{self, Enter};
use crate::state::AppState;
use crate::theme::{account_hue, mono, sans, size};
use crate::ui::parts::label;

use super::{HEADER_H, ROW_H};

/// "9:41" today, "Thu" this week, "Nov 28" this year, else "2025-11-28".
pub fn short_time(ts: i64, now: i64) -> String {
    let (Ok(t), Ok(n)) = (time::OffsetDateTime::from_unix_timestamp(ts), time::OffsetDateTime::from_unix_timestamp(now)) else {
        return String::new();
    };
    let off = local_offset();
    let (t, n) = (t.to_offset(off), n.to_offset(off));
    if t.date() == n.date() {
        format!("{}:{:02}", t.hour(), t.minute())
    } else if (n.date() - t.date()).whole_days() < 7 && t <= n {
        t.weekday().to_string()[..3].to_owned()
    } else if t.year() == n.year() {
        format!("{} {}", &t.month().to_string()[..3], t.day())
    } else {
        format!("{}-{:02}-{:02}", t.year(), t.month() as u8, t.day())
    }
}

/// The Mac's UTC offset, read once a minute: the virtual list asks for every row's day bucket
/// on each commit, and `current_local_offset` reads the time zone (and the environment) each
/// call, which on a 10k-row list costs more than the frame.
fn local_offset() -> time::UtcOffset {
    use std::cell::Cell;
    thread_local!(static CACHED: Cell<Option<(std::time::Instant, time::UtcOffset)>> = const { Cell::new(None) });
    CACHED.with(|c| match c.get() {
        Some((at, off)) if at.elapsed().as_secs() < 60 => off,
        _ => {
            let off = time::UtcOffset::current_local_offset().unwrap_or(time::UtcOffset::UTC);
            c.set(Some((std::time::Instant::now(), off)));
            off
        }
    })
}

pub(super) fn day_bucket(ts: i64, now: i64) -> &'static str {
    let (Ok(t), Ok(n)) = (time::OffsetDateTime::from_unix_timestamp(ts), time::OffsetDateTime::from_unix_timestamp(now)) else {
        return "Earlier";
    };
    let off = local_offset();
    let days = (n.to_offset(off).date() - t.to_offset(off).date()).whole_days();
    match days {
        ..=0 => "Today",
        1 => "Yesterday",
        2..=6 => "This week",
        _ => "Earlier",
    }
}

pub fn now(s: &AppState) -> i64 {
    if s.sample {
        return crate::sample::now();
    }
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

pub(super) fn msg_row(s: &AppState, idx: usize) -> El {
    let i = crate::theme::ink();
    let it = &s.items[idx];
    let m = &it.meta;
    let on = s.selected == Some(idx);
    let unread = m.unread();
    let now = now(s);
    let header = if idx == 0 || day_bucket(s.items[idx - 1].meta.date, now) != day_bucket(m.date, now) {
        Some(day_bucket(m.date, now))
    } else {
        None
    };
    let star_fx = s.fx.star_for(&m.id);
    let read_fx = s.fx.read_for(&m.id);
    let arrived = s.fx.arrived.contains(&m.id).then_some(s.fx.seq);
    memo(m.id.as_str(), (on, unread, m.flags.bits(), header, it.thread_count, star_fx, read_fx, arrived), || {
        let from = m.from.as_ref().map(|f| f.display().to_owned()).unwrap_or_else(|| "(no sender)".into());
        // `sender-dim` / `subject-dim`: colours cross-fade over `--dur-row` when read changes.
        let fade = motion::spring(motion::ROW);
        let mut top = row().w_full().gap(6.0).center_y().child(
            text(from)
                .font(sans(size::MD, if unread { 600.0 } else { 400.0 }))
                .color(if unread || on { i.ink } else { i.emphasis })
                .motion(fade)
                .grow(1.0)
                .truncate(),
        );
        if it.thread_count > 1 {
            top =
                top.child(row().px(4.0).border(1.0, i.border).child(text(it.thread_count.to_string()).font(mono(size::XS)).color(i.muted)));
        }
        match star_fx {
            // `star-pop`: the star the action just set pops in, with its rays.
            Some((true, n)) if m.flags.flagged => top = top.child(star(&i, 12.0, Some(n))),
            _ if m.flags.flagged => top = top.child(star(&i, 12.0, None)),
            _ => {}
        }
        top = top.child(text(short_time(m.date, now)).font(mono(size::XS)).color(i.muted));
        let subject = if m.subject.is_empty() { "(no subject)".to_owned() } else { m.subject.clone() };
        let mut meta =
            row().gap(6.0).mt(4.0).center_y().child(text(format!("→ {}", it.account_email)).font(mono(size::XS)).color(i.icon).truncate());
        if m.has_attachments {
            meta = meta.child(icon(&icons::PAPERCLIP, 12.0).color(i.icon));
        }
        let body = col()
            .grow(1.0)
            .min_w(0.0)
            .gap(2.0)
            .child(top)
            .child(text(subject).font(sans(size::SM, 400.0)).color(if unread || on { i.emphasis } else { i.muted }).motion(fade).truncate())
            .child(text(m.snippet.clone()).font(sans(size::SM, 400.0)).color(i.muted).truncate())
            .child(meta);
        let id = m.id.clone();
        let r = row()
            .role("listitem")
            .label(format!("{}{}, {}", if unread { "Unread, " } else { "" }, m.from.as_ref().map(|f| f.display()).unwrap_or(""), m.subject))
            .focusable(true)
            .focus_selected(on)
            .w_full()
            .h(ROW_H)
            .gap(10.0)
            .pl(14.0)
            .pr(16.0)
            .pt(10.0)
            .pb(12.0)
            .fill(i.surface)
            .hover_fill(if on { i.surface } else { i.hover })
            .border_sides([0.0, 0.0, 1.0, 2.0], i.border)
            .on_press(move |s: &mut AppState| {
                if let Some(n) = s.items.iter().position(|it| it.meta.id == id) {
                    s.select(n);
                }
            })
            // `jk-slide`: one highlight plane glides between rows on J/K (a matched element that
            // moves to whichever row is selected), behind the row's content.
            .children(on.then(|| {
                el().key("sel")
                    .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                    .fill(i.accent_soft)
                    .matched("list-selection")
                    .matched_in_place()
                    .matched_motion(motion::spring(motion::ROW))
            }))
            .child(unread_dot(&i, unread, read_fx.map(|(_, n)| n)).key("dot"))
            .child(body.key("body"));
        // The account's hue as the 2 pt left rule; the selected row's rule is the accent.
        let r = r.child(el().key("rule").pin(Some(0.0), Some(0.0), None, Some(0.0)).w(2.0).fill(if on {
            i.accent
        } else {
            account_hue(it.account_color)
        }));
        // One shape with or without the day header, so a header moving to or from this row (an
        // undo above it) restyles it in place instead of swapping its elements.
        let head = match header {
            Some(h) => row().key("day").h(HEADER_H).px(16.0).pt(12.0).child(label(h, i.muted)),
            None => el().key("day").h(0.0),
        };
        let r = col().w_full().h(ROW_H + if header.is_some() { HEADER_H } else { 0.0 }).child(head).child(r.key("msg"));
        // `rowin`: a row new to the list (back from undo, new mail) rises 4 pt and fades in as
        // the stack opens room for it. Rows a scroll remounts and the first frame never play it.
        match arrived {
            // `arrive-row` / `arrive-flash`: new mail drops in from −10 pt under a 2 pt accent
            // hairline that fades over 600 ms, as the list makes room below it.
            Some(n) => r
                .child(
                    el().key(format!("arrive-{n}"))
                        .pin(Some(0.0), Some(0.0), Some(0.0), None)
                        .h(2.0)
                        .fill(i.accent)
                        .sequence(rune::Sequence::new(motion::ARRIVE_FLASH)),
                )
                .enter(motion::rise(-10.0), motion::PANE),
            None => r.enter(motion::rise(4.0), motion::PANE),
        }
    })
}

/// The 6 pt unread dot. When the latest action changed it (`seq`), it pops in (`udot-pop`, 0 →
/// 1.18 → 1 on `--ease-pop`) or shrinks away (`dot-shrink`, 1 → 0 on `--ease-out`).
fn unread_dot(i: &crate::theme::Ink, unread: bool, seq: Option<u64>) -> El {
    let d = el().size(6.0, 6.0).radius(3.0).fill(i.accent);
    let d = match (seq, unread) {
        (Some(n), true) => motion::once(d.key(format!("udot-{n}")), motion::DOT_IN),
        (Some(n), false) => d.key(format!("udot-{n}")).sequence(rune::Sequence::new(motion::DOT_OUT)),
        (None, true) => d,
        (None, false) => d.opacity(0.0),
    };
    // A fixed slot so the pop scales about the dot's own centre.
    el().size(6.0, 6.0).mt(7.0).child(d)
}

/// A star (`star-pop`): `pop` is the action's seq when this star was just set, so it presses,
/// pops 1.15× and fires its four rays once.
pub(crate) fn star(i: &crate::theme::Ink, d: f32, pop: Option<u64>) -> El {
    let glyph = icon(&icons::STAR, d).color(i.warning);
    let Some(n) = pop else { return glyph };
    let r = d * 1.6;
    let c = r / 2.0;
    let rays = rune::Shape::new()
        .line([c, 0.5], [c, r * 0.14], 1.25, rune::LineCap::Round, i.warning)
        .line([c, r * 0.86], [c, r - 0.5], 1.25, rune::LineCap::Round, i.warning)
        .line([0.5, c], [r * 0.14, c], 1.25, rune::LineCap::Round, i.warning)
        .line([r * 0.86, c], [r - 0.5, c], 1.25, rune::LineCap::Round, i.warning);
    el().size(d, d)
        .key(format!("star-{n}"))
        .motion_intent(rune::MotionIntent::BOUNCE)
        .child(motion::once(el().key(format!("star-glyph-{n}")).size(d, d).child(glyph), motion::STAR_ON))
        .child(el().key(format!("star-rays-{n}")).size(r, r).shape(rays).sequence(rune::Sequence::new(motion::STAR_RAYS)).pin(
            Some(-(r - d) / 2.0),
            Some(-(r - d) / 2.0),
            None,
            None,
        ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_labels() {
        let now = 1_796_395_260; // Fri 4 Dec 2026 ~14:41 UTC
        assert!(short_time(now, now).contains(':'));
        assert_eq!(short_time(now - 3 * 86_400, now).len(), 3);
        assert!(short_time(now - 40 * 86_400, now).contains(' '));
        assert!(short_time(now - 400 * 86_400, now).starts_with("2025"));
    }
}
