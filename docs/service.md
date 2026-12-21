# Running as a service

**On this page:** how to run `cueferryd` in the background: a systemd user service on Linux, and a LaunchAgent on macOS. Both are installed by `scripts/install.sh --service`; the sections below also give the manual steps.

- [systemd user service (Linux)](#systemd-user-service-linux)
- [macOS (LaunchAgent)](#macos-launchagent)

## systemd user service (Linux)

`scripts/install.sh --service` does the following:

1. Installs the unit.
2. Runs `daemon-reload`.
3. Runs `enable --now`.

Notes:

- If Soloist is neither at `~/.local/bin/soloist` nor on your `PATH`, add `--soloist /absolute/path`; it writes a drop-in.
- A running `cueferryd` is not restarted, so playback is not interrupted (`--restart` restarts it).
- If an existing unit differs, it is saved as `.bak`.

To do it by hand:

```
mkdir -p ~/.config/systemd/user && cp contrib/systemd/cueferryd.service ~/.config/systemd/user/
systemctl --user daemon-reload && systemctl --user enable --now cueferryd
```

### Common tasks

| Task | How |
|---|---|
| Point at another Soloist | `systemctl --user edit cueferryd`, then put `Environment=CUEFERRY_SOLOIST_BIN=/usr/local/bin/soloist` under `[Service]` (a drop-in; for when Soloist is neither at `~/.local/bin/soloist` nor on your `PATH`) |
| Apply changed code | `scripts/install.sh --service --restart`, or `cargo install --path crates/cueferryd --locked && systemctl --user restart cueferryd` |
| Status | `systemctl --user status cueferryd` |
| Logs | `journalctl --user -u cueferryd` |
| Keep it running while you are logged out | `loginctl enable-linger $USER` |

> [!WARNING]
> A restart also stops Soloist and interrupts playback.

> [!NOTE]
> `loginctl enable-linger` is a system setting change; run it yourself if you need it.

> [!WARNING]
> The unit does not use sandboxing (`ProtectSystem` and so on): where AppArmor restricts user namespaces (the default on Ubuntu 24.04 and later), the service fails to start (`218/CAPABILITIES`).

## macOS (LaunchAgent)

`scripts/install.sh --service` writes `~/Library/LaunchAgents/io.github.yhsgw.cueferryd.plist` (with absolute paths, since launchd has a minimal `PATH`) and starts it at login.

- A running `cueferryd` is not restarted unless you add `--restart` (playback pauses briefly).
- If the existing plist differs, it is saved as `.bak`.
- If Soloist is neither at `~/.local/bin/soloist` nor on your `PATH`, add `--soloist /absolute/path`.
- `--name NAME` sets the Spotify device name (default `cueferry-<host name>`; an earlier choice is kept on a reinstall).

### Common tasks

| Task | How |
|---|---|
| Stop (this also stops Soloist) | `launchctl bootout gui/$(id -u)/io.github.yhsgw.cueferryd` |
| Start again | `launchctl bootstrap gui/$(id -u) ~/Library/LaunchAgents/io.github.yhsgw.cueferryd.plist` |
| Status | `launchctl print gui/$(id -u)/io.github.yhsgw.cueferryd` |
| Log | `~/Library/Logs/cueferry/cueferryd.log` |
| Remove | `scripts/uninstall.sh` removes the agent; `--purge` also removes the log and cache directories |

> [!WARNING]
> Restarting with `kickstart` does not read a changed plist; reload it with `bootout` and `bootstrap`.

Files:

- the socket is in `~/Library/Caches/cueferry/`
- Soloist's data is in `~/Library/Application Support/soloist`

> [!NOTE]
> macOS may ask for permission to use the Keychain the first time `cueferryd` runs, and again after it is rebuilt.
