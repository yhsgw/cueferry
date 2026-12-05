//! Token management. Collapses access-token refreshes into one, and uses a generation to prevent races with re-authorization.
//!
//! - A refresh runs while holding the state lock. Concurrent callers wait and use the refreshed token.
//! - A re-login or a logout advances the generation and publishes a "pending operation" before waiting for the lock.
//!   When the refresh finishes, if the generation changed, the refresh result is discarded and the pending operation is applied.

use crate::store::{StoreError, TokenStore};
use crate::token::{AuthError, Tokens, refresh_tokens};
use cueferry_i18n::tr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::sync::Mutex;

/// How many seconds before expiry a token is considered to need refreshing.
const SKEW_SECS: u64 = 60;
/// The deadline for the whole refresh exchange. The lock is held meanwhile, so a limit is always set.
const DEFAULT_REFRESH_TIMEOUT: Duration = Duration::from_secs(40);

#[derive(Debug, PartialEq, Eq)]
pub enum TokenError {
    /// Not logged in, or a new login is needed (`invalid_grant`, no refresh token).
    NeedsLogin,
    /// The refresh failed (network, 5xx, and so on). The stored token is kept.
    Auth(AuthError),
    Store(StoreError),
}

impl std::fmt::Display for TokenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NeedsLogin => write!(f, "{}", tr("ログインが必要です", "Login required")),
            Self::Auth(e) => write!(f, "{e}"),
            Self::Store(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for TokenError {}

impl From<StoreError> for TokenError {
    fn from(e: StoreError) -> Self {
        Self::Store(e)
    }
}

enum Pending {
    Replace(Tokens),
    Clear,
}

struct State {
    tokens: Option<Tokens>,
    loaded: bool,
    /// The in-memory token has not been saved yet (after a failed save).
    dirty: bool,
}

pub struct TokenManager<S: TokenStore> {
    store: Arc<S>,
    http: reqwest::Client,
    endpoint: String,
    client_id: String,
    clock: Box<dyn Fn() -> u64 + Send + Sync>,
    refresh_timeout: Duration,
    generation: AtomicU64,
    /// Pending operations. All of them are applied, in arrival order.
    pending: std::sync::Mutex<Vec<Pending>>,
    state: Arc<Mutex<State>>,
}

impl<S: TokenStore + Send + Sync + 'static> TokenManager<S> {
    pub fn new(
        store: Arc<S>,
        http: reqwest::Client,
        endpoint: String,
        client_id: String,
        clock: Box<dyn Fn() -> u64 + Send + Sync>,
    ) -> Self {
        Self {
            store,
            http,
            endpoint,
            client_id,
            clock,
            refresh_timeout: DEFAULT_REFRESH_TIMEOUT,
            generation: AtomicU64::new(0),
            pending: std::sync::Mutex::new(Vec::new()),
            state: Arc::new(Mutex::new(State {
                tokens: None,
                loaded: false,
                dirty: false,
            })),
        }
    }

    pub fn with_refresh_timeout(mut self, d: Duration) -> Self {
        self.refresh_timeout = d;
        self
    }

    /// Return a valid access token. If it is close to expiry, refresh it.
    pub async fn access_token(self: &Arc<Self>) -> Result<String, TokenError> {
        let mut st = self.state.clone().lock_owned().await;
        self.ensure_loaded(&mut st)?;
        self.retry_save(&mut st);
        let now = (self.clock)();
        match &st.tokens {
            None => Err(TokenError::NeedsLogin),
            Some(t) if !t.is_expired(now, SKEW_SECS) => Ok(t.access_token.clone()),
            Some(_) => self.refresh(st).await,
        }
    }

    /// The permissions (scopes) of the stored login, space-separated. `None` when not logged in.
    pub async fn granted_scope(&self) -> Result<Option<String>, TokenError> {
        let mut st = self.state.clone().lock_owned().await;
        self.ensure_loaded(&mut st)?;
        Ok(st.tokens.as_ref().map(|t| t.scope.clone()))
    }

    /// Call this when the API returned 401. `stale` is the token that was in use when the 401 came.
    /// If another call has already refreshed, return the current token without a network call.
    pub async fn refresh_after_unauthorized(
        self: &Arc<Self>,
        stale: &str,
    ) -> Result<String, TokenError> {
        let mut st = self.state.clone().lock_owned().await;
        self.ensure_loaded(&mut st)?;
        let now = (self.clock)();
        match &st.tokens {
            None => Err(TokenError::NeedsLogin),
            Some(t) if t.access_token != stale && !t.is_expired(now, SKEW_SECS) => {
                Ok(t.access_token.clone())
            }
            Some(_) => self.refresh(st).await,
        }
    }

    /// On login completion, replace the token. This takes priority over the result of a refresh in progress.
    pub async fn replace_tokens(&self, tokens: Tokens) -> Result<(), TokenError> {
        self.publish(Pending::Replace(tokens));
        let mut st = self.state.clone().lock_owned().await;
        self.apply_pending(&mut st)
    }

    /// Log out. The stored token is deleted as well.
    pub async fn logout(&self) -> Result<(), TokenError> {
        self.publish(Pending::Clear);
        let mut st = self.state.clone().lock_owned().await;
        self.apply_pending(&mut st)
    }

    fn publish(&self, p: Pending) {
        self.pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(p);
        self.generation.fetch_add(1, Ordering::SeqCst);
    }

    /// Apply all pending operations in arrival order. The last operation becomes the final state.
    fn apply_pending(&self, st: &mut State) -> Result<(), TokenError> {
        let ops: Vec<Pending> =
            std::mem::take(&mut *self.pending.lock().unwrap_or_else(|e| e.into_inner()));
        let mut result = Ok(());
        for op in ops {
            let r = match op {
                Pending::Replace(t) => {
                    st.tokens = Some(t.clone());
                    st.loaded = true;
                    self.persist(st, &t)
                }
                Pending::Clear => {
                    st.tokens = None;
                    st.loaded = true;
                    st.dirty = false;
                    self.store.clear().map_err(TokenError::from)
                }
            };
            if r.is_err() {
                result = r;
            }
        }
        result
    }

    /// Save. On failure, keep the in-memory value and mark it to retry later.
    fn persist(&self, st: &mut State, t: &Tokens) -> Result<(), TokenError> {
        match self.store.save(t) {
            Ok(()) => {
                st.dirty = false;
                Ok(())
            }
            Err(e) => {
                st.dirty = true;
                Err(e.into())
            }
        }
    }

    /// If the last save failed, retry (on failure, carry on with the in-memory token).
    fn retry_save(&self, st: &mut State) {
        if st.dirty
            && let Some(t) = st.tokens.clone()
        {
            let _ = self.persist(st, &t);
        }
    }

    fn ensure_loaded(&self, st: &mut State) -> Result<(), TokenError> {
        if !st.loaded {
            st.tokens = self.store.load()?;
            st.loaded = true;
        }
        Ok(())
    }

    /// Run the refresh in an independent task. Even if the caller gives up at its deadline, the refresh and the save run to the end
    /// (so a rotated refresh token is not lost).
    async fn refresh(
        self: &Arc<Self>,
        mut st: tokio::sync::OwnedMutexGuard<State>,
    ) -> Result<String, TokenError> {
        let this = self.clone();
        tokio::spawn(async move { this.refresh_locked(&mut st).await })
            .await
            .unwrap_or_else(|_| {
                Err(TokenError::Auth(AuthError::Network(
                    tr(
                        "更新タスクが中断されました",
                        "The refresh task was interrupted",
                    )
                    .into(),
                )))
            })
    }

    /// Refresh while holding the lock.
    async fn refresh_locked(&self, st: &mut State) -> Result<String, TokenError> {
        let started = self.generation.load(Ordering::SeqCst);
        let old = st.tokens.clone().ok_or(TokenError::NeedsLogin)?;
        let result = match tokio::time::timeout(
            self.refresh_timeout,
            refresh_tokens(
                &self.http,
                &self.endpoint,
                &self.client_id,
                &old,
                (self.clock)(),
            ),
        )
        .await
        {
            Ok(r) => r,
            Err(_) => Err(AuthError::Network(
                tr(
                    "更新が期限内に終わりませんでした",
                    "The refresh did not finish in time",
                )
                .into(),
            )),
        };

        // A re-login or a logout happened during the refresh. Discard the refresh result.
        if self.generation.load(Ordering::SeqCst) != started {
            let _ = self.apply_pending(st);
            return st
                .tokens
                .as_ref()
                .map(|t| t.access_token.clone())
                .ok_or(TokenError::NeedsLogin);
        }

        match result {
            Ok(new) => {
                st.tokens = Some(new.clone());
                // Even if saving fails, the valid token is usable. `dirty` makes the next call save again.
                let _ = self.persist(st, &new);
                Ok(new.access_token)
            }
            Err(AuthError::InvalidGrant(_)) => {
                st.tokens = None;
                let _ = self.store.clear();
                Err(TokenError::NeedsLogin)
            }
            Err(e) => Err(TokenError::Auth(e)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{MemoryStore, TokenStore};
    use crate::token::Tokens;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Duration;
    use wiremock::matchers::{body_string_contains, method};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const NOW: u64 = 10_000;

    fn tokens(access: &str, refresh: Option<&str>, expires_at: u64) -> Tokens {
        Tokens {
            access_token: access.into(),
            refresh_token: refresh.map(Into::into),
            expires_at,
            scope: "s".into(),
            authorized_at: 500,
        }
    }

    fn manager(server: &MockServer, store: Arc<MemoryStore>) -> Arc<TokenManager<MemoryStore>> {
        let clock = Arc::new(AtomicU64::new(NOW));
        Arc::new(TokenManager::new(
            store,
            reqwest::Client::new(),
            format!("{}/api/token", server.uri()),
            "CID".into(),
            Box::new(move || clock.load(Ordering::SeqCst)),
        ))
    }

    fn ok_body(access: &str) -> ResponseTemplate {
        ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "access_token": access, "expires_in": 3600
        }))
    }

    #[tokio::test]
    async fn valid_token_is_returned_without_any_request() {
        let server = MockServer::start().await;
        let store = Arc::new(MemoryStore::default());
        store.save(&tokens("A1", Some("R1"), NOW + 3600)).unwrap();
        let m = manager(&server, store);
        assert_eq!(m.access_token().await.unwrap(), "A1");
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn no_tokens_means_login_needed() {
        let server = MockServer::start().await;
        let m = manager(&server, Arc::new(MemoryStore::default()));
        assert_eq!(m.access_token().await.unwrap_err(), TokenError::NeedsLogin);
    }

    #[tokio::test]
    async fn expired_token_is_refreshed_and_saved() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(body_string_contains("grant_type=refresh_token"))
            .respond_with(ok_body("A2"))
            .expect(1)
            .mount(&server)
            .await;
        let store = Arc::new(MemoryStore::default());
        store.save(&tokens("A1", Some("R1"), NOW - 1)).unwrap();
        let m = manager(&server, store.clone());
        assert_eq!(m.access_token().await.unwrap(), "A2");
        let saved = store.load().unwrap().unwrap();
        assert_eq!(saved.access_token, "A2");
        assert_eq!(saved.refresh_token.as_deref(), Some("R1"));
        assert_eq!(saved.authorized_at, 500);
    }

    #[tokio::test]
    async fn concurrent_callers_cause_exactly_one_refresh() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ok_body("A2").set_delay(Duration::from_millis(200)))
            .expect(1)
            .mount(&server)
            .await;
        let store = Arc::new(MemoryStore::default());
        store.save(&tokens("A1", Some("R1"), NOW - 1)).unwrap();
        let m = manager(&server, store);
        let mut tasks = Vec::new();
        for _ in 0..10 {
            let m = m.clone();
            tasks.push(tokio::spawn(async move { m.access_token().await }));
        }
        for t in tasks {
            assert_eq!(t.await.unwrap().unwrap(), "A2");
        }
    }

    #[tokio::test]
    async fn unauthorized_with_stale_token_refreshes_once() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ok_body("A2").set_delay(Duration::from_millis(100)))
            .expect(1)
            .mount(&server)
            .await;
        let store = Arc::new(MemoryStore::default());
        store.save(&tokens("A1", Some("R1"), NOW + 3600)).unwrap();
        let m = manager(&server, store);
        // Five calls that got a 401 with the same stale token arrive at once.
        let mut tasks = Vec::new();
        for _ in 0..5 {
            let m = m.clone();
            tasks.push(tokio::spawn(async move {
                m.refresh_after_unauthorized("A1").await
            }));
        }
        for t in tasks {
            assert_eq!(t.await.unwrap().unwrap(), "A2");
        }
    }

    #[tokio::test]
    async fn unauthorized_with_already_replaced_token_does_not_refresh() {
        let server = MockServer::start().await;
        let store = Arc::new(MemoryStore::default());
        store.save(&tokens("A2", Some("R1"), NOW + 3600)).unwrap();
        let m = manager(&server, store);
        assert_eq!(m.refresh_after_unauthorized("A1").await.unwrap(), "A2");
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn invalid_grant_clears_tokens_and_needs_login() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(400).set_body_json(serde_json::json!({
                "error": "invalid_grant", "error_description": "revoked"
            })))
            .expect(1)
            .mount(&server)
            .await;
        let store = Arc::new(MemoryStore::default());
        store.save(&tokens("A1", Some("R1"), NOW - 1)).unwrap();
        let m = manager(&server, store.clone());
        assert_eq!(m.access_token().await.unwrap_err(), TokenError::NeedsLogin);
        assert_eq!(store.load().unwrap(), None);
        // From here on, ask for a new login without a network call (verified by expect(1)).
        assert_eq!(m.access_token().await.unwrap_err(), TokenError::NeedsLogin);
    }

    #[tokio::test]
    async fn server_error_keeps_tokens_for_a_later_retry() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(503))
            .mount(&server)
            .await;
        let store = Arc::new(MemoryStore::default());
        let old = tokens("A1", Some("R1"), NOW - 1);
        store.save(&old).unwrap();
        let m = manager(&server, store.clone());
        assert!(matches!(
            m.access_token().await.unwrap_err(),
            TokenError::Auth(_)
        ));
        assert_eq!(store.load().unwrap(), Some(old));
    }

    #[tokio::test]
    async fn expired_without_refresh_token_needs_login() {
        let server = MockServer::start().await;
        let store = Arc::new(MemoryStore::default());
        store.save(&tokens("A1", None, NOW - 1)).unwrap();
        let m = manager(&server, store);
        assert_eq!(m.access_token().await.unwrap_err(), TokenError::NeedsLogin);
    }

    #[tokio::test]
    async fn relogin_during_refresh_wins_over_the_stale_refresh_result() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ok_body("STALE-REFRESHED").set_delay(Duration::from_millis(300)))
            .mount(&server)
            .await;
        let store = Arc::new(MemoryStore::default());
        store.save(&tokens("A1", Some("R1"), NOW - 1)).unwrap();
        let m = manager(&server, store.clone());

        let m2 = m.clone();
        let refreshing = tokio::spawn(async move { m2.access_token().await });
        tokio::time::sleep(Duration::from_millis(100)).await;
        // A re-login completes during the refresh.
        m.replace_tokens(tokens("LOGIN-NEW", Some("RN"), NOW + 3600))
            .await
            .unwrap();

        assert_eq!(refreshing.await.unwrap().unwrap(), "LOGIN-NEW");
        assert_eq!(m.access_token().await.unwrap(), "LOGIN-NEW");
        assert_eq!(store.load().unwrap().unwrap().access_token, "LOGIN-NEW");
    }

    #[tokio::test]
    async fn logout_clears_cache_and_store() {
        let server = MockServer::start().await;
        let store = Arc::new(MemoryStore::default());
        store.save(&tokens("A1", Some("R1"), NOW + 3600)).unwrap();
        let m = manager(&server, store.clone());
        assert_eq!(m.access_token().await.unwrap(), "A1");
        m.logout().await.unwrap();
        assert_eq!(store.load().unwrap(), None);
        assert_eq!(m.access_token().await.unwrap_err(), TokenError::NeedsLogin);
    }

    // ---- Code-review follow-ups ----

    /// A store that can reproduce a save failure.
    struct FlakyStore {
        inner: MemoryStore,
        fail_saves: std::sync::atomic::AtomicBool,
    }
    impl FlakyStore {
        fn new(t: Tokens) -> Arc<Self> {
            let inner = MemoryStore::default();
            inner.save(&t).unwrap();
            Arc::new(Self {
                inner,
                fail_saves: std::sync::atomic::AtomicBool::new(false),
            })
        }
    }
    impl TokenStore for FlakyStore {
        fn load(&self) -> Result<Option<Tokens>, crate::store::StoreError> {
            self.inner.load()
        }
        fn save(&self, t: &Tokens) -> Result<(), crate::store::StoreError> {
            if self.fail_saves.load(Ordering::SeqCst) {
                return Err(crate::store::StoreError::Unavailable("locked".into()));
            }
            self.inner.save(t)
        }
        fn clear(&self) -> Result<(), crate::store::StoreError> {
            self.inner.clear()
        }
    }

    fn manager_with<S: TokenStore + Send + Sync + 'static>(
        server: &MockServer,
        store: Arc<S>,
    ) -> Arc<TokenManager<S>> {
        Arc::new(TokenManager::new(
            store,
            reqwest::Client::new(),
            format!("{}/api/token", server.uri()),
            "CID".into(),
            Box::new(|| NOW),
        ))
    }

    #[tokio::test]
    async fn refresh_completes_and_persists_even_if_the_caller_gives_up() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!({
                        "access_token": "A2", "expires_in": 3600, "refresh_token": "R2"
                    }))
                    .set_delay(Duration::from_millis(300)),
            )
            .expect(1)
            .mount(&server)
            .await;
        let store = Arc::new(MemoryStore::default());
        store.save(&tokens("A1", Some("R1"), NOW - 1)).unwrap();
        let m = manager(&server, store.clone());
        // The caller gives up at its deadline (the future is dropped).
        let r = tokio::time::timeout(Duration::from_millis(50), m.access_token()).await;
        assert!(r.is_err());
        tokio::time::sleep(Duration::from_millis(600)).await;
        // The rotated new refresh token was saved and not lost.
        let saved = store.load().unwrap().unwrap();
        assert_eq!(saved.refresh_token.as_deref(), Some("R2"));
        assert_eq!(m.access_token().await.unwrap(), "A2");
    }

    #[tokio::test]
    async fn a_hanging_token_endpoint_times_out_and_does_not_block_logout() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ok_body("A2").set_delay(Duration::from_secs(10)))
            .mount(&server)
            .await;
        let store = Arc::new(MemoryStore::default());
        store.save(&tokens("A1", Some("R1"), NOW - 1)).unwrap();
        let m = Arc::new(
            TokenManager::new(
                store.clone(),
                reqwest::Client::new(),
                format!("{}/api/token", server.uri()),
                "CID".into(),
                Box::new(|| NOW),
            )
            .with_refresh_timeout(Duration::from_millis(100)),
        );
        let started = std::time::Instant::now();
        assert!(matches!(
            m.access_token().await.unwrap_err(),
            TokenError::Auth(_)
        ));
        assert!(started.elapsed() < Duration::from_secs(2));
        m.logout().await.unwrap();
        assert_eq!(store.load().unwrap(), None);
    }

    #[tokio::test]
    async fn save_failure_after_refresh_still_returns_the_valid_token_and_retries_later() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ok_body("A2"))
            .expect(1)
            .mount(&server)
            .await;
        let store = FlakyStore::new(tokens("A1", Some("R1"), NOW - 1));
        store.fail_saves.store(true, Ordering::SeqCst);
        let m = manager_with(&server, store.clone());
        assert_eq!(m.access_token().await.unwrap(), "A2");
        // It has not been saved yet.
        assert_eq!(store.load().unwrap().unwrap().access_token, "A1");
        // When the store recovers, the next call saves it (no refresh again).
        store.fail_saves.store(false, Ordering::SeqCst);
        assert_eq!(m.access_token().await.unwrap(), "A2");
        assert_eq!(store.load().unwrap().unwrap().access_token, "A2");
    }

    #[tokio::test]
    async fn concurrent_relogin_then_logout_during_refresh_ends_logged_out() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ok_body("STALE").set_delay(Duration::from_millis(300)))
            .mount(&server)
            .await;
        let store = Arc::new(MemoryStore::default());
        store.save(&tokens("A1", Some("R1"), NOW - 1)).unwrap();
        let m = manager(&server, store.clone());
        let m2 = m.clone();
        let refreshing = tokio::spawn(async move { m2.access_token().await });
        tokio::time::sleep(Duration::from_millis(50)).await;
        let (m3, m4) = (m.clone(), m.clone());
        let login = tokio::spawn(async move {
            m3.replace_tokens(tokens("NEW", Some("RN"), NOW + 3600))
                .await
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        let logout = tokio::spawn(async move { m4.logout().await });
        let _ = refreshing.await;
        login.await.unwrap().unwrap();
        logout.await.unwrap().unwrap();
        // A logout called later becomes the final state.
        assert_eq!(m.access_token().await.unwrap_err(), TokenError::NeedsLogin);
        assert_eq!(store.load().unwrap(), None);
    }

    #[tokio::test]
    async fn concurrent_logout_then_relogin_during_refresh_ends_logged_in() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ok_body("STALE").set_delay(Duration::from_millis(300)))
            .mount(&server)
            .await;
        let store = Arc::new(MemoryStore::default());
        store.save(&tokens("A1", Some("R1"), NOW - 1)).unwrap();
        let m = manager(&server, store.clone());
        let m2 = m.clone();
        let refreshing = tokio::spawn(async move { m2.access_token().await });
        tokio::time::sleep(Duration::from_millis(50)).await;
        let (m3, m4) = (m.clone(), m.clone());
        let logout = tokio::spawn(async move { m3.logout().await });
        tokio::time::sleep(Duration::from_millis(50)).await;
        let login = tokio::spawn(async move {
            m4.replace_tokens(tokens("NEW", Some("RN"), NOW + 3600))
                .await
        });
        let _ = refreshing.await;
        logout.await.unwrap().unwrap();
        login.await.unwrap().unwrap();
        assert_eq!(m.access_token().await.unwrap(), "NEW");
        assert_eq!(store.load().unwrap().unwrap().access_token, "NEW");
    }
}
