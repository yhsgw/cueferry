//! Switching the display language. The language is fixed per process, so the executable is started as a separate process to check.

use std::process::Command;

fn headspot(lang_env: &[(&str, &str)], args: &[&str]) -> (String, String, i32) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_headspot"));
    cmd.args(args)
        .env_remove("HEADSPOT_LANG")
        .env_remove("LC_ALL")
        .env_remove("LC_MESSAGES")
        .env_remove("LANG")
        .env("HEADSPOT_SOCKET", "/nonexistent/headspot.sock")
        // Do not read the real saved language setting (~/.config/headspot/lang).
        .env("XDG_CONFIG_HOME", "/nonexistent/config");
    for (k, v) in lang_env {
        cmd.env(k, v);
    }
    let o = cmd.output().unwrap();
    (
        String::from_utf8_lossy(&o.stdout).into_owned(),
        String::from_utf8_lossy(&o.stderr).into_owned(),
        o.status.code().unwrap_or(-1),
    )
}

fn has_japanese(s: &str) -> bool {
    s.chars()
        .any(|c| ('\u{3040}'..='\u{30ff}').contains(&c) || ('\u{4e00}'..='\u{9fff}').contains(&c))
}

#[test]
fn english_when_unset_or_c_locale() {
    for env in [vec![], vec![("LANG", "C")], vec![("LANG", "en_US.UTF-8")]] {
        let (_, err, code) = headspot(&env, &["playlist", "delete", "x"]);
        assert_eq!(code, 1);
        assert!(err.contains("requires --yes"), "{err}");
        assert!(!has_japanese(&err), "{err}");
    }
}

#[test]
fn japanese_from_lang_and_headspot_lang_wins() {
    let (_, err, _) = headspot(&[("LANG", "ja_JP.UTF-8")], &["playlist", "delete", "x"]);
    assert!(err.contains("--yes が必要です"), "{err}");
    let (_, err, _) = headspot(
        &[("LANG", "ja_JP.UTF-8"), ("HEADSPOT_LANG", "en")],
        &["playlist", "delete", "x"],
    );
    assert!(err.contains("requires --yes"), "{err}");
}

#[test]
fn help_is_fully_english_in_english() {
    for args in [
        vec!["--help"],
        vec!["playlist", "--help"],
        vec!["playlist", "add", "--help"],
        vec!["search", "--help"],
        vec!["device", "use", "--help"],
    ] {
        let (out, _, code) = headspot(&[("HEADSPOT_LANG", "en")], &args);
        assert_eq!(code, 0);
        assert!(!has_japanese(&out), "{args:?}: {out}");
    }
}

#[test]
fn connection_error_is_localized() {
    let (_, err, code) = headspot(&[("HEADSPOT_LANG", "en")], &["status"]);
    assert_eq!(code, 70);
    assert!(err.contains("Cannot connect to headspotd"), "{err}");
    assert!(!has_japanese(&err), "{err}");
}
