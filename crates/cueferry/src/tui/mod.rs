//! The terminal TUI. One loop handles the subscription (`cueferryd`'s state), key input, and running commands.
//!
//! The subscription runs in its own task (so it is not interrupted in the middle of a read).

pub mod actions;
pub mod app;
pub mod cover;
pub mod keys;
pub mod message;
pub mod ui;

use app::{App, Cmd, Device, Item, Kind, Link, Playlist};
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
    Search(u64, Result<Vec<Item>, String>),
    Playlists(Result<Vec<Playlist>, String>),
    PlaylistItems(u64, String, Result<Vec<Item>, String>),
    /// An opened list (an album, an artist, or a list of yours): the token, the kind, the title, and the rows.
    BrowseItems(u64, app::Browse, String, Result<Vec<Item>, String>),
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
                        album: match (i["album"]["name"].as_str(), i["album"]["uri"].as_str()) {
                            (Some(n), Some(u)) => Some((n.to_string(), u.to_string())),
                            _ => None,
                        },
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Search only reads, so run it in its own task (so it does not make mutating calls wait).
fn spawn_search(socket: &Path, id: u64, query: String, kind: Kind, tx: mpsc::Sender<Msg>) {
    let socket = socket.to_path_buf();
    tokio::spawn(async move {
        let mut client = Client::new(socket);
        let r = client
            .read(
                "search",
                json!({"q": query, "kind": kind.as_str(), "limit": 10}),
            )
            .await
            .map(|v| items_of(&v))
            .map_err(|e| e.to_string());
        let _ = tx.send(Msg::Search(id, r)).await;
    });
}

/// Fetch the list of playlists (a read).
fn spawn_load_playlists(socket: &Path, tx: mpsc::Sender<Msg>) {
    let socket = socket.to_path_buf();
    tokio::spawn(async move {
        let r = Client::new(socket)
            .read("playlist.list", json!({"limit": 50}))
            .await
            .map(|v| {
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
            })
            .map_err(|e| e.to_string());
        let _ = tx.send(Msg::Playlists(r)).await;
    });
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

/// Fetch a playlist's contents (a read).
fn spawn_open_playlist(socket: &Path, token: u64, id: String, name: String, tx: mpsc::Sender<Msg>) {
    let socket = socket.to_path_buf();
    tokio::spawn(async move {
        let r = Client::new(socket)
            .read("playlist.items", json!({"id": id, "limit": 50}))
            .await
            .map(|v| items_of(&v))
            .map_err(|e| e.to_string());
        let _ = tx.send(Msg::PlaylistItems(token, name, r)).await;
    });
}

/// The title of an opened list: the name, with "(shown/total)" added when only the first page is shown.
fn browse_title(name: &str, shown: usize, total: Option<u64>) -> String {
    match total {
        Some(t) if t > shown as u64 => format!("{name} ({shown}/{t})"),
        _ => name.to_string(),
    }
}

/// Fetch an album's tracks or an artist's albums (a read).
fn spawn_open_browse(
    socket: &Path,
    token: u64,
    kind: app::Browse,
    id: String,
    name: String,
    tx: mpsc::Sender<Msg>,
) {
    let socket = socket.to_path_buf();
    tokio::spawn(async move {
        let method = match kind {
            app::Browse::Album => "album.tracks",
            app::Browse::Artist => "artist.albums",
            app::Browse::SavedTracks => "library.list",
            app::Browse::SavedAlbums => "library.albums",
            app::Browse::FollowedArtists => "library.artists",
            app::Browse::Recent => "history.recent",
            app::Browse::TopArtists => "top.artists",
        };
        let r = Client::new(socket)
            .read(method, json!({"id": id, "limit": 50}))
            .await
            .map(|v| (items_of(&v), v["total"].as_u64()))
            .map_err(|e| e.to_string());
        // A list longer than one page shows how many of how many (the first 50 only).
        let (r, name) = match r {
            Ok((items, total)) => {
                let name = browse_title(&name, items.len(), total);
                (Ok(items), name)
            }
            Err(e) => (Err(e), name),
        };
        let _ = tx.send(Msg::BrowseItems(token, kind, name, r)).await;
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
        Cmd::Search { id, query, kind } => spawn_search(socket, id, query, kind, tx.clone()),
        Cmd::LoadPlaylists => spawn_load_playlists(socket, tx.clone()),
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
            spawn_open_playlist(socket, token, id, name, tx.clone())
        }
        Cmd::OpenBrowse {
            token,
            kind,
            id,
            name,
        } => spawn_open_browse(socket, token, kind, id, name, tx.clone()),
        cmd => {
            // When the queue is full, ask the user to press again (do not silently drop it).
            if cmd_tx.try_send(cmd).is_err() {
                app.message = Some(Message::error(ts!("tui-busy").into()));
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
        let (method, params, ok_text): (&str, Value, &str) = match cmd {
            Cmd::Quit
            | Cmd::SetLang(_)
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
            | Cmd::OpenPlaylist { .. }
            | Cmd::OpenBrowse { .. } => {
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
            Cmd::QueueAdd(uri) => ("queue.add", json!({"uri": uri}), ts!("tui-queue-added")),
            Cmd::PlayTracks(uris) => (
                "playback.play_tracks",
                json!({"uris": uris}),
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

/// Run the TUI. The return value is the exit code.
pub async fn run(socket: &Path) -> i32 {
    let mut terminal = ratatui::init();
    let _guard = TerminalGuard;
    // A paste arrives as one event, not as typed keys (a failure only means a terminal without it).
    let _ = crossterm::execute!(std::io::stdout(), crossterm::event::EnableBracketedPaste);
    let (tx, mut rx) = mpsc::channel::<Msg>(64);
    let sub = tokio::spawn(subscription_task(socket.to_path_buf(), tx.clone()));
    let (cmd_tx, cmd_rx) = mpsc::channel::<Cmd>(32);
    let worker = tokio::spawn(command_worker(socket.to_path_buf(), cmd_rx, tx.clone()));
    let mut events = EventStream::new();
    let mut tick = tokio::time::interval(Duration::from_millis(100));
    let mut app = App::new();
    // Read once: the same rule as the startup detection (set and not blank).
    app.lang_env_set = std::env::var("CUEFERRY_LANG").is_ok_and(|v| !v.trim().is_empty());
    app.high_contrast = high_contrast(std::env::var("CUEFERRY_CONTRAST").ok().as_deref());
    app.cover_enabled = cover::supports_kitty(&|k| std::env::var(k).ok());
    let mut painter = cover::Painter::default();
    app.start_on_home();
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
                Msg::Playlists(Ok(l)) => app.on_playlists(l),
                Msg::Playlists(Err(e)) => app.on_playlists_error(e),
                Msg::Home(r) => app.on_home(r),
                Msg::Devices(Ok(l)) => app.on_devices(l),
                Msg::Devices(Err(e)) => app.on_devices_error(e),
                Msg::PlaylistItems(token, name, r) => app.on_playlist_items(token, &name, r),
                Msg::BrowseItems(token, kind, name, r) => app.on_browse_items(token, kind, &name, r),
                Msg::Diagnosis(b) => app.on_diagnosis(b),
                Msg::Cover(c) => app.on_cover(c),
                Msg::Liked(uri, saved) => app.on_liked(&uri, saved),
                Msg::Search(id, Ok(items)) => app.on_search_result(id, items),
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
    worker.abort();
    code
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_high_asks_for_the_high_contrast_look() {
        assert!(high_contrast(Some("high")) && high_contrast(Some(" HIGH ")));
        assert!(!high_contrast(None) && !high_contrast(Some("")) && !high_contrast(Some("1")));
    }

    #[test]
    fn a_browse_title_shows_how_much_of_a_long_list_is_visible() {
        assert_eq!(super::browse_title("Box", 50, Some(120)), "Box (50/120)");
        assert_eq!(super::browse_title("EP", 5, Some(5)), "EP");
        assert_eq!(super::browse_title("EP", 5, None), "EP");
    }

    use super::*;
    use cueferry_i18n::Lang;
    use std::cell::RefCell;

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
