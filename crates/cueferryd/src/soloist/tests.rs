use super::*;
use crate::hub::Hub;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message;

// ---- reducer ----

fn item(name: &str, uri: &str, artists: &[&str], album: &str, dur: u64) -> Value {
    json!({
        "uri": uri, "entity_type": "track",
        "decorations": {
            "identity": {"name": name},
            "parent": {"entity": {"uri": "spotify:album:1", "entity_type": "album",
                       "decorations": {"identity": {"name": album}}}},
            "creators": artists.iter().map(|a| json!({"entity": {
                "uri": "spotify:artist:1", "entity_type": "artist",
                "decorations": {"identity": {"name": a}}}})).collect::<Vec<_>>(),
            "playback": {"duration_ms": dur, "content_ratings": []}
        }
    })
}

fn snapshot() -> Value {
    json!({
        "type": "playback_state", "status": "paused",
        "item": item("date of rebirth", "spotify:track:4L", &["Origa"], "OST", 277881),
        "context": {"uri": "spotify:playlist:1"},
        "position": {"position_ms": 44535, "timestamp_ms": 1000, "speed": 0},
        "volume": 40, "is_active": true,
        "options": {"shuffle": false, "repeat": "off", "playback_speed": 1},
        "available_actions": {"play": {}}
    })
}

#[test]
fn full_snapshot_fills_every_field() {
    let mut s = PlaybackState::default();
    assert!(s.apply(&snapshot()));
    let t = s.track.as_ref().unwrap();
    assert_eq!(t.name, "date of rebirth");
    assert_eq!(t.artists, vec!["Origa"]);
    assert_eq!(t.album.as_deref(), Some("OST"));
    assert_eq!(t.duration_ms, 277881);
    assert_eq!(t.uri, "spotify:track:4L");
    assert_eq!(s.status, "paused");
    assert_eq!((s.position_ms, s.position_ts_ms), (44535, 1000));
    assert_eq!(s.volume, 40);
    assert!(s.is_active);
    assert!(!s.shuffle);
    assert_eq!(s.repeat, "off");
}

#[test]
fn incremental_events_update_only_their_fields() {
    let mut s = PlaybackState::default();
    s.apply(&snapshot());
    assert!(s.apply(&json!({"type": "playback_changed", "status": "playing"})));
    assert_eq!(s.status, "playing");
    assert!(s.apply(&json!({"type": "volume_changed", "volume": 25})));
    assert_eq!(s.volume, 25);
    assert!(s.apply(&json!({"type": "options_changed",
        "options": {"shuffle": true, "repeat": "context"}})));
    assert!(s.shuffle);
    assert_eq!(s.repeat, "context");
    assert!(s.apply(&json!({"type": "position_sync",
        "position": {"position_ms": 5000, "timestamp_ms": 2000, "speed": 1}})));
    assert_eq!((s.position_ms, s.position_ts_ms), (5000, 2000));
    assert!((s.speed - 1.0).abs() < f64::EPSILON);
    assert!(s.apply(&json!({"type": "track_changed",
        "item": item("rise", "spotify:track:2U", &["Origa", "B"], "OST2", 328000)})));
    let t = s.track.as_ref().unwrap();
    assert_eq!((t.name.as_str(), t.artists.len()), ("rise", 2));
    assert_eq!(s.volume, 25, "other fields do not change");
}

#[test]
fn queue_changed_keeps_upcoming_items_only() {
    let mut s = PlaybackState::default();
    let ev = json!({"type": "queue_changed", "previous": [{"item": item("old", "spotify:track:0", &[], "", 1)}],
    "upcoming": [
        {"uid": "q0", "source": "queue", "item": item("rise", "spotify:track:2U", &["Origa"], "A", 1)},
        {"uid": "q1", "source": "context"}
    ]});
    assert!(s.apply(&ev));
    assert_eq!(s.queue.len(), 2, "an entry without an item keeps its row");
    assert_eq!(s.queue[1].name, "");
    assert_eq!(s.queue[0].name, "rise");
    assert_eq!(s.queue[0].artists, vec!["Origa"]);
}

#[test]
fn auth_state_sets_device_info() {
    let mut s = PlaybackState::default();
    assert!(s.apply(&json!({"type": "auth_state", "logged_in": true,
        "is_active": false, "device_name": "cueferry-soloist"})));
    assert!(s.logged_in);
    assert!(!s.is_active);
    assert_eq!(s.device_name, "cueferry-soloist");
}

#[test]
fn device_changed_updates_whether_this_device_is_active() {
    let mut s = PlaybackState::default();
    s.apply(&json!({"type": "auth_state", "logged_in": true,
        "is_active": false, "device_name": "cueferry-soloist"}));
    assert!(s.apply(&json!({"type": "device_changed",
        "is_active": true, "device_name": "cueferry-soloist"})));
    assert!(s.is_active);
    // Playback moved to another device while paused: no other event says so.
    assert!(s.apply(&json!({"type": "device_changed",
        "is_active": false, "device_name": "cueferry-soloist"})));
    assert!(!s.is_active);
    assert_eq!(s.device_name, "cueferry-soloist");
    // The same event again changes nothing.
    assert!(!s.apply(&json!({"type": "device_changed",
        "is_active": false, "device_name": "cueferry-soloist"})));
}

#[test]
fn unknown_malformed_and_no_op_events_report_no_change() {
    let mut s = PlaybackState::default();
    assert!(!s.apply(&json!({"type": "command_result", "command": "play"})));
    assert!(!s.apply(&json!({"type": "something_new", "x": 1})));
    assert!(!s.apply(&json!({"no_type": true})));
    assert!(!s.apply(&json!({"type": "volume_changed"})));
    s.apply(&json!({"type": "volume_changed", "volume": 10}));
    assert!(
        !s.apply(&json!({"type": "volume_changed", "volume": 10})),
        "the same value is not a change"
    );
}

#[test]
fn a_snapshot_with_missing_optional_fields_does_not_panic() {
    let mut s = PlaybackState::default();
    assert!(s.apply(&json!({"type": "playback_state", "status": "paused"})));
    assert!(s.track.is_none());
}

// ---- Connection ----

/// A fake Soloist. When it accepts a connection it sends a snapshot and replies to commands.
async fn fake_soloist(
    reply: impl Fn(&str) -> Value + Send + Sync + 'static,
) -> (
    tempfile::TempDir,
    tokio::task::JoinHandle<()>,
    Arc<std::sync::Mutex<Vec<String>>>,
) {
    let dir = tempfile::tempdir().unwrap();
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    std::fs::write(dir.path().join("ws.addr"), "127.0.0.1").unwrap();
    std::fs::write(dir.path().join("ws.port"), addr.port().to_string()).unwrap();
    let received = Arc::new(std::sync::Mutex::new(Vec::new()));
    let rec = received.clone();
    let task = tokio::spawn(async move {
        loop {
            let (s, _) = l.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(s).await.unwrap();
            ws.send(Message::text(
                json!({"type": "auth_state", "logged_in": true,
                "is_active": true, "device_name": "cueferry-soloist"})
                .to_string(),
            ))
            .await
            .unwrap();
            ws.send(Message::text(snapshot().to_string()))
                .await
                .unwrap();
            while let Some(Ok(m)) = ws.next().await {
                if let Ok(t) = m.to_text() {
                    rec.lock().unwrap().push(t.to_string());
                    let v: Value = serde_json::from_str(t).unwrap();
                    let cmd = v["command"].as_str().unwrap_or("").to_string();
                    ws.send(Message::text(reply(&cmd).to_string()))
                        .await
                        .unwrap();
                }
            }
        }
    });
    (dir, task, received)
}

async fn wait_until(hub: &Hub, pred: impl Fn(&Value) -> bool) -> Value {
    for _ in 0..100 {
        let (_, _, v) = hub.snapshot();
        if pred(&v) {
            return v;
        }
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    panic!("the condition was not met: {:?}", hub.snapshot().2);
}

#[tokio::test]
async fn connects_publishes_state_and_sends_commands() {
    let (dir, task, received) =
        fake_soloist(|c| json!({"type": "command_result", "command": c})).await;
    let hub = Arc::new(Hub::new(1, json!({}), 16));
    let handle = spawn(dir.path().to_path_buf(), hub.clone());
    let v = wait_until(&hub, |v| {
        v["connected"] == true && v["track"]["name"] == "date of rebirth"
    })
    .await;
    assert_eq!(v["volume"], 40);
    handle.command("pause", json!({})).await.unwrap();
    handle
        .command("set_volume", json!({"volume": 55}))
        .await
        .unwrap();
    let got = received.lock().unwrap().clone();
    let first: Value = serde_json::from_str(&got[0]).unwrap();
    assert_eq!(first, json!({"type": "command", "command": "pause"}));
    let second: Value = serde_json::from_str(&got[1]).unwrap();
    assert_eq!(second["volume"], 55);
    assert_eq!(second["command"], "set_volume");
    task.abort();
}

#[tokio::test]
async fn an_error_reply_is_returned_to_the_caller() {
    let (dir, task, _) =
        fake_soloist(|_| json!({"type": "error", "message": "unknown command: x"})).await;
    let hub = Arc::new(Hub::new(1, json!({}), 16));
    let handle = spawn(dir.path().to_path_buf(), hub.clone());
    wait_until(&hub, |v| v["connected"] == true).await;
    let e = handle.command("x", json!({})).await.unwrap_err();
    assert!(matches!(e, CommandError::Rejected(m) if m.contains("unknown command")));
    task.abort();
}

#[tokio::test]
async fn commands_fail_fast_when_the_backend_is_not_running() {
    let dir = tempfile::tempdir().unwrap(); // no ws.port
    let hub = Arc::new(Hub::new(1, json!({}), 16));
    let handle = spawn(dir.path().to_path_buf(), hub.clone());
    let started = std::time::Instant::now();
    let e = handle.command("pause", json!({})).await.unwrap_err();
    assert_eq!(e, CommandError::NotConnected);
    assert!(started.elapsed() < Duration::from_secs(2));
    assert_eq!(hub.snapshot().2["connected"], false);
}

#[tokio::test]
async fn reconnects_after_the_backend_goes_away_and_comes_back() {
    let (dir, task, _) = fake_soloist(|c| json!({"type": "command_result", "command": c})).await;
    let hub = Arc::new(Hub::new(1, json!({}), 16));
    let handle = spawn(dir.path().to_path_buf(), hub.clone());
    wait_until(&hub, |v| v["connected"] == true).await;
    task.abort(); // the backend goes down
    wait_until(&hub, |v| v["connected"] == false).await;
    // Restart in the same place (the port may differ, so rewrite the file).
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    std::fs::write(
        dir.path().join("ws.port"),
        l.local_addr().unwrap().port().to_string(),
    )
    .unwrap();
    let t2 = tokio::spawn(async move {
        let (s, _) = l.accept().await.unwrap();
        let mut ws = tokio_tungstenite::accept_async(s).await.unwrap();
        ws.send(Message::text(snapshot().to_string()))
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_secs(5)).await;
    });
    wait_until(&hub, |v| {
        v["connected"] == true && v["track"]["name"] == "date of rebirth"
    })
    .await;
    drop(handle);
    t2.abort();
}

// ---- Code-review follow-ups ----

#[test]
fn playing_without_a_position_sync_still_advances_the_progress() {
    let mut s = PlaybackState::default();
    s.apply(&snapshot()); // paused、speed 0
    s.apply(&json!({"type": "playback_changed", "status": "playing"}));
    assert!(
        s.speed > 0.0,
        "while playing, the speed must be positive for interpolation"
    );
    s.apply(&json!({"type": "playback_changed", "status": "paused"}));
    assert_eq!(s.speed, 0.0);
}

struct Fake2 {
    dir: tempfile::TempDir,
    received: Arc<std::sync::Mutex<Vec<Value>>>,
    accepts: Arc<std::sync::atomic::AtomicUsize>,
    pong: Arc<std::sync::atomic::AtomicBool>,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for Fake2 {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// A flexible fake Soloist. `script(command)` returns a sequence of (wait in milliseconds, JSON to return).
async fn fake2(
    send_ping: bool,
    script: impl Fn(&str) -> Vec<(u64, Value)> + Send + Sync + 'static,
) -> Fake2 {
    use std::sync::atomic::Ordering;
    let dir = tempfile::tempdir().unwrap();
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    std::fs::write(dir.path().join("ws.addr"), "127.0.0.1").unwrap();
    std::fs::write(
        dir.path().join("ws.port"),
        l.local_addr().unwrap().port().to_string(),
    )
    .unwrap();
    let received = Arc::new(std::sync::Mutex::new(Vec::new()));
    let accepts = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let pong = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (rec, acc, pg) = (received.clone(), accepts.clone(), pong.clone());
    let script = Arc::new(script);
    let task = tokio::spawn(async move {
        // Connections are served side by side; the daemon's queue fetches are neither counted nor recorded.
        let mut connections = tokio::task::JoinSet::new();
        loop {
            let (s, _) = l.accept().await.unwrap();
            let (rec, acc, pg) = (rec.clone(), acc.clone(), pg.clone());
            let script = script.clone();
            connections.spawn(async move {
                let Ok(mut ws) = tokio_tungstenite::accept_async(s).await else {
                    return;
                };
                // A queue fetch speaks first and at once; the command connection waits for the state.
                let first = tokio::time::timeout(Duration::from_millis(100), ws.next())
                    .await
                    .ok()
                    .flatten();
                if let Some(Ok(Message::Text(t))) = &first
                    && t.as_str().contains("get_queue")
                {
                    return;
                }
                acc.fetch_add(1, Ordering::SeqCst);
                ws.send(Message::text(snapshot().to_string()))
                    .await
                    .unwrap();
                if send_ping {
                    ws.send(Message::Ping(vec![1, 2, 3].into())).await.unwrap();
                }
                let (mut sink, stream) = ws.split();
                let mut stream = futures_util::stream::iter(first).chain(stream);
                let (out_tx, mut out_rx) = tokio::sync::mpsc::unbounded_channel::<Message>();
                let writer = tokio::spawn(async move {
                    while let Some(m) = out_rx.recv().await {
                        if sink.send(m).await.is_err() {
                            break;
                        }
                    }
                });
                while let Some(Ok(m)) = stream.next().await {
                    match m {
                        Message::Pong(_) => pg.store(true, Ordering::SeqCst),
                        Message::Text(t) => {
                            let v: Value = serde_json::from_str(t.as_str()).unwrap();
                            rec.lock().unwrap().push(v.clone());
                            let cmd = v["command"].as_str().unwrap_or("").to_string();
                            for (delay, reply) in script(&cmd) {
                                let tx = out_tx.clone();
                                tokio::spawn(async move {
                                    tokio::time::sleep(Duration::from_millis(delay)).await;
                                    let _ = tx.send(Message::text(reply.to_string()));
                                });
                            }
                        }
                        _ => {}
                    }
                }
                writer.abort();
            });
        }
    });
    Fake2 {
        dir,
        received,
        accepts,
        pong,
        task,
    }
}

fn ok(cmd: &str) -> Value {
    json!({"type": "command_result", "command": cmd})
}

#[tokio::test]
async fn pings_from_the_backend_are_answered_even_when_idle() {
    let f = fake2(true, |c| vec![(0, ok(c))]).await;
    let hub = Arc::new(Hub::new(1, json!({}), 16));
    let _h = spawn(f.dir.path().to_path_buf(), hub.clone());
    for _ in 0..50 {
        if f.pong.load(std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
    panic!("no Pong came back");
}

#[tokio::test]
async fn a_result_for_a_different_command_is_not_taken_as_the_answer() {
    // The result of another command arrives first, and the real result a little later.
    let f = fake2(false, |c| vec![(0, ok("other")), (300, ok(c))]).await;
    let hub = Arc::new(Hub::new(1, json!({}), 16));
    let h = spawn(f.dir.path().to_path_buf(), hub.clone());
    wait_until(&hub, |v| v["connected"] == true).await;
    let started = std::time::Instant::now();
    h.command("pause", json!({})).await.unwrap();
    assert!(
        started.elapsed() >= Duration::from_millis(250),
        "completed by the result of another command"
    );
}

#[tokio::test]
async fn a_timed_out_command_drops_the_connection_so_late_replies_cannot_be_misattributed() {
    let f = fake2(false, |c| {
        if c == "slow" {
            vec![]
        } else {
            vec![(0, ok(c))]
        }
    })
    .await;
    let hub = Arc::new(Hub::new(1, json!({}), 16));
    let h = spawn_with(
        f.dir.path().to_path_buf(),
        hub.clone(),
        Duration::from_millis(200),
    );
    wait_until(&hub, |v| v["connected"] == true).await;
    assert_eq!(
        h.command("slow", json!({})).await.unwrap_err(),
        CommandError::Timeout
    );
    // After reconnecting, it works normally on the new connection.
    wait_until(&hub, |v| v["connected"] == true).await;
    for _ in 0..50 {
        if f.accepts.load(std::sync::atomic::Ordering::SeqCst) >= 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        f.accepts.load(std::sync::atomic::Ordering::SeqCst) >= 2,
        "did not reconnect"
    );
    h.command("pause", json!({})).await.unwrap();
}

#[tokio::test]
async fn a_command_whose_caller_gave_up_is_never_sent() {
    let f = fake2(false, |c| {
        if c == "slow" {
            vec![]
        } else {
            vec![(0, ok(c))]
        }
    })
    .await;
    let hub = Arc::new(Hub::new(1, json!({}), 16));
    let h = spawn_with(
        f.dir.path().to_path_buf(),
        hub.clone(),
        Duration::from_millis(300),
    );
    wait_until(&hub, |v| v["connected"] == true).await;
    let h2 = h.clone();
    let a = tokio::spawn(async move { h2.command("slow", json!({})).await });
    tokio::time::sleep(Duration::from_millis(50)).await;
    // B queues behind A's wait for a response, and the caller gives up first.
    let b =
        tokio::time::timeout(Duration::from_millis(30), h.command("skip_next", json!({}))).await;
    assert!(b.is_err());
    let _ = a.await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    wait_until(&hub, |v| v["connected"] == true).await;
    h.command("pause", json!({})).await.unwrap();
    let cmds: Vec<String> = f
        .received
        .lock()
        .unwrap()
        .iter()
        .map(|v| v["command"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(
        cmds,
        ["slow", "pause"],
        "a command that was given up on was sent"
    );
}

#[tokio::test]
async fn a_backend_that_closes_immediately_does_not_cause_a_reconnect_storm() {
    // Close right after accepting a connection.
    let dir = tempfile::tempdir().unwrap();
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    std::fs::write(dir.path().join("ws.addr"), "127.0.0.1").unwrap();
    std::fs::write(
        dir.path().join("ws.port"),
        l.local_addr().unwrap().port().to_string(),
    )
    .unwrap();
    let accepts = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let acc = accepts.clone();
    let t = tokio::spawn(async move {
        loop {
            let (s, _) = l.accept().await.unwrap();
            acc.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let ws = tokio_tungstenite::accept_async(s).await;
            drop(ws);
        }
    });
    let hub = Arc::new(Hub::new(1, json!({}), 16));
    let _h = spawn(dir.path().to_path_buf(), hub);
    tokio::time::sleep(Duration::from_millis(2000)).await;
    t.abort();
    let n = accepts.load(std::sync::atomic::Ordering::SeqCst);
    assert!(n <= 8, "too many reconnects: {n} in 2 seconds");
}

// ---- cover ----

const COVER_L: &str = "https://i.scdn.co/image/ab67616d00001e02aaaaaaaaaaaaaaaaaaaaaaaa";
const COVER_D: &str = "https://i.scdn.co/image/ab67616d00004851bbbbbbbbbbbbbbbbbbbbbbbb";
const COVER_X: &str = "https://i.scdn.co/image/ab67616d0000b273cccccccccccccccccccccccc";

fn with_cover(mut it: Value, covers: Value) -> Value {
    it["decorations"]["visual_identity"] = json!({ "cover": covers });
    it
}

fn track_cover(it: Value) -> Option<String> {
    let mut ev = snapshot();
    ev["item"] = it;
    let mut s = PlaybackState::default();
    s.apply(&ev);
    s.track.and_then(|t| t.cover_url)
}

#[test]
fn the_cover_of_the_playing_track_prefers_large_then_default_then_xlarge_then_small() {
    let base = || item("a", "spotify:track:1", &["x"], "o", 1);
    let c = |size: &str, url: &str| json!({"size": size, "url": url});
    let all = json!([
        c("small", COVER_D),
        c("xlarge", COVER_X),
        c("default", COVER_D),
        c("large", COVER_L)
    ]);
    assert_eq!(
        track_cover(with_cover(base(), all)).as_deref(),
        Some(COVER_L)
    );
    let no_large = json!([c("xlarge", COVER_X), c("default", COVER_D)]);
    assert_eq!(
        track_cover(with_cover(base(), no_large)).as_deref(),
        Some(COVER_D)
    );
    let only_xl = json!([c("small", COVER_D), c("xlarge", COVER_X)]);
    assert_eq!(
        track_cover(with_cover(base(), only_xl)).as_deref(),
        Some(COVER_X)
    );
    let unknown = json!([c("huge", COVER_X)]);
    assert_eq!(
        track_cover(with_cover(base(), unknown)).as_deref(),
        Some(COVER_X)
    );
}

#[test]
fn a_missing_or_invalid_cover_gives_none_and_an_invalid_preferred_one_does_not_hide_a_valid_one() {
    let base = || item("a", "spotify:track:1", &["x"], "o", 1);
    assert_eq!(track_cover(base()), None);
    assert_eq!(track_cover(with_cover(base(), json!([]))), None);
    let bad = json!([{"size": "large", "url": "https://evil.example/x.jpg"}]);
    assert_eq!(track_cover(with_cover(base(), bad)), None);
    let mixed = json!([
        {"size": "large", "url": "http://i.scdn.co/image/ab67616d00001e02aaaaaaaa"},
        {"size": "default", "url": COVER_D},
        {"size": "small"},
    ]);
    assert_eq!(
        track_cover(with_cover(base(), mixed)).as_deref(),
        Some(COVER_D)
    );
}

#[test]
fn the_queue_does_not_carry_covers_and_a_state_without_one_leaves_the_field_out() {
    let mut ev = json!({"type": "queue_changed", "upcoming": []});
    let q = |c| with_cover(item("n", "spotify:track:2", &["y"], "o", 1), c);
    ev["upcoming"] = json!([{"item": q(json!([{"size": "large", "url": COVER_L}]))}]);
    let mut ps = PlaybackState::default();
    ps.apply(&ev);
    assert!(
        ps.queue.iter().all(|t| t.cover_url.is_none()),
        "{:?}",
        ps.queue
    );
    let mut s = PlaybackState::default();
    s.apply(&snapshot());
    let v = serde_json::to_value(&s).unwrap();
    assert!(v["track"].get("cover_url").is_none(), "{v}");
}

#[test]
fn a_queue_entry_without_a_name_keeps_its_row() {
    let mut state = PlaybackState::default();
    state.apply(&json!({"type": "queue_changed", "upcoming": [
        {"uid": "u0", "item": {"uri": "spotify:track:a"}},
        {"uid": "u1"},
        {"uid": "u2", "item": {"uri": "spotify:track:b",
            "decorations": {"identity": {"name": "song b"}}}}
    ]}));
    let rows: Vec<(&str, &str)> = state
        .queue
        .iter()
        .map(|t| (t.uri.as_str(), t.name.as_str()))
        .collect();
    assert_eq!(
        rows,
        [
            ("spotify:track:a", ""),
            ("", ""),
            ("spotify:track:b", "song b")
        ]
    );
}

fn queue_of(n: usize, tag: &str) -> Value {
    let upcoming: Vec<Value> = (0..n)
        .map(|i| {
            let name = format!("{tag}{i}");
            json!({"uid": name, "item": item(&name, &format!("spotify:track:{name}"), &["A"], "B", 1)})
        })
        .collect();
    json!({"type": "queue_changed", "upcoming": upcoming})
}

/// A Soloist that serves several connections at once. The first one is the daemon's own (it gets the
/// snapshot, then `broadcast`); a later one is a queue fetch, answered with `reply` (`None` closes it).
async fn queue_soloist(
    broadcast: Value,
    reply: Option<Value>,
) -> (
    tempfile::TempDir,
    tokio::task::JoinHandle<()>,
    Arc<std::sync::Mutex<Vec<Value>>>,
) {
    let dir = tempfile::tempdir().unwrap();
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    std::fs::write(dir.path().join("ws.addr"), "127.0.0.1").unwrap();
    std::fs::write(
        dir.path().join("ws.port"),
        l.local_addr().unwrap().port().to_string(),
    )
    .unwrap();
    let received = Arc::new(std::sync::Mutex::new(Vec::new()));
    let rec = received.clone();
    let task = tokio::spawn(async move {
        let mut main = true;
        loop {
            let (s, _) = l.accept().await.unwrap();
            let is_main = std::mem::replace(&mut main, false);
            let (broadcast, reply, rec) = (broadcast.clone(), reply.clone(), rec.clone());
            tokio::spawn(async move {
                let mut ws = tokio_tungstenite::accept_async(s).await.unwrap();
                if is_main {
                    for ev in [snapshot(), broadcast] {
                        ws.send(Message::text(ev.to_string())).await.unwrap();
                    }
                }
                while let Some(Ok(m)) = ws.next().await {
                    let Ok(v) = serde_json::from_str::<Value>(m.to_text().unwrap_or("")) else {
                        continue;
                    };
                    rec.lock().unwrap().push(v.clone());
                    if v["command"] == "get_queue" {
                        match &reply {
                            Some(r) => ws.send(Message::text(r.to_string())).await.unwrap(),
                            None => break,
                        }
                    }
                }
            });
        }
    });
    (dir, task, received)
}

/// The names in the published queue once it has `len` rows.
async fn queue_with(hub: &Hub, len: usize) -> Vec<String> {
    for _ in 0..300 {
        let (_, _, s) = hub.snapshot();
        if let Some(q) = s["queue"].as_array()
            && q.len() == len
        {
            return q
                .iter()
                .map(|t| t["name"].as_str().unwrap().into())
                .collect();
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("no queue of {len} rows: {}", hub.snapshot().2);
}

#[tokio::test]
async fn a_capped_queue_event_is_replaced_by_twenty_rows() {
    let (dir, task, received) =
        queue_soloist(queue_of(10, "old"), Some(queue_of(20, "full"))).await;
    let hub = Arc::new(Hub::new(1, json!({}), 4));
    let _h = spawn(dir.path().to_path_buf(), hub.clone());
    assert_eq!(queue_with(&hub, 20).await[19], "full19");
    let sent = received.lock().unwrap().clone();
    assert!(
        sent.iter()
            .any(|v| v["command"] == "get_queue" && v["limit"] == 20),
        "{sent:?}"
    );
    task.abort();
}

#[tokio::test]
async fn a_queue_of_exactly_ten_is_fetched_without_looping() {
    let (dir, task, received) = queue_soloist(queue_of(10, "t"), Some(queue_of(10, "t"))).await;
    let hub = Arc::new(Hub::new(1, json!({}), 4));
    let _h = spawn(dir.path().to_path_buf(), hub.clone());
    queue_with(&hub, 10).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let fetches = received
        .lock()
        .unwrap()
        .iter()
        .filter(|v| v["command"] == "get_queue")
        .count();
    assert!(fetches <= 2, "{fetches}");
    task.abort();
}

#[tokio::test]
async fn a_failed_fetch_keeps_the_ten_rows_of_the_event() {
    let (dir, task, _) = queue_soloist(queue_of(10, "ten"), None).await;
    let hub = Arc::new(Hub::new(1, json!({}), 4));
    let _h = spawn(dir.path().to_path_buf(), hub.clone());
    assert_eq!(queue_with(&hub, 10).await[0], "ten0");
    task.abort();
}

#[test]
fn a_capped_event_applies_at_once_and_leaves_older_rows_unselectable() {
    let mut s = PlaybackState::default();
    s.apply(&queue_of(20, "old"));
    apply_capped(&mut s, &queue_of(10, "new"));
    assert_eq!(
        s.queue.len(),
        20,
        "the list does not shrink while the rest is fetched"
    );
    assert_eq!(s.queue[0].uri, "spotify:track:new0");
    assert_eq!(s.queue[9].uri, "spotify:track:new9");
    assert_eq!(s.queue[10].name, "old10");
    assert!(s.queue[10..].iter().all(|t| t.uri.is_empty()));
}
