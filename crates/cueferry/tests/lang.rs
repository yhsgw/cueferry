//! Switching the display language. The language is fixed per process, so the executable is started as a separate process to check.

use std::process::Command;

fn cueferry(lang_env: &[(&str, &str)], args: &[&str]) -> (String, String, i32) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_cueferry"));
    cmd.args(args)
        .env_remove("CUEFERRY_LANG")
        .env_remove("LC_ALL")
        .env_remove("LC_MESSAGES")
        .env_remove("LANG")
        .env("CUEFERRY_SOCKET", "/nonexistent/cueferry.sock")
        // Do not read the real saved language setting (~/.config/cueferry/lang).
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
        let (_, err, code) = cueferry(&env, &["playlist", "delete", "x"]);
        assert_eq!(code, 1);
        assert!(err.contains("requires --yes"), "{err}");
        assert!(!has_japanese(&err), "{err}");
    }
}

#[test]
fn japanese_from_lang_and_cueferry_lang_wins() {
    let (_, err, _) = cueferry(&[("LANG", "ja_JP.UTF-8")], &["playlist", "delete", "x"]);
    assert!(err.contains("--yes が必要です"), "{err}");
    let (_, err, _) = cueferry(
        &[("LANG", "ja_JP.UTF-8"), ("CUEFERRY_LANG", "en")],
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
        let (out, _, code) = cueferry(&[("CUEFERRY_LANG", "en")], &args);
        assert_eq!(code, 0);
        assert!(!has_japanese(&out), "{args:?}: {out}");
    }
}

#[test]
fn connection_error_is_localized() {
    let (_, err, code) = cueferry(&[("CUEFERRY_LANG", "en")], &["status"]);
    assert_eq!(code, 70);
    assert!(err.contains("Cannot connect to cueferryd"), "{err}");
    assert!(!has_japanese(&err), "{err}");
}
