//! Switching the process language. The state spans the whole process, so this is checked in a single test, apart from the others.

use cueferry_i18n::{Lang, lang, set_process_lang, t, with_lang};

#[tokio::test]
async fn switching_changes_the_following_messages_and_scopes_still_win() {
    set_process_lang(Lang::JA);
    assert_eq!(lang(), Lang::JA);
    assert_eq!(t!("lang-name"), "日本語");
    set_process_lang(Lang::EN);
    assert_eq!(lang(), Lang::EN);
    assert_eq!(t!("lang-name"), "English");
    assert_eq!(cueferry_i18n::process_lang(), Lang::EN);
    // A per-request language takes priority over the process language.
    with_lang(Lang::JA, async { assert_eq!(t!("lang-name"), "日本語") }).await;
    assert_eq!(t!("lang-name"), "English");
}
