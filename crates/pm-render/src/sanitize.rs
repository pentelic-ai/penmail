use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::css;

/// How to sanitize one message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    /// Keep non-tracker remote `<img src="https://...">`. Off by default. Even when on, the
    /// reader's content rule list must also be switched to image-allowing mode for them to load.
    pub remote_images: bool,
    /// Always strip tracking pixels (1x1/hidden images and known tracking beacons) even when
    /// `remote_images` is on. On by default.
    pub block_trackers: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self { remote_images: false, block_trackers: true }
    }
}

impl Options {
    /// Allows non-tracker remote images while continuing to strip tracking pixels.
    pub const fn allow_remote() -> Self {
        Self { remote_images: true, block_trackers: true }
    }
}

/// Metadata for a blocked remote image (used for placeholders and privacy details).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockedImage {
    pub filename: String,
    pub alt: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub is_tracker: bool,
}

/// The cleaned HTML and what was taken out that the person might want to know about.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sanitized {
    pub html: String,
    /// Total remote images removed (content images plus tracking pixels).
    pub blocked_images: usize,
    /// Tracking pixels and beacon URLs removed (counted separately for the privacy chip).
    pub blocked_trackers: usize,
    /// Details of blocked remote images, in document order.
    pub blocked_image_info: Vec<BlockedImage>,
}

impl Sanitized {
    /// Non-tracker remote images that were blocked and can be loaded on demand.
    pub fn blocked_content_images(&self) -> usize {
        self.blocked_images.saturating_sub(self.blocked_trackers)
    }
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
    let img_scan = scan_img_tags(html);
    let tracker_urls: Arc<HashSet<String>> = Arc::new(img_scan.iter().filter(|i| i.is_tracker).map(|i| i.src_lower.clone()).collect());
    let blocked = Arc::new(AtomicUsize::new(0));
    let trackers = Arc::new(AtomicUsize::new(0));
    let counter = blocked.clone();
    let tracker_counter = trackers.clone();
    let tracker_set = tracker_urls.clone();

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
        .attribute_filter(move |element, attribute, value| {
            filter_attr(element, attribute, value, opts, &counter, &tracker_counter, &tracker_set)
        })
        .clean(html)
        .to_string();

    let blocked_image_info: Vec<BlockedImage> = img_scan
        .into_iter()
        .filter(|i| (i.is_tracker && opts.block_trackers) || (!i.is_tracker && !opts.remote_images))
        .map(|i| BlockedImage { filename: i.filename, alt: i.alt, width: i.width, height: i.height, is_tracker: i.is_tracker })
        .collect();

    Sanitized {
        html: scrub_style_blocks(&cleaned),
        blocked_images: blocked.load(Ordering::Relaxed),
        blocked_trackers: trackers.load(Ordering::Relaxed),
        blocked_image_info,
    }
}

fn filter_attr<'u>(
    element: &str,
    attribute: &str,
    value: &'u str,
    opts: Options,
    blocked: &AtomicUsize,
    trackers: &AtomicUsize,
    tracker_urls: &HashSet<String>,
) -> Option<Cow<'u, str>> {
    let lower = value.trim().to_ascii_lowercase();
    match (element, attribute) {
        (_, "style") => {
            let s = css::filter_inline(value);
            if s.is_empty() { None } else { Some(Cow::Owned(s)) }
        }
        ("img", "src") => {
            let inline = lower.starts_with("cid:") || lower.starts_with("data:image/");
            let remote = lower.starts_with("https://") || lower.starts_with("http://");
            if inline {
                return Some(Cow::Borrowed(value));
            }
            if remote {
                let is_tracker = tracker_urls.contains(&lower) || is_tracker_url(&lower);
                if is_tracker && opts.block_trackers {
                    blocked.fetch_add(1, Ordering::Relaxed);
                    trackers.fetch_add(1, Ordering::Relaxed);
                    return None;
                }
                if opts.remote_images {
                    return Some(Cow::Borrowed(value));
                }
                blocked.fetch_add(1, Ordering::Relaxed);
                if is_tracker {
                    trackers.fetch_add(1, Ordering::Relaxed);
                }
                return None;
            }
            blocked.fetch_add(1, Ordering::Relaxed);
            None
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

struct ScannedImg {
    src_lower: String,
    filename: String,
    alt: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
    is_tracker: bool,
}

/// Lightweight scanner over `<img ...>` tags to classify tracking pixels using sibling attributes
/// (`width`, `height`, `style`) alongside the `src` URL, since ammonia's `attribute_filter` sees
/// one attribute at a time.
fn scan_img_tags(html: &str) -> Vec<ScannedImg> {
    let mut out = Vec::new();
    let lower_html = html.to_ascii_lowercase();
    let mut pos = 0usize;
    while let Some(rel) = lower_html[pos..].find("<img") {
        let start = pos + rel;
        let after_name = start + 4;
        if let Some(next_ch) = html[after_name..].chars().next()
            && !next_ch.is_whitespace()
            && next_ch != '/'
            && next_ch != '>'
        {
            pos = after_name;
            continue;
        }
        let Some(end_rel) = find_tag_end(&html[after_name..]) else { break };
        let tag_body = &html[after_name..after_name + end_rel];
        pos = after_name + end_rel + 1;

        let attrs = parse_tag_attrs(tag_body);
        let Some(src) = attrs.iter().find(|(k, _)| k == "src").map(|(_, v)| v.trim()) else {
            continue;
        };
        let src_lower = src.to_ascii_lowercase();
        if !(src_lower.starts_with("https://") || src_lower.starts_with("http://")) {
            continue;
        }
        let width = attrs.iter().find(|(k, _)| k == "width").and_then(|(_, v)| parse_px(v));
        let height = attrs.iter().find(|(k, _)| k == "height").and_then(|(_, v)| parse_px(v));
        let style = attrs.iter().find(|(k, _)| k == "style").map(|(_, v)| v.to_ascii_lowercase()).unwrap_or_default();
        let alt = attrs.iter().find(|(k, _)| k == "alt").map(|(_, v)| v.trim().to_owned()).filter(|s| !s.is_empty());

        let tiny_attr = matches!((width, height), (Some(w), Some(h)) if w <= 2 && h <= 2)
            || matches!(width, Some(0 | 1))
            || matches!(height, Some(0 | 1));
        let hidden_style = style.contains("display:none")
            || style.contains("display: none")
            || style.contains("visibility:hidden")
            || style.contains("visibility: hidden")
            || style.contains("opacity:0")
            || style.contains("opacity: 0")
            || (style.contains("width:1px") && style.contains("height:1px"))
            || (style.contains("width: 1px") && style.contains("height: 1px"));
        let is_tracker = tiny_attr || hidden_style || is_tracker_url(&src_lower);
        out.push(ScannedImg { filename: filename_from_url(src), src_lower, alt, width, height, is_tracker });
    }
    out
}

fn find_tag_end(s: &str) -> Option<usize> {
    let mut quote: Option<char> = None;
    for (idx, ch) in s.char_indices() {
        match (quote, ch) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(ch),
            (None, '>') => return Some(idx),
            _ => {}
        }
    }
    None
}

fn parse_tag_attrs(body: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let bytes = body.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b'/') {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let k_start = i;
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'=' && bytes[i] != b'/' {
            i += 1;
        }
        let key = body[k_start..i].to_ascii_lowercase();
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i < bytes.len() && bytes[i] == b'=' {
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i >= bytes.len() {
                break;
            }
            let val = if bytes[i] == b'"' || bytes[i] == b'\'' {
                let q = bytes[i];
                i += 1;
                let v_start = i;
                while i < bytes.len() && bytes[i] != q {
                    i += 1;
                }
                let v = body[v_start..i].to_owned();
                if i < bytes.len() {
                    i += 1;
                }
                v
            } else {
                let v_start = i;
                while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                body[v_start..i].to_owned()
            };
            if !key.is_empty() {
                out.push((key, val));
            }
        }
    }
    out
}

fn parse_px(v: &str) -> Option<u32> {
    let trimmed = v.trim().trim_end_matches("px").trim();
    trimmed.parse::<u32>().ok()
}

fn filename_from_url(url: &str) -> String {
    let no_query = url.split(['?', '#']).next().unwrap_or(url);
    let tail = no_query.rsplit('/').next().unwrap_or("").trim();
    if tail.is_empty() || tail.contains(':') { "remote-image".into() } else { tail.to_owned() }
}

/// Heuristic for known email tracking pixels and open-tracking beacons.
pub fn is_tracker_url(lower_url: &str) -> bool {
    const HOST_HINTS: &[&str] = &[
        "://pixel.",
        "://track.",
        "://open.",
        "://beacon.",
        "list-manage.com/track/",
        "sendgrid.net/wf/open",
        "mailchimp.com/track",
        "t.sidekickopen",
        "hubspotlinks.com",
        "click.pstmrk.it",
        "postmarkapp.com/open",
        "mailgun.org/o/",
        "klaviyo.com/track",
        "mixmax.com/api/track",
        "superhuman.com/beacon",
        "google-analytics.com/collect",
    ];
    const PATH_HINTS: &[&str] = &["/open.gif", "/pixel.gif", "/beacon/", "/track/open", "/wf/open", "/1x1.gif", "/spacer.gif"];
    HOST_HINTS.iter().any(|h| lower_url.contains(h)) || PATH_HINTS.iter().any(|h| lower_url.contains(h))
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
        let s = sanitize("<img src=\"https://cdn.lakeside.example/a.png\" alt=\"A\">", Options::allow_remote());
        assert!(s.html.contains("https://cdn.lakeside.example/a.png"));
        assert_eq!(s.blocked_images, 0);
        assert_eq!(s.blocked_trackers, 0);
    }

    #[test]
    fn trackers_counted_separately_and_stay_blocked_when_images_loaded() {
        let html = r#"
            <img src="https://cdn.stripe.example/stripe-payout-header.png" width="600" height="120" alt="Stripe">
            <img src="https://pixel.tracker.example/open.gif?id=1" width="1" height="1" alt="">
            <img src="https://sendgrid.net/wf/open?upn=abc" style="display:none" alt="">
        "#;
        let blocked = sanitize(html, Options::default());
        assert_eq!(blocked.blocked_images, 3);
        assert_eq!(blocked.blocked_trackers, 2);
        assert_eq!(blocked.blocked_content_images(), 1);
        assert!(blocked.blocked_image_info.iter().any(|i| i.filename == "stripe-payout-header.png" && !i.is_tracker));

        let loaded = sanitize(html, Options::allow_remote());
        assert!(loaded.html.contains("stripe-payout-header.png"));
        assert!(!loaded.html.contains("open.gif"));
        assert!(!loaded.html.contains("sendgrid.net"));
        assert_eq!(loaded.blocked_trackers, 2);
        assert_eq!(loaded.blocked_content_images(), 0);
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
