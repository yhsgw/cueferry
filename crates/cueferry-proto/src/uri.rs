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

/// `spotify:album|playlist:<id>`: the contexts Spotify can start at a given row.
pub fn valid_list_uri(uri: &str) -> bool {
    valid_context_uri(uri)
        && (uri.starts_with("spotify:album:") || uri.starts_with("spotify:playlist:"))
}

/// An album cover on Spotify's image CDN: exactly `https://i.scdn.co/image/<id>` (the id is letters and digits).
/// Nothing else is ever fetched for a cover, so a URL from a track's data cannot make the daemon visit another host.
pub fn valid_cover_url(url: &str) -> bool {
    const PREFIX: &str = "https://i.scdn.co/image/";
    url.strip_prefix(PREFIX).is_some_and(|id| {
        (8..=128).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric())
    })
}

/// The page of a track on Spotify's web player, for "open in Spotify". `None` unless it is a valid track URI.
pub fn track_web_url(uri: &str) -> Option<String> {
    valid_track_uri(uri).then(|| {
        format!(
            "https://open.spotify.com/track/{}",
            &uri["spotify:track:".len()..]
        )
    })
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

    #[test]
    fn a_cover_url_is_one_image_on_the_spotify_cdn_and_nothing_else() {
        assert!(valid_cover_url(
            "https://i.scdn.co/image/ab67616d00001e02a1b2c3d4e5f60718293a4b5c"
        ));
        for bad in [
            "",
            "http://i.scdn.co/image/ab67616d00001e02",
            "https://i.scdn.co/image/",
            "https://i.scdn.co/image/short",
            "https://i.scdn.co/image/ab67616d00001e02/extra",
            "https://i.scdn.co/image/ab67616d00001e02?x=1",
            "https://i.scdn.co/image/ab67616d00001e02#f",
            "https://i.scdn.co:444/image/ab67616d00001e02",
            "https://user@i.scdn.co/image/ab67616d00001e02",
            "https://i.scdn.co.evil.com/image/ab67616d00001e02",
            "https://evil.com/https://i.scdn.co/image/ab67616d00001e02",
            "https://mosaic.scdn.co/image/ab67616d00001e02",
            "https://i.scdn.co/image/ab67616d00001e02 ",
            "https://i.scdn.co/image/ab67616d00001e02\n",
            "https://i.scdn.co/image/..%2f..%2fab67616d00001e02",
        ] {
            assert!(!valid_cover_url(bad), "{bad:?}");
        }
        assert!(!valid_cover_url(&format!(
            "https://i.scdn.co/image/{}",
            "a".repeat(129)
        )));
    }

    #[test]
    fn the_web_page_of_a_track_is_built_only_from_a_valid_track_uri() {
        assert_eq!(
            track_web_url("spotify:track:0ETFjACtuP2ADo6LFhL6HN").as_deref(),
            Some("https://open.spotify.com/track/0ETFjACtuP2ADo6LFhL6HN")
        );
        for bad in [
            "",
            "spotify:episode:abc123",
            "spotify:track:",
            "spotify:track:a b",
            "https://x/y",
        ] {
            assert_eq!(track_web_url(bad), None, "{bad:?}");
        }
    }
}
