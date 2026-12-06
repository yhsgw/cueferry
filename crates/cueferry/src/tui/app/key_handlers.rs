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
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let langs = cueferry_i18n::Lang::picker_order();
        let last = langs.len().saturating_sub(1);
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') if !ctrl => {
                self.mode = Mode::Normal;
                None
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.lang_cursor = (self.lang_cursor + 1).min(last);
                None
            }
            KeyCode::Char('n') if ctrl => {
                self.lang_cursor = (self.lang_cursor + 1).min(last);
                None
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.lang_cursor = self.lang_cursor.saturating_sub(1);
                None
            }
            KeyCode::Char('p') if ctrl => {
                self.lang_cursor = self.lang_cursor.saturating_sub(1);
                None
            }
            KeyCode::Enter => self.choose_language(self.lang_cursor),
            // 1-9 choose that row at once (the rows after the ninth are reached by moving).
            KeyCode::Char(c @ '1'..='9') if !ctrl => {
                let row = c as usize - '1' as usize;
                if row <= last {
                    self.choose_language(row)
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    /// Close the picker and, unless it is the language already in use, ask for the switch.
    fn choose_language(&mut self, row: usize) -> Option<Cmd> {
        self.mode = Mode::Normal;
        let chosen = *cueferry_i18n::Lang::picker_order().get(row)?;
        (chosen != cueferry_i18n::lang()).then_some(Cmd::SetLang(chosen))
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
        match self.mode {
            Mode::Input => self.handle_input_key(key),
            Mode::Pick => self.handle_pick_key(key),
            Mode::Menu => self.handle_menu_key(key),
            Mode::Language => self.handle_language_key(key),
            Mode::Normal => self.handle_normal_key(key),
        }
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
        self.run_normal_key(key)
    }

    /// The action of a default key. The launcher calls this directly, so the user's key settings do not apply.
    pub(super) fn run_normal_key(&mut self, key: KeyEvent) -> Option<Cmd> {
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
            // Even on rapid presses, use the value sent just before as the base (advance the apparent value until the server state arrives).
            KeyCode::Char('+') | KeyCode::Char('=') => {
                // Advance only the display for now (the next state corrects it to the real value).
                self.view.volume = self.view.volume.saturating_add(VOLUME_STEP as u8).min(100);
                Some(Cmd::VolumeDelta(VOLUME_STEP))
            }
            KeyCode::Char('-') => {
                self.view.volume = self.view.volume.saturating_sub(VOLUME_STEP as u8);
                Some(Cmd::VolumeDelta(-VOLUME_STEP))
            }
            KeyCode::Left | KeyCode::Char('h') => Some(Cmd::SeekMs(self.seek_target(-10_000))),
            KeyCode::Right | KeyCode::Char('l') => Some(Cmd::SeekMs(self.seek_target(10_000))),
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
            KeyCode::Char('/') => {
                self.switch_to(Tab::Search);
                // Searching shows the search: lists opened over the results are closed (so the same term can be searched again).
                self.stacks[0] = Stack::default();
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
                let token = self.begin_open();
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
                if self.selected + 1 < self.list_len() {
                    self.selected += 1;
                }
                None
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.selected = self.selected.saturating_sub(1);
                None
            }
            KeyCode::PageDown => {
                self.selected = (self.selected + PAGE_ROWS).min(self.list_len().saturating_sub(1));
                None
            }
            KeyCode::PageUp => {
                self.selected = self.selected.saturating_sub(PAGE_ROWS);
                None
            }
            KeyCode::Home | KeyCode::Char('g') => {
                self.selected = 0;
                None
            }
            KeyCode::End | KeyCode::Char('G') => {
                self.selected = self.list_len().saturating_sub(1);
                None
            }
            // In the library, play the playlist (one whose contents cannot be read can still be played).
            KeyCode::Char(c @ ('A' | 'R' | 'H'))
                if self.tab == Tab::Library && !self.list_open() =>
            {
                let kind = match c {
                    'A' => Browse::SavedAlbums,
                    'R' => Browse::FollowedArtists,
                    _ => Browse::Recent,
                };
                Some(Cmd::OpenBrowse {
                    token: self.begin_open(),
                    kind,
                    id: String::new(),
                    name: String::new(),
                })
            }
            // In a list or the search results: play from the selected row to the end (at most what the daemon accepts).
            KeyCode::Char('P') if self.shown_items().is_some() => {
                let rows = self.shown_items()?;
                if rows.is_empty() {
                    return None;
                }
                // The cursor has to be on a track. Rows further down that are not playable (an album, or a malformed URI)
                // are left out, so the daemon, which refuses a whole list for one bad URI, never gets one.
                if !rows
                    .get(self.selected)
                    .is_some_and(|i| valid_playable_uri(&i.uri))
                {
                    self.message = Some(ts!("tui-play-from-here-tracks").into());
                    return None;
                }
                let uris: Vec<String> = rows
                    .iter()
                    .skip(self.selected)
                    .filter(|i| valid_playable_uri(&i.uri))
                    .take(cueferry_proto::PLAY_TRACKS_MAX)
                    .map(|i| i.uri.clone())
                    .collect();
                Some(Cmd::PlayTracks(uris))
            }
            KeyCode::Char('P') if self.tab == Tab::Library && !self.list_open() => {
                let p = self.playlists.get(self.selected)?;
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
                    self.message = Some(t!("tui-device-already-active", name = d.name));
                    return None;
                }
                if d.is_restricted {
                    self.message = Some(t!("tui-device-restricted", name = d.name));
                    return None;
                }
                self.message = Some(t!("tui-device-switching", name = d.name));
                Some(Cmd::UseDevice(d.name.clone()))
            }
            KeyCode::Enter if self.tab == Tab::Queue => {
                let t = self.view.queue.get(self.selected)?;
                if self.selected >= cueferry_proto::SKIP_TO_MAX_ROWS {
                    self.message = Some(t!(
                        "tui-skip-rows-limit",
                        rows = cueferry_proto::SKIP_TO_MAX_ROWS
                    ));
                    return None;
                }
                self.message = Some(t!("tui-skip-ahead", name = t.name));
                Some(Cmd::SkipTo {
                    index: self.selected,
                    uri: t.uri.clone(),
                    name: t.name.clone(),
                })
            }
            KeyCode::Enter if self.tab == Tab::Home && !self.list_open() => {
                let it = self.home.get(self.selected)?;
                Some(Cmd::Play(Some(it.uri.clone())))
            }
            // Your own mix and your top artists, opened in the results list (Esc comes back here).
            KeyCode::Char(c @ ('m' | 't' | 'd' | 'w'))
                if self.tab == Tab::Home && !self.list_open() =>
            {
                let kind = match c {
                    'm' => Browse::TopMix,
                    't' => Browse::TopArtists,
                    'd' => Browse::Rediscover,
                    _ => Browse::NewReleases,
                };
                // Asked for a few minutes ago: show that again instead of asking Spotify.
                if let Some(Discovered {
                    title,
                    items,
                    albums,
                    ..
                }) = self
                    .discovery
                    .iter()
                    .find(|d| {
                        d.kind == kind && self.now_ms.saturating_sub(d.at_ms) <= DISCOVERY_TTL_MS
                    })
                    .cloned()
                {
                    // The same as a fresh answer: this also cancels a request that is still on its way.
                    self.begin_open();
                    self.message = Some(title.clone());
                    self.push_view(
                        Tab::Home,
                        ListView {
                            title,
                            items,
                            albums,
                            by_album: false,
                            other_cursor: 0,
                        },
                    );
                    return None;
                }
                Some(Cmd::OpenBrowse {
                    token: self.begin_open(),
                    kind,
                    id: String::new(),
                    name: String::new(),
                })
            }
            // Open the tracks of the selected album in the results list (Esc comes back here).
            KeyCode::Char('o') if self.tab == Tab::Home && !self.list_open() => {
                let it = self.home.get(self.selected)?;
                let id = it.uri.strip_prefix("spotify:album:")?.to_string();
                let name = it.name.clone();
                Some(Cmd::OpenBrowse {
                    token: self.begin_open(),
                    kind: Browse::Album,
                    id,
                    name,
                })
            }
            KeyCode::Enter if self.tab == Tab::Library && !self.list_open() => {
                let p = self.playlists.get(self.selected)?;
                // The contents of someone else's playlist cannot be fetched because of a Spotify rule. Play it without opening it.
                if p.readable == Some(false) {
                    self.message = Some(ts!("tui-playlist-play-only").into());
                    return Some(Cmd::Play(Some(format!("spotify:playlist:{}", p.id))));
                }
                let (id, name) = (p.id.clone(), p.name.clone());
                Some(Cmd::OpenPlaylist {
                    // A number shared with search. Results of earlier searches, or of a list opened earlier, are not used.
                    token: self.begin_open(),
                    id,
                    name,
                })
            }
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
            // `v` switches a mix between tracks and albums (the view).
            KeyCode::Char('v') if self.list_view().is_some_and(|v| v.albums.is_some()) => {
                let here = self.selected;
                // Each view keeps its own row.
                let there = self.list_view_mut().map(|v| {
                    v.by_album = !v.by_album;
                    std::mem::replace(&mut v.other_cursor, here)
                });
                self.selected = there.unwrap_or(0).min(self.list_len().saturating_sub(1));
                None
            }
            // Close the newest list of this tab.
            KeyCode::Esc => self.close_list(),
            _ => None,
        }
    }
}
