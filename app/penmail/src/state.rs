//! The app's state: which screen shows, what the inbox lists, and the forms.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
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
    /// The "Move to…" folder picker for the selected message.
    Move,
    /// The snooze picker for the selected message.
    Snooze,
}

/// One step `z` can take back.
#[derive(Clone, Debug)]
pub enum Undo {
    /// A mail action in the op log.
    Op { op: i64, what: &'static str },
    /// A snooze (undo wakes it).
    Snooze { message: MessageId },
    /// Sample data (headless): the item as it was, and where.
    Sample { index: usize, item: Box<ListItem>, what: &'static str },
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
            Self::Microsoft => "Sign in · Microsoft Graph",
            Self::Resend => "API key · Resend Receiving",
            Self::Gmail => "Coming soon · after Google's review",
        }
    }

    /// Everything but Gmail works in this build.
    pub fn available(self) -> bool {
        !matches!(self, Self::Gmail)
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
    /// The Microsoft sign-in URL while the browser is open (to copy if it didn't open).
    pub oauth_url: Option<String>,
    /// Resend: more receiving addresses on the domain, comma-separated.
    pub aliases: TextEdit,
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
            oauth_url: None,
            aliases: TextEdit::new(""),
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
        // The dev (staging) build talks plaintext to local test servers on loopback (GreenMail,
        // Dovecot); production never does.
        if cfg!(feature = "dev") {
            for (e, tls_port) in [(&mut s.imap, 993), (&mut s.smtp, 465)] {
                let loopback = matches!(e.host.as_str(), "127.0.0.1" | "localhost" | "::1");
                if loopback && e.port != tls_port && e.port != 143 && e.port != 587 {
                    e.security = Security::Plain;
                }
            }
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
    /// Search results for a query (as typed).
    Search(String),
    /// Every snoozed message.
    Snoozed,
}

impl Folder {
    pub fn filter(&self) -> ListFilter {
        match self {
            Folder::AllInboxes | Folder::Search(_) => ListFilter::AllInboxes,
            Folder::Snoozed => ListFilter::Snoozed,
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
    /// The theme last loaded into the HTML reader webview.
    pub shown_theme: Option<pm_render::Theme>,
    /// The compose window, when open.
    pub compose: Option<Compose>,
    /// A sent message inside its undo window.
    pub pending: Option<Pending>,
    /// The last send's result, shown as a toast until dismissed or replaced.
    pub outcome: Option<Outcome>,
    /// Seconds on the UI clock (for the undo countdown in headless runs and tests).
    pub clock_now: Option<i64>,
    /// Mail actions `z` can undo, newest last.
    pub undo: Vec<Undo>,
    /// A one-line note in the status bar ("Archived · z to undo", an error).
    pub notice: Option<(String, bool)>,
    /// Folders offered by the move picker: (mailbox id, label).
    pub move_targets: Vec<(pm_core::MailboxId, String)>,
    /// How much of the inboxes is stored locally (the sync-coverage indicator).
    pub coverage: pm_store::Coverage,
    /// The toolbar search field.
    pub search: TextEdit,
    /// Where to go back to when search closes.
    pub before_search: Option<Folder>,
    /// The ⌘K command palette, when open.
    pub palette: Option<crate::palette::Palette>,
    /// The keyboard shortcuts sheet (`?`).
    pub shortcuts: bool,
    /// The sample inbox, for searching headless scenes.
    pub sample_items: Vec<ListItem>,
    /// `g` was pressed: the next letter picks a folder.
    pub go_chord: bool,
    /// The plan-limit sheet, when one is showing.
    pub limit: Option<crate::account::Limit>,
    /// Working from cached limits: (days since the cloud last answered, days of grace left).
    pub offline: Option<(i64, i64)>,
    /// Encrypted setup sync on this Mac.
    pub vault: crate::encryption::Vault,
    /// Another Mac asks this one to approve it.
    pub approval: Option<crate::encryption::Approval>,
    /// When the setup last synced.
    pub vault_synced_at: Option<SystemTime>,
    /// Settings, when open (over the inbox).
    pub settings: Option<crate::settings::Settings>,
    /// Settings → Privacy: opt-in crash reports (device preference).
    pub crash_reports: bool,
    /// Settings → Devices: approve new devices from this Mac (device preference).
    pub approve_devices: bool,
    /// Settings > Appearance: Dark, Light or System (device preference).
    pub appearance: crate::theme::Appearance,
    /// Last `cx.system_dark()` observed by the view, so key/poll handlers know the live theme.
    last_system_dark: AtomicBool,
    /// "Sign out of Penmail?" is showing.
    pub confirm_sign_out: bool,
    /// The offline banner was dismissed for this launch.
    pub offline_dismissed: bool,
    /// One-shot motion cues from the latest triage action (row exits, star and dot pops, the
    /// undo toast).
    pub fx: crate::motion::Fx,
    /// The sidebar is tucked away (toolbar toggle).
    pub sidebar_hidden: bool,
    /// Sample runs: the last sent draft, which undo send hands back.
    pub sample_sent: Option<Compose>,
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
            shown_theme: None,
            compose: None,
            pending: None,
            outcome: None,
            clock_now: None,
            undo: Vec::new(),
            notice: None,
            move_targets: Vec::new(),
            coverage: pm_store::Coverage::default(),
            search: TextEdit::new(""),
            before_search: None,
            palette: None,
            shortcuts: false,
            sample_items: Vec::new(),
            go_chord: false,
            limit: None,
            offline: None,
            offline_dismissed: false,
            fx: crate::motion::Fx::default(),
            sidebar_hidden: false,
            sample_sent: None,
            confirm_sign_out: false,
            vault: crate::encryption::Vault::Unknown,
            settings: None,
            crash_reports: false,
            approve_devices: true,
            appearance: crate::theme::cli_appearance().unwrap_or_default(),
            last_system_dark: AtomicBool::new(true),
            approval: None,
            vault_synced_at: None,
        }
    }

    pub fn set_me(&mut self, me: Me) {
        self.me = Some(me);
        self.offline = None;
    }

    /// Records the latest OS/Rune `system_dark` value seen during `ui::view`.
    pub fn record_system_dark(&self, dark: bool) {
        self.last_system_dark.store(dark, Ordering::Relaxed);
    }

    /// Whether the UI should render in Dark mode given `system_dark`.
    pub fn effective_dark(&self, system_dark: bool) -> bool {
        self.appearance.is_dark(system_dark)
    }

    /// Whether the UI is currently rendered in Dark mode (using the last observed `system_dark`).
    pub fn is_dark(&self) -> bool {
        self.effective_dark(self.last_system_dark.load(Ordering::Relaxed))
    }

    /// Switches the appearance preference live without restarting, updates native window/app
    /// chrome, and persists `pref.appearance` in the local store.
    pub fn set_appearance(&mut self, appearance: crate::theme::Appearance, tx: &mut rune::Tx) {
        self.appearance = appearance;
        let scheme = appearance.color_scheme();
        tx.set_color_scheme(scheme);
        if !self.sample {
            crate::worker::set_color_scheme(scheme);
            crate::worker::set_pref(crate::account::keys::APPEARANCE, appearance.as_str());
        }
    }

    /// Toggles live between Dark and Light based on the currently rendered theme.
    pub fn toggle_theme(&mut self, tx: &mut rune::Tx) {
        let next = if self.is_dark() { crate::theme::Appearance::Light } else { crate::theme::Appearance::Dark };
        self.set_appearance(next, tx);
    }

    /// Opens Settings at `section` and loads what it shows.
    pub fn open_settings(&mut self, section: crate::settings::Section) {
        self.settings = Some(crate::settings::Settings::new(section));
        if !self.sample {
            crate::worker::settings_opened(section);
        }
    }

    /// The sample account for headless scenes.
    pub fn sample_me(&mut self) {
        self.me = serde_json::from_value(serde_json::json!({
            "user": {"id": "u-sample", "email": "me@alexrivera.example", "name": "Alex Rivera"},
            "plan": "free", "plan_limits": {"devices": 2, "mailboxes": 3, "provider_rules": 10},
            "founder": false, "devices_used": 2
        }))
        .ok();
    }

    /// A vault sync finished; changes from other Macs are in the store.
    pub fn vault_synced(&mut self, applied: crate::vault::Applied) {
        self.vault_synced_at = Some(SystemTime::now());
        if !applied.mailboxes_added.is_empty() {
            let n = applied.mailboxes_added.len();
            self.notice = Some((
                format!(
                    "{n} mailbox{} arrived from your other Mac. Sign in to {} once on this Mac to start syncing mail.",
                    if n == 1 { "" } else { "es" },
                    if n == 1 { "it" } else { "each" }
                ),
                false,
            ));
        }
        if applied.changes > 0 {
            self.reload_from_store();
        }
    }

    /// The cloud can't be reached: carry on with the cached plan and say so.
    pub fn working_offline(&mut self, cached: Option<crate::account::CachedMe>, now: i64) {
        if let Some(c) = cached {
            self.offline = Some((c.days_offline(now), c.grace_days_left(now)));
            if self.me.is_none() {
                self.me = Some(c.me);
            }
        } else {
            self.offline = Some((0, 30));
        }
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

    /// The `n`th visible item: O(1) with no chip filter on, so a 10k-row list doesn't rebuild
    /// `visible()` once per row.
    pub fn visible_at(&self, n: usize) -> Option<usize> {
        if !self.unread_only && !self.attachments_only {
            return (n < self.items.len()).then_some(n);
        }
        self.visible().get(n).copied()
    }

    pub fn folder_title(&self) -> String {
        match &self.folder {
            Folder::AllInboxes => "All Inboxes".into(),
            Folder::Role(MailboxRole::Sent) => "Sent".into(),
            Folder::Role(MailboxRole::Drafts) => "Drafts".into(),
            Folder::Role(r) => format!("{r:?}"),
            Folder::Account(a) => self.account(a).map(|a| a.label().to_owned()).unwrap_or_else(|| "Inbox".into()),
            Folder::Search(_) => "Search".into(),
            Folder::Snoozed => "Snoozed".into(),
        }
    }

    pub fn set_folder(&mut self, f: Folder) {
        self.fx.exit = crate::motion::RowExit::Fade;
        self.folder = f;
        self.selected = None;
        self.body = Body::default();
        if self.sample {
            if self.folder == Folder::Snoozed {
                self.items.clear();
            } else if !self.searching() {
                self.items = self.sample_items.clone();
                if !self.items.is_empty() {
                    self.select(0);
                }
            }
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
        self.items = match &self.folder {
            Folder::Search(q) => store.search_query(&pm_store::query::parse(q), 500).unwrap_or_default(),
            f => store.list(&f.filter(), 500).unwrap_or_default(),
        };
        self.unread = store.unread_inbox_count().unwrap_or(0);
        self.coverage = store.coverage_by_role(MailboxRole::Inbox).unwrap_or_default();
        self.selected =
            keep.and_then(|id| self.items.iter().position(|i| i.meta.id == id)).or(if self.items.is_empty() { None } else { Some(0) });
        self.load_selected_body(&store);
    }

    /// Reloads the list after a sync and marks rows new above the old first one as arrivals
    /// (they enter from −10 pt with a flash of accent hairline). Returns whether any arrived.
    pub fn reload_arrivals(&mut self) -> bool {
        if self.sample {
            return self.sample_arrival();
        }
        let before = self.items.first().map(|i| i.meta.id.clone());
        let had = self.items.len();
        self.reload_from_store();
        let Some(before) = before else { return false };
        let new: Vec<MessageId> = self.items.iter().take_while(|i| i.meta.id != before).map(|i| i.meta.id.clone()).collect();
        if new.is_empty() || had == 0 {
            return false;
        }
        self.fx.next();
        self.fx.exit = crate::motion::RowExit::Fade;
        self.fx.arrived = new;
        true
    }

    /// Sample runs: a new message lands at the top, as a sync would bring it (the `arrive`
    /// scene plays it on F12 for recordings).
    fn sample_arrival(&mut self) -> bool {
        let Some(mut it) = self.sample_items.get(1).cloned() else { return false };
        let n = self.items.len() as u32 + 1000;
        it.meta.id = MessageId::imap(&it.meta.mailbox, 9, n);
        it.meta.thread = pm_core::ThreadId::new(it.meta.id.as_str());
        it.meta.date = crate::sample::now();
        it.meta.from = Some(pm_core::Address::new(Some("Priya Shah"), "priya@harbor.example"));
        it.meta.subject = "Signed contract attached".into();
        it.meta.snippet = "Countersigned copy attached. Kick-off on the 14th works for us.".into();
        it.meta.flags.seen = false;
        let sel = self.selected.map(|k| k + 1);
        self.items.insert(0, it.clone());
        self.selected = sel;
        self.unread += 1;
        self.fx.next();
        self.fx.unread_rose = true;
        self.fx.exit = crate::motion::RowExit::Fade;
        self.fx.arrived = vec![it.meta.id];
        true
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

// ───────────────────────────── snooze ─────────────────────────────

impl AppState {
    /// `h`: the snooze picker for the selected message.
    pub fn open_snooze(&mut self) {
        if self.selected_item().is_some() {
            self.sheet = Some(Sheet::Snooze);
        }
    }

    /// Sample scenes use UTC so snapshots don't depend on the Mac's time zone.
    pub fn snooze_offset(&self) -> time::UtcOffset {
        if self.sample { time::UtcOffset::UTC } else { crate::snooze::local_offset() }
    }

    pub fn snooze_presets(&self) -> Vec<crate::snooze::Preset> {
        crate::snooze::presets(self.now_secs(), self.snooze_offset())
    }

    /// Snoozes the selected message until `until`: it leaves the inbox and comes back unread.
    pub fn snooze_selected(&mut self, until: i64) {
        self.sheet = None;
        let Some(idx) = self.selected else { return };
        let Some(item) = self.items.get(idx).cloned() else { return };
        let when = crate::snooze::until_label(until, self.now_secs(), self.snooze_offset());
        let n = self.fx.next();
        self.fx.exit = crate::motion::RowExit::Fold;
        self.fx.snooze = n;
        self.fx.haptics.push(crate::motion::haptic::SNOOZE);
        self.toast(&format!("Snoozed until {when}"));
        if self.sample {
            self.undo.push(Undo::Sample { index: idx, item: Box::new(item), what: "Snoozed" });
            self.items.remove(idx);
            self.after_remove(idx);
            self.notice = Some((format!("Snoozed until {when} · z to undo"), false));
            return;
        }
        let Some(store) = crate::worker::ctx().and_then(|c| crate::worker::open_store(&c)) else { return };
        match store.snooze(&item.meta.id, until, self.now_secs()) {
            Ok(()) => {
                self.undo.push(Undo::Snooze { message: item.meta.id.clone() });
                self.notice = Some((format!("Snoozed until {when} · z to undo"), false));
                let keep =
                    self.items.get(idx + 1).or_else(|| idx.checked_sub(1).and_then(|p| self.items.get(p))).map(|i| i.meta.id.clone());
                self.body = Body::default();
                self.reload_keep(keep);
                crate::worker::kick_snoozes();
                crate::sync::kick();
            }
            Err(e) => self.notice = Some((format!("Couldn't snooze: {e}"), true)),
        }
    }

    /// Snoozes ended: they're back in the inbox.
    pub fn snoozes_woke(&mut self, n: usize) {
        if n > 0 {
            self.notice = Some((format!("{n} snoozed message{} back in your inbox", if n == 1 { " is" } else { "s are" }), false));
        }
        self.reload_from_store();
    }
}

// ───────────────────────────── search ─────────────────────────────

impl AppState {
    pub fn searching(&self) -> bool {
        matches!(self.folder, Folder::Search(_))
    }

    /// Runs what's in the search field (live, as it's typed). An empty field shows the folder
    /// it started from.
    pub fn run_search(&mut self) {
        let q = self.search.text.trim().to_owned();
        if q.is_empty() {
            if let Some(f) = self.before_search.take() {
                self.set_folder(f);
            }
            return;
        }
        if !self.searching() {
            self.before_search = Some(self.folder.clone());
        }
        self.folder = Folder::Search(q.clone());
        self.selected = None;
        self.body = Body::default();
        if self.sample {
            let parsed = pm_store::query::parse(&q);
            self.items = self.sample_items.iter().filter(|i| sample_matches(&parsed, i)).cloned().collect();
            if !self.items.is_empty() {
                self.select(0);
            }
            return;
        }
        self.reload_from_store();
    }

    /// Escape in the field: clears it and goes back.
    pub fn close_search(&mut self) {
        self.search = TextEdit::new("");
        if let Some(f) = self.before_search.take() {
            self.set_folder(f);
        } else if self.searching() {
            self.set_folder(Folder::AllInboxes);
        }
    }

    /// Search from the palette or a chip: puts `q` in the field and runs it.
    pub fn search_for(&mut self, q: &str) {
        self.search = TextEdit::new(q);
        self.run_search();
    }
}

/// The same matching as the store's search, for the sample inbox (headless scenes and tests).
fn sample_matches(q: &pm_store::query::Query, i: &ListItem) -> bool {
    let m = &i.meta;
    let lc = |s: &str| s.to_lowercase();
    let from = m.from.as_ref().map(|f| lc(&format!("{} {}", f.name.clone().unwrap_or_default(), f.email))).unwrap_or_default();
    let to =
        lc(&m.to.iter().chain(&m.cc).map(|a| format!("{} {}", a.name.clone().unwrap_or_default(), a.email)).collect::<Vec<_>>().join(" "));
    let all = format!("{} {from} {to} {}", lc(&m.subject), lc(&m.snippet));
    q.words.iter().all(|w| all.contains(&lc(w)))
        && !q.not_words.iter().any(|w| all.contains(&lc(w)))
        && q.from.iter().all(|v| from.contains(&lc(v)))
        && q.to.iter().all(|v| to.contains(&lc(v)))
        && q.subject.iter().all(|v| lc(&m.subject).contains(&lc(v)))
        && q.has_attachment.is_none_or(|h| m.has_attachments == h)
        && q.unread.is_none_or(|u| m.unread() == u)
        && q.starred.is_none_or(|st| m.flags.flagged == st)
        && q.folder.as_deref().is_none_or(|f| f == "inbox")
}

// ───────────────────────────── mail actions ─────────────────────────────

impl AppState {
    /// Applies `action` to the selected message: the store changes at once, the op log carries
    /// it to the server, and `z` can take it back. Moves select the next message.
    pub fn act(&mut self, action: pm_core::MailAction) {
        let Some(idx) = self.selected else { return };
        let Some(item) = self.items.get(idx).cloned() else { return };
        let what = action.describe();
        self.cue(&item.meta.id, &action);
        if self.sample {
            self.undo.push(Undo::Sample { index: idx, item: Box::new(item.clone()), what });
            if action.moves() {
                self.items.remove(idx);
                self.after_remove(idx);
            } else {
                self.items[idx].meta.flags = action.apply_flags(item.meta.flags);
            }
            self.unread = self.items.iter().filter(|i| i.meta.unread()).count() as u32;
            self.notice = Some((format!("{what} · z to undo"), false));
            return;
        }
        let Some(ctx) = crate::worker::ctx() else { return };
        let Some(mut store) = crate::worker::open_store(&ctx) else { return };
        match store.apply_action(&item.meta.id, &action, crate::compose::now()) {
            Ok(op) => {
                self.undo.push(Undo::Op { op, what });
                self.undo.truncate_front(50);
                self.notice = Some((format!("{what} · z to undo"), false));
                if action.moves() {
                    self.body = Body::default();
                    let keep =
                        self.items.get(idx + 1).or_else(|| idx.checked_sub(1).and_then(|p| self.items.get(p))).map(|i| i.meta.id.clone());
                    self.reload_keep(keep);
                } else {
                    self.reload_from_store();
                }
                crate::worker::kick_ops();
            }
            Err(e) => self.notice = Some((format!("Couldn't do that: {e}"), true)),
        }
    }

    /// Leaves the motion cues for `action` on `id`: how the row leaves, what pops, the toast.
    fn cue(&mut self, id: &MessageId, action: &pm_core::MailAction) {
        use crate::motion::RowExit;
        let n = self.fx.next();
        self.fx.unread_rose = matches!(action, pm_core::MailAction::Seen { on: false });
        self.fx.exit = if action.moves() { RowExit::Slide } else { RowExit::Fade };
        match action {
            pm_core::MailAction::Flagged { on } => self.fx.star = Some((id.clone(), *on, n)),
            pm_core::MailAction::Seen { on } => self.fx.read = Some((id.clone(), !*on, n)),
            _ => {}
        }
        if action.moves() {
            let who = self.selected_item().and_then(|it| it.meta.from.as_ref()).map(|f| f.display().to_owned()).unwrap_or_default();
            let what = action.describe();
            self.toast(&if who.is_empty() { what.to_owned() } else { format!("{what} · {who}") });
        }
    }

    /// Shows the undo toast for a triage action.
    pub fn toast(&mut self, what: &str) {
        self.fx.toast = Some(crate::motion::Toast {
            text: what.to_owned(),
            until: self.now_secs() + crate::motion::TOAST_SECS,
            shown: crate::motion::TOAST_SECS,
            seq: self.fx.seq,
        });
    }

    fn after_remove(&mut self, idx: usize) {
        self.selected = if self.items.is_empty() { None } else { Some(idx.min(self.items.len() - 1)) };
        self.body = match self.selected {
            Some(n) if self.sample => crate::sample::body(&self.items[n]),
            _ => Body::default(),
        };
    }

    pub fn archive(&mut self) {
        if self.selected_mailbox_role() == Some(MailboxRole::Archive) {
            self.act(pm_core::MailAction::MoveToRole { role: MailboxRole::Inbox });
        } else {
            self.act(pm_core::MailAction::MoveToRole { role: MailboxRole::Archive });
        }
    }

    /// `#`: to Trash, or for good when it's already there.
    pub fn delete(&mut self) {
        if self.selected_mailbox_role() == Some(MailboxRole::Trash) {
            self.act(pm_core::MailAction::Expunge);
        } else {
            self.act(pm_core::MailAction::MoveToRole { role: MailboxRole::Trash });
        }
    }

    pub fn toggle_star(&mut self) {
        if let Some(it) = self.selected_item() {
            let on = !it.meta.flags.flagged;
            self.act(pm_core::MailAction::Flagged { on });
        }
    }

    pub fn toggle_read(&mut self) {
        if let Some(it) = self.selected_item() {
            let on = !it.meta.flags.seen;
            self.act(pm_core::MailAction::Seen { on });
        }
    }

    fn selected_mailbox_role(&self) -> Option<MailboxRole> {
        let it = self.selected_item()?;
        if self.sample {
            return Some(MailboxRole::Inbox);
        }
        let store = crate::worker::ctx().and_then(|c| crate::worker::open_store(&c))?;
        store.mailboxes(&it.meta.account).ok()?.into_iter().find(|m| m.id == it.meta.mailbox).map(|m| m.role)
    }

    /// `v`: the folder picker for the selected message.
    pub fn open_move(&mut self) {
        let Some(it) = self.selected_item().cloned() else { return };
        self.move_targets = if self.sample {
            ["Archive", "Receipts", "Projects/Fernhill", "Junk", "Trash"]
                .iter()
                .map(|n| (pm_core::MailboxId::for_remote(&it.meta.account, n), (*n).to_owned()))
                .collect()
        } else {
            crate::worker::ctx()
                .and_then(|c| crate::worker::open_store(&c))
                .and_then(|s| s.mailboxes(&it.meta.account).ok())
                .unwrap_or_default()
                .into_iter()
                .filter(|m| m.id != it.meta.mailbox && !matches!(m.role, MailboxRole::Drafts | MailboxRole::All | MailboxRole::Flagged))
                .map(|m| (m.id, m.remote_name))
                .collect()
        };
        self.sheet = Some(Sheet::Move);
    }

    pub fn move_to(&mut self, n: usize) {
        self.sheet = None;
        if let Some((id, _)) = self.move_targets.get(n).cloned() {
            self.act(pm_core::MailAction::MoveTo { mailbox: id });
        }
    }

    /// `z`: undoes the newest action (an undo-send countdown comes first).
    pub fn undo_last(&mut self) -> bool {
        if self.pending.is_some() {
            return self.undo_send();
        }
        let Some(u) = self.undo.pop() else { return false };
        self.fx.next();
        self.fx.exit = crate::motion::RowExit::Fade;
        self.fx.toast = None;
        match u {
            Undo::Sample { index, item, what } => {
                let index = index.min(self.items.len());
                if self.items.get(index).is_some_and(|i| i.meta.id == item.meta.id) {
                    self.items[index] = *item;
                } else {
                    self.items.insert(index, *item);
                }
                self.selected = Some(index);
                self.body = crate::sample::body(&self.items[index]);
                self.unread = self.items.iter().filter(|i| i.meta.unread()).count() as u32;
                self.notice = Some((format!("Undid: {what}"), false));
            }
            Undo::Snooze { message } => {
                if let Some(store) = crate::worker::ctx().and_then(|c| crate::worker::open_store(&c)) {
                    let _ = store.unsnooze(&message);
                }
                crate::sync::kick();
                self.notice = Some(("Undid: Snoozed".into(), false));
                self.reload_keep(Some(message));
            }
            Undo::Op { op, what } => {
                let Some(ctx) = crate::worker::ctx() else { return false };
                let Some(mut store) = crate::worker::open_store(&ctx) else { return false };
                let message = store.op(op).ok().flatten().map(|o| o.message);
                if let Err(e) = store.undo_op(op, crate::compose::now()) {
                    self.notice = Some((format!("Couldn't undo: {e}"), true));
                    return true;
                }
                self.notice = Some((format!("Undid: {what}"), false));
                self.reload_keep(message);
                crate::worker::kick_ops();
            }
        }
        true
    }

    /// The op runner finished some ops: refresh, and say so when the server refused one.
    pub fn ops_finished(&mut self, outcomes: Vec<pm_sync::OpOutcome>) {
        if let Some(e) = outcomes.iter().find_map(|o| o.result.as_ref().err().filter(|_| !o.retrying)) {
            self.notice = Some((format!("The server refused a change, so it was undone: {e}"), true));
        } else if outcomes.iter().any(|o| o.retrying) {
            self.notice = Some(("Offline · changes will sync when the server is back".into(), true));
        }
        self.reload_from_store();
    }

    /// Reloads the list, keeping `keep` selected when it's still there.
    fn reload_keep(&mut self, keep: Option<MessageId>) {
        if let Some(n) = keep.and_then(|k| self.items.iter().position(|i| i.meta.id == k)) {
            self.selected = Some(n);
        }
        self.reload_from_store();
    }
}

trait TruncateFront {
    fn truncate_front(&mut self, n: usize);
}

impl<T> TruncateFront for Vec<T> {
    fn truncate_front(&mut self, n: usize) {
        if self.len() > n {
            self.drain(..self.len() - n);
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

    /// Undo send handed the draft back: reopen it, rewinding into place (`undo-composer-in`).
    fn restore_draft(&mut self, d: &pm_core::Draft) {
        let mut c = Compose::from_draft(self.sender_choices(), d);
        c.restored = Some(c.fingerprint());
        self.compose = Some(c);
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
        let sent = self.compose.take();
        if self.sample {
            // Sample runs have no outbox to hand the draft back: keep it for undo.
            self.sample_sent = sent;
        }
        if !self.sample {
            crate::worker::queue_send(d, send_at);
        }
    }

    /// Send later (Plus): queues the message for `at`. Free accounts get the calm upsell instead.
    pub fn send_later(&mut self, at: i64) {
        let test = cfg!(debug_assertions) && std::env::var_os("PENMAIL_SEND_LATER_SECS").is_some();
        if !self.me.as_ref().is_some_and(|m| m.is_plus()) && !test {
            let (name, blurb) = crate::account::features::SEND_LATER;
            if let Some(c) = self.compose.as_mut() {
                c.later_open = false;
            }
            self.limit = Some(crate::account::Limit::Feature { name, blurb });
            return;
        }
        let now = self.now_secs();
        let Some(c) = self.compose.as_mut() else { return };
        c.later_open = false;
        if let Err(e) = c.validate() {
            c.error = Some(e);
            return;
        }
        let Some(d) = c.draft(now) else { return };
        let from = d.from.email.clone();
        self.compose = None;
        let when = crate::snooze::until_label(at, now, self.snooze_offset());
        self.notice = Some((format!("Scheduled for {when} from {from}"), false));
        if !self.sample {
            crate::worker::schedule_send(d, at);
        }
    }

    /// Whether the account behind the open draft can hold mail itself (so it goes out with the
    /// Mac off): Microsoft Graph and Resend.
    pub fn compose_provider_holds(&self) -> bool {
        let Some(c) = &self.compose else { return false };
        let Some(ch) = c.choice() else { return false };
        self.account(&ch.account).is_some_and(|a| matches!(a.provider, pm_core::ProviderKind::Graph | pm_core::ProviderKind::Resend))
    }

    /// Undo send from the toast (or `z`/⌘Z).
    pub fn undo_send(&mut self) -> bool {
        let Some(p) = self.pending.clone() else { return false };
        if self.now_secs() >= p.send_at + 2 {
            return false;
        }
        self.fx.haptics.push(crate::motion::haptic::UNDO_SEND);
        if self.sample {
            self.pending = None;
            if let Some(mut c) = self.sample_sent.take() {
                c.restored = Some(c.fingerprint());
                self.compose = Some(c);
            }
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
                self.restore_draft(&d);
            }
        }
    }

    pub fn send_finished(&mut self, draft: &str, outcome: Outcome) {
        match &outcome {
            Outcome::Sent { .. } => self.fx.haptics.push(crate::motion::haptic::SENT),
            Outcome::Failed { .. } => {
                self.fx.haptics.push(crate::motion::haptic::ERROR);
                self.fx.knock = true;
            }
        }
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
///
/// `Body.html` keeps the sanitized body fragment so the reader can wrap it dynamically for Dark
/// or Light mode and re-render live when the appearance changes.
pub fn render_body(id: &MessageId, raw: &[u8]) -> Body {
    let parsed = pm_sync::parse::body(raw);
    let (html, blocked) = match &parsed.html {
        Some(h) => {
            let s = pm_render::sanitize(h, pm_render::Options::default());
            (Some(s.html), s.blocked_images)
        }
        None => (None, 0),
    };
    Body { id: Some(id.clone()), html, text: Some(parsed.text), blocked_images: blocked, earlier: Vec::new() }
}

/// The Mac's name for the device list ("Alex's MacBook Pro").
pub fn device_name() -> String {
    // Headless scenes and tests never show the real machine's name.
    if rune::is_headless() || cfg!(test) {
        return "Mac mini".into();
    }
    #[cfg(target_os = "macos")]
    if let Ok(out) = std::process::Command::new("/usr/sbin/scutil").args(["--get", "ComputerName"]).output() {
        let n = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        if !n.is_empty() {
            return n;
        }
    }
    "Mac".into()
}
