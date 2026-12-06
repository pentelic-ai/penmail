//! Penmail's pipeline for showing mail bodies safely.
//!
//! Defence in depth, each layer enough on its own to stop remote loads:
//!
//! 1. [`sanitize`]: ammonia removes scripts, frames, forms, objects, `<link>`/`<meta>`, event
//!    handlers and every URL scheme but http(s)/mailto/cid/data-images. Inline `style`
//!    attributes pass through a CSS property allowlist; `<style>` blocks are scrubbed of
//!    `@import`, `url(…)` to anything but `data:`/`cid:`, `expression()`, `behavior` and fixed
//!    positioning. Remote images are dropped unless the person allows them for the message.
//! 2. [`document`] wraps the result with a `Content-Security-Policy` that allows nothing remote.
//! 3. [`reader`] (macOS): a `WKWebView` with JavaScript off, a non-persistent data store, a
//!    compiled `WKContentRuleList` blocking every URL, and a navigation delegate that cancels
//!    everything but our own load. Links open in the default browser.

mod css;
mod sanitize;

#[cfg(target_os = "macos")]
pub mod reader;

pub use sanitize::{Options, Sanitized, sanitize};

/// The Content-Security-Policy every rendered message carries.
pub const CSP: &str =
    "default-src 'none'; img-src data: cid:; style-src 'unsafe-inline'; font-src data:; form-action 'none'; base-uri 'none'";

/// Wraps sanitized body HTML in a full document for the reader: CSP, a neutral base style
/// (mail is authored for white paper), and a viewport that fits the pane.
pub fn document(body_html: &str) -> String {
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\">\
<meta http-equiv=\"Content-Security-Policy\" content=\"{CSP}\">\
<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
<meta name=\"color-scheme\" content=\"light\">\
<style>{BASE_CSS}</style></head><body>{body_html}</body></html>"
    )
}

const BASE_CSS: &str = "html{background:#fff}body{margin:0;padding:24px 32px;font:15px/1.55 -apple-system,'Helvetica Neue',sans-serif;color:#1b1b1b;word-wrap:break-word;overflow-wrap:anywhere}\
img{max-width:100%;height:auto}table{max-width:100%}pre{white-space:pre-wrap}a{color:#3b5cf6}\
blockquote{margin:0 0 0 8px;padding-left:12px;border-left:2px solid #d2d2d2;color:#5c5c5c}\
.pm-plain{white-space:pre-wrap;font:15px/1.6 -apple-system,'Helvetica Neue',sans-serif}";

/// Renders a plain-text body as HTML: escaped, wrapped, with `>` quotes as blockquotes and
/// bare http(s) links made clickable.
pub fn plain_text_html(text: &str) -> String {
    let mut out = String::from("<div class=\"pm-plain\">");
    let mut depth = 0usize;
    for line in text.lines() {
        let mut q = 0;
        let mut rest = line;
        while let Some(r) = rest.strip_prefix('>') {
            q += 1;
            rest = r.strip_prefix(' ').unwrap_or(r);
        }
        while depth < q {
            out.push_str("<blockquote>");
            depth += 1;
        }
        while depth > q {
            out.push_str("</blockquote>");
            depth -= 1;
        }
        linkify_into(&mut out, rest);
        out.push('\n');
    }
    for _ in 0..depth {
        out.push_str("</blockquote>");
    }
    out.push_str("</div>");
    out
}

fn escape_into(out: &mut String, s: &str) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
}

fn linkify_into(out: &mut String, line: &str) {
    let mut rest = line;
    while let Some(start) = rest.find("https://").or_else(|| rest.find("http://")) {
        escape_into(out, &rest[..start]);
        let tail = &rest[start..];
        let end = tail.find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | ')' | ']')).unwrap_or(tail.len());
        let url = tail[..end].trim_end_matches(['.', ',', ';', ':', '!', '?']);
        out.push_str("<a href=\"");
        escape_into(out, url);
        out.push_str("\">");
        escape_into(out, url);
        out.push_str("</a>");
        rest = &tail[url.len()..];
    }
    escape_into(out, rest);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_text_is_escaped_quoted_and_linked() {
        let h = plain_text_html("Hi <b>Alex</b>,\nsee https://status.lakeside.example/q3.\n> earlier\n>> older\nbye");
        assert!(h.contains("Hi &lt;b&gt;Alex&lt;/b&gt;"));
        assert!(h.contains("<a href=\"https://status.lakeside.example/q3\">https://status.lakeside.example/q3</a>."));
        assert!(h.contains("<blockquote>earlier\n<blockquote>older\n</blockquote></blockquote>bye"));
    }

    #[test]
    fn document_has_csp() {
        let d = document("<p>x</p>");
        assert!(d.contains("Content-Security-Policy"));
        assert!(d.contains("default-src 'none'"));
    }
}
