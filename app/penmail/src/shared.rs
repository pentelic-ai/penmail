//! Microsoft 365 shared mailboxes: domain helpers, sync cadence, stagger, plan-batch math,
//! and UI state for consent, suggestions, probing, warnings, and send-denied recovery.

use std::collections::{BTreeMap, HashSet};
use std::time::Duration;

use pm_core::AccountId;
use rune::TextEdit;

/// Key/value store keys for per-device Graph sign-in facts and shared-mailbox UX state.
pub mod keys {
    use pm_core::AccountId;

    pub fn graph_scopes(parent: &AccountId) -> String {
        format!("graph.scopes.{parent}")
    }

    pub fn graph_tenant(parent: &AccountId) -> String {
        format!("graph.tenant.{parent}")
    }

    pub fn dismissed_suggestions(parent: &AccountId) -> String {
        format!("shared.dismissed.{parent}")
    }

    pub fn banner_dismissed(parent: &AccountId) -> String {
        format!("shared.banner_dismissed.{parent}")
    }

    pub const COLLAPSED_GROUPS: &str = "pref.shared_collapsed";
}

/// Polling tier for a shared mailbox (§6 of DESIGN.md).
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SharedTier {
    /// Mailbox selected in sidebar, one of its threads open, or new mail in the last 10 min.
    Hot,
    /// Default while Penmail is frontmost.
    Warm,
    /// Background > 15 min, Low Power Mode, or > 12 shared mailboxes and untouched for 7 days.
    Cold,
}

/// Which synced folders a shared-mailbox poll pass checks.
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FolderSet {
    InboxOnly,
    AllSynced,
}

/// Pure cadence function for shared mailboxes: returns `(poll_interval, folders_to_sync)`.
/// Pass 0 is always `AllSynced` (initial sync); subsequent passes sync other folders every 5th
/// pass on Hot/Warm and every 3rd pass on Cold.
#[cfg_attr(not(test), allow(dead_code))]
pub fn shared_cadence(tier: SharedTier, pass_no: u64) -> (Duration, FolderSet) {
    match tier {
        SharedTier::Hot => {
            let folders = if pass_no == 0 || pass_no.is_multiple_of(5) { FolderSet::AllSynced } else { FolderSet::InboxOnly };
            (Duration::from_secs(60), folders)
        }
        SharedTier::Warm => {
            let folders = if pass_no == 0 || pass_no.is_multiple_of(5) { FolderSet::AllSynced } else { FolderSet::InboxOnly };
            (Duration::from_secs(180), folders)
        }
        SharedTier::Cold => {
            let folders = if pass_no == 0 || pass_no.is_multiple_of(3) { FolderSet::AllSynced } else { FolderSet::InboxOnly };
            (Duration::from_secs(600), folders)
        }
    }
}

/// Deterministic stagger offset in `[0, period)` derived from the account id so many shared
/// mailboxes never poll in the same second.
pub fn stagger_offset(id: &AccountId, period: Duration) -> Duration {
    let ms = period.as_millis() as u64;
    if ms <= 1 {
        return Duration::ZERO;
    }
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in id.as_str().as_bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    // MurmurHash3 64-bit finalizer so short sequential ids spread evenly across the period.
    h ^= h >> 33;
    h = h.wrapping_mul(0xff51_afd7_ed55_8ccd);
    h ^= h >> 33;
    h = h.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
    h ^= h >> 33;
    Duration::from_millis(h % ms)
}

/// Retry cadence for `NoAccess` / `NotFound` errors on a shared mailbox: 6 h for the first three
/// attempts, then daily (Exchange Full Access grants can take hours to propagate).
pub fn no_access_retry_delay(consecutive_failures: u32) -> Duration {
    if consecutive_failures >= 3 { Duration::from_secs(24 * 3600) } else { Duration::from_secs(6 * 3600) }
}

/// How many mailboxes in a batch fit within the user's current plan limit (option A: 1 : 1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlanBatch {
    pub fits: usize,
    pub overflow: usize,
}

pub fn plan_batch(used: u32, limit: Option<u32>, adding: usize) -> PlanBatch {
    match limit {
        None => PlanBatch { fits: adding, overflow: 0 },
        Some(lim) => {
            let remaining = lim.saturating_sub(used) as usize;
            let fits = adding.min(remaining);
            PlanBatch { fits, overflow: adding - fits }
        }
    }
}

/// Splits a pasted list of addresses (newline, comma, semicolon, or whitespace separated),
/// normalising to lowercase and preserving first-seen order.
pub fn parse_address_list(input: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for raw in input.split(|c: char| c.is_whitespace() || matches!(c, ',' | ';')) {
        let cleaned = raw.trim().trim_matches(|c| matches!(c, '<' | '>' | '"' | '\'')).to_ascii_lowercase();
        if !cleaned.is_empty() && seen.insert(cleaned.clone()) {
            out.push(cleaned);
        }
    }
    out
}

/// Derives a clean default display name from a shared mailbox's local part ("support" -> "Support",
/// "client-intake" -> "Client Intake").
pub fn default_display_name(address: &str) -> String {
    let local = address.split('@').next().unwrap_or(address).trim();
    let words: Vec<String> = local
        .split(['.', '-', '_', '+'])
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut chars = w.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str().to_lowercase()),
                None => String::new(),
            }
        })
        .collect();
    if words.is_empty() { address.to_owned() } else { words.join(" ") }
}

/// Step-up consent state for one Microsoft 365 work or school parent account.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum SharedConsentState {
    #[default]
    NotConsented,
    Waiting {
        seq: u64,
        url: Option<String>,
        received: bool,
        started_at: Option<f64>,
        focus_returned_at: Option<f64>,
        abandoned: bool,
        open_sheet_on_grant: bool,
    },
    Granted,
    NeedsAdmin {
        tenant: Option<String>,
    },
    Failed(String),
}

/// Per-parent Graph metadata loaded from local `kv` (never synced via vault).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SharedParentMeta {
    pub is_work_or_school: bool,
    pub tenant: Option<String>,
    pub has_shared_scopes: bool,
    pub consent: SharedConsentState,
    pub banner_dismissed: bool,
}

/// One verified candidate mailbox suggested from local mail headers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SharedSuggestion {
    pub email: String,
    pub name: Option<String>,
    pub reason: String,
    pub total: u32,
    pub unread: u32,
    pub selected: bool,
}

/// Verification status for one row in the Add Shared Mailbox sheet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProbeStatus {
    Checking,
    Opens { total: u32, unread: u32 },
    NoAccess,
    NotFound { domain: String },
    AlreadyAdded { via: String },
    Invalid,
    Failed(String),
}

impl ProbeStatus {
    pub fn can_add(&self) -> bool {
        matches!(self, Self::Opens { .. })
    }
}

/// One typed or pasted address row in the Add Shared Mailbox sheet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProbeRow {
    pub email: String,
    pub status: ProbeStatus,
}

/// State of the "Add shared mailbox" modal sheet.
#[derive(Clone, Debug)]
pub struct SharedSheetState {
    pub parent_id: AccountId,
    pub parent_email: String,
    pub input: TextEdit,
    pub rows: Vec<ProbeRow>,
    pub busy: bool,
    pub adding: bool,
    pub error: Option<String>,
    pub probe_seq: u64,
}

impl SharedSheetState {
    pub fn new(parent_id: AccountId, parent_email: String) -> Self {
        Self { parent_id, parent_email, input: TextEdit::new(""), rows: Vec::new(), busy: false, adding: false, error: None, probe_seq: 0 }
    }

    pub fn verified_addresses(&self) -> Vec<String> {
        self.rows.iter().filter(|r| r.status.can_add()).map(|r| r.email.clone()).collect()
    }
}

/// Non-auth warning category for a shared mailbox (never triggers parent reconnect).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SharedWarningKind {
    NoAccess,
    NotFound,
    Consent { admin: bool },
}

/// Per-account warning row rendered in the inbox banner strip for a shared mailbox.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SharedWarning {
    pub account: AccountId,
    pub parent: AccountId,
    pub email: String,
    pub parent_email: String,
    pub color: u8,
    pub kind: SharedWarningKind,
    pub dismissed: bool,
}

/// Banner shown when sending from a shared mailbox returned `ErrorSendAsDenied`.
/// Never falls back silently to the parent address; the user explicitly clicks the button.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SendDeniedPrompt {
    pub draft_id: String,
    pub shared_account: AccountId,
    pub shared_email: String,
    pub parent_account: AccountId,
    pub parent_email: String,
}

/// Shared-mailbox UI state held on [`crate::state::AppState`].
#[derive(Clone, Debug, Default)]
pub struct SharedUiState {
    /// Per-parent Graph tenant/consent metadata.
    pub parents: BTreeMap<AccountId, SharedParentMeta>,
    /// Verified local-header suggestions per parent account.
    pub suggestions: BTreeMap<AccountId, Vec<SharedSuggestion>>,
    /// Parents currently running background suggestion discovery.
    pub suggestions_busy: HashSet<AccountId>,
    /// Active "Add shared mailbox" sheet, when open.
    pub sheet: Option<SharedSheetState>,
    /// Sidebar shared-mailbox group collapse overrides (keyed by parent id).
    /// When absent, groups with > 3 children default to collapsed.
    pub sidebar_collapsed: BTreeMap<AccountId, bool>,
    /// Open row action menu in Settings > Account Detail > Shared mailboxes.
    pub row_menu: Option<AccountId>,
    /// Confirmation modal before removing a parent that has shared children.
    pub confirm_remove_parent: Option<AccountId>,
    /// Confirmation modal before removing a shared child mailbox.
    pub confirm_remove_child: Option<AccountId>,
    /// Onboarding: dismissed the shared-mailbox suggestions card.
    pub onboarding_dismissed: bool,
    /// Onboarding: user clicked "Allow access" and we are waiting for consent or suggestions.
    pub onboarding_waiting_suggestions: Option<AccountId>,
}

impl SharedUiState {
    /// Whether the shared-mailbox group under `parent` is currently collapsed in the sidebar.
    pub fn is_group_collapsed(&self, parent: &AccountId, child_count: usize) -> bool {
        if let Some(&saved) = self.sidebar_collapsed.get(parent) { saved } else { child_count > 3 }
    }

    pub fn parent_meta(&self, parent: &AccountId) -> SharedParentMeta {
        self.parents.get(parent).cloned().unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use pm_core::{Account, AccountId, Mailbox, MailboxId, MailboxRole, ProviderKind, SendMode};
    use pm_crypto::keychain::{Memory, Scope, Shared};
    use pm_sync::{DeltaRequest, Provider};
    use serde_json::json;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;
    use crate::provider::protocol_label;
    use crate::settings::AccountPrefs;

    #[test]
    fn shared_cadence_tiers() {
        assert_eq!(shared_cadence(SharedTier::Hot, 0), (Duration::from_secs(60), FolderSet::AllSynced));
        assert_eq!(shared_cadence(SharedTier::Hot, 1), (Duration::from_secs(60), FolderSet::InboxOnly));
        assert_eq!(shared_cadence(SharedTier::Hot, 5), (Duration::from_secs(60), FolderSet::AllSynced));

        assert_eq!(shared_cadence(SharedTier::Warm, 0), (Duration::from_secs(180), FolderSet::AllSynced));
        assert_eq!(shared_cadence(SharedTier::Warm, 2), (Duration::from_secs(180), FolderSet::InboxOnly));
        assert_eq!(shared_cadence(SharedTier::Warm, 5), (Duration::from_secs(180), FolderSet::AllSynced));

        assert_eq!(shared_cadence(SharedTier::Cold, 0), (Duration::from_secs(600), FolderSet::AllSynced));
        assert_eq!(shared_cadence(SharedTier::Cold, 1), (Duration::from_secs(600), FolderSet::InboxOnly));
        assert_eq!(shared_cadence(SharedTier::Cold, 3), (Duration::from_secs(600), FolderSet::AllSynced));
    }

    #[test]
    fn stagger_offsets_are_spread_out() {
        let period = Duration::from_secs(180);
        let offsets: Vec<u64> = (0..12).map(|i| stagger_offset(&AccountId::new(format!("shared-{i}")), period).as_secs()).collect();
        let unique: HashSet<u64> = offsets.iter().copied().collect();
        assert!(unique.len() >= 10, "expected spread stagger offsets, got {offsets:?}");
        let min = *offsets.iter().min().unwrap();
        let max = *offsets.iter().max().unwrap();
        assert!(max - min >= 90, "offsets should span at least half the period: {offsets:?}");
        assert!(offsets.iter().all(|&o| o < 180));
    }

    #[test]
    fn notification_default_is_off_for_children() {
        let parent_prefs = AccountPrefs::for_account(false);
        let child_prefs = AccountPrefs::for_account(true);
        assert!(parent_prefs.notifications);
        assert!(!child_prefs.notifications);
        assert!(child_prefs.in_all_inboxes);
        assert_eq!(child_prefs.sync_window, crate::settings::SyncWindow::Months6);
    }

    #[test]
    fn plan_batch_helper_splits_fit_and_overflow() {
        assert_eq!(plan_batch(2, Some(3), 3), PlanBatch { fits: 1, overflow: 2 });
        assert_eq!(plan_batch(3, Some(3), 2), PlanBatch { fits: 0, overflow: 2 });
        assert_eq!(plan_batch(1, Some(3), 2), PlanBatch { fits: 2, overflow: 0 });
        assert_eq!(plan_batch(10, None, 5), PlanBatch { fits: 5, overflow: 0 });
    }

    #[test]
    fn protocol_label_for_child() {
        let child = Account {
            id: AccountId::new("child-1"),
            provider: ProviderKind::Graph,
            email: "support@northwind.example".into(),
            display_name: Some("Support".into()),
            color: 2,
            imap: None,
            aliases: vec![],
            parent: Some(AccountId::new("parent-1")),
            send_mode: SendMode::SendAs,
        };
        assert_eq!(protocol_label(&child, None, child.is_shared()), "Microsoft 365 · Shared · OAuth 2.0");
    }

    #[test]
    fn parse_address_list_handles_newlines_commas_and_dupes() {
        let list = parse_address_list(
            "Support@northwind.example, billing@northwind.example;\n<legal@northwind.example>  support@northwind.example",
        );
        assert_eq!(list, vec!["support@northwind.example", "billing@northwind.example", "legal@northwind.example"]);
    }

    async fn spawn_mock_graph(token_calls: Arc<AtomicUsize>, graph_calls: Arc<AtomicUsize>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://{addr}");
        let base_srv = base.clone();
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let tc = token_calls.clone();
                let gc = graph_calls.clone();
                let base_conn = base_srv.clone();
                tokio::spawn(async move {
                    let mut buf = Vec::with_capacity(2048);
                    let mut tmp = [0u8; 1024];
                    let header_end = loop {
                        let Ok(n) = sock.read(&mut tmp).await else { return };
                        if n == 0 {
                            return;
                        }
                        buf.extend_from_slice(&tmp[..n]);
                        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            break pos + 4;
                        }
                    };
                    let (verb, target, content_len) = {
                        let head = String::from_utf8_lossy(&buf[..header_end]);
                        let mut lines = head.lines();
                        let req_line = lines.next().unwrap_or("");
                        let mut parts = req_line.split_whitespace();
                        let verb = parts.next().unwrap_or("").to_owned();
                        let target = parts.next().unwrap_or("/").to_owned();
                        let content_len: usize = lines
                            .find_map(|l| {
                                let (k, v) = l.split_once(':')?;
                                k.eq_ignore_ascii_case("content-length").then(|| v.trim().parse().ok()).flatten()
                            })
                            .unwrap_or(0);
                        (verb, target, content_len)
                    };
                    while buf.len() < header_end + content_len {
                        let Ok(n) = sock.read(&mut tmp).await else { break };
                        if n == 0 {
                            break;
                        }
                        buf.extend_from_slice(&tmp[..n]);
                    }
                    let path_only = target.split('?').next().unwrap_or(&target);
                    let body = if verb == "POST" && path_only == "/token" {
                        tc.fetch_add(1, Ordering::SeqCst);
                        json!({
                            "token_type": "Bearer",
                            "expires_in": 3600,
                            "access_token": "at-warm",
                            "refresh_token": "rt-warm",
                            "scope": pm_sync::graph::oauth::scopes(true)
                        })
                        .to_string()
                    } else if verb == "GET" && path_only.ends_with("/messages/delta") {
                        gc.fetch_add(1, Ordering::SeqCst);
                        json!({
                            "value": [],
                            "@odata.deltaLink": format!("{base_conn}{path_only}?$deltatoken=dt-next")
                        })
                        .to_string()
                    } else {
                        let resp = "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                        let _ = sock.write_all(resp.as_bytes()).await;
                        return;
                    };
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                });
            }
        });
        base
    }

    /// Acceptance check: 12 shared mailboxes over 10 simulated minutes of Warm tier make
    /// fewer than 100 Graph calls and at most 1 token call.
    #[tokio::test]
    async fn twelve_shared_mailboxes_warm_tier_ten_minutes_budget() {
        let token_calls = Arc::new(AtomicUsize::new(0));
        let graph_calls = Arc::new(AtomicUsize::new(0));
        let base = spawn_mock_graph(token_calls.clone(), graph_calls.clone()).await;

        let parent = Account {
            id: AccountId::new("warm-parent"),
            provider: ProviderKind::Graph,
            email: "alex@northwind.example".into(),
            display_name: Some("Alex".into()),
            color: 0,
            imap: None,
            aliases: vec![],
            parent: None,
            send_mode: SendMode::Unknown,
        };
        let secrets: Shared = Arc::new(Memory::new());
        secrets.set(&parent.credential_service(), &parent.email, b"rt-0", Scope::Device).unwrap();
        let token_url = format!("{base}/token");
        let ts = pm_sync::token_source_with_url(&parent, &secrets, &token_url, &pm_sync::graph::oauth::scopes(true)).unwrap();
        let http = reqwest::Client::new();

        let roles = [
            ("AQInbox", "Inbox", MailboxRole::Inbox),
            ("AQSent", "Sent Items", MailboxRole::Sent),
            ("AQDrafts", "Drafts", MailboxRole::Drafts),
            ("AQArchive", "Archive", MailboxRole::Archive),
            ("AQTrash", "Deleted Items", MailboxRole::Trash),
        ];

        let mut providers = Vec::new();
        let mut mailboxes = Vec::new();
        for i in 0..12 {
            let addr = format!("team{i}@northwind.example");
            let id = AccountId::new(format!("warm-child-{i}"));
            let mut mbs = Vec::new();
            for (fid, name, role) in roles {
                mbs.push(Mailbox {
                    id: MailboxId::for_remote(&id, fid),
                    account: id.clone(),
                    remote_name: fid.into(),
                    name: name.into(),
                    role,
                    uid_validity: None,
                    unread: 0,
                    total: 0,
                });
            }
            let p = pm_sync::graph::GraphProvider::new(id, ts.clone(), http.clone()).with_base(base.clone()).for_mailbox(&addr).unwrap();
            providers.push((addr, p));
            mailboxes.push(mbs);
        }

        // Simulate 10 minutes (600 s) of steady-state Warm tier (pass_no starts at 1, folders already
        // cached and delta tokens established from first sync).
        let window_secs = 600u64;
        for (i, ((addr, p), mbs)) in providers.iter().zip(&mailboxes).enumerate() {
            let encoded = addr.replace('@', "%40");
            let mut t = stagger_offset(&AccountId::new(format!("warm-child-{i}")), Duration::from_secs(180)).as_secs();
            let mut pass_no = 1u64;
            while t < window_secs {
                let (period, folder_set) = shared_cadence(SharedTier::Warm, pass_no);
                let reqs: Vec<DeltaRequest> = mbs
                    .iter()
                    .filter(|m| matches!(folder_set, FolderSet::AllSynced) || m.role == MailboxRole::Inbox)
                    .map(|m| DeltaRequest {
                        mailbox: m.clone(),
                        state: Default::default(),
                        lowest_uid: None,
                        token: Some(format!("{base}/users/{encoded}/mailFolders/{}/messages/delta?$deltatoken=dt-0", m.remote_name)),
                        oldest_date: None,
                        oldest_remote_id: None,
                    })
                    .collect();
                p.sync_deltas(&reqs, 200).await.unwrap();
                pass_no += 1;
                t += period.as_secs();
            }
        }

        let total_graph = graph_calls.load(Ordering::SeqCst);
        let total_tokens = token_calls.load(Ordering::SeqCst);
        assert!(total_graph < 100, "expected < 100 Graph calls over 10 min warm tier, got {total_graph}");
        assert!(total_tokens <= 1, "expected <= 1 token call over 10 min warm tier, got {total_tokens}");
    }

    #[test]
    fn in_all_inboxes_false_hides_child_from_all_inboxes_only() {
        let mut s = crate::state::AppState::new();
        crate::sample::inbox(&mut s);
        let child_id = s.accounts[1].id.clone();
        s.accounts[1].parent = Some(s.accounts[0].id.clone());
        s.set_folder(crate::state::Folder::AllInboxes);
        assert!(s.items.iter().any(|t| t.meta.account == child_id), "baseline includes child in All Inboxes");

        s.toggle_account_in_all_inboxes(&child_id);
        assert!(!s.account_in_all_inboxes(&child_id));
        s.set_folder(crate::state::Folder::AllInboxes);
        assert!(s.items.iter().all(|t| t.meta.account != child_id), "child should be hidden from All Inboxes");

        s.set_folder(crate::state::Folder::Account(child_id.clone()));
        assert!(s.items.iter().any(|t| t.meta.account == child_id), "child mailbox folder still shows its own threads");
    }

    #[test]
    fn shared_sheet_probes_three_addresses_and_adds_only_verified() {
        let mut s = crate::state::AppState::new();
        crate::sample::shared_settings_detail(&mut s);
        let pid = AccountId::new("m365-parent");
        let before = s.accounts.len();
        s.open_shared_sheet(&pid);
        s.shared.sheet.as_mut().unwrap().input =
            rune::TextEdit::new("intake@fernhill.example\ndenied@fernhill.example\nmissing@fernhill.example");
        s.probe_shared_sheet_input();
        let rows = &s.shared.sheet.as_ref().unwrap().rows;
        assert_eq!(rows.len(), 3);
        assert!(matches!(rows[0].status, ProbeStatus::Opens { .. }));
        assert_eq!(rows[1].status, ProbeStatus::NoAccess);
        assert!(matches!(rows[2].status, ProbeStatus::NotFound { .. }));
        let verified = s.shared.sheet.as_ref().unwrap().verified_addresses();
        assert_eq!(verified, vec!["intake@fernhill.example"]);

        s.add_shared_mailboxes(&pid, verified.into_iter().map(|e| (e, None)).collect());
        assert_eq!(s.accounts.len(), before + 1);
        assert!(s.accounts.iter().any(|a| a.email == "intake@fernhill.example" && a.parent.as_ref() == Some(&pid)));
        assert!(!s.accounts.iter().any(|a| a.email == "denied@fernhill.example"));
        assert!(!s.accounts.iter().any(|a| a.email == "missing@fernhill.example"));
    }

    #[test]
    fn free_tier_batch_adds_fitting_mailboxes_and_opens_limit_sheet() {
        let mut s = crate::state::AppState::new();
        crate::sample::shared_settings_detail(&mut s);
        s.accounts.truncate(2);
        if let Some(me) = s.me.as_mut() {
            me.plan = "free".into();
            me.plan_limits.mailboxes = Some(3);
        }
        let pid = AccountId::new("m365-parent");
        s.add_shared_mailboxes(
            &pid,
            vec![("one@fernhill.example".into(), None), ("two@fernhill.example".into(), None), ("three@fernhill.example".into(), None)],
        );
        assert_eq!(s.accounts.len(), 3, "Free limit of 3 allows only 1 more mailbox");
        assert!(s.accounts.iter().any(|a| a.email == "one@fernhill.example"));
        assert!(!s.accounts.iter().any(|a| a.email == "two@fernhill.example"));
        assert!(matches!(s.limit, Some(crate::account::Limit::Mailboxes { used: 3, limit: 3, .. })));
    }

    #[test]
    fn personal_microsoft_account_is_not_work_or_school() {
        let mut s = crate::state::AppState::new();
        s.accounts.push(Account {
            id: AccountId::new("personal-ms"),
            provider: ProviderKind::Graph,
            email: "alex.rivera@outlook.com".into(),
            display_name: Some("Alex".into()),
            color: 0,
            imap: None,
            aliases: vec![],
            parent: None,
            send_mode: SendMode::Unknown,
        });
        assert!(!s.is_work_or_school_graph(&s.accounts[0]));
        assert!(s.first_work_graph_parent().is_none());
    }

    #[test]
    fn compose_readonly_shared_mailbox_blocks_send_until_parent_confirmed() {
        let mut s = crate::state::AppState::new();
        crate::sample::shared_compose(&mut s);
        assert!(s.pending.is_none());
        // Attempting to send while SendMode::None is active must not queue a send.
        s.send_compose();
        assert!(s.pending.is_none(), "read-only shared mailbox must not send silently");
        assert!(s.compose.as_ref().and_then(|c| c.error.as_ref()).is_some());

        // Explicit user confirmation switches From to parent and sends.
        s.switch_compose_to_parent_and_send();
        assert_eq!(s.pending.as_ref().map(|p| p.from.as_str()), Some("alex@fernhill.example"));
    }

    #[test]
    fn sidebar_group_collapses_when_more_than_three_children() {
        let mut s = crate::state::AppState::new();
        crate::sample::shared_sidebar(&mut s);
        let p_three = AccountId::new("m365-parent");
        let p_five = AccountId::new("m365-harbor");
        assert!(!s.shared.is_group_collapsed(&p_three, 3));
        assert!(s.shared.is_group_collapsed(&p_five, 5));
        s.toggle_shared_group(&p_five);
        assert!(!s.shared.is_group_collapsed(&p_five, 5));
    }
}
