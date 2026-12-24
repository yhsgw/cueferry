//! `cueferry`: the CLI. It talks only to `cueferryd` (it holds no tokens).
//!
//! Output: human-readable text goes to standard output and errors to standard error. With `--json`, both results and errors
//! go to standard output as JSON. The exit code is `cueferry_proto::ErrorCode::exit_code` (0 success, 1 usage error).

mod config_check;
pub(crate) mod diagnosis;
mod doctor;
mod help;
mod login;
mod observe;
mod output;
mod playlists;
pub mod tui;
mod view;

use doctor::*;
pub use login::write_url_file;
use login::*;
use observe::*;
use output::*;
use playlists::*;

use clap::{Parser, Subcommand, ValueEnum};
use cueferry_i18n::{t, ts};
use cueferry_proto::ErrorCode;
use cueferry_proto::client::{Client, ClientError};
use serde_json::{Value, json};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::time::Duration;

// The `--help` texts are not here: they are in the message catalogs (see `help.rs`).
#[derive(Parser)]
#[command(name = "cueferry", version)]
struct Cli {
    #[arg(long, global = true)]
    json: bool,
    #[arg(long, global = true, value_name = "FORMAT")]
    format: Option<String>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    Tui {
        #[arg(long)]
        mini: bool,
    },
    Doctor,
    Now,
    Watch {
        #[arg(long, value_parser = clap::value_parser!(u32).range(1..))]
        count: Option<u32>,
    },
    Completions {
        #[arg(value_enum)]
        shell: clap_complete::Shell,
    },
    Login,
    Logout,
    Status,
    Search {
        query: String,
        #[arg(long, value_enum, default_value_t = Kind::Track)]
        kind: Kind,
        #[arg(long, default_value_t = 5, value_parser = clap::value_parser!(u32).range(1..=10))]
        limit: u32,
        #[arg(long, default_value_t = 0, value_parser = clap::value_parser!(u32).range(0..=990))]
        offset: u32,
    },
    Play {
        #[arg(conflicts_with = "name")]
        uri: Option<String>,
        #[arg(long)]
        name: Option<String>,
        #[arg(long, value_enum, default_value_t = Kind::Track, requires = "name")]
        kind: Kind,
    },
    Pause,
    Next,
    Prev,
    Seek {
        seconds: u64,
    },
    Vol {
        #[arg(value_parser = clap::value_parser!(u8).range(0..=100))]
        volume: u8,
    },
    Shuffle {
        #[arg(value_enum)]
        mode: OnOff,
    },
    Repeat {
        #[arg(value_enum)]
        mode: RepeatMode,
    },
    Sleep {
        #[arg(value_parser = sleep_when, value_name = "MINUTES|track|off")]
        when: Option<SleepWhen>,
    },
    Recent {
        #[arg(long, default_value_t = 20, value_parser = clap::value_parser!(u32).range(1..=50))]
        limit: u32,
    },
    Artist {
        #[command(subcommand)]
        cmd: ArtistCmd,
    },
    Album {
        #[command(subcommand)]
        cmd: AlbumCmd,
    },
    Queue {
        #[command(subcommand)]
        cmd: QueueCmd,
    },
    Playlist {
        #[command(subcommand)]
        cmd: PlaylistCmd,
    },
    Library {
        #[command(subcommand)]
        cmd: LibraryCmd,
    },
    Device {
        #[command(subcommand)]
        cmd: DeviceCmd,
    },
}

#[derive(Subcommand)]
enum ArtistCmd {
    Albums {
        artist: String,
        #[arg(long, default_value_t = 10, value_parser = clap::value_parser!(u32).range(1..=10))]
        limit: u32,
        #[arg(long, default_value_t = 0)]
        offset: u32,
    },
}

#[derive(Subcommand)]
enum AlbumCmd {
    Tracks {
        album: String,
        #[arg(long, default_value_t = 20, value_parser = clap::value_parser!(u32).range(1..=50))]
        limit: u32,
        #[arg(long, default_value_t = 0)]
        offset: u32,
    },
}

#[derive(Subcommand)]
enum QueueCmd {
    Show,
    Add { uri: String },
}

#[derive(Subcommand)]
enum PlaylistCmd {
    List {
        #[arg(long, default_value_t = 20, value_parser = clap::value_parser!(u32).range(1..=50))]
        limit: u32,
        #[arg(long, default_value_t = 0)]
        offset: u32,
    },
    Show {
        playlist: String,
        #[arg(long, default_value_t = 20, value_parser = clap::value_parser!(u32).range(1..=50))]
        limit: u32,
        #[arg(long, default_value_t = 0)]
        offset: u32,
    },
    Add {
        playlist: String,
        #[arg(required = true)]
        uris: Vec<String>,
        #[arg(long, value_parser = clap::value_parser!(u32).range(1..))]
        position: Option<u32>,
    },
    Remove {
        playlist: String,
        #[arg(required = true)]
        uris: Vec<String>,
        #[arg(long)]
        yes: bool,
        #[arg(long)]
        snapshot: Option<String>,
    },
    Move {
        playlist: String,
        #[arg(value_parser = clap::value_parser!(u32).range(1..))]
        from: u32,
        #[arg(value_parser = clap::value_parser!(u32).range(1..))]
        to: u32,
        #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u32).range(1..))]
        count: u32,
        #[arg(long)]
        snapshot: Option<String>,
    },
    Delete {
        playlist: String,
        #[arg(long)]
        yes: bool,
    },
    #[command(group = clap::ArgGroup::new("visibility").required(true).multiple(false).args(["public", "private"]))]
    Create {
        name: String,
        #[arg(long)]
        public: bool,
        #[arg(long)]
        private: bool,
        #[arg(long)]
        description: Option<String>,
    },
}

#[derive(Subcommand)]
enum LibraryCmd {
    List {
        #[arg(long, default_value_t = 20, value_parser = clap::value_parser!(u32).range(1..=50))]
        limit: u32,
        #[arg(long, default_value_t = 0)]
        offset: u32,
    },
    Albums {
        #[arg(long, default_value_t = 20, value_parser = clap::value_parser!(u32).range(1..=50))]
        limit: u32,
        #[arg(long, default_value_t = 0)]
        offset: u32,
    },
    Artists {
        #[arg(long, default_value_t = 20, value_parser = clap::value_parser!(u32).range(1..=50))]
        limit: u32,
        #[arg(long)]
        after: Option<String>,
    },
    Save {
        #[arg(required = true)]
        uris: Vec<String>,
    },
    Remove {
        #[arg(required = true)]
        uris: Vec<String>,
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Subcommand)]
enum DeviceCmd {
    List,
    Use { name: String },
}

#[derive(Clone, Copy, ValueEnum)]
enum OnOff {
    On,
    Off,
}

/// The argument of `sleep`.
#[derive(Clone, Copy)]
enum SleepWhen {
    Minutes(u32),
    Track,
    Off,
}

fn sleep_when(s: &str) -> Result<SleepWhen, String> {
    match s {
        "track" => Ok(SleepWhen::Track),
        "off" => Ok(SleepWhen::Off),
        _ => s
            .parse()
            .ok()
            .filter(|n| (1..=cueferry_proto::SLEEP_MAX_MINUTES).contains(n))
            .map(SleepWhen::Minutes)
            .ok_or_else(|| t!("cmd-sleep-invalid", max = cueferry_proto::SLEEP_MAX_MINUTES)),
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum RepeatMode {
    Off,
    Context,
    Track,
}

impl RepeatMode {
    fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Context => "context",
            Self::Track => "track",
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum Kind {
    Track,
    Album,
    Artist,
    Playlist,
}

impl Kind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Track => "track",
            Self::Album => "album",
            Self::Artist => "artist",
            Self::Playlist => "playlist",
        }
    }
}

/// The command definition for the display language (including the `--help` descriptions).
fn localized_command() -> clap::Command {
    help::apply(<Cli as clap::CommandFactory>::command(), "")
}

type Out<'a> = &'a mut (dyn Write + Send);

/// A function that opens the browser. True if it opened.
pub type Opener = Box<dyn Fn(&str) -> bool + Send + Sync>;

/// Run. The return value is the exit code.
pub async fn run(
    args: Vec<String>,
    socket: &Path,
    opener: Opener,
    out: Out<'_>,
    err: Out<'_>,
) -> i32 {
    run_with_env(
        args,
        socket,
        &cueferry_proto::config::process_env,
        opener,
        out,
        err,
    )
    .await
}

/// `run` with an explicit environment (the settings that `doctor` looks at come from `env`).
pub async fn run_with_env(
    args: Vec<String>,
    socket: &Path,
    env: cueferry_proto::config::Get<'_>,
    opener: Opener,
    out: Out<'_>,
    err: Out<'_>,
) -> i32 {
    let cli = match localized_command()
        .try_get_matches_from(args)
        .and_then(|m| <Cli as clap::FromArgMatches>::from_arg_matches(&m))
    {
        Ok(c) => c,
        Err(e) => {
            if e.use_stderr() {
                let _ = write!(err, "{e}");
                return 1;
            }
            let _ = write!(out, "{e}");
            return 0;
        }
    };
    if let Cmd::Tui { mini } = cli.cmd {
        return tui::run(socket, mini).await;
    }
    if let Cmd::Completions { shell } = cli.cmd {
        let mut cmd = localized_command();
        // The output goes to `out` (so it is not written straight to standard output, which lets tests use it).
        clap_complete::generate(shell, &mut cmd, "cueferry", out);
        return 0;
    }
    let json = cli.json;
    let fmt = cli.format.clone();
    let fmt = fmt.as_deref();
    match &cli.cmd {
        Cmd::Now => return observe(socket, json, fmt, Observe::Now, out, err).await,
        Cmd::Watch { count } => {
            return observe(socket, json, fmt, Observe::Watch(*count), out, err).await;
        }
        Cmd::Queue {
            cmd: QueueCmd::Show,
        } => return observe(socket, json, fmt, Observe::Queue, out, err).await,
        _ => {}
    }
    let mut client = Client::new(socket.to_path_buf());
    let result = match cli.cmd {
        Cmd::Tui { .. } | Cmd::Completions { .. } | Cmd::Now | Cmd::Watch { .. } => {
            unreachable!("handled above")
        }
        Cmd::Queue {
            cmd: QueueCmd::Show,
        } => unreachable!("handled above"),
        Cmd::Doctor => {
            let settings = cueferry_proto::config::inspect_with(env);
            return match client.read("system.status", json!({})).await {
                Ok(mut v) => {
                    if json {
                        v["config"] = config_check::json(&settings);
                    }
                    doctor_report(json, out, v, &settings)
                }
                Err(e) => {
                    // Without cueferryd, the settings are the likeliest reason: show them before the error.
                    if !json {
                        for (ok, text) in config_check::lines(&settings, false) {
                            let _ = writeln!(out, "{}{text}", if ok { "OK  " } else { "NG  " });
                        }
                    }
                    fail(json, out, err, e)
                }
            };
        }
        Cmd::Login => login(&mut client, &opener, json, out, err).await,
        Cmd::Logout => client
            .mutate("auth.logout", json!({}))
            .await
            .map(|_| render(json, out, json!({"ok": true}), ts!("cmd-logout-done"))),
        Cmd::Status => client.read("auth.status", json!({})).await.map(|_| {
            render(
                json,
                out,
                json!({"logged_in": true}),
                ts!("cmd-login-already"),
            )
        }),
        Cmd::Search {
            query,
            kind,
            limit,
            offset,
        } => client
            .read(
                "search",
                json!({"q": query, "kind": kind.as_str(), "limit": limit, "offset": offset}),
            )
            .await
            .map(|v| print_search(json, fmt, out, v, offset)),
        Cmd::Recent { limit } => client
            .read("history.recent", json!({"limit": limit}))
            .await
            .map(|v| print_search(json, fmt, out, v, 0)),
        Cmd::Artist {
            cmd:
                ArtistCmd::Albums {
                    artist,
                    limit,
                    offset,
                },
        } => client
            .read(
                "artist.albums",
                json!({"id": artist, "limit": limit, "offset": offset}),
            )
            .await
            .map(|v| print_page_items(json, fmt, out, v, offset)),
        Cmd::Album {
            cmd:
                AlbumCmd::Tracks {
                    album,
                    limit,
                    offset,
                },
        } => client
            .read(
                "album.tracks",
                json!({"id": album, "limit": limit, "offset": offset}),
            )
            .await
            .map(|v| print_page_items(json, fmt, out, v, offset)),
        Cmd::Queue {
            cmd: QueueCmd::Add { uri },
        } => client
            .mutate("queue.add", json!({"uri": uri}))
            .await
            .map(|_| {
                render(
                    json,
                    out,
                    json!({"ok": true, "uri": uri}),
                    &t!("cmd-queue-added", uri = uri),
                )
            }),
        Cmd::Play {
            name: Some(name),
            kind,
            ..
        } => play_by_name(&mut client, &name, kind, json, out).await,
        Cmd::Play { uri, .. } => {
            let params = uri.map_or_else(|| json!({}), |u| json!({"uri": u}));
            client
                .mutate("playback.play", params)
                .await
                .map(|_| render(json, out, json!({"ok": true}), ts!("cmd-playing")))
        }
        Cmd::Pause => {
            simple(
                &mut client,
                "playback.pause",
                json!({}),
                json,
                out,
                ts!("cmd-paused"),
            )
            .await
        }
        Cmd::Next => {
            simple(
                &mut client,
                "playback.next",
                json!({}),
                json,
                out,
                ts!("cmd-next-done"),
            )
            .await
        }
        Cmd::Prev => {
            simple(
                &mut client,
                "playback.prev",
                json!({}),
                json,
                out,
                ts!("cmd-prev-done"),
            )
            .await
        }
        Cmd::Seek { seconds } => {
            simple(
                &mut client,
                "playback.seek",
                json!({"position_ms": seconds.saturating_mul(1000)}),
                json,
                out,
                &t!("cmd-seek-done", seconds = seconds),
            )
            .await
        }
        Cmd::Vol { volume } => {
            simple(
                &mut client,
                "playback.volume",
                json!({"volume": volume}),
                json,
                out,
                &t!("cmd-volume-done", volume = volume),
            )
            .await
        }
        Cmd::Shuffle { mode } => {
            let on = matches!(mode, OnOff::On);
            simple(
                &mut client,
                "playback.shuffle",
                json!({"enabled": on}),
                json,
                out,
                if on {
                    ts!("cmd-shuffle-on")
                } else {
                    ts!("cmd-shuffle-off")
                },
            )
            .await
        }
        Cmd::Repeat { mode } => {
            simple(
                &mut client,
                "playback.repeat",
                json!({"mode": mode.as_str()}),
                json,
                out,
                &t!("cmd-repeat-done", mode = mode.as_str()),
            )
            .await
        }
        Cmd::Sleep { when } => {
            let r = match when {
                None => client.read("sleep.get", json!({})).await,
                Some(SleepWhen::Off) => client.mutate("sleep.clear", json!({})).await,
                Some(SleepWhen::Track) => client.mutate("sleep.set", json!({"track": true})).await,
                Some(SleepWhen::Minutes(n)) => {
                    client.mutate("sleep.set", json!({"minutes": n})).await
                }
            };
            r.map(|v| {
                let text = match view::Sleep::from_json(&v["sleep"]) {
                    Some(view::Sleep::At(until)) => t!(
                        "cmd-sleep-minutes",
                        minutes = view::minutes_left(until, unix_now_ms())
                    ),
                    Some(view::Sleep::TrackEnd) => ts!("cmd-sleep-track").into(),
                    None => ts!("cmd-sleep-off").into(),
                };
                render(json, out, v, &text);
            })
        }
        Cmd::Playlist { cmd } => playlist_cmd(&mut client, cmd, json, fmt, out, err).await,
        Cmd::Library { cmd } => library_cmd(&mut client, cmd, json, fmt, out, err).await,
        Cmd::Device {
            cmd: DeviceCmd::Use { name },
        } => {
            simple(
                &mut client,
                "device.use",
                json!({"name": name}),
                json,
                out,
                &t!("cmd-device-switched", name = name),
            )
            .await
        }
        Cmd::Device {
            cmd: DeviceCmd::List,
        } => client
            .read("device.list", json!({}))
            .await
            .map(|v| print_devices(json, out, v)),
    };
    match result {
        Ok(()) => 0,
        Err(e) => fail(json, out, err, e),
    }
}

/// Search for `name` and play the first match.
async fn play_by_name(
    client: &mut Client,
    name: &str,
    kind: Kind,
    json: bool,
    out: Out<'_>,
) -> Result<(), ClientError> {
    let found = client
        .read(
            "search",
            json!({"q": name, "kind": kind.as_str(), "limit": 1, "offset": 0}),
        )
        .await?;
    let Some(item) = found["items"].as_array().and_then(|a| a.first()).cloned() else {
        return Err(ClientError::Server(cueferry_proto::ErrorBody {
            code: ErrorCode::NotFound,
            message: t!("cmd-search-nothing-matches", name = name),
        }));
    };
    let Some(uri) = item["uri"]
        .as_str()
        .filter(|u| !u.is_empty())
        .map(str::to_string)
    else {
        return Err(ClientError::Server(cueferry_proto::ErrorBody {
            code: ErrorCode::Internal,
            message: ts!("cmd-search-no-uri").to_string(),
        }));
    };
    client
        .mutate("playback.play", json!({"uri": uri}))
        .await
        .map(|_| {
            let title = item["name"].as_str().unwrap_or("?");
            let text = match item["detail"].as_str() {
                Some(d) => t!("cmd-playing-detail", title = title, detail = d),
                None => t!("cmd-playing-title", title = title),
            };
            render(
                json,
                out,
                json!({"ok": true, "uri": uri, "name": title}),
                &text,
            );
        })
}

/// Send one mutating operation and show the success.
async fn simple(
    client: &mut Client,
    method: &str,
    params: Value,
    json: bool,
    out: Out<'_>,
    text: &str,
) -> Result<(), ClientError> {
    client
        .mutate(method, params)
        .await
        .map(|_| render(json, out, json!({"ok": true}), text))
}
