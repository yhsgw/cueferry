//! A display copy of `cueferryd`'s playback state (the JSON that arrives by subscription). Used by the TUI and
//! by the CLI's `now` / `watch`, so it belongs to neither.

use serde_json::Value;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Track {
    /// The track URI. Empty when unknown.
    pub uri: String,
    pub name: String,
    pub artists: Vec<String>,
    pub album: Option<String>,
    pub duration_ms: u64,
    /// The album cover on Spotify's CDN (the playing track only; the daemon leaves it out of the queue).
    pub cover_url: Option<String>,
}

impl Track {
    /// The name to show. A queue entry can come without one.
    pub fn title(&self) -> String {
        if self.name.is_empty() {
            cueferry_i18n::ts!("cmd-queue-unknown-title").to_string()
        } else {
            self.name.clone()
        }
    }
}

/// When the sleep timer pauses playback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sleep {
    /// At this time (Unix milliseconds).
    At(u64),
    TrackEnd,
}

impl Sleep {
    /// From the daemon's `sleep` (`null` or missing: it is off).
    pub fn from_json(v: &Value) -> Option<Self> {
        if v["track"] == true {
            return Some(Self::TrackEnd);
        }
        v["until_ms"].as_u64().map(Self::At)
    }
}

/// The minutes left until `until_ms`, rounded up (at least 1: the timer is on).
pub fn minutes_left(until_ms: u64, now_ms: u64) -> u64 {
    until_ms.saturating_sub(now_ms).div_ceil(60_000).max(1)
}

/// A copy for display of `cueferryd`'s state (the JSON that arrives by subscription).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct View {
    /// Whether the playback backend (Soloist) is connected.
    pub backend_connected: bool,
    pub is_active: bool,
    pub device_name: String,
    pub status: String,
    pub track: Option<Track>,
    pub position_ms: u64,
    pub position_ts_ms: u64,
    pub speed: f64,
    pub volume: u8,
    pub shuffle: bool,
    pub repeat: String,
    pub queue: Vec<Track>,
    /// The sleep timer, if it is on.
    pub sleep: Option<Sleep>,
    /// The target of operations: `soloist` (this PC) or `remote` (another device).
    pub control: String,
}

fn track_of(v: &Value) -> Option<Track> {
    Some(Track {
        uri: v["uri"].as_str().unwrap_or("").to_string(),
        name: v["name"].as_str()?.to_string(),
        artists: v["artists"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default(),
        album: v["album"].as_str().map(str::to_string),
        duration_ms: v["duration_ms"].as_u64().unwrap_or(0),
        cover_url: v["cover_url"]
            .as_str()
            .filter(|u| cueferry_proto::uri::valid_cover_url(u))
            .map(str::to_string),
    })
}

impl View {
    pub fn from_state(v: &Value) -> Self {
        Self {
            backend_connected: v["connected"].as_bool().unwrap_or(false),
            is_active: v["is_active"].as_bool().unwrap_or(false),
            device_name: v["device_name"].as_str().unwrap_or("").to_string(),
            status: v["status"].as_str().unwrap_or("").to_string(),
            track: track_of(&v["track"]),
            position_ms: v["position_ms"].as_u64().unwrap_or(0),
            position_ts_ms: v["position_ts_ms"].as_u64().unwrap_or(0),
            // Without `speed`, assume normal speed while playing (so interpolation does not stop).
            speed: v["speed"]
                .as_f64()
                .unwrap_or(if v["status"].as_str() == Some("playing") {
                    1.0
                } else {
                    0.0
                }),
            volume: v["volume"].as_u64().unwrap_or(0).min(100) as u8,
            shuffle: v["shuffle"].as_bool().unwrap_or(false),
            repeat: v["repeat"].as_str().unwrap_or("off").to_string(),
            queue: v["queue"]
                .as_array()
                .map(|a| a.iter().filter_map(track_of).collect())
                .unwrap_or_default(),
            sleep: Sleep::from_json(&v["sleep"]),
            control: v["control"].as_str().unwrap_or("soloist").to_string(),
        }
    }

    /// The current playback position (milliseconds). While playing, it is interpolated by the time elapsed since the reference time.
    pub fn position_at(&self, now_ms: u64) -> u64 {
        let dur = self.track.as_ref().map_or(u64::MAX, |t| t.duration_ms);
        let pos = if self.status == "playing" && now_ms >= self.position_ts_ms {
            let elapsed = (now_ms - self.position_ts_ms) as f64 * self.speed;
            self.position_ms.saturating_add(elapsed as u64)
        } else {
            self.position_ms
        };
        pos.min(dur)
    }
}
