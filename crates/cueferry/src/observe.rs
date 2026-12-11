//! `now`, `watch` and `queue show`: the state text and the subscription loop.

use super::*;

pub(crate) enum Observe {
    Now,
    Queue,
    /// Stop after this many lines (never, if `None`).
    Watch(Option<u32>),
}

pub(crate) fn unix_now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

pub(crate) fn mmss(ms: u64) -> String {
    let s = ms / 1000;
    format!("{}:{:02}", s / 60, s % 60)
}

/// The state with the current position added (`elapsed_ms`), for `now` and `watch`.
pub(crate) fn state_with_elapsed(state: &Value, now_ms: u64) -> Value {
    let view = view::View::from_state(state);
    let mut v = if state.is_object() {
        state.clone()
    } else {
        json!({})
    };
    v["elapsed_ms"] = json!(view.position_at(now_ms));
    v
}

pub(crate) fn artists_text(t: &view::Track) -> String {
    t.artists.join(", ")
}

/// One line for `watch` (and the first line of `now`): "▶ title — artists (album)".
pub(crate) fn track_line(view: &view::View) -> String {
    let icon = match view.status.as_str() {
        "playing" => "▶",
        "paused" => "⏸",
        _ => "■",
    };
    match &view.track {
        None => format!("{icon} {}", ts!("cmd-nothing-playing")),
        Some(t) => {
            let mut s = format!("{icon} {}", plain(&t.name));
            if !t.artists.is_empty() {
                s.push_str(&format!(" — {}", plain(&artists_text(t))));
            }
            if let Some(a) = &t.album {
                s.push_str(&format!(" ({})", plain(a)));
            }
            s
        }
    }
}

/// The second line: position, device, volume, shuffle, repeat.
pub(crate) fn detail_line(view: &view::View, elapsed_ms: u64) -> String {
    let dur = view.track.as_ref().map_or(0, |t| t.duration_ms);
    let on = ts!("cmd-on");
    let off = ts!("cmd-off");
    let device = if view.device_name.is_empty() {
        "-".to_string()
    } else {
        plain(&view.device_name)
    };
    format!(
        "{} / {}  {}  {}  {} {}  {} {}",
        mmss(elapsed_ms),
        mmss(dur),
        device,
        t!("cmd-state-volume", volume = view.volume),
        ts!("cmd-state-shuffle"),
        if view.shuffle { on } else { off },
        ts!("cmd-state-repeat"),
        view.repeat,
    )
}

/// The state as printed by `now` (`one_line` false) and `watch` (`one_line` true), and the key `watch` compares to
/// skip repeats. JSON and `--format` compare what they print; the plain text leaves the elapsed time out of the key
/// (it changes every second).
pub(crate) fn state_text(
    json: bool,
    fmt: Option<&str>,
    state: &Value,
    now_ms: u64,
    one_line: bool,
) -> (String, String) {
    if json {
        return (
            state_with_elapsed(state, now_ms).to_string(),
            state.to_string(),
        );
    }
    let view = view::View::from_state(state);
    let elapsed = view.position_at(now_ms);
    if let Some(f) = fmt {
        let l = expand_state(f, &view, elapsed);
        return (l.clone(), l);
    }
    let track = track_line(&view);
    let key = format!("{track}{}", detail_line(&view, 0));
    let text = if one_line {
        format!("{track}  {}", detail_line(&view, elapsed))
    } else if view.track.is_some() {
        format!("{track}\n  {}", detail_line(&view, elapsed))
    } else {
        track
    };
    (text, key)
}

/// `now`, `queue show`, and `watch`: read the state through a subscription (they never change anything).
pub(crate) async fn observe(
    socket: &Path,
    json: bool,
    fmt: Option<&str>,
    what: Observe,
    out: Out<'_>,
    err: Out<'_>,
) -> i32 {
    use cueferry_proto::client::Subscriber;
    let mut sub = match Subscriber::connect(socket).await {
        Ok(s) => s,
        Err(e) => return fail(json, out, err, e),
    };
    match what {
        Observe::Now => {
            let (text, _) = state_text(json, fmt, sub.state(), unix_now_ms(), false);
            let _ = writeln!(out, "{text}");
            0
        }
        Observe::Queue => {
            let view = view::View::from_state(sub.state());
            if json {
                let items: Vec<Value> = view
                    .queue
                    .iter()
                    .map(|t| {
                        json!({"uri": t.uri, "name": t.name, "artists": t.artists,
                               "album": t.album, "duration_ms": t.duration_ms})
                    })
                    .collect();
                let _ = writeln!(out, "{}", json!({"items": items}));
            } else if view.queue.is_empty() {
                if fmt.is_none() {
                    let _ = writeln!(out, "{}", ts!("cmd-queue-empty"));
                }
            } else {
                for (i, t) in view.queue.iter().enumerate() {
                    let artists = artists_text(t);
                    let detail = if artists.is_empty() {
                        None
                    } else {
                        Some(artists)
                    };
                    let item = json!({"name": t.title(), "uri": t.uri, "detail": detail});
                    print_item_line(out, fmt, i as u64 + 1, &item);
                }
            }
            0
        }
        Observe::Watch(count) => {
            let mut printed = 0u32;
            let mut last_key: Option<String> = None;
            loop {
                let (line, key) = state_text(json, fmt, sub.state(), unix_now_ms(), true);
                if last_key.as_deref() != Some(key.as_str()) {
                    let _ = writeln!(out, "{line}");
                    let _ = out.flush();
                    last_key = Some(key);
                    printed += 1;
                    if count.is_some_and(|c| printed >= c) {
                        return 0;
                    }
                }
                if let Err(e) = sub.next_update().await {
                    let e = match e {
                        ClientError::Io(m) | ClientError::Protocol(m) => {
                            ClientError::Unavailable(m)
                        }
                        other => other,
                    };
                    return fail(json, out, err, e);
                }
            }
        }
    }
}

/// `--format` for `now` and `watch`.
pub(crate) fn expand_state(template: &str, view: &view::View, elapsed_ms: u64) -> String {
    let uri = view.track.as_ref().map_or("", |t| t.uri.as_str());
    expand(template, |k| {
        let t = view.track.as_ref();
        Some(match k {
            't' => t.map_or(String::new(), |t| t.name.clone()),
            'a' => t.map_or(String::new(), artists_text),
            'b' => t.and_then(|t| t.album.clone()).unwrap_or_default(),
            'u' => uri.to_string(),
            'U' => web_url(uri),
            's' => view.status.clone(),
            'd' => view.device_name.clone(),
            'v' => view.volume.to_string(),
            'e' => mmss(elapsed_ms),
            'l' => mmss(t.map_or(0, |t| t.duration_ms)),
            _ => return None,
        })
    })
}
