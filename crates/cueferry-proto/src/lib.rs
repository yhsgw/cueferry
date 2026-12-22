//! IPC types and frame handling between `cueferry` and `cueferryd`. It has no dependency on tokens or authentication.
//!
//! Format: one JSON message per line (newline-delimited). Three kinds: request, response, event.

use cueferry_i18n::{t, ts};
use serde::{Deserialize, Serialize};
use serde_json::Value;
pub mod client;
pub mod config;
pub mod paths;
pub mod uri;

use tokio::io::{AsyncBufRead, AsyncBufReadExt};

pub const PROTOCOL_VERSION: u32 = 1;

/// The longest sleep timer (minutes).
pub const SLEEP_MAX_MINUTES: u32 = 24 * 60;

/// The most queue rows `playback.skip_to` accepts (the row index is 0 to this minus 1). Each row is one skip,
/// and on another device each skip is a Web API call, so the number is bounded.
pub const SKIP_TO_MAX_ROWS: usize = 20;
/// The most tracks `playback.play_tracks` accepts. On Soloist each track after the first is one command; on another
/// device the whole list is one Web API call.
pub const PLAY_TRACKS_MAX: usize = 50;
/// The maximum bytes in one frame (excluding the newline).
pub const MAX_FRAME: usize = 64 * 1024;

/// The classification of errors. It also maps to `cueferry`'s exit codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    BadRequest,
    UnsupportedVersion,
    UnknownMethod,
    FrameTooLarge,
    DeadlineExceeded,
    /// Not logged in, or a new login is needed.
    Unauthenticated,
    /// Cannot reach the playback backend or Spotify.
    Unavailable,
    /// The response to a mutating call was lost. Unknown whether it ran (not resent automatically).
    OutcomeUnknown,
    Internal,
    /// 403. Not necessarily missing Premium. An explanation is attached.
    Forbidden,
    NoActiveDevice,
    /// 429 (a normal rate limit, or the quota was exceeded).
    RateLimited,
    NotFound,
    /// The target's contents cannot be fetched because of a Spotify rule (for example someone else's playlist). Not a missing scope.
    ContentUnavailable,
}

impl ErrorCode {
    /// `cueferry`'s exit code. 0 is success; 1 is reserved for usage errors.
    pub fn exit_code(self) -> i32 {
        match self {
            Self::BadRequest => 64,
            Self::UnsupportedVersion => 65,
            Self::UnknownMethod => 66,
            Self::FrameTooLarge => 67,
            Self::DeadlineExceeded => 68,
            Self::Unauthenticated => 69,
            Self::Unavailable => 70,
            Self::OutcomeUnknown => 71,
            Self::Internal => 72,
            Self::Forbidden => 73,
            Self::NoActiveDevice => 74,
            Self::RateLimited => 75,
            Self::NotFound => 76,
            Self::ContentUnavailable => 77,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub v: u32,
    pub id: u64,
    pub method: String,
    #[serde(default)]
    pub params: Value,
    /// The deadline for the response (milliseconds). If omitted, `cueferryd`'s default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deadline_ms: Option<u64>,
    /// The language of the response text (`ja`, `en`). If omitted or unknown, `cueferryd`'s default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lang: Option<String>,
}

impl Request {
    pub fn new(id: u64, method: &str, params: Value) -> Self {
        Self {
            v: PROTOCOL_VERSION,
            id,
            method: method.into(),
            params,
            deadline_ms: None,
            lang: Some(cueferry_i18n::lang().code().to_string()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ErrorBody {
    pub code: ErrorCode,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Response {
    pub v: u32,
    pub id: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorBody>,
}

impl Response {
    pub fn ok(id: u64, result: Value) -> Self {
        Self {
            v: PROTOCOL_VERSION,
            id,
            result: Some(result),
            error: None,
        }
    }
    pub fn error(id: u64, code: ErrorCode, message: &str) -> Self {
        Self {
            v: PROTOCOL_VERSION,
            id,
            result: None,
            error: Some(ErrorBody {
                code,
                message: message.into(),
            }),
        }
    }
}

/// An update sent to a subscriber. `generation` is `cueferryd`'s start generation; `seq` is the sequence number within that generation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub v: u32,
    pub event: String,
    pub generation: u64,
    pub seq: u64,
    pub data: Value,
}

impl Event {
    pub fn new(event: &str, generation: u64, seq: u64, data: Value) -> Self {
        Self {
            v: PROTOCOL_VERSION,
            event: event.into(),
            generation,
            seq,
            data,
        }
    }
}

/// The result of `check`.
#[derive(Debug, PartialEq, Eq)]
pub enum SeqCheck {
    /// The next event, as expected.
    Next,
    /// An event already seen (or an old one). Safe to ignore.
    Stale,
    /// A gap, a generation change, or before the snapshot. Fetch a fresh snapshot.
    Resync,
}

/// On the subscriber side, verify that events are continuous.
#[derive(Debug, Default)]
pub struct SeqTracker {
    last: Option<(u64, u64)>,
}

impl SeqTracker {
    pub fn new() -> Self {
        Self::default()
    }
    /// Call this when a snapshot is received.
    pub fn reset(&mut self, generation: u64, seq: u64) {
        self.last = Some((generation, seq));
    }
    /// Judge by the whole event. `resync_required` asks for a re-fetch regardless of the sequence number.
    pub fn check_event(&mut self, ev: &Event) -> SeqCheck {
        if ev.event == "resync_required" {
            return SeqCheck::Resync;
        }
        self.check(ev.generation, ev.seq)
    }

    pub fn check(&mut self, generation: u64, seq: u64) -> SeqCheck {
        match self.last {
            Some((g, last)) if g == generation => {
                if seq == last + 1 {
                    self.last = Some((g, seq));
                    SeqCheck::Next
                } else if seq <= last {
                    SeqCheck::Stale
                } else {
                    SeqCheck::Resync
                }
            }
            _ => SeqCheck::Resync,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum FrameError {
    TooLarge,
    /// The connection closed without ending in a newline.
    Truncated,
    Io(String),
}

impl std::fmt::Display for FrameError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooLarge => write!(f, "{}", ts!("ipc-frame-too-large")),
            Self::Truncated => write!(f, "{}", ts!("ipc-frame-truncated")),
            Self::Io(m) => write!(f, "{}", t!("err-io", message = m)),
        }
    }
}

impl std::error::Error for FrameError {}

/// Turn one message into a single line with a newline. An error if it exceeds the limit.
pub fn encode_line<T: Serialize>(msg: &T) -> Result<Vec<u8>, FrameError> {
    let mut buf = serde_json::to_vec(msg).map_err(|e| FrameError::Io(e.to_string()))?;
    if buf.len() > MAX_FRAME {
        return Err(FrameError::TooLarge);
    }
    buf.push(b'\n');
    Ok(buf)
}

/// A failure to decode a request. It keeps the request ID as far as it can (so a response can be returned).
#[derive(Debug, PartialEq, Eq)]
pub struct DecodeError {
    pub id: Option<u64>,
    pub code: ErrorCode,
}

/// Interpret one line (without the newline) as a request.
pub fn decode_request(line: &[u8]) -> Result<Request, DecodeError> {
    let value: Value = serde_json::from_slice(line).map_err(|_| DecodeError {
        id: None,
        code: ErrorCode::BadRequest,
    })?;
    let id = value.get("id").and_then(Value::as_u64);
    if value.get("v").and_then(Value::as_u64) != Some(u64::from(PROTOCOL_VERSION)) {
        let code = if value.get("v").is_some() {
            ErrorCode::UnsupportedVersion
        } else {
            ErrorCode::BadRequest
        };
        return Err(DecodeError { id, code });
    }
    serde_json::from_value(value).map_err(|_| DecodeError {
        id,
        code: ErrorCode::BadRequest,
    })
}

/// Read one frame up to the newline. `None` if the connection closed.
/// If it exceeds the limit, return `TooLarge` without buffering the whole line (the caller closes the connection).
pub async fn read_frame<R: AsyncBufRead + Unpin>(r: &mut R) -> Result<Option<Vec<u8>>, FrameError> {
    let mut out: Vec<u8> = Vec::new();
    loop {
        let chunk = r
            .fill_buf()
            .await
            .map_err(|e| FrameError::Io(e.to_string()))?;
        if chunk.is_empty() {
            return if out.is_empty() {
                Ok(None)
            } else {
                Err(FrameError::Truncated)
            };
        }
        match chunk.iter().position(|&b| b == b'\n') {
            Some(i) => {
                if out.len() + i > MAX_FRAME {
                    return Err(FrameError::TooLarge);
                }
                out.extend_from_slice(&chunk[..i]);
                r.consume(i + 1);
                return Ok(Some(out));
            }
            None => {
                let n = chunk.len();
                if out.len() + n > MAX_FRAME {
                    return Err(FrameError::TooLarge);
                }
                out.extend_from_slice(chunk);
                r.consume(n);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn request_carries_the_language_and_old_requests_still_decode() {
        let req = Request::new(1, "ping", json!({}));
        assert_eq!(req.lang.as_deref(), Some(cueferry_i18n::lang().code()));
        let line = encode_line(&req).unwrap();
        let back = decode_request(&line[..line.len() - 1]).unwrap();
        assert_eq!(back.lang, req.lang);
        // An old request without `lang` can still be read.
        let old = decode_request(br#"{"v":1,"id":5,"method":"ping"}"#).unwrap();
        assert_eq!(old.lang, None);
    }

    #[test]
    fn request_roundtrip_through_a_line() {
        let req = Request::new(7, "ping", json!({}));
        let line = encode_line(&req).unwrap();
        assert!(line.ends_with(b"\n"));
        assert_eq!(line.iter().filter(|&&b| b == b'\n').count(), 1);
        let back = decode_request(&line[..line.len() - 1]).unwrap();
        assert_eq!(back.id, 7);
        assert_eq!(back.method, "ping");
        assert_eq!(back.v, PROTOCOL_VERSION);
    }

    #[test]
    fn unsupported_version_is_reported_with_the_request_id() {
        let e = decode_request(br#"{"v":99,"id":5,"method":"ping"}"#).unwrap_err();
        assert_eq!(e.code, ErrorCode::UnsupportedVersion);
        assert_eq!(e.id, Some(5));
    }

    #[test]
    fn malformed_json_is_bad_request_without_id() {
        let e = decode_request(b"{not json").unwrap_err();
        assert_eq!(e.code, ErrorCode::BadRequest);
        assert_eq!(e.id, None);
    }

    #[test]
    fn missing_method_is_bad_request_with_id_when_known() {
        let e = decode_request(br#"{"v":1,"id":3}"#).unwrap_err();
        assert_eq!(e.code, ErrorCode::BadRequest);
    }

    #[test]
    fn encode_rejects_oversized_frames() {
        let big = Request::new(1, "x", json!({"d": "a".repeat(MAX_FRAME)}));
        assert_eq!(encode_line(&big).unwrap_err(), FrameError::TooLarge);
    }

    #[test]
    fn error_response_carries_code_and_no_result() {
        let r = Response::error(4, ErrorCode::UnknownMethod, "no such method");
        let v: serde_json::Value = serde_json::from_slice(&encode_line(&r).unwrap()).unwrap();
        assert_eq!(v["id"], 4);
        assert_eq!(v["error"]["code"], "unknown_method");
        assert!(v.get("result").is_none());
    }

    #[test]
    fn ok_response_has_result_and_no_error() {
        let r = Response::ok(4, json!({"pong": true}));
        let v: serde_json::Value = serde_json::from_slice(&encode_line(&r).unwrap()).unwrap();
        assert_eq!(v["result"]["pong"], true);
        assert!(v.get("error").is_none());
    }

    #[test]
    fn event_has_generation_and_sequence() {
        let e = Event::new("state", 2, 10, json!({"x": 1}));
        let v: serde_json::Value = serde_json::from_slice(&encode_line(&e).unwrap()).unwrap();
        assert_eq!(v["event"], "state");
        assert_eq!(v["generation"], 2);
        assert_eq!(v["seq"], 10);
    }

    #[test]
    fn exit_codes_are_distinct_per_class() {
        use std::collections::HashSet;
        let codes = [
            ErrorCode::BadRequest,
            ErrorCode::UnsupportedVersion,
            ErrorCode::UnknownMethod,
            ErrorCode::FrameTooLarge,
            ErrorCode::DeadlineExceeded,
            ErrorCode::Unauthenticated,
            ErrorCode::Unavailable,
            ErrorCode::OutcomeUnknown,
            ErrorCode::Internal,
            ErrorCode::Forbidden,
            ErrorCode::NoActiveDevice,
            ErrorCode::RateLimited,
            ErrorCode::NotFound,
            ErrorCode::ContentUnavailable,
        ];
        let set: HashSet<i32> = codes.iter().map(|c| c.exit_code()).collect();
        assert_eq!(set.len(), codes.len());
        assert!(codes.iter().all(|c| c.exit_code() > 1));
    }

    #[test]
    fn seq_tracker_accepts_contiguous_events_only() {
        let mut t = SeqTracker::new();
        assert_eq!(t.check(1, 1), SeqCheck::Resync, "before the snapshot");
        t.reset(1, 10);
        assert_eq!(t.check(1, 11), SeqCheck::Next);
        assert_eq!(t.check(1, 12), SeqCheck::Next);
        assert_eq!(t.check(1, 12), SeqCheck::Stale, "duplicate");
        assert_eq!(t.check(1, 5), SeqCheck::Stale, "old");
        assert_eq!(t.check(1, 14), SeqCheck::Resync, "gap");
    }

    #[test]
    fn resync_required_event_always_demands_a_resync() {
        let mut t = SeqTracker::new();
        t.reset(1, 10);
        let ev = Event::new("resync_required", 1, 0, json!({}));
        assert_eq!(t.check_event(&ev), SeqCheck::Resync);
        // A normal event is judged by sequence number as before.
        let ev = Event::new("state", 1, 11, json!({}));
        assert_eq!(t.check_event(&ev), SeqCheck::Next);
    }

    #[test]
    fn seq_tracker_demands_resync_on_a_new_generation() {
        let mut t = SeqTracker::new();
        t.reset(1, 10);
        assert_eq!(t.check(2, 11), SeqCheck::Resync);
    }

    #[tokio::test]
    async fn read_frame_splits_lines_and_signals_eof() {
        let mut r = tokio::io::BufReader::new(&b"one\ntwo\n"[..]);
        assert_eq!(read_frame(&mut r).await.unwrap(), Some(b"one".to_vec()));
        assert_eq!(read_frame(&mut r).await.unwrap(), Some(b"two".to_vec()));
        assert_eq!(read_frame(&mut r).await.unwrap(), None);
    }

    #[tokio::test]
    async fn read_frame_rejects_a_line_over_the_limit_without_buffering_it_all() {
        let mut data = vec![b'a'; MAX_FRAME + 10];
        data.push(b'\n');
        let mut r = tokio::io::BufReader::new(&data[..]);
        assert_eq!(read_frame(&mut r).await.unwrap_err(), FrameError::TooLarge);
    }

    #[tokio::test]
    async fn read_frame_treats_a_truncated_final_line_as_an_error() {
        let mut r = tokio::io::BufReader::new(&b"partial"[..]);
        assert_eq!(read_frame(&mut r).await.unwrap_err(), FrameError::Truncated);
    }
}
