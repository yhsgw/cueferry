//! Every message key used in the code exists in the English catalog, and every English key is used.

use cueferry_i18n::catalog::embedded;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            rust_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

/// Keys written as the first string literal of `t!(`, `ts!(` or after the language of `t_in!(`.
fn used_keys() -> BTreeSet<String> {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut files = Vec::new();
    for c in std::fs::read_dir(&crates).unwrap() {
        let c = c.unwrap().path();
        // This crate's own tests use made-up keys on purpose.
        if c.file_name().is_some_and(|n| n == "cueferry-i18n") {
            continue;
        }
        for d in ["src", "tests"] {
            if c.join(d).is_dir() {
                rust_files(&c.join(d), &mut files);
            }
        }
    }
    let mut keys = BTreeSet::new();
    for f in files {
        let src = std::fs::read_to_string(&f).unwrap();
        for (i, _) in src
            .match_indices("t!(")
            .chain(src.match_indices("ts!("))
            .chain(src.match_indices("t_in!("))
        {
            // Only real macro calls (not `assert!(`, `format!(` ...): the char before must not be an identifier char
            // other than the `s` of `ts!` / `_in` of `t_in!`.
            let head = &src[..i];
            let name_start = head
                .rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .map_or(0, |p| p + 1);
            let name = &src[name_start..i + src[i..].find('!').unwrap()];
            if !matches!(name, "t" | "ts" | "t_in") {
                continue;
            }
            let rest = &src[i + src[i..].find('(').unwrap() + 1..];
            let rest = if name == "t_in" {
                &rest[rest.find(',').unwrap() + 1..]
            } else {
                rest
            };
            let rest = rest.trim_start();
            if let Some(r) = rest.strip_prefix('"') {
                keys.insert(r[..r.find('"').unwrap()].to_string());
            }
        }
    }
    keys
}

#[test]
fn every_used_key_exists_in_english() {
    let en = embedded();
    let used = used_keys();
    assert!(
        used.len() > 100,
        "the scan found too few keys: {}",
        used.len()
    );
    let missing: Vec<_> = used
        .iter()
        .filter(|k| en.format("en", k, None) == **k)
        .collect();
    assert!(
        missing.is_empty(),
        "keys used in code but missing from locales/en: {missing:?}"
    );
}

#[test]
fn every_english_key_is_used() {
    let used = used_keys();
    let unused: Vec<_> = embedded()
        .keys("en")
        .into_iter()
        // `help-*` keys are built from the command tree (checked in cueferry/src/help.rs).
        .filter(|k| k != "lang-name" && !k.starts_with("help-") && !used.contains(k))
        .collect();
    assert!(
        unused.is_empty(),
        "keys in locales/en that no code uses: {unused:?}"
    );
}

/// Key names are `<area>-<what>`: the area says where the text is shown (see CONTRIBUTING.md).
#[test]
fn every_key_starts_with_a_known_area_and_is_short() {
    const AREAS: [&str; 11] = [
        "cmd-", "doctor-", "tui-", "api-", "auth-", "ipc-", "daemon-", "backend-", "err-", "help-",
        "lang-",
    ];
    let bad: Vec<_> = embedded()
        .keys("en")
        .into_iter()
        .filter(|k| !AREAS.iter().any(|a| k.starts_with(a)) || k.len() > 40)
        .collect();
    assert!(
        bad.is_empty(),
        "keys with an unknown area or longer than 40 characters: {bad:?}"
    );
}
