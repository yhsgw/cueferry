//! A Unix-socket IPC server. It sets a deadline per request and enforces the frame limit.
//!
//! `subscribe` / `unsubscribe` / `hub.status` are handled by this server with the [`Hub`].
//! Every other request is passed to the [`Handler`].

use crate::hub::Hub;
use crate::runtime::uid_allowed;
use headspot_proto::{
    ErrorCode, Event, FrameError, Request, Response, decode_request, encode_line, read_frame,
};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncWriteExt, BufReader};
use tokio::net::unix::OwnedWriteHalf;
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{Mutex, Notify};

/// The side that handles requests. An error is returned as an IPC error code and a description.
pub trait Handler: Send + Sync + 'static {
    fn handle(
        &self,
        req: Request,
    ) -> impl std::future::Future<Output = Result<Value, (ErrorCode, String)>> + Send;
}

/// The upper bound of a request's deadline.
const MAX_DEADLINE: Duration = Duration::from_secs(600);
/// The deadline for one write. A client that does not read is cut off after this time.
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);

/// Keep accepting connections. If the peer's UID is different, close without reading.
///
/// Connection tasks are held in a `JoinSet`. When this function is dropped (stopped), all connections are aborted too.
pub async fn serve<H: Handler>(
    listener: UnixListener,
    handler: Arc<H>,
    hub: Arc<Hub>,
    own_uid: u32,
    default_deadline: Duration,
) {
    let mut conns = tokio::task::JoinSet::new();
    loop {
        let accepted = tokio::select! {
            a = listener.accept() => a,
            // Reap the tasks of finished connections (so they do not pile up).
            Some(_) = conns.join_next(), if !conns.is_empty() => continue,
        };
        let stream = match accepted {
            Ok((s, _)) => s,
            Err(_) => {
                // Avoid spinning, for example when file descriptors run out.
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            }
        };
        match stream.peer_cred() {
            Ok(c) if uid_allowed(c.uid(), own_uid) => {}
            _ => continue,
        }
        conns.spawn(connection(
            stream,
            handler.clone(),
            hub.clone(),
            default_deadline,
        ));
    }
}

type Writer = Arc<Mutex<OwnedWriteHalf>>;

/// Write one frame with a deadline. On failure, false (the signal to close the connection).
async fn write_bytes(w: &Writer, bytes: &[u8]) -> bool {
    let mut g = w.lock().await;
    matches!(
        tokio::time::timeout(WRITE_TIMEOUT, g.write_all(bytes)).await,
        Ok(Ok(()))
    )
}

async fn send(w: &Writer, resp: &Response) -> bool {
    let bytes = match encode_line(resp) {
        Ok(b) => b,
        // If the response is too large, return it as an internal error.
        Err(_) => match encode_line(&Response::error(
            resp.id,
            ErrorCode::Internal,
            headspot_i18n::tr("応答が大きすぎます", "The response is too large"),
        )) {
            Ok(b) => b,
            Err(_) => return false,
        },
    };
    write_bytes(w, &bytes).await
}

/// The subscription's forwarding task. When stopped, it does not abort in the middle of writing a frame; it stops between frames.
struct Forwarder {
    cancel: Arc<Notify>,
    handle: tokio::task::JoinHandle<()>,
}

impl Forwarder {
    /// Stop cooperatively and wait for it to finish (a frame being written is written to the end).
    async fn stop(self) {
        self.cancel.notify_one();
        let _ = self.handle.await;
    }
    /// Only send the signal to stop, without waiting (when the connection ends).
    fn signal(self) {
        self.cancel.notify_one();
    }
}

/// When the stream ends (it overflowed and was cut off), tell the client to fetch again.
fn spawn_forwarder(mut sub: crate::hub::Subscription, w: Writer, close: Arc<Notify>) -> Forwarder {
    let generation = sub.generation;
    let cancel = Arc::new(Notify::new());
    let cancel2 = cancel.clone();
    let handle = tokio::spawn(async move {
        loop {
            let ev = tokio::select! {
                biased;
                _ = cancel2.notified() => return,
                ev = sub.rx.recv() => ev,
            };
            let Some(ev) = ev else { break };
            let Ok(bytes) = encode_line(&ev) else {
                continue;
            };
            if !write_bytes(&w, &bytes).await {
                close.notify_one();
                return;
            }
        }
        if let Ok(bytes) = encode_line(&Event::new("resync_required", generation, 0, json!({})))
            && !write_bytes(&w, &bytes).await
        {
            close.notify_one();
        }
    });
    Forwarder { cancel, handle }
}

async fn connection<H: Handler>(
    stream: UnixStream,
    handler: Arc<H>,
    hub: Arc<Hub>,
    default_deadline: Duration,
) {
    let (rd, wr) = stream.into_split();
    let w: Writer = Arc::new(Mutex::new(wr));
    let mut reader = BufReader::new(rd);
    let close = Arc::new(Notify::new());
    let mut forwarder: Option<Forwarder> = None;

    loop {
        // A write failure (a client that does not read) brings the signal to close.
        // Aborting in the middle of a read is fine, because the whole connection is closed.
        let frame = tokio::select! {
            _ = close.notified() => break,
            f = read_frame(&mut reader) => f,
        };
        let line = match frame {
            Ok(Some(l)) => l,
            Ok(None) => break,
            Err(FrameError::TooLarge) => {
                let r = Response::error(
                    0,
                    ErrorCode::FrameTooLarge,
                    headspot_i18n::tr("フレームが大きすぎます", "The frame is too large"),
                );
                send(&w, &r).await;
                break;
            }
            Err(_) => break,
        };
        let req = match decode_request(&line) {
            Ok(r) => r,
            Err(e) => {
                let r = Response::error(
                    e.id.unwrap_or(0),
                    e.code,
                    headspot_i18n::tr("要求を解釈できません", "Cannot parse the request"),
                );
                if !send(&w, &r).await {
                    break;
                }
                continue;
            }
        };
        let id = req.id;
        let ok = match req.method.as_str() {
            "subscribe" => {
                if let Some(f) = forwarder.take() {
                    f.stop().await;
                }
                let sub = hub.subscribe();
                let result = json!({
                    "generation": sub.generation, "seq": sub.seq, "state": sub.state
                });
                // Send the response first, then stream events (they already pile up in the queue).
                let ok = send(&w, &Response::ok(id, result)).await;
                forwarder = Some(spawn_forwarder(sub, w.clone(), close.clone()));
                ok
            }
            "unsubscribe" => {
                if let Some(f) = forwarder.take() {
                    f.stop().await;
                }
                send(&w, &Response::ok(id, json!({}))).await
            }
            "hub.status" => {
                let (generation, seq, _) = hub.snapshot();
                send(
                    &w,
                    &Response::ok(id, json!({"generation": generation, "seq": seq})),
                )
                .await
            }
            _ => {
                let deadline = req
                    .deadline_ms
                    .map(|ms| Duration::from_millis(ms.max(1)).min(MAX_DEADLINE))
                    .unwrap_or(default_deadline);
                // Build the response wording in the sender's language (do not rely on `headspotd`'s environment variables).
                let lang = req
                    .lang
                    .as_deref()
                    .and_then(headspot_i18n::Lang::from_code)
                    .unwrap_or_else(headspot_i18n::process_lang);
                let resp = match headspot_i18n::with_lang(
                    lang,
                    tokio::time::timeout(deadline, handler.handle(req)),
                )
                .await
                {
                    Ok(Ok(v)) => Response::ok(id, v),
                    Ok(Err((code, msg))) => Response::error(id, code, &msg),
                    Err(_) => Response::error(
                        id,
                        ErrorCode::DeadlineExceeded,
                        headspot_i18n::with_lang(lang, async {
                            headspot_i18n::tr(
                                "期限内に完了しませんでした",
                                "Did not finish in time",
                            )
                            .to_string()
                        })
                        .await
                        .as_str(),
                    ),
                };
                send(&w, &resp).await
            }
        };
        if !ok {
            break;
        }
    }
    if let Some(f) = forwarder {
        f.signal();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hub::Hub;
    use crate::runtime::{SOCKET_NAME, acquire_lock, bind_socket, own_uid, prepare_runtime_dir};
    use headspot_proto::{ErrorCode, MAX_FRAME, Request, encode_line};
    use serde_json::{Value, json};
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt, BufReader};
    use tokio::net::UnixStream;

    struct TestHandler;
    impl Handler for TestHandler {
        async fn handle(&self, req: Request) -> Result<Value, (ErrorCode, String)> {
            match req.method.as_str() {
                "ping" => Ok(json!({"pong": true})),
                "greet" => Err((
                    ErrorCode::BadRequest,
                    headspot_i18n::tr("こんにちは", "hello").into(),
                )),
                "slow" => {
                    tokio::time::sleep(Duration::from_secs(5)).await;
                    Ok(json!({}))
                }
                _ => Err((ErrorCode::UnknownMethod, "unknown".into())),
            }
        }
    }

    struct Fixture {
        _base: tempfile::TempDir,
        hub: Arc<Hub>,
        path: PathBuf,
        task: tokio::task::JoinHandle<()>,
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            self.task.abort();
        }
    }

    async fn start(default_deadline: Duration) -> Fixture {
        start_with(default_deadline, 5, 16).await
    }

    async fn start_with(default_deadline: Duration, generation: u64, capacity: usize) -> Fixture {
        let hub = Arc::new(Hub::new(generation, json!({"n": 0}), capacity));
        let base = tempfile::tempdir().unwrap();
        let dir = prepare_runtime_dir(base.path()).unwrap();
        let lock = acquire_lock(&dir).unwrap();
        let listener = bind_socket(&dir, &lock).unwrap();
        let hub2 = hub.clone();
        let task = tokio::spawn(async move {
            let _lock = lock;
            serve(
                listener,
                Arc::new(TestHandler),
                hub2,
                own_uid(),
                default_deadline,
            )
            .await;
        });
        Fixture {
            hub,
            path: dir.join(SOCKET_NAME),
            _base: base,
            task,
        }
    }

    async fn call(stream: &mut BufReader<UnixStream>, req: &Request) -> Value {
        stream
            .get_mut()
            .write_all(&encode_line(req).unwrap())
            .await
            .unwrap();
        read_value(stream).await
    }

    async fn read_value(stream: &mut BufReader<UnixStream>) -> Value {
        let line = headspot_proto::read_frame(stream).await.unwrap().unwrap();
        serde_json::from_slice(&line).unwrap()
    }

    async fn connect(f: &Fixture) -> BufReader<UnixStream> {
        BufReader::new(UnixStream::connect(&f.path).await.unwrap())
    }

    #[tokio::test]
    async fn messages_follow_the_language_of_each_request() {
        let f = start(Duration::from_millis(50)).await;
        let mut c = connect(&f).await;
        for (lang, want, late) in [
            (Some("en"), "hello", "Did not finish in time"),
            (Some("ja"), "こんにちは", "期限内に完了しませんでした"),
            // If omitted or unknown, the process language.
            (None, headspot_i18n::tr("こんにちは", "hello"), ""),
            (Some("xx"), headspot_i18n::tr("こんにちは", "hello"), ""),
        ] {
            let mut req = Request::new(1, "greet", json!({}));
            req.lang = lang.map(String::from);
            let v = call(&mut c, &req).await;
            assert_eq!(v["error"]["message"], want, "{lang:?}");
            if !late.is_empty() {
                let mut req = Request::new(2, "slow", json!({}));
                req.lang = lang.map(String::from);
                let v = call(&mut c, &req).await;
                assert_eq!(v["error"]["message"], late, "{lang:?}");
            }
        }
    }

    #[tokio::test]
    async fn ping_roundtrip_over_a_real_socket() {
        let f = start(Duration::from_secs(5)).await;
        let mut c = connect(&f).await;
        let v = call(&mut c, &Request::new(1, "ping", json!({}))).await;
        assert_eq!(v["id"], 1);
        assert_eq!(v["result"]["pong"], true);
    }

    #[tokio::test]
    async fn unknown_method_gets_an_error_and_the_connection_stays_usable() {
        let f = start(Duration::from_secs(5)).await;
        let mut c = connect(&f).await;
        let v = call(&mut c, &Request::new(1, "nope", json!({}))).await;
        assert_eq!(v["error"]["code"], "unknown_method");
        let v = call(&mut c, &Request::new(2, "ping", json!({}))).await;
        assert_eq!(v["id"], 2);
    }

    #[tokio::test]
    async fn bad_json_gets_bad_request_and_the_connection_stays_usable() {
        let f = start(Duration::from_secs(5)).await;
        let mut c = connect(&f).await;
        c.get_mut().write_all(b"{oops\n").await.unwrap();
        let v = read_value(&mut c).await;
        assert_eq!(v["error"]["code"], "bad_request");
        let v = call(&mut c, &Request::new(3, "ping", json!({}))).await;
        assert_eq!(v["id"], 3);
    }

    #[tokio::test]
    async fn unsupported_version_is_answered_with_the_request_id() {
        let f = start(Duration::from_secs(5)).await;
        let mut c = connect(&f).await;
        c.get_mut()
            .write_all(b"{\"v\":99,\"id\":8,\"method\":\"ping\"}\n")
            .await
            .unwrap();
        let v = read_value(&mut c).await;
        assert_eq!(v["id"], 8);
        assert_eq!(v["error"]["code"], "unsupported_version");
    }

    #[tokio::test]
    async fn request_deadline_is_enforced() {
        let f = start(Duration::from_secs(5)).await;
        let mut c = connect(&f).await;
        let mut req = Request::new(4, "slow", json!({}));
        req.deadline_ms = Some(50);
        let started = std::time::Instant::now();
        let v = call(&mut c, &req).await;
        assert_eq!(v["error"]["code"], "deadline_exceeded");
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[tokio::test]
    async fn default_deadline_applies_when_the_request_has_none() {
        let f = start(Duration::from_millis(50)).await;
        let mut c = connect(&f).await;
        let v = call(&mut c, &Request::new(5, "slow", json!({}))).await;
        assert_eq!(v["error"]["code"], "deadline_exceeded");
    }

    #[tokio::test]
    async fn oversized_frame_is_rejected_and_the_connection_is_closed() {
        let f = start(Duration::from_secs(5)).await;
        let mut c = connect(&f).await;
        let big = vec![b'a'; MAX_FRAME + 100];
        let _ = c.get_mut().write_all(&big).await;
        let _ = c.get_mut().write_all(b"\n").await;
        let v = read_value(&mut c).await;
        assert_eq!(v["error"]["code"], "frame_too_large");
        let mut rest = Vec::new();
        let n = tokio::time::timeout(Duration::from_secs(2), c.read_to_end(&mut rest))
            .await
            .unwrap()
            .unwrap_or(0);
        assert_eq!(n, 0);
    }

    #[tokio::test]
    async fn many_clients_are_served_independently() {
        let f = start(Duration::from_secs(5)).await;
        let mut tasks = Vec::new();
        for i in 0..20u64 {
            let path = f.path.clone();
            tasks.push(tokio::spawn(async move {
                let mut c = BufReader::new(UnixStream::connect(path).await.unwrap());
                let v = call(&mut c, &Request::new(i, "ping", json!({}))).await;
                assert_eq!(v["id"], i);
            }));
        }
        for t in tasks {
            t.await.unwrap();
        }
    }

    #[tokio::test]
    async fn subscribe_returns_snapshot_then_events_in_order() {
        let f = start_with(Duration::from_secs(5), 9, 16).await;
        f.hub.publish(json!({"n": 1}));
        let mut c = connect(&f).await;
        let v = call(&mut c, &Request::new(1, "subscribe", json!({}))).await;
        assert_eq!(v["result"]["generation"], 9);
        assert_eq!(v["result"]["seq"], 1);
        assert_eq!(v["result"]["state"]["n"], 1);
        f.hub.publish(json!({"n": 2}));
        f.hub.publish(json!({"n": 3}));
        let e = read_value(&mut c).await;
        assert_eq!(
            (e["event"].as_str(), e["seq"].as_u64()),
            (Some("state"), Some(2))
        );
        let e = read_value(&mut c).await;
        assert_eq!(e["seq"], 3);
        assert_eq!(e["generation"], 9);
    }

    #[tokio::test]
    async fn unsubscribe_stops_the_events() {
        let f = start(Duration::from_secs(5)).await;
        let mut c = connect(&f).await;
        call(&mut c, &Request::new(1, "subscribe", json!({}))).await;
        let v = call(&mut c, &Request::new(2, "unsubscribe", json!({}))).await;
        assert_eq!(v["id"], 2);
        f.hub.publish(json!({"n": 1}));
        let v = call(&mut c, &Request::new(3, "ping", json!({}))).await;
        assert_eq!(v["id"], 3, "an event arrived after unsubscribing");
    }

    #[tokio::test]
    async fn slow_subscriber_is_cut_off_and_told_to_resync_while_others_continue() {
        let f = start_with(Duration::from_secs(5), 1, 4).await;
        let mut slow = connect(&f).await;
        call(&mut slow, &Request::new(1, "subscribe", json!({}))).await;
        let mut fast = connect(&f).await;
        call(&mut fast, &Request::new(1, "subscribe", json!({}))).await;
        let fast_task = tokio::spawn(async move {
            let mut last = 0;
            while last < 200 {
                let e = read_value(&mut fast).await;
                last = e["seq"].as_u64().unwrap();
            }
            last
        });
        let pad = "x".repeat(30_000);
        for i in 1..=200u64 {
            f.hub.publish(json!({"n": i, "pad": pad}));
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        assert_eq!(fast_task.await.unwrap(), 200);
        // The slow subscriber has been cut off (only the fast subscriber remains).
        assert_eq!(f.hub.subscriber_count(), 1);
        // When the slow subscriber starts reading, the instruction to fetch again arrives after what had piled up.
        let mut got_resync = false;
        for _ in 0..300 {
            let e = tokio::time::timeout(Duration::from_secs(5), read_value(&mut slow))
                .await
                .expect("the instruction to fetch again did not arrive");
            if e["event"] == "resync_required" {
                got_resync = true;
                break;
            }
        }
        assert!(got_resync);
    }

    #[tokio::test]
    async fn status_reports_generation_without_a_handler_round_trip() {
        let f = start_with(Duration::from_secs(5), 42, 4).await;
        let mut c = connect(&f).await;
        let v = call(&mut c, &Request::new(1, "hub.status", json!({}))).await;
        assert_eq!(v["result"]["generation"], 42);
    }

    #[tokio::test]
    async fn unsubscribe_while_an_event_is_being_written_never_corrupts_a_frame() {
        let f = start_with(Duration::from_secs(5), 1, 64).await;
        let mut c = connect(&f).await;
        call(&mut c, &Request::new(1, "subscribe", json!({}))).await;
        // Deliver a large amount without reading, to stop the forwarding task in the middle of a write.
        let pad = "x".repeat(30_000);
        for i in 0..100u64 {
            f.hub.publish(json!({"n": i, "pad": pad}));
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
        c.get_mut()
            .write_all(&encode_line(&Request::new(2, "unsubscribe", json!({}))).unwrap())
            .await
            .unwrap();
        // Start reading. Every frame must be valid JSON.
        let mut got_response = false;
        for _ in 0..200 {
            let line =
                tokio::time::timeout(Duration::from_secs(5), headspot_proto::read_frame(&mut c))
                    .await
                    .expect("no response arrived")
                    .unwrap()
                    .expect("the connection closed");
            let v: Value = serde_json::from_slice(&line).expect("a broken frame");
            if v["id"] == 2 {
                got_response = true;
                break;
            }
        }
        assert!(got_response);
    }
}
