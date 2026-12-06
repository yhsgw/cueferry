//! `playback.skip_to`: play a chosen row of the queue by skipping forward to it (a fake Soloist over a real socket).

use cueferry_core::api::ApiClient;
use cueferry_core::auth::TokenManager;
use cueferry_core::store::{MemoryStore, TokenStore};
use cueferry_core::token::Tokens;
use cueferry_proto::ErrorCode;
use cueferry_proto::client::{Client, ClientError};
use cueferryd::daemon::DaemonHandler;
use cueferryd::hub::Hub;
use cueferryd::runtime::{SOCKET_NAME, acquire_lock, bind_socket, own_uid, prepare_runtime_dir};
use cueferryd::server::serve;
use cueferryd::soloist;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message;
use wiremock::MockServer;

fn now() -> u64 {
    cueferry_core::token::unix_now()
}

fn item(uri: &str, name: &str) -> Value {
    json!({"uri": uri, "entity_type": "track", "decorations": {
        "identity": {"name": name},
        "creators": [{"entity": {"decorations": {"identity": {"name": "Origa"}}}}],
        "playback": {"duration_ms": 200000}}})
}

fn snapshot() -> Value {
    json!({
        "type": "playback_state", "status": "playing",
        "item": item("spotify:track:cur", "current"),
        "position": {"position_ms": 1000, "timestamp_ms": 5, "speed": 1},
        "volume": 40, "is_active": true,
        "options": {"shuffle": false, "repeat": "off"}
    })
}

/// The upcoming queue the fake Soloist reports: q0..q3.
fn queue_changed() -> Value {
    let upcoming: Vec<Value> = (0..4)
        .map(|i| {
            json!({"uid": format!("u{i}"), "source": "queue",
                   "item": item(&format!("spotify:track:q{i}"), &format!("song {i}"))})
        })
        .collect();
    json!({"type": "queue_changed", "upcoming": upcoming})
}

struct Fake {
    dir: tempfile::TempDir,
    received: Arc<Mutex<Vec<Value>>>,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for Fake {
    fn drop(&mut self) {
        self.task.abort();
    }
}
impl Fake {
    fn skips(&self) -> usize {
        self.received
            .lock()
            .unwrap()
            .iter()
            .filter(|v| v["command"] == "skip_next")
            .count()
    }
}

/// `fail_skip_on`: the n-th (1-based) `skip_next` is answered with an error.
async fn fake_soloist(fail_skip_on: Option<usize>) -> Fake {
    let dir = tempfile::tempdir().unwrap();
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    std::fs::write(dir.path().join("ws.addr"), "127.0.0.1").unwrap();
    std::fs::write(
        dir.path().join("ws.port"),
        l.local_addr().unwrap().port().to_string(),
    )
    .unwrap();
    let received = Arc::new(Mutex::new(Vec::new()));
    let rec = received.clone();
    let task = tokio::spawn(async move {
        let mut skips = 0usize;
        loop {
            let (s, _) = l.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(s).await.unwrap();
            ws.send(Message::text(snapshot().to_string()))
                .await
                .unwrap();
            ws.send(Message::text(queue_changed().to_string()))
                .await
                .unwrap();
            while let Some(Ok(m)) = ws.next().await {
                if let Ok(t) = m.to_text() {
                    let v: Value = serde_json::from_str(t).unwrap();
                    rec.lock().unwrap().push(v.clone());
                    let fail = if v["command"] == "skip_next" {
                        skips += 1;
                        Some(skips) == fail_skip_on
                    } else {
                        false
                    };
                    let reply = if fail {
                        json!({"type": "error", "message": "nope"})
                    } else {
                        json!({"type": "command_result", "command": v["command"]})
                    };
                    ws.send(Message::text(reply.to_string())).await.unwrap();
                }
            }
        }
    });
    Fake {
        dir,
        received,
        task,
    }
}

struct Daemon {
    _base: tempfile::TempDir,
    hub: Arc<Hub>,
    path: PathBuf,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for Daemon {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn start(server: &MockServer, soloist_dir: PathBuf) -> Daemon {
    let store = Arc::new(MemoryStore::default());
    store
        .save(&Tokens {
            access_token: "A1".into(),
            refresh_token: Some("R1".into()),
            expires_at: now() + 3600,
            scope: "s".into(),
            authorized_at: now(),
        })
        .unwrap();
    let mgr = Arc::new(TokenManager::new(
        store,
        cueferry_core::token::http_client(),
        format!("{}/api/token", server.uri()),
        "CID".into(),
        Box::new(now),
    ));
    let api = Arc::new(ApiClient::new(
        mgr.clone(),
        cueferry_core::token::http_client(),
        server.uri(),
    ));
    let hub = Arc::new(Hub::new(1, json!({}), 4));
    let backend = soloist::spawn(soloist_dir, hub.clone());
    let handler = Arc::new(
        DaemonHandler::new(mgr)
            .with_api(api)
            .with_hub(hub.clone())
            .with_backend(backend),
    );
    let base = tempfile::tempdir().unwrap();
    let dir = prepare_runtime_dir(base.path()).unwrap();
    let lock = acquire_lock(&dir).unwrap();
    let listener = bind_socket(&dir, &lock).unwrap();
    let hub2 = hub.clone();
    let task = tokio::spawn(async move {
        let _lock = lock;
        serve(listener, handler, hub2, own_uid(), Duration::from_secs(5)).await;
    });
    Daemon {
        hub,
        path: dir.join(SOCKET_NAME),
        _base: base,
        task,
    }
}

/// Wait until the hub holds the four queue rows.
async fn queue_ready(d: &Daemon) {
    for _ in 0..200 {
        let (_, _, s) = d.hub.snapshot();
        if s["queue"].as_array().is_some_and(|q| q.len() == 4) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("the queue did not arrive: {:?}", d.hub.snapshot().2);
}

fn code_of(e: ClientError) -> (ErrorCode, String) {
    match e {
        ClientError::Server(b) => (b.code, b.message),
        e => panic!("{e:?}"),
    }
}

#[tokio::test]
async fn skipping_to_row_2_sends_exactly_three_skip_next() {
    let server = MockServer::start().await;
    let fake = fake_soloist(None).await;
    let d = start(&server, fake.dir.path().to_path_buf()).await;
    queue_ready(&d).await;
    let mut c = Client::new(d.path.clone());
    c.mutate(
        "playback.skip_to",
        json!({"index": 2, "uri": "spotify:track:q2"}),
    )
    .await
    .unwrap();
    assert_eq!(fake.skips(), 3);
    let cmds: Vec<String> = fake
        .received
        .lock()
        .unwrap()
        .iter()
        .map(|v| v["command"].as_str().unwrap().to_string())
        .collect();
    assert!(
        cmds.iter().all(|c| c == "skip_next"),
        "only skip_next is sent (no play, no queue edit): {cmds:?}"
    );
}

#[tokio::test]
async fn the_first_row_is_one_skip() {
    let server = MockServer::start().await;
    let fake = fake_soloist(None).await;
    let d = start(&server, fake.dir.path().to_path_buf()).await;
    queue_ready(&d).await;
    let mut c = Client::new(d.path.clone());
    c.mutate(
        "playback.skip_to",
        json!({"index": 0, "uri": "spotify:track:q0"}),
    )
    .await
    .unwrap();
    assert_eq!(fake.skips(), 1);
}

#[tokio::test]
async fn a_changed_queue_is_refused_without_sending_anything() {
    let server = MockServer::start().await;
    let fake = fake_soloist(None).await;
    let d = start(&server, fake.dir.path().to_path_buf()).await;
    queue_ready(&d).await;
    let mut c = Client::new(d.path.clone());
    // The screen showed another track at that row.
    let e = c
        .mutate(
            "playback.skip_to",
            json!({"index": 2, "uri": "spotify:track:other"}),
        )
        .await
        .unwrap_err();
    let (code, msg) = code_of(e);
    assert_eq!(code, ErrorCode::NotFound);
    assert!(msg.contains("queue"), "{msg}");
    // A row beyond the end of the queue.
    let e = c
        .mutate(
            "playback.skip_to",
            json!({"index": 9, "uri": "spotify:track:q2"}),
        )
        .await
        .unwrap_err();
    assert_eq!(code_of(e).0, ErrorCode::NotFound);
    assert_eq!(fake.skips(), 0);
}

#[tokio::test]
async fn bad_parameters_are_rejected_without_sending_anything() {
    let server = MockServer::start().await;
    let fake = fake_soloist(None).await;
    let d = start(&server, fake.dir.path().to_path_buf()).await;
    queue_ready(&d).await;
    let mut c = Client::new(d.path.clone());
    for p in [
        json!({}),
        json!({"index": 1}),
        json!({"uri": "spotify:track:q1"}),
        json!({"index": "1", "uri": "spotify:track:q1"}),
        json!({"index": -1, "uri": "spotify:track:q1"}),
        json!({"index": 1.5, "uri": "spotify:track:q1"}),
        json!({"index": 1, "uri": 7}),
        // The upper limit protects the shared Web API quota.
        json!({"index": 20, "uri": "spotify:track:q1"}),
    ] {
        let e = c.mutate("playback.skip_to", p.clone()).await.unwrap_err();
        assert_eq!(code_of(e).0, ErrorCode::BadRequest, "{p}");
    }
    assert_eq!(fake.skips(), 0);
}

#[tokio::test]
async fn a_failure_midway_stops_and_says_how_far_it_got() {
    let server = MockServer::start().await;
    let fake = fake_soloist(Some(2)).await;
    let d = start(&server, fake.dir.path().to_path_buf()).await;
    queue_ready(&d).await;
    let mut c = Client::new(d.path.clone());
    let e = c
        .mutate(
            "playback.skip_to",
            json!({"index": 3, "uri": "spotify:track:q3"}),
        )
        .await
        .unwrap_err();
    let (_, msg) = code_of(e);
    assert!(msg.contains("stopped after"), "{msg}");
    assert!(msg.contains('1'), "how many were done: {msg}");
    assert_eq!(fake.skips(), 2, "nothing is sent after the failed one");
}

#[tokio::test]
async fn without_a_hub_the_queue_cannot_be_checked_so_nothing_is_sent() {
    // A handler that has a backend but no state to check the row against.
    let server = MockServer::start().await;
    let fake = fake_soloist(None).await;
    let store = Arc::new(MemoryStore::default());
    let mgr = Arc::new(TokenManager::new(
        store,
        cueferry_core::token::http_client(),
        format!("{}/api/token", server.uri()),
        "CID".into(),
        Box::new(now),
    ));
    let hub = Arc::new(Hub::new(1, json!({}), 4));
    let backend = soloist::spawn(fake.dir.path().to_path_buf(), hub.clone());
    let handler = Arc::new(DaemonHandler::new(mgr).with_backend(backend));
    let base = tempfile::tempdir().unwrap();
    let dir = prepare_runtime_dir(base.path()).unwrap();
    let lock = acquire_lock(&dir).unwrap();
    let listener = bind_socket(&dir, &lock).unwrap();
    let task = tokio::spawn(async move {
        let _lock = lock;
        serve(listener, handler, hub, own_uid(), Duration::from_secs(5)).await;
    });
    let mut c = Client::new(dir.join(SOCKET_NAME));
    let e = c
        .mutate(
            "playback.skip_to",
            json!({"index": 0, "uri": "spotify:track:q0"}),
        )
        .await
        .unwrap_err();
    assert_eq!(code_of(e).0, ErrorCode::Unavailable);
    assert_eq!(fake.skips(), 0);
    task.abort();
}
