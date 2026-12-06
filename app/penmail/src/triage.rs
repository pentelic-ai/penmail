//! Keyboard triage mode (`⇧T`): full-window inbox-zero sprint with segmented progress bar,
//! stacked message cards, undo history and RFC 8058 one-click unsubscribe.

use pm_store::ListItem;

/// A transient bottom-right undo toast inside Triage mode.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TriageToast {
    pub message: String,
    pub action: Option<String>,
    /// Remaining countdown seconds shown in the circular pill (optional).
    pub count: Option<u32>,
    pub is_error: bool,
}

/// What one triage step did, so `Z` can undo it in place.
#[derive(Clone, Debug)]
pub enum TriageStepKind {
    Archived,
    Snoozed,
    Unsubscribed,
    KeptUnread,
    Skipped,
}

/// One undoable step in the triage session.
#[derive(Clone, Debug)]
pub struct TriageUndo {
    pub index: usize,
    pub item: ListItem,
    pub kind: TriageStepKind,
}

/// State of an active Keyboard Triage sprint (`command-08`).
#[derive(Clone, Debug)]
pub struct TriageState {
    /// Remaining messages to triage (plus already-skipped messages kept at their positions).
    pub queue: Vec<ListItem>,
    /// Index of the current card inside `queue`.
    pub cursor: usize,
    /// Total messages at the start of the sprint.
    pub total: usize,
    /// How many messages have been acted on (done ticks in the progress bar).
    pub processed: usize,
    /// How many messages were cleared (archived, snoozed, unsubscribed).
    pub cleared: usize,
    /// Unix timestamp when the sprint started (for the elapsed timer).
    pub started_at: i64,
    /// Whether collapsed prior messages in the thread are expanded (`O`).
    pub expanded_earlier: bool,
    /// Transient undo/status toast in the bottom-right corner.
    pub toast: Option<TriageToast>,
    /// Local triage undo stack (newest last).
    pub history: Vec<TriageUndo>,
    /// Whether an RFC 8058 one-click unsubscribe HTTP POST is currently in flight.
    pub unsub_busy: bool,
    /// Which of the 5 hardware keys is highlighted as default/active (0=Archive..4=Next).
    pub active_key: usize,
}

impl TriageState {
    pub fn start(items: Vec<ListItem>, started_at: i64) -> Self {
        let total = items.len();
        Self {
            queue: items,
            cursor: 0,
            total,
            processed: 0,
            cleared: 0,
            started_at,
            expanded_earlier: false,
            toast: None,
            history: Vec::new(),
            unsub_busy: false,
            active_key: 0,
        }
    }

    pub fn current(&self) -> Option<&ListItem> {
        self.queue.get(self.cursor)
    }

    pub fn up_next(&self) -> Option<&ListItem> {
        self.queue.get(self.cursor + 1)
    }

    pub fn remaining(&self) -> usize {
        self.total.saturating_sub(self.processed)
    }

    pub fn percent(&self) -> u32 {
        if self.total == 0 { 100 } else { ((self.processed as f32 / self.total as f32) * 100.0).round() as u32 }
    }

    pub fn elapsed_label(&self, now: i64) -> String {
        let secs = (now - self.started_at).max(0);
        let mins = secs / 60;
        let rem = secs % 60;
        if mins == 0 { format!("{rem}s") } else { format!("{mins}m {rem:02}s") }
    }

    /// Removes the current card from the queue and advances progress.
    pub fn clear_current(&mut self, kind: TriageStepKind, toast_msg: String) -> Option<ListItem> {
        if self.cursor >= self.queue.len() {
            return None;
        }
        let item = self.queue.remove(self.cursor);
        if self.cursor >= self.queue.len() && self.cursor > 0 {
            self.cursor = self.queue.len().saturating_sub(1);
        }
        self.processed = (self.processed + 1).min(self.total);
        self.cleared += 1;
        self.expanded_earlier = false;
        self.toast = Some(TriageToast { message: toast_msg, action: Some("Undo · Z".into()), count: Some(4), is_error: false });
        self.history.push(TriageUndo { index: self.cursor, item: item.clone(), kind });
        Some(item)
    }

    /// Advances to the next card without clearing (`J` skip or `⇧U` keep unread).
    pub fn advance(&mut self, keep_unread: bool) -> Option<ListItem> {
        let item = self.queue.get(self.cursor)?.clone();
        let idx = self.cursor;
        if self.cursor + 1 < self.queue.len() {
            self.cursor += 1;
        } else {
            self.cursor = self.queue.len();
        }
        self.processed = (self.processed + 1).min(self.total);
        self.expanded_earlier = false;
        let kind = if keep_unread { TriageStepKind::KeptUnread } else { TriageStepKind::Skipped };
        if keep_unread {
            let who = item.meta.from.as_ref().map(|f| f.display().to_owned()).unwrap_or_default();
            self.toast = Some(TriageToast {
                message: format!("Kept unread · {who}"),
                action: Some("Undo · Z".into()),
                count: Some(4),
                is_error: false,
            });
        }
        self.history.push(TriageUndo { index: idx, item: item.clone(), kind });
        Some(item)
    }

    /// Steps back to the previous card (`K`).
    pub fn prev(&mut self) -> bool {
        if self.cursor > 0 {
            self.cursor -= 1;
            self.expanded_earlier = false;
            true
        } else {
            false
        }
    }

    /// Pops the newest triage action and restores the card.
    pub fn undo(&mut self) -> Option<TriageUndo> {
        let step = self.history.pop()?;
        match step.kind {
            TriageStepKind::Archived | TriageStepKind::Snoozed | TriageStepKind::Unsubscribed => {
                let at = step.index.min(self.queue.len());
                self.queue.insert(at, step.item.clone());
                self.cursor = at;
                self.cleared = self.cleared.saturating_sub(1);
                self.processed = self.processed.saturating_sub(1);
            }
            TriageStepKind::KeptUnread | TriageStepKind::Skipped => {
                self.cursor = step.index.min(self.queue.len().saturating_sub(1));
                self.processed = self.processed.saturating_sub(1);
            }
        }
        self.expanded_earlier = false;
        self.toast = None;
        Some(step)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use pm_core::{AccountId, Address, Flags, MailboxId, MessageId, MessageMeta, ThreadId};

    fn fake_item(n: u32, from: &str, subj: &str) -> ListItem {
        let acct = AccountId::new("a1");
        let mb = MailboxId::for_remote(&acct, "INBOX");
        let id = MessageId::imap(&mb, 1, n);
        ListItem {
            meta: MessageMeta {
                thread: ThreadId::new(id.as_str()),
                id,
                account: acct,
                mailbox: mb,
                uid: n,
                remote_id: None,
                message_id: None,
                in_reply_to: None,
                references: vec![],
                from: Some(Address::new(Some(from), format!("{n}@lakeside.example"))),
                to: vec![],
                cc: vec![],
                subject: subj.into(),
                snippet: "hello".into(),
                date: 1000,
                flags: Flags::default(),
                size: 100,
                has_attachments: false,
            },
            account_color: 0,
            account_email: "support@fernhill.example".into(),
            thread_count: 1,
        }
    }

    #[test]
    fn triage_sprint_progress_clear_and_undo() {
        let items = vec![fake_item(1, "Mira Santos", "Export"), fake_item(2, "Jordan Lee", "Access")];
        let mut t = TriageState::start(items, 1000);
        assert_eq!(t.remaining(), 2);
        assert_eq!(t.percent(), 0);
        assert_eq!(t.elapsed_label(1102), "1m 42s");

        let cleared = t.clear_current(TriageStepKind::Archived, "Archived Mira Santos".into());
        assert!(cleared.is_some());
        assert_eq!(t.cleared, 1);
        assert_eq!(t.processed, 1);
        assert_eq!(t.percent(), 50);
        assert_eq!(t.current().unwrap().meta.subject, "Access");

        assert!(t.undo().is_some());
        assert_eq!(t.cleared, 0);
        assert_eq!(t.processed, 0);
        assert_eq!(t.current().unwrap().meta.subject, "Export");
    }
}
