//! Background work: one tokio runtime off the UI thread for the cloud client and mail sync.
//! Results come back as `AppHandle::update` closures, so the UI thread never blocks on the
//! network or the Keychain.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
#[cfg(test)]
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use pm_cloud::{Client, DeviceInfo, Flavor, SignIn, TokenStore};
use pm_core::{Account, AccountId, ImapSettings, Mailbox, MailboxId, MailboxRole, ProviderKind, SendMode};
use pm_crypto::keychain::{self, Scope, SecretStore};
use pm_store::{Store, StoreKey};
use rune::AppHandle;

use crate::activity::{Activity, ActivityTracker, PowerProbe, PowerStateObserver, SyncScope, SystemPowerProbe, interval, jittered};
use crate::macos::reachability::PathEvent;
use crate::shared::{SharedConsentState, SharedParentMeta, SharedSuggestion};
use crate::state::{self, AppState, Phase};

/// How many of the newest messages per mailbox a sync fetches.
pub const SYNC_LIMIT: u32 = 200;
/// Maximum newest unread inbox messages prefetched per account at the end of a sync pass.
pub const PREFETCH_PER_ACCOUNT: usize = 50;
/// Maximum raw RFC 5322 size (256 KiB) prefetched in the background per message.
pub const PREFETCH_MAX_MESSAGE_BYTES: usize = 256 * 1024;
/// Maximum total disk bytes (25 MiB) across cached raw bodies before background prefetch stops.
pub const PREFETCH_MAX_TOTAL_BYTES: u64 = 25 * 1024 * 1024;
const PREFETCH_CHUNK: usize = 10;
const SEALED_BODY_OVERHEAD: u64 = 64;
/// Debounce window for main-window focus kicks.
const FOCUS_KICK_DEBOUNCE: Duration = Duration::from_secs(5);
/// Maximum time between persisting rotating Graph deltaLinks on empty deltas.
const LAZY_TOKEN_PERSIST_INTERVAL: Duration = Duration::from_secs(300);
/// Minimum interval between persisting `LAST_SYNC_AT` in the local `kv` table.
const LAST_SYNC_PERSIST_INTERVAL_SECS: i64 = 60;
/// Maximum time to wait for a satisfied network path after wake before kicking push channels.
const WAKE_ONLINE_WAIT: Duration = Duration::from_secs(10);
/// Delay before running a Sent-folder delta after sending a message.
const POST_SEND_SENT_DELAY: Duration = Duration::from_secs(3);
/// Maximum Resend backpressure interval cap (5 min).
const MAX_BACKPRESSURE_INTERVAL: Duration = Duration::from_secs(300);
/// How often to re-poll IOKit battery state when idle.
const POWER_POLL_INTERVAL: Duration = Duration::from_secs(300);
/// Delay before retrying once when a doorbell ring returns an empty Graph inbox delta.
const RING_EMPTY_RETRY_DELAY: Duration = Duration::from_secs(2);
/// Cooldown before retrying an unavailable Graph doorbell (daily; bypassed on ⌘R).
const DOORBELL_UNAVAILABLE_RETRY: Duration = Duration::from_secs(86_400);
/// Initial reconnect backoff after a transient doorbell drop (doubles up to 60 s).
const DOORBELL_BACKOFF_MIN: Duration = Duration::from_secs(1);
const DOORBELL_BACKOFF_MAX: Duration = Duration::from_secs(60);

/// Scope of one account sync pass inside the serial account loop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PassKind {
    /// Inbox delta only (fast tier, focus kick, IDLE/doorbell wake).
    InboxOnly,
    /// Slow tier: non-inbox synced folders for Graph ($batch) and Resend (Sent); all synced
    /// folders for IMAP (non-inbox + safety net for lazy IDLE).
    SlowTier,
    /// Single folder delta (Sent after a send, or folder touched by a local op).
    Folder(MailboxId),
    /// All synced folders without re-listing folders.
    AllSynced,
    /// Folder discovery (`list_mailboxes`) plus all synced folders (initial, hourly, ⌘R, 404).
    WithFolderList,
}

impl PassKind {
    fn merge(self, other: Self) -> Self {
        match (self, other) {
            (Self::WithFolderList, _) | (_, Self::WithFolderList) => Self::WithFolderList,
            (Self::AllSynced, _) | (_, Self::AllSynced) => Self::AllSynced,
            (Self::InboxOnly, Self::InboxOnly) => Self::InboxOnly,
            (Self::SlowTier, Self::SlowTier) => Self::SlowTier,
            (Self::Folder(a), Self::Folder(b)) if a == b => Self::Folder(a),
            _ => Self::AllSynced,
        }
    }
}

fn merge_sync_reason(a: state::SyncReason, b: state::SyncReason) -> state::SyncReason {
    use state::SyncReason as R;
    match (a, b) {
        (R::Initial, _) | (_, R::Initial) => R::Initial,
        (R::User, _) | (_, R::User) => R::User,
        (R::Backfill, _) | (_, R::Backfill) => R::Backfill,
        (R::Background, R::Background) => R::Background,
    }
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LoopPhase {
    Busy,
    /// Loop is parked waiting on timers, kicks, or activity changes. `seq` increments on every park.
    Parked {
        seq: u64,
        next_timer: Option<tokio::time::Instant>,
    },
    Exited,
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DoorbellPhase {
    Stopped,
    Busy,
    Parked { seq: u64, next_timer: Option<tokio::time::Instant> },
}

/// Per-account coordination handle owned by [`ActivityHub`].
pub(crate) struct AccountControl {
    pub kick: tokio::sync::Notify,
    pending: Mutex<Option<(PassKind, state::SyncReason)>>,
    stop_push_tx: tokio::sync::watch::Sender<u64>,
    /// Held while a sync pass or backfill network call runs for this account (serialises Graph
    /// sync + backfill to stay well inside Graph's 4-concurrent cap).
    pub sync_gate: Arc<tokio::sync::Mutex<()>>,
    tasks: Mutex<Vec<tokio::task::AbortHandle>>,
    #[cfg(test)]
    phase_tx: tokio::sync::watch::Sender<LoopPhase>,
    #[cfg(test)]
    park_seq: AtomicU64,
    #[cfg(test)]
    doorbell_phase_tx: tokio::sync::watch::Sender<DoorbellPhase>,
    #[cfg(test)]
    doorbell_park_seq: AtomicU64,
    #[cfg(test)]
    doorbell_events_pending: AtomicUsize,
    #[cfg(test)]
    ring_tx_probe: Mutex<Option<tokio::sync::mpsc::Sender<()>>>,
    #[cfg(test)]
    busy_notify: tokio::sync::Notify,
}

impl AccountControl {
    pub(crate) fn new() -> Arc<Self> {
        let (stop_push_tx, _) = tokio::sync::watch::channel(0u64);
        Arc::new(Self {
            kick: tokio::sync::Notify::new(),
            pending: Mutex::new(None),
            stop_push_tx,
            sync_gate: Arc::new(tokio::sync::Mutex::new(())),
            tasks: Mutex::new(Vec::new()),
            #[cfg(test)]
            phase_tx: tokio::sync::watch::channel(LoopPhase::Busy).0,
            #[cfg(test)]
            park_seq: AtomicU64::new(0),
            #[cfg(test)]
            doorbell_phase_tx: tokio::sync::watch::channel(DoorbellPhase::Stopped).0,
            #[cfg(test)]
            doorbell_park_seq: AtomicU64::new(0),
            #[cfg(test)]
            doorbell_events_pending: AtomicUsize::new(0),
            #[cfg(test)]
            ring_tx_probe: Mutex::new(None),
            #[cfg(test)]
            busy_notify: tokio::sync::Notify::new(),
        })
    }

    #[cfg(test)]
    pub(crate) fn set_busy(&self) {
        let _ = self.phase_tx.send_replace(LoopPhase::Busy);
        self.busy_notify.notify_one();
    }

    #[cfg(test)]
    pub(crate) fn set_parked(&self, next_timer: Option<tokio::time::Instant>) {
        let seq = self.park_seq.fetch_add(1, Ordering::SeqCst) + 1;
        let _ = self.phase_tx.send_replace(LoopPhase::Parked { seq, next_timer });
    }

    #[cfg(test)]
    pub(crate) fn set_exited(&self) {
        let _ = self.phase_tx.send_replace(LoopPhase::Exited);
        self.busy_notify.notify_one();
    }

    #[cfg(test)]
    pub(crate) fn set_doorbell_busy(&self) {
        let _ = self.doorbell_phase_tx.send_replace(DoorbellPhase::Busy);
        self.busy_notify.notify_one();
    }

    #[cfg(test)]
    pub(crate) fn set_doorbell_parked(&self, next_timer: Option<tokio::time::Instant>) {
        let seq = self.doorbell_park_seq.fetch_add(1, Ordering::SeqCst) + 1;
        let _ = self.doorbell_phase_tx.send_replace(DoorbellPhase::Parked { seq, next_timer });
    }

    #[cfg(test)]
    pub(crate) fn set_doorbell_stopped(&self) {
        let _ = self.doorbell_phase_tx.send_replace(DoorbellPhase::Stopped);
        self.busy_notify.notify_one();
    }

    #[cfg(test)]
    pub(crate) fn inc_doorbell_events(&self) {
        self.doorbell_events_pending.fetch_add(1, Ordering::SeqCst);
        self.busy_notify.notify_one();
    }

    #[cfg(test)]
    pub(crate) fn dec_doorbell_events(&self) {
        self.doorbell_events_pending.fetch_sub(1, Ordering::SeqCst);
    }

    #[cfg(test)]
    pub(crate) fn set_ring_probe(&self, tx: tokio::sync::mpsc::Sender<()>) {
        if let Ok(mut g) = self.ring_tx_probe.lock() {
            *g = Some(tx);
        }
    }

    #[cfg(test)]
    pub(crate) fn has_unread_ring(&self) -> bool {
        self.ring_tx_probe.lock().ok().and_then(|g| g.as_ref().map(|tx| tx.capacity() == 0)).unwrap_or(false)
    }

    #[cfg(test)]
    pub(crate) fn is_exited(&self) -> bool {
        matches!(*self.phase_tx.borrow(), LoopPhase::Exited)
    }

    #[cfg(test)]
    pub(crate) fn any_busy(&self) -> bool {
        let lp = *self.phase_tx.borrow();
        if matches!(lp, LoopPhase::Exited) {
            return false;
        }
        matches!(lp, LoopPhase::Busy)
            || matches!(*self.doorbell_phase_tx.borrow(), DoorbellPhase::Busy)
            || self.doorbell_events_pending.load(Ordering::SeqCst) > 0
            || self.has_unread_ring()
            || self.has_pending()
    }

    #[cfg(test)]
    pub(crate) fn busy_notified(&self) -> tokio::sync::futures::Notified<'_> {
        self.busy_notify.notified()
    }

    /// Waits until both the account loop and its doorbell supervisor (if running) are parked with
    /// no pending passes, doorbell status events, or unread rings.
    /// Returns `((loop_seq, loop_timer), (doorbell_seq, doorbell_timer))`.
    #[cfg(test)]
    pub(crate) async fn wait_all_parked(&self) -> ((u64, Option<tokio::time::Instant>), (u64, Option<tokio::time::Instant>)) {
        let mut loop_rx = self.phase_tx.subscribe();
        let mut db_rx = self.doorbell_phase_tx.subscribe();
        loop {
            let l_state = *loop_rx
                .wait_for(|p| matches!(p, LoopPhase::Parked { .. } | LoopPhase::Exited))
                .await
                .expect("AccountControl phase channel closed");
            let (lseq, ltimer) = match l_state {
                LoopPhase::Parked { seq, next_timer } => (seq, next_timer),
                LoopPhase::Exited => panic!("account loop exited unexpectedly while waiting to park"),
                LoopPhase::Busy => unreachable!(),
            };
            let d_state = *db_rx
                .wait_for(|p| matches!(p, DoorbellPhase::Parked { .. } | DoorbellPhase::Stopped))
                .await
                .expect("AccountControl doorbell phase channel closed");
            let (dseq, dtimer) = match d_state {
                DoorbellPhase::Parked { seq, next_timer } => (seq, next_timer),
                DoorbellPhase::Stopped => (self.doorbell_park_seq.load(Ordering::SeqCst), None),
                DoorbellPhase::Busy => unreachable!(),
            };
            tokio::task::yield_now().await;
            if *loop_rx.borrow() == l_state && *db_rx.borrow() == d_state && !self.any_busy() {
                return ((lseq, ltimer), (dseq, dtimer));
            }
        }
    }

    /// Waits until either the account loop parks with `seq > min_loop_seq` or the doorbell parks
    /// with `seq > min_db_seq`, then waits until both are completely quiescent.
    #[cfg(test)]
    pub(crate) async fn wait_any_parked_after(
        &self,
        min_loop_seq: u64,
        min_db_seq: u64,
    ) -> ((u64, Option<tokio::time::Instant>), (u64, Option<tokio::time::Instant>)) {
        let mut loop_rx = self.phase_tx.subscribe();
        let mut db_rx = self.doorbell_phase_tx.subscribe();
        tokio::select! {
            res = loop_rx.wait_for(|p| matches!(p, LoopPhase::Parked { seq, .. } if *seq > min_loop_seq) || matches!(p, LoopPhase::Exited)) => {
                if matches!(res.expect("phase channel closed").to_owned(), LoopPhase::Exited) {
                    panic!("account loop exited unexpectedly while waiting to park");
                }
            }
            res = db_rx.wait_for(|p| matches!(p, DoorbellPhase::Parked { seq, .. } if *seq > min_db_seq)) => {
                let _ = res.expect("doorbell phase channel closed");
            }
        }
        self.wait_all_parked().await
    }

    /// Waits until the doorbell parks with `seq > min_db_seq`, then waits until both loop and
    /// doorbell are completely quiescent.
    #[cfg(test)]
    pub(crate) async fn wait_doorbell_parked_after(
        &self,
        min_db_seq: u64,
    ) -> ((u64, Option<tokio::time::Instant>), (u64, Option<tokio::time::Instant>)) {
        let mut db_rx = self.doorbell_phase_tx.subscribe();
        let _ = db_rx
            .wait_for(|p| matches!(p, DoorbellPhase::Parked { seq, .. } if *seq > min_db_seq))
            .await
            .expect("doorbell phase channel closed");
        self.wait_all_parked().await
    }

    /// Waits until the account loop is parked in a quiescent wait (`select!`, `Asleep`, or
    /// backoff) with `seq > min_seq` and no pending pass. Returns `(seq, next_timer)`.
    #[cfg(test)]
    pub(crate) async fn wait_parked_after(&self, min_seq: u64) -> (u64, Option<tokio::time::Instant>) {
        let mut rx = self.phase_tx.subscribe();
        loop {
            let state = *rx
                .wait_for(|p| matches!(p, LoopPhase::Parked { seq, .. } if *seq > min_seq) || matches!(p, LoopPhase::Exited))
                .await
                .expect("AccountControl phase channel closed");
            match state {
                LoopPhase::Parked { seq, next_timer } => {
                    // Yield so the loop task enters its select!/wait immediately after publishing
                    // Parked; if a timer was already <= now, a stale kick permit existed, or an
                    // activity change was pending, the loop leaves this Parked state synchronously.
                    tokio::task::yield_now().await;
                    if *rx.borrow() == (LoopPhase::Parked { seq, next_timer }) && !self.has_pending() {
                        return (seq, next_timer);
                    }
                }
                LoopPhase::Exited => panic!("account loop exited unexpectedly while waiting to park"),
                LoopPhase::Busy => unreachable!(),
            }
        }
    }

    #[cfg(test)]
    pub(crate) async fn wait_parked(&self) -> (u64, Option<tokio::time::Instant>) {
        self.wait_parked_after(0).await
    }

    pub(crate) fn request(&self, kind: PassKind, reason: state::SyncReason, stop_push: bool) {
        {
            let mut g = self.pending.lock().unwrap_or_else(|e| e.into_inner());
            *g = Some(match g.take() {
                Some((prev_k, prev_r)) => (prev_k.merge(kind), merge_sync_reason(prev_r, reason)),
                None => (kind, reason),
            });
        }
        if stop_push {
            self.stop_push();
        }
        #[cfg(test)]
        self.busy_notify.notify_one();
        self.kick.notify_one();
    }

    pub(crate) fn stop_push(&self) {
        self.stop_push_tx.send_modify(|n| *n = n.wrapping_add(1));
        #[cfg(test)]
        self.busy_notify.notify_one();
    }

    pub(crate) fn take_pending(&self) -> Option<(PassKind, state::SyncReason)> {
        self.pending.lock().unwrap_or_else(|e| e.into_inner()).take()
    }

    pub(crate) fn has_pending(&self) -> bool {
        self.pending.lock().unwrap_or_else(|e| e.into_inner()).is_some()
    }

    pub(crate) fn subscribe_stop_push(&self) -> tokio::sync::watch::Receiver<u64> {
        self.stop_push_tx.subscribe()
    }

    pub(crate) fn add_task(&self, handle: tokio::task::AbortHandle) {
        if let Ok(mut g) = self.tasks.lock() {
            g.push(handle);
        }
    }

    pub(crate) fn abort_all(&self) {
        self.stop_push();
        if let Ok(mut g) = self.tasks.lock() {
            for h in g.drain(..) {
                h.abort();
            }
        }
    }
}

/// Shared activity, focus, power, reachability, and per-account kick coordinator.
pub(crate) struct ActivityHub {
    tracker: Mutex<ActivityTracker>,
    probe: Arc<dyn PowerProbe>,
    tx: tokio::sync::watch::Sender<Activity>,
    focus_kick_at: Mutex<Option<tokio::time::Instant>>,
    loops: Mutex<HashMap<AccountId, Arc<AccountControl>>>,
    os_online: Arc<AtomicBool>,
    online_tx: tokio::sync::watch::Sender<bool>,
    last_sync_persisted_at: Mutex<Option<i64>>,
}

impl ActivityHub {
    pub(crate) fn new(probe: Arc<dyn PowerProbe>, os_online: Arc<AtomicBool>, initial_focused: bool) -> Arc<Self> {
        let initial_power = probe.snapshot();
        let tracker = ActivityTracker::new(initial_focused, initial_power);
        let initial_activity = tracker.current();
        let (tx, _) = tokio::sync::watch::channel(initial_activity);
        let (online_tx, _) = tokio::sync::watch::channel(os_online.load(Ordering::Acquire));
        Arc::new(Self {
            tracker: Mutex::new(tracker),
            probe,
            tx,
            focus_kick_at: Mutex::new(None),
            loops: Mutex::new(HashMap::new()),
            os_online,
            online_tx,
            last_sync_persisted_at: Mutex::new(None),
        })
    }

    pub(crate) fn current(&self) -> Activity {
        *self.tx.borrow()
    }

    pub(crate) fn subscribe(&self) -> tokio::sync::watch::Receiver<Activity> {
        self.tx.subscribe()
    }

    #[cfg(test)]
    pub(crate) fn set_activity_for_test(&self, act: Activity) {
        self.tx.send_if_modified(|cur| {
            if *cur != act {
                *cur = act;
                true
            } else {
                false
            }
        });
    }

    pub(crate) fn register_loop(&self, id: AccountId, ctrl: Arc<AccountControl>) {
        let old = self.loops.lock().ok().and_then(|mut m| m.insert(id, ctrl));
        if let Some(prev) = old {
            prev.abort_all();
        }
    }

    pub(crate) fn remove_loop(&self, id: &AccountId) {
        let old = self.loops.lock().ok().and_then(|mut m| m.remove(id));
        if let Some(prev) = old {
            prev.abort_all();
        }
    }

    pub(crate) fn abort_all_loops(&self) {
        if let Ok(mut map) = self.loops.lock() {
            for (_, ctrl) in map.drain() {
                ctrl.abort_all();
            }
        }
    }

    pub(crate) fn get_loop(&self, id: &AccountId) -> Option<Arc<AccountControl>> {
        self.loops.lock().ok().and_then(|m| m.get(id).cloned())
    }

    fn all_loops(&self) -> Vec<Arc<AccountControl>> {
        self.loops.lock().map(|m| m.values().cloned().collect()).unwrap_or_default()
    }

    pub(crate) fn is_os_online(&self) -> bool {
        self.os_online.load(Ordering::Acquire)
    }

    pub(crate) fn set_os_online(&self, online: bool) {
        self.os_online.store(online, Ordering::Release);
        self.online_tx.send_if_modified(|cur| {
            if *cur != online {
                *cur = online;
                true
            } else {
                false
            }
        });
    }

    /// Seeds the persisted last-sync timestamp loaded at launch so rapid relaunches do not
    /// redundantly rewrite `kv` inside the same 60 s window.
    pub(crate) fn seed_last_sync_persisted(&self, ts: Option<i64>) {
        let mut last = self.last_sync_persisted_at.lock().unwrap_or_else(|e| e.into_inner());
        if last.is_none() {
            *last = ts.filter(|&v| v > 0);
        }
    }

    /// Clears the persisted last-sync throttle state (e.g. on sign-out).
    pub(crate) fn clear_last_sync_persisted(&self) {
        *self.last_sync_persisted_at.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// Claims permission to persist `now_unix` to `kv` if at least 60 s have elapsed since the
    /// last write across all accounts.
    pub(crate) fn claim_last_sync_persist(&self, now_unix: i64) -> bool {
        if now_unix <= 0 {
            return false;
        }
        let mut last = self.last_sync_persisted_at.lock().unwrap_or_else(|e| e.into_inner());
        let due = last.is_none_or(|prev| now_unix.saturating_sub(prev) >= LAST_SYNC_PERSIST_INTERVAL_SECS);
        if due {
            *last = Some(now_unix);
            true
        } else {
            false
        }
    }

    /// Rolls back a failed persist claim when `last_sync_persisted_at` still matches `ts`.
    pub(crate) fn clear_last_sync_persist_if(&self, ts: i64) {
        let mut last = self.last_sync_persisted_at.lock().unwrap_or_else(|e| e.into_inner());
        if *last == Some(ts) {
            *last = None;
        }
    }

    pub(crate) fn refresh_power(&self) {
        let snap = self.probe.snapshot();
        let next = self.tracker.lock().unwrap_or_else(|e| e.into_inner()).set_power_snapshot(snap);
        self.tx.send_if_modified(|cur| {
            if *cur != next {
                *cur = next;
                true
            } else {
                false
            }
        });
    }

    pub(crate) fn set_focus(&self, focused: bool) {
        let snap = self.probe.snapshot();
        let next = self.tracker.lock().unwrap_or_else(|e| e.into_inner()).set_focus(focused, snap);
        self.tx.send_if_modified(|cur| {
            if *cur != next {
                *cur = next;
                true
            } else {
                false
            }
        });
        if focused && next != Activity::Asleep {
            let now = tokio::time::Instant::now();
            let should_kick = {
                let mut last = self.focus_kick_at.lock().unwrap_or_else(|e| e.into_inner());
                if last.is_none_or(|t| now.saturating_duration_since(t) >= FOCUS_KICK_DEBOUNCE) {
                    *last = Some(now);
                    true
                } else {
                    false
                }
            };
            if should_kick {
                self.kick_all(PassKind::InboxOnly, state::SyncReason::Background, false);
            }
        }
    }

    pub(crate) fn power(self: &Arc<Self>, ev: rune::PowerEvent, spawner: &tokio::runtime::Handle) {
        let snap = self.probe.snapshot();
        let (next, wake_kick) = self.tracker.lock().unwrap_or_else(|e| e.into_inner()).apply_power_event(ev, snap);
        self.tx.send_if_modified(|cur| {
            if *cur != next {
                *cur = next;
                true
            } else {
                false
            }
        });
        if matches!(ev, rune::PowerEvent::WillSleep) {
            self.stop_all_push();
        } else if wake_kick {
            // Mark every pre-sleep push channel stale immediately.
            self.stop_all_push();
            if self.is_os_online() {
                self.kick_all_push();
            } else {
                let hub = self.clone();
                let mut online_rx = self.online_tx.subscribe();
                spawner.spawn(async move {
                    let _ = tokio::time::timeout(WAKE_ONLINE_WAIT, online_rx.wait_for(|&on| on)).await;
                    hub.kick_all_push();
                });
            }
        }
    }

    /// Processes a reachability [`PathEvent`]. Returns `true` if `PathChanged` triggered a push
    /// reconnect kick.
    pub(crate) fn handle_path_event(&self, ev: PathEvent) -> bool {
        match ev {
            PathEvent::PathChanged => {
                self.set_os_online(true);
                self.kick_all_push();
                true
            }
            PathEvent::Status(status) => {
                self.set_os_online(status.is_online());
                false
            }
        }
    }

    pub(crate) fn stop_all_push(&self) {
        for ctrl in self.all_loops() {
            ctrl.stop_push();
        }
    }

    pub(crate) fn kick_all_push(&self) {
        self.kick_all(PassKind::InboxOnly, state::SyncReason::Background, true);
    }

    pub(crate) fn kick_all(&self, kind: PassKind, reason: state::SyncReason, stop_push: bool) {
        for ctrl in self.all_loops() {
            ctrl.request(kind.clone(), reason, stop_push);
        }
    }
}

/// Long-lived provider held by one account loop.
pub(crate) enum AccountProvider {
    Generic(Arc<dyn pm_sync::Provider>),
    Imap(Arc<pm_sync::imap::ImapProvider>),
    Graph(Arc<pm_sync::graph::GraphProvider>),
    Gmail(Arc<pm_sync::gmail::GmailProvider>),
}

impl AccountProvider {
    pub(crate) fn as_provider(&self) -> Arc<dyn pm_sync::Provider> {
        match self {
            Self::Generic(p) => p.clone(),
            Self::Imap(p) => p.clone(),
            Self::Graph(p) => p.clone(),
            Self::Gmail(p) => p.clone(),
        }
    }

    pub(crate) fn as_imap(&self) -> Option<&Arc<pm_sync::imap::ImapProvider>> {
        match self {
            Self::Imap(p) => Some(p),
            Self::Generic(_) | Self::Graph(_) | Self::Gmail(_) => None,
        }
    }

    pub(crate) fn as_graph(&self) -> Option<&Arc<pm_sync::graph::GraphProvider>> {
        match self {
            Self::Graph(p) => Some(p),
            Self::Generic(_) | Self::Imap(_) | Self::Gmail(_) => None,
        }
    }

    pub(crate) fn as_gmail(&self) -> Option<&Arc<pm_sync::gmail::GmailProvider>> {
        match self {
            Self::Gmail(p) => Some(p),
            Self::Generic(_) | Self::Imap(_) | Self::Graph(_) => None,
        }
    }
}

/// Reads the device-local last successful sync timestamp (Unix seconds) from `kv`.
pub(crate) fn read_persisted_last_sync(store: &Store) -> Option<i64> {
    store.kv(crate::account::keys::LAST_SYNC_AT).ok().flatten()?.parse::<i64>().ok().filter(|&ts| ts > 0)
}

/// Converts a positive Unix-seconds timestamp into `SystemTime`.
pub(crate) fn system_time_from_unix(ts: i64) -> Option<std::time::SystemTime> {
    if ts <= 0 {
        return None;
    }
    Some(std::time::UNIX_EPOCH + Duration::from_secs(ts as u64))
}

/// Reads the persisted last successful sync timestamp for boot when at least one mailbox exists.
pub(crate) fn load_boot_last_sync(store: &Store, has_accounts: bool) -> Option<i64> {
    if !has_accounts {
        return None;
    }
    read_persisted_last_sync(store)
}

/// Applies a boot-restored last-sync timestamp to `AppState` before the first network pass.
pub(crate) fn apply_boot_last_sync(s: &mut AppState, unix_secs: Option<i64>) {
    if let Some(ts) = unix_secs.and_then(system_time_from_unix) {
        s.last_sync = Some(ts);
    }
}

/// Test helper mirroring `launch()`'s cached-store restore of `last_sync`.
#[cfg(test)]
pub(crate) fn restore_boot_last_sync(s: &mut AppState, store: &Store, has_accounts: bool) -> Option<i64> {
    let ts = load_boot_last_sync(store, has_accounts);
    apply_boot_last_sync(s, ts);
    ts
}

/// Tracks sync status already visible on the UI thread so unchanged `Background` passes only
/// dispatch `AppHandle::update` when something visible changes: the label's minute bucket, an
/// account error being cleared, or stale offline state healing to online.
#[derive(Default)]
pub(crate) struct QuietSyncGate {
    inner: Mutex<QuietSyncGateState>,
}

#[derive(Default)]
struct QuietSyncGateState {
    last_ui_sync: Option<i64>,
    errored_accounts: HashSet<AccountId>,
    ui_offline: bool,
}

impl QuietSyncGate {
    /// Seeds the last successful sync timestamp loaded at startup.
    pub(crate) fn seed_last_sync(&self, unix_secs: Option<i64>) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if g.last_ui_sync.is_none() {
            g.last_ui_sync = unix_secs.filter(|&ts| ts > 0);
        }
    }

    /// Resets tracked UI sync state (e.g. on sign-out).
    pub(crate) fn clear(&self) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        g.last_ui_sync = None;
        g.errored_accounts.clear();
        g.ui_offline = false;
    }

    /// Notes that a full sync-success UI update was queued for `id`.
    pub(crate) fn record_full_success(&self, id: &AccountId, now_unix: i64) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if now_unix > 0 {
            g.last_ui_sync = Some(g.last_ui_sync.map_or(now_unix, |prev| prev.max(now_unix)));
        }
        g.errored_accounts.remove(id);
        g.ui_offline = false;
    }

    /// Notes that an account error was queued on the UI thread for `id`.
    pub(crate) fn note_error(&self, id: &AccountId) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        g.errored_accounts.insert(id.clone());
    }

    /// Clears a tracked account error after re-auth or account removal.
    pub(crate) fn clear_error(&self, id: &AccountId) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        g.errored_accounts.remove(id);
    }

    /// Mirrors reachability updates queued to the UI thread.
    pub(crate) fn set_online(&self, online: bool) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        g.ui_offline = !online;
    }

    /// Returns `true` if an unchanged `Background` pass for `id` at `now_unix` should dispatch a
    /// quiet `AppHandle::update`, atomically advancing tracked state so concurrent passes stay
    /// quiet.
    pub(crate) fn take_quiet_update(&self, id: &AccountId, now_unix: i64, os_online: bool) -> bool {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let bucket_changed =
            crate::state::SyncLabelBucket::between_unix(g.last_ui_sync, now_unix) != crate::state::SyncLabelBucket::JustNow;
        let error_cleared = g.errored_accounts.remove(id);
        let offline_healing = g.ui_offline || !os_online;
        if !bucket_changed && !error_cleared && !offline_healing {
            return false;
        }
        if now_unix > 0 {
            g.last_ui_sync = Some(now_unix);
        }
        g.ui_offline = false;
        true
    }
}

/// Abstracts UI updates from the account loop so production calls `AppHandle::update` and tests
/// can count empty-delta updates and inspect fresh notifications without a Rune window.
pub(crate) trait SyncUiSink: Send + Sync {
    fn start_sync(&self, id: &AccountId, reason: state::SyncReason);
    fn finish_sync(
        &self,
        account: &Account,
        reason: state::SyncReason,
        changed: bool,
        fresh_inbox: Vec<pm_core::MessageMeta>,
        ruled: usize,
    );
    /// Quietly records a successful unchanged `Background` pass without starting or finishing
    /// sync indicators or bumping the list version. Dispatches a UI update only when the label's
    /// minute bucket changes, an error on `id` is cleared, or stale offline state heals.
    fn record_quiet_success(&self, id: &AccountId, now_unix: i64);
    fn record_sync_error(&self, account: &Account, err: &pm_sync::Error, retry_secs: Option<u64>);
    fn backfill_reloaded(&self);
    fn backfill_finished(&self, id: &AccountId, reason: state::SyncReason);
    fn set_push_state(&self, _id: &AccountId, _state: Option<pm_core::PushState>) {}
    fn prefetch_saved(&self, _saved_ids: Vec<pm_core::MessageId>) {}
    fn send_as_refreshed(&self) {}
}

struct ProdUiSink {
    ctx: Arc<Ctx>,
}

impl SyncUiSink for ProdUiSink {
    fn start_sync(&self, id: &AccountId, reason: state::SyncReason) {
        if reason != state::SyncReason::Background {
            let id = id.clone();
            self.ctx.handle.update(move |s, _| s.start_sync(&id, reason));
        }
    }

    fn finish_sync(
        &self,
        account: &Account,
        reason: state::SyncReason,
        changed: bool,
        fresh_inbox: Vec<pm_core::MessageMeta>,
        ruled: usize,
    ) {
        self.ctx.sync_ui_gate.record_full_success(&account.id, crate::compose::now());
        if changed || ruled > 0 || reason == state::SyncReason::Initial {
            self.ctx.notify_write();
        }
        if ruled > 0 {
            kick_ops();
        }
        let notify_email = account.email.clone();
        let acct_key = crate::rules::mailbox_key(account);
        let is_shared = account.is_shared();
        let done_id = account.id.clone();
        let c_heal = self.ctx.clone();
        self.ctx.handle.update(move |s, tx| {
            s.finish_sync(&done_id, reason);
            if reason == state::SyncReason::User {
                s.finish_check_all_account(&done_id);
            }
            if s.record_sync_success(&done_id) {
                c_heal.activity.set_os_online(true);
                let c_spawn = c_heal.clone();
                c_heal.rt.spawn(async move { flush_on_reconnect(&c_spawn).await });
            }
            if changed && s.reload_arrivals() {
                tx.animated();
                tx.scroll_to("list-scroll", 0.0, 0.0);
            }
            let notify_enabled = s.prefs.account_prefs.get(&acct_key).map(|p| p.notifications).unwrap_or(!is_shared);
            if notify_enabled && !fresh_inbox.is_empty() {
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
        if reason == state::SyncReason::User {
            settings_opened(crate::settings::Section::Accounts);
        }
    }

    fn record_quiet_success(&self, id: &AccountId, now_unix: i64) {
        if !self.ctx.sync_ui_gate.take_quiet_update(id, now_unix, self.ctx.is_os_online()) {
            return;
        }
        let done_id = id.clone();
        let c_heal = self.ctx.clone();
        self.ctx.handle.update(move |s, tx| {
            tx.instant();
            if s.record_sync_success(&done_id) {
                c_heal.activity.set_os_online(true);
                let c_spawn = c_heal.clone();
                c_heal.rt.spawn(async move { flush_on_reconnect(&c_spawn).await });
            }
        });
    }

    fn record_sync_error(&self, account: &Account, err: &pm_sync::Error, retry_secs: Option<u64>) {
        let acct = account.clone();
        let msg = err.classify();
        self.ctx.sync_ui_gate.note_error(&account.id);
        if matches!(msg, pm_sync::ErrorKind::Auth { .. })
            && let Some(parent_id) = &account.parent
        {
            self.ctx.sync_ui_gate.note_error(parent_id);
        }
        let err_for_ui = recreate_error_for_ui(err, msg);
        self.ctx.handle.update(move |s, _| s.record_sync_error_with_retry(&acct, &err_for_ui, retry_secs));
    }

    fn backfill_reloaded(&self) {
        self.ctx.notify_write();
        self.ctx.handle.update(|s, _| s.request_snapshot(crate::store_service::Scope::LIST_AND_COUNTS));
    }

    fn backfill_finished(&self, id: &AccountId, reason: state::SyncReason) {
        let id = id.clone();
        self.ctx.handle.update(move |s, _| s.finish_sync(&id, reason));
    }

    fn set_push_state(&self, id: &AccountId, state: Option<pm_core::PushState>) {
        self.ctx.notify_write();
        let id = id.clone();
        self.ctx.handle.update(move |s, _| s.set_push_state(&id, state));
    }

    fn prefetch_saved(&self, saved_ids: Vec<pm_core::MessageId>) {
        if saved_ids.is_empty() {
            return;
        }
        self.ctx.handle.update(move |s, _| {
            if let Some(sel) = s.selected_item().map(|i| i.meta.id.clone())
                && s.body.text.is_none()
                && saved_ids.contains(&sel)
            {
                s.body_loaded(&sel);
            }
        });
    }

    fn send_as_refreshed(&self) {
        self.ctx.notify_write();
        self.ctx.handle.update(|s, _| s.request_snapshot(crate::store_service::Scope::COUNTS));
    }
}

fn recreate_error_for_ui(orig: &pm_sync::Error, kind: pm_sync::ErrorKind) -> pm_sync::Error {
    match kind {
        pm_sync::ErrorKind::Timeout(what) => pm_sync::Error::Timeout(what),
        pm_sync::ErrorKind::Auth { detail, .. } => pm_sync::Error::Login(detail),
        pm_sync::ErrorKind::RateLimited { provider, host, retry_after_secs, detail } => {
            pm_sync::Error::RateLimited { provider, host, retry_after_secs, detail }
        }
        pm_sync::ErrorKind::TlsCertChanged { host, port, presented_sha256, pinned_sha256, self_signed, detail } => {
            pm_sync::Error::TlsCertChanged { host, port, presented_sha256, pinned_sha256, self_signed, detail }
        }
        pm_sync::ErrorKind::DiskSpace { available_bytes, total_bytes, percent_used } => {
            pm_sync::Error::DiskFull { available_bytes, total_bytes, percent_used }
        }
        pm_sync::ErrorKind::SendFailed { response, .. } => pm_sync::Error::Smtp(response),
        pm_sync::ErrorKind::NoAccess { mailbox, code } => pm_sync::Error::NoAccess { mailbox, code },
        pm_sync::ErrorKind::NotFound { mailbox } => pm_sync::Error::NoMailbox { mailbox },
        pm_sync::ErrorKind::SendDenied { mailbox } => pm_sync::Error::SendDenied { mailbox },
        pm_sync::ErrorKind::Consent { admin } => pm_sync::Error::ConsentNeeded { admin },
        pm_sync::ErrorKind::Network | pm_sync::ErrorKind::Other(_) => pm_sync::Error::Other(orig.to_string()),
    }
}

type DoorbellFactory = Arc<dyn Fn(&pm_sync::graph::GraphProvider) -> pm_sync::graph::doorbell::Doorbell + Send + Sync>;

/// Dependencies for [`run_account_loop`], injectable in mocked tests.
#[derive(Clone)]
pub(crate) struct AccountLoopEnv {
    pub open_store: Arc<dyn Fn() -> Option<Store> + Send + Sync>,
    pub provider_factory: Arc<dyn Fn() -> pm_sync::Result<AccountProvider> + Send + Sync>,
    /// Optional Exchange Online read-only IMAP doorbell builder for Graph accounts.
    pub doorbell_factory: Option<DoorbellFactory>,
    pub hub: Arc<ActivityHub>,
    pub ui: Arc<dyn SyncUiSink>,
    pub backfill_paused: Arc<AtomicBool>,
    pub backfill_resume: Arc<tokio::sync::Notify>,
    pub run_initial_pass: bool,
    pub spawn_backfill: bool,
    pub now_unix: Arc<dyn Fn() -> i64 + Send + Sync>,
    /// Global concurrency cap (4) for Graph requests from shared mailboxes; `None` for non-shared.
    pub shared_graph_sem: Option<Arc<tokio::sync::Semaphore>>,
    /// At most 2 shared mailboxes running their initial first sync concurrently.
    pub shared_first_sync_sem: Option<Arc<tokio::sync::Semaphore>>,
    /// At most 1 shared mailbox running background backfill concurrently across the Mac.
    pub shared_backfill_sem: Option<Arc<tokio::sync::Semaphore>>,
    /// Deterministic startup stagger offset for shared mailboxes so many team mailboxes do not
    /// poll in the same second.
    pub initial_stagger: Duration,
    /// Serializes background body prefetch across accounts so the 25 MiB total body cap cannot race.
    pub prefetch_sem: Option<Arc<tokio::sync::Semaphore>>,
}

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
    /// Shared HTTP/2 client reused across providers for warm connection pooling.
    pub http: reqwest::Client,
    pub data_dir: PathBuf,
    pub store_key: Mutex<Option<StoreKey>>,
    /// Dedicated off-main-thread store reader + serialized UI write queue.
    pub store_service: Option<Arc<crate::store_service::StoreService>>,
    /// Wakes the outbox when a draft is queued.
    pub outbox: tokio::sync::Notify,
    /// Wakes the op runner when a mail action is recorded.
    pub ops: tokio::sync::Notify,
    /// Wakes the snooze clock when a snooze is set.
    pub snoozes: tokio::sync::Notify,
    /// Asks the vault sync loop for a (debounced) sync.
    pub vault_kick: tokio::sync::Notify,
    /// True while Settings -> Devices is open or a device approval/unlock is active (W2.4).
    pub pairing_watch_active: AtomicBool,
    /// Wakes the pairing watcher when `pairing_watch_active` changes.
    pub pairing_watch_notify: tokio::sync::Notify,
    /// The vault key and pairing state, once known.
    pub live: crate::sync::Shared,
    /// Shared activity state, power/focus/wake coordination, and per-account loop controls.
    pub(crate) activity: Arc<ActivityHub>,
    /// When true, background backfill workers pause between batches until resumed.
    pub backfill_paused: Arc<AtomicBool>,
    /// Wakes paused backfill workers when resumed.
    pub backfill_resume: Arc<tokio::sync::Notify>,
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
    /// Global concurrency cap (4) for Graph requests from shared mailboxes; parents are exempt.
    shared_graph_sem: Arc<tokio::sync::Semaphore>,
    /// At most 2 shared mailboxes performing their initial first sync at once.
    shared_first_sync_sem: Arc<tokio::sync::Semaphore>,
    /// FIFO queue: at most 1 shared mailbox running background backfill across the Mac.
    shared_backfill_sem: Arc<tokio::sync::Semaphore>,
    /// Active step-up Microsoft OAuth attempt for shared-mailbox consent.
    allow_shared_oauth: OAuthSlot,
    /// Sequence counter for Add Shared Mailbox live address probing.
    shared_probe_seq: AtomicU64,
    /// Serializes background body prefetch across accounts so the 25 MiB total body cap cannot race.
    prefetch_sem: Arc<tokio::sync::Semaphore>,
    /// Gates quiet background sync UI updates so unchanged passes emit no unnecessary frames.
    sync_ui_gate: QuietSyncGate,
    /// Debounced Gmail compose draft mirroring state (at most one write every 10 s while typing).
    gmail_drafts: GmailDraftMirror,
}

/// Minimum interval between Gmail `drafts.create` / `drafts.update` mirrors while typing.
const GMAIL_DRAFT_DEBOUNCE: Duration = Duration::from_secs(10);

struct GmailDraftSlot {
    last_pushed: Option<tokio::time::Instant>,
    pending: Option<tokio::task::AbortHandle>,
    op_lock: Arc<tokio::sync::Mutex<()>>,
}

impl GmailDraftSlot {
    fn new() -> Self {
        Self { last_pushed: None, pending: None, op_lock: Arc::new(tokio::sync::Mutex::new(())) }
    }
}

#[derive(Default)]
struct GmailDraftMirror {
    slots: Mutex<HashMap<String, GmailDraftSlot>>,
}

impl GmailDraftMirror {
    fn lock_for(&self, draft_id: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut map = self.slots.lock().unwrap_or_else(|e| e.into_inner());
        map.entry(draft_id.to_owned()).or_insert_with(GmailDraftSlot::new).op_lock.clone()
    }

    fn cancel(&self, draft_id: &str) {
        let mut map = self.slots.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(slot) = map.get_mut(draft_id)
            && let Some(h) = slot.pending.take()
        {
            h.abort();
        }
    }

    /// Returns `Some(delay)` if no mirror task is currently pending for `draft_id`, or `None` if
    /// one is already queued (so continuous typing coalesces into at most one Gmail draft write
    /// every 10 s instead of starving).
    fn pending_delay(&self, draft_id: &str) -> Option<Duration> {
        let map = self.slots.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(slot) = map.get(draft_id) {
            if slot.pending.as_ref().is_some_and(|h| !h.is_finished()) {
                return None;
            }
            if let Some(last) = slot.last_pushed {
                return Some(GMAIL_DRAFT_DEBOUNCE.saturating_sub(last.elapsed()));
            }
        }
        Some(GMAIL_DRAFT_DEBOUNCE)
    }

    fn set_pending(&self, draft_id: &str, handle: tokio::task::AbortHandle) {
        let mut map = self.slots.lock().unwrap_or_else(|e| e.into_inner());
        let slot = map.entry(draft_id.to_owned()).or_insert_with(GmailDraftSlot::new);
        if let Some(prev) = slot.pending.replace(handle) {
            prev.abort();
        }
    }

    fn clear_pending(&self, draft_id: &str) {
        let mut map = self.slots.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(slot) = map.get_mut(draft_id) {
            slot.pending = None;
        }
    }

    fn mark_pushed(&self, draft_id: &str) {
        let mut map = self.slots.lock().unwrap_or_else(|e| e.into_inner());
        let slot = map.entry(draft_id.to_owned()).or_insert_with(GmailDraftSlot::new);
        slot.last_pushed = Some(tokio::time::Instant::now());
        slot.pending = None;
    }

    fn remove(&self, draft_id: &str) {
        let mut map = self.slots.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(mut slot) = map.remove(draft_id)
            && let Some(h) = slot.pending.take()
        {
            h.abort();
        }
    }
}

impl Ctx {
    /// Signals that a write occurred on a worker connection so the next counts-scoped snapshot
    /// refreshes counts (subject to the 1 s rate limit).
    pub fn notify_write(&self) {
        if let Some(svc) = &self.store_service {
            svc.notify_write();
        }
    }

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

/// Resolves an account's parent and recorded OAuth scopes from the local store and constructs its
/// [`pm_sync::Provider`]. Shared mailboxes authenticate through their parent's token source.
pub fn provider(c: &Ctx, account: &Account) -> pm_sync::Result<Box<dyn pm_sync::Provider>> {
    if account.provider == ProviderKind::Gmail {
        return Ok(Box::new(gmail_provider(c, account)?));
    }
    let (parent, scopes) = resolve_graph_auth(c, account);
    pm_sync::provider_for_with_client(account, parent.as_ref(), &c.secrets, scopes.as_deref(), Some(c.http.clone()))
}

/// Constructs a [`pm_sync::gmail::GmailProvider`] seeded with the account's primary address and
/// any device-only cached send-as aliases from `kv acct.{id}.gmail.sendas`.
pub fn gmail_provider(c: &Ctx, account: &Account) -> pm_sync::Result<pm_sync::gmail::GmailProvider> {
    let mut p = pm_sync::gmail_for_with_client(account, &c.secrets, Some(c.http.clone()))?;
    if let Some(store) = open_store(c)
        && let Ok(Some(raw)) = store.kv(&pm_sync::gmail::sendas_kv_key(&account.id))
        && let Ok(aliases) = serde_json::from_str::<Vec<pm_sync::gmail::SendAsAlias>>(&raw)
    {
        let fetched_at = store
            .kv(&pm_sync::gmail::sendas_fetched_at_kv_key(&account.id))
            .ok()
            .flatten()
            .and_then(|s| s.trim().parse::<i64>().ok())
            .unwrap_or(0);
        p = p.with_send_as_cache(fetched_at, aliases);
    }
    Ok(p)
}

/// Resolves an account's parent and recorded OAuth scopes and constructs its [`pm_sync::graph::GraphProvider`].
pub fn graph_provider(c: &Ctx, account: &Account) -> pm_sync::Result<pm_sync::graph::GraphProvider> {
    let (parent, scopes) = resolve_graph_auth(c, account);
    pm_sync::graph_for_with_client(account, parent.as_ref(), &c.secrets, scopes.as_deref(), Some(c.http.clone()))
}

fn resolve_graph_auth(c: &Ctx, account: &Account) -> (Option<Account>, Option<String>) {
    if account.provider != ProviderKind::Graph {
        return (None, None);
    }
    let Some(store) = open_store(c) else {
        return (None, None);
    };
    let parent = account.parent.as_ref().and_then(|pid| store.account(pid).ok());
    let auth_id = parent.as_ref().map(|p| &p.id).unwrap_or(&account.id);
    let scopes = store.kv(&crate::shared::keys::graph_scopes(auth_id)).ok().flatten();
    (parent, scopes)
}

/// Loads per-parent Graph shared-mailbox metadata (`graph.scopes.*`, `graph.tenant.*`,
/// `shared.banner_dismissed.*`) and collapsed-group preferences from the local store.
pub fn load_shared_meta(store: &Store, accounts: &[Account]) -> (BTreeMap<AccountId, SharedParentMeta>, BTreeMap<AccountId, bool>) {
    let mut parents = BTreeMap::new();
    for a in accounts.iter().filter(|a| a.provider == ProviderKind::Graph && !a.is_shared()) {
        let tenant = store.kv(&crate::shared::keys::graph_tenant(&a.id)).ok().flatten();
        let scopes = store.kv(&crate::shared::keys::graph_scopes(&a.id)).ok().flatten();
        let banner_dismissed = store.kv(&crate::shared::keys::banner_dismissed(&a.id)).ok().flatten().as_deref() == Some("true");
        let is_work = match tenant.as_deref() {
            Some(tid) => pm_sync::graph::oauth::is_work_or_school(Some(tid)),
            None => crate::provider::product_name(a, None) == "Microsoft 365",
        };
        let has_shared = scopes.as_deref().is_some_and(pm_sync::graph::oauth::has_shared_scopes);
        let consent = if has_shared { SharedConsentState::Granted } else { SharedConsentState::NotConsented };
        parents.insert(
            a.id.clone(),
            SharedParentMeta { is_work_or_school: is_work, tenant, has_shared_scopes: has_shared, consent, banner_dismissed },
        );
    }
    let collapsed: BTreeMap<AccountId, bool> = store
        .kv_json::<BTreeMap<String, bool>>(crate::shared::keys::COLLAPSED_GROUPS)
        .ok()
        .flatten()
        .unwrap_or_default()
        .into_iter()
        .map(|(k, v)| (AccountId::new(k), v))
        .collect();
    (parents, collapsed)
}

/// Persists sidebar shared-mailbox group collapse overrides to local `kv`.
pub fn save_shared_collapsed(map: BTreeMap<AccountId, bool>) {
    let Some(c) = ctx() else { return };
    let c2 = c.clone();
    let raw: BTreeMap<String, bool> = map.into_iter().map(|(k, v)| (k.as_str().to_owned(), v)).collect();
    c.rt.spawn_blocking(move || {
        if let Some(store) = open_store(&c2) {
            let _ = store.set_kv_json(crate::shared::keys::COLLAPSED_GROUPS, &raw);
            c2.notify_write();
        }
    });
}

/// Dismisses the one-time "New: open your shared mailboxes in Penmail" banner for `parent`.
pub fn dismiss_shared_banner(parent: AccountId) {
    let Some(c) = ctx() else { return };
    let c2 = c.clone();
    c.rt.spawn_blocking(move || {
        if let Some(store) = open_store(&c2) {
            let _ = store.set_kv(&crate::shared::keys::banner_dismissed(&parent), "true");
            c2.notify_write();
        }
    });
}

/// Permanently hides one suggested shared-mailbox address for `parent` in local `kv`.
pub fn dismiss_shared_suggestion(parent: AccountId, email: String) {
    let Some(c) = ctx() else { return };
    let c2 = c.clone();
    let email_lc = email.trim().to_ascii_lowercase();
    c.rt.spawn_blocking(move || {
        let Some(store) = open_store(&c2) else { return };
        let key = crate::shared::keys::dismissed_suggestions(&parent);
        let mut list: Vec<String> = store.kv_json(&key).ok().flatten().unwrap_or_default();
        if !list.iter().any(|e| e.eq_ignore_ascii_case(&email_lc)) {
            list.push(email_lc);
            let _ = store.set_kv_json(&key, &list);
        }
    });
}

/// Cancels any active shared-mailbox step-up consent OAuth attempt.
pub fn cancel_allow_shared() {
    if let Some(c) = ctx() {
        c.allow_shared_oauth.cancel();
    }
}

static CTX: OnceLock<Arc<Ctx>> = OnceLock::new();

pub fn ctx() -> Option<Arc<Ctx>> {
    CTX.get().cloned()
}

pub fn store_service() -> Option<Arc<crate::store_service::StoreService>> {
    CTX.get().and_then(|c| c.store_service.clone())
}

pub fn notify_store_write() {
    if let Some(c) = CTX.get() {
        c.notify_write();
    }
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

/// Starts the worker off the main thread so neither Keychain (`StoreKey`), TLS/Security setup
/// (`reqwest`), nor SQLite ever run on the UI thread. Headless runs (snapshots, scripts) never
/// start it: they must not touch the network or the person's Keychain.
pub fn start(handle: AppHandle<AppState>) {
    let _ = std::thread::Builder::new().name("penmail-boot".into()).spawn(move || start_background(handle));
}

fn start_background(handle: AppHandle<AppState>) {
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
    let http = reqwest::Client::builder().timeout(Duration::from_secs(60)).build().unwrap_or_else(|_| reqwest::Client::new());
    let os_online = Arc::new(AtomicBool::new(true));
    let activity = ActivityHub::new(Arc::new(SystemPowerProbe), os_online.clone(), true);
    let dir = data_dir(flavor);
    // Load and cache the store key ONCE at startup off the main thread (eliminates Security
    // "should not be called on the main thread" runtime warnings and repeated Keychain lookups).
    let cached_key = StoreKey::load_or_create(secrets.as_ref(), "default").ok();
    if cfg!(debug_assertions)
        && let (Some(path), Some(key)) = (std::env::var_os("PENMAIL_STORE_KEY_OUT"), cached_key.as_ref())
    {
        let _ = std::fs::write(path, key.as_bytes());
    }
    let sink = crate::store_service::UiSink::from_handle(handle.clone());
    let store_service = cached_key.clone().and_then(|k| crate::store_service::StoreService::start(dir.clone(), k, sink));
    let ctx = Arc::new(Ctx {
        rt,
        handle,
        cloud,
        secrets,
        http,
        data_dir: dir,
        store_key: Mutex::new(cached_key),
        store_service,
        outbox: tokio::sync::Notify::new(),
        ops: tokio::sync::Notify::new(),
        snoozes: tokio::sync::Notify::new(),
        vault_kick: tokio::sync::Notify::new(),
        pairing_watch_active: AtomicBool::new(false),
        pairing_watch_notify: tokio::sync::Notify::new(),
        live: Default::default(),
        activity,
        backfill_paused: Arc::new(AtomicBool::new(false)),
        backfill_resume: Arc::new(tokio::sync::Notify::new()),
        add_microsoft_oauth: OAuthSlot::default(),
        reauth_microsoft_oauth: OAuthSlot::default(),
        add_google_oauth: OAuthSlot::default(),
        reauth_google_oauth: OAuthSlot::default(),
        sign_in_oauth: OAuthSlot::default(),
        os_online,
        send_retry_attempts: Mutex::new(HashMap::new()),
        shared_graph_sem: Arc::new(tokio::sync::Semaphore::new(4)),
        shared_first_sync_sem: Arc::new(tokio::sync::Semaphore::new(2)),
        shared_backfill_sem: Arc::new(tokio::sync::Semaphore::new(1)),
        allow_shared_oauth: OAuthSlot::default(),
        shared_probe_seq: AtomicU64::new(0),
        prefetch_sem: Arc::new(tokio::sync::Semaphore::new(1)),
        sync_ui_gate: QuietSyncGate::default(),
        gmail_drafts: GmailDraftMirror::default(),
    });
    if CTX.set(ctx.clone()).is_err() {
        return;
    }
    let c = ctx.clone();
    ctx.rt.spawn(async move { launch(c).await });
    // Install the crash panic hook off the UI thread: `device_info()` queries `scutil`,
    // `sysctl`, and `sw_vers`, which would otherwise stall `App::on_ready`.
    let crash_dir = ctx.data_dir.clone();
    ctx.rt.spawn_blocking(move || {
        let info = device_info();
        crate::crash::install(crash_dir, info.os, info.model);
    });
    // Debug builds: `PENMAIL_TEST_CRASH=1` panics the worker once, to test the reporter.
    if cfg!(debug_assertions) && std::env::var("PENMAIL_TEST_CRASH").is_ok_and(|v| v == "1") {
        ctx.rt.spawn(async {
            tokio::time::sleep(Duration::from_secs(3)).await;
            panic!("test crash for the reporter (sending as support@fernhill.example)");
        });
    }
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
    ctx.rt.spawn(async move { power_monitor(c).await });
    let c = ctx.clone();
    ctx.rt.spawn(async move { disk_monitor(c).await });
}

/// Pushes main-window focus changes into the worker's [`Activity`] state. Focus gain kicks all
/// accounts (inbox only), debounced to once per 5 s.
pub fn set_focus(focused: bool) {
    if let Some(c) = ctx() {
        c.activity.set_focus(focused);
    }
}

/// Pushes OS sleep/wake/lock/session transitions from Rune's `App::on_power` into the worker.
pub fn power(ev: rune::PowerEvent) {
    if let Some(c) = ctx() {
        c.activity.power(ev, c.rt.handle());
    }
}

/// Controls whether the fast 10 s device-pairing watcher is active (Settings -> Devices open or
/// an approval/unlock in progress).
pub fn set_pairing_watch_active(active: bool) {
    let Some(c) = ctx() else { return };
    if c.pairing_watch_active.swap(active, Ordering::AcqRel) != active {
        c.pairing_watch_notify.notify_one();
    }
}

/// Re-reads battery and Low Power Mode state on OS notifications and every 5 minutes.
async fn power_monitor(ctx: Arc<Ctx>) {
    let hub = ctx.activity.clone();
    let _observer = PowerStateObserver::start(move || hub.refresh_power());
    let mut tick = tokio::time::interval(POWER_POLL_INTERVAL);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tick.tick().await;
        ctx.activity.refresh_power();
    }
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
            ctx.notify_write();
            ctx.handle.update(move |s, _| s.snoozes_woke(woke));
            crate::sync::kick();
        }
        if woke_fu > 0 {
            ctx.notify_write();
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
            let mut touched_folders: Vec<MailboxId> = Vec::new();
            match provider(&ctx, account) {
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
                                    let target_provider = match provider(&ctx, dst) {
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
                    for (op, res) in mine.iter().zip(results.iter()) {
                        if let Ok(pm_sync::Applied::Done(Some(remote))) = res {
                            let dest = MailboxId::for_remote(&account.id, remote);
                            if !touched_folders.contains(&dest) {
                                touched_folders.push(dest);
                            }
                        } else if matches!(
                            op.action,
                            pm_core::MailAction::MoveTo { .. }
                                | pm_core::MailAction::MoveToRole { .. }
                                | pm_core::MailAction::Expunge
                                | pm_core::MailAction::Restore { .. }
                        ) && res.is_ok()
                            && !touched_folders.contains(&op.mailbox)
                        {
                            touched_folders.push(op.mailbox.clone());
                        }
                    }
                }
                Err(e) => results = mine.iter().map(|_| Err(pm_sync::Error::Other(e.to_string()))).collect(),
            }
            for dst in synced_targets {
                kick_or_sync_once(&ctx, dst, PassKind::AllSynced, state::SyncReason::Background, false);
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
                kick_or_sync_once(&ctx, account.clone(), PassKind::AllSynced, state::SyncReason::Background, false);
            } else if account.provider == ProviderKind::Gmail {
                // Gmail polls history.list (2 units) right after local actions (GOOGLE_VERIFICATION.md §4 rule 3).
                if let Some(ctrl) = ctx.activity.get_loop(&account.id) {
                    ctrl.request(PassKind::AllSynced, state::SyncReason::Background, false);
                }
            } else {
                // Local move/archive/delete: delta only the affected folder(s), not the inbox.
                for folder_id in touched_folders {
                    if let Some(ctrl) = ctx.activity.get_loop(&account.id) {
                        ctrl.request(PassKind::Folder(folder_id), state::SyncReason::Background, false);
                    }
                }
            }
            outcomes.extend(recorded);
        }
        if !outcomes.is_empty() {
            ctx.notify_write();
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

/// Opens the store on a background worker thread (never the UI thread).
/// Uses the store key cached once at startup off the main thread.
pub fn open_store(ctx: &Ctx) -> Option<Store> {
    #[cfg(all(debug_assertions, target_os = "macos"))]
    debug_assert!(objc2::MainThreadMarker::new().is_none(), "open_store must never run on the main thread");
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

struct LoadedPrefs {
    crash: bool,
    approve: bool,
    appearance: Option<crate::theme::Appearance>,
    density: crate::inbox_view::Density,
    preview: bool,
    collapsed: bool,
    merged: bool,
    recent: Vec<crate::search::RecentSearch>,
    saved: Vec<crate::search::SavedSearch>,
    undo_secs: u16,
    app_prefs: crate::settings::Prefs,
    keymap: crate::keys::Keymap,
    notify_prefs: Option<crate::macos::notify::NotifyPrefs>,
    muted: Vec<pm_core::ThreadId>,
    blocked: Vec<String>,
    ai_summary_prefs: HashMap<pm_core::ThreadId, crate::ai::SummaryThreadPref>,
}

#[derive(Default)]
struct LaunchBoot {
    has_session: bool,
    prefs: Option<LoadedPrefs>,
    cached_me: Option<crate::account::CachedMe>,
    onboarding: Option<crate::onboarding::Saved>,
    accounts: Vec<(Account, state::SyncReason)>,
    shared_parents: BTreeMap<AccountId, SharedParentMeta>,
    shared_collapsed: BTreeMap<AccountId, bool>,
    last_sync: Option<i64>,
}

/// Classification of the background `/v1/me` check run after local-first launch.
#[derive(Debug)]
pub(crate) enum LaunchMeOutcome {
    Ok(pm_cloud::Me),
    SignedOut,
    Offline,
}

/// Classifies `/v1/me` during background launch verification.
///
/// Only a definite 401 or server auth refusal signs this Mac out. Network errors, 5xx responses,
/// timeouts, decode errors (for example a captive portal), and transient errors keep the local
/// inbox open in offline mode.
pub(crate) fn classify_launch_me(res: pm_cloud::Result<pm_cloud::Me>) -> LaunchMeOutcome {
    match res {
        Ok(me) => LaunchMeOutcome::Ok(me),
        Err(pm_cloud::Error::SignedOut | pm_cloud::Error::DeviceLimit { .. }) => LaunchMeOutcome::SignedOut,
        Err(pm_cloud::Error::Api { status: 401, .. }) => LaunchMeOutcome::SignedOut,
        Err(pm_cloud::Error::Api { status: 403, code: Some(_), .. }) => LaunchMeOutcome::SignedOut,
        Err(_) => LaunchMeOutcome::Offline,
    }
}

fn apply_loaded_prefs(s: &mut AppState, tx: &mut rune::Tx, p: LoadedPrefs, saved_appearance: Option<crate::theme::Appearance>) {
    s.crash_reports = p.crash;
    s.approve_devices = p.approve;
    if let Some(a) = saved_appearance {
        s.appearance = a;
        tx.set_color_scheme(a.color_scheme());
    }
    s.inbox.density = p.density;
    s.inbox.show_preview = p.preview;
    s.inbox.sidebar_collapsed = p.collapsed;
    s.inbox.merged_mode = p.merged;
    s.search_ui.recent = p.recent;
    s.search_ui.saved = p.saved;
    s.undo_send_secs = p.undo_secs;
    s.prefs = p.app_prefs;
    s.set_keymap_loaded(p.keymap);
    if let Some(np) = p.notify_prefs {
        s.macos.notify = np;
    }
    s.macos.muted_threads = p.muted.into_iter().collect();
    s.macos.blocked_senders = p.blocked.into_iter().collect();
    s.ai.summary_prefs = p.ai_summary_prefs;
}

async fn has_session_async(ctx: &Arc<Ctx>) -> bool {
    let c = ctx.clone();
    tokio::task::spawn_blocking(move || c.cloud.has_session()).await.unwrap_or(false)
}

async fn verify_launch_session(ctx: Arc<Ctx>, boot_cached_me: Option<crate::account::CachedMe>) {
    let outcome = classify_launch_me(ctx.cloud.me().await);
    rune::marks::mark("penmail.me.verified");
    match outcome {
        LaunchMeOutcome::Ok(me) => {
            if !has_session_async(&ctx).await {
                return;
            }
            remember_me(&ctx, &me).await;
            let (c, user) = (ctx.clone(), me.user.id.clone());
            ctx.rt.spawn(async move { crate::sync::start(c, user).await });
            let now = crate::compose::now();
            ctx.handle.update(move |s, _| {
                if s.phase == Phase::Inbox {
                    s.set_me_at(me, now);
                }
            });
            let c = ctx.clone();
            ctx.rt.spawn(async move { daily(c, true).await });
        }
        LaunchMeOutcome::Offline => {
            if !has_session_async(&ctx).await {
                return;
            }
            let cached = match boot_cached_me {
                Some(cm) => Some(cm),
                None => cached_me(&ctx).await,
            };
            if let Some(cm) = &cached {
                let (c, user) = (ctx.clone(), cm.me.user.id.clone());
                ctx.rt.spawn(async move { crate::sync::start(c, user).await });
            }
            let now = crate::compose::now();
            ctx.handle.update(move |s, _| {
                if s.phase == Phase::Inbox && s.plan_refresh.last_live_check_at.is_none() {
                    s.working_offline(cached, now);
                }
            });
            let c = ctx.clone();
            ctx.rt.spawn(async move { daily(c, true).await });
        }
        LaunchMeOutcome::SignedOut => {
            let _ = ctx.cloud.forget().await;
            ctx.activity.abort_all_loops();
            crate::sync::forget(&ctx);
            ctx.handle.update_urgent(|s, _| {
                if s.phase == Phase::Inbox {
                    signed_out_elsewhere(s);
                }
            });
        }
    }
}

fn spawn_ai_probe(ctx: &Arc<Ctx>) {
    // Apple FoundationModels: macOS 26+ Apple silicon with Apple Intelligence on. Checked on
    // this Mac only (no network), off the launch critical path.
    let c = ctx.clone();
    ctx.rt.spawn(async move {
        let ai_avail = tokio::task::spawn_blocking(pm_ai::availability).await.unwrap_or(pm_ai::Availability::UnsupportedDevice);
        c.handle.update(move |s, _| {
            let ai_on = s.prefs.privacy.ai_summaries;
            s.set_ai_status(ai_avail, ai_on);
        });
    });
}

fn spawn_crash_upload(ctx: &Arc<Ctx>, crash_opt_in: bool) {
    // A crash report from the last run goes out only when the person opted in; it's deleted
    // either way. Never blocks the inbox from appearing.
    let c = ctx.clone();
    ctx.rt.spawn(async move {
        let dir = c.data_dir.clone();
        let crashed = tokio::task::spawn_blocking(move || crate::crash::take(&dir)).await.ok().flatten();
        if let Some(report) = crashed
            && crash_opt_in
            && let Ok(body) = serde_json::to_value(&report)
        {
            let _ = c.cloud.crash(&body).await;
        }
    });
}

async fn launch(ctx: Arc<Ctx>) {
    if offline_dev() {
        let store_ctx = ctx.clone();
        let (accounts, shared_parents, shared_collapsed, last_sync) = tokio::task::spawn_blocking(move || {
            let Some(s) = open_store(&store_ctx) else { return (Vec::new(), BTreeMap::new(), BTreeMap::new(), None) };
            let raw_accounts = s.accounts().unwrap_or_default();
            let (parents, collapsed) = load_shared_meta(&s, &raw_accounts);
            let last_sync = load_boot_last_sync(&s, !raw_accounts.is_empty());
            let accounts: Vec<(Account, state::SyncReason)> = raw_accounts
                .into_iter()
                .map(|a| {
                    let reason = if account_has_synced(&s, &a.id) { state::SyncReason::Background } else { state::SyncReason::Initial };
                    (a, reason)
                })
                .collect();
            (accounts, parents, collapsed, last_sync)
        })
        .await
        .unwrap_or_default();
        ctx.activity.seed_last_sync_persisted(last_sync);
        ctx.sync_ui_gate.seed_last_sync(last_sync);
        rune::marks::mark("penmail.launch.boot_read");
        let ui_accounts: Vec<Account> = accounts.iter().map(|(a, _)| a.clone()).collect();
        ctx.handle.update_urgent(move |s, _| {
            s.accounts = ui_accounts;
            s.bump_list_version();
            s.shared.parents = shared_parents;
            s.shared.sidebar_collapsed = shared_collapsed;
            apply_boot_last_sync(s, last_sync);
            s.phase = Phase::Inbox;
            s.request_snapshot(crate::store_service::Scope::ALL);
            rune::marks::mark("penmail.inbox.state");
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

    // One store open on a blocking thread reads session state, preferences, cached `/me`,
    // onboarding progress, and accounts so the inbox renders from disk before any network call.
    let c = ctx.clone();
    let boot = tokio::task::spawn_blocking(move || {
        let has_session = c.cloud.has_session();
        let Some(s) = open_store(&c) else {
            return LaunchBoot { has_session, ..LaunchBoot::default() };
        };
        let notify_prefs =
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
        let (app_prefs, keymap) = load_prefs(&s);
        let prefs = Some(LoadedPrefs {
            crash: s.kv(crate::account::keys::CRASH_REPORTS).ok().flatten().as_deref() == Some("true"),
            approve: s.kv(crate::account::keys::APPROVE_DEVICES).ok().flatten().as_deref() != Some("false"),
            appearance: s.kv(crate::account::keys::APPEARANCE).ok().flatten().and_then(|v| crate::theme::Appearance::parse(&v)),
            density: s
                .kv(crate::account::keys::DENSITY)
                .ok()
                .flatten()
                .as_deref()
                .map(crate::inbox_view::Density::parse)
                .unwrap_or_default(),
            preview: s.kv(crate::account::keys::PREVIEW).ok().flatten().as_deref() != Some("false"),
            collapsed: s.kv(crate::account::keys::SIDEBAR_COLLAPSED).ok().flatten().as_deref() == Some("true"),
            merged: s.kv(crate::account::keys::MERGED_CONVERSATIONS).ok().flatten().as_deref() == Some("true"),
            recent: crate::search::load_recent(&s),
            saved: crate::search::load_saved(&s),
            undo_secs: crate::compose::parse_undo_secs(s.kv(crate::account::keys::UNDO_SEND_SECS).ok().flatten().as_deref()),
            app_prefs,
            keymap,
            notify_prefs,
            muted,
            blocked,
            ai_summary_prefs: crate::ai::load_summary_prefs(&s),
        });
        let cached_me = s.kv_json::<crate::account::CachedMe>(crate::account::keys::ME).ok().flatten();
        let onboarding = Some(crate::onboarding::Saved::read(&s));
        let (accounts, shared_parents, shared_collapsed, last_sync) = if has_session {
            let raw_accounts = s.accounts().unwrap_or_default();
            let (parents, collapsed) = load_shared_meta(&s, &raw_accounts);
            let last_sync = load_boot_last_sync(&s, !raw_accounts.is_empty());
            let accounts: Vec<(Account, state::SyncReason)> = raw_accounts
                .into_iter()
                .map(|a| {
                    let reason = if account_has_synced(&s, &a.id) { state::SyncReason::Background } else { state::SyncReason::Initial };
                    (a, reason)
                })
                .collect();
            (accounts, parents, collapsed, last_sync)
        } else {
            (Vec::new(), BTreeMap::new(), BTreeMap::new(), None)
        };
        LaunchBoot { has_session, prefs, cached_me, onboarding, accounts, shared_parents, shared_collapsed, last_sync }
    })
    .await
    .unwrap_or_default();
    rune::marks::mark("penmail.launch.boot_read");

    let crash_opt_in = boot.prefs.as_ref().is_some_and(|p| p.crash);
    let saved_appearance = if crate::theme::cli_appearance().is_none() { boot.prefs.as_ref().and_then(|p| p.appearance) } else { None };
    if let Some(a) = saved_appearance {
        ctx.handle.set_color_scheme(a.color_scheme());
    }

    if boot.has_session {
        // Local data first: show the inbox from disk immediately, then verify `/v1/me` in the
        // background (signing out only on a definite 401/refusal).
        let prefs = boot.prefs;
        let cached_for_ui = boot.cached_me.clone();
        let onboarding = boot.onboarding;
        let ui_accounts: Vec<Account> = boot.accounts.iter().map(|(a, _)| a.clone()).collect();
        let shared_parents = boot.shared_parents;
        let shared_collapsed = boot.shared_collapsed;
        let last_sync = boot.last_sync;
        ctx.activity.seed_last_sync_persisted(last_sync);
        ctx.sync_ui_gate.seed_last_sync(last_sync);
        ctx.handle.update_urgent(move |s, tx| {
            if let Some(p) = prefs {
                apply_loaded_prefs(s, tx, p, saved_appearance);
            }
            if let Some(cm) = cached_for_ui {
                s.plan_refresh.cached_at = Some(cm.at);
                if s.me.is_none() {
                    s.me = Some(cm.me);
                }
            }
            s.accounts = ui_accounts;
            s.bump_list_version();
            s.shared.parents = shared_parents;
            s.shared.sidebar_collapsed = shared_collapsed;
            apply_boot_last_sync(s, last_sync);
            s.phase = Phase::Inbox;
            if let Some(saved) = &onboarding {
                crate::onboarding::apply(s, saved);
            }
            s.request_snapshot(crate::store_service::Scope::ALL);
            s.maybe_start_briefing();
            rune::marks::mark("penmail.inbox.state");
        });
        for (a, reason) in boot.accounts {
            spawn_account(&ctx, a, reason);
        }
        spawn_ai_probe(&ctx);
        spawn_crash_upload(&ctx, crash_opt_in);
        let c = ctx.clone();
        let cached_for_bg = boot.cached_me;
        ctx.rt.spawn(async move { verify_launch_session(c, cached_for_bg).await });
        return;
    }

    let prefs = boot.prefs;
    ctx.handle.update_urgent(move |s, tx| {
        if let Some(p) = prefs {
            apply_loaded_prefs(s, tx, p, saved_appearance);
        }
        s.phase = Phase::Welcome;
    });
    spawn_ai_probe(&ctx);
    spawn_crash_upload(&ctx, crash_opt_in);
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
                let c_ob = c.clone();
                let (ui_accounts, shared_parents, shared_collapsed, saved_onboarding) = tokio::task::spawn_blocking(move || {
                    let Some(s) = open_store(&c_ob) else { return (Vec::new(), BTreeMap::new(), BTreeMap::new(), None) };
                    let accts = s.accounts().unwrap_or_default();
                    let (parents, collapsed) = load_shared_meta(&s, &accts);
                    (accts, parents, collapsed, Some(crate::onboarding::Saved::read(&s)))
                })
                .await
                .unwrap_or_default();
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
                    s.accounts = ui_accounts;
                    s.bump_list_version();
                    s.shared.parents = shared_parents;
                    s.shared.sidebar_collapsed = shared_collapsed;
                    s.phase = Phase::Inbox;
                    if let Some(saved) = &saved_onboarding {
                        crate::onboarding::apply(s, saved);
                    }
                    s.request_snapshot(crate::store_service::Scope::ALL);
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
                let (shared_parents, shared_collapsed) = load_shared_meta(&store, &accounts);
                c.handle.update(move |s, _| {
                    let prev_parents = std::mem::take(&mut s.shared.parents);
                    for (pid, mut meta) in shared_parents {
                        if let Some(prev) = prev_parents.get(&pid)
                            && !meta.has_shared_scopes
                            && matches!(prev.consent, SharedConsentState::Waiting { .. } | SharedConsentState::NeedsAdmin { .. })
                        {
                            meta.consent = prev.consent.clone();
                        }
                        s.shared.parents.insert(pid, meta);
                    }
                    s.shared.sidebar_collapsed = shared_collapsed;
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
            set_pairing_watch_active(true);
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
    ctx.activity.remove_loop(&id);
    pm_sync::invalidate_token_source(&id);
    pm_sync::invalidate_folder_cache(&id);
    let c = ctx.clone();
    ctx.rt.spawn(async move {
        let c_read = c.clone();
        let id_read = id.clone();
        let (acct, child_ids, google_refresh) = tokio::task::spawn_blocking(move || {
            let Some(store) = open_store(&c_read) else { return (None, Vec::new(), None) };
            let all_accounts = store.accounts().unwrap_or_default();
            let acct = all_accounts.iter().find(|a| a.id == id_read).cloned();
            let child_ids: Vec<AccountId> =
                all_accounts.iter().filter(|a| a.parent.as_ref() == Some(&id_read)).map(|a| a.id.clone()).collect();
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
            (acct, child_ids, refresh)
        })
        .await
        .unwrap_or((None, Vec::new(), None));

        c.sync_ui_gate.clear_error(&id);
        for cid in &child_ids {
            c.activity.remove_loop(cid);
            c.sync_ui_gate.clear_error(cid);
            pm_sync::invalidate_folder_cache(cid);
        }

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
            // Remove Keychain credentials only for top-level accounts (shared children have none).
            if let Some(a) = &acct
                && !a.is_shared()
            {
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
            let _ = store.delete_kv(&crate::shared::keys::graph_scopes(&id));
            let _ = store.delete_kv(&crate::shared::keys::graph_tenant(&id));
            let _ = store.delete_kv(&crate::shared::keys::dismissed_suggestions(&id));
            let _ = store.delete_kv(&crate::shared::keys::banner_dismissed(&id));
            for cid in &child_ids {
                let _ = store.delete_kv_prefix(&format!("acct.{cid}."));
            }
            Some(res)
        })
        .await
        .ok()
        .flatten();

        let Some(deleted) = deleted else { return };
        match deleted {
            Ok(()) => {
                c.notify_write();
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
                    s.request_snapshot(crate::store_service::Scope::ALL);
                    s.notice = Some((notice, false));
                });
                settings_opened(crate::settings::Section::Accounts);
            }
            Err(e) => {
                c.handle.update(move |s, _| {
                    s.request_snapshot(crate::store_service::Scope::ALL);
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
            c.notify_write();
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
            c.notify_write();
            crate::sync::kick();
            c.handle.update(|s, _| s.request_snapshot(crate::store_service::Scope::ALL));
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
            c.notify_write();
            let acct_id = identity.account.clone();
            let ids = s.identities(&acct_id).unwrap_or_default();
            c.handle.update(move |s, _| {
                s.account_identities.insert(acct_id, ids);
            });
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
            c.notify_write();
            let ids = s.identities(&account).unwrap_or_default();
            let acct_id = account.clone();
            c.handle.update(move |s, _| {
                s.account_identities.insert(acct_id, ids);
            });
            crate::sync::kick();
            settings_opened(crate::settings::Section::AccountDetail);
        }
    });
}

/// Triggers a one-shot user-initiated sync for one account (Settings -> Account detail "Sync now").
pub fn sync_account_now(id: AccountId) {
    let Some(ctx) = ctx() else { return };
    if let Some(ctrl) = ctx.activity.get_loop(&id) {
        ctrl.request(PassKind::WithFolderList, state::SyncReason::User, true);
        return;
    }
    let c = ctx.clone();
    ctx.rt.spawn(async move {
        let c2 = c.clone();
        let id2 = id.clone();
        let acct = tokio::task::spawn_blocking(move || open_store(&c2).and_then(|s| s.account(&id2).ok())).await.ok().flatten();
        if let Some(account) = acct {
            run_one_shot_sync(&c, &account, PassKind::WithFolderList, state::SyncReason::User).await;
        } else {
            c.handle.update(move |s, _| s.finish_sync(&id, state::SyncReason::User));
        }
    });
}

/// Triggers a one-shot user-initiated sync across every connected mailbox (Settings -> Accounts "Sync all").
#[allow(dead_code)]
pub fn sync_all_accounts() {
    check_all_accounts();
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
    check_all_accounts();
}

/// Triggers an immediate user-initiated sync pass for one account by id.
pub fn sync_account_id(id: AccountId) {
    sync_account_now(id);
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
            c.notify_write();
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
            c.notify_write();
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
            c.notify_write();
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
            c.notify_write();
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
            c.notify_write();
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
            c.notify_write();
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
                let _ = s.delete_kv(crate::account::keys::LAST_SYNC_AT);
                let _ = s.delete_kv(crate::vault::keys::LOCAL);
            })
        })
        .await;
        c.activity.clear_last_sync_persisted();
        c.sync_ui_gate.clear();
        c.handle.update(|s, _| {
            s.me = None;
            s.offline = None;
            s.last_sync = None;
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
        let existing = c.existing(ProviderKind::Imap, &new.email, None).await;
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
                parent: None,
                send_mode: pm_core::SendMode::Unknown,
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
                c.notify_write();
                let ui_account = account.clone();
                let key = crate::rules::mailbox_key(&account);
                let choice = new.choice;
                c.handle.update(move |s, tx| {
                    if let Some(ch) = choice {
                        s.prefs.account_prefs_mut(&key).provider_choice = Some(ch);
                    }
                    mailbox_added(s, tx, ui_account);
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
            let existing = c.existing(ProviderKind::Resend, &new.email, None).await;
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
                    parent: None,
                    send_mode: pm_core::SendMode::Unknown,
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
                c.notify_write();
                let ui_account = account.clone();
                let key = crate::rules::mailbox_key(&account);
                c.handle.update(move |s, tx| {
                    s.prefs.account_prefs_mut(&key).provider_choice = Some(crate::state::ProviderChoice::Resend);
                    mailbox_added(s, tx, ui_account);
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
    /// Microsoft tenant blocks user consent for the requested scope ("Need admin approval").
    AdminApprovalRequired {
        account_id: Option<AccountId>,
        admin_url: String,
    },
    CancelledLocally,
    CancelledInBrowser,
    TimedOut,
    Failed(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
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
    Microsoft { attempt: pm_sync::graph::oauth::Attempt, scopes: String },
    Google { client: pm_sync::gmail::oauth::GoogleClient, attempt: pm_sync::gmail::oauth::Attempt },
}

impl OAuthAttempt {
    fn url(&self) -> &str {
        match self {
            Self::Microsoft { attempt, .. } => &attempt.url,
            Self::Google { attempt, .. } => &attempt.url,
        }
    }

    fn accept_redirect(&self, query: &str) -> pm_sync::Result<pm_sync::oauth_loopback::RedirectOutcome> {
        match self {
            Self::Microsoft { attempt, .. } => attempt.accept_redirect(query),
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
    /// For Microsoft: space-separated granted scopes (preserving `.Shared` scopes on reconnect).
    graph_scopes: Option<String>,
    /// For Microsoft: tenant id (`tid`) decoded from `id_token`.
    graph_tenant: Option<String>,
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
    graph_scopes: Option<String>,
) -> Result<(pm_sync::oauth_loopback::Loopback, OAuthAttempt), String> {
    match provider {
        OAuthProvider::Microsoft => {
            let lb = pm_sync::graph::oauth::Loopback::bind().await.map_err(|e| e.to_string())?;
            let exchange_scopes = graph_scopes.filter(|s| !s.trim().is_empty()).unwrap_or_else(|| pm_sync::graph::oauth::SCOPES.to_owned());
            let auth_scopes = if consent { pm_sync::graph::oauth::with_imap_scope(&exchange_scopes) } else { exchange_scopes.clone() };
            let attempt = pm_sync::graph::oauth::Attempt::new(&lb.redirect_uri, hint, &auth_scopes).map_err(|e| e.to_string())?;
            Ok((lb, OAuthAttempt::Microsoft { attempt, scopes: exchange_scopes }))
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
        OAuthAttempt::Microsoft { attempt, scopes } => {
            let tokens = match pm_sync::graph::oauth::exchange(http, &pm_sync::graph::oauth::token_url(), attempt, code, scopes).await {
                Ok(t) => t,
                Err(e) => return OAuthOutcome::Failed(e.to_string()),
            };
            let granted_scopes = {
                let s = tokens.scope_string();
                if s.is_empty() { scopes.clone() } else { s }
            };
            let tenant = tokens.tenant.clone();
            let Some(refresh) = tokens.refresh else {
                return OAuthOutcome::Failed("Microsoft didn't return a refresh token".into());
            };
            OAuthOutcome::Done(ExchangedOAuth {
                access: tokens.access,
                refresh,
                id_token: None,
                gmail_settings_basic: false,
                graph_scopes: Some(granted_scopes),
                graph_tenant: tenant,
            })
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
            OAuthOutcome::Done(ExchangedOAuth {
                access: tokens.access,
                refresh,
                id_token: tokens.id_token,
                gmail_settings_basic,
                graph_scopes: None,
                graph_tenant: None,
            })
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

        let outcome: OAuthOutcome<(Account, Option<SharedParentMeta>)> = async {
            let hint = match &mode {
                OAuthMode::Add { login_hint } => login_hint.as_deref(),
                OAuthMode::Reauth { account } => Some(account.email.as_str()),
            };
            let graph_scopes = match (provider, &mode) {
                (OAuthProvider::Microsoft, OAuthMode::Reauth { account }) => {
                    let c_sc = c.clone();
                    let aid_sc = account.id.clone();
                    tokio::task::spawn_blocking(move || {
                        open_store(&c_sc).and_then(|s| s.kv(&crate::shared::keys::graph_scopes(&aid_sc)).ok().flatten())
                    })
                    .await
                    .ok()
                    .flatten()
                }
                _ => None,
            };
            let (lb, attempt) = match oauth_begin_attempt(provider, hint, consent, graph_scopes).await {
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
                Ok(RedirectOutcome::AdminApprovalRequired(_)) => {
                    let admin_url = pm_sync::graph::oauth::imap_admin_consent_url();
                    let account_id = match &mode {
                        OAuthMode::Reauth { account } => {
                            let c2 = c.clone();
                            let aid = account.id.clone();
                            let now = crate::compose::now();
                            let _ = tokio::task::spawn_blocking(move || {
                                if let Some(store) = open_store(&c2) {
                                    let _ = store.set_account_push_state(&aid, Some(&pm_core::PushState::AdminApproval), Some(now));
                                    c2.notify_write();
                                }
                            })
                            .await;
                            Some(account.id.clone())
                        }
                        OAuthMode::Add { .. } => None,
                    };
                    return OAuthOutcome::AdminApprovalRequired { account_id, admin_url };
                }
                Err(e) => return OAuthOutcome::Failed(e.to_string()),
            };
            let http = reqwest::Client::new();
            let exchanged = match oauth_exchange(&http, &attempt, &code).await {
                OAuthOutcome::Done(t) => t,
                OAuthOutcome::ConsentNeeded(m) => return OAuthOutcome::ConsentNeeded(m),
                OAuthOutcome::MissingModifyScope(m) => return OAuthOutcome::MissingModifyScope(m),
                OAuthOutcome::AdminApprovalRequired { account_id, admin_url } => {
                    return OAuthOutcome::AdminApprovalRequired { account_id, admin_url };
                }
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
                    let existing = c.existing(provider_kind, &identified.email, None).await;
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
                    let graph_scopes = exchanged.graph_scopes;
                    let graph_tenant = exchanged.graph_tenant;
                    match tokio::task::spawn_blocking(move || -> Result<(Account, Option<SharedParentMeta>), String> {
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
                            parent: None,
                            send_mode: SendMode::Unknown,
                        };
                        c2.secrets
                            .set(&account.credential_service(), &account.email, refresh.as_bytes(), Scope::Device)
                            .map_err(|e| e.to_string())?;
                        store.upsert_account(&account).map_err(|e| e.to_string())?;
                        let shared_meta = if provider == OAuthProvider::Microsoft {
                            let granted = graph_scopes.unwrap_or_else(|| pm_sync::graph::oauth::SCOPES.to_owned());
                            let _ = store.set_kv(&crate::shared::keys::graph_scopes(&account.id), &granted);
                            if let Some(tid) = &graph_tenant {
                                let _ = store.set_kv(&crate::shared::keys::graph_tenant(&account.id), tid);
                            }
                            pm_sync::invalidate_token_source(&account.id);
                            let is_work = match graph_tenant.as_deref() {
                                Some(tid) => pm_sync::graph::oauth::is_work_or_school(Some(tid)),
                                None => crate::provider::product_name(&account, None) == "Microsoft 365",
                            };
                            let has_shared = pm_sync::graph::oauth::has_shared_scopes(&granted);
                            Some(SharedParentMeta {
                                is_work_or_school: is_work,
                                tenant: graph_tenant,
                                has_shared_scopes: has_shared,
                                consent: if has_shared { SharedConsentState::Granted } else { SharedConsentState::NotConsented },
                                banner_dismissed: false,
                            })
                        } else {
                            None
                        };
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
                        Ok((account, shared_meta))
                    })
                    .await
                    {
                        Ok(Ok(pair)) => OAuthOutcome::Done(pair),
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
                    let graph_scopes = exchanged.graph_scopes;
                    let graph_tenant = exchanged.graph_tenant;
                    let now = crate::compose::now();
                    match tokio::task::spawn_blocking(move || -> Result<(Account, Option<SharedParentMeta>), String> {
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
                        let shared_meta = if provider == OAuthProvider::Microsoft {
                            pm_sync::invalidate_token_source(&account.id);
                            let granted = graph_scopes.unwrap_or_else(|| pm_sync::graph::oauth::SCOPES.to_owned());
                            let _ = store.set_kv(&crate::shared::keys::graph_scopes(&account.id), &granted);
                            if let Some(tid) = &graph_tenant {
                                let _ = store.set_kv(&crate::shared::keys::graph_tenant(&account.id), tid);
                            }
                            let stored_tenant =
                                graph_tenant.or_else(|| store.kv(&crate::shared::keys::graph_tenant(&account.id)).ok().flatten());
                            let banner_dismissed =
                                store.kv(&crate::shared::keys::banner_dismissed(&account.id)).ok().flatten().as_deref() == Some("true");
                            let is_work = match stored_tenant.as_deref() {
                                Some(tid) => pm_sync::graph::oauth::is_work_or_school(Some(tid)),
                                None => crate::provider::product_name(&account, None) == "Microsoft 365",
                            };
                            let has_shared = pm_sync::graph::oauth::has_shared_scopes(&granted);
                            Some(SharedParentMeta {
                                is_work_or_school: is_work,
                                tenant: stored_tenant,
                                has_shared_scopes: has_shared,
                                consent: if has_shared { SharedConsentState::Granted } else { SharedConsentState::NotConsented },
                                banner_dismissed,
                            })
                        } else {
                            None
                        };
                        if let Some(sub) = &identified.google_sub {
                            let _ = store.set_kv(&pm_sync::gmail::oauth::sub_kv_key(&account.id), sub);
                            let _ = store.set_kv(
                                &pm_sync::gmail::oauth::rules_scope_kv_key(&account.id),
                                if gmail_settings_basic { "yes" } else { "no" },
                            );
                        }
                        if matches!(provider, OAuthProvider::Microsoft) {
                            // Clear any prior needs_consent / admin_approval state so the restarted
                            // account loop immediately probes the Exchange Online doorbell.
                            let _ = store.set_account_push_state(&account.id, None, None);
                        }
                        let _ = store.requeue_account_drafts(&account.id, now);
                        if provider == OAuthProvider::Microsoft
                            && let Ok(all) = store.accounts()
                        {
                            for child in all.iter().filter(|a| a.parent.as_ref() == Some(&account.id)) {
                                let _ = store.requeue_account_drafts(&child.id, now);
                            }
                        }
                        Ok((account, shared_meta))
                    })
                    .await
                    {
                        Ok(Ok(pair)) => OAuthOutcome::Done(pair),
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
            OAuthOutcome::Done((account, shared_meta)) => {
                c.notify_write();
                let id = account.id.clone();
                if is_reauth {
                    c.sync_ui_gate.clear_error(&id);
                    c.handle.update(move |s, _| {
                        if let Some(meta) = shared_meta {
                            s.shared.parents.insert(id.clone(), meta);
                        }
                        if matches!(provider, OAuthProvider::Microsoft) {
                            s.set_push_state(&id, None);
                        }
                        s.reauth_succeeded_for_seq(seq, &id);
                    });
                    c.outbox.notify_one();
                    let children: Vec<Account> = if provider == OAuthProvider::Microsoft {
                        let c2 = c.clone();
                        let pid = account.id.clone();
                        tokio::task::spawn_blocking(move || {
                            open_store(&c2)
                                .and_then(|s| s.accounts().ok())
                                .map(|all| all.into_iter().filter(|a| a.parent.as_ref() == Some(&pid)).collect())
                                .unwrap_or_default()
                        })
                        .await
                        .unwrap_or_default()
                    } else {
                        Vec::new()
                    };
                    spawn_account_after_auth(&c, account).await;
                    for child in children {
                        spawn_account_after_auth(&c, child).await;
                    }
                    crate::rules::refresh(false, false);
                } else {
                    let ui_account = account.clone();
                    let key = crate::rules::mailbox_key(&account);
                    c.handle.update(move |s, tx| {
                        if !s.add.is_active_oauth(seq) {
                            return;
                        }
                        if let Some(meta) = shared_meta {
                            s.shared.parents.insert(id.clone(), meta);
                        }
                        s.prefs.account_prefs_mut(&key).provider_choice = Some(provider_choice);
                        mailbox_added(s, tx, ui_account);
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
            OAuthOutcome::AdminApprovalRequired { account_id, admin_url } => {
                c.handle.update(move |s, _| {
                    if let Some(id) = account_id {
                        s.reauth_admin_approval_for_seq(seq, &id, admin_url);
                    } else {
                        s.add.fail_oauth(seq, "Your organisation requires an admin to approve this permission.".into());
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

    /// Plan-limit batch check for adding `count` shared mailboxes (option A: 1 : 1).
    /// Returns `(fits, overflow, used, limit)`: Penmail adds `fits` mailboxes and opens the
    /// plan-limit sheet for the remaining `overflow` mailboxes.
    async fn mailbox_allowed_batch(self: &Arc<Self>, count: usize) -> Result<(usize, usize, u32, Option<u32>), String> {
        if count == 0 || offline_dev() {
            return Ok((count, 0, self.handle_count().await, None));
        }
        let used = self.handle_count().await;
        let limit = match self.cloud.check_mailbox_limit(used + count as u32).await {
            Ok(check) if check.allowed => return Ok((count, 0, used, check.limit)),
            Ok(check) => check.limit.unwrap_or(used),
            Err(pm_cloud::Error::Network(_)) => {
                let now = crate::compose::now();
                match cached_me(self).await {
                    Some(c) if c.usable(now) => match c.me.plan_limits.mailboxes {
                        Some(l) if used + count as u32 > l => l,
                        l => return Ok((count, 0, used, l)),
                    },
                    _ => return Err("Penmail couldn't reach Pentelic to check your plan. Try again when you're online.".into()),
                }
            }
            Err(_) => return Ok((count, 0, used, None)),
        };
        let batch = crate::shared::plan_batch(used, Some(limit), count);
        Ok((batch.fits, batch.overflow, used, Some(limit)))
    }

    /// The account already in the store for this provider, address, and parent link.
    async fn existing(self: &Arc<Self>, provider: ProviderKind, email: &str, parent: Option<&AccountId>) -> Option<Account> {
        let (c, email, parent) = (self.clone(), email.to_lowercase(), parent.cloned());
        tokio::task::spawn_blocking(move || {
            open_store(&c)?
                .accounts()
                .ok()?
                .into_iter()
                .find(|a| a.provider == provider && a.email.to_lowercase() == email && a.parent == parent)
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
fn mailbox_added(s: &mut AppState, tx: &mut rune::Tx, account: Account) {
    let id = account.id.clone();
    if let Some(slot) = s.accounts.iter_mut().find(|a| a.id == id) {
        *slot = account;
    } else {
        s.accounts.push(account);
    }
    s.bump_list_version();
    s.add = state::AddAccount::default();
    s.sheet = None;
    s.request_snapshot(crate::store_service::Scope::ALL);
    s.start_sync(&id, state::SyncReason::Initial);
    // `prov-*`: the new mailbox's row plays the connected moment.
    s.fx.connected = Some((id.clone(), s.fx.seq + 1));
    s.fx.next();
    tx.animated();
    crate::onboarding::added(s, Some(&id));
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

/// Whether this Mac has the mailbox's password or token (for a shared mailbox, checks its parent).
pub fn has_credentials(c: &Ctx, a: &Account, all: &[Account]) -> bool {
    let Some(auth) = a.auth_account(all) else { return false };
    let user = match (&auth.provider, &auth.imap) {
        (ProviderKind::Imap, Some(im)) => im.username.clone(),
        _ => auth.email.clone(),
    };
    c.secrets.get(&auth.credential_service(), &user, Scope::Device).ok().flatten().is_some()
}
/// Provider-neutral fresh-mail rule (§6.4):
/// a message in an Inbox delta is fresh iff:
/// 1. The mailbox already completed its first sync (`sync_token.is_some()` or `uid_next.is_some()`,
///    read BEFORE `store_delta` runs);
/// 2. Its `MessageId` (or UID for IMAP) was not already stored before this delta;
/// 3. `date >= now - 24 h` (prevents 410/404 resyncs or old moved-in mail from flooding banners).
pub(crate) fn detect_fresh_inbox_messages(
    store: &Store,
    mailbox: &Mailbox,
    delta: &pm_sync::Delta,
    now_unix: i64,
) -> pm_sync::Result<Vec<pm_core::MessageMeta>> {
    if mailbox.role != MailboxRole::Inbox || delta.messages.is_empty() {
        return Ok(Vec::new());
    }
    let first_sync_done = store.sync_token(&mailbox.id)?.is_some() || store.sync_state(&mailbox.id)?.uid_next.is_some();
    if !first_sync_done {
        return Ok(Vec::new());
    }
    let cutoff = now_unix - 86_400;
    let has_imap_uids = delta.messages.iter().any(|m| m.uid > 0);
    let known_uids: HashSet<u32> = if has_imap_uids { store.uids(&mailbox.id)?.into_iter().collect() } else { HashSet::new() };
    let ids: Vec<pm_core::MessageId> = delta.messages.iter().map(|m| m.id.clone()).collect();
    let existing = store.existing_ids(&ids)?;
    Ok(delta
        .messages
        .iter()
        .filter(|m| {
            let is_new = if m.uid > 0 { !known_uids.contains(&m.uid) } else { !existing.contains(&m.id) };
            is_new && m.date >= cutoff
        })
        .cloned()
        .collect())
}

#[derive(Default)]
pub(crate) struct AccountLoopState {
    pub cached_mailboxes: Vec<Mailbox>,
    pub mem_tokens: HashMap<MailboxId, String>,
    pub persisted_tokens: HashMap<MailboxId, Option<String>>,
    pub last_token_persist: HashMap<MailboxId, tokio::time::Instant>,
    pub known_inbox_uid_next: Option<u32>,
    pub had_error: bool,
    pub backpressure_mult: u32,
    pub push_state: Option<pm_core::PushState>,
    pub push_checked_at: Option<i64>,
    /// True once background body prefetch has caught up since the last inbox change or wakeup.
    pub prefetch_up_to_date: bool,
}

impl AccountLoopState {
    fn new() -> Self {
        Self { backpressure_mult: 1, ..Self::default() }
    }

    async fn prime_from_store(&mut self, account: &Account, env: &AccountLoopEnv) {
        let open = env.open_store.clone();
        let aid = account.id.clone();
        let loaded = tokio::task::spawn_blocking(move || {
            let store = open()?;
            let boxes = store.mailboxes(&aid).ok()?;
            let synced: Vec<Mailbox> = boxes.into_iter().filter(|m| synced_role(m.role)).collect();
            let mut tokens = HashMap::new();
            let mut inbox_uid_next = None;
            for m in &synced {
                let tok = store.sync_token(&m.id).ok().flatten();
                tokens.insert(m.id.clone(), tok);
                if m.role == MailboxRole::Inbox {
                    inbox_uid_next = store.sync_state(&m.id).ok().and_then(|st| st.uid_next);
                }
            }
            let (push_state, push_checked_at) = store.account_push_state(&aid).ok().unwrap_or((None, None));
            Some((synced, tokens, inbox_uid_next, push_state, push_checked_at))
        })
        .await
        .ok()
        .flatten();
        if let Some((synced, tokens, inbox_uid_next, push_state, push_checked_at)) = loaded {
            let now = tokio::time::Instant::now();
            self.cached_mailboxes = synced;
            for (id, tok) in tokens {
                if let Some(ref t) = tok {
                    self.mem_tokens.insert(id.clone(), t.clone());
                    self.last_token_persist.insert(id.clone(), now);
                }
                self.persisted_tokens.insert(id, tok);
            }
            self.known_inbox_uid_next = inbox_uid_next;
            self.push_state = push_state;
            self.push_checked_at = push_checked_at;
        }
    }
}

enum DoorbellStatusEvent {
    Healthy { after_drop: bool },
    Dropped,
    Unavailable(pm_sync::graph::doorbell::UnavailableReason),
}

struct DoorbellGuard(Option<tokio::task::AbortHandle>);

impl DoorbellGuard {
    fn clear(&mut self) {
        if let Some(h) = self.0.take() {
            h.abort();
        }
    }

    fn set(&mut self, handle: tokio::task::AbortHandle) {
        self.clear();
        self.0 = Some(handle);
    }

    fn is_running(&self) -> bool {
        self.0.is_some()
    }
}

impl Drop for DoorbellGuard {
    fn drop(&mut self) {
        self.clear();
    }
}

async fn run_doorbell_supervisor(
    doorbell: pm_sync::graph::doorbell::Doorbell,
    ring_tx: tokio::sync::mpsc::Sender<()>,
    event_tx: tokio::sync::mpsc::UnboundedSender<DoorbellStatusEvent>,
    ctrl: Arc<AccountControl>,
    mut activity_rx: tokio::sync::watch::Receiver<Activity>,
) {
    use pm_sync::graph::doorbell::DoorbellEnd;

    #[cfg(test)]
    struct DoorbellExitGuard(Arc<AccountControl>);
    #[cfg(test)]
    impl Drop for DoorbellExitGuard {
        fn drop(&mut self) {
            self.0.set_doorbell_stopped();
        }
    }
    #[cfg(test)]
    let _exit_guard = DoorbellExitGuard(ctrl.clone());

    #[cfg(test)]
    let doorbell = {
        let ctrl_obs = ctrl.clone();
        doorbell.with_wait_observer(move |st| match st {
            pm_sync::graph::doorbell::DoorbellWaitState::Busy => ctrl_obs.set_doorbell_busy(),
            pm_sync::graph::doorbell::DoorbellWaitState::Parked(t) => ctrl_obs.set_doorbell_parked(t),
        })
    };

    let mut stop_rx = ctrl.subscribe_stop_push();
    let mut backoff = DOORBELL_BACKOFF_MIN;
    let mut after_drop = false;

    let send_ev = |ev: DoorbellStatusEvent| {
        #[cfg(test)]
        ctrl.inc_doorbell_events();
        if event_tx.send(ev).is_err() {
            #[cfg(test)]
            ctrl.dec_doorbell_events();
        }
    };

    loop {
        if *activity_rx.borrow() == Activity::Asleep {
            #[cfg(test)]
            ctrl.set_doorbell_parked(None);
            if activity_rx.changed().await.is_err() {
                return;
            }
            #[cfg(test)]
            ctrl.set_doorbell_busy();
            after_drop = true;
            continue;
        }

        let _ = stop_rx.borrow_and_update();
        let ready_flag = Arc::new(AtomicBool::new(false));
        let ready_flag_cb = ready_flag.clone();
        let ev_ready = event_tx.clone();
        #[cfg(test)]
        let ctrl_ready = ctrl.clone();
        let was_after_drop = after_drop;
        let on_ready = move || {
            ready_flag_cb.store(true, Ordering::Release);
            #[cfg(test)]
            ctrl_ready.inc_doorbell_events();
            if ev_ready.send(DoorbellStatusEvent::Healthy { after_drop: was_after_drop }).is_err() {
                #[cfg(test)]
                ctrl_ready.dec_doorbell_events();
            }
        };

        let mut stop_watch = stop_rx.clone();
        let mut act_watch = activity_rx.clone();
        let stop_fut = async move {
            tokio::select! {
                _ = stop_watch.changed() => {}
                _ = async {
                    while act_watch.changed().await.is_ok() {
                        if *act_watch.borrow() == Activity::Asleep {
                            return;
                        }
                    }
                } => {}
            }
        };

        let end = doorbell.run_with_ready_callback(ring_tx.clone(), stop_fut, Some(on_ready)).await;
        if ready_flag.load(Ordering::Acquire) {
            backoff = DOORBELL_BACKOFF_MIN;
        }

        match end {
            DoorbellEnd::Stopped => {
                send_ev(DoorbellStatusEvent::Dropped);
                if *activity_rx.borrow() == Activity::Asleep {
                    after_drop = true;
                } else {
                    backoff = DOORBELL_BACKOFF_MIN;
                    after_drop = false;
                }
            }
            DoorbellEnd::Dropped(_) => {
                send_ev(DoorbellStatusEvent::Dropped);
                after_drop = true;
                let wait = backoff;
                backoff = (backoff * 2).min(DOORBELL_BACKOFF_MAX);
                let backoff_deadline = tokio::time::Instant::now() + wait;
                #[cfg(test)]
                ctrl.set_doorbell_parked(Some(backoff_deadline));
                tokio::select! {
                    () = tokio::time::sleep_until(backoff_deadline) => {}
                    res = stop_rx.changed() => {
                        if res.is_err() {
                            return;
                        }
                        backoff = DOORBELL_BACKOFF_MIN;
                    }
                    res = activity_rx.changed() => {
                        if res.is_err() {
                            return;
                        }
                    }
                }
                #[cfg(test)]
                ctrl.set_doorbell_busy();
            }
            DoorbellEnd::Unavailable(reason) => {
                send_ev(DoorbellStatusEvent::Unavailable(reason));
                return;
            }
            DoorbellEnd::TokenExpiring => {
                backoff = DOORBELL_BACKOFF_MIN;
                after_drop = false;
            }
        }
    }
}

async fn persist_push_state(env: &AccountLoopEnv, account_id: &AccountId, state: Option<pm_core::PushState>, checked_at: Option<i64>) {
    let open = env.open_store.clone();
    let aid = account_id.clone();
    let st_store = state.clone();
    let _ = tokio::task::spawn_blocking(move || {
        if let Some(store) = open() {
            let _ = store.set_account_push_state(&aid, st_store.as_ref(), checked_at);
        }
    })
    .await;
    env.ui.set_push_state(account_id, state);
}

async fn sleep_opt(deadline: Option<tokio::time::Instant>) {
    match deadline {
        Some(t) => tokio::time::sleep_until(t).await,
        None => std::future::pending::<()>().await,
    }
}

fn next_deadline(
    provider: ProviderKind,
    has_push: bool,
    act: Activity,
    scope: SyncScope,
    backpressure_mult: u32,
    base_from: tokio::time::Instant,
) -> Option<tokio::time::Instant> {
    let mut d = interval(provider, has_push, act, scope)?;
    if scope == SyncScope::InboxOnly && backpressure_mult > 1 {
        d = d.saturating_mul(backpressure_mult).min(MAX_BACKPRESSURE_INTERVAL);
    }
    Some(base_from + jittered(d))
}

fn build_account_provider(c: &Ctx, account: &Account) -> pm_sync::Result<AccountProvider> {
    match account.provider {
        ProviderKind::Imap => {
            let p = imap_provider(c, account).ok_or(pm_sync::Error::NoCredentials)?;
            Ok(AccountProvider::Imap(Arc::new(p)))
        }
        ProviderKind::Graph if !account.is_shared() => {
            // Goes through SM's process-wide parent TokenSource so the parent, its shared
            // children, and the Exchange Online doorbell share one single-flight token cache.
            let p = graph_provider(c, account)?;
            Ok(AccountProvider::Graph(Arc::new(p)))
        }
        ProviderKind::Gmail => {
            let p = gmail_provider(c, account)?;
            Ok(AccountProvider::Gmail(Arc::new(p)))
        }
        _ => {
            let p = provider(c, account)?;
            Ok(AccountProvider::Generic(Arc::from(p)))
        }
    }
}

/// Refreshes Gmail `settings.sendAs.list` (1 unit) on connect and at most once an hour, keeping
/// entries strictly in device-only `kv` under `acct.{id}.gmail.sendas` (never the vault).
pub(crate) async fn maybe_refresh_gmail_send_as(gmail: &pm_sync::gmail::GmailProvider, account: &Account, env: &AccountLoopEnv) {
    let open = env.open_store.clone();
    let aid = account.id.clone();
    let last_fetched = tokio::task::spawn_blocking(move || {
        open()?.kv(&pm_sync::gmail::sendas_fetched_at_kv_key(&aid)).ok().flatten().and_then(|s| s.trim().parse::<i64>().ok())
    })
    .await
    .ok()
    .flatten();
    let now = (env.now_unix)();
    let Ok(Some(aliases)) = gmail.refresh_send_as_if_stale(last_fetched, now).await else {
        return;
    };
    let Ok(serialized) = serde_json::to_string(&aliases) else {
        return;
    };
    let open = env.open_store.clone();
    let aid = account.id.clone();
    let saved = tokio::task::spawn_blocking(move || {
        let store = open()?;
        store.set_kv(&pm_sync::gmail::sendas_kv_key(&aid), &serialized).ok()?;
        store.set_kv(&pm_sync::gmail::sendas_fetched_at_kv_key(&aid), &now.to_string()).ok()?;
        Some(())
    })
    .await
    .ok()
    .flatten()
    .is_some();
    if saved {
        env.ui.send_as_refreshed();
    }
}

fn prod_loop_env(c: &Arc<Ctx>, account: &Account) -> AccountLoopEnv {
    let c_store = c.clone();
    let c_prov = c.clone();
    let acct_prov = account.clone();
    let is_shared = account.is_shared();
    // One read-only Exchange Online doorbell per Microsoft parent mailbox only. Shared children
    // keep I1's cadence and never open their own IMAP IDLE connection.
    let doorbell_factory: Option<DoorbellFactory> = if account.provider == ProviderKind::Graph && !is_shared {
        let email = account.email.clone();
        Some(Arc::new(move |g: &pm_sync::graph::GraphProvider| pm_sync::graph::doorbell::Doorbell::new(email.clone(), g.tokens().clone())))
    } else {
        None
    };
    AccountLoopEnv {
        open_store: Arc::new(move || open_store(&c_store)),
        provider_factory: Arc::new(move || build_account_provider(&c_prov, &acct_prov)),
        doorbell_factory,
        hub: c.activity.clone(),
        ui: Arc::new(ProdUiSink { ctx: c.clone() }),
        backfill_paused: c.backfill_paused.clone(),
        backfill_resume: c.backfill_resume.clone(),
        run_initial_pass: true,
        spawn_backfill: true,
        now_unix: Arc::new(crate::compose::now),
        shared_graph_sem: is_shared.then(|| c.shared_graph_sem.clone()),
        shared_first_sync_sem: is_shared.then(|| c.shared_first_sync_sem.clone()),
        shared_backfill_sem: is_shared.then(|| c.shared_backfill_sem.clone()),
        initial_stagger: if is_shared { crate::shared::stagger_offset(&account.id, Duration::from_secs(60)) } else { Duration::ZERO },
        prefetch_sem: Some(c.prefetch_sem.clone()),
    }
}

/// Syncs an account now (with `first_reason`), then keeps one serial activity-tiered sync/IDLE
/// loop running quietly in the background (`SyncReason::Background`). Shared mailboxes run in the
/// same loop with startup stagger, shared-Graph concurrency cap (4), and the parent's token source.
pub fn spawn_account(ctx: &Arc<Ctx>, account: Account, first_reason: state::SyncReason) {
    let acct_id = account.id.clone();
    let ctrl = AccountControl::new();
    let env = prod_loop_env(ctx, &account);
    let ctrl_loop = ctrl.clone();
    let jh = ctx.rt.spawn(async move {
        run_account_loop(account, first_reason, env, ctrl_loop).await;
    });
    ctrl.add_task(jh.abort_handle());
    ctx.activity.register_loop(acct_id, ctrl);
}

#[cfg(test)]
fn earliest_deadline(timers: &[Option<tokio::time::Instant>]) -> Option<tokio::time::Instant> {
    timers.iter().copied().flatten().min()
}

/// Serial per-account loop: one long-lived provider (rebuilt only after an `Auth` or `Consent` error),
/// activity-tiered timers, focus/wake/path/⌘R kicks, IMAP IDLE with `stop_push` + `UIDNEXT` race
/// check, Exchange Online read-only doorbell for non-shared Graph parent accounts, shared-mailbox
/// stagger and 4-concurrent Graph cap, and backfill that yields on `sync_gate`.
pub(crate) async fn run_account_loop(account: Account, first_reason: state::SyncReason, env: AccountLoopEnv, ctrl: Arc<AccountControl>) {
    #[cfg(test)]
    struct ExitGuard<'a>(&'a AccountControl);
    #[cfg(test)]
    impl Drop for ExitGuard<'_> {
        fn drop(&mut self) {
            self.0.set_exited();
        }
    }
    #[cfg(test)]
    let _exit_guard = ExitGuard(&ctrl);

    let mut backoff = Duration::from_secs(5);
    let mut no_access_failures: u32 = 0;
    let mut backfilled = false;
    let mut loop_state = AccountLoopState::new();
    loop_state.prime_from_store(&account, &env).await;

    let mut provider: Option<AccountProvider> = None;
    let mut has_push = account.provider == ProviderKind::Imap;
    let mut activity_rx = env.hub.subscribe();
    let mut stop_rx = ctrl.subscribe_stop_push();

    // Stagger already-synced shared mailboxes at startup so many team mailboxes do not poll in the
    // same second; explicit initial/user passes start immediately.
    if env.run_initial_pass && first_reason == state::SyncReason::Background && !env.initial_stagger.is_zero() {
        let stagger_deadline = tokio::time::Instant::now() + env.initial_stagger;
        #[cfg(test)]
        ctrl.set_parked(Some(stagger_deadline));
        tokio::select! {
            () = tokio::time::sleep_until(stagger_deadline) => {}
            () = ctrl.kick.notified() => {}
        }
        #[cfg(test)]
        ctrl.set_busy();
    }

    let (ring_tx, mut ring_rx) = tokio::sync::mpsc::channel::<()>(1);
    #[cfg(test)]
    ctrl.set_ring_probe(ring_tx.clone());
    let (doorbell_ev_tx, mut doorbell_ev_rx) = tokio::sync::mpsc::unbounded_channel::<DoorbellStatusEvent>();
    let mut doorbell_guard = DoorbellGuard(None);
    let mut pending_ring_pass = false;
    let mut ring_retry_at: Option<tokio::time::Instant> = None;

    let now = tokio::time::Instant::now();
    let mut doorbell_retry_at: Option<tokio::time::Instant> = match (&loop_state.push_state, loop_state.push_checked_at) {
        (Some(pm_core::PushState::ImapDisabled | pm_core::PushState::AdminApproval | pm_core::PushState::Error(_)), Some(checked)) => {
            let age = ((env.now_unix)() - checked).max(0) as u64;
            let total = DOORBELL_UNAVAILABLE_RETRY.as_secs();
            if age < total { Some(now + Duration::from_secs(total - age)) } else { None }
        }
        _ => None,
    };

    let act = *activity_rx.borrow_and_update();
    let mut last_folders_at = now;
    let mut next_inbox = next_deadline(account.provider, has_push, act, SyncScope::InboxOnly, loop_state.backpressure_mult, now);
    let mut next_slow = next_deadline(account.provider, has_push, act, SyncScope::AllSynced, 1, now);
    let mut next_folders = next_deadline(account.provider, has_push, act, SyncScope::WithFolderList, 1, now);

    if env.run_initial_pass && !ctrl.has_pending() {
        let initial_kind = if first_reason == state::SyncReason::Initial
            || first_reason == state::SyncReason::User
            || loop_state.cached_mailboxes.is_empty()
        {
            PassKind::WithFolderList
        } else {
            PassKind::InboxOnly
        };
        ctrl.request(initial_kind, first_reason, false);
    }

    loop {
        // 0. Drain any queued doorbell status updates so `has_push` and `push_state` stay current.
        while let Ok(ev) = doorbell_ev_rx.try_recv() {
            let cur_act = *activity_rx.borrow();
            apply_doorbell_event(
                ev,
                &account,
                &env,
                &ctrl,
                &mut loop_state,
                &mut has_push,
                &mut doorbell_guard,
                &mut doorbell_retry_at,
                &mut next_inbox,
                cur_act,
            )
            .await;
        }

        // 0b. Ensure Graph doorbell supervisor is running whenever eligible (parent mailbox only).
        if account.provider == ProviderKind::Graph
            && !account.is_shared()
            && let Some(ref factory) = env.doorbell_factory
            && !doorbell_guard.is_running()
            && *activity_rx.borrow() != Activity::Asleep
            && loop_state.push_state != Some(pm_core::PushState::NeedsConsent)
            && doorbell_retry_at.is_none_or(|t| tokio::time::Instant::now() >= t)
        {
            if provider.is_none()
                && let Ok(p) = (env.provider_factory)()
            {
                provider = Some(p);
            }
            if let Some(graph) = provider.as_ref().and_then(AccountProvider::as_graph) {
                let doorbell = factory(graph);
                doorbell_retry_at = None;
                #[cfg(test)]
                ctrl.set_doorbell_busy();
                let jh = tokio::spawn(run_doorbell_supervisor(
                    doorbell,
                    ring_tx.clone(),
                    doorbell_ev_tx.clone(),
                    ctrl.clone(),
                    env.hub.subscribe(),
                ));
                doorbell_guard.set(jh.abort_handle());
            }
        }

        // 1. Drain any pending pass request (initial, timer tick, kick, ring, IDLE change, ⌘R).
        if let Some((pass_kind, pass_reason)) = ctrl.take_pending() {
            let from_ring = if pass_kind == PassKind::InboxOnly && pending_ring_pass {
                pending_ring_pass = false;
                true
            } else {
                false
            };
            // ⌘R ("Check all") retries an unavailable doorbell immediately (parent mailbox only).
            if account.provider == ProviderKind::Graph
                && !account.is_shared()
                && pass_kind == PassKind::WithFolderList
                && pass_reason == state::SyncReason::User
                && !doorbell_guard.is_running()
                && loop_state.push_state != Some(pm_core::PushState::NeedsConsent)
            {
                doorbell_retry_at = None;
            }
            let built = match provider.as_ref() {
                Some(_) => Ok(()),
                None => match (env.provider_factory)() {
                    Ok(p) => {
                        provider = Some(p);
                        Ok(())
                    }
                    Err(e) => Err(e),
                },
            };
            let pass_res = match built {
                Ok(()) => {
                    let Some(p) = provider.as_ref() else { return };
                    let p_dyn = p.as_provider();
                    run_sync_pass_with_ring(
                        &account,
                        p_dyn.as_ref(),
                        pass_kind.clone(),
                        pass_reason,
                        from_ring,
                        &mut loop_state,
                        &env,
                        &ctrl.sync_gate,
                    )
                    .await
                }
                Err(e) => Err(e),
            };

            // Pick up any doorbell status that arrived while the pass was in flight.
            while let Ok(ev) = doorbell_ev_rx.try_recv() {
                let cur_act = *activity_rx.borrow();
                apply_doorbell_event(
                    ev,
                    &account,
                    &env,
                    &ctrl,
                    &mut loop_state,
                    &mut has_push,
                    &mut doorbell_guard,
                    &mut doorbell_retry_at,
                    &mut next_inbox,
                    cur_act,
                )
                .await;
            }

            let now = tokio::time::Instant::now();
            match pass_res {
                Ok(changed) => {
                    backoff = Duration::from_secs(5);
                    no_access_failures = 0;
                    if from_ring && !changed {
                        // Graph index can lag Exchange store briefly after an IDLE ring: retry once after 2 s.
                        ring_retry_at = Some(now + RING_EMPTY_RETRY_DELAY);
                    }
                    let act = *activity_rx.borrow_and_update();
                    match pass_kind {
                        PassKind::WithFolderList => {
                            last_folders_at = now;
                            next_folders = next_deadline(account.provider, has_push, act, SyncScope::WithFolderList, 1, now);
                            next_slow = next_deadline(account.provider, has_push, act, SyncScope::AllSynced, 1, now);
                            next_inbox =
                                next_deadline(account.provider, has_push, act, SyncScope::InboxOnly, loop_state.backpressure_mult, now);
                        }
                        PassKind::AllSynced => {
                            next_slow = next_deadline(account.provider, has_push, act, SyncScope::AllSynced, 1, now);
                            next_inbox =
                                next_deadline(account.provider, has_push, act, SyncScope::InboxOnly, loop_state.backpressure_mult, now);
                        }
                        PassKind::SlowTier => {
                            next_slow = next_deadline(account.provider, has_push, act, SyncScope::AllSynced, 1, now);
                        }
                        PassKind::InboxOnly => {
                            next_inbox =
                                next_deadline(account.provider, has_push, act, SyncScope::InboxOnly, loop_state.backpressure_mult, now);
                        }
                        PassKind::Folder(_) => {}
                    }
                    if account.provider == ProviderKind::Gmail
                        && (pass_kind == PassKind::WithFolderList || pass_reason == state::SyncReason::Initial)
                        && let Some(gmail) = provider.as_ref().and_then(AccountProvider::as_gmail)
                    {
                        maybe_refresh_gmail_send_as(gmail, &account, &env).await;
                    }
                    if env.spawn_backfill && !backfilled {
                        backfilled = true;
                        if let Some(p) = provider.as_ref() {
                            let bf_provider = p.as_provider();
                            let bf_account = account.clone();
                            let bf_env = env.clone();
                            let bf_ctrl = ctrl.clone();
                            let bf_reason = if pass_reason == state::SyncReason::Initial {
                                state::SyncReason::Backfill
                            } else {
                                state::SyncReason::Background
                            };
                            let bf = tokio::spawn(async move {
                                run_backfill(bf_account, bf_provider, bf_env, bf_ctrl, bf_reason).await;
                            });
                            ctrl.add_task(bf.abort_handle());
                        }
                    }
                }
                Err(e) => {
                    loop_state.had_error = true;
                    // If this mailbox was removed while syncing, exit quietly.
                    let open = env.open_store.clone();
                    let check_id = account.id.clone();
                    let exists =
                        tokio::task::spawn_blocking(move || open().is_some_and(|s| s.account(&check_id).is_ok())).await.unwrap_or(false);
                    if !exists {
                        return;
                    }
                    let kind = e.classify();
                    let is_auth = matches!(kind, pm_sync::ErrorKind::Auth { .. });
                    let is_consent = matches!(kind, pm_sync::ErrorKind::Consent { .. });
                    let is_no_access = matches!(kind, pm_sync::ErrorKind::NoAccess { .. } | pm_sync::ErrorKind::NotFound { .. });
                    let pause = is_auth || is_consent || matches!(kind, pm_sync::ErrorKind::TlsCertChanged { .. });
                    if is_auth || is_consent {
                        // Rebuild provider (and doorbell) only after an auth or consent error.
                        doorbell_guard.clear();
                        has_push = account.provider == ProviderKind::Imap;
                        provider = None;
                    }
                    // A 401/invalid_grant on a Graph parent (or child sharing its token) pauses
                    // the parent AND its shared children. A 403 on a shared mailbox is NoAccess,
                    // never Auth, so it never pauses the parent.
                    if is_auth && account.provider == ProviderKind::Graph {
                        let parent_id = account.parent.clone().unwrap_or_else(|| account.id.clone());
                        let open = env.open_store.clone();
                        let pid = parent_id.clone();
                        let child_ids: Vec<AccountId> = tokio::task::spawn_blocking(move || {
                            open()
                                .and_then(|s| s.accounts().ok())
                                .map(|all| all.into_iter().filter(|a| a.parent.as_ref() == Some(&pid)).map(|a| a.id).collect())
                                .unwrap_or_default()
                        })
                        .await
                        .unwrap_or_default();
                        for cid in child_ids {
                            if cid != account.id {
                                env.hub.remove_loop(&cid);
                            }
                        }
                        if account.is_shared() {
                            env.hub.remove_loop(&parent_id);
                        }
                    }
                    let retry_wait = match &kind {
                        pm_sync::ErrorKind::RateLimited { retry_after_secs, .. } => Duration::from_secs((*retry_after_secs).max(5)),
                        pm_sync::ErrorKind::NoAccess { .. } | pm_sync::ErrorKind::NotFound { .. } => {
                            no_access_failures = no_access_failures.saturating_add(1);
                            crate::shared::no_access_retry_delay(no_access_failures)
                        }
                        _ => backoff,
                    };
                    env.ui.record_sync_error(&account, &e, Some(retry_wait.as_secs()));
                    if pause {
                        // Stop hammering the server until the user reconnects, trusts the cert, or allows shared access.
                        return;
                    }
                    if is_no_access {
                        // Shared mailbox 403/404: retry on the 6 h / 24 h schedule unless the user
                        // explicitly requests a manual retry (ignore passive focus kicks).
                        let deadline = tokio::time::Instant::now() + retry_wait;
                        loop {
                            #[cfg(test)]
                            ctrl.set_parked(Some(deadline));
                            tokio::select! {
                                () = tokio::time::sleep_until(deadline) => {
                                    #[cfg(test)]
                                    ctrl.set_busy();
                                    if *activity_rx.borrow() != Activity::Asleep {
                                        ctrl.request(pass_kind.clone(), state::SyncReason::Background, false);
                                    }
                                    break;
                                }
                                () = ctrl.kick.notified() => {
                                    #[cfg(test)]
                                    ctrl.set_busy();
                                    if let Some((k, r)) = ctrl.take_pending()
                                        && matches!(r, state::SyncReason::User | state::SyncReason::Initial)
                                    {
                                        ctrl.request(k, r, false);
                                        break;
                                    }
                                }
                            }
                        }
                        continue;
                    }
                    let retry_deadline = tokio::time::Instant::now() + retry_wait;
                    #[cfg(test)]
                    ctrl.set_parked(Some(retry_deadline));
                    tokio::select! {
                        () = tokio::time::sleep_until(retry_deadline) => {}
                        () = ctrl.kick.notified() => {}
                        _ = activity_rx.changed() => {}
                    }
                    #[cfg(test)]
                    ctrl.set_busy();
                    backoff = (backoff * 2).min(Duration::from_secs(300));
                    if !ctrl.has_pending() && *activity_rx.borrow() != Activity::Asleep {
                        ctrl.request(pass_kind, state::SyncReason::Background, false);
                    }
                    continue;
                }
            }
            continue;
        }

        // 2. While asleep: no timers and no push sockets; wait until awake (still draining
        //    doorbell status events such as Dropped from WillSleep).
        if *activity_rx.borrow() == Activity::Asleep {
            while ring_rx.try_recv().is_ok() {}
            #[cfg(test)]
            ctrl.set_parked(None);
            tokio::select! {
                res = activity_rx.changed() => {
                    #[cfg(test)]
                    ctrl.set_busy();
                    if res.is_err() {
                        return;
                    }
                    let act = *activity_rx.borrow_and_update();
                    let now = tokio::time::Instant::now();
                    next_inbox = next_deadline(account.provider, has_push, act, SyncScope::InboxOnly, loop_state.backpressure_mult, now);
                    next_slow = next_deadline(account.provider, has_push, act, SyncScope::AllSynced, 1, now);
                    next_folders = if act == Activity::Asleep {
                        None
                    } else {
                        next_deadline(account.provider, has_push, act, SyncScope::WithFolderList, 1, last_folders_at)
                            .map(|t| t.max(now + Duration::from_secs(60)))
                    };
                }
                Some(ev) = doorbell_ev_rx.recv() => {
                    #[cfg(test)]
                    ctrl.set_busy();
                    let cur_act = *activity_rx.borrow();
                    apply_doorbell_event(
                        ev,
                        &account,
                        &env,
                        &ctrl,
                        &mut loop_state,
                        &mut has_push,
                        &mut doorbell_guard,
                        &mut doorbell_retry_at,
                        &mut next_inbox,
                        cur_act,
                    )
                    .await;
                }
            }
            continue;
        }

        // 3. IMAP push path: hold IDLE on INBOX while slow/folder timers and stop_push are wired.
        if account.provider == ProviderKind::Imap {
            if provider.is_none() {
                match (env.provider_factory)() {
                    Ok(p) => provider = Some(p),
                    Err(e) => {
                        env.ui.record_sync_error(&account, &e, None);
                        return;
                    }
                }
            }
            let Some(imap) = provider.as_ref().and_then(AccountProvider::as_imap).cloned() else { return };
            // Snapshot stop_push generation before checking pending/asleep so no wake or path
            // change can slip in between the check and entering IDLE.
            let _ = stop_rx.borrow_and_update();
            if *activity_rx.borrow() == Activity::Asleep || ctrl.has_pending() {
                continue;
            }
            let known_uid_next = loop_state.known_inbox_uid_next;
            let mut stop_watch = stop_rx.clone();
            let mut act_watch = activity_rx.clone();
            let stop_fut = async move {
                tokio::select! {
                    _ = stop_watch.changed() => {}
                    () = sleep_opt(next_slow) => {}
                    () = sleep_opt(next_folders) => {}
                    _ = async {
                        while act_watch.changed().await.is_ok() {
                            if *act_watch.borrow() == Activity::Asleep {
                                return;
                            }
                        }
                    } => {}
                }
            };
            match imap.idle(stop_fut, known_uid_next).await {
                Ok(pm_sync::Change::MailboxChanged | pm_sync::Change::Ring) => {
                    crate::latency::record_ring(&account.id);
                    pending_ring_pass = true;
                    ctrl.request(PassKind::InboxOnly, state::SyncReason::Background, false);
                }
                Ok(pm_sync::Change::Timeout) | Err(pm_sync::Error::Timeout(_)) => {}
                Ok(pm_sync::Change::Stopped) => {
                    let now = tokio::time::Instant::now();
                    if next_folders.is_some_and(|t| now >= t) {
                        ctrl.request(PassKind::WithFolderList, state::SyncReason::Background, false);
                    } else if next_slow.is_some_and(|t| now >= t) {
                        ctrl.request(PassKind::SlowTier, state::SyncReason::Background, false);
                    }
                }
                Err(e) => {
                    let kind = e.classify();
                    if matches!(kind, pm_sync::ErrorKind::Auth { .. } | pm_sync::ErrorKind::TlsCertChanged { .. }) {
                        env.ui.record_sync_error(&account, &e, None);
                        return;
                    }
                    tokio::select! {
                        () = tokio::time::sleep(backoff) => {}
                        () = ctrl.kick.notified() => {}
                        _ = activity_rx.changed() => {}
                    }
                    backoff = (backoff * 2).min(Duration::from_secs(300));
                }
            }
            if activity_rx.has_changed().unwrap_or(false) {
                let act = *activity_rx.borrow_and_update();
                let now = tokio::time::Instant::now();
                next_slow = next_deadline(account.provider, has_push, act, SyncScope::AllSynced, 1, now);
                next_folders = if act == Activity::Asleep {
                    None
                } else {
                    next_deadline(account.provider, has_push, act, SyncScope::WithFolderList, 1, last_folders_at)
                        .map(|t| t.max(now + Duration::from_secs(60)))
                };
            }
            continue;
        }

        // 4. Polling + Graph doorbell path (parent Graph doorbell, shared Graph mailboxes, Resend, Gmail):
        //    select over doorbell rings/events, tier timers, kick, and activity.
        #[cfg(test)]
        ctrl.set_parked(earliest_deadline(&[ring_retry_at, doorbell_retry_at, next_inbox, next_slow, next_folders]));
        tokio::select! {
            () = ctrl.kick.notified() => {}
            Some(()) = ring_rx.recv() => {
                crate::latency::record_ring(&account.id);
                ring_retry_at = None;
                pending_ring_pass = true;
                ctrl.request(PassKind::InboxOnly, state::SyncReason::Background, false);
            }
            Some(ev) = doorbell_ev_rx.recv() => {
                #[cfg(test)]
                ctrl.set_busy();
                let cur_act = *activity_rx.borrow();
                apply_doorbell_event(
                    ev,
                    &account,
                    &env,
                    &ctrl,
                    &mut loop_state,
                    &mut has_push,
                    &mut doorbell_guard,
                    &mut doorbell_retry_at,
                    &mut next_inbox,
                    cur_act,
                )
                .await;
            }
            () = sleep_opt(ring_retry_at) => {
                ring_retry_at = None;
                ctrl.request(PassKind::InboxOnly, state::SyncReason::Background, false);
            }
            () = sleep_opt(doorbell_retry_at) => {
                doorbell_retry_at = None;
            }
            () = sleep_opt(next_inbox) => {
                ctrl.request(PassKind::InboxOnly, state::SyncReason::Background, false);
            }
            () = sleep_opt(next_slow) => {
                ctrl.request(PassKind::SlowTier, state::SyncReason::Background, false);
            }
            () = sleep_opt(next_folders) => {
                ctrl.request(PassKind::WithFolderList, state::SyncReason::Background, false);
            }
            res = activity_rx.changed() => {
                if res.is_err() {
                    return;
                }
                let act = *activity_rx.borrow_and_update();
                let now = tokio::time::Instant::now();
                next_inbox = next_deadline(account.provider, has_push, act, SyncScope::InboxOnly, loop_state.backpressure_mult, now);
                next_slow = next_deadline(account.provider, has_push, act, SyncScope::AllSynced, 1, now);
                next_folders = if act == Activity::Asleep {
                    None
                } else {
                    next_deadline(account.provider, has_push, act, SyncScope::WithFolderList, 1, last_folders_at)
                        .map(|t| t.max(now + Duration::from_secs(60)))
                };
            }
        }
        #[cfg(test)]
        ctrl.set_busy();
    }
}

#[allow(clippy::too_many_arguments)]
async fn apply_doorbell_event(
    ev: DoorbellStatusEvent,
    account: &Account,
    env: &AccountLoopEnv,
    ctrl: &AccountControl,
    loop_state: &mut AccountLoopState,
    has_push: &mut bool,
    doorbell_guard: &mut DoorbellGuard,
    doorbell_retry_at: &mut Option<tokio::time::Instant>,
    next_inbox: &mut Option<tokio::time::Instant>,
    act: Activity,
) {
    use pm_sync::graph::doorbell::UnavailableReason;

    let now_inst = tokio::time::Instant::now();
    let now_unix = (env.now_unix)();
    match ev {
        DoorbellStatusEvent::Healthy { after_drop } => {
            *has_push = true;
            *doorbell_retry_at = None;
            if loop_state.push_state != Some(pm_core::PushState::On) {
                loop_state.push_state = Some(pm_core::PushState::On);
                loop_state.push_checked_at = Some(now_unix);
                persist_push_state(env, &account.id, Some(pm_core::PushState::On), Some(now_unix)).await;
            }
            *next_inbox = next_deadline(account.provider, true, act, SyncScope::InboxOnly, loop_state.backpressure_mult, now_inst);
            if after_drop {
                // One gap-covering inbox delta after reconnecting from BYE/EOF/sleep.
                ctrl.request(PassKind::InboxOnly, state::SyncReason::Background, false);
            }
        }
        DoorbellStatusEvent::Dropped => {
            *has_push = false;
            *next_inbox = next_deadline(account.provider, false, act, SyncScope::InboxOnly, loop_state.backpressure_mult, now_inst);
        }
        DoorbellStatusEvent::Unavailable(reason) => {
            doorbell_guard.clear();
            *has_push = false;
            let (state, retry_daily) = match reason {
                UnavailableReason::ImapDisabled => (pm_core::PushState::ImapDisabled, true),
                UnavailableReason::NoConsent => (pm_core::PushState::NeedsConsent, false),
                UnavailableReason::AdminApproval => (pm_core::PushState::AdminApproval, true),
                UnavailableReason::Other(msg) => (pm_core::PushState::Error(msg), true),
            };
            loop_state.push_state = Some(state.clone());
            loop_state.push_checked_at = Some(now_unix);
            persist_push_state(env, &account.id, Some(state), Some(now_unix)).await;
            *doorbell_retry_at = if retry_daily { Some(now_inst + DOORBELL_UNAVAILABLE_RETRY) } else { None };
            *next_inbox = next_deadline(account.provider, false, act, SyncScope::InboxOnly, loop_state.backpressure_mult, now_inst);
        }
    }
    #[cfg(test)]
    ctrl.dec_doorbell_events();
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

async fn refresh_folders(
    account: &Account,
    provider: &dyn pm_sync::Provider,
    loop_state: &mut AccountLoopState,
    env: &AccountLoopEnv,
) -> pm_sync::Result<bool> {
    let boxes = provider.list_mailboxes().await?;
    let wanted: Vec<Mailbox> = boxes.iter().filter(|m| synced_role(m.role)).cloned().collect();
    let prev_ids: HashSet<&MailboxId> = loop_state.cached_mailboxes.iter().map(|m| &m.id).collect();
    let next_ids: HashSet<&MailboxId> = wanted.iter().map(|m| &m.id).collect();
    let folders_changed = prev_ids != next_ids;

    let open = env.open_store.clone();
    let b2 = boxes.clone();
    let aid = account.id.clone();
    let persisted = tokio::task::spawn_blocking(move || -> pm_sync::Result<HashMap<MailboxId, Option<String>>> {
        let store = open().ok_or_else(|| pm_sync::Error::Other("couldn't open the local store".into()))?;
        for m in &b2 {
            store.upsert_mailbox(m)?;
        }
        let ids: Vec<_> = b2.iter().map(|m| m.id.clone()).collect();
        store.retain_mailboxes(&aid, &ids)?;
        let mut map = HashMap::new();
        for m in b2.iter().filter(|m| synced_role(m.role)) {
            map.insert(m.id.clone(), store.sync_token(&m.id)?);
        }
        Ok(map)
    })
    .await
    .map_err(|e| pm_sync::Error::Other(e.to_string()))??;
    loop_state.cached_mailboxes = wanted;
    for (id, tok) in persisted {
        if let Some(ref t) = tok {
            loop_state.mem_tokens.entry(id.clone()).or_insert_with(|| t.clone());
        }
        loop_state.persisted_tokens.insert(id, tok);
    }
    Ok(folders_changed)
}

async fn build_delta_requests(
    account: &Account,
    targets: &[Mailbox],
    loop_state: &AccountLoopState,
    env: &AccountLoopEnv,
) -> pm_sync::Result<Vec<pm_sync::DeltaRequest>> {
    // Fast path for token providers (Graph, Resend, Gmail): when every target already has an
    // in-memory delta token, build requests without opening SQLCipher on disk.
    let token_provider = matches!(account.provider, ProviderKind::Graph | ProviderKind::Resend | ProviderKind::Gmail);
    if token_provider && targets.iter().all(|m| loop_state.mem_tokens.contains_key(&m.id)) {
        return Ok(targets
            .iter()
            .map(|m| pm_sync::DeltaRequest {
                mailbox: m.clone(),
                state: pm_store::SyncState::default(),
                lowest_uid: None,
                token: loop_state.mem_tokens.get(&m.id).cloned(),
                oldest_date: None,
                oldest_remote_id: None,
            })
            .collect());
    }
    let open = env.open_store.clone();
    let t2 = targets.to_vec();
    let mut reqs = tokio::task::spawn_blocking(move || -> pm_sync::Result<Vec<pm_sync::DeltaRequest>> {
        let store = open().ok_or_else(|| pm_sync::Error::Other("couldn't open the local store".into()))?;
        t2.iter().map(|m| pm_sync::delta_request(&store, m)).collect()
    })
    .await
    .map_err(|e| pm_sync::Error::Other(e.to_string()))??;
    for r in &mut reqs {
        if let Some(mem) = loop_state.mem_tokens.get(&r.mailbox.id)
            && r.token.is_some()
        {
            r.token = Some(mem.clone());
        }
    }
    Ok(reqs)
}

async fn fetch_deltas_for(
    account: &Account,
    provider: &dyn pm_sync::Provider,
    reqs: &[pm_sync::DeltaRequest],
) -> pm_sync::Result<Vec<pm_sync::Delta>> {
    if reqs.is_empty() {
        return Ok(Vec::new());
    }
    if reqs.len() == 1 {
        return Ok(vec![provider.sync_inbox(&reqs[0], SYNC_LIMIT).await?]);
    }
    // For Graph with Inbox + non-inbox folders, run Inbox first and fold non-inbox into $batch.
    if account.provider == ProviderKind::Graph
        && let Some(inbox_idx) = reqs.iter().position(|r| r.mailbox.role == MailboxRole::Inbox)
    {
        let inbox_delta = provider.sync_inbox(&reqs[inbox_idx], SYNC_LIMIT).await?;
        let others: Vec<pm_sync::DeltaRequest> = reqs.iter().enumerate().filter(|&(i, _)| i != inbox_idx).map(|(_, r)| r.clone()).collect();
        let other_deltas = if others.is_empty() { Vec::new() } else { provider.sync_deltas(&others, SYNC_LIMIT).await? };
        let mut out = Vec::with_capacity(reqs.len());
        let mut o_iter = other_deltas.into_iter();
        let mut inbox_opt = Some(inbox_delta);
        for i in 0..reqs.len() {
            if i == inbox_idx {
                if let Some(d) = inbox_opt.take() {
                    out.push(d);
                }
            } else if let Some(d) = o_iter.next() {
                out.push(d);
            }
        }
        return Ok(out);
    }
    provider.sync_deltas(reqs, SYNC_LIMIT).await
}

fn select_targets(account: &Account, cached: &[Mailbox], kind: &PassKind) -> Vec<Mailbox> {
    match kind {
        PassKind::InboxOnly => cached.iter().filter(|m| m.role == MailboxRole::Inbox).cloned().collect(),
        PassKind::SlowTier => match account.provider {
            ProviderKind::Graph | ProviderKind::Resend => cached.iter().filter(|m| m.role != MailboxRole::Inbox).cloned().collect(),
            ProviderKind::Imap | ProviderKind::Gmail => cached.to_vec(),
        },
        PassKind::Folder(id) => cached.iter().filter(|m| &m.id == id).cloned().collect(),
        PassKind::AllSynced | PassKind::WithFolderList => cached.to_vec(),
    }
}

/// Executes one scoped sync pass with lazy deltaLink persistence, fresh-mail detection, and
/// empty-delta UI skip (W2.2, W2.3, I1 §6.3-6.4).
pub(crate) async fn run_sync_pass(
    account: &Account,
    provider: &dyn pm_sync::Provider,
    kind: PassKind,
    reason: state::SyncReason,
    loop_state: &mut AccountLoopState,
    env: &AccountLoopEnv,
    sync_gate: &tokio::sync::Mutex<()>,
) -> pm_sync::Result<()> {
    run_sync_pass_with_ring(account, provider, kind, reason, false, loop_state, env, sync_gate).await.map(|_| ())
}

/// Same as [`run_sync_pass`], returning whether any synced mailbox changed and recording debug
/// latency timestamps when `from_ring` is true.
#[allow(clippy::too_many_arguments)]
async fn run_sync_pass_with_ring(
    account: &Account,
    provider: &dyn pm_sync::Provider,
    kind: PassKind,
    reason: state::SyncReason,
    from_ring: bool,
    loop_state: &mut AccountLoopState,
    env: &AccountLoopEnv,
    sync_gate: &tokio::sync::Mutex<()>,
) -> pm_sync::Result<bool> {
    if reason != state::SyncReason::Background {
        env.ui.start_sync(&account.id, reason);
    }

    let is_first_shared = account.is_shared()
        && (reason == state::SyncReason::Initial
            || loop_state.cached_mailboxes.is_empty()
            || loop_state.persisted_tokens.values().all(Option::is_none));
    let _first_permit = match (&env.shared_first_sync_sem, is_first_shared) {
        (Some(sem), true) => sem.acquire().await.ok(),
        _ => None,
    };

    let (reqs, deltas, folders_changed) = {
        let _gate = sync_gate.lock().await;
        let _graph_permit = match &env.shared_graph_sem {
            Some(sem) => sem.acquire().await.ok(),
            None => None,
        };
        let mut listed = false;
        let mut folders_changed = false;
        if kind == PassKind::WithFolderList || loop_state.cached_mailboxes.is_empty() {
            if reason == state::SyncReason::User {
                pm_sync::invalidate_folder_cache(&account.id);
            }
            folders_changed = refresh_folders(account, provider, loop_state, env).await?;
            listed = true;
        }

        let targets = select_targets(account, &loop_state.cached_mailboxes, &kind);
        if targets.is_empty() {
            drop(_graph_permit);
            drop(_gate);
            if listed {
                loop_state.had_error = false;
                let now_unix = (env.now_unix)();
                persist_last_sync_if_due(env, now_unix).await;
                if reason != state::SyncReason::Background || folders_changed {
                    env.ui.finish_sync(account, reason, folders_changed, Vec::new(), 0);
                } else {
                    env.ui.record_quiet_success(&account.id, now_unix);
                }
            } else if reason != state::SyncReason::Background {
                env.ui.finish_sync(account, reason, folders_changed, Vec::new(), 0);
            }
            return Ok(folders_changed);
        }

        let reqs = build_delta_requests(account, &targets, loop_state, env).await?;
        match fetch_deltas_for(account, provider, &reqs).await {
            Ok(deltas) => (reqs, deltas, folders_changed),
            Err(pm_sync::Error::Other(ref msg)) if !listed && msg.to_ascii_lowercase().contains("not found") => {
                // Unknown folder on server (W2.2): refresh folder list once and retry.
                pm_sync::invalidate_folder_cache(&account.id);
                folders_changed = refresh_folders(account, provider, loop_state, env).await?;
                let retry_targets = select_targets(account, &loop_state.cached_mailboxes, &kind);
                let retry_reqs = build_delta_requests(account, &retry_targets, loop_state, env).await?;
                let retry_deltas = fetch_deltas_for(account, provider, &retry_reqs).await?;
                (retry_reqs, retry_deltas, folders_changed)
            }
            Err(e) => return Err(e),
        }
    };

    // Update Resend rate-limit backpressure state from response headers.
    let mut saw_bp = false;
    let mut slow_down = false;
    for d in &deltas {
        if let Some(bp) = d.backpressure {
            saw_bp = true;
            if bp.should_slow_down() {
                slow_down = true;
            }
        }
    }
    if slow_down {
        loop_state.backpressure_mult = (loop_state.backpressure_mult.max(1) * 2).min(32);
    } else if saw_bp {
        loop_state.backpressure_mult = 1;
    }

    let now_inst = tokio::time::Instant::now();
    let mut writable: Vec<(Mailbox, pm_sync::Delta)> = Vec::new();
    let mut lazy_tokens: Vec<(MailboxId, String)> = Vec::new();
    let mut written_tokens: Vec<(MailboxId, String)> = Vec::new();

    for (req, d) in reqs.into_iter().zip(deltas) {
        if req.mailbox.role == MailboxRole::Inbox
            && let Some(uid_next) = d.uid_next
        {
            loop_state.known_inbox_uid_next = Some(uid_next);
        }
        let already_synced = loop_state.persisted_tokens.get(&req.mailbox.id).is_some_and(Option::is_some) || req.state.uid_next.is_some();
        let imap_state_changed = d.uid_validity.is_some_and(|v| Some(v) != req.state.uid_validity)
            || d.uid_next.is_some_and(|n| Some(n) != req.state.uid_next)
            || d.highest_modseq.is_some_and(|m| Some(m) != req.state.highest_modseq);

        if d.is_empty() && already_synced && !imap_state_changed && d.mode != pm_sync::SyncMode::Full {
            if let Some(tok) = d.token {
                loop_state.mem_tokens.insert(req.mailbox.id.clone(), tok.clone());
                let differs = loop_state.persisted_tokens.get(&req.mailbox.id).and_then(Option::as_deref) != Some(tok.as_str());
                let due = loop_state
                    .last_token_persist
                    .get(&req.mailbox.id)
                    .is_none_or(|t| now_inst.saturating_duration_since(*t) >= LAZY_TOKEN_PERSIST_INTERVAL);
                if differs && due {
                    lazy_tokens.push((req.mailbox.id.clone(), tok.clone()));
                    loop_state.persisted_tokens.insert(req.mailbox.id.clone(), Some(tok));
                    loop_state.last_token_persist.insert(req.mailbox.id.clone(), now_inst);
                }
            }
        } else {
            if let Some(ref tok) = d.token {
                written_tokens.push((req.mailbox.id.clone(), tok.clone()));
            }
            writable.push((req.mailbox, d));
        }
    }

    let any_changed = !writable.is_empty() || folders_changed;
    let now_unix = (env.now_unix)();
    let (ruled, fresh_inbox) = if !writable.is_empty() || !lazy_tokens.is_empty() {
        let open = env.open_store.clone();
        let a2 = account.clone();
        let hub_persist = env.hub.clone();
        tokio::task::spawn_blocking(move || -> pm_sync::Result<(usize, Vec<pm_core::MessageMeta>)> {
            let mut store = open().ok_or_else(|| pm_sync::Error::Other("couldn't open the local store".into()))?;
            for (mb_id, tok) in lazy_tokens {
                store.set_sync_token(&mb_id, Some(&tok))?;
            }
            let mut ruled = 0;
            let mut all_fresh = Vec::new();
            for (m, d) in writable {
                let fresh = detect_fresh_inbox_messages(&store, &m, &d, now_unix)?;
                pm_sync::store_delta(&mut store, &m, d)?;
                if !fresh.is_empty() {
                    ruled += crate::rules::run_local(&mut store, &a2, &fresh, now_unix);
                    all_fresh.extend(fresh);
                }
            }
            if hub_persist.claim_last_sync_persist(now_unix)
                && store.set_kv(crate::account::keys::LAST_SYNC_AT, &now_unix.to_string()).is_err()
            {
                hub_persist.clear_last_sync_persist_if(now_unix);
            }
            Ok((ruled, all_fresh))
        })
        .await
        .map_err(|e| pm_sync::Error::Other(e.to_string()))??
    } else {
        persist_last_sync_if_due(env, now_unix).await;
        (0, Vec::new())
    };

    for (mb_id, tok) in written_tokens {
        loop_state.mem_tokens.insert(mb_id.clone(), tok.clone());
        loop_state.persisted_tokens.insert(mb_id.clone(), Some(tok));
        loop_state.last_token_persist.insert(mb_id, now_inst);
    }

    if !fresh_inbox.is_empty() {
        crate::latency::record_delta_returned(&account.id, &fresh_inbox, from_ring);
    }

    loop_state.had_error = false;
    if any_changed || reason != state::SyncReason::Background {
        env.ui.finish_sync(account, reason, any_changed, fresh_inbox, ruled);
    } else {
        env.ui.record_quiet_success(&account.id, now_unix);
    }
    // Release the shared first-sync slot before background body prefetch so other shared mailboxes
    // are not held up waiting for body caching.
    drop(_first_permit);

    if any_changed || reason == state::SyncReason::User || kind == PassKind::WithFolderList {
        loop_state.prefetch_up_to_date = false;
    }
    let prefetch_eligible = match &kind {
        PassKind::InboxOnly | PassKind::AllSynced | PassKind::WithFolderList => true,
        PassKind::SlowTier => matches!(account.provider, ProviderKind::Imap | ProviderKind::Gmail),
        PassKind::Folder(id) => loop_state.cached_mailboxes.iter().any(|m| &m.id == id && m.role == MailboxRole::Inbox),
    };
    if prefetch_eligible && !loop_state.prefetch_up_to_date && crate::activity::prefetch_allowed(env.hub.is_os_online(), env.hub.current())
    {
        let _gate = sync_gate.lock().await;
        let open_store = env.open_store.clone();
        let hub_check = env.hub.clone();
        let ui_notify = env.ui.clone();
        let stats = prefetch_account_with_provider_gated(
            move || open_store(),
            provider,
            &account.id,
            env.prefetch_sem.as_ref(),
            env.shared_graph_sem.as_ref(),
            move || crate::activity::prefetch_allowed(hub_check.is_os_online(), hub_check.current()),
            move |saved_ids| ui_notify.prefetch_saved(saved_ids),
        )
        .await;
        if stats.completed {
            loop_state.prefetch_up_to_date = true;
        }
    }

    Ok(any_changed)
}

/// Persists `LAST_SYNC_AT` in `kv` at most once per minute across all accounts.
async fn persist_last_sync_if_due(env: &AccountLoopEnv, now_unix: i64) {
    if !env.hub.claim_last_sync_persist(now_unix) {
        return;
    }
    let open = env.open_store.clone();
    let hub = env.hub.clone();
    let _ = tokio::task::spawn_blocking(move || {
        let ok = open().is_some_and(|store| store.set_kv(crate::account::keys::LAST_SYNC_AT, &now_unix.to_string()).is_ok());
        if !ok {
            hub.clear_last_sync_persist_if(now_unix);
        }
    })
    .await;
}

/// Runs a one-shot sync pass outside an account loop (fallback when an account has no active loop).
async fn run_one_shot_sync(c: &Arc<Ctx>, account: &Account, kind: PassKind, reason: state::SyncReason) {
    let env = prod_loop_env(c, account);
    let gate = tokio::sync::Mutex::new(());
    let mut loop_state = AccountLoopState::new();
    loop_state.prime_from_store(account, &env).await;
    let res = match (env.provider_factory)() {
        Ok(p) => run_sync_pass(account, p.as_provider().as_ref(), kind, reason, &mut loop_state, &env, &gate).await,
        Err(e) => Err(e),
    };
    if let Err(e) = res {
        env.ui.record_sync_error(account, &e, None);
    }
}

fn kick_or_sync_once(c: &Arc<Ctx>, account: Account, kind: PassKind, reason: state::SyncReason, stop_push: bool) {
    if let Some(ctrl) = c.activity.get_loop(&account.id) {
        ctrl.request(kind, reason, stop_push);
        return;
    }
    let c2 = c.clone();
    c.rt.spawn(async move {
        run_one_shot_sync(&c2, &account, kind, reason).await;
    });
}

/// Schedules a Sent-folder delta 3 s after sending a message (§6.2).
fn schedule_sent_sync(c: &Arc<Ctx>, account: Account) {
    let c2 = c.clone();
    c.rt.spawn(async move {
        tokio::time::sleep(POST_SEND_SENT_DELAY).await;
        let c3 = c2.clone();
        let aid = account.id.clone();
        let sent_id = tokio::task::spawn_blocking(move || {
            open_store(&c3).and_then(|s| s.mailbox_by_role(&aid, MailboxRole::Sent).ok().flatten()).map(|m| m.id)
        })
        .await
        .ok()
        .flatten();
        let kind = match sent_id {
            Some(id) => PassKind::Folder(id),
            None => PassKind::AllSynced,
        };
        kick_or_sync_once(&c2, account, kind, state::SyncReason::Background, false);
    });
}

/// Summary counters returned by [`prefetch_account_with_provider`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PrefetchStats {
    pub fetched: usize,
    pub skipped_oversized: usize,
    pub bytes_added: u64,
    /// True when the pass ran to completion without being paused by activity/power/offline policy
    /// or stopped early by an auth, rate-limit, or network error.
    pub completed: bool,
}

/// Core background body prefetch driver (injectable store opener, provider, and policy predicate
/// for unit and local test-mailbox verification).
#[allow(dead_code)]
pub async fn prefetch_account_with_provider<FStore, FAllow, FNotify>(
    open: FStore,
    provider: &dyn pm_sync::Provider,
    account_id: &AccountId,
    can_continue: FAllow,
    on_chunk_saved: FNotify,
) -> PrefetchStats
where
    FStore: Fn() -> Option<Store> + Send + Sync + Clone + 'static,
    FAllow: Fn() -> bool + Send + Sync,
    FNotify: Fn(Vec<pm_core::MessageId>) + Send + Sync,
{
    prefetch_account_with_provider_gated(open, provider, account_id, None, None, can_continue, on_chunk_saved).await
}

async fn prefetch_account_with_provider_gated<FStore, FAllow, FNotify>(
    open: FStore,
    provider: &dyn pm_sync::Provider,
    account_id: &AccountId,
    prefetch_sem: Option<&Arc<tokio::sync::Semaphore>>,
    shared_graph_sem: Option<&Arc<tokio::sync::Semaphore>>,
    can_continue: FAllow,
    on_chunk_saved: FNotify,
) -> PrefetchStats
where
    FStore: Fn() -> Option<Store> + Send + Sync + Clone + 'static,
    FAllow: Fn() -> bool + Send + Sync,
    FNotify: Fn(Vec<pm_core::MessageId>) + Send + Sync,
{
    prefetch_account_with_fetcher(
        open,
        |chunk, max_msg, max_total| async move { provider.fetch_raw_batch(&chunk, max_msg, max_total).await },
        account_id,
        prefetch_sem,
        shared_graph_sem,
        can_continue,
        on_chunk_saved,
    )
    .await
}

async fn prefetch_account_with_fetcher<FStore, FFetch, Fut, FAllow, FNotify>(
    open: FStore,
    fetch_batch: FFetch,
    account_id: &AccountId,
    prefetch_sem: Option<&Arc<tokio::sync::Semaphore>>,
    shared_graph_sem: Option<&Arc<tokio::sync::Semaphore>>,
    can_continue: FAllow,
    on_chunk_saved: FNotify,
) -> PrefetchStats
where
    FStore: Fn() -> Option<Store> + Send + Sync + Clone + 'static,
    FFetch: Fn(Vec<pm_core::MessageMeta>, usize, u64) -> Fut,
    Fut: std::future::Future<Output = pm_sync::PrefetchBatch>,
    FAllow: Fn() -> bool + Send + Sync,
    FNotify: Fn(Vec<pm_core::MessageId>) + Send + Sync,
{
    let mut stats = PrefetchStats::default();
    if !can_continue() {
        return stats;
    }
    let open_init = open.clone();
    let aid_init = account_id.clone();
    let (candidates, initial_cached) = tokio::task::spawn_blocking(move || {
        let Some(store) = open_init() else {
            return (Vec::new(), 0u64);
        };
        let cached = store.cached_bodies_bytes().unwrap_or(0);
        if cached >= PREFETCH_MAX_TOTAL_BYTES {
            return (Vec::new(), cached);
        }
        let cands = store.prefetch_candidates(&aid_init, PREFETCH_PER_ACCOUNT, PREFETCH_MAX_MESSAGE_BYTES as u32).unwrap_or_default();
        (cands, cached)
    })
    .await
    .unwrap_or_else(|_| (Vec::new(), 0));

    if candidates.is_empty() || initial_cached >= PREFETCH_MAX_TOTAL_BYTES {
        stats.completed = true;
        return stats;
    }

    // Acquire global 25 MiB prefetch serializer and shared-mailbox Graph cap only when there is
    // real network prefetch work to perform (strict lock order: sync_gate -> prefetch_sem -> shared_graph_sem).
    let _prefetch_permit = match prefetch_sem {
        Some(sem) => sem.acquire().await.ok(),
        None => None,
    };
    let _graph_permit = match shared_graph_sem {
        Some(sem) => sem.acquire().await.ok(),
        None => None,
    };

    let mut interrupted = false;
    for chunk in candidates.chunks(PREFETCH_CHUNK) {
        if !can_continue() {
            interrupted = true;
            break;
        }
        let open_budget = open.clone();
        let current_cached =
            tokio::task::spawn_blocking(move || open_budget().and_then(|s| s.cached_bodies_bytes().ok()).unwrap_or(0)).await.unwrap_or(0);
        let remaining = PREFETCH_MAX_TOTAL_BYTES.saturating_sub(current_cached);
        if remaining == 0 {
            break;
        }

        let batch = fetch_batch(chunk.to_vec(), PREFETCH_MAX_MESSAGE_BYTES, remaining).await;
        let stopped_early = batch.stopped_early;
        if batch.fetched.is_empty() && batch.oversized.is_empty() {
            if stopped_early {
                interrupted = true;
                break;
            }
            continue;
        }
        let chunk_dates: HashMap<pm_core::MessageId, i64> = chunk.iter().map(|m| (m.id.clone(), m.date)).collect();
        let open_write = open.clone();
        let (saved_ids, chunk_oversized, chunk_bytes) = tokio::task::spawn_blocking(move || {
            let Some(store) = open_write() else {
                return (Vec::new(), 0usize, 0u64);
            };
            let trim_cutoff = store.body_trim_cutoff().ok().flatten();
            let mut cur_bytes = store.cached_bodies_bytes().unwrap_or(0);
            let mut oversized = 0usize;
            for (id, sz) in batch.oversized {
                let _ = store.set_message_size_if_unknown(&id, sz);
                oversized += 1;
            }
            let mut saved = Vec::new();
            let mut added = 0u64;
            for (id, raw) in batch.fetched {
                if raw.len() > PREFETCH_MAX_MESSAGE_BYTES {
                    let recorded = (raw.len() as u64).min(u64::from(u32::MAX)) as u32;
                    let _ = store.set_message_size_if_unknown(&id, recorded);
                    oversized += 1;
                    continue;
                }
                if let Some(cut) = trim_cutoff
                    && chunk_dates.get(&id).is_some_and(|&d| d < cut)
                {
                    continue;
                }
                let est = (raw.len() as u64).saturating_add(SEALED_BODY_OVERHEAD);
                if cur_bytes.saturating_add(est) > PREFETCH_MAX_TOTAL_BYTES {
                    continue;
                }
                let full = pm_sync::parse::parse_for_reader(&id, &raw);
                if store.put_body(&id, &raw, &full.body.text).is_ok() {
                    if let Some(ar) = &full.headers.auth_results {
                        let _ = store.set_auth_results(&id, Some(ar));
                    }
                    if !full.attachments.is_empty() {
                        let _ = store.put_attachments(&id, &full.attachments);
                    }
                    cur_bytes = cur_bytes.saturating_add(est);
                    added = added.saturating_add(raw.len() as u64);
                    saved.push(id);
                }
            }
            (saved, oversized, added)
        })
        .await
        .unwrap_or_else(|_| (Vec::new(), 0, 0));

        stats.fetched += saved_ids.len();
        stats.skipped_oversized += chunk_oversized;
        stats.bytes_added = stats.bytes_added.saturating_add(chunk_bytes);
        if !saved_ids.is_empty() {
            on_chunk_saved(saved_ids);
        }
        if stopped_early {
            interrupted = true;
            break;
        }
    }

    stats.completed = !interrupted;
    stats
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

/// Fetches older mail in the background using the account loop's long-lived provider, yielding on
/// `ctrl.sync_gate` while a sync pass runs so Graph stays well below its 4-concurrent cap.
pub(crate) async fn run_backfill(
    account: Account,
    provider: Arc<dyn pm_sync::Provider>,
    env: AccountLoopEnv,
    ctrl: Arc<AccountControl>,
    reason: state::SyncReason,
) {
    // At most 1 shared mailbox backfills at a time across the Mac (FIFO queue).
    let _bf_permit = match &env.shared_backfill_sem {
        Some(sem) => sem.acquire().await.ok(),
        None => None,
    };
    let mut active = false;
    let mut activity_rx = env.hub.subscribe();
    loop {
        while env.backfill_paused.load(Ordering::Relaxed) {
            env.backfill_resume.notified().await;
        }
        while *activity_rx.borrow() == Activity::Asleep {
            if activity_rx.changed().await.is_err() {
                break;
            }
        }
        let open = env.open_store.clone();
        let aid = account.id.clone();
        let next = tokio::task::spawn_blocking(move || {
            let store = open()?;
            let boxes = store.mailboxes(&aid).ok()?;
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
            env.ui.start_sync(&account.id, reason);
        }
        let mailbox = req.mailbox.clone();
        let d = {
            let _gate = ctrl.sync_gate.lock().await;
            let _graph_permit = match &env.shared_graph_sem {
                Some(sem) => sem.acquire().await.ok(),
                None => None,
            };
            match provider.backfill(&req, BACKFILL_BATCH).await {
                Ok(d) => d,
                Err(_) => break,
            }
        };
        let open = env.open_store.clone();
        let ok = tokio::task::spawn_blocking(move || open().and_then(|mut s| pm_sync::store_delta(&mut s, &mailbox, d).ok()))
            .await
            .ok()
            .flatten()
            .is_some();
        if !ok {
            break;
        }
        env.ui.backfill_reloaded();
        tokio::time::sleep(Duration::from_millis(400)).await;
    }
    if active {
        env.ui.backfill_finished(&account.id, reason);
    }
}

/// Fetches and caches one message's source when it isn't cached yet (single MIME parse), then
/// notifies the UI to show it.
pub fn load_body(account: Account, msg: pm_core::MessageMeta) {
    let Some(ctx) = ctx() else { return };
    let c = ctx.clone();
    ctx.rt.spawn(async move {
        let Ok(provider) = provider(&c, &account) else { return };
        let Ok(raw) = provider.fetch_raw(&msg).await else { return };
        let c2 = c.clone();
        let id = msg.id.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let full = pm_sync::parse::parse_for_reader(&id, &raw);
            if let Some(store) = open_store(&c2) {
                let _ = store.put_body(&id, &raw, &full.body.text);
                if let Some(ar) = &full.headers.auth_results {
                    let _ = store.set_auth_results(&id, Some(ar));
                }
                if !full.attachments.is_empty() {
                    let _ = store.put_attachments(&id, &full.attachments);
                }
            }
        })
        .await;
        let id = msg.id.clone();
        c.handle.update(move |s, _| s.body_loaded(&id));
    });
}

// ───────────────────────────── drafts and the outbox ─────────────────────────────

/// Saves a draft on a blocking thread. For Gmail accounts, also schedules a debounced
/// (at most once every 10 s while typing) mirror via `drafts.create` / `drafts.update`.
pub fn save_draft(d: pm_core::Draft) {
    let Some(ctx) = ctx() else { return };
    let c = ctx.clone();
    let draft_id = d.id.clone();
    let draft_state = d.state;
    let draft_account = d.account.clone();
    let has_content = !d.to.trim().is_empty()
        || !d.cc.trim().is_empty()
        || !d.bcc.trim().is_empty()
        || !d.subject.trim().is_empty()
        || !d.body.trim().is_empty()
        || !d.attachments.is_empty();
    ctx.rt.spawn(async move {
        let c2 = c.clone();
        let acct = tokio::task::spawn_blocking(move || {
            let store = open_store(&c2)?;
            let _ = store.save_draft(&d);
            c2.notify_write();
            store.account(&draft_account).ok()
        })
        .await
        .ok()
        .flatten();
        if let Some(acct) = acct
            && acct.provider == ProviderKind::Gmail
            && draft_state == pm_core::DraftState::Draft
            && has_content
            && c.is_os_online()
        {
            schedule_gmail_draft_mirror(&c, draft_id);
        }
    });
}

fn schedule_gmail_draft_mirror(ctx: &Arc<Ctx>, draft_id: String) {
    let Some(delay) = ctx.gmail_drafts.pending_delay(&draft_id) else {
        return;
    };
    let c = ctx.clone();
    let id_task = draft_id.clone();
    let jh = ctx.rt.spawn(async move {
        if !delay.is_zero() {
            tokio::time::sleep(delay).await;
        }
        c.gmail_drafts.clear_pending(&id_task);
        if !c.is_os_online() {
            return;
        }
        let op_lock = c.gmail_drafts.lock_for(&id_task);
        let _guard = op_lock.lock().await;
        let c_read = c.clone();
        let id_read = id_task.clone();
        let loaded = tokio::task::spawn_blocking(move || {
            let store = open_store(&c_read)?;
            let draft = store.draft(&id_read).ok().flatten()?;
            if draft.state != pm_core::DraftState::Draft {
                return None;
            }
            let account = store.account(&draft.account).ok()?;
            if account.provider != ProviderKind::Gmail {
                return None;
            }
            let existing_gid = store.kv(&pm_sync::gmail::draft_kv_key(&account.id, &draft.id)).ok().flatten();
            let provider_thread = draft.in_reply_to.as_ref().and_then(|_| {
                draft
                    .source
                    .as_ref()
                    .and_then(|src| store.message(src).ok())
                    .map(|m| m.thread.as_str().to_owned())
                    .filter(|t| t.starts_with("gthr:"))
            });
            // If the user switched this draft from another Gmail account, clean up the old mirror.
            let stale_other: Vec<(Account, String)> = store
                .accounts()
                .unwrap_or_default()
                .into_iter()
                .filter(|a| a.provider == ProviderKind::Gmail && a.id != account.id)
                .filter_map(|a| {
                    let key = pm_sync::gmail::draft_kv_key(&a.id, &draft.id);
                    let gid = store.kv(&key).ok().flatten()?;
                    let _ = store.delete_kv(&key);
                    Some((a, gid))
                })
                .collect();
            Some((account, draft, existing_gid, provider_thread, stale_other))
        })
        .await
        .ok()
        .flatten();
        let Some((account, draft, existing_gid, provider_thread, stale_other)) = loaded else {
            return;
        };
        for (old_acct, old_gid) in stale_other {
            if let Ok(old_gp) = gmail_provider(&c, &old_acct) {
                let _ = old_gp.delete_draft(&old_gid).await;
            }
        }
        let Ok(mut out) = pm_sync::Outgoing::from_draft_for_mirror(&draft) else {
            return;
        };
        out.provider_thread = provider_thread;
        let Ok(gp) = gmail_provider(&c, &account) else {
            return;
        };
        let pushed = match existing_gid.as_deref() {
            Some(gid) => gp.update_draft(gid, &out).await,
            None => gp.create_draft(&out).await,
        };
        if let Ok(new_gid) = pushed {
            c.gmail_drafts.mark_pushed(&id_task);
            let c_save = c.clone();
            let aid = account.id.clone();
            let did = draft.id.clone();
            let _ = tokio::task::spawn_blocking(move || {
                if let Some(store) = open_store(&c_save)
                    && store.draft(&did).ok().flatten().is_some()
                {
                    let _ = store.set_kv(&pm_sync::gmail::draft_kv_key(&aid, &did), &new_gid);
                }
            })
            .await;
        }
    });
    ctx.gmail_drafts.set_pending(&draft_id, jh.abort_handle());
}

pub fn discard_draft(id: String) {
    let Some(ctx) = ctx() else { return };
    ctx.clear_send_retry(&id);
    ctx.gmail_drafts.cancel(&id);
    let c = ctx.clone();
    ctx.rt.spawn(async move {
        let op_lock = c.gmail_drafts.lock_for(&id);
        let _guard = op_lock.lock().await;
        let c_del = c.clone();
        let id_del = id.clone();
        let gmail_mirrors: Vec<(Account, String)> = tokio::task::spawn_blocking(move || {
            let Some(store) = open_store(&c_del) else { return Vec::new() };
            let mut mirrors = Vec::new();
            for acct in store.accounts().unwrap_or_default().into_iter().filter(|a| a.provider == ProviderKind::Gmail) {
                let dkey = pm_sync::gmail::draft_kv_key(&acct.id, &id_del);
                if let Ok(Some(gid)) = store.kv(&dkey) {
                    mirrors.push((acct.clone(), gid));
                }
                let _ = store.delete_kv(&dkey);
                let _ = store.delete_kv(&pm_sync::gmail::send_msgid_kv_key(&acct.id, &id_del));
            }
            let _ = store.delete_draft(&id_del);
            c_del.notify_write();
            mirrors
        })
        .await
        .unwrap_or_default();
        for (acct, gid) in gmail_mirrors {
            if let Ok(gp) = gmail_provider(&c, &acct) {
                let _ = gp.delete_draft(&gid).await;
            }
        }
        c.gmail_drafts.remove(&id);
    });
}

/// Saves the draft as queued until `send_at`, then wakes the outbox.
pub fn queue_send(d: pm_core::Draft, send_at: i64) {
    let Some(ctx) = ctx() else { return };
    ctx.gmail_drafts.cancel(&d.id);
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
            c.notify_write();
            c.outbox.notify_one();
        }
    });
}

/// Send later: saves the draft as scheduled. After a short undo window, a provider that can hold
/// mail (Graph, Resend) gets it with its delivery time, so it goes out with the Mac off;
/// otherwise the outbox sends it when the time comes.
pub fn schedule_send(d: pm_core::Draft, at: i64) {
    let Some(ctx) = ctx() else { return };
    ctx.gmail_drafts.cancel(&d.id);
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
        c.notify_write();
        c.outbox.notify_one();
        let holds = provider(&c, &account).is_ok_and(|p| p.schedules());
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
        provider(ctx, &account)?.send(&out).await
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
                    c.notify_write();
                }
            })
            .await;
        }
        Err(e) => {
            if let pm_sync::ErrorKind::SendDenied { mailbox } = e.classify() {
                let msg = format!("You can't send as {mailbox}");
                let m2 = msg.clone();
                let aid = d.account.clone();
                let c2 = ctx.clone();
                let pair = tokio::task::spawn_blocking(move || {
                    let store = open_store(&c2)?;
                    let _ = store.fail_draft(&id, &m2);
                    let mut acct = store.account(&aid).ok()?;
                    acct.send_mode = SendMode::None;
                    let _ = store.upsert_account(&acct);
                    c2.notify_write();
                    let parent = acct.parent.as_ref().and_then(|pid| store.account(pid).ok())?;
                    Some((acct, parent))
                })
                .await
                .ok()
                .flatten();
                crate::sync::kick();
                let from = d.from.email.clone();
                let draft_id = d.id.clone();
                ctx.handle.update(move |s, _| {
                    if let Some((acct, parent)) = pair {
                        s.sys.send_denied = Some(crate::shared::SendDeniedPrompt {
                            draft_id: draft_id.clone(),
                            shared_account: acct.id,
                            shared_email: acct.email,
                            parent_account: parent.id,
                            parent_email: parent.email,
                        });
                    }
                    s.send_finished(&draft_id, crate::compose::Outcome::Failed { from, error: msg });
                    s.request_snapshot(crate::store_service::Scope::ALL);
                });
                return;
            }
            let msg = e.to_string();
            let m2 = msg.clone();
            let _ = tokio::task::spawn_blocking(move || open_store(&c).map(|s| s.fail_draft(&id, &m2))).await;
            ctx.notify_write();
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
            if store.unqueue_draft(&id).ok()? {
                c2.notify_write();
                store.draft(&id).ok().flatten()
            } else {
                None
            }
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
    ctx.gmail_drafts.cancel(&d.id);
    let draft_lock = ctx.gmail_drafts.lock_for(&d.id);
    let _draft_guard = draft_lock.lock().await;
    let c = ctx.clone();
    let account_id = d.account.clone();
    let draft_id_load = d.id.clone();
    let source_for_thread = d.in_reply_to.as_ref().and_then(|_| d.source.clone());
    let from_for_id = d.from.email.clone();
    let prepped = tokio::task::spawn_blocking(move || {
        let store = open_store(&c)?;
        let account = store.account(&account_id).ok()?;
        if account.provider != ProviderKind::Gmail {
            return Some((account, None, None, false, None));
        }
        let gmail_draft_id = store.kv(&pm_sync::gmail::draft_kv_key(&account.id, &draft_id_load)).ok().flatten();
        let msg_id_key = pm_sync::gmail::send_msgid_kv_key(&account.id, &draft_id_load);
        let existing_msg_id = store.kv(&msg_id_key).ok().flatten();
        let (msg_id, is_retry) = match existing_msg_id {
            Some(existing) if !existing.trim().is_empty() => (Some(existing), true),
            _ => (
                pm_sync::mime::generate_message_id(&from_for_id).ok().inspect(|fresh| {
                    let _ = store.set_kv(&msg_id_key, fresh);
                }),
                false,
            ),
        };
        let provider_thread = source_for_thread
            .as_ref()
            .and_then(|src| store.message(src).ok())
            .map(|m| m.thread.as_str().to_owned())
            .filter(|t| t.starts_with("gthr:"));
        Some((account, gmail_draft_id, msg_id, is_retry, provider_thread))
    })
    .await
    .ok()
    .flatten();
    let result = async {
        let (account, gmail_draft_id, msg_id, is_retry, provider_thread) =
            prepped.ok_or_else(|| pm_sync::Error::Other("that mailbox was removed".into()))?;
        let mut out = pm_sync::Outgoing::from_draft(&d)?;
        if account.provider == ProviderKind::Gmail {
            out.provider_thread = provider_thread;
            out.message_id = msg_id;
            let gp = gmail_provider(ctx, &account)?;
            gp.send_with_dedupe(&out, gmail_draft_id.as_deref(), is_retry).await?;
        } else {
            let provider = provider(ctx, &account)?;
            provider.send(&out).await?;
        }
        Ok::<_, pm_sync::Error>(account)
    }
    .await;
    let c = ctx.clone();
    let from = d.from.email.clone();
    match result {
        Ok(account) => {
            ctx.clear_send_retry(&d.id);
            ctx.gmail_drafts.remove(&d.id);
            let id = d.id.clone();
            let acct = d.account.clone();
            let recipients = draft_recipients(&d);
            let now = crate::compose::now();
            let _ = tokio::task::spawn_blocking(move || {
                if let Some(mut s) = open_store(&c) {
                    let _ = s.record_contacts_sent(&acct, &recipients, now);
                    let _ = s.delete_draft(&id);
                    if c.activity.claim_last_sync_persist(now) && s.set_kv(crate::account::keys::LAST_SYNC_AT, &now.to_string()).is_err() {
                        c.activity.clear_last_sync_persist_if(now);
                    }
                    let _ = s.delete_kv(&pm_sync::gmail::draft_kv_key(&acct, &id));
                    let _ = s.delete_kv(&pm_sync::gmail::send_msgid_kv_key(&acct, &id));
                    c.notify_write();
                }
            })
            .await;
            let acct_done = d.account.clone();
            ctx.sync_ui_gate.record_full_success(&acct_done, now);
            let c_heal = ctx.clone();
            ctx.handle.update(move |s, _| {
                s.sys.clear_send_retry(&d.id);
                if s.record_sync_success(&acct_done) {
                    c_heal.activity.set_os_online(true);
                    let c_spawn = c_heal.clone();
                    c_heal.rt.spawn(async move { flush_on_reconnect(&c_spawn).await });
                }
                s.send_finished(&d.id, crate::compose::Outcome::Sent { from });
            });
            if account.is_shared() && account.send_mode == SendMode::Unknown {
                let c_learn = ctx.clone();
                let a_learn = account.clone();
                ctx.rt.spawn(async move {
                    tokio::time::sleep(Duration::from_secs(10)).await;
                    if let Ok(gp) = graph_provider(&c_learn, &a_learn)
                        && let Ok(mode) = gp.learn_send_mode().await
                        && mode != SendMode::Unknown
                    {
                        let mut updated = a_learn.clone();
                        updated.send_mode = mode;
                        let c3 = c_learn.clone();
                        let u2 = updated.clone();
                        let _ = tokio::task::spawn_blocking(move || {
                            if let Some(store) = open_store(&c3) {
                                let _ = store.upsert_account(&u2);
                                c3.notify_write();
                            }
                        })
                        .await;
                        crate::sync::kick();
                        c_learn.handle.update(move |s, _| s.request_snapshot(crate::store_service::Scope::ALL));
                    }
                });
            }
            // Pick up the Sent copy quietly 3 s after sending via the account's serial loop.
            schedule_sent_sync(ctx, account);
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
                        ctx.notify_write();
                        ctx.handle.update(move |s, _| {
                            s.clear_sending_progress(&draft_id);
                            s.sys.offline_toast = Some("Reply queued · sends when you reconnect".into());
                            s.request_snapshot(crate::store_service::Scope::LIST_AND_COUNTS);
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
                        ctx.notify_write();
                        ctx.handle.update(move |s, _| {
                            s.record_transient_send_retry(&draft_id, retry_at);
                            s.request_snapshot(crate::store_service::Scope::LIST_AND_COUNTS);
                        });
                    }
                }
                pm_sync::ErrorKind::RateLimited { retry_after_secs, .. } => {
                    let retry_at = now + retry_after_secs as i64;
                    let msg = e.to_string();
                    let m2 = msg.clone();
                    let _ = tokio::task::spawn_blocking(move || open_store(&c).map(|s| s.defer_draft(&id, retry_at, Some(&m2)))).await;
                    ctx.notify_write();
                    let c2 = ctx.clone();
                    let aid = d.account.clone();
                    let account =
                        tokio::task::spawn_blocking(move || open_store(&c2).and_then(|s| s.account(&aid).ok())).await.ok().flatten();
                    if let Some(a) = account.as_ref() {
                        ctx.sync_ui_gate.note_error(&a.id);
                    }
                    ctx.handle.update(move |s, _| {
                        if let Some(a) = account.as_ref() {
                            s.record_sync_error(a, &e);
                        }
                        s.request_snapshot(crate::store_service::Scope::LIST_AND_COUNTS);
                    });
                }
                pm_sync::ErrorKind::SendDenied { mailbox } => {
                    ctx.clear_send_retry(&d.id);
                    let msg = format!("You can't send as {mailbox}");
                    let m2 = msg.clone();
                    let aid = d.account.clone();
                    let c2 = ctx.clone();
                    let pair = tokio::task::spawn_blocking(move || {
                        let store = open_store(&c2)?;
                        let _ = store.fail_draft(&id, &m2);
                        let mut acct = store.account(&aid).ok()?;
                        acct.send_mode = SendMode::None;
                        let _ = store.upsert_account(&acct);
                        c2.notify_write();
                        let parent = acct.parent.as_ref().and_then(|pid| store.account(pid).ok())?;
                        Some((acct, parent))
                    })
                    .await
                    .ok()
                    .flatten();
                    crate::sync::kick();
                    let draft_id = d.id.clone();
                    ctx.handle.update(move |s, _| {
                        s.sys.clear_send_retry(&draft_id);
                        s.clear_sending_progress(&draft_id);
                        if let Some((acct, parent)) = pair {
                            s.sys.send_denied = Some(crate::shared::SendDeniedPrompt {
                                draft_id: draft_id.clone(),
                                shared_account: acct.id,
                                shared_email: acct.email,
                                parent_account: parent.id,
                                parent_email: parent.email,
                            });
                        }
                        s.send_finished(&draft_id, crate::compose::Outcome::Failed { from, error: msg });
                        s.request_snapshot(crate::store_service::Scope::ALL);
                    });
                }
                _ => {
                    ctx.clear_send_retry(&d.id);
                    let msg = e.to_string();
                    let m2 = msg.clone();
                    let aid_clear = d.account.clone();
                    let _ = tokio::task::spawn_blocking(move || {
                        if let Some(s) = open_store(&c) {
                            let _ = s.delete_kv(&pm_sync::gmail::send_msgid_kv_key(&aid_clear, &id));
                            let _ = s.fail_draft(&id, &m2);
                        }
                    })
                    .await;
                    ctx.notify_write();
                    let c2 = ctx.clone();
                    let aid = d.account.clone();
                    let account =
                        tokio::task::spawn_blocking(move || open_store(&c2).and_then(|s| s.account(&aid).ok())).await.ok().flatten();
                    if let Some(a) = account.as_ref() {
                        ctx.sync_ui_gate.note_error(&a.id);
                    }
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
            c.notify_write();
        }
    })
    .await;
    ctx.outbox.notify_one();
    ctx.ops.notify_one();
    ctx.activity.kick_all_push();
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

/// Observes macOS reachability via `NWPathMonitor`, reconciles `sys.network_online` on every path
/// snapshot and periodic check, and kicks all push channels on interface switches (`PathChanged`).
async fn reachability_monitor(ctx: Arc<Ctx>) {
    let (monitor, mut rx) = crate::macos::reachability::PathMonitor::start(ctx.os_online.clone());
    let mut reconcile = tokio::time::interval(Duration::from_secs(15));
    reconcile.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        let ev = tokio::select! {
            ev = rx.recv() => match ev {
                Some(e) => e,
                None => return,
            },
            _ = reconcile.tick() => {
                if monitor.is_online() {
                    PathEvent::Status(crate::macos::reachability::PathStatus::Satisfied)
                } else {
                    PathEvent::Status(crate::macos::reachability::PathStatus::Unsatisfied)
                }
            }
        };
        let online = ev.is_online();
        ctx.activity.handle_path_event(ev);
        ctx.sync_ui_gate.set_online(online);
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

/// ⌘R / "Sync all": kicks every account's serial loop with folder discovery + all synced folders
/// (and stops push/IDLE cleanly), falling back to a one-shot pass for paused accounts.
pub fn check_all_accounts() {
    let Some(ctx) = ctx() else { return };
    let c = ctx.clone();
    ctx.rt.spawn(async move {
        let c2 = c.clone();
        let accounts = tokio::task::spawn_blocking(move || open_store(&c2).and_then(|s| s.accounts().ok()).unwrap_or_default())
            .await
            .unwrap_or_default();
        for account in accounts {
            kick_or_sync_once(&c, account, PassKind::WithFolderList, state::SyncReason::User, true);
        }
    });
}

/// Microsoft Graph PKCE re-authentication for an existing account (prefills `login_hint`).
/// When `extra_consent` is true, requests incremental `IMAP.AccessAsUser.All` for instant delivery.
/// Cancellable via [`cancel_reauth_microsoft`]; stale `seq` results are ignored.
pub fn reauth_microsoft(seq: u64, account: Account, extra_consent: bool) {
    run_browser_oauth(OAuthProvider::Microsoft, seq, OAuthSlotKind::ReauthMicrosoft, OAuthMode::Reauth { account }, extra_consent);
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
            let _ = tokio::task::spawn_blocking(move || {
                if let Some(s) = open_store(&c2) {
                    let _ = s.requeue_account_drafts(&aid, now);
                    c2.notify_write();
                }
            })
            .await;
            Ok(())
        }
        .await;
        match res {
            Ok(()) => {
                let id = account.id.clone();
                c.sync_ui_gate.clear_error(&id);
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
            let _ = tokio::task::spawn_blocking(move || {
                if let Some(s) = open_store(&c2) {
                    let _ = s.requeue_account_drafts(&aid, now);
                    c2.notify_write();
                }
            })
            .await;
            Ok(())
        }
        .await;
        match res {
            Ok(()) => {
                let id = account.id.clone();
                c.sync_ui_gate.clear_error(&id);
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
        let _ = tokio::task::spawn_blocking(move || {
            if let Some(s) = open_store(&c2) {
                let _ = s.requeue_account_drafts(&account, now);
                c2.notify_write();
            }
        })
        .await;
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
            c.notify_write();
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
            s.reader.body_cache.clear();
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
        let Ok(provider) = provider(&c, &account) else {
            let att_id = att.id.clone();
            c.handle.update(move |s, _| s.attachment_load_failed(&att_id));
            return;
        };
        let Ok(bytes) = provider.fetch_attachment(&msg, &att).await else {
            let att_id = att.id.clone();
            c.handle.update(move |s, _| s.attachment_load_failed(&att_id));
            return;
        };
        let bytes: Arc<[u8]> = Arc::from(bytes);
        let c2 = c.clone();
        let msg_id = msg.id.clone();
        let att_id = att.id.clone();
        let bytes_for_store = Arc::clone(&bytes);
        let _ = tokio::task::spawn_blocking(move || {
            if let Some(store) = open_store(&c2) {
                let _ = store.put_attachment_bytes(&msg_id, &att_id, &bytes_for_store);
            }
        })
        .await;
        let msg_id = msg.id.clone();
        let att_id = att.id.clone();
        c.handle.update(move |s, tx| {
            s.attachment_loaded(&msg_id, &att_id, bytes);
            s.complete_pending_attachment_action(&msg_id, &att_id, tx);
        });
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
            c.notify_write();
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
            c.notify_write();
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
                    notify_store_write();
                    s.request_snapshot(crate::store_service::Scope::ALL);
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
                    notify_store_write();
                    s.request_snapshot(crate::store_service::Scope::ALL);
                    kick_snoozes();
                    crate::sync::kick();
                }
                Ok(Err(e)) => s.notice = Some((format!("Couldn't snooze selection: {e}"), true)),
                Err(e) => s.notice = Some((format!("Batch snooze interrupted: {e}"), true)),
            }
        });
    });
}

// ───────────────────────────── Microsoft 365 shared mailboxes ─────────────────────────────

/// Step-up OAuth consent for Microsoft 365 shared mailboxes (`Mail.ReadWrite.Shared Mail.Send.Shared`).
/// Reuses the shared PKCE loopback listener with `login_hint = parent.email` and N's cancel/restart/abandonment flow.
pub fn allow_shared(seq: u64, parent: Account, open_sheet_on_grant: bool) {
    let Some(ctx) = ctx() else { return };
    ctx.allow_shared_oauth.cancel();
    let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel();
    let c = ctx.clone();
    let jh = ctx.rt.spawn(async move {
        use pm_sync::graph::oauth::{self, RedirectOutcome, WaitOutcome};

        enum Outcome {
            Granted { scopes: String, tenant: Option<String> },
            NeedsAdmin { tenant: Option<String> },
            Cancelled,
            Failed(String),
        }

        let scope_str = oauth::scopes(true);
        let parent_id = parent.id.clone();
        let outcome = async {
            let lb = match oauth::Loopback::bind().await {
                Ok(lb) => lb,
                Err(e) => return Outcome::Failed(e.to_string()),
            };
            let attempt = match oauth::Attempt::new(&lb.redirect_uri, Some(&parent.email), &scope_str) {
                Ok(a) => a,
                Err(e) => return Outcome::Failed(e.to_string()),
            };
            let url = attempt.url.clone();
            let pid = parent_id.clone();
            c.handle.update(move |s, tx| {
                let meta = s.shared.parents.entry(pid).or_default();
                if let SharedConsentState::Waiting { seq: cur, url: slot_url, .. } = &mut meta.consent
                    && *cur == seq
                {
                    *slot_url = Some(url.clone());
                    crate::ui::parts::open(tx, &url);
                }
            });
            let query = match lb
                .wait_cancellable(oauth::OAUTH_TIMEOUT, async move {
                    let _ = cancel_rx.await;
                })
                .await
            {
                Ok(WaitOutcome::Redirect(q)) => q,
                Ok(WaitOutcome::Cancelled) => return Outcome::Cancelled,
                Err(pm_sync::Error::Timeout(_)) => return Outcome::Failed("Microsoft sign-in timed out. Try again.".into()),
                Err(e) => return Outcome::Failed(e.to_string()),
            };
            if !c.allow_shared_oauth.is_current(seq) {
                return Outcome::Cancelled;
            }
            let pid = parent_id.clone();
            c.handle.update(move |s, _| {
                if let Some(meta) = s.shared.parents.get_mut(&pid)
                    && let SharedConsentState::Waiting { seq: cur, received, focus_returned_at, abandoned, .. } = &mut meta.consent
                    && *cur == seq
                {
                    *received = true;
                    *focus_returned_at = None;
                    *abandoned = false;
                }
            });
            let code = match attempt.accept_redirect(&query) {
                Ok(RedirectOutcome::Code(code)) => code,
                Ok(RedirectOutcome::Cancelled(_)) => return Outcome::Cancelled,
                Ok(RedirectOutcome::AdminApprovalRequired(_)) | Err(pm_sync::Error::ConsentNeeded { admin: true }) => {
                    let c2 = c.clone();
                    let pid = parent_id.clone();
                    let tenant = tokio::task::spawn_blocking(move || {
                        open_store(&c2).and_then(|s| s.kv(&crate::shared::keys::graph_tenant(&pid)).ok().flatten())
                    })
                    .await
                    .ok()
                    .flatten();
                    return Outcome::NeedsAdmin { tenant };
                }
                Err(e) => return Outcome::Failed(e.to_string()),
            };
            let http = reqwest::Client::new();
            let tokens = match oauth::exchange(&http, &oauth::token_url(), &attempt, &code, &scope_str).await {
                Ok(t) => t,
                Err(pm_sync::Error::ConsentNeeded { admin }) => {
                    let c2 = c.clone();
                    let pid = parent_id.clone();
                    let tenant = tokio::task::spawn_blocking(move || {
                        open_store(&c2).and_then(|s| s.kv(&crate::shared::keys::graph_tenant(&pid)).ok().flatten())
                    })
                    .await
                    .ok()
                    .flatten();
                    return if admin { Outcome::NeedsAdmin { tenant } } else { Outcome::Cancelled };
                }
                Err(e) => return Outcome::Failed(e.to_string()),
            };
            let Some(refresh) = tokens.refresh.clone() else {
                return Outcome::Failed("Microsoft didn't return a refresh token".into());
            };
            let granted = {
                let s = tokens.scope_string();
                if s.is_empty() { scope_str.clone() } else { s }
            };
            if let Err(e) = c.secrets.set(&parent.credential_service(), &parent.email, refresh.as_bytes(), Scope::Device) {
                return Outcome::Failed(e.to_string());
            }
            pm_sync::invalidate_token_source(&parent.id);
            let c2 = c.clone();
            let pid = parent_id.clone();
            let g2 = granted.clone();
            let t2 = tokens.tenant.clone();
            let _ = tokio::task::spawn_blocking(move || {
                if let Some(store) = open_store(&c2) {
                    let _ = store.set_kv(&crate::shared::keys::graph_scopes(&pid), &g2);
                    if let Some(tid) = &t2 {
                        let _ = store.set_kv(&crate::shared::keys::graph_tenant(&pid), tid);
                    }
                    c2.notify_write();
                }
            })
            .await;
            Outcome::Granted { scopes: granted, tenant: tokens.tenant }
        }
        .await;

        let current = c.allow_shared_oauth.is_current(seq);
        c.allow_shared_oauth.clear_if(seq);
        if !current {
            return;
        }
        match outcome {
            Outcome::Granted { scopes, tenant } => {
                let pid = parent.id.clone();
                let has_shared = pm_sync::graph::oauth::has_shared_scopes(&scopes);
                c.handle.update(move |s, _| {
                    let meta = s.shared.parents.entry(pid.clone()).or_default();
                    meta.is_work_or_school = true;
                    if let Some(tid) = tenant {
                        meta.tenant = Some(tid);
                    }
                    meta.has_shared_scopes = has_shared;
                    meta.consent = if has_shared { SharedConsentState::Granted } else { SharedConsentState::NotConsented };
                    s.sys
                        .shared_warnings
                        .retain(|w| w.parent != pid || !matches!(w.kind, crate::shared::SharedWarningKind::Consent { .. }));
                    if has_shared && open_sheet_on_grant {
                        s.open_shared_sheet(&pid);
                    }
                });
                if has_shared {
                    // Respawn parent quietly so parent + children share the new TokenSource, then
                    // resume any shared children that paused on Consent and load suggestions.
                    spawn_account(&c, parent.clone(), state::SyncReason::Background);
                    let c2 = c.clone();
                    let pid2 = parent.id.clone();
                    let children: Vec<Account> = tokio::task::spawn_blocking(move || {
                        open_store(&c2)
                            .and_then(|s| s.accounts().ok())
                            .map(|all| all.into_iter().filter(|a| a.parent.as_ref() == Some(&pid2)).collect())
                            .unwrap_or_default()
                    })
                    .await
                    .unwrap_or_default();
                    for child in children {
                        spawn_account_after_auth(&c, child).await;
                    }
                    shared_suggestions(parent.id);
                }
            }
            Outcome::NeedsAdmin { tenant } => {
                let pid = parent.id.clone();
                c.handle.update(move |s, _| {
                    let meta = s.shared.parents.entry(pid).or_default();
                    meta.consent = SharedConsentState::NeedsAdmin { tenant };
                });
            }
            Outcome::Cancelled => {
                let pid = parent.id.clone();
                c.handle.update(move |s, _| {
                    let meta = s.shared.parents.entry(pid).or_default();
                    meta.consent = SharedConsentState::NotConsented;
                });
            }
            Outcome::Failed(msg) => {
                let pid = parent.id.clone();
                c.handle.update(move |s, _| {
                    let meta = s.shared.parents.entry(pid).or_default();
                    meta.consent = SharedConsentState::Failed(msg);
                });
            }
        }
    });
    ctx.allow_shared_oauth.replace(seq, Some(cancel_tx), jh.abort_handle());
}

/// Probes a list of pasted/typed addresses serially (300 ms apart) via the parent's token and
/// streams each row's status back to the Add Shared Mailbox sheet.
pub fn probe_shared_addresses(parent_id: AccountId, seq: u64, addresses: Vec<String>) {
    let Some(ctx) = ctx() else { return };
    ctx.shared_probe_seq.store(seq, Ordering::SeqCst);
    let c = ctx.clone();
    ctx.rt.spawn(async move {
        let c2 = c.clone();
        let pid = parent_id.clone();
        let setup = tokio::task::spawn_blocking(move || {
            let store = open_store(&c2)?;
            let all = store.accounts().ok()?;
            let parent = all.iter().find(|a| a.id == pid)?.clone();
            let gp = graph_provider(&c2, &parent).ok()?;
            Some((parent, all, gp))
        })
        .await
        .ok()
        .flatten();
        let Some((parent, all, gp)) = setup else {
            c.handle.update(move |s, _| {
                if let Some(sh) = s.shared.sheet.as_mut()
                    && sh.probe_seq == seq
                {
                    sh.busy = false;
                    sh.error = Some("Couldn't open Microsoft 365 sign-in for this account.".into());
                }
            });
            return;
        };
        let domain = parent.email.rsplit_once('@').map(|(_, d)| d.to_owned()).unwrap_or_default();
        for (idx, addr) in addresses.iter().enumerate() {
            if c.shared_probe_seq.load(Ordering::SeqCst) != seq {
                return;
            }
            let status = if !pm_core::compose::valid_email(addr) {
                crate::shared::ProbeStatus::Invalid
            } else if let Some(existing) = all.iter().find(|a| a.is_shared() && a.email.eq_ignore_ascii_case(addr)) {
                let via = existing.auth_account(&all).map(|p| p.email.clone()).unwrap_or_default();
                crate::shared::ProbeStatus::AlreadyAdded { via }
            } else {
                if idx > 0 {
                    tokio::time::sleep(Duration::from_millis(300)).await;
                }
                if c.shared_probe_seq.load(Ordering::SeqCst) != seq {
                    return;
                }
                match gp.probe(addr).await {
                    pm_sync::graph::Probe::Opens { total, unread } => crate::shared::ProbeStatus::Opens { total, unread },
                    pm_sync::graph::Probe::NoAccess => crate::shared::ProbeStatus::NoAccess,
                    pm_sync::graph::Probe::NotFound => crate::shared::ProbeStatus::NotFound { domain: domain.clone() },
                    pm_sync::graph::Probe::Failed(msg) => crate::shared::ProbeStatus::Failed(msg),
                }
            };
            let email_update = addr.clone();
            c.handle.update(move |s, _| {
                if let Some(sh) = s.shared.sheet.as_mut()
                    && sh.probe_seq == seq
                    && let Some(row) = sh.rows.iter_mut().find(|r| r.email == email_update)
                {
                    row.status = status;
                }
            });
        }
        c.handle.update(move |s, _| {
            if let Some(sh) = s.shared.sheet.as_mut()
                && sh.probe_seq == seq
            {
                sh.busy = false;
            }
        });
    });
}

/// Mines candidate shared mailboxes from local mail headers for `parent_id`, drops dismissed and
/// already-added addresses, probes the top 25 serially (300 ms apart), and publishes the verified
/// suggestions to `AppState::shared.suggestions`.
pub fn shared_suggestions(parent_id: AccountId) {
    let Some(ctx) = ctx() else { return };
    let c = ctx.clone();
    let pid_busy = parent_id.clone();
    c.handle.update(move |s, _| {
        s.shared.suggestions_busy.insert(pid_busy);
    });
    ctx.rt.spawn(async move {
        let c2 = c.clone();
        let pid = parent_id.clone();
        let mined = tokio::task::spawn_blocking(move || {
            let store = open_store(&c2)?;
            let all = store.accounts().ok()?;
            let parent = all.iter().find(|a| a.id == pid)?.clone();
            let gp = graph_provider(&c2, &parent).ok()?;
            let own: Vec<String> = vec![parent.email.clone()];
            let mut domains: Vec<String> = Vec::new();
            if let Some((_, d)) = parent.email.rsplit_once('@') {
                domains.push(d.to_ascii_lowercase());
            }
            let dismissed: Vec<String> =
                store.kv_json(&crate::shared::keys::dismissed_suggestions(&pid)).ok().flatten().unwrap_or_default();
            let candidates: Vec<pm_store::SharedCandidate> = store
                .shared_candidates(&pid, &own, &domains)
                .ok()?
                .into_iter()
                .filter(|cand| !dismissed.iter().any(|d| d.eq_ignore_ascii_case(&cand.email)))
                .take(25)
                .collect();
            Some((gp, candidates))
        })
        .await
        .ok()
        .flatten();

        let mut verified = Vec::new();
        if let Some((gp, candidates)) = mined {
            for (idx, cand) in candidates.into_iter().enumerate() {
                if idx > 0 {
                    tokio::time::sleep(Duration::from_millis(300)).await;
                }
                if let pm_sync::graph::Probe::Opens { total, unread } = gp.probe(&cand.email).await {
                    let reason = match cand.reason {
                        pm_store::CandidateReason::SentAs => {
                            let n = cand.sent_count.max(1);
                            format!("you replied as this mailbox {n} time{}", if n == 1 { "" } else { "s" })
                        }
                        pm_store::CandidateReason::RoleAddress => "opens with your sign-in".into(),
                    };
                    verified.push(SharedSuggestion { email: cand.email, name: cand.name, reason, total, unread, selected: true });
                }
            }
        }
        let pid = parent_id;
        c.handle.update(move |s, _| {
            s.shared.suggestions_busy.remove(&pid);
            s.shared.suggestions.insert(pid.clone(), verified);
            if s.shared.onboarding_waiting_suggestions.as_ref() == Some(&pid) {
                s.shared.onboarding_waiting_suggestions = None;
            }
        });
    });
}

/// Probes, checks the plan limit as a batch, inserts, learns send mode, and starts syncing one or
/// more shared mailboxes under `parent_id`.
pub fn add_shared_mailboxes(parent_id: AccountId, items: Vec<(String, Option<String>)>) {
    let Some(ctx) = ctx() else { return };
    let c = ctx.clone();
    ctx.rt.spawn(async move {
        let c2 = c.clone();
        let pid = parent_id.clone();
        let prep = tokio::task::spawn_blocking(move || {
            let store = open_store(&c2)?;
            let all = store.accounts().ok()?;
            let parent = all.iter().find(|a| a.id == pid)?.clone();
            let gp = graph_provider(&c2, &parent).ok()?;
            Some((parent, all, gp))
        })
        .await
        .ok()
        .flatten();
        let Some((parent, all, gp)) = prep else {
            c.handle.update(|s, _| {
                if let Some(sh) = s.shared.sheet.as_mut() {
                    sh.adding = false;
                    sh.error = Some("Parent Microsoft 365 account not found.".into());
                }
            });
            return;
        };

        // 1. Probe each candidate serially (300 ms apart), rejecting duplicates under any parent.
        let mut verified: Vec<(String, Option<String>)> = Vec::new();
        for (idx, (raw_addr, suggested_name)) in items.into_iter().enumerate() {
            let addr = raw_addr.trim().to_ascii_lowercase();
            if !pm_core::compose::valid_email(&addr) {
                continue;
            }
            if all.iter().any(|a| a.is_shared() && a.email.eq_ignore_ascii_case(&addr)) {
                continue;
            }
            if idx > 0 {
                tokio::time::sleep(Duration::from_millis(300)).await;
            }
            if matches!(gp.probe(&addr).await, pm_sync::graph::Probe::Opens { .. }) {
                verified.push((addr, suggested_name));
            }
        }
        if verified.is_empty() {
            c.handle.update(|s, _| {
                if let Some(sh) = s.shared.sheet.as_mut() {
                    sh.adding = false;
                    sh.error = Some("None of those addresses could be opened with this sign-in.".into());
                }
            });
            return;
        }

        // 2. Plan-limit batch check (option A: 1 : 1). Add as many as fit; open plan sheet for overflow.
        let (fits, overflow, used, limit) = match c.mailbox_allowed_batch(verified.len()).await {
            Ok(v) => v,
            Err(msg) => {
                c.handle.update(move |s, _| {
                    if let Some(sh) = s.shared.sheet.as_mut() {
                        sh.adding = false;
                        sh.error = Some(msg);
                    }
                });
                return;
            }
        };

        let to_add: Vec<(String, Option<String>)> = verified.iter().take(fits).cloned().collect();
        let overflow_first = verified.get(fits).map(|(e, _)| e.clone());

        // 3. Insert accounts + default identities + AccountPrefs::for_account(true).
        let mut added_accounts: Vec<Account> = Vec::new();
        for (addr, suggested_name) in to_add {
            let c2 = c.clone();
            let pid = parent.id.clone();
            let display = suggested_name.filter(|n| !n.trim().is_empty()).unwrap_or_else(|| crate::shared::default_display_name(&addr));
            let created = tokio::task::spawn_blocking(move || -> Result<Account, String> {
                let store = open_store(&c2).ok_or("couldn't open the local store")?;
                let id = AccountId::new(pm_crypto::random_token(9).map_err(|e| e.to_string())?);
                let color = store.next_account_color().map_err(|e| e.to_string())?;
                let account = Account {
                    id: id.clone(),
                    provider: ProviderKind::Graph,
                    email: addr.clone(),
                    display_name: Some(display.clone()),
                    color,
                    imap: None,
                    aliases: vec![],
                    parent: Some(pid),
                    send_mode: SendMode::Unknown,
                };
                store.upsert_account(&account).map_err(|e| e.to_string())?;
                store
                    .upsert_identity(&pm_core::Identity {
                        id: 0,
                        account: id,
                        email: addr,
                        name: Some(display),
                        signature: None,
                        is_default: true,
                    })
                    .map_err(|e| e.to_string())?;
                persist_provider_choice(&store, &account, crate::state::ProviderChoice::Microsoft);
                Ok(account)
            })
            .await
            .ok()
            .and_then(Result::ok);

            if let Some(mut acct) = created {
                // 4. Learn send mode from Sent Items (one GET).
                if let Ok(child_gp) = graph_provider(&c, &acct)
                    && let Ok(mode) = child_gp.learn_send_mode().await
                    && mode != SendMode::Unknown
                {
                    acct.send_mode = mode;
                    let c2 = c.clone();
                    let a2 = acct.clone();
                    let _ = tokio::task::spawn_blocking(move || {
                        if let Some(store) = open_store(&c2) {
                            let _ = store.upsert_account(&a2);
                        }
                    })
                    .await;
                }
                added_accounts.push(acct);
            }
        }

        // 5. Spawn sync loops and kick vault sync.
        let added_keys: Vec<(String, String)> = added_accounts.iter().map(|a| (crate::rules::mailbox_key(a), a.email.clone())).collect();
        for acct in &added_accounts {
            spawn_account(&c, acct.clone(), state::SyncReason::Initial);
        }
        if !added_accounts.is_empty() {
            c.notify_write();
            crate::sync::kick();
        }
        let added_count = added_accounts.len();
        let pid_ui = parent.id.clone();
        c.handle.update(move |s, _| {
            for acct in added_accounts {
                if let Some(slot) = s.accounts.iter_mut().find(|a| a.id == acct.id) {
                    *slot = acct;
                } else {
                    s.accounts.push(acct);
                }
            }
            if added_count > 0 {
                s.bump_list_version();
            }
            for (key, email) in &added_keys {
                let mut prefs = crate::settings::AccountPrefs::for_account(true);
                prefs.provider_choice = Some(crate::state::ProviderChoice::Microsoft);
                s.prefs.account_prefs.insert(key.clone(), prefs);
                if let Some(list) = s.shared.suggestions.get_mut(&pid_ui) {
                    list.retain(|sug| !sug.email.eq_ignore_ascii_case(email));
                }
            }
            if !added_keys.is_empty() {
                save_all_prefs(s.prefs.clone(), s.keymap.clone());
            }
            s.shared.sheet = None;
            s.request_snapshot(crate::store_service::Scope::ALL);
            if overflow > 0
                && let Some(lim) = limit
            {
                s.limit = Some(crate::account::Limit::Mailboxes { used: used + added_count as u32, limit: lim, adding: overflow_first });
            }
            if added_count > 0 {
                s.notice = Some((format!("Added {added_count} shared mailbox{}", if added_count == 1 { "" } else { "es" }), false));
            }
        });
        settings_opened(crate::settings::Section::Accounts);
    });
}

/// Retries a `SendDenied` draft from the parent account's default identity (`/me/sendMail`),
/// only after the user explicitly confirmed "Send from <parent> instead".
pub fn retry_send_from_parent(draft_id: String, parent_id: AccountId) {
    let Some(ctx) = ctx() else { return };
    let c = ctx.clone();
    ctx.rt.spawn(async move {
        let c2 = c.clone();
        let did = draft_id.clone();
        let pid = parent_id.clone();
        let ok = tokio::task::spawn_blocking(move || -> Option<()> {
            let store = open_store(&c2)?;
            let parent = store.account(&pid).ok()?;
            let mut draft = store.draft(&did).ok()??;
            let parent_id_entry = store.identities(&pid).ok().and_then(|v| v.into_iter().find(|i| i.is_default));
            let from_name = parent_id_entry.as_ref().and_then(|i| i.name.clone()).or_else(|| parent.display_name.clone());
            let from_email = parent_id_entry.map(|i| i.email).unwrap_or_else(|| parent.email.clone());
            draft.account = parent.id.clone();
            draft.from = pm_core::Address::new(from_name.as_deref(), from_email);
            draft.error = None;
            draft.state = pm_core::DraftState::Draft;
            store.save_draft(&draft).ok()?;
            store.queue_draft(&draft.id, crate::compose::now()).ok()?;
            c2.notify_write();
            Some(())
        })
        .await
        .ok()
        .flatten()
        .is_some();
        if ok {
            c.outbox.notify_one();
            c.handle.update(|s, _| s.request_snapshot(crate::store_service::Scope::LIST_AND_COUNTS));
        }
    });
}

#[cfg(test)]
mod prefetch_tests {
    use super::*;
    use pm_core::{Address, Flags, Mailbox, MailboxId, MessageId, MessageMeta, ThreadId};

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(tag: &str) -> Self {
            let uniq = pm_crypto::random_token(6).expect("token");
            let path = std::env::temp_dir().join(format!("penmail-w5-{tag}-{uniq}"));
            std::fs::create_dir_all(&path).expect("mkdir");
            Self(path)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn seed_account(store: &mut Store, id: &str, email: &str) -> (AccountId, MailboxId) {
        let aid = AccountId::new(id);
        let acct = Account {
            id: aid.clone(),
            provider: ProviderKind::Imap,
            email: email.into(),
            display_name: None,
            color: 0,
            imap: None,
            aliases: Vec::new(),
            parent: None,
            send_mode: SendMode::Unknown,
        };
        store.upsert_account(&acct).expect("acct");
        let mb = Mailbox {
            id: MailboxId::for_remote(&aid, "INBOX"),
            account: aid.clone(),
            remote_name: "INBOX".into(),
            name: "Inbox".into(),
            role: MailboxRole::Inbox,
            uid_validity: Some(1),
            unread: 0,
            total: 0,
        };
        store.upsert_mailbox(&mb).expect("mb");
        (aid, mb.id)
    }

    fn mk_meta(aid: &AccountId, mb: &MailboxId, uid: u32, date: i64, size: u32, seen: bool) -> MessageMeta {
        let id = MessageId::imap(mb, 1, uid);
        MessageMeta {
            thread: ThreadId::new(id.as_str()),
            id,
            account: aid.clone(),
            mailbox: mb.clone(),
            uid,
            remote_id: None,
            message_id: Some(format!("<m-{aid}-{uid}@lakeside.example>")),
            in_reply_to: None,
            references: Vec::new(),
            from: Some(Address::new(Some("Mira Santos"), "mira@lakeside.example")),
            to: vec![Address::new(Some("Alex Rivera"), "alex@northwind.example")],
            cc: Vec::new(),
            subject: format!("Update #{uid}"),
            snippet: String::new(),
            date,
            flags: Flags { seen, ..Flags::default() },
            size,
            has_attachments: false,
        }
    }

    #[tokio::test]
    async fn prefetch_fetches_50_unread_respects_low_power_size_trim_and_25mb_cap() {
        let dir = TempDir::new("prefetch");
        let key = StoreKey::generate().expect("key");
        let open = {
            let p = dir.0.clone();
            let k = key.clone();
            move || Store::open(&p, k.clone()).ok()
        };

        let (a1, mb1) = {
            let mut s = open().expect("store");
            let (a1, mb1) = seed_account(&mut s, "a1", "alex@northwind.example");
            let mut msgs = Vec::new();
            // 55 unread messages (#1..=55), plus #56 seen, plus #57 unknown-size oversized (300 KB).
            for uid in 1..=55_u32 {
                msgs.push(mk_meta(&a1, &mb1, uid, 10_000 + i64::from(uid) * 10, 2_048, false));
            }
            msgs.push(mk_meta(&a1, &mb1, 56, 20_000, 2_048, true));
            msgs.push(mk_meta(&a1, &mb1, 57, 20_100, 0, false)); // unknown size -> 300 KB on wire
            s.upsert_messages(&mut msgs).expect("upsert");
            (a1, mb1)
        };

        // Low Power Mode or offline blocks prefetch completely.
        let calls = Arc::new(AtomicU64::new(0));
        let stats_lpm = prefetch_account_with_fetcher(
            open.clone(),
            {
                let calls = calls.clone();
                move |_chunk, _max_msg, _max_tot| {
                    calls.fetch_add(1, Ordering::Relaxed);
                    async { pm_sync::PrefetchBatch::default() }
                }
            },
            &a1,
            None,
            None,
            || false,
            |_| {},
        )
        .await;
        assert_eq!(stats_lpm.fetched, 0);
        assert!(!stats_lpm.completed);
        assert_eq!(calls.load(Ordering::Relaxed), 0);

        // Online + not Low Power Mode: newest 50 unread are #57 (oversized) and #55..=#7 (49 normal).
        let oversize_id = MessageId::imap(&mb1, 1, 57);
        let stats = prefetch_account_with_fetcher(
            open.clone(),
            {
                let oversize_id = oversize_id.clone();
                let calls = calls.clone();
                move |chunk: Vec<pm_core::MessageMeta>, max_msg, _max_tot| {
                    calls.fetch_add(1, Ordering::Relaxed);
                    let mut out = pm_sync::PrefetchBatch::default();
                    for m in &chunk {
                        if m.id == oversize_id {
                            out.oversized.push((m.id.clone(), (max_msg + 10_000) as u32));
                        } else {
                            let body = format!(
                                "From: Mira Santos <mira@lakeside.example>\r\nSubject: {}\r\n\r\nOffline body token-{}.\r\n",
                                m.subject, m.uid
                            );
                            out.fetched.push((m.id.clone(), body.into_bytes()));
                        }
                    }
                    async move { out }
                }
            },
            &a1,
            None,
            None,
            || true,
            |_| {},
        )
        .await;
        assert_eq!(stats.fetched, 49);
        assert_eq!(stats.skipped_oversized, 1);
        assert!(stats.completed);

        // Verify offline availability & full-text body search on prefetched bodies.
        {
            let s = open().expect("store");
            for uid in 7..=55_u32 {
                let id = MessageId::imap(&mb1, 1, uid);
                let raw = s.body(&id).expect("body").expect("prefetched body must exist offline");
                assert!(String::from_utf8_lossy(&raw).contains(&format!("Offline body token-{uid}")));
            }
            // Older than the newest 50 unread (#1..=6), seen (#56), and oversized (#57) were not cached.
            assert!(s.body(&MessageId::imap(&mb1, 1, 6)).expect("body").is_none());
            assert!(s.body(&MessageId::imap(&mb1, 1, 56)).expect("body").is_none());
            assert!(s.body(&oversize_id).expect("body").is_none());
            assert_eq!(s.search("token-55", 5).expect("fts").len(), 1);
        }

        // Second pass makes ZERO fetches (already cached + oversized size recorded).
        calls.store(0, Ordering::Relaxed);
        let stats2 = prefetch_account_with_fetcher(
            open.clone(),
            {
                let calls = calls.clone();
                move |_chunk, _max_msg, _max_tot| {
                    calls.fetch_add(1, Ordering::Relaxed);
                    async { pm_sync::PrefetchBatch::default() }
                }
            },
            &a1,
            None,
            None,
            || true,
            |_| {},
        )
        .await;
        assert_eq!(stats2.fetched, 0);
        assert_eq!(calls.load(Ordering::Relaxed), 0);

        // trim_cached_bodies evicts older bodies and prefetch must NOT re-download them.
        {
            let s = open().expect("store");
            let (evicted, _) = s.trim_cached_bodies(10_300).expect("trim");
            assert!(evicted > 0);
        }
        let stats3 = prefetch_account_with_fetcher(
            open.clone(),
            {
                let calls = calls.clone();
                move |_chunk, _max_msg, _max_tot| {
                    calls.fetch_add(1, Ordering::Relaxed);
                    async { pm_sync::PrefetchBatch::default() }
                }
            },
            &a1,
            None,
            None,
            || true,
            |_| {},
        )
        .await;
        assert_eq!(stats3.fetched, 0);
        assert_eq!(calls.load(Ordering::Relaxed), 0);

        // 25 MiB total cap across multiple accounts (each message 240 KiB, 3 accounts * 50 = ~36 MiB).
        let dir2 = TempDir::new("prefetch-25mb");
        let open2 = {
            let p = dir2.0.clone();
            let k = key.clone();
            move || Store::open(&p, k.clone()).ok()
        };
        let mut account_ids = Vec::new();
        {
            let mut s = open2().expect("store2");
            for acct_idx in 1..=3 {
                let (aid, mb) = seed_account(&mut s, &format!("cap-{acct_idx}"), &format!("u{acct_idx}@northwind.example"));
                let mut msgs = Vec::new();
                for uid in 1..=50_u32 {
                    msgs.push(mk_meta(&aid, &mb, uid, 50_000 + i64::from(uid), 240 * 1024, false));
                }
                s.upsert_messages(&mut msgs).expect("upsert cap");
                account_ids.push(aid);
            }
        }
        let big_payload = format!("From: a@b.example\r\nSubject: Big\r\n\r\n{}", "X".repeat(240 * 1024 - 40)).into_bytes();
        let mut total_fetched = 0usize;
        for aid in &account_ids {
            let payload = big_payload.clone();
            let st = prefetch_account_with_fetcher(
                open2.clone(),
                move |chunk: Vec<pm_core::MessageMeta>, _max_msg, max_tot| {
                    let mut batch = pm_sync::PrefetchBatch::default();
                    let mut used = 0u64;
                    for m in &chunk {
                        let len = payload.len() as u64;
                        if used + len <= max_tot {
                            used += len;
                            batch.fetched.push((m.id.clone(), payload.clone()));
                        }
                    }
                    async move { batch }
                },
                aid,
                None,
                None,
                || true,
                |_| {},
            )
            .await;
            total_fetched += st.fetched;
        }
        let cached_bytes = open2().expect("store2").cached_bodies_bytes().expect("bytes");
        assert!(cached_bytes <= PREFETCH_MAX_TOTAL_BYTES, "cached_bytes {cached_bytes} exceeded 25 MiB cap");
        assert!((100..=110).contains(&total_fetched), "expected ~106 bodies of 240 KiB within 25 MiB, got {total_fetched}");
    }

    #[cfg(target_os = "macos")]
    fn current_phys_footprint_bytes() -> u64 {
        let pid = std::process::id().to_string();
        let out = std::process::Command::new("/usr/bin/footprint").args(["-f", "bytes", "--noCategories", "-p", &pid]).output();
        if let Ok(o) = out
            && o.status.success()
        {
            let text = String::from_utf8_lossy(&o.stdout);
            for line in text.lines() {
                if let Some(rest) = line.split("phys_footprint:").nth(1)
                    && let Some(tok) = rest.split_whitespace().next()
                    && let Ok(n) = tok.replace(',', "").parse::<u64>()
                {
                    return n;
                }
            }
        }
        panic!("could not measure macOS phys_footprint");
    }

    /// End-to-end WP-5 acceptance verification against local GreenMail (`scripts/test-mail-server.sh start`):
    /// 1. Prefetches 50 newest unread (> 64 KB each so header-sync does not pre-cache them), verifies
    ///    all 50 open offline with full bodies.
    /// 2. Measures j/k through 20 messages (before vs after): verifies < 50 ms for >= 95% (no skeleton).
    /// 3. Measures selecting a 5 MB attachment message (< 2 ms main-thread time) and footprint delta
    ///    after viewing 50 attachment-bearing messages (<= +64 MB).
    #[tokio::test]
    #[ignore = "needs a local GreenMail (scripts/test-mail-server.sh start)"]
    async fn wp5_acceptance_greenmail_and_5mb_attachments() {
        use base64::Engine as _;
        use pm_core::{Endpoint, Security};
        use pm_sync::Provider as _;
        use pm_sync::imap::ImapProvider;

        // 1) Create an isolated GreenMail test account with 55 unread 80 KB HTML emails.
        let user =
            format!("wp5{}@fernhill.example", pm_crypto::random_token(6).expect("tok").to_ascii_lowercase().replace(['-', '_'], "x"));
        let pass = "app-password-1";
        {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            let body = format!(r#"{{"email":"{user}","login":"{user}","password":"{pass}"}}"#);
            let req = format!(
                "POST /api/user HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let mut s = tokio::net::TcpStream::connect(("127.0.0.1", 8080)).await.expect("greenmail api");
            s.write_all(req.as_bytes()).await.expect("write");
            let mut resp = String::new();
            s.read_to_string(&mut resp).await.expect("read");
            assert!(resp.starts_with("HTTP/1.1 200"), "GreenMail create user failed: {resp}");
        }
        let imap_settings = ImapSettings {
            imap: Endpoint::new("127.0.0.1", 3143, Security::Plain),
            smtp: Endpoint::new("127.0.0.1", 3025, Security::Plain),
            username: user.clone(),
        };
        let aid = AccountId::new("wp5-acc");
        let provider = ImapProvider::new(aid.clone(), imap_settings.clone(), pass.into());
        let html_pad = "<p>Quarterly operational metrics and engineering milestones for Northwind.</p>".repeat(1100);
        for i in 1..=55_u32 {
            let raw = format!(
                "From: Mira Santos <mira@lakeside.example>\r\nTo: {user}\r\nSubject: Sprint digest #{i}\r\n\
                 Date: Fri, 04 Dec 2026 09:{:02}:{:02} -0500\r\nMessage-ID: <wp5-{i}@lakeside.example>\r\n\
                 Authentication-Results: mx.northwind.example; spf=pass; dkim=pass; dmarc=pass\r\n\
                 Content-Type: text/html; charset=utf-8\r\n\r\n\
                 <html><body><h1>Digest #{i}</h1><p>Full body marker WP5-BODY-{i}.</p>{html_pad}</body></html>\r\n",
                i / 60,
                i % 60
            );
            provider.append("INBOX", raw.as_bytes(), false).await.expect("append");
        }

        let dir = TempDir::new("wp5-accept");
        let key = StoreKey::generate().expect("key");
        let open = {
            let p = dir.0.clone();
            let k = key.clone();
            move || Store::open(&p, k.clone()).ok()
        };
        let account = Account {
            id: aid.clone(),
            provider: ProviderKind::Imap,
            email: user.clone(),
            display_name: Some("Alex Rivera".into()),
            color: 0,
            imap: Some(imap_settings),
            aliases: Vec::new(),
            parent: None,
            send_mode: SendMode::Unknown,
        };
        {
            let mut store = open().expect("store");
            store.upsert_account(&account).expect("upsert acct");
            let report = pm_sync::sync_account(&provider, &account, &mut store, 100).await.expect("sync");
            assert_eq!(report.new_messages, 55);
        }

        // Baseline "before": uncached message requires network fetch + legacy 4x parse + bounce scan.
        let list = open().expect("store").list(&pm_store::ListFilter::AllInboxes, 60).expect("list");
        assert_eq!(list.len(), 55);
        let mut before_jk_ms = Vec::new();
        for item in &list[..20] {
            let t0 = std::time::Instant::now();
            let raw = provider.fetch_raw(&item.meta).await.expect("fetch_raw");
            let mime_parts = pm_sync::parse::attachments(&item.meta.id, &raw);
            let _auth = pm_sync::parse::parse(&raw).auth_results;
            let _inv = pm_sync::parse::calendar_invite(&raw);
            let _rendered = crate::reader_state::render_body_for_reader(&item.meta.id, &raw, false, &mime_parts);
            let _bounce = pm_sync::dsn::parse_bounce(&raw);
            before_jk_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
        }

        // Run WP-5 background prefetch (newest 50 unread).
        let t_pf = std::time::Instant::now();
        let pf_stats = prefetch_account_with_provider(open.clone(), &provider, &aid, || true, |_| {}).await;
        let pf_elapsed = t_pf.elapsed();
        assert_eq!(pf_stats.fetched, 50, "must prefetch all 50 newest unread");

        // Acceptance 3 (offline): drop provider completely and open all 50 newest unread from local store.
        drop(provider);
        let mut offline_ok = 0usize;
        for (i, item) in list[..50].iter().enumerate() {
            let store = open().expect("store");
            let raw = store.body(&item.meta.id).expect("body").expect("must be cached offline");
            let prep = crate::reader_state::prepare_parsed_body(
                item,
                &raw,
                false,
                false,
                Vec::new(),
                None,
                Vec::new(),
                Vec::new(),
                std::slice::from_ref(&user),
                1_796_395_260,
                time::UtcOffset::UTC,
                Vec::new,
            );
            let expected_num = 55 - i;
            assert!(
                prep.body.text.as_deref().unwrap_or("").contains(&format!("WP5-BODY-{expected_num}")),
                "offline body missing marker for #{expected_num}"
            );
            offline_ok += 1;
        }
        assert_eq!(offline_ok, 50);

        // Acceptance 1 (j/k through 20 messages): cold-LRU (prefetched on disk -> worker -> apply)
        // AND warm-LRU (second pass back with k).
        let mut app = AppState::new();
        app.accounts = vec![account.clone()];
        app.items = list.clone();
        let mut after_jk_cold_lru_ms = Vec::new();
        let mut after_jk_main_thread_ms = Vec::new();
        for idx in 0..20 {
            let item = app.items[idx].clone();
            let t_total = std::time::Instant::now();
            let open_bg = open.clone();
            let item_bg = item.clone();
            let user_bg = user.clone();
            let prepared = tokio::task::spawn_blocking(move || {
                let store = open_bg().expect("store");
                let raw = store.body(&item_bg.meta.id).expect("body").expect("prefetched");
                crate::reader_state::prepare_parsed_body(
                    &item_bg,
                    &raw,
                    false,
                    false,
                    store.attachments(&item_bg.meta.id).unwrap_or_default(),
                    store.auth_results(&item_bg.meta.id).ok().flatten(),
                    Vec::new(),
                    Vec::new(),
                    &[user_bg],
                    1_796_395_260,
                    time::UtcOffset::UTC,
                    Vec::new,
                )
            })
            .await
            .expect("join");
            let t_main = std::time::Instant::now();
            app.selected = Some(idx);
            app.reader.load_seq = (idx + 1) as u64;
            app.apply_prepared_body((idx + 1) as u64, prepared, None);
            after_jk_main_thread_ms.push(t_main.elapsed().as_secs_f64() * 1000.0);
            after_jk_cold_lru_ms.push(t_total.elapsed().as_secs_f64() * 1000.0);
            assert_eq!(app.body.id.as_ref(), Some(&item.meta.id));
            assert!(app.body.text.as_deref().unwrap_or("").contains(&format!("WP5-BODY-{}", 55 - idx)));
            assert!(app.body.html.is_some());
            assert!(!app.sys.reader_skeleton_visible);
        }

        // Second pass (k back through the 20 cached messages -> 20-body LRU hits).
        let mut after_jk_warm_lru_ms = Vec::new();
        for idx in (0..20).rev() {
            let t0 = std::time::Instant::now();
            app.select(idx);
            after_jk_warm_lru_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
            assert_eq!(app.body.id.as_ref(), Some(&app.items[idx].meta.id));
        }

        let under_50_cold = after_jk_cold_lru_ms.iter().filter(|&&ms| ms < 50.0).count();
        let under_50_warm = after_jk_warm_lru_ms.iter().filter(|&&ms| ms < 50.0).count();
        assert!(under_50_cold >= 19, "expected >= 19/20 cold-LRU j/k under 50 ms, got {under_50_cold}/20: {after_jk_cold_lru_ms:?}");
        assert_eq!(under_50_warm, 20, "expected 20/20 warm-LRU j/k under 50 ms");

        // Acceptance 2: 5 MB attachment main-thread time (< 2 ms) + footprint across 50 messages (<= +64 MB).
        let dir_att = TempDir::new("wp5-5mb");
        let open_att = {
            let p = dir_att.0.clone();
            let k = key.clone();
            move || Store::open(&p, k.clone()).ok()
        };
        let payload_5mb = vec![b'P'; 5 * 1024 * 1024];
        let b64_5mb = base64::engine::general_purpose::STANDARD.encode(&payload_5mb);
        let raw_template = format!(
            "From: Jordan Lee <jordan@brightwater.example>\r\nTo: {user}\r\nSubject: Attachment Pack\r\n\
             MIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"wp5att\"\r\n\r\n\
             --wp5att\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nSee attached 5 MB PDF.\r\n\
             --wp5att\r\nContent-Type: application/pdf; name=\"pack.pdf\"\r\n\
             Content-Disposition: attachment; filename=\"pack.pdf\"\r\n\
             Content-Transfer-Encoding: base64\r\n\r\n{b64_5mb}\r\n--wp5att--\r\n"
        );
        let (att_aid, att_mb) = {
            let mut s = open_att().expect("att store");
            let (a, m) = seed_account(&mut s, "att-acc", &user);
            let mut metas = Vec::new();
            for uid in 1..=50_u32 {
                let mut meta = mk_meta(&a, &m, uid, 1_796_395_260 + i64::from(uid), raw_template.len() as u32, false);
                meta.has_attachments = true;
                metas.push(meta);
            }
            s.upsert_messages(&mut metas).expect("upsert 50");
            for meta in &metas {
                s.put_body(&meta.id, raw_template.as_bytes(), "See attached 5 MB PDF.").expect("put 5mb");
            }
            (a, m)
        };
        let _ = (att_aid, att_mb);
        drop(payload_5mb);
        drop(b64_5mb);

        let att_list = open_att().expect("att store").list(&pm_store::ListFilter::AllInboxes, 60).expect("att list");
        assert_eq!(att_list.len(), 50);

        // Baseline "before" on 1 message with 5 MB attachment (legacy main-thread work).
        let legacy_5mb_ms = {
            let store = open_att().expect("att store");
            let item = &att_list[0];
            let t0 = std::time::Instant::now();
            let raw = store.body(&item.meta.id).expect("b").expect("raw");
            let parts = pm_sync::parse::attachments(&item.meta.id, &raw);
            let _auth = pm_sync::parse::parse(&raw).auth_results;
            let _inv = pm_sync::parse::calendar_invite(&raw);
            let _rend = crate::reader_state::render_body_for_reader(&item.meta.id, &raw, false, &parts);
            let _bounce = pm_sync::dsn::parse_bounce(&raw);
            #[cfg(target_os = "macos")]
            for (att, bytes) in &parts {
                if let Ok(p) = crate::macos::quicklook::materialize_temp(item.meta.id.as_str(), &att.id, &att.safe_filename(), bytes) {
                    let _ = std::fs::remove_file(&p);
                }
            }
            t0.elapsed().as_secs_f64() * 1000.0
        };
        drop(raw_template);

        #[cfg(target_os = "macos")]
        let fp_baseline = current_phys_footprint_bytes();

        let mut app_att = AppState::new();
        app_att.items = att_list.clone();
        let mut after_5mb_main_ms = Vec::new();
        for idx in 0..50 {
            let item = app_att.items[idx].clone();
            let open_bg = open_att.clone();
            let item_bg = item.clone();
            let user_bg = user.clone();
            let prepared = tokio::task::spawn_blocking(move || {
                let store = open_bg().expect("att store");
                let raw = store.body(&item_bg.meta.id).expect("b").expect("raw");
                crate::reader_state::prepare_parsed_body(
                    &item_bg,
                    &raw,
                    false,
                    false,
                    Vec::new(),
                    None,
                    Vec::new(),
                    Vec::new(),
                    &[user_bg],
                    1_796_395_260,
                    time::UtcOffset::UTC,
                    Vec::new,
                )
            })
            .await
            .expect("join");
            let t_main = std::time::Instant::now();
            app_att.selected = Some(idx);
            app_att.reader.load_seq = (idx + 1) as u64;
            app_att.apply_prepared_body((idx + 1) as u64, prepared, None);
            after_5mb_main_ms.push(t_main.elapsed().as_secs_f64() * 1000.0);
            assert_eq!(app_att.body.id.as_ref(), Some(&item.meta.id));
            assert_eq!(app_att.reader.attachments.len(), 1);
        }
        assert!(app_att.reader.cached_att_paths.is_empty(), "no temp files materialized during 50 selections");
        assert!(app_att.reader.cached_att_bytes.is_empty(), "no attachment bytes preloaded during 50 selections");

        #[cfg(target_os = "macos")]
        let fp_after_view_50 = current_phys_footprint_bytes();

        // Also stress-test the 64 MiB AttachmentByteCache LRU by loading all 50 x 5 MB attachments.
        for idx in 0..50 {
            let item = &app_att.items[idx];
            let store = open_att().expect("att store");
            let att = pm_core::Attachment {
                id: "mime-0".into(),
                message: item.meta.id.clone(),
                filename: "pack.pdf".into(),
                content_type: "application/pdf".into(),
                size: 5 * 1024 * 1024,
                content_id: None,
                inline: false,
                part_id: Some("mime-0".into()),
            };
            let bytes = crate::reader_state::load_attachment_bytes_from_store(&store, &item.meta.id, &att).expect("att bytes");
            app_att.reader.cached_att_bytes.insert((item.meta.id.clone(), att.id), Arc::from(bytes));
            assert!(app_att.reader.cached_att_bytes.total_bytes() <= crate::reader_state::ATTACHMENT_CACHE_MAX_BYTES);
        }

        #[cfg(target_os = "macos")]
        let fp_after_load_50_atts = current_phys_footprint_bytes();

        let pct = |v: &mut Vec<f64>, p: f64| -> f64 {
            v.sort_by(|a, b| a.total_cmp(b));
            let i = (((v.len() as f64) * p).ceil() as usize).saturating_sub(1).min(v.len() - 1);
            v[i]
        };
        let mut b = before_jk_ms;
        let mut c = after_jk_cold_lru_ms;
        let mut w = after_jk_warm_lru_ms;
        let mut m5 = after_5mb_main_ms;
        eprintln!("=== WP-5 ACCEPTANCE REPORT (GreenMail + encrypted SQLCipher) ===");
        eprintln!(
            "Prefetch 50 x 80 KB unread: {} fetched in {:.1} ms ({} bytes)",
            pf_stats.fetched,
            pf_elapsed.as_secs_f64() * 1000.0,
            pf_stats.bytes_added
        );
        eprintln!("Offline 50 newest unread opened: {offline_ok}/50");
        eprintln!(
            "j/k 20 msgs BEFORE (network+4x parse+DSN): p50={:.2} ms, p95={:.2} ms, max={:.2} ms",
            pct(&mut b, 0.50),
            pct(&mut b, 0.95),
            pct(&mut b, 1.0)
        );
        eprintln!(
            "j/k 20 msgs AFTER cold-LRU (worker):       p50={:.2} ms, p95={:.2} ms, max={:.2} ms ({under_50_cold}/20 < 50 ms)",
            pct(&mut c, 0.50),
            pct(&mut c, 0.95),
            pct(&mut c, 1.0)
        );
        eprintln!(
            "j/k 20 msgs AFTER warm-LRU (20-body LRU):  p50={:.3} ms, p95={:.3} ms, max={:.3} ms ({under_50_warm}/20 < 50 ms)",
            pct(&mut w, 0.50),
            pct(&mut w, 0.95),
            pct(&mut w, 1.0)
        );
        eprintln!("5 MB att select main-thread BEFORE:        {legacy_5mb_ms:.2} ms");
        eprintln!(
            "5 MB att select main-thread AFTER (50x):   p50={:.3} ms, p95={:.3} ms, max={:.3} ms",
            pct(&mut m5, 0.50),
            pct(&mut m5, 0.95),
            pct(&mut m5, 1.0)
        );
        eprintln!(
            "Attachment LRU after 50 x 5 MiB loads:     {} entries, {:.1} MiB",
            app_att.reader.cached_att_bytes.len(),
            app_att.reader.cached_att_bytes.total_bytes() as f64 / (1024.0 * 1024.0)
        );
        #[cfg(target_os = "macos")]
        {
            let delta_view_mb = (fp_after_view_50 as f64 - fp_baseline as f64) / (1024.0 * 1024.0);
            let delta_load_mb = (fp_after_load_50_atts as f64 - fp_baseline as f64) / (1024.0 * 1024.0);
            eprintln!(
                "Footprint baseline={:.1} MiB, after viewing 50x5MB={:.1} MiB (delta {:+.1} MiB), after loading all 50x5MB into LRU={:.1} MiB (delta {:+.1} MiB)",
                fp_baseline as f64 / (1024.0 * 1024.0),
                fp_after_view_50 as f64 / (1024.0 * 1024.0),
                delta_view_mb,
                fp_after_load_50_atts as f64 / (1024.0 * 1024.0),
                delta_load_mb,
            );
            assert!(delta_view_mb <= 64.0, "viewing 50x5MB exceeded +64 MiB: {delta_view_mb:.1} MiB");
            // Even after explicitly loading all 50x5 MiB attachments (250 MiB total), resident
            // footprint stays bounded by the 64 MiB LRU plus ~16 MiB macOS allocator headroom.
            assert!(delta_load_mb <= 80.0, "loading 50x5MB attachments into 64 MiB LRU leaked memory: {delta_load_mb:.1} MiB");
        }
        assert!(pct(&mut m5, 0.95) < 2.0, "5 MB attachment main-thread time exceeded 2 ms");
    }
}
