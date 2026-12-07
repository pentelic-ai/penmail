//! Penmail's domain types, shared by every other crate.
//!
//! Nothing here does I/O. The store (`pm-store`) persists these types, providers (`pm-sync`)
//! produce them, and the UI renders them.

use serde::{Deserialize, Serialize};

pub mod attachment;
pub mod auth;
pub mod calendar;
pub mod compose;
mod error;
mod ids;

pub use attachment::{Attachment, format_size};
pub use auth::{AuthResults, AuthTone, AuthVerdict};
pub use calendar::{CalendarInvite, RsvpStatus};
pub use error::{Error, Result};
pub use ids::{AccountId, MailboxId, MessageId, ThreadId};

/// Which kind of service an account talks to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    /// Any IMAP + SMTP server (iCloud, Fastmail, Proton Bridge, Yahoo, Zoho, self-hosted).
    Imap,
    /// Microsoft 365 and Outlook.com through Microsoft Graph.
    Graph,
    /// Resend Inboxes through Resend's receiving API.
    Resend,
    /// Gmail and Google Workspace through the Gmail API. Coming soon (Google's review).
    Gmail,
}

impl ProviderKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Imap => "imap",
            Self::Graph => "graph",
            Self::Resend => "resend",
            Self::Gmail => "gmail",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "imap" => Self::Imap,
            "graph" => Self::Graph,
            "resend" => Self::Resend,
            "gmail" => Self::Gmail,
            _ => return None,
        })
    }

    /// Whether Penmail can connect this kind of account when `gmail_built_in` reflects whether
    /// the build-time Google OAuth client is compiled in.
    pub const fn available(self, gmail_built_in: bool) -> bool {
        matches!(self, Self::Imap | Self::Graph) || (matches!(self, Self::Gmail) && gmail_built_in)
    }
}

/// How the TLS layer of a server connection starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Security {
    /// TLS from the first byte (IMAPS 993, SMTPS 465). The default.
    #[default]
    Tls,
    /// Plain connection upgraded with STARTTLS (IMAP 143, submission 587).
    StartTls,
    /// No TLS at all. Only for local test servers; the UI never offers it.
    Plain,
}

impl Security {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Tls => "tls",
            Self::StartTls => "starttls",
            Self::Plain => "plain",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "tls" => Self::Tls,
            "starttls" => Self::StartTls,
            "plain" => Self::Plain,
            _ => return None,
        })
    }
}

/// One server endpoint.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Endpoint {
    pub host: String,
    pub port: u16,
    pub security: Security,
}

impl Endpoint {
    pub fn new(host: impl Into<String>, port: u16, security: Security) -> Self {
        Self { host: host.into(), port, security }
    }
}

/// Server settings for an IMAP/SMTP account. Credentials are never part of this: they live in
/// the Keychain, keyed by [`Account::credential_service`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImapSettings {
    pub imap: Endpoint,
    pub smtp: Endpoint,
    /// The login name, usually the email address.
    pub username: String,
}

impl ImapSettings {
    /// Best-effort defaults for an address: well-known hosts for common providers, otherwise
    /// `imap.<domain>` / `smtp.<domain>` with implicit TLS.
    pub fn guess(email: &str) -> Option<Self> {
        let domain = email.rsplit_once('@')?.1.trim().to_ascii_lowercase();
        if domain.is_empty() {
            return None;
        }
        let (imap, smtp) = match domain.as_str() {
            "icloud.com" | "me.com" | "mac.com" => {
                (Endpoint::new("imap.mail.me.com", 993, Security::Tls), Endpoint::new("smtp.mail.me.com", 587, Security::StartTls))
            }
            "fastmail.com" | "fastmail.fm" => {
                (Endpoint::new("imap.fastmail.com", 993, Security::Tls), Endpoint::new("smtp.fastmail.com", 465, Security::Tls))
            }
            "yahoo.com" => {
                (Endpoint::new("imap.mail.yahoo.com", 993, Security::Tls), Endpoint::new("smtp.mail.yahoo.com", 465, Security::Tls))
            }
            "zoho.com" | "zohomail.com" => {
                (Endpoint::new("imap.zoho.com", 993, Security::Tls), Endpoint::new("smtp.zoho.com", 465, Security::Tls))
            }
            _ => (Endpoint::new(format!("imap.{domain}"), 993, Security::Tls), Endpoint::new(format!("smtp.{domain}"), 465, Security::Tls)),
        };
        Some(Self { imap, smtp, username: email.trim().to_owned() })
    }
}

/// What Exchange lets the parent do when sending from a shared mailbox.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SendMode {
    #[default]
    Unknown,
    SendAs,
    OnBehalf,
    None,
}

impl SendMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::SendAs => "send_as",
            Self::OnBehalf => "on_behalf",
            Self::None => "none",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "send_as" => Self::SendAs,
            "on_behalf" => Self::OnBehalf,
            "none" => Self::None,
            _ => Self::Unknown,
        }
    }
}

/// One connected mailbox account (in product copy, a "mailbox").
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    pub id: AccountId,
    pub provider: ProviderKind,
    /// The primary address, shown in the sidebar.
    pub email: String,
    /// What the person calls it ("Fernhill support"). Falls back to the address.
    pub display_name: Option<String>,
    /// Index into the eight account hues (`--acct-1..8`), 0-based.
    pub color: u8,
    pub imap: Option<ImapSettings>,
    /// More addresses this account receives for (Resend Inboxes: every address on the domain
    /// it reads). The primary `email` is not repeated here.
    #[serde(default)]
    pub aliases: Vec<String>,
    /// A shared mailbox opened with another account's sign-in (Microsoft 365): that account's id.
    /// `email` is then the shared mailbox's address; there's no Keychain item of its own.
    #[serde(default)]
    pub parent: Option<AccountId>,
    /// What Exchange lets the parent do when sending from this mailbox (shared mailboxes only).
    #[serde(default)]
    pub send_mode: SendMode,
}

impl Account {
    /// The label the UI shows for this account.
    pub fn label(&self) -> &str {
        self.display_name.as_deref().filter(|s| !s.is_empty()).unwrap_or(&self.email)
    }

    /// The Keychain service name its secret is stored under.
    pub fn credential_service(&self) -> String {
        credential_service(&self.id)
    }

    /// Whether this account is a shared mailbox opened through a parent account's sign-in.
    pub fn is_shared(&self) -> bool {
        self.parent.is_some()
    }

    /// The account whose secret signs this one in (itself, or its parent).
    pub fn auth_account<'a>(&'a self, all: &'a [Account]) -> Option<&'a Account> {
        match &self.parent {
            None => Some(self),
            Some(pid) => all.iter().find(|a| &a.id == pid),
        }
    }
}

/// Device-local push/doorbell delivery state for an account (stored in `accounts.push_state`,
/// never synced to the vault).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PushState {
    /// Push doorbell is connected and healthy (`"on"`).
    On,
    /// Organisation or mailbox has IMAP disabled (`"imap_disabled"`).
    ImapDisabled,
    /// User has not consented to the IMAP scope yet (`"needs_consent"`).
    NeedsConsent,
    /// Tenant requires an administrator to approve the IMAP scope (`"admin_approval"`).
    AdminApproval,
    /// Another refusal or transient-classified permanent error (`"error:<detail>"`).
    Error(String),
}

impl PushState {
    pub fn as_db_str(&self) -> String {
        match self {
            Self::On => "on".into(),
            Self::ImapDisabled => "imap_disabled".into(),
            Self::NeedsConsent => "needs_consent".into(),
            Self::AdminApproval => "admin_approval".into(),
            Self::Error(msg) => format!("error:{msg}"),
        }
    }

    pub fn parse_db(s: &str) -> Option<Self> {
        let trimmed = s.trim();
        if trimmed.is_empty() {
            return None;
        }
        Some(match trimmed {
            "on" => Self::On,
            "imap_disabled" => Self::ImapDisabled,
            "needs_consent" => Self::NeedsConsent,
            "admin_approval" => Self::AdminApproval,
            other => match other.strip_prefix("error:") {
                Some(rest) => Self::Error(rest.to_owned()),
                None => Self::Error(other.to_owned()),
            },
        })
    }

    pub fn is_on(&self) -> bool {
        matches!(self, Self::On)
    }
}

/// The Keychain service name for an account's secret (app password or OAuth refresh token).
pub fn credential_service(id: &AccountId) -> String {
    format!("ai.pentelic.penmail.account.{}", id.as_str())
}

/// The role a mailbox plays, from IMAP SPECIAL-USE (RFC 6154) or the provider's own folders.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MailboxRole {
    Inbox,
    Sent,
    Drafts,
    Archive,
    Junk,
    Trash,
    All,
    Flagged,
    /// A user folder.
    Other,
}

impl MailboxRole {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Inbox => "inbox",
            Self::Sent => "sent",
            Self::Drafts => "drafts",
            Self::Archive => "archive",
            Self::Junk => "junk",
            Self::Trash => "trash",
            Self::All => "all",
            Self::Flagged => "flagged",
            Self::Other => "other",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "inbox" => Self::Inbox,
            "sent" => Self::Sent,
            "drafts" => Self::Drafts,
            "archive" => Self::Archive,
            "junk" => Self::Junk,
            "trash" => Self::Trash,
            "all" => Self::All,
            "flagged" => Self::Flagged,
            _ => Self::Other,
        }
    }
}

/// A folder (IMAP mailbox, Graph mail folder).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mailbox {
    pub id: MailboxId,
    pub account: AccountId,
    /// The provider's own name/path, e.g. `INBOX` or `Archive/2026`.
    pub remote_name: String,
    /// The last path segment, for display.
    pub name: String,
    pub role: MailboxRole,
    /// IMAP UIDVALIDITY; a change invalidates every stored UID.
    pub uid_validity: Option<u32>,
    pub unread: u32,
    pub total: u32,
}

/// A name and address, as in a From or To header.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Address {
    pub name: Option<String>,
    pub email: String,
}

impl Address {
    pub fn new(name: Option<&str>, email: impl Into<String>) -> Self {
        Self { name: name.map(str::to_owned).filter(|n| !n.trim().is_empty()), email: email.into() }
    }

    /// The display name, or the address when there is none.
    pub fn display(&self) -> &str {
        self.name.as_deref().unwrap_or(&self.email)
    }

    /// Up to two initials for an avatar.
    pub fn initials(&self) -> String {
        let src = self.display();
        let mut out: String =
            src.split(|c: char| c.is_whitespace() || c == '.' || c == '@').filter_map(|w| w.chars().next()).take(2).collect();
        if out.is_empty() {
            out.push('?');
        }
        out.to_uppercase()
    }
}

/// Message flags Penmail tracks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct Flags {
    pub seen: bool,
    pub flagged: bool,
    pub answered: bool,
    pub draft: bool,
    pub deleted: bool,
}

impl Flags {
    /// Packs into the integer stored in SQLite.
    pub const fn bits(self) -> i64 {
        (self.seen as i64)
            | (self.flagged as i64) << 1
            | (self.answered as i64) << 2
            | (self.draft as i64) << 3
            | (self.deleted as i64) << 4
    }

    pub const fn from_bits(b: i64) -> Self {
        Self { seen: b & 1 != 0, flagged: b & 2 != 0, answered: b & 4 != 0, draft: b & 8 != 0, deleted: b & 16 != 0 }
    }
}

/// A message's headers and metadata. The body lives on disk (see `pm-store`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageMeta {
    pub id: MessageId,
    pub account: AccountId,
    pub mailbox: MailboxId,
    /// IMAP UID (or 0 for providers without one).
    pub uid: u32,
    /// The provider's stable id, when it has one (Graph message id, Resend email id).
    pub remote_id: Option<String>,
    /// RFC 5322 Message-ID, without angle brackets.
    pub message_id: Option<String>,
    pub in_reply_to: Option<String>,
    pub references: Vec<String>,
    pub thread: ThreadId,
    pub from: Option<Address>,
    pub to: Vec<Address>,
    pub cc: Vec<Address>,
    pub subject: String,
    /// The first line or so of plain text.
    pub snippet: String,
    /// Unix seconds, from the Date header (or INTERNALDATE).
    pub date: i64,
    pub flags: Flags,
    pub size: u32,
    pub has_attachments: bool,
}

impl MessageMeta {
    pub fn unread(&self) -> bool {
        !self.flags.seen
    }
}

/// A sending identity: an address the person can send as, with its signature.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Identity {
    pub id: i64,
    pub account: AccountId,
    pub email: String,
    pub name: Option<String>,
    pub signature: Option<String>,
    pub is_default: bool,
}

/// Something the person does to a message. Applied to the local store at once (optimistic) and
/// recorded in the op log, which replays it against the provider.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MailAction {
    /// Mark read (`on`) or unread.
    Seen { on: bool },
    /// Star / flag, or clear it.
    Flagged { on: bool },
    /// Move to the account's folder with this role (Archive, Trash, Inbox, Junk …).
    MoveToRole { role: MailboxRole },
    /// Move to a specific folder.
    MoveTo { mailbox: MailboxId },
    /// Delete for good (from Trash).
    Expunge,
    /// Undo of a move that already reached the server: find the message (by Message-ID) in the
    /// folder it was moved to and move it back to `to`.
    Restore { to: MailboxId },
    /// Cross-account move: copy raw RFC 5322 source into another account's folder (IMAP APPEND
    /// or Graph create), then archive the source message in this account.
    CopyThenArchive { target_account: AccountId, target_mailbox: MailboxId, target_remote_name: String },
}

impl MailAction {
    /// Whether the message leaves its folder.
    pub const fn moves(&self) -> bool {
        matches!(self, Self::MoveToRole { .. } | Self::MoveTo { .. } | Self::Expunge | Self::Restore { .. } | Self::CopyThenArchive { .. })
    }

    /// The flags after applying this action to `f` (moves leave them alone).
    pub fn apply_flags(&self, mut f: Flags) -> Flags {
        match self {
            Self::Seen { on } => f.seen = *on,
            Self::Flagged { on } => f.flagged = *on,
            _ => {}
        }
        f
    }

    /// The action that undoes this one on a message whose flags were `before`, when there is a
    /// simple inverse (flag changes). Moves are undone by cancelling or [`MailAction::Restore`].
    pub fn inverse_flags(&self, before: Flags) -> Option<Self> {
        match self {
            Self::Seen { .. } => Some(Self::Seen { on: before.seen }),
            Self::Flagged { .. } => Some(Self::Flagged { on: before.flagged }),
            _ => None,
        }
    }

    /// Words for the status bar and the undo hint.
    pub fn describe(&self) -> &'static str {
        match self {
            Self::Seen { on: true } => "Marked read",
            Self::Seen { on: false } => "Marked unread",
            Self::Flagged { on: true } => "Starred",
            Self::Flagged { on: false } => "Unstarred",
            Self::MoveToRole { role: MailboxRole::Archive } => "Archived",
            Self::MoveToRole { role: MailboxRole::Trash } => "Moved to Trash",
            Self::MoveToRole { role: MailboxRole::Inbox } => "Moved to Inbox",
            Self::MoveToRole { .. } | Self::MoveTo { .. } | Self::CopyThenArchive { .. } => "Moved",
            Self::Expunge => "Deleted",
            Self::Restore { .. } => "Restored",
        }
    }
}

/// What a compose window was opened for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DraftKind {
    New,
    Reply,
    ReplyAll,
    Forward,
}

impl DraftKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::New => "new",
            Self::Reply => "reply",
            Self::ReplyAll => "reply_all",
            Self::Forward => "forward",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "reply" => Self::Reply,
            "reply_all" => Self::ReplyAll,
            "forward" => Self::Forward,
            _ => Self::New,
        }
    }
}

/// Where a draft is on its way out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DraftState {
    /// Being written (or reopened after an undo).
    #[default]
    Draft,
    /// Sent by the person, waiting out the undo window until `send_at`.
    Queued,
    /// Claimed by the outbox and being submitted.
    Sending,
    /// Submission failed; `error` says why. Stays as a draft to fix and retry.
    Failed,
    /// Send later (Plus): `send_at` is when it goes out. Providers that can hold mail (Graph,
    /// Resend) get it right after the undo window; otherwise Penmail's outbox sends it then.
    Scheduled,
}

impl DraftState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Queued => "queued",
            Self::Sending => "sending",
            Self::Failed => "failed",
            Self::Scheduled => "scheduled",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "queued" => Self::Queued,
            "sending" => Self::Sending,
            "failed" => Self::Failed,
            "scheduled" => Self::Scheduled,
            _ => Self::Draft,
        }
    }
}

/// An attachment queued on a local draft. The file stays on disk until sent.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DraftAttachment {
    /// Absolute local file path (may be empty in sample/headless scenes).
    pub path: String,
    pub filename: String,
    pub content_type: String,
    pub size: u64,
}

/// An attachment loaded into memory for outgoing MIME / API submission.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutgoingAttachment {
    pub filename: String,
    pub content_type: String,
    pub data: Vec<u8>,
}

/// A local correspondent derived strictly from stored mail headers (never uploaded).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Contact {
    pub account: AccountId,
    pub email: String,
    pub name: Option<String>,
    /// Unix seconds of the most recent message with this contact on `account`.
    pub last_seen: i64,
    pub msg_count: u32,
    /// Typical hour of day (0..23 UTC) when this contact sends messages, from local history.
    pub typical_hour: Option<u8>,
}

/// A reusable compose snippet or template (`;shortcut`), stored in the encrypted vault (Plus).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Template {
    pub id: String,
    pub title: String,
    /// Trigger shortcut including leading semicolon, e.g. `;export`.
    pub shortcut: String,
    pub body: String,
    pub updated_at: i64,
}

/// A message being written, kept in the local store until it is sent. Recipients are kept as
/// typed ("Mira Santos <mira@lakeside.example>, jordan@brightwater.example") and parsed on send.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Draft {
    pub id: String,
    /// The account it is sent through.
    pub account: AccountId,
    pub kind: DraftKind,
    pub from: Address,
    pub to: String,
    pub cc: String,
    pub bcc: String,
    pub subject: String,
    pub body: String,
    /// When true, `body` is authored in Markdown and compiled to multipart HTML + plaintext on send.
    #[serde(default)]
    pub markdown: bool,
    /// Local files attached to this draft.
    #[serde(default)]
    pub attachments: Vec<DraftAttachment>,
    /// Message-ID being answered, without angle brackets.
    pub in_reply_to: Option<String>,
    pub references: Vec<String>,
    /// The stored message this replies to or forwards.
    pub source: Option<MessageId>,
    pub state: DraftState,
    /// Unix seconds when a queued draft goes out (the end of the undo window).
    pub send_at: Option<i64>,
    pub error: Option<String>,
    /// Unix seconds.
    pub updated_at: i64,
}

/// Collapses whitespace and trims a plain-text body to a one-line snippet of at most `max`
/// characters.
pub fn snippet_of(text: &str, max: usize) -> String {
    let mut out = String::with_capacity(max.min(text.len()));
    let mut count = 0;
    let mut space = false;
    for line in text.lines() {
        // Quoted replies and signature separators add nothing to a snippet.
        let t = line.trim();
        if t.starts_with('>') {
            continue;
        }
        if t == "--" {
            break;
        }
        for ch in t.chars().chain(std::iter::once(' ')) {
            if ch.is_whitespace() {
                space = count > 0;
                continue;
            }
            if space {
                if count + 1 >= max {
                    break;
                }
                out.push(' ');
                count += 1;
                space = false;
            }
            if count >= max {
                break;
            }
            out.push(ch);
            count += 1;
        }
        if count >= max {
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags_round_trip() {
        for b in 0..32 {
            assert_eq!(Flags::from_bits(b).bits(), b);
        }
        let f = Flags { seen: true, flagged: true, ..Flags::default() };
        assert_eq!(Flags::from_bits(f.bits()), f);
    }

    #[test]
    fn snippet_skips_quotes_and_collapses_space() {
        let body = "Hi Alex,\n\n  Every time I click   Export it spins.\n> quoted\n-- \nsig";
        assert_eq!(snippet_of(body, 200), "Hi Alex, Every time I click Export it spins.");
        assert_eq!(snippet_of(body, 8).chars().count(), 8);
    }

    #[test]
    fn guesses_servers() {
        let s = ImapSettings::guess("someone@icloud.com").expect("guess");
        assert_eq!(s.imap.host, "imap.mail.me.com");
        let s = ImapSettings::guess("a@lakeside.example").expect("guess");
        assert_eq!(s.imap, Endpoint::new("imap.lakeside.example", 993, Security::Tls));
        assert!(ImapSettings::guess("nope").is_none());
    }

    #[test]
    fn initials() {
        assert_eq!(Address::new(Some("Mira Santos"), "m@x.example").initials(), "MS");
        assert_eq!(Address::new(None, "jordan@x.example").initials(), "JX");
    }

    #[test]
    fn actions_flags_and_inverses() {
        let before = Flags { seen: false, flagged: true, ..Flags::default() };
        let a = MailAction::Seen { on: true };
        assert!(a.apply_flags(before).seen);
        assert_eq!(a.inverse_flags(before), Some(MailAction::Seen { on: false }));
        assert_eq!(MailAction::Flagged { on: false }.inverse_flags(before), Some(MailAction::Flagged { on: true }));
        let arch = MailAction::MoveToRole { role: MailboxRole::Archive };
        assert!(arch.moves() && arch.inverse_flags(before).is_none());
        assert_eq!(arch.apply_flags(before), before);
        let json = serde_json::to_string(&arch).expect("json");
        assert_eq!(json, r#"{"kind":"move_to_role","role":"archive"}"#);
        assert_eq!(serde_json::from_str::<MailAction>(&json).expect("back"), arch);
    }

    #[test]
    fn draft_enums_round_trip() {
        for k in [DraftKind::New, DraftKind::Reply, DraftKind::ReplyAll, DraftKind::Forward] {
            assert_eq!(DraftKind::parse(k.as_str()), k);
        }
        for s in [DraftState::Draft, DraftState::Queued, DraftState::Sending, DraftState::Failed] {
            assert_eq!(DraftState::parse(s.as_str()), s);
        }
    }

    #[test]
    fn provider_round_trip() {
        for p in [ProviderKind::Imap, ProviderKind::Graph, ProviderKind::Resend, ProviderKind::Gmail] {
            assert_eq!(ProviderKind::parse(p.as_str()), Some(p));
        }
        assert!(ProviderKind::Imap.available(false));
        assert!(ProviderKind::Graph.available(false));
        assert!(!ProviderKind::Gmail.available(false));
        assert!(ProviderKind::Gmail.available(true));
    }
}
