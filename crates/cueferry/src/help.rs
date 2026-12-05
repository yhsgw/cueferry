//! The `--help` texts come from the message catalogs: the key is `help-<command words>[--<argument>]`
//! (`help-cueferry` for the top level, `help-playlist-add--position` for the `position` argument of `playlist add`).

use clap::Command;

/// The catalog key for a command path (`playlist add`) or an argument (`playlist add#position`).
fn key(path: &str) -> String {
    let (cmd, arg) = path.split_once('#').unwrap_or((path, ""));
    let words = cmd.split_whitespace().collect::<Vec<_>>().join("-");
    let base = if words.is_empty() {
        "help-cueferry".to_string()
    } else {
        format!("help-{words}")
    };
    if arg.is_empty() {
        base
    } else {
        format!("{base}--{}", arg.replace('_', "-"))
    }
}

/// The text for the current language (English where it is not translated), or `None` if there is none.
fn lookup(path: &str) -> Option<String> {
    let k = key(path);
    let text = cueferry_i18n::t(&k, None);
    (text != k).then_some(text)
}

/// Replace the command definitions' descriptions with the catalog texts for the current language.
pub fn apply(mut cmd: Command, path: &str) -> Command {
    if let Some(t) = lookup(path) {
        cmd = cmd.about(t).long_about(None::<&str>);
    }
    let args: Vec<String> = cmd
        .get_arguments()
        .map(|a| a.get_id().to_string())
        .collect();
    for a in args {
        if let Some(t) = lookup(&format!("{path}#{a}")) {
            cmd = cmd.mut_arg(a, |x| x.help(t));
        }
    }
    let subs: Vec<String> = cmd
        .get_subcommands()
        .map(|c| c.get_name().to_string())
        .collect();
    for name in subs {
        let child = if path.is_empty() {
            name.clone()
        } else {
            format!("{path} {name}")
        };
        cmd = cmd.mut_subcommand(name, |sc| apply(sc, &child));
    }
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    /// Every command and argument path of the command tree (without clap's own `help`).
    fn paths(cmd: &Command, path: &str, out: &mut Vec<(String, bool)>) {
        out.push((path.to_string(), true));
        for a in cmd.get_arguments() {
            let id = a.get_id().as_str();
            if id != "help" && id != "version" {
                out.push((format!("{path}#{id}"), false));
            }
        }
        for sc in cmd.get_subcommands() {
            if sc.get_name() == "help" {
                continue;
            }
            let child = if path.is_empty() {
                sc.get_name().to_string()
            } else {
                format!("{path} {}", sc.get_name())
            };
            paths(sc, &child, out);
        }
    }

    fn all_paths() -> Vec<(String, bool)> {
        let mut v = Vec::new();
        paths(&<crate::Cli as clap::CommandFactory>::command(), "", &mut v);
        v
    }

    #[test]
    fn keys_follow_the_naming_rule() {
        assert_eq!(key(""), "help-cueferry");
        assert_eq!(key("tui"), "help-tui");
        assert_eq!(key("playlist add"), "help-playlist-add");
        assert_eq!(key("playlist add#position"), "help-playlist-add--position");
        assert_eq!(key("#json"), "help-cueferry--json");
        assert_eq!(key("search#min_len"), "help-search--min-len");
    }

    /// A command without a description would show nothing in `--help`.
    #[test]
    fn every_command_has_a_help_text_in_english() {
        let en = cueferry_i18n::catalog::embedded();
        let missing: Vec<_> = all_paths()
            .into_iter()
            .filter(|(_, is_cmd)| *is_cmd)
            .map(|(p, _)| key(&p))
            .filter(|k| en.keys("en").binary_search(k).is_err())
            .collect();
        assert!(
            missing.is_empty(),
            "missing help keys in locales/en: {missing:?}"
        );
    }

    /// A key that matches no command or argument is a leftover (a renamed command, a typo).
    #[test]
    fn no_help_key_is_stale() {
        let known: BTreeSet<String> = all_paths().iter().map(|(p, _)| key(p)).collect();
        let stale: Vec<_> = cueferry_i18n::catalog::embedded()
            .keys("en")
            .into_iter()
            .filter(|k| k.starts_with("help-") && !known.contains(k))
            .collect();
        assert!(stale.is_empty(), "help keys that match nothing: {stale:?}");
    }
}
