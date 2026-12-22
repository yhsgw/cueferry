//! `playback.play_tracks`: play a list of tracks (a fake Soloist over a real socket, and a fake Spotify for another device).

mod common;

use cueferry_proto::ErrorCode;
use cueferry_proto::client::{Client, ClientError};
use cueferryd::daemon::{DaemonHandler, RemoteRoute};
use cueferryd::hub::Hub;
use cueferryd::remote::spawn_poller;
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
            let auth = json!({"type": "auth_state", "logged_in": true, "is_active": true,
                              "device_name": "cueferry-soloist"});
            ws.send(Message::text(auth.to_string())).await.unwrap();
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

// ---- Soloist as the target, told through the Web API where in a list to start ----

const SOLOIST: &str = "cueferry-soloist";

/// The daemon as it really is: a fake Soloist, and the Web API for what its WebSocket cannot do.
async fn start_routed(server: &MockServer, soloist_dir: PathBuf) -> Daemon {
    let (mgr, api) = common::logged_in(server);
    let hub = Arc::new(Hub::new(1, json!({}), 4));
    let backend = soloist::spawn(soloist_dir, hub.clone());
    let (tx, _rx) = tokio::sync::watch::channel(None);
    let (_active_tx, active_rx) = tokio::sync::watch::channel(true);
    // Nobody watches, so it never polls.
    let (handle, _poller) = spawn_poller(
        api.clone(),
        tx,
        hub.clone(),
        Arc::new(std::sync::atomic::AtomicUsize::new(100)),
        Duration::from_secs(60),
        Duration::from_secs(60),
        active_rx,
    );
    let handler = Arc::new(
        DaemonHandler::new(mgr)
            .with_api(api)
            .with_hub(hub.clone())
            .with_backend(backend)
            .with_remote(RemoteRoute {
                soloist_hub: hub.clone(),
                handle,
            }),
    );
    let (base, path, task) = common::serve_on_socket(handler, hub.clone());
    let d = Daemon {
        hub,
        path,
        _base: base,
        task,
    };
    queue_ready(&d).await;
    d
}

fn device(id: &str, name: &str) -> Value {
    json!({"id": id, "name": name, "type": "Computer", "is_active": true, "is_restricted": false})
}

async fn mount_devices(server: &MockServer, devices: Vec<Value>) {
    Mock::given(method("GET"))
        .and(path("/me/player/devices"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"devices": devices})))
        .mount(server)
        .await;
}

async fn mount_play(server: &MockServer, r: ResponseTemplate) {
    Mock::given(method("PUT"))
        .and(path("/me/player/play"))
        .respond_with(r)
        .mount(server)
        .await;
}

/// The plays the fake Spotify received: the `device_id` and the body.
async fn plays(server: &MockServer) -> Vec<(String, Value)> {
    let all = server.received_requests().await.unwrap();
    all.iter()
        .filter(|r| r.method.as_str() == "PUT" && r.url.path() == "/me/player/play")
        .map(|r| {
            let id = r.url.query_pairs().find(|(k, _)| k == "device_id");
            (
                id.map(|(_, v)| v.into_owned()).unwrap_or_default(),
                serde_json::from_slice(&r.body).unwrap(),
            )
        })
        .collect()
}

fn from_playlist() -> Value {
    json!({"uris": ["spotify:track:a1", "spotify:track:b2"], "context": "spotify:playlist:PL"})
}

#[tokio::test]
async fn on_soloist_a_list_starts_at_the_row_and_nothing_is_queued() {
    let server = MockServer::start().await;
    mount_devices(
        &server,
        vec![device("room1", "Room"), device("solo1", SOLOIST)],
    )
    .await;
    mount_play(&server, ResponseTemplate::new(204)).await;
    let fake = fake_soloist(None).await;
    let d = start_routed(&server, fake.dir.path().to_path_buf()).await;
    let mut c = Client::new(d.path.clone());
    c.mutate("playback.play_tracks", from_playlist())
        .await
        .unwrap();
    let mut with_row = from_playlist();
    with_row["position"] = json!(120);
    c.mutate("playback.play_tracks", with_row).await.unwrap();
    // A list that is not a playlist or an album goes as its tracks.
    c.mutate(
        "playback.play_tracks",
        json!({"uris": ["spotify:track:a1", "spotify:track:b2"]}),
    )
    .await
    .unwrap();
    let to = |body: Value| ("solo1".to_string(), body);
    assert_eq!(
        plays(&server).await,
        [
            to(
                json!({"context_uri": "spotify:playlist:PL", "offset": {"uri": "spotify:track:a1"}})
            ),
            to(json!({"context_uri": "spotify:playlist:PL", "offset": {"position": 120}})),
            to(json!({"uris": ["spotify:track:a1", "spotify:track:b2"]})),
        ]
    );
    assert!(fake.sent().is_empty(), "{:?}", fake.sent());
}

const OVER_THE_WEBSOCKET: [&str; 2] = ["play:spotify:track:a1", "add_to_queue:spotify:track:b2"];

#[tokio::test]
async fn when_soloist_cannot_be_told_apart_the_list_goes_over_its_websocket() {
    for devices in [
        vec![device("room1", "Room")],
        vec![device("s1", SOLOIST), device("s2", SOLOIST)],
        vec![json!({"id": null, "name": SOLOIST, "is_restricted": false})],
        vec![json!({"id": "s1", "name": SOLOIST, "is_restricted": true})],
    ] {
        let server = MockServer::start().await;
        mount_devices(&server, devices.clone()).await;
        mount_play(&server, ResponseTemplate::new(204)).await;
        let fake = fake_soloist(None).await;
        let d = start_routed(&server, fake.dir.path().to_path_buf()).await;
        Client::new(d.path.clone())
            .mutate("playback.play_tracks", from_playlist())
            .await
            .unwrap();
        assert_eq!(fake.sent(), OVER_THE_WEBSOCKET, "{devices:?}");
        assert!(plays(&server).await.is_empty(), "{devices:?}");
    }
}

#[tokio::test]
async fn a_refused_play_goes_over_the_websocket_once() {
    for status in [400, 403, 404, 429] {
        let server = MockServer::start().await;
        mount_devices(&server, vec![device("solo1", SOLOIST)]).await;
        mount_play(&server, ResponseTemplate::new(status)).await;
        let fake = fake_soloist(None).await;
        let d = start_routed(&server, fake.dir.path().to_path_buf()).await;
        Client::new(d.path.clone())
            .mutate("playback.play_tracks", from_playlist())
            .await
            .unwrap();
        assert_eq!(plays(&server).await.len(), 1, "{status}");
        assert_eq!(fake.sent(), OVER_THE_WEBSOCKET, "{status}");
    }
}

#[tokio::test]
async fn a_play_that_may_have_started_is_never_repeated() {
    let server = MockServer::start().await;
    mount_devices(&server, vec![device("solo1", SOLOIST)]).await;
    mount_play(&server, ResponseTemplate::new(502)).await;
    let fake = fake_soloist(None).await;
    let d = start_routed(&server, fake.dir.path().to_path_buf()).await;
    let r = Client::new(d.path.clone())
        .mutate("playback.play_tracks", from_playlist())
        .await;
    assert!(r.is_err());
    assert_eq!(plays(&server).await.len(), 1);
    assert!(fake.sent().is_empty(), "{:?}", fake.sent());
}

#[tokio::test]
async fn a_slow_device_list_does_not_hold_the_playback_up() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/me/player/devices"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"devices": [device("solo1", SOLOIST)]}))
                .set_delay(Duration::from_secs(20)),
        )
        .mount(&server)
        .await;
    let fake = fake_soloist(None).await;
    let d = start_routed(&server, fake.dir.path().to_path_buf()).await;
    // The server of the tests gives a request 5 seconds.
    Client::new(d.path.clone())
        .mutate("playback.play_tracks", from_playlist())
        .await
        .unwrap();
    assert_eq!(fake.sent(), OVER_THE_WEBSOCKET);
}

#[tokio::test]
async fn a_bad_context_or_position_is_refused_before_anything_is_sent() {
    let server = MockServer::start().await;
    mount_devices(&server, vec![device("solo1", SOLOIST)]).await;
    mount_play(&server, ResponseTemplate::new(204)).await;
    let fake = fake_soloist(None).await;
    let d = start_routed(&server, fake.dir.path().to_path_buf()).await;
    for (key, value) in [
        ("context", json!(7)),
        ("context", json!("spotify:track:a1")),
        // Spotify starts only an album or a playlist at a row.
        ("context", json!("spotify:artist:AR")),
        ("position", json!(-1)),
        ("position", json!("3")),
    ] {
        let mut p = from_playlist();
        p[key] = value;
        let e = Client::new(d.path.clone())
            .mutate("playback.play_tracks", p.clone())
            .await
            .unwrap_err();
        assert_eq!(code_of(e).0, ErrorCode::BadRequest, "{p}");
    }
    assert!(plays(&server).await.is_empty() && fake.sent().is_empty());
}
