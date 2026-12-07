#![allow(clippy::unwrap_used)]

use std::sync::atomic::{AtomicUsize, Ordering};

use wiremock::matchers::{body_partial_json, header, method, path};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

use super::*;
use crate::PairingState;
use crate::pkce::challenge_for;

fn device() -> DeviceInfo {
    DeviceInfo { name: "Test Mac".into(), model: "Mac16,1".into(), os: "macOS 27.2".into(), app_version: "0.1.0".into() }
}

fn tokens(access: &str, refresh: &str) -> serde_json::Value {
    serde_json::json!({ "access_token": access, "refresh_token": refresh, "device_id": "dev-1", "expires_in": 900 })
}

fn me_json() -> serde_json::Value {
    serde_json::json!({
        "user": { "id": "u-1", "email": "alex@lakeside.example", "name": "Alex Rivera" },
        "plan": "free",
        "plan_limits": { "devices": 2, "mailboxes": 3, "provider_rules": 10 },
        "founder": false,
        "devices_used": 1
    })
}

/// Checks the PKCE verifier the client sends against the challenge the site was given.
struct ExchangeResponder {
    challenge: String,
}

impl Respond for ExchangeResponder {
    fn respond(&self, req: &Request) -> ResponseTemplate {
        let body: serde_json::Value = serde_json::from_slice(&req.body).unwrap();
        let verifier = body["code_verifier"].as_str().unwrap_or_default();
        if body["code"] != "one-time-code" || challenge_for(verifier) != self.challenge {
            return ResponseTemplate::new(400).set_body_json(serde_json::json!({ "error": "invalid_grant" }));
        }
        assert_eq!(body["device"]["name"], "Test Mac");
        ResponseTemplate::new(200).set_body_json(tokens("access-1", "refresh-1"))
    }
}

async fn signed_in(server: &MockServer) -> (Client, TokenStore) {
    let store = TokenStore::memory(Flavor::Staging);
    let client = Client::with_base(server.uri(), store.clone()).unwrap();
    let attempt = SignIn::start(Flavor::Staging, "Test Mac").unwrap();
    Mock::given(method("POST"))
        .and(path("/v1/auth/app/exchange"))
        .respond_with(ExchangeResponder { challenge: attempt.challenge.clone() })
        .mount(server)
        .await;
    let cb = attempt.accept_callback(&format!("penmail-dev://auth/callback?code=one-time-code&state={}", attempt.state)).unwrap();
    client.exchange(&attempt, &cb, &device()).await.unwrap();
    (client, store)
}

#[tokio::test]
async fn sign_in_round_trip_stores_refresh_token_and_reads_me() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/me"))
        .and(header("authorization", "Bearer access-1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(me_json()))
        .expect(1)
        .mount(&server)
        .await;
    let (client, store) = signed_in(&server).await;
    assert!(store.has_session());
    let (refresh, dev) = store.load().unwrap().unwrap();
    assert_eq!((refresh.as_str(), dev.as_deref()), ("refresh-1", Some("dev-1")));
    let me = client.me().await.unwrap();
    assert_eq!(me.user.email, "alex@lakeside.example");
    assert_eq!(me.plan_limits.mailboxes, Some(3));
    assert!(!me.is_plus());
}

#[tokio::test]
async fn a_wrong_verifier_is_refused() {
    let server = MockServer::start().await;
    let store = TokenStore::memory(Flavor::Staging);
    let client = Client::with_base(server.uri(), store.clone()).unwrap();
    let real = SignIn::start(Flavor::Staging, "Test Mac").unwrap();
    let attacker = SignIn::start(Flavor::Staging, "Test Mac").unwrap();
    Mock::given(method("POST"))
        .and(path("/v1/auth/app/exchange"))
        .respond_with(ExchangeResponder { challenge: real.challenge.clone() })
        .mount(&server)
        .await;
    let cb = attacker.accept_callback(&format!("penmail-dev://auth/callback?code=one-time-code&state={}", attacker.state)).unwrap();
    let err = client.exchange(&attacker, &cb, &device()).await.unwrap_err();
    assert!(matches!(err, Error::Api { status: 400, .. }), "{err:?}");
    assert!(!store.has_session());
}

#[tokio::test]
async fn refreshes_on_401_and_rotates_the_refresh_token() {
    let server = MockServer::start().await;
    let (client, store) = signed_in(&server).await;
    // The first access token is rejected (say, revoked key); the refresh gives a new pair.
    Mock::given(method("GET"))
        .and(path("/v1/me"))
        .and(header("authorization", "Bearer access-1"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/auth/refresh"))
        .and(body_partial_json(serde_json::json!({ "refresh_token": "refresh-1" })))
        .respond_with(ResponseTemplate::new(200).set_body_json(tokens("access-2", "refresh-2")))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1/me"))
        .and(header("authorization", "Bearer access-2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(me_json()))
        .mount(&server)
        .await;
    assert_eq!(client.me().await.unwrap().user.id, "u-1");
    assert_eq!(store.load().unwrap().unwrap().0.as_str(), "refresh-2");
}

#[tokio::test]
async fn a_new_launch_refreshes_from_the_keychain() {
    let server = MockServer::start().await;
    let (_, store) = signed_in(&server).await;
    // A fresh client (next launch) has no access token, only the stored refresh token.
    let client = Client::with_base(server.uri(), store.clone()).unwrap();
    Mock::given(method("POST"))
        .and(path("/v1/auth/refresh"))
        .respond_with(ResponseTemplate::new(200).set_body_json(tokens("access-9", "refresh-9")))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1/me"))
        .and(header("authorization", "Bearer access-9"))
        .respond_with(ResponseTemplate::new(200).set_body_json(me_json()))
        .expect(2)
        .mount(&server)
        .await;
    client.me().await.unwrap();
    // The second call reuses the cached access token: no second refresh.
    client.me().await.unwrap();
}

#[tokio::test]
async fn a_refused_refresh_signs_out() {
    let server = MockServer::start().await;
    let (_, store) = signed_in(&server).await;
    let client = Client::with_base(server.uri(), store.clone()).unwrap();
    Mock::given(method("POST"))
        .and(path("/v1/auth/refresh"))
        .respond_with(ResponseTemplate::new(401).set_body_json(serde_json::json!({ "error": "token_reused" })))
        .mount(&server)
        .await;
    assert!(matches!(client.me().await, Err(Error::SignedOut)));
    assert!(!store.has_session());
}

#[tokio::test]
async fn sign_out_revokes_and_forgets() {
    let server = MockServer::start().await;
    let (client, store) = signed_in(&server).await;
    let hits = std::sync::Arc::new(AtomicUsize::new(0));
    let h = hits.clone();
    Mock::given(method("POST"))
        .and(path("/v1/auth/logout"))
        .respond_with(move |_: &Request| {
            h.fetch_add(1, Ordering::SeqCst);
            ResponseTemplate::new(204)
        })
        .mount(&server)
        .await;
    client.sign_out().await.unwrap();
    assert_eq!(hits.load(Ordering::SeqCst), 1);
    assert!(!store.has_session());
    assert!(matches!(client.me().await, Err(Error::SignedOut)));
}

#[tokio::test]
async fn vault_conflict_and_limits() {
    let server = MockServer::start().await;
    let (client, _) = signed_in(&server).await;
    Mock::given(method("GET")).and(path("/v1/vault")).respond_with(ResponseTemplate::new(404)).mount(&server).await;
    assert_eq!(client.vault().await.unwrap(), None);
    Mock::given(method("PUT"))
        .and(path("/v1/vault"))
        .and(header("if-match", "3"))
        .respond_with(ResponseTemplate::new(409))
        .mount(&server)
        .await;
    assert!(matches!(client.put_vault(3, "AAAA", None).await, Err(Error::VaultConflict)));
    Mock::given(method("POST"))
        .and(path("/v1/limits/mailbox"))
        .and(body_partial_json(serde_json::json!({ "count": 4 })))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({ "allowed": false, "limit": 3 })))
        .mount(&server)
        .await;
    assert_eq!(client.check_mailbox_limit(4).await.unwrap(), LimitCheck { allowed: false, limit: Some(3) });
}

#[tokio::test]
async fn api_errors_carry_the_message() {
    let server = MockServer::start().await;
    let (client, _) = signed_in(&server).await;
    Mock::given(method("GET"))
        .and(path("/v1/devices"))
        .respond_with(
            ResponseTemplate::new(503).set_body_json(serde_json::json!({ "error": "unavailable", "message": "Down for maintenance" })),
        )
        .mount(&server)
        .await;
    match client.devices().await.unwrap_err() {
        Error::Api { status, code, message } => {
            assert_eq!((status, code.as_deref(), message.as_str()), (503, Some("unavailable"), "Down for maintenance"));
        }
        e => panic!("{e:?}"),
    }
}

#[test]
fn flavors() {
    assert_eq!(Flavor::Staging.client_id(), "penmail-dev");
    assert_eq!(Flavor::Staging.url_scheme(), "penmail-dev");
    assert_eq!(Flavor::Production.default_api_base(), "https://api.pentelic.ai");
    assert_eq!(Flavor::Staging.default_api_base(), "https://api-staging.pentelic.ai");
    assert_eq!(Flavor::Staging.bundle_id(), "ai.pentelic.penmail.dev");
}

#[tokio::test]
async fn device_limit_at_sign_in_is_its_own_error() {
    let server = MockServer::start().await;
    let store = TokenStore::memory(Flavor::Staging);
    let client = Client::with_base(server.uri(), store.clone()).unwrap();
    let attempt = SignIn::start(Flavor::Staging, "Test Mac").unwrap();
    Mock::given(method("POST"))
        .and(path("/v1/auth/app/exchange"))
        .respond_with(ResponseTemplate::new(403).set_body_json(serde_json::json!({ "error": "device_limit", "limit": 2 })))
        .mount(&server)
        .await;
    let cb = attempt.accept_callback(&format!("penmail-dev://auth/callback?code=c0de1234&state={}", attempt.state)).unwrap();
    assert!(matches!(client.exchange(&attempt, &cb, &device()).await, Err(Error::DeviceLimit { limit: 2 })));
    assert!(!store.has_session());
}

#[tokio::test]
async fn devices_rules_billing_and_crash() {
    let server = MockServer::start().await;
    let (client, _) = signed_in(&server).await;
    Mock::given(method("DELETE")).and(path("/v1/devices/dev-2")).respond_with(ResponseTemplate::new(204)).expect(1).mount(&server).await;
    client.remove_device("dev-2").await.unwrap();
    Mock::given(method("POST"))
        .and(path("/v1/limits/rules"))
        .and(body_partial_json(serde_json::json!({ "count": 11 })))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({ "allowed": false, "limit": 10 })))
        .mount(&server)
        .await;
    assert_eq!(client.check_rules_limit(11).await.unwrap(), LimitCheck { allowed: false, limit: Some(10) });
    Mock::given(method("POST"))
        .and(path("/v1/billing/checkout"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(serde_json::json!({ "url": "https://sandbox.polar.example/c/1", "founder": true })),
        )
        .mount(&server)
        .await;
    assert_eq!(client.checkout_url().await.unwrap(), "https://sandbox.polar.example/c/1");
    Mock::given(method("POST"))
        .and(path("/v1/billing/portal"))
        .respond_with(ResponseTemplate::new(404).set_body_json(serde_json::json!({ "error": "no_billing_account" })))
        .mount(&server)
        .await;
    assert!(matches!(client.portal_url().await, Err(Error::Api { status: 404, .. })));
    // Crash reports carry no token.
    struct NoAuth;
    impl Respond for NoAuth {
        fn respond(&self, req: &Request) -> ResponseTemplate {
            assert!(!req.headers.contains_key("authorization"));
            ResponseTemplate::new(201).set_body_json(serde_json::json!({ "id": "x" }))
        }
    }
    Mock::given(method("POST")).and(path("/v1/crash")).respond_with(NoAuth).expect(1).mount(&server).await;
    client.crash(&serde_json::json!({ "app_version": "0.1.0", "os": "macOS", "model": "Mac", "stack": "boom" })).await.unwrap();
}

#[tokio::test]
async fn pairing_calls() {
    let server = MockServer::start().await;
    let (client, _) = signed_in(&server).await;
    let slot = |state: &str| serde_json::json!({ "id": "p1", "state": state, "device_name": "Studio", "responder_key": "AAAA", "expires_in": 280 });
    Mock::given(method("POST"))
        .and(path("/v1/pairing"))
        .and(body_partial_json(serde_json::json!({ "device_name": "Test Mac" })))
        .respond_with(ResponseTemplate::new(201).set_body_json(serde_json::json!({ "id": "p1", "expires_in": 300 })))
        .mount(&server)
        .await;
    assert_eq!(client.pairing_open(&[1; 32], "Test Mac").await.unwrap(), "p1");
    Mock::given(method("GET"))
        .and(path("/v1/pairing"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!([slot("waiting")])))
        .mount(&server)
        .await;
    assert_eq!(client.pairings().await.unwrap()[0].state, PairingState::Waiting);
    Mock::given(method("POST"))
        .and(path("/v1/pairing/p1/reveal"))
        .respond_with(ResponseTemplate::new(200).set_body_json(slot("revealed")))
        .mount(&server)
        .await;
    let p = client.pairing_reveal("p1", &[2; 32]).await.unwrap();
    assert_eq!((p.state, p.responder_key.as_deref()), (PairingState::Revealed, Some("AAAA")));
    Mock::given(method("GET")).and(path("/v1/pairing/gone")).respond_with(ResponseTemplate::new(404)).mount(&server).await;
    assert_eq!(client.pairing("gone").await.unwrap(), None);
    Mock::given(method("DELETE")).and(path("/v1/pairing/gone")).respond_with(ResponseTemplate::new(404)).mount(&server).await;
    client.pairing_cancel("gone").await.unwrap();
}

#[tokio::test]
async fn reports_the_app_version() {
    let server = MockServer::start().await;
    let (client, _) = signed_in(&server).await;
    let ua = format!("Penmail/{}", crate::APP_VERSION);
    Mock::given(method("POST"))
        .and(path("/v1/activity/ping"))
        .and(header("user-agent", ua.as_str()))
        .and(body_partial_json(serde_json::json!({ "app_version": crate::APP_VERSION })))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    client.ping().await.unwrap();
    assert!(!crate::APP_VERSION.is_empty());
}

#[tokio::test]
async fn forget_clears_local_session_without_network() {
    let server = MockServer::start().await;
    let (client, store) = signed_in(&server).await;
    assert!(client.has_session());
    assert!(store.has_session());
    client.forget().await.unwrap();
    assert!(!client.has_session());
    assert!(!store.has_session());
}
