//! Integration tests for M4: the IPC for playlists and the library (a fake Spotify).

use cueferry_core::api::ApiClient;
use cueferry_core::auth::TokenManager;
use cueferry_core::store::{MemoryStore, TokenStore};
use cueferry_core::token::Tokens;
use cueferry_proto::ErrorCode;
use cueferry_proto::client::{Client, ClientError};
use cueferryd::daemon::DaemonHandler;
use cueferryd::hub::Hub;
use cueferryd::runtime::{SOCKET_NAME, acquire_lock, bind_socket, own_uid, prepare_runtime_dir};
use cueferryd::server::serve;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use wiremock::matchers::{body_json, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn now() -> u64 {
    cueferry_core::token::unix_now()
}

struct Daemon {
    _base: tempfile::TempDir,
    path: PathBuf,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for Daemon {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn start(server: &MockServer) -> Daemon {
    let store = Arc::new(MemoryStore::default());
    store
        .save(&Tokens {
            access_token: "A1".into(),
            refresh_token: Some("R1".into()),
            expires_at: now() + 3600,
            scope: "s".into(),
            authorized_at: now(),
        })
        .unwrap();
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
    let handler = Arc::new(DaemonHandler::new(mgr).with_api(api));
    let base = tempfile::tempdir().unwrap();
    let dir = prepare_runtime_dir(base.path()).unwrap();
    let lock = acquire_lock(&dir).unwrap();
    let listener = bind_socket(&dir, &lock).unwrap();
    let hub = Arc::new(Hub::new(1, json!({}), 4));
    let task = tokio::spawn(async move {
        let _lock = lock;
        serve(listener, handler, hub, own_uid(), Duration::from_secs(5)).await;
    });
    Daemon {
        path: dir.join(SOCKET_NAME),
        _base: base,
        task,
    }
}

fn code_of(e: ClientError) -> (ErrorCode, String) {
    match e {
        ClientError::Server(b) => (b.code, b.message),
        e => panic!("{e:?}"),
    }
}

fn pl(id: &str) -> Value {
    json!({"id": id, "name": format!("pl-{id}"), "uri": format!("spotify:playlist:{id}"),
           "public": false, "collaborative": false, "snapshot_id": "SNAP",
           "owner": {"id": "me", "display_name": "Me"}, "items": {"total": 2}})
}

#[tokio::test]
async fn playlist_list_and_items() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/me/playlists"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"total": 1, "items": [pl("p1")]})),
        )
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/playlists/p1/items"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "total": 1, "items": [{"item": {"name": "t", "uri": "spotify:track:1", "artists": [{"name": "A"}]}}]
        })))
        .mount(&server)
        .await;
    let d = start(&server).await;
    let mut c = Client::new(d.path.clone());
    let v = c.read("playlist.list", json!({})).await.unwrap();
    assert_eq!(v["total"], 1);
    assert_eq!(v["items"][0]["snapshot_id"], "SNAP");
    // An ID in URI form is accepted too.
    let v = c
        .read("playlist.items", json!({"id": "spotify:playlist:p1"}))
        .await
        .unwrap();
    assert_eq!(v["items"][0]["name"], "t");
}

#[tokio::test]
async fn items_of_a_non_owned_playlist_explain_the_restriction() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(403)
                .set_body_json(json!({"error": {"status": 403, "message": "Forbidden"}})),
        )
        .mount(&server)
        .await;
    let d = start(&server).await;
    let (code, msg) = code_of(
        Client::new(d.path.clone())
            .read("playlist.items", json!({"id": "other"}))
            .await
            .unwrap_err(),
    );
    // Not a missing permission (scope) but a Spotify rule. Use a dedicated code, and do not show the log-in-again hint.
    assert_eq!(code, ErrorCode::ContentUnavailable);
    assert!(msg.contains("collaborate"), "{msg}");
    assert!(
        msg.contains("cueferry play spotify:playlist:other"),
        "points out that it can still be played: {msg}"
    );
}

#[tokio::test]
async fn a_scope_error_on_playlist_items_stays_forbidden() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(403).set_body_json(
            json!({"error": {"status": 403, "message": "Insufficient client scope"}}),
        ))
        .mount(&server)
        .await;
    let d = start(&server).await;
    let (code, _) = code_of(
        Client::new(d.path.clone())
            .read("playlist.items", json!({"id": "mine"}))
            .await
            .unwrap_err(),
    );
    assert_eq!(
        code,
        ErrorCode::Forbidden,
        "a missing scope is fixed by logging in again"
    );
}

#[tokio::test]
async fn playlist_list_marks_which_playlists_have_readable_items() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/me"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "me"})))
        .mount(&server)
        .await;
    let mut other = pl("o1");
    other["owner"] = json!({"id": "someone", "display_name": "S"});
    let mut collab = pl("c1");
    collab["owner"] = json!({"id": "someone", "display_name": "S"});
    collab["collaborative"] = json!(true);
    Mock::given(method("GET"))
        .and(path("/me/playlists"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"total": 3, "items": [pl("p1"), other, collab]})),
        )
        .mount(&server)
        .await;
    let d = start(&server).await;
    let v = Client::new(d.path.clone())
        .read("playlist.list", json!({}))
        .await
        .unwrap();
    let r: Vec<&Value> = v["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| &i["readable"])
        .collect();
    assert_eq!(r, [&json!(true), &json!(false), &json!(true)]);
}

#[tokio::test]
async fn playlist_list_still_works_when_the_user_lookup_fails() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/me"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/me/playlists"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"total": 1, "items": [pl("p1")]})),
        )
        .mount(&server)
        .await;
    let d = start(&server).await;
    let v = Client::new(d.path.clone())
        .read("playlist.list", json!({}))
        .await
        .unwrap();
    assert_eq!(v["items"][0]["name"], "pl-p1");
    assert!(
        v["items"][0]["readable"].is_null(),
        "null when it cannot be determined"
    );
}

#[tokio::test]
async fn playlist_add_remove_and_create() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/playlists/p1/items"))
        .and(body_json(json!({"uris": ["spotify:track:1"]})))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({"snapshot_id": "S2"})))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .and(path("/playlists/p1/items"))
        .and(body_json(
            json!({"items": [{"uri": "spotify:track:1"}], "snapshot_id": "S2"}),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"snapshot_id": "S3"})))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/me/playlists"))
        .and(body_json(json!({"name": "new", "public": false})))
        .respond_with(ResponseTemplate::new(201).set_body_json(pl("n1")))
        .expect(1)
        .mount(&server)
        .await;
    let d = start(&server).await;
    let mut c = Client::new(d.path.clone());
    let v = c
        .mutate(
            "playlist.add",
            json!({"id": "p1", "uris": ["spotify:track:1"]}),
        )
        .await
        .unwrap();
    assert_eq!(v["snapshot_id"], "S2");
    let v = c
        .mutate(
            "playlist.remove",
            json!({"id": "p1", "uris": ["spotify:track:1"], "snapshot_id": "S2"}),
        )
        .await
        .unwrap();
    assert_eq!(v["snapshot_id"], "S3");
    let v = c
        .mutate("playlist.create", json!({"name": "new", "public": false}))
        .await
        .unwrap();
    assert_eq!(v["id"], "n1");
    // A create that omits the visibility is not accepted (so it does not become public by accident).
    let (code, _) = code_of(
        c.mutate("playlist.create", json!({"name": "x"}))
            .await
            .unwrap_err(),
    );
    assert_eq!(code, ErrorCode::BadRequest);
}

#[tokio::test]
async fn move_converts_the_final_position_into_insert_before() {
    let server = MockServer::start().await;
    // Move the one item at position 1 to position 4 in the end (later) -> insert_before is 5.
    Mock::given(method("PUT"))
        .and(path("/playlists/p1/items"))
        .and(body_json(
            json!({"range_start": 1, "insert_before": 5, "range_length": 1}),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"snapshot_id": "S2"})))
        .expect(1)
        .mount(&server)
        .await;
    // Move the one item at position 4 to position 1 in the end (earlier) -> insert_before is 1.
    Mock::given(method("PUT"))
        .and(path("/playlists/p1/items"))
        .and(body_json(
            json!({"range_start": 4, "insert_before": 1, "range_length": 1}),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"snapshot_id": "S3"})))
        .expect(1)
        .mount(&server)
        .await;
    let d = start(&server).await;
    let mut c = Client::new(d.path.clone());
    c.mutate("playlist.move", json!({"id": "p1", "from": 1, "to": 4}))
        .await
        .unwrap();
    c.mutate("playlist.move", json!({"id": "p1", "from": 4, "to": 1}))
        .await
        .unwrap();
    let (code, _) = code_of(
        c.mutate("playlist.move", json!({"id": "p1", "from": 2}))
            .await
            .unwrap_err(),
    );
    assert_eq!(code, ErrorCode::BadRequest);
}

#[tokio::test]
async fn library_list_save_remove_contains() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/me/tracks"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "total": 1, "items": [{"track": {"name": "t", "uri": "spotify:track:1", "artists": []}}]
        })))
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path("/me/library"))
        .and(query_param("uris", "spotify:track:1"))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .and(path("/me/library"))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/me/library/contains"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([true])))
        .mount(&server)
        .await;
    let d = start(&server).await;
    let mut c = Client::new(d.path.clone());
    assert_eq!(
        c.read("library.list", json!({})).await.unwrap()["items"][0]["name"],
        "t"
    );
    c.mutate("library.save", json!({"uris": ["spotify:track:1"]}))
        .await
        .unwrap();
    c.mutate("library.remove", json!({"uris": ["spotify:track:1"]}))
        .await
        .unwrap();
    assert_eq!(
        c.read("library.contains", json!({"uris": ["spotify:track:1"]}))
            .await
            .unwrap()["saved"],
        json!([true])
    );
    let (code, _) = code_of(
        c.mutate("library.save", json!({"uris": ["spotify:album:1"]}))
            .await
            .unwrap_err(),
    );
    assert_eq!(code, ErrorCode::BadRequest);
}

#[tokio::test]
async fn bad_arguments_never_reach_spotify() {
    let server = MockServer::start().await;
    let d = start(&server).await;
    let mut c = Client::new(d.path.clone());
    for (m, p) in [
        ("playlist.items", json!({})),
        ("playlist.items", json!({"id": "../me"})),
        ("playlist.add", json!({"id": "p1"})),
        (
            "playlist.add",
            json!({"id": "p1", "uris": "spotify:track:1"}),
        ),
        ("playlist.add", json!({"id": "p1", "uris": [1, 2]})),
        ("playlist.remove", json!({"id": "p1", "uris": []})),
        ("library.save", json!({})),
    ] {
        let (code, _) = code_of(c.mutate(m, p.clone()).await.unwrap_err());
        assert_eq!(code, ErrorCode::BadRequest, "{m} {p}");
    }
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn optional_parameters_of_the_wrong_type_are_rejected_not_ignored() {
    let server = MockServer::start().await;
    let d = start(&server).await;
    let mut c = Client::new(d.path.clone());
    for (m, p) in [
        (
            "playlist.add",
            json!({"id": "p1", "uris": ["spotify:track:1"], "position": "3"}),
        ),
        (
            "playlist.add",
            json!({"id": "p1", "uris": ["spotify:track:1"], "position": -1}),
        ),
        (
            "playlist.remove",
            json!({"id": "p1", "uris": ["spotify:track:1"], "snapshot_id": 5}),
        ),
        (
            "playlist.create",
            json!({"name": "x", "public": false, "description": 5}),
        ),
        ("playlist.items", json!({"id": "p1", "limit": "10"})),
        ("playlist.list", json!({"offset": -1})),
        ("library.list", json!({"limit": 1.5})),
        ("search", json!({"q": "x", "limit": "5"})),
        ("search", json!({"q": "x", "offset": null})),
    ] {
        let (code, _) = code_of(c.read(m, p.clone()).await.unwrap_err());
        assert_eq!(code, ErrorCode::BadRequest, "{m} {p}");
    }
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn move_rejects_values_that_do_not_fit_instead_of_wrapping() {
    let server = MockServer::start().await;
    let d = start(&server).await;
    let mut c = Client::new(d.path.clone());
    for p in [
        json!({"id": "p1", "from": 4294967296u64, "to": 0}),
        json!({"id": "p1", "from": 0, "to": 4294967295u64, "count": 2}),
        json!({"id": "p1", "from": 0, "to": 1, "count": 0}),
    ] {
        let (code, _) = code_of(c.mutate("playlist.move", p.clone()).await.unwrap_err());
        assert_eq!(code, ErrorCode::BadRequest, "{p}");
    }
    assert!(server.received_requests().await.unwrap().is_empty());
}

fn dev(id: &str, name: &str, restricted: bool) -> Value {
    json!({"id": id, "name": name, "type": "Speaker", "is_active": false,
           "is_restricted": restricted, "volume_percent": 10})
}

#[tokio::test]
async fn device_use_picks_the_usable_one_among_same_named_devices_and_refuses_ambiguity() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/me/player/devices"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"devices": [
            dev("LOCKED", "Room", true), dev("OK", "Room", false),
            dev("A", "Twin", false), dev("B", "Twin", false),
            dev("L2", "Locked", true)
        ]})))
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path("/me/player"))
        .and(body_json(json!({"device_ids": ["OK"], "play": false})))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    let d = start(&server).await;
    let mut c = Client::new(d.path.clone());
    c.mutate("device.use", json!({"name": "Room"}))
        .await
        .unwrap();
    let (code, msg) = code_of(
        c.mutate("device.use", json!({"name": "Twin"}))
            .await
            .unwrap_err(),
    );
    assert_eq!(code, ErrorCode::BadRequest);
    assert!(msg.contains("Multiple"), "{msg}");
    let (code, _) = code_of(
        c.mutate("device.use", json!({"name": "Locked"}))
            .await
            .unwrap_err(),
    );
    assert_eq!(code, ErrorCode::Forbidden);
}

#[tokio::test]
async fn playlist_delete_goes_through_the_library_endpoint() {
    let server = MockServer::start().await;
    Mock::given(method("DELETE"))
        .and(path("/me/library"))
        .and(query_param("uris", "spotify:playlist:p1"))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;
    let d = start(&server).await;
    let mut c = Client::new(d.path.clone());
    c.mutate("playlist.delete", json!({"id": "spotify:playlist:p1"}))
        .await
        .unwrap();
    let (code, _) = code_of(c.mutate("playlist.delete", json!({})).await.unwrap_err());
    assert_eq!(code, ErrorCode::BadRequest);
}

/// The response wording is built in the language of the side that sent the request (it does not depend on `cueferryd`'s environment variables).
#[tokio::test]
async fn error_messages_follow_the_callers_language() {
    use cueferry_i18n::{Lang, with_lang};
    let server = MockServer::start().await;
    let d = start(&server).await;
    let mut c = Client::new(d.path.clone());
    for (lang, want) in [
        (Lang::EN, "Specify public explicitly (true or false)"),
        (Lang::JA, "public(true か false)を明示してください"),
    ] {
        let e = with_lang(lang, c.mutate("playlist.create", json!({"name": "x"})))
            .await
            .unwrap_err();
        let (code, message) = code_of(e);
        assert_eq!(code, ErrorCode::BadRequest);
        assert_eq!(message, want);
    }
    // With an English request, the API layer's error (Display) is in English too.
    let e = with_lang(Lang::EN, c.read("playlist.items", json!({"id": "bad id!"})))
        .await
        .unwrap_err();
    let (_, message) = code_of(e);
    assert!(
        !message
            .chars()
            .any(|ch| ('\u{3040}'..='\u{9fff}').contains(&ch)),
        "{message}"
    );
}
