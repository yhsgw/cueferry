use super::*;
use serde_json::json;
use std::path::PathBuf;

fn ok_status() -> Value {
    json!({
        "logged_in": true,
        "missing_scopes": [],
        "backend": {"connected": true, "device_name": "cueferry-soloist", "is_active": true},
        "soloist": {"level": "ok", "days_remaining": 80},
        "supervisor": "running",
    })
}

fn report(client_id: ClientIdStatus) -> Report {
    Report {
        client_id,
        notes: vec![],
    }
}

fn set() -> Report {
    report(ClientIdStatus::Env)
}

fn with(mut v: Value, path: &str, x: Value) -> Value {
    let (head, tail) = path
        .split_once('.')
        .map_or((path, None), |(h, t)| (h, Some(t)));
    match tail {
        None => v[head] = x,
        Some(t) => v[head] = with(v[head].clone(), t, x),
    }
    v
}

#[test]
fn a_healthy_status_has_no_blocker() {
    assert_eq!(diagnose(Some(&ok_status()), &set()), None);
}

#[test]
fn a_silent_daemon_is_down() {
    assert_eq!(diagnose(None, &set()), Some(Blocker::DaemonDown));
}

#[test]
fn a_silent_daemon_without_a_client_id_is_a_client_id_problem_first() {
    let p = PathBuf::from("/x/client_id.txt");
    for status in [
        ClientIdStatus::Missing(Some(p.clone())),
        ClientIdStatus::Missing(None),
        ClientIdStatus::Empty(p.clone()),
        ClientIdStatus::Unreadable(p),
    ] {
        assert_eq!(
            diagnose(None, &report(status.clone())),
            Some(Blocker::ClientIdUnset),
            "{status:?}"
        );
    }
    assert_eq!(
        diagnose(None, &report(ClientIdStatus::File(PathBuf::from("/x")))),
        Some(Blocker::DaemonDown)
    );
}

#[test]
fn a_running_daemon_ignores_this_shells_client_id() {
    // The daemon may have its Client ID from an environment this shell lacks (a systemd drop-in).
    let r = report(ClientIdStatus::Missing(None));
    assert_eq!(diagnose(Some(&ok_status()), &r), None);
}

#[test]
fn login_states_are_told_apart() {
    let out = with(ok_status(), "logged_in", json!(false));
    assert_eq!(diagnose(Some(&out), &set()), Some(Blocker::NotLoggedIn));
    let unknown = with(ok_status(), "logged_in", Value::Null);
    assert_eq!(
        diagnose(Some(&unknown), &set()),
        Some(Blocker::LoginUnverifiable)
    );
}

#[test]
fn missing_scopes_are_a_blocker() {
    let v = with(ok_status(), "missing_scopes", json!(["user-top-read"]));
    assert_eq!(diagnose(Some(&v), &set()), Some(Blocker::ScopesMissing));
}

#[test]
fn an_expired_soloist_build_or_process_is_a_blocker() {
    let build = with(ok_status(), "soloist.level", json!("expired"));
    assert_eq!(
        diagnose(Some(&build), &set()),
        Some(Blocker::SoloistExpired)
    );
    let process = with(ok_status(), "supervisor", json!("expired"));
    assert_eq!(
        diagnose(Some(&process), &set()),
        Some(Blocker::SoloistExpired)
    );
}

#[test]
fn a_disconnected_backend_is_explained_by_the_supervisor_if_it_can() {
    let off = with(ok_status(), "backend.connected", json!(false));
    assert_eq!(
        diagnose(Some(&off), &set()),
        Some(Blocker::BackendDisconnected)
    );
    let crashed = with(off, "supervisor", json!("restarting"));
    assert_eq!(
        diagnose(Some(&crashed), &set()),
        Some(Blocker::SoloistCrashed)
    );
}

#[test]
fn only_one_blocker_is_reported_and_the_order_is_the_dependency_order() {
    let all = json!({
        "logged_in": false,
        "missing_scopes": ["user-top-read"],
        "backend": {"connected": false},
        "soloist": {"level": "expired"},
        "supervisor": "expired",
    });
    assert_eq!(diagnose(Some(&all), &set()), Some(Blocker::NotLoggedIn));
    let no_login_issue = with(all, "logged_in", json!(true));
    assert_eq!(
        diagnose(Some(&no_login_issue), &set()),
        Some(Blocker::ScopesMissing)
    );
    let no_scope_issue = with(no_login_issue, "missing_scopes", json!([]));
    assert_eq!(
        diagnose(Some(&no_scope_issue), &set()),
        Some(Blocker::SoloistExpired)
    );
}

#[test]
fn a_status_without_fields_is_a_problem_like_doctor_always_said() {
    // `cueferry doctor` has always counted a missing `logged_in` or `backend` as a problem.
    assert!(status_blocker(&json!({})).is_some());
}
