//! Integration tests: `cover.current`, the cover of the playing track as a small RGB image (a fake image fetcher).

mod common;

use cueferry_core::cover::{CoverError, CoverImage};
use cueferry_proto::ErrorCode;
use cueferry_proto::client::{Client, ClientError};
use cueferryd::daemon::DaemonHandler;
use cueferryd::hub::Hub;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use wiremock::MockServer;

const URL_A: &str = "https://i.scdn.co/image/ab67616d00001e02aaaaaaaaaaaaaaaaaaaaaaaa";
const URL_B: &str = "https://i.scdn.co/image/ab67616d00001e02bbbbbbbbbbbbbbbbbbbbbbbb";

struct Daemon {
    _base: tempfile::TempDir,
    path: PathBuf,
    hub: Arc<Hub>,
    asked: Arc<std::sync::Mutex<Vec<String>>>,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for Daemon {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn state(url: Option<&str>) -> Value {
    let mut t = json!({"uri": "spotify:track:1", "name": "n", "artists": [], "duration_ms": 1});
    if let Some(u) = url {
        t["cover_url"] = json!(u);
    }
    json!({"connected": true, "track": t})
}

/// A fetcher that returns a full-size (96 x 96) picture, or fails, and records the URLs it was asked for.
async fn start(url: Option<&str>, fail: bool) -> Daemon {
    let server = MockServer::start().await;
    let (mgr, api) = common::logged_in(&server);
    let asked = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let seen = asked.clone();
    let calls = Arc::new(AtomicUsize::new(0));
    let handler = Arc::new(
        DaemonHandler::new(mgr)
            .with_api(api)
            .with_cover_fetcher(Arc::new(move |u: String| {
                let seen = seen.clone();
                let calls = calls.clone();
                Box::pin(async move {
                    seen.lock().unwrap().push(u);
                    calls.fetch_add(1, Ordering::SeqCst);
                    if fail {
                        return Err(CoverError::Network);
                    }
                    Ok(CoverImage {
                        width: 96,
                        height: 96,
                        rgb: vec![7; 96 * 96 * 3],
                    })
                })
            })),
    );
    let hub = Arc::new(Hub::new(1, state(url), 4));
    handler_with_hub(handler, hub, asked)
}

fn handler_with_hub(
    handler: Arc<DaemonHandler<cueferry_core::store::MemoryStore>>,
    hub: Arc<Hub>,
    asked: Arc<std::sync::Mutex<Vec<String>>>,
) -> Daemon {
    // The handler reads the merged state through the hub it was given.
    let handler = Arc::new(Arc::try_unwrap(handler).ok().unwrap().with_hub(hub.clone()));
    let (base, path, task) = common::serve_on_socket(handler, hub.clone());
    Daemon {
        _base: base,
        path,
        hub,
        asked,
        task,
    }
}

fn code_of(e: ClientError) -> ErrorCode {
    match e {
        ClientError::Server(b) => b.code,
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn the_current_cover_comes_back_as_base64_rgb_that_fits_one_frame() {
    let d = start(Some(URL_A), false).await;
    let mut c = Client::new(d.path.clone());
    let v = c.read("cover.current", json!({})).await.unwrap();
    assert_eq!(v["url"], URL_A);
    assert_eq!(
        (v["width"].as_u64(), v["height"].as_u64()),
        (Some(96), Some(96))
    );
    let data = v["data"].as_str().unwrap();
    assert_eq!(data.len(), (96 * 96 * 3_usize).div_ceil(3) * 4);
    // The whole reply is under the frame limit, with room to spare.
    assert!(
        v.to_string().len() < cueferry_proto::MAX_FRAME - 1024,
        "{}",
        v.to_string().len()
    );
}

#[tokio::test]
async fn a_second_request_for_the_same_cover_does_not_fetch_again_and_a_new_track_does() {
    let d = start(Some(URL_A), false).await;
    let mut c = Client::new(d.path.clone());
    c.read("cover.current", json!({})).await.unwrap();
    c.read("cover.current", json!({})).await.unwrap();
    assert_eq!(d.asked.lock().unwrap().as_slice(), [URL_A]);
    d.hub.publish(state(Some(URL_B)));
    let v = c.read("cover.current", json!({})).await.unwrap();
    assert_eq!(v["url"], URL_B);
    assert_eq!(d.asked.lock().unwrap().as_slice(), [URL_A, URL_B]);
}

#[tokio::test]
async fn the_caller_cannot_choose_the_url() {
    let d = start(Some(URL_A), false).await;
    let mut c = Client::new(d.path.clone());
    let v = c
        .read(
            "cover.current",
            json!({"url": "https://evil.example/x.jpg"}),
        )
        .await
        .unwrap();
    assert_eq!(v["url"], URL_A);
    assert_eq!(
        d.asked.lock().unwrap().as_slice(),
        [URL_A],
        "only the state's URL is fetched"
    );
}

#[tokio::test]
async fn no_cover_or_a_bad_one_in_the_state_is_not_found_and_nothing_is_fetched() {
    for url in [
        None,
        Some("https://evil.example/a.jpg"),
        Some("http://i.scdn.co/image/ab67616d00001e02aaaa"),
    ] {
        let d = start(url, false).await;
        let mut c = Client::new(d.path.clone());
        let e = c.read("cover.current", json!({})).await.unwrap_err();
        assert_eq!(code_of(e), ErrorCode::NotFound, "{url:?}");
        assert!(d.asked.lock().unwrap().is_empty(), "{url:?}");
    }
}

#[tokio::test]
async fn a_failed_fetch_is_unavailable_and_is_not_remembered() {
    let d = start(Some(URL_A), true).await;
    let mut c = Client::new(d.path.clone());
    let e = c.read("cover.current", json!({})).await.unwrap_err();
    assert_eq!(code_of(e), ErrorCode::Unavailable);
    let _ = c.read("cover.current", json!({})).await;
    assert_eq!(
        d.asked.lock().unwrap().len(),
        2,
        "asked again, not served from a failure"
    );
}
