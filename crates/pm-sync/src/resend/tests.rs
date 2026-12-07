//! Resend Inboxes against fixtures in the API's documented shapes (`tests/fixtures/resend`),
//! served by wiremock.
#![allow(clippy::unwrap_used)]

use pm_core::{Account, AccountId, Address, MailboxRole, ProviderKind};
use pm_store::{ListFilter, Store};
use wiremock::matchers::{body_partial_json, header, header_exists, method, path, query_param, query_param_is_missing};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::*;
use crate::{Outgoing, Provider};

fn fixture(name: &str, base: &str) -> String {
    std::fs::read_to_string(format!("{}/tests/fixtures/resend/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap().replace("{BASE}", base)
}

fn json_fixture(name: &str, base: &str) -> Value {
    serde_json::from_str(&fixture(name, base)).unwrap()
}

const KEY: &str = "re_test_fixture_key";

async fn setup() -> (MockServer, ResendProvider) {
    let server = MockServer::start().await;
    let p = ResendProvider::new(
        AccountId::new("rs"),
        KEY.into(),
        vec!["hello@harbor.example".into(), "alerts@harbor.example".into()],
        reqwest::Client::new(),
    )
    .with_base(server.uri());
    (server, p)
}

fn account() -> Account {
    Account {
        id: AccountId::new("rs"),
        provider: ProviderKind::Resend,
        email: "hello@harbor.example".into(),
        display_name: Some("Harbor".into()),
        color: 4,
        imap: None,
        aliases: vec!["alerts@harbor.example".into()],
        parent: None,
        send_mode: pm_core::SendMode::Unknown,
    }
}

#[tokio::test]
async fn first_sync_pages_then_only_new_mail() {
    let (server, p) = setup().await;
    let base = server.uri();
    let to = "hello@harbor.example,alerts@harbor.example";
    Mock::given(method("GET"))
        .and(path("/emails/receiving"))
        .and(query_param("to", to))
        .and(query_param("after", "b2f1c3d4-0002-4a1b-9c2d-000000000002"))
        .and(header("authorization", format!("Bearer {KEY}").as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_json(json_fixture("receiving-page2.json", &base)))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/emails/receiving"))
        .and(query_param("to", to))
        .and(query_param_is_missing("after"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json_fixture("receiving-page1.json", &base)))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/emails"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json_fixture("sent.json", &base)))
        .mount(&server)
        .await;

    let mut store = Store::open_in_memory().unwrap();
    store.upsert_account(&account()).unwrap();
    assert_eq!(store.accounts().unwrap()[0].aliases, ["alerts@harbor.example"]);
    let boxes = p.list_mailboxes().await.unwrap();
    assert_eq!(boxes.iter().map(|m| m.role).collect::<Vec<_>>(), [MailboxRole::Inbox, MailboxRole::Sent]);
    for m in &boxes {
        store.upsert_mailbox(m).unwrap();
    }
    let reqs: Vec<_> = boxes.iter().map(|m| crate::delta_request(&store, m).unwrap()).collect();
    let deltas = p.sync_deltas(&reqs, 200).await.unwrap();
    assert_eq!(deltas[0].messages.len(), 3, "both pages of received mail");
    assert_eq!(deltas[0].backfill_done, Some(true));
    assert_eq!(deltas[0].token.as_deref(), Some("b2f1c3d4-0003-4a1b-9c2d-000000000003"));
    let inv = deltas[0].messages.iter().find(|m| m.subject == "Invoice #1042 question").unwrap();
    assert_eq!(inv.from, Some(Address::new(Some("Theo Marsh"), "theo@oakline.example")));
    assert_eq!(inv.cc[0].email, "billing@northwind.example");
    assert!(inv.has_attachments && inv.unread());
    assert_eq!(inv.date, 1_796_383_200);
    assert_eq!(inv.message_id.as_deref(), Some("inv-q-1@oakline.example"));
    // Sent keeps only this account's mail (the team may send from other domains).
    assert_eq!(deltas[1].messages.len(), 1);
    assert_eq!(deltas[1].messages[0].subject, "Re: Invoice #1042 question");
    assert!(deltas[1].messages[0].flags.seen);
    assert_eq!(deltas[1].messages[0].date, 1_796_384_712);
    for (m, d) in boxes.iter().zip(deltas) {
        crate::store_delta(&mut store, m, d).unwrap();
    }
    // Resend's list carries no In-Reply-To/References, so the sent reply is its own thread
    // until its source is fetched.
    assert_eq!(store.list(&ListFilter::AllInboxes, 50).unwrap().len(), 3);

    // Next pass: from the top until the newest id seen.
    Mock::given(method("GET"))
        .and(path("/emails/receiving"))
        .and(query_param_is_missing("after"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json_fixture("receiving-new.json", &base)))
        .mount(&server)
        .await;
    let inbox = &boxes[0];
    let req = crate::delta_request(&store, inbox).unwrap();
    assert_eq!(req.token.as_deref(), Some("b2f1c3d4-0003-4a1b-9c2d-000000000003"));
    let d = p.sync_deltas(&[req], 200).await.unwrap().remove(0);
    assert_eq!(d.mode, SyncMode::Token);
    assert_eq!(d.messages.len(), 1, "stops at the known newest id");
    assert_eq!(d.token.as_deref(), Some("b2f1c3d4-0004-4a1b-9c2d-000000000004"));
    crate::store_delta(&mut store, inbox, d).unwrap();
    assert_eq!(store.list(&ListFilter::AllInboxes, 50).unwrap().len(), 4);
}

#[tokio::test]
async fn backfill_continues_after_the_oldest_stored() {
    let (server, p) = setup().await;
    let base = server.uri();
    Mock::given(method("GET"))
        .and(path("/emails/receiving"))
        .and(query_param("after", "b2f1c3d4-0002-4a1b-9c2d-000000000002"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json_fixture("receiving-page2.json", &base)))
        .mount(&server)
        .await;
    let inbox = p.list_mailboxes().await.unwrap().remove(0);
    let req = DeltaRequest {
        mailbox: inbox,
        state: Default::default(),
        lowest_uid: None,
        token: None,
        oldest_date: None,
        oldest_remote_id: Some("b2f1c3d4-0002-4a1b-9c2d-000000000002".into()),
    };
    let d = p.backfill(&req, 100).await.unwrap();
    assert_eq!(d.messages.len(), 1);
    assert_eq!(d.backfill_done, Some(true));
}

#[tokio::test]
async fn body_from_the_raw_download_else_rebuilt() {
    let (server, p) = setup().await;
    let base = server.uri();
    Mock::given(method("GET"))
        .and(path("/emails/receiving/b2f1c3d4-0002-4a1b-9c2d-000000000002"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json_fixture("received-email.json", &base)))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/raw/b2f1c3d4-0002"))
        .and(query_param("Signature", "fixture"))
        .respond_with(ResponseTemplate::new(200).set_body_string(fixture("raw.eml", &base)))
        .mount(&server)
        .await;
    let inbox = p.list_mailboxes().await.unwrap().remove(0);
    let e: Email = serde_json::from_value(json_fixture("received-email.json", &base)).unwrap();
    let m = p.meta(&inbox.id, &e);
    let raw = p.fetch_raw(&m).await.unwrap();
    let body = crate::parse::body(&raw);
    assert!(body.text.contains("monthly or annual"));
    assert_eq!(crate::parse::parse(&raw).message_id.as_deref(), Some("inv-q-1@oakline.example"));
    // Without a download URL the JSON is turned into a message.
    let mut v = json_fixture("received-email.json", &base);
    v["raw"] = Value::Null;
    let rebuilt = rebuild(&v);
    let parsed = crate::parse::parse(&rebuilt);
    assert_eq!(parsed.subject, "Invoice #1042 question");
    assert!(crate::parse::body(&rebuilt).text.contains("Theo"));
}

#[tokio::test]
async fn send_through_the_api_with_threading_headers() {
    let (server, p) = setup().await;
    Mock::given(method("POST"))
        .and(path("/emails"))
        .and(header_exists("idempotency-key"))
        .and(body_partial_json(json!({
            "from": "Harbor <hello@harbor.example>",
            "to": ["Theo Marsh <theo@oakline.example>"],
            "bcc": ["audit@harbor.example"],
            "subject": "Re: Invoice #1042 question",
            "text": "Monthly. The annual plan is on the pricing page.",
            "headers": {"In-Reply-To": "<inv-q-1@oakline.example>", "References": "<inv-q-1@oakline.example>"}
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json_fixture("send-response.json", "")))
        .expect(1)
        .mount(&server)
        .await;
    let out = Outgoing {
        from: Address::new(Some("Harbor"), "hello@harbor.example"),
        to: vec![Address::new(Some("Theo Marsh"), "theo@oakline.example")],
        cc: vec![],
        bcc: vec![Address::new(None, "audit@harbor.example")],
        subject: "Re: Invoice #1042 question".into(),
        text: "Monthly. The annual plan is on the pricing page.".into(),
        html: None,
        attachments: vec![],
        in_reply_to: Some("inv-q-1@oakline.example".into()),
        references: vec!["inv-q-1@oakline.example".into()],
        send_at: None,
        provider_thread: None,
        message_id: None,
    };
    assert_eq!(p.send(&out).await.unwrap(), "c9a0d1e2-0003-4b2c-8d3e-000000000003");
}

#[tokio::test]
async fn bad_key_is_a_login_error_and_actions_stay_local() {
    let (server, p) = setup().await;
    Mock::given(method("GET"))
        .and(path("/emails/receiving"))
        .respond_with(ResponseTemplate::new(401).set_body_json(json_fixture("error-401.json", "")))
        .mount(&server)
        .await;
    let e = p.verify().await.unwrap_err();
    assert!(matches!(e, Error::Login(_)), "{e:?}");
    assert!(!format!("{p:?}").contains(KEY), "the key never shows in Debug");
    let op = pm_store::Op {
        id: 1,
        message: message_id(&AccountId::new("rs"), "x"),
        account: AccountId::new("rs"),
        action: pm_core::MailAction::MoveToRole { role: MailboxRole::Archive },
        mailbox: MailboxId::new("rs/inbox"),
        remote_name: "inbox".into(),
        uid: 0,
        remote_id: Some("x".into()),
        header_id: None,
        flags_before: Flags::default(),
        state: pm_store::OpState::Running,
        attempts: 1,
        dest: None,
        error: None,
        created_at: 0,
    };
    assert_eq!(p.apply(&[op]).await[0].as_ref().unwrap(), &Applied::Done(None));
}

#[test]
fn both_timestamp_forms() {
    assert_eq!(ts("2026-10-09T14:37:40.951Z"), 1_791_556_660);
    assert_eq!(ts("2026-04-03 22:13:42.674981+00"), 1_775_254_422);
    assert_eq!(ts("garbage"), 0);
}

#[test]
fn send_later_uses_scheduled_at() {
    let mut out = Outgoing {
        from: Address::new(None, "hello@harbor.example"),
        to: vec![Address::new(None, "theo@oakline.example")],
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
    assert!(super::send_body(&out).get("scheduled_at").is_none());
    out.send_at = Some(1_796_461_200); // Sat 5 Dec 2026 09:00 UTC
    assert_eq!(super::send_body(&out)["scheduled_at"], "2026-12-05T09:00:00Z");

    out.html = Some("<p>HTML</p>".into());
    out.attachments.push(pm_core::OutgoingAttachment {
        filename: "memo.pdf".into(),
        content_type: "application/pdf".into(),
        data: b"pdf".to_vec(),
    });
    let b = super::send_body(&out);
    assert_eq!(b["html"], "<p>HTML</p>");
    assert_eq!(b["attachments"][0]["filename"], "memo.pdf");
    assert_eq!(b["attachments"][0]["content"], "cGRm");
}

#[tokio::test]
async fn parses_and_downloads_resend_attachments() {
    let (server, p) = setup().await;
    let base = server.uri();
    Mock::given(method("GET"))
        .and(path("/emails/receiving/e1/attachments"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": [
                {
                    "id": "a1",
                    "filename": "invoice-1042.pdf",
                    "content_type": "application/pdf",
                    "content_disposition": "attachment",
                    "content_id": null,
                    "size": 48211
                }
            ]
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/emails/receiving/e1/attachments/a1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "a1",
            "download_url": format!("{base}/dl/a1?sig=1")
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/dl/a1"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"%PDF-1.7 resend"))
        .mount(&server)
        .await;

    let msg = MessageMeta {
        id: message_id(&AccountId::new("rs"), "e1"),
        account: AccountId::new("rs"),
        mailbox: MailboxId::new("rs/inbox"),
        uid: 0,
        remote_id: Some("e1".into()),
        message_id: None,
        in_reply_to: None,
        references: vec![],
        thread: ThreadId::new("e1"),
        from: None,
        to: vec![],
        cc: vec![],
        subject: "Invoice".into(),
        snippet: String::new(),
        date: 0,
        flags: Flags::default(),
        size: 0,
        has_attachments: true,
    };
    let atts = p.fetch_attachments(&msg).await.unwrap();
    assert_eq!(atts.len(), 1);
    assert_eq!(atts[0].filename, "invoice-1042.pdf");
    assert_eq!(atts[0].size, 48211);
    let bytes = p.fetch_attachment(&msg, &atts[0]).await.unwrap();
    assert_eq!(bytes, b"%PDF-1.7 resend");
}

#[tokio::test]
async fn send_429_returns_rate_limited_with_retry_after() {
    let (server, p) = setup().await;
    Mock::given(method("POST"))
        .and(path("/emails"))
        .respond_with(
            ResponseTemplate::new(429)
                .insert_header("retry-after", "42")
                .set_body_json(json!({"message": "Too many requests. You can only make 2 requests per second."})),
        )
        .mount(&server)
        .await;
    let out = Outgoing {
        from: Address::new(None, "hello@harbor.example"),
        to: vec![Address::new(None, "theo@oakline.example")],
        cc: vec![],
        bcc: vec![],
        subject: "Rate test".into(),
        text: "Hello".into(),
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
        Error::RateLimited { provider, host, retry_after_secs, .. } => {
            assert_eq!(provider, "Resend");
            assert_eq!(host, "api.resend.com");
            assert_eq!(retry_after_secs, 42);
        }
        other => panic!("expected RateLimited, got {other:?}"),
    }
}

#[tokio::test]
async fn lists_fetches_and_verifies_domains_with_records() {
    let (server, p) = setup().await;
    let base = server.uri();
    Mock::given(method("GET"))
        .and(path("/domains"))
        .and(header("authorization", format!("Bearer {KEY}").as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_json(json_fixture("domains-list.json", &base)))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/domains/dom-harbor-0001"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json_fixture("domain-detail-verified.json", &base)))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/domains/dom-northwind-0002/verify"))
        .and(header("authorization", format!("Bearer {KEY}").as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_json(json_fixture("domain-verify.json", &base)))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/domains/dom-northwind-0002"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json_fixture("domain-detail-pending.json", &base)))
        .expect(1)
        .mount(&server)
        .await;

    let domains = p.list_domains().await.unwrap();
    assert_eq!(domains.len(), 2);
    assert_eq!(domains[0].name, "harbor.example");
    assert!(domains[0].is_verified());
    assert_eq!(domains[1].name, "northwind.example");
    assert_eq!(domains[1].status, DomainStatus::Pending);

    let harbor = p.get_domain("dom-harbor-0001").await.unwrap();
    assert_eq!(harbor.records.len(), 3);
    assert_eq!(harbor.verified_label(), "Verified · MX & DKIM");

    let northwind = p.verify_domain("dom-northwind-0002").await.unwrap();
    assert_eq!(northwind.status, DomainStatus::Pending);
    assert_eq!(northwind.records.len(), 2);
    assert_eq!(northwind.pending_reason(), "MX record not detected");
    assert!(northwind.records[0].is_verified());
    assert!(!northwind.records[1].is_verified());
}

#[tokio::test]
async fn discovers_receiving_addresses_from_received_emails() {
    let (server, p) = setup().await;
    let base = server.uri();
    Mock::given(method("GET"))
        .and(path("/emails/receiving"))
        .and(query_param("limit", "50"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json_fixture("receiving-page1.json", &base)))
        .mount(&server)
        .await;

    let addrs = p.receiving_addresses().await.unwrap();
    assert!(!addrs.is_empty());
    assert!(addrs.contains(&"hello@harbor.example".to_owned()));
}

#[tokio::test]
async fn peek_inbox_short_circuits_and_parses_ratelimit_backpressure() {
    let (server, p) = setup().await;
    Mock::given(method("GET"))
        .and(path("/emails/receiving"))
        .and(query_param("limit", "1"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("ratelimit-limit", "10")
                .insert_header("ratelimit-remaining", "1")
                .insert_header("ratelimit-reset", "2")
                .set_body_json(json!({
                    "has_more": false,
                    "data": [{ "id": "known-newest", "subject": "Hi", "to": ["hello@harbor.example"] }]
                })),
        )
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/emails/receiving"))
        .and(query_param("limit", "100"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "has_more": false, "data": [] })))
        .expect(0)
        .mount(&server)
        .await;

    let inbox = p.list_mailboxes().await.unwrap().remove(0);
    let req = DeltaRequest {
        mailbox: inbox,
        state: Default::default(),
        lowest_uid: None,
        token: Some("known-newest".into()),
        oldest_date: None,
        oldest_remote_id: None,
    };
    let d = p.sync_inbox(&req, 200).await.unwrap();
    assert!(d.is_empty());
    let bp = d.backpressure.expect("backpressure parsed from ratelimit headers");
    assert_eq!(bp.remaining, 1);
    assert_eq!(bp.limit, 10);
    assert_eq!(bp.reset_secs, Some(2));
    assert!(bp.should_slow_down());
}
