//! Background work: one tokio runtime off the UI thread for the cloud client and mail sync.
//! Results come back as `AppHandle::update` closures, so the UI thread never blocks on the
//! network or the Keychain.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use pm_cloud::{Client, DeviceInfo, Flavor, SignIn, TokenStore};
use pm_core::{Account, AccountId, ImapSettings, MailboxRole, ProviderKind};
use pm_crypto::keychain::{self, Scope, SecretStore};
use pm_store::{Store, StoreKey};
use rune::AppHandle;

use crate::state::{self, AppState, Phase};

/// How many of the newest messages per mailbox a sync fetches.
pub const SYNC_LIMIT: u32 = 200;

/// Cancellation handle for one active browser sign-in task (loopback wait or token exchange).
struct OAuthTask {
    seq: u64,
    cancel: Option<tokio::sync::oneshot::Sender<()>>,
    abort: tokio::task::AbortHandle,
}

impl OAuthTask {
    fn stop(mut self) {
        if let Some(tx) = self.cancel.take() {
            let _ = tx.send(());
        }
        self.abort.abort();
    }
}

#[derive(Default)]
struct OAuthSlot(Mutex<Option<OAuthTask>>);

impl OAuthSlot {
    fn replace(&self, seq: u64, cancel: Option<tokio::sync::oneshot::Sender<()>>, abort: tokio::task::AbortHandle) {
        let prev = self.0.lock().ok().and_then(|mut g| g.replace(OAuthTask { seq, cancel, abort }));
        if let Some(old) = prev {
            old.stop();
        }
    }

    fn cancel(&self) {
        let prev = self.0.lock().ok().and_then(|mut g| g.take());
        if let Some(old) = prev {
            old.stop();
        }
    }

    fn is_current(&self, seq: u64) -> bool {
        self.0.lock().ok().is_some_and(|g| g.as_ref().is_some_and(|t| t.seq == seq))
    }

    fn clear_if(&self, seq: u64) {
        if let Ok(mut g) = self.0.lock()
            && g.as_ref().is_some_and(|t| t.seq == seq)
        {
            *g = None;
        }
    }
}

/// The worker's shared context.
pub struct Ctx {
    pub rt: tokio::runtime::Runtime,
    pub handle: AppHandle<AppState>,
    pub cloud: Client,
    pub secrets: Arc<dyn SecretStore>,
    pub data_dir: PathBuf,
    pub store_key: Mutex<Option<StoreKey>>,
    /// Wakes the outbox when a draft is queued.
    pub outbox: tokio::sync::Notify,
    /// Wakes the op runner when a mail action is recorded.
    pub ops: tokio::sync::Notify,
    /// Wakes the snooze clock when a snooze is set.
    pub snoozes: tokio::sync::Notify,
    /// Asks the vault sync loop for a (debounced) sync.
    pub vault_kick: tokio::sync::Notify,
    /// The vault key and pairing state, once known.
    pub live: crate::sync::Shared,
    /// Abort handles for each account's sync/IDLE and backfill tasks (cancelled on remove).
    pub account_tasks: Mutex<HashMap<AccountId, Vec<tokio::task::AbortHandle>>>,
    /// When true, background backfill workers pause between batches until resumed.
    pub backfill_paused: AtomicBool,
    /// Wakes paused backfill workers when resumed.
    pub backfill_resume: tokio::sync::Notify,
    /// Active Microsoft add-account browser OAuth attempt.
    add_microsoft_oauth: OAuthSlot,
    /// Active Microsoft re-authentication browser OAuth attempt.
    reauth_microsoft_oauth: OAuthSlot,
    /// Active Google add-account browser OAuth attempt.
    add_google_oauth: OAuthSlot,
    /// Active Google re-authentication browser OAuth attempt.
    reauth_google_oauth: OAuthSlot,
    /// Active Pentelic account sign-in callback exchange task.
    sign_in_oauth: OAuthSlot,
    /// Live OS network reachability from `NWPathMonitor` (self-healed on any successful sync).
    pub os_online: Arc<AtomicBool>,
    /// Consecutive transient send retry attempts per draft id (backoff: 15 s, 30 s, 60 s).
    send_retry_attempts: Mutex<HashMap<String, u32>>,
}

impl Ctx {
    /// True when the OS reachability monitor reports a satisfied route (or a sync just succeeded).
    pub fn is_os_online(&self) -> bool {
        self.os_online.load(Ordering::Acquire)
    }

    fn bump_send_retry(&self, draft_id: &str) -> u32 {
        let Ok(mut map) = self.send_retry_attempts.lock() else { return 1 };
        let entry = map.entry(draft_id.to_owned()).or_insert(0);
        *entry = entry.saturating_add(1);
        *entry
    }

    fn clear_send_retry(&self, draft_id: &str) {
        if let Ok(mut map) = self.send_retry_attempts.lock() {
            map.remove(draft_id);
        }
    }
}

static CTX: OnceLock<Arc<Ctx>> = OnceLock::new();

pub fn ctx() -> Option<Arc<Ctx>> {
    CTX.get().cloned()
}

pub fn handle() -> Option<AppHandle<AppState>> {
    CTX.get().map(|c| c.handle.clone())
}

/// Where the store lives: `~/Library/Application Support/<bundle id>`, or `PENMAIL_DATA_DIR`.
pub fn data_dir(flavor: Flavor) -> PathBuf {
    if let Some(d) = std::env::var_os("PENMAIL_DATA_DIR") {
        return PathBuf::from(d);
    }
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    home.join("Library/Application Support").join(flavor.bundle_id())
}

/// Starts the worker. Headless runs (snapshots, scripts) never start it: they must not touch
/// the network or the person's Keychain.
pub fn start(handle: AppHandle<AppState>) {
    let flavor = Flavor::current();
    let mut secrets = keychain::system();
    // Staging only: `PENMAIL_PROFILE=b` keeps a second profile's secrets apart, so one Mac can
    // play two devices in live tests (pair with its own PENMAIL_DATA_DIR).
    if flavor == Flavor::Staging
        && let Ok(p) = std::env::var("PENMAIL_PROFILE")
        && !p.trim().is_empty()
    {
        secrets = Arc::new(keychain::Prefixed::new(secrets, format!("profile-{}", p.trim())));
    }
    let tokens = TokenStore::new(secrets.clone(), flavor);
    let Ok(cloud) = Client::new(flavor, tokens) else { return };
    let Ok(rt) = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().thread_name("penmail-worker").build() else {
        return;
    };
    let ctx = Arc::new(Ctx {
        rt,
        handle,
        cloud,
        secrets,
        data_dir: data_dir(flavor),
        store_key: Mutex::new(None),
        outbox: tokio::sync::Notify::new(),
        ops: tokio::sync::Notify::new(),
        snoozes: tokio::sync::Notify::new(),
        vault_kick: tokio::sync::Notify::new(),
        live: Default::default(),
        account_tasks: Mutex::new(HashMap::new()),
        backfill_paused: AtomicBool::new(false),
        backfill_resume: tokio::sync::Notify::new(),
        add_microsoft_oauth: OAuthSlot::default(),
        reauth_microsoft_oauth: OAuthSlot::default(),
        add_google_oauth: OAuthSlot::default(),
        reauth_google_oauth: OAuthSlot::default(),
        sign_in_oauth: OAuthSlot::default(),
        os_online: Arc::new(AtomicBool::new(true)),
        send_retry_attempts: Mutex::new(HashMap::new()),
    });
    if CTX.set(ctx.clone()).is_err() {
        return;
    }
    let info = device_info();
    crate::crash::install(ctx.data_dir.clone(), info.os, info.model);
    // Debug builds: `PENMAIL_TEST_CRASH=1` panics the worker once, to test the reporter.
    if cfg!(debug_assertions) && std::env::var("PENMAIL_TEST_CRASH").is_ok_and(|v| v == "1") {
        ctx.rt.spawn(async {
            tokio::time::sleep(Duration::from_secs(3)).await;
            panic!("test crash for the reporter (sending as support@fernhill.example)");
        });
    }
    let c = ctx.clone();
    ctx.rt.spawn(async move { launch(c).await });
    let c = ctx.clone();
    ctx.rt.spawn(async move { outbox(c).await });
    let c = ctx.clone();
    ctx.rt.spawn(async move { op_runner(c).await });
    let c = ctx.clone();
    ctx.rt.spawn(async move { snooze_clock(c).await });
    let c = ctx.clone();
    ctx.rt.spawn(async move { crate::sync::sync_loop(c).await });
    let c = ctx.clone();
    ctx.rt.spawn(async move { crate::sync::watch_pairings(c).await });
    let c = ctx.clone();
    ctx.rt.spawn(async move { reachability_monitor(c).await });
    let c = ctx.clone();
    ctx.rt.spawn(async move { disk_monitor(c).await });
}

pub fn kick_snoozes() {
    if let Some(c) = ctx() {
        c.snoozes.notify_one();
    }
}

/// Wakes snoozed messages and due follow-up reminders when their time comes (and at launch for
/// any that came due while Penmail was closed).
async fn snooze_clock(ctx: Arc<Ctx>) {
    loop {
        let c = ctx.clone();
        let now = crate::compose::now();
        let (woke, woke_fu, next) = tokio::task::spawn_blocking(move || {
            let Some(mut store) = open_store(&c) else { return (0, 0, None) };
            let woke = store.wake_due(now).map(|v| v.len()).unwrap_or(0);
            let woke_fu = store.wake_due_follow_ups(now).map(|v| v.len()).unwrap_or(0);
            let next_snz = store.next_wake().ok().flatten();
            let next_fu = store.next_follow_up_wake().ok().flatten();
            let next = match (next_snz, next_fu) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
            (woke, woke_fu, next)
        })
        .await
        .unwrap_or_default();
        if woke > 0 {
            ctx.handle.update(move |s, _| s.snoozes_woke(woke));
            crate::sync::kick();
        }
        if woke_fu > 0 {
            ctx.handle.update(move |s, _| s.follow_ups_woke(woke_fu));
        }
        let wait = match next {
            Some(t) => Duration::from_secs((t - crate::compose::now()).clamp(1, 3600) as u64),
            None => Duration::from_secs(3600),
        };
        let _ = tokio::time::timeout(wait, ctx.snoozes.notified()).await;
    }
}

/// Asks the op runner to look at the log now.
pub fn kick_ops() {
    if let Some(c) = ctx() {
        c.ops.notify_one();
    }
}

/// Replays the op log against each provider: claims due ops, applies them per account, records
/// the results, and refreshes the UI. Transient failures back off; refusals roll back.
async fn op_runner(ctx: Arc<Ctx>) {
    let c = ctx.clone();
    let _ = tokio::task::spawn_blocking(move || open_store(&c).map(|s| s.requeue_running_ops())).await;
    loop {
        if !ctx.is_os_online() {
            let _ = tokio::time::timeout(Duration::from_secs(60), ctx.ops.notified()).await;
            continue;
        }
        let c = ctx.clone();
        let now = crate::compose::now();
        let (ops, accounts) = tokio::task::spawn_blocking(move || {
            let Some(mut store) = open_store(&c) else { return (Vec::new(), Vec::new()) };
            let _ = store.prune_ops(now - 7 * 86_400);
            (store.claim_ops(now, 200).unwrap_or_default(), store.accounts().unwrap_or_default())
        })
        .await
        .unwrap_or_default();
        let mut outcomes = Vec::new();
        for account in &accounts {
            let mine: Vec<_> = ops.iter().filter(|o| o.account == account.id).cloned().collect();
            if mine.is_empty() {
                continue;
            }
            let mut results: Vec<Result<pm_sync::Applied, pm_sync::Error>> = Vec::with_capacity(mine.len());
            let mut synced_targets: Vec<Account> = Vec::new();
            match pm_sync::provider_for(account, &ctx.secrets) {
                Ok(p) => {
                    let has_cross = mine.iter().any(|o| matches!(o.action, pm_core::MailAction::CopyThenArchive { .. }));
                    if !has_cross {
                        results = p.apply(&mine).await;
                    } else {
                        for op in &mine {
                            match &op.action {
                                pm_core::MailAction::CopyThenArchive { target_account, target_remote_name, .. } => {
                                    let Some(dst) = accounts.iter().find(|a| &a.id == target_account) else {
                                        let err = "target account no longer connected".to_owned();
                                        let op_id = op.id;
                                        let err_ui = err.clone();
                                        ctx.handle.update(move |s, _| {
                                            s.on_copy_event(pm_sync::CopyEvent::Failed { op: op_id, error: err_ui, retrying: false });
                                        });
                                        results.push(Err(pm_sync::Error::Invalid(err)));
                                        continue;
                                    };
                                    let c_raw = ctx.clone();
                                    let msg_id = op.message.clone();
                                    let cached = tokio::task::spawn_blocking(move || {
                                        open_store(&c_raw).and_then(|s| s.body(&msg_id).ok().flatten())
                                    })
                                    .await
                                    .ok()
                                    .flatten();
                                    let target_provider = match pm_sync::provider_for(dst, &ctx.secrets) {
                                        Ok(tp) => tp,
                                        Err(e) => {
                                            let err = e.to_string();
                                            let op_id = op.id;
                                            let err_ui = err.clone();
                                            ctx.handle.update(move |s, _| {
                                                s.on_copy_event(pm_sync::CopyEvent::Failed { op: op_id, error: err_ui, retrying: false });
                                            });
                                            results.push(Err(pm_sync::Error::Other(err)));
                                            continue;
                                        }
                                    };
                                    let handle = ctx.handle.clone();
                                    let res = pm_sync::cross_account_copy(
                                        op,
                                        cached,
                                        p.as_ref(),
                                        target_provider.as_ref(),
                                        target_remote_name,
                                        move |ev| {
                                            handle.update(move |s, _| s.on_copy_event(ev));
                                        },
                                    )
                                    .await;
                                    if res.is_ok() && !synced_targets.iter().any(|a| a.id == dst.id) {
                                        synced_targets.push(dst.clone());
                                    }
                                    results.push(res);
                                }
                                _ => {
                                    let mut single = p.apply(std::slice::from_ref(op)).await;
                                    results.push(single.pop().unwrap_or(Ok(pm_sync::Applied::Done(None))));
                                }
                            }
                        }
                    }
                }
                Err(e) => results = mine.iter().map(|_| Err(pm_sync::Error::Other(e.to_string()))).collect(),
            }
            for dst in synced_targets {
                spawn_sync_once(&ctx, dst, state::SyncReason::Background);
            }
            let c = ctx.clone();
            let recorded =
                tokio::task::spawn_blocking(move || open_store(&c).and_then(|s| pm_sync::record_results(&s, &mine, results, now).ok()))
                    .await
                    .ok()
                    .flatten()
                    .unwrap_or_default();
            if recorded.iter().any(|o| o.result.is_err() && !o.retrying || o.result == Ok(pm_sync::Applied::Gone)) {
                // The server disagreed: show what it has.
                spawn_sync_once(&ctx, account.clone(), state::SyncReason::Background);
            }
            outcomes.extend(recorded);
        }
        if !outcomes.is_empty() {
            ctx.handle.update(move |s, _| s.ops_finished(outcomes));
        }
        let c = ctx.clone();
        let next = tokio::task::spawn_blocking(move || open_store(&c).and_then(|s| s.next_op_due().ok().flatten())).await.ok().flatten();
        let wait = match next {
            Some(t) => Duration::from_secs((t - crate::compose::now()).clamp(0, 3600) as u64).max(Duration::from_millis(100)),
            None => Duration::from_secs(3600),
        };
        let _ = tokio::time::timeout(wait, ctx.ops.notified()).await;
    }
}

/// Opens the store on the calling thread (each thread gets its own connection).
pub fn open_store(ctx: &Ctx) -> Option<Store> {
    let key = {
        let mut k = ctx.store_key.lock().ok()?;
        if k.is_none() {
            *k = StoreKey::load_or_create(ctx.secrets.as_ref(), "default").ok();
            // Debug builds: let a live test run read the store afterwards (`--dump-store`).
            if cfg!(debug_assertions)
                && let (Some(path), Some(key)) = (std::env::var_os("PENMAIL_STORE_KEY_OUT"), k.as_ref())
            {
                let _ = std::fs::write(path, key.as_bytes());
            }
        }
        k.clone()?
    };
    Store::open(&ctx.data_dir, key).ok()
}

/// Debug builds only: `PENMAIL_OFFLINE_DEV=1` skips the Pentelic sign-in so the shell can be
/// driven against a local test mail server without the cloud, and
/// `PENMAIL_DEV_IMAP=user:password@host:port` adds a plain-IMAP test account (SMTP on 3025).
/// Release builds ignore both.
fn offline_dev() -> bool {
    cfg!(debug_assertions) && std::env::var("PENMAIL_OFFLINE_DEV").is_ok_and(|v| v == "1")
}

fn dev_imap() -> Option<NewImap> {
    if !cfg!(debug_assertions) {
        return None;
    }
    let spec = std::env::var("PENMAIL_DEV_IMAP").ok()?;
    let (cred, hostport) = spec.rsplit_once('@')?;
    let (user, pass) = cred.split_once(':')?;
    let (host, port) = hostport.split_once(':')?;
    let settings = ImapSettings {
        imap: pm_core::Endpoint::new(host, port.parse().ok()?, pm_core::Security::Plain),
        smtp: pm_core::Endpoint::new(host, 3025, pm_core::Security::Plain),
        username: user.to_owned(),
    };
    Some(NewImap { email: user.to_owned(), name: Some("Fernhill support".into()), settings, password: pass.to_owned(), choice: None })
}

async fn launch(ctx: Arc<Ctx>) {
    if offline_dev() {
        let store_ctx = ctx.clone();
        let accounts = tokio::task::spawn_blocking(move || {
            let Some(s) = open_store(&store_ctx) else { return Vec::new() };
            s.accounts()
                .unwrap_or_default()
                .into_iter()
                .map(|a| {
                    let reason = if account_has_synced(&s, &a.id) { state::SyncReason::Background } else { state::SyncReason::Initial };
                    (a, reason)
                })
                .collect::<Vec<_>>()
        })
        .await
        .unwrap_or_default();
        ctx.handle.update(|s, _| {
            s.phase = Phase::Inbox;
            s.reload_from_store();
        });
        if accounts.is_empty()
            && let Some(new) = dev_imap()
        {
            add_imap_account(new);
        }
        for (a, reason) in accounts {
            spawn_account(&ctx, a, reason);
        }
        return;
    }
    // Device and synced preferences, search history and saved searches.
    let c = ctx.clone();
    let prefs = tokio::task::spawn_blocking(move || {
        let s = open_store(&c)?;
        let notify =
            s.kv(crate::macos::notify::pref_keys::CONFIG).ok().flatten().and_then(|v| crate::macos::notify::NotifyPrefs::from_json(&v));
        let muted: Vec<pm_core::ThreadId> = s
            .kv(crate::macos::notify::pref_keys::MUTED_THREADS)
            .ok()
            .flatten()
            .and_then(|v| serde_json::from_str::<Vec<String>>(&v).ok())
            .unwrap_or_default()
            .into_iter()
            .map(pm_core::ThreadId::new)
            .collect();
        let blocked: Vec<String> = s
            .kv(crate::macos::notify::pref_keys::BLOCKED_SENDERS)
            .ok()
            .flatten()
            .and_then(|v| serde_json::from_str::<Vec<String>>(&v).ok())
            .unwrap_or_default();
        Some((
            s.kv(crate::account::keys::CRASH_REPORTS).ok().flatten().as_deref() == Some("true"),
            s.kv(crate::account::keys::APPROVE_DEVICES).ok().flatten().as_deref() != Some("false"),
            s.kv(crate::account::keys::APPEARANCE).ok().flatten().and_then(|v| crate::theme::Appearance::parse(&v)),
            s.kv(crate::account::keys::DENSITY).ok().flatten().as_deref().map(crate::inbox_view::Density::parse).unwrap_or_default(),
            s.kv(crate::account::keys::PREVIEW).ok().flatten().as_deref() != Some("false"),
            s.kv(crate::account::keys::SIDEBAR_COLLAPSED).ok().flatten().as_deref() == Some("true"),
            s.kv(crate::account::keys::MERGED_CONVERSATIONS).ok().flatten().as_deref() == Some("true"),
            crate::search::load_recent(&s),
            crate::search::load_saved(&s),
            s.indexed_message_count().unwrap_or(0),
            crate::compose::parse_undo_secs(s.kv(crate::account::keys::UNDO_SEND_SECS).ok().flatten().as_deref()),
            (load_prefs(&s), notify, muted, blocked, crate::ai::load_summary_prefs(&s)),
        ))
    })
    .await
    .ok()
    .flatten();
    let crash_opt_in = prefs.as_ref().is_some_and(|p| p.0);
    // Apple FoundationModels: macOS 26+ Apple silicon with Apple Intelligence on. Checked on
    // this Mac only (no network). Elsewhere every AI surface stays hidden.
    let ai_avail = tokio::task::spawn_blocking(pm_ai::availability).await.unwrap_or(pm_ai::Availability::UnsupportedDevice);
    if let Some((
        crash,
        approve,
        appearance,
        density,
        preview,
        collapsed,
        merged,
        recent,
        saved,
        indexed,
        undo_secs,
        ((app_prefs, keymap), notify_prefs, muted, blocked, ai_summary_prefs),
    )) = prefs
    {
        let saved_appearance = if crate::theme::cli_appearance().is_none() { appearance } else { None };
        if let Some(a) = saved_appearance {
            ctx.handle.set_color_scheme(a.color_scheme());
        }
        ctx.handle.update(move |s, tx| {
            s.crash_reports = crash;
            s.approve_devices = approve;
            if let Some(a) = saved_appearance {
                s.appearance = a;
                tx.set_color_scheme(a.color_scheme());
            }
            s.inbox.density = density;
            s.inbox.show_preview = preview;
            s.inbox.sidebar_collapsed = collapsed;
            s.inbox.merged_mode = merged;
            s.search_ui.recent = recent;
            s.search_ui.saved = saved;
            s.search_ui.indexed_total = indexed;
            s.undo_send_secs = undo_secs;
            s.prefs = app_prefs;
            s.set_keymap_loaded(keymap);
            if let Some(np) = notify_prefs {
                s.macos.notify = np;
            }
            s.macos.muted_threads = muted.into_iter().collect();
            s.macos.blocked_senders = blocked.into_iter().collect();
            s.ai.summary_prefs = ai_summary_prefs;
            let ai_on = s.prefs.privacy.ai_summaries;
            s.set_ai_status(ai_avail, ai_on);
        });
    } else {
        ctx.handle.update(move |s, _| {
            s.set_ai_status(ai_avail, true);
        });
    }
    // A crash report from the last run goes out only when the person opted in; it's deleted
    // either way.
    let crashed = crate::crash::take(&ctx.data_dir);
    if let Some(report) = crashed
        && crash_opt_in
        && let Ok(body) = serde_json::to_value(&report)
    {
        let _ = ctx.cloud.crash(&body).await;
    }
    // Local data first: the inbox shows from the store before any network.
    let store_ctx = ctx.clone();
    let accounts = tokio::task::spawn_blocking(move || {
        let Some(s) = open_store(&store_ctx) else { return Vec::new() };
        s.accounts()
            .unwrap_or_default()
            .into_iter()
            .map(|a| {
                let reason = if account_has_synced(&s, &a.id) { state::SyncReason::Background } else { state::SyncReason::Initial };
                (a, reason)
            })
            .collect::<Vec<_>>()
    })
    .await
    .unwrap_or_default();
    if ctx.cloud.has_session() {
        let me = ctx.cloud.me().await;
        let signed_in = match me {
            Ok(me) => {
                remember_me(&ctx, &me).await;
                let (c, user) = (ctx.clone(), me.user.id.clone());
                ctx.rt.spawn(async move { crate::sync::start(c, user).await });
                let now = crate::compose::now();
                ctx.handle.update(move |s, _| s.set_me_at(me, now));
                true
            }
            // Offline with a stored session: carry on with local data and the cached plan.
            Err(pm_cloud::Error::Network(_)) | Err(pm_cloud::Error::Api { status: 500..=599, .. }) => {
                let cached = cached_me(&ctx).await;
                if let Some(cm) = &cached {
                    let (c, user) = (ctx.clone(), cm.me.user.id.clone());
                    ctx.rt.spawn(async move { crate::sync::start(c, user).await });
                }
                let now = crate::compose::now();
                ctx.handle.update(move |s, _| s.working_offline(cached, now));
                true
            }
            Err(_) => false,
        };
        if signed_in {
            ctx.handle.update(move |s, _| {
                s.phase = Phase::Inbox;
                s.reload_from_store();
                crate::onboarding::resume(s);
                s.maybe_start_briefing();
            });
            for (a, reason) in accounts {
                spawn_account(&ctx, a, reason);
            }
            let c = ctx.clone();
            ctx.rt.spawn(async move { daily(c, true).await });
            return;
        }
    }
    ctx.handle.update(|s, _| s.phase = Phase::Welcome);
}

/// Saves `/me` with the time, so plan limits keep working offline for up to 30 days.
async fn remember_me(ctx: &Arc<Ctx>, me: &pm_cloud::Me) {
    let c = ctx.clone();
    let cached = crate::account::CachedMe { me: me.clone(), at: crate::compose::now() };
    let _ = tokio::task::spawn_blocking(move || open_store(&c).map(|s| s.set_kv_json(crate::account::keys::ME, &cached))).await;
}

async fn cached_me(ctx: &Arc<Ctx>) -> Option<crate::account::CachedMe> {
    let c = ctx.clone();
    tokio::task::spawn_blocking(move || open_store(&c)?.kv_json(crate::account::keys::ME).ok().flatten()).await.ok().flatten()
}

/// Fetches `/v1/me`, refreshes the offline cache on success, and classifies the outcome.
async fn fetch_me_outcome(ctx: &Arc<Ctx>) -> crate::account::MeRefreshOutcome {
    match ctx.cloud.me().await {
        Ok(me) => {
            remember_me(ctx, &me).await;
            crate::account::MeRefreshOutcome::Ok(me)
        }
        Err(pm_cloud::Error::SignedOut) => crate::account::MeRefreshOutcome::SignedOut,
        Err(_) => {
            let cached = cached_me(ctx).await;
            crate::account::MeRefreshOutcome::Offline { cached }
        }
    }
}

/// Same `/v1/me` fetch + offline cache update against an explicit `Client` and `Store`, for tests.
#[cfg(test)]
pub(crate) async fn fetch_me_with_store(cloud: &Client, store: &Store, now: i64) -> crate::account::MeRefreshOutcome {
    match cloud.me().await {
        Ok(me) => {
            let cached = crate::account::CachedMe { me: me.clone(), at: now };
            let _ = store.set_kv_json(crate::account::keys::ME, &cached);
            crate::account::MeRefreshOutcome::Ok(me)
        }
        Err(pm_cloud::Error::SignedOut) => crate::account::MeRefreshOutcome::SignedOut,
        Err(_) => {
            let cached = store.kv_json(crate::account::keys::ME).ok().flatten();
            crate::account::MeRefreshOutcome::Offline { cached }
        }
    }
}

fn next_background_refresh_delay() -> Duration {
    static STEP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let nanos =
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| (d.subsec_nanos() as u64) ^ d.as_secs()).unwrap_or(0);
    let mix = STEP.fetch_add(1, Ordering::Relaxed).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    Duration::from_secs(crate::account::background_refresh_delay_secs(nanos ^ mix))
}

/// Fetches `/v1/me` on demand (manual Refresh, focus return, billing poll, deep link) and updates
/// the UI and offline cache without restarting.
pub fn refresh_me(seq: u64, _trigger: crate::account::RefreshTrigger) {
    let Some(ctx) = ctx() else { return };
    let c = ctx.clone();
    ctx.rt.spawn(async move {
        let now = crate::compose::now();
        if !c.cloud.has_session() {
            let cached = cached_me(&c).await;
            c.handle.update(move |s, _| {
                s.finish_me_refresh(seq, crate::account::MeRefreshOutcome::Offline { cached }, now);
            });
            return;
        }
        let outcome = fetch_me_outcome(&c).await;
        let ok = matches!(&outcome, crate::account::MeRefreshOutcome::Ok(_));
        let signed_out = matches!(&outcome, crate::account::MeRefreshOutcome::SignedOut);
        c.handle.update(move |s, _| {
            if signed_out {
                s.plan_refresh.finish_signed_out(seq);
                signed_out_elsewhere(s);
                return;
            }
            let prev_devices = s.me.as_ref().map(|m| m.devices_used);
            s.finish_me_refresh(seq, outcome, now);
            if ok
                && s.settings.as_ref().is_some_and(|st| st.section == crate::settings::Section::Devices)
                && s.me.as_ref().map(|m| m.devices_used) != prev_devices
            {
                settings_opened(crate::settings::Section::Devices);
            }
        });
    });
}

/// Periodic background account check: once-a-day activity ping plus a fresh `/me` every ~15 minutes
/// (with jitter), which also clears the offline banner when the cloud is back.
async fn daily(ctx: Arc<Ctx>, mut skip_initial_me: bool) {
    loop {
        if !ctx.cloud.has_session() {
            return;
        }
        let now = crate::compose::now();
        let today = crate::account::day(now);
        let c = ctx.clone();
        let last = tokio::task::spawn_blocking(move || open_store(&c)?.kv(crate::account::keys::LAST_PING_DAY).ok().flatten())
            .await
            .ok()
            .flatten();
        if last.as_deref() != Some(today.as_str()) && ctx.cloud.ping().await.is_ok() {
            let c = ctx.clone();
            let _ =
                tokio::task::spawn_blocking(move || open_store(&c).map(|s| s.set_kv(crate::account::keys::LAST_PING_DAY, &today))).await;
        }
        if skip_initial_me {
            skip_initial_me = false;
        } else {
            match fetch_me_outcome(&ctx).await {
                crate::account::MeRefreshOutcome::Ok(me) => {
                    ctx.handle.update(move |s, _| s.apply_me_refresh(me, crate::account::RefreshTrigger::Background, now));
                }
                crate::account::MeRefreshOutcome::SignedOut => {
                    ctx.handle.update(|s, _| signed_out_elsewhere(s));
                    return;
                }
                crate::account::MeRefreshOutcome::Offline { cached } => {
                    ctx.handle.update(move |s, _| s.working_offline(cached, now));
                }
            }
        }
        // Check `/me` roughly every 15 minutes with jitter; the ping itself only goes once per UTC day.
        tokio::time::sleep(next_background_refresh_delay()).await;
    }
}

/// The cloud refused this device (signed out from another device or the website).
fn signed_out_elsewhere(s: &mut AppState) {
    s.me = None;
    s.plan_refresh = Default::default();
    s.phase = Phase::Welcome;
    s.sign_in_error = Some("This Mac was signed out of your Pentelic account. Sign in again to keep your setup in sync.".into());
}

/// Cancels any active Pentelic browser sign-in exchange.
pub fn cancel_sign_in() {
    if let Some(ctx) = ctx() {
        ctx.sign_in_oauth.cancel();
    }
}

/// Cancels any active Microsoft add-account browser OAuth attempt and frees its loopback port.
pub fn cancel_add_microsoft() {
    if let Some(ctx) = ctx() {
        ctx.add_microsoft_oauth.cancel();
    }
}

/// Cancels any active Microsoft re-authentication browser OAuth attempt and frees its loopback port.
pub fn cancel_reauth_microsoft() {
    if let Some(ctx) = ctx() {
        ctx.reauth_microsoft_oauth.cancel();
    }
}

/// Cancels any active Google add-account browser OAuth attempt and frees its loopback port.
pub fn cancel_add_google() {
    if let Some(ctx) = ctx() {
        ctx.add_google_oauth.cancel();
    }
}

/// Cancels any active Google re-authentication browser OAuth attempt and frees its loopback port.
pub fn cancel_reauth_google() {
    if let Some(ctx) = ctx() {
        ctx.reauth_google_oauth.cancel();
    }
}

/// Cancels any active add-account browser OAuth attempt (Microsoft or Google).
pub fn cancel_add_oauth() {
    cancel_add_microsoft();
    cancel_add_google();
}

/// Cancels any active re-authentication browser OAuth attempt (Microsoft or Google).
pub fn cancel_reauth_oauth() {
    cancel_reauth_microsoft();
    cancel_reauth_google();
}

/// Opens the sign-in page and remembers the attempt; the callback arrives through
/// `App::on_open_url` and lands in [`finish_sign_in`].
pub fn begin_sign_in(device_name: String) -> Option<SignIn> {
    SignIn::start(Flavor::current(), device_name).ok()
}

/// Exchanges the callback's code, then loads `/me`. Stale or cancelled `seq` results are ignored.
pub fn finish_sign_in(seq: u64, attempt: SignIn, url: String) {
    let Some(ctx) = ctx() else { return };
    ctx.sign_in_oauth.cancel();
    let c = ctx.clone();
    let jh = ctx.rt.spawn(async move {
        let cb = match attempt.accept_callback(&url) {
            Ok(cb) => cb,
            Err(pm_cloud::Error::Denied(_)) => {
                c.sign_in_oauth.clear_if(seq);
                c.handle.update(move |s, _| {
                    if s.sign_in_seq == seq {
                        s.sign_in_received = false;
                        s.sign_in_error = Some("You cancelled sign-in in your browser.".into());
                    }
                });
                return;
            }
            Err(e) => {
                let msg = e.to_string();
                c.sign_in_oauth.clear_if(seq);
                c.handle.update(move |s, _| {
                    if s.sign_in_seq == seq {
                        s.sign_in_received = false;
                        s.sign_in_error = Some(msg);
                    }
                });
                return;
            }
        };
        let res = c.cloud.exchange(&attempt, &cb, &device_info()).await;
        if !c.sign_in_oauth.is_current(seq) {
            return;
        }
        match res {
            Ok(()) => {
                let me = c.cloud.me().await.ok();
                if !c.sign_in_oauth.is_current(seq) {
                    return;
                }
                if let Some(me) = &me {
                    remember_me(&c, me).await;
                    let (c2, user) = (c.clone(), me.user.id.clone());
                    c.rt.spawn(async move { crate::sync::start(c2, user).await });
                }
                let c2 = c.clone();
                let fetched_me = me.is_some();
                c.rt.spawn(async move { daily(c2, fetched_me).await });
                c.sign_in_oauth.clear_if(seq);
                let now = crate::compose::now();
                c.handle.update(move |s, _| {
                    if s.sign_in_seq != seq {
                        return;
                    }
                    if let Some(me) = me {
                        s.set_me_at(me, now);
                    }
                    s.sign_in = None;
                    s.sign_in_seq = 0;
                    s.sign_in_url.clear();
                    s.sign_in_error = None;
                    s.sign_in_received = false;
                    s.sign_in_started_at = None;
                    s.sign_in_focus_returned_at = None;
                    s.sign_in_abandoned = false;
                    s.phase = Phase::Inbox;
                    s.reload_from_store();
                    crate::onboarding::resume(s);
                });
            }
            Err(pm_cloud::Error::DeviceLimit { limit }) => {
                c.sign_in_oauth.clear_if(seq);
                c.handle.update(move |s, _| {
                    if s.sign_in_seq != seq {
                        return;
                    }
                    s.sign_in = None;
                    s.sign_in_seq = 0;
                    s.sign_in_url.clear();
                    s.sign_in_received = false;
                    s.sign_in_started_at = None;
                    s.sign_in_focus_returned_at = None;
                    s.sign_in_abandoned = false;
                    s.phase = Phase::Welcome;
                    s.limit = Some(crate::account::Limit::Devices { limit });
                });
            }
            Err(e) => {
                let msg = e.to_string();
                c.sign_in_oauth.clear_if(seq);
                c.handle.update(move |s, _| {
                    if s.sign_in_seq == seq {
                        s.sign_in_received = false;
                        s.sign_in_error = Some(msg);
                    }
                });
            }
        }
    });
    ctx.sign_in_oauth.replace(seq, None, jh.abort_handle());
}

/// Opens Polar checkout for Penmail Plus in the browser (signed in), else the pricing page.
pub fn open_checkout(signed_in: bool) {
    let Some(ctx) = ctx() else { return };
    let c = ctx.clone();
    ctx.rt.spawn(async move {
        let url = if signed_in { c.cloud.checkout_url().await.ok() } else { None };
        let url = url.unwrap_or_else(|| "https://pentelic.ai/pricing".into());
        c.handle.update(move |_, tx| crate::ui::parts::open(tx, &url));
    });
}

/// Opens the Polar customer portal (manage or cancel Plus); before the first checkout, the
/// account page.
pub fn open_portal() {
    let Some(ctx) = ctx() else { return };
    let c = ctx.clone();
    ctx.rt.spawn(async move {
        let url = c.cloud.portal_url().await.unwrap_or_else(|_| "https://pentelic.ai/account".into());
        c.handle.update(move |_, tx| crate::ui::parts::open(tx, &url));
    });
}

/// Loads persisted synced and device preferences from the local store.
pub fn load_prefs(store: &Store) -> (crate::settings::Prefs, crate::keys::Keymap) {
    use crate::settings::{Prefs, setting_keys as K};
    let mut p = Prefs::default();
    if let Some(v) = crate::vault::setting(store, K::APPEARANCE)
        && let Ok(a) = serde_json::from_value(v)
    {
        p.appearance = a;
    }
    if let Some(v) = crate::vault::setting(store, K::PRIVACY)
        && let Ok(pr) = serde_json::from_value(v)
    {
        p.privacy = pr;
    }
    if let Ok(Some(v)) = store.kv(crate::account::keys::AI_SUMMARIES) {
        p.privacy.ai_summaries = v != "false";
    }
    if let Ok(Some(v)) = store.kv(crate::account::keys::BACKGROUND_SYNC) {
        p.privacy.background_sync = v != "false";
    }
    if let Some(v) = crate::vault::setting(store, K::ROUTING_RULES)
        && let Ok(r) = serde_json::from_value(v)
    {
        p.routing_rules = r;
    }
    if let Some(v) = crate::vault::setting(store, K::DEFAULT_IDENTITY)
        && let Ok(d) = serde_json::from_value(v)
    {
        p.default_identity = d;
    }
    if let Some(v) = crate::vault::setting(store, K::WARN_MISMATCH)
        && let Ok(w) = serde_json::from_value(v)
    {
        p.warn_identity_mismatch = w;
    }
    if let Some(v) = crate::vault::setting(store, K::SIGNATURES)
        && let Ok(sigs) = serde_json::from_value(v)
    {
        p.signatures = sigs;
    }
    if let Some(v) = crate::vault::setting(store, K::SIG_OPTIONS) {
        if let Some(d) = v.get("delimiter").and_then(|x| x.as_bool()) {
            p.sig_delimiter = d;
        }
        if let Some(a) = v.get("above_quote").and_then(|x| x.as_bool()) {
            p.sig_above_quote = a;
        }
    }
    if let Some(v) = crate::vault::setting(store, K::ACCOUNT_PREFS)
        && let Ok(ap) = serde_json::from_value(v)
    {
        p.account_prefs = ap;
    }
    let keymap = crate::vault::setting(store, K::KEYMAP)
        .and_then(|v| serde_json::from_value::<crate::keys::SavedKeymap>(v).ok())
        .map(|s| crate::keys::Keymap::from_saved(&s))
        .unwrap_or_default();
    (p, keymap)
}

/// Persists a synced setting (`setting.<name>`) in the store and kicks encrypted vault sync.
pub fn save_setting<T: serde::Serialize + Send + 'static>(name: &'static str, value: T) {
    let Some(ctx) = ctx() else { return };
    let c = ctx.clone();
    ctx.rt.spawn_blocking(move || {
        if let Some(s) = open_store(&c)
            && let Ok(v) = serde_json::to_value(value)
            && crate::vault::set_setting(&s, name, &v).is_ok()
        {
            crate::sync::kick();
        }
    });
}

/// Persists every portable preference and keymap at once (used after `penmail.json` import).
pub fn save_all_prefs(prefs: crate::settings::Prefs, keymap: crate::keys::Keymap) {
    use crate::settings::setting_keys as K;
    let Some(ctx) = ctx() else { return };
    let c = ctx.clone();
    ctx.rt.spawn_blocking(move || {
        let Some(s) = open_store(&c) else { return };
        let _ = s.set_kv(crate::account::keys::AI_SUMMARIES, if prefs.privacy.ai_summaries { "true" } else { "false" });
        let _ = s.set_kv(crate::account::keys::BACKGROUND_SYNC, if prefs.privacy.background_sync { "true" } else { "false" });
        let write = |k: &str, v: serde_json::Value| {
            let _ = crate::vault::set_setting(&s, k, &v);
        };
        if let Ok(v) = serde_json::to_value(&prefs.appearance) {
            write(K::APPEARANCE, v);
        }
        if let Ok(v) = serde_json::to_value(&prefs.privacy) {
            write(K::PRIVACY, v);
        }
        if let Ok(v) = serde_json::to_value(&prefs.routing_rules) {
            write(K::ROUTING_RULES, v);
        }
        if let Ok(v) = serde_json::to_value(&prefs.default_identity) {
            write(K::DEFAULT_IDENTITY, v);
        }
        write(K::WARN_MISMATCH, serde_json::json!(prefs.warn_identity_mismatch));
        if let Ok(v) = serde_json::to_value(&prefs.signatures) {
            write(K::SIGNATURES, v);
        }
        write(K::SIG_OPTIONS, serde_json::json!({ "delimiter": prefs.sig_delimiter, "above_quote": prefs.sig_above_quote }));
        if let Ok(v) = serde_json::to_value(&prefs.account_prefs) {
            write(K::ACCOUNT_PREFS, v);
        }
        if let Ok(v) = serde_json::to_value(keymap.to_saved()) {
            write(K::KEYMAP, v);
        }
        // Mirror active signature bodies onto matching store identities for Compose.
        if let Ok(accounts) = s.accounts() {
            for a in accounts {
                if let Ok(ids) = s.identities(&a.id) {
                    for mut id in ids {
                        if let Some(sig) = prefs.signatures.iter().find(|sg| sg.account_email.eq_ignore_ascii_case(&id.email)) {
                            id.signature = Some(sig.body.clone());
                            let _ = s.upsert_identity(&id);
                        }
                    }
                }
            }
        }
        crate::sync::kick();
    });
}

fn format_signed_out_label(ts: i64) -> String {
    let months = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    if let Ok(dt) = time::OffsetDateTime::from_unix_timestamp(ts) {
        let m = months[(dt.month() as usize).saturating_sub(1).min(11)];
        return format!("Signed out {m} {}", dt.day());
    }
    "Signed out recently".into()
}

fn load_signed_out_local(store: &Store, now: i64) -> Vec<crate::settings::SignedOutDevice> {
    let cutoff = now - 30 * 86_400;
    store
        .kv_json::<Vec<crate::settings::SignedOutDevice>>(crate::account::keys::SIGNED_OUT_DEVICES)
        .ok()
        .flatten()
        .unwrap_or_default()
        .into_iter()
        .filter(|d| d.revoked_unix == 0 || d.revoked_unix >= cutoff)
        .collect()
}

/// Loads what a Settings section shows: accounts stats, identities, devices, rules, storage.
pub fn settings_opened(section: crate::settings::Section) {
    use crate::settings::Section as S;
    let Some(ctx) = ctx() else { return };
    match section {
        S::Accounts | S::AccountDetail | S::Identities | S::Signatures => {
            let c = ctx.clone();
            ctx.rt.spawn_blocking(move || {
                let Some(store) = open_store(&c) else { return };
                let accounts = store.accounts().unwrap_or_default();
                let mut stats = HashMap::new();
                let mut identities = HashMap::new();
                for a in &accounts {
                    if let Ok((messages, local_bytes, synced_at)) = store.account_stats(&a.id) {
                        stats.insert(a.id.clone(), crate::settings::AccountStats { messages, local_bytes, synced_at });
                    }
                    if let Ok(ids) = store.identities(&a.id) {
                        identities.insert(a.id.clone(), ids);
                    }
                }
                c.handle.update(move |s, _| {
                    if let Some(st) = &mut s.settings {
                        st.loaded.account_stats = stats;
                        st.loaded.identities = identities;
                    }
                });
            });
        }
        S::Privacy => {
            let c = ctx.clone();
            ctx.rt.spawn_blocking(move || {
                let Some(store) = open_store(&c) else { return };
                let storage = store.storage_stats(&c.data_dir);
                c.handle.update(move |s, _| {
                    if let Some(st) = &mut s.settings {
                        st.loaded.storage = storage;
                    }
                });
            });
        }
        S::Rules => crate::rules::refresh(true, false),
        S::Account => crate::rules::refresh(false, false),
        S::Devices => {
            let c = ctx.clone();
            ctx.rt.spawn(async move {
                let res = c.cloud.devices().await;
                let now = crate::compose::now();
                if let Ok(me) = c.cloud.me().await {
                    remember_me(&c, &me).await;
                    c.handle.update(move |s, _| s.apply_me_refresh(me, crate::account::RefreshTrigger::Focus, now));
                }
                let c2 = c.clone();
                let local_signed_out =
                    tokio::task::spawn_blocking(move || open_store(&c2).map(|s| load_signed_out_local(&s, now)).unwrap_or_default())
                        .await
                        .unwrap_or_default();
                c.handle.update(move |s, _| {
                    if let Some(st) = &mut s.settings {
                        match res {
                            Ok(all) => {
                                let mut active = Vec::new();
                                let mut revoked = local_signed_out;
                                for d in all {
                                    if let Some(ref ts) = d.revoked_at {
                                        if !revoked.iter().any(|x| x.id == d.id) {
                                            let unix = time::OffsetDateTime::parse(ts, &time::format_description::well_known::Rfc3339)
                                                .map(|t| t.unix_timestamp())
                                                .unwrap_or(now);
                                            if unix >= now - 30 * 86_400 {
                                                revoked.push(crate::settings::SignedOutDevice {
                                                    id: d.id,
                                                    name: d.name,
                                                    model: d.model,
                                                    os: d.os,
                                                    app_version: d.app_version,
                                                    signed_out_at: format_signed_out_label(unix),
                                                    revoked_unix: unix,
                                                });
                                            }
                                        }
                                    } else {
                                        active.push(d);
                                    }
                                }
                                st.loaded.devices = Some(active);
                                st.loaded.signed_out_devices = revoked;
                                st.loaded.devices_error = None;
                            }
                            Err(e) => {
                                st.loaded.signed_out_devices = local_signed_out;
                                st.loaded.devices_error = Some(format!("Couldn't load your devices: {e}"));
                            }
                        }
                    }
                });
            });
        }
        _ => {}
    }
}

/// Signs another device out of the account (its slot frees at once) and records it in the
/// 30-day signed-out history.
pub fn remove_device(device: pm_cloud::Device) {
    let Some(ctx) = ctx() else { return };
    let c = ctx.clone();
    ctx.rt.spawn(async move {
        let res = c.cloud.remove_device(&device.id).await;
        if res.is_ok() {
            let c2 = c.clone();
            let now = crate::compose::now();
            let entry = crate::settings::SignedOutDevice {
                id: device.id.clone(),
                name: device.name.clone(),
                model: device.model.clone(),
                os: device.os.clone(),
                app_version: device.app_version.clone(),
                signed_out_at: format_signed_out_label(now),
                revoked_unix: now,
            };
            let _ = tokio::task::spawn_blocking(move || {
                if let Some(s) = open_store(&c2) {
                    let mut list = load_signed_out_local(&s, now);
                    list.retain(|x| x.id != entry.id);
                    list.insert(0, entry);
                    let _ = s.set_kv_json(crate::account::keys::SIGNED_OUT_DEVICES, &list);
                }
            })
            .await;
        }
        c.handle.update(move |s, _| {
            s.notice = Some(match res {
                Ok(()) => ("Signed that device out · its slot is free".into(), false),
                Err(e) => (format!("Couldn't sign it out: {e}"), true),
            });
        });
        settings_opened(crate::settings::Section::Devices);
    });
}

/// Disconnects and completely removes a mailbox: stops its background sync/backfill tasks,
/// removes its password/token from Keychain, deletes local data and cached bodies, and kicks
/// Removes a connected mailbox: aborts sync tasks, optionally revokes Google OAuth access when
/// requested, removes Keychain credentials, deletes local store data and `acct.{id}.*` kv, and
/// kicks vault sync so other Macs learn of the removal.
pub fn remove_account(id: AccountId, revoke_google: bool) {
    let Some(ctx) = ctx() else { return };
    if let Ok(mut map) = ctx.account_tasks.lock()
        && let Some(handles) = map.remove(&id)
    {
        for h in handles {
            h.abort();
        }
    }
    let c = ctx.clone();
    ctx.rt.spawn(async move {
        let c_read = c.clone();
        let id_read = id.clone();
        let (acct, google_refresh) = tokio::task::spawn_blocking(move || {
            let Some(store) = open_store(&c_read) else { return (None, None) };
            let acct = store.account(&id_read).ok();
            let refresh = if revoke_google
                && let Some(a) = &acct
                && a.provider == ProviderKind::Gmail
            {
                c_read
                    .secrets
                    .get(&a.credential_service(), &a.email, Scope::Device)
                    .ok()
                    .flatten()
                    .and_then(|raw| String::from_utf8(raw.to_vec()).ok())
                    .map(pm_sync::oauth_loopback::Zeroizing::new)
            } else {
                None
            };
            (acct, refresh)
        })
        .await
        .unwrap_or((None, None));

        let revoke_outcome = if let Some(rt) = google_refresh {
            match reqwest::Client::builder().timeout(Duration::from_secs(10)).build() {
                Ok(http) => Some(pm_sync::gmail::oauth::revoke(&http, &pm_sync::gmail::oauth::revoke_url(), rt.as_str()).await.is_ok()),
                Err(_) => Some(false),
            }
        } else {
            None
        };

        let email = acct.as_ref().map(|a| a.email.clone()).unwrap_or_default();
        let c_del = c.clone();
        let deleted = tokio::task::spawn_blocking(move || {
            let store = open_store(&c_del)?;
            // Remove all possible Keychain credential entries for this mailbox.
            if let Some(a) = &acct {
                let service = a.credential_service();
                let _ = c_del.secrets.delete(&service, &a.email, Scope::Device);
                if let Some(imap) = &a.imap
                    && imap.username != a.email
                {
                    let _ = c_del.secrets.delete(&service, &imap.username, Scope::Device);
                }
            }
            let res = store.delete_account(&id);
            let _ = store.delete_kv(&format!("rules.sieve.{id}"));
            let _ = store.delete_kv_prefix(&format!("acct.{id}."));
            Some(res)
        })
        .await
        .ok()
        .flatten();

        let Some(deleted) = deleted else { return };
        match deleted {
            Ok(()) => {
                crate::sync::kick();
                let notice = match revoke_outcome {
                    Some(true) => format!("Removed {email} and revoked Google access"),
                    Some(false) => {
                        format!(
                            "Removed {email} (couldn't reach Google to revoke access; remove Penmail at myaccount.google.com/permissions)"
                        )
                    }
                    None => format!("Removed {email}"),
                };
                c.handle.update(move |s, _| {
                    s.reload_from_store();
                    s.notice = Some((notice, false));
                });
                settings_opened(crate::settings::Section::Accounts);
            }
            Err(e) => {
                c.handle.update(move |s, _| {
                    s.reload_from_store();
                    s.notice = Some((format!("Couldn't remove {email}: {e}"), true));
                });
            }
        }
    });
}

/// Persists account display order to SQLite and kicks vault sync.
pub fn reorder_accounts(ids: Vec<AccountId>) {
    let Some(ctx) = ctx() else { return };
    let c = ctx.clone();
    ctx.rt.spawn_blocking(move || {
        if let Some(mut s) = open_store(&c)
            && s.reorder_accounts(&ids).is_ok()
        {
            crate::sync::kick();
        }
    });
}

/// Saves edits to a connected account (display name, hue colour, aliases) and kicks vault sync.
pub fn update_account(account: Account) {
    let Some(ctx) = ctx() else { return };
    let c = ctx.clone();
    ctx.rt.spawn_blocking(move || {
        if let Some(s) = open_store(&c)
            && s.upsert_account(&account).is_ok()
        {
            crate::sync::kick();
            c.handle.update(|s, _| s.reload_from_store());
        }
    });
}

/// Adds or updates a sending identity/alias in SQLite and kicks vault sync.
pub fn upsert_identity(identity: pm_core::Identity) {
    let Some(ctx) = ctx() else { return };
    let c = ctx.clone();
    ctx.rt.spawn_blocking(move || {
        if let Some(s) = open_store(&c)
            && s.upsert_identity(&identity).is_ok()
        {
            crate::sync::kick();
            settings_opened(crate::settings::Section::AccountDetail);
        }
    });
}

/// Removes a sending alias from SQLite and kicks vault sync.
pub fn delete_identity(account: AccountId, email: String) {
    let Some(ctx) = ctx() else { return };
    let c = ctx.clone();
    ctx.rt.spawn_blocking(move || {
        if let Some(s) = open_store(&c)
            && s.delete_identity(&account, &email).is_ok()
        {
            crate::sync::kick();
            settings_opened(crate::settings::Section::AccountDetail);
        }
    });
}

/// Triggers a one-shot user-initiated sync for one account (Settings -> Account detail "Sync now").
pub fn sync_account_now(id: AccountId) {
    let Some(ctx) = ctx() else { return };
    let c = ctx.clone();
    ctx.rt.spawn(async move {
        let c2 = c.clone();
        let id2 = id.clone();
        let acct = tokio::task::spawn_blocking(move || open_store(&c2).and_then(|s| s.account(&id2).ok())).await.ok().flatten();
        if let Some(account) = acct {
            if let Err(e) = sync_once(&c, &account, state::SyncReason::User).await {
                let acct = account.clone();
                c.handle.update(move |s, _| s.record_sync_error(&acct, &e));
            } else {
                settings_opened(crate::settings::Section::Accounts);
            }
        } else {
            c.handle.update(move |s, _| s.finish_sync(&id, state::SyncReason::User));
        }
    });
}

/// Triggers a one-shot user-initiated sync across every connected mailbox (Settings -> Accounts "Sync all").
#[allow(dead_code)]
pub fn sync_all_accounts() {
    let Some(ctx) = ctx() else { return };
    let c = ctx.clone();
    ctx.rt.spawn(async move {
        let c2 = c.clone();
        let accounts = tokio::task::spawn_blocking(move || open_store(&c2).and_then(|s| s.accounts().ok()).unwrap_or_default())
            .await
            .unwrap_or_default();
        for account in accounts {
            let c3 = c.clone();
            c.rt.spawn(async move {
                if let Err(e) = sync_once(&c3, &account, state::SyncReason::User).await {
                    let acct = account.clone();
                    c3.handle.update(move |s, _| s.record_sync_error(&acct, &e));
                } else {
                    settings_opened(crate::settings::Section::Accounts);
                }
            });
        }
    });
}

/// Compacts the local SQLite database (`WAL checkpoint + VACUUM`) and refreshes storage stats.
pub fn compact_storage() {
    let Some(ctx) = ctx() else { return };
    let c = ctx.clone();
    ctx.handle.update(|s, _| {
        if let Some(st) = &mut s.settings {
            st.loaded.storage_compacting = true;
        }
    });
    ctx.rt.spawn_blocking(move || {
        let Some(store) = open_store(&c) else { return };
        let before = store.storage_stats(&c.data_dir).total_bytes();
        let res = store.compact();
        let after_stats = store.storage_stats(&c.data_dir);
        let saved = before.saturating_sub(after_stats.total_bytes());
        c.handle.update(move |s, _| {
            if let Some(st) = &mut s.settings {
                st.loaded.storage = after_stats;
                st.loaded.storage_compacting = false;
            }
            s.notice = Some(match res {
                Ok(()) if saved > 0 => (format!("Compacted local store · freed {}", crate::settings::format_bytes(saved)), false),
                Ok(()) => ("Local store is already compact".into(), false),
                Err(e) => (format!("Couldn't compact store: {e}"), true),
            });
        });
    });
}

/// Opens the local data directory in Finder (Settings -> Privacy & advanced).
pub fn open_data_folder() {
    let dir = ctx().map(|c| c.data_dir.clone()).unwrap_or_else(|| data_dir(Flavor::current()));
    let _ = std::fs::create_dir_all(&dir);
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(&dir).spawn();
    }
}

/// Permanently deletes the Pentelic account (`DELETE /v1/me`) and clears local session/vault
/// metadata. Mail on providers is untouched.
pub fn delete_account() {
    let Some(ctx) = ctx() else { return };
    let c = ctx.clone();
    ctx.rt.spawn(async move {
        match c.cloud.delete_account().await {
            Ok(()) => {
                crate::sync::forget(&c);
                let c2 = c.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    open_store(&c2).map(|s| {
                        let _ = s.delete_kv(crate::account::keys::ME);
                        let _ = s.delete_kv(crate::account::keys::LAST_PING_DAY);
                        let _ = s.delete_kv(crate::vault::keys::LOCAL);
                    })
                })
                .await;
                c.handle.update(|s, _| {
                    s.me = None;
                    s.offline = None;
                    s.settings = None;
                    s.vault = crate::encryption::Vault::Unknown;
                    s.approval = None;
                    s.phase = Phase::Welcome;
                    s.notice = Some(("Pentelic account deleted".into(), false));
                });
            }
            Err(e) => {
                c.handle.update(move |s, _| {
                    s.notice = Some((format!("Couldn't delete account: {e}"), true));
                });
            }
        }
    });
}

/// Saves a device-only preference (`pref.*`; never synced).
pub fn set_pref(key: &'static str, value: &'static str) {
    set_pref_owned(key, value.to_owned());
}

/// Saves a dynamic device-only preference string (`pref.*`; never synced).
pub fn set_pref_owned(key: &'static str, value: String) {
    let Some(ctx) = ctx() else { return };
    let c = ctx.clone();
    ctx.rt.spawn_blocking(move || {
        if let Some(s) = open_store(&c) {
            let _ = s.set_kv(key, &value);
        }
    });
}

/// Saves device-only per-thread AI summary collapse/read choices (`pref.ai_summary_prefs`, never synced).
pub fn save_ai_summary_prefs(prefs: std::collections::HashMap<String, crate::ai::SummaryThreadPref>) {
    let Some(ctx) = ctx() else { return };
    let c = ctx.clone();
    ctx.rt.spawn_blocking(move || {
        if let Some(s) = open_store(&c) {
            let _ = s.set_kv_json(crate::account::keys::AI_SUMMARY_PREFS, &prefs);
        }
    });
}

/// Triggers an immediate user-initiated sync pass for all stored accounts.
#[allow(dead_code)]
pub fn sync_all() {
    let Some(ctx) = ctx() else { return };
    let c = ctx.clone();
    ctx.rt.spawn(async move {
        let c2 = c.clone();
        let accounts = tokio::task::spawn_blocking(move || open_store(&c2).and_then(|s| s.accounts().ok()).unwrap_or_default())
            .await
            .unwrap_or_default();
        for a in accounts {
            spawn_sync_once(&c, a, state::SyncReason::User);
        }
    });
}

/// Triggers an immediate user-initiated sync pass for one account by id.
pub fn sync_account_id(id: AccountId) {
    let Some(ctx) = ctx() else { return };
    let c = ctx.clone();
    ctx.rt.spawn(async move {
        let c2 = c.clone();
        let id2 = id.clone();
        let acct = tokio::task::spawn_blocking(move || {
            open_store(&c2).and_then(|s| s.accounts().ok()).and_then(|list| list.into_iter().find(|a| a.id == id2))
        })
        .await
        .ok()
        .flatten();
        if let Some(a) = acct {
            spawn_sync_once(&c, a, state::SyncReason::User);
        } else {
            c.handle.update(move |s, _| s.finish_sync(&id, state::SyncReason::User));
        }
    });
}

/// Applies an app-wide native light/dark appearance override (menus, panels, windows).
pub fn set_color_scheme(scheme: rune::ColorScheme) {
    if let Some(ctx) = ctx() {
        ctx.handle.set_color_scheme(scheme);
    }
}

/// Saves a follow-up reminder and nudges the wake clock.
pub fn save_follow_up(f: pm_store::FollowUp) {
    let Some(ctx) = ctx() else { return };
    let c = ctx.clone();
    ctx.rt.spawn_blocking(move || {
        if let Some(s) = open_store(&c) {
            let _ = s.put_follow_up(&f);
        }
        c.snoozes.notify_one();
    });
}

/// Removes a follow-up reminder.
pub fn delete_follow_up(id: String) {
    let Some(ctx) = ctx() else { return };
    let c = ctx.clone();
    ctx.rt.spawn_blocking(move || {
        if let Some(s) = open_store(&c) {
            let _ = s.delete_follow_up(&id);
        }
    });
}

/// Reschedules a follow-up reminder.
pub fn reschedule_follow_up(id: String, remind_at: i64) {
    let Some(ctx) = ctx() else { return };
    let c = ctx.clone();
    ctx.rt.spawn_blocking(move || {
        if let Some(s) = open_store(&c) {
            let _ = s.reschedule_follow_up(&id, remind_at);
        }
        c.snoozes.notify_one();
    });
}

/// Persists custom sidebar folder order for one account.
pub fn save_folder_order(account: AccountId, order: Vec<pm_core::MailboxId>) {
    let Some(ctx) = ctx() else { return };
    let c = ctx.clone();
    ctx.rt.spawn_blocking(move || {
        if let Some(s) = open_store(&c) {
            let _ = s.set_folder_order(&account, &order);
        }
    });
}

/// Persists the undo-send delay preference (`Off`/`5`/`10`/`20`/`30` s).
pub fn set_undo_send_secs(secs: u16) {
    let Some(ctx) = ctx() else { return };
    let c = ctx.clone();
    let val = secs.to_string();
    ctx.rt.spawn_blocking(move || {
        if let Some(s) = open_store(&c) {
            let _ = s.set_kv(crate::account::keys::UNDO_SEND_SECS, &val);
        }
    });
}

/// Saves a compose template locally and marks the encrypted vault dirty so other Macs receive it.
pub fn save_template(tpl: pm_core::Template) {
    let Some(ctx) = ctx() else { return };
    let c = ctx.clone();
    ctx.rt.spawn_blocking(move || {
        if let Some(s) = open_store(&c) {
            let _ = s.put_template(&tpl);
            crate::sync::kick();
        }
    });
}

/// Deletes a compose template locally and marks the encrypted vault dirty.
pub fn delete_template(id: String) {
    let Some(ctx) = ctx() else { return };
    let c = ctx.clone();
    ctx.rt.spawn_blocking(move || {
        if let Some(s) = open_store(&c) {
            let _ = s.delete_template(&id);
            crate::sync::kick();
        }
    });
}

/// Runs on-device Apple FoundationModels thread summarization off the UI thread.
pub fn summarize_thread(id: pm_core::MessageId, input: pm_ai::ThreadInput) {
    let Some(ctx) = ctx() else { return };
    let c = ctx.clone();
    ctx.rt.spawn_blocking(move || {
        let res = pm_ai::default_provider().summarize_thread(&input);
        c.handle.update(move |s, _| s.ai_summary_finished(id, res));
    });
}

/// Runs on-device Apple FoundationModels morning briefing generation off the UI thread.
pub fn generate_briefing(input: pm_ai::BriefingInput) {
    let Some(ctx) = ctx() else { return };
    let c = ctx.clone();
    ctx.rt.spawn_blocking(move || {
        let res = pm_ai::default_provider().morning_briefing(&input);
        c.handle.update(move |s, _| s.ai_briefing_finished(res));
    });
}

pub fn sign_out() {
    let Some(ctx) = ctx() else { return };
    let c = ctx.clone();
    ctx.rt.spawn(async move {
        let _ = c.cloud.sign_out().await;
        crate::sync::forget(&c);
        // The cached plan and this account's sync state belong to the account that just left.
        let c2 = c.clone();
        let _ = tokio::task::spawn_blocking(move || {
            open_store(&c2).map(|s| {
                let _ = s.delete_kv(crate::account::keys::ME);
                let _ = s.delete_kv(crate::account::keys::LAST_PING_DAY);
                let _ = s.delete_kv(crate::vault::keys::LOCAL);
            })
        })
        .await;
        c.handle.update(|s, _| {
            s.me = None;
            s.offline = None;
            s.plan_refresh = Default::default();
            s.vault = crate::encryption::Vault::Unknown;
            s.approval = None;
            s.phase = Phase::Welcome;
        });
    });
}

/// This Mac, as the cloud's device list shows it.
pub fn device_info() -> DeviceInfo {
    DeviceInfo {
        name: state::device_name(),
        model: sysctl("hw.model").unwrap_or_else(|| "Mac".into()),
        os: format!("macOS {}", sw_vers().unwrap_or_default()),
        app_version: env!("PENMAIL_VERSION").into(),
    }
}

fn sysctl(name: &str) -> Option<String> {
    let out = std::process::Command::new("/usr/sbin/sysctl").args(["-n", name]).output().ok()?;
    Some(String::from_utf8_lossy(&out.stdout).trim().to_owned()).filter(|s| !s.is_empty())
}

fn sw_vers() -> Option<String> {
    let out = std::process::Command::new("/usr/bin/sw_vers").arg("-productVersion").output().ok()?;
    Some(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

/// The add-account form, as submitted.
#[derive(Clone, Debug)]
pub struct NewImap {
    pub email: String,
    pub name: Option<String>,
    pub settings: ImapSettings,
    pub password: String,
    pub choice: Option<crate::state::ProviderChoice>,
}

fn persist_provider_choice(store: &Store, account: &Account, choice: crate::state::ProviderChoice) {
    use std::collections::BTreeMap;
    let mut map: BTreeMap<String, crate::settings::AccountPrefs> =
        crate::vault::setting(store, crate::settings::setting_keys::ACCOUNT_PREFS)
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
    map.entry(crate::rules::mailbox_key(account)).or_default().provider_choice = Some(choice);
    if let Ok(v) = serde_json::to_value(&map) {
        let _ = crate::vault::set_setting(store, crate::settings::setting_keys::ACCOUNT_PREFS, &v);
    }
}

/// Runs IMAP/SMTP autodiscovery for `email`, streaming steps into `s.add.discover`.
pub fn discover_imap(email: String, seq: u64) {
    let Some(ctx) = ctx() else { return };
    let c = ctx.clone();
    ctx.rt.spawn(async move {
        let mut stream = pm_sync::discover::discover(email.clone());
        while let Some(ev) = stream.next().await {
            let c2 = c.clone();
            match ev {
                pm_sync::discover::DiscoverEvent::MxHint { provider, hint } => {
                    c2.handle.update(move |s, tx| {
                        if s.add.discover.seq == seq {
                            s.add.discover.provider_name = provider;
                            s.add.discover.mx_hint = Some(hint);
                            tx.animated();
                        }
                    });
                }
                pm_sync::discover::DiscoverEvent::Step { index, step } => {
                    c2.handle.update(move |s, tx| {
                        if s.add.discover.seq == seq {
                            if index < s.add.discover.steps.len() {
                                s.add.discover.steps[index] = step;
                            } else {
                                s.add.discover.steps.push(step);
                            }
                            tx.animated();
                        }
                    });
                }
                pm_sync::discover::DiscoverEvent::Done(outcome) => {
                    let email = email.clone();
                    c2.handle.update(move |s, tx| {
                        if s.add.discover.seq == seq {
                            s.add.discover.running = false;
                            s.add.discover.tls_verified = outcome.tls_verified;
                            s.add.discover.elapsed_ms = Some(outcome.elapsed_ms);
                            if let Some(p) = outcome.provider_name {
                                s.add.discover.provider_name = Some(p);
                            }
                            if let Some(h) = outcome.mx_hint {
                                s.add.discover.mx_hint = Some(h);
                            }
                            if !s.add.discover.manual_override
                                && let Some(st) = outcome.settings
                            {
                                s.add.imap_host = rune::TextEdit::new(st.imap.host);
                                s.add.imap_port = rune::TextEdit::new(st.imap.port.to_string());
                                s.add.imap_security = Some(st.imap.security);
                                s.add.smtp_host = rune::TextEdit::new(st.smtp.host);
                                s.add.smtp_port = rune::TextEdit::new(st.smtp.port.to_string());
                                s.add.smtp_security = Some(st.smtp.security);
                                if st.username != email.trim() {
                                    s.add.username = rune::TextEdit::new(st.username);
                                }
                            }
                            tx.animated();
                        }
                    });
                }
            }
        }
    });
}

/// Runs a live credentialed IMAP + SMTP test, streaming steps into `s.add.discover`.
pub fn test_imap_connection(settings: ImapSettings, password: String, seq: u64) {
    let Some(ctx) = ctx() else { return };
    let c = ctx.clone();
    ctx.rt.spawn(async move {
        let mut stream = pm_sync::discover::test(settings, password);
        while let Some(ev) = stream.next().await {
            let c2 = c.clone();
            match ev {
                pm_sync::discover::TestEvent::Step { index, step } => {
                    c2.handle.update(move |s, tx| {
                        if s.add.discover.seq == seq {
                            if index < s.add.discover.steps.len() {
                                s.add.discover.steps[index] = step;
                            } else {
                                s.add.discover.steps.push(step);
                            }
                            tx.animated();
                        }
                    });
                }
                pm_sync::discover::TestEvent::Done(outcome) => {
                    c2.handle.update(move |s, tx| {
                        if s.add.discover.seq == seq {
                            s.add.discover.running = false;
                            s.add.discover.test_ok = outcome.ok;
                            s.add.discover.tls_verified |= outcome.ok;
                            s.add.discover.elapsed_ms = Some(outcome.elapsed_ms);
                            s.add.error = outcome.error;
                            tx.animated();
                        }
                    });
                }
            }
        }
    });
}

/// Fetches Resend domains, per-record DNS status, and recent receiving addresses for an API key.
pub fn fetch_resend_domains(key: String, seq: u64, prefill_addresses: Vec<String>, base_hue: u8) {
    let Some(ctx) = ctx() else { return };
    let c = ctx.clone();
    ctx.rt.spawn(async move {
        let provider = pm_sync::resend::ResendProvider::new(AccountId::new("probe"), key, vec![], reqwest::Client::new());
        let list = match provider.list_domains().await {
            Ok(d) => d,
            Err(e) => {
                let msg = e.to_string();
                c.handle.update(move |s, _| {
                    if s.add.resend.seq == seq {
                        s.add.resend.loading = false;
                        s.add.resend.verified = false;
                        s.add.resend.error = Some(msg);
                    }
                });
                return;
            }
        };
        let mut detailed = Vec::with_capacity(list.len());
        for d in list.into_iter().take(16) {
            match provider.get_domain(&d.id).await {
                Ok(full) => detailed.push(full),
                Err(_) => detailed.push(d),
            }
        }
        let received = provider.receiving_addresses().await.unwrap_or_default();
        let has_sending = detailed.iter().any(|d| d.capabilities.sending_enabled());
        let has_receiving = detailed.iter().any(|d| d.capabilities.receiving_enabled());
        let perm_hint = match (has_sending, has_receiving) {
            (true, true) => "Key verified · Sending & Inbound permissions active",
            (true, false) => "Key verified · Sending permissions active",
            (false, true) => "Key verified · Inbound permissions active",
            (false, false) => "Key verified · Resend API connected",
        }
        .to_owned();

        let mut hue = base_hue;
        let cards: Vec<state::ResendDomainCard> = detailed
            .into_iter()
            .map(|domain| {
                let mut addresses = Vec::new();
                if domain.is_verified() {
                    let suffix = format!("@{}", domain.name.to_ascii_lowercase());
                    let mut seen = Vec::<String>::new();
                    for addr in prefill_addresses.iter().chain(&received) {
                        let lower = addr.trim().to_ascii_lowercase();
                        if lower.ends_with(&suffix) && !seen.contains(&lower) {
                            seen.push(lower.clone());
                            let role = if lower.starts_with("alerts@") { "Deploys & system alerts" } else { "Inbound & replies" };
                            addresses.push(state::ResendAddress { email: lower, note: role.into(), hue: hue % 8, enabled: true });
                            hue = hue.wrapping_add(1);
                        }
                    }
                    if addresses.is_empty() {
                        addresses.push(state::ResendAddress {
                            email: format!("hello@{}", domain.name),
                            note: "Inbound & replies".into(),
                            hue: hue % 8,
                            enabled: true,
                        });
                        hue = hue.wrapping_add(1);
                    }
                }
                state::ResendDomainCard { domain, addresses, checking_dns: false, show_records: false, dns_error: None }
            })
            .collect();

        c.handle.update(move |s, tx| {
            if s.add.resend.seq == seq {
                s.add.resend.loading = false;
                s.add.resend.verified = true;
                s.add.resend.error = None;
                s.add.resend.permissions_hint = Some(perm_hint);
                s.add.resend.synced_label = Some("synced just now".into());
                s.add.resend.domains = cards;
                tx.animated();
            }
        });
    });
}

/// Calls `POST /domains/{id}/verify` then re-fetches `GET /domains/{id}` for fresh DNS records.
pub fn verify_resend_domain(key: String, domain_id: String, seq: u64) {
    let Some(ctx) = ctx() else { return };
    let c = ctx.clone();
    ctx.rt.spawn(async move {
        let provider = pm_sync::resend::ResendProvider::new(AccountId::new("probe"), key, vec![], reqwest::Client::new());
        let res = provider.verify_domain(&domain_id).await.map_err(|e| e.to_string());
        c.handle.update(move |s, tx| {
            if s.add.resend.seq != seq {
                return;
            }
            if let Some(card) = s.add.resend.domains.iter_mut().find(|d| d.domain.id == domain_id) {
                card.checking_dns = false;
                match res {
                    Ok(updated) => {
                        let newly_verified = updated.is_verified() && card.addresses.is_empty();
                        let name = updated.name.clone();
                        card.domain = updated;
                        card.show_records = !card.domain.is_verified();
                        card.dns_error = None;
                        if newly_verified {
                            card.addresses.push(state::ResendAddress {
                                email: format!("hello@{name}"),
                                note: "Inbound & replies".into(),
                                hue: (s.accounts.len() as u8 + 4) % 8,
                                enabled: true,
                            });
                        }
                        s.add.resend.synced_label = Some("checked just now".into());
                    }
                    Err(err) => {
                        card.dns_error = Some(err);
                    }
                }
                tx.animated();
            }
        });
    });
}

/// Checks the server and password, then saves the account (password to the Keychain) and
/// starts syncing it.
pub fn add_imap_account(new: NewImap) {
    let Some(ctx) = ctx() else { return };
    let c = ctx.clone();
    ctx.rt.spawn(async move {
        let existing = c.existing(ProviderKind::Imap, &new.email).await;
        let id = existing
            .as_ref()
            .map(|a| a.id.clone())
            .unwrap_or_else(|| AccountId::new(pm_crypto::random_token(9).unwrap_or_else(|_| new.email.clone())));
        let provider = pm_sync::imap::ImapProvider::new(id.clone(), new.settings.clone(), new.password.clone());
        if let Err(e) = pm_sync::Provider::verify(&provider).await {
            let msg = e.to_string();
            c.handle.update(move |s, _| s.add.fail(msg));
            return;
        }
        // Plan limits are the server's call. A mailbox from another Mac's setup already counts.
        if existing.is_none()
            && let Err(msg) = c.mailbox_allowed(&new.email).await
        {
            c.handle.update(move |s, _| s.add.fail(msg));
            return;
        }
        let c2 = c.clone();
        let saved = tokio::task::spawn_blocking(move || -> Result<Account, String> {
            let store = open_store(&c2).ok_or("couldn't open the local store")?;
            let account = Account {
                id: id.clone(),
                provider: ProviderKind::Imap,
                email: new.email.clone(),
                display_name: new.name.clone().or_else(|| existing.as_ref().and_then(|a| a.display_name.clone())),
                color: match &existing {
                    Some(a) => a.color,
                    None => store.next_account_color().map_err(|e| e.to_string())?,
                },
                imap: Some(new.settings.clone()),
                aliases: vec![],
            };
            c2.secrets
                .set(&account.credential_service(), &new.settings.username, new.password.as_bytes(), Scope::Device)
                .map_err(|e| e.to_string())?;
            store.upsert_account(&account).map_err(|e| e.to_string())?;
            store
                .upsert_identity(&pm_core::Identity {
                    id: 0,
                    account: account.id.clone(),
                    email: account.email.clone(),
                    name: new.name.clone(),
                    signature: None,
                    is_default: true,
                })
                .map_err(|e| e.to_string())?;
            if let Some(choice) = new.choice {
                persist_provider_choice(&store, &account, choice);
            }
            Ok(account)
        })
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
        match saved {
            Ok(account) => {
                let id = account.id.clone();
                let key = crate::rules::mailbox_key(&account);
                let choice = new.choice;
                c.handle.update(move |s, tx| {
                    if let Some(ch) = choice {
                        s.prefs.account_prefs_mut(&key).provider_choice = Some(ch);
                    }
                    mailbox_added(s, tx, &id);
                });
                crate::sync::kick();
                spawn_account(&c, account, state::SyncReason::Initial);
            }
            Err(msg) => c.handle.update(move |s, _| s.add.fail(msg)),
        }
    });
}

/// The Resend form, as submitted.
#[derive(Clone, Debug)]
pub struct NewResend {
    pub email: String,
    pub aliases: Vec<String>,
    pub key: String,
}

/// Checks the Resend API key against the receiving API, then saves the account (key to the
/// Keychain) and starts syncing it.
pub fn add_resend_account(new: NewResend) {
    let Some(ctx) = ctx() else { return };
    let c = ctx.clone();
    ctx.rt.spawn(async move {
        let res: Result<Account, String> = async {
            let existing = c.existing(ProviderKind::Resend, &new.email).await;
            let id = match &existing {
                Some(a) => a.id.clone(),
                None => AccountId::new(pm_crypto::random_token(9).map_err(|e| e.to_string())?),
            };
            let mut addresses = vec![new.email.clone()];
            addresses.extend(new.aliases.iter().cloned());
            let probe = pm_sync::resend::ResendProvider::new(id.clone(), new.key.clone(), addresses, reqwest::Client::new());
            pm_sync::Provider::verify(&probe).await.map_err(|e| e.to_string())?;
            if existing.is_none() {
                c.mailbox_allowed(&new.email).await?;
            }
            let c2 = c.clone();
            tokio::task::spawn_blocking(move || -> Result<Account, String> {
                let store = open_store(&c2).ok_or("couldn't open the local store")?;
                let account = Account {
                    id,
                    provider: ProviderKind::Resend,
                    email: new.email.clone(),
                    display_name: existing.as_ref().and_then(|a| a.display_name.clone()),
                    color: match &existing {
                        Some(a) => a.color,
                        None => store.next_account_color().map_err(|e| e.to_string())?,
                    },
                    imap: None,
                    aliases: new.aliases.clone(),
                };
                c2.secrets
                    .set(&account.credential_service(), &account.email, new.key.as_bytes(), Scope::Device)
                    .map_err(|e| e.to_string())?;
                store.upsert_account(&account).map_err(|e| e.to_string())?;
                for (n, email) in std::iter::once(&account.email).chain(&account.aliases).enumerate() {
                    store
                        .upsert_identity(&pm_core::Identity {
                            id: 0,
                            account: account.id.clone(),
                            email: email.clone(),
                            name: None,
                            signature: None,
                            is_default: n == 0,
                        })
                        .map_err(|e| e.to_string())?;
                }
                persist_provider_choice(&store, &account, crate::state::ProviderChoice::Resend);
                Ok(account)
            })
            .await
            .map_err(|e| e.to_string())?
        }
        .await;
        match res {
            Ok(account) => {
                let id = account.id.clone();
                let key = crate::rules::mailbox_key(&account);
                c.handle.update(move |s, tx| {
                    s.prefs.account_prefs_mut(&key).provider_choice = Some(crate::state::ProviderChoice::Resend);
                    mailbox_added(s, tx, &id);
                });
                crate::sync::kick();
                spawn_account(&c, account, state::SyncReason::Initial);
            }
            Err(msg) => c.handle.update(move |s, _| s.add.fail(msg)),
        }
    });
}

/// Outcome of a cancellable browser OAuth sign-in or reconnect attempt (Microsoft or Google).
enum OAuthOutcome<T> {
    Done(T),
    /// Google omitted `refresh_token`: prompt the user to approve Penmail again (`consent=true`).
    ConsentNeeded(String),
    /// Google granular consent omitted `gmail.modify`: store nothing, let user retry (`consent=true`).
    MissingModifyScope(String),
    CancelledLocally,
    CancelledInBrowser,
    TimedOut,
    Failed(String),
}

#[derive(Clone, Copy)]
enum OAuthProvider {
    Microsoft,
    Google,
}

#[derive(Clone, Copy)]
enum OAuthSlotKind {
    AddMicrosoft,
    ReauthMicrosoft,
    AddGoogle,
    ReauthGoogle,
}

impl Ctx {
    fn oauth_slot(&self, kind: OAuthSlotKind) -> &OAuthSlot {
        match kind {
            OAuthSlotKind::AddMicrosoft => &self.add_microsoft_oauth,
            OAuthSlotKind::ReauthMicrosoft => &self.reauth_microsoft_oauth,
            OAuthSlotKind::AddGoogle => &self.add_google_oauth,
            OAuthSlotKind::ReauthGoogle => &self.reauth_google_oauth,
        }
    }
}

enum OAuthMode {
    Add { login_hint: Option<String> },
    Reauth { account: Account },
}

enum OAuthAttempt {
    Microsoft(pm_sync::graph::oauth::Attempt),
    Google { client: pm_sync::gmail::oauth::GoogleClient, attempt: pm_sync::gmail::oauth::Attempt },
}

impl OAuthAttempt {
    fn url(&self) -> &str {
        match self {
            Self::Microsoft(a) => &a.url,
            Self::Google { attempt, .. } => &attempt.url,
        }
    }

    fn accept_redirect(&self, query: &str) -> pm_sync::Result<pm_sync::oauth_loopback::RedirectOutcome> {
        match self {
            Self::Microsoft(a) => a.accept_redirect(query),
            Self::Google { attempt, .. } => attempt.accept_redirect(query),
        }
    }
}

struct ExchangedOAuth {
    access: pm_sync::oauth_loopback::Zeroizing<String>,
    refresh: pm_sync::oauth_loopback::Zeroizing<String>,
    id_token: Option<pm_sync::oauth_loopback::Zeroizing<String>>,
    /// For Google: whether `gmail.settings.basic` was granted (filters 24/7 vs device-only).
    gmail_settings_basic: bool,
}

struct IdentifiedOAuth {
    email: String,
    /// Display name for Microsoft only; always `None` for Gmail (GOOGLE_VERIFICATION.md §4 rule 1).
    display_name: Option<String>,
    /// Stable Google `sub` identifier (stored in device-only `kv`, never synced to vault).
    google_sub: Option<String>,
}

async fn oauth_begin_attempt(
    provider: OAuthProvider,
    hint: Option<&str>,
    consent: bool,
) -> Result<(pm_sync::oauth_loopback::Loopback, OAuthAttempt), String> {
    match provider {
        OAuthProvider::Microsoft => {
            let lb = pm_sync::graph::oauth::Loopback::bind().await.map_err(|e| e.to_string())?;
            let attempt = pm_sync::graph::oauth::Attempt::new(&lb.redirect_uri, hint).map_err(|e| e.to_string())?;
            Ok((lb, OAuthAttempt::Microsoft(attempt)))
        }
        OAuthProvider::Google => {
            let client =
                pm_sync::gmail::oauth::GoogleClient::built_in().ok_or_else(|| "Gmail isn't available in this build.".to_owned())?;
            let lb = pm_sync::gmail::oauth::bind_loopback().await.map_err(|e| e.to_string())?;
            let attempt = pm_sync::gmail::oauth::Attempt::new(&client, &lb.redirect_uri, hint, consent).map_err(|e| e.to_string())?;
            Ok((lb, OAuthAttempt::Google { client, attempt }))
        }
    }
}

async fn oauth_exchange(http: &reqwest::Client, attempt: &OAuthAttempt, code: &str) -> OAuthOutcome<ExchangedOAuth> {
    match attempt {
        OAuthAttempt::Microsoft(a) => {
            let tokens = match pm_sync::graph::oauth::exchange(http, &pm_sync::graph::oauth::token_url(), a, code).await {
                Ok(t) => t,
                Err(e) => return OAuthOutcome::Failed(e.to_string()),
            };
            let Some(refresh) = tokens.refresh else {
                return OAuthOutcome::Failed("Microsoft didn't return a refresh token".into());
            };
            OAuthOutcome::Done(ExchangedOAuth { access: tokens.access, refresh, id_token: None, gmail_settings_basic: false })
        }
        OAuthAttempt::Google { client, attempt } => {
            let tokens = match pm_sync::gmail::oauth::exchange(http, &pm_sync::gmail::oauth::token_url(), client, attempt, code).await {
                Ok(t) => t,
                Err(e) => return OAuthOutcome::Failed(e.to_string()),
            };
            if !tokens.has_modify() {
                return OAuthOutcome::MissingModifyScope("Penmail needs permission to read, organise and send your Gmail".into());
            }
            let gmail_settings_basic = tokens.has_settings_basic();
            let Some(refresh) = tokens.refresh else {
                return OAuthOutcome::ConsentNeeded("Google needs you to approve Penmail again".into());
            };
            OAuthOutcome::Done(ExchangedOAuth { access: tokens.access, refresh, id_token: tokens.id_token, gmail_settings_basic })
        }
    }
}

async fn oauth_identify(
    http: &reqwest::Client,
    provider: OAuthProvider,
    mode: &OAuthMode,
    exchanged: &ExchangedOAuth,
) -> Result<IdentifiedOAuth, String> {
    match (provider, mode) {
        (OAuthProvider::Microsoft, OAuthMode::Reauth { account }) => {
            Ok(IdentifiedOAuth { email: account.email.clone(), display_name: None, google_sub: None })
        }
        (OAuthProvider::Microsoft, OAuthMode::Add { .. }) => {
            let me_res = http
                .get(format!("{}/me?$select=displayName,mail,userPrincipalName", pm_sync::graph::GRAPH))
                .bearer_auth(exchanged.access.as_str())
                .send()
                .await
                .map_err(|e| e.without_url().to_string())?;
            let me: serde_json::Value = me_res.json().await.map_err(|e| e.without_url().to_string())?;
            let Some(email) = me["mail"].as_str().or(me["userPrincipalName"].as_str()).map(str::to_owned) else {
                return Err("Microsoft didn't say which mailbox this is".into());
            };
            let display_name = me["displayName"].as_str().map(str::to_owned);
            Ok(IdentifiedOAuth { email, display_name, google_sub: None })
        }
        (OAuthProvider::Google, _) => {
            let tokens = pm_sync::gmail::oauth::Tokens {
                access: exchanged.access.clone(),
                refresh: Some(exchanged.refresh.clone()),
                id_token: exchanged.id_token.clone(),
                expires_at: 0,
                granted: std::collections::BTreeSet::new(),
            };
            let ident =
                pm_sync::gmail::oauth::identify(http, &pm_sync::gmail::oauth::profile_url(), &tokens).await.map_err(|e| e.to_string())?;
            // Rule 1: never take Google's display name for the synced identity row.
            Ok(IdentifiedOAuth { email: ident.email, display_name: None, google_sub: Some(ident.sub) })
        }
    }
}

/// Shared browser PKCE OAuth runner for Microsoft and Google (both add-account and reconnect).
/// Provider hooks handle: attempt creation, token exchange, account identification, and persistence.
fn run_browser_oauth(provider: OAuthProvider, seq: u64, slot: OAuthSlotKind, mode: OAuthMode, consent: bool) {
    let Some(ctx) = ctx() else { return };
    ctx.oauth_slot(slot).cancel();
    let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel();
    let c = ctx.clone();
    let is_reauth = matches!(mode, OAuthMode::Reauth { .. });
    let jh = ctx.rt.spawn(async move {
        use pm_sync::oauth_loopback::{OAUTH_TIMEOUT, RedirectOutcome, WaitOutcome};

        let outcome: OAuthOutcome<Account> = async {
            let hint = match &mode {
                OAuthMode::Add { login_hint } => login_hint.as_deref(),
                OAuthMode::Reauth { account } => Some(account.email.as_str()),
            };
            let (lb, attempt) = match oauth_begin_attempt(provider, hint, consent).await {
                Ok(pair) => pair,
                Err(msg) => return OAuthOutcome::Failed(msg),
            };
            let url = attempt.url().to_owned();
            c.handle.update(move |s, tx| {
                let applied = if is_reauth { s.apply_reauth_oauth_url(seq, url.clone()) } else { s.add.apply_oauth_url(seq, url.clone()) };
                if applied {
                    crate::ui::parts::open(tx, &url);
                }
            });
            let query = match lb
                .wait_cancellable(OAUTH_TIMEOUT, async move {
                    let _ = cancel_rx.await;
                })
                .await
            {
                Ok(WaitOutcome::Redirect(q)) => q,
                Ok(WaitOutcome::Cancelled) => return OAuthOutcome::CancelledLocally,
                Err(pm_sync::Error::Timeout(_)) => return OAuthOutcome::TimedOut,
                Err(e) => return OAuthOutcome::Failed(e.to_string()),
            };
            if !c.oauth_slot(slot).is_current(seq) {
                return OAuthOutcome::CancelledLocally;
            }
            c.handle.update(move |s, _| {
                if is_reauth {
                    s.mark_reauth_oauth_received(seq);
                } else {
                    s.add.mark_oauth_received(seq);
                }
            });
            let code = match attempt.accept_redirect(&query) {
                Ok(RedirectOutcome::Code(code)) => code,
                Ok(RedirectOutcome::Cancelled(_)) => return OAuthOutcome::CancelledInBrowser,
                Err(e) => return OAuthOutcome::Failed(e.to_string()),
            };
            let http = reqwest::Client::new();
            let exchanged = match oauth_exchange(&http, &attempt, &code).await {
                OAuthOutcome::Done(t) => t,
                OAuthOutcome::ConsentNeeded(m) => return OAuthOutcome::ConsentNeeded(m),
                OAuthOutcome::MissingModifyScope(m) => return OAuthOutcome::MissingModifyScope(m),
                OAuthOutcome::CancelledLocally => return OAuthOutcome::CancelledLocally,
                OAuthOutcome::CancelledInBrowser => return OAuthOutcome::CancelledInBrowser,
                OAuthOutcome::TimedOut => return OAuthOutcome::TimedOut,
                OAuthOutcome::Failed(m) => return OAuthOutcome::Failed(m),
            };
            let identified = match oauth_identify(&http, provider, &mode, &exchanged).await {
                Ok(id) => id,
                Err(msg) => return OAuthOutcome::Failed(msg),
            };
            let provider_kind = match provider {
                OAuthProvider::Microsoft => ProviderKind::Graph,
                OAuthProvider::Google => ProviderKind::Gmail,
            };
            let provider_choice = match provider {
                OAuthProvider::Microsoft => crate::state::ProviderChoice::Microsoft,
                OAuthProvider::Google => crate::state::ProviderChoice::Gmail,
            };

            match mode {
                OAuthMode::Add { .. } => {
                    let existing = c.existing(provider_kind, &identified.email).await;
                    if existing.is_none()
                        && let Err(msg) = c.mailbox_allowed(&identified.email).await
                    {
                        return OAuthOutcome::Failed(msg);
                    }
                    if !c.oauth_slot(slot).is_current(seq) {
                        return OAuthOutcome::CancelledLocally;
                    }
                    let c2 = c.clone();
                    let refresh = exchanged.refresh;
                    let gmail_settings_basic = exchanged.gmail_settings_basic;
                    match tokio::task::spawn_blocking(move || -> Result<Account, String> {
                        let store = open_store(&c2).ok_or("couldn't open the local store")?;
                        if let (Some(ex), Some(sub)) = (&existing, &identified.google_sub) {
                            let stored_sub = store.kv(&pm_sync::gmail::oauth::sub_kv_key(&ex.id)).ok().flatten();
                            let ident = pm_sync::gmail::oauth::GoogleIdentity {
                                sub: sub.clone(),
                                email: identified.email.clone(),
                                email_verified: true,
                                history_id: String::new(),
                            };
                            pm_sync::gmail::oauth::verify_reconnect_account(stored_sub.as_deref(), &ex.email, &ident)?;
                        }
                        let account = Account {
                            id: match &existing {
                                Some(a) => a.id.clone(),
                                None => AccountId::new(pm_crypto::random_token(9).map_err(|e| e.to_string())?),
                            },
                            provider: provider_kind,
                            email: identified.email.clone(),
                            display_name: existing.as_ref().and_then(|a| a.display_name.clone()),
                            color: match &existing {
                                Some(a) => a.color,
                                None => store.next_account_color().map_err(|e| e.to_string())?,
                            },
                            imap: None,
                            aliases: vec![],
                        };
                        c2.secrets
                            .set(&account.credential_service(), &account.email, refresh.as_bytes(), Scope::Device)
                            .map_err(|e| e.to_string())?;
                        store.upsert_account(&account).map_err(|e| e.to_string())?;
                        // Preserve any user-typed identity name/signature; for Gmail never write a
                        // Google-supplied name into the synced default identity row (rule 1).
                        let prev_default = existing
                            .as_ref()
                            .and_then(|a| store.identities(&a.id).ok())
                            .and_then(|ids| ids.into_iter().find(|i| i.is_default));
                        let (id_name, id_sig) = match provider {
                            OAuthProvider::Microsoft => (
                                prev_default.as_ref().and_then(|i| i.name.clone()).or(identified.display_name),
                                prev_default.and_then(|i| i.signature),
                            ),
                            OAuthProvider::Google => {
                                (prev_default.as_ref().and_then(|i| i.name.clone()), prev_default.and_then(|i| i.signature))
                            }
                        };
                        store
                            .upsert_identity(&pm_core::Identity {
                                id: 0,
                                account: account.id.clone(),
                                email: account.email.clone(),
                                name: id_name,
                                signature: id_sig,
                                is_default: true,
                            })
                            .map_err(|e| e.to_string())?;
                        if let Some(sub) = &identified.google_sub {
                            let _ = store.set_kv(&pm_sync::gmail::oauth::sub_kv_key(&account.id), sub);
                            let _ = store.set_kv(
                                &pm_sync::gmail::oauth::rules_scope_kv_key(&account.id),
                                if gmail_settings_basic { "yes" } else { "no" },
                            );
                        }
                        persist_provider_choice(&store, &account, provider_choice);
                        Ok(account)
                    })
                    .await
                    {
                        Ok(Ok(account)) => OAuthOutcome::Done(account),
                        Ok(Err(msg)) => OAuthOutcome::Failed(msg),
                        Err(e) => OAuthOutcome::Failed(e.to_string()),
                    }
                }
                OAuthMode::Reauth { account } => {
                    if !c.oauth_slot(slot).is_current(seq) {
                        return OAuthOutcome::CancelledLocally;
                    }
                    let c2 = c.clone();
                    let refresh = exchanged.refresh;
                    let gmail_settings_basic = exchanged.gmail_settings_basic;
                    let now = crate::compose::now();
                    match tokio::task::spawn_blocking(move || -> Result<Account, String> {
                        let store = open_store(&c2).ok_or("couldn't open the local store")?;
                        if let Some(sub) = &identified.google_sub {
                            let stored_sub = store.kv(&pm_sync::gmail::oauth::sub_kv_key(&account.id)).ok().flatten();
                            let ident = pm_sync::gmail::oauth::GoogleIdentity {
                                sub: sub.clone(),
                                email: identified.email.clone(),
                                email_verified: true,
                                history_id: String::new(),
                            };
                            pm_sync::gmail::oauth::verify_reconnect_account(stored_sub.as_deref(), &account.email, &ident)?;
                        }
                        c2.secrets
                            .set(&account.credential_service(), &account.email, refresh.as_bytes(), Scope::Device)
                            .map_err(|e| e.to_string())?;
                        if let Some(sub) = &identified.google_sub {
                            let _ = store.set_kv(&pm_sync::gmail::oauth::sub_kv_key(&account.id), sub);
                            let _ = store.set_kv(
                                &pm_sync::gmail::oauth::rules_scope_kv_key(&account.id),
                                if gmail_settings_basic { "yes" } else { "no" },
                            );
                        }
                        let _ = store.requeue_account_drafts(&account.id, now);
                        Ok(account)
                    })
                    .await
                    {
                        Ok(Ok(account)) => OAuthOutcome::Done(account),
                        Ok(Err(msg)) => OAuthOutcome::Failed(msg),
                        Err(e) => OAuthOutcome::Failed(e.to_string()),
                    }
                }
            }
        }
        .await;

        let current = c.oauth_slot(slot).is_current(seq);
        c.oauth_slot(slot).clear_if(seq);
        if !current {
            return;
        }
        let provider_choice = match provider {
            OAuthProvider::Microsoft => crate::state::ProviderChoice::Microsoft,
            OAuthProvider::Google => crate::state::ProviderChoice::Gmail,
        };
        match outcome {
            OAuthOutcome::Done(account) => {
                let id = account.id.clone();
                if is_reauth {
                    c.handle.update(move |s, _| {
                        s.reauth_succeeded_for_seq(seq, &id);
                    });
                    c.outbox.notify_one();
                    spawn_account_after_auth(&c, account).await;
                    crate::rules::refresh(false, false);
                } else {
                    let key = crate::rules::mailbox_key(&account);
                    c.handle.update(move |s, tx| {
                        if !s.add.is_active_oauth(seq) {
                            return;
                        }
                        s.prefs.account_prefs_mut(&key).provider_choice = Some(provider_choice);
                        mailbox_added(s, tx, &id);
                    });
                    crate::sync::kick();
                    spawn_account(&c, account, state::SyncReason::Initial);
                }
            }
            OAuthOutcome::ConsentNeeded(msg) => {
                c.handle.update(move |s, _| {
                    if is_reauth {
                        s.reauth_consent_needed_for_seq(seq, msg, "Continue", false);
                    } else {
                        s.add.need_oauth_consent(seq, msg, "Continue", false);
                    }
                });
            }
            OAuthOutcome::MissingModifyScope(msg) => {
                c.handle.update(move |s, _| {
                    if is_reauth {
                        s.reauth_consent_needed_for_seq(seq, msg, "Try again", true);
                    } else {
                        s.add.need_oauth_consent(seq, msg, "Try again", true);
                    }
                });
            }
            OAuthOutcome::CancelledLocally => {}
            OAuthOutcome::CancelledInBrowser => {
                c.handle.update(move |s, _| {
                    if is_reauth {
                        s.finish_reauth_browser_cancelled(seq);
                    } else {
                        s.add.finish_oauth_browser_cancelled(seq);
                    }
                });
            }
            OAuthOutcome::TimedOut => {
                c.handle.update(move |s, _| {
                    if is_reauth {
                        s.finish_reauth_timeout(seq);
                    } else {
                        s.add.finish_oauth_timeout(seq);
                    }
                });
            }
            OAuthOutcome::Failed(msg) => {
                c.handle.update(move |s, _| {
                    if is_reauth {
                        s.reauth_failed_for_seq(seq, msg);
                    } else {
                        s.add.fail_oauth(seq, msg);
                    }
                });
            }
        }
    });
    ctx.oauth_slot(slot).replace(seq, Some(cancel_tx), jh.abort_handle());
}

/// Signs in to Microsoft in the browser (loopback redirect, PKCE), checks the mailbox, then saves
/// the account with its refresh token in the Keychain and starts syncing it. Cancels any prior
/// attempt and ignores results if `seq` is superseded or cancelled.
pub fn add_microsoft_account(seq: u64, login_hint: Option<String>) {
    run_browser_oauth(OAuthProvider::Microsoft, seq, OAuthSlotKind::AddMicrosoft, OAuthMode::Add { login_hint }, false);
}

/// Signs in to Google in the browser (loopback `127.0.0.1` redirect, PKCE), checks scopes,
/// verifies Gmail is enabled, stores `sub` and scope flags in device-only `kv`, and saves the
/// refresh token in Keychain.
pub fn add_google_account(seq: u64, login_hint: Option<String>, consent: bool) {
    run_browser_oauth(OAuthProvider::Google, seq, OAuthSlotKind::AddGoogle, OAuthMode::Add { login_hint }, consent);
}

impl Ctx {
    /// Asks the cloud whether one more mailbox fits the plan (the server decides). Offline, the
    /// cached limit decides for up to 30 days. Over the limit, the plan-limit sheet opens and the
    /// form says why.
    async fn mailbox_allowed(self: &Arc<Self>, adding: &str) -> Result<(), String> {
        if offline_dev() {
            return Ok(());
        }
        let used = self.handle_count().await;
        let limit = match self.cloud.check_mailbox_limit(used + 1).await {
            Ok(check) if check.allowed => return Ok(()),
            Ok(check) => check.limit.unwrap_or(used),
            Err(pm_cloud::Error::Network(_)) => {
                let now = crate::compose::now();
                match cached_me(self).await {
                    Some(c) if c.usable(now) => match c.me.plan_limits.mailboxes {
                        Some(l) if used + 1 > l => l,
                        _ => return Ok(()),
                    },
                    _ => return Err("Penmail couldn't reach Pentelic to check your plan. Try again when you're online.".into()),
                }
            }
            // The server answered something unexpected: don't block the person on our bug.
            Err(_) => return Ok(()),
        };
        let adding = adding.to_owned();
        self.handle.update(move |s, _| {
            s.limit = Some(crate::account::Limit::Mailboxes { used, limit, adding: Some(adding) });
        });
        Err(format!("Free includes {limit} mailboxes. Remove one, or move to Plus."))
    }

    /// The account already in the store for this provider and address: a mailbox that arrived
    /// with another Mac's setup, being reconnected on this one.
    async fn existing(self: &Arc<Self>, provider: ProviderKind, email: &str) -> Option<Account> {
        let (c, email) = (self.clone(), email.to_lowercase());
        tokio::task::spawn_blocking(move || {
            open_store(&c)?.accounts().ok()?.into_iter().find(|a| a.provider == provider && a.email.to_lowercase() == email)
        })
        .await
        .ok()
        .flatten()
    }

    async fn handle_count(self: &Arc<Self>) -> u32 {
        let c = self.clone();
        tokio::task::spawn_blocking(move || open_store(&c).and_then(|s| s.accounts().ok()).map(|a| a.len() as u32).unwrap_or(0))
            .await
            .unwrap_or(0)
    }
}

/// A mailbox was saved: close the form and show it (onboarding moves on to the accounts step).
fn mailbox_added(s: &mut AppState, tx: &mut rune::Tx, id: &AccountId) {
    s.add = state::AddAccount::default();
    s.sheet = None;
    s.reload_from_store();
    s.start_sync(id, state::SyncReason::Initial);
    // `prov-*`: the new mailbox's row plays the connected moment.
    s.fx.connected = Some((id.clone(), s.fx.seq + 1));
    s.fx.next();
    tx.animated();
    crate::onboarding::added(s, Some(id));
}

/// Whether `account_id` has already completed at least one sync pass on this Mac.
fn account_has_synced(store: &Store, account_id: &AccountId) -> bool {
    let Ok(boxes) = store.mailboxes(account_id) else {
        return false;
    };
    boxes.iter().any(|m| {
        store.sync_state(&m.id).ok().is_some_and(|st| st.uid_next.is_some())
            || store.sync_token(&m.id).ok().flatten().is_some()
            || store.coverage(&m.id).ok().is_some_and(|c| c.stored > 0 || c.complete)
    })
}

/// Resumes syncing after re-authentication or TLS pin trust: `User` if already synced before,
/// `Initial` if this mailbox has never completed its first pass yet.
async fn spawn_account_after_auth(c: &Arc<Ctx>, account: Account) {
    let c2 = c.clone();
    let id = account.id.clone();
    let synced = tokio::task::spawn_blocking(move || open_store(&c2).is_some_and(|s| account_has_synced(&s, &id))).await.unwrap_or(true);
    let reason = if synced { state::SyncReason::User } else { state::SyncReason::Initial };
    spawn_account(c, account, reason);
}

/// Whether this Mac has the mailbox's password or token (a mailbox from another Mac's setup
/// arrives without one).
pub fn has_credentials(c: &Ctx, a: &Account) -> bool {
    let user = match (&a.provider, &a.imap) {
        (ProviderKind::Imap, Some(im)) => im.username.clone(),
        _ => a.email.clone(),
    };
    c.secrets.get(&a.credential_service(), &user, Scope::Device).ok().flatten().is_some()
}

/// Syncs an account now (with `first_reason`), then keeps an IDLE or periodic poll loop running
/// quietly in the background (`SyncReason::Background`).
pub fn spawn_account(ctx: &Arc<Ctx>, account: Account, first_reason: state::SyncReason) {
    let acct_id = account.id.clone();
    let c = ctx.clone();
    let jh = ctx.rt.spawn(async move {
        let mut backoff = Duration::from_secs(5);
        let mut backfilled = false;
        let mut pass_reason = first_reason;
        loop {
            match sync_once(&c, &account, pass_reason).await {
                Ok(()) => {
                    let was_initial = pass_reason == state::SyncReason::Initial;
                    pass_reason = state::SyncReason::Background;
                    backoff = Duration::from_secs(5);
                    if !backfilled {
                        backfilled = true;
                        let (c2, a2) = (c.clone(), account.clone());
                        let bf_id = account.id.clone();
                        let bf_reason = if was_initial { state::SyncReason::Backfill } else { state::SyncReason::Background };
                        let bf = c.rt.spawn(async move { backfill(&c2, &a2, bf_reason).await });
                        if let Ok(mut map) = c.account_tasks.lock() {
                            map.entry(bf_id).or_default().push(bf.abort_handle());
                        }
                    }
                }
                Err(e) => {
                    if pass_reason == state::SyncReason::User {
                        pass_reason = state::SyncReason::Background;
                    }
                    // If this mailbox was removed while syncing, exit quietly.
                    let c2 = c.clone();
                    let check_id = account.id.clone();
                    let exists = tokio::task::spawn_blocking(move || open_store(&c2).is_some_and(|s| s.account(&check_id).is_ok()))
                        .await
                        .unwrap_or(false);
                    if !exists {
                        return;
                    }
                    let pause = matches!(e.classify(), pm_sync::ErrorKind::Auth { .. } | pm_sync::ErrorKind::TlsCertChanged { .. });
                    let retry_wait = match e.classify() {
                        pm_sync::ErrorKind::RateLimited { retry_after_secs, .. } => Duration::from_secs(retry_after_secs.max(5)),
                        _ => backoff,
                    };
                    let acct = account.clone();
                    let wait_secs = retry_wait.as_secs();
                    c.handle.update(move |s, _| s.record_sync_error_with_retry(&acct, &e, Some(wait_secs)));
                    if pause {
                        // Stop hammering the server until the user reconnects or trusts the cert.
                        return;
                    }
                    tokio::time::sleep(retry_wait).await;
                    backoff = (backoff * 2).min(Duration::from_secs(300));
                    continue;
                }
            }
            if account.provider != ProviderKind::Imap {
                // Graph and Resend have no push without a server: poll while open.
                tokio::time::sleep(Duration::from_secs(pm_sync::graph::POLL_SECS)).await;
                continue;
            }
            let Some(provider) = imap_provider(&c, &account) else { return };
            match provider.idle(std::future::pending()).await {
                // IDLE ending with a timeout is normal; reconnect without recording an error.
                Ok(pm_sync::Change::MailboxChanged | pm_sync::Change::Timeout) | Err(pm_sync::Error::Timeout(_)) => {}
                Ok(pm_sync::Change::Stopped) => return,
                Err(_) => tokio::time::sleep(backoff).await,
            }
        }
    });
    if let Ok(mut map) = ctx.account_tasks.lock()
        && let Some(old) = map.insert(acct_id, vec![jh.abort_handle()])
    {
        for h in old {
            h.abort();
        }
    }
}

fn imap_provider(c: &Ctx, account: &Account) -> Option<pm_sync::imap::ImapProvider> {
    let settings = account.imap.clone()?;
    let secret = c.secrets.get(&account.credential_service(), &settings.username, Scope::Device).ok()??;
    let password = String::from_utf8(secret.to_vec()).ok()?;
    let pinned = pm_sync::tls::pinned_fingerprint(c.secrets.as_ref(), &settings.imap.host, settings.imap.port);
    Some(pm_sync::imap::ImapProvider::new(account.id.clone(), settings, password).with_pinned_sha256(pinned))
}

/// Folders kept in sync (the rest are fetched when opened).
fn synced_role(r: MailboxRole) -> bool {
    matches!(r, MailboxRole::Inbox | MailboxRole::Sent | MailboxRole::Drafts | MailboxRole::Archive | MailboxRole::Trash)
}

/// One incremental pass: the folder list, then every synced folder's delta in one connection
/// (CONDSTORE/QRESYNC where the server has them, else UIDs).
async fn sync_once(c: &Arc<Ctx>, account: &Account, reason: state::SyncReason) -> Result<(), pm_sync::Error> {
    let id = account.id.clone();
    c.handle.update(move |s, _| s.start_sync(&id, reason));
    let provider = pm_sync::provider_for(account, &c.secrets)?;
    // Network first (async), then write in a blocking section with this thread's connection.
    let boxes = provider.list_mailboxes().await?;
    let wanted: Vec<_> = boxes.iter().filter(|m| synced_role(m.role)).cloned().collect();
    let (c2, b2, a2) = (c.clone(), boxes.clone(), account.clone());
    let reqs = tokio::task::spawn_blocking(move || -> Result<Vec<pm_sync::DeltaRequest>, pm_sync::Error> {
        let store = open_store(&c2).ok_or_else(|| pm_sync::Error::Other("couldn't open the local store".into()))?;
        for m in &b2 {
            store.upsert_mailbox(m)?;
        }
        let ids: Vec<_> = b2.iter().map(|m| m.id.clone()).collect();
        store.retain_mailboxes(&a2.id, &ids)?;
        b2.iter().filter(|m| synced_role(m.role)).map(|m| pm_sync::delta_request(&store, m)).collect()
    })
    .await
    .map_err(|e| pm_sync::Error::Other(e.to_string()))??;
    let deltas = provider.sync_deltas(&reqs, SYNC_LIMIT).await?;
    let c2 = c.clone();
    let a2 = account.clone();
    let (ruled, fresh_inbox) = tokio::task::spawn_blocking(move || -> Result<(usize, Vec<pm_core::MessageMeta>), pm_sync::Error> {
        let mut store = open_store(&c2).ok_or_else(|| pm_sync::Error::Other("couldn't open the local store".into()))?;
        let mut ruled = 0;
        let mut all_fresh = Vec::new();
        for (m, d) in wanted.iter().zip(deltas) {
            // New inbox mail goes through the rules that run on this Mac (iCloud, Resend, IMAP
            // without Sieve). Only mail that arrived since the last pass, never the first sync.
            let fresh: Vec<pm_core::MessageMeta> = if m.role == MailboxRole::Inbox && store.sync_state(&m.id)?.uid_next.is_some() {
                let known = store.uids(&m.id)?;
                d.messages.iter().filter(|x| x.uid == 0 || !known.contains(&x.uid)).cloned().collect()
            } else {
                Vec::new()
            };
            pm_sync::store_delta(&mut store, m, d)?;
            if !fresh.is_empty() {
                ruled += crate::rules::run_local(&mut store, &a2, &fresh, crate::compose::now());
                all_fresh.extend(fresh);
            }
        }
        Ok((ruled, all_fresh))
    })
    .await
    .map_err(|e| pm_sync::Error::Other(e.to_string()))??;
    if ruled > 0 {
        kick_ops();
    }
    let notify_email = account.email.clone();
    let done_id = account.id.clone();
    let c_heal = c.clone();
    c.handle.update(move |s, tx| {
        s.finish_sync(&done_id, reason);
        if reason == state::SyncReason::User {
            s.finish_check_all_account(&done_id);
        }
        if s.record_sync_success(&done_id) {
            c_heal.os_online.store(true, Ordering::Release);
            let c_spawn = c_heal.clone();
            c_heal.rt.spawn(async move { flush_on_reconnect(&c_spawn).await });
        }
        // New mail glides in (`arrive-row`): a sync commit has no input behind it, so Rune would
        // land it at once; ask for the motion when the list gained rows at the top.
        if s.reload_arrivals() {
            tx.animated();
            tx.scroll_to("list-scroll", 0.0, 0.0);
        }
        if !fresh_inbox.is_empty() {
            let own: Vec<String> = s.accounts.iter().map(|a| a.email.clone()).collect();
            let now_mins = crate::macos::notify::current_local_mins();
            for msg in &fresh_inbox {
                if let Some(decision) = crate::macos::notify::should_notify(
                    &s.macos.notify,
                    msg,
                    &notify_email,
                    &own,
                    &s.macos.muted_threads,
                    &s.macos.blocked_senders,
                    now_mins,
                ) {
                    crate::macos::notify::post_mail(&s.macos.notify, msg, &notify_email, decision.play_sound);
                }
            }
        }
    });
    Ok(())
}

/// Messages fetched per backfill step.
const BACKFILL_BATCH: u32 = 100;

/// Pauses or resumes all background backfill workers between batches (`states-02`).
pub fn set_backfill_paused(paused: bool) {
    let Some(c) = ctx() else { return };
    c.backfill_paused.store(paused, Ordering::Relaxed);
    if !paused {
        c.backfill_resume.notify_waiters();
    }
}

/// Fetches older mail in the background, a batch at a time with a pause between, until every
/// synced folder reaches its oldest message. Stops at the first error (the next launch resumes).
async fn backfill(c: &Arc<Ctx>, account: &Account, reason: state::SyncReason) {
    let Ok(provider) = pm_sync::provider_for(account, &c.secrets) else { return };
    let mut active = false;
    loop {
        while c.backfill_paused.load(Ordering::Relaxed) {
            c.backfill_resume.notified().await;
        }
        let (c2, a2) = (c.clone(), account.clone());
        let next = tokio::task::spawn_blocking(move || {
            let store = open_store(&c2)?;
            let boxes = store.mailboxes(&a2.id).ok()?;
            boxes
                .into_iter()
                .filter(|m| synced_role(m.role))
                .find(|m| store.coverage(&m.id).is_ok_and(|cov| !cov.complete))
                .and_then(|m| pm_sync::delta_request(&store, &m).ok())
        })
        .await
        .ok()
        .flatten();
        let Some(req) = next else { break };
        if !active {
            active = true;
            let id = account.id.clone();
            c.handle.update(move |s, _| s.start_sync(&id, reason));
        }
        let mailbox = req.mailbox.clone();
        let Ok(d) = provider.backfill(&req, BACKFILL_BATCH).await else { break };
        let c2 = c.clone();
        let ok = tokio::task::spawn_blocking(move || open_store(&c2).and_then(|mut s| pm_sync::store_delta(&mut s, &mailbox, d).ok()))
            .await
            .ok()
            .flatten()
            .is_some();
        if !ok {
            break;
        }
        c.handle.update(|s, _| s.reload_from_store());
        tokio::time::sleep(Duration::from_millis(400)).await;
    }
    if active {
        let id = account.id.clone();
        c.handle.update(move |s, _| s.finish_sync(&id, reason));
    }
}

/// Fetches and caches one message's source when it isn't cached yet, then shows it.
pub fn load_body(account: Account, msg: pm_core::MessageMeta) {
    let Some(ctx) = ctx() else { return };
    let c = ctx.clone();
    ctx.rt.spawn(async move {
        let Ok(provider) = pm_sync::provider_for(&account, &c.secrets) else { return };
        let Ok(raw) = provider.fetch_raw(&msg).await else { return };
        let c2 = c.clone();
        let id = msg.id.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let body = pm_sync::parse::body(&raw);
            let parsed = pm_sync::parse::parse(&raw);
            let mime_atts = pm_sync::parse::attachments(&id, &raw);
            if let Some(store) = open_store(&c2) {
                let _ = store.put_body(&id, &raw, &body.text);
                if let Some(ar) = parsed.auth_results {
                    let _ = store.set_auth_results(&id, Some(&ar));
                }
                if !mime_atts.is_empty() {
                    let metas: Vec<_> = mime_atts.iter().map(|(a, _)| a.clone()).collect();
                    let _ = store.put_attachments(&id, &metas);
                    for (att, bytes) in &mime_atts {
                        let _ = store.put_attachment_bytes(&id, &att.id, bytes);
                    }
                }
            }
        })
        .await;
        let id = msg.id.clone();
        c.handle.update(move |s, _| s.body_loaded(&id));
    });
}

// ───────────────────────────── drafts and the outbox ─────────────────────────────

/// Saves a draft on a blocking thread. Nothing leaves the Mac.
pub fn save_draft(d: pm_core::Draft) {
    let Some(ctx) = ctx() else { return };
    let c = ctx.clone();
    ctx.rt.spawn_blocking(move || {
        if let Some(store) = open_store(&c) {
            let _ = store.save_draft(&d);
        }
    });
}

pub fn discard_draft(id: String) {
    let Some(ctx) = ctx() else { return };
    ctx.clear_send_retry(&id);
    let c = ctx.clone();
    ctx.rt.spawn_blocking(move || {
        if let Some(store) = open_store(&c) {
            let _ = store.delete_draft(&id);
        }
    });
}

/// Saves the draft as queued until `send_at`, then wakes the outbox.
pub fn queue_send(d: pm_core::Draft, send_at: i64) {
    let Some(ctx) = ctx() else { return };
    let c = ctx.clone();
    ctx.rt.spawn(async move {
        let c2 = c.clone();
        let ok = tokio::task::spawn_blocking(move || {
            let store = open_store(&c2)?;
            store.save_draft(&d).ok()?;
            store.queue_draft(&d.id, send_at).ok()
        })
        .await
        .ok()
        .flatten()
        .is_some();
        if ok {
            c.outbox.notify_one();
        }
    });
}

/// Send later: saves the draft as scheduled. After a short undo window, a provider that can hold
/// mail (Graph, Resend) gets it with its delivery time, so it goes out with the Mac off;
/// otherwise the outbox sends it when the time comes.
pub fn schedule_send(d: pm_core::Draft, at: i64) {
    let Some(ctx) = ctx() else { return };
    let c = ctx.clone();
    ctx.rt.spawn(async move {
        let c2 = c.clone();
        let id = d.id.clone();
        let account = d.account.clone();
        let (account, undo_secs) = match tokio::task::spawn_blocking(move || {
            let store = open_store(&c2)?;
            store.save_draft(&d).ok()?;
            store.schedule_draft(&d.id, at, crate::compose::now()).ok()?;
            let undo = crate::compose::parse_undo_secs(store.kv(crate::account::keys::UNDO_SEND_SECS).ok().flatten().as_deref());
            Some((store.account(&account).ok()?, undo))
        })
        .await
        .ok()
        .flatten()
        {
            Some(pair) => pair,
            None => return,
        };
        c.outbox.notify_one();
        let holds = pm_sync::provider_for(&account, &c.secrets).is_ok_and(|p| p.schedules());
        if !holds || at - crate::compose::now() <= i64::from(undo_secs) {
            return;
        }
        // The undo window first; a cancel in it takes the draft back before anything leaves.
        if undo_secs > 0 {
            tokio::time::sleep(Duration::from_secs(u64::from(undo_secs))).await;
        }
        let c2 = c.clone();
        let id2 = id.clone();
        let claimed = tokio::task::spawn_blocking(move || open_store(&c2)?.claim_scheduled(&id2).ok().flatten()).await.ok().flatten();
        if let Some(draft) = claimed {
            hand_over(&c, draft, at).await;
        }
    });
}

/// Gives a scheduled message to a provider that delivers it at `at`.
async fn hand_over(ctx: &Arc<Ctx>, d: pm_core::Draft, at: i64) {
    let c = ctx.clone();
    let account_id = d.account.clone();
    let account = tokio::task::spawn_blocking(move || open_store(&c).and_then(|s| s.account(&account_id).ok())).await.ok().flatten();
    let res = async {
        let account = account.ok_or_else(|| pm_sync::Error::Other("that mailbox was removed".into()))?;
        let mut out = pm_sync::Outgoing::from_draft(&d)?;
        out.send_at = Some(at);
        pm_sync::provider_for(&account, &ctx.secrets)?.send(&out).await
    }
    .await;
    let c = ctx.clone();
    let id = d.id.clone();
    match res {
        Ok(_) => {
            let acct = d.account.clone();
            let recipients = draft_recipients(&d);
            let now = crate::compose::now();
            let _ = tokio::task::spawn_blocking(move || {
                if let Some(mut s) = open_store(&c) {
                    let _ = s.record_contacts_sent(&acct, &recipients, now);
                    let _ = s.delete_draft(&id);
                }
            })
            .await;
        }
        Err(e) => {
            let msg = e.to_string();
            let m2 = msg.clone();
            let _ = tokio::task::spawn_blocking(move || open_store(&c).map(|s| s.fail_draft(&id, &m2))).await;
            let from = d.from.email.clone();
            ctx.handle.update(move |s, _| s.send_finished(&d.id, crate::compose::Outcome::Failed { from, error: msg }));
        }
    }
}

/// Undo send: takes the draft back if the outbox hasn't started on it, and reopens it.
pub fn undo_send(id: String) {
    let Some(ctx) = ctx() else { return };
    ctx.clear_send_retry(&id);
    let c = ctx.clone();
    ctx.rt.spawn(async move {
        let c2 = c.clone();
        let back = tokio::task::spawn_blocking(move || {
            let store = open_store(&c2)?;
            if store.unqueue_draft(&id).ok()? { store.draft(&id).ok().flatten() } else { None }
        })
        .await
        .ok()
        .flatten();
        c.handle.update(move |s, _| s.undo_finished(back));
    });
}

/// The outbox: sends queued drafts once their undo window passes. Runs for the app's life.
async fn outbox(ctx: Arc<Ctx>) {
    let c = ctx.clone();
    let _ = tokio::task::spawn_blocking(move || open_store(&c).map(|s| s.fail_interrupted())).await;
    loop {
        if !ctx.is_os_online() {
            let _ = tokio::time::timeout(Duration::from_secs(60), ctx.outbox.notified()).await;
            continue;
        }
        let c = ctx.clone();
        let now = crate::compose::now();
        let due = tokio::task::spawn_blocking(move || {
            let Some(mut store) = open_store(&c) else { return Vec::new() };
            store.claim_due(now).unwrap_or_default()
        })
        .await
        .unwrap_or_default();
        for d in due {
            send_now(&ctx, d).await;
        }
        let c = ctx.clone();
        let next = tokio::task::spawn_blocking(move || open_store(&c).and_then(|s| s.next_due().ok().flatten())).await.ok().flatten();
        let wait = match next {
            Some(t) => Duration::from_secs((t - crate::compose::now()).clamp(0, 3600) as u64).max(Duration::from_millis(200)),
            None => Duration::from_secs(3600),
        };
        let _ = tokio::time::timeout(wait, ctx.outbox.notified()).await;
    }
}

async fn send_now(ctx: &Arc<Ctx>, d: pm_core::Draft) {
    let c = ctx.clone();
    let account_id = d.account.clone();
    let account = tokio::task::spawn_blocking(move || open_store(&c).and_then(|s| s.account(&account_id).ok())).await.ok().flatten();
    let result = async {
        let account = account.ok_or_else(|| pm_sync::Error::Other("that mailbox was removed".into()))?;
        let out = pm_sync::Outgoing::from_draft(&d)?;
        let provider = pm_sync::provider_for(&account, &ctx.secrets)?;
        provider.send(&out).await?;
        Ok::<_, pm_sync::Error>(account)
    }
    .await;
    let c = ctx.clone();
    let from = d.from.email.clone();
    match result {
        Ok(account) => {
            ctx.clear_send_retry(&d.id);
            let id = d.id.clone();
            let acct = d.account.clone();
            let recipients = draft_recipients(&d);
            let now = crate::compose::now();
            let _ = tokio::task::spawn_blocking(move || {
                if let Some(mut s) = open_store(&c) {
                    let _ = s.record_contacts_sent(&acct, &recipients, now);
                    let _ = s.delete_draft(&id);
                }
            })
            .await;
            let acct_done = d.account.clone();
            let c_heal = ctx.clone();
            ctx.handle.update(move |s, _| {
                s.sys.clear_send_retry(&d.id);
                if s.record_sync_success(&acct_done) {
                    c_heal.os_online.store(true, Ordering::Release);
                    let c_spawn = c_heal.clone();
                    c_heal.rt.spawn(async move { flush_on_reconnect(&c_spawn).await });
                }
                s.send_finished(&d.id, crate::compose::Outcome::Sent { from });
            });
            // Pick up the Sent copy quietly in the background.
            spawn_sync_once(ctx, account, state::SyncReason::Background);
        }
        Err(e) => {
            let id = d.id.clone();
            let now = crate::compose::now();
            match e.classify() {
                pm_sync::ErrorKind::Network | pm_sync::ErrorKind::Timeout(_) => {
                    if !ctx.is_os_online() {
                        // Reachability reports the Mac is offline: queue until reconnect.
                        let retry_at = now + 15;
                        let draft_id = d.id.clone();
                        let _ = tokio::task::spawn_blocking(move || open_store(&c).map(|s| s.defer_draft(&id, retry_at, Some("offline"))))
                            .await;
                        ctx.handle.update(move |s, _| {
                            s.clear_sending_progress(&draft_id);
                            s.sys.offline_toast = Some("Reply queued · sends when you reconnect".into());
                            s.reload_from_store();
                        });
                    } else {
                        // Mac is online: transient server failure; retry with 15 s / 30 s / 60 s backoff.
                        let attempt = ctx.bump_send_retry(&d.id);
                        let wait = crate::system::send_retry_backoff_secs(attempt);
                        let retry_at = now + wait;
                        let draft_id = d.id.clone();
                        let reason = crate::system::TRANSIENT_SEND_RETRY_MSG;
                        let _ =
                            tokio::task::spawn_blocking(move || open_store(&c).map(|s| s.defer_draft(&id, retry_at, Some(reason)))).await;
                        ctx.handle.update(move |s, _| {
                            s.record_transient_send_retry(&draft_id, retry_at);
                            s.reload_from_store();
                        });
                    }
                }
                pm_sync::ErrorKind::RateLimited { retry_after_secs, .. } => {
                    let retry_at = now + retry_after_secs as i64;
                    let msg = e.to_string();
                    let m2 = msg.clone();
                    let _ = tokio::task::spawn_blocking(move || open_store(&c).map(|s| s.defer_draft(&id, retry_at, Some(&m2)))).await;
                    let c2 = ctx.clone();
                    let aid = d.account.clone();
                    let account =
                        tokio::task::spawn_blocking(move || open_store(&c2).and_then(|s| s.account(&aid).ok())).await.ok().flatten();
                    ctx.handle.update(move |s, _| {
                        if let Some(a) = account.as_ref() {
                            s.record_sync_error(a, &e);
                        }
                        s.reload_from_store();
                    });
                }
                _ => {
                    ctx.clear_send_retry(&d.id);
                    let msg = e.to_string();
                    let m2 = msg.clone();
                    let _ = tokio::task::spawn_blocking(move || open_store(&c).map(|s| s.fail_draft(&id, &m2))).await;
                    let c2 = ctx.clone();
                    let aid = d.account.clone();
                    let account =
                        tokio::task::spawn_blocking(move || open_store(&c2).and_then(|s| s.account(&aid).ok())).await.ok().flatten();
                    let recipient = d.to.clone();
                    ctx.handle.update(move |s, _| {
                        s.sys.clear_send_retry(&d.id);
                        if let Some(a) = account.as_ref() {
                            s.record_send_failure(&d.id, a, &recipient, &e);
                        } else {
                            s.send_finished(&d.id, crate::compose::Outcome::Failed { from, error: msg });
                        }
                    });
                }
            }
        }
    }
}

fn draft_recipients(d: &pm_core::Draft) -> Vec<pm_core::Address> {
    let mut out = Vec::new();
    for raw in [&d.to, &d.cc, &d.bcc] {
        if let Ok(list) = pm_core::compose::parse_addresses(raw) {
            out.extend(list);
        }
    }
    out
}

fn spawn_sync_once(ctx: &Arc<Ctx>, account: Account, reason: state::SyncReason) {
    let c = ctx.clone();
    ctx.rt.spawn(async move {
        if let Err(e) = sync_once(&c, &account, reason).await {
            let acct = account.clone();
            c.handle.update(move |s, _| s.record_sync_error(&acct, &e));
        } else if reason == state::SyncReason::User {
            settings_opened(crate::settings::Section::Accounts);
        }
    });
}

// ───────────────────────────── system states (Package F) ─────────────────────────────

/// Flushes deferred Outbox drafts, backed-off ops, and background account syncs immediately when
/// reachability transitions from offline to online (or self-heals on a successful sync).
async fn flush_on_reconnect(ctx: &Arc<Ctx>) {
    let c = ctx.clone();
    let now = crate::compose::now();
    let _ = tokio::task::spawn_blocking(move || {
        if let Some(store) = open_store(&c) {
            let _ = store.requeue_deferred_drafts(now);
            let _ = store.requeue_pending_ops(now);
        }
    })
    .await;
    ctx.outbox.notify_one();
    ctx.ops.notify_one();
    sync_all_background();
    // Back online: re-check the plan quietly (package V).
    if ctx.cloud.has_session() {
        let c = ctx.clone();
        ctx.rt.spawn(async move {
            let now = crate::compose::now();
            if let crate::account::MeRefreshOutcome::Ok(me) = fetch_me_outcome(&c).await {
                c.handle.update(move |s, _| s.apply_me_refresh(me, crate::account::RefreshTrigger::Background, now));
            }
        });
    }
}

/// Observes macOS reachability via `NWPathMonitor` and reconciles `sys.network_online` on every
/// path snapshot and periodic check (not just edges) so a stale offline state cannot persist.
async fn reachability_monitor(ctx: Arc<Ctx>) {
    let (monitor, mut rx) = crate::macos::reachability::PathMonitor::start(ctx.os_online.clone());
    let mut reconcile = tokio::time::interval(Duration::from_secs(15));
    reconcile.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        let online = tokio::select! {
            ev = rx.recv() => match ev {
                Some(status) => status.is_online(),
                None => return,
            },
            _ = reconcile.tick() => monitor.is_online(),
        };
        ctx.os_online.store(online, Ordering::Release);
        let c_flush = ctx.clone();
        ctx.handle.update(move |s, _| {
            if s.apply_reachability(online) {
                let c_spawn = c_flush.clone();
                c_flush.rt.spawn(async move { flush_on_reconnect(&c_spawn).await });
            }
        });
    }
}

/// Checks local volume free space and Penmail body cache size periodically.
async fn disk_monitor(ctx: Arc<Ctx>) {
    loop {
        let dir = ctx.data_dir.clone();
        let status = tokio::task::spawn_blocking(move || pm_sync::disk::check_disk(&dir)).await.ok().flatten();
        if let Some(st) = status {
            ctx.handle.update(move |s, _| {
                s.sys.disk = Some(st);
            });
        }
        tokio::time::sleep(Duration::from_secs(300)).await;
    }
}

/// Runs a silent background sync pass across every stored mailbox (e.g. after network reconnect).
fn sync_all_background() {
    let Some(ctx) = ctx() else { return };
    let c = ctx.clone();
    ctx.rt.spawn(async move {
        let c2 = c.clone();
        let accounts = tokio::task::spawn_blocking(move || open_store(&c2).and_then(|s| s.accounts().ok()).unwrap_or_default())
            .await
            .unwrap_or_default();
        for account in accounts {
            spawn_sync_once(&c, account, state::SyncReason::Background);
        }
    });
}

/// ⌘R / "Sync all": runs a concurrent user-initiated sync pass across every stored mailbox.
pub fn check_all_accounts() {
    let Some(ctx) = ctx() else { return };
    let c = ctx.clone();
    ctx.rt.spawn(async move {
        let c2 = c.clone();
        let accounts = tokio::task::spawn_blocking(move || open_store(&c2).and_then(|s| s.accounts().ok()).unwrap_or_default())
            .await
            .unwrap_or_default();
        for account in accounts {
            spawn_sync_once(&c, account, state::SyncReason::User);
        }
    });
}

/// Microsoft Graph PKCE re-authentication for an existing account (prefills `login_hint`).
/// Cancellable via [`cancel_reauth_microsoft`]; stale `seq` results are ignored.
pub fn reauth_microsoft(seq: u64, account: Account) {
    run_browser_oauth(OAuthProvider::Microsoft, seq, OAuthSlotKind::ReauthMicrosoft, OAuthMode::Reauth { account }, false);
}

/// Google PKCE re-authentication for an existing Gmail account (prefills `login_hint`, verifies
/// `sub` matches the mailbox, and escalates to `consent=true` when needed).
pub fn reauth_google(seq: u64, account: Account, consent: bool) {
    run_browser_oauth(OAuthProvider::Google, seq, OAuthSlotKind::ReauthGoogle, OAuthMode::Reauth { account }, consent);
}

/// IMAP app-password re-entry: verifies against the server before updating the Keychain, then
/// auto-retries failed Outbox drafts and resumes syncing.
pub fn reauth_imap(account: Account, password: String) {
    let Some(ctx) = ctx() else { return };
    let c = ctx.clone();
    ctx.rt.spawn(async move {
        let res: Result<(), String> = async {
            let settings = account.imap.clone().ok_or("This account has no IMAP settings")?;
            let pinned = pm_sync::tls::pinned_fingerprint(c.secrets.as_ref(), &settings.imap.host, settings.imap.port);
            let probe = pm_sync::imap::ImapProvider::new(account.id.clone(), settings.clone(), password.clone()).with_pinned_sha256(pinned);
            pm_sync::Provider::verify(&probe).await.map_err(|e| e.to_string())?;
            c.secrets
                .set(&account.credential_service(), &settings.username, password.as_bytes(), Scope::Device)
                .map_err(|e| e.to_string())?;
            let c2 = c.clone();
            let aid = account.id.clone();
            let now = crate::compose::now();
            let _ = tokio::task::spawn_blocking(move || open_store(&c2).map(|s| s.requeue_account_drafts(&aid, now))).await;
            Ok(())
        }
        .await;
        match res {
            Ok(()) => {
                let id = account.id.clone();
                c.handle.update(move |s, _| s.reauth_succeeded(&id));
                c.outbox.notify_one();
                spawn_account_after_auth(&c, account).await;
            }
            Err(msg) => c.handle.update(move |s, _| s.reauth_failed(msg)),
        }
    });
}

/// Resend API key re-entry: verifies the new key before saving to Keychain and retrying Outbox.
pub fn reauth_resend(account: Account, key: String) {
    let Some(ctx) = ctx() else { return };
    let c = ctx.clone();
    ctx.rt.spawn(async move {
        let res: Result<(), String> = async {
            let mut addresses = vec![account.email.clone()];
            addresses.extend(account.aliases.iter().cloned());
            let probe = pm_sync::resend::ResendProvider::new(account.id.clone(), key.clone(), addresses, reqwest::Client::new());
            pm_sync::Provider::verify(&probe).await.map_err(|e| e.to_string())?;
            c.secrets.set(&account.credential_service(), &account.email, key.as_bytes(), Scope::Device).map_err(|e| e.to_string())?;
            let c2 = c.clone();
            let aid = account.id.clone();
            let now = crate::compose::now();
            let _ = tokio::task::spawn_blocking(move || open_store(&c2).map(|s| s.requeue_account_drafts(&aid, now))).await;
            Ok(())
        }
        .await;
        match res {
            Ok(()) => {
                let id = account.id.clone();
                c.handle.update(move |s, _| s.reauth_succeeded(&id));
                c.outbox.notify_one();
                spawn_account_after_auth(&c, account).await;
            }
            Err(msg) => c.handle.update(move |s, _| s.reauth_failed(msg)),
        }
    });
}

/// Pins a trusted SHA-256 certificate fingerprint in the macOS Keychain and resumes account sync.
pub fn trust_tls_fingerprint(account: Account, host: String, port: u16, sha256: String) {
    let Some(ctx) = ctx() else { return };
    let c = ctx.clone();
    ctx.rt.spawn(async move {
        let saved = pm_sync::tls::trust_fingerprint(c.secrets.as_ref(), &host, port, &sha256);
        match saved {
            Ok(()) => {
                let h = host.clone();
                c.handle.update(move |s, _| {
                    s.notice = Some((format!("Trusted certificate for {h} · resuming sync"), false));
                });
                spawn_account_after_auth(&c, account).await;
            }
            Err(e) => {
                let msg = format!("Couldn't save certificate pin: {e}");
                c.handle.update(move |s, _| s.notice = Some((msg, true)));
            }
        }
    });
}

/// Re-queues drafts for `account` immediately (e.g. clicking "Retry now" on HTTP 429 banner).
pub fn retry_outbox_now(account: AccountId) {
    let Some(ctx) = ctx() else { return };
    let c = ctx.clone();
    ctx.rt.spawn(async move {
        let c2 = c.clone();
        let now = crate::compose::now();
        let _ = tokio::task::spawn_blocking(move || open_store(&c2).map(|s| s.requeue_account_drafts(&account, now))).await;
        c.outbox.notify_one();
    });
}

/// Unqueues a queued Outbox draft back to `draft` state so the user can edit it.
pub fn unqueue_for_edit(id: String) {
    let Some(ctx) = ctx() else { return };
    ctx.clear_send_retry(&id);
    let c = ctx.clone();
    ctx.rt.spawn_blocking(move || {
        if let Some(store) = open_store(&c) {
            let _ = store.unqueue_draft(&id);
        }
    });
}

/// Evicts cached message bodies older than `days` from disk and refreshes disk usage.
pub fn trim_cache(days: u64) {
    let Some(ctx) = ctx() else { return };
    let c = ctx.clone();
    ctx.rt.spawn(async move {
        let c2 = c.clone();
        let cutoff = crate::compose::now() - (days as i64) * 86_400;
        let (evicted, freed, status) = tokio::task::spawn_blocking(move || {
            let (n, bytes) = open_store(&c2).and_then(|s| s.trim_cached_bodies(cutoff).ok()).unwrap_or((0, 0));
            let disk = pm_sync::disk::check_disk(&c2.data_dir);
            (n, bytes, disk)
        })
        .await
        .unwrap_or((0, 0, None));
        c.handle.update(move |s, _| {
            if let Some(d) = status {
                s.sys.disk = Some(d);
            }
            s.sys.disk_dismissed = true;
            s.notice = Some((format!("Trimmed {evicted} cached messages ({} freed)", pm_sync::disk::format_bytes(freed)), false));
        });
    });
}

/// Fetches one uncached attachment from its provider, seals it into the encrypted cache, and
/// notifies the UI so Quick Look / Save / Share / drag-out can use it immediately.
pub fn fetch_attachment(account: Account, msg: pm_core::MessageMeta, att: pm_core::Attachment) {
    let Some(ctx) = ctx() else { return };
    let c = ctx.clone();
    ctx.rt.spawn(async move {
        let Ok(provider) = pm_sync::provider_for(&account, &c.secrets) else { return };
        let Ok(bytes) = provider.fetch_attachment(&msg, &att).await else { return };
        let c2 = c.clone();
        let msg_id = msg.id.clone();
        let att_id = att.id.clone();
        let bytes_for_store = bytes.clone();
        let _ = tokio::task::spawn_blocking(move || {
            if let Some(store) = open_store(&c2) {
                let _ = store.put_attachment_bytes(&msg_id, &att_id, &bytes_for_store);
            }
        })
        .await;
        let msg_id = msg.id.clone();
        let att_id = att.id.clone();
        c.handle.update(move |s, _| s.attachment_loaded(&msg_id, &att_id, bytes));
    });
}

/// Persists a domain to the vault-synced remote-image allowlist and schedules an encrypted setup sync.
pub fn allow_remote_images(domain: String) {
    let Some(ctx) = ctx() else { return };
    let c = ctx.clone();
    ctx.rt.spawn_blocking(move || {
        if let Some(store) = open_store(&c)
            && store.allow_remote_images_for(&domain).is_ok()
        {
            crate::sync::kick();
        }
    });
}

// ───────────────────────────── search & unsubscribe (Package D) ─────────────────────────────

/// Saves device-only recent searches (`pref.recent_searches`, never synced to vault).
pub fn save_recent_searches(recent: Vec<crate::search::RecentSearch>) {
    let Some(ctx) = ctx() else { return };
    let c = ctx.clone();
    ctx.rt.spawn_blocking(move || {
        if let Some(s) = open_store(&c) {
            let _ = crate::search::save_recent(&s, &recent);
        }
    });
}

/// Saves a Plus saved search to the store and kicks encrypted vault sync.
pub fn save_saved_search(saved: crate::search::SavedSearch) {
    let Some(ctx) = ctx() else { return };
    let c = ctx.clone();
    ctx.rt.spawn_blocking(move || {
        if let Some(s) = open_store(&c) {
            let _ = crate::search::put_saved(&s, &saved);
        }
    });
    crate::sync::kick();
}

/// Runs an RFC 8058 one-click List-Unsubscribe POST directly from this device.
pub fn unsubscribe_one_click(url: String, sender: String) {
    let Some(ctx) = ctx() else { return };
    let c = ctx.clone();
    ctx.rt.spawn(async move {
        let res = crate::unsubscribe::post_one_click(&url).await;
        c.handle.update(move |s, _| {
            if let Some(t) = s.triage.as_mut() {
                t.unsub_busy = false;
                t.toast = Some(match &res {
                    Ok(()) => crate::triage::TriageToast {
                        message: format!("Unsubscribed from {sender}"),
                        action: Some("Undo · Z".into()),
                        count: Some(4),
                        is_error: false,
                    },
                    Err(e) => crate::triage::TriageToast {
                        message: format!("Couldn't unsubscribe from {sender}: {e}"),
                        action: None,
                        count: None,
                        is_error: true,
                    },
                });
            }
            s.notice = Some(match res {
                Ok(()) => (format!("Unsubscribed from {sender}"), false),
                Err(e) => (format!("Couldn't unsubscribe from {sender}: {e}"), true),
            });
        });
    });
}

/// Target set for a background batched bulk action or snooze.
pub enum BulkTarget {
    Ids(Vec<pm_core::MessageId>),
    Query {
        filter: pm_store::ListFilter,
        sub: pm_store::ListSubfilter,
        search_query: Option<String>,
        search_now: i64,
        excluded: std::collections::HashSet<pm_core::MessageId>,
    },
}

fn resolve_bulk_target_ids(store: &Store, target: BulkTarget) -> Vec<pm_core::MessageId> {
    match target {
        BulkTarget::Ids(ids) => ids,
        BulkTarget::Query { filter, sub, search_query, search_now, excluded } => {
            let mut out = Vec::new();
            let mut offset = 0usize;
            const PAGE: usize = 1000;
            loop {
                let page = match &search_query {
                    Some(q) => {
                        let parsed = pm_store::query::parse(q);
                        store.search_ids_at(&parsed, search_now, &sub.accounts, offset, PAGE).unwrap_or_default()
                    }
                    None => store.list_ids(&filter, &sub, offset, PAGE).unwrap_or_default(),
                };
                let got = page.len();
                for id in page {
                    if !excluded.contains(&id) {
                        out.push(id);
                    }
                }
                if got < PAGE {
                    break;
                }
                offset += got;
            }
            out
        }
    }
}

/// Executes a large or query-based bulk mail action in chunks on the background blocking pool,
/// reporting live progress to the UI pill and committing one atomic undo batch on completion.
pub fn run_bulk_action(target: BulkTarget, action: pm_core::MailAction, verb: String, expected_total: usize) {
    let Some(c) = ctx() else { return };
    let c2 = c.clone();
    c.rt.spawn(async move {
        let c3 = c2.clone();
        let action_bg = action.clone();
        let now = crate::compose::now();
        let res = tokio::task::spawn_blocking(move || -> std::result::Result<(Vec<i64>, usize), String> {
            let mut store = open_store(&c3).ok_or_else(|| "Store unavailable".to_owned())?;
            let ids = resolve_bulk_target_ids(&store, target);
            let total = ids.len().max(expected_total.min(ids.len()));
            let mut ops = Vec::with_capacity(ids.len());
            let mut done = 0usize;
            for chunk in ids.chunks(crate::inbox_view::BULK_BATCH_SIZE) {
                let chunk_ops = store.apply_batch_action(chunk, &action_bg, now).map_err(|e| e.to_string())?;
                ops.extend(chunk_ops);
                done += chunk.len();
                let h = c3.handle.clone();
                let v = verb.clone();
                h.update(move |s, _| {
                    s.inbox.bulk_progress = Some(crate::inbox_view::BulkProgress { verb: v, done, total });
                });
            }
            Ok((ops, done))
        })
        .await;
        c2.handle.update(move |s, _| {
            s.inbox.bulk_progress = None;
            match res {
                Ok(Ok((ops, done))) => {
                    let what = crate::inbox_view::bulk_action_label(&action, done);
                    s.undo.push(crate::state::Undo::BatchOps { ops, what: what.clone() });
                    if s.undo.len() > 50 {
                        let drop_n = s.undo.len() - 50;
                        s.undo.drain(..drop_n);
                    }
                    s.body = crate::state::Body::default();
                    s.fx.next();
                    s.toast(&what);
                    s.notice = Some((format!("{what} · ⌘Z to undo"), false));
                    s.reload_from_store();
                    kick_ops();
                }
                Ok(Err(e)) => s.notice = Some((format!("Couldn't apply batch action: {e}"), true)),
                Err(e) => s.notice = Some((format!("Batch task interrupted: {e}"), true)),
            }
        });
    });
}

/// Executes a large or query-based bulk snooze in chunks on the background blocking pool,
/// reporting live progress to the UI pill and committing one atomic undo batch on completion.
pub fn run_bulk_snooze(target: BulkTarget, until: i64, now: i64, offset: time::UtcOffset, expected_total: usize) {
    let Some(c) = ctx() else { return };
    let c2 = c.clone();
    c.rt.spawn(async move {
        let c3 = c2.clone();
        let res = tokio::task::spawn_blocking(move || -> std::result::Result<Vec<pm_core::MessageId>, String> {
            let store = open_store(&c3).ok_or_else(|| "Store unavailable".to_owned())?;
            let ids = resolve_bulk_target_ids(&store, target);
            let total = ids.len().max(expected_total.min(ids.len()));
            let mut done = 0usize;
            for chunk in ids.chunks(crate::inbox_view::BULK_BATCH_SIZE) {
                store.snooze_batch(chunk, until, now).map_err(|e| e.to_string())?;
                done += chunk.len();
                let h = c3.handle.clone();
                h.update(move |s, _| {
                    s.inbox.bulk_progress = Some(crate::inbox_view::BulkProgress { verb: "Snoozing".into(), done, total });
                });
            }
            Ok(ids)
        })
        .await;
        c2.handle.update(move |s, _| {
            s.inbox.bulk_progress = None;
            match res {
                Ok(Ok(ids)) => {
                    let n = ids.len();
                    let what = format!("Snoozed {} thread{}", crate::inbox_view::format_thousands(n), if n == 1 { "" } else { "s" });
                    let when = crate::snooze::until_label(until, now, offset);
                    s.undo.push(crate::state::Undo::BatchSnooze { messages: ids });
                    s.fx.next();
                    s.toast(&what);
                    s.notice = Some((format!("{what} until {when} · ⌘Z to undo"), false));
                    s.reload_from_store();
                    kick_snoozes();
                    crate::sync::kick();
                }
                Ok(Err(e)) => s.notice = Some((format!("Couldn't snooze selection: {e}"), true)),
                Err(e) => s.notice = Some((format!("Batch snooze interrupted: {e}"), true)),
            }
        });
    });
}
