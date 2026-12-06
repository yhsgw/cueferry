# Contributing

## Adding or improving a translation

Every message the user sees (command output, errors, `--help`, the TUI) is a key in a catalog:

```
crates/cueferry-i18n/locales/
  en/cueferry.ftl   # the reference: every key exists here
  ja/cueferry.ftl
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

## Code

- Write the tests first, and run `cargo test --workspace`, `cargo clippy --workspace --all-targets` and `cargo fmt --check`.
- Write tests in English. `.cargo/config.toml` pins the display language of the tests to English, so assert on a stable part of the English message (for example `contains("not readable")`), not on a whole sentence. Use another language only to test that language: select it in the test (`with_lang(Lang::JA, ...)`), and keep the Japanese text to what the test is about (a translation, or the width of full-width characters).
- In code, never write a user-facing string directly: add a key to `locales/en/cueferry.ftl` (and to `ja` if you can) and use `t!("key", name = value)` (a `String`), `ts!("key")` (a `&'static str`, for a message without values), or `t_in!(lang, "key", ...)` (in a given language). The tests fail if a key used in code is missing from English, or if an English key is unused.

## Adding a TUI action

The key hints at the bottom of the TUI and the `?` launcher are both made from one table, `actions()` in `crates/cueferry/src/tui/actions.rs`. For a new key, add its handling in `tui/app.rs` (`run_normal_key`), then add one row to the table: the key as shown, the description (a message key), the key the launcher presses, and, if it should also show in the hints, which row and priority (a lower number is kept longer on a narrow screen). If the launcher should hide the row when it would do nothing for the selected row, add the case to `menu_applies` in `app.rs`.

## TUI code notes

- **Keys.** Normal-mode keys are handled in `run_normal_key` (`tui/app.rs`). Typing, the launcher and the playlist picker have their own handlers; their key hints are in `mode_hint_rows` (`tui/actions.rs`).
- **Fixed keys.** Keys that `keys.conf` cannot rebind are listed in `RESERVED` (`tui/keys.rs`). When you add a fixed key, add it there, to the test of that list, and to the README sentence about fixed keys. The arrow keys are always fixed.
- **Tabs.** The order is Home (`1`), Search (`2`), Queue (`3`), Library (`4`), Devices (`5`). The `Tab` enum, `goto`, the launcher rows (`actions.rs`), the tab bar (`ui.rs`) and the `tui-tab-*` messages must agree. `App::new()` starts on Search (many tests rely on it); `run` switches to Home with `start_on_home()`.
- **Request numbers.** `last_search_id` is one number for searches and for "open a list" requests: an answer whose number is not the latest is dropped. While a search is in flight (`search_pending`), closing a list (`close_list`) or pressing the key of the current tab does not move the number. Asking for a list (`begin_open`) supersedes a search in flight and clears `sent`, so the same term can be sent again. Do not split the number in two without a plan for stale answers: the single number fails safe (it may drop an answer, but never shows an old one).
- **Narrow screens.** Lines are cut by whole items (`fit_guide`, `visible_tabs`, the hint rows); wide characters count as two columns.
- **Spotify quota.** The quota is shared by the whole account. At start the TUI makes one request (the Home history); the discovery lists (`m` `t` `d` `w`) are fetched only when asked for.

## Trying the TUI against a real setup

- Run `cueferry tui` in a pseudo-terminal (for example `tmux new-session -d -x 100 -y 24 'cueferry tui'`, then `tmux capture-pane -p`). A bare `cueferry` only prints the help.
- Do not press keys that change playback (they make a real speaker play). Keys that only read (`m`, `v`, `G`, `q`, the number keys) are safe.
- To try "no daemon", "a failing request" or "a slow answer" without stopping the daemon, point `CUEFERRY_SOCKET` at a path that does not exist, or at a small proxy that forwards to the real socket and fails or delays one method. A UNIX socket path is limited to 108 characters, and the client refuses a symbolic link to a socket. Run the proxy in its own terminal session and remove it afterwards.
- To compare with the behavior before a change, build the old commit in a separate directory (`git worktree add`, with its own `CARGO_TARGET_DIR`).
- Changes to the TUI alone take effect with `cargo install --path crates/cueferry --locked`. Changes to the daemon or the IPC need the daemon to restart (`scripts/install.sh --service --restart`), which stops playback.
