# Contributing

## Adding or improving a translation

Every message the user sees (command output, errors, `--help`, the TUI) is a key in a catalog:

```
crates/cueferry-i18n/locales/
  en/cueferry.ftl   # the reference: every key exists here
  ja/cueferry.ftl
  ko/ es/ de/ fr/   # the other shipped languages
```

The catalogs use [Fluent](https://projectfluent.org/). A message looks like `key = text`; `{ $name }` is a value filled in by the program, and plurals and word order are handled in the text (see `ja` and `en` for examples).

### Add a language

1. Copy `locales/en/cueferry.ftl` to `locales/<code>/cueferry.ftl` (for example `locales/fr/cueferry.ftl`; use the language code, such as `fr` or `pt-br`, in lowercase).
2. Translate the values. Keep the keys and the `{ $variables }` exactly as they are. Set `lang-name` to the language's own name (it is shown in the TUI's language switch).
3. Register the file in `SOURCES` in `crates/cueferry-i18n/src/catalog.rs` (one line).
4. Run `cargo test -p cueferry-i18n`.

You do not have to translate everything: a key you leave out is shown in English. The tests only fail for mistakes: a key that English does not have, a `{ $variable }` that differs from English's, a syntax error, or a locale directory that is not registered.

Please have a native speaker review a translation before sending it.

### Rules for the text

- Key names are `<area>-<what>`, short (40 characters at most) and not a copy of the English text, so a key does not change when the wording does. The area says where the text is shown: `cmd-` (command output), `doctor-` (`cueferry doctor`), `tui-` (the TUI), `api-` (Spotify Web API errors), `auth-` (login and token errors), `ipc-` (client-daemon errors), `daemon-` (the daemon), `backend-` (the playback backend, Soloist), `err-` (shared errors). Do not add a number to tell two keys apart; say how they differ (`tui-hint-search`, `tui-hint-confirm`). Name `{ $variables }` by meaning (`path`, `message`, `seconds`).
- `--help` texts are the keys that start with `help-` (`help-<command words>`, and `help-<command words>--<argument>` for an argument).
- Keep `%t`, `%a` and similar format codes, command names, file paths, and environment variable names unchanged.
- The text is shown in a terminal: keep lines of the TUI short, and mind that wide characters (CJK) take two columns.

## Issues and pull requests

- Use the issue templates (a bug report asks for the output of `cueferry --version`). Never paste tokens, your Client ID, or a Soloist API key. Report a vulnerability privately (see `SECURITY.md`).
- A pull request should be small and say why. Fill in the checklist of the template: tests first, the three checks below, no secrets, and a review by a native speaker for translations.
- Be kind: see `CODE_OF_CONDUCT.md`.

## Code

- Write the tests first, and run `cargo test --workspace`, `cargo clippy --workspace --all-targets` and `cargo fmt --check`.
- Write tests in English. `.cargo/config.toml` pins the display language of the tests to English, so assert on a stable part of the English message (for example `contains("not readable")`), not on a whole sentence. Use another language only to test that language: select it in the test (`with_lang(Lang::JA, ...)`), and keep the Japanese text to what the test is about (a translation, or the width of full-width characters).
- In code, never write a user-facing string directly: add a key to `locales/en/cueferry.ftl` (and to `ja` if you can) and use `t!("key", name = value)` (a `String`), `ts!("key")` (a `&'static str`, for a message without values), or `t_in!(lang, "key", ...)` (in a given language). The tests fail if a key used in code is missing from English, or if an English key is unused.

## Running the tests

```
cargo test --workspace      # all tests (they use a fake Spotify and a fake Soloist; no real account is touched)
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --check
scripts/test-install.sh     # tests for the install script
scripts/test-uninstall.sh   # tests for the uninstall script
```

The tests run in English: `.cargo/config.toml` sets `CUEFERRY_LANG=en` for cargo, so they do not depend on your locale or saved setting.

## Trying the TUI with made-up data

`scripts/demo.sh` builds the source tree and opens its TUI on a demo daemon: the real request handlers over a fake Spotify (`crates/cueferryd/examples/demo_daemon`). It needs no account and no network, plays no sound, and does not touch your daemon or your settings, so every key is safe to press. Screens of the demo may be given to an AI-assisted tool. `scripts/demo.sh <command ...>` runs another command against it (`scripts/demo.sh cueferry now`).

- The player plays on by itself and follows every key; favorites, playlists and the queue can be changed. It all starts again the next time.
- There are lists longer than one page (Liked Songs, playlists, `Sample Mix`, followed artists), an empty playlist, one that belongs to someone else, a restricted device, a very long name and a full-width one.
- A search for `fail` answers with an error, and one with the word `slow` takes 3 seconds.
- It plays on "another device" (the Web API path). There is no fake Soloist in it: the tests in `crates/cueferryd/tests` cover that path.
- When the TUI calls a new endpoint, add it to `fake_spotify.rs` and a test to `crates/cueferryd/tests/demo_data.rs`. The data is made up: every name starts with one of the words listed there, with no images and no links.

## Recording the demo GIF

`docs/img/demo.gif` (in the README and `docs/tui.md`) is recorded against the demo daemon above. The example is not installed and not part of a release. To record it again, install [vhs](https://github.com/charmbracelet/vhs) with `ttyd` and `ffmpeg` (take them from their official releases and check the checksums), then run `scripts/record-demo.sh` from the repository root. The script is `contrib/demo/demo.tape`; keep the GIF under 1 MB and look at a few frames before you commit it: no real names, no personal information.

## Code map

```
crates/
  cueferry-i18n/   display language and the Fluent catalogs (locales/<lang>/cueferry.ftl)
  cueferry-proto/  the IPC contract: request/response/event types, error codes, the client, and what a Spotify URI may look like (`uri.rs`)
  cueferry-core/   Spotify side, used by the daemon only: OAuth/PKCE, tokens, the Web API client (src/api.rs and api/), and the cover image fetch and decode (src/cover.rs)
  cueferryd/       the daemon: socket server, request handlers (src/daemon.rs and daemon/), Soloist backend, MPRIS (Linux), Now Playing and media keys (macOS)
  cueferry/        the CLI and the TUI; no tokens, talks only to the daemon through cueferry-proto
```

Where things are:

- Every IPC method name is in one `match`: `Handler::handle` in `crates/cueferryd/src/daemon.rs`. Each arm is short or calls a handler method: playback and device switching in `daemon/playback.rs`, playlists, library, browsing and history in `daemon/library.rs`, parameter checks in `daemon/params.rs`.
- Web API calls are methods of `ApiClient` (`cueferry-core/src/api.rs`, with `api/player.rs`, `api/library.rs`, `api/discovery.rs`). The shared request path (token refresh on 401, no resend of a mutation) is `send` in `api.rs`.
- CLI: the clap definitions and the dispatch are in `crates/cueferry/src/lib.rs`; `login.rs`, `doctor.rs`, `observe.rs` (`now`, `watch`), `playlists.rs` and `output.rs` hold the rest. `view.rs` is the display copy of the playback state, shared by the CLI and the TUI.
- TUI: state and the request-number rules in `tui/app.rs`, keys in `tui/app/key_handlers.rs`, reading long lists page by page in `tui/app/paging.rs`, drawing in `tui/ui.rs`, the action table in `tui/actions.rs`, the I/O loop in `tui/mod.rs`.
- Tests: a unit test sits next to its module (`foo/tests.rs`). Integration tests are in `crates/cueferryd/tests/` (named by behavior; `common/` has the shared fixtures) and `crates/cueferry/tests/cli.rs`. They talk to a daemon over a real socket against a fake Spotify.

## Spotify URIs

What a playable, track or context URI looks like is decided in one place, `crates/cueferry-proto/src/uri.rs`. The daemon (validation), the Web API client (what it sends) and the TUI (which rows get an action) all call those functions. Do not write a prefix check of your own: a row the TUI offers must never be refused by the daemon. If Spotify changes the form of a URI, change it there and all three follow.

## Adding an IPC method (and a CLI command that uses it)

1. Write the test first, in the integration suite of that area, over a real socket: the success case, a bad parameter (`BadRequest`, and no request reaches Spotify), and the failure mapping.
2. Add the arm to `Handler::handle` and a handler method in the file of its area. Read parameters with the helpers in `daemon/params.rs` (`str_param`, `id_param`, `u32_param`, `opt_str`, ...); a parameter that is present but of the wrong type is an error, never a default. If the method calls Spotify, add the endpoint to `ApiClient` with its own test in `api/tests.rs`.
3. The caller chooses `Client::read` (retried once; use it for reads) or `Client::mutate` (never resent; use it for anything that changes state). Example: `playback.seek` takes `position_ms`; the CLI (`lib.rs`), the TUI (`tui/mod.rs`) and MPRIS (`cueferryd/src/mpris.rs`) each build that JSON, and `daemon/playback.rs` reads it.
4. For a CLI command: add the variant to `Cmd` in `lib.rs`, the arm to `run_with_env`, the `help-*` messages (see above), and a test in `crates/cueferry/tests/cli.rs`. Output goes through `output.rs` so `--json` and `--format` work the same everywhere.
5. Add the method to `DESIGN.md` §6 if it has a rule a client must know.

## Adding a TUI action

The key hints at the bottom of the TUI and the `?` launcher are both made from one table, `actions()` in `crates/cueferry/src/tui/actions.rs`. For a new key, add its handling in `run_normal_key` (`tui/app/key_handlers.rs`), then add one row to the table: the key as shown, the description (a message key), the key the launcher presses, and, if it should also show in the hints, which row and priority (a lower number is kept longer on a narrow screen). If the launcher should hide the row when it would do nothing for the selected row, add the case to `menu_applies` in `app.rs`.

## TUI code notes

- **Keys.** Normal-mode keys are handled in `run_normal_key` (`tui/app/key_handlers.rs`). Typing, the launcher and the playlist picker have their own handlers; their key hints are in `mode_hint_rows` (`tui/actions.rs`).
- **Fixed keys.** Keys that `keys.conf` cannot rebind are listed in `RESERVED` (`tui/keys.rs`). When you add a fixed key, add it there, to the test of that list, and to the sentence about fixed keys in `docs/configuration.md`. The arrow keys are always fixed.
- **Tabs.** The order is Home (`1`), Search (`2`), Queue (`3`), Library (`4`), Devices (`5`), and it is written once: `Tab::ALL` (`tui/app.rs`). The Tab key, the number keys, the tab bar and the launcher rows follow it, and `Tab::label` has the message keys. A new tab needs its variant, an entry in `Tab::ALL`, a `Tab::label` arm, a number key in `RESERVED` (a test checks this), a loader in `goto`, and its drawing in `ui.rs`. `App::new()` starts on Search (many tests rely on it); `run` switches to Home with `start_on_home()`.
- **Request numbers.** `last_search_id` is one number for searches and for "open a list" requests: an answer whose number is not the latest is dropped. While a search is in flight (`search_pending`), closing a list (`close_list`) or pressing the key of the current tab does not move the number. Asking for a list (`begin_open`) supersedes a search in flight and clears `sent`, so the same term can be sent again. Do not split the number in two without a plan for stale answers: the single number fails safe (it may drop an answer, but never shows an old one).
- **Narrow screens.** Lines are cut by whole items (`fit_guide`, `visible_tabs`, the hint rows); wide characters count as two columns.
- **The cover and the setup guide.** The cover is placed by `Painter` (`tui/cover.rs`) *after* a frame is drawn and only when it changed; ratatui must draw nothing in its cells, so the player reserves them (`draw_now_playing`). A resize or the language picker removes it. The setup guide is `Cmd::Diagnose` (`on_guide_tick`, separate from `on_tick`): it asks only while playback is blocked.
- **Spotify quota.** The quota is shared by the whole account. At start the TUI makes one request (the Home history); your top artists (Library `t`) are fetched only when asked for.

## Trying the TUI against a real setup

- Run `cueferry tui` in a pseudo-terminal (for example `tmux new-session -d -x 100 -y 24 'cueferry tui'`, then `tmux capture-pane -p`). A bare `cueferry` only prints the help.
- The cover needs a terminal with Kitty graphics (kitty, WezTerm, Ghostty) outside tmux; in a test pseudo-terminal, set `TERM=xterm-kitty` and look for the `\x1b_G` sequences in the raw output instead of the screen.
- Do not press keys that change playback (they make a real speaker play). Keys that only read (`t`, `G`, `q`, the number keys) are safe.
- Do not give what a real account shows (screens, command output, names, URIs) to an AI-assisted development tool: Spotify's Developer Terms (IV.4) forbid it. To work with such a tool, use a fake server or made-up data.
- To try "no daemon", "a failing request" or "a slow answer" without stopping the daemon, point `CUEFERRY_SOCKET` at a path that does not exist, or at a small proxy that forwards to the real socket and fails or delays one method. A UNIX socket path is limited to 108 characters, and the client refuses a symbolic link to a socket. Run the proxy in its own terminal session and remove it afterwards.
- To compare with the behavior before a change, build the old commit in a separate directory (`git worktree add`, with its own `CARGO_TARGET_DIR`).
- Changes to the TUI alone take effect with `cargo install --path crates/cueferry --locked`. Changes to the daemon or the IPC need the daemon to restart (`scripts/install.sh --service --restart`), which stops playback.

## For maintainers: repository settings

The repository is set up with squash-only merges, a ruleset for `main` (a pull request, the `test` and `secrets` checks, no force push or deletion, linear history) and for `v*` tags, private vulnerability reporting, Dependabot alerts, secret scanning with push protection, and Actions limited to GitHub's own actions with approval for outside contributors. While there is one maintainer the admin role may bypass the ruleset; remove the bypass when there is a second one. `audit` runs on every pull request and weekly, but is not a required check on purpose: it takes about six minutes, and a new advisory against an unchanged dependency tree would block unrelated changes.
