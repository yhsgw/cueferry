//! cueferry-core: the Spotify side of cueferry (OAuth login, tokens, the Web API client). Only `cueferryd` uses it at run time (the CLI's
//! tests use it to build a fake setup); the CLI and the TUI never hold tokens and talk to the daemon through `cueferry-proto`.

pub mod api;
pub mod auth;
pub mod callback;
pub mod cover;
pub mod loopback;
pub mod pkce;
pub mod store;
pub mod token;
