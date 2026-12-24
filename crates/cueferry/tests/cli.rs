//! Integration tests for the CLI: check the output and exit codes against a real-socket cueferryd (with a fake Spotify).

use cueferry_core::api::ApiClient;
use cueferry_core::auth::TokenManager;
use cueferry_core::store::{MemoryStore, TokenStore};
use cueferry_core::token::Tokens;
use cueferryd::daemon::DaemonHandler;
use cueferryd::hub::Hub;
use cueferryd::login::{LoginConfig, LoginController};
use cueferryd::runtime::{SOCKET_NAME, acquire_lock, bind_socket, own_uid, prepare_runtime_dir};
use cueferryd::server::serve;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn now() -> u64 {
    cueferry_core::token::unix_now()
}

struct Env {
    _base: tempfile::TempDir,
    socket: PathBuf,
    hub: Arc<Hub>,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for Env {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn start(server: &MockServer, logged_in: bool) -> Env {
    start_with(server, logged_in, &[]).await
}

/// A logged-in daemon (the token has the scope `s`) that requires `required` scopes.
async fn start_with_scopes(server: &MockServer, required: &[&str]) -> Env {
    start_with(server, true, required).await
}

async fn start_with(server: &MockServer, logged_in: bool, required: &[&str]) -> Env {
    let store = Arc::new(MemoryStore::default());
    if logged_in {
        store
            .save(&Tokens {
                access_token: "A1".into(),
                refresh_token: Some("R1".into()),
                expires_at: now() + 3600,
                scope: "s".into(),
                authorized_at: now(),
            })
            .unwrap();
    }
    let mgr = Arc::new(TokenManager::new(
        store,
        cueferry_core::token::http_client(),
        format!("{}/api/token", server.uri()),
        "CID".into(),
        Box::new(now),
    ));
    let api = Arc::new(ApiClient::new(
        mgr.clone(),
        cueferry_core::token::http_client(),
        server.uri(),
    ));
    let login = Arc::new(LoginController::new(
        LoginConfig {
            client_id: "CID".into(),
            bind_addr: "127.0.0.1:0".into(),
            callback_path: "/callback".into(),
            token_endpoint: format!("{}/api/token", server.uri()),
            scopes: vec!["user-read-playback-state".into()],
            timeout: Duration::from_secs(10),
        },
        mgr.clone(),
        cueferry_core::token::http_client(),
    ));
    let handler = Arc::new(
        DaemonHandler::new(mgr)
            .with_api(api)
            .with_login(login)
            .with_required_scopes(required.iter().map(|s| s.to_string()).collect()),
    );
    let base = tempfile::tempdir().unwrap();
    let dir = prepare_runtime_dir(base.path()).unwrap();
    let lock = acquire_lock(&dir).unwrap();
    let listener = bind_socket(&dir, &lock).unwrap();
    let hub = Arc::new(Hub::new(1, json!({}), 16));
    let hub_for_serve = hub.clone();
    let task = tokio::spawn(async move {
        let _lock = lock;
        serve(
            listener,
            handler,
            hub_for_serve,
            own_uid(),
            Duration::from_secs(5),
        )
        .await;
    });
    Env {
        socket: dir.join(SOCKET_NAME),
        _base: base,
        hub,
        task,
    }
}

struct Out {
    code: i32,
    stdout: String,
    stderr: String,
}

async fn cueferry(env_socket: &std::path::Path, args: &[&str]) -> Out {
    cueferry_with_opener(env_socket, args, Box::new(|_| false)).await
}

async fn cueferry_with_opener(
    socket: &std::path::Path,
    args: &[&str],
    opener: Box<dyn Fn(&str) -> bool + Send + Sync>,
) -> Out {
    let mut out = Vec::new();
    let mut err = Vec::new();
    let argv: Vec<String> = std::iter::once("cueferry")
        .chain(args.iter().copied())
        .map(String::from)
        .collect();
    // An empty environment: doctor must not look at the developer's real settings.
    let code = cueferry::run_with_env(argv, socket, &|_| None, opener, &mut out, &mut err).await;
    Out {
        code,
        stdout: String::from_utf8(out).unwrap(),
        stderr: String::from_utf8(err).unwrap(),
    }
}

async fn mock_search(server: &MockServer) {
    Mock::given(method("GET"))
        .and(path("/search"))
        .and(query_param("q", "rise"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "tracks": {"items": [
                {"name": "rise", "uri": "spotify:track:2U", "artists": [{"name": "Origa"}]},
                {"name": "bare", "uri": "spotify:track:3X"}
            ]}
        })))
        .mount(server)
        .await;
}

#[tokio::test]
async fn search_prints_a_numbered_list() {
    let server = MockServer::start().await;
    mock_search(&server).await;
    let env = start(&server, true).await;
    let o = cueferry(&env.socket, &["search", "rise"]).await;
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert!(o.stdout.contains("1. rise"), "{}", o.stdout);
    assert!(o.stdout.contains("Origa"));
    assert!(o.stdout.contains("spotify:track:2U"));
    assert!(o.stdout.contains("2. bare"));
}

#[tokio::test]
async fn search_json_is_machine_readable() {
    let server = MockServer::start().await;
    mock_search(&server).await;
    let env = start(&server, true).await;
    let o = cueferry(&env.socket, &["--json", "search", "rise"]).await;
    assert_eq!(o.code, 0);
    let v: Value = serde_json::from_str(&o.stdout).unwrap();
    assert_eq!(v["items"][0]["uri"], "spotify:track:2U");
    assert!(o.stderr.is_empty(), "{}", o.stderr);
}

#[tokio::test]
async fn search_accepts_kind_limit_and_offset() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(query_param("type", "album"))
        .and(query_param("limit", "3"))
        .and(query_param("offset", "6"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"albums": {"items": []}})))
        .expect(1)
        .mount(&server)
        .await;
    let env = start(&server, true).await;
    let o = cueferry(
        &env.socket,
        &[
            "search", "x", "--kind", "album", "--limit", "3", "--offset", "6",
        ],
    )
    .await;
    assert_eq!(o.code, 0, "{}", o.stderr);
}

#[tokio::test]
async fn queue_add_confirms() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/me/player/queue"))
        .respond_with(ResponseTemplate::new(204))
        .expect(2) // once for humans and once for --json
        .mount(&server)
        .await;
    let env = start(&server, true).await;
    let o = cueferry(&env.socket, &["queue", "add", "spotify:track:2U"]).await;
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert!(o.stdout.contains("Added"), "{}", o.stdout);
    let o = cueferry(&env.socket, &["--json", "queue", "add", "spotify:track:2U"]).await;
    assert_eq!(
        serde_json::from_str::<Value>(&o.stdout).unwrap()["ok"],
        true
    );
}

#[tokio::test]
async fn failures_use_distinct_exit_codes_and_helpful_messages() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(404).set_body_json(json!({
            "error": {"status": 404, "message": "x", "reason": "NO_ACTIVE_DEVICE"}
        })))
        .mount(&server)
        .await;
    let env = start(&server, true).await;
    let o = cueferry(&env.socket, &["queue", "add", "spotify:track:2U"]).await;
    assert_eq!(
        o.code,
        cueferry_proto::ErrorCode::NoActiveDevice.exit_code()
    );
    assert!(o.stderr.contains("device"), "{}", o.stderr);
    assert!(o.stdout.is_empty());
}

#[tokio::test]
async fn not_logged_in_suggests_login() {
    let server = MockServer::start().await;
    let env = start(&server, false).await;
    let o = cueferry(&env.socket, &["search", "x"]).await;
    assert_eq!(
        o.code,
        cueferry_proto::ErrorCode::Unauthenticated.exit_code()
    );
    assert!(o.stderr.contains("cueferry login"), "{}", o.stderr);
}

#[tokio::test]
async fn daemon_not_running_is_reported_with_a_hint() {
    let dir = tempfile::tempdir().unwrap();
    let o = cueferry(&dir.path().join("none.sock"), &["search", "x"]).await;
    assert_eq!(o.code, cueferry_proto::ErrorCode::Unavailable.exit_code());
    assert!(o.stderr.contains("cueferryd"), "{}", o.stderr);
}

#[tokio::test]
async fn json_mode_reports_errors_as_json_on_stdout() {
    let server = MockServer::start().await;
    let env = start(&server, false).await;
    let o = cueferry(&env.socket, &["--json", "search", "x"]).await;
    assert_eq!(
        o.code,
        cueferry_proto::ErrorCode::Unauthenticated.exit_code()
    );
    let v: Value = serde_json::from_str(&o.stdout).unwrap();
    assert_eq!(v["error"]["code"], "unauthenticated");
}

#[tokio::test]
async fn device_list_marks_the_active_device() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/me/player/devices"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"devices": [
            {"id": "x", "name": "cueferry-soloist", "type": "Speaker", "is_active": true,
             "is_restricted": false, "volume_percent": 40},
            {"id": "y", "name": "tv", "type": "TV", "is_active": false,
             "is_restricted": false, "volume_percent": null}
        ]})))
        .mount(&server)
        .await;
    let env = start(&server, true).await;
    let o = cueferry(&env.socket, &["device", "list"]).await;
    assert_eq!(o.code, 0, "{}", o.stderr);
    let lines: Vec<&str> = o.stdout.lines().collect();
    assert!(
        lines[0].starts_with('*')
            && lines[0].contains("cueferry-soloist")
            && lines[0].contains("40%")
    );
    assert!(!lines[1].starts_with('*') && lines[1].contains("tv"));
    assert!(!o.stdout.contains('"'), "the device ID is not shown");
}

#[tokio::test]
async fn usage_errors_exit_with_one_and_help_exits_zero() {
    let dir = tempfile::tempdir().unwrap();
    let s = dir.path().join("none.sock");
    assert_eq!(cueferry(&s, &["nonsense"]).await.code, 1);
    assert_eq!(cueferry(&s, &["search"]).await.code, 1);
    assert_eq!(cueferry(&s, &["--help"]).await.code, 0);
}

#[tokio::test]
async fn version_prints_the_package_version_and_exits_zero() {
    let dir = tempfile::tempdir().unwrap();
    let s = dir.path().join("none.sock");
    let out = cueferry(&s, &["--version"]).await;
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert_eq!(
        out.stdout.trim(),
        format!("cueferry {}", env!("CARGO_PKG_VERSION"))
    );
}

#[tokio::test]
async fn the_help_describes_the_tool_as_a_client_for_spotify_not_as_a_spotify_product() {
    // Spotify's developer policy: a name or description may say "for Spotify", but must not read like Spotify's own product.
    let dir = tempfile::tempdir().unwrap();
    let s = dir.path().join("none.sock");
    let out = cueferry(&s, &["--help"]).await;
    assert!(out.stdout.contains("for Spotify"), "{}", out.stdout);
    assert!(!out.stdout.contains("Spotify CLI"), "{}", out.stdout);
}

/// One version for the whole workspace: every crate takes it from `[workspace.package]`, so a release changes one line.
#[test]
fn every_crate_takes_the_workspace_version() {
    let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut seen = 0;
    for entry in std::fs::read_dir(&crates).unwrap() {
        let manifest = entry.unwrap().path().join("Cargo.toml");
        let Ok(text) = std::fs::read_to_string(&manifest) else {
            continue;
        };
        seen += 1;
        assert!(
            text.contains("version.workspace = true"),
            "{} has its own version",
            manifest.display()
        );
        // Path dependencies need no version of their own (nothing is published).
        for line in text.lines().filter(|l| l.contains("path = \"../")) {
            assert!(!line.contains("version"), "{}: {line}", manifest.display());
        }
    }
    assert!(seen >= 5, "found only {seen} crates");
}

#[tokio::test]
async fn login_opens_the_browser_and_waits_for_completion() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": "NEW-A", "expires_in": 3600, "refresh_token": "NEW-R", "scope": "s"
        })))
        .mount(&server)
        .await;
    let env = start(&server, false).await;
    // In place of a browser, call the callback of the URL it is given.
    let opener: Box<dyn Fn(&str) -> bool + Send + Sync> = Box::new(|url| {
        let u = url::Url::parse(url).unwrap();
        let get = |k: &str| u.query_pairs().find(|(n, _)| n == k).unwrap().1.to_string();
        let target = format!("{}?code=CODE&state={}", get("redirect_uri"), get("state"));
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            rt.block_on(async { reqwest::get(&target).await.unwrap() });
        });
        true
    });
    let o = cueferry_with_opener(&env.socket, &["login"], opener).await;
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert!(o.stdout.contains("Logged in"), "{}", o.stdout);
    assert!(!o.stdout.contains("client_id") && !o.stdout.contains("accounts.spotify.com"));
    let o = cueferry(&env.socket, &["status"]).await;
    assert_eq!(o.code, 0);
}

#[tokio::test]
async fn out_of_range_limit_and_offset_are_rejected_not_silently_clamped() {
    let dir = tempfile::tempdir().unwrap();
    let s = dir.path().join("none.sock");
    for args in [
        vec!["search", "x", "--limit", "50"],
        vec!["search", "x", "--limit", "0"],
        vec!["search", "x", "--offset", "991"],
    ] {
        let o = cueferry(&s, &args).await;
        assert_eq!(o.code, 1, "{args:?}: {}", o.stderr);
    }
}

#[tokio::test]
async fn search_numbers_are_per_page_even_when_items_are_dropped() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "tracks": {"items": [null, {"name": "a", "uri": "spotify:track:1"}]}
        })))
        .mount(&server)
        .await;
    let env = start(&server, true).await;
    let o = cueferry(&env.socket, &["search", "x", "--offset", "10"]).await;
    assert!(o.stdout.starts_with("11. a"), "{}", o.stdout);
}

#[test]
fn url_file_is_private_even_if_an_old_world_readable_file_exists() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("cueferry-login-url");
    std::fs::write(&p, "OLD").unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o644)).unwrap();
    let written = cueferry::write_url_file(dir.path(), "https://example/?x=1").unwrap();
    assert_eq!(written, p);
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "https://example/?x=1");
    assert_eq!(
        std::fs::metadata(&p).unwrap().permissions().mode() & 0o777,
        0o600
    );
}

/// If the login state stays idle (for example cueferryd restarted), fail instead of waiting forever.
struct IdleLogin;
impl cueferryd::server::Handler for IdleLogin {
    async fn handle(
        &self,
        req: cueferry_proto::Request,
    ) -> Result<Value, (cueferry_proto::ErrorCode, String)> {
        match req.method.as_str() {
            "auth.login_start" => Ok(json!({"url": "https://accounts.spotify.com/authorize?x=1"})),
            "auth.login_status" => Ok(json!({"state": "idle"})),
            _ => Err((cueferry_proto::ErrorCode::UnknownMethod, "x".into())),
        }
    }
}

#[tokio::test]
async fn login_fails_fast_when_the_daemon_forgot_the_attempt() {
    let base = tempfile::tempdir().unwrap();
    let dir = prepare_runtime_dir(base.path()).unwrap();
    let lock = acquire_lock(&dir).unwrap();
    let listener = bind_socket(&dir, &lock).unwrap();
    let hub = Arc::new(Hub::new(1, json!({}), 4));
    let task = tokio::spawn(async move {
        let _lock = lock;
        serve(
            listener,
            Arc::new(IdleLogin),
            hub,
            own_uid(),
            Duration::from_secs(5),
        )
        .await;
    });
    let started = std::time::Instant::now();
    // The opener "succeeds", so no URL file is needed and the runtime directory of this machine plays no part.
    let o = cueferry_with_opener(&dir.join(SOCKET_NAME), &["login"], Box::new(|_| true)).await;
    task.abort();
    assert_ne!(o.code, 0);
    assert!(
        o.stderr.contains("login attempt was lost"),
        "stderr: {}",
        o.stderr
    );
    assert!(started.elapsed() < Duration::from_secs(5));
}

/// A fake cueferryd that records the requests it receives.
struct Recorder(Arc<std::sync::Mutex<Vec<(String, Value)>>>, Value);
impl cueferryd::server::Handler for Recorder {
    async fn handle(
        &self,
        req: cueferry_proto::Request,
    ) -> Result<Value, (cueferry_proto::ErrorCode, String)> {
        self.0
            .lock()
            .unwrap()
            .push((req.method.clone(), req.params.clone()));
        Ok(self.1.clone())
    }
}

async fn recorder() -> (
    tempfile::TempDir,
    PathBuf,
    Arc<std::sync::Mutex<Vec<(String, Value)>>>,
    tokio::task::JoinHandle<()>,
) {
    recorder_with(json!({})).await
}

async fn recorder_with(
    reply: Value,
) -> (
    tempfile::TempDir,
    PathBuf,
    Arc<std::sync::Mutex<Vec<(String, Value)>>>,
    tokio::task::JoinHandle<()>,
) {
    let base = tempfile::tempdir().unwrap();
    let dir = prepare_runtime_dir(base.path()).unwrap();
    let lock = acquire_lock(&dir).unwrap();
    let listener = bind_socket(&dir, &lock).unwrap();
    let log = Arc::new(std::sync::Mutex::new(Vec::new()));
    let hub = Arc::new(Hub::new(1, json!({}), 4));
    let h = Arc::new(Recorder(log.clone(), reply));
    let task = tokio::spawn(async move {
        let _lock = lock;
        serve(listener, h, hub, own_uid(), Duration::from_secs(5)).await;
    });
    (base, dir.join(SOCKET_NAME), log, task)
}

#[tokio::test]
async fn playback_commands_map_to_ipc_methods() {
    let (_b, socket, log, task) = recorder().await;
    for args in [
        vec!["play"],
        vec!["play", "spotify:track:2U"],
        vec!["pause"],
        vec!["next"],
        vec!["prev"],
        vec!["seek", "90"],
        vec!["vol", "55"],
        vec!["shuffle", "on"],
        vec!["repeat", "track"],
        vec!["device", "use", "cueferry-soloist"],
    ] {
        let o = cueferry(&socket, &args).await;
        assert_eq!(o.code, 0, "{args:?}: {}", o.stderr);
    }
    let got = log.lock().unwrap().clone();
    let expect: Vec<(&str, Value)> = vec![
        ("playback.play", json!({})),
        ("playback.play", json!({"uri": "spotify:track:2U"})),
        ("playback.pause", json!({})),
        ("playback.next", json!({})),
        ("playback.prev", json!({})),
        ("playback.seek", json!({"position_ms": 90000})),
        ("playback.volume", json!({"volume": 55})),
        ("playback.shuffle", json!({"enabled": true})),
        ("playback.repeat", json!({"mode": "track"})),
        ("device.use", json!({"name": "cueferry-soloist"})),
    ];
    assert_eq!(got.len(), expect.len());
    for ((m, p), (em, ep)) in got.iter().zip(expect) {
        assert_eq!((m.as_str(), p), (em, &ep));
    }
    task.abort();
}

#[tokio::test]
async fn playback_arguments_are_validated_by_the_cli() {
    let dir = tempfile::tempdir().unwrap();
    let s = dir.path().join("none.sock");
    for args in [
        vec!["vol", "101"],
        vec!["vol", "-1"],
        vec!["shuffle", "maybe"],
        vec!["repeat", "sometimes"],
        vec!["seek", "abc"],
    ] {
        assert_eq!(cueferry(&s, &args).await.code, 1, "{args:?}");
    }
}

fn calls(log: &Arc<std::sync::Mutex<Vec<(String, Value)>>>) -> Vec<(String, Value)> {
    log.lock().unwrap().clone()
}

#[tokio::test]
async fn playlist_list_and_show_print_names_ids_and_original_positions() {
    let (_b, socket, _log, task) = recorder_with(json!({"total": 2, "items": [
        {"id": "p1", "name": "mix", "uri": "spotify:playlist:p1", "public": false,
         "collaborative": false, "owner_id": "me", "owner_name": "Me", "total_items": 3,
         "snapshot_id": "S", "readable": true},
        {"id": "p2", "name": "shared", "uri": "spotify:playlist:p2", "public": true,
         "collaborative": true, "owner_id": "x", "owner_name": "X", "total_items": null,
         "snapshot_id": null, "readable": true},
        {"id": "p3", "name": "followed", "uri": "spotify:playlist:p3", "public": true,
         "collaborative": false, "owner_id": "y", "owner_name": "Y", "total_items": 9,
         "snapshot_id": null, "readable": false},
        {"id": "p4", "name": "unknown", "uri": "spotify:playlist:p4", "public": true,
         "collaborative": false, "owner_id": "y", "owner_name": "Y", "total_items": 9,
         "snapshot_id": null, "readable": null}
    ]}))
    .await;
    let o = cueferry(&socket, &["playlist", "list"]).await;
    assert_eq!(o.code, 0, "{}", o.stderr);
    // Mark only the ones whose contents cannot be read (do not mark ones that cannot be decided).
    let line = |name: &str| {
        o.stdout
            .lines()
            .find(|l| l.contains(name))
            .unwrap()
            .to_string()
    };
    assert!(line("followed").contains("not readable"), "{}", o.stdout);
    assert!(!line("mix").contains("not readable"));
    assert!(!line("shared").contains("not readable"));
    assert!(!line("unknown").contains("not readable"));
    assert!(
        o.stdout.contains("mix") && o.stdout.contains("p1") && o.stdout.contains("3"),
        "{}",
        o.stdout
    );
    assert!(
        o.stdout.contains("private") && o.stdout.contains("public"),
        "{}",
        o.stdout
    );
    task.abort();

    // Even when items were skipped, show the original position (position + 1).
    let (_b, socket, _log, task) = recorder_with(json!({"total": 4, "items": [
        {"position": 0, "name": "a", "uri": "spotify:track:1", "detail": "A"},
        {"position": 3, "name": "d", "uri": "spotify:track:4", "detail": null}
    ]}))
    .await;
    let o = cueferry(&socket, &["playlist", "show", "p1"]).await;
    assert!(o.stdout.contains("1. a"), "{}", o.stdout);
    assert!(o.stdout.contains("4. d"), "{}", o.stdout);
    assert!(o.stdout.contains("4 in total"), "{}", o.stdout);
    task.abort();
}

#[tokio::test]
async fn playlist_add_maps_arguments() {
    let (_b, socket, log, task) = recorder_with(json!({"snapshot_id": "S2"})).await;
    let o = cueferry(
        &socket,
        &[
            "playlist",
            "add",
            "p1",
            "spotify:track:1",
            "spotify:track:2",
            "--position",
            "1",
        ],
    )
    .await;
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert_eq!(
        calls(&log),
        vec![(
            "playlist.add".to_string(),
            json!({"id": "p1", "uris": ["spotify:track:1", "spotify:track:2"], "position": 0})
        )]
    );
    task.abort();
}

#[tokio::test]
async fn destructive_commands_require_yes_and_do_nothing_without_it() {
    let (_b, socket, log, task) = recorder_with(json!({"snapshot_id": "S"})).await;
    for args in [
        vec!["playlist", "remove", "p1", "spotify:track:1"],
        vec!["library", "remove", "spotify:track:1"],
        vec!["playlist", "delete", "p1"],
    ] {
        let o = cueferry(&socket, &args).await;
        assert_eq!(o.code, 1, "{args:?}");
        assert!(o.stderr.contains("--yes"), "{}", o.stderr);
    }
    assert!(calls(&log).is_empty(), "it was called without confirmation");
    let o = cueferry(
        &socket,
        &["playlist", "remove", "p1", "spotify:track:1", "--yes"],
    )
    .await;
    assert_eq!(o.code, 0, "{}", o.stderr);
    let o = cueferry(&socket, &["library", "remove", "spotify:track:1", "--yes"]).await;
    assert_eq!(o.code, 0, "{}", o.stderr);
    let got = calls(&log);
    assert_eq!(got[0].0, "playlist.remove");
    assert_eq!(got[1].0, "library.remove");
    task.abort();
}

#[tokio::test]
async fn playlist_move_converts_one_based_positions() {
    let (_b, socket, log, task) = recorder_with(json!({"snapshot_id": "S"})).await;
    let o = cueferry(&socket, &["playlist", "move", "p1", "3", "1"]).await;
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert_eq!(
        calls(&log)[0],
        (
            "playlist.move".to_string(),
            json!({"id": "p1", "from": 2, "to": 0, "count": 1})
        )
    );
    assert_eq!(
        cueferry(&socket, &["playlist", "move", "p1", "0", "1"])
            .await
            .code,
        1
    );
    task.abort();
}

#[tokio::test]
async fn playlist_create_requires_an_explicit_visibility() {
    let (_b, socket, log, task) = recorder_with(json!({
        "id": "n1", "name": "x", "uri": "spotify:playlist:n1", "public": false,
        "collaborative": false
    }))
    .await;
    assert_eq!(
        cueferry(&socket, &["playlist", "create", "x"]).await.code,
        1
    );
    assert_eq!(
        cueferry(
            &socket,
            &["playlist", "create", "x", "--public", "--private"]
        )
        .await
        .code,
        1
    );
    assert!(calls(&log).is_empty());
    let o = cueferry(&socket, &["playlist", "create", "x", "--private"]).await;
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert!(o.stdout.contains("private"), "{}", o.stdout);
    let o = cueferry(
        &socket,
        &["playlist", "create", "y", "--public", "--description", "d"],
    )
    .await;
    assert_eq!(o.code, 0);
    let got = calls(&log);
    assert_eq!(got[0].1, json!({"name": "x", "public": false}));
    assert_eq!(
        got[1].1,
        json!({"name": "y", "public": true, "description": "d"})
    );
    task.abort();
}

#[tokio::test]
async fn library_commands_map_to_ipc() {
    let (_b, socket, log, task) = recorder_with(json!({"total": 1, "items": [
        {"name": "t", "uri": "spotify:track:1", "detail": "A"}
    ]}))
    .await;
    let o = cueferry(&socket, &["library", "list", "--limit", "5"]).await;
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert!(o.stdout.contains("1. t — A"), "{}", o.stdout);
    assert_eq!(
        cueferry(
            &socket,
            &["library", "save", "spotify:track:1", "spotify:track:2"]
        )
        .await
        .code,
        0
    );
    let got = calls(&log);
    assert_eq!(
        got[0],
        ("library.list".to_string(), json!({"limit": 5, "offset": 0}))
    );
    assert_eq!(
        got[1],
        (
            "library.save".to_string(),
            json!({"uris": ["spotify:track:1", "spotify:track:2"]})
        )
    );
    task.abort();
}

#[tokio::test]
async fn list_numbers_continue_across_pages_using_the_offset() {
    let (_b, socket, _log, task) = recorder_with(json!({"total": 99, "items": [
        {"id": "p1", "name": "mix", "uri": "spotify:playlist:p1", "public": false,
         "collaborative": false, "total_items": 3},
        {"name": "t", "uri": "spotify:track:1", "detail": null}
    ]}))
    .await;
    let o = cueferry(&socket, &["playlist", "list", "--offset", "20"]).await;
    assert!(o.stdout.contains("21. mix"), "{}", o.stdout);
    let o = cueferry(&socket, &["library", "list", "--offset", "40"]).await;
    assert!(o.stdout.contains("41. "), "{}", o.stdout);
    task.abort();
}

#[tokio::test]
async fn json_mode_reports_the_missing_yes_as_json_on_stdout() {
    let (_b, socket, log, task) = recorder().await;
    let o = cueferry(
        &socket,
        &["--json", "playlist", "remove", "p1", "spotify:track:1"],
    )
    .await;
    assert_eq!(o.code, 1);
    let v: Value = serde_json::from_str(&o.stdout).unwrap();
    assert_eq!(v["error"]["code"], "bad_request");
    assert!(v["error"]["message"].as_str().unwrap().contains("--yes"));
    assert!(calls(&log).is_empty());
    task.abort();
}

fn status_json(level: &str, days: i64) -> Value {
    json!({
        "cueferryd_version": "0.0.0", "generation": 7, "logged_in": true,
        "backend": {"connected": true, "device_name": "cueferry-soloist", "is_active": true},
        "soloist": {"version": "soloist 1.4", "expires": "2027-02-25", "days_remaining": days, "level": level}
    })
}

#[tokio::test]
async fn doctor_prints_a_checklist_and_warns_when_soloist_expires_soon() {
    let (_b, socket, _log, task) = recorder_with(status_json("soon", 9)).await;
    let o = cueferry(&socket, &["doctor"]).await;
    assert_eq!(o.code, 0, "{}", o.stderr);
    for want in ["cueferryd", "Login", "cueferry-soloist", "2027-02-25", "9"] {
        assert!(o.stdout.contains(want), "{want}: {}", o.stdout);
    }
    assert!(o.stdout.contains("warning"), "{}", o.stdout);
    task.abort();
}

#[tokio::test]
async fn doctor_shows_which_soloist_file_the_daemon_uses() {
    let mut st = status_json("ok", 80);
    st["soloist"]["path"] = json!("/opt/test/soloist");
    let (_b, socket, _log, task) = recorder_with(st).await;
    let o = cueferry(&socket, &["doctor"]).await;
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert!(o.stdout.contains("/opt/test/soloist"), "{}", o.stdout);
    task.abort();
}

#[tokio::test]
async fn doctor_reports_expired_and_problems_with_a_non_zero_exit() {
    let (_b, socket, _log, task) = recorder_with(status_json("expired", -3)).await;
    let o = cueferry(&socket, &["doctor"]).await;
    assert_ne!(o.code, 0);
    assert!(o.stdout.contains("expired"), "{}", o.stdout);
    task.abort();

    let mut st = status_json("ok", 80);
    st["logged_in"] = json!(false);
    st["backend"]["connected"] = json!(false);
    let (_b, socket, _log, task) = recorder_with(st).await;
    let o = cueferry(&socket, &["doctor"]).await;
    assert_ne!(o.code, 0);
    assert!(o.stdout.contains("not logged in"), "{}", o.stdout);
    assert!(o.stdout.contains("not connected"), "{}", o.stdout);
    task.abort();
}

#[tokio::test]
async fn doctor_when_everything_is_fine_exits_zero_and_json_passes_through() {
    let (_b, socket, _log, task) = recorder_with(status_json("ok", 80)).await;
    let o = cueferry(&socket, &["doctor"]).await;
    assert_eq!(o.code, 0);
    assert!(!o.stdout.contains("warning"), "{}", o.stdout);
    let o = cueferry(&socket, &["--json", "doctor"]).await;
    assert_eq!(
        serde_json::from_str::<Value>(&o.stdout).unwrap()["generation"],
        7
    );
    task.abort();
}

#[tokio::test]
async fn doctor_without_sptd_explains_how_to_start_it() {
    let dir = tempfile::tempdir().unwrap();
    let o = cueferry(&dir.path().join("none.sock"), &["doctor"]).await;
    assert_eq!(o.code, cueferry_proto::ErrorCode::Unavailable.exit_code());
    assert!(o.stderr.contains("cueferryd"), "{}", o.stderr);
}

/// Run with a fixed environment (for the settings checks of `doctor`).
async fn cueferry_env(socket: &std::path::Path, args: &[&str], env: &[(&str, &str)]) -> Out {
    let env: std::collections::HashMap<String, String> = env
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    let mut out = Vec::new();
    let mut err = Vec::new();
    let argv: Vec<String> = std::iter::once("cueferry")
        .chain(args.iter().copied())
        .map(String::from)
        .collect();
    let get = move |k: &str| env.get(k).cloned();
    let code =
        cueferry::run_with_env(argv, socket, &get, Box::new(|_| false), &mut out, &mut err).await;
    Out {
        code,
        stdout: String::from_utf8(out).unwrap(),
        stderr: String::from_utf8(err).unwrap(),
    }
}

fn config_home(client_id: Option<(&str, u32)>, api_key: bool) -> tempfile::TempDir {
    use std::os::unix::fs::PermissionsExt;
    let t = tempfile::tempdir().unwrap();
    let d = t.path().join("cueferry");
    std::fs::create_dir_all(&d).unwrap();
    std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o700)).unwrap();
    if let Some((body, mode)) = client_id {
        let f = d.join("client_id.txt");
        std::fs::write(&f, body).unwrap();
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(mode)).unwrap();
    }
    if api_key {
        std::fs::write(d.join("api_key.txt"), "dummy-key\n").unwrap();
    }
    t
}

#[tokio::test]
async fn doctor_without_cueferryd_and_without_a_client_id_explains_how_to_set_it_up() {
    let t = config_home(None, false);
    let base = t.path().display().to_string();
    let dir = tempfile::tempdir().unwrap();
    let o = cueferry_env(
        &dir.path().join("none.sock"),
        &["doctor"],
        &[("XDG_CONFIG_HOME", &base)],
    )
    .await;
    // The exit code stays that of "cueferryd is not running".
    assert_eq!(o.code, cueferry_proto::ErrorCode::Unavailable.exit_code());
    assert!(o.stdout.contains("NG"), "{}", o.stdout);
    assert!(o.stdout.contains("Client ID"), "{}", o.stdout);
    assert!(o.stdout.contains("client_id.txt"), "{}", o.stdout);
    assert!(o.stdout.contains("CUEFERRY_CLIENT_ID"), "{}", o.stdout);
}

#[tokio::test]
async fn doctor_with_a_running_cueferryd_does_not_call_a_missing_client_id_a_problem() {
    // The daemon may have been given the Client ID in an environment this shell does not have (a systemd drop-in).
    let t = config_home(None, false);
    let base = t.path().display().to_string();
    let (_b, socket, _log, task) = recorder_with(status_json("ok", 80)).await;
    let o = cueferry_env(&socket, &["doctor"], &[("XDG_CONFIG_HOME", &base)]).await;
    assert_eq!(o.code, 0, "{}{}", o.stdout, o.stderr);
    assert!(!o.stdout.contains("NG  Client ID"), "{}", o.stdout);
    task.abort();
}

#[tokio::test]
async fn doctor_names_the_client_id_source_but_never_prints_the_value() {
    let t = config_home(Some(("TOPSECRETVALUE\n", 0o600)), false);
    let base = t.path().display().to_string();
    let (_b, socket, _log, task) = recorder_with(status_json("ok", 80)).await;
    let o = cueferry_env(&socket, &["doctor"], &[("XDG_CONFIG_HOME", &base)]).await;
    assert_eq!(o.code, 0);
    assert!(o.stdout.contains("OK  Client ID"), "{}", o.stdout);
    assert!(o.stdout.contains("client_id.txt"), "{}", o.stdout);
    assert!(!o.stdout.contains("TOPSECRET"), "{}", o.stdout);

    let o = cueferry_env(
        &socket,
        &["doctor"],
        &[
            ("XDG_CONFIG_HOME", &base),
            ("CUEFERRY_CLIENT_ID", "ENVSECRETVALUE"),
        ],
    )
    .await;
    assert!(o.stdout.contains("CUEFERRY_CLIENT_ID"), "{}", o.stdout);
    assert!(!o.stdout.contains("ENVSECRET"), "{}", o.stdout);
    task.abort();
}

#[tokio::test]
async fn doctor_warns_about_loose_permissions_and_a_leftover_api_key_without_failing() {
    let t = config_home(Some(("abc\n", 0o644)), true);
    let base = t.path().display().to_string();
    let (_b, socket, _log, task) = recorder_with(status_json("ok", 80)).await;
    let o = cueferry_env(&socket, &["doctor"], &[("XDG_CONFIG_HOME", &base)]).await;
    assert_eq!(o.code, 0, "{}", o.stdout);
    assert!(o.stdout.contains("644"), "{}", o.stdout);
    assert!(o.stdout.contains("chmod 600"), "{}", o.stdout);
    assert!(o.stdout.contains("api_key.txt"), "{}", o.stdout);
    assert!(o.stdout.contains("deleted"), "{}", o.stdout);
    assert!(!o.stdout.contains("dummy-key"), "{}", o.stdout);
    task.abort();
}

#[tokio::test]
async fn doctor_json_has_a_config_object_without_values() {
    let t = config_home(Some(("TOPSECRETVALUE\n", 0o644)), true);
    let base = t.path().display().to_string();
    let (_b, socket, _log, task) = recorder_with(status_json("ok", 80)).await;
    let o = cueferry_env(
        &socket,
        &["--json", "doctor"],
        &[("XDG_CONFIG_HOME", &base)],
    )
    .await;
    let v: Value = serde_json::from_str(&o.stdout).unwrap();
    assert_eq!(v["generation"], 7);
    assert_eq!(v["config"]["client_id"]["source"], "file");
    assert_eq!(v["config"]["leftover_api_key"], true);
    assert_eq!(v["config"]["loose_modes"].as_array().unwrap().len(), 1);
    assert!(!o.stdout.contains("TOPSECRET"), "{}", o.stdout);
    task.abort();
}

#[tokio::test]
async fn completions_are_generated_for_each_shell() {
    let dir = tempfile::tempdir().unwrap();
    let s = dir.path().join("none.sock");
    for shell in ["bash", "zsh", "fish"] {
        let o = cueferry(&s, &["completions", shell]).await;
        assert_eq!(o.code, 0, "{shell}: {}", o.stderr);
        assert!(o.stdout.contains("playlist"), "{shell}");
        assert!(o.stdout.contains("cueferry"), "{shell}");
    }
    assert_eq!(cueferry(&s, &["completions", "nushell"]).await.code, 1);
}

#[tokio::test]
async fn doctor_shows_the_supervised_soloist_process_state() {
    for (state, want, code_zero) in [
        ("running", "managed", true),
        ("restarting", "restart", true),
        ("expired", "expired", false),
    ] {
        let mut st = status_json("ok", 80);
        st["supervisor"] = json!(state);
        let (_b, socket, _log, task) = recorder_with(st).await;
        let o = cueferry(&socket, &["doctor"]).await;
        assert!(o.stdout.contains(want), "{state}: {}", o.stdout);
        assert_eq!(o.code == 0, code_zero, "{state}: {}", o.stdout);
        task.abort();
    }
}

#[tokio::test]
async fn doctor_does_not_blame_the_login_for_an_auth_outage_and_shows_the_spawn_error() {
    let mut st = status_json("ok", 80);
    st["logged_in"] = Value::Null;
    st["auth_problem"] = json!("Cannot reach the Spotify auth server");
    st["supervisor"] = json!("restarting");
    st["supervisor_error"] = json!("executable not found");
    let (_b, socket, _log, task) = recorder_with(st).await;
    let o = cueferry(&socket, &["doctor"]).await;
    assert_ne!(o.code, 0);
    assert!(!o.stdout.contains("not logged in"), "{}", o.stdout);
    assert!(o.stdout.contains("cannot determine"), "{}", o.stdout);
    assert!(o.stdout.contains("auth server"), "{}", o.stdout);
    assert!(o.stdout.contains("executable not found"), "{}", o.stdout);
    task.abort();
}

#[tokio::test]
async fn doctor_notes_an_externally_started_soloist() {
    let mut st = status_json("ok", 80);
    st["supervisor"] = json!("external");
    let (_b, socket, _log, task) = recorder_with(st).await;
    let o = cueferry(&socket, &["doctor"]).await;
    assert_eq!(o.code, 0, "{}", o.stdout);
    assert!(o.stdout.contains("another Soloist"), "{}", o.stdout);
    task.abort();
}

#[tokio::test]
async fn showing_a_playlist_that_is_not_readable_points_to_playing_it_not_to_login() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/playlists/other/items"))
        .respond_with(
            ResponseTemplate::new(403)
                .set_body_json(json!({"error": {"status": 403, "message": "Forbidden"}})),
        )
        .mount(&server)
        .await;
    let env = start(&server, true).await;
    let o = cueferry(&env.socket, &["playlist", "show", "other"]).await;
    assert_eq!(
        o.code,
        cueferry_proto::ErrorCode::ContentUnavailable.exit_code()
    );
    assert!(
        o.stderr.contains("cueferry play spotify:playlist:other"),
        "{}",
        o.stderr
    );
    assert!(
        !o.stderr.contains("cueferry login"),
        "a re-login is irrelevant: {}",
        o.stderr
    );
    let j = cueferry(&env.socket, &["--json", "playlist", "show", "other"]).await;
    let v: Value = serde_json::from_str(&j.stdout).unwrap();
    assert_eq!(v["error"]["code"], "content_unavailable");
}

#[tokio::test]
async fn a_scope_error_still_suggests_logging_in_again() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/playlists/mine/items"))
        .respond_with(ResponseTemplate::new(403).set_body_json(
            json!({"error": {"status": 403, "message": "Insufficient client scope"}}),
        ))
        .mount(&server)
        .await;
    let env = start(&server, true).await;
    let o = cueferry(&env.socket, &["playlist", "show", "mine"]).await;
    assert_eq!(o.code, cueferry_proto::ErrorCode::Forbidden.exit_code());
    assert!(o.stderr.contains("cueferry login"), "{}", o.stderr);
}

#[tokio::test]
async fn a_refusal_that_is_not_about_scopes_does_not_suggest_logging_in_again() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/me/following"))
        .respond_with(ResponseTemplate::new(403).set_body_json(
            json!({"error": {"status": 403, "message": "Player command failed: Restriction violated"}}),
        ))
        .mount(&server)
        .await;
    let env = start(&server, true).await;
    let o = cueferry(&env.socket, &["library", "artists"]).await;
    assert_eq!(o.code, 73);
    assert!(o.stderr.contains("Restriction violated"), "{}", o.stderr);
    assert!(!o.stderr.contains("cueferry login"), "{}", o.stderr);
}

fn playing_state() -> Value {
    json!({
        "connected": true, "logged_in": true, "is_active": true,
        "device_name": "cueferry-soloist", "status": "paused",
        "track": {"uri": "spotify:track:2U", "name": "rise", "artists": ["Origa"],
                  "album": "Ghost in the Shell", "duration_ms": 200_000},
        "position_ms": 65_000, "position_ts_ms": 1_000, "speed": 0.0,
        "volume": 40, "shuffle": true, "repeat": "context",
        "queue": [
            {"uri": "spotify:track:3X", "name": "bare", "artists": ["A", "B"], "album": null, "duration_ms": 90_000},
            {"uri": "spotify:track:4Y", "name": "next one", "artists": [], "album": "Alb", "duration_ms": 61_000}
        ],
        "control": "soloist"
    })
}

#[tokio::test]
async fn now_prints_the_current_track_and_device() {
    let server = MockServer::start().await;
    let env = start(&server, true).await;
    env.hub.publish(playing_state());
    let o = cueferry(&env.socket, &["now"]).await;
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert!(o.stdout.contains("rise"), "{}", o.stdout);
    assert!(o.stdout.contains("Origa"));
    assert!(o.stdout.contains("Ghost in the Shell"));
    assert!(o.stdout.contains("1:05"), "elapsed position: {}", o.stdout);
    assert!(o.stdout.contains("3:20"), "duration: {}", o.stdout);
    assert!(o.stdout.contains("cueferry-soloist"));
    assert!(o.stdout.contains("40"), "volume: {}", o.stdout);
}

#[tokio::test]
async fn now_json_has_the_state_and_the_elapsed_time() {
    let server = MockServer::start().await;
    let env = start(&server, true).await;
    env.hub.publish(playing_state());
    let o = cueferry(&env.socket, &["--json", "now"]).await;
    assert_eq!(o.code, 0, "{}", o.stderr);
    let v: Value = serde_json::from_str(o.stdout.trim()).unwrap();
    assert_eq!(v["track"]["name"], "rise");
    assert_eq!(v["status"], "paused");
    assert_eq!(v["elapsed_ms"], 65_000);
    assert_eq!(v["volume"], 40);
    assert_eq!(v["control"], "soloist");
}

#[tokio::test]
async fn now_says_so_when_nothing_is_playing() {
    let server = MockServer::start().await;
    let env = start(&server, true).await;
    env.hub
        .publish(json!({"connected": true, "status": "", "track": null, "queue": []}));
    let o = cueferry(&env.socket, &["now"]).await;
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert!(!o.stdout.trim().is_empty());
    assert!(!o.stdout.contains("rise"));
    let j = cueferry(&env.socket, &["--json", "now"]).await;
    let v: Value = serde_json::from_str(j.stdout.trim()).unwrap();
    assert!(v["track"].is_null());
    assert_eq!(v["elapsed_ms"], 0);
}

#[tokio::test]
async fn now_without_cueferryd_exits_70() {
    let o = cueferry(std::path::Path::new("/nonexistent/cueferry.sock"), &["now"]).await;
    assert_eq!(o.code, 70);
}

#[tokio::test]
async fn queue_show_lists_the_upcoming_tracks_in_order() {
    let server = MockServer::start().await;
    let env = start(&server, true).await;
    env.hub.publish(playing_state());
    let o = cueferry(&env.socket, &["queue", "show"]).await;
    assert_eq!(o.code, 0, "{}", o.stderr);
    let l1 = o.stdout.find("1. bare").expect(&o.stdout);
    let l2 = o.stdout.find("2. next one").expect(&o.stdout);
    assert!(l1 < l2);
    assert!(o.stdout.contains("A, B"));
    assert!(o.stdout.contains("spotify:track:4Y"));
}

#[tokio::test]
async fn queue_show_json_and_empty_queue() {
    let server = MockServer::start().await;
    let env = start(&server, true).await;
    env.hub.publish(playing_state());
    let o = cueferry(&env.socket, &["--json", "queue", "show"]).await;
    let v: Value = serde_json::from_str(o.stdout.trim()).unwrap();
    assert_eq!(v["items"].as_array().unwrap().len(), 2);
    assert_eq!(v["items"][0]["uri"], "spotify:track:3X");
    assert_eq!(v["items"][1]["name"], "next one");

    env.hub.publish(json!({"track": null, "queue": []}));
    let e = cueferry(&env.socket, &["--json", "queue", "show"]).await;
    let v: Value = serde_json::from_str(e.stdout.trim()).unwrap();
    assert_eq!(v["items"], json!([]));
    let t = cueferry(&env.socket, &["queue", "show"]).await;
    assert_eq!(t.code, 0);
    assert!(
        !t.stdout.trim().is_empty(),
        "a note that the queue is empty"
    );
}

/// `watch --count N` prints the current state first, then one line per change, and stops after N lines.
#[tokio::test]
async fn watch_json_streams_the_snapshot_and_then_the_changes() {
    let server = MockServer::start().await;
    let env = start(&server, true).await;
    env.hub.publish(playing_state());
    let socket = env.socket.clone();
    let run =
        tokio::spawn(async move { cueferry(&socket, &["--json", "watch", "--count", "3"]).await });
    // Keep changing the state until the watcher has seen enough (it may subscribe late).
    let mut n = 0u64;
    let o = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if run.is_finished() {
                return run.await.unwrap();
            }
            n += 1;
            let mut st = playing_state();
            st["volume"] = json!(n % 100);
            env.hub.publish(st);
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .expect("watch should stop by itself after --count lines");
    assert_eq!(o.code, 0, "{}", o.stderr);
    let lines: Vec<Value> = o
        .stdout
        .lines()
        .map(|l| serde_json::from_str(l).expect(l))
        .collect();
    assert_eq!(lines.len(), 3, "{}", o.stdout);
    assert!(lines.iter().all(|v| v["track"]["name"] == "rise"));
    assert!(lines.iter().all(|v| v.get("elapsed_ms").is_some()));
}

#[tokio::test]
async fn watch_without_cueferryd_exits_70() {
    let o = cueferry(
        std::path::Path::new("/nonexistent/cueferry.sock"),
        &["watch", "--count", "1"],
    )
    .await;
    assert_eq!(o.code, 70);
}

async fn mount_get(server: &MockServer, p: &str, body: Value) {
    Mock::given(method("GET"))
        .and(path(p))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(server)
        .await;
}

#[tokio::test]
async fn artist_albums_lists_albums_by_id_or_uri() {
    let server = MockServer::start().await;
    mount_get(
        &server,
        "/artists/ART1/albums",
        json!({"total": 1, "items": [
            {"name": "Alb", "uri": "spotify:album:A1", "artists": [{"name": "X"}]}]}),
    )
    .await;
    let env = start(&server, true).await;
    for arg in ["ART1", "spotify:artist:ART1"] {
        let o = cueferry(&env.socket, &["artist", "albums", arg]).await;
        assert_eq!(o.code, 0, "{arg}: {}", o.stderr);
        assert!(o.stdout.contains("1. Alb"), "{}", o.stdout);
        assert!(o.stdout.contains("spotify:album:A1"));
    }
    // Spotify refuses more than 10 at a time, so that is the default and the most.
    let limits: Vec<String> = server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.url.path() == "/artists/ART1/albums")
        .flat_map(|r| r.url.query_pairs().into_owned())
        .filter_map(|(k, v)| (k == "limit").then_some(v))
        .collect();
    assert_eq!(limits, ["10", "10"]);
    let args = ["artist", "albums", "ART1", "--limit", "11"];
    assert_eq!(cueferry(&env.socket, &args).await.code, 1);
    let j = cueferry(&env.socket, &["--json", "artist", "albums", "ART1"]).await;
    let v: Value = serde_json::from_str(j.stdout.trim()).unwrap();
    assert_eq!(v["total"], 1);
    assert_eq!(v["items"][0]["name"], "Alb");
}

#[tokio::test]
async fn album_tracks_lists_the_tracks() {
    let server = MockServer::start().await;
    mount_get(
        &server,
        "/albums/ALB1/tracks",
        json!({"total": 2, "items": [
            {"name": "one", "uri": "spotify:track:1", "artists": [{"name": "X"}]},
            {"name": "two", "uri": "spotify:track:2", "artists": [{"name": "X"}]}]}),
    )
    .await;
    let env = start(&server, true).await;
    let o = cueferry(&env.socket, &["album", "tracks", "spotify:album:ALB1"]).await;
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert!(o.stdout.contains("1. one"), "{}", o.stdout);
    assert!(o.stdout.contains("2. two"));
}

#[tokio::test]
async fn browse_rejects_a_bad_id_without_calling_spotify() {
    let server = MockServer::start().await;
    let env = start(&server, true).await;
    let o = cueferry(&env.socket, &["artist", "albums", "../me"]).await;
    assert_ne!(o.code, 0);
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn library_albums_and_artists_and_recent() {
    let server = MockServer::start().await;
    mount_get(
        &server,
        "/me/albums",
        json!({"total": 1, "items": [{"album": {"name": "Alb", "uri": "spotify:album:A1",
                                                "artists": [{"name": "X"}]}}]}),
    )
    .await;
    mount_get(
        &server,
        "/me/following",
        json!({"artists": {"total": 5, "cursors": {"after": "CUR9"},
               "items": [{"name": "X", "uri": "spotify:artist:X1"}]}}),
    )
    .await;
    mount_get(
        &server,
        "/me/player/recently-played",
        json!({"items": [{"track": {"name": "rise", "uri": "spotify:track:2U",
                                    "artists": [{"name": "Origa"}]}}]}),
    )
    .await;
    let env = start(&server, true).await;

    let a = cueferry(&env.socket, &["library", "albums"]).await;
    assert_eq!(a.code, 0, "{}", a.stderr);
    assert!(a.stdout.contains("1. Alb"), "{}", a.stdout);

    let r = cueferry(&env.socket, &["library", "artists"]).await;
    assert_eq!(r.code, 0, "{}", r.stderr);
    assert!(r.stdout.contains("1. X"), "{}", r.stdout);
    assert!(
        r.stdout.contains("CUR9"),
        "the next cursor is shown: {}",
        r.stdout
    );
    let rj = cueferry(&env.socket, &["--json", "library", "artists"]).await;
    let v: Value = serde_json::from_str(rj.stdout.trim()).unwrap();
    assert_eq!(v["after"], "CUR9");

    let h = cueferry(&env.socket, &["recent"]).await;
    assert_eq!(h.code, 0, "{}", h.stderr);
    assert!(h.stdout.contains("1. rise"), "{}", h.stdout);
    let hj = cueferry(&env.socket, &["--json", "recent"]).await;
    let v: Value = serde_json::from_str(hj.stdout.trim()).unwrap();
    assert_eq!(v["items"][0]["uri"], "spotify:track:2U");
}

#[tokio::test]
async fn a_missing_scope_tells_the_user_to_log_in_again() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/me/following"))
        .respond_with(ResponseTemplate::new(403).set_body_json(
            json!({"error": {"status": 403, "message": "Insufficient client scope"}}),
        ))
        .mount(&server)
        .await;
    let env = start(&server, true).await;
    let o = cueferry(&env.socket, &["library", "artists"]).await;
    assert_eq!(o.code, 73, "{}{}", o.stdout, o.stderr);
}

#[tokio::test]
async fn now_format_fills_the_placeholders() {
    let server = MockServer::start().await;
    let env = start(&server, true).await;
    env.hub.publish(playing_state());
    let o = cueferry(
        &env.socket,
        &["now", "--format", "%t|%a|%b|%e|%l|%d|%v|%s|%U|%u|100%%|%z"],
    )
    .await;
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert_eq!(
        o.stdout,
        "rise|Origa|Ghost in the Shell|1:05|3:20|cueferry-soloist|40|paused|https://open.spotify.com/track/2U|spotify:track:2U|100%|%z\n"
    );
}

#[tokio::test]
async fn list_outputs_follow_the_format_and_json_ignores_it() {
    let server = MockServer::start().await;
    mock_search(&server).await;
    let env = start(&server, true).await;
    env.hub.publish(playing_state());
    let q = cueferry(&env.socket, &["queue", "show", "--format", "%i:%n [%a] %U"]).await;
    assert_eq!(
        q.stdout,
        "1:bare [A, B] https://open.spotify.com/track/3X\n2:next one [] https://open.spotify.com/track/4Y\n"
    );
    let s = cueferry(&env.socket, &["search", "rise", "--format", "%n"]).await;
    assert_eq!(s.stdout, "rise\nbare\n");
    let j = cueferry(&env.socket, &["--json", "search", "rise", "--format", "%n"]).await;
    let v: Value = serde_json::from_str(j.stdout.trim()).unwrap();
    assert!(v["items"].is_array());
}

#[tokio::test]
async fn play_by_name_searches_and_plays_the_first_match() {
    let (_b, socket, log, task) = recorder_with(json!({"items": [
        {"name": "rise", "uri": "spotify:track:2U", "detail": "Origa"}]}))
    .await;
    let o = cueferry(&socket, &["play", "--name", "rise"]).await;
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert!(o.stdout.contains("rise"), "{}", o.stdout);
    let o2 = cueferry(&socket, &["play", "--name", "rise", "--kind", "album"]).await;
    assert_eq!(o2.code, 0, "{}", o2.stderr);
    let got = log.lock().unwrap().clone();
    assert_eq!(got[0].0, "search");
    assert_eq!(got[0].1["q"], "rise");
    assert_eq!(got[0].1["kind"], "track");
    assert_eq!(got[0].1["limit"], 1);
    assert_eq!(
        got[1],
        (
            "playback.play".to_string(),
            json!({"uri": "spotify:track:2U"})
        )
    );
    assert_eq!(got[2].1["kind"], "album");
    task.abort();
}

#[tokio::test]
async fn play_by_name_with_no_match_exits_76_and_plays_nothing() {
    let (_b, socket, log, task) = recorder_with(json!({"items": []})).await;
    let o = cueferry(&socket, &["play", "--name", "zzz"]).await;
    assert_eq!(o.code, 76, "{}{}", o.stdout, o.stderr);
    assert!(
        log.lock()
            .unwrap()
            .iter()
            .all(|(m, _)| m != "playback.play")
    );
    // A URI and a name together are a usage error.
    let o = cueferry(&socket, &["play", "spotify:track:2U", "--name", "x"]).await;
    assert_eq!(o.code, 1);
    task.abort();
}

/// Run `watch` while a driver keeps publishing states built by `make(n)`, until `watch` stops by itself.
async fn watch_with_driver(env: &Env, args: &[&str], make: impl Fn(u64) -> Value) -> Out {
    let socket = env.socket.clone();
    let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
    let run = tokio::spawn(async move {
        let a: Vec<&str> = args.iter().map(String::as_str).collect();
        cueferry(&socket, &a).await
    });
    let mut n = 0u64;
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if run.is_finished() {
                return run.await.unwrap();
            }
            n += 1;
            env.hub.publish(make(n));
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .expect("watch should stop by itself")
}

#[tokio::test]
async fn watch_format_prints_the_first_state_even_when_it_renders_empty() {
    let server = MockServer::start().await;
    let env = start(&server, true).await;
    env.hub.publish(json!({"track": null, "queue": []}));
    // Nothing is playing, so `%t` is empty: the (empty) first line must still be printed.
    let o = tokio::time::timeout(
        Duration::from_secs(5),
        cueferry(&env.socket, &["watch", "--format", "%t", "--count", "1"]),
    )
    .await
    .expect("the current state is the first line");
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert_eq!(o.stdout, "\n");
}

#[tokio::test]
async fn watch_format_with_only_the_elapsed_time_follows_the_position() {
    let server = MockServer::start().await;
    let env = start(&server, true).await;
    env.hub.publish(playing_state());
    let o = watch_with_driver(&env, &["watch", "--format", "%e", "--count", "3"], |n| {
        let mut st = playing_state();
        st["position_ms"] = json!(60_000 + 1000 * n);
        st
    })
    .await;
    assert_eq!(o.code, 0, "{}", o.stderr);
    let lines: Vec<&str> = o.stdout.lines().collect();
    assert_eq!(lines.len(), 3, "{}", o.stdout);
    assert!(lines[0] != lines[1] && lines[1] != lines[2], "{lines:?}");
}

#[tokio::test]
async fn library_artists_after_accepts_an_artist_uri_for_paging() {
    let (_b, socket, log, task) = recorder_with(json!({"total": 0, "items": []})).await;
    let o = cueferry(
        &socket,
        &[
            "library",
            "artists",
            "--after",
            "spotify:artist:X1",
            "--format",
            "%u",
        ],
    )
    .await;
    assert_eq!(o.code, 0, "{}", o.stderr);
    let got = log.lock().unwrap().clone();
    assert_eq!(got[0].0, "library.artists");
    assert_eq!(got[0].1["after"], "X1");
    task.abort();
}

#[tokio::test]
async fn play_by_name_refuses_a_result_without_a_uri() {
    let (_b, socket, log, task) = recorder_with(json!({"items": [{"name": "x"}]})).await;
    let o = cueferry(&socket, &["play", "--name", "x"]).await;
    assert_ne!(o.code, 0, "{}", o.stdout);
    assert!(
        log.lock()
            .unwrap()
            .iter()
            .all(|(m, _)| m != "playback.play")
    );
    task.abort();
}

#[tokio::test]
async fn doctor_reports_missing_permissions() {
    let server = MockServer::start().await;
    let env = start_with_scopes(&server, &["s", "user-follow-read"]).await;
    let o = cueferry(&env.socket, &["--json", "doctor"]).await;
    let v: Value = serde_json::from_str(o.stdout.trim()).unwrap();
    assert_eq!(v["missing_scopes"], json!(["user-follow-read"]));
    assert_eq!(o.code, 1);
    let t = cueferry(&env.socket, &["doctor"]).await;
    assert!(t.stdout.contains("user-follow-read"), "{}", t.stdout);
    assert!(t.stdout.contains("cueferry login"), "{}", t.stdout);
    let ok = start_with_scopes(&server, &["s"]).await;
    let v: Value = serde_json::from_str(
        cueferry(&ok.socket, &["--json", "doctor"])
            .await
            .stdout
            .trim(),
    )
    .unwrap();
    assert_eq!(v["missing_scopes"], json!([]));
}

fn hostile_state() -> Value {
    let mut s = playing_state();
    s["track"]["name"] = json!("a\u{1b}[31m\nb");
    s["track"]["artists"] = json!(["x\ty"]);
    s["device_name"] = json!("d\u{7}ev");
    s["queue"][0]["name"] = json!("q\r\nfake");
    s
}

fn no_controls_but_newline(s: &str) -> bool {
    s.chars().all(|c| c == '\n' || !c.is_control())
}

#[tokio::test]
async fn control_characters_in_names_never_reach_the_terminal() {
    let server = MockServer::start().await;
    let env = start(&server, true).await;
    env.hub.publish(hostile_state());
    let f = cueferry(&env.socket, &["now", "--format", "%t|%a|%d"]).await;
    assert_eq!(f.stdout, "a [31m b|x y|d ev\n");
    let n = cueferry(&env.socket, &["now"]).await;
    assert!(no_controls_but_newline(&n.stdout), "{:?}", n.stdout);
    assert_eq!(n.stdout.lines().count(), 2, "{:?}", n.stdout);
    let q = cueferry(&env.socket, &["queue", "show"]).await;
    assert!(no_controls_but_newline(&q.stdout), "{:?}", q.stdout);
    let qf = cueferry(&env.socket, &["queue", "show", "--format", "%n"]).await;
    assert_eq!(qf.stdout.lines().next(), Some("q  fake"), "{:?}", qf.stdout);
    let w = cueferry(&env.socket, &["watch", "--count", "1"]).await;
    assert!(no_controls_but_newline(&w.stdout), "{:?}", w.stdout);
    assert_eq!(w.stdout.lines().count(), 1, "{:?}", w.stdout);
}

#[tokio::test]
async fn control_characters_in_list_outputs_are_removed() {
    let (_b, socket, _log, task) = recorder_with(json!({"total": 1, "items": [
        {"name": "n\u{1b}]0;pwn\u{7}\nm", "uri": "spotify:track:2U", "detail": "d\re"}]}))
    .await;
    let o = cueferry(&socket, &["search", "x"]).await;
    assert!(no_controls_but_newline(&o.stdout), "{:?}", o.stdout);
    assert_eq!(o.stdout.lines().count(), 1, "{:?}", o.stdout);
    let f = cueferry(&socket, &["search", "x", "--format", "%n/%a"]).await;
    assert_eq!(f.stdout, "n ]0;pwn  m/d e\n");
    drop(task);
}

#[tokio::test]
async fn web_urls_are_only_made_from_plain_ids() {
    let server = MockServer::start().await;
    let env = start(&server, true).await;
    for bad in [
        "spotify:track:a;b",
        "spotify:track:a b",
        "spotify:track:../me",
        "spotify:track:a?x=1",
        "spotify:track:$(id)",
    ] {
        let mut s = playing_state();
        s["track"]["uri"] = json!(bad);
        env.hub.publish(s);
        let o = cueferry(&env.socket, &["now", "--format", "[%U]"]).await;
        assert_eq!(o.stdout, "[]\n", "{bad}");
    }
}

// ---- The sleep timer ----

#[tokio::test]
async fn sleep_sets_shows_and_clears_the_timer() {
    let until = (now() + 30 * 60) * 1000;
    let (_b, socket, log, task) = recorder_with(json!({"sleep": {"until_ms": until}})).await;
    let o = cueferry(&socket, &["sleep", "30"]).await;
    assert_eq!((o.code, o.stdout.trim()), (0, "Playback pauses in 30 min."));
    let o = cueferry(&socket, &["sleep"]).await;
    assert!(o.stdout.contains("30 min"), "{}", o.stdout);
    let o = cueferry(&socket, &["--json", "sleep"]).await;
    let v: Value = serde_json::from_str(&o.stdout).unwrap();
    assert_eq!(v, json!({"sleep": {"until_ms": until}}));
    task.abort();
    let want = [
        ("sleep.set".to_string(), json!({"minutes": 30})),
        ("sleep.get".to_string(), json!({})),
        ("sleep.get".to_string(), json!({})),
    ];
    assert_eq!(calls(&log), want);

    let (_b, socket, log, task) = recorder_with(json!({"sleep": {"track": true}})).await;
    let o = cueferry(&socket, &["sleep", "track"]).await;
    assert!(o.stdout.contains("end of the track"), "{}", o.stdout);
    assert_eq!(calls(&log)[0].1, json!({"track": true}));
    task.abort();

    let (_b, socket, log, task) = recorder_with(json!({"sleep": null})).await;
    for args in [vec!["sleep", "off"], vec!["sleep"]] {
        let o = cueferry(&socket, &args).await;
        assert!(o.stdout.contains("sleep timer is off"), "{}", o.stdout);
    }
    assert_eq!(calls(&log)[0].0, "sleep.clear");
    task.abort();
}

#[tokio::test]
async fn sleep_refuses_other_arguments_before_asking_the_daemon() {
    let dir = tempfile::tempdir().unwrap();
    let s = dir.path().join("none.sock");
    for bad in ["0", "1441", "-5", "soon", "1.5"] {
        assert_eq!(cueferry(&s, &["sleep", bad]).await.code, 1, "{bad}");
    }
}
