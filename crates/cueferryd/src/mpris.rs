//! MPRIS (the D-Bus media player standard). Media keys and the desktop's media controls can operate `cueferryd`.
//!
//! - State comes from the `Hub` subscription (the same JSON as IPC). Only changed properties are announced with `PropertiesChanged`.
//! - Operations are passed to the same handling as IPC (`playback.*`). Validation and conversion to the backend are not duplicated.
//! - MPRIS is an extra. `cueferryd` keeps running even if it cannot connect to the bus (the caller only warns).
//!
//! D-Bus runs on async-io, not tokio (the keyring dependency uses `zbus::blocking`,
//! so zbus's `tokio` feature cannot be used). Operations are bridged into the tokio runtime with `Player::run`.
//!
//! The position (`Position`) does not announce changes, per the standard; it is interpolated and returned each time it is read.

use crate::hub::Hub;
use cueferry_i18n::tr;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use zbus::object_server::SignalEmitter;
use zbus::zvariant::{ObjectPath, OwnedValue, Value as ZValue};
use zbus::{fdo, interface};

/// The default bus name.
pub const BUS_NAME: &str = "org.mpris.MediaPlayer2.cueferry";
const OBJECT_PATH: &str = "/org/mpris/MediaPlayer2";
const NO_TRACK: &str = "/org/mpris/MediaPlayer2/TrackList/NoTrack";

/// Running an operation (an IPC method name such as `playback.play`, and its parameters). A failure is a description string.
pub type Call = Arc<
    dyn Fn(&'static str, Value) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send>>
        + Send
        + Sync,
>;

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

// ---- Converting state (pure functions) ----

pub fn playback_status(st: &Value) -> &'static str {
    match st["status"].as_str() {
        Some("playing") | Some("buffering") => "Playing",
        Some("paused") => "Paused",
        _ => "Stopped",
    }
}

pub fn loop_status(st: &Value) -> &'static str {
    match st["repeat"].as_str() {
        Some("track") => "Track",
        Some("context") => "Playlist",
        _ => "None",
    }
}

/// Convert a `LoopStatus` value into the mode of IPC's `playback.repeat`.
pub fn repeat_mode(loop_status: &str) -> Option<&'static str> {
    match loop_status {
        "None" => Some("off"),
        "Track" => Some("track"),
        "Playlist" => Some("context"),
        _ => None,
    }
}

/// Make a D-Bus object path (alphanumerics and `_` only) from a track URI.
pub fn track_id(uri: &str) -> String {
    let tail: String = uri
        .strip_prefix("spotify:")
        .unwrap_or(uri)
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    if tail.is_empty() {
        NO_TRACK.to_string()
    } else {
        format!("/org/cueferry/{tail}")
    }
}

fn current_track_id(st: &Value) -> String {
    st["track"]["uri"]
        .as_str()
        .map(track_id)
        .unwrap_or_else(|| NO_TRACK.to_string())
}

fn duration_ms(st: &Value) -> Option<u64> {
    st["track"]["duration_ms"].as_u64()
}

/// The current position (milliseconds). While playing, it is interpolated by the time elapsed since the reference time. It does not exceed the track length.
pub fn position_ms(st: &Value, now_ms: u64) -> u64 {
    let base = st["position_ms"].as_u64().unwrap_or(0);
    let ts = st["position_ts_ms"].as_u64().unwrap_or(0);
    let playing = st["status"].as_str() == Some("playing");
    let speed = st["speed"]
        .as_f64()
        .unwrap_or(if playing { 1.0 } else { 0.0 });
    let pos = if playing && now_ms >= ts {
        base.saturating_add(((now_ms - ts) as f64 * speed) as u64)
    } else {
        base
    };
    duration_ms(st).map_or(pos, |d| pos.min(d))
}

fn owned<'a>(v: impl Into<ZValue<'a>>) -> Option<OwnedValue> {
    OwnedValue::try_from(v.into()).ok()
}

/// The contents of the `Metadata` property. When there is no track, only `trackid`.
pub fn metadata(st: &Value) -> HashMap<String, OwnedValue> {
    let mut m = HashMap::new();
    let id = current_track_id(st);
    if let Some(v) = ObjectPath::try_from(id).ok().and_then(owned) {
        m.insert("mpris:trackid".to_string(), v);
    }
    let t = &st["track"];
    if t["name"].as_str().is_none() {
        return m;
    }
    let mut put = |k: &str, v: Option<OwnedValue>| {
        if let Some(v) = v {
            m.insert(k.to_string(), v);
        }
    };
    put("xesam:title", t["name"].as_str().and_then(owned));
    let artists: Vec<String> = t["artists"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    if !artists.is_empty() {
        put("xesam:artist", owned(artists));
    }
    put("xesam:album", t["album"].as_str().and_then(owned));
    put("xesam:url", t["uri"].as_str().and_then(owned));
    // The length is in microseconds (i64).
    put(
        "mpris:length",
        duration_ms(st).and_then(|d| owned((d.saturating_mul(1000)).min(i64::MAX as u64) as i64)),
    );
    m
}

/// The result of `Seek(offset)`.
#[derive(Debug, PartialEq, Eq)]
pub enum SeekPlan {
    To(u64),
    /// Goes past the end of the track. Per the standard, it moves on to the next track.
    Next,
}

pub fn seek_plan(st: &Value, now_ms: u64, offset_us: i64) -> SeekPlan {
    let pos = position_ms(st, now_ms) as i64;
    let target = pos.saturating_add(offset_us / 1000);
    match duration_ms(st) {
        Some(d) if target >= d as i64 => SeekPlan::Next,
        _ => SeekPlan::To(target.max(0) as u64),
    }
}

/// The result of `SetPosition(trackid, pos)`. For a different track or an out-of-range value, do nothing (per the standard).
pub fn set_position_plan(st: &Value, track: &str, position_us: i64) -> Option<u64> {
    if track != current_track_id(st) || position_us < 0 {
        return None;
    }
    let ms = (position_us / 1000) as u64;
    match duration_ms(st) {
        Some(d) if ms <= d => Some(ms),
        _ => None,
    }
}

/// The state's volume (0-100). 0 if it is not an integer. The getter and change detection read it the same way.
fn volume_of(st: &Value) -> u8 {
    st["volume"].as_u64().unwrap_or(0).min(100) as u8
}

/// Convert `Volume` (0.0-1.0) to 0-100.
pub fn volume_percent(v: f64) -> u8 {
    if v.is_nan() {
        return 0;
    }
    (v * 100.0).round().clamp(0.0, 100.0) as u8
}

// ---- D-Bus interfaces ----

type Shared = Arc<Mutex<Value>>;

/// Read only the needed fields inside the lock (do not clone the whole state).
fn read<T>(s: &Shared, f: impl FnOnce(&Value) -> T) -> T {
    f(&s.lock().unwrap_or_else(|e| e.into_inner()))
}

fn is_connected(st: &Value) -> bool {
    st["connected"].as_bool().unwrap_or(false)
}

fn failed(msg: String) -> fdo::Error {
    fdo::Error::Failed(msg)
}

struct Root;

#[interface(name = "org.mpris.MediaPlayer2")]
impl Root {
    fn raise(&self) {}
    fn quit(&self) {}

    #[zbus(property)]
    fn can_quit(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn can_raise(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn has_track_list(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn identity(&self) -> String {
        "cueferry".to_string()
    }
    #[zbus(property)]
    fn supported_uri_schemes(&self) -> Vec<String> {
        vec!["spotify".to_string()]
    }
    #[zbus(property)]
    fn supported_mime_types(&self) -> Vec<String> {
        Vec::new()
    }
}

/// When dropped, abort the task.
struct AbortOnDrop(tokio::task::AbortHandle);
impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

struct Player {
    state: Shared,
    call: Call,
    /// The tokio runtime that runs operations.
    rt: tokio::runtime::Handle,
}

impl Player {
    /// Operations run on the tokio runtime. The D-Bus side's runtime (async-io) is not tokio,
    /// so awaiting directly would make tokio's timers and so on panic. Waiting on a `JoinHandle` is safe on any runtime.
    async fn run(&self, method: &'static str, params: Value) -> fdo::Result<()> {
        let fut = (self.call)(method, params);
        let handle = self.rt.spawn(fut);
        // If the caller (the D-Bus request) is aborted, abort the operation too (do not run the operation of a dropped request later).
        let _abort = AbortOnDrop(handle.abort_handle());
        match handle.await {
            Ok(r) => r.map_err(failed),
            Err(e) => Err(failed(tr!(
                "操作が中断されました: {e}",
                "The operation was interrupted: {e}"
            ))),
        }
    }
}

#[interface(name = "org.mpris.MediaPlayer2.Player")]
impl Player {
    async fn next(&self) -> fdo::Result<()> {
        self.run("playback.next", json!({})).await
    }
    async fn previous(&self) -> fdo::Result<()> {
        self.run("playback.prev", json!({})).await
    }
    async fn pause(&self) -> fdo::Result<()> {
        self.run("playback.pause", json!({})).await
    }
    async fn play(&self) -> fdo::Result<()> {
        self.run("playback.play", json!({})).await
    }
    async fn play_pause(&self) -> fdo::Result<()> {
        if read(&self.state, playback_status) == "Playing" {
            self.run("playback.pause", json!({})).await
        } else {
            self.run("playback.play", json!({})).await
        }
    }
    /// The backend has no "stop", so it is treated as pause.
    async fn stop(&self) -> fdo::Result<()> {
        self.run("playback.pause", json!({})).await
    }
    async fn seek(&self, offset: i64) -> fdo::Result<()> {
        match read(&self.state, |st| seek_plan(st, now_ms(), offset)) {
            SeekPlan::To(ms) => self.run("playback.seek", json!({"position_ms": ms})).await,
            SeekPlan::Next => self.run("playback.next", json!({})).await,
        }
    }
    async fn set_position(&self, track_id: ObjectPath<'_>, position: i64) -> fdo::Result<()> {
        match read(&self.state, |st| {
            set_position_plan(st, track_id.as_str(), position)
        }) {
            Some(ms) => self.run("playback.seek", json!({"position_ms": ms})).await,
            None => Ok(()),
        }
    }
    async fn open_uri(&self, uri: String) -> fdo::Result<()> {
        self.run("playback.play", json!({"uri": uri})).await
    }

    #[zbus(signal)]
    async fn seeked(emitter: &SignalEmitter<'_>, position: i64) -> zbus::Result<()>;

    #[zbus(property)]
    fn playback_status(&self) -> String {
        read(&self.state, playback_status).to_string()
    }
    #[zbus(property)]
    fn loop_status(&self) -> String {
        read(&self.state, loop_status).to_string()
    }
    #[zbus(property)]
    async fn set_loop_status(&self, value: String) -> zbus::Result<()> {
        let mode = repeat_mode(&value)
            .ok_or_else(|| zbus::Error::from(fdo::Error::InvalidArgs("LoopStatus".into())))?;
        self.run("playback.repeat", json!({"mode": mode}))
            .await
            .map_err(zbus::Error::from)
    }
    #[zbus(property)]
    fn rate(&self) -> f64 {
        1.0
    }
    #[zbus(property)]
    fn set_rate(&self, _value: f64) {}
    #[zbus(property)]
    fn minimum_rate(&self) -> f64 {
        1.0
    }
    #[zbus(property)]
    fn maximum_rate(&self) -> f64 {
        1.0
    }
    #[zbus(property)]
    fn shuffle(&self) -> bool {
        read(&self.state, |st| st["shuffle"].as_bool().unwrap_or(false))
    }
    #[zbus(property)]
    async fn set_shuffle(&self, value: bool) -> zbus::Result<()> {
        self.run("playback.shuffle", json!({"enabled": value}))
            .await
            .map_err(zbus::Error::from)
    }
    #[zbus(property)]
    fn metadata(&self) -> HashMap<String, OwnedValue> {
        read(&self.state, metadata)
    }
    #[zbus(property)]
    fn volume(&self) -> f64 {
        read(&self.state, volume_of) as f64 / 100.0
    }
    #[zbus(property)]
    async fn set_volume(&self, value: f64) -> zbus::Result<()> {
        self.run("playback.volume", json!({"volume": volume_percent(value)}))
            .await
            .map_err(zbus::Error::from)
    }
    /// Microseconds. Per the standard, changes are not announced; it is interpolated and returned each time it is read.
    #[zbus(property(emits_changed_signal = "false"))]
    fn position(&self) -> i64 {
        let ms = read(&self.state, |st| position_ms(st, now_ms()));
        ms.saturating_mul(1000).min(i64::MAX as u64) as i64
    }
    #[zbus(property)]
    fn can_go_next(&self) -> bool {
        read(&self.state, is_connected)
    }
    #[zbus(property)]
    fn can_go_previous(&self) -> bool {
        read(&self.state, is_connected)
    }
    #[zbus(property)]
    fn can_play(&self) -> bool {
        read(&self.state, is_connected)
    }
    #[zbus(property)]
    fn can_pause(&self) -> bool {
        read(&self.state, is_connected)
    }
    #[zbus(property)]
    fn can_seek(&self) -> bool {
        read(&self.state, |st| {
            is_connected(st) && st["track"]["name"].is_string()
        })
    }
    #[zbus(property)]
    fn can_control(&self) -> bool {
        true
    }
}

/// A summary of the properties, used to announce changes.
#[derive(Clone, PartialEq)]
struct Props {
    status: &'static str,
    loop_status: &'static str,
    shuffle: bool,
    volume: u8,
    track: Value,
    connected: bool,
}

impl Props {
    fn of(st: &Value) -> Self {
        Self {
            status: playback_status(st),
            loop_status: loop_status(st),
            shuffle: st["shuffle"].as_bool().unwrap_or(false),
            volume: volume_of(st),
            track: st["track"].clone(),
            connected: is_connected(st),
        }
    }
}

/// Providing MPRIS. When dropped, it releases the bus name and stops the update task.
pub struct Mpris {
    _conn: zbus::Connection,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Mpris {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Connect to the session bus and start providing under `bus_name`.
pub async fn start(hub: Arc<Hub>, call: Call, bus_name: &str) -> zbus::Result<Mpris> {
    let sub = hub.subscribe();
    let state: Shared = Arc::new(Mutex::new(sub.state.clone()));
    let conn = zbus::connection::Builder::session()?
        .name(bus_name.to_string())?
        .serve_at(OBJECT_PATH, Root)?
        .serve_at(
            OBJECT_PATH,
            Player {
                state: state.clone(),
                call,
                rt: tokio::runtime::Handle::current(),
            },
        )?
        .build()
        .await?;
    // Take the reference used for announcements at the start (if it cannot be taken, return a start failure instead of providing without announcements).
    let iface_ref = conn
        .object_server()
        .interface::<_, Player>(OBJECT_PATH)
        .await?;
    let task = tokio::spawn(update_loop(iface_ref, hub, state, sub));
    Ok(Mpris { _conn: conn, task })
}

/// Apply the subscribed state and announce only the properties that changed. If the subscription drops, take it again.
async fn update_loop(
    iface_ref: zbus::object_server::InterfaceRef<Player>,
    hub: Arc<Hub>,
    state: Shared,
    mut sub: crate::hub::Subscription,
) {
    loop {
        let new = match sub.rx.recv().await {
            Some(ev) => ev.data,
            None => {
                // The delivering side cut off an overflowed subscriber. Take it again (with a gap, to avoid spinning).
                tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                sub = hub.subscribe();
                sub.state.clone()
            }
        };
        let old = std::mem::replace(
            &mut *state.lock().unwrap_or_else(|e| e.into_inner()),
            new.clone(),
        );
        let (before, after) = (Props::of(&old), Props::of(&new));
        let ctx = iface_ref.signal_emitter();
        let iface = iface_ref.get().await;
        if before.status != after.status {
            let _ = iface.playback_status_changed(ctx).await;
        }
        if before.loop_status != after.loop_status {
            let _ = iface.loop_status_changed(ctx).await;
        }
        if before.shuffle != after.shuffle {
            let _ = iface.shuffle_changed(ctx).await;
        }
        if before.volume != after.volume {
            let _ = iface.volume_changed(ctx).await;
        }
        if before.track != after.track {
            let _ = iface.metadata_changed(ctx).await;
            let _ = iface.can_seek_changed(ctx).await;
        }
        if before.connected != after.connected {
            let _ = iface.can_go_next_changed(ctx).await;
            let _ = iface.can_go_previous_changed(ctx).await;
            let _ = iface.can_play_changed(ctx).await;
            let _ = iface.can_pause_changed(ctx).await;
            let _ = iface.can_seek_changed(ctx).await;
        }
        // If the position deviates greatly from the prediction (a seek happened), emit `Seeked`.
        let now = now_ms();
        // When the state (playing, buffering, and so on) changes, only the reference of the position changes, so it is not treated as a seek.
        if before.track == after.track && old["status"] == new["status"] {
            let expected = position_ms(&old, now) as i64;
            let actual = position_ms(&new, now) as i64;
            if (expected - actual).abs() > SEEK_THRESHOLD_MS {
                let _ = Player::seeked(ctx, actual.saturating_mul(1000)).await;
            }
        }
    }
}

/// Beyond this deviation, the position is treated as a seek (milliseconds).
const SEEK_THRESHOLD_MS: i64 = 2_000;

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> Value {
        json!({
            "connected": true, "status": "playing",
            "track": {"uri": "spotify:track:2U", "name": "rise", "artists": ["Origa", "B"],
                      "album": "OST", "duration_ms": 200_000},
            "position_ms": 50_000, "position_ts_ms": 1_000, "speed": 1.0,
            "volume": 40, "shuffle": true, "repeat": "context"
        })
    }

    fn s(m: &HashMap<String, OwnedValue>, k: &str) -> String {
        String::try_from(m[k].try_clone().unwrap()).unwrap()
    }

    #[test]
    fn status_and_loop_map_to_the_mpris_vocabulary() {
        assert_eq!(playback_status(&state()), "Playing");
        assert_eq!(playback_status(&json!({"status": "buffering"})), "Playing");
        assert_eq!(playback_status(&json!({"status": "paused"})), "Paused");
        assert_eq!(playback_status(&json!({})), "Stopped");
        assert_eq!(loop_status(&state()), "Playlist");
        assert_eq!(loop_status(&json!({"repeat": "track"})), "Track");
        assert_eq!(loop_status(&json!({"repeat": "off"})), "None");
        assert_eq!(loop_status(&json!({})), "None");
        assert_eq!(repeat_mode("Playlist"), Some("context"));
        assert_eq!(repeat_mode("Track"), Some("track"));
        assert_eq!(repeat_mode("None"), Some("off"));
        assert_eq!(repeat_mode("bogus"), None);
    }

    #[test]
    fn track_ids_are_valid_object_paths() {
        assert_eq!(track_id("spotify:track:2U"), "/org/cueferry/track_2U");
        // Neutralize unexpected characters (do not let characters unusable in a path through).
        let p = track_id("spotify:track:a/../b c");
        assert!(ObjectPath::try_from(p.as_str()).is_ok(), "{p}");
        assert_eq!(track_id("spotify:"), NO_TRACK);
        assert!(ObjectPath::try_from(NO_TRACK).is_ok());
    }

    #[test]
    fn metadata_has_the_standard_keys_and_microsecond_length() {
        let m = metadata(&state());
        assert_eq!(s(&m, "xesam:title"), "rise");
        assert_eq!(s(&m, "xesam:album"), "OST");
        assert_eq!(s(&m, "xesam:url"), "spotify:track:2U");
        let artists = Vec::<String>::try_from(m["xesam:artist"].try_clone().unwrap()).unwrap();
        assert_eq!(artists, ["Origa", "B"]);
        assert_eq!(
            i64::try_from(m["mpris:length"].try_clone().unwrap()).unwrap(),
            200_000_000
        );
        let id = ObjectPath::try_from(m["mpris:trackid"].try_clone().unwrap()).unwrap();
        assert_eq!(id.as_str(), "/org/cueferry/track_2U");
    }

    #[test]
    fn metadata_without_a_track_has_only_the_no_track_id() {
        let m = metadata(&json!({}));
        assert_eq!(m.len(), 1);
        let id = ObjectPath::try_from(m["mpris:trackid"].try_clone().unwrap()).unwrap();
        assert_eq!(id.as_str(), NO_TRACK);
        // Do not fail even with missing fields.
        let m = metadata(&json!({"track": {"uri": "spotify:track:x", "name": "n"}}));
        assert!(m.contains_key("xesam:title"));
        assert!(!m.contains_key("xesam:artist"));
        assert!(!m.contains_key("mpris:length"));
    }

    #[test]
    fn position_is_interpolated_while_playing_and_capped_at_the_duration() {
        assert_eq!(position_ms(&state(), 1_000), 50_000);
        assert_eq!(position_ms(&state(), 4_000), 53_000);
        assert_eq!(position_ms(&state(), 99_999_999), 200_000);
        assert_eq!(position_ms(&state(), 500), 50_000);
        let mut paused = state();
        paused["status"] = json!("paused");
        assert_eq!(position_ms(&paused, 9_000), 50_000);
        assert_eq!(position_ms(&json!({}), 9_000), 0);
    }

    #[test]
    fn relative_seek_is_clamped_and_past_the_end_goes_to_the_next_track() {
        // The position is 55 seconds
        assert_eq!(seek_plan(&state(), 6_000, 10_000_000), SeekPlan::To(65_000));
        assert_eq!(
            seek_plan(&state(), 6_000, -10_000_000),
            SeekPlan::To(45_000)
        );
        assert_eq!(seek_plan(&state(), 6_000, -999_000_000), SeekPlan::To(0));
        assert_eq!(seek_plan(&state(), 6_000, 999_000_000), SeekPlan::Next);
        // Even a huge value does not overflow.
        assert_eq!(seek_plan(&state(), 6_000, i64::MAX), SeekPlan::Next);
        assert_eq!(seek_plan(&state(), 6_000, i64::MIN), SeekPlan::To(0));
    }

    #[test]
    fn set_position_requires_the_current_track_and_a_valid_range() {
        let cur = "/org/cueferry/track_2U";
        assert_eq!(set_position_plan(&state(), cur, 30_000_000), Some(30_000));
        assert_eq!(set_position_plan(&state(), cur, 200_000_000), Some(200_000));
        assert_eq!(set_position_plan(&state(), cur, 200_001_000), None);
        assert_eq!(set_position_plan(&state(), cur, -1), None);
        assert_eq!(
            set_position_plan(&state(), "/org/cueferry/track_other", 1_000_000),
            None
        );
        assert_eq!(set_position_plan(&json!({}), NO_TRACK, 1_000_000), None);
    }

    #[test]
    fn the_state_volume_is_read_the_same_way_everywhere() {
        assert_eq!(volume_of(&json!({"volume": 40})), 40);
        assert_eq!(volume_of(&json!({"volume": 250})), 100);
        assert_eq!(volume_of(&json!({})), 0);
        assert_eq!(volume_of(&json!({"volume": "x"})), 0);
    }

    #[test]
    fn volume_is_rounded_and_clamped() {
        assert_eq!(volume_percent(0.4), 40);
        assert_eq!(volume_percent(0.456), 46);
        assert_eq!(volume_percent(-1.0), 0);
        assert_eq!(volume_percent(7.0), 100);
        assert_eq!(volume_percent(f64::NAN), 0);
        assert_eq!(volume_percent(f64::INFINITY), 100);
    }
}
