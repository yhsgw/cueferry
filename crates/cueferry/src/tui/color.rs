//! The color of the TUI: the standard look, one of a few colors, or one the user wrote in `~/.config/cueferry/color`.

use cueferry_i18n::ts;
use ratatui::style::Color;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Scheme {
    /// Cyan, with the selected row and tab in plain reverse video.
    #[default]
    Standard,
    Cyan,
    Green,
    Blue,
    Purple,
    Orange,
    /// The terminal's own text color.
    Mono,
    /// A color that is not in the list (`#rrggbb`).
    Custom(u8, u8, u8),
}

impl Scheme {
    /// Yellow and red are not here: they mean a warning and an error.
    pub const ALL: [Scheme; 7] = [
        Scheme::Standard,
        Scheme::Cyan,
        Scheme::Green,
        Scheme::Blue,
        Scheme::Purple,
        Scheme::Orange,
        Scheme::Mono,
    ];

    /// The color of the title, the progress bar and what is typed. The named ones are the terminal's, so that they go
    /// with its theme.
    pub fn accent(self) -> Color {
        match self {
            Scheme::Standard | Scheme::Cyan => Color::Cyan,
            Scheme::Green => Color::Green,
            Scheme::Blue => Color::Blue,
            Scheme::Purple => Color::Magenta,
            Scheme::Orange => Color::Rgb(255, 150, 60),
            Scheme::Mono => Color::Reset,
            Scheme::Custom(r, g, b) => Color::Rgb(r, g, b),
        }
    }

    /// The word in the settings file.
    pub fn word(self) -> String {
        match self {
            Scheme::Standard => "standard".into(),
            Scheme::Cyan => "cyan".into(),
            Scheme::Green => "green".into(),
            Scheme::Blue => "blue".into(),
            Scheme::Purple => "purple".into(),
            Scheme::Orange => "orange".into(),
            Scheme::Mono => "mono".into(),
            Scheme::Custom(r, g, b) => format!("#{r:02x}{g:02x}{b:02x}"),
        }
    }

    pub fn label(self) -> String {
        match self {
            Scheme::Standard => ts!("tui-color-standard").into(),
            Scheme::Cyan => ts!("tui-color-cyan").into(),
            Scheme::Green => ts!("tui-color-green").into(),
            Scheme::Blue => ts!("tui-color-blue").into(),
            Scheme::Purple => ts!("tui-color-purple").into(),
            Scheme::Orange => ts!("tui-color-orange").into(),
            Scheme::Mono => ts!("tui-color-mono").into(),
            Scheme::Custom(..) => self.word(),
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim().to_ascii_lowercase();
        if let Some(hex) = text.strip_prefix('#') {
            if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            let [_, r, g, b] = u32::from_str_radix(hex, 16).ok()?.to_be_bytes();
            return Some(Scheme::Custom(r, g, b));
        }
        Self::ALL.into_iter().find(|s| s.word() == text)
    }
}

/// The settings file, next to the language setting.
fn path() -> Option<PathBuf> {
    cueferry_i18n::config_path().map(|p| p.with_file_name("color"))
}

/// The saved color, or the standard one if nothing is saved. `Err`: what is there and cannot be used.
pub fn load() -> Result<Scheme, String> {
    path().map_or(Ok(Scheme::Standard), |p| load_from(&p))
}

fn load_from(path: &Path) -> Result<Scheme, String> {
    match std::fs::read_to_string(path) {
        Ok(text) if text.trim().is_empty() => Ok(Scheme::Standard),
        Ok(text) => Scheme::parse(&text).ok_or_else(|| {
            let line = text.trim().lines().next().unwrap_or_default();
            line.chars().filter(|c| !c.is_control()).take(20).collect()
        }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Scheme::Standard),
        Err(e) => Err(e.to_string()),
    }
}

pub fn save(scheme: Scheme) -> std::io::Result<()> {
    let path =
        path().ok_or_else(|| std::io::Error::other("neither XDG_CONFIG_HOME nor HOME is set"))?;
    cueferry_i18n::write_setting(&path, &scheme.word())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_color_is_read_back_as_it_was_written() {
        let custom = Scheme::Custom(0x88, 0xc0, 0x0d);
        assert_eq!(custom.word(), "#88c00d");
        for s in Scheme::ALL.into_iter().chain([custom]) {
            assert_eq!(Scheme::parse(&format!(" {}\n", s.word())), Some(s));
        }
        assert_eq!(Scheme::parse("#88C00D"), Some(custom));
        for bad in ["", "#88c0", "#88c0dg", "#+8c0d0", "88c0d0", "teal", "#日本"] {
            assert_eq!(Scheme::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_missing_or_empty_file_is_the_standard_and_a_bad_one_is_told() {
        let dir = std::env::temp_dir().join(format!("cueferry-color-{}", std::process::id()));
        let path = dir.join("color");
        assert_eq!(load_from(&path), Ok(Scheme::Standard));
        cueferry_i18n::write_setting(&path, "green").unwrap();
        assert_eq!(load_from(&path), Ok(Scheme::Green));
        std::fs::write(&path, "\n").unwrap();
        assert_eq!(load_from(&path), Ok(Scheme::Standard));
        std::fs::write(&path, "te\x1bal\nmore\n").unwrap();
        assert_eq!(load_from(&path), Err("teal".into()));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
