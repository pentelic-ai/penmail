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
    pub snoozed: usize,
    pub next: Vec<Upcoming>,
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
    /// First inbox: which tour card shows (0–2); `None` once the tour is done.
    pub coach: Option<u8>,
    pub zero: Zero,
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

/// Back (Escape): a form goes back to the tiles, a step to the one before.
pub fn back(s: &mut AppState) {
    if s.add.busy {
        return;
    }
    let Some(step) = s.onboarding.flow else { return };
    if step == Step::Providers && s.add.form {
        s.add.form = false;
        s.add.error = None;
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
        return;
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

/// Every mailbox has synced once.
fn first_sync_settled(s: &AppState) -> bool {
    s.syncing_accounts.is_empty() && (s.last_sync.is_some() || s.sample && !s.items.is_empty())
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

/// The first-sync panel's "Go to inbox".
pub fn close_sync_panel(s: &mut AppState) {
    s.onboarding.sync_panel = false;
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
/// whenever every inbox is empty while mail is still arriving.
pub fn sync_panel_visible(s: &AppState) -> bool {
    if s.phase != Phase::Inbox || s.accounts.is_empty() || s.searching() || s.folder != crate::state::Folder::AllInboxes {
        return false;
    }
    (s.onboarding.first_inbox() && s.onboarding.sync_panel) || (s.items.is_empty() && !s.syncing_accounts.is_empty())
}

/// The inbox-zero screen replaces the list and reader: All Inboxes, nothing in it, nothing
/// arriving.
pub fn zero_visible(s: &AppState) -> bool {
    s.phase == Phase::Inbox
        && !s.onboarding.screen()
        && s.folder == crate::state::Folder::AllInboxes
        && s.items.is_empty()
        && (s.accounts.is_empty() || s.syncing_accounts.is_empty())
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
    }
    s.onboarding.checked_for = Some(s.accounts.len());
    if s.onboarding.flow == Some(Step::Providers) && to_reconnect(s).is_empty() {
        go(s, Step::Accounts);
    }
}

// ───────────────────────────── reconnecting mailboxes from another Mac ─────────────────────────────

/// The add-account tile that connects `a`.
pub fn choice_for(a: &Account) -> ProviderChoice {
    match a.provider {
        ProviderKind::Graph => ProviderChoice::Microsoft,
        ProviderKind::Resend => ProviderChoice::Resend,
        ProviderKind::Gmail => ProviderChoice::Gmail,
        ProviderKind::Imap => {
            let host = a.imap.as_ref().map(|i| i.imap.host.as_str()).unwrap_or("");
            if host.ends_with("mail.me.com") {
                ProviderChoice::ICloud
            } else if host.ends_with("fastmail.com") {
                ProviderChoice::Fastmail
            } else {
                ProviderChoice::OtherImap
            }
        }
    }
}

/// What reconnecting `a` asks for.
pub fn reconnect_label(a: &Account) -> &'static str {
    match choice_for(a) {
        ProviderChoice::Microsoft => "Sign in again",
        ProviderChoice::Resend => "Enter API key",
        ProviderChoice::Gmail => "Coming soon",
        _ => "Enter app password",
    }
}

/// Opens the account's form, filled in from the synced setup (Microsoft goes straight to the
/// browser). Saving it stores the secret for the existing account (same id, colour and record).
pub fn reconnect(s: &mut AppState, id: &AccountId) {
    let Some(a) = s.account(id).cloned() else { return };
    let choice = choice_for(&a);
    if !choice.available() || s.add.busy {
        return;
    }
    let mut add = AddAccount { choice, form: true, email: TextEdit::new(a.email.clone()), ..AddAccount::default() };
    if let Some(im) = &a.imap {
        add.imap_host = TextEdit::new(im.imap.host.clone());
        add.imap_port = TextEdit::new(im.imap.port.to_string());
        add.smtp_host = TextEdit::new(im.smtp.host.clone());
        add.smtp_port = TextEdit::new(im.smtp.port.to_string());
    }
    add.aliases = TextEdit::new(a.aliases.join(", "));
    s.add = add;
    s.onboarding.flow = Some(Step::Providers);
    if choice == ProviderChoice::Microsoft && !s.sample {
        s.add.busy = true;
        crate::worker::add_microsoft_account(Some(a.email));
    }
}

/// Mailboxes still to reconnect, in sidebar order.
pub fn to_reconnect(s: &AppState) -> Vec<&Account> {
    s.accounts.iter().filter(|a| s.onboarding.missing.contains(&a.id)).collect()
}

/// Looks for each mailbox's password or token in the Keychain, off the UI thread.
fn check_credentials(accounts: Vec<Account>) {
    let Some(ctx) = crate::worker::ctx() else { return };
    let c = ctx.clone();
    ctx.rt.spawn_blocking(move || {
        let missing: HashSet<AccountId> =
            accounts.iter().filter(|a| !crate::worker::has_credentials(&c, a)).map(|a| a.id.clone()).collect();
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
pub fn on_key(s: &mut AppState, ev: &KeyEvent) -> Option<bool> {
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
    if ev.key == Key::Escape {
        back(s);
        return Some(true);
    }
    let handled = match step {
        Step::Providers if !s.add.form && plain => match &ev.key {
            Key::Text(t) => match t.parse::<usize>() {
                Ok(n @ 1..=6) => {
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
        s.onboarding.zero = Zero { snoozed, next };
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
    if s.syncing_accounts.contains(&a.id) || server.is_some_and(|n| stored < n && !complete) {
        return Sync::Syncing { stored, server };
    }
    if p.is_none() || stored == 0 && server.is_none() {
        return Sync::Queued;
    }
    Sync::Synced { stored: server.unwrap_or(stored).max(stored) }
}

/// "Microsoft 365", "Fastmail · IMAP".
pub fn provider_name(a: &Account) -> &'static str {
    match choice_for(a) {
        ProviderChoice::Microsoft => "Microsoft 365",
        ProviderChoice::Resend => "Resend Inboxes",
        ProviderChoice::ICloud => "iCloud · IMAP",
        ProviderChoice::Fastmail => "Fastmail · IMAP",
        ProviderChoice::OtherImap => "IMAP / SMTP",
        ProviderChoice::Gmail => "Google Workspace",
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
        providers(s);
        s.add.choice = ProviderChoice::Fastmail;
        s.add.form = true;
        s.add.prefill_servers();
        s.add.email = TextEdit::new("me@alexrivera.example");
        s.add.password = TextEdit::new("abcd-efgh-ijkl-mnop");
    }

    pub fn resend(s: &mut AppState) {
        providers(s);
        s.add.choice = ProviderChoice::Resend;
        s.add.form = true;
        s.add.email = TextEdit::new("hello@harbor.example");
        s.add.aliases = TextEdit::new("alerts@harbor.example");
        s.add.password = TextEdit::new("re_8a9f2c1d0e3b4a5f6789");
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
        s.syncing_accounts.insert(AccountId::new("a0"));
    }

    pub fn accounts(s: &mut AppState) {
        base(s, Step::Accounts);
        mailboxes(s);
    }

    pub fn personalize(s: &mut AppState) {
        accounts(s);
        s.onboarding.flow = Some(Step::Personalize);
    }

    pub fn shortcuts(s: &mut AppState) {
        accounts(s);
        s.onboarding.flow = Some(Step::Shortcuts);
        tried(s, Command::NextMessage);
        tried(s, Command::Archive);
    }

    /// "States · 02 First sync": the newest mail has arrived; the rest is still coming.
    pub fn first_sync(s: &mut AppState) {
        base(s, Step::FirstInbox);
        let keep: Vec<_> = s.items.iter().take(2).cloned().collect();
        mailboxes(s);
        s.accounts.push(acct("a3", ProviderKind::Imap, "me@alexrivera.example", Some("imap.fastmail.com"), 6));
        s.accounts.push(acct("a4", ProviderKind::Imap, "alex@icloud.example", Some("imap.mail.me.com"), 7));
        s.syncing_accounts.insert(AccountId::new("a3"));
        s.onboarding.progress.push(Progress { account: AccountId::new("a3"), stored: 910, server: Some(2850), complete: false });
        s.onboarding.indexed = s.onboarding.progress.iter().map(|p| p.stored).sum();
        s.last_sync = None;
        s.items = keep;
        s.sample_items = s.items.clone();
        s.selected = None;
        s.body = crate::state::Body::default();
        s.unread = s.items.iter().filter(|i| i.meta.unread()).count() as u32;
        s.onboarding.sync_panel = true;
        s.onboarding.coach = Some(0);
    }

    /// "Onboarding · 09 First inbox": the tour's first card over the route badge.
    pub fn first_inbox(s: &mut AppState) {
        base(s, Step::FirstInbox);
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
        let up = |from: &str, subject: &str, color, days: i64| Upcoming {
            from: from.into(),
            subject: subject.into(),
            color,
            until: sample::now() + days * 86_400 - 3600,
        };
        s.onboarding.zero = Zero {
            snoozed: 3,
            next: vec![
                up("Jordan Lee", "Re: Portal access for new team members", 3, 3),
                up("Theo Marsh", "Invoice #1042 question", 1, 3),
                up("Cloudflare", "Your SSL certificate renews in 7 days", 5, 3),
            ],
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
}
