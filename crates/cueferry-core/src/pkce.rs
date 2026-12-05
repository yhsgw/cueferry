//! PKCE (RFC 7636) and building the authorization URL. Pure functions only; no network.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sha2::{Digest, Sha256};

const AUTHORIZE_ENDPOINT: &str = "https://accounts.spotify.com/authorize";

/// Return `n` bytes from the OS random source, as base64url (no padding).
fn random_b64(n: usize) -> String {
    let mut buf = vec![0u8; n];
    // An unavailable OS random source is fatal for the environment. Stop rather than continue with a guessable value.
    getrandom::fill(&mut buf).expect("the OS random source is unavailable");
    URL_SAFE_NO_PAD.encode(buf)
}

/// A fresh `code_verifier` for each authorization attempt (32 bytes -> 43 characters).
pub fn generate_verifier() -> String {
    random_b64(32)
}

/// A fresh `state` for each authorization attempt (an unguessable random value; 16 bytes -> 22 characters).
pub fn generate_state() -> String {
    random_b64(16)
}

/// `code_challenge`(`S256`)。
pub fn challenge_s256(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// Build the authorization URL. Pass a `redirect_uri` that is exactly the registered string.
pub fn build_authorize_url(
    client_id: &str,
    redirect_uri: &str,
    scopes: &[&str],
    state: &str,
    challenge: &str,
) -> String {
    let mut url = url::Url::parse(AUTHORIZE_ENDPOINT).expect("the constant URL is always valid");
    url.query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", client_id)
        .append_pair("scope", &scopes.join(" "))
        .append_pair("redirect_uri", redirect_uri)
        .append_pair("state", state)
        .append_pair("code_challenge_method", "S256")
        .append_pair("code_challenge", challenge);
    url.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    // The test vector from RFC 7636 Appendix B.
    #[test]
    fn challenge_matches_rfc7636_vector() {
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        assert_eq!(
            challenge_s256(verifier),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn verifier_has_valid_length_and_charset() {
        let v = generate_verifier();
        // RFC 7636: 43 to 128 characters, from [A-Za-z0-9-._~].
        assert!((43..=128).contains(&v.len()), "len={}", v.len());
        assert!(
            v.chars()
                .all(|c| c.is_ascii_alphanumeric() || "-._~".contains(c)),
            "invalid char in {v}"
        );
    }

    #[test]
    fn verifier_and_state_are_unique_per_attempt() {
        let verifiers: HashSet<_> = (0..64).map(|_| generate_verifier()).collect();
        let states: HashSet<_> = (0..64).map(|_| generate_state()).collect();
        assert_eq!(verifiers.len(), 64);
        assert_eq!(states.len(), 64);
    }

    #[test]
    fn state_has_enough_entropy() {
        // At least 16 bytes in base64url (22 characters or more).
        assert!(generate_state().len() >= 22);
    }

    #[test]
    fn authorize_url_contains_required_params() {
        let url = build_authorize_url(
            "CLIENT",
            "http://127.0.0.1:8888/callback",
            &["user-read-playback-state", "user-modify-playback-state"],
            "STATE",
            "CHALLENGE",
        );
        let parsed = url::Url::parse(&url).unwrap();
        assert_eq!(parsed.scheme(), "https");
        assert_eq!(parsed.host_str(), Some("accounts.spotify.com"));
        assert_eq!(parsed.path(), "/authorize");
        let q: std::collections::HashMap<_, _> = parsed.query_pairs().into_owned().collect();
        assert_eq!(q["response_type"], "code");
        assert_eq!(q["client_id"], "CLIENT");
        assert_eq!(q["redirect_uri"], "http://127.0.0.1:8888/callback");
        assert_eq!(q["state"], "STATE");
        assert_eq!(q["code_challenge_method"], "S256");
        assert_eq!(q["code_challenge"], "CHALLENGE");
        assert_eq!(
            q["scope"],
            "user-read-playback-state user-modify-playback-state"
        );
    }

    #[test]
    fn authorize_url_never_contains_verifier_or_secret_params() {
        let url = build_authorize_url("C", "http://127.0.0.1:8888/callback", &[], "S", "CH");
        assert!(!url.contains("code_verifier"));
        assert!(!url.contains("client_secret"));
    }
}
