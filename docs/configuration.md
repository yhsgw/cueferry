# Configuration

**On this page:** how to rebind the TUI keys, how to choose the color, and how the display language is chosen. Environment variables used at startup are listed in [DESIGN.md](../DESIGN.md) (section 4, "Environment variables").

- [Changing the TUI keys](#changing-the-tui-keys)
- [Color](#color)
- [Display language](#display-language)

## Changing the TUI keys

Put `action = key` lines in `~/.config/cueferry/keys.conf` (`$XDG_CONFIG_HOME/cueferry/keys.conf`).

- `#` starts a comment.
- A key is one character or `space`.
- A rebound action no longer answers to its old key. The key hints and the `?` launcher show the rebound keys in place of the old ones.

Example:

```
next = e
prev = w
play_pause = space
```

### Actions

| Action | Default key |
|---|---|
| `play_pause` | space |
| `next` | n |
| `prev` | p |
| `quit` | q |
| `search` | / |
| `queue_add` | a |
| `open` | o |
| `play_one` | i |
| `artist` | b |
| `filter` | v |
| `go_to_playing` | . |
| `move_down` | J |
| `move_up` | K |
| `remove` | x |
| `new_playlist` | N |
| `favorite` | f |
| `favorite_selected` | F |
| `playlist_add` | c |
| `playlist_add_selected` | C |
| `shuffle` | s |
| `repeat` | r |
| `sleep` | z |
| `mini` | M |
| `queue_pane` | W |
| `volume_up` | + |
| `volume_down` | - |
| `volume_up_big` | > |
| `volume_down_big` | < |
| `mute` | m |
| `seek_back` | h |
| `seek_forward` | l |
| `kind_next` | ] |
| `kind_prev` | [ |
| `language` | L |
| `color` | T |

### Keys that cannot be bound

These are fixed:

- Typing mode, `Enter`, `Tab`, `1`-`5`, `?`, `j`, `k`, `P`, `=`
- The list commands `t`, `g`, `G`, `S`, `A`, `R`, `H`, `O`
- The arrows: they keep seeking even when `seek_back` / `seek_forward` are rebound (only `h` / `l` move to the new keys)

> [!NOTE]
> A mistake (an unknown action, a key used twice) is shown in the TUI, and the default keys are used.

## Color

`T` in the TUI opens a list of colors. The screen changes as you move, `Enter` keeps the color and saves it, and `Esc` goes back.

- **Standard** is the look without a setting: cyan, with the selected row and tab in plain reverse video.
- Any other color is on the title, the progress bar, what you type, and the selected row and tab.
- The named colors are those of your terminal, so they follow its theme (orange is fixed). **Monochrome** is its text color.
- A warning stays yellow and an error red.

The choice is one word in `~/.config/cueferry/color` (`$XDG_CONFIG_HOME/cueferry/color`): `standard`, `cyan`, `green`, `blue`, `purple`, `orange` or `mono`. For a color that is not in the list, write it as `#rrggbb`; it is then in the list too, until you choose another one and restart:

```
#88c0d0
```

If the file cannot be used, the TUI says so and uses the standard colors. `CUEFERRY_CONTRAST=high` takes precedence over the color.

## Display language

The output of `cueferry`, its errors, `--help`, the TUI, and the error messages from `cueferryd` are available in English, Japanese, Korean, Spanish, German, and French. More can be added: see [CONTRIBUTING.md](../CONTRIBUTING.md).

### How the language is chosen

The language is the first one that is determined, in this order:

1. the `CUEFERRY_LANG` environment variable
2. the saved setting (`~/.config/cueferry/lang`)
3. `LC_ALL`, `LC_MESSAGES`, and `LANG`

- The value is matched against the available languages by its name and then by its language part (`ja_JP.UTF-8` and `ja-JP` both select `ja`).
- Anything else, or nothing, means English (for example `CUEFERRY_LANG=en cueferry --help`).
- A message that is not translated yet is shown in English.

### Choosing in the TUI

`L` opens a list of the languages, each by its own name, with `*` on the one in use.

- Choose with `↑` / `↓` (or `j` / `k`) and `Enter`, or press a digit `1`–`9` to choose that row at once. `Esc` (or `q`) cancels.
- The choice takes effect immediately and is saved for the next start.
- If `CUEFERRY_LANG` is set, it takes precedence, and the list says so.

### Where messages come from

- The error messages that `cueferryd` returns are produced in the language of the `cueferry` that sent the request, regardless of `cueferryd`'s own environment.
- Exceptions: the reasons a login flow fails (the browser-approval listener) and `cueferryd`'s own logs use `cueferryd`'s language.
- The approval-complete page shown in the browser is bilingual.
