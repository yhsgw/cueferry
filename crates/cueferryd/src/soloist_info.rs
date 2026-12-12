//! The expiry of a Soloist build. A build expires 90 days after it was built and stops with exit code 10 (stated officially).

use std::path::Path;
use std::time::Duration;

/// The number of days from the build to expiry.
pub const LIFETIME_DAYS: i64 = 90;
/// How many days before expiry to warn.
pub const WARN_DAYS: i64 = 14;

/// The number of days since 1970-01-01 (Gregorian calendar).
pub fn days_from_civil(y: i32, m: u32, d: u32) -> i64 {
    let y = i64::from(y) - i64::from(m <= 2);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = (i64::from(m) + 9) % 12;
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The inverse of `days_from_civil`.
pub fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    ((y + i64::from(m <= 2)) as i32, m as u32, d as u32)
}

fn valid_date(y: i32, m: u32, d: u32) -> bool {
    (1970..=9999).contains(&y)
        && (1..=12).contains(&m)
        && d >= 1
        && civil_from_days(days_from_civil(y, m, d)) == (y, m, d)
}

/// Extract the build date from `(YYYYMMDD)` in the version line.
pub fn parse_build_date(version: &str) -> Option<(i32, u32, u32)> {
    for part in version.split('(').skip(1) {
        let digits = part.split(')').next()?;
        if digits.len() == 8 && digits.bytes().all(|b| b.is_ascii_digit()) {
            let y: i32 = digits[0..4].parse().ok()?;
            let m: u32 = digits[4..6].parse().ok()?;
            let d: u32 = digits[6..8].parse().ok()?;
            if valid_date(y, m, d) {
                return Some((y, m, d));
            }
        }
    }
    None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Ok,
    /// Within 14 days of expiry (including the expiry day).
    Soon,
    /// Past expiry.
    Expired,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Expiry {
    /// The expiry date for display (build date + 90 days).
    pub date: (i32, u32, u32),
    epoch_day: i64,
    /// If the version line has the build time (UNIX seconds), that plus 90 days is the exact expiry time.
    cutoff_secs: Option<u64>,
}

/// Extract `build <UNIX seconds>` from the version line.
fn parse_build_epoch(version: &str) -> Option<u64> {
    let mut it = version.split_whitespace();
    while let Some(w) = it.next() {
        if w == "build" {
            return it.next()?.parse().ok().filter(|&n| n > 1_000_000_000);
        }
    }
    None
}

/// Work out the expiry date from the version line.
pub fn expiry(version: &str) -> Option<Expiry> {
    let (y, m, d) = parse_build_date(version)?;
    let epoch_day = days_from_civil(y, m, d) + LIFETIME_DAYS;
    Some(Expiry {
        date: civil_from_days(epoch_day),
        epoch_day,
        cutoff_secs: parse_build_epoch(version)
            .map(|b| b.saturating_add(LIFETIME_DAYS as u64 * 86_400)),
    })
}

impl Expiry {
    /// The number of days from `now` (UNIX seconds) to the expiry date. 0 on the day itself, negative if past.
    pub fn days_remaining(&self, now: u64) -> i64 {
        self.epoch_day - (now / 86_400) as i64
    }

    pub fn level(&self, now: u64) -> Level {
        // When the exact time is known, judge by it. When it is not, judge by date.
        if let Some(cutoff) = self.cutoff_secs {
            return if now >= cutoff {
                Level::Expired
            } else if cutoff - now <= WARN_DAYS as u64 * 86_400 {
                Level::Soon
            } else {
                Level::Ok
            };
        }
        match self.days_remaining(now) {
            r if r < 0 => Level::Expired,
            r if r <= WARN_DAYS => Level::Soon,
            _ => Level::Ok,
        }
    }
}

/// Pass `-V` to the executable and read the version line. With a deadline. If it is not on standard output, look at standard error too.
/// `None` if it cannot be read.
pub async fn read_version(bin: &Path) -> Option<String> {
    let mut cmd = tokio::process::Command::new(bin);
    cmd.arg("-V")
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    let out = tokio::time::timeout(Duration::from_secs(3), cmd.output())
        .await
        .ok()?
        .ok()?;
    let first_line = |b: &[u8]| {
        String::from_utf8_lossy(b)
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .map(str::to_string)
    };
    first_line(&out.stdout).or_else(|| first_line(&out.stderr))
}

/// Cache the result of reading the version for a while (so a process is not started on every diagnosis).
pub struct VersionCache {
    ttl: Duration,
    entry: tokio::sync::Mutex<Option<(std::time::Instant, Option<String>)>>,
}

impl VersionCache {
    pub fn new(ttl: Duration) -> Self {
        Self {
            ttl,
            entry: tokio::sync::Mutex::new(None),
        }
    }

    pub async fn get(&self, bin: &Path) -> Option<String> {
        let mut g = self.entry.lock().await;
        if let Some((at, v)) = g.as_ref()
            && at.elapsed() < self.ttl
        {
            return v.clone();
        }
        let v = read_version(bin).await;
        *g = Some((std::time::Instant::now(), v.clone()));
        v
    }
}

/// The Soloist executable to run. The configured path is used when it is a file; otherwise the first
/// executable named `soloist` on `path_var` is used (the official guide installs it to `/usr/local/bin`).
/// If neither exists the configured path is returned, so the failure names the path that was asked for.
pub fn resolve_bin(configured: &Path, path_var: Option<&std::ffi::OsStr>) -> std::path::PathBuf {
    if configured.is_file() {
        return configured.to_path_buf();
    }
    path_var
        .into_iter()
        .flat_map(std::env::split_paths)
        .map(|d| d.join("soloist"))
        .find(|p| is_executable_file(p))
        .unwrap_or_else(|| configured.to_path_buf())
}

fn is_executable_file(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    p.metadata()
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const VERSION_LINE: &str =
        "soloist 1.4.0.23 build 1795802503 (20261127) (gcedbef4d51) (linux/x86_64)";

    #[test]
    fn build_date_is_parsed_from_the_version_line() {
        assert_eq!(parse_build_date(VERSION_LINE), Some((2026, 11, 27)));
        assert_eq!(
            parse_build_date("soloist 1.0 build 1 (20270101) x"),
            Some((2027, 1, 1))
        );
    }

    #[test]
    fn malformed_version_text_yields_none() {
        for t in [
            "",
            "soloist",
            "build (2026)",
            "(20261340)",
            "(20260230)",
            "(abcdefgh)",
            "(00000000)",
        ] {
            assert_eq!(parse_build_date(t), None, "{t}");
        }
    }

    #[test]
    fn days_from_civil_matches_known_epoch_days() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(1970, 1, 2), 1);
        assert_eq!(days_from_civil(2000, 3, 1), 11017);
        assert_eq!(days_from_civil(2026, 11, 27), 20784);
    }

    #[test]
    fn expiry_is_ninety_days_after_the_build_date() {
        let e = expiry(VERSION_LINE).unwrap();
        assert_eq!(e.date, (2027, 2, 25), "90 days after 2026-11-27");
        // Across a leap year: 90 days after 2027-12-01 is 2028-02-29.
        assert_eq!(expiry("x (20271201) y").unwrap().date, (2028, 2, 29));
    }

    #[test]
    fn remaining_days_are_computed_from_the_given_time() {
        let e = expiry(VERSION_LINE).unwrap();
        let day = |y, m, d| (days_from_civil(y, m, d) as u64) * 86_400 + 3600;
        assert_eq!(e.days_remaining(day(2026, 11, 30)), 87);
        assert_eq!(e.days_remaining(day(2027, 2, 25)), 0);
        assert_eq!(e.days_remaining(day(2027, 3, 1)), -4);
    }

    #[test]
    fn warning_levels() {
        // For a version line without a build time (date only), judge by date.
        let e = expiry("soloist 1.4 (20261127) (x)").unwrap();
        let day = |y, m, d| (days_from_civil(y, m, d) as u64) * 86_400;
        assert_eq!(e.level(day(2026, 12, 1)), Level::Ok);
        assert_eq!(e.level(day(2027, 2, 10)), Level::Ok, "15 days left");
        assert_eq!(e.level(day(2027, 2, 11)), Level::Soon, "14 days left");
        assert_eq!(e.level(day(2027, 2, 25)), Level::Soon, "the expiry day");
        assert_eq!(e.level(day(2027, 2, 26)), Level::Expired);
    }

    #[tokio::test]
    async fn the_version_is_read_by_running_the_binary_with_a_timeout() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let ok = dir.path().join("fake-soloist");
        std::fs::write(&ok, format!("#!/bin/sh\necho '{VERSION_LINE}'\n")).unwrap();
        std::fs::set_permissions(&ok, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(read_version(&ok).await.as_deref(), Some(VERSION_LINE));

        let slow = dir.path().join("slow");
        std::fs::write(&slow, "#!/bin/sh\nsleep 10\n").unwrap();
        std::fs::set_permissions(&slow, std::fs::Permissions::from_mode(0o755)).unwrap();
        let started = std::time::Instant::now();
        assert_eq!(read_version(&slow).await, None);
        assert!(started.elapsed() < std::time::Duration::from_secs(5));

        assert_eq!(read_version(&dir.path().join("missing")).await, None);
    }

    // ---- Code-review follow-ups ----

    #[test]
    fn the_exact_build_time_decides_the_cutoff_when_the_version_line_has_it() {
        // build 1795802503 + 90 days = 1803578503
        let e = expiry(VERSION_LINE).unwrap();
        let cutoff = 1_795_802_503u64 + 90 * 86_400;
        assert_eq!(e.level(cutoff - 14 * 86_400 - 1), Level::Ok);
        assert_eq!(e.level(cutoff - 14 * 86_400), Level::Soon);
        assert_eq!(e.level(cutoff - 1), Level::Soon);
        assert_eq!(
            e.level(cutoff),
            Level::Expired,
            "expired once the expiry time has passed"
        );
        // The date for display stays build date + 90 days.
        assert_eq!(e.date, (2027, 2, 25));
    }

    #[tokio::test]
    async fn the_version_is_also_read_from_stderr_and_cached() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("errout");
        let counter = dir.path().join("count.txt");
        std::fs::write(
            &bin,
            format!(
                "#!/bin/sh\necho x >> {}\necho '{VERSION_LINE}' >&2\n",
                counter.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(read_version(&bin).await.as_deref(), Some(VERSION_LINE));

        let cache = VersionCache::new(std::time::Duration::from_secs(60));
        assert_eq!(cache.get(&bin).await.as_deref(), Some(VERSION_LINE));
        assert_eq!(cache.get(&bin).await.as_deref(), Some(VERSION_LINE));
        let runs = std::fs::read_to_string(&counter).unwrap().lines().count();
        assert_eq!(
            runs, 2,
            "one run of read_version plus one through the cache"
        );
    }

    #[cfg(unix)]
    fn executable(dir: &Path, name: &str) -> std::path::PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let p = dir.join(name);
        std::fs::write(&p, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p
    }

    #[cfg(unix)]
    #[test]
    fn resolve_bin_keeps_a_configured_file_that_exists() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let configured = executable(a.path(), "soloist");
        executable(b.path(), "soloist");
        let path = std::env::join_paths([b.path()]).unwrap();
        assert_eq!(resolve_bin(&configured, Some(&path)), configured);
    }

    #[cfg(unix)]
    #[test]
    fn resolve_bin_falls_back_to_soloist_on_path() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let on_path = executable(b.path(), "soloist");
        let missing = a.path().join("soloist");
        let path = std::env::join_paths([a.path(), b.path()]).unwrap();
        assert_eq!(resolve_bin(&missing, Some(&path)), on_path);
    }

    #[cfg(unix)]
    #[test]
    fn resolve_bin_ignores_a_directory_or_a_non_executable_named_soloist() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        std::fs::create_dir(a.path().join("soloist")).unwrap();
        std::fs::write(b.path().join("soloist"), "x").unwrap(); // mode 0644
        let missing = a.path().join("nowhere");
        let path = std::env::join_paths([a.path(), b.path()]).unwrap();
        assert_eq!(resolve_bin(&missing, Some(&path)), missing);
    }

    #[test]
    fn resolve_bin_keeps_the_configured_path_when_nothing_is_found() {
        let a = tempfile::tempdir().unwrap();
        let missing = a.path().join("soloist");
        assert_eq!(resolve_bin(&missing, None), missing);
        let path = std::env::join_paths([a.path()]).unwrap();
        assert_eq!(resolve_bin(&missing, Some(&path)), missing);
    }
}
