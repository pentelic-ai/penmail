//! First-run onboarding (canvas "Onboarding · 01–10", "States · 01/02"): welcome, add the first
//! mailbox (or reconnect the ones that synced from another Mac), the accounts it added, personalize,
//! a shortcuts primer, then the first inbox with its first-sync panel and a three-step tour.
//!
//! - **When:** after sign-in and the recovery key, when this Mac has no mailboxes and hasn't
//!   finished onboarding. Progress is saved per step (`pref.onboarding`), so quitting mid-way
//!   resumes there; finishing or skipping writes `done` and it never shows again on this Mac.
//! - **Mailboxes** go through the add-account forms and worker (`ui::add_account`, `worker::add_*`);
//!   this module only decides which step shows.
//! - **Personalize** sets the appearance live (`AppState::set_appearance`, `pref.appearance`) and
//!   saves it with the density to the synced settings (`setting.appearance`, `setting.density`),
//!   and the keymap preset as the device pref `pref.keymap` (for `keys.rs`).

use std::collections::HashSet;

use pm_core::{Account, AccountId, MailboxRole, ProviderKind};
use rune::{Key, KeyEvent, TextEdit, Tx};

use crate::keys::{self, Command, Preset, Scope};
use crate::state::{AddAccount, AppState, Phase, ProviderChoice};

/// Device prefs (never synced) and synced settings this module owns.
pub mod kv {
    /// Where onboarding stands on this Mac: a step id while in progress, or `done`.
    pub const ONBOARDING: &str = "pref.onboarding";
    /// The keymap preset: `penmail`, `superhuman` or `gmail` (`keys.rs` reads it).
    pub const KEYMAP: &str = "pref.keymap";
    /// Synced copy of the appearance (`setting.appearance`): `dark`, `light` or `system`. This
    /// Mac's own is `pref.appearance` (`theme::Appearance`, set live from the personalize step).
    pub const APPEARANCE: &str = "appearance";
    /// Synced (`setting.density`): `comfortable` or `compact`.
    pub const DENSITY: &str = "density";
}

/// The onboarding screens, in order. `FirstInbox` is the inbox itself with the first-sync panel
/// and the tour over it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Welcome,
    /// The provider tiles, the reconnect list, and (with `add.form`) the provider's form.
    Providers,
    Accounts,
    Personalize,
    Shortcuts,
    FirstInbox,
}

impl Step {
    pub const fn id(self) -> &'static str {
        match self {
            Step::Welcome => "welcome",
            Step::Providers => "providers",
            Step::Accounts => "accounts",
            Step::Personalize => "personalize",
            Step::Shortcuts => "shortcuts",
            Step::FirstInbox => "done",
        }
    }

    pub fn parse(s: &str) -> Option<Step> {
        Some(match s {
            "welcome" => Step::Welcome,
            "providers" => Step::Providers,
            "accounts" => Step::Accounts,
            "personalize" => Step::Personalize,
            "shortcuts" => Step::Shortcuts,
            _ => return None,
        })
    }

    /// "02 / 06" in the titlebar.
    pub const fn number(self) -> u8 {
        match self {
            Step::Welcome => 1,
            Step::Providers => 2,
            Step::Accounts => 4,
            Step::Personalize => 5,
            Step::Shortcuts | Step::FirstInbox => 6,
        }
    }
}

/// Message list density.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Density {
    #[default]
    Comfortable,
    Compact,
}

impl Density {
    pub const ALL: [Density; 2] = [Density::Comfortable, Density::Compact];

    pub const fn id(self) -> &'static str {
        match self {
            Density::Comfortable => "comfortable",
            Density::Compact => "compact",
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Density::Comfortable => "Comfortable",
            Density::Compact => "Compact",
        }
    }

    fn parse(s: &str) -> Option<Density> {
        Density::ALL.into_iter().find(|d| d.id() == s)
    }

    /// The message list's density (A's `pref.density`, the one stored value).
    pub const fn list(self) -> crate::inbox_view::Density {
        match self {
            Density::Comfortable => crate::inbox_view::Density::Standard,
            Density::Compact => crate::inbox_view::Density::Compact,
        }
    }

    pub const fn of_list(d: crate::inbox_view::Density) -> Self {
        match d {
            crate::inbox_view::Density::Standard => Density::Comfortable,
            crate::inbox_view::Density::Compact => Density::Compact,
        }
    }
}

pub const fn preset_id(p: Preset) -> &'static str {
    match p {
        Preset::Penmail => "penmail",
        Preset::Superhuman => "superhuman",
        Preset::Gmail => "gmail",
    }
}

pub fn parse_preset(s: &str) -> Option<Preset> {
    Preset::ALL.into_iter().find(|p| preset_id(*p) == s)
}

/// One mailbox's first sync, for the accounts step and the first-sync panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Progress {
    pub account: AccountId,
    /// Inbox messages on this Mac.
    pub stored: u32,
    /// Inbox messages at the server, once known.
    pub server: Option<u32>,
    pub complete: bool,
}

/// A snoozed thread for the inbox-zero "Next up" card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Upcoming {
    pub from: String,
    pub subject: String,
    pub color: u8,
    pub until: i64,
}

/// What the inbox-zero screen shows besides what the inbox already has.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Zero {
    /// Messages archived locally today; `None` when 0 (hidden).
    pub archived_today: Option<u32>,
    pub snoozed: usize,
    pub next: Vec<Upcoming>,
    /// Median reply time in seconds over the last 30 days; `None` when no data (hidden).
    pub avg_reply_secs: Option<i64>,
}

/// The shortcuts primer's six cards.
pub const TOUR: [Command; 6] =
    [Command::NextMessage, Command::PrevMessage, Command::Archive, Command::Reply, Command::Compose, Command::OpenPalette];

/// Onboarding's state, always on [`AppState`]; `flow` is `None` when it isn't showing.
#[derive(Clone, Debug, Default)]
pub struct Onboarding {
    pub flow: Option<Step>,
    pub density: Density,
    pub preset: Preset,
    /// Mailboxes in the store with no password or token on this Mac (synced from another Mac).
    pub missing: HashSet<AccountId>,
    /// Non-secret mailboxes imported from `penmail.json` that aren't in the store yet.
    pub imported: Vec<Account>,
    /// The account count `missing` was last checked for.
    checked_for: Option<usize>,
    /// Show the provider tiles even though there are mailboxes to reconnect.
    pub picker: bool,
    pub progress: Vec<Progress>,
    /// Inbox messages on this Mac, all mailboxes.
    pub indexed: u32,
    /// Shortcuts primer: commands tried, and the last one with a counter that replays its demo.
    pub tried: Vec<Command>,
    pub last: Option<(Command, u32)>,
    /// First inbox: the first-sync panel is up (until sync settles or it's dismissed).
    pub sync_panel: bool,
    /// User paused background backfill workers from the first-sync panel or status bar.
    pub backfill_paused: bool,
    /// Optional estimated minutes remaining for initial sync / backfill (sample override or computed).
    pub eta_minutes: Option<u32>,
    /// Optional local index size in bytes (sample override or read from store).
    pub index_size_bytes: Option<u64>,
    /// First inbox: which tour card shows (0–2); `None` once the tour is done.
    pub coach: Option<u8>,
    pub zero: Zero,
    /// Sample scene helper: display Dark/Light as the selected theme card while keeping
    /// `Appearance::System` so headless `--theme light` and dark captures both match their theme.
    pub(crate) sample_match_theme: bool,
    refreshed_at: Option<f64>,
}

impl Onboarding {
    /// An onboarding screen fills the window (the inbox doesn't show).
    pub fn screen(&self) -> bool {
        self.flow.is_some_and(|f| f != Step::FirstInbox)
    }

    pub fn first_inbox(&self) -> bool {
        self.flow == Some(Step::FirstInbox)
    }
}

// ───────────────────────────── navigation ─────────────────────────────

/// Moves to `step` and saves it, so a quit resumes here.
pub fn go(s: &mut AppState, step: Step) {
    s.onboarding.flow = Some(step);
    s.onboarding.picker = false;
    if step == Step::Providers && !s.add.busy {
        s.add = AddAccount { choice: ProviderChoice::Microsoft, ..AddAccount::default() };
    }
    if step == Step::FirstInbox {
        finish(s);
        return;
    }
    save(s, step.id());
}

fn save(s: &AppState, v: &'static str) {
    if !s.sample {
        crate::worker::set_pref(kv::ONBOARDING, v);
    }
}

/// Back (Escape): cancels a waiting Microsoft sign-in, a form goes back to the tiles, a step to the one before.
pub fn back(s: &mut AppState) {
    if s.add.busy {
        if s.add.choice == ProviderChoice::Microsoft {
            crate::ui::add_account::cancel_microsoft(s);
        } else if s.add.choice == ProviderChoice::Gmail {
            crate::ui::add_account::cancel_google(s);
        }
        return;
    }
    let Some(step) = s.onboarding.flow else { return };
    if step == Step::Providers && s.add.form {
        s.add.form = false;
        s.add.error = None;
        s.add.note = None;
        return;
    }
    if step == Step::Providers && s.onboarding.picker && !to_reconnect(s).is_empty() {
        s.onboarding.picker = false;
        return;
    }
    let prev = match step {
        Step::Welcome | Step::FirstInbox => return,
        Step::Providers if !s.accounts.is_empty() && to_reconnect(s).len() < s.accounts.len() => Step::Accounts,
        Step::Providers => Step::Welcome,
        Step::Accounts => Step::Providers,
        Step::Personalize if s.accounts.is_empty() => Step::Providers,
        Step::Personalize => Step::Accounts,
        Step::Shortcuts => Step::Personalize,
    };
    go(s, prev);
}

/// "Skip for now": the inbox with its empty state; onboarding won't show again on this Mac.
pub fn skip(s: &mut AppState) {
    if s.add.busy {
        if s.add.choice == ProviderChoice::Microsoft {
            crate::ui::add_account::cancel_microsoft(s);
        } else if s.add.choice == ProviderChoice::Gmail {
            crate::ui::add_account::cancel_google(s);
        } else {
            return;
        }
    }
    s.add = AddAccount::default();
    s.onboarding.flow = None;
    s.onboarding.coach = None;
    save(s, "done");
    s.set_folder(crate::state::Folder::AllInboxes);
}

/// "Open Penmail": saves the choices, marks onboarding done, and opens the inbox with the
/// first-sync panel (while mail is arriving) and the tour.
fn finish(s: &mut AppState) {
    save_choices(s);
    save(s, "done");
    s.onboarding.flow = Some(Step::FirstInbox);
    s.onboarding.sync_panel = !s.accounts.is_empty() && !first_sync_settled(s);
    s.onboarding.coach = Some(0);
    s.set_folder(crate::state::Folder::AllInboxes);
}

/// Every mailbox has finished its initial sync pass.
fn first_sync_settled(s: &AppState) -> bool {
    !s.has_initial_sync() && (s.last_sync.is_some() || s.sample && !s.items.is_empty())
}

/// Next on the tour; past the last card it ends.
pub fn coach_next(s: &mut AppState) {
    s.onboarding.coach = match s.onboarding.coach {
        Some(n) if n < 2 => Some(n + 1),
        _ => None,
    };
    if s.onboarding.coach.is_none() {
        s.onboarding.flow = None;
    }
}

pub fn coach_skip(s: &mut AppState) {
    s.onboarding.coach = None;
    s.onboarding.flow = None;
}

/// The first-sync panel's dismissal (Esc or clicking an arrived message).
pub fn close_sync_panel(s: &mut AppState) {
    s.onboarding.sync_panel = false;
}

/// Pauses or resumes background backfill workers (`states-02` Pause backfill button).
pub fn toggle_backfill_paused(s: &mut AppState) {
    s.onboarding.backfill_paused = !s.onboarding.backfill_paused;
    if !s.sample {
        crate::worker::set_backfill_paused(s.onboarding.backfill_paused);
    }
}

/// The tour card showing now, if any: after the first-sync panel, over a selected message.
pub fn coach_step(s: &AppState) -> Option<u8> {
    let o = &s.onboarding;
    if !o.first_inbox()
        || o.sync_panel
        || s.selected_item().is_none()
        || s.sheet.is_some()
        || s.compose.is_some()
        || s.palette.is_some()
        || s.shortcuts
    {
        return None;
    }
    o.coach
}

/// The first-sync panel takes the reading pane: during the first inbox until sync settles, and
/// whenever every inbox is empty while initial sync / backfill is still arriving.
pub fn sync_panel_visible(s: &AppState) -> bool {
    if s.phase != Phase::Inbox || s.accounts.is_empty() || s.searching() || s.folder != crate::state::Folder::AllInboxes {
        return false;
    }
    (s.onboarding.first_inbox() && s.onboarding.sync_panel) || (s.items.is_empty() && (s.has_initial_sync() || s.has_initial_backfill()))
}

/// The inbox-zero screen replaces the list and reader: All Inboxes, nothing in it, no visible
/// initial or manual sync running.
pub fn zero_visible(s: &AppState) -> bool {
    s.phase == Phase::Inbox
        && !s.onboarding.screen()
        && s.folder == crate::state::Folder::AllInboxes
        && s.items.is_empty()
        && (s.accounts.is_empty() || !s.sync_visible())
}

/// The HTML reader (a native view) must not draw over onboarding, the tour or the sync panel.
pub fn covers_reader(s: &AppState) -> bool {
    s.onboarding.screen() || coach_step(s).is_some() || sync_panel_visible(s)
}

// ───────────────────────────── when it shows ─────────────────────────────

/// What a launch or sign-in found on this Mac.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Saved {
    pub onboarding: Option<String>,
    /// Legacy `setting.density` (comfortable | compact), read once to seed `pref.density`.
    pub density: Option<String>,
    /// The list already has its own `pref.density`.
    pub list_density: bool,
    pub keymap: Option<String>,
}

impl Saved {
    pub fn read(store: &pm_store::Store) -> Saved {
        let setting = |k: &str| crate::vault::setting(store, k).and_then(|v| v.as_str().map(str::to_owned));
        Saved {
            onboarding: store.kv(kv::ONBOARDING).ok().flatten(),
            density: setting(kv::DENSITY),
            list_density: store.kv(crate::account::keys::DENSITY).ok().flatten().is_some(),
            keymap: store.kv(kv::KEYMAP).ok().flatten(),
        }
    }
}

/// Which step to show, if any: a saved step resumes; otherwise a Mac with no mailboxes starts at
/// the welcome. `done` never shows again.
pub fn decide(saved: Option<&str>, mailboxes: usize) -> Option<Step> {
    match saved.map(|v| (v, Step::parse(v))) {
        Some(("done", _)) => None,
        Some((_, Some(Step::Accounts | Step::Personalize | Step::Shortcuts))) if mailboxes == 0 => Some(Step::Providers),
        Some((_, Some(step))) => Some(step),
        _ => (mailboxes == 0).then_some(Step::Welcome),
    }
}

/// After sign-in or at launch, once the inbox has loaded: starts or resumes onboarding.
pub fn resume(s: &mut AppState) {
    if s.sample {
        return;
    }
    let Some(store) = crate::worker::ctx().and_then(|c| crate::worker::open_store(&c)) else { return };
    let saved = Saved::read(&store);
    apply(s, &saved);
}

pub fn apply(s: &mut AppState, saved: &Saved) {
    // Older builds kept onboarding's density as `setting.density`; it seeds the list's
    // `pref.density` once, then that one pref is the source.
    if let Some(d) = saved.density.as_deref().and_then(Density::parse)
        && !saved.list_density
    {
        s.inbox.density = d.list();
        s.inbox.show_preview = d == Density::Comfortable;
        if !s.sample {
            crate::worker::set_pref(crate::account::keys::DENSITY, d.list().as_str());
        }
    }
    let o = &mut s.onboarding;
    o.density = Density::of_list(s.inbox.density);
    if let Some(p) = saved.keymap.as_deref().and_then(parse_preset) {
        o.preset = p;
        if s.keymap.preset() != p && s.keymap == crate::keys::Keymap::default() {
            s.keymap = crate::keys::Keymap::for_preset(p);
        }
    }
    let o = &mut s.onboarding;
    o.flow = decide(saved.onboarding.as_deref(), s.accounts.len());
    o.checked_for = None;
    if o.flow == Some(Step::Providers) {
        s.add = AddAccount { choice: ProviderChoice::Microsoft, ..AddAccount::default() };
    }
    // Remember that it started, so mailboxes arriving from another Mac's setup later don't
    // make a quit-and-relaunch skip it.
    if let Some(step) = s.onboarding.flow
        && saved.onboarding.is_none()
    {
        save(s, step.id());
    }
}

/// A mailbox was added (or reconnected) during onboarding: on to the accounts it added, unless
/// more synced mailboxes are waiting to be reconnected.
pub fn added(s: &mut AppState, id: Option<&AccountId>) {
    if let Some(id) = id {
        s.onboarding.missing.remove(id);
        if let Some(added_acct) = s.account(id).cloned() {
            s.onboarding.imported.retain(|m| !(m.provider == added_acct.provider && m.email.eq_ignore_ascii_case(&added_acct.email)));
        }
    }
    s.onboarding.checked_for = Some(s.accounts.len());
    if s.onboarding.flow == Some(Step::Providers) && to_reconnect(s).is_empty() {
        go(s, Step::Accounts);
    }
}

/// Opens the native file picker for `penmail.json` from the onboarding welcome step (⌘I).
pub fn open_config_file(tx: &mut Tx) {
    let opts = rune::FileDialogOptions { title: "Import penmail.json".into(), ..Default::default() }.filter("JSON", &["json"]);
    tx.open_file(opts, |s: &mut AppState, res, tx| match res {
        Ok(Some(path)) => match std::fs::read_to_string(&path) {
            Ok(raw) => match serde_json::from_str::<crate::settings::PortableConfig>(&raw) {
                Ok(cfg) => apply_imported_config(s, cfg, Some(tx)),
                Err(e) => s.toast(&format!("Invalid penmail.json: {e}")),
            },
            Err(e) => s.toast(&format!("Could not read file: {e}")),
        },
        Ok(None) => {}
        Err(e) => s.toast(&format!("Import failed: {e}")),
    });
}

/// Applies an imported `penmail.json` during onboarding: restores settings/keymap/appearance,
/// stages any non-secret `mailboxes` for reconnection (reusing existing synced account records
/// with no duplicates or extra plan count), and advances to Providers.
pub fn apply_imported_config(s: &mut AppState, cfg: crate::settings::PortableConfig, tx: Option<&mut Tx>) {
    let mailboxes = cfg.mailboxes.clone();
    let core = cfg.apply_into(&mut s.prefs, &mut s.keymap);
    s.set_density(core.density);
    s.set_undo_send_secs(core.undo_send_secs);
    s.onboarding.density = Density::of_list(core.density);
    s.onboarding.preset = s.keymap.preset();
    if !s.sample {
        crate::worker::save_all_prefs(s.prefs.clone(), s.keymap.clone());
    }
    if let Some(tx) = tx {
        s.set_appearance(core.appearance, tx);
    } else {
        s.appearance = core.appearance;
    }

    let mut staged = 0usize;
    for (idx, mb) in mailboxes.into_iter().enumerate() {
        if let Some(existing) = s.accounts.iter_mut().find(|a| a.provider == mb.provider && a.email.eq_ignore_ascii_case(&mb.address)) {
            // Reuse the existing synced account record (no duplicate, no extra plan count).
            if existing.imap.is_none() {
                existing.imap = mb.to_imap_settings();
            }
            if existing.display_name.is_none() {
                existing.display_name = mb.display_name.clone();
            }
            if existing.aliases.is_empty() && !mb.aliases.is_empty() {
                existing.aliases = mb.aliases.clone();
            }
            let existing_id = existing.id.clone();
            if s.sample {
                s.onboarding.missing.insert(existing_id);
            } else {
                // Force credential check so accounts lacking a local Keychain secret appear in Reconnect.
                s.onboarding.checked_for = None;
                s.onboarding.missing.insert(existing_id);
            }
            staged += 1;
            continue;
        }
        if s.onboarding.imported.iter().any(|a| a.provider == mb.provider && a.email.eq_ignore_ascii_case(&mb.address)) {
            continue;
        }
        let color = ((s.accounts.len() + s.onboarding.imported.len() + idx) % 8) as u8;
        let imap = mb.to_imap_settings();
        s.onboarding.imported.push(Account {
            id: AccountId::new(format!("import-{}-{}", s.onboarding.imported.len(), idx)),
            provider: mb.provider,
            email: mb.address,
            display_name: mb.display_name,
            color,
            imap,
            aliases: mb.aliases,
            parent: None,
            send_mode: pm_core::SendMode::Unknown,
        });
        staged += 1;
    }

    go(s, Step::Providers);
    if staged > 0 {
        s.toast(&format!("Imported penmail.json · {staged} mailbox{} to reconnect", if staged == 1 { "" } else { "es" }));
    } else {
        s.toast("Imported penmail.json");
    }
}

// ───────────────────────────── reconnecting mailboxes from another Mac ─────────────────────────────

/// The add-account tile that connects `a`.
pub fn choice_for(a: &Account) -> ProviderChoice {
    crate::provider::choice_for(a, None)
}

/// What reconnecting `a` asks for.
pub fn reconnect_label(a: &Account) -> &'static str {
    match choice_for(a) {
        ProviderChoice::Microsoft => "Sign in again",
        ProviderChoice::Resend => "Enter API key",
        ProviderChoice::Proton => "Enter bridge password",
        ProviderChoice::Gmail => "Coming soon",
        _ => "Enter app password",
    }
}

/// Opens the account's form, filled in from the synced setup or imported `penmail.json`
/// (Microsoft goes straight to the browser). Saving it stores the secret for the existing account
/// (same id, colour and record) or creates it if imported from a config file.
pub fn reconnect(s: &mut AppState, id: &AccountId) {
    let Some(a) = s.account(id).or_else(|| s.onboarding.imported.iter().find(|m| &m.id == id)).cloned() else { return };
    let choice = choice_for(&a);
    if !choice.available() || s.add.busy {
        return;
    }
    let mut add = AddAccount {
        choice,
        form: true,
        email: TextEdit::new(a.email.clone()),
        display_name: a.display_name.clone(),
        ..AddAccount::default()
    };
    if let Some(im) = &a.imap {
        add.imap_host = TextEdit::new(im.imap.host.clone());
        add.imap_port = TextEdit::new(im.imap.port.to_string());
        add.imap_security = Some(im.imap.security);
        add.smtp_host = TextEdit::new(im.smtp.host.clone());
        add.smtp_port = TextEdit::new(im.smtp.port.to_string());
        add.smtp_security = Some(im.smtp.security);
        if im.username != a.email {
            add.username = TextEdit::new(im.username.clone());
        }
        add.discover.manual_override = true;
    }
    add.aliases = TextEdit::new(a.aliases.join(", "));
    s.add = add;
    s.onboarding.flow = Some(Step::Providers);
    if choice == ProviderChoice::Microsoft && !s.sample {
        crate::ui::add_account::start_microsoft_attempt(s, None);
    }
}

/// Mailboxes still to reconnect: synced accounts missing credentials plus non-secret accounts
/// imported from `penmail.json` that haven't been connected yet.
pub fn to_reconnect(s: &AppState) -> Vec<&Account> {
    let mut out: Vec<&Account> = s.accounts.iter().filter(|a| s.onboarding.missing.contains(&a.id)).collect();
    for imp in &s.onboarding.imported {
        if !s.accounts.iter().any(|a| a.provider == imp.provider && a.email.eq_ignore_ascii_case(&imp.email)) {
            out.push(imp);
        }
    }
    out
}

/// Looks for each mailbox's password or token in the Keychain, off the UI thread.
fn check_credentials(accounts: Vec<Account>) {
    let Some(ctx) = crate::worker::ctx() else { return };
    let c = ctx.clone();
    ctx.rt.spawn_blocking(move || {
        let missing: HashSet<AccountId> =
            accounts.iter().filter(|a| !crate::worker::has_credentials(&c, a, &accounts)).map(|a| a.id.clone()).collect();
        c.handle.update(move |s: &mut AppState, _| s.onboarding.missing = missing);
    });
}

// ───────────────────────────── personalize ─────────────────────────────

/// Writes the personalize choices. Density is the message list's own pref (`pref.density`, the
/// same one Settings > Appearance and the list's toggle write); the appearance also syncs through
/// the vault; the keymap preset is saved on this Mac and as the synced keymap.
pub fn save_choices(s: &mut AppState) {
    let (density, preset) = (s.onboarding.density, s.onboarding.preset);
    s.set_density(density.list());
    s.set_keymap_preset(preset);
    if s.sample {
        return;
    }
    let Some(ctx) = crate::worker::ctx() else { return };
    let look = s.appearance;
    let c = ctx.clone();
    ctx.rt.spawn_blocking(move || {
        let Some(store) = crate::worker::open_store(&c) else { return };
        let put = |k: &str, v: &str| {
            if crate::vault::setting(&store, k).as_ref().and_then(|x| x.as_str()) == Some(v) {
                return false;
            }
            crate::vault::set_setting(&store, k, &serde_json::Value::String(v.to_owned())).is_ok()
        };
        if put(kv::APPEARANCE, look.as_str()) {
            crate::sync::kick();
        }
    });
}

/// The keymap the primer and the personalize cards show.
/// Saves the keymap preset on this Mac (`pref.keymap`), e.g. from the shortcuts sheet's Gmail toggle.
pub fn save_preset(s: &AppState) {
    if s.sample {
        return;
    }
    let Some(ctx) = crate::worker::ctx() else { return };
    let (c, preset) = (ctx.clone(), s.onboarding.preset);
    ctx.rt.spawn_blocking(move || {
        if let Some(store) = crate::worker::open_store(&c) {
            let _ = store.set_kv(kv::KEYMAP, preset_id(preset));
        }
    });
}

pub fn keymap(s: &AppState) -> keys::Keymap {
    keys::Keymap::for_preset(s.onboarding.preset)
}

/// Keycaps for `cmd`, preferring its single key ("E") over a ⌘ chord.
pub fn caps(km: &keys::Keymap, cmd: Command) -> Vec<String> {
    let all = km.bindings_for(cmd);
    all.iter()
        .find(|b| matches!(b, keys::Binding::Single { key: keys::KeyMatch::Plain { .. } }))
        .or(all.first())
        .map(|b| b.caps())
        .unwrap_or_default()
}

// ───────────────────────────── keys ─────────────────────────────

/// Keys while onboarding shows. `Some(handled)` when onboarding owns the key (its screens take
/// every key, so the inbox's shortcuts don't run behind them); `None` passes it on.
pub fn on_key(s: &mut AppState, ev: &KeyEvent, tx: &mut Tx) -> Option<bool> {
    if s.phase != Phase::Inbox || s.vault.needs_screen() || s.limit.is_some() || s.confirm_sign_out {
        return None;
    }
    let step = s.onboarding.flow?;
    let plain = !ev.mods.cmd && !ev.mods.ctrl && !ev.mods.alt;
    if step == Step::FirstInbox {
        if ev.key == Key::Escape && plain {
            if s.onboarding.sync_panel && sync_panel_visible(s) {
                close_sync_panel(s);
                return Some(true);
            }
            if coach_step(s).is_some() {
                coach_skip(s);
                return Some(true);
            }
        }
        return None;
    }
    if step == Step::Welcome
        && ev.mods.cmd
        && !ev.mods.ctrl
        && !ev.mods.alt
        && matches!(&ev.key, Key::Text(t) if t.eq_ignore_ascii_case("i"))
    {
        open_config_file(tx);
        return Some(true);
    }
    if ev.key == Key::Escape {
        back(s);
        return Some(true);
    }
    let handled = match step {
        Step::Providers if !s.add.form && plain => match &ev.key {
            Key::Text(t) => match t.parse::<usize>() {
                Ok(n @ 1..=8) => {
                    crate::ui::add_account::choose(s, ProviderChoice::ALL[n - 1]);
                    true
                }
                _ => false,
            },
            _ => false,
        },
        Step::Accounts if plain && ev.key == Key::Text("a".into()) => {
            add_another(s);
            true
        }
        Step::Shortcuts => {
            let km = keymap(s);
            match km.lookup(ev, Scope::Inbox).or_else(|| km.lookup(ev, Scope::Global)) {
                Some(cmd) if TOUR.contains(&cmd) => {
                    tried(s, cmd);
                    true
                }
                _ => false,
            }
        }
        _ => false,
    };
    Some(handled)
}

/// The primer: `cmd` was pressed (or its card clicked); its demo replays.
pub fn tried(s: &mut AppState, cmd: Command) {
    let o = &mut s.onboarding;
    if !o.tried.contains(&cmd) {
        o.tried.push(cmd);
    }
    let n = o.last.map(|(_, n)| n + 1).unwrap_or(0);
    o.last = Some((cmd, n));
}

/// "Add another mailbox": the provider step, or the plan sheet when the plan is full.
pub fn add_another(s: &mut AppState) {
    let used = s.accounts.len() as u32;
    if let Some(limit) = s.me.as_ref().and_then(|m| m.plan_limits.mailboxes)
        && used >= limit
    {
        s.limit = Some(crate::account::Limit::Mailboxes { used, limit, adding: None });
        return;
    }
    go(s, Step::Providers);
    s.onboarding.picker = true;
}

/// "1 of 3 on Free", "2 mailboxes on Plus".
pub fn plan_line(s: &AppState) -> String {
    let n = s.accounts.len();
    match s.me.as_ref() {
        Some(me) if me.is_plus() => format!("{n} mailbox{} on Plus", if n == 1 { "" } else { "es" }),
        Some(me) => match me.plan_limits.mailboxes {
            Some(l) => format!("{n} of {l} on Free"),
            None => format!("{n} on Free"),
        },
        None => format!("{n} of 3 on Free"),
    }
}

// ───────────────────────────── poll ─────────────────────────────

/// How often progress and the inbox-zero card refresh from the store while they show.
const REFRESH_SECS: f64 = 1.0;

/// Per frame: rechecks the Keychain when the mailbox list changes, refreshes sync progress and
/// the inbox-zero card once a second while they show, and settles the first-sync panel.
pub fn poll(s: &mut AppState, now: f64, tx: &mut Tx) -> bool {
    if s.sample || s.phase != Phase::Inbox {
        return false;
    }
    let mut changed = false;
    let n = s.accounts.len();
    if s.onboarding.screen() && s.onboarding.checked_for != Some(n) {
        s.onboarding.checked_for = Some(n);
        check_credentials(s.accounts.clone());
    }
    let wants = matches!(s.onboarding.flow, Some(Step::Accounts)) || sync_panel_visible(s) || zero_visible(s);
    if wants {
        if s.onboarding.refreshed_at.is_none_or(|t| now - t >= REFRESH_SECS) {
            s.onboarding.refreshed_at = Some(now);
            refresh(s);
            changed = true;
        }
        tx.wake_after_key(rune::WakeKey::new(41), std::time::Duration::from_secs_f64(REFRESH_SECS));
    }
    if s.onboarding.first_inbox() && s.onboarding.sync_panel && first_sync_settled(s) && !s.items.is_empty() {
        s.onboarding.sync_panel = false;
        changed = true;
    }
    changed
}

/// Reads sync progress and the snoozed preview from the store.
fn refresh(s: &mut AppState) {
    let Some(store) = crate::worker::ctx().and_then(|c| crate::worker::open_store(&c)) else { return };
    s.onboarding.progress = s
        .accounts
        .iter()
        .map(|a| {
            let cov = store
                .mailbox_by_role(&a.id, MailboxRole::Inbox)
                .ok()
                .flatten()
                .and_then(|m| store.coverage(&m.id).ok())
                .unwrap_or_default();
            Progress { account: a.id.clone(), stored: cov.stored, server: cov.server, complete: cov.complete }
        })
        .collect();
    s.onboarding.indexed = s.onboarding.progress.iter().map(|p| p.stored).sum();
    if zero_visible(s) {
        let now = s.now_secs();
        let midnight = local_midnight(now, s.snooze_offset());
        let archived_today = store.archived_today(midnight).ok().filter(|&n| n > 0);
        let avg_reply_secs = store.median_reply_secs(now - 30 * 86_400).ok().flatten();
        let snoozed = store.snoozes().map(|v| v.len()).unwrap_or(0);
        let next = store
            .list(&pm_store::ListFilter::Snoozed, 3)
            .unwrap_or_default()
            .into_iter()
            .map(|it| Upcoming {
                from: it.meta.from.as_ref().map(|f| f.display().to_owned()).unwrap_or_default(),
                subject: it.meta.subject.clone(),
                color: it.account_color,
                until: store.snoozed_until(&it.meta.id).ok().flatten().unwrap_or(0),
            })
            .collect();
        s.onboarding.zero = Zero { archived_today, snoozed, next, avg_reply_secs };
    }
}

/// Start of the local calendar day containing `now` (unix seconds) under `off`.
pub fn local_midnight(now: i64, off: time::UtcOffset) -> i64 {
    let dt = time::OffsetDateTime::from_unix_timestamp(now).unwrap_or(time::OffsetDateTime::UNIX_EPOCH).to_offset(off);
    dt.replace_time(time::Time::MIDNIGHT).unix_timestamp()
}

/// Formats a median reply duration for the inbox-zero stats bar (`"45s"`, `"14m"`, `"2h"`, `"2d"`).
pub fn format_reply_duration(secs: i64) -> String {
    let s = secs.max(1);
    if s < 60 {
        format!("{s}s")
    } else if s < 3600 {
        format!("{}m", (s + 30) / 60)
    } else if s < 86_400 {
        let h = s / 3600;
        let m = (s % 3600) / 60;
        if m == 0 || h >= 4 { format!("{h}h") } else { format!("{h}h {m}m") }
    } else {
        format!("{}d", (s + 43_200) / 86_400)
    }
}

/// Human phrase for when the next snoozed thread wakes, e.g. `"until Monday"`.
pub fn snoozed_until_phrase(until: i64, now: i64, off: time::UtcOffset) -> Option<String> {
    if until <= 0 {
        return None;
    }
    let cur = time::OffsetDateTime::from_unix_timestamp(now).ok()?.to_offset(off);
    let target = time::OffsetDateTime::from_unix_timestamp(until).ok()?.to_offset(off);
    let days = (target.date() - cur.date()).whole_days();
    if days <= 0 {
        Some("until later today".into())
    } else if days == 1 {
        Some("until tomorrow".into())
    } else if days < 7 {
        let day = match target.weekday() {
            time::Weekday::Monday => "Monday",
            time::Weekday::Tuesday => "Tuesday",
            time::Weekday::Wednesday => "Wednesday",
            time::Weekday::Thursday => "Thursday",
            time::Weekday::Friday => "Friday",
            time::Weekday::Saturday => "Saturday",
            time::Weekday::Sunday => "Sunday",
        };
        Some(format!("until {day}"))
    } else {
        None
    }
}

/// A mailbox's sync state for the accounts step and the first-sync queue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sync {
    /// No password or token on this Mac.
    NeedsCredentials,
    Failed,
    /// Fetching: messages stored of the server's count.
    Syncing {
        stored: u32,
        server: Option<u32>,
    },
    /// Waiting for its first pass.
    Queued,
    Synced {
        stored: u32,
    },
}

pub fn sync_state(s: &AppState, a: &Account) -> Sync {
    if s.onboarding.missing.contains(&a.id) {
        return Sync::NeedsCredentials;
    }
    if s.sync_errors.iter().any(|(id, _)| id == &a.id) {
        return Sync::Failed;
    }
    let p = s.onboarding.progress.iter().find(|p| p.account == a.id);
    let (stored, server, complete) = p.map(|p| (p.stored, p.server, p.complete)).unwrap_or((0, None, false));
    if s.sync_visible_for(&a.id) || (stored > 0 && server.is_some_and(|n| stored < n && !complete)) {
        return Sync::Syncing { stored, server };
    }
    if p.is_none() || (stored == 0 && !complete) {
        return Sync::Queued;
    }
    Sync::Synced { stored: server.unwrap_or(stored).max(stored) }
}

/// Aggregate metrics for the initial sync panel, sidebar, list, and status bar (`states-02`).
#[derive(Clone, Debug, PartialEq)]
pub struct SyncSummary {
    pub ready: usize,
    pub syncing: usize,
    pub queued: usize,
    pub total_accounts: usize,
    pub indexed: u32,
    pub server_total: u32,
    pub overall_frac: f32,
    pub overall_pct: u32,
    pub eta_label: Option<String>,
    pub index_size_label: String,
}

pub fn sync_summary(s: &AppState) -> SyncSummary {
    let mut ready = 0usize;
    let mut syncing = 0usize;
    let mut queued = 0usize;
    for a in &s.accounts {
        match sync_state(s, a) {
            Sync::Synced { .. } => ready += 1,
            Sync::Syncing { .. } => syncing += 1,
            Sync::Queued | Sync::NeedsCredentials | Sync::Failed => queued += 1,
        }
    }
    let server_total: u32 = s.onboarding.progress.iter().filter_map(|p| p.server).sum();
    let indexed = s.onboarding.indexed;
    let overall_frac = if server_total > 0 && indexed > 0 {
        (indexed as f32 / server_total as f32).clamp(0.02, 1.0)
    } else if s.coverage.server.is_some_and(|srv| srv > 0) && s.coverage.stored > 0 {
        (s.coverage.stored as f32 / s.coverage.server.unwrap_or(1) as f32).clamp(0.02, 1.0)
    } else {
        0.0
    };
    let overall_pct = (overall_frac * 100.0).round() as u32;
    let eta_mins = s.onboarding.eta_minutes.or_else(|| {
        let rem = server_total.saturating_sub(indexed);
        (rem > 0 && syncing > 0).then(|| (rem / 8_000).max(1))
    });
    let eta_label = eta_mins.map(|m| format!("~{m} min remaining"));
    let size_bytes = s.onboarding.index_size_bytes.unwrap_or_else(|| u64::from(indexed) * 7_900);
    let index_size_label = if size_bytes >= 1_048_576 {
        format!("{} MB", (size_bytes as f64 / 1_048_576.0).round() as u64)
    } else if size_bytes > 0 {
        crate::settings::format_bytes(size_bytes)
    } else {
        "0 MB".into()
    };
    SyncSummary {
        ready,
        syncing,
        queued,
        total_accounts: s.accounts.len(),
        indexed,
        server_total,
        overall_frac,
        overall_pct,
        eta_label,
        index_size_label,
    }
}

/// "12,408".
pub fn thousands(n: u32) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (k, ch) in s.chars().enumerate() {
        if k > 0 && (s.len() - k).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

// ───────────────────────────── sample scenes ─────────────────────────────

/// Headless scenes for every step (`penmail --scene onboarding-…`), on the neutral sample data.
pub mod samples {
    use pm_core::{Endpoint, ImapSettings, Security};

    use super::*;
    use crate::sample;

    fn base(s: &mut AppState, step: Step) {
        sample::inbox(s);
        s.sample_me();
        s.vault = crate::encryption::Vault::Ready;
        s.clock_now = Some(sample::now());
        s.onboarding.flow = Some(step);
    }

    fn empty(s: &mut AppState) {
        s.accounts.clear();
        s.items.clear();
        s.sample_items.clear();
        s.selected = None;
        s.body = crate::state::Body::default();
        s.unread = 0;
    }

    pub fn welcome(s: &mut AppState) {
        base(s, Step::Welcome);
        empty(s);
    }

    pub fn providers(s: &mut AppState) {
        welcome(s);
        go(s, Step::Providers);
    }

    /// A new Mac: three mailboxes arrived with the other Mac's setup, without credentials.
    pub fn reconnect(s: &mut AppState) {
        welcome(s);
        go(s, Step::Providers);
        s.accounts = vec![
            acct("r0", ProviderKind::Graph, "support@fernhill.example", None, 3),
            acct("r1", ProviderKind::Imap, "me@alexrivera.example", Some("imap.fastmail.com"), 6),
            acct("r2", ProviderKind::Resend, "hello@harbor.example", None, 4),
        ];
        s.onboarding.missing = s.accounts.iter().map(|a| a.id.clone()).collect();
    }

    pub fn imap(s: &mut AppState) {
        use pm_sync::discover::{Step as DiscStep, StepStatus};
        providers(s);
        s.add.choice = ProviderChoice::Fastmail;
        s.add.form = true;
        s.add.prefill_servers();
        s.add.email = TextEdit::new("me@alexrivera.example");
        s.add.password = TextEdit::new("abcd-efgh-ijkl-mnop").secure();
        s.add.discover.for_email = "me@alexrivera.example".into();
        s.add.discover.mx_hint = Some("MX records matched Fastmail (in1-smtp.messagingengine.com)".into());
        s.add.discover.provider_name = Some("Fastmail".into());
        s.add.discover.tls_verified = true;
        s.add.discover.elapsed_ms = Some(18);
        s.add.discover.steps = vec![
            DiscStep::new("SRV _imaps._tcp", "imap.fastmail.com:993", StepStatus::Ok, "TLS 1.3", 6),
            DiscStep::new("SRV _submissions._tcp", "smtp.fastmail.com:465", StepStatus::Ok, "TLS", 5),
            DiscStep::new("IMAP CAPABILITY", "IDLE supported", StepStatus::Ok, "push ready", 7),
        ];
    }

    pub fn imap_test(s: &mut AppState) {
        use pm_sync::discover::{Step as DiscStep, StepStatus};
        imap(s);
        s.add.discover.mode = crate::state::LogMode::Test;
        s.add.discover.test_ok = true;
        s.add.discover.elapsed_ms = Some(42);
        s.add.discover.steps = vec![
            DiscStep::new("DNS RESOLVE", "imap.fastmail.com (103.168.172.60)", StepStatus::Ok, "resolved", 6),
            DiscStep::new("IMAP TLS", "imap.fastmail.com:993", StepStatus::Ok, "TLS 1.3", 12),
            DiscStep::new("IMAP LOGIN", "me@alexrivera.example", StepStatus::Ok, "authenticated", 11),
            DiscStep::new("IMAP CAPABILITY", "IDLE supported", StepStatus::Ok, "push ready", 4),
            DiscStep::new("SMTP AUTH", "smtp.fastmail.com:465", StepStatus::Ok, "TLS", 9),
        ];
    }

    /// Populates the neutral `.example` Resend domains and addresses used by `onboarding-resend`
    /// and `add-resend`.
    pub fn seed_resend_domains(s: &mut AppState) {
        use crate::state::{ResendAddress, ResendDomainCard};
        use pm_sync::resend::{Domain, DomainCapabilities, DomainRecord, DomainStatus};

        s.add.password = TextEdit::new("re_8a9f2c1d0e3b4a5f6789012345678f2a").secure();
        s.add.resend.verified = true;
        s.add.resend.permissions_hint = Some("Key verified · Sending & Inbound permissions active".into());
        s.add.resend.synced_label = Some("synced just now".into());
        s.add.resend.domains = vec![
            ResendDomainCard {
                domain: Domain {
                    id: "dom-harbor-0001".into(),
                    name: "harbor.example".into(),
                    status: DomainStatus::Verified,
                    region: "us-east-1".into(),
                    capabilities: DomainCapabilities { sending: "enabled".into(), receiving: "enabled".into() },
                    records: vec![
                        DomainRecord {
                            record: "DKIM".into(),
                            name: "resend._domainkey".into(),
                            kind: "TXT".into(),
                            ttl: "Auto".into(),
                            status: "verified".into(),
                            value: "p=MIGfMA0...".into(),
                            priority: None,
                        },
                        DomainRecord {
                            record: "Receiving".into(),
                            name: "harbor.example".into(),
                            kind: "MX".into(),
                            ttl: "Auto".into(),
                            status: "verified".into(),
                            value: "inbound-smtp.us-east-1.amazonaws.com".into(),
                            priority: Some(10),
                        },
                    ],
                },
                addresses: vec![
                    ResendAddress { email: "hello@harbor.example".into(), note: "Inbound & replies".into(), hue: 4, enabled: true },
                    ResendAddress { email: "alerts@harbor.example".into(), note: "Deploys & system alerts".into(), hue: 5, enabled: true },
                    ResendAddress { email: "support@harbor.example".into(), note: "Inbound & replies".into(), hue: 6, enabled: false },
                ],
                checking_dns: false,
                show_records: false,
                dns_error: None,
            },
            ResendDomainCard {
                domain: Domain {
                    id: "dom-northwind-0002".into(),
                    name: "northwind.example".into(),
                    status: DomainStatus::Pending,
                    region: "us-east-1".into(),
                    capabilities: DomainCapabilities { sending: "enabled".into(), receiving: "disabled".into() },
                    records: vec![
                        DomainRecord {
                            record: "DKIM".into(),
                            name: "resend._domainkey.northwind.example".into(),
                            kind: "TXT".into(),
                            ttl: "Auto".into(),
                            status: "verified".into(),
                            value: "p=MIGfMA0...".into(),
                            priority: None,
                        },
                        DomainRecord {
                            record: "Receiving".into(),
                            name: "northwind.example".into(),
                            kind: "MX".into(),
                            ttl: "Auto".into(),
                            status: "not_started".into(),
                            value: "inbound-smtp.us-east-1.amazonaws.com".into(),
                            priority: Some(10),
                        },
                    ],
                },
                addresses: vec![],
                checking_dns: false,
                show_records: false,
                dns_error: None,
            },
        ];
    }

    pub fn resend(s: &mut AppState) {
        providers(s);
        s.add.choice = ProviderChoice::Resend;
        s.add.form = true;
        seed_resend_domains(s);
    }

    pub fn resend_dns(s: &mut AppState) {
        resend(s);
        if let Some(card) = s.add.resend.domains.get_mut(1) {
            card.show_records = true;
        }
    }

    pub fn microsoft(s: &mut AppState) {
        providers(s);
        s.add.choice = ProviderChoice::Microsoft;
        s.add.form = true;
        s.add.email = TextEdit::new("alex@contoso.example");
    }

    fn acct(id: &str, provider: ProviderKind, email: &str, host: Option<&str>, color: u8) -> Account {
        Account {
            id: AccountId::new(id),
            provider,
            email: email.into(),
            display_name: None,
            color,
            imap: host.map(|h| ImapSettings {
                imap: Endpoint::new(h, 993, Security::Tls),
                smtp: Endpoint::new(h.replacen("imap", "smtp", 1), 465, Security::Tls),
                username: email.into(),
            }),
            aliases: vec![],
            parent: None,
            send_mode: pm_core::SendMode::Unknown,
        }
    }

    fn mailboxes(s: &mut AppState) {
        s.accounts = vec![
            acct("a0", ProviderKind::Graph, "support@fernhill.example", None, 3),
            acct("a1", ProviderKind::Imap, "billing@northwind.example", Some("imap.northwind.example"), 1),
            acct("a2", ProviderKind::Resend, "hello@harbor.example", None, 4),
        ];
        let p = |id: &str, stored, server, complete| Progress { account: AccountId::new(id), stored, server, complete };
        s.onboarding.progress = vec![p("a0", 2340, Some(5120), false), p("a1", 4192, Some(4192), true), p("a2", 318, Some(318), true)];
        s.onboarding.indexed = s.onboarding.progress.iter().map(|p| p.stored).sum();
        s.start_sync(&AccountId::new("a0"), crate::state::SyncReason::Initial);
    }

    pub fn accounts(s: &mut AppState) {
        base(s, Step::Accounts);
        mailboxes(s);
    }

    pub fn personalize(s: &mut AppState) {
        accounts(s);
        s.onboarding.flow = Some(Step::Personalize);
        s.onboarding.sample_match_theme = true;
    }

    pub fn shortcuts(s: &mut AppState) {
        accounts(s);
        s.onboarding.flow = Some(Step::Shortcuts);
        tried(s, Command::NextMessage);
        tried(s, Command::Archive);
    }

    /// "States · 02 First sync": 8 accounts (3 syncing, 3 ready, 2 queued), newest mail
    /// arriving at the top over skeleton rows, live sync queue and Pause backfill.
    pub fn first_sync(s: &mut AppState) {
        base(s, Step::FirstInbox);
        let acct_named = |id: &str, provider: ProviderKind, email: &str, label: &str, host: Option<&str>, color: u8| Account {
            id: AccountId::new(id),
            provider,
            email: email.into(),
            display_name: Some(label.into()),
            color,
            imap: host.map(|h| ImapSettings {
                imap: Endpoint::new(h, 993, Security::Tls),
                smtp: Endpoint::new(h.replacen("imap", "smtp", 1), 465, Security::Tls),
                username: email.into(),
            }),
            aliases: vec![],
            parent: None,
            send_mode: pm_core::SendMode::Unknown,
        };
        s.accounts = vec![
            acct_named("a0", ProviderKind::Imap, "alex@northwind.example", "northwind.example", Some("imap.northwind.example"), 0),
            acct_named("a1", ProviderKind::Imap, "billing@northwind.example", "billing@northwind", Some("imap.northwind.example"), 1),
            acct_named("a2", ProviderKind::Graph, "alex.rivera@outlook.example", "Outlook · personal", None, 2),
            acct_named("a3", ProviderKind::Graph, "support@fernhill.example", "Fernhill support", None, 3),
            acct_named("a4", ProviderKind::Resend, "hello@harbor.example", "hello@harbor.example", None, 4),
            acct_named("a5", ProviderKind::Resend, "alerts@harbor.example", "alerts@harbor.example", None, 5),
            acct_named("a6", ProviderKind::Imap, "me@alexrivera.example", "me@alexrivera.example", Some("imap.fastmail.com"), 6),
            acct_named("a7", ProviderKind::Imap, "alex@icloud.example", "iCloud", Some("imap.mail.me.com"), 7),
        ];
        let p = |id: &str, stored, server, complete| Progress { account: AccountId::new(id), stored, server, complete };
        s.onboarding.progress = vec![
            p("a0", 18_410, Some(25_570), false), // 72%
            p("a1", 5_290, Some(5_290), true),
            p("a2", 0, Some(6_200), false),      // queued
            p("a3", 9_840, Some(17_891), false), // 55%
            p("a4", 2_140, Some(2_140), true),
            p("a5", 1_420, Some(1_420), true),
            p("a6", 4_120, Some(11_771), false), // 35%
            p("a7", 0, Some(4_660), false),      // queued
        ];
        s.onboarding.indexed = s.onboarding.progress.iter().map(|p| p.stored).sum();
        s.onboarding.eta_minutes = Some(2);
        s.onboarding.index_size_bytes = Some(312 * 1_048_576);
        s.onboarding.backfill_paused = false;
        s.syncing_accounts.clear();
        s.sync_reasons.clear();
        for id in ["a0", "a3", "a6"] {
            s.start_sync(&AccountId::new(id), crate::state::SyncReason::Initial);
        }
        s.inbox.account_unreads.clear();
        s.inbox.account_unreads.insert(AccountId::new("a1"), 4);
        s.inbox.account_unreads.insert(AccountId::new("a4"), 3);
        s.inbox.account_unreads.insert(AccountId::new("a5"), 2);
        s.last_sync = None;

        // Two arrived rows matching `states-02-first-sync`: Mira Santos (Fernhill) and Stripe (billing).
        let base_ts = crate::sample::now();
        let mut keep: Vec<_> = s.items.iter().take(2).cloned().collect();
        if let Some(mira) = keep.first_mut() {
            mira.meta.account = AccountId::new("a3");
            mira.account_color = 3;
            mira.account_email = "support@fernhill.example".into();
            mira.meta.from = Some(pm_core::Address::new(Some("Mira Santos"), "mira@lakeside.example"));
            mira.meta.subject = "Can't export case to PDF".into();
            mira.meta.snippet =
                "Every time I click Export on the Q3 report it spins and then nothing downloads. We have a filing at 2pm.".into();
            mira.meta.date = base_ts;
            mira.meta.flags.seen = false;
            mira.meta.flags.answered = false;
            mira.meta.flags.flagged = false;
            mira.meta.has_attachments = false;
            mira.thread_count = 1;
        }
        if let Some(stripe) = keep.get_mut(1) {
            stripe.meta.account = AccountId::new("a1");
            stripe.account_color = 1;
            stripe.account_email = "billing@northwind.example".into();
            stripe.meta.from = Some(pm_core::Address::new(Some("Stripe"), "payouts@stripe.example"));
            stripe.meta.subject = "Your payout of $4,218.40 is on the way".into();
            stripe.meta.snippet = "Expected to arrive Monday, Dec 7 in your account ending 4421.".into();
            stripe.meta.date = base_ts - 29 * 60;
            stripe.meta.flags.seen = false;
            stripe.meta.flags.answered = false;
            stripe.meta.flags.flagged = false;
            stripe.meta.has_attachments = false;
            stripe.thread_count = 1;
        }
        s.inbox.row_tags.clear();
        s.items = keep;
        s.sample_items = s.items.clone();
        s.selected = None;
        s.body = crate::state::Body::default();
        s.unread = 12;
        s.inbox.needs_reply_count = 0;
        s.inbox.snoozed_count = 0;
        s.inbox.drafts_count = 0;
        s.onboarding.sync_panel = true;
        s.onboarding.coach = Some(0);
    }

    /// "Onboarding · 09 First inbox": the tour's first card over the route badge.
    pub fn first_inbox(s: &mut AppState) {
        crate::sample_inbox::inbox_unified(s);
        s.vault = crate::encryption::Vault::Ready;
        s.reader.auth = Some(pm_core::AuthResults::from_verdicts(Some("pass"), Some("pass"), Some("pass")));
        s.onboarding.flow = Some(Step::FirstInbox);
        s.onboarding.sync_panel = false;
        s.onboarding.coach = Some(0);
    }

    /// "States · 01 Inbox zero".
    pub fn inbox_zero(s: &mut AppState) {
        sample::inbox(s);
        s.sample_me();
        s.clock_now = Some(sample::now());
        s.items.clear();
        s.sample_items.clear();
        s.selected = None;
        s.body = crate::state::Body::default();
        s.unread = 0;
        s.inbox.needs_reply_count = 0;
        s.inbox.starred_count = 0;
        s.inbox.drafts_count = 0;
        s.inbox.snoozed_count = 3;
        s.inbox.account_unreads.clear();
        s.inbox.smart_counts.clear();
        // Monday 7 Dec 2026 00:00 UTC (sample scenes format in UTC).
        let mon_midnight = local_midnight(sample::now(), time::UtcOffset::UTC) + 3 * 86_400;
        let up = |from: &str, subject: &str, color, h: i64, m: i64| Upcoming {
            from: from.into(),
            subject: subject.into(),
            color,
            until: mon_midnight + h * 3600 + m * 60,
        };
        s.onboarding.zero = Zero {
            archived_today: Some(142),
            snoozed: 3,
            next: vec![
                up("Jordan Lee", "Re: Portal access for new team members", 3, 8, 30),
                up("Sam Okafor", "Invoice INV-2291 question", 1, 9, 0),
                up("Cloudflare", "Your SSL certificate renews in 7 days", 5, 13, 0),
            ],
            avg_reply_secs: Some(14 * 60),
        };
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn shows_on_a_mac_with_no_mailboxes_and_resumes_where_it_stopped() {
        assert_eq!(decide(None, 0), Some(Step::Welcome));
        assert_eq!(decide(None, 2), None, "a Mac that already has mailboxes skips it");
        assert_eq!(decide(Some("done"), 0), None, "finished or skipped: never again on this Mac");
        assert_eq!(decide(Some("personalize"), 1), Some(Step::Personalize));
        assert_eq!(decide(Some("shortcuts"), 0), Some(Step::Providers), "no mailbox any more: add one first");
        assert_eq!(decide(Some("providers"), 0), Some(Step::Providers));
        assert_eq!(decide(Some("garbage"), 0), Some(Step::Welcome));
    }

    #[test]
    fn choices_round_trip() {
        for d in Density::ALL {
            assert_eq!(Density::parse(d.id()), Some(d));
        }
        for p in Preset::ALL {
            assert_eq!(parse_preset(preset_id(p)), Some(p));
        }
        let mut s = AppState::new();
        apply(
            &mut s,
            &Saved {
                onboarding: Some("personalize".into()),
                density: Some("compact".into()),
                list_density: false,
                keymap: Some("gmail".into()),
            },
        );
        assert_eq!(s.onboarding.flow, Some(Step::Providers));
        assert_eq!((s.onboarding.density, s.onboarding.preset), (Density::Compact, Preset::Gmail));
        // One density: the legacy synced value seeded the message list's own pref.
        assert_eq!(s.inbox.density, crate::inbox_view::Density::Compact);
        assert_eq!(s.keymap.preset(), Preset::Gmail);
    }

    #[test]
    fn a_synced_mailbox_reconnects_through_its_own_form() {
        let mut s = AppState::new();
        samples::reconnect(&mut s);
        assert_eq!(to_reconnect(&s).len(), 3);
        let fm = s.accounts[1].clone();
        assert_eq!(choice_for(&fm), ProviderChoice::Fastmail);
        reconnect(&mut s, &fm.id);
        assert!(s.add.form);
        assert_eq!(s.add.choice, ProviderChoice::Fastmail);
        assert_eq!(s.add.email.text, "me@alexrivera.example");
        assert_eq!(s.add.imap_host.text, "imap.fastmail.com");
        assert!(s.add.password.text.is_empty(), "credentials never sync");
    }

    #[test]
    fn the_plan_line_counts_mailboxes() {
        let mut s = AppState::new();
        samples::accounts(&mut s);
        assert_eq!(plan_line(&s), "3 of 3 on Free");
        add_another(&mut s);
        assert!(matches!(s.limit, Some(crate::account::Limit::Mailboxes { used: 3, limit: 3, .. })));
        assert_eq!(thousands(41_220), "41,220");
    }

    #[test]
    fn inbox_zero_duration_and_midnight_helpers() {
        assert_eq!(format_reply_duration(45), "45s");
        assert_eq!(format_reply_duration(840), "14m");
        assert_eq!(format_reply_duration(3600), "1h");
        assert_eq!(format_reply_duration(5400), "1h 30m");
        assert_eq!(format_reply_duration(90_000), "1d");
        let off = time::UtcOffset::UTC;
        let now = 1_796_377_260; // Fri Dec 4 2026 09:41 UTC
        assert_eq!(local_midnight(now, off), 1_796_342_400);
        assert_eq!(snoozed_until_phrase(now + 3 * 86_400, now, off).as_deref(), Some("until Monday"));
    }

    #[test]
    fn import_config_routes_to_providers_or_reconnect_without_duplicating_synced_accounts() {
        use crate::settings::{PortableConfig, PortableCore, PortableMailbox, Prefs};

        // 1. Legacy file without `mailboxes` imports settings and opens the normal Providers picker.
        let mut s = AppState::new();
        samples::welcome(&mut s);
        let cfg = PortableConfig::from_prefs(
            &Prefs::default(),
            &crate::keys::Keymap::for_preset(Preset::Superhuman),
            PortableCore { appearance: crate::theme::Appearance::Light, density: crate::inbox_view::Density::Compact, undo_send_secs: 20 },
        );
        apply_imported_config(&mut s, cfg, None);
        assert_eq!(s.onboarding.flow, Some(Step::Providers));
        assert!(to_reconnect(&s).is_empty());
        assert_eq!(s.appearance, crate::theme::Appearance::Light);
        assert_eq!(s.onboarding.preset, Preset::Superhuman);

        // 2. File with `mailboxes`: reuses an existing synced account (no duplicate) and stages new ones.
        let mut s2 = AppState::new();
        samples::reconnect(&mut s2);
        s2.onboarding.flow = Some(Step::Welcome);
        let before_accounts = s2.accounts.len();
        let mut cfg2 = PortableConfig::from_prefs(&Prefs::default(), &crate::keys::Keymap::default(), PortableCore::of(&s2));
        cfg2.mailboxes = vec![
            // Already exists in `s2.accounts` as Fastmail IMAP:
            PortableMailbox {
                provider: ProviderKind::Imap,
                address: "me@alexrivera.example".into(),
                display_name: Some("Alex Personal".into()),
                aliases: vec![],
                imap_host: Some("imap.fastmail.com".into()),
                imap_port: Some(993),
                imap_security: Some(pm_core::Security::Tls),
                smtp_host: Some("smtp.fastmail.com".into()),
                smtp_port: Some(465),
                smtp_security: Some(pm_core::Security::Tls),
                username: Some("me@alexrivera.example".into()),
            },
            // New mailbox from config:
            PortableMailbox {
                provider: ProviderKind::Imap,
                address: "ops@northwind.example".into(),
                display_name: Some("Northwind Ops".into()),
                aliases: vec![],
                imap_host: Some("imap.northwind.example".into()),
                imap_port: Some(143),
                imap_security: Some(pm_core::Security::StartTls),
                smtp_host: Some("smtp.northwind.example".into()),
                smtp_port: Some(587),
                smtp_security: Some(pm_core::Security::StartTls),
                username: Some("ops-login".into()),
            },
        ];
        apply_imported_config(&mut s2, cfg2, None);
        assert_eq!(s2.onboarding.flow, Some(Step::Providers));
        assert_eq!(s2.accounts.len(), before_accounts, "existing synced account reused, no duplicate");
        assert_eq!(s2.onboarding.imported.len(), 1);
        let imp_id = s2.onboarding.imported[0].id.clone();
        reconnect(&mut s2, &imp_id);
        assert!(s2.add.form);
        assert_eq!(s2.add.email.text, "ops@northwind.example");
        assert_eq!(s2.add.imap_host.text, "imap.northwind.example");
        assert_eq!(s2.add.imap_port.text, "143");
        assert_eq!(s2.add.imap_security, Some(pm_core::Security::StartTls));
        assert_eq!(s2.add.username.text, "ops-login");
        assert!(s2.add.password.text.is_empty(), "passwords are never in penmail.json");
    }
}
