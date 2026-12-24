//! Integration tests: cueferryd with a (fake) Soloist and subscriptions over a real socket.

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
use wiremock::matchers::{body_json, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn snapshot() -> Value {
    json!({
        "type": "playback_state", "status": "paused",
        "item": {"uri": "spotify:track:4L", "entity_type": "track", "decorations": {
            "identity": {"name": "date of rebirth"},
            "creators": [{"entity": {"decorations": {"identity": {"name": "Origa"}}}}],
            "playback": {"duration_ms": 277881}}},
        "position": {"position_ms": 1000, "timestamp_ms": 5, "speed": 0},
        "volume": 40, "is_active": true,
        "options": {"shuffle": false, "repeat": "off"}
    })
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

async fn fake_soloist() -> Fake {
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
        loop {
            let (s, _) = l.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(s).await.unwrap();
            ws.send(Message::text(snapshot().to_string()))
                .await
                .unwrap();
            while let Some(Ok(m)) = ws.next().await {
                if let Ok(t) = m.to_text() {
                    let v: Value = serde_json::from_str(t).unwrap();
                    rec.lock().unwrap().push(v.clone());
                    let reply = if v["command"] == "reject_me" {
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
    let handler = Arc::new(DaemonHandler::new(mgr).with_api(api).with_backend(backend));
    let hub2 = hub.clone();
    let (base, path, task) = common::serve_on_socket(handler, hub2);
    Daemon {
        hub,
        path,
        _base: base,
        task,
    }
}

async fn connected(c: &mut Client) {
    for _ in 0..100 {
        let v = c.mutate("hub.status", json!({})).await.unwrap();
        if v["seq"].as_u64().unwrap_or(0) >= 2 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    panic!("cannot connect to the backend");
}

fn code_of(e: ClientError) -> ErrorCode {
    match e {
        ClientError::Server(b) => b.code,
        e => panic!("{e:?}"),
    }
}

#[tokio::test]
async fn transport_controls_are_sent_to_the_backend() {
    let server = MockServer::start().await;
    let fake = fake_soloist().await;
    let d = start(&server, fake.dir.path().to_path_buf()).await;
    let mut c = Client::new(d.path.clone());
    connected(&mut c).await;

    c.mutate("playback.pause", json!({})).await.unwrap();
    c.mutate("playback.play", json!({})).await.unwrap();
    c.mutate("playback.play", json!({"uri": "spotify:track:2U"}))
        .await
        .unwrap();
    c.mutate(
        "playback.play",
        json!({"uri": "spotify:album:0ETFjACtuP2ADo6LFhL6HN"}),
    )
    .await
    .unwrap();
    c.mutate("playback.next", json!({})).await.unwrap();
    c.mutate("playback.prev", json!({})).await.unwrap();
    c.mutate("playback.seek", json!({"position_ms": 60000}))
        .await
        .unwrap();
    c.mutate("playback.volume", json!({"volume": 55}))
        .await
        .unwrap();
    c.mutate("playback.shuffle", json!({"enabled": true}))
        .await
        .unwrap();

    let got = fake.received.lock().unwrap().clone();
    let cmds: Vec<(&str, &Value)> = got
        .iter()
        .map(|v| (v["command"].as_str().unwrap(), v))
        .collect();
    assert_eq!(
        cmds.iter().map(|c| c.0).collect::<Vec<_>>(),
        [
            "pause",
            "play",
            "play",
            "play",
            "skip_next",
            "skip_prev",
            "seek",
            "set_volume",
            "set_shuffle"
        ]
    );
    assert_eq!(cmds[2].1["uri"], "spotify:track:2U");
    assert_eq!(cmds[3].1["uri"], "spotify:album:0ETFjACtuP2ADo6LFhL6HN");
    assert_eq!(cmds[6].1["position_ms"], 60000);
    assert_eq!(cmds[7].1["volume"], 55);
    assert_eq!(cmds[8].1["enabled"], true);
}

#[tokio::test]
async fn repeat_modes_map_to_the_two_backend_switches() {
    let server = MockServer::start().await;
    let fake = fake_soloist().await;
    let d = start(&server, fake.dir.path().to_path_buf()).await;
    let mut c = Client::new(d.path.clone());
    connected(&mut c).await;
    c.mutate("playback.repeat", json!({"mode": "context"}))
        .await
        .unwrap();
    c.mutate("playback.repeat", json!({"mode": "track"}))
        .await
        .unwrap();
    c.mutate("playback.repeat", json!({"mode": "off"}))
        .await
        .unwrap();
    let got = fake.received.lock().unwrap().clone();
    let flat: Vec<(String, bool)> = got
        .iter()
        .map(|v| {
            (
                v["command"].as_str().unwrap().to_string(),
                v["enabled"].as_bool().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        flat,
        [
            ("set_repeat_track".into(), false),
            ("set_repeat_context".into(), true),
            ("set_repeat_context".into(), false),
            ("set_repeat_track".into(), true),
            ("set_repeat_context".into(), false),
            ("set_repeat_track".into(), false),
        ]
    );
}

#[tokio::test]
async fn invalid_arguments_are_rejected_before_reaching_the_backend() {
    let server = MockServer::start().await;
    let fake = fake_soloist().await;
    let d = start(&server, fake.dir.path().to_path_buf()).await;
    let mut c = Client::new(d.path.clone());
    connected(&mut c).await;
    for (m, p) in [
        ("playback.volume", json!({"volume": 101})),
        ("playback.volume", json!({})),
        ("playback.seek", json!({"position_ms": -1})),
        (
            "playback.play",
            json!({"uri": "https://open.spotify.com/track/x"}),
        ),
        ("playback.play", json!({"uri": "spotify:album:x y"})),
        ("playback.play", json!({"uri": "spotify:user:x"})),
        ("playback.repeat", json!({"mode": "sometimes"})),
        ("playback.shuffle", json!({})),
        ("playback.play", json!({"uri": 123})),
        ("playback.play", json!({"uri": null})),
    ] {
        let e = c.mutate(m, p.clone()).await.unwrap_err();
        assert_eq!(code_of(e), ErrorCode::BadRequest, "{m} {p}");
    }
    assert!(fake.received.lock().unwrap().is_empty());
}

#[tokio::test]
async fn commands_fail_with_unavailable_when_the_backend_is_down() {
    let server = MockServer::start().await;
    let empty = tempfile::tempdir().unwrap();
    let d = start(&server, empty.path().to_path_buf()).await;
    let e = Client::new(d.path.clone())
        .mutate("playback.pause", json!({}))
        .await
        .unwrap_err();
    assert_eq!(code_of(e), ErrorCode::Unavailable);
}

#[tokio::test]
async fn subscribers_get_the_playback_state_in_the_snapshot() {
    let server = MockServer::start().await;
    let fake = fake_soloist().await;
    let d = start(&server, fake.dir.path().to_path_buf()).await;
    let mut c = Client::new(d.path.clone());
    connected(&mut c).await;
    // `subscribe` keeps using the connection, so read with a raw socket.
    let sub = cueferry_proto::client::Subscriber::connect(&d.path)
        .await
        .unwrap();
    assert_eq!(sub.state()["connected"], true);
    assert_eq!(sub.state()["track"]["name"], "date of rebirth");
    assert_eq!(sub.state()["volume"], 40);
}

#[tokio::test]
async fn device_use_transfers_playback_by_name() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/me/player/devices"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"devices": [
            {"id": "ID-SOLOIST", "name": "cueferry-soloist", "type": "Speaker",
             "is_active": false, "is_restricted": false, "volume_percent": 40},
            {"id": "ID-LOCKED", "name": "locked", "type": "Speaker",
             "is_active": false, "is_restricted": true, "volume_percent": 40}
        ]})))
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path("/me/player"))
        .and(body_json(
            json!({"device_ids": ["ID-SOLOIST"], "play": false}),
        ))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    let empty = tempfile::tempdir().unwrap();
    let d = start(&server, empty.path().to_path_buf()).await;
    let mut c = Client::new(d.path.clone());
    c.mutate("device.use", json!({"name": "cueferry-soloist"}))
        .await
        .unwrap();
    let e = c
        .mutate("device.use", json!({"name": "nowhere"}))
        .await
        .unwrap_err();
    assert_eq!(code_of(e), ErrorCode::NotFound);
    let e = c
        .mutate("device.use", json!({"name": "locked"}))
        .await
        .unwrap_err();
    assert_eq!(code_of(e), ErrorCode::Forbidden);
    let e = c.mutate("device.use", json!({})).await.unwrap_err();
    assert_eq!(code_of(e), ErrorCode::BadRequest);
}

/// Spotify answers 500 when a device cannot take over what is playing. Only then is there something to try.
#[tokio::test]
async fn a_500_when_switching_devices_says_what_to_try() {
    for (status, hint) in [(500, true), (503, false)] {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/me/player/devices"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"devices": [
                {"id": "ID-ROOM", "name": "Room", "type": "Speaker",
                 "is_active": false, "is_restricted": false, "volume_percent": 40}
            ]})))
            .mount(&server)
            .await;
        Mock::given(method("PUT"))
            .and(path("/me/player"))
            .respond_with(ResponseTemplate::new(status))
            .mount(&server)
            .await;
        let empty = tempfile::tempdir().unwrap();
        let d = start(&server, empty.path().to_path_buf()).await;
        let e = Client::new(d.path.clone())
            .mutate("device.use", json!({"name": "Room"}))
            .await
            .unwrap_err();
        let text = e.to_string();
        assert!(text.contains(&format!("HTTP {status}")), "{text}");
        assert_eq!(text.contains("another playlist or album"), hint, "{text}");
        assert_eq!(code_of(e), ErrorCode::Unavailable);
    }
}

/// Switch to "Room" with `GET /me/player` answering `player` (`None` = 204, `Err` = 500)
/// and return the `play` flag that was sent in the transfer.
async fn transfer_play_flag(player: Result<Option<Value>, ()>) -> Value {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/me/player/devices"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"devices": [
            {"id": "ID-ROOM", "name": "Room", "type": "Speaker",
             "is_active": false, "is_restricted": false, "volume_percent": 40}
        ]})))
        .mount(&server)
        .await;
    let reply = match player {
        Ok(Some(b)) => ResponseTemplate::new(200).set_body_json(b),
        Ok(None) => ResponseTemplate::new(204),
        Err(()) => ResponseTemplate::new(500),
    };
    Mock::given(method("GET"))
        .and(path("/me/player"))
        .respond_with(reply)
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path("/me/player"))
        .respond_with(ResponseTemplate::new(204))
        .mount(&server)
        .await;
    let empty = tempfile::tempdir().unwrap();
    let d = start(&server, empty.path().to_path_buf()).await;
    Client::new(d.path.clone())
        .mutate("device.use", json!({"name": "Room"}))
        .await
        .unwrap();
    let puts: Vec<_> = server
        .received_requests()
        .await
        .unwrap()
        .into_iter()
        .filter(|r| r.method.as_str() == "PUT" && r.url.path() == "/me/player")
        .collect();
    assert_eq!(puts.len(), 1);
    let body: Value = serde_json::from_slice(&puts[0].body).unwrap();
    assert_eq!(body["device_ids"], json!(["ID-ROOM"]));
    body["play"].clone()
}

#[tokio::test]
async fn device_use_keeps_playing_on_the_new_device_when_it_was_playing() {
    let play = transfer_play_flag(Ok(Some(json!({"is_playing": true})))).await;
    assert_eq!(play, json!(true));
}

#[tokio::test]
async fn device_use_stays_paused_when_it_was_paused() {
    let play = transfer_play_flag(Ok(Some(json!({"is_playing": false})))).await;
    assert_eq!(play, json!(false));
}

#[tokio::test]
async fn device_use_does_not_start_sound_when_there_is_no_playback() {
    assert_eq!(transfer_play_flag(Ok(None)).await, json!(false));
}

#[tokio::test]
async fn device_use_still_switches_when_the_playback_state_is_unavailable() {
    assert_eq!(transfer_play_flag(Err(())).await, json!(false));
}

#[tokio::test]
async fn subscriber_recovers_from_queue_overflow_with_a_fresh_snapshot() {
    let server = MockServer::start().await;
    let empty = tempfile::tempdir().unwrap();
    let d = start(&server, empty.path().to_path_buf()).await;
    let mut sub = cueferry_proto::client::Subscriber::connect(&d.path)
        .await
        .unwrap();
    // Deliver a large amount without waiting, to overflow the subscriber's queue (capacity 4).
    for i in 0..500u64 {
        d.hub.publish(json!({"n": i}));
    }
    // In the end it catches up with the latest state (a loss on the way is absorbed by fetching again).
    let mut last = Value::Null;
    for _ in 0..100 {
        match tokio::time::timeout(Duration::from_secs(2), sub.next_update()).await {
            Ok(Ok(())) => last = sub.state().clone(),
            _ => break,
        }
        if last["n"] == 499 {
            break;
        }
    }
    assert_eq!(last["n"], 499, "did not catch up to the latest: {last}");
}

#[tokio::test]
async fn accepted_shuffle_and_repeat_commands_update_the_state_without_an_options_event() {
    // The real Soloist answers these commands with `command_result` only; no `options_changed` follows.
    let server = MockServer::start().await;
    let fake = fake_soloist().await;
    let d = start(&server, fake.dir.path().to_path_buf()).await;
    let mut c = Client::new(d.path.clone());
    connected(&mut c).await;
    let now = |d: &Daemon| d.hub.snapshot().2;

    c.mutate("playback.shuffle", json!({"enabled": true}))
        .await
        .unwrap();
    assert_eq!(now(&d)["shuffle"], true, "shuffle on");
    c.mutate("playback.repeat", json!({"mode": "context"}))
        .await
        .unwrap();
    assert_eq!(now(&d)["repeat"], "context", "repeat context");
    c.mutate("playback.repeat", json!({"mode": "track"}))
        .await
        .unwrap();
    assert_eq!(now(&d)["repeat"], "track", "repeat track");
    c.mutate("playback.repeat", json!({"mode": "off"}))
        .await
        .unwrap();
    assert_eq!(now(&d)["repeat"], "off", "repeat off");
    c.mutate("playback.shuffle", json!({"enabled": false}))
        .await
        .unwrap();
    assert_eq!(now(&d)["shuffle"], false, "shuffle off");
}
