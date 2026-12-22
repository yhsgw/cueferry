//! The Player endpoints: state, playback control, the queue, and devices.

use super::*;

impl<S: TokenStore + Send + Sync + 'static> ApiClient<S> {
    /// The current playback state (`GET /me/player`). `None` if there is no active device (204).
    pub async fn player(&self) -> Result<Option<Value>, ApiError> {
        let url = self.url("me/player", &[])?;
        let reply = self.send(reqwest::Method::GET, url, false).await?;
        Ok((reply.status != 204 && reply.body.is_object()).then_some(reply.body))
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
    /// `device_id`: the device to play on; the active one if absent.
    pub async fn player_play_uris(
        &self,
        device_id: Option<&str>,
        uris: &[String],
    ) -> Result<(), ApiError> {
        if uris.is_empty()
            || uris.len() > MAX_PLAY_URIS
            || !uris.iter().all(|u| valid_playable_uri(u))
        {
            return Err(ApiError::InvalidInput);
        }
        self.play_on(device_id, serde_json::json!({"uris": uris}))
            .await
    }

    /// Play an album or a playlist from the track `first`. `position` (its 0-based row in the whole list) tells apart
    /// a track that is in the list more than once.
    pub async fn player_play_list(
        &self,
        device_id: Option<&str>,
        list: &str,
        first: &str,
        position: Option<u32>,
    ) -> Result<(), ApiError> {
        if !valid_list_uri(list) || !valid_playable_uri(first) {
            return Err(ApiError::InvalidInput);
        }
        let offset = match position {
            Some(n) => serde_json::json!({"position": n}),
            None => serde_json::json!({"uri": first}),
        };
        self.play_on(
            device_id,
            serde_json::json!({"context_uri": list, "offset": offset}),
        )
        .await
    }

    async fn play_on(&self, device_id: Option<&str>, body: Value) -> Result<(), ApiError> {
        let query: Vec<_> = device_id.map(|id| ("device_id", id)).into_iter().collect();
        let url = self.url("me/player/play", &query)?;
        self.send_json(reqwest::Method::PUT, url, &body).await?;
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

    pub async fn devices(&self) -> Result<Vec<Device>, ApiError> {
        let url = self.url("me/player/devices", &[])?;
        let reply = self.send(reqwest::Method::GET, url, false).await?;
        let list = reply.body["devices"]
            .as_array()
            .ok_or_else(|| ApiError::BadResponse(ts!("api-missing-devices").into()))?;
        Ok(list.iter().filter_map(parse_device).collect())
    }
}
