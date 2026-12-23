//! `cueferryd`: the playback daemon. The IPC server and the request handlers.

pub mod daemon;
pub mod hub;
pub mod login;
pub mod media;
#[cfg(target_os = "linux")]
pub mod mpris;
pub mod nowplaying;
#[cfg(target_os = "macos")]
pub mod nowplaying_macos;
pub mod remote;
pub mod runtime;
pub mod server;
pub mod sleep;
pub mod soloist;
pub mod soloist_info;
pub mod supervisor;
