//! Package B reader state: thread expand/collapse, quote folding, attachments, Quick Look,
//! Reading Mode, SPF/DKIM/DMARC auth badges, ICS calendar invites, and remote image controls.
//!
//! Kept in its own module and attached to `AppState` as a single `pub reader: ReaderState` field
//! so merges across parallel packages stay minimal and clean.
#![allow(dead_code)]

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use pm_core::{Attachment, AuthResults, CalendarInvite, MessageId, RsvpStatus};
use pm_render::BlockedImage;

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

/// A collapsed middle gap in a long thread (e.g. `"2 earlier messages collapsed · You, Casey Morales"`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CollapseGap {
    pub count: usize,
    pub names: String,
    pub dates: String,
    pub messages: Vec<pm_core::MessageMeta>,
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
    pub cached_att_paths: HashMap<(MessageId, String), PathBuf>,
    pub cached_att_bytes: HashMap<(MessageId, String), Vec<u8>>,
    pub loading_attachments: HashSet<String>,
    /// Tracks whether the currently loaded WKWebView document had remote images allowed.
    pub shown_allow_remote: bool,
    /// Measured natural content height (pt) of the live HTML email loaded in WKWebView.
    pub html_content_height: Option<f32>,

    /// Hook for Package I (`reading-07` on-device summary card).
    pub summary_slot: Option<SummarySlot>,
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
        self.loading_attachments.clear();
        self.shown_allow_remote = false;
        self.html_content_height = None;
        self.summary_slot = None;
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
        && s.reader.html_preview.is_none()
        && s.body.html.is_some()
}

/// Extracts the sender's domain (e.g. `"stripe.com"` from `"notifications@stripe.com"`).
pub fn sender_domain(email: &str) -> Option<String> {
    let (_, domain) = email.trim().rsplit_once('@')?;
    let domain = domain.trim().to_ascii_lowercase();
    (!domain.is_empty()).then_some(domain)
}

/// Renders a raw message source into [`crate::state::Body`] plus tracker/blocked-image telemetry.
pub fn render_body_for_reader(
    id: &MessageId,
    raw: &[u8],
    allow_remote: bool,
    mime_parts: &[(Attachment, Vec<u8>)],
) -> (crate::state::Body, usize, Vec<BlockedImage>) {
    let parsed = pm_sync::parse::body(raw);
    let (html, blocked_images, blocked_trackers, blocked_info) = match &parsed.html {
        Some(h) => {
            let resolved = pm_sync::parse::resolve_cid_images(h, mime_parts);
            let opts = if allow_remote { pm_render::Options::allow_remote() } else { pm_render::Options::default() };
            let s = pm_render::sanitize(&resolved, opts);
            // The fragment: the reader wraps it per theme (and remote-image policy) when it loads.
            let blocked = s.blocked_content_images();
            (Some(s.html), blocked, s.blocked_trackers, s.blocked_image_info)
        }
        None => (None, 0, 0, Vec::new()),
    };
    let body = crate::state::Body { id: Some(id.clone()), html, text: Some(parsed.text), blocked_images, earlier: Vec::new() };
    (body, blocked_trackers, blocked_info)
}

impl crate::state::AppState {
    /// Populates `self.body` and `self.reader` for `item` from `store` and optional raw RFC 5322 bytes.
    pub fn sync_reader_for_store(&mut self, store: &pm_store::Store, item: &pm_store::ListItem, raw: Option<&[u8]>) {
        self.reader.reset_for_message();
        self.reader.remote_image_allowlist = store.remote_image_allowlist().unwrap_or_default().into_iter().collect();

        let earlier: Vec<_> = store
            .thread(&item.meta.thread)
            .unwrap_or_default()
            .into_iter()
            .filter(|m| m.id != item.meta.id && m.date <= item.meta.date)
            .collect();

        let mut attachments = store.attachments(&item.meta.id).unwrap_or_default();
        let mut auth = store.auth_results(&item.meta.id).ok().flatten();
        let mut mime_parts = Vec::new();
        if let Some(bytes) = raw {
            mime_parts = pm_sync::parse::attachments(&item.meta.id, bytes);
            if attachments.is_empty() && !mime_parts.is_empty() {
                attachments = mime_parts.iter().map(|(a, _)| a.clone()).collect();
            }
            if auth.is_none() {
                auth = pm_sync::parse::parse(bytes).auth_results;
            }
            self.reader.invite = pm_sync::parse::calendar_invite(bytes);
        }

        // Materialize cached attachment bytes for Quick Look, Share, and Finder drag-out.
        for att in &attachments {
            let cached = store
                .attachment_bytes(&item.meta.id, &att.id)
                .ok()
                .flatten()
                .or_else(|| mime_parts.iter().find(|(a, _)| a.id == att.id || a.filename == att.filename).map(|(_, b)| b.clone()));
            if let Some(bytes) = cached {
                self.cache_attachment_bytes(&item.meta.id, att, bytes);
            }
        }
        self.reader.attachments = attachments;
        self.reader.auth = auth.as_deref().map(AuthResults::parse).filter(|a| !a.is_empty());

        let from_email = item.meta.from.as_ref().map(|f| f.email.as_str()).unwrap_or("");
        let allow_remote = self.reader.remote_images_allowed_for(&item.meta.id, from_email);

        match raw {
            Some(bytes) => {
                let (mut body, trackers, blocked_info) = render_body_for_reader(&item.meta.id, bytes, allow_remote, &mime_parts);
                body.earlier = earlier;
                self.body = body;
                self.reader.blocked_trackers = trackers;
                self.reader.blocked_image_info = blocked_info;
            }
            None => {
                self.body = crate::state::Body { id: Some(item.meta.id.clone()), earlier, ..crate::state::Body::default() };
                if let Some(account) = self.account(&item.meta.account).cloned() {
                    crate::worker::load_body(account, item.meta.clone());
                }
            }
        }
    }

    fn cache_attachment_bytes(&mut self, msg_id: &MessageId, att: &Attachment, bytes: Vec<u8>) {
        let key = (msg_id.clone(), att.id.clone());
        #[cfg(target_os = "macos")]
        if let Ok(path) = crate::macos::quicklook::materialize_temp(msg_id.as_str(), &att.id, &att.safe_filename(), &bytes) {
            self.reader.cached_att_paths.insert(key.clone(), path);
        }
        self.reader.cached_att_bytes.insert(key, bytes);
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
        if !self.sample
            && let Some(store) = crate::worker::ctx().and_then(|c| crate::worker::open_store(&c))
            && let Ok(Some(raw)) = store.body(id)
        {
            let parsed = pm_sync::parse::body(&raw);
            if !parsed.text.trim().is_empty() {
                self.reader.expanded_bodies.insert(id.clone(), parsed.text);
                return;
            }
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
        let Some(store) = crate::worker::ctx().and_then(|c| crate::worker::open_store(&c)) else { return };
        if let Ok(Some(raw)) = store.body(&item.meta.id) {
            let mime_parts = pm_sync::parse::attachments(&item.meta.id, &raw);
            let earlier = self.body.earlier.clone();
            let (mut body, trackers, blocked_info) = render_body_for_reader(&item.meta.id, &raw, true, &mime_parts);
            body.earlier = earlier;
            self.body = body;
            self.reader.blocked_trackers = trackers;
            self.reader.blocked_image_info = blocked_info;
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

    /// Triggers background fetch of an attachment's bytes when not yet cached locally.
    pub fn ensure_attachment_cached(&mut self, att: &Attachment) {
        if self.sample {
            return;
        }
        let key = (att.message.clone(), att.id.clone());
        if self.reader.cached_att_bytes.contains_key(&key) || self.reader.loading_attachments.contains(&att.id) {
            return;
        }
        if let Some(store) = crate::worker::ctx().and_then(|c| crate::worker::open_store(&c))
            && let Ok(Some(bytes)) = store.attachment_bytes(&att.message, &att.id)
        {
            self.cache_attachment_bytes(&att.message, att, bytes);
            return;
        }
        let Some(item) = self.selected_item().cloned() else { return };
        let Some(account) = self.account(&item.meta.account).cloned() else { return };
        self.reader.loading_attachments.insert(att.id.clone());
        crate::worker::fetch_attachment(account, item.meta, att.clone());
    }

    /// Called by the worker once an attachment's bytes are fetched and sealed in the store.
    pub fn attachment_loaded(&mut self, msg_id: &MessageId, att_id: &str, bytes: Vec<u8>) {
        self.reader.loading_attachments.remove(att_id);
        if let Some(att) = self.reader.attachments.iter().find(|a| &a.message == msg_id && a.id == att_id).cloned() {
            self.cache_attachment_bytes(msg_id, &att, bytes);
        }
    }

    /// Opens the native macOS `QLPreviewPanel` for the currently cached attachments at `idx`.
    pub fn open_native_quick_look(&mut self, idx: usize) {
        let files: Vec<Attachment> = self.reader.file_attachments().into_iter().cloned().collect();
        if files.is_empty() {
            return;
        }
        let idx = idx.min(files.len() - 1);
        let paths: Vec<PathBuf> =
            files.iter().filter_map(|a| self.reader.cached_att_paths.get(&(a.message.clone(), a.id.clone())).cloned()).collect();
        #[cfg(target_os = "macos")]
        if !paths.is_empty() && crate::macos::quicklook::show(&paths, idx) {
            return;
        }
        self.open_quick_look(idx);
    }

    /// Opens attachment `idx` in macOS Preview (or its default handler via NSWorkspace).
    pub fn open_attachment_in_preview(&mut self, idx: usize) {
        let files: Vec<Attachment> = self.reader.file_attachments().into_iter().cloned().collect();
        let Some(att) = files.get(idx).cloned() else { return };
        if self.sample {
            self.notice = Some((format!("Opened {} in Preview", att.filename), false));
            return;
        }
        self.ensure_attachment_cached(&att);
        #[cfg(target_os = "macos")]
        if let Some(path) = self.reader.cached_att_paths.get(&(att.message.clone(), att.id.clone()))
            && crate::macos::quicklook::open_file(path)
        {
            self.notice = Some((format!("Opened {}", att.filename), false));
            return;
        }
        self.notice = Some((format!("Fetching {}…", att.filename), false));
    }

    /// Builds a [`rune::DragItem`] for Finder drag-out from a cached/materialized attachment tile.
    pub fn drag_out_attachment(&self, msg_id: &MessageId, att_id: &str) -> Option<rune::DragItem> {
        let path = self.reader.cached_att_paths.get(&(msg_id.clone(), att_id.to_owned()))?;
        if path.exists() {
            return Some(rune::DragItem::new().file(path.clone()));
        }
        None
    }

    /// Opens the native Save panel to save attachment `idx` to disk.
    pub fn save_attachment(&mut self, idx: usize, tx: &mut rune::Tx) {
        let files: Vec<Attachment> = self.reader.file_attachments().into_iter().cloned().collect();
        let Some(att) = files.get(idx).cloned() else { return };
        let key = (att.message.clone(), att.id.clone());
        let bytes = self.reader.cached_att_bytes.get(&key).cloned().unwrap_or_else(|| {
            if self.sample {
                format!("Sample attachment: {} ({})\n", att.filename, pm_core::format_size(att.size)).into_bytes()
            } else {
                Vec::new()
            }
        });
        if bytes.is_empty() && !self.sample {
            self.ensure_attachment_cached(&att);
            self.notice = Some((format!("Fetching {}… try Download again in a moment", att.filename), false));
            return;
        }
        let name = att.safe_filename();
        let opts = rune::FileDialogOptions {
            title: "Save attachment".into(),
            file_name: Some(name.clone()),
            ..rune::FileDialogOptions::default()
        };
        tx.save_file(opts, move |s: &mut crate::state::AppState, res, _| match res {
            Ok(Some(path)) => match std::fs::write(&path, &bytes) {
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
            let key = (att.message.clone(), att.id.clone());
            if let Some(b) = self.reader.cached_att_bytes.get(&key) {
                payloads.push((att.safe_filename(), b.clone()));
            } else if self.sample {
                payloads.push((
                    att.safe_filename(),
                    format!("Sample attachment: {} ({})\n", att.filename, pm_core::format_size(att.size)).into_bytes(),
                ));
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
                    if std::fs::write(dir.join(name), bytes).is_ok() {
                        saved += 1;
                    }
                }
                s.notice = Some((format!("Saved {saved} attachment{}", if saved == 1 { "" } else { "s" }), false));
            }
            Ok(None) => {}
            Err(e) => s.notice = Some((format!("Couldn't pick folder: {e}"), true)),
        });
    }

    /// Opens the macOS Share sheet anchored to `anchor` for attachment `idx`.
    pub fn share_attachment(&mut self, idx: usize, anchor: &str, tx: &mut rune::Tx) {
        let files: Vec<Attachment> = self.reader.file_attachments().into_iter().cloned().collect();
        let Some(att) = files.get(idx).cloned() else { return };
        let key = (att.message.clone(), att.id.clone());
        let mut path = self.reader.cached_att_paths.get(&key).cloned();
        #[cfg(target_os = "macos")]
        if path.is_none() && self.sample {
            let bytes = format!("Sample attachment: {}\n", att.filename).into_bytes();
            if let Ok(p) = crate::macos::quicklook::materialize_temp(att.message.as_str(), &att.id, &att.safe_filename(), &bytes) {
                self.reader.cached_att_paths.insert(key, p.clone());
                path = Some(p);
            }
        }
        let Some(path) = path else {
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
}
