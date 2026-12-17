//! `cueferry login`: the browser login flow.

use super::*;
use cueferry_proto::paths::{self, Os};

/// Login: receive the URL, open the browser, and wait until it completes.
pub(crate) async fn login(
    client: &mut Client,
    opener: &Opener,
    json: bool,
    out: Out<'_>,
    err: Out<'_>,
) -> Result<(), ClientError> {
    let started = client.mutate("auth.login_start", json!({})).await?;
    let url = started["url"].as_str().unwrap_or_default().to_string();
    // With JSON, only the result goes to standard output, so the guidance goes to standard error.
    let note: Out<'_> = if json { err } else { out };
    let mut url_file = None;
    if opener(&url) {
        let _ = writeln!(note, "{}", ts!("cmd-login-browser-opened"));
    } else {
        // To keep the Client ID off the screen, the URL is written to a file only the user can read.
        let dir = paths::runtime_base(Os::CURRENT, |k| std::env::var(k).ok());
        match dir
            .ok_or_else(|| std::io::Error::other(ts!("cmd-login-no-runtime-dir")))
            .and_then(|d| write_url_file(&d, &url))
        {
            Ok(p) => {
                url_file = Some(p.clone());
                let _ = writeln!(note, "{}", ts!("cmd-login-browser-failed"));
                let _ = writeln!(note, "  {}", p.display());
            }
            Err(e) => {
                return Err(ClientError::Io(t!("cmd-login-url-handoff-failed", e = e)));
            }
        }
    }
    // Wait a little longer than cueferryd's listener (300 seconds).
    let deadline = tokio::time::Instant::now() + Duration::from_secs(320);
    let result = loop {
        let s = match client.read("auth.login_status", json!({})).await {
            Ok(s) => s,
            Err(e) => break Err(e),
        };
        match s["state"].as_str() {
            Some("done") => {
                render(json, out, json!({"ok": true}), ts!("cmd-login-done"));
                break Ok(());
            }
            Some("failed") => {
                let m = s["error"]
                    .as_str()
                    .unwrap_or(ts!("cmd-login-failed"))
                    .to_string();
                break Err(ClientError::Server(cueferry_proto::ErrorBody {
                    code: ErrorCode::Unauthenticated,
                    message: m,
                }));
            }
            Some("waiting") => {}
            // For example idle: the login attempt was lost, say because cueferryd restarted.
            _ => {
                break Err(ClientError::Server(cueferry_proto::ErrorBody {
                    code: ErrorCode::Unavailable,
                    message: ts!("cmd-login-lost").into(),
                }));
            }
        }
        if tokio::time::Instant::now() >= deadline {
            break Err(ClientError::Io(ts!("cmd-login-timeout").into()));
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    };
    // The file with the URL is deleted regardless of the result.
    if let Some(p) = url_file {
        let _ = std::fs::remove_file(p);
    }
    result
}

/// Write the authorization URL to a file only the user can read (0600). An old file is recreated (its permissions are not inherited).
pub fn write_url_file(dir: &Path, url: &str) -> std::io::Result<std::path::PathBuf> {
    let path = dir.join("cueferry-login-url");
    match std::fs::remove_file(&path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)?;
    if let Err(e) = f.write_all(url.as_bytes()) {
        // On a write failure, do not leave a half-written file.
        drop(f);
        let _ = std::fs::remove_file(&path);
        return Err(e);
    }
    Ok(path)
}
