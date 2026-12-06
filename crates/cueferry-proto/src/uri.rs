//! What a Spotify URI has to look like for an IPC request to carry it. `cueferryd` checks every URI it is given with
//! these, `cueferry-core` checks the ones it sends to Spotify with them, and the TUI uses them to decide which rows
//! it can offer an action for, so a row the TUI offers is never refused by the daemon.

fn plain_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 32 && id.chars().all(|c| c.is_ascii_alphanumeric())
}

/// `spotify:track:<id>` or `spotify:episode:<id>`: something that can be played or put in a queue.
pub fn valid_playable_uri(uri: &str) -> bool {
    let mut it = uri.split(':');
    matches!(
        (it.next(), it.next(), it.next(), it.next()),
        (Some("spotify"), Some("track" | "episode"), Some(id), None) if plain_id(id)
    )
}

/// `spotify:track:<id>`: what can be saved to the library or added to a playlist.
pub fn valid_track_uri(uri: &str) -> bool {
    valid_playable_uri(uri) && uri.starts_with("spotify:track:")
}

/// `spotify:album|artist|playlist|show:<id>`: playback can start from it (tracks and episodes are not included).
pub fn valid_context_uri(uri: &str) -> bool {
    let mut it = uri.split(':');
    matches!(
        (it.next(), it.next(), it.next(), it.next()),
        (Some("spotify"), Some("album" | "artist" | "playlist" | "show"), Some(id), None) if plain_id(id)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "0ETFjACtuP2ADo6LFhL6HN";

    #[test]
    fn playable_uris_are_tracks_and_episodes_with_a_plain_id() {
        for ok in [
            format!("spotify:track:{ID}"),
            "spotify:episode:abc123".to_string(),
            format!("spotify:track:{}", "a".repeat(32)),
        ] {
            assert!(valid_playable_uri(&ok), "{ok}");
        }
        for bad in [
            "",
            "spotify:track:",
            "spotify:track:a b",
            "spotify:track:a:b",
            "spotify:track:../x",
            "spotify:album:abc",
            "https://open.spotify.com/track/x",
            &format!("spotify:track:{}", "a".repeat(33)),
        ] {
            assert!(!valid_playable_uri(bad), "{bad:?}");
        }
    }

    #[test]
    fn a_track_uri_is_a_playable_one_that_is_not_an_episode() {
        assert!(valid_track_uri(&format!("spotify:track:{ID}")));
        assert!(!valid_track_uri("spotify:episode:abc123"));
        assert!(!valid_track_uri("spotify:track:"));
    }

    #[test]
    fn context_uris_are_albums_artists_playlists_and_shows_only() {
        for ok in [
            "spotify:album:0ETFjACtuP2ADo6LFhL6HN",
            "spotify:artist:3WrFJ7ztbogyGnTHbHJFl2",
            "spotify:playlist:37i9dQZF1DXcBWIGoYBM5M",
            "spotify:show:abc123",
        ] {
            assert!(valid_context_uri(ok), "{ok}");
        }
        for bad in [
            "",
            "spotify:track:abc",
            "spotify:album:",
            "spotify:album:a:b",
            "spotify:album:a b",
            "spotify:user:x:playlist:y",
            "https://open.spotify.com/album/x",
            "spotify:album:../x",
        ] {
            assert!(!valid_context_uri(bad), "{bad:?}");
        }
    }
}
