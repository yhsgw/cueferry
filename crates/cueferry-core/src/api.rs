//! Spotify Web API client (M2: search, queue add, device list).
//!
//! - A 401 triggers a token refresh and one retry (a 401 means nothing ran, so this is safe).
//! - A 429 is not retried automatically. `Retry-After` and `QUOTA_EXCEEDED` are returned to the caller.
//! - If a mutating call gets no response after it was sent, the result is `OutcomeUnknown` (not resent).
//!   If the connection itself could not be made (nothing was sent), it is the safe `Network`.

use crate::auth::{TokenError, TokenManager};
use crate::store::TokenStore;
use cueferry_i18n::{t, ts};
use serde::Serialize;
use serde_json::Value;
use std::sync::Arc;

pub const API_BASE: &str = "https://api.spotify.com/v1";
/// Maximum results per search request (Spotify's rule, checked 2026-11-30).
pub const MAX_SEARCH_LIMIT: u32 = 10;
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
    fn as_str(self) -> &'static str {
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
    pub album: Option<AlbumRef>,
}

/// The album a track belongs to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AlbumRef {
    pub name: String,
    pub uri: String,
}

/// One page of results. `total` is the overall count.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Page<T> {
    pub total: u32,
    pub items: Vec<T>,
}

/// A mix made from your own listening: its tracks, and the albums of those tracks (in order of first appearance).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Mix {
    pub tracks: Vec<SearchItem>,
    pub albums: Vec<SearchItem>,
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
    pub album: Option<AlbumRef>,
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
        let url = self.url(
            "search",
            &[
                ("q", query),
                ("type", kind.as_str()),
                ("limit", &limit),
                ("offset", &offset),
            ],
        )?;
        let reply = self.send(reqwest::Method::GET, url, false).await?;
        let items = reply.body[kind.list_key()]["items"]
            .as_array()
            .ok_or_else(|| ApiError::BadResponse(ts!("api-missing-items").into()))?;
        Ok(items.iter().filter_map(|v| parse_item(kind, v)).collect())
    }

    /// The current playback state (`GET /me/player`). `None` if there is no active device (204).
    pub async fn player(&self) -> Result<Option<Value>, ApiError> {
        let url = self.url("me/player", &[])?;
        let reply = self.send(reqwest::Method::GET, url, false).await?;
        Ok((reply.status != 204 && reply.body.is_object()).then_some(reply.body))
    }

    /// The albums and singles of an artist (`GET /artists/{id}/albums`).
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
        let (l, o) = (limit.clamp(1, MAX_PAGE).to_string(), offset.to_string());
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

    /// The recently played tracks (`GET /me/player/recently-played`, `user-read-recently-played`). Newest first;
    /// a track played several times in a row is listed once.
    pub async fn recently_played(&self, limit: u32) -> Result<Vec<SearchItem>, ApiError> {
        let l = limit.clamp(1, MAX_PAGE).to_string();
        let url = self.url("me/player/recently-played", &[("limit", &l)])?;
        let reply = self.send(reqwest::Method::GET, url, false).await?;
        let mut items = page_of(&reply.body, |e| parse_item(SearchKind::Track, &e["track"]))?.items;
        // The same track played again and again shows once (only neighbours are merged).
        items.dedup_by(|a, b| a.uri == b.uri);
        Ok(items)
    }

    /// The albums of the recently played tracks, newest first, each album once (one request,
    /// `user-read-recently-played`). At most `limit` albums; the history holds up to 50 tracks.
    pub async fn recent_albums(&self, limit: u32) -> Result<Vec<SearchItem>, ApiError> {
        let url = self.url(
            "me/player/recently-played",
            &[("limit", &MAX_PAGE.to_string())],
        )?;
        let limit = limit.clamp(1, MAX_PAGE) as usize;
        let reply = self.send(reqwest::Method::GET, url, false).await?;
        let entries = reply.body["items"]
            .as_array()
            .ok_or_else(|| ApiError::BadResponse(ts!("api-missing-items").into()))?;
        let mut albums: Vec<SearchItem> = Vec::new();
        for entry in entries {
            let Some(album) = parse_item(SearchKind::Album, &entry["track"]["album"]) else {
                continue;
            };
            if albums.iter().all(|a| a.uri != album.uri) {
                albums.push(album);
            }
            if albums.len() >= limit {
                break;
            }
        }
        Ok(albums)
    }

    /// Your top tracks (`GET /me/top/tracks`, `user-top-read`). `range` is `short_term` (about 4 weeks),
    /// `medium_term` (about 6 months), or `long_term` (about a year).
    pub async fn top_tracks(&self, range: &str, limit: u32) -> Result<Page<SearchItem>, ApiError> {
        self.top_items("tracks", range, limit, SearchKind::Track)
            .await
    }

    /// Your top artists (`GET /me/top/artists`, `user-top-read`).
    pub async fn top_artists(&self, range: &str, limit: u32) -> Result<Page<SearchItem>, ApiError> {
        self.top_items("artists", range, limit, SearchKind::Artist)
            .await
    }

    async fn top_items(
        &self,
        what: &str,
        range: &str,
        limit: u32,
        kind: SearchKind,
    ) -> Result<Page<SearchItem>, ApiError> {
        let body = self.top_body(what, range, limit).await?;
        page_of(&body, |v| parse_item(kind, v))
    }

    /// One request for your top items (`what` is `tracks` or `artists`); the range is checked before anything is sent.
    async fn top_body(&self, what: &str, range: &str, limit: u32) -> Result<Value, ApiError> {
        if !matches!(range, "short_term" | "medium_term" | "long_term") {
            return Err(ApiError::InvalidInput);
        }
        let l = limit.clamp(1, MAX_PAGE).to_string();
        let url = self.url(
            &format!("me/top/{what}"),
            &[("time_range", range), ("limit", &l)],
        )?;
        Ok(self.send(reqwest::Method::GET, url, false).await?.body)
    }

    /// A mix made from your own listening: your recent (short term) and medium term top tracks, taken
    /// alternately, each track once. Two requests. Spotify's own mixes are not available to apps like this one.
    pub async fn top_mix(&self, limit: u32) -> Result<Mix, ApiError> {
        let recent = self.top_tracks_with_albums("short_term").await?;
        let steady = self.top_tracks_with_albums("medium_term").await?;
        let mut tracks: Vec<SearchItem> = Vec::new();
        let mut albums: Vec<SearchItem> = Vec::new();
        let longest = recent.len().max(steady.len());
        let max = limit.clamp(1, 2 * MAX_PAGE) as usize;
        'fill: for i in 0..longest {
            for list in [&recent, &steady] {
                let Some((t, album)) = list.get(i) else {
                    continue;
                };
                if tracks.iter().any(|m| m.uri == t.uri) {
                    continue;
                }
                if tracks.len() >= max {
                    break 'fill;
                }
                tracks.push(t.clone());
                if let Some(a) = album
                    && albums.iter().all(|x| x.uri != a.uri)
                {
                    albums.push(a.clone());
                }
            }
        }
        Ok(Mix { tracks, albums })
    }

    /// Your long-term favorites you have not been playing lately: the long term top tracks that are in neither the
    /// short term nor the medium term top tracks, in long term order. Three requests.
    pub async fn top_rediscover(&self, limit: u32) -> Result<Mix, ApiError> {
        let recent = self.top_tracks_with_albums("short_term").await?;
        let steady = self.top_tracks_with_albums("medium_term").await?;
        let long = self.top_tracks_with_albums("long_term").await?;
        let max = limit.clamp(1, MAX_PAGE) as usize;
        let mut tracks: Vec<SearchItem> = Vec::new();
        let mut albums: Vec<SearchItem> = Vec::new();
        for (t, album) in long {
            if tracks.len() >= max {
                break;
            }
            if recent.iter().chain(&steady).any(|(r, _)| r.uri == t.uri) {
                continue;
            }
            tracks.push(t);
            if let Some(a) = album
                && albums.iter().all(|x| x.uri != a.uri)
            {
                albums.push(a);
            }
        }
        Ok(Mix { tracks, albums })
    }

    /// What your top artists released in the last year: the albums and singles of your `artists` top artists
    /// (medium term), newest first, each once, at most `limit`. One request for the artists and one for each of them.
    /// The date is added after the artist names (`Artists · 2026-10-02`).
    pub async fn new_releases(
        &self,
        artists: u32,
        limit: u32,
    ) -> Result<Vec<SearchItem>, ApiError> {
        let since = crate::token::date_before(crate::token::unix_now(), 365);
        self.new_releases_since(artists, limit, &since).await
    }

    /// `new_releases` for the releases on or after `since` (`YYYY-MM-DD`). An artist whose request fails is skipped;
    /// the call fails only if nothing could be read and a request failed.
    pub async fn new_releases_since(
        &self,
        artists: u32,
        limit: u32,
        since: &str,
    ) -> Result<Vec<SearchItem>, ApiError> {
        let top = self.top_artists("medium_term", artists).await?;
        let mut found: Vec<(String, SearchItem)> = Vec::new();
        let mut first_error = None;
        for artist in &top.items {
            let Some(id) = artist.uri.strip_prefix("spotify:artist:") else {
                continue;
            };
            let body = match self.artist_albums_body(id, 10, 0).await {
                Ok(b) => b,
                Err(e) => {
                    first_error.get_or_insert(e);
                    continue;
                }
            };
            for v in body["items"].as_array().into_iter().flatten() {
                let Some(mut item) = parse_item(SearchKind::Album, v) else {
                    continue;
                };
                let raw = v["release_date"].as_str().unwrap_or("");
                // `YYYY` and `YYYY-MM` are read as the first day, so every date compares as text.
                let date = match raw.len() {
                    4 => format!("{raw}-01-01"),
                    7 => format!("{raw}-01"),
                    _ => raw.to_string(),
                };
                if date.is_empty()
                    || date.as_str() < since
                    || found.iter().any(|(_, x)| x.uri == item.uri)
                {
                    continue;
                }
                item.detail = Some(match item.detail.take() {
                    Some(names) => format!("{names} · {raw}"),
                    None => raw.to_string(),
                });
                found.push((date, item));
            }
        }
        if found.is_empty()
            && let Some(e) = first_error
        {
            // Nothing could be read and a request failed: say so instead of showing an empty list.
            return Err(e);
        }
        found.sort_by(|a, b| b.0.cmp(&a.0));
        found.truncate(limit.clamp(1, 100) as usize);
        Ok(found.into_iter().map(|(_, i)| i).collect())
    }

    /// The top tracks of one range, each with its album (taken from the same response).
    async fn top_tracks_with_albums(
        &self,
        range: &str,
    ) -> Result<Vec<(SearchItem, Option<SearchItem>)>, ApiError> {
        let body = self.top_body("tracks", range, MAX_PAGE).await?;
        let items = body["items"]
            .as_array()
            .ok_or_else(|| ApiError::BadResponse(ts!("api-missing-items").into()))?;
        Ok(items
            .iter()
            .filter_map(|v| {
                Some((
                    parse_item(SearchKind::Track, v)?,
                    parse_item(SearchKind::Album, &v["album"]),
                ))
            })
            .collect())
    }

    /// The queue of the active device (`GET /me/player/queue`). `None` if there is no active device (204).
    pub async fn player_queue(&self) -> Result<Option<Value>, ApiError> {
        let url = self.url("me/player/queue", &[])?;
        let reply = self.send(reqwest::Method::GET, url, false).await?;
        Ok((reply.status != 204 && reply.body.is_object()).then_some(reply.body))
    }

    /// Start or resume playback on the active device. `target` is a track or episode,
    /// or a context (album, artist, playlist, show) URI. If absent, resume.
    pub async fn player_play(&self, target: Option<&str>) -> Result<(), ApiError> {
        let url = self.url("me/player/play", &[])?;
        match target {
            None => {
                self.send(reqwest::Method::PUT, url, true).await?;
            }
            Some(uri) => {
                let body = if valid_playable_uri(uri) {
                    serde_json::json!({"uris": [uri]})
                } else if valid_context_uri(uri) {
                    serde_json::json!({"context_uri": uri})
                } else {
                    return Err(ApiError::InvalidInput);
                };
                self.send_json(reqwest::Method::PUT, url, &body).await?;
            }
        }
        Ok(())
    }

    /// Play several tracks in order, starting with the first (`PUT /me/player/play` with `uris`).
    pub async fn player_play_uris(&self, uris: &[String]) -> Result<(), ApiError> {
        if uris.is_empty()
            || uris.len() > MAX_PLAY_URIS
            || !uris.iter().all(|u| valid_playable_uri(u))
        {
            return Err(ApiError::InvalidInput);
        }
        let url = self.url("me/player/play", &[])?;
        self.send_json(
            reqwest::Method::PUT,
            url,
            &serde_json::json!({"uris": uris}),
        )
        .await?;
        Ok(())
    }

    pub async fn player_pause(&self) -> Result<(), ApiError> {
        let url = self.url("me/player/pause", &[])?;
        self.send(reqwest::Method::PUT, url, true).await?;
        Ok(())
    }

    /// The next track (`next`), or the previous one.
    pub async fn player_skip(&self, next: bool) -> Result<(), ApiError> {
        let url = self.url(
            if next {
                "me/player/next"
            } else {
                "me/player/previous"
            },
            &[],
        )?;
        self.send(reqwest::Method::POST, url, true).await?;
        Ok(())
    }

    pub async fn player_seek(&self, position_ms: u64) -> Result<(), ApiError> {
        let ms = position_ms.to_string();
        let url = self.url("me/player/seek", &[("position_ms", &ms)])?;
        self.send(reqwest::Method::PUT, url, true).await?;
        Ok(())
    }

    pub async fn player_volume(&self, percent: u8) -> Result<(), ApiError> {
        if percent > 100 {
            return Err(ApiError::InvalidInput);
        }
        let v = percent.to_string();
        let url = self.url("me/player/volume", &[("volume_percent", &v)])?;
        self.send(reqwest::Method::PUT, url, true).await?;
        Ok(())
    }

    pub async fn player_shuffle(&self, on: bool) -> Result<(), ApiError> {
        let url = self.url(
            "me/player/shuffle",
            &[("state", if on { "true" } else { "false" })],
        )?;
        self.send(reqwest::Method::PUT, url, true).await?;
        Ok(())
    }

    /// `mode`: `off` / `context` / `track`。
    pub async fn player_repeat(&self, mode: &str) -> Result<(), ApiError> {
        if !matches!(mode, "off" | "context" | "track") {
            return Err(ApiError::InvalidInput);
        }
        let url = self.url("me/player/repeat", &[("state", mode)])?;
        self.send(reqwest::Method::PUT, url, true).await?;
        Ok(())
    }

    /// Add to the queue (for the active device). Track and episode URIs only.
    pub async fn add_to_queue(&self, uri: &str) -> Result<(), ApiError> {
        if !valid_playable_uri(uri) {
            return Err(ApiError::InvalidInput);
        }
        let url = self.url("me/player/queue", &[("uri", uri)])?;
        self.send(reqwest::Method::POST, url, true).await?;
        Ok(())
    }

    /// Move playback to the given device (`play`: whether to keep playing on the target).
    pub async fn transfer_playback(&self, device_id: &str, play: bool) -> Result<(), ApiError> {
        let url = self.url("me/player", &[])?;
        let body = serde_json::json!({"device_ids": [device_id], "play": play});
        self.send_json(reqwest::Method::PUT, url, &body).await?;
        Ok(())
    }

    /// The list of your playlists (owned, collaborative, or followed).
    pub async fn my_playlists(
        &self,
        limit: u32,
        offset: u32,
    ) -> Result<Page<PlaylistSummary>, ApiError> {
        let (l, o) = (limit.clamp(1, MAX_PAGE).to_string(), offset.to_string());
        let url = self.url("me/playlists", &[("limit", &l), ("offset", &o)])?;
        let reply = self.send(reqwest::Method::GET, url, false).await?;
        let items = reply.body["items"]
            .as_array()
            .ok_or_else(|| ApiError::BadResponse(ts!("api-missing-items").into()))?;
        Ok(Page {
            total: reply.body["total"].as_u64().unwrap_or(items.len() as u64) as u32,
            items: items.iter().filter_map(parse_playlist).collect(),
        })
    }

    /// A playlist's contents. For one you neither own nor collaborate on, this is a 403 (`Forbidden`).
    pub async fn playlist_items(
        &self,
        playlist_id: &str,
        limit: u32,
        offset: u32,
    ) -> Result<Page<PlaylistEntry>, ApiError> {
        check_id(playlist_id)?;
        let (l, o) = (limit.clamp(1, MAX_PAGE).to_string(), offset.to_string());
        let url = self.url(
            &format!("playlists/{playlist_id}/items"),
            &[
                ("limit", &l),
                ("offset", &o),
                ("additional_types", "track,episode"),
            ],
        )?;
        let reply = self.send(reqwest::Method::GET, url, false).await?;
        let items = reply.body["items"]
            .as_array()
            .ok_or_else(|| ApiError::BadResponse(ts!("api-missing-items").into()))?;
        // Prefer the new `item` and also read the old `track`. Skip nulls (for example unavailable tracks).
        let parsed = items
            .iter()
            .enumerate()
            .filter_map(|(i, e)| {
                let v = if e["item"].is_object() {
                    &e["item"]
                } else {
                    &e["track"]
                };
                let it = parse_item(SearchKind::Track, v)?;
                Some(PlaylistEntry {
                    position: offset.saturating_add(i as u32),
                    name: it.name,
                    uri: it.uri,
                    detail: it.detail,
                    album: it.album,
                })
            })
            .collect();
        Ok(Page {
            total: reply.body["total"].as_u64().unwrap_or(items.len() as u64) as u32,
            items: parsed,
        })
    }

    /// Add to a playlist (at most 100). Returns the new `snapshot_id`.
    pub async fn playlist_add(
        &self,
        playlist_id: &str,
        uris: &[String],
        position: Option<u32>,
    ) -> Result<String, ApiError> {
        check_id(playlist_id)?;
        check_uris(uris, MAX_PLAYLIST_BATCH, valid_playable_uri)?;
        let mut body = serde_json::json!({"uris": uris});
        if let Some(p) = position {
            body["position"] = p.into();
        }
        let url = self.url(&format!("playlists/{playlist_id}/items"), &[])?;
        let reply = self.send_json(reqwest::Method::POST, url, &body).await?;
        snapshot_of(&reply)
    }

    /// Remove from a playlist (at most 100). With a `snapshot_id`, it applies only to that version.
    pub async fn playlist_remove(
        &self,
        playlist_id: &str,
        uris: &[String],
        snapshot_id: Option<&str>,
    ) -> Result<String, ApiError> {
        check_id(playlist_id)?;
        check_uris(uris, MAX_PLAYLIST_BATCH, valid_playable_uri)?;
        let items: Vec<Value> = uris.iter().map(|u| serde_json::json!({"uri": u})).collect();
        let mut body = serde_json::json!({"items": items});
        if let Some(s) = snapshot_id {
            body["snapshot_id"] = s.into();
        }
        let url = self.url(&format!("playlists/{playlist_id}/items"), &[])?;
        let reply = self.send_json(reqwest::Method::DELETE, url, &body).await?;
        snapshot_of(&reply)
    }

    /// Reorder: move `range_length` items from `range_start` to `insert_before`.
    pub async fn playlist_reorder(
        &self,
        playlist_id: &str,
        range_start: u32,
        insert_before: u32,
        range_length: u32,
        snapshot_id: Option<&str>,
    ) -> Result<String, ApiError> {
        check_id(playlist_id)?;
        if range_length == 0 {
            return Err(ApiError::InvalidInput);
        }
        let mut body = serde_json::json!({
            "range_start": range_start, "insert_before": insert_before, "range_length": range_length
        });
        if let Some(s) = snapshot_id {
            body["snapshot_id"] = s.into();
        }
        let url = self.url(&format!("playlists/{playlist_id}/items"), &[])?;
        let reply = self.send_json(reqwest::Method::PUT, url, &body).await?;
        snapshot_of(&reply)
    }

    /// Create a playlist. The caller must always state the visibility (it does not default to public).
    pub async fn create_playlist(
        &self,
        name: &str,
        public: bool,
        description: Option<&str>,
    ) -> Result<PlaylistSummary, ApiError> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 100 {
            return Err(ApiError::InvalidInput);
        }
        let mut body = serde_json::json!({"name": name, "public": public});
        if let Some(d) = description {
            body["description"] = d.into();
        }
        let url = self.url("me/playlists", &[])?;
        let reply = self.send_json(reqwest::Method::POST, url, &body).await?;
        parse_playlist(&reply.body)
            .ok_or_else(|| ApiError::BadResponse(ts!("api-playlist-unreadable").into()))
    }

    /// Delete a playlist (remove it from the library; for your own playlist, unfollowing deletes it).
    pub async fn playlist_delete(&self, playlist_id: &str) -> Result<(), ApiError> {
        check_id(playlist_id)?;
        let uri = format!("spotify:playlist:{playlist_id}");
        let url = self.url("me/library", &[("uris", &uri)])?;
        self.send(reqwest::Method::DELETE, url, true).await?;
        Ok(())
    }

    /// The list of saved tracks (the library).
    pub async fn saved_tracks(
        &self,
        limit: u32,
        offset: u32,
    ) -> Result<Page<SearchItem>, ApiError> {
        let (l, o) = (limit.clamp(1, MAX_PAGE).to_string(), offset.to_string());
        let url = self.url("me/tracks", &[("limit", &l), ("offset", &o)])?;
        let reply = self.send(reqwest::Method::GET, url, false).await?;
        let items = reply.body["items"]
            .as_array()
            .ok_or_else(|| ApiError::BadResponse(ts!("api-missing-items").into()))?;
        Ok(Page {
            total: reply.body["total"].as_u64().unwrap_or(items.len() as u64) as u32,
            items: items
                .iter()
                .filter_map(|e| parse_item(SearchKind::Track, &e["track"]))
                .collect(),
        })
    }

    /// Save to the library (track URIs, at most 40).
    pub async fn library_save(&self, uris: &[String]) -> Result<(), ApiError> {
        check_uris(uris, MAX_LIBRARY_BATCH, valid_track_uri)?;
        let url = self.url("me/library", &[("uris", &uris.join(","))])?;
        self.send(reqwest::Method::PUT, url, true).await?;
        Ok(())
    }

    /// Remove from the library (track URIs, at most 40).
    pub async fn library_remove(&self, uris: &[String]) -> Result<(), ApiError> {
        check_uris(uris, MAX_LIBRARY_BATCH, valid_track_uri)?;
        let url = self.url("me/library", &[("uris", &uris.join(","))])?;
        self.send(reqwest::Method::DELETE, url, true).await?;
        Ok(())
    }

    /// Check whether items are saved (track URIs, at most 40).
    pub async fn library_contains(&self, uris: &[String]) -> Result<Vec<bool>, ApiError> {
        check_uris(uris, MAX_LIBRARY_BATCH, valid_track_uri)?;
        let url = self.url("me/library/contains", &[("uris", &uris.join(","))])?;
        let reply = self.send(reqwest::Method::GET, url, false).await?;
        reply
            .body
            .as_array()
            .map(|a| a.iter().map(|b| b.as_bool().unwrap_or(false)).collect())
            .ok_or_else(|| ApiError::BadResponse(ts!("api-not-array").into()))
    }

    pub async fn devices(&self) -> Result<Vec<Device>, ApiError> {
        let url = self.url("me/player/devices", &[])?;
        let reply = self.send(reqwest::Method::GET, url, false).await?;
        let list = reply.body["devices"]
            .as_array()
            .ok_or_else(|| ApiError::BadResponse(ts!("api-missing-devices").into()))?;
        Ok(list.iter().filter_map(parse_device).collect())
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

/// `spotify:track:<id>` or `spotify:episode:<id>`.
pub fn valid_playable_uri(uri: &str) -> bool {
    let mut it = uri.split(':');
    matches!(
        (it.next(), it.next(), it.next(), it.next()),
        (Some("spotify"), Some("track" | "episode"), Some(id), None)
            if !id.is_empty() && id.len() <= 32 && id.chars().all(|c| c.is_ascii_alphanumeric())
    )
}

/// A URI that can be played as a context: `spotify:album|artist|playlist|show:<id>` (tracks and episodes are not included).
pub fn valid_context_uri(uri: &str) -> bool {
    let mut it = uri.split(':');
    matches!(
        (it.next(), it.next(), it.next(), it.next()),
        (Some("spotify"), Some("album" | "artist" | "playlist" | "show"), Some(id), None)
            if !id.is_empty() && id.len() <= 32 && id.chars().all(|c| c.is_ascii_alphanumeric())
    )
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

/// Only `spotify:track:<id>` (the library's target).
pub fn valid_track_uri(uri: &str) -> bool {
    valid_playable_uri(uri) && uri.starts_with("spotify:track:")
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
    let album = (kind == SearchKind::Track)
        .then(|| {
            Some(AlbumRef {
                name: v["album"]["name"].as_str()?.to_string(),
                uri: v["album"]["uri"].as_str()?.to_string(),
            })
        })
        .flatten();
    Some(SearchItem {
        name,
        uri,
        detail,
        album,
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
