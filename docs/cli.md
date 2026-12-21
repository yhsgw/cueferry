# Command line

## Commands
```
cueferry login | logout | status        # log in (approve in the browser), log out and delete the stored tokens, show the login state
cueferry doctor                         # diagnose the settings (Client ID, file modes), cueferryd, login, the playback backend, and the Soloist expiry
cueferry tui                            # terminal UI
cueferry play [uri | --name <text> [--kind track|album|artist|playlist]] | pause | next | prev | seek <seconds> | vol <0-100> | shuffle on|off | repeat off|context|track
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
- `--json` prints results and errors as JSON on standard output.
- `--format <template>` formats `now`, `watch`, and every list (search, queue, library, playlists, artist albums, album tracks, recent). `now`/`watch`: `%t` title, `%a` artists, `%b` album, `%u` URI, `%U` web URL, `%s` status, `%d` device, `%v` volume, `%e` elapsed, `%l` length. Lists: `%i` number, `%n` name, `%a` detail, `%u` URI, `%U` web URL. `%%` is a percent sign; an unknown `%x` is printed as it is. With a format, totals and hints are not printed (one line per item, for scripts). `--json` ignores it. Example: `cueferry now --format '%t - %a'`.
- `cueferry play --name "text"` searches (one result) and plays the first match; no match exits with 76.
- Exit codes: 0 success, 1 usage error, 64 and above by kind (69 not logged in, 70 cannot reach `cueferryd`, 71 outcome unknown, 73 insufficient permission, 77 content unavailable (someone else's playlist), and so on; see `ErrorCode` in `crates/cueferry-proto`).
- Irreversible operations (deletes) need `--yes`. Creating a playlist requires an explicit public/private choice.

- A play URI can be a track, episode, album, artist, playlist, or show (`cueferry play spotify:album:...`).
