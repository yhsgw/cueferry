//! The runtime directory, the single-instance lock, and creating the socket.
//!
//! Order: verify the directory -> take the lock -> (only while holding the lock) reclaim a leftover socket and bind.

use cueferry_i18n::tr;
use std::fs::File;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use tokio::net::UnixListener;

pub const SOCKET_NAME: &str = "cueferryd.sock";
pub const LOCK_NAME: &str = "cueferryd.lock";
const DIR_NAME: &str = "cueferry";

#[derive(Debug)]
pub enum StartError {
    /// The directory's owner or permissions are unsafe, or it is a symbolic link.
    UnsafeDirectory(String),
    /// The socket path holds something that is not a socket (or belongs to someone else). It is not deleted.
    UnsafeSocketPath(String),
    AlreadyRunning,
    Io(String),
}

impl std::fmt::Display for StartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnsafeDirectory(m) => write!(
                f,
                "{}",
                tr!(
                    "実行時ディレクトリが安全ではありません: {m}",
                    "The runtime directory is not safe: {m}"
                )
            ),
            Self::UnsafeSocketPath(m) => write!(
                f,
                "{}",
                tr!(
                    "ソケットのパスが安全ではありません: {m}",
                    "The socket path is not safe: {m}"
                )
            ),
            Self::AlreadyRunning => write!(
                f,
                "{}",
                tr(
                    "cueferryd はすでに起動しています",
                    "cueferryd is already running"
                )
            ),
            Self::Io(m) => write!(f, "{}", tr!("入出力エラー: {m}", "I/O error: {m}")),
        }
    }
}

impl std::error::Error for StartError {}

/// This process's effective UID. If it cannot be obtained, return a value that allows no connection.
pub fn own_uid() -> u32 {
    std::fs::metadata("/proc/self")
        .map(|m| m.uid())
        .unwrap_or(u32::MAX)
}

/// Whether the peer's UID is the same as this process's.
pub fn uid_allowed(peer: u32, own: u32) -> bool {
    peer == own
}

/// Create or verify a user-only (0700) directory under `base` (usually `$XDG_RUNTIME_DIR`).
pub fn prepare_runtime_dir(base: &Path) -> Result<PathBuf, StartError> {
    let dir = base.join(DIR_NAME);
    match std::fs::symlink_metadata(&dir) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            std::fs::DirBuilder::new()
                .mode(0o700)
                .create(&dir)
                .map_err(|e| StartError::Io(e.to_string()))?;
        }
        Err(e) => return Err(StartError::Io(e.to_string())),
        Ok(_) => {}
    }
    // Do the same verification right after creation and for an existing one (this also catches a race during creation).
    let m = std::fs::symlink_metadata(&dir).map_err(|e| StartError::Io(e.to_string()))?;
    if !m.file_type().is_dir() {
        return Err(StartError::UnsafeDirectory(
            tr(
                "ディレクトリではない(シンボリックリンクなど)",
                "not a directory (e.g. a symbolic link)",
            )
            .into(),
        ));
    }
    if m.uid() != own_uid() {
        return Err(StartError::UnsafeDirectory(
            tr("所有者が違う", "wrong owner").into(),
        ));
    }
    if m.permissions().mode() & 0o777 != 0o700 {
        return Err(StartError::UnsafeDirectory(
            tr("権限が 0700 ではない", "permissions are not 0700").into(),
        ));
    }
    Ok(dir)
}

/// The single-instance lock. It is held while the value is alive.
pub struct InstanceLock(#[allow(dead_code)] File);

pub fn acquire_lock(dir: &Path) -> Result<InstanceLock, StartError> {
    let f = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .open(dir.join(LOCK_NAME))
        .map_err(|e| StartError::Io(e.to_string()))?;
    match f.try_lock() {
        Ok(()) => Ok(InstanceLock(f)),
        Err(std::fs::TryLockError::WouldBlock) => Err(StartError::AlreadyRunning),
        Err(std::fs::TryLockError::Error(e)) => Err(StartError::Io(e.to_string())),
    }
}

/// Create the socket. The type requires that the lock is held, and only your own leftover socket is reclaimed.
pub fn bind_socket(dir: &Path, _lock: &InstanceLock) -> Result<UnixListener, StartError> {
    use std::os::unix::fs::FileTypeExt;
    let path = dir.join(SOCKET_NAME);
    match std::fs::symlink_metadata(&path) {
        Ok(m) if m.file_type().is_socket() && m.uid() == own_uid() => {
            std::fs::remove_file(&path).map_err(|e| StartError::Io(e.to_string()))?;
        }
        Ok(_) => {
            return Err(StartError::UnsafeSocketPath(
                tr(
                    "ソケットではない、または他人のファイルがある",
                    "not a socket, or a file owned by someone else",
                )
                .into(),
            ));
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(StartError::Io(e.to_string())),
    }
    let listener = UnixListener::bind(&path).map_err(|e| StartError::Io(e.to_string()))?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
        .map_err(|e| StartError::Io(e.to_string()))?;
    Ok(listener)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    fn base() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    #[test]
    fn creates_a_private_directory() {
        let b = base();
        let dir = prepare_runtime_dir(b.path()).unwrap();
        let m = std::fs::metadata(&dir).unwrap();
        assert_eq!(m.permissions().mode() & 0o777, 0o700);
        assert_eq!(m.uid(), own_uid());
    }

    #[test]
    fn rejects_a_directory_that_others_can_access() {
        let b = base();
        let dir = b.path().join("cueferry");
        std::fs::create_dir(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(matches!(
            prepare_runtime_dir(b.path()),
            Err(StartError::UnsafeDirectory(_))
        ));
    }

    #[test]
    fn rejects_a_symlink_in_place_of_the_directory() {
        let b = base();
        let target = b.path().join("elsewhere");
        std::fs::create_dir(&target).unwrap();
        std::os::unix::fs::symlink(&target, b.path().join("cueferry")).unwrap();
        assert!(matches!(
            prepare_runtime_dir(b.path()),
            Err(StartError::UnsafeDirectory(_))
        ));
    }

    #[test]
    fn second_instance_is_refused_until_the_first_exits() {
        let b = base();
        let dir = prepare_runtime_dir(b.path()).unwrap();
        let first = acquire_lock(&dir).unwrap();
        assert!(matches!(
            acquire_lock(&dir),
            Err(StartError::AlreadyRunning)
        ));
        drop(first);
        assert!(acquire_lock(&dir).is_ok());
    }

    #[tokio::test]
    async fn stale_socket_is_reclaimed_and_new_socket_is_private() {
        let b = base();
        let dir = prepare_runtime_dir(b.path()).unwrap();
        let lock = acquire_lock(&dir).unwrap();
        // The state after a previous abnormal exit, where only the socket file remained.
        drop(std::os::unix::net::UnixListener::bind(dir.join(SOCKET_NAME)).unwrap());
        let _l = bind_socket(&dir, &lock).unwrap();
        let mode = std::fs::metadata(dir.join(SOCKET_NAME))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[tokio::test]
    async fn a_regular_file_at_the_socket_path_is_not_deleted() {
        let b = base();
        let dir = prepare_runtime_dir(b.path()).unwrap();
        let lock = acquire_lock(&dir).unwrap();
        let p = dir.join(SOCKET_NAME);
        std::fs::write(&p, b"precious").unwrap();
        assert!(matches!(
            bind_socket(&dir, &lock),
            Err(StartError::UnsafeSocketPath(_))
        ));
        assert_eq!(std::fs::read(&p).unwrap(), b"precious");
    }

    #[test]
    fn only_the_same_uid_is_allowed() {
        assert!(uid_allowed(1000, 1000));
        assert!(!uid_allowed(1001, 1000));
        assert!(!uid_allowed(0, 1000));
    }
}
