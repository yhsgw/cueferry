//! Reading and checking the parameters of a request.

use super::*;

pub(super) fn bad(msg: &str) -> HandlerError {
    (ErrorCode::BadRequest, msg.to_string())
}

pub(super) fn str_param<'a>(p: &'a Value, key: &str) -> Result<&'a str, HandlerError> {
    p[key]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or((ErrorCode::BadRequest, t!("daemon-arg-required", key = key)))
}

/// A playlist specifier. Accepts an ID or `spotify:playlist:<id>` (the contents are validated in the API layer).
pub(super) fn playlist_id(p: &Value) -> Result<String, HandlerError> {
    let raw = p["id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| bad(ts!("daemon-arg-id-required")))?;
    Ok(raw
        .strip_prefix("spotify:playlist:")
        .unwrap_or(raw)
        .to_string())
}

/// An ID, or a URI of the given kind (`spotify:<kind>:<id>`), as an ID.
pub(super) fn id_param(p: &Value, kind: &str) -> Result<String, HandlerError> {
    let raw = p["id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| bad(ts!("daemon-arg-id-required")))?;
    Ok(raw
        .strip_prefix(&format!("spotify:{kind}:"))
        .unwrap_or(raw)
        .to_string())
}

pub(super) fn uris_param(p: &Value) -> Result<Vec<String>, HandlerError> {
    let a = p["uris"]
        .as_array()
        .ok_or_else(|| bad(ts!("daemon-arg-uris-required")))?;
    a.iter()
        .map(|v| {
            v.as_str()
                .map(str::to_string)
                .ok_or_else(|| bad(ts!("daemon-arg-uris-strings")))
        })
        .collect()
}

/// An optional integer parameter. `default` if absent. If present but not an integer (a string, negative, a fraction, null), reject it.
pub(super) fn u32_param(p: &Value, key: &str, default: u32) -> Result<u32, HandlerError> {
    opt_u32(p, key).map(|v| v.unwrap_or(default))
}

pub(super) fn opt_u32(p: &Value, key: &str) -> Result<Option<u32>, HandlerError> {
    match p.get(key) {
        None => Ok(None),
        Some(v) => v
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .map(Some)
            .ok_or_else(|| bad(&t!("daemon-arg-min-integer", key = key))),
    }
}

/// An optional string parameter. If present but not a string, reject it.
pub(super) fn opt_str<'a>(p: &'a Value, key: &str) -> Result<Option<&'a str>, HandlerError> {
    match p.get(key) {
        None => Ok(None),
        Some(v) => v
            .as_str()
            .map(Some)
            .ok_or_else(|| bad(&t!("daemon-arg-string", key = key))),
    }
}

pub(super) fn parse_kind(p: &Value) -> Result<SearchKind, HandlerError> {
    // Absent means `track`; a value that is present but not a string is a mistake, as for any other parameter.
    match opt_str(p, "kind")?.unwrap_or("track") {
        "track" => Ok(SearchKind::Track),
        "album" => Ok(SearchKind::Album),
        "artist" => Ok(SearchKind::Artist),
        "playlist" => Ok(SearchKind::Playlist),
        _ => Err((ErrorCode::BadRequest, ts!("daemon-arg-kind").into())),
    }
}
