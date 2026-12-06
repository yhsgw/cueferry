//! The languages we ship are complete (no key falls back to English) and are picked from their locale strings.

use cueferry_i18n::catalog::embedded;
use cueferry_i18n::{Lang, parse};

const SHIPPED: &[&str] = &["en", "ja", "ko", "es", "de", "fr"];

#[test]
fn shipped_languages_are_registered() {
    let codes = embedded().codes();
    for c in SHIPPED {
        assert!(
            codes.iter().any(|x| x == c),
            "{c} is not registered in SOURCES"
        );
    }
}

#[test]
fn shipped_languages_translate_every_key() {
    for c in SHIPPED {
        let missing = embedded().missing(c);
        assert!(
            missing.is_empty(),
            "{c} lacks {} keys, e.g. {:?}",
            missing.len(),
            &missing[..missing.len().min(5)]
        );
    }
}

#[test]
fn locale_strings_select_the_language() {
    assert_eq!(parse("ko_KR.UTF-8"), Lang::from_code("ko").unwrap());
    assert_eq!(parse("es_MX.UTF-8"), Lang::from_code("es").unwrap());
    assert_eq!(parse("es-ES"), Lang::from_code("es").unwrap());
    assert_eq!(parse("de_DE.UTF-8"), Lang::from_code("de").unwrap());
    assert_eq!(parse("fr_CA"), Lang::from_code("fr").unwrap());
}

#[test]
fn each_language_names_itself() {
    let name = |c: &str| embedded().format(c, "lang-name", None);
    assert_eq!(name("ko"), "한국어");
    assert_eq!(name("es"), "Español");
    assert_eq!(name("de"), "Deutsch");
    assert_eq!(name("fr"), "Français");
}
