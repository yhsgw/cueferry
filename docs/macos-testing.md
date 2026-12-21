# Testing the macOS port

macOS support is **experimental**. It builds and its tests pass in CI, but it needs testers on real hardware. This page is for them.

Media keys and Now Playing are in, and also need testing (see "Media keys" below). They show and control playback only while this Mac's Soloist is the playback target, and `scripts/install.sh --service --no-now-playing` turns them off.

## What you need
- An Apple Silicon Mac with macOS 13 or newer (Soloist does not run on Intel Macs).
- A Spotify Premium account and your own app in the Spotify developer dashboard.
- Rust ([rustup](https://rustup.rs)) and the Xcode command line tools.

Playback makes sound on your Mac. Check the volume first.

## Set up
Check out the branch you were asked to test, then follow the steps in [setup.md](setup.md) with these differences.

```
git clone https://github.com/yhsgw/cueferry && cd cueferry
git switch <branch>
git rev-parse --short HEAD      # include this in your report
```

- **Client ID and redirect URI**: as in [setup.md](setup.md) (`~/.config/cueferry/client_id.txt`, `http://127.0.0.1:8888/callback`).
- **Soloist**: get the `osx_arm64` build from [Spotify's download page](https://developer.spotify.com/documentation/soloist/reference/downloads-and-updates) and put it at `~/.local/bin/soloist` or `/usr/local/bin/soloist`. Then store the API key and pair, as in the README.
- **Device name**: `scripts/install.sh --service` names the device `cueferry-<host name>` and prints it; `--name NAME` sets another one. The simplest way is `scripts/install.sh --service --pair`, which pairs on the terminal before the daemon starts (and refuses if it is already up). By hand, pair with that name and stop the daemon first, because Soloist refuses to run twice on the same data directory:
  ```
  launchctl bootout gui/$(id -u)/io.github.yhsgw.cueferryd
  soloist -n <the name> --pair
  launchctl bootstrap gui/$(id -u) ~/Library/LaunchAgents/io.github.yhsgw.cueferryd.plist
  ```
  Your user ID is not always 501 (`id -u` shows it). Use `$(id -u)` as above rather than a number.
- **Install**: `scripts/install.sh --setup-config --service`. This writes `~/Library/LaunchAgents/io.github.yhsgw.cueferryd.plist` and starts the daemon.
- **Log in**: `cueferry login`, then `cueferry doctor`.

## Where things are
| What | Where |
|---|---|
| Log | `~/Library/Logs/cueferry/cueferryd.log` |
| Socket | `~/Library/Caches/cueferry/cueferryd.sock` |
| Soloist data | `~/Library/Application Support/soloist` |
| Service state | `launchctl print gui/$(id -u)/io.github.yhsgw.cueferryd` |

## What to check
Note pass or fail for each, and what you saw when it failed.

### Soloist
1. Does it start after the download, or does Gatekeeper block it?
2. Do `soloist setup-api-key` and `--pair` work?
3. What does `soloist -V` print? Does `cueferry doctor` show the days left?
4. While it runs, is there a `.lock` file in the data directory?
5. **A second Soloist**: run `scripts/uninstall.sh`, start `soloist -n manual-test --ws 127.0.0.1:0` by hand, then run `scripts/install.sh --service`. `cueferry doctor` should say another Soloist is using the data directory, and no second Soloist should be running (`pgrep -fl soloist`). Stop the manual one; the daemon should then start its own.
6. Do you hear sound when you play something?

### Keychain
7. Does the login survive a restart of the daemon (`scripts/install.sh --service --restart`)?
8. After rebuilding (`scripts/install.sh --service --restart` after `git pull` or any code change), does macOS show a Keychain prompt? What happens if you deny it, or leave it unanswered for a few minutes? Does `cueferry status` still answer?

### Service
9. Log out of macOS and in again: is `cueferryd` running?
10. `kill -9` the daemon: is it restarted, and is there exactly one Soloist afterwards?
11. `scripts/uninstall.sh`: are `cueferryd` and `soloist` both gone (`pgrep -fl 'cueferryd|soloist'`)?

### CLI and TUI
12. `play`, `pause`, `next`, `vol`, `search`, `device list`.
13. `cueferry tui` in Terminal.app (and Ghostty, Kitty or WezTerm if you use one, for the cover art): keys, layout, wide characters.
14. `cueferry login` opens the browser.

### Media keys
15. While this Mac is the playback target and something plays, does Control Center show the track, and do F7, F8 and F9 (or the keys of your keyboard) go back, play/pause and forward?
16. Pause with the key and with `cueferry pause`: do the display and the key stay in step (and the position does not jump)?
17. Switch the playback target to another device (`cueferry device use <name>`): does the display disappear, and do the keys stop controlling anything (they must never control the other device)?
18. Switch back, and press a key right away: does it work?
19. Press a key several times quickly, then wait: does the daemon stay responsive (`cueferry status`), and is nothing played late?
20. `scripts/install.sh --service --restart`, and `launchctl bootout` of the service: does the display disappear?
21. `scripts/install.sh --service --no-now-playing --restart` (it writes `CUEFERRY_NOW_PLAYING=0` into the plist): no display, no key handling, and the log says it is disabled. A later `scripts/install.sh --service --restart` keeps it off; `--now-playing` turns it on again.

Do not paste track names or what Control Center shows.

## Reporting
Open an issue with the commit, the macOS version, the Soloist version, and the results.

**Leave out** your Client ID, API key and tokens, your account name, and anything Spotify shows about you (track and playlist names, device names, screenshots of the TUI). Check log excerpts for these before pasting them.

## Removing it
`scripts/uninstall.sh --purge` logs out, removes the service and the binaries, and deletes the settings and logs. Soloist and its data are not touched.
