//! Where things live, per OS. Every function takes the OS and the environment as arguments, so the
//! behaviour of each platform can be tested on any of them.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    Linux,
    MacOs,
}

impl Os {
    /// The OS this binary was built for. Anything that is not macOS follows the Linux rules.
    pub const CURRENT: Os = if cfg!(target_os = "macos") {
        Os::MacOs
    } else {
        Os::Linux
    };

    /// The longest socket path, in bytes: `sun_path` minus the trailing NUL.
    pub const fn max_socket_path(self) -> usize {
        match self {
            Os::Linux => 107,
            Os::MacOs => 103,
        }
    }

    /// The command that starts the installed service.
    pub const fn start_daemon_command(self) -> &'static str {
        match self {
            Os::Linux => "systemctl --user start cueferryd",
            Os::MacOs => "launchctl kickstart gui/$(id -u)/io.github.yhsgw.cueferryd",
        }
    }

    /// The command that shows the service's log.
    pub const fn daemon_log_command(self) -> &'static str {
        match self {
            Os::Linux => "journalctl --user -u cueferryd",
            Os::MacOs => "tail ~/Library/Logs/cueferry/cueferryd.log",
        }
    }

    /// The command that opens a URL in the browser.
    pub const fn url_opener(self) -> &'static str {
        match self {
            Os::Linux => "xdg-open",
            Os::MacOs => "open",
        }
    }
}

/// The directory under which the runtime directory (socket, lock, login URL file) is made.
///
/// macOS has no `XDG_RUNTIME_DIR`. It is not looked at even if set, because a LaunchAgent does not
/// inherit the shell's environment and the CLI and the daemon must agree on the place.
pub fn runtime_base(os: Os, env: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let get = |k| env(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    match os {
        Os::Linux => get("XDG_RUNTIME_DIR"),
        Os::MacOs => get("HOME").map(|h| h.join("Library/Caches")),
    }
}

/// Whether `path` is too long to be a socket path on `os`.
pub fn socket_path_too_long(os: Os, path: &Path) -> bool {
    path.as_os_str().len() > os.max_socket_path()
}

/// Soloist's data directory (where `ws.addr` and `ws.port` are), following Soloist's own default.
pub fn soloist_data_dir(os: Os, env: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let get = |k| env(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(d) = get("CUEFERRY_SOLOIST_DATA_DIR") {
        return Some(d);
    }
    match os {
        Os::Linux => get("STATE_DIRECTORY")
            .or_else(|| get("XDG_DATA_HOME").map(|d| d.join("soloist")))
            .or_else(|| get("HOME").map(|h| h.join(".local/share/soloist"))),
        Os::MacOs => get("HOME").map(|h| h.join("Library/Application Support/soloist")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &'static [(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        move |k| {
            pairs
                .iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| v.to_string())
        }
    }

    #[test]
    fn linux_uses_xdg_runtime_dir_and_nothing_else() {
        let e = env(&[("XDG_RUNTIME_DIR", "/run/user/1"), ("HOME", "/h")]);
        assert_eq!(runtime_base(Os::Linux, e), Some("/run/user/1".into()));
        assert_eq!(runtime_base(Os::Linux, env(&[("HOME", "/h")])), None);
        let e = env(&[("XDG_RUNTIME_DIR", ""), ("HOME", "/h")]);
        assert_eq!(runtime_base(Os::Linux, e), None);
    }

    #[test]
    fn macos_ignores_xdg_so_that_launchd_and_the_shell_agree() {
        let e = env(&[("XDG_RUNTIME_DIR", "/run/user/1"), ("HOME", "/Users/a")]);
        assert_eq!(
            runtime_base(Os::MacOs, e),
            Some("/Users/a/Library/Caches".into())
        );
        assert_eq!(runtime_base(Os::MacOs, env(&[("HOME", "")])), None);
    }

    #[test]
    fn socket_paths_are_limited_in_bytes() {
        let at = |n: usize| PathBuf::from(format!("/{}", "a".repeat(n - 1)));
        assert!(!socket_path_too_long(Os::MacOs, &at(103)));
        assert!(socket_path_too_long(Os::MacOs, &at(104)));
        assert!(!socket_path_too_long(Os::Linux, &at(107)));
        assert!(socket_path_too_long(Os::Linux, &at(108)));
    }

    #[test]
    fn soloist_data_dir_follows_soloist_on_linux() {
        let d = |e| soloist_data_dir(Os::Linux, env(e));
        assert_eq!(
            d(&[
                ("CUEFERRY_SOLOIST_DATA_DIR", "/a"),
                ("STATE_DIRECTORY", "/b")
            ]),
            Some("/a".into())
        );
        assert_eq!(d(&[("STATE_DIRECTORY", "/b")]), Some("/b".into()));
        assert_eq!(d(&[("XDG_DATA_HOME", "/x")]), Some("/x/soloist".into()));
        assert_eq!(
            d(&[("XDG_DATA_HOME", ""), ("HOME", "/h")]),
            Some("/h/.local/share/soloist".into())
        );
        assert_eq!(d(&[]), None);
    }

    #[test]
    fn soloist_data_dir_follows_soloist_on_macos() {
        let d = |e| soloist_data_dir(Os::MacOs, env(e));
        assert_eq!(
            d(&[("CUEFERRY_SOLOIST_DATA_DIR", "/a"), ("HOME", "/h")]),
            Some("/a".into())
        );
        assert_eq!(
            d(&[
                ("XDG_DATA_HOME", "/x"),
                ("STATE_DIRECTORY", "/b"),
                ("HOME", "/h")
            ]),
            Some("/h/Library/Application Support/soloist".into())
        );
        assert_eq!(d(&[]), None);
    }

    #[test]
    fn each_os_has_its_service_commands() {
        assert_eq!(
            Os::Linux.start_daemon_command(),
            "systemctl --user start cueferryd"
        );
        assert_eq!(
            Os::MacOs.start_daemon_command(),
            "launchctl kickstart gui/$(id -u)/io.github.yhsgw.cueferryd"
        );
        assert_eq!(
            Os::Linux.daemon_log_command(),
            "journalctl --user -u cueferryd"
        );
        assert_eq!(
            Os::MacOs.daemon_log_command(),
            "tail ~/Library/Logs/cueferry/cueferryd.log"
        );
    }

    #[test]
    fn each_os_has_its_url_opener() {
        assert_eq!(Os::Linux.url_opener(), "xdg-open");
        assert_eq!(Os::MacOs.url_opener(), "open");
    }
}
