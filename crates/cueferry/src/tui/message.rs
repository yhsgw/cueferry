//! The message on the status line: what it says, whether it is an error, and since when it is on screen.

/// How long a plain message is shown, and how long an error is shown at least (milliseconds).
pub const MESSAGE_MS: u64 = 4_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    text: String,
    error: bool,
    /// When it was first on screen. `None` until the next tick.
    since_ms: Option<u64>,
}

impl Message {
    pub fn error(text: String) -> Self {
        Self {
            error: true,
            ..text.into()
        }
    }

    pub fn is_error(&self) -> bool {
        self.error
    }

    /// Note the passing of time: the first call starts the clock.
    pub fn tick(&mut self, now_ms: u64) {
        self.since_ms.get_or_insert(now_ms);
    }

    /// It has been on screen for its time.
    pub fn is_old(&self, now_ms: u64) -> bool {
        self.since_ms
            .is_some_and(|at| now_ms.saturating_sub(at) >= MESSAGE_MS)
    }
}

impl From<String> for Message {
    fn from(text: String) -> Self {
        Self {
            text,
            error: false,
            since_ms: None,
        }
    }
}

impl From<&str> for Message {
    fn from(text: &str) -> Self {
        text.to_string().into()
    }
}

impl std::ops::Deref for Message {
    type Target = str;
    fn deref(&self) -> &str {
        &self.text
    }
}
