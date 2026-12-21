# Design

This document explains how cueferry is built and why. For what it does and how to use it, see `README.md` and the pages in `docs/`. What is described as cueferry's own behavior exists in the code; things that do not exist are listed in [§9](#9-limitations-and-not-implemented). §3 (Soloist) and §5 (Spotify) record external observations, which may be out of date.

cueferry is an unofficial tool. It is not affiliated with, endorsed by, or sponsored by Spotify.

## 1. Goals and non-goals

- Control Spotify playback from a terminal (CLI and TUI) on a Linux machine, including a machine with no desktop session, or on an Apple Silicon Mac (macOS 13 or later, the range Soloist supports).
- Keep all Spotify tokens in one process, and keep the clients small.
- Stay inside Spotify's Development Mode limits: one user, one registered app, the user's own Client ID.
- Non-goals: downloading or recording tracks, multiple users, commercial use, and redistributing Soloist.

## 2. Architecture

```
┌───────────────────┐  Unix socket   ┌──────────────────────────────────┐
│ cueferry          │◄──────────────►│ cueferryd (daemon)               │
│ - TUI             │  JSON-RPC-like │ - sole holder of the tokens      │
│ - subcommands     │  + subscription│ - Web API client                 │
└───────────────────┘                │ - state aggregation and delivery │
                                     │ - supervises Soloist             │
                                     └───────┬───────────────┬──────────┘
                                  WebSocket  │               │ Web API (Player)
                                  (127.0.0.1)▼               ▼
                                     Soloist (child process)  other Connect devices
                                     headless Connect device  (phone, speaker, desktop app)
```

- `cueferryd` is the only holder of tokens. It calls the Web API, aggregates state, supervises Soloist, and pushes state changes to clients.
- `cueferry` is display and input only. It holds no tokens and talks only to `cueferryd`.
- Cargo workspace: `cueferry-proto` (IPC types and client) is used by `cueferry`; `cueferry-core` (auth, Web API client) is used by `cueferryd`; `cueferry` does not depend on `cueferry-core`. `cueferry-core` uses `cueferry-proto` only for the URI rules (`cueferry-proto/src/uri.rs`): the daemon, the Web API client and the TUI all decide with the same functions what a playable, track or context URI is, so the TUI never offers a row that the daemon would refuse. `cueferry-i18n` (display language and the message catalogs) is shared by all of them.

### Active-device model

Spotify Connect plays on one device at a time, and cueferry has to work with devices it does not run. `cueferryd` therefore routes the playback operations (`playback.*`: play, pause, next, previous, seek, volume, shuffle, repeat) by the current target. Everything else (search, device list and switch, playlists, library, browsing) always uses the Web API. `queue.add` sends a track over Soloist's WebSocket while Soloist reports itself active, so it costs no quota; episodes, and every URI while Soloist is not active, go through the Web API (no request is made just to find the target). It falls back to the Web API only when nothing was sent to Soloist.

- **Soloist is the target**: playback commands go over its WebSocket, and state comes from its events.
- **Another device is the target** (a smart speaker, a phone, the official desktop app): playback commands go through the Web API Player endpoints, and state comes from `GET /me/player`.
- Routing is decided at the time of each operation: if Soloist reports itself active, use the WebSocket; otherwise ask `GET /me/player` whether another device is active (one extra request per operation); if that cannot be decided (network failure, no active device), fall back to Soloist. This means that when the request fails while another device is really playing, the command goes to Soloist (`DaemonHandler::use_remote`). The exception is a 429 on that request: the target is then unknown because of the quota, so the command fails with `rate_limited` and nothing is sent to Soloist or to the Web API.
- The two state sources are merged into the one stream that clients read, tagged with the control path (`control`: `soloist` or `remote`). The same content is not sent twice in a row (`remote.rs`).
- `GET /me/player` is polled every 3 seconds while a screen client (the TUI or `watch`) is subscribed and another device is the target; while Soloist is the target (it pushes its own state) the poll is a safety net every 15 seconds, and a change of who is the target (Soloist's `device_changed`) fetches at once (MPRIS alone does not cause polling), and immediately after an operation or a switch. On failure the previous state is kept and the next try waits 10 seconds. After a 429 it waits for `Retry-After` when Spotify gives one (at most an hour), else 60 seconds (`QUOTA_EXCEEDED` has no wait), and a refresh requested in the meantime does not shorten it. The queue of another device is read with `GET /me/player/queue` only when the track changes and right after an operation. All of this counts against the shared quota.
- A device ID is not treated as permanent; devices are selected by name and resolved again each time. `device.use` refuses a name that matches more than one usable device, and a device that Spotify marks as restricted.

### Switching the target

`device.use` (and `Enter` in the TUI's Devices tab) calls `PUT /me/player` (transfer playback). To match the official app it reads `GET /me/player` first and passes `play` to the transfer: playing stays playing on the new device, paused stays paused, and if the state cannot be read it switches without starting sound.

Spotify applies a transfer with a delay, and the Web API can return a stale device list right after one. Soloist announces its own change with a `device_changed` event (`is_active`, `device_name`) about 2 seconds after the switch; without handling it, a paused switch left the display on the old device. The Devices tab reloads the list when the target or `is_active` changes and, while its `*` marker disagrees with the playback state, retries up to 5 times at 1 second intervals (the first reload is 500 ms after the change).

## 3. Playback backend

The Web API does not stream audio; playback means sending commands to a Connect device. cueferry uses **Soloist**, Spotify's official headless Connect client, because it is official, runs without a desktop session, and has a local WebSocket API. The Web Playback SDK was not considered because it needs a browser and DRM. There is no backend abstraction in the code: the Soloist backend (`soloist.rs`) and the Web API Player path (`remote.rs`) are separate modules selected by the routing above.

### How `cueferryd` runs Soloist

- If `CUEFERRY_SOLOIST_BIN` is set, `cueferryd` starts Soloist (that file, or the first executable named `soloist` on `PATH` when the file does not exist; `status` reports the path in `soloist.path`) as a child process with `-n <device name> --ws 127.0.0.1:0 -D <data dir>` and restarts it with exponential backoff when it exits. The device name comes from `CUEFERRY_SOLOIST_NAME` and defaults to `cueferry-soloist`, so it is not confused with the official desktop app. `scripts/install.sh --service` writes `cueferry-<host name>` instead (or the `--name` value, or the name already installed), so that several machines on one network differ. The child's output is discarded, so no account name is kept.
- Soloist picks the WebSocket port; `cueferryd` reads `ws.addr` and `ws.port` from the data directory and connects, retrying if the files are stale.
- Soloist holds an exclusive lock on `.lock` in its data directory. If the lock is held, `cueferryd` assumes another Soloist (started by hand, or left behind by a crashed `cueferryd`) is running, does not start a second one, and uses that one.
- A Soloist build expires 90 days after it was built and exits with code 10. `cueferryd` reads the build time from `soloist --version` (`build <UNIX seconds>`, else the `(YYYYMMDD)` date), reports the expiry in `cueferry doctor`, and warns when 14 days or fewer remain. Exit code 10 is not restarted. Updating is manual.
- Pairing (`soloist -n <name> --pair`) and storing the API key (`soloist setup-api-key`, reading standard input) are done by the user once; see `docs/setup.md`. `cueferryd` does not handle the API key.
- On shutdown the socket is removed first, then the lock is released, so a restarted `cueferryd` is not affected.

### Soloist behavior this design depends on

Observed with Soloist 1.4.0.23 and the public documentation. A later build may differ.

- Commands are `{"type":"command","command":"<name>",...}`. cueferry uses `play` (a track or a context URI), `pause`, `skip_next`, `skip_prev`, `seek`, `set_volume`, `set_shuffle`, `set_repeat_context`, and `set_repeat_track`. It also uses `add_to_queue` (track URIs only) and `get_queue`; Soloist's `activate` and `deactivate` are not used. Replies are `command_result` or `error`. A `command_result` is matched to the pending command by name, and a reply that does not arrive in time closes the connection and reconnects, so a late reply cannot be taken for another command's.
- Right after connecting, `auth_state` and `playback_state` snapshots arrive. Changes arrive as `playback_changed`, `position_sync`, `volume_changed`, `options_changed`, `track_changed`, `queue_changed` (up to 10 upcoming items), and `device_changed`.
- The queue is not sent on connect, and a `queue_changed` broadcast holds at most 10 items, while `playback.skip_to` can choose from 20. So `cueferryd` asks with `get_queue` (`limit` 20) after the first playback state and when a broadcast has exactly 10 items. It does so on a separate short-lived connection: `get_queue` has no `command_result` and an `error` does not name its request, so on the command connection it could fail an unrelated command. A 10-item broadcast applies at once; rows 11-20 of the previous list stay listed without a URI (so they cannot be chosen) until the answer arrives, so the list does not shrink and grow again. If the fetch fails, the 10 rows are all that is shown.
- The WebSocket has no authentication, TLS, or Origin check. It is bound to `127.0.0.1`, and the data directory is created with mode 0700 (Soloist's own default is 775). Any process of the same user can control Soloist; this is an accepted risk for a single-user machine.
- `soloist setup-api-key` (since 1.4.0, listed in the changelog shipped with Soloist) reads the key from standard input and stores it, which keeps it out of the process list. `-k, --api-key` overrides it for one run.
- Audio goes to PipeWire's default output (PulseAudio as a fallback). The stream is named `Spotify`.
- How long a saved pairing stays valid is not documented. If `auth_state` reports `logged_in: false`, the user has to pair again.
- Each user obtains Soloist and must read and accept its terms. This project does not redistribute it and gives no legal advice.

## 4. Authentication and secrets

### OAuth (Authorization Code + PKCE)

- No Client Secret; the user's own Client ID is read from the `CUEFERRY_CLIENT_ID` environment variable if it is set, otherwise from `~/.config/cueferry/client_id.txt`. The Soloist API key is never stored by cueferry; it is passed to `soloist setup-api-key` on standard input.
- The redirect URI is `http://127.0.0.1:8888/callback`, fixed in the code. Spotify requires a loopback IP literal (not `localhost`) for such a redirect URI, and the dashboard did not accept one without a port, so a fixed port is used. The authorization request, the listener, and the token exchange all use exactly this string. If port 8888 is in use, login fails with an error that shows the cause.
- Each attempt generates its own random `state` and `code_verifier` (`S256`). The listener binds to loopback first, then checks path, method, deadline, and `state`; a valid response is consumed once, and the listener is open only during an attempt.
- `cueferry login` opens the authorization URL with `xdg-open` (`open` on macOS, where the exit code is awaited for up to 5 seconds, since `open` can fail after it has started). Only if that fails, it writes the URL to a 0600 file, `cueferry-login-url` in the runtime base directory (`$XDG_RUNTIME_DIR` on Linux, `~/Library/Caches` on macOS), shows the path, and deletes the file when the login ends. Logging in from another machine needs a port forward of 8888 (not specially supported).
- Scopes: `user-read-playback-state`, `user-modify-playback-state`, `user-read-currently-playing`, `user-read-recently-played`, `user-follow-read`, `playlist-read-private`, `playlist-read-collaborative`, `playlist-modify-public`, `playlist-modify-private`, `user-library-read`, `user-library-modify`, `user-top-read`. Adding a scope requires a new login; `cueferry doctor` lists the ones that are missing.

### Tokens

- Stored with the OS keyring (Secret Service on Linux, the Keychain on macOS). On macOS, rebuilding the binary changes its signature, so the system may ask again for permission to use the Keychain. If it is locked or unavailable, cueferry reports that; tokens are never moved to a plaintext file automatically. (The Soloist API key, which Soloist keeps itself, and the temporary login URL file above are plaintext files.)
- Refresh is single-flight per authorization generation: concurrent requests share one refresh, a 401 caused by a stale token is retried once with the new one, and a result is dropped if the generation changed (a logout or re-login happened meanwhile). A rotated refresh token replaces the old one; otherwise the old one is kept. `invalid_grant` for the current generation asks for a new login and is kept distinct from network and storage failures. The refresh runs as its own task, so a caller's timeout cannot lose a rotated token.
- A refresh token lives for 6 months from authorization, and refreshing does not extend it.

### The socket

The Unix socket is created with mode 0600 in a 0700 runtime directory (`$XDG_RUNTIME_DIR/cueferry` on Linux; `~/Library/Caches/cueferry` on macOS, always, and never `$XDG_RUNTIME_DIR`, so that a daemon started by launchd and a CLI started from a shell cannot disagree) whose owner is verified and which must not be a symbolic link, and the peer UID is checked with `peer_cred`. A leftover socket is reclaimed only after taking the single-instance lock.

### Environment variables

`CUEFERRY_SOLOIST_BIN` (enables supervision), `CUEFERRY_SOLOIST_NAME`, and `CUEFERRY_SOLOIST_DATA_DIR` (otherwise `$STATE_DIRECTORY`, then `$XDG_DATA_HOME/soloist`, then `~/.local/share/soloist`) are read by `cueferryd`; `CUEFERRY_SOCKET` by `cueferry`; `CUEFERRY_MPRIS` (`0`, `off`, or `false` disables MPRIS), `CUEFERRY_NOW_PLAYING` (the same values disable Now Playing and the media keys on macOS), `CUEFERRY_LANG`, `CUEFERRY_CONTRAST` (`high` for the high-contrast look of the TUI), and `CUEFERRY_COVER` (`off` turns the cover art off) by their respective components.

### Secrets policy for contributors

1. Never put the Client ID, the Soloist API key, or tokens in the repository, tests, logs, or issues. The Client ID is not a secret for a PKCE client, but it is treated like one.
2. Settings live under `~/.config/cueferry/` or in environment variables, outside the repository. `.gitignore` excludes `.env*`, token files, and data directories.
3. A pre-commit hook (`.githooks/pre-commit`, enabled with `git config core.hooksPath .githooks`) runs `gitleaks` with `.gitleaks.toml`. Run `gitleaks git .` and `gitleaks dir .` by hand to scan everything.
4. Tests use only fake Spotify and fake Soloist servers with dummy values.
5. `Debug` output of tokens is redacted. Login failures show a fixed message and an error code, not text from the server.

### Accepted risks

The authorization URL (it contains the Client ID, `state`, and the PKCE challenge, but no secret) is visible in the arguments of `xdg-open` (`open` on macOS). Soloist's WebSocket is unauthenticated on loopback. Both assume a single-user machine.

## 5. Spotify API constraints

As of 2026-11-30, from Spotify's changelogs (February, March, July 2026), the migration guide, and the quota documentation; the tier names follow the announcement of 2026-12-08. These change often; check the current documentation before relying on them.

- Development Mode, called the Personal tier since 2026-12-08: the app owner needs Premium; up to 5 users (allowlist); the quota is shared per developer account. Exceeding it returns 429 with `reason: QUOTA_EXCEEDED`. cueferry never retries a 429 automatically; it returns `Retry-After` or the quota reason to the caller.
- Search: `limit` is at most 10 (11 returns 400), per kind; `offset + limit` is at most 1000.
- Playlists: `/tracks` is now `/items`. Contents can be read only for playlists you own or collaborate on; others return 403. `/users/{id}/playlists` is removed (use `/me/playlists`). Deleting a playlist is `DELETE /me/library` with its URI.
- Library: save, remove, and check use `/me/library` by URI (at most 40 per call).
- Endpoints that fetch several IDs at once were removed; fetch one at a time. Some fields (`popularity`, `available_markets`, `product` in `GET /me`, and others) were removed, so the client treats every field as possibly missing, and tests include responses with missing fields.
- Player endpoints (play, pause, seek, volume, shuffle, repeat, transfer, queue add and view) remain. There is no endpoint to remove or reorder queue items, and none to choose the audio quality.
- Spotify does not guarantee the execution order of several Player calls made in quick succession.
- A 403 is not assumed to mean "not Premium". When reading a playlist's items, a 403 that does not mention `scope` is reported as `content_unavailable` (exit code 77, for example someone else's playlist). Elsewhere a 403 is `forbidden` (73), and a missing scope asks for a new login. Other causes are the allowlist and permissions on the resource.
- Personalization: Spotify's own mixes (Daily Mix and the like), recommendations, featured playlists, and related artists are not available to apps in Development Mode (the November 2024 announcement; the February 2026 guide lists none of them as available), and the items of a playlist you neither own nor collaborate on cannot be read. Browse categories, new releases, and an artist's top tracks were removed in February 2026. What remains, and what the Home and Library lists are built from: `GET /me/top/{tracks,artists}` (`user-top-read`; `short_term`, `medium_term`, `long_term`, at most 50), `GET /me/player/recently-played` (at most 50), `GET /artists/{id}/albums`, and the album that comes with every track in a response.
- Unconfirmed: whether each state-reading endpoint needs Premium, and the behavior of writes by playlist collaborators.

The Web API client is our own and thin, because the surface used is small and we want direct control over missing fields and error mapping. Responses are parsed leniently (null items skipped), and IDs, URIs, and counts are validated before anything is sent.

### Spotify's Developer Terms and Policy

Read on 2026-12-12: the Developer Terms last updated 2026-12-08 and the Developer Policy effective 2027-01-07 (both apply to existing developers from 2027-01-07), compared with the versions of 15 May 2025 (Terms version 10); the Soloist page. Clause numbers are the ones in those documents. This is a reading, not legal advice, and the documents change.

- **Name**: Policy VI.2 says a name should not begin with "Spot" or be confusing in sound or spelling to Spotify; Terms VII.1.3 and IV.2.3.2 forbid Spotify marks in a name or domain. "cueferry" has none. The design guidelines allow "for Spotify" as wording, so descriptions say "for Spotify", not "Spotify client" or "Spotify CLI".
- **Streaming**: controlling a background Spotify application through the platform is "Streaming" (Terms II.14), which is Premium only (Policy IV.1) and personal and non-commercial (Terms III.1.1, Policy IV.2).
- **Soloist**: the Soloist page allows an app or script to control it over its WebSocket API or `soloist ctl`, forbids redistributing it, and requires each user to generate their own API key.
- **Caching and storing**: Terms IV.3 allows only temporary caching of metadata and cover art, and temporary storage of other Spotify Content only as long as it is essential. cueferry keeps lists in memory only, and the cover art is one image, in memory, in the daemon and the TUI, never on disk.
- **AI-assisted development tools (Terms IV.4, new)**: documentation, sample materials and APIs may be given to such a tool; other Spotify Content may not (names, URIs, playlists, history, account data). So the output of cueferry against a real account is not given to one; tests and examples use made-up data. What is given must not be retained or used for training by the tool's provider.
- **Agents and control methods (Policy III, new wording)**: no AI agent or assistant, and no app that lets a user control Spotify by voice, eyes, haptics, gestures or biological output. cueferry is operated by keyboard, commands and media keys and has no AI or voice feature; this reading is that the clause does not cover it, which the text does not say. cueferry adds no integration meant for AI agents.
- **Attribution (Policy II.4, II.5)**: Spotify content must be attributed with the Spotify marks and linked back; playback must show the cover art, the metadata and the attribution (II.5 now names the attribution). A terminal cannot show the logo and the guidelines do not cover terminals, so this is a known gap (see `docs/terms-and-secrets.md`). The TUI writes the word `Spotify` on the title row whenever it shows a track, and `O` opens the track's page: a text attribution and a link, not the mark. Where no cover is drawn (a terminal without Kitty graphics, tmux, a small window) the cover art is missing, and the CLI playback commands show nothing.
- **Content classifications (Policy II.4, new)**: show age and content classifications where local law requires it. cueferry shows none, including the explicit flag.
- **Visual differentiation (Policy VI, new)**: the look must not be mistaken for Spotify's. The TUI uses the terminal's own colors with a cyan accent and no Spotify typeface or logo.
- **End user agreement and privacy policy (Terms V.11, V.12)**: written for developers who distribute an app to end users. Here each user registers their own app, and no app with embedded credentials is distributed, so these are read as not applying. `docs/terms-and-secrets.md` says what is stored and that nothing leaves the machine except calls to Spotify.

## 6. IPC contract

- Transport: newline-delimited JSON-RPC-like messages over the Unix socket, with a protocol version, a request ID, error codes that double as exit codes (`ErrorCode` in `cueferry-proto`), a frame limit (64 KiB), and a deadline for each request (30 seconds by default). A request larger than the limit gets a `frame_too_large` error and the connection is closed; a response larger than the limit is replaced by an `internal` error, and an oversized subscription event is skipped.
- Subscription: `subscribe` returns a snapshot, `cueferryd`'s start generation, and a sequence number, all fixed under one lock, then delivers updates with increasing sequence numbers. Each subscriber has a bounded queue; a subscriber that overflows is told `resync_required`, and one that does not read is disconnected after a write deadline. On a gap, an overflow, a generation change, or a reconnect, the client fetches a fresh snapshot.
- Mutating operations: if the connection drops after a request was sent, the client reports "outcome unknown" (exit code 71) and never resends. A failure before sending is safe to retry and is reported as such. Reads are retried once. A mutating call that hits the request deadline (`deadline_exceeded`, 68) does not prove the operation did not happen either.
- Every request carries an optional `lang` (a language code such as `ja` or `en`; an unknown code means English); `cueferryd` uses it only while handling that request, so errors come back in the caller's language. Requests without it still work.
- `playback.volume` takes either an absolute `volume` or a `delta` (not both). The TUI's `+` and `-` send `delta`, based on the real volume of the target device at that moment (from `GET /me/player`, or Soloist's state); if that is unknown the request is refused. An absolute "screen volume plus 5" was loud right after a switch, because the screen still showed Soloist's 100.
- Lists for the Home tab and the Library tab. `history.albums` (the albums of the recent history, each once, newest first), `top.tracks`, and `top.artists` (the TUI's Library `t`). A track in an answer carries its `album` (name and URI) when the response had it; it is left out otherwise. `history.recent` lists a track played several times in a row once (only neighbours are merged).
- `cover.current` returns the cover of the playing track as `{url, width, height, data}` (`data` is base64 RGB, at most 96 px on a side). It takes no parameters: the daemon reads the URL from its own state (`track.cover_url`, present for the playing track only and left out when there is none), so a caller cannot choose what is fetched. `NotFound` when there is no cover, `Unavailable` when it cannot be fetched.
- `playback.play_tracks` takes 1 to 50 track or episode URIs. Another device gets them in one `PUT /me/player/play` with `uris`. Soloist's `play` accepts one URI (its error text says it needs "a valid playable Spotify URI"), so for Soloist `cueferryd` plays the first and sends `add_to_queue` (a WebSocket command, so no Web API quota) for each of the rest, one at a time and under the same lock as `playback.skip_to`; the first failure stops it and the error says how many were queued. Nothing can be removed from a queue, so tracks that were queued by hand play first.
- MPRIS (`mpris.rs`, bus name `org.mpris.MediaPlayer2.cueferry`, off with `CUEFERRY_MPRIS=0`) reads the same subscription and sends operations to the same handler as IPC. `Stop` is treated as pause. `Position` is interpolated on each read and `Seeked` is emitted only when the position deviates from the prediction by more than 2 seconds. Do not enable zbus's `tokio` feature: the keyring dependency uses `zbus::blocking`, which panics inside the tokio runtime when the features are unified; D-Bus runs on async-io and is bridged into tokio (a test guards this).
- Now Playing and media keys (macOS: `nowplaying.rs` for the logic on every OS, `nowplaying_macos.rs` for the system calls). The system's display and remote commands must be used from the main thread's run loop, so on macOS `main` runs that loop and the daemon runs on its own thread; the daemon's end is handed back with `finish`, which clears the display, releases the keys and exits on the main thread. It reads Soloist's own state (`soloist_hub`), not the screens' hub, so it adds no Web API polling. Something is shown, and keys are accepted, only while this Mac's Soloist is connected, logged in and the playback target. A key handler only queues a press (8 at most; one older than 3 seconds is dropped) and returns at once. Keys use `soloist_media_key`, a Soloist-only path that checks the target again after waiting for a running skip and is never sent to another device. The position is shown with a rate of 1.0 only while really playing (0.0 while buffering or paused). Artwork is not shown.

## 7. Client behavior

- **TUI**: a player area (no frame; 4, 3 or 2 lines by the height of the terminal) and five tabs (Search, Queue, Library, Devices, Home), updated by subscription; when the connection drops the display says it is stale. Keys can be rebound in `~/.config/cueferry/keys.conf` (a mistake is shown and the defaults are used; the tab numbers, `?`, `j`, `k`, `P`, and `=` are fixed); the language can be switched with `L`.
- **Opened lists**: a playlist, an album, an artist's albums, saved albums, the history, and your top artists open *inside the tab they were opened from*, over that tab's own content, not in the Search tab. Each of the Search, Library, and Home tabs keeps a stack of lists (`Stack` in `tui/app.rs`); `Esc` closes the newest and puts the cursor back; leaving a tab and coming back finds its lists and its cursor as they were; the key of the tab you are on closes its lists; a new search closes the Search tab's lists. An answer is shown in the tab it was asked for even if the user moved on, and a request that was cancelled (`Esc`, the tab key) or replaced is dropped by its token. Search stays only a search, so its row of kinds never means anything else. In a list, `Enter` plays a row, `a` queues a track, `o` opens an album, an artist, a playlist, or the album of a track, and `P` plays from the selected row to the end (`playback.play_tracks`).
- **Home** (tab 1, the tab the TUI starts on; only the recent-history request is made at start): the albums of the recent history, newest first. `Enter` plays an album and `o` opens its tracks. The Home tab is fetched again only when it is more than a minute old, or with `1` after a failure. Your top artists are not on Home: they are the Library tab's `t`, asked for on each press and not cached.
- **Cover art**: the daemon puts `cover_url` in the state of the track that is playing (not the queue): Soloist's `visual_identity.cover` (large, default, xlarge, small, in that order) or, for another device, the smallest `album.images` entry of 250 px or more. Only `https://i.scdn.co/image/<id>` is ever accepted. `cover.current` fetches it for the TUI: the URL comes from the daemon's own state and never from the request, the HTTP client has no token, no redirects, a 5 second timeout and a 512 KiB streamed cap, the JPEG's claimed size is checked (at most 2000 px) before it is decoded, and the picture is scaled to at most 96 px so that the reply (about 37 KiB of base64) fits one IPC frame. The last cover is kept in memory and nothing is written to disk. The TUI places it with Kitty graphics (a=T, RGB, chunks of 4096 characters) at the top left after a frame is drawn, only when the cover, its terminal size or a resize changed, and deletes it by id when it is gone or on quit. It is not used in tmux or screen, with `CUEFERRY_COVER=off`, below 60 x 18 cells, over the language picker or the setup guide.
- **Setup guide**: `diagnosis.rs` decides the one thing that blocks playback from `system.status` and the local settings, in dependency order (the daemon down, no Client ID, not logged in, an unreadable login state, missing permissions, an expired Soloist, a crashed Soloist, Soloist not connected); `cueferry doctor` uses the same predicate for its exit code. The TUI asks only while it is disconnected or Soloist is not connected, at most every 5 seconds and one request at a time, and the answer replaces the player's two text lines.
- **Launcher and key hints**: the key hints at the bottom and the launcher (`?`) are made from one table, `actions()` in `tui/actions.rs`. The launcher lists what the current tab or list can do, filters as you type, and runs the *default* key of an action, bypassing the user's rebinding, so a rebound key can never make a row run another action; it hides a row that would do nothing for the selected row (for example `o` on a track without an album). The hints are one row. On a narrow screen they drop from the end by priority, with `q` and `?` first; if even those two do not fit with their words, the keys alone are shown. The transport keys, `f`/`F`, `c`/`C` and `L` are in the launcher only.
- **Search**: incremental (400 ms after typing stops, the same input is not sent twice, Enter retries after a failure), with kind tabs. One request returns at most 10 results per kind, so paging is per kind. A response that arrives after the input changed is discarded by a token.
- **Playlists**: the ones you own or collaborate on can be read and edited (edits are synchronized by `snapshot_id` and a re-fetch); others are marked `[play only]` and are played by URI. Reordering takes the position after the move and converts it to the API's `insert_before`. Each item keeps its original `position`, so position-based edits do not drift when items were skipped.
- **Favorites and playlist adds**: the current state of a track comes from `library.contains`, asked once per track, and an answer for another track is never used. The playlist chooser lists only playlists you can write to.
- **Scripting**: `--json`, `--format` templates, `watch` (one JSON object per line), and exit codes by error kind. Deletes need `--yes`; creating a playlist requires an explicit public or private choice.
- **Output safety**: names that other users can set (playlists, tracks) are printed with control characters replaced by spaces, so escape sequences and newlines cannot reach the terminal or split a line. `web_url` accepts only an ASCII alphanumeric ID of at most 40 characters.
- **Language**: every message is a key in a per-language Fluent catalog (`crates/cueferry-i18n/locales/<code>/cueferry.ftl`, embedded in the binary); English is the reference and the fallback for any key a language lacks, so a language can be added without touching Rust code. The order of precedence is in `docs/configuration.md`. The login listener's failure reasons and `cueferryd`'s logs use the daemon's own language.

## 8. Testing

Tests are written first, and build, tests, and lint (`cargo clippy -- -D warnings`, `cargo fmt`) must pass. No test touches a real account.

1. Unit: PKCE, `state` checks, token generations, parsing, IPC encoding.
2. Fake Spotify server: 401, 204, 429 (plain and `QUOTA_EXCEEDED`), `invalid_grant`, 403, dropped connections, missing fields.
3. OAuth: `state` mismatch, a second callback, expiry.
4. Fake Soloist (WebSocket): events, `command_result`, `error`, disconnects, reading `ws.port`.
5. Integration over real sockets: concurrent refreshes collapse into one, a stale refresh does not overwrite a re-login, recovery after a restart, a gap, or a slow subscriber, and no double send after a lost response.
6. TUI: ratatui's `TestBackend`, and key-handling tests that need no terminal. The key hints and the launcher were reorganized into one table after a before-and-after comparison of both for 13 states (tab, list open or not, mode) showed no difference; the table's own tests check that launcher keys are unique, that a hint without a launcher row is one of the bar-only keys, and that the row starts with `q` and `?` (and the keys alone survive a very narrow screen). `playback.play_tracks` is tested over a real socket against a fake Soloist that records the commands (the order, a failure partway, bad lists); the other-device path is tested against a fake Spotify (one request with every URI in order, nothing queued one by one, a bad list refused before anything is sent, Spotify's refusal reported with its kind, and no Web API request while Soloist is the target).
7. Scripts: `scripts/test-install.sh` and `scripts/test-uninstall.sh` with fake `cargo`, `systemctl`, `launchctl`, `uname`, `hostname`, `scutil`, `soloist`, and `cueferry`, so both the Linux and the macOS branches run on either OS (the CI job `test-macos` runs them under bash 3.2).
7a. OS differences (runtime directory, socket length, data directory, the commands the setup guide names) are decided by pure functions that take the OS and the environment (`cueferry-proto/src/paths.rs`), so the macOS side is tested on Linux. What the system itself does on macOS (Keychain, launchd, Now Playing, the media keys) is checked by hand on a Mac (`docs/macos-testing.md`).
8. Manual (not in CI): a checklist against a real account, including anything that writes (use a temporary playlist).
## 9. Limitations and not implemented

- **Queue**: no removal or reordering (no API). Queue add takes track and episode URIs only. The queue of another device is read-only. An entry that comes without a name keeps its row (shown as an unknown title), so row numbers match the real queue; a row without a URI cannot be chosen.
- **Playing a queue row** (`playback.skip_to`, the TUI's `Enter` on the Queue tab): there is no API to play a queue item directly, and playing its URI would drop the context and play a queued track twice, so `cueferryd` sends `index + 1` skips (Soloist `skip_next`, or `POST /me/player/next` on another device; the target is decided once). The rows before the chosen one are skipped. The caller sends the expected URI of the row, and `cueferryd` compares it with the current queue under a lock before skipping anything; a mismatch is `not_found` and nothing is sent. `index` is limited to 0-19 because every skip is a Web API call on another device. The first failed skip stops the sequence and the error says how many were done; nothing is retried. `playback.next` and `playback.prev` wait for a running sequence, so they never interleave with it. On another device, success means Spotify accepted every skip call; it does not confirm that the device advanced, so the screen shows the real result after the next refresh. The queue check also requires the state's control target (`soloist` or `remote`) to be the one that receives the skips.
- **Playing a list** (`P`, `playback.play_tracks`): at most 50 tracks. On Soloist the first track plays and the rest are queued after whatever was queued by hand (a queue cannot be cleared). The queue is not checked afterwards, and rows that are not tracks are left out silently.
- **Cover art**: Kitty graphics only (kitty, WezTerm, Ghostty), not in tmux or screen, and not below 60 x 18 cells; other terminals (VTE-based ones, for example) show no cover. The picture is at most 96 px, so it is soft in a large cell grid. Only the last cover is kept, and a failed fetch is not retried for the same track.
- **Home**: a track's album is shown only where the response carried it (not in the tracks of an album).
- **Large results**: a result larger than the 64 KiB IPC frame (for example a very large playlist page) fails with an error instead of being split.
- **Audio quality**: cannot be chosen or displayed. Neither Soloist's WebSocket and command line nor the Web API has a setting.
- **Soloist expires every 90 days** and must be replaced by hand.
- **No other backend**: a librespot-based backend is not implemented and not planned.
- **Login**: fixed port 8888, no pasting a callback URL, and the refresh token's 6-month expiry is not shown; `cueferry status` only reports whether you are logged in.
- **Switching** does not wait for the transfer to take effect; the Devices tab compensates by reloading.
- **Platform**: Linux with a Secret Service keyring and PipeWire (or PulseAudio), or an Apple Silicon Mac with macOS 13 or later (Soloist's range; the Keychain, Core Audio). Intel Macs and Windows are not supported. A socket path longer than the OS allows (103 bytes on macOS, 107 on Linux) is reported at start. On macOS the media keys work only while this Mac's Soloist is the target (above), and the daemon runs as a LaunchAgent (`KeepAlive` only on failure; `kickstart` does not re-read a changed plist, so a change needs `bootout` and `bootstrap`).
- **Daemon**: requests on one connection are handled one at a time (the CLI sends one at a time). Stopping `cueferryd` with SIGKILL leaves Soloist running with a stale `ws.port`; the next start refreshes it. The systemd unit does not use sandboxing options such as `ProtectSystem`, because where AppArmor restricts unprivileged user namespaces (the default on recent Ubuntu) they make the service fail with `218/CAPABILITIES`.
