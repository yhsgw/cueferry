//! The `cueferryd` executable. It only loads the settings and starts (the work is on the lib side).
//! Secrets (the Client ID, tokens) are never shown on screen or in logs.

use cueferry_core::api::{API_BASE, ApiClient};
use cueferry_core::auth::TokenManager;
use cueferry_core::store::KeyringStore;
use cueferry_core::token::{TOKEN_ENDPOINT, http_client, unix_now};
use cueferry_i18n::{t, ts};
use cueferry_proto::paths::{self, Os};
use cueferryd::daemon::DaemonHandler;
use cueferryd::hub::Hub;
use cueferryd::login::{LoginConfig, LoginController};
use cueferryd::runtime::{SOCKET_NAME, acquire_lock, bind_socket, own_uid, prepare_runtime_dir};
#[cfg(target_os = "linux")]
use cueferryd::server::Handler;
use cueferryd::server::serve;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

const KEYRING_SERVICE: &str = "cueferry";
const KEYRING_USER: &str = "spotify-tokens";
const LOGIN_BIND_ADDR: &str = "127.0.0.1:8888";
const SCOPES: &[&str] = &[
    "user-read-playback-state",
    "user-modify-playback-state",
    "user-read-currently-playing",
    // Playlists and the library. Applying the added permissions needs a new login (approval in the browser).
    "playlist-read-private",
    "playlist-read-collaborative",
    "playlist-modify-public",
    "playlist-modify-private",
    "user-library-read",
    // Browsing: followed artists and the play history. Applying them needs a new login (approval in the browser).
    "user-follow-read",
    "user-read-recently-played",
    "user-library-modify",
    // Home: your top tracks and artists. Applying it needs a new login (approval in the browser).
    "user-top-read",
];

/// On drop, remove the socket file and then release the lock.
/// (If the lock were released first, it could wrongly remove a restarted new cueferryd's socket.)
struct SocketGuard {
    path: PathBuf,
    _lock: cueferryd::runtime::InstanceLock,
}
impl Drop for SocketGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
        // `_lock` is released after this (when the fields are dropped).
    }
}

/// Soloist's data directory (where `ws.addr` and `ws.port` are).
fn soloist_data_dir() -> Result<PathBuf, String> {
    paths::soloist_data_dir(Os::CURRENT, |k| std::env::var(k).ok())
        .ok_or_else(|| ts!("daemon-start-no-home").to_string())
}

/// The Client ID: `CUEFERRY_CLIENT_ID`, otherwise `client_id.txt` in the config directory.
fn client_id() -> Result<String, String> {
    use cueferry_proto::config::{ClientIdError, client_id};
    client_id().map(|(id, _)| id).map_err(|e| match e {
        ClientIdError::NoConfigDir => ts!("daemon-start-no-home-or-env").to_string(),
        ClientIdError::Unreadable { path, reason } => t!(
            "daemon-start-config-unreadable",
            path = path.display(),
            reason = reason
        ),
        ClientIdError::Empty(path) => t!("daemon-start-config-empty", path = path.display()),
    })
}

#[cfg(target_os = "linux")]
/// Start MPRIS. If it is disabled or the connection fails, show the reason and return `None`.
async fn start_mpris(
    hub: &Arc<Hub>,
    handler: &Arc<DaemonHandler<KeyringStore>>,
) -> Option<cueferryd::mpris::Mpris> {
    if matches!(
        std::env::var("CUEFERRY_MPRIS").as_deref(),
        Ok("0" | "off" | "false")
    ) {
        eprintln!("{}", ts!("daemon-log-mpris-disabled"));
        return None;
    }
    let h = handler.clone();
    let call: cueferryd::mpris::Call = Arc::new(move |method, params| {
        let h = h.clone();
        Box::pin(async move {
            h.handle(cueferry_proto::Request::new(0, method, params))
                .await
                .map(|_| ())
                .map_err(|(_, msg)| msg)
        })
    });
    // Even if connecting to the bus hangs, do not stop the startup.
    let started = tokio::time::timeout(
        Duration::from_secs(5),
        cueferryd::mpris::start(hub.clone(), call, cueferryd::mpris::BUS_NAME),
    )
    .await;
    match started {
        Ok(Ok(m)) => {
            eprintln!(
                "{}",
                t!(
                    "daemon-log-mpris-started",
                    mpris = cueferryd::mpris::BUS_NAME
                )
            );
            Some(m)
        }
        Ok(Err(e)) => {
            eprintln!("{}", t!("daemon-log-mpris-failed", e = e));
            None
        }
        Err(_) => {
            eprintln!("{}", ts!("daemon-log-mpris-timeout"));
            None
        }
    }
}

/// The tasks that feed the system's Now Playing display and run its media keys. Dropped, they stop.
#[cfg(target_os = "macos")]
struct NowPlayingTasks(Vec<tokio::task::JoinHandle<()>>);

#[cfg(target_os = "macos")]
impl Drop for NowPlayingTasks {
    fn drop(&mut self) {
        for t in &self.0 {
            t.abort();
        }
    }
}

/// Start Now Playing (macOS). `media` is the key queue, or `None` when it is disabled (`CUEFERRY_NOW_PLAYING=0`).
/// It reads Soloist's own state (`soloist_hub`), so it adds no Web API polling, and its keys never leave Soloist.
#[cfg(target_os = "macos")]
fn start_now_playing(
    media: Option<tokio::sync::mpsc::Receiver<cueferryd::nowplaying::Press>>,
    soloist_hub: Arc<Hub>,
    handler: &Arc<DaemonHandler<KeyringStore>>,
) -> NowPlayingTasks {
    let Some(rx) = media else {
        eprintln!("{}", ts!("daemon-log-nowplaying-disabled"));
        return NowPlayingTasks(Vec::new());
    };
    let h = handler.clone();
    let call: cueferryd::media::Call = Arc::new(move |method, _params| {
        let h = h.clone();
        Box::pin(async move { h.soloist_media_key(method).await })
    });
    let now_ms = || {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0)
    };
    let watcher = tokio::spawn(cueferryd::nowplaying::watch(
        soloist_hub.clone(),
        now_ms,
        cueferryd::nowplaying_macos::apply,
    ));
    let worker = tokio::spawn(cueferryd::nowplaying::command_worker(rx, soloist_hub, call));
    eprintln!("{}", ts!("daemon-log-nowplaying-started"));
    NowPlayingTasks(vec![watcher, worker])
}

async fn run(
    #[cfg(target_os = "macos")] media: Option<
        tokio::sync::mpsc::Receiver<cueferryd::nowplaying::Press>,
    >,
) -> Result<(), String> {
    let client_id = client_id()?;
    let runtime_base = paths::runtime_base(Os::CURRENT, |k| std::env::var(k).ok()).ok_or_else(
        || match Os::CURRENT {
            Os::Linux => ts!("cmd-login-no-runtime-dir").to_string(),
            Os::MacOs => ts!("daemon-start-no-home").to_string(),
        },
    )?;
    let dir = prepare_runtime_dir(&runtime_base).map_err(|e| e.to_string())?;
    let socket = dir.join(SOCKET_NAME);
    if paths::socket_path_too_long(Os::CURRENT, &socket) {
        return Err(t!(
            "cmd-socket-path-too-long",
            path = socket.display(),
            max = Os::CURRENT.max_socket_path()
        ));
    }
    let lock = acquire_lock(&dir).map_err(|e| e.to_string())?;
    let listener = bind_socket(&dir, &lock).map_err(|e| e.to_string())?;
    // Whichever path returns, remove the socket file.
    let _socket_guard = SocketGuard {
        path: dir.join(SOCKET_NAME),
        _lock: lock,
    };

    let store = Arc::new(KeyringStore::new(KEYRING_SERVICE, KEYRING_USER));
    let tokens = Arc::new(TokenManager::new(
        store,
        http_client(),
        TOKEN_ENDPOINT.into(),
        client_id.clone(),
        Box::new(unix_now),
    ));
    let api = Arc::new(ApiClient::new(
        tokens.clone(),
        http_client(),
        API_BASE.into(),
    ));
    let login = Arc::new(LoginController::new(
        LoginConfig {
            client_id,
            bind_addr: LOGIN_BIND_ADDR.into(),
            callback_path: "/callback".into(),
            token_endpoint: TOKEN_ENDPOINT.into(),
            scopes: SCOPES.iter().map(|s| s.to_string()).collect(),
            timeout: Duration::from_secs(300),
        },
        tokens.clone(),
        http_client(),
    ));
    // A generation that increases on each start. Subscribers can detect a restart.
    let generation = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or_else(|_| unix_now());
    // Merge Soloist's own state (`soloist_hub`) and the other devices' state, and feed it to the `hub` for screens.
    let soloist_hub = Arc::new(Hub::new(generation, serde_json::json!({}), 64));
    let hub = Arc::new(Hub::new(generation, serde_json::json!({}), 64));
    #[cfg(target_os = "macos")]
    let soloist_hub_for_media = soloist_hub.clone();
    let backend = cueferryd::soloist::spawn(soloist_data_dir()?, soloist_hub.clone());
    let (remote_tx, remote_rx) = tokio::sync::watch::channel(None);
    let (soloist_active_tx, soloist_active_rx) = tokio::sync::watch::channel(false);
    let _mux = cueferryd::remote::spawn_mux(
        soloist_hub.clone(),
        remote_rx,
        hub.clone(),
        soloist_active_tx,
    );
    // The number of always-present subscribers (MPRIS). Set to 1 only when MPRIS could be started.
    let baseline = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let (remote_handle, _poller) = cueferryd::remote::spawn_poller(
        api.clone(),
        remote_tx,
        hub.clone(),
        baseline.clone(),
        cueferryd::remote::POLL_INTERVAL,
        cueferryd::remote::SOLOIST_POLL_INTERVAL,
        soloist_active_rx,
    );
    let sleep = Arc::new(cueferryd::sleep::SleepTimer::new(hub.clone()));
    let mut handler = DaemonHandler::new(tokens)
        .with_required_scopes(SCOPES.iter().map(|s| s.to_string()).collect())
        .with_api(api)
        .with_remote(cueferryd::daemon::RemoteRoute {
            soloist_hub,
            handle: remote_handle,
        })
        .with_login(login)
        .with_backend(backend)
        .with_hub(hub.clone())
        .with_sleep(sleep.clone());
    // Supervising Soloist: if `CUEFERRY_SOLOIST_BIN` is set, cueferryd starts and restarts it as a child process.
    // If not, use a Soloist started separately (with the same data directory).
    let mut supervisor: Option<Arc<cueferryd::supervisor::Supervisor>> = None;
    if let Ok(bin) = std::env::var("CUEFERRY_SOLOIST_BIN")
        && !bin.is_empty()
    {
        let bin = cueferryd::soloist_info::resolve_bin(
            std::path::Path::new(&bin),
            std::env::var_os("PATH").as_deref(),
        );
        let name =
            std::env::var("CUEFERRY_SOLOIST_NAME").unwrap_or_else(|_| "cueferry-soloist".into());
        let sup = Arc::new(cueferryd::supervisor::Supervisor::spawn(
            cueferryd::supervisor::SupervisorConfig::new(bin.clone(), name, soloist_data_dir()?),
        ));
        supervisor = Some(sup.clone());
        handler = handler.with_soloist_bin(bin).with_supervisor(sup);
    }
    let handler = Arc::new(handler);
    let _sleep = cueferryd::daemon::spawn_sleep(sleep, handler.clone());

    // MPRIS (media keys and so on). It is an extra, so `cueferryd` keeps running even if it is unavailable. `CUEFERRY_MPRIS=0` disables it.
    #[cfg(target_os = "linux")]
    let _mpris = start_mpris(&hub, &handler).await;
    #[cfg(target_os = "linux")]
    if _mpris.is_some() {
        baseline.store(1, std::sync::atomic::Ordering::Relaxed);
    }

    // Now Playing and the media keys (macOS). An extra, like MPRIS.
    #[cfg(target_os = "macos")]
    let _now_playing = start_now_playing(media, soloist_hub_for_media, &handler);

    eprintln!("{}", t!("daemon-log-started", generation = generation));
    let server = serve(listener, handler, hub, own_uid(), Duration::from_secs(30));

    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .map_err(|e| e.to_string())?;
    tokio::select! {
        _ = server => {}
        _ = tokio::signal::ctrl_c() => {}
        _ = term.recv() => {}
    }
    // Stop Soloist and wait for it to finish (the guard is dropped after that).
    if let Some(sup) = &supervisor {
        sup.stop().await;
    }
    eprintln!("{}", ts!("daemon-log-stopped"));
    Ok(())
}

#[cfg(not(target_os = "macos"))]
#[tokio::main]
async fn main() {
    if let Err(e) = run().await {
        eprintln!("{}", t!("daemon-log-error", e = e));
        std::process::exit(1);
    }
}

/// On macOS the main thread belongs to the system's run loop (Now Playing and the media keys need it), so the
/// daemon runs on its own thread. When it ends, `finish` clears the display on the main thread and exits.
#[cfg(target_os = "macos")]
fn main() {
    let media_keys = !matches!(
        std::env::var("CUEFERRY_NOW_PLAYING").as_deref(),
        Ok("0" | "off" | "false")
    );
    let (tx, rx) = tokio::sync::mpsc::channel(cueferryd::nowplaying::QUEUE);
    if media_keys {
        cueferryd::nowplaying_macos::register(tx);
    }
    let media = media_keys.then_some(rx);
    let daemon = std::thread::spawn(move || {
        let rt = match tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
        {
            Ok(rt) => rt,
            Err(e) => {
                eprintln!("{}", t!("daemon-log-error", e = e));
                return 1;
            }
        };
        let code = match rt.block_on(run(media)) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("{}", t!("daemon-log-error", e = e));
                1
            }
        };
        // Do not wait long for blocking work (such as a keyring call) that is still running.
        rt.shutdown_timeout(Duration::from_secs(2));
        if media_keys {
            cueferryd::nowplaying_macos::finish(code);
        }
        code
    });
    if media_keys {
        cueferryd::nowplaying_macos::run_main_loop();
    }
    // Reached when the media keys are off, or if the run loop stopped by itself: wait for the daemon.
    std::process::exit(daemon.join().unwrap_or(1));
}
