//! Gmail and Google Workspace provider through the Gmail REST API (`/gmail/v1/users/me`),
//! signed in on the device with a Desktop PKCE flow ([`oauth`]).
//!
//! - **Labels:** `labels.list` maps system labels (`INBOX`, `SENT`, `DRAFT`, `TRASH`, `SPAM`,
//!   `IMPORTANT`) and user labels (`type=user`, preserving `a/b` nesting) to Penmail mailboxes,
//!   plus a synthetic `"All Mail"` (`remote_name = "ALL"`, `MailboxRole::Archive`) view.
//!   `STARRED`, `UNREAD`, `CHAT`, and `CATEGORY_*` are not mailboxes (`UNREAD` and `STARRED`
//!   become `Flags::seen` and `Flags::flagged`).
//! - **Messages:** one stored row per synced label:
//!   `MessageId = "<account>/gmail/<labelId>/<gmailId>"`, `remote_id = gmailId`, `uid = 0`,
//!   `ThreadId = "gthr:<threadId>"`.
//! - **Sync:** per-account `history.list` (2 units) from `min(token)`, bucketed across requested
//!   mailboxes with deduplicated `messages.get?format=metadata` (bounded concurrency 4). A 404
//!   (expired history) falls back to a full resync. First sync reads `profile.historyId` before
//!   `messages.list` so nothing arriving during listing is lost.
//! - **Bodies:** `messages.get?format=raw` (60 units), base64url-decoded into RFC 5322 bytes for
//!   the shared [`crate::parse`] path.
//! - **No `users.watch`, no Pub/Sub, no server:** Penmail polls `history.list` while open.
//! - **No mail text in logs or errors:** Google's `error.message` is never copied unchecked, and
//!   all `reqwest::Error` values have their URLs stripped via [`crate::reqwest_err`].

pub mod oauth;

use std::collections::hash_map::RandomState;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::hash::BuildHasher;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use base64::Engine as _;
use futures::stream::{self, StreamExt};
use pm_core::{AccountId, Flags, Mailbox, MailboxId, MailboxRole, MessageId, MessageMeta, ThreadId};
use serde::Deserialize;

use crate::{Applied, Delta, DeltaRequest, Error, FetchBatch, Outgoing, Provider, Result, SyncMode};

/// Gmail REST API base URL for the authenticated user.
pub const GMAIL_API: &str = "https://gmail.googleapis.com/gmail/v1/users/me";
/// Gmail REST multipart/media upload base URL for the authenticated user.
pub const GMAIL_UPLOAD_API: &str = "https://gmail.googleapis.com/upload/gmail/v1/users/me";
/// How often a Gmail account is polled via `history.list` while Penmail is open.
pub const POLL_SECS: u64 = 60;
/// Synthetic `remote_name` for Gmail's "All Mail" (Archive) view, which has no label id.
pub const ALL_MAIL_REMOTE: &str = "ALL";

/// Bounded concurrency for `messages.get?format=metadata` fetches.
const METADATA_CONCURRENCY: usize = 4;
/// Maximum results per `messages.list` page (Gmail API cap for our batching).
const MAX_LIST_PAGE: u32 = 100;
/// Maximum attempts for 429 / 403 rate-limit responses before returning `Error::RateLimited`.
const MAX_RATE_LIMIT_TRIES: u32 = 3;
/// Maximum in-call backoff wait in seconds (1, 2, 4 ... 64 s).
const MAX_BACKOFF_SECS: u64 = 64;

/// Exact metadata headers requested from `messages.get?format=metadata`.
const METADATA_HEADERS: &[&str] = &[
    "From",
    "To",
    "Cc",
    "Subject",
    "Date",
    "Message-ID",
    "In-Reply-To",
    "References",
    "List-Id",
    "List-Unsubscribe",
    "Authentication-Results",
    "Content-Type",
];

/// Gmail API per-call quota unit costs (Standard Tier: 6,000 units/min per user).
pub mod cost {
    pub const PROFILE: u32 = 1;
    pub const LABELS_LIST: u32 = 1;
    pub const HISTORY_LIST: u32 = 2;
    pub const MESSAGES_LIST: u32 = 5;
    pub const MESSAGES_MODIFY: u32 = 5;
    pub const FILTERS_CREATE: u32 = 5;
    pub const MESSAGES_GET_METADATA: u32 = 20;
    pub const MESSAGES_TRASH: u32 = 20;
    pub const MESSAGES_BATCH_MODIFY: u32 = 50;
    pub const MESSAGES_GET_RAW: u32 = 60;
    pub const MESSAGES_SEND: u32 = 100;
}

/// Priority tiers for Gmail quota allocation: send and user actions overtake visible mailbox
/// reads, which overtake background polling and backfill.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Priority {
    /// Send, draft saves, and user-initiated actions (archive, mark read, trash, labels).
    High = 0,
    /// Interactive and visible mailbox reads (first sync, folder sync, body fetch).
    Normal = 1,
    /// Historical backfill and low-priority background work.
    Background = 2,
}

struct Waiter {
    id: u64,
    priority: Priority,
    notify: Arc<tokio::sync::Notify>,
}

struct BucketState {
    tokens: f64,
    capacity: f64,
    rate_per_sec: f64,
    last_refill: tokio::time::Instant,
    next_id: u64,
    waiters: Vec<Waiter>,
}

impl BucketState {
    fn refill(&mut self, now: tokio::time::Instant) {
        let elapsed = now.saturating_duration_since(self.last_refill).as_secs_f64();
        if elapsed > 0.0 {
            self.tokens = (self.tokens + elapsed * self.rate_per_sec).min(self.capacity);
            self.last_refill = now;
        }
    }
}

struct WaiterGuard<'a> {
    limiter: &'a QuotaLimiter,
    id: u64,
    armed: bool,
}

impl WaiterGuard<'_> {
    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for WaiterGuard<'_> {
    fn drop(&mut self) {
        if self.armed {
            let mut state = self.limiter.state.lock().unwrap_or_else(|p| p.into_inner());
            let was_front = state.waiters.first().is_some_and(|w| w.id == self.id);
            state.waiters.retain(|w| w.id != self.id);
            if was_front && let Some(next) = state.waiters.first() {
                next.notify.notify_one();
            }
        }
    }
}

/// Per-account priority token bucket for Gmail API quota units.
///
/// Default budget is 4,800 units/minute (80 units/s, 80% of Google's 6,000 units/min Standard Tier
/// per-user limit) with an 800-unit burst capacity so any 60-second sliding window consumes at most
/// `800 + 4,800 = 5,600 < 6,000` units while interactive calls run without delay.
pub struct QuotaLimiter {
    state: Mutex<BucketState>,
}

impl std::fmt::Debug for QuotaLimiter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (tokens, capacity, rate, waiters) = match self.state.lock() {
            Ok(s) => (s.tokens, s.capacity, s.rate_per_sec, s.waiters.len()),
            Err(_) => (0.0, 0.0, 0.0, 0),
        };
        f.debug_struct("QuotaLimiter")
            .field("tokens", &tokens)
            .field("capacity", &capacity)
            .field("rate_per_sec", &rate)
            .field("waiters", &waiters)
            .finish()
    }
}

impl Default for QuotaLimiter {
    fn default() -> Self {
        Self::gmail_default()
    }
}

impl QuotaLimiter {
    /// Default per-account Gmail quota bucket: 4,800 units/min (80 units/s), 800-unit burst.
    pub fn gmail_default() -> Self {
        Self::new(800.0, 80.0)
    }

    /// Creates a token bucket starting full at `capacity` and refilling at `rate_per_sec`.
    pub fn new(capacity: f64, rate_per_sec: f64) -> Self {
        let capacity = capacity.max(1.0);
        let rate_per_sec = rate_per_sec.max(1.0);
        Self {
            state: Mutex::new(BucketState {
                tokens: capacity,
                capacity,
                rate_per_sec,
                last_refill: tokio::time::Instant::now(),
                next_id: 1,
                waiters: Vec::new(),
            }),
        }
    }

    /// Waits for `cost` quota units at [`Priority::Normal`].
    pub async fn take(&self, cost: u32) {
        self.take_with_priority(Priority::Normal, cost).await;
    }

    /// Waits for `cost` quota units at `priority`. Cancellation-safe: dropping the future removes
    /// it from the priority queue and wakes the next waiter.
    pub async fn take_with_priority(&self, priority: Priority, cost: u32) {
        if cost == 0 {
            return;
        }
        let (id, notify, effective_cost) = {
            let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
            let now = tokio::time::Instant::now();
            state.refill(now);
            let effective = (cost as f64).min(state.capacity);
            let can_jump = state.waiters.first().is_none_or(|front| priority < front.priority);
            if can_jump && state.tokens >= effective {
                state.tokens -= effective;
                if let Some(front) = state.waiters.first() {
                    front.notify.notify_one();
                }
                return;
            }
            let id = state.next_id;
            state.next_id = state.next_id.wrapping_add(1);
            let notify = Arc::new(tokio::sync::Notify::new());
            let pos = state.waiters.partition_point(|w| (w.priority, w.id) <= (priority, id));
            state.waiters.insert(pos, Waiter { id, priority, notify: notify.clone() });
            (id, notify, effective)
        };

        let mut guard = WaiterGuard { limiter: self, id, armed: true };
        loop {
            let sleep_dur = {
                let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
                let now = tokio::time::Instant::now();
                state.refill(now);
                let is_front = state.waiters.first().is_some_and(|w| w.id == id);
                if is_front && state.tokens >= effective_cost {
                    state.tokens -= effective_cost;
                    state.waiters.remove(0);
                    guard.disarm();
                    if let Some(next) = state.waiters.first() {
                        next.notify.notify_one();
                    }
                    return;
                }
                if is_front {
                    let deficit = (effective_cost - state.tokens).max(0.0);
                    Some(Duration::from_secs_f64((deficit / state.rate_per_sec).max(0.000_1)))
                } else {
                    None
                }
            };
            match sleep_dur {
                Some(d) => {
                    tokio::select! {
                        biased;
                        () = notify.notified() => {}
                        () = tokio::time::sleep(d) => {}
                    }
                }
                None => {
                    notify.notified().await;
                }
            }
        }
    }
}

/// The stored id for a Gmail message in one synced label (`label_id` is the mailbox's
/// `remote_name`, e.g. `"INBOX"`, `"SENT"`, `"ALL"`, `"Label_1"`).
pub fn message_id(account: &AccountId, label_id: &str, gmail_id: &str) -> MessageId {
    MessageId::new(format!("{}/gmail/{label_id}/{gmail_id}", account.as_str()))
}

/// The stored thread id for a Gmail conversation.
pub fn thread_id(gmail_thread_id: &str) -> ThreadId {
    ThreadId::new(format!("gthr:{gmail_thread_id}"))
}

/// A Gmail / Google Workspace account backed by the Gmail REST API.
pub struct GmailProvider {
    account: AccountId,
    base: String,
    upload_base: String,
    http: reqwest::Client,
    tokens: oauth::TokenSource,
    limiter: Arc<QuotaLimiter>,
    backoff_scale: f64,
}

impl std::fmt::Debug for GmailProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GmailProvider").field("account", &self.account).finish_non_exhaustive()
    }
}

impl GmailProvider {
    pub fn new(account: AccountId, tokens: oauth::TokenSource, http: reqwest::Client) -> Self {
        Self {
            account,
            base: GMAIL_API.into(),
            upload_base: GMAIL_UPLOAD_API.into(),
            http,
            tokens,
            limiter: Arc::new(QuotaLimiter::gmail_default()),
            backoff_scale: 1.0,
        }
    }

    /// Points at another Gmail API origin (tests: a wiremock server). Also sets `upload_base` to
    /// the same origin unless overridden with [`Self::with_upload_base`].
    pub fn with_base(mut self, base: impl Into<String>) -> Self {
        let b = base.into().trim_end_matches('/').to_owned();
        self.upload_base = b.clone();
        self.base = b;
        self
    }

    /// Points media/multipart uploads at a separate origin (tests).
    pub fn with_upload_base(mut self, upload_base: impl Into<String>) -> Self {
        self.upload_base = upload_base.into().trim_end_matches('/').to_owned();
        self
    }

    /// Replaces the per-account quota limiter (tests or shared account limiter).
    pub fn with_limiter(mut self, limiter: Arc<QuotaLimiter>) -> Self {
        self.limiter = limiter;
        self
    }

    #[cfg(test)]
    pub(crate) fn with_backoff_scale(mut self, scale: f64) -> Self {
        self.backoff_scale = scale.clamp(0.0, 1.0);
        self
    }

    pub fn account(&self) -> &AccountId {
        &self.account
    }

    pub fn base(&self) -> &str {
        &self.base
    }

    pub fn upload_base(&self) -> &str {
        &self.upload_base
    }

    pub fn limiter(&self) -> &Arc<QuotaLimiter> {
        &self.limiter
    }

    fn endpoint(&self, path: &str, params: &[(&str, &str)]) -> Result<url::Url> {
        let raw = format!("{}{path}", self.base);
        let mut u = url::Url::parse(&raw).map_err(|_| Error::Other("Gmail: invalid API URL".into()))?;
        if !params.is_empty() {
            let mut q = u.query_pairs_mut();
            for (k, v) in params {
                q.append_pair(k, v);
            }
        }
        Ok(u)
    }

    /// Executes one Gmail API request under the account's quota limiter.
    ///
    /// - 401: forces a single token refresh, then returns `Error::Login`.
    /// - 429 or 403 `rateLimitExceeded` / `userRateLimitExceeded`: backs off exponentially
    ///   (1, 2, 4 ... 64 s with jitter, honoring `Retry-After`) up to 3 tries, then returns
    ///   `Error::RateLimited`.
    /// - Non-404 errors are mapped by [`check`] without echoing Google's `error.message` or URL.
    async fn call_bytes(
        &self,
        method: reqwest::Method,
        path: &str,
        params: &[(&str, &str)],
        priority: Priority,
        quota_cost: u32,
        allow_404: bool,
    ) -> Result<Option<Vec<u8>>> {
        let url = self.endpoint(path, params)?;
        let mut forced_refresh = false;
        let mut rate_tries: u32 = 0;
        loop {
            self.limiter.take_with_priority(priority, quota_cost).await;
            let tok = self.tokens.access(forced_refresh).await?;
            let res = self
                .http
                .request(method.clone(), url.clone())
                .bearer_auth(tok.as_str())
                .send()
                .await
                .map_err(|e| crate::reqwest_err("Gmail", e))?;
            let status = res.status();
            let headers = res.headers().clone();
            let bytes = res.bytes().await.map_err(|e| crate::reqwest_err("Gmail", e))?.to_vec();

            if status.is_success() {
                return Ok(Some(bytes));
            }
            if status.as_u16() == 404 && allow_404 {
                return Ok(None);
            }
            if status.as_u16() == 401 && !forced_refresh {
                forced_refresh = true;
                continue;
            }
            let parsed = parse_google_error(&bytes);
            if is_rate_limited(status, parsed.as_ref()) {
                rate_tries += 1;
                let retry_after = parse_retry_after_opt(&headers);
                if rate_tries >= MAX_RATE_LIMIT_TRIES || retry_after.is_some_and(|s| s > MAX_BACKOFF_SECS) {
                    return Err(Error::RateLimited {
                        provider: "Gmail".into(),
                        host: "gmail.googleapis.com".into(),
                        retry_after_secs: retry_after.unwrap_or(60),
                        detail: "Gmail rate limit reached".into(),
                    });
                }
                let delay = rate_limit_backoff(rate_tries - 1, retry_after, random_unit());
                let scaled = Duration::from_secs_f64(delay.as_secs_f64() * self.backoff_scale);
                if !scaled.is_zero() {
                    tokio::time::sleep(scaled).await;
                }
                continue;
            }
            return Err(check(status, &headers, parsed.as_ref()));
        }
    }

    async fn get_json<T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
        params: &[(&str, &str)],
        priority: Priority,
        quota_cost: u32,
    ) -> Result<T> {
        let bytes = self
            .call_bytes(reqwest::Method::GET, path, params, priority, quota_cost, false)
            .await?
            .ok_or_else(|| Error::Other("Gmail: not found (HTTP 404)".into()))?;
        serde_json::from_slice(&bytes).map_err(|_| Error::Other("Gmail: unexpected response".into()))
    }

    async fn get_json_opt<T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
        params: &[(&str, &str)],
        priority: Priority,
        quota_cost: u32,
    ) -> Result<Option<T>> {
        let Some(bytes) = self.call_bytes(reqwest::Method::GET, path, params, priority, quota_cost, true).await? else {
            return Ok(None);
        };
        let parsed = serde_json::from_slice(&bytes).map_err(|_| Error::Other("Gmail: unexpected response".into()))?;
        Ok(Some(parsed))
    }

    /// Calls `GET /profile` (1 unit) for the canonical Gmail address and current `historyId`.
    pub async fn fetch_profile(&self, priority: Priority) -> Result<ProfileResponse> {
        let profile: ProfileResponse = self.get_json("/profile", &[], priority, cost::PROFILE).await?;
        if profile.history_id.trim().is_empty() {
            return Err(Error::Other("Gmail: profile response had no historyId".into()));
        }
        Ok(profile)
    }

    /// Lists up to `limit` message ids for `mailbox`, following `nextPageToken`.
    /// Returns `(ordered_unique_ids, trailing_next_page_token)`.
    async fn list_message_ids(
        &self,
        mailbox: &Mailbox,
        limit: u32,
        query: Option<&str>,
        priority: Priority,
    ) -> Result<(Vec<String>, Option<String>)> {
        if limit == 0 {
            return Ok((Vec::new(), None));
        }
        let target = limit as usize;
        let mut ids = Vec::new();
        let mut seen_ids = HashSet::new();
        let mut page_token: Option<String> = None;
        let mut seen_tokens = HashSet::new();
        let mut trailing_next: Option<String> = None;
        let include_spam_trash = matches!(mailbox.remote_name.as_str(), "TRASH" | "SPAM");

        while ids.len() < target {
            let page_size = (target - ids.len()).min(MAX_LIST_PAGE as usize);
            let max_str = page_size.to_string();
            let mut params: Vec<(&str, &str)> = vec![("maxResults", &max_str)];
            if mailbox.remote_name != ALL_MAIL_REMOTE {
                params.push(("labelIds", &mailbox.remote_name));
            }
            if include_spam_trash {
                params.push(("includeSpamTrash", "true"));
            }
            if let Some(q) = query {
                params.push(("q", q));
            }
            if let Some(ref tok) = page_token {
                params.push(("pageToken", tok));
            }
            let page: MessageListResponse = self.get_json("/messages", &params, priority, cost::MESSAGES_LIST).await?;
            let page_empty = page.messages.is_empty();
            for stub in page.messages {
                if !stub.id.is_empty() && seen_ids.insert(stub.id.clone()) {
                    ids.push(stub.id);
                    if ids.len() >= target {
                        break;
                    }
                }
            }
            let next = page.next_page_token.filter(|t| !t.is_empty());
            trailing_next = next.clone();
            if ids.len() >= target || page_empty {
                break;
            }
            match next {
                Some(tok) if seen_tokens.insert(tok.clone()) => page_token = Some(tok),
                _ => break,
            }
        }
        Ok((ids, trailing_next))
    }

    /// Fetches `format=metadata` for one Gmail message id. Returns `Ok(None)` on 404 (message was
    /// purged between listing and fetching).
    async fn fetch_message_metadata(&self, gmail_id: &str, priority: Priority) -> Result<Option<GMessage>> {
        let mut params = Vec::with_capacity(1 + METADATA_HEADERS.len());
        params.push(("format", "metadata"));
        for h in METADATA_HEADERS {
            params.push(("metadataHeaders", *h));
        }
        let path = format!("/messages/{}", encode_segment(gmail_id));
        self.get_json_opt(&path, &params, priority, cost::MESSAGES_GET_METADATA).await
    }

    /// Fetches metadata for `ids` with bounded concurrency ([`METADATA_CONCURRENCY`] = 4),
    /// preserving the order of `ids` and deduplicating ids already present in `cache`.
    async fn fetch_metadata_into_cache(&self, ids: &[String], priority: Priority, cache: &mut HashMap<String, GMessage>) -> Result<()> {
        let mut missing = Vec::new();
        let mut queued = HashSet::new();
        for id in ids {
            if !cache.contains_key(id) && queued.insert(id.clone()) {
                missing.push(id.clone());
            }
        }
        if missing.is_empty() {
            return Ok(());
        }
        let fetched: Vec<Result<Option<GMessage>>> =
            stream::iter(missing.into_iter().map(|id| async move { self.fetch_message_metadata(&id, priority).await }))
                .buffered(METADATA_CONCURRENCY)
                .collect()
                .await;
        for item in fetched {
            if let Some(msg) = item? {
                cache.insert(msg.id.clone(), msg);
            }
        }
        Ok(())
    }

    /// Fetches all pages of `history.list?startHistoryId=<start>`. Returns `Ok(None)` when Gmail
    /// responds with HTTP 404 (expired history id, requiring a full resync).
    async fn list_history(&self, start_history_id: &str, priority: Priority) -> Result<Option<(Vec<HistoryRecord>, String)>> {
        let mut records = Vec::new();
        let mut latest_history_id = start_history_id.to_owned();
        let mut page_token: Option<String> = None;
        let mut seen_tokens = HashSet::new();

        loop {
            let mut params: Vec<(&str, &str)> = vec![("startHistoryId", start_history_id)];
            if let Some(ref tok) = page_token {
                params.push(("pageToken", tok));
            }
            let Some(page) = self.get_json_opt::<HistoryListResponse>("/history", &params, priority, cost::HISTORY_LIST).await? else {
                return Ok(None);
            };
            if let Some(hid) = page.history_id.filter(|s| !s.is_empty()) {
                latest_history_id = hid;
            }
            records.extend(page.history);
            match page.next_page_token.filter(|t| !t.is_empty()) {
                Some(tok) if seen_tokens.insert(tok.clone()) => page_token = Some(tok),
                _ => break,
            }
        }
        Ok(Some((records, latest_history_id)))
    }
}

#[async_trait]
impl Provider for GmailProvider {
    /// Gmail has no deferred-send API: send later stays on the device (GOOGLE_VERIFICATION.md §4 rule 4).
    fn schedules(&self) -> bool {
        false
    }

    async fn verify(&self) -> Result<()> {
        let _ = self.fetch_profile(Priority::High).await?;
        Ok(())
    }

    async fn list_mailboxes(&self) -> Result<Vec<Mailbox>> {
        let resp: LabelsListResponse = self.get_json("/labels", &[], Priority::Normal, cost::LABELS_LIST).await?;
        let mut out = Vec::with_capacity(resp.labels.len() + 1);
        let mut has_all = false;
        for label in resp.labels {
            let Some((role, display_name)) = map_label(&label) else {
                continue;
            };
            if label.id == ALL_MAIL_REMOTE {
                has_all = true;
            }
            out.push(Mailbox {
                id: MailboxId::for_remote(&self.account, &label.id),
                account: self.account.clone(),
                remote_name: label.id,
                name: display_name,
                role,
                uid_validity: None,
                unread: label.messages_unread,
                total: label.messages_total,
            });
        }
        if !has_all {
            out.push(Mailbox {
                id: MailboxId::for_remote(&self.account, ALL_MAIL_REMOTE),
                account: self.account.clone(),
                remote_name: ALL_MAIL_REMOTE.into(),
                name: "All Mail".into(),
                role: MailboxRole::Archive,
                uid_validity: None,
                unread: 0,
                total: 0,
            });
        }
        Ok(out)
    }

    async fn fetch_recent(&self, mailbox: &Mailbox, limit: u32) -> Result<FetchBatch> {
        let (ids, _) = self.list_message_ids(mailbox, limit, None, Priority::Normal).await?;
        let mut cache = HashMap::new();
        self.fetch_metadata_into_cache(&ids, Priority::Normal, &mut cache).await?;
        let mut messages = Vec::with_capacity(ids.len());
        let mut auth_results = Vec::new();
        for id in &ids {
            if let Some(gm) = cache.get(id) {
                let (mm, auth) = to_meta(&self.account, mailbox, gm);
                if let Some(ar) = auth {
                    auth_results.push((mm.id.clone(), ar));
                }
                messages.push(mm);
            }
        }
        Ok(FetchBatch { messages, auth_results, ..FetchBatch::default() })
    }

    async fn sync_deltas(&self, reqs: &[DeltaRequest], window: u32) -> Result<Vec<Delta>> {
        if reqs.is_empty() {
            return Ok(Vec::new());
        }
        let mut out: Vec<Option<Delta>> = vec![None; reqs.len()];
        let mut with_token: Vec<usize> = Vec::new();
        let mut need_full: Vec<usize> = Vec::new();
        for (idx, req) in reqs.iter().enumerate() {
            if req.token.as_deref().is_some_and(|t| !t.trim().is_empty()) {
                with_token.push(idx);
            } else {
                need_full.push(idx);
            }
        }

        // Pass-local metadata cache so a message present in multiple synced labels is fetched once.
        let mut meta_cache: HashMap<String, GMessage> = HashMap::new();

        // 1. Incremental sync via `history.list?startHistoryId=min(token)`.
        if !with_token.is_empty() {
            let start = min_history_token(with_token.iter().filter_map(|&i| reqs[i].token.as_deref()))
                .ok_or_else(|| Error::Other("Gmail: missing history token".into()))?;
            match self.list_history(start, Priority::Normal).await? {
                None => {
                    // 404: history expired -> full resync of every requested mailbox in this batch.
                    need_full.extend(with_token);
                }
                Some((records, latest_history_id)) => {
                    let plan = bucket_history(&with_token, reqs, &records);
                    self.fetch_metadata_into_cache(&plan.ids_to_fetch, Priority::Normal, &mut meta_cache).await?;
                    for &req_idx in &with_token {
                        let mb = &reqs[req_idx].mailbox;
                        let mut delta = Delta { token: Some(latest_history_id.clone()), mode: SyncMode::Token, ..Delta::default() };
                        let mut emitted_ids = HashSet::new();
                        if let Some(ops) = plan.per_mailbox.get(&req_idx) {
                            for (gmail_id, op) in ops {
                                match op {
                                    ChangeOp::Remove => {
                                        delta.removed_ids.push(message_id(&self.account, &mb.remote_name, gmail_id));
                                    }
                                    ChangeOp::Fetch => {
                                        if let Some(gm) = meta_cache.get(gmail_id)
                                            && emitted_ids.insert(gmail_id.clone())
                                        {
                                            let (mm, auth) = to_meta(&self.account, mb, gm);
                                            if let Some(ar) = auth {
                                                delta.auth_results.push((mm.id.clone(), ar));
                                            }
                                            delta.messages.push(mm);
                                        }
                                    }
                                }
                            }
                        }
                        // Flag flips (`UNREAD`, `STARRED`, `DRAFT`) and label-less additions:
                        // re-emit updated metadata in every requested mailbox the message is in.
                        for gmail_id in &plan.refetch_for_current {
                            if emitted_ids.contains(gmail_id) {
                                continue;
                            }
                            if plan.per_mailbox.get(&req_idx).and_then(|m| m.get(gmail_id)) == Some(&ChangeOp::Remove) {
                                continue;
                            }
                            if let Some(gm) = meta_cache.get(gmail_id)
                                && message_in_mailbox(&gm.label_ids, &mb.remote_name)
                                && emitted_ids.insert(gmail_id.clone())
                            {
                                let (mm, auth) = to_meta(&self.account, mb, gm);
                                if let Some(ar) = auth {
                                    delta.auth_results.push((mm.id.clone(), ar));
                                }
                                delta.messages.push(mm);
                            }
                        }
                        out[req_idx] = Some(delta);
                    }
                }
            }
        }

        // 2. First sync (or 404 expired-history fallback): read `profile.historyId` BEFORE listing.
        if !need_full.is_empty() {
            let profile = self.fetch_profile(Priority::Normal).await?;
            let earlier_history_id = profile.history_id;
            let mut listed: Vec<(usize, Vec<String>, bool)> = Vec::with_capacity(need_full.len());
            let mut all_ids: Vec<String> = Vec::new();
            for &req_idx in &need_full {
                let mb = &reqs[req_idx].mailbox;
                let (ids, next_page) = self.list_message_ids(mb, window, None, Priority::Normal).await?;
                all_ids.extend(ids.iter().cloned());
                listed.push((req_idx, ids, next_page.is_none()));
            }
            self.fetch_metadata_into_cache(&all_ids, Priority::Normal, &mut meta_cache).await?;
            for (req_idx, ids, backfill_done) in listed {
                let mb = &reqs[req_idx].mailbox;
                let mut delta = Delta {
                    server_total: (mb.total > 0).then_some(mb.total),
                    backfill_done: Some(backfill_done),
                    token: Some(earlier_history_id.clone()),
                    mode: SyncMode::Full,
                    ..Delta::default()
                };
                for gmail_id in &ids {
                    if let Some(gm) = meta_cache.get(gmail_id) {
                        let (mm, auth) = to_meta(&self.account, mb, gm);
                        if let Some(ar) = auth {
                            delta.auth_results.push((mm.id.clone(), ar));
                        }
                        delta.messages.push(mm);
                    }
                }
                out[req_idx] = Some(delta);
            }
        }

        Ok(out.into_iter().map(Option::unwrap_or_default).collect())
    }

    async fn backfill(&self, req: &DeltaRequest, batch: u32) -> Result<Delta> {
        let oldest = req.oldest_date.unwrap_or_else(crate::oauth_loopback::now_unix);
        let q = format!("before:{oldest}");
        let (ids, next_page) = self.list_message_ids(&req.mailbox, batch, Some(&q), Priority::Background).await?;
        let mut cache = HashMap::new();
        self.fetch_metadata_into_cache(&ids, Priority::Background, &mut cache).await?;
        let mut messages = Vec::with_capacity(ids.len());
        let mut auth_results = Vec::new();
        for id in &ids {
            if let Some(gm) = cache.get(id) {
                let (mm, auth) = to_meta(&self.account, &req.mailbox, gm);
                if let Some(ar) = auth {
                    auth_results.push((mm.id.clone(), ar));
                }
                messages.push(mm);
            }
        }
        let done = next_page.is_none() && (ids.len() as u32) < batch;
        Ok(Delta { messages, auth_results, token: None, backfill_done: Some(done), mode: SyncMode::Full, ..Delta::default() })
    }

    async fn fetch_raw(&self, msg: &MessageMeta) -> Result<Vec<u8>> {
        let id = msg.remote_id.as_deref().ok_or_else(|| Error::Other("Gmail: message has no id".into()))?;
        let path = format!("/messages/{}", encode_segment(id));
        let resp: RawMessageResponse = self.get_json(&path, &[("format", "raw")], Priority::Normal, cost::MESSAGES_GET_RAW).await?;
        let raw = resp.raw.ok_or_else(|| Error::Other("Gmail: message had no raw body".into()))?;
        decode_base64url_raw(&raw)
    }

    async fn fetch_raw_capped(&self, msg: &MessageMeta, max_bytes: usize) -> Result<crate::CappedBody> {
        if msg.size > 0 && msg.size as usize > max_bytes {
            return Ok(crate::CappedBody::TooLarge(u64::from(msg.size)));
        }
        let id = msg.remote_id.as_deref().ok_or_else(|| Error::Other("Gmail: message has no id".into()))?;
        let path = format!("/messages/{}", encode_segment(id));
        let resp: RawMessageResponse = self.get_json(&path, &[("format", "raw")], Priority::Background, cost::MESSAGES_GET_RAW).await?;
        let raw = resp.raw.ok_or_else(|| Error::Other("Gmail: message had no raw body".into()))?;
        let bytes = decode_base64url_raw(&raw)?;
        if bytes.len() > max_bytes {
            return Ok(crate::CappedBody::TooLarge(bytes.len() as u64));
        }
        Ok(crate::CappedBody::Fits(bytes))
    }

    async fn send(&self, _msg: &Outgoing) -> Result<String> {
        Err(Error::Unsupported("Sending Gmail"))
    }

    async fn apply(&self, ops: &[pm_store::Op]) -> Vec<Result<Applied>> {
        ops.iter().map(|_| Err(Error::Unsupported("Gmail actions"))).collect()
    }
}

// ───────────────────────────── Gmail wire types ─────────────────────────────

/// Response from `GET /profile`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileResponse {
    pub email_address: String,
    #[serde(deserialize_with = "de_string_or_u64")]
    pub history_id: String,
}

#[derive(Debug, Deserialize)]
struct LabelsListResponse {
    #[serde(default)]
    labels: Vec<GLabel>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GLabel {
    id: String,
    #[serde(default)]
    name: String,
    #[serde(rename = "type", default)]
    label_type: Option<String>,
    #[serde(default)]
    messages_total: u32,
    #[serde(default)]
    messages_unread: u32,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MessageListResponse {
    #[serde(default)]
    messages: Vec<MessageStub>,
    #[serde(default)]
    next_page_token: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MessageStub {
    id: String,
    #[serde(default)]
    label_ids: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GMessage {
    id: String,
    #[serde(default)]
    thread_id: Option<String>,
    #[serde(default)]
    label_ids: Vec<String>,
    #[serde(default)]
    snippet: String,
    #[serde(default, deserialize_with = "de_opt_i64")]
    internal_date: Option<i64>,
    #[serde(default)]
    size_estimate: u32,
    #[serde(default)]
    payload: Option<GPayload>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GPayload {
    #[serde(default)]
    mime_type: Option<String>,
    #[serde(default)]
    headers: Vec<GHeader>,
}

#[derive(Debug, Deserialize)]
struct GHeader {
    name: String,
    value: String,
}

#[derive(Debug, Deserialize)]
struct RawMessageResponse {
    #[serde(default)]
    raw: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HistoryListResponse {
    #[serde(default)]
    history: Vec<HistoryRecord>,
    #[serde(default)]
    next_page_token: Option<String>,
    #[serde(default, deserialize_with = "de_opt_string_or_u64")]
    history_id: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HistoryRecord {
    #[serde(default)]
    messages_added: Vec<HistoryMessageEvent>,
    #[serde(default)]
    messages_deleted: Vec<HistoryMessageEvent>,
    #[serde(default)]
    labels_added: Vec<HistoryLabelEvent>,
    #[serde(default)]
    labels_removed: Vec<HistoryLabelEvent>,
}

#[derive(Debug, Deserialize)]
struct HistoryMessageEvent {
    message: MessageStub,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HistoryLabelEvent {
    message: MessageStub,
    #[serde(default)]
    label_ids: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct GoogleApiErrorEnvelope {
    error: Option<GoogleApiErrorBody>,
}

#[derive(Debug, Deserialize)]
struct GoogleApiErrorBody {
    #[serde(default)]
    message: Option<String>,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    errors: Vec<GoogleApiErrorItem>,
    #[serde(default)]
    details: Vec<GoogleApiErrorDetail>,
}

#[derive(Debug, Deserialize)]
struct GoogleApiErrorItem {
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    message: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GoogleApiErrorDetail {
    #[serde(default)]
    reason: Option<String>,
}

fn de_string_or_u64<'de, D>(de: D) -> std::result::Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum StrOrU64 {
        Str(String),
        Num(u64),
    }
    match StrOrU64::deserialize(de)? {
        StrOrU64::Str(s) => Ok(s),
        StrOrU64::Num(n) => Ok(n.to_string()),
    }
}

fn de_opt_string_or_u64<'de, D>(de: D) -> std::result::Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum StrOrU64 {
        Str(String),
        Num(u64),
        Null,
    }
    match Option::<StrOrU64>::deserialize(de)? {
        Some(StrOrU64::Str(s)) => Ok(Some(s)),
        Some(StrOrU64::Num(n)) => Ok(Some(n.to_string())),
        Some(StrOrU64::Null) | None => Ok(None),
    }
}

fn de_opt_i64<'de, D>(de: D) -> std::result::Result<Option<i64>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum StrOrI64 {
        Str(String),
        Num(i64),
        Null,
    }
    match Option::<StrOrI64>::deserialize(de)? {
        Some(StrOrI64::Str(s)) => Ok(s.trim().parse::<i64>().ok()),
        Some(StrOrI64::Num(n)) => Ok(Some(n)),
        Some(StrOrI64::Null) | None => Ok(None),
    }
}

// ───────────────────────────── Mapping, history & errors ─────────────────────────────

fn map_label(label: &GLabel) -> Option<(MailboxRole, String)> {
    match label.id.as_str() {
        "INBOX" => Some((MailboxRole::Inbox, "Inbox".into())),
        "SENT" => Some((MailboxRole::Sent, "Sent".into())),
        "DRAFT" => Some((MailboxRole::Drafts, "Drafts".into())),
        "TRASH" => Some((MailboxRole::Trash, "Trash".into())),
        "SPAM" => Some((MailboxRole::Junk, "Spam".into())),
        "IMPORTANT" => Some((MailboxRole::Other, "Important".into())),
        "STARRED" | "UNREAD" | "CHAT" => None,
        id if id.starts_with("CATEGORY_") => None,
        _ if label.label_type.as_deref().is_some_and(|t| t.eq_ignore_ascii_case("user")) => {
            let name = if label.name.trim().is_empty() { label.id.clone() } else { label.name.clone() };
            Some((MailboxRole::Other, name))
        }
        _ => None,
    }
}

fn message_in_mailbox(label_ids: &[String], remote_name: &str) -> bool {
    if remote_name == ALL_MAIL_REMOTE {
        !label_ids.iter().any(|l| matches!(l.as_str(), "TRASH" | "SPAM" | "CHAT"))
    } else {
        label_ids.iter().any(|l| l == remote_name)
    }
}

fn min_history_token<'a>(tokens: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    tokens.into_iter().filter(|t| !t.trim().is_empty()).min_by(|a, b| match (a.trim().parse::<u64>(), b.trim().parse::<u64>()) {
        (Ok(na), Ok(nb)) => na.cmp(&nb),
        _ => a.cmp(b),
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ChangeOp {
    Fetch,
    Remove,
}

struct HistoryPlan {
    per_mailbox: HashMap<usize, BTreeMap<String, ChangeOp>>,
    refetch_for_current: BTreeSet<String>,
    ids_to_fetch: Vec<String>,
}

fn bucket_history(req_indices: &[usize], reqs: &[DeltaRequest], records: &[HistoryRecord]) -> HistoryPlan {
    let mut per_mailbox: HashMap<usize, BTreeMap<String, ChangeOp>> = HashMap::new();
    let mut refetch_for_current: BTreeSet<String> = BTreeSet::new();
    let mut deleted_globally: HashSet<String> = HashSet::new();

    for rec in records {
        for ev in &rec.messages_added {
            let id = &ev.message.id;
            if id.is_empty() {
                continue;
            }
            deleted_globally.remove(id);
            if ev.message.label_ids.is_empty() {
                refetch_for_current.insert(id.clone());
            } else {
                for &idx in req_indices {
                    let remote = &reqs[idx].mailbox.remote_name;
                    if message_in_mailbox(&ev.message.label_ids, remote) {
                        per_mailbox.entry(idx).or_default().insert(id.clone(), ChangeOp::Fetch);
                    }
                }
            }
        }

        for ev in &rec.labels_added {
            let id = &ev.message.id;
            if id.is_empty() {
                continue;
            }
            deleted_globally.remove(id);
            for lbl in &ev.label_ids {
                if matches!(lbl.as_str(), "UNREAD" | "STARRED" | "DRAFT") {
                    refetch_for_current.insert(id.clone());
                }
                for &idx in req_indices {
                    let remote = &reqs[idx].mailbox.remote_name;
                    if remote == lbl {
                        per_mailbox.entry(idx).or_default().insert(id.clone(), ChangeOp::Fetch);
                    } else if remote == ALL_MAIL_REMOTE && matches!(lbl.as_str(), "TRASH" | "SPAM") {
                        // Moving to Trash or Spam removes the message from All Mail.
                        per_mailbox.entry(idx).or_default().insert(id.clone(), ChangeOp::Remove);
                    }
                }
            }
        }

        for ev in &rec.labels_removed {
            let id = &ev.message.id;
            if id.is_empty() {
                continue;
            }
            for lbl in &ev.label_ids {
                if matches!(lbl.as_str(), "UNREAD" | "STARRED" | "DRAFT") {
                    refetch_for_current.insert(id.clone());
                }
                for &idx in req_indices {
                    let remote = &reqs[idx].mailbox.remote_name;
                    if remote == lbl {
                        per_mailbox.entry(idx).or_default().insert(id.clone(), ChangeOp::Remove);
                    } else if remote == ALL_MAIL_REMOTE && matches!(lbl.as_str(), "TRASH" | "SPAM") {
                        // Restoring out of Trash/Spam may return the message to All Mail; clear
                        // any earlier Remove in this pass so current labels decide.
                        if let Some(ops) = per_mailbox.get_mut(&idx) {
                            ops.remove(id);
                        }
                        refetch_for_current.insert(id.clone());
                    }
                }
            }
        }

        for ev in &rec.messages_deleted {
            let id = &ev.message.id;
            if id.is_empty() {
                continue;
            }
            deleted_globally.insert(id.clone());
            refetch_for_current.remove(id);
            for &idx in req_indices {
                let remote = &reqs[idx].mailbox.remote_name;
                let matches_box = ev.message.label_ids.is_empty()
                    || message_in_mailbox(&ev.message.label_ids, remote)
                    || per_mailbox.get(&idx).and_then(|m| m.get(id)) == Some(&ChangeOp::Fetch);
                if matches_box {
                    per_mailbox.entry(idx).or_default().insert(id.clone(), ChangeOp::Remove);
                }
            }
        }
    }

    // Collect deduplicated ids that still need metadata fetched.
    let mut ids_to_fetch = Vec::new();
    let mut seen = HashSet::new();
    for &idx in req_indices {
        if let Some(ops) = per_mailbox.get(&idx) {
            for (id, op) in ops {
                if *op == ChangeOp::Fetch && !deleted_globally.contains(id) && seen.insert(id.clone()) {
                    ids_to_fetch.push(id.clone());
                }
            }
        }
    }
    for id in &refetch_for_current {
        if !deleted_globally.contains(id) && seen.insert(id.clone()) {
            ids_to_fetch.push(id.clone());
        }
    }

    HistoryPlan { per_mailbox, refetch_for_current, ids_to_fetch }
}

fn to_meta(account: &AccountId, mailbox: &Mailbox, m: &GMessage) -> (MessageMeta, Option<String>) {
    let mut raw_headers = String::new();
    let mut content_type_hdr: Option<&str> = None;
    if let Some(payload) = &m.payload {
        for h in &payload.headers {
            let name = h.name.trim();
            if name.is_empty() || name.contains(['\r', '\n', ':']) {
                continue;
            }
            if content_type_hdr.is_none() && name.eq_ignore_ascii_case("Content-Type") {
                content_type_hdr = Some(h.value.as_str());
            }
            raw_headers.push_str(name);
            raw_headers.push_str(": ");
            for ch in h.value.chars() {
                if ch == '\r' || ch == '\n' {
                    raw_headers.push(' ');
                } else {
                    raw_headers.push(ch);
                }
            }
            raw_headers.push_str("\r\n");
        }
    }
    raw_headers.push_str("\r\n");
    let parsed = crate::parse::parse(raw_headers.as_bytes());

    let ct_value = content_type_hdr.or_else(|| m.payload.as_ref().and_then(|p| p.mime_type.as_deref()));
    let has_attachments = ct_value.is_some_and(|ct| ct.trim().to_ascii_lowercase().starts_with("multipart/mixed"));

    let date = m.internal_date.map(|ms| ms / 1000).or(parsed.date).unwrap_or(0);
    let snippet_decoded = decode_html_entities(&m.snippet);
    let snippet = pm_core::snippet_of(&snippet_decoded, crate::parse::SNIPPET);
    let flags = Flags {
        seen: !m.label_ids.iter().any(|l| l == "UNREAD"),
        flagged: m.label_ids.iter().any(|l| l == "STARRED"),
        draft: m.label_ids.iter().any(|l| l == "DRAFT"),
        ..Flags::default()
    };
    let thr = m.thread_id.as_deref().filter(|s| !s.is_empty()).unwrap_or(&m.id);
    let meta = MessageMeta {
        id: message_id(account, &mailbox.remote_name, &m.id),
        account: account.clone(),
        mailbox: mailbox.id.clone(),
        uid: 0,
        remote_id: Some(m.id.clone()),
        message_id: parsed.message_id,
        in_reply_to: parsed.in_reply_to,
        references: parsed.references,
        thread: thread_id(thr),
        from: parsed.from,
        to: parsed.to,
        cc: parsed.cc,
        subject: parsed.subject,
        snippet,
        date,
        flags,
        size: m.size_estimate,
        has_attachments,
    };
    (meta, parsed.auth_results)
}

fn decode_base64url_raw(encoded: &str) -> Result<Vec<u8>> {
    let trimmed = encoded.trim().trim_end_matches('=');
    base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(trimmed).map_err(|_| Error::Other("Gmail: invalid raw message encoding".into()))
}

/// Decodes common HTML entities Gmail puts inside `Message.snippet` (`&#39;`, `&amp;`, `&quot;`,
/// `&lt;`, `&gt;`, `&apos;`, `&nbsp;`, and numeric character references) without panicking on
/// literal ampersands.
fn decode_html_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_owned();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        if let Some(semi) = after.find(';').filter(|&n| n > 0 && n <= 10) {
            let entity = &after[..semi];
            let decoded = match entity {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some(' '),
                _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                    u32::from_str_radix(&entity[2..], 16).ok().and_then(char::from_u32)
                }
                _ if entity.starts_with('#') => entity[1..].parse::<u32>().ok().and_then(char::from_u32),
                _ => None,
            };
            if let Some(ch) = decoded {
                out.push(ch);
                rest = &after[semi + 1..];
                continue;
            }
        }
        out.push('&');
        rest = after;
    }
    out.push_str(rest);
    out
}

fn encode_segment(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn parse_google_error(bytes: &[u8]) -> Option<GoogleApiErrorBody> {
    serde_json::from_slice::<GoogleApiErrorEnvelope>(bytes).ok().and_then(|e| e.error)
}

fn error_reasons(body: Option<&GoogleApiErrorBody>) -> Vec<&str> {
    let Some(b) = body else { return Vec::new() };
    let mut out: Vec<&str> = b.errors.iter().filter_map(|i| i.reason.as_deref()).collect();
    out.extend(b.details.iter().filter_map(|d| d.reason.as_deref()));
    out
}

fn is_rate_limited(status: reqwest::StatusCode, body: Option<&GoogleApiErrorBody>) -> bool {
    if status.as_u16() == 429 {
        return true;
    }
    status.as_u16() == 403 && error_reasons(body).iter().any(|r| matches!(*r, "rateLimitExceeded" | "userRateLimitExceeded"))
}

fn parse_retry_after_opt(headers: &reqwest::header::HeaderMap) -> Option<u64> {
    headers.get("retry-after").and_then(|v| v.to_str().ok()).and_then(|v| v.trim().parse::<u64>().ok()).filter(|&s| s > 0)
}

/// Computes exponential backoff (1, 2, 4, 8, 16, 32, 64 s) with ±20% jitter, or honors an explicit
/// `Retry-After` header (capped at 64 s).
pub(crate) fn rate_limit_backoff(attempt: u32, retry_after: Option<u64>, jitter_unit: f64) -> Duration {
    if let Some(ra) = retry_after.filter(|&s| s > 0) {
        return Duration::from_secs(ra.min(MAX_BACKOFF_SECS));
    }
    let base = (1u64 << attempt.min(6)).min(MAX_BACKOFF_SECS) as f64;
    let u = jitter_unit.clamp(0.0, 1.0);
    let secs = (base * (0.8 + 0.4 * u)).min(MAX_BACKOFF_SECS as f64);
    Duration::from_secs_f64(secs.max(0.001))
}

fn random_unit() -> f64 {
    static COUNTER: AtomicU64 = AtomicU64::new(1);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let h = RandomState::new().hash_one(n);
    (h as f64) / (u64::MAX as f64)
}

/// Maps a non-success Gmail REST API response to a Penmail [`Error`].
///
/// Never copies Google's `error.message` or `errors[*].message` into the returned error string,
/// because Google can echo request queries or addresses in it (GOOGLE_VERIFICATION.md §4 rule 7).
fn check(status: reqwest::StatusCode, headers: &reqwest::header::HeaderMap, body: Option<&GoogleApiErrorBody>) -> Error {
    let reasons = error_reasons(body);
    let api_status = body.and_then(|b| b.status.as_deref());
    let code = status.as_u16();

    let no_gmail = code == 400
        && (reasons.contains(&"failedPrecondition")
            || api_status == Some("FAILED_PRECONDITION")
            || body.is_some_and(|b| {
                b.message.as_deref().is_some_and(|m| m.to_ascii_lowercase().contains("mail service not enabled"))
                    || b.errors
                        .iter()
                        .any(|i| i.message.as_deref().is_some_and(|m| m.to_ascii_lowercase().contains("mail service not enabled")))
            }));
    if no_gmail {
        return Error::Invalid("This Google account has no Gmail mailbox".into());
    }
    if code == 401 {
        return Error::Login("Google needs you to sign in again".into());
    }
    if is_rate_limited(status, body) {
        return Error::RateLimited {
            provider: "Gmail".into(),
            host: "gmail.googleapis.com".into(),
            retry_after_secs: parse_retry_after_opt(headers).unwrap_or(60),
            detail: "Gmail rate limit reached".into(),
        };
    }
    if code == 403
        && (reasons.iter().any(|r| matches!(*r, "insufficientPermissions" | "ACCESS_TOKEN_SCOPE_INSUFFICIENT"))
            || api_status == Some("PERMISSION_DENIED"))
    {
        return Error::Other("Penmail needs permission to read, organise and send your Gmail".into());
    }
    if code == 404 {
        return Error::Other("Gmail: not found (HTTP 404)".into());
    }
    if code >= 500 || reasons.contains(&"backendError") {
        let reported = if code >= 500 { code } else { 503 };
        return Error::Other(format!("Gmail: HTTP {reported}"));
    }
    Error::Other(format!("Gmail: HTTP {code}"))
}

#[cfg(test)]
mod tests;
