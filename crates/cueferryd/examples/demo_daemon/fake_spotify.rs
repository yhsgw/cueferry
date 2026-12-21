//! A fake Spotify with made-up data, for recording the README's GIF (see `main.rs`).
//!
//! Nothing here is real: every name starts with a made-up word, and there are no images or links.
//! The queue is stateful: adding a track shows in the next read of the queue.

use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

/// `(number, name, artist, album, album number)`.
const TRACKS: [(u8, &str, &str, &str, u8); 6] = [
    (1, "Sample Song One", "Example Artist", "Sample Album", 1),
    (2, "Sample Song Two", "Example Artist", "Sample Album", 1),
    (3, "Sample Song Three", "Another Artist", "Demo Album", 2),
    (4, "Sample Song Four", "Another Artist", "Demo Album", 2),
    (5, "Demo Tune Five", "Third Artist", "Demo Album", 2),
    (6, "Demo Tune Six", "Third Artist", "Demo Album", 2),
];

fn track(t: &(u8, &str, &str, &str, u8)) -> Value {
    json!({
        "uri": format!("spotify:track:DEMO{}", t.0),
        "name": t.1,
        "duration_ms": 215_000,
        "artists": [{"name": t.2}],
        "album": {"name": t.3, "uri": format!("spotify:album:DEMO{}", t.4)},
    })
}

/// All the tracks of the demo (the tests read it; the example itself does not).
#[allow(dead_code)]
pub fn catalog_json() -> Value {
    Value::Array(TRACKS.iter().map(track).collect())
}

/// The playback state: the first track, playing on another device ("Room").
pub fn player_json() -> Value {
    json!({
        "device": {"id": "demo-room", "name": "Room", "type": "Speaker", "is_active": true,
                   "volume_percent": 40},
        "repeat_state": "off", "shuffle_state": false, "progress_ms": 83_000,
        "is_playing": true,
        "item": track(&TRACKS[0]),
    })
}

pub fn devices_json() -> Value {
    json!({"devices": [
        {"id": "demo-room", "name": "Room", "type": "Speaker", "is_active": true,
         "is_restricted": false, "volume_percent": 40},
        {"id": "demo-study", "name": "Study", "type": "Computer", "is_active": false,
         "is_restricted": false, "volume_percent": 25},
    ]})
}

fn find(uri: &str) -> Option<Value> {
    TRACKS
        .iter()
        .find(|t| format!("spotify:track:DEMO{}", t.0) == uri)
        .map(track)
}

/// Mount the endpoints the daemon and the TUI use.
pub async fn mount(server: &MockServer) {
    let queue: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(vec![track(&TRACKS[1])]));

    // Shuffle is the one setting the demo keeps (the screen shows it right after the key).
    let shuffle = Arc::new(AtomicBool::new(false));
    let s = shuffle.clone();
    let started = Instant::now();
    Mock::given(method("GET"))
        .and(path("/me/player"))
        .respond_with(move |_: &Request| {
            let mut p = player_json();
            p["shuffle_state"] = json!(s.load(Ordering::Relaxed));
            // The track plays on from where the demo started (it stops short of the end).
            let played = started.elapsed().as_millis() as u64;
            p["progress_ms"] = json!((83_000 + played).min(200_000));
            ResponseTemplate::new(200).set_body_json(p)
        })
        .mount(server)
        .await;
    Mock::given(method("PUT"))
        .and(path("/me/player/shuffle"))
        .respond_with(move |req: &Request| {
            let on = req
                .url
                .query_pairs()
                .any(|(k, v)| k == "state" && v == "true");
            shuffle.store(on, Ordering::Relaxed);
            ResponseTemplate::new(204)
        })
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/me/player/devices"))
        .respond_with(ResponseTemplate::new(200).set_body_json(devices_json()))
        .mount(server)
        .await;

    let q = queue.clone();
    Mock::given(method("GET"))
        .and(path("/me/player/queue"))
        .respond_with(move |_: &Request| {
            ResponseTemplate::new(200).set_body_json(json!({
                "currently_playing": track(&TRACKS[0]),
                "queue": *q.lock().unwrap(),
            }))
        })
        .mount(server)
        .await;
    let q = queue;
    Mock::given(method("POST"))
        .and(path("/me/player/queue"))
        .respond_with(move |req: &Request| {
            let uri = req
                .url
                .query_pairs()
                .find(|(k, _)| k == "uri")
                .map(|(_, v)| v.into_owned())
                .unwrap_or_default();
            match find(&uri) {
                Some(t) => {
                    q.lock().unwrap().push(t);
                    ResponseTemplate::new(204)
                }
                None => ResponseTemplate::new(400).set_body_json(
                    json!({"error": {"status": 400, "message": "Invalid track uri"}}),
                ),
            }
        })
        .mount(server)
        .await;

    Mock::given(method("GET"))
        .and(path("/search"))
        .respond_with(|req: &Request| {
            let q = req
                .url
                .query_pairs()
                .find(|(k, _)| k == "q")
                .map(|(_, v)| v.to_lowercase())
                .unwrap_or_default();
            let kind = req
                .url
                .query_pairs()
                .find(|(k, _)| k == "type")
                .map(|(_, v)| v.into_owned())
                .unwrap_or_default();
            let items: Vec<Value> = if kind == "track" {
                TRACKS
                    .iter()
                    .filter(|t| {
                        let hay = format!("{} {}", t.1, t.2).to_lowercase();
                        q.split_whitespace().all(|w| hay.contains(w))
                    })
                    .map(track)
                    .collect()
            } else {
                Vec::new()
            };
            ResponseTemplate::new(200).set_body_json(json!({
                format!("{kind}s"): {"items": items}
            }))
        })
        .mount(server)
        .await;

    // The Home tab: the recently played tracks (their albums are listed there).
    Mock::given(method("GET"))
        .and(path("/me/player/recently-played"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"items": [
            {"played_at": "2026-01-01T00:00:00Z", "track": track(&TRACKS[0])},
            {"played_at": "2026-01-01T00:00:00Z", "track": track(&TRACKS[2])},
        ]})))
        .mount(server)
        .await;
    // Saved-state checks and the lists the tabs may ask for: empty.
    Mock::given(method("GET"))
        .and(path("/me/library/contains"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([false])))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/me/playlists"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"items": []})))
        .mount(server)
        .await;
}
