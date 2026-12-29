# Running as a service

**On this page:** how to run `cueferryd` in the background: a systemd user service on Linux, and a LaunchAgent on macOS. Both are installed by `scripts/install.sh --service`; the sections below also give the manual steps. The last section is about updating cueferry and going back to an earlier version.

- [systemd user service (Linux)](#systemd-user-service-linux)
- [macOS (LaunchAgent)](#macos-launchagent)
- [Updating](#updating)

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
| Apply changed code | `scripts/install.sh --service --restart`, or `cargo install --path crates/cueferryd --locked && systemctl --user restart cueferryd` (see [Updating](#updating)) |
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

## Updating

cueferry is built from source, so updating means installing from a newer checkout. Soloist is updated separately: see [Updating Soloist](setup.md#updating-soloist).

> [!WARNING]
> Install from `main` or from a release tag, never from a feature branch. `scripts/install.sh` installs whatever the working tree holds, so a feature branch puts unreleased code on your system.

### Before you update

Keep a way back:

- Note the versions: `cueferry --version` shows the client, and `cueferry doctor` shows the daemon's (`cueferryd: connected (version ...)`). `cueferryd` itself has no `--version`.
- Save the current executables, or plan to reinstall from the previous tag (see [Going back](#going-back)):

  ```
  cp ~/.cargo/bin/cueferry ~/.cargo/bin/cueferry.prev
  cp ~/.cargo/bin/cueferryd ~/.cargo/bin/cueferryd.prev
  ```

### Update

From the repository root:

```
git fetch --tags
git switch --detach v<version>        # a release tag (`git tag` lists them); or: git switch main && git pull --ff-only
scripts/install.sh --service --dry-run  # only prints what would run; changes nothing
scripts/install.sh --service            # build and install
```

- Without `--service`, the script only builds and installs the two executables into `~/.cargo/bin`; it does not touch the service.
- With `--service`, it also refreshes the unit (Linux) or the agent (macOS) and keeps the device name and the Soloist path you chose earlier. A running `cueferryd` keeps running the old executable, and the script prints a note saying so.
- `--restart` restarts it: `systemctl --user restart cueferryd` on Linux, and a reload with `bootout` and `bootstrap` on macOS. **Playback stops while it restarts.** Pick a moment when that is fine; without `--restart`, nothing is interrupted.

### Which executable needs a restart

| You reinstalled | What to do |
|---|---|
| `cueferry` only (`cargo install --path crates/cueferry --locked`) | Nothing to restart: the next command, or the next time you open the TUI, runs the new one. |
| `cueferryd` | Restart the daemon. The running process keeps the old executable until it restarts. |

A fix inside `cueferryd` reaches you only after you install the new `cueferryd` and restart the daemon. Reinstalling only `cueferry` leaves the daemon, and any dependency fix in it, at the old version. For example, 0.6.1 raised `zbus` to 5.19.1 (RUSTSEC-2026-0724); `zbus` is part of `cueferryd` on Linux, and is not part of `cueferry` or of a macOS build.

### After you update

```
cueferry --version
cueferry doctor
```

- The daemon's version in the `doctor` output should match `cueferry --version`. If it is older, the daemon has not been restarted yet.
- If a release adds a permission, log in again (see [Permissions added in later versions](setup.md#permissions-added-in-later-versions)).
- On macOS, the first run after a rebuild may ask again for permission to use the Keychain (see the note above).

### Going back

- **From the saved copies (Linux).** Put them back with `mv`, not `cp`: copying onto a running executable fails with "Text file busy", while `mv` replaces it. Then restart the daemon.

  ```
  mv ~/.cargo/bin/cueferry.prev ~/.cargo/bin/cueferry
  mv ~/.cargo/bin/cueferryd.prev ~/.cargo/bin/cueferryd
  systemctl --user restart cueferryd
  ```

- **From the previous tag (Linux and macOS).** Check out the tag and install again; the tag brings its own `Cargo.lock`, so the build matches that release.

  ```
  git switch --detach v<previous version>
  scripts/install.sh --service --restart
  ```

Going back also drops the security fixes that came after that version. For example, going back to a version before 0.6.1 puts the old `zbus` back in `cueferryd` on Linux. If you go back because of a problem, update again as soon as a version that fixes it is out.

The script changes the executables and the service definition only (and the Client ID file, if you pass `--setup-config`). It does not touch your login or your settings.
