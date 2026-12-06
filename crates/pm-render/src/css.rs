//! CSS scrubbing. Not a CSS parser: a conservative filter that removes anything able to reach
//! the network or escape the message's box, and keeps the rest so newsletters lay out.

/// Inline `style` properties mail may use: layout, box, type and colour. Anything not listed
/// is dropped (`position`, `behavior`, `-moz-binding`, `content`, `cursor`, …).
const ALLOWED: &[&str] = &[
    "background-color",
    "border",
    "border-bottom",
    "border-bottom-color",
    "border-bottom-style",
    "border-bottom-width",
    "border-collapse",
    "border-color",
    "border-left",
    "border-left-color",
    "border-left-style",
    "border-left-width",
    "border-radius",
    "border-right",
    "border-right-color",
    "border-right-style",
    "border-right-width",
    "border-spacing",
    "border-style",
    "border-top",
    "border-top-color",
    "border-top-style",
    "border-top-width",
    "border-width",
    "box-sizing",
    "caption-side",
    "clear",
    "color",
    "direction",
    "display",
    "float",
    "font",
    "font-family",
    "font-size",
    "font-style",
    "font-variant",
    "font-weight",
    "height",
    "letter-spacing",
    "line-height",
    "list-style",
    "list-style-position",
    "list-style-type",
    "margin",
    "margin-bottom",
    "margin-left",
    "margin-right",
    "margin-top",
    "max-height",
    "max-width",
    "min-height",
    "min-width",
    "mso-line-height-rule",
    "opacity",
    "outline",
    "overflow",
    "padding",
    "padding-bottom",
    "padding-left",
    "padding-right",
    "padding-top",
    "table-layout",
    "text-align",
    "text-decoration",
    "text-indent",
    "text-transform",
    "vertical-align",
    "visibility",
    "white-space",
    "width",
    "word-break",
    "word-spacing",
    "word-wrap",
    "background",
    "background-image",
    "background-position",
    "background-repeat",
    "background-size",
];

/// Whether a value is free of remote references and script-like constructs.
fn value_is_safe(v: &str) -> bool {
    let l = v.to_ascii_lowercase();
    if l.contains("expression(") || l.contains("javascript:") || l.contains("vbscript:") || l.contains("\\") {
        return false;
    }
    url_refs_are_local(&l)
}

/// Every `url(...)` in `s` points at `data:` or `cid:`.
fn url_refs_are_local(lower: &str) -> bool {
    let mut rest = lower;
    while let Some(i) = rest.find("url(") {
        let inner = rest[i + 4..].trim_start().trim_start_matches(['"', '\'']);
        if !(inner.starts_with("data:image/") || inner.starts_with("cid:")) {
            return false;
        }
        rest = &rest[i + 4..];
    }
    true
}

/// Splits declarations on `;` outside quotes and parentheses (so `data:` URIs survive).
fn declarations(block: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut depth, mut quote, mut start) = (0i32, None::<char>, 0usize);
    for (i, c) in block.char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '(') => depth += 1,
            (None, ')') => depth -= 1,
            (None, ';') if depth <= 0 => {
                out.push(&block[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(&block[start..]);
    out
}

/// Filters an inline `style` attribute: allowed properties with safe values only.
pub fn filter_inline(style: &str) -> String {
    let mut out = Vec::new();
    for decl in declarations(style) {
        let Some((prop, value)) = decl.split_once(':') else {
            continue;
        };
        let p = prop.trim().to_ascii_lowercase();
        let v = value.trim();
        if v.is_empty() || !ALLOWED.contains(&p.as_str()) || !value_is_safe(v) {
            continue;
        }
        out.push(format!("{p}:{v}"));
    }
    out.join(";")
}

/// Scrubs a `<style>` block: drops `@import`, `@font-face` (fonts load from URLs), and any
/// declaration with a remote `url()`, `expression()`, `behavior`, `-moz-binding` or fixed/sticky
/// positioning. Comments are removed first so they can't hide anything.
pub fn scrub_stylesheet(css: &str) -> String {
    let css = strip_comments(css);
    let mut out = String::with_capacity(css.len());
    let mut i = 0;
    let b = css.as_bytes();
    while i < b.len() {
        if b[i] == b'@' {
            let at = css[i..].to_ascii_lowercase();
            if at.starts_with("@import") || at.starts_with("@charset") || at.starts_with("@namespace") {
                i += css[i..].find(';').map_or(css.len() - i, |e| e + 1);
                continue;
            }
            if at.starts_with("@font-face") {
                i += skip_block(&css[i..]);
                continue;
            }
        }
        if b[i] == b'{' {
            // A declaration block: filter each declaration.
            let end = css[i + 1..].find(['{', '}']).map_or(css.len(), |e| i + 1 + e);
            if end < b.len() && b[end] == b'{' {
                // A nested block (@media …{ .rule{…} }): descend into it.
                out.push('{');
                i += 1;
                continue;
            }
            out.push('{');
            let mut kept = Vec::new();
            for decl in declarations(&css[i + 1..end]) {
                let Some((prop, value)) = decl.split_once(':') else {
                    continue;
                };
                let p = prop.trim().to_ascii_lowercase();
                let v = value.trim();
                let lv = v.to_ascii_lowercase();
                let bad_prop = p == "behavior" || p == "-moz-binding" || p.starts_with("-webkit-user-modify");
                let bad_pos = p == "position" && (lv.starts_with("fixed") || lv.starts_with("sticky"));
                if bad_prop || bad_pos || !value_is_safe(v) {
                    continue;
                }
                kept.push(format!("{p}:{v}"));
            }
            out.push_str(&kept.join(";"));
            if end < b.len() {
                out.push('}');
            }
            i = end + 1;
            continue;
        }
        let ch = css[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn strip_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(s) = rest.find("/*") {
        out.push_str(&rest[..s]);
        rest = rest[s + 2..].find("*/").map_or("", |e| &rest[s + 2 + e + 2..]);
    }
    out.push_str(rest);
    out
}

/// Length of an at-rule through its matching `}`.
fn skip_block(s: &str) -> usize {
    let mut depth = 0i32;
    for (i, c) in s.char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth <= 0 {
                    return i + 1;
                }
            }
            _ => {}
        }
    }
    s.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_allowlist() {
        assert_eq!(filter_inline("color: red; position: fixed; top:0"), "color:red");
        assert_eq!(filter_inline("background:url(https://t.example/p.gif)"), "");
        assert_eq!(filter_inline("background-image:url('data:image/png;base64,AA')"), "background-image:url('data:image/png;base64,AA')");
        assert_eq!(filter_inline("width: expression(alert(1))"), "");
        assert_eq!(filter_inline("font-family:\\6a avascript"), "");
    }

    #[test]
    fn stylesheet_scrub() {
        let css = "@import url(https://x.example/a.css);\n@font-face{font-family:x;src:url(https://f.example/x.woff)}\n\
                   .a{color:red;background:url(https://t.example/b.gif)}\n/* url(https://hidden.example) */\
                   .m{position:fixed;top:0}\n@media (max-width:600px){.c{width:100%;behavior:url(x.htc)}}";
        let out = scrub_stylesheet(css);
        assert!(!out.contains("https://"), "{out}");
        assert!(!out.contains("@import"));
        assert!(!out.contains("fixed"));
        assert!(!out.contains("behavior"));
        assert!(out.contains(".a{color:red}"));
        assert!(out.contains("@media (max-width:600px){.c{width:100%}}"), "{out}");
    }
}
