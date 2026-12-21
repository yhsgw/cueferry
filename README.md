# cueferry

A terminal controller for Spotify Premium accounts. It plays through Spotify's own headless Connect client (Soloist) and is operated from a command line or a full-screen terminal UI.

cueferry is an unofficial tool. It is not affiliated with, endorsed by, or sponsored by Spotify. "Spotify" is a trademark of Spotify AB.

## What it looks like

An example of the TUI (the Queue tab) with made-up names. In a terminal that draws Kitty graphics, the cover of the playing track is shown at the left of the player.

```
Sample Song One                                                        Spotify
Example Artist — Sample Album
██████████████████████████████   1:23 / 3:35
▶ Playing on Room  Volume 40%  Shuffle: off  Repeat: off
 1 Home  2 Search  3 Queue  4 Library  5 Devices
> Sample Song Two — Example Artist
  Sample Song Three — Another Artist
  Sample Song Four — Another Artist

q Quit  ? Menu  / Search  space Play/Pause  Enter Skip to this  Tab Tabs
```

## Features
- **Playback and devices**: play, pause, next, previous, seek, volume, shuffle, repeat, and choosing where to play (this PC or another Spotify Connect device).
- **Find and browse**: search for tracks, albums, artists, and playlists; browse an artist's albums and an album's tracks; recently played tracks.
- **Queue**: add a track, show the upcoming tracks, and skip forward to a queued row in the TUI.
- **Library and playlists**: favorites, saved albums, followed artists, and creating, changing, and deleting playlists.
- **TUI**: five tabs (Home, Search, Queue, Library, Devices), key hints that follow the screen, a `?` menu of the actions that work now, rebindable keys, and a cover image in terminals that support Kitty graphics.
- **Scripts**: `--json` and `--format` output, stable exit codes, `cueferry watch`, and shell completions.
- **Media keys**: MPRIS on Linux and Now Playing on macOS.
- **Six languages**: English, Japanese, Korean, Spanish, German, and French.

What it does not do: download or record tracks, support several users, remove or reorder queue items, or choose the audio quality (the APIs do not allow them). The full list is in [DESIGN.md](DESIGN.md) §9. It is for one user, within the limits of Spotify's Personal tier (formerly Development Mode).

A short recording (searching, adding to the queue, switching tabs), with the same kind of made-up data and no cover:

![cueferry TUI demo: the Home, Queue, Search, and Devices tabs](docs/img/demo.gif)

## How it works
- `cueferryd` is a background daemon. It is the only process that holds tokens: it talks to Spotify's Web API, supervises Soloist (which plays the audio), and serves the clients over a Unix socket.
- `cueferry` is the command line and the TUI. It holds no tokens and talks only to `cueferryd`.
- Soloist appears as a separate Spotify Connect device, so it coexists with the official apps. See [DESIGN.md](DESIGN.md) for the details.

## Requirements
- A Spotify Premium account, and your own Spotify app (a free registration in the developer dashboard): its Client ID is yours. No Client Secret is needed.
- Soloist, which you download and accept the terms of yourself. It is not included and not redistributed here.
- Linux with PipeWire and a Secret Service keyring, or a Mac with Apple Silicon (macOS 13 or later). Intel Macs and Windows are not supported.

## Quick start
1. Register a Spotify app with the redirect URI `http://127.0.0.1:8888/callback`.
2. Get Soloist and store its API key (steps 2 and 3 of [docs/setup.md](docs/setup.md)).
3. From the repository root, build, install, and start the service, and pair on the way:
   ```
   scripts/install.sh --service --pair --setup-config
   ```
4. Log in, check, and open the TUI:
   ```
   cueferry login
   cueferry doctor
   cueferry tui
   ```

`cueferry doctor` tells you what is missing, and the TUI shows the next step when something is not ready.

## Documentation
| Page | What is in it |
|---|---|
| [docs/setup.md](docs/setup.md) | All the setup steps, updating Soloist, and added permissions |
| [docs/cli.md](docs/cli.md) | Every command, `--json`, `--format`, and exit codes |
| [docs/tui.md](docs/tui.md) | The TUI: keys, tabs, search, lists, favorites, cover |
| [docs/playback.md](docs/playback.md) | Choosing where to play, audio quality, media keys |
| [docs/service.md](docs/service.md) | Running as a systemd user service or a macOS LaunchAgent |
| [docs/configuration.md](docs/configuration.md) | Rebinding keys and the display language |
| [docs/terms-and-secrets.md](docs/terms-and-secrets.md) | Spotify's terms, what is stored, and handling secrets |
| [docs/macos-testing.md](docs/macos-testing.md) | Notes for people testing on a Mac |
| [DESIGN.md](DESIGN.md) | How it is built and why |

## Spotify's terms
Each user registers their own app and generates their own Soloist API key; this project ships no credential. Nothing from Spotify is written to disk, and nothing is sent anywhere except to Spotify. Read Spotify's own documents and the known gaps in [docs/terms-and-secrets.md](docs/terms-and-secrets.md).

## Contributing and security
See [CONTRIBUTING.md](CONTRIBUTING.md) for the code, tests and translations, and [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md) for how we work together. Please report a vulnerability privately, as described in [SECURITY.md](SECURITY.md), not in a public issue.

## License
MIT (`LICENSE`). It covers only the code in this repository. **Soloist is not included and cannot be redistributed** (each user obtains it and accepts its terms). Each user also registers their own Spotify Client ID. Spotify's trademarks and terms are outside this license.
