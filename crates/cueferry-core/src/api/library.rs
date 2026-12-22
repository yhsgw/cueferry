//! Playlists and the user's library (saved tracks).

use super::*;

impl<S: TokenStore + Send + Sync + 'static> ApiClient<S> {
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
                    artist: it.artist,
                    duration_ms: it.duration_ms,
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
}
