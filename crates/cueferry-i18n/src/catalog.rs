//! Message catalogs: one Fluent (`.ftl`) file per language. English is the reference and the fallback.
//!
//! Adding a language = adding `locales/<code>/cueferry.ftl` and one line to `locales::SOURCES`.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

use fluent_bundle::FluentResource;
use fluent_bundle::concurrent::FluentBundle;
use fluent_syntax::ast;
use unic_langid::LanguageIdentifier;

pub use fluent_bundle::{FluentArgs, FluentValue};

/// A value usable as a message argument (`t!("key", name = value)`). Numbers stay numbers so that plural rules work.
pub trait ToArg {
    fn to_arg(&self) -> FluentValue<'static>;
}

macro_rules! num_arg {
    ($($t:ty),*) => {$(
        impl ToArg for $t {
            fn to_arg(&self) -> FluentValue<'static> {
                FluentValue::from(*self)
            }
        }
    )*};
}
num_arg!(i8, i16, i32, i64, isize, u8, u16, u32, u64, usize, f32, f64);

impl ToArg for str {
    fn to_arg(&self) -> FluentValue<'static> {
        FluentValue::from(self.to_string())
    }
}
impl ToArg for String {
    fn to_arg(&self) -> FluentValue<'static> {
        FluentValue::from(self.clone())
    }
}
impl ToArg for char {
    fn to_arg(&self) -> FluentValue<'static> {
        FluentValue::from(self.to_string())
    }
}
impl ToArg for std::borrow::Cow<'_, str> {
    fn to_arg(&self) -> FluentValue<'static> {
        FluentValue::from(self.to_string())
    }
}
impl ToArg for std::path::Display<'_> {
    fn to_arg(&self) -> FluentValue<'static> {
        FluentValue::from(self.to_string())
    }
}
impl<T: ToArg + ?Sized> ToArg for &T {
    fn to_arg(&self) -> FluentValue<'static> {
        (**self).to_arg()
    }
}

/// Argument conversion used by `t!`: `ToArg` types keep their kind (numbers stay numbers); anything else that is `Display` becomes a string.
/// (Autoref specialization: the `ToArg` impl is found first.)
pub struct Wrap<'a, T: ?Sized>(pub &'a T);

pub trait ViaToArg {
    fn via(&self) -> FluentValue<'static>;
}
impl<T: ToArg + ?Sized> ViaToArg for Wrap<'_, T> {
    fn via(&self) -> FluentValue<'static> {
        self.0.to_arg()
    }
}

pub trait ViaDisplay {
    fn via(&self) -> FluentValue<'static>;
}
impl<T: std::fmt::Display + ?Sized> ViaDisplay for &Wrap<'_, T> {
    fn via(&self) -> FluentValue<'static> {
        FluentValue::from(self.0.to_string())
    }
}

/// A problem found by `Catalogs::problems` (missing keys are not problems: they fall back to English).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    /// The `.ftl` text could not be parsed.
    Parse { lang: String, detail: String },
    /// The language has a key that English does not (a typo or a leftover).
    ExtraKey { lang: String, key: String },
    /// The language uses different `{ $variables }` than English for the key.
    VarMismatch {
        lang: String,
        key: String,
        expected: Vec<String>,
        got: Vec<String>,
    },
}

/// The catalogs embedded in the binary. Adding a language: add its file and one line here.
pub const SOURCES: &[(&str, &str)] = &[
    ("en", include_str!("../locales/en/cueferry.ftl")),
    ("ja", include_str!("../locales/ja/cueferry.ftl")),
    ("ko", include_str!("../locales/ko/cueferry.ftl")),
    ("es", include_str!("../locales/es/cueferry.ftl")),
    ("de", include_str!("../locales/de/cueferry.ftl")),
    ("fr", include_str!("../locales/fr/cueferry.ftl")),
];

/// The embedded catalogs (built on first use).
pub fn embedded() -> &'static Catalogs {
    static C: OnceLock<Catalogs> = OnceLock::new();
    C.get_or_init(|| Catalogs::new(SOURCES))
}

/// One language: a ready-to-format bundle, plus each key's variables (for the checks).
struct Entry {
    bundle: FluentBundle<FluentResource>,
    vars: BTreeMap<String, BTreeSet<String>>,
    parse_errors: Vec<String>,
}

/// All loaded catalogs.
pub struct Catalogs {
    langs: BTreeMap<String, Entry>,
}

fn pattern_vars(p: &ast::Pattern<&str>, out: &mut BTreeSet<String>) {
    for el in &p.elements {
        if let ast::PatternElement::Placeable { expression } = el {
            expr_vars(expression, out);
        }
    }
}

fn expr_vars(e: &ast::Expression<&str>, out: &mut BTreeSet<String>) {
    match e {
        ast::Expression::Inline(i) => inline_vars(i, out),
        ast::Expression::Select { selector, variants } => {
            inline_vars(selector, out);
            for v in variants {
                pattern_vars(&v.value, out);
            }
        }
    }
}

fn call_vars(a: &ast::CallArguments<&str>, out: &mut BTreeSet<String>) {
    for p in &a.positional {
        inline_vars(p, out);
    }
    for n in &a.named {
        inline_vars(&n.value, out);
    }
}

fn inline_vars(i: &ast::InlineExpression<&str>, out: &mut BTreeSet<String>) {
    match i {
        ast::InlineExpression::VariableReference { id } => {
            out.insert(id.name.to_string());
        }
        ast::InlineExpression::Placeable { expression } => expr_vars(expression, out),
        ast::InlineExpression::FunctionReference { arguments, .. } => call_vars(arguments, out),
        ast::InlineExpression::TermReference {
            arguments: Some(arguments),
            ..
        } => call_vars(arguments, out),
        _ => {}
    }
}

impl Catalogs {
    /// Build from `(language code, .ftl text)` pairs. `en` must be among them.
    pub fn new(sources: &[(&str, &str)]) -> Catalogs {
        let mut langs = BTreeMap::new();
        for (code, text) in sources {
            let (res, errs) = match FluentResource::try_new(text.to_string()) {
                Ok(r) => (r, Vec::new()),
                Err((r, errs)) => (r, errs.iter().map(|e| format!("{e:?}")).collect()),
            };
            let mut vars = BTreeMap::new();
            for entry in res.entries() {
                if let ast::Entry::Message(m) = entry {
                    let mut set = BTreeSet::new();
                    if let Some(p) = &m.value {
                        pattern_vars(p, &mut set);
                    }
                    for attr in &m.attributes {
                        pattern_vars(&attr.value, &mut set);
                    }
                    vars.insert(m.id.name.to_string(), set);
                }
            }
            let id: LanguageIdentifier = code.parse().unwrap_or_default();
            let mut bundle = FluentBundle::new_concurrent(vec![id]);
            // No Unicode isolation marks: they show up as garbage in some terminals.
            bundle.set_use_isolating(false);
            bundle.add_resource_overriding(res);
            langs.insert(
                code.to_string(),
                Entry {
                    bundle,
                    vars,
                    parse_errors: errs,
                },
            );
        }
        Catalogs { langs }
    }

    /// The language codes that have a catalog (sorted).
    pub fn codes(&self) -> Vec<String> {
        self.langs.keys().cloned().collect()
    }

    /// Pick the catalog for a locale-like code (`ja_JP.UTF-8`, `ja-JP`, `ja`): exact, then the primary subtag.
    pub fn resolve(&self, code: &str) -> Option<String> {
        let lower = code.trim().to_ascii_lowercase();
        // Cut the encoding and modifier (`.UTF-8`, `@euro`), then split into subtags.
        let base = lower.split(['.', '@']).next().unwrap_or("");
        let norm = base.replace('_', "-");
        let mut candidates = vec![norm.clone()];
        if let Some(primary) = norm.split('-').next() {
            candidates.push(primary.to_string());
        }
        candidates
            .into_iter()
            .filter(|c| !c.is_empty())
            .find_map(|c| {
                self.langs
                    .keys()
                    .find(|k| k.to_ascii_lowercase() == c)
                    .cloned()
            })
    }

    fn try_format(&self, code: &str, key: &str, args: Option<&FluentArgs>) -> Option<String> {
        let entry = self.langs.get(code)?;
        let msg = entry.bundle.get_message(key)?;
        let pattern = msg.value()?;
        let mut errs = Vec::new();
        Some(
            entry
                .bundle
                .format_pattern(pattern, args, &mut errs)
                .into_owned(),
        )
    }

    /// Format a message. A key missing in the language falls back to English; a key missing there too gives the key itself.
    pub fn format(&self, code: &str, key: &str, args: Option<&FluentArgs>) -> String {
        let code = self.resolve(code);
        code.and_then(|c| self.try_format(&c, key, args))
            .or_else(|| self.try_format("en", key, args))
            .unwrap_or_else(|| key.to_string())
    }

    /// The language's own name (`lang-name` of its own catalog). A missing or blank name gives the code, never the English
    /// name, so that two rows of a language list cannot read the same.
    pub fn name_of(&self, code: &str) -> String {
        self.try_format(code, "lang-name", None)
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| code.to_string())
    }

    /// All keys of a language (sorted).
    pub fn keys(&self, code: &str) -> Vec<String> {
        self.langs
            .get(code)
            .map(|e| e.vars.keys().cloned().collect())
            .unwrap_or_default()
    }

    /// Keys English has that the language lacks (translation progress; not an error).
    pub fn missing(&self, code: &str) -> Vec<String> {
        let (Some(en), Some(l)) = (self.langs.get("en"), self.langs.get(code)) else {
            return Vec::new();
        };
        en.vars
            .keys()
            .filter(|k| !l.vars.contains_key(*k))
            .cloned()
            .collect()
    }

    /// Everything that is wrong (see `Problem`).
    pub fn problems(&self) -> Vec<Problem> {
        let mut out = Vec::new();
        let en = self.langs.get("en");
        for (code, entry) in &self.langs {
            for detail in &entry.parse_errors {
                out.push(Problem::Parse {
                    lang: code.clone(),
                    detail: detail.clone(),
                });
            }
            let Some(en) = en else { continue };
            if code == "en" {
                continue;
            }
            for (key, got) in &entry.vars {
                match en.vars.get(key) {
                    None => out.push(Problem::ExtraKey {
                        lang: code.clone(),
                        key: key.clone(),
                    }),
                    Some(expected) if expected != got => out.push(Problem::VarMismatch {
                        lang: code.clone(),
                        key: key.clone(),
                        expected: expected.iter().cloned().collect(),
                        got: got.iter().cloned().collect(),
                    }),
                    Some(_) => {}
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EN: &str = "\
hello = Hello
greet = Hello, { $name }!
tracks = { $n ->
    [one] { $n } track
   *[other] { $n } tracks
}
only-en = Only English
";
    const JA: &str = "\
hello = こんにちは
greet = { $name }さん、こんにちは!
tracks = { $n }曲
";

    fn cats() -> Catalogs {
        Catalogs::new(&[("en", EN), ("ja", JA)])
    }

    fn args(name: &str) -> FluentArgs<'static> {
        let mut a = FluentArgs::new();
        a.set("name", name.to_string());
        a
    }

    #[test]
    fn formats_in_the_requested_language() {
        let c = cats();
        assert_eq!(c.format("en", "hello", None), "Hello");
        assert_eq!(c.format("ja", "hello", None), "こんにちは");
    }

    #[test]
    fn variables_are_substituted_without_bidi_marks() {
        let c = cats();
        let a = args("Aki");
        assert_eq!(c.format("en", "greet", Some(&a)), "Hello, Aki!");
        assert_eq!(c.format("ja", "greet", Some(&a)), "Akiさん、こんにちは!");
    }

    #[test]
    fn plurals_follow_the_language_rules() {
        let c = cats();
        let mut one = FluentArgs::new();
        one.set("n", 1);
        let mut two = FluentArgs::new();
        two.set("n", 2);
        assert_eq!(c.format("en", "tracks", Some(&one)), "1 track");
        assert_eq!(c.format("en", "tracks", Some(&two)), "2 tracks");
        assert_eq!(c.format("ja", "tracks", Some(&two)), "2曲");
    }

    #[test]
    fn a_missing_key_falls_back_to_english_then_to_the_key() {
        let c = cats();
        assert_eq!(c.format("ja", "only-en", None), "Only English");
        assert_eq!(c.format("ja", "no-such-key", None), "no-such-key");
    }

    #[test]
    fn an_unknown_language_uses_english() {
        assert_eq!(cats().format("xx", "hello", None), "Hello");
    }

    #[test]
    fn resolve_matches_locale_names() {
        let c = cats();
        assert_eq!(c.resolve("ja"), Some("ja".into()));
        assert_eq!(c.resolve("ja_JP.UTF-8"), Some("ja".into()));
        assert_eq!(c.resolve("JA-jp"), Some("ja".into()));
        assert_eq!(c.resolve("en_US"), Some("en".into()));
        assert_eq!(c.resolve("jam_XX"), None);
        assert_eq!(c.resolve("C"), None);
        assert_eq!(c.resolve(""), None);
    }

    #[test]
    fn codes_are_sorted() {
        assert_eq!(cats().codes(), vec!["en".to_string(), "ja".to_string()]);
    }

    #[test]
    fn missing_lists_untranslated_keys_but_is_not_a_problem() {
        let c = cats();
        assert_eq!(c.missing("ja"), vec!["only-en".to_string()]);
        assert_eq!(c.missing("en"), Vec::<String>::new());
        assert!(c.problems().is_empty());
    }

    #[test]
    fn extra_keys_are_problems() {
        let c = Catalogs::new(&[("en", EN), ("ja", "hello = a\ntypo = b\n")]);
        assert!(c.problems().contains(&Problem::ExtraKey {
            lang: "ja".into(),
            key: "typo".into()
        }));
    }

    #[test]
    fn a_language_without_its_own_name_is_shown_by_its_code() {
        // The English name must not stand in for it: two rows would then both read "English".
        let c = Catalogs::new(&[
            ("en", "lang-name = English\n"),
            ("ja", "lang-name = 日本語\n"),
            ("zz", "other = x\n"),
            ("yy", "lang-name = { \"\" }\n"),
        ]);
        assert_eq!(c.name_of("ja"), "日本語");
        assert_eq!(c.name_of("zz"), "zz");
        assert_eq!(c.name_of("yy"), "yy", "a blank name is as good as none");
    }

    #[test]
    fn variable_mismatches_are_problems() {
        let c = Catalogs::new(&[("en", EN), ("ja", "greet = { $nmae }さん\n")]);
        assert!(c.problems().contains(&Problem::VarMismatch {
            lang: "ja".into(),
            key: "greet".into(),
            expected: vec!["name".into()],
            got: vec!["nmae".into()],
        }));
    }

    #[test]
    fn variables_inside_select_variants_are_counted() {
        // English uses $n only inside the variants and as the selector.
        let c = Catalogs::new(&[("en", EN), ("ja", "tracks = 曲\n")]);
        assert!(c.problems().contains(&Problem::VarMismatch {
            lang: "ja".into(),
            key: "tracks".into(),
            expected: vec!["n".into()],
            got: vec![],
        }));
    }

    #[test]
    fn parse_errors_are_problems() {
        let c = Catalogs::new(&[("en", EN), ("ja", "hello = { \n")]);
        assert!(
            c.problems()
                .iter()
                .any(|p| matches!(p, Problem::Parse { lang, .. } if lang == "ja"))
        );
    }
}

#[cfg(test)]
mod embedded_tests {
    use super::*;

    #[test]
    fn embedded_catalogs_have_no_problems() {
        assert_eq!(embedded().problems(), vec![]);
    }

    #[test]
    fn every_locale_directory_is_registered() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("locales");
        let mut on_disk: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        on_disk.sort();
        assert_eq!(on_disk, embedded().codes(), "add new locales to SOURCES");
    }

    #[test]
    fn every_language_has_its_own_name_for_the_switcher() {
        // The exact lookup: the English fallback must not be able to satisfy this.
        let mut names = Vec::new();
        for code in embedded().codes() {
            let name = embedded().name_of(&code);
            assert_ne!(name, code, "{code} needs its own `lang-name`");
            names.push(name);
        }
        let mut unique = names.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(
            unique.len(),
            names.len(),
            "two languages share a name: {names:?}"
        );
    }
}
