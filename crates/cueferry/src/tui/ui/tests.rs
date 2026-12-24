use super::*;
use crate::tui::app::Cmd;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use cueferry_proto::paths::Os;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use serde_json::json;

fn render(app: &App, w: u16, h: u16) -> String {
    let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
    term.draw(|f| draw(f, app)).unwrap();
    let buf = term.backend().buffer().clone();
    (0..h)
        .map(|y| {
            let mut row = String::new();
            let mut skip = false;
            for x in 0..w {
                // A full-width character uses two cells. Skip the second cell.
                if std::mem::take(&mut skip) {
                    continue;
                }
                let sym = buf[(x, y)].symbol();
                skip = Span::raw(sym.to_string()).width() == 2;
                row.push_str(sym);
            }
            row
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn state() -> serde_json::Value {
    json!({
        "connected": true, "is_active": true, "device_name": "cueferry-soloist",
        "status": "playing",
        "track": {"uri": "spotify:track:1", "name": "rise", "artists": ["Origa", "B"],
                  "album": "OST", "duration_ms": 200_000},
        "position_ms": 50_000, "position_ts_ms": 1_000, "speed": 1.0,
        "volume": 40, "shuffle": true, "repeat": "context",
        "queue": [{"uri": "spotify:track:2", "name": "next one", "artists": ["C"],
                   "album": null, "duration_ms": 1000}]
    })
}

fn app() -> App {
    let mut a = App::new();
    a.set_state(&state());
    a.link = Link::Connected;
    a.now_ms = 11_000; // position 60 seconds
    a
}

#[test]
fn the_library_marks_playlists_whose_items_cannot_be_read() {
    use crate::tui::app::Playlist;
    let mut a = app();
    a.handle_key(crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Char('4'),
        crossterm::event::KeyModifiers::NONE,
    ));
    a.on_playlists(
        vec![
            Playlist {
                id: "a".into(),
                name: "own".into(),
                total_items: Some(3),
                readable: Some(true),
            },
            Playlist {
                id: "b".into(),
                name: "followed".into(),
                total_items: Some(9),
                readable: Some(false),
            },
        ],
        None,
    );
    let s = render(&a, 100, 20);
    let line = |n: &str| s.lines().find(|l| l.contains(n)).unwrap().to_string();
    assert!(line("followed").contains("play only"), "{s}");
    assert!(!line("own").contains("play only"), "{s}");
}

#[test]
fn the_search_tab_shows_the_kinds_and_marks_the_selected_one() {
    let mut a = app();
    let s = render(&a, 100, 20);
    for label in ["Tracks", "Albums", "Artists", "Playlists"] {
        assert!(s.contains(label), "{label}\n{s}");
    }
    a.kind = Kind::Album;
    let mut term = Terminal::new(TestBackend::new(100, 20)).unwrap();
    term.draw(|f| draw(f, &a)).unwrap();
    let buf = term.backend().buffer().clone();
    // In the kind row (the start of the body), only the selected "Albums" is reversed.
    let y = 6;
    let marked: String = (0..100)
        .filter(|x| buf[(*x, y)].modifier.contains(Modifier::REVERSED))
        .map(|x| buf[(x, y)].symbol().to_string())
        .collect();
    assert_eq!(marked.trim(), "Albums");
}

#[test]
fn now_playing_shows_track_progress_and_options() {
    let s = render(&app(), 90, 20);
    assert!(s.contains("rise"));
    assert!(s.contains("Origa, B — OST"));
    assert!(s.contains("1:00 / 3:20"), "{s}");
    assert!(s.contains("▶"));
    assert!(s.contains("Volume 40%"));
    assert!(s.contains("Shuffle: on"));
    assert!(s.contains("Repeat: context"));
    assert!(s.contains("Playing on cueferry-soloist"), "{s}");
}

#[test]
fn paused_and_empty_states() {
    let mut a = app();
    a.view.status = "paused".into();
    assert!(render(&a, 90, 20).contains("⏸"));
    let empty = App::new();
    let s = render(&empty, 90, 20);
    assert!(s.contains("not playing"), "{s}");
    assert!(
        s.contains("[Disconnected]"),
        "the initial state is not connected: {s}"
    );
}

#[test]
fn disconnection_is_visible_so_stale_info_is_not_mistaken_for_live() {
    let mut a = app();
    a.link = Link::Disconnected;
    let s = render(&a, 90, 20);
    assert!(s.contains("[Disconnected]"), "{s}");
    assert!(s.contains("stale"));
}

#[test]
fn backend_down_is_shown_separately() {
    let mut a = app();
    a.view.backend_connected = false;
    assert!(render(&a, 90, 20).contains("[Soloist not connected]"));
}

#[test]
fn search_results_mark_the_selection() {
    let mut a = app();
    a.last_search_id = 1;
    a.on_search_result(
        1,
        vec![
            Item {
                name: "first".into(),
                uri: "spotify:track:1".into(),
                detail: Some("Art".into()),
                album: None,
                artist: None,
                position: None,
                duration_ms: None,
            },
            Item {
                name: "second".into(),
                uri: "spotify:track:2".into(),
                detail: None,
                album: None,
                artist: None,
                position: None,
                duration_ms: None,
            },
        ],
        None,
    );
    a.selected = 1;
    let s = render(&a, 50, 20);
    assert!(s.contains("first — Art"), "{s}");
    let line = s.lines().find(|l| l.contains("second")).unwrap();
    assert!(line.contains("> second"), "{line}");
    assert!(
        !s.lines()
            .find(|l| l.contains("first"))
            .unwrap()
            .contains("> first")
    );
}

#[test]
fn queue_tab_lists_upcoming_tracks() {
    let mut a = app();
    a.tab = Tab::Queue;
    let s = render(&a, 50, 20);
    assert!(s.contains("next one — C"), "{s}");
    a.view.queue.clear();
    assert!(render(&a, 90, 20).contains("The queue is empty"));
}

#[test]
fn the_queue_tab_hint_offers_enter_to_skip_to_the_row() {
    let mut a = app();
    a.tab = Tab::Queue;
    let s = render(&a, 160, 20);
    assert!(s.contains("Enter"), "{s}");
    assert!(s.contains("Skip to this"), "{s}");
    // The other tabs do not show it.
    a.tab = Tab::Search;
    assert!(!render(&a, 160, 20).contains("Skip to this"));
}

#[test]
fn input_mode_shows_the_typed_query() {
    let mut a = app();
    a.mode = Mode::Input;
    a.input = "origa".into();
    assert!(render(&a, 90, 20).contains("/ origa"));
}

#[test]
fn messages_are_shown_above_the_key_help_which_stays() {
    let mut a = app();
    a.message = Some("Added to the queue".into());
    let s = render(&a, 120, 20);
    let rows: Vec<&str> = s.lines().collect();
    let msg = rows
        .iter()
        .position(|l| l.contains("Added to the queue"))
        .unwrap();
    let help = rows.iter().position(|l| l.contains("q Quit")).unwrap();
    assert!(msg < help, "the message is above the key hints: {s}");
    assert_eq!(
        rows.len() - 1,
        help,
        "the hints fit in the bottom two lines: {s}"
    );
}

// ---- nano-style key hints ----

fn last_rows(s: &str, n: usize) -> String {
    let rows: Vec<&str> = s.lines().collect();
    rows[rows.len() - n..].join("\n")
}

#[test]
fn the_key_help_is_one_row_of_context_in_normal_mode() {
    let s = render(&app(), 120, 20);
    let help = last_rows(&s, 1);
    for want in ["space Play/Pause", "q Quit", "? Menu", "/ Search"] {
        assert!(help.contains(want), "{want}\n{s}");
    }
    // The transport keys are in the launcher, not in the bar.
    for gone in [
        "n Next",
        "+/- Volume",
        "←/→ Seek",
        "s Shuffle",
        "L Language",
    ] {
        assert!(!help.contains(gone), "{gone}\n{s}");
    }
    // The status line sits directly above the one hint row (nothing is between them).
    let rows: Vec<&str> = s.lines().collect();
    assert!(!rows[rows.len() - 2].contains("q Quit"), "{s}");
}

#[test]
fn the_key_help_survives_a_very_narrow_screen_as_keys_only() {
    for w in [10u16, 14, 16, 20, 30] {
        let help = last_rows(&render(&app(), w, 20), 1);
        assert!(help.contains('q') && help.contains('?'), "{w}: {help:?}");
    }
    // Too narrow for the words: the keys alone, still both.
    let help = last_rows(&render(&app(), 8, 20), 1);
    assert!(help.contains("q ?"), "{help:?}");
}

#[test]
fn the_key_help_depends_on_the_tab() {
    let mut a = app();
    let search = last_rows(&render(&a, 140, 20), 1);
    assert!(
        search.contains("[ ] Kind") && search.contains("a Queue"),
        "{search}"
    );
    // On the Search tab, `P` plays from the cursor; it is the Library's plain `P Play` that differs.
    assert!(search.contains("P Play from here"), "{search}");
    // The Library's own rows only open; a playlist can be played too.
    a.tab = Tab::Library;
    let own = last_rows(&render(&a, 140, 20), 1);
    assert!(!own.contains("P Play"), "{own}");
    a.playlists = vec![crate::tui::app::Playlist {
        id: "p".into(),
        name: "p".into(),
        total_items: None,
        readable: Some(true),
    }];
    a.selected = crate::tui::app::Browse::LIBRARY.len();
    let lib = last_rows(&render(&a, 140, 20), 1);
    assert!(
        lib.contains("P Play")
            && !lib.contains("P Play from here")
            && lib.contains("Enter Open/Play"),
        "{lib}"
    );
    assert!(
        !lib.contains("[ ] Kind") && !lib.contains("a Queue"),
        "{lib}"
    );
    a.tab = Tab::Queue;
    let q = last_rows(&render(&a, 140, 20), 1);
    assert!(!q.contains("a Queue") && !q.contains("P Play"), "{q}");
    assert!(q.contains("q Quit"), "{q}");
}

#[test]
fn the_key_help_in_input_mode_lists_the_input_keys() {
    let mut a = app();
    a.mode = Mode::Input;
    a.input = "x".into();
    let s = render(&a, 120, 20);
    let help = last_rows(&s, 1);
    for want in [
        "Enter Confirm",
        "Esc Cancel",
        "Tab Kind",
        "↑↓ Select",
        "Ctrl-C Quit",
    ] {
        assert!(help.contains(want), "{want}\n{s}");
    }
    assert!(!help.contains("space Play/Pause"), "{help}");
    assert!(
        s.contains("/ x"),
        "the input field stays above the results: {s}"
    );
}

#[test]
fn the_key_names_are_highlighted_like_nano() {
    let mut term = Terminal::new(TestBackend::new(120, 20)).unwrap();
    let a = app();
    term.draw(|f| draw(f, &a)).unwrap();
    let buf = term.backend().buffer().clone();
    let y = 19;
    let marked: String = (0..120)
        .filter(|x| buf[(*x, y)].modifier.contains(Modifier::REVERSED))
        .map(|x| buf[(x, y)].symbol().to_string())
        .collect();
    // Only the key names are reversed; the descriptions are not.
    assert!(marked.contains('q') && marked.contains('/'), "{marked:?}");
    assert!(
        !marked.contains("Quit") && !marked.contains("Search"),
        "{marked:?}"
    );
}

#[test]
fn narrow_terminals_drop_the_lowest_priority_keys_and_keep_quit() {
    let a = app();
    for w in [20u16, 30, 40, 60] {
        let s = render(&a, w, 20);
        assert!(
            last_rows(&s, 1).contains("q Quit"),
            "quit disappeared at width {w}\n{s}"
        );
        for l in s.lines() {
            assert!(
                Span::raw(l.to_string()).width() <= w as usize,
                "exceeded width {w}: {l}"
            );
        }
    }
}

#[test]
fn tiny_terminals_do_not_panic() {
    let a = app();
    for (w, h) in [(1, 1), (10, 3), (20, 5), (5, 40), (200, 2)] {
        let _ = render(&a, w, h);
    }
    let mut b = app();
    b.tab = Tab::Library;
    let _ = render(&b, 30, 12);
}

#[test]
fn the_menu_hint_stays_on_a_narrow_screen() {
    let a = app();
    let s = render(&a, 30, 14);
    assert!(s.contains("? Menu"), "{s}");
}

#[test]
fn the_open_menu_lists_actions_with_their_keys_and_the_filter() {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let mut a = app();
    a.handle_key(KeyEvent::new(KeyCode::Char('?'), KeyModifiers::NONE));
    let s = render(&a, 60, 24);
    assert!(s.contains("Menu:"), "{s}");
    assert!(s.contains("space"), "{s}");
    for c in "zzzz".chars() {
        a.handle_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
    }
    assert!(render(&a, 60, 24).contains("No matching action"));
    // Tiny terminals must not panic with the menu open either.
    for (w, h) in [(1, 1), (10, 3), (20, 8), (5, 40)] {
        let _ = render(&a, w, h);
    }
}

#[test]
fn library_tab_lists_playlists_with_the_selection_marked() {
    use crate::tui::app::Playlist;
    let mut a = app();
    a.tab = Tab::Library;
    a.on_playlists(
        vec![
            Playlist {
                id: "p1".into(),
                name: "mix".into(),
                total_items: Some(3),
                readable: None,
            },
            Playlist {
                id: "p2".into(),
                name: "other".into(),
                total_items: None,
                readable: None,
            },
        ],
        None,
    );
    a.selected = crate::tui::app::Browse::LIBRARY.len() + 1;
    let s = render(&a, 90, 20);
    assert!(s.contains("mix (3 tracks)"), "{s}");
    // The lists of yours, with the keys that open them.
    assert!(
        s.contains("Liked Songs  S") && s.contains("Your top artists  t"),
        "{s}"
    );
    assert!(
        s.lines()
            .find(|l| l.contains("other"))
            .unwrap()
            .contains("> other"),
        "{s}"
    );
    a.playlists.clear();
    assert!(render(&a, 90, 20).contains("No playlists"));
}

fn dev(name: &str, active: bool, restricted: bool) -> crate::tui::app::Device {
    crate::tui::app::Device {
        name: name.into(),
        kind: "Speaker".into(),
        is_active: active,
        is_restricted: restricted,
        volume: Some(24),
    }
}

#[test]
fn home_shows_loading_empty_failed_and_ready_states() {
    let mut a = app();
    a.start_on_home();
    let loading = render(&a, 100, 20);
    assert!(loading.contains("Loading"), "{loading}");
    a.on_home(Ok(vec![]));
    let empty = render(&a, 100, 20);
    assert!(empty.contains("Nothing played yet"), "{empty}");
    assert!(!empty.contains("Loading"), "{empty}");
    assert!(!empty.contains("Mix"), "{empty}");
    let mut f = app();
    f.start_on_home();
    f.on_home(Err("boom".into()));
    let failed = render(&f, 100, 20);
    assert!(failed.contains("Press 1 to retry"), "{failed}");
    assert!(!failed.contains("Nothing played yet"), "{failed}");
    assert!(!failed.contains("Loading"), "{failed}");
    let mut r = app();
    r.start_on_home();
    r.on_home(Ok(vec![Item {
        name: "Album A".into(),
        uri: "spotify:album:1".into(),
        detail: Some("Artist".into()),
        album: None,
        artist: None,
        position: None,
        duration_ms: None,
    }]));
    let ready = render(&r, 100, 20);
    assert!(
        ready.contains("Album A ") && ready.contains(" Artist"),
        "{ready}"
    );
}

#[test]
fn home_does_not_panic_on_a_narrow_screen() {
    let mut a = app();
    a.start_on_home();
    for w in [10u16, 20, 30, 40] {
        let _ = render(&a, w, 12);
    }
}

#[test]
fn the_tab_bar_drops_whole_tabs_and_always_keeps_the_active_one() {
    // Full-width labels on purpose: widths are counted in columns, not in characters.
    let labels = [
        "1 ホーム",
        "2 検索",
        "3 キュー",
        "4 ライブラリ",
        "5 デバイス",
    ];
    let w = |i: &[usize]| -> usize {
        i.iter()
            .map(|&k| Span::raw(format!(" {} ", labels[k])).width())
            .sum()
    };
    // Wide enough: all, in order.
    assert_eq!(visible_tabs(&labels, 0, 200), vec![0, 1, 2, 3, 4]);
    for active in 0..5 {
        for width in 0..=60u16 {
            let v = visible_tabs(&labels, active, width);
            assert!(v.windows(2).all(|p| p[0] < p[1]), "in order: {v:?}");
            assert!(v.contains(&active), "active {active} at {width}: {v:?}");
            // Whole tabs only, and they fit (unless the active tab alone is wider than the screen).
            assert!(
                w(&v) <= width as usize || v == vec![active],
                "{active}/{width}: {v:?}"
            );
        }
    }
    // Dropped from the end, but not the active one.
    assert_eq!(visible_tabs(&labels, 0, 30), vec![0, 1, 2]);
    assert_eq!(
        visible_tabs(&labels, 4, 20),
        vec![4],
        "only the active one fits"
    );
    assert_eq!(visible_tabs(&labels, 4, 30), vec![0, 1, 4]);
}

#[test]
fn the_tab_bar_has_a_devices_tab() {
    assert!(render(&app(), 100, 20).contains("5 Devices"));
}

#[test]
fn the_active_device_shows_the_live_volume_not_the_one_in_the_list() {
    // The list is a snapshot from when the tab was opened; the playback line follows the live state (volume 40).
    let mut a = app();
    a.tab = Tab::Devices;
    a.on_devices(vec![
        dev("cueferry-soloist", true, false),
        dev("Room", false, false),
    ]);
    let s = render(&a, 100, 20);
    let line = |n: &str| {
        s.lines()
            .find(|l| l.contains(n) && l.contains("(Speaker)"))
            .unwrap()
            .to_string()
    };
    assert!(line("cueferry-soloist").contains(" 40%"), "{s}");
    assert!(!line("cueferry-soloist").contains("24%"), "{s}");
    assert!(
        line("Room").contains(" 24%"),
        "other devices keep the listed volume: {s}"
    );

    // The list's mark may lag behind the state: the device is found by name.
    a.on_devices(vec![
        dev("cueferry-soloist", false, false),
        dev("Room", true, false),
    ]);
    let s = render(&a, 100, 20);
    assert!(line("cueferry-soloist").contains(" 40%"), "{s}");
}

#[test]
fn when_this_state_is_not_an_active_device_the_list_volume_is_used() {
    let mut st = state();
    st["is_active"] = json!(false);
    let mut a = app();
    a.set_state(&st);
    a.tab = Tab::Devices;
    a.on_devices(vec![dev("cueferry-soloist", false, false)]);
    let s = render(&a, 100, 20);
    assert!(s.contains("cueferry-soloist (Speaker) 24%"), "{s}");
}

#[test]
fn the_devices_tab_lists_devices_marks_the_active_one_and_the_locked_ones() {
    let mut a = app();
    a.tab = Tab::Devices;
    a.on_devices(vec![
        dev("cueferry-soloist", true, false),
        dev("Room", false, false),
        dev("Locked", false, true),
    ]);
    let s = render(&a, 100, 20);
    let line = |n: &str| {
        s.lines()
            .find(|l| l.contains(n) && l.contains("(Speaker)"))
            .unwrap()
            .to_string()
    };
    assert!(
        line("cueferry-soloist").contains("* cueferry-soloist (Speaker) 40%"),
        "{s}"
    );
    assert!(
        !line("Room").contains('*') && line("Room").contains("Room (Speaker)"),
        "{s}"
    );
    assert!(line("Locked").contains("[restricted]"), "{s}");
    assert!(last_rows(&s, 1).contains("Enter Play here"), "{s}");
    // When empty
    a.on_devices(vec![]);
    assert!(render(&a, 100, 20).contains("No devices"));
}

#[test]
fn the_queue_tab_explains_when_another_device_is_playing() {
    let mut a = app();
    a.tab = Tab::Queue;
    a.view.queue.clear();
    assert!(render(&a, 100, 20).contains("The queue is empty"));
    a.view.control = "remote".into();
    assert!(
        render(&a, 100, 20).contains("The queue cannot be shown while playing on another device")
    );
}

#[test]
fn now_playing_shows_the_device_that_is_playing() {
    let mut st = state();
    st["device_name"] = json!("Room");
    st["control"] = json!("remote");
    let mut a = App::new();
    a.set_state(&st);
    a.link = Link::Connected;
    let s = render(&a, 100, 20);
    assert!(s.contains("Playing on Room"), "{s}");
    assert!(!s.contains("(inactive)"), "{s}");
}
#[test]
fn now_playing_shows_whether_the_track_is_a_favorite() {
    let mut a = app();
    let title = |a: &App| {
        render(a, 100, 20)
            .lines()
            .find(|l| l.contains("rise"))
            .unwrap()
            .to_string()
    };
    assert!(
        !title(&a).contains('♥') && !title(&a).contains('♡'),
        "nothing is shown while it is unknown"
    );
    a.on_liked("spotify:track:1", true);
    assert!(title(&a).contains("♥ rise"), "{}", title(&a));
    a.on_liked("spotify:track:1", false);
    assert!(title(&a).contains("♡ rise"), "{}", title(&a));
    // Another track's answer is not shown for the current track.
    a.on_liked("spotify:track:9", true);
    assert!(!title(&a).contains('♥'), "{}", title(&a));
}

#[test]
fn the_picker_lists_writable_playlists_with_the_track_and_the_selection() {
    use crate::tui::app::Playlist;
    let mut a = app();
    let p = |id: &str, name: &str, r| Playlist {
        id: id.into(),
        name: name.into(),
        total_items: None,
        readable: r,
    };
    a.on_playlists(
        vec![
            p("a", "my mix", Some(true)),
            p("b", "followed list", Some(false)),
            p("c", "other mine", Some(true)),
        ],
        None,
    );
    let k = |c| {
        crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Char(c),
            crossterm::event::KeyModifiers::NONE,
        )
    };
    a.handle_key(k('c'));
    a.handle_key(k('j'));
    let s = render(&a, 100, 24);
    assert!(s.contains("rise"), "shows the track to add\n{s}");
    assert!(s.contains("my mix") && s.contains("other mine"), "{s}");
    assert!(
        !s.contains("followed list"),
        "someone else's is not shown\n{s}"
    );
    let line = |n: &str| s.lines().find(|l| l.contains(n)).unwrap().to_string();
    assert!(
        line("other mine").contains('>'),
        "a mark on the selected row\n{s}"
    );
    assert!(!line("my mix").contains('>'), "{s}");
    let help = last_rows(&s, 1);
    assert!(help.contains("Enter") && help.contains("Esc"), "{help}");
    // Even on a small terminal, do not panic.
    for (w, h) in [(1, 1), (10, 3), (20, 5), (30, 8)] {
        let _ = render(&a, w, h);
    }
}

#[test]
fn the_key_help_offers_esc_to_go_back_only_after_opening_from_the_library() {
    let mut a = app();
    let before = last_rows(&render(&a, 160, 20), 1);
    assert!(!before.contains("Esc"), "{before}");
    a.tab = Tab::Library;
    a.handle_key(crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Char('A'),
        crossterm::event::KeyModifiers::NONE,
    ));
    let token = a.last_search_id;
    a.on_browse_items(
        token,
        crate::tui::app::Browse::SavedAlbums,
        "",
        Ok(vec![]),
        None,
    );
    let after = last_rows(&render(&a, 160, 20), 1);
    assert!(after.contains("Esc Back"), "{after}");
}

#[test]
fn favorites_and_playlists_are_in_the_launcher_not_in_the_key_help() {
    let mut a = app();
    let help = last_rows(&render(&a, 160, 20), 1);
    assert!(
        !help.contains("Favorite") && !help.contains("To playlist"),
        "{help}"
    );
    a.handle_key(KeyEvent::new(KeyCode::Char('?'), KeyModifiers::NONE));
    for c in "favor".chars() {
        a.handle_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
    }
    let s = render(&a, 100, 24);
    assert!(s.contains("Favorite"), "{s}");
}

#[test]
fn a_list_opened_in_home_shows_its_title_and_the_hint() {
    let mut a = app();
    a.tab = Tab::Home;
    a.on_home(Ok(vec![Item {
        name: "Album A".into(),
        uri: "spotify:album:A1".into(),
        detail: None,
        album: None,
        artist: None,
        position: None,
        duration_ms: None,
    }]));
    let Some(Cmd::OpenBrowse { token, kind, .. }) =
        a.handle_key(KeyEvent::new(KeyCode::Char('o'), KeyModifiers::NONE))
    else {
        panic!("o should open the album");
    };
    let rows = vec![Item {
        name: "song".into(),
        uri: "spotify:track:1".into(),
        detail: Some("Origa".into()),
        album: None,
        artist: None,
        position: None,
        duration_ms: None,
    }];
    a.on_browse_items(token, kind, "Album A", Ok(rows), None);
    let s = render(&a, 90, 20);
    assert!(s.contains("Album A"), "{s}");
    assert!(s.contains("song ") && s.contains(" Origa"), "{s}");
    assert!(!s.contains("group by album"), "{s}");
    assert!(s.contains("Esc"), "{s}");
    assert!(!s.contains("[ ] switches the kind"), "{s}");
    // The Search tab is not affected.
    a.handle_key(KeyEvent::new(KeyCode::Char('2'), KeyModifiers::NONE));
    assert!(render(&a, 90, 20).contains("[ ] switches the kind"));
}

#[test]
fn a_list_in_the_library_is_drawn_and_tiny_screens_do_not_panic() {
    let mut a = app();
    a.tab = Tab::Library;
    a.handle_key(KeyEvent::new(KeyCode::Char('A'), KeyModifiers::NONE));
    let token = a.last_search_id;
    a.on_browse_items(
        token,
        crate::tui::app::Browse::SavedAlbums,
        "",
        Ok(vec![Item {
            name: "Alb".into(),
            uri: "spotify:album:1".into(),
            detail: None,
            album: None,
            artist: None,
            position: None,
            duration_ms: None,
        }]),
        None,
    );
    assert!(render(&a, 90, 20).contains("Alb"));
    for (w, h) in [(1, 1), (10, 3), (20, 8), (5, 40)] {
        let _ = render(&a, w, h);
    }
}

/// The code relies on the shape of a few messages in every language: each tab label starts with its number key.
#[test]
fn every_language_keeps_the_shape_the_tui_relies_on() {
    use cueferry_i18n::Lang;
    let w = |s: &str| Span::raw(s.to_string()).width();
    for lang in Lang::all() {
        for (n, key) in [
            ("1", "tui-tab-home"),
            ("2", "tui-tab-search"),
            ("3", "tui-tab-queue"),
            ("4", "tui-tab-library"),
            ("5", "tui-tab-devices"),
        ] {
            let label = cueferry_i18n::catalog::embedded().format(lang.code(), key, None);
            assert!(
                label.starts_with(&format!("{n} ")),
                "{}: {key} = {label:?}",
                lang.code()
            );
            // All five tabs fit together on a 100-column screen.
            assert!(w(&label) <= 20, "{}: {key} is too wide", lang.code());
        }
    }
}

// ---- The language picker ----

use cueferry_i18n::{Lang, with_lang};

fn picker_app(current: Lang) -> App {
    let mut a = App::new();
    a.open_language_picker(current);
    a
}

#[tokio::test]
async fn the_picker_shows_every_language_by_its_own_name_with_a_star_on_the_current_one() {
    for (w, h) in [(80, 24), (40, 10)] {
        with_lang(Lang::JA, async {
            let screen = render(&picker_app(Lang::JA), w, h);
            for lang in Lang::picker_order() {
                assert!(
                    screen.contains(&lang.native_name()),
                    "{w}x{h}: {} is missing:\n{screen}",
                    lang.code()
                );
            }
            // `*` is on the row of the current language, and only there.
            let starred: Vec<&str> = screen.lines().filter(|l| l.contains('*')).collect();
            assert_eq!(starred.len(), 1, "{w}x{h}:\n{screen}");
            assert!(starred[0].contains("日本語"), "{w}x{h}: {}", starred[0]);
            // The title is in the current language and always carries the English word, so it can be found from any language.
            assert!(screen.contains("言語"), "{w}x{h}:\n{screen}");
            assert!(screen.contains("Language"), "{w}x{h}:\n{screen}");
        })
        .await;
    }
}

#[tokio::test]
async fn the_first_nine_rows_are_numbered_and_the_rest_are_not() {
    with_lang(Lang::EN, async {
        let screen = render(&picker_app(Lang::EN), 80, 24);
        let n = Lang::picker_order().len();
        for i in 1..=n.min(9) {
            assert!(screen.contains(&format!("{i}  ")), "row {i}:\n{screen}");
        }
        if n < 9 {
            assert!(!screen.contains(&format!("{}  ", n + 1)), "{screen}");
        }
    })
    .await;
}

#[tokio::test]
async fn the_cursor_row_stays_visible_when_the_screen_is_too_short_for_the_list() {
    let langs = Lang::picker_order();
    for h in [10u16, 8, 7, 6, 4] {
        for cursor in [0, langs.len() - 1] {
            with_lang(Lang::EN, async {
                let mut a = picker_app(Lang::EN);
                a.lang_cursor = cursor;
                let screen = render(&a, 40, h);
                assert!(
                    screen.contains(&langs[cursor].native_name()),
                    "height {h}, cursor {cursor}:\n{screen}"
                );
            })
            .await;
        }
    }
}

#[tokio::test]
async fn the_picker_does_not_panic_on_tiny_screens() {
    for lang in Lang::picker_order() {
        with_lang(lang, async {
            for (w, h) in [(1, 1), (5, 3), (10, 4), (20, 6), (12, 12)] {
                let _ = render(&picker_app(lang), w, h);
            }
        })
        .await;
    }
}

#[tokio::test]
async fn the_status_line_tells_that_cueferry_lang_wins_only_when_it_is_set() {
    with_lang(Lang::EN, async {
        let mut a = picker_app(Lang::EN);
        a.lang_env_set = false;
        assert!(!render(&a, 100, 24).contains("CUEFERRY_LANG"));
        a.lang_env_set = true;
        assert!(render(&a, 100, 24).contains("CUEFERRY_LANG"));
    })
    .await;
}

// ---- The setup guide ----

use crate::diagnosis::Blocker;

fn blocked(b: Blocker) -> App {
    let mut a = App::new();
    a.blocker = Some(b);
    a
}

#[test]
fn each_blocker_shows_what_is_wrong_and_the_next_step() {
    let cases = [
        (Blocker::DaemonDown, Os::CURRENT.start_daemon_command()),
        (Blocker::ClientIdUnset, "client_id.txt"),
        (Blocker::NotLoggedIn, "cueferry login"),
        (Blocker::LoginUnverifiable, "keyring"),
        (Blocker::ScopesMissing, "cueferry login"),
        (Blocker::SoloistExpired, "new Soloist"),
        (Blocker::SoloistCrashed, Os::CURRENT.daemon_log_command()),
        (Blocker::BackendDisconnected, "cueferry doctor"),
    ];
    let mut seen = Vec::new();
    for (b, step) in cases {
        let s = render(&blocked(b), 100, 20);
        assert!(s.contains(step), "{b:?}: {s}");
        assert!(s.contains("Next:"), "{b:?}: {s}");
        assert!(!seen.contains(&s), "{b:?} looks like another blocker");
        seen.push(s);
    }
}

#[test]
fn the_guide_replaces_a_stale_track_and_goes_away_with_the_blocker() {
    let mut a = app();
    a.blocker = Some(Blocker::NotLoggedIn);
    let s = render(&a, 100, 20);
    assert!(s.contains("cueferry login"), "{s}");
    assert!(
        !s.contains("rise"),
        "the old track is not shown next to the guide:\n{s}"
    );
    a.blocker = None;
    let s = render(&a, 100, 20);
    assert!(s.contains("rise") && !s.contains("Next:"), "{s}");
}

#[test]
fn the_guide_does_not_panic_on_tiny_terminals() {
    let a = blocked(Blocker::ClientIdUnset);
    for (w, h) in [(1, 1), (10, 3), (20, 5), (5, 40), (200, 2), (40, 8)] {
        let _ = render(&a, w, h);
    }
}

#[tokio::test]
async fn the_guide_is_shown_in_japanese_and_stays_within_the_width() {
    with_lang(Lang::JA, async {
        for b in [
            Blocker::DaemonDown,
            Blocker::ClientIdUnset,
            Blocker::NotLoggedIn,
        ] {
            let s = render(&blocked(b), 40, 12);
            assert!(!s.contains("Next:"), "{b:?} is not translated:\n{s}");
            for line in s.lines() {
                assert!(Span::raw(line.to_string()).width() <= 40, "{line}");
            }
        }
    })
    .await;
}

// ---- The player area ----

fn row_of(s: &str, needle: &str) -> Option<usize> {
    s.lines().position(|l| l.contains(needle))
}

#[test]
fn the_player_is_four_lines_on_a_tall_screen_three_on_a_medium_one_two_on_a_short_one() {
    for (h, tabs_row) in [(24u16, 4usize), (18, 4), (17, 3), (12, 3), (11, 2), (6, 2)] {
        let s = render(&app(), 100, h);
        assert_eq!(row_of(&s, "1 Home"), Some(tabs_row), "H={h}:\n{s}");
    }
}

#[test]
fn the_player_has_no_box_and_the_list_gets_the_rows() {
    let s = render(&app(), 100, 24);
    assert!(!s.contains("Now Playing"), "{s}");
    // The body (below the tabs) is 24 - 4 - 1 - 1 - 1 = 17 rows.
    let tabs = row_of(&s, "1 Home").unwrap();
    assert_eq!(24 - tabs - 1 - 1 - 1, 17);
}

#[test]
fn the_title_is_first_then_artists_and_album_then_progress_then_where_it_plays() {
    let s = render(&app(), 100, 24);
    let rows: Vec<&str> = s.lines().collect();
    assert!(rows[0].contains("rise"), "{s}");
    assert!(rows[1].contains("Origa, B — OST"), "{s}");
    assert!(rows[2].contains("1:00 / 3:20"), "{s}");
    assert!(rows[3].contains("Playing on cueferry-soloist"), "{s}");
    assert!(
        rows[3].contains("Volume 40%") && rows[3].contains("Shuffle: on"),
        "{s}"
    );
}

#[test]
fn the_wording_of_the_device_line_follows_the_state() {
    let mut st = state();
    st["status"] = json!("paused");
    let mut a = App::new();
    a.set_state(&st);
    a.link = Link::Connected;
    assert!(render(&a, 100, 24).contains("Paused on cueferry-soloist"));
    st["status"] = json!("stopped");
    a.set_state(&st);
    let s = render(&a, 100, 24);
    assert!(
        s.contains("Device: cueferry-soloist") && !s.contains("Playing on"),
        "{s}"
    );
    st["device_name"] = json!("");
    a.set_state(&st);
    assert!(render(&a, 100, 24).contains("Device: -"));
}

#[test]
fn a_medium_screen_keeps_progress_and_drops_the_device_line() {
    let s = render(&app(), 100, 14);
    assert!(
        s.contains("1:00 / 3:20") && !s.contains("Playing on"),
        "{s}"
    );
}

#[test]
fn a_short_screen_keeps_the_title_and_the_progress() {
    let s = render(&app(), 100, 10);
    let rows: Vec<&str> = s.lines().collect();
    assert!(
        rows[0].contains("rise") && rows[1].contains("1:00 / 3:20"),
        "{s}"
    );
}

#[test]
fn the_guide_keeps_both_of_its_lines_even_on_a_short_screen() {
    let s = render(&blocked(Blocker::NotLoggedIn), 100, 10);
    let rows: Vec<&str> = s.lines().collect();
    assert!(
        rows[0].contains("not logged in") || rows[0].contains("not"),
        "{s}"
    );
    assert!(rows[1].contains("cueferry login"), "{s}");
}

fn style_at(app: &App, w: u16, h: u16, x: u16, y: u16) -> ratatui::style::Style {
    let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
    term.draw(|f| draw(f, app)).unwrap();
    term.backend().buffer()[(x, y)].style()
}

#[test]
fn the_title_has_the_accent_the_second_line_is_dim_and_high_contrast_turns_both_off() {
    use ratatui::style::{Color, Modifier};
    let mut a = app();
    let title = style_at(&a, 100, 24, 0, 0);
    assert_eq!(title.fg, Some(Color::Cyan));
    assert!(title.add_modifier.contains(Modifier::BOLD));
    let sub = style_at(&a, 100, 24, 0, 1);
    assert!(sub.add_modifier.contains(Modifier::DIM), "{sub:?}");
    a.high_contrast = true;
    let title = style_at(&a, 100, 24, 0, 0);
    assert_eq!(title.fg, Some(Color::White));
    let sub = style_at(&a, 100, 24, 0, 1);
    assert!(!sub.add_modifier.contains(Modifier::DIM), "{sub:?}");
    // The filled part of the progress bar is black on white.
    let bar = style_at(&a, 100, 24, 0, 2);
    assert_eq!((bar.fg, bar.bg), (Some(Color::Black), Some(Color::White)));
}

// ---- The search field in the Search tab ----

#[test]
fn the_field_is_above_the_kinds_and_the_results_and_not_in_the_status_line() {
    let mut a = app();
    a.handle_key(KeyEvent::new(KeyCode::Char('/'), KeyModifiers::NONE));
    for c in "abc".chars() {
        a.handle_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
    }
    let s = render(&a, 100, 24);
    let field = row_of(&s, "/ abc").expect(&s);
    let kinds = row_of(&s, "Tracks").expect(&s);
    assert_eq!(kinds, field + 1, "{s}");
    let rows: Vec<&str> = s.lines().collect();
    assert!(
        !rows[rows.len() - 2].contains("abc"),
        "the status line is for messages:\n{s}"
    );
}

#[test]
fn the_caret_is_a_reversed_cell_at_its_place() {
    use ratatui::style::Modifier;
    let mut a = app();
    a.handle_key(KeyEvent::new(KeyCode::Char('/'), KeyModifiers::NONE));
    for c in "abc".chars() {
        a.handle_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
    }
    a.handle_key(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE));
    let s = render(&a, 100, 24);
    let y = row_of(&s, "/ abc").unwrap() as u16;
    let reversed: String = (0..100)
        .filter(|x| {
            style_at(&a, 100, 24, *x, y)
                .add_modifier
                .contains(Modifier::REVERSED)
        })
        .map(|x| {
            s.lines()
                .nth(y as usize)
                .unwrap()
                .chars()
                .nth(x as usize)
                .unwrap()
        })
        .collect();
    assert_eq!(reversed, "c", "{s}");
}

#[test]
fn the_empty_area_says_what_is_going_on() {
    let mut a = app();
    a.handle_key(KeyEvent::new(KeyCode::Char('/'), KeyModifiers::NONE));
    a.handle_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
    a.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert!(render(&a, 100, 24).contains("Searching"), "loading");
    let id = a.last_search_id;
    a.on_search_result(id, vec![], None);
    let s = render(&a, 100, 24);
    assert!(s.contains("No results for \"x\""), "{s}");
    a.handle_key(KeyEvent::new(KeyCode::Char('/'), KeyModifiers::NONE));
    a.handle_key(KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE));
    a.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    let id = a.last_search_id;
    a.on_search_error(id, "boom".into());
    let s = render(&a, 100, 24);
    assert!(
        s.contains("Search failed") && s.contains("Enter to retry"),
        "{s}"
    );
}

#[test]
fn the_idle_hint_is_shown_before_any_search() {
    let s = render(&app(), 100, 24);
    assert!(s.contains("Press `/` to search"), "{s}");
}

// ---- The cover ----

const COVER_URL: &str = "https://i.scdn.co/image/ab67616d00001e02aaaaaaaaaaaaaaaaaaaaaaaa";

fn app_with_cover() -> App {
    let mut a = App::new();
    let mut st = state();
    st["track"]["cover_url"] = json!(COVER_URL);
    a.set_state(&st);
    a.link = Link::Connected;
    a.now_ms = 11_000;
    a.cover_enabled = true;
    a.term_size = (100, 24);
    a.on_cover_tick();
    a.on_cover(Some(crate::tui::cover::Cover {
        url: COVER_URL.into(),
        width: 2,
        height: 2,
        rgb: vec![0; 12],
    }));
    a
}

#[test]
fn the_cover_area_is_left_empty_for_the_picture_and_the_text_moves_right() {
    let a = app_with_cover();
    assert!(a.cover_shown().is_some());
    let s = render(&a, 100, 24);
    let rows: Vec<Vec<char>> = s.lines().take(4).map(|l| l.chars().collect()).collect();
    for (y, row) in rows.iter().enumerate() {
        let left: String = row.iter().take(8).collect();
        assert_eq!(
            left.trim(),
            "",
            "row {y}: the cover cells stay blank: {left:?}"
        );
    }
    let title: String = rows[0].iter().collect();
    assert_eq!(title.find("rise"), Some(9), "{title:?}");
    // The text of the other lines moves the same way.
    assert!(
        rows[1]
            .iter()
            .collect::<String>()
            .contains("Origa, B — OST")
    );
    assert!(rows[3].iter().collect::<String>().contains("Playing on"));
}

#[test]
fn the_attribution_is_written_on_the_title_row_whenever_a_track_is_shown() {
    for a in [app_with_cover(), app()] {
        let s = render(&a, 100, 24);
        let first = s.lines().next().unwrap();
        assert!(first.trim_end().ends_with("Spotify"), "{first:?}");
    }
    // Without a track there is no Spotify content to attribute.
    let mut idle = app();
    idle.view.track = None;
    let s = render(&idle, 100, 24);
    assert!(!s.lines().next().unwrap().contains("Spotify"), "{s}");
}

#[test]
fn the_footer_offers_open_in_spotify_only_while_the_cover_is_shown() {
    let with = render(&app_with_cover(), 140, 24);
    assert!(last_rows(&with, 1).contains("O Open in Spotify"), "{with}");
    let without = render(&app(), 140, 24);
    assert!(
        !last_rows(&without, 1).contains("Open in Spotify"),
        "{without}"
    );
}

#[test]
fn without_a_cover_the_text_starts_at_the_edge_as_before() {
    let s = render(&app(), 100, 24);
    assert!(s.lines().next().unwrap().starts_with("rise"), "{s}");
}

#[test]
fn a_small_terminal_has_no_cover_area() {
    let mut a = app_with_cover();
    a.term_size = (59, 24);
    assert!(a.cover_shown().is_none());
    let s = render(&a, 59, 24);
    assert!(s.lines().next().unwrap().starts_with("rise"), "{s}");
}

#[test]
fn a_queue_row_without_a_name_is_shown_as_unknown() {
    let mut a = app();
    a.tab = Tab::Queue;
    a.view.queue[0].name.clear();
    a.view.queue[0].artists.clear();
    let s = render(&a, 90, 20);
    assert!(s.contains("(unknown title)"), "{s}");
}

#[test]
fn the_row_of_the_playing_track_is_marked() {
    let row = |name: &str, uri: &str| Item {
        name: name.into(),
        uri: uri.into(),
        detail: None,
        album: None,
        artist: None,
        position: None,
        duration_ms: None,
    };
    let mut a = app();
    a.results = vec![
        row("other song", "spotify:track:9"),
        row("rise", "spotify:track:1"),
    ];
    let s = render(&a, 100, 20);
    assert!(s.contains("▶ rise") && !s.contains("▶ other song"), "{s}");
    a.view.status = "paused".into();
    assert!(render(&a, 100, 20).contains("⏸ rise"));
    // Nothing is playing: an empty URI marks nothing.
    a.view.track = None;
    a.results[0].uri = String::new();
    let s = render(&a, 100, 20);
    assert!(!s.contains("⏸ rise") && !s.contains("⏸ other"), "{s}");
}

#[test]
fn an_error_is_marked_with_a_sign_not_only_a_color() {
    let mut a = app();
    a.on_command_done(Err("refused".into()));
    assert!(render(&a, 100, 20).contains("✗ "));
    a.on_command_done(Ok("Added".into()));
    assert!(!render(&a, 100, 20).contains('✗'));
}

#[test]
fn a_long_list_says_how_much_is_shown_and_that_more_is_coming() {
    use crate::tui::app::{Browse, More, Next, Source};
    let mut a = App::new();
    a.tab = Tab::Library;
    let row = Item {
        name: "song".into(),
        uri: "spotify:track:5".into(),
        detail: None,
        album: None,
        artist: None,
        position: None,
        duration_ms: None,
    };
    let source = Source::Browse(Browse::SavedTracks, String::new());
    let more = More::new(source, Next::Offset(50), Some(120));
    a.handle_key(KeyEvent::new(KeyCode::Char('S'), KeyModifiers::NONE));
    let id = a.last_search_id;
    a.on_browse_items(id, Browse::SavedTracks, "", Ok(vec![row; 5]), Some(more));
    let s = render(&a, 100, 20);
    assert!(s.contains("Liked Songs (5/120)"), "{s}");
    assert!(!s.contains("Loading"), "{s}");
    let cmd = a.handle_key(KeyEvent::new(KeyCode::Char('G'), KeyModifiers::NONE));
    let Some(Cmd::LoadMore { token, .. }) = cmd else {
        panic!("{cmd:?}")
    };
    assert!(render(&a, 100, 20).contains("Loading"));
    a.on_more(token, Ok((crate::tui::app::Rows::Items(vec![]), None)));
    let s = render(&a, 100, 20);
    assert!(!s.contains("Loading") && !s.contains("/120"), "{s}");
}

#[test]
fn a_filter_draws_the_matching_rows_and_says_how_many() {
    let mut a = App::new();
    a.tab = Tab::Library;
    let list = |id: &str, name: &str| crate::tui::app::Playlist {
        id: id.into(),
        name: name.into(),
        total_items: None,
        readable: None,
    };
    a.on_playlists(
        vec![list("p1", "morning"), list("p2", "evening walk")],
        None,
    );
    a.handle_key(KeyEvent::from(KeyCode::Char('v')));
    for c in "walk".chars() {
        a.handle_key(KeyEvent::from(KeyCode::Char(c)));
    }
    let s = render(&a, 80, 24);
    assert!(
        s.contains("> evening walk") && !s.contains("morning"),
        "{s}"
    );
    assert!(s.contains("Filter: walk▏ (1/7)"), "{s}");
    a.handle_key(KeyEvent::from(KeyCode::Char('q')));
    a.handle_key(KeyEvent::from(KeyCode::Enter));
    let s = render(&a, 80, 24);
    assert!(
        s.contains("No row matches") && s.contains("Filter: walkq (0/7)"),
        "{s}"
    );
}

// ---- Columns ----

fn song(name: &str, artist: &str, album: &str, ms: u64) -> Item {
    Item {
        name: name.into(),
        uri: format!("spotify:track:{name}"),
        detail: Some(artist.into()),
        album: Some((album.into(), "spotify:album:A".into())),
        artist: None,
        position: None,
        duration_ms: Some(ms),
    }
}

/// The column a text starts at on screen (a full-width character counts as two).
fn column_of(screen: &str, text: &str) -> usize {
    let line = screen.lines().find(|l| l.contains(text));
    let line = line.unwrap_or_else(|| panic!("{text} is missing:\n{screen}"));
    Span::raw(line[..line.find(text).unwrap()].to_string()).width()
}

#[test]
fn a_wide_list_lines_up_the_artist_the_album_and_the_length() {
    let mut a = app();
    a.results = vec![
        song("one", "Artist-a", "Album-a", 61_000),
        song("夜の歌", "Artist-b", "Album-b", 754_000),
    ];
    let s = render(&a, 100, 20);
    assert_eq!(column_of(&s, "Artist-a"), column_of(&s, "Artist-b"), "{s}");
    assert_eq!(column_of(&s, "Album-a"), column_of(&s, "Album-b"), "{s}");
    // The lengths end at the same column.
    let end = |text: &str| column_of(&s, text) + text.len();
    assert_eq!(end("1:01"), end("12:34"), "{s}");
}

#[test]
fn the_columns_stay_close_together_however_wide_the_screen_is() {
    let mut a = app();
    let long = "long ".repeat(40);
    a.results = vec![
        song("one", "Artist-a", "Album-a", 61_000),
        song("a longer name", "Artist-b", "Album-b", 62_000),
    ];
    let at = |a: &App, w| {
        let s = render(a, w, 20);
        ["Artist-a", "Album-a", "1:01"].map(|t| column_of(&s, t))
    };
    // As wide as the longest text: the cursor (2), the name with room for the playing sign (13 + 2), and gaps of 2.
    assert_eq!(at(&a, 100), [19, 29, 39]);
    assert_eq!(at(&a, 300), [19, 29, 39]);
    // One long text does not push the others to the far side.
    a.results.push(song(&long, &long, &long, 63_000));
    let s = render(&a, 300, 20);
    assert_eq!(column_of(&s, "Artist-a"), 48, "{s}");
    assert_eq!(column_of(&s, "Album-a"), 80, "{s}");
    assert_eq!(column_of(&s, "1:03"), 113, "{s}");
    // Without the album column too.
    let s = render(&a, 89, 20);
    assert_eq!(column_of(&s, "Artist-a"), 48, "{s}");
}

#[test]
fn a_short_column_leaves_its_room_to_the_others() {
    let mut a = app();
    let artist = "an artist with quite a name"; // 27: more than its share of 90 columns
    a.results = vec![song("one", artist, "Album-a", 61_000)];
    assert!(render(&a, 90, 20).contains(artist));
}

#[test]
fn the_columns_do_not_move_when_a_track_starts_to_play() {
    let mut a = app();
    a.results = vec![song("one", "Artist-a", "Album-a", 61_000)];
    let before = column_of(&render(&a, 100, 20), "Artist-a");
    a.results[0].uri = "spotify:track:1".into();
    let s = render(&a, 100, 20);
    assert!(s.contains("▶ one"), "{s}");
    assert_eq!(before, column_of(&s, "Artist-a"), "{s}");
}

#[test]
fn the_whole_row_under_the_cursor_stands_out() {
    let mut a = app();
    a.results = vec![
        song("one", "Artist-a", "Album-a", 61_000),
        song("two", "Artist-b", "Album-b", 62_000),
    ];
    a.selected = 1;
    // The row, and not the empty rest of a very wide screen.
    for (w, want) in [(100, 100), (300, 120)] {
        let s = render(&a, w, 20);
        let y = |text: &str| s.lines().position(|l| l.contains(text)).unwrap() as u16;
        let mut term = Terminal::new(TestBackend::new(w, 20)).unwrap();
        term.draw(|f| draw(f, &a)).unwrap();
        let buf = term.backend().buffer();
        let marked = |y| {
            (0..w)
                .filter(|x| buf[(*x, y)].modifier.contains(Modifier::REVERSED))
                .count()
        };
        assert_eq!((marked(y("Artist-a")), marked(y("Artist-b"))), (0, want));
    }
}

#[test]
fn a_narrower_list_has_fewer_columns() {
    let mut a = app();
    a.results = vec![song("one", "Artist-a", "Album-a", 61_000)];
    let s = render(&a, 80, 20);
    assert!(s.contains("Artist-a") && s.contains("1:01"), "{s}");
    assert!(!s.contains("Album-a") && !s.contains("one — "), "{s}");
    let s = render(&a, 50, 20);
    assert!(s.contains("one — Artist-a") && !s.contains("1:01"), "{s}");
}

#[test]
fn a_long_text_is_cut_and_does_not_push_the_next_column() {
    let mut a = app();
    a.results = vec![
        song("one", "Artist-a", "Album-a", 61_000),
        song(&"long ".repeat(30), "Artist-b", "Album-b", 62_000),
        song(&"長い名前".repeat(20), "Artist-c", "Album-c", 63_000),
    ];
    for w in [60, 61, 89, 90, 101] {
        let s = render(&a, w, 20);
        let at = column_of(&s, "Artist-a");
        assert_eq!(at, column_of(&s, "Artist-b"), "{w}: {s}");
        assert_eq!(at, column_of(&s, "Artist-c"), "{w}: {s}");
        assert_eq!(s.matches('…').count(), 2, "{w}: {s}");
        assert!(s.contains("1:03"), "{w}: {s}");
    }
}

#[test]
fn a_column_that_no_row_fills_is_left_out() {
    // The tracks of an album do not say which album; an older daemon does not send the length.
    let mut a = app();
    let mut row = song(&"x".repeat(60), "Artist-a", "", 0);
    (row.album, row.duration_ms) = (None, None);
    a.results = vec![row.clone()];
    let with_artist = render(&a, 100, 20);
    row.detail = None;
    a.results = vec![row];
    let alone = render(&a, 100, 20);
    // The name is cut only when there is another column to keep near.
    assert_eq!(column_of(&with_artist, "Artist-a"), 48, "{with_artist}");
    assert!(alone.contains(&"x".repeat(60)), "{alone}");
}

#[test]
fn a_filter_does_not_move_the_columns() {
    use crate::tui::app::Browse;
    let mut a = App::new();
    a.tab = Tab::Library;
    a.handle_key(KeyEvent::from(KeyCode::Char('S')));
    let mut bare = song("bare", "Artist-b", "", 1_000);
    bare.album = None;
    let rows = vec![song("full", "Artist-a", "Album-a", 6_000_000), bare];
    a.on_browse_items(a.last_search_id, Browse::SavedTracks, "", Ok(rows), None);
    let before = column_of(&render(&a, 100, 20), "Artist-b");
    a.handle_key(KeyEvent::from(KeyCode::Char('v')));
    for c in "bare".chars() {
        a.handle_key(KeyEvent::from(KeyCode::Char(c)));
    }
    let s = render(&a, 100, 20);
    assert!(!s.contains("Album-a"), "{s}");
    assert_eq!(before, column_of(&s, "Artist-b"), "{s}");
}

#[test]
fn the_queue_has_the_same_columns() {
    let mut a = app();
    a.tab = Tab::Queue;
    a.view.queue[0].duration_ms = 61_000;
    a.view.queue[0].album = Some("Album-q".into());
    let s = render(&a, 100, 20);
    assert!(s.contains("next one ") && s.contains("Album-q"), "{s}");
    assert_eq!(
        column_of(&s, "Album-q") + "Album-q".len() + 3,
        column_of(&s, "1:01")
    );
    // A length of zero means that it is not known.
    a.view.queue[0].duration_ms = 0;
    assert!(!render(&a, 100, 20).contains("0:00"));
}

// ---- Changing a playlist ----

#[test]
fn the_question_before_a_removal_shows_the_track_and_the_keys() {
    use crate::tui::app::Removal;
    let mut a = app();
    a.mode = Mode::Confirm;
    a.removal = Some(Removal {
        id: "p1".into(),
        uri: "spotify:track:1".into(),
        name: "long name ".repeat(12) + "end",
    });
    let s = render(&a, 80, 20);
    assert!(s.contains("Remove from the playlist?"), "{s}");
    assert!(s.contains("end"), "a long name is wrapped: {s}");
    assert!(s.contains("y Remove") && s.contains("Esc Cancel"), "{s}");
    for (w, h) in [(1, 1), (3, 4), (20, 8)] {
        render(&a, w, h);
    }
}

#[test]
fn the_name_of_a_new_playlist_is_shown_while_it_is_typed() {
    let mut a = app();
    a.tab = Tab::Library;
    a.handle_key(KeyEvent::from(KeyCode::Char('N')));
    for c in "夜 walk".chars() {
        a.handle_key(KeyEvent::from(KeyCode::Char(c)));
    }
    let s = render(&a, 80, 20);
    assert!(s.contains("New private playlist: 夜 walk▏"), "{s}");
    assert!(s.contains("Enter Create"), "{s}");
}

// ---- The sleep timer ----

#[test]
fn the_status_line_says_when_the_sleep_timer_pauses() {
    let mut a = app();
    let with = |a: &mut App, sleep: serde_json::Value| {
        let mut st = state();
        st["sleep"] = sleep;
        a.set_state(&st);
        render(a, 100, 20)
    };
    assert!(!with(&mut a, json!(null)).contains("Sleep"));
    let until = |ms: u64| json!({"until_ms": 11_000 + ms});
    for (left_ms, want) in [
        (30 * 60_000, "Sleep: 30 min"),
        (29 * 60_000 + 1, "Sleep: 30 min"),
        (500, "Sleep: 1 min"),
        // The time is up and the daemon is still at it.
        (0, "Sleep: 1 min"),
    ] {
        let s = with(&mut a, until(left_ms));
        assert!(s.contains(want), "{left_ms}: {s}");
    }
    assert!(with(&mut a, json!({"track": true})).contains("Sleep: end of the track"));
}

#[test]
fn the_choice_of_the_sleep_timer_is_drawn() {
    let mut a = app();
    a.handle_key(KeyEvent::from(KeyCode::Char('z')));
    let s = render(&a, 80, 20);
    for want in [
        "> 15 min",
        "90 min",
        "End of the track",
        "Off",
        "Enter Confirm",
    ] {
        assert!(s.contains(want), "{want}: {s}");
    }
    for (w, h) in [(1, 1), (10, 3), (20, 8)] {
        render(&a, w, h);
    }
}

// ---- The mini view ----

fn mini(w: u16, h: u16) -> (App, Vec<String>) {
    let mut a = app();
    a.term_size = (w, h);
    a.mini = true;
    let rows = lines(&a, w, h);
    (a, rows)
}

fn lines(a: &App, w: u16, h: u16) -> Vec<String> {
    render(a, w, h).split('\n').map(str::to_string).collect()
}

#[test]
fn the_mini_view_shows_as_much_as_fits() {
    let (_, r) = mini(70, 10);
    assert!(
        r[0].starts_with("▶ rise — Origa, B") && r[0].ends_with("Spotify"),
        "{r:?}"
    );
    assert!(r[1].contains("1:00 / 3:20"), "{r:?}");
    assert!(r[2].contains("cueferry-soloist  Volume 40%"), "{r:?}");
    assert!(
        r[3].contains("space Play/Pause") && r[3].contains("M Full view"),
        "{r:?}"
    );
    assert!(r[4..].iter().all(|l| l.trim().is_empty()), "{r:?}");
    let (_, r) = mini(70, 3);
    assert!(
        r[1].contains("1:00") && r[2].contains("Volume 40%"),
        "{r:?}"
    );
    let (_, r) = mini(70, 2);
    assert!(
        r[0].ends_with("Spotify") && r[1].contains("1:00 / 3:20"),
        "{r:?}"
    );
    let (_, r) = mini(70, 1);
    assert!(
        r[0].starts_with("▶ rise") && r[0].ends_with("1:00 / 3:20"),
        "{r:?}"
    );
    assert!(r[0].contains("Spotify"), "{r:?}");
    // Narrow: the title is cut, the time stays.
    let (_, r) = mini(20, 1);
    assert_eq!(r[0], "▶ rise…  1:00 / 3:20");
}

#[test]
fn a_very_short_terminal_shows_the_mini_view_by_itself() {
    let mut a = app();
    for h in 1..=5 {
        a.term_size = (60, h);
        let r = lines(&a, 60, h);
        assert!(r[0].starts_with("▶ rise"), "{h}: {r:?}");
        assert!(!r.concat().contains("Library"), "{h}: {r:?}");
        // There is no full view to go to.
        assert!(!r.concat().contains("Full view"), "{h}: {r:?}");
    }
    a.term_size = (60, 6);
    assert!(lines(&a, 60, 6).concat().contains("Library"));
}

#[test]
fn the_mini_view_says_messages_and_the_sleep_timer_on_its_last_row() {
    for (h, last) in [(1, 0), (2, 1), (3, 2), (4, 3), (9, 3)] {
        let (mut a, _) = mini(60, h);
        a.message = Some(crate::tui::message::Message::error("broken".into()));
        assert!(lines(&a, 60, h)[last].contains("✗ broken"), "{h}");
        a.message = None;
        a.handle_key(KeyEvent::from(KeyCode::Char('z')));
        a.handle_key(KeyEvent::from(KeyCode::Down));
        let r = lines(&a, 60, h);
        assert!(
            r[last].contains("Sleep timer") && r[last].contains("30 min"),
            "{r:?}"
        );
    }
    let (mut a, _) = mini(60, 4);
    a.view.sleep = Some(Sleep::At(a.now_ms + 24 * 60_000));
    assert!(lines(&a, 60, 4)[2].contains("Sleep: 24 min"));
    a.link = Link::Disconnected;
    let r = lines(&a, 60, 4);
    assert!(
        !r[3].contains("Play/Pause") && !r[3].trim().is_empty(),
        "{r:?}"
    );
}

#[test]
fn the_mini_view_draws_at_any_size() {
    for h in 0..8 {
        for w in 0..30 {
            let (mut a, _) = mini(w, h);
            a.blocker = Some(Blocker::NotLoggedIn);
            render(&a, w, h);
            a.view.track = None;
            a.blocker = None;
            render(&a, w, h);
        }
    }
}

#[test]
fn the_mini_view_tells_what_blocks_playback() {
    let (mut a, _) = mini(70, 4);
    a.blocker = Some(Blocker::NotLoggedIn);
    let (what, next) = guide_text(Blocker::NotLoggedIn);
    let r = lines(&a, 70, 4);
    assert!(
        r[0].contains(&what[..10]) && r[1].contains(&next[..10]),
        "{r:?}"
    );
    assert!(!r[0].contains("Spotify "), "{r:?}");
}

// ---- The queue beside the list ----

/// The Home tab with one album, on a terminal of this size.
fn wide(w: u16, h: u16) -> App {
    let mut a = app();
    a.term_size = (w, h);
    a.tab = Tab::Home;
    a.home = vec![Item {
        name: "Album A".into(),
        uri: "spotify:album:1".into(),
        detail: Some("Artist".into()),
        album: None,
        artist: None,
        position: None,
        duration_ms: None,
    }];
    a
}

fn press(a: &mut App, c: char) {
    assert_eq!(a.handle_key(KeyEvent::from(KeyCode::Char(c))), None, "{c}");
}

/// Where the queue starts (the column of the line before it), if it is beside the list.
fn queue_at(a: &App) -> Option<usize> {
    let (w, h) = a.term_size;
    let r = lines(a, w, h);
    let title = r.iter().find(|l| l.contains("│ 3 Queue"))?;
    let row = r.iter().find(|l| l.contains("│ next one — C"));
    assert!(row.is_some(), "the title comes with the rows: {r:?}");
    title.chars().position(|c| c == '│')
}

#[test]
fn a_wide_terminal_shows_the_queue_beside_the_list() {
    // The list keeps 90 columns, so that it has the album, and a space parts it from the line. The queue takes the
    // rest, up to 60. The list never takes more than 120, so the queue stays near it.
    for (w, want) in [
        (80, None),
        (130, None),
        (131, Some(91)),
        (150, Some(101)),
        (240, Some(121)),
    ] {
        assert_eq!(queue_at(&wide(w, 24)), want, "{w}");
    }
}

#[test]
fn the_queue_is_beside_every_tab_but_its_own() {
    for tab in Tab::ALL {
        let mut a = wide(140, 24);
        a.tab = tab;
        assert_eq!(queue_at(&a).is_some(), tab != Tab::Queue, "{tab:?}");
    }
}

#[test]
fn w_shows_and_hides_the_queue_beside_the_list() {
    let mut a = wide(140, 24);
    press(&mut a, 'W');
    assert_eq!(queue_at(&a), None);
    press(&mut a, 'W');
    assert!(queue_at(&a).is_some());
    // From 100 columns on, there is room when it is asked for.
    let mut a = wide(100, 24);
    assert_eq!(queue_at(&a), None);
    press(&mut a, 'W');
    assert_eq!(queue_at(&a), Some(61));
    // The choice stays while the terminal is too narrow for it.
    a.term_size = (99, 24);
    assert_eq!(queue_at(&a), None);
    a.term_size = (100, 24);
    assert!(queue_at(&a).is_some());
}

#[test]
fn w_says_when_the_terminal_is_too_narrow() {
    let mut a = wide(99, 24);
    press(&mut a, 'W');
    let said = a.message.take().expect("a message");
    assert!(said.contains("100"), "{}", &*said);
    a.term_size = (120, 24);
    assert_eq!(queue_at(&a), None, "nothing was chosen");
}

#[test]
fn w_does_nothing_where_the_queue_is_not_beside_a_list() {
    // On the Queue tab, and in the mini view.
    let mut a = wide(140, 24);
    a.tab = Tab::Queue;
    press(&mut a, 'W');
    a.tab = Tab::Home;
    a.mini = true;
    assert_eq!(queue_at(&a), None);
    press(&mut a, 'W');
    a.mini = false;
    assert!(queue_at(&a).is_some());
}

#[test]
fn the_queue_beside_the_list_says_why_it_is_empty() {
    let mut a = wide(140, 24);
    a.view.queue.clear();
    let own = |a: &mut App| {
        a.tab = Tab::Queue;
        let r = lines(a, 140, 24);
        a.tab = Tab::Home;
        // Its first words: the text can be wrapped beside the list.
        r[5].trim().chars().take(20).collect::<String>()
    };
    for control in ["", "remote"] {
        a.view.control = control.into();
        let text = own(&mut a);
        assert!(!text.is_empty());
        let r = lines(&a, 140, 24).join("\n");
        assert!(r.contains(&format!("│ {text}")), "{text}: {r}");
    }
}

#[test]
fn a_long_row_beside_the_list_is_cut_and_only_what_fits_is_shown() {
    let mut a = wide(131, 12);
    let mut t = a.view.queue[0].clone();
    t.name = "長い曲名".repeat(10);
    a.view.queue = vec![t; 50];
    let r = lines(&a, 131, 12);
    let cut = r.iter().filter(|l| l.contains("│ 長い") && l.contains('…'));
    // 12 rows less the player, the tabs, the queue's title and the two rows at the bottom.
    assert_eq!(
        cut.count(),
        12 - usize::from(player_height(12)) - 4,
        "{r:?}"
    );
}

#[test]
fn the_queue_beside_the_list_draws_at_any_size() {
    for w in (1..=300).step_by(7) {
        for h in [6, 7, 12, 40] {
            let mut a = wide(w, h);
            press(&mut a, 'W');
            render(&a, w, h);
            press(&mut a, 'W');
            render(&a, w, h);
        }
    }
}

// ---- What a row is, and whether it opens ----

fn of_kind(kind: &str, name: &str) -> Item {
    let mut i = song(name, "Artist-a", "", 0);
    i.uri = format!("spotify:{kind}:{name}");
    (i.album, i.duration_ms) = (None, None);
    i
}

#[test]
fn a_row_that_opens_says_what_it_is() {
    let mut a = app();
    a.results = vec![
        song("s-one", "Artist-a", "Album-a", 61_000),
        of_kind("album", "a-one"),
        of_kind("artist", "r-one"),
        of_kind("playlist", "p-one"),
    ];
    for w in [40, 59, 60, 100, 200] {
        let s = render(&a, w, 20);
        let row = |name: &str| s.lines().find(|l| l.contains(name)).unwrap().to_string();
        assert!(row("a-one").contains("Album ›"), "{w}: {s}");
        assert!(row("r-one").contains("Artist ›"), "{w}: {s}");
        assert!(row("p-one").contains("Playlist ›"), "{w}: {s}");
        assert!(!row("s-one").contains('›'), "{w}: {s}");
    }
    // A long name does not push it off the row.
    a.results = vec![of_kind("album", &"long ".repeat(30))];
    for w in [40, 59, 60, 100] {
        assert!(render(&a, w, 20).contains("Album ›"), "{w}");
    }
}

#[test]
fn home_says_that_its_rows_are_albums() {
    let s = render(&wide(100, 20), 100, 20);
    let row = s.lines().find(|l| l.contains("Album A")).unwrap();
    assert!(row.contains("Album ›"), "{s}");
}

#[test]
fn the_library_marks_the_rows_that_open() {
    use crate::tui::app::Playlist;
    let mut a = app();
    a.handle_key(KeyEvent::from(KeyCode::Char('4')));
    let list = |name: &str, readable| Playlist {
        id: name.into(),
        name: name.into(),
        total_items: Some(3),
        readable: Some(readable),
    };
    a.on_playlists(vec![list("mine", true), list("theirs", false)], None);
    let s = render(&a, 100, 20);
    let row = |name: &str| s.lines().find(|l| l.contains(name)).unwrap();
    assert!(
        row("Liked Songs").contains('›') && row("mine").contains('›'),
        "{s}"
    );
    assert!(!row("theirs").contains('›'), "{s}");
    // The same playlist in the search results does not promise more.
    a.tab = Tab::Search;
    a.results = vec![of_kind("playlist", "mine"), of_kind("playlist", "theirs")];
    let s = render(&a, 100, 20);
    let row = |name: &str| s.lines().find(|l| l.contains(name)).unwrap();
    assert!(row("mine").contains("Playlist ›"), "{s}");
    assert!(
        row("theirs").contains("[play only]") && !row("theirs").contains('›'),
        "{s}"
    );
}

#[test]
fn the_hints_are_for_the_selected_row() {
    let mut a = app();
    a.tab = Tab::Search;
    a.results = vec![
        song("sone", "Artist-a", "Album-a", 61_000),
        of_kind("album", "aone"),
    ];
    let hints = |a: &App| crate::tui::actions::hint_row(a);
    let of = |a: &App, k: &str| hints(a).into_iter().find(|h| h.0 == k).map(|h| h.1);
    assert_eq!(of(&a, "o"), Some("Open album"));
    assert!(of(&a, "a").is_some() && of(&a, "P").is_some());
    a.selected = 1;
    assert_eq!(of(&a, "o"), Some("Open"));
    assert_eq!((of(&a, "a"), of(&a, "P")), (None, None));
    assert!(of(&a, "Enter").is_some());
}

// ---- The color ----

/// The foreground of the first cell of `text` on screen, and whether it is reversed.
fn look_of(a: &App, text: &str) -> (Color, bool) {
    let (w, h) = (100, 24);
    let screen = render(a, w, h);
    let y = screen.lines().position(|l| l.contains(text)).unwrap();
    let line = screen.lines().nth(y).unwrap();
    let x = Span::raw(line[..line.find(text).unwrap()].to_string()).width();
    let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
    term.draw(|f| draw(f, a)).unwrap();
    let cell = &term.backend().buffer()[(x as u16, y as u16)];
    (cell.fg, cell.modifier.contains(Modifier::REVERSED))
}

/// The playing title, the open tab and the selected row.
fn looks(a: &App) -> [(Color, bool); 3] {
    ["rise", "1 Home", "Album A"].map(|t| look_of(a, t))
}

const STANDARD: [(Color, bool); 3] = [
    (Color::Cyan, false),
    (Color::Reset, true),
    (Color::Reset, true),
];

#[test]
fn the_colors_stay_as_they_are_until_one_is_chosen() {
    assert_eq!(looks(&wide(100, 24)), STANDARD);
}

#[test]
fn the_color_list_shows_a_color_while_the_cursor_is_on_it() {
    let mut a = wide(100, 24);
    press(&mut a, 'T');
    let s = render(&a, 100, 24);
    for name in [
        "Standard",
        "Cyan",
        "Green",
        "Blue",
        "Purple",
        "Orange",
        "Monochrome",
    ] {
        assert!(s.contains(name), "{name}: {s}");
    }
    assert!(s.contains("* 1  Standard"), "{s}");
    assert_eq!(look_of(&a, "rise"), (Color::Cyan, false));
    press(&mut a, 'j');
    press(&mut a, 'j');
    assert_eq!(look_of(&a, "rise"), (Color::Green, false));
    assert_eq!(look_of(&a, "1 Home"), (Color::Green, true));
    // The cursor of the list has it too.
    assert_eq!(look_of(&a, "3  Green"), (Color::Green, true));
    // `Esc` goes back to what was there.
    assert_eq!(a.handle_key(KeyEvent::from(KeyCode::Esc)), None);
    assert_eq!(looks(&a), STANDARD);
}

#[test]
fn a_chosen_color_is_on_the_title_the_tab_and_the_row() {
    let mut a = wide(100, 24);
    press(&mut a, 'T');
    assert!(a.handle_key(KeyEvent::from(KeyCode::Char('5'))).is_some());
    let purple = Color::Magenta;
    assert_eq!(looks(&a), [(purple, false), (purple, true), (purple, true)]);
    // And back to the standard.
    press(&mut a, 'T');
    assert!(render(&a, 100, 24).contains("* 5  Purple"));
    assert!(a.handle_key(KeyEvent::from(KeyCode::Char('1'))).is_some());
    assert_eq!(looks(&a), STANDARD);
}

#[test]
fn high_contrast_wins_over_the_color_and_the_list_says_so() {
    let mut a = wide(100, 24);
    a.high_contrast = true;
    let before = looks(&a);
    press(&mut a, 'T');
    assert!(render(&a, 100, 24).contains("CUEFERRY_CONTRAST"));
    a.handle_key(KeyEvent::from(KeyCode::Char('3')));
    assert_eq!(looks(&a), before);
}

#[test]
fn what_is_typed_has_the_chosen_color() {
    let mut a = wide(100, 24);
    press(&mut a, 'T');
    a.handle_key(KeyEvent::from(KeyCode::Char('3')));
    a.tab = Tab::Library;
    press(&mut a, 'v');
    press(&mut a, 'x');
    assert_eq!(look_of(&a, "Filter: x"), (Color::Green, false));
}

#[test]
fn a_color_of_ones_own_is_in_the_list_too() {
    use crate::tui::color::Scheme;
    let mut a = wide(100, 24);
    let own = Scheme::Custom(0x88, 0xc0, 0xd0);
    (a.scheme, a.custom_scheme) = (own, Some(own));
    assert_eq!(looks(&a)[0], (Color::Rgb(0x88, 0xc0, 0xd0), false));
    press(&mut a, 'T');
    assert!(render(&a, 100, 24).contains("* 8  #88c0d0"));
    // Another one can be tried without losing it.
    let choose = |a: &mut App, c| a.handle_key(KeyEvent::from(KeyCode::Char(c)));
    assert_eq!(choose(&mut a, '3'), Some(Cmd::SaveColor(Scheme::Green)));
    press(&mut a, 'T');
    assert_eq!(choose(&mut a, '8'), Some(Cmd::SaveColor(own)));
}
