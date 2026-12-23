use super::paging::MORE_RETRY_MS;
use super::*;
use serde_json::json;

fn key(c: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE)
}
fn code(c: KeyCode) -> KeyEvent {
    KeyEvent::new(c, KeyModifiers::NONE)
}

fn playing_state() -> Value {
    json!({
        "connected": true, "is_active": true, "device_name": "cueferry-soloist",
        "status": "playing",
        "track": {"uri": "spotify:track:1", "name": "rise", "artists": ["Origa"],
                  "album": "OST", "duration_ms": 200_000},
        "position_ms": 50_000, "position_ts_ms": 1_000, "speed": 1.0,
        "volume": 40, "shuffle": false, "repeat": "off",
        "queue": [{"uri": "spotify:track:2", "name": "next one", "artists": ["B"],
                   "album": null, "duration_ms": 1000}]
    })
}

fn app_playing() -> App {
    let mut a = App::new();
    a.set_state(&playing_state());
    a.link = Link::Connected;
    a.now_ms = 1_000;
    a
}

fn items() -> Vec<Item> {
    vec![
        Item {
            name: "rise".into(),
            uri: "spotify:track:1".into(),
            detail: Some("Origa".into()),
            album: None,
            artist: None,
            position: None,
            duration_ms: None,
        },
        Item {
            name: "an album".into(),
            uri: "spotify:album:9".into(),
            detail: None,
            album: None,
            artist: None,
            position: None,
            duration_ms: None,
        },
    ]
}

#[test]
fn view_parses_the_backend_state() {
    let v = View::from_state(&playing_state());
    assert!(v.backend_connected && v.is_active);
    assert_eq!(v.track.as_ref().unwrap().name, "rise");
    assert_eq!(v.queue.len(), 1);
    assert_eq!(v.volume, 40);
    // Even with incomplete JSON, do not panic.
    let _ = View::from_state(&json!({}));
    let _ = View::from_state(&Value::Null);
}

#[test]
fn position_is_interpolated_only_while_playing_and_never_exceeds_the_duration() {
    let v = View::from_state(&playing_state());
    assert_eq!(v.position_at(1_000), 50_000);
    assert_eq!(v.position_at(4_000), 53_000);
    assert_eq!(
        v.position_at(10_000_000),
        200_000,
        "does not exceed the track length"
    );
    assert_eq!(
        v.position_at(500),
        50_000,
        "no interpolation for a time before the reference"
    );
    let mut paused = playing_state();
    paused["status"] = json!("paused");
    assert_eq!(View::from_state(&paused).position_at(9_000), 50_000);
}

#[test]
fn space_toggles_pause_and_play() {
    let mut a = app_playing();
    assert_eq!(a.handle_key(key(' ')), Some(Cmd::Pause));
    a.view.status = "paused".into();
    assert_eq!(a.handle_key(key(' ')), Some(Cmd::Play(None)));
}

#[test]
fn g_and_capital_g_jump_to_the_first_and_last_row() {
    let mut a = app_with_queue(25);
    a.handle_key(key('G'));
    assert_eq!(a.selected, 24);
    a.handle_key(key('g'));
    assert_eq!(a.selected, 0);
    let mut e = App::new();
    e.handle_key(key('G'));
    assert_eq!(e.selected, 0);
    // While typing they are text.
    let mut t = App::new();
    t.handle_key(key('/'));
    t.handle_key(key('g'));
    t.handle_key(key('G'));
    assert_eq!(t.input, "gG");
}

#[test]
fn q_goes_back_inside_a_list_and_quits_at_the_root() {
    let mut a = App::new();
    let before = searched_then_opened_album(&mut a);
    assert_eq!(a.handle_key(key('q')), None, "q closes the list");
    assert_eq!(a.results, before);
    assert_eq!(a.selected, 1, "the cursor is back on the album");
    assert_eq!(
        a.handle_key(key('q')),
        Some(Cmd::Quit),
        "nothing left to close"
    );
}

#[test]
fn q_closes_nested_lists_one_level_at_a_time_then_quits() {
    let mut a = App::new();
    let (token, kind) = open_home_list(&mut a);
    a.on_browse_items(token, kind, "", Ok(items()), None);
    assert_eq!(a.handle_key(key('q')), None);
    assert!(!a.list_open());
    assert_eq!(a.handle_key(key('q')), Some(Cmd::Quit), "Home root quits");
}

#[test]
fn q_acts_like_esc_for_a_pending_open_and_ctrl_c_still_quits_in_a_list() {
    let mut a = App::new();
    searched_then_opened_album(&mut a);
    let id = a.last_search_id;
    a.handle_key(key('q'));
    assert_ne!(a.last_search_id, id, "the same invalidation as Esc");
    let mut b = App::new();
    searched_then_opened_album(&mut b);
    let ctrl_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
    assert_eq!(b.handle_key(ctrl_c), Some(Cmd::Quit));
}

#[test]
fn a_rebound_quit_goes_back_too_and_the_menu_row_follows_the_state() {
    let mut a = App::new();
    a.keymap = super::super::keys::KeyMap::parse("quit = y\nnext = q").unwrap();
    searched_then_opened_album(&mut a);
    assert_eq!(a.handle_key(key('q')), Some(Cmd::Next), "q is next now");
    assert!(a.list_open());
    assert_eq!(a.handle_key(key('y')), None, "y goes back");
    assert!(!a.list_open());
    assert_eq!(a.handle_key(key('y')), Some(Cmd::Quit));
    // The launcher row of q says Back while a list is open and Quit otherwise.
    let mut b = App::new();
    let label = |b: &App| {
        b.menu_entries()
            .into_iter()
            .find(|m| m.key == "q")
            .map(|m| m.label)
    };
    assert_eq!(label(&b), Some(ts!("tui-hint-quit")));
    searched_then_opened_album(&mut b);
    assert_eq!(label(&b), Some(ts!("tui-hint-back")));
}

#[test]
fn q_is_text_in_typing_and_the_menu() {
    let mut a = App::new();
    a.handle_key(key('/'));
    assert_eq!(a.handle_key(key('q')), None);
    assert_eq!(a.input, "q");
    let mut b = App::new();
    open_menu(&mut b);
    assert_eq!(b.handle_key(key('q')), None);
    assert_eq!(b.menu.filter, "q");
}

#[test]
fn the_number_keys_and_tab_follow_the_tab_order_home_search_queue_library_devices() {
    let order = [
        Tab::Home,
        Tab::Search,
        Tab::Queue,
        Tab::Library,
        Tab::Devices,
    ];
    let mut a = App::new();
    for (i, tab) in order.iter().enumerate() {
        a.handle_key(key(char::from(b'1' + i as u8)));
        assert_eq!(a.tab, *tab, "key {}", i + 1);
    }
    a.handle_key(key('1'));
    for tab in order.iter().cycle().skip(1).take(6) {
        a.handle_key(code(KeyCode::Tab));
        assert_eq!(a.tab, *tab, "Tab goes to the next one and wraps");
    }
}

#[test]
fn starting_on_home_asks_for_the_home_list_once_when_the_link_comes_up() {
    let mut a = App::new();
    assert_eq!(a.on_link_up(), None, "not on Home: nothing to ask");
    let mut a = App::new();
    a.start_on_home();
    assert_eq!(a.tab, Tab::Home);
    assert!(a.home_loading());
    assert_eq!(a.on_link_up(), Some(Cmd::LoadHome));
    assert_eq!(a.on_link_up(), None, "a reconnection does not ask again");
}

#[test]
fn a_loaded_home_is_not_asked_for_again_and_a_failed_one_can_be_retried_with_1() {
    let mut a = App::new();
    a.start_on_home();
    a.now_ms = 1_000;
    a.on_home(Err("boom".into()));
    assert!(!a.home_loading() && a.home_failed());
    // `1` on Home again asks, because nothing was loaded.
    assert_eq!(a.handle_key(key('1')), Some(Cmd::LoadHome));
    a.on_home(Ok(vec![]));
    assert!(!a.home_loading() && !a.home_failed());
    assert_eq!(a.handle_key(key('1')), None, "fresh: not fetched again");
    assert_eq!(a.on_link_up(), None);
}

#[test]
fn slash_leaves_home_for_search_when_starting_on_home() {
    let mut a = App::new();
    a.start_on_home();
    a.handle_key(key('/'));
    assert_eq!(a.tab, Tab::Search);
    assert_eq!(a.mode, Mode::Input);
}

#[test]
fn a_successful_retry_clears_the_home_error() {
    let mut a = App::new();
    a.start_on_home();
    a.on_home(Err("boom".into()));
    assert!(a.message.as_deref().is_some_and(|m| m.contains("boom")));
    a.on_home(Ok(vec![]));
    assert_eq!(a.message, None, "the old error is gone");
    // A message that is not about Home stays.
    a.message = Some("other".into());
    a.on_home(Ok(vec![]));
    assert_eq!(a.message.as_deref(), Some("other"));
}

/// Type `abc` on the Search tab and press Enter; returns the id of the search that was sent.
fn search_abc(a: &mut App) -> u64 {
    a.handle_key(key('/'));
    for c in "abc".chars() {
        a.handle_key(key(c));
    }
    let Some(Cmd::Search { id, .. }) = a.handle_key(code(KeyCode::Enter)) else {
        panic!("Enter should send the search");
    };
    id
}

#[test]
fn closing_a_list_does_not_discard_a_search_in_flight() {
    for dismiss in ['q', 'E', '4'] {
        let mut a = App::new();
        opened_from_library(&mut a);
        let id = search_abc(&mut a);
        a.handle_key(key('4')); // back to the Library, whose list is still open
        assert!(a.list_open());
        a.handle_key(if dismiss == 'E' {
            code(KeyCode::Esc)
        } else {
            key(dismiss)
        });
        assert!(!a.list_open(), "{dismiss}: the list closed");
        a.on_search_result(id, items(), None);
        assert_eq!(a.results, items(), "{dismiss}: the late result is kept");
        a.handle_key(key('/'));
        assert_eq!(
            a.handle_key(code(KeyCode::Enter)),
            None,
            "{dismiss}: the same term is not sent again"
        );
    }
}

#[test]
fn opening_a_list_supersedes_a_search_in_flight_and_the_term_can_be_sent_again() {
    let mut a = App::new();
    let id = search_abc(&mut a);
    a.handle_key(key('4')); // the Library root
    let Some(Cmd::OpenBrowse { token, kind, .. }) = a.handle_key(key('A')) else {
        panic!("A should open the saved albums");
    };
    a.on_search_result(id, items(), None);
    assert!(a.results.is_empty(), "the old search is ignored");
    a.on_browse_items(token, kind, "", Ok(items()), None);
    assert!(a.list_open());
    a.handle_key(key('/'));
    let Some(Cmd::Search {
        id: again, query, ..
    }) = a.handle_key(code(KeyCode::Enter))
    else {
        panic!("the term was never shown, so it is sent again");
    };
    assert_eq!(query, "abc");
    assert_ne!(again, id);
}

#[test]
fn quit_keys() {
    let mut a = App::new();
    assert_eq!(a.handle_key(key('q')), Some(Cmd::Quit));
    let ctrl_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
    assert_eq!(a.handle_key(ctrl_c), Some(Cmd::Quit));
    // Even while typing, Ctrl-C quits.
    a.handle_key(key('/'));
    assert_eq!(a.handle_key(ctrl_c), Some(Cmd::Quit));
}

#[test]
fn ctrl_modified_keys_do_nothing_in_normal_mode() {
    let mut a = app_playing();
    for c in ['q', 'n', 'p', 's', 'r', 'h', 'l', 'f', 'j', '/', '?'] {
        let k = KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL);
        assert_eq!(a.handle_key(k), None, "Ctrl-{c} must not act as {c}");
    }
    assert_eq!(a.mode, Mode::Normal);
}

#[test]
fn home_end_and_page_keys_move_the_cursor_and_stop_at_the_ends() {
    let mut a = app_with_queue(25);
    a.handle_key(code(KeyCode::PageDown));
    assert_eq!(a.selected, 10);
    a.handle_key(code(KeyCode::PageDown));
    a.handle_key(code(KeyCode::PageDown));
    assert_eq!(a.selected, 24, "stops at the last row");
    a.handle_key(code(KeyCode::PageUp));
    assert_eq!(a.selected, 14);
    a.handle_key(code(KeyCode::Home));
    assert_eq!(a.selected, 0);
    a.handle_key(code(KeyCode::PageUp));
    assert_eq!(a.selected, 0, "stops at the first row");
    a.handle_key(code(KeyCode::End));
    assert_eq!(a.selected, 24);
    let mut empty = App::new();
    empty.handle_key(code(KeyCode::End));
    assert_eq!(empty.selected, 0);
}

#[test]
fn slash_keeps_the_last_term_for_editing_and_ctrl_u_clears_it() {
    let mut a = App::new();
    a.handle_key(key('/'));
    for c in "abc".chars() {
        a.handle_key(key(c));
    }
    a.handle_key(code(KeyCode::Esc));
    a.handle_key(key('/'));
    assert_eq!(a.input, "abc", "the previous term is kept");
    a.handle_key(code(KeyCode::Backspace));
    a.handle_key(key('d'));
    assert_eq!(a.input, "abd");
    a.handle_key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
    assert_eq!(a.input, "");
    assert_eq!(a.mode, Mode::Input);
}

#[test]
fn transport_keys() {
    let mut a = app_playing();
    assert_eq!(a.handle_key(key('n')), Some(Cmd::Next));
    assert_eq!(a.handle_key(key('p')), Some(Cmd::Prev));
    assert_eq!(a.handle_key(key('+')), Some(Cmd::VolumeDelta(1)));
    assert_eq!(a.handle_key(key('-')), Some(Cmd::VolumeDelta(-1)));
    assert_eq!(a.handle_key(key('s')), Some(Cmd::Shuffle(true)));
    assert_eq!(a.handle_key(key('r')), Some(Cmd::Repeat("context")));
    a.view.repeat = "context".into();
    assert_eq!(a.handle_key(key('r')), Some(Cmd::Repeat("track")));
    a.view.repeat = "track".into();
    assert_eq!(a.handle_key(key('r')), Some(Cmd::Repeat("off")));
}

#[test]
fn volume_is_clamped() {
    let mut a = app_playing();
    a.view.volume = 98;
    assert_eq!(a.handle_key(key('+')), Some(Cmd::VolumeDelta(1)));
    a.view.volume = 3;
    assert_eq!(a.handle_key(key('-')), Some(Cmd::VolumeDelta(-1)));
}

#[test]
fn seek_uses_the_interpolated_position_and_stays_in_range() {
    let mut a = app_playing();
    a.now_ms = 6_000; // the position is 55_000
    assert_eq!(
        a.handle_key(code(KeyCode::Right)),
        Some(Cmd::SeekMs(65_000))
    );
    assert_eq!(a.handle_key(key('h')), Some(Cmd::SeekMs(55_000)));
    a.now_ms = 60_000; // long after the last seek, the state is the base again
    a.view.position_ms = 3_000;
    a.view.position_ts_ms = 60_000;
    assert_eq!(a.handle_key(key('h')), Some(Cmd::SeekMs(0)));
    a.now_ms = 120_000;
    a.view.position_ts_ms = 120_000;
    a.view.position_ms = 195_000;
    assert_eq!(a.handle_key(key('l')), Some(Cmd::SeekMs(200_000)));
}

#[test]
fn search_input_flow() {
    let mut a = App::new();
    assert_eq!(a.handle_key(key('/')), None);
    assert_eq!(a.mode, Mode::Input);
    // While typing, keys such as `q` are treated as characters.
    for c in "qr x".chars() {
        assert_eq!(a.handle_key(key(c)), None);
    }
    assert_eq!(a.input, "qr x");
    a.handle_key(code(KeyCode::Backspace));
    assert_eq!(a.input, "qr ");
    let cmd = a.handle_key(code(KeyCode::Enter));
    assert_eq!(
        cmd,
        Some(Cmd::Search {
            id: 1,
            query: "qr".into(),
            kind: Kind::Track,
        })
    );
    assert_eq!(a.mode, Mode::Normal);
}

#[test]
fn empty_search_and_escape_do_nothing() {
    let mut a = App::new();
    a.handle_key(key('/'));
    assert_eq!(a.handle_key(code(KeyCode::Enter)), None);
    a.handle_key(key('/'));
    a.handle_key(key('x'));
    assert_eq!(a.handle_key(code(KeyCode::Esc)), None);
    assert_eq!(a.mode, Mode::Normal);
    assert_eq!(a.last_search_id, 0);
}

#[test]
fn stale_search_results_are_discarded() {
    let mut a = App::new();
    a.handle_key(key('/'));
    a.handle_key(key('a'));
    a.handle_key(code(KeyCode::Enter)); // id 1
    a.handle_key(key('/'));
    a.handle_key(key('b'));
    a.handle_key(code(KeyCode::Enter)); // id 2
    a.on_search_result(2, items(), None);
    a.on_search_result(1, vec![], None); // an old result that arrived late
    assert_eq!(a.results.len(), 2);
}

#[test]
fn selection_moves_within_bounds_and_enter_plays_tracks_only() {
    let mut a = App::new();
    a.last_search_id = 1;
    a.on_search_result(1, items(), None);
    a.handle_key(key('k'));
    assert_eq!(a.selected, 0);
    assert_eq!(
        a.handle_key(code(KeyCode::Enter)),
        Some(Cmd::Play(Some("spotify:track:1".into())))
    );
    a.handle_key(key('j'));
    a.handle_key(key('j'));
    assert_eq!(a.selected, 1, "does not go past the end");
    // An album can be played as a context.
    assert_eq!(
        a.handle_key(code(KeyCode::Enter)),
        Some(Cmd::Play(Some("spotify:album:9".into())))
    );
    // For a kind that cannot be played, show the reason.
    a.results[1].uri = "spotify:user:x".into();
    assert_eq!(a.handle_key(code(KeyCode::Enter)), None);
    assert!(a.message.as_deref().unwrap().contains("cannot be played"));
}

#[test]
fn a_adds_the_selected_track_to_the_queue() {
    let mut a = App::new();
    a.last_search_id = 1;
    a.on_search_result(1, items(), None);
    assert_eq!(
        a.handle_key(key('a')),
        Some(Cmd::QueueAdd("spotify:track:1".into()))
    );
    a.handle_key(key('j'));
    assert_eq!(a.handle_key(key('a')), None);
}

#[test]
fn keys_without_results_do_not_panic() {
    let mut a = App::new();
    assert_eq!(a.handle_key(code(KeyCode::Enter)), None);
    assert_eq!(a.handle_key(key('a')), None);
    a.handle_key(key('j'));
    a.handle_key(code(KeyCode::Tab));
    a.handle_key(key('j'));
    a.handle_key(key('x'));
}

fn app_with_queue(n: usize) -> App {
    let mut st = playing_state();
    st["queue"] = json!(
        (0..n)
            .map(
                |i| json!({"uri": format!("spotify:track:q{i}"), "name": format!("song {i}"),
                        "artists": ["B"], "album": null, "duration_ms": 1000})
            )
            .collect::<Vec<_>>()
    );
    let mut a = App::new();
    a.set_state(&st);
    a.link = Link::Connected;
    a.handle_key(key('3'));
    a
}

#[test]
fn enter_on_a_queue_row_skips_to_it_and_says_so() {
    let mut a = app_with_queue(4);
    a.selected = 2;
    assert_eq!(
        a.handle_key(code(KeyCode::Enter)),
        Some(Cmd::SkipTo {
            index: 2,
            uri: "spotify:track:q2".into(),
            name: "song 2".into()
        })
    );
    assert!(a.message.as_deref().is_some_and(|m| m.contains("song 2")));
}

#[test]
fn enter_on_the_first_queue_row_is_a_single_skip_target() {
    let mut a = app_with_queue(4);
    assert_eq!(
        a.handle_key(code(KeyCode::Enter)),
        Some(Cmd::SkipTo {
            index: 0,
            uri: "spotify:track:q0".into(),
            name: "song 0".into()
        })
    );
}

#[test]
fn enter_on_an_empty_queue_does_nothing() {
    let mut a = app_with_queue(0);
    assert_eq!(a.handle_key(code(KeyCode::Enter)), None);
    assert_eq!(a.message, None);
}

#[test]
fn a_row_too_far_down_is_refused_on_screen_not_sent() {
    let mut a = app_with_queue(25);
    a.selected = 20;
    assert_eq!(a.handle_key(code(KeyCode::Enter)), None);
    assert!(a.message.is_some(), "the reason is shown");
    a.selected = 19;
    assert!(matches!(
        a.handle_key(code(KeyCode::Enter)),
        Some(Cmd::SkipTo { index: 19, .. })
    ));
}

#[test]
fn enter_on_other_tabs_is_unchanged_by_the_queue_binding() {
    // The Search tab still plays the selected result; the Devices tab still switches.
    let mut a = app_playing();
    a.on_search_result(0, items(), None);
    a.selected = 0;
    assert_eq!(
        a.handle_key(code(KeyCode::Enter)),
        Some(Cmd::Play(Some("spotify:track:1".into())))
    );
}

#[test]
fn tabs_cycle_and_can_be_selected_directly() {
    let mut a = App::new();
    assert_eq!(a.tab, Tab::Search);
    a.handle_key(code(KeyCode::Tab));
    assert_eq!(a.tab, Tab::Queue);
    a.handle_key(code(KeyCode::Tab));
    assert_eq!(a.tab, Tab::Library);
    a.handle_key(key('2'));
    assert_eq!(a.tab, Tab::Search);
    a.handle_key(key('3'));
    assert_eq!(a.tab, Tab::Queue);
}

#[test]
fn empty_results_are_said_in_the_list_area_not_in_the_status_line() {
    let mut a = App::new();
    a.last_search_id = 1;
    a.sent = Some((Kind::Track, "zz".into()));
    a.on_search_result(1, vec![], None);
    assert_eq!(a.search_state(), SearchState::Empty);
    assert_eq!(a.message, None);
}

#[test]
fn a_successful_command_does_not_wipe_an_unrelated_message() {
    let mut a = App::new();
    a.message = Some("Searching…".into());
    a.on_command_done(Ok(String::new()));
    assert_eq!(a.message.as_deref(), Some("Searching…"));
    a.on_command_done(Ok("Added to the queue".into()));
    assert_eq!(a.message.as_deref(), Some("Added to the queue"));
    a.on_command_done(Err("failed".into()));
    assert!(a.message.as_deref().unwrap().contains("failed"));
    // A silent success does not clear the error display.
    a.on_command_done(Ok(String::new()));
    assert!(a.message.as_deref().unwrap().contains("failed"));
}

/// The row of the first playlist in the Library tab: the lists of yours come before them.
const FIRST_PLAYLIST: usize = Browse::LIBRARY.len();

fn playlists() -> Vec<Playlist> {
    vec![
        Playlist {
            id: "p1".into(),
            name: "mix".into(),
            total_items: Some(3),
            readable: Some(true),
        },
        Playlist {
            id: "p2".into(),
            name: "other".into(),
            total_items: None,
            readable: None,
        },
    ]
}

#[test]
fn entering_the_library_tab_requests_the_playlists() {
    let mut a = App::new();
    assert_eq!(a.handle_key(key('4')), Some(Cmd::LoadPlaylists));
    a.handle_key(key('2'));
    // Even when entering after a full cycle with Tab, a fetch is requested.
    a.handle_key(code(KeyCode::Tab));
    assert_eq!(a.handle_key(code(KeyCode::Tab)), Some(Cmd::LoadPlaylists));
}

#[test]
fn library_selection_and_open() {
    let mut a = App::new();
    a.handle_key(key('4'));
    a.on_playlists(playlists(), None);
    a.selected = FIRST_PLAYLIST;
    a.handle_key(key('j'));
    assert_eq!(a.selected, FIRST_PLAYLIST + 1);
    a.handle_key(key('j'));
    assert_eq!(a.selected, FIRST_PLAYLIST + 1, "does not go past the end");
    assert_eq!(
        a.handle_key(code(KeyCode::Enter)),
        Some(Cmd::OpenPlaylist {
            token: 1,
            id: "p2".into(),
            name: "other".into()
        })
    );
}

#[test]
fn opened_playlist_items_are_shown_in_the_library_so_play_and_queue_keys_work() {
    let mut a = App::new();
    a.handle_key(key('4'));
    a.on_playlists(playlists(), None);
    a.selected = FIRST_PLAYLIST;
    a.handle_key(code(KeyCode::Enter)); // open (token 1)
    a.on_playlist_items(1, "mix", Ok(items()), None);
    assert_eq!(a.tab, Tab::Library);
    assert!(a.results.is_empty(), "the search results are not touched");
    assert_eq!(a.shown_items().unwrap().len(), 2);
    assert_eq!(a.selected, 0);
    assert!(a.message.as_deref().unwrap().contains("mix"));
    assert_eq!(
        a.handle_key(key('a')),
        Some(Cmd::QueueAdd("spotify:track:1".into()))
    );
    // Inside the list, Enter plays on from the row instead of opening a playlist.
    assert_eq!(
        a.handle_key(code(KeyCode::Enter)),
        Some(Cmd::PlayTracks(
            vec!["spotify:track:1".into()],
            from("spotify:playlist:p1", None)
        ))
    );
}

#[test]
fn playlist_errors_are_shown_not_swallowed() {
    let mut a = App::new();
    a.last_search_id = 1;
    a.on_playlist_items(
        1,
        "mix",
        Err("the contents of this playlist cannot be retrieved".into()),
        None,
    );
    assert!(
        a.message
            .as_deref()
            .unwrap()
            .contains("cannot be retrieved")
    );
    assert_eq!(a.tab, Tab::Search);
    a.on_playlists_error("missing scope".into());
    assert!(a.message.as_deref().unwrap().contains("missing scope"));
}

fn mixed_playlists() -> Vec<Playlist> {
    let p = |id: &str, readable| Playlist {
        id: id.into(),
        name: format!("pl-{id}"),
        total_items: Some(5),
        readable,
    };
    vec![
        p("own", Some(true)),
        p("followed", Some(false)),
        p("unknown", None),
    ]
}

#[test]
fn enter_opens_readable_playlists_and_plays_the_ones_whose_items_cannot_be_read() {
    let mut a = App::new();
    a.handle_key(key('4'));
    a.on_playlists(mixed_playlists(), None);
    a.selected = FIRST_PLAYLIST;
    // Readable: open the contents.
    assert!(matches!(
        a.handle_key(code(KeyCode::Enter)),
        Some(Cmd::OpenPlaylist { .. })
    ));
    // Not readable (someone else's): it cannot be opened, so play it. Show the reason.
    a.handle_key(key('j'));
    assert_eq!(
        a.handle_key(code(KeyCode::Enter)),
        Some(Cmd::Play(Some("spotify:playlist:followed".into())))
    );
    assert!(a.message.as_deref().unwrap().contains("not readable"));
    // Cannot be decided: try opening first (if it fails, the reason is shown).
    a.handle_key(key('j'));
    assert!(matches!(
        a.handle_key(code(KeyCode::Enter)),
        Some(Cmd::OpenPlaylist { .. })
    ));
}

#[test]
fn shift_p_plays_any_playlist_in_the_library() {
    let mut a = App::new();
    a.handle_key(key('4'));
    a.on_playlists(mixed_playlists(), None);
    a.selected = FIRST_PLAYLIST;
    assert_eq!(
        a.handle_key(key('P')),
        Some(Cmd::Play(Some("spotify:playlist:own".into())))
    );
    a.handle_key(key('j'));
    assert_eq!(
        a.handle_key(key('P')),
        Some(Cmd::Play(Some("spotify:playlist:followed".into())))
    );
    // Outside the library, or when empty, do nothing.
    let mut b = App::new();
    assert_eq!(b.handle_key(key('P')), None);
    b.handle_key(key('4'));
    assert_eq!(b.handle_key(key('P')), None);
}

#[test]
fn library_p_with_no_playlists_does_nothing() {
    let mut a = App::new();
    a.handle_key(key('4'));
    assert_eq!(a.handle_key(key('P')), None);
}

// ---- Code-review follow-ups ----

#[test]
fn a_late_search_result_cannot_replace_an_opened_playlist_and_vice_versa() {
    let mut a = App::new();
    a.handle_key(key('/'));
    a.handle_key(key('x'));
    let Some(Cmd::Search { id: search_id, .. }) = a.handle_key(code(KeyCode::Enter)) else {
        panic!()
    };
    a.handle_key(key('4'));
    a.on_playlists(playlists(), None);
    a.selected = FIRST_PLAYLIST;
    let Some(Cmd::OpenPlaylist { token, .. }) = a.handle_key(code(KeyCode::Enter)) else {
        panic!()
    };
    a.on_playlist_items(token, "mix", Ok(items()), None);
    // The result of an earlier search is dropped: it neither fills the results nor closes the list.
    a.on_search_result(search_id, vec![], None);
    assert_eq!(a.shown_items().unwrap().len(), 2);
    assert!(a.list_open());
    // The result of an old (earlier opened) playlist is also discarded.
    a.on_playlist_items(token - 1, "old", Ok(vec![]), None);
    assert_eq!(a.shown_items().unwrap().len(), 2);
    assert!(a.message.as_deref().unwrap().contains("mix"));
}

#[test]
fn async_results_do_not_move_the_cursor_or_the_tab_the_user_is_on() {
    let mut a = App::new();
    a.set_state(&json!({"queue": [
        {"uri": "spotify:track:1", "name": "q1", "artists": [], "duration_ms": 1},
        {"uri": "spotify:track:2", "name": "q2", "artists": [], "duration_ms": 1},
        {"uri": "spotify:track:3", "name": "q3", "artists": [], "duration_ms": 1}
    ]}));
    a.handle_key(key('3'));
    a.handle_key(key('j'));
    a.handle_key(key('j'));
    assert_eq!(a.selected, 2);
    a.last_search_id = 1;
    a.on_search_result(1, items(), None);
    a.on_playlists(playlists(), None);
    assert_eq!(
        a.selected, 2,
        "the cursor moved because of a result for a tab that was not shown"
    );
    a.on_playlist_items(1, "mix", Ok(items()), None);
    assert_eq!(
        a.tab,
        Tab::Queue,
        "it is not forced if the user moved to another tab"
    );
    assert_eq!(a.selected, 2);
}

#[test]
fn the_cursor_is_clamped_when_the_queue_shrinks() {
    let mut a = App::new();
    let q = |n: usize| {
        json!({"queue": (0..n).map(|i| json!({"uri": format!("spotify:track:{i}"),
            "name": format!("q{i}"), "artists": [], "duration_ms": 1})).collect::<Vec<_>>()})
    };
    a.set_state(&q(5));
    a.handle_key(key('3'));
    for _ in 0..4 {
        a.handle_key(key('j'));
    }
    assert_eq!(a.selected, 4);
    a.set_state(&q(2));
    assert_eq!(a.selected, 1);
    a.set_state(&q(0));
    assert_eq!(a.selected, 0);
}

#[test]
fn repeated_keys_build_on_the_pending_value_not_the_stale_view() {
    let mut a = app_playing(); // volume 40
    assert_eq!(a.handle_key(key('+')), Some(Cmd::VolumeDelta(1)));
    assert_eq!(a.handle_key(key('+')), Some(Cmd::VolumeDelta(1)));
    assert_eq!(a.handle_key(key('+')), Some(Cmd::VolumeDelta(1)));
    assert_eq!(a.handle_key(key('-')), Some(Cmd::VolumeDelta(-1)));
    assert_eq!(a.view.volume, 42, "the display advances for now");
    assert_eq!(a.handle_key(key('s')), Some(Cmd::Shuffle(true)));
    assert_eq!(a.handle_key(key('s')), Some(Cmd::Shuffle(false)));
    assert_eq!(a.handle_key(key('r')), Some(Cmd::Repeat("context")));
    assert_eq!(a.handle_key(key('r')), Some(Cmd::Repeat("track")));
    assert_eq!(a.handle_key(key('r')), Some(Cmd::Repeat("off")));
    // The state from the server becomes the truth.
    a.set_state(&playing_state());
    assert_eq!(a.view.volume, 40);
}

#[test]
fn a_missing_speed_while_playing_still_advances_the_position() {
    let mut st = playing_state();
    st.as_object_mut().unwrap().remove("speed");
    let v = View::from_state(&st);
    assert_eq!(v.position_at(4_000), 53_000);
    st["status"] = json!("paused");
    assert_eq!(View::from_state(&st).position_at(9_000), 50_000);
}

// ---- Kind tabs and incremental search ----

fn type_text(a: &mut App, t: &str) {
    for c in t.chars() {
        a.handle_key(key(c));
    }
}

#[test]
fn kinds_cycle_with_brackets_and_research_the_last_query() {
    let mut a = App::new();
    assert_eq!(a.kind, Kind::Track);
    // With no search term, only the kind changes.
    assert_eq!(a.handle_key(key(']')), None);
    assert_eq!(a.kind, Kind::Album);
    a.handle_key(key('['));
    assert_eq!(a.kind, Kind::Track);
    a.handle_key(key('['));
    assert_eq!(
        a.kind,
        Kind::Playlist,
        "going back from the first wraps to the last"
    );
    a.handle_key(key(']'));
    assert_eq!(
        a.kind,
        Kind::Track,
        "going forward from the last wraps to the first"
    );

    a.handle_key(key('/'));
    type_text(&mut a, "abbey");
    let Some(Cmd::Search { id: 1, .. }) = a.handle_key(code(KeyCode::Enter)) else {
        panic!()
    };
    // When the kind changes, search again with the same term in the new kind. The old kind's results are cleared.
    a.on_search_result(1, items(), None);
    assert_eq!(
        a.handle_key(key(']')),
        Some(Cmd::Search {
            id: 2,
            query: "abbey".into(),
            kind: Kind::Album
        })
    );
    assert!(a.results.is_empty());
    // Even if an old kind's result arrives late, it is not used.
    a.on_search_result(1, items(), None);
    assert!(a.results.is_empty());
}

#[test]
fn kind_keys_only_apply_on_the_search_tab() {
    let mut a = App::new();
    a.handle_key(key('3'));
    assert_eq!(a.handle_key(key(']')), None);
    assert_eq!(a.kind, Kind::Track);
}

#[test]
fn tab_in_input_mode_changes_the_kind_and_searches_at_once() {
    let mut a = App::new();
    a.handle_key(key('/'));
    type_text(&mut a, "x");
    let cmd = a.handle_key(code(KeyCode::Tab));
    assert_eq!(
        cmd,
        Some(Cmd::Search {
            id: 1,
            query: "x".into(),
            kind: Kind::Album
        })
    );
    assert_eq!(a.mode, Mode::Input, "typing continues");
}

#[test]
fn typing_searches_after_a_pause_not_on_every_key() {
    let mut a = App::new();
    a.now_ms = 10_000;
    a.handle_key(key('/'));
    type_text(&mut a, "ab");
    a.now_ms = 10_000 + DEBOUNCE_MS - 1;
    assert_eq!(a.on_tick(), None, "still waiting");
    // Typing more restarts the wait.
    a.handle_key(key('c'));
    a.now_ms = 10_000 + DEBOUNCE_MS + 100;
    assert_eq!(a.on_tick(), None);
    a.now_ms = 10_000 + DEBOUNCE_MS - 1 + DEBOUNCE_MS + 1;
    assert_eq!(
        a.on_tick(),
        Some(Cmd::Search {
            id: 1,
            query: "abc".into(),
            kind: Kind::Track
        })
    );
    assert_eq!(a.mode, Mode::Input, "typing continues even after searching");
    // The same content is not searched twice in a row.
    a.now_ms += 10_000;
    assert_eq!(a.on_tick(), None);
}

#[test]
fn debounce_ignores_blank_input_and_other_modes() {
    let mut a = App::new();
    a.now_ms = 1_000;
    a.handle_key(key('/'));
    type_text(&mut a, "  ");
    a.now_ms += DEBOUNCE_MS * 2;
    assert_eq!(
        a.on_tick(),
        None,
        "whitespace alone does not trigger a search"
    );
    // After typing ends, a pending search is not sent.
    type_text(&mut a, "x");
    a.handle_key(code(KeyCode::Esc));
    a.now_ms += DEBOUNCE_MS * 2;
    assert_eq!(a.on_tick(), None);
    assert_eq!(a.last_search_id, 0);
}

#[test]
fn enter_after_the_incremental_search_does_not_search_again() {
    let mut a = App::new();
    a.now_ms = 1_000;
    a.handle_key(key('/'));
    type_text(&mut a, "abc");
    a.now_ms += DEBOUNCE_MS;
    let Some(Cmd::Search { id, .. }) = a.on_tick() else {
        panic!()
    };
    a.on_search_result(id, items(), None);
    assert_eq!(a.handle_key(code(KeyCode::Enter)), None);
    assert_eq!(a.mode, Mode::Normal);
    assert_eq!(a.results.len(), 2, "the results remain");
    assert_eq!(a.last_search_id, 1);
}

#[test]
fn enter_retries_after_a_failed_search() {
    let mut a = App::new();
    a.now_ms = 1_000;
    a.handle_key(key('/'));
    type_text(&mut a, "abc");
    a.now_ms += DEBOUNCE_MS;
    let Some(Cmd::Search { id, .. }) = a.on_tick() else {
        panic!()
    };
    a.on_search_error(id, "busy".into());
    assert!(a.message.as_deref().unwrap().contains("busy"));
    assert_eq!(
        a.handle_key(code(KeyCode::Enter)),
        Some(Cmd::Search {
            id: 2,
            query: "abc".into(),
            kind: Kind::Track
        })
    );
    // A failure of an old search is not shown.
    a.on_search_error(1, "an old failure".into());
    assert!(!a.message.as_deref().unwrap().contains("an old failure"));
}

#[test]
fn arrows_move_the_selection_while_typing() {
    let mut a = App::new();
    a.last_search_id = 1;
    a.on_search_result(1, items(), None);
    a.handle_key(key('/'));
    a.handle_key(code(KeyCode::Down));
    assert_eq!(a.selected, 1);
    a.handle_key(code(KeyCode::Down));
    assert_eq!(a.selected, 1, "does not go past the end");
    a.handle_key(code(KeyCode::Up));
    assert_eq!(a.selected, 0);
    assert_eq!(a.mode, Mode::Input);
}

#[test]
fn playlists_in_results_play_with_enter_and_open_with_o() {
    let mut a = App::new();
    a.last_search_id = 1;
    a.on_search_result(
        1,
        vec![
            Item {
                name: "mix".into(),
                uri: "spotify:playlist:abc".into(),
                detail: None,
                album: None,
                artist: None,
                position: None,
                duration_ms: None,
            },
            Item {
                name: "rise".into(),
                uri: "spotify:track:1".into(),
                detail: None,
                album: None,
                artist: None,
                position: None,
                duration_ms: None,
            },
        ],
        None,
    );
    assert_eq!(
        a.handle_key(code(KeyCode::Enter)),
        Some(Cmd::Play(Some("spotify:playlist:abc".into())))
    );
    assert_eq!(
        a.handle_key(key('o')),
        Some(Cmd::OpenPlaylist {
            token: 2,
            id: "abc".into(),
            name: "mix".into()
        })
    );
    // Outside a playlist, do nothing.
    a.handle_key(key('j'));
    assert_eq!(a.handle_key(key('o')), None);
    // After opening, the same term can be searched again (not treated as a duplicate).
    a.handle_key(key('/'));
    type_text(&mut a, "mix");
    assert!(matches!(
        a.handle_key(code(KeyCode::Enter)),
        Some(Cmd::Search { .. })
    ));
}

#[test]
fn o_opens_an_album_or_an_artist_from_the_results() {
    let mut a = App::new();
    a.last_search_id = 1;
    a.on_search_result(
        1,
        vec![
            Item {
                name: "an album".into(),
                uri: "spotify:album:9".into(),
                detail: Some("X".into()),
                album: None,
                artist: None,
                position: None,
                duration_ms: None,
            },
            Item {
                name: "an artist".into(),
                uri: "spotify:artist:7".into(),
                detail: None,
                album: None,
                artist: None,
                position: None,
                duration_ms: None,
            },
            Item {
                name: "rise".into(),
                uri: "spotify:track:1".into(),
                detail: None,
                album: None,
                artist: None,
                position: None,
                duration_ms: None,
            },
        ],
        None,
    );
    assert_eq!(
        a.handle_key(key('o')),
        Some(Cmd::OpenBrowse {
            token: 2,
            kind: Browse::Album,
            id: "9".into(),
            name: "an album".into()
        })
    );
    a.handle_key(key('j'));
    assert_eq!(
        a.handle_key(key('o')),
        Some(Cmd::OpenBrowse {
            token: 3,
            kind: Browse::Artist,
            id: "7".into(),
            name: "an artist".into()
        })
    );
    // A track has nothing to open.
    a.handle_key(key('j'));
    assert_eq!(a.handle_key(key('o')), None);
}

#[test]
fn opened_browse_items_are_shown_over_the_results_and_a_stale_answer_is_dropped() {
    let mut a = App::new();
    a.last_search_id = 1;
    a.on_search_result(1, items(), None);
    a.handle_key(key('j')); // the album
    let Some(Cmd::OpenBrowse { token, .. }) = a.handle_key(key('o')) else {
        panic!("an album should open");
    };
    // A stale answer (an older token) is ignored.
    a.on_browse_items(token - 1, Browse::Album, "x", Ok(vec![]), None);
    assert!(!a.list_open());
    let tracks = vec![Item {
        name: "one".into(),
        uri: "spotify:track:11".into(),
        detail: None,
        album: None,
        artist: None,
        position: None,
        duration_ms: None,
    }];
    a.on_browse_items(token, Browse::Album, "an album", Ok(tracks.clone()), None);
    assert_eq!(a.shown_items().unwrap(), tracks.as_slice());
    assert_eq!(a.results, items(), "the search results stay underneath");
    assert_eq!(a.selected, 0);
    assert!(a.message.as_deref().unwrap().contains("an album"));
    // An error is shown and the list stays.
    let token = {
        a.handle_key(key('j')); // stays on the single track
        a.last_search_id
    };
    a.on_browse_items(token, Browse::Artist, "n", Err("boom".into()), None);
    assert!(a.message.as_deref().unwrap().contains("boom"));
    assert_eq!(a.shown_items().unwrap(), tracks.as_slice());
}

#[test]
fn rebound_keys_act_in_normal_mode_only() {
    let mut a = App::new();
    a.keymap = super::super::keys::KeyMap::parse("next = e\nsearch = ;").unwrap();
    assert_eq!(a.handle_key(key('e')), Some(Cmd::Next));
    assert_eq!(a.handle_key(key('n')), None, "the old key is free now");
    // Typing is not remapped: the search key `;` opens the input, and then `n` and `j` are text.
    a.handle_key(key(';'));
    assert_eq!(a.mode, Mode::Input);
    a.handle_key(key('n'));
    a.handle_key(key('m'));
    assert_eq!(a.input, "nm");
}

#[test]
fn library_keys_open_saved_albums_followed_artists_and_history() {
    let mut a = App::new();
    a.tab = Tab::Library;
    for (c, kind, token) in [
        ('A', Browse::SavedAlbums, 1),
        ('R', Browse::FollowedArtists, 2),
        ('H', Browse::Recent, 3),
    ] {
        assert_eq!(
            a.handle_key(key(c)),
            Some(Cmd::OpenBrowse {
                token,
                kind,
                id: String::new(),
                name: String::new()
            }),
            "{c}"
        );
    }
    // Only on the Library tab.
    a.tab = Tab::Search;
    assert_eq!(a.handle_key(key('A')), None);
    // The answer is shown on the Search tab like an opened playlist.
    a.tab = Tab::Library;
    a.handle_key(key('A'));
    let token = a.last_search_id;
    let albums = vec![Item {
        name: "Alb".into(),
        uri: "spotify:album:1".into(),
        detail: None,
        album: None,
        artist: None,
        position: None,
        duration_ms: None,
    }];
    a.on_browse_items(token, Browse::SavedAlbums, "", Ok(albums.clone()), None);
    assert_eq!(a.tab, Tab::Library);
    assert_eq!(a.shown_items().unwrap(), albums.as_slice());
}

fn opened_from_library(a: &mut App) {
    a.tab = Tab::Library;
    a.handle_key(key('A'));
    let token = a.last_search_id;
    let albums = vec![Item {
        name: "Alb".into(),
        uri: "spotify:album:1".into(),
        detail: None,
        album: None,
        artist: None,
        position: None,
        duration_ms: None,
    }];
    a.on_browse_items(token, Browse::SavedAlbums, "", Ok(albums), None);
    assert_eq!(
        a.tab,
        Tab::Library,
        "the list opens in the tab it came from"
    );
    assert!(a.list_open());
}

#[test]
fn esc_closes_a_list_opened_in_the_library_without_fetching_again() {
    let mut a = App::new();
    a.on_playlists(playlists(), None);
    a.tab = Tab::Library;
    a.handle_key(key('j'));
    opened_from_library(&mut a);
    assert!(a.can_go_back());
    assert_eq!(a.handle_key(code(KeyCode::Esc)), None);
    assert_eq!((a.tab, a.list_open(), a.selected), (Tab::Library, false, 1));
    // Only once: the next Esc does nothing more.
    assert_eq!(a.handle_key(code(KeyCode::Esc)), None);
    assert_eq!(a.tab, Tab::Library);
    assert!(!a.can_go_back());
}

#[test]
fn esc_in_search_results_that_were_not_opened_from_the_library_stays() {
    let mut a = App::new();
    a.last_search_id = 1;
    a.on_search_result(1, items(), None);
    assert_eq!(a.handle_key(code(KeyCode::Esc)), None);
    assert_eq!(a.tab, Tab::Search);
}

#[test]
fn a_list_stays_open_when_the_user_leaves_the_tab_and_comes_back() {
    let mut a = App::new();
    opened_from_library(&mut a);
    a.handle_key(key('3'));
    a.handle_key(key('4'));
    assert!(a.list_open(), "the tab comes back as it was left");
    assert_eq!(a.handle_key(code(KeyCode::Esc)), None);
    assert_eq!(a.tab, Tab::Library);
    assert!(!a.list_open());
}

#[test]
fn pressing_the_key_of_the_tab_you_are_on_closes_its_lists() {
    let mut a = App::new();
    opened_from_library(&mut a);
    assert_eq!(a.handle_key(key('4')), Some(Cmd::LoadPlaylists));
    assert!(!a.list_open());
}

#[test]
fn a_new_search_closes_the_lists_of_the_search_tab_only() {
    let mut a = App::new();
    opened_from_library(&mut a);
    let mut b = App::new();
    searched_then_opened_album(&mut b);
    b.last_search_id += 1;
    let id = b.last_search_id;
    b.on_search_result(id, items(), None);
    assert!(!b.list_open());
    assert_eq!(b.results, items());
    // A search does not touch the Library's list.
    a.last_search_id += 1;
    let id = a.last_search_id;
    a.on_search_result(id, items(), None);
    assert!(a.list_open());
}

/// Search for "q" as albums and open the album (the second row). Returns the results before opening.
fn searched_then_opened_album(a: &mut App) -> Vec<Item> {
    a.kind = Kind::Album;
    a.input = "q".into();
    a.sent = Some((Kind::Album, "q".into())); // as a real search records it
    a.last_search_id = 1;
    a.on_search_result(1, items(), None);
    let before = a.results.clone();
    a.handle_key(key('j')); // the album
    let Some(Cmd::OpenBrowse { token, .. }) = a.handle_key(key('o')) else {
        panic!("an album should open");
    };
    let tracks = vec![Item {
        name: "one".into(),
        uri: "spotify:track:11".into(),
        detail: None,
        album: None,
        artist: None,
        position: None,
        duration_ms: None,
    }];
    a.on_browse_items(token, Browse::Album, "an album", Ok(tracks), None);
    before
}

#[test]
fn esc_closes_the_album_and_shows_the_results_as_they_were() {
    let mut a = App::new();
    let before = searched_then_opened_album(&mut a);
    assert_eq!(a.shown_items().unwrap().len(), 1);
    assert_eq!(a.handle_key(code(KeyCode::Esc)), None);
    assert_eq!(a.results, before);
    assert_eq!(a.selected, 1, "the cursor is back on the album");
    assert_eq!(a.tab, Tab::Search);
    assert_eq!(a.kind, Kind::Album);
    assert_eq!(a.input, "q");
    // Nothing more to go back to.
    a.handle_key(key('j'));
    assert_eq!(a.handle_key(code(KeyCode::Esc)), None);
    assert_eq!(a.results, before);
}

#[test]
fn going_back_does_not_search_again() {
    let mut a = App::new();
    searched_then_opened_album(&mut a);
    a.handle_key(code(KeyCode::Esc));
    a.handle_key(key('/'));
    a.now_ms = 10_000;
    a.edited_ms = Some(0);
    assert_eq!(a.on_tick(), None, "the same term and kind are not sent");
}

#[test]
fn opening_in_steps_goes_back_in_steps() {
    let mut a = App::new();
    a.results = vec![Item {
        name: "an artist".into(),
        uri: "spotify:artist:7".into(),
        detail: None,
        album: None,
        artist: None,
        position: None,
        duration_ms: None,
    }];
    let step = |a: &mut App, rows: Vec<Item>| {
        a.handle_key(key('o'));
        let token = a.last_search_id;
        a.on_browse_items(token, Browse::Artist, "an artist", Ok(rows), None);
    };
    let second = vec![Item {
        name: "again".into(),
        uri: "spotify:artist:8".into(),
        detail: None,
        album: None,
        artist: None,
        position: None,
        duration_ms: None,
    }];
    let third = items();
    step(&mut a, second.clone());
    step(&mut a, third.clone());
    assert_eq!(a.shown_items().unwrap(), third.as_slice());
    a.handle_key(code(KeyCode::Esc));
    assert_eq!(a.shown_items().unwrap(), second.as_slice());
    a.handle_key(code(KeyCode::Esc));
    assert_eq!(a.shown_items().unwrap()[0].name, "an artist");
    assert!(!a.list_open());
}

#[test]
fn a_failed_or_stale_open_leaves_nothing_to_go_back_to() {
    let mut a = App::new();
    a.last_search_id = 1;
    a.on_search_result(1, items(), None);
    a.handle_key(key('j'));
    a.handle_key(key('o'));
    let token = a.last_search_id;
    a.on_browse_items(token, Browse::Album, "x", Err("boom".into()), None);
    a.handle_key(key('o'));
    let token = a.last_search_id;
    a.on_browse_items(token - 1, Browse::Album, "x", Ok(vec![]), None);
    let kept = a.results.clone();
    assert_eq!(a.handle_key(code(KeyCode::Esc)), None);
    assert_eq!(a.results, kept);
}

#[test]
fn the_opened_album_survives_a_tab_change_and_a_new_search_replaces_it() {
    let mut a = App::new();
    searched_then_opened_album(&mut a);
    a.handle_key(key('3'));
    a.handle_key(key('2'));
    assert!(a.list_open(), "leaving the tab does not close it");
    // A new search.
    a.handle_key(key('/'));
    a.input = "other".into();
    a.handle_key(code(KeyCode::Enter));
    let id = a.last_search_id;
    a.on_search_result(id, items(), None);
    assert!(!a.list_open());
    a.handle_key(code(KeyCode::Esc));
    assert_eq!(a.results, items(), "the new results stay");
}

#[test]
fn a_list_opened_inside_a_library_list_goes_back_step_by_step() {
    let mut a = App::new();
    opened_from_library(&mut a);
    a.handle_key(key('o')); // the saved album
    let token = a.last_search_id;
    a.on_browse_items(token, Browse::Album, "Alb", Ok(items()), None);
    assert_eq!(a.shown_items().unwrap(), items().as_slice());
    // First back to the list of saved albums, then to the library itself.
    assert_eq!(a.handle_key(code(KeyCode::Esc)), None);
    assert_eq!(a.shown_items().unwrap()[0].name, "Alb");
    assert_eq!(a.handle_key(code(KeyCode::Esc)), None);
    assert_eq!((a.tab, a.list_open()), (Tab::Library, false));
}

#[test]
fn queue_add_still_accepts_tracks_only() {
    let mut a = App::new();
    a.last_search_id = 1;
    a.on_search_result(1, items(), None);
    a.handle_key(key('j')); // album
    assert_eq!(a.handle_key(key('a')), None);
    assert!(a.message.as_deref().unwrap().contains("Only tracks"));
}

// ---- Choosing a device (the playback target) ----

fn devices() -> Vec<Device> {
    let d = |name: &str, active: bool, restricted: bool| Device {
        name: name.into(),
        kind: "Speaker".into(),
        is_active: active,
        is_restricted: restricted,
        volume: Some(30),
    };
    vec![
        d("cueferry-soloist", true, false),
        d("Room", false, false),
        d("Locked", false, true),
    ]
}

#[test]
fn the_devices_tab_is_reached_with_5_and_tab_and_loads_the_list() {
    let mut a = App::new();
    assert_eq!(a.handle_key(key('5')), Some(Cmd::LoadDevices));
    assert_eq!(a.tab, Tab::Devices);
    // A full cycle: Search -> Queue -> Library -> Devices -> Home -> Search.
    let mut b = App::new();
    b.handle_key(code(KeyCode::Tab));
    b.handle_key(code(KeyCode::Tab));
    assert_eq!(b.handle_key(code(KeyCode::Tab)), Some(Cmd::LoadDevices));
    assert_eq!(b.tab, Tab::Devices);
    b.handle_key(code(KeyCode::Tab));
    assert_eq!(b.tab, Tab::Home);
    b.handle_key(code(KeyCode::Tab));
    assert_eq!(b.tab, Tab::Search);
}

#[test]
fn enter_switches_to_the_selected_device_by_name() {
    let mut a = App::new();
    a.handle_key(key('5'));
    a.on_devices(devices());
    a.handle_key(key('j'));
    assert_eq!(
        a.handle_key(code(KeyCode::Enter)),
        Some(Cmd::UseDevice("Room".into()))
    );
    assert!(a.message.as_deref().unwrap().contains("Room"));
}

#[test]
fn the_active_and_restricted_devices_are_not_switched_to() {
    let mut a = App::new();
    a.handle_key(key('5'));
    a.on_devices(devices());
    // Already the target
    assert_eq!(a.handle_key(code(KeyCode::Enter)), None);
    assert!(a.message.as_deref().unwrap().contains("already"));
    // Cannot be controlled
    a.handle_key(key('j'));
    a.handle_key(key('j'));
    assert_eq!(a.handle_key(code(KeyCode::Enter)), None);
    assert!(
        a.message
            .as_deref()
            .unwrap()
            .contains("cannot be controlled")
    );
}

#[test]
fn device_list_updates_clamp_the_cursor_and_report_errors() {
    let mut a = App::new();
    a.handle_key(key('5'));
    a.on_devices(devices());
    a.handle_key(key('j'));
    a.handle_key(key('j'));
    assert_eq!(a.selected, 2);
    a.on_devices(devices()[..1].to_vec());
    assert_eq!(a.selected, 0);
    a.on_devices(vec![]);
    assert_eq!(a.handle_key(code(KeyCode::Enter)), None);
    a.on_devices_error("cannot connect".into());
    assert!(a.message.as_deref().unwrap().contains("cannot connect"));
    // When on another tab, do not move the cursor.
    let mut b = App::new();
    b.handle_key(key('5'));
    b.on_devices(devices());
    b.handle_key(key('j'));
    b.handle_key(key('2'));
    b.selected = 0;
    b.on_devices(devices()[..1].to_vec());
    assert_eq!(b.selected, 0);
}

fn on_device(name: &str, control: &str) -> Value {
    let mut st = playing_state();
    st["device_name"] = json!(name);
    st["control"] = json!(control);
    st
}

#[test]
fn the_device_list_is_fetched_again_when_the_playback_target_changes() {
    let mut a = App::new();
    a.now_ms = 1_000;
    a.set_state(&on_device("cueferry-soloist", "soloist"));
    a.handle_key(key('5'));
    a.on_devices(devices());
    // Nothing changed: no reload.
    a.now_ms = 5_000;
    assert_eq!(a.on_tick(), None);
    // The target changed (e.g. switched from another app): reload after a short wait.
    a.set_state(&on_device("Room", "remote"));
    assert_eq!(a.on_tick(), None);
    a.now_ms = 6_000;
    assert_eq!(a.on_tick(), Some(Cmd::LoadDevices));
    assert_eq!(a.on_tick(), None);
}

#[test]
fn a_stale_device_list_is_fetched_again_until_the_mark_matches() {
    let mut a = App::new();
    a.now_ms = 1_000;
    a.set_state(&on_device("cueferry-soloist", "soloist"));
    a.handle_key(key('5'));
    a.set_state(&on_device("Room", "remote"));
    // The reply still says the old device is active: keep asking.
    a.on_devices(devices());
    a.now_ms = 3_000;
    assert_eq!(a.on_tick(), Some(Cmd::LoadDevices));
    // The mark now matches the state: stop.
    let mut fresh = devices();
    fresh[0].is_active = false;
    fresh[1].is_active = true;
    a.on_devices(fresh);
    a.now_ms = 10_000;
    assert_eq!(a.on_tick(), None);
}

#[test]
fn a_device_list_that_never_matches_stops_being_retried() {
    let mut a = App::new();
    a.now_ms = 1_000;
    a.set_state(&on_device("cueferry-soloist", "soloist"));
    a.handle_key(key('5'));
    a.set_state(&on_device("Other", "remote"));
    let mut loads = 0;
    for i in 0..30 {
        a.on_devices(devices());
        a.now_ms = 10_000 + i * 2_000;
        if a.on_tick() == Some(Cmd::LoadDevices) {
            loads += 1;
        }
    }
    assert!((1..=6).contains(&loads), "loads = {loads}");
}

#[test]
fn opening_the_devices_tab_after_a_change_elsewhere_still_retries_a_stale_list() {
    let mut a = App::new();
    a.now_ms = 1_000;
    a.set_state(&on_device("cueferry-soloist", "soloist"));
    // The target changes while another tab is shown.
    a.set_state(&on_device("Room", "remote"));
    assert_eq!(a.handle_key(key('5')), Some(Cmd::LoadDevices));
    // Spotify's list still lags: it must be asked again.
    a.on_devices(devices());
    a.now_ms = 3_000;
    assert_eq!(a.on_tick(), Some(Cmd::LoadDevices));
}

#[test]
fn leaving_the_devices_tab_drops_pending_retries() {
    let mut a = App::new();
    a.now_ms = 1_000;
    a.set_state(&on_device("cueferry-soloist", "soloist"));
    a.handle_key(key('5'));
    a.set_state(&on_device("Room", "remote"));
    a.on_devices(devices());
    a.handle_key(key('2'));
    a.now_ms = 9_000;
    assert_eq!(a.on_tick(), None);
    // Coming back does not reuse leftover retries from before.
    a.set_state(&on_device("Room", "remote"));
    a.handle_key(key('5'));
    a.on_devices(devices());
    assert_eq!(a.devices_retries, DEVICE_RELOAD_RETRIES - 1);
}

#[test]
fn the_device_list_is_fetched_again_when_only_the_active_flag_changes() {
    let mut a = App::new();
    a.now_ms = 1_000;
    let mut st = on_device("Room", "remote");
    st["is_active"] = json!(true);
    a.set_state(&st);
    a.handle_key(key('5'));
    a.on_devices(devices());
    st["is_active"] = json!(false);
    a.set_state(&st);
    a.now_ms = 3_000;
    assert_eq!(a.on_tick(), Some(Cmd::LoadDevices));
}

#[test]
fn no_device_reload_happens_on_other_tabs() {
    let mut a = App::new();
    a.now_ms = 1_000;
    a.set_state(&on_device("cueferry-soloist", "soloist"));
    a.set_state(&on_device("Room", "remote"));
    a.now_ms = 9_000;
    assert_eq!(a.on_tick(), None);
}

#[test]
fn the_view_knows_whether_controls_go_to_another_device() {
    let mut st = playing_state();
    assert_eq!(
        View::from_state(&st).control,
        "soloist",
        "Soloist if absent"
    );
    st["control"] = json!("remote");
    assert_eq!(View::from_state(&st).control, "remote");
}

/// The languages as the picker lists them (English first, then by code).
fn picker_langs() -> Vec<cueferry_i18n::Lang> {
    cueferry_i18n::Lang::picker_order()
}

fn ctrl(c: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)
}

/// The Home tab with a list opened from it (`q` would close it, and a digit would change the tab).
fn app_on_library_with_an_open_list() -> App {
    let mut a = App::new();
    let (token, kind) = open_home_list(&mut a);
    a.on_browse_items(token, kind, "", Ok(items()), None);
    assert!(a.list_open());
    a
}

#[test]
fn capital_l_opens_the_language_picker_but_only_outside_input_mode() {
    let mut a = App::new();
    assert_eq!(
        a.handle_key(key('L')),
        None,
        "opening the picker sends nothing"
    );
    assert_eq!(a.mode, Mode::Language);
    // The tests run in English, the first row.
    assert_eq!(a.lang_cursor, 0);
    a.handle_key(code(KeyCode::Esc));
    a.handle_key(key('/'));
    assert_eq!(a.mode, Mode::Input);
    // While typing, just a character.
    assert_eq!(a.handle_key(key('L')), None);
    assert_eq!(a.input, "L");
}

#[test]
fn the_picker_starts_on_the_current_language_wherever_it_is_in_the_list() {
    for (i, lang) in picker_langs().into_iter().enumerate() {
        let mut a = App::new();
        a.open_language_picker(lang);
        assert_eq!(a.mode, Mode::Language, "{}", lang.code());
        assert_eq!(a.lang_cursor, i, "{}", lang.code());
    }
}

#[test]
fn the_cursor_moves_with_arrows_j_k_and_ctrl_n_p_and_stops_at_the_ends() {
    let langs = picker_langs();
    let mut a = App::new();
    a.open_language_picker(langs[0]);
    a.handle_key(code(KeyCode::Up));
    assert_eq!(a.lang_cursor, 0, "stops at the top");
    a.handle_key(code(KeyCode::Down));
    a.handle_key(key('j'));
    a.handle_key(ctrl('n'));
    assert_eq!(a.lang_cursor, 3);
    a.handle_key(key('k'));
    a.handle_key(ctrl('p'));
    a.handle_key(code(KeyCode::Up));
    assert_eq!(a.lang_cursor, 0);
    for _ in 0..langs.len() + 3 {
        a.handle_key(code(KeyCode::Down));
    }
    assert_eq!(a.lang_cursor, langs.len() - 1, "stops at the bottom");
    assert_eq!(a.mode, Mode::Language, "moving never leaves the picker");
}

#[test]
fn enter_chooses_the_language_under_the_cursor() {
    let langs = picker_langs();
    let mut a = App::new();
    a.open_language_picker(langs[0]);
    a.handle_key(code(KeyCode::Down));
    assert_eq!(
        a.handle_key(code(KeyCode::Enter)),
        Some(Cmd::SetLang(langs[1]))
    );
    assert_eq!(
        a.mode,
        Mode::Normal,
        "closed before the switch is carried out"
    );
    // The last row can be reached by moving, however many languages there are.
    let mut a = App::new();
    a.open_language_picker(langs[0]);
    for _ in 0..langs.len() {
        a.handle_key(code(KeyCode::Down));
    }
    assert_eq!(
        a.handle_key(code(KeyCode::Enter)),
        Some(Cmd::SetLang(*langs.last().unwrap()))
    );
}

#[test]
fn a_digit_chooses_that_row_at_once_and_the_others_do_nothing() {
    let langs = picker_langs();
    for n in 2..=langs.len().min(9) {
        let mut a = App::new();
        a.open_language_picker(langs[0]);
        let digit = char::from_digit(n as u32, 10).unwrap();
        assert_eq!(
            a.handle_key(key(digit)),
            Some(Cmd::SetLang(langs[n - 1])),
            "digit {n}"
        );
        assert_eq!(a.mode, Mode::Normal);
    }
    // 0, and a digit with no row, are ignored and keep the picker open.
    let mut a = App::new();
    a.open_language_picker(langs[0]);
    assert_eq!(a.handle_key(key('0')), None);
    assert_eq!(a.mode, Mode::Language);
    if langs.len() < 9 {
        let beyond = char::from_digit(langs.len() as u32 + 1, 10).unwrap();
        assert_eq!(a.handle_key(key(beyond)), None);
        assert_eq!(a.mode, Mode::Language);
    }
}

#[test]
fn choosing_the_current_language_closes_quietly() {
    // The tests run in English: the language in use is the first row.
    let langs = picker_langs();
    assert_eq!(langs[0], cueferry_i18n::lang());
    let mut a = App::new();
    a.open_language_picker(langs[0]);
    a.handle_key(code(KeyCode::Down));
    a.handle_key(code(KeyCode::Up));
    assert_eq!(a.handle_key(code(KeyCode::Enter)), None);
    assert_eq!(a.mode, Mode::Normal);
    assert_eq!(a.message, None, "no message, nothing saved");
    a.open_language_picker(langs[0]);
    assert_eq!(a.handle_key(key('1')), None, "its own digit too");
    assert_eq!(a.mode, Mode::Normal);
    // Another row is a switch.
    a.open_language_picker(langs[0]);
    assert_eq!(a.handle_key(key('2')), Some(Cmd::SetLang(langs[1])));
}

#[test]
fn esc_and_q_cancel_and_ctrl_c_quits_from_the_picker() {
    for cancel in [code(KeyCode::Esc), key('q')] {
        let mut a = App::new();
        a.open_language_picker(picker_langs()[0]);
        assert_eq!(a.handle_key(cancel), None);
        assert_eq!(a.mode, Mode::Normal);
    }
    let mut a = App::new();
    a.open_language_picker(picker_langs()[0]);
    assert_eq!(a.handle_key(ctrl('c')), Some(Cmd::Quit));
}

#[test]
fn keys_of_the_picker_do_not_reach_the_screen_below_it() {
    // Digits would switch tabs and `q` would close a list or quit, if they leaked to the normal-mode handler.
    let mut a = app_on_library_with_an_open_list();
    let tab = a.tab;
    a.open_language_picker(picker_langs()[0]);
    assert_eq!(a.handle_key(key('q')), None);
    assert_eq!(a.tab, tab);
    assert!(a.list_open(), "the list below is still open");
    a.open_language_picker(picker_langs()[0]);
    a.handle_key(key('1'));
    assert_eq!(a.tab, tab, "a digit is a language here, not a tab");
}

#[test]
fn the_launcher_row_and_a_rebound_key_open_the_same_picker() {
    // From the `?` launcher.
    let mut a = App::new();
    a.handle_key(key('?'));
    for c in "Language".chars() {
        a.handle_key(key(c));
    }
    assert_eq!(a.handle_key(code(KeyCode::Enter)), None);
    assert_eq!(a.mode, Mode::Language);
    // `language = 6` moves the key; the old one no longer opens it.
    let mut a = App::new();
    a.keymap = super::super::keys::KeyMap::parse("language = 6\n").unwrap();
    assert_eq!(a.handle_key(key('L')), None);
    assert_eq!(a.mode, Mode::Normal);
    assert_eq!(a.handle_key(key('6')), None);
    assert_eq!(a.mode, Mode::Language);
}

fn pl(id: &str, name: &str, readable: Option<bool>) -> Playlist {
    Playlist {
        id: id.into(),
        name: name.into(),
        total_items: None,
        readable,
    }
}

#[test]
fn the_view_keeps_the_track_uri() {
    let v = View::from_state(&playing_state());
    assert_eq!(v.track.as_ref().unwrap().uri, "spotify:track:1");
    assert_eq!(v.queue[0].uri, "spotify:track:2");
}

#[test]
fn f_toggles_the_favorite_of_the_playing_track() {
    let mut a = app_playing();
    assert_eq!(
        a.handle_key(key('f')),
        Some(Cmd::ToggleFavorite("spotify:track:1".into()))
    );
    // When nothing is playing, do not send; show the reason.
    let mut b = App::new();
    assert_eq!(b.handle_key(key('f')), None);
    assert!(b.message.is_some());
}

#[test]
fn capital_f_targets_the_selected_track_and_refuses_other_kinds() {
    let mut a = app_playing();
    a.on_search_result(0, items(), None);
    a.selected = 0;
    assert_eq!(
        a.handle_key(key('F')),
        Some(Cmd::ToggleFavorite("spotify:track:1".into()))
    );
    a.selected = 1; // album
    a.message = None;
    assert_eq!(a.handle_key(key('F')), None);
    assert!(a.message.is_some(), "a reason is shown for a non-track");
    // A track in the queue can be selected too.
    a.handle_key(key('3'));
    a.selected = 0;
    assert_eq!(
        a.handle_key(key('F')),
        Some(Cmd::ToggleFavorite("spotify:track:2".into()))
    );
}

#[test]
fn the_liked_state_is_asked_once_per_track_and_again_when_the_track_changes() {
    let mut a = app_playing();
    assert_eq!(a.on_tick(), Some(Cmd::CheckLiked("spotify:track:1".into())));
    assert_eq!(a.on_tick(), None, "the same track is not asked again");
    a.on_liked("spotify:track:1", true);
    assert_eq!(a.liked_of_playing(), Some(true));
    let mut st = playing_state();
    st["track"]["uri"] = json!("spotify:track:7");
    a.set_state(&st);
    assert_eq!(
        a.liked_of_playing(),
        None,
        "another track's answer is not used"
    );
    assert_eq!(a.on_tick(), Some(Cmd::CheckLiked("spotify:track:7".into())));
    // The answer for a previous track that arrives late does not affect the current track's display.
    a.on_liked("spotify:track:1", false);
    assert_eq!(a.liked_of_playing(), None);
    // When nothing is playing or there is no URI, do not ask.
    assert_eq!(App::new().on_tick(), None);
}

#[test]
fn c_opens_the_playlist_picker_with_only_writable_playlists() {
    let mut a = app_playing();
    a.on_playlists(
        vec![
            pl("a", "mine", Some(true)),
            pl("b", "someone else's", Some(false)),
            pl("c", "unknown", None),
        ],
        None,
    );
    assert_eq!(a.handle_key(key('c')), Some(Cmd::LoadPlaylists));
    assert_eq!(a.mode, Mode::Pick);
    let names: Vec<_> = a.pick_candidates().iter().map(|p| p.name.clone()).collect();
    assert_eq!(names, ["mine", "unknown"]);
    a.handle_key(key('j'));
    assert_eq!(
        a.handle_key(code(KeyCode::Enter)),
        Some(Cmd::AddToPlaylist {
            id: "c".into(),
            name: "unknown".into(),
            uri: "spotify:track:1".into(),
        })
    );
    assert_eq!(a.mode, Mode::Normal);
}

#[test]
fn the_picker_can_be_cancelled_and_does_not_leak_other_keys() {
    let mut a = app_playing();
    a.on_playlists(vec![pl("a", "mine", Some(true))], None);
    a.handle_key(key('c'));
    // While choosing, playback keys and the like are not passed through.
    assert_eq!(a.handle_key(key(' ')), None);
    assert_eq!(a.handle_key(key('q')), None);
    assert_eq!(a.mode, Mode::Pick);
    assert_eq!(a.handle_key(code(KeyCode::Esc)), None);
    assert_eq!(a.mode, Mode::Normal);
}

#[test]
fn the_picker_with_no_writable_playlist_says_so_instead_of_adding() {
    let mut a = app_playing();
    a.on_playlists(vec![pl("b", "someone else's", Some(false))], None);
    a.handle_key(key('c'));
    assert_eq!(a.handle_key(code(KeyCode::Enter)), None);
    assert_eq!(a.mode, Mode::Pick, "stays open until the candidates arrive");
    a.on_playlists(vec![pl("a", "mine", Some(true))], None);
    assert!(matches!(
        a.handle_key(code(KeyCode::Enter)),
        Some(Cmd::AddToPlaylist { .. })
    ));
}

#[test]
fn capital_c_adds_the_selected_track_but_not_an_album() {
    let mut a = app_playing();
    a.on_search_result(0, items(), None);
    a.on_playlists(vec![pl("a", "mine", Some(true))], None);
    a.selected = 1;
    assert_eq!(a.handle_key(key('C')), None);
    assert_eq!(a.mode, Mode::Normal);
    a.selected = 0;
    a.handle_key(key('C'));
    assert_eq!(a.mode, Mode::Pick);
    assert_eq!(
        a.handle_key(code(KeyCode::Enter)),
        Some(Cmd::AddToPlaylist {
            id: "a".into(),
            name: "mine".into(),
            uri: "spotify:track:1".into(),
        })
    );
}
fn albums() -> Vec<Item> {
    vec![
        Item {
            name: "Album One".into(),
            uri: "spotify:album:A1".into(),
            detail: Some("Origa".into()),
            album: None,
            artist: None,
            position: None,
            duration_ms: None,
        },
        Item {
            name: "Album Two".into(),
            uri: "spotify:album:A2".into(),
            detail: None,
            album: None,
            artist: None,
            position: None,
            duration_ms: None,
        },
    ]
}

#[test]
fn the_home_tab_is_reached_with_1_and_tab_and_loads_the_albums() {
    let mut a = App::new();
    assert_eq!(a.handle_key(key('1')), Some(Cmd::LoadHome));
    assert_eq!(a.tab, Tab::Home);
    let mut b = App::new();
    b.tab = Tab::Devices;
    assert_eq!(b.handle_key(code(KeyCode::Tab)), Some(Cmd::LoadHome));
    assert_eq!(b.handle_key(code(KeyCode::Tab)), None);
    assert_eq!(b.tab, Tab::Search);
}

#[test]
fn home_enter_plays_the_album_and_o_opens_its_tracks() {
    let mut a = App::new();
    a.tab = Tab::Home;
    a.on_home(Ok(albums()));
    a.handle_key(key('j'));
    assert_eq!(
        a.handle_key(code(KeyCode::Enter)),
        Some(Cmd::Play(Some("spotify:album:A2".into())))
    );
    let Some(Cmd::OpenBrowse { kind, id, name, .. }) = a.handle_key(key('o')) else {
        panic!("o should open the album");
    };
    assert_eq!(
        (kind, id.as_str(), name.as_str()),
        (Browse::Album, "A2", "Album Two")
    );
}

#[test]
fn home_keys_on_an_empty_list_do_nothing() {
    let mut a = App::new();
    a.tab = Tab::Home;
    assert_eq!(a.handle_key(code(KeyCode::Enter)), None);
    assert_eq!(a.handle_key(key('o')), None);
    assert_eq!(a.handle_key(key('a')), None);
}

#[test]
fn esc_goes_back_to_home_after_opening_an_album_from_it() {
    let mut a = App::new();
    a.tab = Tab::Home;
    a.on_home(Ok(albums()));
    let Some(Cmd::OpenBrowse { token, .. }) = a.handle_key(key('o')) else {
        panic!("o should open the album");
    };
    a.on_browse_items(token, Browse::Album, "Album One", Ok(items()), None);
    assert_eq!(a.tab, Tab::Home, "the list opens inside Home");
    assert!(a.can_go_back());
    assert_eq!(a.handle_key(code(KeyCode::Esc)), None);
    assert_eq!(a.tab, Tab::Home);
    assert!(!a.can_go_back());
}

#[test]
fn a_late_home_list_does_not_move_the_cursor_of_another_tab() {
    let mut a = App::new();
    a.tab = Tab::Queue;
    a.selected = 3;
    a.on_home(Ok(albums()));
    assert_eq!((a.tab, a.selected), (Tab::Queue, 3));
    assert_eq!(a.home.len(), 2);
}

#[test]
fn a_home_error_is_shown_and_keeps_the_old_list() {
    let mut a = App::new();
    a.on_home(Ok(albums()));
    a.on_home(Err("boom".into()));
    assert_eq!(a.home.len(), 2);
    assert!(a.message.as_deref().is_some_and(|m| m.contains("boom")));
}

#[test]
fn esc_returns_to_the_same_home_row_without_fetching_again() {
    let mut a = App::new();
    a.tab = Tab::Home;
    a.on_home(Ok(albums()));
    a.handle_key(key('j'));
    let Some(Cmd::OpenBrowse { token, .. }) = a.handle_key(key('o')) else {
        panic!("o should open the album");
    };
    a.on_browse_items(token, Browse::Album, "Album Two", Ok(items()), None);
    assert_eq!(a.handle_key(code(KeyCode::Esc)), None);
    assert_eq!((a.tab, a.selected), (Tab::Home, 1));
}

#[test]
fn home_is_fetched_again_only_when_it_is_old() {
    let mut a = App::new();
    a.now_ms = 1_000;
    assert_eq!(a.handle_key(key('1')), Some(Cmd::LoadHome));
    a.on_home(Ok(albums()));
    a.handle_key(key('2'));
    a.now_ms = 30_000;
    assert_eq!(a.handle_key(key('1')), None);
    a.handle_key(key('2'));
    a.now_ms = 62_000;
    assert_eq!(a.handle_key(key('1')), Some(Cmd::LoadHome));
}

#[test]
fn a_late_album_does_not_replace_the_results_after_leaving_for_the_queue() {
    let mut a = App::new();
    a.tab = Tab::Home;
    a.on_home(Ok(albums()));
    let Some(Cmd::OpenBrowse { token, .. }) = a.handle_key(key('o')) else {
        panic!("o should open the album");
    };
    a.handle_key(key('3'));
    a.on_search_result(0, Vec::new(), None);
    let before = a.results.clone();
    a.on_browse_items(token, Browse::Album, "Album One", Ok(items()), None);
    assert_eq!((a.tab, a.results.clone()), (Tab::Queue, before));
    // The answer is not lost: Home shows it when the user comes back.
    a.handle_key(key('1'));
    assert!(a.list_open());
}
fn open_menu(a: &mut App) {
    assert_eq!(a.handle_key(key('?')), None);
    assert_eq!(a.mode, Mode::Menu);
}

#[test]
fn question_mark_opens_the_menu_and_esc_closes_it() {
    let mut a = App::new();
    open_menu(&mut a);
    assert!(a.menu_visible().len() > 10);
    assert_eq!(a.handle_key(code(KeyCode::Esc)), None);
    assert_eq!(a.mode, Mode::Normal);
}

#[test]
fn the_menu_lists_only_the_actions_of_the_current_tab() {
    let keys = |a: &App| -> Vec<&'static str> { a.menu_entries().iter().map(|m| m.key).collect() };
    let mut a = App::new();
    a.tab = Tab::Search;
    assert!(keys(&a).contains(&"a") && !keys(&a).contains(&"H"));
    a.tab = Tab::Library;
    assert!(keys(&a).contains(&"H") && !keys(&a).contains(&"a"));
    a.tab = Tab::Home;
    assert!(keys(&a).contains(&"o") && !keys(&a).contains(&"P"));
    assert!(
        !keys(&a).contains(&"Esc"),
        "Esc only when there is a way back"
    );
}

#[test]
fn typing_filters_and_enter_runs_the_selected_action() {
    let mut a = App::new();
    open_menu(&mut a);
    for c in ts!("tui-hint-shuffle").chars() {
        a.handle_key(key(c));
    }
    assert_eq!(a.menu_visible().len(), 1);
    let cmd = a.handle_key(code(KeyCode::Enter));
    assert!(matches!(cmd, Some(Cmd::Shuffle(_))), "{cmd:?}");
    assert_eq!(a.mode, Mode::Normal);
}

#[test]
fn arrows_and_ctrl_n_p_move_and_letters_go_to_the_filter() {
    let mut a = App::new();
    open_menu(&mut a);
    a.handle_key(code(KeyCode::Down));
    a.handle_key(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::CONTROL));
    assert_eq!(a.menu.selected, 2);
    a.handle_key(KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL));
    a.handle_key(code(KeyCode::Up));
    assert_eq!(a.menu.selected, 0);
    a.handle_key(key('j'));
    assert_eq!(a.menu.filter, "j");
    a.handle_key(code(KeyCode::Backspace));
    assert_eq!(a.menu.filter, "");
}

#[test]
fn a_filter_with_no_match_runs_nothing() {
    let mut a = App::new();
    open_menu(&mut a);
    for c in "zzzz".chars() {
        a.handle_key(key(c));
    }
    assert!(a.menu_visible().is_empty());
    assert_eq!(a.handle_key(code(KeyCode::Enter)), None);
    assert_eq!(a.mode, Mode::Menu);
}

#[test]
fn the_menu_runs_the_default_key_even_when_the_user_rebound_it() {
    let mut a = App::new();
    // `n` (next) is rebound to `e`; the menu's "Next" must still be "next", not whatever `n` became.
    a.keymap = super::super::keys::KeyMap::parse("next = e\nsearch = n\n").unwrap();
    open_menu(&mut a);
    for c in ts!("tui-hint-next").chars() {
        a.handle_key(key(c));
    }
    assert_eq!(a.handle_key(code(KeyCode::Enter)), Some(Cmd::Next));
}

#[test]
fn menu_keys_do_not_leak_to_normal_keys() {
    let mut a = App::new();
    open_menu(&mut a);
    // `q` is a letter for the filter here, not Quit.
    assert_eq!(a.handle_key(key('q')), None);
    assert_eq!(a.menu.filter, "q");
}

#[test]
fn the_menu_can_switch_tabs() {
    let mut a = App::new();
    open_menu(&mut a);
    for c in ts!("tui-tab-home").chars() {
        a.handle_key(key(c));
    }
    assert_eq!(a.handle_key(code(KeyCode::Enter)), Some(Cmd::LoadHome));
    assert_eq!(a.tab, Tab::Home);
}

#[test]
fn the_menu_filter_matches_the_key_as_shown_after_rebinding() {
    let mut a = App::new();
    a.keymap = super::super::keys::KeyMap::parse("next = e\n").unwrap();
    open_menu(&mut a);
    a.handle_key(key('e'));
    let hits: Vec<_> = a.menu_visible().iter().map(|m| m.key).collect();
    assert!(hits.contains(&"n"), "{hits:?}");
}

#[test]
fn library_t_opens_the_top_artists_inside_library_and_esc_comes_back() {
    let mut a = App::new();
    a.on_playlists(playlists(), None);
    a.handle_key(key('4'));
    let Some(Cmd::OpenBrowse {
        token, kind, id, ..
    }) = a.handle_key(key('t'))
    else {
        panic!("t should open a list on the Library tab");
    };
    assert_eq!((kind, id.as_str()), (Browse::TopArtists, ""));
    a.on_browse_items(token, kind, "", Ok(items()), None);
    assert_eq!(a.tab, Tab::Library);
    assert_eq!(a.shown_items().unwrap().len(), items().len());
    a.handle_key(code(KeyCode::Esc));
    assert_eq!((a.tab, a.list_open()), (Tab::Library, false));
}

#[test]
fn library_t_asks_every_time_and_does_nothing_inside_a_list() {
    let mut a = App::new();
    a.tab = Tab::Library;
    let Some(Cmd::OpenBrowse { token, kind, .. }) = a.handle_key(key('t')) else {
        panic!("t should ask");
    };
    a.on_browse_items(token, kind, "", Ok(items()), None);
    assert_eq!(a.handle_key(key('t')), None, "inside a list");
    a.handle_key(code(KeyCode::Esc));
    assert!(
        matches!(a.handle_key(key('t')), Some(Cmd::OpenBrowse { .. })),
        "no cache: it asks again"
    );
}

#[test]
fn t_does_nothing_outside_the_library() {
    for tab in [Tab::Home, Tab::Search, Tab::Queue, Tab::Devices] {
        let mut a = App::new();
        a.tab = tab;
        a.on_home(Ok(albums()));
        assert_eq!(a.handle_key(key('t')), None, "{tab:?}");
    }
}

#[test]
fn m_d_w_and_v_do_nothing_on_home() {
    let mut a = App::new();
    a.tab = Tab::Home;
    a.on_home(Ok(albums()));
    for c in ['m', 'd', 'w', 'v'] {
        assert_eq!(a.handle_key(key(c)), None, "{c}");
    }
}

#[test]
fn a_list_opened_in_home_stays_there_when_the_user_visits_other_tabs() {
    let mut a = App::new();
    let (token, kind) = open_home_list(&mut a);
    a.on_browse_items(token, kind, "", Ok(items()), None);
    a.handle_key(key('j'));
    a.handle_key(key('3'));
    a.handle_key(key('2'));
    // The Search tab is the search: no mix tracks, and the kinds apply again.
    assert!(!a.list_open());
    assert!(a.results.is_empty());
    assert_eq!(a.handle_key(key(']')), None);
    assert_ne!(a.message.as_deref(), Some(ts!("tui-kind-not-for-lists")));
    // Home still has the list open, with the cursor where it was.
    a.handle_key(key('1'));
    assert!(a.list_open());
    assert_eq!(a.selected, 1);
    assert_eq!(a.shown_items().unwrap(), items().as_slice());
}

#[test]
fn inside_a_library_list_the_root_keys_do_not_apply() {
    let mut a = App::new();
    a.on_playlists(playlists(), None);
    opened_from_library(&mut a);
    // P, A, R, H belong to the playlists; inside a list they do nothing.
    for c in ['P', 'A', 'R', 'H'] {
        assert_eq!(a.handle_key(key(c)), None, "{c}");
    }
    assert!(a.list_open());
}

#[test]
fn slash_from_a_tab_with_an_open_list_searches_and_leaves_that_list_alone() {
    let mut a = App::new();
    opened_from_library(&mut a);
    a.handle_key(key('/'));
    assert_eq!((a.tab, a.mode), (Tab::Search, Mode::Input));
    a.handle_key(code(KeyCode::Esc));
    a.handle_key(key('4'));
    assert!(a.list_open(), "the Library list is still open");
}

#[test]
fn the_menu_in_a_list_offers_the_list_actions_not_the_tab_root_ones() {
    let mut a = App::new();
    opened_from_library(&mut a);
    let keys: Vec<&str> = a.menu_entries().iter().map(|m| m.key).collect();
    assert!(keys.contains(&"a") && keys.contains(&"o") && keys.contains(&"Esc"));
    // Enter is "play from here" in a list, so P has no row of its own; the Library root keys (A/R/H) are not offered.
    assert!(
        keys.contains(&"i") && !keys.contains(&"P") && !keys.contains(&"H"),
        "{keys:?}"
    );
}

#[test]
fn slash_closes_the_lists_over_the_search_results_so_the_same_term_can_be_searched_again() {
    let mut a = App::new();
    a.kind = Kind::Album;
    a.input = "q".into();
    a.last_search_id = 1;
    a.sent = Some((Kind::Album, "q".into()));
    a.on_search_result(1, items(), None);
    a.handle_key(key('j'));
    let Some(Cmd::OpenBrowse { token, .. }) = a.handle_key(key('o')) else {
        panic!("an album should open");
    };
    a.on_browse_items(token, Browse::Album, "x", Ok(items()), None);
    assert!(a.list_open());
    a.handle_key(key('/'));
    assert!(!a.list_open(), "the results are visible while typing");
    a.handle_key(key('q'));
    a.handle_key(code(KeyCode::Enter));
    assert!(!a.list_open());
}

#[test]
fn a_list_asked_for_and_then_cancelled_does_not_open_later() {
    let mut a = App::new();
    a.on_playlists(playlists(), None);
    a.tab = Tab::Library;
    a.selected = FIRST_PLAYLIST;
    let Some(Cmd::OpenPlaylist { token, .. }) = a.handle_key(code(KeyCode::Enter)) else {
        panic!("Enter should open the playlist");
    };
    a.handle_key(code(KeyCode::Esc));
    a.on_playlist_items(token, "mix", Ok(items()), None);
    assert!(!a.list_open());
    // The same with the tab key.
    let Some(Cmd::OpenPlaylist { token, .. }) = a.handle_key(code(KeyCode::Enter)) else {
        panic!("Enter should open the playlist");
    };
    a.handle_key(key('4'));
    a.on_playlist_items(token, "mix", Ok(items()), None);
    assert!(!a.list_open());
}

fn track_with_album() -> Vec<Item> {
    vec![
        Item {
            name: "song".into(),
            uri: "spotify:track:1".into(),
            detail: None,
            album: Some(("Al7".into(), "spotify:album:A7".into())),
            artist: None,
            position: None,
            duration_ms: None,
        },
        Item {
            name: "bare".into(),
            uri: "spotify:track:2".into(),
            detail: None,
            album: None,
            artist: None,
            position: None,
            duration_ms: None,
        },
    ]
}

#[test]
fn o_on_a_track_opens_its_album_and_does_nothing_without_one() {
    let mut a = App::new();
    a.last_search_id = 1;
    a.on_search_result(1, track_with_album(), None);
    let Some(Cmd::OpenBrowse { kind, id, name, .. }) = a.handle_key(key('o')) else {
        panic!("o on a track with an album should open the album");
    };
    assert_eq!(
        (kind, id.as_str(), name.as_str()),
        (Browse::Album, "A7", "Al7")
    );
    a.handle_key(key('j'));
    assert_eq!(a.handle_key(key('o')), None);
}

#[test]
fn o_opens_the_album_of_a_track_in_a_list_opened_from_home() {
    let mut a = App::new();
    let (token, kind) = open_home_list(&mut a);
    a.on_browse_items(token, kind, "", Ok(track_with_album()), None);
    let Some(Cmd::OpenBrowse { kind, id, .. }) = a.handle_key(key('o')) else {
        panic!("o should open the album");
    };
    assert_eq!((kind, id.as_str()), (Browse::Album, "A7"));
}

fn visible_keys(a: &App) -> Vec<&'static str> {
    a.menu_visible().iter().map(|m| m.key).collect()
}

#[test]
fn the_menu_hides_actions_that_would_do_nothing_for_the_selected_row() {
    let mut a = App::new();
    // No results yet: nothing to open, queue, play, or favorite.
    let none = visible_keys(&a);
    for k in ["o", "a", "Enter", "F", "C", "f", "c"] {
        assert!(!none.contains(&k), "{k} in {none:?}");
    }
    assert!(none.contains(&"q") && none.contains(&"/"));
    a.last_search_id = 1;
    a.on_search_result(1, track_with_album(), None);
    let first = visible_keys(&a);
    for k in ["o", "a", "Enter", "F", "C"] {
        assert!(first.contains(&k), "{k} in {first:?}");
    }
    // The second track has no album: `o` goes away, the rest stay.
    a.handle_key(key('j'));
    let second = visible_keys(&a);
    assert!(
        !second.contains(&"o") && second.contains(&"a"),
        "{second:?}"
    );
}

#[test]
fn the_menu_shows_favorite_and_playlist_actions_for_the_playing_track_only_when_one_plays() {
    let mut a = app_playing();
    let k = visible_keys(&a);
    assert!(k.contains(&"f") && k.contains(&"c"), "{k:?}");
    a.view.track = None;
    let k = visible_keys(&a);
    assert!(!k.contains(&"f") && !k.contains(&"c"), "{k:?}");
}

#[test]
fn the_menu_on_the_library_and_home_roots_follows_the_rows() {
    let mut a = App::new();
    a.tab = Tab::Library;
    let k = visible_keys(&a);
    assert!(!k.contains(&"P") && k.contains(&"Enter"), "{k:?}");
    a.on_playlists(playlists(), None);
    a.selected = FIRST_PLAYLIST;
    let k = visible_keys(&a);
    assert!(k.contains(&"P") && k.contains(&"Enter"), "{k:?}");
    a.tab = Tab::Home;
    assert!(!visible_keys(&a).contains(&"o"));
    a.on_home(Ok(albums()));
    assert!(visible_keys(&a).contains(&"o"));
}

fn three_tracks() -> Vec<Item> {
    (1..=3)
        .map(|n| Item {
            name: format!("t{n}"),
            uri: format!("spotify:track:T{n}"),
            detail: None,
            album: None,
            artist: None,
            position: None,
            duration_ms: None,
        })
        .collect()
}

#[test]
fn p_in_a_list_plays_from_the_selected_row_to_the_end() {
    let mut a = App::new();
    let (token, kind) = open_home_list(&mut a);
    a.on_browse_items(token, kind, "", Ok(three_tracks()), None);
    a.handle_key(key('j'));
    assert_eq!(
        a.handle_key(key('P')),
        Some(Cmd::PlayTracks(
            vec!["spotify:track:T2".into(), "spotify:track:T3".into()],
            from("spotify:album:A1", None)
        ))
    );
}

#[test]
fn p_works_on_search_results_too_and_keeps_only_playable_rows() {
    let mut a = App::new();
    a.last_search_id = 1;
    let mut rows = three_tracks();
    rows.insert(1, items()[1].clone()); // an album between the tracks
    a.on_search_result(1, rows, None);
    assert_eq!(
        a.handle_key(key('P')),
        Some(Cmd::PlayTracks(
            vec![
                "spotify:track:T1".into(),
                "spotify:track:T2".into(),
                "spotify:track:T3".into()
            ],
            None
        ))
    );
}

#[test]
fn p_is_limited_to_the_most_the_daemon_accepts() {
    let mut a = App::new();
    a.last_search_id = 1;
    let many: Vec<Item> = (0..cueferry_proto::PLAY_TRACKS_MAX + 10)
        .map(|n| Item {
            name: "t".into(),
            uri: format!("spotify:track:T{n}"),
            detail: None,
            album: None,
            artist: None,
            position: None,
            duration_ms: None,
        })
        .collect();
    a.on_search_result(1, many, None);
    let Some(Cmd::PlayTracks(uris, _)) = a.handle_key(key('P')) else {
        panic!("P should play the list");
    };
    assert_eq!(uris.len(), cueferry_proto::PLAY_TRACKS_MAX);
}

#[test]
fn p_on_albums_or_nothing_says_so_and_sends_nothing() {
    let mut a = App::new();
    assert_eq!(a.handle_key(key('P')), None);
    a.last_search_id = 1;
    a.on_search_result(1, items(), None); // a track and an album: the cursor is on the track
    a.handle_key(key('j')); // the album row
    assert_eq!(a.handle_key(key('P')), None);
    assert_eq!(a.message.as_deref(), Some(ts!("tui-play-from-here-tracks")));
}

#[test]
fn p_keeps_its_library_meaning_on_the_playlists() {
    let mut a = App::new();
    a.tab = Tab::Library;
    a.on_playlists(playlists(), None);
    a.selected = FIRST_PLAYLIST;
    assert!(matches!(a.handle_key(key('P')), Some(Cmd::Play(Some(_)))));
}

#[test]
fn the_menu_offers_play_from_here_only_on_a_track_row() {
    let mut a = App::new();
    assert!(!visible_keys(&a).contains(&"P"));
    a.last_search_id = 1;
    a.on_search_result(1, three_tracks(), None);
    assert!(visible_keys(&a).contains(&"P"));
}

/// On Home, open the first album with `o`. Returns the request number and the kind asked for.
fn open_home_list(a: &mut App) -> (u64, Browse) {
    a.tab = Tab::Home;
    a.on_home(Ok(albums()));
    let Some(Cmd::OpenBrowse { token, kind, .. }) = a.handle_key(key('o')) else {
        panic!("o should open the album");
    };
    (token, kind)
}

#[test]
fn the_cursor_of_the_search_results_and_the_library_survives_a_visit_to_another_tab() {
    let mut a = App::new();
    a.last_search_id = 1;
    a.on_search_result(1, three_tracks(), None);
    a.handle_key(key('j'));
    a.handle_key(key('j'));
    a.handle_key(key('3'));
    a.handle_key(key('2'));
    assert_eq!(a.selected, 2);
    let mut b = App::new();
    b.on_playlists(playlists(), None);
    b.handle_key(key('4'));
    b.handle_key(key('j'));
    b.handle_key(key('5'));
    b.handle_key(key('4'));
    assert_eq!(b.selected, 1);
    // The queue and the devices follow live state, so their cursor starts at the top.
    b.handle_key(key('3'));
    assert_eq!(b.selected, 0);
}

#[test]
fn a_remembered_cursor_is_clamped_when_the_list_got_shorter() {
    let mut a = App::new();
    a.last_search_id = 1;
    a.on_search_result(1, three_tracks(), None);
    a.handle_key(key('j'));
    a.handle_key(key('j'));
    a.handle_key(key('3'));
    a.last_search_id += 1;
    let id = a.last_search_id;
    a.on_search_result(id, three_tracks()[..1].to_vec(), None);
    a.handle_key(key('2'));
    assert_eq!(a.selected, 0);
}

#[test]
fn p_on_a_nothing_or_a_non_track_row_sends_nothing_before_collecting() {
    let mut a = App::new();
    a.last_search_id = 1;
    a.on_search_result(1, items(), None); // the cursor is on a track (row 0), row 1 is an album
    a.handle_key(key('j'));
    assert_eq!(a.handle_key(key('P')), None);
    assert_eq!(a.message.as_deref(), Some(ts!("tui-play-from-here-tracks")));
}

// ---- the order of the tabs has one source: `Tab::ALL` ----

/// Fails to compile when a tab is added, so `Tab::ALL` and the checks below are updated with it.
fn tab_slot(t: Tab) -> usize {
    match t {
        Tab::Home => 0,
        Tab::Search => 1,
        Tab::Queue => 2,
        Tab::Library => 3,
        Tab::Devices => 4,
    }
}

#[test]
fn tab_all_lists_every_tab_once_in_the_visible_order() {
    let slots: Vec<usize> = Tab::ALL.iter().map(|t| tab_slot(*t)).collect();
    assert_eq!(
        slots,
        vec![0, 1, 2, 3, 4],
        "Home, Search, Queue, Library, Devices"
    );
}

#[test]
fn number_keys_and_the_tab_key_follow_tab_all() {
    for (i, t) in Tab::ALL.iter().enumerate() {
        let digit = char::from_digit(i as u32 + 1, 10).unwrap();
        assert_eq!(t.key(), digit);
        assert_eq!(Tab::from_key(digit), Some(*t));
        let mut a = App::new();
        a.handle_key(key(digit));
        assert_eq!(a.tab, *t, "pressing {digit}");
    }
    assert_eq!(Tab::from_key('0'), None);
    assert_eq!(Tab::from_key('6'), None);
    // The Tab key walks the same order and wraps around.
    let mut a = App::new();
    a.tab = Tab::ALL[0];
    for expected in Tab::ALL.iter().skip(1).chain(Tab::ALL.iter().take(1)) {
        a.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        assert_eq!(a.tab, *expected);
    }
}

#[test]
fn every_tab_has_a_distinct_label() {
    let labels: std::collections::HashSet<&str> = Tab::ALL.iter().map(|t| t.label()).collect();
    assert_eq!(labels.len(), Tab::ALL.len());
}

#[test]
fn p_never_sends_a_uri_the_daemon_would_refuse() {
    // The daemon refuses a whole list when one URI is malformed, so the TUI must not offer such a row.
    let mut a = App::new();
    let (token, kind) = open_home_list(&mut a);
    let rows: Vec<Item> = [
        "spotify:track:T1",
        "spotify:track:",
        "spotify:track:a b",
        "spotify:track:T4",
    ]
    .iter()
    .map(|u| Item {
        name: (*u).into(),
        uri: (*u).into(),
        detail: None,
        album: None,
        artist: None,
        position: None,
        duration_ms: None,
    })
    .collect();
    a.on_browse_items(token, kind, "", Ok(rows), None);
    let Some(Cmd::PlayTracks(uris, _)) = a.handle_key(key('P')) else {
        panic!("P should play from the first row");
    };
    assert_eq!(uris, vec!["spotify:track:T1", "spotify:track:T4"]);
    assert!(
        uris.iter()
            .all(|u| cueferry_proto::uri::valid_playable_uri(u))
    );
    // A malformed row is not a place to start from either.
    a.handle_key(key('j'));
    assert_eq!(a.handle_key(key('P')), None);
}

// ---- the setup guide (one blocker, asked for only when something is wrong) ----

#[test]
fn a_diagnosis_is_asked_for_while_disconnected_and_then_not_again_at_once() {
    let mut a = App::new();
    a.now_ms = 10_000;
    assert_eq!(a.on_guide_tick(), Some(Cmd::Diagnose));
    assert_eq!(a.on_guide_tick(), None, "one in flight at a time");
    a.on_diagnosis(Some(crate::diagnosis::Blocker::DaemonDown));
    a.now_ms = 10_500;
    assert_eq!(a.on_guide_tick(), None, "not again right away");
    a.now_ms = 16_000;
    assert_eq!(
        a.on_guide_tick(),
        Some(Cmd::Diagnose),
        "asked again after a pause"
    );
}

#[test]
fn the_blocker_is_kept_while_things_are_still_wrong_and_dropped_when_they_are_not() {
    let mut a = App::new();
    a.now_ms = 10_000;
    let _ = a.on_guide_tick();
    a.on_diagnosis(Some(crate::diagnosis::Blocker::NotLoggedIn));
    assert_eq!(a.blocker, Some(crate::diagnosis::Blocker::NotLoggedIn));
    // The daemon is back and Soloist is connected: the guide goes away without another request.
    a.set_state(&playing_state());
    a.link = Link::Connected;
    a.now_ms = 11_000;
    let _ = a.on_guide_tick();
    assert_eq!(a.blocker, None);
}

#[test]
fn a_late_diagnosis_does_not_bring_back_a_guide_after_recovery() {
    let mut a = app_playing();
    a.on_diagnosis(Some(crate::diagnosis::Blocker::DaemonDown));
    assert_eq!(a.blocker, None, "everything works now: the answer is stale");
}

#[test]
fn nothing_is_asked_while_playback_works() {
    let mut a = app_playing();
    a.now_ms = 100_000;
    // `app_playing` has a track, so the favorite check goes first; after it there is nothing else to ask.
    while let Some(cmd) = a.on_guide_tick() {
        assert!(!matches!(cmd, Cmd::Diagnose), "{cmd:?}");
    }
}

// ---- the search field: caret, paste, and what the Search tab says ----

fn typing(text: &str) -> App {
    let mut a = App::new();
    a.now_ms = 1_000;
    a.handle_key(key('/'));
    for c in text.chars() {
        a.handle_key(key(c));
    }
    a
}

#[test]
fn the_caret_moves_and_typing_inserts_at_it() {
    let mut a = typing("abd");
    a.handle_key(code(KeyCode::Left));
    a.handle_key(key('c'));
    assert_eq!(a.input, "abcd");
    a.handle_key(code(KeyCode::Home));
    a.handle_key(key('_'));
    assert_eq!(a.input, "_abcd");
    a.handle_key(code(KeyCode::End));
    a.handle_key(key('!'));
    assert_eq!(a.input, "_abcd!");
    // The ends do not wrap or panic.
    a.handle_key(code(KeyCode::Right));
    for _ in 0..20 {
        a.handle_key(code(KeyCode::Left));
    }
    a.handle_key(key('<'));
    assert_eq!(a.input, "<_abcd!");
}

#[test]
fn backspace_and_delete_act_around_the_caret_in_characters() {
    let mut a = typing("日本語");
    a.handle_key(code(KeyCode::Left));
    a.handle_key(code(KeyCode::Backspace));
    assert_eq!(a.input, "日語");
    a.handle_key(code(KeyCode::Delete));
    assert_eq!(a.input, "日");
    a.handle_key(code(KeyCode::Delete));
    assert_eq!(a.input, "日", "nothing after the caret");
    a.handle_key(code(KeyCode::Home));
    a.handle_key(code(KeyCode::Backspace));
    assert_eq!(a.input, "日", "nothing before the caret");
}

#[test]
fn ctrl_u_clears_and_puts_the_caret_back_at_the_start() {
    let mut a = typing("abc");
    a.handle_key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
    assert_eq!(a.input, "");
    a.handle_key(key('x'));
    assert_eq!(a.input, "x");
}

#[test]
fn the_previous_term_stays_and_the_caret_starts_at_its_end() {
    let mut a = typing("abc");
    a.handle_key(code(KeyCode::Esc));
    a.handle_key(key('/'));
    a.handle_key(key('d'));
    assert_eq!(a.input, "abcd");
}

#[test]
fn a_paste_is_inserted_at_the_caret_as_one_line() {
    let mut a = typing("ad");
    a.handle_key(code(KeyCode::Left));
    a.on_paste("b\r\nc\n");
    assert_eq!(a.input, "ab c d");
}

#[test]
fn a_paste_outside_the_field_is_ignored_and_a_paste_starts_the_incremental_search_timer() {
    let mut a = App::new();
    a.on_paste("zzz");
    assert_eq!(a.input, "");
    let mut a = typing("");
    a.now_ms = 5_000;
    a.on_paste("rise");
    assert_eq!(a.input, "rise");
    a.now_ms = 5_000 + DEBOUNCE_MS;
    assert!(matches!(a.on_tick(), Some(Cmd::Search { .. })));
}

#[test]
fn the_search_tab_tells_idle_loading_empty_and_failed_apart() {
    let mut a = typing("zzz");
    assert_eq!(a.search_state(), SearchState::Idle);
    a.handle_key(code(KeyCode::Enter));
    assert_eq!(a.search_state(), SearchState::Loading);
    let id = a.last_search_id;
    a.on_search_result(id, vec![], None);
    assert_eq!(a.search_state(), SearchState::Empty);
    a.handle_key(key('/'));
    a.handle_key(key('x'));
    a.handle_key(code(KeyCode::Enter));
    let id = a.last_search_id;
    a.on_search_error(id, "boom".into());
    assert_eq!(a.search_state(), SearchState::Failed);
    a.handle_key(code(KeyCode::Enter));
    // Enter after a failure sends the search again.
    assert_eq!(a.search_state(), SearchState::Loading);
}

// ---- the cover of the playing track ----

const COVER_A: &str = "https://i.scdn.co/image/ab67616d00001e02aaaaaaaaaaaaaaaaaaaaaaaa";
const COVER_B: &str = "https://i.scdn.co/image/ab67616d00001e02bbbbbbbbbbbbbbbbbbbbbbbb";

fn cover_of(url: &str) -> crate::tui::cover::Cover {
    crate::tui::cover::Cover {
        url: url.into(),
        width: 2,
        height: 2,
        rgb: vec![0; 12],
    }
}

fn app_with_cover(url: &str) -> App {
    let mut a = app_playing();
    let mut st = playing_state();
    st["track"]["cover_url"] = json!(url);
    a.set_state(&st);
    a.cover_enabled = true;
    a.term_size = (100, 24);
    a
}

#[test]
fn the_cover_of_the_playing_track_is_asked_for_once() {
    let mut a = app_with_cover(COVER_A);
    assert_eq!(a.on_cover_tick(), Some(Cmd::LoadCover));
    assert_eq!(a.on_cover_tick(), None, "not again while it is on its way");
    a.on_cover(Some(cover_of(COVER_A)));
    assert_eq!(a.on_cover_tick(), None, "nor once it is here");
    assert!(a.cover_shown().is_some());
}

#[test]
fn nothing_is_asked_when_the_terminal_cannot_show_it_or_there_is_no_room_or_no_cover() {
    let mut a = app_with_cover(COVER_A);
    a.cover_enabled = false;
    assert_eq!(a.on_cover_tick(), None, "a terminal without Kitty graphics");
    let mut a = app_with_cover(COVER_A);
    a.term_size = (59, 24);
    assert_eq!(a.on_cover_tick(), None, "too narrow");
    a.term_size = (100, 17);
    assert_eq!(a.on_cover_tick(), None, "too short");
    a.term_size = (60, 18);
    assert_eq!(a.on_cover_tick(), Some(Cmd::LoadCover), "just enough");
    let mut a = app_playing();
    a.cover_enabled = true;
    a.term_size = (100, 24);
    assert_eq!(a.on_cover_tick(), None, "the track has no cover");
    let mut a = app_with_cover(COVER_A);
    a.link = Link::Disconnected;
    assert_eq!(a.on_cover_tick(), None, "no daemon to ask");
    let mut a = app_with_cover(COVER_A);
    a.blocker = Some(crate::diagnosis::Blocker::NotLoggedIn);
    assert_eq!(a.on_cover_tick(), None, "the setup guide has the player");
}

#[test]
fn growing_the_window_asks_then() {
    let mut a = app_with_cover(COVER_A);
    a.term_size = (40, 10);
    assert_eq!(a.on_cover_tick(), None);
    a.term_size = (100, 24);
    assert_eq!(a.on_cover_tick(), Some(Cmd::LoadCover));
}

#[test]
fn an_answer_for_another_track_is_dropped() {
    let mut a = app_with_cover(COVER_A);
    assert_eq!(a.on_cover_tick(), Some(Cmd::LoadCover));
    // The track changes before the answer comes: the answer is for the old one.
    let mut st = playing_state();
    st["track"]["cover_url"] = json!(COVER_B);
    a.set_state(&st);
    assert_eq!(a.on_cover_tick(), Some(Cmd::LoadCover));
    a.on_cover(Some(cover_of(COVER_A)));
    assert!(a.cover_shown().is_none(), "the old track's cover");
    a.on_cover(Some(cover_of(COVER_B)));
    assert_eq!(a.cover_shown().map(|c| c.url.as_str()), Some(COVER_B));
}

#[test]
fn a_new_track_hides_the_old_cover_at_once() {
    let mut a = app_with_cover(COVER_A);
    a.on_cover_tick();
    a.on_cover(Some(cover_of(COVER_A)));
    let mut st = playing_state();
    st["track"]["cover_url"] = json!(COVER_B);
    a.set_state(&st);
    assert!(
        a.cover_shown().is_none(),
        "the cover of the last track is never shown with the next one"
    );
}

#[test]
fn the_cover_is_hidden_over_the_language_picker_and_comes_back_without_asking() {
    let mut a = app_with_cover(COVER_A);
    a.on_cover_tick();
    a.on_cover(Some(cover_of(COVER_A)));
    a.open_language_picker(cueferry_i18n::Lang::EN);
    assert!(a.cover_shown().is_none());
    a.mode = Mode::Normal;
    assert!(a.cover_shown().is_some());
    assert_eq!(a.on_cover_tick(), None);
    a.term_size = (40, 10);
    assert!(a.cover_shown().is_none(), "no room");
    a.term_size = (100, 24);
    assert!(a.cover_shown().is_some());
}

#[test]
fn a_failed_fetch_is_not_retried_for_the_same_track() {
    let mut a = app_with_cover(COVER_A);
    assert_eq!(a.on_cover_tick(), Some(Cmd::LoadCover));
    a.on_cover(None);
    assert!(a.cover_shown().is_none());
    assert_eq!(a.on_cover_tick(), None);
    let mut st = playing_state();
    st["track"]["cover_url"] = json!(COVER_B);
    a.set_state(&st);
    assert_eq!(
        a.on_cover_tick(),
        Some(Cmd::LoadCover),
        "the next track is tried"
    );
}

#[test]
fn o_opens_the_playing_track_in_spotify_and_says_so_when_nothing_plays() {
    let mut a = app_playing();
    assert_eq!(
        a.handle_key(key('O')),
        Some(Cmd::OpenUrl("https://open.spotify.com/track/1".into()))
    );
    let mut idle = App::new();
    assert_eq!(idle.handle_key(key('O')), None);
    assert!(idle.message.is_some());
}

#[test]
fn repeated_seeks_add_up_even_when_an_old_state_arrives_between_them() {
    let mut a = app_playing(); // position 50_000
    a.handle_key(key('l'));
    a.set_state(&playing_state()); // fetched before the seek took effect
    assert_eq!(a.position_now(), 60_000, "the screen does not jump back");
    assert_eq!(a.handle_key(key('l')), Some(Cmd::SeekMs(70_000)));
    a.now_ms += 1_000;
    assert_eq!(a.position_now(), 71_000, "it keeps moving while playing");
    a.now_ms += SEEK_HOLD_MS;
    a.set_state(&playing_state());
    assert_eq!(a.position_now(), a.view.position_at(a.now_ms));
}

#[test]
fn a_held_seek_is_dropped_by_a_new_track_a_failure_or_another_transport_key() {
    let seeked = || {
        let mut a = app_playing();
        a.handle_key(key('l'));
        assert_eq!(a.position_now(), 60_000);
        a
    };
    let mut a = seeked();
    let mut next = playing_state();
    next["track"]["uri"] = json!("spotify:track:7");
    next["position_ms"] = json!(0);
    a.set_state(&next);
    assert_eq!(a.position_now(), 0);
    let mut a = seeked();
    a.on_command_done(Err("refused".into()));
    assert_eq!(a.position_now(), 50_000);
    let mut a = seeked();
    a.handle_key(key('p')); // restarts the same track
    assert_eq!(a.position_now(), 50_000);
}

#[test]
fn the_big_volume_keys_move_five_percent() {
    let mut a = app_playing(); // volume 40
    assert_eq!(a.handle_key(key('>')), Some(Cmd::VolumeDelta(5)));
    assert_eq!(a.view.volume, 45);
    assert_eq!(a.handle_key(key('<')), Some(Cmd::VolumeDelta(-5)));
    assert_eq!(a.view.volume, 40);
}

#[test]
fn mute_toggles_back_to_the_volume_it_had() {
    let mut a = app_playing(); // volume 40
    assert_eq!(a.handle_key(key('m')), Some(Cmd::VolumeSet(0)));
    assert_eq!(a.view.volume, 0);
    assert_eq!(a.handle_key(key('m')), Some(Cmd::VolumeSet(40)));
    assert_eq!(a.view.volume, 40);
}

#[test]
fn unmute_never_puts_one_devices_volume_on_another() {
    let mut a = app_playing();
    a.handle_key(key('m'));
    let mut other = playing_state();
    other["device_name"] = json!("Room");
    other["volume"] = json!(0);
    a.set_state(&other);
    assert_eq!(a.handle_key(key('m')), None);
    assert!(a.message.is_some(), "the reason is shown");
}

fn queue_state(uris: &[&str]) -> Value {
    let mut s = playing_state();
    s["queue"] = uris
        .iter()
        .map(|u| json!({"uri": u, "name": format!("song {u}"), "artists": []}))
        .collect();
    s
}

fn on_queue(uris: &[&str], row: usize) -> App {
    let mut a = app_playing();
    a.set_state(&queue_state(uris));
    a.tab = Tab::Queue;
    a.selected = row;
    a
}

#[test]
fn the_queue_cursor_stays_on_its_song_when_the_queue_moves() {
    // One song started: every row moves up.
    let mut a = on_queue(&["a", "b", "c", "d"], 2);
    a.set_state(&queue_state(&["b", "c", "d", "e"]));
    assert_eq!(a.selected, 1);
    // The selected song itself started: the cursor goes to the top.
    let mut a = on_queue(&["a", "b", "c"], 1);
    a.set_state(&queue_state(&["c"]));
    assert_eq!(a.selected, 0);
    // A song was put in before it.
    let mut a = on_queue(&["a", "b", "c"], 2);
    a.set_state(&queue_state(&["a", "x", "b", "c"]));
    assert_eq!(a.selected, 3);
    // The song is gone: the row stays, within the list.
    let mut a = on_queue(&["a", "b", "c"], 2);
    a.set_state(&queue_state(&["x", "y"]));
    assert_eq!(a.selected, 1);
}

#[test]
fn the_queue_cursor_follows_the_right_copy_of_a_repeated_song() {
    let mut a = on_queue(&["a", "b", "a", "b"], 3);
    a.set_state(&queue_state(&["b", "a", "b", "c"]));
    assert_eq!(a.selected, 2);
}

#[test]
fn rows_that_lost_their_uri_for_a_moment_do_not_move_the_queue_cursor() {
    // Rows 11-20 come without a URI until the full queue is fetched again.
    let mut a = on_queue(&["a", "b", "c", "d"], 3);
    a.set_state(&queue_state(&["b", "c", ""]));
    assert_eq!(a.selected, 2);
    a.set_state(&queue_state(&["b", "c", "d"]));
    assert_eq!(a.selected, 2);
}

#[test]
fn a_plain_message_goes_away_and_an_error_waits_for_a_key() {
    let mut a = app_playing();
    a.on_command_done(Ok("Added to the queue".into()));
    a.on_message_tick();
    a.now_ms += MESSAGE_MS - 1;
    a.on_message_tick();
    assert!(a.message.is_some());
    a.now_ms += 1;
    a.on_message_tick();
    assert_eq!(a.message, None);

    a.on_command_done(Err("refused".into()));
    assert!(a.message.as_ref().unwrap().is_error());
    a.on_message_tick();
    a.handle_key(key('j'));
    assert!(a.message.is_some(), "a key right after it does not hide it");
    a.now_ms += 60_000;
    a.on_message_tick();
    assert!(a.message.is_some(), "an error is not missed");
    a.handle_key(key('j'));
    assert_eq!(a.message, None);
}

#[test]
fn the_same_message_again_is_shown_for_its_full_time() {
    let mut a = app_playing();
    a.on_command_done(Ok("Added".into()));
    a.on_message_tick();
    a.now_ms += MESSAGE_MS - 1;
    a.on_command_done(Ok("Added".into()));
    a.on_message_tick();
    a.now_ms += 1;
    a.on_message_tick();
    assert!(a.message.is_some());
}

#[test]
fn liked_songs_open_in_the_library() {
    let mut a = App::new();
    a.tab = Tab::Library;
    let Some(Cmd::OpenBrowse { token, kind, .. }) = a.handle_key(key('S')) else {
        panic!("S opens a list");
    };
    assert_eq!(kind, Browse::SavedTracks);
    a.on_browse_items(token, kind, "", Ok(items()), None);
    assert!(a.list_view().unwrap().title.contains("Liked Songs"));
}

/// `n` rows, numbered from `from`.
fn rows(from: usize, n: usize) -> Vec<Item> {
    (from..from + n)
        .map(|i| Item {
            name: format!("song {i}"),
            uri: format!("spotify:track:{i}"),
            detail: None,
            album: None,
            artist: None,
            position: None,
            duration_ms: None,
        })
        .collect()
}

fn more(source: Source, next: u32, total: u32) -> Option<More> {
    Some(More::new(source, Next::Offset(next), Some(total)))
}

fn liked_source() -> Source {
    Source::Browse(Browse::SavedTracks, String::new())
}

/// The Library with 50 of 120 Liked Songs open.
fn long_list() -> App {
    let mut a = App::new();
    a.tab = Tab::Library;
    let token = a.begin_open(None);
    a.on_browse_items(
        token,
        Browse::SavedTracks,
        "",
        Ok(rows(0, 50)),
        more(liked_source(), 50, 120),
    );
    a
}

fn asked(cmd: Option<Cmd>) -> (u64, Next) {
    match cmd {
        Some(Cmd::LoadMore { token, next, .. }) => (token, next),
        other => panic!("a page is asked for: {other:?}"),
    }
}

#[test]
fn moving_near_the_end_asks_for_the_next_page_once() {
    let mut a = long_list();
    assert_eq!(a.handle_key(key('j')), None, "far from the end");
    a.selected = 38;
    assert_eq!(a.handle_key(key('k')), None, "moving up never asks");
    a.selected = 39;
    let (token, next) = asked(a.handle_key(key('j')));
    assert_eq!(next, Next::Offset(50));
    assert_eq!(a.handle_key(key('j')), None, "one request at a time");
    let at = a.selected;
    a.on_more(
        token,
        Ok((Rows::Items(rows(50, 50)), more(liked_source(), 100, 120))),
    );
    assert_eq!(a.list_view().unwrap().items.len(), 100);
    assert_eq!(a.selected, at, "the cursor stays");
    let (token, next) = asked(a.handle_key(key('G')));
    assert_eq!(next, Next::Offset(100));
    a.on_more(token, Ok((Rows::Items(rows(100, 20)), None)));
    assert_eq!(a.list_view().unwrap().items.len(), 120);
    assert_eq!(a.handle_key(key('G')), None, "that was all");
}

#[test]
fn a_late_page_goes_to_its_own_list_or_nowhere() {
    // Another list was opened over it: the page still goes to the list below.
    let mut a = long_list();
    let (token, _) = asked(a.handle_key(key('G')));
    let open = a.begin_open(None);
    a.on_browse_items(open, Browse::Album, "x", Ok(rows(500, 3)), None);
    a.on_more(token, Ok((Rows::Items(rows(50, 50)), None)));
    assert_eq!(a.list_view().unwrap().items.len(), 3);
    a.handle_key(code(KeyCode::Esc));
    assert_eq!(a.list_view().unwrap().items.len(), 100);
    // The list was closed.
    let mut a = long_list();
    let (token, _) = asked(a.handle_key(key('G')));
    a.handle_key(code(KeyCode::Esc));
    a.on_more(token, Ok((Rows::Items(rows(50, 50)), None)));
    assert!(!a.list_open() && a.results.is_empty() && a.playlists.is_empty());
}

#[test]
fn a_page_that_failed_is_asked_for_again_only_after_a_while() {
    let mut a = long_list();
    let (token, next) = asked(a.handle_key(key('G')));
    a.on_more(token, Err("refused".into()));
    assert!(a.message.as_ref().unwrap().is_error());
    assert_eq!(a.handle_key(key('j')), None, "not on every key");
    a.now_ms += MORE_RETRY_MS;
    assert_eq!(asked(a.handle_key(key('j'))).1, next, "the same page");
}

#[test]
fn search_results_grow_and_a_new_search_drops_the_old_page() {
    let search = |q: &str| Source::Search {
        query: q.into(),
        kind: Kind::Track,
    };
    let mut a = App::new();
    a.last_search_id = 1;
    let first = Some(More::new(search("x"), Next::Offset(10), None));
    a.on_search_result(1, rows(0, 10), first.clone());
    assert_eq!(a.handle_key(key('j')), None);
    let (token, _) = asked(a.handle_key(key('G')));
    a.last_search_id = 2;
    a.on_search_result(2, rows(100, 10), first);
    a.on_more(token, Ok((Rows::Items(rows(10, 10)), None)));
    assert_eq!(a.results, rows(100, 10));
    // It also works while typing.
    a.mode = Mode::Input;
    a.selected = 8;
    let (token, _) = asked(a.handle_key(code(KeyCode::Down)));
    a.on_more(token, Ok((Rows::Items(rows(110, 10)), None)));
    assert_eq!(a.results.len(), 20);
}

fn lists(from: usize, n: usize) -> Vec<Playlist> {
    (from..from + n)
        .map(|i| Playlist {
            id: format!("P{i}"),
            name: format!("list {i}"),
            total_items: Some(1),
            readable: Some(true),
        })
        .collect()
}

#[test]
fn playlists_grow_and_a_reload_keeps_what_was_read_if_nothing_changed() {
    let page = |total| more(Source::Playlists, 50, total);
    let mut a = App::new();
    a.tab = Tab::Library;
    a.on_playlists(lists(0, 50), page(70));
    let (token, _) = asked(a.handle_key(key('G')));
    a.on_more(token, Ok((Rows::Playlists(lists(50, 20)), None)));
    a.selected = 65;
    // The list is fetched again each time the tab or the picker opens.
    a.on_playlists(lists(0, 50), page(70));
    assert_eq!((a.playlists.len(), a.selected), (70, 65));
    // One was added elsewhere: start over from what Spotify says.
    a.on_playlists(lists(0, 50), page(71));
    assert_eq!((a.playlists.len(), a.selected), (50, FIRST_PLAYLIST + 49));
}

#[test]
fn the_playlist_picker_reaches_the_later_playlists_too() {
    let mut a = app_playing();
    a.handle_key(key('c'));
    a.on_playlists(lists(0, 50), more(Source::Playlists, 50, 70));
    a.picker.as_mut().unwrap().selected = 48;
    let (token, _) = asked(a.handle_key(key('j')));
    a.on_more(token, Ok((Rows::Playlists(lists(50, 20)), None)));
    assert_eq!(a.pick_candidates().len(), 70);
}

// ---- `Enter` in an opened list plays on from the row ----

fn from(list: &str, position: Option<u32>) -> Option<ListStart> {
    let list = list.to_string();
    Some(ListStart { list, position })
}

/// The Library with a playlist open, whose rows are these tracks (`T<n>`) at positions 10, 11, ...
fn opened_playlist(tracks: &[u32]) -> App {
    let mut a = App::new();
    a.tab = Tab::Library;
    a.on_playlists(playlists(), None);
    a.selected = FIRST_PLAYLIST;
    let Some(Cmd::OpenPlaylist { token, .. }) = a.handle_key(code(KeyCode::Enter)) else {
        panic!("Enter should open the playlist");
    };
    let row = |(i, n): (usize, &u32)| Item {
        position: Some(10 + i as u32),
        duration_ms: None,
        uri: format!("spotify:track:T{n}"),
        ..three_tracks().remove(0)
    };
    let rows = tracks.iter().enumerate().map(row).collect();
    a.on_playlist_items(token, "x", Ok(rows), None);
    a
}

#[test]
fn enter_in_a_playlist_plays_on_from_the_row() {
    let mut a = opened_playlist(&[1, 2, 3]);
    let list = format!("spotify:playlist:{}", playlists()[0].id);
    a.handle_key(key('j'));
    let want = Some(Cmd::PlayTracks(
        vec!["spotify:track:T2".into(), "spotify:track:T3".into()],
        from(&list, None),
    ));
    assert_eq!(a.handle_key(code(KeyCode::Enter)), want);
    assert_eq!(a.handle_key(key('P')), want, "P is the same there");
    assert_eq!(
        a.handle_key(key('i')),
        Some(Cmd::Play(Some("spotify:track:T2".into()))),
        "only this track"
    );
}

#[test]
fn a_track_that_is_in_the_playlist_twice_is_told_apart_by_its_position() {
    let mut a = opened_playlist(&[1, 2, 1]);
    a.handle_key(key('G'));
    let list = format!("spotify:playlist:{}", playlists()[0].id);
    assert_eq!(
        a.handle_key(code(KeyCode::Enter)),
        Some(Cmd::PlayTracks(
            vec!["spotify:track:T1".into()],
            from(&list, Some(12))
        ))
    );
}

#[test]
fn enter_in_a_list_that_spotify_cannot_start_sends_the_tracks() {
    let mut a = long_list();
    a.selected = 48;
    let Some(Cmd::PlayTracks(uris, None)) = a.handle_key(code(KeyCode::Enter)) else {
        panic!("Enter should play on");
    };
    assert_eq!(uris.len(), 2);
}

#[test]
fn enter_plays_one_search_result_and_an_album_row_as_an_album() {
    let mut a = App::new();
    a.last_search_id = 1;
    a.on_search_result(1, three_tracks(), None);
    assert_eq!(
        a.handle_key(code(KeyCode::Enter)),
        Some(Cmd::Play(Some("spotify:track:T1".into())))
    );
    // An album in an opened list (the saved albums).
    let token = a.begin_open(None);
    a.on_browse_items(
        token,
        Browse::SavedAlbums,
        "",
        Ok(items()[1..].to_vec()),
        None,
    );
    let uri = items()[1].uri.clone();
    assert_eq!(
        a.handle_key(code(KeyCode::Enter)),
        Some(Cmd::Play(Some(uri)))
    );
    assert!(!visible_keys(&a).contains(&"i"));
    assert_eq!(a.handle_key(key('i')), None);
}

#[test]
fn the_launcher_offers_only_this_track_in_an_opened_list() {
    let a = opened_playlist(&[1, 2]);
    assert!(visible_keys(&a).contains(&"i"));
}

// ---- the filter (`v`) and the way to the playing track (`.`) ----

fn typed(a: &mut App, text: &str) {
    for c in text.chars() {
        assert_eq!(a.handle_key(key(c)), None);
    }
}

/// An opened playlist T1..T5 with the filter `t2`/`t4`-like names: rows "x1", "y2", "x3", "y4", "x5".
fn mixed_list() -> App {
    let mut a = opened_playlist(&[1, 2, 3, 4, 5]);
    let view = &mut a.stacks[stack_index(Tab::Library).unwrap()].levels[0].view;
    for (n, it) in view.items.iter_mut().enumerate() {
        it.name = format!("{}{}", if n % 2 == 0 { "Xa" } else { "Yb" }, n + 1);
        it.detail = Some("Some Band".into());
    }
    a
}

#[test]
fn the_filter_moves_over_matching_rows_and_enter_plays_on_in_the_whole_list() {
    let mut a = mixed_list();
    a.handle_key(key('v'));
    assert_eq!(a.mode, Mode::Filter);
    typed(&mut a, "band yb");
    assert_eq!((a.visible_rows(), a.selected), (vec![1, 3], 1));
    assert_eq!(a.handle_key(code(KeyCode::Down)), None);
    assert_eq!(a.selected, 3);
    a.handle_key(code(KeyCode::Enter));
    assert_eq!((a.mode, a.filter.as_str()), (Mode::Normal, "band yb"));
    for (k, want) in [('j', 3), ('g', 1), ('k', 1), ('G', 3)] {
        a.handle_key(key(k));
        assert_eq!(a.selected, want, "{k}");
    }
    let Some(Cmd::PlayTracks(uris, _)) = a.handle_key(code(KeyCode::Enter)) else {
        panic!("Enter should play on");
    };
    assert_eq!(uris, ["spotify:track:T4", "spotify:track:T5"]);
    // Esc ends the filter first (the cursor stays on its row), then closes the list.
    a.handle_key(code(KeyCode::Esc));
    assert!(a.filter.is_empty() && a.list_open());
    assert_eq!(a.selected, 3);
    a.handle_key(code(KeyCode::Esc));
    assert!(!a.list_open());
}

#[test]
fn nothing_is_done_to_a_row_the_filter_hides() {
    let mut a = mixed_list();
    a.handle_key(key('v'));
    typed(&mut a, "zzz");
    a.handle_key(code(KeyCode::Enter));
    assert!(a.visible_rows().is_empty());
    for k in ['P', 'i', 'o', 'a', 'b', 'F', 'C'] {
        assert_eq!(a.handle_key(key(k)), None, "{k}");
        assert_eq!(a.mode, Mode::Normal, "{k}");
    }
    assert_eq!(a.handle_key(code(KeyCode::Enter)), None);
    let keys = visible_keys(&a);
    assert!(!keys.contains(&"i") && !keys.contains(&"a"), "{keys:?}");
    // The playlists in the Library.
    let mut a = App::new();
    a.tab = Tab::Library;
    a.on_playlists(playlists(), None);
    a.handle_key(key('v'));
    typed(&mut a, "zzz");
    a.handle_key(code(KeyCode::Enter));
    assert_eq!(a.handle_key(code(KeyCode::Enter)), None);
    assert_eq!(a.handle_key(key('P')), None);
}

#[test]
fn the_filter_works_on_the_playlists_and_ends_with_the_list_on_screen() {
    let mut a = App::new();
    a.tab = Tab::Library;
    a.on_playlists(playlists(), None);
    a.handle_key(key('v'));
    typed(&mut a, "OTH");
    assert_eq!(a.selected, FIRST_PLAYLIST + 1);
    a.handle_key(code(KeyCode::Enter));
    let Some(Cmd::OpenPlaylist { token, id, .. }) = a.handle_key(code(KeyCode::Enter)) else {
        panic!("Enter should open the playlist");
    };
    assert_eq!(id, "p2");
    // The answer comes while the filter is being edited.
    a.handle_key(key('v'));
    a.on_playlist_items(token, "x", Ok(three_tracks()), None);
    assert_eq!((a.mode, a.filter.as_str()), (Mode::Normal, ""));
    // Another tab ends it too, and coming back shows every row.
    a.handle_key(key('v'));
    typed(&mut a, "t3");
    a.handle_key(code(KeyCode::Enter));
    a.handle_key(key('3'));
    a.handle_key(key('4'));
    assert_eq!((a.filter.as_str(), a.selected), ("", 2));
}

#[test]
fn a_filter_reads_on_when_the_user_moves_down_and_finds_later_rows() {
    let mut a = long_list();
    a.handle_key(key('v'));
    typed(&mut a, "no such row yet");
    let (token, _) = asked(a.handle_key(code(KeyCode::Down)));
    let mut page = rows(50, 50);
    page[7].name = "no such row yet".into();
    a.on_more(token, Ok((Rows::Items(page), None)));
    assert_eq!((a.visible_rows(), a.selected), (vec![57], 57));
}

#[test]
fn the_filter_text_can_be_edited_and_cancelled() {
    let mut a = mixed_list();
    a.handle_key(key('v'));
    typed(&mut a, "yb2q");
    a.handle_key(code(KeyCode::Backspace));
    assert_eq!(a.filter, "yb2");
    a.handle_key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
    assert_eq!((a.filter.as_str(), a.mode), ("", Mode::Filter));
    typed(&mut a, "yb");
    a.handle_key(code(KeyCode::Esc));
    assert_eq!((a.filter.as_str(), a.mode), ("", Mode::Normal));
    assert!(a.list_open(), "Esc while typing ends only the filter");
    // Not where there is no such list.
    a.handle_key(key('3'));
    a.handle_key(key('v'));
    assert_eq!(a.mode, Mode::Normal);
}

#[test]
fn a_dot_goes_to_the_playing_track_and_shows_it_when_the_filter_hides_it() {
    let mut a = opened_playlist(&[1, 2, 3, 2]);
    a.view.track = Some(crate::view::Track {
        uri: "spotify:track:T2".into(),
        ..Default::default()
    });
    for want in [1, 3, 1] {
        assert_eq!(a.handle_key(key('.')), None);
        assert_eq!(a.selected, want);
    }
    a.filter = "zzz".into();
    a.handle_key(key('.'));
    assert_eq!((a.filter.as_str(), a.selected), ("", 3));
    a.view.track.as_mut().unwrap().uri = "spotify:track:T9".into();
    a.handle_key(key('.'));
    assert_eq!(a.selected, 3);
    assert_eq!(a.message.as_deref(), Some(ts!("tui-playing-not-here")));
}

// ---- the lists above the playlists, and the artist of a row (`b`) ----

#[test]
fn the_library_starts_with_its_lists_and_enter_opens_them() {
    for (row, (letter, kind)) in Browse::LIBRARY.into_iter().enumerate() {
        for k in [code(KeyCode::Enter), key('o'), key(letter)] {
            let mut a = App::new();
            a.tab = Tab::Library;
            a.on_playlists(playlists(), None);
            for _ in 0..row {
                a.handle_key(key('j'));
            }
            assert!(!visible_keys(&a).contains(&"P"), "nothing to play here");
            let Some(Cmd::OpenBrowse { kind: got, .. }) = a.handle_key(k) else {
                panic!("{k:?} on row {row} should open a list");
            };
            assert_eq!(got, kind);
        }
    }
    // They are there, and can be filtered, before the playlists have come.
    let mut a = App::new();
    a.tab = Tab::Library;
    a.handle_key(key('v'));
    typed(&mut a, "liked");
    assert_eq!(a.visible_rows(), [0]);
}

#[test]
fn b_opens_the_albums_of_the_artist_of_a_row() {
    let by = |uri: &str| {
        let mut it = items().remove(0);
        it.artist = Some(("Origa".into(), uri.into()));
        it
    };
    let mut a = App::new();
    a.last_search_id = 1;
    a.on_search_result(1, vec![by("spotify:artist:R1"), items().remove(0)], None);
    assert!(visible_keys(&a).contains(&"b"));
    let Some(Cmd::OpenBrowse {
        kind: Browse::Artist,
        id,
        name,
        ..
    }) = a.handle_key(key('b'))
    else {
        panic!("b should open the artist");
    };
    assert_eq!((id.as_str(), name.as_str()), ("R1", "Origa"));
    // A row without one says so.
    a.handle_key(key('j'));
    assert!(!visible_keys(&a).contains(&"b"));
    assert_eq!(a.handle_key(key('b')), None);
    assert_eq!(a.message.as_deref(), Some(ts!("tui-artist-unknown")));
    // An album on Home.
    let mut a = App::new();
    a.tab = Tab::Home;
    a.on_home(Ok(vec![by("spotify:artist:R2")]));
    assert!(matches!(
        a.handle_key(key('b')),
        Some(Cmd::OpenBrowse { kind: Browse::Artist, id, .. }) if id == "R2"
    ));
}

// ---- one search finds every kind ----

impl App {
    /// The answer of a search that has only the kind on screen.
    pub(crate) fn on_search_result(&mut self, id: u64, items: Vec<Item>, more: Option<More>) {
        self.on_search_kinds(id, vec![(self.kind, items, more)]);
    }
}

/// A search for `q` that is in flight. Returns its number.
fn searching(a: &mut App, q: &str) -> u64 {
    a.input = q.into();
    a.mode = Mode::Input;
    match a.handle_key(code(KeyCode::Enter)) {
        Some(Cmd::Search { id, .. }) => id,
        other => panic!("a search is sent: {other:?}"),
    }
}

/// `n` rows of `kind`, and more to read.
fn found(kind: Kind, n: usize) -> (Kind, Vec<Item>, Option<More>) {
    let query = "x".to_string();
    (
        kind,
        rows(0, n),
        more(Source::Search { query, kind }, 10, 100),
    )
}

#[test]
fn switching_the_kind_shows_what_the_search_already_found() {
    let mut a = App::new();
    let id = searching(&mut a, "x");
    let all = vec![
        found(Kind::Track, 10),
        found(Kind::Album, 4),
        found(Kind::Artist, 2),
        (Kind::Playlist, vec![], None),
    ];
    assert_eq!(a.on_search_kinds(id, all), None);
    a.selected = 3;
    assert_eq!(a.handle_key(key(']')), None, "nothing to ask for");
    assert_eq!((a.kind, a.results.len(), a.selected), (Kind::Album, 4, 0));
    a.selected = 2;
    assert_eq!(a.handle_key(key('[')), None);
    assert_eq!((a.kind, a.results.len(), a.selected), (Kind::Track, 10, 3));
    assert_eq!(a.handle_key(key('[')), None);
    assert_eq!(
        (a.kind, a.search_state()),
        (Kind::Playlist, SearchState::Empty)
    );
    // The same while typing, as long as the text is the one that was searched.
    a.handle_key(key('/'));
    a.selected = 0;
    assert_eq!(a.handle_key(code(KeyCode::BackTab)), None);
    assert_eq!((a.kind, a.results.len()), (Kind::Artist, 2));
    a.handle_key(key('y'));
    assert!(matches!(
        a.handle_key(code(KeyCode::Tab)),
        Some(Cmd::Search { kind: Kind::Playlist, query, .. }) if query == "xy"
    ));
}

#[test]
fn a_switch_while_the_search_is_on_its_way_waits_for_it() {
    let mut a = App::new();
    let id = searching(&mut a, "x");
    assert_eq!(a.handle_key(key(']')), None);
    assert_eq!(a.search_state(), SearchState::Loading);
    a.on_search_kinds(id, vec![found(Kind::Track, 10), found(Kind::Album, 4)]);
    assert_eq!((a.kind, a.results.len()), (Kind::Album, 4));
    // Another search starts over: nothing of the old one is shown under another kind.
    let id = searching(&mut a, "z");
    assert_eq!(a.handle_key(key('[')), None);
    assert!(a.results.is_empty());
    a.on_search_kinds(id, vec![found(Kind::Track, 1), found(Kind::Album, 1)]);
    assert_eq!((a.kind, a.results.len()), (Kind::Track, 1));
}

#[test]
fn a_kind_the_answer_does_not_have_is_searched_when_it_is_shown() {
    // An older cueferryd answers only the kind that was asked for.
    let mut a = App::new();
    let id = searching(&mut a, "x");
    a.on_search_kinds(id, vec![found(Kind::Track, 10)]);
    assert!(matches!(
        a.handle_key(key(']')),
        Some(Cmd::Search {
            kind: Kind::Album,
            ..
        })
    ));
    let mut a = App::new();
    let id = searching(&mut a, "x");
    a.handle_key(key(']'));
    assert!(matches!(
        a.on_search_kinds(id, vec![found(Kind::Track, 10)]),
        Some(Cmd::Search {
            kind: Kind::Album,
            ..
        })
    ));
    assert!(a.results.is_empty() && a.search_state() == SearchState::Loading);
}

#[test]
fn a_late_page_goes_to_the_kind_it_was_asked_for() {
    let mut a = App::new();
    let id = searching(&mut a, "x");
    a.on_search_kinds(id, vec![found(Kind::Track, 10), found(Kind::Album, 4)]);
    let (token, _) = asked(a.handle_key(key('G')));
    a.handle_key(key(']'));
    a.on_more(token, Ok((Rows::Items(rows(10, 10)), None)));
    assert_eq!(a.results.len(), 4);
    a.handle_key(key('['));
    assert_eq!((a.results.len(), a.selected), (20, 9));
}

// ---- The sleep timer ----

#[test]
fn z_chooses_the_sleep_timer_and_esc_leaves_it() {
    let mut a = App::new();
    for no in [KeyCode::Esc, KeyCode::Char('q')] {
        assert_eq!(a.handle_key(key('z')), None);
        assert_eq!(a.mode, Mode::Sleep);
        assert_eq!(a.handle_key(code(no)), None);
        assert_eq!(a.mode, Mode::Normal);
    }
    a.handle_key(key('z'));
    a.handle_key(key('k'));
    a.handle_key(key('j'));
    let chosen = a.handle_key(code(KeyCode::Enter));
    assert_eq!(chosen, Some(Cmd::Sleep(SleepChoice::Minutes(30))));
    assert_eq!(a.mode, Mode::Normal);
    // The last row turns it off; the cursor stops there.
    a.handle_key(key('z'));
    for _ in 0..20 {
        a.handle_key(code(KeyCode::Down));
    }
    let chosen = a.handle_key(code(KeyCode::Enter));
    assert_eq!(chosen, Some(Cmd::Sleep(SleepChoice::Off)));
}

// ---- The mini view ----

/// An app on a terminal of this height, with a playing track and a row under the cursor.
fn on_height(rows: u16) -> App {
    let mut a = App::new();
    a.term_size = (60, rows);
    a.set_state(&json!({
        "connected": true, "is_active": true, "device_name": "Room", "status": "playing",
        "track": {"uri": "spotify:track:1", "name": "n", "artists": ["A"], "duration_ms": 200_000},
        "position_ms": 0, "position_ts_ms": 0, "speed": 1.0, "volume": 40
    }));
    a.home = albums();
    a.tab = Tab::Home;
    a
}

#[test]
fn the_mini_view_is_on_when_chosen_or_when_the_terminal_is_very_short() {
    for (rows, want) in [(1, true), (5, true), (6, false), (24, false)] {
        assert_eq!(on_height(rows).is_mini(), want, "{rows}");
    }
    let mut a = on_height(24);
    assert_eq!(a.handle_key(key('M')), None);
    assert!(a.is_mini());
    assert_eq!(a.handle_key(key('M')), None);
    assert!(!a.is_mini());
}

#[test]
fn the_mini_view_plays_but_never_acts_on_a_row_that_is_not_shown() {
    let mut a = on_height(24);
    assert!(
        a.handle_key(code(KeyCode::Enter)).is_some(),
        "a row is there"
    );
    a.handle_key(key('M'));
    assert_eq!(a.handle_key(key(' ')), Some(Cmd::Pause));
    assert_eq!(a.handle_key(key('n')), Some(Cmd::Next));
    assert_eq!(a.handle_key(key('p')), Some(Cmd::Prev));
    for c in ['+', '-', '>', '<', 'm', 'h', 'l', 's', 'r'] {
        assert!(a.handle_key(key(c)).is_some(), "{c}");
    }
    let favorite = Some(Cmd::ToggleFavorite("spotify:track:1".into()));
    assert_eq!(a.handle_key(key('f')), favorite);
    let before = a.selected;
    for c in "PioabFCJKxNv.jkgGSARHt[]".chars() {
        assert_eq!(a.handle_key(key(c)), None, "{c}");
        assert_eq!((a.mode, a.selected), (Mode::Normal, before), "{c}");
    }
    for k in [KeyCode::Enter, KeyCode::Down, KeyCode::End, KeyCode::Esc] {
        assert_eq!(a.handle_key(code(k)), None, "{k:?}");
        assert_eq!((a.mode, a.selected), (Mode::Normal, before), "{k:?}");
    }
    assert!(a.is_mini());
    a.handle_key(key('z'));
    assert_eq!(a.mode, Mode::Sleep);
    a.handle_key(code(KeyCode::Esc));
    assert_eq!(a.handle_key(key('q')), Some(Cmd::Quit));
}

#[test]
fn q_quits_the_mini_view_even_with_a_list_open() {
    let mut a = on_height(24);
    let Some(Cmd::OpenBrowse { token, .. }) = a.handle_key(key('o')) else {
        panic!("an album is opened");
    };
    a.on_browse_items(token, Browse::Album, "x", Ok(items()), None);
    assert!(a.list_open());
    a.handle_key(key('M'));
    assert_eq!(a.handle_key(key('q')), Some(Cmd::Quit));
    a.handle_key(key('M'));
    assert!(a.list_open(), "the list is still there");
}

#[test]
fn a_key_that_needs_the_full_view_goes_back_to_it() {
    for (k, mode, tab) in [
        ('/', Mode::Input, Tab::Search),
        ('?', Mode::Menu, Tab::Home),
        ('3', Mode::Normal, Tab::Queue),
        ('c', Mode::Pick, Tab::Home),
        ('L', Mode::Language, Tab::Home),
    ] {
        let mut a = on_height(24);
        a.handle_key(key('M'));
        a.handle_key(key(k));
        assert!(!a.is_mini(), "{k}");
        assert_eq!((a.mode, a.tab), (mode, tab), "{k}");
        // On a very short terminal there is no room for it.
        let mut a = on_height(4);
        for k in [k, 'M'] {
            assert_eq!(a.handle_key(key(k)), None, "{k}");
            assert_eq!((a.mode, a.tab), (Mode::Normal, Tab::Home), "{k}");
            let said = a.message.take().unwrap();
            assert!(said.contains("taller"), "{k}: {}", &*said);
        }
    }
}

#[test]
fn the_mini_view_has_no_cover() {
    let mut a = on_height(24);
    a.cover_enabled = true;
    a.link = Link::Connected;
    a.view.track.as_mut().unwrap().cover_url = Some("https://i.scdn.co/image/ab".into());
    a.mini = true;
    assert_eq!(a.on_cover_tick(), None);
    a.mini = false;
    assert_eq!(a.on_cover_tick(), Some(Cmd::LoadCover));
}
