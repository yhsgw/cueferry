# Running as a service

## systemd user service (Linux)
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
