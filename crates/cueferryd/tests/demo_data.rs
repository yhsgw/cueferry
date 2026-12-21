//! The fake Spotify of `examples/demo_daemon` (used to record the README's GIF): made-up data only,
//! and a queue that follows what the screen asks for.

#[path = "../examples/demo_daemon/fake_spotify.rs"]
mod fake_spotify;

mod common;

use cueferry_core::api::SearchKind;
use wiremock::MockServer;

/// Every name the demo shows starts with one of these made-up words.
const MADE_UP_PREFIXES: [&str; 7] = [
    "Sample", "Demo", "Example", "Another", "Third", "Room", "Study",
];

fn names(v: &serde_json::Value, out: &mut Vec<String>) {
    match v {
        serde_json::Value::Object(m) => {
            for (k, x) in m {
                if k == "name"
                    && let Some(s) = x.as_str()
                {
                    out.push(s.to_string());
                }
                names(x, out);
            }
        }
        serde_json::Value::Array(a) => a.iter().for_each(|x| names(x, out)),
        _ => {}
    }
}

#[test]
fn every_name_is_made_up() {
    let mut all = Vec::new();
    names(&fake_spotify::catalog_json(), &mut all);
    names(&fake_spotify::player_json(), &mut all);
    names(&fake_spotify::devices_json(), &mut all);
    assert!(
        all.len() >= 20,
        "the demo has a few tracks and devices: {all:?}"
    );
    for n in &all {
        assert!(
            MADE_UP_PREFIXES.iter().any(|p| n.starts_with(p)),
            "not a made-up name: {n}"
        );
    }
}

#[test]
fn the_data_carries_no_images_and_no_links() {
    for v in [
        fake_spotify::catalog_json(),
        fake_spotify::player_json(),
        fake_spotify::devices_json(),
    ] {
        let s = v.to_string();
        for bad in ["images", "image", "http", "scdn", "cover"] {
            assert!(
                !s.contains(bad),
                "the demo data must not contain {bad}: {s}"
            );
        }
    }
}

#[tokio::test]
async fn searching_finds_demo_tracks_and_a_queue_add_shows_in_the_queue() {
    let server = MockServer::start().await;
    fake_spotify::mount(&server).await;
    let (_mgr, api) = common::logged_in(&server);

    let found = api
        .search("demo tune", SearchKind::Track, 10, 0)
        .await
        .unwrap();
    assert_eq!(found.len(), 2, "two tracks match: {found:?}");
    assert!(found.iter().all(|i| i.name.starts_with("Demo Tune")));

    let before = api.player_queue().await.unwrap().unwrap();
    let before_n = before["queue"].as_array().unwrap().len();
    api.add_to_queue(&found[0].uri).await.unwrap();
    let after = api.player_queue().await.unwrap().unwrap();
    let q = after["queue"].as_array().unwrap();
    assert_eq!(q.len(), before_n + 1, "one row was added");
    assert_eq!(q.last().unwrap()["uri"], found[0].uri.as_str());
}

#[tokio::test]
async fn adding_an_unknown_uri_is_refused_and_the_queue_stays() {
    let server = MockServer::start().await;
    fake_spotify::mount(&server).await;
    let (_mgr, api) = common::logged_in(&server);
    let before = api.player_queue().await.unwrap().unwrap();
    assert!(api.add_to_queue("spotify:track:NOSUCH").await.is_err());
    let after = api.player_queue().await.unwrap().unwrap();
    assert_eq!(before["queue"], after["queue"]);
}

#[tokio::test]
async fn the_player_is_another_device_that_is_playing() {
    let server = MockServer::start().await;
    fake_spotify::mount(&server).await;
    let (_mgr, api) = common::logged_in(&server);
    let p = api.player().await.unwrap().unwrap();
    assert_eq!(p["device"]["name"], "Room");
    assert_eq!(p["is_playing"], true);
    assert_eq!(p["item"]["name"], "Sample Song One");
}

#[tokio::test]
async fn a_shuffle_change_shows_in_the_next_player_read() {
    let server = MockServer::start().await;
    fake_spotify::mount(&server).await;
    let (_mgr, api) = common::logged_in(&server);
    assert_eq!(api.player().await.unwrap().unwrap()["shuffle_state"], false);
    api.player_shuffle(true).await.unwrap();
    assert_eq!(api.player().await.unwrap().unwrap()["shuffle_state"], true);
    api.player_shuffle(false).await.unwrap();
    assert_eq!(api.player().await.unwrap().unwrap()["shuffle_state"], false);
}

#[tokio::test]
async fn the_playing_track_moves_forward_with_time() {
    let server = MockServer::start().await;
    fake_spotify::mount(&server).await;
    let (_mgr, api) = common::logged_in(&server);
    let at = async || {
        api.player().await.unwrap().unwrap()["progress_ms"]
            .as_u64()
            .unwrap()
    };
    let first = at().await;
    tokio::time::sleep(std::time::Duration::from_millis(1200)).await;
    let later = at().await;
    assert!(later >= first + 1000, "{first} -> {later}");
}
