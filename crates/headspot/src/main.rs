//! The `headspot` executable. It only decides the socket location and calls `run`.

use std::path::PathBuf;

fn socket_path() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("HEADSPOT_SOCKET") {
        return Some(PathBuf::from(p));
    }
    let base = std::env::var("XDG_RUNTIME_DIR").ok()?;
    Some(PathBuf::from(base).join("headspot/headspotd.sock"))
}

/// Open the browser with `xdg-open`. It does not wait for it to exit (so the CLI does not stall even if the browser keeps running in the foreground).
/// The URL is passed as an argument (it may be visible in the process list; `xdg-open` has no other way to receive it).
fn open_browser(url: &str) -> bool {
    match std::process::Command::new("xdg-open")
        .arg(url)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    {
        Ok(mut child) => {
            // Reap it on another thread so no zombie is left.
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            true
        }
        Err(_) => false,
    }
}

#[tokio::main]
async fn main() {
    let Some(socket) = socket_path() else {
        eprintln!(
            "{}",
            headspot_i18n::tr(
                "エラー: XDG_RUNTIME_DIR が未設定です(HEADSPOT_SOCKET でソケットを指定できます)",
                "Error: XDG_RUNTIME_DIR is not set (you can set the socket with HEADSPOT_SOCKET)"
            )
        );
        std::process::exit(1);
    };
    let args: Vec<String> = std::env::args().collect();
    let code = headspot::run(
        args,
        &socket,
        Box::new(open_browser),
        &mut std::io::stdout(),
        &mut std::io::stderr(),
    )
    .await;
    std::process::exit(code);
}
