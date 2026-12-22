//! Tests of changing playlists (`edit.rs`).

use super::*;

const FIRST_PLAYLIST: usize = Browse::LIBRARY.len();

fn press(a: &mut App, c: char) -> Option<Cmd> {
    a.handle_key(KeyEvent::from(KeyCode::Char(c)))
}

fn row(name: &str, position: u32) -> Item {
    Item {
        name: name.into(),
        uri: format!("spotify:track:{name}"),
        detail: None,
        album: None,
        artist: None,
        position: Some(position),
        duration_ms: None,
    }
}

fn playlist(id: &str) -> Playlist {
    Playlist {
        id: id.into(),
        name: format!("name of {id}"),
        total_items: Some(3),
        readable: Some(true),
    }
}

/// The Library with the playlist `p1` opened.
fn opened(rows: Vec<Item>, more: Option<More>) -> App {
    let mut a = App::new();
    press(&mut a, '4');
    a.on_playlists(vec![playlist("p1"), playlist("p2")], None);
    a.selected = FIRST_PLAYLIST;
    open(&mut a, rows, more);
    a
}

fn open(a: &mut App, rows: Vec<Item>, more: Option<More>) {
    let Some(Cmd::OpenPlaylist { token, name, .. }) = a.handle_key(KeyCode::Enter.into()) else {
        panic!("the playlist should open");
    };
    a.on_playlist_items(token, &name, Ok(rows), more);
}

fn abc() -> App {
    opened(vec![row("a", 0), row("b", 1), row("c", 2)], None)
}

fn more(at: u32, total: u32) -> Option<More> {
    let source = Source::Playlist("p1".into());
    Some(More::new(source, Next::Offset(at), Some(total)))
}

/// The rows on screen as `name@position`.
fn shown(a: &App) -> Vec<String> {
    let rows = a.shown_items().unwrap();
    rows.iter()
        .map(|i| format!("{}@{}", i.name, i.position.unwrap()))
        .collect()
}

fn moved(name: &str, from: u32, to: u32) -> Option<Cmd> {
    Some(Cmd::Edit(Edit::Move {
        id: "p1".into(),
        uri: format!("spotify:track:{name}"),
        from,
        to,
    }))
}

fn removed(name: &str) -> Option<Cmd> {
    Some(Cmd::Edit(Edit::Remove {
        id: "p1".into(),
        uri: format!("spotify:track:{name}"),
        name: name.into(),
    }))
}

/// Let the time pass after which a run of moves is sent.
fn wait(a: &mut App) -> Option<Cmd> {
    a.now_ms += edit::SAVE_AFTER_MS;
    a.on_edit_tick()
}

fn reload() -> Option<Cmd> {
    Some(Cmd::ReloadPlaylist("p1".into()))
}

#[test]
fn a_run_of_moves_is_shown_at_once_and_sent_as_one() {
    let mut a = abc();
    assert_eq!(press(&mut a, 'J'), None);
    assert_eq!(shown(&a), ["b@0", "a@1", "c@2"]);
    assert_eq!(a.selected, 1, "the cursor stays on the track");
    assert_eq!(a.on_edit_tick(), None, "not while the keys are pressed");
    press(&mut a, 'J');
    assert_eq!(shown(&a), ["b@0", "c@1", "a@2"]);
    press(&mut a, 'J');
    assert_eq!(a.selected, 2, "it stops at the end");
    assert_eq!(wait(&mut a), moved("a", 0, 2));
    assert_eq!(wait(&mut a), None, "sent once");
    assert_eq!(a.on_edited(Ok(())), None);
    press(&mut a, 'K');
    assert_eq!(shown(&a), ["b@0", "a@1", "c@2"]);
    assert_eq!(wait(&mut a), moved("a", 2, 1));
}

#[test]
fn a_move_that_ends_where_it_began_is_not_sent() {
    let mut a = abc();
    press(&mut a, 'J');
    press(&mut a, 'K');
    assert_eq!(shown(&a), ["a@0", "b@1", "c@2"]);
    assert_eq!(wait(&mut a), None);
}

#[test]
fn a_move_counts_the_rows_that_are_left_out() {
    // The row at 1 cannot be read, so it is not on screen.
    let mut a = opened(vec![row("a", 0), row("b", 2), row("c", 3)], None);
    press(&mut a, 'J');
    assert_eq!(shown(&a), ["b@1", "a@2", "c@3"]);
    assert_eq!(wait(&mut a), moved("a", 0, 2));
    a.on_edited(Ok(()));
    let mut a = opened(vec![row("a", 0), row("b", 2), row("c", 3)], None);
    a.selected = 1;
    press(&mut a, 'K');
    assert_eq!(shown(&a), ["b@0", "a@1", "c@3"]);
    assert_eq!(wait(&mut a), moved("b", 2, 0));
}

#[test]
fn one_change_is_sent_at_a_time() {
    let mut a = abc();
    press(&mut a, 'J');
    a.selected = 2;
    // Another row: the first run is sent, and this one waits for its answer.
    assert_eq!(press(&mut a, 'K'), moved("a", 0, 1));
    assert_eq!(shown(&a), ["b@0", "c@1", "a@2"]);
    assert_eq!(wait(&mut a), None);
    // A third one has to wait too: nothing moves on screen.
    a.selected = 0;
    assert_eq!(press(&mut a, 'J'), None);
    assert_eq!(shown(&a), ["b@0", "c@1", "a@2"]);
    assert!(a.message.is_some());
    a.on_edited(Ok(()));
    assert_eq!(a.on_edit_tick(), moved("c", 2, 1));
}

#[test]
fn a_failed_move_drops_what_was_built_on_it_and_reads_the_list_again() {
    let mut a = abc();
    press(&mut a, 'J');
    wait(&mut a);
    press(&mut a, 'J');
    press(&mut a, 'x');
    assert_eq!(a.on_edited(Err("nope".into())), reload());
    assert_eq!((a.mode, &a.removal), (Mode::Normal, &None));
    assert!(a.message.as_ref().unwrap().contains("nope"));
    // No change to a list that is not known to be right.
    assert_eq!(press(&mut a, 'J'), None);
    assert_eq!(wait(&mut a), None);
    a.on_reloaded("p1", Ok(vec![row("c", 0), row("a", 1)]), None);
    assert_eq!(shown(&a), ["c@0", "a@1"]);
    assert_eq!(a.selected, 1);
    press(&mut a, 'K');
    assert_eq!(wait(&mut a), moved("a", 1, 0));
}

#[test]
fn after_a_failed_reload_the_next_change_reads_again_first() {
    let mut a = abc();
    press(&mut a, 'J');
    wait(&mut a);
    a.on_edited(Err("nope".into()));
    a.on_reloaded("p1", Err("down".into()), None);
    for k in ['J', 'x'] {
        assert_eq!(press(&mut a, k), reload(), "{k}");
        assert_eq!(a.mode, Mode::Normal);
        a.on_reloaded("p1", Err("down".into()), None);
    }
    press(&mut a, 'K');
    a.on_reloaded("p1", Ok(vec![row("a", 0), row("b", 1)]), None);
    a.selected = 0;
    assert_eq!(press(&mut a, 'J'), None);
    assert_eq!(wait(&mut a), moved("a", 0, 1));
}

#[test]
fn a_closed_list_is_still_saved_and_not_opened_again() {
    let mut a = abc();
    press(&mut a, 'J');
    a.handle_key(KeyCode::Esc.into());
    assert_eq!(wait(&mut a), moved("a", 0, 1));
    assert_eq!(a.on_edited(Err("nope".into())), None);
    assert!(!a.list_open());
    // Quitting sends what was not sent.
    let mut a = abc();
    press(&mut a, 'J');
    assert_eq!(a.take_unsaved(), moved("a", 0, 1));
    assert_eq!(a.take_unsaved(), None);
}

#[test]
fn a_list_opened_while_a_change_is_on_its_way_is_read_again_before_it_is_changed() {
    let mut a = abc();
    press(&mut a, 'J');
    a.handle_key(KeyCode::Esc.into());
    a.selected = FIRST_PLAYLIST;
    open(&mut a, vec![row("a", 0), row("b", 1)], None);
    assert_eq!(wait(&mut a), moved("a", 0, 1));
    a.on_edited(Ok(()));
    assert_eq!(press(&mut a, 'J'), reload());
}

#[test]
fn removing_asks_first_and_only_y_does_it() {
    let mut a = abc();
    a.selected = 1;
    for no in [KeyCode::Esc, KeyCode::Char('n'), KeyCode::Char('q')] {
        assert_eq!(press(&mut a, 'x'), None);
        assert_eq!(a.mode, Mode::Confirm);
        for other in [KeyCode::Enter, KeyCode::Char('x'), KeyCode::Char(' ')] {
            assert_eq!(a.handle_key(other.into()), None);
            assert_eq!(a.mode, Mode::Confirm);
        }
        assert_eq!(a.handle_key(no.into()), None);
        assert_eq!((a.mode, &a.removal), (Mode::Normal, &None));
    }
    press(&mut a, 'x');
    assert_eq!(press(&mut a, 'y'), removed("b"));
    assert_eq!(a.mode, Mode::Normal);
    assert_eq!(shown(&a).len(), 3, "the row stays until it is done");
    for k in ['J', 'x'] {
        assert_eq!(press(&mut a, k), None, "{k} waits for the answer");
        assert_eq!(a.mode, Mode::Normal);
    }
    assert_eq!(a.on_edited(Ok(())), None);
    assert_eq!(shown(&a), ["a@0", "c@1"]);
    assert_eq!(a.selected, 1);
    a.handle_key(KeyCode::Esc.into());
    assert_eq!(a.playlists[0].total_items, Some(2));
}

#[test]
fn every_copy_goes_and_the_question_says_so() {
    let rows = vec![row("a", 0), row("b", 1), row("a", 2), row("c", 3)];
    let mut a = opened(rows, more(50, 60));
    a.selected = 3;
    press(&mut a, 'x');
    assert_eq!(a.removal_notes().len(), 1, "only the part not read yet");
    press(&mut a, 'n');
    a.selected = 2;
    press(&mut a, 'x');
    let notes = a.removal_notes();
    assert!(notes.len() == 2 && notes[0].contains('2'), "{notes:?}");
    press(&mut a, 'y');
    a.on_edited(Ok(()));
    assert_eq!(shown(&a), ["b@0", "c@1"]);
    assert_eq!(a.selected, 1, "on the row that followed");
    // The rest of the list moved up by as many rows.
    let rest = a.more_here().unwrap();
    assert_eq!((rest.next(), rest.total()), (&Next::Offset(48), Some(58)));
}

#[test]
fn no_page_is_read_while_a_change_is_not_saved() {
    let rows: Vec<Item> = (0..5).map(|n| row(&format!("t{n}"), n)).collect();
    let mut a = opened(rows, more(5, 20));
    let Some(Cmd::LoadMore { token, .. }) = press(&mut a, 'j') else {
        panic!("the next page should be asked for");
    };
    press(&mut a, 'J');
    // The page was asked for before the move: it is dropped.
    a.on_more(token, Ok((Rows::Items(vec![row("late", 5)]), None)));
    assert_eq!(shown(&a).len(), 5);
    assert_eq!(press(&mut a, 'j'), None);
    let Some(Cmd::Edit(_)) = wait(&mut a) else {
        panic!("the move should be sent");
    };
    assert_eq!(press(&mut a, 'j'), None);
    a.on_edited(Ok(()));
    assert!(matches!(press(&mut a, 'j'), Some(Cmd::LoadMore { .. })));
}

#[test]
fn moving_past_what_was_read_reads_on_first() {
    let mut a = opened(vec![row("a", 0), row("b", 1)], more(2, 20));
    a.selected = 1;
    assert!(matches!(press(&mut a, 'J'), Some(Cmd::LoadMore { .. })));
    assert_eq!(shown(&a), ["a@0", "b@1"]);
}

#[test]
fn a_filtered_list_is_not_reordered_but_a_row_can_be_removed() {
    let mut a = abc();
    press(&mut a, 'v');
    press(&mut a, 'b');
    a.handle_key(KeyCode::Enter.into());
    assert_eq!(press(&mut a, 'J'), None);
    assert_eq!(shown(&a), ["a@0", "b@1", "c@2"]);
    assert!(a.message.is_some());
    press(&mut a, 'x');
    assert_eq!(press(&mut a, 'y'), removed("b"));
}

#[test]
fn only_an_opened_playlist_can_be_changed() {
    let mut a = App::new();
    press(&mut a, '4');
    let Some(Cmd::OpenBrowse { token, kind, .. }) = press(&mut a, 'S') else {
        panic!("Liked Songs should open");
    };
    a.on_browse_items(token, kind, "", Ok(vec![row("a", 0), row("b", 1)]), None);
    for k in ['J', 'K', 'x'] {
        assert_eq!(press(&mut a, k), None);
        assert_eq!(a.mode, Mode::Normal, "{k}");
    }
    assert_eq!(shown(&a), ["a@0", "b@1"]);
    // A local file has no URI that Spotify takes.
    let mut local = row("a", 0);
    local.uri = "spotify:local:x:y:z:1".into();
    let mut a = opened(vec![local], None);
    press(&mut a, 'x');
    assert_eq!(a.mode, Mode::Normal);
    assert!(a.message.is_some());
}

#[test]
fn the_same_playlist_in_another_tab_is_changed_too() {
    let mut a = abc();
    press(&mut a, '2');
    a.last_search_id += 1;
    let found = Item {
        uri: "spotify:playlist:p1".into(),
        ..row("p", 0)
    };
    a.on_search_kinds(a.last_search_id, vec![(a.kind, vec![found], None)]);
    let Some(Cmd::OpenPlaylist { token, .. }) = press(&mut a, 'o') else {
        panic!("the playlist should open");
    };
    let rows = vec![row("a", 0), row("b", 1), row("c", 2)];
    a.on_playlist_items(token, "p", Ok(rows), None);
    press(&mut a, 'J');
    wait(&mut a);
    a.on_edited(Ok(()));
    press(&mut a, 'x');
    press(&mut a, 'y');
    a.on_edited(Ok(()));
    assert_eq!(shown(&a), ["b@0", "c@1"]);
    press(&mut a, '4');
    // The key of a tab with an open list goes to that tab and keeps it.
    assert_eq!(shown(&a), ["b@0", "c@1"]);
}

#[test]
fn a_new_playlist_is_named_created_and_selected() {
    let mut a = App::new();
    press(&mut a, '4');
    a.on_playlists(vec![playlist("p1")], None);
    assert_eq!(press(&mut a, 'N'), None);
    assert_eq!(a.mode, Mode::NewPlaylist);
    // Letters are text, not keys.
    for c in " qx".chars() {
        assert_eq!(press(&mut a, c), None);
    }
    a.on_paste("y\nz");
    a.handle_key(KeyCode::Backspace.into());
    assert_eq!(a.new_name, " qxy ");
    let cmd = a.handle_key(KeyCode::Enter.into());
    assert_eq!(cmd, Some(Cmd::CreatePlaylist("qxy".into())));
    assert_eq!(a.mode, Mode::Normal);
    a.on_created(Ok(playlist("new")));
    assert_eq!(a.playlist_at(a.selected).unwrap().id, "new");
    assert_eq!(a.playlists.len(), 2);
    a.on_created(Err("nope".into()));
    assert!(a.message.as_ref().unwrap().is_error());
}

#[test]
fn a_new_playlist_without_a_name_is_not_created() {
    let mut a = App::new();
    press(&mut a, '4');
    for end in [KeyCode::Enter, KeyCode::Esc] {
        press(&mut a, 'N');
        assert_eq!(a.new_name, "", "the last name is gone");
        press(&mut a, ' ');
        assert_eq!(a.handle_key(end.into()), None);
        assert_eq!(a.mode, Mode::Normal);
    }
    // Only in the Library's own rows.
    press(&mut a, '2');
    press(&mut a, 'N');
    assert_eq!(a.mode, Mode::Normal);
}

#[test]
fn the_launcher_offers_the_changes_only_where_they_work() {
    let keys = |a: &App| -> Vec<&str> { a.menu_visible().iter().map(|m| m.key).collect() };
    let has = |a: &App, k: &str| keys(a).contains(&k);
    let mut a = abc();
    assert!(has(&a, "x") && has(&a, "J") && has(&a, "K") && !has(&a, "N"));
    a.handle_key(KeyCode::Esc.into());
    assert!(has(&a, "N") && !has(&a, "x") && !has(&a, "J"));
    let token = a.last_search_id + 1;
    press(&mut a, 'S');
    a.on_browse_items(token, Browse::SavedTracks, "", Ok(vec![row("a", 0)]), None);
    assert!(!has(&a, "x") && !has(&a, "J"));
}
