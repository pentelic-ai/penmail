//! The reading pane: subject, route bar, collapsed earlier messages, message header and body.

use pm_core::MessageMeta;
use rune::{El, ScrollSpec, col, el, icon, row, text};

use crate::icons;
use crate::state::AppState;
use crate::theme::{Ink, mono, sans, size};
use crate::ui::parts::{account_dot, avatar};

use super::row::{now, short_time};

fn earlier_row(i: &Ink, m: &MessageMeta, now: i64) -> El {
    let from = m.from.as_ref().map(|f| f.display().to_owned()).unwrap_or_default();
    let initials = m.from.as_ref().map(|f| f.initials()).unwrap_or_default();
    row()
        .w_full()
        .py(12.0)
        .gap(12.0)
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
        .child(avatar(i, &initials, 24.0))
        .child(text(from).font(sans(size::SM, 400.0)).color(i.emphasis).w(120.0).truncate())
        .child(text(m.snippet.clone()).font(sans(size::SM, 400.0)).color(i.muted).grow(1.0).truncate())
        .child(text(short_time(m.date, now)).font(mono(size::XS)).color(i.muted))
}

pub(super) fn reader(s: &AppState, i: &Ink) -> El {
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
    let m = &it.meta;
    let now = now(s);
    let provider = match s.account(&m.account) {
        Some(a) if a.provider == pm_core::ProviderKind::Graph => "Microsoft 365".to_owned(),
        Some(a) if a.provider == pm_core::ProviderKind::Resend => "Resend Inboxes".to_owned(),
        Some(a) => a.imap.as_ref().map(|im| format!("IMAP · {}", im.imap.host)).unwrap_or_default(),
        None => String::new(),
    };
    let from = m.from.clone().unwrap_or_else(|| pm_core::Address::new(None, ""));
    let to = m.to.first().map(|a| a.email.clone()).unwrap_or_else(|| it.account_email.clone());
    let route = row()
        .w_full()
        .mt(16.0)
        .py(10.0)
        .px(12.0)
        .gap(10.0)
        .center_y()
        .fill(i.subtle)
        .border(1.0, i.border)
        .child(account_dot(it.account_color, 8.0))
        .child(text("Landed in").font(sans(size::SM, 400.0)).color(i.text))
        .child(text(it.account_email.clone()).font(mono(size::SM)).color(i.emphasis))
        .child(text(format!("· {provider}")).font(sans(size::SM, 400.0)).color(i.text).truncate())
        .child(el().grow(1.0))
        .child(text(format!("replies as {}", it.account_email)).font(mono(size::XS)).color(i.muted).truncate());
    let mut earlier = col().w_full().mt(20.0).border_sides([1.0, 0.0, 0.0, 0.0], i.border);
    for e in &s.body.earlier {
        earlier = earlier.child(earlier_row(i, e, now));
    }
    let head = row()
        .w_full()
        .mt(if s.body.earlier.is_empty() { 20.0 } else { 0.0 })
        .py(20.0)
        .gap(12.0)
        .child(avatar(i, &from.initials(), 40.0))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    row()
                        .gap(8.0)
                        .center_y()
                        .child(text(from.display().to_owned()).font(sans(size::BASE, 600.0)).color(i.ink))
                        .child(text(from.email.clone()).font(sans(size::SM, 400.0)).color(i.muted).truncate()),
                )
                .child(text(format!("to {to}")).font(sans(size::SM, 400.0)).color(i.muted).truncate()),
        )
        .child(text(full_time(m.date, now)).font(mono(size::XS)).color(i.muted));
    let content: El = match (&s.body.html, &s.body.text) {
        // HTML mail: the sandboxed WKWebView is laid over this slot (see `main.rs`).
        (Some(_), _) if !rune::is_headless() => {
            el().key("reader-slot").role("document").label("Message body").w_full().grow(1.0).min_h(240.0).fill(theme_paper())
        }
        (_, Some(t)) => plain_body(i, t),
        _ => text("Loading message…").font(mono(size::XS)).color(i.muted).mt(8.0),
    };
    let blocked = (s.body.blocked_images > 0).then(|| {
        row().w_full().mb(12.0).gap(8.0).center_y().child(icon(&icons::SHIELD, 14.0).color(i.muted)).child(
            text(format!(
                "Blocked {} remote image{} that could track you",
                s.body.blocked_images,
                if s.body.blocked_images == 1 { "" } else { "s" }
            ))
            .font(mono(size::XS))
            .color(i.muted),
        )
    });
    // `thread-in`: each message's article is its own keyed element, so opening another (J/K, a
    // click) rises the new one 6 pt into place over `--dur-pane` while the old one fades out
    // under it (`thread-prev`). The HTML webview follows the slot's drawn rect.
    let article = col()
        .key(format!("reader-article-{}", m.id.as_str()))
        .w_full()
        .max_w(680.0)
        .grow(1.0)
        .min_h(0.0)
        .child(
            text(if m.subject.is_empty() { "(no subject)".to_owned() } else { m.subject.clone() })
                .key("reader-subject")
                .font(mono(size::XXL).tracking(-0.48).lh(31.0))
                .color(i.ink)
                .wrap(),
        )
        .child(route)
        .child(if s.body.earlier.is_empty() { el() } else { earlier })
        .child(head)
        .children(blocked)
        .child(content);
    col().key("reader").grow(1.0).min_w(0.0).h_full().min_h(0.0).fill(i.surface).child(
        col()
            .key("reader-scroll")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .pt(28.0)
            .px(40.0)
            .pb(24.0)
            .child_exit(rune::Transition::opacity())
            .child_exit_motion(crate::motion::out(crate::motion::FAST))
            .child(
                article
                    .transition(crate::motion::rise(6.0))
                    .transition_motion(crate::motion::out(crate::motion::PANE), crate::motion::out(crate::motion::FAST)),
            ),
    )
}

/// HTML mail is authored for white paper; the reader slot is white until the webview covers it.
fn theme_paper() -> rune::Color {
    rune::Color::WHITE
}

fn plain_body(i: &Ink, t: &str) -> El {
    let mut c = col().key("reader-text").w_full().gap(16.0);
    for para in t.split("\n\n").map(str::trim).filter(|p| !p.is_empty()) {
        let quoted = para.lines().all(|l| l.trim_start().starts_with('>'));
        let body = para.lines().map(|l| l.trim_start_matches('>').trim_start()).collect::<Vec<_>>().join("\n");
        let t = text(body).font(sans(size::BASE, 400.0).lh(26.0)).color(if quoted { i.muted } else { i.emphasis }).wrap().selectable(true);
        c = c.child(if quoted { row().pl(12.0).border_sides([0.0, 0.0, 0.0, 2.0], i.border_strong).child(t) } else { t });
    }
    col().w_full().key("reader-text-scroll").grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(c)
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
