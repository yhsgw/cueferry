//! Discovery: listening history and top items.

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
}
