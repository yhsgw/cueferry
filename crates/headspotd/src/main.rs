//! The `headspotd` executable. It only loads the settings and starts (the work is on the lib side).
//! Secrets (the Client ID, tokens) are never shown on screen or in logs.

use headspot_core::api::{API_BASE, ApiClient};
use headspot_core::auth::TokenManager;
use headspot_core::store::KeyringStore;
use headspot_core::token::{TOKEN_ENDPOINT, http_client, unix_now};
use headspot_i18n::tr;
use headspotd::daemon::DaemonHandler;
use headspotd::hub::Hub;
use headspotd::login::{LoginConfig, LoginController};
use headspotd::runtime::{SOCKET_NAME, acquire_lock, bind_socket, own_uid, prepare_runtime_dir};
use headspotd::server::{Handler, serve};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

const KEYRING_SERVICE: &str = "headspot";
const KEYRING_USER: &str = "spotify-tokens";
const LOGIN_BIND_ADDR: &str = "127.0.0.1:8888";
const SCOPES: &[&str] = &[
    "user-read-playback-state",
    "user-modify-playback-state",
    "user-read-currently-playing",
    // M4: playlists and the library. Applying the added permissions needs a new login (approval in the browser).
    "playlist-read-private",
    "playlist-read-collaborative",
    "playlist-modify-public",
    "playlist-modify-private",
    "user-library-read",
    // Browsing: followed artists and the play history. Applying them needs a new login (approval in the browser).
    "user-follow-read",
    "user-read-recently-played",
    "user-library-modify",
];

/// On drop, remove the socket file and then release the lock.
/// (If the lock were released first, it could wrongly remove a restarted new headspotd's socket.)
struct SocketGuard {
    path: PathBuf,
    _lock: headspotd::runtime::InstanceLock,
}
impl Drop for SocketGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
        // `_lock` is released after this (when the fields are dropped).
    }
}

fn config_dir() -> Result<PathBuf, String> {
    if let Ok(x) = std::env::var("XDG_CONFIG_HOME")
        && !x.is_empty()
    {
        return Ok(PathBuf::from(x).join("headspot"));
    }
    let home = std::env::var("HOME")
        .map_err(|_| tr("HOME が未設定です", "HOME is not set").to_string())?;
    Ok(PathBuf::from(home).join(".config/headspot"))
}

/// Soloist's data directory (where `ws.addr` and `ws.port` are). It follows Soloist's default resolution order.
fn soloist_data_dir() -> Result<PathBuf, String> {
    for var in ["HEADSPOT_SOLOIST_DATA_DIR", "STATE_DIRECTORY"] {
        if let Ok(x) = std::env::var(var)
            && !x.is_empty()
        {
            return Ok(PathBuf::from(x));
        }
    }
    if let Ok(x) = std::env::var("XDG_DATA_HOME")
        && !x.is_empty()
    {
        return Ok(PathBuf::from(x).join("soloist"));
    }
    let home = std::env::var("HOME")
        .map_err(|_| tr("HOME が未設定です", "HOME is not set").to_string())?;
    Ok(PathBuf::from(home).join(".local/share/soloist"))
}

fn client_id() -> Result<String, String> {
    let path = config_dir()?.join("client_id.txt");
    let raw = std::fs::read_to_string(&path).map_err(|e| {
        tr!(
            "{} を読めません: {e}",
            "Cannot read {}: {e}",
            path.display()
        )
    })?;
    let id = raw.trim().to_string();
    if id.is_empty() {
        return Err(tr!("{} が空です", "{} is empty", path.display()));
    }
    Ok(id)
}

/// Start MPRIS. If it is disabled or the connection fails, show the reason and return `None`.
async fn start_mpris(
    hub: &Arc<Hub>,
    handler: &Arc<DaemonHandler<KeyringStore>>,
) -> Option<headspotd::mpris::Mpris> {
    if matches!(
        std::env::var("HEADSPOT_MPRIS").as_deref(),
        Ok("0" | "off" | "false")
    ) {
        eprintln!(
            "{}",
            tr(
                "headspotd: MPRIS は無効です(HEADSPOT_MPRIS)",
                "headspotd: MPRIS is disabled (HEADSPOT_MPRIS)"
            )
        );
        return None;
    }
    let h = handler.clone();
    let call: headspotd::mpris::Call = Arc::new(move |method, params| {
        let h = h.clone();
        Box::pin(async move {
            h.handle(headspot_proto::Request::new(0, method, params))
                .await
                .map(|_| ())
                .map_err(|(_, msg)| msg)
        })
    });
    // Even if connecting to the bus hangs, do not stop the startup.
    let started = tokio::time::timeout(
        Duration::from_secs(5),
        headspotd::mpris::start(hub.clone(), call, headspotd::mpris::BUS_NAME),
    )
    .await;
    match started {
        Ok(Ok(m)) => {
            eprintln!(
                "{}",
                tr!(
                    "headspotd: MPRIS を開始しました({})",
                    "headspotd: MPRIS started ({})",
                    headspotd::mpris::BUS_NAME
                )
            );
            Some(m)
        }
        Ok(Err(e)) => {
            eprintln!(
                "{}",
                tr!(
                    "headspotd: MPRIS を開始できません(続行します): {e}",
                    "headspotd: cannot start MPRIS (continuing): {e}"
                )
            );
            None
        }
        Err(_) => {
            eprintln!(
                "{}",
                tr(
                    "headspotd: MPRIS の開始が時間切れです(続行します)",
                    "headspotd: MPRIS startup timed out (continuing)"
                )
            );
            None
        }
    }
}

async fn run() -> Result<(), String> {
    let client_id = client_id()?;
    let runtime_base = std::env::var("XDG_RUNTIME_DIR").map_err(|_| {
        tr("XDG_RUNTIME_DIR が未設定です", "XDG_RUNTIME_DIR is not set").to_string()
    })?;
    let dir =
        prepare_runtime_dir(std::path::Path::new(&runtime_base)).map_err(|e| e.to_string())?;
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
    let backend = headspotd::soloist::spawn(soloist_data_dir()?, soloist_hub.clone());
    let (remote_tx, remote_rx) = tokio::sync::watch::channel(None);
    let _mux = headspotd::remote::spawn_mux(soloist_hub.clone(), remote_rx, hub.clone());
    // The number of always-present subscribers (MPRIS). Set to 1 only when MPRIS could be started.
    let baseline = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let (remote_handle, _poller) = headspotd::remote::spawn_poller(
        api.clone(),
        remote_tx,
        hub.clone(),
        baseline.clone(),
        headspotd::remote::POLL_INTERVAL,
    );
    let mut handler = DaemonHandler::new(tokens)
        .with_required_scopes(SCOPES.iter().map(|s| s.to_string()).collect())
        .with_api(api)
        .with_remote(headspotd::daemon::RemoteRoute {
            soloist_hub,
            handle: remote_handle,
        })
        .with_login(login)
        .with_backend(backend)
        .with_hub(hub.clone());
    // Supervising Soloist: if `HEADSPOT_SOLOIST_BIN` is set, headspotd starts and restarts it as a child process.
    // If not, use a Soloist started separately (with the same data directory).
    let mut supervisor: Option<Arc<headspotd::supervisor::Supervisor>> = None;
    if let Ok(bin) = std::env::var("HEADSPOT_SOLOIST_BIN")
        && !bin.is_empty()
    {
        let name =
            std::env::var("HEADSPOT_SOLOIST_NAME").unwrap_or_else(|_| "headspot-soloist".into());
        let sup = Arc::new(headspotd::supervisor::Supervisor::spawn(
            headspotd::supervisor::SupervisorConfig::new(
                PathBuf::from(&bin),
                name,
                soloist_data_dir()?,
            ),
        ));
        supervisor = Some(sup.clone());
        handler = handler
            .with_soloist_bin(PathBuf::from(bin))
            .with_supervisor(sup);
    }
    let handler = Arc::new(handler);

    // MPRIS (media keys and so on). It is an extra, so `headspotd` keeps running even if it is unavailable. `HEADSPOT_MPRIS=0` disables it.
    let _mpris = start_mpris(&hub, &handler).await;
    if _mpris.is_some() {
        baseline.store(1, std::sync::atomic::Ordering::Relaxed);
    }

    eprintln!(
        "{}",
        tr!(
            "headspotd: 起動しました(世代 {generation})",
            "headspotd: started (generation {generation})"
        )
    );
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
    eprintln!("{}", tr("headspotd: 終了しました", "headspotd: stopped"));
    Ok(())
}

#[tokio::main]
async fn main() {
    if let Err(e) = run().await {
        eprintln!("{}", tr!("headspotd: エラー: {e}", "headspotd: error: {e}"));
        std::process::exit(1);
    }
}
