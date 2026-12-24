//! Key handling: one handler per mode (menu, picker, search input, normal). Everything they do goes through the
//! `App` state in `app.rs`, so the request-number rules stay together there.

use super::*;

impl App {
    pub(super) fn handle_menu_key(&mut self, key: KeyEvent) -> Option<Cmd> {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let len = self.menu_visible().len();
        match key.code {
            KeyCode::Esc => {
                self.mode = Mode::Normal;
                None
            }
            KeyCode::Down => self.menu_move(len, true),
            KeyCode::Up => self.menu_move(len, false),
            KeyCode::Char('n') if ctrl => self.menu_move(len, true),
            KeyCode::Char('p') if ctrl => self.menu_move(len, false),
            KeyCode::Backspace => {
                self.menu.filter.pop();
                self.menu.selected = 0;
                None
            }
            KeyCode::Char(c) if !ctrl => {
                self.menu.filter.push(c);
                self.menu.selected = 0;
                None
            }
            KeyCode::Enter => {
                let entry = *self.menu_visible().get(self.menu.selected)?;
                self.mode = Mode::Normal;
                self.run_normal_key(KeyEvent::new(entry.code, KeyModifiers::NONE))
            }
            _ => None,
        }
    }

    pub(super) fn menu_move(&mut self, len: usize, forward: bool) -> Option<Cmd> {
        self.menu.selected = if forward {
            (self.menu.selected + 1).min(len.saturating_sub(1))
        } else {
            self.menu.selected.saturating_sub(1)
        };
        None
    }

    /// The language picker. Its keys are fixed and never reach the normal-mode handler: a digit is a row here (not a tab),
    /// and `q` cancels (it does not quit or close the list below).
    pub(super) fn handle_language_key(&mut self, key: KeyEvent) -> Option<Cmd> {
        let rows = cueferry_i18n::Lang::picker_order().len();
        match list_key(key, &mut self.lang_cursor, rows)? {
            Picked::Close => {
                self.mode = Mode::Normal;
                None
            }
            Picked::Row(row) => self.choose_language(row),
        }
    }

    /// The color list. Moving shows the color; closing it goes back to the one in use.
    pub(super) fn handle_color_key(&mut self, key: KeyEvent) -> Option<Cmd> {
        let schemes = self.schemes();
        let picked = list_key(key, &mut self.color_cursor, schemes.len())?;
        self.mode = Mode::Normal;
        let Picked::Row(row) = picked else {
            return None;
        };
        self.scheme = *schemes.get(row)?;
        Some(Cmd::SaveColor(self.scheme))
    }

    /// Close the picker and, unless it is the language already in use, ask for the switch.
    fn choose_language(&mut self, row: usize) -> Option<Cmd> {
        self.mode = Mode::Normal;
        let chosen = *cueferry_i18n::Lang::picker_order().get(row)?;
        (chosen != cueferry_i18n::lang()).then_some(Cmd::SetLang(chosen))
    }

    pub(super) fn handle_sleep_key(&mut self, key: KeyEvent) -> Option<Cmd> {
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => {
                self.mode = Mode::Normal;
                None
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.sleep_cursor = (self.sleep_cursor + 1).min(SleepChoice::ALL.len() - 1);
                None
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.sleep_cursor = self.sleep_cursor.saturating_sub(1);
                None
            }
            KeyCode::Enter => {
                self.mode = Mode::Normal;
                SleepChoice::ALL
                    .get(self.sleep_cursor)
                    .map(|c| Cmd::Sleep(*c))
            }
            _ => None,
        }
    }

    pub(super) fn handle_pick_key(&mut self, key: KeyEvent) -> Option<Cmd> {
        let n = self.pick_candidates().len();
        match key.code {
            KeyCode::Esc => {
                self.picker = None;
                self.mode = Mode::Normal;
                None
            }
            KeyCode::Down | KeyCode::Char('j') => {
                if let Some(p) = &mut self.picker
                    && p.selected + 1 < n
                {
                    p.selected += 1;
                }
                None
            }
            KeyCode::Up | KeyCode::Char('k') => {
                if let Some(p) = &mut self.picker {
                    p.selected = p.selected.saturating_sub(1);
                }
                None
            }
            KeyCode::Enter => {
                let pick = self.picker.clone()?;
                let Some(target) = self
                    .pick_candidates()
                    .get(pick.selected)
                    .map(|p| (p.id.clone(), p.name.clone()))
                else {
                    // The list has not arrived yet, or there is nothing to add to.
                    self.message = Some(ts!("tui-no-playlist-loading").into());
                    return None;
                };
                self.picker = None;
                self.mode = Mode::Normal;
                Some(Cmd::AddToPlaylist {
                    id: target.0,
                    name: target.1,
                    uri: pick.uri,
                })
            }
            _ => None,
        }
    }

    pub fn handle_key(&mut self, key: KeyEvent) -> Option<Cmd> {
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            return Some(Cmd::Quit);
        }
        // An error that has been on screen for a while is taken as read.
        if self
            .message
            .as_ref()
            .is_some_and(|m| m.is_error() && m.is_old(self.now_ms))
        {
            self.message = None;
        }
        let cmd = match self.mode {
            Mode::Input => self.handle_input_key(key),
            Mode::Pick => self.handle_pick_key(key),
            Mode::Menu => self.handle_menu_key(key),
            Mode::Language => self.handle_language_key(key),
            Mode::Color => self.handle_color_key(key),
            Mode::Filter => self.handle_filter_key(key),
            Mode::Confirm => self.handle_confirm_key(key),
            Mode::Sleep => self.handle_sleep_key(key),
            Mode::NewPlaylist => self.handle_new_playlist_key(key),
            Mode::Normal => self.handle_normal_key(key),
        };
        // These start a track (perhaps the same one) somewhere else than the last seek.
        if let Some(
            Cmd::Play(Some(_)) | Cmd::PlayTracks(..) | Cmd::Next | Cmd::Prev | Cmd::SkipTo { .. },
        ) = cmd
        {
            self.held_seek = None;
        }
        // Moving down near the end of a long list reads on. (While typing, only the arrow moves in the list.)
        let down = match key.code {
            KeyCode::Down => true,
            KeyCode::PageDown | KeyCode::End | KeyCode::Char('j' | 'G') => {
                matches!(self.mode, Mode::Normal | Mode::Pick)
            }
            _ => false,
        };
        let in_a_list = !self.is_mini()
            && matches!(
                self.mode,
                Mode::Normal | Mode::Input | Mode::Pick | Mode::Filter
            );
        if down && cmd.is_none() && in_a_list {
            return self.ask_for_more();
        }
        cmd
    }

    pub(super) fn handle_input_key(&mut self, key: KeyEvent) -> Option<Cmd> {
        match key.code {
            KeyCode::Esc => {
                self.mode = Mode::Normal;
                self.edited_ms = None;
                None
            }
            KeyCode::Enter => {
                self.mode = Mode::Normal;
                self.submit_search()
            }
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.input.clear();
                self.input_cursor = 0;
                self.edited_ms = Some(self.now_ms);
                None
            }
            KeyCode::Tab => self.change_kind(true),
            KeyCode::BackTab => self.change_kind(false),
            // While typing, the user can move over the results.
            KeyCode::Down => {
                if self.selected + 1 < self.list_len() {
                    self.selected += 1;
                }
                None
            }
            KeyCode::Up => {
                self.selected = self.selected.saturating_sub(1);
                None
            }
            KeyCode::Left => {
                self.input_cursor = self.caret().saturating_sub(1);
                None
            }
            KeyCode::Right => {
                self.input_cursor = (self.caret() + 1).min(self.input.chars().count());
                None
            }
            KeyCode::Home => {
                self.input_cursor = 0;
                None
            }
            KeyCode::End => {
                self.input_cursor = self.input.chars().count();
                None
            }
            KeyCode::Backspace => {
                let caret = self.caret();
                if caret > 0 {
                    let from = self.byte_at(caret - 1);
                    let to = self.byte_at(caret);
                    self.input.replace_range(from..to, "");
                    self.input_cursor = caret - 1;
                    self.edited_ms = Some(self.now_ms);
                }
                None
            }
            KeyCode::Delete => {
                let caret = self.caret();
                if caret < self.input.chars().count() {
                    let from = self.byte_at(caret);
                    let to = self.byte_at(caret + 1);
                    self.input.replace_range(from..to, "");
                    self.edited_ms = Some(self.now_ms);
                }
                None
            }
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.insert_at_caret(c.encode_utf8(&mut [0; 4]));
                None
            }
            _ => None,
        }
    }

    pub(super) fn handle_normal_key(&mut self, mut key: KeyEvent) -> Option<Cmd> {
        // Apply the user's key settings: a rebound key acts as the default key of its action.
        if let KeyCode::Char(c) = key.code {
            // Ctrl combinations are not bound to anything here (Ctrl-C is handled before this).
            if key.modifiers.contains(KeyModifiers::CONTROL) {
                return None;
            }
            key.code = KeyCode::Char(self.keymap.translate(c)?);
        }
        if self.is_mini() {
            return self.run_mini_key(key);
        }
        self.run_normal_key(key)
    }

    fn open_library_list(&mut self, kind: Browse) -> Cmd {
        Cmd::OpenBrowse {
            token: self.begin_open(None),
            kind,
            id: String::new(),
            name: String::new(),
        }
    }

    /// The action of a default key. The launcher calls this directly, so the user's key settings do not apply.
    pub(super) fn run_normal_key(&mut self, key: KeyEvent) -> Option<Cmd> {
        // The keys that act on the selected row.
        if let KeyCode::Enter | KeyCode::Char('P' | 'i' | 'o' | 'a' | 'b' | 'F' | 'C') = key.code
            && self.row_hidden()
        {
            return None;
        }
        match key.code {
            KeyCode::Char('?') => {
                self.menu = Menu::default();
                self.mode = Mode::Menu;
                None
            }
            // Inside an opened list `q` goes back like Esc; at the root it quits (Ctrl-C quits from anywhere).
            KeyCode::Char('q') if self.list_open() => self.close_list(),
            KeyCode::Char('q') => Some(Cmd::Quit),
            KeyCode::Char('L') => {
                self.open_language_picker(cueferry_i18n::lang());
                None
            }
            KeyCode::Char(' ') => Some(if self.view.status == "playing" {
                Cmd::Pause
            } else {
                Cmd::Play(None)
            }),
            KeyCode::Char('n') => Some(Cmd::Next),
            KeyCode::Char('p') => Some(Cmd::Prev),
            KeyCode::Char('+') | KeyCode::Char('=') => Some(self.volume_by(VOLUME_STEP)),
            KeyCode::Char('-') => Some(self.volume_by(-VOLUME_STEP)),
            KeyCode::Char('>') => Some(self.volume_by(VOLUME_BIG_STEP)),
            KeyCode::Char('<') => Some(self.volume_by(-VOLUME_BIG_STEP)),
            KeyCode::Char('m') => self.toggle_mute(),
            KeyCode::Left | KeyCode::Char('h') => Some(self.seek_by(-10_000)),
            KeyCode::Right | KeyCode::Char('l') => Some(self.seek_by(10_000)),
            KeyCode::Char('s') => {
                self.view.shuffle = !self.view.shuffle;
                Some(Cmd::Shuffle(self.view.shuffle))
            }
            KeyCode::Char('r') => {
                let next = match self.view.repeat.as_str() {
                    "off" | "" => "context",
                    "context" => "track",
                    _ => "off",
                };
                self.view.repeat = next.to_string();
                Some(Cmd::Repeat(next))
            }
            KeyCode::Char(c @ ('f' | 'F')) => {
                let (uri, _) = self.track_target(c == 'F')?;
                Some(Cmd::ToggleFavorite(uri))
            }
            KeyCode::Char(c @ ('c' | 'C')) => {
                let (uri, title) = self.track_target(c == 'C')?;
                self.picker = Some(Picker {
                    uri,
                    title,
                    selected: 0,
                });
                self.mode = Mode::Pick;
                // Fetch the list again each time it opens (to reflect changes made elsewhere).
                Some(Cmd::LoadPlaylists)
            }
            // Open the playing track's page on Spotify (the link back that goes with the cover and the metadata).
            KeyCode::Char('O') => {
                let url = self
                    .view
                    .track
                    .as_ref()
                    .and_then(|t| cueferry_proto::uri::track_web_url(&t.uri));
                match url {
                    Some(url) => {
                        self.message = Some(ts!("tui-opening-spotify").into());
                        Some(Cmd::OpenUrl(url))
                    }
                    None => {
                        self.message = Some(ts!("tui-open-nothing").into());
                        None
                    }
                }
            }
            KeyCode::Char('/') => {
                self.switch_to(Tab::Search);
                // Searching shows the search: lists opened over the results are closed (so the same term can be searched again).
                self.stacks[0] = Stack::default();
                self.end_filter();
                self.selected = 0;
                self.mode = Mode::Input;
                self.input_cursor = self.input.chars().count();
                // The previous term stays, so it can be edited (Ctrl-U clears it).
                self.edited_ms = None;
                None
            }
            KeyCode::Char(']') if self.tab == Tab::Search => self.change_kind_key(true),
            KeyCode::Char('[') if self.tab == Tab::Search => self.change_kind_key(false),
            // Open a playlist, an album, or an artist from the list on screen, over it.
            KeyCode::Char('o') if self.shown_items().is_some() => {
                let (open, name) = self.open_target()?;
                let uri = match &open {
                    (None, id) => Some(format!("spotify:playlist:{id}")),
                    (Some(Browse::Album), id) => Some(format!("spotify:album:{id}")),
                    _ => None,
                };
                let token = self.begin_open(uri);
                Some(match open {
                    (None, id) => Cmd::OpenPlaylist { token, id, name },
                    (Some(kind), id) => Cmd::OpenBrowse {
                        token,
                        kind,
                        id,
                        name,
                    },
                })
            }
            KeyCode::Tab => self.goto(self.tab.next()),
            KeyCode::Char(c) if Tab::from_key(c).is_some() => {
                let tab = Tab::from_key(c)?;
                self.goto(tab)
            }
            KeyCode::Char('j') | KeyCode::Down => {
                self.move_cursor(1);
                None
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.move_cursor(-1);
                None
            }
            KeyCode::PageDown => {
                self.move_cursor(PAGE_ROWS as isize);
                None
            }
            KeyCode::PageUp => {
                self.move_cursor(-(PAGE_ROWS as isize));
                None
            }
            KeyCode::Home | KeyCode::Char('g') => {
                self.move_cursor(isize::MIN);
                None
            }
            KeyCode::End | KeyCode::Char('G') => {
                self.move_cursor(isize::MAX);
                None
            }
            // In the Library, open your Liked Songs, saved albums, followed artists, history, or top artists in the Library tab.
            KeyCode::Char(c @ ('S' | 'A' | 'R' | 'H' | 't'))
                if self.tab == Tab::Library && !self.list_open() =>
            {
                let (_, kind) = Browse::LIBRARY.into_iter().find(|(k, _)| *k == c)?;
                Some(self.open_library_list(kind))
            }
            // The rows above the playlists are the same lists.
            KeyCode::Enter | KeyCode::Char('o')
                if self.tab == Tab::Library
                    && !self.list_open()
                    && self.selected < Browse::LIBRARY.len() =>
            {
                Some(self.open_library_list(Browse::LIBRARY[self.selected].1))
            }
            // The albums of the artist of the selected track or album.
            KeyCode::Char('b') => {
                let Some((id, name)) = self.artist_target() else {
                    self.message = Some(ts!("tui-artist-unknown").into());
                    return None;
                };
                Some(Cmd::OpenBrowse {
                    token: self.begin_open(None),
                    kind: Browse::Artist,
                    id,
                    name,
                })
            }
            // In a list or the search results: play from the selected row to the end (at most what the daemon accepts).
            KeyCode::Char('P') if self.shown_items().is_some() => self.play_from_here(),
            // Only this track (in the search results `Enter` does that).
            KeyCode::Char('i') if self.shown_items().is_some() => {
                let it = self.selected_item()?;
                valid_playable_uri(&it.uri).then(|| Cmd::Play(Some(it.uri.clone())))
            }
            KeyCode::Char('P') if self.tab == Tab::Library && !self.list_open() => {
                let p = self.playlist_at(self.selected)?;
                Some(Cmd::Play(Some(format!("spotify:playlist:{}", p.id))))
            }
            // After a failed search, Enter on the Search tab sends it again.
            KeyCode::Enter
                if self.tab == Tab::Search
                    && !self.list_open()
                    && self.search_state() == SearchState::Failed =>
            {
                self.submit_search()
            }
            KeyCode::Enter if self.tab == Tab::Devices => {
                let d = self.devices.get(self.selected)?;
                if d.is_active {
                    self.message = Some(t!("tui-device-already-active", name = d.name).into());
                    return None;
                }
                if d.is_restricted {
                    self.message = Some(t!("tui-device-restricted", name = d.name).into());
                    return None;
                }
                self.message = Some(t!("tui-device-switching", name = d.name).into());
                Some(Cmd::UseDevice(d.name.clone()))
            }
            KeyCode::Enter if self.tab == Tab::Queue => {
                let t = self.view.queue.get(self.selected)?;
                if self.selected >= cueferry_proto::SKIP_TO_MAX_ROWS {
                    self.message = Some(
                        t!(
                            "tui-skip-rows-limit",
                            rows = cueferry_proto::SKIP_TO_MAX_ROWS
                        )
                        .into(),
                    );
                    return None;
                }
                self.message = Some(t!("tui-skip-ahead", name = t.title()).into());
                Some(Cmd::SkipTo {
                    index: self.selected,
                    uri: t.uri.clone(),
                    name: t.title(),
                })
            }
            KeyCode::Enter if self.tab == Tab::Home && !self.list_open() => {
                let it = self.home.get(self.selected)?;
                Some(Cmd::Play(Some(it.uri.clone())))
            }
            // Open the tracks of the selected album in the results list (Esc comes back here).
            KeyCode::Char('o') if self.tab == Tab::Home && !self.list_open() => {
                let it = self.home.get(self.selected)?.clone();
                let id = it.uri.strip_prefix("spotify:album:")?.to_string();
                let name = it.name.clone();
                Some(Cmd::OpenBrowse {
                    token: self.begin_open(Some(it.uri.clone())),
                    kind: Browse::Album,
                    id,
                    name,
                })
            }
            KeyCode::Enter if self.tab == Tab::Library && !self.list_open() => {
                let p = self.playlist_at(self.selected)?.clone();
                // The contents of someone else's playlist cannot be fetched because of a Spotify rule. Play it without opening it.
                if p.readable == Some(false) {
                    self.message = Some(ts!("tui-playlist-play-only").into());
                    return Some(Cmd::Play(Some(format!("spotify:playlist:{}", p.id))));
                }
                let (id, name) = (p.id.clone(), p.name.clone());
                Some(Cmd::OpenPlaylist {
                    // A number shared with search. Results of earlier searches, or of a list opened earlier, are not used.
                    token: self.begin_open(Some(format!("spotify:playlist:{id}"))),
                    id,
                    name,
                })
            }
            // In an opened list a track plays on to the end of the list. The search results are not a list to play on.
            KeyCode::Enter if self.list_open() && self.track_selected() => self.play_from_here(),
            KeyCode::Enter => {
                let it = self.selected_item()?;
                if valid_playable_uri(&it.uri) || valid_context_uri(&it.uri) {
                    Some(Cmd::Play(Some(it.uri.clone())))
                } else {
                    self.message = Some(ts!("tui-cannot-play-kind").into());
                    None
                }
            }
            KeyCode::Char('a') => {
                let it = self.selected_item()?;
                if valid_playable_uri(&it.uri) {
                    Some(Cmd::QueueAdd(it.uri.clone()))
                } else {
                    self.message = Some(ts!("tui-only-tracks-queue").into());
                    None
                }
            }
            // Show only the rows with a text in them (typing it again edits it).
            KeyCode::Char('v') if self.can_filter() => {
                self.mode = Mode::Filter;
                None
            }
            // Change the opened playlist.
            KeyCode::Char('J') => self.move_row(true),
            KeyCode::Char('K') => self.move_row(false),
            KeyCode::Char('x') => self.ask_to_remove(),
            KeyCode::Char('N') if self.tab == Tab::Library && !self.list_open() => {
                self.new_name.clear();
                self.mode = Mode::NewPlaylist;
                None
            }
            KeyCode::Char('M') => {
                self.mini = true;
                None
            }
            KeyCode::Char('T') => {
                let schemes = self.schemes();
                self.color_cursor = schemes.iter().position(|s| *s == self.scheme).unwrap_or(0);
                self.mode = Mode::Color;
                None
            }
            KeyCode::Char('W') => {
                self.toggle_queue_pane();
                None
            }
            KeyCode::Char('z') => {
                self.sleep_cursor = 0;
                self.mode = Mode::Sleep;
                None
            }
            KeyCode::Char('.') => {
                self.go_to_playing();
                None
            }
            KeyCode::Esc if !self.filter.is_empty() => {
                self.end_filter();
                None
            }
            // Close the newest list of this tab.
            KeyCode::Esc => self.close_list(),
            _ => None,
        }
    }
}

/// What a key did in a numbered list.
enum Picked {
    Close,
    Row(usize),
}

/// A key in a numbered list of `rows` rows. `None`: it moved the cursor, or it does nothing here.
fn list_key(key: KeyEvent, cursor: &mut usize, rows: usize) -> Option<Picked> {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let last = rows.saturating_sub(1);
    match key.code {
        KeyCode::Esc | KeyCode::Char('q') if !ctrl => return Some(Picked::Close),
        KeyCode::Down | KeyCode::Char('j') => *cursor = (*cursor + 1).min(last),
        KeyCode::Char('n') if ctrl => *cursor = (*cursor + 1).min(last),
        KeyCode::Up | KeyCode::Char('k') => *cursor = cursor.saturating_sub(1),
        KeyCode::Char('p') if ctrl => *cursor = cursor.saturating_sub(1),
        KeyCode::Enter => return Some(Picked::Row(*cursor)),
        // 1-9 choose that row at once (the rows after the ninth are reached by moving).
        KeyCode::Char(c @ '1'..='9') if !ctrl => {
            let row = c as usize - '1' as usize;
            return (row <= last).then_some(Picked::Row(row));
        }
        _ => {}
    }
    None
}
