## What and why

<!-- What changed and why. Link the issue if there is one. -->

## Checks

- [ ] Tests were written first and cover the change (`cargo test --workspace`)
- [ ] `cargo clippy --workspace --all-targets` and `cargo fmt --check` pass
- [ ] No secrets, tokens, or Client ID in the diff
- [ ] User-facing text is a message key (added to `locales/en/cueferry.ftl`), not a string in code
- [ ] `README.md`, `docs/` and `DESIGN.md` are updated if behavior or a rule changed

## Translations (only if you touched `locales/`)

- [ ] Keys and `{ $variables }` are unchanged, and `cargo test -p cueferry-i18n` passes
- [ ] A native speaker of the language has reviewed the text (say who, or say that it still needs one)
