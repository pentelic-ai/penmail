//! The store ↔ vault glue: what this Mac syncs, as `pm_vault` snapshots, and how changes from
//! other Macs land back in the store. Pure functions over a [`Store`], so they're tested without
//! the network.
//!
//! Record ids are stable across Macs (a mailbox is `provider:address`, never the random local
//! account id), so the same mailbox added on two Macs is one record. Credentials are never in
//! here: a mailbox that arrives from another Mac shows up without a password and asks for one.

use std::collections::BTreeMap;

use pm_core::{Account, AccountId, Identity, ImapSettings, ProviderKind, Template};
use pm_store::Store;
use pm_vault::{Doc, Snapshot, collections as C};
use serde_json::{Map, Value, json};

/// Keys in the store's key/value table.
pub mod keys {
    /// This Mac's `pm_vault::Local` (document, server version, dirty flag).
    pub const LOCAL: &str = "vault.local";
    /// The HLC node id for this Mac (random, made once).
    pub const NODE: &str = "vault.node";
    /// Settings that sync live under this prefix (`setting.<name>`).
    pub const SETTING: &str = "setting.";
    /// Vault-synced saved searches (Plus) live under `saved_search.<id>`.
    pub const SAVED_SEARCH: &str = "saved_search.";
}

/// Vault collection name for Plus saved searches.
const SAVED_SEARCHES_COLLECTION: &str = "saved_searches";

fn account_key(a: &Account) -> String {
    format!("{}:{}", a.provider.as_str(), a.email.to_lowercase())
}

fn obj(v: Value) -> Map<String, Value> {
    match v {
        Value::Object(m) => m,
        _ => Map::new(),
    }
}

/// What this Mac holds now, per collection.
pub fn snapshot(store: &Store) -> pm_store::Result<BTreeMap<&'static str, Snapshot>> {
    let accounts = store.accounts()?;
    let key_of: BTreeMap<AccountId, String> = accounts.iter().map(|a| (a.id.clone(), account_key(a))).collect();
    let mut out = BTreeMap::new();

    let mut boxes = Snapshot::new();
    let mut ids = Snapshot::new();
    for (pos, a) in accounts.iter().enumerate() {
        let mut entry = obj(json!({
            "provider": a.provider.as_str(),
            "email": a.email,
            "name": a.display_name,
            "color": a.color,
            "imap": a.imap,
            "aliases": a.aliases,
            "send_mode": a.send_mode.as_str(),
            "position": pos,
        }));
        if let Some(parent_key) = a.parent.as_ref().and_then(|pid| key_of.get(pid)) {
            entry.insert("parent".into(), json!(parent_key));
        }
        boxes.insert(account_key(a), entry);
        for i in store.identities(&a.id)? {
            ids.insert(
                format!("{}/{}", account_key(a), i.email.to_lowercase()),
                obj(json!({ "account": account_key(a), "email": i.email, "name": i.name, "signature": i.signature, "default": i.is_default })),
            );
        }
    }
    out.insert(C::MAILBOXES, boxes);
    out.insert(C::IDENTITIES, ids);

    let mut snoozes = Snapshot::new();
    for (key, account, until) in store.snoozes()? {
        if let Some(ak) = key_of.get(&account) {
            snoozes.insert(format!("{ak}/{key}"), obj(json!({ "account": ak, "key": key, "until": until })));
        }
    }
    out.insert(C::SNOOZES, snoozes);

    let mut rules = Snapshot::new();
    for (pos, (id, body)) in store.rules()?.into_iter().enumerate() {
        let mut m = obj(serde_json::from_str(&body).unwrap_or(Value::Null));
        m.insert("position".into(), json!(pos));
        rules.insert(id, m);
    }
    out.insert(C::RULES, rules);

    let mut settings = Map::new();
    for (k, v) in store.kv_prefix(keys::SETTING)? {
        settings.insert(k[keys::SETTING.len()..].to_owned(), serde_json::from_str(&v).unwrap_or(Value::String(v)));
    }
    let mut s = Snapshot::new();
    if !settings.is_empty() {
        s.insert("app".into(), settings);
    }
    out.insert(C::SETTINGS, s);

    let mut saved_searches = Snapshot::new();
    for (k, v) in store.kv_prefix(keys::SAVED_SEARCH)? {
        let id = k[keys::SAVED_SEARCH.len()..].to_owned();
        let m = obj(serde_json::from_str(&v).unwrap_or(Value::Null));
        if !m.is_empty() {
            saved_searches.insert(id, m);
        }
    }
    out.insert(SAVED_SEARCHES_COLLECTION, saved_searches);
    let mut templates = Snapshot::new();
    for t in store.templates()? {
        templates.insert(
            t.id.clone(),
            obj(json!({
                "title": t.title,
                "shortcut": t.shortcut,
                "body": t.body,
                "updated_at": t.updated_at,
            })),
        );
    }
    out.insert(C::TEMPLATES, templates);
    Ok(out)
}

/// Records what changed on this Mac. Returns whether the document changed.
pub fn record_local(store: &Store, doc: &mut Doc, clock: &mut pm_vault::Clock, wall_ms: u64) -> pm_store::Result<bool> {
    let mut changed = false;
    for (name, snap) in snapshot(store)? {
        changed |= doc.apply_snapshot(name, &snap, clock, wall_ms);
    }
    Ok(changed)
}

/// What applying a merge did, for the status line.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Applied {
    pub mailboxes_added: Vec<String>,
    /// Shared-mailbox children materialized from the vault under an already-present parent
    /// (they use the parent's sign-in and need no credential prompt of their own).
    pub shared_added: Vec<AccountId>,
    pub changes: usize,
}

fn s(m: &Map<String, Value>, k: &str) -> Option<String> {
    m.get(k).and_then(Value::as_str).map(str::to_owned)
}

/// Writes into the store what changed in the document since `before` (the doc as it was when
/// this Mac's state was last recorded). Records this Mac changed meanwhile were recorded into
/// `before` first, so only other Macs' edits arrive here.
pub fn apply_remote(store: &Store, before: &Doc, after: &Doc, now: i64) -> pm_store::Result<Applied> {
    let mut applied = Applied::default();
    let locals = store.accounts()?;
    let mut by_key: BTreeMap<String, Account> = locals.iter().map(|a| (account_key(a), a.clone())).collect();

    // Mailboxes first: identities and snoozes hang off them. Parents always run before children;
    // any child whose parent is not on this Mac yet is held back and retried on a later apply.
    let live_after_boxes = after.live(C::MAILBOXES);
    let (changed, removed) = Doc::diff(&before.live(C::MAILBOXES), &live_after_boxes);
    let mut to_apply: Vec<(bool, i64, String, &Map<String, Value>)> = changed
        .iter()
        .map(|(k, m)| (s(m, "parent").is_some(), m.get("position").and_then(Value::as_i64).unwrap_or(i64::MAX), k.clone(), m))
        .collect();
    // Retry any previously held-back children that are live in `after` but not yet in local `by_key`.
    for (k, m) in &live_after_boxes {
        if !changed.contains_key(k) && !by_key.contains_key(k) && s(m, "parent").is_some() {
            to_apply.push((true, m.get("position").and_then(Value::as_i64).unwrap_or(i64::MAX), k.clone(), m));
        }
    }
    to_apply.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)).then_with(|| a.2.cmp(&b.2)));
    let mut newly_materialized_shared_keys: Vec<String> = Vec::new();
    for (_, _, key, m) in to_apply {
        let provider = s(m, "provider").and_then(|p| ProviderKind::parse(&p)).unwrap_or(ProviderKind::Imap);
        let Some(email) = s(m, "email") else { continue };
        let parent = if let Some(parent_key) = s(m, "parent") {
            match by_key.get(&parent_key) {
                Some(p) => Some(p.id.clone()),
                // Parent hasn't arrived on this Mac yet: hold this child back; never create dangling.
                None => continue,
            }
        } else {
            None
        };
        let existing = by_key.get(&key).cloned();
        let account = Account {
            id: existing
                .as_ref()
                .map(|a| a.id.clone())
                .unwrap_or_else(|| AccountId::new(pm_crypto::random_token(9).unwrap_or_else(|_| key.clone()))),
            provider,
            email: email.clone(),
            display_name: s(m, "name"),
            color: m.get("color").and_then(Value::as_u64).unwrap_or(0) as u8,
            imap: m.get("imap").cloned().and_then(|v| serde_json::from_value::<ImapSettings>(v).ok()),
            aliases: m.get("aliases").cloned().and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default(),
            parent: parent.clone(),
            send_mode: s(m, "send_mode").map(|v| pm_core::SendMode::parse(&v)).unwrap_or_default(),
        };
        if existing.is_none() {
            if parent.is_some() {
                applied.shared_added.push(account.id.clone());
                newly_materialized_shared_keys.push(key.clone());
            } else {
                applied.mailboxes_added.push(email);
            }
        }
        store.upsert_account(&account)?;
        by_key.insert(key.clone(), account);
        applied.changes += 1;
    }
    for key in &removed {
        if let Some(a) = by_key.remove(key) {
            store.delete_account(&a.id)?;
            applied.changes += 1;
        }
    }

    let live_after_ids = after.live(C::IDENTITIES);
    let (changed, removed) = Doc::diff(&before.live(C::IDENTITIES), &live_after_ids);
    for m in changed.values() {
        let (Some(ak), Some(email)) = (s(m, "account"), s(m, "email")) else { continue };
        let Some(a) = by_key.get(&ak) else { continue };
        store.upsert_identity(&Identity {
            id: 0,
            account: a.id.clone(),
            email,
            name: s(m, "name"),
            signature: s(m, "signature"),
            is_default: m.get("default").and_then(Value::as_bool).unwrap_or(false),
        })?;
        applied.changes += 1;
    }
    // Also restore identities for any held-back shared children that just materialized.
    if !newly_materialized_shared_keys.is_empty() {
        for (id_key, m) in &live_after_ids {
            if changed.contains_key(id_key) {
                continue;
            }
            let (Some(ak), Some(email)) = (s(m, "account"), s(m, "email")) else { continue };
            if !newly_materialized_shared_keys.contains(&ak) {
                continue;
            }
            if let Some(a) = by_key.get(&ak) {
                store.upsert_identity(&Identity {
                    id: 0,
                    account: a.id.clone(),
                    email,
                    name: s(m, "name"),
                    signature: s(m, "signature"),
                    is_default: m.get("default").and_then(Value::as_bool).unwrap_or(false),
                })?;
                applied.changes += 1;
            }
        }
    }
    for id in &removed {
        let Some((ak, email)) = id.split_once('/') else { continue };
        if let Some(a) = by_key.get(ak) {
            store.delete_identity(&a.id, email)?;
            applied.changes += 1;
        }
    }

    let (changed, removed) = Doc::diff(&before.live(C::SNOOZES), &after.live(C::SNOOZES));
    for m in changed.values() {
        let (Some(ak), Some(key), Some(until)) = (s(m, "account"), s(m, "key"), m.get("until").and_then(Value::as_i64)) else { continue };
        if let Some(a) = by_key.get(&ak) {
            store.put_snooze(&key, &a.id, until, now)?;
            applied.changes += 1;
        }
    }
    for id in &removed {
        let Some((ak, key)) = id.split_once('/') else { continue };
        if let Some(a) = by_key.get(ak) {
            store.delete_snooze_key(key, &a.id)?;
            applied.changes += 1;
        }
    }

    let (changed, removed) = Doc::diff(&before.live(C::RULES), &after.live(C::RULES));
    for (id, m) in &changed {
        let mut body = m.clone();
        let pos = body.remove("position").and_then(|v| v.as_i64()).unwrap_or(0);
        store.put_rule(id, &Value::Object(body).to_string(), pos, now)?;
        applied.changes += 1;
    }
    for id in &removed {
        store.delete_rule(id)?;
        applied.changes += 1;
    }

    let before_s = before.live(C::SETTINGS).remove("app").unwrap_or_default();
    let after_s = after.live(C::SETTINGS).remove("app").unwrap_or_default();
    for (k, v) in &after_s {
        if before_s.get(k) != Some(v) {
            store.set_kv(&format!("{}{k}", keys::SETTING), &v.to_string())?;
            applied.changes += 1;
        }
    }
    for k in before_s.keys().filter(|k| !after_s.contains_key(*k)) {
        store.delete_kv(&format!("{}{k}", keys::SETTING))?;
        applied.changes += 1;
    }

    let (changed, removed) = Doc::diff(&before.live(SAVED_SEARCHES_COLLECTION), &after.live(SAVED_SEARCHES_COLLECTION));
    for (id, m) in &changed {
        store.set_kv(&format!("{}{id}", keys::SAVED_SEARCH), &Value::Object(m.clone()).to_string())?;
        applied.changes += 1;
    }
    for id in &removed {
        store.delete_kv(&format!("{}{id}", keys::SAVED_SEARCH))?;
        applied.changes += 1;
    }

    let (changed, removed) = Doc::diff(&before.live(C::TEMPLATES), &after.live(C::TEMPLATES));
    for (id, m) in &changed {
        let (Some(title), Some(shortcut), Some(body)) = (s(m, "title"), s(m, "shortcut"), s(m, "body")) else { continue };
        let updated_at = m.get("updated_at").and_then(Value::as_i64).unwrap_or(now);
        store.put_template(&Template { id: id.clone(), title, shortcut, body, updated_at })?;
        applied.changes += 1;
    }
    for id in &removed {
        store.delete_template(id)?;
        applied.changes += 1;
    }
    Ok(applied)
}

/// The HLC node id for this Mac, made once.
pub fn node(store: &Store) -> String {
    if let Ok(Some(n)) = store.kv(keys::NODE) {
        return n;
    }
    let n = pm_crypto::random_token(6).unwrap_or_else(|_| "mac".into());
    let _ = store.set_kv(keys::NODE, &n);
    n
}

pub fn load_local(store: &Store) -> pm_vault::Local {
    store.kv_json(keys::LOCAL).ok().flatten().unwrap_or_default()
}

pub fn save_local(store: &Store, local: &pm_vault::Local) -> pm_store::Result<()> {
    store.set_kv_json(keys::LOCAL, local)
}

/// A synced setting (`setting.<name>`), as JSON.
#[cfg_attr(not(test), allow(dead_code))] // Settings → Privacy and the rules screen read these.
pub fn setting(store: &Store, name: &str) -> Option<Value> {
    store.kv(&format!("{}{name}", keys::SETTING)).ok().flatten().and_then(|v| serde_json::from_str(&v).ok())
}

#[cfg_attr(not(test), allow(dead_code))]
pub fn set_setting(store: &Store, name: &str, v: &Value) -> pm_store::Result<()> {
    store.set_kv(&format!("{}{name}", keys::SETTING), &v.to_string())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use pm_core::{Endpoint, MailboxRole, Security};
    use pm_vault::Clock;

    use super::*;

    fn account(id: &str, email: &str) -> Account {
        Account {
            id: AccountId::new(id),
            provider: ProviderKind::Imap,
            email: email.into(),
            display_name: Some("Fernhill support".into()),
            color: 3,
            imap: Some(ImapSettings {
                imap: Endpoint::new("imap.fernhill.example", 993, Security::Tls),
                smtp: Endpoint::new("smtp.fernhill.example", 465, Security::Tls),
                username: email.into(),
            }),
            aliases: vec![],
            parent: None,
            send_mode: pm_core::SendMode::Unknown,
        }
    }

    fn mac_a() -> Store {
        let s = Store::open_in_memory().unwrap();
        let a = account("local-a", "support@fernhill.example");
        s.upsert_account(&a).unwrap();
        s.upsert_identity(&Identity {
            id: 0,
            account: a.id.clone(),
            email: "support@fernhill.example".into(),
            name: Some("Fernhill support".into()),
            signature: Some("— Fernhill".into()),
            is_default: true,
        })
        .unwrap();
        s.upsert_mailbox(&pm_core::Mailbox {
            id: pm_core::MailboxId::for_remote(&a.id, "INBOX"),
            account: a.id.clone(),
            remote_name: "INBOX".into(),
            name: "Inbox".into(),
            role: MailboxRole::Inbox,
            uid_validity: None,
            unread: 0,
            total: 0,
        })
        .unwrap();
        s.put_snooze("m1@lakeside.example", &a.id, 5000, 1).unwrap();
        s.put_rule("r1", r#"{"name":"Receipts","enabled":true}"#, 0, 1).unwrap();
        s.put_template(&pm_core::Template {
            id: "tpl-followup".into(),
            title: "Follow-up after demo".into(),
            shortcut: ";followup".into(),
            body: "Hi {{first_name}}, checking in on {{topic}}.".into(),
            updated_at: 1000,
        })
        .unwrap();
        set_setting(&s, "density", &json!("compact")).unwrap();
        s.set_kv("pref.crash_reports", "true").unwrap();
        s.set_kv("pref.recent_searches", r#"[{"query":"from:stripe","hits":5}]"#).unwrap();
        s.set_kv("saved_search.ss-1", r#"{"id":"ss-1","name":"Q4 Stripe payouts","query":"from:stripe after:2026-10","position":0}"#)
            .unwrap();
        s
    }

    #[test]
    fn a_second_mac_gets_the_whole_setup_without_credentials() {
        let a = mac_a();
        let mut doc = Doc::new();
        assert!(record_local(&a, &mut doc, &mut Clock::new("a"), 1000).unwrap());
        // Nothing in the document is a credential or mail content.
        let text = serde_json::to_string(&doc).unwrap();
        assert!(!text.contains("password") && !text.contains("local-a"));
        assert!(!text.contains("crash_reports"), "device preferences stay on the device");

        let b = Store::open_in_memory().unwrap();
        let applied = apply_remote(&b, &Doc::new(), &doc, 2).unwrap();
        assert_eq!(applied.mailboxes_added, ["support@fernhill.example"]);
        let acct = &b.accounts().unwrap()[0];
        assert_ne!(acct.id.as_str(), "local-a", "a fresh local id on each Mac");
        assert_eq!((acct.display_name.as_deref(), acct.color), (Some("Fernhill support"), 3));
        assert_eq!(acct.imap.as_ref().unwrap().imap.host, "imap.fernhill.example");
        assert_eq!(b.identities(&acct.id).unwrap()[0].signature.as_deref(), Some("— Fernhill"));
        assert_eq!(b.snoozes().unwrap(), vec![("m1@lakeside.example".into(), acct.id.clone(), 5000)]);
        assert_eq!(b.rules().unwrap()[0].0, "r1");
        assert_eq!(b.templates().unwrap().len(), 1);
        assert_eq!(b.templates().unwrap()[0].shortcut, ";followup");
        assert_eq!(setting(&b, "density"), Some(json!("compact")));
        assert_eq!(b.kv("pref.crash_reports").unwrap(), None);
        assert_eq!(b.kv("pref.recent_searches").unwrap(), None, "recent searches stay device-only");
        assert!(
            b.kv("saved_search.ss-1").unwrap().as_deref().is_some_and(|v| v.contains("Q4 Stripe payouts")),
            "saved searches sync through the encrypted vault"
        );

        // B's own snapshot of what it received is the same document: nothing to push back.
        let mut doc_b = doc.clone();
        assert!(!record_local(&b, &mut doc_b, &mut Clock::new("b"), 3000).unwrap());
    }

    #[test]
    fn the_same_mailbox_added_on_two_macs_is_one_record() {
        let a = mac_a();
        let b = Store::open_in_memory().unwrap();
        b.upsert_account(&account("local-b", "Support@Fernhill.example")).unwrap();
        let (mut da, mut db) = (Doc::new(), Doc::new());
        record_local(&a, &mut da, &mut Clock::new("a"), 1000).unwrap();
        record_local(&b, &mut db, &mut Clock::new("b"), 2000).unwrap();
        let before = db.clone();
        db.merge(&da);
        assert_eq!(db.live(C::MAILBOXES).len(), 1);
        let applied = apply_remote(&b, &before, &db, 3).unwrap();
        assert!(applied.mailboxes_added.is_empty());
        assert_eq!(b.accounts().unwrap().len(), 1);
        assert_eq!(b.accounts().unwrap()[0].id.as_str(), "local-b");
    }

    #[test]
    fn deletes_and_edits_from_another_mac_land_and_local_edits_survive() {
        let a = mac_a();
        let b = Store::open_in_memory().unwrap();
        let (mut ca, mut cb) = (Clock::new("a"), Clock::new("b"));
        let mut da = Doc::new();
        record_local(&a, &mut da, &mut ca, 1000).unwrap();
        apply_remote(&b, &Doc::new(), &da, 1).unwrap();
        let mut db = da.clone();

        // A wakes the snooze and edits the signature; B renames a rule at the same time.
        let acct_a = a.accounts().unwrap()[0].id.clone();
        a.delete_snooze_key("m1@lakeside.example", &acct_a).unwrap();
        let mut id = a.identities(&acct_a).unwrap().remove(0);
        id.signature = Some("— Alex at Fernhill".into());
        a.upsert_identity(&id).unwrap();
        record_local(&a, &mut da, &mut ca, 2000).unwrap();
        b.put_rule("r1", r#"{"name":"Receipts → Archive","enabled":true}"#, 0, 2).unwrap();
        record_local(&b, &mut db, &mut cb, 2100).unwrap();

        let before = db.clone();
        db.merge(&da);
        apply_remote(&b, &before, &db, 3).unwrap();
        let acct_b = b.accounts().unwrap()[0].id.clone();
        assert!(b.snoozes().unwrap().is_empty());
        assert_eq!(b.identities(&acct_b).unwrap()[0].signature.as_deref(), Some("— Alex at Fernhill"));
        assert!(b.rules().unwrap()[0].1.contains("Receipts → Archive"), "B's own edit is kept");

        // And A removing the mailbox removes it on B.
        a.delete_account(&acct_a).unwrap();
        record_local(&a, &mut da, &mut ca, 3000).unwrap();
        let before = db.clone();
        db.merge(&da);
        apply_remote(&b, &before, &db, 4).unwrap();
        assert!(b.accounts().unwrap().is_empty());
    }

    #[test]
    fn gmail_device_only_kv_and_default_identity_never_leak_to_vault() {
        let store = Store::open_in_memory().unwrap();
        let acct = Account {
            id: AccountId::new("g-local-1"),
            provider: ProviderKind::Gmail,
            email: "alex@northwind.example".into(),
            display_name: None,
            color: 0,
            imap: None,
            aliases: vec![],
            parent: None,
            send_mode: pm_core::SendMode::Unknown,
        };
        store.upsert_account(&acct).unwrap();
        store
            .upsert_identity(&Identity {
                id: 0,
                account: acct.id.clone(),
                email: acct.email.clone(),
                name: None,
                signature: None,
                is_default: true,
            })
            .unwrap();
        // Device-only Gmail metadata stored under acct.{id}.gmail.* must never enter the vault.
        store.set_kv(&pm_sync::gmail::oauth::sub_kv_key(&acct.id), "google-sub-999888").unwrap();
        store.set_kv(&pm_sync::gmail::oauth::rules_scope_kv_key(&acct.id), "no").unwrap();
        let aliases = vec![
            pm_sync::gmail::SendAsAlias {
                send_as_email: "alex@northwind.example".into(),
                display_name: Some("Alex From Google".into()),
                is_primary: true,
                is_default: true,
                verification_status: Some("accepted".into()),
            },
            pm_sync::gmail::SendAsAlias {
                send_as_email: "alias@northwind.example".into(),
                display_name: Some("Billing Alias".into()),
                is_primary: false,
                is_default: false,
                verification_status: Some("accepted".into()),
            },
        ];
        store.set_kv(&pm_sync::gmail::sendas_kv_key(&acct.id), &serde_json::to_string(&aliases).unwrap()).unwrap();
        store.set_kv(&pm_sync::gmail::sendas_fetched_at_kv_key(&acct.id), "1796395000").unwrap();
        store.set_kv(&pm_sync::gmail::draft_kv_key(&acct.id, "local-draft-7"), "r-gmail-draft-99").unwrap();
        store.set_kv(&pm_sync::gmail::send_msgid_kv_key(&acct.id, "local-draft-7"), "msgid-canary@northwind.example").unwrap();

        let snap = snapshot(&store).unwrap();
        let serialized = serde_json::to_string(&snap).unwrap();
        assert!(!serialized.contains("google-sub-999888"), "Google sub must stay device-only");
        assert!(!serialized.contains("rules_scope"), "Gmail scope flag must stay device-only");
        assert!(!serialized.contains("Alex From Google"), "Google displayName must not enter vault");
        assert!(!serialized.contains("Billing Alias"), "Gmail send-as displayName must not enter vault");
        assert!(!serialized.contains("alias@northwind.example"), "Gmail send-as aliases must stay device-only");
        assert!(!serialized.contains("r-gmail-draft-99"), "Gmail draft id must stay device-only");
        assert!(!serialized.contains("msgid-canary@northwind.example"), "Gmail send msgid must stay device-only");
        let id_rec = &snap[C::IDENTITIES]["gmail:alex@northwind.example/alex@northwind.example"];
        assert!(id_rec["name"].is_null(), "default Gmail identity name stays None until user types one");
        assert!(id_rec["signature"].is_null());
    }

    #[test]
    fn child_mailbox_syncs_with_parent_link() {
        let a = Store::open_in_memory().unwrap();
        let parent_a = Account {
            id: AccountId::new("pa-1"),
            provider: ProviderKind::Graph,
            email: "alex@northwind.example".into(),
            display_name: Some("Alex".into()),
            color: 0,
            imap: None,
            aliases: vec![],
            parent: None,
            send_mode: pm_core::SendMode::Unknown,
        };
        let child_a = Account {
            id: AccountId::new("ca-1"),
            provider: ProviderKind::Graph,
            email: "support@northwind.example".into(),
            display_name: Some("Northwind Support".into()),
            color: 3,
            imap: None,
            aliases: vec![],
            parent: Some(parent_a.id.clone()),
            send_mode: pm_core::SendMode::OnBehalf,
        };
        a.upsert_account(&parent_a).unwrap();
        a.upsert_account(&child_a).unwrap();
        a.upsert_identity(&Identity {
            id: 0,
            account: child_a.id.clone(),
            email: "support@northwind.example".into(),
            name: Some("Northwind Support".into()),
            signature: None,
            is_default: true,
        })
        .unwrap();

        let mut doc = Doc::new();
        record_local(&a, &mut doc, &mut Clock::new("mac-a"), 1000).unwrap();

        // Mac B already has the parent signed in under its own local account id.
        let b = Store::open_in_memory().unwrap();
        let parent_b = Account { id: AccountId::new("pb-local"), ..parent_a.clone() };
        b.upsert_account(&parent_b).unwrap();
        let mut doc_b = Doc::new();
        record_local(&b, &mut doc_b, &mut Clock::new("mac-b"), 900).unwrap();
        let before = doc_b.clone();
        doc_b.merge(&doc);

        let applied = apply_remote(&b, &before, &doc_b, 2).unwrap();
        assert!(applied.mailboxes_added.is_empty(), "shared child must not prompt for its own credentials");
        assert_eq!(applied.shared_added.len(), 1);
        let accts_b = b.accounts().unwrap();
        assert_eq!(accts_b.len(), 2);
        assert_eq!(accts_b[0].id, parent_b.id);
        assert_eq!(accts_b[1].email, "support@northwind.example");
        assert_eq!(accts_b[1].parent, Some(parent_b.id.clone()));
        assert_eq!(accts_b[1].send_mode, pm_core::SendMode::OnBehalf);
        assert_eq!(b.identities(&accts_b[1].id).unwrap().len(), 1);
    }

    #[test]
    fn child_before_parent_is_held_then_applied() {
        // Construct a remote doc containing ONLY the child (parent hasn't arrived yet).
        let mut doc1 = Doc::new();
        let mut clock = Clock::new("mac-a");
        let mut boxes1 = Snapshot::new();
        boxes1.insert(
            "graph:support@northwind.example".into(),
            obj(json!({
                "provider": "graph",
                "email": "support@northwind.example",
                "name": "Support",
                "color": 2,
                "parent": "graph:alex@northwind.example",
                "send_mode": "send_as",
                "position": 1,
            })),
        );
        doc1.apply_snapshot(C::MAILBOXES, &boxes1, &mut clock, 1000);
        let mut ids1 = Snapshot::new();
        ids1.insert(
            "graph:support@northwind.example/support@northwind.example".into(),
            obj(json!({
                "account": "graph:support@northwind.example",
                "email": "support@northwind.example",
                "name": "Support",
                "default": true,
            })),
        );
        doc1.apply_snapshot(C::IDENTITIES, &ids1, &mut clock, 1000);

        let b = Store::open_in_memory().unwrap();
        // First apply: parent is absent, so the child must be held back (never dangling).
        let applied1 = apply_remote(&b, &Doc::new(), &doc1, 1).unwrap();
        assert!(b.accounts().unwrap().is_empty(), "dangling child must not be inserted");
        assert!(applied1.shared_added.is_empty());

        // Second apply: parent arrives in doc2; child is already unchanged in doc1->doc2 diff,
        // yet must now be released and linked to the newly created parent.
        let mut doc2 = doc1.clone();
        let mut boxes2 = boxes1;
        boxes2.insert(
            "graph:alex@northwind.example".into(),
            obj(json!({
                "provider": "graph",
                "email": "alex@northwind.example",
                "name": "Alex",
                "color": 0,
                "send_mode": "unknown",
                "position": 0,
            })),
        );
        doc2.apply_snapshot(C::MAILBOXES, &boxes2, &mut clock, 2000);

        let applied2 = apply_remote(&b, &doc1, &doc2, 2).unwrap();
        assert_eq!(applied2.mailboxes_added, vec!["alex@northwind.example"]);
        assert_eq!(applied2.shared_added.len(), 1);
        let accts = b.accounts().unwrap();
        assert_eq!(accts.len(), 2);
        assert_eq!(accts[0].email, "alex@northwind.example");
        assert_eq!(accts[1].email, "support@northwind.example");
        assert_eq!(accts[1].parent, Some(accts[0].id.clone()));
        assert_eq!(accts[1].send_mode, pm_core::SendMode::SendAs);
        assert_eq!(b.identities(&accts[1].id).unwrap().len(), 1);
    }
}
