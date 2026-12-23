//! The mini view: the player in at most four rows, for a small terminal or a corner of the screen.

use super::columns::fit;
use super::*;
use crate::tui::actions::mini_hints;

/// The rows the mini view uses. The rest of a bigger terminal stays empty.
const ROWS: u16 = 4;

pub(super) fn draw(f: &mut Frame, app: &App) {
    let area = f.area();
    let n = area.height.min(ROWS);
    if n == 0 || area.width == 0 {
        return;
    }
    let row = |y: u16| Rect {
        y: area.y + y,
        height: 1,
        ..area
    };
    draw_title(f, app, row(0), n == 1);
    let guide = app.blocker.map(guide_text);
    if n > 1 {
        match &guide {
            Some((_, next)) => f.render_widget(Paragraph::new(next.as_str()), row(1)),
            None => draw_gauge(f, app, row(1)),
        }
    }
    if n > 2 {
        f.render_widget(Paragraph::new(status(app)), row(2));
    }
    if n > 3 {
        let hints: Vec<(String, &str)> = mini_hints(app)
            .iter()
            .map(|(k, d)| (app.keymap.show(k), *d))
            .collect();
        f.render_widget(Paragraph::new(help_line(&hints, area.width)), row(3));
    }
    // What the user has to see now takes the last row.
    let last = if app.mode == Mode::Sleep {
        Some(sleep_line(app))
    } else if let Some(m) = &app.message {
        Some(Line::from(message_span(m)))
    } else if app.link == Link::Disconnected && guide.is_none() {
        Some(Line::from(disconnected_span()))
    } else {
        None
    };
    if let Some(line) = last {
        f.render_widget(Clear, row(n - 1));
        f.render_widget(Paragraph::new(line), row(n - 1));
    }
}

/// `▶ ♡ Title — Artist` with the attribution at the right end. `alone`: with the time too, for want of a progress bar.
fn draw_title(f: &mut Frame, app: &App, area: Rect, alone: bool) {
    let guide = app.blocker.map(guide_text);
    let (title, right) = match (&guide, &app.view.track) {
        (Some((what, _)), _) => (what.clone(), Vec::new()),
        (None, None) => (ts!("tui-not-playing").to_string(), Vec::new()),
        (None, Some(t)) => {
            let mut s = format!("{} {}{}", status_icon(app), heart(app), t.name);
            if !t.artists.is_empty() {
                s.push_str(&format!(" — {}", t.artists.join(", ")));
            }
            let time = format!("{} / {}", mmss(app.position_now()), mmss(t.duration_ms));
            let width = area.width as usize;
            let both = Span::raw(s.as_str()).width() + ATTRIBUTION.len() + time.len() + 4 <= width;
            let right = match (alone, both) {
                (false, _) => vec![ATTRIBUTION.to_string()],
                (true, true) => vec![ATTRIBUTION.to_string(), time],
                (true, false) => vec![time],
            };
            (s, right)
        }
    };
    // Too narrow for both: the title alone.
    let needed: usize = right.iter().map(|r| r.len() + 2).sum();
    let (right, room) = match (area.width as usize).checked_sub(needed) {
        Some(room) if room > 2 => (right, room),
        _ => (Vec::new(), area.width as usize),
    };
    let mut spans = vec![Span::styled(
        fit(&title, room),
        title_style(app, guide.is_some()),
    )];
    for r in right {
        spans.push(Span::raw("  "));
        spans.push(Span::styled(r, sub_style(app, false)));
    }
    f.render_widget(Paragraph::new(Line::from(spans)), area);
}

/// `Kitchen  Volume 40%  Sleep: 24 min  Shuffle: on  Repeat: off`: the most useful first, as the end may be cut.
fn status(app: &App) -> String {
    let v = &app.view;
    let device = if v.device_name.is_empty() {
        "-"
    } else {
        &v.device_name
    };
    t!(
        "tui-mini-status",
        device = device,
        active = inactive_mark(app),
        volume = v.volume,
        sleep = sleep_left(app),
        shuffle = on_off(v.shuffle),
        repeat = repeat_text(app)
    )
}

/// The choice of the sleep timer on one row: `Sleep timer: 30 min  ↑↓ Select  Enter Confirm  Esc Cancel`.
fn sleep_line(app: &App) -> Line<'static> {
    let choice = SleepChoice::ALL.get(app.sleep_cursor).copied();
    let text = choice.map(sleep_choice_text).unwrap_or_default();
    let mut spans = vec![
        Span::raw(format!("{}: ", ts!("tui-hint-sleep"))),
        Span::styled(
            format!("{text}  "),
            Style::default().add_modifier(Modifier::BOLD),
        ),
    ];
    let keys = [
        ("↑↓", ts!("tui-hint-select")),
        ("Enter", ts!("tui-hint-confirm")),
        ("Esc", ts!("tui-hint-cancel")),
    ];
    for (k, d) in keys {
        let reversed = Style::default().add_modifier(Modifier::REVERSED);
        spans.push(Span::styled(k, reversed));
        spans.push(Span::raw(format!(" {d}  ")));
    }
    Line::from(spans)
}
