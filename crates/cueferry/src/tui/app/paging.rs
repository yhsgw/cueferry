//! Reading a long list page by page: when the cursor comes near the end, the next page is asked for.
//!
//! The rows on screen (an opened list, the search results, the playlists) each have a [`More`] while Spotify has more of
//! them. A page is told apart by its token, which is kept in the `More` it was asked for: closing the list or searching
//! again drops the `More`, and with it the answer.

use super::*;

/// The next page is asked for when the cursor is this close to the last row.
const AHEAD_ROWS: usize = 10;
/// The same for a search, whose pages have only 10 rows.
const AHEAD_ROWS_SEARCH: usize = 3;
/// How long a page that failed is not asked for again (milliseconds).
pub(super) const MORE_RETRY_MS: u64 = 5_000;

/// Where the rows of a list come from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Search { query: String, kind: Kind },
    Playlists,
    Playlist(String),
    Browse(Browse, String),
}

/// Where a page starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Next {
    Offset(u32),
    /// After this ID (the followed artists).
    After(String),
}

/// The rows of a page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rows {
    Items(Vec<Item>),
    Playlists(Vec<Playlist>),
}

/// There is more of a list than what was read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct More {
    source: Source,
    next: Next,
    total: Option<u32>,
    /// The token of the page that was asked for and has not come yet.
    loading: Option<u64>,
    /// After a failure: not before this time (`now_ms`).
    retry_ms: u64,
}

impl More {
    pub fn new(source: Source, next: Next, total: Option<u32>) -> Self {
        Self {
            source,
            next,
            total,
            loading: None,
            retry_ms: 0,
        }
    }

    pub fn next(&self) -> &Next {
        &self.next
    }

    pub fn total(&self) -> Option<u32> {
        self.total
    }

    /// Forget the page that is on its way (its answer is dropped). It is asked for again by the next key.
    pub(super) fn drop_page(&mut self) {
        self.loading = None;
    }

    /// The part that was read became this many rows longer (or shorter), so what is left starts later (or earlier).
    pub(super) fn shift(&mut self, rows: i64) {
        let by = |n: u32| u32::try_from(i64::from(n) + rows).unwrap_or(0);
        if let Next::Offset(n) = &mut self.next {
            *n = by(*n);
        }
        self.total = self.total.map(by);
        self.drop_page();
    }

    pub fn loading(&self) -> bool {
        self.loading.is_some()
    }
}

impl App {
    /// After a key that moves down: ask for the next page if the cursor is near the end of what was read.
    pub(super) fn ask_for_more(&mut self) -> Option<Cmd> {
        if self.mode != Mode::Pick && self.unsettled_here() {
            return None;
        }
        let (now, token) = (self.now_ms, self.more_token + 1);
        let (cursor, len) = match &self.picker {
            Some(p) if self.mode == Mode::Pick => (p.selected, self.pick_candidates().len()),
            // With a filter, near the end of the rows that are drawn.
            _ => {
                let rows = self.visible_rows();
                (rows.partition_point(|&n| n < self.selected), rows.len())
            }
        };
        let more = self.more_here_mut()?;
        let ahead = match more.source {
            Source::Search { .. } => AHEAD_ROWS_SEARCH,
            _ => AHEAD_ROWS,
        };
        if cursor + ahead < len || more.loading() || now < more.retry_ms {
            return None;
        }
        more.loading = Some(token);
        let (source, next) = (more.source.clone(), more.next.clone());
        self.more_token = token;
        Some(Cmd::LoadMore {
            token,
            source,
            next,
        })
    }

    /// What is left of the list on screen.
    pub fn more_here(&self) -> Option<&More> {
        match self.list_view() {
            Some(view) => view.more.as_ref(),
            None if self.tab == Tab::Search => self.results_more.as_ref(),
            None if self.tab == Tab::Library => self.playlists_more.as_ref(),
            None => None,
        }
    }

    fn more_here_mut(&mut self) -> Option<&mut More> {
        if self.mode == Mode::Pick {
            return self.playlists_more.as_mut();
        }
        if let Some(i) = stack_index(self.tab)
            && let Some(level) = self.stacks[i].levels.last_mut()
        {
            return level.view.more.as_mut();
        }
        match self.tab {
            Tab::Search => self.results_more.as_mut(),
            Tab::Library => self.playlists_more.as_mut(),
            _ => None,
        }
    }

    /// Receive a page. It goes to the list that asked for it, wherever that is now; if the list is gone, the page is dropped.
    pub fn on_more(&mut self, token: u64, r: Result<(Rows, Option<More>), String>) {
        let asked = |m: &Option<More>| m.as_ref().is_some_and(|m| m.loading == Some(token));
        let retry_ms = self.now_ms + MORE_RETRY_MS;
        let views = self.stacks.iter_mut().flat_map(|s| &mut s.levels);
        let mut lists = views
            .map(|l| (&mut l.view.items, &mut l.view.more))
            .chain([(&mut self.results, &mut self.results_more)])
            .chain(self.kept.iter_mut().map(|k| (&mut k.items, &mut k.more)));
        let (items, more) = match lists.find(|(_, m)| asked(m)) {
            Some((items, more)) => (Some(items), more),
            None if asked(&self.playlists_more) => (None, &mut self.playlists_more),
            None => return,
        };
        match r {
            Ok((rows, next)) => {
                *more = next;
                match (rows, items) {
                    (Rows::Items(new), Some(items)) => items.extend(new),
                    (Rows::Playlists(new), None) => self.playlists.extend(new),
                    // The answer has the rows of what was asked for.
                    _ => {}
                }
            }
            Err(e) => {
                if let Some(m) = more {
                    m.loading = None;
                    m.retry_ms = retry_ms;
                }
                self.message = Some(Message::error(t!("tui-error", e = e)));
            }
        }
        drop(lists);
        self.settle_cursor();
    }

    /// Receive the first page of the playlists. They are fetched again each time the Library or the picker opens; if the
    /// page and the total are the same as before, the later pages that were read stay.
    pub fn on_playlists(&mut self, list: Vec<Playlist>, more: Option<More>) {
        let had = self.playlists.len();
        let total = |m: &Option<More>, len: usize| m.as_ref().map_or(Some(len as u32), |m| m.total);
        let same = had > list.len()
            && total(&self.playlists_more, had) == total(&more, list.len())
            && self.playlists.iter().zip(&list).all(|(a, b)| a.id == b.id);
        if same {
            self.playlists.splice(..list.len(), list);
        } else {
            self.playlists = list;
            self.playlists_more = more;
        }
        // Adjust only the cursor of the tab being shown (do not move the cursor of another tab).
        if self.tab == Tab::Library && !self.list_open() {
            self.selected = self.selected.min(self.list_len().saturating_sub(1));
            self.settle_cursor();
        }
    }
}
