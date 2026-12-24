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
/// The widest a list gets. On a wider screen the rest stays empty: a row is hard to follow across it.
pub(super) const LIST_MAX: u16 = 120;
/// The most a column takes when another one follows, so that one long text does not push them away from every other row.
const NAME_MAX: usize = 44;
const OTHER_MAX: usize = 30;
/// The room for the playing sign, kept in every list so that the columns stay when a track starts.
const SIGN: usize = 2;

/// What one row has to show.
pub(super) struct Cells<'a> {
    /// The playing sign (`▶ `), or nothing.
    pub sign: &'static str,
    pub name: String,
    /// The artist of a track or an album, or the owner of a playlist.
    pub by: Option<String>,
    pub album: Option<&'a str>,
    pub ms: Option<u64>,
    /// What the row is, for one that opens (`Album ›`). A track has a length instead.
    pub kind: Option<String>,
}

/// The width of each column. `None`: the column is not shown.
#[derive(Default)]
pub(super) struct Columns {
    name: usize,
    by: Option<usize>,
    album: Option<usize>,
    time: Option<usize>,
    /// Too narrow for columns: the cells there are for a row.
    plain: Option<usize>,
}

impl Columns {
    /// The columns for a list drawn `width` wide: each as wide as its longest text, up to a limit, so that a row is
    /// read across without a wide gap. `rows` is the whole list, not only the rows a filter leaves, so that the columns stay where they are while
    /// the filter changes. A column that no row fills is left out.
    pub fn new<'a>(width: u16, rows: impl Iterator<Item = Cells<'a>>) -> Self {
        let width = usize::from(width);
        if width < WITH_COLUMNS {
            return Self {
                plain: Some(width.saturating_sub(CURSOR)),
                ..Self::default()
            };
        }
        let cells = |s: &str| Span::raw(s).width();
        let (mut name, mut by, mut album, mut time, mut kind) = (0, None, None, None, None);
        for r in rows {
            name = name.max(SIGN + cells(&r.name));
            by = by.max(r.by.as_deref().map(cells));
            album = album.max(r.album.map(cells));
            kind = kind.max(r.kind.as_deref().map(cells));
            // Five cells (`12:34`), or more when a row needs them.
            time = time.max(r.ms.map(|ms| mmss(ms).len().max(5)));
        }
        album = album.filter(|_| width >= WITH_ALBUM);
        for column in [&mut by, &mut album].into_iter().flatten() {
            *column = OTHER_MAX.min(*column);
        }
        if by.is_some() || album.is_some() {
            name = name.min(NAME_MAX);
        }
        let gaps = [by, album, time, kind].iter().flatten().count() * GAP.len();
        let mut over = [Some(name), by, album, time, kind, Some(gaps)]
            .iter()
            .flatten()
            .sum::<usize>()
            .saturating_sub(width - CURSOR);
        // Too much for the width: the widest column gives way first.
        while over > 0 {
            let widest = [Some(&mut name), by.as_mut(), album.as_mut()];
            let Some(w) = widest.into_iter().flatten().rev().max_by_key(|w| **w) else {
                break;
            };
            *w = w.saturating_sub(1);
            over -= 1;
        }
        Self {
            name,
            by,
            album,
            time,
            plain: None,
        }
    }

    /// The text of a row.
    pub fn line(&self, row: &Cells) -> String {
        if let Some(room) = self.plain {
            let text = match &row.by {
                Some(by) => format!("{}{} — {by}", row.sign, row.name),
                None => format!("{}{}", row.sign, row.name),
            };
            let Some(kind) = &row.kind else {
                return text;
            };
            let room = room.saturating_sub(GAP.len() + Span::raw(kind).width());
            return format!(
                "{}{GAP}{kind}",
                fit(&text, room.min(Span::raw(&text).width()))
            );
        }
        let mut s = fit(&format!("{}{}", row.sign, row.name), self.name);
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
        if let Some(kind) = &row.kind {
            s.push_str(GAP);
            s.push_str(kind);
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
