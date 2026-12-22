//! Integration tests: operations on and the state of other devices (such as a speaker) (a fake Spotify).

mod common;

use cueferry_proto::ErrorCode;
use cueferry_proto::client::{Client, ClientError};
use cueferryd::daemon::{DaemonHandler, RemoteRoute};
use cueferryd::hub::Hub;
use cueferryd::remote::{spawn_mux, spawn_poller};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use wiremock::matchers::{body_json, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

struct Env {
    _base: tempfile::TempDir,
    /// Soloist's own state hub (a test publishes Soloist events here).
    soloist: Arc<Hub>,
    path: PathBuf,
    /// The Hub for screens (after merging).
    out: Arc<Hub>,
    tasks: Vec<tokio::task::JoinHandle<()>>,
    handler: Arc<DaemonHandler<cueferry_core::store::MemoryStore>>,
}
impl Drop for Env {
    fn drop(&mut self) {
        for t in &self.tasks {
            t.abort();
        }
    }
}

/// `soloist_active`: whether Soloist (this PC) is active. `baseline`: the number of always-present subscribers.
async fn start(server: &MockServer, soloist_active: bool, baseline: usize) -> Env {
    start_with_slow(server, soloist_active, baseline, Duration::from_millis(50)).await
}

/// `slow`: the poll interval while Soloist is the target (the fast one is 50 ms).
async fn start_with_slow(
    server: &MockServer,
    soloist_active: bool,
    baseline: usize,
    slow: Duration,
) -> Env {
    let (mgr, api) = common::logged_in(server);
    let soloist_hub = Arc::new(Hub::new(
        1,
        json!({"is_active": soloist_active, "device_name": "cueferry-soloist", "connected": true}),
        16,
    ));
    let soloist_hub_for_env = soloist_hub.clone();
    let out = Arc::new(Hub::new(1, json!({}), 16));
    let (tx, rx) = tokio::sync::watch::channel(None);
    let (active_tx, active_rx) = tokio::sync::watch::channel(false);
    let mux = spawn_mux(soloist_hub.clone(), rx, out.clone(), active_tx);
    let (handle, poller) = spawn_poller(
        api.clone(),
        tx,
        out.clone(),
        Arc::new(std::sync::atomic::AtomicUsize::new(baseline)),
        Duration::from_millis(50),
        slow,
        active_rx,
    );
    let handler = Arc::new(
        DaemonHandler::new(mgr)
            .with_api(api)
            .with_hub(out.clone())
            .with_sleep(Arc::new(cueferryd::sleep::SleepTimer::new(out.clone())))
            .with_remote(RemoteRoute {
                soloist_hub,
                handle,
            }),
    );
    let hub = out.clone();
    let (base, path, server_task) = common::serve_on_socket(handler.clone(), hub);
    Env {
        _base: base,
        soloist: soloist_hub_for_env,
        path,
        out,
        tasks: vec![mux, poller, server_task],
        handler,
    }
}

/// A server that no other test had before. `MockServer::start` reuses servers, so a late request of a finished test
/// could be counted by a test that expects none.
async fn unshared_server() -> MockServer {
    MockServer::builder().start().await
}

fn code_of(e: ClientError) -> ErrorCode {
    match e {
        ClientError::Server(b) => b.code,
        e => panic!("{e:?}"),
    }
}

fn echo_player() -> Value {
    json!({
        "device": {"id": "d1", "name": "Room", "type": "Speaker", "is_active": true,
                   "volume_percent": 24},
        "repeat_state": "off", "shuffle_state": false, "progress_ms": 61_000,
        "is_playing": true,
        "item": {"uri": "spotify:track:2U", "name": "rise", "duration_ms": 200_000,
                 "artists": [{"name": "Origa"}], "album": {"name": "OST"}}
    })
}

async fn mount_player(server: &MockServer, body: Option<Value>) {
    let r = match body {
        Some(b) => ResponseTemplate::new(200).set_body_json(b),
        None => ResponseTemplate::new(204),
    };
    Mock::given(method("GET"))
        .and(path("/me/player"))
        .respond_with(r)
        .mount(server)
        .await;
}

async fn hits(server: &MockServer, m: &str, p: &str) -> usize {
    server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.method.as_str() == m && r.url.path() == p)
        .count()
}

#[tokio::test]
async fn controls_go_to_the_web_api_when_another_device_is_active() {
    let server = MockServer::start().await;
    mount_player(&server, Some(echo_player())).await;
    for (m, p) in [
        ("PUT", "/me/player/pause"),
        ("POST", "/me/player/next"),
        ("POST", "/me/player/previous"),
    ] {
        Mock::given(method(m))
            .and(path(p))
            .respond_with(ResponseTemplate::new(204))
            .mount(&server)
            .await;
    }
    for (p, k, v) in [
        ("/me/player/seek", "position_ms", "90000"),
        ("/me/player/volume", "volume_percent", "55"),
        ("/me/player/shuffle", "state", "true"),
        ("/me/player/repeat", "state", "track"),
    ] {
        Mock::given(method("PUT"))
            .and(path(p))
            .and(query_param(k, v))
            .respond_with(ResponseTemplate::new(204))
            .mount(&server)
            .await;
    }
    Mock::given(method("PUT"))
        .and(path("/me/player/play"))
        .and(body_json(json!({"uris": ["spotify:track:2U"]})))
        .respond_with(ResponseTemplate::new(204))
        .mount(&server)
        .await;
    let env = start(&server, false, 0).await;
    let mut c = Client::new(env.path.clone());
    c.mutate("playback.pause", json!({})).await.unwrap();
    c.mutate("playback.next", json!({})).await.unwrap();
    c.mutate("playback.prev", json!({})).await.unwrap();
    c.mutate("playback.seek", json!({"position_ms": 90000}))
        .await
        .unwrap();
    c.mutate("playback.volume", json!({"volume": 55}))
        .await
        .unwrap();
    c.mutate("playback.shuffle", json!({"enabled": true}))
        .await
        .unwrap();
    c.mutate("playback.repeat", json!({"mode": "track"}))
        .await
        .unwrap();
    c.mutate("playback.play", json!({"uri": "spotify:track:2U"}))
        .await
        .unwrap();
    for (m, p) in [
        ("PUT", "/me/player/pause"),
        ("POST", "/me/player/next"),
        ("POST", "/me/player/previous"),
        ("PUT", "/me/player/seek"),
        ("PUT", "/me/player/volume"),
        ("PUT", "/me/player/shuffle"),
        ("PUT", "/me/player/repeat"),
        ("PUT", "/me/player/play"),
    ] {
        assert_eq!(hits(&server, m, p).await, 1, "{m} {p}");
    }
}

async fn mount_devices(server: &MockServer) {
    Mock::given(method("GET"))
        .and(path("/me/player/devices"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"devices": [
            {"id": "s", "name": "cueferry-soloist", "type": "Speaker", "is_active": true,
             "is_restricted": false, "volume_percent": 24},
            {"id": "r", "name": "Room", "type": "Speaker", "is_active": false,
             "is_restricted": false, "volume_percent": 24}
        ]})))
        .mount(server)
        .await;
}

#[tokio::test]
async fn the_device_list_shows_soloists_live_volume_when_it_is_the_target() {
    let server = MockServer::start().await;
    mount_devices(&server).await;
    let env = start(&server, true, 0).await;
    // Spotify's list still says 24; Soloist's own state (what the playback line shows) says 40.
    env.soloist.publish(json!({
        "connected": true, "is_active": true, "device_name": "cueferry-soloist", "volume": 40}));
    wait_state(&env.out, |s| s["volume"] == 40).await;
    let v = Client::new(env.path.clone())
        .read("device.list", json!({}))
        .await
        .unwrap();
    assert_eq!(v["devices"][0]["volume_percent"], 40, "{v}");
    assert_eq!(
        v["devices"][1]["volume_percent"], 24,
        "other devices keep the listed volume: {v}"
    );
}

#[tokio::test]
async fn the_device_list_is_untouched_when_soloist_is_not_the_target() {
    let server = MockServer::start().await;
    mount_devices(&server).await;
    let env = start(&server, false, 0).await;
    env.soloist.publish(json!({
        "connected": true, "is_active": false, "device_name": "cueferry-soloist", "volume": 40}));
    wait_state(&env.out, |s| s["volume"] == 40).await;
    let v = Client::new(env.path.clone())
        .read("device.list", json!({}))
        .await
        .unwrap();
    assert_eq!(v["devices"][0]["volume_percent"], 24, "{v}");
}

#[tokio::test]
async fn a_media_key_never_goes_to_another_device() {
    let server = unshared_server().await;
    mount_player(&server, Some(echo_player())).await;
    for status in [200, 204] {
        Mock::given(method("PUT"))
            .respond_with(ResponseTemplate::new(status))
            .mount(&server)
            .await;
    }
    // Another device is the target: a key that was accepted a moment ago must not reach it.
    let env = start(&server, false, 0).await;
    for m in [
        "playback.play",
        "playback.pause",
        "playback.next",
        "playback.prev",
    ] {
        let e = env.handler.soloist_media_key(m).await.unwrap_err();
        assert!(!e.is_empty(), "{m}");
    }
    let all = server.received_requests().await.unwrap();
    assert!(
        all.iter().all(|r| !r.url.path().starts_with("/me/player")),
        "{all:?}"
    );
}

#[tokio::test]
async fn a_media_key_on_soloist_uses_soloist_only() {
    let server = unshared_server().await;
    mount_player(&server, Some(echo_player())).await;
    let env = start(&server, true, 0).await;
    // No backend is attached in this test, so the key fails, without a Web API call.
    assert!(
        env.handler
            .soloist_media_key("playback.pause")
            .await
            .is_err()
    );
    assert!(
        env.handler
            .soloist_media_key("playback.bogus")
            .await
            .is_err()
    );
    let all = server.received_requests().await.unwrap();
    assert!(
        all.iter().all(|r| !r.url.path().starts_with("/me/player")),
        "{all:?}"
    );
}

#[tokio::test]
async fn controls_stay_on_soloist_when_it_is_active() {
    let server = unshared_server().await;
    mount_player(&server, Some(echo_player())).await;
    let env = start(&server, true, 0).await;
    // No backend (Soloist) is attached, so an operation aimed at Soloist is Unavailable.
    let e = Client::new(env.path.clone())
        .mutate("playback.pause", json!({}))
        .await
        .unwrap_err();
    assert_eq!(code_of(e), ErrorCode::Unavailable);
    // Neither a query of the Web API playback state nor an operation was made (the quota is not used).
    let all = server.received_requests().await.unwrap();
    assert!(
        all.iter().all(|r| !r.url.path().starts_with("/me/player")),
        "{all:?}"
    );
}

#[tokio::test]
async fn without_any_active_device_controls_fall_back_to_soloist() {
    let server = MockServer::start().await;
    mount_player(&server, None).await;
    let env = start(&server, false, 0).await;
    let e = Client::new(env.path.clone())
        .mutate("playback.play", json!({}))
        .await
        .unwrap_err();
    assert_eq!(code_of(e), ErrorCode::Unavailable);
    assert_eq!(hits(&server, "PUT", "/me/player/play").await, 0);
}

#[tokio::test]
async fn a_player_lookup_failure_falls_back_to_soloist() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/me/player"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    let env = start(&server, false, 0).await;
    let e = Client::new(env.path.clone())
        .mutate("playback.pause", json!({}))
        .await
        .unwrap_err();
    assert_eq!(code_of(e), ErrorCode::Unavailable);
}

#[tokio::test]
async fn a_remote_no_active_device_error_is_reported_as_such() {
    let server = MockServer::start().await;
    mount_player(&server, Some(echo_player())).await;
    Mock::given(method("PUT"))
        .and(path("/me/player/pause"))
        .respond_with(ResponseTemplate::new(404).set_body_json(
            json!({"error": {"status": 404, "message": "No active device", "reason": "NO_ACTIVE_DEVICE"}}),
        ))
        .mount(&server)
        .await;
    let env = start(&server, false, 0).await;
    let e = Client::new(env.path.clone())
        .mutate("playback.pause", json!({}))
        .await
        .unwrap_err();
    assert_eq!(code_of(e), ErrorCode::NoActiveDevice);
}

async fn wait_state(out: &Hub, pred: impl Fn(&Value) -> bool) -> Value {
    for _ in 0..200 {
        let (_, _, s) = out.snapshot();
        if pred(&s) {
            return s;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the state did not arrive: {:?}", out.snapshot().2);
}

#[tokio::test]
async fn switching_the_device_shows_the_new_device_state_at_once() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/me/player/devices"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"devices": [
            {"id": "d1", "name": "Room", "type": "Speaker", "is_active": false,
             "is_restricted": false, "volume_percent": 24}]})))
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path("/me/player"))
        .respond_with(ResponseTemplate::new(204))
        .mount(&server)
        .await;
    mount_player(&server, Some(echo_player())).await;
    // Even with no subscribers (beyond baseline), fetch right after a switch.
    let env = start(&server, false, 0).await;
    Client::new(env.path.clone())
        .mutate("device.use", json!({"name": "Room"}))
        .await
        .unwrap();
    let s = wait_state(&env.out, |s| s["control"] == "remote").await;
    assert_eq!(s["device_name"], "Room");
    assert_eq!(s["track"]["name"], "rise");
    assert_eq!(s["volume"], 24);
}

#[tokio::test]
async fn the_remote_state_is_polled_only_while_someone_is_watching() {
    let server = MockServer::start().await;
    mount_player(&server, Some(echo_player())).await;
    let env = start(&server, false, 0).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        hits(&server, "GET", "/me/player").await,
        0,
        "nobody is watching"
    );
    // When a subscriber (such as the TUI) appears, start fetching.
    let _sub = env.out.subscribe();
    let s = wait_state(&env.out, |s| s["control"] == "remote").await;
    assert_eq!(s["device_name"], "Room");
    assert!(hits(&server, "GET", "/me/player").await >= 1);
}

#[tokio::test]
async fn the_remote_queue_is_shown_and_fetched_only_when_the_track_changes() {
    let server = MockServer::start().await;
    mount_player(&server, Some(echo_player())).await;
    Mock::given(method("GET"))
        .and(path("/me/player/queue"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"queue": [
            {"uri": "spotify:track:3X", "name": "bare", "duration_ms": 90_000,
             "artists": [{"name": "A"}], "album": {"name": "Alb"}}]})))
        .mount(&server)
        .await;
    let env = start(&server, false, 0).await;
    let _sub = env.out.subscribe();
    let s = wait_state(&env.out, |s| {
        s["control"] == "remote" && s["queue"].as_array().is_some_and(|q| !q.is_empty())
    })
    .await;
    assert_eq!(s["queue"][0]["name"], "bare");
    // Several more polls with the same track do not fetch the queue again.
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(hits(&server, "GET", "/me/player").await >= 3);
    assert_eq!(hits(&server, "GET", "/me/player/queue").await, 1);
}

#[tokio::test]
async fn a_track_added_while_another_device_plays_shows_in_the_queue_at_once() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let server = MockServer::start().await;
    mount_player(&server, Some(echo_player())).await;
    // A queue that gains one row after the POST, like Spotify's.
    let added = Arc::new(AtomicBool::new(false));
    let seen = added.clone();
    Mock::given(method("GET"))
        .and(path("/me/player/queue"))
        .respond_with(move |_: &wiremock::Request| {
            let mut rows = vec![json!({"uri": "spotify:track:3X", "name": "old row",
                "duration_ms": 90_000, "artists": [{"name": "A"}], "album": {"name": "Alb"}})];
            if seen.load(Ordering::SeqCst) {
                rows.push(json!({"uri": "spotify:track:4Y", "name": "new row",
                    "duration_ms": 90_000, "artists": [{"name": "A"}], "album": {"name": "Alb"}}));
            }
            ResponseTemplate::new(200).set_body_json(json!({"queue": rows}))
        })
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/me/player/queue"))
        .respond_with(move |_: &wiremock::Request| {
            added.store(true, Ordering::SeqCst);
            ResponseTemplate::new(204)
        })
        .mount(&server)
        .await;
    let env = start(&server, false, 0).await;
    let _sub = env.out.subscribe();
    wait_state(&env.out, |s| {
        s["control"] == "remote" && s["queue"].as_array().is_some_and(|q| q.len() == 1)
    })
    .await;
    Client::new(env.path.clone())
        .mutate("queue.add", json!({"uri": "spotify:track:4Y"}))
        .await
        .unwrap();
    // The track did not change, so only a refresh after the add can show the new row.
    let s = wait_state(&env.out, |s| {
        s["queue"].as_array().is_some_and(|q| q.len() == 2)
    })
    .await;
    assert_eq!(s["queue"][1]["name"], "new row");
}

async fn mount_remote_queue(server: &MockServer) {
    let items: Vec<Value> = (0..3)
        .map(|i| {
            json!({"uri": format!("spotify:track:r{i}"), "name": format!("remote {i}"),
                   "duration_ms": 90_000, "artists": [{"name": "A"}], "album": {"name": "Alb"}})
        })
        .collect();
    Mock::given(method("GET"))
        .and(path("/me/player/queue"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"queue": items})))
        .mount(server)
        .await;
}

#[tokio::test]
async fn skip_to_on_another_device_posts_next_once_per_row_up_to_the_chosen_one() {
    let server = MockServer::start().await;
    mount_player(&server, Some(echo_player())).await;
    mount_remote_queue(&server).await;
    Mock::given(method("POST"))
        .and(path("/me/player/next"))
        .respond_with(ResponseTemplate::new(204))
        .mount(&server)
        .await;
    let env = start(&server, false, 0).await;
    let _sub = env.out.subscribe();
    wait_state(&env.out, |s| {
        s["control"] == "remote" && s["queue"].as_array().is_some_and(|q| q.len() == 3)
    })
    .await;
    Client::new(env.path.clone())
        .mutate(
            "playback.skip_to",
            json!({"index": 1, "uri": "spotify:track:r1"}),
        )
        .await
        .unwrap();
    assert_eq!(hits(&server, "POST", "/me/player/next").await, 2);
}

#[tokio::test]
async fn skip_to_on_another_device_refuses_a_row_that_changed() {
    let server = MockServer::start().await;
    mount_player(&server, Some(echo_player())).await;
    mount_remote_queue(&server).await;
    Mock::given(method("POST"))
        .and(path("/me/player/next"))
        .respond_with(ResponseTemplate::new(204))
        .mount(&server)
        .await;
    let env = start(&server, false, 0).await;
    let _sub = env.out.subscribe();
    wait_state(&env.out, |s| {
        s["control"] == "remote" && s["queue"].as_array().is_some_and(|q| q.len() == 3)
    })
    .await;
    let e = Client::new(env.path.clone())
        .mutate(
            "playback.skip_to",
            json!({"index": 1, "uri": "spotify:track:elsewhere"}),
        )
        .await
        .unwrap_err();
    assert_eq!(code_of(e), ErrorCode::NotFound);
    assert_eq!(hits(&server, "POST", "/me/player/next").await, 0);
}

#[tokio::test]
async fn skip_to_on_another_device_stops_at_the_first_failure() {
    let server = MockServer::start().await;
    mount_player(&server, Some(echo_player())).await;
    mount_remote_queue(&server).await;
    // The first skip works; every later one fails.
    Mock::given(method("POST"))
        .and(path("/me/player/next"))
        .respond_with(ResponseTemplate::new(204))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/me/player/next"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    let env = start(&server, false, 0).await;
    let _sub = env.out.subscribe();
    wait_state(&env.out, |s| {
        s["control"] == "remote" && s["queue"].as_array().is_some_and(|q| q.len() == 3)
    })
    .await;
    let e = Client::new(env.path.clone())
        .mutate(
            "playback.skip_to",
            json!({"index": 2, "uri": "spotify:track:r2"}),
        )
        .await
        .unwrap_err();
    match e {
        ClientError::Server(b) => assert!(b.message.contains("stopped after"), "{}", b.message),
        e => panic!("{e:?}"),
    }
    assert_eq!(hits(&server, "POST", "/me/player/next").await, 2);
}

#[tokio::test]
async fn a_failed_queue_fetch_is_retried_on_the_next_poll() {
    let server = MockServer::start().await;
    mount_player(&server, Some(echo_player())).await;
    Mock::given(method("GET"))
        .and(path("/me/player/queue"))
        .respond_with(ResponseTemplate::new(500))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/me/player/queue"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"queue": [
            {"uri": "spotify:track:3X", "name": "bare", "duration_ms": 1}]})))
        .mount(&server)
        .await;
    let env = start(&server, false, 0).await;
    let _sub = env.out.subscribe();
    let s = wait_state(&env.out, |s| {
        s["queue"].as_array().is_some_and(|q| !q.is_empty())
    })
    .await;
    assert_eq!(s["queue"][0]["name"], "bare");
    assert!(hits(&server, "GET", "/me/player/queue").await >= 2);
}

#[tokio::test]
async fn permanent_subscribers_such_as_mpris_do_not_trigger_polling() {
    let server = MockServer::start().await;
    mount_player(&server, Some(echo_player())).await;
    // baseline=1: one always-present subscriber (MPRIS).
    let env = start(&server, false, 1).await;
    let _mpris = env.out.subscribe();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(hits(&server, "GET", "/me/player").await, 0);
    let _tui = env.out.subscribe();
    wait_state(&env.out, |s| s["control"] == "remote").await;
}

#[tokio::test]
async fn a_volume_delta_is_applied_to_the_target_devices_actual_volume() {
    let server = MockServer::start().await;
    // The remote device's real volume is 24. Do not rely on the stale value on screen (such as Soloist's 100).
    mount_player(&server, Some(echo_player())).await;
    for v in ["29", "0"] {
        Mock::given(method("PUT"))
            .and(path("/me/player/volume"))
            .and(query_param("volume_percent", v))
            .respond_with(ResponseTemplate::new(204))
            .expect(1)
            .mount(&server)
            .await;
    }
    let env = start(&server, false, 0).await;
    let mut c = Client::new(env.path.clone());
    c.mutate("playback.volume", json!({"delta": 5}))
        .await
        .unwrap();
    c.mutate("playback.volume", json!({"delta": -50}))
        .await
        .unwrap();
}

#[tokio::test]
async fn volume_needs_exactly_one_of_volume_or_a_bounded_delta() {
    let server = MockServer::start().await;
    mount_player(&server, Some(echo_player())).await;
    let env = start(&server, false, 0).await;
    let mut c = Client::new(env.path.clone());
    for p in [
        json!({}),
        json!({"volume": 10, "delta": 5}),
        json!({"delta": 101}),
        json!({"delta": -101}),
        json!({"delta": "5"}),
        json!({"delta": 1.5}),
    ] {
        let e = c.mutate("playback.volume", p.clone()).await.unwrap_err();
        assert_eq!(code_of(e), ErrorCode::BadRequest, "{p}");
    }
    assert_eq!(hits(&server, "PUT", "/me/player/volume").await, 0);
}

#[tokio::test]
async fn a_volume_delta_without_a_known_device_volume_is_refused_not_guessed() {
    let server = MockServer::start().await;
    let mut p = echo_player();
    p["device"]["volume_percent"] = Value::Null; // some devices have no volume
    mount_player(&server, Some(p)).await;
    let env = start(&server, false, 0).await;
    let e = Client::new(env.path.clone())
        .mutate("playback.volume", json!({"delta": 5}))
        .await
        .unwrap_err();
    assert_eq!(code_of(e), ErrorCode::Unavailable);
    assert_eq!(hits(&server, "PUT", "/me/player/volume").await, 0);
}

/// The body of the one `PUT /me/player/play` the fake Spotify received (`None` if there was none or more than one).
async fn the_only_play_body(server: &MockServer) -> Option<Value> {
    let all = server.received_requests().await.unwrap();
    let plays: Vec<_> = all
        .iter()
        .filter(|r| r.method.as_str() == "PUT" && r.url.path() == "/me/player/play")
        .collect();
    (plays.len() == 1).then(|| serde_json::from_slice(&plays[0].body).unwrap())
}

#[tokio::test]
async fn a_list_goes_to_another_device_in_one_request_in_order() {
    let server = MockServer::start().await;
    mount_player(&server, Some(echo_player())).await;
    Mock::given(method("PUT"))
        .and(path("/me/player/play"))
        .respond_with(ResponseTemplate::new(204))
        .mount(&server)
        .await;
    let env = start(&server, false, 0).await;
    let uris = [
        "spotify:track:a1",
        "spotify:track:b2",
        "spotify:episode:c3",
        "spotify:track:d4",
    ];
    Client::new(env.path.clone())
        .mutate("playback.play_tracks", json!({"uris": uris}))
        .await
        .unwrap();
    // One request carries every URI, in order. Nothing is queued one by one (that would spend the shared quota).
    assert_eq!(
        the_only_play_body(&server).await,
        Some(json!({"uris": uris}))
    );
    assert_eq!(hits(&server, "POST", "/me/player/queue").await, 0);
}

/// The `device_id` and the body of every play the fake Spotify received.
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

#[tokio::test]
async fn a_list_starts_at_its_row_on_the_device_that_was_found_playing() {
    let server = MockServer::start().await;
    mount_player(&server, Some(echo_player())).await;
    // The list itself is refused (it is gone, for example): its tracks are sent to the same device, once.
    Mock::given(method("PUT"))
        .and(path("/me/player/play"))
        .and(body_json(json!({"uris": ["spotify:track:a1"]})))
        .respond_with(ResponseTemplate::new(204))
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path("/me/player/play"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;
    let env = start(&server, false, 0).await;
    Client::new(env.path.clone())
        .mutate(
            "playback.play_tracks",
            json!({"uris": ["spotify:track:a1"], "context": "spotify:album:AL"}),
        )
        .await
        .unwrap();
    let to = |body: Value| ("d1".to_string(), body);
    assert_eq!(
        plays(&server).await,
        [
            to(json!({"context_uri": "spotify:album:AL", "offset": {"uri": "spotify:track:a1"}})),
            to(json!({"uris": ["spotify:track:a1"]})),
        ]
    );
}

#[tokio::test]
async fn a_list_stays_on_soloist_when_it_is_active_and_never_goes_to_another_device() {
    let server = MockServer::start().await;
    mount_player(&server, Some(echo_player())).await;
    let env = start(&server, true, 0).await;
    // No backend (Soloist) is attached here, so the list cannot be played: Unavailable, not sent elsewhere.
    let e = Client::new(env.path.clone())
        .mutate(
            "playback.play_tracks",
            json!({"uris": ["spotify:track:a1"]}),
        )
        .await
        .unwrap_err();
    assert_eq!(code_of(e), ErrorCode::Unavailable);
    assert!(plays(&server).await.is_empty());
}

#[tokio::test]
async fn a_bad_list_is_refused_before_anything_is_sent_to_another_device() {
    let server = MockServer::start().await;
    mount_player(&server, Some(echo_player())).await;
    let env = start(&server, false, 0).await;
    let mut c = Client::new(env.path.clone());
    let too_many: Vec<String> = (0..=cueferry_proto::PLAY_TRACKS_MAX)
        .map(|i| format!("spotify:track:t{i}"))
        .collect();
    for p in [
        json!({}),
        json!({"uris": []}),
        json!({"uris": [7]}),
        json!({"uris": ["spotify:album:abc"]}),
        json!({"uris": ["spotify:track:ok", "nope"]}),
        json!({"uris": too_many}),
    ] {
        let e = c
            .mutate("playback.play_tracks", p.clone())
            .await
            .unwrap_err();
        assert_eq!(code_of(e), ErrorCode::BadRequest, "{p}");
    }
    assert_eq!(hits(&server, "PUT", "/me/player/play").await, 0);
}

#[tokio::test]
async fn spotifys_refusal_of_a_list_is_reported_with_its_kind() {
    let server = MockServer::start().await;
    mount_player(&server, Some(echo_player())).await;
    Mock::given(method("PUT"))
        .and(path("/me/player/play"))
        .respond_with(ResponseTemplate::new(404).set_body_json(
            json!({"error": {"status": 404, "message": "No active device", "reason": "NO_ACTIVE_DEVICE"}}),
        ))
        .mount(&server)
        .await;
    let env = start(&server, false, 0).await;
    let e = Client::new(env.path.clone())
        .mutate(
            "playback.play_tracks",
            json!({"uris": ["spotify:track:a1"]}),
        )
        .await
        .unwrap_err();
    assert_eq!(code_of(e), ErrorCode::NoActiveDevice);
    // The list is sent once and never again by itself.
    assert_eq!(hits(&server, "PUT", "/me/player/play").await, 1);
}

#[tokio::test]
async fn a_429_pauses_polling_and_a_refresh_does_not_bypass_it() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/me/player"))
        .respond_with(ResponseTemplate::new(429).insert_header("Retry-After", "120"))
        .mount(&server)
        .await;
    let d = start(&server, false, 0).await;
    let _sub = d.out.subscribe();
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(
        hits(&server, "GET", "/me/player").await,
        1,
        "one try, then wait"
    );
    // An action asks for a refresh: it must stay behind the backoff.
    let mut c = Client::new(d.path.clone());
    let _ = c.mutate("playback.pause", json!({})).await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    let n = hits(&server, "GET", "/me/player").await;
    assert!(n <= 2, "a refresh must not hammer a rate-limited API: {n}");
}

#[tokio::test]
async fn a_429_on_the_queue_still_shows_the_player_and_then_waits() {
    let server = MockServer::start().await;
    mount_player(&server, Some(echo_player())).await;
    Mock::given(method("GET"))
        .and(path("/me/player/queue"))
        .respond_with(ResponseTemplate::new(429).insert_header("Retry-After", "120"))
        .mount(&server)
        .await;
    let d = start(&server, false, 0).await;
    let mut sub = d.out.subscribe();
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(hits(&server, "GET", "/me/player").await, 1, "then it waits");
    assert_eq!(hits(&server, "GET", "/me/player/queue").await, 1);
    let _ = &mut sub;
}

/// When `GET /me/player` is rate limited the target cannot be told. The operation must say so, not fall back to
/// Soloist, and nothing may be sent to Spotify's mutating endpoints.
#[tokio::test]
async fn a_429_on_the_target_lookup_refuses_every_player_operation() {
    for retry_after in [Some("30"), None] {
        let server = MockServer::start().await;
        let mut r = ResponseTemplate::new(429);
        if let Some(s) = retry_after {
            r = r.insert_header("Retry-After", s);
        }
        Mock::given(method("GET"))
            .and(path("/me/player"))
            .respond_with(r)
            .mount(&server)
            .await;
        // Nobody subscribes, so only the operation itself looks up the target.
        let d = start(&server, false, 99).await;
        let mut c = Client::new(d.path.clone());
        let ops: Vec<(&str, Value)> = vec![
            ("playback.play", json!({})),
            ("playback.play", json!({"uri": "spotify:track:abc123"})),
            (
                "playback.play_tracks",
                json!({"uris": ["spotify:track:abc123"]}),
            ),
            ("playback.pause", json!({})),
            ("playback.next", json!({})),
            ("playback.prev", json!({})),
            ("playback.seek", json!({"position_ms": 1000})),
            ("playback.volume", json!({"volume": 10})),
            ("playback.volume", json!({"delta": 5})),
            ("playback.shuffle", json!({"enabled": true})),
            ("playback.repeat", json!({"mode": "off"})),
            (
                "playback.skip_to",
                json!({"index": 1, "uri": "spotify:track:q1"}),
            ),
        ];
        for (m, params) in ops {
            let e = c.mutate(m, params.clone()).await.unwrap_err();
            assert_eq!(
                code_of(e),
                ErrorCode::RateLimited,
                "{m} {params} must report the rate limit, not fall back to Soloist"
            );
        }
        let sent = server.received_requests().await.unwrap();
        assert!(
            sent.iter().all(|r| r.method.as_str() == "GET"),
            "no mutating request may be sent: {:?}",
            sent.iter()
                .map(|r| r.url.path().to_string())
                .collect::<Vec<_>>()
        );
    }
}

/// Any other failure of the lookup keeps the documented fallback to Soloist.
#[tokio::test]
async fn a_server_error_on_the_target_lookup_still_falls_back_to_soloist() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/me/player"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    let d = start(&server, false, 99).await;
    let mut c = Client::new(d.path.clone());
    let e = c.mutate("playback.pause", json!({})).await.unwrap_err();
    assert_ne!(code_of(e), ErrorCode::RateLimited);
}

const SLOW: Duration = Duration::from_secs(30);

#[tokio::test]
async fn while_soloist_is_the_target_the_player_is_polled_slowly() {
    let server = MockServer::start().await;
    mount_player(&server, Some(echo_player())).await;
    let d = start_with_slow(&server, true, 0, SLOW).await;
    let _tui = d.out.subscribe();
    tokio::time::sleep(Duration::from_millis(700)).await;
    let n = hits(&server, "GET", "/me/player").await;
    assert!(
        n <= 1,
        "Soloist pushes its own state; polling must be slow: {n}"
    );
}

#[tokio::test]
async fn when_soloist_stops_being_the_target_the_player_is_fetched_at_once_and_polling_speeds_up() {
    let server = MockServer::start().await;
    mount_player(&server, Some(echo_player())).await;
    let d = start_with_slow(&server, true, 0, SLOW).await;
    let _tui = d.out.subscribe();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let base = hits(&server, "GET", "/me/player").await;
    assert!(base <= 1, "slow while Soloist is the target: {base}");
    // Another device takes over: Soloist reports it is no longer active.
    d.soloist
        .publish(json!({"is_active": false, "device_name": "cueferry-soloist", "connected": true}));
    tokio::time::sleep(Duration::from_millis(600)).await;
    let n = hits(&server, "GET", "/me/player").await;
    assert!(
        n >= 4,
        "an activity change wakes the poller and the fast interval returns: {n}"
    );
    assert_eq!(d.out.snapshot().2["device_name"], "Room");
}

#[tokio::test]
async fn when_soloist_becomes_the_target_again_polling_slows_down_again() {
    let server = MockServer::start().await;
    mount_player(&server, Some(echo_player())).await;
    let d = start_with_slow(&server, false, 0, SLOW).await;
    let _tui = d.out.subscribe();
    tokio::time::sleep(Duration::from_millis(400)).await;
    d.soloist
        .publish(json!({"is_active": true, "device_name": "cueferry-soloist", "connected": true}));
    tokio::time::sleep(Duration::from_millis(300)).await;
    let before = hits(&server, "GET", "/me/player").await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    let after = hits(&server, "GET", "/me/player").await;
    assert!(after - before <= 1, "slow again: {before} -> {after}");
}

#[tokio::test]
async fn a_change_of_the_target_does_not_poll_when_nobody_watches() {
    let server = MockServer::start().await;
    mount_player(&server, Some(echo_player())).await;
    let d = start_with_slow(&server, true, 0, SLOW).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    d.soloist
        .publish(json!({"is_active": false, "device_name": "cueferry-soloist", "connected": true}));
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(
        hits(&server, "GET", "/me/player").await,
        0,
        "no subscriber, no polling"
    );
}

#[tokio::test]
async fn an_accepted_shuffle_or_repeat_stays_in_the_state_while_spotify_still_reports_the_old_value()
 {
    // Spotify's GET /me/player lags right after a change: it keeps saying shuffle off, repeat off.
    let server = MockServer::start().await;
    mount_player(&server, Some(echo_player())).await;
    for p in ["/me/player/shuffle", "/me/player/repeat"] {
        Mock::given(method("PUT"))
            .and(path(p))
            .respond_with(ResponseTemplate::new(204))
            .mount(&server)
            .await;
    }
    let env = start(&server, false, 0).await;
    // Someone is watching, so the poller keeps fetching the stale value.
    let _sub = env.out.subscribe();
    wait_state(&env.out, |s| s["control"] == "remote").await;
    let mut c = Client::new(env.path.clone());
    c.mutate("playback.shuffle", json!({"enabled": true}))
        .await
        .unwrap();
    c.mutate("playback.repeat", json!({"mode": "context"}))
        .await
        .unwrap();
    wait_state(&env.out, |s| {
        s["shuffle"] == true && s["repeat"] == "context"
    })
    .await;
    // Several more polls of the stale value must not undo it.
    let polls = hits(&server, "GET", "/me/player").await;
    for _ in 0..200 {
        if hits(&server, "GET", "/me/player").await >= polls + 3 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(hits(&server, "GET", "/me/player").await >= polls + 3);
    let s = env.out.snapshot().2;
    assert_eq!(s["shuffle"], true, "shuffle after stale polls");
    assert_eq!(s["repeat"], "context", "repeat after stale polls");
}

#[tokio::test]
async fn the_accepted_value_is_in_the_state_even_when_nobody_is_watching() {
    let server = MockServer::start().await;
    mount_player(&server, Some(echo_player())).await;
    Mock::given(method("PUT"))
        .and(path("/me/player/repeat"))
        .respond_with(ResponseTemplate::new(204))
        .mount(&server)
        .await;
    let env = start(&server, false, 0).await;
    Client::new(env.path.clone())
        .mutate("playback.repeat", json!({"mode": "track"}))
        .await
        .unwrap();
    let s = wait_state(&env.out, |s| s["control"] == "remote").await;
    assert_eq!(
        s["repeat"], "track",
        "no polling, but the refresh after the change"
    );
}

#[tokio::test]
async fn the_state_already_shows_the_change_when_the_command_returns() {
    // The fetch after a change is slow; a `now` right after the command must still see the new value.
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/me/player"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(echo_player())
                .set_delay(Duration::from_millis(150)),
        )
        .mount(&server)
        .await;
    for p in ["/me/player/shuffle", "/me/player/repeat"] {
        Mock::given(method("PUT"))
            .and(path(p))
            .respond_with(ResponseTemplate::new(204))
            .mount(&server)
            .await;
    }
    let env = start(&server, false, 0).await;
    let mut c = Client::new(env.path.clone());
    c.mutate("playback.shuffle", json!({"enabled": true}))
        .await
        .unwrap();
    let s = env.out.snapshot().2;
    assert_eq!(s["control"], "remote", "control right after shuffle");
    assert_eq!(s["shuffle"], true, "shuffle right after the command");
    c.mutate("playback.repeat", json!({"mode": "track"}))
        .await
        .unwrap();
    assert_eq!(
        env.out.snapshot().2["repeat"],
        "track",
        "repeat right after the command"
    );
}

// ---- The sleep timer ----

use cueferryd::sleep::Stop;

async fn mount_pause(server: &MockServer) {
    Mock::given(method("PUT"))
        .and(path("/me/player/pause"))
        .respond_with(ResponseTemplate::new(204))
        .mount(server)
        .await;
}

#[tokio::test]
async fn the_sleep_timer_is_set_shown_and_cleared() {
    let server = MockServer::start().await;
    mount_player(&server, None).await;
    let env = start(&server, false, 0).await;
    let mut c = Client::new(env.path.clone());
    assert_eq!(
        c.read("sleep.get", json!({})).await.unwrap(),
        json!({"sleep": null})
    );
    let before = common::now() * 1000;
    let v = c.mutate("sleep.set", json!({"minutes": 30})).await.unwrap();
    let left = v["sleep"]["until_ms"].as_u64().unwrap() - before;
    assert!((1_800_000..1_810_000).contains(&left), "{left}");
    assert_eq!(c.read("sleep.get", json!({})).await.unwrap(), v);
    assert_eq!(env.out.snapshot().2["sleep"], v["sleep"]);
    let v = c.mutate("sleep.set", json!({"track": true})).await.unwrap();
    assert_eq!(v, json!({"sleep": {"track": true}}));
    let v = c.mutate("sleep.clear", json!({})).await.unwrap();
    assert_eq!(v, json!({"sleep": null}));
    for bad in [
        json!({}),
        json!({"minutes": 0}),
        json!({"minutes": 1441}),
        json!({"minutes": "5"}),
        json!({"track": false}),
        json!({"minutes": 5, "track": true}),
    ] {
        let e = c.mutate("sleep.set", bad.clone()).await.unwrap_err();
        assert_eq!(code_of(e), ErrorCode::BadRequest, "{bad}");
    }
}

#[tokio::test]
async fn the_sleep_timer_pauses_another_device_only_if_it_plays() {
    for (playing, pauses) in [(true, 1), (false, 0)] {
        let server = MockServer::start().await;
        let mut p = echo_player();
        p["is_playing"] = json!(playing);
        mount_player(&server, Some(p)).await;
        mount_pause(&server).await;
        let env = start(&server, false, 0).await;
        assert_eq!(env.handler.stop_for_sleep(None).await, Ok(Stop::Done));
        assert_eq!(hits(&server, "PUT", "/me/player/pause").await, pauses);
        // At 61 seconds of 200, it is not the end of the track.
        let uri = Some("spotify:track:2U".to_string());
        let r = env.handler.stop_for_sleep(uri).await;
        assert!(matches!(r, Ok(Stop::NotYet(_))), "{r:?}");
        assert_eq!(hits(&server, "PUT", "/me/player/pause").await, pauses);
    }
}

#[tokio::test]
async fn the_sleep_timer_does_not_take_an_error_for_silence() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/me/player"))
        .respond_with(ResponseTemplate::new(503))
        .mount(&server)
        .await;
    let env = start(&server, false, 0).await;
    assert!(env.handler.stop_for_sleep(None).await.is_err());
}
