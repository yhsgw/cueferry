//! Printing results and errors: text, `--json`, and the `--format` templates.

use super::*;

pub(crate) fn print_playlists(json: bool, out: Out<'_>, v: Value, offset: u32) {
    if json {
        let _ = writeln!(out, "{v}");
        return;
    }
    let items = v["items"].as_array().cloned().unwrap_or_default();
    if items.is_empty() {
        let _ = writeln!(out, "{}", ts!("cmd-playlists-none"));
    }
    for (i, p) in items.iter().enumerate() {
        let vis = match p["public"].as_bool() {
            Some(true) => ts!("cmd-visibility-public"),
            Some(false) => ts!("cmd-visibility-private"),
            None => ts!("cmd-visibility-unknown"),
        };
        let count = p["total_items"]
            .as_u64()
            .map_or("?".to_string(), |n| n.to_string());
        let _ = writeln!(
            out,
            "{}",
            t!(
                "cmd-playlist-row",
                number = offset as usize + i + 1,
                name = plain(p["name"].as_str().unwrap_or("?")),
                count = count,
                vis = vis,
                collaborative = if p["collaborative"].as_bool().unwrap_or(false) {
                    ts!("cmd-playlist-collaborative")
                } else {
                    ""
                },
                unreadable = // Someone else's playlist can be played but its contents cannot be fetched (a Spotify rule).
                if p["readable"].as_bool() == Some(false) {
                    ts!("cmd-playlist-unreadable")
                } else {
                    ""
                },
                id = plain(p["id"].as_str().unwrap_or("?"))
            )
        );
    }
    let _ = writeln!(
        out,
        "{}",
        t!(
            "cmd-total",
            total = v["total"].as_u64().unwrap_or(items.len() as u64)
        )
    );
}

/// A playlist's contents. The number is the original position in the whole playlist (1-based).
pub(crate) fn print_entries(json: bool, fmt: Option<&str>, out: Out<'_>, v: Value) {
    if json {
        let _ = writeln!(out, "{v}");
        return;
    }
    for e in v["items"].as_array().cloned().unwrap_or_default() {
        // The number is the original position in the whole playlist (it does not drift even when items were skipped).
        print_item_line(out, fmt, e["position"].as_u64().unwrap_or(0) + 1, &e);
    }
    if fmt.is_none() {
        let _ = writeln!(
            out,
            "{}",
            t!("cmd-total", total = v["total"].as_u64().unwrap_or(0))
        );
    }
}

pub(crate) fn print_page_items(json: bool, fmt: Option<&str>, out: Out<'_>, v: Value, offset: u32) {
    if json {
        let _ = writeln!(out, "{v}");
        return;
    }
    for (i, it) in v["items"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .enumerate()
    {
        print_item_line(out, fmt, u64::from(offset) + i as u64 + 1, it);
    }
    if fmt.is_none() {
        let _ = writeln!(
            out,
            "{}",
            t!(
                "cmd-total-offset",
                total = v["total"].as_u64().unwrap_or(0),
                offset = offset
            )
        );
    }
}

/// Expand `%x` placeholders. `lookup` returns the value of a placeholder; `%%` is a percent sign, and an unknown `%x` stays as it is.
pub(crate) fn expand(template: &str, lookup: impl Fn(char) -> Option<String>) -> String {
    let mut out = String::new();
    let mut chars = template.chars();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        match chars.next() {
            None => out.push('%'),
            Some('%') => out.push('%'),
            Some(k) => match lookup(k) {
                Some(v) => out.push_str(&plain(&v)),
                None => {
                    out.push('%');
                    out.push(k);
                }
            },
        }
    }
    out
}

/// Text from Spotify (names set by other people) for the terminal: control characters (ESC, newline, ...) become spaces,
/// so a name can neither rewrite the screen nor split a line a script reads.
pub(crate) fn plain(s: &str) -> String {
    if s.chars().any(char::is_control) {
        s.chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect()
    } else {
        s.to_string()
    }
}

/// `spotify:track:ID` as `https://open.spotify.com/track/ID` (an empty string for anything else).
pub(crate) fn web_url(uri: &str) -> String {
    let mut it = uri.split(':');
    match (it.next(), it.next(), it.next(), it.next()) {
        (
            Some("spotify"),
            Some(kind @ ("track" | "episode" | "album" | "artist" | "playlist" | "show")),
            Some(id),
            None,
        ) if !id.is_empty() && id.len() <= 40 && id.chars().all(|c| c.is_ascii_alphanumeric()) => {
            format!("https://open.spotify.com/{kind}/{id}")
        }
        _ => String::new(),
    }
}

/// `--format` for lists.
pub(crate) fn expand_item(template: &str, n: u64, it: &Value) -> String {
    let uri = it["uri"].as_str().unwrap_or("");
    expand(template, |k| {
        Some(match k {
            'i' => n.to_string(),
            'n' => it["name"].as_str().unwrap_or("").to_string(),
            'a' => it["detail"].as_str().unwrap_or("").to_string(),
            'u' => uri.to_string(),
            'U' => web_url(uri),
            _ => return None,
        })
    })
}

/// If JSON, output as is; otherwise print a sentence.
pub(crate) fn render(json: bool, out: Out<'_>, v: Value, text: &str) {
    if json {
        let _ = writeln!(out, "{v}");
    } else {
        let _ = writeln!(out, "{text}");
    }
}

/// Print one line, "number. name - detail  URI" (shared by search, the library, and playlist contents).
pub(crate) fn print_item_line(out: Out<'_>, fmt: Option<&str>, n: u64, it: &Value) {
    if let Some(f) = fmt {
        let _ = writeln!(out, "{}", expand_item(f, n, it));
        return;
    }
    let name = plain(it["name"].as_str().unwrap_or("?"));
    let uri = plain(it["uri"].as_str().unwrap_or("?"));
    match it["detail"].as_str().map(plain) {
        Some(d) => {
            let _ = writeln!(out, "{n}. {name} — {d}  {uri}");
        }
        None => {
            let _ = writeln!(out, "{n}. {name}  {uri}");
        }
    }
}

pub(crate) fn print_search(json: bool, fmt: Option<&str>, out: Out<'_>, v: Value, offset: u32) {
    if json {
        let _ = writeln!(out, "{v}");
        return;
    }
    let items = v["items"].as_array().cloned().unwrap_or_default();
    if items.is_empty() && fmt.is_none() {
        let _ = writeln!(out, "{}", ts!("cmd-no-results"));
    }
    for (i, it) in items.iter().enumerate() {
        print_item_line(out, fmt, u64::from(offset) + i as u64 + 1, it);
    }
}

pub(crate) fn print_devices(json: bool, out: Out<'_>, v: Value) {
    if json {
        let _ = writeln!(out, "{v}");
        return;
    }
    let devices = v["devices"].as_array().cloned().unwrap_or_default();
    if devices.is_empty() {
        let _ = writeln!(out, "{}", ts!("cmd-devices-none"));
    }
    for d in devices {
        let mark = if d["is_active"].as_bool().unwrap_or(false) {
            '*'
        } else {
            ' '
        };
        let vol = match d["volume_percent"].as_u64() {
            Some(p) => format!("{p}%"),
            None => ts!("cmd-device-no-volume").to_string(),
        };
        let _ = writeln!(
            out,
            "{mark} {} ({}) {vol}",
            plain(d["name"].as_str().unwrap_or("?")),
            plain(d["type"].as_str().unwrap_or("?"))
        );
    }
}

/// Show the error and return the exit code.
pub(crate) fn fail(json: bool, out: Out<'_>, err: Out<'_>, e: ClientError) -> i32 {
    if matches!(e, ClientError::Usage) {
        return 1; // The message has already been written to standard error.
    }
    let (code, message) = match e {
        ClientError::Server(b) => (b.code, b.message),
        ClientError::Unavailable(_) => (
            ErrorCode::Unavailable,
            ts!("cmd-daemon-unreachable").to_string(),
        ),
        ClientError::OutcomeUnknown => (
            ErrorCode::OutcomeUnknown,
            ts!("cmd-outcome-unknown").to_string(),
        ),
        ClientError::Io(m) | ClientError::Protocol(m) => (ErrorCode::Internal, m),
        ClientError::Usage => return 1,
    };
    if json {
        let c = serde_json::to_value(code).unwrap_or(Value::Null);
        let _ = writeln!(out, "{}", json!({"error": {"code": c, "message": message}}));
    } else {
        let _ = writeln!(err, "{}{message}", ts!("cmd-error-prefix"));
        if code == ErrorCode::Unauthenticated {
            let _ = writeln!(err, "{}", ts!("cmd-hint-login"));
        }
        // A 403 is also a device restriction or someone else's playlist: suggest logging in again only when
        // Spotify says a scope is missing ("Insufficient client scope").
        if code == ErrorCode::Forbidden && message.to_ascii_lowercase().contains("scope") {
            let _ = writeln!(err, "{}", ts!("cmd-hint-scope"));
        }
    }
    code.exit_code()
}
