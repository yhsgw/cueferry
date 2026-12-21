# Spotify's terms and handling secrets

**On this page:** how cueferry handles tokens and keys, what it stores, and how it relates to Spotify's terms, including the known gaps.

- [Handling secrets](#handling-secrets)
- [Spotify's terms](#spotifys-terms)

## Handling secrets

### Never commit secrets

Never commit the Client ID, the API key, or tokens.

- Before each commit, the pre-commit hook (`.githooks/pre-commit`) scans with `gitleaks`. It is configured in `.gitleaks.toml`, which includes rules for the Spotify Client ID and tokens.
- Enable the hook with `git config core.hooksPath .githooks`.
- Install `gitleaks` from its [releases](https://github.com/gitleaks/gitleaks/releases), and verify the checksum.
- To scan everything: `gitleaks git .` and `gitleaks dir .`.

### Where things are kept

- Tokens are stored in the OS keyring (Secret Service on Linux, the Keychain on macOS). If that fails, they are not moved to a plaintext file automatically.
- The socket is created with mode 0600, and the peer's UID is checked:

  | OS | Directory (mode 0700) |
  |---|---|
  | Linux | `$XDG_RUNTIME_DIR/cueferry/` |
  | macOS | `~/Library/Caches/cueferry/` |

### Accepted risks

Both assume a single-user machine.

- When the browser is opened, the authorization URL (which contains the Client ID) is visible as an argument in the process list.
- Soloist's WebSocket has no authentication (`127.0.0.1` only).

## Spotify's terms

cueferry is not made or endorsed by Spotify. Using it means using Spotify's Web API and Soloist under Spotify's own documents, which you should read:

- the [Developer Terms](https://developer.spotify.com/terms)
- the [Developer Policy](https://developer.spotify.com/policy)
- the [Soloist page](https://developer.spotify.com/documentation/soloist)

### Your own app and key

- Each user registers their own Spotify app (Client ID) and generates their own Soloist API key.
- This project ships no credential and does not redistribute Soloist.
- An app in the Personal tier (formerly Development Mode) is for personal, non-commercial use, needs a Premium account, and can be used by at most 5 allowlisted users.

### No Spotify content is kept

- Nothing from Spotify is written to disk (the cover is held in memory, one image, in the daemon and the TUI). Only your tokens (in the keyring) and your language and key settings are stored.
- Lists are kept in memory only.
- `cueferry logout` deletes the tokens, and you can also remove the app's access in your Spotify account.
- cueferry never downloads or records audio, and sends nothing anywhere except to Spotify.

### Known gaps, stated plainly

> [!WARNING]
> These two points of Spotify's Developer Policy are not fully met in a terminal.

- **Attribution (Policy II.4).** The Policy asks that Spotify content be attributed with the Spotify marks and linked back to Spotify. A terminal cannot show the logo, and Spotify's design guidelines say nothing about terminal interfaces.
  - cueferry shows names exactly as Spotify provides them.
  - It writes the word `Spotify` on the title row of the TUI's player whenever it shows a track.
  - It offers the link back with `O` (the playing track's page) and, for scripts, `--format %U`.
  - The word is not the Spotify mark.
- **Cover art (Policy II.5).** The Policy also asks that cover art be shown during playback. In a terminal where the cover is not drawn (no Kitty graphics, tmux, a small window), it is not, and the CLI playback commands show nothing.

### Your responsibility

You are responsible for how your own app uses Spotify's platform.
