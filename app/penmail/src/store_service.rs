//! Dedicated off-main-thread store service: one long-lived reader connection (via
//! `rune::task::serve`) with `PRAGMA cache_size = -16000; PRAGMA temp_store = MEMORY;` applied
//! once, plus a serialized worker write queue for UI-initiated mail actions and undos.
//!
//! No SQL runs on the UI thread: snapshots (`Scope { list, counts, body }`), debounced search
//! (`rune::Latest`), reader body hydration, onboarding progress, attachment cache lookups, and
//! triage/snooze/undo writes all execute off-thread and land back into `AppState` via
//! `AppHandle::update` (or a test `UiSink`).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::ControlFlow;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use pm_core::{
    Account, AccountId, Attachment, AuthResults, Draft, DraftState, Identity, Mailbox, MailboxId, MailboxRole, MessageId, MessageMeta,
};
use pm_render::BlockedImage;
use pm_store::{Coverage, FollowUp, ListFilter, ListItem, ListSubfilter, MergedConversation, SmartView, Store, StoreKey, ThreadMessage};

use crate::onboarding::{Progress, Upcoming, Zero};
use crate::reader_state::{
    CachedParsedBody, CollapseGap, allowlist_allows, load_attachment_bytes_from_store, partition_earlier_messages, prepare_parsed_body,
};
use crate::search::{SavedSearch, SearchFacets, SearchSort, SearchState};
use crate::shared::SharedParentMeta;
use crate::state::{AppState, Body, Folder};
use crate::system::BounceCard;
use crate::unsubscribe::UnsubscribeInfo;

/// Minimum interval between counts refreshes after writes.
pub const COUNTS_MIN_INTERVAL: Duration = Duration::from_secs(1);

/// Debounce delay for live search via `rune::Latest`.
pub const SEARCH_DEBOUNCE: Duration = Duration::from_millis(120);

/// Which slices of store state a snapshot should refresh.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Scope {
    pub list: bool,
    pub counts: bool,
    pub body: bool,
}

impl Scope {
    pub const ALL: Self = Self { list: true, counts: true, body: true };
    pub const LIST_AND_BODY: Self = Self { list: true, counts: false, body: true };
    pub const LIST_AND_COUNTS: Self = Self { list: true, counts: true, body: false };
    #[allow(dead_code)]
    pub const COUNTS: Self = Self { list: false, counts: true, body: false };
    pub const BODY: Self = Self { list: false, counts: false, body: true };

    pub const fn merge(self, other: Self) -> Self {
        Self { list: self.list || other.list, counts: self.counts || other.counts, body: self.body || other.body }
    }
}

/// Decision made by [`CountsThrottle`] when a snapshot asks for counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CountsDecision {
    /// Run counts queries right now.
    RunNow,
    /// A write happened inside the cooldown window; schedule one trailing counts refresh after `Duration`.
    Defer(Duration),
    /// Skip counts (no write since last load, or a trailing refresh is already scheduled).
    Skip,
}

/// Gate ensuring counts refresh only after writes and at most once per `min_interval` (1 s).
#[derive(Debug)]
pub struct CountsThrottle {
    min_interval: Duration,
    write_gen: u64,
    loaded_write_gen: Option<u64>,
    last_loaded_at: Option<Instant>,
    trailing_scheduled: bool,
}

impl CountsThrottle {
    pub fn new(min_interval: Duration) -> Self {
        Self { min_interval, write_gen: 0, loaded_write_gen: None, last_loaded_at: None, trailing_scheduled: false }
    }

    /// Records that a write occurred in the store so the next counts-scoped snapshot refreshes.
    pub fn note_write(&mut self) {
        self.write_gen = self.write_gen.saturating_add(1);
    }

    /// Decides whether counts should run at `now`, be deferred to a trailing timer, or be skipped.
    pub fn check(&mut self, now: Instant) -> CountsDecision {
        if self.loaded_write_gen == Some(self.write_gen) {
            self.trailing_scheduled = false;
            return CountsDecision::Skip;
        }
        if let Some(last) = self.last_loaded_at {
            let elapsed = now.saturating_duration_since(last);
            if elapsed < self.min_interval {
                let wait = self.min_interval.saturating_sub(elapsed);
                if !self.trailing_scheduled {
                    self.trailing_scheduled = true;
                    return CountsDecision::Defer(wait);
                }
                return CountsDecision::Skip;
            }
        }
        self.loaded_write_gen = Some(self.write_gen);
        self.last_loaded_at = Some(now);
        self.trailing_scheduled = false;
        CountsDecision::RunNow
    }

    /// Variant called when a scheduled trailing timer fires: clears `trailing_scheduled` first so
    /// early OS wakeups re-arm for the remaining milliseconds instead of dropping the refresh.
    pub fn check_trailing(&mut self, now: Instant) -> CountsDecision {
        self.trailing_scheduled = false;
        self.check(now)
    }
}

/// Diagnostics counters for tests and performance verification.
#[derive(Default, Debug)]
pub struct ServiceStats {
    pub snapshots_run: AtomicU64,
    pub list_runs: AtomicU64,
    pub counts_runs: AtomicU64,
    pub body_runs: AtomicU64,
    pub search_runs: AtomicU64,
    pub writes_run: AtomicU64,
}

/// Callback sink delivering off-thread answers onto the UI thread (`AppHandle::update` in live
/// mode, or an explicit channel in unit tests).
pub type UiCallback = Box<dyn FnOnce(&mut AppState, &mut rune::Tx) + Send>;

#[derive(Clone)]
pub struct UiSink(Arc<dyn Fn(UiCallback) + Send + Sync>);

impl UiSink {
    pub fn from_handle(handle: rune::AppHandle<AppState>) -> Self {
        Self(Arc::new(move |f| handle.update(f)))
    }

    #[cfg(test)]
    pub fn from_fn(f: impl Fn(UiCallback) + Send + Sync + 'static) -> Self {
        Self(Arc::new(f))
    }

    pub fn send(&self, f: impl FnOnce(&mut AppState, &mut rune::Tx) + Send + 'static) {
        (self.0)(Box::new(f));
    }
}

/// Sidebar counts, accounts, mailboxes, identities, contacts, templates, and saved metadata.
#[derive(Debug)]
pub struct CountsSnapshot {
    pub accounts: Vec<Account>,
    pub mailboxes: Vec<Mailbox>,
    pub folder_orders: HashMap<AccountId, Vec<MailboxId>>,
    pub identities: HashMap<AccountId, Vec<Identity>>,
    /// Device-only Gmail send-as aliases read from `kv acct.{id}.gmail.sendas` (never synced to vault).
    pub gmail_send_as: HashMap<AccountId, Vec<pm_sync::gmail::SendAsAlias>>,
    pub follow_ups: Vec<FollowUp>,
    pub scheduled_drafts: Vec<Draft>,
    pub needs_reply_count: u32,
    pub snoozed_count: u32,
    pub starred_count: u32,
    pub drafts_count: u32,
    pub account_unreads: HashMap<AccountId, u32>,
    pub smart_counts: HashMap<SmartView, u32>,
    pub unread: u32,
    pub outbox: Vec<Draft>,
    pub snoozed_items: Vec<(ListItem, i64)>,
    pub indexed_total: u64,
    pub saved_searches: Vec<SavedSearch>,
    pub coverage: Coverage,
    pub contacts: Vec<pm_core::Contact>,
    pub templates: Vec<pm_core::Template>,
    pub remote_image_allowlist: HashSet<String>,
    pub shared_parents: BTreeMap<AccountId, SharedParentMeta>,
    pub shared_collapsed: BTreeMap<AccountId, bool>,
    pub push_states: HashMap<AccountId, pm_core::PushState>,
}

impl CountsSnapshot {
    pub fn load(store: &Store) -> Self {
        let accounts = store.accounts().unwrap_or_default();
        let mailboxes = store.all_mailboxes().unwrap_or_default();
        let mut folder_orders = HashMap::new();
        let mut identities = HashMap::new();
        let mut gmail_send_as = HashMap::new();
        for a in &accounts {
            if let Ok(ord) = store.folder_order(&a.id)
                && !ord.is_empty()
            {
                folder_orders.insert(a.id.clone(), ord);
            }
            if let Ok(ids) = store.identities(&a.id) {
                identities.insert(a.id.clone(), ids);
            }
            if a.provider == pm_core::ProviderKind::Gmail
                && let Ok(Some(raw)) = store.kv(&pm_sync::gmail::sendas_kv_key(&a.id))
                && let Ok(aliases) = serde_json::from_str::<Vec<pm_sync::gmail::SendAsAlias>>(&raw)
                && !aliases.is_empty()
            {
                gmail_send_as.insert(a.id.clone(), aliases);
            }
        }
        let follow_ups = store.follow_ups().unwrap_or_default();
        let scheduled_drafts = store.scheduled_drafts().unwrap_or_default();
        let needs_reply_count = store.needs_reply_count().unwrap_or(0);
        let snoozed_count = store.snoozed_count().unwrap_or(0) + scheduled_drafts.len() as u32;
        let starred_count = store.starred_count().unwrap_or(0);
        let drafts_count = store.drafts_count().unwrap_or(0);
        let account_unreads = store.unread_by_account().unwrap_or_default();
        let mut smart_counts = store.smart_view_counts().unwrap_or_default();
        smart_counts.insert(SmartView::FollowUps, follow_ups.len() as u32);
        for sv in SmartView::ALL {
            smart_counts.entry(sv).or_insert(0);
        }
        let unread = store.unread_inbox_count().unwrap_or(0);
        let outbox = store.outbox_drafts().unwrap_or_default();
        let snoozed_items = store.snoozed_with_until(10).unwrap_or_default();
        let indexed_total = store.indexed_message_count().unwrap_or(0);
        let saved_searches = crate::search::load_saved(store);
        let coverage = store.coverage_by_role(MailboxRole::Inbox).unwrap_or_default();
        let contacts = store.contacts(200).unwrap_or_default();
        let templates = store.templates().unwrap_or_default();
        let remote_image_allowlist = store.remote_image_allowlist().unwrap_or_default().into_iter().collect();
        let (shared_parents, shared_collapsed) = crate::worker::load_shared_meta(store, &accounts);
        let push_states = store.all_push_states().unwrap_or_default().into_iter().map(|(id, (st, _))| (id, st)).collect();
        Self {
            accounts,
            mailboxes,
            folder_orders,
            identities,
            gmail_send_as,
            follow_ups,
            scheduled_drafts,
            needs_reply_count,
            snoozed_count,
            starred_count,
            drafts_count,
            account_unreads,
            smart_counts,
            unread,
            outbox,
            snoozed_items,
            indexed_total,
            saved_searches,
            coverage,
            contacts,
            templates,
            remote_image_allowlist,
            shared_parents,
            shared_collapsed,
            push_states,
        }
    }
}

/// Extra metadata produced when a list snapshot runs for `Folder::Search`.
#[derive(Debug)]
pub struct SearchListMeta {
    pub elapsed_ms: u32,
    pub did_you_mean: Option<pm_store::query::Suggestion>,
    pub facets: SearchFacets,
}

/// Message list slice for the active folder.
#[derive(Debug)]
pub struct ListSnapshot {
    pub folder: Folder,
    pub list_seq: u64,
    pub ui_write_seq: u64,
    pub items: Vec<ListItem>,
    pub merged_info: HashMap<MessageId, MergedConversation>,
    pub snoozed_until: HashMap<MessageId, i64>,
    pub folder_total: Option<usize>,
    pub search_meta: Option<SearchListMeta>,
    pub keep_selected: Option<MessageId>,
    pub track_arrivals: bool,
    pub arrivals_before: Option<(MessageId, usize)>,
    pub outbox_override: Option<Vec<Draft>>,
    pub follow_ups_override: Option<Vec<FollowUp>>,
}

/// Everything the reader pane needs for one message, read and parsed completely off the main thread.
///
/// Stores attachment metadata only (never preloads attachment file payloads or creates temp files).
#[derive(Debug)]
pub struct PreparedReaderBody {
    pub item: ListItem,
    pub allow_remote: bool,
    pub merged_cross_account: bool,
    pub merged_timeline: Vec<ThreadMessage>,
    pub remote_image_allowlist: HashSet<String>,
    pub collapse_gap: Option<CollapseGap>,
    pub attachments: Vec<Attachment>,
    pub auth: Option<AuthResults>,
    pub invite: Option<pm_core::CalendarInvite>,
    pub body: Body,
    pub blocked_trackers: usize,
    pub blocked_image_info: Vec<BlockedImage>,
    pub raw_present: bool,
    pub bounce: Option<BounceCard>,
    pub unsubscribe: Option<UnsubscribeInfo>,
}

impl PreparedReaderBody {
    /// Converts a loaded body (`raw_present == true`) into a [`CachedParsedBody`] for the 20-body LRU.
    pub fn into_cached(self) -> Option<CachedParsedBody> {
        if !self.raw_present {
            return None;
        }
        Some(CachedParsedBody {
            id: self.item.meta.id,
            allow_remote: self.allow_remote,
            thread_count: self.item.thread_count,
            merged_cross_account: self.merged_cross_account,
            body: self.body,
            collapse_gap: self.collapse_gap,
            merged_timeline: self.merged_timeline,
            attachments: self.attachments,
            auth: self.auth,
            invite: self.invite,
            blocked_trackers: self.blocked_trackers,
            blocked_image_info: self.blocked_image_info,
            bounce: self.bounce,
            unsubscribe: self.unsubscribe,
        })
    }

    /// Reads message/thread/attachment-meta/bounce/unsubscribe data from `store` and parses the raw
    /// message once (without decoding file attachments). Called off-thread by the store service
    /// (and synchronously in unit tests).
    #[allow(clippy::too_many_arguments)]
    pub fn load(
        store: &Store,
        item: &ListItem,
        raw_override: Option<Option<Vec<u8>>>,
        own_emails: &[String],
        now_ts: i64,
        offset: time::UtcOffset,
        remote_images_loaded: &HashSet<MessageId>,
        load_merged_timeline: bool,
    ) -> Self {
        let merged_timeline = if load_merged_timeline { store.merged_thread(&item.meta.id).unwrap_or_default() } else { Vec::new() };
        let raw = match raw_override {
            Some(r) => r,
            None => store.body(&item.meta.id).ok().flatten(),
        };
        let remote_image_allowlist: HashSet<String> = store.remote_image_allowlist().unwrap_or_default().into_iter().collect();

        let raw_earlier: Vec<MessageMeta> = store
            .thread(&item.meta.thread)
            .unwrap_or_default()
            .into_iter()
            .filter(|m| m.id != item.meta.id && m.date <= item.meta.date)
            .collect();
        let mut all_own = own_emails.to_vec();
        all_own.push(item.account_email.clone());

        let store_attachments = store.attachments(&item.meta.id).unwrap_or_default();
        let store_auth = store.auth_results(&item.meta.id).ok().flatten();
        let from_email = item.meta.from.as_ref().map(|f| f.email.as_str()).unwrap_or("");
        let allow_remote = remote_images_loaded.contains(&item.meta.id) || allowlist_allows(&remote_image_allowlist, from_email);

        match raw.as_deref() {
            Some(bytes) => {
                let prepared = prepare_parsed_body(
                    item,
                    bytes,
                    allow_remote,
                    load_merged_timeline,
                    store_attachments,
                    store_auth,
                    raw_earlier,
                    merged_timeline,
                    &all_own,
                    now_ts,
                    offset,
                    || store.known_contact_emails(500).unwrap_or_default(),
                );
                Self {
                    item: item.clone(),
                    allow_remote: prepared.allow_remote,
                    merged_cross_account: prepared.merged_cross_account,
                    merged_timeline: prepared.merged_timeline,
                    remote_image_allowlist,
                    collapse_gap: prepared.collapse_gap,
                    attachments: prepared.attachments,
                    auth: prepared.auth,
                    invite: prepared.invite,
                    body: prepared.body,
                    blocked_trackers: prepared.blocked_trackers,
                    blocked_image_info: prepared.blocked_image_info,
                    raw_present: true,
                    bounce: prepared.bounce,
                    unsubscribe: prepared.unsubscribe,
                }
            }
            None => {
                let partitioned = partition_earlier_messages(raw_earlier, &all_own, now_ts, offset);
                let auth = store_auth.as_deref().map(AuthResults::parse).filter(|a| !a.is_empty());
                Self {
                    item: item.clone(),
                    allow_remote,
                    merged_cross_account: load_merged_timeline,
                    merged_timeline,
                    remote_image_allowlist,
                    collapse_gap: partitioned.gap,
                    attachments: store_attachments,
                    auth,
                    invite: None,
                    body: Body { id: Some(item.meta.id.clone()), earlier: partitioned.visible, ..Body::default() },
                    blocked_trackers: 0,
                    blocked_image_info: Vec::new(),
                    raw_present: false,
                    bounce: None,
                    unsubscribe: None,
                }
            }
        }
    }
}

/// Complete snapshot payload returned from the store service thread to `AppState`.
#[derive(Debug)]
pub struct SnapshotPayload {
    pub counts: Option<CountsSnapshot>,
    pub list: Option<ListSnapshot>,
    pub body: Option<PreparedReaderBody>,
    pub clear_body: bool,
    pub body_for_write_seq: u64,
}

/// Input parameters for a coalesced snapshot request.
#[derive(Debug, Clone)]
pub struct SnapshotRequest {
    pub scope: Scope,
    pub folder: Folder,
    pub merged_mode: bool,
    pub account_filter: Vec<AccountId>,
    pub search_sort: SearchSort,
    pub keep_selected: Option<MessageId>,
    pub selected_item: Option<ListItem>,
    pub loaded_body_id: Option<MessageId>,
    pub selected_is_cross_account: bool,
    pub list_seq: u64,
    pub ui_write_seq: u64,
    pub track_arrivals: bool,
    pub arrivals_before: Option<(MessageId, usize)>,
    pub remote_images_loaded: HashSet<MessageId>,
    pub own_emails: Vec<String>,
    pub now: i64,
    pub offset: time::UtcOffset,
    pub accounts_for_search: Vec<Account>,
    pub search_ui_for_search: SearchState,
    pub excluded_all_inboxes_keys: HashSet<String>,
    pub force_body: bool,
}

impl SnapshotRequest {
    fn merge(prev: Self, next: Self) -> Self {
        let scope = prev.scope.merge(next.scope);
        let same_folder = prev.folder == next.folder;
        let (folder, merged_mode, account_filter, search_sort, keep_selected, list_seq, ui_write_seq) = if next.scope.list {
            (next.folder, next.merged_mode, next.account_filter, next.search_sort, next.keep_selected, next.list_seq, next.ui_write_seq)
        } else {
            let keep = if next.scope.body && same_folder && next.keep_selected.is_some() { next.keep_selected } else { prev.keep_selected };
            (
                prev.folder,
                prev.merged_mode,
                prev.account_filter,
                prev.search_sort,
                keep,
                prev.list_seq,
                next.ui_write_seq.max(prev.ui_write_seq),
            )
        };
        let (track_arrivals, arrivals_before) = if next.track_arrivals {
            (true, next.arrivals_before)
        } else if prev.track_arrivals && (!next.scope.list || same_folder) {
            (true, prev.arrivals_before)
        } else {
            (false, None)
        };
        let (selected_item, selected_is_cross_account) = if next.scope.body && next.selected_item.is_some() {
            (next.selected_item, next.selected_is_cross_account)
        } else {
            (prev.selected_item, prev.selected_is_cross_account)
        };
        Self {
            scope,
            folder,
            merged_mode,
            account_filter,
            search_sort,
            keep_selected,
            selected_item,
            loaded_body_id: next.loaded_body_id,
            selected_is_cross_account,
            list_seq,
            ui_write_seq,
            track_arrivals,
            arrivals_before,
            remote_images_loaded: next.remote_images_loaded,
            own_emails: if !next.own_emails.is_empty() { next.own_emails } else { prev.own_emails },
            now: next.now.max(prev.now),
            offset: next.offset,
            accounts_for_search: if !next.accounts_for_search.is_empty() { next.accounts_for_search } else { prev.accounts_for_search },
            search_ui_for_search: next.search_ui_for_search,
            excluded_all_inboxes_keys: next.excluded_all_inboxes_keys,
            force_body: prev.force_body || next.force_body,
        }
    }
}

/// Key used by `rune::Latest::request_if_changed` for debounced search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchKey {
    pub query: String,
    pub sort: SearchSort,
    pub account_filter: Vec<AccountId>,
    pub scope_account: Option<AccountId>,
    pub inbox_only: bool,
}

/// Full input to a debounced off-thread search request.
#[derive(Debug, Clone)]
pub struct SearchRequest {
    pub query: String,
    pub sort: SearchSort,
    pub account_filter: Vec<AccountId>,
    pub now: i64,
    pub accounts: Vec<Account>,
    pub search_ui: SearchState,
}

impl SearchRequest {
    pub fn key(&self) -> SearchKey {
        SearchKey {
            query: self.query.clone(),
            sort: self.sort,
            account_filter: self.account_filter.clone(),
            scope_account: self.search_ui.scope_account.clone(),
            inbox_only: self.search_ui.inbox_only,
        }
    }
}

/// Result delivered by `rune::Latest<SearchOutput>` after the 120 ms debounce and off-thread FTS query.
#[derive(Debug)]
pub struct SearchOutput {
    pub query: String,
    pub sort: SearchSort,
    pub account_filter: Vec<AccountId>,
    pub scope_account: Option<AccountId>,
    pub inbox_only: bool,
    pub hits: Vec<ListItem>,
    pub folder_total: Option<usize>,
    pub elapsed_ms: u32,
    pub did_you_mean: Option<pm_store::query::Suggestion>,
    pub facets: SearchFacets,
}

/// Commands executed on the long-lived reader thread (`rune::task::serve("penmail-store")`).
enum ReadCmd {
    DrainSnapshot,
    TrailingCounts,
    Search {
        req: SearchRequest,
        reply: mpsc::SyncSender<SearchOutput>,
    },
    EarlierBody {
        id: MessageId,
    },
    AttachmentOrFetch {
        account: Account,
        meta: MessageMeta,
        att: Attachment,
    },
    OnboardingRefresh {
        account_ids: Vec<AccountId>,
        zero_visible: bool,
        now: i64,
        offset: time::UtcOffset,
    },
    FailedDraft,
    TriageQueue,
    TriageBody {
        item: ListItem,
    },
    UnsubscribeHeaders {
        item: ListItem,
        sender: String,
    },
    #[cfg(test)]
    Shutdown,
}

/// UI-initiated writes executed in strict FIFO order on the long-lived worker writer connection.
pub enum WriteCmd {
    ApplyAction {
        token: u64,
        write_seq: u64,
        msg_id: MessageId,
        action: pm_core::MailAction,
        now: i64,
        what: &'static str,
    },
    ApplyBatchAction {
        token: u64,
        write_seq: u64,
        ids: Vec<MessageId>,
        action: pm_core::MailAction,
        now: i64,
        what: String,
    },
    Snooze {
        write_seq: u64,
        msg_id: MessageId,
        until: i64,
        now: i64,
    },
    SnoozeBatch {
        write_seq: u64,
        ids: Vec<MessageId>,
        until: i64,
        now: i64,
    },
    Unsnooze {
        write_seq: u64,
        msg_id: MessageId,
        keep_selected: Option<MessageId>,
        is_undo: bool,
    },
    UnsnoozeBatch {
        write_seq: u64,
        ids: Vec<MessageId>,
    },
    UndoOp {
        write_seq: u64,
        op: i64,
        now: i64,
    },
    UndoPendingOp {
        write_seq: u64,
        token: u64,
        now: i64,
    },
    UndoBatchOps {
        write_seq: u64,
        ops: Vec<i64>,
        now: i64,
    },
    UndoPendingBatch {
        write_seq: u64,
        token: u64,
        now: i64,
    },
    #[cfg(test)]
    Shutdown,
}

/// Handle to the store service reader thread and serialized worker writer thread.
pub struct StoreService {
    read_tx: mpsc::Sender<ReadCmd>,
    write_tx: mpsc::Sender<WriteCmd>,
    pending_snapshot: Arc<Mutex<Option<SnapshotRequest>>>,
    ui_write_seq: Arc<AtomicU64>,
    list_seq: Arc<AtomicU64>,
    undo_token: Arc<AtomicU64>,
    counts_throttle: Arc<Mutex<CountsThrottle>>,
    stats: Arc<ServiceStats>,
}

impl StoreService {
    /// Starts the long-lived reader service thread (`rune::task::serve`) and the serialized worker
    /// writer thread. Must be called off the main thread.
    pub fn start(data_dir: PathBuf, key: StoreKey, sink: UiSink) -> Option<Arc<Self>> {
        Self::start_with_interval(data_dir, key, sink, COUNTS_MIN_INTERVAL)
    }

    pub fn start_with_interval(data_dir: PathBuf, key: StoreKey, sink: UiSink, counts_interval: Duration) -> Option<Arc<Self>> {
        let reader = Store::open(&data_dir, key.clone()).ok()?;
        let _ = reader.configure_service_connection();
        let writer = Store::open(&data_dir, key).ok()?;
        let _ = writer.configure_service_connection();
        Self::start_with_stores(reader, writer, sink, counts_interval)
    }

    /// Starts the service over pre-opened reader/writer connections (used by `start` and tests).
    pub fn start_with_stores(reader: Store, writer: Store, sink: UiSink, counts_interval: Duration) -> Option<Arc<Self>> {
        let (read_tx, read_rx) = mpsc::channel::<ReadCmd>();
        let (write_tx, write_rx) = mpsc::channel::<WriteCmd>();
        let pending_snapshot: Arc<Mutex<Option<SnapshotRequest>>> = Arc::new(Mutex::new(None));
        let ui_write_seq = Arc::new(AtomicU64::new(0));
        let list_seq = Arc::new(AtomicU64::new(0));
        let undo_token = Arc::new(AtomicU64::new(0));
        let counts_throttle = Arc::new(Mutex::new(CountsThrottle::new(counts_interval)));
        let stats = Arc::new(ServiceStats::default());

        let svc = Arc::new(Self {
            read_tx: read_tx.clone(),
            write_tx,
            pending_snapshot: pending_snapshot.clone(),
            ui_write_seq: ui_write_seq.clone(),
            list_seq,
            undo_token,
            counts_throttle: counts_throttle.clone(),
            stats: stats.clone(),
        });

        // 1. Long-lived reader thread (owns `reader` with PRAGMA cache_size=-16000; temp_store=MEMORY).
        {
            let sink = sink.clone();
            let pending = pending_snapshot;
            let throttle = counts_throttle.clone();
            let stats = stats.clone();
            let read_tx_defer = read_tx;
            let store = reader;
            let _ = rune::task::serve("penmail-store", read_rx, move |cmd| match cmd {
                #[cfg(test)]
                ReadCmd::Shutdown => ControlFlow::Break(()),
                ReadCmd::DrainSnapshot => {
                    let req = pending.lock().ok().and_then(|mut g| g.take());
                    if let Some(req) = req {
                        let first = stats.snapshots_run.load(Ordering::Acquire) == 0;
                        let payload = execute_snapshot(&store, &req, &throttle, &read_tx_defer, &stats);
                        sink.send(move |s, tx| {
                            s.apply_snapshot(payload, tx);
                            if first {
                                tx.request_urgent_frame();
                                crate::note_first_snapshot_applied();
                            }
                        });
                    }
                    ControlFlow::Continue(())
                }
                ReadCmd::TrailingCounts => {
                    let should = throttle.lock().ok().map(|mut g| g.check_trailing(Instant::now()));
                    match should {
                        Some(CountsDecision::RunNow) => {
                            stats.counts_runs.fetch_add(1, Ordering::Relaxed);
                            let counts = CountsSnapshot::load(&store);
                            sink.send(move |s, _| s.apply_counts_snapshot(counts));
                        }
                        Some(CountsDecision::Defer(wait)) => {
                            schedule_trailing_counts(read_tx_defer.clone(), wait);
                        }
                        _ => {}
                    }
                    ControlFlow::Continue(())
                }
                ReadCmd::Search { req, reply } => {
                    stats.search_runs.fetch_add(1, Ordering::Relaxed);
                    let out = execute_search(&store, &req);
                    let _ = reply.send(out);
                    ControlFlow::Continue(())
                }
                ReadCmd::EarlierBody { id } => {
                    if let Ok(Some(raw)) = store.body(&id) {
                        let parsed = pm_sync::parse::body(&raw);
                        if !parsed.text.trim().is_empty() {
                            let text = parsed.text;
                            sink.send(move |s, _| {
                                if s.reader.expanded_earlier.contains(&id) {
                                    s.reader.expanded_bodies.insert(id, text);
                                }
                            });
                        }
                    }
                    ControlFlow::Continue(())
                }
                ReadCmd::AttachmentOrFetch { account, meta, att } => {
                    if let Some(bytes) = load_attachment_bytes_from_store(&store, &att.message, &att) {
                        let msg_id = att.message.clone();
                        let att_id = att.id.clone();
                        let bytes: Arc<[u8]> = Arc::from(bytes);
                        sink.send(move |s, tx| {
                            s.attachment_loaded(&msg_id, &att_id, bytes);
                            s.complete_pending_attachment_action(&msg_id, &att_id, tx);
                        });
                    } else {
                        crate::worker::fetch_attachment(account, meta, att);
                    }
                    ControlFlow::Continue(())
                }
                ReadCmd::OnboardingRefresh { account_ids, zero_visible, now, offset } => {
                    let progress: Vec<Progress> = account_ids
                        .iter()
                        .map(|aid| {
                            let cov = store
                                .mailbox_by_role(aid, MailboxRole::Inbox)
                                .ok()
                                .flatten()
                                .and_then(|m| store.coverage(&m.id).ok())
                                .unwrap_or_default();
                            Progress { account: aid.clone(), stored: cov.stored, server: cov.server, complete: cov.complete }
                        })
                        .collect();
                    let indexed: u32 = progress.iter().map(|p| p.stored).sum();
                    let zero = if zero_visible {
                        let midnight = crate::onboarding::local_midnight(now, offset);
                        let archived_today = store.archived_today(midnight).ok().filter(|&n| n > 0);
                        let avg_reply_secs = store.median_reply_secs(now - 30 * 86_400).ok().flatten();
                        let snoozed = store.snoozes().map(|v| v.len()).unwrap_or(0);
                        let next: Vec<Upcoming> = store
                            .list(&ListFilter::Snoozed, 3)
                            .unwrap_or_default()
                            .into_iter()
                            .map(|it| Upcoming {
                                from: it.meta.from.as_ref().map(|f| f.display().to_owned()).unwrap_or_default(),
                                subject: it.meta.subject.clone(),
                                color: it.account_color,
                                until: store.snoozed_until(&it.meta.id).ok().flatten().unwrap_or(0),
                            })
                            .collect();
                        Some(Zero { archived_today, snoozed, next, avg_reply_secs })
                    } else {
                        None
                    };
                    sink.send(move |s, _| {
                        s.onboarding.progress = progress;
                        s.onboarding.indexed = indexed;
                        if let Some(z) = zero {
                            s.onboarding.zero = z;
                        }
                    });
                    ControlFlow::Continue(())
                }
                ReadCmd::FailedDraft => {
                    let failed = store.drafts().ok().and_then(|ds| ds.into_iter().find(|d| d.state == DraftState::Failed));
                    if let Some(d) = failed {
                        sink.send(move |s, _| {
                            if s.compose.is_none() && matches!(s.outcome, Some(crate::compose::Outcome::Failed { .. })) {
                                s.outcome = None;
                                s.reopen_draft(&d);
                            }
                        });
                    }
                    ControlFlow::Continue(())
                }
                ReadCmd::TriageQueue => {
                    let queue = store.list(&ListFilter::AllInboxes, 200).unwrap_or_default();
                    sink.send(move |s, _| s.finish_start_triage(queue));
                    ControlFlow::Continue(())
                }
                ReadCmd::TriageBody { item } => {
                    let earlier: Vec<_> = store
                        .thread(&item.meta.thread)
                        .unwrap_or_default()
                        .into_iter()
                        .filter(|m| m.id != item.meta.id && m.date <= item.meta.date)
                        .collect();
                    let raw = store.body(&item.meta.id).ok().flatten();
                    let body = match raw.as_deref() {
                        Some(bytes) => Body { earlier, ..crate::state::render_body(&item.meta.id, bytes) },
                        None => Body { id: Some(item.meta.id.clone()), earlier, ..Body::default() },
                    };
                    let needs_fetch = raw.is_none();
                    sink.send(move |s, _| {
                        if s.triage.as_ref().and_then(|t| t.current()).is_some_and(|cur| cur.meta.id == item.meta.id) {
                            s.body = body;
                            if needs_fetch && let Some(account) = s.account(&item.meta.account).cloned() {
                                crate::worker::load_body(account, item.meta);
                            }
                        }
                    });
                    ControlFlow::Continue(())
                }
                ReadCmd::UnsubscribeHeaders { item, sender } => {
                    let info = store.body(&item.meta.id).ok().flatten().map(|raw| crate::unsubscribe::parse_headers(&raw));
                    sink.send(move |s, tx| s.apply_unsubscribe_info(&item, sender, info, tx));
                    ControlFlow::Continue(())
                }
            });
        }

        // 2. Serialized worker write thread for UI-initiated mail actions, snoozes, and undos.
        {
            let throttle = counts_throttle;
            let ui_write_seq_bg = ui_write_seq;
            let mut store = writer;
            let mut pending_ops: HashMap<u64, Vec<i64>> = HashMap::new();
            let _ = rune::task::serve("penmail-store-writer", write_rx, move |cmd| match cmd {
                #[cfg(test)]
                WriteCmd::Shutdown => ControlFlow::Break(()),
                WriteCmd::ApplyAction { token, write_seq, msg_id, action, now, what } => {
                    stats.writes_run.fetch_add(1, Ordering::Relaxed);
                    match store.apply_action(&msg_id, &action, now) {
                        Ok(op) => {
                            pending_ops.insert(token, vec![op]);
                            if pending_ops.len() > 128 {
                                pending_ops.clear();
                                pending_ops.insert(token, vec![op]);
                            }
                            if let Ok(mut t) = throttle.lock() {
                                t.note_write();
                            }
                            crate::worker::kick_ops();
                            let latest = ui_write_seq_bg.load(Ordering::Acquire);
                            let reconcile = write_seq == latest;
                            sink.send(move |s, _| {
                                s.resolve_pending_undo_op(token, op, what);
                                if reconcile {
                                    s.request_snapshot_with_write_seq(Scope::LIST_AND_COUNTS, write_seq);
                                }
                            });
                        }
                        Err(e) => {
                            let err = format!("Couldn't do that: {e}");
                            sink.send(move |s, _| {
                                s.drop_pending_undo(token);
                                s.notice = Some((err, true));
                                s.request_snapshot(Scope::LIST_AND_COUNTS);
                            });
                        }
                    }
                    ControlFlow::Continue(())
                }
                WriteCmd::ApplyBatchAction { token, write_seq, ids, action, now, what } => {
                    stats.writes_run.fetch_add(1, Ordering::Relaxed);
                    match store.apply_batch_action(&ids, &action, now) {
                        Ok(ops) => {
                            pending_ops.insert(token, ops.clone());
                            if let Ok(mut t) = throttle.lock() {
                                t.note_write();
                            }
                            crate::worker::kick_ops();
                            let latest = ui_write_seq_bg.load(Ordering::Acquire);
                            let reconcile = write_seq == latest;
                            sink.send(move |s, _| {
                                s.resolve_pending_undo_batch(token, ops, what);
                                if reconcile {
                                    s.request_snapshot_with_write_seq(Scope::LIST_AND_COUNTS, write_seq);
                                }
                            });
                        }
                        Err(e) => {
                            let err = format!("Couldn't apply batch action: {e}");
                            sink.send(move |s, _| {
                                s.drop_pending_undo(token);
                                s.notice = Some((err, true));
                                s.request_snapshot(Scope::LIST_AND_COUNTS);
                            });
                        }
                    }
                    ControlFlow::Continue(())
                }
                WriteCmd::Snooze { write_seq, msg_id, until, now } => {
                    stats.writes_run.fetch_add(1, Ordering::Relaxed);
                    match store.snooze(&msg_id, until, now) {
                        Ok(()) => {
                            if let Ok(mut t) = throttle.lock() {
                                t.note_write();
                            }
                            crate::worker::kick_snoozes();
                            crate::sync::kick();
                            let latest = ui_write_seq_bg.load(Ordering::Acquire);
                            if write_seq == latest {
                                sink.send(move |s, _| {
                                    s.request_snapshot_with_write_seq(Scope::LIST_AND_COUNTS, write_seq);
                                });
                            }
                        }
                        Err(e) => {
                            let err = format!("Couldn't snooze: {e}");
                            sink.send(move |s, _| {
                                s.notice = Some((err, true));
                                s.request_snapshot(Scope::LIST_AND_COUNTS);
                            });
                        }
                    }
                    ControlFlow::Continue(())
                }
                WriteCmd::SnoozeBatch { write_seq, ids, until, now } => {
                    stats.writes_run.fetch_add(1, Ordering::Relaxed);
                    match store.snooze_batch(&ids, until, now) {
                        Ok(_) => {
                            if let Ok(mut t) = throttle.lock() {
                                t.note_write();
                            }
                            crate::worker::kick_snoozes();
                            crate::sync::kick();
                            let latest = ui_write_seq_bg.load(Ordering::Acquire);
                            if write_seq == latest {
                                sink.send(move |s, _| {
                                    s.request_snapshot_with_write_seq(Scope::LIST_AND_COUNTS, write_seq);
                                });
                            }
                        }
                        Err(e) => {
                            let err = format!("Couldn't snooze selection: {e}");
                            sink.send(move |s, _| {
                                s.notice = Some((err, true));
                                s.request_snapshot(Scope::LIST_AND_COUNTS);
                            });
                        }
                    }
                    ControlFlow::Continue(())
                }
                WriteCmd::Unsnooze { write_seq, msg_id, keep_selected, is_undo } => {
                    stats.writes_run.fetch_add(1, Ordering::Relaxed);
                    match store.unsnooze(&msg_id) {
                        Ok(changed) => {
                            if changed && let Ok(mut t) = throttle.lock() {
                                t.note_write();
                            }
                            crate::sync::kick();
                            sink.send(move |s, _| {
                                if !is_undo && !changed {
                                    s.notice = Some(("That conversation isn't snoozed".into(), false));
                                }
                                s.request_snapshot_keep(Scope::ALL, keep_selected, write_seq);
                            });
                        }
                        Err(e) => {
                            let err = format!("Couldn't unsnooze: {e}");
                            sink.send(move |s, _| {
                                s.notice = Some((err, true));
                                s.request_snapshot(Scope::LIST_AND_COUNTS);
                            });
                        }
                    }
                    ControlFlow::Continue(())
                }
                WriteCmd::UnsnoozeBatch { write_seq, ids } => {
                    stats.writes_run.fetch_add(1, Ordering::Relaxed);
                    match store.unsnooze_batch(&ids) {
                        Ok(_) => {
                            if let Ok(mut t) = throttle.lock() {
                                t.note_write();
                            }
                            crate::sync::kick();
                            sink.send(move |s, _| {
                                s.request_snapshot_with_write_seq(Scope::ALL, write_seq);
                            });
                        }
                        Err(e) => {
                            let err = format!("Couldn't unsnooze selection: {e}");
                            sink.send(move |s, _| {
                                s.notice = Some((err, true));
                                s.request_snapshot(Scope::LIST_AND_COUNTS);
                            });
                        }
                    }
                    ControlFlow::Continue(())
                }
                WriteCmd::UndoOp { write_seq, op, now } => {
                    stats.writes_run.fetch_add(1, Ordering::Relaxed);
                    let message = store.op(op).ok().flatten().map(|o| o.message);
                    match store.undo_op(op, now) {
                        Ok(_) => {
                            if let Ok(mut t) = throttle.lock() {
                                t.note_write();
                            }
                            crate::worker::kick_ops();
                            sink.send(move |s, _| s.request_snapshot_keep(Scope::ALL, message, write_seq));
                        }
                        Err(e) => {
                            let err = format!("Couldn't undo: {e}");
                            sink.send(move |s, _| {
                                s.notice = Some((err, true));
                                s.request_snapshot(Scope::LIST_AND_COUNTS);
                            });
                        }
                    }
                    ControlFlow::Continue(())
                }
                WriteCmd::UndoPendingOp { write_seq, token, now } => {
                    stats.writes_run.fetch_add(1, Ordering::Relaxed);
                    if let Some(ops) = pending_ops.remove(&token)
                        && let Some(&op) = ops.first()
                    {
                        let message = store.op(op).ok().flatten().map(|o| o.message);
                        match store.undo_op(op, now) {
                            Ok(_) => {
                                if let Ok(mut t) = throttle.lock() {
                                    t.note_write();
                                }
                                crate::worker::kick_ops();
                                sink.send(move |s, _| s.request_snapshot_keep(Scope::ALL, message, write_seq));
                            }
                            Err(e) => {
                                let err = format!("Couldn't undo: {e}");
                                sink.send(move |s, _| {
                                    s.notice = Some((err, true));
                                    s.request_snapshot(Scope::LIST_AND_COUNTS);
                                });
                            }
                        }
                    }
                    ControlFlow::Continue(())
                }
                WriteCmd::UndoBatchOps { write_seq, ops, now } => {
                    stats.writes_run.fetch_add(1, Ordering::Relaxed);
                    for op in ops.into_iter().rev() {
                        let _ = store.undo_op(op, now);
                    }
                    if let Ok(mut t) = throttle.lock() {
                        t.note_write();
                    }
                    crate::worker::kick_ops();
                    sink.send(move |s, _| s.request_snapshot_with_write_seq(Scope::ALL, write_seq));
                    ControlFlow::Continue(())
                }
                WriteCmd::UndoPendingBatch { write_seq, token, now } => {
                    stats.writes_run.fetch_add(1, Ordering::Relaxed);
                    if let Some(ops) = pending_ops.remove(&token) {
                        for op in ops.into_iter().rev() {
                            let _ = store.undo_op(op, now);
                        }
                        if let Ok(mut t) = throttle.lock() {
                            t.note_write();
                        }
                        crate::worker::kick_ops();
                        sink.send(move |s, _| s.request_snapshot_with_write_seq(Scope::ALL, write_seq));
                    }
                    ControlFlow::Continue(())
                }
            });
        }

        Some(svc)
    }

    /// Signals that a write occurred on a worker connection so the next counts snapshot runs
    /// (subject to the 1 s rate limit).
    pub fn notify_write(&self) {
        if let Ok(mut t) = self.counts_throttle.lock() {
            t.note_write();
        }
    }

    pub fn next_list_seq(&self) -> u64 {
        self.list_seq.fetch_add(1, Ordering::AcqRel) + 1
    }

    pub fn begin_ui_write(&self) -> u64 {
        self.ui_write_seq.fetch_add(1, Ordering::AcqRel) + 1
    }

    pub fn current_ui_write_seq(&self) -> u64 {
        self.ui_write_seq.load(Ordering::Acquire)
    }

    pub fn next_undo_token(&self) -> u64 {
        self.undo_token.fetch_add(1, Ordering::AcqRel) + 1
    }

    /// Queues a coalesced snapshot request on the store service thread.
    pub fn request_snapshot(&self, req: SnapshotRequest) {
        let should_wake = if let Ok(mut slot) = self.pending_snapshot.lock() {
            let was_empty = slot.is_none();
            *slot = Some(match slot.take() {
                Some(prev) => SnapshotRequest::merge(prev, req),
                None => req,
            });
            was_empty
        } else {
            false
        };
        if should_wake {
            let _ = self.read_tx.send(ReadCmd::DrainSnapshot);
        }
    }

    /// Runs a search query synchronously on the store service thread (called from a `rune::Latest`
    /// background worker thread, NEVER on the main thread). Never triggers counts.
    pub fn search_blocking(&self, req: SearchRequest) -> Option<SearchOutput> {
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        self.read_tx.send(ReadCmd::Search { req, reply: reply_tx }).ok()?;
        reply_rx.recv().ok()
    }

    pub fn request_earlier_body(&self, id: MessageId) {
        let _ = self.read_tx.send(ReadCmd::EarlierBody { id });
    }

    pub fn request_attachment_or_fetch(&self, account: Account, meta: MessageMeta, att: Attachment) {
        let _ = self.read_tx.send(ReadCmd::AttachmentOrFetch { account, meta, att });
    }

    pub fn request_onboarding_refresh(&self, account_ids: Vec<AccountId>, zero_visible: bool, now: i64, offset: time::UtcOffset) {
        let _ = self.read_tx.send(ReadCmd::OnboardingRefresh { account_ids, zero_visible, now, offset });
    }

    pub fn request_failed_draft(&self) {
        let _ = self.read_tx.send(ReadCmd::FailedDraft);
    }

    pub fn request_triage_queue(&self) {
        let _ = self.read_tx.send(ReadCmd::TriageQueue);
    }

    pub fn request_triage_body(&self, item: ListItem) {
        let _ = self.read_tx.send(ReadCmd::TriageBody { item });
    }

    pub fn request_unsubscribe_headers(&self, item: ListItem, sender: String) {
        let _ = self.read_tx.send(ReadCmd::UnsubscribeHeaders { item, sender });
    }

    pub fn send_write(&self, cmd: WriteCmd) {
        let _ = self.write_tx.send(cmd);
    }

    #[allow(dead_code)]
    pub fn stats(&self) -> &ServiceStats {
        &self.stats
    }

    #[cfg(test)]
    pub fn shutdown(&self) {
        let _ = self.read_tx.send(ReadCmd::Shutdown);
        let _ = self.write_tx.send(WriteCmd::Shutdown);
    }
}

fn schedule_trailing_counts(read_tx: mpsc::Sender<ReadCmd>, wait: Duration) {
    let _ = rune::task::spawn_after("penmail-counts-defer", wait, move || {
        let _ = read_tx.send(ReadCmd::TrailingCounts);
    });
}

/// Runs a search query on `store` without touching counts.
pub fn execute_search(store: &Store, req: &SearchRequest) -> SearchOutput {
    let t0 = Instant::now();
    let parsed = pm_store::query::parse(&req.query);
    let mut hits = store.search_query_at(&parsed, req.now, 500).unwrap_or_default();
    let hit_limit = hits.len() >= 500;
    if req.sort == SearchSort::Oldest {
        hits.reverse();
    }
    let did_you_mean = if hits.is_empty() { store.did_you_mean(&req.query, req.now).ok().flatten() } else { None };
    if !req.account_filter.is_empty() {
        hits.retain(|it| req.account_filter.contains(&it.meta.account));
    }
    // Avoid a second FTS scan when all matches already fit inside the 500-row limit.
    let folder_total = if hit_limit { store.count_search_at(&parsed, req.now, &req.account_filter).ok() } else { Some(hits.len()) };
    let facets = crate::search::compute_facets(&req.query, &hits, None, &req.accounts, req.now, &req.search_ui);
    let elapsed_ms = t0.elapsed().as_millis().max(1) as u32;
    SearchOutput {
        query: req.query.clone(),
        sort: req.sort,
        account_filter: req.account_filter.clone(),
        scope_account: req.search_ui.scope_account.clone(),
        inbox_only: req.search_ui.inbox_only,
        hits,
        folder_total,
        elapsed_ms,
        did_you_mean,
        facets,
    }
}

fn execute_snapshot(
    store: &Store,
    req: &SnapshotRequest,
    throttle: &Arc<Mutex<CountsThrottle>>,
    read_tx: &mpsc::Sender<ReadCmd>,
    stats: &ServiceStats,
) -> SnapshotPayload {
    stats.snapshots_run.fetch_add(1, Ordering::Relaxed);

    // 1. Counts (only after writes, at most once per second).
    let counts = if req.scope.counts {
        let decision = throttle.lock().ok().map(|mut t| t.check(Instant::now()));
        match decision {
            Some(CountsDecision::RunNow) => {
                stats.counts_runs.fetch_add(1, Ordering::Relaxed);
                Some(CountsSnapshot::load(store))
            }
            Some(CountsDecision::Defer(wait)) => {
                schedule_trailing_counts(read_tx.clone(), wait);
                None
            }
            _ => None,
        }
    } else {
        None
    };

    // 2. Active folder list.
    let list = if req.scope.list {
        stats.list_runs.fetch_add(1, Ordering::Relaxed);
        let mut merged_info = HashMap::new();
        let mut snoozed_until = HashMap::new();
        let mut search_meta = None;
        let mut search_hit_limit = false;
        let accounts_for_search = counts.as_ref().map(|c| c.accounts.as_slice()).unwrap_or(&req.accounts_for_search);

        let mut items = match &req.folder {
            Folder::Search(q) => {
                let t0 = Instant::now();
                let parsed = pm_store::query::parse(q);
                let mut hits = store.search_query_at(&parsed, req.now, 500).unwrap_or_default();
                search_hit_limit = hits.len() >= 500;
                if req.search_sort == SearchSort::Oldest {
                    hits.reverse();
                }
                let elapsed_ms = t0.elapsed().as_millis().max(1) as u32;
                let did_you_mean = if hits.is_empty() { store.did_you_mean(q, req.now).ok().flatten() } else { None };
                if !req.account_filter.is_empty() {
                    hits.retain(|it| req.account_filter.contains(&it.meta.account));
                }
                let facets = crate::search::compute_facets(q, &hits, None, accounts_for_search, req.now, &req.search_ui_for_search);
                search_meta = Some(SearchListMeta { elapsed_ms, did_you_mean, facets });
                hits
            }
            Folder::Snoozed => {
                let entries = store.list_snoozed(500).unwrap_or_default();
                let mut items = Vec::with_capacity(entries.len());
                for e in entries {
                    snoozed_until.insert(e.item.meta.id.clone(), e.until);
                    items.push(e.item);
                }
                items
            }
            Folder::SmartView(SmartView::FollowUps) => Vec::new(),
            f if req.merged_mode && matches!(f, Folder::AllInboxes) => {
                let merged = store.list_merged(&f.filter(), 500).unwrap_or_default();
                let mut items = Vec::with_capacity(merged.len());
                for c in merged {
                    let id = c.item.meta.id.clone();
                    items.push(c.item.clone());
                    merged_info.insert(id, c);
                }
                items
            }
            f => store.list(&f.filter(), 500).unwrap_or_default(),
        };

        let all_inboxes_allowed: Option<Vec<AccountId>> = if req.folder == Folder::AllInboxes && !req.excluded_all_inboxes_keys.is_empty() {
            let fallback_accounts;
            let active_accounts = if accounts_for_search.is_empty() {
                fallback_accounts = store.accounts().unwrap_or_default();
                fallback_accounts.as_slice()
            } else {
                accounts_for_search
            };
            let allowed: Vec<AccountId> = active_accounts
                .iter()
                .filter(|a| !req.excluded_all_inboxes_keys.contains(&crate::rules::mailbox_key(a)))
                .map(|a| a.id.clone())
                .collect();
            if allowed.len() < active_accounts.len() {
                let allowed_set: HashSet<&AccountId> = allowed.iter().collect();
                items.retain(|it| allowed_set.contains(&it.meta.account));
                Some(allowed)
            } else {
                None
            }
        } else {
            None
        };

        let folder_total = match &req.folder {
            Folder::Search(q) => {
                if search_hit_limit {
                    let parsed = pm_store::query::parse(q);
                    store.count_search_at(&parsed, req.now, &req.account_filter).ok()
                } else {
                    Some(items.len())
                }
            }
            Folder::SmartView(SmartView::FollowUps) | Folder::Outbox => None,
            Folder::AllInboxes if all_inboxes_allowed.is_some() => {
                let accounts = all_inboxes_allowed.unwrap_or_default();
                if accounts.is_empty() {
                    Some(0)
                } else {
                    store.count_list(&Folder::AllInboxes.filter(), &ListSubfilter { accounts, ..Default::default() }).ok()
                }
            }
            f => store.count_list(&f.filter(), &ListSubfilter::default()).ok(),
        };

        let outbox_override =
            if counts.is_none() && req.folder == Folder::Outbox { Some(store.outbox_drafts().unwrap_or_default()) } else { None };
        let follow_ups_override = if counts.is_none() && req.folder == Folder::SmartView(SmartView::FollowUps) {
            Some(store.follow_ups().unwrap_or_default())
        } else {
            None
        };

        Some(ListSnapshot {
            folder: req.folder.clone(),
            list_seq: req.list_seq,
            ui_write_seq: req.ui_write_seq,
            items,
            merged_info,
            snoozed_until,
            folder_total,
            search_meta,
            keep_selected: req.keep_selected.clone(),
            track_arrivals: req.track_arrivals,
            arrivals_before: req.arrivals_before.clone(),
            outbox_override,
            follow_ups_override,
        })
    } else {
        None
    };

    // 3. Selected message body (for the newly resolved selection or the explicitly requested item).
    let (body, clear_body) = if req.scope.body {
        let (target, is_cross) = if let Some(l) = &list {
            let picked =
                l.keep_selected.as_ref().and_then(|id| l.items.iter().find(|i| &i.meta.id == id)).or_else(|| l.items.first()).cloned();
            let cross = picked
                .as_ref()
                .is_some_and(|it| req.merged_mode && l.merged_info.get(&it.meta.id).is_some_and(MergedConversation::is_cross_account));
            (picked, cross)
        } else {
            (req.selected_item.clone(), req.selected_is_cross_account)
        };
        match target {
            Some(item) => {
                if !req.force_body && req.loaded_body_id.as_ref() == Some(&item.meta.id) {
                    (None, false)
                } else {
                    stats.body_runs.fetch_add(1, Ordering::Relaxed);
                    let own: Vec<String> = if let Some(c) = &counts {
                        c.accounts.iter().flat_map(|a| std::iter::once(a.email.clone()).chain(a.aliases.iter().cloned())).collect()
                    } else {
                        req.own_emails.clone()
                    };
                    let prepared =
                        PreparedReaderBody::load(store, &item, None, &own, req.now, req.offset, &req.remote_images_loaded, is_cross);
                    (Some(prepared), false)
                }
            }
            None => (None, true),
        }
    } else {
        (None, false)
    };

    SnapshotPayload { counts, list, body, clear_body, body_for_write_seq: req.ui_write_seq }
}

/// Convenience helper invoked from `rune::Latest`'s background worker thread for live search.
pub fn run_search_blocking(req: SearchRequest) -> Option<SearchOutput> {
    let svc = crate::worker::store_service()?;
    svc.search_blocking(req)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use std::sync::atomic::AtomicUsize;

    use pm_core::{Address, Flags, Mailbox, MailboxId, MailboxRole, ProviderKind, ThreadId};

    use super::*;

    struct TestDir(PathBuf);

    impl TestDir {
        fn new(tag: &str) -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!("penmail-w3-{tag}-{}-{n}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn path(&self) -> &std::path::Path {
            &self.0
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn seed_test_store(dir: &std::path::Path, key: StoreKey, count: u32) -> (Account, MailboxId) {
        let mut store = Store::open(dir, key).unwrap();
        let acct = Account {
            id: AccountId::new("acct-w3"),
            provider: ProviderKind::Imap,
            email: "alex@northwind.example".into(),
            display_name: Some("Alex Rivera".into()),
            color: 0,
            imap: None,
            aliases: vec!["billing@northwind.example".into()],
            parent: None,
            send_mode: pm_core::SendMode::Unknown,
        };
        store.upsert_account(&acct).unwrap();
        let inbox = Mailbox {
            id: MailboxId::for_remote(&acct.id, "INBOX"),
            account: acct.id.clone(),
            remote_name: "INBOX".into(),
            name: "INBOX".into(),
            role: MailboxRole::Inbox,
            uid_validity: Some(1),
            unread: count,
            total: count,
        };
        let archive = Mailbox {
            id: MailboxId::for_remote(&acct.id, "Archive"),
            account: acct.id.clone(),
            remote_name: "Archive".into(),
            name: "Archive".into(),
            role: MailboxRole::Archive,
            uid_validity: Some(1),
            unread: 0,
            total: 0,
        };
        store.upsert_mailbox(&inbox).unwrap();
        store.upsert_mailbox(&archive).unwrap();
        store
            .upsert_identity(&Identity {
                id: 0,
                account: acct.id.clone(),
                email: "billing@northwind.example".into(),
                name: Some("Northwind Billing".into()),
                signature: None,
                is_default: false,
            })
            .unwrap();

        let mut msgs = Vec::with_capacity(count as usize);
        for i in 1..=count {
            let subject = if i % 5 == 0 { format!("Invoice #{i} due Friday") } else { format!("Weekly update #{i}") };
            let id = MessageId::imap(&inbox.id, 1, i);
            let flags = Flags { flagged: i == 2, ..Flags::default() };
            msgs.push(MessageMeta {
                id: id.clone(),
                account: acct.id.clone(),
                mailbox: inbox.id.clone(),
                uid: i,
                remote_id: None,
                thread: ThreadId::new(id.as_str()),
                message_id: Some(format!("<msg-{i}@northwind.example>")),
                in_reply_to: None,
                references: Vec::new(),
                from: Some(Address::new(Some("Jordan Lee"), "jordan@lakeside.example")),
                to: vec![Address::new(Some("Northwind Billing"), "billing@northwind.example")],
                cc: Vec::new(),
                subject,
                snippet: format!("Body preview for message {i}"),
                date: 1_700_000_000 + i64::from(i) * 60,
                flags,
                size: 512,
                has_attachments: false,
            });
        }
        store.upsert_messages(&mut msgs).unwrap();
        for i in 1..=count.min(10) {
            let id = MessageId::imap(&inbox.id, 1, i);
            let raw = format!(
                "From: Jordan Lee <jordan@lakeside.example>\r\nTo: billing@northwind.example\r\nSubject: Msg {i}\r\n\r\nFull body for message {i}."
            );
            store.put_body(&id, raw.as_bytes(), &format!("Full body for message {i}.")).unwrap();
        }
        (acct, inbox.id)
    }

    fn drain_until(
        rx: &mpsc::Receiver<UiCallback>,
        state: &mut AppState,
        timeout: Duration,
        mut done: impl FnMut(&AppState) -> bool,
    ) -> bool {
        let deadline = Instant::now() + timeout;
        let mut tx = rune::Tx::default();
        while !done(state) {
            let Some(rem) = deadline.checked_duration_since(Instant::now()) else { return false };
            match rx.recv_timeout(rem.min(Duration::from_millis(50))) {
                Ok(cb) => cb(state, &mut tx),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return done(state),
            }
        }
        true
    }

    #[test]
    fn counts_throttle_runs_only_after_writes_and_at_most_once_per_second() {
        let mut t = CountsThrottle::new(Duration::from_secs(1));
        let t0 = Instant::now();

        // Initial load always runs once.
        assert_eq!(t.check(t0), CountsDecision::RunNow);
        // Without a write, repeated requests skip even after 10 seconds.
        assert_eq!(t.check(t0 + Duration::from_secs(10)), CountsDecision::Skip);

        // After a write inside the 1 s window, the first request schedules a trailing defer.
        t.note_write();
        assert_eq!(t.check(t0 + Duration::from_millis(200)), CountsDecision::Defer(Duration::from_millis(800)));
        // Another write/check inside the same window does not arm a second timer.
        t.note_write();
        assert_eq!(t.check(t0 + Duration::from_millis(400)), CountsDecision::Skip);
        // Early OS wakeup on trailing timer re-arms for remaining time rather than dropping.
        assert_eq!(t.check_trailing(t0 + Duration::from_millis(990)), CountsDecision::Defer(Duration::from_millis(10)));

        // Once the 1 s window elapses, counts run once and reset the cooldown.
        assert_eq!(t.check_trailing(t0 + Duration::from_millis(1000)), CountsDecision::RunNow);
        assert_eq!(t.check(t0 + Duration::from_millis(2000)), CountsDecision::Skip);
    }

    #[test]
    fn store_service_snapshot_scopes_and_counts_rate_limit() {
        let tmp = TestDir::new("scopes");
        let key = StoreKey::generate().unwrap();
        seed_test_store(tmp.path(), key.clone(), 10);

        let (cb_tx, cb_rx) = mpsc::channel::<UiCallback>();
        let sink = UiSink::from_fn(move |cb| {
            let _ = cb_tx.send(cb);
        });
        let svc = StoreService::start_with_interval(tmp.path().to_path_buf(), key, sink, Duration::from_millis(400)).unwrap();

        let mut state = AppState::new();
        state.clock_now = Some(1_700_010_000);
        state.test_store_service = Some(svc.clone());

        // 1. Initial full snapshot loads accounts, identities, mailboxes, counts, list, and body.
        state.request_snapshot(Scope::ALL);
        assert!(drain_until(&cb_rx, &mut state, Duration::from_secs(2), |s| s.items.len() == 10 && s.body.id.is_some()));
        assert_eq!(svc.stats().counts_runs.load(Ordering::Relaxed), 1);
        assert_eq!(svc.stats().list_runs.load(Ordering::Relaxed), 1);
        assert_eq!(svc.stats().body_runs.load(Ordering::Relaxed), 1);
        assert_eq!(state.unread, 10);
        assert_eq!(state.inbox.starred_count, 1);

        // Cached sender_choices + reply_identity work with zero SQL.
        let choices = state.sender_choices();
        assert!(choices.iter().any(|c| c.address.email == "billing@northwind.example"));
        state.open_answer(pm_core::DraftKind::Reply);
        assert_eq!(state.compose.as_ref().and_then(|c| c.choice()).map(|c| c.address.email.as_str()), Some("billing@northwind.example"));
        state.compose = None;

        // 2. Selecting another row only loads Scope::BODY (0 list runs, 0 counts runs).
        let before_list = svc.stats().list_runs.load(Ordering::Relaxed);
        let before_counts = svc.stats().counts_runs.load(Ordering::Relaxed);
        let target_id = state.items[1].meta.id.clone();
        state.select(1);
        assert!(drain_until(&cb_rx, &mut state, Duration::from_secs(2), |s| s.body.id.as_ref() == Some(&target_id)));
        assert_eq!(svc.stats().list_runs.load(Ordering::Relaxed), before_list);
        assert_eq!(svc.stats().counts_runs.load(Ordering::Relaxed), before_counts);

        // 3. Switching folder uses Scope::LIST_AND_BODY (0 counts runs).
        state.set_folder(Folder::Starred);
        assert!(drain_until(&cb_rx, &mut state, Duration::from_secs(2), |s| s.items.len() == 1));
        assert_eq!(svc.stats().counts_runs.load(Ordering::Relaxed), before_counts);

        // 4. Requesting Scope::ALL with no write skips counts.
        let target_snaps = svc.stats().snapshots_run.load(Ordering::Relaxed) + 1;
        state.request_snapshot(Scope::ALL);
        assert!(drain_until(&cb_rx, &mut state, Duration::from_secs(2), |_| {
            svc.stats().snapshots_run.load(Ordering::Relaxed) >= target_snaps
        }));
        assert_eq!(svc.stats().counts_runs.load(Ordering::Relaxed), before_counts);

        // 5. Two writes within the cooldown window trigger one trailing counts refresh after cooldown.
        svc.notify_write();
        state.request_snapshot(Scope::COUNTS);
        svc.notify_write();
        state.request_snapshot(Scope::COUNTS);
        assert!(drain_until(&cb_rx, &mut state, Duration::from_secs(2), |_| {
            svc.stats().counts_runs.load(Ordering::Relaxed) > before_counts
        }));
        assert_eq!(svc.stats().counts_runs.load(Ordering::Relaxed), before_counts + 1);

        svc.shutdown();
    }

    #[test]
    fn debounced_search_through_latest_never_triggers_counts() {
        let tmp = TestDir::new("search");
        let key = StoreKey::generate().unwrap();
        seed_test_store(tmp.path(), key.clone(), 25);

        let (cb_tx, cb_rx) = mpsc::channel::<UiCallback>();
        let sink = UiSink::from_fn(move |cb| {
            let _ = cb_tx.send(cb);
        });
        let svc = StoreService::start(tmp.path().to_path_buf(), key, sink).unwrap();

        let (wake_tx, wake_rx) = mpsc::channel::<()>();
        let mut state = AppState::new();
        state.clock_now = Some(1_700_010_000);
        state.test_store_service = Some(svc.clone());
        state.search_latest.set_waker(Arc::new(move || {
            let _ = wake_tx.send(());
        }));

        // Initial load so accounts are populated.
        state.request_snapshot(Scope::ALL);
        assert!(drain_until(&cb_rx, &mut state, Duration::from_secs(2), |s| s.items.len() == 25));
        let counts_before = svc.stats().counts_runs.load(Ordering::Relaxed);

        // Type a 7-letter query faster than the 120 ms debounce: each keystroke must return fast
        // without blocking on SQL, and only the final query should execute.
        let query = "invoice";
        for n in 1..=query.len() {
            state.search = rune::TextEdit::new(&query[..n]);
            let t0 = Instant::now();
            state.run_search();
            assert!(t0.elapsed() < Duration::from_millis(8), "keystroke {n} stalled main thread: {:?}", t0.elapsed());
            if n < query.len() {
                std::thread::sleep(Duration::from_millis(12));
            }
        }
        let last_key = Instant::now();

        // Wait for the debounced Latest waker to fire, then drain results via poll_search_results().
        wake_rx.recv_timeout(Duration::from_secs(2)).expect("debounced search should land");
        assert!(state.poll_search_results());
        let elapsed = last_key.elapsed();
        assert!(elapsed >= Duration::from_millis(100), "search should have debounced 120 ms, elapsed={elapsed:?}");
        assert_eq!(state.items.len(), 5, "expected 5 invoice hits out of 25 messages");
        assert_eq!(svc.stats().search_runs.load(Ordering::Relaxed), 1, "intermediate prefixes must be debounced away");
        assert_eq!(svc.stats().counts_runs.load(Ordering::Relaxed), counts_before, "search keystrokes must never trigger counts");

        svc.shutdown();
    }

    #[test]
    fn optimistic_archive_and_rapid_undo_through_worker_write_queue() {
        let tmp = TestDir::new("archive");
        let key = StoreKey::generate().unwrap();
        seed_test_store(tmp.path(), key.clone(), 5);

        let (cb_tx, cb_rx) = mpsc::channel::<UiCallback>();
        let sink = UiSink::from_fn(move |cb| {
            let _ = cb_tx.send(cb);
        });
        let svc = StoreService::start(tmp.path().to_path_buf(), key.clone(), sink).unwrap();

        let mut state = AppState::new();
        state.clock_now = Some(1_700_010_000);
        state.test_store_service = Some(svc.clone());

        state.request_snapshot(Scope::ALL);
        assert!(drain_until(&cb_rx, &mut state, Duration::from_secs(2), |s| s.items.len() == 5));
        let first_id = state.items[0].meta.id.clone();

        // Archive (E): immediate optimistic UI removal (< 8 ms), zero SQL on main thread.
        let t0 = Instant::now();
        state.archive();
        assert!(t0.elapsed() < Duration::from_millis(8), "archive stalled main thread: {:?}", t0.elapsed());
        assert_eq!(state.items.len(), 4);
        assert!(matches!(state.undo.last(), Some(crate::state::Undo::PendingOp { .. })));

        // Immediately undo (z) before PendingOp even resolves: FIFO queue runs ApplyAction then UndoPendingOp.
        assert!(state.undo_last());
        assert!(drain_until(&cb_rx, &mut state, Duration::from_secs(2), |s| {
            s.items.len() == 5 && s.items.iter().any(|it| it.meta.id == first_id)
        }));

        // Verify the underlying encrypted SQLite store also has all 5 inbox messages restored.
        let verify = Store::open(tmp.path(), key).unwrap();
        assert_eq!(verify.list(&ListFilter::AllInboxes, 50).unwrap().len(), 5);
        svc.shutdown();
    }

    #[test]
    fn rapid_consecutive_archives_converge_without_resurrecting_rows() {
        let tmp = TestDir::new("rapid-archive");
        let key = StoreKey::generate().unwrap();
        seed_test_store(tmp.path(), key.clone(), 5);

        let (cb_tx, cb_rx) = mpsc::channel::<UiCallback>();
        let sink = UiSink::from_fn(move |cb| {
            let _ = cb_tx.send(cb);
        });
        let svc = StoreService::start(tmp.path().to_path_buf(), key.clone(), sink).unwrap();

        let mut state = AppState::new();
        state.clock_now = Some(1_700_010_000);
        state.test_store_service = Some(svc.clone());
        state.request_snapshot(Scope::ALL);
        assert!(drain_until(&cb_rx, &mut state, Duration::from_secs(2), |s| s.items.len() == 5));

        // Archive 3 messages rapidly before draining any callbacks.
        state.archive();
        state.archive();
        state.archive();
        assert_eq!(state.items.len(), 2);

        // Drain callbacks: intermediate writes must never resurrect optimistically archived rows.
        assert!(drain_until(&cb_rx, &mut state, Duration::from_secs(2), |s| {
            assert!(s.items.len() <= 2, "intermediate snapshot resurrected archived rows: {}", s.items.len());
            svc.stats().writes_run.load(Ordering::Relaxed) == 3 && s.undo.iter().all(|u| matches!(u, crate::state::Undo::Op { .. }))
        }));
        let verify = Store::open(tmp.path(), key).unwrap();
        assert_eq!(verify.list(&ListFilter::AllInboxes, 50).unwrap().len(), 2);
        svc.shutdown();
    }

    #[test]
    fn service_runs_all_sql_off_calling_thread() {
        let tmp = TestDir::new("off-thread");
        let key = StoreKey::generate().unwrap();
        seed_test_store(tmp.path(), key.clone(), 4);

        let caller_tid = std::thread::current().id();
        let (cb_tx, cb_rx) = mpsc::channel::<(std::thread::ThreadId, Option<String>, UiCallback)>();
        let sink = UiSink::from_fn(move |cb| {
            let tid = std::thread::current().id();
            let name = std::thread::current().name().map(str::to_owned);
            let _ = cb_tx.send((tid, name, cb));
        });
        let svc = StoreService::start(tmp.path().to_path_buf(), key, sink).unwrap();

        let mut state = AppState::new();
        state.clock_now = Some(1_700_010_000);
        state.test_store_service = Some(svc.clone());
        state.request_snapshot(Scope::ALL);

        let (read_tid, read_name, cb) = cb_rx.recv_timeout(Duration::from_secs(2)).expect("reader callback");
        assert_ne!(read_tid, caller_tid, "reader must run off caller thread");
        assert_eq!(read_name.as_deref(), Some("penmail-store"));
        let mut tx = rune::Tx::default();
        cb(&mut state, &mut tx);
        assert_eq!(state.items.len(), 4);

        // Trigger a UI write and verify both reader body load and writer action run off the caller thread,
        // with the write executing on the dedicated writer thread.
        state.archive();
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut saw_writer = false;
        while !saw_writer {
            let rem = deadline.checked_duration_since(Instant::now()).expect("writer callback timed out");
            let (tid, name, cb) = cb_rx.recv_timeout(rem).expect("callback");
            assert_ne!(tid, caller_tid, "all store callbacks must originate off caller thread");
            if name.as_deref() == Some("penmail-store-writer") {
                assert_ne!(tid, read_tid, "writer and reader must be distinct threads");
                saw_writer = true;
            }
            cb(&mut state, &mut tx);
        }

        svc.shutdown();
    }

    /// 20,000-message encrypted SQLCipher acceptance benchmark (run in release mode with
    /// `cargo test --release -p penmail bench_20k_encrypted_search_and_archive -- --ignored --nocapture`).
    #[test]
    #[ignore]
    fn bench_20k_encrypted_search_and_archive() {
        let tmp = TestDir::new("bench-20k");
        let key = StoreKey::generate().unwrap();
        let t_seed = Instant::now();
        {
            let mut store = Store::open(tmp.path(), key.clone()).unwrap();
            let acct = Account {
                id: AccountId::new("acct-bench"),
                provider: ProviderKind::Imap,
                email: "alex@northwind.example".into(),
                display_name: Some("Alex Rivera".into()),
                color: 0,
                imap: None,
                aliases: vec![],
                parent: None,
                send_mode: pm_core::SendMode::Unknown,
            };
            store.upsert_account(&acct).unwrap();
            let inbox = Mailbox {
                id: MailboxId::for_remote(&acct.id, "INBOX"),
                account: acct.id.clone(),
                remote_name: "INBOX".into(),
                name: "INBOX".into(),
                role: MailboxRole::Inbox,
                uid_validity: Some(1),
                unread: 20_000,
                total: 20_000,
            };
            let archive = Mailbox {
                id: MailboxId::for_remote(&acct.id, "Archive"),
                account: acct.id.clone(),
                remote_name: "Archive".into(),
                name: "Archive".into(),
                role: MailboxRole::Archive,
                uid_validity: Some(1),
                unread: 0,
                total: 0,
            };
            store.upsert_mailbox(&inbox).unwrap();
            store.upsert_mailbox(&archive).unwrap();

            let mut batch = Vec::with_capacity(500);
            for i in 1..=20_000_u32 {
                let subject = if i % 40 == 0 { format!("Invoice #{i} Q4 settlement") } else { format!("Project sync thread #{i} notes") };
                let id = MessageId::imap(&inbox.id, 1, i);
                batch.push(MessageMeta {
                    id: id.clone(),
                    account: acct.id.clone(),
                    mailbox: inbox.id.clone(),
                    uid: i,
                    remote_id: None,
                    thread: ThreadId::new(id.as_str()),
                    message_id: Some(format!("<b-{i}@northwind.example>")),
                    in_reply_to: None,
                    references: Vec::new(),
                    from: Some(Address::new(Some("Jordan Lee"), "jordan@lakeside.example")),
                    to: vec![Address::new(Some("Alex Rivera"), "alex@northwind.example")],
                    cc: Vec::new(),
                    subject,
                    snippet: format!("Synthetic encrypted store message {i} for WP-3 verification."),
                    date: 1_700_000_000 + i64::from(i) * 30,
                    flags: Flags::default(),
                    size: 512,
                    has_attachments: i % 10 == 0,
                });
                if batch.len() == 500 {
                    store.upsert_messages(&mut batch).unwrap();
                    batch.clear();
                }
            }
        }
        eprintln!("[bench-20k] seeded 20,000 encrypted messages in {:?}", t_seed.elapsed());

        let (cb_tx, cb_rx) = mpsc::channel::<UiCallback>();
        let sink = UiSink::from_fn(move |cb| {
            let _ = cb_tx.send(cb);
        });
        let svc = StoreService::start(tmp.path().to_path_buf(), key, sink).unwrap();

        let (wake_tx, wake_rx) = mpsc::channel::<()>();
        crate::theme::ensure_test_fonts();
        let mut rt = rune::Runtime::new(AppState::new(), crate::ui::view, (1440.0, 900.0), rune::Env::default());
        rt.state.phase = crate::state::Phase::Inbox;
        rt.state.clock_now = Some(1_701_000_000);
        rt.state.test_store_service = Some(svc.clone());
        rt.state.search_latest.set_waker(Arc::new(move || {
            let _ = wake_tx.send(());
        }));

        // Warm initial snapshot (500 rows + counts + first body) and first frame.
        rt.state.request_snapshot(Scope::ALL);
        assert!(drain_until(&cb_rx, &mut rt.state, Duration::from_secs(5), |s| s.items.len() == 500));
        rt.frame(1.0 / 60.0);

        // 1. Archive (E) on 20k store: next frame must land within 16 ms.
        let t_arch = Instant::now();
        rt.state.archive();
        let arch_state_ms = t_arch.elapsed().as_secs_f64() * 1000.0;
        rt.frame(1.0 / 60.0);
        let arch_next_frame_ms = t_arch.elapsed().as_secs_f64() * 1000.0;
        eprintln!("[bench-20k] Archive (E): state={arch_state_ms:.3} ms, next frame landed in {arch_next_frame_ms:.3} ms (target < 16 ms)");
        assert!(arch_next_frame_ms < 16.0, "Archive next frame took {arch_next_frame_ms:.3} ms (>= 16 ms)");

        // Let the archive write settle.
        assert!(drain_until(&cb_rx, &mut rt.state, Duration::from_secs(5), |_| svc.stats().writes_run.load(Ordering::Relaxed) == 1));
        let counts_before_search = svc.stats().counts_runs.load(Ordering::Relaxed);

        // 2. Typing a 7-letter query ("invoice") on 20k store: no main-thread stall > 8 ms, results < 150 ms after last key.
        let query = "invoice";
        let mut max_key_ms = 0.0_f64;
        for n in 1..=query.len() {
            let t_k = Instant::now();
            rt.state.search = rune::TextEdit::new(&query[..n]);
            rt.state.run_search();
            rt.frame(1.0 / 60.0);
            let k_ms = t_k.elapsed().as_secs_f64() * 1000.0;
            max_key_ms = max_key_ms.max(k_ms);
            eprintln!("[bench-20k] key {n} ({:?}): main-thread + frame = {k_ms:.3} ms", &query[..n]);
            if n < query.len() {
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        let t_last_key = Instant::now();
        wake_rx.recv_timeout(Duration::from_secs(5)).expect("search results should land");
        assert!(rt.state.poll_search_results());
        let results_ms = t_last_key.elapsed().as_secs_f64() * 1000.0;
        rt.frame(1.0 / 60.0);
        let results_with_frame_ms = t_last_key.elapsed().as_secs_f64() * 1000.0;
        eprintln!(
            "[bench-20k] Search 'invoice': max key+frame={max_key_ms:.3} ms (target < 8 ms), hits={}, results landed in {results_ms:.2} ms (with frame {results_with_frame_ms:.2} ms, target < 150 ms), sql_elapsed={} ms, search_runs={}, counts_delta={}",
            rt.state.items.len(),
            rt.state.search_ui.elapsed_ms,
            svc.stats().search_runs.load(Ordering::Relaxed),
            svc.stats().counts_runs.load(Ordering::Relaxed) - counts_before_search,
        );
        assert!(max_key_ms < 8.0, "keystroke main-thread stall {max_key_ms:.3} ms (>= 8 ms)");
        assert!(results_ms < 150.0, "results landed in {results_ms:.2} ms (>= 150 ms)");
        // 500 messages matched "invoice" (every 40th of 20,000), minus #20,000 archived in step 1 = 499.
        assert_eq!(rt.state.items.len(), 499);
        assert_eq!(svc.stats().search_runs.load(Ordering::Relaxed), 1);
        assert_eq!(svc.stats().counts_runs.load(Ordering::Relaxed), counts_before_search);

        svc.shutdown();
    }

    #[test]
    fn store_key_cached_once_off_main_thread_serves_subsequent_opens() {
        use pm_crypto::keychain::{Scope as KeyScope, SecretStore};

        let secrets = pm_crypto::keychain::Memory::new();
        let cached_key = std::thread::spawn(move || {
            let k = StoreKey::load_or_create(&secrets, "default").unwrap();
            // Wipe the underlying keychain item after startup cache is filled to prove subsequent
            // reads rely on the cached key rather than touching Keychain again.
            let _ = secrets.delete("ai.pentelic.penmail.store-key", "default", KeyScope::Device);
            k
        })
        .join()
        .unwrap();

        let tmp = TestDir::new("cached-key");
        let s1 = Store::open(tmp.path(), cached_key.clone()).unwrap();
        s1.configure_service_connection().unwrap();
        drop(s1);
        let s2 = Store::open(tmp.path(), cached_key).unwrap();
        assert_eq!(s2.accounts().unwrap().len(), 0);
    }

    #[test]
    fn open_thread_from_search_preserves_target_across_async_folder_snapshot() {
        let tmp = TestDir::new("search-open-target");
        let key = StoreKey::generate().unwrap();
        seed_test_store(tmp.path(), key.clone(), 15);

        let (cb_tx, cb_rx) = mpsc::channel::<UiCallback>();
        let sink = UiSink::from_fn(move |cb| {
            let _ = cb_tx.send(cb);
        });
        let svc = StoreService::start(tmp.path().to_path_buf(), key, sink).unwrap();

        let (wake_tx, wake_rx) = mpsc::channel::<()>();
        let mut state = AppState::new();
        state.clock_now = Some(1_700_010_000);
        state.test_store_service = Some(svc.clone());
        state.search_latest.set_waker(Arc::new(move || {
            let _ = wake_tx.send(());
        }));

        state.request_snapshot(Scope::ALL);
        assert!(drain_until(&cb_rx, &mut state, Duration::from_secs(2), |s| s.items.len() == 15));

        state.search = rune::TextEdit::new("invoice");
        state.run_search();
        wake_rx.recv_timeout(Duration::from_secs(2)).expect("search should finish");
        assert!(state.poll_search_results());
        assert_eq!(state.items.len(), 3);
        // Select the second search hit (not the top inbox message) and jump back to AllInboxes.
        state.select(1);
        let target = state.items[1].meta.id.clone();
        state.open_thread_from_search();
        assert!(drain_until(&cb_rx, &mut state, Duration::from_secs(2), |s| {
            s.folder == Folder::AllInboxes && s.items.len() == 15 && s.selected_item().is_some_and(|it| it.meta.id == target)
        }));
        svc.shutdown();
    }

    #[test]
    fn snapshot_bumps_list_version_for_needs_reply_cache() {
        let tmp = TestDir::new("w1-needs-reply-cache");
        let key = StoreKey::generate().unwrap();
        seed_test_store(tmp.path(), key.clone(), 10);

        let (cb_tx, cb_rx) = mpsc::channel::<UiCallback>();
        let sink = UiSink::from_fn(move |cb| {
            let _ = cb_tx.send(cb);
        });
        let svc = StoreService::start(tmp.path().to_path_buf(), key, sink).unwrap();

        let mut state = AppState::new();
        state.clock_now = Some(1_700_010_000);
        state.test_store_service = Some(svc.clone());
        // Prime the W1 cache before any items land.
        assert_eq!(state.needs_reply_count(), 0);

        state.request_snapshot(Scope::ALL);
        assert!(drain_until(&cb_rx, &mut state, Duration::from_secs(2), |s| s.items.len() == 10));
        let initial = state.needs_reply_count();
        assert_eq!(initial, state.count_needs_reply());
        assert_eq!(initial, 10);

        // Optimistic archive removes an item and must invalidate the cached needs-reply count.
        state.select(0);
        state.archive();
        assert_eq!(state.items.len(), 9);
        assert_eq!(state.needs_reply_count(), 9);

        // Mark-read toggles flags in place and must also keep the cache coherent.
        state.select(0);
        state.act(pm_core::MailAction::Seen { on: true });
        assert_eq!(state.needs_reply_count(), state.count_needs_reply());

        // Wait for async writer reconciliation and verify cache still matches exact count.
        assert!(drain_until(&cb_rx, &mut state, Duration::from_secs(2), |_| svc.stats().writes_run.load(Ordering::Relaxed) >= 2));
        assert_eq!(state.needs_reply_count(), state.count_needs_reply());

        svc.shutdown();
    }

    #[test]
    fn snapshot_loads_shared_meta_and_respects_all_inboxes_exclusion() {
        let tmp = TestDir::new("sm-shared-snapshot");
        let key = StoreKey::generate().unwrap();
        let parent_id = AccountId::new("m365-parent");
        let child_id = AccountId::new("m365-shared");
        let child_key: String;
        {
            let mut store = Store::open(tmp.path(), key.clone()).unwrap();
            let parent = Account {
                id: parent_id.clone(),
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
                id: child_id.clone(),
                provider: ProviderKind::Graph,
                email: "support@northwind.example".into(),
                display_name: Some("Support".into()),
                color: 1,
                imap: None,
                aliases: vec![],
                parent: Some(parent_id.clone()),
                send_mode: pm_core::SendMode::SendAs,
            };
            child_key = crate::rules::mailbox_key(&child);
            store.upsert_account(&parent).unwrap();
            store.upsert_account(&child).unwrap();
            store.set_kv(&crate::shared::keys::graph_tenant(&parent_id), "tenant-northwind-123").unwrap();
            store.set_kv(&crate::shared::keys::graph_scopes(&parent_id), pm_sync::graph::oauth::SCOPES).unwrap();
            let mut collapsed = BTreeMap::new();
            collapsed.insert(parent_id.as_str().to_owned(), true);
            store.set_kv_json(crate::shared::keys::COLLAPSED_GROUPS, &collapsed).unwrap();

            let p_inbox = Mailbox {
                id: MailboxId::for_remote(&parent_id, "INBOX"),
                account: parent_id.clone(),
                remote_name: "INBOX".into(),
                name: "Inbox".into(),
                role: MailboxRole::Inbox,
                uid_validity: Some(1),
                unread: 2,
                total: 2,
            };
            let c_inbox = Mailbox {
                id: MailboxId::for_remote(&child_id, "INBOX"),
                account: child_id.clone(),
                remote_name: "INBOX".into(),
                name: "Inbox".into(),
                role: MailboxRole::Inbox,
                uid_validity: Some(1),
                unread: 3,
                total: 3,
            };
            store.upsert_mailbox(&p_inbox).unwrap();
            store.upsert_mailbox(&c_inbox).unwrap();

            let mut msgs = Vec::new();
            for i in 1..=2_u32 {
                let id = MessageId::imap(&p_inbox.id, 1, i);
                msgs.push(MessageMeta {
                    id: id.clone(),
                    account: parent_id.clone(),
                    mailbox: p_inbox.id.clone(),
                    uid: i,
                    remote_id: None,
                    thread: ThreadId::new(id.as_str()),
                    message_id: Some(format!("<p-{i}@northwind.example>")),
                    in_reply_to: None,
                    references: Vec::new(),
                    from: Some(Address::new(Some("Jordan Lee"), "jordan@lakeside.example")),
                    to: vec![Address::new(Some("Alex Rivera"), "alex@northwind.example")],
                    cc: Vec::new(),
                    subject: format!("Invoice parent #{i}"),
                    snippet: "Receipt attached".into(),
                    date: 1_700_000_000 + i64::from(i) * 60,
                    flags: Flags::default(),
                    size: 256,
                    has_attachments: false,
                });
            }
            for i in 1..=3_u32 {
                let id = MessageId::imap(&c_inbox.id, 1, i);
                msgs.push(MessageMeta {
                    id: id.clone(),
                    account: child_id.clone(),
                    mailbox: c_inbox.id.clone(),
                    uid: i,
                    remote_id: None,
                    thread: ThreadId::new(id.as_str()),
                    message_id: Some(format!("<c-{i}@northwind.example>")),
                    in_reply_to: None,
                    references: Vec::new(),
                    from: Some(Address::new(Some("Mira Santos"), "mira@lakeside.example")),
                    to: vec![Address::new(Some("Support"), "support@northwind.example")],
                    cc: Vec::new(),
                    subject: format!("Shared ticket #{i}"),
                    snippet: "Customer question".into(),
                    date: 1_700_001_000 + i64::from(i) * 60,
                    flags: Flags::default(),
                    size: 256,
                    has_attachments: false,
                });
            }
            store.upsert_messages(&mut msgs).unwrap();
        }

        let (cb_tx, cb_rx) = mpsc::channel::<UiCallback>();
        let sink = UiSink::from_fn(move |cb| {
            let _ = cb_tx.send(cb);
        });
        let svc = StoreService::start(tmp.path().to_path_buf(), key, sink).unwrap();

        let mut state = AppState::new();
        state.clock_now = Some(1_700_010_000);
        state.test_store_service = Some(svc.clone());
        // Simulate an in-flight Waiting consent state to ensure counts merge preserves it.
        state.shared.parents.insert(
            parent_id.clone(),
            SharedParentMeta {
                is_work_or_school: true,
                tenant: Some("tenant-northwind-123".into()),
                has_shared_scopes: false,
                consent: crate::shared::SharedConsentState::Waiting {
                    seq: 7,
                    url: None,
                    started_at: Some(100.0),
                    received: false,
                    focus_returned_at: None,
                    abandoned: false,
                    open_sheet_on_grant: false,
                },
                banner_dismissed: false,
            },
        );

        state.request_snapshot(Scope::ALL);
        assert!(drain_until(&cb_rx, &mut state, Duration::from_secs(2), |s| s.items.len() == 5));
        assert_eq!(state.inbox.folder_total, Some(5));
        assert_eq!(state.shared.sidebar_collapsed.get(&parent_id), Some(&true));
        assert!(
            matches!(
                state.shared.parents.get(&parent_id).map(|m| &m.consent),
                Some(crate::shared::SharedConsentState::Waiting { seq: 7, .. })
            ),
            "counts snapshot must not clobber active Waiting consent state"
        );
        // W4 smart_view_counts() populates smart_counts off-thread.
        assert!(state.inbox.smart_counts.get(&SmartView::Receipts).copied().unwrap_or(0) >= 2);

        // Exclude the shared mailbox from unified All Inboxes and verify off-thread filtering + folder_total.
        state.prefs.account_prefs_mut(&child_key).in_all_inboxes = false;
        state.set_folder(Folder::AllInboxes);
        assert!(drain_until(&cb_rx, &mut state, Duration::from_secs(2), |s| s.items.len() == 2 && s.inbox.folder_total == Some(2)));
        assert!(state.items.iter().all(|it| it.meta.account == parent_id));

        svc.shutdown();
    }

    #[test]
    fn push_states_flow_through_counts_snapshot_off_main_thread() {
        let tmp = tempfile::tempdir().unwrap();
        let key = StoreKey::from_bytes([77u8; 32]);
        let acct_id = AccountId::new("push-parent");
        {
            let store = Store::open(tmp.path(), key.clone()).unwrap();
            let acct = Account {
                id: acct_id.clone(),
                provider: ProviderKind::Graph,
                email: "alex@northwind.example".into(),
                display_name: Some("Alex".into()),
                color: 0,
                imap: None,
                aliases: Vec::new(),
                parent: None,
                send_mode: pm_core::SendMode::Unknown,
            };
            store.upsert_account(&acct).unwrap();
            store.set_account_push_state(&acct_id, Some(&pm_core::PushState::ImapDisabled), Some(1_700_000_000)).unwrap();
        }

        let (cb_tx, cb_rx) = mpsc::channel::<UiCallback>();
        let sink = UiSink::from_fn(move |cb| {
            let _ = cb_tx.send(cb);
        });
        let svc = StoreService::start(tmp.path().to_path_buf(), key.clone(), sink).unwrap();

        let mut state = AppState::new();
        state.test_store_service = Some(svc.clone());
        state.request_snapshot(Scope::COUNTS);
        assert!(drain_until(&cb_rx, &mut state, Duration::from_secs(2), |s| {
            s.push_state_for(&acct_id) == Some(&pm_core::PushState::ImapDisabled)
        }));

        // Update push_state from a background store connection and notify the service.
        {
            let store = Store::open(tmp.path(), key).unwrap();
            store.set_account_push_state(&acct_id, Some(&pm_core::PushState::On), Some(1_700_000_010)).unwrap();
        }
        svc.notify_write();
        state.request_snapshot(Scope::COUNTS);
        assert!(drain_until(&cb_rx, &mut state, Duration::from_secs(2), |s| {
            s.push_state_for(&acct_id) == Some(&pm_core::PushState::On)
        }));

        svc.shutdown();
    }

    #[test]
    fn store_service_integrates_body_lru_and_lazy_attachment_decode() {
        use base64::Engine as _;

        let tmp = TestDir::new("w5-lru-att");
        let key = StoreKey::generate().unwrap();
        let (acct, inbox_id) = seed_test_store(tmp.path(), key.clone(), 4);

        // Put a MIME message with a 128 KB PDF attachment on message #4 (the newest item at index 0).
        let pdf_bytes = vec![b'%'; 128 * 1024];
        let b64 = base64::engine::general_purpose::STANDARD.encode(&pdf_bytes);
        let msg4_id = MessageId::imap(&inbox_id, 1, 4);
        {
            let store = Store::open(tmp.path(), key.clone()).unwrap();
            let raw = format!(
                "From: Jordan Lee <jordan@lakeside.example>\r\nTo: billing@northwind.example\r\nSubject: Signed pack\r\n\
                 MIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"w5svc\"\r\n\r\n\
                 --w5svc\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nBody with attachment.\r\n\
                 --w5svc\r\nContent-Type: application/pdf; name=\"pack.pdf\"\r\n\
                 Content-Disposition: attachment; filename=\"pack.pdf\"\r\n\
                 Content-Transfer-Encoding: base64\r\n\r\n{b64}\r\n--w5svc--\r\n"
            );
            store.put_body(&msg4_id, raw.as_bytes(), "Body with attachment.").unwrap();
        }

        let (cb_tx, cb_rx) = mpsc::channel::<UiCallback>();
        let sink = UiSink::from_fn(move |cb| {
            let _ = cb_tx.send(cb);
        });
        let svc = StoreService::start(tmp.path().to_path_buf(), key, sink).unwrap();

        let mut state = AppState::new();
        state.clock_now = Some(1_700_010_000);
        state.test_store_service = Some(svc.clone());

        // 1. Initial load shows msg #4: attachment metadata is visible, but NO bytes are preloaded.
        state.request_snapshot(Scope::ALL);
        assert!(drain_until(&cb_rx, &mut state, Duration::from_secs(2), |s| s.body.id.as_ref() == Some(&msg4_id)));
        assert_eq!(state.reader.attachments.len(), 1);
        assert_eq!(state.reader.attachments[0].filename, "pack.pdf");
        assert_eq!(state.reader.attachments[0].size, pdf_bytes.len() as u64);
        assert!(state.reader.cached_att_bytes.is_empty(), "selection must not preload attachment bytes");
        assert!(state.reader.cached_att_paths.is_empty(), "selection must not write temp files");

        // 2. Select message at index 1 (cold LRU -> runs Scope::BODY once), then select index 0 again
        //    (warm 20-body LRU -> instant hit with 0 additional body_runs).
        let msg3_id = state.items[1].meta.id.clone();
        state.select(1);
        assert!(drain_until(&cb_rx, &mut state, Duration::from_secs(2), |s| s.body.id.as_ref() == Some(&msg3_id)));
        let body_runs_before_warm = svc.stats().body_runs.load(Ordering::Relaxed);
        state.select(0);
        assert_eq!(state.body.id.as_ref(), Some(&msg4_id), "warm LRU hit lands synchronously");
        assert_eq!(svc.stats().body_runs.load(Ordering::Relaxed), body_runs_before_warm, "warm LRU must not query StoreService");

        // 3. Explicit attachment demand decodes off-thread from raw .eml.pmv into the 64 MiB LRU.
        let att = state.reader.attachments[0].clone();
        state.ensure_attachment_cached(&att);
        let key_att = (msg4_id.clone(), att.id.clone());
        assert!(drain_until(&cb_rx, &mut state, Duration::from_secs(2), |s| s.reader.cached_att_bytes.contains_key(&key_att)));
        let loaded = state.reader.cached_att_bytes.peek(&key_att).unwrap();
        assert_eq!(loaded.as_ref(), pdf_bytes.as_slice());
        let _ = acct;

        svc.shutdown();
    }
}
