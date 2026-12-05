//! `cueferryd`'s request handling. Token values are never put on IPC.

use crate::hub::Hub;
use crate::login::{LoginController, LoginStartError, LoginState};
use crate::server::Handler;
use crate::soloist::{CommandError, SoloistHandle};
use cueferry_core::api::{ApiClient, ApiError, SearchKind};
use cueferry_core::auth::{TokenError, TokenManager};
use cueferry_core::store::TokenStore;
use cueferry_i18n::tr;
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
                bad(&tr!(
                    "index は 0〜{} の整数で指定してください",
                    "index must be an integer from 0 to {}",
                    cueferry_proto::SKIP_TO_MAX_ROWS as u64 - 1
                ))
            })?;
        let uri = p["uri"]
            .as_str()
            .ok_or_else(|| bad(tr("uri は文字列で指定してください", "uri must be a string")))?;
        let hub = self.hub.as_ref().ok_or_else(|| {
            (
                ErrorCode::Unavailable,
                tr(
                    "再生状態を取得できないため、キューの曲を確認できません",
                    "The playback state is not available, so the queue cannot be checked",
                )
                .into(),
            )
        })?;
        let _one_at_a_time = self.skip_lock.lock().await;
        // Decide the target once, before looking at the queue, so the row is checked against the queue of the device
        // that receives the skips, and every skip goes to that device.
        let remote = self.use_remote().await;
        let (_, _, state) = hub.snapshot();
        if !queue_row_is(&state, remote, index as usize, uri) {
            return Err((
                ErrorCode::NotFound,
                tr(
                    "キューが更新されたか、まだ読み込まれていません。もう一度選んでください",
                    "The queue has changed or is not loaded yet. Choose again",
                )
                .into(),
            ));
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
                    tr!(
                        "{msg}({done} / {total} 曲分で止まりました。途中までです。状態を確認してください)",
                        "{msg} (stopped after {done} of {total} skips; check the state)"
                    )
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
        let b = self.backend.as_ref().ok_or_else(|| {
            (
                ErrorCode::Unavailable,
                tr(
                    "再生バックエンドが未構成です",
                    "The playback backend is not configured",
                )
                .into(),
            )
        })?;
        b.command(command, params).await.map_err(map_command_error)
    }
    /// Diagnostic information. Even if one fetch fails, the whole does not fail; it returns what can be determined.
    async fn system_status(&self) -> Value {
        // Distinguish not logged in from a state that cannot be checked (a network or keyring failure).
        let (logged_in, auth_problem) = match self.tokens.access_token().await {
            Ok(_) => (json!(true), Value::Null),
            Err(TokenError::NeedsLogin) => (json!(false), Value::Null),
            Err(TokenError::Auth(_)) => (
                Value::Null,
                json!(tr(
                    "Spotify の認証サーバーに届きません(通信を確認してください)",
                    "Cannot reach the Spotify auth server (check the network)"
                )),
            ),
            Err(TokenError::Store(_)) => (
                Value::Null,
                json!(tr(
                    "トークンの保存先(キーリング)を使えません(ロックを確認してください)",
                    "Cannot use the token store (keyring); check that it is unlocked"
                )),
            ),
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
        self.api.as_deref().ok_or_else(|| {
            (
                ErrorCode::Unavailable,
                tr(
                    "API クライアントが未構成です",
                    "The API client is not configured",
                )
                .into(),
            )
        })
    }
}

type HandlerError = (ErrorCode, String);

/// Map a token-management error to an IPC error. Details (wording that may contain a token) are not shown.
fn map_token_error(e: TokenError) -> HandlerError {
    match e {
        TokenError::NeedsLogin => (
            ErrorCode::Unauthenticated,
            tr("ログインが必要です", "Login required").into(),
        ),
        TokenError::Auth(_) => (
            ErrorCode::Unavailable,
            tr(
                "Spotify の認証サーバーに届きません",
                "Cannot reach the Spotify auth server",
            )
            .into(),
        ),
        TokenError::Store(_) => (
            ErrorCode::Internal,
            tr("トークンの保存先を使えません", "Cannot use the token store").into(),
        ),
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
    p[key].as_str().filter(|s| !s.is_empty()).ok_or((
        ErrorCode::BadRequest,
        tr!("{key} が必要です", "{key} is required"),
    ))
}

/// A playlist specifier. Accepts an ID or `spotify:playlist:<id>` (the contents are validated in the API layer).
fn playlist_id(p: &Value) -> Result<String, HandlerError> {
    let raw = p["id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| bad(tr("id が必要です", "id is required")))?;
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
        .ok_or_else(|| bad(tr("id が必要です", "id is required")))?;
    Ok(raw
        .strip_prefix(&format!("spotify:{kind}:"))
        .unwrap_or(raw)
        .to_string())
}

fn uris_param(p: &Value) -> Result<Vec<String>, HandlerError> {
    let a = p["uris"]
        .as_array()
        .ok_or_else(|| bad(tr("uris が必要です(配列)", "uris is required (an array)")))?;
    a.iter()
        .map(|v| {
            v.as_str().map(str::to_string).ok_or_else(|| {
                bad(tr(
                    "uris は文字列の配列です",
                    "uris must be an array of strings",
                ))
            })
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
            .ok_or_else(|| {
                bad(&tr!(
                    "{key} は 0 以上の整数にしてください",
                    "{key} must be an integer of 0 or more"
                ))
            }),
    }
}

/// An optional string parameter. If present but not a string, reject it.
fn opt_str<'a>(p: &'a Value, key: &str) -> Result<Option<&'a str>, HandlerError> {
    match p.get(key) {
        None => Ok(None),
        Some(v) => v.as_str().map(Some).ok_or_else(|| {
            bad(&tr!(
                "{key} は文字列にしてください",
                "{key} must be a string"
            ))
        }),
    }
}

fn parse_kind(p: &Value) -> Result<SearchKind, HandlerError> {
    match p["kind"].as_str().unwrap_or("track") {
        "track" => Ok(SearchKind::Track),
        "album" => Ok(SearchKind::Album),
        "artist" => Ok(SearchKind::Artist),
        "playlist" => Ok(SearchKind::Playlist),
        _ => Err((
            ErrorCode::BadRequest,
            tr("kind が不正です", "Invalid kind").into(),
        )),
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
                let login = self.login.as_ref().ok_or_else(|| {
                    (
                        ErrorCode::Unavailable,
                        tr("ログインが未構成です", "Login is not configured").into(),
                    )
                })?;
                let url = login.start().await.map_err(|e| match e {
                    LoginStartError::Bind(m) => (
                        ErrorCode::Unavailable,
                        tr!(
                            "ログインの待ち受けを開始できません(ポート使用中?): {m}",
                            "Cannot start listening for the login (is the port in use?): {m}"
                        ),
                    ),
                })?;
                Ok(json!({"url": url}))
            }
            "auth.login_status" => {
                let login = self.login.as_ref().ok_or_else(|| {
                    (
                        ErrorCode::Unavailable,
                        tr("ログインが未構成です", "Login is not configured").into(),
                    )
                })?;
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
                    return Err(bad(tr(
                        "uri は文字列で指定してください",
                        "uri must be a string",
                    )));
                }
                match p["uri"].as_str() {
                    Some(uri) => {
                        // A track or episode, or a context (album, artist, playlist, show).
                        if !cueferry_core::api::valid_playable_uri(uri)
                            && !cueferry_core::api::valid_context_uri(uri)
                        {
                            return Err(bad(tr(
                                "uri は spotify:track|episode|album|artist|playlist|show:... にしてください",
                                "uri must be spotify:track|episode|album|artist|playlist|show:...",
                            )));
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
                    .ok_or_else(|| bad(tr("position_ms が必要です", "position_ms is required")))?;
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
                        .ok_or_else(|| bad(tr("volume は 0〜100 です", "volume must be 0-100")))?,
                    (None, Some(_)) => {
                        let d = p["delta"]
                            .as_i64()
                            .filter(|d| (-100..=100).contains(d))
                            .ok_or_else(|| {
                                bad(tr(
                                    "delta は -100〜100 の整数です",
                                    "delta must be an integer from -100 to 100",
                                ))
                            })?;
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
                                tr(
                                    "現在の音量を取得できないため、音量を変えられません",
                                    "The volume cannot be changed because the current volume is unknown",
                                )
                                .to_string(),
                            )
                        })?;
                        (base as i64 + d).clamp(0, 100) as u64
                    }
                    _ => {
                        return Err(bad(tr(
                            "volume か delta のどちらか1つを指定してください",
                            "Specify exactly one of volume and delta",
                        )));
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
                    .ok_or_else(|| bad(tr("enabled が必要です", "enabled is required")))?;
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
                        return Err(bad(tr(
                            "mode は off / context / track です",
                            "mode must be off / context / track",
                        )));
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
                            tr!(
                                "{msg}(リピートの切り替えが途中までです。状態を確認してください)",
                                "{msg} (the repeat change is only partly applied; check the state)"
                            )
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
                    return Err((
                        ErrorCode::NotFound,
                        tr("その名前のデバイスがありません", "No device with that name").into(),
                    ));
                }
                // If devices share a name, choose one that can be controlled. If several can be controlled, it is ambiguous, so reject it.
                let usable: Vec<_> = named.iter().filter(|d| !d.is_restricted).collect();
                let d = match usable.as_slice() {
                    [] => {
                        return Err((
                            ErrorCode::Forbidden,
                            tr(
                                "そのデバイスは制御できません(制限あり)",
                                "That device cannot be controlled (restricted)",
                            )
                            .into(),
                        ));
                    }
                    [one] => **one,
                    _ => {
                        return Err(bad(tr(
                            "同じ名前のデバイスが複数あります。名前を変えるか、片方を切断してください",
                            "Multiple devices have the same name. Rename one or disconnect one",
                        )));
                    }
                };
                let id = d.id.as_deref().ok_or_else(|| {
                    (
                        ErrorCode::NotFound,
                        tr("デバイスの ID を取得できません", "Cannot get the device ID").into(),
                    )
                })?;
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
                            tr!(
                                "このプレイリストの中身は取得できません。Spotify の仕様で、自分が所有または共同編集するものだけ取得できます。再生はできます: cueferry play spotify:playlist:{id}",
                                "This playlist's contents cannot be retrieved. By Spotify's design, only playlists you own or collaborate on can be read. You can still play it: cueferry play spotify:playlist:{id}"
                            ),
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
                let from = opt_u32(p, "from")?
                    .ok_or_else(|| bad(tr("from が必要です", "from is required")))?;
                let to =
                    opt_u32(p, "to")?.ok_or_else(|| bad(tr("to が必要です", "to is required")))?;
                let count = u32_param(p, "count", 1)?;
                if count == 0 {
                    return Err(bad(tr(
                        "count は 1 以上にしてください",
                        "count must be 1 or more",
                    )));
                }
                // The user's value is the "position after the move". The API's `insert_before` is a position in the original order,
                // so when moving later, shift it later by the number of items moved (reject a value that overflows).
                let insert_before = if to > from {
                    to.checked_add(count)
                        .ok_or_else(|| bad(tr("to が大きすぎます", "to is too large")))?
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
                let public = p["public"].as_bool().ok_or_else(|| {
                    bad(tr(
                        "public(true か false)を明示してください",
                        "Specify public explicitly (true or false)",
                    ))
                })?;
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
                tr("未対応のメソッドです", "Unsupported method").into(),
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
