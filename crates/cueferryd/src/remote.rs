//! The playback state of other Connect devices (a smart speaker, a phone, and so on), and merging state.
//!
//! - If Soloist (this PC) is active, state comes from Soloist's WebSocket (as before).
//! - If another device is active, the state obtained from the Web API (`GET /me/player`) is output as JSON of the same shape.
//! - Fetching happens at a fixed interval, only while there are subscribers such as the TUI (so the Web API quota is not wasted).
//!   Right after an operation or a switch of the playback target, it fetches immediately.
//!
//! The output JSON adds `control` (`soloist` / `remote`), which shows the target of operations.

use crate::hub::Hub;
use cueferry_core::api::{ApiClient, ApiError};
use cueferry_core::store::TokenStore;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{Notify, watch};
use tokio::task::JoinHandle;

/// The fetch interval while there are subscribers.
pub const POLL_INTERVAL: Duration = Duration::from_secs(3);
/// The fetch interval while Soloist is the target. Soloist pushes its own state, so the Web API is only a safety net
/// for noticing another device taking over (which also wakes the poller at once, see `spawn_mux`).
pub const SOLOIST_POLL_INTERVAL: Duration = Duration::from_secs(15);
/// How long an accepted shuffle or repeat value is kept over what `GET /me/player` says (Spotify lags behind a change).
pub const HOLD_SECS: u64 = 10;
/// The wait after a failed fetch.
const ERROR_BACKOFF: Duration = Duration::from_secs(10);
/// The wait after a 429 that says nothing about how long (for example `QUOTA_EXCEEDED`): a probe interval.
const QUOTA_BACKOFF: Duration = Duration::from_secs(60);
/// The longest `Retry-After` that is believed.
const MAX_RETRY_AFTER: Duration = Duration::from_secs(3600);

/// How long the poller waits after `e`. A known `Retry-After` is honored (never shorter than the normal backoff, capped
/// so a bogus value cannot silence the poller for good); a 429 without one waits a probe interval.
fn backoff_for(e: &ApiError) -> Duration {
    match e {
        ApiError::RateLimited {
            retry_after_secs: Some(n),
            ..
        } => Duration::from_secs(*n).clamp(ERROR_BACKOFF, MAX_RETRY_AFTER),
        ApiError::RateLimited { .. } => QUOTA_BACKOFF,
        _ => ERROR_BACKOFF,
    }
}

/// Turn the response of `GET /me/player` into JSON of the same shape as Soloist's state. `now_ms` is the time it was received.
/// The position is based on the time it was received, not the server's clock (to avoid the effect of clock skew).
/// The cover of the playing item: among the valid images the smallest one that is at least 250 px wide
/// (Spotify gives 640, 300 and 64), else the widest one.
fn pick_cover(images: &Value) -> Option<String> {
    let mut valid: Vec<(u64, &str)> = images
        .as_array()?
        .iter()
        .filter_map(|i| Some((i["width"].as_u64().unwrap_or(0), i["url"].as_str()?)))
        .filter(|(_, url)| cueferry_proto::uri::valid_cover_url(url))
        .collect();
    valid.sort_by_key(|(w, _)| *w);
    valid
        .iter()
        .find(|(w, _)| *w >= 250)
        .or(valid.last())
        .map(|(_, url)| url.to_string())
}

pub fn remote_view(player: &Value, now_ms: u64) -> Value {
    let playing = player["is_playing"].as_bool().unwrap_or(false);
    let item = &player["item"];
    let track = item["name"].as_str().map(|name| {
        let mut t = json!({
            "uri": item["uri"].as_str().unwrap_or(""),
            "name": name,
            "artists": item["artists"].as_array().map(|a| a.iter()
                .filter_map(|x| x["name"].as_str()).collect::<Vec<_>>()).unwrap_or_default(),
            "album": item["album"]["name"].as_str(),
            "duration_ms": item["duration_ms"].as_u64().unwrap_or(0),
        });
        // The queue does not carry covers; the field is left out when there is none.
        if let Some(url) = pick_cover(&item["album"]["images"]) {
            t["cover_url"] = json!(url);
        }
        t
    });
    json!({
        "connected": true,
        "logged_in": true,
        "is_active": player["device"]["is_active"].as_bool().unwrap_or(true),
        "device_name": player["device"]["name"].as_str().unwrap_or(""),
        "status": if playing { "playing" } else { "paused" },
        "track": track,
        "position_ms": player["progress_ms"].as_u64().unwrap_or(0),
        "position_ts_ms": now_ms,
        "speed": if playing { 1.0 } else { 0.0 },
        "volume": player["device"]["volume_percent"].as_u64().unwrap_or(0).min(100),
        "shuffle": player["shuffle_state"].as_bool().unwrap_or(false),
        "repeat": match player["repeat_state"].as_str() {
            Some("track") => "track",
            Some("context") => "context",
            _ => "off",
        },
        // The poller fills in the queue (it is fetched separately).
        "queue": [],
        "control": "remote",
    })
}

/// Turn the response of `GET /me/player/queue` into the `queue` array of the state (tracks only; episodes too, by name).
pub fn queue_view(resp: &Value) -> Value {
    let items = resp["queue"].as_array().map(|a| {
        a.iter()
            // Every entry keeps its row, even without a name: `playback.skip_to` counts rows.
            .map(|item| {
                json!({
                    "uri": item["uri"].as_str().unwrap_or(""),
                    "name": item["name"].as_str().unwrap_or(""),
                    "artists": item["artists"].as_array().map(|a| a.iter()
                        .filter_map(|x| x["name"].as_str()).collect::<Vec<_>>()).unwrap_or_default(),
                    "album": item["album"]["name"].as_str(),
                    "duration_ms": item["duration_ms"].as_u64().unwrap_or(0),
                })
            })
            .collect::<Vec<_>>()
    });
    json!(items.unwrap_or_default())
}

/// Decide the state to show on screen, from Soloist's state and the other device's state.
/// If Soloist is active, Soloist. Otherwise, if another device is active, that one.
pub fn merge(soloist: &Value, remote: Option<&Value>) -> Value {
    let soloist_active = soloist["is_active"].as_bool().unwrap_or(false);
    match remote {
        Some(r) if !soloist_active => r.clone(),
        _ => {
            let mut s = if soloist.is_object() {
                soloist.clone()
            } else {
                json!({})
            };
            s["control"] = json!("soloist");
            s
        }
    }
}

/// The task that merges state. It feeds Soloist's state (the `soloist` subscription) and the other device's state (`remote`)
/// into `out`. The same content is not sent twice in a row.
/// `soloist_active` is told whether Soloist is the target (the poller slows down while it is, and wakes when it changes).
pub fn spawn_mux(
    soloist: Arc<Hub>,
    mut remote: watch::Receiver<Option<Value>>,
    out: Arc<Hub>,
    soloist_active: watch::Sender<bool>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut sub = soloist.subscribe();
        let mut cur = sub.state.clone();
        let mut remote_open = true;
        let mut last: Option<Value> = None;
        loop {
            soloist_active.send_if_modified(|v| {
                let now = cur["is_active"].as_bool().unwrap_or(false);
                let changed = *v != now;
                *v = now;
                changed
            });
            let merged = merge(&cur, remote.borrow().as_ref());
            if last.as_ref() != Some(&merged) {
                out.publish(merged.clone());
                last = Some(merged);
            }
            tokio::select! {
                ev = sub.rx.recv() => match ev {
                    Some(e) => cur = e.data,
                    None => {
                        // It was cut off (overflowed). Take it again after a gap.
                        tokio::time::sleep(Duration::from_millis(200)).await;
                        sub = soloist.subscribe();
                        cur = sub.state.clone();
                    }
                },
                r = async {
                    if remote_open { remote.changed().await.is_ok() } else { std::future::pending().await }
                } => {
                    if !r {
                        remote_open = false;
                    }
                }
            }
        }
    })
}

/// Shuffle and repeat values Spotify accepted, kept until Spotify reports them (or `HOLD_SECS` pass). Right after
/// a change `GET /me/player` still answers with the old value, and nothing would fetch again while nobody watches.
#[derive(Default)]
pub struct HeldOptions {
    shuffle: Option<(bool, Instant)>,
    repeat: Option<(String, Instant)>,
}

impl HeldOptions {
    /// Remember accepted values; a field given as `None` keeps what it held.
    pub fn note(&mut self, shuffle: Option<bool>, repeat: Option<&str>, now: Instant) {
        let until = now + Duration::from_secs(HOLD_SECS);
        if let Some(s) = shuffle {
            self.shuffle = Some((s, until));
        }
        if let Some(r) = repeat {
            self.repeat = Some((r.to_string(), until));
        }
    }

    /// Put the held values into a fetched view. A value that expired or that Spotify now reports is dropped.
    pub fn apply(&mut self, view: &mut Value, now: Instant) {
        if let Some((want, until)) = self.shuffle {
            if now >= until || view["shuffle"].as_bool() == Some(want) {
                self.shuffle = None;
            } else {
                view["shuffle"] = json!(want);
            }
        }
        if let Some((want, until)) = self.repeat.clone() {
            if now >= until || view["repeat"].as_str() == Some(want.as_str()) {
                self.repeat = None;
            } else {
                view["repeat"] = json!(want);
            }
        }
    }
}

/// The entry point for requesting a fetch of other devices' state.
#[derive(Clone)]
pub struct RemoteHandle {
    notify: Arc<Notify>,
    held: Arc<Mutex<HeldOptions>>,
}

impl RemoteHandle {
    /// Fetch right away (right after an operation or a switch of the playback target).
    pub fn refresh(&self) {
        self.notify.notify_one();
    }

    /// Spotify accepted a shuffle or repeat change: show it even if the next fetch still has the old value.
    pub fn note_options(&self, shuffle: Option<bool>, repeat: Option<&str>) {
        if let Ok(mut h) = self.held.lock() {
            h.note(shuffle, repeat, Instant::now());
        }
    }
}

pub(crate) fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// The task that fetches other devices' state. It fetches every `interval`, only while `out` (the Hub for screens) has more subscribers than `baseline`
/// (`baseline` is the number of always-present subscribers; it is 1 only when MPRIS could be started).
/// If a `refresh` is requested, it fetches right away even with no subscribers.
pub fn spawn_poller<S: TokenStore + Send + Sync + 'static>(
    api: Arc<ApiClient<S>>,
    tx: watch::Sender<Option<Value>>,
    out: Arc<Hub>,
    baseline: Arc<std::sync::atomic::AtomicUsize>,
    interval: Duration,
    soloist_interval: Duration,
    mut soloist_active: watch::Receiver<bool>,
) -> (RemoteHandle, JoinHandle<()>) {
    let notify = Arc::new(Notify::new());
    let held = Arc::new(Mutex::new(HeldOptions::default()));
    let handle = RemoteHandle {
        notify: notify.clone(),
        held: held.clone(),
    };
    let task = tokio::spawn(async move {
        // The queue is fetched only when the track changes or a refresh is requested (so the Web API quota is saved).
        let mut last_uri: Option<String> = None;
        let mut queue = json!([]);
        // The last queue fetch failed: fetch it again on the next poll even for the same track.
        let mut queue_stale = false;
        loop {
            // While Soloist is the target its own events carry the state: poll slowly. A change of who is the target
            // fetches at once (and restarts the wait with the interval that now applies).
            let wait = if *soloist_active.borrow() {
                soloist_interval
            } else {
                interval
            };
            let mut notified = false;
            let mut woke = false;
            tokio::select! {
                _ = notify.notified() => notified = true,
                r = soloist_active.changed() => woke = r.is_ok(),
                _ = tokio::time::sleep(wait) => {}
            }
            // A change of who is the target also refetches the queue (the same track may now have another queue),
            // but only when someone is watching (unlike an explicit refresh).
            let requested = notified || woke;
            if !notified
                && out.subscriber_count() <= baseline.load(std::sync::atomic::Ordering::Relaxed)
            {
                continue;
            }
            match api.player().await {
                Ok(Some(p)) => {
                    // The position is from now, not from after the queue was read.
                    let read_ms = now_ms();
                    let uri = p["item"]["uri"].as_str().map(str::to_string);
                    let mut wait = None;
                    if requested || queue_stale || uri != last_uri {
                        match api.player_queue().await {
                            Ok(Some(q)) => {
                                queue = queue_view(&q);
                                last_uri = uri;
                                queue_stale = false;
                            }
                            // No active device: the queue is empty.
                            Ok(None) => {
                                queue = json!([]);
                                last_uri = uri;
                                queue_stale = false;
                            }
                            // A failure is retried on the next poll. The previous track's queue is not kept.
                            Err(e) => {
                                queue_stale = true;
                                if uri != last_uri {
                                    queue = json!([]);
                                }
                                // Only a 429 waits; other failures are retried at the next poll.
                                if matches!(e, ApiError::RateLimited { .. }) {
                                    wait = Some(backoff_for(&e));
                                }
                            }
                        }
                    }
                    let mut v = remote_view(&p, read_ms);
                    v["queue"] = queue.clone();
                    if let Ok(mut h) = held.lock() {
                        h.apply(&mut v, Instant::now());
                    }
                    let _ = tx.send(Some(v));
                    if let Some(w) = wait {
                        tokio::time::sleep(w).await;
                    }
                }
                // There is no active device.
                Ok(None) => {
                    let _ = tx.send(None);
                }
                // On failure, keep the previous state and wait (so the quota is not used up).
                Err(e) => tokio::time::sleep(backoff_for(&e)).await,
            }
        }
    });
    (handle, task)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cueferry_core::api::ApiError;

    fn limited(retry_after_secs: Option<u64>, quota_exceeded: bool) -> ApiError {
        ApiError::RateLimited {
            retry_after_secs,
            quota_exceeded,
        }
    }

    #[test]
    fn a_known_retry_after_is_honored_even_when_long() {
        assert_eq!(
            backoff_for(&limited(Some(120), false)),
            Duration::from_secs(120)
        );
        assert_eq!(
            backoff_for(&limited(Some(900), true)),
            Duration::from_secs(900),
            "a known wait wins over the quota fallback"
        );
    }

    #[test]
    fn a_short_or_zero_retry_after_still_waits_the_normal_backoff() {
        assert_eq!(backoff_for(&limited(Some(0), false)), ERROR_BACKOFF);
        assert_eq!(backoff_for(&limited(Some(3), false)), ERROR_BACKOFF);
    }

    #[test]
    fn an_absurd_retry_after_is_capped() {
        assert_eq!(
            backoff_for(&limited(Some(10_000_000), false)),
            Duration::from_secs(3600)
        );
    }

    #[test]
    fn a_429_without_a_wait_uses_the_quota_fallback() {
        assert_eq!(backoff_for(&limited(None, true)), QUOTA_BACKOFF);
        assert_eq!(backoff_for(&limited(None, false)), QUOTA_BACKOFF);
    }

    #[test]
    fn other_errors_keep_the_short_backoff() {
        assert_eq!(backoff_for(&ApiError::Server(500)), ERROR_BACKOFF);
        assert_eq!(backoff_for(&ApiError::NotFound), ERROR_BACKOFF);
    }

    fn player() -> Value {
        json!({
            "device": {"id": "d1", "name": "Room", "type": "Speaker", "is_active": true,
                       "volume_percent": 24},
            "repeat_state": "context", "shuffle_state": true,
            "progress_ms": 61_000, "is_playing": true, "timestamp": 1,
            "item": {"uri": "spotify:track:2U", "name": "rise", "duration_ms": 200_000,
                     "artists": [{"name": "Origa"}, {"name": "B"}],
                     "album": {"name": "OST"}}
        })
    }

    const IMG_640: &str = "https://i.scdn.co/image/ab67616d0000b273aaaaaaaaaaaaaaaaaaaaaaaa";
    const IMG_300: &str = "https://i.scdn.co/image/ab67616d00001e02bbbbbbbbbbbbbbbbbbbbbbbb";
    const IMG_64: &str = "https://i.scdn.co/image/ab67616d00004851cccccccccccccccccccccccc";

    fn with_images(images: Value) -> Value {
        let mut p = player();
        p["item"]["album"]["images"] = images;
        p
    }

    #[test]
    fn the_cover_is_the_smallest_valid_image_of_at_least_250_px_else_the_widest() {
        let img = |w: u64, u: &str| json!({"width": w, "height": w, "url": u});
        let v = remote_view(
            &with_images(json!([
                img(640, IMG_640),
                img(300, IMG_300),
                img(64, IMG_64)
            ])),
            1,
        );
        assert_eq!(v["track"]["cover_url"], IMG_300);
        let small = remote_view(&with_images(json!([img(64, IMG_64), img(200, IMG_300)])), 1);
        assert_eq!(
            small["track"]["cover_url"], IMG_300,
            "the widest when none reaches 250"
        );
        let bad = remote_view(
            &with_images(json!([
                img(300, "https://evil.example/a.jpg"),
                img(640, IMG_640)
            ])),
            1,
        );
        assert_eq!(
            bad["track"]["cover_url"], IMG_640,
            "an invalid URL is skipped"
        );
    }

    #[test]
    fn no_images_means_no_field_and_the_queue_never_has_one() {
        let v = remote_view(&player(), 1);
        assert!(v["track"].get("cover_url").is_none(), "{v}");
        let none = remote_view(&with_images(json!([])), 1);
        assert!(none["track"].get("cover_url").is_none());
        let q = queue_view(&json!({"queue": [{"uri": "spotify:track:3X", "name": "n",
            "album": {"name": "A", "images": [{"width": 300, "url": IMG_300}]}}]}));
        assert!(q[0].get("cover_url").is_none(), "{q}");
        let idle = remote_view(&json!({"device": {"name": "Room"}, "item": null}), 1);
        assert!(idle["track"].is_null());
    }

    #[test]
    fn the_queue_view_has_the_same_shape_as_the_soloist_queue() {
        let q = json!({"currently_playing": {"name": "now"}, "queue": [
            {"uri": "spotify:track:3X", "name": "bare", "duration_ms": 90_000,
             "artists": [{"name": "A"}, {"name": "B"}], "album": {"name": "Alb"}},
            {"name": null},
            {"uri": "spotify:episode:9", "name": "ep", "duration_ms": 5}
        ]});
        let v = queue_view(&q);
        assert_eq!(
            v.as_array().unwrap().len(),
            3,
            "an entry without a name keeps its row, so the rows match the real queue"
        );
        assert_eq!(v[0]["uri"], "spotify:track:3X");
        assert_eq!(v[0]["artists"], json!(["A", "B"]));
        assert_eq!(v[0]["album"], "Alb");
        assert_eq!(v[0]["duration_ms"], 90_000);
        assert_eq!(v[1]["name"], "");
        assert_eq!(v[1]["uri"], "");
        assert_eq!(v[2]["name"], "ep");
        assert_eq!(queue_view(&json!({})), json!([]));
    }

    #[test]
    fn the_remote_view_has_the_same_shape_as_the_soloist_state() {
        let v = remote_view(&player(), 5_000);
        assert_eq!(v["device_name"], "Room");
        assert_eq!(v["status"], "playing");
        assert_eq!(v["track"]["name"], "rise");
        assert_eq!(v["track"]["artists"], json!(["Origa", "B"]));
        assert_eq!(v["track"]["album"], "OST");
        assert_eq!(v["track"]["duration_ms"], 200_000);
        assert_eq!(v["position_ms"], 61_000);
        assert_eq!(
            v["position_ts_ms"], 5_000,
            "based on the time it was received"
        );
        assert_eq!(v["speed"], 1.0);
        assert_eq!(v["volume"], 24);
        assert_eq!(v["shuffle"], true);
        assert_eq!(v["repeat"], "context");
        assert_eq!(v["connected"], true);
        assert_eq!(v["is_active"], true);
        assert_eq!(v["control"], "remote");
        assert_eq!(v["queue"], json!([]));
    }

    #[test]
    fn a_paused_or_empty_remote_player_is_handled() {
        let mut p = player();
        p["is_playing"] = json!(false);
        p["item"] = Value::Null; // no track, such as an ad
        p["repeat_state"] = json!("weird");
        let v = remote_view(&p, 1);
        assert_eq!(v["status"], "paused");
        assert_eq!(v["speed"], 0.0);
        assert!(v["track"].is_null());
        assert_eq!(v["repeat"], "off");
        // Even with an incomplete response, do not panic.
        let _ = remote_view(&json!({}), 1);
        let _ = remote_view(&Value::Null, 1);
        assert_eq!(
            remote_view(&json!({"device": {"volume_percent": 900}}), 1)["volume"],
            100
        );
    }

    #[test]
    fn soloist_wins_while_it_is_active_otherwise_the_remote_device() {
        let soloist =
            json!({"is_active": true, "device_name": "cueferry-soloist", "connected": true});
        let inactive =
            json!({"is_active": false, "device_name": "cueferry-soloist", "connected": true});
        let r = remote_view(&player(), 1);
        let m = merge(&soloist, Some(&r));
        assert_eq!(m["device_name"], "cueferry-soloist");
        assert_eq!(m["control"], "soloist");
        let m = merge(&inactive, Some(&r));
        assert_eq!(m["device_name"], "Room");
        assert_eq!(m["control"], "remote");
        // If no other device is active, the state of Soloist (inactive).
        let m = merge(&inactive, None);
        assert_eq!(m["device_name"], "cueferry-soloist");
        assert_eq!(m["control"], "soloist");
        // Even the initial (empty) state has control.
        assert_eq!(merge(&json!({}), None)["control"], "soloist");
        assert_eq!(merge(&Value::Null, None)["control"], "soloist");
    }

    #[tokio::test]
    async fn the_mux_publishes_changes_from_either_side_and_skips_duplicates() {
        let soloist = Arc::new(Hub::new(
            1,
            json!({"is_active": true, "device_name": "S"}),
            16,
        ));
        let out = Arc::new(Hub::new(1, json!({}), 16));
        let (tx, rx) = watch::channel(None);
        let (active_tx, _active_rx) = watch::channel(false);
        let task = spawn_mux(soloist.clone(), rx, out.clone(), active_tx);
        let wait = |pred: Box<dyn Fn(&Value) -> bool>| {
            let out = out.clone();
            async move {
                for _ in 0..100 {
                    let (_, _, s) = out.snapshot();
                    if pred(&s) {
                        return s;
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                panic!("the state did not arrive: {:?}", out.snapshot().2);
            }
        };
        wait(Box::new(|s| {
            s["device_name"] == "S" && s["control"] == "soloist"
        }))
        .await;
        // Soloist becomes inactive and another device has state -> the other device.
        tx.send(Some(remote_view(&player(), 1))).unwrap();
        soloist.publish(json!({"is_active": false, "device_name": "S"}));
        wait(Box::new(|s| {
            s["device_name"] == "Room" && s["control"] == "remote"
        }))
        .await;
        // The other device is gone -> Soloist.
        tx.send(None).unwrap();
        wait(Box::new(|s| {
            s["device_name"] == "S" && s["control"] == "soloist"
        }))
        .await;
        // An update with the same content is not sent.
        let (_, seq, _) = out.snapshot();
        soloist.publish(json!({"is_active": false, "device_name": "S"}));
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(out.snapshot().1, seq);
        task.abort();
    }
}

#[cfg(test)]
mod hold_tests {
    use super::*;

    fn at(secs: u64) -> Instant {
        // A fixed origin keeps the arithmetic readable.
        static ORIGIN: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
        *ORIGIN.get_or_init(Instant::now) + Duration::from_secs(secs)
    }

    #[test]
    fn a_held_value_replaces_a_stale_one() {
        let mut h = HeldOptions::default();
        h.note(Some(true), Some("context"), at(0));
        let mut v = json!({"shuffle": false, "repeat": "off"});
        h.apply(&mut v, at(1));
        assert_eq!(v["shuffle"], true, "shuffle patched");
        assert_eq!(v["repeat"], "context", "repeat patched");
    }

    #[test]
    fn a_held_value_is_dropped_once_spotify_reports_it() {
        let mut h = HeldOptions::default();
        h.note(Some(true), None, at(0));
        let mut v = json!({"shuffle": true, "repeat": "off"});
        h.apply(&mut v, at(1));
        // Someone turns shuffle off elsewhere afterwards: that must show.
        let mut later = json!({"shuffle": false, "repeat": "off"});
        h.apply(&mut later, at(2));
        assert_eq!(later["shuffle"], false, "confirmed values are not held");
    }

    #[test]
    fn a_held_value_expires() {
        let mut h = HeldOptions::default();
        h.note(None, Some("track"), at(0));
        let mut v = json!({"shuffle": false, "repeat": "off"});
        h.apply(&mut v, at(HOLD_SECS + 1));
        assert_eq!(v["repeat"], "off", "expired");
    }

    #[test]
    fn a_new_note_for_one_field_keeps_the_other() {
        let mut h = HeldOptions::default();
        h.note(Some(true), None, at(0));
        h.note(None, Some("track"), at(1));
        let mut v = json!({"shuffle": false, "repeat": "off"});
        h.apply(&mut v, at(2));
        assert_eq!(
            (v["shuffle"].clone(), v["repeat"].clone()),
            (json!(true), json!("track"))
        );
    }
}
