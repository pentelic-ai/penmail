use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::css;

/// How to sanitize one message.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Options {
    /// Keep remote `<img src="https://…">`. Off by default: remote images are trackers. Even
    /// when on, the reader's rule list must also be relaxed for them to load.
    pub remote_images: bool,
}

/// The cleaned HTML and what was taken out that the person might want to know about.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sanitized {
    pub html: String,
    /// Remote images removed (for a "Load images" banner).
    pub blocked_images: usize,
}

const TAGS: &[&str] = &[
    "a",
    "abbr",
    "address",
    "b",
    "bdi",
    "bdo",
    "big",
    "blockquote",
    "br",
    "caption",
    "center",
    "cite",
    "code",
    "col",
    "colgroup",
    "dd",
    "del",
    "details",
    "dfn",
    "div",
    "dl",
    "dt",
    "em",
    "figcaption",
    "figure",
    "font",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "hr",
    "i",
    "img",
    "ins",
    "kbd",
    "li",
    "mark",
    "ol",
    "p",
    "pre",
    "q",
    "s",
    "samp",
    "small",
    "span",
    "strike",
    "strong",
    "sub",
    "summary",
    "sup",
    "table",
    "tbody",
    "td",
    "tfoot",
    "th",
    "thead",
    "time",
    "tr",
    "tt",
    "u",
    "ul",
    "var",
    "wbr",
    "style",
];

/// Removed with everything inside them.
const CLEAN_CONTENT: &[&str] = &[
    "script", "title", "noscript", "template", "iframe", "object", "embed", "svg", "math", "frameset", "noembed", "noframes", "select",
    "textarea", "button",
];

const GENERIC_ATTRS: &[&str] =
    &["align", "bgcolor", "border", "class", "color", "dir", "height", "lang", "style", "title", "valign", "width", "id"];

/// Cleans mail HTML. Never fails; malformed input comes out well-formed.
pub fn sanitize(html: &str, opts: Options) -> Sanitized {
    let blocked = Arc::new(AtomicUsize::new(0));
    let counter = blocked.clone();
    let mut tag_attrs: HashMap<&str, HashSet<&str>> = HashMap::new();
    tag_attrs.insert("a", ["href", "name"].into_iter().collect());
    tag_attrs.insert("img", ["src", "alt", "width", "height"].into_iter().collect());
    tag_attrs.insert("td", ["colspan", "rowspan", "nowrap", "background"].into_iter().collect());
    tag_attrs.insert("th", ["colspan", "rowspan", "nowrap", "scope"].into_iter().collect());
    tag_attrs.insert("table", ["cellpadding", "cellspacing", "summary"].into_iter().collect());
    tag_attrs.insert("font", ["face", "size"].into_iter().collect());
    tag_attrs.insert("ol", ["start", "type"].into_iter().collect());
    tag_attrs.insert("col", ["span"].into_iter().collect());
    tag_attrs.insert("time", ["datetime"].into_iter().collect());

    let cleaned = ammonia::Builder::default()
        .tags(TAGS.iter().copied().collect())
        .clean_content_tags(CLEAN_CONTENT.iter().copied().collect())
        .generic_attributes(GENERIC_ATTRS.iter().copied().collect())
        .tag_attributes(tag_attrs)
        .url_schemes(["http", "https", "mailto", "cid", "data"].into_iter().collect())
        .url_relative(ammonia::UrlRelative::Deny)
        .link_rel(Some("noopener noreferrer"))
        .strip_comments(true)
        .id_prefix(Some("pm-"))
        .attribute_filter(move |element, attribute, value| filter_attr(element, attribute, value, opts, &counter))
        .clean(html)
        .to_string();
    Sanitized { html: scrub_style_blocks(&cleaned), blocked_images: blocked.load(Ordering::Relaxed) }
}

fn filter_attr<'u>(element: &str, attribute: &str, value: &'u str, opts: Options, blocked: &AtomicUsize) -> Option<Cow<'u, str>> {
    let lower = value.trim().to_ascii_lowercase();
    match (element, attribute) {
        (_, "style") => {
            let s = css::filter_inline(value);
            if s.is_empty() { None } else { Some(Cow::Owned(s)) }
        }
        ("img", "src") => {
            let inline = lower.starts_with("cid:") || lower.starts_with("data:image/");
            let remote = lower.starts_with("https://") || lower.starts_with("http://");
            if inline || (remote && opts.remote_images) {
                Some(Cow::Borrowed(value))
            } else {
                blocked.fetch_add(1, Ordering::Relaxed);
                None
            }
        }
        // `data:` is only for images; links get http(s) and mailto.
        ("a", "href") => {
            if lower.starts_with("https://") || lower.starts_with("http://") || lower.starts_with("mailto:") || lower.starts_with('#') {
                Some(Cow::Borrowed(value))
            } else {
                None
            }
        }
        // Legacy table backgrounds are remote loads.
        ("td", "background") => {
            if lower.starts_with("cid:") || lower.starts_with("data:image/") {
                Some(Cow::Borrowed(value))
            } else {
                None
            }
        }
        _ => Some(Cow::Borrowed(value)),
    }
}

/// Runs every `<style>…</style>` ammonia kept through the stylesheet scrubber. Ammonia has
/// already escaped `<` inside them, so the text between the tags is CSS only.
fn scrub_style_blocks(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(start) = rest.find("<style>") {
        let body_start = start + "<style>".len();
        let Some(len) = rest[body_start..].find("</style>") else {
            break;
        };
        out.push_str(&rest[..body_start]);
        out.push_str(&css::scrub_stylesheet(&rest[body_start..body_start + len]));
        out.push_str("</style>");
        rest = &rest[body_start + len + "</style>".len()..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOSTILE: &str = include_str!("../samples/hostile.html");
    const NEWSLETTER: &str = include_str!("../samples/newsletter.html");

    #[test]
    fn hostile_mail_is_inert() {
        let s = sanitize(HOSTILE, Options::default());
        let h = s.html.to_ascii_lowercase();
        for bad in [
            "<script",
            "<iframe",
            "<form",
            "<input",
            "<object",
            "<embed",
            "<link",
            "<meta",
            "onload",
            "href=\"javascript",
            "src=\"http",
            "url(",
            "@import",
            "css.gif",
        ] {
            assert!(!h.contains(bad), "{bad} survived:\n{}", s.html);
        }
        assert!(h.contains("bank.example/real"), "plain https links stay");
        assert!(h.contains("rel=\"noopener noreferrer\""));
        assert!(s.blocked_images >= 2);
    }

    #[test]
    fn newsletter_keeps_its_layout() {
        let s = sanitize(NEWSLETTER, Options::default());
        assert!(s.html.contains("<table width=\"600\""));
        assert!(s.html.contains("style=\"background:#1d3b2a;padding:20px 28px;color:#ffffff\""));
        assert!(s.html.contains("data:image/svg+xml") || s.html.contains("data:image/png"));
        assert_eq!(s.blocked_images, 1, "the one remote image is blocked");
    }

    #[test]
    fn remote_images_when_allowed() {
        let s = sanitize("<img src=\"https://cdn.lakeside.example/a.png\" alt=\"A\">", Options { remote_images: true });
        assert!(s.html.contains("https://cdn.lakeside.example/a.png"));
        assert_eq!(s.blocked_images, 0);
    }

    #[test]
    fn style_blocks_are_scrubbed() {
        let s = sanitize("<style>.x{color:red;background:url(https://t.example/p)}</style><p class=x>hi</p>", Options::default());
        assert!(s.html.contains(".x{color:red}"), "{}", s.html);
    }

    #[test]
    fn style_tag_breakout_is_escaped() {
        let s = sanitize("<style>.a{}</style><img src=x onerror=alert(1)></style><script>alert(2)</script>", Options::default());
        assert!(!s.html.contains("onerror"));
        assert!(!s.html.contains("<script"));
    }
}
