#![allow(clippy::unwrap_used)]

use super::*;
use pm_core::{Endpoint, Security};

fn account(id: &str, email: &str) -> Account {
    Account {
        id: AccountId::new(id),
        provider: ProviderKind::Imap,
        email: email.into(),
        display_name: None,
        color: 0,
        imap: Some(ImapSettings {
            imap: Endpoint::new("imap.lakeside.example", 993, Security::Tls),
            smtp: Endpoint::new("smtp.lakeside.example", 465, Security::Tls),
            username: email.into(),
        }),
        aliases: vec![],
    }
}

fn inbox(a: &str) -> Mailbox {
    let account = AccountId::new(a);
    Mailbox {
        id: MailboxId::for_remote(&account, "INBOX"),
        account,
        remote_name: "INBOX".into(),
        name: "Inbox".into(),
        role: MailboxRole::Inbox,
        uid_validity: Some(7),
        unread: 0,
        total: 0,
    }
}

fn msg(a: &str, uid: u32, subject: &str, mid: &str, refs: &[&str], date: i64) -> MessageMeta {
    let mb = inbox(a);
    MessageMeta {
        id: MessageId::imap(&mb.id, 7, uid),
        account: mb.account.clone(),
        mailbox: mb.id,
        uid,
        remote_id: None,
        message_id: Some(mid.into()),
        in_reply_to: refs.last().map(|s| s.to_string()),
        references: refs.iter().map(|s| s.to_string()).collect(),
        thread: ThreadId::new(""),
        from: Some(Address::new(Some("Mira Santos"), "mira@lakeside.example")),
        to: vec![Address::new(None, "support@fernhill.example")],
        cc: vec![],
        subject: subject.into(),
        snippet: format!("{subject} snippet"),
        date,
        flags: Flags::default(),
        size: 1200,
        has_attachments: false,
    }
}

fn seeded() -> Store {
    let mut s = Store::open_in_memory().unwrap();
    s.upsert_account(&account("a1", "support@fernhill.example")).unwrap();
    s.upsert_mailbox(&inbox("a1")).unwrap();
    let mut msgs = vec![
        msg("a1", 1, "Can't export report to PDF", "m1@lakeside.example", &[], 100),
        msg("a1", 2, "Re: Can't export report to PDF", "m2@fernhill.example", &["m1@lakeside.example"], 200),
        msg("a1", 3, "Quarterly invoice", "m3@harbor.example", &[], 300),
    ];
    s.upsert_messages(&mut msgs).unwrap();
    s
}

#[test]
fn migrates_to_latest_and_is_idempotent() {
    let dir = tempfile::tempdir().unwrap();
    let key = StoreKey::from_bytes([3; 32]);
    {
        let s = Store::open(dir.path(), key.clone()).unwrap();
        assert_eq!(s.schema_version().unwrap(), MIGRATIONS.len());
    }
    let s = Store::open(dir.path(), key).unwrap();
    assert_eq!(s.schema_version().unwrap(), MIGRATIONS.len());
}

#[test]
fn refuses_a_newer_schema() {
    let dir = tempfile::tempdir().unwrap();
    let key = StoreKey::from_bytes([3; 32]);
    {
        let s = Store::open(dir.path(), key.clone()).unwrap();
        s.conn.execute_batch("PRAGMA user_version = 99").unwrap();
    }
    assert!(matches!(Store::open(dir.path(), key), Err(Error::TooNew { found: 99, .. })));
}

#[test]
fn database_is_encrypted_at_rest() {
    let dir = tempfile::tempdir().unwrap();
    {
        let s = Store::open(dir.path(), StoreKey::from_bytes([5; 32])).unwrap();
        s.upsert_account(&account("a1", "needle-address@fernhill.example")).unwrap();
        s.conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)").unwrap();
    }
    let raw = std::fs::read(dir.path().join("penmail.db")).unwrap();
    assert!(!raw.windows(6).any(|w| w == b"needle"));
    assert!(!raw.starts_with(b"SQLite format 3"));
    // The wrong key can't read it.
    assert!(Store::open(dir.path(), StoreKey::from_bytes([6; 32])).is_err());
    // The right one can.
    let s = Store::open(dir.path(), StoreKey::from_bytes([5; 32])).unwrap();
    assert_eq!(s.accounts().unwrap()[0].email, "needle-address@fernhill.example");
}

#[test]
fn accounts_round_trip_without_credentials() {
    let s = Store::open_in_memory().unwrap();
    let mut a = account("a1", "support@fernhill.example");
    a.display_name = Some("Fernhill support".into());
    s.upsert_account(&a).unwrap();
    assert_eq!(s.accounts().unwrap(), vec![a.clone()]);
    assert_eq!(s.next_account_color().unwrap(), 1);
    let cols: Vec<String> = s
        .conn
        .prepare("SELECT name FROM pragma_table_info('accounts')")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert!(!cols.iter().any(|c| c.contains("pass") || c.contains("token") || c.contains("secret")));
}

#[test]
fn threads_join_by_references() {
    let s = seeded();
    let list = s.list(&ListFilter::AllInboxes, 50).unwrap();
    assert_eq!(list.len(), 3);
    assert_eq!(list[0].meta.subject, "Quarterly invoice");
    let reply = list.iter().find(|i| i.meta.uid == 2).unwrap();
    let orig = list.iter().find(|i| i.meta.uid == 1).unwrap();
    assert_eq!(reply.meta.thread, orig.meta.thread);
    assert_eq!(reply.thread_count, 2);
    assert_eq!(s.thread(&orig.meta.thread).unwrap().len(), 2);
}

#[test]
fn a_parent_arriving_after_its_reply_joins_the_thread() {
    let mut s = Store::open_in_memory().unwrap();
    s.upsert_account(&account("a1", "x@fernhill.example")).unwrap();
    s.upsert_mailbox(&inbox("a1")).unwrap();
    s.upsert_messages(&mut [msg("a1", 2, "Re: hi", "r@x.example", &["p@x.example"], 2)]).unwrap();
    s.upsert_messages(&mut [msg("a1", 1, "hi", "p@x.example", &[], 1)]).unwrap();
    let all = s.list(&ListFilter::AllInboxes, 10).unwrap();
    assert_eq!(all[0].meta.thread, all[1].meta.thread);
}

#[test]
fn flags_counts_and_upsert_keeps_rows() {
    let mut s = seeded();
    let mb = inbox("a1").id;
    s.recount(&mb).unwrap();
    assert_eq!(s.unread_inbox_count().unwrap(), 3);
    let first = s.list(&ListFilter::Mailbox(mb.clone()), 1).unwrap().remove(0).meta;
    s.set_flags(&first.id, Flags { seen: true, ..Flags::default() }).unwrap();
    assert_eq!(s.unread_inbox_count().unwrap(), 2);
    // Re-syncing the same message updates flags in place (the server's flags win).
    let mut again = vec![s.message(&first.id).unwrap()];
    again[0].flags.flagged = true;
    s.upsert_messages(&mut again).unwrap();
    assert!(s.message(&first.id).unwrap().flags.flagged);
    assert_eq!(s.list(&ListFilter::AllInboxes, 50).unwrap().len(), 3);
    s.recount(&mb).unwrap();
    let boxes = s.mailboxes(&AccountId::new("a1")).unwrap();
    assert_eq!((boxes[0].unread, boxes[0].total), (2, 3));
}

#[test]
fn expunged_uids_and_uidvalidity_reset() {
    let s = seeded();
    let mb = inbox("a1").id;
    assert_eq!(s.retain_uids(&mb, &[1, 3]).unwrap(), 1);
    assert_eq!(s.list(&ListFilter::AllInboxes, 50).unwrap().len(), 2);
    s.set_sync_state(&mb, SyncState { uid_validity: Some(7), uid_next: Some(4), highest_modseq: None }).unwrap();
    assert_eq!(s.sync_state(&mb).unwrap().uid_next, Some(4));
    s.set_sync_state(&mb, SyncState { uid_validity: Some(8), uid_next: Some(1), highest_modseq: None }).unwrap();
    assert!(s.list(&ListFilter::AllInboxes, 50).unwrap().is_empty());
}

#[test]
fn search_headers_and_bodies() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Store::open(dir.path(), StoreKey::from_bytes([1; 32])).unwrap();
    s.upsert_account(&account("a1", "support@fernhill.example")).unwrap();
    s.upsert_mailbox(&inbox("a1")).unwrap();
    s.upsert_messages(&mut [msg("a1", 1, "Can't export report to PDF", "m1@x", &[], 1), msg("a1", 2, "Lunch", "m2@x", &[], 2)]).unwrap();
    assert_eq!(s.search("expo", 10).unwrap().len(), 1);
    assert_eq!(s.search("mira", 10).unwrap().len(), 2);
    assert!(s.search("\"unbalanced OR", 10).unwrap().is_empty());
    let lunch = s.search("lunch", 10).unwrap().remove(0);
    s.put_body(&lunch.id, b"Subject: Lunch\r\n\r\nThe ramen place on Fifth", "The ramen place on Fifth").unwrap();
    assert_eq!(s.search("ramen", 10).unwrap()[0].id, lunch.id);
    // Bodies are on disk, sealed, and come back intact.
    assert_eq!(s.body(&lunch.id).unwrap().unwrap(), b"Subject: Lunch\r\n\r\nThe ramen place on Fifth");
    let files: Vec<_> = walk(&dir.path().join("bodies"));
    assert_eq!(files.len(), 1);
    assert!(!std::fs::read(&files[0]).unwrap().windows(5).any(|w| w == b"ramen"));
    // Deleting the message drops its body index.
    s.conn.execute("DELETE FROM messages WHERE id = ?1", [lunch.id.as_str()]).unwrap();
    assert!(s.search("ramen", 10).unwrap().is_empty());
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() { out.extend(walk(&p)) } else { out.push(p) }
    }
    out
}

#[test]
fn identities_and_reply_from_the_right_address() {
    let s = seeded();
    let a = AccountId::new("a1");
    s.upsert_identity(&Identity {
        id: 0,
        account: a.clone(),
        email: "alex@fernhill.example".into(),
        name: Some("Alex".into()),
        signature: None,
        is_default: true,
    })
    .unwrap();
    s.upsert_identity(&Identity {
        id: 0,
        account: a.clone(),
        email: "support@fernhill.example".into(),
        name: Some("Fernhill".into()),
        signature: None,
        is_default: false,
    })
    .unwrap();
    assert_eq!(s.identities(&a).unwrap().len(), 2);
    let m = s.list(&ListFilter::AllInboxes, 1).unwrap().remove(0).meta;
    assert_eq!(s.reply_identity(&m).unwrap().unwrap().email, "support@fernhill.example");
}

#[test]
fn deleting_an_account_cascades() {
    let s = seeded();
    s.delete_account(&AccountId::new("a1")).unwrap();
    assert!(s.accounts().unwrap().is_empty());
    assert!(s.list(&ListFilter::AllInboxes, 50).unwrap().is_empty());
    assert!(s.mailboxes(&AccountId::new("a1")).unwrap().is_empty());
}

#[test]
fn store_key_is_made_once_and_kept_in_the_keychain() {
    let secrets = pm_crypto::keychain::Memory::new();
    let a = StoreKey::load_or_create(&secrets, "default").unwrap();
    let b = StoreKey::load_or_create(&secrets, "default").unwrap();
    assert_eq!(a.0, b.0);
}

#[test]
fn search_operators() {
    use crate::query::parse;
    let mut s = Store::open_in_memory().unwrap();
    s.upsert_account(&account("a1", "support@fernhill.example")).unwrap();
    s.upsert_mailbox(&inbox("a1")).unwrap();
    let sent = Mailbox {
        id: MailboxId::for_remote(&AccountId::new("a1"), "Sent"),
        remote_name: "Sent".into(),
        name: "Sent".into(),
        role: MailboxRole::Sent,
        ..inbox("a1")
    };
    s.upsert_mailbox(&sent).unwrap();
    let mut a = msg("a1", 1, "Can't export report to PDF", "m1@x", &[], 10);
    a.has_attachments = true;
    let mut b = msg("a1", 2, "Invoice #1042 is ready", "m2@x", &[], 20);
    b.from = Some(Address::new(Some("Billing"), "billing@harbor.example"));
    b.flags.seen = true;
    let mut c = msg("a1", 3, "Re: Portal access", "m3@x", &[], 30);
    c.mailbox = sent.id.clone();
    c.id = MessageId::imap(&sent.id, 7, 3);
    c.from = Some(Address::new(Some("Fernhill Support"), "support@fernhill.example"));
    c.to = vec![Address::new(Some("Jordan Lee"), "jordan@brightwater.example")];
    c.flags.flagged = true;
    s.upsert_messages(&mut [a, b, c]).unwrap();
    let subj = |q: &str| s.search_query(&parse(q), 50).unwrap().into_iter().map(|i| i.meta.subject).collect::<Vec<_>>();
    assert_eq!(subj("from:mira"), ["Can't export report to PDF"]);
    assert_eq!(subj("from:billing@harbor.example"), ["Invoice #1042 is ready"]);
    assert_eq!(subj("to:jordan"), ["Re: Portal access"]);
    assert_eq!(subj("to:\"Jordan Lee\""), ["Re: Portal access"]);
    assert_eq!(subj("subject:invoice"), ["Invoice #1042 is ready"]);
    assert_eq!(subj("has:attachment"), ["Can't export report to PDF"]);
    assert_eq!(subj("is:unread"), ["Re: Portal access", "Can't export report to PDF"]);
    assert_eq!(subj("is:read"), ["Invoice #1042 is ready"]);
    assert_eq!(subj("is:starred"), ["Re: Portal access"]);
    assert_eq!(subj("in:sent"), ["Re: Portal access"]);
    assert_eq!(subj("in:inbox -invoice"), ["Can't export report to PDF"]);
    // Free words: subject, people, snippet; prefixes.
    assert_eq!(subj("expo pdf"), ["Can't export report to PDF"]);
    assert_eq!(subj("brightwater"), ["Re: Portal access"]);
    assert!(subj("from:mira invoice").is_empty());
    // FTS syntax is plain text.
    assert!(subj("\"unbalanced OR NEAR(").is_empty());
    assert!(subj("").is_empty());
    // Body text and changes to recipients keep the index in step.
    let id = s.search_query(&parse("invoice"), 1).unwrap()[0].meta.id.clone();
    s.put_body(&id, b"x", "Due on the eighteenth of December").unwrap();
    assert_eq!(subj("eighteenth"), ["Invoice #1042 is ready"]);
    assert_eq!(subj("from:billing eighteenth"), ["Invoice #1042 is ready"]);
}

fn draft(id: &str) -> Draft {
    Draft {
        id: id.into(),
        account: AccountId::new("a1"),
        kind: DraftKind::Reply,
        from: Address::new(Some("Fernhill Support"), "support@fernhill.example"),
        to: "Mira Santos <mira@lakeside.example>".into(),
        cc: String::new(),
        bcc: String::new(),
        subject: "Re: Can't export report to PDF".into(),
        body: "Restarted the export job.".into(),
        in_reply_to: Some("m1@lakeside.example".into()),
        references: vec!["m1@lakeside.example".into()],
        source: Some(MessageId::new("a1/INBOX/7/1")),
        state: DraftState::Draft,
        send_at: None,
        error: None,
        updated_at: 10,
    }
}

#[test]
fn drafts_round_trip_and_survive_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let key = StoreKey::from_bytes([4; 32]);
    {
        let s = Store::open(dir.path(), key.clone()).unwrap();
        s.upsert_account(&account("a1", "support@fernhill.example")).unwrap();
        s.save_draft(&draft("d1")).unwrap();
        let mut d = draft("d1");
        d.body = "Restarted it and bumped it to the front.".into();
        d.updated_at = 11;
        s.save_draft(&d).unwrap();
    }
    let s = Store::open(dir.path(), key).unwrap();
    let all = s.drafts().unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].body, "Restarted it and bumped it to the front.");
    assert_eq!(all[0], Draft { body: all[0].body.clone(), updated_at: 11, ..draft("d1") });
    s.delete_draft("d1").unwrap();
    assert!(s.draft("d1").unwrap().is_none());
}

#[test]
fn outbox_undo_window_and_claim() {
    let mut s = Store::open_in_memory().unwrap();
    s.upsert_account(&account("a1", "support@fernhill.example")).unwrap();
    s.save_draft(&draft("d1")).unwrap();
    s.save_draft(&draft("d2")).unwrap();
    s.queue_draft("d1", 110).unwrap();
    s.queue_draft("d2", 120).unwrap();
    assert_eq!(s.next_due().unwrap(), Some(110));
    // Inside the undo window nothing is claimed.
    assert!(s.claim_due(105).unwrap().is_empty());
    // Undo d2 before it is due.
    assert!(s.unqueue_draft("d2").unwrap());
    assert_eq!(s.draft("d2").unwrap().unwrap().state, DraftState::Draft);
    let claimed = s.claim_due(130).unwrap();
    assert_eq!(claimed.len(), 1);
    assert_eq!(claimed[0].id, "d1");
    assert_eq!(claimed[0].state, DraftState::Sending);
    // Too late to undo once claimed, and it isn't claimed twice.
    assert!(!s.unqueue_draft("d1").unwrap());
    assert!(s.claim_due(200).unwrap().is_empty());
    s.fail_draft("d1", "535 authentication failed").unwrap();
    let d1 = s.draft("d1").unwrap().unwrap();
    assert_eq!((d1.state, d1.error.as_deref()), (DraftState::Failed, Some("535 authentication failed")));
    // A send cut short by a quit is never retried by itself.
    s.queue_draft("d2", 1).unwrap();
    s.claim_due(2).unwrap();
    assert_eq!(s.fail_interrupted().unwrap(), 1);
    assert_eq!(s.draft("d2").unwrap().unwrap().state, DraftState::Failed);
    assert_eq!(s.next_due().unwrap(), None);
}

fn first(s: &Store) -> MessageMeta {
    s.list(&ListFilter::AllInboxes, 50).unwrap().into_iter().find(|i| i.meta.uid == 1).unwrap().meta
}

#[test]
fn actions_apply_at_once_and_wait_in_the_log() {
    let mut s = seeded();
    let m = first(&s);
    let op = s.apply_action(&m.id, &MailAction::Seen { on: true }, 100).unwrap();
    assert!(s.message(&m.id).unwrap().flags.seen);
    assert_eq!(s.unread_inbox_count().unwrap(), 2);
    let o = s.op(op).unwrap().unwrap();
    assert_eq!((o.state, o.remote_name.as_str(), o.uid), (OpState::Pending, "INBOX", 1));
    assert_eq!(o.header_id.as_deref(), Some("m1@lakeside.example"));
    // Archiving hides it from the list until the server catches up.
    s.apply_action(&m.id, &MailAction::MoveToRole { role: MailboxRole::Archive }, 101).unwrap();
    assert_eq!(s.list(&ListFilter::AllInboxes, 50).unwrap().len(), 2);
    assert_eq!(s.open_ops().unwrap().len(), 2);
}

#[test]
fn flag_changes_coalesce_and_keep_the_original_before() {
    let mut s = seeded();
    let m = first(&s);
    s.apply_action(&m.id, &MailAction::Flagged { on: true }, 1).unwrap();
    let op = s.apply_action(&m.id, &MailAction::Flagged { on: false }, 2).unwrap();
    let open = s.open_ops().unwrap();
    assert_eq!(open.len(), 1, "the first star was never sent");
    assert_eq!(open[0].id, op);
    assert!(!open[0].flags_before.flagged);
}

#[test]
fn claim_finish_retry_and_fail_with_rollback() {
    let mut s = seeded();
    let m = first(&s);
    let seen = s.apply_action(&m.id, &MailAction::Seen { on: true }, 1).unwrap();
    let arch = s.apply_action(&m.id, &MailAction::MoveToRole { role: MailboxRole::Archive }, 1).unwrap();
    let claimed = s.claim_ops(10, 10).unwrap();
    assert_eq!(claimed.iter().map(|o| o.id).collect::<Vec<_>>(), [seen, arch]);
    assert!(s.claim_ops(10, 10).unwrap().is_empty(), "not claimed twice");
    s.finish_op(seen, None).unwrap();
    // Offline: retried later.
    s.retry_op(arch, "timed out", 40).unwrap();
    assert!(s.claim_ops(20, 10).unwrap().is_empty());
    assert_eq!(s.next_op_due().unwrap(), Some(40));
    assert_eq!(s.claim_ops(40, 10).unwrap().len(), 1);
    // The server refuses (no Archive folder, say): the message comes back.
    s.fail_op(arch, "no archive folder").unwrap();
    assert_eq!(s.list(&ListFilter::AllInboxes, 50).unwrap().len(), 3);
    assert!(s.message(&m.id).unwrap().flags.seen, "the read flag that did land stays");
}

#[test]
fn failed_flag_change_rolls_back() {
    let mut s = seeded();
    let m = first(&s);
    let op = s.apply_action(&m.id, &MailAction::Flagged { on: true }, 1).unwrap();
    s.claim_ops(1, 10).unwrap();
    s.fail_op(op, "read-only mailbox").unwrap();
    assert!(!s.message(&m.id).unwrap().flags.flagged);
}

#[test]
fn undo_cancels_or_inverts() {
    let mut s = seeded();
    let m = first(&s);
    // Not sent yet: cancelled and rolled back, nothing queued.
    let op = s.apply_action(&m.id, &MailAction::MoveToRole { role: MailboxRole::Trash }, 1).unwrap();
    assert_eq!(s.undo_op(op, 2).unwrap(), None);
    assert_eq!(s.list(&ListFilter::AllInboxes, 50).unwrap().len(), 3);
    assert!(s.open_ops().unwrap().is_empty());
    // A star that reached the server gets an unstar.
    let op = s.apply_action(&m.id, &MailAction::Flagged { on: true }, 3).unwrap();
    s.claim_ops(3, 10).unwrap();
    s.finish_op(op, None).unwrap();
    let inv = s.undo_op(op, 4).unwrap().unwrap();
    assert_eq!(s.op(inv).unwrap().unwrap().action, MailAction::Flagged { on: false });
    assert!(!s.message(&m.id).unwrap().flags.flagged);
    // An archive that reached the server gets a restore from where it landed.
    let op = s.apply_action(&m.id, &MailAction::MoveToRole { role: MailboxRole::Archive }, 5).unwrap();
    s.claim_ops(5, 10).unwrap();
    s.finish_op(op, Some("Archive")).unwrap();
    let restore = s.undo_op(op, 6).unwrap().unwrap();
    let r = s.op(restore).unwrap().unwrap();
    assert_eq!(r.action, MailAction::Restore { to: inbox("a1").id });
    assert_eq!(r.remote_name, "Archive");
    assert_eq!(s.list(&ListFilter::AllInboxes, 50).unwrap().len(), 3);
}

#[test]
fn sync_does_not_overwrite_a_pending_local_change() {
    let mut s = seeded();
    let m = first(&s);
    s.apply_action(&m.id, &MailAction::Flagged { on: true }, 1).unwrap();
    // The server still says unflagged (the op hasn't run) and, meanwhile, read elsewhere.
    let mut from_server = vec![MessageMeta { flags: Flags { seen: true, ..Flags::default() }, ..m.clone() }];
    s.upsert_messages(&mut from_server).unwrap();
    let now = s.message(&m.id).unwrap().flags;
    assert!(now.flagged, "local star kept while pending");
    assert!(now.seen, "the server's other flag change applied");
    // Once the op is done, the server is the truth again.
    let op = s.open_ops().unwrap()[0].id;
    s.claim_ops(2, 1).unwrap();
    s.finish_op(op, None).unwrap();
    let mut again = vec![MessageMeta { flags: Flags::default(), ..m }];
    s.upsert_messages(&mut again).unwrap();
    assert!(!s.message(&again[0].id).unwrap().flags.flagged);
}

#[test]
fn crash_recovery_and_pruning() {
    let mut s = seeded();
    let m = first(&s);
    let op = s.apply_action(&m.id, &MailAction::Seen { on: true }, 1).unwrap();
    s.claim_ops(1, 1).unwrap();
    assert_eq!(s.requeue_running_ops().unwrap(), 1);
    assert_eq!(s.claim_ops(1, 1).unwrap()[0].attempts, 2);
    s.finish_op(op, None).unwrap();
    assert_eq!(s.prune_ops(100).unwrap(), 1);
}

#[test]
fn coverage_flag_deltas_and_removals() {
    let mut s = seeded();
    let mb = inbox("a1").id;
    s.set_server_total(&mb, 10).unwrap();
    assert_eq!(s.coverage(&mb).unwrap(), Coverage { stored: 3, server: Some(10), complete: false });
    assert_eq!(s.lowest_uid(&mb).unwrap(), Some(1));
    s.set_backfill_done(&mb, true).unwrap();
    assert!(s.coverage_by_role(MailboxRole::Inbox).unwrap().complete);
    // Flag changes by UID; a pending local star survives the server's stale view.
    let m = first(&s);
    s.apply_action(&m.id, &MailAction::Flagged { on: true }, 1).unwrap();
    let n = s
        .update_flags(
            &mb,
            &[(1, Flags { seen: true, ..Flags::default() }), (2, Flags { flagged: true, ..Flags::default() }), (99, Flags::default())],
        )
        .unwrap();
    assert_eq!(n, 2);
    let f1 = s.message(&m.id).unwrap().flags;
    assert!(f1.seen && f1.flagged);
    // Expunged by UID; deleted by id.
    assert_eq!(s.remove_uids(&mb, &[2, 50]).unwrap(), 1);
    assert_eq!(s.delete_message(&m.id).unwrap(), 1);
    assert_eq!(s.uids(&mb).unwrap(), vec![3]);
    // Tokens for providers with delta links.
    s.set_sync_token(&mb, Some("delta-1")).unwrap();
    assert_eq!(s.sync_token(&mb).unwrap().as_deref(), Some("delta-1"));
}

#[test]
fn snooze_hides_and_wakes_unread() {
    let mut s = seeded();
    let m = first(&s);
    s.set_flags(&m.id, Flags { seen: true, ..Flags::default() }).unwrap();
    assert_eq!(s.unread_inbox_count().unwrap(), 2);
    s.snooze(&m.id, 500, 100).unwrap();
    assert_eq!(s.snoozed_until(&m.id).unwrap(), Some(500));
    assert_eq!(s.list(&ListFilter::AllInboxes, 50).unwrap().len(), 2);
    assert_eq!(s.list(&ListFilter::AccountInbox(AccountId::new("a1")), 50).unwrap().len(), 2);
    let snoozed = s.list(&ListFilter::Snoozed, 50).unwrap();
    assert_eq!(snoozed.len(), 1);
    assert_eq!(snoozed[0].meta.id, m.id);
    // Re-snoozing moves the time.
    s.snooze(&m.id, 600, 110).unwrap();
    assert_eq!(s.next_wake().unwrap(), Some(600));
    assert_eq!(s.snoozes().unwrap(), vec![("m1@lakeside.example".to_owned(), AccountId::new("a1"), 600)]);
    assert!(s.wake_due(599).unwrap().is_empty());
    assert_eq!(s.wake_due(600).unwrap(), vec![m.id.clone()]);
    assert_eq!(s.list(&ListFilter::AllInboxes, 50).unwrap().len(), 3);
    assert!(s.message(&m.id).unwrap().unread(), "back as unread");
    assert_eq!(s.next_wake().unwrap(), None);
    // Unsnooze by hand.
    s.snooze(&m.id, 900, 700).unwrap();
    assert!(s.unsnooze(&m.id).unwrap());
    assert_eq!(s.list(&ListFilter::Snoozed, 50).unwrap().len(), 0);
}

#[test]
fn kv_rules_and_vault_side_snoozes() {
    let s = seeded();
    assert_eq!(s.schema_version().unwrap(), MIGRATIONS.len());
    assert_eq!(s.kv("vault.local").unwrap(), None);
    s.set_kv("vault.local", "{}").unwrap();
    s.set_kv("vault.local", "{\"v\":1}").unwrap();
    s.set_kv("pref.crash_reports", "false").unwrap();
    assert_eq!(s.kv("vault.local").unwrap().as_deref(), Some("{\"v\":1}"));
    assert_eq!(s.kv_prefix("pref.").unwrap(), vec![("pref.crash_reports".to_owned(), "false".to_owned())]);
    s.set_kv_json("limits", &serde_json::json!({"mailboxes": 3})).unwrap();
    assert_eq!(s.kv_json::<serde_json::Value>("limits").unwrap().unwrap()["mailboxes"], 3);
    s.delete_kv("limits").unwrap();
    assert!(s.kv("limits").unwrap().is_none());

    s.put_rule("r2", "{\"name\":\"b\"}", 1, 10).unwrap();
    s.put_rule("r1", "{\"name\":\"a\"}", 0, 10).unwrap();
    s.put_rule("r2", "{\"name\":\"b2\"}", 1, 11).unwrap();
    assert_eq!(s.rules().unwrap(), vec![("r1".into(), "{\"name\":\"a\"}".into()), ("r2".into(), "{\"name\":\"b2\"}".into())]);
    assert!(s.delete_rule("r1").unwrap());
    assert!(!s.delete_rule("r1").unwrap());

    // A snooze set by key from another Mac hides the message like a local one.
    let a1 = AccountId::new("a1");
    s.put_snooze("m3@harbor.example", &a1, 900, 1).unwrap();
    assert_eq!(s.snoozes().unwrap(), vec![("m3@harbor.example".to_owned(), a1.clone(), 900)]);
    assert!(s.list(&ListFilter::AllInboxes, 50).unwrap().iter().all(|i| i.meta.message_id.as_deref() != Some("m3@harbor.example")));
    assert!(s.delete_snooze_key("m3@harbor.example", &a1).unwrap());
    assert!(s.snoozes().unwrap().is_empty());

    s.upsert_identity(&Identity {
        id: 0,
        account: a1.clone(),
        email: "x@fernhill.example".into(),
        name: None,
        signature: None,
        is_default: false,
    })
    .unwrap();
    assert!(s.delete_identity(&a1, "x@fernhill.example").unwrap());
}

#[test]
fn send_later_waits_or_is_handed_over() {
    let mut s = seeded();
    s.save_draft(&draft("later")).unwrap();
    s.schedule_draft("later", 5_000, 100).unwrap();
    assert_eq!(s.scheduled_drafts().unwrap().len(), 1);
    assert_eq!(s.next_due().unwrap(), Some(5_000));
    // Not due yet: the undo-send claim leaves it.
    assert!(s.claim_due(4_999).unwrap().is_empty());
    // Penmail's own outbox sends it when the time comes…
    let due = s.claim_due(5_000).unwrap();
    assert_eq!((due.len(), due[0].send_at), (1, Some(5_000)));
    // …or a provider that holds mail takes it right away, once.
    s.save_draft(&draft("later2")).unwrap();
    s.schedule_draft("later2", 9_000, 100).unwrap();
    let d = s.claim_scheduled("later2").unwrap().unwrap();
    assert_eq!((d.state, d.send_at), (DraftState::Sending, Some(9_000)));
    assert!(s.claim_scheduled("later2").unwrap().is_none());
    // Cancelling a scheduled draft takes it back.
    s.save_draft(&draft("later3")).unwrap();
    s.schedule_draft("later3", 9_000, 100).unwrap();
    assert!(s.unqueue_draft("later3").unwrap());
    assert_eq!(s.draft("later3").unwrap().unwrap().state, DraftState::Draft);
}

#[test]
fn attachments_are_encrypted_on_disk_and_cleaned_up() {
    let tmp = tempfile::tempdir().unwrap();
    let key = StoreKey::generate().unwrap();
    let mut s = Store::open(tmp.path(), key).unwrap();
    let a = Account {
        id: AccountId::new("a1"),
        provider: ProviderKind::Imap,
        email: "alex@northwind.example".into(),
        display_name: None,
        color: 0,
        imap: None,
        aliases: vec![],
    };
    s.upsert_account(&a).unwrap();
    let mb = Mailbox {
        id: MailboxId::for_remote(&a.id, "INBOX"),
        account: a.id.clone(),
        remote_name: "INBOX".into(),
        name: "Inbox".into(),
        role: MailboxRole::Inbox,
        uid_validity: Some(1),
        unread: 0,
        total: 0,
    };
    s.upsert_mailbox(&mb).unwrap();
    let mut m = msg("a1", 1, "Contracts", "m1@northwind.example", &[], 100);
    m.mailbox = mb.id.clone();
    s.upsert_messages(std::slice::from_mut(&mut m)).unwrap();

    let att = Attachment {
        id: "2".into(),
        message: m.id.clone(),
        filename: "Brightwater-MSA-2027-v3.pdf".into(),
        content_type: "application/pdf".into(),
        size: 100,
        content_id: None,
        inline: false,
        part_id: Some("2".into()),
    };
    s.put_attachments(&m.id, &[att]).unwrap();
    let secret_pdf = b"%PDF-1.7 confidential contract body";
    s.put_attachment_bytes(&m.id, "2", secret_pdf).unwrap();

    assert!(s.message(&m.id).unwrap().has_attachments);
    let listed = s.attachments(&m.id).unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].filename, "Brightwater-MSA-2027-v3.pdf");
    assert_eq!(listed[0].size, secret_pdf.len() as u64);
    assert_eq!(s.attachment_bytes(&m.id, "2").unwrap().as_deref(), Some(secret_pdf.as_slice()));

    let att_dir = tmp.path().join("bodies/att");
    let mut files = Vec::new();
    for entry in std::fs::read_dir(&att_dir).unwrap() {
        for sub in std::fs::read_dir(entry.unwrap().path()).unwrap() {
            files.push(sub.unwrap().path());
        }
    }
    assert_eq!(files.len(), 1);
    let on_disk = std::fs::read(&files[0]).unwrap();
    assert!(!on_disk.windows(secret_pdf.len()).any(|w| w == secret_pdf));

    s.set_auth_results(&m.id, Some("mx.northwind.example; spf=pass; dkim=pass; dmarc=pass")).unwrap();
    assert!(s.auth_results(&m.id).unwrap().unwrap().contains("dmarc=pass"));
    assert!(!s.remote_images_allowed("notifications@stripe.com").unwrap());
    s.allow_remote_images_for("stripe.com").unwrap();
    assert!(s.remote_images_allowed("notifications@stripe.com").unwrap());
    s.remove_remote_images_for("stripe.com").unwrap();
    assert!(!s.remote_images_allowed("notifications@stripe.com").unwrap());

    s.delete_message(&m.id).unwrap();
    assert!(!files[0].exists());
}
