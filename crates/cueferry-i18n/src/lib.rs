//! cueferry-i18n: choosing the display language and the message (no dependencies; shared by `cueferry` and `cueferryd`).
//!
//! Precedence: `CUEFERRY_LANG` > the saved setting (the TUI's `L`; `~/.config/cueferry/lang`) > `LC_ALL` > `LC_MESSAGES` > `LANG`
//! (for environment variables, the first one that is set and non-empty is used).
//! A value starting with `ja` means Japanese; anything else (including `C`/`POSIX`) or unset means English.
//! Messages live in the catalogs (`locales/<code>/cueferry.ftl`, see `catalog`); use `t!`, `ts!` and `t_in!`.

pub mod catalog;

use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::RwLock;

/// A display language: the code of one of the embedded catalogs (`catalog::SOURCES`).
/// Adding a language needs no change here: a new catalog is picked up by `all`, `from_code` and `parse`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Lang(&'static str);

impl Lang {
    /// English: the reference language and the fallback.
    pub const EN: Lang = Lang("en");
    /// Japanese.
    pub const JA: Lang = Lang("ja");

    /// The selectable languages (in the order of `catalog::SOURCES`).
    pub fn all() -> Vec<Lang> {
        catalog::SOURCES.iter().map(|(c, _)| Lang(c)).collect()
    }

    /// The languages in the order a language list shows them: English first, the others by code.
    pub fn picker_order() -> Vec<Lang> {
        let mut all = Self::all();
        all.sort_by_key(|l| (l.code() != "en", l.code()));
        all
    }

    /// The language's own name (used in the switching hint; the same whichever language is shown).
    pub fn native_name(self) -> String {
        catalog::embedded().name_of(self.0)
    }

    /// A short name sent over IPC (`ja`, `pt-br`, ...).
    pub fn code(self) -> &'static str {
        self.0
    }

    /// The inverse of `code`. A name without a catalog gives `None` (the caller falls back to the default).
    pub fn from_code(code: &str) -> Option<Lang> {
        catalog::SOURCES
            .iter()
            .find(|(c, _)| *c == code)
            .map(|(c, _)| Lang(c))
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

/// Decide the language from a locale string (`ja_JP.UTF-8`, `pt-BR`, `en_US`, `C`, and so on):
/// the exact name, then its primary language, among the embedded catalogs; English if none matches.
pub fn parse(locale: &str) -> Lang {
    catalog::embedded()
        .resolve(locale)
        .and_then(|c| Lang::from_code(&c))
        .unwrap_or(Lang::EN)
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
    Lang::EN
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
    write_setting(path, lang.code())
}

/// Write a settings file of one line that only the user can read (creating the directory if needed).
pub fn write_setting(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
    if let Some(dir) = path.parent() {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
    }
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    // `mode` applies only when the file is created; tighten one that already exists.
    f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    writeln!(f, "{text}")
}

/// Save to the settings file (the location is `config_path`).
pub fn save(lang: Lang) -> std::io::Result<()> {
    let path = config_path()
        .ok_or_else(|| std::io::Error::other("neither XDG_CONFIG_HOME nor HOME is set"))?;
    save_to(&path, lang)
}

/// The process language (`None` until decided).
static PROCESS_LANG: RwLock<Option<Lang>> = RwLock::new(None);

/// The process language. Decided on the first call from the environment and the saved setting. It can be changed with `set_process_lang`.
pub fn process_lang() -> Lang {
    let current = *PROCESS_LANG.read().unwrap_or_else(|e| e.into_inner());
    current.unwrap_or_else(|| {
        let saved = config_path().and_then(|p| read_saved_from(&p));
        let l = detect_with_saved(|k| std::env::var(k).ok(), saved);
        set_process_lang(l);
        l
    })
}

/// Change the process language (the TUI's switch). It applies to later `lang()` and `t!` calls.
pub fn set_process_lang(lang: Lang) {
    *PROCESS_LANG.write().unwrap_or_else(|e| e.into_inner()) = Some(lang);
}

/// The current language. Inside `with_lang`, that language; otherwise the process language.
pub fn lang() -> Lang {
    SCOPED.try_with(|l| *l).unwrap_or_else(|_| process_lang())
}

/// Look up a catalog message in the current language (English fallback; the key itself if unknown).
/// Prefer the `t!` macro.
pub fn t(key: &str, args: Option<&catalog::FluentArgs>) -> String {
    catalog::embedded().format(lang().code(), key, args)
}

/// A message without arguments as a `&'static str` (for places that need `&str`, such as tuples of labels).
/// Each (language, key) is formatted once and kept for the life of the process. Prefer the `ts!` macro.
pub fn ts(key: &'static str) -> &'static str {
    ts_in(lang(), key)
}

/// `ts` in a given language. The language is read once, so a switch while this runs cannot store one language's text
/// under another language's key.
pub fn ts_in(lang: Lang, key: &'static str) -> &'static str {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<HashMap<(&'static str, &'static str), &'static str>>> =
        OnceLock::new();
    let code = lang.code();
    let mut cache = CACHE
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    cache
        .entry((code, key))
        .or_insert_with(|| Box::leak(t_in(lang, key, None).into_boxed_str()))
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
    fn the_picker_lists_english_first_and_the_rest_by_code() {
        let order = Lang::picker_order();
        assert_eq!(order[0], Lang::EN, "English first");
        let rest: Vec<&str> = order[1..].iter().map(|l| l.code()).collect();
        let mut sorted = rest.clone();
        sorted.sort();
        assert_eq!(rest, sorted, "the others by code");
        // The same set as `all`, each once.
        let mut a: Vec<&str> = Lang::all().iter().map(|l| l.code()).collect();
        let mut b: Vec<&str> = order.iter().map(|l| l.code()).collect();
        a.sort();
        b.sort();
        assert_eq!(a, b);
    }

    #[test]
    fn a_static_message_is_cached_under_the_language_it_was_formatted_in() {
        // `ts_in` takes the language once, so a switch in between cannot store one language's text under another's key.
        assert_eq!(ts_in(Lang::JA, "lang-name"), "日本語");
        assert_eq!(ts_in(Lang::EN, "lang-name"), "English");
        assert_eq!(ts_in(Lang::JA, "lang-name"), "日本語");
    }

    #[test]
    fn parses_locale_names() {
        assert_eq!(parse("ja_JP.UTF-8"), Lang::JA);
        assert_eq!(parse("ja"), Lang::JA);
        assert_eq!(parse("JA_jp"), Lang::JA);
        assert_eq!(parse("ja-JP"), Lang::JA);
        assert_eq!(parse("en_US.UTF-8"), Lang::EN);
        assert_eq!(parse("C"), Lang::EN);
        assert_eq!(parse("POSIX"), Lang::EN);
        assert_eq!(parse(""), Lang::EN);
        // Do not treat another language that merely starts with "ja" as Japanese.
        assert_eq!(parse("jam_XX"), Lang::EN);
    }

    #[test]
    fn unset_means_english() {
        assert_eq!(detect_with(env(&[])), Lang::EN);
    }

    #[test]
    fn cueferry_lang_wins_over_everything() {
        let g = env(&[
            ("CUEFERRY_LANG", "en"),
            ("LC_ALL", "ja_JP.UTF-8"),
            ("LANG", "ja_JP.UTF-8"),
        ]);
        assert_eq!(detect_with(g), Lang::EN);
        let g = env(&[("CUEFERRY_LANG", "ja"), ("LANG", "en_US.UTF-8")]);
        assert_eq!(detect_with(g), Lang::JA);
    }

    #[test]
    fn follows_posix_precedence() {
        let g = env(&[
            ("LC_ALL", "en_US"),
            ("LC_MESSAGES", "ja_JP"),
            ("LANG", "ja_JP"),
        ]);
        assert_eq!(detect_with(g), Lang::EN);
        let g = env(&[("LC_MESSAGES", "ja_JP"), ("LANG", "en_US")]);
        assert_eq!(detect_with(g), Lang::JA);
        let g = env(&[("LANG", "ja_JP.UTF-8")]);
        assert_eq!(detect_with(g), Lang::JA);
    }

    #[test]
    fn saved_setting_sits_between_cueferry_lang_and_the_locale() {
        let g = env(&[("LANG", "en_US")]);
        assert_eq!(detect_with_saved(g, Some(Lang::JA)), Lang::JA);
        let g = env(&[("CUEFERRY_LANG", "en"), ("LANG", "ja_JP")]);
        assert_eq!(detect_with_saved(g, Some(Lang::JA)), Lang::EN);
        let g = env(&[("LANG", "ja_JP")]);
        assert_eq!(detect_with_saved(g, None), Lang::JA);
        assert_eq!(detect_with_saved(env(&[]), None), Lang::EN);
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
        for l in Lang::all() {
            save_to(&path, l).unwrap();
            assert_eq!(read_saved_from(&path), Some(l));
        }
        std::fs::write(&path, "xx\n").unwrap();
        assert_eq!(read_saved_from(&path), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn saved_setting_is_private_to_the_user() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("cueferry-i18n-perm-{}", std::process::id()));
        let path = dir.join("cueferry/lang");
        save_to(&path, Lang::EN).unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&path), 0o600, "file mode");
        assert_eq!(mode(path.parent().unwrap()), 0o700, "directory mode");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn empty_values_are_skipped() {
        let g = env(&[("CUEFERRY_LANG", ""), ("LC_ALL", "  "), ("LANG", "ja_JP")]);
        assert_eq!(detect_with(g), Lang::JA);
    }

    #[tokio::test]
    async fn scope_overrides_and_restores() {
        let outer = lang();
        let other = if outer == Lang::JA {
            Lang::EN
        } else {
            Lang::JA
        };
        with_lang(other, async {
            assert_eq!(lang(), other);
            assert_eq!(t!("lang-name"), other.native_name());
            // For nesting, the inner one wins.
            with_lang(outer, async { assert_eq!(lang(), outer) }).await;
            assert_eq!(lang(), other);
        })
        .await;
        assert_eq!(lang(), outer);
    }

    #[tokio::test]
    async fn scopes_are_independent_between_concurrent_tasks() {
        let a = tokio::spawn(with_lang(Lang::JA, async {
            tokio::task::yield_now().await;
            lang()
        }));
        let b = tokio::spawn(with_lang(Lang::EN, async {
            tokio::task::yield_now().await;
            lang()
        }));
        assert_eq!((a.await.unwrap(), b.await.unwrap()), (Lang::JA, Lang::EN));
    }

    #[test]
    fn codes_round_trip() {
        for l in Lang::all() {
            assert_eq!(Lang::from_code(l.code()), Some(l));
        }
        assert_eq!(Lang::from_code("xx"), None);
        assert_eq!(Lang::from_code(""), None);
    }

    #[test]
    fn t_macro_reads_the_catalog_in_the_current_language() {
        let want = if lang() == Lang::JA {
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
        let ja = with_lang(Lang::JA, async { ts!("lang-name") });
        let en = with_lang(Lang::EN, async { ts!("lang-name") });
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let (ja, en) = rt.block_on(async { (ja.await, en.await) });
        assert_eq!((ja, en), ("日本語", "English"));
        assert_eq!(ts!("no-such-key"), "no-such-key");
    }
}
