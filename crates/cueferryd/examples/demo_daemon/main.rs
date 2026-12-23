//! A daemon with made-up data, to try or record the TUI without an account (the README's GIF).
//! `scripts/demo.sh` builds it, starts it and opens the TUI on it.
//!
//! It runs the real request handlers against a fake Spotify on loopback (`fake_spotify.rs`). It reads and writes no
//! token or file of yours, and sends nothing outside this machine. It is an example: it is not installed and not
//! part of a release.
//!
//! ```text
//! cargo run -p cueferryd --example demo_daemon -- /tmp/cfdemo     # prints the socket path
//! CUEFERRY_SOCKET=/tmp/cfdemo/cueferry/cueferryd.sock cueferry tui
//! ```
//!
//! The directory must already exist and belong to you. Stop it with Ctrl-C.

mod fake_spotify;

use cueferry_core::api::ApiClient;
use cueferry_core::auth::TokenManager;
use cueferry_core::store::{MemoryStore, TokenStore};
use cueferry_core::token::{Tokens, http_client, unix_now};
use cueferryd::daemon::{DaemonHandler, RemoteRoute};
use cueferryd::hub::Hub;
use cueferryd::remote::{spawn_mux, spawn_poller};
use cueferryd::runtime::{SOCKET_NAME, acquire_lock, bind_socket, own_uid, prepare_runtime_dir};
use cueferryd::server::serve;
use serde_json::json;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::time::Duration;
use wiremock::MockServer;

#[tokio::main]
async fn main() {
    let Some(base) = std::env::args().nth(1).map(PathBuf::from) else {
        eprintln!("usage: demo_daemon <existing directory for the socket>");
        std::process::exit(2);
    };
    let server = MockServer::start().await;
    fake_spotify::mount(&server).await;

    let store = Arc::new(MemoryStore::default());
    let now = unix_now();
    store
        .save(&Tokens {
            access_token: "DEMO".into(),
            refresh_token: Some("DEMO".into()),
            expires_at: now + 86_400,
            scope: String::new(),
            authorized_at: now,
        })
        .expect("the in-memory store takes the fake token");
    let mgr = Arc::new(TokenManager::new(
        store,
        http_client(),
        format!("{}/api/token", server.uri()),
        "DEMO".into(),
        Box::new(unix_now),
    ));
    let api = Arc::new(ApiClient::new(mgr.clone(), http_client(), server.uri()));

    // This PC's Soloist is not running; the demo plays on another device.
    let soloist_hub = Arc::new(Hub::new(
        1,
        json!({"is_active": false, "device_name": "cueferry-demo", "connected": true}),
        16,
    ));
    let out = Arc::new(Hub::new(1, json!({}), 16));
    let (tx, rx) = tokio::sync::watch::channel(None);
    let (active_tx, active_rx) = tokio::sync::watch::channel(false);
    let _mux = spawn_mux(soloist_hub.clone(), rx, out.clone(), active_tx);
    let (handle, _poller) = spawn_poller(
        api.clone(),
        tx,
        out.clone(),
        Arc::new(AtomicUsize::new(0)),
        Duration::from_secs(3),
        Duration::from_secs(15),
        active_rx,
    );
    let sleep = Arc::new(cueferryd::sleep::SleepTimer::new(out.clone()));
    let handler = Arc::new(
        DaemonHandler::new(mgr)
            .with_api(api)
            .with_hub(out.clone())
            .with_sleep(sleep.clone())
            .with_remote(RemoteRoute {
                soloist_hub,
                handle,
            }),
    );

    let _sleep = cueferryd::daemon::spawn_sleep(sleep, handler.clone());
    let dir = prepare_runtime_dir(&base).expect("the directory is usable");
    let lock = acquire_lock(&dir).expect("no other demo is running there");
    let listener = bind_socket(&dir, &lock).expect("the socket can be created");
    println!("{}", dir.join(SOCKET_NAME).display());
    serve(listener, handler, out, own_uid(), Duration::from_secs(30)).await;
}
