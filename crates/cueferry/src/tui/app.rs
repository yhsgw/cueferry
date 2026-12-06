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
mod tests {
    use super::*;
    use serde_json::json;

    fn key(c: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE)
    }
    fn code(c: KeyCode) -> KeyEvent {
        KeyEvent::new(c, KeyModifiers::NONE)
    }

    fn playing_state() -> Value {
        json!({
            "connected": true, "is_active": true, "device_name": "cueferry-soloist",
            "status": "playing",
            "track": {"uri": "spotify:track:1", "name": "rise", "artists": ["Origa"],
                      "album": "OST", "duration_ms": 200_000},
            "position_ms": 50_000, "position_ts_ms": 1_000, "speed": 1.0,
            "volume": 40, "shuffle": false, "repeat": "off",
            "queue": [{"uri": "spotify:track:2", "name": "next one", "artists": ["B"],
                       "album": null, "duration_ms": 1000}]
        })
    }

    fn app_playing() -> App {
        let mut a = App::new();
        a.set_state(&playing_state());
        a.link = Link::Connected;
        a.now_ms = 1_000;
        a
    }

    fn items() -> Vec<Item> {
        vec![
            Item {
                name: "rise".into(),
                uri: "spotify:track:1".into(),
                detail: Some("Origa".into()),
                album: None,
            },
            Item {
                name: "an album".into(),
                uri: "spotify:album:9".into(),
                detail: None,
                album: None,
            },
        ]
    }

    #[test]
    fn view_parses_the_backend_state() {
        let v = View::from_state(&playing_state());
        assert!(v.backend_connected && v.is_active);
        assert_eq!(v.track.as_ref().unwrap().name, "rise");
        assert_eq!(v.queue.len(), 1);
        assert_eq!(v.volume, 40);
        // Even with incomplete JSON, do not panic.
        let _ = View::from_state(&json!({}));
        let _ = View::from_state(&Value::Null);
    }

    #[test]
    fn position_is_interpolated_only_while_playing_and_never_exceeds_the_duration() {
        let v = View::from_state(&playing_state());
        assert_eq!(v.position_at(1_000), 50_000);
        assert_eq!(v.position_at(4_000), 53_000);
        assert_eq!(
            v.position_at(10_000_000),
            200_000,
            "does not exceed the track length"
        );
        assert_eq!(
            v.position_at(500),
            50_000,
            "no interpolation for a time before the reference"
        );
        let mut paused = playing_state();
        paused["status"] = json!("paused");
        assert_eq!(View::from_state(&paused).position_at(9_000), 50_000);
    }

    #[test]
    fn space_toggles_pause_and_play() {
        let mut a = app_playing();
        assert_eq!(a.handle_key(key(' ')), Some(Cmd::Pause));
        a.view.status = "paused".into();
        assert_eq!(a.handle_key(key(' ')), Some(Cmd::Play(None)));
    }

    #[test]
    fn g_and_capital_g_jump_to_the_first_and_last_row() {
        let mut a = app_with_queue(25);
        a.handle_key(key('G'));
        assert_eq!(a.selected, 24);
        a.handle_key(key('g'));
        assert_eq!(a.selected, 0);
        let mut e = App::new();
        e.handle_key(key('G'));
        assert_eq!(e.selected, 0);
        // While typing they are text.
        let mut t = App::new();
        t.handle_key(key('/'));
        t.handle_key(key('g'));
        t.handle_key(key('G'));
        assert_eq!(t.input, "gG");
    }

    #[test]
    fn q_goes_back_inside_a_list_and_quits_at_the_root() {
        let mut a = App::new();
        let before = searched_then_opened_album(&mut a);
        assert_eq!(a.handle_key(key('q')), None, "q closes the list");
        assert_eq!(a.results, before);
        assert_eq!(a.selected, 1, "the cursor is back on the album");
        assert_eq!(
            a.handle_key(key('q')),
            Some(Cmd::Quit),
            "nothing left to close"
        );
    }

    #[test]
    fn q_closes_nested_lists_one_level_at_a_time_then_quits() {
        let mut a = App::new();
        a.tab = Tab::Home;
        a.on_home(Ok(albums()));
        let (token, kind) = open_home_list(&mut a, 'm');
        a.on_browse_albums(token, kind, "", Ok(items()), Some(mix_albums()));
        assert_eq!(a.handle_key(key('q')), None);
        assert!(!a.list_open());
        assert_eq!(a.handle_key(key('q')), Some(Cmd::Quit), "Home root quits");
    }

    #[test]
    fn q_acts_like_esc_for_a_pending_open_and_ctrl_c_still_quits_in_a_list() {
        let mut a = App::new();
        searched_then_opened_album(&mut a);
        let id = a.last_search_id;
        a.handle_key(key('q'));
        assert_ne!(a.last_search_id, id, "the same invalidation as Esc");
        let mut b = App::new();
        searched_then_opened_album(&mut b);
        let ctrl_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
        assert_eq!(b.handle_key(ctrl_c), Some(Cmd::Quit));
    }

    #[test]
    fn a_rebound_quit_goes_back_too_and_the_menu_row_follows_the_state() {
        let mut a = App::new();
        a.keymap = super::super::keys::KeyMap::parse("quit = x\nnext = q").unwrap();
        searched_then_opened_album(&mut a);
        assert_eq!(a.handle_key(key('q')), Some(Cmd::Next), "q is next now");
        assert!(a.list_open());
        assert_eq!(a.handle_key(key('x')), None, "x goes back");
        assert!(!a.list_open());
        assert_eq!(a.handle_key(key('x')), Some(Cmd::Quit));
        // The launcher row of q says Back while a list is open and Quit otherwise.
        let mut b = App::new();
        let label = |b: &App| {
            b.menu_entries()
                .into_iter()
                .find(|m| m.key == "q")
                .map(|m| m.label)
        };
        assert_eq!(label(&b), Some(ts!("tui-hint-quit")));
        searched_then_opened_album(&mut b);
        assert_eq!(label(&b), Some(ts!("tui-hint-back")));
    }

    #[test]
    fn q_is_text_in_typing_and_the_menu() {
        let mut a = App::new();
        a.handle_key(key('/'));
        assert_eq!(a.handle_key(key('q')), None);
        assert_eq!(a.input, "q");
        let mut b = App::new();
        open_menu(&mut b);
        assert_eq!(b.handle_key(key('q')), None);
        assert_eq!(b.menu.filter, "q");
    }

    #[test]
    fn the_number_keys_and_tab_follow_the_tab_order_home_search_queue_library_devices() {
        let order = [
            Tab::Home,
            Tab::Search,
            Tab::Queue,
            Tab::Library,
            Tab::Devices,
        ];
        let mut a = App::new();
        for (i, tab) in order.iter().enumerate() {
            a.handle_key(key(char::from(b'1' + i as u8)));
            assert_eq!(a.tab, *tab, "key {}", i + 1);
        }
        a.handle_key(key('1'));
        for tab in order.iter().cycle().skip(1).take(6) {
            a.handle_key(code(KeyCode::Tab));
            assert_eq!(a.tab, *tab, "Tab goes to the next one and wraps");
        }
    }

    #[test]
    fn starting_on_home_asks_for_the_home_list_once_when_the_link_comes_up() {
        let mut a = App::new();
        assert_eq!(a.on_link_up(), None, "not on Home: nothing to ask");
        let mut a = App::new();
        a.start_on_home();
        assert_eq!(a.tab, Tab::Home);
        assert!(a.home_loading());
        assert_eq!(a.on_link_up(), Some(Cmd::LoadHome));
        assert_eq!(a.on_link_up(), None, "a reconnection does not ask again");
    }

    #[test]
    fn a_loaded_home_is_not_asked_for_again_and_a_failed_one_can_be_retried_with_1() {
        let mut a = App::new();
        a.start_on_home();
        a.now_ms = 1_000;
        a.on_home(Err("boom".into()));
        assert!(!a.home_loading() && a.home_failed());
        // `1` on Home again asks, because nothing was loaded.
        assert_eq!(a.handle_key(key('1')), Some(Cmd::LoadHome));
        a.on_home(Ok(vec![]));
        assert!(!a.home_loading() && !a.home_failed());
        assert_eq!(a.handle_key(key('1')), None, "fresh: not fetched again");
        assert_eq!(a.on_link_up(), None);
    }

    #[test]
    fn slash_leaves_home_for_search_when_starting_on_home() {
        let mut a = App::new();
        a.start_on_home();
        a.handle_key(key('/'));
        assert_eq!(a.tab, Tab::Search);
        assert_eq!(a.mode, Mode::Input);
    }

    #[test]
    fn a_successful_retry_clears_the_home_error() {
        let mut a = App::new();
        a.start_on_home();
        a.on_home(Err("boom".into()));
        assert!(a.message.as_deref().is_some_and(|m| m.contains("boom")));
        a.on_home(Ok(vec![]));
        assert_eq!(a.message, None, "the old error is gone");
        // A message that is not about Home stays.
        a.message = Some("other".into());
        a.on_home(Ok(vec![]));
        assert_eq!(a.message.as_deref(), Some("other"));
    }

    /// Type `abc` on the Search tab and press Enter; returns the id of the search that was sent.
    fn search_abc(a: &mut App) -> u64 {
        a.handle_key(key('/'));
        for c in "abc".chars() {
            a.handle_key(key(c));
        }
        let Some(Cmd::Search { id, .. }) = a.handle_key(code(KeyCode::Enter)) else {
            panic!("Enter should send the search");
        };
        id
    }

    #[test]
    fn closing_a_list_does_not_discard_a_search_in_flight() {
        for dismiss in ['q', 'E', '4'] {
            let mut a = App::new();
            opened_from_library(&mut a);
            let id = search_abc(&mut a);
            a.handle_key(key('4')); // back to the Library, whose list is still open
            assert!(a.list_open());
            a.handle_key(if dismiss == 'E' {
                code(KeyCode::Esc)
            } else {
                key(dismiss)
            });
            assert!(!a.list_open(), "{dismiss}: the list closed");
            a.on_search_result(id, items());
            assert_eq!(a.results, items(), "{dismiss}: the late result is kept");
            a.handle_key(key('/'));
            assert_eq!(
                a.handle_key(code(KeyCode::Enter)),
                None,
                "{dismiss}: the same term is not sent again"
            );
        }
    }

    #[test]
    fn opening_a_list_supersedes_a_search_in_flight_and_the_term_can_be_sent_again() {
        let mut a = App::new();
        let id = search_abc(&mut a);
        a.handle_key(key('4')); // the Library root
        let Some(Cmd::OpenBrowse { token, kind, .. }) = a.handle_key(key('A')) else {
            panic!("A should open the saved albums");
        };
        a.on_search_result(id, items());
        assert!(a.results.is_empty(), "the old search is ignored");
        a.on_browse_items(token, kind, "", Ok(items()));
        assert!(a.list_open());
        a.handle_key(key('/'));
        let Some(Cmd::Search {
            id: again, query, ..
        }) = a.handle_key(code(KeyCode::Enter))
        else {
            panic!("the term was never shown, so it is sent again");
        };
        assert_eq!(query, "abc");
        assert_ne!(again, id);
    }

    #[test]
    fn a_cached_home_list_also_supersedes_a_search_in_flight() {
        let mut a = App::new();
        a.tab = Tab::Home;
        a.on_home(Ok(albums()));
        // Prime the cache of the mix, then go back to the Home root.
        let (token, kind) = open_home_list(&mut a, 'm');
        a.on_browse_albums(token, kind, "", Ok(items()), Some(mix_albums()));
        a.handle_key(code(KeyCode::Esc));
        let id = search_abc(&mut a);
        a.handle_key(key('1'));
        // `m` shows the cached list at once (no request), which still supersedes the search.
        assert_eq!(a.handle_key(key('m')), None);
        assert!(a.list_open());
        a.on_search_result(id, items());
        assert!(a.results.is_empty(), "the old search is ignored");
        a.handle_key(key('/'));
        assert!(
            matches!(a.handle_key(code(KeyCode::Enter)), Some(Cmd::Search { .. })),
            "the same term is sent again"
        );
    }

    #[test]
    fn quit_keys() {
        let mut a = App::new();
        assert_eq!(a.handle_key(key('q')), Some(Cmd::Quit));
        let ctrl_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
        assert_eq!(a.handle_key(ctrl_c), Some(Cmd::Quit));
        // Even while typing, Ctrl-C quits.
        a.handle_key(key('/'));
        assert_eq!(a.handle_key(ctrl_c), Some(Cmd::Quit));
    }

    #[test]
    fn ctrl_modified_keys_do_nothing_in_normal_mode() {
        let mut a = app_playing();
        for c in ['q', 'n', 'p', 's', 'r', 'h', 'l', 'f', 'j', '/', '?'] {
            let k = KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL);
            assert_eq!(a.handle_key(k), None, "Ctrl-{c} must not act as {c}");
        }
        assert_eq!(a.mode, Mode::Normal);
    }

    #[test]
    fn home_end_and_page_keys_move_the_cursor_and_stop_at_the_ends() {
        let mut a = app_with_queue(25);
        a.handle_key(code(KeyCode::PageDown));
        assert_eq!(a.selected, 10);
        a.handle_key(code(KeyCode::PageDown));
        a.handle_key(code(KeyCode::PageDown));
        assert_eq!(a.selected, 24, "stops at the last row");
        a.handle_key(code(KeyCode::PageUp));
        assert_eq!(a.selected, 14);
        a.handle_key(code(KeyCode::Home));
        assert_eq!(a.selected, 0);
        a.handle_key(code(KeyCode::PageUp));
        assert_eq!(a.selected, 0, "stops at the first row");
        a.handle_key(code(KeyCode::End));
        assert_eq!(a.selected, 24);
        let mut empty = App::new();
        empty.handle_key(code(KeyCode::End));
        assert_eq!(empty.selected, 0);
    }

    #[test]
    fn slash_keeps_the_last_term_for_editing_and_ctrl_u_clears_it() {
        let mut a = App::new();
        a.handle_key(key('/'));
        for c in "abc".chars() {
            a.handle_key(key(c));
        }
        a.handle_key(code(KeyCode::Esc));
        a.handle_key(key('/'));
        assert_eq!(a.input, "abc", "the previous term is kept");
        a.handle_key(code(KeyCode::Backspace));
        a.handle_key(key('d'));
        assert_eq!(a.input, "abd");
        a.handle_key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
        assert_eq!(a.input, "");
        assert_eq!(a.mode, Mode::Input);
    }

    #[test]
    fn transport_keys() {
        let mut a = app_playing();
        assert_eq!(a.handle_key(key('n')), Some(Cmd::Next));
        assert_eq!(a.handle_key(key('p')), Some(Cmd::Prev));
        assert_eq!(a.handle_key(key('+')), Some(Cmd::VolumeDelta(1)));
        assert_eq!(a.handle_key(key('-')), Some(Cmd::VolumeDelta(-1)));
        assert_eq!(a.handle_key(key('s')), Some(Cmd::Shuffle(true)));
        assert_eq!(a.handle_key(key('r')), Some(Cmd::Repeat("context")));
        a.view.repeat = "context".into();
        assert_eq!(a.handle_key(key('r')), Some(Cmd::Repeat("track")));
        a.view.repeat = "track".into();
        assert_eq!(a.handle_key(key('r')), Some(Cmd::Repeat("off")));
    }

    #[test]
    fn volume_is_clamped() {
        let mut a = app_playing();
        a.view.volume = 98;
        assert_eq!(a.handle_key(key('+')), Some(Cmd::VolumeDelta(1)));
        a.view.volume = 3;
        assert_eq!(a.handle_key(key('-')), Some(Cmd::VolumeDelta(-1)));
    }

    #[test]
    fn seek_uses_the_interpolated_position_and_stays_in_range() {
        let mut a = app_playing();
        a.now_ms = 6_000; // the position is 55_000
        assert_eq!(
            a.handle_key(code(KeyCode::Right)),
            Some(Cmd::SeekMs(65_000))
        );
        assert_eq!(a.handle_key(key('h')), Some(Cmd::SeekMs(45_000)));
        a.view.position_ms = 3_000;
        a.view.position_ts_ms = 6_000;
        assert_eq!(a.handle_key(key('h')), Some(Cmd::SeekMs(0)));
        a.view.position_ms = 195_000;
        assert_eq!(a.handle_key(key('l')), Some(Cmd::SeekMs(200_000)));
    }

    #[test]
    fn search_input_flow() {
        let mut a = App::new();
        assert_eq!(a.handle_key(key('/')), None);
        assert_eq!(a.mode, Mode::Input);
        // While typing, keys such as `q` are treated as characters.
        for c in "qr x".chars() {
            assert_eq!(a.handle_key(key(c)), None);
        }
        assert_eq!(a.input, "qr x");
        a.handle_key(code(KeyCode::Backspace));
        assert_eq!(a.input, "qr ");
        let cmd = a.handle_key(code(KeyCode::Enter));
        assert_eq!(
            cmd,
            Some(Cmd::Search {
                id: 1,
                query: "qr".into(),
                kind: Kind::Track,
            })
        );
        assert_eq!(a.mode, Mode::Normal);
    }

    #[test]
    fn empty_search_and_escape_do_nothing() {
        let mut a = App::new();
        a.handle_key(key('/'));
        assert_eq!(a.handle_key(code(KeyCode::Enter)), None);
        a.handle_key(key('/'));
        a.handle_key(key('x'));
        assert_eq!(a.handle_key(code(KeyCode::Esc)), None);
        assert_eq!(a.mode, Mode::Normal);
        assert_eq!(a.last_search_id, 0);
    }

    #[test]
    fn stale_search_results_are_discarded() {
        let mut a = App::new();
        a.handle_key(key('/'));
        a.handle_key(key('a'));
        a.handle_key(code(KeyCode::Enter)); // id 1
        a.handle_key(key('/'));
        a.handle_key(key('b'));
        a.handle_key(code(KeyCode::Enter)); // id 2
        a.on_search_result(2, items());
        a.on_search_result(1, vec![]); // an old result that arrived late
        assert_eq!(a.results.len(), 2);
    }

    #[test]
    fn selection_moves_within_bounds_and_enter_plays_tracks_only() {
        let mut a = App::new();
        a.last_search_id = 1;
        a.on_search_result(1, items());
        a.handle_key(key('k'));
        assert_eq!(a.selected, 0);
        assert_eq!(
            a.handle_key(code(KeyCode::Enter)),
            Some(Cmd::Play(Some("spotify:track:1".into())))
        );
        a.handle_key(key('j'));
        a.handle_key(key('j'));
        assert_eq!(a.selected, 1, "does not go past the end");
        // An album can be played as a context.
        assert_eq!(
            a.handle_key(code(KeyCode::Enter)),
            Some(Cmd::Play(Some("spotify:album:9".into())))
        );
        // For a kind that cannot be played, show the reason.
        a.results[1].uri = "spotify:user:x".into();
        assert_eq!(a.handle_key(code(KeyCode::Enter)), None);
        assert!(a.message.as_deref().unwrap().contains("cannot be played"));
    }

    #[test]
    fn a_adds_the_selected_track_to_the_queue() {
        let mut a = App::new();
        a.last_search_id = 1;
        a.on_search_result(1, items());
        assert_eq!(
            a.handle_key(key('a')),
            Some(Cmd::QueueAdd("spotify:track:1".into()))
        );
        a.handle_key(key('j'));
        assert_eq!(a.handle_key(key('a')), None);
    }

    #[test]
    fn keys_without_results_do_not_panic() {
        let mut a = App::new();
        assert_eq!(a.handle_key(code(KeyCode::Enter)), None);
        assert_eq!(a.handle_key(key('a')), None);
        a.handle_key(key('j'));
        a.handle_key(code(KeyCode::Tab));
        a.handle_key(key('j'));
        a.handle_key(key('x'));
    }

    fn app_with_queue(n: usize) -> App {
        let mut st = playing_state();
        st["queue"] =
            json!((0..n)
            .map(|i| json!({"uri": format!("spotify:track:q{i}"), "name": format!("song {i}"),
                            "artists": ["B"], "album": null, "duration_ms": 1000}))
            .collect::<Vec<_>>());
        let mut a = App::new();
        a.set_state(&st);
        a.link = Link::Connected;
        a.handle_key(key('3'));
        a
    }

    #[test]
    fn enter_on_a_queue_row_skips_to_it_and_says_so() {
        let mut a = app_with_queue(4);
        a.selected = 2;
        assert_eq!(
            a.handle_key(code(KeyCode::Enter)),
            Some(Cmd::SkipTo {
                index: 2,
                uri: "spotify:track:q2".into(),
                name: "song 2".into()
            })
        );
        assert!(a.message.as_deref().is_some_and(|m| m.contains("song 2")));
    }

    #[test]
    fn enter_on_the_first_queue_row_is_a_single_skip_target() {
        let mut a = app_with_queue(4);
        assert_eq!(
            a.handle_key(code(KeyCode::Enter)),
            Some(Cmd::SkipTo {
                index: 0,
                uri: "spotify:track:q0".into(),
                name: "song 0".into()
            })
        );
    }

    #[test]
    fn enter_on_an_empty_queue_does_nothing() {
        let mut a = app_with_queue(0);
        assert_eq!(a.handle_key(code(KeyCode::Enter)), None);
        assert_eq!(a.message, None);
    }

    #[test]
    fn a_row_too_far_down_is_refused_on_screen_not_sent() {
        let mut a = app_with_queue(25);
        a.selected = 20;
        assert_eq!(a.handle_key(code(KeyCode::Enter)), None);
        assert!(a.message.is_some(), "the reason is shown");
        a.selected = 19;
        assert!(matches!(
            a.handle_key(code(KeyCode::Enter)),
            Some(Cmd::SkipTo { index: 19, .. })
        ));
    }

    #[test]
    fn enter_on_other_tabs_is_unchanged_by_the_queue_binding() {
        // The Search tab still plays the selected result; the Devices tab still switches.
        let mut a = app_playing();
        a.on_search_result(0, items());
        a.selected = 0;
        assert_eq!(
            a.handle_key(code(KeyCode::Enter)),
            Some(Cmd::Play(Some("spotify:track:1".into())))
        );
    }

    #[test]
    fn tabs_cycle_and_can_be_selected_directly() {
        let mut a = App::new();
        assert_eq!(a.tab, Tab::Search);
        a.handle_key(code(KeyCode::Tab));
        assert_eq!(a.tab, Tab::Queue);
        a.handle_key(code(KeyCode::Tab));
        assert_eq!(a.tab, Tab::Library);
        a.handle_key(key('2'));
        assert_eq!(a.tab, Tab::Search);
        a.handle_key(key('3'));
        assert_eq!(a.tab, Tab::Queue);
    }

    #[test]
    fn empty_results_set_a_message() {
        let mut a = App::new();
        a.last_search_id = 1;
        a.on_search_result(1, vec![]);
        assert!(a.message.as_deref().unwrap().contains("No results"));
    }

    #[test]
    fn a_successful_command_does_not_wipe_an_unrelated_message() {
        let mut a = App::new();
        a.message = Some("Searching…".into());
        a.on_command_done(Ok(String::new()));
        assert_eq!(a.message.as_deref(), Some("Searching…"));
        a.on_command_done(Ok("Added to the queue".into()));
        assert_eq!(a.message.as_deref(), Some("Added to the queue"));
        a.on_command_done(Err("failed".into()));
        assert!(a.message.as_deref().unwrap().contains("failed"));
        // A silent success does not clear the error display.
        a.on_command_done(Ok(String::new()));
        assert!(a.message.as_deref().unwrap().contains("failed"));
    }

    fn playlists() -> Vec<Playlist> {
        vec![
            Playlist {
                id: "p1".into(),
                name: "mix".into(),
                total_items: Some(3),
                readable: Some(true),
            },
            Playlist {
                id: "p2".into(),
                name: "other".into(),
                total_items: None,
                readable: None,
            },
        ]
    }

    #[test]
    fn entering_the_library_tab_requests_the_playlists() {
        let mut a = App::new();
        assert_eq!(a.handle_key(key('4')), Some(Cmd::LoadPlaylists));
        a.handle_key(key('2'));
        // Even when entering after a full cycle with Tab, a fetch is requested.
        a.handle_key(code(KeyCode::Tab));
        assert_eq!(a.handle_key(code(KeyCode::Tab)), Some(Cmd::LoadPlaylists));
    }

    #[test]
    fn library_selection_and_open() {
        let mut a = App::new();
        a.handle_key(key('4'));
        a.on_playlists(playlists());
        a.handle_key(key('j'));
        assert_eq!(a.selected, 1);
        a.handle_key(key('j'));
        assert_eq!(a.selected, 1, "does not go past the end");
        assert_eq!(
            a.handle_key(code(KeyCode::Enter)),
            Some(Cmd::OpenPlaylist {
                token: 1,
                id: "p2".into(),
                name: "other".into()
            })
        );
    }

    #[test]
    fn opened_playlist_items_are_shown_in_the_library_so_play_and_queue_keys_work() {
        let mut a = App::new();
        a.handle_key(key('4'));
        a.on_playlists(playlists());
        a.handle_key(code(KeyCode::Enter)); // open (token 1)
        a.on_playlist_items(1, "mix", Ok(items()));
        assert_eq!(a.tab, Tab::Library);
        assert!(a.results.is_empty(), "the search results are not touched");
        assert_eq!(a.shown_items().unwrap().len(), 2);
        assert_eq!(a.selected, 0);
        assert!(a.message.as_deref().unwrap().contains("mix"));
        assert_eq!(
            a.handle_key(key('a')),
            Some(Cmd::QueueAdd("spotify:track:1".into()))
        );
        // Inside the list, Enter plays the row instead of opening a playlist.
        assert_eq!(
            a.handle_key(code(KeyCode::Enter)),
            Some(Cmd::Play(Some("spotify:track:1".into())))
        );
    }

    #[test]
    fn playlist_errors_are_shown_not_swallowed() {
        let mut a = App::new();
        a.last_search_id = 1;
        a.on_playlist_items(
            1,
            "mix",
            Err("the contents of this playlist cannot be retrieved".into()),
        );
        assert!(
            a.message
                .as_deref()
                .unwrap()
                .contains("cannot be retrieved")
        );
        assert_eq!(a.tab, Tab::Search);
        a.on_playlists_error("missing scope".into());
        assert!(a.message.as_deref().unwrap().contains("missing scope"));
    }

    fn mixed_playlists() -> Vec<Playlist> {
        let p = |id: &str, readable| Playlist {
            id: id.into(),
            name: format!("pl-{id}"),
            total_items: Some(5),
            readable,
        };
        vec![
            p("own", Some(true)),
            p("followed", Some(false)),
            p("unknown", None),
        ]
    }

    #[test]
    fn enter_opens_readable_playlists_and_plays_the_ones_whose_items_cannot_be_read() {
        let mut a = App::new();
        a.handle_key(key('4'));
        a.on_playlists(mixed_playlists());
        // Readable: open the contents.
        assert!(matches!(
            a.handle_key(code(KeyCode::Enter)),
            Some(Cmd::OpenPlaylist { .. })
        ));
        // Not readable (someone else's): it cannot be opened, so play it. Show the reason.
        a.handle_key(key('j'));
        assert_eq!(
            a.handle_key(code(KeyCode::Enter)),
            Some(Cmd::Play(Some("spotify:playlist:followed".into())))
        );
        assert!(a.message.as_deref().unwrap().contains("not readable"));
        // Cannot be decided: try opening first (if it fails, the reason is shown).
        a.handle_key(key('j'));
        assert!(matches!(
            a.handle_key(code(KeyCode::Enter)),
            Some(Cmd::OpenPlaylist { .. })
        ));
    }

    #[test]
    fn shift_p_plays_any_playlist_in_the_library() {
        let mut a = App::new();
        a.handle_key(key('4'));
        a.on_playlists(mixed_playlists());
        assert_eq!(
            a.handle_key(key('P')),
            Some(Cmd::Play(Some("spotify:playlist:own".into())))
        );
        a.handle_key(key('j'));
        assert_eq!(
            a.handle_key(key('P')),
            Some(Cmd::Play(Some("spotify:playlist:followed".into())))
        );
        // Outside the library, or when empty, do nothing.
        let mut b = App::new();
        assert_eq!(b.handle_key(key('P')), None);
        b.handle_key(key('4'));
        assert_eq!(b.handle_key(key('P')), None);
    }

    #[test]
    fn library_enter_with_no_playlists_does_nothing() {
        let mut a = App::new();
        a.handle_key(key('4'));
        assert_eq!(a.handle_key(code(KeyCode::Enter)), None);
    }

    // ---- Code-review follow-ups ----

    #[test]
    fn a_late_search_result_cannot_replace_an_opened_playlist_and_vice_versa() {
        let mut a = App::new();
        a.handle_key(key('/'));
        a.handle_key(key('x'));
        let Some(Cmd::Search { id: search_id, .. }) = a.handle_key(code(KeyCode::Enter)) else {
            panic!()
        };
        a.handle_key(key('4'));
        a.on_playlists(playlists());
        let Some(Cmd::OpenPlaylist { token, .. }) = a.handle_key(code(KeyCode::Enter)) else {
            panic!()
        };
        a.on_playlist_items(token, "mix", Ok(items()));
        // The result of an earlier search is dropped: it neither fills the results nor closes the list.
        a.on_search_result(search_id, vec![]);
        assert_eq!(a.shown_items().unwrap().len(), 2);
        assert!(a.list_open());
        // The result of an old (earlier opened) playlist is also discarded.
        a.on_playlist_items(token - 1, "old", Ok(vec![]));
        assert_eq!(a.shown_items().unwrap().len(), 2);
        assert!(a.message.as_deref().unwrap().contains("mix"));
    }

    #[test]
    fn async_results_do_not_move_the_cursor_or_the_tab_the_user_is_on() {
        let mut a = App::new();
        a.set_state(&json!({"queue": [
            {"uri": "spotify:track:1", "name": "q1", "artists": [], "duration_ms": 1},
            {"uri": "spotify:track:2", "name": "q2", "artists": [], "duration_ms": 1},
            {"uri": "spotify:track:3", "name": "q3", "artists": [], "duration_ms": 1}
        ]}));
        a.handle_key(key('3'));
        a.handle_key(key('j'));
        a.handle_key(key('j'));
        assert_eq!(a.selected, 2);
        a.last_search_id = 1;
        a.on_search_result(1, items());
        a.on_playlists(playlists());
        assert_eq!(
            a.selected, 2,
            "the cursor moved because of a result for a tab that was not shown"
        );
        a.on_playlist_items(1, "mix", Ok(items()));
        assert_eq!(
            a.tab,
            Tab::Queue,
            "it is not forced if the user moved to another tab"
        );
        assert_eq!(a.selected, 2);
    }

    #[test]
    fn the_cursor_is_clamped_when_the_queue_shrinks() {
        let mut a = App::new();
        let q = |n: usize| {
            json!({"queue": (0..n).map(|i| json!({"uri": format!("spotify:track:{i}"),
                "name": format!("q{i}"), "artists": [], "duration_ms": 1})).collect::<Vec<_>>()})
        };
        a.set_state(&q(5));
        a.handle_key(key('3'));
        for _ in 0..4 {
            a.handle_key(key('j'));
        }
        assert_eq!(a.selected, 4);
        a.set_state(&q(2));
        assert_eq!(a.selected, 1);
        a.set_state(&q(0));
        assert_eq!(a.selected, 0);
    }

    #[test]
    fn repeated_keys_build_on_the_pending_value_not_the_stale_view() {
        let mut a = app_playing(); // volume 40
        assert_eq!(a.handle_key(key('+')), Some(Cmd::VolumeDelta(1)));
        assert_eq!(a.handle_key(key('+')), Some(Cmd::VolumeDelta(1)));
        assert_eq!(a.handle_key(key('+')), Some(Cmd::VolumeDelta(1)));
        assert_eq!(a.handle_key(key('-')), Some(Cmd::VolumeDelta(-1)));
        assert_eq!(a.view.volume, 42, "the display advances for now");
        assert_eq!(a.handle_key(key('s')), Some(Cmd::Shuffle(true)));
        assert_eq!(a.handle_key(key('s')), Some(Cmd::Shuffle(false)));
        assert_eq!(a.handle_key(key('r')), Some(Cmd::Repeat("context")));
        assert_eq!(a.handle_key(key('r')), Some(Cmd::Repeat("track")));
        assert_eq!(a.handle_key(key('r')), Some(Cmd::Repeat("off")));
        // The state from the server becomes the truth.
        a.set_state(&playing_state());
        assert_eq!(a.view.volume, 40);
    }

    #[test]
    fn a_missing_speed_while_playing_still_advances_the_position() {
        let mut st = playing_state();
        st.as_object_mut().unwrap().remove("speed");
        let v = View::from_state(&st);
        assert_eq!(v.position_at(4_000), 53_000);
        st["status"] = json!("paused");
        assert_eq!(View::from_state(&st).position_at(9_000), 50_000);
    }

    // ---- Kind tabs and incremental search ----

    fn type_text(a: &mut App, t: &str) {
        for c in t.chars() {
            a.handle_key(key(c));
        }
    }

    #[test]
    fn kinds_cycle_with_brackets_and_research_the_last_query() {
        let mut a = App::new();
        assert_eq!(a.kind, Kind::Track);
        // With no search term, only the kind changes.
        assert_eq!(a.handle_key(key(']')), None);
        assert_eq!(a.kind, Kind::Album);
        a.handle_key(key('['));
        assert_eq!(a.kind, Kind::Track);
        a.handle_key(key('['));
        assert_eq!(
            a.kind,
            Kind::Playlist,
            "going back from the first wraps to the last"
        );
        a.handle_key(key(']'));
        assert_eq!(
            a.kind,
            Kind::Track,
            "going forward from the last wraps to the first"
        );

        a.handle_key(key('/'));
        type_text(&mut a, "abbey");
        let Some(Cmd::Search { id: 1, .. }) = a.handle_key(code(KeyCode::Enter)) else {
            panic!()
        };
        // When the kind changes, search again with the same term in the new kind. The old kind's results are cleared.
        a.on_search_result(1, items());
        assert_eq!(
            a.handle_key(key(']')),
            Some(Cmd::Search {
                id: 2,
                query: "abbey".into(),
                kind: Kind::Album
            })
        );
        assert!(a.results.is_empty());
        // Even if an old kind's result arrives late, it is not used.
        a.on_search_result(1, items());
        assert!(a.results.is_empty());
    }

    #[test]
    fn kind_keys_only_apply_on_the_search_tab() {
        let mut a = App::new();
        a.handle_key(key('3'));
        assert_eq!(a.handle_key(key(']')), None);
        assert_eq!(a.kind, Kind::Track);
    }

    #[test]
    fn tab_in_input_mode_changes_the_kind_and_searches_at_once() {
        let mut a = App::new();
        a.handle_key(key('/'));
        type_text(&mut a, "x");
        let cmd = a.handle_key(code(KeyCode::Tab));
        assert_eq!(
            cmd,
            Some(Cmd::Search {
                id: 1,
                query: "x".into(),
                kind: Kind::Album
            })
        );
        assert_eq!(a.mode, Mode::Input, "typing continues");
    }

    #[test]
    fn typing_searches_after_a_pause_not_on_every_key() {
        let mut a = App::new();
        a.now_ms = 10_000;
        a.handle_key(key('/'));
        type_text(&mut a, "ab");
        a.now_ms = 10_000 + DEBOUNCE_MS - 1;
        assert_eq!(a.on_tick(), None, "still waiting");
        // Typing more restarts the wait.
        a.handle_key(key('c'));
        a.now_ms = 10_000 + DEBOUNCE_MS + 100;
        assert_eq!(a.on_tick(), None);
        a.now_ms = 10_000 + DEBOUNCE_MS - 1 + DEBOUNCE_MS + 1;
        assert_eq!(
            a.on_tick(),
            Some(Cmd::Search {
                id: 1,
                query: "abc".into(),
                kind: Kind::Track
            })
        );
        assert_eq!(a.mode, Mode::Input, "typing continues even after searching");
        // The same content is not searched twice in a row.
        a.now_ms += 10_000;
        assert_eq!(a.on_tick(), None);
    }

    #[test]
    fn debounce_ignores_blank_input_and_other_modes() {
        let mut a = App::new();
        a.now_ms = 1_000;
        a.handle_key(key('/'));
        type_text(&mut a, "  ");
        a.now_ms += DEBOUNCE_MS * 2;
        assert_eq!(
            a.on_tick(),
            None,
            "whitespace alone does not trigger a search"
        );
        // After typing ends, a pending search is not sent.
        type_text(&mut a, "x");
        a.handle_key(code(KeyCode::Esc));
        a.now_ms += DEBOUNCE_MS * 2;
        assert_eq!(a.on_tick(), None);
        assert_eq!(a.last_search_id, 0);
    }

    #[test]
    fn enter_after_the_incremental_search_does_not_search_again() {
        let mut a = App::new();
        a.now_ms = 1_000;
        a.handle_key(key('/'));
        type_text(&mut a, "abc");
        a.now_ms += DEBOUNCE_MS;
        let Some(Cmd::Search { id, .. }) = a.on_tick() else {
            panic!()
        };
        a.on_search_result(id, items());
        assert_eq!(a.handle_key(code(KeyCode::Enter)), None);
        assert_eq!(a.mode, Mode::Normal);
        assert_eq!(a.results.len(), 2, "the results remain");
        assert_eq!(a.last_search_id, 1);
    }

    #[test]
    fn enter_retries_after_a_failed_search() {
        let mut a = App::new();
        a.now_ms = 1_000;
        a.handle_key(key('/'));
        type_text(&mut a, "abc");
        a.now_ms += DEBOUNCE_MS;
        let Some(Cmd::Search { id, .. }) = a.on_tick() else {
            panic!()
        };
        a.on_search_error(id, "busy".into());
        assert!(a.message.as_deref().unwrap().contains("busy"));
        assert_eq!(
            a.handle_key(code(KeyCode::Enter)),
            Some(Cmd::Search {
                id: 2,
                query: "abc".into(),
                kind: Kind::Track
            })
        );
        // A failure of an old search is not shown.
        a.on_search_error(1, "an old failure".into());
        assert!(!a.message.as_deref().unwrap().contains("an old failure"));
    }

    #[test]
    fn arrows_move_the_selection_while_typing() {
        let mut a = App::new();
        a.last_search_id = 1;
        a.on_search_result(1, items());
        a.handle_key(key('/'));
        a.handle_key(code(KeyCode::Down));
        assert_eq!(a.selected, 1);
        a.handle_key(code(KeyCode::Down));
        assert_eq!(a.selected, 1, "does not go past the end");
        a.handle_key(code(KeyCode::Up));
        assert_eq!(a.selected, 0);
        assert_eq!(a.mode, Mode::Input);
    }

    #[test]
    fn playlists_in_results_play_with_enter_and_open_with_o() {
        let mut a = App::new();
        a.last_search_id = 1;
        a.on_search_result(
            1,
            vec![
                Item {
                    name: "mix".into(),
                    uri: "spotify:playlist:abc".into(),
                    detail: None,
                    album: None,
                },
                Item {
                    name: "rise".into(),
                    uri: "spotify:track:1".into(),
                    detail: None,
                    album: None,
                },
            ],
        );
        assert_eq!(
            a.handle_key(code(KeyCode::Enter)),
            Some(Cmd::Play(Some("spotify:playlist:abc".into())))
        );
        assert_eq!(
            a.handle_key(key('o')),
            Some(Cmd::OpenPlaylist {
                token: 2,
                id: "abc".into(),
                name: "mix".into()
            })
        );
        // Outside a playlist, do nothing.
        a.handle_key(key('j'));
        assert_eq!(a.handle_key(key('o')), None);
        // After opening, the same term can be searched again (not treated as a duplicate).
        a.handle_key(key('/'));
        type_text(&mut a, "mix");
        assert!(matches!(
            a.handle_key(code(KeyCode::Enter)),
            Some(Cmd::Search { .. })
        ));
    }

    #[test]
    fn o_opens_an_album_or_an_artist_from_the_results() {
        let mut a = App::new();
        a.last_search_id = 1;
        a.on_search_result(
            1,
            vec![
                Item {
                    name: "an album".into(),
                    uri: "spotify:album:9".into(),
                    detail: Some("X".into()),
                    album: None,
                },
                Item {
                    name: "an artist".into(),
                    uri: "spotify:artist:7".into(),
                    detail: None,
                    album: None,
                },
                Item {
                    name: "rise".into(),
                    uri: "spotify:track:1".into(),
                    detail: None,
                    album: None,
                },
            ],
        );
        assert_eq!(
            a.handle_key(key('o')),
            Some(Cmd::OpenBrowse {
                token: 2,
                kind: Browse::Album,
                id: "9".into(),
                name: "an album".into()
            })
        );
        a.handle_key(key('j'));
        assert_eq!(
            a.handle_key(key('o')),
            Some(Cmd::OpenBrowse {
                token: 3,
                kind: Browse::Artist,
                id: "7".into(),
                name: "an artist".into()
            })
        );
        // A track has nothing to open.
        a.handle_key(key('j'));
        assert_eq!(a.handle_key(key('o')), None);
    }

    #[test]
    fn opened_browse_items_are_shown_over_the_results_and_a_stale_answer_is_dropped() {
        let mut a = App::new();
        a.last_search_id = 1;
        a.on_search_result(1, items());
        a.handle_key(key('j')); // the album
        let Some(Cmd::OpenBrowse { token, .. }) = a.handle_key(key('o')) else {
            panic!("an album should open");
        };
        // A stale answer (an older token) is ignored.
        a.on_browse_items(token - 1, Browse::Album, "x", Ok(vec![]));
        assert!(!a.list_open());
        let tracks = vec![Item {
            name: "one".into(),
            uri: "spotify:track:11".into(),
            detail: None,
            album: None,
        }];
        a.on_browse_items(token, Browse::Album, "an album", Ok(tracks.clone()));
        assert_eq!(a.shown_items().unwrap(), tracks.as_slice());
        assert_eq!(a.results, items(), "the search results stay underneath");
        assert_eq!(a.selected, 0);
        assert!(a.message.as_deref().unwrap().contains("an album"));
        // An error is shown and the list stays.
        let token = {
            a.handle_key(key('j')); // stays on the single track
            a.last_search_id
        };
        a.on_browse_items(token, Browse::Artist, "n", Err("boom".into()));
        assert!(a.message.as_deref().unwrap().contains("boom"));
        assert_eq!(a.shown_items().unwrap(), tracks.as_slice());
    }

    #[test]
    fn rebound_keys_act_in_normal_mode_only() {
        let mut a = App::new();
        a.keymap = super::super::keys::KeyMap::parse("next = e\nsearch = ;").unwrap();
        assert_eq!(a.handle_key(key('e')), Some(Cmd::Next));
        assert_eq!(a.handle_key(key('n')), None, "the old key is free now");
        // Typing is not remapped: the search key `;` opens the input, and then `n` and `j` are text.
        a.handle_key(key(';'));
        assert_eq!(a.mode, Mode::Input);
        a.handle_key(key('n'));
        a.handle_key(key('m'));
        assert_eq!(a.input, "nm");
    }

    #[test]
    fn library_keys_open_saved_albums_followed_artists_and_history() {
        let mut a = App::new();
        a.tab = Tab::Library;
        for (c, kind, token) in [
            ('A', Browse::SavedAlbums, 1),
            ('R', Browse::FollowedArtists, 2),
            ('H', Browse::Recent, 3),
        ] {
            assert_eq!(
                a.handle_key(key(c)),
                Some(Cmd::OpenBrowse {
                    token,
                    kind,
                    id: String::new(),
                    name: String::new()
                }),
                "{c}"
            );
        }
        // Only on the Library tab.
        a.tab = Tab::Search;
        assert_eq!(a.handle_key(key('A')), None);
        // The answer is shown on the Search tab like an opened playlist.
        a.tab = Tab::Library;
        a.handle_key(key('A'));
        let token = a.last_search_id;
        let albums = vec![Item {
            name: "Alb".into(),
            uri: "spotify:album:1".into(),
            detail: None,
            album: None,
        }];
        a.on_browse_items(token, Browse::SavedAlbums, "", Ok(albums.clone()));
        assert_eq!(a.tab, Tab::Library);
        assert_eq!(a.shown_items().unwrap(), albums.as_slice());
    }

    fn opened_from_library(a: &mut App) {
        a.tab = Tab::Library;
        a.handle_key(key('A'));
        let token = a.last_search_id;
        let albums = vec![Item {
            name: "Alb".into(),
            uri: "spotify:album:1".into(),
            detail: None,
            album: None,
        }];
        a.on_browse_items(token, Browse::SavedAlbums, "", Ok(albums));
        assert_eq!(
            a.tab,
            Tab::Library,
            "the list opens in the tab it came from"
        );
        assert!(a.list_open());
    }

    #[test]
    fn esc_closes_a_list_opened_in_the_library_without_fetching_again() {
        let mut a = App::new();
        a.on_playlists(playlists());
        a.tab = Tab::Library;
        a.handle_key(key('j'));
        opened_from_library(&mut a);
        assert!(a.can_go_back());
        assert_eq!(a.handle_key(code(KeyCode::Esc)), None);
        assert_eq!((a.tab, a.list_open(), a.selected), (Tab::Library, false, 1));
        // Only once: the next Esc does nothing more.
        assert_eq!(a.handle_key(code(KeyCode::Esc)), None);
        assert_eq!(a.tab, Tab::Library);
        assert!(!a.can_go_back());
    }

    #[test]
    fn esc_in_search_results_that_were_not_opened_from_the_library_stays() {
        let mut a = App::new();
        a.last_search_id = 1;
        a.on_search_result(1, items());
        assert_eq!(a.handle_key(code(KeyCode::Esc)), None);
        assert_eq!(a.tab, Tab::Search);
    }

    #[test]
    fn a_list_stays_open_when_the_user_leaves_the_tab_and_comes_back() {
        let mut a = App::new();
        opened_from_library(&mut a);
        a.handle_key(key('3'));
        a.handle_key(key('4'));
        assert!(a.list_open(), "the tab comes back as it was left");
        assert_eq!(a.handle_key(code(KeyCode::Esc)), None);
        assert_eq!(a.tab, Tab::Library);
        assert!(!a.list_open());
    }

    #[test]
    fn pressing_the_key_of_the_tab_you_are_on_closes_its_lists() {
        let mut a = App::new();
        opened_from_library(&mut a);
        assert_eq!(a.handle_key(key('4')), Some(Cmd::LoadPlaylists));
        assert!(!a.list_open());
    }

    #[test]
    fn a_new_search_closes_the_lists_of_the_search_tab_only() {
        let mut a = App::new();
        opened_from_library(&mut a);
        let mut b = App::new();
        searched_then_opened_album(&mut b);
        b.last_search_id += 1;
        let id = b.last_search_id;
        b.on_search_result(id, items());
        assert!(!b.list_open());
        assert_eq!(b.results, items());
        // A search does not touch the Library's list.
        a.last_search_id += 1;
        let id = a.last_search_id;
        a.on_search_result(id, items());
        assert!(a.list_open());
    }

    /// Search for "q" as albums and open the album (the second row). Returns the results before opening.
    fn searched_then_opened_album(a: &mut App) -> Vec<Item> {
        a.kind = Kind::Album;
        a.input = "q".into();
        a.sent = Some((Kind::Album, "q".into())); // as a real search records it
        a.last_search_id = 1;
        a.on_search_result(1, items());
        let before = a.results.clone();
        a.handle_key(key('j')); // the album
        let Some(Cmd::OpenBrowse { token, .. }) = a.handle_key(key('o')) else {
            panic!("an album should open");
        };
        let tracks = vec![Item {
            name: "one".into(),
            uri: "spotify:track:11".into(),
            detail: None,
            album: None,
        }];
        a.on_browse_items(token, Browse::Album, "an album", Ok(tracks));
        before
    }

    #[test]
    fn esc_closes_the_album_and_shows_the_results_as_they_were() {
        let mut a = App::new();
        let before = searched_then_opened_album(&mut a);
        assert_eq!(a.shown_items().unwrap().len(), 1);
        assert_eq!(a.handle_key(code(KeyCode::Esc)), None);
        assert_eq!(a.results, before);
        assert_eq!(a.selected, 1, "the cursor is back on the album");
        assert_eq!(a.tab, Tab::Search);
        assert_eq!(a.kind, Kind::Album);
        assert_eq!(a.input, "q");
        // Nothing more to go back to.
        a.handle_key(key('j'));
        assert_eq!(a.handle_key(code(KeyCode::Esc)), None);
        assert_eq!(a.results, before);
    }

    #[test]
    fn going_back_does_not_search_again() {
        let mut a = App::new();
        searched_then_opened_album(&mut a);
        a.handle_key(code(KeyCode::Esc));
        a.handle_key(key('/'));
        a.now_ms = 10_000;
        a.edited_ms = Some(0);
        assert_eq!(a.on_tick(), None, "the same term and kind are not sent");
    }

    #[test]
    fn opening_in_steps_goes_back_in_steps() {
        let mut a = App::new();
        a.results = vec![Item {
            name: "an artist".into(),
            uri: "spotify:artist:7".into(),
            detail: None,
            album: None,
        }];
        let step = |a: &mut App, rows: Vec<Item>| {
            a.handle_key(key('o'));
            let token = a.last_search_id;
            a.on_browse_items(token, Browse::Artist, "an artist", Ok(rows));
        };
        let second = vec![Item {
            name: "again".into(),
            uri: "spotify:artist:8".into(),
            detail: None,
            album: None,
        }];
        let third = items();
        step(&mut a, second.clone());
        step(&mut a, third.clone());
        assert_eq!(a.shown_items().unwrap(), third.as_slice());
        a.handle_key(code(KeyCode::Esc));
        assert_eq!(a.shown_items().unwrap(), second.as_slice());
        a.handle_key(code(KeyCode::Esc));
        assert_eq!(a.shown_items().unwrap()[0].name, "an artist");
        assert!(!a.list_open());
    }

    #[test]
    fn a_failed_or_stale_open_leaves_nothing_to_go_back_to() {
        let mut a = App::new();
        a.last_search_id = 1;
        a.on_search_result(1, items());
        a.handle_key(key('j'));
        a.handle_key(key('o'));
        let token = a.last_search_id;
        a.on_browse_items(token, Browse::Album, "x", Err("boom".into()));
        a.handle_key(key('o'));
        let token = a.last_search_id;
        a.on_browse_items(token - 1, Browse::Album, "x", Ok(vec![]));
        let kept = a.results.clone();
        assert_eq!(a.handle_key(code(KeyCode::Esc)), None);
        assert_eq!(a.results, kept);
    }

    #[test]
    fn the_opened_album_survives_a_tab_change_and_a_new_search_replaces_it() {
        let mut a = App::new();
        searched_then_opened_album(&mut a);
        a.handle_key(key('3'));
        a.handle_key(key('2'));
        assert!(a.list_open(), "leaving the tab does not close it");
        // A new search.
        a.handle_key(key('/'));
        a.input = "other".into();
        a.handle_key(code(KeyCode::Enter));
        let id = a.last_search_id;
        a.on_search_result(id, items());
        assert!(!a.list_open());
        a.handle_key(code(KeyCode::Esc));
        assert_eq!(a.results, items(), "the new results stay");
    }

    #[test]
    fn a_list_opened_inside_a_library_list_goes_back_step_by_step() {
        let mut a = App::new();
        opened_from_library(&mut a);
        a.handle_key(key('o')); // the saved album
        let token = a.last_search_id;
        a.on_browse_items(token, Browse::Album, "Alb", Ok(items()));
        assert_eq!(a.shown_items().unwrap(), items().as_slice());
        // First back to the list of saved albums, then to the library itself.
        assert_eq!(a.handle_key(code(KeyCode::Esc)), None);
        assert_eq!(a.shown_items().unwrap()[0].name, "Alb");
        assert_eq!(a.handle_key(code(KeyCode::Esc)), None);
        assert_eq!((a.tab, a.list_open()), (Tab::Library, false));
    }

    #[test]
    fn queue_add_still_accepts_tracks_only() {
        let mut a = App::new();
        a.last_search_id = 1;
        a.on_search_result(1, items());
        a.handle_key(key('j')); // album
        assert_eq!(a.handle_key(key('a')), None);
        assert!(a.message.as_deref().unwrap().contains("Only tracks"));
    }

    // ---- Choosing a device (the playback target) ----

    fn devices() -> Vec<Device> {
        let d = |name: &str, active: bool, restricted: bool| Device {
            name: name.into(),
            kind: "Speaker".into(),
            is_active: active,
            is_restricted: restricted,
            volume: Some(30),
        };
        vec![
            d("cueferry-soloist", true, false),
            d("Echo", false, false),
            d("Locked", false, true),
        ]
    }

    #[test]
    fn the_devices_tab_is_reached_with_4_and_tab_and_loads_the_list() {
        let mut a = App::new();
        assert_eq!(a.handle_key(key('5')), Some(Cmd::LoadDevices));
        assert_eq!(a.tab, Tab::Devices);
        // A full cycle: Search -> Queue -> Library -> Devices -> Home -> Search.
        let mut b = App::new();
        b.handle_key(code(KeyCode::Tab));
        b.handle_key(code(KeyCode::Tab));
        assert_eq!(b.handle_key(code(KeyCode::Tab)), Some(Cmd::LoadDevices));
        assert_eq!(b.tab, Tab::Devices);
        b.handle_key(code(KeyCode::Tab));
        assert_eq!(b.tab, Tab::Home);
        b.handle_key(code(KeyCode::Tab));
        assert_eq!(b.tab, Tab::Search);
    }

    #[test]
    fn enter_switches_to_the_selected_device_by_name() {
        let mut a = App::new();
        a.handle_key(key('5'));
        a.on_devices(devices());
        a.handle_key(key('j'));
        assert_eq!(
            a.handle_key(code(KeyCode::Enter)),
            Some(Cmd::UseDevice("Echo".into()))
        );
        assert!(a.message.as_deref().unwrap().contains("Echo"));
    }

    #[test]
    fn the_active_and_restricted_devices_are_not_switched_to() {
        let mut a = App::new();
        a.handle_key(key('5'));
        a.on_devices(devices());
        // Already the target
        assert_eq!(a.handle_key(code(KeyCode::Enter)), None);
        assert!(a.message.as_deref().unwrap().contains("already"));
        // Cannot be controlled
        a.handle_key(key('j'));
        a.handle_key(key('j'));
        assert_eq!(a.handle_key(code(KeyCode::Enter)), None);
        assert!(
            a.message
                .as_deref()
                .unwrap()
                .contains("cannot be controlled")
        );
    }

    #[test]
    fn device_list_updates_clamp_the_cursor_and_report_errors() {
        let mut a = App::new();
        a.handle_key(key('5'));
        a.on_devices(devices());
        a.handle_key(key('j'));
        a.handle_key(key('j'));
        assert_eq!(a.selected, 2);
        a.on_devices(devices()[..1].to_vec());
        assert_eq!(a.selected, 0);
        a.on_devices(vec![]);
        assert_eq!(a.handle_key(code(KeyCode::Enter)), None);
        a.on_devices_error("cannot connect".into());
        assert!(a.message.as_deref().unwrap().contains("cannot connect"));
        // When on another tab, do not move the cursor.
        let mut b = App::new();
        b.handle_key(key('5'));
        b.on_devices(devices());
        b.handle_key(key('j'));
        b.handle_key(key('2'));
        b.selected = 0;
        b.on_devices(devices()[..1].to_vec());
        assert_eq!(b.selected, 0);
    }

    fn on_device(name: &str, control: &str) -> Value {
        let mut st = playing_state();
        st["device_name"] = json!(name);
        st["control"] = json!(control);
        st
    }

    #[test]
    fn the_device_list_is_fetched_again_when_the_playback_target_changes() {
        let mut a = App::new();
        a.now_ms = 1_000;
        a.set_state(&on_device("cueferry-soloist", "soloist"));
        a.handle_key(key('5'));
        a.on_devices(devices());
        // Nothing changed: no reload.
        a.now_ms = 5_000;
        assert_eq!(a.on_tick(), None);
        // The target changed (e.g. switched from another app): reload after a short wait.
        a.set_state(&on_device("Echo", "remote"));
        assert_eq!(a.on_tick(), None);
        a.now_ms = 6_000;
        assert_eq!(a.on_tick(), Some(Cmd::LoadDevices));
        assert_eq!(a.on_tick(), None);
    }

    #[test]
    fn a_stale_device_list_is_fetched_again_until_the_mark_matches() {
        let mut a = App::new();
        a.now_ms = 1_000;
        a.set_state(&on_device("cueferry-soloist", "soloist"));
        a.handle_key(key('5'));
        a.set_state(&on_device("Echo", "remote"));
        // The reply still says the old device is active: keep asking.
        a.on_devices(devices());
        a.now_ms = 3_000;
        assert_eq!(a.on_tick(), Some(Cmd::LoadDevices));
        // The mark now matches the state: stop.
        let mut fresh = devices();
        fresh[0].is_active = false;
        fresh[1].is_active = true;
        a.on_devices(fresh);
        a.now_ms = 10_000;
        assert_eq!(a.on_tick(), None);
    }

    #[test]
    fn a_device_list_that_never_matches_stops_being_retried() {
        let mut a = App::new();
        a.now_ms = 1_000;
        a.set_state(&on_device("cueferry-soloist", "soloist"));
        a.handle_key(key('5'));
        a.set_state(&on_device("Other", "remote"));
        let mut loads = 0;
        for i in 0..30 {
            a.on_devices(devices());
            a.now_ms = 10_000 + i * 2_000;
            if a.on_tick() == Some(Cmd::LoadDevices) {
                loads += 1;
            }
        }
        assert!((1..=6).contains(&loads), "loads = {loads}");
    }

    #[test]
    fn opening_the_devices_tab_after_a_change_elsewhere_still_retries_a_stale_list() {
        let mut a = App::new();
        a.now_ms = 1_000;
        a.set_state(&on_device("cueferry-soloist", "soloist"));
        // The target changes while another tab is shown.
        a.set_state(&on_device("Echo", "remote"));
        assert_eq!(a.handle_key(key('5')), Some(Cmd::LoadDevices));
        // Spotify's list still lags: it must be asked again.
        a.on_devices(devices());
        a.now_ms = 3_000;
        assert_eq!(a.on_tick(), Some(Cmd::LoadDevices));
    }

    #[test]
    fn leaving_the_devices_tab_drops_pending_retries() {
        let mut a = App::new();
        a.now_ms = 1_000;
        a.set_state(&on_device("cueferry-soloist", "soloist"));
        a.handle_key(key('5'));
        a.set_state(&on_device("Echo", "remote"));
        a.on_devices(devices());
        a.handle_key(key('2'));
        a.now_ms = 9_000;
        assert_eq!(a.on_tick(), None);
        // Coming back does not reuse leftover retries from before.
        a.set_state(&on_device("Echo", "remote"));
        a.handle_key(key('5'));
        a.on_devices(devices());
        assert_eq!(a.devices_retries, DEVICE_RELOAD_RETRIES - 1);
    }

    #[test]
    fn the_device_list_is_fetched_again_when_only_the_active_flag_changes() {
        let mut a = App::new();
        a.now_ms = 1_000;
        let mut st = on_device("Echo", "remote");
        st["is_active"] = json!(true);
        a.set_state(&st);
        a.handle_key(key('5'));
        a.on_devices(devices());
        st["is_active"] = json!(false);
        a.set_state(&st);
        a.now_ms = 3_000;
        assert_eq!(a.on_tick(), Some(Cmd::LoadDevices));
    }

    #[test]
    fn no_device_reload_happens_on_other_tabs() {
        let mut a = App::new();
        a.now_ms = 1_000;
        a.set_state(&on_device("cueferry-soloist", "soloist"));
        a.set_state(&on_device("Echo", "remote"));
        a.now_ms = 9_000;
        assert_eq!(a.on_tick(), None);
    }

    #[test]
    fn the_view_knows_whether_controls_go_to_another_device() {
        let mut st = playing_state();
        assert_eq!(
            View::from_state(&st).control,
            "soloist",
            "Soloist if absent"
        );
        st["control"] = json!("remote");
        assert_eq!(View::from_state(&st).control, "remote");
    }

    #[test]
    fn capital_l_cycles_the_language_but_only_outside_input_mode() {
        let mut a = App::new();
        assert_eq!(a.handle_key(key('L')), Some(Cmd::CycleLang));
        a.handle_key(key('/'));
        assert_eq!(a.mode, Mode::Input);
        // While typing, just a character.
        assert_eq!(a.handle_key(key('L')), None);
        assert_eq!(a.input, "L");
    }
    fn pl(id: &str, name: &str, readable: Option<bool>) -> Playlist {
        Playlist {
            id: id.into(),
            name: name.into(),
            total_items: None,
            readable,
        }
    }

    #[test]
    fn the_view_keeps_the_track_uri() {
        let v = View::from_state(&playing_state());
        assert_eq!(v.track.as_ref().unwrap().uri, "spotify:track:1");
        assert_eq!(v.queue[0].uri, "spotify:track:2");
    }

    #[test]
    fn f_toggles_the_favorite_of_the_playing_track() {
        let mut a = app_playing();
        assert_eq!(
            a.handle_key(key('f')),
            Some(Cmd::ToggleFavorite("spotify:track:1".into()))
        );
        // When nothing is playing, do not send; show the reason.
        let mut b = App::new();
        assert_eq!(b.handle_key(key('f')), None);
        assert!(b.message.is_some());
    }

    #[test]
    fn capital_f_targets_the_selected_track_and_refuses_other_kinds() {
        let mut a = app_playing();
        a.on_search_result(0, items());
        a.selected = 0;
        assert_eq!(
            a.handle_key(key('F')),
            Some(Cmd::ToggleFavorite("spotify:track:1".into()))
        );
        a.selected = 1; // album
        a.message = None;
        assert_eq!(a.handle_key(key('F')), None);
        assert!(a.message.is_some(), "a reason is shown for a non-track");
        // A track in the queue can be selected too.
        a.handle_key(key('3'));
        a.selected = 0;
        assert_eq!(
            a.handle_key(key('F')),
            Some(Cmd::ToggleFavorite("spotify:track:2".into()))
        );
    }

    #[test]
    fn the_liked_state_is_asked_once_per_track_and_again_when_the_track_changes() {
        let mut a = app_playing();
        assert_eq!(a.on_tick(), Some(Cmd::CheckLiked("spotify:track:1".into())));
        assert_eq!(a.on_tick(), None, "the same track is not asked again");
        a.on_liked("spotify:track:1", true);
        assert_eq!(a.liked_of_playing(), Some(true));
        let mut st = playing_state();
        st["track"]["uri"] = json!("spotify:track:7");
        a.set_state(&st);
        assert_eq!(
            a.liked_of_playing(),
            None,
            "another track's answer is not used"
        );
        assert_eq!(a.on_tick(), Some(Cmd::CheckLiked("spotify:track:7".into())));
        // The answer for a previous track that arrives late does not affect the current track's display.
        a.on_liked("spotify:track:1", false);
        assert_eq!(a.liked_of_playing(), None);
        // When nothing is playing or there is no URI, do not ask.
        assert_eq!(App::new().on_tick(), None);
    }

    #[test]
    fn c_opens_the_playlist_picker_with_only_writable_playlists() {
        let mut a = app_playing();
        a.on_playlists(vec![
            pl("a", "mine", Some(true)),
            pl("b", "someone else's", Some(false)),
            pl("c", "unknown", None),
        ]);
        assert_eq!(a.handle_key(key('c')), Some(Cmd::LoadPlaylists));
        assert_eq!(a.mode, Mode::Pick);
        let names: Vec<_> = a.pick_candidates().iter().map(|p| p.name.clone()).collect();
        assert_eq!(names, ["mine", "unknown"]);
        a.handle_key(key('j'));
        assert_eq!(
            a.handle_key(code(KeyCode::Enter)),
            Some(Cmd::AddToPlaylist {
                id: "c".into(),
                name: "unknown".into(),
                uri: "spotify:track:1".into(),
            })
        );
        assert_eq!(a.mode, Mode::Normal);
    }

    #[test]
    fn the_picker_can_be_cancelled_and_does_not_leak_other_keys() {
        let mut a = app_playing();
        a.on_playlists(vec![pl("a", "mine", Some(true))]);
        a.handle_key(key('c'));
        // While choosing, playback keys and the like are not passed through.
        assert_eq!(a.handle_key(key(' ')), None);
        assert_eq!(a.handle_key(key('q')), None);
        assert_eq!(a.mode, Mode::Pick);
        assert_eq!(a.handle_key(code(KeyCode::Esc)), None);
        assert_eq!(a.mode, Mode::Normal);
    }

    #[test]
    fn the_picker_with_no_writable_playlist_says_so_instead_of_adding() {
        let mut a = app_playing();
        a.on_playlists(vec![pl("b", "someone else's", Some(false))]);
        a.handle_key(key('c'));
        assert_eq!(a.handle_key(code(KeyCode::Enter)), None);
        assert_eq!(a.mode, Mode::Pick, "stays open until the candidates arrive");
        a.on_playlists(vec![pl("a", "mine", Some(true))]);
        assert!(matches!(
            a.handle_key(code(KeyCode::Enter)),
            Some(Cmd::AddToPlaylist { .. })
        ));
    }

    #[test]
    fn capital_c_adds_the_selected_track_but_not_an_album() {
        let mut a = app_playing();
        a.on_search_result(0, items());
        a.on_playlists(vec![pl("a", "mine", Some(true))]);
        a.selected = 1;
        assert_eq!(a.handle_key(key('C')), None);
        assert_eq!(a.mode, Mode::Normal);
        a.selected = 0;
        a.handle_key(key('C'));
        assert_eq!(a.mode, Mode::Pick);
        assert_eq!(
            a.handle_key(code(KeyCode::Enter)),
            Some(Cmd::AddToPlaylist {
                id: "a".into(),
                name: "mine".into(),
                uri: "spotify:track:1".into(),
            })
        );
    }
    fn albums() -> Vec<Item> {
        vec![
            Item {
                name: "Album One".into(),
                uri: "spotify:album:A1".into(),
                detail: Some("Origa".into()),
                album: None,
            },
            Item {
                name: "Album Two".into(),
                uri: "spotify:album:A2".into(),
                detail: None,
                album: None,
            },
        ]
    }

    #[test]
    fn the_home_tab_is_reached_with_5_and_tab_and_loads_the_albums() {
        let mut a = App::new();
        assert_eq!(a.handle_key(key('1')), Some(Cmd::LoadHome));
        assert_eq!(a.tab, Tab::Home);
        let mut b = App::new();
        b.tab = Tab::Devices;
        assert_eq!(b.handle_key(code(KeyCode::Tab)), Some(Cmd::LoadHome));
        assert_eq!(b.handle_key(code(KeyCode::Tab)), None);
        assert_eq!(b.tab, Tab::Search);
    }

    #[test]
    fn home_enter_plays_the_album_and_o_opens_its_tracks() {
        let mut a = App::new();
        a.tab = Tab::Home;
        a.on_home(Ok(albums()));
        a.handle_key(key('j'));
        assert_eq!(
            a.handle_key(code(KeyCode::Enter)),
            Some(Cmd::Play(Some("spotify:album:A2".into())))
        );
        let Some(Cmd::OpenBrowse { kind, id, name, .. }) = a.handle_key(key('o')) else {
            panic!("o should open the album");
        };
        assert_eq!(
            (kind, id.as_str(), name.as_str()),
            (Browse::Album, "A2", "Album Two")
        );
    }

    #[test]
    fn home_keys_on_an_empty_list_do_nothing() {
        let mut a = App::new();
        a.tab = Tab::Home;
        assert_eq!(a.handle_key(code(KeyCode::Enter)), None);
        assert_eq!(a.handle_key(key('o')), None);
        assert_eq!(a.handle_key(key('a')), None);
    }

    #[test]
    fn esc_goes_back_to_home_after_opening_an_album_from_it() {
        let mut a = App::new();
        a.tab = Tab::Home;
        a.on_home(Ok(albums()));
        let Some(Cmd::OpenBrowse { token, .. }) = a.handle_key(key('o')) else {
            panic!("o should open the album");
        };
        a.on_browse_items(token, Browse::Album, "Album One", Ok(items()));
        assert_eq!(a.tab, Tab::Home, "the list opens inside Home");
        assert!(a.can_go_back());
        assert_eq!(a.handle_key(code(KeyCode::Esc)), None);
        assert_eq!(a.tab, Tab::Home);
        assert!(!a.can_go_back());
    }

    #[test]
    fn a_late_home_list_does_not_move_the_cursor_of_another_tab() {
        let mut a = App::new();
        a.tab = Tab::Queue;
        a.selected = 3;
        a.on_home(Ok(albums()));
        assert_eq!((a.tab, a.selected), (Tab::Queue, 3));
        assert_eq!(a.home.len(), 2);
    }

    #[test]
    fn a_home_error_is_shown_and_keeps_the_old_list() {
        let mut a = App::new();
        a.on_home(Ok(albums()));
        a.on_home(Err("boom".into()));
        assert_eq!(a.home.len(), 2);
        assert!(a.message.as_deref().is_some_and(|m| m.contains("boom")));
    }

    #[test]
    fn esc_returns_to_the_same_home_row_without_fetching_again() {
        let mut a = App::new();
        a.tab = Tab::Home;
        a.on_home(Ok(albums()));
        a.handle_key(key('j'));
        let Some(Cmd::OpenBrowse { token, .. }) = a.handle_key(key('o')) else {
            panic!("o should open the album");
        };
        a.on_browse_items(token, Browse::Album, "Album Two", Ok(items()));
        assert_eq!(a.handle_key(code(KeyCode::Esc)), None);
        assert_eq!((a.tab, a.selected), (Tab::Home, 1));
    }

    #[test]
    fn home_is_fetched_again_only_when_it_is_old() {
        let mut a = App::new();
        a.now_ms = 1_000;
        assert_eq!(a.handle_key(key('1')), Some(Cmd::LoadHome));
        a.on_home(Ok(albums()));
        a.handle_key(key('2'));
        a.now_ms = 30_000;
        assert_eq!(a.handle_key(key('1')), None);
        a.handle_key(key('2'));
        a.now_ms = 62_000;
        assert_eq!(a.handle_key(key('1')), Some(Cmd::LoadHome));
    }

    #[test]
    fn a_late_album_does_not_replace_the_results_after_leaving_for_the_queue() {
        let mut a = App::new();
        a.tab = Tab::Home;
        a.on_home(Ok(albums()));
        let Some(Cmd::OpenBrowse { token, .. }) = a.handle_key(key('o')) else {
            panic!("o should open the album");
        };
        a.handle_key(key('3'));
        a.on_search_result(0, Vec::new());
        let before = a.results.clone();
        a.on_browse_items(token, Browse::Album, "Album One", Ok(items()));
        assert_eq!((a.tab, a.results.clone()), (Tab::Queue, before));
        // The answer is not lost: Home shows it when the user comes back.
        a.handle_key(key('1'));
        assert!(a.list_open());
    }
    fn open_menu(a: &mut App) {
        assert_eq!(a.handle_key(key('?')), None);
        assert_eq!(a.mode, Mode::Menu);
    }

    #[test]
    fn question_mark_opens_the_menu_and_esc_closes_it() {
        let mut a = App::new();
        open_menu(&mut a);
        assert!(a.menu_visible().len() > 10);
        assert_eq!(a.handle_key(code(KeyCode::Esc)), None);
        assert_eq!(a.mode, Mode::Normal);
    }

    #[test]
    fn the_menu_lists_only_the_actions_of_the_current_tab() {
        let keys =
            |a: &App| -> Vec<&'static str> { a.menu_entries().iter().map(|m| m.key).collect() };
        let mut a = App::new();
        a.tab = Tab::Search;
        assert!(keys(&a).contains(&"a") && !keys(&a).contains(&"H"));
        a.tab = Tab::Library;
        assert!(keys(&a).contains(&"H") && !keys(&a).contains(&"a"));
        a.tab = Tab::Home;
        assert!(keys(&a).contains(&"o") && !keys(&a).contains(&"P"));
        assert!(
            !keys(&a).contains(&"Esc"),
            "Esc only when there is a way back"
        );
    }

    #[test]
    fn typing_filters_and_enter_runs_the_selected_action() {
        let mut a = App::new();
        open_menu(&mut a);
        for c in ts!("tui-hint-shuffle").chars() {
            a.handle_key(key(c));
        }
        assert_eq!(a.menu_visible().len(), 1);
        let cmd = a.handle_key(code(KeyCode::Enter));
        assert!(matches!(cmd, Some(Cmd::Shuffle(_))), "{cmd:?}");
        assert_eq!(a.mode, Mode::Normal);
    }

    #[test]
    fn arrows_and_ctrl_n_p_move_and_letters_go_to_the_filter() {
        let mut a = App::new();
        open_menu(&mut a);
        a.handle_key(code(KeyCode::Down));
        a.handle_key(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::CONTROL));
        assert_eq!(a.menu.selected, 2);
        a.handle_key(KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL));
        a.handle_key(code(KeyCode::Up));
        assert_eq!(a.menu.selected, 0);
        a.handle_key(key('j'));
        assert_eq!(a.menu.filter, "j");
        a.handle_key(code(KeyCode::Backspace));
        assert_eq!(a.menu.filter, "");
    }

    #[test]
    fn a_filter_with_no_match_runs_nothing() {
        let mut a = App::new();
        open_menu(&mut a);
        for c in "zzzz".chars() {
            a.handle_key(key(c));
        }
        assert!(a.menu_visible().is_empty());
        assert_eq!(a.handle_key(code(KeyCode::Enter)), None);
        assert_eq!(a.mode, Mode::Menu);
    }

    #[test]
    fn the_menu_runs_the_default_key_even_when_the_user_rebound_it() {
        let mut a = App::new();
        // `n` (next) is rebound to `e`; the menu's "Next" must still be "next", not whatever `n` became.
        a.keymap = super::super::keys::KeyMap::parse("next = e\nsearch = n\n").unwrap();
        open_menu(&mut a);
        for c in ts!("tui-hint-next").chars() {
            a.handle_key(key(c));
        }
        assert_eq!(a.handle_key(code(KeyCode::Enter)), Some(Cmd::Next));
    }

    #[test]
    fn menu_keys_do_not_leak_to_normal_keys() {
        let mut a = App::new();
        open_menu(&mut a);
        // `q` is a letter for the filter here, not Quit.
        assert_eq!(a.handle_key(key('q')), None);
        assert_eq!(a.menu.filter, "q");
    }

    #[test]
    fn the_menu_can_switch_tabs() {
        let mut a = App::new();
        open_menu(&mut a);
        for c in ts!("tui-tab-home").chars() {
            a.handle_key(key(c));
        }
        assert_eq!(a.handle_key(code(KeyCode::Enter)), Some(Cmd::LoadHome));
        assert_eq!(a.tab, Tab::Home);
    }

    #[test]
    fn the_menu_filter_matches_the_key_as_shown_after_rebinding() {
        let mut a = App::new();
        a.keymap = super::super::keys::KeyMap::parse("next = e\n").unwrap();
        open_menu(&mut a);
        a.handle_key(key('e'));
        let hits: Vec<_> = a.menu_visible().iter().map(|m| m.key).collect();
        assert!(hits.contains(&"n"), "{hits:?}");
    }

    #[test]
    fn home_m_and_t_open_the_mix_and_the_top_artists_inside_home_and_esc_comes_back() {
        for (k, want) in [('m', Browse::TopMix), ('t', Browse::TopArtists)] {
            let mut a = App::new();
            a.tab = Tab::Home;
            a.on_home(Ok(albums()));
            let Some(Cmd::OpenBrowse {
                token, kind, id, ..
            }) = a.handle_key(key(k))
            else {
                panic!("{k} should open a list");
            };
            assert_eq!((kind, id.as_str()), (want, ""));
            a.on_browse_items(token, kind, "", Ok(items()));
            assert_eq!(a.tab, Tab::Home);
            assert_eq!(a.shown_items().unwrap().len(), items().len());
            a.handle_key(code(KeyCode::Esc));
            assert_eq!((a.tab, a.list_open()), (Tab::Home, false));
        }
    }

    #[test]
    fn m_and_t_do_nothing_outside_home() {
        let mut a = App::new();
        assert_eq!(a.handle_key(key('t')), None);
        assert_eq!(a.handle_key(key('m')), None);
    }

    fn mix_albums() -> Vec<Item> {
        vec![
            Item {
                name: "Al7".into(),
                uri: "spotify:album:A7".into(),
                detail: Some("Origa".into()),
                album: None,
            },
            Item {
                name: "Al8".into(),
                uri: "spotify:album:A8".into(),
                detail: None,
                album: None,
            },
        ]
    }

    /// Open the mix from Home with its albums.
    fn open_mix_with_albums(a: &mut App) {
        a.tab = Tab::Home;
        a.on_home(Ok(albums()));
        let Some(Cmd::OpenBrowse { token, kind, .. }) = a.handle_key(key('m')) else {
            panic!("m should open the mix");
        };
        a.on_browse_albums(token, kind, "", Ok(items()), Some(mix_albums()));
    }

    #[test]
    fn the_mix_stays_in_home_when_the_user_visits_other_tabs() {
        let mut a = App::new();
        open_mix_with_albums(&mut a);
        a.handle_key(key('j'));
        a.handle_key(key('3'));
        a.handle_key(key('2'));
        // The Search tab is the search: no mix tracks, and the kinds apply again.
        assert!(!a.list_open());
        assert!(a.results.is_empty());
        assert_eq!(a.handle_key(key(']')), None);
        assert_ne!(a.message.as_deref(), Some(ts!("tui-kind-not-for-lists")));
        // Home still has the mix open, with the cursor where it was.
        a.handle_key(key('1'));
        assert!(a.list_open());
        assert_eq!(a.selected, 1);
        assert_eq!(a.shown_items().unwrap(), items().as_slice());
    }

    #[test]
    fn v_groups_the_mix_by_album_and_back() {
        let mut a = App::new();
        open_mix_with_albums(&mut a);
        a.handle_key(key('j'));
        assert_eq!(a.handle_key(key('v')), None);
        assert_eq!(a.shown_items().unwrap(), mix_albums().as_slice());
        assert_eq!(
            a.selected, 0,
            "the cursor starts at the top of the new view"
        );
        // Enter plays the album; o opens its tracks inside the mix's list.
        assert_eq!(
            a.handle_key(code(KeyCode::Enter)),
            Some(Cmd::Play(Some("spotify:album:A7".into())))
        );
        let Some(Cmd::OpenBrowse { kind, id, .. }) = a.handle_key(key('o')) else {
            panic!("o should open the album");
        };
        assert_eq!((kind, id.as_str()), (Browse::Album, "A7"));
        assert_eq!(a.handle_key(key('v')), None);
        assert_eq!(a.shown_items().unwrap(), items().as_slice());
    }

    #[test]
    fn v_does_nothing_in_a_list_without_albums() {
        let mut a = App::new();
        opened_from_library(&mut a);
        assert_eq!(a.handle_key(key('v')), None);
        assert!(!a.menu_entries().iter().any(|m| m.key == "v"));
        let mut b = App::new();
        open_mix_with_albums(&mut b);
        assert!(b.menu_entries().iter().any(|m| m.key == "v"));
    }

    #[test]
    fn inside_a_library_list_the_root_keys_do_not_apply() {
        let mut a = App::new();
        a.on_playlists(playlists());
        opened_from_library(&mut a);
        // P, A, R, H belong to the playlists; inside a list they do nothing.
        for c in ['P', 'A', 'R', 'H'] {
            assert_eq!(a.handle_key(key(c)), None, "{c}");
        }
        assert!(a.list_open());
    }

    #[test]
    fn slash_from_a_tab_with_an_open_list_searches_and_leaves_that_list_alone() {
        let mut a = App::new();
        opened_from_library(&mut a);
        a.handle_key(key('/'));
        assert_eq!((a.tab, a.mode), (Tab::Search, Mode::Input));
        a.handle_key(code(KeyCode::Esc));
        a.handle_key(key('4'));
        assert!(a.list_open(), "the Library list is still open");
    }

    #[test]
    fn the_menu_in_a_list_offers_the_list_actions_not_the_tab_root_ones() {
        let mut a = App::new();
        opened_from_library(&mut a);
        let keys: Vec<&str> = a.menu_entries().iter().map(|m| m.key).collect();
        assert!(keys.contains(&"a") && keys.contains(&"o") && keys.contains(&"Esc"));
        // P is "play from here" in a list; the Library root keys (A/R/H) are not offered.
        assert!(keys.contains(&"P") && !keys.contains(&"H"), "{keys:?}");
    }

    #[test]
    fn slash_closes_the_lists_over_the_search_results_so_the_same_term_can_be_searched_again() {
        let mut a = App::new();
        a.kind = Kind::Album;
        a.input = "q".into();
        a.last_search_id = 1;
        a.sent = Some((Kind::Album, "q".into()));
        a.on_search_result(1, items());
        a.handle_key(key('j'));
        let Some(Cmd::OpenBrowse { token, .. }) = a.handle_key(key('o')) else {
            panic!("an album should open");
        };
        a.on_browse_items(token, Browse::Album, "x", Ok(items()));
        assert!(a.list_open());
        a.handle_key(key('/'));
        assert!(!a.list_open(), "the results are visible while typing");
        a.handle_key(key('q'));
        a.handle_key(code(KeyCode::Enter));
        assert!(!a.list_open());
    }

    #[test]
    fn a_list_asked_for_and_then_cancelled_does_not_open_later() {
        let mut a = App::new();
        a.on_playlists(playlists());
        a.tab = Tab::Library;
        let Some(Cmd::OpenPlaylist { token, .. }) = a.handle_key(code(KeyCode::Enter)) else {
            panic!("Enter should open the playlist");
        };
        a.handle_key(code(KeyCode::Esc));
        a.on_playlist_items(token, "mix", Ok(items()));
        assert!(!a.list_open());
        // The same with the tab key.
        let Some(Cmd::OpenPlaylist { token, .. }) = a.handle_key(code(KeyCode::Enter)) else {
            panic!("Enter should open the playlist");
        };
        a.handle_key(key('4'));
        a.on_playlist_items(token, "mix", Ok(items()));
        assert!(!a.list_open());
    }

    fn track_with_album() -> Vec<Item> {
        vec![
            Item {
                name: "song".into(),
                uri: "spotify:track:1".into(),
                detail: None,
                album: Some(("Al7".into(), "spotify:album:A7".into())),
            },
            Item {
                name: "bare".into(),
                uri: "spotify:track:2".into(),
                detail: None,
                album: None,
            },
        ]
    }

    #[test]
    fn o_on_a_track_opens_its_album_and_does_nothing_without_one() {
        let mut a = App::new();
        a.last_search_id = 1;
        a.on_search_result(1, track_with_album());
        let Some(Cmd::OpenBrowse { kind, id, name, .. }) = a.handle_key(key('o')) else {
            panic!("o on a track with an album should open the album");
        };
        assert_eq!(
            (kind, id.as_str(), name.as_str()),
            (Browse::Album, "A7", "Al7")
        );
        a.handle_key(key('j'));
        assert_eq!(a.handle_key(key('o')), None);
    }

    #[test]
    fn five_m_o_opens_the_album_of_the_mix_track_without_g() {
        let mut a = App::new();
        a.tab = Tab::Home;
        a.on_home(Ok(albums()));
        let Some(Cmd::OpenBrowse { token, kind, .. }) = a.handle_key(key('m')) else {
            panic!("m should open the mix");
        };
        a.on_browse_albums(token, kind, "", Ok(track_with_album()), Some(mix_albums()));
        let Some(Cmd::OpenBrowse { kind, id, .. }) = a.handle_key(key('o')) else {
            panic!("o should open the album");
        };
        assert_eq!((kind, id.as_str()), (Browse::Album, "A7"));
    }

    fn visible_keys(a: &App) -> Vec<&'static str> {
        a.menu_visible().iter().map(|m| m.key).collect()
    }

    #[test]
    fn the_menu_hides_actions_that_would_do_nothing_for_the_selected_row() {
        let mut a = App::new();
        // No results yet: nothing to open, queue, play, or favorite.
        let none = visible_keys(&a);
        for k in ["o", "a", "Enter", "F", "C", "f", "c"] {
            assert!(!none.contains(&k), "{k} in {none:?}");
        }
        assert!(none.contains(&"q") && none.contains(&"/"));
        a.last_search_id = 1;
        a.on_search_result(1, track_with_album());
        let first = visible_keys(&a);
        for k in ["o", "a", "Enter", "F", "C"] {
            assert!(first.contains(&k), "{k} in {first:?}");
        }
        // The second track has no album: `o` goes away, the rest stay.
        a.handle_key(key('j'));
        let second = visible_keys(&a);
        assert!(
            !second.contains(&"o") && second.contains(&"a"),
            "{second:?}"
        );
    }

    #[test]
    fn the_menu_shows_favorite_and_playlist_actions_for_the_playing_track_only_when_one_plays() {
        let mut a = app_playing();
        let k = visible_keys(&a);
        assert!(k.contains(&"f") && k.contains(&"c"), "{k:?}");
        a.view.track = None;
        let k = visible_keys(&a);
        assert!(!k.contains(&"f") && !k.contains(&"c"), "{k:?}");
    }

    #[test]
    fn the_menu_on_the_library_and_home_roots_follows_the_rows() {
        let mut a = App::new();
        a.tab = Tab::Library;
        let k = visible_keys(&a);
        assert!(!k.contains(&"P") && !k.contains(&"Enter"), "{k:?}");
        a.on_playlists(playlists());
        let k = visible_keys(&a);
        assert!(k.contains(&"P") && k.contains(&"Enter"), "{k:?}");
        a.tab = Tab::Home;
        assert!(!visible_keys(&a).contains(&"o"));
        a.on_home(Ok(albums()));
        assert!(visible_keys(&a).contains(&"o"));
    }

    fn three_tracks() -> Vec<Item> {
        (1..=3)
            .map(|n| Item {
                name: format!("t{n}"),
                uri: format!("spotify:track:T{n}"),
                detail: None,
                album: None,
            })
            .collect()
    }

    #[test]
    fn p_in_a_list_plays_from_the_selected_row_to_the_end() {
        let mut a = App::new();
        a.tab = Tab::Home;
        a.on_home(Ok(albums()));
        let Some(Cmd::OpenBrowse { token, kind, .. }) = a.handle_key(key('m')) else {
            panic!("m should open the mix");
        };
        a.on_browse_albums(token, kind, "", Ok(three_tracks()), Some(mix_albums()));
        a.handle_key(key('j'));
        assert_eq!(
            a.handle_key(key('P')),
            Some(Cmd::PlayTracks(vec![
                "spotify:track:T2".into(),
                "spotify:track:T3".into()
            ]))
        );
    }

    #[test]
    fn p_works_on_search_results_too_and_keeps_only_playable_rows() {
        let mut a = App::new();
        a.last_search_id = 1;
        let mut rows = three_tracks();
        rows.insert(1, items()[1].clone()); // an album between the tracks
        a.on_search_result(1, rows);
        assert_eq!(
            a.handle_key(key('P')),
            Some(Cmd::PlayTracks(vec![
                "spotify:track:T1".into(),
                "spotify:track:T2".into(),
                "spotify:track:T3".into()
            ]))
        );
    }

    #[test]
    fn p_is_limited_to_the_most_the_daemon_accepts() {
        let mut a = App::new();
        a.last_search_id = 1;
        let many: Vec<Item> = (0..cueferry_proto::PLAY_TRACKS_MAX + 10)
            .map(|n| Item {
                name: "t".into(),
                uri: format!("spotify:track:T{n}"),
                detail: None,
                album: None,
            })
            .collect();
        a.on_search_result(1, many);
        let Some(Cmd::PlayTracks(uris)) = a.handle_key(key('P')) else {
            panic!("P should play the list");
        };
        assert_eq!(uris.len(), cueferry_proto::PLAY_TRACKS_MAX);
    }

    #[test]
    fn p_on_albums_or_nothing_says_so_and_sends_nothing() {
        let mut a = App::new();
        assert_eq!(a.handle_key(key('P')), None);
        a.last_search_id = 1;
        a.on_search_result(1, items()); // a track and an album: the cursor is on the track
        a.handle_key(key('j')); // the album row
        assert_eq!(a.handle_key(key('P')), None);
        assert_eq!(a.message.as_deref(), Some(ts!("tui-play-from-here-tracks")));
    }

    #[test]
    fn p_keeps_its_library_meaning_on_the_playlists() {
        let mut a = App::new();
        a.tab = Tab::Library;
        a.on_playlists(playlists());
        assert!(matches!(a.handle_key(key('P')), Some(Cmd::Play(Some(_)))));
    }

    #[test]
    fn the_menu_offers_play_from_here_only_on_a_track_row() {
        let mut a = App::new();
        assert!(!visible_keys(&a).contains(&"P"));
        a.last_search_id = 1;
        a.on_search_result(1, three_tracks());
        assert!(visible_keys(&a).contains(&"P"));
    }

    fn open_home_list(a: &mut App, k: char) -> (u64, Browse) {
        a.tab = Tab::Home;
        a.on_home(Ok(albums()));
        let Some(Cmd::OpenBrowse { token, kind, .. }) = a.handle_key(key(k)) else {
            panic!("{k} should ask for a list");
        };
        (token, kind)
    }

    #[test]
    fn home_d_and_w_ask_for_forgotten_favorites_and_new_releases() {
        let mut a = App::new();
        let (_, kind) = open_home_list(&mut a, 'd');
        assert_eq!(kind, Browse::Rediscover);
        let mut b = App::new();
        let (_, kind) = open_home_list(&mut b, 'w');
        assert_eq!(kind, Browse::NewReleases);
        // Only on the Home root.
        let mut c = App::new();
        assert_eq!(c.handle_key(key('d')), None);
        assert_eq!(c.handle_key(key('w')), None);
    }

    #[test]
    fn a_discovery_list_is_kept_for_a_few_minutes_so_the_quota_is_not_spent_again() {
        let mut a = App::new();
        a.now_ms = 1_000;
        let (token, kind) = open_home_list(&mut a, 'w');
        a.on_browse_items(token, kind, "", Ok(items()));
        a.handle_key(code(KeyCode::Esc));
        // Soon after: shown again at once, nothing is asked.
        a.now_ms = 60_000;
        assert_eq!(a.handle_key(key('w')), None);
        assert_eq!(a.shown_items().unwrap(), items().as_slice());
        a.handle_key(code(KeyCode::Esc));
        // Much later: asked again.
        a.now_ms = 1_000 + 301_000;
        assert!(matches!(
            a.handle_key(key('w')),
            Some(Cmd::OpenBrowse { .. })
        ));
    }

    #[test]
    fn a_failed_discovery_is_not_kept_and_each_kind_has_its_own_cache() {
        let mut a = App::new();
        let (token, kind) = open_home_list(&mut a, 'd');
        a.on_browse_items(token, kind, "", Err("boom".into()));
        assert!(!a.list_open());
        assert!(matches!(
            a.handle_key(key('d')),
            Some(Cmd::OpenBrowse { .. })
        ));
        let mut b = App::new();
        let (token, kind) = open_home_list(&mut b, 'm');
        b.on_browse_items(token, kind, "", Ok(items()));
        b.handle_key(code(KeyCode::Esc));
        assert!(matches!(
            b.handle_key(key('t')),
            Some(Cmd::OpenBrowse { .. })
        ));
    }

    #[test]
    fn the_cached_mix_keeps_its_album_grouping() {
        let mut a = App::new();
        let (token, kind) = open_home_list(&mut a, 'm');
        a.on_browse_albums(token, kind, "", Ok(items()), Some(mix_albums()));
        a.handle_key(code(KeyCode::Esc));
        assert_eq!(a.handle_key(key('m')), None);
        assert_eq!(a.handle_key(key('v')), None);
        assert_eq!(a.shown_items().unwrap(), mix_albums().as_slice());
    }

    #[test]
    fn v_remembers_the_row_of_each_view() {
        let mut a = App::new();
        a.tab = Tab::Home;
        a.on_home(Ok(albums()));
        let Some(Cmd::OpenBrowse { token, kind, .. }) = a.handle_key(key('m')) else {
            panic!("m should open the mix");
        };
        a.on_browse_albums(token, kind, "", Ok(three_tracks()), Some(mix_albums()));
        a.handle_key(key('j'));
        a.handle_key(key('j'));
        assert_eq!(a.selected, 2);
        a.handle_key(key('v'));
        assert_eq!(a.selected, 0, "the albums start at the top");
        a.handle_key(key('j'));
        a.handle_key(key('v'));
        assert_eq!(
            a.selected, 2,
            "the tracks come back to the row they were on"
        );
        a.handle_key(key('v'));
        assert_eq!(a.selected, 1, "and so do the albums");
    }

    #[test]
    fn the_cursor_of_the_search_results_and_the_library_survives_a_visit_to_another_tab() {
        let mut a = App::new();
        a.last_search_id = 1;
        a.on_search_result(1, three_tracks());
        a.handle_key(key('j'));
        a.handle_key(key('j'));
        a.handle_key(key('3'));
        a.handle_key(key('2'));
        assert_eq!(a.selected, 2);
        let mut b = App::new();
        b.on_playlists(playlists());
        b.handle_key(key('4'));
        b.handle_key(key('j'));
        b.handle_key(key('5'));
        b.handle_key(key('4'));
        assert_eq!(b.selected, 1);
        // The queue and the devices follow live state, so their cursor starts at the top.
        b.handle_key(key('3'));
        assert_eq!(b.selected, 0);
    }

    #[test]
    fn a_remembered_cursor_is_clamped_when_the_list_got_shorter() {
        let mut a = App::new();
        a.last_search_id = 1;
        a.on_search_result(1, three_tracks());
        a.handle_key(key('j'));
        a.handle_key(key('j'));
        a.handle_key(key('3'));
        a.last_search_id += 1;
        let id = a.last_search_id;
        a.on_search_result(id, three_tracks()[..1].to_vec());
        a.handle_key(key('2'));
        assert_eq!(a.selected, 0);
    }

    #[test]
    fn showing_a_cached_list_cancels_a_request_that_is_still_on_its_way() {
        let mut a = App::new();
        // `t` was fetched earlier and is cached.
        let (token, kind) = open_home_list(&mut a, 't');
        a.on_browse_items(token, kind, "", Ok(items()));
        a.handle_key(code(KeyCode::Esc));
        // `d` is asked for (not cached); before it arrives, the cached `t` is shown.
        let Some(Cmd::OpenBrowse { token: late, .. }) = a.handle_key(key('d')) else {
            panic!("d should ask for a list");
        };
        assert_eq!(a.handle_key(key('t')), None);
        assert!(a.list_open());
        // The answer to `d` arrives now: it is not wanted any more.
        a.on_browse_items(late, Browse::Rediscover, "", Ok(three_tracks()));
        assert_eq!(a.shown_items().unwrap(), items().as_slice());
        a.handle_key(code(KeyCode::Esc));
        assert!(!a.list_open(), "no second list was opened");
    }

    #[test]
    fn a_cached_list_has_the_title_it_had_the_first_time() {
        let mut a = App::new();
        let (token, kind) = open_home_list(&mut a, 'w');
        a.on_browse_items(token, kind, "", Ok(items()));
        let first = a.list_view().unwrap().title.clone();
        a.handle_key(code(KeyCode::Esc));
        a.handle_key(key('w'));
        assert_eq!(a.list_view().unwrap().title, first);
    }

    #[test]
    fn p_on_a_nothing_or_a_non_track_row_sends_nothing_before_collecting() {
        let mut a = App::new();
        a.last_search_id = 1;
        a.on_search_result(1, items()); // the cursor is on a track (row 0), row 1 is an album
        a.handle_key(key('j'));
        assert_eq!(a.handle_key(key('P')), None);
        assert_eq!(a.message.as_deref(), Some(ts!("tui-play-from-here-tracks")));
    }
}
