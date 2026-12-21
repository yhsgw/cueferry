# Setup

**On this page:** how to get cueferry running the first time, and what to do when a Soloist build expires or a permission is added. For the short version, see the [README](../README.md).

- [Steps](#steps)
- [Permissions added in later versions](#permissions-added-in-later-versions)
- [Updating Soloist](#updating-soloist)

## Steps

1. **Register a Spotify app** in the developer dashboard.
   - The redirect URI is `http://127.0.0.1:8888/callback`.
   - Put the Client ID in `~/.config/cueferry/client_id.txt` (mode 600, directory 700).
   - The environment variable `CUEFERRY_CLIENT_ID` also works and takes precedence over the file (for example in a systemd drop-in, or the `EnvironmentVariables` of the macOS LaunchAgent).
   - No Client Secret is needed (PKCE).

2. **Get Soloist.** You accept its terms yourself; it is not redistributed here.
   - On macOS take the `osx_arm64` build.
   - Put the executable at `~/.local/bin/soloist` (no root needed), or install it as the official guide does (`/usr/local/bin/soloist`, on your `PATH`).
   - `cueferryd` uses `CUEFERRY_SOLOIST_BIN` (the unit sets `~/.local/bin/soloist`) if that file exists, and otherwise the first executable named `soloist` on `PATH`.
   - `cueferry doctor` shows which file it runs.
   - A build expires after about 90 days; replace the same file you run (see [Updating Soloist](#updating-soloist)).

3. **Store the Soloist API key.** Pass it on standard input so it does not appear in the arguments, and do not save it to a file; Soloist keeps it in its own data directory.

   ```
   read -rs KEY && printf %s "$KEY" | soloist setup-api-key; unset KEY
   # or, from a password manager:  pass show soloist | soloist setup-api-key
   ```

4. **Pair** (first time only).
   - The device name is `cueferry-<host name>` (for example `cueferry-my-laptop`), so that several machines on one network differ.
   - `scripts/install.sh --service` writes the name into the service and prints it. `--name NAME` sets another one.
   - `scripts/install.sh --service --pair` pairs on a terminal before the service starts (it refuses if the service is already up).
   - To pair by hand, stop the service first, because pairing fails while the daemon (and so its Soloist) is running:
     1. Stop the service.
     2. Run `soloist -n <that name> --pair`.
     3. Start the service again.

     `scripts/install.sh --service` prints these commands.
   - Then pick the name in the device list of a Spotify app.

   > [!NOTE]
   > The streaming quality (lossless, for example) is set per device in the settings of the official Spotify app, not in cueferry.

5. **Build and install** from the repository root. If `cargo` is not on `PATH`, the script loads `~/.cargo/env` when it exists.

   ```
   scripts/install.sh             # build and install cueferryd and cueferry into ~/.cargo/bin
   scripts/install.sh --service   # + install and enable the service: a systemd user unit on Linux, a LaunchAgent on macOS (see service.md)
   scripts/install.sh --service --pair   # + pair Soloist on the terminal before the service starts
   scripts/install.sh --setup-config   # + ask for the Client ID (hidden input) and save it to ~/.config/cueferry/client_id.txt (mode 600) if it is not there yet
   scripts/install.sh --help      # all options; --dry-run only prints what would run
   scripts/uninstall.sh           # stop and remove the service and the binaries (keeps your login and settings)
   scripts/uninstall.sh --purge   # + log out and delete ~/.config/cueferry (asks first; --yes skips the question)
   ```

   - The service is described in [service.md](service.md).
   - The install location is `~/.cargo/bin`.

   > [!WARNING]
   > If `~/.cargo/bin` is not on `PATH`, `cueferry` and `cueferryd` will not be found. The script warns about it; adding `. "$HOME/.cargo/env"` to `~/.bashrc` fixes it.

   To install by hand:

   ```
   cargo install --path crates/cueferryd --locked
   cargo install --path crates/cueferry --locked
   ```

6. **Start and log in.**

   ```
   CUEFERRY_SOLOIST_BIN=~/.local/bin/soloist cueferryd &
   cueferry login
   cueferry doctor
   ```

## Permissions added in later versions

| Feature | Scope it needs |
|---|---|
| The Library tab's `t` (your top artists) | `user-top-read` |
| `library artists` | `user-follow-read` |
| `recent` | `user-read-recently-played` |

After upgrading, run `cueferry login` again (approve in the browser).

- Until then, `library artists` and `recent` report a missing permission (exit code 73).
- `cueferry doctor` lists the missing permissions.
- To page through followed artists with `--format`, pass the last printed `%u` (or its ID) to `--after`.

## Updating Soloist

- A build expires after about 90 days (exit code 10).
- `cueferry doctor` warns when 14 days or fewer remain.
- Replace it with a new build and restart `cueferryd`.
