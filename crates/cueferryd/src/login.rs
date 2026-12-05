//! Login (authorization code + PKCE). `cueferryd` listens on the loopback and holds the tokens.
//! The CLI opens the browser. The URL is returned to the CLI over IPC.

use cueferry_core::auth::TokenManager;
use cueferry_core::loopback::{LoginError, wait_for_callback};
use cueferry_core::pkce;
use cueferry_core::store::TokenStore;
use cueferry_core::token::{AuthError, exchange_code, unix_now};
use cueferry_i18n::{t, ts};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::TcpListener;

pub struct LoginConfig {
    pub client_id: String,
    /// For example `127.0.0.1:8888`. In tests, `127.0.0.1:0`.
    pub bind_addr: String,
    pub callback_path: String,
    pub token_endpoint: String,
    pub scopes: Vec<String>,
    pub timeout: Duration,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoginState {
    Idle,
    Waiting { url: String },
    Done,
    Failed(String),
}

#[derive(Debug, PartialEq, Eq)]
pub enum LoginStartError {
    /// The port to listen on cannot be used (for example it is in use).
    Bind(String),
}

pub struct LoginController<S: TokenStore> {
    cfg: LoginConfig,
    tokens: Arc<TokenManager<S>>,
    http: reqwest::Client,
    state: Arc<Mutex<LoginState>>,
    /// Serializes `start` (held separately, so the state lock is not held across an `await`).
    start_lock: tokio::sync::Mutex<()>,
}

impl<S: TokenStore + Send + Sync + 'static> LoginController<S> {
    pub fn new(cfg: LoginConfig, tokens: Arc<TokenManager<S>>, http: reqwest::Client) -> Self {
        Self {
            cfg,
            tokens,
            http,
            state: Arc::new(Mutex::new(LoginState::Idle)),
            start_lock: tokio::sync::Mutex::new(()),
        }
    }

    pub fn status(&self) -> LoginState {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Start a login and return the authorization URL. If already waiting, return the same URL (do not listen twice).
    pub async fn start(&self) -> Result<String, LoginStartError> {
        // Serialize so concurrent starts do not bind twice.
        let _serial = self.start_lock.lock().await;
        if let LoginState::Waiting { url } = self.status() {
            return Ok(url);
        }
        let listener = TcpListener::bind(&self.cfg.bind_addr)
            .await
            .map_err(|e| LoginStartError::Bind(e.to_string()))?;
        let port = listener
            .local_addr()
            .map_err(|e| LoginStartError::Bind(e.to_string()))?
            .port();
        let redirect_uri = format!("http://127.0.0.1:{port}{}", self.cfg.callback_path);

        let verifier = pkce::generate_verifier();
        let state_param = pkce::generate_state();
        let challenge = pkce::challenge_s256(&verifier);
        let scopes: Vec<&str> = self.cfg.scopes.iter().map(String::as_str).collect();
        let url = pkce::build_authorize_url(
            &self.cfg.client_id,
            &redirect_uri,
            &scopes,
            &state_param,
            &challenge,
        );
        *self.state.lock().unwrap_or_else(|e| e.into_inner()) =
            LoginState::Waiting { url: url.clone() };

        let state = self.state.clone();
        let tokens = self.tokens.clone();
        let http = self.http.clone();
        let path = self.cfg.callback_path.clone();
        let endpoint = self.cfg.token_endpoint.clone();
        let client_id = self.cfg.client_id.clone();
        let timeout = self.cfg.timeout;
        // The real work runs in another task and the result is observed outside. Even on a panic or an abort, it does not stay `Waiting`.
        tokio::spawn(async move {
            let inner = tokio::spawn(async move {
                let code = wait_for_callback(&listener, &path, &state_param, timeout)
                    .await
                    .map_err(login_message)?;
                let t = exchange_code(
                    &http,
                    &endpoint,
                    &client_id,
                    &code,
                    &redirect_uri,
                    &verifier,
                    unix_now(),
                )
                .await
                .map_err(auth_message)?;
                tokens
                    .replace_tokens(t)
                    .await
                    .map_err(|_| ts!("d-cannot-save-tokens").to_string())
            });
            let outcome = match inner.await {
                Ok(r) => r,
                Err(_) => Err(ts!("d-login-process-ended-abnormally").to_string()),
            };
            *state.lock().unwrap_or_else(|e| e.into_inner()) = match outcome {
                Ok(()) => LoginState::Done,
                Err(m) => LoginState::Failed(m),
            };
        });
        Ok(url)
    }
}

/// Do not show the server's wording as is. Pass only an error code (lowercase letters and `_`).
fn safe_code(c: &str) -> String {
    if !c.is_empty() && c.len() <= 40 && c.chars().all(|ch| ch.is_ascii_lowercase() || ch == '_') {
        c.to_string()
    } else {
        "unknown".to_string()
    }
}

fn login_message(e: LoginError) -> String {
    match e {
        LoginError::Timeout => ts!("core-authorization-did-not-complete-in-time").into(),
        LoginError::Denied(c) => t!("d-authorization-was-denied", c = safe_code(&c)),
        LoginError::Io(_) => ts!("d-failed-to-listen-for-login").into(),
    }
}

fn auth_message(e: AuthError) -> String {
    match e {
        AuthError::InvalidGrant(_) => ts!("d-authorization-code-is-invalid-invalid-grant").into(),
        AuthError::Rejected { error, .. } => {
            t!("d-token-exchange-was-rejected", error = safe_code(&error))
        }
        AuthError::Server(s) => t!("core-spotify-server-error-http-s", status = s),
        AuthError::Network(_) => ts!("d-cannot-reach-auth-server").into(),
        AuthError::BadResponse(_) => ts!("d-unexpected-response-from-auth-server").into(),
    }
}
