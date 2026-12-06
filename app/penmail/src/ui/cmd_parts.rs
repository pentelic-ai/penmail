//! Shared Command & Search UI parts (Package D): `CmdRow`, `CmdQueryChip`, `CmdFacetRow`,
//! `CmdAccountRow`, `CmdTriageKey`, match-highlight rich text, and Package D Lucide glyphs.

use std::ops::Range;

use pm_core::{Account, ProviderKind};
use rune::{Color, El, Icon, Span, TextHighlight, TextStyle, col, el, icon, rich, row, text};

use crate::icons;
use crate::motion;
use crate::theme::{Ink, mono, sans, size};
use crate::ui::parts::account_dot;

macro_rules! cmd_lucide {
    ($name:ident, $id:literal, $body:literal) => {
        pub static $name: Icon = Icon {
            name: $id,
            view: 24.0,
            body: concat!(
                r#"<g fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">"#,
                $body,
                "</g>"
            ),
        };
    };
}

cmd_lucide!(ZAP, "pm-cmd-zap", r#"<polygon points="13 2 3 14 12 14 11 22 21 10 12 10 13 2"/>"#);
cmd_lucide!(
    LAYERS,
    "pm-cmd-layers",
    r#"<path d="m12.83 2.18a2 2 0 0 0-1.66 0L2.6 6.08a1 1 0 0 0 0 1.83l8.58 3.91a2 2 0 0 0 1.66 0l8.58-3.9a1 1 0 0 0 0-1.83Z"/><path d="m22 17.65-9.17 4.16a2 2 0 0 1-1.66 0L2 17.65"/><path d="m22 12.65-9.17 4.16a2 2 0 0 1-1.66 0L2 12.65"/>"#
);
cmd_lucide!(BOOKMARK, "pm-cmd-bookmark", r#"<path d="m19 21-7-4-7 4V5a2 2 0 0 1 2-2h10a2 2 0 0 1 2 2v16z"/>"#);
cmd_lucide!(
    DATABASE,
    "pm-cmd-database",
    r#"<ellipse cx="12" cy="5" rx="9" ry="3"/><path d="M3 5v14a9 3 0 0 0 18 0V5"/><path d="M3 12a9 3 0 0 0 18 0"/>"#
);
cmd_lucide!(ARROW_RIGHT, "pm-cmd-arrow-right", r#"<path d="M5 12h14"/><path d="m12 5 7 7-7 7"/>"#);
cmd_lucide!(ROTATE_CCW, "pm-cmd-rotate-ccw", r#"<path d="M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8"/><path d="M3 3v5h5"/>"#);
cmd_lucide!(
    SUN,
    "pm-cmd-sun",
    r#"<circle cx="12" cy="12" r="4"/><path d="M12 2v2"/><path d="M12 20v2"/><path d="m4.93 4.93 1.41 1.41"/><path d="m17.66 17.66 1.41 1.41"/><path d="M2 12h2"/><path d="M20 12h2"/><path d="m6.34 17.66-1.41 1.41"/><path d="m19.07 4.93-1.41 1.41"/>"#
);
cmd_lucide!(
    SUNRISE,
    "pm-cmd-sunrise",
    r#"<path d="M12 2v8"/><path d="m4.93 10.93 1.41 1.41"/><path d="M2 18h2"/><path d="M20 18h2"/><path d="m19.07 10.93-1.41 1.41"/><path d="M22 22H2"/><path d="m8 6 4-4 4 4"/><path d="M16 18a4 4 0 0 0-8 0"/>"#
);
cmd_lucide!(
    CALENDAR,
    "pm-cmd-calendar",
    r#"<rect width="18" height="18" x="3" y="4" rx="2"/><line x1="16" x2="16" y1="2" y2="6"/><line x1="8" x2="8" y1="2" y2="6"/><line x1="3" x2="21" y1="10" y2="10"/>"#
);
cmd_lucide!(MOON, "pm-cmd-moon", r#"<path d="M12 3a6 6 0 0 0 9 9 9 9 0 1 1-9-9Z"/>"#);
cmd_lucide!(CORNER_DOWN_RIGHT, "pm-cmd-corner-down-right", r#"<polyline points="15 10 20 15 15 20"/><path d="M4 4v7a4 4 0 0 0 4 4h12"/>"#);
cmd_lucide!(
    SEARCH_X,
    "pm-cmd-search-x",
    r#"<circle cx="11" cy="11" r="8"/><path d="m21 21-4.3-4.3"/><path d="m13.5 8.5-5 5"/><path d="m8.5 8.5 5 5"/>"#
);

/// Human-readable provider label for an account (used in HUD, Search groups, Triage route bar).
pub fn provider_name(a: &Account) -> &'static str {
    match a.provider {
        ProviderKind::Graph => {
            if a.email.to_ascii_lowercase().contains("outlook") {
                "Outlook"
            } else {
                "Microsoft 365"
            }
        }
        ProviderKind::Resend => "Resend Inboxes",
        ProviderKind::Gmail => "Gmail (coming soon)",
        ProviderKind::Imap => {
            let host = a.imap.as_ref().map(|im| im.imap.host.to_ascii_lowercase()).unwrap_or_default();
            let mail = a.email.to_ascii_lowercase();
            if host.contains("icloud") || host.contains("me.com") || mail.contains("icloud") {
                "iCloud"
            } else if host.contains("fastmail") || mail.contains("alexrivera") {
                "Fastmail"
            } else {
                "IMAP"
            }
        }
    }
}

/// Keycap styled for selected vs unselected rows (`cmdrow.css`, `cmdaccountrow.css`, `command-05`).
pub fn kbd_cap(i: &Ink, k: &str, selected: bool, min_w: f32) -> El {
    row()
        .h(20.0)
        .min_w(min_w)
        .px(6.0)
        .center()
        .fill(if selected { i.surface } else { i.hover })
        .border_sides([1.0, 1.0, 2.0, 1.0], i.border_strong)
        .radius(3.0)
        .child(text(k).font(mono(size::XS).tracking(0.48)).color(if selected { i.ink } else { i.text }))
}

/// Keycap with crisp bright styling for the `?` Shortcuts sheet (`command-05-shortcuts.html`).
pub fn kbd_shortcut(i: &Ink, k: &str) -> El {
    row()
        .h(20.0)
        .min_w(20.0)
        .px(7.0)
        .center()
        .fill(i.hover)
        .border_sides([1.0, 1.0, 2.0, 1.0], i.border_strong)
        .radius(3.0)
        .child(text(k).font(mono(size::XS).tracking(0.96)).color(i.emphasis))
}

/// Finds UTF-8 byte ranges in `haystack` matching `query` (prefers exact case-insensitive
/// substring match, otherwise contiguous runs of fuzzy subsequence chars).
pub fn fuzzy_match_ranges(query: &str, haystack: &str) -> Vec<Range<usize>> {
    let q = query.trim();
    if q.is_empty() || haystack.is_empty() {
        return Vec::new();
    }
    // Fast path: ASCII case-insensitive substring match keeps byte offsets exact.
    if q.is_ascii() && haystack.is_ascii() {
        let ql = q.to_ascii_lowercase();
        let hl = haystack.to_ascii_lowercase();
        if let Some(pos) = hl.find(&ql) {
            return std::iter::once(pos..pos + ql.len()).collect();
        }
    }
    // General char-by-char exact substring match.
    let q_chars: Vec<char> = q.to_lowercase().chars().filter(|c| !c.is_whitespace()).collect();
    if q_chars.is_empty() {
        return Vec::new();
    }
    let h_indexed: Vec<(usize, usize, char)> = haystack
        .char_indices()
        .map(|(byte_idx, ch)| {
            let low = ch.to_lowercase().next().unwrap_or(ch);
            (byte_idx, byte_idx + ch.len_utf8(), low)
        })
        .collect();

    if h_indexed.len() >= q_chars.len() {
        for start in 0..=h_indexed.len() - q_chars.len() {
            if (0..q_chars.len()).all(|k| h_indexed[start + k].2 == q_chars[k]) {
                let s = h_indexed[start].0;
                let e = h_indexed[start + q_chars.len() - 1].1;
                return std::iter::once(s..e).collect();
            }
        }
    }
    // Fallback: subsequence positions merged into contiguous ranges.
    let mut ranges: Vec<Range<usize>> = Vec::new();
    let mut qi = 0;
    for &(s, e, ch) in &h_indexed {
        if qi < q_chars.len() && ch == q_chars[qi] {
            if let Some(last) = ranges.last_mut()
                && last.end == s
            {
                last.end = e;
            } else {
                ranges.push(s..e);
            }
            qi += 1;
        }
    }
    if qi == q_chars.len() { ranges } else { Vec::new() }
}

/// Finds all non-overlapping ASCII-safe case-insensitive occurrences of any term in `terms`.
pub fn term_highlight_ranges(haystack: &str, terms: &[String]) -> Vec<Range<usize>> {
    if haystack.is_empty() || terms.is_empty() {
        return Vec::new();
    }
    let h_indexed: Vec<(usize, usize, char)> =
        haystack.char_indices().map(|(s, ch)| (s, s + ch.len_utf8(), ch.to_lowercase().next().unwrap_or(ch))).collect();
    let mut found: Vec<Range<usize>> = Vec::new();
    for term in terms {
        let needle: Vec<char> = term.to_lowercase().chars().collect();
        if needle.len() < 2 || needle.len() > h_indexed.len() {
            continue;
        }
        let mut idx = 0;
        while idx + needle.len() <= h_indexed.len() {
            if (0..needle.len()).all(|k| h_indexed[idx + k].2 == needle[k]) {
                found.push(h_indexed[idx].0..h_indexed[idx + needle.len() - 1].1);
                idx += needle.len();
            } else {
                idx += 1;
            }
        }
    }
    found.sort_by_key(|r| (r.start, r.end));
    let mut merged: Vec<Range<usize>> = Vec::new();
    for r in found {
        if let Some(last) = merged.last_mut()
            && r.start <= last.end
        {
            last.end = last.end.max(r.end);
        } else {
            merged.push(r);
        }
    }
    merged
}

/// Renders `content` with highlighted `ranges`: `hi_color` text, optional `weight` and optional
/// square background tint (`TextHighlight`).
pub fn highlighted_text(
    content: impl Into<String>,
    ranges: &[Range<usize>],
    font: TextStyle,
    base_color: Color,
    hi_color: Color,
    hi_weight: Option<f32>,
    hi_bg: Option<Color>,
) -> El {
    let s = content.into();
    if ranges.is_empty() {
        return text(s).font(font).color(base_color);
    }
    let spans: Vec<Span> = ranges
        .iter()
        .filter(|r| r.start < r.end && r.end <= s.len() && s.is_char_boundary(r.start) && s.is_char_boundary(r.end))
        .map(|r| {
            let mut sp = Span::new(r.start, r.end).color(hi_color);
            if let Some(w) = hi_weight {
                sp = sp.weight(w);
            }
            sp
        })
        .collect();
    let mut el = rich(s, spans).font(font).color(base_color);
    if let Some(bg) = hi_bg {
        for r in ranges {
            el = el.text_highlight(TextHighlight::new(r.clone(), bg).color(hi_color).pad(2.0).radius(0.0));
        }
    }
    el
}

/// Renders a mono search query string with syntax colouring (`from:` in `op_color`, values in
/// `val_color`), matching `command-04-search-suggest.html` recent searches.
pub fn query_syntax_text(query: &str, op_color: Color, val_color: Color) -> El {
    let mut spans = Vec::new();
    let mut i = 0;
    let bytes = query.as_bytes();
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let start = i;
        let mut in_quote = false;
        while i < bytes.len() {
            if bytes[i] == b'"' {
                in_quote = !in_quote;
            } else if bytes[i].is_ascii_whitespace() && !in_quote {
                break;
            }
            i += 1;
        }
        let end = i;
        let tok = &query[start..end];
        if let Some(colon) = tok.find(':') {
            let op_end = start + colon + 1;
            if op_end < end {
                spans.push(Span::new(start, op_end).color(op_color));
                spans.push(Span::new(op_end, end).color(val_color));
            } else {
                spans.push(Span::new(start, end).color(op_color));
            }
        } else {
            spans.push(Span::new(start, end).color(val_color));
        }
    }
    rich(query.to_owned(), spans).font(mono(size::XS)).color(val_color)
}

/// Canvas `CmdQueryChip`: removable operator pill (`from:stripe ×`) or submenu breadcrumb (`Snooze ›`).
pub fn cmd_query_chip(i: &Ink, key: String, prefix: &str, value: &str, breadcrumb: bool, removable: bool) -> El {
    let mut r = row()
        .key(key)
        .h(24.0)
        .pl(8.0)
        .pr(if removable || breadcrumb { 6.0 } else { 8.0 })
        .center_y()
        .fill(if breadcrumb { i.accent_soft } else { i.hover })
        .border(1.0, if breadcrumb { i.accent } else { i.border_strong });
    if !prefix.is_empty() {
        r = r.child(text(prefix).font(mono(size::XS)).color(i.muted));
    }
    r = r.child(text(value).font(mono(size::XS)).color(i.ink));
    if removable {
        r = r.child(icon(&icons::CLOSE, 12.0).color(i.muted).ml(6.0));
    } else if breadcrumb {
        r = r.child(icon(&icons::CHEVRON_RIGHT, 12.0).color(i.accent).ml(6.0));
    }
    r
}

/// Canvas `CmdFacetRow`: checkbox + optional account dot + label + tabular count (`cmdfacetrow.css`).
pub fn cmd_facet_row(i: &Ink, key: String, label_text: &str, count: usize, checked: bool, hue: Option<u8>) -> El {
    let checkbox = row()
        .size(14.0, 14.0)
        .radius(2.0)
        .center()
        .fill(if checked { i.accent } else { Color::TRANSPARENT })
        .border(1.0, if checked { i.accent } else { i.border_strong })
        .child(if checked { icon(&icons::CHECK, 10.0).color(i.on_accent) } else { el() });
    let mut r = row()
        .key(key)
        .role("checkbox")
        .label(label_text)
        .checked(checked)
        .focusable(true)
        .w_full()
        .h(30.0)
        .pl(10.0)
        .pr(12.0)
        .gap(8.0)
        .center_y()
        .fill(if checked { i.surface.mix(i.hover, 0.35) } else { Color::TRANSPARENT })
        .hover_fill(i.hover)
        .border_sides([0.0, 0.0, 0.0, 2.0], if checked { i.border_strong } else { Color::TRANSPARENT })
        .child(checkbox);
    if let Some(h) = hue {
        r = r.child(account_dot(h, 8.0));
    }
    r.child(text(label_text).font(sans(size::SM, 400.0)).color(if checked { i.ink } else { i.text }).grow(1.0).truncate())
        .child(text(count.to_string()).font(mono(size::XS)).color(if checked { i.accent } else { i.muted }))
}

/// Canvas `CmdTriageKey`: 54 pt hardware key dock button (`cmdtriagekey.css`).
pub fn cmd_triage_key(i: &Ink, key: &str, kbd_label: &str, label_text: &str, hint: &str, active: bool, danger: bool) -> El {
    let cap = row()
        .min_w(32.0)
        .h(32.0)
        .px(6.0)
        .center()
        .radius(3.0)
        .fill(if active { i.accent } else { i.bg })
        .border_sides([1.0, 1.0, 2.0, 1.0], if active { i.accent } else { i.border_strong })
        .child(text(kbd_label).font(mono(size::MD)).color(if active { i.on_accent } else { i.ink }));
    let border = if active { i.accent } else { i.border };
    let fill = if active { i.accent_soft } else { i.surface };
    let hover = if active {
        i.accent_soft
    } else if danger {
        i.surface.mix(i.danger, 0.12)
    } else {
        i.hover
    };
    row()
        .key(key)
        .role("button")
        .label(format!("{label_text} ({kbd_label})"))
        .focusable(true)
        .grow(1.0)
        .min_w(0.0)
        .h(54.0)
        .pl(8.0)
        .pr(10.0)
        .gap(8.0)
        .center_y()
        .fill(fill)
        .hover_fill(hover)
        .border(1.0, border)
        .press_scale(0.98)
        .press_motion(motion::out(motion::FAST), motion::out(motion::FAST))
        .child(cap)
        .child(
            col()
                .min_w(0.0)
                .gap(2.0)
                .child(text(label_text).font(sans(size::MD, 500.0)).color(if active { i.ink } else { i.emphasis }).truncate())
                .child(text(hint).font(mono(size::XS)).color(i.muted).truncate()),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fuzzy_match_prefers_substring_and_falls_back_to_subsequence() {
        assert_eq!(fuzzy_match_ranges("snooze", "Snooze until…"), vec![0..6]);
        assert_eq!(fuzzy_match_ranges("snooze", "Unsnooze conversation"), vec![2..8]);
        assert_eq!(fuzzy_match_ranges("ac", "Archive conversation"), vec![0..1, 2..3]);
        assert!(fuzzy_match_ranges("xyz", "Archive").is_empty());
    }

    #[test]
    fn term_highlight_finds_all_case_insensitive_hits() {
        let terms = vec!["stripe".into(), "billing".into()];
        let s = "Statement attached for Stripe billing account.";
        let ranges = term_highlight_ranges(s, &terms);
        assert_eq!(ranges.len(), 2);
        assert_eq!(&s[ranges[0].clone()], "Stripe");
        assert_eq!(&s[ranges[1].clone()], "billing");
    }
}
