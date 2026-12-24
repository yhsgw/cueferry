//! Spotify Web API client.
//!
//! - A 401 triggers a token refresh and one retry (a 401 means nothing ran, so this is safe).
//! - A 429 is not retried automatically. `Retry-After` and `QUOTA_EXCEEDED` are returned to the caller.
//! - If a mutating call gets no response after it was sent, the result is `OutcomeUnknown` (not resent).
//!   If the connection itself could not be made (nothing was sent), it is the safe `Network`.
//!
//! This file holds the shared request path, the types and search/browse; the endpoint groups are `impl` blocks of
//! `ApiClient` in `api/player.rs` (Player and devices), `api/library.rs` (playlists and saved tracks) and
//! `api/discovery.rs` (history, top items).

use crate::auth::{TokenError, TokenManager};
use crate::store::TokenStore;
use cueferry_i18n::{t, ts};
use cueferry_proto::uri::{valid_context_uri, valid_list_uri, valid_playable_uri, valid_track_uri};
use serde::Serialize;
use serde_json::Value;
use std::sync::Arc;

mod discovery;
mod library;
mod player;

pub const API_BASE: &str = "https://api.spotify.com/v1";
/// Maximum results per search request (Spotify's rule, checked 2026-11-30).
pub const MAX_SEARCH_LIMIT: u32 = 10;
/// Maximum albums of an artist per request (above it, a 400; checked 2026-12-24).
pub const MAX_ARTIST_ALBUMS: u32 = 10;
/// Upper bound of `offset + limit` for a search.
pub const MAX_SEARCH_WINDOW: u32 = 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchKind {
    Track,
    Album,
    Artist,
    Playlist,
}

impl SearchKind {
    pub const ALL: [SearchKind; 4] = [Self::Track, Self::Album, Self::Artist, Self::Playlist];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Track => "track",
            Self::Album => "album",
            Self::Artist => "artist",
            Self::Playlist => "playlist",
        }
    }
    fn list_key(self) -> &'static str {
        match self {
            Self::Track => "tracks",
            Self::Album => "albums",
            Self::Artist => "artists",
            Self::Playlist => "playlists",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SearchItem {
    pub name: String,
    pub uri: String,
    /// Artist names (tracks, albums), the owner (playlists), and so on.
    pub detail: Option<String>,
    /// The album of a track, when the response has it (a search, the history, your top tracks, a playlist).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub album: Option<Named>,
    /// The first artist of a track or an album, when the response has it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub artist: Option<Named>,
    /// The length of a track, when the response has it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
}

/// The name and URI of what a row belongs to (the album or the artist).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Named {
    pub name: String,
    pub uri: String,
}

/// One page of results. `total` is the overall count.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Page<T> {
    pub total: u32,
    pub items: Vec<T>,
}

/// One page of followed artists. `after` is the cursor for the next page (`None` at the end).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ArtistPage {
    pub total: u32,
    pub items: Vec<SearchItem>,
    pub after: Option<String>,
}

/// One item in a playlist. `position` is its original position in the whole playlist (0-based).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PlaylistEntry {
    pub position: u32,
    pub name: String,
    pub uri: String,
    pub detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub album: Option<Named>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub artist: Option<Named>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PlaylistSummary {
    pub id: String,
    pub name: String,
    pub uri: String,
    pub owner_id: Option<String>,
    pub owner_name: Option<String>,
    pub public: Option<bool>,
    pub collaborative: bool,
    /// A version used to avoid conflicting changes. Pass it to mutating requests.
    pub snapshot_id: Option<String>,
    pub total_items: Option<u32>,
}

/// The most tracks one `player_play_uris` call may carry.
pub const MAX_PLAY_URIS: usize = 100;
/// Maximum items per page (playlists, saved tracks).
pub const MAX_PAGE: u32 = 50;
/// Maximum items per add or remove on a playlist.
pub const MAX_PLAYLIST_BATCH: usize = 100;
/// Maximum items per save, remove, or check on the library.
pub const MAX_LIBRARY_BATCH: usize = 40;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Device {
    pub id: Option<String>,
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub is_active: bool,
    pub is_restricted: bool,
    pub volume_percent: Option<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApiError {
    NeedsLogin,
    /// Still a 401 after refreshing.
    Unauthorized,
    /// 403. Not assumed to mean missing Premium. The server's explanation is attached as is.
    Forbidden(String),
    NoActiveDevice,
    NotFound,
    /// Input rejected before sending (for example a malformed URI).
    InvalidInput,
    RateLimited {
        retry_after_secs: Option<u64>,
        quota_exceeded: bool,
    },
    Server(u16),
    /// Could not connect, or a read request failed in transit. Nothing was executed (for mutating calls).
    Network(String),
    /// A mutating call got no response after it was sent. Unknown whether it ran. Not resent.
    OutcomeUnknown,
    BadResponse(String),
    Rejected {
        status: u16,
        message: String,
    },
    /// Token refresh failed (the auth server is unreachable).
    TokenUnavailable(String),
    /// The token store (keyring) is unavailable. Not a network problem; retrying will not help.
    TokenStoreUnavailable,
}

impl ApiError {
    /// Spotify answered a call and refused it for what it asked: it did not run.
    pub fn refused(&self) -> bool {
        match self {
            Self::Forbidden(_) | Self::NotFound => true,
            // 408: the server gave up waiting, which says nothing about what it did.
            Self::Rejected { status, .. } => (400..500).contains(status) && *status != 408,
            _ => false,
        }
    }

    /// The call certainly did not run (refused, or never sent). `Server` and `OutcomeUnknown` may have run.
    pub fn did_not_run(&self) -> bool {
        self.refused()
            || matches!(
                self,
                Self::NoActiveDevice
                    | Self::RateLimited { .. }
                    | Self::Network(_)
                    | Self::NeedsLogin
                    | Self::Unauthorized
                    | Self::TokenUnavailable(_)
                    | Self::TokenStoreUnavailable
                    | Self::InvalidInput
            )
    }
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NeedsLogin => write!(f, "{}", ts!("auth-login-required")),
            Self::Unauthorized => write!(f, "{}", ts!("auth-failed")),
            Self::Forbidden(m) => write!(f, "{}", t!("api-forbidden", message = m)),
            Self::NoActiveDevice => write!(f, "{}", ts!("api-no-active-device")),
            Self::NotFound => write!(f, "{}", ts!("api-not-found")),
            Self::InvalidInput => write!(f, "{}", ts!("api-bad-request")),
            Self::RateLimited {
                retry_after_secs,
                quota_exceeded,
            } => {
                if *quota_exceeded {
                    write!(f, "{}", ts!("api-quota-exceeded"))
                } else if let Some(s) = retry_after_secs {
                    write!(f, "{}", t!("api-rate-limited-retry", seconds = s))
                } else {
                    write!(f, "{}", ts!("api-rate-limited"))
                }
            }
            Self::Server(s) => write!(f, "{}", t!("api-server-error", status = s)),
            Self::Network(m) => write!(f, "{}", t!("api-network", message = m)),
            Self::OutcomeUnknown => write!(f, "{}", ts!("api-outcome-unknown")),
            Self::BadResponse(m) => write!(f, "{}", t!("api-bad-response", message = m)),
            Self::Rejected { status, message } => {
                write!(
                    f,
                    "{}",
                    t!("api-rejected", status = status, message = message)
                )
            }
            Self::TokenUnavailable(m) => write!(f, "{m}"),
            Self::TokenStoreUnavailable => {
                write!(f, "{}", ts!("auth-keyring-unavailable"))
            }
        }
    }
}

impl std::error::Error for ApiError {}

fn map_token_error(e: TokenError) -> ApiError {
    match e {
        TokenError::NeedsLogin => ApiError::NeedsLogin,
        TokenError::Auth(_) => ApiError::TokenUnavailable(ts!("auth-server-unreachable").into()),
        TokenError::Store(_) => ApiError::TokenStoreUnavailable,
    }
}

struct Reply {
    status: u16,
    body: Value,
    retry_after_secs: Option<u64>,
}

pub struct ApiClient<S: TokenStore> {
    tokens: Arc<TokenManager<S>>,
    http: reqwest::Client,
    base: String,
    /// Your own user ID (used to decide playlist ownership). Kept only when it was fetched successfully.
    user_id: tokio::sync::OnceCell<String>,
}

impl<S: TokenStore + Send + Sync + 'static> ApiClient<S> {
    pub fn new(tokens: Arc<TokenManager<S>>, http: reqwest::Client, base: String) -> Self {
        Self {
            tokens,
            http,
            base,
            user_id: tokio::sync::OnceCell::new(),
        }
    }

    /// Your own user ID. Once fetched, it is not fetched again (a failure is not kept).
    pub async fn current_user_id(&self) -> Result<String, ApiError> {
        self.user_id
            .get_or_try_init(|| async {
                let url = self.url("me", &[])?;
                let reply = self.send(reqwest::Method::GET, url, false).await?;
                reply.body["id"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .ok_or_else(|| ApiError::BadResponse(ts!("api-missing-user-id").into()))
            })
            .await
            .cloned()
    }

    fn url(&self, path: &str, params: &[(&str, &str)]) -> Result<url::Url, ApiError> {
        let mut u = url::Url::parse(&format!("{}/{}", self.base.trim_end_matches('/'), path))
            .map_err(|_| ApiError::InvalidInput)?;
        if !params.is_empty() {
            u.query_pairs_mut().extend_pairs(params);
        }
        Ok(u)
    }

    /// Send a request. On a 401, refresh and retry once.
    async fn send(
        &self,
        method: reqwest::Method,
        url: url::Url,
        mutating: bool,
    ) -> Result<Reply, ApiError> {
        self.send_with(method, url, mutating, None).await
    }

    async fn send_with(
        &self,
        method: reqwest::Method,
        url: url::Url,
        mutating: bool,
        body: Option<&Value>,
    ) -> Result<Reply, ApiError> {
        let mut token = self.tokens.access_token().await.map_err(map_token_error)?;
        for attempt in 0..2 {
            let mut req = self
                .http
                .request(method.clone(), url.clone())
                .bearer_auth(&token);
            if let Some(b) = body {
                req = req.json(b);
            } else if mutating {
                req = req.header("Content-Length", "0");
            }
            let resp = match req.send().await {
                Ok(r) => r,
                Err(e) => {
                    // If the connection could not be made, or the request could not be built (nothing was sent),
                    // it is a safe network error. Anything else (a disconnect after sending, a timeout) is unknown.
                    let nothing_sent = e.is_connect() || e.is_builder();
                    let msg = e.without_url().to_string();
                    return Err(if mutating && !nothing_sent {
                        ApiError::OutcomeUnknown
                    } else {
                        ApiError::Network(msg)
                    });
                }
            };
            let status = resp.status().as_u16();
            if status == 401 && attempt == 0 {
                token = self
                    .tokens
                    .refresh_after_unauthorized(&token)
                    .await
                    .map_err(map_token_error)?;
                continue;
            }
            let retry_after_secs = resp
                .headers()
                .get("retry-after")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.trim().parse().ok());
            let body = match resp.bytes().await {
                Ok(b) => serde_json::from_slice(&b).unwrap_or(Value::Null),
                Err(_) if mutating => return Err(ApiError::OutcomeUnknown),
                Err(e) => return Err(ApiError::Network(e.without_url().to_string())),
            };
            return classify(Reply {
                status,
                body,
                retry_after_secs,
            });
        }
        Err(ApiError::Unauthorized)
    }

    /// A mutating call with a JSON body. Same rules as `send` (a 401 refreshes and retries once; a failure after sending is unknown).
    async fn send_json(
        &self,
        method: reqwest::Method,
        url: url::Url,
        body: &Value,
    ) -> Result<Reply, ApiError> {
        self.send_with(method, url, true, Some(body)).await
    }

    /// Search. `limit` is clamped to 1-10 (above the maximum it would be a 400).
    pub async fn search(
        &self,
        query: &str,
        kind: SearchKind,
        limit: u32,
        offset: u32,
    ) -> Result<Vec<SearchItem>, ApiError> {
        let mut found = self.search_kinds(query, &[kind], limit, offset).await?;
        found
            .pop()
            .map(|(_, items)| items)
            .ok_or_else(|| ApiError::BadResponse(ts!("api-missing-items").into()))
    }

    /// Search several kinds with one request (`limit` and `offset` are for each kind). A kind that the answer does not
    /// have is left out.
    pub async fn search_kinds(
        &self,
        query: &str,
        kinds: &[SearchKind],
        limit: u32,
        offset: u32,
    ) -> Result<Vec<(SearchKind, Vec<SearchItem>)>, ApiError> {
        if query.trim().is_empty() {
            return Err(ApiError::InvalidInput);
        }
        let limit = limit.clamp(1, MAX_SEARCH_LIMIT);
        // Spotify limits offset + limit to 1000. Input beyond that is rejected without sending.
        if offset.saturating_add(limit) > MAX_SEARCH_WINDOW {
            return Err(ApiError::InvalidInput);
        }
        let limit = limit.to_string();
        let offset = offset.to_string();
        let types: Vec<&str> = kinds.iter().map(|k| k.as_str()).collect();
        let url = self.url(
            "search",
            &[
                ("q", query),
                ("type", &types.join(",")),
                ("limit", &limit),
                ("offset", &offset),
            ],
        )?;
        let reply = self.send(reqwest::Method::GET, url, false).await?;
        Ok(kinds
            .iter()
            .filter_map(|&kind| {
                let items = reply.body[kind.list_key()]["items"].as_array()?;
                let items = items.iter().filter_map(|v| parse_item(kind, v)).collect();
                Some((kind, items))
            })
            .collect())
    }

    /// The albums and singles of an artist (`GET /artists/{id}/albums`), at most `MAX_ARTIST_ALBUMS` at a time.
    pub async fn artist_albums(
        &self,
        artist_id: &str,
        limit: u32,
        offset: u32,
    ) -> Result<Page<SearchItem>, ApiError> {
        let body = self.artist_albums_body(artist_id, limit, offset).await?;
        page_of(&body, |v| parse_item(SearchKind::Album, v))
    }

    async fn artist_albums_body(
        &self,
        artist_id: &str,
        limit: u32,
        offset: u32,
    ) -> Result<Value, ApiError> {
        check_id(artist_id)?;
        let l = limit.clamp(1, MAX_ARTIST_ALBUMS).to_string();
        let o = offset.to_string();
        let url = self.url(
            &format!("artists/{artist_id}/albums"),
            &[
                ("include_groups", "album,single"),
                ("limit", &l),
                ("offset", &o),
            ],
        )?;
        Ok(self.send(reqwest::Method::GET, url, false).await?.body)
    }

    /// The tracks of an album (`GET /albums/{id}/tracks`).
    pub async fn album_tracks(
        &self,
        album_id: &str,
        limit: u32,
        offset: u32,
    ) -> Result<Page<SearchItem>, ApiError> {
        check_id(album_id)?;
        let (l, o) = (limit.clamp(1, MAX_PAGE).to_string(), offset.to_string());
        let url = self.url(
            &format!("albums/{album_id}/tracks"),
            &[("limit", &l), ("offset", &o)],
        )?;
        let reply = self.send(reqwest::Method::GET, url, false).await?;
        page_of(&reply.body, |v| parse_item(SearchKind::Track, v))
    }

    /// The saved albums (`GET /me/albums`, `user-library-read`).
    pub async fn saved_albums(
        &self,
        limit: u32,
        offset: u32,
    ) -> Result<Page<SearchItem>, ApiError> {
        let (l, o) = (limit.clamp(1, MAX_PAGE).to_string(), offset.to_string());
        let url = self.url("me/albums", &[("limit", &l), ("offset", &o)])?;
        let reply = self.send(reqwest::Method::GET, url, false).await?;
        page_of(&reply.body, |e| parse_item(SearchKind::Album, &e["album"]))
    }

    /// The followed artists (`GET /me/following?type=artist`, `user-follow-read`). It pages by a cursor (`after` is the last ID).
    pub async fn followed_artists(
        &self,
        limit: u32,
        after: Option<&str>,
    ) -> Result<ArtistPage, ApiError> {
        if let Some(a) = after {
            check_id(a)?;
        }
        let l = limit.clamp(1, MAX_PAGE).to_string();
        let mut query = vec![("type", "artist"), ("limit", l.as_str())];
        if let Some(a) = after {
            query.push(("after", a));
        }
        let url = self.url("me/following", &query)?;
        let reply = self.send(reqwest::Method::GET, url, false).await?;
        let artists = &reply.body["artists"];
        let page = page_of(artists, |v| parse_item(SearchKind::Artist, v))?;
        Ok(ArtistPage {
            total: page.total,
            items: page.items,
            after: artists["cursors"]["after"].as_str().map(str::to_string),
        })
    }
}

/// Whether a playlist's contents can be read. By Spotify's rules, only ones you own or collaborate on can be read.
/// When it cannot be decided (your ID or the owner is unknown), `None` (let the user try).
pub fn playlist_readable(
    owner_id: Option<&str>,
    collaborative: bool,
    me: Option<&str>,
) -> Option<bool> {
    if collaborative {
        return Some(true);
    }
    match (owner_id, me) {
        (Some(o), Some(m)) => Some(o == m),
        _ => None,
    }
}

fn classify(r: Reply) -> Result<Reply, ApiError> {
    let message = || {
        let m = r.body["error"]["message"]
            .as_str()
            .or_else(|| r.body["error"].as_str())
            .unwrap_or("");
        m.chars().take(200).collect::<String>()
    };
    let reason = r.body["error"]["reason"].as_str().unwrap_or("");
    match r.status {
        200..=299 => Ok(r),
        401 => Err(ApiError::Unauthorized),
        403 => Err(ApiError::Forbidden(message())),
        404 if reason == "NO_ACTIVE_DEVICE" => Err(ApiError::NoActiveDevice),
        404 => Err(ApiError::NotFound),
        429 => Err(ApiError::RateLimited {
            retry_after_secs: r.retry_after_secs,
            quota_exceeded: reason == "QUOTA_EXCEEDED"
                || r.body["error"]["message"]
                    .as_str()
                    .is_some_and(|m| m.contains("QUOTA_EXCEEDED")),
        }),
        500..=599 => Err(ApiError::Server(r.status)),
        s => Err(ApiError::Rejected {
            status: s,
            message: message(),
        }),
    }
}

/// A playlist ID. Alphanumeric only (it goes into a path, so `/` and `.` are rejected).
fn check_id(id: &str) -> Result<(), ApiError> {
    if !id.is_empty() && id.len() <= 40 && id.chars().all(|c| c.is_ascii_alphanumeric()) {
        Ok(())
    } else {
        Err(ApiError::InvalidInput)
    }
}

fn check_uris(uris: &[String], max: usize, valid: fn(&str) -> bool) -> Result<(), ApiError> {
    if uris.is_empty() || uris.len() > max || !uris.iter().all(|u| valid(u)) {
        return Err(ApiError::InvalidInput);
    }
    Ok(())
}

fn snapshot_of(r: &Reply) -> Result<String, ApiError> {
    r.body["snapshot_id"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| ApiError::BadResponse(ts!("api-missing-snapshot-id").into()))
}

fn parse_playlist(v: &Value) -> Option<PlaylistSummary> {
    Some(PlaylistSummary {
        id: v["id"].as_str()?.to_string(),
        name: v["name"].as_str()?.to_string(),
        uri: v["uri"].as_str()?.to_string(),
        owner_id: v["owner"]["id"].as_str().map(str::to_string),
        owner_name: v["owner"]["display_name"].as_str().map(str::to_string),
        public: v["public"].as_bool(),
        collaborative: v["collaborative"].as_bool().unwrap_or(false),
        snapshot_id: v["snapshot_id"].as_str().map(str::to_string),
        // In February 2026 `tracks` was renamed to `items`. The old form is read too.
        total_items: v["items"]["total"]
            .as_u64()
            .or_else(|| v["tracks"]["total"].as_u64())
            .map(|n| n as u32),
    })
}

fn parse_item(kind: SearchKind, v: &Value) -> Option<SearchItem> {
    let name = v["name"].as_str()?.to_string();
    let uri = v["uri"].as_str()?.to_string();
    let detail = match kind {
        SearchKind::Track | SearchKind::Album => {
            let names: Vec<&str> = v["artists"]
                .as_array()
                .map(|a| a.iter().filter_map(|x| x["name"].as_str()).collect())
                .unwrap_or_default();
            (!names.is_empty()).then(|| names.join(", "))
        }
        SearchKind::Artist => None,
        SearchKind::Playlist => v["owner"]["display_name"].as_str().map(str::to_string),
    };
    // A track says which album it is on (it may be missing, as in the tracks of an album).
    let named = |v: &Value| {
        Some(Named {
            name: v["name"].as_str()?.to_string(),
            uri: v["uri"].as_str()?.to_string(),
        })
    };
    let album = (kind == SearchKind::Track)
        .then(|| named(&v["album"]))
        .flatten();
    let artist = matches!(kind, SearchKind::Track | SearchKind::Album)
        .then(|| named(&v["artists"][0]))
        .flatten();
    let duration_ms = (kind == SearchKind::Track)
        .then(|| v["duration_ms"].as_u64())
        .flatten();
    Some(SearchItem {
        name,
        uri,
        detail,
        album,
        artist,
        duration_ms,
    })
}

/// Read `{"total": n, "items": [...]}`, keeping the entries `parse` accepts.
fn page_of(
    body: &Value,
    parse: impl Fn(&Value) -> Option<SearchItem>,
) -> Result<Page<SearchItem>, ApiError> {
    let items = body["items"]
        .as_array()
        .ok_or_else(|| ApiError::BadResponse(ts!("api-missing-items").into()))?;
    Ok(Page {
        total: body["total"].as_u64().unwrap_or(items.len() as u64) as u32,
        items: items.iter().filter_map(parse).collect(),
    })
}

fn parse_device(v: &Value) -> Option<Device> {
    Some(Device {
        id: v["id"].as_str().map(str::to_string),
        name: v["name"].as_str()?.to_string(),
        kind: v["type"].as_str().unwrap_or("Unknown").to_string(),
        is_active: v["is_active"].as_bool().unwrap_or(false),
        is_restricted: v["is_restricted"].as_bool().unwrap_or(false),
        volume_percent: v["volume_percent"]
            .as_u64()
            .and_then(|n| u8::try_from(n).ok()),
    })
}

#[cfg(test)]
mod tests;
