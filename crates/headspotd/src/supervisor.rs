//! Start Soloist as a child process and restart it if it dies.
//!
//! - On exit code 10 (the build expired), do not restart (restarting will not fix it).
//! - On any other exit, restart at increasing intervals (to prevent hammering a peer that dies right after starting).
//! - When stopping (the handle is dropped, or `stop`), stop the child process too.
//! - The child's standard output and standard error are discarded (so account names and the like do not stay in logs).

use headspot_i18n::tr;
use std::os::unix::fs::DirBuilderExt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Notify;

/// Soloist's exit code when its build has expired (stated officially).
pub const EXIT_EXPIRED: i32 = 10;

#[derive(Debug, Clone)]
pub struct SupervisorConfig {
    pub bin: PathBuf,
    pub device_name: String,
    /// Soloist's data directory (where `ws.addr`, `ws.port`, and the credentials are).
    pub data_dir: PathBuf,
    pub backoff_initial: Duration,
    pub backoff_max: Duration,
    /// If it ran at least this long before dying, reset the wait to the start.
    pub healthy_after: Duration,
}

impl SupervisorConfig {
    pub fn new(bin: PathBuf, device_name: String, data_dir: PathBuf) -> Self {
        Self {
            bin,
            device_name,
            data_dir,
            backoff_initial: Duration::from_secs(1),
            backoff_max: Duration::from_secs(30),
            healthy_after: Duration::from_secs(30),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Running,
    /// It died (or could not start). Waiting for the next start.
    Restarting {
        attempts: u32,
    },
    /// Another Soloist (started by hand, or left behind by a headspotd that crashed) is using the data directory.
    /// Do not start a second one; use that one. When it is released, start.
    External,
    /// It exited because the build expired. Not restarted.
    Expired,
    Stopped,
}

impl State {
    pub fn name(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Restarting { .. } => "restarting",
            Self::External => "external",
            Self::Expired => "expired",
            Self::Stopped => "stopped",
        }
    }
}

pub struct Supervisor {
    state: Arc<Mutex<State>>,
    /// The latest start failure (for diagnosing the cause; contains no secrets).
    last_error: Arc<Mutex<Option<String>>>,
    stop: Arc<Notify>,
    task: Mutex<Option<tokio::task::JoinHandle<()>>>,
}

impl Supervisor {
    pub fn spawn(cfg: SupervisorConfig) -> Self {
        let state = Arc::new(Mutex::new(State::Restarting { attempts: 0 }));
        let last_error = Arc::new(Mutex::new(None));
        let stop = Arc::new(Notify::new());
        let task = tokio::spawn(run(cfg, state.clone(), last_error.clone(), stop.clone()));
        Self {
            state,
            last_error,
            stop,
            task: Mutex::new(Some(task)),
        }
    }

    pub fn last_error(&self) -> Option<String> {
        self.last_error
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn state(&self) -> State {
        *self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Stop the child process and wait for it to finish. It can be called through a shared reference too (for shutdown).
    pub async fn stop(&self) {
        self.stop.notify_one();
        let task = self.task.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(t) = task {
            let _ = t.await;
        }
    }
}

impl Drop for Supervisor {
    fn drop(&mut self) {
        // Aborting the task drops the child's handle, and `kill_on_drop` stops it.
        if let Some(t) = self.task.lock().unwrap_or_else(|e| e.into_inner()).take() {
            t.abort();
        }
    }
}

/// While running, Soloist holds an exclusive lock on `.lock` in the data directory the whole time.
/// If the lock cannot be taken, another Soloist is using it. If the file does not exist, none is.
fn data_dir_in_use(dir: &std::path::Path) -> bool {
    let Ok(f) = std::fs::OpenOptions::new()
        .read(true)
        .open(dir.join(".lock"))
    else {
        return false;
    };
    matches!(f.try_lock_shared(), Err(std::fs::TryLockError::WouldBlock))
}

fn set(state: &Mutex<State>, v: State) {
    *state.lock().unwrap_or_else(|e| e.into_inner()) = v;
}

async fn run(
    cfg: SupervisorConfig,
    state: Arc<Mutex<State>>,
    last_error: Arc<Mutex<Option<String>>>,
    stop: Arc<Notify>,
) {
    let mut backoff = cfg.backoff_initial;
    let mut attempts: u32 = 0;
    loop {
        // Create the data directory for the user only (Soloist's default is 775, readable by others).
        let _ = std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&cfg.data_dir);
        // If another Soloist holds the data directory's lock, do not start a second one.
        if data_dir_in_use(&cfg.data_dir) {
            set(&state, State::External);
            tokio::select! {
                _ = tokio::time::sleep(cfg.backoff_initial.max(Duration::from_millis(100))) => continue,
                _ = stop.notified() => {
                    set(&state, State::Stopped);
                    return;
                }
            }
        }
        let spawned = tokio::process::Command::new(&cfg.bin)
            .arg("-n")
            .arg(&cfg.device_name)
            .arg("--ws")
            .arg("127.0.0.1:0")
            .arg("-D")
            .arg(&cfg.data_dir)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true)
            .spawn();
        match spawned {
            Err(e) => {
                let msg = match e.kind() {
                    std::io::ErrorKind::NotFound => tr(
                        "実行ファイルが見つかりません",
                        "The executable was not found",
                    )
                    .to_string(),
                    std::io::ErrorKind::PermissionDenied => tr(
                        "実行ファイルを実行できません(権限)",
                        "Cannot run the executable (permission)",
                    )
                    .to_string(),
                    k => tr!("起動に失敗しました({k})", "Failed to start ({k})"),
                };
                *last_error.lock().unwrap_or_else(|e| e.into_inner()) = Some(msg);
                attempts += 1;
                set(&state, State::Restarting { attempts });
            }
            Ok(mut child) => {
                set(&state, State::Running);
                let started = tokio::time::Instant::now();
                tokio::select! {
                    status = child.wait() => {
                        if status.ok().and_then(|s| s.code()) == Some(EXIT_EXPIRED) {
                            set(&state, State::Expired);
                            return;
                        }
                        if started.elapsed() >= cfg.healthy_after {
                            backoff = cfg.backoff_initial;
                            attempts = 0;
                        }
                        attempts += 1;
                        set(&state, State::Restarting { attempts });
                    }
                    _ = stop.notified() => {
                        let _ = child.start_kill();
                        let _ = child.wait().await;
                        set(&state, State::Stopped);
                        return;
                    }
                }
            }
        }
        tokio::select! {
            _ = tokio::time::sleep(backoff) => {}
            _ = stop.notified() => {
                set(&state, State::Stopped);
                return;
            }
        }
        backoff = (backoff * 2).min(cfg.backoff_max);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::time::Duration;

    fn script(dir: &std::path::Path, body: &str) -> std::path::PathBuf {
        let p = dir.join("fake-soloist");
        std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p
    }

    fn config(bin: std::path::PathBuf, data: std::path::PathBuf) -> SupervisorConfig {
        SupervisorConfig {
            bin,
            device_name: "headspot-test".into(),
            data_dir: data,
            backoff_initial: Duration::from_millis(50),
            backoff_max: Duration::from_millis(200),
            healthy_after: Duration::from_millis(300),
        }
    }

    async fn wait_for(f: impl Fn() -> bool) -> bool {
        for _ in 0..100 {
            if f() {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
        false
    }

    #[tokio::test]
    async fn starts_the_child_with_the_name_ws_and_data_dir_options() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("args.txt");
        let bin = script(
            dir.path(),
            &format!("printf '%s ' \"$@\" > {}\nsleep 30", out.display()),
        );
        let sup = Supervisor::spawn(config(bin, dir.path().join("data")));
        assert!(wait_for(|| out.exists() && std::fs::metadata(&out).unwrap().len() > 0).await);
        let args = std::fs::read_to_string(&out).unwrap();
        assert!(args.contains("-n headspot-test"), "{args}");
        assert!(args.contains("--ws 127.0.0.1:0"), "{args}");
        assert!(args.contains("-D"), "{args}");
        assert!(args.contains("data"), "{args}");
        assert_eq!(sup.state(), State::Running);
        sup.stop().await;
    }

    #[tokio::test]
    async fn restarts_after_a_crash_with_backoff() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("starts.txt");
        let bin = script(dir.path(), &format!("echo x >> {}\nexit 1", log.display()));
        let sup = Supervisor::spawn(config(bin, dir.path().join("data")));
        let counted = || {
            std::fs::read_to_string(&log)
                .map(|s| s.lines().count())
                .unwrap_or(0)
        };
        assert!(
            wait_for(|| counted() >= 3).await,
            "再起動されない: {}",
            counted()
        );
        assert!(matches!(
            sup.state(),
            State::Restarting { .. } | State::Running
        ));
        sup.stop().await;
    }

    #[tokio::test]
    async fn exit_code_10_means_expired_and_is_not_restarted() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("starts.txt");
        let bin = script(dir.path(), &format!("echo x >> {}\nexit 10", log.display()));
        let sup = Supervisor::spawn(config(bin, dir.path().join("data")));
        assert!(wait_for(|| sup.state() == State::Expired).await);
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert_eq!(
            std::fs::read_to_string(&log).unwrap().lines().count(),
            1,
            "再起動された"
        );
        assert_eq!(sup.state(), State::Expired);
    }

    #[tokio::test]
    async fn a_missing_binary_is_reported_and_retried_slowly_without_panicking() {
        let dir = tempfile::tempdir().unwrap();
        let sup = Supervisor::spawn(config(dir.path().join("nope"), dir.path().join("data")));
        assert!(wait_for(|| matches!(sup.state(), State::Restarting { .. })).await);
        sup.stop().await;
    }

    #[tokio::test]
    async fn stopping_kills_the_child() {
        let dir = tempfile::tempdir().unwrap();
        let pidfile = dir.path().join("pid.txt");
        let bin = script(
            dir.path(),
            &format!("echo $$ > {}\nexec sleep 60", pidfile.display()),
        );
        let sup = Supervisor::spawn(config(bin, dir.path().join("data")));
        assert!(
            wait_for(|| std::fs::read_to_string(&pidfile)
                .map(|s| !s.trim().is_empty())
                .unwrap_or(false))
            .await
        );
        let pid = std::fs::read_to_string(&pidfile)
            .unwrap()
            .trim()
            .to_string();
        let proc = format!("/proc/{pid}");
        assert!(std::path::Path::new(&proc).exists());
        sup.stop().await;
        assert!(
            wait_for(|| !std::path::Path::new(&proc).exists()).await,
            "子プロセスが残った"
        );
    }

    #[tokio::test]
    async fn dropping_the_handle_also_stops_the_child() {
        let dir = tempfile::tempdir().unwrap();
        let pidfile = dir.path().join("pid.txt");
        let bin = script(
            dir.path(),
            &format!("echo $$ > {}\nexec sleep 60", pidfile.display()),
        );
        let sup = Supervisor::spawn(config(bin, dir.path().join("data")));
        assert!(
            wait_for(|| std::fs::read_to_string(&pidfile)
                .map(|s| !s.trim().is_empty())
                .unwrap_or(false))
            .await
        );
        let proc = format!(
            "/proc/{}",
            std::fs::read_to_string(&pidfile).unwrap().trim()
        );
        drop(sup);
        assert!(
            wait_for(|| !std::path::Path::new(&proc).exists()).await,
            "子プロセスが残った"
        );
    }

    #[test]
    fn state_names_are_stable_strings_for_diagnostics() {
        assert_eq!(State::Running.name(), "running");
        assert_eq!(State::Restarting { attempts: 2 }.name(), "restarting");
        assert_eq!(State::Expired.name(), "expired");
        assert_eq!(State::External.name(), "external");
        assert_eq!(State::Stopped.name(), "stopped");
    }

    // ---- Code-review follow-ups ----

    #[tokio::test]
    async fn does_not_start_a_second_soloist_while_another_holds_the_data_dir_lock() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        std::fs::create_dir_all(&data).unwrap();
        // A state where another Soloist (left by a headspotd that crashed, or started by hand) holds the lock.
        let held = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(data.join(".lock"))
            .unwrap();
        held.try_lock().unwrap();
        let log = dir.path().join("starts.txt");
        let bin = script(
            dir.path(),
            &format!("echo x >> {}\nsleep 30", log.display()),
        );
        let sup = Supervisor::spawn(config(bin, data));
        assert!(wait_for(|| sup.state() == State::External).await);
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(!log.exists(), "a second one was started");
        // When the lock is released, start.
        drop(held);
        assert!(
            wait_for(|| log.exists()).await,
            "it did not start after the release"
        );
        sup.stop().await;
    }

    #[tokio::test]
    async fn the_spawn_error_is_kept_for_diagnostics() {
        let dir = tempfile::tempdir().unwrap();
        let sup = Supervisor::spawn(config(dir.path().join("nope"), dir.path().join("data")));
        assert!(wait_for(|| sup.last_error().is_some()).await);
        let e = sup.last_error().unwrap();
        assert!(
            e.contains("見つかりません") || e.contains("No such file"),
            "{e}"
        );
        sup.stop().await;
    }

    #[tokio::test]
    async fn stop_can_be_called_through_a_shared_reference() {
        let dir = tempfile::tempdir().unwrap();
        let bin = script(dir.path(), "exec sleep 60");
        let sup = Arc::new(Supervisor::spawn(config(bin, dir.path().join("data"))));
        assert!(wait_for(|| sup.state() == State::Running).await);
        let clone = sup.clone();
        clone.stop().await;
        assert_eq!(sup.state(), State::Stopped);
    }
}
