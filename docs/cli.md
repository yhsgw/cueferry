# Command line

**On this page:** every `cueferry` command, the `--json` and `--format` output options, and the exit codes.

- [Commands](#commands)
- [Output options](#output-options)
- [Playing something](#playing-something)
- [Exit codes](#exit-codes)
- [Safety rules](#safety-rules)

## Commands

```
cueferry login | logout | status        # log in (approve in the browser), log out and delete the stored tokens, show the login state
cueferry doctor                         # diagnose the settings (Client ID, file modes), cueferryd, login, the playback backend, and the Soloist expiry
cueferry tui [--mini]                   # terminal UI (--mini: only the player, in at most four rows)
cueferry play [uri | --name <text> [--kind track|album|artist|playlist]] | pause | next | prev | seek <seconds> | vol <0-100> | shuffle on|off | repeat off|context|track
cueferry sleep [<minutes> | track | off]  # pause after some minutes (1-1440) or at the end of the track; alone, show the timer
cueferry search <terms> [--kind track|album|artist|playlist] [--limit 1-10] [--offset N]
cueferry queue add <uri>                # while this PC is playing, a track goes to Soloist directly (no Web API request)
cueferry device list | use <name>
cueferry now                            # the current track, position, device, volume (--json adds elapsed_ms)
cueferry queue show                     # the upcoming tracks (this PC or another device)
cueferry watch [--count N]              # stream state changes; with --json, one JSON object per line
cueferry playlist list | show <id> | add <id> <uri>... | move <id> <from> <to>
cueferry playlist remove <id> <uri>... --yes | delete <id> --yes | create <name> --public|--private
cueferry library list | albums | artists [--after <id>] | save <uri>... | remove <uri>... --yes
cueferry artist albums <id|uri> | album tracks <id|uri>   # browse; play with `cueferry play <uri>`
cueferry recent [--limit N]             # recently played tracks
cueferry completions bash|zsh|fish      # shell completion scripts
```

## Output options

### `--json`

Prints results and errors as JSON on standard output.

### `--format <template>`

Formats `now`, `watch`, and every list (search, queue, library, playlists, artist albums, album tracks, recent).

For `now` and `watch`:

| Code | Meaning |
|---|---|
| `%t` | title |
| `%a` | artists |
| `%b` | album |
| `%u` | URI |
| `%U` | web URL |
| `%s` | status |
| `%d` | device |
| `%v` | volume |
| `%e` | elapsed |
| `%l` | length |

For lists:

| Code | Meaning |
|---|---|
| `%i` | number |
| `%n` | name |
| `%a` | detail |
| `%u` | URI |
| `%U` | web URL |

- `%%` is a percent sign. An unknown `%x` is printed as it is.
- With a format, totals and hints are not printed: one line per item, for scripts.
- `--json` ignores `--format`.

Example:

```
cueferry now --format '%t - %a'
```

## Playing something

- `cueferry play --name "text"` searches (one result) and plays the first match. If nothing matches, it exits with 76.
- A play URI can be a track, episode, album, artist, playlist, or show (`cueferry play spotify:album:...`).

## Exit codes

| Code | Meaning |
|---|---|
| 0 | success |
| 1 | usage error |
| 64 and above | by kind (see below) |
| 69 | not logged in |
| 70 | cannot reach `cueferryd` |
| 71 | outcome unknown |
| 73 | insufficient permission |
| 76 | no match for `play --name` |
| 77 | content unavailable (someone else's playlist) |

The codes from 64 up are by kind, and there are more than the ones listed here: see `ErrorCode` in `crates/cueferry-proto`.

## Safety rules

> [!IMPORTANT]
> Irreversible operations (deletes) need `--yes`. Creating a playlist requires an explicit public/private choice.
