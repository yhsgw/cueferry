//! `cueferryd`'s request handling. Token values are never put on IPC.
//!
//! `Handler::handle` below is the one place that lists every method name; each arm either is short or calls a
//! handler method. The handlers live in `daemon/playback.rs` (playback and device switching), `daemon/library.rs`
//! (playlists, library, browsing) and the parameter checks in `daemon/params.rs`.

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

mod library;
mod params;
mod playback;
mod sleep;
use params::*;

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
    sleep: Option<Arc<crate::sleep::SleepTimer>>,
    /// Serializes `playback.skip_to`, so two of them (or a check and its skips) never interleave.
    skip_lock: tokio::sync::Mutex<()>,
    /// Fetches a cover image (replaced in tests). One fetch at a time, and the last cover is kept.
    cover_fetch: Option<CoverFetcher>,
    cover: tokio::sync::Mutex<Option<(String, cueferry_core::cover::CoverImage)>>,
}

/// Fetches and prepares the cover at a URL.
pub type CoverFetcher = Arc<
    dyn Fn(
            String,
        ) -> std::pin::Pin<
            Box<
                dyn std::future::Future<
                        Output = Result<
                            cueferry_core::cover::CoverImage,
                            cueferry_core::cover::CoverError,
                        >,
                    > + Send,
            >,
        > + Send
        + Sync,
>;

/// What is needed to route operations to other devices (the Web API).
pub struct RemoteRoute {
    /// Soloist's own state (before merging). Read to know whether Soloist is active.
    pub soloist_hub: Arc<Hub>,
    pub handle: crate::remote::RemoteHandle,
}

/// The rows of a list to play (`playback.play_tracks`).
struct Rows {
    /// The tracks from the chosen row on.
    uris: Vec<String>,
    /// The album or playlist they are in, and the row of the first one when its URI is not enough to find it.
    list: Option<(String, Option<u32>)>,
}

/// Playback operations (common to Soloist and other devices).
enum Op {
    Play(Option<String>),
    /// The rows, and the ID of the device to play them on.
    PlayRows(Rows, Option<String>),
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
            sleep: None,
            skip_lock: tokio::sync::Mutex::new(()),
            cover_fetch: None,
            cover: tokio::sync::Mutex::new(None),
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
    /// Enable routing of operations when another device (such as a smart speaker) is active.
    pub fn with_remote(mut self, r: RemoteRoute) -> Self {
        self.remote = Some(r);
        self
    }
    /// Replace how covers are fetched (for tests: the real one goes to Spotify's image CDN).
    pub fn with_cover_fetcher(mut self, f: CoverFetcher) -> Self {
        self.cover_fetch = Some(f);
        self
    }
    /// The sleep timer (`sleep.*`). `crate::sleep::run` has to run for it.
    pub fn with_sleep(mut self, timer: Arc<crate::sleep::SleepTimer>) -> Self {
        self.sleep = Some(timer);
        self
    }
    pub fn with_backend(mut self, backend: SoloistHandle) -> Self {
        self.backend = Some(backend);
        self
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
                None => json!({"level": "unknown", "path": bin}),
                Some(v) => match crate::soloist_info::expiry(&v) {
                    None => json!({"version": v, "level": "unknown", "path": bin}),
                    Some(e) => {
                        let now = cueferry_core::token::unix_now();
                        let (y, m, d) = e.date;
                        json!({
                            "version": v,
                            "path": bin,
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

/// Run the sleep timer: it stops playback through `handler`.
pub fn spawn_sleep<S: TokenStore + Send + Sync + 'static>(
    timer: Arc<crate::sleep::SleepTimer>,
    handler: Arc<DaemonHandler<S>>,
) -> tokio::task::JoinHandle<()> {
    let stop = move |ending| {
        let handler = handler.clone();
        async move { handler.stop_for_sleep(ending).await }
    };
    tokio::spawn(crate::sleep::run(timer, crate::remote::now_ms, stop))
}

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
    // Without a URI there is nothing to tell one row from another, so such a row cannot be chosen.
    !uri.is_empty() && state["queue"][index]["uri"].as_str() == Some(uri)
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
                let all = match p.get("all") {
                    None => false,
                    Some(v) => v
                        .as_bool()
                        .ok_or_else(|| bad(&t!("daemon-arg-boolean", key = "all")))?,
                };
                if !all {
                    let items = self
                        .api()?
                        .search(q, kind, limit, offset)
                        .await
                        .map_err(map_api_error)?;
                    return Ok(json!({"kind": kind, "items": items}));
                }
                // Every kind for the price of one request: the one asked for as always, and the rest beside it.
                let mut kinds = vec![kind];
                kinds.extend(SearchKind::ALL.into_iter().filter(|k| *k != kind));
                let found = self
                    .api()?
                    .search_kinds(q, &kinds, limit, offset)
                    .await
                    .map_err(map_api_error)?;
                let (mut items, mut others) = (json!([]), json!({}));
                for (k, rows) in found {
                    if k == kind {
                        items = json!(rows);
                    } else {
                        others[k.as_str()] = json!(rows);
                    }
                }
                Ok(json!({"kind": kind, "items": items, "others": others}))
            }
            "queue.add" => {
                let uri = str_param(p, "uri")?;
                self.queue_add(uri).await
            }
            "device.list" => {
                let mut devices = self.api()?.devices().await.map_err(map_api_error)?;
                // Spotify's list can lag behind. This Mac's Soloist, when it is the target, knows its own volume:
                // show the same value as the playback line. Other devices keep the listed one.
                if let Some(hub) = &self.hub {
                    let (_, _, st) = hub.snapshot();
                    if st["control"] == "soloist"
                        && st["is_active"].as_bool() == Some(true)
                        && let (Some(name), Some(vol)) =
                            (st["device_name"].as_str(), st["volume"].as_u64())
                    {
                        for d in devices.iter_mut().filter(|d| d.name == name) {
                            d.volume_percent = Some(vol.min(100) as u8);
                        }
                    }
                }
                Ok(json!({"devices": devices}))
            }
            "playback.play" => self.playback_play(p).await,
            "playback.play_tracks" => self.playback_play_tracks(p).await,
            "playback.pause" => self.playback_pause().await,
            "playback.next" => self.playback_next().await,
            "playback.skip_to" => self.skip_to(p).await,
            "playback.prev" => self.playback_prev().await,
            "playback.seek" => self.playback_seek(p).await,
            "playback.volume" => self.playback_volume(p).await,
            "playback.shuffle" => self.playback_shuffle(p).await,
            "playback.repeat" => self.playback_repeat(p).await,
            "sleep.get" => self.sleep_get(),
            "sleep.set" => self.sleep_set(p),
            "sleep.clear" => self.sleep_clear(),
            "device.use" => self.device_use(p).await,
            "playlist.list" => self.playlist_list(p).await,
            "playlist.items" => self.playlist_items(p).await,
            "playlist.add" => self.playlist_add(p).await,
            "playlist.remove" => self.playlist_remove(p).await,
            "playlist.move" => self.playlist_move(p).await,
            "playlist.delete" => self.playlist_delete(p).await,
            "playlist.create" => self.playlist_create(p).await,
            "library.list" => self.library_list(p).await,
            "artist.albums" => self.artist_albums(p).await,
            "album.tracks" => self.album_tracks(p).await,
            "library.albums" => self.library_albums(p).await,
            "library.artists" => self.library_artists(p).await,
            "history.recent" => self.history_recent(p).await,
            "history.albums" => self.history_albums(p).await,
            "top.artists" => self.top_items(p, true).await,
            "top.tracks" => self.top_items(p, false).await,
            "cover.current" => self.cover_current().await,
            "library.save" => self.library_save(p).await,
            "library.remove" => self.library_remove(p).await,
            "library.contains" => self.library_contains(p).await,
            _ => Err((
                ErrorCode::UnknownMethod,
                ts!("daemon-unsupported-method").into(),
            )),
        }
    }
}

#[cfg(test)]
mod tests;
