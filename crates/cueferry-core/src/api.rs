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
mod tests {
    use super::*;

    #[test]
    fn context_uris_are_albums_artists_playlists_and_shows_only() {
        for ok in [
            "spotify:album:0ETFjACtuP2ADo6LFhL6HN",
            "spotify:artist:3WrFJ7ztbogyGnTHbHJFl2",
            "spotify:playlist:37i9dQZF1DXcBWIGoYBM5M",
            "spotify:show:abc123",
        ] {
            assert!(valid_context_uri(ok), "{ok}");
        }
        for bad in [
            "",
            "spotify:track:abc",
            "spotify:album:",
            "spotify:album:a:b",
            "spotify:album:a b",
            "spotify:user:x:playlist:y",
            "https://open.spotify.com/album/x",
            "spotify:album:../x",
        ] {
            assert!(!valid_context_uri(bad), "{bad:?}");
        }
    }

    use crate::auth::TokenManager;
    use crate::store::{MemoryStore, TokenStore};
    use crate::token::Tokens;
    use serde_json::json;
    use std::sync::Arc;
    use wiremock::matchers::{header, method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const NOW: u64 = 10_000;

    fn tokens(access: &str) -> Tokens {
        Tokens {
            access_token: access.into(),
            refresh_token: Some("R1".into()),
            expires_at: NOW + 3600,
            scope: "s".into(),
            authorized_at: 500,
        }
    }

    /// Use the same mock server for both the API and the token endpoint.
    fn client(server: &MockServer, logged_in: bool) -> ApiClient<MemoryStore> {
        let store = Arc::new(MemoryStore::default());
        if logged_in {
            store.save(&tokens("A1")).unwrap();
        }
        let mgr = Arc::new(TokenManager::new(
            store,
            reqwest::Client::new(),
            format!("{}/api/token", server.uri()),
            "CID".into(),
            Box::new(|| NOW),
        ));
        ApiClient::new(mgr, reqwest::Client::new(), server.uri())
    }

    fn api_error(status: u16, message: &str, reason: &str) -> ResponseTemplate {
        ResponseTemplate::new(status).set_body_json(json!({
            "error": {"status": status, "message": message, "reason": reason}
        }))
    }

    fn token_ok(access: &str) -> ResponseTemplate {
        ResponseTemplate::new(200)
            .set_body_json(json!({"access_token": access, "expires_in": 3600}))
    }

    #[tokio::test]
    async fn search_sends_clamped_limit_and_bearer_and_parses_tracks() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/search"))
            .and(query_param("q", "origa rise"))
            .and(query_param("type", "track"))
            .and(query_param("limit", "10"))
            .and(query_param("offset", "20"))
            .and(header("authorization", "Bearer A1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "tracks": {"items": [
                    {"name": "rise", "uri": "spotify:track:2U",
                     "artists": [{"name": "Origa"}, {"name": "B"}],
                     "album": {"name": "Album"}, "duration_ms": 1000},
                    null,
                    {"name": "bare", "uri": "spotify:track:3X"}
                ]}
            })))
            .expect(1)
            .mount(&server)
            .await;
        let r = client(&server, true)
            .search("origa rise", SearchKind::Track, 50, 20)
            .await
            .unwrap();
        assert_eq!(r.len(), 2, "null elements are skipped");
        assert_eq!(r[0].name, "rise");
        assert_eq!(r[0].uri, "spotify:track:2U");
        assert_eq!(r[0].detail.as_deref(), Some("Origa, B"));
        assert_eq!(r[1].detail, None, "a missing field does not fail");
    }

    #[tokio::test]
    async fn search_supports_other_kinds() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(query_param("type", "playlist"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "playlists": {"items": [
                    {"name": "mix", "uri": "spotify:playlist:1", "owner": {"display_name": "me"}}
                ]}
            })))
            .mount(&server)
            .await;
        let r = client(&server, true)
            .search("x", SearchKind::Playlist, 5, 0)
            .await
            .unwrap();
        assert_eq!(r[0].detail.as_deref(), Some("me"));
    }

    #[tokio::test]
    async fn not_logged_in_is_reported_without_any_request() {
        let server = MockServer::start().await;
        let e = client(&server, false)
            .search("x", SearchKind::Track, 5, 0)
            .await
            .unwrap_err();
        assert_eq!(e, ApiError::NeedsLogin);
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn unauthorized_refreshes_the_token_and_retries_once() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(header("authorization", "Bearer A1"))
            .respond_with(api_error(401, "expired", ""))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/api/token"))
            .respond_with(token_ok("A2"))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(header("authorization", "Bearer A2"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({"tracks": {"items": []}})),
            )
            .expect(1)
            .mount(&server)
            .await;
        let r = client(&server, true)
            .search("x", SearchKind::Track, 5, 0)
            .await
            .unwrap();
        assert!(r.is_empty());
    }

    #[tokio::test]
    async fn repeated_unauthorized_is_an_error_not_a_loop() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(api_error(401, "bad", ""))
            .expect(2)
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/api/token"))
            .respond_with(token_ok("A2"))
            .expect(1)
            .mount(&server)
            .await;
        let e = client(&server, true)
            .search("x", SearchKind::Track, 5, 0)
            .await
            .unwrap_err();
        assert_eq!(e, ApiError::Unauthorized);
    }

    #[tokio::test]
    async fn rate_limit_reports_retry_after_and_is_not_retried() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(api_error(429, "slow down", "").insert_header("Retry-After", "7"))
            .expect(1)
            .mount(&server)
            .await;
        let e = client(&server, true)
            .search("x", SearchKind::Track, 5, 0)
            .await
            .unwrap_err();
        assert_eq!(
            e,
            ApiError::RateLimited {
                retry_after_secs: Some(7),
                quota_exceeded: false
            }
        );
    }

    #[tokio::test]
    async fn quota_exceeded_is_distinguished() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(api_error(429, "quota", "QUOTA_EXCEEDED"))
            .mount(&server)
            .await;
        match client(&server, true)
            .search("x", SearchKind::Track, 5, 0)
            .await
            .unwrap_err()
        {
            ApiError::RateLimited { quota_exceeded, .. } => assert!(quota_exceeded),
            e => panic!("{e:?}"),
        }
    }

    #[tokio::test]
    async fn server_error_is_reported() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(503))
            .mount(&server)
            .await;
        assert_eq!(
            client(&server, true)
                .search("x", SearchKind::Track, 5, 0)
                .await
                .unwrap_err(),
            ApiError::Server(503)
        );
    }

    #[tokio::test]
    async fn queue_add_succeeds_with_the_uri_as_a_query_parameter() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/me/player/queue"))
            .and(query_param("uri", "spotify:track:2U"))
            .respond_with(ResponseTemplate::new(204))
            .expect(1)
            .mount(&server)
            .await;
        client(&server, true)
            .add_to_queue("spotify:track:2U")
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn queue_add_rejects_a_bad_uri_before_any_request() {
        let server = MockServer::start().await;
        let c = client(&server, true);
        for bad in [
            "",
            "https://open.spotify.com/track/x",
            "spotify:album:1",
            "spotify:track:",
        ] {
            assert_eq!(
                c.add_to_queue(bad).await.unwrap_err(),
                ApiError::InvalidInput,
                "{bad}"
            );
        }
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn queue_add_without_an_active_device_is_a_specific_error() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(api_error(
                404,
                "Player command failed: No active device found",
                "NO_ACTIVE_DEVICE",
            ))
            .mount(&server)
            .await;
        assert_eq!(
            client(&server, true)
                .add_to_queue("spotify:track:2U")
                .await
                .unwrap_err(),
            ApiError::NoActiveDevice
        );
    }

    #[tokio::test]
    async fn forbidden_carries_the_message_and_is_not_assumed_to_be_non_premium() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(api_error(
                403,
                "Player command failed: Restriction violated",
                "UNKNOWN",
            ))
            .mount(&server)
            .await;
        match client(&server, true)
            .add_to_queue("spotify:track:2U")
            .await
            .unwrap_err()
        {
            ApiError::Forbidden(m) => assert!(m.contains("Restriction")),
            e => panic!("{e:?}"),
        }
    }

    #[tokio::test]
    async fn queue_add_unauthorized_refreshes_and_retries_because_nothing_ran() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/me/player/queue"))
            .and(header("authorization", "Bearer A1"))
            .respond_with(api_error(401, "expired", ""))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/api/token"))
            .respond_with(token_ok("A2"))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/me/player/queue"))
            .and(header("authorization", "Bearer A2"))
            .respond_with(ResponseTemplate::new(204))
            .expect(1)
            .mount(&server)
            .await;
        client(&server, true)
            .add_to_queue("spotify:track:2U")
            .await
            .unwrap();
    }

    fn offline_client(base: String) -> ApiClient<MemoryStore> {
        let store = Arc::new(MemoryStore::default());
        store.save(&tokens("A1")).unwrap();
        let mgr = Arc::new(TokenManager::new(
            store,
            reqwest::Client::new(),
            format!("{base}/api/token"),
            "CID".into(),
            Box::new(|| NOW),
        ));
        ApiClient::new(mgr, reqwest::Client::new(), base)
    }

    #[tokio::test]
    async fn queue_add_connection_refused_is_a_safe_network_error() {
        // A port nothing listens on. Nothing was sent, so a retry is safe.
        let c = offline_client("http://127.0.0.1:1".into());
        assert!(matches!(
            c.add_to_queue("spotify:track:2U").await.unwrap_err(),
            ApiError::Network(_)
        ));
    }

    #[tokio::test]
    async fn queue_add_connection_dropped_after_sending_is_outcome_unknown() {
        use tokio::io::AsyncReadExt;
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        let accepts = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let accepts2 = accepts.clone();
        tokio::spawn(async move {
            loop {
                let (mut s, _) = l.accept().await.unwrap();
                accepts2.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let mut buf = [0u8; 1024];
                let _ = s.read(&mut buf).await; // Read the request, then close without replying.
            }
        });
        let c = offline_client(format!("http://{addr}"));
        assert_eq!(
            c.add_to_queue("spotify:track:2U").await.unwrap_err(),
            ApiError::OutcomeUnknown
        );
        assert_eq!(
            accepts.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "was resent"
        );
    }

    #[tokio::test]
    async fn devices_are_parsed_with_optional_fields() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/me/player/devices"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"devices": [
                {"id": "x", "name": "cueferry-soloist", "type": "Speaker", "is_active": true,
                 "is_restricted": false, "volume_percent": 40},
                {"name": "tv", "type": "TV", "is_active": false, "is_restricted": false,
                 "volume_percent": null}
            ]})))
            .mount(&server)
            .await;
        let d = client(&server, true).devices().await.unwrap();
        assert_eq!(d.len(), 2);
        assert!(d[0].is_active);
        assert_eq!(d[0].volume_percent, Some(40));
        assert_eq!(d[1].volume_percent, None);
    }

    #[tokio::test]
    async fn error_text_never_contains_the_access_token() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(api_error(500, "boom", ""))
            .mount(&server)
            .await;
        let e = client(&server, true)
            .search("x", SearchKind::Track, 5, 0)
            .await
            .unwrap_err();
        assert!(!format!("{e:?} {e}").contains("A1"));
    }

    struct BrokenStore;
    impl TokenStore for BrokenStore {
        fn load(&self) -> Result<Option<Tokens>, crate::store::StoreError> {
            Err(crate::store::StoreError::Unavailable("locked".into()))
        }
        fn save(&self, _: &Tokens) -> Result<(), crate::store::StoreError> {
            Ok(())
        }
        fn clear(&self) -> Result<(), crate::store::StoreError> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn a_broken_keyring_is_distinguished_from_a_network_outage() {
        let server = MockServer::start().await;
        let mgr = Arc::new(TokenManager::new(
            Arc::new(BrokenStore),
            reqwest::Client::new(),
            format!("{}/api/token", server.uri()),
            "CID".into(),
            Box::new(|| NOW),
        ));
        let c = ApiClient::new(mgr, reqwest::Client::new(), server.uri());
        assert_eq!(
            c.devices().await.unwrap_err(),
            ApiError::TokenStoreUnavailable
        );
    }

    // ---- M4: playlists and the library ----

    fn pl_json(id: &str) -> Value {
        json!({"id": id, "name": format!("pl-{id}"), "uri": format!("spotify:playlist:{id}"),
               "public": false, "collaborative": false, "snapshot_id": "SNAP",
               "owner": {"id": "me", "display_name": "Me"}, "items": {"total": 3}})
    }

    #[tokio::test]
    async fn my_playlists_are_parsed_with_clamped_paging() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/me/playlists"))
            .and(query_param("limit", "50"))
            .and(query_param("offset", "5"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "total": 7,
                "items": [pl_json("a"), null, {"id": "legacy", "name": "old", "uri": "spotify:playlist:legacy",
                    "owner": {"id": "x"}, "tracks": {"total": 9}}]
            })))
            .expect(1)
            .mount(&server)
            .await;
        let page = client(&server, true).my_playlists(999, 5).await.unwrap();
        assert_eq!(page.total, 7);
        assert_eq!(page.items.len(), 2, "null is skipped");
        assert_eq!(page.items[0].id, "a");
        assert_eq!(page.items[0].owner_id.as_deref(), Some("me"));
        assert_eq!(page.items[0].total_items, Some(3));
        assert_eq!(page.items[0].snapshot_id.as_deref(), Some("SNAP"));
        assert_eq!(
            page.items[1].total_items,
            Some(9),
            "the old-format tracks.total is read too"
        );
    }

    #[tokio::test]
    async fn playlist_items_prefers_item_and_falls_back_to_the_old_track_field() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/playlists/abc123/items"))
            .and(query_param("limit", "50"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "total": 4,
                "items": [
                    {"item": {"name": "new", "uri": "spotify:track:1", "artists": [{"name": "A"}]}},
                    {"track": {"name": "old", "uri": "spotify:track:2", "artists": []}},
                    {"item": null},
                    {"item": {"name": "ep", "uri": "spotify:episode:3"}}
                ]
            })))
            .mount(&server)
            .await;
        let page = client(&server, true)
            .playlist_items("abc123", 100, 0)
            .await
            .unwrap();
        assert_eq!(page.total, 4);
        let names: Vec<&str> = page.items.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, ["new", "old", "ep"]);
        assert_eq!(page.items[0].detail.as_deref(), Some("A"));
        // Even when items were skipped, keep the original position (relative to offset). It is used to specify reordering.
        let positions: Vec<u32> = page.items.iter().map(|i| i.position).collect();
        assert_eq!(positions, [0, 1, 3]);
    }

    #[tokio::test]
    async fn playlist_items_of_someone_elses_playlist_is_forbidden_with_a_clear_error() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(api_error(403, "Forbidden", ""))
            .mount(&server)
            .await;
        assert!(matches!(
            client(&server, true)
                .playlist_items("abc123", 10, 0)
                .await
                .unwrap_err(),
            ApiError::Forbidden(_)
        ));
    }

    // ---- Operations on other devices (the Web API's player endpoints) ----

    async fn ok_204(server: &MockServer, m: &str, p: &str) -> wiremock::MockGuard {
        Mock::given(method(m))
            .and(path(p))
            .respond_with(ResponseTemplate::new(204))
            .expect(1)
            .mount_as_scoped(server)
            .await
    }

    #[tokio::test]
    async fn player_returns_none_without_an_active_device_and_the_body_otherwise() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/me/player"))
            .respond_with(ResponseTemplate::new(204))
            .up_to_n_times(1)
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/me/player"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"is_playing": true})))
            .mount(&server)
            .await;
        let c = client(&server, true);
        assert_eq!(c.player().await.unwrap(), None);
        assert_eq!(c.player().await.unwrap().unwrap()["is_playing"], true);
    }

    #[tokio::test]
    async fn artist_albums_use_album_and_single_groups_and_parse_artists() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/artists/ART1/albums"))
            .and(query_param("include_groups", "album,single"))
            .and(query_param("limit", "10"))
            .and(query_param("offset", "5"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"total": 42, "items": [
                {"name": "Alb", "uri": "spotify:album:A1", "artists": [{"name": "X"}, {"name": "Y"}]},
                {"uri": "spotify:album:nameless"}
            ]})))
            .mount(&server)
            .await;
        let page = client(&server, true)
            .artist_albums("ART1", 10, 5)
            .await
            .unwrap();
        assert_eq!(page.total, 42);
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].uri, "spotify:album:A1");
        assert_eq!(page.items[0].detail.as_deref(), Some("X, Y"));
    }

    #[tokio::test]
    async fn album_tracks_are_listed_with_their_artists() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/albums/ALB1/tracks"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({"total": 2, "items": [
                    {"name": "one", "uri": "spotify:track:1", "artists": [{"name": "X"}]},
                    {"name": "two", "uri": "spotify:track:2", "artists": []}
                ]})),
            )
            .mount(&server)
            .await;
        let page = client(&server, true)
            .album_tracks("ALB1", 20, 0)
            .await
            .unwrap();
        assert_eq!(page.total, 2);
        assert_eq!(page.items[0].name, "one");
        assert_eq!(page.items[0].detail.as_deref(), Some("X"));
        assert_eq!(page.items[1].detail, None);
    }

    #[tokio::test]
    async fn saved_albums_unwrap_the_album_of_each_entry() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/me/albums"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({"total": 1, "items": [
                    {"added_at": "x", "album": {"name": "Alb", "uri": "spotify:album:A1",
                                                "artists": [{"name": "X"}]}}
                ]})),
            )
            .mount(&server)
            .await;
        let page = client(&server, true).saved_albums(20, 0).await.unwrap();
        assert_eq!(page.items[0].name, "Alb");
        assert_eq!(page.items[0].detail.as_deref(), Some("X"));
    }

    #[tokio::test]
    async fn followed_artists_use_a_cursor() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/me/following"))
            .and(query_param("type", "artist"))
            .and(query_param("limit", "2"))
            .and(query_param("after", "CUR0"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"artists": {
                "total": 9, "cursors": {"after": "CUR2"},
                "items": [{"name": "X", "uri": "spotify:artist:X1"},
                          {"name": "Y", "uri": "spotify:artist:Y1"}]}})))
            .mount(&server)
            .await;
        let page = client(&server, true)
            .followed_artists(2, Some("CUR0"))
            .await
            .unwrap();
        assert_eq!(page.total, 9);
        assert_eq!(page.items.len(), 2);
        assert_eq!(page.after.as_deref(), Some("CUR2"));
        assert_eq!(
            client(&server, true)
                .followed_artists(2, Some("bad cursor!"))
                .await
                .unwrap_err(),
            ApiError::InvalidInput
        );
    }

    #[tokio::test]
    async fn recently_played_unwraps_the_track_of_each_entry() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/me/player/recently-played"))
            .and(query_param("limit", "3"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"items": [
                {"played_at": "t", "track": {"name": "rise", "uri": "spotify:track:2U",
                                             "artists": [{"name": "Origa"}]}},
                {"played_at": "t2", "track": null}
            ]})))
            .mount(&server)
            .await;
        let items = client(&server, true).recently_played(3).await.unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].name, "rise");
        assert_eq!(items[0].detail.as_deref(), Some("Origa"));
    }

    #[test]
    fn a_track_keeps_the_album_it_came_with_and_other_kinds_do_not() {
        let track = json!({"name": "t", "uri": "spotify:track:1", "artists": [],
            "album": {"name": "Al", "uri": "spotify:album:A1"}});
        let it = parse_item(SearchKind::Track, &track).unwrap();
        assert_eq!(
            it.album,
            Some(AlbumRef {
                name: "Al".into(),
                uri: "spotify:album:A1".into()
            })
        );
        // No album (the tracks of an album do not repeat it) or a broken one: none.
        let bare = json!({"name": "t", "uri": "spotify:track:1"});
        assert_eq!(parse_item(SearchKind::Track, &bare).unwrap().album, None);
        let broken = json!({"name": "t", "uri": "spotify:track:1", "album": {"name": "x"}});
        assert_eq!(parse_item(SearchKind::Track, &broken).unwrap().album, None);
        let album = json!({"name": "Al", "uri": "spotify:album:A1", "album": {"name": "n", "uri": "spotify:album:A2"}});
        assert_eq!(parse_item(SearchKind::Album, &album).unwrap().album, None);
        // It is sent over IPC only when there is one.
        let wire = serde_json::to_value(&it).unwrap();
        assert_eq!(wire["album"]["uri"], "spotify:album:A1");
        assert!(
            serde_json::to_value(parse_item(SearchKind::Track, &bare).unwrap())
                .unwrap()
                .get("album")
                .is_none()
        );
    }

    #[tokio::test]
    async fn playlist_entries_keep_the_album_of_each_track() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/playlists/abc123/items"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({"total": 1, "items": [
                    {"item": {"name": "n", "uri": "spotify:track:1", "artists": [],
                              "album": {"name": "Al", "uri": "spotify:album:A1"}}}
                ]})),
            )
            .mount(&server)
            .await;
        let page = client(&server, true)
            .playlist_items("abc123", 50, 0)
            .await
            .unwrap();
        assert_eq!(
            page.items[0].album.as_ref().unwrap().uri,
            "spotify:album:A1"
        );
    }

    #[tokio::test]
    async fn recently_played_merges_the_same_track_played_in_a_row() {
        let server = MockServer::start().await;
        let e = |n: u32| {
            json!({"played_at": "t", "track": {"name": format!("T{n}"),
            "uri": format!("spotify:track:T{n}"), "artists": []}})
        };
        Mock::given(method("GET"))
            .and(path("/me/player/recently-played"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"items": [e(1), e(1), e(1), e(2), e(1), e(1)]})),
            )
            .mount(&server)
            .await;
        let items = client(&server, true).recently_played(10).await.unwrap();
        let uris: Vec<&str> = items.iter().map(|i| i.uri.as_str()).collect();
        // Only neighbours are merged: T1 played again after T2 is a separate entry.
        assert_eq!(
            uris,
            ["spotify:track:T1", "spotify:track:T2", "spotify:track:T1"]
        );
    }

    #[tokio::test]
    async fn recent_albums_dedupe_by_album_newest_first() {
        let server = MockServer::start().await;
        let track = |name: &str, album: serde_json::Value| {
            json!({"played_at": "t", "track": {"name": name, "uri": "spotify:track:x",
                                               "artists": [], "album": album}})
        };
        let a1 = json!({"name": "Album One", "uri": "spotify:album:A1",
                        "artists": [{"name": "Origa"}]});
        let a2 = json!({"name": "Album Two", "uri": "spotify:album:A2", "artists": []});
        Mock::given(method("GET"))
            .and(path("/me/player/recently-played"))
            .and(query_param("limit", "50"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"items": [
                track("a", a1.clone()),
                track("b", a2.clone()),
                track("c", a1.clone()),
                track("d", json!(null)),
                {"played_at": "t", "track": null}
            ]})))
            .mount(&server)
            .await;
        let items = client(&server, true).recent_albums(10).await.unwrap();
        let uris: Vec<&str> = items.iter().map(|i| i.uri.as_str()).collect();
        assert_eq!(uris, ["spotify:album:A1", "spotify:album:A2"]);
        assert_eq!(items[0].name, "Album One");
        assert_eq!(items[0].detail.as_deref(), Some("Origa"));
    }

    #[tokio::test]
    async fn recent_albums_with_limit_zero_returns_one_not_a_surplus() {
        let server = MockServer::start().await;
        let entry = |n: u32| {
            json!({"track": {"name": "t", "uri": "spotify:track:x", "artists": [],
                "album": {"name": format!("A{n}"), "uri": format!("spotify:album:A{n}")}}})
        };
        Mock::given(method("GET"))
            .and(path("/me/player/recently-played"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({"items": [entry(1), entry(2)]})),
            )
            .mount(&server)
            .await;
        // A limit below 1 is treated as 1, like the other list calls.
        assert_eq!(
            client(&server, true).recent_albums(0).await.unwrap().len(),
            1
        );
    }

    #[tokio::test]
    async fn recent_albums_stop_at_the_requested_count() {
        let server = MockServer::start().await;
        let entry = |n: u32| {
            json!({"track": {"name": "t", "uri": "spotify:track:x", "artists": [],
                "album": {"name": format!("A{n}"), "uri": format!("spotify:album:A{n}")}}})
        };
        Mock::given(method("GET"))
            .and(path("/me/player/recently-played"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"items": [entry(1), entry(2), entry(3)]})),
            )
            .mount(&server)
            .await;
        assert_eq!(
            client(&server, true).recent_albums(2).await.unwrap().len(),
            2
        );
    }

    fn top_entry(n: u32) -> serde_json::Value {
        json!({"name": format!("T{n}"), "uri": format!("spotify:track:T{n}"),
               "artists": [{"name": "Origa"}]})
    }

    #[tokio::test]
    async fn top_tracks_send_the_range_and_clamp_the_limit() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/me/top/tracks"))
            .and(query_param("time_range", "short_term"))
            .and(query_param("limit", "50"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "total": 2, "items": [top_entry(1), null, top_entry(2)]})))
            .mount(&server)
            .await;
        let page = client(&server, true)
            .top_tracks("short_term", 999)
            .await
            .unwrap();
        assert_eq!(page.items.len(), 2);
        assert_eq!(page.items[0].detail.as_deref(), Some("Origa"));
    }

    #[tokio::test]
    async fn top_items_reject_an_unknown_range_before_any_request() {
        let server = MockServer::start().await;
        let c = client(&server, true);
        for bad in ["", "all_time", "short_term&limit=1", "../x"] {
            assert_eq!(
                c.top_tracks(bad, 5).await.unwrap_err(),
                ApiError::InvalidInput
            );
            assert_eq!(
                c.top_artists(bad, 5).await.unwrap_err(),
                ApiError::InvalidInput
            );
        }
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn top_artists_are_parsed_as_artists() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/me/top/artists"))
            .and(query_param("time_range", "long_term"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "items": [{"name": "Origa", "uri": "spotify:artist:AR1"}]})))
            .mount(&server)
            .await;
        let page = client(&server, true)
            .top_artists("long_term", 10)
            .await
            .unwrap();
        assert_eq!(page.items[0].uri, "spotify:artist:AR1");
        assert_eq!(page.items[0].detail, None);
    }

    #[tokio::test]
    async fn the_mix_interleaves_recent_and_medium_term_favorites_without_repeats() {
        let server = MockServer::start().await;
        for (range, ids) in [("short_term", [1, 2, 3]), ("medium_term", [2, 4, 5])] {
            Mock::given(method("GET"))
                .and(path("/me/top/tracks"))
                .and(query_param("time_range", range))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                    "items": ids.map(top_entry)})))
                .mount(&server)
                .await;
        }
        let mix = client(&server, true).top_mix(10).await.unwrap();
        let uris: Vec<&str> = mix.tracks.iter().map(|i| i.uri.as_str()).collect();
        assert_eq!(
            uris,
            [
                "spotify:track:T1",
                "spotify:track:T2",
                "spotify:track:T4",
                "spotify:track:T3",
                "spotify:track:T5"
            ]
        );
        assert_eq!(
            client(&server, true).top_mix(2).await.unwrap().tracks.len(),
            2
        );
    }

    #[tokio::test]
    async fn the_mix_also_groups_its_tracks_by_album_in_order_without_extra_requests() {
        let server = MockServer::start().await;
        let entry = |n: u32, album: u32| {
            json!({"name": format!("T{n}"), "uri": format!("spotify:track:T{n}"), "artists": [],
                   "album": {"name": format!("Al{album}"), "uri": format!("spotify:album:A{album}"),
                             "artists": [{"name": "Origa"}]}})
        };
        Mock::given(method("GET"))
            .and(path("/me/top/tracks"))
            .and(query_param("time_range", "short_term"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"items": [entry(1, 7), entry(2, 8), entry(3, 7)]})),
            )
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/me/top/tracks"))
            .and(query_param("time_range", "medium_term"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"items": [
                entry(4, 9), {"name": "no album", "uri": "spotify:track:T5", "artists": []}]})))
            .mount(&server)
            .await;
        let mix = client(&server, true).top_mix(10).await.unwrap();
        let albums: Vec<&str> = mix.albums.iter().map(|a| a.uri.as_str()).collect();
        assert_eq!(
            albums,
            ["spotify:album:A7", "spotify:album:A9", "spotify:album:A8"]
        );
        assert_eq!(mix.albums[0].detail.as_deref(), Some("Origa"));
        // Only the two top-track requests were made.
        assert_eq!(server.received_requests().await.unwrap().len(), 2);
    }

    fn album_track(n: u32, album: u32) -> serde_json::Value {
        json!({"name": format!("T{n}"), "uri": format!("spotify:track:T{n}"), "artists": [],
               "album": {"name": format!("Al{album}"), "uri": format!("spotify:album:A{album}"),
                         "artists": []}})
    }

    async fn mount_top(server: &MockServer, range: &str, items: Vec<serde_json::Value>) {
        Mock::given(method("GET"))
            .and(path("/me/top/tracks"))
            .and(query_param("time_range", range))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"items": items})))
            .mount(server)
            .await;
    }

    #[tokio::test]
    async fn rediscover_keeps_the_long_term_favorites_missing_from_recent_listening() {
        let server = MockServer::start().await;
        mount_top(
            &server,
            "short_term",
            vec![album_track(1, 1), album_track(2, 1)],
        )
        .await;
        mount_top(
            &server,
            "medium_term",
            vec![album_track(2, 1), album_track(3, 2)],
        )
        .await;
        mount_top(
            &server,
            "long_term",
            vec![
                album_track(1, 1),
                album_track(4, 5),
                album_track(3, 2),
                album_track(5, 5),
                album_track(6, 6),
            ],
        )
        .await;
        let r = client(&server, true).top_rediscover(10).await.unwrap();
        let uris: Vec<&str> = r.tracks.iter().map(|t| t.uri.as_str()).collect();
        // Long-term order; T1 and T3 are in recent or medium listening, so they go.
        assert_eq!(
            uris,
            ["spotify:track:T4", "spotify:track:T5", "spotify:track:T6"]
        );
        let albums: Vec<&str> = r.albums.iter().map(|a| a.uri.as_str()).collect();
        assert_eq!(albums, ["spotify:album:A5", "spotify:album:A6"]);
        assert_eq!(server.received_requests().await.unwrap().len(), 3);
        assert_eq!(
            client(&server, true)
                .top_rediscover(2)
                .await
                .unwrap()
                .tracks
                .len(),
            2
        );
    }

    #[tokio::test]
    async fn new_releases_come_from_the_top_artists_newest_first_without_repeats() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/me/top/artists"))
            .and(query_param("time_range", "medium_term"))
            .and(query_param("limit", "2"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"items": [
                {"name": "A", "uri": "spotify:artist:AR1"},
                {"name": "B", "uri": "spotify:artist:AR2"}]})))
            .mount(&server)
            .await;
        let album = |n: &str, date: &str| {
            json!({"name": format!("Al {n}"), "uri": format!("spotify:album:{n}"),
                   "release_date": date, "artists": [{"name": "A"}]})
        };
        for (artist, albums) in [
            (
                "AR1",
                vec![album("x", "2025-03-01"), album("y", "2026-10-02")],
            ),
            ("AR2", vec![album("z", "2026-05"), album("y", "2026-10-02")]),
        ] {
            Mock::given(method("GET"))
                .and(path(format!("/artists/{artist}/albums")))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({"items": albums})))
                .mount(&server)
                .await;
        }
        let items = client(&server, true)
            .new_releases_since(2, 30, "2025-01-01")
            .await
            .unwrap();
        let uris: Vec<&str> = items.iter().map(|i| i.uri.as_str()).collect();
        assert_eq!(
            uris,
            ["spotify:album:y", "spotify:album:z", "spotify:album:x"]
        );
        assert_eq!(items[0].detail.as_deref(), Some("A · 2026-10-02"));
        assert_eq!(server.received_requests().await.unwrap().len(), 3);
        assert_eq!(
            client(&server, true)
                .new_releases_since(2, 2, "2025-01-01")
                .await
                .unwrap()
                .len(),
            2
        );
    }

    #[tokio::test]
    async fn new_releases_drop_old_albums_pad_short_dates_and_survive_one_failing_artist() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/me/top/artists"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"items": [
                {"name": "A", "uri": "spotify:artist:AR1"},
                {"name": "B", "uri": "spotify:artist:AR2"},
                {"name": "C", "uri": "spotify:artist:AR3"}]})))
            .mount(&server)
            .await;
        let album = |n: &str, date: &str| json!({"name": n, "uri": format!("spotify:album:{n}"), "release_date": date, "artists": []});
        Mock::given(method("GET"))
            .and(path("/artists/AR1/albums"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"items": [
                album("old", "2019-05-05"), album("year", "2026"), album("month", "2026-05")]})))
            .mount(&server)
            .await;
        // One artist is rate limited: the others still show.
        Mock::given(method("GET"))
            .and(path("/artists/AR2/albums"))
            .respond_with(ResponseTemplate::new(429).insert_header("retry-after", "3"))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/artists/AR3/albums"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"items": [
                album("day", "2026-05-20")]})))
            .mount(&server)
            .await;
        let items = client(&server, true)
            .new_releases_since(3, 30, "2025-12-06")
            .await
            .unwrap();
        let names: Vec<&str> = items.iter().map(|i| i.name.as_str()).collect();
        // `2026` is read as 2026-01-01, so it comes after May; `old` is before the cutoff.
        assert_eq!(names, ["day", "month", "year"]);
    }

    #[tokio::test]
    async fn new_releases_fail_only_when_every_artist_fails() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/me/top/artists"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"items": [
                {"name": "A", "uri": "spotify:artist:AR1"}]})))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/artists/AR1/albums"))
            .respond_with(ResponseTemplate::new(500))
            .mount(&server)
            .await;
        assert!(
            client(&server, true)
                .new_releases_since(1, 30, "2025-12-06")
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn browse_ids_are_validated_before_any_request() {
        let server = MockServer::start().await;
        let c = client(&server, true);
        for bad in ["", "../me", "a b", "a/b", "spotify:artist:x"] {
            assert_eq!(
                c.artist_albums(bad, 10, 0).await.unwrap_err(),
                ApiError::InvalidInput
            );
            assert_eq!(
                c.album_tracks(bad, 10, 0).await.unwrap_err(),
                ApiError::InvalidInput
            );
        }
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn player_queue_returns_the_body_and_none_without_an_active_device() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/me/player/queue"))
            .respond_with(ResponseTemplate::new(204))
            .up_to_n_times(1)
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/me/player/queue"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"queue": [{"uri": "spotify:track:3X", "name": "bare"}]})),
            )
            .mount(&server)
            .await;
        let c = client(&server, true);
        assert_eq!(c.player_queue().await.unwrap(), None);
        assert_eq!(
            c.player_queue().await.unwrap().unwrap()["queue"][0]["name"],
            "bare"
        );
    }

    #[tokio::test]
    async fn player_controls_use_the_right_endpoints() {
        let server = MockServer::start().await;
        let c = client(&server, true);
        let _g = [
            ok_204(&server, "PUT", "/me/player/play").await,
            ok_204(&server, "PUT", "/me/player/pause").await,
            ok_204(&server, "POST", "/me/player/next").await,
            ok_204(&server, "POST", "/me/player/previous").await,
        ];
        c.player_play(None).await.unwrap();
        c.player_pause().await.unwrap();
        c.player_skip(true).await.unwrap();
        c.player_skip(false).await.unwrap();
    }

    #[tokio::test]
    async fn player_parameters_go_in_the_query() {
        let server = MockServer::start().await;
        for (p, k, v) in [
            ("/me/player/seek", "position_ms", "90000"),
            ("/me/player/volume", "volume_percent", "55"),
            ("/me/player/shuffle", "state", "true"),
            ("/me/player/repeat", "state", "context"),
        ] {
            Mock::given(method("PUT"))
                .and(path(p))
                .and(query_param(k, v))
                .respond_with(ResponseTemplate::new(204))
                .expect(1)
                .mount(&server)
                .await;
        }
        let c = client(&server, true);
        c.player_seek(90_000).await.unwrap();
        c.player_volume(55).await.unwrap();
        c.player_shuffle(true).await.unwrap();
        c.player_repeat("context").await.unwrap();
    }

    #[tokio::test]
    async fn player_play_uris_sends_them_all_in_order_and_validates_first() {
        let server = MockServer::start().await;
        Mock::given(method("PUT"))
            .and(path("/me/player/play"))
            .and(wiremock::matchers::body_json(
                json!({"uris": ["spotify:track:a1", "spotify:track:b2"]}),
            ))
            .respond_with(ResponseTemplate::new(204))
            .expect(1)
            .mount(&server)
            .await;
        let c = client(&server, true);
        c.player_play_uris(&["spotify:track:a1".into(), "spotify:track:b2".into()])
            .await
            .unwrap();
        // Nothing is sent for a bad list: empty, a context, a broken URI, or too many.
        let many: Vec<String> = (0..=MAX_PLAY_URIS)
            .map(|i| format!("spotify:track:t{i}"))
            .collect();
        for bad in [
            vec![],
            vec!["spotify:album:abc".to_string()],
            vec!["spotify:track:ok".to_string(), "x".to_string()],
            many,
        ] {
            assert_eq!(
                c.player_play_uris(&bad).await.unwrap_err(),
                ApiError::InvalidInput
            );
        }
        assert_eq!(server.received_requests().await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn player_play_sends_uris_for_tracks_and_context_uri_for_the_rest() {
        let server = MockServer::start().await;
        Mock::given(method("PUT"))
            .and(path("/me/player/play"))
            .and(wiremock::matchers::body_json(
                json!({"uris": ["spotify:track:2U"]}),
            ))
            .respond_with(ResponseTemplate::new(204))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("PUT"))
            .and(path("/me/player/play"))
            .and(wiremock::matchers::body_json(
                json!({"context_uri": "spotify:album:abc"}),
            ))
            .respond_with(ResponseTemplate::new(204))
            .expect(1)
            .mount(&server)
            .await;
        let c = client(&server, true);
        c.player_play(Some("spotify:track:2U")).await.unwrap();
        c.player_play(Some("spotify:album:abc")).await.unwrap();
    }

    #[tokio::test]
    async fn player_bad_input_never_reaches_spotify() {
        let server = MockServer::start().await; // No mocks mounted: anything that arrives gets a 404
        let c = client(&server, true);
        for bad in [
            "",
            "https://open.spotify.com/track/x",
            "spotify:user:x",
            "spotify:track:a b",
        ] {
            assert!(matches!(
                c.player_play(Some(bad)).await,
                Err(ApiError::InvalidInput)
            ));
        }
        assert!(matches!(
            c.player_volume(101).await,
            Err(ApiError::InvalidInput)
        ));
        assert!(matches!(
            c.player_repeat("sometimes").await,
            Err(ApiError::InvalidInput)
        ));
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn player_without_an_active_device_is_a_specific_error() {
        let server = MockServer::start().await;
        Mock::given(method("PUT"))
            .respond_with(api_error(
                404,
                "Player command failed: No active device found",
                "NO_ACTIVE_DEVICE",
            ))
            .mount(&server)
            .await;
        assert!(matches!(
            client(&server, true).player_pause().await,
            Err(ApiError::NoActiveDevice)
        ));
    }

    #[test]
    fn a_playlist_is_readable_only_when_owned_or_collaborative() {
        assert_eq!(playlist_readable(Some("me"), false, Some("me")), Some(true));
        assert_eq!(playlist_readable(Some("x"), false, Some("me")), Some(false));
        assert_eq!(playlist_readable(Some("x"), true, Some("me")), Some(true));
        // When your own ID is unknown, do not decide for the user (let them try). With collaboration, it is known.
        assert_eq!(playlist_readable(Some("x"), false, None), None);
        assert_eq!(playlist_readable(Some("x"), true, None), Some(true));
        // When the owner is unknown, do not decide either.
        assert_eq!(playlist_readable(None, false, Some("me")), None);
    }

    #[tokio::test]
    async fn the_current_user_id_is_fetched_once_and_cached() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/me"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "me123"})))
            .expect(1)
            .mount(&server)
            .await;
        let c = client(&server, true);
        assert_eq!(c.current_user_id().await.unwrap(), "me123");
        assert_eq!(c.current_user_id().await.unwrap(), "me123");
    }

    #[tokio::test]
    async fn a_failed_user_lookup_is_not_cached() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/me"))
            .respond_with(api_error(500, "boom", ""))
            .up_to_n_times(1)
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/me"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "me123"})))
            .mount(&server)
            .await;
        let c = client(&server, true);
        assert!(c.current_user_id().await.is_err());
        assert_eq!(c.current_user_id().await.unwrap(), "me123");
    }

    #[tokio::test]
    async fn playlist_ids_are_validated_before_any_request() {
        let server = MockServer::start().await;
        let c = client(&server, true);
        for bad in [
            "",
            "../me",
            "a b",
            "spotify:playlist:x",
            "a/b",
            &"x".repeat(80),
        ] {
            assert_eq!(
                c.playlist_items(bad, 10, 0).await.unwrap_err(),
                ApiError::InvalidInput,
                "{bad}"
            );
            assert_eq!(
                c.playlist_add(bad, &["spotify:track:1".into()], None)
                    .await
                    .unwrap_err(),
                ApiError::InvalidInput
            );
        }
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn playlist_add_sends_uris_and_position_and_returns_the_snapshot() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/playlists/abc123/items"))
            .and(wiremock::matchers::body_json(json!({
                "uris": ["spotify:track:1", "spotify:track:2"], "position": 0
            })))
            .respond_with(ResponseTemplate::new(201).set_body_json(json!({"snapshot_id": "S2"})))
            .expect(1)
            .mount(&server)
            .await;
        let snap = client(&server, true)
            .playlist_add(
                "abc123",
                &["spotify:track:1".into(), "spotify:track:2".into()],
                Some(0),
            )
            .await
            .unwrap();
        assert_eq!(snap, "S2");
    }

    #[tokio::test]
    async fn playlist_add_rejects_empty_oversized_and_non_playable_input_without_a_request() {
        let server = MockServer::start().await;
        let c = client(&server, true);
        assert_eq!(
            c.playlist_add("abc", &[], None).await.unwrap_err(),
            ApiError::InvalidInput
        );
        let many: Vec<String> = (0..101).map(|i| format!("spotify:track:{i}")).collect();
        assert_eq!(
            c.playlist_add("abc", &many, None).await.unwrap_err(),
            ApiError::InvalidInput
        );
        assert_eq!(
            c.playlist_add("abc", &["spotify:album:1".into()], None)
                .await
                .unwrap_err(),
            ApiError::InvalidInput
        );
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn playlist_remove_uses_the_items_body_and_the_snapshot() {
        let server = MockServer::start().await;
        Mock::given(method("DELETE"))
            .and(path("/playlists/abc123/items"))
            .and(wiremock::matchers::body_json(json!({
                "items": [{"uri": "spotify:track:1"}], "snapshot_id": "S1"
            })))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"snapshot_id": "S2"})))
            .expect(1)
            .mount(&server)
            .await;
        let snap = client(&server, true)
            .playlist_remove("abc123", &["spotify:track:1".into()], Some("S1"))
            .await
            .unwrap();
        assert_eq!(snap, "S2");
    }

    #[tokio::test]
    async fn playlist_reorder_sends_the_range_fields() {
        let server = MockServer::start().await;
        Mock::given(method("PUT"))
            .and(path("/playlists/abc123/items"))
            .and(wiremock::matchers::body_json(json!({
                "range_start": 2, "insert_before": 0, "range_length": 1, "snapshot_id": "S1"
            })))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"snapshot_id": "S2"})))
            .expect(1)
            .mount(&server)
            .await;
        let snap = client(&server, true)
            .playlist_reorder("abc123", 2, 0, 1, Some("S1"))
            .await
            .unwrap();
        assert_eq!(snap, "S2");
    }

    #[tokio::test]
    async fn create_playlist_always_sends_an_explicit_visibility() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/me/playlists"))
            .and(wiremock::matchers::body_json(json!({
                "name": "mine", "public": false, "description": "d"
            })))
            .respond_with(ResponseTemplate::new(201).set_body_json(pl_json("new1")))
            .expect(1)
            .mount(&server)
            .await;
        let p = client(&server, true)
            .create_playlist("mine", false, Some("d"))
            .await
            .unwrap();
        assert_eq!(p.id, "new1");
        assert_eq!(
            client(&server, true)
                .create_playlist("  ", false, None)
                .await
                .unwrap_err(),
            ApiError::InvalidInput
        );
    }

    #[tokio::test]
    async fn saved_tracks_are_listed() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/me/tracks"))
            .and(query_param("limit", "50"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "total": 2,
                "items": [
                    {"added_at": "x", "track": {"name": "t1", "uri": "spotify:track:1", "artists": [{"name": "A"}]}},
                    {"added_at": "x", "track": null}
                ]
            })))
            .mount(&server)
            .await;
        let page = client(&server, true).saved_tracks(99, 0).await.unwrap();
        assert_eq!(page.total, 2);
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].name, "t1");
    }

    #[tokio::test]
    async fn library_save_remove_and_contains_use_uris_and_respect_the_limit() {
        let server = MockServer::start().await;
        Mock::given(method("PUT"))
            .and(path("/me/library"))
            .and(query_param("uris", "spotify:track:1,spotify:track:2"))
            .respond_with(ResponseTemplate::new(200))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("DELETE"))
            .and(path("/me/library"))
            .and(query_param("uris", "spotify:track:1"))
            .respond_with(ResponseTemplate::new(200))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/me/library/contains"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([true, false])))
            .mount(&server)
            .await;
        let c = client(&server, true);
        c.library_save(&["spotify:track:1".into(), "spotify:track:2".into()])
            .await
            .unwrap();
        c.library_remove(&["spotify:track:1".into()]).await.unwrap();
        assert_eq!(
            c.library_contains(&["spotify:track:1".into(), "spotify:track:2".into()])
                .await
                .unwrap(),
            vec![true, false]
        );
        let many: Vec<String> = (0..41).map(|i| format!("spotify:track:{i}")).collect();
        assert_eq!(
            c.library_save(&many).await.unwrap_err(),
            ApiError::InvalidInput
        );
        assert_eq!(
            c.library_save(&[]).await.unwrap_err(),
            ApiError::InvalidInput
        );
        assert_eq!(
            c.library_remove(&["spotify:artist:1".into()])
                .await
                .unwrap_err(),
            ApiError::InvalidInput
        );
    }

    #[tokio::test]
    async fn search_beyond_the_offset_window_is_rejected_before_any_request() {
        let server = MockServer::start().await;
        let c = client(&server, true);
        assert_eq!(
            c.search("x", SearchKind::Track, 10, 995).await.unwrap_err(),
            ApiError::InvalidInput
        );
        assert_eq!(
            c.search("x", SearchKind::Track, 50, 991).await.unwrap_err(),
            ApiError::InvalidInput,
            "even after clamping to the limit (10), 991 + 10 > 1000"
        );
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn playlist_delete_removes_the_playlist_from_the_library_by_uri() {
        let server = MockServer::start().await;
        Mock::given(method("DELETE"))
            .and(path("/me/library"))
            .and(query_param("uris", "spotify:playlist:abc123"))
            .respond_with(ResponseTemplate::new(200))
            .expect(1)
            .mount(&server)
            .await;
        let c = client(&server, true);
        c.playlist_delete("abc123").await.unwrap();
        for bad in ["", "../x", "a b"] {
            assert_eq!(
                c.playlist_delete(bad).await.unwrap_err(),
                ApiError::InvalidInput
            );
        }
    }
}
