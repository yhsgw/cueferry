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
- In code, never write a user-facing string directly: add a key to `locales/en/cueferry.ftl` (and to `ja` if you can) and use `t!("key", name = value)` (a `String`), `ts!("key")` (a `&'static str`, for a message without values), or `t_in!(lang, "key", ...)` (in a given language). The tests fail if a key used in code is missing from English, or if an English key is unused.

## Adding a TUI action

The key hints at the bottom of the TUI and the `?` launcher are both made from one table, `actions()` in `crates/cueferry/src/tui/actions.rs`. For a new key, add its handling in `tui/app.rs` (`run_normal_key`), then add one row to the table: the key as shown, the description (a message key), the key the launcher presses, and, if it should also show in the hints, which row and priority (a lower number is kept longer on a narrow screen). If the launcher should hide the row when it would do nothing for the selected row, add the case to `menu_applies` in `app.rs`.
