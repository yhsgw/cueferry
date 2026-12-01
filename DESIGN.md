# Design

Language: Rust. See `README.md` for the purpose, scope, and usage.

## 0. Assumptions

- Headless playback on Linux is required. The same machine is also used as a Spotify Connect target.
- The official desktop client is used on the same machine at the same time.
- A Spotify developer dashboard app is registered. The redirect URI is `http://127.0.0.1:8888/callback` (the dashboard rejected a registration without a port).
- A Soloist API key has been generated.
- Personal use only (Development Mode). No public distribution of Soloist.

## 1. Architecture

```
┌─────────────┐  Unix socket   ┌───────────────────────────────────┐
│ headspot (CLI)   │◄──────────────►│ headspotd (daemon)                     │
│ - TUI       │ JSON-RPC +     │ - auth / token management (sole   │
│ - subcommands│ subscription  │   holder)                         │
└─────────────┘                │ - Web API client                  │
                               │ - state aggregation and delivery  │
                               │ - PlaybackBackend (several)       │
                               └───────┬───────────────┬───────────┘
                          WebSocket    │               │ Web API (Player)
                       (127.0.0.1)     ▼               ▼
                              Soloist (child process)  official desktop, etc.
                              Connect device           (other Connect devices)
```

- `headspotd`: the only token holder. It makes Web API calls, controls the rate, aggregates state, starts and supervises backends, and delivers events.
- `headspot`: display and input only. It holds no tokens and talks only to `headspotd`.
- Cargo workspace and dependency direction: `headspot-proto` (IPC types only) ← `headspot`. `headspot-core` (auth, API client, backends) ← `headspotd`. `headspot` does not depend on `headspot-core`.

### Active-device model

In Connect, only one device plays at a time. Because Soloist and the official desktop coexist, `headspotd` tracks the "active device".
- When Soloist is active: control it over WebSocket and get state from its events.
- When another device (such as the official desktop) is active: control it through the Web API Player and get state by polling.
- Switching the playback target uses the Web API transfer playback (`headspot device use <name>`).
- State distinguishes "no device", "no active device (204)", "cannot be controlled", and "volume unsupported". A device ID is not treated as a permanent identifier; it is resolved again by name.

## 2. Language and libraries (Rust)

- tokio, reqwest (rustls), serde / serde_json. The TUI uses ratatui + crossterm. CLI arguments use clap (including completions). The WebSocket client is tokio-tungstenite.
- The Web API client is a thin one of our own. rspotify is not used because it is in maintenance mode. The surface we call is narrow, and writing it ourselves lets us manage the Development Mode response differences (missing fields) and error handling directly.
- Tokens are stored with keyring (Secret Service). Synchronous I/O is kept off tokio's worker threads.

## 3. Authentication (OAuth Authorization Code + PKCE)

- The redirect URI is fixed to `http://127.0.0.1:8888/callback`. The authorization request, the listener, and the token exchange all use exactly the registered string. `localhost` is not allowed. The port can be changed in the settings, but it must match the dashboard registration. If 8888 is in use, exit with an error that shows the cause. Dynamic ports are unverified and not used.
- Each authorization attempt generates its own cryptographically random `state` and `code_verifier`, and uses `S256`.
- Callback acceptance: bind to the loopback first, then verify the path, method, deadline, and `state`. A valid response is consumed once. The attempt ends on success, denial, or expiry. The listener is open only during an authorization attempt.
- Headless: SSH port forwarding is assumed first. Pasting the URL by hand is also supported, and the `state` tied to the attempt is verified in that case too. The URL is taken from terminal input and never appears in argv, history, or logs.
- Scopes: user-read-playback-state, user-modify-playback-state, user-read-currently-playing, user-read-recently-played, playlist-read-private, playlist-read-collaborative, playlist-modify-public, playlist-modify-private, user-library-read, user-library-modify. Keep them minimal by checking against the official scope list.
- Refresh: collapse to one refresh per authorization generation; concurrent requests share the result. A stale 401 is retried once with the new token, if there is one. The generation is checked again when persisting, so an old result is not written back after a logout or re-authorization. If the response has a new refresh token, replace the old one; otherwise keep the existing value. `invalid_grant` (current generation) prompts a new login and is kept distinct from network or storage failures.
- A refresh token lives for 6 months from authorization and refreshing does not extend it (official). `headspot status` shows an approximate expiry.
- Storage: Secret Service first. On a lock or a transient failure, do not move to a plaintext file automatically. File storage is enabled only by explicit setting. The file lives in a 0700 directory outside the repository, is created with 0600, rejects symbolic links, and is replaced atomically.
- Socket: created in a 0700 runtime directory whose owner UID is verified, and the peer UID is checked with `peer_cred`.

### Policy: never commit secrets

1. Never put the Client ID, the Soloist API key, access tokens, or refresh tokens in the repository.
2. Settings are read from files under `~/.config/headspot/` or from environment variables. The repository holds only an example file with empty values.
3. `.gitignore` excludes settings files, `.env*`, token files, and data directories.
4. A secret scan (gitleaks) runs in the pre-commit hook, and the same command can be run by hand or in CI for paths that bypass the hook.
5. Tests use only a fake server and dummy values. No real tokens.
6. Logs and diagnostics redact tokens, authorization codes, verifiers, callback URLs, HTTP authorization headers, and the Soloist API key.
7. The Client ID is not a secret for a PKCE public client, but the project treats it the same way.

## 4. CLI behavior

- TUI: four panes (Now Playing / Search / Queue / Library). Updated by event subscription. When the connection drops, the display makes clear that it is stale.
- Search: incremental (debounced), with kind tabs. One fetch returns at most 10 results per kind, so paging is per kind. A stale response that arrives after the input changed is discarded.
- Queue: add and view only. There is no API to remove or reorder. Soloist's `add_to_queue` accepts tracks only, and its queue events carry up to 10 items.
- Playlists: ones you own or collaborate on can be read, added to, removed from, and reordered. The contents of someone else's playlist you follow cannot be read (the UI says so). After a change, sync with `snapshot_id` and a re-fetch. The visibility is explicit when creating. Playing works by URI even when the contents cannot be read.
- Subcommands: `headspot play|pause|next|vol|search|queue add|device list|use|playlist ...`, with `--json` and meaningful exit codes.

## 5. Playback backend

The Web API does not stream audio. Playback means sending commands to a Connect device.

### Policy: Soloist first, librespot-based as an alternative, official desktop alongside

| Candidate | Role | Notes |
|---|---|---|
| Soloist (official) | First choice. Headless playback and a same-machine Connect target | Commands and events over a WebSocket API. A build expires after 90 days. The binary is not redistributable. Needs an API key (the creator must be Premium) |
| librespot-based (unofficial) | Alternative if Soloist becomes unusable | No expiry. Terms status unclear. In August 2026 a downstream project reported broken authentication (not confirmed officially) |
| Official desktop | A separate Connect device alongside | Controlled through the Web API Player |
| Web Playback SDK | Not used | Needs a browser and DRM; does not fit headless |

### Running Soloist (confirmed in the official documentation)

- `headspotd` manages it as a child process, using `--device-name` (a name different from the official desktop), `--api-key`, and `--ws 127.0.0.1:0`. The port is read from `ws.port` in the data directory.
- First-time pairing: choose the device from a Spotify app on the same network. The session is stored in the data directory (`~/.local/share/soloist` on Linux, or `$STATE_DIRECTORY`). Whether it is encrypted is not documented.
- A build expires 90 days after it was built and exits with code 10. `headspotd` reads the build date from `soloist --version` and warns when it is close. Code 10 is treated as a dedicated error. Updating is manual; the README describes the steps.
- The WebSocket has no authentication, TLS, or Origin check (stated officially). Bind to `127.0.0.1` only and keep the data directory at 0700. That another process on the same machine can control it is recorded as an accepted risk in a single-user environment.
- Audio output prefers PipeWire and falls back to PulseAudio (ALSA is not mentioned). It reads no configuration file.
- Passing the API key: the official documentation lists only the `-k, --api-key` argument, but **the real binary (1.4.0.23) has `soloist setup-api-key` (it reads standard input and stores the key)**. Use it so the key never appears in arguments. It is stored as `credentials/api_key` (0600) in Soloist's data directory.
  - `setup-api-key` is not in the official documentation and may change in a future build, so `headspotd` checks at startup whether a stored key exists and explains if not. `--api-key` (an argument) remains as a fallback when `setup-api-key` is unavailable, with the accepted risk.
  - If a leak is suspected, revoke the key in the dashboard and generate a new one. The key is never written to `headspotd`'s logs or diagnostics.
- **Data directory permissions**: Soloist creates `~/.local/share/soloist` as 775. After pairing, run `chmod -R go-rwx` to make it 700/600. `headspotd` creates the directory as 0700 before starting Soloist and checks the permissions on every start.
- **WebSocket**: read `ws.addr` and `ws.port` from the data directory and connect. Right after connecting, snapshots of `auth_state` and `playback_state` arrive. Commands have the form `{"type":"command","command":"play|pause|skip_next|skip_prev|seek|set_volume|set_shuffle|set_repeat_context|set_repeat_track|get_queue|add_to_queue|activate|deactivate",...}`. Replies are `command_result`; state changes arrive as `playback_changed`, `playback_state`, `position_sync`, and `volume_changed`.
- **Pairing**: `soloist -n <name> --pair` waits; when you choose the device in a Spotify app, it saves the credentials and exits. A normal start with `--ws` afterwards restores the previous playback state.
- The official documentation has no systemd example. `headspotd` runs as a systemd user service and starts Soloist as its child process.
- How long a saved session stays valid is not documented. When the WebSocket's `auth_state` (`logged_in` is false) is detected, ask the user to pair again (`--pair`).
- Availability: announced as "now available" in the official blog of 13 August 2026. The pages checked do not say beta or preview. The terms say the provider has no obligation to maintain or update it (Developer Terms IX.8.8).
- Getting a build: an expired build does not start. After downloading, check the build date with `soloist --version` and make sure it is within 90 days.

### The `PlaybackBackend` boundary

Two responsibilities:
1. Device management: preparation, discovery, health (for Soloist: starting, stopping, and restarting the child process, and deciding when it is ready).
2. Playback commands and state: WebSocket for Soloist, the Web API Player for the others. Capabilities (which kinds the queue accepts, volume support, and so on) and errors are aligned to a common contract.

## 6. Spotify API constraints (sources and dates)

Sources: Spotify's official changelogs (February, March, and July 2026), the migration guide, the quota explanation, and the redirect URI explanation. Checked on 2026-11-30.

- Development Mode: the app owner must have Premium. Up to 5 users (allowlist). Client IDs per developer increased from 1 to 25 in July 2026. The quota is shared per developer account; exceeding it returns 429 with `reason: QUOTA_EXCEEDED`. Normal rate limits honor `Retry-After`; a quota excess is not retried at a short interval, and the reason is shown.
- Search: `limit` is at most 10, default 5 (per kind).
- Playlists: `/tracks` was renamed to `/items`. Contents are available only for playlists you own or collaborate on. `/users/{id}/playlists` was removed (use `/me/playlists`).
- Library: save and remove use `/me/library` (by URI).
- Bulk fetch: the endpoints that fetch several IDs were removed. Fetch one at a time.
- Fields: `popularity`, `available_markets`, `product` in `GET /me`, and others were removed. `external_ids` (Album, Track) had its removal withdrawn in March and is still returned. Deserialization tests include missing-field examples.
- Player (play, pause, seek, volume, shuffle, repeat, transfer, queue add and view) remains. The March and July changelogs add no change to Player, search, playlists, or the library.
- Unconfirmed: whether each state-reading endpoint (device list, playback state, queue view) needs Premium; the behavior of write operations by collaborators; the details of the postponement of the February changes for existing integrations.
- A 403 is not assumed to mean missing Premium. The allowlist, scopes, and the permissions on the target resource are also diagnostic candidates.

## 7. IPC contract

- Format: newline-delimited, JSON-RPC-like. It defines the protocol version, request ID, error codes and exit codes, a frame size limit, and a per-request deadline.
- Subscription: `subscribe` returns a snapshot, `headspotd`'s start generation, and a sequence number, all fixed at the same boundary, then delivers later updates with sequence numbers. Each subscriber has a bounded queue. On a gap, a queue overflow, or a reconnect, the client fetches a fresh snapshot.
- Startup: inspect and reclaim a leftover socket only after taking the single-instance lock.
- Mutating operations: if the response is lost, return "outcome unknown". `next` and `queue add` are never resent automatically (to avoid doing them twice).
- Ordering of operations on the target: Spotify does not guarantee the execution order of several Player API calls. To play after a transfer, check the target device's state with a deadline before moving on. On timeout, fetch again and report the result.

## 8. Testing

- Write the tests first. Run the build, tests, and lint (clippy, rustfmt) yourself.
- Layers:
  1. Unit: PKCE, `state` verification, token generation handling, parsing, IPC encoding.
  2. Fake Spotify server: 401, 204, 429 (normal and `QUOTA_EXCEEDED`), `invalid_grant`, 403, connection drops.
  3. OAuth: `state` mismatch, double callback, expiry.
  4. Fake Soloist (WebSocket): events, `command_result`, `error`, disconnects, reading `ws.port`.
  5. Integration: a fake backend, `headspotd`, and `headspot` connected over real sockets.
  6. TUI: ratatui's TestBackend and snapshots.
  7. Manual end-to-end (outside CI): a checklist against a real account.

### Milestones

- **M0 spike (throwaway)**: PKCE login and restoring credentials after a restart; starting Soloist, pairing, playing, pausing, and receiving WebSocket events; headless sound output (PipeWire); whether Soloist appears in the Web API device list and coexists with the official desktop; a minimal search and queue add.
- **M1 daemon skeleton**: over a real socket, concurrent refreshes collapse into one; a stale result does not overwrite during re-authorization; recovery from a restart, a gap, and a slow subscriber; no double send of a mutation after a lost response.
- **M2** search and queue add (subcommands, `--json`). **M3** a minimal TUI. **M4** library and playlist editing with permissions checked. **M5** a librespot-based backend. Not implemented by default. The Developer Terms forbid reverse engineering the Platform and say nothing about unofficial clients, so only if Soloist becomes unusable, re-check the terms and the current situation first. **M6** polish (completions, MPRIS, error messages, documentation).

## 9. Risks and unknowns

| Risk / unknown | Response |
|---|---|
| Soloist's terms status | The Developer Terms and Policy do not mention Soloist. Its license is "private personal use" for "Approved Devices" (desktops, laptops, and so on). Personal use on this machine is judged to be within scope (not legal advice). Policy IV.1 limits streaming to Premium. No commercial use or publication |
| Soloist expires after 90 days | An expiry warning and documented update steps |
| Soloist's WebSocket has no authentication | Bind to `127.0.0.1` only; data directory at 0700 |
| API key storage (`setup-api-key` is outside the official documentation; the argument fallback is visible in the process list) | Store via standard input. Accept an argument only if that is unavailable. Never log it; revoke and regenerate on suspicion of a leak |
| Terms status and broken authentication of librespot-based clients | Keep the alternative role; read the original text and the current situation before adopting |
| Soloist and the official desktop coexisting | Confirmed in M0 (they coexist as separate devices and can be switched both ways with transfer). Handled by the active-device model |
| Web API churn | Keep the API layer thin; note the date of the last changelog check in this document |
| Refresh token expires after 6 months | Show the expiry and offer a path to log in again |
| The dashboard's URI validation is stricter than the official text | Registered with a fixed port; re-register if it changes |

## 10. M0 measurements

- PKCE login (fixed port 8888), keyring storage, and reading it back in another process: succeeded. The first attempt failed because the approval did not arrive in time (cause not identified); after adding diagnostics, it succeeded.
- Token refresh: succeeded. On this account the refresh token was not rotated (the implementation replaces and saves it if it is). `authorized_at` is carried over.
- Soloist 1.4.0.23 (build 20261127, about 87 days left): pairing, WebSocket control, appearing in the Web API device list (as a Speaker), and playback on PipeWire's default output all succeeded. The stream name is `Spotify`, which is hard to tell apart from the official desktop.
- Coexistence with the official desktop (snap): succeeded. `PUT /me/player` switched both ways (204).
- Search: `limit=10` returned 200 and `limit=11` returned 400 (`Invalid limit`). Queue add (`POST /me/player/queue`) returned 200 and appeared at the front of Soloist's queue.
- Not confirmed: behavior after expiry, the MSRV and features, the argument format of each WebSocket command, and `add_to_queue` over the WebSocket.

## 11. Results for M4–M6 and differences from the design

- **M4 (library and playlists)**: reading, and writing with a temporary playlist (create, add, move forward and back, remove a track, delete the playlist), were confirmed on a real account.
  - Checked against the official documentation: `/playlists/{id}/items`, `POST /me/playlists`, `GET /me/tracks` (list), `PUT/DELETE /me/library?uris=` (40 per call). Deleting a playlist passes its URI to `DELETE /me/library` (confirmed to work on a real account).
  - The contents of someone else's playlist return 403 (confirmed; as designed).
  - **Handling**: a 403 whose message does not contain `scope` becomes the dedicated error `content_unavailable` (exit code 77). A missing permission (`scope`) stays `forbidden` and tells the user to log in again. `playlist.list` adds `readable` to each item (true if the owner is you or you collaborate, false for someone else's, null if your own ID could not be obtained). Your ID comes from `GET /me` and is kept only on success. The TUI library marks `readable=false` as `[play only]` and `Enter` plays it (`P` plays any).
  - For reordering, the user's position is the "position after the move" and is converted into the API's `insert_before`. Each item in the contents keeps its original `position`, so position-based edits do not drift when some items were skipped.
  - Safety: deletes need `--yes`; creating requires an explicit visibility; IDs, URIs, and counts are validated before sending.
- **M5 (librespot-based)**: not implemented. Only if Soloist becomes unusable, re-check the terms first (policy unchanged).
- **M6 (polish)**:
  - Completions (`headspot completions`), diagnostics (`headspot doctor` and the IPC `system.status`), the systemd user service (`contrib/systemd/headspotd.service`), and the README.
  - Soloist supervision: if the `HEADSPOT_SOLOIST_BIN` environment variable is set, `headspotd` starts it as a child process and restarts it with exponential backoff when it dies. Exit code 10 (build expired) is not restarted. The child's output is discarded (so no account name is kept).
  - Preventing a second instance: Soloist holds an exclusive lock on `.lock` in its data directory (confirmed on a real machine). If the lock cannot be taken, `headspotd` assumes another Soloist (started by hand, or left over by a crashed `headspotd`) is in use, does not start one, and uses that one.
  - Expiry: `build <UNIX seconds>` in the version line plus 90 days is the exact expiry time (otherwise the `(YYYYMMDD)` date plus 90 days). Warn when 14 days or fewer remain.
  - Diagnostics distinguish "not logged in" from "cannot tell" (a network or keyring failure).
  - Shutdown: remove the socket first, then release the lock (so a restarted new `headspotd`'s socket is not removed).
- **The rest of M6**:
  - TUI search: kind tabs (tracks/albums/artists/playlists; `[` `]`, or `Tab` while typing) and incremental search (search when typing pauses for 400 ms; do not resend the same content; retry with Enter after a failure). Stale results are discarded by sequence number.
  - `playback.play` accepts context URIs (album/artist/playlist/show) in addition to tracks and episodes. Soloist's WebSocket accepts `play` with a context URI (confirmed on a real machine).
  - MPRIS (`headspotd/src/mpris.rs`): bus name `org.mpris.MediaPlayer2.headspot`. State comes from the Hub subscription, and only changed properties are announced with `PropertiesChanged`. Operations go to the same handler as IPC (`playback.*`). `Stop` is treated as pause because the backend has no stop. `Position` is not announced (per the specification) and is interpolated each time it is read. `Seeked` is emitted when the position deviates from the prediction by more than 2 seconds.
  - **zbus runtime**: do not use zbus's `tokio` feature. The keyring dependency uses `zbus::blocking`, and when the features are unified it calls `block_on` inside the tokio runtime and panics (found when reading the token broke on a real machine). D-Bus runs on the default async-io, and operations are bridged into the tokio runtime with `Player::run` (removing the bridge makes an integration test hang).
- **Choosing the playback target**: implements the active-device model, "use Soloist (WebSocket) and other devices (Web API) as appropriate".
  - Operation routing (`DaemonHandler::use_remote`): if Soloist's own state (before merging) is `is_active`, use the WebSocket as before. Otherwise, check `GET /me/player` for a non-Soloist active device, and if there is one, use the Web API (`player_*`). If it cannot be decided (network failure, no active device), use Soloist as before, so visible behavior does not change.
  - State merging (`remote::spawn_mux`): merge Soloist's private Hub and the other device's state (`watch`) into the Hub that screens read. The output adds the operation target `control` (`soloist`/`remote`). The same content is not sent twice in a row.
  - Polling (`remote::spawn_poller`): every 3 seconds, only while the screen Hub has more subscribers than the always-present one (MPRIS). On a `refresh` request (right after an operation or a switch), immediately. On failure, keep the previous state and wait 10 seconds.
  - Not supported: the queue of other devices (empty) and periodic polling when only MPRIS is connected.
- **Review findings deferred**: concurrent handling of requests within one connection (the CLI sends one at a time); cloning the whole of `PlaybackState::apply` (events are rare and the impact is small); and Soloist being stopped with SIGKILL when `headspotd` stops (`ws.port` becomes stale, but it is refreshed on the next start and absorbed by connection retries).
