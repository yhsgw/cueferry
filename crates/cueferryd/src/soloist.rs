//! A WebSocket client for Soloist (the playback backend). It builds the playback state from events.
//!
//! - The state is [`PlaybackState`]. It is updated per event, and delivered to the [`Hub`] when it changes.
//! - Commands are sent one at a time, and completion is judged by `command_result` or `error` (with a deadline).
//! - When disconnected, set the state to `connected: false` and reconnect at increasing intervals.
//! - The destination is `ws.addr` and `ws.port` in the data directory. It never connects to anything other than loopback.

use crate::hub::Hub;
use cueferry_i18n::{t, ts};
use futures_util::{SinkExt, StreamExt};
use serde::Serialize;
use serde_json::{Value, json};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinSet;
use tokio_tungstenite::tungstenite::Message;

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct TrackInfo {
    pub uri: String,
    pub name: String,
    pub artists: Vec<String>,
    pub album: Option<String>,
    pub duration_ms: u64,
    /// The album cover on Spotify's CDN, for the track that is playing only (not the queue).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cover_url: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct PlaybackState {
    /// Whether it is connected to the backend.
    pub connected: bool,
    pub logged_in: bool,
    /// Whether this backend is the active Connect device.
    pub is_active: bool,
    pub device_name: String,
    /// `playing` / `paused` / `buffering` and so on. Empty if not yet obtained.
    pub status: String,
    pub track: Option<TrackInfo>,
    /// The position (milliseconds) and its time (UNIX milliseconds). The display side interpolates the current position while playing.
    pub position_ms: u64,
    pub position_ts_ms: u64,
    pub speed: f64,
    pub volume: u8,
    pub shuffle: bool,
    pub repeat: String,
    pub queue: Vec<TrackInfo>,
}

/// The cover to show: the first valid one in the order large, default, xlarge, small, anything else.
/// (Soloist gives no pixel sizes; `large` is the 300 px image in its documentation.)
fn pick_cover(covers: &Value) -> Option<String> {
    let rank = |size: &str| match size {
        "large" => 0,
        "default" => 1,
        "xlarge" => 2,
        "small" => 3,
        _ => 4,
    };
    covers
        .as_array()?
        .iter()
        .filter_map(|c| Some((rank(c["size"].as_str().unwrap_or("")), c["url"].as_str()?)))
        .filter(|(_, url)| cueferry_proto::uri::valid_cover_url(url))
        .min_by_key(|(r, _)| *r)
        .map(|(_, url)| url.to_string())
}

/// A row of the queue. An entry that lacks a name (or a URI) still takes its place, with an empty one:
/// `playback.skip_to` counts rows, so dropping one would land on the wrong track.
fn queue_row(item: &Value) -> TrackInfo {
    parse_track_with(item, false).unwrap_or_else(|| TrackInfo {
        uri: item["uri"].as_str().unwrap_or_default().to_string(),
        name: String::new(),
        artists: Vec::new(),
        album: None,
        duration_ms: item["decorations"]["playback"]["duration_ms"]
            .as_u64()
            .unwrap_or(0),
        cover_url: None,
    })
}

fn parse_track(item: &Value) -> Option<TrackInfo> {
    parse_track_with(item, true)
}

/// `with_cover` is for the track that is playing; the queue does not carry covers.
fn parse_track_with(item: &Value, with_cover: bool) -> Option<TrackInfo> {
    let d = &item["decorations"];
    let artists = d["creators"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|c| c["entity"]["decorations"]["identity"]["name"].as_str())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    Some(TrackInfo {
        uri: item["uri"].as_str()?.to_string(),
        name: d["identity"]["name"].as_str()?.to_string(),
        artists,
        album: d["parent"]["entity"]["decorations"]["identity"]["name"]
            .as_str()
            .map(str::to_string),
        duration_ms: d["playback"]["duration_ms"].as_u64().unwrap_or(0),
        cover_url: if with_cover {
            pick_cover(&d["visual_identity"]["cover"])
        } else {
            None
        },
    })
}

impl PlaybackState {
    /// Apply an event. True only when the state changed. Unknown events are ignored.
    pub fn apply(&mut self, ev: &Value) -> bool {
        let before = self.clone();
        match ev["type"].as_str() {
            Some("auth_state") => {
                self.logged_in = ev["logged_in"].as_bool().unwrap_or(self.logged_in);
                self.is_active = ev["is_active"].as_bool().unwrap_or(self.is_active);
                if let Some(n) = ev["device_name"].as_str() {
                    self.device_name = n.to_string();
                }
            }
            // Sent when this device becomes (or stops being) the playback target. While paused it is the only
            // event that says so.
            Some("device_changed") => {
                self.is_active = ev["is_active"].as_bool().unwrap_or(self.is_active);
                if let Some(n) = ev["device_name"].as_str() {
                    self.device_name = n.to_string();
                }
            }
            Some("playback_state") => {
                if let Some(st) = ev["status"].as_str() {
                    self.status = st.to_string();
                }
                self.track = ev["item"]
                    .as_object()
                    .and_then(|_| parse_track(&ev["item"]));
                self.apply_position(&ev["position"]);
                if let Some(v) = ev["volume"].as_u64() {
                    self.volume = v.min(100) as u8;
                }
                self.is_active = ev["is_active"].as_bool().unwrap_or(self.is_active);
                self.apply_options(&ev["options"]);
            }
            Some("playback_changed") => {
                if let Some(st) = ev["status"].as_str() {
                    self.status = st.to_string();
                    // The speed used for position interpolation. The next `position_sync` overwrites it with the correct value.
                    self.speed = if st == "playing" { 1.0 } else { 0.0 };
                }
            }
            Some("position_sync") => self.apply_position(&ev["position"]),
            Some("options_changed") => self.apply_options(&ev["options"]),
            Some("volume_changed") => {
                if let Some(v) = ev["volume"].as_u64() {
                    self.volume = v.min(100) as u8;
                }
            }
            Some("track_changed") => {
                if let Some(t) = parse_track(&ev["item"]) {
                    self.track = Some(t);
                }
            }
            Some("queue_changed") => {
                self.queue = ev["upcoming"]
                    .as_array()
                    .map(|a| a.iter().map(|q| queue_row(&q["item"])).collect())
                    .unwrap_or_default();
            }
            _ => {}
        }
        *self != before
    }

    fn apply_position(&mut self, p: &Value) {
        if let Some(ms) = p["position_ms"].as_u64() {
            self.position_ms = ms;
        }
        if let Some(ts) = p["timestamp_ms"].as_u64() {
            self.position_ts_ms = ts;
        }
        if let Some(sp) = p["speed"].as_f64() {
            self.speed = sp;
        }
    }

    /// Apply a command the backend accepted. Soloist answers `set_shuffle` and `set_repeat_*` with `command_result`
    /// only and sends no `options_changed`, so the accepted value is taken as the new state. A later
    /// `options_changed` or `playback_state` still overwrites it.
    fn apply_accepted(&mut self, command: &Value) {
        let on = command["enabled"].as_bool();
        match (command["command"].as_str(), on) {
            (Some("set_shuffle"), Some(on)) => self.shuffle = on,
            (Some("set_repeat_context"), Some(on)) => self.set_repeat("context", on),
            (Some("set_repeat_track"), Some(on)) => self.set_repeat("track", on),
            _ => {}
        }
    }

    fn set_repeat(&mut self, mode: &str, on: bool) {
        if on {
            self.repeat = mode.to_string();
        } else if self.repeat == mode {
            self.repeat = "off".to_string();
        }
    }

    fn apply_options(&mut self, o: &Value) {
        if let Some(b) = o["shuffle"].as_bool() {
            self.shuffle = b;
        }
        if let Some(r) = o["repeat"].as_str() {
            self.repeat = r.to_string();
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandError {
    /// Not connected to the backend. Nothing was sent.
    NotConnected,
    /// The backend refused it (an unknown command, wrong arguments, and so on).
    Rejected(String),
    /// After sending, no response came in time. Unknown whether it ran.
    Timeout,
    /// After sending, the connection dropped. Unknown whether it ran.
    Lost,
    /// The wait for the previous command dragged on and the deadline passed before its turn. It was not sent (not executed).
    Busy,
}

impl std::fmt::Display for CommandError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotConnected => {
                write!(f, "{}", ts!("backend-not-connected"))
            }
            Self::Rejected(m) => {
                write!(f, "{}", t!("backend-rejected", message = m))
            }
            Self::Timeout => write!(f, "{}", ts!("backend-no-response")),
            Self::Lost => write!(f, "{}", ts!("backend-connection-lost")),
            Self::Busy => write!(f, "{}", ts!("backend-busy")),
        }
    }
}

impl std::error::Error for CommandError {}

struct CommandRequest {
    message: String,
    /// The command name used to match the response (`command_result` returns the name).
    command: String,
    /// Past this time, do not send (the caller has already given up).
    deadline: tokio::time::Instant,
    reply: oneshot::Sender<Result<(), CommandError>>,
}

#[derive(Clone)]
pub struct SoloistHandle {
    tx: mpsc::Sender<CommandRequest>,
    reply_timeout: Duration,
}

/// The deadline for waiting for a command's response.
const REPLY_TIMEOUT: Duration = Duration::from_secs(5);

impl SoloistHandle {
    /// Send a command and wait for completion. The fields of the `params` object are added to the command.
    pub async fn command(&self, command: &str, params: Value) -> Result<(), CommandError> {
        let mut msg = json!({"type": "command", "command": command});
        if let (Some(m), Some(p)) = (msg.as_object_mut(), params.as_object()) {
            for (k, v) in p {
                m.entry(k.clone()).or_insert(v.clone());
            }
        }
        let (reply, rx) = oneshot::channel();
        // The overall deadline, including time in line. A command past it is not sent.
        let deadline = tokio::time::Instant::now() + self.reply_timeout * 2;
        let req = CommandRequest {
            message: msg.to_string(),
            command: command.to_string(),
            deadline,
            reply,
        };
        let work = async {
            self.tx
                .send(req)
                .await
                .map_err(|_| CommandError::NotConnected)?;
            match rx.await {
                Ok(r) => r,
                Err(_) => Err(CommandError::Lost),
            }
        };
        match tokio::time::timeout_at(deadline, work).await {
            Ok(r) => r,
            // Unknown whether it was sent (if it ended while waiting in line, it was actually not sent).
            Err(_) => Err(CommandError::Timeout),
        }
    }
}

/// Start managing the backend. When all handles are dropped, the task ends.
pub fn spawn(data_dir: PathBuf, hub: Arc<Hub>) -> SoloistHandle {
    spawn_with(data_dir, hub, REPLY_TIMEOUT)
}

/// Start with a given response deadline (for tests).
pub fn spawn_with(data_dir: PathBuf, hub: Arc<Hub>, reply_timeout: Duration) -> SoloistHandle {
    let (tx, rx) = mpsc::channel(16);
    tokio::spawn(run(data_dir, hub, rx, reply_timeout));
    SoloistHandle { tx, reply_timeout }
}

type Ws =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn connect(data_dir: &Path) -> Result<Ws, String> {
    let addr = tokio::fs::read_to_string(data_dir.join("ws.addr"))
        .await
        .map_err(|e| e.to_string())?;
    let port = tokio::fs::read_to_string(data_dir.join("ws.port"))
        .await
        .map_err(|e| e.to_string())?;
    let ip: IpAddr = addr
        .trim()
        .parse()
        .map_err(|_| ts!("backend-ws-addr-invalid").to_string())?;
    // A WebSocket without authentication, so it never connects to anything other than loopback.
    if !ip.is_loopback() {
        return Err(ts!("backend-ws-addr-not-loopback").into());
    }
    let port: u16 = port
        .trim()
        .parse()
        .map_err(|_| ts!("backend-ws-port-invalid").to_string())?;
    let url = format!("ws://{}", std::net::SocketAddr::new(ip, port));
    match tokio::time::timeout(
        Duration::from_secs(3),
        tokio_tungstenite::connect_async(url),
    )
    .await
    {
        Ok(Ok((ws, _))) => Ok(ws),
        Ok(Err(e)) => Err(e.to_string()),
        Err(_) => Err(ts!("backend-connect-timeout").into()),
    }
}

fn publish(hub: &Hub, state: &PlaybackState) {
    if let Ok(v) = serde_json::to_value(state) {
        hub.publish(v);
    }
}

/// A `queue_changed` broadcast holds at most this many upcoming entries.
const BROADCAST_ROWS: usize = 10;
/// How long a queue fetch may take, from connecting to the answer.
const FETCH_TIMEOUT: Duration = Duration::from_secs(1);

fn upcoming_len(ev: &Value) -> usize {
    ev["upcoming"].as_array().map_or(0, Vec::len)
}

/// Apply a capped event at once. Rows an earlier fetch found past it stay listed (so the list does not shrink
/// and grow again) but lose their URI, so that `playback.skip_to` cannot choose one until they are fetched anew.
fn apply_capped(state: &mut PlaybackState, ev: &Value) -> bool {
    let before = state.queue.clone();
    state.apply(ev);
    state
        .queue
        .extend(before.iter().skip(BROADCAST_ROWS).map(|t| TrackInfo {
            uri: String::new(),
            ..t.clone()
        }));
    state.queue != before
}

/// Ask for as many queue rows as `playback.skip_to` can choose from (a `queue_changed` event, or `None`).
///
/// It uses its own short-lived connection: `get_queue` has no `command_result`, and an `error` does not say
/// which request it answers, so on the command connection it could fail an unrelated command.
async fn fetch_queue(data_dir: PathBuf) -> Option<Value> {
    let deadline = tokio::time::Instant::now() + FETCH_TIMEOUT;
    let mut ws = tokio::time::timeout_at(deadline, connect(&data_dir))
        .await
        .ok()?
        .ok()?;
    let request = json!({"type": "command", "command": "get_queue", "limit": cueferry_proto::SKIP_TO_MAX_ROWS});
    ws.send(Message::text(request.to_string())).await.ok()?;
    // A broadcast can arrive here too. One of any other length than the cap holds the whole queue; one of
    // exactly that length may be cut short, so keep waiting for a longer one until the deadline.
    let mut capped = None;
    while let Ok(Some(Ok(msg))) = tokio::time::timeout_at(deadline, ws.next()).await {
        let Some(ev) = msg
            .to_text()
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(t).ok())
        else {
            continue;
        };
        match ev["type"].as_str() {
            Some("queue_changed") if upcoming_len(&ev) != BROADCAST_ROWS => return Some(ev),
            Some("queue_changed") => capped = Some(ev),
            Some("error") => break,
            _ => {}
        }
    }
    capped
}

enum SessionEnd {
    Disconnected,
    HandleDropped,
}

async fn run(
    data_dir: PathBuf,
    hub: Arc<Hub>,
    mut rx: mpsc::Receiver<CommandRequest>,
    reply_timeout: Duration,
) {
    let mut state = PlaybackState::default();
    publish(&hub, &state);
    let mut backoff = Duration::from_millis(200);
    loop {
        match connect(&data_dir).await {
            Ok(ws) => {
                state = PlaybackState {
                    connected: true,
                    ..PlaybackState::default()
                };
                publish(&hub, &state);
                let started = tokio::time::Instant::now();
                if let SessionEnd::HandleDropped =
                    session(ws, &data_dir, &mut state, &hub, &mut rx, reply_timeout).await
                {
                    return;
                }
                // Reset the wait only after a connection that lasted long enough (to prevent hammering a peer that drops right after connecting).
                if started.elapsed() >= Duration::from_secs(5) {
                    backoff = Duration::from_millis(200);
                }
                state = PlaybackState::default();
                publish(&hub, &state);
            }
            Err(_) => {
                if state.connected {
                    state = PlaybackState::default();
                    publish(&hub, &state);
                }
            }
        }
        // Wait before reconnecting. Commands that arrive meanwhile fail immediately.
        let wake = tokio::time::sleep(backoff);
        tokio::pin!(wake);
        loop {
            tokio::select! {
                _ = &mut wake => break,
                req = rx.recv() => match req {
                    None => return,
                    Some(r) => { let _ = r.reply.send(Err(CommandError::NotConnected)); }
                },
            }
        }
        backoff = (backoff * 2).min(Duration::from_secs(5));
    }
}

async fn session(
    ws: Ws,
    data_dir: &Path,
    state: &mut PlaybackState,
    hub: &Hub,
    rx: &mut mpsc::Receiver<CommandRequest>,
    reply_timeout: Duration,
) -> SessionEnd {
    let (mut sink, mut stream) = ws.split();
    // The commands awaiting a response (sent one at a time).
    struct Pending {
        reply: oneshot::Sender<Result<(), CommandError>>,
        command: String,
        /// What was sent, to apply it to the state once accepted.
        sent: Value,
        deadline: tokio::time::Instant,
    }
    let mut pending: Option<Pending> = None;
    // The running queue fetch (at most one; dropped with the session).
    let mut fetch: JoinSet<Option<Value>> = JoinSet::new();
    // The latest capped queue event, applied again on its own if the fetch fails.
    let mut held: Option<Value> = None;
    // The queue changed again while it was being fetched.
    let mut stale = false;
    // The queue is not sent on connect, so it is fetched once after the first playback state.
    let mut fetched_once = false;
    loop {
        let deadline = pending
            .as_ref()
            .map(|p| p.deadline)
            .unwrap_or_else(|| tokio::time::Instant::now() + Duration::from_secs(3600));
        tokio::select! {
            msg = stream.next() => {
                let Some(Ok(msg)) = msg else {
                    if let Some(p) = pending.take() { let _ = p.reply.send(Err(CommandError::Lost)); }
                    return SessionEnd::Disconnected;
                };
                match &msg {
                    Message::Close(_) => {
                        if let Some(p) = pending.take() { let _ = p.reply.send(Err(CommandError::Lost)); }
                        return SessionEnd::Disconnected;
                    }
                    // The split write half does not send a Pong automatically. Return it explicitly.
                    Message::Ping(payload) => {
                        if sink.send(Message::Pong(payload.clone())).await.is_err() {
                            if let Some(p) = pending.take() { let _ = p.reply.send(Err(CommandError::Lost)); }
                            return SessionEnd::Disconnected;
                        }
                        continue;
                    }
                    _ => {}
                }
                let Ok(text) = msg.to_text() else { continue };
                let Ok(ev) = serde_json::from_str::<Value>(text) else { continue };
                match ev["type"].as_str() {
                    // Match a result only to a wait whose name matches.
                    Some("command_result") => {
                        let before = state.clone();
                        if pending.as_ref().is_some_and(|p| ev["command"].as_str() == Some(p.command.as_str()))
                            && let Some(p) = pending.take()
                        {
                            let _ = p.reply.send(Ok(()));
                            state.apply_accepted(&p.sent);
                            if *state != before { publish(hub, state); }
                        }
                    }
                    Some("error") => {
                        if let Some(p) = pending.take() {
                            let m = ev["message"].as_str().unwrap_or("").chars().take(200).collect();
                            let _ = p.reply.send(Err(CommandError::Rejected(m)));
                        }
                    }
                    Some("queue_changed") if upcoming_len(&ev) == BROADCAST_ROWS => {
                        if apply_capped(state, &ev) { publish(hub, state); }
                        held = Some(ev);
                        if fetch.is_empty() {
                            fetch.spawn(fetch_queue(data_dir.to_path_buf()));
                        } else {
                            stale = true;
                        }
                    }
                    kind => {
                        if kind == Some("queue_changed") {
                            // The whole queue: whatever is being fetched is older.
                            (fetch, held, stale) = (JoinSet::new(), None, false);
                        } else if kind == Some("playback_state") && !fetched_once {
                            fetched_once = true;
                            if fetch.is_empty() {
                                fetch.spawn(fetch_queue(data_dir.to_path_buf()));
                            }
                        }
                        if state.apply(&ev) { publish(hub, state); }
                    }
                }
            }
            Some(result) = fetch.join_next() => {
                if stale {
                    stale = false;
                    fetch.spawn(fetch_queue(data_dir.to_path_buf()));
                } else if let Some(ev) = result.ok().flatten().or(held.take())
                    && state.apply(&ev)
                {
                    publish(hub, state);
                }
            }
            req = rx.recv(), if pending.is_none() => {
                let Some(req) = req else { return SessionEnd::HandleDropped };
                // Ones the caller gave up on (or whose deadline passed) while waiting in line are not sent.
                if req.reply.is_closed() || tokio::time::Instant::now() >= req.deadline {
                    let _ = req.reply.send(Err(CommandError::Busy));
                    continue;
                }
                let sent = serde_json::from_str(&req.message).unwrap_or_default();
                if sink.send(Message::text(req.message)).await.is_err() {
                    let _ = req.reply.send(Err(CommandError::Lost));
                    return SessionEnd::Disconnected;
                }
                pending = Some(Pending {
                    sent,
                    reply: req.reply,
                    command: req.command,
                    deadline: tokio::time::Instant::now() + reply_timeout,
                });
            }
            _ = tokio::time::sleep_until(deadline), if pending.is_some() => {
                // No response. Cut the connection and start over, so a late response is not mistaken for the next command's result.
                if let Some(p) = pending.take() { let _ = p.reply.send(Err(CommandError::Timeout)); }
                return SessionEnd::Disconnected;
            }
        }
    }
}

#[cfg(test)]
mod tests;
