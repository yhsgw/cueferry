//! `cueferry doctor`: the diagnostic report.

use super::*;

/// Display the diagnosis. If there is a problem (not logged in, backend not connected, Soloist expired), exit code 1.
pub(crate) fn doctor_report(
    json: bool,
    out: Out<'_>,
    v: Value,
    settings: &cueferry_proto::config::Report,
) -> i32 {
    // `logged_in` being null means a state that cannot be checked (a network or keyring failure). Distinguish it from not logged in.
    let logged_in = v["logged_in"].as_bool();
    let backend = v["backend"]["connected"].as_bool().unwrap_or(false);
    let level = v["soloist"]["level"].as_str().unwrap_or("");
    let supervisor = v["supervisor"].as_str();
    let missing: Vec<&str> = v["missing_scopes"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let problem = crate::diagnosis::status_blocker(&v).is_some();
    if json {
        let _ = writeln!(out, "{v}");
        return i32::from(problem);
    }
    let mark = |ok: bool| if ok { "OK  " } else { "NG  " };
    let line = |out: Out<'_>, ok: bool, text: String| {
        let _ = writeln!(out, "{}{text}", mark(ok));
    };
    line(
        out,
        true,
        t!(
            "doctor-daemon-connected",
            version = v["cueferryd_version"].as_str().unwrap_or("?"),
            generation = v["generation"]
        ),
    );
    for (ok, text) in config_check::lines(settings, true) {
        line(out, ok, text);
    }
    match logged_in {
        Some(true) => line(out, true, ts!("doctor-login-ok").into()),
        Some(false) => line(out, false, ts!("doctor-login-missing").into()),
        None => line(
            out,
            false,
            t!(
                "doctor-login-unknown",
                reason = v["auth_problem"]
                    .as_str()
                    .unwrap_or(ts!("cmd-unknown-cause"))
            ),
        ),
    }
    if !missing.is_empty() {
        line(
            out,
            false,
            t!("doctor-scopes-missing", missing = missing.join(", ")),
        );
    }
    if backend {
        let device = v["backend"]["device_name"].as_str().unwrap_or("-");
        let inactive = if v["backend"]["is_active"].as_bool().unwrap_or(false) {
            ""
        } else {
            ts!("doctor-backend-inactive")
        };
        line(
            out,
            true,
            t!(
                "doctor-backend-connected",
                device = device,
                inactive = inactive
            ),
        );
    } else {
        line(out, false, ts!("doctor-backend-disconnected").into());
    }
    match supervisor {
        Some("running") => line(out, true, ts!("doctor-soloist-managed").into()),
        Some("external") => line(out, true, ts!("doctor-soloist-external").into()),
        Some("restarting") => {
            let reason = v["supervisor_error"]
                .as_str()
                .map(|e| format!(": {e}"))
                .unwrap_or_default();
            line(out, false, t!("doctor-soloist-crashed", reason = reason));
        }
        Some("expired") => line(out, false, ts!("doctor-soloist-process-expired").into()),
        _ => {}
    }
    if let Some(path) = v["soloist"]["path"].as_str() {
        line(out, true, t!("doctor-soloist-path", path = path));
    }
    match level {
        "ok" | "soon" | "expired" => {
            let days = v["soloist"]["days_remaining"].as_i64().unwrap_or(0);
            let exp = v["soloist"]["expires"].as_str().unwrap_or("?");
            match level {
                "expired" => line(out, false, t!("doctor-soloist-build-expired", exp = exp)),
                "soon" => line(
                    out,
                    true,
                    t!("doctor-soloist-build-expiring", days = days, exp = exp),
                ),
                _ => line(
                    out,
                    true,
                    t!("doctor-soloist-build-days-left", days = days, exp = exp),
                ),
            }
        }
        "unknown" => {
            let _ = writeln!(out, "    {}", ts!("doctor-soloist-version-unreadable"));
        }
        _ => {}
    }
    i32::from(problem)
}
