# cueferry

## Purpose
A personal terminal client for Spotify Premium accounts.
It splits playback (the daemon, `cueferryd`) from control (the CLI/TUI, `cueferry`) into separate processes.

cueferry is an unofficial tool. It is not affiliated with, endorsed by, or sponsored by Spotify. "Spotify" is a trademark of Spotify AB.

## Scope
- Audience: a single user, within the limits of Spotify's Personal tier (formerly Development Mode). Each user registers their own Spotify app and uses their own Client ID.
- Platform: Linux (an environment with PipeWire and a Secret Service keyring), and macOS on Apple Silicon (macOS 13 or later, as Soloist requires; tokens go to the Keychain). Intel Macs and Windows are not supported. macOS-specific notes are marked "macOS" below; testers are welcome: see [docs/macos-testing.md](docs/macos-testing.md).
- What it does: playback control, choosing where to play (Connect devices), search, queue add and view, browsing (artists, albums, recent plays), favorites, playlist and library operations, a TUI, and script-friendly subcommands (`--json`, `--format`, exit codes).
- What it does not do: downloading or recording tracks, multiple users, commercial use.

## Status
Everything under Usage is implemented. Not implemented: a librespot-based backend (see `DESIGN.md`), and removing or reordering queue items and choosing the audio quality (the APIs do not allow them). See `DESIGN.md` for the design.

## Architecture
- `cueferryd`: the only token holder. Web API access, state aggregation, supervision of Soloist (the playback backend), and IPC over a Unix socket.
- `cueferry`: the CLI and TUI. It holds no tokens and talks only to `cueferryd`.
- Playback: Spotify Soloist (the official headless Connect client), started by `cueferryd` as a child process. It coexists with the official desktop app as a separate Connect device.

## Setup
1. **Register a Spotify app** (developer dashboard). The redirect URI is `http://127.0.0.1:8888/callback`. Put the Client ID in `~/.config/cueferry/client_id.txt` (mode 600, directory 700). The environment variable `CUEFERRY_CLIENT_ID` also works and takes precedence over the file (for example in a systemd drop-in, or the `EnvironmentVariables` of the macOS LaunchAgent). No Client Secret is needed (PKCE).
2. **Get Soloist** (you accept its terms yourself; it is not redistributed here). On macOS take the `osx_arm64` build. Put the executable at `~/.local/bin/soloist` (no root needed) or install it as the official guide does (`/usr/local/bin/soloist`, on your `PATH`). `cueferryd` uses `CUEFERRY_SOLOIST_BIN` (the unit sets `~/.local/bin/soloist`) if that file exists, and otherwise the first executable named `soloist` on `PATH`; `cueferry doctor` shows which file it runs. A build expires after about 90 days; replace the same file you run.
3. **Store the Soloist API key** (pass it on standard input so it does not appear in the arguments, and do not save it to a file; Soloist keeps it in its own data directory):
   ```
   read -rs KEY && printf %s "$KEY" | soloist setup-api-key; unset KEY
   # or, from a password manager:  pass show soloist | soloist setup-api-key
   ```
4. **Pair** (first time only). The device name is `cueferry-<host name>` (for example `cueferry-my-laptop`), so that several machines on one network differ; `scripts/install.sh --service` writes it into the service and prints it, and `--name NAME` sets another one. `scripts/install.sh --service --pair` pairs on a terminal before the service starts (it refuses if the service is already up). By hand: pairing fails while the daemon (and so its Soloist) is running: stop the service first, run `soloist -n <that name> --pair`, and start the service again (`scripts/install.sh --service` prints these commands). Then pick the name in the device list of a Spotify app. The streaming quality (lossless, for example) is set per device in the settings of the official Spotify app, not in cueferry.
5. **Build and install** (from the repository root; if `cargo` is not on `PATH`, the script loads `~/.cargo/env` when it exists):
   ```
   scripts/install.sh             # build and install cueferryd and cueferry into ~/.cargo/bin
   scripts/install.sh --service   # + install and enable the service: a systemd user unit on Linux, a LaunchAgent on macOS (see "Running as a service")
   scripts/install.sh --service --pair   # + pair Soloist on the terminal before the service starts
   scripts/install.sh --setup-config   # + ask for the Client ID (hidden input) and save it to ~/.config/cueferry/client_id.txt (mode 600) if it is not there yet
   scripts/install.sh --help      # all options; --dry-run only prints what would run
   scripts/uninstall.sh           # stop and remove the service and the binaries (keeps your login and settings)
   scripts/uninstall.sh --purge   # + log out and delete ~/.config/cueferry (asks first; --yes skips the question)
   ```
   The install location is `~/.cargo/bin`. If it is not on `PATH`, `cueferry` and `cueferryd` will not be found (the script warns; adding `. "$HOME/.cargo/env"` to `~/.bashrc` fixes it). To do it by hand: `cargo install --path crates/cueferryd --locked` and `cargo install --path crates/cueferry --locked`.
6. **Start and log in**:
   ```
   CUEFERRY_SOLOIST_BIN=~/.local/bin/soloist cueferryd &
   cueferry login
   cueferry doctor
   ```

## Usage
```
cueferry login | logout | status        # log in (approve in the browser), log out and delete the stored tokens, show the login state
cueferry doctor                         # diagnose the settings (Client ID, file modes), cueferryd, login, the playback backend, and the Soloist expiry
cueferry tui                            # terminal UI
cueferry play [uri | --name <text> [--kind track|album|artist|playlist]] | pause | next | prev | seek <seconds> | vol <0-100> | shuffle on|off | repeat off|context|track
cueferry search <terms> [--kind track|album|artist|playlist] [--limit 1-10] [--offset N]
cueferry queue add <uri>                # while this PC is playing, a track goes to Soloist directly (no Web API request)
cueferry device list | use <name>
cueferry now                            # the current track, position, device, volume (--json adds elapsed_ms)
cueferry queue show                     # the upcoming tracks (this PC or another device)
cueferry watch [--count N]              # stream state changes; with --json, one JSON object per line
cueferry playlist list | show <id> | add <id> <uri>... | move <id> <from> <to>
cueferry playlist remove <id> <uri>... --yes | delete <id> --yes | create <name> --public|--private
cueferry library list | albums | artists [--after <id>] | save <uri>... | remove <uri>... --yes
cueferry artist albums <id|uri> | album tracks <id|uri>   # browse; play with `cueferry play <uri>`
cueferry recent [--limit N]             # recently played tracks
cueferry completions bash|zsh|fish      # shell completion scripts
```
- `--json` prints results and errors as JSON on standard output.
- `--format <template>` formats `now`, `watch`, and every list (search, queue, library, playlists, artist albums, album tracks, recent). `now`/`watch`: `%t` title, `%a` artists, `%b` album, `%u` URI, `%U` web URL, `%s` status, `%d` device, `%v` volume, `%e` elapsed, `%l` length. Lists: `%i` number, `%n` name, `%a` detail, `%u` URI, `%U` web URL. `%%` is a percent sign; an unknown `%x` is printed as it is. With a format, totals and hints are not printed (one line per item, for scripts). `--json` ignores it. Example: `cueferry now --format '%t - %a'`.
- `cueferry play --name "text"` searches (one result) and plays the first match; no match exits with 76.
- Exit codes: 0 success, 1 usage error, 64 and above by kind (69 not logged in, 70 cannot reach `cueferryd`, 71 outcome unknown, 73 insufficient permission, 77 content unavailable (someone else's playlist), and so on; see `ErrorCode` in `crates/cueferry-proto`).
- Irreversible operations (deletes) need `--yes`. Creating a playlist requires an explicit public/private choice.
- The bottom of the TUI always shows one line of key hints for what you can do here (key names in reverse video; the content changes by tab and while typing; on a narrow terminal, lower-priority hints are dropped first, and on a very narrow one only the keys `q` and `?` are shown). The transport keys (`n`, `p`, `+`, `-`, the arrows, `s`, `r`), `f`/`F`, `c`/`C` and `L` are not in the line; `?` lists them.
- Search (`/`): the field is at the top of the Search tab, above the kinds and the results. `←`/`→`, `Home`/`End`, `Backspace` and `Delete` edit at the caret, `Ctrl-U` clears, and a paste goes in as one line (the search starts when you stop typing). When there is nothing to list, the tab says whether it is searching, found nothing for the term, or failed (`Enter` tries again).
- Setup guide: when the TUI cannot reach `cueferryd`, or Soloist is not connected, the player area says what is wrong and the next step, one item at a time (the daemon is not running, no Client ID, not logged in, a login state that cannot be read, missing permissions, an expired or crashed Soloist, Soloist not connected), using the same checks as `cueferry doctor`. It looks again every few seconds and goes away by itself once playback can work. Registering the app, accepting the terms and getting Soloist stay your own steps.
- Cover art (Kitty graphics only): in a terminal that draws Kitty graphics (kitty, WezTerm, Ghostty) and at least 60 columns by 18 rows, the album cover of the playing track is shown at the left of the player, unmodified (scaled to 8 x 4 cells, never cropped or covered), and `Spotify` is written at the end of the title row; `O` opens the playing track on Spotify's web player. The daemon fetches the image from Spotify's image CDN (`https://i.scdn.co/image/...` only, no token is sent) and keeps only the last one in memory; nothing is written to disk. It is off inside tmux or screen, and `CUEFERRY_COVER=off` turns it off anywhere. Other terminals show no cover.
- The player at the top has no frame: the title (bold, in the accent color), the artists and album, the progress bar, and, when the terminal is at least 18 rows high, where it plays (`Playing on Kitchen`, `Paused on Kitchen`, or `Device: Kitchen` when it is stopped) with the volume, shuffle and repeat. A terminal of 12 to 17 rows leaves out that last line, and a shorter one shows the title and the progress bar only. Set `CUEFERRY_CONTRAST=high` for a high-contrast look (no dim text, a black-on-white progress bar).
- Choosing where to play (speaker): list with `cueferry device list`, switch with `cueferry device use <name>`. In the TUI, open the "Devices" tab with `5` (or `Tab`) and press `Enter`; `*` marks the current target. Like the official app, if music is playing it keeps playing on the new device (the old one stops); if paused, it stays paused.
  - When a device **other than this PC (Soloist)** (a smart speaker, a phone, and so on) is active, `cueferry`'s play/pause, next/previous, seek, volume, shuffle, repeat, and play-a-track also act on that device (through Spotify's Web API). The player also shows that device's state.
  - The state of other devices is fetched only while the TUI or `cueferry watch` is running (about every 3 seconds while another device is the target, every 15 seconds while this PC is the target, which also reacts at once when another device takes over) and right after an operation or a switch, to avoid using up the Web API quota. MPRIS does no periodic fetching.
  - The queue of another device is shown too (fetched with `GET /me/player/queue` only when the track changes or right after an operation, to save the quota). The target device must have Spotify running (it must appear in the device list).
- TUI keys: `space` play/pause, `n`/`p` next/previous, `+`/`-` volume (1% steps), `←`/`→` (or `h`/`l`) seek 10s, `s` shuffle, `r` repeat, `j`/`k` move (`PageUp`/`PageDown` 10 rows, `Home`/`End` or `g`/`G` first/last), `Tab`/`1`–`5` tabs, `/` search (the previous term is kept for editing; `Ctrl-U` clears it), `?` menu of the keys that work now, `L` language list, `O` open the playing track on Spotify, `q` back (inside an opened list) or quit (`Ctrl-C` quits from anywhere). `=` is also volume up.
  - Menu: `?` opens a launcher that lists the actions of the current tab with their keys, for screens too small to show every key hint. Type to filter, `↑`/`↓` (or `Ctrl-n`/`Ctrl-p`) to select, `Enter` to run, `Esc` to close. It runs the default key of the action, so it works the same after you rebind keys.
  - Search: `/` starts typing. **Search runs automatically 0.4 seconds after you stop typing** (`Enter` confirms; `↑`/`↓` select results while typing).
  - Opened lists: a playlist, an album, an artist's albums, saved albums, your top artists, and so on open **inside the tab you opened them from** (Home, Library, or Search), over that tab's own content; the title is shown above the rows, and `Esc` (or `q`) closes the list (one step at a time if you opened lists inside lists), putting the cursor back. Each tab keeps its lists when you leave it and come back; pressing the key of the tab you are on (`4` on Library) closes them. `Enter` plays a row, `a` queues a track, `o` opens an album, artist, or playlist.
  - Kinds: `[` `]` (`Tab` while typing) switch between tracks, albums, artists, and playlists, searching again with the same terms.
  - Library: `A` shows your saved albums, `R` your followed artists, `H` your recently played tracks (a track played several times in a row is listed once), and `t` your top artists (the last six months; one request each time you press it) in the results list (then `o` opens an album or an artist, `Enter` plays). `Enter` opens a playlist, `P` plays it. **Someone else's playlist (one you follow) cannot be read, because of a Spotify restriction**, so it is marked `[play only]` and `Enter` plays it without opening it (`cueferry playlist list` says "content unavailable").
  - Home (`1`) is the tab the TUI starts on and shows only what you played recently: the albums of your recently played tracks, newest first, each album once (from the last 50 tracks played). The list is fetched once when the TUI connects to the daemon (one request), and again with `1` when it is more than a minute old. `Enter` plays an album, `o` opens its tracks (`Esc` comes back; in the opened album, `o` on a track opens its album again). Spotify's own mixes (Daily Mix and the like), recommendations, and featured playlists are not available to apps in Development Mode, so they are not shown.
  - Queue: `j`/`k` select a row and `Enter` plays it. There is no "play this one" call in Spotify's API, so `cueferry` skips forward to it, the way the official apps do: the rows before it are skipped (and leave the queue). Up to the first 20 rows can be chosen (on this PC, rows 11 to 20 become choosable a moment after the queue changes). If the queue changed since the screen was drawn, nothing is skipped and you are asked to choose again; if a skip fails halfway, the message says how far it got. It works on this PC (Soloist) and on other devices (one Web API call per skipped row).
  - Play a whole list: `P` in an opened list or in the search results plays from the selected row to the end (up to 50 tracks; rows that are not tracks are skipped). When this PC (Soloist) is the target, Soloist can start only one URI, so the first track plays and the rest are added to the queue in order (tracks already in the queue play before them, and a failure partway says how far it got). On another device, the whole list is sent in one request.
  - Results: `Enter` plays (albums, artists, and playlists play as a context), `a` adds to the queue (tracks only), `o` opens a playlist, an album (its tracks), an artist (its albums), or, on a track, the album it is on; open an album from the artist's list with `o` again. The `?` menu offers only the actions that work for the selected row.
- Favorites and adding to playlists (TUI): `f` adds or removes the **playing track** in Liked Songs (it toggles on each press; the player shows `♥` before the title if it is a favorite, `♡` if not). `F` does the same for the **selected track** in a list (search results, playlist contents, queue). `c` adds the playing track and `C` adds the selected track to a playlist (choose from the list and press `Enter`; `Esc` cancels). Only playlists you own or collaborate on can be chosen. Only tracks are supported (not episodes or albums). From the CLI, use `cueferry library save|remove` and `cueferry playlist add`.
- A play URI can be a track, episode, album, artist, playlist, or show (`cueferry play spotify:album:...`).

**Added permissions**: the Library tab's `t` (your top artists) needs the scope `user-top-read`; `library artists` and `recent` need the scopes `user-follow-read` and `user-read-recently-played`. After upgrading, run `cueferry login` again (approve in the browser); until then those two commands report a missing permission (exit code 73), and `cueferry doctor` lists the missing permissions. To page through followed artists with `--format`, pass the last printed `%u` (or its ID) to `--after`.

## Changing the TUI keys
Put `action = key` lines in `~/.config/cueferry/keys.conf` (`$XDG_CONFIG_HOME/cueferry/keys.conf`); `#` starts a comment, and a key is one character or `space`. A rebound action no longer answers to its old key; the key hints and the `?` launcher show the rebound keys in place of the old ones. Typing mode, `Enter`, `Tab`, `1`-`5`, `?`, `j`, `k`, `P`, `=`, and the list commands `t`, `g`, `G`, `A`, `R`, `H`, `O` are fixed and cannot be bound. The arrows are fixed too: they keep seeking even when `seek_back`/`seek_forward` are rebound (only `h`/`l` move to the new keys). A mistake (an unknown action, a key used twice) is shown in the TUI, and the default keys are used.
```
next = e
prev = b
play_pause = space
```
Actions (default key): `play_pause` (space), `next` (n), `prev` (p), `quit` (q), `search` (/), `queue_add` (a), `open` (o), `favorite` (f), `favorite_selected` (F), `playlist_add` (c), `playlist_add_selected` (C), `shuffle` (s), `repeat` (r), `volume_up` (+), `volume_down` (-), `seek_back` (h), `seek_forward` (l), `kind_next` (]), `kind_prev` ([), `language` (L).

## Display language

The output of `cueferry`, its errors, `--help`, the TUI, and the error messages from `cueferryd` are available in English, Japanese, Korean, Spanish, German, and French (more can be added: see [CONTRIBUTING.md](CONTRIBUTING.md)). The language is the first one that is determined, in this order: the `CUEFERRY_LANG` environment variable, the saved setting (`~/.config/cueferry/lang`), then `LC_ALL`, `LC_MESSAGES`, and `LANG`. The value is matched against the available languages by its name and then by its language part (`ja_JP.UTF-8` and `ja-JP` both select `ja`); anything else, or nothing, means English (for example `CUEFERRY_LANG=en cueferry --help`). A message that is not translated yet is shown in English. In the TUI, `L` opens a list of the languages, each by its own name, with `*` on the one in use. Choose with `↑`/`↓` (or `j`/`k`) and `Enter`, or press a digit `1`–`9` to choose that row at once; `Esc` (or `q`) cancels. The choice takes effect immediately and is saved for the next start (if `CUEFERRY_LANG` is set, it takes precedence, and the list says so). The error messages that `cueferryd` returns are produced in the language of the `cueferry` that sent the request, regardless of `cueferryd`'s own environment. Exceptions: the reasons a login flow fails (the browser-approval listener) and `cueferryd`'s own logs use `cueferryd`'s language. The approval-complete page shown in the browser is bilingual.

## Audio quality (lossless)
- Soloist supports lossless (up to 24-bit/44.1 kHz, Premium), according to its official README.
- **`cueferry` cannot choose the audio quality.** Neither Soloist's WebSocket API (as listed in the official reference) nor its command-line options have a quality setting, and the Web API has no way to change a playback device's quality. There is also no field that shows the quality being streamed (a feature request exists).
- Users report that the setting is in the Connect device menu of another Spotify app (phone or desktop): "if you do not select Lossless, it falls back to 160". This is not confirmed as an official procedure, and some report that Android does not show the setting. If it does not work, wait for a future Soloist update.
- There is currently no way to verify that the audio actually arrives as lossless.

## Media keys (MPRIS)
`cueferryd` exposes `org.mpris.MediaPlayer2.cueferry` on the D-Bus session bus. Media keys and the desktop's media controls (play/pause, next/previous, seek, volume, shuffle, repeat) can control `cueferryd`.
- The official desktop client also appears as a separate MPRIS player. Which one the keys control depends on the desktop environment (usually the one that played last).
- `cueferryd` keeps running even if it cannot connect to the bus (it logs the reason at startup). To disable MPRIS, start it with `CUEFERRY_MPRIS=0`.
- To check: `busctl --user get-property org.mpris.MediaPlayer2.cueferry /org/mpris/MediaPlayer2 org.mpris.MediaPlayer2.Player PlaybackStatus`

## Media keys (macOS)
On macOS, `cueferryd` shows the current track in the system's Now Playing display (Control Center) and takes the media keys (play/pause, next, previous) while this Mac's Soloist is the playback target.
- When another device is the target, nothing is shown and the keys do nothing: they are never sent to another device. No extra Web API requests are made for it.
- The artwork is not shown.
- To turn it off, run `scripts/install.sh --service --no-now-playing --restart` (`--now-playing` turns it on again); the choice is kept on a reinstall. By hand, set `CUEFERRY_NOW_PLAYING=0` in the plist.

## Running as a service (systemd user service)
`scripts/install.sh --service` installs the unit, runs `daemon-reload`, and runs `enable --now` (if Soloist is neither at `~/.local/bin/soloist` nor on your `PATH`, add `--soloist /absolute/path`; it writes a drop-in). A running `cueferryd` is not restarted, so playback is not interrupted (`--restart` restarts it). If an existing unit differs, it is saved as `.bak`. To do it by hand:
```
mkdir -p ~/.config/systemd/user && cp contrib/systemd/cueferryd.service ~/.config/systemd/user/
systemctl --user daemon-reload && systemctl --user enable --now cueferryd
```
- If Soloist is neither there nor on your `PATH`, override it with a drop-in: run `systemctl --user edit cueferryd` and put `Environment=CUEFERRY_SOLOIST_BIN=/usr/local/bin/soloist` under `[Service]`.
- After changing the code, run `scripts/install.sh --service --restart` (or `cargo install --path crates/cueferryd --locked && systemctl --user restart cueferryd`; a restart also stops Soloist and interrupts playback).
- Status: `systemctl --user status cueferryd`. Logs: `journalctl --user -u cueferryd`.
- To keep it running while you are logged out, run `loginctl enable-linger $USER` (a system setting change; run it yourself if you need it).
- The unit does not use sandboxing (`ProtectSystem` and so on): where AppArmor restricts user namespaces (the default on Ubuntu 24.04 and later), the service fails to start (`218/CAPABILITIES`).

### macOS (LaunchAgent)
`scripts/install.sh --service` writes `~/Library/LaunchAgents/io.github.yhsgw.cueferryd.plist` (with absolute paths, since launchd has a minimal `PATH`) and starts it at login. A running `cueferryd` is not restarted unless you add `--restart` (playback pauses briefly); if the existing plist differs, it is saved as `.bak`. If Soloist is neither at `~/.local/bin/soloist` nor on your `PATH`, add `--soloist /absolute/path`. `--name NAME` sets the Spotify device name (default `cueferry-<host name>`; an earlier choice is kept on a reinstall).
- Stop: `launchctl bootout gui/$(id -u)/io.github.yhsgw.cueferryd` (this also stops Soloist). Start again: `launchctl bootstrap gui/$(id -u) ~/Library/LaunchAgents/io.github.yhsgw.cueferryd.plist`. Restarting with `kickstart` does not read a changed plist; reload it with `bootout` and `bootstrap`.
- Status: `launchctl print gui/$(id -u)/io.github.yhsgw.cueferryd`. Log: `~/Library/Logs/cueferry/cueferryd.log`.
- Files: the socket in `~/Library/Caches/cueferry/`, Soloist's data in `~/Library/Application Support/soloist`.
- `scripts/uninstall.sh` removes the agent; `--purge` also removes the log and cache directories.
- macOS may ask for permission to use the Keychain the first time `cueferryd` runs, and again after it is rebuilt.
## Updating Soloist
A build expires after about 90 days (exit code 10). `cueferry doctor` warns when 14 days or fewer remain. Replace it with a new build and restart `cueferryd`.

## Handling secrets
- Never commit the Client ID, the API key, or tokens. Before each commit, the pre-commit hook (`.githooks/pre-commit`) scans with `gitleaks` (configured in `.gitleaks.toml`, which includes rules for the Spotify Client ID and tokens). Enable it with `git config core.hooksPath .githooks`, and install `gitleaks` ([releases](https://github.com/gitleaks/gitleaks/releases); verify the checksum). To scan everything: `gitleaks git .` and `gitleaks dir .`.
- Tokens are stored in the OS keyring (Secret Service on Linux, the Keychain on macOS). If that fails, they are not moved to a plaintext file automatically.
- The socket is created in `$XDG_RUNTIME_DIR/cueferry/` (0700) on Linux and in `~/Library/Caches/cueferry/` (0700) on macOS, with mode 0600, and the peer's UID is checked.
- Accepted risks: when the browser is opened, the authorization URL (which contains the Client ID) is visible as an argument in the process list. Soloist's WebSocket has no authentication (`127.0.0.1` only). Both assume a single-user machine.

## Development
```
cargo test          # all tests (they use a fake Spotify and a fake Soloist; no real account is touched)
cargo clippy --all-targets -- -D warnings
cargo fmt --check
scripts/test-install.sh   # tests for the install script
scripts/test-uninstall.sh # tests for the uninstall script
```
The tests run in English: `.cargo/config.toml` sets `CUEFERRY_LANG=en` for cargo, so they do not depend on your locale or saved setting.

## Spotify's terms
cueferry is not made or endorsed by Spotify. Using it means using Spotify's Web API and Soloist under Spotify's own documents, which you should read: the [Developer Terms](https://developer.spotify.com/terms), the [Developer Policy](https://developer.spotify.com/policy), and the [Soloist page](https://developer.spotify.com/documentation/soloist).

- **Your own app and key.** Each user registers their own Spotify app (Client ID) and generates their own Soloist API key. This project ships no credential and does not redistribute Soloist. An app in the Personal tier (formerly Development Mode) is for personal, non-commercial use, needs a Premium account, and can be used by at most 5 allowlisted users.
- **No Spotify content is kept.** Nothing from Spotify is written to disk (the cover is held in memory, one image, in the daemon and the TUI): only your tokens (in the keyring) and your language and key settings. Lists are kept in memory only. `cueferry logout` deletes the tokens, and you can also remove the app's access in your Spotify account. cueferry never downloads or records audio, and sends nothing anywhere except to Spotify.
- **Known gaps, stated plainly.**
  - The Developer Policy (II.4) asks that Spotify content be attributed with the Spotify marks and linked back to Spotify. A terminal cannot show the logo, and Spotify's design guidelines say nothing about terminal interfaces. cueferry shows names exactly as Spotify provides them, writes the word `Spotify` on the title row of the TUI's player whenever it shows a track, and offers the link back with `O` (the playing track's page) and, for scripts, `--format %U`. The word is not the Spotify mark.
  - The Policy (II.5) also asks that cover art be shown during playback. In a terminal where the cover is not drawn (no Kitty graphics, tmux, a small window), it is not, and the CLI playback commands show nothing.
- You are responsible for how your own app uses Spotify's platform.

## Contributing and security
See [CONTRIBUTING.md](CONTRIBUTING.md) for the code, tests and translations, and [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md) for how we work together. Please report a vulnerability privately, as described in [SECURITY.md](SECURITY.md), not in a public issue.

## License
MIT (`LICENSE`). It covers only the code in this repository. **Soloist is not included and cannot be redistributed** (each user obtains it and accepts its terms). Each user also registers their own Spotify Client ID. Spotify's trademarks and terms are outside this license.
