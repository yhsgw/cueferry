//! The actions the TUI offers, in one table. The key hints at the bottom and the launcher (`?`) are both made from it,
//! so a new action is added in one place.
//!
//! Each [`Action`] can be a row of the launcher (when it has a key to press), an item of the key hints (when it has
//! a [`Hint`]), or both. Several actions can share one hint (`f` and `F` show as `f/F`): only the first carries it.

use super::app::{App, Mode, Tab};
use crossterm::event::KeyCode;
use cueferry_i18n::ts;

/// An item of the key hints. The bar is one row; when the width is short, the items with the highest `prio`
/// number are dropped first.
#[derive(Debug, Clone, Copy)]
pub struct Hint {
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
    let act = |key, label, press, hint: Option<(u16, &'static str, &'static str)>| Action {
        key,
        label,
        press,
        hint: hint.map(|(prio, keys, label)| Hint { prio, keys, label }),
    };
    // The same hint with the launcher's own label.
    let same = |prio, keys, label| Some((prio, keys, label));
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
            same(35, "space", ts!("tui-hint-play-pause")),
        ),
        act("n", ts!("tui-hint-next"), Some(c('n')), None),
        act("p", ts!("tui-hint-prev"), Some(c('p')), None),
        act("+", ts!("tui-hint-volume"), Some(c('+')), None),
        act("-", ts!("tui-hint-volume"), Some(c('-')), None),
        act(">", ts!("tui-hint-volume-big"), Some(c('>')), None),
        act("<", ts!("tui-hint-volume-big"), Some(c('<')), None),
        act("m", ts!("tui-hint-mute"), Some(c('m')), None),
        act("←", ts!("tui-hint-seek"), Some(KeyCode::Left), None),
        act("→", ts!("tui-hint-seek"), Some(KeyCode::Right), None),
        act("s", ts!("tui-hint-shuffle"), Some(c('s')), None),
        act("r", ts!("tui-hint-repeat"), Some(c('r')), None),
        act("z", ts!("tui-hint-sleep"), Some(c('z')), None),
        act(
            "/",
            ts!("tui-hint-search"),
            Some(c('/')),
            same(30, "/", ts!("tui-hint-search")),
        ),
        // Shown in the key hints only: the launcher is opened with it, and the tabs and the cursor have their own keys.
        act(
            "?",
            ts!("tui-hint-menu"),
            None,
            same(20, "?", ts!("tui-hint-menu")),
        ),
    ];
    if app.can_go_back() || !app.filter.is_empty() {
        v.push(act(
            "Esc",
            ts!("tui-hint-back"),
            Some(KeyCode::Esc),
            same(40, "Esc", ts!("tui-hint-back")),
        ));
    }
    // What this tab or list does with a row. The hint numbers 50 and up give the order in the key hints.
    let enter = |label, prio| {
        act(
            "Enter",
            label,
            Some(KeyCode::Enter),
            same(prio, "Enter", label),
        )
    };
    // A track opens the album it is on.
    let open = if app.track_selected() {
        ts!("tui-hint-open-album")
    } else {
        ts!("tui-hint-open")
    };
    if app.list_open() {
        v.extend([
            enter(
                if app.track_selected() {
                    ts!("tui-hint-play-from-here")
                } else {
                    ts!("tui-hint-play")
                },
                50,
            ),
            act(
                "a",
                ts!("tui-hint-queue"),
                Some(c('a')),
                same(51, "a", ts!("tui-hint-queue")),
            ),
            act(
                "i",
                ts!("tui-hint-play-one"),
                Some(c('i')),
                same(53, "i", ts!("tui-hint-play-one")),
            ),
            act("b", ts!("tui-hint-artist"), Some(c('b')), None),
            act(
                "v",
                ts!("tui-hint-filter"),
                Some(c('v')),
                same(54, "v", ts!("tui-hint-filter")),
            ),
            act("o", open, Some(c('o')), same(52, "o", open)),
        ]);
        if app.can_edit() {
            v.extend([
                act(
                    "J",
                    ts!("tui-menu-move-down"),
                    Some(c('J')),
                    same(55, "J/K", ts!("tui-hint-move-row")),
                ),
                act("K", ts!("tui-menu-move-up"), Some(c('K')), None),
                act(
                    "x",
                    ts!("tui-hint-remove"),
                    Some(c('x')),
                    same(56, "x", ts!("tui-hint-remove")),
                ),
            ]);
        }
    } else {
        match app.tab {
            Tab::Search => v.extend([
                enter(ts!("tui-hint-play"), 51),
                act(
                    "a",
                    ts!("tui-hint-queue"),
                    Some(c('a')),
                    same(52, "a", ts!("tui-hint-queue")),
                ),
                act(
                    "P",
                    ts!("tui-hint-play-from-here"),
                    Some(c('P')),
                    same(54, "P", ts!("tui-hint-play-from-here")),
                ),
                act("o", open, Some(c('o')), same(53, "o", open)),
                act("b", ts!("tui-hint-artist"), Some(c('b')), None),
                act(
                    "]",
                    ts!("tui-menu-kind-next"),
                    Some(c(']')),
                    same(50, "[ ]", ts!("tui-hint-kind")),
                ),
                act("[", ts!("tui-menu-kind-prev"), Some(c('[')), None),
            ]),
            Tab::Library => v.extend([
                enter(ts!("tui-hint-open-play"), 50),
                act(
                    "P",
                    ts!("tui-hint-play"),
                    Some(c('P')),
                    same(51, "P", ts!("tui-hint-play")),
                ),
                act("S", ts!("tui-opened-saved-tracks"), Some(c('S')), None),
                act(
                    "v",
                    ts!("tui-hint-filter"),
                    Some(c('v')),
                    same(53, "v", ts!("tui-hint-filter")),
                ),
                act(
                    "N",
                    ts!("tui-hint-new-playlist"),
                    Some(c('N')),
                    same(54, "N", ts!("tui-hint-new-playlist")),
                ),
                act("A", ts!("tui-opened-saved-albums"), Some(c('A')), None),
                act("R", ts!("tui-opened-followed-artists"), Some(c('R')), None),
                act("H", ts!("tui-opened-recent"), Some(c('H')), None),
                act("t", ts!("tui-hint-top-artists"), Some(c('t')), None),
            ]),
            Tab::Devices => v.push(enter(ts!("tui-hint-play-here"), 50)),
            Tab::Queue => v.push(enter(ts!("tui-hint-skip-to"), 50)),
            Tab::Home => v.extend([
                enter(ts!("tui-hint-play"), 50),
                act(
                    "o",
                    ts!("tui-hint-open-album"),
                    Some(c('o')),
                    same(51, "o", ts!("tui-hint-open-album")),
                ),
                act("b", ts!("tui-hint-artist"), Some(c('b')), None),
            ]),
        }
    }
    if app.list_open() || app.tab == Tab::Search {
        v.push(act(".", ts!("tui-hint-go-to-playing"), Some(c('.')), None));
    }
    if app.tab != Tab::Queue {
        v.push(act("W", ts!("tui-hint-queue-pane"), Some(c('W')), None));
    }
    v.extend([
        act("f", ts!("tui-hint-favorite"), Some(c('f')), None),
        act("F", ts!("tui-menu-favorite-selected"), Some(c('F')), None),
        act("c", ts!("tui-hint-to-playlist"), Some(c('c')), None),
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
            same(80, "Tab", ts!("tui-hint-tabs")),
        ),
        act(
            "j/k",
            ts!("tui-hint-move"),
            None,
            same(90, "j/k", ts!("tui-hint-move")),
        ),
        act("M", ts!("tui-hint-mini"), Some(c('M')), None),
        act("L", ts!("tui-hint-language"), Some(c('L')), None),
        act("T", ts!("tui-hint-color"), Some(c('T')), None),
        // The link back to Spotify that goes with the cover: in the hints only while a cover is on screen.
        act(
            "O",
            ts!("tui-hint-open-spotify"),
            Some(c('O')),
            app.cover_shown()
                .map(|_| (45, "O", ts!("tui-hint-open-spotify"))),
        ),
        act("q", q_label, Some(c('q')), same(10, "q", q_label)),
    ]);
    v
}

/// The key hints, most important first. One row: the transport keys (`n`, `p`, `+`, `-`, `<`, `>`, `m`, `←`, `→`, `s`, `r`), `z`, `f`, `c`, `M`, `W`, `L` and `T`
/// are in the launcher (`?`) only, so that the row is the context: what to search, what Enter does here, how to go back.
pub fn hint_row(app: &App) -> Vec<(&'static str, &'static str)> {
    // What the selected row cannot do is left out: an album is not queued, and only what opens has `o`.
    let of_row = ["a", "i", "o", "P", "x"];
    let mut hints: Vec<Hint> = actions(app)
        .into_iter()
        .filter(|a| !of_row.contains(&a.key) || app.hint_applies(a.key))
        .filter_map(|a| a.hint)
        .collect();
    hints.sort_by_key(|h| h.prio);
    hints.into_iter().map(|h| (h.keys, h.label)).collect()
}

/// The key hints for the mode of `app`. Typing, the launcher and the playlist picker have their own keys; in normal mode
/// they come from [`actions`]. `Ctrl-C` leads every other mode, so that a narrow screen keeps it.
pub fn mode_hints(app: &App) -> Vec<(&'static str, &'static str)> {
    let quit = ("Ctrl-C", ts!("tui-hint-quit"));
    let cancel = ("Esc", ts!("tui-hint-cancel"));
    let select = ("↑↓", ts!("tui-hint-select"));
    match app.mode {
        Mode::Input => vec![
            quit,
            cancel,
            ("Enter", ts!("tui-hint-confirm")),
            ("Tab", ts!("tui-hint-kind")),
            select,
            ("Shift-Tab", ts!("tui-hint-kind")),
            ("Ctrl-U", ts!("tui-hint-clear")),
        ],
        Mode::Menu => vec![
            quit,
            cancel,
            ("Enter", ts!("tui-hint-run")),
            select,
            ("Ctrl-n/p", ts!("tui-hint-select")),
        ],
        Mode::Pick => vec![
            quit,
            cancel,
            ("Enter", ts!("tui-hint-add")),
            select,
            ("j/k", ts!("tui-hint-select")),
        ],
        Mode::Language | Mode::Color => vec![
            quit,
            cancel,
            ("Enter", ts!("tui-hint-confirm")),
            select,
            ("1~9", ts!("tui-hint-quick")),
        ],
        Mode::Filter => vec![
            quit,
            ("Esc", ts!("tui-hint-clear")),
            ("Enter", ts!("tui-hint-confirm")),
            select,
            ("Ctrl-U", ts!("tui-hint-clear")),
        ],
        Mode::Confirm => vec![quit, cancel, ("y", ts!("tui-hint-remove"))],
        Mode::Sleep => vec![
            quit,
            cancel,
            ("Enter", ts!("tui-hint-confirm")),
            select,
            ("j/k", ts!("tui-hint-select")),
        ],
        Mode::NewPlaylist => vec![
            quit,
            cancel,
            ("Enter", ts!("tui-hint-create")),
            ("Ctrl-U", ts!("tui-hint-clear")),
        ],
        // The same table feeds the launcher, so the two cannot disagree.
        Mode::Normal => hint_row(app),
    }
}

/// The key hints of the mini view, most important first. In a very short terminal there is no full view to go to.
pub fn mini_hints(app: &App) -> Vec<(&'static str, &'static str)> {
    let mut hints = vec![
        ("space", ts!("tui-hint-play-pause")),
        ("n", ts!("tui-hint-next")),
        ("p", ts!("tui-hint-prev")),
    ];
    if !app.is_too_short() {
        hints.push(("M", ts!("tui-hint-full")));
    }
    hints.extend([
        ("q", ts!("tui-hint-quit")),
        ("+/-", ts!("tui-hint-volume")),
        ("z", ts!("tui-hint-sleep")),
    ]);
    hints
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
    fn the_bar_is_one_row_with_quit_and_the_menu_first() {
        for tab in Tab::ALL {
            let a = app_on(tab);
            let row = hint_row(&a);
            assert_eq!(row[0].0, "q", "{tab:?}");
            assert_eq!(row[1].0, "?", "{tab:?}");
            // The row is in priority order (lowest number first): the bar drops from the end on a narrow screen.
            let prios: Vec<u16> = actions(&a)
                .iter()
                .filter_map(|x| x.hint)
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
    fn the_bar_leaves_out_what_the_launcher_has_and_still_offers_it_there() {
        let left_out = [
            "n", "p", "+", "-", ">", "<", "m", "←", "→", "s", "r", "f", "F", "c", "C", "L", "z",
            "M", "T",
        ];
        for tab in Tab::ALL {
            let a = app_on(tab);
            let bar: Vec<&str> = hint_row(&a).iter().map(|h| h.0).collect();
            for k in ["n", "p", "+/-", "←/→", "f/F", "c/C", "L", "s", "r"] {
                assert!(!bar.contains(&k), "{tab:?}: {k} is in the bar: {bar:?}");
            }
            let launcher: Vec<&str> = actions(&a)
                .iter()
                .filter(|x| x.press.is_some())
                .map(|x| x.key)
                .collect();
            for k in left_out {
                assert!(launcher.contains(&k), "{tab:?}: the launcher misses {k}");
            }
            // What stays: search, the menu, quit, and play/pause.
            for k in ["/", "?", "q", "space"] {
                assert!(bar.contains(&k), "{tab:?}: the bar misses {k}: {bar:?}");
            }
        }
    }

    #[test]
    fn an_opened_list_keeps_the_same_launcher_invariants() {
        let mut a = app_on(Tab::Library);
        a.on_browse_items(
            a.last_search_id,
            crate::tui::app::Browse::SavedAlbums,
            "",
            Ok(vec![Item {
                name: "x".into(),
                uri: "spotify:album:1".into(),
                detail: None,
                album: None,
                artist: None,
                position: None,
                duration_ms: None,
            }]),
            None,
        );
        let keys: Vec<&str> = actions(&a)
            .iter()
            .filter(|x| x.press.is_some())
            .map(|x| x.key)
            .collect();
        let mut sorted = keys.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), keys.len(), "{keys:?}");
        let bar: Vec<&str> = hint_row(&a).iter().map(|h| h.0).collect();
        assert_eq!(&bar[..2], &["q", "?"], "{bar:?}");
    }

    #[test]
    fn what_depends_on_a_list_is_offered_only_while_one_is_open() {
        let mut a = app_on(Tab::Library);
        let keys = |a: &App| -> Vec<&'static str> { actions(a).iter().map(|x| x.key).collect() };
        assert!(keys(&a).contains(&"H") && keys(&a).contains(&"t") && !keys(&a).contains(&"Esc"));
        a.tab = Tab::Home;
        a.on_home(Ok(vec![Item {
            name: "x".into(),
            uri: "spotify:album:1".into(),
            detail: None,
            album: None,
            artist: None,
            position: None,
            duration_ms: None,
        }]));
        assert!(!keys(&a).contains(&"t") && !keys(&a).contains(&"S"));
    }

    #[test]
    fn every_mode_lists_the_keys_its_handler_uses() {
        let keys = |mode| -> Vec<&'static str> {
            let mut a = app_on(Tab::Search);
            a.mode = mode;
            mode_hints(&a).iter().map(|h| h.0).collect()
        };
        for (mode, want) in [
            (
                Mode::Input,
                vec!["Enter", "Esc", "Tab", "Shift-Tab", "↑↓", "Ctrl-U", "Ctrl-C"],
            ),
            (Mode::Menu, vec!["Enter", "Esc", "↑↓", "Ctrl-n/p", "Ctrl-C"]),
            (Mode::Pick, vec!["Enter", "Esc", "↑↓", "j/k", "Ctrl-C"]),
            (Mode::Language, vec!["Enter", "Esc", "↑↓", "1~9", "Ctrl-C"]),
            (Mode::Color, vec!["Enter", "Esc", "↑↓", "1~9", "Ctrl-C"]),
            (Mode::Filter, vec!["Enter", "Esc", "↑↓", "Ctrl-U", "Ctrl-C"]),
            (Mode::Confirm, vec!["y", "Esc", "Ctrl-C"]),
            (Mode::Sleep, vec!["Enter", "Esc", "↑↓", "j/k", "Ctrl-C"]),
            (Mode::NewPlaylist, vec!["Enter", "Esc", "Ctrl-U", "Ctrl-C"]),
        ] {
            let got = keys(mode);
            for k in want {
                assert!(got.contains(&k), "{mode:?} misses {k}: {got:?}");
            }
        }
        // Ctrl-C leads the row, so a narrow screen keeps it.
        for mode in [
            Mode::Input,
            Mode::Menu,
            Mode::Pick,
            Mode::Language,
            Mode::Filter,
            Mode::Sleep,
        ] {
            let mut a = app_on(Tab::Search);
            a.mode = mode;
            assert_eq!(mode_hints(&a)[0].0, "Ctrl-C", "{mode:?}");
        }
    }
}
