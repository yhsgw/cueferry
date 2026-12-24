//! The terminal TUI. One loop handles the subscription (`cueferryd`'s state), key input, and running commands.
//!
//! The subscription runs in its own task (so it is not interrupted in the middle of a read).

pub mod actions;
pub mod app;
pub mod color;
pub mod cover;
pub mod keys;
pub mod message;
pub mod ui;

use app::{App, Browse, Cmd, Device, Edit, Found, Item, Link, More, Next, Playlist, Rows, Source};
use crossterm::event::{Event, EventStream, KeyEventKind};
use cueferry_i18n::{t, ts};
use cueferry_proto::client::{Client, Subscriber};
use cueferry_proto::paths::Os;
use futures_util::StreamExt;
use message::Message;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::sync::mpsc;

/// A message that reaches the screen from the subscription task and the execution task.
enum Msg {
    State(Value),
    Link(bool),
    Done(Result<String, String>),
    Search(u64, Result<Vec<Found>, String>),
    Playlists(Result<Vec<Playlist>, String>, Option<More>),
    PlaylistItems(u64, String, Result<Vec<Item>, String>, Option<More>),
    /// The next page of a list: its token, the rows, and what is left.
    More(u64, Result<(Rows, Option<More>), String>),
    /// The answer to a change of a playlist.
    Edited(Result<(), String>),
    /// A playlist read again: its ID, the rows, and what is left.
    Reloaded(String, Result<Vec<Item>, String>, Option<More>),
    /// The playlist that was created.
    Created(Result<Playlist, String>),
    /// An opened list (an album, an artist, or a list of yours): the token, the kind, the title, and the rows.
    BrowseItems(u64, Browse, String, Result<Vec<Item>, String>, Option<More>),
    Devices(Result<Vec<Device>, String>),
    /// The recently played albums for the Home tab.
    Home(Result<Vec<Item>, String>),
    /// The answer to whether a track is a favorite (the track URI, whether it is a favorite).
    Liked(String, bool),
    /// What blocks playback, if the diagnosis found something.
    Diagnosis(Option<crate::diagnosis::Blocker>),
    /// The cover of the playing track, if it could be had.
    Cover(Option<cover::Cover>),
}

/// `CUEFERRY_CONTRAST=high` asks for the high-contrast look. Anything else is the normal look.
fn high_contrast(value: Option<&str>) -> bool {
    value.is_some_and(|v| v.trim().eq_ignore_ascii_case("high"))
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Keep the subscription alive. If it drops, reconnect at intervals.
async fn subscription_task(socket: PathBuf, tx: mpsc::Sender<Msg>) {
    loop {
        match Subscriber::connect(&socket).await {
            Ok(mut sub) => {
                if tx.send(Msg::State(sub.state().clone())).await.is_err()
                    || tx.send(Msg::Link(true)).await.is_err()
                {
                    return;
                }
                while sub.next_update().await.is_ok() {
                    if tx.send(Msg::State(sub.state().clone())).await.is_err() {
                        return;
                    }
                }
                if tx.send(Msg::Link(false)).await.is_err() {
                    return;
                }
            }
            Err(_) => {
                if tx.send(Msg::Link(false)).await.is_err() {
                    return;
                }
            }
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

/// Turn a list (an `items` array) into display items. Elements without a name or URI are skipped.
fn items_of(v: &Value) -> Vec<Item> {
    items_in(&v["items"])
}

/// The name and URI of an album or an artist.
fn named(v: &Value) -> Option<(String, String)> {
    Some((v["name"].as_str()?.into(), v["uri"].as_str()?.into()))
}

/// The rows of a JSON array of items.
fn items_in(rows: &Value) -> Vec<Item> {
    rows.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|i| {
                    Some(Item {
                        name: i["name"].as_str()?.to_string(),
                        uri: i["uri"].as_str()?.to_string(),
                        detail: i["detail"].as_str().map(str::to_string),
                        album: named(&i["album"]),
                        artist: named(&i["artist"]),
                        position: i["position"].as_u64().and_then(|n| n.try_into().ok()),
                        duration_ms: i["duration_ms"].as_u64().filter(|&ms| ms > 0),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The parameters of `playback.play_tracks`. An older `cueferryd` reads only `uris`, and plays those.
fn play_tracks_params(uris: &[String], from: Option<app::ListStart>) -> Value {
    let mut p = json!({"uris": uris});
    if let Some(from) = from {
        p["context"] = json!(from.list);
        if let Some(n) = from.position {
            p["position"] = json!(n);
        }
    }
    p
}

/// The rows of a `playlist.list` answer.
fn playlists_of(v: &Value) -> Vec<Playlist> {
    v["items"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|p| {
                    Some(Playlist {
                        id: p["id"].as_str()?.to_string(),
                        name: p["name"].as_str()?.to_string(),
                        total_items: p["total_items"].as_u64().map(|n| n as u32),
                        readable: p["readable"].as_bool(),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The rows of one page: Spotify's limits. The next page starts after them, so they must be what is really answered.
const PAGE: u32 = 50;
const SEARCH_PAGE: u32 = 10;
const ARTIST_ALBUMS_PAGE: u32 = 10;

/// How many rows a request for `source` asks for.
fn page_size(source: &Source) -> u32 {
    match source {
        Source::Search { .. } => SEARCH_PAGE,
        Source::Browse(Browse::Artist, _) => ARTIST_ALBUMS_PAGE,
        _ => PAGE,
    }
}

/// A search can be read up to this row.
const SEARCH_ROWS_MAX: u32 = 1000;

/// What is left after the page of `source` that starts at `from`, whose answer is `v`. The next page starts after the rows
/// that were asked for, not after those that came: the daemon leaves out rows that cannot be read.
fn next_page(source: &Source, from: &Next, v: &Value) -> Option<More> {
    let total = v["total"].as_u64().map(|n| n as u32);
    let at = match from {
        Next::Offset(n) => *n,
        Next::After(_) => 0,
    };
    let next = match source {
        // These have one page only.
        Source::Browse(Browse::Recent | Browse::TopArtists, _) => return None,
        Source::Browse(Browse::FollowedArtists, _) => Next::After(v["after"].as_str()?.to_string()),
        // The answer has no total, so an empty page is the end.
        Source::Search { .. } => {
            let next = at + page_size(source);
            if v["items"].as_array().is_none_or(Vec::is_empty) || next >= SEARCH_ROWS_MAX {
                return None;
            }
            Next::Offset(next)
        }
        _ => {
            let next = at + page_size(source);
            if total.is_none_or(|t| next >= t) {
                return None;
            }
            Next::Offset(next)
        }
    };
    Some(More::new(source.clone(), next, total))
}

/// The request for one page of a list.
fn page_request(source: &Source, from: &Next) -> (&'static str, Value) {
    let limit = page_size(source);
    let (method, mut params) = match source {
        Source::Search { query, kind } => (
            "search",
            json!({"q": query, "kind": kind.as_str(), "limit": limit}),
        ),
        Source::Playlists => ("playlist.list", json!({"limit": limit})),
        Source::Playlist(id) => ("playlist.items", json!({"id": id, "limit": limit})),
        Source::Browse(kind, id) => (
            match kind {
                Browse::Album => "album.tracks",
                Browse::Artist => "artist.albums",
                Browse::SavedTracks => "library.list",
                Browse::SavedAlbums => "library.albums",
                Browse::FollowedArtists => "library.artists",
                Browse::Recent => "history.recent",
                Browse::TopArtists => "top.artists",
            },
            json!({"id": id, "limit": limit}),
        ),
    };
    match from {
        // One request finds every kind; the later pages are for the kind on screen.
        Next::Offset(0) if matches!(source, Source::Search { .. }) => params["all"] = json!(true),
        Next::Offset(0) => {}
        Next::Offset(n) => params["offset"] = json!(n),
        Next::After(id) => params["after"] = json!(id),
    }
    (method, params)
}

/// What a search for `kind` found, kind by kind. The others are there unless `cueferryd` is an older one.
fn search_kinds_of(query: &str, kind: app::Kind, v: &Value) -> Vec<Found> {
    let rows_of = |k: app::Kind| match k == kind {
        true => &v["items"],
        false => &v["others"][k.as_str()],
    };
    app::Kind::ALL
        .into_iter()
        .filter(|&k| rows_of(k).is_array())
        .map(|k| {
            let source = Source::Search {
                query: query.to_string(),
                kind: k,
            };
            let page = json!({"items": rows_of(k)});
            let more = next_page(&source, &Next::Offset(0), &page);
            (k, items_of(&page), more)
        })
        .collect()
}

/// Fetch one page of a list, and tell what is left after it (a read).
async fn fetch_page(
    socket: &Path,
    source: &Source,
    from: &Next,
) -> Result<(Value, Option<More>), String> {
    let (method, params) = page_request(source, from);
    let v = Client::new(socket.to_path_buf())
        .read(method, params)
        .await
        .map_err(|e| e.to_string())?;
    let more = next_page(source, from, &v);
    Ok((v, more))
}

/// Fetch a page in its own task (reads do not make mutating calls wait) and send what `msg` makes of it.
fn spawn_page(
    socket: &Path,
    source: Source,
    from: Next,
    tx: mpsc::Sender<Msg>,
    msg: impl FnOnce(Result<(Value, Option<More>), String>) -> Msg + Send + 'static,
) {
    let socket = socket.to_path_buf();
    tokio::spawn(async move {
        let r = fetch_page(&socket, &source, &from).await;
        let _ = tx.send(msg(r)).await;
    });
}

/// Split the first page into its rows and what is left.
fn first_page<T>(
    r: Result<(Value, Option<More>), String>,
    rows: impl Fn(&Value) -> T,
) -> (Result<T, String>, Option<More>) {
    match r {
        Ok((v, more)) => (Ok(rows(&v)), more),
        Err(e) => (Err(e), None),
    }
}

/// Fetch the recently played albums for the Home tab (a read).
fn spawn_load_home(socket: &Path, tx: mpsc::Sender<Msg>) {
    let socket = socket.to_path_buf();
    tokio::spawn(async move {
        let r = Client::new(socket)
            .read("history.albums", json!({"limit": 50}))
            .await
            .map(|v| items_of(&v))
            .map_err(|e| e.to_string());
        let _ = tx.send(Msg::Home(r)).await;
    });
}

/// Fetch the cover of the playing track from the daemon (a read; the daemon decides the URL).
fn spawn_load_cover(socket: &Path, tx: mpsc::Sender<Msg>) {
    let socket = socket.to_path_buf();
    tokio::spawn(async move {
        let cover = Client::new(socket)
            .read("cover.current", json!({}))
            .await
            .ok()
            .and_then(|v| cover::Cover::from_reply(&v));
        let _ = tx.send(Msg::Cover(cover)).await;
    });
}

/// Run `program url`. With `wait`, also require it to exit successfully within that time.
fn open_with(program: &str, url: &str, wait: Option<Duration>) -> bool {
    let spawned = std::process::Command::new(program)
        .arg(url)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    let Ok(mut child) = spawned else {
        return false;
    };
    let mut ok = true;
    if let Some(limit) = wait {
        let deadline = std::time::Instant::now() + limit;
        loop {
            match child.try_wait() {
                Ok(Some(status)) => return status.success(),
                Ok(None) if std::time::Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                _ => {
                    ok = false;
                    break;
                }
            }
        }
    }
    // Reap it on another thread so no zombie is left.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    ok
}

/// Open a page in the browser (`xdg-open`, or `open` on macOS). `false` if that failed.
///
/// `open` hands the URL over and exits at once, so its status is checked. `xdg-open` may run for as
/// long as the browser does, so only its start is.
pub fn open_browser(url: &str) -> bool {
    let wait = match Os::CURRENT {
        Os::MacOs => Some(Duration::from_secs(5)),
        Os::Linux => None,
    };
    open_with(Os::CURRENT.url_opener(), url, wait)
}

/// Find out what blocks playback: ask the daemon for its status (the same answer `cueferry doctor` uses) and look at the settings.
fn spawn_diagnose(socket: &Path, tx: mpsc::Sender<Msg>) {
    let socket = socket.to_path_buf();
    tokio::spawn(async move {
        let status = Client::new(socket)
            .read("system.status", json!({}))
            .await
            .ok();
        let settings = cueferry_proto::config::inspect_with(&cueferry_proto::config::process_env);
        let _ = tx
            .send(Msg::Diagnosis(crate::diagnosis::diagnose(
                status.as_ref(),
                &settings,
            )))
            .await;
    });
}

/// Check whether a track is a favorite (a read). If it fails, nothing is shown, so it is dropped quietly.
fn spawn_check_liked(socket: &Path, uri: String, tx: mpsc::Sender<Msg>) {
    let socket = socket.to_path_buf();
    tokio::spawn(async move {
        if let Ok(saved) = is_saved(&mut Client::new(socket), &uri).await {
            let _ = tx.send(Msg::Liked(uri, saved)).await;
        }
    });
}

/// Check with `library.contains` whether a track is saved.
async fn is_saved(client: &mut Client, uri: &str) -> Result<bool, String> {
    let v = client
        .read("library.contains", json!({"uris": [uri]}))
        .await
        .map_err(|e| e.to_string())?;
    v["saved"][0]
        .as_bool()
        .ok_or_else(|| ts!("tui-reply-unreadable").to_string())
}

/// Fetch the list of playback targets (Connect devices) (a read).
fn spawn_load_devices(socket: &Path, tx: mpsc::Sender<Msg>) {
    let socket = socket.to_path_buf();
    tokio::spawn(async move {
        let r = Client::new(socket)
            .read("device.list", json!({}))
            .await
            .map(|v| {
                v["devices"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|d| {
                                Some(Device {
                                    name: d["name"].as_str()?.to_string(),
                                    kind: d["type"].as_str().unwrap_or("").to_string(),
                                    is_active: d["is_active"].as_bool().unwrap_or(false),
                                    is_restricted: d["is_restricted"].as_bool().unwrap_or(false),
                                    volume: d["volume_percent"].as_u64().map(|n| n.min(100) as u8),
                                })
                            })
                            .collect()
                    })
                    .unwrap_or_default()
            })
            .map_err(|e| e.to_string());
        let _ = tx.send(Msg::Devices(r)).await;
    });
}

/// The message shown after switching language (written in the new language). Even if saving the setting fails, the switch itself holds.
/// If `CUEFERRY_LANG` is set, it takes priority on the next start, so that is mentioned too.
fn switch_language_with(
    next: cueferry_i18n::Lang,
    save: impl Fn(cueferry_i18n::Lang) -> std::io::Result<()>,
    cueferry_lang_set: bool,
) -> String {
    use cueferry_i18n::t_in;
    let name = next.native_name();
    match save(next) {
        Err(e) => t_in!(next, "tui-language-save-failed", name = name, e = e),
        Ok(()) if cueferry_lang_set => t_in!(next, "tui-language-env-wins", name = name),
        Ok(()) => t_in!(next, "tui-language-saved", name = name),
    }
}

/// The message after choosing a color. If saving it fails, it holds until the TUI ends.
fn save_color_with(
    scheme: color::Scheme,
    save: impl Fn(color::Scheme) -> std::io::Result<()>,
) -> Message {
    let name = scheme.label();
    match save(scheme) {
        Ok(()) => t!("tui-color-saved", name = name).into(),
        Err(e) => Message::error(t!("tui-color-save-failed", name = name, e = e)),
    }
}

/// Turn a screen action into execution. `true` if it is a request to quit.
fn dispatch(
    app: &mut App,
    cmd: Cmd,
    socket: &Path,
    tx: &mpsc::Sender<Msg>,
    cmd_tx: &mpsc::Sender<Cmd>,
) -> bool {
    match cmd {
        Cmd::Quit => return true,
        Cmd::SetLang(next) => {
            app.message =
                Some(switch_language_with(next, cueferry_i18n::save, app.lang_env_set).into());
            // The later display and requests to `cueferryd` (the response wording) use the new language.
            cueferry_i18n::set_process_lang(next);
        }
        Cmd::SaveColor(scheme) => app.message = Some(save_color_with(scheme, color::save)),
        Cmd::Search { id, query, kind } => {
            let source = Source::Search {
                query: query.clone(),
                kind,
            };
            spawn_page(socket, source, Next::Offset(0), tx.clone(), move |r| {
                Msg::Search(id, r.map(|(v, _)| search_kinds_of(&query, kind, &v)))
            });
        }
        Cmd::LoadPlaylists => {
            spawn_page(
                socket,
                Source::Playlists,
                Next::Offset(0),
                tx.clone(),
                |r| {
                    let (r, more) = first_page(r, playlists_of);
                    Msg::Playlists(r, more)
                },
            );
        }
        Cmd::LoadMore {
            token,
            source,
            next,
        } => {
            let lists = source == Source::Playlists;
            spawn_page(socket, source, next, tx.clone(), move |r| {
                let rows = |v: Value| match lists {
                    true => Rows::Playlists(playlists_of(&v)),
                    false => Rows::Items(items_of(&v)),
                };
                Msg::More(token, r.map(|(v, more)| (rows(v), more)))
            });
        }
        Cmd::LoadDevices => spawn_load_devices(socket, tx.clone()),
        Cmd::LoadHome => spawn_load_home(socket, tx.clone()),
        Cmd::Diagnose => spawn_diagnose(socket, tx.clone()),
        Cmd::LoadCover => spawn_load_cover(socket, tx.clone()),
        Cmd::OpenUrl(url) => {
            // The opener returns at once; if it cannot be started the user is told.
            if !open_browser(&url) {
                app.message = Some(Message::error(t!(
                    "tui-open-failed",
                    program = Os::CURRENT.url_opener()
                )));
            }
        }
        Cmd::CheckLiked(uri) => spawn_check_liked(socket, uri, tx.clone()),
        Cmd::OpenPlaylist { token, id, name } => {
            let source = Source::Playlist(id);
            spawn_page(socket, source, Next::Offset(0), tx.clone(), move |r| {
                let (r, more) = first_page(r, items_of);
                Msg::PlaylistItems(token, name, r, more)
            });
        }
        Cmd::OpenBrowse {
            token,
            kind,
            id,
            name,
        } => {
            let source = Source::Browse(kind, id);
            spawn_page(socket, source, Next::Offset(0), tx.clone(), move |r| {
                let (r, more) = first_page(r, items_of);
                Msg::BrowseItems(token, kind, name, r, more)
            });
        }
        Cmd::ReloadPlaylist(id) => {
            let source = Source::Playlist(id.clone());
            spawn_page(socket, source, Next::Offset(0), tx.clone(), move |r| {
                let (r, more) = first_page(r, items_of);
                Msg::Reloaded(id, r, more)
            });
        }
        cmd => {
            let edit = matches!(cmd, Cmd::Edit(_));
            // When the queue is full, ask the user to press again (do not silently drop it).
            if cmd_tx.try_send(cmd).is_err() {
                if edit {
                    if let Some(cmd) = app.on_edited(Err(ts!("tui-busy").into())) {
                        return dispatch(app, cmd, socket, tx, cmd_tx);
                    }
                } else {
                    app.message = Some(Message::error(ts!("tui-busy").into()));
                }
            }
        }
    }
    false
}

/// How many operations may wait in the worker (the channel holds as many again; past that the user is told it is busy).
const PENDING_MAX: usize = 32;

/// Add `cmd` after the waiting ones, or into the last one when the two are one operation: a held volume or seek key must
/// not send a request for every repeat (on another device each is two Web API calls).
fn push_pending(pending: &mut VecDeque<Cmd>, cmd: Cmd) {
    match (pending.back_mut(), &cmd) {
        // Only in the same direction: up and then down at 100% is not the same as their sum.
        (Some(Cmd::VolumeDelta(a)), Cmd::VolumeDelta(b)) if a.signum() == b.signum() => {
            *a = a.saturating_add(*b).clamp(-100, 100);
        }
        (Some(Cmd::SeekMs(a)), Cmd::SeekMs(b)) => *a = *b,
        _ => pending.push_back(cmd),
    }
}

/// The next operation to run. A lone key press is run at once; those that came in meanwhile are merged by [`push_pending`].
async fn next_cmd(rx: &mut mpsc::Receiver<Cmd>, pending: &mut VecDeque<Cmd>) -> Option<Cmd> {
    if pending.is_empty() {
        pending.push_back(rx.recv().await?);
    }
    while pending.len() < PENDING_MAX
        && let Ok(cmd) = rx.try_recv()
    {
        push_pending(pending, cmd);
    }
    pending.pop_front()
}

/// Run mutating operations one at a time on a single connection, in the order they were pressed (so the order is not swapped).
async fn command_worker(socket: PathBuf, mut rx: mpsc::Receiver<Cmd>, tx: mpsc::Sender<Msg>) {
    let mut client = Client::new(socket.clone());
    let mut pending = VecDeque::new();
    while let Some(cmd) = next_cmd(&mut rx, &mut pending).await {
        // Switching the playback target: on success, fetch the list again and update the mark (*).
        if let Cmd::UseDevice(name) = &cmd {
            let r = client
                .mutate("device.use", json!({"name": name}))
                .await
                .map(|_| t!("tui-device-switched", name = name))
                .map_err(|e| e.to_string());
            let ok = r.is_ok();
            if tx.send(Msg::Done(r)).await.is_err() {
                return;
            }
            if ok {
                spawn_load_devices(&socket, tx.clone());
            }
            continue;
        }
        // Toggling a favorite: check the current state and reverse it (each press adds or removes).
        if let Cmd::ToggleFavorite(uri) = &cmd {
            let r = toggle_favorite(&mut client, uri).await;
            let (done, liked) = match r {
                Ok(now) => (
                    Ok(if now {
                        ts!("tui-favorite-added")
                    } else {
                        ts!("tui-favorite-removed")
                    }
                    .to_string()),
                    Some(now),
                ),
                Err(e) => (Err(e), None),
            };
            if tx.send(Msg::Done(done)).await.is_err() {
                return;
            }
            if let Some(now) = liked
                && tx.send(Msg::Liked(uri.clone(), now)).await.is_err()
            {
                return;
            }
            continue;
        }
        if let Cmd::Edit(edit) = &cmd {
            let r = edit_playlist(&mut client, edit).await;
            if tx.send(Msg::Edited(r)).await.is_err() {
                return;
            }
            continue;
        }
        if let Cmd::CreatePlaylist(name) = &cmd {
            let r = client
                .mutate("playlist.create", json!({"name": name, "public": false}))
                .await
                .map_err(|e| e.to_string())
                .and_then(|v| {
                    playlists_of(&json!({"items": [v]}))
                        .pop()
                        .ok_or_else(|| ts!("tui-reply-unreadable").to_string())
                });
            if tx.send(Msg::Created(r)).await.is_err() {
                return;
            }
            continue;
        }
        let (method, params, ok_text): (&str, Value, &str) = match cmd {
            Cmd::Quit
            | Cmd::SetLang(_)
            | Cmd::SaveColor(_)
            | Cmd::CheckLiked(_)
            | Cmd::ToggleFavorite(_)
            | Cmd::Search { .. }
            | Cmd::LoadPlaylists
            | Cmd::LoadDevices
            | Cmd::LoadHome
            | Cmd::Diagnose
            | Cmd::LoadCover
            | Cmd::OpenUrl(_)
            | Cmd::UseDevice(_)
            | Cmd::LoadMore { .. }
            | Cmd::OpenPlaylist { .. }
            | Cmd::OpenBrowse { .. }
            | Cmd::Edit(_)
            | Cmd::ReloadPlaylist(_)
            | Cmd::CreatePlaylist(_) => {
                continue;
            }
            Cmd::Play(Some(uri)) => ("playback.play", json!({"uri": uri}), ""),
            Cmd::Play(None) => ("playback.play", json!({}), ""),
            Cmd::Pause => ("playback.pause", json!({}), ""),
            Cmd::Next => ("playback.next", json!({}), ""),
            Cmd::Prev => ("playback.prev", json!({}), ""),
            Cmd::SkipTo { index, uri, .. } => (
                "playback.skip_to",
                json!({"index": index, "uri": uri}),
                // Replaces the "Skipping ahead…" message shown when the key was pressed.
                ts!("tui-playing-chosen"),
            ),
            Cmd::SeekMs(ms) => ("playback.seek", json!({"position_ms": ms}), ""),
            Cmd::VolumeSet(v) => ("playback.volume", json!({"volume": v}), ""),
            Cmd::VolumeDelta(d) => ("playback.volume", json!({"delta": d}), ""),
            Cmd::Shuffle(on) => ("playback.shuffle", json!({"enabled": on}), ""),
            Cmd::Repeat(m) => ("playback.repeat", json!({"mode": m}), ""),
            Cmd::AddToPlaylist { id, name, uri } => {
                let r = client
                    .mutate("playlist.add", json!({"id": id, "uris": [uri]}))
                    .await
                    .map(|_| t!("tui-playlist-added", name = name))
                    .map_err(|e| e.to_string());
                if tx.send(Msg::Done(r)).await.is_err() {
                    return;
                }
                continue;
            }
            Cmd::Sleep(choice) => {
                let (method, params) = sleep_request(choice);
                (method, params, "")
            }
            Cmd::QueueAdd(uri) => ("queue.add", json!({"uri": uri}), ts!("tui-queue-added")),
            Cmd::PlayTracks(uris, from) => (
                "playback.play_tracks",
                play_tracks_params(&uris, from),
                ts!("tui-playing-from-here"),
            ),
        };
        let r = client
            .mutate(method, params)
            .await
            .map(|_| ok_text.to_string())
            .map_err(|e| e.to_string());
        if tx.send(Msg::Done(r)).await.is_err() {
            return;
        }
    }
}

/// How long to wait before looking a second time at a row that is not the expected one.
const LOOK_AGAIN: Duration = Duration::from_secs(1);

/// Change a playlist.
async fn edit_playlist(client: &mut Client, edit: &Edit) -> Result<(), String> {
    let (method, params) = match edit {
        Edit::Move { id, uri, from, to } => {
            // Spotify takes positions, always of the latest version. If the playlist was changed elsewhere, another track
            // may be there now. A read just after a change can still answer the version before it, so look twice.
            if !is_at(client, id, uri, *from).await? {
                tokio::time::sleep(LOOK_AGAIN).await;
                if !is_at(client, id, uri, *from).await? {
                    return Err(ts!("tui-edit-changed-elsewhere").into());
                }
            }
            ("playlist.move", json!({"id": id, "from": from, "to": to}))
        }
        Edit::Remove { id, uri, .. } => ("playlist.remove", json!({"id": id, "uris": [uri]})),
    };
    let r = client.mutate(method, params).await;
    r.map(|_| ()).map_err(|e| e.to_string())
}

/// Whether the track `uri` is at this position of the playlist.
async fn is_at(client: &mut Client, id: &str, uri: &str, position: u32) -> Result<bool, String> {
    let params = json!({"id": id, "limit": 1, "offset": position});
    let v = client.read("playlist.items", params).await;
    let v = v.map_err(|e| e.to_string())?;
    Ok(v["items"][0]["uri"] == uri)
}

/// The request for a choice of the sleep timer.
fn sleep_request(choice: app::SleepChoice) -> (&'static str, Value) {
    match choice {
        app::SleepChoice::Minutes(n) => ("sleep.set", json!({"minutes": n})),
        app::SleepChoice::TrackEnd => ("sleep.set", json!({"track": true})),
        app::SleepChoice::Off => ("sleep.clear", json!({})),
    }
}

/// Reverse the favorite state and return the new state (whether it is a favorite).
async fn toggle_favorite(client: &mut Client, uri: &str) -> Result<bool, String> {
    let saved = is_saved(client, uri).await?;
    let method = if saved {
        "library.remove"
    } else {
        "library.save"
    };
    client
        .mutate(method, json!({"uris": [uri]}))
        .await
        .map_err(|e| e.to_string())?;
    Ok(!saved)
}

/// Restore the terminal (always run, even on a panic or an early exit).
/// Write raw bytes (escape sequences) to the terminal through the draw loop's own output, and flush.
fn write_to_terminal(terminal: &mut ratatui::DefaultTerminal, bytes: &str) {
    use std::io::Write as _;
    if bytes.is_empty() {
        return;
    }
    let out = terminal.backend_mut();
    let _ = out.write_all(bytes.as_bytes());
    let _ = out.flush();
}

struct TerminalGuard;
impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = crossterm::execute!(std::io::stdout(), crossterm::event::DisableBracketedPaste);
        ratatui::restore();
    }
}

/// Read `keys.conf` next to the language setting. `None` if the file does not exist.
fn load_keymap() -> Result<Option<keys::KeyMap>, String> {
    let Some(path) = cueferry_i18n::config_path().map(|p| p.with_file_name("keys.conf")) else {
        return Ok(None);
    };
    match std::fs::read_to_string(&path) {
        Ok(text) => keys::KeyMap::parse(&text).map(Some),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

/// How long quitting waits for a change of a playlist to be saved.
const SAVE_AT_END: Duration = Duration::from_secs(5);

/// Run the TUI. The return value is the exit code.
pub async fn run(socket: &Path, mini: bool) -> i32 {
    let mut terminal = ratatui::init();
    let _guard = TerminalGuard;
    // A paste arrives as one event, not as typed keys (a failure only means a terminal without it).
    let _ = crossterm::execute!(std::io::stdout(), crossterm::event::EnableBracketedPaste);
    let (tx, mut rx) = mpsc::channel::<Msg>(64);
    let sub = tokio::spawn(subscription_task(socket.to_path_buf(), tx.clone()));
    let (cmd_tx, cmd_rx) = mpsc::channel::<Cmd>(32);
    let mut worker = tokio::spawn(command_worker(socket.to_path_buf(), cmd_rx, tx.clone()));
    let mut events = EventStream::new();
    let mut tick = tokio::time::interval(Duration::from_millis(100));
    let mut app = App::new();
    app.mini = mini;
    // Read once: the same rule as the startup detection (set and not blank).
    app.lang_env_set = std::env::var("CUEFERRY_LANG").is_ok_and(|v| !v.trim().is_empty());
    app.high_contrast = high_contrast(std::env::var("CUEFERRY_CONTRAST").ok().as_deref());
    app.cover_enabled = cover::supports_kitty(&|k| std::env::var(k).ok());
    let mut painter = cover::Painter::default();
    app.start_on_home();
    match color::load() {
        Ok(s) => {
            app.scheme = s;
            app.custom_scheme = (!color::Scheme::ALL.contains(&s)).then_some(s);
        }
        Err(value) => {
            app.message = Some(Message::error(t!("tui-color-invalid", value = value)));
        }
    }
    match load_keymap() {
        Ok(Some(m)) => app.keymap = m,
        Ok(None) => {}
        Err(e) => app.message = Some(Message::error(t!("tui-keys-conf-invalid", e = e))),
    }

    let code = loop {
        app.now_ms = now_ms();
        if let Ok(size) = terminal.size() {
            app.term_size = (size.width, size.height);
        }
        if terminal.draw(|f| ui::draw(f, &app)).is_err() {
            break 1;
        }
        // The picture is written after the frame (never as part of it), and only when something changed.
        if app.cover_enabled {
            let bytes = painter.sync(app.cover_shown(), app.term_size);
            write_to_terminal(&mut terminal, &bytes);
        }
        tokio::select! {
            ev = events.next() => match ev {
                Some(Ok(Event::Key(k))) if k.kind == KeyEventKind::Press => {
                    // The input time is used to decide waiting, so set it to now.
                    app.now_ms = now_ms();
                    if let Some(cmd) = app.handle_key(k)
                        && dispatch(&mut app, cmd, socket, &tx, &cmd_tx)
                    {
                        break 0;
                    }
                }
                Some(Ok(Event::Paste(text))) => {
                    app.now_ms = now_ms();
                    app.on_paste(&text);
                }
                Some(Ok(Event::Resize(..))) => painter.invalidate(),
                Some(Ok(_)) => {}
                Some(Err(_)) | None => break 1,
            },
            Some(m) = rx.recv() => match m {
                Msg::State(v) => app.set_state(&v),
                Msg::Link(up) => {
                    app.link = if up { Link::Connected } else { Link::Disconnected };
                    if up && let Some(cmd) = app.on_link_up() {
                        dispatch(&mut app, cmd, socket, &tx, &cmd_tx);
                    }
                }
                Msg::Done(r) => app.on_command_done(r),
                Msg::Playlists(Ok(l), more) => app.on_playlists(l, more),
                Msg::Playlists(Err(e), _) => app.on_playlists_error(e),
                Msg::Home(r) => app.on_home(r),
                Msg::Devices(Ok(l)) => app.on_devices(l),
                Msg::Devices(Err(e)) => app.on_devices_error(e),
                Msg::PlaylistItems(token, name, r, more) => app.on_playlist_items(token, &name, r, more),
                Msg::More(token, r) => app.on_more(token, r),
                Msg::Edited(r) => {
                    if let Some(cmd) = app.on_edited(r) {
                        dispatch(&mut app, cmd, socket, &tx, &cmd_tx);
                    }
                }
                Msg::Reloaded(id, r, more) => app.on_reloaded(&id, r, more),
                Msg::Created(r) => app.on_created(r),
                Msg::BrowseItems(token, kind, name, r, more) => app.on_browse_items(token, kind, &name, r, more),
                Msg::Diagnosis(b) => app.on_diagnosis(b),
                Msg::Cover(c) => app.on_cover(c),
                Msg::Liked(uri, saved) => app.on_liked(&uri, saved),
                Msg::Search(id, Ok(found)) => {
                    if let Some(cmd) = app.on_search_kinds(id, found) {
                        dispatch(&mut app, cmd, socket, &tx, &cmd_tx);
                    }
                }
                Msg::Search(id, Err(e)) => app.on_search_error(id, e),
            },
            _ = tick.tick() => {}
        }
        // If the input has paused, send the search (incremental search).
        app.now_ms = now_ms();
        app.on_message_tick();
        if let Some(cmd) = app.on_tick() {
            dispatch(&mut app, cmd, socket, &tx, &cmd_tx);
        }
        if let Some(cmd) = app.on_edit_tick() {
            dispatch(&mut app, cmd, socket, &tx, &cmd_tx);
        }
        if let Some(cmd) = app.on_guide_tick() {
            dispatch(&mut app, cmd, socket, &tx, &cmd_tx);
        }
        if let Some(cmd) = app.on_cover_tick() {
            dispatch(&mut app, cmd, socket, &tx, &cmd_tx);
        }
    };
    // No picture may stay behind in the terminal.
    let bytes = painter.clear();
    write_to_terminal(&mut terminal, &bytes);
    sub.abort();
    // A row that was moved just before quitting is still saved.
    if let Some(cmd) = app.take_unsaved() {
        let _ = cmd_tx.try_send(cmd);
    }
    drop(cmd_tx);
    if app.saving() {
        let _ = tokio::time::timeout(SAVE_AT_END, &mut worker).await;
    }
    worker.abort();
    code
}

#[cfg(test)]
mod tests {
    /// A daemon that answers each request with the next of `answers`, and keeps the requests.
    async fn asked(answers: Vec<Value>, edit: Edit) -> (Result<(), String>, Vec<(String, Value)>) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s");
        let listener = tokio::net::UnixListener::bind(&path).unwrap();
        let server = tokio::spawn(async move {
            let mut conn = tokio::io::BufReader::new(listener.accept().await.unwrap().0);
            let mut seen = Vec::new();
            for answer in answers {
                let Ok(Some(line)) = cueferry_proto::read_frame(&mut conn).await else {
                    break;
                };
                let req = cueferry_proto::decode_request(&line).unwrap();
                seen.push((req.method, req.params));
                let reply = cueferry_proto::Response::ok(req.id, answer);
                let bytes = cueferry_proto::encode_line(&reply).unwrap();
                tokio::io::AsyncWriteExt::write_all(&mut conn, &bytes)
                    .await
                    .unwrap();
            }
            seen
        });
        let mut client = Client::new(path);
        let r = edit_playlist(&mut client, &edit).await;
        drop(client);
        (r, server.await.unwrap())
    }

    fn move_a() -> Edit {
        Edit::Move {
            id: "p1".into(),
            uri: "spotify:track:a".into(),
            from: 4,
            to: 7,
        }
    }

    fn at_row(name: &str) -> Value {
        json!({"total": 9, "items": [{"name": name, "uri": format!("spotify:track:{name}")}]})
    }

    #[tokio::test]
    async fn a_row_is_moved_only_if_the_track_is_still_there() {
        let (r, seen) = asked(vec![at_row("a"), json!({})], move_a()).await;
        assert_eq!(r, Ok(()));
        let look = json!({"id": "p1", "limit": 1, "offset": 4});
        let go = json!({"id": "p1", "from": 4, "to": 7});
        let want = [
            ("playlist.items".to_string(), look),
            ("playlist.move".to_string(), go),
        ];
        assert_eq!(seen, want);
        // Another track, or a row that cannot be read: looked at twice, and nothing is moved.
        let none = json!({"total": 9, "items": []});
        let (r, seen) = asked(vec![at_row("b"), none, json!({})], move_a()).await;
        assert!(r.unwrap_err().contains("changed elsewhere"));
        assert!(seen.len() == 2 && seen.iter().all(|(m, _)| m == "playlist.items"));
        // The first look can still see the list as it was before our own last change.
        let (r, seen) = asked(vec![at_row("b"), at_row("a"), json!({})], move_a()).await;
        assert_eq!((r, seen.len()), (Ok(()), 3));
    }

    #[test]
    fn each_choice_of_the_sleep_timer_is_one_request() {
        for (choice, want) in [
            (
                app::SleepChoice::Minutes(45),
                ("sleep.set", json!({"minutes": 45})),
            ),
            (
                app::SleepChoice::TrackEnd,
                ("sleep.set", json!({"track": true})),
            ),
            (app::SleepChoice::Off, ("sleep.clear", json!({}))),
        ] {
            assert_eq!(sleep_request(choice), want);
        }
    }

    #[tokio::test]
    async fn a_track_is_removed_by_its_uri() {
        let edit = Edit::Remove {
            id: "p1".into(),
            uri: "spotify:track:a".into(),
            name: "a".into(),
        };
        let (r, seen) = asked(vec![json!({})], edit).await;
        assert_eq!(r, Ok(()));
        let params = json!({"id": "p1", "uris": ["spotify:track:a"]});
        assert_eq!(seen, [("playlist.remove".to_string(), params)]);
    }

    #[tokio::test]
    async fn a_new_playlist_is_private() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s");
        let listener = tokio::net::UnixListener::bind(&path).unwrap();
        let (cmd_tx, cmd_rx) = mpsc::channel(4);
        let (tx, mut rx) = mpsc::channel(4);
        let worker = tokio::spawn(command_worker(path, cmd_rx, tx));
        cmd_tx
            .send(Cmd::CreatePlaylist("walk".into()))
            .await
            .unwrap();
        let mut conn = tokio::io::BufReader::new(listener.accept().await.unwrap().0);
        let line = cueferry_proto::read_frame(&mut conn).await.unwrap();
        let req = cueferry_proto::decode_request(&line.unwrap()).unwrap();
        assert_eq!(req.method, "playlist.create");
        assert_eq!(req.params, json!({"name": "walk", "public": false}));
        let made = json!({"id": "n1", "name": "walk", "uri": "spotify:playlist:n1"});
        let reply = cueferry_proto::encode_line(&cueferry_proto::Response::ok(req.id, made));
        tokio::io::AsyncWriteExt::write_all(&mut conn, &reply.unwrap())
            .await
            .unwrap();
        let Some(Msg::Created(Ok(p))) = rx.recv().await else {
            panic!("the playlist should be created");
        };
        assert_eq!((p.id.as_str(), p.name.as_str()), ("n1", "walk"));
        worker.abort();
    }

    #[test]
    fn a_row_keeps_the_length_when_the_daemon_sent_one() {
        let v = json!({"items": [
            {"name": "a", "uri": "spotify:track:1", "duration_ms": 61_000},
            {"name": "b", "uri": "spotify:track:2", "duration_ms": 0},
            {"name": "c", "uri": "spotify:track:3"}]});
        let lengths: Vec<_> = items_of(&v).iter().map(|i| i.duration_ms).collect();
        assert_eq!(lengths, [Some(61_000), None, None]);
    }

    #[test]
    fn only_high_asks_for_the_high_contrast_look() {
        assert!(high_contrast(Some("high")) && high_contrast(Some(" HIGH ")));
        assert!(!high_contrast(None) && !high_contrast(Some("")) && !high_contrast(Some("1")));
    }

    use super::*;
    use cueferry_i18n::Lang;
    use std::cell::RefCell;

    #[test]
    fn play_tracks_carries_the_list_and_the_row_only_when_there_is_one() {
        let uris = ["spotify:track:a".to_string()];
        let from = |position| {
            let list = "spotify:album:A".to_string();
            Some(app::ListStart { list, position })
        };
        assert_eq!(play_tracks_params(&uris, None), json!({"uris": uris}));
        assert_eq!(
            play_tracks_params(&uris, from(None)),
            json!({"uris": uris, "context": "spotify:album:A"})
        );
        assert_eq!(play_tracks_params(&uris, from(Some(4)))["position"], 4);
    }

    #[test]
    fn a_playlist_row_keeps_its_position() {
        let v = json!({"items": [{"name": "x", "uri": "spotify:track:a", "position": 7},
                                  {"name": "y", "uri": "spotify:track:b"}]});
        let at: Vec<_> = items_of(&v).iter().map(|i| i.position).collect();
        assert_eq!(at, [Some(7), None]);
    }

    #[test]
    fn language_switch_message_is_in_the_new_language_and_reports_the_save() {
        let saved = RefCell::new(None);
        let m = switch_language_with(
            Lang::EN,
            |l| {
                *saved.borrow_mut() = Some(l);
                Ok(())
            },
            false,
        );
        assert_eq!(*saved.borrow(), Some(Lang::EN));
        assert_eq!(m, "Language: English (saved)");
        let m = switch_language_with(Lang::JA, |_| Ok(()), false);
        assert_eq!(m, "言語: 日本語(保存しました)");
    }

    #[test]
    fn a_color_that_cannot_be_saved_is_told() {
        let green = color::Scheme::Green;
        assert_eq!(&*save_color_with(green, |_| Ok(())), "Color: Green (saved)");
        let m = save_color_with(green, |_| Err(std::io::Error::other("denied")));
        assert!(
            m.is_error() && m.contains("Green") && m.contains("denied"),
            "{}",
            &*m
        );
    }

    #[test]
    fn language_switch_warns_about_cueferry_lang_and_save_failures() {
        let m = switch_language_with(Lang::EN, |_| Ok(()), true);
        assert!(m.contains("CUEFERRY_LANG"), "{m}");
        assert!(m.starts_with("Language: English"), "{m}");
        let m = switch_language_with(Lang::JA, |_| Err(std::io::Error::other("denied")), false);
        assert!(
            m.contains("保存できませんでした") && m.contains("denied"),
            "{m}"
        );
    }
}

#[cfg(test)]
mod opener_tests {
    use super::*;

    const LONG: Duration = Duration::from_secs(5);

    #[test]
    fn a_program_that_cannot_start_is_a_failure() {
        assert!(!open_with("/nonexistent/opener", "u", None));
        assert!(!open_with("/nonexistent/opener", "u", Some(LONG)));
    }

    #[test]
    fn without_waiting_only_the_start_counts() {
        assert!(open_with("false", "u", None));
    }

    #[test]
    fn when_waiting_the_exit_status_counts() {
        assert!(open_with("true", "u", Some(LONG)));
        assert!(!open_with("false", "u", Some(LONG)));
    }

    #[test]
    fn a_program_that_does_not_finish_in_time_is_a_failure() {
        let started = std::time::Instant::now();
        // The "URL" is the argument of `sleep`.
        assert!(!open_with("sleep", "5", Some(Duration::from_millis(100))));
        assert!(started.elapsed() < Duration::from_secs(3));
    }
}

#[cfg(test)]
mod worker_tests {
    use super::*;

    /// What the worker would run for keys that were pressed while it was busy.
    async fn run_order(cmds: Vec<Cmd>) -> Vec<Cmd> {
        let (tx, mut rx) = mpsc::channel(32);
        for c in cmds {
            tx.try_send(c).unwrap();
        }
        drop(tx);
        let mut pending = VecDeque::new();
        let mut out = Vec::new();
        while let Some(c) = next_cmd(&mut rx, &mut pending).await {
            out.push(c);
        }
        out
    }

    #[tokio::test]
    async fn waiting_volume_and_seek_presses_become_one_request() {
        assert_eq!(
            run_order(vec![Cmd::VolumeDelta(1); 20]).await,
            [Cmd::VolumeDelta(20)]
        );
        assert_eq!(
            run_order(vec![Cmd::SeekMs(10), Cmd::SeekMs(20), Cmd::SeekMs(30)]).await,
            [Cmd::SeekMs(30)]
        );
        // The daemon refuses a change beyond 100.
        assert_eq!(
            run_order(vec![Cmd::VolumeDelta(-5); 30]).await,
            [Cmd::VolumeDelta(-100)]
        );
    }

    #[tokio::test]
    async fn the_order_of_different_operations_is_kept() {
        // Up then down is not merged: at 100% the sum would end somewhere else.
        let cmds = vec![
            Cmd::VolumeDelta(5),
            Cmd::VolumeDelta(-5),
            Cmd::SeekMs(10),
            Cmd::Next,
            Cmd::SeekMs(20),
            Cmd::Next,
            Cmd::Next,
        ];
        assert_eq!(run_order(cmds.clone()).await, cmds);
    }
}

#[cfg(test)]
mod page_tests {
    use super::*;
    use app::Kind;

    fn next(source: Source, from: Next, reply: Value) -> Option<Next> {
        next_page(&source, &from, &reply).map(|m| m.next().clone())
    }

    #[test]
    fn the_next_page_starts_after_what_was_asked_for_not_after_what_came() {
        // The daemon leaves out rows that cannot be read: 48 came, but 50 were asked for.
        let reply = json!({"items": vec![json!({}); 48], "total": 120});
        let list = Source::Playlist("P".into());
        assert_eq!(
            next(list.clone(), Next::Offset(0), reply.clone()),
            Some(Next::Offset(50))
        );
        assert_eq!(next(list, Next::Offset(100), reply), None);
    }

    #[test]
    fn the_albums_of_an_artist_come_ten_at_a_time() {
        // Spotify refuses more, and asking for more than comes would skip the rest.
        let source = Source::Browse(Browse::Artist, "A".into());
        let (method, params) = page_request(&source, &Next::Offset(10));
        assert_eq!(method, "artist.albums");
        assert_eq!(
            (&params["limit"], &params["offset"]),
            (&json!(10), &json!(10))
        );
        let reply = json!({"items": [{}], "total": 25});
        assert_eq!(
            next(source.clone(), Next::Offset(0), reply.clone()),
            Some(Next::Offset(10))
        );
        assert_eq!(next(source, Next::Offset(20), reply), None);
    }

    #[test]
    fn followed_artists_go_on_from_the_cursor() {
        let s = || Source::Browse(Browse::FollowedArtists, String::new());
        let reply = json!({"items": [{}], "total": 60, "after": "A1"});
        assert_eq!(
            next(s(), Next::Offset(0), reply),
            Some(Next::After("A1".into()))
        );
        let reply = json!({"items": [{}], "total": 60, "after": null});
        assert_eq!(next(s(), Next::After("A1".into()), reply), None);
    }

    #[test]
    fn a_search_goes_on_until_an_empty_page_or_spotifys_limit() {
        let s = || Source::Search {
            query: "x".into(),
            kind: Kind::Playlist,
        };
        let some = || json!({"items": [{}]});
        assert_eq!(next(s(), Next::Offset(0), some()), Some(Next::Offset(10)));
        assert_eq!(next(s(), Next::Offset(10), json!({"items": []})), None);
        assert_eq!(next(s(), Next::Offset(990), some()), None);
    }

    #[test]
    fn the_history_and_the_top_artists_have_one_page() {
        for kind in [Browse::Recent, Browse::TopArtists] {
            let reply = json!({"items": [{}], "total": 90});
            assert_eq!(
                next(Source::Browse(kind, String::new()), Next::Offset(0), reply),
                None
            );
        }
    }

    #[test]
    fn the_first_search_asks_for_every_kind_and_the_next_pages_for_one() {
        let kind = app::Kind::Album;
        let source = Source::Search {
            query: "x".into(),
            kind,
        };
        let (method, params) = page_request(&source, &Next::Offset(0));
        assert_eq!((method, &params["all"]), ("search", &json!(true)));
        let (_, params) = page_request(&source, &Next::Offset(10));
        assert_eq!((params.get("all"), &params["offset"]), (None, &json!(10)));

        let row = json!([{"name": "n", "uri": "spotify:track:1"}]);
        let v = json!({"kind": "album", "items": row,
                       "others": {"track": row, "playlist": []}});
        let got: Vec<_> = search_kinds_of("x", kind, &v)
            .into_iter()
            .map(|(k, items, more)| (k, items.len(), more.map(|m| m.next().clone())))
            .collect();
        let next = Some(Next::Offset(10));
        assert_eq!(
            got,
            [
                (app::Kind::Track, 1, next.clone()),
                (app::Kind::Album, 1, next),
                (app::Kind::Playlist, 0, None),
            ]
        );
    }
}
