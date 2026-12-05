//! Where tokens are stored. The OS keyring (Secret Service) comes first.
//! On failure, it does not move to a plaintext file automatically.

use crate::token::Tokens;
use cueferry_i18n::tr;
use std::sync::Mutex;

#[derive(Debug, PartialEq, Eq)]
pub enum StoreError {
    /// The keyring is unavailable (locked, no daemon, and so on). It does not fall back to plaintext.
    Unavailable(String),
    /// The stored content is corrupt.
    Corrupt(String),
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unavailable(m) => write!(
                f,
                "{}",
                tr!("キーリングを使えません: {m}", "Cannot use the keyring: {m}")
            ),
            Self::Corrupt(m) => write!(
                f,
                "{}",
                tr!(
                    "保存されたトークンを読めません: {m}",
                    "Cannot read the saved tokens: {m}"
                )
            ),
        }
    }
}

impl std::error::Error for StoreError {}

pub trait TokenStore {
    fn load(&self) -> Result<Option<Tokens>, StoreError>;
    fn save(&self, tokens: &Tokens) -> Result<(), StoreError>;
    fn clear(&self) -> Result<(), StoreError>;
}

/// An in-memory store for tests.
#[derive(Default)]
pub struct MemoryStore(Mutex<Option<Tokens>>);

impl TokenStore for MemoryStore {
    fn load(&self) -> Result<Option<Tokens>, StoreError> {
        Ok(self.0.lock().unwrap_or_else(|e| e.into_inner()).clone())
    }
    fn save(&self, tokens: &Tokens) -> Result<(), StoreError> {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(tokens.clone());
        Ok(())
    }
    fn clear(&self) -> Result<(), StoreError> {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = None;
        Ok(())
    }
}

/// Interpret the result of reading the keyring. `NoEntry` is treated as "not stored".
pub fn interpret_keyring_read(
    r: Result<String, keyring::Error>,
) -> Result<Option<Tokens>, StoreError> {
    match r {
        Ok(json) => serde_json::from_str::<Tokens>(&json)
            .map(Some)
            // A serde error message can contain part of the value. Use fixed wording so the token does not leak.
            .map_err(|_| {
                StoreError::Corrupt(tr("JSON の形式が不正です", "Invalid JSON format").into())
            }),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(StoreError::Unavailable(e.to_string())),
    }
}

/// Store in the OS keyring. The content is JSON.
pub struct KeyringStore {
    service: String,
    user: String,
}

impl KeyringStore {
    pub fn new(service: &str, user: &str) -> Self {
        Self {
            service: service.into(),
            user: user.into(),
        }
    }

    fn entry(&self) -> Result<keyring::Entry, StoreError> {
        keyring::Entry::new(&self.service, &self.user)
            .map_err(|e| StoreError::Unavailable(e.to_string()))
    }
}

impl TokenStore for KeyringStore {
    fn load(&self) -> Result<Option<Tokens>, StoreError> {
        interpret_keyring_read(self.entry()?.get_password())
    }
    fn save(&self, tokens: &Tokens) -> Result<(), StoreError> {
        let json = serde_json::to_string(tokens).map_err(|e| StoreError::Corrupt(e.to_string()))?;
        self.entry()?
            .set_password(&json)
            .map_err(|e| StoreError::Unavailable(e.to_string()))
    }
    fn clear(&self) -> Result<(), StoreError> {
        match self.entry()?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(StoreError::Unavailable(e.to_string())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Tokens {
        Tokens {
            access_token: "A".into(),
            refresh_token: Some("R".into()),
            expires_at: 100,
            scope: "s".into(),
            authorized_at: 1,
        }
    }

    #[test]
    fn memory_store_roundtrip_and_clear() {
        let s = MemoryStore::default();
        assert_eq!(s.load(), Ok(None));
        s.save(&sample()).unwrap();
        assert_eq!(s.load(), Ok(Some(sample())));
        s.clear().unwrap();
        assert_eq!(s.load(), Ok(None));
    }

    #[test]
    fn save_overwrites_previous_value() {
        let s = MemoryStore::default();
        s.save(&sample()).unwrap();
        let mut t2 = sample();
        t2.access_token = "B".into();
        s.save(&t2).unwrap();
        assert_eq!(s.load().unwrap().unwrap().access_token, "B");
    }

    #[test]
    fn no_entry_means_not_stored() {
        assert_eq!(
            interpret_keyring_read(Err(keyring::Error::NoEntry)),
            Ok(None)
        );
    }

    #[test]
    fn valid_json_is_loaded() {
        let json = serde_json::to_string(&sample()).unwrap();
        assert_eq!(interpret_keyring_read(Ok(json)), Ok(Some(sample())));
    }

    #[test]
    fn corrupt_json_is_reported_not_ignored() {
        assert!(matches!(
            interpret_keyring_read(Ok("{broken".into())),
            Err(StoreError::Corrupt(_))
        ));
    }

    #[test]
    fn other_keyring_errors_are_unavailable_and_never_fall_back() {
        let e = keyring::Error::NoDefaultStore;
        assert!(matches!(
            interpret_keyring_read(Err(e)),
            Err(StoreError::Unavailable(_))
        ));
    }
}
