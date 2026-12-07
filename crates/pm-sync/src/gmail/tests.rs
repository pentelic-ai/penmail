//! Gmail read-sync provider tests against wiremock (no network, no real Google account,
//! in-memory Keychain only).
#![allow(clippy::unwrap_used)]

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use pm_core::{Account, AccountId, Address, Flags, Mailbox, MailboxId, MailboxRole, MessageMeta, ProviderKind};
use pm_crypto::keychain::{Memory, Scope, Shared};
use serde_json::{Value, json};
use wiremock::matchers::{header, method, path, query_param};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

use super::*;
use crate::{DeltaRequest, ErrorKind, Outgoing, Provider, SyncMode};

fn test_client() -> oauth::GoogleClient {
    oauth::GoogleClient::new("12345-test.apps.googleusercontent.com", "GOCSPX-top-secret-value")
}

async fn setup() -> (MockServer, GmailProvider, Shared) {
    let server = MockServer::start().await;
    let base = server.uri();
    Mock::given(method("POST"))
        .and(path("/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": "ya29.fixture-access",
            "expires_in": 3600,
            "token_type": "Bearer",
            "scope": oauth::SCOPES
        })))
        .mount(&server)
        .await;
    let secrets: Shared = Arc::new(Memory::new());
    secrets.set("svc", "alex@northwind.example", b"1//stored-refresh", Scope::Device).unwrap();
    let http = reqwest::Client::new();
    let tokens = oauth::TokenSource::google(
        http.clone(),
        format!("{base}/token"),
        test_client(),
        secrets.clone(),
        "svc".into(),
        "alex@northwind.example".into(),
    );
    let p = GmailProvider::new(AccountId::new("acc"), tokens, http)
        .with_primary_email("alex@northwind.example")
        .with_base(base)
        .with_backoff_scale(0.0);
    (server, p, secrets)
}

fn mailbox(remote: &str, name: &str, role: MailboxRole) -> Mailbox {
    let account = AccountId::new("acc");
    Mailbox {
        id: MailboxId::for_remote(&account, remote),
        account,
        remote_name: remote.into(),
        name: name.into(),
        role,
        uid_validity: None,
        unread: 0,
        total: 0,
    }
}

#[allow(clippy::too_many_arguments)]
fn gmail_msg_json(
    id: &str,
    thread: &str,
    labels: &[&str],
    internal_date_ms: i64,
    from: &str,
    subject: &str,
    snippet: &str,
    content_type: &str,
    auth: Option<&str>,
) -> Value {
    let mut headers = vec![
        json!({"name": "From", "value": from}),
        json!({"name": "To", "value": "Alex Rivera <alex@northwind.example>, ops@northwind.example"}),
        json!({"name": "Cc", "value": "Jordan Lee <jordan@brightwater.example>"}),
        json!({"name": "Subject", "value": subject}),
        json!({"name": "Date", "value": "Fri, 04 Dec 2026 09:41:00 -0500"}),
        json!({"name": "Message-ID", "value": format!("<{id}@lakeside.example>")}),
        json!({"name": "In-Reply-To", "value": "<root@northwind.example>"}),
        json!({"name": "References", "value": "<root@northwind.example> <prev@lakeside.example>"}),
        json!({"name": "List-Id", "value": "<updates.lakeside.example>"}),
        json!({"name": "List-Unsubscribe", "value": "<mailto:unsub@lakeside.example>"}),
        json!({"name": "Content-Type", "value": content_type}),
    ];
    if let Some(a) = auth {
        headers.push(json!({"name": "Authentication-Results", "value": a}));
    }
    json!({
        "id": id,
        "threadId": thread,
        "labelIds": labels,
        "snippet": snippet,
        "internalDate": internal_date_ms.to_string(),
        "sizeEstimate": 2048,
        "payload": {
            "mimeType": content_type.split(';').next().unwrap_or(content_type),
            "headers": headers
        }
    })
}

#[tokio::test]
async fn labels_map_to_roles_user_labels_nesting_and_all_mail() {
    let (server, p, _) = setup().await;
    Mock::given(method("GET"))
        .and(path("/labels"))
        .and(header("authorization", "Bearer ya29.fixture-access"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "labels": [
                {"id": "INBOX", "name": "INBOX", "type": "system", "messagesTotal": 42, "messagesUnread": 3},
                {"id": "SENT", "name": "SENT", "type": "system"},
                {"id": "DRAFT", "name": "DRAFT", "type": "system"},
                {"id": "TRASH", "name": "TRASH", "type": "system"},
                {"id": "SPAM", "name": "SPAM", "type": "system"},
                {"id": "STARRED", "name": "STARRED", "type": "system"},
                {"id": "IMPORTANT", "name": "IMPORTANT", "type": "system"},
                {"id": "UNREAD", "name": "UNREAD", "type": "system"},
                {"id": "CHAT", "name": "CHAT", "type": "system"},
                {"id": "CATEGORY_PERSONAL", "name": "CATEGORY_PERSONAL", "type": "system"},
                {"id": "CATEGORY_PROMOTIONS", "name": "CATEGORY_PROMOTIONS", "type": "system"},
                {"id": "CATEGORY_SOCIAL", "name": "CATEGORY_SOCIAL", "type": "system"},
                {"id": "Label_1", "name": "Projects", "type": "user"},
                {"id": "Label_2", "name": "Projects/2026", "type": "user"}
            ]
        })))
        .mount(&server)
        .await;

    let boxes = p.list_mailboxes().await.unwrap();
    let find = |remote: &str| boxes.iter().find(|m| m.remote_name == remote);

    let inbox = find("INBOX").unwrap();
    assert_eq!(inbox.role, MailboxRole::Inbox);
    assert_eq!(inbox.name, "Inbox");
    assert_eq!(inbox.id.as_str(), "acc/INBOX");
    assert_eq!(inbox.total, 42);
    assert_eq!(inbox.unread, 3);

    assert_eq!(find("SENT").map(|m| (m.role, m.name.as_str())), Some((MailboxRole::Sent, "Sent")));
    assert_eq!(find("DRAFT").map(|m| (m.role, m.name.as_str())), Some((MailboxRole::Drafts, "Drafts")));
    assert_eq!(find("TRASH").map(|m| (m.role, m.name.as_str())), Some((MailboxRole::Trash, "Trash")));
    assert_eq!(find("SPAM").map(|m| (m.role, m.name.as_str())), Some((MailboxRole::Junk, "Spam")));
    assert_eq!(find("IMPORTANT").map(|m| (m.role, m.name.as_str())), Some((MailboxRole::Other, "Important")));

    // Synthetic All Mail archive mailbox.
    let all = find(ALL_MAIL_REMOTE).unwrap();
    assert_eq!(all.role, MailboxRole::Archive);
    assert_eq!(all.name, "All Mail");
    assert_eq!(all.id.as_str(), "acc/ALL");

    // User labels keep Gmail nesting intact.
    assert_eq!(find("Label_1").map(|m| (m.role, m.name.as_str())), Some((MailboxRole::Other, "Projects")));
    assert_eq!(find("Label_2").map(|m| (m.role, m.name.as_str())), Some((MailboxRole::Other, "Projects/2026")));

    // STARRED, UNREAD, CHAT, and CATEGORY_* are not mailboxes.
    for skipped in ["STARRED", "UNREAD", "CHAT", "CATEGORY_PERSONAL", "CATEGORY_PROMOTIONS", "CATEGORY_SOCIAL"] {
        assert!(find(skipped).is_none(), "{skipped} must not become a mailbox");
    }
    assert_eq!(boxes.len(), 9);
}

#[tokio::test]
async fn all_mail_archive_lists_without_label_ids_and_parses_metadata_headers() {
    let (server, p, _) = setup().await;
    type QueryLog = Arc<Mutex<Vec<HashMap<String, Vec<String>>>>>;
    let seen_queries: QueryLog = Arc::new(Mutex::new(Vec::new()));
    let cap = seen_queries.clone();

    struct ListCapture {
        seen: QueryLog,
    }
    impl Respond for ListCapture {
        fn respond(&self, req: &Request) -> ResponseTemplate {
            let mut map: HashMap<String, Vec<String>> = HashMap::new();
            for (k, v) in req.url.query_pairs() {
                map.entry(k.into_owned()).or_default().push(v.into_owned());
            }
            self.seen.lock().unwrap().push(map);
            ResponseTemplate::new(200).set_body_json(json!({
                "messages": [{"id": "gm1", "threadId": "gt1"}]
            }))
        }
    }

    Mock::given(method("GET")).and(path("/messages")).respond_with(ListCapture { seen: cap }).mount(&server).await;

    let meta_headers_seen: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let mh = meta_headers_seen.clone();
    struct MetaResponder {
        seen_headers: Arc<Mutex<Vec<String>>>,
    }
    impl Respond for MetaResponder {
        fn respond(&self, req: &Request) -> ResponseTemplate {
            let hdrs: Vec<String> = req.url.query_pairs().filter(|(k, _)| k == "metadataHeaders").map(|(_, v)| v.into_owned()).collect();
            *self.seen_headers.lock().unwrap() = hdrs;
            ResponseTemplate::new(200).set_body_json(gmail_msg_json(
                "gm1",
                "gt1",
                &["STARRED", "UNREAD"],
                1_796_395_260_500,
                "Mira Santos <mira@lakeside.example>",
                "Q3 budget &amp; plan",
                "Don&#39;t forget &amp; review &quot;Q3&quot;\n-- \nsig",
                "multipart/mixed; boundary=\"bnd\"",
                Some("mx.google.com; spf=pass; dkim=pass; dmarc=pass"),
            ))
        }
    }
    Mock::given(method("GET"))
        .and(path("/messages/gm1"))
        .and(query_param("format", "metadata"))
        .respond_with(MetaResponder { seen_headers: mh })
        .mount(&server)
        .await;

    let all = mailbox(ALL_MAIL_REMOTE, "All Mail", MailboxRole::Archive);
    let batch = p.fetch_recent(&all, 25).await.unwrap();
    assert_eq!(batch.messages.len(), 1);
    let m = &batch.messages[0];
    assert_eq!(m.id.as_str(), "acc/gmail/ALL/gm1");
    assert_eq!(m.remote_id.as_deref(), Some("gm1"));
    assert_eq!(m.uid, 0);
    assert_eq!(m.thread.as_str(), "gthr:gt1");
    assert_eq!(m.date, 1_796_395_260);
    assert_eq!(m.size, 2048);
    assert!(!m.flags.seen);
    assert!(m.flags.flagged);
    assert!(!m.flags.draft);
    assert!(m.has_attachments);
    assert_eq!(m.from, Some(Address::new(Some("Mira Santos"), "mira@lakeside.example")));
    assert_eq!(m.to.len(), 2);
    assert_eq!(m.cc[0].email, "jordan@brightwater.example");
    assert_eq!(m.message_id.as_deref(), Some("gm1@lakeside.example"));
    assert_eq!(m.in_reply_to.as_deref(), Some("root@northwind.example"));
    assert_eq!(m.references, vec!["root@northwind.example", "prev@lakeside.example"]);
    assert_eq!(m.snippet, "Don't forget & review \"Q3\"");
    assert_eq!(batch.auth_results, vec![(m.id.clone(), "mx.google.com; spf=pass; dkim=pass; dmarc=pass".into())]);

    // Verify ALL Mail omitted labelIds and includeSpamTrash.
    {
        let queries = seen_queries.lock().unwrap();
        let q0 = &queries[0];
        assert!(!q0.contains_key("labelIds"), "ALL must not pass labelIds: {q0:?}");
        assert!(!q0.contains_key("includeSpamTrash"), "ALL must not pass includeSpamTrash: {q0:?}");
    }

    // Verify TRASH passes labelIds=TRASH and includeSpamTrash=true.
    let trash = mailbox("TRASH", "Trash", MailboxRole::Trash);
    let _ = p.fetch_recent(&trash, 10).await.unwrap();
    {
        let queries = seen_queries.lock().unwrap();
        let q1 = &queries[1];
        assert_eq!(q1.get("labelIds").map(Vec::as_slice), Some(&["TRASH".to_owned()][..]));
        assert_eq!(q1.get("includeSpamTrash").map(Vec::as_slice), Some(&["true".to_owned()][..]));
    }

    // Verify all required metadataHeaders were requested.
    let got_hdrs = meta_headers_seen.lock().unwrap().clone();
    for expected in METADATA_HEADERS {
        assert!(got_hdrs.iter().any(|h| h == expected), "missing metadataHeaders={expected} in {got_hdrs:?}");
    }
}

#[tokio::test]
async fn first_sync_captures_profile_history_id_before_listing_and_pages_messages_list() {
    let (server, p, _) = setup().await;
    let order: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));

    struct OrderResponder {
        tag: &'static str,
        order: Arc<Mutex<Vec<String>>>,
        body: Value,
    }
    impl Respond for OrderResponder {
        fn respond(&self, _req: &Request) -> ResponseTemplate {
            self.order.lock().unwrap().push(self.tag.into());
            ResponseTemplate::new(200).set_body_json(self.body.clone())
        }
    }

    Mock::given(method("GET"))
        .and(path("/profile"))
        .respond_with(OrderResponder {
            tag: "profile",
            order: order.clone(),
            body: json!({"emailAddress": "alex@northwind.example", "historyId": "50000"}),
        })
        .mount(&server)
        .await;

    // Page 2 of INBOX messages.list (mounted before page 1 because wiremock checks specific matchers).
    Mock::given(method("GET"))
        .and(path("/messages"))
        .and(query_param("labelIds", "INBOX"))
        .and(query_param("pageToken", "tok-p2"))
        .respond_with(OrderResponder {
            tag: "list-inbox-p2",
            order: order.clone(),
            body: json!({
                "messages": [{"id": "m2", "threadId": "t2"}]
            }),
        })
        .mount(&server)
        .await;

    // Page 1 of INBOX messages.list (returns nextPageToken).
    Mock::given(method("GET"))
        .and(path("/messages"))
        .and(query_param("labelIds", "INBOX"))
        .respond_with(OrderResponder {
            tag: "list-inbox-p1",
            order: order.clone(),
            body: json!({
                "messages": [{"id": "m1", "threadId": "t1"}],
                "nextPageToken": "tok-p2"
            }),
        })
        .mount(&server)
        .await;

    // ALL Mail returns the same m1 (testing cross-mailbox deduplication within one pass).
    Mock::given(method("GET"))
        .and(path("/messages"))
        .respond_with(OrderResponder {
            tag: "list-all",
            order: order.clone(),
            body: json!({
                "messages": [{"id": "m1", "threadId": "t1"}],
                "nextPageToken": "more-all"
            }),
        })
        .mount(&server)
        .await;

    let m1_hits = Arc::new(AtomicUsize::new(0));
    let m1_hits_clone = m1_hits.clone();
    struct CountingMeta {
        hits: Arc<AtomicUsize>,
        body: Value,
    }
    impl Respond for CountingMeta {
        fn respond(&self, _req: &Request) -> ResponseTemplate {
            self.hits.fetch_add(1, Ordering::SeqCst);
            ResponseTemplate::new(200).set_body_json(self.body.clone())
        }
    }

    Mock::given(method("GET"))
        .and(path("/messages/m1"))
        .respond_with(CountingMeta {
            hits: m1_hits_clone,
            body: gmail_msg_json(
                "m1",
                "t1",
                &["INBOX", "UNREAD"],
                1_796_395_200_000,
                "Sam Okafor <sam@oakline.example>",
                "First",
                "Hi",
                "text/plain",
                None,
            ),
        })
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/messages/m2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(gmail_msg_json(
            "m2",
            "t2",
            &["INBOX"],
            1_796_395_100_000,
            "Theo Marsh <theo@fernhill.example>",
            "Second",
            "Hello",
            "text/plain",
            None,
        )))
        .mount(&server)
        .await;

    let inbox = mailbox("INBOX", "Inbox", MailboxRole::Inbox);
    let all = mailbox(ALL_MAIL_REMOTE, "All Mail", MailboxRole::Archive);
    let reqs = vec![
        DeltaRequest {
            mailbox: inbox,
            state: Default::default(),
            lowest_uid: None,
            token: None,
            oldest_date: None,
            oldest_remote_id: None,
        },
        DeltaRequest { mailbox: all, state: Default::default(), lowest_uid: None, token: None, oldest_date: None, oldest_remote_id: None },
    ];

    // Window = 1 on ALL stops with nextPageToken; window = 5 lets INBOX page through both pages.
    let deltas = p.sync_deltas(&reqs, 5).await.unwrap();
    assert_eq!(deltas.len(), 2);

    // Profile MUST happen before any messages.list!
    let calls = order.lock().unwrap().clone();
    assert_eq!(calls[0], "profile", "profile must be fetched before listing: {calls:?}");
    assert_eq!(calls[1], "list-inbox-p1");
    assert_eq!(calls[2], "list-inbox-p2");

    // INBOX completed both pages -> backfill_done = true, token = earlier historyId "50000".
    assert_eq!(deltas[0].mode, SyncMode::Full);
    assert_eq!(deltas[0].token.as_deref(), Some("50000"));
    assert_eq!(deltas[0].backfill_done, Some(true));
    assert_eq!(deltas[0].messages.len(), 2);
    assert_eq!(deltas[0].messages[0].id.as_str(), "acc/gmail/INBOX/m1");
    assert_eq!(deltas[0].messages[1].id.as_str(), "acc/gmail/INBOX/m2");

    // ALL stopped with nextPageToken="more-all" (mock always returned it on p1, then hit p2 or limit).
    assert_eq!(deltas[1].token.as_deref(), Some("50000"));
    assert_eq!(deltas[1].messages[0].id.as_str(), "acc/gmail/ALL/m1");

    // m1 was only fetched ONCE even though it appeared in both INBOX and ALL.
    assert_eq!(m1_hits.load(Ordering::SeqCst), 1);

    // Also test window == 1 stopping with nextPageToken => backfill_done == Some(false).
    let req_small = DeltaRequest {
        mailbox: mailbox("INBOX", "Inbox", MailboxRole::Inbox),
        state: Default::default(),
        lowest_uid: None,
        token: None,
        oldest_date: None,
        oldest_remote_id: None,
    };
    let small = p.sync_deltas(&[req_small], 1).await.unwrap().remove(0);
    assert_eq!(small.messages.len(), 1);
    assert_eq!(small.backfill_done, Some(false));
    assert_eq!(small.token.as_deref(), Some("50000"));
}

#[tokio::test]
async fn history_buckets_added_labels_flag_flips_deleted_paging_and_store_roundtrip() {
    let (server, p, _) = setup().await;

    // Seed an in-memory store with INBOX, SENT, ALL, and user label Projects (Label_1).
    let account = Account {
        id: AccountId::new("acc"),
        provider: ProviderKind::Gmail,
        email: "alex@northwind.example".into(),
        display_name: None,
        color: 0,
        imap: None,
        aliases: vec![],
        parent: None,
        send_mode: Default::default(),
    };
    let inbox = mailbox("INBOX", "Inbox", MailboxRole::Inbox);
    let sent = mailbox("SENT", "Sent", MailboxRole::Sent);
    let all = mailbox(ALL_MAIL_REMOTE, "All Mail", MailboxRole::Archive);
    let projects = mailbox("Label_1", "Projects", MailboxRole::Other);

    let mut store = pm_store::Store::open_in_memory().unwrap();
    store.upsert_account(&account).unwrap();
    for mb in [&inbox, &sent, &all, &projects] {
        store.upsert_mailbox(mb).unwrap();
    }

    // Seed initial messages m1 (unread), m2 (same gthr:t1 thread as m1), m3 (will be deleted).
    let seed = |mb: &Mailbox, id: &str, thr: &str, seen: bool, flagged: bool| MessageMeta {
        id: message_id(&account.id, &mb.remote_name, id),
        account: account.id.clone(),
        mailbox: mb.id.clone(),
        uid: 0,
        remote_id: Some(id.into()),
        message_id: Some(format!("{id}@lakeside.example")),
        in_reply_to: None,
        references: vec![],
        thread: thread_id(thr),
        from: Some(Address::new(Some("Mira Santos"), "mira@lakeside.example")),
        to: vec![Address::new(None, "alex@northwind.example")],
        cc: vec![],
        subject: format!("Subject {id}"),
        snippet: "Initial".into(),
        date: 1_796_395_000,
        flags: Flags { seen, flagged, ..Flags::default() },
        size: 512,
        has_attachments: false,
    };
    let mut initial_inbox =
        vec![seed(&inbox, "m1", "t1", false, false), seed(&inbox, "m2", "t1", true, false), seed(&inbox, "m3", "t3", true, false)];
    let mut initial_all =
        vec![seed(&all, "m1", "t1", false, false), seed(&all, "m2", "t1", true, false), seed(&all, "m3", "t3", true, false)];
    store.upsert_messages(&mut initial_inbox).unwrap();
    store.upsert_messages(&mut initial_all).unwrap();
    // Verify pm_store preserved Gmail's gthr: thread id.
    assert_eq!(initial_inbox[0].thread.as_str(), "gthr:t1");
    assert_eq!(initial_inbox[1].thread.as_str(), "gthr:t1");

    // Set distinct tokens to verify numeric min("999", "1005", "1000", "1002") == "999" (not "1000").
    store.set_sync_token(&inbox.id, Some("999")).unwrap();
    store.set_sync_token(&sent.id, Some("1005")).unwrap();
    store.set_sync_token(&all.id, Some("1000")).unwrap();
    store.set_sync_token(&projects.id, Some("1002")).unwrap();

    // History page 2 (must match startHistoryId=999 & pageToken=hp2).
    Mock::given(method("GET"))
        .and(path("/history"))
        .and(query_param("startHistoryId", "999"))
        .and(query_param("pageToken", "hp2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "historyId": "1050",
            "history": [
                {
                    "id": "1020",
                    "labelsRemoved": [
                        {"message": {"id": "m1", "labelIds": ["INBOX", "Label_1", "STARRED"]}, "labelIds": ["UNREAD"]}
                    ],
                    "labelsAdded": [
                        {"message": {"id": "m1", "labelIds": ["INBOX", "Label_1", "STARRED"]}, "labelIds": ["STARRED"]}
                    ]
                },
                {
                    "id": "1030",
                    "messagesDeleted": [
                        {"message": {"id": "m3"}}
                    ]
                }
            ]
        })))
        .mount(&server)
        .await;

    // History page 1 (startHistoryId=999).
    Mock::given(method("GET"))
        .and(path("/history"))
        .and(query_param("startHistoryId", "999"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "historyId": "1050",
            "nextPageToken": "hp2",
            "history": [
                {
                    "id": "1001",
                    "messagesAdded": [
                        {"message": {"id": "m4", "labelIds": ["INBOX", "UNREAD"]}}
                    ]
                },
                {
                    "id": "1005",
                    "labelsAdded": [
                        {"message": {"id": "m1", "labelIds": ["INBOX", "Label_1", "UNREAD"]}, "labelIds": ["Label_1"]}
                    ]
                },
                {
                    "id": "1010",
                    "labelsRemoved": [
                        {"message": {"id": "m2", "labelIds": []}, "labelIds": ["INBOX"]}
                    ]
                }
            ]
        })))
        .mount(&server)
        .await;

    let m1_fetches = Arc::new(AtomicUsize::new(0));
    let m4_fetches = Arc::new(AtomicUsize::new(0));
    struct CountMeta {
        hits: Arc<AtomicUsize>,
        body: Value,
    }
    impl Respond for CountMeta {
        fn respond(&self, _req: &Request) -> ResponseTemplate {
            self.hits.fetch_add(1, Ordering::SeqCst);
            ResponseTemplate::new(200).set_body_json(self.body.clone())
        }
    }

    Mock::given(method("GET"))
        .and(path("/messages/m1"))
        .respond_with(CountMeta {
            hits: m1_fetches.clone(),
            body: gmail_msg_json(
                "m1",
                "t1",
                &["INBOX", "Label_1", "STARRED"],
                1_796_395_000_000,
                "Mira Santos <mira@lakeside.example>",
                "Subject m1",
                "Updated m1",
                "text/plain",
                None,
            ),
        })
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/messages/m4"))
        .respond_with(CountMeta {
            hits: m4_fetches.clone(),
            body: gmail_msg_json(
                "m4",
                "t4",
                &["INBOX", "UNREAD"],
                1_796_396_000_000,
                "Nina Okoro <nina@brightwater.example>",
                "New arrival",
                "Fresh message",
                "text/plain",
                None,
            ),
        })
        .mount(&server)
        .await;

    let reqs: Vec<DeltaRequest> =
        [&inbox, &sent, &all, &projects].into_iter().map(|mb| crate::delta_request(&store, mb).unwrap()).collect();
    let deltas = p.sync_deltas(&reqs, 200).await.unwrap();
    assert_eq!(deltas.len(), 4);

    // Every delta carries Token mode and the latest historyId.
    for d in &deltas {
        assert_eq!(d.mode, SyncMode::Token);
        assert_eq!(d.token.as_deref(), Some("1050"));
    }

    // m1 and m4 were each fetched ONCE despite touching multiple synced mailboxes.
    assert_eq!(m1_fetches.load(Ordering::SeqCst), 1);
    assert_eq!(m4_fetches.load(Ordering::SeqCst), 1);

    // Apply all deltas to the store and verify end state.
    for (mb, d) in [&inbox, &sent, &all, &projects].into_iter().zip(deltas) {
        crate::store_delta(&mut store, mb, d).unwrap();
        assert_eq!(store.sync_token(&mb.id).unwrap().as_deref(), Some("1050"));
    }

    let inbox_items = store.list(&pm_store::ListFilter::Mailbox(inbox.id.clone()), 50).unwrap();
    let inbox_ids: Vec<&str> = inbox_items.iter().map(|i| i.meta.remote_id.as_deref().unwrap()).collect();
    assert!(inbox_ids.contains(&"m1"), "m1 stays in inbox: {inbox_ids:?}");
    assert!(inbox_ids.contains(&"m4"), "m4 added to inbox: {inbox_ids:?}");
    assert!(!inbox_ids.contains(&"m2"), "m2 archived out of inbox: {inbox_ids:?}");
    assert!(!inbox_ids.contains(&"m3"), "m3 deleted from inbox: {inbox_ids:?}");

    let m1_inbox = inbox_items.iter().find(|i| i.meta.remote_id.as_deref() == Some("m1")).unwrap();
    assert!(m1_inbox.meta.flags.seen && m1_inbox.meta.flags.flagged, "m1 flags updated in INBOX");

    let all_items = store.list(&pm_store::ListFilter::Mailbox(all.id.clone()), 50).unwrap();
    let all_ids: Vec<&str> = all_items.iter().map(|i| i.meta.remote_id.as_deref().unwrap()).collect();
    assert!(all_ids.contains(&"m1") && all_ids.contains(&"m2") && all_ids.contains(&"m4"));
    assert!(!all_ids.contains(&"m3"), "m3 deleted from ALL");
    let m1_all = all_items.iter().find(|i| i.meta.remote_id.as_deref() == Some("m1")).unwrap();
    assert!(m1_all.meta.flags.seen && m1_all.meta.flags.flagged, "m1 flags updated in ALL too");

    let proj_items = store.list(&pm_store::ListFilter::Mailbox(projects.id.clone()), 50).unwrap();
    assert_eq!(proj_items.len(), 1);
    assert_eq!(proj_items[0].meta.id.as_str(), "acc/gmail/Label_1/m1");
    assert!(proj_items[0].meta.flags.seen && proj_items[0].meta.flags.flagged);

    // Quiet poll (no history records): returns empty deltas with updated token and 0 message fetches.
    Mock::given(method("GET"))
        .and(path("/history"))
        .and(query_param("startHistoryId", "1050"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"historyId": "1055"})))
        .mount(&server)
        .await;
    let quiet_reqs: Vec<DeltaRequest> = [&inbox, &all].into_iter().map(|mb| crate::delta_request(&store, mb).unwrap()).collect();
    let quiet_deltas = p.sync_deltas(&quiet_reqs, 200).await.unwrap();
    assert_eq!(quiet_deltas.len(), 2);
    for d in &quiet_deltas {
        assert!(d.is_empty(), "quiet poll delta must be empty");
        assert_eq!(d.mode, SyncMode::Token);
        assert_eq!(d.token.as_deref(), Some("1055"));
    }
    assert_eq!(m1_fetches.load(Ordering::SeqCst), 1);
    assert_eq!(m4_fetches.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn trash_and_untrash_in_same_history_pass_restores_all_mail_and_draft_flags() {
    let (server, p, _) = setup().await;
    Mock::given(method("GET"))
        .and(path("/history"))
        .and(query_param("startHistoryId", "200"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "historyId": "210",
            "history": [
                {
                    "id": "201",
                    "labelsAdded": [{"message": {"id": "d1", "labelIds": ["TRASH", "DRAFT"]}, "labelIds": ["TRASH"]}]
                },
                {
                    "id": "202",
                    "labelsRemoved": [{"message": {"id": "d1", "labelIds": ["DRAFT"]}, "labelIds": ["TRASH"]}]
                }
            ]
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/messages/d1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(gmail_msg_json(
            "d1",
            "td1",
            &["DRAFT"],
            1_796_395_500_000,
            "Alex Rivera <alex@northwind.example>",
            "Work in progress",
            "Draft body",
            "multipart/alternative; boundary=\"alt\"",
            None,
        )))
        .mount(&server)
        .await;

    let all = mailbox(ALL_MAIL_REMOTE, "All Mail", MailboxRole::Archive);
    let trash = mailbox("TRASH", "Trash", MailboxRole::Trash);
    let reqs = vec![
        DeltaRequest {
            mailbox: all,
            state: Default::default(),
            lowest_uid: None,
            token: Some("200".into()),
            oldest_date: None,
            oldest_remote_id: None,
        },
        DeltaRequest {
            mailbox: trash,
            state: Default::default(),
            lowest_uid: None,
            token: Some("200".into()),
            oldest_date: None,
            oldest_remote_id: None,
        },
    ];
    let deltas = p.sync_deltas(&reqs, 100).await.unwrap();
    // ALL should have d1 restored (not removed!), with draft=true, seen=true, has_attachments=false.
    assert!(deltas[0].removed_ids.is_empty(), "ALL must not remove restored message: {:?}", deltas[0].removed_ids);
    assert_eq!(deltas[0].messages.len(), 1);
    assert!(deltas[0].messages[0].flags.draft);
    assert!(deltas[0].messages[0].flags.seen);
    assert!(!deltas[0].messages[0].has_attachments);
    // TRASH should remove d1.
    assert_eq!(deltas[1].removed_ids, vec![message_id(&AccountId::new("acc"), "TRASH", "d1")]);
}

#[tokio::test]
async fn history_404_triggers_full_resync() {
    let (server, p, _) = setup().await;
    Mock::given(method("GET"))
        .and(path("/history"))
        .and(query_param("startHistoryId", "42"))
        .respond_with(ResponseTemplate::new(404).set_body_json(json!({
            "error": {"code": 404, "message": "Requested entity was not found.", "status": "NOT_FOUND"}
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/profile"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "emailAddress": "alex@northwind.example",
            "historyId": "88000"
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/messages"))
        .and(query_param("labelIds", "INBOX"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "messages": [{"id": "fresh1", "threadId": "t-fresh"}]
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/messages/fresh1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(gmail_msg_json(
            "fresh1",
            "t-fresh",
            &["INBOX"],
            1_796_397_000_000,
            "Jordan Lee <jordan@brightwater.example>",
            "After resync",
            "Back online",
            "text/plain",
            None,
        )))
        .mount(&server)
        .await;

    let req = DeltaRequest {
        mailbox: mailbox("INBOX", "Inbox", MailboxRole::Inbox),
        state: Default::default(),
        lowest_uid: None,
        token: Some("42".into()),
        oldest_date: None,
        oldest_remote_id: None,
    };
    let d = p.sync_deltas(&[req], 100).await.unwrap().remove(0);
    assert_eq!(d.mode, SyncMode::Full);
    assert_eq!(d.token.as_deref(), Some("88000"));
    assert_eq!(d.backfill_done, Some(true));
    assert_eq!(d.messages.len(), 1);
    assert_eq!(d.messages[0].id.as_str(), "acc/gmail/INBOX/fresh1");
}

#[tokio::test]
async fn backfill_uses_before_query_and_sets_backfill_done() {
    let (server, p, _) = setup().await;
    Mock::given(method("GET"))
        .and(path("/messages"))
        .and(query_param("labelIds", "INBOX"))
        .and(query_param("q", "before:1764800000"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "messages": [{"id": "old1"}, {"id": "old2"}],
            "nextPageToken": "older-page"
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/messages"))
        .and(query_param("labelIds", "INBOX"))
        .and(query_param("q", "before:1764700000"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "messages": [{"id": "old3"}]
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/messages"))
        .and(query_param("q", "before:1764600000"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "messages": []
        })))
        .mount(&server)
        .await;

    for id in ["old1", "old2", "old3"] {
        Mock::given(method("GET"))
            .and(path(format!("/messages/{id}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(gmail_msg_json(
                id,
                "t-old",
                &["INBOX"],
                1_764_700_000_000,
                "Sam Okafor <sam@oakline.example>",
                "Older mail",
                "History",
                "text/plain",
                None,
            )))
            .mount(&server)
            .await;
    }

    let inbox = mailbox("INBOX", "Inbox", MailboxRole::Inbox);
    let r1 = DeltaRequest {
        mailbox: inbox.clone(),
        state: Default::default(),
        lowest_uid: None,
        token: Some("900".into()),
        oldest_date: Some(1_764_800_000),
        oldest_remote_id: None,
    };
    let d1 = p.backfill(&r1, 2).await.unwrap();
    assert_eq!(d1.messages.len(), 2);
    assert_eq!(d1.backfill_done, Some(false));
    assert!(d1.token.is_none(), "backfill must not overwrite historyId token");

    let r2 = DeltaRequest { oldest_date: Some(1_764_700_000), ..r1 };
    let d2 = p.backfill(&r2, 2).await.unwrap();
    assert_eq!(d2.messages.len(), 1);
    assert_eq!(d2.backfill_done, Some(true));
    assert!(d2.token.is_none());

    // ALL archive mailbox backfill omits labelIds.
    let all_req = DeltaRequest {
        mailbox: mailbox(ALL_MAIL_REMOTE, "All Mail", MailboxRole::Archive),
        state: Default::default(),
        lowest_uid: None,
        token: Some("900".into()),
        oldest_date: Some(1_764_600_000),
        oldest_remote_id: None,
    };
    let d3 = p.backfill(&all_req, 50).await.unwrap();
    assert!(d3.messages.is_empty());
    assert_eq!(d3.backfill_done, Some(true));
}

#[tokio::test]
async fn fetch_raw_decodes_base64url_no_padding_and_drives_default_attachment_parsing() {
    let (server, p, _) = setup().await;
    // Include bytes (0xfb, 0xff, 0xfe) so the base64url encoding contains both `-` and `_`.
    let mut raw_eml = concat!(
        "From: Jordan Lee <jordan@brightwater.example>\r\n",
        "To: Alex Rivera <alex@northwind.example>\r\n",
        "Subject: Contract PDF\r\n",
        "Authentication-Results: mx.google.com; spf=pass; dkim=pass; dmarc=pass\r\n",
        "MIME-Version: 1.0\r\n",
        "Content-Type: multipart/mixed; boundary=\"bnd\"\r\n",
        "\r\n",
        "--bnd\r\n",
        "Content-Type: text/plain; charset=utf-8\r\n",
        "\r\n",
        "Please find the signed draft attached.\r\n",
        "--bnd\r\n",
        "Content-Type: application/pdf; name=\"contract.pdf\"\r\n",
        "Content-Disposition: attachment; filename=\"contract.pdf\"\r\n",
        "Content-Transfer-Encoding: base64\r\n",
        "\r\n",
        "JVBERi0xLjc=\r\n",
        "--bnd--\r\n"
    )
    .as_bytes()
    .to_vec();
    // Append a harmless trailing epilogue comment with non-ASCII bytes so base64url emits `-` and `_`.
    raw_eml.extend_from_slice(&[0xfb, 0xff, 0xfe, b'\r', b'\n']);
    let encoded = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(&raw_eml);
    assert!(!encoded.ends_with('='), "no padding");
    assert!(encoded.contains('-') && encoded.contains('_'), "must exercise URL-safe alphabet: {encoded}");

    Mock::given(method("GET"))
        .and(path("/messages/raw1"))
        .and(query_param("format", "raw"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "raw1", "raw": encoded})))
        .mount(&server)
        .await;

    let msg = MessageMeta {
        id: message_id(&AccountId::new("acc"), "INBOX", "raw1"),
        account: AccountId::new("acc"),
        mailbox: MailboxId::for_remote(&AccountId::new("acc"), "INBOX"),
        uid: 0,
        remote_id: Some("raw1".into()),
        message_id: None,
        in_reply_to: None,
        references: vec![],
        thread: thread_id("t-raw"),
        from: None,
        to: vec![],
        cc: vec![],
        subject: String::new(),
        snippet: String::new(),
        date: 0,
        flags: Flags::default(),
        size: 0,
        has_attachments: true,
    };

    let decoded = p.fetch_raw(&msg).await.unwrap();
    assert_eq!(decoded, raw_eml);

    // Default trait methods parse attachments & bytes straight from fetch_raw.
    let atts = p.fetch_attachments(&msg).await.unwrap();
    assert_eq!(atts.len(), 1);
    assert_eq!(atts[0].filename, "contract.pdf");
    let att_bytes = p.fetch_attachment(&msg, &atts[0]).await.unwrap();
    assert_eq!(att_bytes, b"%PDF-1.7");
    let auth = crate::parse::auth_results(&decoded).unwrap();
    assert_eq!(auth.badge(), Some(("SPF · DKIM pass".into(), pm_core::AuthTone::Pass)));
}

#[tokio::test]
async fn rate_limiter_retries_429_and_403_user_rate_limit_and_gives_up_as_rate_limited() {
    let (server, p, _) = setup().await;

    struct FailThenOk {
        hits: Arc<AtomicUsize>,
        fail_count: usize,
        fail_resp: Box<dyn Fn() -> ResponseTemplate + Send + Sync>,
        ok_body: Value,
    }
    impl Respond for FailThenOk {
        fn respond(&self, _req: &Request) -> ResponseTemplate {
            let n = self.hits.fetch_add(1, Ordering::SeqCst);
            if n < self.fail_count { (self.fail_resp)() } else { ResponseTemplate::new(200).set_body_json(self.ok_body.clone()) }
        }
    }

    // 1. 429 once (with Retry-After: 1), then success.
    let h1 = Arc::new(AtomicUsize::new(0));
    Mock::given(method("GET"))
        .and(path("/labels"))
        .respond_with(FailThenOk {
            hits: h1.clone(),
            fail_count: 1,
            fail_resp: Box::new(|| {
                ResponseTemplate::new(429)
                    .insert_header("retry-after", "1")
                    .set_body_json(json!({"error": {"code": 429, "message": "Too Many Requests"}}))
            }),
            ok_body: json!({"labels": [{"id": "INBOX", "name": "INBOX", "type": "system"}]}),
        })
        .mount(&server)
        .await;
    let boxes = p.list_mailboxes().await.unwrap();
    assert!(boxes.iter().any(|m| m.remote_name == "INBOX"));
    assert_eq!(h1.load(Ordering::SeqCst), 2);

    // 2. 403 userRateLimitExceeded once, then success.
    let h2 = Arc::new(AtomicUsize::new(0));
    Mock::given(method("GET"))
        .and(path("/profile"))
        .respond_with(FailThenOk {
            hits: h2.clone(),
            fail_count: 1,
            fail_resp: Box::new(|| {
                ResponseTemplate::new(403).set_body_json(json!({
                    "error": {
                        "code": 403,
                        "message": "User-rate limit exceeded",
                        "status": "PERMISSION_DENIED",
                        "errors": [{"domain": "usageLimits", "reason": "userRateLimitExceeded", "message": "User-rate limit exceeded"}]
                    }
                }))
            }),
            ok_body: json!({"emailAddress": "alex@northwind.example", "historyId": "77"}),
        })
        .mount(&server)
        .await;
    p.verify().await.unwrap();
    assert_eq!(h2.load(Ordering::SeqCst), 2);

    // 3. Persistent 403 rateLimitExceeded gives up after 3 tries with Error::RateLimited.
    let h3 = Arc::new(AtomicUsize::new(0));
    Mock::given(method("GET"))
        .and(path("/messages"))
        .respond_with(FailThenOk {
            hits: h3.clone(),
            fail_count: 10,
            fail_resp: Box::new(|| {
                ResponseTemplate::new(403).insert_header("retry-after", "45").set_body_json(json!({
                    "error": {
                        "code": 403,
                        "message": "Rate limit exceeded",
                        "errors": [{"domain": "usageLimits", "reason": "rateLimitExceeded"}]
                    }
                }))
            }),
            ok_body: json!({}),
        })
        .mount(&server)
        .await;

    let err = p.fetch_recent(&mailbox("INBOX", "Inbox", MailboxRole::Inbox), 10).await.unwrap_err();
    assert_eq!(h3.load(Ordering::SeqCst), 3, "should give up after 3 tries");
    assert!(err.is_transient());
    match &err {
        Error::RateLimited { provider, host, retry_after_secs, .. } => {
            assert_eq!(provider, "Gmail");
            assert_eq!(host, "gmail.googleapis.com");
            assert_eq!(*retry_after_secs, 45);
        }
        other => panic!("expected RateLimited, got {other:?}"),
    }
    assert!(matches!(err.classify(), ErrorKind::RateLimited { retry_after_secs: 45, .. }));

    // 4. Retry-After > 64 s returns RateLimited immediately without sleeping for minutes.
    let h4 = Arc::new(AtomicUsize::new(0));
    Mock::given(method("GET"))
        .and(path("/messages/long-ra"))
        .respond_with(FailThenOk {
            hits: h4.clone(),
            fail_count: 10,
            fail_resp: Box::new(|| ResponseTemplate::new(429).insert_header("retry-after", "120")),
            ok_body: json!({}),
        })
        .mount(&server)
        .await;
    let stub = MessageMeta {
        id: message_id(&AccountId::new("acc"), "INBOX", "long-ra"),
        account: AccountId::new("acc"),
        mailbox: MailboxId::for_remote(&AccountId::new("acc"), "INBOX"),
        uid: 0,
        remote_id: Some("long-ra".into()),
        message_id: None,
        in_reply_to: None,
        references: vec![],
        thread: thread_id("t"),
        from: None,
        to: vec![],
        cc: vec![],
        subject: String::new(),
        snippet: String::new(),
        date: 0,
        flags: Flags::default(),
        size: 0,
        has_attachments: false,
    };
    let err_long = p.fetch_raw(&stub).await.unwrap_err();
    assert_eq!(h4.load(Ordering::SeqCst), 1);
    assert!(matches!(err_long, Error::RateLimited { retry_after_secs: 120, .. }));
}

#[tokio::test(start_paused = true)]
async fn quota_limiter_enforces_priority_pacing_and_cancellation_safety() {
    // 100-unit capacity, 100 units/s refill.
    let limiter = Arc::new(QuotaLimiter::new(100.0, 100.0));
    // Drain the bucket completely.
    limiter.take_with_priority(Priority::High, 100).await;

    let order = Arc::new(Mutex::new(Vec::<&'static str>::new()));

    // Spawn Background first, then Normal, then High, plus a High waiter we will cancel.
    let l_bg = limiter.clone();
    let o_bg = order.clone();
    let t_bg = tokio::spawn(async move {
        l_bg.take_with_priority(Priority::Background, 50).await;
        o_bg.lock().unwrap().push("bg");
    });

    let l_norm = limiter.clone();
    let o_norm = order.clone();
    let t_norm = tokio::spawn(async move {
        l_norm.take_with_priority(Priority::Normal, 50).await;
        o_norm.lock().unwrap().push("normal");
    });

    let l_hi = limiter.clone();
    let o_hi = order.clone();
    let t_hi = tokio::spawn(async move {
        l_hi.take_with_priority(Priority::High, 50).await;
        o_hi.lock().unwrap().push("high");
    });

    let l_cancel = limiter.clone();
    let t_cancel = tokio::spawn(async move {
        l_cancel.take_with_priority(Priority::High, 100).await;
    });

    // Yield so all four tasks register in the priority queue.
    for _ in 0..8 {
        tokio::task::yield_now().await;
    }
    // Cancel the extra High waiter: dropping it must not stall the remaining tasks.
    t_cancel.abort();
    let _ = t_cancel.await;

    t_hi.await.unwrap();
    t_norm.await.unwrap();
    t_bg.await.unwrap();

    assert_eq!(*order.lock().unwrap(), vec!["high", "normal", "bg"]);

    // Verify default Gmail bucket stays well under 6,000 units in any 60 s window.
    let def = QuotaLimiter::gmail_default();
    let st = def.state.lock().unwrap();
    assert!((st.rate_per_sec * 60.0 - 4800.0).abs() < f64::EPSILON);
    assert!(st.capacity + st.rate_per_sec * 60.0 < 6000.0);
}

#[test]
fn backoff_schedule_doubles_to_64s_with_jitter_and_honors_retry_after() {
    assert_eq!(rate_limit_backoff(0, None, 0.5), Duration::from_secs(1));
    assert_eq!(rate_limit_backoff(1, None, 0.5), Duration::from_secs(2));
    assert_eq!(rate_limit_backoff(2, None, 0.5), Duration::from_secs(4));
    assert_eq!(rate_limit_backoff(3, None, 0.5), Duration::from_secs(8));
    assert_eq!(rate_limit_backoff(6, None, 0.5), Duration::from_secs(64));
    assert_eq!(rate_limit_backoff(10, None, 1.0), Duration::from_secs(64));
    assert!(rate_limit_backoff(2, None, 0.0) < Duration::from_secs(4));
    assert!(rate_limit_backoff(2, None, 1.0) > Duration::from_secs(4));
    assert_eq!(rate_limit_backoff(0, Some(17), 0.0), Duration::from_secs(17));
    assert_eq!(rate_limit_backoff(0, Some(120), 0.0), Duration::from_secs(64));
}

#[tokio::test]
async fn mail_service_not_enabled_and_auth_and_scope_and_5xx_errors() {
    let (server, p, _) = setup().await;
    assert!(!p.schedules(), "Rule 4: Gmail has no deferred send");

    // 1. Mail service not enabled (400 failedPrecondition).
    Mock::given(method("GET"))
        .and(path("/profile"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({
            "error": {
                "code": 400,
                "message": "Mail service not enabled",
                "status": "FAILED_PRECONDITION",
                "errors": [{"domain": "global", "reason": "failedPrecondition", "message": "Mail service not enabled"}]
            }
        })))
        .mount(&server)
        .await;
    let err = p.verify().await.unwrap_err();
    assert_eq!(err.to_string(), "This Google account has no Gmail mailbox");
    assert!(!err.is_transient());

    // 2. 403 ACCESS_TOKEN_SCOPE_INSUFFICIENT (in details) -> clear permission error.
    Mock::given(method("GET"))
        .and(path("/labels"))
        .respond_with(ResponseTemplate::new(403).set_body_json(json!({
            "error": {
                "code": 403,
                "message": "Request had insufficient authentication scopes.",
                "status": "PERMISSION_DENIED",
                "details": [{"@type": "type.googleapis.com/google.rpc.ErrorInfo", "reason": "ACCESS_TOKEN_SCOPE_INSUFFICIENT"}]
            }
        })))
        .mount(&server)
        .await;
    let scope_err = p.list_mailboxes().await.unwrap_err();
    assert_eq!(scope_err.to_string(), "Penmail needs permission to read, organise and send your Gmail");
    assert!(!scope_err.is_transient());

    // 3. 500 / backendError is transient.
    Mock::given(method("GET"))
        .and(path("/messages"))
        .respond_with(ResponseTemplate::new(503).set_body_json(json!({
            "error": {
                "code": 503,
                "message": "Backend Error",
                "errors": [{"domain": "global", "reason": "backendError"}]
            }
        })))
        .mount(&server)
        .await;
    let transient = p.fetch_recent(&mailbox("INBOX", "Inbox", MailboxRole::Inbox), 5).await.unwrap_err();
    assert!(transient.is_transient(), "503 backendError must be transient: {transient}");
}

#[tokio::test]
async fn unauthorized_401_refreshes_token_once_then_returns_login() {
    let server = MockServer::start().await;
    let base = server.uri();

    let token_hits = Arc::new(AtomicUsize::new(0));
    struct RotatingToken(Arc<AtomicUsize>);
    impl Respond for RotatingToken {
        fn respond(&self, _req: &Request) -> ResponseTemplate {
            let n = self.0.fetch_add(1, Ordering::SeqCst);
            ResponseTemplate::new(200).set_body_json(json!({
                "access_token": format!("ya29.tok-{n}"),
                "expires_in": 3600,
                "scope": oauth::SCOPES
            }))
        }
    }
    Mock::given(method("POST")).and(path("/token")).respond_with(RotatingToken(token_hits.clone())).mount(&server).await;

    // First bearer ya29.tok-0 gets 401; refreshed ya29.tok-1 succeeds.
    Mock::given(method("GET"))
        .and(path("/profile"))
        .and(header("authorization", "Bearer ya29.tok-0"))
        .respond_with(ResponseTemplate::new(401).set_body_json(json!({"error": {"code": 401, "message": "Invalid Credentials"}})))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/profile"))
        .and(header("authorization", "Bearer ya29.tok-1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"emailAddress": "alex@northwind.example", "historyId": "10"})))
        .mount(&server)
        .await;

    // /labels always returns 401 -> after one refresh, returns Error::Login.
    Mock::given(method("GET"))
        .and(path("/labels"))
        .respond_with(ResponseTemplate::new(401).set_body_json(json!({"error": {"code": 401, "message": "Invalid Credentials"}})))
        .mount(&server)
        .await;

    let secrets: Shared = Arc::new(Memory::new());
    secrets.set("svc", "alex@northwind.example", b"1//rt", Scope::Device).unwrap();
    let http = reqwest::Client::new();
    let tokens = oauth::TokenSource::google(
        http.clone(),
        format!("{base}/token"),
        test_client(),
        secrets,
        "svc".into(),
        "alex@northwind.example".into(),
    );
    let p = GmailProvider::new(AccountId::new("acc"), tokens, http).with_base(base).with_backoff_scale(0.0);

    p.verify().await.unwrap();
    assert_eq!(token_hits.load(Ordering::SeqCst), 2);

    let err = p.list_mailboxes().await.unwrap_err();
    match err {
        Error::Login(msg) => assert_eq!(msg, "Google needs you to sign in again"),
        other => panic!("expected Error::Login, got {other:?}"),
    }
}

#[tokio::test]
async fn metadata_fetches_respect_bounded_concurrency_of_four() {
    let (server, p, _) = setup().await;
    let ids: Vec<Value> = (1..=10).map(|i| json!({"id": format!("m{i}"), "threadId": format!("t{i}")})).collect();
    Mock::given(method("GET"))
        .and(path("/messages"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"messages": ids})))
        .mount(&server)
        .await;

    let in_flight = Arc::new(AtomicUsize::new(0));
    let max_seen = Arc::new(AtomicUsize::new(0));

    struct ConcurrencyProbe {
        in_flight: Arc<AtomicUsize>,
        max_seen: Arc<AtomicUsize>,
    }
    impl Respond for ConcurrencyProbe {
        fn respond(&self, req: &Request) -> ResponseTemplate {
            let cur = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
            self.max_seen.fetch_max(cur, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(15));
            self.in_flight.fetch_sub(1, Ordering::SeqCst);
            let id = req.url.path().rsplit('/').next().unwrap_or("m");
            ResponseTemplate::new(200).set_body_json(gmail_msg_json(
                id,
                "t",
                &["INBOX"],
                1_796_395_000_000,
                "Sam Okafor <sam@oakline.example>",
                "Item",
                "Body",
                "text/plain",
                None,
            ))
        }
    }

    for i in 1..=10 {
        Mock::given(method("GET"))
            .and(path(format!("/messages/m{i}")))
            .respond_with(ConcurrencyProbe { in_flight: in_flight.clone(), max_seen: max_seen.clone() })
            .mount(&server)
            .await;
    }

    let batch = p.fetch_recent(&mailbox("INBOX", "Inbox", MailboxRole::Inbox), 10).await.unwrap();
    assert_eq!(batch.messages.len(), 10);
    // Order from messages.list is preserved by buffered(4).
    assert_eq!(batch.messages[0].remote_id.as_deref(), Some("m1"));
    assert_eq!(batch.messages[9].remote_id.as_deref(), Some("m10"));
    assert!(max_seen.load(Ordering::SeqCst) <= METADATA_CONCURRENCY, "max in-flight {} exceeded 4", max_seen.load(Ordering::SeqCst));
}

#[tokio::test]
async fn no_subject_address_snippet_or_query_leaks_through_any_error_path() {
    let (server, p, _) = setup().await;
    let canary_subject = "QuarterlyMergerCanary94821";
    let canary_email = "canary-mailbox@secret-firm.example";
    let canary_snippet = "ConfidentialWireTransfer7731";
    let canary_query = "before:1764800999";

    let leaky_json = |code: u16, reason: &str, status: &str| {
        ResponseTemplate::new(code).set_body_json(json!({
            "error": {
                "code": code,
                "status": status,
                "message": format!("Failed for {canary_email} subject={canary_subject} snippet={canary_snippet} q={canary_query}"),
                "errors": [{
                    "domain": "global",
                    "reason": reason,
                    "message": format!("Echo {canary_email} {canary_subject} {canary_snippet} {canary_query}")
                }]
            }
        }))
    };

    // 1. 400 echoing canaries.
    Mock::given(method("GET"))
        .and(path("/profile"))
        .respond_with(leaky_json(400, "invalidArgument", "INVALID_ARGUMENT"))
        .mount(&server)
        .await;
    // 2. 403 insufficientPermissions echoing canaries.
    Mock::given(method("GET"))
        .and(path("/labels"))
        .respond_with(leaky_json(403, "insufficientPermissions", "PERMISSION_DENIED"))
        .mount(&server)
        .await;
    // 3. 403 userRateLimitExceeded giving up with canaries.
    Mock::given(method("GET"))
        .and(path("/messages"))
        .and(query_param("labelIds", "INBOX"))
        .respond_with(leaky_json(403, "userRateLimitExceeded", "PERMISSION_DENIED"))
        .mount(&server)
        .await;
    // 4. 404 on fetch_raw echoing canaries.
    Mock::given(method("GET")).and(path("/messages/e404")).respond_with(leaky_json(404, "notFound", "NOT_FOUND")).mount(&server).await;
    // 5. 500 echoing canaries.
    Mock::given(method("GET")).and(path("/messages/e500")).respond_with(leaky_json(500, "backendError", "INTERNAL")).mount(&server).await;
    // 6. Malformed non-JSON 200 containing canaries.
    Mock::given(method("GET"))
        .and(path("/messages/badjson"))
        .respond_with(ResponseTemplate::new(200).set_body_string(format!("<html>{canary_email} {canary_subject} {canary_snippet}</html>")))
        .mount(&server)
        .await;
    // 7. Invalid base64url raw body containing canaries.
    Mock::given(method("GET"))
        .and(path("/messages/badb64"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "badb64",
            "raw": format!("***{canary_email}***{canary_subject}***")
        })))
        .mount(&server)
        .await;
    // 8. 429 echoing canaries.
    Mock::given(method("GET"))
        .and(path("/messages/e429"))
        .respond_with(leaky_json(429, "rateLimitExceeded", "RESOURCE_EXHAUSTED"))
        .mount(&server)
        .await;

    let raw_stub = |id: &str| MessageMeta {
        id: message_id(&AccountId::new("acc"), "INBOX", id),
        account: AccountId::new("acc"),
        mailbox: MailboxId::for_remote(&AccountId::new("acc"), "INBOX"),
        uid: 0,
        remote_id: Some(id.into()),
        message_id: None,
        in_reply_to: None,
        references: vec![],
        thread: thread_id("t"),
        from: Some(Address::new(Some("Canary"), canary_email)),
        to: vec![],
        cc: vec![],
        subject: canary_subject.into(),
        snippet: canary_snippet.into(),
        date: 0,
        flags: Flags::default(),
        size: 0,
        has_attachments: false,
    };

    let mut errors: Vec<Error> = vec![
        p.verify().await.unwrap_err(),
        p.list_mailboxes().await.unwrap_err(),
        p.fetch_recent(&mailbox("INBOX", "Inbox", MailboxRole::Inbox), 5).await.unwrap_err(),
        p.fetch_raw(&raw_stub("e404")).await.unwrap_err(),
        p.fetch_raw(&raw_stub("e500")).await.unwrap_err(),
        p.fetch_raw(&raw_stub("badjson")).await.unwrap_err(),
        p.fetch_raw(&raw_stub("badb64")).await.unwrap_err(),
        p.fetch_raw(&raw_stub("e429")).await.unwrap_err(),
        p.send(&Outgoing {
            from: Address::new(None, canary_email),
            to: vec![Address::new(None, canary_email)],
            cc: vec![],
            bcc: vec![],
            subject: canary_subject.into(),
            text: canary_snippet.into(),
            html: None,
            attachments: vec![],
            in_reply_to: None,
            references: vec![],
            send_at: None,
            provider_thread: None,
            message_id: None,
        })
        .await
        .unwrap_err(),
    ];

    // 9. Network error carrying canary query in URL (verifies reqwest::Error::without_url()).
    let secrets_net: Shared = Arc::new(Memory::new());
    secrets_net.set("svc", "alex@northwind.example", b"1//rt", Scope::Device).unwrap();
    let http_net = reqwest::Client::new();
    let tokens_net = oauth::TokenSource::google(
        http_net.clone(),
        format!("{}/token", server.uri()),
        test_client(),
        secrets_net,
        "svc".into(),
        "alex@northwind.example".into(),
    );
    let p_offline = GmailProvider::new(AccountId::new("acc"), tokens_net, http_net)
        .with_base(format!("http://127.0.0.1:1/{canary_email}/{canary_subject}"))
        .with_backoff_scale(0.0);
    let bf_err = p_offline
        .backfill(
            &DeltaRequest {
                mailbox: mailbox("INBOX", "Inbox", MailboxRole::Inbox),
                state: Default::default(),
                lowest_uid: None,
                token: None,
                oldest_date: Some(1_764_800_999),
                oldest_remote_id: None,
            },
            10,
        )
        .await
        .unwrap_err();
    assert!(bf_err.is_transient(), "network error must be transient: {bf_err}");
    errors.push(bf_err);

    // 10. G3 endpoints (modify, trash, insert, labels, sendAs, drafts, send) echoing canaries.
    Mock::given(method("POST"))
        .and(path("/messages/g3err/modify"))
        .respond_with(leaky_json(400, "invalidArgument", "INVALID_ARGUMENT"))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/messages/g3err/trash"))
        .respond_with(leaky_json(500, "backendError", "INTERNAL"))
        .mount(&server)
        .await;
    Mock::given(method("POST")).and(path("/labels")).respond_with(leaky_json(409, "alreadyExists", "ALREADY_EXISTS")).mount(&server).await;
    Mock::given(method("GET"))
        .and(path("/settings/sendAs"))
        .respond_with(leaky_json(403, "insufficientPermissions", "PERMISSION_DENIED"))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/messages"))
        .and(query_param("uploadType", "multipart"))
        .respond_with(leaky_json(400, "invalidArgument", "INVALID_ARGUMENT"))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/messages/send"))
        .and(query_param("uploadType", "multipart"))
        .respond_with(leaky_json(400, "invalidArgument", "INVALID_ARGUMENT"))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/drafts"))
        .and(query_param("uploadType", "multipart"))
        .respond_with(leaky_json(400, "invalidArgument", "INVALID_ARGUMENT"))
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path("/drafts/dr1"))
        .and(query_param("uploadType", "multipart"))
        .respond_with(leaky_json(500, "backendError", "INTERNAL"))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/drafts/send"))
        .and(query_param("uploadType", "multipart"))
        .respond_with(leaky_json(400, "invalidArgument", "INVALID_ARGUMENT"))
        .mount(&server)
        .await;
    Mock::given(method("DELETE")).and(path("/drafts/dr1")).respond_with(leaky_json(500, "backendError", "INTERNAL")).mount(&server).await;

    let canary_out = Outgoing {
        from: Address::new(Some("Canary"), "alex@northwind.example"),
        to: vec![Address::new(Some("Target"), canary_email)],
        cc: vec![],
        bcc: vec![Address::new(None, "hidden-bcc@secret-firm.example")],
        subject: canary_subject.into(),
        text: canary_snippet.into(),
        html: None,
        attachments: vec![],
        in_reply_to: None,
        references: vec![],
        send_at: None,
        provider_thread: None,
        message_id: None,
    };
    let mut bad_from_out = canary_out.clone();
    bad_from_out.from = Address::new(None, canary_email);

    let g3_ops = [
        gmail_op(1, pm_core::MailAction::Seen { on: true }, "INBOX", "g3err"),
        gmail_op(2, pm_core::MailAction::MoveToRole { role: MailboxRole::Trash }, "INBOX", "g3err"),
    ];
    for r in p.apply(&g3_ops).await {
        errors.push(r.unwrap_err());
    }
    errors.push(p.append_raw("INBOX", format!("Subject: {canary_subject}\r\n\r\n{canary_snippet}").as_bytes(), false).await.unwrap_err());
    errors.push(p.create_label(canary_subject).await.unwrap_err());
    errors.push(p.list_send_as().await.unwrap_err());
    errors.push(p.send(&canary_out).await.unwrap_err());
    errors.push(p.send(&bad_from_out).await.unwrap_err());
    errors.push(p.create_draft(&canary_out).await.unwrap_err());
    errors.push(p.update_draft("dr1", &canary_out).await.unwrap_err());
    errors.push(p.send_draft("dr1", &canary_out).await.unwrap_err());
    errors.push(p.delete_draft("dr1").await.unwrap_err());

    for err in errors {
        let disp = err.to_string();
        let dbg = format!("{err:?}");
        for needle in [canary_subject, canary_email, canary_snippet, canary_query, "GOCSPX-top-secret-value"] {
            assert!(!disp.contains(needle), "leaked `{needle}` in Display: {disp}");
            assert!(!dbg.contains(needle), "leaked `{needle}` in Debug: {dbg}");
        }
    }
}

#[tokio::test]
async fn gmail_fetch_raw_capped_skips_oversized_and_fetches_small() {
    let (server, p, _secrets) = setup().await;
    let small_raw = b"From: mira@lakeside.example\r\nSubject: Small Gmail\r\n\r\nHello Gmail\r\n".to_vec();
    let small_b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(&small_raw);
    Mock::given(method("GET"))
        .and(path("/messages/g-small"))
        .and(query_param("format", "raw"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "g-small", "raw": small_b64 })))
        .expect(1)
        .mount(&server)
        .await;
    // Oversized by sizeEstimate must NEVER hit /messages/g-big.
    Mock::given(method("GET")).and(path("/messages/g-big")).respond_with(ResponseTemplate::new(500)).expect(0).mount(&server).await;

    let mk = |rid: &str, size: u32| MessageMeta {
        id: MessageId::new(format!("acc/gmail/{rid}")),
        account: AccountId::new("acc"),
        mailbox: MailboxId::for_remote(&AccountId::new("acc"), "INBOX"),
        uid: 0,
        remote_id: Some(rid.into()),
        thread: ThreadId::new(rid),
        message_id: None,
        in_reply_to: None,
        references: vec![],
        from: None,
        to: vec![],
        cc: vec![],
        subject: rid.into(),
        snippet: String::new(),
        date: 1_796_395_260,
        flags: Flags::default(),
        size,
        has_attachments: false,
    };
    let m_small = mk("g-small", small_raw.len() as u32);
    let m_big = mk("g-big", 300 * 1024);

    let batch = p.fetch_raw_batch(&[m_small.clone(), m_big.clone()], 256 * 1024, 25 * 1024 * 1024).await;
    assert!(!batch.stopped_early);
    assert_eq!(batch.fetched.len(), 1);
    assert_eq!(batch.fetched[0].0, m_small.id);
    assert_eq!(batch.fetched[0].1, small_raw);
    assert_eq!(batch.oversized.len(), 1);
    assert_eq!(batch.oversized[0].0, m_big.id);
    assert_eq!(batch.oversized[0].1, 300 * 1024);
}

// ───────────────────────────── G3: actions, labels, send, send-as, drafts ─────────────────────────────

fn gmail_op(id: i64, action: pm_core::MailAction, remote_mailbox: &str, gmail_id: &str) -> pm_store::Op {
    let account = AccountId::new("acc");
    let mb = MailboxId::for_remote(&account, remote_mailbox);
    pm_store::Op {
        id,
        message: message_id(&account, remote_mailbox, gmail_id),
        account,
        action,
        mailbox: mb,
        remote_name: remote_mailbox.into(),
        uid: 0,
        remote_id: Some(gmail_id.into()),
        header_id: Some(format!("{gmail_id}@lakeside.example")),
        flags_before: Flags::default(),
        state: pm_store::OpState::Running,
        attempts: 1,
        dest: None,
        error: None,
        created_at: 1_796_395_000,
    }
}

fn sample_send_outgoing() -> Outgoing {
    Outgoing {
        from: Address::new(Some("Alex Rivera"), "alex@northwind.example"),
        to: vec![Address::new(Some("Mira Santos"), "mira@lakeside.example")],
        cc: vec![Address::new(Some("Jordan Lee"), "jordan@brightwater.example")],
        bcc: vec![Address::new(Some("Audit"), "audit@northwind.example")],
        subject: "Q4 plan".into(),
        text: "Sending the updated schedule.".into(),
        html: None,
        attachments: vec![],
        in_reply_to: None,
        references: vec![],
        send_at: None,
        provider_thread: None,
        message_id: None,
    }
}

/// Parses a `multipart/related` HTTP request body into `(metadata_json, raw_rfc822_bytes)`.
fn parse_multipart_related(req: &Request) -> (Value, Vec<u8>) {
    let ct = req.headers.get("content-type").expect("missing content-type").to_str().unwrap();
    let boundary =
        ct.strip_prefix("multipart/related; boundary=").unwrap_or_else(|| panic!("expected multipart/related content-type, got {ct}"));
    let body = &req.body;
    let open = format!("--{boundary}\r\n");
    let sep = format!("\r\n--{boundary}\r\n");
    let close = format!("\r\n--{boundary}--\r\n");
    assert!(body.starts_with(open.as_bytes()), "multipart must start with opening boundary");
    assert!(body.ends_with(close.as_bytes()), "multipart must end with closing boundary");
    let inner = &body[open.len()..body.len() - close.len()];
    let split_pos =
        inner.windows(sep.len()).position(|w| w == sep.as_bytes()).expect("multipart must contain boundary separator between parts");
    let part1 = &inner[..split_pos];
    let part2 = &inner[split_pos + sep.len()..];

    let hdr1 = b"Content-Type: application/json; charset=UTF-8\r\n\r\n";
    assert!(part1.starts_with(hdr1), "part 1 must be application/json; charset=UTF-8");
    let meta: Value = serde_json::from_slice(&part1[hdr1.len()..]).expect("part 1 must be valid JSON");

    let hdr2 = b"Content-Type: message/rfc822\r\n\r\n";
    assert!(part2.starts_with(hdr2), "part 2 must be message/rfc822");
    let raw = part2[hdr2.len()..].to_vec();
    (meta, raw)
}

#[tokio::test]
async fn apply_every_mail_action_row_matches_expected_gmail_request_body() {
    use pm_core::MailAction as A;
    use wiremock::matchers::body_json;

    let (server, p, _) = setup().await;
    let acc = AccountId::new("acc");

    // 1. Seen { on: true } -> remove UNREAD.
    Mock::given(method("POST"))
        .and(path("/messages/m-seen-on/modify"))
        .and(body_json(json!({"removeLabelIds": ["UNREAD"]})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "m-seen-on"})))
        .expect(1)
        .mount(&server)
        .await;
    // 2. Seen { on: false } -> add UNREAD.
    Mock::given(method("POST"))
        .and(path("/messages/m-seen-off/modify"))
        .and(body_json(json!({"addLabelIds": ["UNREAD"]})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "m-seen-off"})))
        .expect(1)
        .mount(&server)
        .await;
    // 3. Flagged { on: true } -> add STARRED.
    Mock::given(method("POST"))
        .and(path("/messages/m-star-on/modify"))
        .and(body_json(json!({"addLabelIds": ["STARRED"]})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "m-star-on"})))
        .expect(1)
        .mount(&server)
        .await;
    // 4. Flagged { on: false } -> remove STARRED.
    Mock::given(method("POST"))
        .and(path("/messages/m-star-off/modify"))
        .and(body_json(json!({"removeLabelIds": ["STARRED"]})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "m-star-off"})))
        .expect(1)
        .mount(&server)
        .await;
    // 5. MoveToRole { Archive } from INBOX -> remove INBOX.
    Mock::given(method("POST"))
        .and(path("/messages/m-arch/modify"))
        .and(body_json(json!({"removeLabelIds": ["INBOX"]})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "m-arch"})))
        .expect(1)
        .mount(&server)
        .await;
    // 6. MoveToRole { Archive } from TRASH -> untrash first, then remove INBOX.
    Mock::given(method("POST"))
        .and(path("/messages/m-arch-trash/untrash"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "m-arch-trash"})))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/messages/m-arch-trash/modify"))
        .and(body_json(json!({"removeLabelIds": ["INBOX"]})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "m-arch-trash"})))
        .expect(1)
        .mount(&server)
        .await;
    // 7. MoveToRole { Archive } from SPAM -> remove INBOX + SPAM.
    Mock::given(method("POST"))
        .and(path("/messages/m-arch-spam/modify"))
        .and(body_json(json!({"removeLabelIds": ["INBOX", "SPAM"]})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "m-arch-spam"})))
        .expect(1)
        .mount(&server)
        .await;
    // 8. MoveToRole { Inbox } from TRASH -> untrash, then add INBOX + remove SPAM.
    Mock::given(method("POST"))
        .and(path("/messages/m-inbox-trash/untrash"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "m-inbox-trash"})))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/messages/m-inbox-trash/modify"))
        .and(body_json(json!({"addLabelIds": ["INBOX"], "removeLabelIds": ["SPAM"]})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "m-inbox-trash"})))
        .expect(1)
        .mount(&server)
        .await;
    // 9. MoveToRole { Trash } -> messages.trash.
    Mock::given(method("POST"))
        .and(path("/messages/m-trash/trash"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "m-trash"})))
        .expect(1)
        .mount(&server)
        .await;
    // 10. MoveToRole { Junk } -> add SPAM, remove INBOX.
    Mock::given(method("POST"))
        .and(path("/messages/m-junk/modify"))
        .and(body_json(json!({"addLabelIds": ["SPAM"], "removeLabelIds": ["INBOX"]})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "m-junk"})))
        .expect(1)
        .mount(&server)
        .await;
    // 11. MoveTo { Label_1 } from INBOX -> add Label_1, remove INBOX.
    Mock::given(method("POST"))
        .and(path("/messages/m-mv-inbox/modify"))
        .and(body_json(json!({"addLabelIds": ["Label_1"], "removeLabelIds": ["INBOX"]})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "m-mv-inbox"})))
        .expect(1)
        .mount(&server)
        .await;
    // 12. MoveTo { Label_2 } from user label Label_1 -> add Label_2, remove Label_1.
    Mock::given(method("POST"))
        .and(path("/messages/m-mv-user/modify"))
        .and(body_json(json!({"addLabelIds": ["Label_2"], "removeLabelIds": ["Label_1"]})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "m-mv-user"})))
        .expect(1)
        .mount(&server)
        .await;
    // 13. MoveTo { Label_1 } from SENT -> add Label_1 only (never strip SENT).
    Mock::given(method("POST"))
        .and(path("/messages/m-mv-sent/modify"))
        .and(body_json(json!({"addLabelIds": ["Label_1"]})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "m-mv-sent"})))
        .expect(1)
        .mount(&server)
        .await;
    // 14. Restore { to: INBOX } from TRASH -> untrash + add INBOX.
    Mock::given(method("POST"))
        .and(path("/messages/m-rest-trash/untrash"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "m-rest-trash"})))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/messages/m-rest-trash/modify"))
        .and(body_json(json!({"addLabelIds": ["INBOX"]})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "m-rest-trash"})))
        .expect(1)
        .mount(&server)
        .await;
    // 15. Restore { to: INBOX } from Label_1 -> add INBOX, remove Label_1.
    Mock::given(method("POST"))
        .and(path("/messages/m-rest-lbl/modify"))
        .and(body_json(json!({"addLabelIds": ["INBOX"], "removeLabelIds": ["Label_1"]})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "m-rest-lbl"})))
        .expect(1)
        .mount(&server)
        .await;
    // 16. Expunge from INBOX (not yet in Trash) -> messages.trash.
    Mock::given(method("POST"))
        .and(path("/messages/m-exp-inbox/trash"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "m-exp-inbox"})))
        .expect(1)
        .mount(&server)
        .await;

    let ops = vec![
        gmail_op(1, A::Seen { on: true }, "INBOX", "m-seen-on"),
        gmail_op(2, A::Seen { on: false }, "INBOX", "m-seen-off"),
        gmail_op(3, A::Flagged { on: true }, "INBOX", "m-star-on"),
        gmail_op(4, A::Flagged { on: false }, "INBOX", "m-star-off"),
        gmail_op(5, A::MoveToRole { role: MailboxRole::Archive }, "INBOX", "m-arch"),
        gmail_op(6, A::MoveToRole { role: MailboxRole::Archive }, "TRASH", "m-arch-trash"),
        gmail_op(7, A::MoveToRole { role: MailboxRole::Archive }, "SPAM", "m-arch-spam"),
        gmail_op(8, A::MoveToRole { role: MailboxRole::Inbox }, "TRASH", "m-inbox-trash"),
        gmail_op(9, A::MoveToRole { role: MailboxRole::Trash }, "INBOX", "m-trash"),
        gmail_op(10, A::MoveToRole { role: MailboxRole::Junk }, "INBOX", "m-junk"),
        gmail_op(11, A::MoveTo { mailbox: MailboxId::for_remote(&acc, "Label_1") }, "INBOX", "m-mv-inbox"),
        gmail_op(12, A::MoveTo { mailbox: MailboxId::for_remote(&acc, "Label_2") }, "Label_1", "m-mv-user"),
        gmail_op(13, A::MoveTo { mailbox: MailboxId::for_remote(&acc, "Label_1") }, "SENT", "m-mv-sent"),
        gmail_op(14, A::Restore { to: MailboxId::for_remote(&acc, "INBOX") }, "TRASH", "m-rest-trash"),
        gmail_op(15, A::Restore { to: MailboxId::for_remote(&acc, "INBOX") }, "Label_1", "m-rest-lbl"),
        gmail_op(16, A::Expunge, "INBOX", "m-exp-inbox"),
    ];

    let results = p.apply(&ops).await;
    let expected = vec![
        Applied::Done(None),
        Applied::Done(None),
        Applied::Done(None),
        Applied::Done(None),
        Applied::Done(Some("ALL".into())),
        Applied::Done(Some("ALL".into())),
        Applied::Done(Some("ALL".into())),
        Applied::Done(Some("INBOX".into())),
        Applied::Done(Some("TRASH".into())),
        Applied::Done(Some("SPAM".into())),
        Applied::Done(Some("Label_1".into())),
        Applied::Done(Some("Label_2".into())),
        Applied::Done(Some("Label_1".into())),
        Applied::Done(Some("INBOX".into())),
        Applied::Done(Some("INBOX".into())),
        Applied::Done(Some("TRASH".into())),
    ];
    assert_eq!(results.len(), expected.len());
    for (idx, (got, want)) in results.into_iter().zip(expected).enumerate() {
        assert_eq!(got.unwrap(), want, "op #{idx}");
    }
}

#[tokio::test]
async fn apply_coalesces_consecutive_label_changes_into_batch_modify_and_keeps_trash_individual() {
    use pm_core::MailAction as A;
    use wiremock::matchers::body_json;

    let (server, p, _) = setup().await;

    Mock::given(method("POST"))
        .and(path("/messages/batchModify"))
        .and(body_json(json!({"ids": ["m1", "m2", "m3"], "removeLabelIds": ["INBOX"]})))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/messages/m4/trash"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "m4"})))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/messages/m5/trash"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "m5"})))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/messages/batchModify"))
        .and(body_json(json!({"ids": ["m6", "m7"], "removeLabelIds": ["UNREAD"]})))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;

    let ops = vec![
        gmail_op(1, A::MoveToRole { role: MailboxRole::Archive }, "INBOX", "m1"),
        gmail_op(2, A::MoveToRole { role: MailboxRole::Archive }, "INBOX", "m2"),
        gmail_op(3, A::MoveToRole { role: MailboxRole::Archive }, "INBOX", "m3"),
        gmail_op(4, A::MoveToRole { role: MailboxRole::Trash }, "INBOX", "m4"),
        gmail_op(5, A::MoveToRole { role: MailboxRole::Trash }, "INBOX", "m5"),
        gmail_op(6, A::Seen { on: true }, "INBOX", "m6"),
        gmail_op(7, A::Seen { on: true }, "INBOX", "m7"),
    ];

    let results = p.apply(&ops).await;
    assert_eq!(results.len(), 7);
    for r in &results[0..3] {
        assert_eq!(r.as_ref().unwrap(), &Applied::Done(Some("ALL".into())));
    }
    for r in &results[3..5] {
        assert_eq!(r.as_ref().unwrap(), &Applied::Done(Some("TRASH".into())));
    }
    for r in &results[5..7] {
        assert_eq!(r.as_ref().unwrap(), &Applied::Done(None));
    }
}

#[tokio::test]
async fn apply_404_returns_gone_including_batch_modify_fallback() {
    use pm_core::MailAction as A;

    let (server, p, _) = setup().await;

    Mock::given(method("POST"))
        .and(path("/messages/gone-mod/modify"))
        .respond_with(ResponseTemplate::new(404).set_body_json(json!({"error": {"code": 404, "message": "Not Found"}})))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/messages/gone-trash/trash"))
        .respond_with(ResponseTemplate::new(404).set_body_json(json!({"error": {"code": 404, "message": "Not Found"}})))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/messages/gone-untrash/untrash"))
        .respond_with(ResponseTemplate::new(404).set_body_json(json!({"error": {"code": 404, "message": "Not Found"}})))
        .mount(&server)
        .await;

    let singles = vec![
        gmail_op(1, A::Seen { on: true }, "INBOX", "gone-mod"),
        gmail_op(2, A::MoveToRole { role: MailboxRole::Trash }, "INBOX", "gone-trash"),
        gmail_op(3, A::MoveToRole { role: MailboxRole::Inbox }, "TRASH", "gone-untrash"),
    ];
    for res in p.apply(&singles).await {
        assert_eq!(res.unwrap(), Applied::Gone);
    }

    // Batch where one id is missing: batchModify returns 404, fallback preserves valid id and reports Gone for missing id.
    Mock::given(method("POST"))
        .and(path("/messages/batchModify"))
        .respond_with(ResponseTemplate::new(404).set_body_json(json!({"error": {"code": 404, "message": "Not Found"}})))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/messages/ok-1/modify"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "ok-1"})))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/messages/missing-2/modify"))
        .respond_with(ResponseTemplate::new(404).set_body_json(json!({"error": {"code": 404, "message": "Not Found"}})))
        .expect(1)
        .mount(&server)
        .await;

    let batch = vec![gmail_op(10, A::Flagged { on: true }, "INBOX", "ok-1"), gmail_op(11, A::Flagged { on: true }, "INBOX", "missing-2")];
    let out = p.apply(&batch).await;
    assert_eq!(out[0].as_ref().unwrap(), &Applied::Done(None));
    assert_eq!(out[1].as_ref().unwrap(), &Applied::Gone);
}

#[tokio::test]
async fn expunge_in_trash_returns_unsupported_without_network_call() {
    let (server, p, _) = setup().await;
    let op = gmail_op(1, pm_core::MailAction::Expunge, "TRASH", "m-in-trash");
    let res = p.apply(&[op]).await;
    assert_eq!(res.len(), 1);
    match res[0].as_ref().unwrap_err() {
        Error::Unsupported(msg) => assert_eq!(*msg, "Gmail empties Trash after 30 days"),
        other => panic!("expected Error::Unsupported, got {other:?}"),
    }
    let received = server.received_requests().await.unwrap();
    assert!(received.is_empty(), "Expunge in Trash must make zero HTTP calls, saw {}", received.len());
}

#[tokio::test]
async fn create_label_posts_to_labels_and_maps_to_other_mailbox() {
    use wiremock::matchers::body_json;

    let (server, p, _) = setup().await;
    Mock::given(method("POST"))
        .and(path("/labels"))
        .and(body_json(json!({
            "name": "Projects/Q4",
            "labelListVisibility": "labelShow",
            "messageListVisibility": "show"
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "Label_42",
            "name": "Projects/Q4",
            "type": "user"
        })))
        .expect(1)
        .mount(&server)
        .await;

    let mb = p.create_mailbox("Projects/Q4").await.unwrap();
    assert_eq!(mb.remote_name, "Label_42");
    assert_eq!(mb.name, "Projects/Q4");
    assert_eq!(mb.role, MailboxRole::Other);
    assert_eq!(mb.id, MailboxId::for_remote(&AccountId::new("acc"), "Label_42"));
}

type CapturedParts = Arc<Mutex<Vec<(Value, Vec<u8>)>>>;
type CapturedDraftParts = Arc<Mutex<Vec<(String, Value, Vec<u8>)>>>;

#[tokio::test]
async fn send_keeps_bcc_header_uses_multipart_related_and_resolves_thread_id() {
    let (server, p, _) = setup().await;
    let captured: CapturedParts = Arc::new(Mutex::new(Vec::new()));

    struct CaptureUpload(CapturedParts);
    impl Respond for CaptureUpload {
        fn respond(&self, req: &Request) -> ResponseTemplate {
            let parsed = parse_multipart_related(req);
            self.0.lock().unwrap().push(parsed);
            ResponseTemplate::new(200).set_body_json(json!({"id": "sent-1", "threadId": "t-reply-7"}))
        }
    }

    // 1. Reply with in_reply_to -> looks up threadId via messages.list?q=rfc822msgid:<id>&maxResults=1.
    Mock::given(method("GET"))
        .and(path("/messages"))
        .and(query_param("q", "rfc822msgid:parent-99@lakeside.example"))
        .and(query_param("maxResults", "1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "messages": [{"id": "m-parent", "threadId": "t-reply-7"}]
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/messages/send"))
        .and(query_param("uploadType", "multipart"))
        .respond_with(CaptureUpload(captured.clone()))
        .expect(2)
        .mount(&server)
        .await;

    let mut reply = sample_send_outgoing();
    reply.in_reply_to = Some("parent-99@lakeside.example".into());
    reply.references = vec!["root@lakeside.example".into(), "parent-99@lakeside.example".into()];
    let msg_id = p.send(&reply).await.unwrap();
    assert!(msg_id.ends_with("@northwind.example"));

    // 2. Reply with cached provider_thread ("gthr:t-cached-42") skips messages.list lookup.
    let mut fast_reply = sample_send_outgoing();
    fast_reply.in_reply_to = Some("should-not-query@lakeside.example".into());
    fast_reply.provider_thread = Some("gthr:t-cached-42".into());
    let msg_id2 = p.send(&fast_reply).await.unwrap();
    assert!(msg_id2.ends_with("@northwind.example"));

    let uploads = captured.lock().unwrap();
    assert_eq!(uploads.len(), 2);

    assert_eq!(uploads[0].0, json!({"threadId": "t-reply-7"}));
    let raw0 = String::from_utf8(uploads[0].1.clone()).unwrap();
    assert!(raw0.contains("Bcc: Audit <audit@northwind.example>"), "Gmail send MUST keep Bcc header: {raw0}");
    assert!(raw0.contains(&format!("Message-ID: <{msg_id}>")), "Message-ID must match returned id: {raw0}");
    assert!(raw0.contains("In-Reply-To: <parent-99@lakeside.example>"));
    assert!(raw0.contains("References: <root@lakeside.example> <parent-99@lakeside.example>"));

    assert_eq!(uploads[1].0, json!({"threadId": "t-cached-42"}));
    let raw1 = String::from_utf8(uploads[1].1.clone()).unwrap();
    assert!(raw1.contains("Bcc: Audit <audit@northwind.example>"));
}

#[tokio::test]
async fn send_dedupes_ambiguous_5xx_against_in_sent_and_retries_once_when_absent() {
    // Case A: 503 after upload started, message IS found in Sent -> succeeds with only 1 send upload.
    let (server, p, _) = setup().await;
    let send_hits = Arc::new(AtomicUsize::new(0));
    let seen_queries = Arc::new(Mutex::new(Vec::<String>::new()));

    struct Fail503(Arc<AtomicUsize>);
    impl Respond for Fail503 {
        fn respond(&self, _req: &Request) -> ResponseTemplate {
            self.0.fetch_add(1, Ordering::SeqCst);
            ResponseTemplate::new(503).set_body_json(json!({"error": {"code": 503, "message": "Backend Error"}}))
        }
    }
    struct SentFound(Arc<Mutex<Vec<String>>>);
    impl Respond for SentFound {
        fn respond(&self, req: &Request) -> ResponseTemplate {
            let q = req.url.query_pairs().find(|(k, _)| k == "q").map(|(_, v)| v.into_owned()).unwrap_or_default();
            self.0.lock().unwrap().push(q);
            ResponseTemplate::new(200).set_body_json(json!({"messages": [{"id": "sent-ok", "threadId": "t1"}]}))
        }
    }

    Mock::given(method("POST"))
        .and(path("/messages/send"))
        .and(query_param("uploadType", "multipart"))
        .respond_with(Fail503(send_hits.clone()))
        .mount(&server)
        .await;
    Mock::given(method("GET")).and(path("/messages")).respond_with(SentFound(seen_queries.clone())).mount(&server).await;

    let sent_id = p.send(&sample_send_outgoing()).await.unwrap();
    assert_eq!(send_hits.load(Ordering::SeqCst), 1, "must NOT double-send when found in Sent");
    {
        let qs = seen_queries.lock().unwrap();
        assert_eq!(qs.as_slice(), &[format!("rfc822msgid:{sent_id} in:sent")]);
    }

    // Case B: 503 on 1st upload, NOT found in Sent -> retries once with the exact same Message-ID and succeeds.
    let (server2, p2, _) = setup().await;
    let uploaded_ids = Arc::new(Mutex::new(Vec::<String>::new()));
    struct FailOnceThenOk(Arc<Mutex<Vec<String>>>);
    impl Respond for FailOnceThenOk {
        fn respond(&self, req: &Request) -> ResponseTemplate {
            let (_, raw) = parse_multipart_related(req);
            let parsed = crate::parse::parse(&raw);
            let mut list = self.0.lock().unwrap();
            list.push(parsed.message_id.unwrap_or_default());
            if list.len() == 1 {
                ResponseTemplate::new(503).set_body_json(json!({"error": {"code": 503, "message": "Transient"}}))
            } else {
                ResponseTemplate::new(200).set_body_json(json!({"id": "sent-2", "threadId": "t2"}))
            }
        }
    }
    Mock::given(method("POST"))
        .and(path("/messages/send"))
        .and(query_param("uploadType", "multipart"))
        .respond_with(FailOnceThenOk(uploaded_ids.clone()))
        .mount(&server2)
        .await;
    Mock::given(method("GET"))
        .and(path("/messages"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"resultSizeEstimate": 0})))
        .expect(1)
        .mount(&server2)
        .await;

    let retried_id = p2.send(&sample_send_outgoing()).await.unwrap();
    {
        let seen = uploaded_ids.lock().unwrap();
        assert_eq!(seen.len(), 2);
        assert_eq!(seen[0], retried_id);
        assert_eq!(seen[1], retried_id, "retry must reuse the exact same Message-ID");
    }

    // Case C: outbox retry (`check_sent_first = true`) finds message in Sent and skips upload completely.
    let (server3, p3, _) = setup().await;
    Mock::given(method("GET"))
        .and(path("/messages"))
        .and(query_param("q", "rfc822msgid:pre-gen-1@northwind.example in:sent"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"messages": [{"id": "sent-3"}]})))
        .expect(1)
        .mount(&server3)
        .await;
    let mut retry_out = sample_send_outgoing();
    retry_out.message_id = Some("pre-gen-1@northwind.example".into());
    let id3 = p3.send_with_dedupe(&retry_out, None, true).await.unwrap();
    assert_eq!(id3, "pre-gen-1@northwind.example");
}

#[tokio::test]
async fn send_refuses_more_than_500_recipients_before_network() {
    let (server, p, _) = setup().await;
    let mut out = sample_send_outgoing();
    out.cc.clear();
    out.bcc.clear();
    out.to = (0..501).map(|i| Address::new(None, format!("user{i}@brightwater.example"))).collect();

    let err = p.send(&out).await.unwrap_err();
    assert!(matches!(err, Error::Invalid(_)));
    assert!(err.to_string().contains("500"));
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn send_as_validation_refuses_unaccepted_from_and_drops_signatures() {
    let (server, p, _) = setup().await;
    let send_as_hits = Arc::new(AtomicUsize::new(0));
    struct SendAsResponder(Arc<AtomicUsize>);
    impl Respond for SendAsResponder {
        fn respond(&self, _req: &Request) -> ResponseTemplate {
            self.0.fetch_add(1, Ordering::SeqCst);
            ResponseTemplate::new(200).set_body_json(json!({
                "sendAs": [
                    {
                        "sendAsEmail": "alex@northwind.example",
                        "displayName": "Alex Rivera",
                        "isPrimary": true,
                        "isDefault": true,
                        "verificationStatus": "accepted",
                        "signature": "<b>Do not import this Gmail signature</b>"
                    },
                    {
                        "sendAsEmail": "billing@northwind.example",
                        "displayName": "Northwind Billing",
                        "isPrimary": false,
                        "isDefault": false,
                        "verificationStatus": "accepted",
                        "signature": "<b>Also ignored</b>"
                    },
                    {
                        "sendAsEmail": "pending@northwind.example",
                        "displayName": "Pending Alias",
                        "isPrimary": false,
                        "isDefault": false,
                        "verificationStatus": "pending"
                    }
                ]
            }))
        }
    }

    Mock::given(method("GET")).and(path("/settings/sendAs")).respond_with(SendAsResponder(send_as_hits.clone())).mount(&server).await;
    Mock::given(method("POST"))
        .and(path("/messages/send"))
        .and(query_param("uploadType", "multipart"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "sent-alias"})))
        .expect(1)
        .mount(&server)
        .await;

    // 1. Refresh cadence: fresh (< 1h) skips API call; stale / missing calls settings.sendAs.list.
    let now = crate::oauth_loopback::now_unix();
    assert!(p.refresh_send_as_if_stale(Some(now - 100), now).await.unwrap().is_none());
    assert_eq!(send_as_hits.load(Ordering::SeqCst), 0);

    let aliases = p.refresh_send_as_if_stale(Some(now - 3600), now).await.unwrap().unwrap();
    assert_eq!(send_as_hits.load(Ordering::SeqCst), 1);
    assert_eq!(aliases.len(), 3);
    let serialized = serde_json::to_string(&aliases).unwrap();
    assert!(!serialized.contains("signature"), "Gmail signatures must not be imported: {serialized}");
    assert!(!serialized.contains("Do not import"));

    // 2. Accepted send-as alias succeeds.
    let mut from_accepted = sample_send_outgoing();
    from_accepted.from = Address::new(Some("Northwind Billing"), "billing@northwind.example");
    p.send(&from_accepted).await.unwrap();

    // 3. Pending send-as alias is refused with exact message.
    let mut from_pending = sample_send_outgoing();
    from_pending.from = Address::new(None, "pending@northwind.example");
    let err_pending = p.send(&from_pending).await.unwrap_err();
    assert_eq!(err_pending.to_string(), "Gmail only sends from addresses added in Gmail → Settings → Accounts");

    // 4. Unknown From address is refused with exact message.
    let mut from_unknown = sample_send_outgoing();
    from_unknown.from = Address::new(None, "spoof@other.example");
    let err_unknown = p.send(&from_unknown).await.unwrap_err();
    assert_eq!(err_unknown.to_string(), "Gmail only sends from addresses added in Gmail → Settings → Accounts");
}

#[tokio::test]
async fn drafts_create_update_send_and_delete_mirror_with_bcc_and_fallbacks() {
    let (server, p, _) = setup().await;
    let uploads: CapturedDraftParts = Arc::new(Mutex::new(Vec::new()));

    struct DraftUploadResponder {
        uploads: CapturedDraftParts,
        status: u16,
        resp_id: &'static str,
    }
    impl Respond for DraftUploadResponder {
        fn respond(&self, req: &Request) -> ResponseTemplate {
            let (meta, raw) = parse_multipart_related(req);
            self.uploads.lock().unwrap().push((format!("{} {}", req.method, req.url.path()), meta, raw));
            if self.status == 404 {
                ResponseTemplate::new(404).set_body_json(json!({"error": {"code": 404, "message": "Not Found"}}))
            } else {
                ResponseTemplate::new(self.status).set_body_json(json!({"id": self.resp_id}))
            }
        }
    }

    Mock::given(method("POST"))
        .and(path("/drafts"))
        .and(query_param("uploadType", "multipart"))
        .respond_with(DraftUploadResponder { uploads: uploads.clone(), status: 200, resp_id: "r-draft-1" })
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path("/drafts/r-draft-1"))
        .and(query_param("uploadType", "multipart"))
        .respond_with(DraftUploadResponder { uploads: uploads.clone(), status: 200, resp_id: "r-draft-1" })
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path("/drafts/r-deleted"))
        .and(query_param("uploadType", "multipart"))
        .respond_with(DraftUploadResponder { uploads: uploads.clone(), status: 404, resp_id: "" })
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/drafts/send"))
        .and(query_param("uploadType", "multipart"))
        .respond_with(DraftUploadResponder { uploads: uploads.clone(), status: 200, resp_id: "sent-from-draft" })
        .mount(&server)
        .await;
    Mock::given(method("DELETE")).and(path("/drafts/r-draft-1")).respond_with(ResponseTemplate::new(204)).expect(1).mount(&server).await;
    Mock::given(method("DELETE"))
        .and(path("/drafts/r-already-gone"))
        .respond_with(ResponseTemplate::new(404))
        .expect(1)
        .mount(&server)
        .await;

    // 1. Create draft with empty recipients (work in progress) succeeds.
    let mut wip = sample_send_outgoing();
    wip.to.clear();
    wip.cc.clear();
    wip.bcc.clear();
    wip.provider_thread = Some("gthr:t-55".into());
    let gid = p.create_draft(&wip).await.unwrap();
    assert_eq!(gid, "r-draft-1");

    // 2. Update draft keeps Bcc header.
    let mut filled = sample_send_outgoing();
    filled.provider_thread = Some("gthr:t-55".into());
    let gid2 = p.update_draft(&gid, &filled).await.unwrap();
    assert_eq!(gid2, "r-draft-1");

    // 3. Update on a 404'd draft recreates via POST /drafts.
    let recreated = p.update_draft("r-deleted", &filled).await.unwrap();
    assert_eq!(recreated, "r-draft-1");

    // 4. Send draft posts to /drafts/send?uploadType=multipart with draft id, threadId, and Bcc.
    let sent_msgid = p.send_draft(&gid, &filled).await.unwrap();
    assert!(sent_msgid.ends_with("@northwind.example"));

    // 5. Delete draft succeeds on both 204 and 404.
    p.delete_draft("r-draft-1").await.unwrap();
    p.delete_draft("r-already-gone").await.unwrap();

    let recorded = uploads.lock().unwrap();
    assert_eq!(recorded.len(), 5);
    assert_eq!(recorded[0].0, "POST /drafts");
    assert_eq!(recorded[0].1, json!({"message": {"threadId": "t-55"}}));
    assert_eq!(recorded[1].0, "PUT /drafts/r-draft-1");
    assert_eq!(recorded[1].1, json!({"id": "r-draft-1", "message": {"threadId": "t-55"}}));
    assert!(String::from_utf8(recorded[1].2.clone()).unwrap().contains("Bcc: Audit <audit@northwind.example>"));
    assert_eq!(recorded[2].0, "PUT /drafts/r-deleted");
    assert_eq!(recorded[3].0, "POST /drafts");
    assert_eq!(recorded[4].0, "POST /drafts/send");
    assert_eq!(recorded[4].1, json!({"id": "r-draft-1", "message": {"threadId": "t-55"}}));
    let send_raw = String::from_utf8(recorded[4].2.clone()).unwrap();
    assert!(send_raw.contains("Bcc: Audit <audit@northwind.example>"));
    assert!(send_raw.contains(&format!("Message-ID: <{sent_msgid}>")));
}

#[tokio::test]
async fn append_raw_and_cross_account_copy_into_and_out_of_gmail() {
    use wiremock::matchers::body_json;

    let (server, p, _) = setup().await;
    let inserts: CapturedParts = Arc::new(Mutex::new(Vec::new()));

    struct CaptureInsert(CapturedParts);
    impl Respond for CaptureInsert {
        fn respond(&self, req: &Request) -> ResponseTemplate {
            let parsed = parse_multipart_related(req);
            self.0.lock().unwrap().push(parsed);
            ResponseTemplate::new(200).set_body_json(json!({"id": "ins-1"}))
        }
    }

    Mock::given(method("POST"))
        .and(path("/messages"))
        .and(query_param("uploadType", "multipart"))
        .and(query_param("internalDateSource", "dateHeader"))
        .respond_with(CaptureInsert(inserts.clone()))
        .expect(3)
        .mount(&server)
        .await;

    let raw = b"From: Sam Okafor <sam@oakline.example>\r\nTo: alex@northwind.example\r\nSubject: Copied\r\nDate: Fri, 04 Dec 2026 09:41:00 -0500\r\n\r\nHello\r\n";

    // 1. Unseen insert into Label_9 -> labelIds: ["Label_9", "UNREAD"].
    p.append_raw("Label_9", raw, false).await.unwrap();
    // 2. Seen insert into Label_9 -> labelIds: ["Label_9"].
    p.append_raw("Label_9", raw, true).await.unwrap();
    // 3. Seen insert into ALL (All Mail) -> {} (never sends synthetic "ALL").
    p.append_raw("ALL", raw, true).await.unwrap();

    {
        let list = inserts.lock().unwrap();
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].0, json!({"labelIds": ["Label_9", "UNREAD"]}));
        assert_eq!(list[0].1, raw);
        assert_eq!(list[1].0, json!({"labelIds": ["Label_9"]}));
        assert_eq!(list[2].0, json!({}));
    }

    // 4. Full CopyThenArchive with source = Gmail and target = FakeImap.
    let raw_b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(raw);
    Mock::given(method("GET"))
        .and(path("/messages/g-src-1"))
        .and(query_param("format", "raw"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "g-src-1", "raw": raw_b64})))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/messages/g-src-1/modify"))
        .and(body_json(json!({"removeLabelIds": ["INBOX"]})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "g-src-1"})))
        .expect(1)
        .mount(&server)
        .await;

    let dst_imap = crate::fake_imap::FakeImap::new();
    dst_imap.ensure_mailbox("Invoices");
    let dst_provider = dst_imap.provider(AccountId::new("dst"), "billing@northwind.example");
    let copy_op = gmail_op(
        42,
        pm_core::MailAction::CopyThenArchive {
            target_account: AccountId::new("dst"),
            target_mailbox: MailboxId::for_remote(&AccountId::new("dst"), "Invoices"),
            target_remote_name: "Invoices".into(),
        },
        "INBOX",
        "g-src-1",
    );

    let mut events = Vec::new();
    let applied = crate::cross_account_copy(&copy_op, None, &p, &dst_provider, "Invoices", |ev| events.push(ev)).await.unwrap();
    assert_eq!(applied, Applied::Done(Some("ALL".into())));
    let appended = dst_imap.appended();
    assert_eq!(appended.len(), 1);
    assert_eq!(appended[0].mailbox, "Invoices");
    assert_eq!(appended[0].raw, raw);
}

#[tokio::test]
async fn send_draft_falls_back_to_messages_send_on_404_and_dedupes_503() {
    let (server, p, _) = setup().await;
    Mock::given(method("POST"))
        .and(path("/drafts/send"))
        .and(query_param("uploadType", "multipart"))
        .respond_with(ResponseTemplate::new(404).set_body_json(json!({"error": {"code": 404, "message": "Not Found"}})))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/messages/send"))
        .and(query_param("uploadType", "multipart"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "sent-fallback"})))
        .expect(1)
        .mount(&server)
        .await;

    let id = p.send_draft("r-vanished", &sample_send_outgoing()).await.unwrap();
    assert!(id.ends_with("@northwind.example"));

    // Ambiguous 503 on drafts.send -> checks in:sent -> found -> succeeds without double send.
    let (server2, p2, _) = setup().await;
    Mock::given(method("POST"))
        .and(path("/drafts/send"))
        .and(query_param("uploadType", "multipart"))
        .respond_with(ResponseTemplate::new(503).set_body_json(json!({"error": {"code": 503, "message": "Backend Error"}})))
        .expect(1)
        .mount(&server2)
        .await;
    Mock::given(method("GET"))
        .and(path("/messages"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"messages": [{"id": "sent-ok"}]})))
        .expect(1)
        .mount(&server2)
        .await;

    let id2 = p2.send_draft("r-503", &sample_send_outgoing()).await.unwrap();
    assert!(id2.ends_with("@northwind.example"));
}

#[tokio::test]
async fn batch_modify_chunks_over_1000_consecutive_ops() {
    let (server, p, _) = setup().await;
    let sizes = Arc::new(Mutex::new(Vec::<usize>::new()));

    struct BatchSizeRecorder(Arc<Mutex<Vec<usize>>>);
    impl Respond for BatchSizeRecorder {
        fn respond(&self, req: &Request) -> ResponseTemplate {
            let v: Value = serde_json::from_slice(&req.body).unwrap();
            self.0.lock().unwrap().push(v["ids"].as_array().unwrap().len());
            ResponseTemplate::new(204)
        }
    }

    Mock::given(method("POST"))
        .and(path("/messages/batchModify"))
        .respond_with(BatchSizeRecorder(sizes.clone()))
        .expect(2)
        .mount(&server)
        .await;

    let ops: Vec<pm_store::Op> = (0..1002)
        .map(|i| gmail_op(i as i64, pm_core::MailAction::MoveToRole { role: MailboxRole::Archive }, "INBOX", &format!("m-{i}")))
        .collect();
    let results = p.apply(&ops).await;
    assert_eq!(results.len(), 1002);
    assert!(results.iter().all(|r| matches!(r, Ok(Applied::Done(Some(d))) if d == "ALL")));
    assert_eq!(*sizes.lock().unwrap(), vec![1000, 2]);
}
