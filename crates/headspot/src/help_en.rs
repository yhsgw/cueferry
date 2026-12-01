//! English `--help` text. The Japanese text is in the doc comments of the command definitions.
//! The keys are the command path (`playlist add`) and an argument (`playlist add#position`).

use clap::Command;

const TEXTS: &[(&str, &str)] = &[
    ("", "Personal Spotify CLI (talks to headspotd)"),
    (
        "#format",
        "Output format for lists and `now`, for example `%t - %a`. `now`/`watch`: %t title, %a artists, %b album, %u URI, %U URL, %s status, %d device, %v volume, %e elapsed, %l length. Lists: %i number, %n name, %a detail, %u URI, %U URL. `%%` is a percent sign. Ignored with `--json`.",
    ),
    ("#json", "Print results and errors as JSON on stdout."),
    ("tui", "Start the terminal UI."),
    (
        "doctor",
        "Diagnose the setup (headspotd, login, playback backend, Soloist expiry).",
    ),
    ("now", "Show the current track and the playback target."),
    (
        "watch",
        "Stream state changes (one JSON object per line with `--json`). Stop with Ctrl-C.",
    ),
    (
        "watch#count",
        "Exit after this many lines (the first line is the current state).",
    ),
    ("completions", "Print a shell completion script."),
    ("login", "Log in to Spotify (approve in the browser)."),
    ("logout", "Log out and delete the saved tokens."),
    ("status", "Show the login state."),
    ("search", "Search."),
    ("search#limit", "Number of results per request (max 10)."),
    (
        "search#offset",
        "Start offset (0-990; Spotify caps offset + limit at 1000).",
    ),
    (
        "play",
        "Start playback (with a URI, from that track, album, playlist, etc.).",
    ),
    (
        "play#name",
        "Search for this name and play the first match.",
    ),
    ("play#kind", "What to search for with `--name`."),
    (
        "play#uri",
        "`spotify:track|episode|album|artist|playlist|show:...`. Resumes if omitted.",
    ),
    ("pause", "Pause."),
    ("next", "Next track."),
    ("prev", "Previous track."),
    ("seek", "Seek to a position (seconds)."),
    ("vol", "Set the volume (0-100)."),
    ("shuffle", "Turn shuffle on or off."),
    ("repeat", "Set the repeat mode."),
    ("queue", "Playback queue."),
    ("recent", "Recently played tracks (newest first)."),
    ("recent#limit", "Number of tracks (max 50)."),
    ("artist", "Artists."),
    ("artist albums", "List an artist's albums and singles."),
    ("artist albums#artist", "An ID or `spotify:artist:...`."),
    (
        "artist albums#limit",
        "Number of items per request (max 50).",
    ),
    ("artist albums#offset", "Start offset."),
    ("album", "Albums."),
    ("album tracks", "List the tracks of an album."),
    ("album tracks#album", "An ID or `spotify:album:...`."),
    (
        "album tracks#limit",
        "Number of items per request (max 50).",
    ),
    ("album tracks#offset", "Start offset."),
    ("queue show", "Show the upcoming tracks."),
    (
        "queue add",
        "Add to the queue (`spotify:track:...` or `spotify:episode:...`).",
    ),
    ("playlist", "Playlists."),
    ("playlist list", "List your playlists."),
    (
        "playlist show",
        "Show a playlist's contents (only ones you own or collaborate on).",
    ),
    ("playlist show#playlist", "An ID or `spotify:playlist:...`."),
    ("playlist add", "Add tracks (up to 100 at a time)."),
    (
        "playlist add#position",
        "Position to insert at (1-based). Appends if omitted.",
    ),
    ("playlist remove", "Remove tracks. Requires `--yes`."),
    ("playlist remove#yes", "Confirm the operation."),
    (
        "playlist remove#snapshot",
        "Apply only to this version (snapshot_id).",
    ),
    (
        "playlist move",
        "Move tracks (positions are 1-based; `to` is the position after the move).",
    ),
    (
        "playlist delete",
        "Delete a playlist (removes it from your library). Requires `--yes`.",
    ),
    ("playlist delete#yes", "Confirm the operation."),
    (
        "playlist create",
        "Create a playlist. Requires `--public` or `--private`.",
    ),
    (
        "library",
        "Library (saved tracks, albums, followed artists).",
    ),
    ("library list", "List saved tracks."),
    ("library albums", "List saved albums."),
    (
        "library albums#limit",
        "Number of items per request (max 50).",
    ),
    ("library albums#offset", "Start offset."),
    (
        "library artists",
        "List followed artists (for the next page, pass the printed ID to `--after`).",
    ),
    (
        "library artists#limit",
        "Number of items per request (max 50).",
    ),
    (
        "library artists#after",
        "The ID of the last artist on the previous page.",
    ),
    ("library save", "Save tracks (up to 40 at a time)."),
    ("library remove", "Remove saved tracks. Requires `--yes`."),
    ("library remove#yes", "Confirm the operation."),
    ("device", "Playback devices."),
    ("device list", "List devices."),
    (
        "device use",
        "Switch playback to the device with the given name.",
    ),
];

fn lookup(key: &str) -> Option<&'static str> {
    TEXTS.iter().find(|(k, _)| *k == key).map(|(_, v)| *v)
}

/// Replace the command definitions' descriptions with English.
pub fn apply(mut cmd: Command, path: &str) -> Command {
    if let Some(t) = lookup(path) {
        cmd = cmd.about(t).long_about(None::<&str>);
    }
    let args: Vec<String> = cmd
        .get_arguments()
        .map(|a| a.get_id().to_string())
        .collect();
    for a in args {
        if let Some(t) = lookup(&format!("{path}#{a}")) {
            cmd = cmd.mut_arg(a, |x| x.help(t));
        }
    }
    let subs: Vec<String> = cmd
        .get_subcommands()
        .map(|c| c.get_name().to_string())
        .collect();
    for name in subs {
        let child = if path.is_empty() {
            name.clone()
        } else {
            format!("{path} {name}")
        };
        cmd = cmd.mut_subcommand(name, |sc| apply(sc, &child));
    }
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Make it possible to notice a command or argument missing from the English table (so it does not stay in Japanese).
    #[test]
    fn every_documented_item_has_english() {
        fn walk(cmd: &Command, path: &str, missing: &mut Vec<String>) {
            if cmd.get_about().is_some() && lookup(path).is_none() {
                missing.push(format!("command `{path}`"));
            }
            for a in cmd.get_arguments() {
                let id = a.get_id().as_str();
                if a.get_help().is_some()
                    && id != "help"
                    && lookup(&format!("{path}#{id}")).is_none()
                {
                    missing.push(format!("arg `{path}#{id}`"));
                }
            }
            for sc in cmd.get_subcommands() {
                if sc.get_name() == "help" {
                    continue;
                }
                let child = if path.is_empty() {
                    sc.get_name().to_string()
                } else {
                    format!("{path} {}", sc.get_name())
                };
                walk(sc, &child, missing);
            }
        }
        let cmd = <crate::Cli as clap::CommandFactory>::command();
        let mut missing = Vec::new();
        walk(&cmd, "", &mut missing);
        assert!(missing.is_empty(), "missing English text: {missing:?}");
    }
}
