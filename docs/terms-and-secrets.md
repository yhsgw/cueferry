# Spotify's terms and handling secrets

## Handling secrets
- Never commit the Client ID, the API key, or tokens. Before each commit, the pre-commit hook (`.githooks/pre-commit`) scans with `gitleaks` (configured in `.gitleaks.toml`, which includes rules for the Spotify Client ID and tokens). Enable it with `git config core.hooksPath .githooks`, and install `gitleaks` ([releases](https://github.com/gitleaks/gitleaks/releases); verify the checksum). To scan everything: `gitleaks git .` and `gitleaks dir .`.
- Tokens are stored in the OS keyring (Secret Service on Linux, the Keychain on macOS). If that fails, they are not moved to a plaintext file automatically.
- The socket is created in `$XDG_RUNTIME_DIR/cueferry/` (0700) on Linux and in `~/Library/Caches/cueferry/` (0700) on macOS, with mode 0600, and the peer's UID is checked.
- Accepted risks: when the browser is opened, the authorization URL (which contains the Client ID) is visible as an argument in the process list. Soloist's WebSocket has no authentication (`127.0.0.1` only). Both assume a single-user machine.

## Spotify's terms
cueferry is not made or endorsed by Spotify. Using it means using Spotify's Web API and Soloist under Spotify's own documents, which you should read: the [Developer Terms](https://developer.spotify.com/terms), the [Developer Policy](https://developer.spotify.com/policy), and the [Soloist page](https://developer.spotify.com/documentation/soloist).

- **Your own app and key.** Each user registers their own Spotify app (Client ID) and generates their own Soloist API key. This project ships no credential and does not redistribute Soloist. An app in the Personal tier (formerly Development Mode) is for personal, non-commercial use, needs a Premium account, and can be used by at most 5 allowlisted users.
- **No Spotify content is kept.** Nothing from Spotify is written to disk (the cover is held in memory, one image, in the daemon and the TUI): only your tokens (in the keyring) and your language and key settings. Lists are kept in memory only. `cueferry logout` deletes the tokens, and you can also remove the app's access in your Spotify account. cueferry never downloads or records audio, and sends nothing anywhere except to Spotify.
- **Known gaps, stated plainly.**
  - The Developer Policy (II.4) asks that Spotify content be attributed with the Spotify marks and linked back to Spotify. A terminal cannot show the logo, and Spotify's design guidelines say nothing about terminal interfaces. cueferry shows names exactly as Spotify provides them, writes the word `Spotify` on the title row of the TUI's player whenever it shows a track, and offers the link back with `O` (the playing track's page) and, for scripts, `--format %U`. The word is not the Spotify mark.
  - The Policy (II.5) also asks that cover art be shown during playback. In a terminal where the cover is not drawn (no Kitty graphics, tmux, a small window), it is not, and the CLI playback commands show nothing.
- You are responsible for how your own app uses Spotify's platform.
