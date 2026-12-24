//! A fake Spotify with made-up data, to try the TUI and to record the README's GIF (see `main.rs`).
//!
//! Nothing here is real: every name starts with a made-up word, and there are no images or links.
//! It keeps state ([`World`]): the player plays on by itself, and what the screen changes (the queue, favorites,
//! playlists, the volume, ...) shows in the next read. Limits that matter to the screen are Spotify's: the page sizes, and
//! that someone else's playlist cannot be read.
//!
//! A search for "fail" answers with an error and one for "slow" takes 3 seconds, to see how the screen copes.

use serde_json::{Value, json};
use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use wiremock::matchers::any;
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const ME: &str = "demouser";
/// The largest page of a list, and of a search. Spotify refuses more.
const MAX_PAGE: usize = 50;
const MAX_SEARCH: usize = 10;
const MAX_ARTIST_ALBUMS: usize = 10;
/// How much of what comes next the queue shows.
const QUEUE_ROWS: usize = 20;

/// The first tracks, `(name, artist, album)` with 1-based numbers; the rest are generated.
const FIRST_TRACKS: [(&str, usize, usize); 8] = [
    ("Sample Song One", 1, 1),
    ("Sample Song Two", 1, 1),
    ("Sample Song Three", 2, 2),
    ("Sample Song Four", 2, 2),
    ("Demo Tune Five", 3, 2),
    ("Demo Tune Six", 3, 2),
    // For the layout: full-width characters, and a name longer than the screen.
    ("Sample 全角文字の曲名", 1, 1),
    (
        "Sample Song With a Very Long Name That Does Not Fit on One Line of an Ordinary Terminal \
         (Demo Version, Example Edition, Extended)",
        1,
        1,
    ),
];
const ARTISTS: usize = 60;
const ALBUMS: usize = 14;
const TRACKS_PER_ALBUM: usize = 12;

struct Track {
    name: String,
    artist: usize,
    album: usize,
    duration_ms: u64,
}

struct Playlist {
    id: String,
    name: String,
    mine: bool,
    collaborative: bool,
    /// Track numbers.
    tracks: Vec<usize>,
}

struct Device {
    id: &'static str,
    name: &'static str,
    kind: &'static str,
    restricted: bool,
    volume: u64,
}

struct Player {
    device: usize,
    playing: bool,
    /// The position when `since` was taken.
    position_ms: u64,
    since: Instant,
    current: usize,
    /// The list that is playing, in its own order.
    context: Vec<usize>,
    /// What is left of it, in the order it will play.
    upcoming: VecDeque<usize>,
    /// Tracks added by hand. They play before the rest of the list.
    queued: VecDeque<usize>,
    history: Vec<usize>,
    shuffle: bool,
    repeat: String,
}

/// Everything the fake Spotify knows. Tracks, albums and artists are numbered from 1 (`spotify:track:DEMO1`).
struct World {
    tracks: Vec<Track>,
    playlists: Vec<Playlist>,
    /// Newest first.
    liked: Vec<usize>,
    devices: Vec<Device>,
    player: Player,
    /// How many playlists were created (for their IDs).
    created: usize,
}

fn artist_name(n: usize) -> String {
    match n {
        1 => "Example Artist".into(),
        2 => "Another Artist".into(),
        3 => "Third Artist".into(),
        _ => format!("Example Band {n}"),
    }
}

fn album_name(n: usize) -> String {
    match n {
        1 => "Sample Album".into(),
        2 => "Demo Album".into(),
        _ => format!("Sample Album No. {n}"),
    }
}

/// The artist an album is listed under.
fn album_artist(n: usize) -> usize {
    (n - 1) % 5 + 1
}

fn artist(n: usize) -> Value {
    json!({"id": format!("DEMO{n}"), "uri": format!("spotify:artist:DEMO{n}"), "name": artist_name(n)})
}

fn album(n: usize) -> Value {
    json!({
        "id": format!("DEMO{n}"), "uri": format!("spotify:album:DEMO{n}"), "name": album_name(n),
        "artists": [artist(album_artist(n))],
    })
}

/// The number in `DEMO12` or `spotify:track:DEMO12`, if it is between 1 and `max`.
fn number(id_or_uri: &str, prefix: &str, max: usize) -> Option<usize> {
    let id = id_or_uri.strip_prefix(prefix).unwrap_or(id_or_uri);
    let n = id.strip_prefix("DEMO")?.parse().ok()?;
    (1..=max).contains(&n).then_some(n)
}

fn ok(body: Value) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(body)
}

fn done() -> ResponseTemplate {
    ResponseTemplate::new(204)
}

fn error(status: u16, message: &str) -> ResponseTemplate {
    ResponseTemplate::new(status)
        .set_body_json(json!({"error": {"status": status, "message": message}}))
}

fn bad_limit() -> ResponseTemplate {
    error(400, "Invalid limit")
}

/// The parameters of a request.
struct Query<'a>(&'a Request);

impl Query<'_> {
    fn text(&self, key: &str) -> String {
        self.0
            .url
            .query_pairs()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.into_owned())
            .unwrap_or_default()
    }

    fn number(&self, key: &str) -> Option<usize> {
        self.text(key).parse().ok()
    }

    /// One page of `rows` (`limit` and `offset`), with the total. `None` if `limit` is not 1 to `max`.
    fn page(&self, rows: Vec<Value>, max: usize) -> Option<Value> {
        let limit = self.number("limit").unwrap_or(max.min(20));
        if !(1..=max).contains(&limit) {
            return None;
        }
        let offset = self.number("offset").unwrap_or(0);
        let total = rows.len();
        let items: Vec<Value> = rows.into_iter().skip(offset).take(limit).collect();
        Some(json!({"items": items, "total": total, "limit": limit, "offset": offset}))
    }

    /// The same as a whole response.
    fn list(&self, rows: Vec<Value>) -> ResponseTemplate {
        self.page(rows, MAX_PAGE).map_or_else(bad_limit, ok)
    }
}

impl World {
    fn new() -> Self {
        let mut tracks: Vec<Track> = FIRST_TRACKS
            .iter()
            .map(|&(name, artist, album)| Track {
                name: name.into(),
                artist,
                album,
                duration_ms: 215_000,
            })
            .collect();
        for album in 3..=ALBUMS {
            for i in 1..=TRACKS_PER_ALBUM {
                let n = tracks.len() + 1;
                tracks.push(Track {
                    name: format!("Sample Take {n}"),
                    artist: album_artist(album),
                    album,
                    duration_ms: 120_000 + (n * i * 7_919 % 180_000) as u64,
                });
            }
        }
        let all = tracks.len();
        let list = |n: usize, name: String, tracks: Vec<usize>| Playlist {
            id: format!("DEMO{n}"),
            name,
            mine: true,
            collaborative: false,
            tracks,
        };
        let mut playlists = vec![
            list(1, "Sample Mix".into(), (1..=120).collect()),
            list(2, "Demo Favorites".into(), vec![5, 3, 1]),
            Playlist {
                mine: false,
                ..list(3, "Another Person's List".into(), (20..60).collect())
            },
            Playlist {
                mine: false,
                collaborative: true,
                ..list(4, "Example Shared List".into(), (30..45).collect())
            },
            list(5, "Sample Empty List".into(), vec![]),
        ];
        playlists
            .extend((6..=56).map(|n| list(n, format!("Demo List {n}"), vec![n, n + 1, n + 2])));
        let context = playlists[0].tracks.clone();
        Self {
            liked: (2..=all).collect(),
            tracks,
            playlists,
            devices: vec![
                Device {
                    id: "demo-room",
                    name: "Room",
                    kind: "Speaker",
                    restricted: false,
                    volume: 40,
                },
                Device {
                    id: "demo-study",
                    name: "Study",
                    kind: "Computer",
                    restricted: false,
                    volume: 25,
                },
                Device {
                    id: "demo-tv",
                    name: "Example TV",
                    kind: "TV",
                    restricted: true,
                    volume: 30,
                },
            ],
            player: Player {
                device: 0,
                playing: true,
                position_ms: 83_000,
                since: Instant::now(),
                current: context[0],
                upcoming: context[1..].iter().copied().collect(),
                context,
                queued: VecDeque::new(),
                history: Vec::new(),
                shuffle: false,
                repeat: "off".into(),
            },
            created: 0,
        }
    }

    fn track(&self, n: usize) -> Value {
        let t = &self.tracks[n - 1];
        json!({
            "uri": format!("spotify:track:DEMO{n}"), "name": t.name, "duration_ms": t.duration_ms,
            "artists": [artist(t.artist)], "album": album(t.album),
        })
    }

    fn track_number(&self, uri: &str) -> Option<usize> {
        number(uri, "spotify:track:", self.tracks.len())
    }

    /// The numbers of the tracks in a JSON array of URIs. `None` if one is unknown.
    fn track_numbers(&self, uris: &Value) -> Option<Vec<usize>> {
        uris.as_array()?
            .iter()
            .map(|u| self.track_number(u.as_str()?))
            .collect()
    }

    fn all_tracks(&self) -> impl Iterator<Item = usize> + '_ {
        1..=self.tracks.len()
    }

    fn album_tracks(&self, n: usize) -> Vec<usize> {
        self.all_tracks()
            .filter(|&t| self.tracks[t - 1].album == n)
            .collect()
    }

    fn playlist(&self, p: &Playlist) -> Value {
        let (id, name) = if p.mine {
            (ME, "Demo User")
        } else {
            ("someoneelse", "Another Person")
        };
        json!({
            "id": p.id, "uri": format!("spotify:playlist:{}", p.id), "name": p.name,
            "owner": {"id": id, "display_name": name}, "public": false,
            "collaborative": p.collaborative, "snapshot_id": "demo",
            "items": {"total": p.tracks.len()},
        })
    }

    // --- The player ---

    fn position(&self) -> u64 {
        let p = &self.player;
        let played = if p.playing {
            p.since.elapsed().as_millis() as u64
        } else {
            0
        };
        p.position_ms + played
    }

    fn set_position(&mut self, ms: u64) {
        self.player.position_ms = ms;
        self.player.since = Instant::now();
    }

    /// Time has passed: a track that ended gives way to the next one.
    fn advance(&mut self) {
        while self.player.playing {
            let over = self.position();
            let duration = self.tracks[self.player.current - 1].duration_ms;
            if over < duration {
                break;
            }
            if self.player.repeat != "track" {
                self.skip_next();
            }
            self.set_position(over - duration);
        }
    }

    fn skip_next(&mut self) {
        let p = &mut self.player;
        if p.queued.is_empty() && p.upcoming.is_empty() && p.repeat == "context" {
            p.upcoming = p.context.iter().copied().collect();
        }
        match p.queued.pop_front().or_else(|| p.upcoming.pop_front()) {
            Some(n) => {
                p.history.push(p.current);
                p.current = n;
            }
            // The end of the list.
            None => p.playing = false,
        }
        self.set_position(0);
    }

    fn skip_previous(&mut self) {
        // Like the official apps: the start of this track first, unless it has just started.
        if self.position() <= 3_000
            && let Some(n) = self.player.history.pop()
        {
            let was = std::mem::replace(&mut self.player.current, n);
            self.player.upcoming.push_front(was);
        }
        self.set_position(0);
    }

    fn start(&mut self, context: Vec<usize>, at: usize) {
        let p = &mut self.player;
        p.history.clear();
        p.current = context[at];
        p.context = context;
        p.playing = true;
        self.order_upcoming(at);
        self.set_position(0);
    }

    /// What follows row `at` of the list that is playing: the rows after it, or with shuffle all the others, mixed.
    fn order_upcoming(&mut self, at: usize) {
        let p = &mut self.player;
        p.upcoming = if p.shuffle {
            let mut rows: Vec<usize> = (0..p.context.len()).filter(|&i| i != at).collect();
            rows.sort_by_key(|i| (i + 1) * 7_919 % 1_009);
            rows.into_iter().map(|i| p.context[i]).collect()
        } else {
            p.context[at + 1..].iter().copied().collect()
        };
    }

    fn player_json(&self) -> Value {
        let p = &self.player;
        json!({
            "device": self.device(p.device), "is_playing": p.playing, "progress_ms": self.position(),
            "shuffle_state": p.shuffle, "repeat_state": p.repeat, "item": self.track(p.current),
        })
    }

    fn device(&self, i: usize) -> Value {
        let d = &self.devices[i];
        json!({
            "id": d.id, "name": d.name, "type": d.kind, "is_active": i == self.player.device,
            "is_restricted": d.restricted, "volume_percent": d.volume,
        })
    }

    fn devices_json(&self) -> Value {
        let all: Vec<Value> = (0..self.devices.len()).map(|i| self.device(i)).collect();
        json!({"devices": all})
    }

    /// `PUT /me/player/play`: resume, a list of tracks, or an album, artist or playlist from a row (`offset`).
    fn play(&mut self, body: &Value) -> ResponseTemplate {
        let context = if body["uris"].is_array() {
            self.track_numbers(&body["uris"])
        } else if let Some(uri) = body["context_uri"].as_str() {
            self.context_tracks(uri)
        } else {
            let at = self.position();
            self.set_position(at);
            self.player.playing = true;
            return done();
        };
        let Some(context) = context.filter(|c| !c.is_empty()) else {
            return error(404, "Nothing to play there");
        };
        let offset = &body["offset"];
        let at = if let Some(uri) = offset["uri"].as_str() {
            let n = self.track_number(uri);
            context.iter().position(|&t| Some(t) == n)
        } else {
            Some(offset["position"].as_u64().unwrap_or(0) as usize)
        };
        match at.filter(|&i| i < context.len()) {
            Some(at) => {
                self.start(context, at);
                done()
            }
            None => error(400, "Invalid offset"),
        }
    }

    fn context_tracks(&self, uri: &str) -> Option<Vec<usize>> {
        if let Some(n) = number(uri, "spotify:album:", ALBUMS) {
            return Some(self.album_tracks(n));
        }
        if let Some(n) = number(uri, "spotify:artist:", ARTISTS) {
            return Some(
                self.all_tracks()
                    .filter(|&t| self.tracks[t - 1].artist == n)
                    .collect(),
            );
        }
        let id = uri.strip_prefix("spotify:playlist:")?;
        let p = self.playlists.iter().find(|p| p.id == id)?;
        Some(p.tracks.clone())
    }

    fn player_request(&mut self, method: &str, what: &str, req: &Request) -> ResponseTemplate {
        let q = Query(req);
        let body: Value = serde_json::from_slice(&req.body).unwrap_or_default();
        match (method, what) {
            ("GET", "") => ok(self.player_json()),
            ("PUT", "") => {
                let id = body["device_ids"][0].as_str().unwrap_or_default();
                match self.devices.iter().position(|d| d.id == id) {
                    Some(i) if !self.devices[i].restricted => {
                        let at = self.position();
                        self.set_position(at);
                        self.player.device = i;
                        self.player.playing = body["play"].as_bool().unwrap_or(self.player.playing);
                        done()
                    }
                    Some(_) => error(403, "Restricted device"),
                    None => error(404, "Device not found"),
                }
            }
            ("GET", "devices") => ok(self.devices_json()),
            ("GET", "queue") => {
                let p = &self.player;
                let next: Vec<Value> = p
                    .queued
                    .iter()
                    .chain(&p.upcoming)
                    .take(QUEUE_ROWS)
                    .map(|&n| self.track(n))
                    .collect();
                ok(json!({"currently_playing": self.track(p.current), "queue": next}))
            }
            ("POST", "queue") => match self.track_number(&q.text("uri")) {
                Some(n) => {
                    self.player.queued.push_back(n);
                    done()
                }
                None => error(400, "Invalid track uri"),
            },
            // The history of the demo does not change: one track of each album, some of them twice in a row.
            ("GET", "recently-played") => {
                let rows = (1..=ALBUMS)
                    .flat_map(|a| {
                        let n = self.album_tracks(a)[0];
                        std::iter::repeat_n(n, 1 + a % 2)
                    })
                    .map(|n| json!({"played_at": "2026-01-01T00:00:00Z", "track": self.track(n)}))
                    .collect();
                q.list(rows)
            }
            ("PUT", "play") => self.play(&body),
            ("PUT", "pause") => {
                let at = self.position();
                self.player.playing = false;
                self.set_position(at);
                done()
            }
            ("POST", "next") => {
                self.skip_next();
                done()
            }
            ("POST", "previous") => {
                self.skip_previous();
                done()
            }
            ("PUT", "seek") => {
                self.set_position(q.number("position_ms").unwrap_or(0) as u64);
                done()
            }
            ("PUT", "volume") => {
                let i = self.player.device;
                self.devices[i].volume = q.number("volume_percent").unwrap_or(0).min(100) as u64;
                done()
            }
            ("PUT", "shuffle") => {
                self.player.shuffle = q.text("state") == "true";
                let p = &self.player;
                let at = p.context.iter().position(|&t| t == p.current);
                if let Some(at) = at {
                    self.order_upcoming(at);
                }
                done()
            }
            ("PUT", "repeat") => {
                self.player.repeat = q.text("state");
                done()
            }
            _ => error(404, "Not in the demo"),
        }
    }

    // --- Lists ---

    fn search(&self, req: &Request) -> ResponseTemplate {
        let q = Query(req);
        let text = q.text("q").to_lowercase();
        let words: Vec<&str> = text.split_whitespace().collect();
        if words.contains(&"fail") {
            return error(500, "A failure of the demo");
        }
        let hit = |hay: String| {
            let hay = hay.to_lowercase();
            words.iter().all(|w| *w == "slow" || hay.contains(w))
        };
        let mut body = json!({});
        // Several kinds can be asked for at once (`track,album`).
        for kind in q.text("type").split(',') {
            let rows: Vec<Value> = match kind {
                "track" => self
                    .all_tracks()
                    .filter(|&n| {
                        let t = &self.tracks[n - 1];
                        hit(format!("{} {}", t.name, artist_name(t.artist)))
                    })
                    .map(|n| self.track(n))
                    .collect(),
                "album" => (1..=ALBUMS)
                    .filter(|&n| {
                        hit(format!(
                            "{} {}",
                            album_name(n),
                            artist_name(album_artist(n))
                        ))
                    })
                    .map(album)
                    .collect(),
                "artist" => (1..=ARTISTS)
                    .filter(|&n| hit(artist_name(n)))
                    .map(artist)
                    .collect(),
                "playlist" => self
                    .playlists
                    .iter()
                    .filter(|p| hit(p.name.clone()))
                    .map(|p| self.playlist(p))
                    .collect(),
                _ => return error(400, "Invalid type"),
            };
            match q.page(rows, MAX_SEARCH) {
                Some(page) => body[format!("{kind}s")] = page,
                None => return bad_limit(),
            }
        }
        let reply = ok(body);
        if words.contains(&"slow") {
            reply.set_delay(Duration::from_secs(3))
        } else {
            reply
        }
    }

    /// The followed artists page by a cursor (the ID of the last one), not by an offset.
    fn followed(&self, req: &Request) -> ResponseTemplate {
        let q = Query(req);
        let after = number(&q.text("after"), "", ARTISTS).unwrap_or(0);
        let limit = q.number("limit").unwrap_or(20).min(MAX_PAGE);
        let last = (after + limit).min(ARTISTS);
        let items: Vec<Value> = (after + 1..=last).map(artist).collect();
        let cursor = (last < ARTISTS).then(|| format!("DEMO{last}"));
        ok(json!({"artists": {
            "items": items, "total": ARTISTS, "cursors": {"after": cursor},
        }}))
    }

    fn library_request(&mut self, method: &str, req: &Request) -> ResponseTemplate {
        let uris = Query(req).text("uris");
        for uri in uris.split(',') {
            if let Some(id) = uri.strip_prefix("spotify:playlist:") {
                if method == "DELETE" {
                    self.playlists.retain(|p| p.id != id);
                }
                continue;
            }
            let Some(n) = self.track_number(uri) else {
                return error(400, "Invalid uri");
            };
            self.liked.retain(|&t| t != n);
            if method == "PUT" {
                self.liked.insert(0, n);
            }
        }
        done()
    }

    fn playlist_request(&mut self, method: &str, id: &str, req: &Request) -> ResponseTemplate {
        let Some(i) = self.playlists.iter().position(|p| p.id == id) else {
            return error(404, "Playlist not found");
        };
        if !self.playlists[i].mine && !self.playlists[i].collaborative {
            return error(403, "Forbidden");
        }
        let body: Value = serde_json::from_slice(&req.body).unwrap_or_default();
        match method {
            "GET" => {
                let rows = self.playlists[i]
                    .tracks
                    .iter()
                    .map(|&n| json!({"item": self.track(n)}))
                    .collect();
                return Query(req).list(rows);
            }
            "POST" => {
                let Some(new) = self.track_numbers(&body["uris"]) else {
                    return error(400, "Invalid track uri");
                };
                let tracks = &mut self.playlists[i].tracks;
                let at = body["position"]
                    .as_u64()
                    .map_or(tracks.len(), |p| tracks.len().min(p as usize));
                tracks.splice(at..at, new);
            }
            "DELETE" => {
                let uris: Value = body["items"]
                    .as_array()
                    .map(|a| a.iter().map(|x| x["uri"].clone()).collect())
                    .unwrap_or_default();
                let gone = self.track_numbers(&uris).unwrap_or_default();
                self.playlists[i].tracks.retain(|t| !gone.contains(t));
            }
            "PUT" => {
                let arg = |k: &str| body[k].as_u64().unwrap_or(0) as usize;
                let (from, n, to) = (
                    arg("range_start"),
                    arg("range_length").max(1),
                    arg("insert_before"),
                );
                let tracks = &mut self.playlists[i].tracks;
                if from + n > tracks.len() || to > tracks.len() {
                    return error(400, "Invalid range");
                }
                let moved: Vec<usize> = tracks.drain(from..from + n).collect();
                let at = if to > from {
                    to.saturating_sub(n).max(from)
                } else {
                    to
                };
                tracks.splice(at..at, moved);
            }
            _ => return error(404, "Not in the demo"),
        }
        ok(json!({"snapshot_id": "demo"}))
    }

    fn create_playlist(&mut self, req: &Request) -> ResponseTemplate {
        let body: Value = serde_json::from_slice(&req.body).unwrap_or_default();
        self.created += 1;
        let p = Playlist {
            id: format!("DEMONEW{}", self.created),
            name: body["name"].as_str().unwrap_or("Demo List").into(),
            mine: true,
            collaborative: false,
            tracks: Vec::new(),
        };
        let reply = ok(self.playlist(&p));
        self.playlists.insert(0, p);
        reply
    }

    fn respond(&mut self, req: &Request) -> ResponseTemplate {
        self.advance();
        let q = Query(req);
        let method = req.method.as_str();
        let path: Vec<&str> = req.url.path().trim_matches('/').split('/').collect();
        match (method, path.as_slice()) {
            (_, ["me", "player"]) => self.player_request(method, "", req),
            (_, ["me", "player", what]) => self.player_request(method, what, req),
            ("GET", ["me"]) => ok(json!({"id": ME, "display_name": "Demo User"})),
            ("GET", ["search"]) => self.search(req),
            ("GET", ["me", "tracks"]) => q.list(
                self.liked
                    .iter()
                    .map(|&n| json!({"track": self.track(n)}))
                    .collect(),
            ),
            ("GET", ["me", "albums"]) => {
                q.list((1..=ALBUMS).map(|n| json!({"album": album(n)})).collect())
            }
            ("GET", ["me", "following"]) => self.followed(req),
            ("GET", ["me", "top", "artists"]) => q.list((1..=ARTISTS).map(artist).collect()),
            ("GET", ["me", "top", "tracks"]) => {
                q.list(self.all_tracks().map(|n| self.track(n)).collect())
            }
            ("GET", ["me", "library", "contains"]) => {
                let saved: Vec<bool> = q
                    .text("uris")
                    .split(',')
                    .map(|u| {
                        self.track_number(u)
                            .is_some_and(|n| self.liked.contains(&n))
                    })
                    .collect();
                ok(json!(saved))
            }
            ("PUT" | "DELETE", ["me", "library"]) => self.library_request(method, req),
            ("GET", ["me", "playlists"]) => {
                q.list(self.playlists.iter().map(|p| self.playlist(p)).collect())
            }
            ("POST", ["me", "playlists"]) => self.create_playlist(req),
            (_, ["playlists", id, "items"]) => self.playlist_request(method, id, req),
            ("GET", ["artists", id, "albums"]) => match number(id, "", ARTISTS) {
                Some(n) => {
                    let rows = (1..=ALBUMS).filter(|&a| album_artist(a) == n).map(album);
                    q.page(rows.collect(), MAX_ARTIST_ALBUMS)
                        .map_or_else(bad_limit, ok)
                }
                None => error(404, "Artist not found"),
            },
            ("GET", ["albums", id, "tracks"]) => match number(id, "", ALBUMS) {
                // As with Spotify, the tracks of an album do not say which album they are on.
                Some(n) => q.list(
                    self.album_tracks(n)
                        .into_iter()
                        .map(|t| {
                            let mut t = self.track(t);
                            t.as_object_mut().map(|o| o.remove("album"));
                            t
                        })
                        .collect(),
                ),
                None => error(404, "Album not found"),
            },
            _ => error(404, "Not in the demo"),
        }
    }
}

/// Everything the demo can show at the start (the tests read it; the example itself does not).
#[allow(dead_code)]
pub fn catalog_json() -> Value {
    let w = World::new();
    json!({
        "tracks": w.all_tracks().map(|n| w.track(n)).collect::<Vec<_>>(),
        "albums": (1..=ALBUMS).map(album).collect::<Vec<_>>(),
        "artists": (1..=ARTISTS).map(artist).collect::<Vec<_>>(),
        "playlists": w.playlists.iter().map(|p| w.playlist(p)).collect::<Vec<_>>(),
        "player": w.player_json(),
        "devices": w.devices_json(),
    })
}

/// Answer every request on `server` from one [`World`].
pub async fn mount(server: &MockServer) {
    let world = Mutex::new(World::new());
    Mock::given(any())
        .respond_with(move |req: &Request| {
            world.lock().unwrap_or_else(|e| e.into_inner()).respond(req)
        })
        .mount(server)
        .await;
}
