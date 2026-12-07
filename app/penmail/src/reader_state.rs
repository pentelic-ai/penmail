//! Package B reader state: thread expand/collapse, quote folding, attachments, Quick Look,
//! Reading Mode, SPF/DKIM/DMARC auth badges, ICS calendar invites, and remote image controls.
//!
//! Kept in its own module and attached to `AppState` as a single `pub reader: ReaderState` field
//! so merges across parallel packages stay minimal and clean.
#![allow(dead_code)]

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use pm_core::{Attachment, AuthResults, CalendarInvite, MessageId, MessageMeta, RsvpStatus};
use pm_render::BlockedImage;

/// Maximum number of parsed and sanitized message bodies kept hot in the reader LRU.
pub const PARSED_BODY_CACHE_CAP: usize = 20;
/// Maximum total attachment payload bytes kept in memory in the reader LRU (64 MiB).
pub const ATTACHMENT_CACHE_MAX_BYTES: usize = 64 * 1024 * 1024;

/// When landing on the open message of a multi-message thread, place its header this many points
/// below the top of `reader-scroll` so the single most recent earlier row (36 pt) peeks above it
/// as context while keeping the header well within the top 140 pt of the viewport.
pub const LAND_TOP_OFFSET: f32 = 44.0;
/// When jumping between messages with `n` / `p`, place the focused message's header this many
/// points below the top of `reader-scroll`.
pub const NAV_TOP_OFFSET: f32 = 12.0;
/// Maximum unread earlier messages kept visible outside the middle collapse gap.
pub const MAX_VISIBLE_UNREAD_EARLIER: usize = 3;

/// A tag pill shown above the thread subject (`Customer`, `Urgent`, `Receipts`, ...).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReaderTag {
    pub label: String,
    pub dot: bool,
}

/// A structured CI/CD failure alert (`inbox-09`): metadata strip, build-log excerpt, actions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeployAlert {
    /// (label, value, warn) cells across the metadata strip: Branch, Stage, Duration.
    pub meta: Vec<(String, String, bool)>,
    /// Build-log lines with their tone.
    pub log: Vec<(LogTone, String)>,
    /// Primary action label and URL ("Open build logs").
    pub logs_url: String,
    /// "2 of 2 deploy alerts today".
    pub count_note: String,
}

/// Colour role for one line of a [`DeployAlert`] build log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogTone {
    Muted,
    Ink,
    Emphasis,
    Danger,
    Icon,
    /// A source line with the `>` pointer in danger ink.
    Pointer,
}

/// A participant in the thread's header avatar stack (`reading-01`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Participant {
    pub initials: String,
    pub name: String,
}

/// A collapsed middle gap in a long thread (e.g. `"7 earlier messages collapsed · Alex, Sam +2"`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CollapseGap {
    pub count: usize,
    pub unread_count: usize,
    pub names: String,
    pub dates: String,
    /// Index into `body.earlier` right before which this gap row renders (default 1).
    pub insert_at: usize,
    pub messages: Vec<pm_core::MessageMeta>,
}

/// Partitioned earlier messages for a thread: visible rows plus an optional middle collapse gap.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PartitionedEarlier {
    pub visible: Vec<MessageMeta>,
    pub gap: Option<CollapseGap>,
}

/// Which row inside the open thread currently holds keyboard focus (`n` / `p` navigation).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ThreadNavTarget {
    Earlier(MessageId),
    CollapseGap,
    OpenMessage,
}

/// Deferred reader-scroll instruction drained in `poll` so the very first frame of a newly opened
/// thread lands at the target position instantaneously (with zero scroll animation from the top).
#[derive(Clone, Debug, PartialEq)]
pub enum ReaderScrollTarget {
    /// Land on the open message's header (`LAND_TOP_OFFSET` below viewport top).
    LandOnOpen { msg_id: MessageId },
    /// Scroll a specific keyed row inside the thread to `at` pt below viewport top.
    AnchorKey { key: String, at: f32 },
    /// Reset `reader-scroll` to `y = 0.0` (single-message email).
    Top,
}

/// Formats a compact sender summary for collapsed messages (`"You, Casey Morales"` or `"Alex, Sam +2"`).
pub fn format_gap_names(messages: &[MessageMeta], own_emails: &[String]) -> String {
    let own: HashSet<String> = own_emails.iter().map(|e| e.trim().to_ascii_lowercase()).collect();
    let mut seen: HashSet<String> = HashSet::new();
    let mut senders: Vec<(String, String)> = Vec::new();
    for m in messages {
        let Some(from) = &m.from else { continue };
        let email_lc = from.email.trim().to_ascii_lowercase();
        let (key, full, short) = if !email_lc.is_empty() && own.contains(&email_lc) {
            ("you".to_owned(), "You".to_owned(), "You".to_owned())
        } else {
            let disp = from.display().trim().to_owned();
            if disp.is_empty() {
                continue;
            }
            let short = from
                .name
                .as_deref()
                .and_then(|n| n.split_whitespace().next())
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| disp.split('@').next().unwrap_or(&disp).to_owned());
            let key = if email_lc.is_empty() { disp.to_ascii_lowercase() } else { email_lc };
            (key, disp, short)
        };
        if seen.insert(key) {
            senders.push((full, short));
        }
    }
    match senders.len() {
        0 => String::new(),
        1 => senders[0].0.clone(),
        2 => format!("{}, {}", senders[0].0, senders[1].0),
        n => format!("{}, {} +{}", senders[0].1, senders[1].1, n - 2),
    }
}

/// Formats a short date label matching the inbox list (`"9:41"`, `"Thu"`, `"Apr 10"`, `"2025-11-28"`).
pub fn short_date_label(ts: i64, now: i64, offset: time::UtcOffset) -> String {
    let (Ok(t), Ok(n)) = (time::OffsetDateTime::from_unix_timestamp(ts), time::OffsetDateTime::from_unix_timestamp(now)) else {
        return String::new();
    };
    let (t, n) = (t.to_offset(offset), n.to_offset(offset));
    if t.date() == n.date() {
        format!("{}:{:02}", t.hour(), t.minute())
    } else if (n.date() - t.date()).whole_days() < 7 && t <= n {
        t.weekday().to_string()[..3].to_owned()
    } else if t.year() == n.year() {
        format!("{} {}", &t.month().to_string()[..3], t.day())
    } else {
        format!("{}-{:02}-{:02}", t.year(), t.month() as u8, t.day())
    }
}

/// Formats the date range spanned by collapsed messages (e.g. `"Apr 10 - Thu"`, or `"Thu"` when same day).
pub fn format_gap_dates(messages: &[MessageMeta], now: i64, offset: time::UtcOffset) -> String {
    let (Some(first), Some(last)) = (messages.first(), messages.last()) else {
        return String::new();
    };
    let a = short_date_label(first.date, now, offset);
    let b = short_date_label(last.date, now, offset);
    if a.is_empty() {
        b
    } else if b.is_empty() || a == b {
        a
    } else {
        format!("{a} - {b}")
    }
}

/// Partitions a thread's earlier messages (oldest first) into visible collapsed rows and an
/// optional middle [`CollapseGap`]:
/// - With 3 or fewer earlier messages, every row stays visible (no gap).
/// - With more than 3 earlier messages, keeps the first earlier message and the single most recent
///   earlier message visible, plus up to 3 unread earlier messages in total outside the gap
///   (preferring the most recent unread ones). All remaining middle messages collapse into a single
///   gap row carrying count, unread count, deduplicated names, and date range.
pub fn partition_earlier_messages(
    all_earlier: Vec<MessageMeta>,
    own_emails: &[String],
    now: i64,
    offset: time::UtcOffset,
) -> PartitionedEarlier {
    let n = all_earlier.len();
    if n <= 3 {
        return PartitionedEarlier { visible: all_earlier, gap: None };
    }
    let mut kept = vec![false; n];
    kept[0] = true;
    kept[n - 1] = true;
    let mut unread_kept = usize::from(all_earlier[0].unread()) + usize::from(all_earlier[n - 1].unread());
    for idx in (1..n - 1).rev() {
        if unread_kept >= MAX_VISIBLE_UNREAD_EARLIER {
            break;
        }
        if all_earlier[idx].unread() {
            kept[idx] = true;
            unread_kept += 1;
        }
    }
    let Some(first_collapsed) = kept.iter().position(|&k| !k) else {
        return PartitionedEarlier { visible: all_earlier, gap: None };
    };
    let mut visible = Vec::with_capacity(n);
    let mut collapsed = Vec::with_capacity(n);
    for (idx, msg) in all_earlier.into_iter().enumerate() {
        if kept[idx] {
            visible.push(msg);
        } else {
            collapsed.push(msg);
        }
    }
    let unread_count = collapsed.iter().filter(|m| m.unread()).count();
    let names = format_gap_names(&collapsed, own_emails);
    let dates = format_gap_dates(&collapsed, now, offset);
    PartitionedEarlier {
        visible,
        gap: Some(CollapseGap { count: collapsed.len(), unread_count, names, dates, insert_at: first_collapsed, messages: collapsed }),
    }
}

/// One inline image preview tile with optional schematic preview in sample/headless mode (`reading-01`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InlineImagePreview {
    pub att_id: String,
    pub filename: String,
    pub size_label: String,
    pub schematic: InlineSchematic,
}

/// Visual thumbnail style for sample inline image cards when no real decoded bitmap is present.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InlineSchematic {
    RoleMatrix,
    IntakeWorkspace,
    SeatUsage,
    Generic,
}

/// Link preview card shown at the bottom of a message (`reading-01`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkCard {
    pub title: String,
    pub url_display: String,
    pub url: String,
}

/// A collapsed forwarded message excerpt card (`reading-04`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForwardedExcerpt {
    pub sender: String,
    pub when: String,
    pub arrived_at: String,
    pub preview: String,
    pub full_body: String,
}

/// Structured preview of an HTML email canvas for headless snapshots (`reading-06`), where native
/// `WKWebView` cannot be captured directly.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HtmlCanvasPreview {
    pub brand: String,
    pub ref_id: String,
    pub blocked_banner_name: Option<String>,
    pub blocked_banner_dims: Option<String>,
    pub eyebrow: String,
    pub amount: String,
    pub status_pill: String,
    pub intro: String,
    pub ledger: Vec<(String, String, bool)>,
    pub cta_label: String,
    pub cta_url: String,
    pub trace_id: String,
    pub footer_left: String,
    pub footer_right: String,
}

/// A structured section inside Reading Mode (`reading-05`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReadingSection {
    Paragraph(String),
    Heading { number: Option<String>, title: String },
    Blockquote { quote: String, attribution: Option<String> },
}

/// Full-window Reading Mode state (`reading-05`, toggled with `⌘⇧R`).
#[derive(Clone, Debug, PartialEq)]
pub struct ReadingMode {
    pub font_size: f32,
    pub scroll_pct: f32,
    pub section_index: usize,
    pub eyebrow: String,
    pub short_title: String,
    pub read_minutes: u32,
    pub sections: Vec<ReadingSection>,
}

impl ReadingMode {
    pub const MIN_FONT: f32 = 15.0;
    pub const DEFAULT_FONT: f32 = 19.0;
    pub const MAX_FONT: f32 = 26.0;

    pub fn from_message(subject: &str, sender: &str, body: &str) -> Self {
        let sections = parse_reading_sections(body);
        let total_headings = sections.iter().filter(|s| matches!(s, ReadingSection::Heading { .. })).count().max(1);
        let read_minutes = estimate_read_minutes(body);
        Self {
            font_size: Self::DEFAULT_FONT,
            scroll_pct: 0.0,
            section_index: 1.min(total_headings),
            eyebrow: sender.to_owned(),
            short_title: subject.to_owned(),
            read_minutes,
            sections,
        }
    }

    pub fn decrease_font(&mut self) {
        self.font_size = (self.font_size - 1.0).max(Self::MIN_FONT);
    }

    pub fn increase_font(&mut self) {
        self.font_size = (self.font_size + 1.0).min(Self::MAX_FONT);
    }

    pub fn section_count(&self) -> usize {
        self.sections.iter().filter(|s| matches!(s, ReadingSection::Heading { .. })).count().max(1)
    }

    pub fn scroll_step(&mut self, delta: f32) {
        self.scroll_pct = (self.scroll_pct + delta).clamp(0.0, 1.0);
        let total = self.section_count();
        self.section_index = (((self.scroll_pct * total as f32).floor() as usize) + 1).min(total).max(1);
    }

    pub fn minutes_left(&self) -> u32 {
        let rem = ((self.read_minutes as f32) * (1.0 - self.scroll_pct)).round() as u32;
        rem.max(usize::from(self.scroll_pct < 0.99) as u32)
    }
}

/// One page preview inside the Quick Look overlay (`reading-09`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuickLookPage {
    pub doc_eyebrow: String,
    pub doc_code: String,
    pub title: String,
    pub subtitle: String,
    pub terms: Vec<(String, String)>,
    pub clauses: Vec<QuickLookClause>,
    pub footer_left: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuickLookClause {
    pub heading: String,
    pub body: String,
    pub redline_label: Option<String>,
    pub redline_initials: Option<String>,
}

/// Quick Look overlay state (`reading-09`, opened by clicking an attachment or pressing `Space`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuickLook {
    pub index: usize,
    pub page: usize,
    pub zoom: u16,
    pub total_pages: usize,
    pub pages: Vec<QuickLookPage>,
}

impl QuickLook {
    pub fn open(index: usize, total_pages: usize, pages: Vec<QuickLookPage>) -> Self {
        Self { index, page: 0, zoom: 100, total_pages: total_pages.max(1), pages }
    }

    pub fn next_file(&mut self, len: usize) {
        if len > 0 {
            self.index = (self.index + 1) % len;
            self.page = 0;
        }
    }

    pub fn prev_file(&mut self, len: usize) {
        if len > 0 {
            self.index = if self.index == 0 { len - 1 } else { self.index - 1 };
            self.page = 0;
        }
    }

    pub fn zoom_in(&mut self) {
        self.zoom = (self.zoom + 25).min(200);
    }

    pub fn zoom_out(&mut self) {
        self.zoom = self.zoom.saturating_sub(25).max(50);
    }
}

/// Placeholder slot for Package I (`reading-07` on-device AI summary card).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SummarySlot {
    pub message_count: usize,
    pub bullets: Vec<String>,
    pub collapsed: bool,
}

/// One parsed, sanitized reader body and its derived metadata cached in [`ParsedBodyCache`].
///
/// Stores attachment metadata only (never file payload bytes; those live in [`AttachmentByteCache`]).
#[derive(Clone, Debug)]
pub struct CachedParsedBody {
    pub id: MessageId,
    pub allow_remote: bool,
    pub thread_count: u32,
    pub merged_cross_account: bool,
    pub body: crate::state::Body,
    pub collapse_gap: Option<CollapseGap>,
    pub merged_timeline: Vec<pm_store::ThreadMessage>,
    pub attachments: Vec<Attachment>,
    pub auth: Option<AuthResults>,
    pub invite: Option<CalendarInvite>,
    pub blocked_trackers: usize,
    pub blocked_image_info: Vec<BlockedImage>,
    pub bounce: Option<crate::system::BounceCard>,
    pub unsubscribe: Option<crate::unsubscribe::UnsubscribeInfo>,
}

/// Bounded LRU cache of the last [`PARSED_BODY_CACHE_CAP`] (20) parsed and sanitized bodies.
#[derive(Clone, Debug)]
pub struct ParsedBodyCache {
    entries: VecDeque<CachedParsedBody>,
    capacity: usize,
}

impl Default for ParsedBodyCache {
    fn default() -> Self {
        Self::with_capacity(PARSED_BODY_CACHE_CAP)
    }
}

impl ParsedBodyCache {
    pub fn with_capacity(capacity: usize) -> Self {
        Self { entries: VecDeque::with_capacity(capacity), capacity }
    }

    /// Returns a matching cached body (promoting it to most-recently-used) when remote-image
    /// policy, thread size, and merged-timeline mode all match.
    pub fn get(&mut self, id: &MessageId, allow_remote: bool, thread_count: u32, merged_cross_account: bool) -> Option<CachedParsedBody> {
        let pos = self.entries.iter().position(|e| {
            &e.id == id
                && e.allow_remote == allow_remote
                && e.thread_count == thread_count
                && e.merged_cross_account == merged_cross_account
        })?;
        let entry = self.entries.remove(pos)?;
        let out = entry.clone();
        self.entries.push_front(entry);
        Some(out)
    }

    /// Returns cached plain text for `id` without changing recency (used when expanding earlier rows).
    pub fn peek_text(&self, id: &MessageId) -> Option<&str> {
        self.entries.iter().find(|e| &e.id == id).and_then(|e| e.body.text.as_deref())
    }

    /// Inserts or replaces `entry` as most-recently-used, evicting the oldest entry past `capacity`.
    pub fn insert(&mut self, entry: CachedParsedBody) {
        if self.capacity == 0 {
            return;
        }
        if let Some(pos) = self.entries.iter().position(|e| e.id == entry.id) {
            self.entries.remove(pos);
        }
        self.entries.push_front(entry);
        while self.entries.len() > self.capacity {
            self.entries.pop_back();
        }
    }

    pub fn remove(&mut self, id: &MessageId) {
        if let Some(pos) = self.entries.iter().position(|e| &e.id == id) {
            self.entries.remove(pos);
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn contains(&self, id: &MessageId) -> bool {
        self.entries.iter().any(|e| &e.id == id)
    }
}

type AttachmentKey = (MessageId, String);
type AttachmentEntry = (Arc<[u8]>, u64);

/// Byte-bounded LRU cache for decrypted attachment payloads (`Arc<[u8]>` so reads never copy
/// multi-megabyte buffers). Capped at [`ATTACHMENT_CACHE_MAX_BYTES`] (64 MiB).
#[derive(Clone, Debug)]
pub struct AttachmentByteCache {
    map: HashMap<AttachmentKey, AttachmentEntry>,
    order: BTreeMap<u64, AttachmentKey>,
    total_bytes: usize,
    max_bytes: usize,
    tick: u64,
}

impl Default for AttachmentByteCache {
    fn default() -> Self {
        Self::with_max_bytes(ATTACHMENT_CACHE_MAX_BYTES)
    }
}

impl AttachmentByteCache {
    pub fn with_max_bytes(max_bytes: usize) -> Self {
        Self { map: HashMap::new(), order: BTreeMap::new(), total_bytes: 0, max_bytes, tick: 0 }
    }

    fn next_tick(&mut self) -> u64 {
        self.tick = self.tick.saturating_add(1);
        self.tick
    }

    /// Looks up `key`, promoting it to most-recently-used on hit.
    pub fn get(&mut self, key: &(MessageId, String)) -> Option<Arc<[u8]>> {
        let old_seq = self.map.get(key)?.1;
        self.order.remove(&old_seq);
        let seq = self.next_tick();
        let entry = self.map.get_mut(key)?;
        entry.1 = seq;
        self.order.insert(seq, key.clone());
        Some(Arc::clone(&entry.0))
    }

    /// Read-only lookup without mutating recency (used by `&self` drag-out callbacks).
    pub fn peek(&self, key: &(MessageId, String)) -> Option<Arc<[u8]>> {
        self.map.get(key).map(|(b, _)| Arc::clone(b))
    }

    pub fn contains_key(&self, key: &(MessageId, String)) -> bool {
        self.map.contains_key(key)
    }

    /// Promotes `key` to most-recently-used if present.
    pub fn touch(&mut self, key: &(MessageId, String)) -> bool {
        self.get(key).is_some()
    }

    /// Inserts `bytes` under `key`, evicting least-recently-used entries until total bytes stay
    /// within `max_bytes`. Returns `false` if `bytes` alone exceeds `max_bytes` (leaving existing
    /// entries intact).
    pub fn insert(&mut self, key: (MessageId, String), bytes: Arc<[u8]>) -> bool {
        let len = bytes.len();
        if let Some((prev, old_seq)) = self.map.remove(&key) {
            self.order.remove(&old_seq);
            self.total_bytes = self.total_bytes.saturating_sub(prev.len());
        }
        if len > self.max_bytes {
            return false;
        }
        while self.total_bytes.saturating_add(len) > self.max_bytes {
            let Some((_, oldest_key)) = self.order.pop_first() else {
                break;
            };
            if let Some((evicted, _)) = self.map.remove(&oldest_key) {
                self.total_bytes = self.total_bytes.saturating_sub(evicted.len());
            }
        }
        let seq = self.next_tick();
        self.total_bytes = self.total_bytes.saturating_add(len);
        self.order.insert(seq, key.clone());
        self.map.insert(key, (bytes, seq));
        true
    }

    pub fn total_bytes(&self) -> usize {
        self.total_bytes
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    pub fn clear(&mut self) {
        self.map.clear();
        self.order.clear();
        self.total_bytes = 0;
    }
}

/// Signature `(id, allow_remote, thread_count, merged_cross_account)` for an active or in-flight
/// reader body load.
pub type BodyLoadSig = (MessageId, bool, u32, bool);

/// All Package B reading-pane state for the selected message and active reader overlays.
#[derive(Clone, Debug, Default)]
pub struct ReaderState {
    pub attachments: Vec<Attachment>,
    /// Extra card metadata text per attachment id (e.g. `"PDF · 1.4 MB · 4 pages"`).
    pub attachment_meta_overrides: HashMap<String, String>,
    pub auth: Option<AuthResults>,
    pub invite: Option<CalendarInvite>,
    pub blocked_trackers: usize,
    pub blocked_image_info: Vec<BlockedImage>,
    pub tags: Vec<ReaderTag>,
    pub participants: Vec<Participant>,
    pub collapse_gap: Option<CollapseGap>,
    pub inline_previews: Vec<InlineImagePreview>,
    pub link_card: Option<LinkCard>,
    pub forwarded_excerpt: Option<ForwardedExcerpt>,
    pub html_preview: Option<HtmlCanvasPreview>,
    pub route_accent_hue: Option<u8>,
    pub route_provider_override: Option<String>,
    pub toolbar_label_override: Option<String>,
    pub reply_bar_prompt: Option<String>,
    pub deploy_meta: Option<(String, String, String)>,
    pub deploy_alert: Option<DeployAlert>,

    // Interactive state:
    pub expanded_earlier: HashSet<MessageId>,
    pub expanded_bodies: HashMap<MessageId, String>,
    pub collapse_gap_expanded: bool,
    pub expanded_quotes: HashSet<MessageId>,
    pub forwarded_expanded: bool,
    pub reading_mode: Option<ReadingMode>,
    pub quick_look: Option<QuickLook>,
    pub remote_images_loaded: HashSet<MessageId>,
    pub remote_image_allowlist: HashSet<String>,
    pub rsvp_overrides: HashMap<String, RsvpStatus>,
    pub overflow_open: bool,
    /// Temp files materialized lazily on Quick Look, Preview, Share, or Finder drag-out only.
    pub cached_att_paths: HashMap<(MessageId, String), PathBuf>,
    /// Attachment payload bytes bounded by an LRU capped at 64 MiB.
    pub cached_att_bytes: AttachmentByteCache,
    /// Last 20 parsed and sanitized bodies (LRU).
    pub body_cache: ParsedBodyCache,
    /// Monotonic selection counter for off-thread reader body loads.
    pub load_seq: u64,
    /// Signature of the message currently being loaded/parsed off-thread, if any.
    pub loading_sig: Option<BodyLoadSig>,
    /// Signature `(id, allow_remote, thread_count, merged_cross_account)` of the currently displayed body.
    pub loaded_sig: Option<BodyLoadSig>,
    pub loading_attachments: HashSet<String>,
    /// Tracks whether the currently loaded WKWebView document had remote images allowed.
    pub shown_allow_remote: bool,
    /// Measured natural content height (pt) of the live HTML email loaded in WKWebView.
    pub html_content_height: Option<f32>,

    /// Hook for Package I (`reading-07` on-device summary card).
    pub summary_slot: Option<SummarySlot>,

    // Package R: thread keyboard navigation and instant scroll landing on open.
    pub focused_thread_item: Option<ThreadNavTarget>,
    pub pending_scroll: Option<ReaderScrollTarget>,
    /// Re-anchor to the open message when WebKit reports the real HTML body height (unless user scrolled).
    pub reanchor_on_html_height: bool,
    /// Marked true by `reader-scroll`'s `on_scroll_offset` on direct/momentum user scroll since open.
    pub user_scrolled: Arc<AtomicBool>,
    /// Cached List-Unsubscribe header info parsed off-thread for the currently loaded message.
    pub cached_unsubscribe: Option<(MessageId, crate::unsubscribe::UnsubscribeInfo)>,
    /// Attachment action waiting on an off-thread local decode or network fetch to complete.
    pub pending_att_action: Option<PendingAttachmentAction>,
}

/// Action to resume automatically once an attachment finishes loading off-thread into the 64 MiB LRU.
#[derive(Clone, Debug)]
pub enum PendingAttachmentAction {
    Preview { msg_id: MessageId, att_id: String, idx: usize },
    QuickLook { msg_id: MessageId, att_id: String, idx: usize },
    Save { msg_id: MessageId, att_id: String, idx: usize },
    Share { msg_id: MessageId, att_id: String, idx: usize, anchor: String },
}

impl ReaderState {
    /// Resets per-message derived view state when switching messages (keeps allowlist and RSVP overrides).
    pub fn reset_for_message(&mut self) {
        self.attachments.clear();
        self.attachment_meta_overrides.clear();
        self.auth = None;
        self.invite = None;
        self.blocked_trackers = 0;
        self.blocked_image_info.clear();
        self.tags.clear();
        self.participants.clear();
        self.collapse_gap = None;
        self.inline_previews.clear();
        self.link_card = None;
        self.forwarded_excerpt = None;
        self.html_preview = None;
        self.route_accent_hue = None;
        self.route_provider_override = None;
        self.toolbar_label_override = None;
        self.reply_bar_prompt = None;
        self.deploy_meta = None;
        self.deploy_alert = None;
        self.expanded_earlier.clear();
        self.expanded_bodies.clear();
        self.collapse_gap_expanded = false;
        self.expanded_quotes.clear();
        self.forwarded_expanded = false;
        self.quick_look = None;
        self.overflow_open = false;
        self.loaded_sig = None;
        self.loading_attachments.clear();
        self.shown_allow_remote = false;
        self.html_content_height = None;
        self.summary_slot = None;
        self.focused_thread_item = None;
        self.pending_scroll = None;
        self.reanchor_on_html_height = false;
        self.user_scrolled = Arc::new(AtomicBool::new(false));
        self.cached_unsubscribe = None;
        self.pending_att_action = None;
    }

    pub fn remote_images_allowed_for(&self, msg_id: &MessageId, from_email: &str) -> bool {
        if self.remote_images_loaded.contains(msg_id) {
            return true;
        }
        let addr = from_email.trim().to_ascii_lowercase();
        let domain = addr.rsplit_once('@').map(|(_, d)| d).unwrap_or("");
        self.remote_image_allowlist.contains(&addr) || (!domain.is_empty() && self.remote_image_allowlist.contains(domain))
    }

    pub fn effective_rsvp(&self, inv: &CalendarInvite) -> RsvpStatus {
        self.rsvp_overrides.get(&inv.uid).copied().unwrap_or(inv.status)
    }

    /// Non-inline file attachments shown in the attachment tile strip or grid.
    pub fn file_attachments(&self) -> Vec<&Attachment> {
        self.attachments.iter().filter(|a| !a.inline && !a.is_calendar()).collect()
    }

    pub fn total_attachment_size(&self) -> u64 {
        self.file_attachments().iter().map(|a| a.size).sum()
    }
}

/// Minimum height (pt) for a measured live HTML reader slot.
pub const HTML_SLOT_MIN_H: f32 = 160.0;
/// Maximum height (pt) for a live HTML reader slot, keeping CoreAnimation layers safely below
/// the 16384 px (8192 pt @ 2x) Retina limit while letting normal emails render at full height.
pub const HTML_SLOT_MAX_H: f32 = 6000.0;

/// Intersects two `[x, y, w, h]` rects, returning `[0.0; 4]` when empty or non-finite.
pub fn intersect_rect(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    if !a.iter().all(|v| v.is_finite()) || !b.iter().all(|v| v.is_finite()) {
        return [0.0; 4];
    }
    let x0 = a[0].max(b[0]);
    let y0 = a[1].max(b[1]);
    let x1 = (a[0] + a[2]).min(b[0] + b[2]);
    let y1 = (a[1] + a[3]).min(b[1] + b[3]);
    let w = x1 - x0;
    let h = y1 - y0;
    if w < 1.0 || h < 1.0 { [0.0; 4] } else { [x0, y0, w, h] }
}

/// Computes the visible clip rect `[x, y, w, h]` for the native HTML reader webview from the
/// last presented Rune frame. Starts from `"reader-scroll"`'s drawn viewport rect, intersects
/// with `"reader"`, and defensively excludes the toolbar, offline banner, sidebar, message list,
/// AI quick-reply bar, docked reply/compose stack, status bar, minimized draft pills, and any
/// visible floating toasts or drag-copy progress pills.
pub fn compute_reader_clip<F>(mut presented: F) -> [f32; 4]
where
    F: FnMut(&str) -> Option<([f32; 4], f32)>,
{
    let Some((scroll, op)) = presented("reader-scroll") else {
        return [0.0; 4];
    };
    if op <= 0.01 || !scroll.iter().all(|v| v.is_finite()) || scroll[2] < 1.0 || scroll[3] < 1.0 {
        return [0.0; 4];
    }
    let mut x0 = scroll[0];
    let mut y0 = scroll[1];
    let mut x1 = scroll[0] + scroll[2];
    let mut y1 = scroll[1] + scroll[3];

    if let Some((reader, rop)) = presented("reader")
        && rop > 0.01
        && reader.iter().all(|v| v.is_finite())
        && reader[2] >= 1.0
        && reader[3] >= 1.0
    {
        x0 = x0.max(reader[0]);
        y0 = y0.max(reader[1]);
        x1 = x1.min(reader[0] + reader[2]);
        y1 = y1.min(reader[1] + reader[3]);
    }

    // Never cover top window chrome (toolbar, offline banner).
    for top_key in ["toolbar", "offline-banner"] {
        if let Some((r, rop)) = presented(top_key)
            && rop > 0.01
            && r.iter().all(|v| v.is_finite())
            && r[2] >= 1.0
            && r[3] >= 1.0
            && r[0] + r[2] > x0 + 0.5
            && r[0] < x1 - 0.5
        {
            y0 = y0.max(r[1] + r[3]);
        }
    }

    // Never cover left panes (sidebar, message list).
    for left_key in ["sidebar", "list"] {
        if let Some((r, rop)) = presented(left_key)
            && rop > 0.01
            && r.iter().all(|v| v.is_finite())
            && r[2] >= 1.0
            && r[3] >= 1.0
            && r[1] + r[3] > y0 + 0.5
            && r[1] < y1 - 0.5
        {
            x0 = x0.max(r[0] + r[2]);
        }
    }

    // Never cover bottom docked bars, status bar, minimized draft pills, or floating bottom toasts.
    for bottom_key in [
        "ai-quick-replies",
        "reader-docked-stack",
        "reader-docked-row",
        "reader-docked-slot",
        "inline-slot-expanded",
        "inline-slot-resting",
        "inline-sending",
        "status",
        "compose-drafts-dock",
        "triage-toast-layer",
        "bulk-progress-layer",
        "bulk-progress",
        "copy-progress-layer",
        "copy-progress",
        "undo-toast",
        "sent-toast",
        "failed-toast",
        "offline-toast-wrap",
        "offline-toast",
    ] {
        if let Some((r, rop)) = presented(bottom_key)
            && rop > 0.01
            && r.iter().all(|v| v.is_finite())
            && r[2] >= 1.0
            && r[3] >= 1.0
            && r[0] + r[2] > x0 + 0.5
            && r[0] < x1 - 0.5
        {
            y1 = y1.min(r[1]);
        }
    }

    let w = x1 - x0;
    let h = y1 - y0;
    if w < 1.0 || h < 1.0 { [0.0; 4] } else { [x0, y0, w, h] }
}

/// Whether the native HTML reader webview should be visible for the current app state.
///
/// Modal sheets, palettes, menus, full-screen modes, and floating inline-composer popovers hide
/// the webview; docked bottom bars (quick replies, resting/expanded inline composer, status bar)
/// and bottom toasts/pills stay above it via [`compute_reader_clip`].
pub fn reader_webview_should_show(s: &crate::state::AppState) -> bool {
    let compose_blocks_reader = s.compose.as_ref().is_some_and(|c| {
        if c.surface == crate::compose::ComposeSurface::Inline {
            c.from_open || c.later_open || c.sig_open || c.templates.open || c.autocomplete.is_some()
        } else {
            !c.window_detached
        }
    });
    s.phase == crate::state::Phase::Inbox
        && s.settings.is_none()
        && s.sys.board.is_none()
        && !crate::onboarding::covers_reader(s)
        && s.sheet.is_none()
        && !compose_blocks_reader
        && s.limit.is_none()
        && !s.confirm_sign_out
        && !s.vault.needs_screen()
        && s.approval.is_none()
        && s.reader.reading_mode.is_none()
        && s.reader.quick_look.is_none()
        && !s.reader.overflow_open
        && s.sys.reauth.is_none()
        && s.sys.cert_inspect.is_none()
        && s.triage.is_none()
        && !s.search_ui.open
        && s.account_hud.is_none()
        && s.palette.is_none()
        && !s.shortcuts
        && s.macos.context_menu.is_none()
        && s.macos.drag.row.is_none()
        && !s.macos.menubar.preview
        && !s.has_bulk_selection()
        && s.reader.html_preview.is_none()
        && s.body.html.is_some()
}

/// Slash-free Rune element key for an earlier message row (IMAP `MessageId`s contain `/`,
/// which Rune's key-path selectors treat as a hierarchy separator).
pub fn earlier_row_key(id: &MessageId) -> String {
    format!("earlier-{}", id.as_str().replace('/', "-"))
}

/// Slash-free Rune element key for the open message's article container.
pub fn article_key(id: &MessageId) -> String {
    format!("reader-article-{}", id.as_str().replace('/', "-"))
}

/// Drains any pending reader scroll landing/anchor request into `tx` on the same commit.
pub fn poll_reader_scroll(s: &mut crate::state::AppState, tx: &mut rune::Tx) -> bool {
    let Some(req) = s.reader.pending_scroll.take() else {
        return false;
    };
    match req {
        ReaderScrollTarget::LandOnOpen { .. } => {
            tx.scroll_key_to("reader-open-head", LAND_TOP_OFFSET);
        }
        ReaderScrollTarget::AnchorKey { key, at } => {
            tx.scroll_key_to(key, at);
        }
        ReaderScrollTarget::Top => {
            tx.scroll_to_y("reader-scroll", 0.0);
        }
    }
    false
}

/// Extracts the sender's domain (e.g. `"stripe.com"` from `"notifications@stripe.com"`).
pub fn sender_domain(email: &str) -> Option<String> {
    let (_, domain) = email.trim().rsplit_once('@')?;
    let domain = domain.trim().to_ascii_lowercase();
    (!domain.is_empty()).then_some(domain)
}

/// Sanitizes an already-parsed [`pm_sync::parse::Body`] + inline CID images into
/// [`crate::state::Body`] plus tracker/blocked-image telemetry.
pub fn render_parsed_body_for_reader(
    id: &MessageId,
    parsed: &pm_sync::parse::Body,
    allow_remote: bool,
    inline_images: &[(Attachment, Vec<u8>)],
) -> (crate::state::Body, usize, Vec<BlockedImage>) {
    let (html, blocked_images, blocked_trackers, blocked_info) = match &parsed.html {
        Some(h) => {
            let resolved = pm_sync::parse::resolve_cid_images(h, inline_images);
            let opts = if allow_remote { pm_render::Options::allow_remote() } else { pm_render::Options::default() };
            let s = pm_render::sanitize(&resolved, opts);
            // The fragment: the reader wraps it per theme (and remote-image policy) when it loads.
            let blocked = s.blocked_content_images();
            (Some(s.html), blocked, s.blocked_trackers, s.blocked_image_info)
        }
        None => (None, 0, 0, Vec::new()),
    };
    let body = crate::state::Body { id: Some(id.clone()), html, text: Some(parsed.text.clone()), blocked_images, earlier: Vec::new() };
    (body, blocked_trackers, blocked_info)
}

/// Renders a raw message source into [`crate::state::Body`] plus tracker/blocked-image telemetry.
pub fn render_body_for_reader(
    id: &MessageId,
    raw: &[u8],
    allow_remote: bool,
    mime_parts: &[(Attachment, Vec<u8>)],
) -> (crate::state::Body, usize, Vec<BlockedImage>) {
    let parsed = pm_sync::parse::body(raw);
    render_parsed_body_for_reader(id, &parsed, allow_remote, mime_parts)
}

/// Builds a [`CachedParsedBody`] from a single already-parsed [`pm_sync::parse::FullMessage`].
///
/// Runs HTML sanitization, inline CID resolution, earlier-message partitioning, and bounce
/// detection without touching file attachment payloads or writing any temp files.
#[allow(clippy::too_many_arguments)]
pub fn prepare_parsed_body_from_full(
    item: &pm_store::ListItem,
    raw: &[u8],
    full: pm_sync::parse::FullMessage,
    allow_remote: bool,
    merged_cross_account: bool,
    mut store_attachments: Vec<Attachment>,
    mut store_auth: Option<String>,
    raw_earlier: Vec<MessageMeta>,
    merged_timeline: Vec<pm_store::ThreadMessage>,
    own_emails: &[String],
    now_ts: i64,
    offset: time::UtcOffset,
    known_contacts: impl FnOnce() -> Vec<String>,
) -> CachedParsedBody {
    let partitioned = partition_earlier_messages(raw_earlier, own_emails, now_ts, offset);
    if store_attachments.is_empty() && !full.attachments.is_empty() {
        store_attachments = full.attachments.clone();
    }
    if store_auth.is_none() {
        store_auth = full.headers.auth_results.clone();
    }
    let auth = store_auth.as_deref().map(AuthResults::parse).filter(|a| !a.is_empty());
    let (mut body, blocked_trackers, blocked_image_info) =
        render_parsed_body_for_reader(&item.meta.id, &full.body, allow_remote, &full.inline_images);
    body.earlier = partitioned.visible;

    let bounce = pm_sync::dsn::parse_bounce_from_full(raw, &full).map(|report| {
        let known = known_contacts();
        let suggested = pm_sync::dsn::suggest_contact(&report.recipient, &known);
        let subj = report.original_subject.as_deref().unwrap_or("Original message");
        let via = report.original_from.as_deref().unwrap_or("");
        let thread_meta = if via.is_empty() { subj.to_owned() } else { format!("{subj} · via {via}") };
        crate::system::BounceCard { message_id: item.meta.id.clone(), report, suggested, thread_meta, show_raw: false }
    });

    let unsubscribe = Some(crate::unsubscribe::parse_headers(raw));

    CachedParsedBody {
        id: item.meta.id.clone(),
        allow_remote,
        thread_count: item.thread_count,
        merged_cross_account,
        body,
        collapse_gap: partitioned.gap,
        merged_timeline,
        attachments: store_attachments,
        auth,
        invite: full.invite,
        blocked_trackers,
        blocked_image_info,
        bounce,
        unsubscribe,
    }
}

/// Parses `raw` once with [`pm_sync::parse::parse_for_reader`] and builds a [`CachedParsedBody`].
#[allow(clippy::too_many_arguments)]
pub fn prepare_parsed_body(
    item: &pm_store::ListItem,
    raw: &[u8],
    allow_remote: bool,
    merged_cross_account: bool,
    store_attachments: Vec<Attachment>,
    store_auth: Option<String>,
    raw_earlier: Vec<MessageMeta>,
    merged_timeline: Vec<pm_store::ThreadMessage>,
    own_emails: &[String],
    now_ts: i64,
    offset: time::UtcOffset,
    known_contacts: impl FnOnce() -> Vec<String>,
) -> CachedParsedBody {
    let full = pm_sync::parse::parse_for_reader(&item.meta.id, raw);
    prepare_parsed_body_from_full(
        item,
        raw,
        full,
        allow_remote,
        merged_cross_account,
        store_attachments,
        store_auth,
        raw_earlier,
        merged_timeline,
        own_emails,
        now_ts,
        offset,
        known_contacts,
    )
}

/// Checks whether `from_email` (exact address or its domain) matches `allowlist`.
pub fn allowlist_allows(allowlist: &HashSet<String>, from_email: &str) -> bool {
    let addr = from_email.trim().to_ascii_lowercase();
    let domain = addr.rsplit_once('@').map(|(_, d)| d).unwrap_or("");
    allowlist.contains(&addr) || (!domain.is_empty() && allowlist.contains(domain))
}

/// Loads one attachment's raw decoded bytes from the local store: checks `attachments.cache_path`
/// first, then falls back to decoding just that part from the cached raw `.eml.pmv` body.
pub fn load_attachment_bytes_from_store(store: &pm_store::Store, msg_id: &MessageId, att: &Attachment) -> Option<Vec<u8>> {
    if let Ok(Some(bytes)) = store.attachment_bytes(msg_id, &att.id) {
        return Some(bytes);
    }
    let raw = store.body(msg_id).ok().flatten()?;
    pm_sync::parse::attachment_bytes(msg_id, &raw, att)
}

impl crate::state::AppState {
    fn own_emails_for_reader(&self, item: &pm_store::ListItem) -> Vec<String> {
        self.accounts
            .iter()
            .flat_map(|a| std::iter::once(a.email.clone()).chain(a.aliases.iter().cloned()))
            .chain(std::iter::once(item.account_email.clone()))
            .collect()
    }

    fn reader_offset(&self) -> time::UtcOffset {
        if self.clock_now.is_some() || self.sample { time::UtcOffset::UTC } else { crate::snooze::local_offset() }
    }

    /// Applies an already-parsed [`CachedParsedBody`] onto the active reading pane on the main
    /// thread without touching SQLite, disk I/O, MIME parsing, or attachment temp files.
    pub(crate) fn apply_cached_parsed_body(&mut self, item: &pm_store::ListItem, prepared: CachedParsedBody) {
        self.apply_cached_parsed_body_with_sys(item, prepared, true);
    }

    fn apply_cached_parsed_body_with_sys(&mut self, item: &pm_store::ListItem, prepared: CachedParsedBody, update_system_state: bool) {
        self.reader.reset_for_message();
        self.reader.loading_sig = None;
        self.reader.loaded_sig = Some((prepared.id.clone(), prepared.allow_remote, prepared.thread_count, prepared.merged_cross_account));
        self.reader.collapse_gap = prepared.collapse_gap;
        self.reader.attachments = prepared.attachments;
        self.reader.auth = prepared.auth;
        self.reader.invite = prepared.invite;
        self.reader.blocked_trackers = prepared.blocked_trackers;
        self.reader.blocked_image_info = prepared.blocked_image_info;
        self.reader.cached_unsubscribe = prepared.unsubscribe.map(|u| (prepared.id.clone(), u));
        self.body = prepared.body;
        if update_system_state {
            self.inbox.merged_timeline = prepared.merged_timeline;
            self.inbox.merged_reply_account = Some(item.meta.account.clone());
            self.sys.finish_body_load();
            self.sys.bounce = prepared.bounce;
            self.request_ai_summary_for_selected();
        }
        self.apply_ai_summary_collapse_default(item);
        self.schedule_land_on_open();
    }

    /// Applies an off-thread [`PreparedReaderBody`] onto `AppState` with zero SQL on the UI thread,
    /// populating the 20-body LRU and never eagerly loading attachment payloads or temp files.
    pub fn apply_prepared_reader_body(&mut self, prepared: crate::store_service::PreparedReaderBody, update_system_state: bool) {
        self.reader.remote_image_allowlist = prepared.remote_image_allowlist.clone();
        if prepared.raw_present {
            let item = prepared.item.clone();
            let Some(cached) = prepared.into_cached() else { return };
            if update_system_state {
                let matches_policy = self.selected_item().is_some_and(|it| {
                    if it.meta.id != cached.id {
                        return false;
                    }
                    let from_email = it.meta.from.as_ref().map(|f| f.email.as_str()).unwrap_or("");
                    let want_allow_remote = self.reader.remote_images_allowed_for(&it.meta.id, from_email);
                    let want_merged = self.inbox.merged_mode
                        && self.inbox.merged_info.get(&it.meta.id).is_some_and(pm_store::MergedConversation::is_cross_account);
                    cached.allow_remote == want_allow_remote
                        && cached.thread_count == it.thread_count
                        && cached.merged_cross_account == want_merged
                });
                if matches_policy {
                    self.reader.body_cache.insert(cached.clone());
                    self.apply_cached_parsed_body(&item, cached);
                } else if !self.reader.body_cache.contains(&cached.id) {
                    self.reader.body_cache.insert(cached);
                }
            } else {
                self.reader.body_cache.insert(cached.clone());
                self.apply_cached_parsed_body_with_sys(&item, cached, false);
            }
            return;
        }

        self.reader.reset_for_message();
        self.reader.loading_sig = None;
        self.reader.collapse_gap = prepared.collapse_gap;
        self.reader.invite = prepared.invite;
        self.reader.attachments = prepared.attachments;
        self.reader.auth = prepared.auth;
        self.reader.blocked_trackers = prepared.blocked_trackers;
        self.reader.blocked_image_info = prepared.blocked_image_info;
        self.reader.cached_unsubscribe = prepared.unsubscribe.map(|u| (prepared.item.meta.id.clone(), u));
        self.body = prepared.body;
        if let Some(account) = self.account(&prepared.item.meta.account).cloned() {
            crate::worker::load_body(account, prepared.item.meta.clone());
        }
        if update_system_state {
            self.inbox.merged_timeline = prepared.merged_timeline;
            self.inbox.merged_reply_account = Some(prepared.item.meta.account.clone());
            self.sys.begin_body_load();
            self.sys.bounce = None;
        }
        self.apply_ai_summary_collapse_default(&prepared.item);
        self.schedule_land_on_open();
    }

    /// Applies an externally prepared [`CachedParsedBody`] with monotonic sequence gating (used by
    /// unit tests and direct off-thread body delivery).
    pub fn apply_prepared_body(&mut self, seq: u64, prepared: CachedParsedBody, allowlist: Option<HashSet<String>>) {
        if let Some(list) = allowlist {
            self.reader.remote_image_allowlist = list;
        }
        let selected = self.selected_item().cloned();
        let matches_selected = selected.as_ref().is_some_and(|it| it.meta.id == prepared.id);
        let matches_policy = selected.as_ref().is_some_and(|it| {
            let from_email = it.meta.from.as_ref().map(|f| f.email.as_str()).unwrap_or("");
            let want_allow_remote = self.reader.remote_images_allowed_for(&it.meta.id, from_email);
            let want_merged = self.inbox.merged_mode
                && self.inbox.merged_info.get(&it.meta.id).is_some_and(pm_store::MergedConversation::is_cross_account);
            prepared.allow_remote == want_allow_remote
                && prepared.thread_count == it.thread_count
                && prepared.merged_cross_account == want_merged
        });
        let body_missing_for_selected = self.body.id.as_ref() != Some(&prepared.id) || self.body.text.is_none();
        let current_seq = seq == 0 || seq == self.reader.load_seq || (body_missing_for_selected && matches_policy);
        if matches_selected && current_seq && (seq == 0 || matches_policy) {
            self.reader.body_cache.insert(prepared.clone());
            if let Some(item) = selected {
                self.apply_cached_parsed_body(&item, prepared);
            }
        } else if seq == 0 || seq >= self.reader.load_seq || !self.reader.body_cache.contains(&prepared.id) {
            self.reader.body_cache.insert(prepared);
        }
    }

    /// Clears the in-flight reader load marker if a worker body load fails.
    pub fn body_load_failed(&mut self, seq: u64, id: &MessageId) {
        if self.reader.load_seq == seq && self.reader.loading_sig.as_ref().is_some_and(|sig| &sig.0 == id) {
            self.reader.loading_sig = None;
        }
    }

    /// Serves the selected message from the 20-body LRU when warm (< 0.1 ms, zero SQL), or
    /// dispatches a single-pass off-thread load through the long-lived store service.
    pub fn request_selected_body(&mut self) {
        if self.sample {
            return;
        }
        let Some(item) = self.selected_item().cloned() else {
            self.body = crate::state::Body::default();
            self.reader.reset_for_message();
            self.reader.loading_sig = None;
            self.inbox.merged_timeline.clear();
            self.sys.finish_body_load();
            self.sys.bounce = None;
            return;
        };
        let from_email = item.meta.from.as_ref().map(|f| f.email.as_str()).unwrap_or("");
        let allow_remote = self.reader.remote_images_allowed_for(&item.meta.id, from_email);
        let merged_cross_account =
            self.inbox.merged_mode && self.inbox.merged_info.get(&item.meta.id).is_some_and(pm_store::MergedConversation::is_cross_account);

        let want_sig = (item.meta.id.clone(), allow_remote, item.thread_count, merged_cross_account);

        // Already displayed with the exact same policy, thread size, and merged-timeline mode.
        if self.reader.loaded_sig.as_ref() == Some(&want_sig) && self.body.id.as_ref() == Some(&item.meta.id) {
            return;
        }
        // Already being loaded off-thread with the same policy, thread size, and merged mode.
        if self.reader.loading_sig.as_ref() == Some(&want_sig) {
            return;
        }

        // Fast path: 20-message parsed and sanitized body LRU hit (< 0.1 ms on main thread).
        if let Some(cached) = self.reader.body_cache.get(&item.meta.id, allow_remote, item.thread_count, merged_cross_account) {
            self.apply_cached_parsed_body(&item, cached);
            return;
        }

        // Cache miss: load and parse off-thread via the long-lived store service (zero UI-thread SQL).
        self.reader.load_seq = self.reader.load_seq.saturating_add(1);
        self.reader.loaded_sig = None;
        self.reader.loading_sig = Some(want_sig);
        self.request_body_snapshot(item.meta.id);
    }

    /// Populates `self.body` and `self.reader` for `item` from `store` and optional raw RFC 5322 bytes.
    ///
    /// Used by synchronous unit tests and headless real-store scenes; live UI reads run off-thread
    /// via `StoreService` + [`PreparedReaderBody`].
    pub fn sync_reader_for_store(&mut self, store: &pm_store::Store, item: &pm_store::ListItem, raw: Option<&[u8]>) {
        self.reader.remote_image_allowlist = store.remote_image_allowlist().unwrap_or_default().into_iter().collect();
        let from_email = item.meta.from.as_ref().map(|f| f.email.as_str()).unwrap_or("");
        let allow_remote = self.reader.remote_images_allowed_for(&item.meta.id, from_email);
        let merged_cross_account =
            self.inbox.merged_mode && self.inbox.merged_info.get(&item.meta.id).is_some_and(pm_store::MergedConversation::is_cross_account);

        if raw.is_some()
            && let Some(cached) = self.reader.body_cache.get(&item.meta.id, allow_remote, item.thread_count, merged_cross_account)
        {
            self.apply_cached_parsed_body_with_sys(item, cached, false);
            return;
        }

        let own_emails = self.own_emails_for_reader(item);
        let now_ts = self.now_secs();
        let offset = self.reader_offset();
        let prepared = crate::store_service::PreparedReaderBody::load(
            store,
            item,
            Some(raw.map(<[u8]>::to_vec)),
            &own_emails,
            now_ts,
            offset,
            &self.reader.remote_images_loaded,
            merged_cross_account,
        );
        self.apply_prepared_reader_body(prepared, false);
    }

    /// Returns every earlier message in the open thread in chronological order (merging visible
    /// rows and any messages folded into `reader.collapse_gap`).
    pub fn ordered_earlier_messages(&self) -> Vec<MessageMeta> {
        let Some(gap) = &self.reader.collapse_gap else {
            return self.body.earlier.clone();
        };
        let insert_at = gap.insert_at.min(self.body.earlier.len());
        let after_min = self.body.earlier[insert_at..].iter().map(|m| m.date).min();
        let gap_max = gap.messages.iter().map(|m| m.date).max();
        let mut out = Vec::with_capacity(self.body.earlier.len() + gap.messages.len());
        out.extend_from_slice(&self.body.earlier[..insert_at]);
        out.extend_from_slice(&gap.messages);
        out.extend_from_slice(&self.body.earlier[insert_at..]);
        if let (Some(g_max), Some(a_min)) = (gap_max, after_min)
            && g_max > a_min
        {
            out.sort_by_key(|m| m.date);
        }
        out
    }

    /// Schedules an instant scroll landing on the open message's header when a thread with earlier
    /// messages opens, or resets to `y = 0` for single-message emails. If the thread already fits
    /// in the viewport, Rune clamps the offset to `0` so nothing scrolls.
    pub fn schedule_land_on_open(&mut self) {
        let Some(msg_id) = self.body.id.clone().or_else(|| self.selected_item().map(|it| it.meta.id.clone())) else {
            return;
        };
        let has_earlier = !self.body.earlier.is_empty() || self.reader.collapse_gap.is_some();
        self.reader.focused_thread_item = None;
        self.reader.user_scrolled = Arc::new(AtomicBool::new(false));
        if has_earlier {
            self.reader.pending_scroll = Some(ReaderScrollTarget::LandOnOpen { msg_id });
            self.reader.reanchor_on_html_height = self.body.html.is_some();
        } else {
            self.reader.pending_scroll = Some(ReaderScrollTarget::Top);
            self.reader.reanchor_on_html_height = false;
        }
    }

    /// Ordered navigable rows inside the open thread from top to bottom.
    pub fn thread_nav_items(&self) -> Vec<ThreadNavTarget> {
        let mut out = Vec::new();
        if let Some(gap) = &self.reader.collapse_gap {
            if self.reader.collapse_gap_expanded {
                for m in self.ordered_earlier_messages() {
                    out.push(ThreadNavTarget::Earlier(m.id));
                }
            } else {
                let insert_at = gap.insert_at.min(self.body.earlier.len());
                for m in &self.body.earlier[..insert_at] {
                    out.push(ThreadNavTarget::Earlier(m.id.clone()));
                }
                out.push(ThreadNavTarget::CollapseGap);
                for m in &self.body.earlier[insert_at..] {
                    out.push(ThreadNavTarget::Earlier(m.id.clone()));
                }
            }
        } else {
            for m in &self.body.earlier {
                out.push(ThreadNavTarget::Earlier(m.id.clone()));
            }
        }
        if self.selected_item().is_some() {
            out.push(ThreadNavTarget::OpenMessage);
        }
        out
    }

    fn scroll_key_for_target(&self, target: &ThreadNavTarget) -> Option<String> {
        let _ = self.selected_item()?;
        match target {
            ThreadNavTarget::Earlier(id) => Some(earlier_row_key(id)),
            ThreadNavTarget::CollapseGap => Some("collapse-gap".into()),
            ThreadNavTarget::OpenMessage => Some("reader-open-head".into()),
        }
    }

    /// `n` / `p`: moves focus by `delta` (`+1` next, `-1` previous) within the open thread and
    /// scrolls the target message's header to the top of the reader viewport.
    pub fn step_thread_message(&mut self, delta: isize, tx: &mut rune::Tx) -> bool {
        let items = self.thread_nav_items();
        if items.is_empty() {
            return false;
        }
        let cur = self.reader.focused_thread_item.as_ref().and_then(|t| items.iter().position(|x| x == t)).unwrap_or(items.len() - 1);
        let next = if delta < 0 { cur.saturating_sub((-delta) as usize) } else { (cur + delta as usize).min(items.len() - 1) };
        let target = items[next].clone();
        self.reader.focused_thread_item = Some(target.clone());
        self.reader.reanchor_on_html_height = false;
        if let Some(key) = self.scroll_key_for_target(&target) {
            tx.scroll_key_to(key, NAV_TOP_OFFSET);
        }
        true
    }

    /// `o` / `Enter` on a focused collapsed earlier row or collapse gap: expands (or toggles) it.
    pub fn toggle_focused_thread_item(&mut self, tx: &mut rune::Tx) -> bool {
        match self.reader.focused_thread_item.clone() {
            Some(ThreadNavTarget::Earlier(id)) => {
                self.toggle_earlier_message(&id);
                if let Some(key) = self.scroll_key_for_target(&ThreadNavTarget::Earlier(id)) {
                    tx.scroll_key_to(key, NAV_TOP_OFFSET);
                }
                true
            }
            Some(ThreadNavTarget::CollapseGap) => {
                let first_revealed = self.reader.collapse_gap.as_ref().and_then(|g| g.messages.first().map(|m| m.id.clone()));
                self.toggle_collapse_gap();
                if self.reader.collapse_gap_expanded
                    && let Some(id) = first_revealed
                {
                    let target = ThreadNavTarget::Earlier(id);
                    self.reader.focused_thread_item = Some(target.clone());
                    if let Some(key) = self.scroll_key_for_target(&target) {
                        tx.scroll_key_to(key, NAV_TOP_OFFSET);
                    }
                }
                true
            }
            _ => false,
        }
    }

    /// Marks user-driven scrolling on `reader-scroll` so late HTML height probes never hijack scroll.
    pub fn note_reader_user_scroll(&self) {
        self.reader.user_scrolled.store(true, Ordering::Relaxed);
    }

    fn cache_attachment_bytes(&mut self, msg_id: &MessageId, att: &Attachment, bytes: Arc<[u8]>) -> Arc<[u8]> {
        let key = (msg_id.clone(), att.id.clone());
        self.reader.cached_att_bytes.insert(key, Arc::clone(&bytes));
        bytes
    }

    /// Resolves an attachment's decoded bytes from the 64 MiB LRU (zero SQL on main thread, never
    /// writing a temp file). Returns `None` when an off-thread store decode or network fetch is needed.
    pub fn resolve_attachment_bytes(&mut self, att: &Attachment) -> Option<Arc<[u8]>> {
        let key = (att.message.clone(), att.id.clone());
        if let Some(bytes) = self.reader.cached_att_bytes.get(&key) {
            return Some(bytes);
        }
        if self.sample {
            let sample = format!("Sample attachment: {} ({})\n", att.filename, pm_core::format_size(att.size)).into_bytes();
            return Some(Arc::from(sample));
        }
        None
    }

    /// Materializes a restrictive temp file for `att` lazily on Quick Look, Open in Preview,
    /// or Share. Never called on message selection.
    #[cfg(target_os = "macos")]
    fn materialize_attachment_temp(&mut self, att: &Attachment) -> Option<PathBuf> {
        let key = (att.message.clone(), att.id.clone());
        if let Some(existing) = self.reader.cached_att_paths.get(&key)
            && existing.exists()
        {
            return Some(existing.clone());
        }
        let bytes = self.resolve_attachment_bytes(att)?;
        let path = crate::macos::quicklook::materialize_temp(att.message.as_str(), &att.id, &att.safe_filename(), &bytes).ok()?;
        self.reader.cached_att_paths.insert(key, path.clone());
        Some(path)
    }

    /// Expands or collapses one earlier message in the selected thread.
    pub fn toggle_earlier_message(&mut self, id: &MessageId) {
        if self.reader.expanded_earlier.remove(id) {
            return;
        }
        self.reader.expanded_earlier.insert(id.clone());
        if self.reader.expanded_bodies.contains_key(id) {
            return;
        }
        if let Some(cached_text) = self.reader.body_cache.peek_text(id)
            && !cached_text.trim().is_empty()
        {
            self.reader.expanded_bodies.insert(id.clone(), cached_text.to_owned());
            return;
        }
        let fallback = self
            .body
            .earlier
            .iter()
            .chain(self.reader.collapse_gap.iter().flat_map(|g| g.messages.iter()))
            .find(|m| &m.id == id)
            .map(|m| m.snippet.clone())
            .unwrap_or_default();
        self.reader.expanded_bodies.insert(id.clone(), fallback);
        if !self.sample
            && let Some(svc) = self.store_service()
        {
            svc.request_earlier_body(id.clone());
        }
    }

    /// Expands or collapses the middle collapsed gap (`"2 earlier messages collapsed"`).
    pub fn toggle_collapse_gap(&mut self) {
        self.reader.collapse_gap_expanded = !self.reader.collapse_gap_expanded;
    }

    /// `o`: expands all earlier messages and any collapsed gap in the thread, or collapses all if
    /// already expanded.
    pub fn toggle_expand_thread(&mut self) {
        let gap_ids: Vec<MessageId> = self.reader.collapse_gap.iter().flat_map(|g| g.messages.iter().map(|m| m.id.clone())).collect();
        let all_ids: Vec<MessageId> = self.body.earlier.iter().map(|m| m.id.clone()).chain(gap_ids).collect();
        if all_ids.is_empty() {
            return;
        }
        let all_open = all_ids.iter().all(|id| self.reader.expanded_earlier.contains(id))
            && (self.reader.collapse_gap.is_none() || self.reader.collapse_gap_expanded);
        if all_open {
            self.reader.expanded_earlier.clear();
            self.reader.collapse_gap_expanded = false;
        } else {
            self.reader.collapse_gap_expanded = true;
            for id in all_ids {
                if !self.reader.expanded_earlier.contains(&id) {
                    self.toggle_earlier_message(&id);
                }
            }
        }
    }

    /// Expands or collapses folded quoted text in a message (`"14 lines hidden"`).
    pub fn toggle_quote_fold(&mut self, id: &MessageId) {
        if !self.reader.expanded_quotes.remove(id) {
            self.reader.expanded_quotes.insert(id.clone());
        }
    }

    /// Expands or collapses a folded forwarded-message excerpt card.
    pub fn toggle_forwarded_card(&mut self) {
        self.reader.forwarded_expanded = !self.reader.forwarded_expanded;
    }

    /// Whether remote images are currently allowed for the selected message.
    pub fn remote_images_allowed(&self) -> bool {
        let Some(it) = self.selected_item() else { return false };
        let from = it.meta.from.as_ref().map(|f| f.email.as_str()).unwrap_or("");
        self.reader.remote_images_allowed_for(&it.meta.id, from)
    }

    /// `l` or "Load images": loads remote images for the currently selected message once.
    pub fn load_remote_images_once(&mut self) {
        let Some(it) = self.selected_item().cloned() else { return };
        self.reader.remote_images_loaded.insert(it.meta.id.clone());
        self.rerender_selected_html(&it);
        self.notice = Some(("Loaded remote images for this message".into(), false));
    }

    /// "Always for <domain>": remembers the sender's domain in the vault-synced allowlist and
    /// immediately reloads remote images for the selected message.
    pub fn always_allow_remote_images(&mut self) {
        let Some(it) = self.selected_item().cloned() else { return };
        let from = it.meta.from.as_ref().map(|f| f.email.as_str()).unwrap_or("");
        let Some(domain) = sender_domain(from) else {
            self.load_remote_images_once();
            return;
        };
        self.reader.remote_image_allowlist.insert(domain.clone());
        self.reader.remote_images_loaded.insert(it.meta.id.clone());
        if !self.sample {
            crate::worker::allow_remote_images(domain.clone());
        }
        self.rerender_selected_html(&it);
        self.notice = Some((format!("Always loading remote images for {domain}"), false));
    }

    fn rerender_selected_html(&mut self, item: &pm_store::ListItem) {
        if self.sample {
            self.body.blocked_images = 0;
            if let Some(p) = self.reader.html_preview.as_mut() {
                p.blocked_banner_name = None;
                p.blocked_banner_dims = None;
            }
            return;
        }
        self.reader.body_cache.remove(&item.meta.id);
        self.reader.loaded_sig = None;
        self.reader.loading_sig = None;
        if self.store_service().is_some() {
            self.request_selected_body();
        }
    }

    /// `⌘⇧R` or toolbar book button: toggles full-window Reading Mode.
    pub fn toggle_reading_mode(&mut self) {
        if self.reader.reading_mode.is_some() {
            self.reader.reading_mode = None;
            return;
        }
        let Some(it) = self.selected_item() else { return };
        let sender = it.meta.from.as_ref().map(|f| f.display().to_owned()).unwrap_or_default();
        let body = self.body.text.as_deref().unwrap_or(&it.meta.snippet);
        let rm = ReadingMode::from_message(&it.meta.subject, &sender, body);
        self.reader.quick_look = None;
        self.reader.overflow_open = false;
        self.reader.reading_mode = Some(rm);
    }

    pub fn exit_reading_mode(&mut self) {
        self.reader.reading_mode = None;
    }

    /// Opens the in-window Quick Look sheet on file attachment `idx` (and fetches bytes if needed).
    pub fn open_quick_look(&mut self, idx: usize) {
        let files: Vec<Attachment> = self.reader.file_attachments().into_iter().cloned().collect();
        if files.is_empty() {
            return;
        }
        let idx = idx.min(files.len() - 1);
        let pages = self.reader.quick_look.as_ref().map(|q| q.pages.clone()).unwrap_or_default();
        let total_pages = if !pages.is_empty() { pages.len() } else { 1 };
        self.reader.overflow_open = false;
        self.reader.quick_look = Some(QuickLook::open(idx, total_pages, pages));
        self.ensure_attachment_cached(&files[idx]);
    }

    /// Opens Quick Look on an attachment by id (including inline image previews).
    pub fn open_quick_look_by_id(&mut self, att_id: &str) {
        let files: Vec<Attachment> = self.reader.file_attachments().into_iter().cloned().collect();
        if let Some(pos) = files.iter().position(|a| a.id == att_id) {
            self.open_quick_look(pos);
            return;
        }
        if let Some(att) = self.reader.attachments.iter().find(|a| a.id == att_id).cloned() {
            self.reader.overflow_open = false;
            self.reader.quick_look = Some(QuickLook::open(0, 1, Vec::new()));
            self.ensure_attachment_cached(&att);
        }
    }

    pub fn close_quick_look(&mut self) {
        self.reader.quick_look = None;
        #[cfg(target_os = "macos")]
        crate::macos::quicklook::close();
    }

    /// Triggers background lookup/fetch of an attachment's bytes when not yet cached in memory.
    pub fn ensure_attachment_cached(&mut self, att: &Attachment) {
        if self.sample {
            return;
        }
        let key = (att.message.clone(), att.id.clone());
        if self.reader.cached_att_bytes.touch(&key) || self.reader.loading_attachments.contains(&att.id) {
            return;
        }
        let Some(item) = self.selected_item().cloned() else { return };
        let Some(account) = self.account(&item.meta.account).cloned() else { return };
        self.reader.loading_attachments.insert(att.id.clone());
        if let Some(svc) = self.store_service() {
            svc.request_attachment_or_fetch(account, item.meta, att.clone());
        } else {
            crate::worker::fetch_attachment(account, item.meta, att.clone());
        }
    }

    /// Called by the store service or worker once an attachment's bytes are decoded or fetched.
    pub fn attachment_loaded(&mut self, msg_id: &MessageId, att_id: &str, bytes: Arc<[u8]>) {
        self.reader.loading_attachments.remove(att_id);
        if let Some(att) = self.reader.attachments.iter().find(|a| &a.message == msg_id && a.id == att_id).cloned() {
            self.cache_attachment_bytes(msg_id, &att, bytes);
        }
    }

    /// Resumes any Preview, Quick Look, Save, or Share action that was waiting for `att_id` to
    /// finish decoding off-thread into the 64 MiB LRU.
    pub fn complete_pending_attachment_action(&mut self, msg_id: &MessageId, att_id: &str, tx: &mut rune::Tx) {
        let matches = matches!(
            &self.reader.pending_att_action,
            Some(
                PendingAttachmentAction::Preview { msg_id: m, att_id: a, .. }
                    | PendingAttachmentAction::QuickLook { msg_id: m, att_id: a, .. }
                    | PendingAttachmentAction::Save { msg_id: m, att_id: a, .. }
                    | PendingAttachmentAction::Share { msg_id: m, att_id: a, .. }
            ) if m == msg_id && a == att_id
        );
        if !matches {
            return;
        }
        let Some(action) = self.reader.pending_att_action.take() else { return };
        if self.selected_item().is_none_or(|it| &it.meta.id != msg_id) {
            return;
        }
        match action {
            PendingAttachmentAction::Preview { idx, .. } => self.open_attachment_in_preview(idx),
            PendingAttachmentAction::QuickLook { idx, .. } => self.open_native_quick_look(idx),
            PendingAttachmentAction::Save { idx, .. } => self.save_attachment(idx, tx),
            PendingAttachmentAction::Share { idx, anchor, .. } => self.share_attachment(idx, &anchor, tx),
        }
    }

    /// Clears the loading marker when a background attachment fetch fails.
    pub fn attachment_load_failed(&mut self, att_id: &str) {
        self.reader.loading_attachments.remove(att_id);
        let clear_pending = matches!(
            &self.reader.pending_att_action,
            Some(
                PendingAttachmentAction::Preview { att_id: a, .. }
                    | PendingAttachmentAction::QuickLook { att_id: a, .. }
                    | PendingAttachmentAction::Save { att_id: a, .. }
                    | PendingAttachmentAction::Share { att_id: a, .. }
            ) if a == att_id
        );
        if clear_pending {
            self.reader.pending_att_action = None;
        }
    }

    /// Opens the native macOS `QLPreviewPanel` for the selected message's attachments at `idx`,
    /// materializing temp files lazily on demand.
    pub fn open_native_quick_look(&mut self, idx: usize) {
        let files: Vec<Attachment> = self.reader.file_attachments().into_iter().cloned().collect();
        if files.is_empty() {
            return;
        }
        let idx = idx.min(files.len() - 1);
        #[cfg(target_os = "macos")]
        {
            let mut paths = Vec::new();
            let mut target_pos = 0usize;
            for (i, att) in files.iter().enumerate() {
                if let Some(p) = self.materialize_attachment_temp(att) {
                    if i == idx {
                        target_pos = paths.len();
                    }
                    paths.push(p);
                }
            }
            if !paths.is_empty() && crate::macos::quicklook::show(&paths, target_pos) {
                return;
            }
            if let Some(att) = files.get(idx) {
                self.reader.pending_att_action =
                    Some(PendingAttachmentAction::QuickLook { msg_id: att.message.clone(), att_id: att.id.clone(), idx });
            }
        }
        self.open_quick_look(idx);
    }

    /// Opens attachment `idx` in macOS Preview (or its default handler via NSWorkspace),
    /// materializing its temp file lazily on demand.
    pub fn open_attachment_in_preview(&mut self, idx: usize) {
        let files: Vec<Attachment> = self.reader.file_attachments().into_iter().cloned().collect();
        let Some(att) = files.get(idx).cloned() else { return };
        if self.sample {
            self.notice = Some((format!("Opened {} in Preview", att.filename), false));
            return;
        }
        #[cfg(target_os = "macos")]
        if let Some(path) = self.materialize_attachment_temp(&att)
            && crate::macos::quicklook::open_file(&path)
        {
            self.notice = Some((format!("Opened {}", att.filename), false));
            return;
        }
        self.reader.pending_att_action =
            Some(PendingAttachmentAction::Preview { msg_id: att.message.clone(), att_id: att.id.clone(), idx });
        self.ensure_attachment_cached(&att);
        self.notice = Some((format!("Fetching {}…", att.filename), false));
    }

    /// Builds a [`rune::DragItem`] for Finder drag-out, materializing the temp file lazily only
    /// when the user actually starts dragging the attachment tile (zero SQL on the main thread).
    pub fn drag_out_attachment(&self, msg_id: &MessageId, att_id: &str) -> Option<rune::DragItem> {
        let key = (msg_id.clone(), att_id.to_owned());
        if let Some(path) = self.reader.cached_att_paths.get(&key)
            && path.exists()
        {
            return Some(rune::DragItem::new().file(path.clone()));
        }
        #[cfg(target_os = "macos")]
        {
            let att = self.reader.attachments.iter().find(|a| &a.message == msg_id && a.id == att_id)?;
            let safe_name = att.safe_filename();
            let deterministic = crate::macos::quicklook::temp_path(msg_id.as_str(), att_id, &safe_name);
            if deterministic.exists() {
                return Some(rune::DragItem::new().file(deterministic));
            }
            let bytes: Option<Arc<[u8]>> = self.reader.cached_att_bytes.peek(&key).or_else(|| {
                if self.sample {
                    let s = format!("Sample attachment: {} ({})\n", att.filename, pm_core::format_size(att.size)).into_bytes();
                    Some(Arc::from(s))
                } else {
                    None
                }
            });
            let bytes = bytes?;
            if let Ok(path) = crate::macos::quicklook::materialize_temp(msg_id.as_str(), att_id, &safe_name, &bytes) {
                return Some(rune::DragItem::new().file(path));
            }
        }
        None
    }

    /// Opens the native Save panel to save attachment `idx` to disk.
    pub fn save_attachment(&mut self, idx: usize, tx: &mut rune::Tx) {
        let files: Vec<Attachment> = self.reader.file_attachments().into_iter().cloned().collect();
        let Some(att) = files.get(idx).cloned() else { return };
        let Some(bytes) = self.resolve_attachment_bytes(&att) else {
            self.reader.pending_att_action =
                Some(PendingAttachmentAction::Save { msg_id: att.message.clone(), att_id: att.id.clone(), idx });
            self.ensure_attachment_cached(&att);
            self.notice = Some((format!("Fetching {}…", att.filename), false));
            return;
        };
        let name = att.safe_filename();
        let opts = rune::FileDialogOptions {
            title: "Save attachment".into(),
            file_name: Some(name.clone()),
            ..rune::FileDialogOptions::default()
        };
        tx.save_file(opts, move |s: &mut crate::state::AppState, res, _| match res {
            Ok(Some(path)) => match std::fs::write(&path, &*bytes) {
                Ok(()) => s.notice = Some((format!("Saved {name}"), false)),
                Err(e) => s.notice = Some((format!("Couldn't save {name}: {e}"), true)),
            },
            Ok(None) => {}
            Err(e) => s.notice = Some((format!("Couldn't open Save panel: {e}"), true)),
        });
    }

    /// Opens a folder picker to save all file attachments on the selected message.
    pub fn save_all_attachments(&mut self, tx: &mut rune::Tx) {
        let files: Vec<Attachment> = self.reader.file_attachments().into_iter().cloned().collect();
        if files.is_empty() {
            return;
        }
        let mut payloads = Vec::new();
        for att in &files {
            if let Some(b) = self.resolve_attachment_bytes(att) {
                payloads.push((att.safe_filename(), b));
            } else {
                self.ensure_attachment_cached(att);
            }
        }
        if payloads.is_empty() {
            self.notice = Some(("Fetching attachments…".into(), false));
            return;
        }
        let opts = rune::FileDialogOptions { title: "Save all attachments".into(), ..rune::FileDialogOptions::default() };
        tx.open_folder(opts, move |s: &mut crate::state::AppState, res, _| match res {
            Ok(Some(dir)) => {
                let mut saved = 0usize;
                for (name, bytes) in &payloads {
                    if std::fs::write(dir.join(name), &**bytes).is_ok() {
                        saved += 1;
                    }
                }
                s.notice = Some((format!("Saved {saved} attachment{}", if saved == 1 { "" } else { "s" }), false));
            }
            Ok(None) => {}
            Err(e) => s.notice = Some((format!("Couldn't pick folder: {e}"), true)),
        });
    }

    /// Opens the macOS Share sheet anchored to `anchor` for attachment `idx`, materializing its
    /// temp file lazily on demand.
    pub fn share_attachment(&mut self, idx: usize, anchor: &str, tx: &mut rune::Tx) {
        let files: Vec<Attachment> = self.reader.file_attachments().into_iter().cloned().collect();
        let Some(att) = files.get(idx).cloned() else { return };
        #[cfg(target_os = "macos")]
        let path = self.materialize_attachment_temp(&att);
        #[cfg(not(target_os = "macos"))]
        let path: Option<PathBuf> = None;
        let Some(path) = path else {
            self.reader.pending_att_action = Some(PendingAttachmentAction::Share {
                msg_id: att.message.clone(),
                att_id: att.id.clone(),
                idx,
                anchor: anchor.to_owned(),
            });
            self.ensure_attachment_cached(&att);
            self.notice = Some((format!("Fetching {} to share…", att.filename), false));
            return;
        };
        let filename = att.filename.clone();
        tx.share(rune::Share::new().file(path), anchor.to_owned(), move |s: &mut crate::state::AppState, res, _| match res {
            Ok(Some(service)) => s.notice = Some((format!("Shared {filename} via {service}"), false)),
            Ok(None) => {}
            Err(e) => s.notice = Some((format!("Couldn't share {filename}: {e}"), true)),
        });
    }

    /// Sends an ICS RSVP reply via compose's existing outbox send path and updates local invite state.
    pub fn send_rsvp(&mut self, status: RsvpStatus) {
        let Some(inv) = self.reader.invite.clone() else { return };
        let Some(item) = self.selected_item().cloned() else { return };
        self.reader.rsvp_overrides.insert(inv.uid.clone(), status);
        let from_addr = pm_core::Address::new(self.me.as_ref().and_then(|m| m.user.name.as_deref()), item.account_email.clone());
        let to = inv
            .organizer
            .as_ref()
            .map(|a| a.email.clone())
            .or_else(|| item.meta.from.as_ref().map(|a| a.email.clone()))
            .unwrap_or_default();
        if !self.sample && !to.is_empty() {
            let now = self.now_secs();
            let draft = pm_core::Draft {
                markdown: false,
                attachments: Vec::new(),
                id: format!("rsvp-{}-{now}", inv.uid),
                account: item.meta.account.clone(),
                kind: pm_core::DraftKind::Reply,
                from: from_addr,
                to: to.clone(),
                cc: String::new(),
                bcc: String::new(),
                subject: inv.reply_subject(status),
                body: inv.reply_body(status),
                in_reply_to: item.meta.message_id.clone(),
                references: item.meta.references.clone(),
                source: Some(item.meta.id.clone()),
                state: pm_core::DraftState::Draft,
                send_at: Some(now),
                error: None,
                updated_at: now,
            };
            crate::worker::queue_send(draft, now);
        }
        let who = if to.is_empty() { "organizer".to_owned() } else { to };
        self.notice = Some((format!("RSVP: {} · reply sent to {who}", status.label()), false));
    }

    /// Hands the parsed `.ics` invite to macOS Calendar via NSWorkspace.
    pub fn add_invite_to_calendar(&mut self) {
        let Some(inv) = self.reader.invite.clone() else { return };
        if self.sample {
            self.notice = Some((format!("Added \"{}\" to iCloud calendar", inv.summary), false));
            return;
        }
        #[cfg(target_os = "macos")]
        if !inv.raw_ics.is_empty()
            && let Ok(path) = crate::macos::quicklook::materialize_temp(&inv.uid, "invite", "invite.ics", inv.raw_ics.as_bytes())
            && crate::macos::quicklook::open_file(&path)
        {
            self.notice = Some((format!("Opened \"{}\" in Calendar", inv.summary), false));
            return;
        }
        self.notice = Some((format!("Saved \"{}\" invite", inv.summary), false));
    }
}

// ───────────────────────────── plain-text block parsing ─────────────────────────────

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InlineSpan {
    Text(String),
    Code(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeLine {
    pub timestamp: Option<String>,
    pub text: String,
    pub highlight_prefix: Option<String>,
    pub danger: bool,
    pub muted: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlainBlock {
    Paragraph(Vec<InlineSpan>),
    CodeBlock { header: Option<String>, status: Option<String>, lines: Vec<CodeLine> },
    Quote { text: String, lines: usize },
    Forwarded(ForwardedExcerpt),
}

/// Splits a trailing quoted reply block (`On ... wrote:\n> ...` or trailing `> ...` lines)
/// out of a plain-text message body so it can be folded behind `"N lines hidden"`.
pub fn split_quoted_text(body: &str) -> (String, Option<(String, usize)>) {
    let lines: Vec<&str> = body.lines().collect();
    if lines.is_empty() {
        return (String::new(), None);
    }
    let mut end = lines.len();
    while end > 0 && lines[end - 1].trim().is_empty() {
        end -= 1;
    }
    let mut quote_start = end;
    while quote_start > 0 {
        let trimmed = lines[quote_start - 1].trim_start();
        if trimmed.starts_with('>') || trimmed.is_empty() {
            quote_start -= 1;
        } else {
            break;
        }
    }
    // Trim leading blank lines from the quote block.
    while quote_start < end && lines[quote_start].trim().is_empty() {
        quote_start += 1;
    }
    if quote_start >= end {
        return (body.to_owned(), None);
    }
    // Include an attribution line ("On Thu, Dec 3, ... wrote:") right before the `>` lines.
    let mut attr_start = quote_start;
    if attr_start > 0 {
        let mut check = attr_start - 1;
        while check > 0 && lines[check].trim().is_empty() {
            check -= 1;
        }
        let prev = lines[check].trim();
        if prev.ends_with("wrote:") || prev.starts_with("On ") && prev.ends_with(':') {
            attr_start = check;
        }
    }
    let quoted_slice = &lines[attr_start..end];
    let quoted_count = quoted_slice.len();
    if quoted_count < 2 {
        return (body.to_owned(), None);
    }
    let visible = lines[..attr_start].join("\n").trim_end().to_owned();
    let quoted = quoted_slice.join("\n");
    (visible, Some((quoted, quoted_count)))
}

/// Parses inline backtick code spans (`` `code` ``) inside a paragraph.
pub fn parse_inline_spans(paragraph: &str) -> Vec<InlineSpan> {
    let mut out = Vec::new();
    let mut rest = paragraph;
    while let Some(start) = rest.find('`') {
        if start > 0 {
            out.push(InlineSpan::Text(rest[..start].to_owned()));
        }
        let after = &rest[start + 1..];
        if let Some(end) = after.find('`') {
            if end > 0 {
                out.push(InlineSpan::Code(after[..end].to_owned()));
            }
            rest = &after[end + 1..];
        } else {
            out.push(InlineSpan::Text(rest[start..].to_owned()));
            rest = "";
            break;
        }
    }
    if !rest.is_empty() {
        out.push(InlineSpan::Text(rest.to_owned()));
    }
    if out.is_empty() {
        out.push(InlineSpan::Text(String::new()));
    }
    out
}

/// Parses plain-text body into paragraphs (with inline code spans), fenced/log code blocks,
/// quoted blocks, and forwarded message sections.
pub fn parse_plain_blocks(text: &str) -> Vec<PlainBlock> {
    let mut out = Vec::new();
    let lines: Vec<&str> = text.lines().collect();
    let mut i = 0usize;
    let mut para_buf: Vec<String> = Vec::new();

    let flush_para = |buf: &mut Vec<String>, out: &mut Vec<PlainBlock>| {
        if buf.is_empty() {
            return;
        }
        let joined = buf.join("\n").trim().to_owned();
        buf.clear();
        if !joined.is_empty() {
            out.push(PlainBlock::Paragraph(parse_inline_spans(&joined)));
        }
    };

    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim();

        // Fenced code/log block: ```[header | status]
        if let Some(fence_meta) = trimmed.strip_prefix("```") {
            flush_para(&mut para_buf, &mut out);
            let meta = fence_meta.trim();
            let (header, status) = match meta.split_once('|') {
                Some((h, s)) => (Some(h.trim().to_owned()).filter(|x| !x.is_empty()), Some(s.trim().to_owned()).filter(|x| !x.is_empty())),
                None => (Some(meta.to_owned()).filter(|x| !x.is_empty()), None),
            };
            i += 1;
            let mut code_lines = Vec::new();
            while i < lines.len() && !lines[i].trim().starts_with("```") {
                code_lines.push(parse_code_line(lines[i]));
                i += 1;
            }
            if i < lines.len() {
                i += 1; // skip closing ```
            }
            out.push(PlainBlock::CodeBlock { header, status, lines: code_lines });
            continue;
        }

        // Forwarded message delimiter.
        if trimmed.contains("Forwarded message") && trimmed.starts_with("---") || trimmed.eq_ignore_ascii_case("Begin forwarded message:") {
            flush_para(&mut para_buf, &mut out);
            i += 1;
            let mut sender = String::new();
            let mut when = String::new();
            let mut arrived_at = String::new();
            let mut subject = String::new();
            let mut rest_lines = Vec::new();
            let mut in_headers = true;
            while i < lines.len() {
                let l = lines[i];
                if in_headers {
                    let t = l.trim();
                    if t.is_empty() {
                        in_headers = false;
                    } else if let Some(v) = t.strip_prefix("From:") {
                        sender = v.trim().to_owned();
                    } else if let Some(v) = t.strip_prefix("Date:") {
                        when = v.trim().to_owned();
                    } else if let Some(v) = t.strip_prefix("To:") {
                        arrived_at = v.trim().to_owned();
                    } else if let Some(v) = t.strip_prefix("Subject:") {
                        subject = v.trim().to_owned();
                    } else {
                        rest_lines.push(l);
                    }
                } else {
                    rest_lines.push(l);
                }
                i += 1;
            }
            let full_body = rest_lines.join("\n").trim().to_owned();
            let preview = if subject.is_empty() {
                pm_core::snippet_of(&full_body, 110)
            } else {
                let snip = pm_core::snippet_of(&full_body, 80);
                if snip.is_empty() { subject } else { format!("{subject} · {snip}") }
            };
            out.push(PlainBlock::Forwarded(ForwardedExcerpt {
                sender: if sender.is_empty() { "Forwarded message".into() } else { sender },
                when,
                arrived_at,
                preview,
                full_body,
            }));
            continue;
        }

        // Contiguous timestamped log block (2+ lines starting with HH:MM:SS).
        if is_timestamped_log(trimmed) && i + 1 < lines.len() && is_timestamped_log(lines[i + 1].trim()) {
            flush_para(&mut para_buf, &mut out);
            let mut code_lines = Vec::new();
            while i < lines.len() && is_timestamped_log(lines[i].trim()) {
                code_lines.push(parse_code_line(lines[i]));
                i += 1;
            }
            out.push(PlainBlock::CodeBlock { header: Some("log".into()), status: None, lines: code_lines });
            continue;
        }

        // Quoted block.
        if trimmed.starts_with('>') {
            flush_para(&mut para_buf, &mut out);
            let mut q = Vec::new();
            while i < lines.len() && lines[i].trim_start().starts_with('>') {
                q.push(lines[i].trim_start().trim_start_matches('>').trim_start().to_owned());
                i += 1;
            }
            let count = q.len();
            out.push(PlainBlock::Quote { text: q.join("\n"), lines: count });
            continue;
        }

        if trimmed.is_empty() {
            flush_para(&mut para_buf, &mut out);
        } else {
            para_buf.push(line.to_owned());
        }
        i += 1;
    }
    flush_para(&mut para_buf, &mut out);
    out
}

fn is_timestamped_log(line: &str) -> bool {
    let b = line.as_bytes();
    b.len() >= 9
        && b[0].is_ascii_digit()
        && b[1].is_ascii_digit()
        && b[2] == b':'
        && b[3].is_ascii_digit()
        && b[4].is_ascii_digit()
        && b[5] == b':'
        && b[6].is_ascii_digit()
        && b[7].is_ascii_digit()
        && b[8].is_ascii_whitespace()
}

fn parse_code_line(line: &str) -> CodeLine {
    let trimmed = line.trim();
    let (timestamp, body) =
        if is_timestamped_log(trimmed) { (Some(trimmed[..8].to_owned()), trimmed[8..].trim_start()) } else { (None, line) };
    let lower = body.to_ascii_lowercase();
    let danger = lower.starts_with("failed") || lower.contains("error:") && !body.starts_with("./");
    let muted = lower.contains("exited with code");
    let (highlight_prefix, text) = if body.starts_with("./")
        && let Some((path, rest)) = body.split_once(' ')
    {
        (Some(path.to_owned()), rest.to_owned())
    } else {
        (None, body.to_owned())
    };
    CodeLine { timestamp, text, highlight_prefix, danger, muted }
}

/// Parses body prose into editorial Reading Mode sections (paragraphs, mono headings, italic quotes).
pub fn parse_reading_sections(text: &str) -> Vec<ReadingSection> {
    let mut out = Vec::new();
    for block in text.split("\n\n").map(str::trim).filter(|b| !b.is_empty()) {
        if let Some(rest) = block.strip_prefix("## ").or_else(|| block.strip_prefix("# ")) {
            let (number, title) = split_heading_number(rest.trim());
            out.push(ReadingSection::Heading { number, title });
            continue;
        }
        if block.lines().all(|l| l.trim_start().starts_with('>')) {
            let lines: Vec<&str> = block.lines().map(|l| l.trim_start().trim_start_matches('>').trim()).collect();
            let (quote, attribution) = if lines.len() >= 2 && (lines.last().is_some_and(|l| l.starts_with("-- ") || l.starts_with("- "))) {
                let attr = lines.last().copied().unwrap_or("").trim_start_matches('-').trim().to_owned();
                (lines[..lines.len() - 1].join(" "), Some(attr))
            } else {
                (lines.join(" "), None)
            };
            out.push(ReadingSection::Blockquote { quote, attribution });
            continue;
        }
        out.push(ReadingSection::Paragraph(block.replace('\n', " ")));
    }
    out
}

fn split_heading_number(h: &str) -> (Option<String>, String) {
    if let Some((num, rest)) = h.split_once(" · ")
        && num.len() <= 3
        && num.chars().all(|c| c.is_ascii_digit())
    {
        return (Some(format!("{num} ·")), rest.trim().to_owned());
    }
    (None, h.to_owned())
}

/// Estimates reading time in minutes at 220 words per minute (minimum 1 min).
pub fn estimate_read_minutes(text: &str) -> u32 {
    let words = text.split_whitespace().count();
    ((words as f32) / 220.0).ceil().max(1.0) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folds_trailing_quoted_reply() {
        let body =
            "Thanks Alex, looks good.\n\nOn Thu, Dec 3, Jordan wrote:\n> First quoted line\n> Second quoted line\n> Third quoted line";
        let (vis, quote) = split_quoted_text(body);
        assert_eq!(vis, "Thanks Alex, looks good.");
        let (q, count) = quote.expect("folded quote");
        assert_eq!(count, 4);
        assert!(q.contains("First quoted line"));
    }

    #[test]
    fn parses_inline_code_and_fenced_log_blocks() {
        let body = "Production deployment `#418` failed.\n\n```build.log · commit 8f3a1c2 | exit code 1 · 18.4s\n08:02:11 Creating build...\n08:02:27 Failed to compile.\n08:02:27 ./src/app/page.tsx:42:19 Type error\n```";
        let blocks = parse_plain_blocks(body);
        assert_eq!(blocks.len(), 2);
        match &blocks[0] {
            PlainBlock::Paragraph(spans) => {
                assert!(spans.contains(&InlineSpan::Code("#418".into())));
            }
            _ => panic!("expected paragraph"),
        }
        match &blocks[1] {
            PlainBlock::CodeBlock { header, status, lines } => {
                assert_eq!(header.as_deref(), Some("build.log · commit 8f3a1c2"));
                assert_eq!(status.as_deref(), Some("exit code 1 · 18.4s"));
                assert_eq!(lines.len(), 3);
                assert_eq!(lines[0].timestamp.as_deref(), Some("08:02:11"));
                assert!(lines[1].danger);
                assert_eq!(lines[2].highlight_prefix.as_deref(), Some("./src/app/page.tsx:42:19"));
            }
            _ => panic!("expected code block"),
        }
    }

    #[test]
    fn parses_forwarded_section_into_card() {
        let body = "Mind taking a look?\n\n---------- Forwarded message ---------\nFrom: Deploybot\nDate: Today 8:02\nTo: alerts@harbor.example\nSubject: Deployment failed\n\nType error in page.tsx.";
        let blocks = parse_plain_blocks(body);
        assert_eq!(blocks.len(), 2);
        match &blocks[1] {
            PlainBlock::Forwarded(f) => {
                assert_eq!(f.sender, "Deploybot");
                assert_eq!(f.arrived_at, "alerts@harbor.example");
                assert!(f.preview.contains("Deployment failed"));
            }
            _ => panic!("expected forwarded block"),
        }
    }

    #[test]
    fn reading_mode_sections_and_font_bounds() {
        let mut rm = ReadingMode::from_message(
            "Changelog",
            "Resend",
            "Intro paragraph.\n\n## 01 · Inbound webhooks\n\nBody text.\n\n> \"Cut reply latency in half.\"\n> -- Hannah Brooks",
        );
        assert_eq!(rm.sections.len(), 4);
        assert_eq!(rm.font_size, 19.0);
        rm.increase_font();
        assert_eq!(rm.font_size, 20.0);
        for _ in 0..20 {
            rm.decrease_font();
        }
        assert_eq!(rm.font_size, ReadingMode::MIN_FONT);
    }

    #[test]
    fn partition_earlier_handles_leading_and_middle_unread_and_formats_names_and_dates() {
        use pm_core::{AccountId, Address, Flags, MailboxId, ThreadId};
        let now = 1_796_395_260_i64; // Fri 4 Dec 2026
        let mk = |idx: u32, name: &str, email: &str, days_ago: i64, unread: bool| MessageMeta {
            id: MessageId::new(format!("m-{idx}")),
            account: AccountId::new("a1"),
            mailbox: MailboxId::new("a1/INBOX"),
            uid: idx,
            remote_id: None,
            thread: ThreadId::new("t1"),
            message_id: None,
            in_reply_to: None,
            references: Vec::new(),
            from: Some(Address::new(Some(name), email)),
            to: Vec::new(),
            cc: Vec::new(),
            subject: "Sub".into(),
            snippet: format!("snippet {idx}"),
            date: now - days_ago * 86_400,
            flags: Flags { seen: !unread, ..Flags::default() },
            size: 100,
            has_attachments: false,
        };

        // Same-day collapsed messages collapse date range to a single label; 1 & 2 senders format cleanly.
        let same_day = vec![
            mk(0, "Jordan Lee", "jordan@brightwater.example", 3, false),
            mk(1, "Alex Rivera", "alex@northwind.example", 2, false),
            mk(2, "Mira Santos", "mira@lakeside.example", 2, false),
            mk(3, "Nina Okoro", "nina@harbor.example", 1, false),
        ];
        let p_same = partition_earlier_messages(same_day, &["alex@northwind.example".into()], now, time::UtcOffset::UTC);
        let g_same = p_same.gap.expect("gap");
        assert_eq!(g_same.count, 2);
        assert_eq!(g_same.names, "You, Mira Santos");
        assert_eq!(g_same.dates, "Wed");

        // Leading unread stays before gap (`insert_at = 2`).
        let leading = vec![
            mk(0, "Jordan Lee", "jordan@brightwater.example", 10, false),
            mk(1, "Mira Santos", "mira@lakeside.example", 9, true),
            mk(2, "Sam Okafor", "sam@harbor.example", 8, false),
            mk(3, "Theo Marsh", "theo@cedar.example", 7, false),
            mk(4, "Nina Okoro", "nina@harbor.example", 1, false),
        ];
        let p_lead = partition_earlier_messages(leading, &[], now, time::UtcOffset::UTC);
        let g_lead = p_lead.gap.expect("leading gap");
        assert_eq!(g_lead.insert_at, 2);
        assert_eq!(p_lead.visible.len(), 3);
        assert_eq!(g_lead.count, 2);
        assert_eq!(g_lead.unread_count, 0);
    }

    fn mk_cached_body(id: &str, allow_remote: bool) -> CachedParsedBody {
        CachedParsedBody {
            id: MessageId::new(id),
            allow_remote,
            thread_count: 1,
            merged_cross_account: false,
            body: crate::state::Body {
                id: Some(MessageId::new(id)),
                html: Some(format!("<p>Body {id}</p>")),
                text: Some(format!("Body {id}")),
                blocked_images: usize::from(!allow_remote),
                earlier: Vec::new(),
            },
            collapse_gap: None,
            merged_timeline: Vec::new(),
            attachments: Vec::new(),
            auth: None,
            invite: None,
            blocked_trackers: 0,
            blocked_image_info: Vec::new(),
            bounce: None,
            unsubscribe: None,
        }
    }

    #[test]
    fn parsed_body_cache_lru_caps_at_20_and_promotes_hits() {
        let mut cache = ParsedBodyCache::default();
        for i in 0..25 {
            cache.insert(mk_cached_body(&format!("m-{i}"), false));
        }
        assert_eq!(cache.len(), PARSED_BODY_CACHE_CAP);
        for i in 0..5 {
            assert!(!cache.contains(&MessageId::new(format!("m-{i}"))));
        }
        for i in 5..25 {
            assert!(cache.contains(&MessageId::new(format!("m-{i}"))));
        }

        // Access m-5 so it moves to MRU, then insert m-25: m-6 should evict while m-5 stays.
        assert!(cache.get(&MessageId::new("m-5"), false, 1, false).is_some());
        cache.insert(mk_cached_body("m-25", false));
        assert!(cache.contains(&MessageId::new("m-5")));
        assert!(!cache.contains(&MessageId::new("m-6")));

        // Policy mismatch misses cleanly; reinserting replaces in place without growing len.
        assert!(cache.get(&MessageId::new("m-5"), true, 1, false).is_none());
        cache.insert(mk_cached_body("m-5", true));
        assert_eq!(cache.len(), PARSED_BODY_CACHE_CAP);
        assert!(cache.get(&MessageId::new("m-5"), true, 1, false).is_some());
    }

    #[test]
    fn attachment_byte_cache_lru_caps_at_64_mb_across_50_messages() {
        let mut cache = AttachmentByteCache::default();
        let five_mb = 5 * 1024 * 1024;
        for i in 0..50 {
            let key = (MessageId::new(format!("msg-{i}")), "att-0".to_owned());
            let bytes: Arc<[u8]> = Arc::from(vec![i as u8; five_mb].into_boxed_slice());
            assert!(cache.insert(key, bytes));
            assert!(cache.total_bytes() <= ATTACHMENT_CACHE_MAX_BYTES);
        }
        // 64 MiB / 5 MiB = 12 attachments = 60 MiB resident after viewing 50 messages.
        assert_eq!(cache.len(), 12);
        assert_eq!(cache.total_bytes(), 12 * five_mb);
        assert!(cache.contains_key(&(MessageId::new("msg-49"), "att-0".into())));
        assert!(cache.contains_key(&(MessageId::new("msg-38"), "att-0".into())));
        assert!(!cache.contains_key(&(MessageId::new("msg-37"), "att-0".into())));

        // Promote msg-38 via get, then insert one more 5 MiB attachment -> msg-39 evicts, msg-38 stays.
        assert!(cache.get(&(MessageId::new("msg-38"), "att-0".into())).is_some());
        let extra: Arc<[u8]> = Arc::from(vec![99u8; five_mb].into_boxed_slice());
        assert!(cache.insert((MessageId::new("msg-50"), "att-0".into()), extra));
        assert!(cache.contains_key(&(MessageId::new("msg-38"), "att-0".into())));
        assert!(!cache.contains_key(&(MessageId::new("msg-39"), "att-0".into())));

        // An attachment larger than the 64 MiB cap is rejected without evicting existing entries.
        let huge: Arc<[u8]> = Arc::from(vec![1u8; ATTACHMENT_CACHE_MAX_BYTES + 1].into_boxed_slice());
        let before = cache.len();
        assert!(!cache.insert((MessageId::new("msg-huge"), "att-0".into()), huge));
        assert_eq!(cache.len(), before);
        assert!(cache.total_bytes() <= ATTACHMENT_CACHE_MAX_BYTES);
    }

    #[test]
    fn selection_does_not_materialize_temp_files_or_preload_5mb_attachment_bytes() {
        use base64::Engine as _;
        use pm_core::{Account, AccountId, Address, Flags, Mailbox, MailboxId, MailboxRole, ProviderKind, ThreadId};

        let uniq = pm_crypto::random_token(6).expect("token");
        let dir = std::env::temp_dir().join(format!("penmail-w5-att-test-{uniq}"));
        std::fs::create_dir_all(&dir).expect("mkdir");
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _guard = Cleanup(dir.clone());

        let mut store = pm_store::Store::open(&dir, pm_store::StoreKey::generate().expect("key")).expect("store");
        let acc = Account {
            id: AccountId::new("a1"),
            provider: ProviderKind::Imap,
            email: "alex@northwind.example".into(),
            display_name: Some("Alex Rivera".into()),
            color: 0,
            imap: None,
            aliases: Vec::new(),
            parent: None,
            send_mode: pm_core::SendMode::Unknown,
        };
        store.upsert_account(&acc).expect("acct");
        let mb = Mailbox {
            id: MailboxId::for_remote(&acc.id, "INBOX"),
            account: acc.id.clone(),
            remote_name: "INBOX".into(),
            name: "Inbox".into(),
            role: MailboxRole::Inbox,
            uid_validity: Some(1),
            unread: 1,
            total: 1,
        };
        store.upsert_mailbox(&mb).expect("mb");

        let payload = vec![b'%'; 5 * 1024 * 1024];
        let b64 = base64::engine::general_purpose::STANDARD.encode(&payload);
        let raw = format!(
            "From: Mira Santos <mira@lakeside.example>\r\n\
To: Alex Rivera <alex@northwind.example>\r\n\
Subject: Signed MSA\r\n\
MIME-Version: 1.0\r\n\
Content-Type: multipart/mixed; boundary=\"bnd5\"\r\n\
\r\n\
--bnd5\r\n\
Content-Type: text/plain; charset=utf-8\r\n\
\r\n\
Please find the signed MSA attached.\r\n\
--bnd5\r\n\
Content-Type: application/pdf; name=\"msa-5mb.pdf\"\r\n\
Content-Disposition: attachment; filename=\"msa-5mb.pdf\"\r\n\
Content-Transfer-Encoding: base64\r\n\
\r\n\
{b64}\r\n\
--bnd5--\r\n"
        );
        let msg_id = MessageId::new(format!("w5-5mb-{uniq}"));
        let mut meta = MessageMeta {
            id: msg_id.clone(),
            account: acc.id.clone(),
            mailbox: mb.id.clone(),
            uid: 1,
            remote_id: None,
            thread: ThreadId::new("t-5mb"),
            message_id: Some("<msa-5mb@lakeside.example>".into()),
            in_reply_to: None,
            references: Vec::new(),
            from: Some(Address::new(Some("Mira Santos"), "mira@lakeside.example")),
            to: vec![Address::new(Some("Alex Rivera"), "alex@northwind.example")],
            cc: Vec::new(),
            subject: "Signed MSA".into(),
            snippet: "Please find the signed MSA attached.".into(),
            date: 1_796_395_260,
            flags: Flags::default(),
            size: raw.len() as u32,
            has_attachments: true,
        };
        store.upsert_messages(std::slice::from_mut(&mut meta)).expect("upsert");
        store.put_body(&msg_id, raw.as_bytes(), "Please find the signed MSA attached.").expect("put_body");

        let mut s = crate::state::AppState::new();
        s.accounts = vec![acc];
        s.items = store.list(&pm_store::ListFilter::AllInboxes, 50).expect("list");
        s.selected = Some(0);
        let item = s.items[0].clone();

        // Prepare off-thread style and apply on main thread.
        let prepared = prepare_parsed_body(
            &item,
            raw.as_bytes(),
            false,
            false,
            Vec::new(),
            None,
            Vec::new(),
            Vec::new(),
            &["alex@northwind.example".into()],
            1_796_395_260,
            time::UtcOffset::UTC,
            Vec::new,
        );
        let t0 = std::time::Instant::now();
        s.apply_prepared_body(1, prepared, None);
        let apply_elapsed = t0.elapsed();
        assert!(apply_elapsed.as_millis() < 2, "applying prepared 5 MB attachment message took {apply_elapsed:?}");

        // Attachment metadata is visible, but NO bytes are preloaded into RAM and NO temp file exists.
        assert_eq!(s.reader.attachments.len(), 1);
        let att = s.reader.attachments[0].clone();
        assert_eq!(att.filename, "msa-5mb.pdf");
        assert_eq!(att.size, payload.len() as u64);
        assert!(s.reader.cached_att_bytes.is_empty());
        assert!(s.reader.cached_att_paths.is_empty());
        #[cfg(target_os = "macos")]
        {
            let expected_tmp = crate::macos::quicklook::temp_path(msg_id.as_str(), &att.id, &att.safe_filename());
            assert!(!expected_tmp.exists(), "temp file must not exist on selection");

            // Load into the 64 MiB LRU on demand (e.g. Quick Look / drag) and verify lazy temp creation.
            let loaded = load_attachment_bytes_from_store(&store, &msg_id, &att).expect("extract from raw body");
            assert_eq!(loaded.len(), payload.len());
            s.cache_attachment_bytes(&msg_id, &att, Arc::from(loaded.into_boxed_slice()));
            assert!(!expected_tmp.exists(), "caching bytes in LRU must not write a temp file");

            let drag = s.drag_out_attachment(&msg_id, &att.id);
            assert!(drag.is_some(), "drag_out_attachment materializes lazily");
            assert!(expected_tmp.exists(), "temp file exists after drag");
            let _ = std::fs::remove_file(&expected_tmp);
            if let Some(parent) = expected_tmp.parent() {
                let _ = std::fs::remove_dir(parent);
            }
        }
    }

    #[test]
    fn stale_out_of_order_prepared_body_does_not_clobber_newer_policy_or_lru() {
        use pm_core::{AccountId, Address, Flags, MailboxId, ThreadId};

        let id = MessageId::new("m-race");
        let item = pm_store::ListItem {
            meta: MessageMeta {
                id: id.clone(),
                account: AccountId::new("a1"),
                mailbox: MailboxId::new("a1/INBOX"),
                uid: 1,
                remote_id: None,
                thread: ThreadId::new("t-race"),
                message_id: None,
                in_reply_to: None,
                references: Vec::new(),
                from: Some(Address::new(Some("Mira Santos"), "mira@lakeside.example")),
                to: Vec::new(),
                cc: Vec::new(),
                subject: "Race".into(),
                snippet: "Race".into(),
                date: 1_796_395_260,
                flags: Flags::default(),
                size: 128,
                has_attachments: false,
            },
            account_color: 0,
            account_email: "alex@northwind.example".into(),
            thread_count: 1,
        };

        let mut s = crate::state::AppState::new();
        s.items = vec![item];
        s.selected = Some(0);
        // Simulate: seq 1 started with allow_remote=false, then user clicked "Load images" -> seq 2.
        s.reader.remote_images_loaded.insert(id.clone());
        s.reader.load_seq = 2;

        // Seq 2 finishes first with remote images allowed.
        s.apply_prepared_body(2, mk_cached_body("m-race", true), None);
        assert_eq!(s.body.blocked_images, 0);
        assert!(s.reader.body_cache.get(&id, true, 1, false).is_some());

        // Stale seq 1 arrives late with allow_remote=false: must NOT overwrite UI or LRU.
        s.apply_prepared_body(1, mk_cached_body("m-race", false), None);
        assert_eq!(s.body.blocked_images, 0);
        assert!(s.reader.body_cache.get(&id, true, 1, false).is_some());
        assert!(s.reader.body_cache.get(&id, false, 1, false).is_none());
    }
}
