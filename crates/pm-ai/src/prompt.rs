//! Prompt formatting, context-window budgeting, and output normalization for on-device models.

use crate::{BriefingInput, BriefingSummary, Error, Result, ThreadInput, ThreadSummary};

/// Conservative character budget for thread prompts (keeps inputs well within a 4k-token context).
pub const MAX_THREAD_PROMPT_CHARS: usize = 6_000;
/// Conservative character budget for morning briefing prompts.
pub const MAX_BRIEFING_PROMPT_CHARS: usize = 4_000;
/// Maximum number of threads included in a morning briefing prompt.
pub const MAX_BRIEFING_THREADS: usize = 15;
/// Maximum number of summary bullets shown in the reader card.
pub const MAX_BULLETS: usize = 3;
/// Maximum number of quick-reply chips shown in the reader.
pub const MAX_QUICK_REPLIES: usize = 3;
/// Maximum display length for a quick-reply chip.
pub const MAX_QUICK_REPLY_CHARS: usize = 72;

/// Formats a thread into a compact, bounded prompt for on-device summarization.
pub fn format_thread_prompt(input: &ThreadInput) -> String {
    let mut out = String::new();
    let subject = if input.subject.trim().is_empty() { "(no subject)" } else { input.subject.trim() };
    out.push_str("Subject: ");
    out.push_str(&truncate_chars(subject, 200));
    out.push('\n');
    if let Some(addr) = input.recipient_address.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        out.push_str("Recipient mailbox: ");
        out.push_str(&truncate_chars(addr, 120));
        out.push('\n');
    }
    out.push_str("\nMessages (oldest to newest):\n");

    if input.messages.is_empty() {
        out.push_str("(empty thread)\n");
        return out;
    }

    // Prioritize the newest messages when a long thread must be trimmed to fit the context window.
    let remaining_budget = MAX_THREAD_PROMPT_CHARS.saturating_sub(out.len());
    let per_msg_budget = (remaining_budget / input.messages.len().min(6)).clamp(400, 2_000);
    let mut blocks: Vec<String> = Vec::new();
    let mut used = 0usize;

    for msg in input.messages.iter().rev() {
        let mut block = String::new();
        block.push_str("---\nFrom: ");
        block.push_str(&truncate_chars(msg.from.trim(), 120));
        if !msg.date.trim().is_empty() {
            block.push_str(" | Date: ");
            block.push_str(&truncate_chars(msg.date.trim(), 60));
        }
        block.push('\n');
        let cleaned = collapse_blank_lines(msg.body.trim());
        block.push_str(&truncate_chars(&cleaned, per_msg_budget));
        block.push('\n');

        if used + block.len() > remaining_budget && !blocks.is_empty() {
            break;
        }
        used += block.len();
        blocks.push(block);
    }

    for block in blocks.into_iter().rev() {
        out.push_str(&block);
    }
    out
}

/// Formats today's threads into a compact, bounded prompt for the morning briefing paragraph.
pub fn format_briefing_prompt(input: &BriefingInput) -> String {
    let mut out = String::new();
    if let Some(name) = input.user_name.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        out.push_str("User: ");
        out.push_str(&truncate_chars(name, 60));
        out.push('\n');
    }
    if !input.date_label.trim().is_empty() {
        out.push_str("Date: ");
        out.push_str(&truncate_chars(input.date_label.trim(), 40));
        out.push('\n');
    }
    out.push_str("Important threads today:\n");

    let mut included = 0usize;
    for t in input.threads.iter().take(MAX_BRIEFING_THREADS) {
        let mut line = String::new();
        line.push_str("- [");
        line.push_str(&truncate_chars(t.account_label.trim(), 40));
        if t.is_alert {
            line.push_str(", alert");
        }
        if t.needs_reply {
            line.push_str(", needs reply");
        }
        if t.unread {
            line.push_str(", unread");
        }
        line.push_str("] ");
        line.push_str(&truncate_chars(t.from.trim(), 60));
        line.push_str(": ");
        line.push_str(&truncate_chars(t.subject.trim(), 100));
        if !t.snippet.trim().is_empty() {
            line.push_str(" | ");
            line.push_str(&truncate_chars(t.snippet.trim(), 160));
        }
        line.push('\n');
        if out.len() + line.len() > MAX_BRIEFING_PROMPT_CHARS && included > 0 {
            break;
        }
        out.push_str(&line);
        included += 1;
    }

    if included == 0 {
        out.push_str("(no unread threads)\n");
    }
    out
}

/// Cleans and bounds a raw [`ThreadSummary`] returned by an on-device model.
pub fn normalize_thread_summary(raw: ThreadSummary) -> Result<ThreadSummary> {
    let mut bullets = Vec::with_capacity(MAX_BULLETS);
    for b in raw.bullets {
        let clean = strip_list_prefix(&b);
        if !clean.is_empty() && !bullets.contains(&clean) {
            bullets.push(clean);
            if bullets.len() == MAX_BULLETS {
                break;
            }
        }
    }
    if bullets.is_empty() {
        return Err(Error::InvalidOutput("model returned zero summary bullets".into()));
    }

    let mut quick_replies = Vec::with_capacity(MAX_QUICK_REPLIES);
    for r in raw.quick_replies {
        let clean = strip_reply_wrapper(&r);
        if !clean.is_empty() && !quick_replies.contains(&clean) {
            quick_replies.push(truncate_chars(&clean, MAX_QUICK_REPLY_CHARS));
            if quick_replies.len() == MAX_QUICK_REPLIES {
                break;
            }
        }
    }

    Ok(ThreadSummary { bullets, quick_replies })
}

/// Cleans a raw [`BriefingSummary`] into a single crisp paragraph.
pub fn normalize_briefing_summary(raw: BriefingSummary) -> Result<BriefingSummary> {
    let collapsed = raw.summary.split_whitespace().collect::<Vec<_>>().join(" ").trim_matches(|c| c == '"' || c == '\'').trim().to_owned();
    if collapsed.is_empty() {
        return Err(Error::InvalidOutput("model returned an empty morning briefing".into()));
    }
    Ok(BriefingSummary { summary: collapsed })
}

fn strip_list_prefix(s: &str) -> String {
    let t = s.trim();
    let t = t
        .strip_prefix("- ")
        .or_else(|| t.strip_prefix("* "))
        .or_else(|| t.strip_prefix("• "))
        .or_else(|| {
            let bytes = t.as_bytes();
            if bytes.len() >= 3 && bytes[0].is_ascii_digit() && (bytes[1] == b'.' || bytes[1] == b')') && bytes[2] == b' ' {
                Some(&t[3..])
            } else {
                None
            }
        })
        .unwrap_or(t);
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn strip_reply_wrapper(s: &str) -> String {
    let cleaned = strip_list_prefix(s);
    cleaned.trim_matches(|c| c == '"' || c == '\'' || c == '`').trim().to_owned()
}

fn collapse_blank_lines(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut blank_run = 0u8;
    for line in s.lines() {
        let trimmed = line.trim_end();
        if trimmed.is_empty() {
            blank_run = blank_run.saturating_add(1);
            if blank_run == 1 && !out.is_empty() {
                out.push('\n');
            }
        } else {
            blank_run = 0;
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(trimmed);
        }
    }
    out
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let mut chars = s.chars();
    let taken: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        let trimmed = taken.trim_end();
        format!("{trimmed}...")
    } else {
        taken
    }
}
