# Notes for AI coding agents

Read `CONTRIBUTING.md` (tests, messages and translations, TUI code notes, trying the TUI) and `DESIGN.md` before changing code.

- Write the tests first and see them fail; run `cargo test --workspace`, `cargo clippy --workspace --all-targets` and `cargo fmt --check` yourself.
- Never write credentials, tokens, or the Client ID into any file. The pre-commit hook runs `gitleaks`.
- Do not press keys that change playback when you try the TUI on a real setup, and do not restart the daemon (`scripts/install.sh --service --restart` stops playback): ask the user.
- Do not read what a real Spotify account shows (the output of `now`, `queue show`, `search` and the like, TUI screens) into an AI tool: Developer Terms IV.4. Use a fake server or made-up data; `cueferry doctor` and `--version` are fine.
- Do not compare this project with other projects in the docs.
- Tests are in English too (assertion messages, test data, expected text); `.cargo/config.toml` pins `CUEFERRY_LANG=en`. Japanese appears in a test only when the test is about Japanese (a `ja` translation, or full-width width).
- Comments in code are in English (the `///` help text of a clap option is the user-facing message, so it follows the message rules in `CONTRIBUTING.md`).
