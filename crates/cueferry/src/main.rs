//! The `cueferry` executable. It only decides the socket location and calls `run`.

use cueferry_proto::paths::{self, Os};
use std::path::PathBuf;

fn socket_path() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("CUEFERRY_SOCKET") {
        return Some(PathBuf::from(p));
    }
    let base = paths::runtime_base(Os::CURRENT, |k| std::env::var(k).ok())?;
    Some(base.join("cueferry/cueferryd.sock"))
}

#[tokio::main]
async fn main() {
    let Some(socket) = socket_path() else {
        eprintln!("{}", cueferry_i18n::ts!("cmd-no-runtime-dir"));
        std::process::exit(1);
    };
    if paths::socket_path_too_long(Os::CURRENT, &socket) {
        eprintln!(
            "{}",
            cueferry_i18n::t!(
                "cmd-socket-path-too-long",
                path = socket.display(),
                max = Os::CURRENT.max_socket_path()
            )
        );
        std::process::exit(1);
    }
    let args: Vec<String> = std::env::args().collect();
    let code = cueferry::run(
        args,
        &socket,
        Box::new(cueferry::tui::open_browser),
        &mut std::io::stdout(),
        &mut std::io::stderr(),
    )
    .await;
    std::process::exit(code);
}
