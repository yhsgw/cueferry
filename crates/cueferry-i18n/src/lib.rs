//! cueferry-i18n: choosing the display language and the message (no dependencies; shared by `cueferry` and `cueferryd`).
//!
//! Precedence: `CUEFERRY_LANG` > the saved setting (the TUI's `L`; `~/.config/cueferry/lang`) > `LC_ALL` > `LC_MESSAGES` > `LANG`
//! (for environment variables, the first one that is set and non-empty is used).
//! A value starting with `ja` means Japanese; anything else (including `C`/`POSIX`) or unset means English.
//! To add a language, add a value to `Lang` and fix the callers of `tr` (the compiler shows what is missed).

pub mod catalog;

use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    Ja,
    En,
}

impl Lang {
    /// The selectable languages (in switching order).
    pub const ALL: [Lang; 2] = [Lang::Ja, Lang::En];

    /// The next language when switching (after the last comes the first).
    pub fn next(self) -> Lang {
        let i = Self::ALL.iter().position(|l| *l == self).unwrap_or(0);
        Self::ALL[(i + 1) % Self::ALL.len()]
    }

    /// The language's own name (used in the switching hint; the same whichever language is shown).
    pub fn native_name(self) -> &'static str {
        match self {
            Lang::Ja => "日本語",
            Lang::En => "English",
        }
    }

    /// A short name sent over IPC.
    pub fn code(self) -> &'static str {
        match self {
            Lang::Ja => "ja",
            Lang::En => "en",
        }
    }

    /// The inverse of `code`. An unknown name gives `None` (the caller falls back to the default).
    pub fn from_code(code: &str) -> Option<Lang> {
        match code {
            "ja" => Some(Lang::Ja),
            "en" => Some(Lang::En),
            _ => None,
        }
    }
}

tokio::task_local! {
    /// The language of the request being handled. `cueferryd` uses it to build each response in the sender's language.
    static SCOPED: Lang;
}

/// Make the language `lang` only while `f` runs (`lang()` and `tr` follow it).
/// It is not inherited by tasks newly spawned inside `f`.
pub async fn with_lang<F: Future>(lang: Lang, f: F) -> F::Output {
    SCOPED.scope(lang, f).await
}

/// Decide the language from a locale string (`ja_JP.UTF-8`, `en_US`, `C`, and so on).
pub fn parse(locale: &str) -> Lang {
    let l = locale.trim().to_ascii_lowercase();
    if l == "ja" || l.starts_with("ja_") || l.starts_with("ja.") || l.starts_with("ja-") {
        Lang::Ja
    } else {
        Lang::En
    }
}

/// Decide the language from a function that looks up environment variables (the lookup can be replaced for tests). It ignores the saved setting.
pub fn detect_with(get: impl Fn(&str) -> Option<String>) -> Lang {
    detect_with_saved(get, None)
}

/// Decide the language from the environment and the saved setting. `CUEFERRY_LANG` has top priority, then the saved setting.
pub fn detect_with_saved(get: impl Fn(&str) -> Option<String>, saved: Option<Lang>) -> Lang {
    let set = |key: &str| get(key).filter(|v| !v.trim().is_empty());
    if let Some(v) = set("CUEFERRY_LANG") {
        return parse(&v);
    }
    if let Some(l) = saved {
        return l;
    }
    for key in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Some(v) = set(key) {
            return parse(&v);
        }
    }
    Lang::En
}

/// The location of the settings file (`$XDG_CONFIG_HOME/cueferry/lang`, or `~/.config/cueferry/lang` if unset).
pub fn config_path_with(get: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let nonempty = |k: &str| get(k).filter(|v| !v.is_empty());
    let base = match nonempty("XDG_CONFIG_HOME") {
        Some(x) => PathBuf::from(x),
        None => PathBuf::from(nonempty("HOME")?).join(".config"),
    };
    Some(base.join("cueferry/lang"))
}

pub fn config_path() -> Option<PathBuf> {
    config_path_with(|k| std::env::var(k).ok())
}

/// Read the settings file. `None` if it is absent, unreadable, or has an unknown value.
pub fn read_saved_from(path: &Path) -> Option<Lang> {
    Lang::from_code(std::fs::read_to_string(path).ok()?.trim())
}

/// Write the language to the settings file (creating the directory if needed).
pub fn save_to(path: &Path, lang: Lang) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, format!("{}\n", lang.code()))
}

/// Save to the settings file (the location is `config_path`).
pub fn save(lang: Lang) -> std::io::Result<()> {
    let path = config_path()
        .ok_or_else(|| std::io::Error::other("neither XDG_CONFIG_HOME nor HOME is set"))?;
    save_to(&path, lang)
}

/// The process language (0 is undecided, 1 is Japanese, 2 is English).
static PROCESS_LANG: AtomicU8 = AtomicU8::new(0);

/// The process language. Decided on the first call from the environment and the saved setting. It can be changed with `set_process_lang`.
pub fn process_lang() -> Lang {
    match PROCESS_LANG.load(Ordering::Relaxed) {
        1 => Lang::Ja,
        2 => Lang::En,
        _ => {
            let saved = config_path().and_then(|p| read_saved_from(&p));
            let l = detect_with_saved(|k| std::env::var(k).ok(), saved);
            set_process_lang(l);
            l
        }
    }
}

/// Change the process language (the TUI's switch). It applies to later `lang()` and `tr` calls.
pub fn set_process_lang(lang: Lang) {
    let v = match lang {
        Lang::Ja => 1,
        Lang::En => 2,
    };
    PROCESS_LANG.store(v, Ordering::Relaxed);
}

/// The current language. Inside `with_lang`, that language; otherwise the process language.
pub fn lang() -> Lang {
    SCOPED.try_with(|l| *l).unwrap_or_else(|_| process_lang())
}

/// Return the string that matches the current language.
pub fn tr<'a>(ja: &'a str, en: &'a str) -> &'a str {
    tr_in(lang(), ja, en)
}

/// Return the string for a given language (for example, to guide the user in the new language right after switching).
pub fn tr_in<'a>(lang: Lang, ja: &'a str, en: &'a str) -> &'a str {
    match lang {
        Lang::Ja => ja,
        Lang::En => en,
    }
}

/// The `format!` version. Write the format separately for each language (the word order differs, so pass the arguments to both).
///
/// `tr!("{}を開く", "Open {}", name)`
#[macro_export]
macro_rules! tr {
    ($ja:literal, $en:literal $(, $arg:expr)* $(,)?) => {
        match $crate::lang() {
            $crate::Lang::Ja => format!($ja $(, $arg)*),
            $crate::Lang::En => format!($en $(, $arg)*),
        }
    };
}

/// Look up a catalog message in the current language (English fallback; the key itself if unknown).
/// Prefer the `t!` macro.
pub fn t(key: &str, args: Option<&catalog::FluentArgs>) -> String {
    catalog::embedded().format(lang().code(), key, args)
}

/// A message without arguments as a `&'static str` (for places that need `&str`, such as tuples of labels).
/// Each (language, key) is formatted once and kept for the life of the process. Prefer the `ts!` macro.
pub fn ts(key: &'static str) -> &'static str {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<HashMap<(&'static str, &'static str), &'static str>>> =
        OnceLock::new();
    let code = lang().code();
    let mut cache = CACHE
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    cache
        .entry((code, key))
        .or_insert_with(|| Box::leak(t(key, None).into_boxed_str()))
}

/// `ts!("key")`: see `ts`.
#[macro_export]
macro_rules! ts {
    ($key:literal) => {
        $crate::ts($key)
    };
}

/// `t!("greet", name = who)`: a catalog message in the current language.
#[macro_export]
macro_rules! t {
    ($key:literal) => {
        $crate::t($key, None)
    };
    ($key:literal, $($name:ident = $value:expr),+ $(,)?) => {{
        let mut args = $crate::catalog::FluentArgs::new();
        $(args.set(stringify!($name), {
            #[allow(unused_imports)]
            use $crate::catalog::{ViaDisplay, ViaToArg};
            (&$crate::catalog::Wrap(&$value)).via()
        });)+
        $crate::t($key, Some(&args))
    }};
}

/// Like `t`, but in the given language (for example, to guide the user in the new language right after switching).
pub fn t_in(lang: Lang, key: &str, args: Option<&catalog::FluentArgs>) -> String {
    catalog::embedded().format(lang.code(), key, args)
}

/// `t_in!(lang, "key", name = value)`: see `t_in`.
#[macro_export]
macro_rules! t_in {
    ($lang:expr, $key:literal) => {
        $crate::t_in($lang, $key, None)
    };
    ($lang:expr, $key:literal, $($name:ident = $value:expr),+ $(,)?) => {{
        let mut args = $crate::catalog::FluentArgs::new();
        $(args.set(stringify!($name), {
            #[allow(unused_imports)]
            use $crate::catalog::{ViaDisplay, ViaToArg};
            (&$crate::catalog::Wrap(&$value)).via()
        });)+
        $crate::t_in($lang, $key, Some(&args))
    }};
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let m: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        move |k| m.get(k).cloned()
    }

    #[test]
    fn parses_locale_names() {
        assert_eq!(parse("ja_JP.UTF-8"), Lang::Ja);
        assert_eq!(parse("ja"), Lang::Ja);
        assert_eq!(parse("JA_jp"), Lang::Ja);
        assert_eq!(parse("ja-JP"), Lang::Ja);
        assert_eq!(parse("en_US.UTF-8"), Lang::En);
        assert_eq!(parse("C"), Lang::En);
        assert_eq!(parse("POSIX"), Lang::En);
        assert_eq!(parse(""), Lang::En);
        // Do not treat another language that merely starts with "ja" as Japanese.
        assert_eq!(parse("jam_XX"), Lang::En);
    }

    #[test]
    fn unset_means_english() {
        assert_eq!(detect_with(env(&[])), Lang::En);
    }

    #[test]
    fn cueferry_lang_wins_over_everything() {
        let g = env(&[
            ("CUEFERRY_LANG", "en"),
            ("LC_ALL", "ja_JP.UTF-8"),
            ("LANG", "ja_JP.UTF-8"),
        ]);
        assert_eq!(detect_with(g), Lang::En);
        let g = env(&[("CUEFERRY_LANG", "ja"), ("LANG", "en_US.UTF-8")]);
        assert_eq!(detect_with(g), Lang::Ja);
    }

    #[test]
    fn follows_posix_precedence() {
        let g = env(&[
            ("LC_ALL", "en_US"),
            ("LC_MESSAGES", "ja_JP"),
            ("LANG", "ja_JP"),
        ]);
        assert_eq!(detect_with(g), Lang::En);
        let g = env(&[("LC_MESSAGES", "ja_JP"), ("LANG", "en_US")]);
        assert_eq!(detect_with(g), Lang::Ja);
        let g = env(&[("LANG", "ja_JP.UTF-8")]);
        assert_eq!(detect_with(g), Lang::Ja);
    }

    #[test]
    fn saved_setting_sits_between_cueferry_lang_and_the_locale() {
        let g = env(&[("LANG", "en_US")]);
        assert_eq!(detect_with_saved(g, Some(Lang::Ja)), Lang::Ja);
        let g = env(&[("CUEFERRY_LANG", "en"), ("LANG", "ja_JP")]);
        assert_eq!(detect_with_saved(g, Some(Lang::Ja)), Lang::En);
        let g = env(&[("LANG", "ja_JP")]);
        assert_eq!(detect_with_saved(g, None), Lang::Ja);
        assert_eq!(detect_with_saved(env(&[]), None), Lang::En);
    }

    #[test]
    fn languages_cycle() {
        assert_eq!(Lang::Ja.next(), Lang::En);
        assert_eq!(Lang::En.next(), Lang::Ja);
        let mut l = Lang::Ja;
        for _ in 0..Lang::ALL.len() {
            l = l.next();
        }
        assert_eq!(l, Lang::Ja);
    }

    #[test]
    fn config_path_follows_xdg_then_home() {
        let p = config_path_with(env(&[("XDG_CONFIG_HOME", "/x"), ("HOME", "/h")]));
        assert_eq!(p, Some(PathBuf::from("/x/cueferry/lang")));
        let p = config_path_with(env(&[("XDG_CONFIG_HOME", ""), ("HOME", "/h")]));
        assert_eq!(p, Some(PathBuf::from("/h/.config/cueferry/lang")));
        assert_eq!(config_path_with(env(&[])), None);
    }

    #[test]
    fn saved_setting_round_trips_and_bad_files_are_ignored() {
        let dir = std::env::temp_dir().join(format!("cueferry-i18n-test-{}", std::process::id()));
        let path = dir.join("cueferry/lang");
        assert_eq!(read_saved_from(&path), None);
        for l in Lang::ALL {
            save_to(&path, l).unwrap();
            assert_eq!(read_saved_from(&path), Some(l));
        }
        std::fs::write(&path, "fr\n").unwrap();
        assert_eq!(read_saved_from(&path), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn empty_values_are_skipped() {
        let g = env(&[("CUEFERRY_LANG", ""), ("LC_ALL", "  "), ("LANG", "ja_JP")]);
        assert_eq!(detect_with(g), Lang::Ja);
    }

    #[tokio::test]
    async fn scope_overrides_and_restores() {
        let outer = lang();
        let other = if outer == Lang::Ja {
            Lang::En
        } else {
            Lang::Ja
        };
        with_lang(other, async {
            assert_eq!(lang(), other);
            assert_eq!(tr("あ", "a"), if other == Lang::Ja { "あ" } else { "a" });
            let s = tr!("{}曲", "{} tracks", 2);
            assert_eq!(
                s,
                if other == Lang::Ja {
                    "2曲"
                } else {
                    "2 tracks"
                }
            );
            // For nesting, the inner one wins.
            with_lang(outer, async { assert_eq!(lang(), outer) }).await;
            assert_eq!(lang(), other);
        })
        .await;
        assert_eq!(lang(), outer);
    }

    #[tokio::test]
    async fn scopes_are_independent_between_concurrent_tasks() {
        let a = tokio::spawn(with_lang(Lang::Ja, async {
            tokio::task::yield_now().await;
            lang()
        }));
        let b = tokio::spawn(with_lang(Lang::En, async {
            tokio::task::yield_now().await;
            lang()
        }));
        assert_eq!((a.await.unwrap(), b.await.unwrap()), (Lang::Ja, Lang::En));
    }

    #[test]
    fn codes_round_trip() {
        for l in [Lang::Ja, Lang::En] {
            assert_eq!(Lang::from_code(l.code()), Some(l));
        }
        assert_eq!(Lang::from_code("fr"), None);
        assert_eq!(Lang::from_code(""), None);
    }

    #[test]
    fn t_macro_reads_the_catalog_in_the_current_language() {
        let want = if lang() == Lang::Ja {
            "日本語"
        } else {
            "English"
        };
        assert_eq!(t!("lang-name"), want);
        assert_eq!(t!("no-such-key"), "no-such-key");
    }

    #[test]
    fn t_args_accept_display_values_and_keep_numbers() {
        // `lang-name` has no variables, so extra args are ignored; this checks that the conversions compile and run.
        let err = std::io::Error::other("boom");
        let path = std::path::Path::new("/x");
        let _ = t!(
            "lang-name",
            e = err,
            p = path.display(),
            n = 3usize,
            s = "x",
            o = String::new()
        );
    }

    #[test]
    fn ts_returns_a_static_str_that_follows_the_language() {
        let ja = with_lang(Lang::Ja, async { ts!("lang-name") });
        let en = with_lang(Lang::En, async { ts!("lang-name") });
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let (ja, en) = rt.block_on(async { (ja.await, en.await) });
        assert_eq!((ja, en), ("日本語", "English"));
        assert_eq!(ts!("no-such-key"), "no-such-key");
    }

    #[test]
    fn tr_and_macro_agree_with_current_lang() {
        let (ja, en) = ("こんにちは", "hello");
        let want = if lang() == Lang::Ja { ja } else { en };
        assert_eq!(tr(ja, en), want);
        let s = tr!("{}曲", "{} tracks", 3);
        assert_eq!(
            s,
            if lang() == Lang::Ja {
                "3曲"
            } else {
                "3 tracks"
            }
        );
    }
}
