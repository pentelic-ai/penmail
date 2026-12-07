//! The compose window and docked inline reply state machine:
//! - separate compose window, docked inline reply/forward, focus mode, and minimized draft pills;
//! - recipient chips with external-domain tagging and local contact autocomplete;
//! - outgoing attachments and file drop;
//! - Markdown mode with formatting bar and live preview;
//! - Plus templates with `;` trigger, `{{variable}}` autofill and Tab navigation;
//! - Plus schedule-send calendar and local recipient-online suggestion;
//! - full send-state machine (idle, sending, sent, offline queued, scheduled, failed with retry/re-auth)
//!   and configurable undo-send delay (10 s default).

use pm_core::compose::{
    FormatAction, apply_format, email_domain, fill_template, format_bytes, forward_block, forward_subject, is_external, mime_for_filename,
    next_template_var, parse_addresses, quote, reply_all_recipients, reply_recipients, reply_references, reply_subject, word_stats,
};
use pm_core::{
    Account, AccountId, Address, Contact, Draft, DraftAttachment, DraftKind, DraftState, Identity, MessageMeta, ProviderKind, Template,
};
use rune::TextEdit;
use time::{Date, Duration, Month, OffsetDateTime, Time, UtcOffset, Weekday};

/// Default undo-send delay in seconds (lead decision 2: 10 s default, configurable Off/5/10/20/30).
pub const UNDO_SECS: i64 = 10;

/// Allowed undo-send delay presets in seconds (0 = Off).
pub const UNDO_SEND_CHOICES: [u16; 5] = [0, 5, 10, 20, 30];

/// Parses the stored `pref.undo_send_secs` value, defaulting to 10 s.
pub fn parse_undo_secs(raw: Option<&str>) -> u16 {
    let Some(v) = raw.and_then(|s| s.trim().parse::<u16>().ok()) else {
        return UNDO_SECS as u16;
    };
    if UNDO_SEND_CHOICES.contains(&v) { v } else { UNDO_SECS as u16 }
}

/// One address the From picker offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FromChoice {
    pub account: AccountId,
    pub address: Address,
    pub color: u8,
    /// Where it lives ("IMAP · imap.fernhill.example"), for the picker.
    pub detail: String,
    /// Provider display label ("Microsoft 365", "Resend Inboxes", "Fastmail · IMAP", "iCloud").
    pub provider_label: String,
    pub provider_kind: ProviderKind,
    /// Short signature label (e.g. "Northwind", "Billing").
    pub sig_label: String,
    /// Custom signature body from Identity (populated by Settings -> Signatures), if set.
    pub signature: Option<String>,
    /// True when this choice belongs to a Microsoft 365 shared mailbox child.
    pub is_shared: bool,
    /// Sending right for shared mailboxes (`Unknown`, `SendAs`, `OnBehalf`, `None`).
    pub send_mode: pm_core::SendMode,
    /// Owning parent account for a shared mailbox, when applicable.
    pub parent_account: Option<AccountId>,
    pub parent_email: Option<String>,
    pub parent_name: Option<String>,
}

/// A committed recipient chip in To / Cc / Bcc.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecipientChip {
    pub address: Address,
    pub external: bool,
}

impl RecipientChip {
    pub fn new(address: Address, sender_email: &str) -> Self {
        let external = is_external(sender_email, &address.email);
        Self { address, external }
    }
}

/// Which recipient row is active.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RecipientField {
    To,
    Cc,
    Bcc,
}

impl RecipientField {
    pub const fn key(self) -> &'static str {
        match self {
            Self::To => "to",
            Self::Cc => "cc",
            Self::Bcc => "bcc",
        }
    }
}

/// Where a compose draft is displayed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ComposeSurface {
    /// Separate floating / secondary native macOS window (`compose-01`..`compose-05`).
    Window,
    /// Docked inline reply or forward inside the reading pane (`reading-02`..`reading-04`).
    Inline,
    /// Full-window distraction-free focus mode (`compose-07`).
    Focus,
}

/// Full send-state machine (`compose-06`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SendState {
    Idle,
    Sending,
    Sent,
    OfflineQueued,
    Scheduled { at: i64 },
    Failed { message: String, code: Option<String>, is_auth: bool },
}

impl SendState {
    /// Classifies a send error into calm plain language so auth failures offer a one-click Reconnect action alongside Retry.
    pub fn failed_from_error(_from: &str, err: &str) -> Self {
        let friendly = crate::system::friendly_provider_error(None, err);
        Self::Failed { message: friendly.summary, code: friendly.code, is_auth: friendly.reconnect }
    }
}

/// One autocomplete suggestion with the identity it was last contacted through.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContactSuggestion {
    pub account: AccountId,
    pub from_email: String,
    pub from_color: u8,
    pub provider: String,
    pub contact: Contact,
}

/// Active recipient autocomplete dropdown state (`compose-02`).
#[derive(Clone, Debug)]
pub struct AutocompleteState {
    pub field: RecipientField,
    pub query: String,
    pub selected: usize,
    pub suggestions: Vec<ContactSuggestion>,
}

/// Local-history "when recipient is usually online" schedule suggestion (`compose-04`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SmartSchedule {
    pub first_name: String,
    pub their_time: String,
    pub local_note: String,
    pub tz_note: String,
    pub at: i64,
}

/// Interactive 2-column schedule-send calendar state (`compose-04`).
#[derive(Clone, Debug)]
pub struct SchedulePicker {
    pub year: i32,
    pub month: u8,
    pub day: u8,
    pub hour_12: u8,
    pub minute: u8,
    pub pm: bool,
    pub time_input: TextEdit,
    pub smart_selected: bool,
    pub smart: Option<SmartSchedule>,
    pub tz_name: String,
    pub tz_short: String,
}

impl SchedulePicker {
    /// Initializes the calendar to Monday 9:00 AM (or smart suggestion when available).
    pub fn from_now(now: i64, offset: UtcOffset, recipient_name: Option<&str>, typical_utc_hour: Option<u8>) -> Self {
        let local = OffsetDateTime::from_unix_timestamp(now).unwrap_or(OffsetDateTime::UNIX_EPOCH).to_offset(offset);
        let tz_short = offset_short_name(offset);
        let tz_name = offset_iana_name(offset);
        let days_to_mon = (7 - local.weekday().number_days_from_monday() as i64).rem_euclid(7);
        let default_date = local.date() + Duration::days(if days_to_mon == 0 { 7 } else { days_to_mon });

        let smart = recipient_name.and_then(|first| {
            let utc_h = typical_utc_hour?;
            // Target the next business day at the recipient's typical send hour (+30m mid-window).
            let target_date = next_workday(local.date());
            let utc_dt = target_date.with_hms(utc_h % 24, 30, 0).ok()?.assume_utc();
            let loc_dt = utc_dt.to_offset(offset);
            let at = loc_dt.unix_timestamp();
            if at <= now + 60 {
                return None;
            }
            let (h12, pm) = to_12h(loc_dt.hour());
            let (rec_h12, rec_pm) = to_12h(loc_dt.hour().saturating_sub(1));
            Some(SmartSchedule {
                first_name: first.to_owned(),
                their_time: format!("{rec_h12}:30 {} their time", if rec_pm { "PM" } else { "AM" }),
                local_note: format!("{h12}:30 {} {tz_short}", if pm { "PM" } else { "AM" }),
                tz_note: format!("{tz_short} ({})", offset_utc_label(offset)),
                at,
            })
        });

        let (sel_date, h, m, pm, smart_selected) = if let Some(s) = &smart {
            let dt = OffsetDateTime::from_unix_timestamp(s.at).unwrap_or(local).to_offset(offset);
            let (h12, is_pm) = to_12h(dt.hour());
            (dt.date(), h12, dt.minute(), is_pm, true)
        } else {
            (default_date, 9, 0, false, false)
        };

        Self {
            year: sel_date.year(),
            month: sel_date.month() as u8,
            day: sel_date.day(),
            hour_12: h,
            minute: m,
            pm,
            time_input: TextEdit::new(format!("{h}:{m:02}")),
            smart_selected,
            smart,
            tz_name,
            tz_short,
        }
    }

    pub fn prev_month(&mut self) {
        if self.month == 1 {
            self.month = 12;
            self.year -= 1;
        } else {
            self.month -= 1;
        }
        self.day = self.day.min(days_in_month(self.year, self.month));
        self.smart_selected = false;
    }

    pub fn next_month(&mut self) {
        if self.month == 12 {
            self.month = 1;
            self.year += 1;
        } else {
            self.month += 1;
        }
        self.day = self.day.min(days_in_month(self.year, self.month));
        self.smart_selected = false;
    }

    pub fn select_day(&mut self, year: i32, month: u8, day: u8) {
        self.year = year;
        self.month = month;
        self.day = day;
        self.smart_selected = false;
    }

    pub fn select_smart(&mut self, offset: UtcOffset) {
        if let Some(s) = &self.smart
            && let Ok(dt) = OffsetDateTime::from_unix_timestamp(s.at)
        {
            let dt = dt.to_offset(offset);
            self.year = dt.year();
            self.month = dt.month() as u8;
            self.day = dt.day();
            let (h12, is_pm) = to_12h(dt.hour());
            self.hour_12 = h12;
            self.minute = dt.minute();
            self.pm = is_pm;
            self.time_input = TextEdit::new(format!("{h12}:{:02}", self.minute));
            self.smart_selected = true;
        }
    }

    pub fn sync_time_from_input(&mut self) {
        let t = self.time_input.text.trim();
        let parts: Vec<&str> = t.split(':').collect();
        if parts.len() == 2
            && let (Ok(h), Ok(m)) = (parts[0].trim().parse::<u8>(), parts[1].trim().parse::<u8>())
            && (1..=12).contains(&h)
            && m < 60
        {
            self.hour_12 = h;
            self.minute = m;
            self.smart_selected = false;
        }
    }

    pub fn selected_timestamp(&self, offset: UtcOffset) -> Option<i64> {
        let month = Month::try_from(self.month).ok()?;
        let date = Date::from_calendar_date(self.year, month, self.day).ok()?;
        let hour_24 = match (self.hour_12, self.pm) {
            (12, false) => 0,
            (12, true) => 12,
            (h, false) => h % 12,
            (h, true) => (h % 12) + 12,
        };
        let t = Time::from_hms(hour_24, self.minute, 0).ok()?;
        Some(date.with_time(t).assume_offset(offset).unix_timestamp())
    }

    pub fn month_label(&self) -> String {
        let name = Month::try_from(self.month).map(|m| m.to_string()).unwrap_or_default();
        format!("{name} {}", self.year)
    }

    pub fn header_summary(&self) -> String {
        let wd = Month::try_from(self.month)
            .ok()
            .and_then(|m| Date::from_calendar_date(self.year, m, self.day).ok())
            .map(|d| d.weekday().to_string()[..3].to_owned())
            .unwrap_or_default();
        let mon = Month::try_from(self.month).map(|m| m.to_string()[..3].to_owned()).unwrap_or_default();
        let ap = if self.pm { "PM" } else { "AM" };
        format!("{wd} {mon} {} · {}:{:02} {ap} {}", self.day, self.hour_12, self.minute, self.tz_short)
    }

    /// Returns 35 (or 42) cells `(year, month, day, in_current_month)` starting on Sunday.
    pub fn calendar_cells(&self) -> Vec<(i32, u8, u8, bool)> {
        let Ok(month) = Month::try_from(self.month) else { return Vec::new() };
        let Ok(first) = Date::from_calendar_date(self.year, month, 1) else { return Vec::new() };
        let lead = first.weekday().number_days_from_sunday() as usize;
        let dim = days_in_month(self.year, self.month) as usize;
        let total = if lead + dim > 35 { 42 } else { 35 };
        let mut cells = Vec::with_capacity(total);
        let start = first - Duration::days(lead as i64);
        for k in 0..total {
            let d = start + Duration::days(k as i64);
            cells.push((d.year(), d.month() as u8, d.day(), d.month() as u8 == self.month && d.year() == self.year));
        }
        cells
    }
}

fn next_workday(d: Date) -> Date {
    let mut next = d + Duration::days(1);
    while matches!(next.weekday(), Weekday::Saturday | Weekday::Sunday) {
        next += Duration::days(1);
    }
    next
}

fn to_12h(hour_24: u8) -> (u8, bool) {
    match hour_24 % 24 {
        0 => (12, false),
        1..=11 => (hour_24, false),
        12 => (12, true),
        h => (h - 12, true),
    }
}

pub fn days_in_month(year: i32, month: u8) -> u8 {
    let Ok(m) = Month::try_from(month) else { return 30 };
    m.length(year)
}

fn offset_short_name(offset: UtcOffset) -> String {
    match offset.whole_hours() {
        -5 => "EST".into(),
        -4 => "EDT".into(),
        -6 => "CST".into(),
        -7 => "MST".into(),
        -8 => "PST".into(),
        0 => "UTC".into(),
        h if h > 0 => format!("UTC+{h}"),
        h => format!("UTC{h}"),
    }
}

fn offset_utc_label(offset: UtcOffset) -> String {
    let h = offset.whole_hours();
    if h >= 0 { format!("UTC+{h}") } else { format!("UTC{h}") }
}

fn offset_iana_name(offset: UtcOffset) -> String {
    match offset.whole_hours() {
        -5 | -4 => "America/New_York".into(),
        -6 => "America/Chicago".into(),
        -7 => "America/Denver".into(),
        -8 => "America/Los_Angeles".into(),
        0 => "UTC".into(),
        _ => format!("Local ({})", offset_utc_label(offset)),
    }
}

/// Templates palette and inline manager (`compose-05`, Plus).
#[derive(Clone, Debug)]
pub struct TemplatePicker {
    pub open: bool,
    pub query: TextEdit,
    pub selected: usize,
    pub managing: bool,
    pub edit_id: Option<String>,
    pub edit_title: TextEdit,
    pub edit_shortcut: TextEdit,
    pub edit_body: TextEdit,
    /// Byte offset of the `;` trigger character in `Compose::body`, if opened by typing `;`.
    pub trigger_byte: Option<usize>,
}

impl Default for TemplatePicker {
    fn default() -> Self {
        Self {
            open: false,
            query: TextEdit::new(""),
            selected: 0,
            managing: false,
            edit_id: None,
            edit_title: TextEdit::new(""),
            edit_shortcut: TextEdit::new(";"),
            edit_body: TextEdit::new("").with_return_inserts_newline(true),
            trigger_byte: None,
        }
    }
}

/// Collapsed forwarded message excerpt shown inside the docked forward composer (`reading-04`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForwardedExcerpt {
    pub sender: String,
    pub time: String,
    pub arrived_at: String,
    pub account_color: u8,
    pub summary: String,
    pub full_block: String,
    pub expanded: bool,
}

/// A lifted, fading inline reply card shown right after ⌘↵ (`reading-03`).
#[derive(Clone, Debug)]
pub struct SendingInline {
    pub from_email: String,
    pub from_color: u8,
    pub to_summary: String,
    pub body_preview: String,
    pub sig_title: Option<String>,
    pub sig_detail: Option<String>,
    pub attachments: Vec<DraftAttachment>,
    pub undo_secs: u16,
    pub source: Option<pm_core::MessageId>,
}

/// The compose window or docked inline reply composer.
#[derive(Clone, Debug)]
pub struct Compose {
    pub id: String,
    pub kind: DraftKind,
    pub surface: ComposeSurface,
    pub choices: Vec<FromChoice>,
    /// Index into `choices`.
    pub from: usize,
    /// True once the person explicitly chose From (prevents autocomplete auto-switch).
    pub from_pinned: bool,
    /// Hint shown on the right of the From row ("Last used with brightwater.example").
    pub from_hint: Option<String>,
    /// The address the thread was received on, when this answers one ("Received here").
    pub received_on: Option<String>,
    pub from_open: bool,
    /// Committed recipient chips per field.
    pub to_chips: Vec<RecipientChip>,
    pub cc_chips: Vec<RecipientChip>,
    pub bcc_chips: Vec<RecipientChip>,
    /// Currently hovered or keyboard-selected chip (shows email address on hover).
    pub highlighted_chip: Option<(RecipientField, usize)>,
    /// Live uncommitted text inputs for To, Cc, Bcc.
    pub to: TextEdit,
    pub cc: TextEdit,
    pub bcc: TextEdit,
    pub show_cc: bool,
    pub show_bcc: bool,
    pub subject: TextEdit,
    pub body: TextEdit,
    /// Markdown authoring mode (⌘⇧M) + live side-by-side preview toggle.
    pub markdown: bool,
    pub live_preview: bool,
    /// Whether the inline reply formatting bar is expanded.
    pub show_format_bar: bool,
    /// Queued outgoing file attachments.
    pub attachments: Vec<DraftAttachment>,
    /// True while dragging OS files over the compose drop zone.
    pub drop_hover: bool,
    pub in_reply_to: Option<String>,
    pub references: Vec<String>,
    pub source: Option<pm_core::MessageId>,
    /// Cached source message metadata so Reply / Reply all / Forward mode tabs switch seamlessly.
    pub source_meta: Option<MessageMeta>,
    pub source_body: String,
    pub source_when: String,
    pub forwarded: Option<ForwardedExcerpt>,
    pub error: Option<String>,
    /// Full send-state machine for the bottom bar (`compose-06`).
    pub send_state: SendState,
    /// What was last written to the store, to skip saves with nothing new.
    pub saved: Option<String>,
    pub saved_at: Option<i64>,
    /// The schedule-send calendar popover is open (Plus, `compose-04`).
    pub later_open: bool,
    /// Which way the From address last rolled: 1 to a later identity, −1 to an earlier one.
    pub from_dir: i8,
    /// Reopened by undo send: the window rewinds into place with a "draft restored" chip,
    /// shown until the draft is edited (this is its fingerprint then).
    pub restored: Option<String>,
    /// Follow-up reminder if no reply in N days (Plus, lead decision 6).
    pub follow_up_days: Option<u32>,
    /// The follow-up reminder picker is open.
    pub follow_up_open: bool,
    pub schedule: SchedulePicker,
    /// The `;` templates palette (Plus, `compose-05`).
    pub templates: TemplatePicker,
    /// Recipient autocomplete dropdown (`compose-02`).
    pub autocomplete: Option<AutocompleteState>,
    /// Last typed `(field, query)` synced into `autocomplete`, so dismissing keeps it closed until edited.
    pub autocomplete_synced: Option<(RecipientField, String)>,
    /// Signature dropdown and enabled state.
    pub sig_open: bool,
    pub sig_enabled: bool,
    /// True when this compose is hosted in a separate native macOS secondary window (`SharedWindowSpec`).
    pub window_detached: bool,
}

/// A sent message inside its undo window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pending {
    pub draft: String,
    pub from: String,
    /// Unix seconds when it goes out.
    pub send_at: i64,
    /// Configured undo window length in seconds (for draining hairline calculation).
    pub duration: i64,
    /// Source message replied to, if any.
    pub source: Option<pm_core::MessageId>,
}

/// What the status toast shows after a send.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Sent { from: String },
    Failed { from: String, error: String },
}

impl Compose {
    fn blank(choices: Vec<FromChoice>, from: usize, kind: DraftKind, surface: ComposeSurface) -> Self {
        Self {
            id: new_id(),
            kind,
            surface,
            choices,
            from,
            from_pinned: false,
            from_hint: None,
            received_on: None,
            from_open: false,
            from_dir: 0,
            restored: None,
            follow_up_days: None,
            follow_up_open: false,
            to_chips: Vec::new(),
            cc_chips: Vec::new(),
            bcc_chips: Vec::new(),
            highlighted_chip: None,
            to: TextEdit::new(""),
            cc: TextEdit::new(""),
            bcc: TextEdit::new(""),
            show_cc: false,
            show_bcc: false,
            subject: TextEdit::new(""),
            body: TextEdit::new("").with_return_inserts_newline(true),
            markdown: false,
            live_preview: true,
            show_format_bar: false,
            attachments: Vec::new(),
            drop_hover: false,
            in_reply_to: None,
            references: Vec::new(),
            source: None,
            source_meta: None,
            source_body: String::new(),
            source_when: String::new(),
            forwarded: None,
            error: None,
            send_state: SendState::Idle,
            saved: None,
            saved_at: None,
            later_open: false,
            schedule: SchedulePicker::from_now(now(), crate::snooze::local_offset(), None, None),
            templates: TemplatePicker::default(),
            autocomplete: None,
            autocomplete_synced: None,
            sig_open: false,
            sig_enabled: true,
            window_detached: false,
        }
    }

    /// A new message from the account the person is looking at (or the first one).
    pub fn new_message(choices: Vec<FromChoice>, account: Option<&AccountId>) -> Self {
        let from = account.and_then(|a| choices.iter().position(|c| &c.account == a)).unwrap_or(0);
        let mut c = Self::blank(choices, from, DraftKind::New, ComposeSurface::Window);
        c.append_signature(None);
        c
    }

    /// A reply, reply-all or forward to `m`. Opens docked inline in the reader (`reading-02`/`04`).
    pub fn answer(kind: DraftKind, choices: Vec<FromChoice>, m: &MessageMeta, body: &str, identity: Option<&Identity>, when: &str) -> Self {
        let from = identity
            .and_then(|i| choices.iter().position(|c| c.account == i.account && c.address.email.eq_ignore_ascii_case(&i.email)))
            .or_else(|| choices.iter().position(|c| c.account == m.account))
            .unwrap_or(0);
        let mut c = Self::blank(choices, from, kind, ComposeSurface::Inline);
        c.received_on = c.choices.get(from).filter(|ch| ch.account == m.account).map(|ch| ch.address.email.clone());
        c.source = Some(m.id.clone());
        c.source_meta = Some(m.clone());
        c.source_body = body.to_owned();
        c.source_when = when.to_owned();
        c.populate_answer_fields(kind, m, body, when);
        c
    }

    fn populate_answer_fields(&mut self, kind: DraftKind, m: &MessageMeta, body: &str, when: &str) {
        self.kind = kind;
        let sender_email = self.sender_email().to_owned();
        let own: Vec<String> = self.choices.iter().filter(|ch| ch.account == m.account).map(|ch| ch.address.email.clone()).collect();
        let own_refs: Vec<&str> = own.iter().map(String::as_str).collect();
        let sender = m.from.as_ref().map(|f| f.display().to_owned()).unwrap_or_else(|| "someone".into());
        self.to_chips.clear();
        self.cc_chips.clear();
        self.bcc_chips.clear();
        self.to = TextEdit::new("");
        self.cc = TextEdit::new("");
        self.bcc = TextEdit::new("");
        self.forwarded = None;
        match kind {
            DraftKind::Reply | DraftKind::ReplyAll => {
                let (to, cc) = if kind == DraftKind::ReplyAll {
                    reply_all_recipients(m, &own_refs)
                } else {
                    (reply_recipients(m, &own_refs), Vec::new())
                };
                self.to_chips = to.into_iter().map(|a| RecipientChip::new(a, &sender_email)).collect();
                self.show_cc = !cc.is_empty();
                self.cc_chips = cc.into_iter().map(|a| RecipientChip::new(a, &sender_email)).collect();
                self.subject = TextEdit::new(reply_subject(&m.subject));
                self.in_reply_to = m.message_id.clone();
                self.references = reply_references(m);
                let quoted = quote(&format!("On {when}, {sender} wrote:"), body);
                self.body = TextEdit::new(format!("\n\n{quoted}")).with_return_inserts_newline(true);
            }
            DraftKind::Forward => {
                self.show_cc = false;
                self.subject = TextEdit::new(forward_subject(&m.subject));
                self.in_reply_to = None;
                self.references.clear();
                let fwd_text = forward_block(m, when, body);
                let arrived_at = self.received_on.clone().unwrap_or_else(|| sender_email.clone());
                let color = self.choices.iter().find(|ch| ch.account == m.account).map(|ch| ch.color).unwrap_or(0);
                let summary = if m.snippet.is_empty() { m.subject.clone() } else { format!("{} · {}", m.subject, m.snippet) };
                self.forwarded = Some(ForwardedExcerpt {
                    sender: sender.clone(),
                    time: when.to_owned(),
                    arrived_at,
                    account_color: color,
                    summary,
                    full_block: fwd_text.clone(),
                    expanded: false,
                });
                self.body = TextEdit::new(format!("\n\n{fwd_text}")).with_return_inserts_newline(true);
            }
            DraftKind::New => {}
        }
        self.append_signature(Some(2));
        self.body.set_caret(0);
    }

    /// Switches Reply / Reply all / Forward in place inside the docked inline composer (`reading-02`/`04`).
    pub fn switch_kind(&mut self, kind: DraftKind) {
        if self.kind == kind {
            return;
        }
        let Some(m) = self.source_meta.clone() else {
            self.kind = kind;
            return;
        };
        let body = self.source_body.clone();
        let when = self.source_when.clone();
        self.populate_answer_fields(kind, &m, &body, &when);
    }

    /// Reopens a saved draft (after an undo, or from Drafts).
    pub fn from_draft(choices: Vec<FromChoice>, d: &Draft) -> Self {
        let from = choices
            .iter()
            .position(|c| c.account == d.account && c.address.email.eq_ignore_ascii_case(&d.from.email))
            .or_else(|| choices.iter().position(|c| c.account == d.account))
            .unwrap_or(0);
        let mut c = Self::blank(choices, from, d.kind, ComposeSurface::Window);
        let sender_email = c.sender_email().to_owned();
        c.id = d.id.clone();
        if let Ok(list) = parse_addresses(&d.to) {
            c.to_chips = list.into_iter().map(|a| RecipientChip::new(a, &sender_email)).collect();
        } else {
            c.to = TextEdit::new(d.to.clone());
        }
        if let Ok(list) = parse_addresses(&d.cc) {
            c.cc_chips = list.into_iter().map(|a| RecipientChip::new(a, &sender_email)).collect();
        } else {
            c.cc = TextEdit::new(d.cc.clone());
        }
        if let Ok(list) = parse_addresses(&d.bcc) {
            c.bcc_chips = list.into_iter().map(|a| RecipientChip::new(a, &sender_email)).collect();
        } else {
            c.bcc = TextEdit::new(d.bcc.clone());
        }
        c.show_cc = !c.cc_chips.is_empty() || !c.cc.text.is_empty();
        c.show_bcc = !c.bcc_chips.is_empty() || !c.bcc.text.is_empty();
        c.subject = TextEdit::new(d.subject.clone());
        c.body = TextEdit::new(d.body.clone()).with_return_inserts_newline(true);
        c.markdown = d.markdown;
        c.attachments = d.attachments.clone();
        c.in_reply_to = d.in_reply_to.clone();
        c.references = d.references.clone();
        c.source = d.source.clone();
        c.error = d.error.clone();
        if d.state == DraftState::Scheduled
            && let Some(at) = d.send_at
        {
            c.send_state = SendState::Scheduled { at };
        } else if d.state == DraftState::Failed
            && let Some(err) = &d.error
        {
            c.send_state = SendState::failed_from_error(&d.from.email, err);
        }
        c.saved = Some(c.fingerprint());
        c.saved_at = Some(d.updated_at);
        c
    }

    pub fn sender_email(&self) -> &str {
        self.choice().map(|c| c.address.email.as_str()).unwrap_or("")
    }

    /// Signature text for the currently active From identity (from E's signature if set, else display name).
    pub fn active_signature_text(&self) -> Option<String> {
        if !self.sig_enabled {
            return None;
        }
        let ch = self.choice()?;
        if let Some(sig) = &ch.signature
            && !sig.trim().is_empty()
        {
            return Some(sig.clone());
        }
        ch.address.name.clone()
    }

    /// Adds `-- \n<sig>` under the body (at the end for new mail, above the quote for replies).
    fn append_signature(&mut self, at_line: Option<usize>) {
        let Some(sig) = self.active_signature_text() else { return };
        let block = format!("\n\n-- \n{sig}");
        let text = &self.body.text;
        let new = match at_line {
            Some(_) => format!("{block}{text}"),
            None => format!("{text}{block}"),
        };
        self.body = TextEdit::new(new).with_return_inserts_newline(true);
        self.body.set_caret(0);
    }

    /// Switches the active From identity and refreshes external chip tags + signature block.
    pub fn set_from(&mut self, idx: usize, pinned: bool) {
        if idx >= self.choices.len() {
            return;
        }
        let old_sig = self.active_signature_text();
        self.from_dir = (idx as i32 - self.from as i32).signum() as i8;
        self.from = idx;
        if pinned {
            self.from_pinned = true;
        }
        self.from_open = false;
        self.refresh_external_flags();
        let new_sig = self.active_signature_text();
        if old_sig != new_sig
            && let Some(old) = old_sig
        {
            let old_block = format!("\n\n-- \n{old}");
            if let Some(pos) = self.body.text.find(&old_block) {
                let replacement = new_sig.map(|s| format!("\n\n-- \n{s}")).unwrap_or_default();
                let mut updated = self.body.text.clone();
                updated.replace_range(pos..pos + old_block.len(), &replacement);
                let caret = self.body.focus.min(updated.len());
                self.body = TextEdit::new(updated).with_return_inserts_newline(true);
                self.body.set_caret(caret);
            }
        }
    }

    /// Recomputes `external` flags on all recipient chips against the active From domain.
    pub fn refresh_external_flags(&mut self) {
        let sender = self.sender_email().to_owned();
        for chip in self.to_chips.iter_mut().chain(&mut self.cc_chips).chain(&mut self.bcc_chips) {
            chip.external = is_external(&sender, &chip.address.email);
        }
    }

    /// Whether the chosen From address differs from the mailbox where the thread arrived (`reading-04`).
    pub fn is_cross_account_mismatch(&self) -> bool {
        let Some(rec) = &self.received_on else { return false };
        !rec.eq_ignore_ascii_case(self.sender_email())
    }

    /// One-click fix for cross-account mismatch: switches From back to `received_on`.
    pub fn use_received_identity(&mut self) {
        let Some(rec) = self.received_on.clone() else { return };
        if let Some(idx) = self.choices.iter().position(|ch| ch.address.email.eq_ignore_ascii_case(&rec)) {
            self.set_from(idx, true);
        }
    }

    pub fn chips(&self, field: RecipientField) -> &[RecipientChip] {
        match field {
            RecipientField::To => &self.to_chips,
            RecipientField::Cc => &self.cc_chips,
            RecipientField::Bcc => &self.bcc_chips,
        }
    }

    pub fn chips_mut(&mut self, field: RecipientField) -> &mut Vec<RecipientChip> {
        match field {
            RecipientField::To => &mut self.to_chips,
            RecipientField::Cc => &mut self.cc_chips,
            RecipientField::Bcc => &mut self.bcc_chips,
        }
    }

    pub fn field_edit(&self, field: RecipientField) -> &TextEdit {
        match field {
            RecipientField::To => &self.to,
            RecipientField::Cc => &self.cc,
            RecipientField::Bcc => &self.bcc,
        }
    }

    pub fn field_edit_mut(&mut self, field: RecipientField) -> &mut TextEdit {
        match field {
            RecipientField::To => &mut self.to,
            RecipientField::Cc => &mut self.cc,
            RecipientField::Bcc => &mut self.bcc,
        }
    }

    /// Adds a recipient chip to `field` (ignoring exact email duplicates in that field).
    pub fn add_chip(&mut self, field: RecipientField, addr: Address) {
        let sender = self.sender_email().to_owned();
        let chips = self.chips_mut(field);
        if chips.iter().any(|c| c.address.email.eq_ignore_ascii_case(&addr.email)) {
            return;
        }
        chips.push(RecipientChip::new(addr, &sender));
        self.error = None;
    }

    pub fn remove_chip(&mut self, field: RecipientField, idx: usize) {
        let chips = self.chips_mut(field);
        if idx < chips.len() {
            chips.remove(idx);
        }
        if self.highlighted_chip == Some((field, idx)) {
            self.highlighted_chip = None;
        }
    }

    /// Commits valid addresses typed in `field`'s TextEdit into chips (on Enter, comma, or blur).
    /// Returns true if any chip was added.
    pub fn commit_input_chips(&mut self, field: RecipientField) -> bool {
        let raw = self.field_edit(field).text.trim().to_owned();
        if raw.is_empty() {
            return false;
        }
        let Ok(parsed) = parse_addresses(&raw) else { return false };
        if parsed.is_empty() {
            return false;
        }
        for addr in parsed {
            self.add_chip(field, addr);
        }
        *self.field_edit_mut(field) = TextEdit::new("");
        self.autocomplete = None;
        true
    }

    /// Combines committed chips and uncommitted typed text for `field`.
    pub fn field_addresses_string(&self, field: RecipientField) -> String {
        let mut parts: Vec<String> = self.chips(field).iter().map(|c| pm_core::compose::format_address(&c.address)).collect();
        let typed = self.field_edit(field).text.trim();
        if !typed.is_empty() {
            parts.push(typed.to_owned());
        }
        parts.join(", ")
    }

    pub fn to_addresses_string(&self) -> String {
        self.field_addresses_string(RecipientField::To)
    }

    pub fn cc_addresses_string(&self) -> String {
        self.field_addresses_string(RecipientField::Cc)
    }

    pub fn bcc_addresses_string(&self) -> String {
        self.field_addresses_string(RecipientField::Bcc)
    }

    /// The first recipient (for template autofill, schedule smart-time, and draft pill titles).
    pub fn primary_recipient(&self) -> Option<Address> {
        if let Some(chip) = self.to_chips.first() {
            return Some(chip.address.clone());
        }
        parse_addresses(&self.to.text).ok().and_then(|mut v| if v.is_empty() { None } else { Some(v.remove(0)) })
    }

    /// Updates autocomplete suggestions for `field` from local `contacts`.
    pub fn update_autocomplete(&mut self, field: RecipientField, contacts: &[Contact], accounts: &[Account]) {
        self.update_autocomplete_with(field, contacts, accounts, |_| None);
    }

    /// Updates autocomplete suggestions for `field` using each account's setup [`ProviderChoice`] when known.
    pub fn update_autocomplete_with(
        &mut self,
        field: RecipientField,
        contacts: &[Contact],
        accounts: &[Account],
        choice_of: impl Fn(&Account) -> Option<crate::state::ProviderChoice>,
    ) {
        let q = self.field_edit(field).text.trim().to_owned();
        if q.is_empty() {
            if self.autocomplete.as_ref().is_some_and(|a| a.field == field) {
                self.autocomplete = None;
            }
            return;
        }
        let ql = q.to_ascii_lowercase();
        let existing: Vec<String> = self.chips(field).iter().map(|c| c.address.email.to_ascii_lowercase()).collect();
        let mut suggestions = Vec::new();
        for ct in contacts {
            if existing.iter().any(|e| e == &ct.email.to_ascii_lowercase()) {
                continue;
            }
            let email_match = ct.email.to_ascii_lowercase().contains(&ql);
            let name_match = ct.name.as_deref().is_some_and(|n| n.to_ascii_lowercase().contains(&ql));
            if !email_match && !name_match {
                continue;
            }
            let Some(acct) = accounts.iter().find(|a| a.id == ct.account) else { continue };
            let provider = crate::provider::product_name(acct, choice_of(acct)).to_owned();
            suggestions.push(ContactSuggestion {
                account: acct.id.clone(),
                from_email: acct.email.clone(),
                from_color: acct.color,
                provider,
                contact: ct.clone(),
            });
            if suggestions.len() >= 8 {
                break;
            }
        }
        if suggestions.is_empty() {
            self.autocomplete = None;
        } else {
            // Group suggestions by account while preserving most-recent account group first.
            let mut order: Vec<AccountId> = Vec::new();
            for s in &suggestions {
                if !order.contains(&s.account) {
                    order.push(s.account.clone());
                }
            }
            suggestions.sort_by_key(|s| order.iter().position(|a| a == &s.account).unwrap_or(usize::MAX));
            let prev_sel = self.autocomplete.as_ref().filter(|a| a.field == field && a.query == q).map(|a| a.selected).unwrap_or(0);
            self.autocomplete =
                Some(AutocompleteState { field, query: q, selected: prev_sel.min(suggestions.len().saturating_sub(1)), suggestions });
        }
    }

    /// Selects the highlighted autocomplete contact: adds chip, clears input, and auto-switches
    /// From to the identity last used with that contact (unless user manually pinned From).
    pub fn pick_autocomplete(&mut self, idx: usize) -> bool {
        let Some(ac) = self.autocomplete.clone() else { return false };
        let Some(sug) = ac.suggestions.get(idx) else { return false };
        let addr = Address::new(sug.contact.name.as_deref(), sug.contact.email.clone());
        let domain = email_domain(&addr.email).map(str::to_owned);
        self.add_chip(ac.field, addr);
        *self.field_edit_mut(ac.field) = TextEdit::new("");
        self.autocomplete = None;
        if !self.from_pinned
            && let Some(from_idx) = self.choices.iter().position(|ch| ch.account == sug.account)
        {
            self.set_from(from_idx, false);
        }
        if let Some(d) = domain {
            self.from_hint = Some(format!("Last used with {d}"));
        }
        true
    }

    /// Applies a Markdown formatting action to the body editor.
    pub fn apply_format_action(&mut self, action: FormatAction) {
        let (next, anchor, focus) = apply_format(&self.body.text, self.body.anchor, self.body.focus, action);
        self.body = TextEdit::new(next).with_return_inserts_newline(true);
        self.body.anchor = anchor;
        self.body.focus = focus;
    }

    /// Adds local files as outgoing attachments, validating existence and the 25 MB total cap.
    pub fn add_files(&mut self, paths: &[std::path::PathBuf]) -> Option<String> {
        let mut total = self.total_attachment_bytes();
        for p in paths {
            let filename = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "attachment".into());
            let path_str = p.to_string_lossy().into_owned();
            if self.attachments.iter().any(|a| !a.path.is_empty() && a.path == path_str) {
                continue;
            }
            let size = match std::fs::metadata(p) {
                Ok(m) if m.is_file() => m.len(),
                Ok(_) => return Some(format!("{filename} is a folder, not a file")),
                Err(e) => return Some(format!("couldn't attach {filename}: {e}")),
            };
            if total.saturating_add(size) > pm_sync::MAX_ATTACHMENT_BYTES {
                return Some(format!("Adding {filename} exceeds the 25 MB attachment limit"));
            }
            total = total.saturating_add(size);
            self.attachments.push(DraftAttachment {
                path: path_str,
                content_type: mime_for_filename(&filename).to_owned(),
                filename,
                size,
            });
        }
        self.error = None;
        None
    }

    pub fn remove_attachment(&mut self, idx: usize) {
        if idx < self.attachments.len() {
            self.attachments.remove(idx);
        }
    }

    pub fn total_attachment_bytes(&self) -> u64 {
        self.attachments.iter().map(|a| a.size).sum()
    }

    pub fn attachment_summary(&self) -> String {
        let n = self.attachments.len();
        format!("{n} file{} · {}", if n == 1 { "" } else { "s" }, format_bytes(self.total_attachment_bytes()))
    }

    /// Inserts `template` into the body at the caret (replacing the `;` trigger if opened via `;`),
    /// auto-filling recipient/sender variables and selecting the first unfilled `{{variable}}`.
    pub fn insert_template(&mut self, tpl: &Template) {
        let rec = self.primary_recipient();
        let snd = self.choice().map(|c| c.address.clone());
        let (filled, _) = fill_template(&tpl.body, rec.as_ref(), snd.as_ref());
        let mut text = self.body.text.clone();
        let (start, end) = if let Some(tb) = self.templates.trigger_byte.filter(|&b| b < text.len() && text.as_bytes()[b] == b';') {
            let caret = self.body.focus.max(tb + 1).min(text.len());
            (tb, caret)
        } else {
            let a = self.body.anchor.min(self.body.focus).min(text.len());
            let b = self.body.anchor.max(self.body.focus).min(text.len());
            (a, b)
        };
        text.replace_range(start..end, &filled);
        let after_insert = start + filled.len();
        self.body = TextEdit::new(text).with_return_inserts_newline(true);
        if let Some((vs, ve)) = next_template_var(&self.body.text, start) {
            self.body.anchor = vs;
            self.body.focus = ve;
        } else {
            self.body.set_caret(after_insert);
        }
        self.templates.open = false;
        self.templates.managing = false;
        self.templates.trigger_byte = None;
    }

    /// Selects the next `{{variable}}` in `body` (for `Tab` jumping). Returns true if one was found.
    pub fn jump_next_variable(&mut self) -> bool {
        let from = self.body.focus.max(self.body.anchor);
        let Some((s, e)) = next_template_var(&self.body.text, from) else { return false };
        self.body.anchor = s;
        self.body.focus = e;
        true
    }

    pub fn choice(&self) -> Option<&FromChoice> {
        self.choices.get(self.from)
    }

    pub fn title(&self) -> String {
        let base = match self.kind {
            DraftKind::New => "New message",
            DraftKind::Reply => "Reply",
            DraftKind::ReplyAll => "Reply all",
            DraftKind::Forward => "Forward",
        };
        if self.surface == ComposeSurface::Focus
            && let Some(ch) = self.choice()
        {
            return format!("{base} · {}", ch.address.email);
        }
        if self.markdown { format!("{base} · Markdown") } else { base.to_owned() }
    }

    /// Label shown in a minimized bottom-right draft pill (`compose-08`).
    pub fn pill_label(&self) -> String {
        let subj = self.subject.text.trim();
        if !subj.is_empty() {
            return subj.to_owned();
        }
        if let Some(rec) = self.primary_recipient() {
            return format!("To {}", rec.display());
        }
        "Untitled draft".into()
    }

    pub fn word_stats(&self) -> (usize, usize, usize) {
        word_stats(&self.body.text)
    }

    /// Recomputes the schedule-send picker's smart suggestion from the local contacts index.
    pub fn refresh_schedule(&mut self, now_ts: i64, offset: UtcOffset, contacts: &[Contact]) {
        let primary = self.primary_recipient();
        let (first, typical) = match primary {
            Some(ref addr) => {
                let first = addr.display().split_whitespace().next().unwrap_or(addr.display()).to_owned();
                let hour = contacts.iter().find(|c| c.email.eq_ignore_ascii_case(&addr.email)).and_then(|c| c.typical_hour);
                (Some(first), hour)
            }
            None => (None, None),
        };
        self.schedule = SchedulePicker::from_now(now_ts, offset, first.as_deref(), typical);
    }

    /// Updates `from_hint` ("Last used with brightwater.example") from local contact history.
    pub fn refresh_from_hint(&mut self, contacts: &[Contact]) {
        if self.from_hint.is_some() {
            return;
        }
        let Some(rec) = self.primary_recipient() else { return };
        let Some(dom) = email_domain(&rec.email) else { return };
        let ch = self.choice();
        if let Some(c) = contacts.iter().find(|c| c.email.eq_ignore_ascii_case(&rec.email))
            && ch.is_some_and(|choice| choice.account == c.account)
        {
            self.from_hint = Some(format!("Last used with {dom}"));
        }
    }

    /// Captures a snapshot of an inline reply for the lifting "Sending..." card (`reading-03`).
    pub fn to_sending_inline(&self, undo_secs: u16) -> SendingInline {
        let ch = self.choice();
        let from_email = ch.map(|c| c.address.email.clone()).unwrap_or_default();
        let from_color = ch.map(|c| c.color).unwrap_or(0);
        let body_preview = self.body.text.split("\n\n-- ").next().unwrap_or(&self.body.text).trim().to_owned();
        let sig_lines: Vec<&str> = self
            .active_signature_text()
            .map(|s| s.lines().map(str::trim).collect::<Vec<_>>().into_iter().map(|_| "").collect())
            .unwrap_or_default();
        let _ = sig_lines;
        let (sig_title, sig_detail) = match self.active_signature_text() {
            Some(sig) => {
                let mut lines = sig.lines().map(str::trim).filter(|l| !l.is_empty());
                let first = lines.next().map(str::to_owned);
                let rest = lines.collect::<Vec<_>>().join(" · ");
                (first, (!rest.is_empty()).then_some(rest))
            }
            None => (None, None),
        };
        SendingInline {
            from_email,
            from_color,
            to_summary: format_inline_to(self),
            body_preview,
            sig_title,
            sig_detail,
            attachments: self.attachments.clone(),
            undo_secs,
            source: self.source.clone(),
        }
    }

    /// The draft as stored.
    pub fn draft(&self, now: i64) -> Option<Draft> {
        let ch = self.choice()?;
        let (state, send_at) = match self.send_state {
            SendState::Scheduled { at } => (DraftState::Scheduled, Some(at)),
            SendState::Failed { .. } => (DraftState::Failed, None),
            _ => (DraftState::Draft, None),
        };
        Some(Draft {
            id: self.id.clone(),
            account: ch.account.clone(),
            kind: self.kind,
            from: ch.address.clone(),
            to: self.to_addresses_string(),
            cc: self.cc_addresses_string(),
            bcc: self.bcc_addresses_string(),
            subject: self.subject.text.clone(),
            body: self.body.text.clone(),
            markdown: self.markdown,
            attachments: self.attachments.clone(),
            in_reply_to: self.in_reply_to.clone(),
            references: self.references.clone(),
            source: self.source.clone(),
            state,
            send_at,
            error: self.error.clone(),
            updated_at: now,
        })
    }

    /// Everything a save would write, to tell whether anything changed.
    pub fn fingerprint(&self) -> String {
        let from = self.choice().map(|c| format!("{}|{}", c.account, c.address.email)).unwrap_or_default();
        let att: String = self.attachments.iter().map(|a| format!("{}:{}", a.filename, a.size)).collect::<Vec<_>>().join(",");
        let to = self.to_addresses_string();
        let cc = self.cc_addresses_string();
        let bcc = self.bcc_addresses_string();
        [
            from.as_str(),
            to.as_str(),
            cc.as_str(),
            bcc.as_str(),
            &self.subject.text,
            &self.body.text,
            if self.markdown { "md" } else { "txt" },
            att.as_str(),
        ]
        .join("\u{1f}")
    }

    pub fn dirty(&self) -> bool {
        self.saved.as_deref() != Some(self.fingerprint().as_str())
    }

    /// Checks recipients and attachment limits before queueing; the message says what's wrong.
    pub fn validate(&self) -> Result<(), String> {
        let d = self.draft(0).ok_or("add a mailbox to send from")?;
        pm_sync::Outgoing::from_draft(&d).map(|_| ()).map_err(|e| e.to_string())
    }

    /// Formats a relative saved timestamp ("draft saved 2s ago" / "new draft").
    pub fn saved_label(&self, now: i64) -> String {
        if let Some(err) = &self.error {
            return err.clone();
        }
        match self.saved_at {
            Some(ts) if !self.dirty() => {
                let ago = (now - ts).max(0);
                if ago < 2 {
                    "draft saved".into()
                } else if ago < 60 {
                    format!("draft saved {ago}s ago")
                } else {
                    format!("draft saved {}m ago", ago / 60)
                }
            }
            Some(_) => "unsaved changes".into(),
            None => "new draft".into(),
        }
    }
}

/// Short signature chip name derived from an account or identity display name.
fn short_sig_label(name: Option<&str>, email: &str) -> String {
    if let Some(n) = name.map(str::trim).filter(|s| !s.is_empty()) {
        return n.to_owned();
    }
    email.split('@').nth(1).and_then(|d| d.split('.').next()).unwrap_or("Default").to_owned()
}

/// Merges device-only Gmail send-as entries (loaded from `kv acct.{id}.gmail.sendas`) with an
/// account's local identities strictly in memory for the runtime From picker and reply matching.
///
/// Only primary or `verificationStatus=accepted` entries are included. Gmail signatures are never
/// imported, and nothing returned here is persisted back to the synced `identities` table or vault.
pub fn merge_gmail_send_as(account: &Account, local_identities: &[Identity], aliases: &[pm_sync::gmail::SendAsAlias]) -> Vec<Identity> {
    if account.provider != ProviderKind::Gmail {
        return local_identities.to_vec();
    }
    let usable: Vec<&pm_sync::gmail::SendAsAlias> = aliases.iter().filter(|a| a.is_usable()).collect();
    if usable.is_empty() {
        return local_identities.to_vec();
    }
    let mut merged: Vec<Identity> = Vec::with_capacity(local_identities.len() + usable.len());
    if local_identities.is_empty() {
        let primary_alias = usable.iter().find(|a| a.send_as_email.eq_ignore_ascii_case(&account.email));
        merged.push(Identity {
            id: 0,
            account: account.id.clone(),
            email: account.email.clone(),
            name: primary_alias.and_then(|a| a.display_name.clone()).filter(|s| !s.trim().is_empty()),
            signature: None,
            is_default: true,
        });
    } else {
        for ident in local_identities {
            let mut row = ident.clone();
            if row.name.as_deref().is_none_or(|n| n.trim().is_empty())
                && let Some(alias) = usable.iter().find(|a| a.send_as_email.eq_ignore_ascii_case(&row.email))
                && let Some(dn) = alias.display_name.as_deref().map(str::trim).filter(|s| !s.is_empty())
            {
                row.name = Some(dn.to_owned());
            }
            merged.push(row);
        }
    }
    for alias in &usable {
        if merged.iter().any(|i| i.email.eq_ignore_ascii_case(&alias.send_as_email)) {
            continue;
        }
        merged.push(Identity {
            id: 0,
            account: account.id.clone(),
            email: alias.send_as_email.clone(),
            name: alias.display_name.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned),
            signature: None,
            is_default: alias.is_default,
        });
    }
    if let Some(default_alias) = usable.iter().find(|a| a.is_default)
        && let Some(pos) = merged.iter().position(|i| i.email.eq_ignore_ascii_case(&default_alias.send_as_email))
        && pos > 0
    {
        let item = merged.remove(pos);
        merged.insert(0, item);
    }
    merged
}

/// Every address the person can send as, resolving each account's provider label with its saved
/// setup [`ProviderChoice`] when known.
pub fn from_choices_with(
    accounts: &[Account],
    identities: impl Fn(&AccountId) -> Vec<Identity>,
    choice_of: impl Fn(&Account) -> Option<crate::state::ProviderChoice>,
) -> Vec<FromChoice> {
    let mut out = Vec::new();
    for a in accounts {
        let prov = crate::provider::product_name(a, choice_of(a)).to_owned();
        let detail = match (a.provider, &a.imap) {
            (ProviderKind::Imap, Some(s)) if prov == "IMAP" => format!("IMAP · {}", s.smtp.host),
            _ => prov.clone(),
        };
        let is_shared = a.is_shared();
        let parent_acct = if is_shared { a.auth_account(accounts) } else { None };
        let parent_account = parent_acct.map(|p| p.id.clone());
        let parent_email = parent_acct.map(|p| p.email.clone());
        let parent_name = parent_acct.map(|p| p.label().to_owned());
        let ids = identities(&a.id);
        if ids.is_empty() {
            out.push(FromChoice {
                account: a.id.clone(),
                address: Address::new(a.display_name.as_deref(), a.email.clone()),
                color: a.color,
                detail: detail.clone(),
                provider_label: prov.clone(),
                provider_kind: a.provider,
                sig_label: short_sig_label(a.display_name.as_deref(), &a.email),
                signature: None,
                is_shared,
                send_mode: a.send_mode,
                parent_account: parent_account.clone(),
                parent_email: parent_email.clone(),
                parent_name: parent_name.clone(),
            });
        }
        for i in ids {
            let name = i.name.as_deref().or(a.display_name.as_deref());
            out.push(FromChoice {
                account: a.id.clone(),
                address: Address::new(name, i.email.clone()),
                color: a.color,
                detail: detail.clone(),
                provider_label: prov.clone(),
                provider_kind: a.provider,
                sig_label: short_sig_label(name, &i.email),
                signature: i.signature,
                is_shared,
                send_mode: a.send_mode,
                parent_account: parent_account.clone(),
                parent_email: parent_email.clone(),
                parent_name: parent_name.clone(),
            });
        }
    }
    out
}

/// Filters templates by title or shortcut (case-insensitive substring).
pub fn filter_templates<'a>(templates: &'a [Template], query: &str) -> Vec<&'a Template> {
    let q = query.trim().trim_start_matches(';').to_ascii_lowercase();
    if q.is_empty() {
        return templates.iter().collect();
    }
    templates.iter().filter(|t| t.title.to_ascii_lowercase().contains(&q) || t.shortcut.to_ascii_lowercase().contains(&q)).collect()
}

/// Formats a scheduled Unix timestamp concisely ("Mon 9:00 AM").
pub fn scheduled_chip_label(ts: i64, offset: UtcOffset) -> String {
    let Ok(dt) = OffsetDateTime::from_unix_timestamp(ts) else { return String::new() };
    let dt = dt.to_offset(offset);
    let wd = &dt.weekday().to_string()[..3];
    let (h12, pm) = to_12h(dt.hour());
    let ap = if pm { "PM" } else { "AM" };
    format!("Sends {wd} {h12}:{:02} {ap}", dt.minute())
}

/// Formats relative time for contact autocomplete rows ("Today 9:41", "4d ago", "Nov 28").
pub fn contact_recent_label(ts: i64, now: i64, offset: UtcOffset) -> String {
    let (Ok(t), Ok(n)) = (OffsetDateTime::from_unix_timestamp(ts), OffsetDateTime::from_unix_timestamp(now)) else {
        return String::new();
    };
    let (t, n) = (t.to_offset(offset), n.to_offset(offset));
    let days = (n.date() - t.date()).whole_days();
    if days <= 0 {
        format!("Today {}:{:02}", t.hour(), t.minute())
    } else if days <= 6 {
        format!("{days}d ago")
    } else {
        format!("{} {}", &t.month().to_string()[..3], t.day())
    }
}

/// Formats a list of `Address`es for inline reply display.
pub fn format_inline_to(c: &Compose) -> String {
    let all: Vec<String> = c.to_chips.iter().map(|ch| ch.address.email.clone()).collect();
    if all.is_empty() { c.to.text.trim().to_owned() } else { all.join(", ") }
}

pub fn new_id() -> String {
    format!("draft-{}", pm_crypto::random_token(9).unwrap_or_else(|_| now().to_string()))
}

pub fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use pm_core::{Flags, MailboxId, MessageId, ThreadId};

    fn choices() -> Vec<FromChoice> {
        let mk = |acct: &str, name: &str, email: &str, color: u8| FromChoice {
            account: AccountId::new(acct),
            address: Address::new(Some(name), email),
            color,
            detail: "IMAP".into(),
            provider_label: "IMAP".into(),
            provider_kind: ProviderKind::Imap,
            sig_label: name.into(),
            signature: None,
            is_shared: false,
            send_mode: pm_core::SendMode::Unknown,
            parent_account: None,
            parent_email: None,
            parent_name: None,
        };
        vec![
            mk("north", "Alex Rivera", "alex@northwind.example", 0),
            mk("fern", "Fernhill Support", "support@fernhill.example", 3),
            mk("fern", "Alex at Fernhill", "alex@fernhill.example", 3),
        ]
    }

    fn incoming() -> MessageMeta {
        MessageMeta {
            id: MessageId::new("fern/INBOX/1/9"),
            account: AccountId::new("fern"),
            mailbox: MailboxId::new("fern/INBOX"),
            uid: 9,
            remote_id: None,
            message_id: Some("q3-3@lakeside.example".into()),
            in_reply_to: None,
            references: vec!["q3-1@lakeside.example".into()],
            thread: ThreadId::new("t"),
            from: Some(Address::new(Some("Mira Santos"), "mira@lakeside.example")),
            to: vec![Address::new(None, "support@fernhill.example")],
            cc: vec![Address::new(None, "alex@fernhill.example"), Address::new(None, "nina@lakeside.example")],
            subject: "Can't export report to PDF".into(),
            snippet: String::new(),
            date: 0,
            flags: Flags::default(),
            size: 0,
            has_attachments: false,
        }
    }

    #[test]
    fn reply_defaults_from_to_the_receiving_address() {
        let ident = Identity {
            id: 1,
            account: AccountId::new("fern"),
            email: "support@fernhill.example".into(),
            name: None,
            signature: None,
            is_default: false,
        };
        let c = Compose::answer(DraftKind::Reply, choices(), &incoming(), "Hi Alex,\nIt spins.", Some(&ident), "Fri 4 Dec");
        assert_eq!(c.surface, ComposeSurface::Inline);
        assert_eq!(c.choice().unwrap().address.email, "support@fernhill.example");
        assert_eq!(c.received_on.as_deref(), Some("support@fernhill.example"));
        assert_eq!(c.to_addresses_string(), "Mira Santos <mira@lakeside.example>");
        assert!(c.to_chips[0].external);
        assert_eq!(c.subject.text, "Re: Can't export report to PDF");
        assert_eq!(c.in_reply_to.as_deref(), Some("q3-3@lakeside.example"));
        assert_eq!(c.references, ["q3-1@lakeside.example", "q3-3@lakeside.example"]);
        assert!(c.body.text.contains("On Fri 4 Dec, Mira Santos wrote:\n> Hi Alex,\n> It spins."));
        assert!(c.body.text.starts_with("\n\n-- \nFernhill Support"), "{:?}", c.body.text);
        assert_eq!((c.body.anchor, c.body.focus), (0, 0));
    }

    #[test]
    fn reply_all_drops_every_own_address() {
        let c = Compose::answer(DraftKind::ReplyAll, choices(), &incoming(), "x", None, "Fri");
        assert_eq!(c.choice().unwrap().account.as_str(), "fern");
        assert_eq!(c.to_addresses_string(), "Mira Santos <mira@lakeside.example>");
        assert_eq!(c.cc_addresses_string(), "nina@lakeside.example");
        assert!(c.show_cc);
    }

    #[test]
    fn forward_and_new() {
        let f = Compose::answer(DraftKind::Forward, choices(), &incoming(), "Body", None, "Fri");
        assert_eq!(f.subject.text, "Fwd: Can't export report to PDF");
        assert!(f.to_addresses_string().is_empty());
        assert!(f.in_reply_to.is_none());
        assert!(f.forwarded.is_some());
        assert!(f.body.text.contains("---------- Forwarded message"));
        let n = Compose::new_message(choices(), Some(&AccountId::new("fern")));
        assert_eq!(n.surface, ComposeSurface::Window);
        assert_eq!(n.choice().unwrap().address.email, "support@fernhill.example");
        assert_eq!(n.validate().unwrap_err(), "add at least one recipient");
    }

    #[test]
    fn drafts_round_trip_and_dirty_tracking() {
        let mut c = Compose::new_message(choices(), None);
        c.to = TextEdit::new("jordan@brightwater.example");
        assert!(c.commit_input_chips(RecipientField::To));
        assert_eq!(c.to_chips.len(), 1);
        assert!(c.to_chips[0].external);
        c.subject = TextEdit::new("Portal access");
        c.markdown = true;
        assert!(c.dirty());
        let d = c.draft(42).unwrap();
        let back = Compose::from_draft(choices(), &d);
        assert!(!back.dirty());
        assert!(back.markdown);
        assert_eq!(back.id, c.id);
        assert_eq!(back.to_addresses_string(), "jordan@brightwater.example");
        assert!(back.validate().is_ok());
    }

    #[test]
    fn cross_account_mismatch_and_one_click_fix() {
        let mut c = Compose::answer(DraftKind::Forward, choices(), &incoming(), "Log", None, "Fri");
        assert!(!c.is_cross_account_mismatch());
        c.set_from(0, true);
        assert!(c.is_cross_account_mismatch());
        c.use_received_identity();
        assert!(!c.is_cross_account_mismatch());
        assert_eq!(c.sender_email(), "support@fernhill.example");
    }

    #[test]
    fn schedule_calendar_generates_month_grid_and_timestamp() {
        let off = UtcOffset::from_hms(-5, 0, 0).unwrap();
        // Fri 4 Dec 2026 09:41 EST
        let now = 1_796_395_260;
        let mut p = SchedulePicker::from_now(now, off, Some("Jordan"), Some(16));
        assert_eq!(p.month_label(), "December 2026");
        let cells = p.calendar_cells();
        assert!(cells.len() == 35 || cells.len() == 42);
        assert!(p.smart.is_some());
        assert!(p.smart_selected);
        assert!(p.selected_timestamp(off).unwrap() > now);
        p.next_month();
        assert_eq!(p.month_label(), "January 2027");
        p.prev_month();
        assert_eq!(p.month_label(), "December 2026");
    }

    #[test]
    fn undo_send_pref_parses_allowed_values_and_defaults_to_10() {
        assert_eq!(parse_undo_secs(None), 10);
        assert_eq!(parse_undo_secs(Some("0")), 0);
        assert_eq!(parse_undo_secs(Some("5")), 5);
        assert_eq!(parse_undo_secs(Some("10")), 10);
        assert_eq!(parse_undo_secs(Some("20")), 20);
        assert_eq!(parse_undo_secs(Some("30")), 30);
        assert_eq!(parse_undo_secs(Some("99")), 10);
    }

    #[test]
    fn send_error_classification_detects_auth_failures() {
        let st = SendState::failed_from_error("me@alexrivera.example", "SMTP: 535 authentication failed");
        assert!(matches!(st, SendState::Failed { is_auth: true, code: Some(ref c), .. } if c == "535"));
        let st2 = SendState::failed_from_error("me@alexrivera.example", "connection timed out");
        assert!(matches!(st2, SendState::Failed { is_auth: false, code: None, .. }));
    }

    #[test]
    fn template_insertion_autofills_and_selects_next_var() {
        let mut c = Compose::new_message(choices(), None);
        c.add_chip(RecipientField::To, Address::new(Some("Mira Santos"), "mira@lakeside.example"));
        c.body = TextEdit::new(";").with_return_inserts_newline(true);
        c.body.set_caret(1);
        c.templates.trigger_byte = Some(0);
        let tpl = &pm_core::compose::default_templates()[0];
        c.insert_template(tpl);
        assert!(c.body.text.starts_with("Hi Mira,"));
        assert_eq!(&c.body.text[c.body.anchor..c.body.focus], "{{matter_name}}");
        assert!(c.jump_next_variable());
        assert_eq!(&c.body.text[c.body.anchor..c.body.focus], "{{eta_minutes}}");
    }
}
