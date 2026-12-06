//! The app's state: which screen shows, what the inbox lists, and the forms.

use std::collections::HashSet;
use std::time::SystemTime;

use pm_cloud::{Me, SignIn};
use pm_core::{Account, AccountId, Endpoint, ImapSettings, MailboxRole, MessageId, Security};
use pm_store::{ListFilter, ListItem};
use rune::TextEdit;

use crate::compose::{Compose, FromChoice, Outcome, Pending, UNDO_SECS};

/// Which full-window screen shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Before the worker has looked for a stored session.
    Loading,
    Welcome,
    /// The browser is open on pentelic.ai/sign-in.
    Waiting,
    Inbox,
}

/// A sheet over the inbox.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sheet {
    AddAccount,
}

/// The provider tiles on the add-account sheet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProviderChoice {
    ICloud,
    Fastmail,
    OtherImap,
    Microsoft,
    Resend,
    Gmail,
}

impl ProviderChoice {
    pub const ALL: [ProviderChoice; 6] = [
        ProviderChoice::ICloud,
        ProviderChoice::Fastmail,
        ProviderChoice::OtherImap,
        ProviderChoice::Microsoft,
        ProviderChoice::Resend,
        ProviderChoice::Gmail,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::ICloud => "iCloud Mail",
            Self::Fastmail => "Fastmail",
            Self::OtherImap => "Other IMAP / SMTP",
            Self::Microsoft => "Outlook / Microsoft 365",
            Self::Resend => "Resend Inboxes",
            Self::Gmail => "Gmail / Google Workspace",
        }
    }

    pub fn protocol(self) -> &'static str {
        match self {
            Self::ICloud => "App password · IMAP",
            Self::Fastmail => "App password · IMAP",
            Self::OtherImap => "Manual · Custom server",
            Self::Microsoft => "Coming soon · Microsoft Graph",
            Self::Resend => "Coming soon · Resend API",
            Self::Gmail => "Coming soon · after Google's review",
        }
    }

    /// IMAP tiles work in this build; the rest are on the way.
    pub fn available(self) -> bool {
        matches!(self, Self::ICloud | Self::Fastmail | Self::OtherImap)
    }

    pub fn default_servers(self) -> Option<(Endpoint, Endpoint)> {
        match self {
            Self::ICloud => {
                Some((Endpoint::new("imap.mail.me.com", 993, Security::Tls), Endpoint::new("smtp.mail.me.com", 587, Security::StartTls)))
            }
            Self::Fastmail => {
                Some((Endpoint::new("imap.fastmail.com", 993, Security::Tls), Endpoint::new("smtp.fastmail.com", 465, Security::Tls)))
            }
            _ => None,
        }
    }

    pub fn password_hint(self) -> &'static str {
        match self {
            Self::ICloud => "Make one at account.apple.com › Sign-In and Security › App-Specific Passwords",
            Self::Fastmail => "Make one under Fastmail Settings › Privacy & Security › App passwords",
            _ => "Use an app password if your provider offers one",
        }
    }
}

/// The add-account sheet.
#[derive(Clone, Debug)]
pub struct AddAccount {
    pub choice: ProviderChoice,
    /// Past the provider tiles, on the credentials form.
    pub form: bool,
    pub email: TextEdit,
    pub password: TextEdit,
    pub imap_host: TextEdit,
    pub imap_port: TextEdit,
    pub smtp_host: TextEdit,
    pub smtp_port: TextEdit,
    pub advanced: bool,
    pub busy: bool,
    pub error: Option<String>,
}

impl Default for AddAccount {
    fn default() -> Self {
        Self {
            choice: ProviderChoice::OtherImap,
            form: false,
            email: TextEdit::new(""),
            password: TextEdit::new(""),
            imap_host: TextEdit::new(""),
            imap_port: TextEdit::new("993"),
            smtp_host: TextEdit::new(""),
            smtp_port: TextEdit::new("465"),
            advanced: false,
            busy: false,
            error: None,
        }
    }
}

impl AddAccount {
    pub fn fail(&mut self, msg: String) {
        self.busy = false;
        self.error = Some(msg);
    }

    /// The servers the form will use: the provider's, the person's, or a guess from the address.
    pub fn settings(&self) -> Option<ImapSettings> {
        let email = self.email.text.trim();
        if !email.contains('@') {
            return None;
        }
        let mut s = ImapSettings::guess(email)?;
        if let Some((imap, smtp)) = self.choice.default_servers() {
            s.imap = imap;
            s.smtp = smtp;
        }
        let host = self.imap_host.text.trim();
        if !host.is_empty() {
            s.imap.host = host.to_owned();
        }
        if let Ok(p) = self.imap_port.text.trim().parse::<u16>() {
            s.imap.port = p;
            s.imap.security = if p == 143 { Security::StartTls } else { Security::Tls };
        }
        let host = self.smtp_host.text.trim();
        if !host.is_empty() {
            s.smtp.host = host.to_owned();
        }
        if let Ok(p) = self.smtp_port.text.trim().parse::<u16>() {
            s.smtp.port = p;
            s.smtp.security = if p == 465 { Security::Tls } else { Security::StartTls };
        }
        Some(s)
    }

    pub fn can_submit(&self) -> bool {
        !self.busy && self.settings().is_some() && !self.password.text.is_empty()
    }

    /// Fills the server fields from the provider or the address, unless the person typed some.
    pub fn prefill_servers(&mut self) {
        if let Some((imap, smtp)) = self.choice.default_servers() {
            self.imap_host = TextEdit::new(imap.host);
            self.imap_port = TextEdit::new(imap.port.to_string());
            self.smtp_host = TextEdit::new(smtp.host);
            self.smtp_port = TextEdit::new(smtp.port.to_string());
        }
    }
}

/// Sidebar selection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Folder {
    AllInboxes,
    Role(MailboxRole),
    Account(AccountId),
}

impl Folder {
    pub fn filter(&self) -> ListFilter {
        match self {
            Folder::AllInboxes => ListFilter::AllInboxes,
            Folder::Role(r) => ListFilter::Role(*r),
            Folder::Account(a) => ListFilter::AccountInbox(a.clone()),
        }
    }
}

/// The reader's content for the selected message.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Body {
    pub id: Option<MessageId>,
    /// HTML mail as a full, sanitized document for the WKWebView reader.
    pub html: Option<String>,
    /// The plain text. Plain-text mail is drawn natively from this; for HTML mail it is the
    /// fallback (headless runs, search).
    pub text: Option<String>,
    pub blocked_images: usize,
    /// Earlier messages of the thread, oldest first, shown collapsed above this one.
    pub earlier: Vec<pm_core::MessageMeta>,
}

pub struct AppState {
    pub phase: Phase,
    pub me: Option<Me>,
    pub sign_in: Option<SignIn>,
    pub sign_in_url: String,
    pub sign_in_error: Option<String>,
    pub copied: bool,
    pub sheet: Option<Sheet>,
    pub add: AddAccount,
    pub accounts: Vec<Account>,
    pub folder: Folder,
    pub items: Vec<ListItem>,
    pub unread: u32,
    pub selected: Option<usize>,
    pub body: Body,
    pub last_sync: Option<SystemTime>,
    pub syncing_accounts: HashSet<AccountId>,
    pub sync_errors: Vec<(AccountId, String)>,
    /// Set by `--scene` sample data: the view reads these instead of the store.
    pub sample: bool,
    /// List filters.
    pub unread_only: bool,
    pub attachments_only: bool,
    /// The reader webview has keyboard focus.
    pub reader_focused: bool,
    /// The reader shows this message id (the webview loaded it).
    pub shown: Option<MessageId>,
    /// The compose window, when open.
    pub compose: Option<Compose>,
    /// A sent message inside its undo window.
    pub pending: Option<Pending>,
    /// The last send's result, shown as a toast until dismissed or replaced.
    pub outcome: Option<Outcome>,
    /// Seconds on the UI clock (for the undo countdown in headless runs and tests).
    pub clock_now: Option<i64>,
}

impl AppState {
    pub fn new() -> Self {
        Self {
            phase: Phase::Loading,
            me: None,
            sign_in: None,
            sign_in_url: String::new(),
            sign_in_error: None,
            copied: false,
            sheet: None,
            add: AddAccount::default(),
            accounts: Vec::new(),
            folder: Folder::AllInboxes,
            items: Vec::new(),
            unread: 0,
            selected: None,
            body: Body::default(),
            last_sync: None,
            syncing_accounts: HashSet::new(),
            sync_errors: Vec::new(),
            sample: false,
            unread_only: false,
            attachments_only: false,
            reader_focused: false,
            shown: None,
            compose: None,
            pending: None,
            outcome: None,
            clock_now: None,
        }
    }

    pub fn set_me(&mut self, me: Me) {
        self.me = Some(me);
    }

    pub fn open_add_account(&mut self) {
        self.add = AddAccount::default();
        self.sheet = Some(Sheet::AddAccount);
    }

    pub fn syncing(&mut self, id: &AccountId, on: bool) {
        if on {
            self.syncing_accounts.insert(id.clone());
        } else {
            self.syncing_accounts.remove(id);
        }
        self.sync_errors.retain(|(a, _)| a != id);
    }

    pub fn sync_error(&mut self, id: &AccountId, msg: String) {
        self.syncing_accounts.remove(id);
        self.sync_errors.retain(|(a, _)| a != id);
        self.sync_errors.push((id.clone(), msg));
    }

    pub fn account(&self, id: &AccountId) -> Option<&Account> {
        self.accounts.iter().find(|a| &a.id == id)
    }

    pub fn selected_item(&self) -> Option<&ListItem> {
        self.selected.and_then(|i| self.items.get(i))
    }

    /// Indices of `items` the list shows under the chip filters.
    pub fn visible(&self) -> Vec<usize> {
        (0..self.items.len())
            .filter(|&n| {
                let m = &self.items[n].meta;
                (!self.unread_only || m.unread()) && (!self.attachments_only || m.has_attachments)
            })
            .collect()
    }

    pub fn folder_title(&self) -> String {
        match &self.folder {
            Folder::AllInboxes => "All Inboxes".into(),
            Folder::Role(MailboxRole::Sent) => "Sent".into(),
            Folder::Role(MailboxRole::Drafts) => "Drafts".into(),
            Folder::Role(r) => format!("{r:?}"),
            Folder::Account(a) => self.account(a).map(|a| a.label().to_owned()).unwrap_or_else(|| "Inbox".into()),
        }
    }

    pub fn set_folder(&mut self, f: Folder) {
        self.folder = f;
        self.selected = None;
        self.body = Body::default();
        if self.sample {
            return;
        }
        self.reload_from_store();
    }

    /// Re-reads accounts, the list and the selected body from the store.
    pub fn reload_from_store(&mut self) {
        if self.sample {
            return;
        }
        let Some(ctx) = crate::worker::ctx() else { return };
        let Some(store) = crate::worker::open_store(&ctx) else { return };
        self.accounts = store.accounts().unwrap_or_default();
        let keep = self.selected_item().map(|i| i.meta.id.clone());
        self.items = store.list(&self.folder.filter(), 500).unwrap_or_default();
        self.unread = store.unread_inbox_count().unwrap_or(0);
        self.selected =
            keep.and_then(|id| self.items.iter().position(|i| i.meta.id == id)).or(if self.items.is_empty() { None } else { Some(0) });
        self.load_selected_body(&store);
    }

    pub fn body_loaded(&mut self, id: &MessageId) {
        if self.selected_item().is_some_and(|i| &i.meta.id == id) {
            self.body.id = None;
            self.reload_from_store();
        }
    }

    pub fn select(&mut self, idx: usize) {
        if idx >= self.items.len() {
            return;
        }
        self.selected = Some(idx);
        if self.sample {
            self.body = crate::sample::body(&self.items[idx]);
            return;
        }
        let Some(ctx) = crate::worker::ctx() else { return };
        let Some(store) = crate::worker::open_store(&ctx) else { return };
        self.load_selected_body(&store);
    }

    fn load_selected_body(&mut self, store: &pm_store::Store) {
        let Some(item) = self.selected_item().cloned() else {
            self.body = Body::default();
            return;
        };
        if self.body.id.as_ref() == Some(&item.meta.id) {
            return;
        }
        let earlier: Vec<_> = store
            .thread(&item.meta.thread)
            .unwrap_or_default()
            .into_iter()
            .filter(|m| m.id != item.meta.id && m.date <= item.meta.date)
            .collect();
        match store.body(&item.meta.id) {
            Ok(Some(raw)) => self.body = Body { earlier, ..render_body(&item.meta.id, &raw) },
            _ => {
                self.body = Body { id: Some(item.meta.id.clone()), earlier, ..Body::default() };
                if let Some(account) = self.account(&item.meta.account).cloned() {
                    crate::worker::load_body(account, item.meta.clone());
                }
            }
        }
    }
}

// ───────────────────────────── compose ─────────────────────────────

impl AppState {
    /// Unix seconds; tests and headless scenes pin it.
    pub fn now_secs(&self) -> i64 {
        self.clock_now.unwrap_or_else(crate::compose::now)
    }

    /// Every address the person can send from.
    pub fn sender_choices(&self) -> Vec<FromChoice> {
        if self.sample {
            return crate::compose::from_choices(&self.accounts, |_| Vec::new());
        }
        let store = crate::worker::ctx().and_then(|c| crate::worker::open_store(&c));
        crate::compose::from_choices(&self.accounts, |a| store.as_ref().and_then(|s| s.identities(a).ok()).unwrap_or_default())
    }

    pub fn open_new_message(&mut self) {
        if self.compose.is_some() || self.accounts.is_empty() {
            return;
        }
        let account = match &self.folder {
            Folder::Account(a) => Some(a.clone()),
            _ => self.selected_item().map(|i| i.meta.account.clone()),
        };
        self.compose = Some(Compose::new_message(self.sender_choices(), account.as_ref()));
    }

    /// Reply, reply-all or forward to the selected message.
    pub fn open_answer(&mut self, kind: pm_core::DraftKind) {
        if self.compose.is_some() {
            return;
        }
        let Some(item) = self.selected_item().cloned() else { return };
        let body = self.body.text.clone().unwrap_or_else(|| item.meta.snippet.clone());
        let identity = if self.sample {
            None
        } else {
            crate::worker::ctx().and_then(|c| crate::worker::open_store(&c)).and_then(|s| s.reply_identity(&item.meta).ok().flatten())
        };
        let when = crate::ui::inbox::long_time(item.meta.date);
        self.compose = Some(Compose::answer(kind, self.sender_choices(), &item.meta, &body, identity.as_ref(), &when));
    }

    pub fn reopen_draft(&mut self, d: &pm_core::Draft) {
        self.compose = Some(Compose::from_draft(self.sender_choices(), d));
    }

    /// Writes the draft to the store when it changed.
    pub fn save_draft(&mut self) {
        let now = self.now_secs();
        let sample = self.sample;
        let Some(c) = self.compose.as_mut() else { return };
        if !c.dirty() {
            return;
        }
        let Some(d) = c.draft(now) else { return };
        c.saved = Some(c.fingerprint());
        c.saved_at = Some(now);
        if !sample {
            crate::worker::save_draft(d);
        }
    }

    /// Closes the window, keeping the draft (Escape, the close button).
    pub fn close_compose(&mut self) {
        self.save_draft();
        self.compose = None;
    }

    pub fn discard_compose(&mut self) {
        if let Some(c) = self.compose.take()
            && !self.sample
        {
            crate::worker::discard_draft(c.id);
        }
    }

    /// ⌘Return: checks the recipients, then queues the message for `UNDO_SECS` and closes the
    /// window. The outbox sends it when the window passes unless it's undone.
    pub fn send_compose(&mut self) {
        let now = self.now_secs();
        let Some(c) = self.compose.as_mut() else { return };
        if let Err(e) = c.validate() {
            c.error = Some(e);
            return;
        }
        let Some(d) = c.draft(now) else { return };
        let send_at = now + UNDO_SECS;
        self.pending = Some(Pending { draft: d.id.clone(), from: d.from.email.clone(), send_at });
        self.outcome = None;
        self.compose = None;
        if !self.sample {
            crate::worker::queue_send(d, send_at);
        }
    }

    /// Undo send from the toast (or `z`/⌘Z).
    pub fn undo_send(&mut self) -> bool {
        let Some(p) = self.pending.clone() else { return false };
        if self.now_secs() >= p.send_at + 2 {
            return false;
        }
        if self.sample {
            self.pending = None;
            return true;
        }
        crate::worker::undo_send(p.draft);
        true
    }

    /// The worker took the draft back (`Some`) or found it already on its way (`None`).
    pub fn undo_finished(&mut self, draft: Option<pm_core::Draft>) {
        if let Some(d) = draft {
            self.pending = None;
            if self.compose.is_none() {
                self.reopen_draft(&d);
            }
        }
    }

    pub fn send_finished(&mut self, draft: &str, outcome: Outcome) {
        if self.pending.as_ref().is_some_and(|p| p.draft == draft) {
            self.pending = None;
        }
        self.outcome = Some(outcome);
        self.reload_from_store();
    }

    /// Reopens a failed send to fix and retry.
    pub fn retry_failed(&mut self) {
        let Some(Outcome::Failed { .. }) = &self.outcome else { return };
        if self.sample || self.compose.is_some() {
            return;
        }
        let failed = crate::worker::ctx()
            .and_then(|c| crate::worker::open_store(&c))
            .and_then(|s| s.drafts().ok())
            .and_then(|ds| ds.into_iter().find(|d| d.state == pm_core::DraftState::Failed));
        if let Some(d) = failed {
            self.outcome = None;
            self.reopen_draft(&d);
        }
    }
}

/// Parses and sanitizes a cached source for the reader.
pub fn render_body(id: &MessageId, raw: &[u8]) -> Body {
    let parsed = pm_sync::parse::body(raw);
    let (html, blocked) = match &parsed.html {
        Some(h) => {
            let s = pm_render::sanitize(h, pm_render::Options::default());
            (Some(pm_render::document(&s.html)), s.blocked_images)
        }
        None => (None, 0),
    };
    Body { id: Some(id.clone()), html, text: Some(parsed.text), blocked_images: blocked, earlier: Vec::new() }
}

/// The Mac's name for the device list ("Alex's MacBook Pro").
pub fn device_name() -> String {
    #[cfg(target_os = "macos")]
    if let Ok(out) = std::process::Command::new("/usr/sbin/scutil").args(["--get", "ComputerName"]).output() {
        let n = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        if !n.is_empty() {
            return n;
        }
    }
    "Mac".into()
}
