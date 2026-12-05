//! A WebSocket client for Soloist (the playback backend). It builds the playback state from events.
//!
//! - The state is [`PlaybackState`]. It is updated per event, and delivered to the [`Hub`] when it changes.
//! - Commands are sent one at a time, and completion is judged by `command_result` or `error` (with a deadline).
//! - When disconnected, set the state to `connected: false` and reconnect at increasing intervals.
//! - The destination is `ws.addr` and `ws.port` in the data directory. It never connects to anything other than loopback.

use crate::hub::Hub;
use cueferry_i18n::tr;
use futures_util::{SinkExt, StreamExt};
use serde::Serialize;
use serde_json::{Value, json};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message;

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct TrackInfo {
    pub uri: String,
    pub name: String,
    pub artists: Vec<String>,
    pub album: Option<String>,
    pub duration_ms: u64,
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

fn parse_track(item: &Value) -> Option<TrackInfo> {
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
                    .map(|a| a.iter().filter_map(|q| parse_track(&q["item"])).collect())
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
            Self::NotConnected => write!(
                f,
                "{}",
                tr(
                    "再生バックエンド(Soloist)に接続していません",
                    "Not connected to the playback backend (Soloist)"
                )
            ),
            Self::Rejected(m) => write!(
                f,
                "{}",
                tr!(
                    "再生バックエンドが拒否しました: {m}",
                    "The playback backend rejected the command: {m}"
                )
            ),
            Self::Timeout => write!(
                f,
                "{}",
                tr(
                    "再生バックエンドからの応答がありません(実行された可能性があります)",
                    "No response from the playback backend (the command may have been executed)"
                )
            ),
            Self::Lost => write!(
                f,
                "{}",
                tr(
                    "再生バックエンドとの接続が切れました(実行された可能性があります)",
                    "Lost the connection to the playback backend (the command may have been executed)"
                )
            ),
            Self::Busy => write!(
                f,
                "{}",
                tr(
                    "再生バックエンドが前の操作で混み合っています(実行していません)",
                    "The playback backend is busy with a previous operation (not executed)"
                )
            ),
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
        .map_err(|_| tr("ws.addr が不正です", "ws.addr is invalid").to_string())?;
    // A WebSocket without authentication, so it never connects to anything other than loopback.
    if !ip.is_loopback() {
        return Err(tr(
            "ws.addr がループバックではありません",
            "ws.addr is not a loopback address",
        )
        .into());
    }
    let port: u16 = port
        .trim()
        .parse()
        .map_err(|_| tr("ws.port が不正です", "ws.port is invalid").to_string())?;
    let url = format!("ws://{}", std::net::SocketAddr::new(ip, port));
    match tokio::time::timeout(
        Duration::from_secs(3),
        tokio_tungstenite::connect_async(url),
    )
    .await
    {
        Ok(Ok((ws, _))) => Ok(ws),
        Ok(Err(e)) => Err(e.to_string()),
        Err(_) => Err(tr("接続がタイムアウトしました", "The connection timed out").into()),
    }
}

fn publish(hub: &Hub, state: &PlaybackState) {
    if let Ok(v) = serde_json::to_value(state) {
        hub.publish(v);
    }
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
                    session(ws, &mut state, &hub, &mut rx, reply_timeout).await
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
        deadline: tokio::time::Instant,
    }
    let mut pending: Option<Pending> = None;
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
                        if pending.as_ref().is_some_and(|p| ev["command"].as_str() == Some(p.command.as_str()))
                            && let Some(p) = pending.take()
                        {
                            let _ = p.reply.send(Ok(()));
                        }
                    }
                    Some("error") => {
                        if let Some(p) = pending.take() {
                            let m = ev["message"].as_str().unwrap_or("").chars().take(200).collect();
                            let _ = p.reply.send(Err(CommandError::Rejected(m)));
                        }
                    }
                    _ => {
                        if state.apply(&ev) { publish(hub, state); }
                    }
                }
            }
            req = rx.recv(), if pending.is_none() => {
                let Some(req) = req else { return SessionEnd::HandleDropped };
                // Ones the caller gave up on (or whose deadline passed) while waiting in line are not sent.
                if req.reply.is_closed() || tokio::time::Instant::now() >= req.deadline {
                    let _ = req.reply.send(Err(CommandError::Busy));
                    continue;
                }
                if sink.send(Message::text(req.message)).await.is_err() {
                    let _ = req.reply.send(Err(CommandError::Lost));
                    return SessionEnd::Disconnected;
                }
                pending = Some(Pending {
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
mod tests {
    use super::*;
    use crate::hub::Hub;
    use futures_util::{SinkExt, StreamExt};
    use serde_json::{Value, json};
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::net::TcpListener;
    use tokio_tungstenite::tungstenite::Message;

    // ---- reducer ----

    fn item(name: &str, uri: &str, artists: &[&str], album: &str, dur: u64) -> Value {
        json!({
            "uri": uri, "entity_type": "track",
            "decorations": {
                "identity": {"name": name},
                "parent": {"entity": {"uri": "spotify:album:1", "entity_type": "album",
                           "decorations": {"identity": {"name": album}}}},
                "creators": artists.iter().map(|a| json!({"entity": {
                    "uri": "spotify:artist:1", "entity_type": "artist",
                    "decorations": {"identity": {"name": a}}}})).collect::<Vec<_>>(),
                "playback": {"duration_ms": dur, "content_ratings": []}
            }
        })
    }

    fn snapshot() -> Value {
        json!({
            "type": "playback_state", "status": "paused",
            "item": item("date of rebirth", "spotify:track:4L", &["Origa"], "OST", 277881),
            "context": {"uri": "spotify:playlist:1"},
            "position": {"position_ms": 44535, "timestamp_ms": 1000, "speed": 0},
            "volume": 40, "is_active": true,
            "options": {"shuffle": false, "repeat": "off", "playback_speed": 1},
            "available_actions": {"play": {}}
        })
    }

    #[test]
    fn full_snapshot_fills_every_field() {
        let mut s = PlaybackState::default();
        assert!(s.apply(&snapshot()));
        let t = s.track.as_ref().unwrap();
        assert_eq!(t.name, "date of rebirth");
        assert_eq!(t.artists, vec!["Origa"]);
        assert_eq!(t.album.as_deref(), Some("OST"));
        assert_eq!(t.duration_ms, 277881);
        assert_eq!(t.uri, "spotify:track:4L");
        assert_eq!(s.status, "paused");
        assert_eq!((s.position_ms, s.position_ts_ms), (44535, 1000));
        assert_eq!(s.volume, 40);
        assert!(s.is_active);
        assert!(!s.shuffle);
        assert_eq!(s.repeat, "off");
    }

    #[test]
    fn incremental_events_update_only_their_fields() {
        let mut s = PlaybackState::default();
        s.apply(&snapshot());
        assert!(s.apply(&json!({"type": "playback_changed", "status": "playing"})));
        assert_eq!(s.status, "playing");
        assert!(s.apply(&json!({"type": "volume_changed", "volume": 25})));
        assert_eq!(s.volume, 25);
        assert!(s.apply(&json!({"type": "options_changed",
            "options": {"shuffle": true, "repeat": "context"}})));
        assert!(s.shuffle);
        assert_eq!(s.repeat, "context");
        assert!(s.apply(&json!({"type": "position_sync",
            "position": {"position_ms": 5000, "timestamp_ms": 2000, "speed": 1}})));
        assert_eq!((s.position_ms, s.position_ts_ms), (5000, 2000));
        assert!((s.speed - 1.0).abs() < f64::EPSILON);
        assert!(s.apply(&json!({"type": "track_changed",
            "item": item("rise", "spotify:track:2U", &["Origa", "B"], "OST2", 328000)})));
        let t = s.track.as_ref().unwrap();
        assert_eq!((t.name.as_str(), t.artists.len()), ("rise", 2));
        assert_eq!(s.volume, 25, "other fields do not change");
    }

    #[test]
    fn queue_changed_keeps_upcoming_items_only() {
        let mut s = PlaybackState::default();
        let ev = json!({"type": "queue_changed", "previous": [{"item": item("old", "spotify:track:0", &[], "", 1)}],
        "upcoming": [
            {"uid": "q0", "source": "queue", "item": item("rise", "spotify:track:2U", &["Origa"], "A", 1)},
            {"uid": "q1", "source": "context"}
        ]});
        assert!(s.apply(&ev));
        assert_eq!(s.queue.len(), 1, "an entry without an item is skipped");
        assert_eq!(s.queue[0].name, "rise");
        assert_eq!(s.queue[0].artists, vec!["Origa"]);
    }

    #[test]
    fn auth_state_sets_device_info() {
        let mut s = PlaybackState::default();
        assert!(s.apply(&json!({"type": "auth_state", "logged_in": true,
            "is_active": false, "device_name": "cueferry-soloist"})));
        assert!(s.logged_in);
        assert!(!s.is_active);
        assert_eq!(s.device_name, "cueferry-soloist");
    }

    #[test]
    fn device_changed_updates_whether_this_device_is_active() {
        let mut s = PlaybackState::default();
        s.apply(&json!({"type": "auth_state", "logged_in": true,
            "is_active": false, "device_name": "cueferry-soloist"}));
        assert!(s.apply(&json!({"type": "device_changed",
            "is_active": true, "device_name": "cueferry-soloist"})));
        assert!(s.is_active);
        // Playback moved to another device while paused: no other event says so.
        assert!(s.apply(&json!({"type": "device_changed",
            "is_active": false, "device_name": "cueferry-soloist"})));
        assert!(!s.is_active);
        assert_eq!(s.device_name, "cueferry-soloist");
        // The same event again changes nothing.
        assert!(!s.apply(&json!({"type": "device_changed",
            "is_active": false, "device_name": "cueferry-soloist"})));
    }

    #[test]
    fn unknown_malformed_and_no_op_events_report_no_change() {
        let mut s = PlaybackState::default();
        assert!(!s.apply(&json!({"type": "command_result", "command": "play"})));
        assert!(!s.apply(&json!({"type": "something_new", "x": 1})));
        assert!(!s.apply(&json!({"no_type": true})));
        assert!(!s.apply(&json!({"type": "volume_changed"})));
        s.apply(&json!({"type": "volume_changed", "volume": 10}));
        assert!(
            !s.apply(&json!({"type": "volume_changed", "volume": 10})),
            "同じ値は変更なし"
        );
    }

    #[test]
    fn a_snapshot_with_missing_optional_fields_does_not_panic() {
        let mut s = PlaybackState::default();
        assert!(s.apply(&json!({"type": "playback_state", "status": "paused"})));
        assert!(s.track.is_none());
    }

    // ---- Connection ----

    /// A fake Soloist. When it accepts a connection it sends a snapshot and replies to commands.
    async fn fake_soloist(
        reply: impl Fn(&str) -> Value + Send + Sync + 'static,
    ) -> (
        tempfile::TempDir,
        tokio::task::JoinHandle<()>,
        Arc<std::sync::Mutex<Vec<String>>>,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        std::fs::write(dir.path().join("ws.addr"), "127.0.0.1").unwrap();
        std::fs::write(dir.path().join("ws.port"), addr.port().to_string()).unwrap();
        let received = Arc::new(std::sync::Mutex::new(Vec::new()));
        let rec = received.clone();
        let task = tokio::spawn(async move {
            loop {
                let (s, _) = l.accept().await.unwrap();
                let mut ws = tokio_tungstenite::accept_async(s).await.unwrap();
                ws.send(Message::text(
                    json!({"type": "auth_state", "logged_in": true,
                    "is_active": true, "device_name": "cueferry-soloist"})
                    .to_string(),
                ))
                .await
                .unwrap();
                ws.send(Message::text(snapshot().to_string()))
                    .await
                    .unwrap();
                while let Some(Ok(m)) = ws.next().await {
                    if let Ok(t) = m.to_text() {
                        rec.lock().unwrap().push(t.to_string());
                        let v: Value = serde_json::from_str(t).unwrap();
                        let cmd = v["command"].as_str().unwrap_or("").to_string();
                        ws.send(Message::text(reply(&cmd).to_string()))
                            .await
                            .unwrap();
                    }
                }
            }
        });
        (dir, task, received)
    }

    async fn wait_until(hub: &Hub, pred: impl Fn(&Value) -> bool) -> Value {
        for _ in 0..100 {
            let (_, _, v) = hub.snapshot();
            if pred(&v) {
                return v;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
        panic!("the condition was not met: {:?}", hub.snapshot().2);
    }

    #[tokio::test]
    async fn connects_publishes_state_and_sends_commands() {
        let (dir, task, received) =
            fake_soloist(|c| json!({"type": "command_result", "command": c})).await;
        let hub = Arc::new(Hub::new(1, json!({}), 16));
        let handle = spawn(dir.path().to_path_buf(), hub.clone());
        let v = wait_until(&hub, |v| {
            v["connected"] == true && v["track"]["name"] == "date of rebirth"
        })
        .await;
        assert_eq!(v["volume"], 40);
        handle.command("pause", json!({})).await.unwrap();
        handle
            .command("set_volume", json!({"volume": 55}))
            .await
            .unwrap();
        let got = received.lock().unwrap().clone();
        let first: Value = serde_json::from_str(&got[0]).unwrap();
        assert_eq!(first, json!({"type": "command", "command": "pause"}));
        let second: Value = serde_json::from_str(&got[1]).unwrap();
        assert_eq!(second["volume"], 55);
        assert_eq!(second["command"], "set_volume");
        task.abort();
    }

    #[tokio::test]
    async fn an_error_reply_is_returned_to_the_caller() {
        let (dir, task, _) =
            fake_soloist(|_| json!({"type": "error", "message": "unknown command: x"})).await;
        let hub = Arc::new(Hub::new(1, json!({}), 16));
        let handle = spawn(dir.path().to_path_buf(), hub.clone());
        wait_until(&hub, |v| v["connected"] == true).await;
        let e = handle.command("x", json!({})).await.unwrap_err();
        assert!(matches!(e, CommandError::Rejected(m) if m.contains("unknown command")));
        task.abort();
    }

    #[tokio::test]
    async fn commands_fail_fast_when_the_backend_is_not_running() {
        let dir = tempfile::tempdir().unwrap(); // no ws.port
        let hub = Arc::new(Hub::new(1, json!({}), 16));
        let handle = spawn(dir.path().to_path_buf(), hub.clone());
        let started = std::time::Instant::now();
        let e = handle.command("pause", json!({})).await.unwrap_err();
        assert_eq!(e, CommandError::NotConnected);
        assert!(started.elapsed() < Duration::from_secs(2));
        assert_eq!(hub.snapshot().2["connected"], false);
    }

    #[tokio::test]
    async fn reconnects_after_the_backend_goes_away_and_comes_back() {
        let (dir, task, _) =
            fake_soloist(|c| json!({"type": "command_result", "command": c})).await;
        let hub = Arc::new(Hub::new(1, json!({}), 16));
        let handle = spawn(dir.path().to_path_buf(), hub.clone());
        wait_until(&hub, |v| v["connected"] == true).await;
        task.abort(); // the backend goes down
        wait_until(&hub, |v| v["connected"] == false).await;
        // Restart in the same place (the port may differ, so rewrite the file).
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        std::fs::write(
            dir.path().join("ws.port"),
            l.local_addr().unwrap().port().to_string(),
        )
        .unwrap();
        let t2 = tokio::spawn(async move {
            let (s, _) = l.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(s).await.unwrap();
            ws.send(Message::text(snapshot().to_string()))
                .await
                .unwrap();
            tokio::time::sleep(Duration::from_secs(5)).await;
        });
        wait_until(&hub, |v| {
            v["connected"] == true && v["track"]["name"] == "date of rebirth"
        })
        .await;
        drop(handle);
        t2.abort();
    }

    // ---- Code-review follow-ups ----

    #[test]
    fn playing_without_a_position_sync_still_advances_the_progress() {
        let mut s = PlaybackState::default();
        s.apply(&snapshot()); // paused、speed 0
        s.apply(&json!({"type": "playback_changed", "status": "playing"}));
        assert!(
            s.speed > 0.0,
            "while playing, the speed must be positive for interpolation"
        );
        s.apply(&json!({"type": "playback_changed", "status": "paused"}));
        assert_eq!(s.speed, 0.0);
    }

    struct Fake2 {
        dir: tempfile::TempDir,
        received: Arc<std::sync::Mutex<Vec<Value>>>,
        accepts: Arc<std::sync::atomic::AtomicUsize>,
        pong: Arc<std::sync::atomic::AtomicBool>,
        task: tokio::task::JoinHandle<()>,
    }
    impl Drop for Fake2 {
        fn drop(&mut self) {
            self.task.abort();
        }
    }

    /// A flexible fake Soloist. `script(command)` returns a sequence of (wait in milliseconds, JSON to return).
    async fn fake2(
        send_ping: bool,
        script: impl Fn(&str) -> Vec<(u64, Value)> + Send + Sync + 'static,
    ) -> Fake2 {
        use std::sync::atomic::Ordering;
        let dir = tempfile::tempdir().unwrap();
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        std::fs::write(dir.path().join("ws.addr"), "127.0.0.1").unwrap();
        std::fs::write(
            dir.path().join("ws.port"),
            l.local_addr().unwrap().port().to_string(),
        )
        .unwrap();
        let received = Arc::new(std::sync::Mutex::new(Vec::new()));
        let accepts = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let pong = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (rec, acc, pg) = (received.clone(), accepts.clone(), pong.clone());
        let script = Arc::new(script);
        let task = tokio::spawn(async move {
            loop {
                let (s, _) = l.accept().await.unwrap();
                acc.fetch_add(1, Ordering::SeqCst);
                let mut ws = tokio_tungstenite::accept_async(s).await.unwrap();
                ws.send(Message::text(snapshot().to_string()))
                    .await
                    .unwrap();
                if send_ping {
                    ws.send(Message::Ping(vec![1, 2, 3].into())).await.unwrap();
                }
                let (mut sink, mut stream) = ws.split();
                let (out_tx, mut out_rx) = tokio::sync::mpsc::unbounded_channel::<Message>();
                let writer = tokio::spawn(async move {
                    while let Some(m) = out_rx.recv().await {
                        if sink.send(m).await.is_err() {
                            break;
                        }
                    }
                });
                while let Some(Ok(m)) = stream.next().await {
                    match m {
                        Message::Pong(_) => pg.store(true, Ordering::SeqCst),
                        Message::Text(t) => {
                            let v: Value = serde_json::from_str(t.as_str()).unwrap();
                            rec.lock().unwrap().push(v.clone());
                            let cmd = v["command"].as_str().unwrap_or("").to_string();
                            for (delay, reply) in script(&cmd) {
                                let tx = out_tx.clone();
                                tokio::spawn(async move {
                                    tokio::time::sleep(Duration::from_millis(delay)).await;
                                    let _ = tx.send(Message::text(reply.to_string()));
                                });
                            }
                        }
                        _ => {}
                    }
                }
                writer.abort();
            }
        });
        Fake2 {
            dir,
            received,
            accepts,
            pong,
            task,
        }
    }

    fn ok(cmd: &str) -> Value {
        json!({"type": "command_result", "command": cmd})
    }

    #[tokio::test]
    async fn pings_from_the_backend_are_answered_even_when_idle() {
        let f = fake2(true, |c| vec![(0, ok(c))]).await;
        let hub = Arc::new(Hub::new(1, json!({}), 16));
        let _h = spawn(f.dir.path().to_path_buf(), hub.clone());
        for _ in 0..50 {
            if f.pong.load(std::sync::atomic::Ordering::SeqCst) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
        panic!("no Pong came back");
    }

    #[tokio::test]
    async fn a_result_for_a_different_command_is_not_taken_as_the_answer() {
        // The result of another command arrives first, and the real result a little later.
        let f = fake2(false, |c| vec![(0, ok("other")), (300, ok(c))]).await;
        let hub = Arc::new(Hub::new(1, json!({}), 16));
        let h = spawn(f.dir.path().to_path_buf(), hub.clone());
        wait_until(&hub, |v| v["connected"] == true).await;
        let started = std::time::Instant::now();
        h.command("pause", json!({})).await.unwrap();
        assert!(
            started.elapsed() >= Duration::from_millis(250),
            "別コマンドの結果で完了した"
        );
    }

    #[tokio::test]
    async fn a_timed_out_command_drops_the_connection_so_late_replies_cannot_be_misattributed() {
        let f = fake2(false, |c| {
            if c == "slow" {
                vec![]
            } else {
                vec![(0, ok(c))]
            }
        })
        .await;
        let hub = Arc::new(Hub::new(1, json!({}), 16));
        let h = spawn_with(
            f.dir.path().to_path_buf(),
            hub.clone(),
            Duration::from_millis(200),
        );
        wait_until(&hub, |v| v["connected"] == true).await;
        assert_eq!(
            h.command("slow", json!({})).await.unwrap_err(),
            CommandError::Timeout
        );
        // After reconnecting, it works normally on the new connection.
        wait_until(&hub, |v| v["connected"] == true).await;
        for _ in 0..50 {
            if f.accepts.load(std::sync::atomic::Ordering::SeqCst) >= 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(
            f.accepts.load(std::sync::atomic::Ordering::SeqCst) >= 2,
            "再接続していない"
        );
        h.command("pause", json!({})).await.unwrap();
    }

    #[tokio::test]
    async fn a_command_whose_caller_gave_up_is_never_sent() {
        let f = fake2(false, |c| {
            if c == "slow" {
                vec![]
            } else {
                vec![(0, ok(c))]
            }
        })
        .await;
        let hub = Arc::new(Hub::new(1, json!({}), 16));
        let h = spawn_with(
            f.dir.path().to_path_buf(),
            hub.clone(),
            Duration::from_millis(300),
        );
        wait_until(&hub, |v| v["connected"] == true).await;
        let h2 = h.clone();
        let a = tokio::spawn(async move { h2.command("slow", json!({})).await });
        tokio::time::sleep(Duration::from_millis(50)).await;
        // B queues behind A's wait for a response, and the caller gives up first.
        let b = tokio::time::timeout(Duration::from_millis(30), h.command("skip_next", json!({})))
            .await;
        assert!(b.is_err());
        let _ = a.await;
        tokio::time::sleep(Duration::from_millis(400)).await;
        wait_until(&hub, |v| v["connected"] == true).await;
        h.command("pause", json!({})).await.unwrap();
        let cmds: Vec<String> = f
            .received
            .lock()
            .unwrap()
            .iter()
            .map(|v| v["command"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(
            cmds,
            ["slow", "pause"],
            "a command that was given up on was sent"
        );
    }

    #[tokio::test]
    async fn a_backend_that_closes_immediately_does_not_cause_a_reconnect_storm() {
        // Close right after accepting a connection.
        let dir = tempfile::tempdir().unwrap();
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        std::fs::write(dir.path().join("ws.addr"), "127.0.0.1").unwrap();
        std::fs::write(
            dir.path().join("ws.port"),
            l.local_addr().unwrap().port().to_string(),
        )
        .unwrap();
        let accepts = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let acc = accepts.clone();
        let t = tokio::spawn(async move {
            loop {
                let (s, _) = l.accept().await.unwrap();
                acc.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let ws = tokio_tungstenite::accept_async(s).await;
                drop(ws);
            }
        });
        let hub = Arc::new(Hub::new(1, json!({}), 16));
        let _h = spawn(dir.path().to_path_buf(), hub);
        tokio::time::sleep(Duration::from_millis(2000)).await;
        t.abort();
        let n = accepts.load(std::sync::atomic::Ordering::SeqCst);
        assert!(n <= 8, "too many reconnects: {n} in 2 seconds");
    }
}
