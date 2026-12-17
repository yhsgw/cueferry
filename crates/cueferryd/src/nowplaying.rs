//! The OS-independent half of "Now Playing" (media keys on macOS): what to show, which operation a key means,
//! and the two tasks that connect them to Soloist's state and to the daemon's operations.
//!
//! - State comes from `soloist_hub` (Soloist's own state), not the screens' `Hub`, so showing it adds no Web API polling.
//! - Something is shown only while this device (this Mac's Soloist) is the playback target.
//! - A key handler must not wait for the network, so keys are queued here and run by `command_worker`.

use crate::hub::{Hub, Subscription};
use crate::media::{Call, duration_ms, position_ms};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;
use std::time::Instant;
use tokio::sync::mpsc::Receiver;

/// How many key presses may wait for the daemon. A key handler must not block, so a full queue fails the key.
pub const QUEUE: usize = 8;
/// A press older than this is dropped (a slow operation must not leave old keys to fire later).
pub const MAX_AGE: Duration = Duration::from_secs(3);

/// What the system's Now Playing display shows.
#[derive(Debug, Clone, PartialEq)]
pub struct NowPlaying {
    pub title: String,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub duration_s: Option<f64>,
    /// The position at the time the view was made. The system advances it itself at `rate`.
    pub elapsed_s: f64,
    /// The play / pause state shown (buffering counts as playing).
    pub playing: bool,
    /// How fast the position advances: 1.0 only while really playing (it is frozen while buffering).
    pub rate: f64,
}

/// What to show for a state, or `None` to show nothing (another device is the target, not connected, no track).
pub fn view(st: &Value, now_ms: u64) -> Option<NowPlaying> {
    // `logged_in` may be absent (an older state); only an explicit false hides it.
    if !st["connected"].as_bool().unwrap_or(false)
        || !st["is_active"].as_bool().unwrap_or(false)
        || st["logged_in"].as_bool() == Some(false)
    {
        return None;
    }
    let t = &st["track"];
    let title = t["name"].as_str()?.to_string();
    let artists: Vec<&str> = t["artists"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    Some(NowPlaying {
        title,
        artist: (!artists.is_empty()).then(|| artists.join(", ")),
        album: t["album"].as_str().map(str::to_string),
        duration_s: duration_ms(st).map(|d| d as f64 / 1000.0),
        elapsed_s: position_ms(st, now_ms) as f64 / 1000.0,
        playing: matches!(st["status"].as_str(), Some("playing" | "buffering")),
        rate: if st["status"].as_str() == Some("playing") {
            1.0
        } else {
            0.0
        },
    })
}

/// A key press.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Play,
    Pause,
    TogglePlayPause,
    Next,
    Previous,
}

/// The IPC operation a key means for this state. `None` while this device is not shown (it is not the target).
pub fn plan(cmd: Command, st: &Value) -> Option<(&'static str, Value)> {
    let v = view(st, 0)?;
    let method = match cmd {
        Command::Play => "playback.play",
        Command::Pause => "playback.pause",
        Command::TogglePlayPause if v.playing => "playback.pause",
        Command::TogglePlayPause => "playback.play",
        Command::Next => "playback.next",
        Command::Previous => "playback.prev",
    };
    Some((method, json!({})))
}

/// Call `apply` with what to show, at the start and whenever it changes. A state that shows the same thing is not applied again.
/// If the subscription is cut off (it overflowed), take it again.
pub async fn watch(hub: Arc<Hub>, now_ms: impl Fn() -> u64, apply: impl Fn(Option<NowPlaying>)) {
    let mut sub: Subscription = hub.subscribe();
    let mut cur = sub.state.clone();
    apply(view(&cur, now_ms()));
    loop {
        let prev = cur;
        cur = match sub.rx.recv().await {
            Some(ev) => ev.data,
            None => {
                tokio::time::sleep(Duration::from_millis(200)).await;
                sub = hub.subscribe();
                sub.state.clone()
            }
        };
        // Both are read at the same instant, so only a real change (track, pause, seek, ownership) differs,
        // not the passing of time or an unrelated update such as the volume.
        let now = now_ms();
        let shown = view(&cur, now);
        if shown != view(&prev, now) {
            apply(shown);
        }
    }
}

/// A queued key press.
#[derive(Debug, Clone, Copy)]
pub struct Press {
    pub cmd: Command,
    pub at: Instant,
}

/// Run the queued keys one at a time against the latest state. A failure is only reported; a press older than
/// `MAX_AGE` is dropped. Ends when the queue is closed.
pub async fn command_worker(mut rx: Receiver<Press>, hub: Arc<Hub>, call: Call) {
    while let Some(Press { cmd, at }) = rx.recv().await {
        if at.elapsed() > MAX_AGE {
            continue;
        }
        let (_, _, st) = hub.snapshot();
        let Some((method, params)) = plan(cmd, &st) else {
            continue;
        };
        if let Err(e) = call(method, params).await {
            eprintln!("cueferryd: media key {method} failed: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hub::Hub;
    use serde_json::{Value, json};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    fn state(status: &str) -> Value {
        json!({
            "connected": true, "is_active": true, "status": status,
            "track": {"uri": "spotify:track:2U", "name": "rise", "artists": ["Origa", "B"],
                      "album": "OST", "duration_ms": 200_000},
            "position_ms": 50_000, "position_ts_ms": 1_000, "speed": 1.0
        })
    }

    #[test]
    fn a_playing_track_on_this_device_is_shown_with_an_interpolated_position() {
        let v = view(&state("playing"), 3_000).unwrap();
        assert_eq!(v.title, "rise");
        assert_eq!(v.artist.as_deref(), Some("Origa, B"));
        assert_eq!(v.album.as_deref(), Some("OST"));
        assert_eq!(v.duration_s, Some(200.0));
        assert_eq!(v.elapsed_s, 52.0);
        assert!(v.playing);
    }

    #[test]
    fn a_paused_track_keeps_its_position() {
        let v = view(&state("paused"), 9_000).unwrap();
        assert_eq!(v.elapsed_s, 50.0);
        assert!(!v.playing);
    }

    #[test]
    fn buffering_shows_playing_but_the_clock_is_frozen() {
        let v = view(&state("buffering"), 9_000).unwrap();
        assert!(v.playing, "the play button state");
        assert_eq!(v.rate, 0.0, "the position does not advance while buffering");
        assert_eq!(v.elapsed_s, 50.0);
        assert_eq!(view(&state("playing"), 9_000).unwrap().rate, 1.0);
        assert_eq!(view(&state("paused"), 9_000).unwrap().rate, 0.0);
    }

    #[test]
    fn the_position_stays_inside_the_track() {
        let mut st = state("playing");
        st["position_ms"] = json!(199_000);
        assert_eq!(view(&st, 1_000 + 60_000).unwrap().elapsed_s, 200.0);
    }

    #[test]
    fn logging_out_hides_it_even_if_this_device_is_still_marked_active() {
        let mut st = state("playing");
        st["logged_in"] = json!(false);
        assert_eq!(view(&st, 2_000), None);
        st["logged_in"] = json!(true);
        assert!(view(&st, 2_000).is_some());
    }

    #[test]
    fn nothing_is_shown_unless_this_device_is_connected_and_active_with_a_track() {
        let mut st = state("playing");
        st["is_active"] = json!(false);
        assert_eq!(view(&st, 2_000), None, "another device is the target");
        let mut st = state("playing");
        st["connected"] = json!(false);
        assert_eq!(view(&st, 2_000), None, "not connected");
        let mut st = state("playing");
        st["track"] = json!({});
        assert_eq!(view(&st, 2_000), None, "no track");
        assert_eq!(view(&json!({}), 2_000), None);
    }

    #[test]
    fn optional_fields_may_be_missing() {
        let st = json!({"connected": true, "is_active": true, "status": "paused",
                        "track": {"name": "x"}});
        let v = view(&st, 0).unwrap();
        assert_eq!((v.artist, v.album, v.duration_s), (None, None, None));
    }

    #[test]
    fn commands_map_to_the_same_operations_as_ipc() {
        let playing = state("playing");
        let paused = state("paused");
        assert_eq!(
            plan(Command::Play, &paused),
            Some(("playback.play", json!({})))
        );
        assert_eq!(
            plan(Command::Pause, &playing),
            Some(("playback.pause", json!({})))
        );
        assert_eq!(
            plan(Command::Next, &playing),
            Some(("playback.next", json!({})))
        );
        assert_eq!(
            plan(Command::Previous, &playing),
            Some(("playback.prev", json!({})))
        );
        assert_eq!(
            plan(Command::TogglePlayPause, &playing),
            Some(("playback.pause", json!({})))
        );
        assert_eq!(
            plan(Command::TogglePlayPause, &paused),
            Some(("playback.play", json!({})))
        );
    }

    #[test]
    fn no_command_is_sent_unless_this_device_is_the_target() {
        let mut st = state("playing");
        st["is_active"] = json!(false);
        for c in [
            Command::Play,
            Command::Pause,
            Command::TogglePlayPause,
            Command::Next,
            Command::Previous,
        ] {
            assert_eq!(plan(c, &st), None, "{c:?}");
        }
    }

    type Seen = Arc<Mutex<Vec<Option<NowPlaying>>>>;

    async fn wait_for(seen: &Seen, n: usize) {
        for _ in 0..200 {
            if seen.lock().unwrap().len() >= n {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("expected {n} updates, got {:?}", seen.lock().unwrap());
    }

    #[tokio::test]
    async fn watch_applies_each_change_once_and_clears_when_the_target_moves() {
        let hub = Arc::new(Hub::new(1, json!({}), 8));
        let seen: Seen = Arc::default();
        let s = seen.clone();
        let task = tokio::spawn(watch(
            hub.clone(),
            || 2_000,
            move |v| s.lock().unwrap().push(v),
        ));
        wait_for(&seen, 1).await;
        assert_eq!(
            seen.lock().unwrap()[0],
            None,
            "the first update is the empty state"
        );

        hub.publish(state("playing"));
        wait_for(&seen, 2).await;
        hub.publish(state("playing"));
        let mut louder = state("playing");
        louder["volume"] = json!(80);
        hub.publish(louder);
        hub.publish(state("paused"));
        wait_for(&seen, 3).await;
        let mut other = state("playing");
        other["is_active"] = json!(false);
        hub.publish(other);
        wait_for(&seen, 4).await;

        let seen = seen.lock().unwrap();
        assert_eq!(
            seen.len(),
            4,
            "a repeat or an unrelated update was applied again: {seen:?}"
        );
        assert!(seen[1].as_ref().unwrap().playing);
        assert!(!seen[2].as_ref().unwrap().playing);
        assert_eq!(seen[3], None);
        task.abort();
    }

    fn recording_call() -> (
        Call,
        Arc<Mutex<Vec<&'static str>>>,
        tokio::sync::mpsc::UnboundedReceiver<()>,
    ) {
        let log: Arc<Mutex<Vec<&'static str>>> = Arc::default();
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let l = log.clone();
        let call: Call = Arc::new(move |method, _params| {
            let (l, tx) = (l.clone(), tx.clone());
            Box::pin(async move {
                l.lock().unwrap().push(method);
                let _ = tx.send(());
                if method == "playback.next" {
                    Err("boom".to_string())
                } else {
                    Ok(())
                }
            })
        });
        (call, log, rx)
    }

    fn press(cmd: Command) -> Press {
        Press {
            cmd,
            at: Instant::now(),
        }
    }

    #[tokio::test]
    async fn an_old_press_is_dropped_and_a_full_queue_refuses_the_next_one() {
        let hub = Arc::new(Hub::new(1, state("playing"), 8));
        let (call, log, _done) = recording_call();
        let (tx, rx) = tokio::sync::mpsc::channel(QUEUE);
        let old = Instant::now()
            .checked_sub(MAX_AGE + Duration::from_secs(1))
            .unwrap();
        tx.send(Press {
            cmd: Command::Pause,
            at: old,
        })
        .await
        .unwrap();
        tx.send(press(Command::Play)).await.unwrap();
        drop(tx);
        command_worker(rx, hub, call).await;
        assert_eq!(
            *log.lock().unwrap(),
            ["playback.play"],
            "the old press did not run"
        );

        // Nobody is draining: the queue holds QUEUE presses, and the key handler must fail instead of waiting.
        let (tx, _rx) = tokio::sync::mpsc::channel(QUEUE);
        for _ in 0..QUEUE {
            tx.try_send(press(Command::Next)).unwrap();
        }
        assert!(tx.try_send(press(Command::Next)).is_err());
    }

    #[tokio::test]
    async fn the_worker_runs_commands_against_the_latest_state_and_survives_a_failure() {
        let hub = Arc::new(Hub::new(1, state("playing"), 8));
        let (call, log, mut done) = recording_call();
        let (tx, rx) = tokio::sync::mpsc::channel(QUEUE);
        let worker = tokio::spawn(command_worker(rx, hub.clone(), call));

        tx.send(press(Command::TogglePlayPause)).await.unwrap();
        done.recv().await;
        tx.send(press(Command::Next)).await.unwrap(); // fails inside the call
        done.recv().await;
        hub.publish(state("paused"));
        tx.send(press(Command::TogglePlayPause)).await.unwrap();
        done.recv().await;
        assert_eq!(
            *log.lock().unwrap(),
            ["playback.pause", "playback.next", "playback.play"]
        );

        let mut other = state("playing");
        other["is_active"] = json!(false);
        hub.publish(other);
        tx.send(press(Command::Play)).await.unwrap();
        drop(tx);
        worker.await.unwrap();
        assert_eq!(
            log.lock().unwrap().len(),
            3,
            "nothing is sent when this device is not the target"
        );
    }
}
