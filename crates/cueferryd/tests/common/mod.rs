//! Building blocks shared by the daemon integration tests. Each suite still decides how it wires its own handler,
//! backend and assertions; this module only holds the parts that were identical everywhere.
#![allow(dead_code)] // every test crate compiles this module but uses only some of it

use cueferry_core::api::ApiClient;
use cueferry_core::auth::TokenManager;
use cueferry_core::store::{MemoryStore, TokenStore};
use cueferry_core::token::{Tokens, http_client, unix_now};
use cueferryd::daemon::DaemonHandler;
use cueferryd::hub::Hub;
use cueferryd::runtime::{SOCKET_NAME, acquire_lock, bind_socket, own_uid, prepare_runtime_dir};
use cueferryd::server::serve;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::task::JoinHandle;
use wiremock::MockServer;

pub fn now() -> u64 {
    unix_now()
}

/// Tokens that are valid for an hour.
pub fn tokens(access: &str) -> Tokens {
    Tokens {
        access_token: access.into(),
        refresh_token: Some("R1".into()),
        expires_at: now() + 3600,
        scope: "s".into(),
        authorized_at: now(),
    }
}

/// A token manager over `store` whose token endpoint is the fake server.
pub fn token_manager(
    store: Arc<MemoryStore>,
    server: &MockServer,
) -> Arc<TokenManager<MemoryStore>> {
    Arc::new(TokenManager::new(
        store,
        http_client(),
        format!("{}/api/token", server.uri()),
        "CID".into(),
        Box::new(now),
    ))
}

pub fn api_client(
    mgr: &Arc<TokenManager<MemoryStore>>,
    server: &MockServer,
) -> Arc<ApiClient<MemoryStore>> {
    Arc::new(ApiClient::new(mgr.clone(), http_client(), server.uri()))
}

/// A logged-in token manager (access token `A1`) and an API client, both talking to the fake server.
pub fn logged_in(
    server: &MockServer,
) -> (Arc<TokenManager<MemoryStore>>, Arc<ApiClient<MemoryStore>>) {
    let store = Arc::new(MemoryStore::default());
    store.save(&tokens("A1")).unwrap();
    let mgr = token_manager(store, server);
    let api = api_client(&mgr, server);
    (mgr, api)
}

/// Serve `handler` and `hub` on a fresh socket in a temporary directory.
/// Keep the returned directory alive as long as the socket is used; abort the task to stop.
pub fn serve_on_socket(
    handler: Arc<DaemonHandler<MemoryStore>>,
    hub: Arc<Hub>,
) -> (tempfile::TempDir, PathBuf, JoinHandle<()>) {
    let base = tempfile::tempdir().unwrap();
    let dir = prepare_runtime_dir(base.path()).unwrap();
    let lock = acquire_lock(&dir).unwrap();
    let listener = bind_socket(&dir, &lock).unwrap();
    let task = tokio::spawn(async move {
        let _lock = lock;
        serve(listener, handler, hub, own_uid(), Duration::from_secs(5)).await;
    });
    (base, dir.join(SOCKET_NAME), task)
}
