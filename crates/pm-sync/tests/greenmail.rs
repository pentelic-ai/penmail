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
            p.idle(async move {
                let _ = rx.await;
            })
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
            in_reply_to: Some("s12@lakeside.example".into()),
            references: vec!["s12@lakeside.example".into()],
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
