//! `cueferry`: the CLI. It talks only to `cueferryd` (it holds no tokens).
//!
//! Output: human-readable text goes to standard output and errors to standard error. With `--json`, both results and errors
//! go to standard output as JSON. The exit code is `cueferry_proto::ErrorCode::exit_code` (0 success, 1 usage error).

mod config_check;
mod help_en;
pub mod tui;

use clap::{Parser, Subcommand, ValueEnum};
use cueferry_i18n::tr;
use cueferry_proto::ErrorCode;
use cueferry_proto::client::{Client, ClientError};
use serde_json::{Value, json};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::time::Duration;

// The doc comments on the commands below are the Japanese `--help` text (shown when the display
// language is Japanese). The English text is in `help_en.rs`.
#[derive(Parser)]
#[command(
    name = "cueferry",
    about = "Spotify の個人用 CLI(cueferryd に接続して操作する)"
)]
struct Cli {
    /// 結果とエラーを JSON で標準出力に出す。
    #[arg(long, global = true)]
    json: bool,
    /// 一覧と `now` の出力の書式(例: `%t - %a`)。`now` は %t 曲名 %a アーティスト %b アルバム %u URI %U URL %s 状態 %d 再生先 %v 音量 %e 経過 %l 長さ。一覧は %i 番号 %n 名前 %a 詳細 %u URI %U URL。`%%` は %。`--json` のときは無視する。
    #[arg(long, global = true, value_name = "FORMAT")]
    format: Option<String>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// 端末の UI を起動する。
    Tui,
    /// 状態を診断する(cueferryd、ログイン、再生バックエンド、Soloist の期限)。
    Doctor,
    /// いま再生している曲と再生先を表示する。
    Now,
    /// 状態の変化を流し続ける(`--json` で1行1件の JSON)。Ctrl-C で止める。
    Watch {
        /// この件数を出したら終了する(最初の1件は現在の状態)。
        #[arg(long, value_parser = clap::value_parser!(u32).range(1..))]
        count: Option<u32>,
    },
    /// シェルの補完スクリプトを出力する。
    Completions {
        #[arg(value_enum)]
        shell: clap_complete::Shell,
    },
    /// Spotify にログインする(ブラウザで承認)。
    Login,
    /// ログアウトして、保存済みのトークンを消す。
    Logout,
    /// ログイン状態を確認する。
    Status,
    /// 検索する。
    Search {
        query: String,
        #[arg(long, value_enum, default_value_t = Kind::Track)]
        kind: Kind,
        /// 1回の件数(最大10)。
        #[arg(long, default_value_t = 5, value_parser = clap::value_parser!(u32).range(1..=10))]
        limit: u32,
        /// 開始位置(0〜990。Spotify は offset と limit の合計を1000までに制限する)。
        #[arg(long, default_value_t = 0, value_parser = clap::value_parser!(u32).range(0..=990))]
        offset: u32,
    },
    /// 再生を始める(URI を指定すると、その曲やアルバム、プレイリストなどから)。
    Play {
        /// `spotify:track|episode|album|artist|playlist|show:...`。省略すると、再開する。
        #[arg(conflicts_with = "name")]
        uri: Option<String>,
        /// 名前で検索して、最初の一致を再生する。
        #[arg(long)]
        name: Option<String>,
        /// `--name` の種別。
        #[arg(long, value_enum, default_value_t = Kind::Track, requires = "name")]
        kind: Kind,
    },
    /// 一時停止する。
    Pause,
    /// 次の曲へ。
    Next,
    /// 前の曲へ。
    Prev,
    /// 指定の位置(秒)へ移動する。
    Seek { seconds: u64 },
    /// 音量を設定する(0〜100)。
    Vol {
        #[arg(value_parser = clap::value_parser!(u8).range(0..=100))]
        volume: u8,
    },
    /// シャッフルの切り替え。
    Shuffle {
        #[arg(value_enum)]
        mode: OnOff,
    },
    /// リピートの設定。
    Repeat {
        #[arg(value_enum)]
        mode: RepeatMode,
    },
    /// 最近再生した曲(新しい順)。
    Recent {
        #[arg(long, default_value_t = 20, value_parser = clap::value_parser!(u32).range(1..=50))]
        limit: u32,
    },
    /// アーティスト。
    Artist {
        #[command(subcommand)]
        cmd: ArtistCmd,
    },
    /// アルバム。
    Album {
        #[command(subcommand)]
        cmd: AlbumCmd,
    },
    /// 再生キュー。
    Queue {
        #[command(subcommand)]
        cmd: QueueCmd,
    },
    /// プレイリスト。
    Playlist {
        #[command(subcommand)]
        cmd: PlaylistCmd,
    },
    /// ライブラリ(保存した曲、アルバム、フォロー中のアーティスト)。
    Library {
        #[command(subcommand)]
        cmd: LibraryCmd,
    },
    /// 再生デバイス。
    Device {
        #[command(subcommand)]
        cmd: DeviceCmd,
    },
}

#[derive(Subcommand)]
enum ArtistCmd {
    /// アーティストのアルバムとシングルの一覧。
    Albums {
        /// ID か `spotify:artist:...`。
        artist: String,
        #[arg(long, default_value_t = 20, value_parser = clap::value_parser!(u32).range(1..=50))]
        limit: u32,
        #[arg(long, default_value_t = 0)]
        offset: u32,
    },
}

#[derive(Subcommand)]
enum AlbumCmd {
    /// アルバムの曲の一覧。
    Tracks {
        /// ID か `spotify:album:...`。
        album: String,
        #[arg(long, default_value_t = 20, value_parser = clap::value_parser!(u32).range(1..=50))]
        limit: u32,
        #[arg(long, default_value_t = 0)]
        offset: u32,
    },
}

#[derive(Subcommand)]
enum QueueCmd {
    /// これから再生する曲の一覧を表示する。
    Show,
    /// キューへ追加する(`spotify:track:...` か `spotify:episode:...`)。
    Add { uri: String },
}

#[derive(Subcommand)]
enum PlaylistCmd {
    /// 自分のプレイリストの一覧。
    List {
        #[arg(long, default_value_t = 20, value_parser = clap::value_parser!(u32).range(1..=50))]
        limit: u32,
        #[arg(long, default_value_t = 0)]
        offset: u32,
    },
    /// プレイリストの中身(自分が所有または共同編集するもののみ)。
    Show {
        /// ID か `spotify:playlist:...`。
        playlist: String,
        #[arg(long, default_value_t = 20, value_parser = clap::value_parser!(u32).range(1..=50))]
        limit: u32,
        #[arg(long, default_value_t = 0)]
        offset: u32,
    },
    /// 曲を追加する(1回100件まで)。
    Add {
        playlist: String,
        #[arg(required = true)]
        uris: Vec<String>,
        /// 追加する位置(1 始まり)。省略すると末尾。
        #[arg(long, value_parser = clap::value_parser!(u32).range(1..))]
        position: Option<u32>,
    },
    /// 曲を削除する。`--yes` が必要。
    Remove {
        playlist: String,
        #[arg(required = true)]
        uris: Vec<String>,
        /// 確認済みであることを示す。
        #[arg(long)]
        yes: bool,
        /// この版(snapshot_id)に対してだけ適用する。
        #[arg(long)]
        snapshot: Option<String>,
    },
    /// 曲を移動する(位置は 1 始まりで、`to` は移動後の位置)。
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
    /// プレイリストを削除する(ライブラリから外す)。`--yes` が必要。
    Delete {
        playlist: String,
        #[arg(long)]
        yes: bool,
    },
    /// プレイリストを作る。`--public` か `--private` が必要。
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
    /// 保存した曲の一覧。
    List {
        #[arg(long, default_value_t = 20, value_parser = clap::value_parser!(u32).range(1..=50))]
        limit: u32,
        #[arg(long, default_value_t = 0)]
        offset: u32,
    },
    /// 保存したアルバムの一覧。
    Albums {
        #[arg(long, default_value_t = 20, value_parser = clap::value_parser!(u32).range(1..=50))]
        limit: u32,
        #[arg(long, default_value_t = 0)]
        offset: u32,
    },
    /// フォロー中のアーティストの一覧(続きは `--after` に、表示された ID を渡す)。
    Artists {
        #[arg(long, default_value_t = 20, value_parser = clap::value_parser!(u32).range(1..=50))]
        limit: u32,
        /// 前回の最後のアーティストの ID(`spotify:artist:...` でもよい)。
        #[arg(long)]
        after: Option<String>,
    },
    /// 曲を保存する(1回40件まで)。
    Save {
        #[arg(required = true)]
        uris: Vec<String>,
    },
    /// 保存した曲を外す。`--yes` が必要。
    Remove {
        #[arg(required = true)]
        uris: Vec<String>,
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Subcommand)]
enum DeviceCmd {
    /// デバイスの一覧。
    List,
    /// 再生先を、名前で指定したデバイスへ切り替える。
    Use { name: String },
}

#[derive(Clone, Copy, ValueEnum)]
enum OnOff {
    On,
    Off,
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
    let cmd = <Cli as clap::CommandFactory>::command();
    match cueferry_i18n::lang() {
        cueferry_i18n::Lang::Ja => cmd,
        cueferry_i18n::Lang::En => help_en::apply(cmd, ""),
    }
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
    if matches!(cli.cmd, Cmd::Tui) {
        return tui::run(socket).await;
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
        Cmd::Tui | Cmd::Completions { .. } | Cmd::Now | Cmd::Watch { .. } => {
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
        Cmd::Logout => client.mutate("auth.logout", json!({})).await.map(|_| {
            render(
                json,
                out,
                json!({"ok": true}),
                tr("ログアウトしました。", "Logged out."),
            )
        }),
        Cmd::Status => client.read("auth.status", json!({})).await.map(|_| {
            render(
                json,
                out,
                json!({"logged_in": true}),
                tr("ログイン済みです。", "Logged in."),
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
                    &tr!("キューに追加しました: {uri}", "Added to the queue: {uri}"),
                )
            }),
        Cmd::Play {
            name: Some(name),
            kind,
            ..
        } => play_by_name(&mut client, &name, kind, json, out).await,
        Cmd::Play { uri, .. } => {
            let params = uri.map_or_else(|| json!({}), |u| json!({"uri": u}));
            client.mutate("playback.play", params).await.map(|_| {
                render(
                    json,
                    out,
                    json!({"ok": true}),
                    tr("再生します。", "Playing."),
                )
            })
        }
        Cmd::Pause => {
            simple(
                &mut client,
                "playback.pause",
                json!({}),
                json,
                out,
                tr("一時停止しました。", "Paused."),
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
                tr("次の曲へ移りました。", "Skipped to the next track."),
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
                tr("前の曲へ移りました。", "Went back to the previous track."),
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
                &tr!("{seconds} 秒へ移動しました。", "Seeked to {seconds} s."),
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
                &tr!("音量を {volume}% にしました。", "Volume set to {volume}%."),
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
                    tr("シャッフルをオンにしました。", "Shuffle is on.")
                } else {
                    tr("シャッフルをオフにしました。", "Shuffle is off.")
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
                &tr!(
                    "リピートを {} にしました。",
                    "Repeat set to {}.",
                    mode.as_str()
                ),
            )
            .await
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
                &tr!(
                    "再生先を {name} に切り替えました。",
                    "Switched the playback device to {name}."
                ),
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

/// Display the diagnosis. If there is a problem (not logged in, backend not connected, Soloist expired), exit code 1.
fn doctor_report(
    json: bool,
    out: Out<'_>,
    v: Value,
    settings: &cueferry_proto::config::Report,
) -> i32 {
    // `logged_in` being null means a state that cannot be checked (a network or keyring failure). Distinguish it from not logged in.
    let logged_in = v["logged_in"].as_bool();
    let backend = v["backend"]["connected"].as_bool().unwrap_or(false);
    let level = v["soloist"]["level"].as_str().unwrap_or("");
    let supervisor = v["supervisor"].as_str();
    let missing: Vec<&str> = v["missing_scopes"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let problem = logged_in != Some(true)
        || !backend
        || level == "expired"
        || supervisor == Some("expired")
        || !missing.is_empty();
    if json {
        let _ = writeln!(out, "{v}");
        return i32::from(problem);
    }
    let mark = |ok: bool| if ok { "OK  " } else { "NG  " };
    let line = |out: Out<'_>, ok: bool, text: String| {
        let _ = writeln!(out, "{}{text}", mark(ok));
    };
    line(
        out,
        true,
        tr!(
            "cueferryd: 接続できました(バージョン {}、世代 {})",
            "cueferryd: connected (version {}, generation {})",
            v["cueferryd_version"].as_str().unwrap_or("?"),
            v["generation"]
        ),
    );
    for (ok, text) in config_check::lines(settings, true) {
        line(out, ok, text);
    }
    match logged_in {
        Some(true) => line(out, true, tr("ログイン: 済み", "Login: OK").into()),
        Some(false) => line(
            out,
            false,
            tr(
                "ログイン: 未ログイン(`cueferry login` を実行してください)",
                "Login: not logged in (run `cueferry login`)",
            )
            .into(),
        ),
        None => line(
            out,
            false,
            tr!(
                "ログイン: 状態を確認できません: {}",
                "Login: cannot determine the state: {}",
                v["auth_problem"]
                    .as_str()
                    .unwrap_or(tr("原因不明", "unknown cause"))
            ),
        ),
    }
    if !missing.is_empty() {
        line(
            out,
            false,
            tr!(
                "権限: 足りないものがあります({})。`cueferry login` をやり直してください",
                "Permissions: some are missing ({}). Run `cueferry login` again",
                missing.join(", ")
            ),
        );
    }
    if backend {
        let device = v["backend"]["device_name"].as_str().unwrap_or("-");
        let inactive = if v["backend"]["is_active"].as_bool().unwrap_or(false) {
            ""
        } else {
            tr("(非アクティブ)", " (inactive)")
        };
        line(
            out,
            true,
            tr!(
                "再生バックエンド: 接続中 [{device}]{inactive}",
                "Playback backend: connected [{device}]{inactive}"
            ),
        );
    } else {
        line(
            out,
            false,
            tr(
                "再生バックエンド: 未接続(Soloist を起動してください)",
                "Playback backend: not connected (start Soloist)",
            )
            .into(),
        );
    }
    match supervisor {
        Some("running") => line(
            out,
            true,
            tr(
                "Soloist プロセス: cueferryd が管理しています(実行中)",
                "Soloist process: managed by cueferryd (running)",
            )
            .into(),
        ),
        Some("external") => line(
            out,
            true,
            tr(
                "Soloist プロセス: 別に起動された Soloist が、同じデータディレクトリを使っています(それを利用します)",
                "Soloist process: another Soloist is using the same data directory (it will be used)",
            )
            .into(),
        ),
        Some("restarting") => {
            let reason = v["supervisor_error"]
                .as_str()
                .map(|e| format!(": {e}"))
                .unwrap_or_default();
            line(
                out,
                false,
                tr!(
                    "Soloist プロセス: 落ちたため再起動を待っています{reason}",
                    "Soloist process: crashed, waiting to restart{reason}"
                ),
            );
        }
        Some("expired") => line(
            out,
            false,
            tr(
                "Soloist プロセス: ビルドが失効して終了しました(終了コード 10)。新しいビルドに更新してください",
                "Soloist process: exited because the build expired (exit code 10). Update to a new build",
            )
            .into(),
        ),
        _ => {}
    }
    match level {
        "ok" | "soon" | "expired" => {
            let days = v["soloist"]["days_remaining"].as_i64().unwrap_or(0);
            let exp = v["soloist"]["expires"].as_str().unwrap_or("?");
            match level {
                "expired" => line(
                    out,
                    false,
                    tr!(
                        "Soloist: ビルドが失効しています(期限 {exp})。新しいビルドに更新してください",
                        "Soloist: the build has expired (expired {exp}). Update to a new build"
                    ),
                ),
                "soon" => line(
                    out,
                    true,
                    tr!(
                        "Soloist: 警告: 期限まで あと {days} 日(期限 {exp})。早めに新しいビルドへ更新してください",
                        "Soloist: warning: {days} days left (expires {exp}). Update to a new build soon"
                    ),
                ),
                _ => line(
                    out,
                    true,
                    tr!(
                        "Soloist: 期限まで あと {days} 日(期限 {exp})",
                        "Soloist: {days} days left (expires {exp})"
                    ),
                ),
            }
        }
        "unknown" => {
            let _ = writeln!(
                out,
                "    {}",
                tr(
                    "Soloist: バージョンを読めませんでした(期限は不明)",
                    "Soloist: could not read the version (expiry unknown)"
                )
            );
        }
        _ => {}
    }
    i32::from(problem)
}

/// When an operation needs confirmation and `--yes` is absent, do nothing and end as a usage error.
fn need_yes(json: bool, out: Out<'_>, err: Out<'_>, what: &str) {
    let message = tr!(
        "{what}には --yes が必要です(元に戻せない操作のため)。",
        "{what} requires --yes (the operation cannot be undone)."
    );
    if json {
        // With --json, errors also go to standard output as JSON (so scripts can read them).
        let _ = writeln!(
            out,
            "{}",
            json!({"error": {"code": ErrorCode::BadRequest, "message": message}})
        );
    } else {
        let _ = writeln!(err, "{}{message}", tr("エラー: ", "Error: "));
    }
}

async fn playlist_cmd(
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
                .map(|v| render(json, out, v, tr("追加しました。", "Added.")))
        }
        PlaylistCmd::Remove {
            playlist,
            uris,
            yes,
            snapshot,
        } => {
            if !yes {
                return Err(usage_error(
                    json,
                    out,
                    err,
                    tr("プレイリストからの削除", "Removing from a playlist"),
                ));
            }
            let mut p = json!({"id": playlist, "uris": uris});
            if let Some(sn) = snapshot {
                p["snapshot_id"] = sn.into();
            }
            client
                .mutate("playlist.remove", p)
                .await
                .map(|v| render(json, out, v, tr("削除しました。", "Removed.")))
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
                .map(|v| render(json, out, v, tr("移動しました。", "Moved.")))
        }
        PlaylistCmd::Delete { playlist, yes } => {
            if !yes {
                return Err(usage_error(
                    json,
                    out,
                    err,
                    tr("プレイリストの削除", "Deleting a playlist"),
                ));
            }
            client
                .mutate("playlist.delete", json!({"id": playlist}))
                .await
                .map(|v| {
                    render(
                        json,
                        out,
                        v,
                        tr("プレイリストを削除しました。", "Playlist deleted."),
                    )
                })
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
                    tr("公開", "public")
                } else {
                    tr("非公開", "private")
                };
                let text = tr!(
                    "作成しました: {} ({vis}) {}",
                    "Created: {} ({vis}) {}",
                    v["name"].as_str().unwrap_or(""),
                    v["uri"].as_str().unwrap_or("")
                );
                render(json, out, v, &text)
            })
        }
    }
}

/// A destructive operation without `--yes`. Do not run it; treat it as a usage error (exit code 1).
fn usage_error(json: bool, out: Out<'_>, err: Out<'_>, what: &str) -> ClientError {
    need_yes(json, out, err, what);
    ClientError::Usage
}

async fn library_cmd(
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
                    let _ = writeln!(
                        out,
                        "{}",
                        tr!("続き: --after {a}", "Next page: --after {a}")
                    );
                }
            })
        }
        LibraryCmd::Save { uris } => client
            .mutate("library.save", json!({"uris": uris}))
            .await
            .map(|_| {
                render(
                    json,
                    out,
                    json!({"ok": true}),
                    tr("ライブラリに保存しました。", "Saved to your library."),
                )
            }),
        LibraryCmd::Remove { uris, yes } => {
            if !yes {
                return Err(usage_error(
                    json,
                    out,
                    err,
                    tr("ライブラリからの削除", "Removing from the library"),
                ));
            }
            client
                .mutate("library.remove", json!({"uris": uris}))
                .await
                .map(|_| {
                    render(
                        json,
                        out,
                        json!({"ok": true}),
                        tr("ライブラリから外しました。", "Removed from your library."),
                    )
                })
        }
    }
}

fn print_playlists(json: bool, out: Out<'_>, v: Value, offset: u32) {
    if json {
        let _ = writeln!(out, "{v}");
        return;
    }
    let items = v["items"].as_array().cloned().unwrap_or_default();
    if items.is_empty() {
        let _ = writeln!(out, "{}", tr("プレイリストがありません。", "No playlists."));
    }
    for (i, p) in items.iter().enumerate() {
        let vis = match p["public"].as_bool() {
            Some(true) => tr("公開", "public"),
            Some(false) => tr("非公開", "private"),
            None => tr("公開設定不明", "visibility unknown"),
        };
        let count = p["total_items"]
            .as_u64()
            .map_or("?".to_string(), |n| n.to_string());
        let _ = writeln!(
            out,
            "{}",
            tr!(
                "{}. {} ({count} 曲, {vis}{}{}) id={}",
                "{}. {} ({count} tracks, {vis}{}{}) id={}",
                offset as usize + i + 1,
                plain(p["name"].as_str().unwrap_or("?")),
                if p["collaborative"].as_bool().unwrap_or(false) {
                    tr(", 共同編集", ", collaborative")
                } else {
                    ""
                },
                // Someone else's playlist can be played but its contents cannot be fetched (a Spotify rule).
                if p["readable"].as_bool() == Some(false) {
                    tr(", 中身は読めません", ", contents not readable")
                } else {
                    ""
                },
                plain(p["id"].as_str().unwrap_or("?")),
            )
        );
    }
    let _ = writeln!(
        out,
        "{}",
        tr!(
            "全 {} 件",
            "{} in total",
            v["total"].as_u64().unwrap_or(items.len() as u64)
        )
    );
}

/// A playlist's contents. The number is the original position in the whole playlist (1-based).
fn print_entries(json: bool, fmt: Option<&str>, out: Out<'_>, v: Value) {
    if json {
        let _ = writeln!(out, "{v}");
        return;
    }
    for e in v["items"].as_array().cloned().unwrap_or_default() {
        // The number is the original position in the whole playlist (it does not drift even when items were skipped).
        print_item_line(out, fmt, e["position"].as_u64().unwrap_or(0) + 1, &e);
    }
    if fmt.is_none() {
        let _ = writeln!(
            out,
            "{}",
            tr!("全 {} 件", "{} in total", v["total"].as_u64().unwrap_or(0))
        );
    }
}

fn print_page_items(json: bool, fmt: Option<&str>, out: Out<'_>, v: Value, offset: u32) {
    if json {
        let _ = writeln!(out, "{v}");
        return;
    }
    for (i, it) in v["items"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .enumerate()
    {
        print_item_line(out, fmt, u64::from(offset) + i as u64 + 1, it);
    }
    if fmt.is_none() {
        let _ = writeln!(
            out,
            "{}",
            tr!(
                "全 {} 件(開始位置 {offset})",
                "{} in total (offset {offset})",
                v["total"].as_u64().unwrap_or(0)
            )
        );
    }
}

/// Expand `%x` placeholders. `lookup` returns the value of a placeholder; `%%` is a percent sign, and an unknown `%x` stays as it is.
fn expand(template: &str, lookup: impl Fn(char) -> Option<String>) -> String {
    let mut out = String::new();
    let mut chars = template.chars();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        match chars.next() {
            None => out.push('%'),
            Some('%') => out.push('%'),
            Some(k) => match lookup(k) {
                Some(v) => out.push_str(&plain(&v)),
                None => {
                    out.push('%');
                    out.push(k);
                }
            },
        }
    }
    out
}

/// Text from Spotify (names set by other people) for the terminal: control characters (ESC, newline, ...) become spaces,
/// so a name can neither rewrite the screen nor split a line a script reads.
fn plain(s: &str) -> String {
    if s.chars().any(char::is_control) {
        s.chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect()
    } else {
        s.to_string()
    }
}

/// `spotify:track:ID` as `https://open.spotify.com/track/ID` (an empty string for anything else).
fn web_url(uri: &str) -> String {
    let mut it = uri.split(':');
    match (it.next(), it.next(), it.next(), it.next()) {
        (
            Some("spotify"),
            Some(kind @ ("track" | "episode" | "album" | "artist" | "playlist" | "show")),
            Some(id),
            None,
        ) if !id.is_empty() && id.len() <= 40 && id.chars().all(|c| c.is_ascii_alphanumeric()) => {
            format!("https://open.spotify.com/{kind}/{id}")
        }
        _ => String::new(),
    }
}

/// `--format` for `now` and `watch`.
fn expand_state(template: &str, view: &tui::app::View, elapsed_ms: u64) -> String {
    let uri = view.track.as_ref().map_or("", |t| t.uri.as_str());
    expand(template, |k| {
        let t = view.track.as_ref();
        Some(match k {
            't' => t.map_or(String::new(), |t| t.name.clone()),
            'a' => t.map_or(String::new(), artists_text),
            'b' => t.and_then(|t| t.album.clone()).unwrap_or_default(),
            'u' => uri.to_string(),
            'U' => web_url(uri),
            's' => view.status.clone(),
            'd' => view.device_name.clone(),
            'v' => view.volume.to_string(),
            'e' => mmss(elapsed_ms),
            'l' => mmss(t.map_or(0, |t| t.duration_ms)),
            _ => return None,
        })
    })
}

/// `--format` for lists.
fn expand_item(template: &str, n: u64, it: &Value) -> String {
    let uri = it["uri"].as_str().unwrap_or("");
    expand(template, |k| {
        Some(match k {
            'i' => n.to_string(),
            'n' => it["name"].as_str().unwrap_or("").to_string(),
            'a' => it["detail"].as_str().unwrap_or("").to_string(),
            'u' => uri.to_string(),
            'U' => web_url(uri),
            _ => return None,
        })
    })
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
            message: tr!(
                "「{name}」に一致するものがありません。",
                "Nothing matches \"{name}\"."
            ),
        }));
    };
    let Some(uri) = item["uri"]
        .as_str()
        .filter(|u| !u.is_empty())
        .map(str::to_string)
    else {
        return Err(ClientError::Server(cueferry_proto::ErrorBody {
            code: ErrorCode::Internal,
            message: tr(
                "検索結果に URI がありません",
                "The search result has no URI",
            )
            .to_string(),
        }));
    };
    client
        .mutate("playback.play", json!({"uri": uri}))
        .await
        .map(|_| {
            let title = item["name"].as_str().unwrap_or("?");
            let text = match item["detail"].as_str() {
                Some(d) => tr!("再生します: {title} — {d}", "Playing: {title} — {d}"),
                None => tr!("再生します: {title}", "Playing: {title}"),
            };
            render(
                json,
                out,
                json!({"ok": true, "uri": uri, "name": title}),
                &text,
            );
        })
}

enum Observe {
    Now,
    Queue,
    /// Stop after this many lines (never, if `None`).
    Watch(Option<u32>),
}

fn unix_now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

fn mmss(ms: u64) -> String {
    let s = ms / 1000;
    format!("{}:{:02}", s / 60, s % 60)
}

/// The state with the current position added (`elapsed_ms`), for `now` and `watch`.
fn state_with_elapsed(state: &Value, now_ms: u64) -> Value {
    let view = tui::app::View::from_state(state);
    let mut v = if state.is_object() {
        state.clone()
    } else {
        json!({})
    };
    v["elapsed_ms"] = json!(view.position_at(now_ms));
    v
}

fn artists_text(t: &tui::app::Track) -> String {
    t.artists.join(", ")
}

/// One line for `watch` (and the first line of `now`): "▶ title — artists (album)".
fn track_line(view: &tui::app::View) -> String {
    let icon = match view.status.as_str() {
        "playing" => "▶",
        "paused" => "⏸",
        _ => "■",
    };
    match &view.track {
        None => format!("{icon} {}", tr("再生していません。", "Nothing is playing.")),
        Some(t) => {
            let mut s = format!("{icon} {}", plain(&t.name));
            if !t.artists.is_empty() {
                s.push_str(&format!(" — {}", plain(&artists_text(t))));
            }
            if let Some(a) = &t.album {
                s.push_str(&format!(" ({})", plain(a)));
            }
            s
        }
    }
}

/// The second line: position, device, volume, shuffle, repeat.
fn detail_line(view: &tui::app::View, elapsed_ms: u64) -> String {
    let dur = view.track.as_ref().map_or(0, |t| t.duration_ms);
    let on = tr("オン", "on");
    let off = tr("オフ", "off");
    let device = if view.device_name.is_empty() {
        "-".to_string()
    } else {
        plain(&view.device_name)
    };
    format!(
        "{} / {}  {}  {}  {} {}  {} {}",
        mmss(elapsed_ms),
        mmss(dur),
        device,
        tr!("音量 {}%", "vol {}%", view.volume),
        tr("シャッフル", "shuffle"),
        if view.shuffle { on } else { off },
        tr("リピート", "repeat"),
        view.repeat,
    )
}

/// The state as printed by `now` (`one_line` false) and `watch` (`one_line` true), and the key `watch` compares to
/// skip repeats. JSON and `--format` compare what they print; the plain text leaves the elapsed time out of the key
/// (it changes every second).
fn state_text(
    json: bool,
    fmt: Option<&str>,
    state: &Value,
    now_ms: u64,
    one_line: bool,
) -> (String, String) {
    if json {
        return (
            state_with_elapsed(state, now_ms).to_string(),
            state.to_string(),
        );
    }
    let view = tui::app::View::from_state(state);
    let elapsed = view.position_at(now_ms);
    if let Some(f) = fmt {
        let l = expand_state(f, &view, elapsed);
        return (l.clone(), l);
    }
    let track = track_line(&view);
    let key = format!("{track}{}", detail_line(&view, 0));
    let text = if one_line {
        format!("{track}  {}", detail_line(&view, elapsed))
    } else if view.track.is_some() {
        format!("{track}\n  {}", detail_line(&view, elapsed))
    } else {
        track
    };
    (text, key)
}

/// `now`, `queue show`, and `watch`: read the state through a subscription (they never change anything).
async fn observe(
    socket: &Path,
    json: bool,
    fmt: Option<&str>,
    what: Observe,
    out: Out<'_>,
    err: Out<'_>,
) -> i32 {
    use cueferry_proto::client::Subscriber;
    let mut sub = match Subscriber::connect(socket).await {
        Ok(s) => s,
        Err(e) => return fail(json, out, err, e),
    };
    match what {
        Observe::Now => {
            let (text, _) = state_text(json, fmt, sub.state(), unix_now_ms(), false);
            let _ = writeln!(out, "{text}");
            0
        }
        Observe::Queue => {
            let view = tui::app::View::from_state(sub.state());
            if json {
                let items: Vec<Value> = view
                    .queue
                    .iter()
                    .map(|t| {
                        json!({"uri": t.uri, "name": t.name, "artists": t.artists,
                               "album": t.album, "duration_ms": t.duration_ms})
                    })
                    .collect();
                let _ = writeln!(out, "{}", json!({"items": items}));
            } else if view.queue.is_empty() {
                if fmt.is_none() {
                    let _ = writeln!(out, "{}", tr("キューは空です。", "The queue is empty."));
                }
            } else {
                for (i, t) in view.queue.iter().enumerate() {
                    let artists = artists_text(t);
                    let detail = if artists.is_empty() {
                        None
                    } else {
                        Some(artists)
                    };
                    let item = json!({"name": t.name, "uri": t.uri, "detail": detail});
                    print_item_line(out, fmt, i as u64 + 1, &item);
                }
            }
            0
        }
        Observe::Watch(count) => {
            let mut printed = 0u32;
            let mut last_key: Option<String> = None;
            loop {
                let (line, key) = state_text(json, fmt, sub.state(), unix_now_ms(), true);
                if last_key.as_deref() != Some(key.as_str()) {
                    let _ = writeln!(out, "{line}");
                    let _ = out.flush();
                    last_key = Some(key);
                    printed += 1;
                    if count.is_some_and(|c| printed >= c) {
                        return 0;
                    }
                }
                if let Err(e) = sub.next_update().await {
                    let e = match e {
                        ClientError::Io(m) | ClientError::Protocol(m) => {
                            ClientError::Unavailable(m)
                        }
                        other => other,
                    };
                    return fail(json, out, err, e);
                }
            }
        }
    }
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

/// If JSON, output as is; otherwise print a sentence.
fn render(json: bool, out: Out<'_>, v: Value, text: &str) {
    if json {
        let _ = writeln!(out, "{v}");
    } else {
        let _ = writeln!(out, "{text}");
    }
}

/// Print one line, "number. name - detail  URI" (shared by search, the library, and playlist contents).
fn print_item_line(out: Out<'_>, fmt: Option<&str>, n: u64, it: &Value) {
    if let Some(f) = fmt {
        let _ = writeln!(out, "{}", expand_item(f, n, it));
        return;
    }
    let name = plain(it["name"].as_str().unwrap_or("?"));
    let uri = plain(it["uri"].as_str().unwrap_or("?"));
    match it["detail"].as_str().map(plain) {
        Some(d) => {
            let _ = writeln!(out, "{n}. {name} — {d}  {uri}");
        }
        None => {
            let _ = writeln!(out, "{n}. {name}  {uri}");
        }
    }
}

fn print_search(json: bool, fmt: Option<&str>, out: Out<'_>, v: Value, offset: u32) {
    if json {
        let _ = writeln!(out, "{v}");
        return;
    }
    let items = v["items"].as_array().cloned().unwrap_or_default();
    if items.is_empty() && fmt.is_none() {
        let _ = writeln!(out, "{}", tr("見つかりませんでした。", "No results."));
    }
    for (i, it) in items.iter().enumerate() {
        print_item_line(out, fmt, u64::from(offset) + i as u64 + 1, it);
    }
}

fn print_devices(json: bool, out: Out<'_>, v: Value) {
    if json {
        let _ = writeln!(out, "{v}");
        return;
    }
    let devices = v["devices"].as_array().cloned().unwrap_or_default();
    if devices.is_empty() {
        let _ = writeln!(out, "{}", tr("デバイスがありません。", "No devices."));
    }
    for d in devices {
        let mark = if d["is_active"].as_bool().unwrap_or(false) {
            '*'
        } else {
            ' '
        };
        let vol = match d["volume_percent"].as_u64() {
            Some(p) => format!("{p}%"),
            None => tr("音量なし", "no volume control").to_string(),
        };
        let _ = writeln!(
            out,
            "{mark} {} ({}) {vol}",
            plain(d["name"].as_str().unwrap_or("?")),
            plain(d["type"].as_str().unwrap_or("?"))
        );
    }
}

/// Show the error and return the exit code.
fn fail(json: bool, out: Out<'_>, err: Out<'_>, e: ClientError) -> i32 {
    if matches!(e, ClientError::Usage) {
        return 1; // The message has already been written to standard error.
    }
    let (code, message) = match e {
        ClientError::Server(b) => (b.code, b.message),
        ClientError::Unavailable(_) => (
            ErrorCode::Unavailable,
            tr(
                "cueferryd に接続できません。cueferryd を起動してください。",
                "Cannot connect to cueferryd. Start cueferryd.",
            )
            .to_string(),
        ),
        ClientError::OutcomeUnknown => (
            ErrorCode::OutcomeUnknown,
            tr(
                "結果が不明です。実行された可能性があるため、状態を確認してから再実行してください。",
                "The outcome is unknown. It may have been executed; check the state before retrying.",
            )
            .to_string(),
        ),
        ClientError::Io(m) | ClientError::Protocol(m) => (ErrorCode::Internal, m),
        ClientError::Usage => return 1,
    };
    if json {
        let c = serde_json::to_value(code).unwrap_or(Value::Null);
        let _ = writeln!(out, "{}", json!({"error": {"code": c, "message": message}}));
    } else {
        let _ = writeln!(err, "{}{message}", tr("エラー: ", "Error: "));
        if code == ErrorCode::Unauthenticated {
            let _ = writeln!(
                err,
                "{}",
                tr(
                    "`cueferry login` でログインしてください。",
                    "Log in with `cueferry login`."
                )
            );
        }
        if code == ErrorCode::Forbidden {
            let _ = writeln!(
                err,
                "{}",
                tr(
                    "権限(スコープ)が足りない場合は、`cueferry login` をやり直すと、必要な権限を再度承認できます。",
                    "If a permission (scope) is missing, run `cueferry login` again to approve the required permissions."
                )
            );
        }
    }
    code.exit_code()
}

/// Login: receive the URL, open the browser, and wait until it completes.
async fn login(
    client: &mut Client,
    opener: &Opener,
    json: bool,
    out: Out<'_>,
    err: Out<'_>,
) -> Result<(), ClientError> {
    let started = client.mutate("auth.login_start", json!({})).await?;
    let url = started["url"].as_str().unwrap_or_default().to_string();
    // With JSON, only the result goes to standard output, so the guidance goes to standard error.
    let note: Out<'_> = if json { err } else { out };
    let mut url_file = None;
    if opener(&url) {
        let _ = writeln!(
            note,
            "{}",
            tr(
                "ブラウザを開きました。Spotify で承認してください。",
                "Opened the browser. Approve the request on Spotify."
            )
        );
    } else {
        // To keep the Client ID off the screen, the URL is written to a file only the user can read.
        let dir = std::env::var("XDG_RUNTIME_DIR").map(std::path::PathBuf::from);
        match dir
            .map_err(|_| {
                std::io::Error::other(tr(
                    "XDG_RUNTIME_DIR が未設定です",
                    "XDG_RUNTIME_DIR is not set",
                ))
            })
            .and_then(|d| write_url_file(&d, &url))
        {
            Ok(p) => {
                url_file = Some(p.clone());
                let _ = writeln!(
                    note,
                    "{}",
                    tr(
                        "ブラウザを開けませんでした。次のファイルの URL をブラウザで開いてください:",
                        "Could not open the browser. Open the URL in this file with a browser:"
                    )
                );
                let _ = writeln!(note, "  {}", p.display());
            }
            Err(e) => {
                return Err(ClientError::Io(tr!(
                    "URL を渡せません: {e}",
                    "Cannot hand over the URL: {e}"
                )));
            }
        }
    }
    // Wait a little longer than cueferryd's listener (300 seconds).
    let deadline = tokio::time::Instant::now() + Duration::from_secs(320);
    let result = loop {
        let s = match client.read("auth.login_status", json!({})).await {
            Ok(s) => s,
            Err(e) => break Err(e),
        };
        match s["state"].as_str() {
            Some("done") => {
                render(
                    json,
                    out,
                    json!({"ok": true}),
                    tr("ログインしました。", "Logged in."),
                );
                break Ok(());
            }
            Some("failed") => {
                let m = s["error"]
                    .as_str()
                    .unwrap_or(tr("ログインに失敗しました", "Login failed"))
                    .to_string();
                break Err(ClientError::Server(cueferry_proto::ErrorBody {
                    code: ErrorCode::Unauthenticated,
                    message: m,
                }));
            }
            Some("waiting") => {}
            // For example idle: the login attempt was lost, say because cueferryd restarted.
            _ => {
                break Err(ClientError::Server(cueferry_proto::ErrorBody {
                    code: ErrorCode::Unavailable,
                    message: tr(
                        "ログインの試行が失われました(cueferryd が再起動した可能性があります)。もう一度 `cueferry login` を実行してください。",
                        "The login attempt was lost (cueferryd may have restarted). Run `cueferry login` again.",
                    )
                    .into(),
                }));
            }
        }
        if tokio::time::Instant::now() >= deadline {
            break Err(ClientError::Io(
                tr(
                    "ログインの完了を待ちきれませんでした",
                    "Timed out waiting for the login to finish",
                )
                .into(),
            ));
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    };
    // The file with the URL is deleted regardless of the result.
    if let Some(p) = url_file {
        let _ = std::fs::remove_file(p);
    }
    result
}

/// Write the authorization URL to a file only the user can read (0600). An old file is recreated (its permissions are not inherited).
pub fn write_url_file(dir: &Path, url: &str) -> std::io::Result<std::path::PathBuf> {
    let path = dir.join("cueferry-login-url");
    match std::fs::remove_file(&path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)?;
    if let Err(e) = f.write_all(url.as_bytes()) {
        // On a write failure, do not leave a half-written file.
        drop(f);
        let _ = std::fs::remove_file(&path);
        return Err(e);
    }
    Ok(path)
}
