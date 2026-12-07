//! Mocked sync cadence, trigger, fresh-mail notification, IMAP hardening, Resend peek,
//! concurrency, token reuse, and pairing-watch tests (all under `tokio::time::pause()`, zero network).
#![allow(clippy::unwrap_used)]

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use pm_core::{Account, AccountId, Address, Mailbox, MailboxId, MailboxRole, MessageMeta, ProviderKind};
use pm_crypto::Error as KeychainError;
use pm_crypto::keychain::{Memory, Scope, SecretStore};
use pm_store::{Store, StoreKey};
use pm_sync::fake_imap::FakeImap;
use pm_sync::graph::GraphProvider;
use pm_sync::graph::oauth::TokenSource;
use pm_sync::resend::ResendProvider;
use serde_json::json;
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

use crate::activity::{Activity, PowerProbe, PowerSnapshot};
use crate::macos::notify::NotifyPrefs;
use crate::macos::reachability::PathEvent;
use crate::state::SyncReason;
use crate::worker::{
    AccountControl, AccountLoopEnv, AccountLoopState, AccountProvider, ActivityHub, PassKind, SyncUiSink, run_account_loop, run_sync_pass,
};

#[derive(Debug)]
struct FixedPowerProbe(Mutex<PowerSnapshot>);

impl FixedPowerProbe {
    fn new(snap: PowerSnapshot) -> Arc<Self> {
        Arc::new(Self(Mutex::new(snap)))
    }
}

impl PowerProbe for FixedPowerProbe {
    fn snapshot(&self) -> PowerSnapshot {
        *self.0.lock().unwrap()
    }
}

#[derive(Default)]
struct TestUiSink {
    updates: AtomicUsize,
    quiet_updates: AtomicUsize,
    quiet_successes: Mutex<Vec<(AccountId, i64)>>,
    gate: crate::worker::QuietSyncGate,
    offline: AtomicBool,
    should_notify_calls: AtomicUsize,
    ruled_total: AtomicUsize,
    notified: Mutex<Vec<MessageMeta>>,
    fresh_seen: Mutex<Vec<MessageMeta>>,
    errors: Mutex<Vec<String>>,
    error_kinds: Mutex<Vec<(pm_sync::ErrorKind, Option<u64>)>>,
    push_states: Mutex<std::collections::HashMap<AccountId, Option<pm_core::PushState>>>,
    prefetch_saved_ids: Mutex<Vec<pm_core::MessageId>>,
    backfill_reloads: AtomicUsize,
}

impl TestUiSink {
    fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn update_count(&self) -> usize {
        self.updates.load(Ordering::SeqCst)
    }

    fn quiet_update_count(&self) -> usize {
        self.quiet_updates.load(Ordering::SeqCst)
    }

    fn quiet_success_count(&self) -> usize {
        self.quiet_successes.lock().unwrap().len()
    }

    fn seed_last_sync(&self, unix_secs: Option<i64>) {
        self.gate.seed_last_sync(unix_secs);
    }

    fn set_offline(&self, offline: bool) {
        self.offline.store(offline, Ordering::Release);
        self.gate.set_online(!offline);
    }

    fn reset_counts(&self) {
        self.updates.store(0, Ordering::SeqCst);
        self.quiet_updates.store(0, Ordering::SeqCst);
        self.quiet_successes.lock().unwrap().clear();
        self.should_notify_calls.store(0, Ordering::SeqCst);
        self.ruled_total.store(0, Ordering::SeqCst);
        self.notified.lock().unwrap().clear();
        self.fresh_seen.lock().unwrap().clear();
    }
}

impl SyncUiSink for TestUiSink {
    fn start_sync(&self, _id: &AccountId, reason: SyncReason) {
        if reason != SyncReason::Background {
            self.updates.fetch_add(1, Ordering::SeqCst);
        }
    }

    fn finish_sync(&self, account: &Account, _reason: SyncReason, _changed: bool, fresh_inbox: Vec<MessageMeta>, ruled: usize) {
        self.gate.record_full_success(&account.id, 0);
        self.offline.store(false, Ordering::Release);
        self.updates.fetch_add(1, Ordering::SeqCst);
        self.ruled_total.fetch_add(ruled, Ordering::SeqCst);
        let prefs = NotifyPrefs::default();
        let own = vec![account.email.clone()];
        let muted = std::collections::HashSet::new();
        let blocked = std::collections::HashSet::new();
        for msg in &fresh_inbox {
            self.should_notify_calls.fetch_add(1, Ordering::SeqCst);
            if crate::macos::notify::should_notify(&prefs, msg, &account.email, &own, &muted, &blocked, 12 * 60).is_some() {
                self.notified.lock().unwrap().push(msg.clone());
            }
        }
        self.fresh_seen.lock().unwrap().extend(fresh_inbox);
    }

    fn record_quiet_success(&self, id: &AccountId, now_unix: i64) {
        self.quiet_successes.lock().unwrap().push((id.clone(), now_unix));
        let online = !self.offline.load(Ordering::Acquire);
        if self.gate.take_quiet_update(id, now_unix, online) {
            self.quiet_updates.fetch_add(1, Ordering::SeqCst);
            self.offline.store(false, Ordering::Release);
        }
    }

    fn record_sync_error(&self, account: &Account, err: &pm_sync::Error, retry_secs: Option<u64>) {
        let kind = err.classify();
        self.gate.note_error(&account.id);
        if matches!(kind, pm_sync::ErrorKind::Auth { .. })
            && let Some(parent_id) = &account.parent
        {
            self.gate.note_error(parent_id);
        }
        self.updates.fetch_add(1, Ordering::SeqCst);
        self.errors.lock().unwrap().push(err.to_string());
        self.error_kinds.lock().unwrap().push((kind, retry_secs));
    }

    fn backfill_reloaded(&self) {
        self.backfill_reloads.fetch_add(1, Ordering::SeqCst);
    }

    fn backfill_finished(&self, _id: &AccountId, _reason: SyncReason) {}

    fn set_push_state(&self, id: &AccountId, state: Option<pm_core::PushState>) {
        self.push_states.lock().unwrap().insert(id.clone(), state);
    }

    fn prefetch_saved(&self, saved_ids: Vec<pm_core::MessageId>) {
        self.prefetch_saved_ids.lock().unwrap().extend(saved_ids);
    }
}

struct CountingSecrets {
    inner: Memory,
    writes: Arc<AtomicUsize>,
}

impl std::fmt::Debug for CountingSecrets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CountingSecrets").field("writes", &self.writes.load(Ordering::SeqCst)).finish()
    }
}

impl SecretStore for CountingSecrets {
    fn get(&self, service: &str, account: &str, scope: Scope) -> std::result::Result<Option<zeroize::Zeroizing<Vec<u8>>>, KeychainError> {
        self.inner.get(service, account, scope)
    }

    fn set(&self, service: &str, account: &str, secret: &[u8], scope: Scope) -> std::result::Result<(), KeychainError> {
        self.writes.fetch_add(1, Ordering::SeqCst);
        self.inner.set(service, account, secret, scope)
    }

    fn delete(&self, service: &str, account: &str, scope: Scope) -> std::result::Result<(), KeychainError> {
        self.inner.delete(service, account, scope)
    }
}

fn temp_store_opener() -> (tempfile::TempDir, Arc<dyn Fn() -> Option<Store> + Send + Sync>) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().to_path_buf();
    let key = StoreKey::from_bytes([42u8; 32]);
    let opener = Arc::new(move || Store::open(&path, key.clone()).ok());
    (dir, opener)
}

fn graph_account() -> Account {
    Account {
        id: AccountId::new("g1"),
        provider: ProviderKind::Graph,
        email: "support@fernhill.example".into(),
        display_name: Some("Fernhill Support".into()),
        color: 1,
        imap: None,
        aliases: vec![],
        parent: None,
        send_mode: pm_core::SendMode::Unknown,
    }
}

fn resend_account() -> Account {
    Account {
        id: AccountId::new("r1"),
        provider: ProviderKind::Resend,
        email: "hello@harbor.example".into(),
        display_name: Some("Harbor".into()),
        color: 2,
        imap: None,
        aliases: vec![],
        parent: None,
        send_mode: pm_core::SendMode::Unknown,
    }
}

fn imap_account() -> Account {
    Account {
        id: AccountId::new("i1"),
        provider: ProviderKind::Imap,
        email: "alex@northwind.example".into(),
        display_name: Some("Northwind".into()),
        color: 3,
        imap: Some(pm_core::ImapSettings {
            imap: pm_core::Endpoint::new("fake.imap.example", 993, pm_core::Security::Plain),
            smtp: pm_core::Endpoint::new("fake.smtp.example", 465, pm_core::Security::Plain),
            username: "alex@northwind.example".into(),
        }),
        aliases: vec![],
        parent: None,
        send_mode: pm_core::SendMode::Unknown,
    }
}

fn seed_graph_folders(store: &Store, account: &Account, base: &str, include_non_inbox: bool) {
    store.upsert_account(account).unwrap();
    let folders: Vec<(&str, &str, MailboxRole)> = if include_non_inbox {
        vec![
            ("AQMkAInbox", "Inbox", MailboxRole::Inbox),
            ("AQMkASent", "Sent Items", MailboxRole::Sent),
            ("AQMkADrafts", "Drafts", MailboxRole::Drafts),
            ("AQMkAArchive", "Archive", MailboxRole::Archive),
            ("AQMkADeleted", "Deleted Items", MailboxRole::Trash),
        ]
    } else {
        vec![("AQMkAInbox", "Inbox", MailboxRole::Inbox)]
    };
    for (remote, name, role) in folders {
        let mb = Mailbox {
            id: MailboxId::for_remote(&account.id, remote),
            account: account.id.clone(),
            remote_name: remote.into(),
            name: name.into(),
            role,
            uid_validity: None,
            unread: 0,
            total: 10,
        };
        store.upsert_mailbox(&mb).unwrap();
        let tok = format!("{base}/me/mailFolders/{remote}/messages/delta?$deltatoken=dt-{remote}-0");
        store.set_sync_token(&mb.id, Some(&tok)).unwrap();
        store.set_backfill_done(&mb.id, true).unwrap();
    }
}

async fn mount_token_endpoint(server: &MockServer, hits: Arc<AtomicUsize>) {
    struct TokenResponder(Arc<AtomicUsize>);
    impl Respond for TokenResponder {
        fn respond(&self, _: &Request) -> ResponseTemplate {
            let n = self.0.fetch_add(1, Ordering::SeqCst) + 1;
            ResponseTemplate::new(200).set_body_json(json!({
                "access_token": format!("at-{n}"),
                "refresh_token": format!("rt-{n}"),
                "expires_in": 3600
            }))
        }
    }
    Mock::given(method("POST")).and(path("/token")).respond_with(TokenResponder(hits)).mount(server).await;
}

fn build_graph_provider(account: &Account, base: &str, secrets: pm_crypto::keychain::Shared, http: reqwest::Client) -> GraphProvider {
    let tokens = Arc::new(TokenSource::new(
        http.clone(),
        format!("{base}/token"),
        secrets,
        account.credential_service(),
        account.email.clone(),
        pm_sync::graph::oauth::SCOPES.into(),
    ));
    GraphProvider::new(account.id.clone(), tokens, http).with_base(base)
}

fn iso(unix: i64) -> String {
    time::OffsetDateTime::from_unix_timestamp(unix).unwrap().format(&time::format_description::well_known::Rfc3339).unwrap()
}

/// Builds a `reqwest::Client` safe under `tokio::time::pause()`: disables hyper's 90 s
/// `IdleTask` pool timer (which otherwise registers a Tokio timer that auto-advances paused
/// virtual time while waiting on loopback `wiremock` responses or `spawn_blocking` calls)
/// and skips macOS system-proxy lookup.
fn test_http_client() -> reqwest::Client {
    reqwest::Client::builder().pool_idle_timeout(None).no_proxy().build().unwrap()
}

/// Advances Tokio's paused virtual clock by `total`, stepping directly to each scheduled timer of
/// `run_account_loop` and waiting for every triggered pass (including loopback `wiremock` HTTP
/// I/O, `spawn_blocking` store work, and timer re-arming) to park before advancing again.
/// Uses zero real-time sleeps.
async fn advance_loop_for(ctrl: &AccountControl, total: Duration) {
    let _ = ctrl.wait_parked().await;
    let end = tokio::time::Instant::now() + total;
    loop {
        let (seq, next_timer) = ctrl.wait_parked().await;
        let now = tokio::time::Instant::now();
        if now >= end {
            return;
        }
        match next_timer {
            Some(t) if t <= end => {
                // Let Tokio's paused clock advance directly to `t` (its exact timer-wheel tick)
                // and wait until the triggered pass finishes and the loop parks again. While
                // `run_sync_pass` runs, all select! timers are dropped and `test_http_client()`
                // registers no timers, so the paused clock cannot drift during HTTP or disk work.
                let _ = ctrl.wait_parked_after(seq).await;
            }
            _ => {
                let delta = end.saturating_duration_since(now);
                if !delta.is_zero() {
                    tokio::time::advance(delta).await;
                }
                let _ = ctrl.wait_parked().await;
                return;
            }
        }
    }
}

/// Keeps Tokio's paused virtual clock frozen whenever `ctrl` or its doorbell supervisor is
/// executing off-runtime I/O (`wiremock` loopback HTTP or `spawn_blocking` SQLCipher), so
/// concurrent timers on the other task cannot auto-advance virtual time under heavy CPU load.
struct IoClockGuard(tokio::task::AbortHandle);

impl Drop for IoClockGuard {
    fn drop(&mut self) {
        self.0.abort();
    }
}

fn spawn_io_clock_guard(ctrl: &Arc<AccountControl>) -> IoClockGuard {
    let ctrl = ctrl.clone();
    let jh = tokio::spawn(async move {
        loop {
            if ctrl.is_exited() {
                return;
            }
            if !ctrl.any_busy() {
                let notified = ctrl.busy_notified();
                tokio::pin!(notified);
                notified.as_mut().enable();
                if !ctrl.any_busy() {
                    notified.await;
                    continue;
                }
            }
            while ctrl.any_busy() {
                std::thread::yield_now();
                tokio::task::yield_now().await;
            }
        }
    });
    IoClockGuard(jh.abort_handle())
}

/// Advances Tokio's paused virtual clock by `total` while stepping across both the account loop's
/// timers and the doorbell supervisor's timers (10 min re-IDLE, 55 min token rollover, reconnect
/// backoff), waiting for both to park at every step. Zero wall-clock sleeps.
async fn advance_doorbell_loop_for(ctrl: &AccountControl, total: Duration) {
    let _ = ctrl.wait_all_parked().await;
    let end = tokio::time::Instant::now() + total;
    loop {
        let ((lseq, ltimer), (dseq, dtimer)) = ctrl.wait_all_parked().await;
        let now = tokio::time::Instant::now();
        if now >= end {
            return;
        }
        let next = match (ltimer, dtimer) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        match next {
            Some(t) if t <= end => {
                let _ = ctrl.wait_any_parked_after(lseq, dseq).await;
            }
            _ => {
                let delta = end.saturating_duration_since(now);
                if !delta.is_zero() {
                    tokio::time::advance(delta).await;
                }
                let _ = ctrl.wait_all_parked().await;
                return;
            }
        }
    }
}

/// Switches test activity and waits for `run_account_loop` to process the change, re-arm its
/// cadence timers (or enter the `Asleep` wait), and park again.
async fn set_activity_and_settle(hub: &ActivityHub, ctrl: &AccountControl, act: Activity) {
    let (seq, _) = ctrl.wait_parked().await;
    if hub.current() == act {
        return;
    }
    hub.set_activity_for_test(act);
    let _ = ctrl.wait_parked_after(seq).await;
}

#[tokio::test]
async fn fresh_mail_graph() {
    tokio::time::pause();
    let server = MockServer::start().await;
    let base = server.uri();
    let now_unix: i64 = 1_796_500_000;
    mount_token_endpoint(&server, Arc::new(AtomicUsize::new(0))).await;

    // First sync: 1 existing message (must yield 0 fresh).
    Mock::given(method("GET"))
        .and(path("/me/mailFolders/AQMkAInbox/messages/delta"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "value": [{
                "id": "AAMkKnown1",
                "conversationId": "conv-k1",
                "internetMessageId": "<known1@lakeside.example>",
                "subject": "Weekly status",
                "bodyPreview": "All green.",
                "from": {"emailAddress": {"name": "Mira Santos", "address": "mira@lakeside.example"}},
                "toRecipients": [{"emailAddress": {"address": "support@fernhill.example"}}],
                "receivedDateTime": iso(now_unix - 120),
                "isRead": false,
                "flag": {"flagStatus": "notFlagged"},
                "hasAttachments": false,
                "isDraft": false
            }],
            "@odata.deltaLink": format!("{base}/me/mailFolders/AQMkAInbox/messages/delta?$deltatoken=dt-1")
        })))
        .up_to_n_times(1)
        .mount(&server)
        .await;

    // Second sync: 1 new recent message + 1 flag change on known id + 1 new message dated 3 days ago.
    Mock::given(method("GET"))
        .and(path("/me/mailFolders/AQMkAInbox/messages/delta"))
        .and(query_param("$deltatoken", "dt-1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "value": [
                {
                    "id": "AAMkNewFresh1",
                    "conversationId": "conv-new1",
                    "internetMessageId": "<new1@lakeside.example>",
                    "subject": "Can you approve Q4 budget?",
                    "bodyPreview": "Need your sign-off today.",
                    "from": {"emailAddress": {"name": "Mira Santos", "address": "mira@lakeside.example"}},
                    "toRecipients": [{"emailAddress": {"address": "support@fernhill.example"}}],
                    "receivedDateTime": iso(now_unix - 60),
                    "isRead": false,
                    "flag": {"flagStatus": "notFlagged"},
                    "hasAttachments": false,
                    "isDraft": false
                },
                {
                    "id": "AAMkKnown1",
                    "conversationId": "conv-k1",
                    "internetMessageId": "<known1@lakeside.example>",
                    "subject": "Weekly status",
                    "bodyPreview": "All green.",
                    "from": {"emailAddress": {"name": "Mira Santos", "address": "mira@lakeside.example"}},
                    "toRecipients": [{"emailAddress": {"address": "support@fernhill.example"}}],
                    "receivedDateTime": iso(now_unix - 120),
                    "isRead": false,
                    "flag": {"flagStatus": "flagged"},
                    "hasAttachments": false,
                    "isDraft": false
                },
                {
                    "id": "AAMkOldMoved1",
                    "conversationId": "conv-old1",
                    "internetMessageId": "<old1@lakeside.example>",
                    "subject": "Old thread moved into inbox",
                    "bodyPreview": "Three days old.",
                    "from": {"emailAddress": {"name": "Jordan Lee", "address": "jordan@brightwater.example"}},
                    "toRecipients": [{"emailAddress": {"address": "support@fernhill.example"}}],
                    "receivedDateTime": iso(now_unix - 3 * 86_400),
                    "isRead": false,
                    "flag": {"flagStatus": "notFlagged"},
                    "hasAttachments": false,
                    "isDraft": false
                }
            ],
            "@odata.deltaLink": format!("{base}/me/mailFolders/AQMkAInbox/messages/delta?$deltatoken=dt-2")
        })))
        .mount(&server)
        .await;

    let (_dir, open_store) = temp_store_opener();
    let account = graph_account();
    {
        let store = open_store().unwrap();
        store.upsert_account(&account).unwrap();
        store
            .upsert_mailbox(&Mailbox {
                id: MailboxId::for_remote(&account.id, "AQMkAInbox"),
                account: account.id.clone(),
                remote_name: "AQMkAInbox".into(),
                name: "Inbox".into(),
                role: MailboxRole::Inbox,
                uid_validity: None,
                unread: 0,
                total: 1,
            })
            .unwrap();
    }

    let secrets: pm_crypto::keychain::Shared = Arc::new(Memory::new());
    secrets.set(&account.credential_service(), &account.email, b"rt-0", Scope::Device).unwrap();
    let provider = build_graph_provider(&account, &base, secrets, test_http_client());
    let ui = TestUiSink::new();
    let hub = ActivityHub::new(FixedPowerProbe::new(PowerSnapshot::default()), Arc::new(AtomicBool::new(true)), true);
    let env = AccountLoopEnv {
        open_store: open_store.clone(),
        provider_factory: Arc::new(|| Err(pm_sync::Error::Other("unused".into()))),
        hub,
        ui: ui.clone(),
        backfill_paused: Arc::new(AtomicBool::new(false)),
        doorbell_factory: None,
        backfill_resume: Arc::new(tokio::sync::Notify::new()),
        run_initial_pass: false,
        spawn_backfill: false,
        now_unix: Arc::new(move || now_unix),
        shared_graph_sem: None,
        shared_first_sync_sem: None,
        shared_backfill_sem: None,
        initial_stagger: Duration::ZERO,
        prefetch_sem: None,
    };
    let gate = tokio::sync::Mutex::new(());
    let mut state = AccountLoopState { cached_mailboxes: open_store().unwrap().mailboxes(&account.id).unwrap(), ..Default::default() };

    // First-sync delta -> 0 fresh, 0 should_notify calls.
    run_sync_pass(&account, &provider, PassKind::InboxOnly, SyncReason::Initial, &mut state, &env, &gate).await.unwrap();
    assert_eq!(ui.fresh_seen.lock().unwrap().len(), 0, "first sync must produce 0 fresh messages");
    assert_eq!(ui.should_notify_calls.load(Ordering::SeqCst), 0);

    // Incremental delta -> exactly 1 fresh (AAMkNewFresh1); should_notify called once.
    ui.reset_counts();
    run_sync_pass(&account, &provider, PassKind::InboxOnly, SyncReason::Background, &mut state, &env, &gate).await.unwrap();
    let fresh = ui.fresh_seen.lock().unwrap().clone();
    assert_eq!(fresh.len(), 1, "expected exactly 1 fresh message, got {fresh:?}");
    assert_eq!(fresh[0].remote_id.as_deref(), Some("AAMkNewFresh1"));
    assert_eq!(ui.should_notify_calls.load(Ordering::SeqCst), 1);
    assert_eq!(ui.notified.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn fresh_mail_resend() {
    tokio::time::pause();
    let server = MockServer::start().await;
    let base = server.uri();
    let now_unix: i64 = 1_796_500_000;

    // First sync returns rs-known-1.
    Mock::given(method("GET"))
        .and(path("/emails/receiving"))
        .and(query_param("limit", "100"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "has_more": false,
            "data": [{
                "id": "rs-known-1",
                "from": "Mira Santos <mira@lakeside.example>",
                "to": ["hello@harbor.example"],
                "subject": "Initial mail",
                "created_at": iso(now_unix - 300),
                "message_id": "<rs-k1@lakeside.example>"
            }]
        })))
        .up_to_n_times(1)
        .mount(&server)
        .await;

    // Peek on second sync sees rs-new-1 != rs-known-1, triggering limit=100 collect.
    Mock::given(method("GET"))
        .and(path("/emails/receiving"))
        .and(query_param("limit", "1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "has_more": true,
            "data": [{
                "id": "rs-new-1",
                "from": "Mira Santos <mira@lakeside.example>",
                "to": ["hello@harbor.example"],
                "subject": "Can we meet tomorrow?",
                "created_at": iso(now_unix - 60),
                "message_id": "<rs-n1@lakeside.example>"
            }]
        })))
        .mount(&server)
        .await;

    // Second sync collect returns: 1 new recent + 1 pre-existing known id + 1 new id dated 3 days ago.
    Mock::given(method("GET"))
        .and(path("/emails/receiving"))
        .and(query_param("limit", "100"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "has_more": false,
            "data": [
                {
                    "id": "rs-new-1",
                    "from": "Mira Santos <mira@lakeside.example>",
                    "to": ["hello@harbor.example"],
                    "subject": "Can we meet tomorrow?",
                    "created_at": iso(now_unix - 60),
                    "message_id": "<rs-n1@lakeside.example>"
                },
                {
                    "id": "rs-already-stored",
                    "from": "Sam Okafor <sam@northwind.example>",
                    "to": ["hello@harbor.example"],
                    "subject": "Already stored",
                    "created_at": iso(now_unix - 120),
                    "message_id": "<rs-stored@northwind.example>"
                },
                {
                    "id": "rs-old-3d",
                    "from": "Theo Marsh <theo@oakline.example>",
                    "to": ["hello@harbor.example"],
                    "subject": "Three days old",
                    "created_at": iso(now_unix - 3 * 86_400),
                    "message_id": "<rs-old@oakline.example>"
                },
                {
                    "id": "rs-known-1",
                    "from": "Mira Santos <mira@lakeside.example>",
                    "to": ["hello@harbor.example"],
                    "subject": "Initial mail",
                    "created_at": iso(now_unix - 300),
                    "message_id": "<rs-k1@lakeside.example>"
                }
            ]
        })))
        .mount(&server)
        .await;

    let (_dir, open_store) = temp_store_opener();
    let account = resend_account();
    let inbox = Mailbox {
        id: MailboxId::for_remote(&account.id, "inbox"),
        account: account.id.clone(),
        remote_name: "inbox".into(),
        name: "Inbox".into(),
        role: MailboxRole::Inbox,
        uid_validity: None,
        unread: 0,
        total: 0,
    };
    {
        let mut store = open_store().unwrap();
        store.upsert_account(&account).unwrap();
        store.upsert_mailbox(&inbox).unwrap();
        // Pre-seed rs-already-stored so the incremental delta encounters a known MessageId.
        let mut pre = [MessageMeta {
            id: pm_sync::resend::message_id(&account.id, "rs-already-stored"),
            account: account.id.clone(),
            mailbox: inbox.id.clone(),
            uid: 0,
            remote_id: Some("rs-already-stored".into()),
            message_id: Some("rs-stored@northwind.example".into()),
            in_reply_to: None,
            references: vec![],
            thread: pm_core::ThreadId::new("rs-stored"),
            from: Some(Address::new(Some("Sam Okafor"), "sam@northwind.example")),
            to: vec![Address::new(None, "hello@harbor.example")],
            cc: vec![],
            subject: "Already stored".into(),
            snippet: String::new(),
            date: now_unix - 120,
            flags: pm_core::Flags::default(),
            size: 0,
            has_attachments: false,
        }];
        store.upsert_messages(&mut pre).unwrap();
        // Add an on-device rule (Star mail with "tomorrow" in subject) to verify run_local fires
        // on fresh Resend mail (never on first sync or known/old mail).
        let rule = pm_rules::Rule {
            id: "r-star-tomorrow".into(),
            name: "Star tomorrow".into(),
            mailbox: format!("resend:{}", account.email),
            enabled: true,
            conditions: vec![pm_rules::Condition::SubjectContains("tomorrow".into())],
            actions: vec![pm_rules::Action::Star],
        };
        store.put_rule(&rule.id, &serde_json::to_string(&rule).unwrap(), 0, now_unix).unwrap();
    }

    let provider =
        ResendProvider::new(account.id.clone(), "re_test_key".into(), vec![account.email.clone()], test_http_client()).with_base(base);
    let ui = TestUiSink::new();
    let hub = ActivityHub::new(FixedPowerProbe::new(PowerSnapshot::default()), Arc::new(AtomicBool::new(true)), true);
    let env = AccountLoopEnv {
        open_store: open_store.clone(),
        provider_factory: Arc::new(|| Err(pm_sync::Error::Other("unused".into()))),
        hub,
        ui: ui.clone(),
        backfill_paused: Arc::new(AtomicBool::new(false)),
        doorbell_factory: None,
        backfill_resume: Arc::new(tokio::sync::Notify::new()),
        run_initial_pass: false,
        spawn_backfill: false,
        now_unix: Arc::new(move || now_unix),
        shared_graph_sem: None,
        shared_first_sync_sem: None,
        shared_backfill_sem: None,
        initial_stagger: Duration::ZERO,
        prefetch_sem: None,
    };
    let gate = tokio::sync::Mutex::new(());
    let mut state = AccountLoopState { cached_mailboxes: vec![inbox], ..Default::default() };

    // First sync -> 0 fresh, 0 local rules applied.
    run_sync_pass(&account, &provider, PassKind::InboxOnly, SyncReason::Initial, &mut state, &env, &gate).await.unwrap();
    assert_eq!(ui.fresh_seen.lock().unwrap().len(), 0);
    assert_eq!(ui.should_notify_calls.load(Ordering::SeqCst), 0);
    assert_eq!(ui.ruled_total.load(Ordering::SeqCst), 0);

    // Incremental sync -> exactly 1 fresh (rs-new-1); should_notify called once; local rule fires once.
    ui.reset_counts();
    run_sync_pass(&account, &provider, PassKind::InboxOnly, SyncReason::Background, &mut state, &env, &gate).await.unwrap();
    let fresh = ui.fresh_seen.lock().unwrap().clone();
    assert_eq!(fresh.len(), 1, "expected 1 fresh Resend message, got {fresh:?}");
    assert_eq!(fresh[0].remote_id.as_deref(), Some("rs-new-1"));
    assert_eq!(ui.should_notify_calls.load(Ordering::SeqCst), 1);
    assert_eq!(ui.notified.lock().unwrap().len(), 1);
    assert_eq!(ui.ruled_total.load(Ordering::SeqCst), 1, "on-device rule must run on fresh Resend mail");
}

#[tokio::test]
async fn key_cadence_graph() {
    tokio::time::pause();
    let server = MockServer::start().await;
    let base = server.uri();
    mount_token_endpoint(&server, Arc::new(AtomicUsize::new(0))).await;

    let inbox_hits = Arc::new(AtomicUsize::new(0));
    let folder_list_hits = Arc::new(AtomicUsize::new(0));
    let batch_hits = Arc::new(AtomicUsize::new(0));
    let batch_sizes = Arc::new(Mutex::new(Vec::<usize>::new()));

    {
        struct InboxDeltaResponder {
            base: String,
            hits: Arc<AtomicUsize>,
        }
        impl Respond for InboxDeltaResponder {
            fn respond(&self, _: &Request) -> ResponseTemplate {
                let n = self.hits.fetch_add(1, Ordering::SeqCst) + 1;
                ResponseTemplate::new(200).set_body_json(json!({
                    "value": [],
                    "@odata.deltaLink": format!("{}/me/mailFolders/AQMkAInbox/messages/delta?$deltatoken=dt-{n}", self.base)
                }))
            }
        }
        Mock::given(method("GET"))
            .and(path("/me/mailFolders/AQMkAInbox/messages/delta"))
            .respond_with(InboxDeltaResponder { base: base.clone(), hits: inbox_hits.clone() })
            .mount(&server)
            .await;
    }
    {
        struct FolderListCounter(Arc<AtomicUsize>);
        impl Respond for FolderListCounter {
            fn respond(&self, _: &Request) -> ResponseTemplate {
                self.0.fetch_add(1, Ordering::SeqCst);
                ResponseTemplate::new(200).set_body_json(json!({ "value": [] }))
            }
        }
        Mock::given(method("GET"))
            .and(path("/me/mailFolders"))
            .respond_with(FolderListCounter(folder_list_hits.clone()))
            .mount(&server)
            .await;
    }
    {
        struct BatchResponder {
            base: String,
            hits: Arc<AtomicUsize>,
            sizes: Arc<Mutex<Vec<usize>>>,
        }
        impl Respond for BatchResponder {
            fn respond(&self, req: &Request) -> ResponseTemplate {
                let n = self.hits.fetch_add(1, Ordering::SeqCst) + 1;
                let body: serde_json::Value = req.body_json().unwrap();
                let reqs = body["requests"].as_array().unwrap();
                self.sizes.lock().unwrap().push(reqs.len());
                let responses: Vec<serde_json::Value> = reqs
                    .iter()
                    .map(|r| {
                        let id = r["id"].as_str().unwrap();
                        let url = r["url"].as_str().unwrap();
                        assert!(url.starts_with('/'), "batch url must be relative: {url}");
                        json!({
                            "id": id,
                            "status": 200,
                            "body": {
                                "value": [],
                                "@odata.deltaLink": format!("{}{url}&n={n}", self.base)
                            }
                        })
                    })
                    .collect();
                ResponseTemplate::new(200).set_body_json(json!({ "responses": responses }))
            }
        }
        Mock::given(method("POST"))
            .and(path("/$batch"))
            .respond_with(BatchResponder { base: base.clone(), hits: batch_hits.clone(), sizes: batch_sizes.clone() })
            .mount(&server)
            .await;
    }

    let (_dir, open_store) = temp_store_opener();
    let account = graph_account();
    seed_graph_folders(&open_store().unwrap(), &account, &base, true);

    let secrets: pm_crypto::keychain::Shared = Arc::new(Memory::new());
    secrets.set(&account.credential_service(), &account.email, b"rt-0", Scope::Device).unwrap();
    let ui = TestUiSink::new();
    let hub = ActivityHub::new(FixedPowerProbe::new(PowerSnapshot::default()), Arc::new(AtomicBool::new(true)), true);
    let ctrl = AccountControl::new();
    let acct_for_fac = account.clone();
    let base_for_fac = base.clone();
    let env = AccountLoopEnv {
        open_store: open_store.clone(),
        provider_factory: Arc::new(move || {
            Ok(AccountProvider::Generic(Arc::new(build_graph_provider(&acct_for_fac, &base_for_fac, secrets.clone(), test_http_client()))))
        }),
        hub: hub.clone(),
        ui: ui.clone(),
        backfill_paused: Arc::new(AtomicBool::new(false)),
        doorbell_factory: None,
        backfill_resume: Arc::new(tokio::sync::Notify::new()),
        run_initial_pass: false,
        spawn_backfill: false,
        now_unix: Arc::new(|| 1_796_500_000),
        shared_graph_sem: None,
        shared_first_sync_sem: None,
        shared_backfill_sem: None,
        initial_stagger: Duration::ZERO,
        prefetch_sem: None,
    };

    let task = tokio::spawn(run_account_loop(account, SyncReason::Background, env, ctrl.clone()));
    let _ = ctrl.wait_parked().await;

    // Advance 60 s at Activity::Key -> 6 +/- 1 inbox delta calls, 0 folder list calls, 0 UI updates.
    advance_loop_for(&ctrl, Duration::from_secs(60)).await;
    let hits_60 = inbox_hits.load(Ordering::SeqCst);
    assert!((5..=7).contains(&hits_60), "expected 6 +/- 1 inbox calls in 60 s, got {hits_60}");
    assert_eq!(folder_list_hits.load(Ordering::SeqCst), 0, "expected 0 mailFolders list calls");
    assert_eq!(ui.update_count(), 0, "expected 0 handle.update calls for empty deltas");
    assert_eq!(batch_hits.load(Ordering::SeqCst), 0, "slow tier should not fire in first 60 s");

    // Advance another 5 min (360 s total, comfortably past 300 s + 10% = 330 s and below 540 s)
    // -> exactly 1 $batch carrying 4 non-inbox folder deltas.
    advance_loop_for(&ctrl, Duration::from_secs(300)).await;
    assert_eq!(batch_hits.load(Ordering::SeqCst), 1, "expected exactly 1 $batch after 5 min");
    assert_eq!(*batch_sizes.lock().unwrap(), vec![4], "expected $batch carrying 4 folder deltas");
    assert_eq!(folder_list_hits.load(Ordering::SeqCst), 0);
    assert_eq!(ui.update_count(), 0, "empty deltas + lazy token persist must still produce 0 UI updates");

    task.abort();
}

#[tokio::test]
async fn background_cadence_graph() {
    tokio::time::pause();
    let server = MockServer::start().await;
    let base = server.uri();
    mount_token_endpoint(&server, Arc::new(AtomicUsize::new(0))).await;

    let inbox_hits = Arc::new(AtomicUsize::new(0));
    {
        struct Counter {
            base: String,
            hits: Arc<AtomicUsize>,
        }
        impl Respond for Counter {
            fn respond(&self, _: &Request) -> ResponseTemplate {
                let n = self.hits.fetch_add(1, Ordering::SeqCst) + 1;
                ResponseTemplate::new(200).set_body_json(json!({
                    "value": [],
                    "@odata.deltaLink": format!("{}/me/mailFolders/AQMkAInbox/messages/delta?$deltatoken=dt-{n}", self.base)
                }))
            }
        }
        Mock::given(method("GET"))
            .and(path("/me/mailFolders/AQMkAInbox/messages/delta"))
            .respond_with(Counter { base: base.clone(), hits: inbox_hits.clone() })
            .mount(&server)
            .await;
    }

    let (_dir, open_store) = temp_store_opener();
    let account = graph_account();
    seed_graph_folders(&open_store().unwrap(), &account, &base, false);

    let secrets: pm_crypto::keychain::Shared = Arc::new(Memory::new());
    secrets.set(&account.credential_service(), &account.email, b"rt-0", Scope::Device).unwrap();
    let ui = TestUiSink::new();
    let hub = ActivityHub::new(FixedPowerProbe::new(PowerSnapshot::default()), Arc::new(AtomicBool::new(true)), false);
    let ctrl = AccountControl::new();
    let acct_for_fac = account.clone();
    let base_for_fac = base.clone();
    let env = AccountLoopEnv {
        open_store,
        provider_factory: Arc::new(move || {
            Ok(AccountProvider::Generic(Arc::new(build_graph_provider(&acct_for_fac, &base_for_fac, secrets.clone(), test_http_client()))))
        }),
        hub: hub.clone(),
        ui,
        backfill_paused: Arc::new(AtomicBool::new(false)),
        doorbell_factory: None,
        backfill_resume: Arc::new(tokio::sync::Notify::new()),
        run_initial_pass: false,
        spawn_backfill: false,
        now_unix: Arc::new(|| 1_796_500_000),
        shared_graph_sem: None,
        shared_first_sync_sem: None,
        shared_backfill_sem: None,
        initial_stagger: Duration::ZERO,
        prefetch_sem: None,
    };

    let task = tokio::spawn(run_account_loop(account, SyncReason::Background, env, ctrl.clone()));
    let _ = ctrl.wait_parked().await;

    // Background { battery: false } (60 s) for 10 min -> 10 +/- 1 delta calls.
    set_activity_and_settle(&hub, &ctrl, Activity::Background { battery: false }).await;
    inbox_hits.store(0, Ordering::SeqCst);
    advance_loop_for(&ctrl, Duration::from_secs(600)).await;
    let bg_ac = inbox_hits.load(Ordering::SeqCst);
    assert!((9..=11).contains(&bg_ac), "Background AC 10 min: expected 10 +/- 1, got {bg_ac}");

    // Background { battery: true } (120 s) for 10 min -> 5 +/- 1 delta calls.
    set_activity_and_settle(&hub, &ctrl, Activity::Background { battery: true }).await;
    inbox_hits.store(0, Ordering::SeqCst);
    advance_loop_for(&ctrl, Duration::from_secs(600)).await;
    let bg_bat = inbox_hits.load(Ordering::SeqCst);
    assert!((4..=6).contains(&bg_bat), "Background battery 10 min: expected 5 +/- 1, got {bg_bat}");

    // LowPower (300 s) for 10 min -> 2 +/- 1 delta calls.
    set_activity_and_settle(&hub, &ctrl, Activity::LowPower).await;
    inbox_hits.store(0, Ordering::SeqCst);
    advance_loop_for(&ctrl, Duration::from_secs(600)).await;
    let lpm = inbox_hits.load(Ordering::SeqCst);
    assert!((1..=3).contains(&lpm), "LowPower 10 min: expected 2 +/- 1, got {lpm}");

    // Asleep -> 0 delta calls.
    set_activity_and_settle(&hub, &ctrl, Activity::Asleep).await;
    inbox_hits.store(0, Ordering::SeqCst);
    advance_loop_for(&ctrl, Duration::from_secs(600)).await;
    assert_eq!(inbox_hits.load(Ordering::SeqCst), 0, "Asleep must make 0 calls");

    task.abort();
}

#[tokio::test]
async fn focus_kick() {
    tokio::time::pause();
    let server = MockServer::start().await;
    let base = server.uri();
    mount_token_endpoint(&server, Arc::new(AtomicUsize::new(0))).await;

    let inbox_hits = Arc::new(AtomicUsize::new(0));
    {
        struct Counter {
            base: String,
            hits: Arc<AtomicUsize>,
        }
        impl Respond for Counter {
            fn respond(&self, _: &Request) -> ResponseTemplate {
                let n = self.hits.fetch_add(1, Ordering::SeqCst) + 1;
                ResponseTemplate::new(200).set_body_json(json!({
                    "value": [],
                    "@odata.deltaLink": format!("{}/me/mailFolders/AQMkAInbox/messages/delta?$deltatoken=dt-{n}", self.base)
                }))
            }
        }
        Mock::given(method("GET"))
            .and(path("/me/mailFolders/AQMkAInbox/messages/delta"))
            .respond_with(Counter { base: base.clone(), hits: inbox_hits.clone() })
            .mount(&server)
            .await;
    }

    let (_dir, open_store) = temp_store_opener();
    let account = graph_account();
    seed_graph_folders(&open_store().unwrap(), &account, &base, false);

    let secrets: pm_crypto::keychain::Shared = Arc::new(Memory::new());
    secrets.set(&account.credential_service(), &account.email, b"rt-0", Scope::Device).unwrap();
    let hub = ActivityHub::new(FixedPowerProbe::new(PowerSnapshot::default()), Arc::new(AtomicBool::new(true)), false);
    let ctrl = AccountControl::new();
    hub.register_loop(account.id.clone(), ctrl.clone());

    let acct_for_fac = account.clone();
    let base_for_fac = base.clone();
    let env = AccountLoopEnv {
        open_store,
        provider_factory: Arc::new(move || {
            Ok(AccountProvider::Generic(Arc::new(build_graph_provider(&acct_for_fac, &base_for_fac, secrets.clone(), test_http_client()))))
        }),
        hub: hub.clone(),
        ui: TestUiSink::new(),
        backfill_paused: Arc::new(AtomicBool::new(false)),
        doorbell_factory: None,
        backfill_resume: Arc::new(tokio::sync::Notify::new()),
        run_initial_pass: false,
        spawn_backfill: false,
        now_unix: Arc::new(|| 1_796_500_000),
        shared_graph_sem: None,
        shared_first_sync_sem: None,
        shared_backfill_sem: None,
        initial_stagger: Duration::ZERO,
        prefetch_sem: None,
    };

    let task = tokio::spawn(run_account_loop(account, SyncReason::Background, env, ctrl.clone()));
    let (seq, _) = ctrl.wait_parked().await;
    assert_eq!(inbox_hits.load(Ordering::SeqCst), 0);

    // Gain focus from Background -> 1 delta within 100 ms virtual time.
    let t0 = tokio::time::Instant::now();
    hub.set_focus(true);
    let (seq, _) = ctrl.wait_parked_after(seq).await;
    assert_eq!(inbox_hits.load(Ordering::SeqCst), 1);
    assert!(t0.elapsed() <= Duration::from_millis(100), "focus kick took {:?}", t0.elapsed());

    // Second focus within 5 s -> debounced, no extra delta call.
    hub.set_focus(false);
    let _ = ctrl.wait_parked_after(seq).await;
    advance_loop_for(&ctrl, Duration::from_secs(1)).await;
    let (seq, _) = ctrl.wait_parked().await;
    hub.set_focus(true);
    let _ = ctrl.wait_parked_after(seq).await;
    advance_loop_for(&ctrl, Duration::from_millis(100)).await;
    assert_eq!(inbox_hits.load(Ordering::SeqCst), 1, "second focus within 5 s must be debounced");

    task.abort();
}

#[tokio::test]
async fn wake_kick_imap() {
    tokio::time::pause();
    let fake = FakeImap::new();
    fake.insert_message(
        "INBOX",
        100,
        b"From: Mira Santos <mira@lakeside.example>\r\nTo: alex@northwind.example\r\nSubject: Hello\r\nMessage-ID: <m100@lakeside.example>\r\nDate: Sun, 06 Dec 2026 10:00:00 +0000\r\n\r\nInitial body.\r\n".to_vec(),
    );

    let (_dir, open_store) = temp_store_opener();
    let account = imap_account();
    open_store().unwrap().upsert_account(&account).unwrap();

    let hub = ActivityHub::new(FixedPowerProbe::new(PowerSnapshot::default()), Arc::new(AtomicBool::new(true)), true);
    let ctrl = AccountControl::new();
    hub.register_loop(account.id.clone(), ctrl.clone());

    let fake_fac = fake.clone();
    let aid = account.id.clone();
    let email = account.email.clone();
    let env = AccountLoopEnv {
        open_store,
        provider_factory: Arc::new(move || Ok(AccountProvider::Imap(Arc::new(fake_fac.provider(aid.clone(), &email))))),
        hub: hub.clone(),
        ui: TestUiSink::new(),
        backfill_paused: Arc::new(AtomicBool::new(false)),
        doorbell_factory: None,
        backfill_resume: Arc::new(tokio::sync::Notify::new()),
        run_initial_pass: true,
        spawn_backfill: false,
        now_unix: Arc::new(|| 1_796_500_000),
        shared_graph_sem: None,
        shared_first_sync_sem: None,
        shared_backfill_sem: None,
        initial_stagger: Duration::ZERO,
        prefetch_sem: None,
    };

    let task = tokio::spawn(run_account_loop(account, SyncReason::Initial, env, ctrl.clone()));
    // Wait directly without a paused-clock timeout so `spawn_blocking` store work cannot race it.
    fake.wait_for_idle(1).await;
    let logins_before = fake.login_count();
    let t0 = tokio::time::Instant::now();

    // User wake fires stop_push, logs in a fresh session, runs sync, and re-enters IDLE within 1 s virtual.
    hub.power(rune::PowerEvent::DidWake { user: true }, &tokio::runtime::Handle::current());
    fake.wait_for_idle(2).await;
    assert!(fake.login_count() >= logins_before + 2, "expected new sync + IDLE logins after wake");
    assert!(t0.elapsed() < Duration::from_secs(1), "wake recovery took {:?}", t0.elapsed());

    task.abort();
}

#[tokio::test]
async fn path_change_kick() {
    tokio::time::pause();
    let fake = FakeImap::new();
    fake.insert_message(
        "INBOX",
        100,
        b"From: Mira Santos <mira@lakeside.example>\r\nTo: alex@northwind.example\r\nSubject: Hello\r\nMessage-ID: <m100@lakeside.example>\r\nDate: Sun, 06 Dec 2026 10:00:00 +0000\r\n\r\nInitial body.\r\n".to_vec(),
    );

    let (_dir, open_store) = temp_store_opener();
    let account = imap_account();
    open_store().unwrap().upsert_account(&account).unwrap();

    let hub = ActivityHub::new(FixedPowerProbe::new(PowerSnapshot::default()), Arc::new(AtomicBool::new(true)), true);
    let ctrl = AccountControl::new();
    hub.register_loop(account.id.clone(), ctrl.clone());

    let fake_fac = fake.clone();
    let aid = account.id.clone();
    let email = account.email.clone();
    let env = AccountLoopEnv {
        open_store,
        provider_factory: Arc::new(move || Ok(AccountProvider::Imap(Arc::new(fake_fac.provider(aid.clone(), &email))))),
        hub: hub.clone(),
        ui: TestUiSink::new(),
        backfill_paused: Arc::new(AtomicBool::new(false)),
        doorbell_factory: None,
        backfill_resume: Arc::new(tokio::sync::Notify::new()),
        run_initial_pass: true,
        spawn_backfill: false,
        now_unix: Arc::new(|| 1_796_500_000),
        shared_graph_sem: None,
        shared_first_sync_sem: None,
        shared_backfill_sem: None,
        initial_stagger: Duration::ZERO,
        prefetch_sem: None,
    };

    let task = tokio::spawn(run_account_loop(account, SyncReason::Initial, env, ctrl.clone()));
    fake.wait_for_idle(1).await;
    let logins_before = fake.login_count();
    let t0 = tokio::time::Instant::now();

    // Inject PathChanged (interface switch while still online) -> stop IDLE, new login, sync within 1 s virtual.
    assert!(hub.handle_path_event(PathEvent::PathChanged));
    fake.wait_for_idle(2).await;
    assert!(fake.login_count() >= logins_before + 2, "expected new sync + IDLE logins after PathChanged");
    assert!(t0.elapsed() < Duration::from_secs(1), "PathChanged recovery took {:?}", t0.elapsed());

    task.abort();
}

#[tokio::test]
async fn idle_race() {
    tokio::time::pause();
    let fake = FakeImap::new();
    fake.insert_message(
        "INBOX",
        100,
        b"From: Mira Santos <mira@lakeside.example>\r\nTo: alex@northwind.example\r\nSubject: First\r\nMessage-ID: <m100@lakeside.example>\r\n\r\nBody.\r\n".to_vec(),
    );
    let provider = fake.provider(AccountId::new("i1"), "alex@northwind.example");

    // Initial sync records UIDNEXT = 101.
    let inbox = Mailbox {
        id: MailboxId::for_remote(&AccountId::new("i1"), "INBOX"),
        account: AccountId::new("i1"),
        remote_name: "INBOX".into(),
        name: "Inbox".into(),
        role: MailboxRole::Inbox,
        uid_validity: None,
        unread: 0,
        total: 0,
    };
    let req = pm_sync::DeltaRequest {
        mailbox: inbox,
        state: pm_store::SyncState::default(),
        lowest_uid: None,
        token: None,
        oldest_date: None,
        oldest_remote_id: None,
    };
    let delta = pm_sync::Provider::sync_inbox(&provider, &req, 200).await.unwrap();
    assert_eq!(delta.uid_next, Some(101));

    // A new message arrives on the server AFTER sync completed and BEFORE IDLE starts.
    fake.insert_message(
        "INBOX",
        101,
        b"From: Jordan Lee <jordan@brightwater.example>\r\nTo: alex@northwind.example\r\nSubject: Race\r\nMessage-ID: <m101@brightwater.example>\r\n\r\nArrived in gap.\r\n".to_vec(),
    );

    // SELECT UIDNEXT (102) > stored (101) -> idle() returns MailboxChanged immediately.
    let t0 = tokio::time::Instant::now();
    let change = provider.idle(std::future::pending(), delta.uid_next).await.unwrap();
    assert_eq!(change, pm_sync::Change::MailboxChanged);
    assert!(t0.elapsed() < Duration::from_millis(100));
    assert_eq!(fake.idle_count(), 0, "should return MailboxChanged before entering IDLE");
}

#[tokio::test]
async fn resend_peek() {
    tokio::time::pause();
    let server = MockServer::start().await;
    let base = server.uri();

    let limit1_hits = Arc::new(AtomicUsize::new(0));
    let limit100_hits = Arc::new(AtomicUsize::new(0));

    {
        struct PeekResponder(Arc<AtomicUsize>);
        impl Respond for PeekResponder {
            fn respond(&self, _: &Request) -> ResponseTemplate {
                self.0.fetch_add(1, Ordering::SeqCst);
                ResponseTemplate::new(200).insert_header("ratelimit-remaining", "1").set_body_json(json!({
                    "has_more": false,
                    "data": [{
                        "id": "rs-latest-1",
                        "from": "Mira Santos <mira@lakeside.example>",
                        "to": ["hello@harbor.example"],
                        "subject": "Known latest",
                        "created_at": "2026-12-06T12:00:00Z"
                    }]
                }))
            }
        }
        Mock::given(method("GET"))
            .and(path("/emails/receiving"))
            .and(query_param("limit", "1"))
            .respond_with(PeekResponder(limit1_hits.clone()))
            .mount(&server)
            .await;
    }
    {
        struct FullCounter(Arc<AtomicUsize>);
        impl Respond for FullCounter {
            fn respond(&self, _: &Request) -> ResponseTemplate {
                self.0.fetch_add(1, Ordering::SeqCst);
                ResponseTemplate::new(200).set_body_json(json!({ "has_more": false, "data": [] }))
            }
        }
        Mock::given(method("GET"))
            .and(path("/emails/receiving"))
            .and(query_param("limit", "100"))
            .respond_with(FullCounter(limit100_hits.clone()))
            .mount(&server)
            .await;
    }

    let (_dir, open_store) = temp_store_opener();
    let account = resend_account();
    {
        let store = open_store().unwrap();
        store.upsert_account(&account).unwrap();
        let inbox = Mailbox {
            id: MailboxId::for_remote(&account.id, "inbox"),
            account: account.id.clone(),
            remote_name: "inbox".into(),
            name: "Inbox".into(),
            role: MailboxRole::Inbox,
            uid_validity: None,
            unread: 0,
            total: 1,
        };
        store.upsert_mailbox(&inbox).unwrap();
        store.set_sync_token(&inbox.id, Some("rs-latest-1")).unwrap();
        store.set_backfill_done(&inbox.id, true).unwrap();
    }

    let hub = ActivityHub::new(FixedPowerProbe::new(PowerSnapshot::default()), Arc::new(AtomicBool::new(true)), true);
    let ctrl = AccountControl::new();
    let aid = account.id.clone();
    let email = account.email.clone();
    let base_fac = base.clone();
    let env = AccountLoopEnv {
        open_store,
        provider_factory: Arc::new(move || {
            Ok(AccountProvider::Generic(Arc::new(
                ResendProvider::new(aid.clone(), "re_test_key".into(), vec![email.clone()], test_http_client()).with_base(&base_fac),
            )))
        }),
        hub,
        ui: TestUiSink::new(),
        backfill_paused: Arc::new(AtomicBool::new(false)),
        doorbell_factory: None,
        backfill_resume: Arc::new(tokio::sync::Notify::new()),
        run_initial_pass: true,
        spawn_backfill: false,
        now_unix: Arc::new(|| 1_796_500_000),
        shared_graph_sem: None,
        shared_first_sync_sem: None,
        shared_backfill_sem: None,
        initial_stagger: Duration::ZERO,
        prefetch_sem: None,
    };

    let task = tokio::spawn(run_account_loop(account, SyncReason::Background, env, ctrl.clone()));
    // Wait for initial peek pass -> exactly 1 limit=1 request, 0 limit=100 requests.
    let _ = ctrl.wait_parked().await;
    assert_eq!(limit1_hits.load(Ordering::SeqCst), 1);
    assert_eq!(limit100_hits.load(Ordering::SeqCst), 0, "peek short-circuit must avoid limit=100");

    // Response returned `ratelimit-remaining: 1` (< 20% of default limit 10), so the 10 s Key
    // interval doubles to 20 s (+/- 10% = 18..22 s). Advancing 15 s must NOT trigger pass #2.
    advance_loop_for(&ctrl, Duration::from_secs(15)).await;
    assert_eq!(limit1_hits.load(Ordering::SeqCst), 1, "interval must double to ~20 s under ratelimit backpressure");
    assert_eq!(limit100_hits.load(Ordering::SeqCst), 0);

    // Advancing another 9 s (24 s total > 22 s max jittered 20 s) triggers pass #2.
    advance_loop_for(&ctrl, Duration::from_secs(9)).await;
    assert_eq!(limit1_hits.load(Ordering::SeqCst), 2, "second peek should fire after doubled ~20 s interval");
    assert_eq!(limit100_hits.load(Ordering::SeqCst), 0);

    task.abort();
}

#[tokio::test]
async fn graph_concurrency() {
    tokio::time::pause();
    let server = MockServer::start().await;
    let base = server.uri();
    mount_token_endpoint(&server, Arc::new(AtomicUsize::new(0))).await;

    let in_flight = Arc::new(AtomicUsize::new(0));
    let max_in_flight = Arc::new(AtomicUsize::new(0));
    let backfill_hits = Arc::new(AtomicUsize::new(0));
    let delta_hits = Arc::new(AtomicUsize::new(0));

    struct TrackedResponder {
        in_flight: Arc<AtomicUsize>,
        max_in_flight: Arc<AtomicUsize>,
        hits: Arc<AtomicUsize>,
        body: serde_json::Value,
    }

    impl Respond for TrackedResponder {
        fn respond(&self, _: &Request) -> ResponseTemplate {
            let cur = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
            self.max_in_flight.fetch_max(cur, Ordering::SeqCst);
            self.hits.fetch_add(1, Ordering::SeqCst);
            // Release in-flight after response is constructed (delay holds connection open in wiremock).
            // Note: wiremock executes `respond` synchronously then applies `set_delay`, so we also
            // track true concurrency at the provider boundary below.
            self.in_flight.fetch_sub(1, Ordering::SeqCst);
            ResponseTemplate::new(200).set_body_json(self.body.clone())
        }
    }

    Mock::given(method("GET"))
        .and(path("/me/mailFolders/AQMkAInbox/messages"))
        .respond_with(TrackedResponder {
            in_flight: in_flight.clone(),
            max_in_flight: max_in_flight.clone(),
            hits: backfill_hits.clone(),
            body: json!({ "value": [] }),
        })
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/me/mailFolders/AQMkAInbox/messages/delta"))
        .respond_with(TrackedResponder {
            in_flight: in_flight.clone(),
            max_in_flight: max_in_flight.clone(),
            hits: delta_hits.clone(),
            body: json!({
                "value": [],
                "@odata.deltaLink": format!("{base}/me/mailFolders/AQMkAInbox/messages/delta?$deltatoken=dt-2")
            }),
        })
        .mount(&server)
        .await;

    // Wrap GraphProvider to accurately count overlapping async HTTP calls and signal entry/exit
    // deterministically via watch channels (zero wall-clock sleeps).
    struct ConcurrencyGuardProvider {
        inner: GraphProvider,
        active: Arc<AtomicUsize>,
        peak: Arc<AtomicUsize>,
        delta_entries: tokio::sync::watch::Sender<usize>,
        delta_done: tokio::sync::watch::Sender<usize>,
        backfill_entries: tokio::sync::watch::Sender<usize>,
        backfill_done: tokio::sync::watch::Sender<usize>,
    }

    #[async_trait::async_trait]
    impl pm_sync::Provider for ConcurrencyGuardProvider {
        async fn verify(&self) -> pm_sync::Result<()> {
            self.inner.verify().await
        }
        async fn list_mailboxes(&self) -> pm_sync::Result<Vec<Mailbox>> {
            self.inner.list_mailboxes().await
        }
        async fn fetch_recent(&self, mailbox: &Mailbox, limit: u32) -> pm_sync::Result<pm_sync::FetchBatch> {
            self.inner.fetch_recent(mailbox, limit).await
        }
        async fn fetch_raw(&self, msg: &MessageMeta) -> pm_sync::Result<Vec<u8>> {
            self.inner.fetch_raw(msg).await
        }
        async fn send(&self, msg: &pm_sync::Outgoing) -> pm_sync::Result<String> {
            self.inner.send(msg).await
        }
        async fn sync_deltas(&self, reqs: &[pm_sync::DeltaRequest], window: u32) -> pm_sync::Result<Vec<pm_sync::Delta>> {
            let cur = self.active.fetch_add(1, Ordering::SeqCst) + 1;
            self.peak.fetch_max(cur, Ordering::SeqCst);
            self.delta_entries.send_modify(|n| *n += 1);
            tokio::time::sleep(Duration::from_millis(200)).await;
            let res = self.inner.sync_deltas(reqs, window).await;
            self.active.fetch_sub(1, Ordering::SeqCst);
            self.delta_done.send_modify(|n| *n += 1);
            res
        }
        async fn backfill(&self, req: &pm_sync::DeltaRequest, batch: u32) -> pm_sync::Result<pm_sync::Delta> {
            let cur = self.active.fetch_add(1, Ordering::SeqCst) + 1;
            self.peak.fetch_max(cur, Ordering::SeqCst);
            self.backfill_entries.send_modify(|n| *n += 1);
            tokio::time::sleep(Duration::from_millis(200)).await;
            let res = self.inner.backfill(req, batch).await;
            self.active.fetch_sub(1, Ordering::SeqCst);
            self.backfill_done.send_modify(|n| *n += 1);
            res
        }
        async fn apply(&self, ops: &[pm_store::Op]) -> Vec<pm_sync::Result<pm_sync::Applied>> {
            self.inner.apply(ops).await
        }
    }

    let (_dir, open_store) = temp_store_opener();
    let account = graph_account();
    {
        let store = open_store().unwrap();
        seed_graph_folders(&store, &account, &base, false);
        // Mark backfill incomplete so backfill runs alongside sync kicks!
        let inbox_id = MailboxId::for_remote(&account.id, "AQMkAInbox");
        store.set_backfill_done(&inbox_id, false).unwrap();
    }

    let secrets: pm_crypto::keychain::Shared = Arc::new(Memory::new());
    secrets.set(&account.credential_service(), &account.email, b"rt-0", Scope::Device).unwrap();
    let active = Arc::new(AtomicUsize::new(0));
    let peak = Arc::new(AtomicUsize::new(0));
    let active_fac = active.clone();
    let peak_fac = peak.clone();
    let (delta_entries_tx, mut delta_entries_rx) = tokio::sync::watch::channel(0usize);
    let (delta_done_tx, mut delta_done_rx) = tokio::sync::watch::channel(0usize);
    let (backfill_entries_tx, mut backfill_entries_rx) = tokio::sync::watch::channel(0usize);
    let (backfill_done_tx, mut backfill_done_rx) = tokio::sync::watch::channel(0usize);

    let hub = ActivityHub::new(FixedPowerProbe::new(PowerSnapshot::default()), Arc::new(AtomicBool::new(true)), true);
    let ctrl = AccountControl::new();
    hub.register_loop(account.id.clone(), ctrl.clone());

    let acct_for_fac = account.clone();
    let base_for_fac = base.clone();
    let env = AccountLoopEnv {
        open_store,
        provider_factory: Arc::new(move || {
            let inner = build_graph_provider(&acct_for_fac, &base_for_fac, secrets.clone(), test_http_client());
            Ok(AccountProvider::Generic(Arc::new(ConcurrencyGuardProvider {
                inner,
                active: active_fac.clone(),
                peak: peak_fac.clone(),
                delta_entries: delta_entries_tx.clone(),
                delta_done: delta_done_tx.clone(),
                backfill_entries: backfill_entries_tx.clone(),
                backfill_done: backfill_done_tx.clone(),
            })))
        }),
        hub,
        ui: TestUiSink::new(),
        backfill_paused: Arc::new(AtomicBool::new(false)),
        doorbell_factory: None,
        backfill_resume: Arc::new(tokio::sync::Notify::new()),
        run_initial_pass: true,
        spawn_backfill: true,
        now_unix: Arc::new(|| 1_796_500_000),
        shared_graph_sem: None,
        shared_first_sync_sem: None,
        shared_backfill_sem: None,
        initial_stagger: Duration::ZERO,
        prefetch_sem: None,
    };

    let task = tokio::spawn(run_account_loop(account, SyncReason::Background, env, ctrl.clone()));

    // 1. Wait for initial delta to enter, advance its 200 ms sleep, and wait for it to finish.
    let _ = delta_entries_rx.wait_for(|&n| n >= 1).await.unwrap();
    tokio::task::yield_now().await;
    tokio::time::advance(Duration::from_millis(200)).await;
    let _ = delta_done_rx.wait_for(|&n| n >= 1).await.unwrap();

    // 2. Wait for backfill to acquire `sync_gate` and enter its 200 ms virtual sleep, then fire
    //    two sync kicks while backfill is mid-batch.
    let _ = backfill_entries_rx.wait_for(|&n| n >= 1).await.unwrap();
    tokio::task::yield_now().await;
    assert_eq!(active.load(Ordering::SeqCst), 1, "backfill should hold sync_gate mid-batch");
    let deltas_before_kick = *delta_entries_rx.borrow();
    ctrl.request(PassKind::InboxOnly, SyncReason::Background, false);
    ctrl.request(PassKind::InboxOnly, SyncReason::Background, false);
    tokio::task::yield_now().await;

    // 3. Advance backfill's 200 ms sleep; once backfill drops `sync_gate`, the kicked delta enters.
    tokio::time::advance(Duration::from_millis(200)).await;
    let _ = backfill_done_rx.wait_for(|&n| n >= 1).await.unwrap();
    let _ = delta_entries_rx.wait_for(|&n| n > deltas_before_kick).await.unwrap();
    tokio::task::yield_now().await;
    tokio::time::advance(Duration::from_millis(200)).await;
    let _ = delta_done_rx.wait_for(|&n| n > deltas_before_kick).await.unwrap();

    assert!(backfill_hits.load(Ordering::SeqCst) >= 1, "backfill should have run");
    assert!(delta_hits.load(Ordering::SeqCst) >= 2, "initial delta + kicks should have run");
    assert!(peak.load(Ordering::SeqCst) <= 2, "peak concurrent Graph requests exceeded 2: {}", peak.load(Ordering::SeqCst));
    assert_eq!(peak.load(Ordering::SeqCst), 1, "sync_gate serialises backfill and sync to 1 in-flight request");
    assert!(max_in_flight.load(Ordering::SeqCst) <= 2);

    ctrl.abort_all();
    task.abort();
}

#[tokio::test]
async fn token_reuse() {
    tokio::time::pause();
    let server = MockServer::start().await;
    let base = server.uri();
    let token_hits = Arc::new(AtomicUsize::new(0));
    mount_token_endpoint(&server, token_hits.clone()).await;

    let delta_hits = Arc::new(AtomicUsize::new(0));
    {
        struct Counter {
            base: String,
            hits: Arc<AtomicUsize>,
        }
        impl Respond for Counter {
            fn respond(&self, _: &Request) -> ResponseTemplate {
                let n = self.hits.fetch_add(1, Ordering::SeqCst) + 1;
                ResponseTemplate::new(200).set_body_json(json!({
                    "value": [],
                    "@odata.deltaLink": format!("{}/me/mailFolders/AQMkAInbox/messages/delta?$deltatoken=dt-{n}", self.base)
                }))
            }
        }
        Mock::given(method("GET"))
            .and(path("/me/mailFolders/AQMkAInbox/messages/delta"))
            .respond_with(Counter { base: base.clone(), hits: delta_hits.clone() })
            .mount(&server)
            .await;
    }

    let (_dir, open_store) = temp_store_opener();
    let account = graph_account();
    seed_graph_folders(&open_store().unwrap(), &account, &base, false);

    let keychain_writes = Arc::new(AtomicUsize::new(0));
    let mem = Memory::new();
    mem.set(&account.credential_service(), &account.email, b"rt-initial", Scope::Device).unwrap();
    let secrets: pm_crypto::keychain::Shared = Arc::new(CountingSecrets { inner: mem, writes: keychain_writes.clone() });

    let hub = ActivityHub::new(FixedPowerProbe::new(PowerSnapshot::default()), Arc::new(AtomicBool::new(true)), true);
    let ctrl = AccountControl::new();
    let acct_for_fac = account.clone();
    let base_for_fac = base.clone();
    let env = AccountLoopEnv {
        open_store,
        provider_factory: Arc::new(move || {
            Ok(AccountProvider::Generic(Arc::new(build_graph_provider(&acct_for_fac, &base_for_fac, secrets.clone(), test_http_client()))))
        }),
        hub,
        ui: TestUiSink::new(),
        backfill_paused: Arc::new(AtomicBool::new(false)),
        doorbell_factory: None,
        backfill_resume: Arc::new(tokio::sync::Notify::new()),
        run_initial_pass: false,
        spawn_backfill: false,
        now_unix: Arc::new(|| 1_796_500_000),
        shared_graph_sem: None,
        shared_first_sync_sem: None,
        shared_backfill_sem: None,
        initial_stagger: Duration::ZERO,
        prefetch_sem: None,
    };

    let task = tokio::spawn(run_account_loop(account, SyncReason::Background, env, ctrl.clone()));
    let (mut seq, _) = ctrl.wait_parked().await;

    // Run 10 passes through the long-lived provider.
    for _ in 1..=10 {
        ctrl.request(PassKind::InboxOnly, SyncReason::Background, false);
        (seq, _) = ctrl.wait_parked_after(seq).await;
    }

    assert_eq!(delta_hits.load(Ordering::SeqCst), 10);
    assert_eq!(token_hits.load(Ordering::SeqCst), 1, "10 passes must reuse the cached access token (1 token call)");
    assert_eq!(keychain_writes.load(Ordering::SeqCst), 1, "0 Keychain writes after the first token rotation");

    task.abort();
}

#[tokio::test]
async fn pairing_watch_only_polls_when_active() {
    tokio::time::pause();
    let active = Arc::new(AtomicBool::new(false));
    let notify = Arc::new(tokio::sync::Notify::new());
    let polls = Arc::new(AtomicUsize::new(0));

    let active_t = active.clone();
    let notify_t = notify.clone();
    let polls_t = polls.clone();
    let watcher = tokio::spawn(async move {
        loop {
            if !active_t.load(Ordering::Acquire) {
                notify_t.notified().await;
                continue;
            }
            polls_t.fetch_add(1, Ordering::SeqCst);
            if !active_t.load(Ordering::Acquire) {
                continue;
            }
            let _ = tokio::time::timeout(Duration::from_secs(10), notify_t.notified()).await;
        }
    });

    // While inactive (Settings -> Devices closed): 0 polls over 10 minutes.
    for _ in 0..60 {
        tokio::time::advance(Duration::from_secs(10)).await;
        tokio::task::yield_now().await;
    }
    assert_eq!(polls.load(Ordering::SeqCst), 0);

    // Open Settings -> Devices: immediate poll + 10 s cadence.
    active.store(true, Ordering::Release);
    notify.notify_one();
    for _ in 0..4 {
        tokio::task::yield_now().await;
    }
    assert_eq!(polls.load(Ordering::SeqCst), 1);

    for _ in 0..3 {
        tokio::time::advance(Duration::from_secs(10) + Duration::from_millis(5)).await;
        for _ in 0..8 {
            tokio::task::yield_now().await;
        }
    }
    assert_eq!(polls.load(Ordering::SeqCst), 4);

    // Close Settings -> Devices: stops immediately (0 more polls over next 10 minutes).
    active.store(false, Ordering::Release);
    notify.notify_one();
    for _ in 0..60 {
        tokio::time::advance(Duration::from_secs(10)).await;
        tokio::task::yield_now().await;
    }
    assert_eq!(polls.load(Ordering::SeqCst), 4);

    watcher.abort();
}

#[tokio::test]
async fn idle_hour_https_budget_graph() {
    tokio::time::pause();
    let server = MockServer::start().await;
    let base = server.uri();

    let total_https = Arc::new(AtomicUsize::new(0));
    let token_hits = Arc::new(AtomicUsize::new(0));
    let inbox_hits = Arc::new(AtomicUsize::new(0));
    let batch_hits = Arc::new(AtomicUsize::new(0));
    let folder_hits = Arc::new(AtomicUsize::new(0));

    {
        struct TokenCounter(Arc<AtomicUsize>, Arc<AtomicUsize>);
        impl Respond for TokenCounter {
            fn respond(&self, _: &Request) -> ResponseTemplate {
                let n = self.0.fetch_add(1, Ordering::SeqCst) + 1;
                self.1.fetch_add(1, Ordering::SeqCst);
                ResponseTemplate::new(200).set_body_json(json!({
                    "access_token": format!("at-{n}"),
                    "refresh_token": format!("rt-{n}"),
                    "expires_in": 3600
                }))
            }
        }
        Mock::given(method("POST"))
            .and(path("/token"))
            .respond_with(TokenCounter(token_hits.clone(), total_https.clone()))
            .mount(&server)
            .await;
    }
    {
        struct InboxResponder(String, Arc<AtomicUsize>, Arc<AtomicUsize>);
        impl Respond for InboxResponder {
            fn respond(&self, _: &Request) -> ResponseTemplate {
                let n = self.1.fetch_add(1, Ordering::SeqCst) + 1;
                self.2.fetch_add(1, Ordering::SeqCst);
                ResponseTemplate::new(200).set_body_json(json!({
                    "value": [],
                    "@odata.deltaLink": format!("{}/me/mailFolders/AQMkAInbox/messages/delta?$deltatoken=dt-{n}", self.0)
                }))
            }
        }
        Mock::given(method("GET"))
            .and(path("/me/mailFolders/AQMkAInbox/messages/delta"))
            .respond_with(InboxResponder(base.clone(), inbox_hits.clone(), total_https.clone()))
            .mount(&server)
            .await;
    }
    {
        struct BatchResponder(String, Arc<AtomicUsize>, Arc<AtomicUsize>);
        impl Respond for BatchResponder {
            fn respond(&self, req: &Request) -> ResponseTemplate {
                let n = self.1.fetch_add(1, Ordering::SeqCst) + 1;
                self.2.fetch_add(1, Ordering::SeqCst);
                let body: serde_json::Value = req.body_json().unwrap();
                let responses: Vec<serde_json::Value> = body["requests"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|r| {
                        let id = r["id"].as_str().unwrap();
                        let url = r["url"].as_str().unwrap();
                        json!({
                            "id": id,
                            "status": 200,
                            "body": { "value": [], "@odata.deltaLink": format!("{}{url}&b={n}", self.0) }
                        })
                    })
                    .collect();
                ResponseTemplate::new(200).set_body_json(json!({ "responses": responses }))
            }
        }
        Mock::given(method("POST"))
            .and(path("/$batch"))
            .respond_with(BatchResponder(base.clone(), batch_hits.clone(), total_https.clone()))
            .mount(&server)
            .await;
    }
    {
        struct FolderResponder(Arc<AtomicUsize>, Arc<AtomicUsize>);
        impl Respond for FolderResponder {
            fn respond(&self, _: &Request) -> ResponseTemplate {
                self.0.fetch_add(1, Ordering::SeqCst);
                self.1.fetch_add(1, Ordering::SeqCst);
                ResponseTemplate::new(200).set_body_json(json!({
                    "value": [
                        {"id": "AQMkAInbox", "displayName": "Inbox", "totalItemCount": 10, "unreadItemCount": 0, "childFolderCount": 0},
                        {"id": "AQMkASent", "displayName": "Sent Items", "totalItemCount": 10, "unreadItemCount": 0, "childFolderCount": 0},
                        {"id": "AQMkADrafts", "displayName": "Drafts", "totalItemCount": 10, "unreadItemCount": 0, "childFolderCount": 0},
                        {"id": "AQMkAArchive", "displayName": "Archive", "totalItemCount": 10, "unreadItemCount": 0, "childFolderCount": 0},
                        {"id": "AQMkADeleted", "displayName": "Deleted Items", "totalItemCount": 10, "unreadItemCount": 0, "childFolderCount": 0}
                    ]
                }))
            }
        }
        Mock::given(method("GET"))
            .and(path("/me/mailFolders"))
            .respond_with(FolderResponder(folder_hits.clone(), total_https.clone()))
            .mount(&server)
            .await;
    }
    for (name, id) in [
        ("inbox", "AQMkAInbox"),
        ("sentitems", "AQMkASent"),
        ("drafts", "AQMkADrafts"),
        ("archive", "AQMkAArchive"),
        ("deleteditems", "AQMkADeleted"),
    ] {
        struct WkResponder(&'static str, Arc<AtomicUsize>);
        impl Respond for WkResponder {
            fn respond(&self, _: &Request) -> ResponseTemplate {
                self.1.fetch_add(1, Ordering::SeqCst);
                ResponseTemplate::new(200).set_body_json(json!({ "id": self.0 }))
            }
        }
        Mock::given(method("GET"))
            .and(path(format!("/me/mailFolders/{name}")))
            .respond_with(WkResponder(id, total_https.clone()))
            .mount(&server)
            .await;
    }

    let (_dir, open_store) = temp_store_opener();
    let account = graph_account();
    seed_graph_folders(&open_store().unwrap(), &account, &base, true);
    let secrets: pm_crypto::keychain::Shared = Arc::new(Memory::new());
    secrets.set(&account.credential_service(), &account.email, b"rt-0", Scope::Device).unwrap();
    let ui = TestUiSink::new();
    let hub = ActivityHub::new(FixedPowerProbe::new(PowerSnapshot::default()), Arc::new(AtomicBool::new(true)), true);
    let ctrl = AccountControl::new();
    let acct_for_fac = account.clone();
    let base_for_fac = base.clone();
    let env = AccountLoopEnv {
        open_store,
        provider_factory: Arc::new(move || {
            Ok(AccountProvider::Generic(Arc::new(build_graph_provider(&acct_for_fac, &base_for_fac, secrets.clone(), test_http_client()))))
        }),
        hub: hub.clone(),
        ui: ui.clone(),
        backfill_paused: Arc::new(AtomicBool::new(false)),
        doorbell_factory: None,
        backfill_resume: Arc::new(tokio::sync::Notify::new()),
        run_initial_pass: false,
        spawn_backfill: false,
        now_unix: Arc::new(|| 1_796_500_000),
        shared_graph_sem: None,
        shared_first_sync_sem: None,
        shared_backfill_sem: None,
        initial_stagger: Duration::ZERO,
        prefetch_sem: None,
    };

    let task = tokio::spawn(run_account_loop(account, SyncReason::Background, env, ctrl.clone()));
    let _ = ctrl.wait_parked().await;

    // 1. Key idle hour (<= 400 HTTPS requests, 0 UI updates).
    advance_loop_for(&ctrl, Duration::from_secs(3600)).await;
    let key_total = total_https.load(Ordering::SeqCst);
    let key_inbox = inbox_hits.load(Ordering::SeqCst);
    let key_batch = batch_hits.load(Ordering::SeqCst);
    let key_folders = folder_hits.load(Ordering::SeqCst);
    assert!(
        key_total <= 400,
        "Key idle hour exceeded 400 HTTPS: total={key_total} (inbox={key_inbox}, batch={key_batch}, folders={key_folders})"
    );
    assert_eq!(ui.update_count(), 0);
    // Token has expires_in=3600 and refreshes 60 s before expiry, so under virtual tokio::time::Instant
    // an idle hour triggers at most 2 token refreshes (t=0 and t=3540 s), never once per poll.
    assert!(
        (1..=2).contains(&token_hits.load(Ordering::SeqCst)),
        "expected 1..=2 token refreshes in 1 h, got {}",
        token_hits.load(Ordering::SeqCst)
    );

    // 2. Background AC idle hour (<= 75 HTTPS requests, 0 UI updates).
    set_activity_and_settle(&hub, &ctrl, Activity::Background { battery: false }).await;
    total_https.store(0, Ordering::SeqCst);
    inbox_hits.store(0, Ordering::SeqCst);
    batch_hits.store(0, Ordering::SeqCst);
    folder_hits.store(0, Ordering::SeqCst);
    advance_loop_for(&ctrl, Duration::from_secs(3600)).await;
    let bg_ac_total = total_https.load(Ordering::SeqCst);
    assert!(bg_ac_total <= 75, "Background AC idle hour exceeded 75 HTTPS: total={bg_ac_total}");
    assert_eq!(ui.update_count(), 0);

    // 3. Background battery idle hour (<= 40 HTTPS requests, 0 UI updates).
    set_activity_and_settle(&hub, &ctrl, Activity::Background { battery: true }).await;
    total_https.store(0, Ordering::SeqCst);
    advance_loop_for(&ctrl, Duration::from_secs(3600)).await;
    let bg_bat_total = total_https.load(Ordering::SeqCst);
    assert!(bg_bat_total <= 40, "Background battery idle hour exceeded 40 HTTPS: total={bg_bat_total}");
    assert_eq!(ui.update_count(), 0);

    eprintln!(
        "idle_hour_https_budget_graph: key={key_total} (inbox={key_inbox}, batch={key_batch}, folders={key_folders}), bg_ac={bg_ac_total}, bg_battery={bg_bat_total}"
    );
    task.abort();
}

#[tokio::test]
async fn shared_mailbox_runs_in_i1_loop_with_users_path_shared_token_and_fresh_mail() {
    use wiremock::matchers::path_regex;

    tokio::time::pause();
    let server = MockServer::start().await;
    let base = server.uri();
    let now_unix: i64 = 1_796_500_000;
    let token_hits = Arc::new(AtomicUsize::new(0));
    mount_token_endpoint(&server, token_hits.clone()).await;

    // Shared mailbox must NEVER hit /me.
    Mock::given(path_regex("^/me(/.*)?$"))
        .respond_with(ResponseTemplate::new(500).set_body_string("shared mailbox hit /me"))
        .expect(0)
        .mount(&server)
        .await;

    let prefix = "/users/support%40northwind.example";
    Mock::given(method("GET"))
        .and(path(format!("{prefix}/mailFolders/AQMkAInbox/messages/delta")))
        .and(query_param("$deltatoken", "dt-0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "value": [{
                "id": "SHm-fresh",
                "conversationId": "conv-sh-1",
                "internetMessageId": "<sh-fresh@lakeside.example>",
                "subject": "Shared inbox ticket",
                "bodyPreview": "Customer needs help with invoice.",
                "from": {"emailAddress": {"name": "Mira Santos", "address": "mira@lakeside.example"}},
                "toRecipients": [{"emailAddress": {"name": "Support", "address": "support@northwind.example"}}],
                "ccRecipients": [],
                "receivedDateTime": iso(now_unix - 15),
                "isRead": false,
                "flag": {"flagStatus": "notFlagged"},
                "hasAttachments": false,
                "isDraft": false
            }],
            "@odata.deltaLink": format!("{base}{prefix}/mailFolders/AQMkAInbox/messages/delta?$deltatoken=dt-1")
        })))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path(format!("{prefix}/mailFolders/AQMkAInbox/messages/delta")))
        .and(query_param("$deltatoken", "dt-1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "value": [],
            "@odata.deltaLink": format!("{base}{prefix}/mailFolders/AQMkAInbox/messages/delta?$deltatoken=dt-2")
        })))
        .mount(&server)
        .await;

    let (_dir, open_store) = temp_store_opener();
    let parent = Account {
        id: AccountId::new("sh-parent-i1"),
        provider: ProviderKind::Graph,
        email: "alex@northwind.example".into(),
        display_name: Some("Alex".into()),
        color: 0,
        imap: None,
        aliases: vec![],
        parent: None,
        send_mode: pm_core::SendMode::Unknown,
    };
    let child = Account {
        id: AccountId::new("sh-child-i1"),
        provider: ProviderKind::Graph,
        email: "support@northwind.example".into(),
        display_name: Some("Support".into()),
        color: 2,
        imap: None,
        aliases: vec![],
        parent: Some(parent.id.clone()),
        send_mode: pm_core::SendMode::SendAs,
    };
    {
        let store = open_store().unwrap();
        store.upsert_account(&parent).unwrap();
        store.upsert_account(&child).unwrap();
        let inbox = Mailbox {
            id: MailboxId::for_remote(&child.id, "AQMkAInbox"),
            account: child.id.clone(),
            remote_name: "AQMkAInbox".into(),
            name: "Inbox".into(),
            role: MailboxRole::Inbox,
            uid_validity: None,
            unread: 0,
            total: 1,
        };
        store.upsert_mailbox(&inbox).unwrap();
        let tok = format!("{base}{prefix}/mailFolders/AQMkAInbox/messages/delta?$deltatoken=dt-0");
        store.set_sync_token(&inbox.id, Some(&tok)).unwrap();
        store.set_backfill_done(&inbox.id, true).unwrap();
    }

    // Only the parent has a Keychain item; the shared child has none.
    let secrets: pm_crypto::keychain::Shared = Arc::new(Memory::new());
    secrets.set(&parent.credential_service(), &parent.email, b"rt-parent", Scope::Device).unwrap();
    assert!(secrets.get(&child.credential_service(), &child.email, Scope::Device).unwrap().is_none());

    let shared_tokens = Arc::new(TokenSource::new(
        test_http_client(),
        format!("{base}/token"),
        secrets,
        parent.credential_service(),
        parent.email.clone(),
        pm_sync::graph::oauth::scopes(true),
    ));
    let factory_calls = Arc::new(AtomicUsize::new(0));
    let ui = TestUiSink::new();
    let hub = ActivityHub::new(FixedPowerProbe::new(PowerSnapshot::default()), Arc::new(AtomicBool::new(true)), true);
    let ctrl = AccountControl::new();
    let child_fac = child.clone();
    let base_fac = base.clone();
    let factory_calls_c = factory_calls.clone();
    let env = AccountLoopEnv {
        open_store: open_store.clone(),
        provider_factory: Arc::new(move || {
            factory_calls_c.fetch_add(1, Ordering::SeqCst);
            let p = GraphProvider::new(child_fac.id.clone(), shared_tokens.clone(), test_http_client())
                .with_base(base_fac.clone())
                .for_mailbox(&child_fac.email)?;
            Ok(AccountProvider::Generic(Arc::new(p)))
        }),
        doorbell_factory: None,
        hub: hub.clone(),
        ui: ui.clone(),
        backfill_paused: Arc::new(AtomicBool::new(false)),
        backfill_resume: Arc::new(tokio::sync::Notify::new()),
        run_initial_pass: true,
        spawn_backfill: false,
        now_unix: Arc::new(move || now_unix),
        shared_graph_sem: Some(Arc::new(tokio::sync::Semaphore::new(4))),
        shared_first_sync_sem: Some(Arc::new(tokio::sync::Semaphore::new(2))),
        shared_backfill_sem: Some(Arc::new(tokio::sync::Semaphore::new(1))),
        initial_stagger: Duration::ZERO,
        prefetch_sem: None,
    };

    let task = tokio::spawn(run_account_loop(child, SyncReason::Background, env, ctrl.clone()));
    // Initial pass runs before the loop parks for the first time.
    let _ = ctrl.wait_parked().await;
    advance_loop_for(&ctrl, Duration::from_secs(12)).await;

    let reqs = server.received_requests().await.unwrap();
    let req_summary: Vec<String> = reqs.iter().map(|r| format!("{} {}", r.method, r.url)).collect();
    assert_eq!(factory_calls.load(Ordering::SeqCst), 1, "long-lived shared provider built once");
    assert_eq!(token_hits.load(Ordering::SeqCst), 1, "parent token source fetched once; reqs={req_summary:?}");
    let fresh = ui.fresh_seen.lock().unwrap().clone();
    assert_eq!(fresh.len(), 1, "detect_fresh_inbox_messages must fire for shared mailboxes; reqs={req_summary:?}");
    assert_eq!(fresh[0].subject, "Shared inbox ticket");
    assert!(ui.errors.lock().unwrap().is_empty(), "unexpected errors: {:?}", ui.errors.lock().unwrap());

    task.abort();
}

#[tokio::test]
async fn shared_mailbox_403_records_no_access_never_pauses_parent_and_ignores_passive_kicks() {
    tokio::time::pause();
    let server = MockServer::start().await;
    let base = server.uri();
    mount_token_endpoint(&server, Arc::new(AtomicUsize::new(0))).await;

    let hits_403 = Arc::new(AtomicUsize::new(0));
    struct DenyResponder(Arc<AtomicUsize>);
    impl Respond for DenyResponder {
        fn respond(&self, _: &Request) -> ResponseTemplate {
            self.0.fetch_add(1, Ordering::SeqCst);
            ResponseTemplate::new(403).set_body_json(json!({
                "error": {"code": "ErrorAccessDenied", "message": "Access is denied."}
            }))
        }
    }
    let prefix = "/users/denied%40northwind.example";
    Mock::given(method("GET"))
        .and(path(format!("{prefix}/mailFolders/AQMkAInbox/messages/delta")))
        .respond_with(DenyResponder(hits_403.clone()))
        .mount(&server)
        .await;

    let (_dir, open_store) = temp_store_opener();
    let parent = Account {
        id: AccountId::new("sh-parent-403"),
        provider: ProviderKind::Graph,
        email: "alex@northwind.example".into(),
        display_name: Some("Alex".into()),
        color: 0,
        imap: None,
        aliases: vec![],
        parent: None,
        send_mode: pm_core::SendMode::Unknown,
    };
    let child = Account {
        id: AccountId::new("sh-child-403"),
        provider: ProviderKind::Graph,
        email: "denied@northwind.example".into(),
        display_name: Some("Denied".into()),
        color: 4,
        imap: None,
        aliases: vec![],
        parent: Some(parent.id.clone()),
        send_mode: pm_core::SendMode::Unknown,
    };
    {
        let store = open_store().unwrap();
        store.upsert_account(&parent).unwrap();
        store.upsert_account(&child).unwrap();
        let inbox = Mailbox {
            id: MailboxId::for_remote(&child.id, "AQMkAInbox"),
            account: child.id.clone(),
            remote_name: "AQMkAInbox".into(),
            name: "Inbox".into(),
            role: MailboxRole::Inbox,
            uid_validity: None,
            unread: 0,
            total: 0,
        };
        store.upsert_mailbox(&inbox).unwrap();
        let tok = format!("{base}{prefix}/mailFolders/AQMkAInbox/messages/delta?$deltatoken=dt-0");
        store.set_sync_token(&inbox.id, Some(&tok)).unwrap();
    }

    let secrets: pm_crypto::keychain::Shared = Arc::new(Memory::new());
    secrets.set(&parent.credential_service(), &parent.email, b"rt-parent", Scope::Device).unwrap();
    let shared_tokens = Arc::new(TokenSource::new(
        test_http_client(),
        format!("{base}/token"),
        secrets,
        parent.credential_service(),
        parent.email.clone(),
        pm_sync::graph::oauth::scopes(true),
    ));

    let ui = TestUiSink::new();
    let hub = ActivityHub::new(FixedPowerProbe::new(PowerSnapshot::default()), Arc::new(AtomicBool::new(true)), true);
    // Register parent loop to prove a child 403 never removes or pauses the parent.
    let parent_ctrl = AccountControl::new();
    hub.register_loop(parent.id.clone(), parent_ctrl);

    let child_ctrl = AccountControl::new();
    hub.register_loop(child.id.clone(), child_ctrl.clone());
    let child_fac = child.clone();
    let base_fac = base.clone();
    let env = AccountLoopEnv {
        open_store: open_store.clone(),
        provider_factory: Arc::new(move || {
            let p = GraphProvider::new(child_fac.id.clone(), shared_tokens.clone(), test_http_client())
                .with_base(base_fac.clone())
                .for_mailbox(&child_fac.email)?;
            Ok(AccountProvider::Generic(Arc::new(p)))
        }),
        doorbell_factory: None,
        hub: hub.clone(),
        ui: ui.clone(),
        backfill_paused: Arc::new(AtomicBool::new(false)),
        backfill_resume: Arc::new(tokio::sync::Notify::new()),
        run_initial_pass: true,
        spawn_backfill: false,
        now_unix: Arc::new(|| 1_796_500_000),
        shared_graph_sem: Some(Arc::new(tokio::sync::Semaphore::new(4))),
        shared_first_sync_sem: None,
        shared_backfill_sem: None,
        initial_stagger: Duration::ZERO,
        prefetch_sem: None,
    };

    let task = tokio::spawn(run_account_loop(child.clone(), SyncReason::Background, env, child_ctrl.clone()));
    // Initial pass gets 403, records NoAccess, and parks in the 6 h backoff select!.
    let (seq, _) = child_ctrl.wait_parked().await;

    assert_eq!(hits_403.load(Ordering::SeqCst), 1);
    assert!(hub.get_loop(&parent.id).is_some(), "shared 403 must never pause or remove the parent loop");
    let kinds = ui.error_kinds.lock().unwrap().clone();
    assert_eq!(kinds.len(), 1);
    assert!(matches!(kinds[0].0, pm_sync::ErrorKind::NoAccess { .. }), "expected NoAccess, got {:?}", kinds[0]);
    assert_eq!(kinds[0].1, Some(6 * 3600), "first NoAccess retry delay must be 6 h");

    // Verify AppState keeps global online true and never sends parent to re-auth.
    let mut app = crate::state::AppState::new();
    app.accounts = vec![parent.clone(), child.clone()];
    app.record_sync_error_with_retry(
        &child,
        &pm_sync::Error::NoAccess { mailbox: child.email.clone(), code: "ErrorAccessDenied".into() },
        Some(6 * 3600),
    );
    assert!(app.sys.network_online, "shared 403 must never flip global offline");
    assert!(app.sys.auth_expired.is_empty(), "shared 403 must never send parent to re-auth");
    assert!(
        app.sys.shared_warnings.iter().any(|w| w.account == child.id && w.kind == crate::shared::SharedWarningKind::NoAccess),
        "expected NoAccess warning on shared child"
    );

    // Passive background focus kicks during 6 h backoff must NOT re-hit Graph.
    hub.kick_all(PassKind::InboxOnly, SyncReason::Background, false);
    let _ = child_ctrl.wait_parked_after(seq).await;
    advance_loop_for(&child_ctrl, Duration::from_secs(2)).await;
    let (seq, _) = child_ctrl.wait_parked().await;
    assert_eq!(hits_403.load(Ordering::SeqCst), 1, "passive focus kick must not hammer 403 shared mailbox");

    // Explicit User retry wakes backoff immediately.
    child_ctrl.request(PassKind::InboxOnly, SyncReason::User, false);
    let _ = child_ctrl.wait_parked_after(seq).await;
    assert_eq!(hits_403.load(Ordering::SeqCst), 2, "explicit user retry must wake NoAccess backoff");

    task.abort();
}

#[tokio::test]
async fn shared_mailbox_loop_respects_four_concurrent_graph_cap() {
    let server = MockServer::start().await;
    let base = server.uri();
    mount_token_endpoint(&server, Arc::new(AtomicUsize::new(0))).await;

    let in_flight = Arc::new(AtomicUsize::new(0));
    let max_in_flight = Arc::new(AtomicUsize::new(0));
    let completed = Arc::new(AtomicUsize::new(0));

    struct SlowDelta {
        base: String,
        in_flight: Arc<AtomicUsize>,
        max_in_flight: Arc<AtomicUsize>,
        completed: Arc<AtomicUsize>,
    }
    impl Respond for SlowDelta {
        fn respond(&self, req: &Request) -> ResponseTemplate {
            let cur = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
            self.max_in_flight.fetch_max(cur, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(60));
            self.in_flight.fetch_sub(1, Ordering::SeqCst);
            self.completed.fetch_add(1, Ordering::SeqCst);
            let p = req.url.path();
            ResponseTemplate::new(200).set_body_json(json!({
                "value": [],
                "@odata.deltaLink": format!("{}{p}?$deltatoken=dt-1", self.base)
            }))
        }
    }

    Mock::given(method("GET"))
        .and(wiremock::matchers::path_regex("^/users/.*/mailFolders/AQMkAInbox/messages/delta$"))
        .respond_with(SlowDelta {
            base: base.clone(),
            in_flight: in_flight.clone(),
            max_in_flight: max_in_flight.clone(),
            completed: completed.clone(),
        })
        .mount(&server)
        .await;

    let (_dir, open_store) = temp_store_opener();
    let parent = Account {
        id: AccountId::new("sh-parent-cap"),
        provider: ProviderKind::Graph,
        email: "alex@northwind.example".into(),
        display_name: Some("Alex".into()),
        color: 0,
        imap: None,
        aliases: vec![],
        parent: None,
        send_mode: pm_core::SendMode::Unknown,
    };
    let secrets: pm_crypto::keychain::Shared = Arc::new(Memory::new());
    secrets.set(&parent.credential_service(), &parent.email, b"rt-parent", Scope::Device).unwrap();
    let shared_tokens = Arc::new(TokenSource::new(
        test_http_client(),
        format!("{base}/token"),
        secrets,
        parent.credential_service(),
        parent.email.clone(),
        pm_sync::graph::oauth::scopes(true),
    ));
    let sem = Arc::new(tokio::sync::Semaphore::new(4));
    // Background cadence (60 s) so slow machine load cannot trigger a second pass before all 6 finish.
    let hub = ActivityHub::new(FixedPowerProbe::new(PowerSnapshot::default()), Arc::new(AtomicBool::new(true)), false);
    let ui = TestUiSink::new();

    {
        let store = open_store().unwrap();
        store.upsert_account(&parent).unwrap();
    }

    let mut tasks = Vec::new();
    let mut ctrls = Vec::new();
    for i in 0..6usize {
        let email = format!("team{i}@northwind.example");
        let encoded = format!("team{i}%40northwind.example");
        let child = Account {
            id: AccountId::new(format!("sh-cap-{i}")),
            provider: ProviderKind::Graph,
            email: email.clone(),
            display_name: Some(format!("Team {i}")),
            color: (i as u8) % 8,
            imap: None,
            aliases: vec![],
            parent: Some(parent.id.clone()),
            send_mode: pm_core::SendMode::SendAs,
        };
        {
            let store = open_store().unwrap();
            store.upsert_account(&child).unwrap();
            let inbox = Mailbox {
                id: MailboxId::for_remote(&child.id, "AQMkAInbox"),
                account: child.id.clone(),
                remote_name: "AQMkAInbox".into(),
                name: "Inbox".into(),
                role: MailboxRole::Inbox,
                uid_validity: None,
                unread: 0,
                total: 0,
            };
            store.upsert_mailbox(&inbox).unwrap();
            let tok = format!("{base}/users/{encoded}/mailFolders/AQMkAInbox/messages/delta?$deltatoken=dt-0");
            store.set_sync_token(&inbox.id, Some(&tok)).unwrap();
        }
        let tokens = shared_tokens.clone();
        let child_fac = child.clone();
        let base_fac = base.clone();
        let env = AccountLoopEnv {
            open_store: open_store.clone(),
            provider_factory: Arc::new(move || {
                let p = GraphProvider::new(child_fac.id.clone(), tokens.clone(), test_http_client())
                    .with_base(base_fac.clone())
                    .for_mailbox(&child_fac.email)?;
                Ok(AccountProvider::Generic(Arc::new(p)))
            }),
            doorbell_factory: None,
            hub: hub.clone(),
            ui: ui.clone(),
            backfill_paused: Arc::new(AtomicBool::new(false)),
            backfill_resume: Arc::new(tokio::sync::Notify::new()),
            run_initial_pass: true,
            spawn_backfill: false,
            now_unix: Arc::new(|| 1_796_500_000),
            shared_graph_sem: Some(sem.clone()),
            shared_first_sync_sem: None,
            shared_backfill_sem: None,
            initial_stagger: Duration::ZERO,
            prefetch_sem: None,
        };
        let ctrl = AccountControl::new();
        ctrls.push(ctrl.clone());
        tasks.push(tokio::spawn(run_account_loop(child, SyncReason::Background, env, ctrl)));
    }

    for ctrl in &ctrls {
        let _ = ctrl.wait_parked().await;
    }
    for t in tasks {
        t.abort();
    }
    assert_eq!(completed.load(Ordering::SeqCst), 6, "all 6 shared mailboxes should complete");
    assert!(
        max_in_flight.load(Ordering::SeqCst) <= 4,
        "concurrent Graph requests exceeded cap of 4: {}",
        max_in_flight.load(Ordering::SeqCst)
    );
}

// ───────────────────────────── Package I2 · Microsoft doorbell tests ─────────────────────────────

async fn mount_dual_resource_token_endpoint(
    server: &MockServer,
    imap_expires_in: i64,
    imap_error: Option<(&'static str, &'static str)>,
) -> Arc<AtomicUsize> {
    struct DualTokenResponder {
        imap_expires_in: i64,
        imap_error: Option<(&'static str, &'static str)>,
        calls: Arc<AtomicUsize>,
    }
    impl Respond for DualTokenResponder {
        fn respond(&self, req: &Request) -> ResponseTemplate {
            let n = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
            let body = std::str::from_utf8(&req.body).unwrap_or("");
            let is_imap = body.contains("IMAP.AccessAsUser.All");
            if is_imap && let Some((err, desc)) = self.imap_error {
                return ResponseTemplate::new(400).set_body_json(json!({
                    "error": err,
                    "error_description": desc,
                }));
            }
            if is_imap {
                ResponseTemplate::new(200).set_body_json(json!({
                    "token_type": "Bearer",
                    "expires_in": self.imap_expires_in,
                    "access_token": "at-imap",
                    "refresh_token": format!("rt-{n}"),
                    "scope": pm_sync::graph::oauth::IMAP_SCOPES,
                }))
            } else {
                let granted = if body.contains("Mail.ReadWrite.Shared") {
                    pm_sync::graph::oauth::scopes(true)
                } else {
                    pm_sync::graph::oauth::SCOPES.to_owned()
                };
                ResponseTemplate::new(200).set_body_json(json!({
                    "token_type": "Bearer",
                    "expires_in": 3600,
                    "access_token": "at-graph",
                    "refresh_token": format!("rt-{n}"),
                    "scope": granted,
                }))
            }
        }
    }
    let calls = Arc::new(AtomicUsize::new(0));
    Mock::given(method("POST"))
        .and(path("/token"))
        .respond_with(DualTokenResponder { imap_expires_in, imap_error, calls: calls.clone() })
        .mount(server)
        .await;
    calls
}

#[tokio::test]
async fn doorbell_rings_on_exists() {
    tokio::time::pause();
    let server = MockServer::start().await;
    let base = server.uri();
    mount_dual_resource_token_endpoint(&server, 3600, None).await;

    let delta_hits = Arc::new(AtomicUsize::new(0));
    {
        struct RingDeltaResponder(String, Arc<AtomicUsize>);
        impl Respond for RingDeltaResponder {
            fn respond(&self, _: &Request) -> ResponseTemplate {
                let n = self.1.fetch_add(1, Ordering::SeqCst) + 1;
                ResponseTemplate::new(200).set_body_json(json!({
                    "value": [{
                        "id": format!("msg-ring-{n}"),
                        "conversationId": format!("conv-ring-{n}"),
                        "internetMessageId": format!("<ring-{n}@northwind.example>"),
                        "subject": "Doorbell arrival",
                        "bodyPreview": "Arrived via IDLE ring",
                        "from": { "emailAddress": { "name": "Mira Santos", "address": "mira@lakeside.example" } },
                        "toRecipients": [{ "emailAddress": { "address": "support@fernhill.example" } }],
                        "receivedDateTime": "2026-12-07T15:00:00Z",
                        "isRead": false,
                        "flag": { "flagStatus": "notFlagged" },
                        "hasAttachments": false,
                        "isDraft": false
                    }],
                    "@odata.deltaLink": format!("{}/me/mailFolders/AQMkAInbox/messages/delta?$deltatoken=dt-{n}", self.0)
                }))
            }
        }
        Mock::given(method("GET"))
            .and(path("/me/mailFolders/AQMkAInbox/messages/delta"))
            .respond_with(RingDeltaResponder(base.clone(), delta_hits.clone()))
            .mount(&server)
            .await;
    }

    let fake = FakeImap::new();
    let (_dir, open_store) = temp_store_opener();
    let account = graph_account();
    seed_graph_folders(&open_store().unwrap(), &account, &base, true);

    let secrets: pm_crypto::keychain::Shared = Arc::new(Memory::new());
    secrets.set(&account.credential_service(), &account.email, b"rt-0", Scope::Device).unwrap();
    let ui = TestUiSink::new();
    let hub = ActivityHub::new(FixedPowerProbe::new(PowerSnapshot::default()), Arc::new(AtomicBool::new(true)), true);
    let ctrl = AccountControl::new();
    let _clock_guard = spawn_io_clock_guard(&ctrl);
    let acct_for_fac = account.clone();
    let base_for_fac = base.clone();
    let fake_for_db = fake.clone();
    let email_for_db = account.email.clone();

    let env = AccountLoopEnv {
        open_store: open_store.clone(),
        provider_factory: Arc::new(move || {
            Ok(AccountProvider::Graph(Arc::new(build_graph_provider(&acct_for_fac, &base_for_fac, secrets.clone(), test_http_client()))))
        }),
        doorbell_factory: Some(Arc::new(move |g| {
            pm_sync::graph::doorbell::Doorbell::new(email_for_db.clone(), g.tokens().clone())
                .with_stream_factory(fake_for_db.stream_factory())
        })),
        hub: hub.clone(),
        ui: ui.clone(),
        backfill_paused: Arc::new(AtomicBool::new(false)),
        backfill_resume: Arc::new(tokio::sync::Notify::new()),
        run_initial_pass: false,
        spawn_backfill: false,
        now_unix: Arc::new(|| 1_796_655_660),
        shared_graph_sem: None,
        shared_first_sync_sem: None,
        shared_backfill_sem: None,
        initial_stagger: Duration::ZERO,
        prefetch_sem: None,
    };

    let task = tokio::spawn(run_account_loop(account.clone(), SyncReason::Background, env, ctrl.clone()));
    let ((lseq, _), _) = ctrl.wait_all_parked().await;
    assert_eq!(fake.idle_count(), 1);
    assert_eq!(ui.push_states.lock().unwrap().get(&account.id), Some(&Some(pm_core::PushState::On)));
    assert_eq!(fake.xoauth2_payloads(), vec!["user=support@fernhill.example\x01auth=Bearer at-imap\x01\x01"]);
    assert_eq!(delta_hits.load(Ordering::SeqCst), 0);

    // Inject `* 3 EXISTS` -> ring triggers one Graph inbox delta within 50 ms virtual time.
    let t0 = tokio::time::Instant::now();
    fake.inject_exists(3);
    let _ = ctrl.wait_parked_after(lseq).await;
    let _ = ctrl.wait_all_parked().await;
    assert!(t0.elapsed() <= Duration::from_millis(50), "ring delta must fire within 50 ms virtual time, took {:?}", t0.elapsed());
    assert_eq!(delta_hits.load(Ordering::SeqCst), 1, "expected exactly one Graph inbox delta within 50 ms");
    assert_eq!(open_store().unwrap().account_push_state(&account.id).unwrap().0, Some(pm_core::PushState::On));

    // Confirm no spurious 2 s retry since the delta was non-empty.
    advance_doorbell_loop_for(&ctrl, Duration::from_secs(5)).await;
    assert_eq!(delta_hits.load(Ordering::SeqCst), 1);

    task.abort();
}

#[tokio::test]
async fn doorbell_ring_empty_delta_retries_once_after_2s() {
    tokio::time::pause();
    let server = MockServer::start().await;
    let base = server.uri();
    mount_dual_resource_token_endpoint(&server, 3600, None).await;

    let delta_hits = Arc::new(AtomicUsize::new(0));
    {
        struct EmptyDeltaResponder(String, Arc<AtomicUsize>);
        impl Respond for EmptyDeltaResponder {
            fn respond(&self, _: &Request) -> ResponseTemplate {
                let n = self.1.fetch_add(1, Ordering::SeqCst) + 1;
                ResponseTemplate::new(200).set_body_json(json!({
                    "value": [],
                    "@odata.deltaLink": format!("{}/me/mailFolders/AQMkAInbox/messages/delta?$deltatoken=dt-{n}", self.0)
                }))
            }
        }
        Mock::given(method("GET"))
            .and(path("/me/mailFolders/AQMkAInbox/messages/delta"))
            .respond_with(EmptyDeltaResponder(base.clone(), delta_hits.clone()))
            .mount(&server)
            .await;
    }

    let fake = FakeImap::new();
    let (_dir, open_store) = temp_store_opener();
    let account = graph_account();
    seed_graph_folders(&open_store().unwrap(), &account, &base, true);

    let secrets: pm_crypto::keychain::Shared = Arc::new(Memory::new());
    secrets.set(&account.credential_service(), &account.email, b"rt-0", Scope::Device).unwrap();
    let ui = TestUiSink::new();
    let hub = ActivityHub::new(FixedPowerProbe::new(PowerSnapshot::default()), Arc::new(AtomicBool::new(true)), true);
    let ctrl = AccountControl::new();
    let _clock_guard = spawn_io_clock_guard(&ctrl);
    let acct_for_fac = account.clone();
    let base_for_fac = base.clone();
    let fake_for_db = fake.clone();
    let email_for_db = account.email.clone();

    let env = AccountLoopEnv {
        open_store,
        provider_factory: Arc::new(move || {
            Ok(AccountProvider::Graph(Arc::new(build_graph_provider(&acct_for_fac, &base_for_fac, secrets.clone(), test_http_client()))))
        }),
        doorbell_factory: Some(Arc::new(move |g| {
            pm_sync::graph::doorbell::Doorbell::new(email_for_db.clone(), g.tokens().clone())
                .with_stream_factory(fake_for_db.stream_factory())
        })),
        hub,
        ui: ui.clone(),
        backfill_paused: Arc::new(AtomicBool::new(false)),
        backfill_resume: Arc::new(tokio::sync::Notify::new()),
        run_initial_pass: false,
        spawn_backfill: false,
        now_unix: Arc::new(|| 1_796_655_660),
        shared_graph_sem: None,
        shared_first_sync_sem: None,
        shared_backfill_sem: None,
        initial_stagger: Duration::ZERO,
        prefetch_sem: None,
    };

    let task = tokio::spawn(run_account_loop(account.clone(), SyncReason::Background, env, ctrl.clone()));
    let ((lseq, _), _) = ctrl.wait_all_parked().await;
    assert_eq!(fake.idle_count(), 1);
    assert_eq!(ui.push_states.lock().unwrap().get(&account.id), Some(&Some(pm_core::PushState::On)));
    assert_eq!(delta_hits.load(Ordering::SeqCst), 0);

    fake.inject_exists(1);
    let _ = ctrl.wait_parked_after(lseq).await;
    let _ = ctrl.wait_all_parked().await;
    assert_eq!(delta_hits.load(Ordering::SeqCst), 1, "first ring delta");

    // Empty delta schedules strictly ONE retry after 2 s.
    advance_doorbell_loop_for(&ctrl, Duration::from_secs(2)).await;
    assert_eq!(delta_hits.load(Ordering::SeqCst), 2, "expected one 2 s retry on empty ring delta");

    // Advancing another 30 s must NOT trigger more retries (safety delta is 120 s).
    advance_doorbell_loop_for(&ctrl, Duration::from_secs(30)).await;
    assert_eq!(delta_hits.load(Ordering::SeqCst), 2, "must not retry more than once");

    task.abort();
}

#[tokio::test]
async fn doorbell_bye_reconnect() {
    tokio::time::pause();
    let server = MockServer::start().await;
    let base = server.uri();
    mount_dual_resource_token_endpoint(&server, 3600, None).await;

    let delta_hits = Arc::new(AtomicUsize::new(0));
    {
        struct CountDelta(String, Arc<AtomicUsize>);
        impl Respond for CountDelta {
            fn respond(&self, _: &Request) -> ResponseTemplate {
                let n = self.1.fetch_add(1, Ordering::SeqCst) + 1;
                ResponseTemplate::new(200).set_body_json(json!({
                    "value": [],
                    "@odata.deltaLink": format!("{}/me/mailFolders/AQMkAInbox/messages/delta?$deltatoken=dt-{n}", self.0)
                }))
            }
        }
        Mock::given(method("GET"))
            .and(path("/me/mailFolders/AQMkAInbox/messages/delta"))
            .respond_with(CountDelta(base.clone(), delta_hits.clone()))
            .mount(&server)
            .await;
    }

    let fake = FakeImap::new();
    let (_dir, open_store) = temp_store_opener();
    let account = graph_account();
    seed_graph_folders(&open_store().unwrap(), &account, &base, true);

    let secrets: pm_crypto::keychain::Shared = Arc::new(Memory::new());
    secrets.set(&account.credential_service(), &account.email, b"rt-0", Scope::Device).unwrap();
    let ui = TestUiSink::new();
    let hub = ActivityHub::new(FixedPowerProbe::new(PowerSnapshot::default()), Arc::new(AtomicBool::new(true)), true);
    let ctrl = AccountControl::new();
    let _clock_guard = spawn_io_clock_guard(&ctrl);
    let acct_for_fac = account.clone();
    let base_for_fac = base.clone();
    let fake_for_db = fake.clone();
    let email_for_db = account.email.clone();

    let env = AccountLoopEnv {
        open_store,
        provider_factory: Arc::new(move || {
            Ok(AccountProvider::Graph(Arc::new(build_graph_provider(&acct_for_fac, &base_for_fac, secrets.clone(), test_http_client()))))
        }),
        doorbell_factory: Some(Arc::new(move |g| {
            pm_sync::graph::doorbell::Doorbell::new(email_for_db.clone(), g.tokens().clone())
                .with_stream_factory(fake_for_db.stream_factory())
        })),
        hub,
        ui: ui.clone(),
        backfill_paused: Arc::new(AtomicBool::new(false)),
        backfill_resume: Arc::new(tokio::sync::Notify::new()),
        run_initial_pass: false,
        spawn_backfill: false,
        now_unix: Arc::new(|| 1_796_655_660),
        shared_graph_sem: None,
        shared_first_sync_sem: None,
        shared_backfill_sem: None,
        initial_stagger: Duration::ZERO,
        prefetch_sem: None,
    };

    let task = tokio::spawn(run_account_loop(account.clone(), SyncReason::Background, env, ctrl.clone()));
    let (_, (dseq, _)) = ctrl.wait_all_parked().await;
    assert_eq!(fake.idle_count(), 1);
    assert_eq!(ui.push_states.lock().unwrap().get(&account.id), Some(&Some(pm_core::PushState::On)));
    assert_eq!(fake.connection_count(), 1);
    assert_eq!(delta_hits.load(Ordering::SeqCst), 0);

    // Server sends * BYE -> doorbell parks in its 1 s backoff, then reconnects at 1 s virtual
    // time and runs one gap-covering delta.
    fake.inject_bye();
    let _ = ctrl.wait_doorbell_parked_after(dseq).await;
    advance_doorbell_loop_for(&ctrl, Duration::from_secs(1)).await;

    assert_eq!(fake.connection_count(), 2, "expected reconnect within 1 s virtual time after * BYE");
    assert_eq!(fake.idle_count(), 2);
    assert_eq!(delta_hits.load(Ordering::SeqCst), 1, "expected one gap-covering Graph inbox delta on reconnect");

    task.abort();
}

#[tokio::test]
async fn doorbell_imap_disabled() {
    tokio::time::pause();
    let server = MockServer::start().await;
    let base = server.uri();
    mount_dual_resource_token_endpoint(&server, 3600, None).await;

    let delta_hits = Arc::new(AtomicUsize::new(0));
    {
        struct CountDelta(String, Arc<AtomicUsize>);
        impl Respond for CountDelta {
            fn respond(&self, _: &Request) -> ResponseTemplate {
                let n = self.1.fetch_add(1, Ordering::SeqCst) + 1;
                ResponseTemplate::new(200).set_body_json(json!({
                    "value": [],
                    "@odata.deltaLink": format!("{}/me/mailFolders/AQMkAInbox/messages/delta?$deltatoken=dt-{n}", self.0)
                }))
            }
        }
        Mock::given(method("GET"))
            .and(path("/me/mailFolders/AQMkAInbox/messages/delta"))
            .respond_with(CountDelta(base.clone(), delta_hits.clone()))
            .mount(&server)
            .await;
    }
    // Mount folder endpoints so ⌘R (WithFolderList) succeeds cleanly.
    Mock::given(method("GET"))
        .and(path("/me/mailFolders"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "value": [{ "id": "AQMkAInbox", "displayName": "Inbox", "totalItemCount": 0, "unreadItemCount": 0, "childFolderCount": 0 }]
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/me/mailFolders/inbox"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "AQMkAInbox" })))
        .mount(&server)
        .await;

    let fake = FakeImap::new();
    fake.set_auth_reject(Some("AUTHENTICATE failed".into()));

    let (_dir, open_store) = temp_store_opener();
    let account = graph_account();
    seed_graph_folders(&open_store().unwrap(), &account, &base, false);

    let secrets: pm_crypto::keychain::Shared = Arc::new(Memory::new());
    secrets.set(&account.credential_service(), &account.email, b"rt-0", Scope::Device).unwrap();
    let ui = TestUiSink::new();
    let hub = ActivityHub::new(FixedPowerProbe::new(PowerSnapshot::default()), Arc::new(AtomicBool::new(true)), true);
    let ctrl = AccountControl::new();
    let _clock_guard = spawn_io_clock_guard(&ctrl);
    let acct_for_fac = account.clone();
    let base_for_fac = base.clone();
    let fake_for_db = fake.clone();
    let email_for_db = account.email.clone();

    let env = AccountLoopEnv {
        open_store: open_store.clone(),
        provider_factory: Arc::new(move || {
            Ok(AccountProvider::Graph(Arc::new(build_graph_provider(&acct_for_fac, &base_for_fac, secrets.clone(), test_http_client()))))
        }),
        doorbell_factory: Some(Arc::new(move |g| {
            pm_sync::graph::doorbell::Doorbell::new(email_for_db.clone(), g.tokens().clone())
                .with_stream_factory(fake_for_db.stream_factory())
        })),
        hub: hub.clone(),
        ui: ui.clone(),
        backfill_paused: Arc::new(AtomicBool::new(false)),
        backfill_resume: Arc::new(tokio::sync::Notify::new()),
        run_initial_pass: false,
        spawn_backfill: false,
        now_unix: Arc::new(|| 1_796_655_660),
        shared_graph_sem: None,
        shared_first_sync_sem: None,
        shared_backfill_sem: None,
        initial_stagger: Duration::ZERO,
        prefetch_sem: None,
    };

    let task = tokio::spawn(run_account_loop(account.clone(), SyncReason::Background, env, ctrl.clone()));
    let _ = ctrl.wait_all_parked().await;

    assert_eq!(fake.connection_count(), 1);
    assert_eq!(
        open_store().unwrap().account_push_state(&account.id).unwrap().0,
        Some(pm_core::PushState::ImapDisabled),
        "NO AUTHENTICATE failed must persist push_state = imap_disabled"
    );
    assert_eq!(ui.push_states.lock().unwrap().get(&account.id), Some(&Some(pm_core::PushState::ImapDisabled)));

    // Cadence falls back to 10 s key: over 60 s expect 6 +/- 1 inbox deltas.
    delta_hits.store(0, Ordering::SeqCst);
    advance_doorbell_loop_for(&ctrl, Duration::from_secs(60)).await;
    let hits_60s = delta_hits.load(Ordering::SeqCst);
    assert!((5..=7).contains(&hits_60s), "expected 6 +/- 1 key deltas in 60 s fallback, got {hits_60s}");

    // Must NOT retry doorbell within 24 h (switch to LowPower so advancing 12 h stays fast).
    set_activity_and_settle(&hub, &ctrl, Activity::LowPower).await;
    advance_doorbell_loop_for(&ctrl, Duration::from_secs(12 * 3600)).await;
    assert_eq!(fake.connection_count(), 1, "doorbell must not retry within 24 h");

    // ⌘R (WithFolderList + User) retries the doorbell immediately.
    let ((lseq, _), _) = ctrl.wait_all_parked().await;
    ctrl.request(PassKind::WithFolderList, SyncReason::User, true);
    let _ = ctrl.wait_parked_after(lseq).await;
    let _ = ctrl.wait_all_parked().await;
    assert_eq!(fake.connection_count(), 2, "⌘R must retry an imap_disabled doorbell");

    task.abort();
}

#[tokio::test]
async fn doorbell_no_consent() {
    tokio::time::pause();
    let server = MockServer::start().await;
    let base = server.uri();
    mount_dual_resource_token_endpoint(
        &server,
        3600,
        Some(("invalid_grant", "AADSTS65001: The user or administrator has not consented to use the application.")),
    )
    .await;

    let delta_hits = Arc::new(AtomicUsize::new(0));
    {
        struct CountDelta(String, Arc<AtomicUsize>);
        impl Respond for CountDelta {
            fn respond(&self, _: &Request) -> ResponseTemplate {
                let n = self.1.fetch_add(1, Ordering::SeqCst) + 1;
                ResponseTemplate::new(200).set_body_json(json!({
                    "value": [],
                    "@odata.deltaLink": format!("{}/me/mailFolders/AQMkAInbox/messages/delta?$deltatoken=dt-{n}", self.0)
                }))
            }
        }
        Mock::given(method("GET"))
            .and(path("/me/mailFolders/AQMkAInbox/messages/delta"))
            .respond_with(CountDelta(base.clone(), delta_hits.clone()))
            .mount(&server)
            .await;
    }

    let fake = FakeImap::new();
    let (_dir, open_store) = temp_store_opener();
    let account = graph_account();
    seed_graph_folders(&open_store().unwrap(), &account, &base, false);

    let secrets: pm_crypto::keychain::Shared = Arc::new(Memory::new());
    secrets.set(&account.credential_service(), &account.email, b"rt-0", Scope::Device).unwrap();
    let ui = TestUiSink::new();
    let hub = ActivityHub::new(FixedPowerProbe::new(PowerSnapshot::default()), Arc::new(AtomicBool::new(true)), true);
    let ctrl = AccountControl::new();
    let _clock_guard = spawn_io_clock_guard(&ctrl);
    let acct_for_fac = account.clone();
    let base_for_fac = base.clone();
    let fake_for_db = fake.clone();
    let email_for_db = account.email.clone();

    let env = AccountLoopEnv {
        open_store: open_store.clone(),
        provider_factory: Arc::new(move || {
            Ok(AccountProvider::Graph(Arc::new(build_graph_provider(&acct_for_fac, &base_for_fac, secrets.clone(), test_http_client()))))
        }),
        doorbell_factory: Some(Arc::new(move |g| {
            pm_sync::graph::doorbell::Doorbell::new(email_for_db.clone(), g.tokens().clone())
                .with_stream_factory(fake_for_db.stream_factory())
        })),
        hub,
        ui: ui.clone(),
        backfill_paused: Arc::new(AtomicBool::new(false)),
        backfill_resume: Arc::new(tokio::sync::Notify::new()),
        run_initial_pass: false,
        spawn_backfill: false,
        now_unix: Arc::new(|| 1_796_655_660),
        shared_graph_sem: None,
        shared_first_sync_sem: None,
        shared_backfill_sem: None,
        initial_stagger: Duration::ZERO,
        prefetch_sem: None,
    };

    let task = tokio::spawn(run_account_loop(account.clone(), SyncReason::Background, env, ctrl.clone()));
    let _ = ctrl.wait_all_parked().await;

    assert_eq!(fake.connection_count(), 0, "must never dial IMAP when token endpoint returns AADSTS65001");
    assert_eq!(
        open_store().unwrap().account_push_state(&account.id).unwrap().0,
        Some(pm_core::PushState::NeedsConsent),
        "AADSTS65001 must persist push_state = needs_consent"
    );
    assert_eq!(ui.push_states.lock().unwrap().get(&account.id), Some(&Some(pm_core::PushState::NeedsConsent)));

    // Graph sync continues completely unaffected (zero sync errors, 10 s key polling works).
    advance_doorbell_loop_for(&ctrl, Duration::from_secs(30)).await;
    assert!(ui.errors.lock().unwrap().is_empty(), "Graph sync must not report auth errors on IMAP AADSTS65001");
    assert!(delta_hits.load(Ordering::SeqCst) >= 2, "Graph inbox delta polling must continue normally");

    task.abort();
}

#[tokio::test]
async fn doorbell_healthy_idle_hour_https_budget() {
    tokio::time::pause();
    let server = MockServer::start().await;
    let base = server.uri();
    let total_https = Arc::new(AtomicUsize::new(0));
    let token_hits = mount_dual_resource_token_endpoint(&server, 3600, None).await;

    {
        struct InboxCounter(String, Arc<AtomicUsize>);
        impl Respond for InboxCounter {
            fn respond(&self, _: &Request) -> ResponseTemplate {
                let n = self.1.fetch_add(1, Ordering::SeqCst) + 1;
                ResponseTemplate::new(200).set_body_json(json!({
                    "value": [],
                    "@odata.deltaLink": format!("{}/me/mailFolders/AQMkAInbox/messages/delta?$deltatoken=dt-{n}", self.0)
                }))
            }
        }
        Mock::given(method("GET"))
            .and(path("/me/mailFolders/AQMkAInbox/messages/delta"))
            .respond_with(InboxCounter(base.clone(), total_https.clone()))
            .mount(&server)
            .await;
    }
    {
        struct BatchCounter(String, Arc<AtomicUsize>);
        impl Respond for BatchCounter {
            fn respond(&self, req: &Request) -> ResponseTemplate {
                let n = self.1.fetch_add(1, Ordering::SeqCst) + 1;
                let body: serde_json::Value = req.body_json().unwrap();
                let responses: Vec<serde_json::Value> = body["requests"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|r| {
                        let id = r["id"].as_str().unwrap();
                        let url = r["url"].as_str().unwrap();
                        json!({ "id": id, "status": 200, "body": { "value": [], "@odata.deltaLink": format!("{}{url}&b={n}", self.0) } })
                    })
                    .collect();
                ResponseTemplate::new(200).set_body_json(json!({ "responses": responses }))
            }
        }
        Mock::given(method("POST")).and(path("/$batch")).respond_with(BatchCounter(base.clone(), total_https.clone())).mount(&server).await;
    }
    {
        struct FolderCounter(Arc<AtomicUsize>);
        impl Respond for FolderCounter {
            fn respond(&self, _: &Request) -> ResponseTemplate {
                self.0.fetch_add(1, Ordering::SeqCst);
                ResponseTemplate::new(200).set_body_json(json!({
                    "value": [
                        { "id": "AQMkAInbox", "displayName": "Inbox", "totalItemCount": 0, "unreadItemCount": 0, "childFolderCount": 0 },
                        { "id": "AQMkASent", "displayName": "Sent Items", "totalItemCount": 0, "unreadItemCount": 0, "childFolderCount": 0 },
                        { "id": "AQMkADrafts", "displayName": "Drafts", "totalItemCount": 0, "unreadItemCount": 0, "childFolderCount": 0 },
                        { "id": "AQMkAArchive", "displayName": "Archive", "totalItemCount": 0, "unreadItemCount": 0, "childFolderCount": 0 },
                        { "id": "AQMkADeleted", "displayName": "Deleted Items", "totalItemCount": 0, "unreadItemCount": 0, "childFolderCount": 0 }
                    ]
                }))
            }
        }
        Mock::given(method("GET")).and(path("/me/mailFolders")).respond_with(FolderCounter(total_https.clone())).mount(&server).await;
    }
    for (name, id) in [
        ("inbox", "AQMkAInbox"),
        ("sentitems", "AQMkASent"),
        ("drafts", "AQMkADrafts"),
        ("archive", "AQMkAArchive"),
        ("deleteditems", "AQMkADeleted"),
    ] {
        struct WkCounter(&'static str, Arc<AtomicUsize>);
        impl Respond for WkCounter {
            fn respond(&self, _: &Request) -> ResponseTemplate {
                self.1.fetch_add(1, Ordering::SeqCst);
                ResponseTemplate::new(200).set_body_json(json!({ "id": self.0 }))
            }
        }
        Mock::given(method("GET"))
            .and(path(format!("/me/mailFolders/{name}")))
            .respond_with(WkCounter(id, total_https.clone()))
            .mount(&server)
            .await;
    }

    let fake = FakeImap::new();
    let (_dir, open_store) = temp_store_opener();
    let account = graph_account();
    seed_graph_folders(&open_store().unwrap(), &account, &base, true);
    let secrets: pm_crypto::keychain::Shared = Arc::new(Memory::new());
    secrets.set(&account.credential_service(), &account.email, b"rt-0", Scope::Device).unwrap();
    let ui = TestUiSink::new();
    let hub = ActivityHub::new(FixedPowerProbe::new(PowerSnapshot::default()), Arc::new(AtomicBool::new(true)), true);
    let ctrl = AccountControl::new();
    let _clock_guard = spawn_io_clock_guard(&ctrl);
    let acct_for_fac = account.clone();
    let base_for_fac = base.clone();
    let fake_for_db = fake.clone();
    let email_for_db = account.email.clone();

    let env = AccountLoopEnv {
        open_store,
        provider_factory: Arc::new(move || {
            Ok(AccountProvider::Graph(Arc::new(build_graph_provider(&acct_for_fac, &base_for_fac, secrets.clone(), test_http_client()))))
        }),
        doorbell_factory: Some(Arc::new(move |g| {
            pm_sync::graph::doorbell::Doorbell::new(email_for_db.clone(), g.tokens().clone())
                .with_stream_factory(fake_for_db.stream_factory())
        })),
        hub,
        ui: ui.clone(),
        backfill_paused: Arc::new(AtomicBool::new(false)),
        backfill_resume: Arc::new(tokio::sync::Notify::new()),
        run_initial_pass: false,
        spawn_backfill: false,
        now_unix: Arc::new(|| 1_796_655_660),
        shared_graph_sem: None,
        shared_first_sync_sem: None,
        shared_backfill_sem: None,
        initial_stagger: Duration::ZERO,
        prefetch_sem: None,
    };

    let task = tokio::spawn(run_account_loop(account.clone(), SyncReason::Background, env, ctrl.clone()));
    let _ = ctrl.wait_all_parked().await;
    assert_eq!(fake.idle_count(), 1);
    assert_eq!(ui.push_states.lock().unwrap().get(&account.id), Some(&Some(pm_core::PushState::On)));

    // 1-hour idle run in Activity::Key with healthy doorbell:
    // <= 60 Graph HTTPS requests, <= 8 IMAP connects (expected 2: initial + 55 min token rollover),
    // and 0 UI updates.
    advance_doorbell_loop_for(&ctrl, Duration::from_secs(3600)).await;
    let graph_https = total_https.load(Ordering::SeqCst);
    let tok_calls = token_hits.load(Ordering::SeqCst);
    let total = graph_https + tok_calls;
    assert!(total <= 60, "Key idle hour with healthy doorbell exceeded 60 HTTPS: graph={graph_https}, token={tok_calls}, total={total}");
    assert!(fake.connection_count() <= 8, "doorbell reconnect storm: {} connects/hour", fake.connection_count());
    assert_eq!(ui.update_count(), 0);

    eprintln!(
        "doorbell_healthy_idle_hour_https_budget: total={total} (graph={graph_https}, token={tok_calls}), imap_connects={}, idles={}",
        fake.connection_count(),
        fake.idle_count()
    );
    task.abort();
}

#[tokio::test]
async fn doorbell_wake_and_path_change_reconnect() {
    tokio::time::pause();
    let server = MockServer::start().await;
    let base = server.uri();
    mount_dual_resource_token_endpoint(&server, 3600, None).await;
    let delta_hits = Arc::new(AtomicUsize::new(0));
    {
        struct CountDelta(String, Arc<AtomicUsize>);
        impl Respond for CountDelta {
            fn respond(&self, _: &Request) -> ResponseTemplate {
                let n = self.1.fetch_add(1, Ordering::SeqCst) + 1;
                ResponseTemplate::new(200).set_body_json(json!({
                    "value": [],
                    "@odata.deltaLink": format!("{}/me/mailFolders/AQMkAInbox/messages/delta?$deltatoken=dt-{n}", self.0)
                }))
            }
        }
        Mock::given(method("GET"))
            .and(path("/me/mailFolders/AQMkAInbox/messages/delta"))
            .respond_with(CountDelta(base.clone(), delta_hits.clone()))
            .mount(&server)
            .await;
    }

    let fake = FakeImap::new();
    let (_dir, open_store) = temp_store_opener();
    let account = graph_account();
    seed_graph_folders(&open_store().unwrap(), &account, &base, false);
    let secrets: pm_crypto::keychain::Shared = Arc::new(Memory::new());
    secrets.set(&account.credential_service(), &account.email, b"rt-0", Scope::Device).unwrap();
    let ui = TestUiSink::new();
    let hub = ActivityHub::new(FixedPowerProbe::new(PowerSnapshot::default()), Arc::new(AtomicBool::new(true)), true);
    let ctrl = AccountControl::new();
    let _clock_guard = spawn_io_clock_guard(&ctrl);
    hub.register_loop(account.id.clone(), ctrl.clone());

    let acct_for_fac = account.clone();
    let base_for_fac = base.clone();
    let fake_for_db = fake.clone();
    let email_for_db = account.email.clone();
    let env = AccountLoopEnv {
        open_store,
        provider_factory: Arc::new(move || {
            Ok(AccountProvider::Graph(Arc::new(build_graph_provider(&acct_for_fac, &base_for_fac, secrets.clone(), test_http_client()))))
        }),
        doorbell_factory: Some(Arc::new(move |g| {
            pm_sync::graph::doorbell::Doorbell::new(email_for_db.clone(), g.tokens().clone())
                .with_stream_factory(fake_for_db.stream_factory())
        })),
        hub: hub.clone(),
        ui: ui.clone(),
        backfill_paused: Arc::new(AtomicBool::new(false)),
        backfill_resume: Arc::new(tokio::sync::Notify::new()),
        run_initial_pass: false,
        spawn_backfill: false,
        now_unix: Arc::new(|| 1_796_655_660),
        shared_graph_sem: None,
        shared_first_sync_sem: None,
        shared_backfill_sem: None,
        initial_stagger: Duration::ZERO,
        prefetch_sem: None,
    };

    let task = tokio::spawn(run_account_loop(account.clone(), SyncReason::Background, env, ctrl.clone()));
    let ((lseq, _), (dseq, _)) = ctrl.wait_all_parked().await;
    assert_eq!(fake.idle_count(), 1);
    assert_eq!(ui.push_states.lock().unwrap().get(&account.id), Some(&Some(pm_core::PushState::On)));
    assert_eq!(fake.connection_count(), 1);

    // Path change -> stop_push reconnects doorbell + kicks Graph inbox delta.
    assert!(hub.handle_path_event(PathEvent::PathChanged));
    let _ = ctrl.wait_parked_after(lseq).await;
    let _ = ctrl.wait_doorbell_parked_after(dseq).await;
    let ((lseq, _), (dseq, _)) = ctrl.wait_all_parked().await;
    assert_eq!(fake.connection_count(), 2, "PathChanged must reconnect doorbell");
    assert_eq!(fake.idle_count(), 2);
    assert!(delta_hits.load(Ordering::SeqCst) >= 1, "PathChanged must kick inbox delta");

    // Sleep 10 min, then wake -> reconnects doorbell <= 1 s virtual and runs wake delta.
    let handle = tokio::runtime::Handle::current();
    hub.power(rune::PowerEvent::WillSleep, &handle);
    let _ = ctrl.wait_parked_after(lseq).await;
    let _ = ctrl.wait_doorbell_parked_after(dseq).await;
    let _ = ctrl.wait_all_parked().await;
    assert!(fake.done_count() >= 2, "WillSleep must gracefully DONE/close doorbell");
    advance_doorbell_loop_for(&ctrl, Duration::from_secs(600)).await;
    assert_eq!(fake.connection_count(), 2, "no reconnects while asleep");

    let before_wake_deltas = delta_hits.load(Ordering::SeqCst);
    let ((lseq, _), (dseq, _)) = ctrl.wait_all_parked().await;
    hub.power(rune::PowerEvent::DidWake { user: true }, &handle);
    let _ = ctrl.wait_parked_after(lseq).await;
    let _ = ctrl.wait_doorbell_parked_after(dseq).await;
    let _ = ctrl.wait_all_parked().await;
    assert_eq!(fake.connection_count(), 3, "DidWake must reconnect doorbell");
    assert_eq!(fake.idle_count(), 3);
    assert!(delta_hits.load(Ordering::SeqCst) > before_wake_deltas, "DidWake must run inbox delta");

    task.abort();
}

#[tokio::test]
async fn shared_child_never_opens_doorbell_and_shares_parent_token_source() {
    tokio::time::pause();
    let server = MockServer::start().await;
    let base = server.uri();
    let token_hits = mount_dual_resource_token_endpoint(&server, 3600, None).await;

    let parent_deltas = Arc::new(AtomicUsize::new(0));
    let child_deltas = Arc::new(AtomicUsize::new(0));
    {
        struct CountingDelta(String, String, Arc<AtomicUsize>);
        impl Respond for CountingDelta {
            fn respond(&self, _: &Request) -> ResponseTemplate {
                let n = self.2.fetch_add(1, Ordering::SeqCst) + 1;
                ResponseTemplate::new(200).set_body_json(json!({
                    "value": [],
                    "@odata.deltaLink": format!("{}{}/mailFolders/AQMkAInbox/messages/delta?$deltatoken=dt-{n}", self.0, self.1)
                }))
            }
        }
        Mock::given(method("GET"))
            .and(path("/me/mailFolders/AQMkAInbox/messages/delta"))
            .respond_with(CountingDelta(base.clone(), "/me".into(), parent_deltas.clone()))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/users/support%40northwind.example/mailFolders/AQMkAInbox/messages/delta"))
            .respond_with(CountingDelta(base.clone(), "/users/support%40northwind.example".into(), child_deltas.clone()))
            .mount(&server)
            .await;
    }

    let (_dir, open_store) = temp_store_opener();
    let parent = Account {
        id: AccountId::new("sm-db-parent"),
        provider: ProviderKind::Graph,
        email: "alex@northwind.example".into(),
        display_name: Some("Alex".into()),
        color: 0,
        imap: None,
        aliases: vec![],
        parent: None,
        send_mode: pm_core::SendMode::Unknown,
    };
    let child = Account {
        id: AccountId::new("sm-db-child"),
        provider: ProviderKind::Graph,
        email: "support@northwind.example".into(),
        display_name: Some("Support".into()),
        color: 2,
        imap: None,
        aliases: vec![],
        parent: Some(parent.id.clone()),
        send_mode: pm_core::SendMode::SendAs,
    };
    {
        let store = open_store().unwrap();
        seed_graph_folders(&store, &parent, &base, false);
        store.upsert_account(&child).unwrap();
        let inbox = Mailbox {
            id: MailboxId::for_remote(&child.id, "AQMkAInbox"),
            account: child.id.clone(),
            remote_name: "AQMkAInbox".into(),
            name: "Inbox".into(),
            role: MailboxRole::Inbox,
            uid_validity: None,
            unread: 0,
            total: 0,
        };
        store.upsert_mailbox(&inbox).unwrap();
        let tok = format!("{base}/users/support%40northwind.example/mailFolders/AQMkAInbox/messages/delta?$deltatoken=dt-0");
        store.set_sync_token(&inbox.id, Some(&tok)).unwrap();
        store.set_backfill_done(&inbox.id, true).unwrap();
    }

    // Use SM's process-wide parent token cache keyed by parent id + token_url.
    let secrets: pm_crypto::keychain::Shared = Arc::new(Memory::new());
    secrets.set(&parent.credential_service(), &parent.email, b"rt-parent-0", Scope::Device).unwrap();
    pm_sync::invalidate_token_source(&parent.id);
    let token_url = format!("{base}/token");
    let parent_tokens =
        pm_sync::token_source_with_url_and_client(&parent, &secrets, &token_url, &pm_sync::graph::oauth::scopes(true), test_http_client())
            .unwrap();
    let same_tokens =
        pm_sync::token_source_with_url_and_client(&parent, &secrets, &token_url, &pm_sync::graph::oauth::scopes(true), test_http_client())
            .unwrap();
    assert!(Arc::ptr_eq(&parent_tokens, &same_tokens), "process-wide cache must return the same TokenSource per parent");

    let fake = FakeImap::new();
    let parent_doorbell_builds = Arc::new(AtomicUsize::new(0));
    let child_doorbell_builds = Arc::new(AtomicUsize::new(0));
    let hub = ActivityHub::new(FixedPowerProbe::new(PowerSnapshot::default()), Arc::new(AtomicBool::new(true)), true);
    let ui = TestUiSink::new();

    let parent_ctrl = AccountControl::new();
    let _p_guard = spawn_io_clock_guard(&parent_ctrl);
    let p_id = parent.id.clone();
    let p_email = parent.email.clone();
    let p_base = base.clone();
    let p_toks = parent_tokens.clone();
    let p_fake = fake.clone();
    let p_builds = parent_doorbell_builds.clone();
    let parent_env = AccountLoopEnv {
        open_store: open_store.clone(),
        provider_factory: Arc::new(move || {
            Ok(AccountProvider::Graph(Arc::new(
                GraphProvider::new(p_id.clone(), p_toks.clone(), test_http_client()).with_base(p_base.clone()),
            )))
        }),
        doorbell_factory: Some(Arc::new(move |g| {
            p_builds.fetch_add(1, Ordering::SeqCst);
            pm_sync::graph::doorbell::Doorbell::new(p_email.clone(), g.tokens().clone()).with_stream_factory(p_fake.stream_factory())
        })),
        hub: hub.clone(),
        ui: ui.clone(),
        backfill_paused: Arc::new(AtomicBool::new(false)),
        backfill_resume: Arc::new(tokio::sync::Notify::new()),
        run_initial_pass: true,
        spawn_backfill: false,
        now_unix: Arc::new(|| 1_796_655_660),
        shared_graph_sem: None,
        shared_first_sync_sem: None,
        shared_backfill_sem: None,
        initial_stagger: Duration::ZERO,
        prefetch_sem: None,
    };

    let child_ctrl = AccountControl::new();
    let _c_guard = spawn_io_clock_guard(&child_ctrl);
    let c_id = child.id.clone();
    let c_email = child.email.clone();
    let c_email_db = child.email.clone();
    let c_base = base.clone();
    let c_toks = parent_tokens.clone();
    let c_fake = fake.clone();
    let c_builds = child_doorbell_builds.clone();
    // Even if a doorbell_factory is present, run_account_loop must never open a doorbell for a shared child.
    let child_env = AccountLoopEnv {
        open_store,
        provider_factory: Arc::new(move || {
            let g = GraphProvider::new(c_id.clone(), c_toks.clone(), test_http_client()).with_base(c_base.clone()).for_mailbox(&c_email)?;
            Ok(AccountProvider::Graph(Arc::new(g)))
        }),
        doorbell_factory: Some(Arc::new(move |g| {
            c_builds.fetch_add(1, Ordering::SeqCst);
            pm_sync::graph::doorbell::Doorbell::new(c_email_db.clone(), g.tokens().clone()).with_stream_factory(c_fake.stream_factory())
        })),
        hub,
        ui: ui.clone(),
        backfill_paused: Arc::new(AtomicBool::new(false)),
        backfill_resume: Arc::new(tokio::sync::Notify::new()),
        run_initial_pass: true,
        spawn_backfill: false,
        now_unix: Arc::new(|| 1_796_655_660),
        shared_graph_sem: Some(Arc::new(tokio::sync::Semaphore::new(4))),
        shared_first_sync_sem: Some(Arc::new(tokio::sync::Semaphore::new(2))),
        shared_backfill_sem: Some(Arc::new(tokio::sync::Semaphore::new(1))),
        initial_stagger: Duration::ZERO,
        prefetch_sem: None,
    };

    let p_task = tokio::spawn(run_account_loop(parent.clone(), SyncReason::Background, parent_env, parent_ctrl.clone()));
    let c_task = tokio::spawn(run_account_loop(child.clone(), SyncReason::Background, child_env, child_ctrl.clone()));
    let _ = parent_ctrl.wait_all_parked().await;
    let _ = child_ctrl.wait_all_parked().await;

    assert_eq!(parent_doorbell_builds.load(Ordering::SeqCst), 1, "parent opens exactly one doorbell");
    assert_eq!(child_doorbell_builds.load(Ordering::SeqCst), 0, "shared child must never open its own doorbell");
    assert_eq!(fake.connection_count(), 1, "only one IMAP doorbell connection for the parent");
    assert_eq!(ui.push_states.lock().unwrap().get(&parent.id), Some(&Some(pm_core::PushState::On)));
    assert_eq!(ui.push_states.lock().unwrap().get(&child.id), None);
    // Single parent TokenSource minted 1 Graph token (shared by parent + child) + 1 IMAP token (parent doorbell).
    assert_eq!(token_hits.load(Ordering::SeqCst), 2, "parent + child Graph + parent IMAP must use 2 token calls total");
    assert_eq!(parent_deltas.load(Ordering::SeqCst), 1);
    assert_eq!(child_deltas.load(Ordering::SeqCst), 1);

    // Over 60 s in Key: shared child keeps I1's 10 s cadence (~6 deltas), while parent with
    // healthy doorbell stays on its 120 s safety delta (0 additional deltas).
    parent_deltas.store(0, Ordering::SeqCst);
    child_deltas.store(0, Ordering::SeqCst);
    advance_doorbell_loop_for(&child_ctrl, Duration::from_secs(60)).await;
    let _ = parent_ctrl.wait_all_parked().await;
    let child_60 = child_deltas.load(Ordering::SeqCst);
    assert!((5..=7).contains(&child_60), "shared child must stay on I1 10 s cadence, got {child_60}");
    assert_eq!(parent_deltas.load(Ordering::SeqCst), 0, "parent with healthy doorbell must stay on 120 s safety cadence");

    p_task.abort();
    c_task.abort();
    pm_sync::invalidate_token_source(&parent.id);
}

#[test]
fn instant_delivery_reconsent_and_admin_approval_flow() {
    let mut s = crate::state::AppState::new();
    crate::sample::settings(&mut s, crate::settings::Section::AccountDetail);
    let acct = s.accounts.iter().find(|a| a.id.as_str() == "set-4").cloned().unwrap();
    s.set_push_state(&acct.id, Some(pm_core::PushState::NeedsConsent));

    // Clicking "Turn on instant delivery" opens the existing reauth flow with login_hint + IMAP_SCOPE.
    s.open_reauth_microsoft_instant_delivery(&acct.id, Some(10.0));
    let flow = s.sys.reauth.as_ref().expect("reauth flow open");
    assert!(flow.oauth_consent);
    let url = flow.oauth_url.as_deref().expect("headless authorize URL");
    assert!(url.contains("IMAP.AccessAsUser.All"), "re-consent URL must include IMAP scope: {url}");
    assert!(url.contains("login_hint=support%40fernhill.example"), "re-consent URL must include login_hint: {url}");

    // Receiving "Need admin approval" records AdminApproval, shows admin-consent URL, and adds NO auth banner.
    let seq = flow.oauth_seq;
    let admin_url = pm_sync::graph::oauth::imap_admin_consent_url();
    assert!(s.reauth_admin_approval_for_seq(seq, &acct.id, admin_url.clone()));
    assert_eq!(s.push_state_for(&acct.id), Some(&pm_core::PushState::AdminApproval));
    assert!(s.sys.auth_expired.is_empty(), "admin approval must never create a nagging auth banner");
    let flow_after = s.sys.reauth.as_ref().unwrap();
    assert_eq!(flow_after.admin_consent_url.as_deref(), Some(admin_url.as_str()));
    assert!(flow_after.error.is_none());
}

// ───────────────────────────── Package W5 · background body prefetch tests ─────────────────────────────

#[tokio::test]
async fn prefetch_runs_in_i1_sync_pass_respects_low_power_and_asleep_and_reuses_provider() {
    tokio::time::pause();
    let server = MockServer::start().await;
    let base = server.uri();
    let now_unix: i64 = 1_796_500_000;
    let token_hits = Arc::new(AtomicUsize::new(0));
    mount_token_endpoint(&server, token_hits.clone()).await;

    let body_hits = Arc::new(AtomicUsize::new(0));
    struct BodyResponder(Arc<AtomicUsize>, Vec<u8>);
    impl Respond for BodyResponder {
        fn respond(&self, _: &Request) -> ResponseTemplate {
            self.0.fetch_add(1, Ordering::SeqCst);
            ResponseTemplate::new(200).set_body_bytes(self.1.clone())
        }
    }

    let raw_body = b"From: Mira Santos <mira@lakeside.example>\r\nTo: support@fernhill.example\r\nSubject: Prefetch check\r\n\r\nCached via I1 pass.\r\n".to_vec();
    Mock::given(method("GET"))
        .and(path("/me/messages/AAMkPf1/$value"))
        .respond_with(BodyResponder(body_hits.clone(), raw_body.clone()))
        .mount(&server)
        .await;

    // Pass 1 returns 1 unread message; subsequent passes return empty deltas.
    Mock::given(method("GET"))
        .and(path("/me/mailFolders/AQMkAInbox/messages/delta"))
        .and(query_param("$deltatoken", "dt-AQMkAInbox-0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "value": [{
                "id": "AAMkPf1",
                "conversationId": "conv-pf-1",
                "internetMessageId": "<pf1@lakeside.example>",
                "subject": "Prefetch check",
                "bodyPreview": "Cached via I1 pass.",
                "from": {"emailAddress": {"name": "Mira Santos", "address": "mira@lakeside.example"}},
                "toRecipients": [{"emailAddress": {"address": "support@fernhill.example"}}],
                "receivedDateTime": iso(now_unix - 30),
                "isRead": false,
                "flag": {"flagStatus": "notFlagged"},
                "hasAttachments": false,
                "isDraft": false
            }],
            "@odata.deltaLink": format!("{base}/me/mailFolders/AQMkAInbox/messages/delta?$deltatoken=dt-1")
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/me/mailFolders/AQMkAInbox/messages/delta"))
        .and(query_param("$deltatoken", "dt-1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "value": [],
            "@odata.deltaLink": format!("{base}/me/mailFolders/AQMkAInbox/messages/delta?$deltatoken=dt-1")
        })))
        .mount(&server)
        .await;

    let (_dir, open_store) = temp_store_opener();
    let account = graph_account();
    seed_graph_folders(&open_store().unwrap(), &account, &base, false);

    let secrets: pm_crypto::keychain::Shared = Arc::new(Memory::new());
    secrets.set(&account.credential_service(), &account.email, b"rt-pf", Scope::Device).unwrap();

    // Start in LowPower mode: sync pass stores headers, but prefetch MUST NOT run.
    let hub = ActivityHub::new(
        FixedPowerProbe::new(PowerSnapshot { on_battery: true, low_power: true, thermal_serious: false }),
        Arc::new(AtomicBool::new(true)),
        true,
    );
    assert_eq!(hub.current(), Activity::LowPower);

    let factory_calls = Arc::new(AtomicUsize::new(0));
    let factory_calls_c = factory_calls.clone();
    let acct_fac = account.clone();
    let base_fac = base.clone();
    let ctrl = AccountControl::new();
    let env = AccountLoopEnv {
        open_store: open_store.clone(),
        provider_factory: Arc::new(move || {
            factory_calls_c.fetch_add(1, Ordering::SeqCst);
            Ok(AccountProvider::Generic(Arc::new(build_graph_provider(&acct_fac, &base_fac, secrets.clone(), test_http_client()))))
        }),
        doorbell_factory: None,
        hub: hub.clone(),
        ui: TestUiSink::new(),
        backfill_paused: Arc::new(AtomicBool::new(false)),
        backfill_resume: Arc::new(tokio::sync::Notify::new()),
        run_initial_pass: true,
        spawn_backfill: false,
        now_unix: Arc::new(move || now_unix),
        shared_graph_sem: None,
        shared_first_sync_sem: None,
        shared_backfill_sem: None,
        initial_stagger: Duration::ZERO,
        prefetch_sem: Some(Arc::new(tokio::sync::Semaphore::new(1))),
    };

    let task = tokio::spawn(run_account_loop(account.clone(), SyncReason::Background, env, ctrl.clone()));
    let (seq, _) = ctrl.wait_parked().await;
    assert_eq!(factory_calls.load(Ordering::SeqCst), 1, "provider built once");
    assert_eq!(body_hits.load(Ordering::SeqCst), 0, "no prefetch in Low Power Mode");
    let msg_id = open_store().unwrap().list(&pm_store::ListFilter::AllInboxes, 10).unwrap()[0].meta.id.clone();
    assert!(open_store().unwrap().body(&msg_id).unwrap().is_none(), "body must not be cached while in Low Power Mode");

    // While Asleep: kicking a pass still must not prefetch.
    set_activity_and_settle(&hub, &ctrl, Activity::Asleep).await;
    assert_eq!(body_hits.load(Ordering::SeqCst), 0, "no prefetch while Asleep");

    // Returning to Key and running the next pass (even with an empty delta) runs prefetch using
    // the pass's existing long-lived provider.
    set_activity_and_settle(&hub, &ctrl, Activity::Key).await;
    let (seq_key, _) = ctrl.wait_parked().await;
    ctrl.request(PassKind::InboxOnly, SyncReason::Background, false);
    let (seq_after_pf, _) = ctrl.wait_parked_after(seq_key.max(seq)).await;

    assert_eq!(factory_calls.load(Ordering::SeqCst), 1, "prefetch must reuse the pass's long-lived provider");
    assert_eq!(token_hits.load(Ordering::SeqCst), 1, "prefetch must reuse cached access token");
    assert_eq!(body_hits.load(Ordering::SeqCst), 1, "prefetch must fetch uncached unread body once in Key activity");
    let cached = open_store().unwrap().body(&msg_id).unwrap().expect("body cached after Key pass");
    assert_eq!(cached, raw_body);

    // Another empty pass makes zero additional prefetch calls.
    ctrl.request(PassKind::InboxOnly, SyncReason::Background, false);
    let _ = ctrl.wait_parked_after(seq_after_pf).await;
    assert_eq!(body_hits.load(Ordering::SeqCst), 1, "subsequent empty pass must not re-prefetch");

    task.abort();
}

#[tokio::test]
async fn shared_mailbox_prefetches_through_users_path_and_parent_token() {
    use wiremock::matchers::path_regex;

    tokio::time::pause();
    let server = MockServer::start().await;
    let base = server.uri();
    let now_unix: i64 = 1_796_500_000;
    let token_hits = Arc::new(AtomicUsize::new(0));
    mount_token_endpoint(&server, token_hits.clone()).await;

    // Shared mailbox prefetch must NEVER touch /me.
    Mock::given(path_regex("^/me(/.*)?$"))
        .respond_with(ResponseTemplate::new(500).set_body_string("shared mailbox hit /me"))
        .expect(0)
        .mount(&server)
        .await;

    let prefix = "/users/support%40northwind.example";
    let raw_body = b"From: Mira Santos <mira@lakeside.example>\r\nTo: support@northwind.example\r\nSubject: Shared ticket\r\n\r\nShared offline body.\r\n".to_vec();
    let body_hits = Arc::new(AtomicUsize::new(0));
    struct SharedBodyResponder(Arc<AtomicUsize>, Vec<u8>);
    impl Respond for SharedBodyResponder {
        fn respond(&self, _: &Request) -> ResponseTemplate {
            self.0.fetch_add(1, Ordering::SeqCst);
            ResponseTemplate::new(200).set_body_bytes(self.1.clone())
        }
    }

    Mock::given(method("GET"))
        .and(path(format!("{prefix}/mailFolders/AQMkAInbox/messages/delta")))
        .and(query_param("$deltatoken", "dt-0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "value": [{
                "id": "SHm-pf-1",
                "conversationId": "conv-sh-pf",
                "internetMessageId": "<sh-pf-1@lakeside.example>",
                "subject": "Shared ticket",
                "bodyPreview": "Shared offline body.",
                "from": {"emailAddress": {"name": "Mira Santos", "address": "mira@lakeside.example"}},
                "toRecipients": [{"emailAddress": {"name": "Support", "address": "support@northwind.example"}}],
                "ccRecipients": [],
                "receivedDateTime": iso(now_unix - 10),
                "isRead": false,
                "flag": {"flagStatus": "notFlagged"},
                "hasAttachments": false,
                "isDraft": false
            }],
            "@odata.deltaLink": format!("{base}{prefix}/mailFolders/AQMkAInbox/messages/delta?$deltatoken=dt-1")
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("{prefix}/mailFolders/AQMkAInbox/messages/delta")))
        .and(query_param("$deltatoken", "dt-1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "value": [],
            "@odata.deltaLink": format!("{base}{prefix}/mailFolders/AQMkAInbox/messages/delta?$deltatoken=dt-1")
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("{prefix}/messages/SHm-pf-1/$value")))
        .respond_with(SharedBodyResponder(body_hits.clone(), raw_body.clone()))
        .mount(&server)
        .await;

    let (_dir, open_store) = temp_store_opener();
    let parent = Account {
        id: AccountId::new("sh-parent-pf"),
        provider: ProviderKind::Graph,
        email: "alex@northwind.example".into(),
        display_name: Some("Alex".into()),
        color: 0,
        imap: None,
        aliases: vec![],
        parent: None,
        send_mode: pm_core::SendMode::Unknown,
    };
    let child = Account {
        id: AccountId::new("sh-child-pf"),
        provider: ProviderKind::Graph,
        email: "support@northwind.example".into(),
        display_name: Some("Support".into()),
        color: 2,
        imap: None,
        aliases: vec![],
        parent: Some(parent.id.clone()),
        send_mode: pm_core::SendMode::SendAs,
    };
    {
        let store = open_store().unwrap();
        store.upsert_account(&parent).unwrap();
        store.upsert_account(&child).unwrap();
        let inbox = Mailbox {
            id: MailboxId::for_remote(&child.id, "AQMkAInbox"),
            account: child.id.clone(),
            remote_name: "AQMkAInbox".into(),
            name: "Inbox".into(),
            role: MailboxRole::Inbox,
            uid_validity: None,
            unread: 0,
            total: 1,
        };
        store.upsert_mailbox(&inbox).unwrap();
        let tok = format!("{base}{prefix}/mailFolders/AQMkAInbox/messages/delta?$deltatoken=dt-0");
        store.set_sync_token(&inbox.id, Some(&tok)).unwrap();
        store.set_backfill_done(&inbox.id, true).unwrap();
    }

    let secrets: pm_crypto::keychain::Shared = Arc::new(Memory::new());
    secrets.set(&parent.credential_service(), &parent.email, b"rt-parent", Scope::Device).unwrap();
    let shared_tokens = Arc::new(TokenSource::new(
        test_http_client(),
        format!("{base}/token"),
        secrets,
        parent.credential_service(),
        parent.email.clone(),
        pm_sync::graph::oauth::scopes(true),
    ));

    let factory_calls = Arc::new(AtomicUsize::new(0));
    let factory_calls_c = factory_calls.clone();
    let hub = ActivityHub::new(FixedPowerProbe::new(PowerSnapshot::default()), Arc::new(AtomicBool::new(true)), true);
    let ctrl = AccountControl::new();
    let child_fac = child.clone();
    let base_fac = base.clone();
    let env = AccountLoopEnv {
        open_store: open_store.clone(),
        provider_factory: Arc::new(move || {
            factory_calls_c.fetch_add(1, Ordering::SeqCst);
            let p = GraphProvider::new(child_fac.id.clone(), shared_tokens.clone(), test_http_client())
                .with_base(base_fac.clone())
                .for_mailbox(&child_fac.email)?;
            Ok(AccountProvider::Generic(Arc::new(p)))
        }),
        doorbell_factory: None,
        hub,
        ui: TestUiSink::new(),
        backfill_paused: Arc::new(AtomicBool::new(false)),
        backfill_resume: Arc::new(tokio::sync::Notify::new()),
        run_initial_pass: true,
        spawn_backfill: false,
        now_unix: Arc::new(move || now_unix),
        shared_graph_sem: Some(Arc::new(tokio::sync::Semaphore::new(4))),
        shared_first_sync_sem: Some(Arc::new(tokio::sync::Semaphore::new(2))),
        shared_backfill_sem: Some(Arc::new(tokio::sync::Semaphore::new(1))),
        initial_stagger: Duration::ZERO,
        prefetch_sem: Some(Arc::new(tokio::sync::Semaphore::new(1))),
    };

    let task = tokio::spawn(run_account_loop(child.clone(), SyncReason::Background, env, ctrl.clone()));
    let (seq, _) = ctrl.wait_parked().await;

    assert_eq!(factory_calls.load(Ordering::SeqCst), 1, "shared provider built once");
    assert_eq!(token_hits.load(Ordering::SeqCst), 1, "parent token reused for delta and prefetch");
    assert_eq!(body_hits.load(Ordering::SeqCst), 1, "shared mailbox body prefetched via /users/...");
    let list = open_store().unwrap().list(&pm_store::ListFilter::AllInboxes, 10).unwrap();
    assert_eq!(list.len(), 1);
    assert!(!list[0].meta.flags.seen, "prefetch must never mark shared mailbox message seen");
    assert_eq!(open_store().unwrap().body(&list[0].meta.id).unwrap(), Some(raw_body));

    // Next empty pass makes zero additional prefetch calls.
    ctrl.request(PassKind::InboxOnly, SyncReason::Background, false);
    let _ = ctrl.wait_parked_after(seq).await;
    assert_eq!(body_hits.load(Ordering::SeqCst), 1);

    task.abort();
}

#[tokio::test]
async fn imap_sync_pass_prefetches_over_64kb_body_with_peek_without_marking_seen() {
    tokio::time::pause();
    let fake = FakeImap::new();
    let pad_80k = "x".repeat(80 * 1024);
    let raw = format!(
        "From: Mira Santos <mira@lakeside.example>\r\nTo: alex@northwind.example\r\nSubject: Large 80KB digest\r\n\
         Date: Fri, 04 Dec 2026 09:00:00 -0500\r\nMessage-ID: <imap-pf-80k@lakeside.example>\r\n\
         Content-Type: text/html; charset=utf-8\r\n\r\n<p>IMAP-PF-BODY-OK</p><!-- {pad_80k} -->\r\n"
    )
    .into_bytes();
    fake.insert_message("INBOX", 42, raw.clone());

    let (_dir, open_store) = temp_store_opener();
    let account = imap_account();
    {
        let store = open_store().unwrap();
        store.upsert_account(&account).unwrap();
    }

    let provider = fake.provider(account.id.clone(), &account.email);
    let hub = ActivityHub::new(FixedPowerProbe::new(PowerSnapshot::default()), Arc::new(AtomicBool::new(true)), true);
    let env = AccountLoopEnv {
        open_store: open_store.clone(),
        provider_factory: Arc::new(|| Err(pm_sync::Error::Other("unused".into()))),
        doorbell_factory: None,
        hub,
        ui: TestUiSink::new(),
        backfill_paused: Arc::new(AtomicBool::new(false)),
        backfill_resume: Arc::new(tokio::sync::Notify::new()),
        run_initial_pass: false,
        spawn_backfill: false,
        now_unix: Arc::new(|| 1_796_500_000),
        shared_graph_sem: None,
        shared_first_sync_sem: None,
        shared_backfill_sem: None,
        initial_stagger: Duration::ZERO,
        prefetch_sem: Some(Arc::new(tokio::sync::Semaphore::new(1))),
    };
    let gate = tokio::sync::Mutex::new(());
    let mut state = AccountLoopState::default();

    run_sync_pass(&account, &provider, PassKind::WithFolderList, SyncReason::Initial, &mut state, &env, &gate).await.unwrap();

    let store = open_store().unwrap();
    let list = store.list(&pm_store::ListFilter::AllInboxes, 10).unwrap();
    assert_eq!(list.len(), 1);
    assert!(!list[0].meta.flags.seen, "IMAP prefetch must not mark message seen");
    let cached = store.body(&list[0].meta.id).unwrap().expect("80 KB IMAP body must be prefetched");
    assert!(String::from_utf8_lossy(&cached).contains("IMAP-PF-BODY-OK"));
    assert_eq!(cached.len(), raw.len());
}

#[tokio::test]
async fn doorbell_ring_inbox_pass_prefetches_unread_body() {
    tokio::time::pause();
    let server = MockServer::start().await;
    let base = server.uri();
    mount_dual_resource_token_endpoint(&server, 3600, None).await;

    let delta_hits = Arc::new(AtomicUsize::new(0));
    {
        struct RingPrefetchDelta(String, Arc<AtomicUsize>);
        impl Respond for RingPrefetchDelta {
            fn respond(&self, _: &Request) -> ResponseTemplate {
                let n = self.1.fetch_add(1, Ordering::SeqCst) + 1;
                if n == 1 {
                    ResponseTemplate::new(200).set_body_json(json!({
                        "value": [{
                            "id": "msg-ring-pf-1",
                            "conversationId": "conv-ring-pf-1",
                            "internetMessageId": "<ring-pf-1@northwind.example>",
                            "subject": "Doorbell prefetch arrival",
                            "bodyPreview": "Prefetched right after ring",
                            "from": { "emailAddress": { "name": "Mira Santos", "address": "mira@lakeside.example" } },
                            "toRecipients": [{ "emailAddress": { "address": "support@fernhill.example" } }],
                            "receivedDateTime": "2026-12-07T15:00:00Z",
                            "isRead": false,
                            "flag": { "flagStatus": "notFlagged" },
                            "hasAttachments": false,
                            "isDraft": false
                        }],
                        "@odata.deltaLink": format!("{}/me/mailFolders/AQMkAInbox/messages/delta?$deltatoken=dt-{n}", self.0)
                    }))
                } else {
                    ResponseTemplate::new(200).set_body_json(json!({
                        "value": [],
                        "@odata.deltaLink": format!("{}/me/mailFolders/AQMkAInbox/messages/delta?$deltatoken=dt-{n}", self.0)
                    }))
                }
            }
        }
        Mock::given(method("GET"))
            .and(path("/me/mailFolders/AQMkAInbox/messages/delta"))
            .respond_with(RingPrefetchDelta(base.clone(), delta_hits.clone()))
            .mount(&server)
            .await;
    }

    let raw_body = b"From: Mira Santos <mira@lakeside.example>\r\nTo: support@fernhill.example\r\nSubject: Doorbell prefetch arrival\r\n\r\nBody cached on doorbell ring.\r\n".to_vec();
    let body_hits = Arc::new(AtomicUsize::new(0));
    {
        struct RingBodyResponder(Arc<AtomicUsize>, Vec<u8>);
        impl Respond for RingBodyResponder {
            fn respond(&self, _: &Request) -> ResponseTemplate {
                self.0.fetch_add(1, Ordering::SeqCst);
                ResponseTemplate::new(200).set_body_bytes(self.1.clone())
            }
        }
        Mock::given(method("GET"))
            .and(path("/me/messages/msg-ring-pf-1/$value"))
            .respond_with(RingBodyResponder(body_hits.clone(), raw_body.clone()))
            .mount(&server)
            .await;
    }

    let fake = FakeImap::new();
    let (_dir, open_store) = temp_store_opener();
    let account = graph_account();
    seed_graph_folders(&open_store().unwrap(), &account, &base, true);

    let secrets: pm_crypto::keychain::Shared = Arc::new(Memory::new());
    secrets.set(&account.credential_service(), &account.email, b"rt-0", Scope::Device).unwrap();
    let ui = TestUiSink::new();
    let hub = ActivityHub::new(FixedPowerProbe::new(PowerSnapshot::default()), Arc::new(AtomicBool::new(true)), true);
    let ctrl = AccountControl::new();
    let _clock_guard = spawn_io_clock_guard(&ctrl);
    let acct_for_fac = account.clone();
    let base_for_fac = base.clone();
    let fake_for_db = fake.clone();
    let email_for_db = account.email.clone();

    let env = AccountLoopEnv {
        open_store: open_store.clone(),
        provider_factory: Arc::new(move || {
            Ok(AccountProvider::Graph(Arc::new(build_graph_provider(&acct_for_fac, &base_for_fac, secrets.clone(), test_http_client()))))
        }),
        doorbell_factory: Some(Arc::new(move |g| {
            pm_sync::graph::doorbell::Doorbell::new(email_for_db.clone(), g.tokens().clone())
                .with_stream_factory(fake_for_db.stream_factory())
        })),
        hub,
        ui: ui.clone(),
        backfill_paused: Arc::new(AtomicBool::new(false)),
        backfill_resume: Arc::new(tokio::sync::Notify::new()),
        run_initial_pass: false,
        spawn_backfill: false,
        now_unix: Arc::new(|| 1_796_655_660),
        shared_graph_sem: None,
        shared_first_sync_sem: None,
        shared_backfill_sem: None,
        initial_stagger: Duration::ZERO,
        prefetch_sem: Some(Arc::new(tokio::sync::Semaphore::new(1))),
    };

    let task = tokio::spawn(run_account_loop(account.clone(), SyncReason::Background, env, ctrl.clone()));
    let ((lseq, _), _) = ctrl.wait_all_parked().await;
    assert_eq!(fake.idle_count(), 1);
    assert_eq!(delta_hits.load(Ordering::SeqCst), 0);
    assert_eq!(body_hits.load(Ordering::SeqCst), 0);

    // Doorbell ring triggers InboxOnly delta pass, which must prefetch the arrived unread body.
    fake.inject_exists(1);
    let _ = ctrl.wait_parked_after(lseq).await;
    let ((lseq2, _), _) = ctrl.wait_all_parked().await;
    assert_eq!(delta_hits.load(Ordering::SeqCst), 1, "doorbell ring must trigger one Graph inbox delta");
    assert_eq!(body_hits.load(Ordering::SeqCst), 1, "doorbell InboxOnly pass must prefetch unread body");

    let store = open_store().unwrap();
    let list = store.list(&pm_store::ListFilter::AllInboxes, 10).unwrap();
    assert_eq!(list.len(), 1);
    assert!(!list[0].meta.flags.seen, "doorbell prefetch must not mark message seen");
    let msg_id = list[0].meta.id.clone();
    assert_eq!(store.body(&msg_id).unwrap(), Some(raw_body));
    assert_eq!(ui.prefetch_saved_ids.lock().unwrap().as_slice(), std::slice::from_ref(&msg_id));

    // Subsequent empty InboxOnly pass must not re-prefetch.
    ctrl.request(PassKind::InboxOnly, SyncReason::Background, false);
    let _ = ctrl.wait_parked_after(lseq2).await;
    let _ = ctrl.wait_all_parked().await;
    assert_eq!(body_hits.load(Ordering::SeqCst), 1, "subsequent empty pass must not re-prefetch");

    task.abort();
}

// ───────────────────────────── SYNCLABEL: quiet success + persisted last sync ─────────────────────────────

#[tokio::test]
async fn synclabel_unchanged_background_passes_record_quiet_success_and_throttle_kv_persist() {
    tokio::time::pause();
    let server = MockServer::start().await;
    let base = server.uri();
    mount_token_endpoint(&server, Arc::new(AtomicUsize::new(0))).await;

    let delta_hits = Arc::new(AtomicUsize::new(0));
    {
        struct EmptyDelta(String, Arc<AtomicUsize>);
        impl Respond for EmptyDelta {
            fn respond(&self, _: &Request) -> ResponseTemplate {
                let n = self.1.fetch_add(1, Ordering::SeqCst) + 1;
                ResponseTemplate::new(200).set_body_json(json!({
                    "value": [],
                    "@odata.deltaLink": format!("{}/me/mailFolders/AQMkAInbox/messages/delta?$deltatoken=dt-{n}", self.0)
                }))
            }
        }
        Mock::given(method("GET"))
            .and(path("/me/mailFolders/AQMkAInbox/messages/delta"))
            .respond_with(EmptyDelta(base.clone(), delta_hits.clone()))
            .mount(&server)
            .await;
    }

    let (_dir, open_store) = temp_store_opener();
    let account = graph_account();
    seed_graph_folders(&open_store().unwrap(), &account, &base, false);

    let secrets: pm_crypto::keychain::Shared = Arc::new(Memory::new());
    secrets.set(&account.credential_service(), &account.email, b"rt-0", Scope::Device).unwrap();
    let ui = TestUiSink::new();
    let hub = ActivityHub::new(FixedPowerProbe::new(PowerSnapshot::default()), Arc::new(AtomicBool::new(true)), true);
    let ctrl = AccountControl::new();
    let t0 = tokio::time::Instant::now();
    let start_unix: i64 = 1_796_500_000;
    let acct_for_fac = account.clone();
    let base_for_fac = base.clone();
    let env = AccountLoopEnv {
        open_store: open_store.clone(),
        provider_factory: Arc::new(move || {
            Ok(AccountProvider::Generic(Arc::new(build_graph_provider(&acct_for_fac, &base_for_fac, secrets.clone(), test_http_client()))))
        }),
        doorbell_factory: None,
        hub,
        ui: ui.clone(),
        backfill_paused: Arc::new(AtomicBool::new(false)),
        backfill_resume: Arc::new(tokio::sync::Notify::new()),
        run_initial_pass: true,
        spawn_backfill: false,
        now_unix: Arc::new(move || start_unix + tokio::time::Instant::now().duration_since(t0).as_secs() as i64),
        shared_graph_sem: None,
        shared_first_sync_sem: None,
        shared_backfill_sem: None,
        initial_stagger: Duration::ZERO,
        prefetch_sem: None,
    };

    // Already-synced launch starts with SyncReason::Background.
    let task = tokio::spawn(run_account_loop(account.clone(), SyncReason::Background, env, ctrl.clone()));
    let _ = ctrl.wait_parked().await;

    assert_eq!(delta_hits.load(Ordering::SeqCst), 1);
    assert_eq!(ui.update_count(), 0, "unchanged Background pass must not emit start_sync/finish_sync");
    assert_eq!(ui.quiet_success_count(), 1);
    assert_eq!(ui.quiet_update_count(), 1, "first pass transitions not synced yet -> synced just now");
    assert_eq!(
        crate::worker::read_persisted_last_sync(&open_store().unwrap()),
        Some(start_unix),
        "first successful pass must persist LAST_SYNC_AT to kv"
    );

    // 45 s of subsequent unchanged 10 s polls inside the same minute: 0 extra UI updates and 0 kv rewrites.
    advance_loop_for(&ctrl, Duration::from_secs(45)).await;
    assert!(ui.quiet_success_count() >= 4, "expected multiple background polls in 45 s, got {}", ui.quiet_success_count());
    assert_eq!(ui.update_count(), 0);
    assert_eq!(ui.quiet_update_count(), 1, "polls within the same minute must emit 0 extra handle.update calls");
    assert_eq!(
        crate::worker::read_persisted_last_sync(&open_store().unwrap()),
        Some(start_unix),
        "kv must not be rewritten more than once per minute"
    );

    // Advancing another 30 s (75 s total, past 60 s + 10% jitter) crosses the minute bucket once.
    advance_loop_for(&ctrl, Duration::from_secs(30)).await;
    assert_eq!(ui.update_count(), 0);
    assert_eq!(ui.quiet_update_count(), 2, "crossing 60 s minute boundary refreshes label once");
    let persisted_after = crate::worker::read_persisted_last_sync(&open_store().unwrap()).unwrap();
    assert!(persisted_after >= start_unix + 60, "expected persisted timestamp >= {}, got {persisted_after}", start_unix + 60);

    task.abort();
}

#[tokio::test]
async fn synclabel_unchanged_background_pass_after_error_and_offline_emits_quiet_update() {
    tokio::time::pause();
    let server = MockServer::start().await;
    let base = server.uri();
    mount_token_endpoint(&server, Arc::new(AtomicUsize::new(0))).await;

    let delta_hits = Arc::new(AtomicUsize::new(0));
    {
        struct FailOnceThenEmpty(String, Arc<AtomicUsize>);
        impl Respond for FailOnceThenEmpty {
            fn respond(&self, _: &Request) -> ResponseTemplate {
                let n = self.1.fetch_add(1, Ordering::SeqCst) + 1;
                if n == 1 {
                    return ResponseTemplate::new(500).set_body_string("internal server error");
                }
                ResponseTemplate::new(200).set_body_json(json!({
                    "value": [],
                    "@odata.deltaLink": format!("{}/me/mailFolders/AQMkAInbox/messages/delta?$deltatoken=dt-{n}", self.0)
                }))
            }
        }
        Mock::given(method("GET"))
            .and(path("/me/mailFolders/AQMkAInbox/messages/delta"))
            .respond_with(FailOnceThenEmpty(base.clone(), delta_hits.clone()))
            .mount(&server)
            .await;
    }

    let (_dir, open_store) = temp_store_opener();
    let account = graph_account();
    seed_graph_folders(&open_store().unwrap(), &account, &base, false);

    let secrets: pm_crypto::keychain::Shared = Arc::new(Memory::new());
    secrets.set(&account.credential_service(), &account.email, b"rt-0", Scope::Device).unwrap();
    let t0 = tokio::time::Instant::now();
    let start_unix: i64 = 1_796_500_000;
    let ui = TestUiSink::new();
    // Seed last_sync at start_unix so the minute bucket is already JustNow; ONLY error clearing
    // or offline healing can trigger a quiet UI update inside the first 60 s.
    ui.seed_last_sync(Some(start_unix));
    let hub = ActivityHub::new(FixedPowerProbe::new(PowerSnapshot::default()), Arc::new(AtomicBool::new(true)), true);
    let ctrl = AccountControl::new();
    let acct_for_fac = account.clone();
    let base_for_fac = base.clone();
    let env = AccountLoopEnv {
        open_store,
        provider_factory: Arc::new(move || {
            Ok(AccountProvider::Generic(Arc::new(build_graph_provider(&acct_for_fac, &base_for_fac, secrets.clone(), test_http_client()))))
        }),
        doorbell_factory: None,
        hub,
        ui: ui.clone(),
        backfill_paused: Arc::new(AtomicBool::new(false)),
        backfill_resume: Arc::new(tokio::sync::Notify::new()),
        run_initial_pass: false,
        spawn_backfill: false,
        now_unix: Arc::new(move || start_unix + tokio::time::Instant::now().duration_since(t0).as_secs() as i64),
        shared_graph_sem: None,
        shared_first_sync_sem: None,
        shared_backfill_sem: None,
        initial_stagger: Duration::ZERO,
        prefetch_sem: None,
    };

    let task = tokio::spawn(run_account_loop(account, SyncReason::Background, env, ctrl.clone()));
    let (seq0, _) = ctrl.wait_parked().await;
    ctrl.request(PassKind::InboxOnly, SyncReason::Background, false);
    let _ = ctrl.wait_parked_after(seq0).await;
    assert_eq!(delta_hits.load(Ordering::SeqCst), 1);
    assert_eq!(ui.errors.lock().unwrap().len(), 1, "first pass recorded 500 error");
    assert_eq!(ui.update_count(), 1, "only the error update fired");
    assert_eq!(ui.quiet_update_count(), 0);

    // 5 s backoff retry succeeds with an empty delta still inside the same minute bucket.
    advance_loop_for(&ctrl, Duration::from_secs(6)).await;
    assert_eq!(delta_hits.load(Ordering::SeqCst), 2);
    assert_eq!(ui.update_count(), 1, "unchanged recovery pass must use quiet path, not finish_sync");
    assert_eq!(ui.quiet_success_count(), 1);
    assert_eq!(ui.quiet_update_count(), 1, "unchanged pass after an error must dispatch quiet update to clear error");

    // Next unchanged poll 12 s later (still same minute, no error): 0 extra UI updates.
    advance_loop_for(&ctrl, Duration::from_secs(12)).await;
    assert!(ui.quiet_success_count() >= 2);
    assert_eq!(ui.quiet_update_count(), 1, "subsequent clean poll stays quiet");

    // Simulate stale offline state inside the same minute -> next unchanged pass heals offline.
    ui.set_offline(true);
    advance_loop_for(&ctrl, Duration::from_secs(12)).await;
    assert_eq!(ui.quiet_update_count(), 2, "unchanged pass while offline must dispatch quiet update to heal reachability");
    assert!(!ui.offline.load(Ordering::Acquire));

    task.abort();
}

#[tokio::test]
async fn synclabel_shared_child_and_doorbell_ring_record_quiet_success() {
    tokio::time::pause();
    let server = MockServer::start().await;
    let base = server.uri();
    mount_dual_resource_token_endpoint(&server, 3600, None).await;

    let parent_deltas = Arc::new(AtomicUsize::new(0));
    let child_deltas = Arc::new(AtomicUsize::new(0));
    {
        struct EmptyDelta(String, String, Arc<AtomicUsize>);
        impl Respond for EmptyDelta {
            fn respond(&self, _: &Request) -> ResponseTemplate {
                let n = self.2.fetch_add(1, Ordering::SeqCst) + 1;
                ResponseTemplate::new(200).set_body_json(json!({
                    "value": [],
                    "@odata.deltaLink": format!("{}{}?$deltatoken=dt-{n}", self.0, self.1)
                }))
            }
        }
        Mock::given(method("GET"))
            .and(path("/me/mailFolders/AQMkAInbox/messages/delta"))
            .respond_with(EmptyDelta(base.clone(), "/me/mailFolders/AQMkAInbox/messages/delta".into(), parent_deltas.clone()))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/users/support%40northwind.example/mailFolders/AQMkAInbox/messages/delta"))
            .respond_with(EmptyDelta(
                base.clone(),
                "/users/support%40northwind.example/mailFolders/AQMkAInbox/messages/delta".into(),
                child_deltas.clone(),
            ))
            .mount(&server)
            .await;
    }

    let (_dir, open_store) = temp_store_opener();
    let parent = Account {
        id: AccountId::new("g-synclabel-parent"),
        provider: ProviderKind::Graph,
        email: "alex@northwind.example".into(),
        display_name: Some("Alex Rivera".into()),
        color: 0,
        imap: None,
        aliases: vec![],
        parent: None,
        send_mode: pm_core::SendMode::Unknown,
    };
    let child = Account {
        id: AccountId::new("g-synclabel-child"),
        provider: ProviderKind::Graph,
        email: "support@northwind.example".into(),
        display_name: Some("Support".into()),
        color: 1,
        imap: None,
        aliases: vec![],
        parent: Some(parent.id.clone()),
        send_mode: pm_core::SendMode::SendAs,
    };
    seed_graph_folders(&open_store().unwrap(), &parent, &base, false);
    {
        let store = open_store().unwrap();
        store.upsert_account(&child).unwrap();
        let inbox = Mailbox {
            id: MailboxId::for_remote(&child.id, "AQMkAInbox"),
            account: child.id.clone(),
            name: "Inbox".into(),
            remote_name: "AQMkAInbox".into(),
            role: MailboxRole::Inbox,
            uid_validity: None,
            unread: 0,
            total: 0,
        };
        store.upsert_mailbox(&inbox).unwrap();
        let tok = format!("{base}/users/support%40northwind.example/mailFolders/AQMkAInbox/messages/delta?$deltatoken=dt-0");
        store.set_sync_token(&inbox.id, Some(&tok)).unwrap();
        store.set_backfill_done(&inbox.id, true).unwrap();
    }

    let secrets: pm_crypto::keychain::Shared = Arc::new(Memory::new());
    secrets.set(&parent.credential_service(), &parent.email, b"rt-0", Scope::Device).unwrap();
    pm_sync::invalidate_token_source(&parent.id);
    let token_url = format!("{base}/token");
    let parent_tokens =
        pm_sync::token_source_with_url_and_client(&parent, &secrets, &token_url, &pm_sync::graph::oauth::scopes(true), test_http_client())
            .unwrap();

    let t0 = tokio::time::Instant::now();
    let start_unix: i64 = 1_796_655_660;
    let clock = Arc::new(move || start_unix + tokio::time::Instant::now().duration_since(t0).as_secs() as i64);

    // Part 1: Shared child unchanged Background pass records quiet success and persists LAST_SYNC_AT.
    let child_ui = TestUiSink::new();
    let child_hub = ActivityHub::new(FixedPowerProbe::new(PowerSnapshot::default()), Arc::new(AtomicBool::new(true)), true);
    let child_ctrl = AccountControl::new();
    let c_id = child.id.clone();
    let c_email = child.email.clone();
    let c_base = base.clone();
    let c_toks = parent_tokens.clone();
    let child_env = AccountLoopEnv {
        open_store: open_store.clone(),
        provider_factory: Arc::new(move || {
            let g = GraphProvider::new(c_id.clone(), c_toks.clone(), test_http_client()).with_base(c_base.clone()).for_mailbox(&c_email)?;
            Ok(AccountProvider::Graph(Arc::new(g)))
        }),
        doorbell_factory: None,
        hub: child_hub,
        ui: child_ui.clone(),
        backfill_paused: Arc::new(AtomicBool::new(false)),
        backfill_resume: Arc::new(tokio::sync::Notify::new()),
        run_initial_pass: true,
        spawn_backfill: false,
        now_unix: clock.clone(),
        shared_graph_sem: Some(Arc::new(tokio::sync::Semaphore::new(4))),
        shared_first_sync_sem: Some(Arc::new(tokio::sync::Semaphore::new(2))),
        shared_backfill_sem: Some(Arc::new(tokio::sync::Semaphore::new(1))),
        initial_stagger: Duration::ZERO,
        prefetch_sem: None,
    };
    let c_task = tokio::spawn(run_account_loop(child.clone(), SyncReason::Background, child_env, child_ctrl.clone()));
    let _ = child_ctrl.wait_parked().await;
    assert_eq!(child_deltas.load(Ordering::SeqCst), 1);
    assert_eq!(child_ui.update_count(), 0);
    assert_eq!(child_ui.quiet_success_count(), 1);
    assert_eq!(child_ui.quiet_update_count(), 1);
    assert_eq!(child_ui.quiet_successes.lock().unwrap()[0].0, child.id);
    assert_eq!(crate::worker::read_persisted_last_sync(&open_store().unwrap()), Some(start_unix));
    c_task.abort();

    // Part 2: Doorbell ring returning an empty delta records quiet success once, and its 2 s retry stays quiet.
    open_store().unwrap().delete_kv(crate::account::keys::LAST_SYNC_AT).unwrap();
    let fake = FakeImap::new();
    let parent_ui = TestUiSink::new();
    let parent_hub = ActivityHub::new(FixedPowerProbe::new(PowerSnapshot::default()), Arc::new(AtomicBool::new(true)), true);
    let parent_ctrl = AccountControl::new();
    let _p_guard = spawn_io_clock_guard(&parent_ctrl);
    let p_id = parent.id.clone();
    let p_email = parent.email.clone();
    let p_base = base.clone();
    let p_toks = parent_tokens.clone();
    let p_fake = fake.clone();
    let parent_env = AccountLoopEnv {
        open_store: open_store.clone(),
        provider_factory: Arc::new(move || {
            Ok(AccountProvider::Graph(Arc::new(
                GraphProvider::new(p_id.clone(), p_toks.clone(), test_http_client()).with_base(p_base.clone()),
            )))
        }),
        doorbell_factory: Some(Arc::new(move |g| {
            pm_sync::graph::doorbell::Doorbell::new(p_email.clone(), g.tokens().clone()).with_stream_factory(p_fake.stream_factory())
        })),
        hub: parent_hub,
        ui: parent_ui.clone(),
        backfill_paused: Arc::new(AtomicBool::new(false)),
        backfill_resume: Arc::new(tokio::sync::Notify::new()),
        run_initial_pass: false,
        spawn_backfill: false,
        now_unix: clock,
        shared_graph_sem: None,
        shared_first_sync_sem: None,
        shared_backfill_sem: None,
        initial_stagger: Duration::ZERO,
        prefetch_sem: None,
    };
    let p_task = tokio::spawn(run_account_loop(parent.clone(), SyncReason::Background, parent_env, parent_ctrl.clone()));
    let ((lseq, _), _) = parent_ctrl.wait_all_parked().await;
    assert_eq!(parent_ui.quiet_success_count(), 0);

    fake.inject_exists(1);
    let _ = parent_ctrl.wait_parked_after(lseq).await;
    let _ = parent_ctrl.wait_all_parked().await;
    assert_eq!(parent_deltas.load(Ordering::SeqCst), 1, "doorbell ring delta");
    assert_eq!(parent_ui.update_count(), 0);
    assert_eq!(parent_ui.quiet_success_count(), 1);
    assert_eq!(parent_ui.quiet_update_count(), 1, "first unchanged doorbell ring sets last_sync");
    let ts_after_ring = crate::worker::read_persisted_last_sync(&open_store().unwrap()).expect("doorbell ring persists LAST_SYNC_AT");

    // The 2 s empty-delta ring retry also succeeds quietly without an extra UI update or kv write.
    advance_doorbell_loop_for(&parent_ctrl, Duration::from_secs(2)).await;
    assert_eq!(parent_deltas.load(Ordering::SeqCst), 2, "single 2 s ring retry");
    assert_eq!(parent_ui.update_count(), 0);
    assert_eq!(parent_ui.quiet_success_count(), 2);
    assert_eq!(parent_ui.quiet_update_count(), 1, "2 s retry inside same minute must not emit extra UI update");
    assert_eq!(crate::worker::read_persisted_last_sync(&open_store().unwrap()), Some(ts_after_ring));

    p_task.abort();
    pm_sync::invalidate_token_source(&parent.id);
}

#[tokio::test]
async fn synclabel_targets_empty_only_records_success_after_network_call() {
    struct EmptyFolderProvider;
    #[async_trait::async_trait]
    impl pm_sync::Provider for EmptyFolderProvider {
        async fn verify(&self) -> pm_sync::Result<()> {
            Ok(())
        }
        async fn list_mailboxes(&self) -> pm_sync::Result<Vec<Mailbox>> {
            Ok(Vec::new())
        }
        async fn fetch_recent(&self, _: &Mailbox, _: u32) -> pm_sync::Result<pm_sync::FetchBatch> {
            unreachable!()
        }
        async fn fetch_raw(&self, _: &MessageMeta) -> pm_sync::Result<Vec<u8>> {
            unreachable!()
        }
        async fn send(&self, _: &pm_sync::Outgoing) -> pm_sync::Result<String> {
            unreachable!()
        }
        async fn sync_deltas(&self, _: &[pm_sync::DeltaRequest], _: u32) -> pm_sync::Result<Vec<pm_sync::Delta>> {
            unreachable!()
        }
        async fn backfill(&self, _: &pm_sync::DeltaRequest, _: u32) -> pm_sync::Result<pm_sync::Delta> {
            unreachable!()
        }
        async fn apply(&self, _: &[pm_store::Op]) -> Vec<pm_sync::Result<pm_sync::Applied>> {
            unreachable!()
        }
    }

    let (_dir, open_store) = temp_store_opener();
    let account = graph_account();
    let now_unix: i64 = 1_796_500_000;
    let ui = TestUiSink::new();
    let hub = ActivityHub::new(FixedPowerProbe::new(PowerSnapshot::default()), Arc::new(AtomicBool::new(true)), true);
    let env = AccountLoopEnv {
        open_store: open_store.clone(),
        provider_factory: Arc::new(|| Err(pm_sync::Error::Other("unused".into()))),
        doorbell_factory: None,
        hub,
        ui: ui.clone(),
        backfill_paused: Arc::new(AtomicBool::new(false)),
        backfill_resume: Arc::new(tokio::sync::Notify::new()),
        run_initial_pass: false,
        spawn_backfill: false,
        now_unix: Arc::new(move || now_unix),
        shared_graph_sem: None,
        shared_first_sync_sem: None,
        shared_backfill_sem: None,
        initial_stagger: Duration::ZERO,
        prefetch_sem: None,
    };
    let gate = tokio::sync::Mutex::new(());

    // 1. SlowTier on an inbox-only cache makes no network calls: must not record quiet success or write kv.
    let inbox_only = Mailbox {
        id: MailboxId::for_remote(&account.id, "AQMkAInbox"),
        account: account.id.clone(),
        name: "Inbox".into(),
        remote_name: "AQMkAInbox".into(),
        role: MailboxRole::Inbox,
        uid_validity: None,
        unread: 0,
        total: 0,
    };
    let mut state = AccountLoopState { cached_mailboxes: vec![inbox_only], ..Default::default() };
    run_sync_pass(&account, &EmptyFolderProvider, PassKind::SlowTier, SyncReason::Background, &mut state, &env, &gate).await.unwrap();
    assert_eq!(ui.quiet_success_count(), 0, "no-op SlowTier with 0 targets must not fake sync success");
    assert_eq!(crate::worker::read_persisted_last_sync(&open_store().unwrap()), None);

    // 2. WithFolderList hits list_mailboxes() and succeeds with 0 folders: must record quiet success + persist kv.
    open_store().unwrap().upsert_account(&account).unwrap();
    let mut empty_state = AccountLoopState::default();
    run_sync_pass(&account, &EmptyFolderProvider, PassKind::WithFolderList, SyncReason::Background, &mut empty_state, &env, &gate)
        .await
        .unwrap();
    assert_eq!(ui.update_count(), 0);
    assert_eq!(ui.quiet_success_count(), 1);
    assert_eq!(ui.quiet_update_count(), 1);
    assert_eq!(crate::worker::read_persisted_last_sync(&open_store().unwrap()), Some(now_unix));
}

#[tokio::test]
async fn gmail_send_as_refreshes_on_connect_at_most_hourly_and_stays_out_of_vault() {
    let dir = tempfile::tempdir().unwrap();
    let key = StoreKey::generate().unwrap();
    let db_dir = dir.path().to_path_buf();
    let acct = Account {
        id: AccountId::new("g-sendas"),
        provider: ProviderKind::Gmail,
        email: "alex@northwind.example".into(),
        display_name: None,
        color: 0,
        imap: None,
        aliases: vec![],
        parent: None,
        send_mode: pm_core::SendMode::Unknown,
    };
    {
        let store = Store::open(&db_dir, key.clone()).unwrap();
        store.upsert_account(&acct).unwrap();
    }

    let server = MockServer::start().await;
    let base = server.uri();
    Mock::given(method("POST"))
        .and(path("/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": "ya29.fixture",
            "expires_in": 3600,
            "scope": pm_sync::gmail::oauth::SCOPES
        })))
        .mount(&server)
        .await;
    let hits = Arc::new(AtomicUsize::new(0));
    struct SendAsCounter(Arc<AtomicUsize>);
    impl Respond for SendAsCounter {
        fn respond(&self, _req: &Request) -> ResponseTemplate {
            self.0.fetch_add(1, Ordering::SeqCst);
            ResponseTemplate::new(200).set_body_json(json!({
                "sendAs": [
                    {
                        "sendAsEmail": "alex@northwind.example",
                        "displayName": "Alex From Google",
                        "isPrimary": true,
                        "isDefault": true,
                        "verificationStatus": "accepted"
                    },
                    {
                        "sendAsEmail": "press@northwind.example",
                        "displayName": "Northwind Press",
                        "isPrimary": false,
                        "isDefault": false,
                        "verificationStatus": "accepted",
                        "signature": "Ignored signature"
                    }
                ]
            }))
        }
    }
    Mock::given(method("GET")).and(path("/settings/sendAs")).respond_with(SendAsCounter(hits.clone())).mount(&server).await;

    let secrets: pm_crypto::keychain::Shared = Arc::new(Memory::new());
    secrets.set(&acct.credential_service(), &acct.email, b"1//refresh", Scope::Device).unwrap();
    let http = test_http_client();
    let tokens = pm_sync::gmail::oauth::TokenSource::google(
        http.clone(),
        format!("{base}/token"),
        pm_sync::gmail::oauth::GoogleClient::new("cid", "csec"),
        secrets,
        acct.credential_service(),
        acct.email.clone(),
    );
    let gmail = pm_sync::gmail::GmailProvider::new(acct.id.clone(), tokens, http).with_primary_email(&acct.email).with_base(base);

    let clock = Arc::new(std::sync::atomic::AtomicI64::new(1_796_700_000));
    let clock_fn = clock.clone();
    let db_open = db_dir.clone();
    let key_open = key.clone();
    let env = AccountLoopEnv {
        open_store: Arc::new(move || Store::open(&db_open, key_open.clone()).ok()),
        provider_factory: Arc::new(|| Err(pm_sync::Error::Unsupported("unused"))),
        doorbell_factory: None,
        hub: ActivityHub::new(
            FixedPowerProbe::new(PowerSnapshot { on_battery: false, low_power: false, thermal_serious: false }),
            Arc::new(AtomicBool::new(true)),
            true,
        ),
        ui: Arc::new(TestUiSink::default()),
        backfill_paused: Arc::new(AtomicBool::new(false)),
        backfill_resume: Arc::new(tokio::sync::Notify::new()),
        run_initial_pass: false,
        spawn_backfill: false,
        now_unix: Arc::new(move || clock_fn.load(Ordering::SeqCst)),
        shared_graph_sem: None,
        shared_first_sync_sem: None,
        shared_backfill_sem: None,
        initial_stagger: Duration::ZERO,
        prefetch_sem: None,
    };

    // 1. First call (on connect): fetches sendAs.list once and persists to device-only kv.
    crate::worker::maybe_refresh_gmail_send_as(&gmail, &acct, &env).await;
    assert_eq!(hits.load(Ordering::SeqCst), 1);

    let store = Store::open(&db_dir, key.clone()).unwrap();
    let raw = store.kv(&pm_sync::gmail::sendas_kv_key(&acct.id)).unwrap().expect("sendas stored in kv");
    assert!(raw.contains("press@northwind.example"));
    assert!(!raw.contains("Ignored signature"));
    let snap = crate::vault::snapshot(&store).unwrap();
    let snap_json = serde_json::to_string(&snap).unwrap();
    assert!(!snap_json.contains("press@northwind.example"), "send-as must never enter vault");
    assert!(!snap_json.contains("Alex From Google"), "Google displayName must never enter vault");

    // 2. 30 minutes later: skips refresh (at most once an hour).
    clock.store(1_796_700_000 + 1800, Ordering::SeqCst);
    crate::worker::maybe_refresh_gmail_send_as(&gmail, &acct, &env).await;
    assert_eq!(hits.load(Ordering::SeqCst), 1);

    // 3. 61 minutes later: refreshes again.
    clock.store(1_796_700_000 + 3660, Ordering::SeqCst);
    crate::worker::maybe_refresh_gmail_send_as(&gmail, &acct, &env).await;
    assert_eq!(hits.load(Ordering::SeqCst), 2);
}
