//! Integration tests: search, queue, devices, and login over a real socket.

mod common;

use cueferry_core::store::{MemoryStore, TokenStore};
use cueferry_proto::ErrorCode;
use cueferry_proto::client::{Client, ClientError};
use cueferryd::daemon::DaemonHandler;
use cueferryd::hub::Hub;
use cueferryd::login::{LoginConfig, LoginController};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

struct Daemon {
    _base: tempfile::TempDir,
    path: PathBuf,
    task: tokio::task::JoinHandle<()>,
    store: Arc<MemoryStore>,
}
impl Drop for Daemon {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn start(server: &MockServer, logged_in: bool) -> Daemon {
    let store = Arc::new(MemoryStore::default());
    if logged_in {
        store.save(&common::tokens("A1")).unwrap();
    }
    let mgr = common::token_manager(store.clone(), server);
    let api = common::api_client(&mgr, server);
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
    let handler = Arc::new(DaemonHandler::new(mgr).with_api(api).with_login(login));

    let hub = Arc::new(Hub::new(1, json!({}), 16));
    let (base, path, task) = common::serve_on_socket(handler, hub);
    Daemon {
        path,
        _base: base,
        task,
        store,
    }
}

fn code_of(e: ClientError) -> ErrorCode {
    match e {
        ClientError::Server(b) => b.code,
        e => panic!("{e:?}"),
    }
}

#[tokio::test]
async fn search_returns_items_and_clamps_the_limit() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/search"))
        .and(query_param("q", "rise"))
        .and(query_param("limit", "10"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "tracks": {"items": [{"name": "rise", "uri": "spotify:track:2U",
                                   "artists": [{"name": "Origa"}]}]}
        })))
        .expect(1)
        .mount(&server)
        .await;
    let d = start(&server, true).await;
    let v = Client::new(d.path.clone())
        .read("search", json!({"q": "rise", "limit": 99}))
        .await
        .unwrap();
    assert_eq!(v["items"][0]["name"], "rise");
    assert_eq!(v["items"][0]["detail"], "Origa");
}

#[tokio::test]
async fn search_requires_a_query() {
    let server = MockServer::start().await;
    let d = start(&server, true).await;
    let e = Client::new(d.path.clone())
        .read("search", json!({}))
        .await
        .unwrap_err();
    assert_eq!(code_of(e), ErrorCode::BadRequest);
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn search_rejects_a_kind_that_is_not_a_known_string() {
    let server = MockServer::start().await;
    let d = start(&server, true).await;
    for bad in [json!(null), json!(5), json!(["album"]), json!("podcast")] {
        let e = Client::new(d.path.clone())
            .read("search", json!({"q": "x", "kind": bad}))
            .await
            .unwrap_err();
        assert_eq!(code_of(e), ErrorCode::BadRequest, "kind = {bad}");
    }
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn queue_add_goes_through_as_a_mutation() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/me/player/queue"))
        .and(query_param("uri", "spotify:track:2U"))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    let d = start(&server, true).await;
    Client::new(d.path.clone())
        .mutate("queue.add", json!({"uri": "spotify:track:2U"}))
        .await
        .unwrap();
}

#[tokio::test]
async fn api_errors_map_to_distinct_ipc_codes() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(query_param("uri", "spotify:track:NODEV"))
        .respond_with(ResponseTemplate::new(404).set_body_json(json!({
            "error": {"status": 404, "message": "no device", "reason": "NO_ACTIVE_DEVICE"}
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(query_param("uri", "spotify:track:FORBID"))
        .respond_with(ResponseTemplate::new(403).set_body_json(json!({
            "error": {"status": 403, "message": "Restriction violated"}
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(query_param("uri", "spotify:track:SLOW"))
        .respond_with(ResponseTemplate::new(429).insert_header("Retry-After", "9"))
        .mount(&server)
        .await;
    let d = start(&server, true).await;
    let mut c = Client::new(d.path.clone());
    let e = c
        .mutate("queue.add", json!({"uri": "spotify:track:NODEV"}))
        .await
        .unwrap_err();
    assert_eq!(code_of(e), ErrorCode::NoActiveDevice);
    let e = c
        .mutate("queue.add", json!({"uri": "spotify:track:FORBID"}))
        .await
        .unwrap_err();
    assert_eq!(code_of(e), ErrorCode::Forbidden);
    let e = c
        .mutate("queue.add", json!({"uri": "spotify:track:SLOW"}))
        .await
        .unwrap_err();
    match e {
        ClientError::Server(b) => {
            assert_eq!(b.code, ErrorCode::RateLimited);
            assert!(b.message.contains('9'), "{}", b.message);
        }
        e => panic!("{e:?}"),
    }
    let e = c
        .mutate("queue.add", json!({"uri": "not-a-uri"}))
        .await
        .unwrap_err();
    assert_eq!(code_of(e), ErrorCode::BadRequest);
}

#[tokio::test]
async fn device_list_returns_devices() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/me/player/devices"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"devices": [
            {"id": "x", "name": "cueferry-soloist", "type": "Speaker", "is_active": true,
             "is_restricted": false, "volume_percent": 40}
        ]})))
        .mount(&server)
        .await;
    let d = start(&server, true).await;
    let v = Client::new(d.path.clone())
        .read("device.list", json!({}))
        .await
        .unwrap();
    assert_eq!(v["devices"][0]["name"], "cueferry-soloist");
    assert_eq!(v["devices"][0]["is_active"], true);
}

#[tokio::test]
async fn not_logged_in_requests_are_unauthenticated() {
    let server = MockServer::start().await;
    let d = start(&server, false).await;
    let mut c = Client::new(d.path.clone());
    assert_eq!(
        code_of(c.read("search", json!({"q": "x"})).await.unwrap_err()),
        ErrorCode::Unauthenticated
    );
    assert_eq!(
        code_of(c.read("device.list", json!({})).await.unwrap_err()),
        ErrorCode::Unauthenticated
    );
}

#[tokio::test]
async fn logout_clears_the_session() {
    let server = MockServer::start().await;
    let d = start(&server, true).await;
    let mut c = Client::new(d.path.clone());
    c.mutate("auth.logout", json!({})).await.unwrap();
    assert_eq!(d.store.load().unwrap(), None);
    assert_eq!(
        code_of(c.read("auth.status", json!({})).await.unwrap_err()),
        ErrorCode::Unauthenticated
    );
}

/// In place of a browser, call the callback directly.
async fn fake_browser(url: &str, code: &str) {
    let u = url::Url::parse(url).unwrap();
    let state = u
        .query_pairs()
        .find(|(k, _)| k == "state")
        .unwrap()
        .1
        .to_string();
    let redirect = u
        .query_pairs()
        .find(|(k, _)| k == "redirect_uri")
        .unwrap()
        .1
        .to_string();
    let target = format!("{redirect}?code={code}&state={state}");
    let resp = reqwest::get(&target).await.unwrap();
    assert_eq!(resp.status(), 200);
}

async fn wait_login_state(c: &mut Client, want: &str) -> Value {
    for _ in 0..100 {
        let v = c.read("auth.login_status", json!({})).await.unwrap();
        if v["state"] == want {
            return v;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("state did not become {want}");
}

#[tokio::test]
async fn login_flow_stores_tokens_and_logs_in() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": "NEW-A", "expires_in": 3600, "refresh_token": "NEW-R", "scope": "s"
        })))
        .expect(1)
        .mount(&server)
        .await;
    let d = start(&server, false).await;
    let mut c = Client::new(d.path.clone());
    let started = c.mutate("auth.login_start", json!({})).await.unwrap();
    let url = started["url"].as_str().unwrap().to_string();
    assert!(url.starts_with("https://accounts.spotify.com/authorize"));
    assert_eq!(
        c.read("auth.login_status", json!({})).await.unwrap()["state"],
        "waiting"
    );

    fake_browser(&url, "THE-CODE").await;
    wait_login_state(&mut c, "done").await;
    assert_eq!(
        c.read("auth.status", json!({})).await.unwrap()["logged_in"],
        true
    );
    assert_eq!(d.store.load().unwrap().unwrap().access_token, "NEW-A");
}

#[tokio::test]
async fn login_with_a_wrong_state_does_not_log_in() {
    let server = MockServer::start().await;
    let d = start(&server, false).await;
    let mut c = Client::new(d.path.clone());
    let started = c.mutate("auth.login_start", json!({})).await.unwrap();
    let url = url::Url::parse(started["url"].as_str().unwrap()).unwrap();
    let redirect = url
        .query_pairs()
        .find(|(k, _)| k == "redirect_uri")
        .unwrap()
        .1
        .to_string();
    let resp = reqwest::get(format!("{redirect}?code=EVIL&state=forged"))
        .await
        .unwrap();
    assert_eq!(resp.status(), 400);
    assert_eq!(
        c.read("auth.login_status", json!({})).await.unwrap()["state"],
        "waiting"
    );
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn failed_login_reports_a_fixed_message_without_server_text() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/token"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({
            "error": "invalid_client", "error_description": "SECRET-DESC-TEXT"
        })))
        .mount(&server)
        .await;
    let d = start(&server, false).await;
    let mut c = Client::new(d.path.clone());
    let started = c.mutate("auth.login_start", json!({})).await.unwrap();
    fake_browser(started["url"].as_str().unwrap(), "CODE").await;
    let v = wait_login_state(&mut c, "failed").await;
    let msg = v["error"].as_str().unwrap();
    assert!(!msg.contains("SECRET-DESC-TEXT"), "{msg}");
    assert!(msg.contains("invalid_client"), "{msg}");
}

#[tokio::test]
async fn one_request_can_search_every_kind() {
    let server = MockServer::start().await;
    let row = |kind: &str| json!({"items": [{"name": kind, "uri": format!("spotify:{kind}:1")}]});
    Mock::given(method("GET"))
        .and(path("/search"))
        // `artists` is missing from the answer.
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "tracks": row("track"), "albums": row("album"), "playlists": {"items": [null]}
        })))
        .mount(&server)
        .await;
    let d = start(&server, true).await;
    let mut c = Client::new(d.path.clone());
    let v = c
        .read(
            "search",
            json!({"q": "x", "kind": "album", "limit": 10, "all": true}),
        )
        .await
        .unwrap();
    assert_eq!(
        (&v["kind"], &v["items"][0]["name"]),
        (&json!("album"), &json!("album"))
    );
    assert_eq!(v["others"]["track"][0]["name"], "track");
    assert_eq!(v["others"]["playlist"], json!([]));
    assert!(v["others"].get("artist").is_none() && v["others"].get("album").is_none());
    // Without it, only the kind that was asked for.
    let v = c.read("search", json!({"q": "x"})).await.unwrap();
    assert!(v.get("others").is_none());
    let types: Vec<String> = server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .map(|r| {
            r.url
                .query_pairs()
                .find(|(k, _)| k == "type")
                .unwrap()
                .1
                .into_owned()
        })
        .collect();
    assert_eq!(types, ["album,track,artist,playlist", "track"]);
    let e = c
        .read("search", json!({"q": "x", "all": "yes"}))
        .await
        .unwrap_err();
    assert_eq!(code_of(e), ErrorCode::BadRequest);
}
