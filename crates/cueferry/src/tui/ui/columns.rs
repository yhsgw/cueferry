//! The columns of a list: the name, the artist, the album and the length, as many as the width has room for.

use super::mmss;
use ratatui::style::Style;
use ratatui::text::Span;

/// From this width on, the artist and the length have a column. Below it, a row is `name — artist`.
const WITH_COLUMNS: usize = 60;
/// From this width on, the album has one too.
const WITH_ALBUM: usize = 90;
/// What `render_list` puts before the rows (`> `).
const CURSOR: usize = 2;
const GAP: &str = "  ";

/// What one row has to show.
pub(super) struct Cells<'a> {
    pub name: String,
    /// The artist of a track or an album, or the owner of a playlist.
    pub by: Option<String>,
    pub album: Option<&'a str>,
    pub ms: Option<u64>,
}

/// The width of each column. `None`: the column is not shown.
#[derive(Default)]
pub(super) struct Columns {
    name: usize,
    by: Option<usize>,
    album: Option<usize>,
    time: Option<usize>,
    /// Too narrow for columns.
    plain: bool,
}

impl Columns {
    /// The columns for a list drawn `width` wide. `rows` is the whole list, not only the rows a filter leaves, so that
    /// the columns stay where they are while the filter changes. A column that no row fills is left out.
    pub fn new<'a>(width: u16, rows: impl Iterator<Item = Cells<'a>>) -> Self {
        let width = usize::from(width);
        if width < WITH_COLUMNS {
            return Self {
                plain: true,
                ..Self::default()
            };
        }
        let (mut by, mut album, mut time) = (false, false, None);
        for r in rows {
            by |= r.by.is_some();
            album |= r.album.is_some();
            // Five cells (`12:34`), or more when a row needs them.
            time = time.max(r.ms.map(|ms| mmss(ms).len().max(5)));
        }
        album &= width >= WITH_ALBUM;
        let gaps = [by, album, time.is_some()].iter().filter(|c| **c).count() * GAP.len();
        let room = width - CURSOR - gaps - time.unwrap_or(0);
        let share = |percent: usize| room * percent / 100;
        let (by, album) = match (by, album) {
            (true, true) => (Some(share(30)), Some(share(30))),
            (true, false) => (Some(share(40)), None),
            (false, true) => (None, Some(share(40))),
            (false, false) => (None, None),
        };
        Self {
            name: room - by.unwrap_or(0) - album.unwrap_or(0),
            by,
            album,
            time,
            plain: false,
        }
    }

    /// The text of a row.
    pub fn line(&self, row: &Cells) -> String {
        if self.plain {
            return match &row.by {
                Some(by) => format!("{} — {by}", row.name),
                None => row.name.clone(),
            };
        }
        let mut s = fit(&row.name, self.name);
        for (width, text) in [(self.by, row.by.as_deref()), (self.album, row.album)] {
            if let Some(width) = width {
                s.push_str(GAP);
                s.push_str(&fit(text.unwrap_or(""), width));
            }
        }
        if let Some(width) = self.time {
            let time = row.ms.map(mmss).unwrap_or_default();
            s.push_str(&format!("{GAP}{time:>width$}"));
        }
        s
    }
}

/// The text in exactly `width` cells: filled with spaces, or cut with `…`. A full-width character takes two cells.
pub(super) fn fit(text: &str, width: usize) -> String {
    let full = Span::raw(text).width();
    if full <= width {
        return format!("{text}{}", " ".repeat(width - full));
    }
    let Some(room) = width.checked_sub(1) else {
        return String::new();
    };
    let (mut s, mut used) = (String::new(), 0);
    for g in Span::raw(text).styled_graphemes(Style::default()) {
        let w = Span::raw(g.symbol).width();
        if used + w > room {
            break;
        }
        s.push_str(g.symbol);
        used += w;
    }
    s.push('…');
    s.push_str(&" ".repeat(room - used));
    s
}
