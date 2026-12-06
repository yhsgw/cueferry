//! Token types, and exchanging an authorization code for tokens.

use cueferry_i18n::{t, ts};
use serde::{Deserialize, Serialize};

pub const TOKEN_ENDPOINT: &str = "https://accounts.spotify.com/api/token";

/// A rough lifetime of a refresh token (about 6 months). The official docs say "6 months from authorization; refreshing does not extend it".
pub const REFRESH_LIFETIME_SECS: u64 = 183 * 24 * 60 * 60;

/// The current UNIX time (seconds).
pub fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// The shared HTTP client. A timeout is always set.
pub fn http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .user_agent("cueferry/0.0")
        .build()
        .expect("failed to build the HTTP client")
}

/// A token-exchange failure. The token itself and the whole response are not included in the error.
#[derive(Debug, PartialEq, Eq)]
pub enum AuthError {
    /// `invalid_grant` (the code or refresh token is invalid, expired, or revoked). Re-authorization is needed.
    InvalidGrant(String),
    /// Any other 4xx (`invalid_client` and so on).
    Rejected { error: String, description: String },
    /// 5xx。
    Server(u16),
    /// A network failure.
    Network(String),
    /// The response is not in the expected form.
    BadResponse(String),
}

impl std::fmt::Display for AuthError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidGrant(d) => write!(f, "{}", t!("auth-invalid-grant", detail = d)),
            Self::Rejected { error, description } => {
                write!(
                    f,
                    "{}",
                    t!("auth-rejected", error = error, description = description)
                )
            }
            Self::Server(s) => write!(f, "{}", t!("api-server-error", status = s)),
            Self::Network(m) => write!(f, "{}", t!("api-network", message = m)),
            Self::BadResponse(m) => write!(f, "{}", t!("api-bad-response", message = m)),
        }
    }
}

impl std::error::Error for AuthError {}

/// A successful response from the token endpoint.
#[derive(Deserialize)]
pub struct TokenResponse {
    pub access_token: String,
    pub expires_in: u64,
    #[serde(default)]
    pub scope: String,
    #[serde(default)]
    pub refresh_token: Option<String>,
}

/// The token to store. `Debug` does not print the values.
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Tokens {
    pub access_token: String,
    pub refresh_token: Option<String>,
    /// When the access token expires (UNIX seconds).
    pub expires_at: u64,
    pub scope: String,
    /// When it was authorized (UNIX seconds). The starting point of the refresh token's lifetime.
    pub authorized_at: u64,
}

impl std::fmt::Debug for Tokens {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tokens")
            .field("access_token", &"<redacted>")
            .field(
                "refresh_token",
                &self.refresh_token.as_ref().map(|_| "<redacted>"),
            )
            .field("expires_at", &self.expires_at)
            .field("scope", &self.scope)
            .field("authorized_at", &self.authorized_at)
            .finish()
    }
}

impl Tokens {
    /// Build from a token endpoint response. `now` is the time of authorization.
    pub fn from_response(resp: TokenResponse, now: u64) -> Self {
        Self {
            access_token: resp.access_token,
            refresh_token: resp.refresh_token,
            expires_at: now.saturating_add(resp.expires_in),
            scope: resp.scope,
            authorized_at: now,
        }
    }

    /// Whether the access token has expired, allowing `skew` seconds of margin.
    pub fn is_expired(&self, now: u64, skew: u64) -> bool {
        now.saturating_add(skew) >= self.expires_at
    }

    /// A rough end of the refresh token's life (UNIX seconds).
    pub fn refresh_deadline(&self) -> u64 {
        self.authorized_at.saturating_add(REFRESH_LIFETIME_SECS)
    }
}

/// The form sent to exchange an authorization code. With PKCE, `client_secret` is not sent.
pub fn exchange_code_form(
    client_id: &str,
    code: &str,
    redirect_uri: &str,
    verifier: &str,
) -> Vec<(&'static str, String)> {
    vec![
        ("grant_type", "authorization_code".to_string()),
        ("code", code.to_string()),
        ("redirect_uri", redirect_uri.to_string()),
        ("client_id", client_id.to_string()),
        ("code_verifier", verifier.to_string()),
    ]
}

/// Exchange an authorization code for tokens. `redirect_uri` must be the same string as in the authorization request.
pub async fn exchange_code(
    http: &reqwest::Client,
    endpoint: &str,
    client_id: &str,
    code: &str,
    redirect_uri: &str,
    verifier: &str,
    now: u64,
) -> Result<Tokens, AuthError> {
    let form = exchange_code_form(client_id, code, redirect_uri, verifier);
    let parsed = post_token(http, endpoint, &form).await?;
    Ok(Tokens::from_response(parsed, now))
}

/// The form sent to refresh with a refresh token. With PKCE, `client_secret` is not sent.
pub fn refresh_form(client_id: &str, refresh_token: &str) -> Vec<(&'static str, String)> {
    vec![
        ("grant_type", "refresh_token".to_string()),
        ("refresh_token", refresh_token.to_string()),
        ("client_id", client_id.to_string()),
    ]
}

/// Refresh the access token.
///
/// - If the response has a refresh token, replace the old one; otherwise keep the old value. The same goes for `scope`.
/// - `authorized_at` is carried over (refreshing does not extend the refresh token's life).
/// - With no old refresh token, return `InvalidGrant` (a new login is needed) without a network call.
pub async fn refresh_tokens(
    http: &reqwest::Client,
    endpoint: &str,
    client_id: &str,
    old: &Tokens,
    now: u64,
) -> Result<Tokens, AuthError> {
    let Some(rt) = old.refresh_token.as_deref() else {
        return Err(AuthError::InvalidGrant(
            ts!("auth-no-refresh-token").to_string(),
        ));
    };
    let parsed = post_token(http, endpoint, &refresh_form(client_id, rt)).await?;
    let mut t = Tokens::from_response(parsed, now);
    if t.refresh_token.is_none() {
        t.refresh_token = old.refresh_token.clone();
    }
    if t.scope.is_empty() {
        t.scope = old.scope.clone();
    }
    t.authorized_at = old.authorized_at;
    Ok(t)
}

/// POST to the token endpoint and return a success response or a classified error.
async fn post_token(
    http: &reqwest::Client,
    endpoint: &str,
    form: &[(&'static str, String)],
) -> Result<TokenResponse, AuthError> {
    let resp = http
        .post(endpoint)
        .form(form)
        .send()
        .await
        .map_err(|e| AuthError::Network(e.without_url().to_string()))?;
    let status = resp.status();
    if status.is_success() {
        return resp
            .json()
            .await
            .map_err(|e| AuthError::BadResponse(e.without_url().to_string()));
    }
    if status.is_server_error() {
        return Err(AuthError::Server(status.as_u16()));
    }
    #[derive(Deserialize, Default)]
    struct ErrorBody {
        #[serde(default)]
        error: String,
        #[serde(default)]
        error_description: String,
    }
    let body: ErrorBody = resp.json().await.unwrap_or_default();
    if body.error == "invalid_grant" {
        return Err(AuthError::InvalidGrant(body.error_description));
    }
    let error = if body.error.is_empty() {
        format!("http_{}", status.as_u16())
    } else {
        body.error
    };
    Err(AuthError::Rejected {
        error,
        description: body.error_description,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{body_string_contains, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const REDIRECT: &str = "http://127.0.0.1:8888/callback";

    fn sample_response() -> TokenResponse {
        TokenResponse {
            access_token: "ACCESS-SECRET".into(),
            expires_in: 3600,
            scope: "user-read-playback-state".into(),
            refresh_token: Some("REFRESH-SECRET".into()),
        }
    }

    #[test]
    fn from_response_computes_times() {
        let t = Tokens::from_response(sample_response(), 1_000);
        assert_eq!(t.expires_at, 4_600);
        assert_eq!(t.authorized_at, 1_000);
        assert_eq!(t.refresh_token.as_deref(), Some("REFRESH-SECRET"));
        assert_eq!(t.scope, "user-read-playback-state");
    }

    #[test]
    fn is_expired_respects_skew() {
        let t = Tokens::from_response(sample_response(), 1_000); // expires_at = 4600
        assert!(!t.is_expired(4_000, 0));
        assert!(!t.is_expired(4_539, 60));
        assert!(t.is_expired(4_540, 60));
        assert!(t.is_expired(4_600, 0));
    }

    #[test]
    fn refresh_deadline_is_about_six_months_after_authorization() {
        let t = Tokens::from_response(sample_response(), 1_000);
        assert_eq!(t.refresh_deadline(), 1_000 + REFRESH_LIFETIME_SECS);
    }

    #[test]
    fn debug_never_prints_token_values() {
        let t = Tokens::from_response(sample_response(), 1_000);
        let dbg = format!("{t:?}");
        assert!(!dbg.contains("ACCESS-SECRET"));
        assert!(!dbg.contains("REFRESH-SECRET"));
        assert!(dbg.contains("redacted"));
    }

    #[test]
    fn tokens_json_roundtrip() {
        let t = Tokens::from_response(sample_response(), 1_000);
        let json = serde_json::to_string(&t).unwrap();
        let back: Tokens = serde_json::from_str(&json).unwrap();
        assert_eq!(t, back);
    }

    #[test]
    fn exchange_form_has_pkce_fields_and_no_secret() {
        let form = exchange_code_form("CID", "CODE", REDIRECT, "VERIFIER");
        let get = |k: &str| form.iter().find(|(n, _)| *n == k).map(|(_, v)| v.as_str());
        assert_eq!(get("grant_type"), Some("authorization_code"));
        assert_eq!(get("code"), Some("CODE"));
        assert_eq!(get("redirect_uri"), Some(REDIRECT));
        assert_eq!(get("client_id"), Some("CID"));
        assert_eq!(get("code_verifier"), Some("VERIFIER"));
        assert_eq!(get("client_secret"), None);
    }

    async fn run_exchange(server: &MockServer) -> Result<Tokens, AuthError> {
        let endpoint = format!("{}/api/token", server.uri());
        exchange_code(
            &http_client(),
            &endpoint,
            "CID",
            "CODE",
            REDIRECT,
            "VERIFIER",
            1_000,
        )
        .await
    }

    #[tokio::test]
    async fn exchange_success_sends_expected_request() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/token"))
            .and(body_string_contains("grant_type=authorization_code"))
            .and(body_string_contains("code_verifier=VERIFIER"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "access_token": "A", "token_type": "Bearer", "expires_in": 3600,
                "refresh_token": "R", "scope": "user-read-playback-state"
            })))
            .expect(1)
            .mount(&server)
            .await;

        let t = run_exchange(&server).await.unwrap();
        assert_eq!(t.access_token, "A");
        assert_eq!(t.refresh_token.as_deref(), Some("R"));
        assert_eq!(t.expires_at, 4_600);

        let reqs = server.received_requests().await.unwrap();
        assert_eq!(reqs.len(), 1);
        let body = String::from_utf8_lossy(&reqs[0].body).to_string();
        assert!(!body.contains("client_secret"));
        assert!(reqs[0].headers.get("authorization").is_none());
    }

    #[tokio::test]
    async fn exchange_invalid_grant_is_distinguished() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(400).set_body_json(serde_json::json!({
                "error": "invalid_grant", "error_description": "Authorization code expired"
            })))
            .mount(&server)
            .await;
        assert_eq!(
            run_exchange(&server).await,
            Err(AuthError::InvalidGrant("Authorization code expired".into()))
        );
    }

    #[tokio::test]
    async fn exchange_other_4xx_is_rejected() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(400).set_body_json(serde_json::json!({
                "error": "invalid_client", "error_description": "Invalid client"
            })))
            .mount(&server)
            .await;
        assert_eq!(
            run_exchange(&server).await,
            Err(AuthError::Rejected {
                error: "invalid_client".into(),
                description: "Invalid client".into()
            })
        );
    }

    #[tokio::test]
    async fn exchange_5xx_is_server_error() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(503))
            .mount(&server)
            .await;
        assert_eq!(run_exchange(&server).await, Err(AuthError::Server(503)));
    }

    #[tokio::test]
    async fn exchange_non_json_success_is_bad_response() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_string("not json"))
            .mount(&server)
            .await;
        assert!(matches!(
            run_exchange(&server).await,
            Err(AuthError::BadResponse(_))
        ));
    }

    #[tokio::test]
    async fn exchange_connection_failure_is_network_error() {
        // Connect to a port nothing listens on.
        let r = exchange_code(
            &http_client(),
            "http://127.0.0.1:1/api/token",
            "CID",
            "CODE",
            REDIRECT,
            "VERIFIER",
            1_000,
        )
        .await;
        assert!(matches!(r, Err(AuthError::Network(_))));
    }

    #[tokio::test]
    async fn error_messages_never_contain_the_code_or_verifier() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(400).set_body_json(serde_json::json!({
                "error": "invalid_grant", "error_description": "bad"
            })))
            .mount(&server)
            .await;
        let msg = run_exchange(&server).await.unwrap_err().to_string();
        assert!(!msg.contains("CODE") && !msg.contains("VERIFIER"));
    }

    fn old_tokens() -> Tokens {
        Tokens {
            access_token: "OLD-A".into(),
            refresh_token: Some("OLD-R".into()),
            expires_at: 500,
            scope: "old-scope".into(),
            authorized_at: 100,
        }
    }

    async fn run_refresh(server: &MockServer) -> Result<Tokens, AuthError> {
        let endpoint = format!("{}/api/token", server.uri());
        refresh_tokens(&http_client(), &endpoint, "CID", &old_tokens(), 2_000).await
    }

    #[test]
    fn refresh_form_has_no_secret() {
        let form = refresh_form("CID", "OLD-R");
        let get = |k: &str| form.iter().find(|(n, _)| *n == k).map(|(_, v)| v.as_str());
        assert_eq!(get("grant_type"), Some("refresh_token"));
        assert_eq!(get("refresh_token"), Some("OLD-R"));
        assert_eq!(get("client_id"), Some("CID"));
        assert_eq!(get("client_secret"), None);
    }

    #[tokio::test]
    async fn refresh_rotates_refresh_token_and_keeps_authorized_at() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(body_string_contains("grant_type=refresh_token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "access_token": "NEW-A", "expires_in": 3600, "refresh_token": "NEW-R",
                "scope": "new-scope"
            })))
            .expect(1)
            .mount(&server)
            .await;
        let t = run_refresh(&server).await.unwrap();
        assert_eq!(t.access_token, "NEW-A");
        assert_eq!(t.refresh_token.as_deref(), Some("NEW-R"));
        assert_eq!(t.expires_at, 5_600);
        assert_eq!(t.scope, "new-scope");
        // Refreshing does not extend a refresh token's life, so the starting point is carried over.
        assert_eq!(t.authorized_at, 100);
    }

    #[tokio::test]
    async fn refresh_keeps_old_refresh_token_and_scope_when_omitted() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "access_token": "NEW-A", "expires_in": 3600
            })))
            .mount(&server)
            .await;
        let t = run_refresh(&server).await.unwrap();
        assert_eq!(t.refresh_token.as_deref(), Some("OLD-R"));
        assert_eq!(t.scope, "old-scope");
    }

    #[tokio::test]
    async fn refresh_invalid_grant_requires_relogin() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(400).set_body_json(serde_json::json!({
                "error": "invalid_grant", "error_description": "Refresh token revoked"
            })))
            .mount(&server)
            .await;
        assert!(matches!(
            run_refresh(&server).await,
            Err(AuthError::InvalidGrant(_))
        ));
    }

    #[tokio::test]
    async fn refresh_without_refresh_token_is_an_error_without_network() {
        let mut t = old_tokens();
        t.refresh_token = None;
        let r = refresh_tokens(&http_client(), "http://127.0.0.1:1/x", "CID", &t, 2_000).await;
        assert!(matches!(r, Err(AuthError::InvalidGrant(_))));
    }

    #[tokio::test]
    async fn refresh_error_messages_never_contain_tokens() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(503))
            .mount(&server)
            .await;
        let msg = run_refresh(&server).await.unwrap_err().to_string();
        assert!(!msg.contains("OLD-R") && !msg.contains("OLD-A"));
    }
}

/// The date (`YYYY-MM-DD`, UTC) `days` days before the time `now_secs` (seconds since the epoch).
pub fn date_before(now_secs: u64, days: u64) -> String {
    let z = (now_secs / 86_400) as i64 - days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    format!("{:04}-{:02}-{:02}", y + i64::from(m <= 2), m, d)
}

#[cfg(test)]
mod date_tests {
    use super::date_before;

    #[test]
    fn dates_before_a_time_are_exact_across_months_years_and_leap_days() {
        // 2026-12-06 00:00:00 UTC.
        let now = 1_796_515_200;
        assert_eq!(date_before(now, 0), "2026-12-06");
        assert_eq!(date_before(now, 6), "2026-11-30");
        assert_eq!(date_before(now, 365), "2025-12-06");
        // 2024-03-01 minus one day is the leap day.
        assert_eq!(date_before(1_709_251_200, 1), "2024-02-29");
        assert_eq!(date_before(0, 0), "1970-01-01");
    }
}
