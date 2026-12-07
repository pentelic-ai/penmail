//! Rules on this Mac: the vault copy in the store, where each rule runs, installing them at the
//! provider (Graph inbox rules, Sieve through ManageSieve), the drift check behind "Needs
//! attention · Repair", and the local runner for rules no provider can run.

use std::sync::Arc;

use pm_core::{Account, ProviderKind, Security};
use pm_crypto::keychain::Scope;
use pm_rules::managesieve::{Server, Session, Tls};
use pm_rules::{Drift, Found, Host, Placement, Rule};
use pm_store::Store;

use crate::settings::RuleRow;
use crate::state::AppState;
use crate::worker::{Ctx, ctx, open_store};

/// Store key/value: whether an IMAP account's host answers ManageSieve (`yes` / `no`).
fn sieve_key(a: &Account) -> String {
    format!("rules.sieve.{}", a.id)
}

/// The vault's key for an account (`provider:address`).
pub fn mailbox_key(a: &Account) -> String {
    format!("{}:{}", a.provider.as_str(), a.email.to_lowercase())
}

pub fn load(store: &Store) -> Vec<Rule> {
    store
        .rules()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(id, body)| serde_json::from_str::<Rule>(&body).ok().filter(|r| r.id == id))
        .collect()
}

pub fn save(store: &Store, rules: &[Rule], now: i64) -> pm_store::Result<()> {
    let keep: Vec<&str> = rules.iter().map(|r| r.id.as_str()).collect();
    for (id, _) in store.rules()? {
        if !keep.contains(&id.as_str()) {
            store.delete_rule(&id)?;
        }
    }
    for (n, r) in rules.iter().enumerate() {
        store.put_rule(&r.id, &serde_json::to_string(r)?, n as i64, now)?;
    }
    Ok(())
}

/// What a mailbox's provider can run, as far as this Mac knows.
pub fn host(store: &Store, a: &Account) -> Host {
    if a.is_shared() {
        return Host::None;
    }
    match a.provider {
        ProviderKind::Graph => Host::Graph,
        ProviderKind::Imap if store.kv(&sieve_key(a)).ok().flatten().as_deref() == Some("yes") => Host::Sieve,
        // Gmail without `gmail.settings.basic` (`acct.{id}.gmail.rules_scope == "no"`) runs on
        // device (`Host::None`); G4 adds `Host::Gmail` when the scope is `"yes"`.
        _ => Host::None,
    }
}

/// Connected Gmail accounts whose device-only scope flag recorded that `gmail.settings.basic` was
/// not granted, so their rules stay on device until the user approves filter management.
pub fn gmail_needs_filter_scope(store: &Store) -> Vec<pm_core::AccountId> {
    store
        .accounts()
        .unwrap_or_default()
        .into_iter()
        .filter(|a| {
            a.provider == ProviderKind::Gmail
                && store.kv(&pm_sync::gmail::oauth::rules_scope_kv_key(&a.id)).ok().flatten().as_deref() == Some("no")
        })
        .map(|a| a.id)
        .collect()
}

fn host_name(a: &Account) -> String {
    match a.provider {
        ProviderKind::Graph => "Outlook".into(),
        ProviderKind::Resend => "Resend".into(),
        ProviderKind::Gmail => "Gmail".into(),
        ProviderKind::Imap => {
            let h = a.imap.as_ref().map(|s| s.imap.host.clone()).unwrap_or_default();
            if h.ends_with("fastmail.com") {
                "Fastmail".into()
            } else if h.ends_with("mail.me.com") {
                "iCloud".into()
            } else {
                h.split('.')
                    .rev()
                    .nth(1)
                    .map(|d| {
                        let mut c = d.chars();
                        c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
                    })
                    .filter(|d| !d.is_empty() && d.parse::<u8>().is_err())
                    .unwrap_or_else(|| "your server".into())
            }
        }
    }
}

/// The list rows: every rule with its mailbox, where it runs, and its drift (when checked).
pub fn rows(store: &Store, drift: &[(String, Drift)]) -> Vec<RuleRow> {
    let accounts = store.accounts().unwrap_or_default();
    load(store)
        .into_iter()
        .map(|rule| {
            let acct = accounts.iter().find(|a| mailbox_key(a) == rule.mailbox);
            let h = acct.map(|a| host(store, a)).unwrap_or(Host::None);
            RuleRow {
                address: acct
                    .map(|a| a.email.clone())
                    .unwrap_or_else(|| rule.mailbox.split_once(':').map(|(_, e)| e.to_owned()).unwrap_or_default()),
                hue: acct.map(|a| a.color).unwrap_or(7),
                placement: pm_rules::placement(&rule, h),
                host: acct.map(host_name).unwrap_or_default(),
                drift: drift.iter().find(|(id, _)| id == &rule.id).map(|(_, d)| d.clone()),
                rule,
            }
        })
        .collect()
}

/// How many rules run at a provider (what the Free limit counts).
pub fn provider_count(store: &Store) -> u32 {
    let accounts = store.accounts().unwrap_or_default();
    let rules = load(store);
    pm_rules::provider_rule_count(rules.iter().map(|r| {
        let h = accounts.iter().find(|a| mailbox_key(a) == r.mailbox).map(|a| host(store, a)).unwrap_or(Host::None);
        (r, h)
    }))
}

fn imap_password(c: &Ctx, a: &Account) -> Option<String> {
    let s = a.imap.as_ref()?;
    let raw = c.secrets.get(&a.credential_service(), &s.username, Scope::Device).ok()??;
    String::from_utf8(raw.to_vec()).ok()
}

fn sieve_server(a: &Account) -> Option<Server> {
    let s = a.imap.as_ref()?;
    let tls = match s.imap.security {
        // Loopback test servers (dev builds) run without TLS.
        Security::Plain => Tls::Plain,
        _ => Tls::StartTls,
    };
    Some(Server { host: s.imap.host.clone(), port: 4190, tls, username: s.username.clone() })
}

/// Checks once whether an IMAP account's host speaks ManageSieve, and remembers the answer.
async fn probe_sieve(c: &Arc<Ctx>, a: &Account) {
    let (c2, a2) = (c.clone(), a.clone());
    let known =
        tokio::task::spawn_blocking(move || open_store(&c2).and_then(|s| s.kv(&sieve_key(&a2)).ok().flatten())).await.ok().flatten();
    if known.is_some() {
        return;
    }
    let (Some(server), Some(pw)) = (sieve_server(a), imap_password(c, a)) else { return };
    let ok = match tokio::time::timeout(std::time::Duration::from_secs(8), Session::connect(&server, &pw)).await {
        Ok(Ok(s)) => {
            s.logout().await;
            true
        }
        _ => false,
    };
    let (c2, a2) = (c.clone(), a.clone());
    let _ = tokio::task::spawn_blocking(move || open_store(&c2).map(|s| s.set_kv(&sieve_key(&a2), if ok { "yes" } else { "no" }))).await;
}

/// For each provider-run mailbox: reads the provider's rules, compares them with the vault's,
/// and (when `repair`) installs Penmail's version. Returns every rule's drift.
pub async fn check(c: &Arc<Ctx>, repair: bool) -> Vec<(String, Drift)> {
    let c2 = c.clone();
    let (accounts, rules) =
        tokio::task::spawn_blocking(move || open_store(&c2).map(|s| (s.accounts().unwrap_or_default(), load(&s))).unwrap_or_default())
            .await
            .unwrap_or_default();
    let mut out = Vec::new();
    for a in &accounts {
        if a.provider == ProviderKind::Imap {
            probe_sieve(c, a).await;
        }
        let c2 = c.clone();
        let a2 = a.clone();
        let h =
            tokio::task::spawn_blocking(move || open_store(&c2).map(|s| host(&s, &a2)).unwrap_or(Host::None)).await.unwrap_or(Host::None);
        let mine: Vec<Rule> =
            rules.iter().filter(|r| r.mailbox == mailbox_key(a) && pm_rules::placement(r, h).at_provider()).cloned().collect();
        let res = match h {
            Host::Sieve => check_sieve(c, a, &mine, repair).await,
            Host::Graph => check_graph(c, a, &mine, repair).await,
            Host::None => continue,
        };
        // A provider that can't be reached is checked again next time.
        if let Ok(rc) = res {
            out.extend(rc.rules);
        }
    }
    out
}

async fn check_sieve(c: &Arc<Ctx>, a: &Account, mine: &[Rule], repair: bool) -> Result<pm_rules::Reconcile, String> {
    let server = sieve_server(a).ok_or("no server settings")?;
    let pw = imap_password(c, a).ok_or("no password on this Mac")?;
    let mut s = Session::connect(&server, &pw).await.map_err(|e| e.to_string())?;
    let current = s.get(pm_rules::sieve::SCRIPT_NAME).await.map_err(|e| e.to_string())?.unwrap_or_default();
    let found: Vec<Found> = pm_rules::sieve::parse(&current).iter().map(Found::from).collect();
    let mut rc = pm_rules::reconcile(mine, &found);
    if repair && (rc.needs_repair() || (current.is_empty() && !mine.is_empty())) {
        let mut script = pm_rules::sieve::compile(mine, "Archive");
        // Keep a script the person had active before Penmail's.
        let scripts = s.list().await.map_err(|e| e.to_string())?;
        if let Some((theirs, _)) = scripts.iter().find(|(n, active)| *active && n != pm_rules::sieve::SCRIPT_NAME) {
            script = pm_rules::sieve::with_include(&script, theirs);
        }
        s.put(pm_rules::sieve::SCRIPT_NAME, &script).await.map_err(|e| e.to_string())?;
        s.activate(pm_rules::sieve::SCRIPT_NAME).await.map_err(|e| e.to_string())?;
        let after = s.get(pm_rules::sieve::SCRIPT_NAME).await.map_err(|e| e.to_string())?.unwrap_or_default();
        let found: Vec<Found> = pm_rules::sieve::parse(&after).iter().map(Found::from).collect();
        rc = pm_rules::reconcile(mine, &found);
    }
    s.logout().await;
    Ok(rc)
}

async fn check_graph(c: &Arc<Ctx>, a: &Account, mine: &[Rule], repair: bool) -> Result<pm_rules::Reconcile, String> {
    if a.is_shared() {
        return Ok(pm_rules::reconcile(&[], &[]));
    }
    let g = crate::worker::graph_provider(c, a).map_err(|e| e.to_string())?;
    if repair {
        g.install_rules(mine).await.map_err(|e| e.to_string())?;
    }
    let found: Vec<Found> = pm_rules::graph::parse(&g.message_rules().await.map_err(|e| e.to_string())?).iter().map(Found::from).collect();
    Ok(pm_rules::reconcile(mine, &found))
}

/// Re-reads the rules list (and optionally checks or repairs the providers) for Settings.
pub fn refresh(check_providers: bool, repair: bool) {
    let Some(c) = ctx() else { return };
    let c2 = c.clone();
    c.rt.spawn(async move {
        let drift = if check_providers { Some(check(&c2, repair).await) } else { None };
        let c3 = c2.clone();
        let now = crate::compose::now();
        let rows = tokio::task::spawn_blocking(move || {
            let s = open_store(&c3)?;
            let d = drift.clone().unwrap_or_default();
            Some((rows(&s, &d), gmail_needs_filter_scope(&s), drift.is_some()))
        })
        .await
        .ok()
        .flatten();
        if let Some((rows, gmail_needs_scope, checked)) = rows {
            c2.handle.update(move |s: &mut AppState, _| {
                if let Some(st) = &mut s.settings {
                    // Keep the last drift when only the list was re-read.
                    let old = std::mem::take(&mut st.loaded.rules);
                    st.loaded.rules = rows
                        .into_iter()
                        .map(|mut r| {
                            if !checked {
                                r.drift = old.iter().find(|o| o.rule.id == r.rule.id).and_then(|o| o.drift.clone());
                            }
                            r
                        })
                        .collect();
                    st.loaded.gmail_rules_needs_scope = gmail_needs_scope;
                    st.loaded.rules_busy = false;
                    if checked {
                        st.loaded.rules_checked = Some(now);
                    }
                }
            });
        }
    });
}

/// Adds, edits or removes rules: checks the plan's limit with the cloud first when one more rule
/// would run at a provider, then saves, syncs the vault and installs.
pub fn change(next: Vec<Rule>) {
    let Some(c) = ctx() else { return };
    let c2 = c.clone();
    c.rt.spawn(async move {
        let c3 = c2.clone();
        let next2 = next.clone();
        let (before, after) = tokio::task::spawn_blocking(move || {
            let s = open_store(&c3)?;
            let before = provider_count(&s);
            let accounts = s.accounts().unwrap_or_default();
            let after = pm_rules::provider_rule_count(next2.iter().map(|r| {
                let h = accounts.iter().find(|a| mailbox_key(a) == r.mailbox).map(|a| host(&s, a)).unwrap_or(Host::None);
                (r, h)
            }));
            Some((before, after))
        })
        .await
        .ok()
        .flatten()
        .unwrap_or_default();
        if after > before {
            match c2.cloud.check_rules_limit(after).await {
                Ok(check) if !check.allowed => {
                    let limit = check.limit.unwrap_or(before);
                    c2.handle.update(move |s: &mut AppState, _| {
                        s.limit = Some(crate::account::Limit::Rules { used: before, limit });
                    });
                    return;
                }
                _ => {}
            }
        }
        let c3 = c2.clone();
        let saved = tokio::task::spawn_blocking(move || open_store(&c3).map(|s| save(&s, &next, crate::compose::now()))).await;
        if !matches!(saved, Ok(Some(Ok(())))) {
            c2.handle.update(|s: &mut AppState, _| s.notice = Some(("Couldn't save the rule".into(), true)));
            return;
        }
        crate::sync::kick();
        c2.handle.update(|s: &mut AppState, _| {
            if let Some(st) = &mut s.settings {
                st.loaded.rules_busy = true;
            }
        });
        refresh(true, true);
    });
}

// ───────────────────────────── the local runner ─────────────────────────────

fn apply_rules_to_message(
    store: &mut Store,
    mailboxes: &[pm_core::Mailbox],
    m: &pm_core::MessageMeta,
    rules: &[Rule],
    now: i64,
) -> Vec<i64> {
    let facts = pm_rules::Facts {
        from: m.from.as_ref().map(|f| format!("{} <{}>", f.name.clone().unwrap_or_default(), f.email)).unwrap_or_default(),
        to: m.to.iter().chain(&m.cc).map(|a| a.email.clone()).collect(),
        subject: m.subject.clone(),
        has_attachment: m.has_attachments,
        list_id: None,
    };
    let mut ops = Vec::new();
    for r in rules {
        if !r.matches(&facts) {
            continue;
        }
        for a in &r.actions {
            use pm_core::MailAction as M;
            use pm_rules::Action as A;
            let action = match a {
                A::MarkRead => Some(M::Seen { on: true }),
                A::Star => Some(M::Flagged { on: true }),
                A::Archive => Some(M::MoveToRole { role: pm_core::MailboxRole::Archive }),
                A::Delete => Some(M::MoveToRole { role: pm_core::MailboxRole::Trash }),
                A::Move(f) => mailboxes
                    .iter()
                    .find(|b| b.remote_name.eq_ignore_ascii_case(f) || b.name.eq_ignore_ascii_case(f))
                    .map(|b| M::MoveTo { mailbox: b.id.clone() }),
                // Labels, forwards and cross-account moves on devices come later.
                _ => None,
            };
            if let Some(act) = action
                && let Ok(op_id) = store.apply_action(&m.id, &act, now)
            {
                ops.push(op_id);
            }
        }
        if r.actions.iter().any(|a| matches!(a, pm_rules::Action::Move(_) | pm_rules::Action::Archive | pm_rules::Action::Delete)) {
            break;
        }
    }
    ops
}

/// Applies device-run rules to new inbox mail of `account` (iCloud, Resend, IMAP without Sieve,
/// and cross-account rules), through the same op log as the person's own actions.
pub fn run_local(store: &mut Store, account: &Account, new: &[pm_core::MessageMeta], now: i64) -> usize {
    let h = host(store, account);
    let key = mailbox_key(account);
    let rules: Vec<Rule> =
        load(store).into_iter().filter(|r| r.enabled && r.mailbox == key && pm_rules::placement(r, h) == Placement::Device).collect();
    if rules.is_empty() {
        return 0;
    }
    let mailboxes = store.mailboxes(&account.id).unwrap_or_default();
    let mut applied = 0;
    for m in new {
        applied += apply_rules_to_message(store, &mailboxes, m, &rules, now).len();
    }
    applied
}

/// Retroactively applies every enabled rule to stored inbox mail for its mailbox, recording every
/// change through the op log so the entire batch can be undone. Returns `(scanned, matched, op_ids)`.
pub fn run_existing(
    store: &mut Store,
    rules: &[Rule],
    now: i64,
    mut on_progress: impl FnMut(usize, usize, usize),
) -> (usize, usize, Vec<i64>) {
    struct AccountRuleBatch {
        rules: Vec<Rule>,
        mailboxes: Vec<pm_core::Mailbox>,
        msgs: Vec<pm_core::MessageMeta>,
    }
    let accounts = store.accounts().unwrap_or_default();
    let mut work: Vec<AccountRuleBatch> = Vec::new();
    let mut total = 0usize;
    for a in accounts {
        let key = mailbox_key(&a);
        let acct_rules: Vec<Rule> = rules.iter().filter(|r| r.enabled && r.mailbox == key).cloned().collect();
        if acct_rules.is_empty() {
            continue;
        }
        let mailboxes = store.mailboxes(&a.id).unwrap_or_default();
        let msgs = store.inbox_messages_for_account(&a.id).unwrap_or_default();
        total += msgs.len();
        if !msgs.is_empty() {
            work.push(AccountRuleBatch { rules: acct_rules, mailboxes, msgs });
        }
    }
    let mut scanned = 0usize;
    let mut matched = 0usize;
    let mut op_ids = Vec::new();
    on_progress(0, total, 0);
    for batch in work {
        for m in &batch.msgs {
            let ops = apply_rules_to_message(store, &batch.mailboxes, m, &batch.rules, now);
            if !ops.is_empty() {
                matched += 1;
                op_ids.extend(ops);
            }
            scanned += 1;
            if scanned.is_multiple_of(25) || scanned == total {
                on_progress(scanned, total, matched);
            }
        }
    }
    (scanned, matched, op_ids)
}

/// Plus action: runs all enabled rules over stored inbox mail in the background with live progress
/// and full op-log undo.
pub fn apply_existing() {
    let Some(c) = ctx() else { return };
    let c2 = c.clone();
    c.handle.update(|s, _| {
        if let Some(st) = &mut s.settings {
            st.loaded.apply_rules = crate::settings::ApplyRulesState { running: true, ..Default::default() };
        }
    });
    c.rt.spawn(async move {
        let c3 = c2.clone();
        let now = crate::compose::now();
        let result = tokio::task::spawn_blocking(move || {
            let mut store = open_store(&c3)?;
            let rules = load(&store);
            let h = c3.handle.clone();
            let out = run_existing(&mut store, &rules, now, move |scanned, total, matched| {
                h.update(move |s, _| {
                    if let Some(st) = &mut s.settings {
                        st.loaded.apply_rules.scanned = scanned;
                        st.loaded.apply_rules.total = total;
                        st.loaded.apply_rules.matched = matched;
                    }
                });
            });
            Some(out)
        })
        .await
        .ok()
        .flatten();
        if let Some((scanned, matched, op_ids)) = result {
            if !op_ids.is_empty() {
                c2.notify_write();
                crate::worker::kick_ops();
            }
            let msg = if matched == 0 {
                format!("Checked {} messages · nothing matched", crate::settings::format_count(scanned as u64))
            } else {
                format!(
                    "Applied rules to {} messages · {} updated",
                    crate::settings::format_count(scanned as u64),
                    crate::settings::format_count(matched as u64)
                )
            };
            c2.handle.update(move |s, _| {
                s.request_snapshot(crate::store_service::Scope::ALL);
                if let Some(st) = &mut s.settings {
                    st.loaded.apply_rules = crate::settings::ApplyRulesState {
                        running: false,
                        scanned,
                        total: scanned,
                        matched,
                        undo_ops: op_ids,
                        done_message: Some(msg.clone()),
                    };
                }
                s.notice = Some((msg, false));
            });
        } else {
            c2.handle.update(|s, _| {
                if let Some(st) = &mut s.settings {
                    st.loaded.apply_rules.running = false;
                }
            });
        }
    });
}

/// Undoes every op recorded by the latest "Apply to existing mail" run.
pub fn undo_applied(ops: Vec<i64>) {
    let Some(c) = ctx() else { return };
    let c2 = c.clone();
    c.rt.spawn(async move {
        let c3 = c2.clone();
        let now = crate::compose::now();
        let count = tokio::task::spawn_blocking(move || {
            let Some(mut store) = open_store(&c3) else { return 0usize };
            let mut undone = 0usize;
            for id in ops.into_iter().rev() {
                if store.undo_op(id, now).is_ok() {
                    undone += 1;
                }
            }
            undone
        })
        .await
        .unwrap_or(0);
        if count > 0 {
            c2.notify_write();
            crate::worker::kick_ops();
        }
        c2.handle.update(move |s, _| {
            s.request_snapshot(crate::store_service::Scope::ALL);
            if let Some(st) = &mut s.settings {
                st.loaded.apply_rules = crate::settings::ApplyRulesState::default();
            }
            s.notice = Some((format!("Undid {count} rule action{}", if count == 1 { "" } else { "s" }), false));
        });
    });
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use pm_core::{AccountId, Address, Endpoint, Flags, ImapSettings, Mailbox, MailboxId, MailboxRole, MessageId, MessageMeta, ThreadId};

    use super::*;

    fn icloud() -> Account {
        Account {
            id: AccountId::new("a1"),
            provider: ProviderKind::Imap,
            email: "alex@icloud.example".into(),
            display_name: None,
            color: 7,
            imap: Some(ImapSettings {
                imap: Endpoint::new("imap.mail.me.com", 993, Security::Tls),
                smtp: Endpoint::new("smtp.mail.me.com", 587, Security::StartTls),
                username: "alex@icloud.example".into(),
            }),
            aliases: vec![],
            parent: None,
            send_mode: pm_core::SendMode::Unknown,
        }
    }

    fn msg(a: &Account, uid: u32, from: &str, subject: &str) -> MessageMeta {
        let mb = MailboxId::for_remote(&a.id, "INBOX");
        MessageMeta {
            id: MessageId::imap(&mb, 1, uid),
            account: a.id.clone(),
            mailbox: mb,
            uid,
            remote_id: None,
            message_id: Some(format!("m{uid}@x.example")),
            in_reply_to: None,
            references: vec![],
            thread: ThreadId::new(format!("t{uid}")),
            from: Some(Address::new(None, from)),
            to: vec![],
            cc: vec![],
            subject: subject.into(),
            snippet: String::new(),
            date: 100,
            flags: Flags::default(),
            size: 1,
            has_attachments: false,
        }
    }

    #[test]
    fn device_rules_run_through_the_op_log() {
        let mut s = Store::open_in_memory().unwrap();
        let a = icloud();
        s.upsert_account(&a).unwrap();
        for (name, role) in [("INBOX", MailboxRole::Inbox), ("Receipts", MailboxRole::Other)] {
            s.upsert_mailbox(&Mailbox {
                id: MailboxId::for_remote(&a.id, name),
                account: a.id.clone(),
                remote_name: name.into(),
                name: name.into(),
                role,
                uid_validity: Some(1),
                unread: 0,
                total: 0,
            })
            .unwrap();
        }
        let mut msgs = vec![msg(&a, 1, "orders@apple.example", "Your receipt"), msg(&a, 2, "mira@lakeside.example", "Lunch?")];
        s.upsert_messages(&mut msgs).unwrap();
        let rule = Rule {
            id: "apple".into(),
            name: "Apple receipts".into(),
            enabled: true,
            mailbox: mailbox_key(&a),
            conditions: vec![pm_rules::Condition::From("@apple.example".into())],
            actions: vec![pm_rules::Action::MarkRead, pm_rules::Action::Move("Receipts".into())],
        };
        save(&s, &[rule], 1).unwrap();
        assert_eq!(host(&s, &a), Host::None, "iCloud has no Sieve");
        assert_eq!(rows(&s, &[])[0].badge(), "Runs when Penmail is open");
        assert_eq!(provider_count(&s), 0, "device rules don't count against the limit");
        let n = run_local(&mut s, &a, &msgs, 200);
        assert_eq!(n, 2);
        let ops = s.open_ops().unwrap();
        assert_eq!(ops.len(), 2);
        assert!(ops.iter().all(|o| o.message == msgs[0].id), "only the matching message");
        // A host that answers ManageSieve takes the rule over.
        s.set_kv(&sieve_key(&a), "yes").unwrap();
        let row = &rows(&s, &[("apple".into(), Drift::Edited)])[0];
        assert_eq!(row.placement, Placement::Sieve);
        assert_eq!(row.badge(), "Needs attention: changed at provider");
        assert_eq!(provider_count(&s), 1);
    }

    #[test]
    fn apply_existing_runs_over_stored_inbox_mail_and_undoes_through_op_log() {
        let mut s = Store::open_in_memory().unwrap();
        let a = icloud();
        s.upsert_account(&a).unwrap();
        for (name, role) in [("INBOX", MailboxRole::Inbox), ("Receipts", MailboxRole::Other)] {
            s.upsert_mailbox(&Mailbox {
                id: MailboxId::for_remote(&a.id, name),
                account: a.id.clone(),
                remote_name: name.into(),
                name: name.into(),
                role,
                uid_validity: Some(1),
                unread: 0,
                total: 0,
            })
            .unwrap();
        }
        let mut msgs = vec![
            msg(&a, 1, "orders@apple.example", "Your receipt"),
            msg(&a, 2, "mira@lakeside.example", "Lunch?"),
            msg(&a, 3, "billing@apple.example", "Invoice #9"),
        ];
        s.upsert_messages(&mut msgs).unwrap();
        let rules = vec![Rule {
            id: "apple".into(),
            name: "Apple receipts".into(),
            enabled: true,
            mailbox: mailbox_key(&a),
            conditions: vec![pm_rules::Condition::From("@apple.example".into())],
            actions: vec![pm_rules::Action::Move("Receipts".into())],
        }];
        let mut ticks = 0;
        let (scanned, matched, ops) = run_existing(&mut s, &rules, 300, |_, _, _| ticks += 1);
        assert_eq!(scanned, 3);
        assert_eq!(matched, 2);
        assert_eq!(ops.len(), 2);
        assert!(ticks >= 2);
        assert_eq!(s.inbox_messages_for_account(&a.id).unwrap().len(), 1);
        for op in ops.into_iter().rev() {
            s.undo_op(op, 305).unwrap();
        }
        assert_eq!(s.inbox_messages_for_account(&a.id).unwrap().len(), 3, "all moved mail restored");
    }

    #[test]
    fn gmail_missing_filter_scope_marks_device_host_and_reports_account() {
        let s = Store::open_in_memory().unwrap();
        let g = Account {
            id: AccountId::new("g1"),
            provider: ProviderKind::Gmail,
            email: "alex@northwind.example".into(),
            display_name: None,
            color: 0,
            imap: None,
            aliases: vec![],
            parent: None,
            send_mode: pm_core::SendMode::Unknown,
        };
        s.upsert_account(&g).unwrap();
        s.set_kv(&pm_sync::gmail::oauth::rules_scope_kv_key(&g.id), "no").unwrap();
        assert_eq!(host(&s, &g), Host::None);
        assert_eq!(gmail_needs_filter_scope(&s), vec![g.id.clone()]);

        s.set_kv(&pm_sync::gmail::oauth::rules_scope_kv_key(&g.id), "yes").unwrap();
        assert!(gmail_needs_filter_scope(&s).is_empty());
    }

    #[test]
    fn shared_graph_account_runs_rules_locally_never_at_provider() {
        let mut s = Store::open_in_memory().unwrap();
        let parent = Account {
            id: AccountId::new("g-parent"),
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
            id: AccountId::new("g-child"),
            provider: ProviderKind::Graph,
            email: "support@northwind.example".into(),
            display_name: Some("Support".into()),
            color: 2,
            imap: None,
            aliases: vec![],
            parent: Some(parent.id.clone()),
            send_mode: pm_core::SendMode::SendAs,
        };
        s.upsert_account(&parent).unwrap();
        s.upsert_account(&child).unwrap();
        assert_eq!(host(&s, &parent), Host::Graph);
        assert_eq!(host(&s, &child), Host::None, "shared Graph mailboxes never install provider rules");

        for (name, role) in [("INBOX", MailboxRole::Inbox), ("VIP", MailboxRole::Other)] {
            s.upsert_mailbox(&Mailbox {
                id: MailboxId::for_remote(&child.id, name),
                account: child.id.clone(),
                remote_name: name.into(),
                name: name.into(),
                role,
                uid_validity: None,
                unread: 0,
                total: 0,
            })
            .unwrap();
        }
        let mut msgs = vec![msg(&child, 0, "vip@client.example", "Urgent")];
        msgs[0].id = MessageId::new("graph:g-child:m1");
        msgs[0].remote_id = Some("m1".into());
        s.upsert_messages(&mut msgs).unwrap();

        let rule = Rule {
            id: "vip-shared".into(),
            name: "VIP support".into(),
            enabled: true,
            mailbox: mailbox_key(&child),
            conditions: vec![pm_rules::Condition::From("@client.example".into())],
            actions: vec![pm_rules::Action::Move("VIP".into())],
        };
        save(&s, &[rule], 1).unwrap();
        let list = rows(&s, &[]);
        assert_eq!(list[0].placement, Placement::Device);
        assert_eq!(provider_count(&s), 0);
        let n = run_local(&mut s, &child, &msgs, 200);
        assert_eq!(n, 1, "local rule runs on new shared-mailbox mail");
    }
}
