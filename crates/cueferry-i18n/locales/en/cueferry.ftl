# Reference catalog. Every key must exist here; other languages may be partial.
# Shown in the language switcher, in the language itself.
lang-name = English

## cueferry/src/config_check.rs

cli-client-id-set-environment-variable = Client ID: set (environment variable { $env_var })
cli-client-id-set = Client ID: set ({ $path })
cli-client-id-not-set-put-it = Client ID: not set. Put it in { $path } (mode 600) or set the environment variable { $env_var }. To create the file: (umask 077; mkdir -p { $dir }; read -rs ID && printf '%s\n' "$ID" > { $path })
cli-client-id-not-set-home-is = Client ID: not set. HOME is not set, so the settings file cannot be located. Set the environment variable { $env_var }
cli-client-id-is-empty = Client ID: { $path } is empty
cli-client-id-cannot-read = Client ID: cannot read { $path }
cli-settings-warning-0-is-accessible-to = Settings: warning: { $path } is accessible to other users (mode { $mode }). Run `chmod { $want } { $path }`
cli-settings-is-no-longer-used-soloist = Settings: { $path } is no longer used (Soloist keeps its API key itself); it can be deleted

## cueferry/src/lib.rs

cli-logged-out = Logged out.
cli-logged-in = Logged in.
cli-added-to-queue-uri = Added to the queue: { $uri }
cli-playing = Playing.
cli-paused = Paused.
cli-skipped-to-next-track = Skipped to the next track.
cli-went-back-to-previous-track = Went back to the previous track.
cli-seeked-to-seconds-s = Seeked to { $seconds } s.
cli-volume-set-to-volume = Volume set to { $volume }%.
cli-shuffle-is-on = Shuffle is on.
cli-shuffle-is-off = Shuffle is off.
cli-repeat-set-to = Repeat set to { $mode }.
cli-switched-playback-device-to-name = Switched the playback device to { $name }.
cli-cueferryd-connected-version-generation = cueferryd: connected (version { $version }, generation { $generation })
cli-login-ok = Login: OK
cli-login-not-logged-in-run-cueferry = Login: not logged in (run `cueferry login`)
cli-login-cannot-determine-state = Login: cannot determine the state: { $reason }
cli-permissions-some-are-missing-run-cueferry = Permissions: some are missing ({ $missing }). Run `cueferry login` again
cli-inactive = { " " }(inactive)
cli-playback-backend-connected-device-inactive = Playback backend: connected [{ $device }]{ $inactive }
cli-playback-backend-not-connected-start-soloist = Playback backend: not connected (start Soloist)
cli-soloist-process-managed-by-cueferryd-running = Soloist process: managed by cueferryd (running)
cli-soloist-process-another-soloist-is-using = Soloist process: another Soloist is using the same data directory (it will be used)
cli-soloist-process-crashed-waiting-to-restart = Soloist process: crashed, waiting to restart{ $reason }
cli-soloist-process-exited-because-build-expired = Soloist process: exited because the build expired (exit code 10). Update to a new build
cli-soloist-build-has-expired-expired-exp = Soloist: the build has expired (expired { $exp }). Update to a new build
cli-soloist-warning-days-days-left-expires = Soloist: warning: { $days } days left (expires { $exp }). Update to a new build soon
cli-soloist-days-days-left-expires-exp = Soloist: { $days } days left (expires { $exp })
cli-soloist-could-not-read-version-expiry = Soloist: could not read the version (expiry unknown)
cli-what-requires-yes-operation-cannot-be = { $what } requires --yes (the operation cannot be undone).
cli-error = Error:{ " " }
cli-added = Added.
cli-removing-from-playlist = Removing from a playlist
cli-removed = Removed.
cli-moved = Moved.
cli-deleting-playlist = Deleting a playlist
cli-playlist-deleted = Playlist deleted.
cli-public = public
cli-private = private
cli-created-vis = Created: { $name } ({ $vis }) { $uri }
cli-next-page-after = Next page: --after { $a }
cli-saved-to-your-library = Saved to your library.
cli-removing-from-library = Removing from the library
cli-removed-from-your-library = Removed from your library.
cli-no-playlists = No playlists.
cli-visibility-unknown = visibility unknown
cli-count-tracks-vis-id = { $number }. { $name } ({ $count } tracks, { $vis }{ $collaborative }{ $unreadable }) id={ $id }
cli-in-total = { $u64 } in total
cli-in-total-2 = { $as_u64 } in total
cli-in-total-offset-offset = { $as_u64 } in total (offset { $offset })
cli-nothing-matches-name = Nothing matches "{ $name }".
cli-search-result-has-no-uri = The search result has no URI
cli-playing-title-d = Playing: { $title } — { $detail }
cli-playing-title = Playing: { $title }
cli-nothing-is-playing = Nothing is playing.
cli-on = on
cli-off = off
cli-vol = vol { $volume }%
cli-shuffle = shuffle
cli-repeat = repeat
cli-queue-is-empty = The queue is empty.
cli-no-results = No results.
cli-no-devices = No devices.
cli-no-volume-control = no volume control
cli-cannot-connect-to-cueferryd-start-cueferryd = Cannot connect to cueferryd. Start cueferryd.
cli-outcome-is-unknown-it-may-have = The outcome is unknown. It may have been executed; check the state before retrying.
cli-log-in-with-cueferry-login = Log in with `cueferry login`.
cli-if-permission-scope-is-missing-run = If a permission (scope) is missing, run `cueferry login` again to approve the required permissions.
cli-opened-browser-approve-request-on-spotify = Opened the browser. Approve the request on Spotify.
cli-xdg-runtime-dir-is-not-set = XDG_RUNTIME_DIR is not set
cli-could-not-open-browser-open-url = Could not open the browser. Open the URL in this file with a browser:
cli-cannot-hand-over-url-e = Cannot hand over the URL: { $e }
cli-logged-in-2 = Logged in.
cli-login-failed = Login failed
cli-login-attempt-was-lost-cueferryd-may = The login attempt was lost (cueferryd may have restarted). Run `cueferry login` again.
cli-timed-out-waiting-for-login-to = Timed out waiting for the login to finish
cli-unknown-cause = unknown cause
cli-collaborative = , collaborative
cli-contents-not-readable = , contents not readable

## cueferry/src/main.rs

cli-error-xdg-runtime-dir-is-not = Error: XDG_RUNTIME_DIR is not set (you can set the socket with CUEFERRY_SOCKET)

## cueferry/src/tui/app.rs

cli-tracks = Tracks
cli-albums = Albums
cli-artists = Artists
cli-playlists = Playlists
cli-error-e = Error: { $e }
cli-cannot-get-devices-e = Cannot get the devices: { $e }
cli-cannot-get-playlists-e = Cannot get the playlists: { $e }
cli-playlist-name = Playlist: { $name }
cli-album-name = Album: { $name }
cli-artist-name = Artist: { $name }
cli-saved-albums = Saved albums
cli-followed-artists = Followed artists
cli-recently-played = Recently played
cli-only-tracks-can-be-used-here = Only tracks can be used here
cli-no-track-is-selected = No track is selected
cli-nothing-is-playing-2 = Nothing is playing
cli-no-playlist-to-add-to-it = No playlist to add to (it may still be loading)
cli-no-results-2 = No results
cli-search-failed-e = Search failed: { $e }
cli-searching = Searching…
cli-is-already-playback-device = { $name } is already the playback device
cli-cannot-be-controlled-restricted = { $name } cannot be controlled (restricted)
cli-switching-playback-device-to = Switching the playback device to { $name }…
cli-only-first-rows-can-be-chosen = Only the first { $rows } rows can be chosen. Press `n` to move on
cli-skipping-ahead-to = Skipping ahead to "{ $name }"…
cli-this-playlist-s-contents-are-not = This playlist's contents are not readable (not yours). Playing it
cli-this-kind-cannot-be-played = This kind cannot be played
cli-only-tracks-can-be-added-to = Only tracks can be added to the queue

## cueferry/src/tui/mod.rs

cli-unreadable-reply = Unreadable reply
cli-too-many-operations-in-flight-wait = Too many operations in flight. Wait a moment
cli-switched-playback-device-to-name-2 = Switched the playback device to { $name }
cli-added-to-your-favorites = Added to your favorites
cli-removed-from-your-favorites = Removed from your favorites
cli-playing-chosen-track = Playing the chosen track
cli-added-to-name = Added to "{ $name }"
cli-added-to-queue = Added to the queue
cli-cannot-use-keys-conf-using-default = Cannot use keys.conf (using the default keys): { $e }

## cueferry/src/tui/ui.rs

cli-add-to-playlist = { " " }Add "{ $title }" to a playlist{ " " }
cli-no-playlist-to-add-to = No playlist to add to
cli-search = Search
cli-cancel = Cancel
cli-kind = Kind
cli-select = Select
cli-quit = Quit
cli-add = Add
cli-search-2 = Search
cli-back = Back
cli-play = Play
cli-queue = Queue
cli-open = Open
cli-open-play = Open/Play
cli-albums-artists-history = Albums/Artists/History
cli-play-here = Play here
cli-skip-to-this = Skip to this
cli-favorite = Favorite
cli-to-playlist = To playlist
cli-tabs = Tabs
cli-move = Move
cli-language = Language
cli-play-pause = Play/Pause
cli-next = Next
cli-prev = Prev
cli-volume = Volume
cli-seek = Seek
cli-shuffle-2 = Shuffle
cli-repeat-2 = Repeat
cli-not-playing = (not playing)
cli-repeat-context = Repeat: context
cli-repeat-track = Repeat: track
cli-repeat-off = Repeat: off
cli-inactive-2 = { " " }(inactive)
cli-icon-volume-shuffle-repeat-active = { $icon } Volume { $volume }%  Shuffle: { $shuffle }  { $repeat }  [{ $device_name }]{ $active }
cli-1-search = 1 Search
cli-2-queue = 2 Queue
cli-3-library = 3 Library
cli-4-devices = 4 Devices
cli-press-to-search = Press `/` to search
cli-restricted = { "  " }[restricted]
cli-no-devices-2 = No devices
cli-queue-cannot-be-shown-while-playing = The queue cannot be shown while playing on another device
cli-queue-is-empty-2 = The queue is empty
cli-n-tracks = { $name } ({ $n } tracks)
cli-play-only = { "  " }[play only]
cli-no-playlists-2 = No playlists
cli-switches-kind = { "  " }[ ] switches the kind
cli-disconnected-cannot-connect-to-cueferryd-display = [Disconnected] Cannot connect to cueferryd. The display may be stale{ " " }
cli-soloist-not-connected = [Soloist not connected]{ " " }

## cueferry-core/src/api.rs

core-login-required = Login required
core-authentication-failed-log-in-again = Authentication failed. Log in again
core-not-allowed-403-m = Not allowed (403): { $message }
core-no-active-playback-device = No active playback device
core-not-found-404 = Not found (404)
core-input-format-is-invalid = The input format is invalid
core-app-s-quota-is-exceeded-quota = The app's quota is exceeded (QUOTA_EXCEEDED). Wait a while
core-too-many-requests-retry-in-s = Too many requests. Retry in { $seconds } s
core-too-many-requests-wait-while = Too many requests. Wait a while
core-spotify-server-error-http-s = Spotify server error (HTTP { $status })
core-communication-failed-m = Communication failed: { $message }
core-outcome-is-unknown-it-may-have = The outcome is unknown (it may have been executed)
core-unexpected-response-m = Unexpected response: { $message }
core-rejected-http-status-message = Rejected (HTTP { $status }): { $message }
core-cannot-use-token-store-keyring = Cannot use the token store (keyring)
core-cannot-reach-spotify-auth-server = Cannot reach the Spotify auth server
core-missing-user-id = Missing user ID
core-missing-items = Missing items
core-cannot-read-playlist = Cannot read the playlist
core-not-array = Not an array
core-missing-devices = Missing devices
core-missing-snapshot-id = Missing snapshot_id

## cueferry-core/src/auth.rs

core-refresh-task-was-interrupted = The refresh task was interrupted
core-refresh-did-not-finish-in-time = The refresh did not finish in time

## cueferry-core/src/loopback.rs

core-authorization-did-not-complete-in-time = Authorization did not complete in time
core-authorization-was-denied-e = Authorization was denied ({ $e })
core-i-o-error-m = I/O error: { $message }
core-could-not-read-request-empty-connection = Could not read the request (empty connection or timeout)
core-denied-e = { $line }: denied ({ $e })
core-wrong-path = { $line }: wrong path
core-wrong-method = { $line }: wrong method
core-state-mismatch = state mismatch
core-missing-state = missing state
core-missing-code = missing code
core-malformed = malformed
core-request-line-is-too-long = The request line is too long

## cueferry-core/src/store.rs

core-cannot-use-keyring-m = Cannot use the keyring: { $message }
core-cannot-read-saved-tokens-m = Cannot read the saved tokens: { $message }
core-invalid-json-format = Invalid JSON format

## cueferry-core/src/token.rs

core-authorization-is-invalid-invalid-grant-d = The authorization is invalid (invalid_grant): { $detail }
core-rejected-error-description = Rejected ({ $error }): { $description }
core-no-refresh-token = No refresh token

## cueferry-proto/src/client.rs

proto-cannot-connect-to-cueferryd-m = Cannot connect to cueferryd: { $message }
proto-communication-error-m = Communication error: { $message }
proto-protocol-error-m = Protocol error: { $message }
proto-invalid-usage = Invalid usage
proto-unknown = unknown
proto-connection-was-lost = The connection was lost
proto-request-is-too-large = The request is too large
proto-protocol-version-mismatch = Protocol version mismatch
proto-cannot-parse-error-response = Cannot parse the error response
proto-missing-result = Missing result
proto-connection-was-closed = The connection was closed
proto-cannot-parse-response = Cannot parse the response
proto-no-response-to-subscription = No response to the subscription
proto-not-connected = Not connected

## cueferry-proto/src/lib.rs

proto-frame-is-too-large = The frame is too large
proto-frame-was-cut-off = The frame was cut off

## cueferryd/src/daemon.rs

d-index-must-be-integer-from-0 = index must be an integer from 0 to { $u64 }
d-uri-must-be-string = uri must be a string
d-playback-state-is-not-available-so = The playback state is not available, so the queue cannot be checked
d-queue-has-changed-or-is-not = The queue has changed or is not loaded yet. Choose again
d-msg-stopped-after-done-of-total = { $msg } (stopped after { $done } of { $total } skips; check the state)
d-playback-backend-is-not-configured = The playback backend is not configured
d-cannot-reach-spotify-auth-server-check = Cannot reach the Spotify auth server (check the network)
d-cannot-use-token-store-keyring-check = Cannot use the token store (keyring); check that it is unlocked
d-api-client-is-not-configured = The API client is not configured
d-cannot-use-token-store = Cannot use the token store
d-key-is-required = { $key } is required
d-id-is-required = id is required
d-uris-is-required-array = uris is required (an array)
d-uris-must-be-array-of-strings = uris must be an array of strings
d-key-must-be-integer-of-0 = { $key } must be an integer of 0 or more
d-key-must-be-string = { $key } must be a string
d-invalid-kind = Invalid kind
d-login-is-not-configured = Login is not configured
d-cannot-start-listening-for-login-is = Cannot start listening for the login (is the port in use?): { $message }
d-uri-must-be-spotify-track-episode = uri must be spotify:track|episode|album|artist|playlist|show:...
d-position-ms-is-required = position_ms is required
d-volume-must-be-0-100 = volume must be 0-100
d-delta-must-be-integer-from-100 = delta must be an integer from -100 to 100
d-volume-cannot-be-changed-because-current = The volume cannot be changed because the current volume is unknown
d-specify-exactly-one-of-volume-and = Specify exactly one of volume and delta
d-enabled-is-required = enabled is required
d-mode-must-be-off-context-track = mode must be off / context / track
d-msg-repeat-change-is-only-partly = { $msg } (the repeat change is only partly applied; check the state)
d-no-device-with-that-name = No device with that name
d-that-device-cannot-be-controlled-restricted = That device cannot be controlled (restricted)
d-multiple-devices-have-same-name-rename = Multiple devices have the same name. Rename one or disconnect one
d-cannot-get-device-id = Cannot get the device ID
d-this-playlist-s-contents-cannot-be = This playlist's contents cannot be retrieved. By Spotify's design, only playlists you own or collaborate on can be read. You can still play it: cueferry play spotify:playlist:{ $id }
d-from-is-required = from is required
d-to-is-required = to is required
d-count-must-be-1-or-more = count must be 1 or more
d-to-is-too-large = to is too large
d-specify-public-explicitly-true-or-false = Specify public explicitly (true or false)
d-unsupported-method = Unsupported method

## cueferryd/src/login.rs

d-cannot-save-tokens = Cannot save the tokens
d-login-process-ended-abnormally = The login process ended abnormally
d-authorization-was-denied = Authorization was denied ({ $c })
d-failed-to-listen-for-login = Failed to listen for the login
d-authorization-code-is-invalid-invalid-grant = The authorization code is invalid (invalid_grant)
d-token-exchange-was-rejected = The token exchange was rejected ({ $error })
d-cannot-reach-auth-server = Cannot reach the auth server
d-unexpected-response-from-auth-server = Unexpected response from the auth server

## cueferryd/src/main.rs

d-home-is-not-set = HOME is not set
d-home-is-not-set-cueferry-client = HOME is not set (CUEFERRY_CLIENT_ID also works)
d-cannot-read-reason-cueferry-doctor-shows = Cannot read { $path }: { $reason } (`cueferry doctor` shows how to set it up)
d-is-empty = { $path } is empty
d-cueferryd-mpris-is-disabled-cueferry-mpris = cueferryd: MPRIS is disabled (CUEFERRY_MPRIS)
d-cueferryd-mpris-started = cueferryd: MPRIS started ({ $mpris })
d-cueferryd-cannot-start-mpris-continuing-e = cueferryd: cannot start MPRIS (continuing): { $e }
d-cueferryd-mpris-startup-timed-out-continuing = cueferryd: MPRIS startup timed out (continuing)
d-cueferryd-started-generation-generation = cueferryd: started (generation { $generation })
d-cueferryd-stopped = cueferryd: stopped
d-cueferryd-error-e = cueferryd: error: { $e }

## cueferryd/src/mpris.rs

d-operation-was-interrupted-e = The operation was interrupted: { $e }

## cueferryd/src/runtime.rs

d-runtime-directory-is-not-safe-m = The runtime directory is not safe: { $message }
d-socket-path-is-not-safe-m = The socket path is not safe: { $message }
d-cueferryd-is-already-running = cueferryd is already running
d-not-directory-e-g-symbolic-link = not a directory (e.g. a symbolic link)
d-wrong-owner = wrong owner
d-permissions-are-not-0700 = permissions are not 0700
d-not-socket-or-file-owned-by = not a socket, or a file owned by someone else

## cueferryd/src/server.rs

d-response-is-too-large = The response is too large
d-cannot-parse-request = Cannot parse the request
d-did-not-finish-in-time = Did not finish in time
d-hello = hello

## cueferryd/src/soloist.rs

d-not-connected-to-playback-backend-soloist = Not connected to the playback backend (Soloist)
d-playback-backend-rejected-command-m = The playback backend rejected the command: { $message }
d-no-response-from-playback-backend-command = No response from the playback backend (the command may have been executed)
d-lost-connection-to-playback-backend-command = Lost the connection to the playback backend (the command may have been executed)
d-playback-backend-is-busy-with-previous = The playback backend is busy with a previous operation (not executed)
d-ws-addr-is-invalid = ws.addr is invalid
d-ws-addr-is-not-loopback-address = ws.addr is not a loopback address
d-ws-port-is-invalid = ws.port is invalid
d-connection-timed-out = The connection timed out

## cueferryd/src/supervisor.rs

d-executable-was-not-found = The executable was not found
d-cannot-run-executable-permission = Cannot run the executable (permission)
d-failed-to-start-k = Failed to start ({ $k })

## cueferry/src/tui/mod.rs (language switch; shown in the new language)
tui-language-save-failed = Language: { $name } (could not save the setting: { $e })
tui-language-env-wins = Language: { $name } (the CUEFERRY_LANG variable takes precedence on the next start)
tui-language-saved = Language: { $name } (saved)

## clap --help texts (key = help-<command words>[--<arg>])

help-cueferry = Personal Spotify CLI (talks to cueferryd)
help-cueferry--json = Print results and errors as JSON on stdout.
help-cueferry--format = Output format for lists and `now`, for example `%t - %a`. `now`/`watch`: %t title, %a artists, %b album, %u URI, %U URL, %s status, %d device, %v volume, %e elapsed, %l length. Lists: %i number, %n name, %a detail, %u URI, %U URL. `%%` is a percent sign. Ignored with `--json`.
help-tui = Start the terminal UI.
help-doctor = Diagnose the setup (cueferryd, login, playback backend, Soloist expiry).
help-now = Show the current track and the playback target.
help-watch = Stream state changes (one JSON object per line with `--json`). Stop with Ctrl-C.
help-watch--count = Exit after this many lines (the first line is the current state).
help-completions = Print a shell completion script.
help-login = Log in to Spotify (approve in the browser).
help-logout = Log out and delete the saved tokens.
help-status = Show the login state.
help-search = Search.
help-search--limit = Number of results per request (max 10).
help-search--offset = Start offset (0-990; Spotify caps offset + limit at 1000).
help-play = Start playback (with a URI, from that track, album, playlist, etc.).
help-play--uri = `spotify:track|episode|album|artist|playlist|show:...`. Resumes if omitted.
help-play--name = Search for this name and play the first match.
help-play--kind = What to search for with `--name`.
help-pause = Pause.
help-next = Next track.
help-prev = Previous track.
help-seek = Seek to a position (seconds).
help-vol = Set the volume (0-100).
help-shuffle = Turn shuffle on or off.
help-repeat = Set the repeat mode.
help-recent = Recently played tracks (newest first).
help-artist = Artists.
help-artist-albums = List an artist's albums and singles.
help-artist-albums--artist = An ID or `spotify:artist:...`.
help-album = Albums.
help-album-tracks = List the tracks of an album.
help-album-tracks--album = An ID or `spotify:album:...`.
help-queue = Playback queue.
help-queue-show = Show the upcoming tracks.
help-queue-add = Add to the queue (`spotify:track:...` or `spotify:episode:...`).
help-playlist = Playlists.
help-playlist-list = List your playlists.
help-playlist-show = Show a playlist's contents (only ones you own or collaborate on).
help-playlist-show--playlist = An ID or `spotify:playlist:...`.
help-playlist-add = Add tracks (up to 100 at a time).
help-playlist-add--position = Position to insert at (1-based). Appends if omitted.
help-playlist-remove = Remove tracks. Requires `--yes`.
help-playlist-remove--yes = Confirm the operation.
help-playlist-remove--snapshot = Apply only to this version (snapshot_id).
help-playlist-move = Move tracks (positions are 1-based; `to` is the position after the move).
help-playlist-delete = Delete a playlist (removes it from your library). Requires `--yes`.
help-playlist-create = Create a playlist. Requires `--public` or `--private`.
help-library = Library (saved tracks, albums, followed artists).
help-library-list = List saved tracks.
help-library-albums = List saved albums.
help-library-artists = List followed artists (for the next page, pass the printed ID to `--after`).
help-library-artists--after = The ID of the last artist on the previous page.
help-library-save = Save tracks (up to 40 at a time).
help-library-remove = Remove saved tracks. Requires `--yes`.
help-device = Playback devices.
help-device-list = List devices.
help-device-use = Switch playback to the device with the given name.
help-recent--limit = Number of tracks (max 50).
help-artist-albums--limit = Number of items per request (max 50).
help-album-tracks--limit = Number of items per request (max 50).
help-library-albums--limit = Number of items per request (max 50).
help-library-artists--limit = Number of items per request (max 50).
help-artist-albums--offset = Start offset.
help-album-tracks--offset = Start offset.
help-library-albums--offset = Start offset.
help-playlist-delete--yes = Confirm the operation.
help-library-remove--yes = Confirm the operation.
