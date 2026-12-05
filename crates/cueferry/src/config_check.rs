//! The settings part of `cueferry doctor`: where the Client ID comes from and whether the files are safe.
//! It looks only at this shell's view (the environment and `~/.config/cueferry`), and never shows a value.

use cueferry_i18n::tr;
use cueferry_proto::config::{
    CLIENT_ID_ENV, CLIENT_ID_FILE, ClientIdStatus, LEFTOVER_API_KEY_FILE, Note, Report,
};
use serde_json::{Value, json};
use std::path::Path;

/// Lines for `doctor`: `(ok, text)`. A warning is an `ok` line whose text says so, like the Soloist expiry warning.
///
/// A Client ID that is not found here is a problem only when `cueferryd` is not running: a running daemon has one,
/// possibly from an environment this shell does not have (for example a systemd drop-in).
pub fn lines(report: &Report, daemon_up: bool) -> Vec<(bool, String)> {
    let mut v = Vec::new();
    match &report.client_id {
        ClientIdStatus::Env => v.push((
            true,
            tr!(
                "Client ID: 設定済み(環境変数 {})",
                "Client ID: set (environment variable {})",
                CLIENT_ID_ENV
            ),
        )),
        ClientIdStatus::File(p) => v.push((
            true,
            tr!(
                "Client ID: 設定済み({})",
                "Client ID: set ({})",
                p.display()
            ),
        )),
        _ if daemon_up => {}
        ClientIdStatus::Missing(Some(p)) => {
            let dir = p.parent().unwrap_or(Path::new("."));
            v.push((
                false,
                tr!(
                    "Client ID: 未設定。{0} に入れる(権限 600)か、環境変数 {1} で渡してください。作成例: (umask 077; mkdir -p {2}; read -rs ID && printf '%s\\n' \"$ID\" > {0})",
                    "Client ID: not set. Put it in {0} (mode 600) or set the environment variable {1}. To create the file: (umask 077; mkdir -p {2}; read -rs ID && printf '%s\\n' \"$ID\" > {0})",
                    p.display(),
                    CLIENT_ID_ENV,
                    dir.display()
                ),
            ));
        }
        ClientIdStatus::Missing(None) => v.push((
            false,
            tr!(
                "Client ID: 未設定。HOME が未設定のため設定ファイルの場所が決まりません。環境変数 {} で渡してください",
                "Client ID: not set. HOME is not set, so the settings file cannot be located. Set the environment variable {}",
                CLIENT_ID_ENV
            ),
        )),
        ClientIdStatus::Empty(p) => v.push((
            false,
            tr!(
                "Client ID: {} が空です",
                "Client ID: {} is empty",
                p.display()
            ),
        )),
        ClientIdStatus::Unreadable(p) => v.push((
            false,
            tr!(
                "Client ID: {} を読めません",
                "Client ID: cannot read {}",
                p.display()
            ),
        )),
    }
    for note in &report.notes {
        match note {
            Note::LooseMode { path, mode } => {
                let want = if path.is_dir() { "700" } else { "600" };
                v.push((
                    true,
                    tr!(
                        "設定: 警告: {0} は他のユーザーも読み書きできます(権限 {1:o})。`chmod {2} {0}` を実行してください",
                        "Settings: warning: {0} is accessible to other users (mode {1:o}). Run `chmod {2} {0}`",
                        path.display(),
                        mode,
                        want
                    ),
                ));
            }
            Note::LeftoverApiKey(p) => v.push((
                true,
                tr!(
                    "設定: {} は使われません(Soloist の API キーは Soloist が保管します)。削除してかまいません",
                    "Settings: {} is no longer used (Soloist keeps its API key itself); it can be deleted",
                    p.display()
                ),
            )),
        }
    }
    v
}

/// The `config` object of `doctor --json`. Paths and modes only; never a value.
pub fn json(report: &Report) -> Value {
    let client_id = match &report.client_id {
        ClientIdStatus::Env => json!({"source": "env", "name": CLIENT_ID_ENV}),
        ClientIdStatus::File(p) => json!({"source": "file", "path": p}),
        ClientIdStatus::Missing(p) => json!({"source": "missing", "path": p}),
        ClientIdStatus::Empty(p) => json!({"source": "empty", "path": p}),
        ClientIdStatus::Unreadable(p) => json!({"source": "unreadable", "path": p}),
    };
    let loose: Vec<Value> = report
        .notes
        .iter()
        .filter_map(|n| match n {
            Note::LooseMode { path, mode } => {
                Some(json!({"path": path, "mode": format!("{mode:o}")}))
            }
            Note::LeftoverApiKey(_) => None,
        })
        .collect();
    json!({
        "client_id": client_id,
        "client_id_file": CLIENT_ID_FILE,
        "leftover_api_key": report.notes.iter().any(|n| matches!(n, Note::LeftoverApiKey(_))),
        "leftover_api_key_file": LEFTOVER_API_KEY_FILE,
        "loose_modes": loose,
    })
}
