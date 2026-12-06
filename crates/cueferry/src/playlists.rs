//! The `playlist` and `library` subcommands.

use super::*;

/// When an operation needs confirmation and `--yes` is absent, do nothing and end as a usage error.
pub(crate) fn need_yes(json: bool, out: Out<'_>, err: Out<'_>, what: &str) {
    let message = t!("cmd-confirm-required", what = what);
    if json {
        // With --json, errors also go to standard output as JSON (so scripts can read them).
        let _ = writeln!(
            out,
            "{}",
            json!({"error": {"code": ErrorCode::BadRequest, "message": message}})
        );
    } else {
        let _ = writeln!(err, "{}{message}", ts!("cmd-error-prefix"));
    }
}

pub(crate) async fn playlist_cmd(
    client: &mut Client,
    cmd: PlaylistCmd,
    json: bool,
    fmt: Option<&str>,
    out: Out<'_>,
    err: Out<'_>,
) -> Result<(), ClientError> {
    match cmd {
        PlaylistCmd::List { limit, offset } => client
            .read("playlist.list", json!({"limit": limit, "offset": offset}))
            .await
            .map(|v| print_playlists(json, out, v, offset)),
        PlaylistCmd::Show {
            playlist,
            limit,
            offset,
        } => client
            .read(
                "playlist.items",
                json!({"id": playlist, "limit": limit, "offset": offset}),
            )
            .await
            .map(|v| print_entries(json, fmt, out, v)),
        PlaylistCmd::Add {
            playlist,
            uris,
            position,
        } => {
            let mut p = json!({"id": playlist, "uris": uris});
            if let Some(pos) = position {
                p["position"] = (pos - 1).into();
            }
            client
                .mutate("playlist.add", p)
                .await
                .map(|v| render(json, out, v, ts!("cmd-playlist-added")))
        }
        PlaylistCmd::Remove {
            playlist,
            uris,
            yes,
            snapshot,
        } => {
            if !yes {
                return Err(usage_error(json, out, err, ts!("cmd-playlist-remove-what")));
            }
            let mut p = json!({"id": playlist, "uris": uris});
            if let Some(sn) = snapshot {
                p["snapshot_id"] = sn.into();
            }
            client
                .mutate("playlist.remove", p)
                .await
                .map(|v| render(json, out, v, ts!("cmd-playlist-removed")))
        }
        PlaylistCmd::Move {
            playlist,
            from,
            to,
            count,
            snapshot,
        } => {
            let mut p = json!({"id": playlist, "from": from - 1, "to": to - 1, "count": count});
            if let Some(sn) = snapshot {
                p["snapshot_id"] = sn.into();
            }
            client
                .mutate("playlist.move", p)
                .await
                .map(|v| render(json, out, v, ts!("cmd-playlist-moved")))
        }
        PlaylistCmd::Delete { playlist, yes } => {
            if !yes {
                return Err(usage_error(json, out, err, ts!("cmd-playlist-delete-what")));
            }
            client
                .mutate("playlist.delete", json!({"id": playlist}))
                .await
                .map(|v| render(json, out, v, ts!("cmd-playlist-deleted")))
        }
        PlaylistCmd::Create {
            name,
            public,
            private: _,
            description,
        } => {
            let mut p = json!({"name": name, "public": public});
            if let Some(d) = description {
                p["description"] = d.into();
            }
            client.mutate("playlist.create", p).await.map(|v| {
                let vis = if v["public"].as_bool().unwrap_or(public) {
                    ts!("cmd-visibility-public")
                } else {
                    ts!("cmd-visibility-private")
                };
                let text = t!(
                    "cmd-playlist-created",
                    name = v["name"].as_str().unwrap_or(""),
                    vis = vis,
                    uri = v["uri"].as_str().unwrap_or("")
                );
                render(json, out, v, &text)
            })
        }
    }
}

/// A destructive operation without `--yes`. Do not run it; treat it as a usage error (exit code 1).
pub(crate) fn usage_error(json: bool, out: Out<'_>, err: Out<'_>, what: &str) -> ClientError {
    need_yes(json, out, err, what);
    ClientError::Usage
}

pub(crate) async fn library_cmd(
    client: &mut Client,
    cmd: LibraryCmd,
    json: bool,
    fmt: Option<&str>,
    out: Out<'_>,
    err: Out<'_>,
) -> Result<(), ClientError> {
    match cmd {
        LibraryCmd::List { limit, offset } => client
            .read("library.list", json!({"limit": limit, "offset": offset}))
            .await
            .map(|v| print_page_items(json, fmt, out, v, offset)),
        LibraryCmd::Albums { limit, offset } => client
            .read("library.albums", json!({"limit": limit, "offset": offset}))
            .await
            .map(|v| print_page_items(json, fmt, out, v, offset)),
        LibraryCmd::Artists { limit, after } => {
            let params = match after {
                // The cursor is the last artist's ID; a URI (for example from `--format %u`) is accepted too.
                Some(a) => json!({
                    "limit": limit,
                    "after": a.strip_prefix("spotify:artist:").unwrap_or(&a)
                }),
                None => json!({"limit": limit}),
            };
            client.read("library.artists", params).await.map(|v| {
                let next = v["after"].as_str().map(str::to_string);
                print_page_items(json, fmt, out, v, 0);
                if let (false, None, Some(a)) = (json, fmt, next) {
                    let _ = writeln!(out, "{}", t!("cmd-next-page", a = a));
                }
            })
        }
        LibraryCmd::Save { uris } => client
            .mutate("library.save", json!({"uris": uris}))
            .await
            .map(|_| render(json, out, json!({"ok": true}), ts!("cmd-library-saved"))),
        LibraryCmd::Remove { uris, yes } => {
            if !yes {
                return Err(usage_error(json, out, err, ts!("cmd-library-remove-what")));
            }
            client
                .mutate("library.remove", json!({"uris": uris}))
                .await
                .map(|_| render(json, out, json!({"ok": true}), ts!("cmd-library-removed")))
        }
    }
}
