//! TUI drawing. It only reads the state (`App`) and does not change it.

mod columns;
mod mini;
mod queue_pane;

use super::actions::mode_hints;
use super::app::{App, Browse, Item, Kind, Link, Mode, More, SearchState, SleepChoice, Tab};
use super::color::Scheme;
use super::cover::{COVER_COLS, COVER_ROWS};
use super::message::Message;
use crate::diagnosis::Blocker;
use crate::view::{Sleep, Track, minutes_left};
use columns::{Cells, Columns, LIST_MAX};
use cueferry_proto::paths::Os;

/// Spotify's name, shown next to its metadata and cover art (a terminal cannot show the logo).
const ATTRIBUTION: &str = "Spotify";
use cueferry_i18n::{t, ts};
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Gauge, List, ListItem, ListState, Paragraph, Wrap};

fn mmss(ms: u64) -> String {
    let s = ms / 1000;
    format!("{}:{:02}", s / 60, s % 60)
}

pub fn draw(f: &mut Frame, app: &App) {
    // What was being typed or chosen when the terminal became short keeps the full view until it is done.
    if app.is_mini() && matches!(app.mode, Mode::Normal | Mode::Sleep) {
        mini::draw(f, app);
        return;
    }
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(player_height(f.area().height)), // the player
            Constraint::Length(1),                              // tabs
            Constraint::Min(1),                                 // body
            Constraint::Length(1), // status line (message, input field)
            Constraint::Length(1), // key hints (one row of context)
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
    if app.mode == Mode::Confirm {
        draw_removal(f, app, rows[2]);
    }
    if app.mode == Mode::Menu {
        draw_menu(f, app, rows[2]);
    }
    if app.mode == Mode::Language {
        draw_language(f, app);
    }
    if app.mode == Mode::Color {
        draw_colors(f, app);
    }
    if app.mode == Mode::Sleep {
        draw_sleep(f, app);
    }
}

/// The language picker: every language by its own name, `*` on the one in use, the first nine numbered.
fn draw_language(f: &mut Frame, app: &App) {
    let current = cueferry_i18n::lang();
    let rows: Vec<ListItem> = cueferry_i18n::Lang::picker_order()
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let mark = if *l == current { '*' } else { ' ' };
            let number = if i < 9 {
                (i + 1).to_string()
            } else {
                " ".into()
            };
            ListItem::new(format!("{mark} {number}  {}", l.native_name()))
        })
        .collect();
    // The title is in the current language, plus the English word so that it can be found from any language.
    let word = ts!("tui-language-title");
    let mut title = if word == "Language" {
        " Language ".to_string()
    } else {
        format!(" {word} · Language ")
    };
    if Span::raw(title.clone()).width() + 2 > CHOICE_WIDTH.min(f.area().width) as usize {
        title = " Language ".into();
    }
    draw_choice(f, app, title, rows, app.lang_cursor);
}

/// The colors, `*` on the one in use. The screen behind the list has the one under the cursor.
fn draw_colors(f: &mut Frame, app: &App) {
    let rows = app
        .schemes()
        .into_iter()
        .enumerate()
        .map(|(i, s)| {
            let mark = if s == app.scheme { '*' } else { ' ' };
            ListItem::new(format!("{mark} {}  {}", i + 1, s.label()))
        })
        .collect();
    let title = format!(" {} ", ts!("tui-hint-color"));
    draw_choice(f, app, title, rows, app.color_cursor);
}

/// The choice of when the sleep timer pauses playback.
fn draw_sleep(f: &mut Frame, app: &App) {
    let rows = SleepChoice::ALL
        .iter()
        .map(|c| ListItem::new(sleep_choice_text(*c)))
        .collect();
    let title = format!(" {} ", ts!("tui-hint-sleep"));
    draw_choice(f, app, title, rows, app.sleep_cursor);
}

fn sleep_choice_text(c: SleepChoice) -> String {
    match c {
        SleepChoice::Minutes(n) => t!("tui-sleep-minutes", minutes = n),
        SleepChoice::TrackEnd => ts!("tui-sleep-track-end").into(),
        SleepChoice::Off => ts!("tui-sleep-turn-off").into(),
    }
}

const CHOICE_WIDTH: u16 = 40;

/// A short list to choose from, in the middle of the screen.
/// It is drawn over everything above the status line and the hint rows (not over the body only: the body can be a single row
/// on a short screen). If the list does not fit with a frame, the frame is dropped; if even that does not fit, the list scrolls.
fn draw_choice(f: &mut Frame, app: &App, title: String, rows: Vec<ListItem>, cursor: usize) {
    let full = f.area();
    let avail = Rect {
        height: full.height.saturating_sub(2),
        ..full
    };
    if avail.height == 0 || avail.width == 0 {
        return;
    }
    let n = rows.len() as u16;
    let width = avail.width.min(CHOICE_WIDTH);
    let framed = n + 2 <= avail.height;
    let titled = !framed && n < avail.height;
    let height = if framed {
        n + 2
    } else if titled {
        n + 1
    } else {
        avail.height
    };
    let rect = Rect {
        x: avail.x + (avail.width - width) / 2,
        y: avail.y + (avail.height - height) / 2,
        width,
        height,
    };
    f.render_widget(Clear, rect);
    let list_area = if framed {
        let block = Block::default().borders(Borders::ALL).title(title);
        let inner = block.inner(rect);
        f.render_widget(block, rect);
        inner
    } else if titled {
        let parts = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(1), Constraint::Min(1)])
            .split(rect);
        f.render_widget(
            Paragraph::new(title).style(Style::default().add_modifier(Modifier::BOLD)),
            parts[0],
        );
        parts[1]
    } else {
        rect
    };
    let selected = cursor.min(rows.len().saturating_sub(1));
    render_list(f, app, list_area, rows, selected, "");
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
    render_list(f, app, inner, rows, selected, ts!("tui-menu-empty"));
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
    render_list(f, app, inner, names, selected, ts!("tui-picker-empty"));
}

/// The question whether to remove a track from the playlist. Drawn over the body.
fn draw_removal(f: &mut Frame, app: &App, area: Rect) {
    let Some(r) = &app.removal else { return };
    let mut lines = vec![Line::styled(
        r.name.clone(),
        Style::default().add_modifier(Modifier::BOLD),
    )];
    lines.extend(app.removal_notes().into_iter().map(Line::raw));
    let width = area.width.min(60);
    // A wrapped line can need one row more than its cells do: it breaks between words.
    let inner = usize::from(width.saturating_sub(2)).max(1);
    let rows = |l: &Line| match l.width().div_ceil(inner) {
        0 | 1 => 1,
        n => n + 1,
    };
    let height = lines.iter().map(rows).sum::<usize>() as u16 + 2;
    let height = height.min(area.height);
    let text = Paragraph::new(lines).wrap(Wrap { trim: true });
    let rect = Rect {
        x: area.x + (area.width - width) / 2,
        y: area.y,
        width,
        height,
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .title(ts!("tui-remove-title"));
    f.render_widget(Clear, rect);
    f.render_widget(text.block(block), rect);
}

/// One line. The key name is reversed and the description is shown normally. Items that do not fit are dropped.
/// If the first two (quit and the menu) do not both fit with their descriptions, the keys alone are shown instead, so that
/// a narrow screen still tells how to get out and how to open the menu.
fn help_line(items: &[(String, &str)], width: u16) -> Line<'static> {
    let reversed = Style::default().add_modifier(Modifier::REVERSED);
    let mut spans: Vec<Span> = Vec::new();
    let mut used = 0usize;
    let mut shown = 0usize;
    for (key, label) in items {
        let k = Span::styled(key.to_string(), reversed);
        let l = Span::raw(format!(" {label}  "));
        let w = k.width() + l.width();
        // The trailing margin need not fit.
        if used + w.saturating_sub(2) > width as usize {
            break;
        }
        used += w;
        shown += 1;
        spans.push(k);
        spans.push(l);
    }
    if shown >= items.len().min(2) {
        return Line::from(spans);
    }
    // Keys only, as many as fit.
    let mut spans: Vec<Span> = Vec::new();
    let mut used = 0usize;
    for (key, _) in items {
        let k = Span::styled(key.to_string(), reversed);
        let gap = usize::from(!spans.is_empty());
        if used + gap + k.width() > width as usize {
            break;
        }
        used += gap + k.width();
        if gap == 1 {
            spans.push(Span::raw(" "));
        }
        spans.push(k);
    }
    Line::from(spans)
}

fn draw_help(f: &mut Frame, app: &App, area: Rect) {
    // Show the keys the user rebound.
    let line: Vec<(String, &str)> = mode_hints(app)
        .iter()
        .map(|(k, d)| (app.keymap.show(k), *d))
        .collect();
    f.render_widget(Paragraph::new(help_line(&line, area.width)), area);
}

/// What is wrong and the next step, for the setup guide.
fn guide_text(b: Blocker) -> (String, String) {
    let (what, next) = match b {
        Blocker::DaemonDown => {
            return (
                ts!("tui-guide-daemon-down").to_string(),
                t!(
                    "tui-guide-daemon-down-next",
                    command = Os::CURRENT.start_daemon_command()
                ),
            );
        }
        Blocker::ClientIdUnset => (ts!("tui-guide-client-id"), ts!("tui-guide-client-id-next")),
        Blocker::NotLoggedIn => (ts!("tui-guide-login"), ts!("tui-guide-login-next")),
        Blocker::LoginUnverifiable => (
            ts!("tui-guide-login-unverifiable"),
            ts!("tui-guide-login-unverifiable-next"),
        ),
        Blocker::ScopesMissing => (ts!("tui-guide-scopes"), ts!("tui-guide-scopes-next")),
        Blocker::SoloistExpired => (
            ts!("tui-guide-soloist-expired"),
            ts!("tui-guide-soloist-expired-next"),
        ),
        Blocker::SoloistCrashed => {
            return (
                ts!("tui-guide-soloist-crashed").to_string(),
                t!(
                    "tui-guide-soloist-crashed-next",
                    command = Os::CURRENT.daemon_log_command()
                ),
            );
        }
        Blocker::BackendDisconnected => (ts!("tui-guide-backend"), ts!("tui-guide-backend-next")),
    };
    (what.to_string(), next.to_string())
}

/// How many lines the player gets: title, artists and album, progress, and where it plays. A short screen gives lines back to the list.
fn player_height(screen_height: u16) -> u16 {
    match screen_height {
        18.. => 4,
        12..=17 => 3,
        _ => 2,
    }
}

fn draw_now_playing(f: &mut Frame, app: &App, area: Rect) {
    if area.height == 0 || area.width == 0 {
        return;
    }
    // With a cover, its cells are left empty (the picture is drawn there by the terminal after the frame) and the text
    // starts after them.
    let cover = app.cover_shown().is_some() && area.height >= COVER_ROWS;
    let area = if cover {
        let shift = COVER_COLS + 1;
        Rect {
            x: area.x + shift.min(area.width),
            width: area.width.saturating_sub(shift),
            ..area
        }
    } else {
        area
    };
    if area.width == 0 {
        return;
    }
    let lines = Layout::default()
        .direction(Direction::Vertical)
        .constraints(vec![Constraint::Length(1); area.height as usize])
        .split(area);
    let v = &app.view;
    // Something blocks playback: say what and the next step, instead of a stale track.
    let guide = app.blocker.map(guide_text);
    let (title, sub) = match &v.track {
        _ if guide.is_some() => guide.clone().unwrap_or_default(),
        Some(t) => {
            let mut s = t.artists.join(", ");
            if let Some(a) = &t.album {
                if !s.is_empty() {
                    s.push_str(" — ");
                }
                s.push_str(a);
            }
            (format!("{}{}", heart(app), t.name), s)
        }
        None => (ts!("tui-not-playing").to_string(), String::new()),
    };
    let title_style = title_style(app, guide.is_some());
    let sub_style = sub_style(app, guide.is_some());
    // Spotify's content is attributed with or without a cover; the setup guide and "not playing" are cueferry's own text.
    let attributed = guide.is_none() && v.track.is_some();
    let title_area = if attributed && lines[0].width > ATTRIBUTION.len() as u16 + 2 {
        let parts = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([
                Constraint::Min(0),
                Constraint::Length(ATTRIBUTION.len() as u16),
            ])
            .split(lines[0]);
        f.render_widget(
            Paragraph::new(Span::styled(ATTRIBUTION, sub_style)),
            parts[1],
        );
        parts[0]
    } else {
        lines[0]
    };
    f.render_widget(Paragraph::new(Span::styled(title, title_style)), title_area);

    if lines.len() < 2 {
        return;
    }
    // With two lines the guide keeps both of them; otherwise the second line is the progress.
    if lines.len() == 2 && guide.is_none() {
        draw_gauge(f, app, lines[1]);
        return;
    }
    f.render_widget(Paragraph::new(Span::styled(sub, sub_style)), lines[1]);
    if lines.len() > 2 {
        draw_gauge(f, app, lines[2]);
    }
    if lines.len() > 3 {
        f.render_widget(Paragraph::new(player_status(app)), lines[3]);
    }
}

/// One accent. The high-contrast look uses white and no dim text.
fn accent(app: &App) -> Color {
    if app.high_contrast {
        Color::White
    } else {
        app.shown_scheme().accent()
    }
}

/// The selected row and the open tab: plain reverse video, or the chosen color.
fn selected_style(app: &App) -> Style {
    let style = Style::default().add_modifier(Modifier::REVERSED);
    if app.high_contrast || app.shown_scheme() == Scheme::Standard {
        style
    } else {
        style.fg(accent(app))
    }
}

/// `guide`: the line is of the setup guide, not of a track.
fn title_style(app: &App, guide: bool) -> Style {
    let color = if guide { Color::Yellow } else { accent(app) };
    Style::default().fg(color).add_modifier(Modifier::BOLD)
}

fn sub_style(app: &App, guide: bool) -> Style {
    if app.high_contrast || guide {
        Style::default()
    } else {
        Style::default().add_modifier(Modifier::DIM)
    }
}

/// Whether the playing track is a favorite (nothing while it is not known).
fn heart(app: &App) -> &'static str {
    match app.liked_of_playing() {
        Some(true) => "♥ ",
        Some(false) => "♡ ",
        None => "",
    }
}

fn draw_gauge(f: &mut Frame, app: &App, rect: Rect) {
    let pos = app.position_now();
    let dur = app.view.track.as_ref().map_or(0, |t| t.duration_ms);
    let ratio = if dur == 0 {
        0.0
    } else {
        (pos as f64 / dur as f64).clamp(0.0, 1.0)
    };
    let style = if app.high_contrast {
        Style::default().fg(Color::Black).bg(Color::White)
    } else {
        Style::default().fg(accent(app))
    };
    f.render_widget(
        Gauge::default()
            .ratio(ratio)
            .label(format!("{} / {}", mmss(pos), mmss(dur)))
            .gauge_style(style),
        rect,
    );
}

fn status_icon(app: &App) -> &'static str {
    match app.view.status.as_str() {
        "playing" => "▶",
        "paused" => "⏸",
        "buffering" => "…",
        _ => "■",
    }
}

fn repeat_text(app: &App) -> &'static str {
    match app.view.repeat.as_str() {
        "context" => ts!("tui-repeat-context"),
        "track" => ts!("tui-repeat-track"),
        _ => ts!("tui-repeat-off"),
    }
}

fn on_off(on: bool) -> &'static str {
    if on { ts!("cmd-on") } else { ts!("cmd-off") }
}

fn inactive_mark(app: &App) -> &'static str {
    if app.view.is_active {
        ""
    } else {
        ts!("tui-device-inactive")
    }
}

/// The sleep timer with two spaces before it, or nothing when it is off.
fn sleep_left(app: &App) -> String {
    match app.view.sleep {
        Some(Sleep::At(until)) => format!(
            "  {}",
            t!("tui-sleep-left", minutes = minutes_left(until, app.now_ms))
        ),
        Some(Sleep::TrackEnd) => format!("  {}", ts!("tui-sleep-left-track")),
        None => String::new(),
    }
}

/// Where it plays and the playback options: `▶ Playing on Kitchen  Volume 40%  Shuffle: on  Repeat: off`.
fn player_status(app: &App) -> String {
    let v = &app.view;
    let device = if v.device_name.is_empty() {
        "-"
    } else {
        &v.device_name
    };
    // Only a playing track "plays on" a device; a paused or stopped one is not said to.
    let place = match v.status.as_str() {
        "playing" => t!("tui-playing-on", device = device),
        "paused" => t!("tui-paused-on", device = device),
        _ => t!("tui-output-on", device = device),
    };
    // The sleep timer comes right after the place, so that a narrow screen still shows it.
    t!(
        "tui-status-line",
        sleep = sleep_left(app),
        icon = status_icon(app),
        place = place,
        active = inactive_mark(app),
        volume = v.volume,
        shuffle = on_off(v.shuffle),
        repeat = repeat_text(app)
    )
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
    let labels: Vec<&str> = Tab::ALL.iter().map(|t| t.label()).collect();
    let active = Tab::ALL.iter().position(|t| *t == app.tab).unwrap_or(0);
    let spans: Vec<Span> = visible_tabs(&labels, active, area.width)
        .into_iter()
        .map(|i| {
            let style = if i == active {
                selected_style(app)
            } else {
                Style::default()
            };
            Span::styled(format!(" {} ", labels[i]), style)
        })
        .collect();
    f.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn draw_body(f: &mut Frame, app: &App, area: Rect) {
    let mut area = queue_pane::draw(f, app, area);
    area.width = area.width.min(LIST_MAX);
    // A list opened from this tab covers the tab's own content.
    if let Some(view) = app.list_view() {
        draw_list_view(f, app, view, area);
        return;
    }
    match app.tab {
        Tab::Search => {
            let parts = Layout::default()
                .direction(Direction::Vertical)
                .constraints([
                    Constraint::Length(1),
                    Constraint::Length(1),
                    Constraint::Min(0),
                ])
                .split(area);
            draw_search_field(f, app, parts[0]);
            draw_kinds(f, app, parts[1]);
            let area = parts[2];
            let mut items = item_rows(app, area.width, &app.results, 0..app.results.len());
            push_loading(app, &mut items);
            let empty = match app.search_state() {
                SearchState::Idle => ts!("tui-press-to-search").to_string(),
                SearchState::Loading => ts!("tui-searching").to_string(),
                SearchState::Empty => {
                    t!("tui-search-empty", query = app.sent_query().unwrap_or(""))
                }
                SearchState::Failed => ts!("tui-search-retry").to_string(),
            };
            render_list(f, app, area, items, app.selected, &empty);
        }
        Tab::Devices => {
            let items: Vec<ListItem> = app
                .devices
                .iter()
                .map(|d| {
                    let mark = if d.is_active { "*" } else { " " };
                    // The list is a snapshot from when it was fetched. For the playback target, the live volume
                    // (the same as the playback line) is shown, found by name since the list's mark may lag.
                    let live = app.view.is_active && d.name == app.view.device_name;
                    let volume = if live {
                        Some(app.view.volume)
                    } else {
                        d.volume
                    };
                    let vol = volume.map_or(String::new(), |v| format!(" {v}%"));
                    let locked = if d.is_restricted {
                        ts!("tui-tag-restricted")
                    } else {
                        ""
                    };
                    ListItem::new(format!("{mark} {} ({}){vol}{locked}", d.name, d.kind))
                })
                .collect();
            render_list(f, app, area, items, app.selected, ts!("tui-devices-none"));
        }
        Tab::Queue => {
            let columns = Columns::new(area.width, app.view.queue.iter().map(queue_cells));
            let items: Vec<ListItem> = app
                .view
                .queue
                .iter()
                .map(|t| ListItem::new(columns.line(&queue_cells(t))))
                .collect();
            render_list(f, app, area, items, app.selected, queue_empty(app));
        }
        Tab::Home => {
            let items = item_rows(app, area.width, &app.home, 0..app.home.len());
            let empty = if app.home_loading() {
                ts!("tui-home-loading")
            } else if app.home_failed() {
                ts!("tui-home-retry")
            } else {
                ts!("tui-home-empty")
            };
            render_list(f, app, area, items, app.selected, empty);
        }
        Tab::Library => {
            let rows = app.visible_rows();
            let mut items: Vec<ListItem> = rows
                .iter()
                .map(|&n| {
                    let Some(p) = app.playlist_at(n) else {
                        let (key, list) = Browse::LIBRARY[n];
                        return ListItem::new(Line::from(vec![
                            Span::raw(list.title("")),
                            Span::styled(
                                format!("  {key}"),
                                Style::default().add_modifier(Modifier::DIM),
                            ),
                            Span::raw(format!("  {OPENS}")),
                        ]));
                    };
                    let mut s = match p.total_items {
                        Some(n) => t!("tui-playlist-track-count", name = p.name, n = n),
                        None => p.name.clone(),
                    };
                    // The contents cannot be fetched (someone else's). Enter plays without opening it.
                    if p.readable == Some(false) {
                        s.push_str(ts!("tui-tag-play-only"));
                    } else {
                        s.push_str("  ");
                        s.push_str(OPENS);
                    }
                    ListItem::new(s)
                })
                .collect();
            push_loading(app, &mut items);
            if app.playlists.is_empty() && app.filter.is_empty() {
                items.push(
                    ListItem::new(ts!("tui-playlists-none"))
                        .style(Style::default().fg(Color::DarkGray)),
                );
            }
            render_list(
                f,
                app,
                area,
                items,
                cursor_in(app, &rows),
                no_match(app).unwrap_or(""),
            );
        }
    }
}

/// An opened list: its title (reversed) with a hint, and the rows below.
fn draw_list_view(f: &mut Frame, app: &App, view: &crate::tui::app::ListView, area: Rect) {
    let parts = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(1), Constraint::Min(0)])
        .split(area);
    let spans = vec![
        Span::styled(
            match view.more.as_ref().and_then(More::total) {
                Some(total) => format!(" {} ({}/{total}) ", view.title, view.items.len()),
                None => format!(" {} ", view.title),
            },
            Style::default().add_modifier(Modifier::REVERSED),
        ),
        Span::styled(ts!("tui-list-hint"), Style::default().fg(Color::DarkGray)),
    ];
    f.render_widget(Paragraph::new(Line::from(spans)), parts[0]);
    let rows = app.visible_rows();
    let mut items = item_rows(app, area.width, &view.items, rows.iter().copied());
    push_loading(app, &mut items);
    let empty = no_match(app).unwrap_or(ts!("tui-no-results"));
    render_list(f, app, parts[1], items, cursor_in(app, &rows), empty);
}

/// Where the cursor is among the rows that are drawn.
fn cursor_in(app: &App, rows: &[usize]) -> usize {
    rows.partition_point(|&n| n < app.selected)
}

/// What to say when the filter leaves no row.
fn no_match(app: &App) -> Option<&'static str> {
    (!app.filter.is_empty()).then(|| {
        if app.more_here().is_some() {
            ts!("tui-filter-none-yet")
        } else {
            ts!("tui-filter-none")
        }
    })
}

/// While the next page is on its way, say so below the last row (the cursor cannot go there).
fn push_loading(app: &App, rows: &mut Vec<ListItem>) {
    if app.more_here().is_some_and(More::loading) {
        rows.push(
            ListItem::new(ts!("tui-home-loading")).style(Style::default().fg(Color::DarkGray)),
        );
    }
}

/// The rows `shown` of a list, in columns.
fn item_rows(
    app: &App,
    width: u16,
    items: &[Item],
    shown: impl Iterator<Item = usize>,
) -> Vec<ListItem<'static>> {
    let columns = Columns::new(width, items.iter().map(|it| item_cells(app, it)));
    shown
        .map(|n| ListItem::new(columns.line(&item_cells(app, &items[n]))))
        .collect()
}

/// What a row of a list shows. The track that is playing has the same sign as the player's last line.
fn item_cells<'a>(app: &App, it: &'a Item) -> Cells<'a> {
    let sign = match (app.is_current(&it.uri), app.view.status == "playing") {
        (false, _) => "",
        (true, true) => "▶ ",
        (true, false) => "⏸ ",
    };
    Cells {
        sign,
        name: it.name.clone(),
        by: it.detail.clone(),
        album: it.album.as_ref().map(|(name, _)| name.as_str()),
        ms: it.duration_ms,
        kind: row_kind(app, &it.uri),
    }
}

/// Ends a row that opens.
const OPENS: &str = "›";

/// What a row that is not a track is, with the sign that it opens.
fn row_kind(app: &App, uri: &str) -> Option<String> {
    let mut parts = uri.strip_prefix("spotify:")?.splitn(2, ':');
    let word = match parts.next()? {
        "album" => ts!("tui-row-album"),
        "artist" => ts!("tui-row-artist"),
        "playlist" => ts!("tui-row-playlist"),
        _ => return None,
    };
    let id = parts.next()?;
    // Known only for the playlists of the Library. One of someone else's found by a search tells it when it is opened.
    let closed = app
        .playlists
        .iter()
        .any(|p| p.id == id && p.readable == Some(false));
    Some(if closed && word == ts!("tui-row-playlist") {
        format!("{word}{}", ts!("tui-tag-play-only"))
    } else {
        format!("{word} {OPENS}")
    })
}

/// Why there are no rows in the queue.
fn queue_empty(app: &App) -> &'static str {
    // While another device is playing, the queue is not fetched (it is not empty).
    if app.view.control == "remote" {
        ts!("tui-queue-unavailable-remote")
    } else {
        ts!("tui-queue-empty")
    }
}

/// What a row of the queue shows. The queue of this PC does not say the album, and a length of 0 is not known.
fn queue_cells(t: &Track) -> Cells<'_> {
    Cells {
        sign: "",
        name: t.title(),
        by: (!t.artists.is_empty()).then(|| t.artists.join(", ")),
        album: t.album.as_deref(),
        ms: Some(t.duration_ms).filter(|&ms| ms > 0),
        kind: None,
    }
}

/// The row for choosing the kind of search. The selected one is shown reversed.
/// The search field, above the kinds and the results: `/ text`, and in typing mode a reversed cell for the caret.
fn draw_search_field(f: &mut Frame, app: &App, area: Rect) {
    let mut spans = vec![Span::styled(
        "/ ",
        Style::default().add_modifier(Modifier::DIM),
    )];
    if app.mode == Mode::Input {
        let caret = app.caret();
        let chars: Vec<char> = app.input.chars().collect();
        let before: String = chars[..caret].iter().collect();
        let at: String = chars.get(caret).map_or(" ".to_string(), |c| c.to_string());
        let after: String = chars.iter().skip(caret + 1).collect();
        spans.push(Span::raw(before));
        spans.push(Span::styled(
            at,
            Style::default().add_modifier(Modifier::REVERSED),
        ));
        spans.push(Span::raw(after));
    } else {
        spans.push(Span::raw(app.input.clone()));
    }
    f.render_widget(Paragraph::new(Line::from(spans)), area);
}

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

fn render_list(
    f: &mut Frame,
    app: &App,
    area: Rect,
    items: Vec<ListItem>,
    selected: usize,
    empty: &str,
) {
    if items.is_empty() {
        f.render_widget(Paragraph::new(empty.to_string()), area);
        return;
    }
    let mut st = ListState::default();
    st.select(Some(selected));
    let list = List::new(items)
        .highlight_symbol("> ")
        .highlight_style(selected_style(app));
    f.render_stateful_widget(list, area, &mut st);
}

fn draw_status(f: &mut Frame, app: &App, area: Rect) {
    // Told before the choice is made: the saved language will not apply while `CUEFERRY_LANG` is set.
    if app.mode == Mode::Language && app.lang_env_set {
        f.render_widget(
            Paragraph::new(ts!("tui-language-env-note")).style(Style::default().fg(Color::Yellow)),
            area,
        );
        return;
    }
    // The same: the color does not show in the high-contrast look.
    if app.mode == Mode::Color && app.high_contrast {
        f.render_widget(
            Paragraph::new(ts!("tui-color-contrast-note"))
                .style(Style::default().fg(Color::Yellow)),
            area,
        );
        return;
    }
    let mut spans: Vec<Span> = Vec::new();
    // First, so that what is typed is always seen: the filter in use (while it is typed, with a caret), and how many of the rows read so far it leaves.
    if app.mode == Mode::Filter || !app.filter.is_empty() {
        let caret = if app.mode == Mode::Filter { "▏" } else { "" };
        spans.push(Span::styled(
            t!(
                "tui-filter-status",
                text = format!("{}{caret}", app.filter),
                shown = app.visible_rows().len(),
                read = app.list_len()
            ),
            Style::default().fg(accent(app)),
        ));
        spans.push(Span::raw("  "));
    }
    if app.mode == Mode::NewPlaylist {
        spans.push(Span::styled(
            t!(
                "tui-new-playlist-status",
                text = format!("{}▏", app.new_name)
            ),
            Style::default().fg(accent(app)),
        ));
        spans.push(Span::raw("  "));
    }
    if app.link == Link::Disconnected {
        spans.push(disconnected_span());
    } else if !app.view.backend_connected {
        spans.push(Span::styled(
            ts!("tui-banner-no-backend"),
            Style::default().fg(Color::Yellow),
        ));
    }
    // The key hints are always shown at the bottom (`draw_help`). Here, only the message.
    spans.extend(app.message.as_ref().map(message_span));
    f.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn disconnected_span() -> Span<'static> {
    Span::styled(
        ts!("tui-banner-disconnected"),
        Style::default().fg(Color::Red),
    )
}

fn message_span(m: &Message) -> Span<'static> {
    if m.is_error() {
        // The sign says it without the color.
        Span::styled(format!("✗ {}", &**m), Style::default().fg(Color::Red))
    } else {
        Span::raw(m.to_string())
    }
}

#[cfg(test)]
mod tests;
