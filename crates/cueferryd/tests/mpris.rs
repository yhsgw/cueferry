//! Integration tests for MPRIS. They use a real session bus (skipped where there is no bus).

#![cfg(target_os = "linux")]

use cueferryd::hub::Hub;
use cueferryd::mpris::{self, Call};
use futures_util::StreamExt;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use zbus::Proxy;

const PATH: &str = "/org/mpris/MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";

fn state(status: &str) -> Value {
    // Make the position's reference "now" (so interpolation does not reach the track length).
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    json!({
        "connected": true, "status": status,
        "track": {"uri": "spotify:track:2U", "name": "rise", "artists": ["Origa"],
                  "album": "OST", "duration_ms": 200_000},
        "position_ms": 50_000, "position_ts_ms": now, "speed": 1.0,
        "volume": 40, "shuffle": false, "repeat": "off"
    })
}

type Calls = Arc<Mutex<Vec<(String, Value)>>>;

fn recorder() -> (Call, Calls) {
    let calls: Calls = Arc::default();
    let c = calls.clone();
    let call: Call = Arc::new(move |m, p| {
        c.lock().unwrap().push((m.to_string(), p));
        // As in the real code, use tokio's timer. Waiting directly on the D-Bus side's runtime panics.
        // Only the volume is slowed, to test that other reads do not stall during execution.
        let slow = m == "playback.volume";
        Box::pin(async move {
            tokio::time::sleep(Duration::from_millis(if slow { 800 } else { 1 })).await;
            Ok(())
        })
    });
    (call, calls)
}

struct Env {
    _mpris: mpris::Mpris,
    hub: Arc<Hub>,
    calls: Calls,
    proxy: Proxy<'static>,
}

/// `None` if there is no session bus (the test is skipped).
async fn setup() -> Option<Env> {
    if std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_none() {
        eprintln!("skipping: there is no session bus");
        return None;
    }
    // Tests run in parallel, so each test uses a different name.
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let name = format!(
        "org.mpris.MediaPlayer2.cueferry.test{}n{}",
        std::process::id(),
        N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    );
    let hub = Arc::new(Hub::new(1, state("playing"), 16));
    let (call, calls) = recorder();
    let m = match mpris::start(hub.clone(), call, &name).await {
        Ok(m) => m,
        Err(e) => {
            eprintln!("skipping: cannot connect to the bus: {e}");
            return None;
        }
    };
    let conn = zbus::Connection::session().await.ok()?;
    let proxy = Proxy::new(&conn, name, PATH, PLAYER).await.ok()?;
    Some(Env {
        _mpris: m,
        hub,
        calls,
        proxy,
    })
}

fn last_call(calls: &Calls) -> (String, Value) {
    calls
        .lock()
        .unwrap()
        .last()
        .cloned()
        .expect("the operation did not arrive")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn properties_reflect_the_state() {
    let Some(e) = setup().await else { return };
    let status: String = e.proxy.get_property("PlaybackStatus").await.unwrap();
    assert_eq!(status, "Playing");
    let vol: f64 = e.proxy.get_property("Volume").await.unwrap();
    assert!((vol - 0.4).abs() < 1e-9);
    let shuffle: bool = e.proxy.get_property("Shuffle").await.unwrap();
    assert!(!shuffle);
    let loop_status: String = e.proxy.get_property("LoopStatus").await.unwrap();
    assert_eq!(loop_status, "None");
    let can_control: bool = e.proxy.get_property("CanControl").await.unwrap();
    assert!(can_control);
    let pos: i64 = e.proxy.get_property("Position").await.unwrap();
    assert!((50_000_000..=200_000_000).contains(&pos), "{pos}");
    let md: std::collections::HashMap<String, zbus::zvariant::OwnedValue> =
        e.proxy.get_property("Metadata").await.unwrap();
    assert_eq!(
        String::try_from(md["xesam:title"].try_clone().unwrap()).unwrap(),
        "rise"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn methods_are_forwarded_as_ipc_calls() {
    let Some(e) = setup().await else { return };
    e.proxy.call_method("PlayPause", &()).await.unwrap();
    assert_eq!(
        last_call(&e.calls).0,
        "playback.pause",
        "pauses when playing"
    );
    e.proxy.call_method("Next", &()).await.unwrap();
    assert_eq!(last_call(&e.calls).0, "playback.next");
    e.proxy.call_method("Previous", &()).await.unwrap();
    assert_eq!(last_call(&e.calls).0, "playback.prev");
    e.proxy.call_method("Play", &()).await.unwrap();
    assert_eq!(last_call(&e.calls).0, "playback.play");
    e.proxy.call_method("Stop", &()).await.unwrap();
    assert_eq!(last_call(&e.calls).0, "playback.pause");
    e.proxy
        .call_method("Seek", &(10_000_000i64,))
        .await
        .unwrap();
    let (m, p) = last_call(&e.calls);
    assert_eq!(m, "playback.seek");
    assert!(p["position_ms"].as_u64().unwrap() >= 60_000);
    e.proxy
        .call_method("OpenUri", &("spotify:album:abc",))
        .await
        .unwrap();
    assert_eq!(
        last_call(&e.calls),
        ("playback.play".into(), json!({"uri": "spotify:album:abc"}))
    );
    // A SetPosition for anything other than the current track is ignored.
    let before = e.calls.lock().unwrap().len();
    let other = zbus::zvariant::ObjectPath::try_from("/org/cueferry/track_other").unwrap();
    e.proxy
        .call_method("SetPosition", &(other, 1_000_000i64))
        .await
        .unwrap();
    assert_eq!(e.calls.lock().unwrap().len(), before);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn writable_properties_are_forwarded() {
    let Some(e) = setup().await else { return };
    e.proxy.set_property("Volume", 0.55f64).await.unwrap();
    assert_eq!(
        last_call(&e.calls),
        ("playback.volume".into(), json!({"volume": 55}))
    );
    e.proxy.set_property("Shuffle", true).await.unwrap();
    assert_eq!(
        last_call(&e.calls),
        ("playback.shuffle".into(), json!({"enabled": true}))
    );
    e.proxy
        .set_property("LoopStatus", "Playlist".to_string())
        .await
        .unwrap();
    assert_eq!(
        last_call(&e.calls),
        ("playback.repeat".into(), json!({"mode": "context"}))
    );
    let bad = e
        .proxy
        .set_property("LoopStatus", "Sideways".to_string())
        .await;
    assert!(bad.is_err(), "an invalid value is rejected");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn state_changes_are_announced_as_property_changes() {
    let Some(e) = setup().await else { return };
    let mut changes = e
        .proxy
        .receive_property_changed::<String>("PlaybackStatus")
        .await;
    // Skip the first (current) value and wait for a change.
    e.hub.publish(state("paused"));
    let got = tokio::time::timeout(Duration::from_secs(3), async {
        while let Some(c) = changes.next().await {
            if let Ok(v) = c.get().await
                && v == "Paused"
            {
                return v;
            }
        }
        String::new()
    })
    .await
    .expect("PropertiesChanged did not arrive");
    assert_eq!(got, "Paused");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_slow_setter_does_not_block_other_reads_or_updates() {
    let Some(e) = setup().await else { return };
    let proxy = e.proxy.clone();
    let slow = tokio::spawn(async move { proxy.set_property("Volume", 0.5f64).await });
    tokio::time::sleep(Duration::from_millis(100)).await;
    // Even in the middle of setting the volume (800 ms), reads return immediately.
    let started = std::time::Instant::now();
    let status: String = e.proxy.get_property("PlaybackStatus").await.unwrap();
    assert_eq!(status, "Playing");
    assert!(
        started.elapsed() < Duration::from_millis(400),
        "the read waited for the setup to finish: {:?}",
        started.elapsed()
    );
    // State updates (notifications) do not stall either.
    let mut changes = e
        .proxy
        .receive_property_changed::<String>("PlaybackStatus")
        .await;
    e.hub.publish(state("paused"));
    let got = tokio::time::timeout(Duration::from_millis(400), async {
        while let Some(c) = changes.next().await {
            if c.get().await.is_ok_and(|v| v == "Paused") {
                return true;
            }
        }
        false
    })
    .await;
    assert_eq!(
        got,
        Ok(true),
        "notifications stalled until the setting completed"
    );
    slow.await.unwrap().unwrap();
}

/// The keyring (`zbus::blocking`) must work inside the tokio runtime. If zbus's `tokio` feature gets enabled,
/// it panics here (see the note in `cueferryd/Cargo.toml`).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn blocking_zbus_works_inside_the_tokio_runtime() {
    if std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_none() {
        eprintln!("skipping: there is no session bus");
        return;
    }
    let r = tokio::spawn(async { zbus::blocking::Connection::session().is_ok() }).await;
    assert!(
        r.is_ok(),
        "the blocking connection panicked inside the tokio runtime"
    );
}

fn at(mut st: Value, position_ms: u64) -> Value {
    st["position_ms"] = json!(position_ms);
    st
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn seeked_is_emitted_only_for_a_position_jump_with_the_same_status() {
    let Some(e) = setup().await else { return };
    let mut seeked = e.proxy.receive_signal("Seeked").await.unwrap();
    // Only the state changes (playing -> buffering), and the position's reference changes too, but it is not a seek.
    e.hub.publish(at(state("buffering"), 120_000));
    // With the state unchanged, the position jumped 30 seconds -> a seek.
    e.hub.publish(at(state("buffering"), 150_000));
    let msg = tokio::time::timeout(Duration::from_secs(3), seeked.next())
        .await
        .expect("Seeked did not arrive")
        .unwrap();
    let pos: i64 = msg.body().deserialize().unwrap();
    assert!(
        (149_000_000..=151_000_000).contains(&pos),
        "the first signal is from the second update (150 s): {pos}"
    );
}
