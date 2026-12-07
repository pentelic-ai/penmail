//! End-to-end IMAP/SMTP against a local GreenMail server. Ignored by default (needs Docker):
//!
//! ```sh
//! scripts/test-mail-server.sh start          # GreenMail on 127.0.0.1:3143 (IMAP) / 3025 (SMTP)
//! cargo test -p pm-sync --test greenmail -- --ignored --test-threads 1
//! ```
//!
//! `PENMAIL_TEST_IMAP_HOST` / `_PORT` / `PENMAIL_TEST_SMTP_PORT` override the defaults.
#![allow(clippy::unwrap_used)]

use std::time::Duration;

use pm_core::{Account, AccountId, Address, Endpoint, ImapSettings, MailboxRole, ProviderKind, Security};
use pm_store::{ListFilter, Store};
use pm_sync::imap::ImapProvider;
use pm_sync::{Change, Outgoing, Provider};

fn env(k: &str, d: &str) -> String {
    std::env::var(k).unwrap_or_else(|_| d.to_owned())
}

/// A fresh user per test run, so reruns against the same server start empty.
fn settings(user: &str) -> ImapSettings {
    let host = env("PENMAIL_TEST_IMAP_HOST", "127.0.0.1");
    ImapSettings {
        imap: Endpoint::new(host.clone(), env("PENMAIL_TEST_IMAP_PORT", "3143").parse().unwrap(), Security::Plain),
        smtp: Endpoint::new(host, env("PENMAIL_TEST_SMTP_PORT", "3025").parse().unwrap(), Security::Plain),
        username: user.to_owned(),
    }
}

/// Creates a fresh user through GreenMail's REST API (`PENMAIL_TEST_API_PORT`, default 8080),
/// so reruns against the same server start empty.
async fn unique_user(password: &str) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let user = format!("t{}@fernhill.example", pm_crypto::random_token(6).unwrap().to_ascii_lowercase().replace(['-', '_'], "x"));
    let host = env("PENMAIL_TEST_IMAP_HOST", "127.0.0.1");
    let port: u16 = env("PENMAIL_TEST_API_PORT", "8080").parse().unwrap();
    let body = format!(r#"{{"email":"{user}","login":"{user}","password":"{password}"}}"#);
    let req = format!(
        "POST /api/user HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let mut s = tokio::net::TcpStream::connect((host.as_str(), port)).await.unwrap();
    s.write_all(req.as_bytes()).await.unwrap();
    let mut resp = String::new();
    s.read_to_string(&mut resp).await.unwrap();
    assert!(resp.starts_with("HTTP/1.1 200"), "GreenMail refused to create {user}: {resp}");
    user
}

fn sample(i: u32, reply_to: Option<&str>) -> Vec<u8> {
    let refs = reply_to.map(|r| format!("In-Reply-To: <{r}>\r\nReferences: <{r}>\r\n")).unwrap_or_default();
    format!(
        "From: Mira Santos <mira@lakeside.example>\r\nTo: support@fernhill.example\r\nSubject: Sample {i}\r\n\
         Date: Fri, 04 Dec 2026 09:{i:02}:00 -0500\r\nMessage-ID: <s{i}@lakeside.example>\r\n{refs}\
         Content-Type: text/plain; charset=utf-8\r\n\r\nBody of sample {i}. Export spins on page {i}.\r\n"
    )
    .into_bytes()
}

#[tokio::test]
#[ignore = "needs a local GreenMail (scripts/test-mail-server.sh start)"]
async fn connect_list_fetch_store_idle_send() {
    let user = unique_user("app-password-1").await;
    let p = ImapProvider::new(AccountId::new("acc"), settings(&user), "app-password-1".into());
    p.verify().await.unwrap();

    for i in 1..=12 {
        p.append("INBOX", &sample(i, if i == 2 { Some("s1@lakeside.example") } else { None }), i % 3 == 0).await.unwrap();
    }

    let account = Account {
        id: AccountId::new("acc"),
        provider: ProviderKind::Imap,
        email: user.clone(),
        display_name: None,
        color: 0,
        imap: Some(settings(&user)),
        aliases: vec![],
        parent: None,
        send_mode: pm_core::SendMode::Unknown,
    };
    let mut store = Store::open_in_memory().unwrap();
    store.upsert_account(&account).unwrap();

    // Fetch only the last 10 headers.
    let report = pm_sync::sync_account(&p, &account, &mut store, 10).await.unwrap();
    assert!(report.mailboxes >= 1);
    assert_eq!(report.new_messages, 10);
    let inbox = store.mailbox_by_role(&account.id, MailboxRole::Inbox).unwrap().unwrap();
    // Samples 3, 6, 9 and 12 were appended as seen; 3..=12 are in the window.
    assert_eq!((inbox.total, inbox.unread), (10, 6));
    let list = store.list(&ListFilter::AllInboxes, 50).unwrap();
    assert_eq!(list[0].meta.subject, "Sample 12");
    assert_eq!(list.last().unwrap().meta.subject, "Sample 3");
    assert!(list[0].meta.snippet.starts_with("Body of sample 12."));

    // Body fetch + search index.
    let raw = p.fetch_raw(&list[0].meta).await.unwrap();
    let body = pm_sync::parse::body(&raw);
    store.put_body(&list[0].meta.id, &raw, &body.text).unwrap();
    assert_eq!(store.search("page 12", 5).unwrap().len(), 1);

    // IDLE: a new message arrives while we wait.
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    let waiter = {
        let p = ImapProvider::new(AccountId::new("acc"), settings(&user), "app-password-1".into());
        tokio::spawn(async move {
            p.idle(
                async move {
                    let _ = rx.await;
                },
                None,
            )
            .await
        })
    };
    tokio::time::sleep(Duration::from_millis(800)).await;
    p.append("INBOX", &sample(13, None), false).await.unwrap();
    let change = tokio::time::timeout(Duration::from_secs(20), waiter).await.unwrap().unwrap().unwrap();
    drop(tx);
    assert_eq!(change, Change::MailboxChanged);
    let again = pm_sync::sync_mailbox(&p, &mut store, &inbox, 10).await.unwrap();
    assert_eq!(again.0, 1, "one new message after IDLE");
    assert_eq!(store.list(&ListFilter::AllInboxes, 1).unwrap()[0].meta.subject, "Sample 13");

    // SMTP: send to ourselves and see it land.
    let id = p
        .send(&Outgoing {
            from: Address::new(Some("Fernhill Support"), user.clone()),
            to: vec![Address::new(None, user.clone())],
            cc: vec![],
            bcc: vec![],
            subject: "Re: Sample 12".into(),
            text: "Restarted the export job.".into(),
            html: None,
            attachments: vec![],
            in_reply_to: Some("s12@lakeside.example".into()),
            references: vec!["s12@lakeside.example".into()],
            send_at: None,
            provider_thread: None,
            message_id: None,
        })
        .await
        .unwrap();
    let mut found = false;
    for _ in 0..20 {
        pm_sync::sync_mailbox(&p, &mut store, &inbox, 20).await.unwrap();
        if let Some(sent) =
            store.list(&ListFilter::AllInboxes, 50).unwrap().into_iter().find(|i| i.meta.message_id.as_deref() == Some(id.as_str()))
        {
            let orig = store.list(&ListFilter::AllInboxes, 50).unwrap().into_iter().find(|i| i.meta.subject == "Sample 12").unwrap();
            assert_eq!(sent.meta.thread, orig.meta.thread, "the reply joins the original's thread");
            found = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    assert!(found, "sent message arrived");
}

#[tokio::test]
#[ignore = "needs a local GreenMail (scripts/test-mail-server.sh start)"]
async fn wrong_password_is_a_login_error() {
    let user = unique_user("right").await;
    ImapProvider::new(AccountId::new("a"), settings(&user), "right".into()).verify().await.unwrap();
    let err = ImapProvider::new(AccountId::new("a"), settings(&user), "wrong".into()).verify().await.unwrap_err();
    assert!(matches!(err, pm_sync::Error::Login(_)), "{err:?}");
}

#[tokio::test]
#[ignore = "needs a local GreenMail (scripts/test-mail-server.sh start)"]
async fn send_saves_a_copy_to_sent() {
    let user = unique_user("app-password-1").await;
    let p = ImapProvider::new(AccountId::new("acc"), settings(&user), "app-password-1".into());
    let draft = pm_core::Draft {
        id: "d1".into(),
        account: AccountId::new("acc"),
        kind: pm_core::DraftKind::New,
        from: Address::new(Some("Fernhill Support"), user.clone()),
        to: format!("Fernhill Support <{user}>"),
        cc: String::new(),
        bcc: String::new(),
        subject: "Portal access ready".into(),
        body: "Hi Jordan,\n\nBoth accounts are set up.\n\n-- \nFernhill Support".into(),
        markdown: false,
        attachments: vec![],
        in_reply_to: None,
        references: vec![],
        source: None,
        state: pm_core::DraftState::Queued,
        send_at: None,
        error: None,
        updated_at: 0,
    };
    let id = p.send(&Outgoing::from_draft(&draft).unwrap()).await.unwrap();
    // GreenMail starts with INBOX only: the send created Sent and appended a \Seen copy.
    let boxes = p.list_mailboxes().await.unwrap();
    let sent = boxes.iter().find(|m| m.role == MailboxRole::Sent).expect("a Sent folder");
    let batch = p.fetch_recent(sent, 10).await.unwrap();
    assert_eq!(batch.messages.len(), 1);
    let m = &batch.messages[0];
    assert_eq!(m.message_id.as_deref(), Some(id.as_str()));
    assert_eq!(m.subject, "Portal access ready");
    assert!(m.flags.seen);
    // A second send reuses the folder.
    p.send(&Outgoing::from_draft(&draft).unwrap()).await.unwrap();
    assert_eq!(p.list_mailboxes().await.unwrap().iter().filter(|m| m.role == MailboxRole::Sent).count(), 1);
    assert_eq!(p.fetch_recent(sent, 10).await.unwrap().messages.len(), 2);
}

/// Server flags for a mailbox: (subject, seen, flagged).
async fn server_view(p: &ImapProvider, remote: &str) -> Vec<(String, bool, bool)> {
    let boxes = p.list_mailboxes().await.unwrap();
    let Some(mb) = boxes.iter().find(|m| m.remote_name == remote) else { return Vec::new() };
    let mut v: Vec<_> =
        p.fetch_recent(mb, 50).await.unwrap().messages.into_iter().map(|m| (m.subject, m.flags.seen, m.flags.flagged)).collect();
    v.sort();
    v
}

#[tokio::test]
#[ignore = "needs a local GreenMail (scripts/test-mail-server.sh start)"]
async fn actions_replay_from_the_op_log() {
    use pm_core::MailAction as A;
    let user = unique_user("app-password-1").await;
    let p = ImapProvider::new(AccountId::new("acc"), settings(&user), "app-password-1".into());
    for i in 1..=4 {
        p.append("INBOX", &sample(i, None), false).await.unwrap();
    }
    // GreenMail has no Trash: the first delete creates it, as with Archive. The conflict below
    // needs it first, so it is created by another client.
    let mut s = p.session().await.unwrap();
    s.create("Trash").await.unwrap();
    let _ = s.logout().await;
    let account = Account {
        id: AccountId::new("acc"),
        provider: ProviderKind::Imap,
        email: user.clone(),
        display_name: None,
        color: 0,
        imap: Some(settings(&user)),
        aliases: vec![],
        parent: None,
        send_mode: pm_core::SendMode::Unknown,
    };
    let mut store = Store::open_in_memory().unwrap();
    store.upsert_account(&account).unwrap();
    pm_sync::sync_account(&p, &account, &mut store, 50).await.unwrap();
    let by_subject =
        |store: &Store, s: &str| store.list(&ListFilter::AllInboxes, 50).unwrap().into_iter().find(|i| i.meta.subject == s).unwrap().meta;

    let one = by_subject(&store, "Sample 1");
    let two = by_subject(&store, "Sample 2");
    let three = by_subject(&store, "Sample 3");
    let four = by_subject(&store, "Sample 4");
    store.apply_action(&one.id, &A::Seen { on: true }, 0).unwrap();
    store.apply_action(&one.id, &A::Flagged { on: true }, 0).unwrap();
    let arch = store.apply_action(&two.id, &A::MoveToRole { role: MailboxRole::Archive }, 0).unwrap();
    store.apply_action(&three.id, &A::MoveToRole { role: MailboxRole::Trash }, 0).unwrap();
    // Conflict: another client moves Sample 4 away before our star is replayed.
    let mut other = p.session().await.unwrap();
    other.select("INBOX").await.unwrap();
    other.uid_mv(four.uid.to_string(), "Trash").await.unwrap();
    let _ = other.logout().await;
    store.apply_action(&four.id, &A::Flagged { on: true }, 0).unwrap();

    let ops = store.claim_ops(0, 50).unwrap();
    let results = p.apply(&ops).await;
    let outcomes = pm_sync::record_results(&store, &ops, results, 0).unwrap();
    assert!(outcomes.iter().all(|o| o.result.is_ok()), "{outcomes:?}");
    // Sample 4 left INBOX before its star was replayed: the op reports Gone and the server wins.
    assert_eq!(outcomes.last().unwrap().result, Ok(pm_sync::Applied::Gone));
    assert!(store.open_ops().unwrap().is_empty());

    assert_eq!(server_view(&p, "INBOX").await, [("Sample 1".to_owned(), true, true)]);
    assert_eq!(server_view(&p, "Archive").await, [("Sample 2".to_owned(), false, false)]);
    let trash: Vec<_> = server_view(&p, "Trash").await.into_iter().map(|t| t.0).collect();
    assert_eq!(trash, ["Sample 3", "Sample 4"]);

    // Undo the archive after it reached the server: restored to INBOX by Message-ID.
    store.undo_op(arch, 1).unwrap().unwrap();
    let ops = store.claim_ops(1, 50).unwrap();
    let results = p.apply(&ops).await;
    pm_sync::record_results(&store, &ops, results, 1).unwrap();
    assert!(server_view(&p, "Archive").await.is_empty());
    assert_eq!(server_view(&p, "INBOX").await.len(), 2);

    // A resync agrees with the local view.
    pm_sync::sync_account(&p, &account, &mut store, 50).await.unwrap();
    let mut inbox: Vec<_> = store.list(&ListFilter::AllInboxes, 50).unwrap().into_iter().map(|i| i.meta.subject).collect();
    inbox.sort();
    assert_eq!(inbox, ["Sample 1", "Sample 2"]);

    // Expunge from Trash.
    pm_sync::sync_account(&p, &account, &mut store, 50).await.unwrap();
    let trash_box = store.mailbox_by_role(&account.id, MailboxRole::Trash).unwrap().unwrap();
    pm_sync::sync_mailbox(&p, &mut store, &trash_box, 50).await.unwrap();
    let t3 =
        store.list(&ListFilter::Mailbox(trash_box.id.clone()), 50).unwrap().into_iter().find(|i| i.meta.subject == "Sample 3").unwrap();
    store.apply_action(&t3.meta.id, &A::Expunge, 2).unwrap();
    let ops = store.claim_ops(2, 50).unwrap();
    let results = p.apply(&ops).await;
    pm_sync::record_results(&store, &ops, results, 2).unwrap();
    let trash: Vec<_> = server_view(&p, "Trash").await.into_iter().map(|t| t.0).collect();
    assert_eq!(trash, ["Sample 4"]);
}

#[tokio::test]
#[ignore = "needs a local GreenMail (scripts/test-mail-server.sh start)"]
async fn moves_fall_back_to_copy_and_expunge_without_move() {
    use pm_core::MailAction as A;
    use pm_sync::imap::Caps;
    let user = unique_user("app-password-1").await;
    let p = ImapProvider::new(AccountId::new("acc"), settings(&user), "app-password-1".into()).without(Caps {
        mv: true,
        uidplus: true,
        ..Caps::default()
    });
    for i in 1..=3 {
        p.append("INBOX", &sample(i, None), false).await.unwrap();
    }
    let account = Account {
        id: AccountId::new("acc"),
        provider: ProviderKind::Imap,
        email: user.clone(),
        display_name: None,
        color: 0,
        imap: Some(settings(&user)),
        aliases: vec![],
        parent: None,
        send_mode: pm_core::SendMode::Unknown,
    };
    let mut store = Store::open_in_memory().unwrap();
    store.upsert_account(&account).unwrap();
    pm_sync::sync_account(&p, &account, &mut store, 50).await.unwrap();
    // Another client's \Deleted message must survive our expunge (no UIDPLUS).
    let mut other = p.session().await.unwrap();
    other.select("INBOX").await.unwrap();
    let st = other.store("3", "+FLAGS.SILENT (\\Deleted)").await.unwrap();
    let _: Vec<_> = futures::TryStreamExt::try_collect(st).await.unwrap();
    let _ = other.logout().await;
    let one = store.list(&ListFilter::AllInboxes, 50).unwrap().into_iter().find(|i| i.meta.subject == "Sample 1").unwrap().meta;
    store.apply_action(&one.id, &A::MoveToRole { role: MailboxRole::Archive }, 0).unwrap();
    let ops = store.claim_ops(0, 50).unwrap();
    let results = p.apply(&ops).await;
    let out = pm_sync::record_results(&store, &ops, results, 0).unwrap();
    assert_eq!(out[0].result, Ok(pm_sync::Applied::Done(Some("Archive".into()))));
    assert_eq!(server_view(&p, "Archive").await.len(), 1);
    let inbox: Vec<_> = server_view(&p, "INBOX").await.into_iter().map(|t| t.0).collect();
    // Copied and flagged \Deleted; the plain EXPUNGE was skipped to spare Sample 3, so Sample 1
    // stays until a later expunge, but hidden from Penmail's list.
    assert!(inbox.contains(&"Sample 3".to_owned()));
    assert!(store.list(&ListFilter::AllInboxes, 50).unwrap().iter().all(|i| i.meta.subject != "Sample 1"));
}

/// A fresh Dovecot user (any name logs in with the shared test password).
fn dovecot(user: &str) -> ImapSettings {
    let host = env("PENMAIL_TEST_IMAP_HOST", "127.0.0.1");
    ImapSettings {
        imap: Endpoint::new(host.clone(), env("PENMAIL_TEST_DOVECOT_PORT", "3144").parse().unwrap(), Security::Plain),
        smtp: Endpoint::new(host, 3025, Security::Plain),
        username: user.to_owned(),
    }
}

async fn run_delta(p: &ImapProvider, store: &mut Store, account: &Account) -> Vec<pm_sync::SyncMode> {
    let boxes = p.list_mailboxes().await.unwrap();
    for m in &boxes {
        store.upsert_mailbox(m).unwrap();
    }
    let inbox: Vec<_> = boxes.into_iter().filter(|m| m.role == MailboxRole::Inbox).collect();
    let reqs: Vec<_> = inbox.iter().map(|m| pm_sync::delta_request(store, m).unwrap()).collect();
    let deltas = p.sync_deltas(&reqs, 5).await.unwrap();
    let modes = deltas.iter().map(|d| d.mode).collect();
    for (m, d) in inbox.iter().zip(deltas) {
        pm_sync::store_delta(store, m, d).unwrap();
    }
    let _ = account;
    modes
}

async fn delta_scenario(p: ImapProvider, settings: ImapSettings, expect: pm_sync::SyncMode) {
    use pm_sync::SyncMode;
    let account = Account {
        id: AccountId::new("acc"),
        provider: ProviderKind::Imap,
        email: settings.username.clone(),
        display_name: None,
        color: 0,
        imap: Some(settings),
        aliases: vec![],
        parent: None,
        send_mode: pm_core::SendMode::Unknown,
    };
    for i in 1..=8 {
        p.append("INBOX", &sample(i, None), false).await.unwrap();
    }
    let mut store = Store::open_in_memory().unwrap();
    store.upsert_account(&account).unwrap();
    // First sync: the newest 5 (window), from scratch.
    assert_eq!(run_delta(&p, &mut store, &account).await, [SyncMode::Full]);
    let inbox = store.mailbox_by_role(&account.id, MailboxRole::Inbox).unwrap().unwrap();
    let cov = store.coverage(&inbox.id).unwrap();
    assert_eq!((cov.stored, cov.server, cov.complete), (5, Some(8), false));
    let subjects = |store: &Store| {
        let mut v: Vec<_> =
            store.list(&ListFilter::AllInboxes, 50).unwrap().into_iter().map(|i| (i.meta.subject, i.meta.flags.seen)).collect();
        v.sort();
        v
    };
    // Another client: a new message, reads Sample 6, expunges Sample 7.
    p.append("INBOX", &sample(9, None), false).await.unwrap();
    let mut other = p.session().await.unwrap();
    other.select("INBOX").await.unwrap();
    let st = other.store("6", "+FLAGS.SILENT (\\Seen)").await.unwrap();
    let _: Vec<_> = futures::TryStreamExt::try_collect(st).await.unwrap();
    let st = other.store("7", "+FLAGS.SILENT (\\Deleted)").await.unwrap();
    let _: Vec<_> = futures::TryStreamExt::try_collect(st).await.unwrap();
    let st = other.expunge().await.unwrap();
    let _: Vec<_> = futures::TryStreamExt::try_collect(st).await.unwrap();
    let _ = other.logout().await;
    // Incremental: only what changed.
    assert_eq!(run_delta(&p, &mut store, &account).await, [expect]);
    let got = subjects(&store);
    let want: Vec<(String, bool)> =
        [(4, false), (5, false), (6, true), (8, false), (9, false)].iter().map(|(i, s)| (format!("Sample {i}"), *s)).collect();
    assert_eq!(got, want);
    // Nothing changed: still incremental, no work.
    assert_eq!(run_delta(&p, &mut store, &account).await, [expect]);
    assert_eq!(subjects(&store), want);
    // Backfill: older messages, 2 at a time, until done.
    let inbox = store.mailbox_by_role(&account.id, MailboxRole::Inbox).unwrap().unwrap();
    loop {
        let req = pm_sync::delta_request(&store, &inbox).unwrap();
        let d = p.backfill(&req, 2).await.unwrap();
        let done = d.backfill_done == Some(true);
        pm_sync::store_delta(&mut store, &inbox, d).unwrap();
        if done {
            break;
        }
    }
    let cov = store.coverage(&inbox.id).unwrap();
    assert_eq!((cov.stored, cov.server, cov.complete), (8, Some(8), true));
    // A delta after backfill still sees the whole stored range.
    assert_eq!(run_delta(&p, &mut store, &account).await, [expect]);
    assert_eq!(store.list(&ListFilter::AllInboxes, 50).unwrap().len(), 8);
}

#[tokio::test]
#[ignore = "needs a local GreenMail (scripts/test-mail-server.sh start)"]
async fn uid_delta_and_backfill_without_condstore() {
    let user = unique_user("app-password-1").await;
    let p = ImapProvider::new(AccountId::new("acc"), settings(&user), "app-password-1".into());
    delta_scenario(p, settings(&user), pm_sync::SyncMode::Uid).await;
}

#[tokio::test]
#[ignore = "needs the local Dovecot (scripts/test-mail-server.sh start)"]
async fn qresync_delta_and_backfill_on_dovecot() {
    let user = format!("q{}@fernhill.example", pm_crypto::random_token(6).unwrap().to_ascii_lowercase().replace(['-', '_'], "x"));
    let p = ImapProvider::new(AccountId::new("acc"), dovecot(&user), "app-password-1".into());
    delta_scenario(p, dovecot(&user), pm_sync::SyncMode::Qresync).await;
}

#[tokio::test]
#[ignore = "needs the local Dovecot (scripts/test-mail-server.sh start)"]
async fn condstore_delta_on_dovecot_without_qresync() {
    let user = format!("c{}@fernhill.example", pm_crypto::random_token(6).unwrap().to_ascii_lowercase().replace(['-', '_'], "x"));
    let p = ImapProvider::new(AccountId::new("acc"), dovecot(&user), "app-password-1".into())
        .without(pm_sync::imap::Caps { qresync: true, ..Default::default() });
    delta_scenario(p, dovecot(&user), pm_sync::SyncMode::Condstore).await;
}

#[tokio::test]
#[ignore = "needs a local GreenMail (scripts/test-mail-server.sh start)"]
async fn imap_prefetch_batch_caches_50_newest_unread_over_64kb_without_marking_seen() {
    let user = unique_user("app-password-1").await;
    let p = ImapProvider::new(AccountId::new("acc"), settings(&user), "app-password-1".into());
    p.verify().await.unwrap();

    // 55 unread HTML messages of ~80 KB each (> 64 KB IMAP header-sync threshold, <= 256 KB prefetch cap)
    // plus 1 oversized ~300 KB message.
    let pad_80k = "x".repeat(80 * 1024);
    for i in 1..=55_u32 {
        let raw = format!(
            "From: Mira Santos <mira@lakeside.example>\r\nTo: {user}\r\nSubject: Prefetch #{i}\r\n\
             Date: Fri, 04 Dec 2026 09:{:02}:{:02} -0500\r\nMessage-ID: <pf-{i}@lakeside.example>\r\n\
             Content-Type: text/html; charset=utf-8\r\n\r\n<p>Offline body #{i}</p><!-- {pad_80k} -->\r\n",
            i / 60,
            i % 60
        );
        p.append("INBOX", raw.as_bytes(), false).await.unwrap();
    }
    let pad_300k = "z".repeat(300 * 1024);
    let big_raw = format!(
        "From: Jordan Lee <jordan@brightwater.example>\r\nTo: {user}\r\nSubject: Huge 300KB\r\n\
         Date: Fri, 04 Dec 2026 10:00:00 -0500\r\nMessage-ID: <pf-big@brightwater.example>\r\n\
         Content-Type: text/plain; charset=utf-8\r\n\r\n{pad_300k}\r\n"
    );
    p.append("INBOX", big_raw.as_bytes(), false).await.unwrap();

    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path(), pm_store::StoreKey::generate().unwrap()).unwrap();
    let account = Account {
        id: AccountId::new("acc"),
        provider: ProviderKind::Imap,
        email: user.clone(),
        display_name: None,
        color: 0,
        imap: Some(settings(&user)),
        aliases: vec![],
        parent: None,
        send_mode: pm_core::SendMode::Unknown,
    };
    store.upsert_account(&account).unwrap();

    let report = pm_sync::sync_account(&p, &account, &mut store, 100).await.unwrap();
    assert_eq!(report.new_messages, 56);

    // None of the 80 KB or 300 KB messages were cached by header sync (> 64 KB).
    let cands = store.prefetch_candidates(&account.id, 50, 256 * 1024).unwrap();
    // Top 50 newest unread include Huge 300KB (#56, filtered out by size) + #55..=#7 (49 candidates).
    assert_eq!(cands.len(), 49);

    let batch = p.fetch_raw_batch(&cands, 256 * 1024, 25 * 1024 * 1024).await;
    assert_eq!(batch.fetched.len(), 49);
    for (id, raw) in &batch.fetched {
        let full = pm_sync::parse::parse_for_reader(id, raw);
        store.put_body(id, raw, &full.body.text).unwrap();
    }
    // Verify BODY.PEEK[] did not mark messages as \Seen on the server.
    let inbox = store.mailbox_by_role(&account.id, MailboxRole::Inbox).unwrap().unwrap();
    let again = pm_sync::sync_mailbox(&p, &mut store, &inbox, 100).await.unwrap();
    assert_eq!(again.0, 0);
    assert_eq!(store.unread_inbox_count().unwrap(), 56);
}
