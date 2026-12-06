//! TUI state and key handling. Independent of the terminal (unit-testable).

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use cueferry_i18n::{t, ts};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Home,
    Search,
    Queue,
    Library,
    Devices,
}

/// The kind of search.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Track,
    Album,
    Artist,
    Playlist,
}

impl Kind {
    pub const ALL: [Kind; 4] = [Kind::Track, Kind::Album, Kind::Artist, Kind::Playlist];

    /// The name passed over IPC (`kind` of `search`).
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Track => "track",
            Kind::Album => "album",
            Kind::Artist => "artist",
            Kind::Playlist => "playlist",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Kind::Track => ts!("tui-kind-tracks"),
            Kind::Album => ts!("tui-kind-albums"),
            Kind::Artist => ts!("tui-kind-artists"),
            Kind::Playlist => ts!("tui-kind-playlists"),
        }
    }

    fn step(self, forward: bool) -> Kind {
        let n = Self::ALL.len();
        let i = Self::ALL.iter().position(|k| *k == self).unwrap_or(0);
        Self::ALL[if forward {
            (i + 1) % n
        } else {
            (i + n - 1) % n
        }]
    }
}

/// The volume (%) moved by one `+`/`-` press.
pub const VOLUME_STEP: i8 = 1;

/// The wait (milliseconds) from when typing stops until a search is sent.
pub const DEBOUNCE_MS: u64 = 400;
/// Wait before fetching the device list again after the playback target changes, and how many extra tries a stale list gets.
const DEVICE_RELOAD_MS: u64 = 500;
/// How long the Home list is kept before it is fetched again (milliseconds).
const HOME_TTL_MS: u64 = 60_000;
/// How long a Home discovery list (mix, top artists, ...) is kept before it is asked for again (milliseconds).
const DISCOVERY_TTL_MS: u64 = 300_000;
const DEVICE_RELOAD_RETRIES: u8 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Normal,
    /// Typing a search term.
    Input,
    /// Choosing the playlist to add a track to.
    Pick,
    /// The action launcher (`?`): choose an action from a filtered list.
    Menu,
}

/// One row of the launcher: the key shown, the description, and the key it presses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MenuEntry {
    pub key: &'static str,
    pub label: &'static str,
    code: KeyCode,
}

/// The state of the launcher.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Menu {
    pub filter: String,
    pub selected: usize,
}

/// The state of the connection to `cueferryd`. While it is down, the display is shown as stale.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Link {
    Connected,
    Disconnected,
}

/// What `o` opens besides a playlist.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Browse {
    /// The tracks of an album.
    Album,
    /// The albums of an artist.
    Artist,
    /// The saved albums (no ID).
    SavedAlbums,
    /// The followed artists (no ID).
    FollowedArtists,
    /// The recently played tracks (no ID).
    Recent,
    /// A mix made from your top tracks (no ID).
    TopMix,
    /// Your top artists (no ID).
    TopArtists,
    /// Long-term favorites you have not played lately (no ID).
    Rediscover,
    /// What your top artists released lately (no ID).
    NewReleases,
}

impl Browse {
    /// The lists on Home that cost Spotify requests and are kept for a few minutes.
    fn is_discovery(self) -> bool {
        matches!(
            self,
            Browse::TopMix | Browse::TopArtists | Browse::Rediscover | Browse::NewReleases
        )
    }
}

/// A request to `cueferryd` that comes from a key press.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cmd {
    Quit,
    /// Switch the display language to the next one (and save the setting).
    CycleLang,
    Play(Option<String>),
    /// Play these tracks in order (the first now, the rest after it).
    PlayTracks(Vec<String>),
    Pause,
    Next,
    Prev,
    /// Play a row of the queue: skip forward to it. `uri` lets `cueferryd` check the row is still the one shown.
    SkipTo {
        index: usize,
        uri: String,
        name: String,
    },
    SeekMs(u64),
    /// A volume change (%). `cueferryd` decides it from the target's volume at the time of the operation, not from the value on screen.
    VolumeDelta(i8),
    Shuffle(bool),
    Repeat(&'static str),
    Search {
        id: u64,
        query: String,
        kind: Kind,
    },
    QueueAdd(String),
    /// Add a track to favorites (Liked Songs); if it is already there, remove it.
    ToggleFavorite(String),
    /// Check whether a track is a favorite (for display).
    CheckLiked(String),
    /// Add a track to the end of a playlist.
    AddToPlaylist {
        id: String,
        name: String,
        uri: String,
    },
    /// On entering the Library tab, fetch the list of playlists.
    LoadPlaylists,
    /// On entering the Devices tab, fetch the list of playback targets.
    LoadDevices,
    /// On entering the Home tab, fetch the recently played albums.
    LoadHome,
    /// Switch the playback target to the device given by name.
    UseDevice(String),
    /// Open a playlist's contents.
    OpenPlaylist {
        /// A number that prevents mixing up results (shared with search). Only the latest is used.
        token: u64,
        id: String,
        name: String,
    },
    /// Open an album's tracks or an artist's albums (the answer replaces the results, like a playlist).
    OpenBrowse {
        token: u64,
        kind: Browse,
        id: String,
        name: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Playlist {
    pub id: String,
    pub name: String,
    pub total_items: Option<u32>,
    /// Whether the contents can be read (you own or collaborate on it). `None` means it cannot be decided.
    pub readable: Option<bool>,
}

/// A device that can be a playback target (a Connect device).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    pub name: String,
    pub kind: String,
    pub is_active: bool,
    /// Cannot be controlled (restricted).
    pub is_restricted: bool,
    pub volume: Option<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub name: String,
    pub uri: String,
    pub detail: Option<String>,
    /// The album (name, URI) of a track, when the answer had it. `o` on the track opens it.
    pub album: Option<(String, String)>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Track {
    /// The track URI. Empty when unknown.
    pub uri: String,
    pub name: String,
    pub artists: Vec<String>,
    pub album: Option<String>,
    pub duration_ms: u64,
}

/// A copy for display of `cueferryd`'s state (the JSON that arrives by subscription).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct View {
    /// Whether the playback backend (Soloist) is connected.
    pub backend_connected: bool,
    pub is_active: bool,
    pub device_name: String,
    pub status: String,
    pub track: Option<Track>,
    pub position_ms: u64,
    pub position_ts_ms: u64,
    pub speed: f64,
    pub volume: u8,
    pub shuffle: bool,
    pub repeat: String,
    pub queue: Vec<Track>,
    /// The target of operations: `soloist` (this PC) or `remote` (another device).
    pub control: String,
}

fn track_of(v: &Value) -> Option<Track> {
    Some(Track {
        uri: v["uri"].as_str().unwrap_or("").to_string(),
        name: v["name"].as_str()?.to_string(),
        artists: v["artists"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default(),
        album: v["album"].as_str().map(str::to_string),
        duration_ms: v["duration_ms"].as_u64().unwrap_or(0),
    })
}

impl View {
    pub fn from_state(v: &Value) -> Self {
        Self {
            backend_connected: v["connected"].as_bool().unwrap_or(false),
            is_active: v["is_active"].as_bool().unwrap_or(false),
            device_name: v["device_name"].as_str().unwrap_or("").to_string(),
            status: v["status"].as_str().unwrap_or("").to_string(),
            track: track_of(&v["track"]),
            position_ms: v["position_ms"].as_u64().unwrap_or(0),
            position_ts_ms: v["position_ts_ms"].as_u64().unwrap_or(0),
            // Without `speed`, assume normal speed while playing (so interpolation does not stop).
            speed: v["speed"]
                .as_f64()
                .unwrap_or(if v["status"].as_str() == Some("playing") {
                    1.0
                } else {
                    0.0
                }),
            volume: v["volume"].as_u64().unwrap_or(0).min(100) as u8,
            shuffle: v["shuffle"].as_bool().unwrap_or(false),
            repeat: v["repeat"].as_str().unwrap_or("off").to_string(),
            queue: v["queue"]
                .as_array()
                .map(|a| a.iter().filter_map(track_of).collect())
                .unwrap_or_default(),
            control: v["control"].as_str().unwrap_or("soloist").to_string(),
        }
    }

    /// The current playback position (milliseconds). While playing, it is interpolated by the time elapsed since the reference time.
    pub fn position_at(&self, now_ms: u64) -> u64 {
        let dur = self.track.as_ref().map_or(u64::MAX, |t| t.duration_ms);
        let pos = if self.status == "playing" && now_ms >= self.position_ts_ms {
            let elapsed = (now_ms - self.position_ts_ms) as f64 * self.speed;
            self.position_ms.saturating_add(elapsed as u64)
        } else {
            self.position_ms
        };
        pos.min(dur)
    }
}

/// A list opened from a tab (a playlist, an album, a mix, ...). It is shown in that tab, over the tab's own content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListView {
    pub title: String,
    pub items: Vec<Item>,
    /// The same content grouped by album (a mix only). `g` switches between the two.
    pub albums: Option<Vec<Item>>,
    pub by_album: bool,
    /// The cursor of the view that is not shown (tracks or albums), so `g` comes back to the same row.
    other_cursor: usize,
}

impl ListView {
    /// The rows being shown.
    pub fn shown(&self) -> &[Item] {
        match (&self.albums, self.by_album) {
            (Some(a), true) => a,
            _ => &self.items,
        }
    }
}

/// A Home discovery list asked for lately, kept so that asking again soon does not spend Spotify requests.
#[derive(Debug, Clone)]
struct Discovered {
    kind: Browse,
    /// When it arrived (`now_ms`).
    at_ms: u64,
    /// The title the list was shown with.
    title: String,
    items: Vec<Item>,
    /// The same rows grouped by album, if it has them.
    albums: Option<Vec<Item>>,
}

/// One opened list, with the cursor of what is below it (the tab's own content, or the list it was opened from).
#[derive(Debug, Clone)]
struct Level {
    view: ListView,
    /// Where the cursor was when this list was opened (Esc puts it back).
    parent_cursor: usize,
}

/// The lists opened in one tab, oldest first. Esc closes the newest.
#[derive(Debug, Clone, Default)]
struct Stack {
    levels: Vec<Level>,
    /// The cursor of what the tab shows (the newest list, or its own content when no list is open) while the tab is not shown.
    top_cursor: usize,
}

/// The tabs that can hold opened lists.
fn stack_index(t: Tab) -> Option<usize> {
    match t {
        Tab::Search => Some(0),
        Tab::Library => Some(1),
        Tab::Home => Some(2),
        Tab::Queue | Tab::Devices => None,
    }
}

/// The state of choosing a playlist. The track to add is fixed when it opens (so it is not mixed up if the track changes meanwhile).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picker {
    pub uri: String,
    pub title: String,
    pub selected: usize,
}

pub struct App {
    pub view: View,
    pub link: Link,
    pub tab: Tab,
    pub mode: Mode,
    pub input: String,
    pub results: Vec<Item>,
    /// The lists opened in the Search, Library, and Home tabs. Each tab keeps its own, so leaving and coming back finds them as they were.
    stacks: [Stack; 3],
    /// The Home discovery lists asked for lately: what, when (`now_ms`), the rows, and the rows by album.
    discovery: Vec<Discovered>,
    /// The tab the latest opened list was asked for (the answer is shown there even if the user has moved on).
    open_tab: Tab,
    pub selected: usize,
    pub last_search_id: u64,
    /// A search was sent and its answer has not come yet. While it is true, closing a list does not move
    /// `last_search_id` (there is no pending list to cancel: asking for a list would have superseded the search).
    search_pending: bool,
    /// The kind of search.
    pub kind: Kind,
    /// The latest search sent (so the same content is not sent twice in a row). Cleared on failure.
    sent: Option<(Kind, String)>,
    /// When the search term was last edited. When the wait has passed, the search is sent.
    edited_ms: Option<u64>,
    pub playlists: Vec<Playlist>,
    /// The Home tab: the recently played albums, newest first.
    pub home: Vec<Item>,
    /// When the Home list was last fetched (it is not fetched again within `HOME_TTL_MS`).
    home_loaded_ms: Option<u64>,
    /// The last fetch of the Home list failed (so "loading" is not shown any more).
    home_failed: bool,
    /// The Home list was asked for when the link first came up (a reconnection does not ask again).
    home_asked_at_start: bool,
    pub devices: Vec<Device>,
    /// When to fetch the device list again (the list lags behind a change of target).
    devices_reload_at: Option<u64>,
    /// How many more times a list that disagrees with the playback state may be fetched again.
    devices_retries: u8,
    pub picker: Option<Picker>,
    pub menu: Menu,
    /// The last known answer to whether it is a favorite (the track URI and the result).
    liked: Option<(String, bool)>,
    /// The URI of the track last asked about for favorite status (so the same track is not asked again).
    liked_asked: Option<String>,
    /// The latest result or error to display.
    pub message: Option<String>,
    pub now_ms: u64,
    /// The user's key settings (`keys.conf`). By default every key is as it is.
    pub keymap: super::keys::KeyMap,
}

impl Default for App {
    fn default() -> Self {
        Self::new()
    }
}

/// Rows moved by PageUp / PageDown.
const PAGE_ROWS: usize = 10;

impl App {
    pub fn new() -> Self {
        Self {
            view: View::default(),
            link: Link::Disconnected,
            tab: Tab::Search,
            mode: Mode::Normal,
            input: String::new(),
            results: Vec::new(),
            stacks: Default::default(),
            discovery: Vec::new(),
            open_tab: Tab::Search,
            selected: 0,
            last_search_id: 0,
            search_pending: false,
            kind: Kind::Track,
            sent: None,
            edited_ms: None,
            playlists: Vec::new(),
            home: Vec::new(),
            menu: Menu::default(),
            home_loaded_ms: None,
            home_failed: false,
            home_asked_at_start: false,
            devices: Vec::new(),
            devices_reload_at: None,
            devices_retries: 0,
            picker: None,
            liked: None,
            liked_asked: None,
            message: None,
            now_ms: 0,
            keymap: super::keys::KeyMap::default(),
        }
    }

    pub fn set_state(&mut self, v: &Value) {
        let before = std::mem::replace(&mut self.view, View::from_state(v));
        // The playback target changed (here or in another app): fetch the device list again so the mark (*) follows.
        let moved = before.device_name != self.view.device_name
            || before.control != self.view.control
            || before.is_active != self.view.is_active;
        if moved && self.tab == Tab::Devices {
            self.devices_retries = DEVICE_RELOAD_RETRIES;
            self.devices_reload_at = Some(self.now_ms + DEVICE_RELOAD_MS);
        }
        // When the queue shrinks, keep the displayed cursor from going out of range.
        if self.tab == Tab::Queue {
            self.selected = self.selected.min(self.view.queue.len().saturating_sub(1));
        }
    }

    pub fn position_now(&self) -> u64 {
        self.view.position_at(self.now_ms)
    }

    /// Receive a command's result. A silent success does not clear the message being shown (searching, an error).
    pub fn on_command_done(&mut self, r: Result<String, String>) {
        match r {
            Ok(t) if t.is_empty() => {}
            Ok(t) => self.message = Some(t),
            Err(e) => self.message = Some(t!("tui-error", e = e)),
        }
    }

    pub fn on_playlists(&mut self, list: Vec<Playlist>) {
        self.playlists = list;
        // Adjust only the cursor of the tab being shown (do not move the cursor of another tab).
        if self.tab == Tab::Library && !self.list_open() {
            self.selected = self.selected.min(self.playlists.len().saturating_sub(1));
        }
    }

    pub fn on_devices(&mut self, list: Vec<Device>) {
        self.devices = list;
        // Spotify's list can lag behind the real state. If the mark disagrees with the state, ask again a few times.
        let name = &self.view.device_name;
        let marked = self.devices.iter().find(|d| d.is_active).map(|d| &d.name);
        if self.tab == Tab::Devices && !name.is_empty() && marked != Some(name) {
            if self.devices_retries > 0 {
                self.devices_retries -= 1;
                self.devices_reload_at = Some(self.now_ms + DEVICE_RELOAD_MS * 2);
            }
        } else {
            self.devices_reload_at = None;
        }
        // Adjust only the cursor of the tab being shown.
        if self.tab == Tab::Devices {
            self.selected = self.selected.min(self.devices.len().saturating_sub(1));
        }
    }

    pub fn on_home(&mut self, r: Result<Vec<Item>, String>) {
        match r {
            Ok(items) => {
                self.home = items;
                self.home_loaded_ms = Some(self.now_ms);
                // The error of the failed fetch is out of date now.
                if self.home_failed {
                    self.message = None;
                }
                self.home_failed = false;
                // Adjust only the cursor of the tab being shown.
                if self.tab == Tab::Home && !self.list_open() {
                    self.selected = self.selected.min(self.home.len().saturating_sub(1));
                }
            }
            Err(e) => {
                self.home_failed = true;
                self.message = Some(t!("tui-home-failed", e = e));
            }
        }
    }

    /// Start on the Home tab (the first tab). The list is asked for when the link comes up ([`App::on_link_up`]).
    pub fn start_on_home(&mut self) {
        self.switch_to(Tab::Home);
    }

    /// The Home list has not arrived yet (and did not fail).
    pub fn home_loading(&self) -> bool {
        self.home_loaded_ms.is_none() && !self.home_failed
    }

    /// The last fetch of the Home list failed.
    pub fn home_failed(&self) -> bool {
        self.home_failed
    }

    /// The link to the daemon came up. If the app started on Home, ask for its list (once: a reconnection does not).
    pub fn on_link_up(&mut self) -> Option<Cmd> {
        if self.home_asked_at_start || self.tab != Tab::Home || self.home_loaded_ms.is_some() {
            return None;
        }
        self.home_asked_at_start = true;
        Some(Cmd::LoadHome)
    }

    pub fn on_devices_error(&mut self, e: String) {
        self.message = Some(t!("tui-devices-failed", e = e));
    }

    pub fn on_playlists_error(&mut self, e: String) {
        self.message = Some(t!("tui-playlists-failed", e = e));
    }

    /// Show the opened playlist's contents as a list in the tab it was opened from. Playing and queueing tracks then work as they are.
    /// A result whose `token` is not the latest (another search or action came later) is discarded.
    pub fn on_playlist_items(&mut self, token: u64, name: &str, r: Result<Vec<Item>, String>) {
        let message = t!("tui-opened-playlist", name = name);
        self.on_opened(token, message, r, None);
    }

    /// The answer to opening an album or an artist (the same handling as a playlist).
    pub fn on_browse_items(
        &mut self,
        token: u64,
        kind: Browse,
        name: &str,
        r: Result<Vec<Item>, String>,
    ) {
        self.on_browse_albums(token, kind, name, r, None);
    }

    /// Like `on_browse_items`, with the same content grouped by album (the mix).
    pub fn on_browse_albums(
        &mut self,
        token: u64,
        kind: Browse,
        name: &str,
        r: Result<Vec<Item>, String>,
        albums: Option<Vec<Item>>,
    ) {
        let message = match kind {
            Browse::Album => t!("tui-opened-album", name = name),
            Browse::Artist => t!("tui-opened-artist", name = name),
            Browse::SavedAlbums => ts!("tui-opened-saved-albums").to_string(),
            Browse::FollowedArtists => ts!("tui-opened-followed-artists").to_string(),
            Browse::Recent => ts!("tui-opened-recent").to_string(),
            Browse::TopMix => ts!("tui-opened-top-mix").to_string(),
            Browse::TopArtists => ts!("tui-opened-top-artists").to_string(),
            Browse::Rediscover => ts!("tui-opened-rediscover").to_string(),
            Browse::NewReleases => ts!("tui-opened-new-releases").to_string(),
        };
        // Keep a discovery list that arrived (and is still wanted), so asking again soon does not spend requests.
        if kind.is_discovery()
            && token == self.last_search_id
            && let Ok(items) = &r
        {
            self.discovery.retain(|d| d.kind != kind);
            self.discovery.push(Discovered {
                kind,
                at_ms: self.now_ms,
                title: message.clone(),
                items: items.clone(),
                albums: albums.clone(),
            });
        }
        self.on_opened(token, message, r, albums);
    }

    fn on_opened(
        &mut self,
        token: u64,
        message: String,
        r: Result<Vec<Item>, String>,
        albums: Option<Vec<Item>>,
    ) {
        if token != self.last_search_id {
            return;
        }
        match r {
            Ok(items) => {
                self.message = Some(message.clone());
                let view = ListView {
                    title: message,
                    items,
                    albums,
                    by_album: false,
                    other_cursor: 0,
                };
                self.push_view(self.open_tab, view);
            }
            Err(e) => self.message = Some(t!("tui-error", e = e)),
        }
    }

    /// Open a list in `origin`'s tab, over what it shows. If the user is on that tab, the cursor goes to the top of the new list.
    fn push_view(&mut self, origin: Tab, view: ListView) {
        let Some(i) = stack_index(origin) else {
            return;
        };
        let shown = self.tab == origin;
        let st = &mut self.stacks[i];
        let below = if shown { self.selected } else { st.top_cursor };
        st.levels.push(Level {
            view,
            parent_cursor: below,
        });
        st.top_cursor = 0;
        if shown {
            self.selected = 0;
        }
    }

    /// Close the newest list of the current tab (if any) and put the cursor back where it was.
    /// Esc and `q` inside a list: close the newest list of this tab.
    fn close_list(&mut self) -> Option<Cmd> {
        self.message = None;
        // A list that was asked for but has not arrived yet is no longer wanted (unless a search is the one in flight).
        if !self.search_pending {
            self.last_search_id += 1;
        }
        self.pop_view();
        None
    }

    fn pop_view(&mut self) {
        let Some(i) = stack_index(self.tab) else {
            return;
        };
        let st = &mut self.stacks[i];
        if let Some(level) = st.levels.pop() {
            self.selected = level.parent_cursor;
            self.selected = self.selected.min(self.list_len().saturating_sub(1));
        }
    }

    /// Whether the current tab is showing an opened list (and not its own content).
    pub fn list_open(&self) -> bool {
        self.list_view().is_some()
    }

    /// The opened list the current tab is showing.
    pub fn list_view(&self) -> Option<&ListView> {
        self.stacks[stack_index(self.tab)?]
            .levels
            .last()
            .map(|l| &l.view)
    }

    fn list_view_mut(&mut self) -> Option<&mut ListView> {
        self.stacks[stack_index(self.tab)?]
            .levels
            .last_mut()
            .map(|l| &mut l.view)
    }

    /// The rows of the item list on screen: an opened list, or the search results. `None` on tabs that show something else.
    fn shown_items(&self) -> Option<&[Item]> {
        match self.list_view() {
            Some(v) => Some(v.shown()),
            None if self.tab == Tab::Search => Some(&self.results),
            None => None,
        }
    }

    /// Prepare to ask for a list to open in the current tab. Returns the number that tells the answer apart from older ones.
    fn begin_open(&mut self) -> u64 {
        // A search still in flight is superseded: its answer will be dropped, so the same term can be sent again.
        if self.search_pending {
            self.search_pending = false;
            self.sent = None;
        }
        self.last_search_id += 1;
        self.open_tab = self.tab;
        self.last_search_id
    }

    /// Move to a tab, keeping the lists each tab has open. A tab with an open list comes back with its cursor.
    fn switch_to(&mut self, t: Tab) {
        if t == self.tab {
            return;
        }
        // The tabs that can hold lists remember their cursor (of the list, or of their own content). The queue and
        // the devices follow live state, so they start at the top.
        if let Some(i) = stack_index(self.tab) {
            self.stacks[i].top_cursor = self.selected;
        }
        self.tab = t;
        self.selected = stack_index(t).map_or(0, |i| self.stacks[i].top_cursor);
        self.selected = self.selected.min(self.list_len().saturating_sub(1));
    }

    /// The URI of the playing track (only when it can be treated as a track).
    fn playing_uri(&self) -> Option<String> {
        let t = self.view.track.as_ref()?;
        is_track(&t.uri).then(|| t.uri.clone())
    }

    /// Receive the answer on whether it is a favorite. The answer is kept per track, and an old track's answer is not used for display.
    pub fn on_liked(&mut self, uri: &str, saved: bool) {
        self.liked = Some((uri.to_string(), saved));
    }

    /// Whether the playing track is a favorite. `None` while it is not known yet (or only another track's answer is held).
    pub fn liked_of_playing(&self) -> Option<bool> {
        let uri = self.playing_uri()?;
        match &self.liked {
            Some((u, saved)) if *u == uri => Some(*saved),
            _ => None,
        }
    }

    /// Playlists that can be chosen as a destination: only your own (or collaborative). For ones that cannot be decided, let the user try.
    pub fn pick_candidates(&self) -> Vec<&Playlist> {
        self.playlists
            .iter()
            .filter(|p| p.readable != Some(false))
            .collect()
    }

    /// The track selected in the list (URI and name). `None` if it is not a track or nothing is selected.
    fn selected_track(&self) -> Option<(String, String)> {
        if self.tab == Tab::Queue {
            return self
                .view
                .queue
                .get(self.selected)
                .map(|t| (t.uri.clone(), t.name.clone()));
        }
        self.shown_items()?
            .get(self.selected)
            .map(|i| (i.uri.clone(), i.name.clone()))
    }

    /// The target of `f`/`c` (the playing track) or of `F`/`C` (the selected track). If it is not a track, show the reason and return `None`.
    fn track_target(&mut self, selected: bool) -> Option<(String, String)> {
        let found = if selected {
            self.selected_track()
        } else {
            self.view
                .track
                .as_ref()
                .map(|t| (t.uri.clone(), t.name.clone()))
        };
        match found {
            Some((uri, name)) if is_track(&uri) => Some((uri, name)),
            Some(_) => {
                self.message = Some(ts!("tui-only-tracks").into());
                None
            }
            None => {
                self.message = Some(if selected {
                    ts!("tui-no-track-selected").into()
                } else {
                    ts!("tui-nothing-playing").into()
                });
                None
            }
        }
    }

    /// The actions the launcher offers on the current tab. A row may still do nothing (for example, no track selected), as the key itself would.
    pub fn menu_entries(&self) -> Vec<MenuEntry> {
        super::actions::actions(self)
            .into_iter()
            .filter_map(|a| {
                Some(MenuEntry {
                    key: a.key,
                    label: a.label,
                    code: a.press?,
                })
            })
            .collect()
    }

    /// What `o` opens for the selected row: a playlist, an album, an artist, or the album of a track.
    /// Returns what to open (`None` for a playlist, else the kind of browse, with its ID) and the name.
    fn open_target(&self) -> Option<((Option<Browse>, String), String)> {
        let it = self.selected_item()?;
        let id_of = |uri: &str, prefix: &str| uri.strip_prefix(prefix).map(str::to_string);
        if let Some(id) = id_of(&it.uri, "spotify:playlist:") {
            return Some(((None, id), it.name.clone()));
        }
        if let Some(id) = id_of(&it.uri, "spotify:album:") {
            return Some(((Some(Browse::Album), id), it.name.clone()));
        }
        if let Some(id) = id_of(&it.uri, "spotify:artist:") {
            return Some(((Some(Browse::Artist), id), it.name.clone()));
        }
        // A track opens the album it is on.
        let (name, uri) = it.album.as_ref()?;
        Some((
            (Some(Browse::Album), id_of(uri, "spotify:album:")?),
            name.clone(),
        ))
    }

    /// Whether the launcher's row for `key` would do something now. A row that would do nothing for the selected row is not offered.
    fn menu_applies(&self, key: &str) -> bool {
        let on_items = self.shown_items().is_some();
        let selected = self.selected_item();
        match key {
            "o" if on_items => self.open_target().is_some(),
            "o" => self
                .home
                .get(self.selected)
                .is_some_and(|i| i.uri.starts_with("spotify:album:")),
            "a" => selected.is_some_and(|i| is_playable(&i.uri)),
            "Enter" if on_items => {
                selected.is_some_and(|i| is_playable(&i.uri) || is_context(&i.uri))
            }
            "Enter" => match self.tab {
                Tab::Home => !self.home.is_empty(),
                Tab::Library => !self.playlists.is_empty(),
                Tab::Queue => !self.view.queue.is_empty(),
                Tab::Devices => !self.devices.is_empty(),
                Tab::Search => false,
            },
            "P" if on_items => selected.is_some_and(|i| is_playable(&i.uri)),
            "P" => !self.playlists.is_empty(),
            "F" | "C" => self.selected_track().is_some_and(|(uri, _)| is_track(&uri)),
            "f" | "c" => self.playing_uri().is_some(),
            _ => true,
        }
    }

    /// The rows that match the filter (a case-insensitive part of the description or the key).
    pub fn menu_visible(&self) -> Vec<MenuEntry> {
        let f = self.menu.filter.to_lowercase();
        self.menu_entries()
            .into_iter()
            .filter(|m| self.menu_applies(m.key))
            .filter(|m| {
                // The key as shown (after the user's rebinding) is what the user types.
                f.is_empty()
                    || m.label.to_lowercase().contains(&f)
                    || self.keymap.show(m.key).to_lowercase() == f
            })
            .collect()
    }

    fn handle_menu_key(&mut self, key: KeyEvent) -> Option<Cmd> {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let len = self.menu_visible().len();
        match key.code {
            KeyCode::Esc => {
                self.mode = Mode::Normal;
                None
            }
            KeyCode::Down => self.menu_move(len, true),
            KeyCode::Up => self.menu_move(len, false),
            KeyCode::Char('n') if ctrl => self.menu_move(len, true),
            KeyCode::Char('p') if ctrl => self.menu_move(len, false),
            KeyCode::Backspace => {
                self.menu.filter.pop();
                self.menu.selected = 0;
                None
            }
            KeyCode::Char(c) if !ctrl => {
                self.menu.filter.push(c);
                self.menu.selected = 0;
                None
            }
            KeyCode::Enter => {
                let entry = *self.menu_visible().get(self.menu.selected)?;
                self.mode = Mode::Normal;
                self.run_normal_key(KeyEvent::new(entry.code, KeyModifiers::NONE))
            }
            _ => None,
        }
    }

    fn menu_move(&mut self, len: usize, forward: bool) -> Option<Cmd> {
        self.menu.selected = if forward {
            (self.menu.selected + 1).min(len.saturating_sub(1))
        } else {
            self.menu.selected.saturating_sub(1)
        };
        None
    }

    fn handle_pick_key(&mut self, key: KeyEvent) -> Option<Cmd> {
        let n = self.pick_candidates().len();
        match key.code {
            KeyCode::Esc => {
                self.picker = None;
                self.mode = Mode::Normal;
                None
            }
            KeyCode::Down | KeyCode::Char('j') => {
                if let Some(p) = &mut self.picker
                    && p.selected + 1 < n
                {
                    p.selected += 1;
                }
                None
            }
            KeyCode::Up | KeyCode::Char('k') => {
                if let Some(p) = &mut self.picker {
                    p.selected = p.selected.saturating_sub(1);
                }
                None
            }
            KeyCode::Enter => {
                let pick = self.picker.clone()?;
                let Some(target) = self
                    .pick_candidates()
                    .get(pick.selected)
                    .map(|p| (p.id.clone(), p.name.clone()))
                else {
                    // The list has not arrived yet, or there is nothing to add to.
                    self.message = Some(ts!("tui-no-playlist-loading").into());
                    return None;
                };
                self.picker = None;
                self.mode = Mode::Normal;
                Some(Cmd::AddToPlaylist {
                    id: target.0,
                    name: target.1,
                    uri: pick.uri,
                })
            }
            _ => None,
        }
    }

    /// Receive search results. A result of an old search (its `id` is not the latest) is discarded.
    pub fn on_search_result(&mut self, id: u64, items: Vec<Item>) {
        if id != self.last_search_id {
            return;
        }
        self.search_pending = false;
        self.results = items;
        // The new results are what the Search tab shows now; lists opened from the older ones are closed.
        self.stacks[0] = Stack::default();
        if self.tab == Tab::Search {
            self.selected = 0;
        }
        self.message = if self.results.is_empty() {
            Some(ts!("tui-no-results").into())
        } else {
            None
        };
    }

    /// Receive a search failure. A failure of an old search is ignored. A failed search can be redone with Enter.
    pub fn on_search_error(&mut self, id: u64, e: String) {
        if id != self.last_search_id {
            return;
        }
        self.search_pending = false;
        self.sent = None;
        self.message = Some(t!("tui-search-failed", e = e));
    }

    /// Receive the passing of time. When typing has paused for `DEBOUNCE_MS`, send the search.
    pub fn on_tick(&mut self) -> Option<Cmd> {
        if let Some(at) = self.devices_reload_at
            && self.now_ms >= at
        {
            self.devices_reload_at = None;
            if self.tab == Tab::Devices {
                return Some(Cmd::LoadDevices);
            }
        }
        // When the playing track changes, ask whether it is a favorite (even while typing).
        if self.link == Link::Connected
            && let Some(uri) = self.playing_uri()
            && self.liked_asked.as_deref() != Some(&uri)
        {
            self.liked_asked = Some(uri.clone());
            return Some(Cmd::CheckLiked(uri));
        }
        if self.mode != Mode::Input {
            return None;
        }
        let t = self.edited_ms?;
        if self.now_ms.saturating_sub(t) < DEBOUNCE_MS {
            return None;
        }
        self.submit_search()
    }

    /// Search with the current term and kind. If it is empty or the same as the last one, do not send.
    fn submit_search(&mut self) -> Option<Cmd> {
        self.edited_ms = None;
        let query = self.input.trim().to_string();
        if query.is_empty() || self.sent.as_ref() == Some(&(self.kind, query.clone())) {
            return None;
        }
        self.last_search_id += 1;
        self.search_pending = true;
        self.message = Some(ts!("tui-searching").into());
        self.sent = Some((self.kind, query.clone()));
        Some(Cmd::Search {
            id: self.last_search_id,
            query,
            kind: self.kind,
        })
    }

    /// Switch the kind. If there is a search term, search again with the new kind (the old kind's results are cleared).
    /// `[` and `]` in normal mode. On an opened list there is no search to redo, so say so instead of changing the kind.
    fn change_kind_key(&mut self, forward: bool) -> Option<Cmd> {
        if self.tab == Tab::Search && self.list_open() {
            self.message = Some(ts!("tui-kind-not-for-lists").into());
            return None;
        }
        self.change_kind(forward)
    }

    fn change_kind(&mut self, forward: bool) -> Option<Cmd> {
        self.kind = self.kind.step(forward);
        let cmd = self.submit_search();
        if cmd.is_some() {
            self.results.clear();
            self.selected = 0;
        }
        cmd
    }

    fn list_len(&self) -> usize {
        if let Some(v) = self.list_view() {
            return v.shown().len();
        }
        match self.tab {
            Tab::Search => self.results.len(),
            Tab::Queue => self.view.queue.len(),
            Tab::Library => self.playlists.len(),
            Tab::Devices => self.devices.len(),
            Tab::Home => self.home.len(),
        }
    }

    fn selected_item(&self) -> Option<&Item> {
        self.shown_items()?.get(self.selected)
    }

    pub fn handle_key(&mut self, key: KeyEvent) -> Option<Cmd> {
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            return Some(Cmd::Quit);
        }
        match self.mode {
            Mode::Input => self.handle_input_key(key),
            Mode::Pick => self.handle_pick_key(key),
            Mode::Menu => self.handle_menu_key(key),
            Mode::Normal => self.handle_normal_key(key),
        }
    }

    fn handle_input_key(&mut self, key: KeyEvent) -> Option<Cmd> {
        match key.code {
            KeyCode::Esc => {
                self.mode = Mode::Normal;
                self.edited_ms = None;
                None
            }
            KeyCode::Enter => {
                self.mode = Mode::Normal;
                self.submit_search()
            }
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.input.clear();
                self.edited_ms = Some(self.now_ms);
                None
            }
            KeyCode::Tab => self.change_kind(true),
            KeyCode::BackTab => self.change_kind(false),
            // While typing, the user can move over the results.
            KeyCode::Down => {
                if self.selected + 1 < self.list_len() {
                    self.selected += 1;
                }
                None
            }
            KeyCode::Up => {
                self.selected = self.selected.saturating_sub(1);
                None
            }
            KeyCode::Backspace => {
                self.input.pop();
                self.edited_ms = Some(self.now_ms);
                None
            }
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.input.push(c);
                self.edited_ms = Some(self.now_ms);
                None
            }
            _ => None,
        }
    }

    fn handle_normal_key(&mut self, mut key: KeyEvent) -> Option<Cmd> {
        // Apply the user's key settings: a rebound key acts as the default key of its action.
        if let KeyCode::Char(c) = key.code {
            // Ctrl combinations are not bound to anything here (Ctrl-C is handled before this).
            if key.modifiers.contains(KeyModifiers::CONTROL) {
                return None;
            }
            key.code = KeyCode::Char(self.keymap.translate(c)?);
        }
        self.run_normal_key(key)
    }

    /// The action of a default key. The launcher calls this directly, so the user's key settings do not apply.
    fn run_normal_key(&mut self, key: KeyEvent) -> Option<Cmd> {
        match key.code {
            KeyCode::Char('?') => {
                self.menu = Menu::default();
                self.mode = Mode::Menu;
                None
            }
            // Inside an opened list `q` goes back like Esc; at the root it quits (Ctrl-C quits from anywhere).
            KeyCode::Char('q') if self.list_open() => self.close_list(),
            KeyCode::Char('q') => Some(Cmd::Quit),
            KeyCode::Char('L') => Some(Cmd::CycleLang),
            KeyCode::Char(' ') => Some(if self.view.status == "playing" {
                Cmd::Pause
            } else {
                Cmd::Play(None)
            }),
            KeyCode::Char('n') => Some(Cmd::Next),
            KeyCode::Char('p') => Some(Cmd::Prev),
            // Even on rapid presses, use the value sent just before as the base (advance the apparent value until the server state arrives).
            KeyCode::Char('+') | KeyCode::Char('=') => {
                // Advance only the display for now (the next state corrects it to the real value).
                self.view.volume = self.view.volume.saturating_add(VOLUME_STEP as u8).min(100);
                Some(Cmd::VolumeDelta(VOLUME_STEP))
            }
            KeyCode::Char('-') => {
                self.view.volume = self.view.volume.saturating_sub(VOLUME_STEP as u8);
                Some(Cmd::VolumeDelta(-VOLUME_STEP))
            }
            KeyCode::Left | KeyCode::Char('h') => Some(Cmd::SeekMs(self.seek_target(-10_000))),
            KeyCode::Right | KeyCode::Char('l') => Some(Cmd::SeekMs(self.seek_target(10_000))),
            KeyCode::Char('s') => {
                self.view.shuffle = !self.view.shuffle;
                Some(Cmd::Shuffle(self.view.shuffle))
            }
            KeyCode::Char('r') => {
                let next = match self.view.repeat.as_str() {
                    "off" | "" => "context",
                    "context" => "track",
                    _ => "off",
                };
                self.view.repeat = next.to_string();
                Some(Cmd::Repeat(next))
            }
            KeyCode::Char(c @ ('f' | 'F')) => {
                let (uri, _) = self.track_target(c == 'F')?;
                Some(Cmd::ToggleFavorite(uri))
            }
            KeyCode::Char(c @ ('c' | 'C')) => {
                let (uri, title) = self.track_target(c == 'C')?;
                self.picker = Some(Picker {
                    uri,
                    title,
                    selected: 0,
                });
                self.mode = Mode::Pick;
                // Fetch the list again each time it opens (to reflect changes made elsewhere).
                Some(Cmd::LoadPlaylists)
            }
            KeyCode::Char('/') => {
                self.switch_to(Tab::Search);
                // Searching shows the search: lists opened over the results are closed (so the same term can be searched again).
                self.stacks[0] = Stack::default();
                self.selected = 0;
                self.mode = Mode::Input;
                // The previous term stays, so it can be edited (Ctrl-U clears it).
                self.edited_ms = None;
                None
            }
            KeyCode::Char(']') if self.tab == Tab::Search => self.change_kind_key(true),
            KeyCode::Char('[') if self.tab == Tab::Search => self.change_kind_key(false),
            // Open a playlist, an album, or an artist from the list on screen, over it.
            KeyCode::Char('o') if self.shown_items().is_some() => {
                let (open, name) = self.open_target()?;
                let token = self.begin_open();
                Some(match open {
                    (None, id) => Cmd::OpenPlaylist { token, id, name },
                    (Some(kind), id) => Cmd::OpenBrowse {
                        token,
                        kind,
                        id,
                        name,
                    },
                })
            }
            KeyCode::Tab => {
                let next = match self.tab {
                    Tab::Home => Tab::Search,
                    Tab::Search => Tab::Queue,
                    Tab::Queue => Tab::Library,
                    Tab::Library => Tab::Devices,
                    Tab::Devices => Tab::Home,
                };
                self.goto(next)
            }
            KeyCode::Char('1') => self.goto(Tab::Home),
            KeyCode::Char('2') => self.goto(Tab::Search),
            KeyCode::Char('3') => self.goto(Tab::Queue),
            KeyCode::Char('4') => self.goto(Tab::Library),
            KeyCode::Char('5') => self.goto(Tab::Devices),
            KeyCode::Char('j') | KeyCode::Down => {
                if self.selected + 1 < self.list_len() {
                    self.selected += 1;
                }
                None
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.selected = self.selected.saturating_sub(1);
                None
            }
            KeyCode::PageDown => {
                self.selected = (self.selected + PAGE_ROWS).min(self.list_len().saturating_sub(1));
                None
            }
            KeyCode::PageUp => {
                self.selected = self.selected.saturating_sub(PAGE_ROWS);
                None
            }
            KeyCode::Home | KeyCode::Char('g') => {
                self.selected = 0;
                None
            }
            KeyCode::End | KeyCode::Char('G') => {
                self.selected = self.list_len().saturating_sub(1);
                None
            }
            // In the library, play the playlist (one whose contents cannot be read can still be played).
            KeyCode::Char(c @ ('A' | 'R' | 'H'))
                if self.tab == Tab::Library && !self.list_open() =>
            {
                let kind = match c {
                    'A' => Browse::SavedAlbums,
                    'R' => Browse::FollowedArtists,
                    _ => Browse::Recent,
                };
                Some(Cmd::OpenBrowse {
                    token: self.begin_open(),
                    kind,
                    id: String::new(),
                    name: String::new(),
                })
            }
            // In a list or the search results: play from the selected row to the end (at most what the daemon accepts).
            KeyCode::Char('P') if self.shown_items().is_some() => {
                let rows = self.shown_items()?;
                if rows.is_empty() {
                    return None;
                }
                // The cursor has to be on a track; rows that are not tracks further down are left out.
                if !rows.get(self.selected).is_some_and(|i| is_playable(&i.uri)) {
                    self.message = Some(ts!("tui-play-from-here-tracks").into());
                    return None;
                }
                let uris: Vec<String> = rows
                    .iter()
                    .skip(self.selected)
                    .filter(|i| is_playable(&i.uri))
                    .take(cueferry_proto::PLAY_TRACKS_MAX)
                    .map(|i| i.uri.clone())
                    .collect();
                Some(Cmd::PlayTracks(uris))
            }
            KeyCode::Char('P') if self.tab == Tab::Library && !self.list_open() => {
                let p = self.playlists.get(self.selected)?;
                Some(Cmd::Play(Some(format!("spotify:playlist:{}", p.id))))
            }
            KeyCode::Enter if self.tab == Tab::Devices => {
                let d = self.devices.get(self.selected)?;
                if d.is_active {
                    self.message = Some(t!("tui-device-already-active", name = d.name));
                    return None;
                }
                if d.is_restricted {
                    self.message = Some(t!("tui-device-restricted", name = d.name));
                    return None;
                }
                self.message = Some(t!("tui-device-switching", name = d.name));
                Some(Cmd::UseDevice(d.name.clone()))
            }
            KeyCode::Enter if self.tab == Tab::Queue => {
                let t = self.view.queue.get(self.selected)?;
                if self.selected >= cueferry_proto::SKIP_TO_MAX_ROWS {
                    self.message = Some(t!(
                        "tui-skip-rows-limit",
                        rows = cueferry_proto::SKIP_TO_MAX_ROWS
                    ));
                    return None;
                }
                self.message = Some(t!("tui-skip-ahead", name = t.name));
                Some(Cmd::SkipTo {
                    index: self.selected,
                    uri: t.uri.clone(),
                    name: t.name.clone(),
                })
            }
            KeyCode::Enter if self.tab == Tab::Home && !self.list_open() => {
                let it = self.home.get(self.selected)?;
                Some(Cmd::Play(Some(it.uri.clone())))
            }
            // Your own mix and your top artists, opened in the results list (Esc comes back here).
            KeyCode::Char(c @ ('m' | 't' | 'd' | 'w'))
                if self.tab == Tab::Home && !self.list_open() =>
            {
                let kind = match c {
                    'm' => Browse::TopMix,
                    't' => Browse::TopArtists,
                    'd' => Browse::Rediscover,
                    _ => Browse::NewReleases,
                };
                // Asked for a few minutes ago: show that again instead of asking Spotify.
                if let Some(Discovered {
                    title,
                    items,
                    albums,
                    ..
                }) = self
                    .discovery
                    .iter()
                    .find(|d| {
                        d.kind == kind && self.now_ms.saturating_sub(d.at_ms) <= DISCOVERY_TTL_MS
                    })
                    .cloned()
                {
                    // The same as a fresh answer: this also cancels a request that is still on its way.
                    self.begin_open();
                    self.message = Some(title.clone());
                    self.push_view(
                        Tab::Home,
                        ListView {
                            title,
                            items,
                            albums,
                            by_album: false,
                            other_cursor: 0,
                        },
                    );
                    return None;
                }
                Some(Cmd::OpenBrowse {
                    token: self.begin_open(),
                    kind,
                    id: String::new(),
                    name: String::new(),
                })
            }
            // Open the tracks of the selected album in the results list (Esc comes back here).
            KeyCode::Char('o') if self.tab == Tab::Home && !self.list_open() => {
                let it = self.home.get(self.selected)?;
                let id = it.uri.strip_prefix("spotify:album:")?.to_string();
                let name = it.name.clone();
                Some(Cmd::OpenBrowse {
                    token: self.begin_open(),
                    kind: Browse::Album,
                    id,
                    name,
                })
            }
            KeyCode::Enter if self.tab == Tab::Library && !self.list_open() => {
                let p = self.playlists.get(self.selected)?;
                // The contents of someone else's playlist cannot be fetched because of a Spotify rule. Play it without opening it.
                if p.readable == Some(false) {
                    self.message = Some(ts!("tui-playlist-play-only").into());
                    return Some(Cmd::Play(Some(format!("spotify:playlist:{}", p.id))));
                }
                let (id, name) = (p.id.clone(), p.name.clone());
                Some(Cmd::OpenPlaylist {
                    // A number shared with search. Results of earlier searches, or of a list opened earlier, are not used.
                    token: self.begin_open(),
                    id,
                    name,
                })
            }
            KeyCode::Enter => {
                let it = self.selected_item()?;
                if is_playable(&it.uri) || is_context(&it.uri) {
                    Some(Cmd::Play(Some(it.uri.clone())))
                } else {
                    self.message = Some(ts!("tui-cannot-play-kind").into());
                    None
                }
            }
            KeyCode::Char('a') => {
                let it = self.selected_item()?;
                if is_playable(&it.uri) {
                    Some(Cmd::QueueAdd(it.uri.clone()))
                } else {
                    self.message = Some(ts!("tui-only-tracks-queue").into());
                    None
                }
            }
            // `v` switches a mix between tracks and albums (the view).
            KeyCode::Char('v') if self.list_view().is_some_and(|v| v.albums.is_some()) => {
                let here = self.selected;
                // Each view keeps its own row.
                let there = self.list_view_mut().map(|v| {
                    v.by_album = !v.by_album;
                    std::mem::replace(&mut v.other_cursor, here)
                });
                self.selected = there.unwrap_or(0).min(self.list_len().saturating_sub(1));
                None
            }
            // Close the newest list of this tab.
            KeyCode::Esc => self.close_list(),
            _ => None,
        }
    }

    /// Whether Esc closes a list (the current tab is showing one that was opened from it).
    pub fn can_go_back(&self) -> bool {
        self.list_open()
    }

    /// Go to a tab. Pressing the key of the tab you are on shows its own content again (its open lists are closed).
    fn goto(&mut self, t: Tab) -> Option<Cmd> {
        if t == self.tab {
            if !self.search_pending {
                self.last_search_id += 1;
            }
            if let Some(i) = stack_index(t) {
                self.stacks[i] = Stack::default();
            }
            self.selected = 0;
        } else {
            self.switch_to(t);
        }
        // Pending device-list retries belong to the Devices tab. Entering it starts a fresh budget.
        self.devices_reload_at = None;
        self.devices_retries = if t == Tab::Devices {
            DEVICE_RELOAD_RETRIES
        } else {
            0
        };
        // For the library and devices, fetch the list again each time they are entered (to reflect changes made elsewhere).
        match t {
            Tab::Library => Some(Cmd::LoadPlaylists),
            Tab::Devices => Some(Cmd::LoadDevices),
            // Spotify's quota is shared, so Home is fetched again only when it is old.
            Tab::Home => self
                .home_loaded_ms
                .is_none_or(|t| self.now_ms.saturating_sub(t) > HOME_TTL_MS)
                .then_some(Cmd::LoadHome),
            _ => None,
        }
    }

    fn seek_target(&self, delta_ms: i64) -> u64 {
        let pos = self.position_now() as i64;
        let dur = self
            .view
            .track
            .as_ref()
            .map_or(i64::MAX, |t| t.duration_ms as i64);
        (pos + delta_ms).clamp(0, dur) as u64
    }
}

/// A track (it can be added to favorites and to a playlist).
fn is_track(uri: &str) -> bool {
    uri.strip_prefix("spotify:track:")
        .is_some_and(|r| !r.is_empty())
}

/// A track or an episode (it can be added to the queue).
fn is_playable(uri: &str) -> bool {
    uri.starts_with("spotify:track:") || uri.starts_with("spotify:episode:")
}

/// A context (album, artist, playlist, show). Playback can start from it.
fn is_context(uri: &str) -> bool {
    ["album", "artist", "playlist", "show"].iter().any(|k| {
        uri.strip_prefix("spotify:")
            .and_then(|r| r.strip_prefix(k))
            .is_some_and(|r| r.starts_with(':'))
    })
}

#[cfg(test)]
mod tests;
