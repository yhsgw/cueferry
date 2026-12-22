//! Finding a row of the list on screen: the filter (`v`) and the way to the playing track (`.`).
//!
//! `selected` is always a row of the whole list. The filter only decides which rows are drawn and which ones the cursor
//! can go to, so what a key does with the selected row (such as playing on from it) is the same with and without it.

use super::*;

impl App {
    /// The list on screen can be filtered: an opened list, or the playlists. (The search results are a search already.)
    pub(super) fn can_filter(&self) -> bool {
        (self.list_open() || self.tab == Tab::Library) && self.list_len() > 0
    }

    /// The rows to draw: all of them, or those that have every word of the filter in the name, the detail or the album.
    pub fn visible_rows(&self) -> Vec<usize> {
        let words = self.filter.to_lowercase();
        let words: Vec<&str> = words.split_whitespace().collect();
        let has = |parts: &[&str]| {
            let text = parts.join("\n").to_lowercase();
            words.iter().all(|w| text.contains(w))
        };
        (0..self.list_len())
            .filter(|&n| {
                words.is_empty()
                    || match self.list_view() {
                        Some(v) => {
                            let it = &v.items[n];
                            let album = it.album.as_ref().map_or("", |(name, _)| name);
                            has(&[&it.name, it.detail.as_deref().unwrap_or(""), album])
                        }
                        None => match self.playlist_at(n) {
                            Some(p) => has(&[&p.name]),
                            None => has(&[&Browse::LIBRARY[n].1.title("")]),
                        },
                    }
            })
            .collect()
    }

    /// The filter leaves no row, so the cursor is on a hidden one: nothing may be done to it.
    pub(super) fn row_hidden(&self) -> bool {
        !self.filter.is_empty() && self.visible_rows().is_empty()
    }

    /// Move the cursor over the rows that are drawn, stopping at both ends.
    pub(super) fn move_cursor(&mut self, by: isize) {
        let rows = self.visible_rows();
        let Some(last) = rows.len().checked_sub(1) else {
            return;
        };
        let at = rows.partition_point(|&n| n < self.selected);
        self.selected = rows[at.saturating_add_signed(by).min(last)];
    }

    /// Put the cursor on a drawn row after the rows or the filter changed: the same one if it still is, or the next.
    pub(super) fn settle_cursor(&mut self) {
        if !self.filter.is_empty() {
            self.move_cursor(0);
        }
    }

    /// Show every row again. The cursor stays on its row.
    pub(super) fn end_filter(&mut self) {
        self.filter.clear();
        if self.mode == Mode::Filter {
            self.mode = Mode::Normal;
        }
    }

    pub(super) fn handle_filter_key(&mut self, key: KeyEvent) -> Option<Cmd> {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Esc => self.end_filter(),
            KeyCode::Enter => self.mode = Mode::Normal,
            KeyCode::Down => self.move_cursor(1),
            KeyCode::Up => self.move_cursor(-1),
            KeyCode::Char('u') if ctrl => self.filter.clear(),
            KeyCode::Backspace => {
                self.filter.pop();
                self.settle_cursor();
            }
            KeyCode::Char(c) if !ctrl => {
                self.filter.push(c);
                self.settle_cursor();
            }
            _ => {}
        }
        None
    }

    /// Move to the next row that is the playing track (it can be in a list twice). A filter that hides it ends.
    pub(super) fn go_to_playing(&mut self) {
        let from = self.selected + 1;
        let rows = self.shown_items().unwrap_or_default();
        let found = (0..rows.len())
            .map(|n| (from + n) % rows.len())
            .find(|&n| self.is_current(&rows[n].uri));
        match found {
            Some(n) => {
                self.selected = n;
                if !self.visible_rows().contains(&n) {
                    self.end_filter();
                }
            }
            None => self.message = Some(ts!("tui-playing-not-here").into()),
        }
    }
}
