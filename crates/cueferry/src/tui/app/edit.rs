//! Changing the playlist on screen: moving a row (`J`, `K`), removing a track (`x`), and creating a playlist (`N`).
//!
//! A move is shown at once and sent when the keys rest, so a run of presses is one request. Only one change is on its
//! way at a time: the positions of the next one are right only after it. When a change fails, what is on screen may be
//! wrong, so the list is read again in place, and nothing can be changed until it was.

use super::*;

/// A run of moves is sent when no key moved a row for this long (milliseconds).
pub(super) const SAVE_AFTER_MS: u64 = 400;

/// A change to the playlist with this ID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Edit {
    /// Move the track `uri` from one position to another (both 0-based in the whole playlist; `to` is where it ends up).
    Move {
        id: String,
        uri: String,
        from: u32,
        to: u32,
    },
    /// Remove every copy of a track. Spotify documents no way to remove only one of them.
    Remove {
        id: String,
        uri: String,
        name: String,
    },
}

impl Edit {
    fn id(&self) -> &str {
        match self {
            Edit::Move { id, .. } | Edit::Remove { id, .. } => id,
        }
    }
}

/// The track that `x` asks about. It is fixed when the question opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Removal {
    pub id: String,
    pub uri: String,
    pub name: String,
}

/// The changes that are not saved yet.
#[derive(Debug, Default)]
pub(super) struct Edits {
    /// Moves that are only on screen so far, as one (`Edit::Move`).
    pending: Option<Edit>,
    /// When a key last moved a row.
    pressed_ms: u64,
    /// Sent, and not answered yet.
    sent: Option<Edit>,
    /// The playlist that is being read again.
    reloading: Option<String>,
    /// Playlists whose rows on screen may be wrong.
    stale: Vec<String>,
}

impl Edits {
    /// A change to this playlist is not settled, so a page of it read now may not fit.
    fn unsettled(&self, id: &str) -> bool {
        let edits = [&self.pending, &self.sent];
        self.reloading.as_deref() == Some(id) || edits.into_iter().flatten().any(|e| e.id() == id)
    }
}

fn list_uri(id: &str) -> String {
    format!("spotify:playlist:{id}")
}

impl App {
    /// The ID of the opened playlist on screen. Its rows could be read, so it is yours or a collaborative one.
    fn playlist_on_screen(&self) -> Option<String> {
        let uri = self.list_view()?.uri.as_deref()?;
        uri.strip_prefix("spotify:playlist:").map(str::to_string)
    }

    pub fn can_edit(&self) -> bool {
        self.playlist_on_screen().is_some()
    }

    /// The list on screen may change under a page that is read now.
    pub(super) fn unsettled_here(&self) -> bool {
        self.playlist_on_screen()
            .is_some_and(|id| self.edits.unsettled(&id))
    }

    /// The opened views of a playlist (it can be open in more than one tab).
    fn views_of(&mut self, id: &str) -> impl Iterator<Item = &mut ListView> {
        let uri = list_uri(id);
        self.stacks
            .iter_mut()
            .flat_map(|s| &mut s.levels)
            .map(|l| &mut l.view)
            .filter(move |v| v.uri.as_ref() == Some(&uri))
    }

    /// Before a change to `id`: the rows on screen have to be right. If they are not, `Err` has the request that reads them.
    fn check_rows(&mut self, id: &str) -> Result<(), Option<Cmd>> {
        if self.edits.stale.iter().any(|s| s == id) && !self.edits.unsettled(id) {
            return Err(self.start_reload(id.to_string()));
        }
        if self.edits.reloading.is_some() || matches!(self.edits.sent, Some(Edit::Remove { .. })) {
            self.say_saving();
            return Err(None);
        }
        Ok(())
    }

    fn say_saving(&mut self) {
        self.message = Some(ts!("tui-edit-saving").into());
    }

    /// `J` / `K`: move the selected row down or up by one.
    pub(super) fn move_row(&mut self, down: bool) -> Option<Cmd> {
        let id = self.playlist_on_screen()?;
        if !self.filter.is_empty() {
            self.message = Some(ts!("tui-edit-filtered").into());
            return None;
        }
        if let Err(cmd) = self.check_rows(&id) {
            return cmd;
        }
        let n = self.selected;
        let m = n.checked_add_signed(if down { 1 } else { -1 })?;
        let rows = &self.list_view()?.items;
        let row = rows.get(n)?;
        let Some(next) = rows.get(m) else {
            // The end of what was read: read on, so that the row can go further.
            return self.ask_for_more();
        };
        let (uri, from, to) = (row.uri.clone(), row.position?, next.position?);

        let mut cmd = None;
        match &mut self.edits.pending {
            Some(Edit::Move {
                id: i,
                uri: u,
                to: t,
                ..
            }) if *i == id && *u == uri && *t == from => *t = to,
            other => {
                if other.is_some() {
                    if self.edits.sent.is_some() {
                        self.say_saving();
                        return None;
                    }
                    cmd = self.send_pending();
                }
                self.edits.pending = Some(Edit::Move {
                    id: id.clone(),
                    uri,
                    from,
                    to,
                });
            }
        }
        self.edits.pressed_ms = self.now_ms;
        self.selected = m;
        for v in self.views_of(&id) {
            // A page that is on its way was asked for before this.
            if let Some(more) = &mut v.more {
                more.drop_page();
            }
            shift(&mut v.items, from, to);
        }
        cmd
    }

    /// Send the moves that are only on screen so far.
    fn send_pending(&mut self) -> Option<Cmd> {
        let edit = self.edits.pending.take()?;
        if matches!(&edit, Edit::Move { from, to, .. } if from == to) {
            return None;
        }
        self.edits.sent = Some(edit.clone());
        Some(Cmd::Edit(edit))
    }

    /// Receive the passing of time: send the moves when the keys rest and nothing else is on its way.
    pub fn on_edit_tick(&mut self) -> Option<Cmd> {
        let rested = self.now_ms.saturating_sub(self.edits.pressed_ms) >= SAVE_AFTER_MS;
        if !rested || self.edits.sent.is_some() || self.edits.reloading.is_some() {
            return None;
        }
        self.send_pending()
    }

    /// Before quitting: the moves that were not sent yet.
    pub fn take_unsaved(&mut self) -> Option<Cmd> {
        self.send_pending()
    }

    /// A change is on its way.
    pub fn saving(&self) -> bool {
        self.edits.sent.is_some()
    }

    /// The answer to `Cmd::Edit`.
    pub fn on_edited(&mut self, r: Result<(), String>) -> Option<Cmd> {
        let sent = self.edits.sent.take()?;
        match r {
            Ok(()) => {
                if let Edit::Remove { id, uri, name } = &sent {
                    self.remove_rows(id, uri);
                    self.message = Some(t!("tui-removed", name = name).into());
                }
                None
            }
            Err(e) => {
                self.message = Some(Message::error(t!("tui-error", e = e)));
                let id = sent.id();
                // What was built on it is wrong now.
                self.edits.pending.take_if(|p| p.id() == id);
                if self.removal.take_if(|r| r.id == id).is_some() {
                    self.mode = Mode::Normal;
                }
                self.start_reload(id.to_string())
            }
        }
    }

    /// Read a playlist again, if it is still open somewhere.
    fn start_reload(&mut self, id: String) -> Option<Cmd> {
        self.edits.stale.retain(|s| *s != id);
        for v in self.views_of(&id) {
            if let Some(more) = &mut v.more {
                more.drop_page();
            }
        }
        self.views_of(&id).next()?;
        self.edits.reloading = Some(id.clone());
        Some(Cmd::ReloadPlaylist(id))
    }

    /// The answer to `Cmd::ReloadPlaylist`: the first page.
    pub fn on_reloaded(&mut self, id: &str, r: Result<Vec<Item>, String>, more: Option<More>) {
        self.edits.reloading.take_if(|i| i == id);
        match r {
            Ok(items) => {
                for v in self.views_of(id) {
                    v.items.clone_from(&items);
                    v.more.clone_from(&more);
                }
                self.selected = self.selected.min(self.list_len().saturating_sub(1));
                self.settle_cursor();
            }
            Err(e) => {
                self.edits.stale.push(id.to_string());
                self.message = Some(Message::error(t!("tui-error", e = e)));
            }
        }
    }

    /// The rows of a playlist were just opened. If a change to it is on its way, they may be from before it.
    pub(super) fn note_opened(&mut self, uri: Option<&str>) {
        let Some(id) = uri.and_then(|u| u.strip_prefix("spotify:playlist:")) else {
            return;
        };
        self.edits.stale.retain(|s| s != id);
        if self.edits.unsettled(id) {
            self.edits.stale.push(id.to_string());
        }
    }

    /// `x`: ask whether to remove the selected track.
    pub(super) fn ask_to_remove(&mut self) -> Option<Cmd> {
        let id = self.playlist_on_screen()?;
        let it = self.selected_item()?;
        if !valid_playable_uri(&it.uri) {
            self.message = Some(ts!("tui-edit-not-removable").into());
            return None;
        }
        let (uri, name) = (it.uri.clone(), it.name.clone());
        if let Err(cmd) = self.check_rows(&id) {
            return cmd;
        }
        self.removal = Some(Removal { id, uri, name });
        self.mode = Mode::Confirm;
        None
    }

    /// What the question has to add: how often the track is in the list, and that not all of the list was read.
    pub fn removal_notes(&self) -> Vec<String> {
        let (Some(r), Some(view)) = (&self.removal, self.list_view()) else {
            return Vec::new();
        };
        let copies = view.items.iter().filter(|i| i.uri == r.uri).count();
        let copies = (copies > 1).then(|| t!("tui-remove-copies", n = copies));
        let unread = view.more.is_some();
        let unread = unread.then(|| ts!("tui-remove-unread").to_string());
        copies.into_iter().chain(unread).collect()
    }

    /// The question of `x`. Only `y` removes.
    pub(super) fn handle_confirm_key(&mut self, key: KeyEvent) -> Option<Cmd> {
        match key.code {
            KeyCode::Char('y') => {
                // The moves before it are saved first (that takes a moment, and the question stays).
                if self.edits.sent.is_some() || self.edits.pending.is_some() {
                    self.say_saving();
                    return None;
                }
                self.mode = Mode::Normal;
                let Removal { id, uri, name } = self.removal.take()?;
                for v in self.views_of(&id) {
                    if let Some(more) = &mut v.more {
                        more.drop_page();
                    }
                }
                let edit = Edit::Remove { id, uri, name };
                self.edits.sent = Some(edit.clone());
                Some(Cmd::Edit(edit))
            }
            KeyCode::Esc | KeyCode::Char('n' | 'q') => {
                self.removal = None;
                self.mode = Mode::Normal;
                None
            }
            _ => None,
        }
    }

    /// Every copy of `uri` was removed from the playlist: take the rows away and move the rest up.
    fn remove_rows(&mut self, id: &str, uri: &str) {
        if self.playlist_on_screen().as_deref() == Some(id) {
            let rows = self.shown_items().unwrap_or_default().iter();
            self.selected -= rows.take(self.selected).filter(|i| i.uri == uri).count();
        }
        let mut most = 0;
        for v in self.views_of(id) {
            let mut gone = 0;
            v.items.retain_mut(|it| {
                if it.uri == uri {
                    gone += 1;
                    return false;
                }
                it.position = it.position.map(|p| p.saturating_sub(gone));
                true
            });
            if let Some(more) = &mut v.more {
                more.shift(-i64::from(gone));
            }
            most = most.max(gone);
        }
        self.selected = self.selected.min(self.list_len().saturating_sub(1));
        self.settle_cursor();
        if let Some(p) = self.playlists.iter_mut().find(|p| p.id == id) {
            p.total_items = p.total_items.map(|n| n.saturating_sub(most));
        }
    }

    /// Typing the name of a new playlist.
    pub(super) fn handle_new_playlist_key(&mut self, key: KeyEvent) -> Option<Cmd> {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Esc => self.mode = Mode::Normal,
            KeyCode::Enter => {
                self.mode = Mode::Normal;
                let name = self.new_name.trim();
                return (!name.is_empty()).then(|| Cmd::CreatePlaylist(name.to_string()));
            }
            KeyCode::Char('u') if ctrl => self.new_name.clear(),
            KeyCode::Backspace => {
                self.new_name.pop();
            }
            KeyCode::Char(c) if !ctrl => self.new_name.push(c),
            _ => {}
        }
        None
    }

    /// The answer to `Cmd::CreatePlaylist`: Spotify puts a new playlist first.
    pub fn on_created(&mut self, r: Result<Playlist, String>) {
        let p = match r {
            Ok(p) => p,
            Err(e) => {
                self.message = Some(Message::error(t!("tui-error", e = e)));
                return;
            }
        };
        self.message = Some(t!("tui-playlist-created", name = p.name).into());
        // The list may have been read again in the meantime.
        if !self.playlists.iter().any(|q| q.id == p.id) {
            self.playlists.insert(0, p);
            if let Some(more) = &mut self.playlists_more {
                more.shift(1);
            }
            // The chooser stays on its row.
            if let Some(pick) = &mut self.picker {
                pick.selected += 1;
            }
        }
        if self.tab == Tab::Library && !self.list_open() && self.mode == Mode::Normal {
            self.end_filter();
            self.selected = Browse::LIBRARY.len();
        }
    }
}

/// Move the row at position `from` to `to`, and the rows between them by one the other way. Positions have gaps where a
/// row cannot be read.
fn shift(items: &mut [Item], from: u32, to: u32) {
    for it in items.iter_mut() {
        it.position = it.position.map(|p| match p {
            p if p == from => to,
            p if from < p && p <= to => p - 1,
            p if to <= p && p < from => p + 1,
            p => p,
        });
    }
    items.sort_by_key(|it| it.position);
}
