//! Shared raw Markdown syntax highlighter for editable `text_input` fields (`compose-03`
//! Markdown split view and `settings-06` Signatures editor).
//!
//! Produces display-only Rune [`Span`]s, [`LineFill`]s, [`LineLayout`]s, and fenced code-block
//! metadata without mutating the underlying [`rune::TextEdit`].

use rune::{Color, El, LineFill, LineLayout, Span, el};

use crate::theme::Ink;

/// Byte-offset metadata for one fenced code block (` ``` ... ``` `), used to draw its padded
/// 1 px bordered container inside a `text_input`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FencedBlock {
    /// Byte offset on the source line immediately preceding the opening fence, if not line 0.
    pub prev_line_byte: Option<usize>,
    /// Start byte offset of the opening fence line.
    pub start: usize,
    /// End byte offset of the closing fence line (or end of text while unclosed).
    pub end: usize,
    /// Start byte offset of the closing fence line (or last line while unclosed).
    pub end_line_byte: usize,
    /// Number of source lines spanned by the fenced block, including fence lines.
    pub line_count: usize,
}

/// Complete display-only syntax styling for raw Markdown text.
#[derive(Clone, Debug, Default)]
pub struct RawMarkdownStyle {
    pub spans: Vec<Span>,
    pub line_fills: Vec<LineFill>,
    pub line_layouts: Vec<LineLayout>,
    pub code_blocks: Vec<FencedBlock>,
}

/// Applies shared raw Markdown syntax highlighting to an editable `text_input` element.
pub fn apply_to_input(mut field: El, raw: &str, i: &Ink, line_height: f32, key_prefix: &str) -> El {
    let styled = highlight(raw, i);
    if !styled.spans.is_empty() {
        field = field.spans(styled.spans);
    }
    if !styled.line_fills.is_empty() {
        field = field.line_fills(styled.line_fills);
    }
    if !styled.line_layouts.is_empty() {
        field = field.line_layouts(styled.line_layouts);
    }
    let pad_y = 8.0;
    for (idx, blk) in styled.code_blocks.iter().enumerate() {
        let top_pad = if let Some(prev) = blk.prev_line_byte {
            field = field.line_widget(prev, pad_y, el().key(format!("{key_prefix}-code-top-{idx}")).fill(i.subtle).inert());
            pad_y
        } else {
            0.0
        };
        let box_h = top_pad + (blk.line_count as f32 * line_height) + pad_y;
        let frame = el()
            .key(format!("{key_prefix}-code-frame-{idx}"))
            .pin(Some(0.0), None, Some(0.0), Some(0.0))
            .h(box_h)
            .border(1.0, i.border)
            .inert();
        field = field.line_widget(
            blk.end_line_byte,
            pad_y,
            el().key(format!("{key_prefix}-code-bot-{idx}")).fill(i.subtle).inert().child(frame),
        );
    }
    field
}

/// Tokenizes `raw` Markdown into byte-range [`Span`]s and fenced code block regions.
pub fn highlight(raw: &str, i: &Ink) -> RawMarkdownStyle {
    let mut out = RawMarkdownStyle::default();
    if raw.is_empty() {
        return out;
    }

    let lines = split_lines_with_offsets(raw);
    let mut layouts = vec![LineLayout::default(); lines.len()];
    let mut has_code_block = false;

    let mut idx = 0usize;
    while idx < lines.len() {
        let (line_start, line_end, line) = lines[idx];
        let trimmed = line.trim_start();
        let lead_ws = line.len() - trimmed.len();

        if let Some(after_fence) = trimmed.strip_prefix("```") {
            has_code_block = true;
            let lang = after_fence.trim().to_ascii_lowercase();
            let is_json = lang == "json" || lang == "jsonc";
            let fence_start_idx = idx;
            let prev_line_byte = if idx > 0 { Some(lines[idx - 1].0) } else { None };

            // Opening fence line in accent.
            if line_start < line_end {
                out.spans.push(Span::new(line_start, line_end).color(i.accent));
            }
            layouts[idx] = LineLayout { first_line_x: 12.0, wrap_x: 12.0, nowrap: true };

            idx += 1;
            let mut end_idx = fence_start_idx;
            while idx < lines.len() {
                let (cs, ce, cline) = lines[idx];
                end_idx = idx;
                layouts[idx] = LineLayout { first_line_x: 12.0, wrap_x: 12.0, nowrap: true };
                if cline.trim_start().starts_with("```") {
                    if cs < ce {
                        out.spans.push(Span::new(cs, ce).color(i.accent));
                    }
                    idx += 1;
                    break;
                }
                if is_json {
                    highlight_json_line(cline, cs, i, &mut out.spans);
                } else if cs < ce {
                    out.spans.push(Span::new(cs, ce).color(i.text));
                }
                idx += 1;
            }

            let block_start = lines[fence_start_idx].0;
            let block_end = lines[end_idx].1.max(block_start + 1).min(raw.len());
            if block_start < block_end {
                out.line_fills.push(LineFill::new(block_start, block_end).bg(i.subtle).radius(0.0));
            }
            out.code_blocks.push(FencedBlock {
                prev_line_byte,
                start: block_start,
                end: block_end,
                end_line_byte: lines[end_idx].0,
                line_count: end_idx - fence_start_idx + 1,
            });
            continue;
        }

        if is_horizontal_rule(trimmed) {
            out.spans.push(Span::new(line_start, line_end).color(i.muted));
            idx += 1;
            continue;
        }

        // ATX heading (`# ` .. `###### `).
        if let Some(hashes) = heading_marker_len(trimmed) {
            let marker_start = line_start + lead_ws;
            let marker_end = marker_start + hashes;
            out.spans.push(Span::new(marker_start, marker_end).color(i.accent));
            let content_start = (marker_end + 1).min(line_end);
            if content_start < line_end {
                highlight_inline(&raw[content_start..line_end], content_start, i, Some(i.ink), &mut out.spans);
            }
            idx += 1;
            continue;
        }

        // Blockquote (`>`).
        if trimmed.starts_with('>') {
            let marker_start = line_start + lead_ws;
            let marker_end = marker_start + 1;
            out.spans.push(Span::new(marker_start, marker_end).color(i.accent));
            let mut content_start = marker_end;
            if raw.as_bytes().get(content_start) == Some(&b' ') {
                content_start += 1;
            }
            if content_start < line_end {
                highlight_inline(&raw[content_start..line_end], content_start, i, Some(i.muted), &mut out.spans);
            }
            idx += 1;
            continue;
        }

        // Unordered (`- `, `* `, `+ `) or ordered (`1. `) list item.
        if let Some(marker_len) = list_marker_len(trimmed) {
            let marker_start = line_start + lead_ws;
            let marker_end = marker_start + marker_len;
            out.spans.push(Span::new(marker_start, marker_end).color(i.accent));
            let content_start = (marker_end + 1).min(line_end);
            if content_start < line_end {
                highlight_inline(&raw[content_start..line_end], content_start, i, None, &mut out.spans);
            }
            idx += 1;
            continue;
        }

        // Normal paragraph line.
        if line_start < line_end {
            highlight_inline(line, line_start, i, None, &mut out.spans);
        }
        idx += 1;
    }

    if has_code_block {
        out.line_layouts = layouts;
    }
    out
}

fn split_lines_with_offsets(raw: &str) -> Vec<(usize, usize, &str)> {
    let mut lines = Vec::new();
    let mut start = 0usize;
    for (idx, b) in raw.bytes().enumerate() {
        if b == b'\n' {
            let end = if idx > start && raw.as_bytes()[idx - 1] == b'\r' { idx - 1 } else { idx };
            lines.push((start, end, &raw[start..end]));
            start = idx + 1;
        }
    }
    if start <= raw.len() {
        let end = if raw.len() > start && raw.as_bytes()[raw.len() - 1] == b'\r' { raw.len() - 1 } else { raw.len() };
        lines.push((start, end, &raw[start..end]));
    }
    lines
}

fn heading_marker_len(trimmed: &str) -> Option<usize> {
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    if (1..=6).contains(&hashes) && trimmed.as_bytes().get(hashes) == Some(&b' ') { Some(hashes) } else { None }
}

fn list_marker_len(trimmed: &str) -> Option<usize> {
    let b = trimmed.as_bytes();
    if matches!(b.first(), Some(b'-' | b'*' | b'+')) && b.get(1) == Some(&b' ') {
        return Some(1);
    }
    let digits = b.iter().take_while(|c| c.is_ascii_digit()).count();
    if digits > 0 && b.get(digits) == Some(&b'.') && b.get(digits + 1) == Some(&b' ') {
        return Some(digits + 1);
    }
    None
}

fn is_horizontal_rule(trimmed: &str) -> bool {
    let stripped: String = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
    stripped.len() >= 3
        && (stripped.bytes().all(|b| b == b'-') || stripped.bytes().all(|b| b == b'*') || stripped.bytes().all(|b| b == b'_'))
}

fn push_base(spans: &mut Vec<Span>, start: usize, end: usize, base_color: Option<Color>) {
    if start < end
        && let Some(c) = base_color
    {
        spans.push(Span::new(start, end).color(c));
    }
}

/// Highlights inline Markdown tokens within `slice`, emitting non-overlapping spans at byte
/// offsets `base..base + slice.len()`.
fn highlight_inline(slice: &str, base: usize, i: &Ink, base_color: Option<Color>, spans: &mut Vec<Span>) {
    let bytes = slice.as_bytes();
    let len = bytes.len();
    let mut pos = 0usize;
    let mut plain_start = 0usize;

    while pos < len {
        // 1. Inline code: `...`
        if bytes[pos] == b'`'
            && let Some(rel_end) = slice[pos + 1..].find('`')
            && rel_end > 0
        {
            push_base(spans, base + plain_start, base + pos, base_color);
            let close = pos + 1 + rel_end + 1;
            spans.push(Span::new(base + pos, base + close).color(i.accent));
            pos = close;
            plain_start = pos;
            continue;
        }

        // 2. Link: [label](url)
        if bytes[pos] == b'['
            && let Some((rb, rp)) = find_markdown_link(slice, pos)
        {
            push_base(spans, base + plain_start, base + pos, base_color);
            // `[` dimmed
            spans.push(Span::new(base + pos, base + pos + 1).color(i.muted));
            // `label` in accent
            if pos + 1 < rb {
                spans.push(Span::new(base + pos + 1, base + rb).color(i.accent));
            }
            // `](url)` dimmed
            spans.push(Span::new(base + rb, base + rp + 1).color(i.muted));
            pos = rp + 1;
            plain_start = pos;
            continue;
        }

        // 3. Bold: **text**
        if pos + 1 < len
            && bytes[pos] == b'*'
            && bytes[pos + 1] == b'*'
            && let Some(rel_end) = slice[pos + 2..].find("**")
            && rel_end > 0
        {
            push_base(spans, base + plain_start, base + pos, base_color);
            let inner_start = pos + 2;
            let inner_end = inner_start + rel_end;
            let close_end = inner_end + 2;
            spans.push(Span::new(base + pos, base + inner_start).color(i.muted));
            spans.push(Span::new(base + inner_start, base + inner_end).color(i.ink));
            spans.push(Span::new(base + inner_end, base + close_end).color(i.muted));
            pos = close_end;
            plain_start = pos;
            continue;
        }

        // 4. Italic: *text* (not `**`, not surrounded by spaces).
        if bytes[pos] == b'*'
            && bytes.get(pos + 1).is_some_and(|&b| b != b'*' && !b.is_ascii_whitespace())
            && let Some(rel_end) = find_closing_italic(slice, pos + 1)
        {
            push_base(spans, base + plain_start, base + pos, base_color);
            let inner_start = pos + 1;
            let inner_end = inner_start + rel_end;
            let close_end = inner_end + 1;
            spans.push(Span::new(base + pos, base + inner_start).color(i.muted));
            let mut inner = Span::new(base + inner_start, base + inner_end).italic();
            if let Some(c) = base_color {
                inner = inner.color(c);
            }
            spans.push(inner);
            spans.push(Span::new(base + inner_end, base + close_end).color(i.muted));
            pos = close_end;
            plain_start = pos;
            continue;
        }

        // Step to next UTF-8 character boundary.
        let ch_len = slice[pos..].chars().next().map_or(1, char::len_utf8);
        pos += ch_len;
    }

    push_base(spans, base + plain_start, base + len, base_color);
}

fn find_markdown_link(slice: &str, open_bracket: usize) -> Option<(usize, usize)> {
    let rest = &slice[open_bracket + 1..];
    let rb_rel = rest.find("](")?;
    if rb_rel == 0 {
        return None;
    }
    let rb = open_bracket + 1 + rb_rel;
    let url_start = rb + 2;
    let rp_rel = slice[url_start..].find(')')?;
    if rp_rel == 0 {
        return None;
    }
    Some((rb, url_start + rp_rel))
}

fn find_closing_italic(slice: &str, inner_start: usize) -> Option<usize> {
    let bytes = slice.as_bytes();
    let mut k = inner_start;
    while k < bytes.len() {
        if bytes[k] == b'*' {
            let prev_ok = k > inner_start && !bytes[k - 1].is_ascii_whitespace();
            let not_double = bytes.get(k + 1) != Some(&b'*');
            if prev_ok && not_double {
                return Some(k - inner_start);
            }
        }
        k += 1;
    }
    None
}

/// Highlights one line inside a fenced `json` code block: keys in `i.emphasis`, string values in
/// `i.success`, numbers/booleans in `i.accent`, braces and punctuation in `i.muted`.
fn highlight_json_line(line: &str, base: usize, i: &Ink, spans: &mut Vec<Span>) {
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut pos = 0usize;

    while pos < len {
        let b = bytes[pos];
        if b.is_ascii_whitespace() {
            pos += 1;
            continue;
        }
        if b == b'"' {
            let start = pos;
            pos += 1;
            while pos < len {
                if bytes[pos] == b'\\' && pos + 1 < len {
                    pos += 2;
                    continue;
                }
                if bytes[pos] == b'"' {
                    pos += 1;
                    break;
                }
                pos += 1;
            }
            let after = line[pos..].trim_start();
            let color = if after.starts_with(':') { i.emphasis } else { i.success };
            spans.push(Span::new(base + start, base + pos).color(color));
            continue;
        }
        if matches!(b, b'{' | b'}' | b'[' | b']' | b':' | b',') {
            spans.push(Span::new(base + pos, base + pos + 1).color(i.muted));
            pos += 1;
            continue;
        }
        if b.is_ascii_digit() || b == b'-' {
            let start = pos;
            pos += 1;
            while pos < len && (bytes[pos].is_ascii_digit() || matches!(bytes[pos], b'.' | b'e' | b'E' | b'+' | b'-')) {
                pos += 1;
            }
            spans.push(Span::new(base + start, base + pos).color(i.accent));
            continue;
        }
        let rest = &line[pos..];
        if let Some(kw) = ["true", "false", "null"].into_iter().find(|k| rest.starts_with(k)) {
            let end = pos + kw.len();
            if bytes.get(end).is_none_or(|c| !c.is_ascii_alphanumeric()) {
                spans.push(Span::new(base + pos, base + end).color(i.accent));
                pos = end;
                continue;
            }
        }
        let ch_len = rest.chars().next().map_or(1, char::len_utf8);
        spans.push(Span::new(base + pos, base + pos + ch_len).color(i.text));
        pos += ch_len;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span_colors<'a>(raw: &'a str, res: &RawMarkdownStyle) -> Vec<(&'a str, Option<Color>)> {
        res.spans.iter().map(|s| (&raw[s.start as usize..s.end as usize], s.color)).collect()
    }

    #[test]
    fn highlights_compose_markdown_blocks_and_json() {
        let i = Ink::dark();
        let raw = "## Webhook payload update\n\nIn `v0.4.2`.\n\n```json\n{\n  \"dkim\": \"pass\"\n}\n```\n\n- Tested\n\n> Live at [hooks.harbor.example/v1](https://hooks.harbor.example/v1)";
        let res = highlight(raw, &i);
        let pairs = span_colors(raw, &res);

        assert!(pairs.contains(&("##", Some(i.accent))));
        assert!(pairs.contains(&("Webhook payload update", Some(i.ink))));
        assert!(pairs.contains(&("`v0.4.2`", Some(i.accent))));
        assert!(pairs.contains(&("```json", Some(i.accent))));
        assert!(pairs.contains(&("\"dkim\"", Some(i.emphasis))));
        assert!(pairs.contains(&("\"pass\"", Some(i.success))));
        assert!(pairs.contains(&("```", Some(i.accent))));
        assert!(pairs.contains(&("-", Some(i.accent))));
        assert!(pairs.contains(&(">", Some(i.accent))));
        assert!(pairs.contains(&("hooks.harbor.example/v1", Some(i.accent))));
        assert!(pairs.contains(&("](https://hooks.harbor.example/v1)", Some(i.muted))));
        assert_eq!(res.code_blocks.len(), 1);
        assert_eq!(res.code_blocks[0].line_count, 5);
        assert_eq!(res.line_fills.len(), 1);
        assert!(!res.line_layouts.is_empty());
    }

    #[test]
    fn highlights_signature_markdown_bold_and_links() {
        let i = Ink::dark();
        let raw = "**Alex Rivera** · Principal, Northwind\n[northwind.example](https://northwind.example) · [github.com/arivera](https://github.com/arivera)\n`+1 (555) 014-2890`";
        let res = highlight(raw, &i);
        let pairs = span_colors(raw, &res);

        assert!(pairs.contains(&("**", Some(i.muted))));
        assert!(pairs.contains(&("Alex Rivera", Some(i.ink))));
        assert!(pairs.contains(&("[", Some(i.muted))));
        assert!(pairs.contains(&("northwind.example", Some(i.accent))));
        assert!(pairs.contains(&("](https://northwind.example)", Some(i.muted))));
        assert!(pairs.contains(&("github.com/arivera", Some(i.accent))));
        assert!(pairs.contains(&("`+1 (555) 014-2890`", Some(i.accent))));
        assert!(res.code_blocks.is_empty());
        assert!(res.line_layouts.is_empty());
    }
}
