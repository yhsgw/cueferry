//! Integration tests for M1: connect cueferryd, token management, and the client over a real socket.

use cueferry_core::auth::TokenManager;
use cueferry_core::store::{MemoryStore, TokenStore};
use cueferry_core::token::Tokens;
use cueferry_proto::client::{Client, ClientError};
use cueferry_proto::{ErrorCode, SeqCheck, SeqTracker};
use cueferryd::daemon::DaemonHandler;
use cueferryd::hub::Hub;
use cueferryd::runtime::{SOCKET_NAME, acquire_lock, bind_socket, own_uid, prepare_runtime_dir};
use cueferryd::server::serve;
use serde_json::json;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, ResponseTemplate};

const NOW: u64 = 10_000;

fn tokens(access: &str, expires_at: u64) -> Tokens {
    Tokens {
        access_token: access.into(),
        refresh_token: Some("R1".into()),
        expires_at,
        scope: "s".into(),
        authorized_at: 500,
    }
}

struct Daemon {
    path: PathBuf,
    hub: Arc<Hub>,
    task: tokio::task::JoinHandle<()>,
}

impl Daemon {
    fn stop(self) {
        self.task.abort();
    }
}

/// Start cueferryd under `base` (restart tests reuse the same `base`).
async fn start_daemon(
    base: &std::path::Path,
    generation: u64,
    mgr: Arc<TokenManager<MemoryStore>>,
) -> Daemon {
    let dir = prepare_runtime_dir(base).unwrap();
    let lock = acquire_lock(&dir).unwrap();
    let listener = bind_socket(&dir, &lock).unwrap();
    let hub = Arc::new(Hub::new(generation, json!({"playing": false}), 16));
    let (h, handler) = (hub.clone(), Arc::new(DaemonHandler::new(mgr)));
    let task = tokio::spawn(async move {
        let _lock = lock;
        serve(listener, handler, h, own_uid(), Duration::from_secs(5)).await;
    });
    Daemon {
        path: dir.join(SOCKET_NAME),
        hub,
        task,
    }
}

fn manager(server: &MockServer, store: Arc<MemoryStore>) -> Arc<TokenManager<MemoryStore>> {
    let clock = Arc::new(AtomicU64::new(NOW));
    Arc::new(TokenManager::new(
        store,
        cueferry_core::token::http_client(),
        format!("{}/api/token", server.uri()),
        "CID".into(),
        Box::new(move || clock.load(Ordering::SeqCst)),
    ))
}

fn refresh_ok(access: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({"access_token": access, "expires_in": 3600}))
}

#[tokio::test]
async fn concurrent_clients_cause_exactly_one_refresh() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(refresh_ok("A2").set_delay(Duration::from_millis(300)))
        .expect(1)
        .mount(&server)
        .await;
    let store = Arc::new(MemoryStore::default());
    store.save(&tokens("A1", NOW - 1)).unwrap();
    let base = tempfile::tempdir().unwrap();
    let d = start_daemon(base.path(), 1, manager(&server, store)).await;

    let mut tasks = Vec::new();
    for _ in 0..10 {
        let path = d.path.clone();
        tasks.push(tokio::spawn(async move {
            Client::new(path).read("auth.status", json!({})).await
        }));
    }
    for t in tasks {
        assert_eq!(t.await.unwrap().unwrap()["logged_in"], true);
    }
    d.stop();
}

#[tokio::test]
async fn relogin_during_refresh_wins_and_the_client_sees_a_logged_in_state() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(refresh_ok("STALE").set_delay(Duration::from_millis(400)))
        .mount(&server)
        .await;
    let store = Arc::new(MemoryStore::default());
    store.save(&tokens("A1", NOW - 1)).unwrap();
    let mgr = manager(&server, store.clone());
    let base = tempfile::tempdir().unwrap();
    let d = start_daemon(base.path(), 1, mgr.clone()).await;

    let path = d.path.clone();
    let client =
        tokio::spawn(async move { Client::new(path).read("auth.status", json!({})).await });
    tokio::time::sleep(Duration::from_millis(100)).await;
    mgr.replace_tokens(tokens("LOGIN-NEW", NOW + 3600))
        .await
        .unwrap();

    assert_eq!(client.await.unwrap().unwrap()["logged_in"], true);
    assert_eq!(mgr.access_token().await.unwrap(), "LOGIN-NEW");
    assert_eq!(store.load().unwrap().unwrap().access_token, "LOGIN-NEW");
    d.stop();
}

#[tokio::test]
async fn not_logged_in_is_reported_as_unauthenticated() {
    let server = MockServer::start().await;
    let base = tempfile::tempdir().unwrap();
    let d = start_daemon(
        base.path(),
        1,
        manager(&server, Arc::new(MemoryStore::default())),
    )
    .await;
    match Client::new(d.path.clone())
        .read("auth.status", json!({}))
        .await
        .unwrap_err()
    {
        ClientError::Server(b) => assert_eq!(b.code, ErrorCode::Unauthenticated),
        e => panic!("{e:?}"),
    }
    d.stop();
}

#[tokio::test]
async fn refresh_outage_is_reported_as_unavailable_and_keeps_the_tokens() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(503))
        .mount(&server)
        .await;
    let store = Arc::new(MemoryStore::default());
    let old = tokens("A1", NOW - 1);
    store.save(&old).unwrap();
    let base = tempfile::tempdir().unwrap();
    let d = start_daemon(base.path(), 1, manager(&server, store.clone())).await;
    match Client::new(d.path.clone())
        .read("auth.status", json!({}))
        .await
        .unwrap_err()
    {
        ClientError::Server(b) => assert_eq!(b.code, ErrorCode::Unavailable),
        e => panic!("{e:?}"),
    }
    assert_eq!(store.load().unwrap(), Some(old));
    d.stop();
}

#[tokio::test]
async fn restart_is_detected_by_generation_and_requires_a_new_snapshot() {
    let server = MockServer::start().await;
    let store = Arc::new(MemoryStore::default());
    store.save(&tokens("A1", NOW + 3600)).unwrap();
    let mgr = manager(&server, store);
    let base = tempfile::tempdir().unwrap();

    let d1 = start_daemon(base.path(), 1, mgr.clone()).await;
    let mut c1 = Client::new(d1.path.clone());
    let snap = c1.read("hub.status", json!({})).await.unwrap();
    let mut tracker = SeqTracker::new();
    tracker.reset(
        snap["generation"].as_u64().unwrap(),
        snap["seq"].as_u64().unwrap(),
    );
    d1.hub.publish(json!({"playing": true}));
    assert_eq!(tracker.check(1, 1), SeqCheck::Next);

    // After an abnormal exit (the lock is released and the socket file remains), restart with generation 2.
    let path = d1.path.clone();
    d1.stop();
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(
        path.exists(),
        "the stale socket must remain, to test that it is reclaimed"
    );
    let d2 = start_daemon(base.path(), 2, mgr).await;

    // A client on the old connection sees the new generation by reconnecting.
    let snap = c1.read("hub.status", json!({})).await.unwrap();
    assert_eq!(snap["generation"], 2);
    // The new generation's sequence number is not seen as a continuation by the old tracker, so it fetches again.
    assert_eq!(tracker.check(2, 1), SeqCheck::Resync);
    d2.stop();
}
