//! What the media-control integrations (MPRIS and the like) share, independent of the OS.

use serde_json::Value;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

/// Running an operation (an IPC method name such as `playback.play`, and its parameters). A failure is a description string.
pub type Call = Arc<
    dyn Fn(&'static str, Value) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send>>
        + Send
        + Sync,
>;

pub fn duration_ms(st: &Value) -> Option<u64> {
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
