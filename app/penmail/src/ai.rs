//! On-device AI state, prompt builders, and quick-reply insertion.
//!
//! Backed strictly by `pm-ai` (Apple FoundationModels on macOS 26+ Apple silicon). When
//! unavailable, or switched off in Settings -> Privacy, every AI surface stays hidden. The
//! morning briefing card is A's (`ui::inbox::briefing`); I only fills its paragraph slot.

use std::collections::{HashMap, HashSet};

use pm_ai::{Availability, BriefingInput, BriefingSummary, BriefingThread, ThreadInput, ThreadMessage, ThreadSummary};
use pm_core::{DraftKind, MessageId, MessageMeta, ThreadId};
use pm_store::ListItem;
use rune::TextEdit;
use serde::{Deserialize, Serialize};

use crate::compose::Compose;
use crate::state::{AppState, Body, Folder};

/// Device-only persisted collapse/read choice for a thread's on-device AI summary.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SummaryThreadPref {
    /// User explicitly collapsed the summary for this thread.
    Collapsed,
    /// User explicitly expanded the summary for this thread.
    Expanded,
    /// First-open expanded summary was already shown; subsequent opens default to collapsed.
    Read,
}

/// Cap stored per-thread summary prefs so the local device `kv` table stays bounded.
const MAX_SUMMARY_PREFS: usize = 500;
/// Open message bodies shorter than this (non-quoted characters) default the summary to collapsed.
const SHORT_OPEN_BODY_CHARS: usize = 240;
/// Minimum total messages in a thread to treat it as a long thread for first-open summary expansion.
const LONG_THREAD_MIN_MESSAGES: usize = 4;

/// Cached on-device summary state for one message thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ThreadSummaryState {
    Loading,
    Ready(ThreadSummary),
    Failed,
}

/// On-device morning briefing generation state.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum BriefingState {
    #[default]
    Idle,
    Loading,
    Ready(BriefingSummary),
    Failed,
}

/// Per-window state for on-device AI features (summaries, quick replies, morning briefing).
#[derive(Clone, Debug)]
pub struct AiState {
    /// Live FoundationModels availability on this Mac (or fixture state in headless scenes/tests).
    pub availability: Availability,
    /// Mirrors Settings -> Privacy's `prefs.privacy.ai_summaries` (`pref.ai_summaries`, the one
    /// stored value). On by default where available.
    pub enabled: bool,
    /// Whether the reader summary card and quick-reply strip are open.
    pub summary_open: bool,
    /// Whether the summary card's bullet list is collapsed to its header strip.
    pub summary_collapsed: bool,
    /// Cached per-message thread summaries.
    pub summaries: HashMap<MessageId, ThreadSummaryState>,
    /// Per-thread summary collapse/read state, persisted on this device only (`pref.ai_summary_prefs`).
    pub summary_prefs: HashMap<ThreadId, SummaryThreadPref>,
    /// On-device one-paragraph morning briefing text.
    pub briefing: BriefingState,
}

impl Default for AiState {
    fn default() -> Self {
        Self {
            availability: Availability::UnsupportedDevice,
            enabled: true,
            summary_open: true,
            summary_collapsed: false,
            summaries: HashMap::new(),
            summary_prefs: HashMap::new(),
            briefing: BriefingState::Idle,
        }
    }
}

impl AiState {
    /// True only when FoundationModels is available on this Mac AND the Privacy toggle is on.
    pub fn active(&self) -> bool {
        self.availability.is_available() && self.enabled
    }

    pub fn summary_for(&self, id: &MessageId) -> Option<&ThreadSummaryState> {
        self.summaries.get(id)
    }

    pub fn ready_summary(&self, id: &MessageId) -> Option<&ThreadSummary> {
        match self.summaries.get(id) {
            Some(ThreadSummaryState::Ready(s)) => Some(s),
            _ => None,
        }
    }
}

/// Inserts a quick-reply string cleanly at the top of a reply draft (before signature and quote).
pub fn insert_quick_reply_into(c: &mut Compose, reply: &str) {
    let reply = reply.trim();
    if reply.is_empty() {
        return;
    }
    let existing = c.body.text.as_str();
    let new_body =
        if existing.starts_with('\n') || existing.is_empty() { format!("{reply}{existing}") } else { format!("{reply}\n\n{existing}") };
    c.body = TextEdit::new(new_body).with_return_inserts_newline(true);
    c.body.set_caret(reply.len());
}

/// Builds a [`ThreadInput`] from the selected message and its loaded body/earlier messages.
#[cfg(test)]
pub fn build_thread_input(item: &ListItem, body: &Body) -> ThreadInput {
    build_thread_input_with_earlier(item, body, &body.earlier)
}

/// Builds a [`ThreadInput`] using the full chronological list of earlier messages (including any
/// folded into the reader's collapse gap).
pub fn build_thread_input_with_earlier(item: &ListItem, body: &Body, all_earlier: &[MessageMeta]) -> ThreadInput {
    let mut messages = Vec::with_capacity(all_earlier.len() + 1);
    for m in all_earlier {
        let from = m
            .from
            .as_ref()
            .map(|a| match &a.name {
                Some(n) if !n.is_empty() => format!("{n} <{}>", a.email),
                _ => a.email.clone(),
            })
            .unwrap_or_else(|| "Unknown".into());
        messages.push(ThreadMessage {
            from,
            to: m.to.iter().map(|a| a.email.clone()).collect(),
            date: crate::ui::inbox::long_time(m.date),
            body: m.snippet.clone(),
        });
    }
    let latest_from = item
        .meta
        .from
        .as_ref()
        .map(|a| match &a.name {
            Some(n) if !n.is_empty() => format!("{n} <{}>", a.email),
            _ => a.email.clone(),
        })
        .unwrap_or_else(|| "Unknown".into());
    let latest_body = body.text.as_deref().filter(|t| !t.trim().is_empty()).unwrap_or(&item.meta.snippet).to_owned();
    messages.push(ThreadMessage {
        from: latest_from,
        to: item.meta.to.iter().map(|a| a.email.clone()).collect(),
        date: crate::ui::inbox::long_time(item.meta.date),
        body: latest_body,
    });

    ThreadInput { subject: item.meta.subject.clone(), messages, recipient_address: Some(item.account_email.clone()) }
}

fn looks_like_alert(item: &ListItem) -> bool {
    let sub = item.meta.subject.to_ascii_lowercase();
    let email = item.account_email.to_ascii_lowercase();
    let from = item.meta.from.as_ref().map(|a| a.email.to_ascii_lowercase()).unwrap_or_default();
    sub.contains("deploy")
        || sub.contains("failed")
        || sub.contains("alert")
        || email.starts_with("alerts@")
        || from.contains("alerts@")
        || from.contains("deploy")
}

fn looks_like_needs_reply(item: &ListItem, own_emails: &HashSet<String>) -> bool {
    if !item.meta.unread() || looks_like_alert(item) {
        return false;
    }
    let Some(from) = &item.meta.from else { return false };
    let email = from.email.to_ascii_lowercase();
    if own_emails.contains(&email) {
        return false;
    }
    !email.starts_with("noreply@")
        && !email.starts_with("no-reply@")
        && !email.starts_with("notifications@")
        && !email.starts_with("payouts@")
        && !email.starts_with("hello@resend.")
}

fn briefing_date_label(ts: i64) -> String {
    let Ok(t) = time::OffsetDateTime::from_unix_timestamp(ts) else {
        return String::new();
    };
    let t = t.to_offset(time::UtcOffset::current_local_offset().unwrap_or(time::UtcOffset::UTC));
    format!("{} {} {}", &t.weekday().to_string()[..3], &t.month().to_string()[..3], t.day())
}

fn first_name(s: &AppState) -> String {
    if let Some(name) = s.me.as_ref().and_then(|m| m.user.name.as_deref()).filter(|n| !n.trim().is_empty())
        && let Some(first) = name.split_whitespace().next()
    {
        return first.to_owned();
    }
    if s.sample { "Alex".into() } else { "there".into() }
}

/// Builds a [`BriefingInput`] from the inbox's unread and important threads.
pub fn build_briefing_input(s: &AppState) -> BriefingInput {
    let own_emails: HashSet<String> = s
        .accounts
        .iter()
        .flat_map(|a| std::iter::once(a.email.to_ascii_lowercase()).chain(a.aliases.iter().map(|al| al.to_ascii_lowercase())))
        .collect();

    let mut threads: Vec<BriefingThread> = s
        .items
        .iter()
        .filter(|it| it.meta.unread())
        .map(|it| {
            let account_label = s.account(&it.meta.account).map(|a| a.label().to_owned()).unwrap_or_else(|| it.account_email.clone());
            let from = it.meta.from.as_ref().map(|f| f.display().to_owned()).unwrap_or_else(|| "Unknown".into());
            let is_alert = looks_like_alert(it);
            let needs_reply = looks_like_needs_reply(it, &own_emails);
            BriefingThread {
                id: it.meta.id.as_str().to_owned(),
                account_label,
                account_email: it.account_email.clone(),
                from,
                subject: it.meta.subject.clone(),
                snippet: it.meta.snippet.clone(),
                unread: it.meta.unread(),
                needs_reply,
                is_alert,
            }
        })
        .collect();

    // Put alerts and needs-reply threads first so context budgeting keeps the most actionable mail.
    threads.sort_by_key(|t| (!t.is_alert, !t.needs_reply));

    BriefingInput { user_name: Some(first_name(s)), date_label: briefing_date_label(crate::ui::inbox::now(s)), threads }
}

/// Whether the open message body is short enough that the AI summary should collapse to one line
/// by default (leaving more vertical room for the message itself).
pub fn is_open_message_short(body: &Body, meta: &MessageMeta) -> bool {
    let raw = body.text.as_deref().unwrap_or(&meta.snippet);
    let (visible, _) = crate::reader_state::split_quoted_text(raw);
    let trimmed = visible.trim();
    let non_empty_lines = trimmed.lines().filter(|l| !l.trim().is_empty()).count();
    trimmed.chars().count() < SHORT_OPEN_BODY_CHARS && non_empty_lines < 4
}

/// Loads device-only per-thread AI summary collapse/read preferences from the local store.
pub fn load_summary_prefs(store: &pm_store::Store) -> HashMap<ThreadId, SummaryThreadPref> {
    store
        .kv_json::<HashMap<String, SummaryThreadPref>>(crate::account::keys::AI_SUMMARY_PREFS)
        .ok()
        .flatten()
        .unwrap_or_default()
        .into_iter()
        .map(|(k, v)| (ThreadId::new(k), v))
        .collect()
}

/// Serializes per-thread AI summary preferences into a bounded JSON map for device-only storage.
pub fn encode_summary_prefs(prefs: &HashMap<ThreadId, SummaryThreadPref>) -> HashMap<String, SummaryThreadPref> {
    let mut entries: Vec<(&ThreadId, SummaryThreadPref)> = prefs.iter().map(|(k, &v)| (k, v)).collect();
    if entries.len() > MAX_SUMMARY_PREFS {
        // Keep explicit user choices first when trimming to the cap.
        entries.sort_by_key(|(k, v)| (matches!(v, SummaryThreadPref::Read), k.as_str()));
        entries.truncate(MAX_SUMMARY_PREFS);
    }
    entries.into_iter().map(|(k, v)| (k.as_str().to_owned(), v)).collect()
}

impl AppState {
    /// Applies runtime availability and the Privacy toggle (`prefs.privacy.ai_summaries`).
    pub fn set_ai_status(&mut self, availability: Availability, enabled: bool) {
        self.ai.availability = availability;
        self.ai.enabled = enabled;
        if self.ai.active() {
            self.maybe_start_briefing();
            self.request_ai_summary_for_selected();
        } else {
            self.inbox.briefing_ai_slot = None;
        }
    }

    /// The morning briefing card is A's (`inbox-09`, deterministic counts); where on-device AI is
    /// available it opens once the inbox has unread mail and I fills its paragraph slot.
    pub fn maybe_start_briefing(&mut self) {
        if self.sample || !self.ai.active() || self.inbox.briefing_dismissed {
            return;
        }
        if self.folder == Folder::AllInboxes && !self.items.is_empty() && self.unread > 0 {
            self.inbox.show_briefing = true;
            self.request_ai_briefing();
        }
    }

    fn briefing_showing(&self) -> bool {
        self.inbox.show_briefing && !self.inbox.briefing_dismissed
    }

    /// Toggles on-device AI from Settings -> Privacy (`prefs.privacy.ai_summaries`, synced, and
    /// the device `pref.ai_summaries`).
    pub fn toggle_ai_enabled(&mut self) {
        if !self.ai.availability.is_available() {
            return;
        }
        self.ai.enabled = !self.ai.enabled;
        self.prefs.privacy.ai_summaries = self.ai.enabled;
        if !self.sample {
            crate::worker::save_setting(crate::settings::setting_keys::PRIVACY, self.prefs.privacy.clone());
            crate::worker::set_pref(crate::account::keys::AI_SUMMARIES, if self.ai.enabled { "true" } else { "false" });
        }
        if self.ai.enabled {
            self.request_ai_summary_for_selected();
            if let BriefingState::Ready(b) = &self.ai.briefing {
                self.inbox.briefing_ai_slot = Some(b.summary.clone());
            } else {
                self.maybe_start_briefing();
            }
        } else {
            self.inbox.briefing_ai_slot = None;
        }
    }

    /// Toggles the reader's on-device summary card (`S` or toolbar icon).
    pub fn toggle_ai_summary(&mut self) -> bool {
        if !self.ai.active() {
            return false;
        }
        self.ai.summary_open = !self.ai.summary_open;
        if self.ai.summary_open {
            self.ai.summary_collapsed = false;
            self.request_ai_summary_for_selected();
        }
        true
    }

    /// Collapses or expands the summary card body when clicking its header strip, persisting the
    /// choice per thread on this device only.
    pub fn toggle_ai_summary_collapsed(&mut self) {
        if self.ai.active() {
            self.ai.summary_collapsed = !self.ai.summary_collapsed;
            if let Some(thread) = self.selected_item().map(|it| it.meta.thread.clone()) {
                let pref = if self.ai.summary_collapsed { SummaryThreadPref::Collapsed } else { SummaryThreadPref::Expanded };
                self.ai.summary_prefs.insert(thread, pref);
                if !self.sample {
                    crate::worker::save_ai_summary_prefs(encode_summary_prefs(&self.ai.summary_prefs));
                }
            }
        }
    }

    /// Sets `ai.summary_collapsed` for the newly opened thread:
    /// - honors an explicit user choice (`Collapsed` / `Expanded`) persisted per thread;
    /// - collapses to one line by default if the summary was already read (`Read`), if the thread
    ///   is short (< 4 messages), or if the open message is short;
    /// - expands on first open of a long thread with a substantive open message, then records
    ///   `Read` on this device so later opens collapse by default.
    pub fn apply_ai_summary_collapse_default(&mut self, item: &ListItem) {
        let gap_count = self.reader.collapse_gap.as_ref().map_or(0, |g| g.count);
        let total_messages = (self.body.earlier.len() + gap_count + 1).max(item.thread_count as usize);
        let thread = &item.meta.thread;
        match self.ai.summary_prefs.get(thread).copied() {
            Some(SummaryThreadPref::Collapsed) | Some(SummaryThreadPref::Read) => {
                self.ai.summary_collapsed = true;
            }
            Some(SummaryThreadPref::Expanded) => {
                self.ai.summary_collapsed = false;
            }
            None => {
                let open_short = is_open_message_short(&self.body, &item.meta);
                let expand = total_messages >= LONG_THREAD_MIN_MESSAGES && !open_short;
                self.ai.summary_collapsed = !expand;
                if expand && self.ai.active() && self.ai.summary_open {
                    self.ai.summary_prefs.insert(thread.clone(), SummaryThreadPref::Read);
                    if !self.sample {
                        crate::worker::save_ai_summary_prefs(encode_summary_prefs(&self.ai.summary_prefs));
                    }
                }
            }
        }
    }

    /// Shows or hides the morning briefing card from the command palette.
    pub fn toggle_briefing(&mut self) {
        if self.briefing_showing() {
            self.dismiss_briefing();
        } else {
            self.inbox.briefing_dismissed = false;
            self.inbox.show_briefing = true;
            if self.folder != Folder::AllInboxes {
                self.set_folder(Folder::AllInboxes);
            }
            self.request_ai_briefing();
        }
    }

    /// Opens a reply composer pre-filled with the selected quick-reply chip (`1`..`3`).
    pub fn open_quick_reply(&mut self, index: usize) -> bool {
        if !self.ai.active() || !self.ai.summary_open {
            return false;
        }
        let Some(item) = self.selected_item() else { return false };
        let Some(reply) = self.ai.ready_summary(&item.meta.id).and_then(|sum| sum.quick_replies.get(index)).cloned() else {
            return false;
        };
        self.open_answer(DraftKind::Reply);
        if let Some(c) = self.compose.as_mut() {
            insert_quick_reply_into(c, &reply);
        }
        true
    }

    /// Requests an on-device summary for the selected message when AI is active and not yet cached.
    pub fn request_ai_summary_for_selected(&mut self) {
        if self.sample || !self.ai.active() || !self.ai.summary_open {
            return;
        }
        let Some(item) = self.selected_item().cloned() else { return };
        if self.body.id.as_ref() != Some(&item.meta.id) || self.body.text.is_none() {
            return;
        }
        if self.ai.summaries.contains_key(&item.meta.id) {
            return;
        }
        let all_earlier = self.ordered_earlier_messages();
        let input = build_thread_input_with_earlier(&item, &self.body, &all_earlier);
        self.ai.summaries.insert(item.meta.id.clone(), ThreadSummaryState::Loading);
        crate::worker::summarize_thread(item.meta.id, input);
    }

    /// Requests an on-device morning briefing paragraph when AI is active and not yet generated.
    pub fn request_ai_briefing(&mut self) {
        if self.sample || !self.ai.active() || !self.briefing_showing() {
            return;
        }
        if !matches!(self.ai.briefing, BriefingState::Idle) {
            return;
        }
        let input = build_briefing_input(self);
        if input.threads.is_empty() {
            return;
        }
        self.ai.briefing = BriefingState::Loading;
        crate::worker::generate_briefing(input);
    }

    /// Stores the result of an on-device thread summary from the background worker.
    pub fn ai_summary_finished(&mut self, id: MessageId, result: pm_ai::Result<ThreadSummary>) {
        match result {
            Ok(summary) => {
                self.ai.summaries.insert(id, ThreadSummaryState::Ready(summary));
            }
            Err(_) => {
                self.ai.summaries.insert(id, ThreadSummaryState::Failed);
            }
        }
    }

    /// Stores the result of an on-device morning briefing from the background worker.
    pub fn ai_briefing_finished(&mut self, result: pm_ai::Result<BriefingSummary>) {
        self.ai.briefing = match result {
            Ok(summary) => BriefingState::Ready(summary),
            Err(_) => BriefingState::Failed,
        };
        // Into A's briefing card's paragraph slot; nothing shows when it failed.
        self.inbox.briefing_ai_slot = match &self.ai.briefing {
            BriefingState::Ready(b) if self.ai.active() => Some(b.summary.clone()),
            _ => None,
        };
    }
}

/// Sample scene for `reading-07` (on-device summary card + 3 quick-reply chips).
pub fn sample_reading_summary(s: &mut AppState) {
    crate::sample::inbox(s);
    s.ai.availability = Availability::Available;
    s.ai.enabled = true;
    s.ai.summary_open = true;
    s.ai.summary_collapsed = false;
    if let Some(first) = s.items.first_mut() {
        first.thread_count = 4;
        let id = first.meta.id.clone();
        // Match reading-07's 4-message thread (3 collapsed earlier messages + 1 open latest).
        let mut third = first.meta.clone();
        third.id = MessageId::new(format!("{}-earlier-2", first.meta.id));
        third.from = Some(pm_core::Address::new(Some("Mira Santos"), "mira@lakeside.example"));
        third.snippet = "Started the export at 8:10am, still waiting on the download bundle email.".into();
        third.date = crate::sample::now() - 86 * 60;
        third.flags.seen = true;
        s.body.earlier.push(third);
        s.ai.summaries.insert(
            id,
            ThreadSummaryState::Ready(ThreadSummary {
                bullets: vec![
                    "Q3 report export (412 exhibits) stalls after 60s in Chrome and Safari.".into(),
                    "You confirmed no hard size cap; large exports bundle asynchronously in background.".into(),
                    "Court filing is 2:00 PM today; Mira attached a screenshot of the stalled modal.".into(),
                ],
                quick_replies: vec![
                    "Restarted job, link in 5m".into(),
                    "Sending bundle manually now".into(),
                    "Checking worker logs now".into(),
                ],
            }),
        );
    }
}

/// Sample scene for `inbox-09` (A's morning briefing card with the on-device AI paragraph).
pub fn sample_morning_briefing(s: &mut AppState) {
    crate::sample_inbox::inbox_morning_briefing(s);
    s.ai.availability = Availability::Available;
    s.ai.enabled = true;
    s.ai.summary_open = false;
    s.ai.briefing = BriefingState::Ready(BriefingSummary {
        summary: "harbor-web failed its main build on a TypeScript error in app/page.tsx. Mira Santos needs a Q3 PDF export fix before her 2:00 PM filing, and Jordan Lee is waiting on portal access for two hires starting Monday.".into(),
    });
    if let BriefingState::Ready(b) = &s.ai.briefing {
        s.inbox.briefing_ai_slot = Some(b.summary.clone());
    }
}

/// Sample scene for Settings -> Privacy with the on-device AI toggle visible (supported Mac).
pub fn sample_settings_privacy_ai(s: &mut AppState) {
    crate::sample::settings(s, crate::settings::Section::Privacy);
    s.ai.availability = Availability::Available;
    s.ai.enabled = true;
}
