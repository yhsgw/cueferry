//! Request handlers for playlists, the library, browsing and history. All of them use the Web API.

use super::*;

impl<S: TokenStore + Send + Sync + 'static> DaemonHandler<S> {
    pub(super) async fn playlist_list(&self, p: &Value) -> Result<Value, HandlerError> {
        let api = self.api()?;
        let page = api
            .my_playlists(u32_param(p, "limit", 20)?, u32_param(p, "offset", 0)?)
            .await
            .map_err(map_api_error)?;
        // Whether the contents can be fetched (you own or collaborate on it). If your own ID is unknown, null (let the user try).
        let me = api.current_user_id().await.ok();
        let items: Vec<Value> = page
            .items
            .iter()
            .map(|p| {
                let mut v = json!(p);
                v["readable"] = json!(cueferry_core::api::playlist_readable(
                    p.owner_id.as_deref(),
                    p.collaborative,
                    me.as_deref()
                ));
                v
            })
            .collect();
        Ok(json!({"total": page.total, "items": items}))
    }

    pub(super) async fn playlist_items(&self, p: &Value) -> Result<Value, HandlerError> {
        let id = id_param(p, "playlist")?;
        let page = self
            .api()?
            .playlist_items(&id, u32_param(p, "limit", 20)?, u32_param(p, "offset", 0)?)
            .await
            .map_err(|e| match e {
                // A missing permission (scope) is fixed by logging in again. Any other 403 is a Spotify rule
                // (the contents of a playlist you neither own nor collaborate on cannot be fetched).
                ApiError::Forbidden(m) if !m.to_lowercase().contains("scope") => (
                    ErrorCode::ContentUnavailable,
                    t!("daemon-playlist-unavailable", id = id),
                ),
                e => map_api_error(e),
            })?;
        Ok(json!(page))
    }

    pub(super) async fn playlist_add(&self, p: &Value) -> Result<Value, HandlerError> {
        let id = id_param(p, "playlist")?;
        let uris = uris_param(p)?;
        let position = opt_u32(p, "position")?;
        let snap = self
            .api()?
            .playlist_add(&id, &uris, position)
            .await
            .map_err(map_api_error)?;
        Ok(json!({"snapshot_id": snap}))
    }

    pub(super) async fn playlist_remove(&self, p: &Value) -> Result<Value, HandlerError> {
        let id = id_param(p, "playlist")?;
        let uris = uris_param(p)?;
        let snap = self
            .api()?
            .playlist_remove(&id, &uris, opt_str(p, "snapshot_id")?)
            .await
            .map_err(map_api_error)?;
        Ok(json!({"snapshot_id": snap}))
    }

    pub(super) async fn playlist_move(&self, p: &Value) -> Result<Value, HandlerError> {
        let id = id_param(p, "playlist")?;
        let from = opt_u32(p, "from")?.ok_or_else(|| bad(ts!("daemon-arg-from-required")))?;
        let to = opt_u32(p, "to")?.ok_or_else(|| bad(ts!("daemon-arg-to-required")))?;
        let count = u32_param(p, "count", 1)?;
        if count == 0 {
            return Err(bad(ts!("daemon-arg-count")));
        }
        // The user's value is the "position after the move". The API's `insert_before` is a position in the original order,
        // so when moving later, shift it later by the number of items moved (reject a value that overflows).
        let insert_before = if to > from {
            to.checked_add(count)
                .ok_or_else(|| bad(ts!("daemon-arg-to-too-large")))?
        } else {
            to
        };
        let snap = self
            .api()?
            .playlist_reorder(&id, from, insert_before, count, opt_str(p, "snapshot_id")?)
            .await
            .map_err(map_api_error)?;
        Ok(json!({"snapshot_id": snap}))
    }

    pub(super) async fn playlist_delete(&self, p: &Value) -> Result<Value, HandlerError> {
        let id = id_param(p, "playlist")?;
        self.api()?
            .playlist_delete(&id)
            .await
            .map_err(map_api_error)?;
        Ok(json!({}))
    }

    pub(super) async fn playlist_create(&self, p: &Value) -> Result<Value, HandlerError> {
        let name = str_param(p, "name")?;
        // The visibility is required. Do not treat omission as public.
        let public = p["public"]
            .as_bool()
            .ok_or_else(|| bad(ts!("daemon-arg-public-required")))?;
        let created = self
            .api()?
            .create_playlist(name, public, opt_str(p, "description")?)
            .await
            .map_err(map_api_error)?;
        Ok(json!(created))
    }

    pub(super) async fn library_list(&self, p: &Value) -> Result<Value, HandlerError> {
        let page = self
            .api()?
            .saved_tracks(u32_param(p, "limit", 20)?, u32_param(p, "offset", 0)?)
            .await
            .map_err(map_api_error)?;
        Ok(json!(page))
    }

    pub(super) async fn artist_albums(&self, p: &Value) -> Result<Value, HandlerError> {
        let page = self
            .api()?
            .artist_albums(
                &id_param(p, "artist")?,
                u32_param(p, "limit", 20)?,
                u32_param(p, "offset", 0)?,
            )
            .await
            .map_err(map_api_error)?;
        Ok(json!(page))
    }

    pub(super) async fn album_tracks(&self, p: &Value) -> Result<Value, HandlerError> {
        let page = self
            .api()?
            .album_tracks(
                &id_param(p, "album")?,
                u32_param(p, "limit", 20)?,
                u32_param(p, "offset", 0)?,
            )
            .await
            .map_err(map_api_error)?;
        Ok(json!(page))
    }

    pub(super) async fn library_albums(&self, p: &Value) -> Result<Value, HandlerError> {
        let page = self
            .api()?
            .saved_albums(u32_param(p, "limit", 20)?, u32_param(p, "offset", 0)?)
            .await
            .map_err(map_api_error)?;
        Ok(json!(page))
    }

    pub(super) async fn library_artists(&self, p: &Value) -> Result<Value, HandlerError> {
        let after = p["after"].as_str();
        let page = self
            .api()?
            .followed_artists(u32_param(p, "limit", 20)?, after)
            .await
            .map_err(map_api_error)?;
        Ok(json!(page))
    }

    pub(super) async fn history_recent(&self, p: &Value) -> Result<Value, HandlerError> {
        let items = self
            .api()?
            .recently_played(u32_param(p, "limit", 20)?)
            .await
            .map_err(map_api_error)?;
        Ok(json!({"items": items}))
    }

    pub(super) async fn history_albums(&self, p: &Value) -> Result<Value, HandlerError> {
        let items = self
            .api()?
            .recent_albums(u32_param(p, "limit", 20)?)
            .await
            .map_err(map_api_error)?;
        Ok(json!({"items": items}))
    }

    pub(super) async fn top_items(&self, p: &Value, artists: bool) -> Result<Value, HandlerError> {
        let range = p["range"].as_str().unwrap_or("medium_term");
        let limit = u32_param(p, "limit", 20)?;
        let api = self.api()?;
        let page = if artists {
            api.top_artists(range, limit).await
        } else {
            api.top_tracks(range, limit).await
        };
        Ok(json!(page.map_err(map_api_error)?))
    }

    /// The cover of the track that is playing now, as a small RGB image (base64). The URL is read from the merged
    /// playback state, never from the request, so a caller cannot make the daemon fetch anything else. Only the
    /// last cover is kept, and the fetches are one at a time (the lock is held while one runs).
    pub(super) async fn cover_current(&self) -> Result<Value, HandlerError> {
        use base64::Engine as _;
        let url = self
            .hub
            .as_ref()
            .and_then(|h| {
                h.snapshot().2["track"]["cover_url"]
                    .as_str()
                    .map(str::to_string)
            })
            .filter(|u| cueferry_proto::uri::valid_cover_url(u))
            .ok_or_else(|| (ErrorCode::NotFound, ts!("daemon-no-cover").to_string()))?;
        let mut cache = self.cover.lock().await;
        if cache.as_ref().is_none_or(|(u, _)| *u != url) {
            let fetched = match &self.cover_fetch {
                Some(f) => f(url.clone()).await,
                None => cueferry_core::cover::fetch_cover(&url).await,
            };
            let image = fetched.map_err(|e| {
                (
                    ErrorCode::Unavailable,
                    t!("daemon-cover-failed", reason = format!("{e:?}")),
                )
            })?;
            *cache = Some((url.clone(), image));
        }
        let (_, image) = cache
            .as_ref()
            .ok_or_else(|| (ErrorCode::Internal, ts!("daemon-no-cover").to_string()))?;
        Ok(json!({
            "url": url,
            "width": image.width,
            "height": image.height,
            "data": base64::engine::general_purpose::STANDARD.encode(&image.rgb),
        }))
    }

    pub(super) async fn library_save(&self, p: &Value) -> Result<Value, HandlerError> {
        self.api()?
            .library_save(&uris_param(p)?)
            .await
            .map_err(map_api_error)?;
        Ok(json!({}))
    }

    pub(super) async fn library_remove(&self, p: &Value) -> Result<Value, HandlerError> {
        self.api()?
            .library_remove(&uris_param(p)?)
            .await
            .map_err(map_api_error)?;
        Ok(json!({}))
    }

    pub(super) async fn library_contains(&self, p: &Value) -> Result<Value, HandlerError> {
        let saved = self
            .api()?
            .library_contains(&uris_param(p)?)
            .await
            .map_err(map_api_error)?;
        Ok(json!({"saved": saved}))
    }
}
