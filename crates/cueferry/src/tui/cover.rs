//! The album cover in the player: which terminals can show it, and the Kitty graphics escape sequences.
//!
//! The daemon sends a small RGB image (see `cover.current`); the terminal scales it into the cells it is given.
//! Everything here is pure (strings in, strings out), so it is tested without a terminal. Writing the sequences
//! to the terminal is done by the draw loop in `tui/mod.rs`, after a frame has been drawn.

use base64::Engine as _;
use serde_json::Value;

/// The id of the one image this program places. A second image never exists at the same time.
pub const IMAGE_ID: u32 = 0x00c0_ffee;
/// The size of the cover in cells: 8 x 4 is about square in a normal cell (twice as tall as wide).
pub const COVER_COLS: u16 = 8;
pub const COVER_ROWS: u16 = 4;
/// A terminal smaller than this shows no cover (the list matters more).
pub const MIN_WIDTH: u16 = 60;
pub const MIN_HEIGHT: u16 = 18;
/// The most pixels per side the daemon sends; a reply that claims more is dropped.
const MAX_SIDE: usize = 128;
/// The most base64 characters in one escape sequence (a limit of the protocol).
const CHUNK: usize = 4096;

/// A cover ready to be placed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cover {
    /// The URL the daemon fetched it from (to tell it from the cover of another track).
    pub url: String,
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
}

impl Cover {
    /// Read the answer of `cover.current`. `None` if it is not what the daemon sends.
    pub fn from_reply(v: &Value) -> Option<Self> {
        let (w, h) = (
            v["width"].as_u64()? as usize,
            v["height"].as_u64()? as usize,
        );
        if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE {
            return None;
        }
        let rgb = base64::engine::general_purpose::STANDARD
            .decode(v["data"].as_str()?)
            .ok()?;
        if rgb.len() != w * h * 3 {
            return None;
        }
        Some(Self {
            url: v["url"].as_str()?.to_string(),
            width: w as u32,
            height: h as u32,
            rgb,
        })
    }
}

/// Whether this terminal is known to draw Kitty graphics. Inside tmux or screen the sequences do not arrive as they are,
/// so it is off there; `CUEFERRY_COVER=off` turns it off anywhere.
pub fn supports_kitty(env: &dyn Fn(&str) -> Option<String>) -> bool {
    let set = |k: &str| env(k).is_some_and(|v| !v.trim().is_empty());
    if env("CUEFERRY_COVER").is_some_and(|v| v.trim().eq_ignore_ascii_case("off")) {
        return false;
    }
    if set("TMUX") || set("STY") {
        return false;
    }
    let term = env("TERM").unwrap_or_default().to_ascii_lowercase();
    let program = env("TERM_PROGRAM").unwrap_or_default().to_ascii_lowercase();
    set("KITTY_WINDOW_ID")
        || term.contains("kitty")
        || term.contains("ghostty")
        || matches!(program.as_str(), "wezterm" | "ghostty")
}

/// The escape sequences that show `cover` in `cols` x `rows` cells at the cursor, without moving the cursor.
/// The RGB data is sent in pieces of at most 4096 base64 characters (`m=1` until the last, `m=0`).
pub fn place_sequence(cover: &Cover, cols: u16, rows: u16) -> String {
    let data = base64::engine::general_purpose::STANDARD.encode(&cover.rgb);
    let pieces: Vec<&str> = data
        .as_bytes()
        .chunks(CHUNK)
        .map(|c| std::str::from_utf8(c).unwrap_or(""))
        .collect();
    let mut out = String::new();
    for (i, piece) in pieces.iter().enumerate() {
        let more = u8::from(i + 1 < pieces.len());
        if i == 0 {
            out.push_str(&format!(
                "\x1b_Ga=T,f=24,s={},v={},i={IMAGE_ID},c={cols},r={rows},C=1,q=2,m={more};{piece}\x1b\\",
                cover.width, cover.height
            ));
        } else {
            out.push_str(&format!("\x1b_Gm={more},q=2;{piece}\x1b\\"));
        }
    }
    out
}

/// Remove the image and its placements, and free its data. (A bare delete would remove every image on screen.)
pub fn delete_sequence() -> String {
    format!("\x1b_Ga=d,d=I,i={IMAGE_ID},q=2\x1b\\")
}

/// Move to the 1-based cell `(col, row)`, run `body`, and put the cursor back where it was.
pub fn at_cell(col: u16, row: u16, body: &str) -> String {
    format!("\x1b7\x1b[{};{}H{body}\x1b8", row + 1, col + 1)
}

/// Keeps track of what the terminal is showing, so that a picture is sent only when something changed (a picture is
/// tens of kilobytes; it must not go out on every frame).
#[derive(Debug, Default)]
pub struct Painter {
    /// The cover URL and terminal size of the picture on screen.
    shown: Option<(String, (u16, u16))>,
    /// The screen was cleared or resized: a picture may be gone or left behind, so delete before placing again.
    dirty: bool,
}

impl Painter {
    /// A resize or a full clear: do not trust what is on screen.
    pub fn invalidate(&mut self) {
        self.shown = None;
        self.dirty = true;
    }

    /// The bytes to write after a frame was drawn, so that the terminal shows `want` (at the top left corner, in
    /// `COVER_COLS` x `COVER_ROWS` cells). Empty when nothing changed. The old picture is deleted before a new one is placed.
    pub fn sync(&mut self, want: Option<&Cover>, term: (u16, u16)) -> String {
        let key = want.map(|c| (c.url.clone(), term));
        if key == self.shown && !self.dirty {
            return String::new();
        }
        let mut out = String::new();
        if self.shown.is_some() || self.dirty {
            out.push_str(&delete_sequence());
        }
        if let Some(c) = want {
            out.push_str(&at_cell(0, 0, &place_sequence(c, COVER_COLS, COVER_ROWS)));
        }
        self.shown = key;
        self.dirty = false;
        out
    }

    /// The bytes to write before leaving, so that no picture stays in the terminal.
    pub fn clear(&mut self) -> String {
        let had = self.shown.take().is_some() || self.dirty;
        self.dirty = false;
        if had {
            delete_sequence()
        } else {
            String::new()
        }
    }
}

#[cfg(test)]
mod tests;
