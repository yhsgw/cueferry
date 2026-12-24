//! Playback operations (`playback.*`, `device.use`): routing to Soloist or another device, and their request handlers.

use super::*;

impl<S: TokenStore + Send + Sync + 'static> DaemonHandler<S> {
    pub(super) async fn playback_play(&self, p: &Value) -> Result<Value, HandlerError> {
        // If `uri` is present, reject it unless it is a string (do not treat a mistake as a resume).
        if p.get("uri").is_some() && !p["uri"].is_string() {
            return Err(bad(ts!("daemon-arg-uri-string")));
        }
        match p["uri"].as_str() {
            Some(uri) => {
                // A track or episode, or a context (album, artist, playlist, show).
                if !cueferry_proto::uri::valid_playable_uri(uri)
                    && !cueferry_proto::uri::valid_context_uri(uri)
                {
                    return Err(bad(ts!("daemon-arg-uri-kind")));
                }
                if self.use_remote().await? {
                    return self.remote_op(Op::Play(Some(uri.to_string()))).await;
                }
                self.backend_cmd("play", json!({"uri": uri})).await?
            }
            None => {
                if self.use_remote().await? {
                    return self.remote_op(Op::Play(None)).await;
                }
                self.backend_cmd("play", json!({})).await?
            }
        }
        Ok(json!({}))
    }

    pub(super) async fn playback_play_tracks(&self, p: &Value) -> Result<Value, HandlerError> {
        let uris = uris_param(p)?;
        if uris.is_empty() || uris.len() > cueferry_proto::PLAY_TRACKS_MAX {
            return Err(bad(&t!(
                "daemon-arg-play-tracks",
                max = cueferry_proto::PLAY_TRACKS_MAX
            )));
        }
        // All of them are checked before anything is played: a list cannot be taken back once it is queued.
        if let Some(index) = uris
            .iter()
            .position(|u| !cueferry_proto::uri::valid_playable_uri(u))
        {
            return Err(bad(&t!("daemon-arg-play-tracks-item", index = index)));
        }
        let position = opt_u32(p, "position")?;
        let list = opt_str(p, "context")?;
        if list.is_some_and(|l| !cueferry_proto::uri::valid_list_uri(l)) {
            return Err(bad(ts!("daemon-arg-play-context")));
        }
        let rows = Rows {
            uris,
            list: list.map(|l| (l.to_string(), position)),
        };
        // One at a time, so a skip or another list never lands between the commands below.
        let _one_at_a_time = self.skip_lock.lock().await;
        // Another device takes the whole list in one call.
        if let Some(player) = self.remote_player().await? {
            // The device that was found playing, even if another one takes over before the call.
            let device = player["device"]["id"].as_str().map(str::to_string);
            return self.remote_op(Op::PlayRows(rows, device)).await;
        }
        if self.play_rows_on_soloist(&rows).await? {
            return Ok(json!({}));
        }
        // Soloist's WebSocket plays one URI: play the first, then queue the rest in order.
        let uris = rows.uris;
        self.backend_cmd("play", json!({"uri": uris[0]})).await?;
        for (i, uri) in uris.iter().enumerate().skip(1) {
            if let Err((code, msg)) = self.backend_cmd("add_to_queue", json!({"uri": uri})).await {
                return Err((
                    code,
                    t!(
                        "daemon-play-partial",
                        msg = msg,
                        done = i,
                        total = uris.len()
                    ),
                ));
            }
        }
        Ok(json!({}))
    }

    /// Have Soloist play a list through the Web API, which can start an album or a playlist at a row and takes several
    /// tracks without queueing them (a queue cannot be cleared). `false`: nothing was played, and Soloist's WebSocket
    /// has to do it. An error is a call that may have run, so the list must not be played a second time.
    async fn play_rows_on_soloist(&self, rows: &Rows) -> Result<bool, HandlerError> {
        /// How long finding Soloist's device ID may hold the playback up.
        const FIND_DEVICE: std::time::Duration = std::time::Duration::from_secs(3);
        let (Some(r), Some(api)) = (&self.remote, &self.api) else {
            return Ok(false);
        };
        if rows.uris.len() == 1 && rows.list.is_none() {
            return Ok(false);
        }
        let was_active = self.soloist_is_active();
        let (_, _, soloist) = r.soloist_hub.snapshot();
        let Some(name) = soloist["device_name"].as_str().filter(|n| !n.is_empty()) else {
            return Ok(false);
        };
        // The ID is read each time: one that is remembered could be another device's by now.
        let Ok(Ok(devices)) = tokio::time::timeout(FIND_DEVICE, api.devices()).await else {
            return Ok(false);
        };
        let mut named = devices.iter().filter(|d| d.name == name);
        let id = match (named.next(), named.next()) {
            (Some(d), None) if !d.is_restricted => d.id.as_deref(),
            _ => None,
        };
        let Some(id) = id else {
            return Ok(false);
        };
        match play_rows(api, Some(id), rows).await {
            Ok(()) => Ok(true),
            // If the target moved to another device meanwhile, Soloist must not start over its WebSocket.
            Err(e) if e.did_not_run() && was_active == self.soloist_is_active() => Ok(false),
            Err(e) => Err(map_api_error(e)),
        }
    }

    pub(super) async fn playback_pause(&self) -> Result<Value, HandlerError> {
        if self.use_remote().await? {
            return self.remote_op(Op::Pause).await;
        }
        self.backend_cmd("pause", json!({})).await?;
        Ok(json!({}))
    }

    pub(super) async fn playback_next(&self) -> Result<Value, HandlerError> {
        // Wait for a running `playback.skip_to`, so the two never interleave.
        let _one_at_a_time = self.skip_lock.lock().await;
        if self.use_remote().await? {
            return self.remote_op(Op::Next).await;
        }
        self.backend_cmd("skip_next", json!({})).await?;
        Ok(json!({}))
    }

    pub(super) async fn playback_prev(&self) -> Result<Value, HandlerError> {
        let _one_at_a_time = self.skip_lock.lock().await;
        if self.use_remote().await? {
            return self.remote_op(Op::Prev).await;
        }
        self.backend_cmd("skip_prev", json!({})).await?;
        Ok(json!({}))
    }

    pub(super) async fn playback_seek(&self, p: &Value) -> Result<Value, HandlerError> {
        let ms = p["position_ms"]
            .as_u64()
            .ok_or_else(|| bad(ts!("daemon-arg-position-required")))?;
        if self.use_remote().await? {
            return self.remote_op(Op::Seek(ms)).await;
        }
        self.backend_cmd("seek", json!({"position_ms": ms})).await?;
        Ok(json!({}))
    }

    pub(super) async fn playback_volume(&self, p: &Value) -> Result<Value, HandlerError> {
        // Either the absolute value (`volume`) or the change (`delta`), exactly one. The change is based on the target device's
        // actual volume at the moment of the operation, not the stale value on screen (to prevent a loud blast right after switching).
        let remote = self.remote_player().await?;
        let v = match (p.get("volume"), p.get("delta")) {
            (Some(_), None) => p["volume"]
                .as_u64()
                .filter(|v| *v <= 100)
                .ok_or_else(|| bad(ts!("daemon-arg-volume-range")))?,
            (None, Some(_)) => {
                let d = p["delta"]
                    .as_i64()
                    .filter(|d| (-100..=100).contains(d))
                    .ok_or_else(|| bad(ts!("daemon-arg-delta-range")))?;
                let base = match &remote {
                    Some(pl) => pl["device"]["volume_percent"].as_u64(),
                    None => self.hub.as_ref().and_then(|h| {
                        let (_, _, st) = h.snapshot();
                        st["volume"].as_u64()
                    }),
                }
                .ok_or_else(|| {
                    (
                        ErrorCode::Unavailable,
                        ts!("daemon-volume-unknown").to_string(),
                    )
                })?;
                (base as i64 + d).clamp(0, 100) as u64
            }
            _ => {
                return Err(bad(ts!("daemon-arg-volume-or-delta")));
            }
        };
        if remote.is_some() {
            return self.remote_op(Op::Volume(v as u8)).await;
        }
        self.backend_cmd("set_volume", json!({"volume": v})).await?;
        Ok(json!({}))
    }

    pub(super) async fn playback_shuffle(&self, p: &Value) -> Result<Value, HandlerError> {
        let on = p["enabled"]
            .as_bool()
            .ok_or_else(|| bad(ts!("daemon-arg-enabled-required")))?;
        if self.use_remote().await? {
            return self.remote_op(Op::Shuffle(on)).await;
        }
        self.backend_cmd("set_shuffle", json!({"enabled": on}))
            .await?;
        Ok(json!({}))
    }

    pub(super) async fn playback_repeat(&self, p: &Value) -> Result<Value, HandlerError> {
        // The backend has two switches (context, track). Make them exclusive and set them in order.
        let (ctx, track) = match p["mode"].as_str() {
            Some("off") => (false, false),
            Some("context") => (true, false),
            Some("track") => (false, true),
            _ => {
                return Err(bad(ts!("daemon-arg-repeat-mode")));
            }
        };
        if self.use_remote().await? {
            let mode = if ctx {
                "context"
            } else if track {
                "track"
            } else {
                "off"
            };
            return self.remote_op(Op::Repeat(mode)).await;
        }
        // Send the one to disable first, so both are never enabled even for a moment.
        let order = if ctx {
            [("set_repeat_track", track), ("set_repeat_context", ctx)]
        } else {
            [("set_repeat_context", ctx), ("set_repeat_track", track)]
        };
        for (i, (cmd, en)) in order.into_iter().enumerate() {
            if let Err((code, msg)) = self.backend_cmd(cmd, json!({"enabled": en})).await {
                // If the second fails, the first has already taken effect. Tell the user it is a partial state.
                let msg = if i > 0 {
                    t!("daemon-repeat-partial", msg = msg)
                } else {
                    msg
                };
                return Err((code, msg));
            }
        }
        Ok(json!({}))
    }

    pub(super) async fn device_use(&self, p: &Value) -> Result<Value, HandlerError> {
        let name = str_param(p, "name")?;
        let api = self.api()?;
        let devices = api.devices().await.map_err(map_api_error)?;
        let named: Vec<_> = devices.iter().filter(|d| d.name == name).collect();
        if named.is_empty() {
            return Err((ErrorCode::NotFound, ts!("daemon-device-not-found").into()));
        }
        // If devices share a name, choose one that can be controlled. If several can be controlled, it is ambiguous, so reject it.
        let usable: Vec<_> = named.iter().filter(|d| !d.is_restricted).collect();
        let d = match usable.as_slice() {
            [] => {
                return Err((ErrorCode::Forbidden, ts!("daemon-device-restricted").into()));
            }
            [one] => **one,
            _ => {
                return Err(bad(ts!("daemon-device-ambiguous")));
            }
        };
        let id =
            d.id.as_deref()
                .ok_or_else(|| (ErrorCode::NotFound, ts!("daemon-device-no-id").into()))?;
        // Like the official app: if something is playing now, keep playing on the new device
        // (Spotify stops the old one). If paused or idle, `play: false` keeps it that way.
        // If the state cannot be read, do not guess: switch without starting sound.
        let was_playing = match api.player().await {
            Ok(Some(st)) => st["is_playing"].as_bool().unwrap_or(false),
            _ => false,
        };
        // A 500 here often means that the device cannot take over what is playing, and it stays until something else
        // is played. "Server error" alone does not tell the user that.
        api.transfer_playback(id, was_playing)
            .await
            .map_err(|e| match e {
                ApiError::Server(500) => (
                    ErrorCode::Unavailable,
                    ts!("daemon-device-switch-failed").into(),
                ),
                e => map_api_error(e),
            })?;
        // The playback target changed. Fetch the screen state again right away.
        if let Some(r) = &self.remote {
            r.handle.refresh();
        }
        Ok(json!({}))
    }

    /// Whether to send the operation to another device (the Web API). If Soloist is active, Soloist (WebSocket).
    /// Only when Soloist is not active and another device is active, the Web API.
    /// When it cannot be decided (for example a network failure), Soloist as before. The exception is a 429: the
    /// target is then unknown because of the quota, and an operation must not be guessed onto Soloist.
    pub(super) async fn use_remote(&self) -> Result<bool, HandlerError> {
        Ok(self.remote_player().await?.is_some())
    }

    /// If another device is active, its playback state (the response of `GET /me/player`).
    pub(super) async fn remote_player(&self) -> Result<Option<Value>, HandlerError> {
        let (Some(r), Some(api)) = (&self.remote, &self.api) else {
            return Ok(None);
        };
        let (_, _, soloist) = r.soloist_hub.snapshot();
        if soloist["is_active"].as_bool() == Some(true) {
            return Ok(None);
        }
        match api.player().await {
            Ok(Some(p)) => {
                let name = p["device"]["name"].as_str();
                // When some device is active and it is not Soloist itself.
                Ok((name.is_some() && name != soloist["device_name"].as_str()).then_some(p))
            }
            Err(e @ ApiError::RateLimited { .. }) => Err(map_api_error(e)),
            _ => Ok(None),
        }
    }

    pub(super) async fn remote_op(&self, op: Op) -> Result<Value, HandlerError> {
        let api = self.api()?;
        // What to keep on screen once Spotify accepts it (the next fetch may still carry the old value).
        let (shuffle, repeat) = match &op {
            Op::Shuffle(on) => (Some(*on), None),
            Op::Repeat(mode) => (None, Some(*mode)),
            _ => (None, None),
        };
        match op {
            Op::Play(uri) => api.player_play(uri.as_deref()).await,
            Op::PlayRows(rows, device) => {
                let id = device.as_deref();
                match play_rows(api, id, &rows).await {
                    // The list cannot be played (it is gone, for example): play its tracks.
                    Err(e) if rows.list.is_some() && e.refused() => {
                        api.player_play_uris(id, &rows.uris).await
                    }
                    r => r,
                }
            }
            Op::Pause => api.player_pause().await,
            Op::Next => api.player_skip(true).await,
            Op::Prev => api.player_skip(false).await,
            Op::Seek(ms) => api.player_seek(ms).await,
            Op::Volume(v) => api.player_volume(v).await,
            Op::Shuffle(on) => api.player_shuffle(on).await,
            Op::Repeat(mode) => api.player_repeat(mode).await,
        }
        .map_err(map_api_error)?;
        // Reflect the result of the operation on screen (fetch again right away).
        if let Some(r) = &self.remote {
            r.handle.note_options(shuffle, repeat);
            r.handle.refresh();
            // Do not return before the screen state shows the change: a `now` right after the command would
            // otherwise read the state from before it. Bounded, so a failing fetch cannot hold the command.
            if (shuffle.is_some() || repeat.is_some())
                && let Some(hub) = &self.hub
            {
                let shown = |st: &Value| {
                    st["control"] == "remote"
                        && shuffle.is_none_or(|on| st["shuffle"].as_bool() == Some(on))
                        && repeat.is_none_or(|m| st["repeat"].as_str() == Some(m))
                };
                let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(2);
                while !shown(&hub.snapshot().2) && tokio::time::Instant::now() < deadline {
                    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                }
            }
        }
        Ok(json!({}))
    }

    /// Play a row of the queue shown on screen: skip forward until it is the one playing (`index + 1` skips, like
    /// the official apps; the rows before it are skipped). Before skipping, the row is checked against the current
    /// queue, so a queue that changed after the screen was drawn never makes it stop on another track.
    pub(super) async fn skip_to(&self, p: &Value) -> Result<Value, HandlerError> {
        let index = p["index"]
            .as_u64()
            .filter(|i| *i < cueferry_proto::SKIP_TO_MAX_ROWS as u64)
            .ok_or_else(|| {
                bad(&t!(
                    "daemon-arg-index",
                    max = cueferry_proto::SKIP_TO_MAX_ROWS as u64 - 1
                ))
            })?;
        let uri = p["uri"]
            .as_str()
            .ok_or_else(|| bad(ts!("daemon-arg-uri-string")))?;
        let hub = self
            .hub
            .as_ref()
            .ok_or_else(|| (ErrorCode::Unavailable, ts!("daemon-skip-no-state").into()))?;
        let _one_at_a_time = self.skip_lock.lock().await;
        // Decide the target once, before looking at the queue, so the row is checked against the queue of the device
        // that receives the skips, and every skip goes to that device.
        let remote = self.use_remote().await?;
        let (_, _, state) = hub.snapshot();
        if !queue_row_is(&state, remote, index as usize, uri) {
            return Err((ErrorCode::NotFound, ts!("daemon-skip-queue-changed").into()));
        }
        let total = index + 1;
        let mut failure = None;
        for done in 0..total {
            let r = if remote {
                self.api()?.player_skip(true).await.map_err(map_api_error)
            } else {
                self.backend_cmd("skip_next", json!({})).await
            };
            if let Err((code, msg)) = r {
                let msg = if done > 0 {
                    t!("daemon-skip-partial", msg = msg, done = done, total = total)
                } else {
                    msg
                };
                failure = Some((code, msg));
                break;
            }
        }
        if remote && let Some(r) = &self.remote {
            r.handle.refresh();
        }
        failure.map_or_else(|| Ok(json!({})), Err)
    }

    /// `queue.add`. While Soloist says it is the target, a track goes over its WebSocket and costs no Web API
    /// request; everything else goes through the Web API. No request is made just to find the target.
    pub(super) async fn queue_add(&self, uri: &str) -> Result<Value, HandlerError> {
        // Soloist takes track URIs only.
        let track =
            uri.starts_with("spotify:track:") && cueferry_proto::uri::valid_playable_uri(uri);
        if track
            && let Some(backend) = &self.backend
            && self.soloist_is_active()
        {
            // Never inside a running `playback.play_tracks`.
            let _one_at_a_time = self.skip_lock.lock().await;
            // The target may have changed while waiting.
            if !self.soloist_is_active() {
                self.api()?.add_to_queue(uri).await.map_err(map_api_error)?;
                self.refresh_remote();
                return Ok(json!({}));
            }
            match backend.command("add_to_queue", json!({"uri": uri})).await {
                Ok(()) => return Ok(json!({})),
                // Nothing was sent, so the Web API cannot add it twice.
                Err(CommandError::NotConnected | CommandError::Busy) => {}
                Err(e) => return Err(map_command_error(e)),
            }
        }
        self.api()?.add_to_queue(uri).await.map_err(map_api_error)?;
        self.refresh_remote();
        Ok(json!({}))
    }

    /// Another device's queue is read only on a track change or a refresh: ask for one so an added row shows.
    pub(super) fn refresh_remote(&self) {
        if let Some(r) = &self.remote {
            r.handle.refresh();
        }
    }

    /// Soloist's own state, not the merged one (where `is_active` can be another device's).
    pub(super) fn soloist_is_active(&self) -> bool {
        let hub = self
            .remote
            .as_ref()
            .map(|r| &r.soloist_hub)
            .or(self.hub.as_ref());
        hub.is_some_and(|h| h.snapshot().2["is_active"].as_bool() == Some(true))
    }

    /// A media key (Now Playing): a Soloist operation only. Unlike `playback.*`, it is never sent to another device, even if
    /// the playback target moved after the key was accepted. Skips wait for a running `playback.skip_to`, and the target
    /// is checked again after that wait.
    pub async fn soloist_media_key(&self, method: &str) -> Result<(), String> {
        let command = match method {
            "playback.play" => "play",
            "playback.pause" => "pause",
            "playback.next" => "skip_next",
            "playback.prev" => "skip_prev",
            _ => return Err(format!("unsupported media key operation: {method}")),
        };
        let _one_at_a_time = match command {
            "skip_next" | "skip_prev" => Some(self.skip_lock.lock().await),
            _ => None,
        };
        if let Some(r) = &self.remote {
            let (_, _, soloist) = r.soloist_hub.snapshot();
            if soloist["is_active"].as_bool() != Some(true) {
                return Err(ts!("daemon-media-key-not-target").to_string());
            }
        }
        self.backend_cmd(command, json!({}))
            .await
            .map_err(|(_, msg)| msg)
    }

    pub(super) async fn backend_cmd(
        &self,
        command: &str,
        params: Value,
    ) -> Result<(), HandlerError> {
        let b = self
            .backend
            .as_ref()
            .ok_or_else(|| (ErrorCode::Unavailable, ts!("daemon-no-backend").into()))?;
        b.command(command, params).await.map_err(map_command_error)
    }
}

/// Play the album or playlist from the row, or the tracks when they are not from one.
async fn play_rows<S: TokenStore + Send + Sync + 'static>(
    api: &ApiClient<S>,
    device_id: Option<&str>,
    rows: &Rows,
) -> Result<(), ApiError> {
    match &rows.list {
        Some((list, position)) => {
            api.player_play_list(device_id, list, &rows.uris[0], *position)
                .await
        }
        None => api.player_play_uris(device_id, &rows.uris).await,
    }
}
