//! Loopback listener. Receives the redirect after authorization and takes the authorization code out exactly once.
//!
//! Connections are handled one at a time (a simple M0 implementation). Each connection's read has a deadline.

use crate::callback::{CallbackError, parse_callback};
use headspot_i18n::tr;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// Listener failures.
#[derive(Debug, PartialEq, Eq)]
pub enum LoginError {
    /// No valid callback arrived before the deadline.
    Timeout,
    /// The user denied it, or Spotify returned an error.
    Denied(String),
    /// An I/O failure.
    Io(String),
}

impl std::fmt::Display for LoginError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Timeout => write!(
                f,
                "{}",
                tr(
                    "期限内に認可が完了しませんでした",
                    "Authorization did not complete in time"
                )
            ),
            Self::Denied(e) => write!(
                f,
                "{}",
                tr!(
                    "認可が拒否されました({e})",
                    "Authorization was denied ({e})"
                )
            ),
            Self::Io(m) => write!(f, "{}", tr!("入出力エラー: {m}", "I/O error: {m}")),
        }
    }
}

impl std::error::Error for LoginError {}

/// Wait for a valid callback and return the authorization code.
///
/// - If it is valid (`state` matches and there is a `code`), reply 200 and finish.
/// - If the user denied it (`state` matches and there is an `error`), finish.
/// - Anything else (a wrong path, a `state` mismatch, a malformed request) gets a rejection reply and the wait continues,
///   so that one stray access by a third party cannot make the login fail.
/// - At the deadline, `Timeout`.
pub async fn wait_for_callback(
    listener: &TcpListener,
    expected_path: &str,
    expected_state: &str,
    timeout: Duration,
) -> Result<String, LoginError> {
    wait_for_callback_observed(
        listener,
        expected_path,
        expected_state,
        timeout,
        &mut |_| {},
    )
    .await
}

/// A variant of `wait_for_callback` that passes diagnostics about rejected requests.
/// The diagnostics contain only the method, the path (without the query), and the reason; never the values of `state` or `code`.
pub async fn wait_for_callback_observed(
    listener: &TcpListener,
    expected_path: &str,
    expected_state: &str,
    timeout: Duration,
    observe: &mut (dyn FnMut(&str) + Send),
) -> Result<String, LoginError> {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        let accepted = tokio::time::timeout_at(deadline, listener.accept())
            .await
            .map_err(|_| LoginError::Timeout)?;
        let (mut stream, _) = accepted.map_err(|e| LoginError::Io(e.to_string()))?;

        // Reading one connection is bounded by the earlier of a short deadline and the overall deadline.
        let per_conn = (tokio::time::Instant::now() + READ_TIMEOUT).min(deadline);
        let line = match tokio::time::timeout_at(per_conn, read_request_line(&mut stream)).await {
            Ok(Ok(line)) => line,
            _ => {
                observe(tr(
                    "要求を読み取れませんでした(空の接続、または期限切れ)",
                    "Could not read the request (empty connection or timeout)",
                ));
                let _ = respond(&mut stream, 400, "Bad Request", PAGE_BAD).await;
                continue;
            }
        };

        match parse_callback(&line, expected_path, expected_state) {
            Ok(code) => {
                let _ = respond(&mut stream, 200, "OK", PAGE_OK).await;
                return Ok(code);
            }
            Err(CallbackError::Denied(e)) => {
                observe(&tr!("{}: 拒否 ({e})", "{}: denied ({e})", describe(&line)));
                let _ = respond(&mut stream, 400, "Bad Request", PAGE_DENIED).await;
                return Err(LoginError::Denied(e));
            }
            Err(CallbackError::WrongPath) => {
                observe(&tr!("{}: パスが違う", "{}: wrong path", describe(&line)));
                let _ = respond(&mut stream, 404, "Not Found", PAGE_NOT_FOUND).await;
            }
            Err(CallbackError::WrongMethod) => {
                observe(&tr!(
                    "{}: メソッドが違う",
                    "{}: wrong method",
                    describe(&line)
                ));
                let _ = respond(&mut stream, 405, "Method Not Allowed", PAGE_BAD).await;
            }
            Err(e) => {
                let why = match e {
                    CallbackError::StateMismatch => tr("state が一致しない", "state mismatch"),
                    CallbackError::MissingState => tr("state がない", "missing state"),
                    CallbackError::MissingCode => tr("code がない", "missing code"),
                    _ => tr("形式が不正", "malformed"),
                };
                observe(&format!("{}: {why}", describe(&line)));
                let _ = respond(&mut stream, 400, "Bad Request", PAGE_BAD).await;
            }
        }
    }
}

/// Extract only the method and the path (no query, at most 64 characters, no control characters) from a request line.
fn describe(line: &str) -> String {
    let mut it = line.split_whitespace();
    let method: String = it.next().unwrap_or("?").chars().take(8).collect();
    let target = it.next().unwrap_or("?");
    let path = target.split(['?', '#']).next().unwrap_or("");
    let path: String = path.chars().filter(|c| !c.is_control()).take(64).collect();
    format!("{method} {path}")
}

/// The deadline for reading the request line of one connection.
const READ_TIMEOUT: Duration = Duration::from_secs(3);
/// The maximum length of a request line.
const MAX_LINE: usize = 8 * 1024;

// A fixed body that does not reflect the input (to avoid reflected script injection).
const PAGE_OK: &str = "<!doctype html><meta charset=\"utf-8\"><title>headspot</title><p>認可が完了しました。このタブは閉じてかまいません。<br>Authorization complete. You can close this tab.</p>";
const PAGE_DENIED: &str = "<!doctype html><meta charset=\"utf-8\"><title>headspot</title><p>認可が拒否されました。<br>Authorization was denied.</p>";
const PAGE_BAD: &str = "<!doctype html><meta charset=\"utf-8\"><title>headspot</title><p>この要求は受け付けられません。<br>This request is not accepted.</p>";
const PAGE_NOT_FOUND: &str = "<!doctype html><meta charset=\"utf-8\"><title>headspot</title><p>見つかりません。<br>Not found.</p>";

/// Read only the first line of the request. A line longer than `MAX_LINE` is rejected.
async fn read_request_line(stream: &mut TcpStream) -> std::io::Result<String> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 1024];
    loop {
        let n = stream.read(&mut chunk).await?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
        if buf.contains(&b'\n') {
            break;
        }
        if buf.len() > MAX_LINE {
            return Err(std::io::Error::other(tr(
                "リクエスト行が長すぎます",
                "The request line is too long",
            )));
        }
    }
    let end = buf.iter().position(|&b| b == b'\n').unwrap_or(buf.len());
    Ok(String::from_utf8_lossy(&buf[..end])
        .trim_end_matches('\r')
        .to_string())
}

/// Reply with a fixed body and close the connection. Forbid caching and the Referer header so a URL containing the code does not leak.
async fn respond(
    stream: &mut TcpStream,
    status: u16,
    reason: &str,
    body: &str,
) -> std::io::Result<()> {
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\n\
         Content-Type: text/html; charset=utf-8\r\n\
         Content-Length: {}\r\n\
         Cache-Control: no-store\r\n\
         Referrer-Policy: no-referrer\r\n\
         X-Content-Type-Options: nosniff\r\n\
         Connection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).await?;
    stream.write_all(body.as_bytes()).await?;
    stream.shutdown().await
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpStream;

    const PATH: &str = "/callback";
    const STATE: &str = "state-0123456789abcdef";

    /// Send one request and return the whole response.
    async fn request(addr: std::net::SocketAddr, line: &str) -> String {
        let mut s = TcpStream::connect(addr).await.unwrap();
        s.write_all(format!("{line}\r\nHost: 127.0.0.1\r\n\r\n").as_bytes())
            .await
            .unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).await.unwrap();
        out
    }

    async fn start() -> (TcpListener, std::net::SocketAddr) {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let a = l.local_addr().unwrap();
        (l, a)
    }

    #[tokio::test]
    async fn returns_code_on_valid_callback_and_responds_200() {
        let (l, addr) = start().await;
        let waiter = tokio::spawn(async move {
            wait_for_callback(&l, PATH, STATE, Duration::from_secs(5)).await
        });
        let resp = request(
            addr,
            &format!("GET /callback?code=C0DE&state={STATE} HTTP/1.1"),
        )
        .await;
        assert!(resp.starts_with("HTTP/1.1 200"), "{resp}");
        assert_eq!(waiter.await.unwrap(), Ok("C0DE".to_string()));
    }

    #[tokio::test]
    async fn response_has_privacy_headers() {
        let (l, addr) = start().await;
        let waiter = tokio::spawn(async move {
            wait_for_callback(&l, PATH, STATE, Duration::from_secs(5)).await
        });
        let resp = request(
            addr,
            &format!("GET /callback?code=C&state={STATE} HTTP/1.1"),
        )
        .await;
        let lower = resp.to_lowercase();
        assert!(lower.contains("referrer-policy: no-referrer"), "{resp}");
        assert!(lower.contains("cache-control: no-store"), "{resp}");
        assert!(lower.contains("content-type: text/html"), "{resp}");
        let _ = waiter.await;
    }

    #[tokio::test]
    async fn forged_state_is_rejected_but_login_keeps_waiting() {
        let (l, addr) = start().await;
        let waiter = tokio::spawn(async move {
            wait_for_callback(&l, PATH, STATE, Duration::from_secs(5)).await
        });
        let bad = request(addr, "GET /callback?code=EVIL&state=forged HTTP/1.1").await;
        assert!(bad.starts_with("HTTP/1.1 400"), "{bad}");
        let good = request(
            addr,
            &format!("GET /callback?code=GOOD&state={STATE} HTTP/1.1"),
        )
        .await;
        assert!(good.starts_with("HTTP/1.1 200"), "{good}");
        assert_eq!(waiter.await.unwrap(), Ok("GOOD".to_string()));
    }

    #[tokio::test]
    async fn unrelated_paths_get_404_and_waiting_continues() {
        let (l, addr) = start().await;
        let waiter = tokio::spawn(async move {
            wait_for_callback(&l, PATH, STATE, Duration::from_secs(5)).await
        });
        let r = request(addr, "GET /favicon.ico HTTP/1.1").await;
        assert!(r.starts_with("HTTP/1.1 404"), "{r}");
        let _ = request(
            addr,
            &format!("GET /callback?code=OK&state={STATE} HTTP/1.1"),
        )
        .await;
        assert_eq!(waiter.await.unwrap(), Ok("OK".to_string()));
    }

    #[tokio::test]
    async fn non_get_and_garbage_are_rejected_and_waiting_continues() {
        let (l, addr) = start().await;
        let waiter = tokio::spawn(async move {
            wait_for_callback(&l, PATH, STATE, Duration::from_secs(5)).await
        });
        let r1 = request(
            addr,
            &format!("POST /callback?code=X&state={STATE} HTTP/1.1"),
        )
        .await;
        assert!(
            r1.starts_with("HTTP/1.1 400") || r1.starts_with("HTTP/1.1 405"),
            "{r1}"
        );
        let r2 = request(addr, "garbage").await;
        assert!(r2.starts_with("HTTP/1.1 400"), "{r2}");
        let _ = request(
            addr,
            &format!("GET /callback?code=OK2&state={STATE} HTTP/1.1"),
        )
        .await;
        assert_eq!(waiter.await.unwrap(), Ok("OK2".to_string()));
    }

    #[tokio::test]
    async fn user_denial_ends_the_attempt() {
        let (l, addr) = start().await;
        let waiter = tokio::spawn(async move {
            wait_for_callback(&l, PATH, STATE, Duration::from_secs(5)).await
        });
        let _ = request(
            addr,
            &format!("GET /callback?error=access_denied&state={STATE} HTTP/1.1"),
        )
        .await;
        assert_eq!(
            waiter.await.unwrap(),
            Err(LoginError::Denied("access_denied".into()))
        );
    }

    #[tokio::test]
    async fn forged_denial_does_not_end_the_attempt() {
        let (l, addr) = start().await;
        let waiter = tokio::spawn(async move {
            wait_for_callback(&l, PATH, STATE, Duration::from_secs(5)).await
        });
        let _ = request(
            addr,
            "GET /callback?error=access_denied&state=forged HTTP/1.1",
        )
        .await;
        let _ = request(
            addr,
            &format!("GET /callback?code=REAL&state={STATE} HTTP/1.1"),
        )
        .await;
        assert_eq!(waiter.await.unwrap(), Ok("REAL".to_string()));
    }

    #[tokio::test]
    async fn observer_reports_rejections_without_leaking_values() {
        let (l, addr) = start().await;
        let waiter = tokio::spawn(async move {
            let mut seen: Vec<String> = Vec::new();
            let r = wait_for_callback_observed(&l, PATH, STATE, Duration::from_secs(5), &mut |m| {
                seen.push(m.to_string())
            })
            .await;
            (r, seen)
        });
        let _ = request(addr, "GET /favicon.ico?x=SECRETQ HTTP/1.1").await;
        let _ = request(addr, "GET /callback?code=SECRETC&state=SECRETS HTTP/1.1").await;
        let _ = request(
            addr,
            &format!("GET /callback?code=OK&state={STATE} HTTP/1.1"),
        )
        .await;
        let (r, seen) = waiter.await.unwrap();
        assert_eq!(r, Ok("OK".to_string()));
        assert_eq!(seen.len(), 2, "{seen:?}");
        assert!(seen[0].contains("/favicon.ico"), "{seen:?}");
        assert!(seen[1].contains("state"), "{seen:?}");
        let all = seen.join("\n");
        for secret in ["SECRETQ", "SECRETC", "SECRETS"] {
            assert!(!all.contains(secret), "{all}");
        }
    }

    #[tokio::test]
    async fn times_out_when_nothing_arrives() {
        let (l, _addr) = start().await;
        let r = wait_for_callback(&l, PATH, STATE, Duration::from_millis(200)).await;
        assert_eq!(r, Err(LoginError::Timeout));
    }

    #[tokio::test]
    async fn silent_connection_does_not_block_past_the_deadline() {
        let (l, addr) = start().await;
        // A client that only connects and sends nothing.
        let _idle = TcpStream::connect(addr).await.unwrap();
        let r = wait_for_callback(&l, PATH, STATE, Duration::from_millis(500)).await;
        assert_eq!(r, Err(LoginError::Timeout));
    }
}
