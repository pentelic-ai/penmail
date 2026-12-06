//! Search workspace state: facets, recent searches (device-only), saved searches (Plus,
//! vault-synced), query timing, and sample-mode matching + did-you-mean helpers.

use std::collections::{BTreeMap, HashMap};

use pm_core::{Account, AccountId, MessageId};
use pm_store::ListItem;
use pm_store::query::{self, Query, Suggestion};
use serde::{Deserialize, Serialize};

/// A recent search kept locally on this Mac only (`pref.recent_searches`, never synced).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecentSearch {
    pub query: String,
    pub hits: usize,
}

/// A pinned saved search (Penmail Plus, synced through the encrypted vault).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedSearch {
    pub id: String,
    pub name: String,
    pub query: String,
    #[serde(default)]
    pub position: usize,
    /// Cached hit count for display in search suggest (not persisted).
    #[serde(skip)]
    pub hits: Option<usize>,
}

/// Result sort order in the Search workspace.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SearchSort {
    #[default]
    Newest,
    Oldest,
}

impl SearchSort {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Newest => "Newest first",
            Self::Oldest => "Oldest first",
        }
    }

    pub const fn toggle(self) -> Self {
        match self {
            Self::Newest => Self::Oldest,
            Self::Oldest => Self::Newest,
        }
    }
}

/// One checkbox row in the Search workspace left Facets column (`CmdFacetRow`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchFacet {
    pub key: String,
    pub label: String,
    /// Operator token to toggle/set (e.g. `"account:billing@northwind.example"`, `"after:7d"`).
    pub token: String,
    pub count: usize,
    pub checked: bool,
    pub hue: Option<u8>,
}

/// Facet groups for the Search workspace left column.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchFacets {
    pub total: usize,
    pub active_count: usize,
    pub accounts: Vec<SearchFacet>,
    pub dates: Vec<SearchFacet>,
    pub has: Vec<SearchFacet>,
    pub folders: Vec<SearchFacet>,
}

/// State owned by the Search workspace, Search Suggest, and Search No Results screens.
#[derive(Clone, Debug)]
pub struct SearchState {
    /// Whether the dedicated Search workspace / Suggest surface is open (even with empty query).
    pub open: bool,
    /// Whether the left Facets column is visible in Search results.
    pub filters_open: bool,
    pub sort: SearchSort,
    /// Measured search execution duration in milliseconds.
    pub elapsed_ms: u32,
    /// Total locally indexed messages (for local index telemetry footer).
    pub indexed_total: u64,
    /// Local device-only recent searches (newest first).
    pub recent: Vec<RecentSearch>,
    /// Plus saved searches (vault-synced).
    pub saved: Vec<SavedSearch>,
    /// Keyboard selection index on the Search Suggest screen (indexes `recent` then `saved`).
    pub suggest_selected: usize,
    /// Spelling suggestion from FTS vocabulary when results are empty.
    pub did_you_mean: Option<Suggestion>,
    /// Computed facet counts for the current query.
    pub facets: SearchFacets,
    /// Narrow scope account when searching from a single-account folder (used by `states-07`).
    pub scope_account: Option<AccountId>,
    /// Whether narrow Inbox-only scope chip is active on empty search results.
    pub inbox_only: bool,
    /// Optional sample-only metadata: attachment `(filename, size_label)` per message id.
    pub sample_attachments: HashMap<MessageId, (String, String)>,
    /// Optional sample-only metadata: display labels per message id.
    pub sample_labels: HashMap<MessageId, Vec<String>>,
    /// Optional sample-only metadata: folder name override per message id.
    pub sample_folders: HashMap<MessageId, String>,
    /// Optional sample-only override for result counts displayed in high-density reference scenes.
    pub sample_account_totals: HashMap<AccountId, usize>,
    /// Optional sample-only override for total hit count label.
    pub sample_total_hits: Option<usize>,
    /// Optional sample-only override for the index size label (e.g. "1.4 GB on disk").
    pub sample_disk_note: Option<String>,
}

impl Default for SearchState {
    fn default() -> Self {
        Self {
            open: false,
            filters_open: true,
            sort: SearchSort::Newest,
            elapsed_ms: 0,
            indexed_total: 0,
            recent: Vec::new(),
            saved: Vec::new(),
            suggest_selected: 0,
            did_you_mean: None,
            facets: SearchFacets::default(),
            scope_account: None,
            inbox_only: false,
            sample_attachments: HashMap::new(),
            sample_labels: HashMap::new(),
            sample_folders: HashMap::new(),
            sample_account_totals: HashMap::new(),
            sample_total_hits: None,
            sample_disk_note: None,
        }
    }
}

pub const MAX_RECENT_SEARCHES: usize = 12;

impl SearchState {
    /// Records a non-empty executed query into device-only recent history (deduped, newest first).
    pub fn record_recent(&mut self, query: &str, hits: usize) {
        let q = query.trim();
        if q.is_empty() {
            return;
        }
        self.recent.retain(|r| !r.query.eq_ignore_ascii_case(q));
        self.recent.insert(0, RecentSearch { query: q.to_owned(), hits });
        self.recent.truncate(MAX_RECENT_SEARCHES);
    }

    /// Removes the recent search at `idx` (returns true if removed).
    pub fn remove_recent(&mut self, idx: usize) -> bool {
        if idx < self.recent.len() {
            self.recent.remove(idx);
            let total = self.recent.len() + self.saved.len();
            if total == 0 {
                self.suggest_selected = 0;
            } else if self.suggest_selected >= total {
                self.suggest_selected = total - 1;
            }
            true
        } else {
            false
        }
    }

    /// Adds or updates a saved search by query text, returning the saved entry.
    pub fn upsert_saved(&mut self, name: String, query: String) -> SavedSearch {
        let q = query.trim().to_owned();
        if let Some(existing) = self.saved.iter_mut().find(|s| s.query.eq_ignore_ascii_case(&q)) {
            existing.name = name;
            return existing.clone();
        }
        let id = format!("ss-{}", pm_crypto::random_token(6).unwrap_or_else(|_| self.saved.len().to_string()));
        let entry = SavedSearch { id, name, query: q, position: self.saved.len(), hits: None };
        self.saved.push(entry.clone());
        entry
    }

    /// Derives a short human-readable title for a newly saved search query.
    pub fn default_saved_name(query: &str) -> String {
        let parsed = query::parse(query);
        if let Some(w) = parsed.words.first() {
            let mut chars = w.chars();
            if let Some(first) = chars.next() {
                return format!("{}{}", first.to_uppercase(), chars.as_str());
            }
        }
        if let Some(f) = parsed.from.first() {
            return format!("From {f}");
        }
        if let Some(a) = parsed.account.first() {
            return format!("Account {a}");
        }
        let trimmed = query.trim();
        if trimmed.len() > 28 { format!("{}…", &trimmed[..27]) } else { trimmed.to_owned() }
    }

    /// Returns the query string for the currently selected suggestion row (recent or saved).
    pub fn selected_suggestion_query(&self) -> Option<String> {
        if self.suggest_selected < self.recent.len() {
            self.recent.get(self.suggest_selected).map(|r| r.query.clone())
        } else {
            self.saved.get(self.suggest_selected - self.recent.len()).map(|s| s.query.clone())
        }
    }
}

// ───────────────────────────── store persistence ─────────────────────────────

/// Loads device-only recent searches from `kv` (`pref.recent_searches`).
pub fn load_recent(store: &pm_store::Store) -> Vec<RecentSearch> {
    store.kv_json(crate::account::keys::RECENT_SEARCHES).ok().flatten().unwrap_or_default()
}

/// Persists device-only recent searches into `kv` (`pref.recent_searches`).
pub fn save_recent(store: &pm_store::Store, recent: &[RecentSearch]) -> pm_store::Result<()> {
    store.set_kv_json(crate::account::keys::RECENT_SEARCHES, &recent)
}

/// Loads vault-synced saved searches from `kv` (`saved_search.*`).
pub fn load_saved(store: &pm_store::Store) -> Vec<SavedSearch> {
    let mut out: Vec<SavedSearch> = store
        .kv_prefix(crate::vault::keys::SAVED_SEARCH)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(_, v)| serde_json::from_str::<SavedSearch>(&v).ok())
        .collect();
    out.sort_by(|a, b| a.position.cmp(&b.position).then(a.id.cmp(&b.id)));
    out
}

/// Persists one saved search into `kv` (`saved_search.<id>`) so the vault syncs it.
pub fn put_saved(store: &pm_store::Store, saved: &SavedSearch) -> pm_store::Result<()> {
    store.set_kv_json(&format!("{}{}", crate::vault::keys::SAVED_SEARCH, saved.id), saved)
}

/// Deletes one saved search from `kv`.
#[allow(dead_code)]
pub fn delete_saved(store: &pm_store::Store, id: &str) -> pm_store::Result<()> {
    store.delete_kv(&format!("{}{}", crate::vault::keys::SAVED_SEARCH, id))
}

// ───────────────────────────── matching & facets ─────────────────────────────

/// Sample-mode predicate matching [`pm_store::Store::search_query_at`], including extended
/// operators (`account:`, `after:`, `before:`, `filename:`, `label:`, `has:pdf`, `has:calendar`,
/// `is:needs-reply`, `-in:`, `OR`).
pub fn sample_matches(q: &Query, item: &ListItem, accounts: &[Account], now: i64, state: &SearchState) -> bool {
    if q.is_empty() {
        return false;
    }
    if !q.or_branches.is_empty() {
        return q.or_branches.iter().any(|b| sample_matches(b, item, accounts, now, state));
    }
    let m = &item.meta;
    let lc = |s: &str| s.to_lowercase();
    let from = m.from.as_ref().map(|f| lc(&format!("{} {}", f.name.clone().unwrap_or_default(), f.email))).unwrap_or_default();
    let to =
        lc(&m.to.iter().chain(&m.cc).map(|a| format!("{} {}", a.name.clone().unwrap_or_default(), a.email)).collect::<Vec<_>>().join(" "));
    let attach_name = state.sample_attachments.get(&m.id).map(|(n, _)| lc(n)).unwrap_or_default();
    let labels = state.sample_labels.get(&m.id).map(|ls| ls.iter().map(|l| lc(l)).collect::<Vec<_>>()).unwrap_or_default();
    let folder = state.sample_folders.get(&m.id).map(|f| lc(f)).unwrap_or_else(|| "inbox".into());
    let acct_obj = accounts.iter().find(|a| a.id == m.account);
    let acct_blob = match acct_obj {
        Some(a) => lc(&format!("{} {} {}", a.email, a.display_name.as_deref().unwrap_or(""), a.provider.as_str())),
        None => lc(&item.account_email),
    };
    let all = format!("{} {from} {to} {} {attach_name} {}", lc(&m.subject), lc(&m.snippet), labels.join(" "));

    if !q.words.iter().all(|w| all.contains(&lc(w))) {
        return false;
    }
    if q.not_words.iter().any(|w| all.contains(&lc(w))) {
        return false;
    }
    if !q.from.iter().all(|v| from.contains(&lc(v))) {
        return false;
    }
    if !q.to.iter().all(|v| to.contains(&lc(v))) {
        return false;
    }
    if !q.subject.iter().all(|v| lc(&m.subject).contains(&lc(v))) {
        return false;
    }
    if !q.account.iter().all(|v| acct_blob.contains(&lc(v))) {
        return false;
    }
    if q.not_account.iter().any(|v| acct_blob.contains(&lc(v))) {
        return false;
    }
    if !q.filename.iter().all(|v| m.has_attachments && (attach_name.contains(&lc(v)) || all.contains(&lc(v)))) {
        return false;
    }
    if !q.label.iter().all(|v| labels.iter().any(|l| l.contains(v)) || folder.contains(v)) {
        return false;
    }
    if q.not_label.iter().any(|v| labels.iter().any(|l| l.contains(v)) || folder.contains(v)) {
        return false;
    }
    if let Some(h) = q.has_attachment
        && m.has_attachments != h
    {
        return false;
    }
    if let Some(pdf) = q.has_pdf {
        let is_pdf = m.has_attachments && (attach_name.contains("pdf") || all.contains("pdf"));
        if is_pdf != pdf {
            return false;
        }
    }
    if let Some(cal) = q.has_calendar {
        let is_cal = all.contains("calendar") || all.contains("invite") || attach_name.contains("ics");
        if is_cal != cal {
            return false;
        }
    }
    if let Some(u) = q.unread
        && m.unread() != u
    {
        return false;
    }
    if let Some(st) = q.starred
        && m.flags.flagged != st
    {
        return false;
    }
    if let Some(nr) = q.needs_reply {
        let from_email = m.from.as_ref().map(|f| lc(&f.email)).unwrap_or_default();
        let is_nr = folder == "inbox"
            && !m.flags.answered
            && from_email != lc(&item.account_email)
            && !from_email.starts_with("noreply")
            && !from_email.starts_with("no-reply")
            && !from_email.starts_with("notifications@");
        if is_nr != nr {
            return false;
        }
    }
    if let Some(f) = &q.folder
        && folder != *f
        && !labels.iter().any(|l| l == f)
    {
        return false;
    }
    if q.not_folder.iter().any(|f| folder == *f || labels.iter().any(|l| l == f)) {
        return false;
    }
    if let Some(a) = &q.after {
        match query::resolve_after(a, now) {
            Some(ts) if m.date >= ts => {}
            _ => return false,
        }
    }
    if let Some(b) = &q.before {
        match query::resolve_before(b, now) {
            Some(ts) if m.date < ts => {}
            _ => return false,
        }
    }
    true
}

/// Computes sample-mode Did-You-Mean from the vocabulary of `all_items`.
pub fn sample_did_you_mean(
    raw_query: &str,
    all_items: &[ListItem],
    accounts: &[Account],
    now: i64,
    state: &SearchState,
) -> Option<Suggestion> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for it in all_items {
        let mut words_in_doc = std::collections::HashSet::new();
        let m = &it.meta;
        let from_name = m.from.as_ref().and_then(|f| f.name.as_deref()).unwrap_or("");
        let from_email = m.from.as_ref().map(|f| f.email.as_str()).unwrap_or("");
        let attach = state.sample_attachments.get(&m.id).map(|(n, _)| n.as_str()).unwrap_or("");
        let blob = format!("{from_name} {from_email} {} {} {attach}", m.subject, m.snippet);
        for tok in blob.split(|c: char| !c.is_alphanumeric()) {
            let low = tok.to_ascii_lowercase();
            if low.len() >= 3 {
                words_in_doc.insert(low);
            }
        }
        for w in words_in_doc {
            *counts.entry(w).or_default() += 1;
        }
    }
    let mut vocab: Vec<(String, usize)> = counts.into_iter().collect();
    vocab.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let mut sug = query::suggest_correction(raw_query, &vocab)?;
    let expanded = query::expand_scope(&sug.query);
    let parsed = query::parse(&expanded);
    let hits = all_items.iter().filter(|it| sample_matches(&parsed, it, accounts, now, state)).count();
    if hits == 0 {
        return None;
    }
    sug.hits = hits;
    Some(sug)
}

/// Computes Search workspace facets from the matched results and active query.
pub fn compute_facets(
    raw_query: &str,
    matched: &[ListItem],
    all_items: Option<&[ListItem]>,
    accounts: &[Account],
    now: i64,
    state: &SearchState,
) -> SearchFacets {
    let parsed = query::parse(raw_query);
    let total = state.sample_total_hits.unwrap_or(matched.len());

    // Accounts facet: counts per account in the current result set (or sample totals).
    let mut by_acct: HashMap<AccountId, usize> = HashMap::new();
    for it in matched {
        *by_acct.entry(it.meta.account.clone()).or_default() += 1;
    }
    let mut acct_rows: Vec<SearchFacet> = accounts
        .iter()
        .filter_map(|a| {
            let count = state.sample_account_totals.get(&a.id).copied().or_else(|| by_acct.get(&a.id).copied()).unwrap_or(0);
            let checked = parsed.account.iter().any(|v| {
                a.email.to_ascii_lowercase().contains(&v.to_ascii_lowercase())
                    || a.label().to_ascii_lowercase().contains(&v.to_ascii_lowercase())
            });
            if count == 0 && !checked {
                return None;
            }
            Some(SearchFacet {
                key: format!("facet-acct-{}", a.id),
                label: a.label().to_owned(),
                token: format!("account:{}", a.email),
                count,
                checked,
                hue: Some(a.color),
            })
        })
        .collect();
    acct_rows.sort_by(|a, b| b.count.cmp(&a.count).then(a.label.cmp(&b.label)));

    let count_with = |alt_query: String| -> usize {
        let Some(pool) = all_items else { return 0 };
        let pq = query::parse(&alt_query);
        pool.iter().filter(|it| sample_matches(&pq, it, accounts, now, state)).count()
    };

    // Date facet rows.
    let mut dates = Vec::new();
    let d7 = if all_items.is_some() {
        count_with(query::set_operator(raw_query, "after:", Some("7d")))
    } else {
        matched.iter().filter(|it| it.meta.date >= now - 7 * 86_400).count()
    };
    let d30 = if all_items.is_some() {
        count_with(query::set_operator(raw_query, "after:", Some("30d")))
    } else {
        matched.iter().filter(|it| it.meta.date >= now - 30 * 86_400).count()
    };
    dates.push(SearchFacet {
        key: "facet-date-7d".into(),
        label: "Last 7 days".into(),
        token: "after:7d".into(),
        count: d7,
        checked: parsed.after.as_deref().is_some_and(|v| v.eq_ignore_ascii_case("7d")),
        hue: None,
    });
    dates.push(SearchFacet {
        key: "facet-date-30d".into(),
        label: "Last 30 days".into(),
        token: "after:30d".into(),
        count: d30,
        checked: parsed.after.as_deref().is_some_and(|v| v.eq_ignore_ascii_case("30d")),
        hue: None,
    });
    if let Some(after) = &parsed.after
        && !after.eq_ignore_ascii_case("7d")
        && !after.eq_ignore_ascii_case("30d")
        && !after.eq_ignore_ascii_case("365d")
    {
        dates.push(SearchFacet {
            key: "facet-date-custom".into(),
            label: format_after_label(after),
            token: format!("after:{after}"),
            count: total,
            checked: true,
            hue: None,
        });
    }
    let d_year = if all_items.is_some() {
        count_with(query::set_operator(raw_query, "after:", Some("365d")))
    } else {
        matched.iter().filter(|it| it.meta.date >= now - 365 * 86_400).count()
    };
    dates.push(SearchFacet {
        key: "facet-date-year".into(),
        label: "This year".into(),
        token: "after:365d".into(),
        count: d_year.max(total),
        checked: parsed.after.as_deref().is_some_and(|v| v.eq_ignore_ascii_case("365d")),
        hue: None,
    });

    // Has facet rows.
    let n_attach = matched.iter().filter(|it| it.meta.has_attachments).count();
    let n_pdf = matched
        .iter()
        .filter(|it| {
            it.meta.has_attachments
                && (state.sample_attachments.get(&it.meta.id).is_some_and(|(n, _)| n.to_ascii_lowercase().contains("pdf"))
                    || it.meta.subject.to_ascii_lowercase().contains("pdf")
                    || it.meta.snippet.to_ascii_lowercase().contains("pdf"))
        })
        .count();
    let n_starred = matched.iter().filter(|it| it.meta.flags.flagged).count();
    let n_unread = matched.iter().filter(|it| it.meta.unread()).count();
    let has = vec![
        SearchFacet {
            key: "facet-has-attach".into(),
            label: "Attachment".into(),
            token: "has:attachment".into(),
            count: if parsed.has_attachment == Some(true) { total } else { n_attach },
            checked: parsed.has_attachment == Some(true),
            hue: None,
        },
        SearchFacet {
            key: "facet-has-pdf".into(),
            label: "PDF document".into(),
            token: "has:pdf".into(),
            count: n_pdf,
            checked: parsed.has_pdf == Some(true),
            hue: None,
        },
        SearchFacet {
            key: "facet-has-starred".into(),
            label: "Starred".into(),
            token: "is:starred".into(),
            count: n_starred,
            checked: parsed.starred == Some(true),
            hue: None,
        },
        SearchFacet {
            key: "facet-has-unread".into(),
            label: "Unread".into(),
            token: "is:unread".into(),
            count: n_unread,
            checked: parsed.unread == Some(true),
            hue: None,
        },
    ];

    // Folder facet rows.
    let mut folders = Vec::new();
    if let Some(f) = &parsed.folder
        && f != "inbox"
        && f != "archive"
    {
        let mut chars = f.chars();
        let cap = match chars.next() {
            Some(c) => format!("{}{}", c.to_uppercase(), chars.as_str()),
            None => f.clone(),
        };
        folders.push(SearchFacet {
            key: format!("facet-folder-{f}"),
            label: cap,
            token: format!("in:{f}"),
            count: total,
            checked: true,
            hue: None,
        });
    }
    let n_inbox = if all_items.is_some() { count_with(query::set_operator(raw_query, "in:", Some("inbox"))) } else { matched.len() };
    let n_archive = if all_items.is_some() { count_with(query::set_operator(raw_query, "in:", Some("archive"))) } else { 0 };
    folders.push(SearchFacet {
        key: "facet-folder-inbox".into(),
        label: "Inbox".into(),
        token: "in:inbox".into(),
        count: n_inbox,
        checked: parsed.folder.as_deref() == Some("inbox"),
        hue: None,
    });
    folders.push(SearchFacet {
        key: "facet-folder-archive".into(),
        label: "Archive".into(),
        token: "in:archive".into(),
        count: n_archive,
        checked: parsed.folder.as_deref() == Some("archive"),
        hue: None,
    });

    let active_count = acct_rows.iter().filter(|f| f.checked).count()
        + dates.iter().filter(|f| f.checked).count()
        + has.iter().filter(|f| f.checked).count()
        + folders.iter().filter(|f| f.checked).count();

    SearchFacets { total, active_count, accounts: acct_rows, dates, has, folders }
}

fn format_after_label(val: &str) -> String {
    let parts: Vec<&str> = val.split('-').collect();
    let months = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    if parts.len() >= 2
        && let (Ok(y), Ok(m)) = (parts[0].parse::<u32>(), parts[1].parse::<usize>())
        && (1..=12).contains(&m)
    {
        return format!("After {} {y}", months[m - 1]);
    }
    format!("After {val}")
}

/// Formats an integer with thousands commas (e.g. `148290` -> `"148,290"`).
pub fn thousands_u64(n: u64) -> String {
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

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn recent_searches_dedup_and_remove() {
        let mut st = SearchState::default();
        st.record_recent("from:stripe", 14);
        st.record_recent("has:pdf", 5);
        st.record_recent("FROM:STRIPE", 16);
        assert_eq!(st.recent.len(), 2);
        assert_eq!(st.recent[0].query, "FROM:STRIPE");
        assert_eq!(st.recent[0].hits, 16);
        assert!(st.remove_recent(0));
        assert_eq!(st.recent.len(), 1);
        assert_eq!(st.recent[0].query, "has:pdf");
    }

    #[test]
    fn saved_searches_round_trip_through_store() {
        let store = pm_store::Store::open_in_memory().unwrap();
        let saved = SavedSearch {
            id: "ss-1".into(),
            name: "Q4 Stripe payouts".into(),
            query: "from:stripe in:billing has:attachment after:2026-10".into(),
            position: 0,
            hits: None,
        };
        put_saved(&store, &saved).unwrap();
        let loaded = load_saved(&store);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].name, "Q4 Stripe payouts");
        assert_eq!(loaded[0].query, saved.query);
        delete_saved(&store, "ss-1").unwrap();
        assert!(load_saved(&store).is_empty());
    }

    #[test]
    fn recent_searches_round_trip_through_store() {
        let store = pm_store::Store::open_in_memory().unwrap();
        let list = vec![RecentSearch { query: "from:mira".into(), hits: 3 }];
        save_recent(&store, &list).unwrap();
        assert_eq!(load_recent(&store), list);
    }
}
