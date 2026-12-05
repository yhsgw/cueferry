//! Where the settings live, and how the Client ID is found. Shared by `cueferry` (the `doctor` check) and `cueferryd`.
//!
//! Only the Client ID is a setting. It is read from `CUEFERRY_CLIENT_ID` if that is set and not empty,
//! otherwise from `client_id.txt` in the config directory. Values are never printed by this module.

use std::path::{Path, PathBuf};

/// A source of environment variables (the real environment, or a fixed map in tests).
pub type Get<'a> = &'a (dyn Fn(&str) -> Option<String> + Sync);

pub const CLIENT_ID_ENV: &str = "CUEFERRY_CLIENT_ID";
pub const CLIENT_ID_FILE: &str = "client_id.txt";
/// An old setup step saved the Soloist API key here. It is no longer used.
pub const LEFTOVER_API_KEY_FILE: &str = "api_key.txt";

/// The real process environment.
pub fn process_env(key: &str) -> Option<String> {
    std::env::var(key).ok()
}

/// `$XDG_CONFIG_HOME/cueferry`, or `~/.config/cueferry` if that is unset or empty. `None` if neither base is set.
pub fn config_dir_with(get: Get<'_>) -> Option<PathBuf> {
    let nonempty = |k: &str| get(k).filter(|v| !v.is_empty());
    let base = match nonempty("XDG_CONFIG_HOME") {
        Some(x) => PathBuf::from(x),
        None => PathBuf::from(nonempty("HOME")?).join(".config"),
    };
    Some(base.join("cueferry"))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientIdSource {
    Env,
    File(PathBuf),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientIdError {
    /// Neither `XDG_CONFIG_HOME` nor `HOME` is set, and the environment variable is not set either.
    NoConfigDir,
    /// The file could not be read (usually: it does not exist).
    Unreadable { path: PathBuf, reason: String },
    /// The file exists but holds only whitespace.
    Empty(PathBuf),
}

/// Find the Client ID: the environment variable first, then the file. The value is trimmed.
pub fn client_id_with(
    get: Get<'_>,
    read: &dyn Fn(&Path) -> std::io::Result<String>,
) -> Result<(String, ClientIdSource), ClientIdError> {
    if let Some(v) = env_client_id(get) {
        return Ok((v, ClientIdSource::Env));
    }
    let dir = config_dir_with(get).ok_or(ClientIdError::NoConfigDir)?;
    let path = dir.join(CLIENT_ID_FILE);
    let raw = read(&path).map_err(|e| ClientIdError::Unreadable {
        path: path.clone(),
        reason: e.to_string(),
    })?;
    let id = raw.trim();
    if id.is_empty() {
        return Err(ClientIdError::Empty(path));
    }
    Ok((id.to_string(), ClientIdSource::File(path)))
}

/// The trimmed value of `CUEFERRY_CLIENT_ID`, if it is set and not blank.
fn env_client_id(get: Get<'_>) -> Option<String> {
    let v = get(CLIENT_ID_ENV)?;
    let v = v.trim();
    (!v.is_empty()).then(|| v.to_string())
}

/// `client_id_with` on the real environment and file system.
pub fn client_id() -> Result<(String, ClientIdSource), ClientIdError> {
    client_id_with(&process_env, &|p| std::fs::read_to_string(p))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientIdStatus {
    Env,
    File(PathBuf),
    /// Not found. Carries the path where the file is expected (`None` if there is no config directory).
    Missing(Option<PathBuf>),
    Empty(PathBuf),
    Unreadable(PathBuf),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Note {
    /// A config file or directory that others can read or write (mode bits `0o077`).
    LooseMode { path: PathBuf, mode: u32 },
    /// `api_key.txt` is still there; the Soloist API key is kept by Soloist, so it can be deleted.
    LeftoverApiKey(PathBuf),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub client_id: ClientIdStatus,
    pub notes: Vec<Note>,
}

/// Look at the settings without printing any value. Touches only the file system.
pub fn inspect_with(get: Get<'_>) -> Report {
    let dir = config_dir_with(get);
    let file = dir.as_ref().map(|d| d.join(CLIENT_ID_FILE));
    let client_id = if env_client_id(get).is_some() {
        ClientIdStatus::Env
    } else if let Some(path) = file.clone() {
        match std::fs::read_to_string(&path) {
            Ok(raw) if raw.trim().is_empty() => ClientIdStatus::Empty(path),
            Ok(_) => ClientIdStatus::File(path),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                ClientIdStatus::Missing(Some(path))
            }
            Err(_) => ClientIdStatus::Unreadable(path),
        }
    } else {
        ClientIdStatus::Missing(None)
    };

    let mut notes = Vec::new();
    for path in dir.iter().chain(file.iter()) {
        if let Some(mode) = loose_mode(path) {
            notes.push(Note::LooseMode {
                path: path.clone(),
                mode,
            });
        }
    }
    if let Some(d) = &dir {
        let key = d.join(LEFTOVER_API_KEY_FILE);
        if key.exists() {
            notes.push(Note::LeftoverApiKey(key));
        }
    }
    Report { client_id, notes }
}

/// The permission bits of `path` if group or others have any access. `None` if it is tight or does not exist.
fn loose_mode(path: &Path) -> Option<u32> {
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(path).ok()?.permissions().mode() & 0o777;
    (mode & 0o077 != 0).then_some(mode)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::os::unix::fs::PermissionsExt;

    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> + use<> {
        let m: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        move |k| m.get(k).cloned()
    }

    fn read_fixed(content: &'static str) -> impl Fn(&Path) -> std::io::Result<String> + use<> {
        move |_| Ok(content.to_string())
    }

    fn read_none(_: &Path) -> std::io::Result<String> {
        Err(std::io::Error::from(std::io::ErrorKind::NotFound))
    }

    #[test]
    fn config_dir_prefers_xdg_then_home_and_ignores_empty() {
        let d = |pairs: &[(&str, &str)]| config_dir_with(&env(pairs));
        assert_eq!(
            d(&[("XDG_CONFIG_HOME", "/x"), ("HOME", "/h")]),
            Some(PathBuf::from("/x/cueferry"))
        );
        assert_eq!(
            d(&[("XDG_CONFIG_HOME", ""), ("HOME", "/h")]),
            Some(PathBuf::from("/h/.config/cueferry"))
        );
        assert_eq!(
            d(&[("HOME", "/h")]),
            Some(PathBuf::from("/h/.config/cueferry"))
        );
        assert_eq!(d(&[("HOME", "")]), None);
        assert_eq!(d(&[]), None);
    }

    #[test]
    fn env_var_wins_over_the_file_and_is_trimmed() {
        let get = env(&[(CLIENT_ID_ENV, "  from-env \n"), ("HOME", "/h")]);
        // The file must not even be consulted.
        let read = |_: &Path| -> std::io::Result<String> { panic!("file was read") };
        assert_eq!(
            client_id_with(&get, &read),
            Ok(("from-env".to_string(), ClientIdSource::Env))
        );
    }

    #[test]
    fn empty_or_blank_env_var_falls_back_to_the_file() {
        for v in ["", "   ", "\n"] {
            let get = env(&[(CLIENT_ID_ENV, v), ("HOME", "/h")]);
            assert_eq!(
                client_id_with(&get, &read_fixed("from-file\n")),
                Ok((
                    "from-file".to_string(),
                    ClientIdSource::File(PathBuf::from("/h/.config/cueferry/client_id.txt"))
                )),
                "{v:?}"
            );
        }
    }

    #[test]
    fn file_errors_are_distinguished() {
        let get = env(&[("HOME", "/h")]);
        let p = PathBuf::from("/h/.config/cueferry/client_id.txt");
        assert!(matches!(
            client_id_with(&get, &read_none),
            Err(ClientIdError::Unreadable { path, .. }) if path == p
        ));
        assert_eq!(
            client_id_with(&get, &read_fixed(" \n")),
            Err(ClientIdError::Empty(p))
        );
        assert_eq!(
            client_id_with(&env(&[]), &read_none),
            Err(ClientIdError::NoConfigDir)
        );
    }

    fn dir_with(mode: u32) -> tempfile::TempDir {
        let t = tempfile::tempdir().unwrap();
        std::fs::set_permissions(t.path(), std::fs::Permissions::from_mode(mode)).unwrap();
        t
    }

    fn write(t: &tempfile::TempDir, name: &str, body: &str, mode: u32) -> PathBuf {
        let p = t.path().join("cueferry").join(name);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::set_permissions(p.parent().unwrap(), std::fs::Permissions::from_mode(0o700))
            .unwrap();
        std::fs::write(&p, body).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(mode)).unwrap();
        p
    }

    fn xdg(t: &tempfile::TempDir) -> impl Fn(&str) -> Option<String> + use<> {
        let base = t.path().display().to_string();
        move |k| (k == "XDG_CONFIG_HOME").then(|| base.clone())
    }

    #[test]
    fn inspect_reports_a_missing_client_id_with_the_expected_path() {
        let t = dir_with(0o700);
        let r = inspect_with(&xdg(&t));
        assert_eq!(
            r.client_id,
            ClientIdStatus::Missing(Some(t.path().join("cueferry/client_id.txt")))
        );
        assert!(r.notes.is_empty());
        assert_eq!(
            inspect_with(&env(&[])).client_id,
            ClientIdStatus::Missing(None)
        );
    }

    #[test]
    fn inspect_accepts_tight_modes_and_flags_loose_ones() {
        let t = dir_with(0o700);
        let f = write(&t, CLIENT_ID_FILE, "abc\n", 0o600);
        let r = inspect_with(&xdg(&t));
        assert_eq!(r.client_id, ClientIdStatus::File(f.clone()));
        assert!(r.notes.is_empty(), "{:?}", r.notes);

        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o644)).unwrap();
        let r = inspect_with(&xdg(&t));
        assert_eq!(
            r.notes,
            vec![Note::LooseMode {
                path: f.clone(),
                mode: 0o644
            }]
        );

        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o600)).unwrap();
        let dir = f.parent().unwrap().to_path_buf();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        let r = inspect_with(&xdg(&t));
        assert_eq!(
            r.notes,
            vec![Note::LooseMode {
                path: dir,
                mode: 0o755
            }]
        );
    }

    #[test]
    fn inspect_with_the_env_var_still_flags_a_loose_file() {
        let t = dir_with(0o700);
        let f = write(&t, CLIENT_ID_FILE, "abc\n", 0o644);
        let base = t.path().display().to_string();
        let get = move |k: &str| match k {
            "XDG_CONFIG_HOME" => Some(base.clone()),
            CLIENT_ID_ENV => Some("x".to_string()),
            _ => None,
        };
        let r = inspect_with(&get);
        assert_eq!(r.client_id, ClientIdStatus::Env);
        // The file still exists with loose permissions, so the note stays.
        assert_eq!(
            r.notes,
            vec![Note::LooseMode {
                path: f,
                mode: 0o644
            }]
        );
    }

    #[test]
    fn inspect_flags_a_leftover_api_key_and_an_empty_client_id() {
        let t = dir_with(0o700);
        write(&t, CLIENT_ID_FILE, "  \n", 0o600);
        let k = write(&t, LEFTOVER_API_KEY_FILE, "secret\n", 0o600);
        let r = inspect_with(&xdg(&t));
        assert_eq!(
            r.client_id,
            ClientIdStatus::Empty(t.path().join("cueferry/client_id.txt"))
        );
        assert_eq!(r.notes, vec![Note::LeftoverApiKey(k)]);
    }

    #[test]
    fn inspect_never_contains_the_values() {
        let t = dir_with(0o700);
        write(&t, CLIENT_ID_FILE, "SECRETVALUE\n", 0o600);
        write(&t, LEFTOVER_API_KEY_FILE, "SECRETKEY\n", 0o600);
        let dbg = format!("{:?}", inspect_with(&xdg(&t)));
        assert!(!dbg.contains("SECRET"), "{dbg}");
    }
}
