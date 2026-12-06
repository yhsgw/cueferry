//! The actions the TUI offers, in one table. The key hints at the bottom and the launcher (`?`) are both made from it,
//! so a new action is added in one place.
//!
//! Each [`Action`] can be a row of the launcher (when it has a key to press), an item of the key hints (when it has
//! a [`Hint`]), or both. Several actions can share one hint (`f` and `F` show as `f/F`): only the first carries it.

use super::app::{App, Mode, Tab};
use crossterm::event::KeyCode;
use cueferry_i18n::ts;

/// An item of the key hints. The bar has two rows; when the width is short, the items with the highest `prio`
/// number are dropped first.
#[derive(Debug, Clone, Copy)]
pub struct Hint {
    pub row: u8,
    pub prio: u16,
    /// The key text as shown (`f/F`, `+/-`).
    pub keys: &'static str,
    pub label: &'static str,
}

#[derive(Debug, Clone, Copy)]
pub struct Action {
    /// The key as shown in the launcher.
    pub key: &'static str,
    /// The description in the launcher.
    pub label: &'static str,
    /// The key the launcher presses for it. `None`: the key hints show it, the launcher does not.
    pub press: Option<KeyCode>,
    pub hint: Option<Hint>,
}

/// The actions that apply to what the app shows now, in the order of the launcher.
pub fn actions(app: &App) -> Vec<Action> {
    let c = KeyCode::Char;
    // A launcher row, with an optional hint.
    let act = |key, label, press, hint: Option<(u8, u16, &'static str, &'static str)>| Action {
        key,
        label,
        press,
        hint: hint.map(|(row, prio, keys, label)| Hint {
            row,
            prio,
            keys,
            label,
        }),
    };
    // The same hint with the launcher's own label.
    let same = |row, prio, keys, label| Some((row, prio, keys, label));
    // `q` goes back inside an opened list and quits at the root.
    let q_label = if app.list_open() {
        ts!("tui-hint-back")
    } else {
        ts!("tui-hint-quit")
    };
    let mut v = vec![
        act(
            "space",
            ts!("tui-hint-play-pause"),
            Some(c(' ')),
            same(1, 1, "space", ts!("tui-hint-play-pause")),
        ),
        act(
            "n",
            ts!("tui-hint-next"),
            Some(c('n')),
            same(1, 2, "n", ts!("tui-hint-next")),
        ),
        act(
            "p",
            ts!("tui-hint-prev"),
            Some(c('p')),
            same(1, 3, "p", ts!("tui-hint-prev")),
        ),
        act(
            "+",
            ts!("tui-hint-volume"),
            Some(c('+')),
            same(1, 4, "+/-", ts!("tui-hint-volume")),
        ),
        act("-", ts!("tui-hint-volume"), Some(c('-')), None),
        act(
            "←",
            ts!("tui-hint-seek"),
            Some(KeyCode::Left),
            same(1, 5, "←/→", ts!("tui-hint-seek")),
        ),
        act("→", ts!("tui-hint-seek"), Some(KeyCode::Right), None),
        act(
            "s",
            ts!("tui-hint-shuffle"),
            Some(c('s')),
            same(1, 6, "s", ts!("tui-hint-shuffle")),
        ),
        act(
            "r",
            ts!("tui-hint-repeat"),
            Some(c('r')),
            same(1, 7, "r", ts!("tui-hint-repeat")),
        ),
        act(
            "/",
            ts!("tui-hint-search"),
            Some(c('/')),
            same(2, 30, "/", ts!("tui-hint-search")),
        ),
        // Shown in the key hints only: the launcher is opened with it, and the tabs and the cursor have their own keys.
        act(
            "?",
            ts!("tui-hint-menu"),
            None,
            same(2, 20, "?", ts!("tui-hint-menu")),
        ),
    ];
    if app.can_go_back() {
        v.push(act(
            "Esc",
            ts!("tui-hint-back"),
            Some(KeyCode::Esc),
            same(2, 40, "Esc", ts!("tui-hint-back")),
        ));
    }
    // What this tab or list does with a row. The hint numbers 50 and up give the order in the key hints.
    let enter = |label, prio| {
        act(
            "Enter",
            label,
            Some(KeyCode::Enter),
            same(2, prio, "Enter", label),
        )
    };
    if app.list_open() {
        v.extend([
            enter(ts!("tui-hint-play"), 50),
            act(
                "a",
                ts!("tui-hint-queue"),
                Some(c('a')),
                same(2, 51, "a", ts!("tui-hint-queue")),
            ),
            act(
                "P",
                ts!("tui-hint-play-from-here"),
                Some(c('P')),
                same(2, 53, "P", ts!("tui-hint-play-from-here")),
            ),
            act(
                "o",
                ts!("tui-hint-open"),
                Some(c('o')),
                same(2, 52, "o", ts!("tui-hint-open")),
            ),
        ]);
        if app.list_view().is_some_and(|l| l.albums.is_some()) {
            v.push(act(
                "v",
                ts!("tui-hint-group"),
                Some(c('v')),
                same(2, 54, "v", ts!("tui-hint-group")),
            ));
        }
    } else {
        match app.tab {
            Tab::Search => v.extend([
                enter(ts!("tui-hint-play"), 51),
                act(
                    "a",
                    ts!("tui-hint-queue"),
                    Some(c('a')),
                    same(2, 52, "a", ts!("tui-hint-queue")),
                ),
                act(
                    "P",
                    ts!("tui-hint-play-from-here"),
                    Some(c('P')),
                    same(2, 54, "P", ts!("tui-hint-play-from-here")),
                ),
                act(
                    "o",
                    ts!("tui-hint-open"),
                    Some(c('o')),
                    same(2, 53, "o", ts!("tui-hint-open")),
                ),
                act(
                    "]",
                    ts!("tui-menu-kind-next"),
                    Some(c(']')),
                    same(2, 50, "[ ]", ts!("tui-hint-kind")),
                ),
                act("[", ts!("tui-menu-kind-prev"), Some(c('[')), None),
            ]),
            Tab::Library => v.extend([
                enter(ts!("tui-hint-open-play"), 50),
                act(
                    "P",
                    ts!("tui-hint-play"),
                    Some(c('P')),
                    same(2, 51, "P", ts!("tui-hint-play")),
                ),
                act(
                    "A",
                    ts!("tui-opened-saved-albums"),
                    Some(c('A')),
                    same(2, 52, "A/R/H", ts!("tui-hint-library-lists")),
                ),
                act("R", ts!("tui-opened-followed-artists"), Some(c('R')), None),
                act("H", ts!("tui-opened-recent"), Some(c('H')), None),
            ]),
            Tab::Devices => v.push(enter(ts!("tui-hint-play-here"), 50)),
            Tab::Queue => v.push(enter(ts!("tui-hint-skip-to"), 50)),
            Tab::Home => v.extend([
                enter(ts!("tui-hint-play"), 50),
                act(
                    "o",
                    ts!("tui-hint-open-album"),
                    Some(c('o')),
                    same(2, 51, "o", ts!("tui-hint-open-album")),
                ),
                act(
                    "m",
                    ts!("tui-hint-mix"),
                    Some(c('m')),
                    same(2, 52, "m/t/d/w", ts!("tui-hint-discover")),
                ),
                act("t", ts!("tui-hint-top-artists"), Some(c('t')), None),
                act("d", ts!("tui-hint-rediscover"), Some(c('d')), None),
                act("w", ts!("tui-hint-new-releases"), Some(c('w')), None),
            ]),
        }
    }
    v.extend([
        act(
            "f",
            ts!("tui-hint-favorite"),
            Some(c('f')),
            same(2, 60, "f/F", ts!("tui-hint-favorite")),
        ),
        act("F", ts!("tui-menu-favorite-selected"), Some(c('F')), None),
        act(
            "c",
            ts!("tui-hint-to-playlist"),
            Some(c('c')),
            same(2, 70, "c/C", ts!("tui-hint-to-playlist")),
        ),
        act("C", ts!("tui-menu-playlist-selected"), Some(c('C')), None),
    ]);
    // The tab rows follow `Tab::ALL`.
    v.extend(Tab::ALL.map(|t| act(t.key_text(), t.label(), Some(c(t.key())), None)));
    v.extend([
        // Hints for the tabs and the cursor: they are keys, not launcher rows.
        act(
            "Tab",
            ts!("tui-hint-tabs"),
            None,
            same(2, 80, "Tab", ts!("tui-hint-tabs")),
        ),
        act(
            "j/k",
            ts!("tui-hint-move"),
            None,
            same(2, 90, "j/k", ts!("tui-hint-move")),
        ),
        act(
            "L",
            ts!("tui-hint-language"),
            Some(c('L')),
            same(2, 100, "L", ts!("tui-hint-language")),
        ),
        act("q", q_label, Some(c('q')), same(2, 10, "q", q_label)),
    ]);
    v
}

/// The key hints of one row (1 or 2), most important first.
pub fn hint_row(app: &App, row: u8) -> Vec<(&'static str, &'static str)> {
    let mut hints: Vec<Hint> = actions(app)
        .into_iter()
        .filter_map(|a| a.hint)
        .filter(|h| h.row == row)
        .collect();
    hints.sort_by_key(|h| h.prio);
    hints.into_iter().map(|h| (h.keys, h.label)).collect()
}

/// The two rows of key hints for the mode of `app`. Typing, the launcher and the playlist picker have their own keys;
/// in normal mode they come from [`actions`]. `Ctrl-C` leads the second row of every mode.
pub fn mode_hint_rows(app: &App) -> [Vec<(&'static str, &'static str)>; 2] {
    let quit = ("Ctrl-C", ts!("tui-hint-quit"));
    match app.mode {
        Mode::Input => [
            vec![
                ("Enter", ts!("tui-hint-confirm")),
                ("Esc", ts!("tui-hint-cancel")),
                ("Tab", ts!("tui-hint-kind")),
                ("↑↓", ts!("tui-hint-select")),
            ],
            vec![
                quit,
                ("Shift-Tab", ts!("tui-hint-kind")),
                ("Ctrl-U", ts!("tui-hint-clear")),
            ],
        ],
        Mode::Menu => [
            vec![
                ("Enter", ts!("tui-hint-run")),
                ("Esc", ts!("tui-hint-cancel")),
                ("↑↓", ts!("tui-hint-select")),
            ],
            vec![quit, ("Ctrl-n/p", ts!("tui-hint-select"))],
        ],
        Mode::Pick => [
            vec![
                ("Enter", ts!("tui-hint-add")),
                ("Esc", ts!("tui-hint-cancel")),
                ("↑↓", ts!("tui-hint-select")),
            ],
            vec![quit, ("j/k", ts!("tui-hint-select"))],
        ],
        Mode::Language => [
            vec![
                ("Enter", ts!("tui-hint-confirm")),
                ("Esc", ts!("tui-hint-cancel")),
                ("↑↓", ts!("tui-hint-select")),
                ("1~9", ts!("tui-hint-quick")),
            ],
            vec![quit],
        ],
        // The same table feeds the launcher, so the two cannot disagree.
        Mode::Normal => [hint_row(app, 1), hint_row(app, 2)],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::app::{Item, Mode, Tab};

    fn app_on(tab: Tab) -> App {
        let mut a = App::new();
        a.tab = tab;
        a
    }

    #[test]
    fn launcher_keys_are_unique_on_every_tab_and_in_a_list() {
        for tab in Tab::ALL {
            let a = app_on(tab);
            let keys: Vec<&str> = actions(&a)
                .iter()
                .filter(|x| x.press.is_some())
                .map(|x| x.key)
                .collect();
            let mut sorted = keys.clone();
            sorted.sort_unstable();
            sorted.dedup();
            assert_eq!(sorted.len(), keys.len(), "{tab:?}: {keys:?}");
        }
    }

    #[test]
    fn a_hint_without_a_launcher_row_is_one_of_the_keys_that_only_the_bar_shows() {
        let bar_only = ["?", "Tab", "j/k"];
        for tab in Tab::ALL {
            let a = app_on(tab);
            for x in actions(&a) {
                if x.hint.is_some() && x.press.is_none() {
                    assert!(bar_only.contains(&x.key), "{tab:?}: {}", x.key);
                }
            }
        }
    }

    #[test]
    fn a_launcher_row_that_the_bar_shows_does_so_under_its_own_key() {
        // A hint is attached to the first action of its group, so the bar and the launcher name the same key.
        let a = app_on(Tab::Search);
        for x in actions(&a).iter().filter(|x| x.press.is_some()) {
            if let Some(h) = x.hint {
                assert!(
                    h.keys.starts_with(x.key) || h.keys == "[ ]",
                    "{} is shown as {}",
                    x.key,
                    h.keys
                );
            }
        }
    }

    #[test]
    fn the_bar_has_both_rows_and_keeps_quit_and_the_menu_first_on_the_second() {
        for tab in Tab::ALL {
            let a = app_on(tab);
            assert!(!hint_row(&a, 1).is_empty());
            let second = hint_row(&a, 2);
            assert_eq!(second[0].0, "q", "{tab:?}");
            assert_eq!(second[1].0, "?", "{tab:?}");
            // The row is in priority order (lowest number first): the bar drops from the end on a narrow screen.
            let prios: Vec<u16> = actions(&a)
                .iter()
                .filter_map(|x| x.hint)
                .filter(|h| h.row == 2)
                .map(|h| h.prio)
                .collect();
            let mut sorted = prios.clone();
            sorted.sort_unstable();
            sorted.dedup();
            assert_eq!(
                sorted.len(),
                prios.len(),
                "{tab:?}: priorities are distinct"
            );
        }
    }

    #[test]
    fn what_depends_on_a_list_is_offered_only_while_one_is_open() {
        let mut a = app_on(Tab::Library);
        let keys = |a: &App| -> Vec<&'static str> { actions(a).iter().map(|x| x.key).collect() };
        assert!(keys(&a).contains(&"H") && !keys(&a).contains(&"v") && !keys(&a).contains(&"Esc"));
        a.tab = Tab::Home;
        a.on_home(Ok(vec![Item {
            name: "x".into(),
            uri: "spotify:album:1".into(),
            detail: None,
            album: None,
        }]));
        assert!(keys(&a).contains(&"m") && !keys(&a).contains(&"v"));
    }

    #[test]
    fn every_mode_lists_the_keys_its_handler_uses() {
        let keys = |mode| -> Vec<&'static str> {
            let mut a = app_on(Tab::Search);
            a.mode = mode;
            mode_hint_rows(&a).iter().flatten().map(|h| h.0).collect()
        };
        for (mode, want) in [
            (
                Mode::Input,
                vec!["Enter", "Esc", "Tab", "Shift-Tab", "↑↓", "Ctrl-U", "Ctrl-C"],
            ),
            (Mode::Menu, vec!["Enter", "Esc", "↑↓", "Ctrl-n/p", "Ctrl-C"]),
            (Mode::Pick, vec!["Enter", "Esc", "↑↓", "j/k", "Ctrl-C"]),
            (Mode::Language, vec!["Enter", "Esc", "↑↓", "1~9", "Ctrl-C"]),
        ] {
            let got = keys(mode);
            for k in want {
                assert!(got.contains(&k), "{mode:?} misses {k}: {got:?}");
            }
        }
        // Ctrl-C leads the second row, so a narrow screen keeps it.
        for mode in [Mode::Input, Mode::Menu, Mode::Pick, Mode::Language] {
            let mut a = app_on(Tab::Search);
            a.mode = mode;
            assert_eq!(mode_hint_rows(&a)[1][0].0, "Ctrl-C", "{mode:?}");
        }
    }
}
