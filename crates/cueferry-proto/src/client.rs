//! IPC client. A mutating call is not resent automatically, even if the response is lost.
//!
//! - `read`: a request with no side effects. On a connection failure or disconnect, reconnect and retry once.
//! - `mutate`: a request with side effects. A failure after trying to send is `OutcomeUnknown` (unknown whether it ran). Not resent.
//! - For simple request/response use. Subscription events are discarded while waiting for a response.

use crate::{ErrorBody, PROTOCOL_VERSION, Request, encode_line, read_frame};
use cueferry_i18n::tr;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::io::{AsyncWriteExt, BufReader};
use tokio::net::UnixStream;

#[derive(Debug)]
pub enum ClientError {
    /// Cannot connect. Nothing was sent, so a retry is safe.
    Unavailable(String),
    /// No response after trying to send. Unknown whether it ran.
    OutcomeUnknown,
    /// A read request failed even after a retry.
    Io(String),
    /// An error response from the server.
    Server(ErrorBody),
    Protocol(String),
    /// A usage error (decided inside the CLI; nothing was sent to `cueferryd`).
    Usage,
}

impl std::fmt::Display for ClientError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unavailable(m) => write!(
                f,
                "{}",
                tr!(
                    "cueferryd に接続できません: {m}",
                    "Cannot connect to cueferryd: {m}"
                )
            ),
            Self::OutcomeUnknown => write!(
                f,
                "{}",
                tr(
                    "結果が不明です(実行された可能性があります)",
                    "The outcome is unknown (it may have been executed)"
                )
            ),
            Self::Io(m) => write!(f, "{}", tr!("通信エラー: {m}", "Communication error: {m}")),
            Self::Server(b) => write!(f, "{}", b.message),
            Self::Protocol(m) => {
                write!(f, "{}", tr!("プロトコルエラー: {m}", "Protocol error: {m}"))
            }
            Self::Usage => write!(f, "{}", tr("使い方が正しくありません", "Invalid usage")),
        }
    }
}

impl std::error::Error for ClientError {}

pub struct Client {
    path: PathBuf,
    conn: Option<BufReader<UnixStream>>,
    next_id: u64,
    reply_timeout: Duration,
}

enum Attempt {
    /// Failed before sending (could not connect).
    NotSent(ClientError),
    /// Failed after sending (a disconnect, a timeout).
    Lost,
    Done(Result<Value, ClientError>),
}

impl Client {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            conn: None,
            next_id: 1,
            reply_timeout: Duration::from_secs(30),
        }
    }

    pub fn with_reply_timeout(mut self, d: Duration) -> Self {
        self.reply_timeout = d;
        self
    }

    pub async fn read(&mut self, method: &str, params: Value) -> Result<Value, ClientError> {
        let mut last = ClientError::Io(tr("不明", "unknown").into());
        for _ in 0..2 {
            match self.attempt(method, &params).await {
                Attempt::Done(r) => return r,
                Attempt::NotSent(e) => last = e,
                Attempt::Lost => {
                    last = ClientError::Io(tr("接続が切れました", "The connection was lost").into())
                }
            }
        }
        Err(last)
    }

    pub async fn mutate(&mut self, method: &str, params: Value) -> Result<Value, ClientError> {
        match self.attempt(method, &params).await {
            Attempt::Done(r) => r,
            Attempt::NotSent(e) => Err(e),
            Attempt::Lost => Err(ClientError::OutcomeUnknown),
        }
    }

    async fn attempt(&mut self, method: &str, params: &Value) -> Attempt {
        // If the idle connection is readable (EOF or unread data), treat it as stale and drop it.
        // This avoids writing to a closed connection and ending up with "outcome unknown".
        if let Some(c) = &self.conn {
            let stale = !c.buffer().is_empty()
                || tokio::time::timeout(
                    Duration::ZERO,
                    c.get_ref().ready(tokio::io::Interest::READABLE),
                )
                .await
                .is_ok();
            if stale {
                self.conn = None;
            }
        }
        if self.conn.is_none() {
            match UnixStream::connect(&self.path).await {
                Ok(s) => self.conn = Some(BufReader::new(s)),
                Err(e) => return Attempt::NotSent(ClientError::Unavailable(e.to_string())),
            }
        }
        let id = self.next_id;
        self.next_id += 1;
        let req = Request::new(id, method, params.clone());
        let Ok(bytes) = encode_line(&req) else {
            return Attempt::Done(Err(ClientError::Protocol(
                tr("要求が大きすぎます", "The request is too large").into(),
            )));
        };
        let timeout = self.reply_timeout;
        let conn = self.conn.as_mut().expect("connected");
        let outcome = tokio::time::timeout(timeout, async {
            conn.get_mut().write_all(&bytes).await.ok()?;
            loop {
                let line = read_frame(conn).await.ok()??;
                let v: Value = serde_json::from_slice(&line).ok()?;
                // Discard events and responses to other requests.
                // When the server cannot parse a request, it returns an error with id=0. Treat that as the response to this request.
                let rid = v.get("id").and_then(Value::as_u64);
                if v.get("event").is_some()
                    || !(rid == Some(id) || (rid == Some(0) && v.get("error").is_some()))
                {
                    continue;
                }
                return Some(v);
            }
        })
        .await;
        match outcome {
            Ok(Some(v)) => Attempt::Done(parse_response(v)),
            _ => {
                // Do not reuse a broken connection.
                self.conn = None;
                Attempt::Lost
            }
        }
    }
}

fn parse_response(v: Value) -> Result<Value, ClientError> {
    if v.get("v").and_then(Value::as_u64) != Some(u64::from(PROTOCOL_VERSION)) {
        return Err(ClientError::Protocol(
            tr("プロトコル版が違います", "Protocol version mismatch").into(),
        ));
    }
    if let Some(e) = v.get("error") {
        return match serde_json::from_value::<ErrorBody>(e.clone()) {
            Ok(b) => Err(ClientError::Server(b)),
            Err(_) => Err(ClientError::Protocol(
                tr(
                    "エラー応答を解釈できません",
                    "Cannot parse the error response",
                )
                .into(),
            )),
        };
    }
    v.get("result")
        .cloned()
        .ok_or_else(|| ClientError::Protocol(tr("result がありません", "Missing result").into()))
}

/// A state subscriber. It holds a snapshot and receives updates with sequence numbers.
///
/// On a gap, a generation change, or `resync_required`, reconnect and fetch a fresh snapshot.
/// When the connection drops, `next_update` returns an error. The caller calls `reconnect` at intervals.
pub struct Subscriber {
    path: PathBuf,
    conn: Option<BufReader<UnixStream>>,
    tracker: crate::SeqTracker,
    state: Value,
    generation: u64,
}

impl Subscriber {
    pub async fn connect(path: &Path) -> Result<Self, ClientError> {
        let mut s = Self {
            path: path.to_path_buf(),
            conn: None,
            tracker: crate::SeqTracker::new(),
            state: Value::Null,
            generation: 0,
        };
        s.reconnect().await?;
        Ok(s)
    }

    pub fn state(&self) -> &Value {
        &self.state
    }

    /// `cueferryd`'s start generation. If it changes, `cueferryd` has restarted.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Reconnect and fetch a fresh snapshot.
    pub async fn reconnect(&mut self) -> Result<(), ClientError> {
        self.conn = None;
        let stream = UnixStream::connect(&self.path)
            .await
            .map_err(|e| ClientError::Unavailable(e.to_string()))?;
        let mut conn = BufReader::new(stream);
        let req = Request::new(1, "subscribe", Value::Null);
        let bytes = encode_line(&req).map_err(|e| ClientError::Protocol(e.to_string()))?;
        let io = |e: std::io::Error| ClientError::Io(e.to_string());
        conn.get_mut().write_all(&bytes).await.map_err(io)?;
        let resp = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let line = read_frame(&mut conn)
                    .await
                    .map_err(|e| ClientError::Io(e.to_string()))?
                    .ok_or_else(|| {
                        ClientError::Io(
                            tr("接続が閉じられました", "The connection was closed").into(),
                        )
                    })?;
                let v: Value = serde_json::from_slice(&line).map_err(|_| {
                    ClientError::Protocol(
                        tr("応答を解釈できません", "Cannot parse the response").into(),
                    )
                })?;
                if v.get("event").is_none() {
                    return Ok::<Value, ClientError>(v);
                }
            }
        })
        .await
        .map_err(|_| {
            ClientError::Io(tr("購読の応答がありません", "No response to the subscription").into())
        })??;
        let result = parse_response(resp)?;
        let (g, q) = (
            result["generation"].as_u64().unwrap_or(0),
            result["seq"].as_u64().unwrap_or(0),
        );
        self.tracker.reset(g, q);
        self.generation = g;
        self.state = result["state"].clone();
        self.conn = Some(conn);
        Ok(())
    }

    /// Wait for the next update. Returns when the state changed (or was fetched again). The caller decides the upper bound of the wait.
    pub async fn next_update(&mut self) -> Result<(), ClientError> {
        loop {
            let Some(conn) = self.conn.as_mut() else {
                return Err(ClientError::Unavailable(
                    tr("接続していません", "Not connected").into(),
                ));
            };
            let frame = read_frame(conn).await;
            let line = match frame {
                Ok(Some(l)) => l,
                _ => {
                    self.conn = None;
                    return Err(ClientError::Io(
                        tr("接続が切れました", "The connection was lost").into(),
                    ));
                }
            };
            let Ok(ev) = serde_json::from_slice::<crate::Event>(&line) else {
                continue; // A response after subscribing, or the like. Discard it.
            };
            match self.tracker.check_event(&ev) {
                crate::SeqCheck::Next => {
                    self.state = ev.data;
                    return Ok(());
                }
                crate::SeqCheck::Stale => {}
                crate::SeqCheck::Resync => {
                    self.reconnect().await?;
                    return Ok(());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Request, Response, decode_request, encode_line, read_frame};
    use serde_json::json;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncWriteExt, BufReader};
    use tokio::net::UnixListener;

    /// After receiving a request, close the connection without replying, up to `drop_first` times. After that, return ok.
    async fn fake_server(
        drop_first: usize,
    ) -> (tempfile::TempDir, std::path::PathBuf, Arc<AtomicUsize>) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.sock");
        let l = UnixListener::bind(&path).unwrap();
        let seen = Arc::new(AtomicUsize::new(0));
        let seen2 = seen.clone();
        tokio::spawn(async move {
            loop {
                let (st, _) = l.accept().await.unwrap();
                let seen = seen2.clone();
                tokio::spawn(async move {
                    let mut r = BufReader::new(st);
                    while let Ok(Some(line)) = read_frame(&mut r).await {
                        let n = seen.fetch_add(1, Ordering::SeqCst);
                        let req: Request = decode_request(&line).unwrap();
                        if n < drop_first {
                            return; // Close without replying
                        }
                        let resp = Response::ok(req.id, json!({"n": n}));
                        r.get_mut()
                            .write_all(&encode_line(&resp).unwrap())
                            .await
                            .unwrap();
                    }
                });
            }
        });
        (dir, path, seen)
    }

    #[tokio::test]
    async fn read_call_works() {
        let (_d, path, _) = fake_server(0).await;
        let mut c = Client::new(path);
        let v = c.read("ping", json!({})).await.unwrap();
        assert_eq!(v["n"], 0);
    }

    #[tokio::test]
    async fn mutation_is_never_resent_after_a_lost_response() {
        let (_d, path, seen) = fake_server(1).await;
        let mut c = Client::new(path);
        let e = c.mutate("next", json!({})).await.unwrap_err();
        assert!(matches!(e, ClientError::OutcomeUnknown));
        assert_eq!(seen.load(Ordering::SeqCst), 1, "was resent");
    }

    #[tokio::test]
    async fn read_call_reconnects_and_retries_once() {
        let (_d, path, seen) = fake_server(1).await;
        let mut c = Client::new(path);
        let v = c.read("status", json!({})).await.unwrap();
        assert_eq!(v["n"], 1);
        assert_eq!(seen.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn read_call_gives_up_after_one_retry() {
        let (_d, path, seen) = fake_server(10).await;
        let mut c = Client::new(path);
        assert!(c.read("status", json!({})).await.is_err());
        assert_eq!(seen.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn connect_failure_is_unavailable_and_nothing_was_sent() {
        let dir = tempfile::tempdir().unwrap();
        let mut c = Client::new(dir.path().join("none.sock"));
        assert!(matches!(
            c.mutate("next", json!({})).await.unwrap_err(),
            ClientError::Unavailable(_)
        ));
    }

    #[tokio::test]
    async fn server_error_is_returned_as_is() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.sock");
        let l = UnixListener::bind(&path).unwrap();
        tokio::spawn(async move {
            let (st, _) = l.accept().await.unwrap();
            let mut r = BufReader::new(st);
            let line = read_frame(&mut r).await.unwrap().unwrap();
            let req = decode_request(&line).unwrap();
            let resp = Response::error(req.id, crate::ErrorCode::Unauthenticated, "login");
            r.get_mut()
                .write_all(&encode_line(&resp).unwrap())
                .await
                .unwrap();
        });
        let mut c = Client::new(path);
        match c.read("x", json!({})).await.unwrap_err() {
            ClientError::Server(b) => assert_eq!(b.code, crate::ErrorCode::Unauthenticated),
            e => panic!("{e:?}"),
        }
    }

    #[tokio::test]
    async fn error_reply_with_id_zero_is_surfaced_without_waiting_for_the_timeout() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.sock");
        let l = UnixListener::bind(&path).unwrap();
        tokio::spawn(async move {
            let (st, _) = l.accept().await.unwrap();
            let mut r = BufReader::new(st);
            let _ = read_frame(&mut r).await;
            let resp = Response::error(0, crate::ErrorCode::BadRequest, "bad");
            r.get_mut()
                .write_all(&encode_line(&resp).unwrap())
                .await
                .unwrap();
            tokio::time::sleep(std::time::Duration::from_secs(30)).await;
        });
        let mut c = Client::new(path).with_reply_timeout(std::time::Duration::from_secs(5));
        let started = std::time::Instant::now();
        match c.mutate("x", json!({})).await.unwrap_err() {
            ClientError::Server(b) => assert_eq!(b.code, crate::ErrorCode::BadRequest),
            e => panic!("{e:?}"),
        }
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
    }

    #[tokio::test]
    async fn connection_closed_by_the_server_while_idle_is_replaced_before_a_mutation() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.sock");
        let l = UnixListener::bind(&path).unwrap();
        let seen = Arc::new(AtomicUsize::new(0));
        let seen2 = seen.clone();
        tokio::spawn(async move {
            // The first connection closes after answering once. The second and later answer normally.
            let mut first = true;
            loop {
                let (st, _) = l.accept().await.unwrap();
                let one_shot = std::mem::replace(&mut first, false);
                let seen = seen2.clone();
                tokio::spawn(async move {
                    let mut r = BufReader::new(st);
                    while let Ok(Some(line)) = read_frame(&mut r).await {
                        seen.fetch_add(1, Ordering::SeqCst);
                        let req: Request = decode_request(&line).unwrap();
                        let resp = Response::ok(req.id, json!({}));
                        r.get_mut()
                            .write_all(&encode_line(&resp).unwrap())
                            .await
                            .unwrap();
                        if one_shot {
                            return;
                        }
                    }
                });
            }
        });
        let mut c = Client::new(path);
        c.mutate("a", json!({})).await.unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        // Do not write to the closed connection; reconnect and run. It does not become "outcome unknown".
        c.mutate("b", json!({})).await.unwrap();
        assert_eq!(seen.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn silent_server_times_out_as_outcome_unknown_for_mutations() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.sock");
        let l = UnixListener::bind(&path).unwrap();
        tokio::spawn(async move {
            let (st, _) = l.accept().await.unwrap();
            let mut r = BufReader::new(st);
            let _ = read_frame(&mut r).await;
            tokio::time::sleep(std::time::Duration::from_secs(30)).await;
        });
        let mut c = Client::new(path).with_reply_timeout(std::time::Duration::from_millis(100));
        assert!(matches!(
            c.mutate("next", json!({})).await.unwrap_err(),
            ClientError::OutcomeUnknown
        ));
    }
}
