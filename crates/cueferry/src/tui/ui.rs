//! TUI drawing. It only reads the state (`App`) and does not change it.

use super::actions::mode_hint_rows;
use super::app::{App, Kind, Link, Mode, Tab};
use cueferry_i18n::{t, ts};
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Gauge, List, ListItem, ListState, Paragraph};

fn mmss(ms: u64) -> String {
    let s = ms / 1000;
    format!("{}:{:02}", s / 60, s % 60)
}

pub fn draw(f: &mut Frame, app: &App) {
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(6), // Now Playing
            Constraint::Length(1), // tabs
            Constraint::Min(1),    // body
            Constraint::Length(1), // status line (message, input field)
            Constraint::Length(2), // key hints (nano style)
        ])
        .split(f.area());
    draw_now_playing(f, app, rows[0]);
    draw_tabs(f, app, rows[1]);
    draw_body(f, app, rows[2]);
    draw_status(f, app, rows[3]);
    draw_help(f, app, rows[4]);
    if app.mode == Mode::Pick {
        draw_picker(f, app, rows[2]);
    }
    if app.mode == Mode::Menu {
        draw_menu(f, app, rows[2]);
    }
}

/// The launcher. Drawn over the body; on a short screen it takes the whole body.
fn draw_menu(f: &mut Frame, app: &App, area: Rect) {
    let entries = app.menu_visible();
    let keyw = entries
        .iter()
        .map(|m| app.keymap.show(m.key).chars().count())
        .max()
        .unwrap_or(0);
    let rows: Vec<ListItem> = entries
        .iter()
        .map(|m| ListItem::new(format!("{:<keyw$}  {}", app.keymap.show(m.key), m.label)))
        .collect();
    let width = area.width.min(60);
    let height = (rows.len() as u16 + 3)
        .min(area.height)
        .max(4.min(area.height));
    let rect = Rect {
        x: area.x + (area.width - width) / 2,
        y: area.y,
        width,
        height,
    };
    f.render_widget(Clear, rect);
    let block = Block::default()
        .borders(Borders::ALL)
        .title(t!("tui-menu-title", filter = app.menu.filter));
    let inner = block.inner(rect);
    f.render_widget(block, rect);
    let selected = app.menu.selected.min(rows.len().saturating_sub(1));
    render_list(f, inner, rows, selected, ts!("tui-menu-empty"));
}

/// The choice of playlist to add to. Drawn over the body.
fn draw_picker(f: &mut Frame, app: &App, area: Rect) {
    let Some(pick) = &app.picker else { return };
    let names: Vec<ListItem> = app
        .pick_candidates()
        .iter()
        .map(|p| ListItem::new(p.name.clone()))
        .collect();
    let width = area.width.min(60);
    let height = (names.len() as u16 + 2).min(area.height);
    let rect = Rect {
        x: area.x + (area.width - width) / 2,
        y: area.y,
        width,
        height,
    };
    f.render_widget(Clear, rect);
    let block = Block::default()
        .borders(Borders::ALL)
        .title(t!("tui-picker-title", title = pick.title));
    let inner = block.inner(rect);
    f.render_widget(block, rect);
    let selected = pick.selected.min(names.len().saturating_sub(1));
    render_list(f, inner, names, selected, ts!("tui-picker-empty"));
}

/// One line. The key name is reversed and the description is shown normally. Items that do not fit are dropped.
fn help_line(items: &[(String, &str)], width: u16) -> Line<'static> {
    let mut spans: Vec<Span> = Vec::new();
    let mut used = 0usize;
    for (key, label) in items {
        let k = Span::styled(
            key.to_string(),
            Style::default().add_modifier(Modifier::REVERSED),
        );
        let l = Span::raw(format!(" {label}  "));
        let w = k.width() + l.width();
        // The trailing margin need not fit.
        if used + w.saturating_sub(2) > width as usize {
            break;
        }
        used += w;
        spans.push(k);
        spans.push(l);
    }
    Line::from(spans)
}

fn draw_help(f: &mut Frame, app: &App, area: Rect) {
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(1); 2])
        .split(area);
    for (line, rect) in mode_hint_rows(app).iter().zip(rows.iter()) {
        // Show the keys the user rebound.
        let line: Vec<(String, &str)> =
            line.iter().map(|(k, d)| (app.keymap.show(k), *d)).collect();
        f.render_widget(Paragraph::new(help_line(&line, rect.width)), *rect);
    }
}

fn draw_now_playing(f: &mut Frame, app: &App, area: Rect) {
    let block = Block::default()
        .borders(Borders::ALL)
        .title(" Now Playing ");
    let inner = block.inner(area);
    f.render_widget(block, area);
    if inner.height == 0 || inner.width == 0 {
        return;
    }
    let lines = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(1); 4])
        .split(inner);
    let v = &app.view;
    let (title, sub) = match &v.track {
        Some(t) => {
            let mut s = t.artists.join(", ");
            if let Some(a) = &t.album {
                if !s.is_empty() {
                    s.push_str(" — ");
                }
                s.push_str(a);
            }
            let heart = match app.liked_of_playing() {
                Some(true) => "♥ ",
                Some(false) => "♡ ",
                None => "",
            };
            (format!("{heart}{}", t.name), s)
        }
        None => (ts!("tui-not-playing").to_string(), String::new()),
    };
    f.render_widget(
        Paragraph::new(Span::styled(
            title,
            Style::default().add_modifier(Modifier::BOLD),
        )),
        lines[0],
    );
    f.render_widget(Paragraph::new(sub), lines[1]);

    let pos = app.position_now();
    let dur = v.track.as_ref().map_or(0, |t| t.duration_ms);
    let ratio = if dur == 0 {
        0.0
    } else {
        (pos as f64 / dur as f64).clamp(0.0, 1.0)
    };
    f.render_widget(
        Gauge::default()
            .ratio(ratio)
            .label(format!("{} / {}", mmss(pos), mmss(dur)))
            .gauge_style(Style::default().fg(Color::Green)),
        lines[2],
    );

    let icon = match v.status.as_str() {
        "playing" => "▶",
        "paused" => "⏸",
        "buffering" => "…",
        _ => "■",
    };
    let repeat = match v.repeat.as_str() {
        "context" => ts!("tui-repeat-context"),
        "track" => ts!("tui-repeat-track"),
        _ => ts!("tui-repeat-off"),
    };
    let active = if v.is_active {
        ""
    } else {
        ts!("tui-device-inactive")
    };
    f.render_widget(
        Paragraph::new(t!(
            "tui-status-line",
            icon = icon,
            volume = v.volume,
            shuffle = if v.shuffle {
                ts!("cmd-on")
            } else {
                ts!("cmd-off")
            },
            repeat = repeat,
            device_name = if v.device_name.is_empty() {
                "-"
            } else {
                &v.device_name
            },
            active = active
        )),
        lines[3],
    );
}

/// The tabs (indexes into `labels`) that fit in `width`. Whole tabs are dropped, from the end, but never the active one.
fn visible_tabs(labels: &[&str], active: usize, width: u16) -> Vec<usize> {
    let w = |i: usize| Span::raw(format!(" {} ", labels[i])).width();
    let mut shown: Vec<usize> = (0..labels.len()).collect();
    while shown.iter().map(|&i| w(i)).sum::<usize>() > width as usize {
        // The last tab that is not the active one.
        let Some(pos) = shown.iter().rposition(|&i| i != active) else {
            break;
        };
        shown.remove(pos);
    }
    shown
}

fn draw_tabs(f: &mut Frame, app: &App, area: Rect) {
    let tabs = [
        (ts!("tui-tab-home"), Tab::Home),
        (ts!("tui-tab-search"), Tab::Search),
        (ts!("tui-tab-queue"), Tab::Queue),
        (ts!("tui-tab-library"), Tab::Library),
        (ts!("tui-tab-devices"), Tab::Devices),
    ];
    let labels: Vec<&str> = tabs.iter().map(|t| t.0).collect();
    let active = tabs.iter().position(|t| t.1 == app.tab).unwrap_or(0);
    let spans: Vec<Span> = visible_tabs(&labels, active, area.width)
        .into_iter()
        .map(|i| {
            let style = if i == active {
                Style::default().add_modifier(Modifier::REVERSED)
            } else {
                Style::default()
            };
            Span::styled(format!(" {} ", labels[i]), style)
        })
        .collect();
    f.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn draw_body(f: &mut Frame, app: &App, area: Rect) {
    // A list opened from this tab covers the tab's own content.
    if let Some(view) = app.list_view() {
        draw_list_view(f, app, view, area);
        return;
    }
    match app.tab {
        Tab::Search => {
            let parts = Layout::default()
                .direction(Direction::Vertical)
                .constraints([Constraint::Length(1), Constraint::Min(0)])
                .split(area);
            draw_kinds(f, app, parts[0]);
            let area = parts[1];
            let items: Vec<ListItem> = app
                .results
                .iter()
                .map(|it| {
                    let mut s = it.name.clone();
                    if let Some(d) = &it.detail {
                        s.push_str(" — ");
                        s.push_str(d);
                    }
                    ListItem::new(s)
                })
                .collect();
            render_list(f, area, items, app.selected, ts!("tui-press-to-search"));
        }
        Tab::Devices => {
            let items: Vec<ListItem> = app
                .devices
                .iter()
                .map(|d| {
                    let mark = if d.is_active { "*" } else { " " };
                    let vol = d.volume.map_or(String::new(), |v| format!(" {v}%"));
                    let locked = if d.is_restricted {
                        ts!("tui-tag-restricted")
                    } else {
                        ""
                    };
                    ListItem::new(format!("{mark} {} ({}){vol}{locked}", d.name, d.kind))
                })
                .collect();
            render_list(f, area, items, app.selected, ts!("tui-devices-none"));
        }
        Tab::Queue => {
            let items: Vec<ListItem> = app
                .view
                .queue
                .iter()
                .map(|t| {
                    let mut s = t.name.clone();
                    if !t.artists.is_empty() {
                        s.push_str(" — ");
                        s.push_str(&t.artists.join(", "));
                    }
                    ListItem::new(s)
                })
                .collect();
            // While another device is playing, the queue is not fetched (it is not empty).
            let empty = if app.view.control == "remote" {
                ts!("tui-queue-unavailable-remote")
            } else {
                ts!("tui-queue-empty")
            };
            render_list(f, area, items, app.selected, empty);
        }
        Tab::Home => {
            let items: Vec<ListItem> = app
                .home
                .iter()
                .map(|it| {
                    let mut s = it.name.clone();
                    if let Some(d) = &it.detail {
                        s.push_str(" — ");
                        s.push_str(d);
                    }
                    ListItem::new(s)
                })
                .collect();
            // One line that says what the tab can do (no request), then the albums.
            let parts = Layout::default()
                .direction(Direction::Vertical)
                .constraints([Constraint::Length(1), Constraint::Min(0)])
                .split(area);
            f.render_widget(
                Paragraph::new(fit_guide(ts!("tui-home-guide"), parts[0].width))
                    .style(Style::default().fg(Color::DarkGray)),
                parts[0],
            );
            let empty = if app.home_loading() {
                ts!("tui-home-loading")
            } else if app.home_failed() {
                ts!("tui-home-retry")
            } else {
                ts!("tui-home-empty")
            };
            render_list(f, parts[1], items, app.selected, empty);
        }
        Tab::Library => {
            let items: Vec<ListItem> = app
                .playlists
                .iter()
                .map(|p| {
                    let mut s = match p.total_items {
                        Some(n) => t!("tui-playlist-track-count", name = p.name, n = n),
                        None => p.name.clone(),
                    };
                    // The contents cannot be fetched (someone else's). Enter plays without opening it.
                    if p.readable == Some(false) {
                        s.push_str(ts!("tui-tag-play-only"));
                    }
                    ListItem::new(s)
                })
                .collect();
            render_list(f, area, items, app.selected, ts!("tui-playlists-none"));
        }
    }
}

/// An opened list: its title (reversed) with a hint, and the rows below.
fn draw_list_view(f: &mut Frame, app: &App, view: &crate::tui::app::ListView, area: Rect) {
    let parts = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(1), Constraint::Min(0)])
        .split(area);
    let mut spans = vec![
        Span::styled(
            format!(" {} ", view.title),
            Style::default().add_modifier(Modifier::REVERSED),
        ),
        Span::styled(ts!("tui-list-hint"), Style::default().fg(Color::DarkGray)),
    ];
    if view.albums.is_some() {
        let hint = if view.by_album {
            ts!("tui-list-group-tracks")
        } else {
            ts!("tui-list-group-albums")
        };
        spans.push(Span::styled(hint, Style::default().fg(Color::DarkGray)));
    }
    f.render_widget(Paragraph::new(Line::from(spans)), parts[0]);
    let items: Vec<ListItem> = view
        .shown()
        .iter()
        .map(|it| {
            let mut s = it.name.clone();
            if let Some(d) = &it.detail {
                s.push_str(" — ");
                s.push_str(d);
            }
            ListItem::new(s)
        })
        .collect();
    render_list(f, parts[1], items, app.selected, ts!("tui-no-results"));
}

/// The row for choosing the kind of search. The selected one is shown reversed.
fn draw_kinds(f: &mut Frame, app: &App, area: Rect) {
    let mut spans: Vec<Span> = Vec::new();
    for k in Kind::ALL {
        let style = if app.kind == k {
            Style::default().add_modifier(Modifier::REVERSED)
        } else {
            Style::default()
        };
        spans.push(Span::styled(format!(" {} ", k.label()), style));
    }
    spans.push(Span::styled(
        ts!("tui-kind-hint"),
        Style::default().fg(Color::DarkGray),
    ));
    f.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn render_list(f: &mut Frame, area: Rect, items: Vec<ListItem>, selected: usize, empty: &str) {
    if items.is_empty() {
        f.render_widget(Paragraph::new(empty.to_string()), area);
        return;
    }
    let mut st = ListState::default();
    st.select(Some(selected));
    let list = List::new(items)
        .highlight_symbol("> ")
        .highlight_style(Style::default().add_modifier(Modifier::BOLD));
    f.render_stateful_widget(list, area, &mut st);
}

/// The guide line of the Home tab (`item · item · …`), cut at the end by whole items so that none is left half shown.
fn fit_guide(guide: &str, width: u16) -> String {
    let mut out = String::new();
    for item in guide.split(" · ") {
        let next = if out.is_empty() {
            item.to_string()
        } else {
            format!("{out} · {item}")
        };
        if Span::raw(next.clone()).width() > width as usize {
            break;
        }
        out = next;
    }
    out
}

fn draw_status(f: &mut Frame, app: &App, area: Rect) {
    if app.mode == Mode::Input {
        f.render_widget(
            Paragraph::new(format!("/{}█   [{}]", app.input, app.kind.label())),
            area,
        );
        return;
    }
    let mut spans: Vec<Span> = Vec::new();
    if app.link == Link::Disconnected {
        spans.push(Span::styled(
            ts!("tui-banner-disconnected"),
            Style::default().fg(Color::Red),
        ));
    } else if !app.view.backend_connected {
        spans.push(Span::styled(
            ts!("tui-banner-no-backend"),
            Style::default().fg(Color::Yellow),
        ));
    }
    // The key hints are always shown at the bottom (`draw_help`). Here, only the message.
    if let Some(m) = &app.message {
        spans.push(Span::raw(m.clone()));
    }
    f.render_widget(Paragraph::new(Line::from(spans)), area);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::app::{Cmd, Item};
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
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
        a.on_playlists(vec![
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
        ]);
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
        let y = 7;
        let marked: String = (0..100)
            .filter(|x| buf[(*x, y)].modifier.contains(Modifier::REVERSED))
            .map(|x| buf[(x, y)].symbol().to_string())
            .collect();
        assert_eq!(marked.trim(), "Albums");
    }

    #[test]
    fn now_playing_shows_track_progress_and_options() {
        let s = render(&app(), 90, 20);
        assert!(s.contains("Now Playing"), "{s}");
        assert!(s.contains("rise"));
        assert!(s.contains("Origa, B — OST"));
        assert!(s.contains("1:00 / 3:20"), "{s}");
        assert!(s.contains("▶"));
        assert!(s.contains("Volume 40%"));
        assert!(s.contains("Shuffle: on"));
        assert!(s.contains("Repeat: context"));
        assert!(s.contains("[cueferry-soloist]"));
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
                },
                Item {
                    name: "second".into(),
                    uri: "spotify:track:2".into(),
                    detail: None,
                    album: None,
                },
            ],
        );
        a.selected = 1;
        let s = render(&a, 90, 20);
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
        let s = render(&a, 90, 20);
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
        assert!(render(&a, 90, 20).contains("/origa"));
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
    fn the_key_help_fills_the_bottom_two_rows_in_normal_mode() {
        let s = render(&app(), 120, 20);
        let help = last_rows(&s, 2);
        for want in [
            "space Play/Pause",
            "n Next",
            "+/- Volume",
            "←/→ Seek",
            "q Quit",
            "/ Search",
        ] {
            assert!(help.contains(want), "{want}\n{s}");
        }
    }

    #[test]
    fn the_key_help_depends_on_the_tab() {
        let mut a = app();
        let search = last_rows(&render(&a, 140, 20), 2);
        assert!(
            search.contains("[ ] Kind") && search.contains("a Queue"),
            "{search}"
        );
        // On the Search tab, `P` plays from the cursor; it is the Library's plain `P Play` that differs.
        assert!(search.contains("P Play from here"), "{search}");
        a.tab = Tab::Library;
        let lib = last_rows(&render(&a, 140, 20), 2);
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
        let q = last_rows(&render(&a, 140, 20), 2);
        assert!(!q.contains("a Queue") && !q.contains("P Play"), "{q}");
        assert!(q.contains("q Quit"), "{q}");
    }

    #[test]
    fn the_key_help_in_input_mode_lists_the_input_keys() {
        let mut a = app();
        a.mode = Mode::Input;
        a.input = "x".into();
        let s = render(&a, 120, 20);
        let help = last_rows(&s, 2);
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
            s.contains("/x"),
            "the input field stays above the hints: {s}"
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
                last_rows(&s, 2).contains("q Quit"),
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
        a.on_playlists(vec![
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
        ]);
        a.selected = 1;
        let s = render(&a, 90, 20);
        assert!(s.contains("mix (3 tracks)"), "{s}");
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
    fn home_shows_the_guide_line_in_every_state() {
        let mut a = app();
        a.start_on_home();
        let loading = render(&a, 100, 20);
        assert!(loading.contains("Loading"), "{loading}");
        assert!(
            loading.contains("Mix") && loading.contains("New releases"),
            "{loading}"
        );
        a.on_home(Ok(vec![]));
        let empty = render(&a, 100, 20);
        assert!(empty.contains("No play history yet"), "{empty}");
        assert!(!empty.contains("Loading"), "{empty}");
        assert!(empty.contains("Mix"), "{empty}");
        let mut f = app();
        f.start_on_home();
        f.on_home(Err("boom".into()));
        let failed = render(&f, 100, 20);
        assert!(failed.contains("Press 1 to retry"), "{failed}");
        assert!(!failed.contains("No play history yet"), "{failed}");
        assert!(failed.contains("Mix"), "{failed}");
        assert!(!failed.contains("Loading"), "{failed}");
        let mut r = app();
        r.start_on_home();
        r.on_home(Ok(vec![Item {
            name: "Album A".into(),
            uri: "spotify:album:1".into(),
            detail: Some("Artist".into()),
            album: None,
        }]));
        let ready = render(&r, 100, 20);
        assert!(
            ready.contains("Album A — Artist") && ready.contains("Mix"),
            "{ready}"
        );
    }

    #[test]
    fn the_home_guide_drops_whole_items_from_the_end() {
        // Full-width text on purpose: widths are counted in columns, not in characters.
        let g = "m ミックス · t よく聴くアーティスト · d 最近聴いていない · w 新作";
        assert_eq!(fit_guide(g, 200), g);
        let w = |s: &str| Span::raw(s.to_string()).width();
        for width in 0..=60u16 {
            let out = fit_guide(g, width);
            assert!(w(&out) <= width as usize, "{width}: {out:?}");
            // Only whole items remain: the output is a prefix made of complete items.
            assert!(
                out.is_empty() || g == out || g.starts_with(&format!("{out} · ")),
                "{width}: {out:?}"
            );
        }
        assert_eq!(fit_guide(g, 10), "m ミックス");
        assert_eq!(fit_guide(g, 9), "", "not even the first item fits");
    }

    #[test]
    fn the_home_guide_is_cut_on_a_narrow_screen_without_panicking() {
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
    fn the_devices_tab_lists_devices_marks_the_active_one_and_the_locked_ones() {
        let mut a = app();
        a.tab = Tab::Devices;
        a.on_devices(vec![
            dev("cueferry-soloist", true, false),
            dev("Echo", false, false),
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
            line("cueferry-soloist").contains("* cueferry-soloist (Speaker) 24%"),
            "{s}"
        );
        assert!(
            !line("Echo").contains('*') && line("Echo").contains("Echo (Speaker)"),
            "{s}"
        );
        assert!(line("Locked").contains("[restricted]"), "{s}");
        assert!(last_rows(&s, 2).contains("Enter Play here"), "{s}");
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
            render(&a, 100, 20)
                .contains("The queue cannot be shown while playing on another device")
        );
    }

    #[test]
    fn now_playing_shows_the_device_that_is_playing() {
        let mut st = state();
        st["device_name"] = json!("Echo");
        st["control"] = json!("remote");
        let mut a = App::new();
        a.set_state(&st);
        a.link = Link::Connected;
        let s = render(&a, 100, 20);
        assert!(s.contains("[Echo]"), "{s}");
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
        a.on_playlists(vec![
            p("a", "my mix", Some(true)),
            p("b", "followed list", Some(false)),
            p("c", "other mine", Some(true)),
        ]);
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
        let help = last_rows(&s, 2);
        assert!(help.contains("Enter") && help.contains("Esc"), "{help}");
        // Even on a small terminal, do not panic.
        for (w, h) in [(1, 1), (10, 3), (20, 5), (30, 8)] {
            let _ = render(&a, w, h);
        }
    }

    #[test]
    fn the_key_help_offers_esc_to_go_back_only_after_opening_from_the_library() {
        let mut a = app();
        let before = last_rows(&render(&a, 160, 20), 2);
        assert!(!before.contains("Esc"), "{before}");
        a.tab = Tab::Library;
        a.handle_key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Char('A'),
            crossterm::event::KeyModifiers::NONE,
        ));
        let token = a.last_search_id;
        a.on_browse_items(token, crate::tui::app::Browse::SavedAlbums, "", Ok(vec![]));
        let after = last_rows(&render(&a, 160, 20), 2);
        assert!(after.contains("Esc Back"), "{after}");
    }

    #[test]
    fn the_key_help_mentions_favorites_and_playlists() {
        let a = app();
        let help = last_rows(&render(&a, 160, 20), 2);
        assert!(
            help.contains("f/F Favorite") && help.contains("c/C To playlist"),
            "{help}"
        );
    }

    #[test]
    fn a_list_opened_in_home_shows_its_title_and_the_group_hint() {
        let mut a = app();
        a.tab = Tab::Home;
        a.on_home(Ok(vec![]));
        let Some(Cmd::OpenBrowse { token, kind, .. }) =
            a.handle_key(KeyEvent::new(KeyCode::Char('m'), KeyModifiers::NONE))
        else {
            panic!("m should open the mix");
        };
        let rows = vec![Item {
            name: "song".into(),
            uri: "spotify:track:1".into(),
            detail: Some("Origa".into()),
            album: None,
        }];
        a.on_browse_albums(token, kind, "", Ok(rows), Some(vec![]));
        let s = render(&a, 90, 20);
        assert!(s.contains("Your mix"), "{s}");
        assert!(s.contains("song — Origa"), "{s}");
        assert!(s.contains("v: group by album"), "{s}");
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
            }]),
        );
        assert!(render(&a, 90, 20).contains("Alb"));
        for (w, h) in [(1, 1), (10, 3), (20, 8), (5, 40)] {
            let _ = render(&a, w, h);
        }
    }
}
