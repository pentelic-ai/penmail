//! Graph provider against recorded-shape fixtures (`tests/fixtures/graph/*.json`) served by
//! wiremock. A live run needs a real Outlook / Microsoft 365 test account.
#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use pm_core::{AccountId, Address, MailAction, MailboxRole};
use pm_crypto::keychain::{Memory, Scope, Shared};
use wiremock::matchers::{body_partial_json, header, method, path, query_param};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

use super::*;
use crate::{DeltaRequest, Outgoing, Provider};

fn fixture(name: &str, base: &str) -> Value {
    let p = format!("{}/tests/fixtures/graph/{name}", env!("CARGO_MANIFEST_DIR"));
    let s = std::fs::read_to_string(p).unwrap().replace("{BASE}", base);
    serde_json::from_str(&s).unwrap()
}

/// A mock Graph + token endpoint with the fixtures mounted, and a provider pointed at it.
async fn setup() -> (MockServer, GraphProvider, Shared) {
    let server = MockServer::start().await;
    let base = server.uri();
    Mock::given(method("POST"))
        .and(path("/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("token.json", &base)))
        .mount(&server)
        .await;
    let secrets: Shared = Arc::new(Memory::new());
    secrets.set("svc", "support@fernhill.example", b"M.C5_stored-refresh", Scope::Device).unwrap();
    let http = reqwest::Client::new();
    let tokens = Arc::new(oauth::TokenSource::new(
        http.clone(),
        format!("{base}/token"),
        secrets.clone(),
        "svc".into(),
        "support@fernhill.example".into(),
        oauth::scopes(false),
    ));
    let p = GraphProvider::new(AccountId::new("acc"), tokens, http).with_base(base);
    (server, p, secrets)
}

async fn setup_shared() -> (MockServer, GraphProvider, Shared) {
    let server = MockServer::start().await;
    let base = server.uri();
    Mock::given(method("POST"))
        .and(path("/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("shared/token.json", &base)))
        .mount(&server)
        .await;
    let secrets: Shared = Arc::new(Memory::new());
    secrets.set("svc", "alex@northwind.example", b"M.C5_stored-refresh", Scope::Device).unwrap();
    let http = reqwest::Client::new();
    let tokens = Arc::new(oauth::TokenSource::new(
        http.clone(),
        format!("{base}/token"),
        secrets.clone(),
        "svc".into(),
        "alex@northwind.example".into(),
        oauth::scopes(true),
    ));
    let p = GraphProvider::new(AccountId::new("acc"), tokens, http).with_base(base);
    (server, p, secrets)
}

async fn mount_folders(server: &MockServer) {
    let base = server.uri();
    Mock::given(method("GET"))
        .and(path("/me/mailFolders"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("folders.json", &base)))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/me/mailFolders/AQMkAArchive/childFolders"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("archive-children.json", &base)))
        .mount(server)
        .await;
    for (name, id) in [("inbox", "AQMkAInbox"), ("sentitems", "AQMkASent"), ("archive", "AQMkAArchive"), ("deleteditems", "AQMkADeleted")] {
        Mock::given(method("GET"))
            .and(path(format!("/me/mailFolders/{name}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": id})))
            .mount(server)
            .await;
    }
    for name in ["drafts", "junkemail"] {
        Mock::given(method("GET"))
            .and(path(format!("/me/mailFolders/{name}")))
            .respond_with(ResponseTemplate::new(404).set_body_json(fixture("error-404.json", "")))
            .mount(server)
            .await;
    }
    Mock::given(method("GET"))
        .and(path("/me/mailFolders/AQMkAInbox"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"id": "AQMkAInbox", "displayName": "Inbox", "totalItemCount": 3, "unreadItemCount": 2})),
        )
        .mount(server)
        .await;
}

#[tokio::test]
async fn folders_map_to_roles_with_children() {
    let (server, p, _) = setup().await;
    mount_folders(&server).await;
    let boxes = p.list_mailboxes().await.unwrap();
    let role = |name: &str| boxes.iter().find(|m| m.name == name).map(|m| m.role);
    assert_eq!(role("Inbox"), Some(MailboxRole::Inbox));
    assert_eq!(role("Sent Items"), Some(MailboxRole::Sent));
    assert_eq!(role("Archive"), Some(MailboxRole::Archive));
    assert_eq!(role("Deleted Items"), Some(MailboxRole::Trash));
    assert_eq!(role("Archive/2026"), Some(MailboxRole::Other));
    let inbox = boxes.iter().find(|m| m.role == MailboxRole::Inbox).unwrap();
    assert_eq!(inbox.remote_name, "AQMkAInbox");
    assert_eq!(inbox.id.as_str(), "acc/AQMkAInbox");
}

#[tokio::test]
async fn delta_pages_then_incremental_with_removals() {
    let (server, p, secrets) = setup().await;
    mount_folders(&server).await;
    let base = server.uri();
    Mock::given(method("GET"))
        .and(path("/me/mailFolders/AQMkAInbox/messages/delta"))
        .and(query_param("$skiptoken", "page2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("delta-page2.json", &base)))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/me/mailFolders/AQMkAInbox/messages/delta"))
        .and(query_param("$deltatoken", "dt-1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("delta-next.json", &base)))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/me/mailFolders/AQMkAInbox/messages/delta"))
        .and(header("authorization", "Bearer eyJ0eXAi.fixture-access.sig"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("delta-page1.json", &base)))
        .mount(&server)
        .await;

    let account = pm_core::Account {
        id: AccountId::new("acc"),
        provider: pm_core::ProviderKind::Graph,
        email: "support@fernhill.example".into(),
        display_name: None,
        color: 0,
        imap: None,
        aliases: vec![],
        parent: None,
        send_mode: pm_core::SendMode::Unknown,
    };
    let mut store = pm_store::Store::open_in_memory().unwrap();
    store.upsert_account(&account).unwrap();
    let inbox = p.list_mailboxes().await.unwrap().into_iter().find(|m| m.role == MailboxRole::Inbox).unwrap();
    store.upsert_mailbox(&inbox).unwrap();

    // First pass: the window, over two pages.
    let req = crate::delta_request(&store, &inbox).unwrap();
    let d = p.sync_deltas(&[req], 200).await.unwrap().remove(0);
    assert_eq!(d.mode, SyncMode::Full);
    assert_eq!(d.messages.len(), 3);
    assert!(d.token.as_deref().unwrap().ends_with("$deltatoken=dt-1"));
    let first = &d.messages[0];
    assert_eq!(first.id.as_str(), "acc/graph/AAMkAGm1");
    assert_eq!(first.remote_id.as_deref(), Some("AAMkAGm1"));
    assert_eq!(first.message_id.as_deref(), Some("q3-3@lakeside.example"));
    assert_eq!(first.from, Some(Address::new(Some("Mira Santos"), "mira@lakeside.example")));
    assert!(first.has_attachments && !first.flags.seen);
    assert_eq!(first.date, 1_796_395_260);
    assert!(d.messages[1].flags.flagged && d.messages[1].flags.seen);
    assert_eq!(d.messages[1].cc[0].email, "casey@brightwater.example");
    crate::store_delta(&mut store, &inbox, d).unwrap();
    let list = store.list(&pm_store::ListFilter::AllInboxes, 50).unwrap();
    assert_eq!(list.len(), 3);
    // Conversation ids thread the reply with its original.
    let reply = list.iter().find(|i| i.meta.subject.starts_with("Re:")).unwrap();
    assert_eq!(reply.thread_count, 2);
    assert_eq!(store.sync_token(&inbox.id).unwrap().as_deref().map(|t| t.ends_with("dt-1")), Some(true));
    // The refresh token was rotated into the Keychain.
    assert_eq!(secrets.get("svc", "support@fernhill.example", Scope::Device).unwrap().unwrap().as_slice(), b"M.C5_fixture-refresh");

    // Incremental: one removed, one changed.
    let req = crate::delta_request(&store, &inbox).unwrap();
    let d = p.sync_deltas(&[req], 200).await.unwrap().remove(0);
    assert_eq!(d.mode, SyncMode::Token);
    assert_eq!(d.removed_ids, [message_id(&AccountId::new("acc"), "AAMkAGm2")]);
    crate::store_delta(&mut store, &inbox, d).unwrap();
    let list = store.list(&pm_store::ListFilter::AllInboxes, 50).unwrap();
    assert_eq!(list.len(), 2);
    let m1 = list.iter().find(|i| i.meta.remote_id.as_deref() == Some("AAMkAGm1")).unwrap();
    assert!(m1.meta.flags.seen && m1.meta.flags.flagged);
    assert!(store.sync_token(&inbox.id).unwrap().unwrap().ends_with("dt-2"));
}

#[tokio::test]
async fn expired_delta_token_starts_over() {
    let (server, p, _) = setup().await;
    mount_folders(&server).await;
    let base = server.uri();
    Mock::given(method("GET"))
        .and(path("/me/mailFolders/AQMkAInbox/messages/delta"))
        .and(query_param("$deltatoken", "stale"))
        .respond_with(ResponseTemplate::new(410).set_body_json(fixture("error-410.json", &base)))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/me/mailFolders/AQMkAInbox/messages/delta"))
        .and(query_param("$skiptoken", "page2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("delta-page2.json", &base)))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/me/mailFolders/AQMkAInbox/messages/delta"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("delta-page1.json", &base)))
        .mount(&server)
        .await;
    let inbox = p.list_mailboxes().await.unwrap().into_iter().find(|m| m.role == MailboxRole::Inbox).unwrap();
    let req = DeltaRequest {
        mailbox: inbox,
        state: Default::default(),
        lowest_uid: None,
        token: Some(format!("{base}/me/mailFolders/AQMkAInbox/messages/delta?$deltatoken=stale")),
        oldest_date: None,
        oldest_remote_id: None,
    };
    let d = p.sync_deltas(&[req], 200).await.unwrap().remove(0);
    assert_eq!(d.mode, SyncMode::Full);
    assert_eq!(d.messages.len(), 3);
}

/// Answers 401 once, then 200: the provider refreshes the token and retries.
struct OnceUnauthorized(std::sync::atomic::AtomicBool);

impl Respond for OnceUnauthorized {
    fn respond(&self, _: &Request) -> ResponseTemplate {
        if self.0.swap(true, std::sync::atomic::Ordering::SeqCst) {
            ResponseTemplate::new(202)
        } else {
            ResponseTemplate::new(401).set_body_json(json!({"error": {"code": "InvalidAuthenticationToken"}}))
        }
    }
}

#[tokio::test]
async fn send_mail_body_and_token_retry() {
    let (server, p, _) = setup().await;
    Mock::given(method("POST"))
        .and(path("/me/sendMail"))
        .and(body_partial_json(json!({
            "saveToSentItems": true,
            "message": {
                "subject": "Re: Can't export report to PDF",
                "body": {"contentType": "Text"},
                "toRecipients": [{"emailAddress": {"address": "mira@lakeside.example", "name": "Mira Santos"}}],
                "bccRecipients": [{"emailAddress": {"address": "audit@fernhill.example"}}]
            }
        })))
        .respond_with(OnceUnauthorized(Default::default()))
        .expect(2)
        .mount(&server)
        .await;
    let out = Outgoing {
        from: Address::new(Some("Fernhill Support"), "support@fernhill.example"),
        to: vec![Address::new(Some("Mira Santos"), "mira@lakeside.example")],
        cc: vec![],
        bcc: vec![Address::new(None, "audit@fernhill.example")],
        subject: "Re: Can't export report to PDF".into(),
        text: "Restarted the export job.".into(),
        html: None,
        attachments: vec![],
        in_reply_to: Some("q3-3@lakeside.example".into()),
        references: vec!["q3-3@lakeside.example".into()],
        send_at: None,
        provider_thread: None,
        message_id: None,
    };
    p.send(&out).await.unwrap();
}

fn op(action: MailAction, remote: &str) -> pm_store::Op {
    pm_store::Op {
        id: 1,
        message: message_id(&AccountId::new("acc"), remote),
        account: AccountId::new("acc"),
        action,
        mailbox: MailboxId::new("acc/AQMkAInbox"),
        remote_name: "AQMkAInbox".into(),
        uid: 0,
        remote_id: Some(remote.into()),
        header_id: None,
        flags_before: Flags::default(),
        state: pm_store::OpState::Running,
        attempts: 1,
        dest: None,
        error: None,
        created_at: 0,
    }
}

#[tokio::test]
async fn actions_patch_move_and_delete() {
    let (server, p, _) = setup().await;
    Mock::given(method("PATCH"))
        .and(path("/me/messages/AAMkAGm1"))
        .and(body_partial_json(json!({"isRead": true})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("PATCH"))
        .and(path("/me/messages/AAMkAGm1"))
        .and(body_partial_json(json!({"flag": {"flagStatus": "flagged"}})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/me/messages/AAMkAGm1/move"))
        .and(body_partial_json(json!({"destinationId": "archive"})))
        .respond_with(ResponseTemplate::new(201).set_body_json(fixture("move-response.json", "")))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .and(path("/me/messages/AAMkAGm9"))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("PATCH"))
        .and(path("/me/messages/AAMkGone"))
        .respond_with(ResponseTemplate::new(404).set_body_json(fixture("error-404.json", "")))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/me/messages/AAMkAGm1/move"))
        .and(body_partial_json(json!({"destinationId": "junkemail"})))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({"error": {"code": "ErrorInvalidIdMalformed", "message": "bad id"}})))
        .mount(&server)
        .await;

    let ops = [
        op(MailAction::Seen { on: true }, "AAMkAGm1"),
        op(MailAction::Flagged { on: true }, "AAMkAGm1"),
        op(MailAction::MoveToRole { role: MailboxRole::Archive }, "AAMkAGm1"),
        op(MailAction::Expunge, "AAMkAGm9"),
        op(MailAction::Seen { on: false }, "AAMkGone"),
        op(MailAction::MoveToRole { role: MailboxRole::Junk }, "AAMkAGm1"),
    ];
    let r = p.apply(&ops).await;
    assert_eq!(r[0].as_ref().unwrap(), &Applied::Done(None));
    assert_eq!(r[1].as_ref().unwrap(), &Applied::Done(None));
    assert_eq!(r[2].as_ref().unwrap(), &Applied::Done(Some("AQMkAArchive".into())));
    assert_eq!(r[3].as_ref().unwrap(), &Applied::Done(None));
    assert_eq!(r[4].as_ref().unwrap(), &Applied::Gone, "moved or deleted elsewhere: the server wins");
    let e = r[5].as_ref().unwrap_err();
    assert!(!e.is_transient(), "a refusal isn't retried: {e}");
}

#[tokio::test]
async fn backfill_pages_below_the_oldest_date() {
    let (server, p, _) = setup().await;
    let base = server.uri();
    Mock::given(method("GET"))
        .and(path("/me/mailFolders/AQMkAInbox/messages"))
        .and(query_param("$filter", "receivedDateTime lt 2026-11-01T00:00:00Z"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(
                fixture("delta-page2.json", &base)
                    .as_object()
                    .map(|o| {
                        let mut o = o.clone();
                        o.remove("@odata.deltaLink");
                        Value::Object(o)
                    })
                    .unwrap(),
            ),
        )
        .mount(&server)
        .await;
    let inbox = Mailbox {
        id: MailboxId::new("acc/AQMkAInbox"),
        account: AccountId::new("acc"),
        remote_name: "AQMkAInbox".into(),
        name: "Inbox".into(),
        role: MailboxRole::Inbox,
        uid_validity: None,
        unread: 0,
        total: 0,
    };
    let req = DeltaRequest {
        mailbox: inbox,
        state: Default::default(),
        lowest_uid: None,
        token: None,
        oldest_date: Some(1_793_491_200),
        oldest_remote_id: None,
    };
    let d = p.backfill(&req, 50).await.unwrap();
    assert_eq!(d.messages.len(), 1);
    assert_eq!(d.backfill_done, Some(true));
    assert!(d.token.is_none());
}

fn penmail_rules() -> Vec<pm_rules::Rule> {
    use pm_rules::{Action, Condition, Rule};
    vec![
        Rule {
            id: "receipts".into(),
            name: "Receipts to Archive".into(),
            enabled: true,
            mailbox: "graph:alex.rivera@outlook.example".into(),
            conditions: vec![Condition::From("@receipts.example".into())],
            actions: vec![Action::Move("Archive/2026".into())],
        },
        Rule {
            id: "nowhere".into(),
            name: "Into a folder that doesn't exist".into(),
            enabled: true,
            mailbox: "graph:alex.rivera@outlook.example".into(),
            conditions: vec![Condition::SubjectContains("x".into())],
            actions: vec![Action::Move("Missing".into())],
        },
    ]
}

/// Records request bodies so the test can check what was sent.
#[derive(Clone)]
struct Capture(Arc<std::sync::Mutex<Vec<Value>>>, ResponseTemplate);

impl Capture {
    fn new(r: ResponseTemplate) -> Self {
        Self(Default::default(), r)
    }
}

impl Respond for Capture {
    fn respond(&self, req: &Request) -> ResponseTemplate {
        if let Ok(v) = serde_json::from_slice(&req.body) {
            self.0.lock().unwrap().push(v);
        }
        self.1.clone()
    }
}

#[tokio::test]
async fn installs_penmail_rules_beside_the_persons_own() {
    let (server, p, _) = setup().await;
    mount_folders(&server).await;
    let base = server.uri();
    Mock::given(method("GET"))
        .and(path("/me/mailFolders/inbox/messageRules"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("message-rules.json", &base)))
        .mount(&server)
        .await;
    let created = Capture::new(ResponseTemplate::new(201).set_body_json(json!({"id": "new"})));
    Mock::given(method("POST"))
        .and(path("/me/mailFolders/inbox/messageRules"))
        .respond_with(created.clone())
        .expect(1)
        .mount(&server)
        .await;
    // The orphan (deleted on another Mac) goes; the person's own rule is never touched.
    Mock::given(method("DELETE"))
        .and(path("/me/mailFolders/inbox/messageRules/AQAAAJ5dZqB="))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .and(path("/me/mailFolders/inbox/messageRules/AQAAAJ5dZqA="))
        .respond_with(ResponseTemplate::new(204))
        .expect(0)
        .mount(&server)
        .await;
    let skipped = p.install_rules(&penmail_rules()).await.unwrap();
    assert_eq!(skipped, ["nowhere"], "a missing folder is reported, not guessed");
    let bodies = created.0.lock().unwrap().clone();
    assert_eq!(bodies[0]["actions"]["moveToFolder"], "AQMkAArchive2026", "the nested folder resolves to its id");
    assert!(bodies[0]["displayName"].as_str().unwrap().starts_with("Receipts to Archive · penmail:receipts:"));
}

#[tokio::test]
async fn leaves_an_unchanged_rule_alone_and_repairs_an_edited_one() {
    let (server, p, _) = setup().await;
    mount_folders(&server).await;
    let folders = |f: &str| if f == "Archive/2026" { Some("AQMkAArchive2026".to_owned()) } else { None };
    let mine = pm_rules::graph::compile(&penmail_rules()[0], 1, &folders).unwrap();
    let mut installed = mine.clone();
    installed["id"] = json!("AQAAAJ5dZqC=");
    // As Graph returns it: with nulls.
    installed["conditions"]["bodyContains"] = Value::Null;
    let list = Arc::new(std::sync::Mutex::new(json!({"value": [installed.clone()]})));
    struct List(Arc<std::sync::Mutex<Value>>);
    impl Respond for List {
        fn respond(&self, _: &Request) -> ResponseTemplate {
            ResponseTemplate::new(200).set_body_json(self.0.lock().unwrap().clone())
        }
    }
    Mock::given(method("GET")).and(path("/me/mailFolders/inbox/messageRules")).respond_with(List(list.clone())).mount(&server).await;
    let patched = Capture::new(ResponseTemplate::new(200).set_body_json(json!({})));
    Mock::given(method("PATCH"))
        .and(path("/me/mailFolders/inbox/messageRules/AQAAAJ5dZqC="))
        .respond_with(patched.clone())
        .mount(&server)
        .await;

    // In sync: nothing is written.
    p.install_rules(&penmail_rules()[..1]).await.unwrap();
    assert!(patched.0.lock().unwrap().is_empty());
    // Someone changed the folder in Outlook: drift, and Repair writes Penmail's version back.
    installed["actions"]["moveToFolder"] = json!("AQMkAInbox");
    *list.lock().unwrap() = json!({"value": [installed]});
    let found = pm_rules::graph::parse(&p.message_rules().await.unwrap());
    assert!(found[0].edited());
    p.install_rules(&penmail_rules()[..1]).await.unwrap();
    assert_eq!(patched.0.lock().unwrap()[0]["actions"]["moveToFolder"], "AQMkAArchive2026");
}

#[test]
fn send_later_sets_the_deferred_send_time() {
    let mut out = Outgoing {
        from: Address::new(None, "support@fernhill.example"),
        to: vec![Address::new(None, "mira@lakeside.example")],
        cc: vec![],
        bcc: vec![],
        subject: "Monday".into(),
        text: "See you then.".into(),
        html: None,
        attachments: vec![],
        in_reply_to: None,
        references: vec![],
        send_at: None,
        provider_thread: None,
        message_id: None,
    };
    assert!(send_body(&out)["message"].get("singleValueExtendedProperties").is_none());
    out.send_at = Some(1_796_461_200);
    assert_eq!(
        send_body(&out)["message"]["singleValueExtendedProperties"],
        json!([{ "id": "SystemTime 0x3FEF", "value": "2026-12-05T09:00:00Z" }]),
        "PidTagDeferredSendTime: Exchange holds it in the Outbox until then"
    );

    out.html = Some("<p>HTML</p>".into());
    out.attachments.push(pm_core::OutgoingAttachment {
        filename: "memo.pdf".into(),
        content_type: "application/pdf".into(),
        data: b"pdf".to_vec(),
    });
    let b = send_body(&out);
    assert_eq!(b["message"]["body"]["contentType"], "HTML");
    assert_eq!(b["message"]["attachments"][0]["name"], "memo.pdf");
    assert_eq!(b["message"]["attachments"][0]["contentBytes"], "cGRm");
}

#[tokio::test]
async fn lists_and_downloads_graph_attachments() {
    let (server, p, _) = setup().await;
    Mock::given(method("GET"))
        .and(path("/me/messages/AAMkAGm1/attachments"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "value": [
                {
                    "id": "att-1",
                    "name": "Brightwater-MSA-2027-v3.pdf",
                    "contentType": "application/pdf",
                    "size": 1468006,
                    "isInline": false,
                    "contentId": null
                },
                {
                    "id": "att-2",
                    "name": "logo.png",
                    "contentType": "image/png",
                    "size": 4096,
                    "isInline": true,
                    "contentId": "<logo@bw>"
                }
            ]
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/me/messages/AAMkAGm1/attachments/att-1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "att-1",
            "name": "Brightwater-MSA-2027-v3.pdf",
            "contentType": "application/pdf",
            "size": 8,
            "contentBytes": "JVBERi0xLjc="
        })))
        .mount(&server)
        .await;

    let msg = MessageMeta {
        id: message_id(&AccountId::new("acc"), "AAMkAGm1"),
        account: AccountId::new("acc"),
        mailbox: MailboxId::new("acc/AQMkAInbox"),
        uid: 0,
        remote_id: Some("AAMkAGm1".into()),
        message_id: None,
        in_reply_to: None,
        references: vec![],
        thread: ThreadId::new("conv:1"),
        from: None,
        to: vec![],
        cc: vec![],
        subject: "MSA".into(),
        snippet: String::new(),
        date: 0,
        flags: Flags::default(),
        size: 0,
        has_attachments: true,
    };
    let atts = p.fetch_attachments(&msg).await.unwrap();
    assert_eq!(atts.len(), 2);
    assert_eq!(atts[0].filename, "Brightwater-MSA-2027-v3.pdf");
    assert!(!atts[0].inline);
    assert_eq!(atts[1].content_id.as_deref(), Some("logo@bw"));
    assert!(atts[1].inline);

    let bytes = p.fetch_attachment(&msg, &atts[0]).await.unwrap();
    assert_eq!(bytes, b"%PDF-1.7");
}

#[tokio::test]
async fn graph_429_with_long_retry_after_returns_rate_limited() {
    let (server, p, _) = setup().await;
    Mock::given(method("POST"))
        .and(path("/me/sendMail"))
        .respond_with(
            ResponseTemplate::new(429)
                .insert_header("retry-after", "35")
                .set_body_json(json!({"error": {"code": "ApplicationThrottled", "message": "Mailbox concurrency limit"}})),
        )
        .mount(&server)
        .await;
    let out = Outgoing {
        from: Address::new(None, "support@fernhill.example"),
        to: vec![Address::new(None, "mira@lakeside.example")],
        cc: vec![],
        bcc: vec![],
        subject: "Throttle test".into(),
        text: "Hi".into(),
        html: None,
        attachments: vec![],
        in_reply_to: None,
        references: vec![],
        send_at: None,
        provider_thread: None,
        message_id: None,
    };
    let err = p.send(&out).await.unwrap_err();
    match err {
        Error::RateLimited { provider, retry_after_secs, .. } => {
            assert_eq!(provider, "Microsoft Graph");
            assert_eq!(retry_after_secs, 35);
        }
        other => panic!("expected RateLimited, got {other:?}"),
    }
}

#[tokio::test]
async fn well_known_is_memoised_and_batch_folds_four_folders_with_fallback() {
    let (server, p, _) = setup().await;
    let base = server.uri();

    let wk_hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    struct CountJson {
        hits: Arc<std::sync::atomic::AtomicUsize>,
        body: Value,
    }
    impl Respond for CountJson {
        fn respond(&self, _: &Request) -> ResponseTemplate {
            self.hits.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            ResponseTemplate::new(200).set_body_json(self.body.clone())
        }
    }

    Mock::given(method("GET"))
        .and(path("/me/mailFolders"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("folders.json", &base)))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/me/mailFolders/AQMkAArchive/childFolders"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("archive-children.json", &base)))
        .mount(&server)
        .await;
    for (name, id) in [("inbox", "AQMkAInbox"), ("sentitems", "AQMkASent"), ("archive", "AQMkAArchive"), ("deleteditems", "AQMkADeleted")] {
        Mock::given(method("GET"))
            .and(path(format!("/me/mailFolders/{name}")))
            .respond_with(CountJson { hits: wk_hits.clone(), body: json!({ "id": id }) })
            .mount(&server)
            .await;
    }

    let first = p.list_mailboxes().await.unwrap();
    assert_eq!(wk_hits.load(std::sync::atomic::Ordering::SeqCst), 4);
    p.invalidate_folder_cache();
    let second = p.list_mailboxes().await.unwrap();
    assert_eq!(first.len(), second.len());
    assert_eq!(wk_hits.load(std::sync::atomic::Ordering::SeqCst), 4, "well_known must be memoised");

    // 4 folder deltas fold into a single POST /$batch with relative URLs.
    let mk_req = |remote: &str, role: MailboxRole| DeltaRequest {
        mailbox: Mailbox {
            id: MailboxId::for_remote(&AccountId::new("acc"), remote),
            account: AccountId::new("acc"),
            remote_name: remote.into(),
            name: remote.into(),
            role,
            uid_validity: None,
            unread: 0,
            total: 0,
        },
        state: Default::default(),
        lowest_uid: None,
        token: Some(format!("{base}/me/mailFolders/{remote}/messages/delta?$deltatoken=dt-{remote}")),
        oldest_date: None,
        oldest_remote_id: None,
    };
    let reqs = vec![
        mk_req("AQMkASent", MailboxRole::Sent),
        mk_req("AQMkADrafts", MailboxRole::Drafts),
        mk_req("AQMkAArchive", MailboxRole::Archive),
        mk_req("AQMkADeleted", MailboxRole::Trash),
    ];

    Mock::given(method("POST"))
        .and(path("/$batch"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "responses": [
                {"id": "0", "status": 200, "body": {"value": [], "@odata.deltaLink": format!("{base}/me/mailFolders/AQMkASent/messages/delta?$deltatoken=next-0")}},
                {"id": "1", "status": 200, "body": {"value": [], "@odata.deltaLink": format!("{base}/me/mailFolders/AQMkADrafts/messages/delta?$deltatoken=next-1")}},
                {"id": "2", "status": 200, "body": {"value": [], "@odata.deltaLink": format!("{base}/me/mailFolders/AQMkAArchive/messages/delta?$deltatoken=next-2")}},
                {"id": "3", "status": 200, "body": {"value": [], "@odata.deltaLink": format!("{base}/me/mailFolders/AQMkADeleted/messages/delta?$deltatoken=next-3")}}
            ]
        })))
        .up_to_n_times(1)
        .mount(&server)
        .await;

    let deltas = p.sync_deltas(&reqs, 200).await.unwrap();
    assert_eq!(deltas.len(), 4);
    assert!(deltas.iter().all(Delta::is_empty));
    assert!(deltas[0].token.as_deref().unwrap().ends_with("next-0"));
    assert!(deltas[3].token.as_deref().unwrap().ends_with("next-3"));

    // Sequential fallback when /$batch fails with 500.
    Mock::given(method("POST")).and(path("/$batch")).respond_with(ResponseTemplate::new(500)).mount(&server).await;
    for remote in ["AQMkASent", "AQMkADrafts", "AQMkAArchive", "AQMkADeleted"] {
        Mock::given(method("GET"))
            .and(path(format!("/me/mailFolders/{remote}/messages/delta")))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "value": [],
                "@odata.deltaLink": format!("{base}/me/mailFolders/{remote}/messages/delta?$deltatoken=fallback-{remote}")
            })))
            .mount(&server)
            .await;
    }
    let fallback = p.sync_deltas(&reqs, 200).await.unwrap();
    assert_eq!(fallback.len(), 4);
    assert!(fallback[0].token.as_deref().unwrap().ends_with("fallback-AQMkASent"));
    assert!(fallback[3].token.as_deref().unwrap().ends_with("fallback-AQMkADeleted"));
}

struct CountingResponder {
    count: Arc<std::sync::atomic::AtomicUsize>,
    template: ResponseTemplate,
}

impl Respond for CountingResponder {
    fn respond(&self, _: &Request) -> ResponseTemplate {
        self.count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.template.clone()
    }
}

#[tokio::test]
async fn shared_owner_paths_use_users_segment() {
    use wiremock::matchers::path_regex;

    let (server, parent_p, _) = setup_shared().await;
    let base = server.uri();
    let p = parent_p.for_mailbox("support@northwind.example").unwrap();
    let prefix = "/users/support%40northwind.example";

    // Catch-all on /me to prove ZERO requests hit /me/...
    Mock::given(path_regex("^/me(/.*)?$"))
        .respond_with(ResponseTemplate::new(500).set_body_string("must never hit /me"))
        .expect(0)
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path(format!("{prefix}/mailFolders")))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("folders.json", &base)))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("{prefix}/mailFolders/AQMkAArchive/childFolders")))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("archive-children.json", &base)))
        .mount(&server)
        .await;
    for (name, id) in [("inbox", "AQMkAInbox"), ("sentitems", "AQMkASent"), ("archive", "AQMkAArchive"), ("deleteditems", "AQMkADeleted")] {
        Mock::given(method("GET"))
            .and(path(format!("{prefix}/mailFolders/{name}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": id})))
            .mount(&server)
            .await;
    }
    for name in ["drafts", "junkemail"] {
        Mock::given(method("GET"))
            .and(path(format!("{prefix}/mailFolders/{name}")))
            .respond_with(ResponseTemplate::new(404).set_body_json(fixture("error-404.json", "")))
            .mount(&server)
            .await;
    }
    Mock::given(method("GET"))
        .and(path(format!("{prefix}/mailFolders/AQMkAInbox")))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"id": "AQMkAInbox", "displayName": "Inbox", "totalItemCount": 3, "unreadItemCount": 2})),
        )
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("{prefix}/mailFolders/AQMkAInbox/messages/delta")))
        .and(query_param("$skiptoken", "page2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("shared/delta-page2.json", &base)))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("{prefix}/mailFolders/AQMkAInbox/messages/delta")))
        .and(query_param("$deltatoken", "dt-1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("shared/delta-next.json", &base)))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("{prefix}/mailFolders/AQMkAInbox/messages/delta")))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("shared/delta-page1.json", &base)))
        .mount(&server)
        .await;
    Mock::given(method("PATCH"))
        .and(path(format!("{prefix}/messages/AAMkAGm1")))
        .and(body_partial_json(json!({"isRead": true})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .expect(1)
        .mount(&server)
        .await;

    let boxes = p.list_mailboxes().await.unwrap();
    let inbox = boxes.iter().find(|m| m.role == MailboxRole::Inbox).unwrap();
    let req1 = DeltaRequest {
        mailbox: inbox.clone(),
        state: Default::default(),
        lowest_uid: None,
        token: None,
        oldest_date: None,
        oldest_remote_id: None,
    };
    let d1 = p.sync_deltas(&[req1], 100).await.unwrap().remove(0);
    assert_eq!(d1.mode, SyncMode::Full);
    assert_eq!(d1.messages.len(), 3);
    assert!(d1.token.as_deref().unwrap().contains("/users/support%40northwind.example/"));

    let req2 = DeltaRequest {
        mailbox: inbox.clone(),
        state: Default::default(),
        lowest_uid: None,
        token: d1.token,
        oldest_date: None,
        oldest_remote_id: None,
    };
    let d2 = p.sync_deltas(&[req2], 100).await.unwrap().remove(0);
    assert_eq!(d2.mode, SyncMode::Token);
    assert_eq!(d2.removed_ids, [message_id(&AccountId::new("acc"), "AAMkAGm2")]);

    let res = p.apply(&[op(MailAction::Seen { on: true }, "AAMkAGm1")]).await;
    assert_eq!(res[0].as_ref().unwrap(), &Applied::Done(None));
}

#[tokio::test]
async fn shared_owner_rejects_unsafe_addresses() {
    let (server, p, _) = setup().await;
    let base = server.uri();
    for bad in ["a/b@x", "a?b@x", "%2F@x", "not-an-email", "a/b@x.example", "a?b@x.example", "%2F@x.example", "a#b@x.example"] {
        let p2 = GraphProvider::new(AccountId::new("acc"), p.tokens().clone(), reqwest::Client::new()).with_base(base.clone());
        let err = p2.for_mailbox(bad).unwrap_err();
        assert!(matches!(err, Error::Invalid(_)), "expected Invalid for {bad}, got {err:?}");
    }
    assert!(server.received_requests().await.unwrap().is_empty(), "unsafe addresses must not send any HTTP request");
}

#[tokio::test]
async fn probe_maps_200_403_404() {
    let (server, p, _) = setup().await;
    Mock::given(method("GET"))
        .and(path("/users/support%40northwind.example/mailFolders/inbox"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "AQMkAInbox", "totalItemCount": 4210})))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/users/denied%40northwind.example/mailFolders/inbox"))
        .respond_with(ResponseTemplate::new(403).set_body_json(fixture("shared/error-403-access-denied.json", "")))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/users/missing%40northwind.example/mailFolders/inbox"))
        .respond_with(ResponseTemplate::new(404).set_body_json(fixture("shared/error-404-invalid-user.json", "")))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/users/onprem%40northwind.example/mailFolders/inbox"))
        .respond_with(ResponseTemplate::new(404).set_body_json(fixture("shared/error-404-not-rest.json", "")))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/users/boom%40northwind.example/mailFolders/inbox"))
        .respond_with(ResponseTemplate::new(500).set_body_json(json!({"error": {"code": "InternalServerError"}})))
        .mount(&server)
        .await;

    assert_eq!(p.probe("support@northwind.example").await, Probe::Opens { total: 4210, unread: 0 });
    assert_eq!(p.probe("denied@northwind.example").await, Probe::NoAccess);
    assert_eq!(p.probe("missing@northwind.example").await, Probe::NotFound);
    assert_eq!(p.probe("onprem@northwind.example").await, Probe::NotFound);
    assert!(matches!(p.probe("boom@northwind.example").await, Probe::Failed(_)));
}

#[tokio::test]
async fn shared_403_is_no_access_not_login() {
    let (server, parent, _) = setup_shared().await;
    let base = server.uri();
    let shared = GraphProvider::new(AccountId::new("child"), parent.tokens().clone(), reqwest::Client::new())
        .with_base(base.clone())
        .for_mailbox("support@northwind.example")
        .unwrap();

    Mock::given(method("GET"))
        .and(path("/users/support%40northwind.example/mailFolders/AQMkAInbox/messages/delta"))
        .respond_with(ResponseTemplate::new(403).set_body_json(fixture("shared/error-403-access-denied.json", "")))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/me/mailFolders/AQMkAInbox/messages/delta"))
        .respond_with(ResponseTemplate::new(403).set_body_json(fixture("shared/error-403-access-denied.json", "")))
        .mount(&server)
        .await;

    let mb = |acc: &str| Mailbox {
        id: MailboxId::new(format!("{acc}/AQMkAInbox")),
        account: AccountId::new(acc),
        remote_name: "AQMkAInbox".into(),
        name: "Inbox".into(),
        role: MailboxRole::Inbox,
        uid_validity: None,
        unread: 0,
        total: 0,
    };

    let shared_req = DeltaRequest {
        mailbox: mb("child"),
        state: Default::default(),
        lowest_uid: None,
        token: Some(format!("{base}/users/support%40northwind.example/mailFolders/AQMkAInbox/messages/delta?$deltatoken=dt-1")),
        oldest_date: None,
        oldest_remote_id: None,
    };
    let err = shared.sync_deltas(&[shared_req], 50).await.unwrap_err();
    assert!(matches!(err, Error::NoAccess { ref mailbox, .. } if mailbox == "support@northwind.example"), "{err:?}");
    assert!(!matches!(err.classify(), crate::ErrorKind::Auth { .. }), "shared 403 must never classify as Auth");
    assert!(matches!(err.classify(), crate::ErrorKind::NoAccess { .. }));

    // Regression: Owner::Me 403 still maps to Error::Login -> Auth.
    let me_req = DeltaRequest {
        mailbox: mb("acc"),
        state: Default::default(),
        lowest_uid: None,
        token: Some(format!("{base}/me/mailFolders/AQMkAInbox/messages/delta?$deltatoken=dt-1")),
        oldest_date: None,
        oldest_remote_id: None,
    };
    let me_err = parent.sync_deltas(&[me_req], 50).await.unwrap_err();
    assert!(matches!(me_err, Error::Login(_)), "{me_err:?}");
    assert!(matches!(me_err.classify(), crate::ErrorKind::Auth { .. }));
}

fn shared_outgoing(from: &str) -> Outgoing {
    Outgoing {
        from: Address::new(Some("Northwind Support"), from),
        to: vec![Address::new(Some("Mira Santos"), "mira@lakeside.example")],
        cc: vec![],
        bcc: vec![],
        subject: "Re: Portal access".into(),
        text: "All set.".into(),
        html: None,
        attachments: vec![],
        in_reply_to: None,
        references: vec![],
        send_at: None,
        provider_thread: None,
        message_id: None,
    }
}

#[tokio::test]
async fn shared_send_posts_to_users_sendmail_with_from() {
    let (server, parent, _) = setup_shared().await;
    let shared = parent.for_mailbox("support@northwind.example").unwrap();
    Mock::given(method("POST"))
        .and(path("/users/support%40northwind.example/sendMail"))
        .and(body_partial_json(json!({
            "saveToSentItems": true,
            "message": {
                "from": {"emailAddress": {"address": "support@northwind.example"}}
            }
        })))
        .respond_with(ResponseTemplate::new(202))
        .expect(1)
        .mount(&server)
        .await;
    shared.send(&shared_outgoing("support@northwind.example")).await.unwrap();
}

#[tokio::test]
async fn shared_send_falls_back_to_me_on_access_denied() {
    let (server, parent, _) = setup_shared().await;
    let shared = parent.for_mailbox("support@northwind.example").unwrap();
    Mock::given(method("POST"))
        .and(path("/users/support%40northwind.example/sendMail"))
        .respond_with(ResponseTemplate::new(403).set_body_json(fixture("shared/error-403-access-denied.json", "")))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/me/sendMail"))
        .and(body_partial_json(json!({
            "message": {"from": {"emailAddress": {"address": "support@northwind.example"}}}
        })))
        .respond_with(ResponseTemplate::new(202))
        .expect(1)
        .mount(&server)
        .await;
    shared.send(&shared_outgoing("support@northwind.example")).await.unwrap();
}

#[tokio::test]
async fn shared_send_as_denied_is_send_denied() {
    let (server, parent, _) = setup_shared().await;
    let shared = parent.for_mailbox("support@northwind.example").unwrap();
    Mock::given(method("POST"))
        .and(path("/users/support%40northwind.example/sendMail"))
        .respond_with(ResponseTemplate::new(403).set_body_json(fixture("shared/error-403-send-as-denied.json", "")))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST")).and(path("/me/sendMail")).respond_with(ResponseTemplate::new(202)).expect(0).mount(&server).await;
    let err = shared.send(&shared_outgoing("support@northwind.example")).await.unwrap_err();
    assert!(matches!(err, Error::SendDenied { ref mailbox } if mailbox == "support@northwind.example"), "{err:?}");
    assert!(matches!(err.classify(), crate::ErrorKind::SendDenied { .. }));
}

#[tokio::test]
async fn learn_send_mode_from_sent_items() {
    let (server, parent, _) = setup_shared().await;
    let base = server.uri();
    let mk = |addr: &str| {
        GraphProvider::new(AccountId::new("c"), parent.tokens().clone(), reqwest::Client::new())
            .with_base(base.clone())
            .for_mailbox(addr)
            .unwrap()
    };

    Mock::given(method("GET"))
        .and(path("/users/support%40northwind.example/mailFolders/sentitems/messages"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("shared/sent-send-as.json", "")))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/users/billing%40northwind.example/mailFolders/sentitems/messages"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("shared/sent-on-behalf.json", "")))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/users/empty%40northwind.example/mailFolders/sentitems/messages"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"value": []})))
        .mount(&server)
        .await;

    assert_eq!(mk("support@northwind.example").learn_send_mode().await.unwrap(), SendMode::SendAs);
    assert_eq!(mk("billing@northwind.example").learn_send_mode().await.unwrap(), SendMode::OnBehalf);
    assert_eq!(mk("empty@northwind.example").learn_send_mode().await.unwrap(), SendMode::Unknown);
}

#[tokio::test]
async fn shared_rules_are_refused_without_a_request() {
    let (server, parent, _) = setup().await;
    let shared = parent.for_mailbox("support@northwind.example").unwrap();
    let e1 = shared.message_rules().await.unwrap_err();
    assert!(matches!(e1, Error::Unsupported(_)), "{e1:?}");
    let e2 = shared.install_rules(&penmail_rules()).await.unwrap_err();
    assert!(matches!(e2, Error::Unsupported(_)), "{e2:?}");
    assert!(server.received_requests().await.unwrap().is_empty(), "shared rules must make zero HTTP requests");
}

#[tokio::test]
async fn token_pass_skips_folder_gets() {
    let (server, p, _) = setup().await;
    let base = server.uri();
    let folder_list_hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let folder_get_hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let delta_hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));

    Mock::given(method("GET"))
        .and(path("/me/mailFolders"))
        .respond_with(CountingResponder {
            count: folder_list_hits.clone(),
            template: ResponseTemplate::new(200).set_body_json(fixture("folders.json", &base)),
        })
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/me/mailFolders/AQMkAArchive/childFolders"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("archive-children.json", &base)))
        .mount(&server)
        .await;
    for (name, id) in [("inbox", "AQMkAInbox"), ("sentitems", "AQMkASent"), ("archive", "AQMkAArchive"), ("deleteditems", "AQMkADeleted")] {
        Mock::given(method("GET"))
            .and(path(format!("/me/mailFolders/{name}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": id})))
            .mount(&server)
            .await;
    }
    for name in ["drafts", "junkemail"] {
        Mock::given(method("GET"))
            .and(path(format!("/me/mailFolders/{name}")))
            .respond_with(ResponseTemplate::new(404).set_body_json(fixture("error-404.json", "")))
            .mount(&server)
            .await;
    }
    Mock::given(method("GET"))
        .and(path("/me/mailFolders/AQMkAInbox"))
        .respond_with(CountingResponder {
            count: folder_get_hits.clone(),
            template: ResponseTemplate::new(200)
                .set_body_json(json!({"id": "AQMkAInbox", "displayName": "Inbox", "totalItemCount": 3, "unreadItemCount": 2})),
        })
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/me/mailFolders/AQMkAInbox/messages/delta"))
        .and(query_param("$skiptoken", "page2"))
        .respond_with(CountingResponder {
            count: delta_hits.clone(),
            template: ResponseTemplate::new(200).set_body_json(fixture("delta-page2.json", &base)),
        })
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/me/mailFolders/AQMkAInbox/messages/delta"))
        .and(query_param("$deltatoken", "dt-1"))
        .respond_with(CountingResponder {
            count: delta_hits.clone(),
            template: ResponseTemplate::new(200).set_body_json(fixture("delta-next.json", &base)),
        })
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/me/mailFolders/AQMkAInbox/messages/delta"))
        .respond_with(CountingResponder {
            count: delta_hits.clone(),
            template: ResponseTemplate::new(200).set_body_json(fixture("delta-page1.json", &base)),
        })
        .mount(&server)
        .await;

    // Pass 1: populates folder cache and does initial full delta without a per-folder GET.
    let boxes1 = p.list_mailboxes().await.unwrap();
    let inbox = boxes1.iter().find(|m| m.role == MailboxRole::Inbox).unwrap().clone();
    let req1 = DeltaRequest {
        mailbox: inbox.clone(),
        state: Default::default(),
        lowest_uid: None,
        token: None,
        oldest_date: None,
        oldest_remote_id: None,
    };
    let d1 = p.sync_deltas(&[req1], 100).await.unwrap().remove(0);
    assert_eq!(folder_list_hits.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(folder_get_hits.load(std::sync::atomic::Ordering::SeqCst), 0);
    let delta_after_p1 = delta_hits.load(std::sync::atomic::Ordering::SeqCst);

    // Pass 2: cached folders + token delta makes ONLY the delta GET (zero folder GETs).
    let boxes2 = p.list_mailboxes().await.unwrap();
    assert_eq!(boxes2.len(), boxes1.len());
    let req2 = DeltaRequest {
        mailbox: inbox,
        state: Default::default(),
        lowest_uid: None,
        token: d1.token,
        oldest_date: None,
        oldest_remote_id: None,
    };
    let d2 = p.sync_deltas(&[req2], 100).await.unwrap().remove(0);
    assert_eq!(d2.mode, SyncMode::Token);
    assert_eq!(folder_list_hits.load(std::sync::atomic::Ordering::SeqCst), 1, "folder list should be cached");
    assert_eq!(folder_get_hits.load(std::sync::atomic::Ordering::SeqCst), 0, "token pass must skip per-folder GET");
    assert_eq!(delta_hits.load(std::sync::atomic::Ordering::SeqCst), delta_after_p1 + 1);
}

#[tokio::test]
async fn one_token_for_parent_and_children() {
    let server = MockServer::start().await;
    let base = server.uri();
    let token_hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    Mock::given(method("POST"))
        .and(path("/token"))
        .respond_with(CountingResponder {
            count: token_hits.clone(),
            template: ResponseTemplate::new(200)
                .set_delay(std::time::Duration::from_millis(40))
                .set_body_json(fixture("shared/token.json", &base)),
        })
        .mount(&server)
        .await;

    let secrets: Shared = Arc::new(Memory::new());
    let parent = pm_core::Account {
        id: AccountId::new("parent-sf"),
        provider: pm_core::ProviderKind::Graph,
        email: "alex@northwind.example".into(),
        display_name: None,
        color: 0,
        imap: None,
        aliases: vec![],
        parent: None,
        send_mode: SendMode::Unknown,
    };
    secrets.set(&parent.credential_service(), &parent.email, b"rt-shared", Scope::Device).unwrap();

    let token_url = format!("{base}/token");
    let ts_p = crate::token_source_with_url(&parent, &secrets, &token_url, &oauth::scopes(true)).unwrap();
    let ts_c1 = crate::token_source_with_url(&parent, &secrets, &token_url, &oauth::scopes(true)).unwrap();
    let ts_c2 = crate::token_source_with_url(&parent, &secrets, &token_url, &oauth::scopes(true)).unwrap();
    assert!(Arc::ptr_eq(&ts_p, &ts_c1) && Arc::ptr_eq(&ts_p, &ts_c2));

    let http = reqwest::Client::new();
    let p0 = GraphProvider::new(parent.id.clone(), ts_p, http.clone()).with_base(base.clone());
    let p1 = GraphProvider::new(AccountId::new("c1"), ts_c1, http.clone())
        .with_base(base.clone())
        .for_mailbox("support@northwind.example")
        .unwrap();
    let p2 = GraphProvider::new(AccountId::new("c2"), ts_c2, http).with_base(base).for_mailbox("billing@northwind.example").unwrap();

    let (t0, t1, t2) = tokio::join!(p0.tokens().access(false), p1.tokens().access(false), p2.tokens().access(false));
    assert_eq!(t0.unwrap().as_str(), "eyJ0eXAi.fixture-access.sig");
    assert_eq!(t1.unwrap().as_str(), "eyJ0eXAi.fixture-access.sig");
    assert_eq!(t2.unwrap().as_str(), "eyJ0eXAi.fixture-access.sig");
    assert_eq!(token_hits.load(std::sync::atomic::Ordering::SeqCst), 1, "concurrent parent + 2 children must make exactly one /token POST");
}

#[tokio::test]
async fn graph_fetch_raw_capped_rejects_oversized_and_accepts_within_cap() {
    let (server, p, _) = setup().await;
    let small_body = b"From: mira@lakeside.example\r\nSubject: Small\r\n\r\nHello within cap\r\n".to_vec();
    let big_body = vec![b'A'; 300 * 1024];

    Mock::given(method("GET"))
        .and(path("/me/messages/m-small/$value"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(small_body.clone()))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/me/messages/m-big/$value"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(big_body.clone()))
        .mount(&server)
        .await;

    let mk = |rid: &str| pm_core::MessageMeta {
        id: pm_core::MessageId::new(format!("acc/{rid}")),
        account: AccountId::new("acc"),
        mailbox: pm_core::MailboxId::new("acc/AQMkAInbox"),
        uid: 0,
        remote_id: Some(rid.into()),
        thread: pm_core::ThreadId::new(rid),
        message_id: None,
        in_reply_to: None,
        references: vec![],
        from: None,
        to: vec![],
        cc: vec![],
        subject: rid.into(),
        snippet: String::new(),
        date: 1_796_395_260,
        flags: pm_core::Flags::default(),
        size: 0, // Graph deltas omit size
        has_attachments: false,
    };

    let m_small = mk("m-small");
    let m_big = mk("m-big");
    let batch = p.fetch_raw_batch(&[m_small.clone(), m_big.clone()], 256 * 1024, 25 * 1024 * 1024).await;
    assert_eq!(batch.fetched.len(), 1);
    assert_eq!(batch.fetched[0].0, m_small.id);
    assert_eq!(batch.fetched[0].1, small_body);
    assert_eq!(batch.oversized.len(), 1);
    assert_eq!(batch.oversized[0].0, m_big.id);
    assert!(batch.oversized[0].1 >= 300 * 1024);
}

#[tokio::test]
async fn shared_mailbox_fetch_raw_capped_uses_users_path_never_me() {
    let (server, p, _) = setup().await;
    let shared = p.for_mailbox("support@northwind.example").unwrap();
    let raw = b"From: mira@lakeside.example\r\nSubject: Shared ticket\r\n\r\nHello shared\r\n".to_vec();

    Mock::given(method("GET"))
        .and(wiremock::matchers::path_regex("^/me(/.*)?$"))
        .respond_with(ResponseTemplate::new(500).set_body_string("shared mailbox must never hit /me"))
        .expect(0)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/users/support%40northwind.example/messages/sh-1/$value"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(raw.clone()))
        .mount(&server)
        .await;

    let meta = pm_core::MessageMeta {
        id: pm_core::MessageId::new("c1/sh-1"),
        account: AccountId::new("c1"),
        mailbox: pm_core::MailboxId::new("c1/AQMkAInbox"),
        uid: 0,
        remote_id: Some("sh-1".into()),
        thread: pm_core::ThreadId::new("sh-1"),
        message_id: None,
        in_reply_to: None,
        references: vec![],
        from: None,
        to: vec![],
        cc: vec![],
        subject: "Shared ticket".into(),
        snippet: String::new(),
        date: 1_796_395_260,
        flags: pm_core::Flags::default(),
        size: 0,
        has_attachments: false,
    };
    let batch = shared.fetch_raw_batch(std::slice::from_ref(&meta), 256 * 1024, 25 * 1024 * 1024).await;
    assert!(!batch.stopped_early);
    assert_eq!(batch.fetched.len(), 1);
    assert_eq!(batch.fetched[0].0, meta.id);
    assert_eq!(batch.fetched[0].1, raw);
}
