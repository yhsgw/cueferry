//! Rebinding the TUI's single-character keys (`~/.config/cueferry/keys.conf`).
//!
//! Format: one `action = key` per line; `#` starts a comment; `key` is one character or `space`.
//! A rebound action stops responding to its default key. Typing mode, the playlist, language and sleep timer pickers, `Enter`, the arrows, `Tab`,
//! the tab numbers `1`-`5`, `j`/`k`/`P`/`=`, and the list commands `t`/`g`/`G`/`S`/`A`/`R`/`H` are fixed and cannot be bound.
//! The arrows always keep their own meaning, even when `seek_back`/`seek_forward` are rebound.

use std::collections::{HashMap, HashSet};

/// The configurable actions and their default keys.
pub const ACTIONS: &[(&str, char)] = &[
    ("play_pause", ' '),
    ("next", 'n'),
    ("prev", 'p'),
    ("quit", 'q'),
    ("search", '/'),
    ("queue_add", 'a'),
    ("open", 'o'),
    ("play_one", 'i'),
    ("artist", 'b'),
    ("filter", 'v'),
    ("go_to_playing", '.'),
    ("move_down", 'J'),
    ("move_up", 'K'),
    ("remove", 'x'),
    ("new_playlist", 'N'),
    ("favorite", 'f'),
    ("favorite_selected", 'F'),
    ("playlist_add", 'c'),
    ("playlist_add_selected", 'C'),
    ("shuffle", 's'),
    ("repeat", 'r'),
    ("sleep", 'z'),
    ("mini", 'M'),
    ("queue_pane", 'W'),
    ("volume_up", '+'),
    ("volume_down", '-'),
    ("volume_up_big", '>'),
    ("volume_down_big", '<'),
    ("mute", 'm'),
    ("seek_back", 'h'),
    ("seek_forward", 'l'),
    ("kind_next", ']'),
    ("kind_prev", '['),
    ("language", 'L'),
    ("color", 'T'),
];

/// Keys that are fixed in the TUI (tab numbers, movement, and so on). They cannot be bound to an action.
const RESERVED: &[char] = &[
    '1', '2', '3', '4', '5', '?', '=', 'j', 'k', 'P', // tabs, movement, bulk play
    't', 'g', 'G', 'S', 'A', 'R', 'H', // Library lists, first/last row
    'O', // open the playing track in Spotify
];

/// The key map. The default (empty) map leaves every key as it is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KeyMap {
    /// The user's key -> the default key of the action it was bound to.
    to_default: HashMap<char, char>,
    /// The default keys of rebound actions (they no longer respond).
    freed: HashSet<char>,
    /// The default key -> the user's key (for the hints).
    shown: HashMap<char, char>,
}

fn key_of(spec: &str) -> Option<char> {
    if spec == "space" {
        return Some(' ');
    }
    let mut it = spec.chars();
    match (it.next(), it.next()) {
        (Some(c), None) if !c.is_control() => Some(c),
        _ => None,
    }
}

impl KeyMap {
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut bound: HashMap<&str, char> = HashMap::new();
        for (i, raw) in text.lines().enumerate() {
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let n = i + 1;
            let (action, spec) = line
                .split_once('=')
                .ok_or_else(|| format!("line {n}: expected `action = key`"))?;
            let (action, spec) = (action.trim(), spec.trim());
            let (name, _) = ACTIONS
                .iter()
                .find(|(a, _)| *a == action)
                .ok_or_else(|| format!("line {n}: unknown action `{action}`"))?;
            let key = key_of(spec)
                .ok_or_else(|| format!("line {n}: `{spec}` is not one character or `space`"))?;
            if RESERVED.contains(&key) {
                return Err(format!(
                    "line {n}: `{spec}` is a fixed key and cannot be used"
                ));
            }
            if bound.insert(name, key).is_some() {
                return Err(format!("line {n}: `{action}` is set twice"));
            }
        }
        let mut map = KeyMap::default();
        let mut used: HashMap<char, &str> = HashMap::new();
        // Every action's final key (the user's, or the default if it is not rebound).
        for (name, default) in ACTIONS {
            let key = bound.get(name).copied().unwrap_or(*default);
            if let Some(other) = used.insert(key, name) {
                return Err(format!(
                    "key `{}` is used by both `{other}` and `{name}`",
                    if key == ' ' {
                        "space".to_string()
                    } else {
                        key.to_string()
                    }
                ));
            }
            if key != *default {
                map.to_default.insert(key, *default);
                map.freed.insert(*default);
                map.shown.insert(*default, key);
            }
        }
        // A default key that another action took over is not "freed"; the user's key maps to it already.
        map.freed.retain(|d| !map.to_default.contains_key(d));
        Ok(map)
    }

    /// The default key that a pressed character stands for. `None` if the character is no longer bound.
    pub fn translate(&self, c: char) -> Option<char> {
        if let Some(d) = self.to_default.get(&c) {
            Some(*d)
        } else if self.freed.contains(&c) {
            None
        } else {
            Some(c)
        }
    }

    /// The text to show for a key hint (`f/F`, `+/-`, `space`, and so on) after rebinding. Words such as `Enter` are left as they are.
    pub fn show(&self, hint: &str) -> String {
        if self.shown.is_empty() {
            return hint.to_string();
        }
        let chars: Vec<char> = hint.chars().collect();
        if chars
            .windows(2)
            .any(|w| w[0].is_alphabetic() && w[1].is_alphabetic())
        {
            return if hint == "space" {
                self.shown
                    .get(&' ')
                    .map_or_else(|| hint.to_string(), |c| c.to_string())
            } else {
                hint.to_string()
            };
        }
        chars
            .iter()
            .map(|c| self.shown.get(c).copied().unwrap_or(*c))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_number_key_of_every_tab_is_reserved() {
        for t in crate::tui::app::Tab::ALL {
            assert!(
                RESERVED.contains(&t.key()),
                "{} is the key of a tab",
                t.key()
            );
        }
    }

    #[test]
    fn keys_used_by_a_tab_or_list_are_fixed() {
        // Binding an action to one of these would make the Home / Library / list command unreachable.
        for k in ['t', 'g', 'G', 'S', 'A', 'R', 'H', 'O'] {
            let err = KeyMap::parse(&format!("next = {k}")).unwrap_err();
            assert!(err.contains("fixed key"), "{k}: {err}");
        }
    }

    #[test]
    fn keys_of_the_removed_home_lists_can_be_bound_now() {
        for k in ['d', 'w'] {
            assert!(KeyMap::parse(&format!("next = {k}")).is_ok(), "{k}");
        }
    }

    #[test]
    fn the_example_in_the_docs_is_valid() {
        let docs = include_str!("../../../../docs/configuration.md");
        let example = docs.split("```").find(|b| b.contains("\nnext = "));
        KeyMap::parse(example.expect("an example")).unwrap();
    }

    #[test]
    fn an_empty_file_changes_nothing() {
        let m = KeyMap::parse("\n# nothing here\n").unwrap();
        assert_eq!(m, KeyMap::default());
        assert_eq!(m.translate('n'), Some('n'));
        assert_eq!(m.show("f/F"), "f/F");
    }

    #[test]
    fn a_rebound_action_answers_to_the_new_key_only() {
        let m = KeyMap::parse("next = e   # my key\nplay_pause = space\nprev = w").unwrap();
        assert_eq!(
            m.translate('e'),
            Some('n'),
            "the new key acts as the default"
        );
        assert_eq!(m.translate('n'), None, "the old key no longer responds");
        assert_eq!(m.translate('x'), Some('x'), "other keys are untouched");
        assert_eq!(m.show("n"), "e");
        assert_eq!(m.show("p"), "w");
        assert_eq!(m.show("Enter"), "Enter", "words are never rewritten");
    }

    #[test]
    fn composite_hints_are_rewritten_per_key() {
        let m = KeyMap::parse("favorite = y\nvolume_up = u").unwrap();
        assert_eq!(m.show("f/F"), "y/F");
        assert_eq!(m.show("+/-"), "u/-");
        let m = KeyMap::parse("play_pause = y").unwrap();
        assert_eq!(m.show("space"), "y");
    }

    #[test]
    fn swapping_two_actions_works() {
        let m = KeyMap::parse("next = p\nprev = n").unwrap();
        assert_eq!(m.translate('p'), Some('n'));
        assert_eq!(m.translate('n'), Some('p'));
    }

    #[test]
    fn mistakes_are_reported_with_the_line_number() {
        for (text, needle) in [
            ("nxt = j", "line 1: unknown action `nxt`"),
            ("\nnext j", "line 2: expected"),
            ("next = jj", "line 1: `jj` is not one character"),
            ("next = e\nnext = x", "line 2: `next` is set twice"),
            ("next = q", "used by both"),
            ("next = e\nprev = e", "used by both"),
            ("next = 1", "fixed key"),
            ("next = j", "fixed key"),
        ] {
            let e = KeyMap::parse(text).unwrap_err();
            assert!(e.contains(needle), "{text:?}: {e}");
        }
    }
}
