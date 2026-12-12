//! `playback.play_tracks`: play a list of tracks (a fake Soloist over a real socket, and a fake Spotify for another device).

mod common;

use cueferry_proto::ErrorCode;
use cueferry_proto::client::{Client, ClientError};
use cueferryd::daemon::DaemonHandler;
use cueferryd::hub::Hub;
use cueferryd::soloist;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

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
    /// The commands received, as `command` or `command:uri`.
    fn sent(&self) -> Vec<String> {
        self.received
            .lock()
            .unwrap()
            .iter()
            .filter(|v| v["type"] == "command")
            .map(|v| match v["uri"].as_str() {
                Some(u) => format!("{}:{u}", v["command"].as_str().unwrap()),
                None => v["command"].as_str().unwrap().to_string(),
            })
            .collect()
    }
}

/// `fail_queue_on`: the n-th (1-based) `add_to_queue` is answered with an error.
async fn fake_soloist(fail_queue_on: Option<usize>) -> Fake {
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
                    let fail = if v["command"] == "add_to_queue" {
                        skips += 1;
                        Some(skips) == fail_queue_on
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
    let (mgr, api) = common::logged_in(server);
    let hub = Arc::new(Hub::new(1, json!({}), 4));
    let backend = soloist::spawn(soloist_dir, hub.clone());
    let handler = Arc::new(
        DaemonHandler::new(mgr)
            .with_api(api)
            .with_hub(hub.clone())
            .with_backend(backend),
    );
    let hub2 = hub.clone();
    let (base, path, task) = common::serve_on_socket(handler, hub2);
    Daemon {
        hub,
        path,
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

/// The command the daemon sends to the fake Soloist: `{"type":"command","command":..., ...params}` (checked below).
#[tokio::test]
async fn on_soloist_the_first_track_plays_and_the_rest_are_queued_in_order() {
    let server = MockServer::start().await;
    let fake = fake_soloist(None).await;
    let d = start(&server, fake.dir.path().to_path_buf()).await;
    queue_ready(&d).await;
    let mut c = Client::new(d.path.clone());
    c.mutate(
        "playback.play_tracks",
        json!({"uris": ["spotify:track:a1", "spotify:track:b2", "spotify:track:c3"]}),
    )
    .await
    .unwrap();
    assert_eq!(
        fake.sent(),
        [
            "play:spotify:track:a1",
            "add_to_queue:spotify:track:b2",
            "add_to_queue:spotify:track:c3"
        ]
    );
}

#[tokio::test]
async fn a_single_track_is_just_a_play() {
    let server = MockServer::start().await;
    let fake = fake_soloist(None).await;
    let d = start(&server, fake.dir.path().to_path_buf()).await;
    queue_ready(&d).await;
    Client::new(d.path.clone())
        .mutate(
            "playback.play_tracks",
            json!({"uris": ["spotify:track:a1"]}),
        )
        .await
        .unwrap();
    assert_eq!(fake.sent(), ["play:spotify:track:a1"]);
}

#[tokio::test]
async fn bad_lists_are_rejected_without_sending_anything() {
    let server = MockServer::start().await;
    let fake = fake_soloist(None).await;
    let d = start(&server, fake.dir.path().to_path_buf()).await;
    queue_ready(&d).await;
    let mut c = Client::new(d.path.clone());
    let too_many: Vec<String> = (0..=cueferry_proto::PLAY_TRACKS_MAX)
        .map(|i| format!("spotify:track:t{i}"))
        .collect();
    for p in [
        json!({}),
        json!({"uris": []}),
        json!({"uris": "spotify:track:a1"}),
        json!({"uris": [7]}),
        json!({"uris": ["spotify:album:abc"]}),
        json!({"uris": ["spotify:track:ok", "nope"]}),
        json!({"uris": too_many}),
    ] {
        let e = c
            .mutate("playback.play_tracks", p.clone())
            .await
            .unwrap_err();
        assert_eq!(code_of(e).0, ErrorCode::BadRequest, "{p}");
    }
    assert!(fake.sent().is_empty());
}

#[tokio::test]
async fn a_malformed_uri_is_named_by_its_position() {
    let server = MockServer::start().await;
    let fake = fake_soloist(None).await;
    let d = start(&server, fake.dir.path().to_path_buf()).await;
    queue_ready(&d).await;
    let e = Client::new(d.path.clone())
        .mutate(
            "playback.play_tracks",
            json!({"uris": ["spotify:track:ok", "spotify:track:ok2", "spotify:track:"]}),
        )
        .await
        .unwrap_err();
    let (code, msg) = code_of(e);
    assert_eq!(code, ErrorCode::BadRequest);
    assert!(msg.contains("uris[2]"), "{msg}");
    assert!(
        fake.sent().is_empty(),
        "nothing is played when one URI is bad"
    );
}

#[tokio::test]
async fn a_failure_while_queueing_stops_and_says_how_far_it_got() {
    let server = MockServer::start().await;
    let fake = fake_soloist(Some(2)).await;
    let d = start(&server, fake.dir.path().to_path_buf()).await;
    queue_ready(&d).await;
    let e = Client::new(d.path.clone())
        .mutate(
            "playback.play_tracks",
            json!({"uris": ["spotify:track:a", "spotify:track:b", "spotify:track:c", "spotify:track:d"]}),
        )
        .await
        .unwrap_err();
    let (_, msg) = code_of(e);
    assert!(msg.contains("queued"), "{msg}");
    // Played the first, queued the second, the third failed, the fourth is not sent.
    assert_eq!(
        fake.sent(),
        [
            "play:spotify:track:a",
            "add_to_queue:spotify:track:b",
            "add_to_queue:spotify:track:c"
        ]
    );
}

/// `queue.add` of a track while Soloist is the target goes over its WebSocket and costs no Web API request.
#[tokio::test]
async fn queue_add_goes_to_soloist_while_it_is_active() {
    let server = MockServer::start().await;
    let fake = fake_soloist(None).await;
    let d = start(&server, fake.dir.path().to_path_buf()).await;
    queue_ready(&d).await;
    Client::new(d.path.clone())
        .mutate("queue.add", json!({"uri": "spotify:track:a1"}))
        .await
        .unwrap();
    assert_eq!(fake.sent(), ["add_to_queue:spotify:track:a1"]);
    assert!(server.received_requests().await.unwrap().is_empty());
}

/// Soloist takes track URIs only, so an episode still goes through the Web API.
#[tokio::test]
async fn queue_add_of_an_episode_uses_the_web_api() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/me/player/queue"))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    let fake = fake_soloist(None).await;
    let d = start(&server, fake.dir.path().to_path_buf()).await;
    queue_ready(&d).await;
    Client::new(d.path.clone())
        .mutate("queue.add", json!({"uri": "spotify:episode:e1"}))
        .await
        .unwrap();
    assert!(fake.sent().is_empty(), "{:?}", fake.sent());
}

/// A refusal by Soloist is reported; the track is not sent a second time through the Web API.
#[tokio::test]
async fn a_refused_queue_add_is_not_retried_on_the_web_api() {
    let server = MockServer::start().await;
    let fake = fake_soloist(Some(1)).await;
    let d = start(&server, fake.dir.path().to_path_buf()).await;
    queue_ready(&d).await;
    let e = Client::new(d.path.clone())
        .mutate("queue.add", json!({"uri": "spotify:track:a1"}))
        .await
        .unwrap_err();
    assert!(code_of(e).1.contains("nope"));
    assert!(server.received_requests().await.unwrap().is_empty());
}
