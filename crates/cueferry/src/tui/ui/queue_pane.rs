//! The queue beside the list on a wide terminal. It is only shown: its rows are chosen on the Queue tab.

use super::columns::{LIST_MAX, fit};
use super::queue_empty;
use crate::tui::app::{App, Tab};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::Line;
use ratatui::widgets::{Block, Borders, Padding, Paragraph, Wrap};

/// The width of the queue with the space and the line before it. Between the two, the list keeps `LIST` columns.
const MIN: u16 = 40;
const MAX: u16 = 60;
/// A list this wide has all its columns.
const LIST: u16 = 90;

/// Draw the queue at the right of `area` if it is on, and return what is left for the list.
pub(super) fn draw(f: &mut Frame, app: &App, area: Rect) -> Rect {
    if !app.shows_queue_pane() {
        return area;
    }
    let width = (area.width / 3)
        .min(area.width.saturating_sub(LIST))
        .clamp(MIN, MAX);
    // Next to the widest list, not at the far side of a very wide screen.
    let [list, _, pane, _] = Layout::horizontal([
        Constraint::Length((area.width - width).min(LIST_MAX)),
        Constraint::Length(1),
        Constraint::Length(width - 1),
        Constraint::Min(0),
    ])
    .areas(area);
    let block = Block::default()
        .borders(Borders::LEFT)
        .border_style(Style::default().add_modifier(Modifier::DIM))
        .padding(Padding::left(1));
    let inner = block.inner(pane);
    f.render_widget(block, pane);
    let [title, rows] = Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(inner);
    // The tab's own label: its number is the key that goes there.
    let label = Line::from(Tab::Queue.label()).style(Style::default().add_modifier(Modifier::BOLD));
    f.render_widget(label, title);
    if app.view.queue.is_empty() {
        let text = Paragraph::new(queue_empty(app)).wrap(Wrap { trim: true });
        f.render_widget(text, rows);
        return list;
    }
    let shown: Vec<Line> = app
        .view
        .queue
        .iter()
        .take(usize::from(rows.height))
        .map(|t| {
            let text = match t.artists.as_slice() {
                [] => t.title(),
                artists => format!("{} — {}", t.title(), artists.join(", ")),
            };
            Line::from(fit(&text, usize::from(rows.width)))
        })
        .collect();
    f.render_widget(Paragraph::new(shown), rows);
    list
}
