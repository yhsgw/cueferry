//! The settings part of `cueferry doctor`: where the Client ID comes from and whether the files are safe.
//! It looks only at this shell's view (the environment and `~/.config/cueferry`), and never shows a value.

use cueferry_i18n::t;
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
            t!(
                "cli-client-id-set-environment-variable",
                env_var = CLIENT_ID_ENV
            ),
        )),
        ClientIdStatus::File(p) => v.push((true, t!("cli-client-id-set", path = p.display()))),
        _ if daemon_up => {}
        ClientIdStatus::Missing(Some(p)) => {
            let dir = p.parent().unwrap_or(Path::new("."));
            v.push((
                false,
                t!(
                    "cli-client-id-not-set-put-it",
                    path = p.display(),
                    env_var = CLIENT_ID_ENV,
                    dir = dir.display()
                ),
            ));
        }
        ClientIdStatus::Missing(None) => v.push((
            false,
            t!("cli-client-id-not-set-home-is", env_var = CLIENT_ID_ENV),
        )),
        ClientIdStatus::Empty(p) => {
            v.push((false, t!("cli-client-id-is-empty", path = p.display())))
        }
        ClientIdStatus::Unreadable(p) => {
            v.push((false, t!("cli-client-id-cannot-read", path = p.display())))
        }
    }
    for note in &report.notes {
        match note {
            Note::LooseMode { path, mode } => {
                let want = if path.is_dir() { "700" } else { "600" };
                v.push((
                    true,
                    t!(
                        "cli-settings-warning-0-is-accessible-to",
                        path = path.display(),
                        mode = format!("{mode:o}"),
                        want = want
                    ),
                ));
            }
            Note::LeftoverApiKey(p) => v.push((
                true,
                t!("cli-settings-is-no-longer-used-soloist", path = p.display()),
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
