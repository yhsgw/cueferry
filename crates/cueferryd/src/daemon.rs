//! `cueferryd`'s request handling. Token values are never put on IPC.

use crate::hub::Hub;
use crate::login::{LoginController, LoginStartError, LoginState};
use crate::server::Handler;
use crate::soloist::{CommandError, SoloistHandle};
use cueferry_core::api::{ApiClient, ApiError, SearchKind};
use cueferry_core::auth::{TokenError, TokenManager};
use cueferry_core::store::TokenStore;
use cueferry_i18n::{t, ts};
use cueferry_proto::{ErrorCode, Request};
use serde_json::{Value, json};
use std::sync::Arc;

pub struct DaemonHandler<S: TokenStore> {
    tokens: Arc<TokenManager<S>>,
    api: Option<Arc<ApiClient<S>>>,
    login: Option<Arc<LoginController<S>>>,
    backend: Option<SoloistHandle>,
    hub: Option<Arc<Hub>>,
    soloist_bin: Option<std::path::PathBuf>,
    supervisor: Option<Arc<crate::supervisor::Supervisor>>,
    version_cache: crate::soloist_info::VersionCache,
    remote: Option<RemoteRoute>,
    /// The scopes this build asks for. `system.status` reports the ones the stored login lacks.
    required_scopes: Vec<String>,
    /// Serializes `playback.skip_to`, so two of them (or a check and its skips) never interleave.
    skip_lock: tokio::sync::Mutex<()>,
}

/// What is needed to route operations to other devices (the Web API).
pub struct RemoteRoute {
    /// Soloist's own state (before merging). Read to know whether Soloist is active.
    pub soloist_hub: Arc<Hub>,
    pub handle: crate::remote::RemoteHandle,
}

/// Playback operations (common to Soloist and other devices).
enum Op {
    Play(Option<String>),
    PlayUris(Vec<String>),
    Pause,
    Next,
    Prev,
    Seek(u64),
    Volume(u8),
    Shuffle(bool),
    Repeat(&'static str),
}

impl<S: TokenStore + Send + Sync + 'static> DaemonHandler<S> {
    pub fn new(tokens: Arc<TokenManager<S>>) -> Self {
        Self {
            tokens,
            api: None,
            login: None,
            backend: None,
            hub: None,
            soloist_bin: None,
            supervisor: None,
            remote: None,
            required_scopes: Vec::new(),
            skip_lock: tokio::sync::Mutex::new(()),
            version_cache: crate::soloist_info::VersionCache::new(std::time::Duration::from_secs(
                60,
            )),
        }
    }
    pub fn with_required_scopes(mut self, scopes: Vec<String>) -> Self {
        self.required_scopes = scopes;
        self
    }
    pub fn with_api(mut self, api: Arc<ApiClient<S>>) -> Self {
        self.api = Some(api);
        self
    }
    pub fn with_login(mut self, login: Arc<LoginController<S>>) -> Self {
        self.login = Some(login);
        self
    }
    /// Used by diagnostics (`system.status`) to read the playback state and the generation.
    pub fn with_hub(mut self, hub: Arc<Hub>) -> Self {
        self.hub = Some(hub);
        self
    }
    /// The Soloist process that `cueferryd` manages. Diagnostics report its state.
    pub fn with_supervisor(mut self, s: Arc<crate::supervisor::Supervisor>) -> Self {
        self.supervisor = Some(s);
        self
    }
    /// The Soloist executable. Used to diagnose the build's expiry.
    pub fn with_soloist_bin(mut self, bin: std::path::PathBuf) -> Self {
        self.soloist_bin = Some(bin);
        self
    }
    /// Enable routing of operations when another device (such as an Echo) is active.
    pub fn with_remote(mut self, r: RemoteRoute) -> Self {
        self.remote = Some(r);
        self
    }
    pub fn with_backend(mut self, backend: SoloistHandle) -> Self {
        self.backend = Some(backend);
        self
    }
    /// Whether to send the operation to another device (the Web API). If Soloist is active, Soloist (WebSocket).
    /// Only when Soloist is not active and another device is active, the Web API.
    /// When it cannot be decided (for example a network failure), Soloist as before.
    async fn use_remote(&self) -> bool {
        self.remote_player().await.is_some()
    }

    /// If another device is active, its playback state (the response of `GET /me/player`).
    async fn remote_player(&self) -> Option<Value> {
        let (Some(r), Some(api)) = (&self.remote, &self.api) else {
            return None;
        };
        let (_, _, soloist) = r.soloist_hub.snapshot();
        if soloist["is_active"].as_bool() == Some(true) {
            return None;
        }
        match api.player().await {
            Ok(Some(p)) => {
                let name = p["device"]["name"].as_str();
                // When some device is active and it is not Soloist itself.
                (name.is_some() && name != soloist["device_name"].as_str()).then_some(p)
            }
            _ => None,
        }
    }

    async fn remote_op(&self, op: Op) -> Result<Value, HandlerError> {
        let api = self.api()?;
        match op {
            Op::Play(uri) => api.player_play(uri.as_deref()).await,
            Op::PlayUris(uris) => api.player_play_uris(&uris).await,
            Op::Pause => api.player_pause().await,
            Op::Next => api.player_skip(true).await,
            Op::Prev => api.player_skip(false).await,
            Op::Seek(ms) => api.player_seek(ms).await,
            Op::Volume(v) => api.player_volume(v).await,
            Op::Shuffle(on) => api.player_shuffle(on).await,
            Op::Repeat(mode) => api.player_repeat(mode).await,
        }
        .map_err(map_api_error)?;
        // Reflect the result of the operation on screen (fetch again right away).
        if let Some(r) = &self.remote {
            r.handle.refresh();
        }
        Ok(json!({}))
    }

    /// Play a row of the queue shown on screen: skip forward until it is the one playing (`index + 1` skips, like
    /// the official apps; the rows before it are skipped). Before skipping, the row is checked against the current
    /// queue, so a queue that changed after the screen was drawn never makes it stop on another track.
    async fn skip_to(&self, p: &Value) -> Result<Value, HandlerError> {
        let index = p["index"]
            .as_u64()
            .filter(|i| *i < cueferry_proto::SKIP_TO_MAX_ROWS as u64)
            .ok_or_else(|| {
                bad(&t!(
                    "daemon-arg-index",
                    max = cueferry_proto::SKIP_TO_MAX_ROWS as u64 - 1
                ))
            })?;
        let uri = p["uri"]
            .as_str()
            .ok_or_else(|| bad(ts!("daemon-arg-uri-string")))?;
        let hub = self
            .hub
            .as_ref()
            .ok_or_else(|| (ErrorCode::Unavailable, ts!("daemon-skip-no-state").into()))?;
        let _one_at_a_time = self.skip_lock.lock().await;
        // Decide the target once, before looking at the queue, so the row is checked against the queue of the device
        // that receives the skips, and every skip goes to that device.
        let remote = self.use_remote().await;
        let (_, _, state) = hub.snapshot();
        if !queue_row_is(&state, remote, index as usize, uri) {
            return Err((ErrorCode::NotFound, ts!("daemon-skip-queue-changed").into()));
        }
        let total = index + 1;
        let mut failure = None;
        for done in 0..total {
            let r = if remote {
                self.api()?.player_skip(true).await.map_err(map_api_error)
            } else {
                self.backend_cmd("skip_next", json!({})).await
            };
            if let Err((code, msg)) = r {
                let msg = if done > 0 {
                    t!("daemon-skip-partial", msg = msg, done = done, total = total)
                } else {
                    msg
                };
                failure = Some((code, msg));
                break;
            }
        }
        if remote && let Some(r) = &self.remote {
            r.handle.refresh();
        }
        failure.map_or_else(|| Ok(json!({})), Err)
    }

    async fn backend_cmd(&self, command: &str, params: Value) -> Result<(), HandlerError> {
        let b = self
            .backend
            .as_ref()
            .ok_or_else(|| (ErrorCode::Unavailable, ts!("daemon-no-backend").into()))?;
        b.command(command, params).await.map_err(map_command_error)
    }
    /// Diagnostic information. Even if one fetch fails, the whole does not fail; it returns what can be determined.
    async fn system_status(&self) -> Value {
        // Distinguish not logged in from a state that cannot be checked (a network or keyring failure).
        let (logged_in, auth_problem) = match self.tokens.access_token().await {
            Ok(_) => (json!(true), Value::Null),
            Err(TokenError::NeedsLogin) => (json!(false), Value::Null),
            Err(TokenError::Auth(_)) => (Value::Null, json!(ts!("daemon-auth-unreachable"))),
            Err(TokenError::Store(_)) => (Value::Null, json!(ts!("daemon-keyring-locked"))),
        };
        // Permissions added by an upgrade are missing from a login made before it.
        let missing_scopes: Vec<&str> = match self.tokens.granted_scope().await {
            Ok(Some(granted)) => self
                .required_scopes
                .iter()
                .map(String::as_str)
                .filter(|r| !granted.split_whitespace().any(|g| g == *r))
                .collect(),
            _ => Vec::new(),
        };
        let (generation, backend) = match &self.hub {
            Some(h) => {
                let (g, _, st) = h.snapshot();
                (
                    g,
                    json!({
                        "connected": st["connected"].as_bool().unwrap_or(false),
                        "device_name": st["device_name"],
                        "is_active": st["is_active"].as_bool().unwrap_or(false),
                    }),
                )
            }
            None => (0, json!({"connected": false})),
        };
        let soloist = match &self.soloist_bin {
            None => Value::Null,
            Some(bin) => match self.version_cache.get(bin).await {
                None => json!({"level": "unknown"}),
                Some(v) => match crate::soloist_info::expiry(&v) {
                    None => json!({"version": v, "level": "unknown"}),
                    Some(e) => {
                        let now = cueferry_core::token::unix_now();
                        let (y, m, d) = e.date;
                        json!({
                            "version": v,
                            "expires": format!("{y:04}-{m:02}-{d:02}"),
                            "days_remaining": e.days_remaining(now),
                            "level": match e.level(now) {
                                crate::soloist_info::Level::Ok => "ok",
                                crate::soloist_info::Level::Soon => "soon",
                                crate::soloist_info::Level::Expired => "expired",
                            },
                        })
                    }
                },
            },
        };
        json!({
            "cueferryd_version": env!("CARGO_PKG_VERSION"),
            "generation": generation,
            "logged_in": logged_in,
            "auth_problem": auth_problem,
            "missing_scopes": missing_scopes,
            "backend": backend,
            "soloist": soloist,
            "supervisor": self.supervisor.as_ref().map(|s| s.state().name()),
            "supervisor_error": self.supervisor.as_ref().and_then(|s| s.last_error()),
        })
    }

    fn api(&self) -> Result<&ApiClient<S>, (ErrorCode, String)> {
        self.api
            .as_deref()
            .ok_or_else(|| (ErrorCode::Unavailable, ts!("daemon-no-api-client").into()))
    }
}

type HandlerError = (ErrorCode, String);

/// Map a token-management error to an IPC error. Details (wording that may contain a token) are not shown.
fn map_token_error(e: TokenError) -> HandlerError {
    match e {
        TokenError::NeedsLogin => (
            ErrorCode::Unauthenticated,
            ts!("auth-login-required").into(),
        ),
        TokenError::Auth(_) => (
            ErrorCode::Unavailable,
            ts!("auth-server-unreachable").into(),
        ),
        TokenError::Store(_) => (ErrorCode::Internal, ts!("daemon-token-store").into()),
    }
}

/// Map a Web API error to an IPC error. The wording is `ApiError`'s display (it contains no secrets).
fn map_api_error(e: ApiError) -> HandlerError {
    let code = match &e {
        ApiError::NeedsLogin | ApiError::Unauthorized => ErrorCode::Unauthenticated,
        ApiError::Forbidden(_) => ErrorCode::Forbidden,
        ApiError::NoActiveDevice => ErrorCode::NoActiveDevice,
        ApiError::NotFound => ErrorCode::NotFound,
        ApiError::InvalidInput => ErrorCode::BadRequest,
        ApiError::RateLimited { .. } => ErrorCode::RateLimited,
        ApiError::Server(_) | ApiError::Network(_) | ApiError::TokenUnavailable(_) => {
            ErrorCode::Unavailable
        }
        ApiError::TokenStoreUnavailable => ErrorCode::Internal,
        ApiError::OutcomeUnknown => ErrorCode::OutcomeUnknown,
        ApiError::BadResponse(_) | ApiError::Rejected { .. } => ErrorCode::Internal,
    };
    (code, e.to_string())
}

fn map_command_error(e: CommandError) -> HandlerError {
    let code = match &e {
        CommandError::NotConnected | CommandError::Busy => ErrorCode::Unavailable,
        CommandError::Rejected(_) => ErrorCode::Internal,
        CommandError::Timeout | CommandError::Lost => ErrorCode::OutcomeUnknown,
    };
    (code, e.to_string())
}

/// Whether row `index` of the current queue is the track `uri`, for the device that will receive the skips.
/// A state that names another control target (`soloist` / `remote`) than the one chosen is never a match.
fn queue_row_is(state: &Value, remote: bool, index: usize, uri: &str) -> bool {
    let target = if remote { "remote" } else { "soloist" };
    if state["control"].as_str().is_some_and(|c| c != target) {
        return false;
    }
    state["queue"][index]["uri"].as_str() == Some(uri)
}

fn bad(msg: &str) -> HandlerError {
    (ErrorCode::BadRequest, msg.to_string())
}

fn str_param<'a>(p: &'a Value, key: &str) -> Result<&'a str, HandlerError> {
    p[key]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or((ErrorCode::BadRequest, t!("daemon-arg-required", key = key)))
}

/// A playlist specifier. Accepts an ID or `spotify:playlist:<id>` (the contents are validated in the API layer).
fn playlist_id(p: &Value) -> Result<String, HandlerError> {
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
fn id_param(p: &Value, kind: &str) -> Result<String, HandlerError> {
    let raw = p["id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| bad(ts!("daemon-arg-id-required")))?;
    Ok(raw
        .strip_prefix(&format!("spotify:{kind}:"))
        .unwrap_or(raw)
        .to_string())
}

fn uris_param(p: &Value) -> Result<Vec<String>, HandlerError> {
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
fn u32_param(p: &Value, key: &str, default: u32) -> Result<u32, HandlerError> {
    opt_u32(p, key).map(|v| v.unwrap_or(default))
}

fn opt_u32(p: &Value, key: &str) -> Result<Option<u32>, HandlerError> {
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
fn opt_str<'a>(p: &'a Value, key: &str) -> Result<Option<&'a str>, HandlerError> {
    match p.get(key) {
        None => Ok(None),
        Some(v) => v
            .as_str()
            .map(Some)
            .ok_or_else(|| bad(&t!("daemon-arg-string", key = key))),
    }
}

fn parse_kind(p: &Value) -> Result<SearchKind, HandlerError> {
    match p["kind"].as_str().unwrap_or("track") {
        "track" => Ok(SearchKind::Track),
        "album" => Ok(SearchKind::Album),
        "artist" => Ok(SearchKind::Artist),
        "playlist" => Ok(SearchKind::Playlist),
        _ => Err((ErrorCode::BadRequest, ts!("daemon-arg-kind").into())),
    }
}

impl<S: TokenStore + Send + Sync + 'static> Handler for DaemonHandler<S> {
    async fn handle(&self, req: Request) -> Result<Value, HandlerError> {
        let p = &req.params;
        match req.method.as_str() {
            "ping" => Ok(json!({"pong": true})),
            // Whether a valid token can be obtained (refreshing if needed). The value is not returned.
            "auth.status" => {
                self.tokens.access_token().await.map_err(map_token_error)?;
                Ok(json!({"logged_in": true}))
            }
            "system.status" => Ok(self.system_status().await),
            "auth.logout" => {
                self.tokens.logout().await.map_err(map_token_error)?;
                Ok(json!({}))
            }
            "auth.login_start" => {
                let login = self
                    .login
                    .as_ref()
                    .ok_or_else(|| (ErrorCode::Unavailable, ts!("daemon-no-login").into()))?;
                let url = login.start().await.map_err(|e| match e {
                    LoginStartError::Bind(m) => (
                        ErrorCode::Unavailable,
                        t!("daemon-login-listen-failed", message = m),
                    ),
                })?;
                Ok(json!({"url": url}))
            }
            "auth.login_status" => {
                let login = self
                    .login
                    .as_ref()
                    .ok_or_else(|| (ErrorCode::Unavailable, ts!("daemon-no-login").into()))?;
                Ok(match login.status() {
                    LoginState::Idle => json!({"state": "idle"}),
                    LoginState::Waiting { .. } => json!({"state": "waiting"}),
                    LoginState::Done => json!({"state": "done"}),
                    LoginState::Failed(m) => json!({"state": "failed", "error": m}),
                })
            }
            "search" => {
                let q = str_param(p, "q")?;
                let kind = parse_kind(p)?;
                let limit = u32_param(p, "limit", 5)?;
                let offset = u32_param(p, "offset", 0)?;
                let items = self
                    .api()?
                    .search(q, kind, limit, offset)
                    .await
                    .map_err(map_api_error)?;
                Ok(json!({"kind": kind, "items": items}))
            }
            "queue.add" => {
                let uri = str_param(p, "uri")?;
                self.api()?.add_to_queue(uri).await.map_err(map_api_error)?;
                Ok(json!({}))
            }
            "device.list" => {
                let devices = self.api()?.devices().await.map_err(map_api_error)?;
                Ok(json!({"devices": devices}))
            }
            "playback.play" => {
                // If `uri` is present, reject it unless it is a string (do not treat a mistake as a resume).
                if p.get("uri").is_some() && !p["uri"].is_string() {
                    return Err(bad(ts!("daemon-arg-uri-string")));
                }
                match p["uri"].as_str() {
                    Some(uri) => {
                        // A track or episode, or a context (album, artist, playlist, show).
                        if !cueferry_core::api::valid_playable_uri(uri)
                            && !cueferry_core::api::valid_context_uri(uri)
                        {
                            return Err(bad(ts!("daemon-arg-uri-kind")));
                        }
                        if self.use_remote().await {
                            return self.remote_op(Op::Play(Some(uri.to_string()))).await;
                        }
                        self.backend_cmd("play", json!({"uri": uri})).await?
                    }
                    None => {
                        if self.use_remote().await {
                            return self.remote_op(Op::Play(None)).await;
                        }
                        self.backend_cmd("play", json!({})).await?
                    }
                }
                Ok(json!({}))
            }
            "playback.play_tracks" => {
                let uris = uris_param(p)?;
                if uris.is_empty()
                    || uris.len() > cueferry_proto::PLAY_TRACKS_MAX
                    || !uris
                        .iter()
                        .all(|u| cueferry_core::api::valid_playable_uri(u))
                {
                    return Err(bad(&t!(
                        "daemon-arg-play-tracks",
                        max = cueferry_proto::PLAY_TRACKS_MAX
                    )));
                }
                // Another device takes the whole list in one call.
                if self.use_remote().await {
                    return self.remote_op(Op::PlayUris(uris)).await;
                }
                // Soloist plays one URI: play the first, then queue the rest in order. One at a time, so a skip or
                // another list never lands between them.
                let _one_at_a_time = self.skip_lock.lock().await;
                self.backend_cmd("play", json!({"uri": uris[0]})).await?;
                for (i, uri) in uris.iter().enumerate().skip(1) {
                    if let Err((code, msg)) =
                        self.backend_cmd("add_to_queue", json!({"uri": uri})).await
                    {
                        return Err((
                            code,
                            t!(
                                "daemon-play-partial",
                                msg = msg,
                                done = i,
                                total = uris.len()
                            ),
                        ));
                    }
                }
                Ok(json!({}))
            }
            "playback.pause" => {
                if self.use_remote().await {
                    return self.remote_op(Op::Pause).await;
                }
                self.backend_cmd("pause", json!({})).await?;
                Ok(json!({}))
            }
            "playback.next" => {
                // Wait for a running `playback.skip_to`, so the two never interleave.
                let _one_at_a_time = self.skip_lock.lock().await;
                if self.use_remote().await {
                    return self.remote_op(Op::Next).await;
                }
                self.backend_cmd("skip_next", json!({})).await?;
                Ok(json!({}))
            }
            "playback.skip_to" => self.skip_to(p).await,
            "playback.prev" => {
                let _one_at_a_time = self.skip_lock.lock().await;
                if self.use_remote().await {
                    return self.remote_op(Op::Prev).await;
                }
                self.backend_cmd("skip_prev", json!({})).await?;
                Ok(json!({}))
            }
            "playback.seek" => {
                let ms = p["position_ms"]
                    .as_u64()
                    .ok_or_else(|| bad(ts!("daemon-arg-position-required")))?;
                if self.use_remote().await {
                    return self.remote_op(Op::Seek(ms)).await;
                }
                self.backend_cmd("seek", json!({"position_ms": ms})).await?;
                Ok(json!({}))
            }
            "playback.volume" => {
                // Either the absolute value (`volume`) or the change (`delta`), exactly one. The change is based on the target device's
                // actual volume at the moment of the operation, not the stale value on screen (to prevent a loud blast right after switching).
                let remote = self.remote_player().await;
                let v = match (p.get("volume"), p.get("delta")) {
                    (Some(_), None) => p["volume"]
                        .as_u64()
                        .filter(|v| *v <= 100)
                        .ok_or_else(|| bad(ts!("daemon-arg-volume-range")))?,
                    (None, Some(_)) => {
                        let d = p["delta"]
                            .as_i64()
                            .filter(|d| (-100..=100).contains(d))
                            .ok_or_else(|| bad(ts!("daemon-arg-delta-range")))?;
                        let base = match &remote {
                            Some(pl) => pl["device"]["volume_percent"].as_u64(),
                            None => self.hub.as_ref().and_then(|h| {
                                let (_, _, st) = h.snapshot();
                                st["volume"].as_u64()
                            }),
                        }
                        .ok_or_else(|| {
                            (
                                ErrorCode::Unavailable,
                                ts!("daemon-volume-unknown").to_string(),
                            )
                        })?;
                        (base as i64 + d).clamp(0, 100) as u64
                    }
                    _ => {
                        return Err(bad(ts!("daemon-arg-volume-or-delta")));
                    }
                };
                if remote.is_some() {
                    return self.remote_op(Op::Volume(v as u8)).await;
                }
                self.backend_cmd("set_volume", json!({"volume": v})).await?;
                Ok(json!({}))
            }
            "playback.shuffle" => {
                let on = p["enabled"]
                    .as_bool()
                    .ok_or_else(|| bad(ts!("daemon-arg-enabled-required")))?;
                if self.use_remote().await {
                    return self.remote_op(Op::Shuffle(on)).await;
                }
                self.backend_cmd("set_shuffle", json!({"enabled": on}))
                    .await?;
                Ok(json!({}))
            }
            "playback.repeat" => {
                // The backend has two switches (context, track). Make them exclusive and set them in order.
                let (ctx, track) = match p["mode"].as_str() {
                    Some("off") => (false, false),
                    Some("context") => (true, false),
                    Some("track") => (false, true),
                    _ => {
                        return Err(bad(ts!("daemon-arg-repeat-mode")));
                    }
                };
                if self.use_remote().await {
                    let mode = if ctx {
                        "context"
                    } else if track {
                        "track"
                    } else {
                        "off"
                    };
                    return self.remote_op(Op::Repeat(mode)).await;
                }
                // Send the one to disable first, so both are never enabled even for a moment.
                let order = if ctx {
                    [("set_repeat_track", track), ("set_repeat_context", ctx)]
                } else {
                    [("set_repeat_context", ctx), ("set_repeat_track", track)]
                };
                for (i, (cmd, en)) in order.into_iter().enumerate() {
                    if let Err((code, msg)) = self.backend_cmd(cmd, json!({"enabled": en})).await {
                        // If the second fails, the first has already taken effect. Tell the user it is a partial state.
                        let msg = if i > 0 {
                            t!("daemon-repeat-partial", msg = msg)
                        } else {
                            msg
                        };
                        return Err((code, msg));
                    }
                }
                Ok(json!({}))
            }
            "device.use" => {
                let name = str_param(p, "name")?;
                let api = self.api()?;
                let devices = api.devices().await.map_err(map_api_error)?;
                let named: Vec<_> = devices.iter().filter(|d| d.name == name).collect();
                if named.is_empty() {
                    return Err((ErrorCode::NotFound, ts!("daemon-device-not-found").into()));
                }
                // If devices share a name, choose one that can be controlled. If several can be controlled, it is ambiguous, so reject it.
                let usable: Vec<_> = named.iter().filter(|d| !d.is_restricted).collect();
                let d = match usable.as_slice() {
                    [] => {
                        return Err((ErrorCode::Forbidden, ts!("daemon-device-restricted").into()));
                    }
                    [one] => **one,
                    _ => {
                        return Err(bad(ts!("daemon-device-ambiguous")));
                    }
                };
                let id =
                    d.id.as_deref()
                        .ok_or_else(|| (ErrorCode::NotFound, ts!("daemon-device-no-id").into()))?;
                // Like the official app: if something is playing now, keep playing on the new device
                // (Spotify stops the old one). If paused or idle, `play: false` keeps it that way.
                // If the state cannot be read, do not guess: switch without starting sound.
                let was_playing = match api.player().await {
                    Ok(Some(st)) => st["is_playing"].as_bool().unwrap_or(false),
                    _ => false,
                };
                api.transfer_playback(id, was_playing)
                    .await
                    .map_err(map_api_error)?;
                // The playback target changed. Fetch the screen state again right away.
                if let Some(r) = &self.remote {
                    r.handle.refresh();
                }
                Ok(json!({}))
            }
            "playlist.list" => {
                let api = self.api()?;
                let page = api
                    .my_playlists(u32_param(p, "limit", 20)?, u32_param(p, "offset", 0)?)
                    .await
                    .map_err(map_api_error)?;
                // Whether the contents can be fetched (you own or collaborate on it). If your own ID is unknown, null (let the user try).
                let me = api.current_user_id().await.ok();
                let items: Vec<Value> = page
                    .items
                    .iter()
                    .map(|p| {
                        let mut v = json!(p);
                        v["readable"] = json!(cueferry_core::api::playlist_readable(
                            p.owner_id.as_deref(),
                            p.collaborative,
                            me.as_deref()
                        ));
                        v
                    })
                    .collect();
                Ok(json!({"total": page.total, "items": items}))
            }
            "playlist.items" => {
                let id = playlist_id(p)?;
                let page = self
                    .api()?
                    .playlist_items(&id, u32_param(p, "limit", 20)?, u32_param(p, "offset", 0)?)
                    .await
                    .map_err(|e| match e {
                        // A missing permission (scope) is fixed by logging in again. Any other 403 is a Spotify rule
                        // (the contents of a playlist you neither own nor collaborate on cannot be fetched).
                        ApiError::Forbidden(m) if !m.to_lowercase().contains("scope") => (
                            ErrorCode::ContentUnavailable,
                            t!("daemon-playlist-unavailable", id = id),
                        ),
                        e => map_api_error(e),
                    })?;
                Ok(json!(page))
            }
            "playlist.add" => {
                let id = playlist_id(p)?;
                let uris = uris_param(p)?;
                let position = opt_u32(p, "position")?;
                let snap = self
                    .api()?
                    .playlist_add(&id, &uris, position)
                    .await
                    .map_err(map_api_error)?;
                Ok(json!({"snapshot_id": snap}))
            }
            "playlist.remove" => {
                let id = playlist_id(p)?;
                let uris = uris_param(p)?;
                let snap = self
                    .api()?
                    .playlist_remove(&id, &uris, opt_str(p, "snapshot_id")?)
                    .await
                    .map_err(map_api_error)?;
                Ok(json!({"snapshot_id": snap}))
            }
            "playlist.move" => {
                let id = playlist_id(p)?;
                let from =
                    opt_u32(p, "from")?.ok_or_else(|| bad(ts!("daemon-arg-from-required")))?;
                let to = opt_u32(p, "to")?.ok_or_else(|| bad(ts!("daemon-arg-to-required")))?;
                let count = u32_param(p, "count", 1)?;
                if count == 0 {
                    return Err(bad(ts!("daemon-arg-count")));
                }
                // The user's value is the "position after the move". The API's `insert_before` is a position in the original order,
                // so when moving later, shift it later by the number of items moved (reject a value that overflows).
                let insert_before = if to > from {
                    to.checked_add(count)
                        .ok_or_else(|| bad(ts!("daemon-arg-to-too-large")))?
                } else {
                    to
                };
                let snap = self
                    .api()?
                    .playlist_reorder(&id, from, insert_before, count, opt_str(p, "snapshot_id")?)
                    .await
                    .map_err(map_api_error)?;
                Ok(json!({"snapshot_id": snap}))
            }
            "playlist.delete" => {
                let id = playlist_id(p)?;
                self.api()?
                    .playlist_delete(&id)
                    .await
                    .map_err(map_api_error)?;
                Ok(json!({}))
            }
            "playlist.create" => {
                let name = str_param(p, "name")?;
                // The visibility is required. Do not treat omission as public.
                let public = p["public"]
                    .as_bool()
                    .ok_or_else(|| bad(ts!("daemon-arg-public-required")))?;
                let created = self
                    .api()?
                    .create_playlist(name, public, opt_str(p, "description")?)
                    .await
                    .map_err(map_api_error)?;
                Ok(json!(created))
            }
            "library.list" => {
                let page = self
                    .api()?
                    .saved_tracks(u32_param(p, "limit", 20)?, u32_param(p, "offset", 0)?)
                    .await
                    .map_err(map_api_error)?;
                Ok(json!(page))
            }
            "artist.albums" => {
                let page = self
                    .api()?
                    .artist_albums(
                        &id_param(p, "artist")?,
                        u32_param(p, "limit", 20)?,
                        u32_param(p, "offset", 0)?,
                    )
                    .await
                    .map_err(map_api_error)?;
                Ok(json!(page))
            }
            "album.tracks" => {
                let page = self
                    .api()?
                    .album_tracks(
                        &id_param(p, "album")?,
                        u32_param(p, "limit", 20)?,
                        u32_param(p, "offset", 0)?,
                    )
                    .await
                    .map_err(map_api_error)?;
                Ok(json!(page))
            }
            "library.albums" => {
                let page = self
                    .api()?
                    .saved_albums(u32_param(p, "limit", 20)?, u32_param(p, "offset", 0)?)
                    .await
                    .map_err(map_api_error)?;
                Ok(json!(page))
            }
            "library.artists" => {
                let after = p["after"].as_str();
                let page = self
                    .api()?
                    .followed_artists(u32_param(p, "limit", 20)?, after)
                    .await
                    .map_err(map_api_error)?;
                Ok(json!(page))
            }
            "history.recent" => {
                let items = self
                    .api()?
                    .recently_played(u32_param(p, "limit", 20)?)
                    .await
                    .map_err(map_api_error)?;
                Ok(json!({"items": items}))
            }
            "history.albums" => {
                let items = self
                    .api()?
                    .recent_albums(u32_param(p, "limit", 20)?)
                    .await
                    .map_err(map_api_error)?;
                Ok(json!({"items": items}))
            }
            "top.artists" | "top.tracks" => {
                let range = p["range"].as_str().unwrap_or("medium_term");
                let limit = u32_param(p, "limit", 20)?;
                let api = self.api()?;
                let page = if req.method == "top.artists" {
                    api.top_artists(range, limit).await
                } else {
                    api.top_tracks(range, limit).await
                };
                Ok(json!(page.map_err(map_api_error)?))
            }
            "top.rediscover" => {
                let r = self
                    .api()?
                    .top_rediscover(u32_param(p, "limit", 50)?)
                    .await
                    .map_err(map_api_error)?;
                Ok(json!({"items": r.tracks, "albums": r.albums}))
            }
            "discover.releases" => {
                let items = self
                    .api()?
                    .new_releases(u32_param(p, "artists", 5)?, u32_param(p, "limit", 30)?)
                    .await
                    .map_err(map_api_error)?;
                Ok(json!({"items": items}))
            }
            "top.mix" => {
                let mix = self
                    .api()?
                    .top_mix(u32_param(p, "limit", 50)?)
                    .await
                    .map_err(map_api_error)?;
                Ok(json!({"items": mix.tracks, "albums": mix.albums}))
            }
            "library.save" => {
                self.api()?
                    .library_save(&uris_param(p)?)
                    .await
                    .map_err(map_api_error)?;
                Ok(json!({}))
            }
            "library.remove" => {
                self.api()?
                    .library_remove(&uris_param(p)?)
                    .await
                    .map_err(map_api_error)?;
                Ok(json!({}))
            }
            "library.contains" => {
                let saved = self
                    .api()?
                    .library_contains(&uris_param(p)?)
                    .await
                    .map_err(map_api_error)?;
                Ok(json!({"saved": saved}))
            }
            _ => Err((
                ErrorCode::UnknownMethod,
                ts!("daemon-unsupported-method").into(),
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(control: Option<&str>) -> Value {
        let mut v = json!({"queue": [{"uri": "spotify:track:a"}, {"uri": "spotify:track:b"}]});
        if let Some(c) = control {
            v["control"] = json!(c);
        }
        v
    }

    #[test]
    fn a_row_matches_only_by_position_and_uri() {
        let s = state(None);
        assert!(queue_row_is(&s, false, 1, "spotify:track:b"));
        assert!(!queue_row_is(&s, false, 0, "spotify:track:b"));
        assert!(!queue_row_is(&s, false, 5, "spotify:track:b"));
        assert!(!queue_row_is(&json!({}), false, 0, "spotify:track:a"));
        assert!(!queue_row_is(
            &json!({"queue": null}),
            false,
            0,
            "spotify:track:a"
        ));
    }

    #[test]
    fn a_queue_from_another_target_than_the_one_chosen_is_not_a_match() {
        // The screen shows the remote device's queue, but the skips would go to Soloist (or the reverse).
        let remote_state = state(Some("remote"));
        assert!(queue_row_is(&remote_state, true, 0, "spotify:track:a"));
        assert!(!queue_row_is(&remote_state, false, 0, "spotify:track:a"));
        let soloist_state = state(Some("soloist"));
        assert!(queue_row_is(&soloist_state, false, 0, "spotify:track:a"));
        assert!(!queue_row_is(&soloist_state, true, 0, "spotify:track:a"));
    }
}
