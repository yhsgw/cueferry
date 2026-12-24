//! The keys of the mini view: the player only, without tabs and lists.

use super::*;

/// A terminal of at most this many rows shows the mini view by itself: a list would have no room.
const MINI_ROWS: u16 = 5;

impl App {
    /// The mini view is on screen.
    pub fn is_mini(&self) -> bool {
        self.mini || self.is_too_short()
    }

    /// The terminal has no room for the full view. (A height of 0 is not known yet.)
    pub fn is_too_short(&self) -> bool {
        (1..=MINI_ROWS).contains(&self.term_size.1)
    }

    /// A key in the mini view. The keys that act on a row do nothing, because no row is shown. `key` is already the
    /// default key of its action.
    pub(super) fn run_mini_key(&mut self, key: KeyEvent) -> Option<Cmd> {
        match key.code {
            // Not "back": an opened list is not on screen.
            KeyCode::Char('q') => Some(Cmd::Quit),
            KeyCode::Left
            | KeyCode::Right
            | KeyCode::Char(
                ' ' | 'n' | 'p' | '+' | '=' | '-' | '>' | '<' | 'm' | 'h' | 'l' | 's' | 'r' | 'f'
                | 'O' | 'z',
            ) => self.run_normal_key(key),
            KeyCode::Char('M') => {
                self.leave_mini();
                None
            }
            // These show something that needs the full view.
            KeyCode::Tab | KeyCode::Char('/' | '?' | 'c' | 'L' | 'T' | '1'..='5') => {
                if self.leave_mini() {
                    self.run_normal_key(key)
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    /// Go to the full view. `false` if the terminal is too short for it (the user is told).
    fn leave_mini(&mut self) -> bool {
        self.mini = false;
        if self.is_too_short() {
            self.message = Some(ts!("tui-mini-too-short").into());
            return false;
        }
        true
    }
}
