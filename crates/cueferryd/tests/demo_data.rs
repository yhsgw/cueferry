//! The fake Spotify of `examples/demo_daemon` (to try the TUI and to record the README's GIF): made-up data only,
//! every list of the TUI, and a player that does what it is told.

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
                if (k == "name" || k == "display_name")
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
    let s = fake_spotify::catalog_json().to_string();
    for bad in ["images", "image", "http", "scdn", "cover"] {
        assert!(!s.contains(bad), "the demo data must not contain {bad}");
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
    assert!(before_n > 1 && q.len() >= before_n);
    // A queued track plays before the rest of the list that is playing.
    assert_eq!(q[0]["uri"], found[0].uri.as_str());
    assert_eq!(q[1], before["queue"][0]);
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

/// The fake Spotify with a client logged in to it.
macro_rules! demo {
    ($server:ident, $api:ident) => {
        let $server = MockServer::start().await;
        fake_spotify::mount(&$server).await;
        let (_mgr, $api) = common::logged_in(&$server);
    };
}

#[tokio::test]
async fn every_list_of_the_tui_has_rows_and_the_long_ones_have_a_second_page() {
    demo!(server, api);
    // (what, the first page, the total)
    let liked = api.saved_tracks(50, 0).await.unwrap();
    assert_eq!(liked.items.len(), 50);
    let rest = api.saved_tracks(50, 50).await.unwrap();
    assert!(liked.total > 100 && rest.items.len() == 50);
    assert_ne!(liked.items[0], rest.items[0]);
    let last = api.saved_tracks(50, liked.total - 1).await.unwrap();
    assert_eq!(last.items.len(), 1, "the last page is short");

    let lists = api.my_playlists(50, 0).await.unwrap();
    assert!(lists.total > 50 && lists.items.len() == 50);
    assert!(!api.saved_albums(50, 0).await.unwrap().items.is_empty());
    assert!(!api.recent_albums(50).await.unwrap().is_empty());
    assert!(!api.recently_played(50).await.unwrap().is_empty());
    let top = api.top_artists("medium_term", 50).await.unwrap();
    assert!(!top.items.is_empty());
    assert!(
        !api.top_tracks("medium_term", 50)
            .await
            .unwrap()
            .items
            .is_empty()
    );

    let followed = api.followed_artists(50, None).await.unwrap();
    assert!(followed.items.len() == 50 && followed.after.is_some());
    let more = api
        .followed_artists(50, followed.after.as_deref())
        .await
        .unwrap();
    assert_eq!(50 + more.items.len(), followed.total as usize);
    assert_eq!(more.after, None);

    let id = |uri: &str| uri.rsplit(':').next().unwrap().to_string();
    let albums = api
        .artist_albums(&id(&top.items[0].uri), 50, 0)
        .await
        .unwrap();
    let tracks = api
        .album_tracks(&id(&albums.items[0].uri), 50, 0)
        .await
        .unwrap();
    assert!(!tracks.items.is_empty());
}

#[tokio::test]
async fn search_answers_every_kind_and_pages() {
    demo!(server, api);
    for kind in [
        SearchKind::Track,
        SearchKind::Album,
        SearchKind::Artist,
        SearchKind::Playlist,
    ] {
        assert!(
            !api.search("e", kind, 10, 0).await.unwrap().is_empty(),
            "{kind:?}"
        );
    }
    let first = api
        .search("sample", SearchKind::Track, 10, 0)
        .await
        .unwrap();
    let second = api
        .search("sample", SearchKind::Track, 10, 10)
        .await
        .unwrap();
    assert!(first.len() == 10 && second.len() == 10 && first[0] != second[0]);
    assert!(
        api.search("nosuchthing", SearchKind::Track, 10, 0)
            .await
            .unwrap()
            .is_empty()
    );
    // To see how a failure looks.
    assert!(api.search("fail", SearchKind::Track, 10, 0).await.is_err());
}

#[tokio::test]
async fn a_favorite_that_is_added_or_removed_shows_in_the_list() {
    demo!(server, api);
    let liked = api.saved_tracks(1, 0).await.unwrap();
    let uri = vec![liked.items[0].uri.clone()];
    assert_eq!(api.library_contains(&uri).await.unwrap(), [true]);
    api.library_remove(&uri).await.unwrap();
    assert_eq!(api.library_contains(&uri).await.unwrap(), [false]);
    assert_eq!(api.saved_tracks(1, 0).await.unwrap().total, liked.total - 1);
    api.library_save(&uri).await.unwrap();
    assert_eq!(api.saved_tracks(1, 0).await.unwrap(), liked, "newest first");
}

#[tokio::test]
async fn playlists_can_be_edited_and_someone_elses_cannot_be_read() {
    demo!(server, api);
    let me = api.current_user_id().await.unwrap();
    let lists = api.my_playlists(50, 0).await.unwrap().items;
    let theirs = lists
        .iter()
        .find(|p| p.owner_id.as_deref() != Some(&me) && !p.collaborative)
        .expect("one that belongs to someone else");
    assert!(matches!(
        api.playlist_items(&theirs.id, 50, 0).await,
        Err(cueferry_core::api::ApiError::Forbidden(_))
    ));

    let new = api
        .create_playlist("Demo New List", false, None)
        .await
        .unwrap();
    let uris: Vec<String> = (1..=3).map(|n| format!("spotify:track:DEMO{n}")).collect();
    api.playlist_add(&new.id, &uris, None).await.unwrap();
    let order = async || -> Vec<String> {
        let page = api.playlist_items(&new.id, 50, 0).await.unwrap();
        page.items.into_iter().map(|i| i.uri).collect()
    };
    assert_eq!(order().await, uris);
    api.playlist_reorder(&new.id, 0, 3, 1, None).await.unwrap();
    assert_eq!(order().await, [&uris[1..], &uris[..1]].concat());
    api.playlist_remove(&new.id, &uris[..1], None)
        .await
        .unwrap();
    assert_eq!(order().await, uris[1..]);
    api.playlist_delete(&new.id).await.unwrap();
    assert!(api.playlist_items(&new.id, 50, 0).await.is_err());
}

#[tokio::test]
async fn the_player_does_what_it_is_told() {
    demo!(server, api);
    let state = async || api.player().await.unwrap().unwrap();
    api.player_pause().await.unwrap();
    assert_eq!(state().await["is_playing"], false);
    api.player_seek(30_000).await.unwrap();
    assert_eq!(state().await["progress_ms"], 30_000);
    api.player_volume(70).await.unwrap();
    assert_eq!(state().await["device"]["volume_percent"], 70);
    api.player_repeat("track").await.unwrap();
    assert_eq!(state().await["repeat_state"], "track");
    api.player_repeat("off").await.unwrap();

    // Next plays what the queue shows first; previous goes back.
    let was = state().await["item"]["uri"].clone();
    let q = api.player_queue().await.unwrap().unwrap()["queue"].clone();
    api.player_skip(true).await.unwrap();
    assert_eq!(state().await["item"], q[0]);
    let moved = api.player_queue().await.unwrap().unwrap()["queue"].clone();
    assert_eq!(moved[0], q[1]);
    api.player_skip(false).await.unwrap();
    assert_eq!(state().await["item"]["uri"], was);

    // A list of tracks, and a whole album.
    let uris = ["spotify:track:DEMO5", "spotify:track:DEMO3"].map(String::from);
    api.player_play_uris(None, &uris).await.unwrap();
    assert_eq!(state().await["item"]["uri"], uris[0].as_str());
    assert_eq!(state().await["is_playing"], true);
    let q = api.player_queue().await.unwrap().unwrap()["queue"].clone();
    assert_eq!(q[0]["uri"], uris[1].as_str());
    api.player_play(Some("spotify:album:DEMO2")).await.unwrap();
    assert_eq!(state().await["item"]["name"], "Sample Song Three");
}

#[tokio::test]
async fn a_track_that_ends_gives_way_to_the_next_one() {
    demo!(server, api);
    let state = async || api.player().await.unwrap().unwrap();
    let next = api.player_queue().await.unwrap().unwrap()["queue"][0].clone();
    let end = state().await["item"]["duration_ms"].as_u64().unwrap();
    api.player_seek(end - 100).await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert_eq!(state().await["item"], next);
}

#[tokio::test]
async fn playback_moves_to_another_device_with_its_own_volume() {
    demo!(server, api);
    let devices = api.devices().await.unwrap();
    assert!(devices.iter().any(|d| d.is_restricted));
    let study = devices.iter().find(|d| d.name == "Study").unwrap();
    api.transfer_playback(study.id.as_deref().unwrap(), true)
        .await
        .unwrap();
    let p = api.player().await.unwrap().unwrap();
    assert_eq!(p["device"]["name"], "Study");
    assert_eq!(p["device"]["volume_percent"], 25);
    let active: Vec<_> = api.devices().await.unwrap();
    assert_eq!(active.iter().filter(|d| d.is_active).count(), 1);
}

#[tokio::test]
async fn a_list_can_be_played_from_a_row() {
    // The body of `PUT /me/player/play` with an offset, which the client does not send yet.
    demo!(server, api);
    let r = reqwest::Client::new()
        .put(format!("{}/me/player/play", server.uri()))
        .json(&serde_json::json!({
            "context_uri": "spotify:album:DEMO2", "offset": {"position": 2}
        }))
        .send()
        .await
        .unwrap();
    assert!(r.status().is_success());
    let p = api.player().await.unwrap().unwrap();
    assert_eq!(p["item"]["name"], "Demo Tune Five");
}
