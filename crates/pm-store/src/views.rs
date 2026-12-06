//! Package A inbox queries: Needs-reply heuristic, Starred, Smart views, cross-account merged
//! conversations, snoozed/scheduled grouping, mailbox trees, batch ops, and follow-up reminders.

use std::collections::{HashMap, HashSet, VecDeque};

use pm_core::{AccountId, Address, MailAction, Mailbox, MailboxId, MessageId, MessageMeta, ThreadId};
use rusqlite::{OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};

use crate::{ListFilter, ListItem, MSG_COLS, MSG_N, Result, Store, mailbox_row, message_row};

/// Built-in cross-account smart views shown in the sidebar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SmartView {
    Customers,
    Receipts,
    DeploysAlerts,
    FollowUps,
}

impl SmartView {
    pub const ALL: [SmartView; 4] = [SmartView::Customers, SmartView::Receipts, SmartView::DeploysAlerts, SmartView::FollowUps];

    pub const fn title(self) -> &'static str {
        match self {
            Self::Customers => "Customers",
            Self::Receipts => "Receipts",
            Self::DeploysAlerts => "Deploys & alerts",
            Self::FollowUps => "Follow-ups",
        }
    }

    pub const fn slug(self) -> &'static str {
        match self {
            Self::Customers => "customers",
            Self::Receipts => "receipts",
            Self::DeploysAlerts => "deploys-alerts",
            Self::FollowUps => "follow-ups",
        }
    }
}

/// One snoozed row paired with its return timestamp (unix seconds).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnoozedEntry {
    pub item: ListItem,
    pub until: i64,
}

/// One mailbox participating in a cross-account merged conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergedAccount {
    pub account: AccountId,
    pub color: u8,
    pub email: String,
    pub count: u32,
}

/// A conversation grouped across one or more mailboxes by Message-ID / References.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergedConversation {
    pub item: ListItem,
    pub accounts: Vec<MergedAccount>,
    pub message_ids: Vec<MessageId>,
    pub thread_ids: Vec<ThreadId>,
}

impl MergedConversation {
    pub fn is_cross_account(&self) -> bool {
        self.accounts.len() > 1
    }
}

/// One message inside a cross-account merged timeline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThreadMessage {
    pub meta: MessageMeta,
    pub account_color: u8,
    pub account_email: String,
    pub merged_by_ref: bool,
}

/// A follow-up reminder ("remind me if no reply in N days", Plus).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FollowUp {
    pub id: String,
    pub account: AccountId,
    pub thread: ThreadId,
    /// Message to resurface as unread when `remind_at` passes without a reply.
    pub message_id: Option<MessageId>,
    /// RFC 5322 Message-ID used to detect incoming replies on the same thread.
    pub header_id: Option<String>,
    pub recipient: String,
    pub subject: String,
    pub snippet: String,
    pub sent_at: i64,
    pub remind_at: i64,
    /// True once `remind_at` elapsed with no reply and the thread resurfaced unread.
    pub triggered: bool,
}

const FOLLOWUP_PREFIX: &str = "followup.";
const FOLDER_ORDER_PREFIX: &str = "pref.folder_order.";

/// Automated / bulk / notification sender heuristic (deterministic, not AI).
pub fn is_automated_sender(from: Option<&Address>) -> bool {
    let Some(from) = from else { return true };
    let email = from.email.trim().to_ascii_lowercase();
    let (local, _domain) = email.split_once('@').unwrap_or((email.as_str(), ""));
    const AUTO_LOCALS: &[&str] = &[
        "noreply",
        "no-reply",
        "no_reply",
        "donotreply",
        "do-not-reply",
        "notifications",
        "notification",
        "notify",
        "alerts",
        "alert",
        "mailer-daemon",
        "postmaster",
        "bounce",
        "bounces",
        "newsletter",
        "digest",
        "automated",
        "auto",
        "daemon",
        "payouts",
        "receipts",
        "updates",
        "news",
        "deploy",
        "robot",
        "bot",
        "billing-noreply",
    ];
    if AUTO_LOCALS.iter().any(|p| local == *p || local.starts_with(&format!("{p}+")) || local.starts_with(&format!("{p}-"))) {
        return true;
    }
    if local.ends_with("-bot") || local.ends_with(".bot") || local.contains("noreply") || local.contains("no-reply") {
        return true;
    }
    if email == "hello@resend.example" || email == "hello@resend.com" {
        return true;
    }
    if let Some(name) = &from.name {
        let lower = name.to_ascii_lowercase();
        if lower.contains("bot")
            || lower.contains("noreply")
            || lower.contains("no-reply")
            || lower.contains("notification")
            || lower.contains("mailer-daemon")
            || lower.contains("automated")
        {
            return true;
        }
    }
    false
}

/// Deterministic Needs-reply heuristic (not AI):
/// - not already marked answered, deleted, or draft
/// - no later reply from one of my own addresses in the thread
/// - sender is not one of my own addresses
/// - sender is not an automated/list/bot sender
/// - addressed directly to one of my identities (To or Cc)
pub fn is_needs_reply(msg: &MessageMeta, own_emails: &[String], has_later_own_reply: bool) -> bool {
    if msg.flags.answered || msg.flags.deleted || msg.flags.draft || has_later_own_reply {
        return false;
    }
    let Some(from) = msg.from.as_ref() else { return false };
    let from_lc = from.email.trim().to_ascii_lowercase();
    if own_emails.iter().any(|o| o.eq_ignore_ascii_case(&from_lc)) {
        return false;
    }
    if is_automated_sender(Some(from)) {
        return false;
    }
    msg.to.iter().chain(&msg.cc).any(|rcpt| own_emails.iter().any(|o| o.eq_ignore_ascii_case(rcpt.email.trim())))
}

/// Deterministic smart-view membership for an inbox item (used in store queries and sample views).
pub fn matches_smart_view(view: SmartView, item: &ListItem, own_emails: &[String]) -> bool {
    let m = &item.meta;
    let subj = m.subject.to_ascii_lowercase();
    let snip = m.snippet.to_ascii_lowercase();
    let from_email = m.from.as_ref().map(|a| a.email.to_ascii_lowercase()).unwrap_or_default();
    let from_name = m.from.as_ref().and_then(|a| a.name.as_deref()).unwrap_or("").to_ascii_lowercase();
    let acct = item.account_email.to_ascii_lowercase();
    match view {
        SmartView::DeploysAlerts => {
            acct.starts_with("alerts@")
                || subj.contains("deploy")
                || subj.contains("build")
                || subj.contains("alert")
                || subj.contains("ssl")
                || subj.contains("certificate")
                || snip.contains("exit code")
                || snip.contains("next build")
                || from_name.contains("monitor")
                || from_name.contains("deploy")
                || from_name.contains("cloudflare")
        }
        SmartView::Receipts => {
            acct.starts_with("billing@")
                || subj.contains("invoice")
                || subj.contains("receipt")
                || subj.contains("payout")
                || subj.contains("payment")
                || subj.contains("retainer")
                || subj.contains("w-9")
                || from_name.contains("stripe")
                || from_email.contains("billing")
                || from_email.contains("payout")
        }
        SmartView::Customers => {
            !is_automated_sender(m.from.as_ref())
                && !own_emails.iter().any(|o| o.eq_ignore_ascii_case(&from_email))
                && !matches_smart_view(SmartView::DeploysAlerts, item, own_emails)
                && (acct.starts_with("support@")
                    || acct.starts_with("hello@")
                    || subj.contains("export")
                    || subj.contains("portal")
                    || subj.contains("invoice")
                    || subj.contains("fix")
                    || subj.contains("sso")
                    || subj.contains("bates"))
        }
        SmartView::FollowUps => false,
    }
}

fn normalize_msg_id(s: &str) -> String {
    s.trim().trim_matches(|c| c == '<' || c == '>').to_ascii_lowercase()
}

struct Dsu {
    parent: Vec<usize>,
}

impl Dsu {
    fn new(n: usize) -> Self {
        Self { parent: (0..n).collect() }
    }

    fn find(&mut self, mut x: usize) -> usize {
        while self.parent[x] != x {
            self.parent[x] = self.parent[self.parent[x]];
            x = self.parent[x];
        }
        x
    }

    fn union(&mut self, a: usize, b: usize) {
        let ra = self.find(a);
        let rb = self.find(b);
        if ra != rb {
            self.parent[rb] = ra;
        }
    }
}

impl Store {
    /// Every email address belonging to the user across all connected accounts and identities.
    pub fn own_emails(&self) -> Result<Vec<String>> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        let mut push = |e: String| {
            let lc = e.trim().to_ascii_lowercase();
            if !lc.is_empty() && seen.insert(lc.clone()) {
                out.push(lc);
            }
        };
        {
            let mut st = self.conn.prepare("SELECT email FROM accounts")?;
            for r in st.query_map([], |r| r.get::<_, String>(0))? {
                push(r?);
            }
        }
        {
            let mut st = self.conn.prepare("SELECT email FROM identities")?;
            for r in st.query_map([], |r| r.get::<_, String>(0))? {
                push(r?);
            }
        }
        Ok(out)
    }

    /// Needs-reply view: awake inbox messages whose latest turn is from an external non-automated
    /// human addressed to one of the user's identities, with no subsequent reply from the user.
    pub fn list_needs_reply(&self, limit: usize) -> Result<Vec<ListItem>> {
        let own = self.own_emails()?;
        let candidates = self.list(&ListFilter::AllInboxes, limit.saturating_mul(4).max(200))?;
        let mut latest_by_thread: HashMap<ThreadId, i64> = HashMap::new();
        let mut latest_own_by_thread: HashMap<ThreadId, i64> = HashMap::new();
        {
            let mut st =
                self.conn.prepare("SELECT thread_id, from_email, date FROM messages WHERE (flags & 16) = 0 AND hidden_by IS NULL")?;
            let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, i64>(2)?)))?;
            for row in rows {
                let (tid, from_email, date) = row?;
                let tid = ThreadId::new(tid);
                latest_by_thread.entry(tid.clone()).and_modify(|d| *d = (*d).max(date)).or_insert(date);
                if let Some(fe) = from_email
                    && own.iter().any(|o| o.eq_ignore_ascii_case(fe.trim()))
                {
                    latest_own_by_thread.entry(tid).and_modify(|d| *d = (*d).max(date)).or_insert(date);
                }
            }
        }
        // Also check replies linked by RFC 5322 In-Reply-To across folders (e.g. Sent).
        let mut replied_header_ids: HashSet<String> = HashSet::new();
        {
            let mut st = self.conn.prepare(
                "SELECT in_reply_to, from_email FROM messages WHERE in_reply_to IS NOT NULL AND (flags & 16) = 0 AND hidden_by IS NULL",
            )?;
            let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)))?;
            for row in rows {
                let (irt, from_email) = row?;
                if let Some(fe) = from_email
                    && own.iter().any(|o| o.eq_ignore_ascii_case(fe.trim()))
                {
                    replied_header_ids.insert(normalize_msg_id(&irt));
                }
            }
        }

        let mut seen_threads = HashSet::new();
        let mut out = Vec::new();
        for it in candidates {
            if !seen_threads.insert(it.meta.thread.clone()) {
                continue;
            }
            let thread_latest = latest_by_thread.get(&it.meta.thread).copied().unwrap_or(it.meta.date);
            if it.meta.date < thread_latest {
                continue;
            }
            let own_later = latest_own_by_thread.get(&it.meta.thread).is_some_and(|&d| d >= it.meta.date)
                || it.meta.message_id.as_deref().is_some_and(|mid| replied_header_ids.contains(&normalize_msg_id(mid)));
            if is_needs_reply(&it.meta, &own, own_later) {
                out.push(it);
                if out.len() >= limit {
                    break;
                }
            }
        }
        Ok(out)
    }

    pub fn needs_reply_count(&self) -> Result<u32> {
        Ok(self.list_needs_reply(500)?.len() as u32)
    }

    /// Starred count across every non-deleted, non-hidden message.
    pub fn starred_count(&self) -> Result<u32> {
        Ok(self.conn.query_row(
            "SELECT COUNT(*) FROM messages WHERE (flags & 2) != 0 AND (flags & 16) = 0 AND hidden_by IS NULL",
            [],
            |r| r.get(0),
        )?)
    }

    /// Active snoozed message count.
    pub fn snoozed_count(&self) -> Result<u32> {
        Ok(self.conn.query_row(
            "SELECT COUNT(*) FROM messages m
             WHERE EXISTS (SELECT 1 FROM snoozes z WHERE z.key = coalesce(m.message_id, m.id) AND z.account_id = m.account_id)
               AND (m.flags & 16) = 0 AND m.hidden_by IS NULL",
            [],
            |r| r.get(0),
        )?)
    }

    /// Local draft count (state = 'draft').
    pub fn drafts_count(&self) -> Result<u32> {
        let local: u32 = self.conn.query_row("SELECT COUNT(*) FROM drafts WHERE state = 'draft'", [], |r| r.get(0))?;
        let remote: u32 = self.conn.query_row(
            "SELECT COUNT(*) FROM messages m JOIN mailboxes mb ON mb.id = m.mailbox_id
             WHERE mb.role = 'drafts' AND (m.flags & 16) = 0 AND m.hidden_by IS NULL",
            [],
            |r| r.get(0),
        )?;
        Ok(local.max(remote))
    }

    /// Awake unread inbox count per account.
    pub fn unread_by_account(&self) -> Result<HashMap<AccountId, u32>> {
        let mut st = self.conn.prepare(
            "SELECT m.account_id, COUNT(*) FROM messages m JOIN mailboxes mb ON mb.id = m.mailbox_id
             WHERE mb.role = 'inbox' AND (m.flags & 1) = 0 AND (m.flags & 16) = 0 AND m.hidden_by IS NULL
               AND NOT EXISTS (SELECT 1 FROM snoozes z WHERE z.key = coalesce(m.message_id, m.id) AND z.account_id = m.account_id)
             GROUP BY m.account_id",
        )?;
        let rows = st.query_map([], |r| Ok((AccountId::new(r.get::<_, String>(0)?), r.get::<_, u32>(1)?)))?;
        let mut map = HashMap::new();
        for row in rows {
            let (id, count) = row?;
            map.insert(id, count);
        }
        Ok(map)
    }

    /// Lists smart-view matching items (for `FollowUps`, use [`Store::follow_ups`]).
    pub fn list_smart_view(&self, view: SmartView, limit: usize) -> Result<Vec<ListItem>> {
        let own = self.own_emails()?;
        let all = self.list(&ListFilter::AllInboxes, limit.saturating_mul(4).max(200))?;
        Ok(all.into_iter().filter(|it| matches_smart_view(view, it, &own)).take(limit).collect())
    }

    /// Snoozed messages with their exact return timestamps, soonest first.
    pub fn list_snoozed(&self, limit: usize) -> Result<Vec<SnoozedEntry>> {
        let sql = format!(
            "SELECT {MSG_COLS}, a.color, a.email,
                    (SELECT COUNT(*) FROM messages t WHERE t.thread_id = m.thread_id),
                    z.until
             FROM messages m
             JOIN mailboxes mb ON mb.id = m.mailbox_id
             JOIN accounts a ON a.id = m.account_id
             JOIN snoozes z ON z.key = coalesce(m.message_id, m.id) AND z.account_id = m.account_id
             WHERE (m.flags & 16) = 0 AND m.hidden_by IS NULL
             ORDER BY z.until ASC LIMIT ?1"
        );
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map(params![limit as i64], |r: &Row<'_>| {
            Ok(SnoozedEntry {
                item: ListItem {
                    meta: message_row(r)?,
                    account_color: r.get(MSG_N)?,
                    account_email: r.get(MSG_N + 1)?,
                    thread_count: r.get(MSG_N + 2)?,
                },
                until: r.get(MSG_N + 3)?,
            })
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Cancels a snooze when an incoming reply arrives referencing the snoozed message.
    pub fn cancel_snooze_on_reply(&self, msg: &MessageMeta) -> Result<usize> {
        let mut keys = Vec::new();
        if let Some(irt) = &msg.in_reply_to {
            keys.push(irt.as_str());
        }
        for r in &msg.references {
            keys.push(r.as_str());
        }
        let mut removed = 0;
        for k in keys {
            removed += self.conn.execute("DELETE FROM snoozes WHERE key = ?1 AND account_id = ?2", params![k, msg.account.as_str()])?;
        }
        Ok(removed)
    }

    /// Snoozes a batch of messages to `until`.
    pub fn snooze_batch(&self, ids: &[MessageId], until: i64, now: i64) -> Result<usize> {
        let mut n = 0;
        for id in ids {
            self.snooze(id, until, now)?;
            n += 1;
        }
        Ok(n)
    }

    /// Unsnoozes a batch of messages.
    pub fn unsnooze_batch(&self, ids: &[MessageId]) -> Result<usize> {
        let mut n = 0;
        for id in ids {
            if self.unsnooze(id)? {
                n += 1;
            }
        }
        Ok(n)
    }

    /// Applies a mail action to every message in `ids` through the durable op log, returning the
    /// created op ids so the batch can be undone atomically.
    pub fn apply_batch_action(&mut self, ids: &[MessageId], action: &MailAction, now: i64) -> Result<Vec<i64>> {
        let mut ops = Vec::with_capacity(ids.len());
        for id in ids {
            ops.push(self.apply_action(id, action, now)?);
        }
        Ok(ops)
    }

    // ───────────────────────────── mailbox tree & ordering ─────────────────────────────

    /// Every stored mailbox across all accounts, ordered by role then name.
    pub fn all_mailboxes(&self) -> Result<Vec<Mailbox>> {
        let mut st = self.conn.prepare(
            "SELECT id, account_id, remote_name, name, role, uid_validity, unread, total FROM mailboxes
             ORDER BY account_id,
                      CASE role WHEN 'inbox' THEN 0 WHEN 'drafts' THEN 1 WHEN 'sent' THEN 2 WHEN 'archive' THEN 3
                                WHEN 'junk' THEN 5 WHEN 'trash' THEN 6 WHEN 'other' THEN 7 ELSE 4 END,
                      remote_name",
        )?;
        let rows = st.query_map([], mailbox_row)?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Custom sidebar folder order for `account`, when rearranged by drag-and-drop.
    pub fn folder_order(&self, account: &AccountId) -> Result<Vec<MailboxId>> {
        let key = format!("{FOLDER_ORDER_PREFIX}{account}");
        Ok(self.kv_json::<Vec<MailboxId>>(&key)?.unwrap_or_default())
    }

    /// Persists the custom sidebar folder order for `account`.
    pub fn set_folder_order(&self, account: &AccountId, order: &[MailboxId]) -> Result<()> {
        let key = format!("{FOLDER_ORDER_PREFIX}{account}");
        self.set_kv_json(&key, &order)
    }

    // ───────────────────────────── cross-account merged conversations ─────────────────────────────

    /// Lists conversations merged across mailboxes whenever messages share an RFC 5322 Message-ID,
    /// In-Reply-To, or References chain (in addition to same-account threads).
    pub fn list_merged(&self, filter: &ListFilter, limit: usize) -> Result<Vec<MergedConversation>> {
        let rows = self.list(filter, limit.saturating_mul(3).max(200))?;
        if rows.is_empty() {
            return Ok(Vec::new());
        }
        let mut dsu = Dsu::new(rows.len());
        let mut by_thread: HashMap<(AccountId, ThreadId), usize> = HashMap::new();
        let mut by_header_id: HashMap<String, usize> = HashMap::new();

        for (idx, it) in rows.iter().enumerate() {
            let tk = (it.meta.account.clone(), it.meta.thread.clone());
            if let Some(&prev) = by_thread.get(&tk) {
                dsu.union(prev, idx);
            } else {
                by_thread.insert(tk, idx);
            }
            if let Some(mid) = it.meta.message_id.as_deref() {
                let norm = normalize_msg_id(mid);
                if !norm.is_empty() {
                    if let Some(&prev) = by_header_id.get(&norm) {
                        dsu.union(prev, idx);
                    } else {
                        by_header_id.insert(norm, idx);
                    }
                }
            }
        }
        for (idx, it) in rows.iter().enumerate() {
            let refs = it.meta.in_reply_to.iter().chain(&it.meta.references);
            for r in refs {
                let norm = normalize_msg_id(r);
                if norm.is_empty() {
                    continue;
                }
                if let Some(&prev) = by_header_id.get(&norm) {
                    dsu.union(prev, idx);
                } else {
                    by_header_id.insert(norm, idx);
                }
            }
        }

        let mut groups: HashMap<usize, Vec<usize>> = HashMap::new();
        for idx in 0..rows.len() {
            let root = dsu.find(idx);
            groups.entry(root).or_default().push(idx);
        }

        let mut out = Vec::with_capacity(groups.len());
        for indices in groups.into_values() {
            // Representative is the newest message in the group.
            let rep_idx = indices.iter().copied().max_by_key(|&k| rows[k].meta.date).unwrap_or(indices[0]);
            let mut rep = rows[rep_idx].clone();
            let mut any_unread = false;
            let mut any_flagged = false;
            let mut any_attachments = false;
            let mut message_ids = Vec::with_capacity(indices.len());
            let mut thread_ids = Vec::new();
            for &k in &indices {
                let it = &rows[k];
                if it.meta.unread() {
                    any_unread = true;
                }
                if it.meta.flags.flagged {
                    any_flagged = true;
                }
                if it.meta.has_attachments {
                    any_attachments = true;
                }
                message_ids.push(it.meta.id.clone());
                if !thread_ids.contains(&it.meta.thread) {
                    thread_ids.push(it.meta.thread.clone());
                }
            }
            // Count exact messages per participating account across the merged thread graph.
            let full = self.merged_thread(&rep.meta.id).unwrap_or_default();
            let mut accounts: Vec<MergedAccount> = Vec::new();
            let mut total_msgs = 0u32;
            if full.is_empty() {
                for &k in &indices {
                    let it = &rows[k];
                    total_msgs += 1;
                    if let Some(a) = accounts.iter_mut().find(|a| a.account == it.meta.account) {
                        a.count += 1;
                    } else {
                        accounts.push(MergedAccount {
                            account: it.meta.account.clone(),
                            color: it.account_color,
                            email: it.account_email.clone(),
                            count: 1,
                        });
                    }
                }
            } else {
                for tm in &full {
                    total_msgs += 1;
                    if let Some(a) = accounts.iter_mut().find(|a| a.account == tm.meta.account) {
                        a.count += 1;
                    } else {
                        accounts.push(MergedAccount {
                            account: tm.meta.account.clone(),
                            color: tm.account_color,
                            email: tm.account_email.clone(),
                            count: 1,
                        });
                    }
                }
            }
            // Keep representative's account first for consistent stripe ordering.
            accounts.sort_by_key(|a| (a.account != rep.meta.account, std::cmp::Reverse(a.count)));
            if any_unread {
                rep.meta.flags.seen = false;
            }
            if any_flagged {
                rep.meta.flags.flagged = true;
            }
            if any_attachments {
                rep.meta.has_attachments = true;
            }
            rep.thread_count = total_msgs.max(indices.len() as u32);
            out.push(MergedConversation { item: rep, accounts, message_ids, thread_ids });
        }
        out.sort_by_key(|c| std::cmp::Reverse(c.item.meta.date));
        out.truncate(limit);
        Ok(out)
    }

    /// All messages belonging to `message`'s conversation across every connected account,
    /// linked by same-account `thread_id` and cross-account RFC 5322 Message-ID / References,
    /// sorted oldest first.
    pub fn merged_thread(&self, message: &MessageId) -> Result<Vec<ThreadMessage>> {
        let seed = self.message(message)?;
        let mut visited_ids: HashSet<MessageId> = HashSet::new();
        let mut visited_threads: HashSet<(AccountId, ThreadId)> = HashSet::new();
        let mut visited_headers: HashSet<String> = HashSet::new();
        let mut queue: VecDeque<MessageMeta> = VecDeque::new();
        let mut collected: Vec<(MessageMeta, u8, String)> = Vec::new();

        let fetch_row = |id: &MessageId| -> Result<Option<(MessageMeta, u8, String)>> {
            let sql = format!(
                "SELECT {MSG_COLS}, a.color, a.email FROM messages m JOIN accounts a ON a.id = m.account_id
                 WHERE m.id = ?1 AND (m.flags & 16) = 0 AND m.hidden_by IS NULL"
            );
            Ok(self.conn.query_row(&sql, [id.as_str()], |r| Ok((message_row(r)?, r.get(MSG_N)?, r.get(MSG_N + 1)?))).optional()?)
        };

        if let Some(row) = fetch_row(&seed.id)? {
            visited_ids.insert(row.0.id.clone());
            queue.push_back(row.0.clone());
            collected.push(row);
        }

        while let Some(cur) = queue.pop_front() {
            // 1. Expand same-account thread.
            let tk = (cur.account.clone(), cur.thread.clone());
            if visited_threads.insert(tk) {
                let sql = format!(
                    "SELECT {MSG_COLS}, a.color, a.email FROM messages m JOIN accounts a ON a.id = m.account_id
                     WHERE m.account_id = ?1 AND m.thread_id = ?2 AND (m.flags & 16) = 0 AND m.hidden_by IS NULL"
                );
                let mut st = self.conn.prepare(&sql)?;
                let rows = st.query_map(params![cur.account.as_str(), cur.thread.as_str()], |r| {
                    Ok((message_row(r)?, r.get::<_, u8>(MSG_N)?, r.get::<_, String>(MSG_N + 1)?))
                })?;
                for r in rows {
                    let row = r?;
                    if visited_ids.insert(row.0.id.clone()) {
                        queue.push_back(row.0.clone());
                        collected.push(row);
                    }
                }
            }
            // 2. Expand cross-account via RFC 5322 Message-ID, In-Reply-To, and References.
            let mut hdrs = Vec::new();
            if let Some(mid) = &cur.message_id {
                hdrs.push(mid.clone());
            }
            if let Some(irt) = &cur.in_reply_to {
                hdrs.push(irt.clone());
            }
            hdrs.extend(cur.references.iter().cloned());
            for h in hdrs {
                let norm = normalize_msg_id(&h);
                if norm.is_empty() || !visited_headers.insert(norm) {
                    continue;
                }
                let sql = format!(
                    "SELECT {MSG_COLS}, a.color, a.email FROM messages m JOIN accounts a ON a.id = m.account_id
                     WHERE (m.flags & 16) = 0 AND m.hidden_by IS NULL
                       AND (lower(trim(coalesce(m.message_id, ''), '<>')) = lower(trim(?1, '<>'))
                            OR lower(trim(coalesce(m.in_reply_to, ''), '<>')) = lower(trim(?1, '<>'))
                            OR instr(lower(m.refs), lower(trim(?1, '<>'))) > 0)"
                );
                let mut st = self.conn.prepare(&sql)?;
                let rows = st.query_map([h.as_str()], |r| Ok((message_row(r)?, r.get::<_, u8>(MSG_N)?, r.get::<_, String>(MSG_N + 1)?)))?;
                for r in rows {
                    let row = r?;
                    if visited_ids.insert(row.0.id.clone()) {
                        queue.push_back(row.0.clone());
                        collected.push(row);
                    }
                }
            }
        }

        collected.sort_by_key(|(m, _, _)| m.date);
        let origin_account = collected.first().map(|(m, _, _)| m.account.clone());
        Ok(collected
            .into_iter()
            .map(|(meta, account_color, account_email)| {
                let merged_by_ref = origin_account.as_ref().is_some_and(|o| o != &meta.account);
                ThreadMessage { meta, account_color, account_email, merged_by_ref }
            })
            .collect())
    }

    // ───────────────────────────── follow-up reminders (Plus) ─────────────────────────────

    /// Stores or updates a follow-up reminder in `kv`.
    pub fn put_follow_up(&self, f: &FollowUp) -> Result<()> {
        let key = format!("{FOLLOWUP_PREFIX}{}", f.id);
        self.set_kv_json(&key, f)
    }

    /// Lists all active follow-up reminders: triggered (due) first, then soonest `remind_at`.
    pub fn follow_ups(&self) -> Result<Vec<FollowUp>> {
        let mut out = Vec::new();
        for (_, raw) in self.kv_prefix(FOLLOWUP_PREFIX)? {
            if let Ok(f) = serde_json::from_str::<FollowUp>(&raw) {
                out.push(f);
            }
        }
        out.sort_by_key(|f| (!f.triggered, f.remind_at));
        Ok(out)
    }

    /// Removes a follow-up reminder.
    pub fn delete_follow_up(&self, id: &str) -> Result<bool> {
        let key = format!("{FOLLOWUP_PREFIX}{id}");
        let existed = self.kv(&key)?.is_some();
        self.delete_kv(&key)?;
        Ok(existed)
    }

    /// Reschedules an existing follow-up reminder.
    pub fn reschedule_follow_up(&self, id: &str, remind_at: i64) -> Result<bool> {
        let key = format!("{FOLLOWUP_PREFIX}{id}");
        let Some(mut f) = self.kv_json::<FollowUp>(&key)? else {
            return Ok(false);
        };
        f.remind_at = remind_at;
        f.triggered = false;
        self.set_kv_json(&key, &f)?;
        Ok(true)
    }

    /// Returns whether an external (non-own) reply arrived on `f`'s thread after `f.sent_at`.
    pub fn has_external_reply_since(&self, f: &FollowUp, own_emails: &[String]) -> Result<bool> {
        let mut st = self.conn.prepare(
            "SELECT from_email FROM messages
             WHERE (flags & 16) = 0 AND hidden_by IS NULL AND date > ?1
               AND (thread_id = ?2
                    OR (?3 IS NOT NULL AND (lower(trim(coalesce(in_reply_to, ''), '<>')) = lower(trim(?3, '<>'))
                                            OR instr(lower(refs), lower(trim(?3, '<>'))) > 0)))",
        )?;
        let rows = st.query_map(params![f.sent_at, f.thread.as_str(), f.header_id.as_deref()], |r| r.get::<_, Option<String>>(0))?;
        for r in rows {
            if let Some(email) = r?
                && !own_emails.iter().any(|o| o.eq_ignore_ascii_case(email.trim()))
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Cancels any pending follow-ups that received an external reply, and wakes any follow-ups
    /// whose `remind_at <= now` by marking their thread's latest message unread so it resurfaces.
    pub fn wake_due_follow_ups(&mut self, now: i64) -> Result<Vec<FollowUp>> {
        let own = self.own_emails()?;
        let all = self.follow_ups()?;
        let mut woke = Vec::new();
        for mut f in all {
            if f.triggered {
                continue;
            }
            if self.has_external_reply_since(&f, &own)? {
                let _ = self.delete_follow_up(&f.id);
                continue;
            }
            if f.remind_at <= now {
                // Resurface as unread: prefer the explicit message_id, else latest in thread.
                let target_id: Option<String> = match &f.message_id {
                    Some(id) => Some(id.to_string()),
                    None => self
                        .conn
                        .query_row(
                            "SELECT id FROM messages WHERE thread_id = ?1 AND (flags & 16) = 0 ORDER BY date DESC LIMIT 1",
                            [f.thread.as_str()],
                            |r| r.get(0),
                        )
                        .optional()?,
                };
                if let Some(mid) = target_id {
                    self.conn.execute("UPDATE messages SET flags = flags & ~1, hidden_by = NULL WHERE id = ?1", [mid.as_str()])?;
                    if let Ok(m) = self.message(&MessageId::new(&mid)) {
                        let _ = self.recount(&m.mailbox);
                    }
                }
                f.triggered = true;
                self.put_follow_up(&f)?;
                woke.push(f);
            }
        }
        Ok(woke)
    }

    /// Soonest pending follow-up reminder time (unix seconds), for scheduling the wake clock.
    pub fn next_follow_up_wake(&self) -> Result<Option<i64>> {
        Ok(self.follow_ups()?.into_iter().filter(|f| !f.triggered).map(|f| f.remind_at).min())
    }
}
