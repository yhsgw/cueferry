//! Validation for accepting the loopback callback. Pure functions that handle only the HTTP request line.

/// Why a callback is rejected.
#[derive(Debug, PartialEq, Eq)]
pub enum CallbackError {
    /// The request line is not of the form `METHOD TARGET HTTP/x`.
    MalformedRequest,
    /// Not a GET.
    WrongMethod,
    /// Does not match the registered path.
    WrongPath,
    /// `state` is missing.
    MissingState,
    /// `state` does not match this attempt's.
    StateMismatch,
    /// The user denied it, or Spotify returned an error (the value of `error`).
    Denied(String),
    /// `code` is missing.
    MissingCode,
}

/// Validate a request line (for example `GET /callback?code=...&state=... HTTP/1.1`) and return the authorization code.
///
/// Order of checks: format -> method -> path -> `state` -> `error` -> `code`.
/// Until `state` matches, no other parameter (including `error`) is trusted.
pub fn parse_callback(
    request_line: &str,
    expected_path: &str,
    expected_state: &str,
) -> Result<String, CallbackError> {
    let parts: Vec<&str> = request_line.split_whitespace().collect();
    let [method, target, version] = parts[..] else {
        return Err(CallbackError::MalformedRequest);
    };
    if !version.starts_with("HTTP/") {
        return Err(CallbackError::MalformedRequest);
    }
    if method != "GET" {
        return Err(CallbackError::WrongMethod);
    }

    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    if path != expected_path {
        return Err(CallbackError::WrongPath);
    }

    let mut code = None;
    let mut state = None;
    let mut error = None;
    for (k, v) in url::form_urlencoded::parse(query.as_bytes()) {
        let slot = match k.as_ref() {
            "code" => &mut code,
            "state" => &mut state,
            "error" => &mut error,
            _ => continue,
        };
        // A response with the same name more than once is ambiguous, so reject it.
        if slot.replace(v.into_owned()).is_some() {
            return Err(CallbackError::MalformedRequest);
        }
    }

    let state = state.ok_or(CallbackError::MissingState)?;
    if !constant_time_eq(state.as_bytes(), expected_state.as_bytes()) {
        return Err(CallbackError::StateMismatch);
    }
    if let Some(e) = error {
        return Err(CallbackError::Denied(e));
    }
    code.ok_or(CallbackError::MissingCode)
}

/// An equality comparison whose time does not depend on the contents when the lengths are equal.
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    const PATH: &str = "/callback";
    const STATE: &str = "expected-state-0123456789";

    fn line(target: &str) -> String {
        format!("GET {target} HTTP/1.1")
    }

    #[test]
    fn accepts_valid_callback() {
        let l = line(&format!("/callback?code=abc123&state={STATE}"));
        assert_eq!(parse_callback(&l, PATH, STATE), Ok("abc123".to_string()));
    }

    #[test]
    fn decodes_percent_encoded_code() {
        let l = line(&format!("/callback?code=a%2Fb%3D&state={STATE}"));
        assert_eq!(parse_callback(&l, PATH, STATE), Ok("a/b=".to_string()));
    }

    #[test]
    fn rejects_state_mismatch() {
        let l = line("/callback?code=abc&state=other");
        assert_eq!(
            parse_callback(&l, PATH, STATE),
            Err(CallbackError::StateMismatch)
        );
    }

    #[test]
    fn rejects_state_that_is_a_prefix_or_extension() {
        for s in ["expected-state-012345678", "expected-state-0123456789x"] {
            let l = line(&format!("/callback?code=abc&state={s}"));
            assert_eq!(
                parse_callback(&l, PATH, STATE),
                Err(CallbackError::StateMismatch)
            );
        }
    }

    #[test]
    fn rejects_missing_state() {
        let l = line("/callback?code=abc");
        assert_eq!(
            parse_callback(&l, PATH, STATE),
            Err(CallbackError::MissingState)
        );
    }

    #[test]
    fn rejects_wrong_method() {
        let l = format!("POST /callback?code=abc&state={STATE} HTTP/1.1");
        assert_eq!(
            parse_callback(&l, PATH, STATE),
            Err(CallbackError::WrongMethod)
        );
    }

    #[test]
    fn rejects_wrong_path_including_trailing_slash_and_prefix() {
        for p in ["/other", "/callback/", "/callbackx", "/", "//callback"] {
            let l = line(&format!("{p}?code=abc&state={STATE}"));
            assert_eq!(
                parse_callback(&l, PATH, STATE),
                Err(CallbackError::WrongPath),
                "path {p}"
            );
        }
    }

    #[test]
    fn denied_is_reported_only_when_state_matches() {
        let ok = line(&format!("/callback?error=access_denied&state={STATE}"));
        assert_eq!(
            parse_callback(&ok, PATH, STATE),
            Err(CallbackError::Denied("access_denied".into()))
        );
        // Do not trust an error with a wrong state; treat it as StateMismatch.
        let forged = line("/callback?error=access_denied&state=forged");
        assert_eq!(
            parse_callback(&forged, PATH, STATE),
            Err(CallbackError::StateMismatch)
        );
    }

    #[test]
    fn rejects_missing_code_when_state_matches() {
        let l = line(&format!("/callback?state={STATE}"));
        assert_eq!(
            parse_callback(&l, PATH, STATE),
            Err(CallbackError::MissingCode)
        );
    }

    #[test]
    fn rejects_malformed_request_lines() {
        for l in ["", "GET", "GET /callback", "garbage line here and more"] {
            assert_eq!(
                parse_callback(l, PATH, STATE),
                Err(CallbackError::MalformedRequest),
                "line {l:?}"
            );
        }
    }

    #[test]
    fn ignores_duplicate_params_by_rejecting_ambiguity() {
        // A response with several codes is ambiguous, so reject it.
        let l = line(&format!("/callback?code=a&code=b&state={STATE}"));
        assert_eq!(
            parse_callback(&l, PATH, STATE),
            Err(CallbackError::MalformedRequest)
        );
    }
}
