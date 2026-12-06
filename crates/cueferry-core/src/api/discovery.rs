//! Discovery: listening history, top items, mixes and new releases built from several Web API calls.

use super::*;

impl<S: TokenStore + Send + Sync + 'static> ApiClient<S> {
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
}
