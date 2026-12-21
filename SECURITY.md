# Security policy

## Supported versions

Only the latest release and the latest commit on `main` are supported. cueferry is 0.x: until 1.0, a fix may change behavior.

## Reporting a vulnerability

Please do not open a public issue for a security problem.

Use GitHub's private vulnerability reporting: open the repository's **Security** tab and choose **Report a vulnerability**. Only the maintainers can see the report.

Please include:

- the version (`cueferry --version`), the commit if you built from a checkout (`git rev-parse HEAD`), and your distribution,
- the steps to reproduce, and what an attacker gains,
- the output of `cueferry doctor` if it helps (it does not print secret values).

**Never put a token, a Client ID, a Soloist API key, or a login URL in a report.** If you found a leaked secret in the repository, say where it is, and do not paste it.

This is a personal project maintained in spare time. Reports are handled on a best-effort basis, without a fixed response time. Please give a reasonable time to fix a problem before you disclose it; credit is given if you want it.

## What is in scope

- Handling of tokens and credentials (the keyring on Linux and the Keychain on macOS, the login flow, the local callback listener on `127.0.0.1:8888`).
- The Unix socket of `cueferryd`: its directory and file permissions (on Linux under `$XDG_RUNTIME_DIR`, on macOS under `~/Library/Caches`), the peer-UID check, and the checks on incoming requests.
- The local media-control entry points that send operations to the daemon (MPRIS on Linux, the media keys and Now Playing on macOS); a key must never reach a device other than this machine's Soloist on macOS.
- Text from Spotify that reaches the terminal (control characters, escape sequences).
- The scripts in `scripts/` (including the LaunchAgent and the systemd drop-ins they write) and the CI workflows.

## What is not in scope

These are documented, accepted risks for a single-user machine (see "Handling secrets" in `docs/terms-and-secrets.md` and `DESIGN.md`):

- Any process of the same user can control Soloist over its local WebSocket (it has no authentication and is bound to `127.0.0.1`).
- While the browser is opened for login, the authorization URL (which contains the Client ID) is visible in the process list (as an argument of `xdg-open`, or of `open` on macOS).

Problems in Spotify's services or in Soloist itself should be reported to Spotify. Soloist is not part of this repository.
