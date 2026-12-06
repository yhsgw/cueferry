//! What blocks the first playback, as one item: the diagnosis shared by `cueferry doctor` and the TUI setup guide.
//!
//! It only decides; printing is up to the caller. The order of the checks follows the dependency order (a step cannot work
//! before the one above it), so the first blocker found is the one to fix first.

use cueferry_proto::config::{ClientIdStatus, Report};
use serde_json::Value;

/// The one thing to fix next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Blocker {
    /// `cueferryd` does not answer.
    DaemonDown,
    /// `cueferryd` does not answer and there is no usable Client ID for it to start with.
    ClientIdUnset,
    NotLoggedIn,
    /// The login state cannot be read (keyring locked, network failure): not the same as being logged out.
    LoginUnverifiable,
    ScopesMissing,
    SoloistExpired,
    /// Soloist crashed and `cueferryd` is waiting to start it again.
    SoloistCrashed,
    /// Soloist is not connected and nothing explains why.
    BackendDisconnected,
}

/// The first blocker of a `system.status` answer, or `None` if playback can work.
pub fn status_blocker(v: &Value) -> Option<Blocker> {
    // `logged_in` being null is a state that cannot be checked (a network or keyring failure), not a logout.
    match v["logged_in"].as_bool() {
        Some(true) => {}
        Some(false) => return Some(Blocker::NotLoggedIn),
        // Null, or absent (an answer we do not understand): not the same as logged out.
        None => return Some(Blocker::LoginUnverifiable),
    }
    if v["missing_scopes"]
        .as_array()
        .is_some_and(|a| !a.is_empty())
    {
        return Some(Blocker::ScopesMissing);
    }
    let supervisor = v["supervisor"].as_str();
    if v["soloist"]["level"].as_str() == Some("expired") || supervisor == Some("expired") {
        return Some(Blocker::SoloistExpired);
    }
    if !v["backend"]["connected"].as_bool().unwrap_or(false) {
        return Some(if supervisor == Some("restarting") {
            Blocker::SoloistCrashed
        } else {
            Blocker::BackendDisconnected
        });
    }
    None
}

/// `status` is `None` if `cueferryd` did not answer.
pub fn diagnose(status: Option<&Value>, settings: &Report) -> Option<Blocker> {
    match status {
        Some(v) => status_blocker(v),
        None => Some(match settings.client_id {
            ClientIdStatus::Env | ClientIdStatus::File(_) => Blocker::DaemonDown,
            _ => Blocker::ClientIdUnset,
        }),
    }
}

#[cfg(test)]
mod tests;
