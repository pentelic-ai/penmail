//! Message rows, day-bucket headers and short relative timestamps.

use rune::{El, col, el, icon, memo, row, text};

use crate::icons;
use crate::state::AppState;
use crate::theme::{account_hue, mono, sans, size};
use crate::ui::parts::label;

use super::{HEADER_H, ROW_H};

/// "9:41" today, "Thu" this week, "Nov 28" this year, else "2025-11-28".
pub fn short_time(ts: i64, now: i64) -> String {
    let (Ok(t), Ok(n)) = (time::OffsetDateTime::from_unix_timestamp(ts), time::OffsetDateTime::from_unix_timestamp(now)) else {
        return String::new();
    };
    let off = time::UtcOffset::current_local_offset().unwrap_or(time::UtcOffset::UTC);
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

pub(super) fn day_bucket(ts: i64, now: i64) -> &'static str {
    let (Ok(t), Ok(n)) = (time::OffsetDateTime::from_unix_timestamp(ts), time::OffsetDateTime::from_unix_timestamp(now)) else {
        return "Earlier";
    };
    let off = time::UtcOffset::current_local_offset().unwrap_or(time::UtcOffset::UTC);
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
    memo(m.id.as_str(), (on, unread, m.flags.bits(), header, it.thread_count), || {
        let from = m.from.as_ref().map(|f| f.display().to_owned()).unwrap_or_else(|| "(no sender)".into());
        let mut top = row().w_full().gap(6.0).center_y().child(
            text(from)
                .font(sans(size::MD, if unread { 600.0 } else { 400.0 }))
                .color(if unread || on { i.ink } else { i.emphasis })
                .grow(1.0)
                .truncate(),
        );
        if it.thread_count > 1 {
            top =
                top.child(row().px(4.0).border(1.0, i.border).child(text(it.thread_count.to_string()).font(mono(size::XS)).color(i.muted)));
        }
        if m.flags.flagged {
            top = top.child(icon(&icons::STAR, 12.0).color(i.warning));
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
            .child(text(subject).font(sans(size::SM, 400.0)).color(if unread || on { i.emphasis } else { i.muted }).truncate())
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
            .fill(if on { i.accent_soft } else { i.surface })
            .hover_fill(if on { i.accent_soft } else { i.hover })
            .border_sides([0.0, 0.0, 1.0, 2.0], i.border)
            .on_press(move |s: &mut AppState| {
                if let Some(n) = s.items.iter().position(|it| it.meta.id == id) {
                    s.select(n);
                }
            })
            .child(el().size(6.0, 6.0).mt(7.0).radius(3.0).fill(if unread { i.accent } else { rune::Color::TRANSPARENT }))
            .child(body);
        // The account's hue as the 2 pt left rule; the selected row's rule is the accent.
        let r =
            r.child(el().pin(Some(0.0), Some(0.0), None, Some(0.0)).w(2.0).fill(if on { i.accent } else { account_hue(it.account_color) }));
        match header {
            Some(h) => col().w_full().h(ROW_H + HEADER_H).child(row().h(HEADER_H).px(16.0).pt(12.0).child(label(h, i.muted))).child(r),
            None => r,
        }
    })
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
