//! What the media-control integrations (MPRIS and the like) share, independent of the OS.

use serde_json::Value;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

/// Running an operation (an IPC method name such as `playback.play`, and its parameters). A failure is a description string.
pub type Call = Arc<
    dyn Fn(&'static str, Value) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send>>
        + Send
        + Sync,
>;
