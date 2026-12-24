# The TUI

**On this page:** what the terminal UI shows and every key it answers to, tab by tab. Start it with `cueferry tui`.

![cueferry TUI demo: the Home tab, Liked Songs with the queue beside the list, a search, and the mini view](img/demo.gif)

- [The screen](#the-screen)
- [Keys](#keys)
- [Home](#home)
- [Search](#search)
- [Queue](#queue)
- [Library](#library)
- [Opened lists, results, and playing a list](#opened-lists-results-and-playing-a-list)
- [Favorites and adding to playlists](#favorites-and-adding-to-playlists)
- [Changing a playlist](#changing-a-playlist)
- [Cover art](#cover-art)
- [Setup guide](#setup-guide)

To choose where to play, see the Devices tab in [playback.md](playback.md). To rebind keys, see [configuration.md](configuration.md).

## The screen

### The player

The player at the top has no frame. It shows:

- the title (bold, in the accent color);
- the artists and album;
- the progress bar;
- when the terminal is at least 18 rows high, where it plays (`Playing on Kitchen`, `Paused on Kitchen`, or `Device: Kitchen` when it is stopped), with the volume, shuffle and repeat, and the sleep timer while it is on.

| Terminal height | What the player shows |
|---|---|
| 18 rows or more | everything above |
| 12 to 17 rows | without the last line (where it plays, volume, shuffle, repeat, sleep timer) |
| shorter | the title and the progress bar only |

`T` changes the color (see [Color](configuration.md#color)). Set `CUEFERRY_CONTRAST=high` for a high-contrast look (no dim text, a black-on-white progress bar).

### The mini view

`M` shows only the player, in at most four rows, for a corner of the screen; `M` again goes back. `cueferry tui --mini` starts with it. A terminal of 5 rows or fewer shows it by itself.

| Rows | What it shows |
|---|---|
| 4 or more | the title and artist, the progress, the device with the volume and the sleep timer, and key hints |
| 3 | without the key hints |
| 2 | the title and the progress |
| 1 | the title and the time |

- The keys for playback, volume, seeking, shuffle, repeat, the favorite of the playing track (`f`), the sleep timer (`z`), `O` and `q` work. `q` quits, even with a list open in the full view.
- The keys that act on a row (`Enter`, `a`, `x` and so on) do nothing, because no row is shown.
- `/`, `?`, `c`, `L`, `T`, `Tab` and the tab numbers go back to the full view and work there. In a terminal of 5 rows or fewer they only say that it has to be taller.
- Messages, and the choice of `z` (`↑` / `↓`, `Enter`), take the last row for as long as they are there.
- There is no cover, and the choice of the view is not saved.

### The queue beside the list

On a terminal of 131 columns or more, the upcoming tracks are shown at the right of every tab except Queue, so you see what `a` added without leaving the list. The list keeps at least 90 columns, enough for its album column.

- `W` hides it, and shows it again. Between 100 and 130 columns it is shown only when you press `W`, and the list then leaves out its album column.
- On a very wide terminal it stays next to the list, and the rest of the screen is empty.
- It shows as many tracks as fit. To choose one, go to the [Queue tab](#queue) (`3`): the cursor and `Enter` always belong to the list.
- The choice is kept until you quit.

### Key hints

The bottom of the TUI always shows one line of key hints for what you can do here.

- Key names are in reverse video.
- The content changes by tab and while typing.
- On a narrow terminal, lower-priority hints are dropped first. On a very narrow one only the keys `q` and `?` are shown.
- The transport keys (`n`, `p`, `+`, `-`, `>`, `<`, `m`, the arrows, `s`, `r`), `z`, `f`/`F`, `c`/`C`, `M`, `W`, `L` and `T` are not in the line; `?` lists them.

### Messages

The line above the key hints shows the result of what you did. It goes away after a few seconds. An error is marked with `✗` and stays until you press a key.

## Keys

| Key | Action |
|---|---|
| `space` | play/pause |
| `n` / `p` | next / previous |
| `+` / `-` | volume (1% steps); `=` is also volume up |
| `>` / `<` | volume (5% steps) |
| `m` | mute, and back to the volume it had |
| `←` / `→` (or `h` / `l`) | seek 10 s |
| `s` | shuffle |
| `r` | repeat |
| `M` | the [mini view](#the-mini-view), and back |
| `W` | the [queue beside the list](#the-queue-beside-the-list), on or off |
| `z` | sleep timer: 15, 30, 45, 60 or 90 minutes, the end of the track, or off (see [Sleep timer](playback.md#sleep-timer)) |
| `j` / `k` | move |
| `PageUp` / `PageDown` | move 10 rows |
| `Home` / `End` or `g` / `G` | first / last |
| `Tab`, `1`–`5` | tabs |
| `/` | search (the previous term is kept for editing; `Ctrl-U` clears it) |
| `?` | menu of the keys that work now |
| `L` | language list |
| `T` | [color](configuration.md#color) |
| `O` | open the playing track on Spotify |
| `q` | back (inside an opened list) or quit |
| `Ctrl-C` | quit from anywhere |

You can hold a volume or seek key: the presses that wait for an answer are sent as one request.

`m` remembers the volume per device: it never puts the volume of one device on another.

### The `?` menu

`?` opens a launcher that lists the actions of the current tab with their keys, for screens too small to show every key hint.

- Type to filter.
- `↑` / `↓` (or `Ctrl-n` / `Ctrl-p`) select.
- `Enter` runs the action, `Esc` closes the menu.
- It runs the default key of the action, so it works the same after you rebind keys.
- It offers only the actions that work for the selected row.

## Home

`1` is the tab the TUI starts on. It shows only what you played recently: the albums of your recently played tracks, newest first, each album once (from the last 50 tracks played).

- The list is fetched once when the TUI connects to the daemon (one request), and again with `1` when it is more than a minute old.
- `Enter` plays an album. `o` opens its tracks (`Esc` comes back; in the opened album, `o` on a track opens its album again).

> [!NOTE]
> Spotify's own mixes (Daily Mix and the like), recommendations, and featured playlists are not available to apps in Development Mode, so they are not shown.

## Search

`/` starts typing. The field is at the top of the Search tab, above the kinds and the results.

- **Search runs automatically 0.4 seconds after you stop typing.** `Enter` confirms; `↑` / `↓` select results while typing.
- `←` / `→`, `Home` / `End`, `Backspace` and `Delete` edit at the caret. `Ctrl-U` clears.
- A paste goes in as one line (the search starts when you stop typing).
- `[` `]` (`Tab` while typing) switch between tracks, albums, artists, and playlists. One search finds all four, so the switch is immediate, and each keeps its own cursor and the rows you read on.
- When there is nothing to list, the tab says whether it is searching, found nothing for the term, or failed (`Enter` tries again).

## Queue

`j` / `k` select a row and `Enter` plays it.

- There is no "play this one" call in Spotify's API, so `cueferry` skips forward to it, the way the official apps do: the rows before it are skipped (and leave the queue).
- The cursor stays on its track when the queue moves up.
- Up to the first 20 rows can be chosen. On this PC, rows 11 to 20 become choosable a moment after the queue changes.
- If the queue changed since the screen was drawn, nothing is skipped and you are asked to choose again.
- If a skip fails halfway, the message says how far it got.
- It works on this PC (Soloist) and on other devices (one Web API call per skipped row).

## Library

The first rows are your own lists, and your playlists follow. `Enter` (or `o`) opens the selected one. The keys on the right of the rows open the same lists from anywhere in the tab.

| Key | Shows (in the results list) |
|---|---|
| `S` | your Liked Songs, newest first |
| `A` | your saved albums |
| `R` | your followed artists |
| `H` | your recently played tracks (a track played several times in a row is listed once) |
| `t` | your top artists (the last six months; one request each time you press it) |

In these lists, `o` opens an album or an artist. `Enter` plays an album or an artist, and on a track it plays on from there.

Playlists: `Enter` opens a playlist, and `P` plays it.

Inside an opened playlist, `Enter` plays from the selected track on, and `i` plays only that track. See [Play a whole list](#play-a-whole-list).

> [!WARNING]
> **Someone else's playlist (one you follow) cannot be read, because of a Spotify restriction.** It is marked `[play only]`, and `Enter` plays it without opening it (`cueferry playlist list` says "content unavailable").

## Opened lists, results, and playing a list

### Opened lists

A playlist, an album, an artist's albums, saved albums, your top artists, and so on open **inside the tab you opened them from** (Home, Library, or Search), over that tab's own content.

- The title is shown above the rows.
- The artist, the album and the length of the tracks line up in columns, here, in the search results, on Home and in the queue. Each column is as wide as its longest text, up to a limit (a longer one ends with `…`), and a list takes at most 120 columns, so a row is easy to read across on a wide screen. The row under the cursor is in reverse video. A list narrower than 90 columns leaves out the album, and one narrower than 60 shows `title — artist`. A row that opens ends with what it is and `›` (`Album ›`), while a track ends with its length; `o` opens it (`Enter` in the Library), and the key hints name only what the selected row can do. A column that no row has anything for is left out (the tracks of an album do not repeat its name).
- `Esc` (or `q`) closes the list, one step at a time if you opened lists inside lists, putting the cursor back.
- Each tab keeps its lists when you leave it and come back. Pressing the key of the tab you are on (`4` on Library) closes them.
- `Enter` on a track plays it and goes on with the rest of the list; `i` plays only that track. `Enter` on an album, artist, or playlist plays it.
- `a` queues a track, `o` opens an album, artist, or playlist.
- `b` on a track or an album opens the albums of its artist (the first one, if there are several). It works in the search results and on Home too.
- The track that is playing is marked with `▶` (`⏸` when paused), here, on Home and in the search results.

### Find a row

- `v` filters an opened list, or the playlists in the Library: type, and only the rows that have every word you typed (in the title, the artist or the album) stay. `Enter` keeps the filter and gives the keys back; `Esc` shows every row again, with the cursor on the same row. Opening or closing a list, or going to another tab, also ends it.
- The filter looks at the rows that were read so far (the numbers after it are the rows shown and the rows read). `↓` or `j` on the last one reads more of a long list.
- `Enter` on a filtered track still goes on with the whole list, not only with the rows shown.
- `.` moves the cursor to the track that is playing, if it is in the opened list or the search results; press it again for the next place it is in.

### Long lists

A list is read 50 rows at a time (10 for a search). When the cursor comes near the last row, the next rows are read and added below it.

- The title says how much was read (`50/120`), until all of it was. `G` goes to the last row that was read; press it again to go on.
- The playlists in the Library, and the list to add a track to (`c`, `C`), go on in the same way.
- A search ends at 1000 rows. The history and your top artists have at most 50: Spotify gives no more.

### Results

| Key | Action |
|---|---|
| `Enter` | plays: one track, or a whole album, artist, or playlist |
| `P` | plays from the selected track through the results below it |
| `a` | adds to the queue (tracks only) |
| `o` | opens a playlist, an album (its tracks), an artist (its albums), or, on a track, the album it is on; open an album from the artist's list with `o` again |

### Play a whole list

`Enter` on a track in an opened list plays from there to the end (`P` does the same). In the search results, that is `P`.

- **A playlist or an album** plays to its end, also past the rows that were read so far. With shuffle on, the selected track plays first and the rest are shuffled by Spotify.
- **Any other list** (Liked Songs, the history, the search results) plays up to 50 tracks, only from the rows that were read so far (see [Long lists](#long-lists)). Rows that are not tracks are skipped.
- **When this PC (Soloist) is the target** and Spotify does not accept the request for it, the first track plays and the rest are added to the queue in order, up to 50 tracks. Tracks already in the queue play before them, and a failure partway says how far it got.

## Favorites and adding to playlists

| Key | Action |
|---|---|
| `f` | adds or removes the **playing track** in Liked Songs (it toggles on each press; the player shows `♥` before the title if it is a favorite, `♡` if not) |
| `F` | the same for the **selected track** in a list (search results, playlist contents, queue) |
| `c` | adds the playing track to a playlist |
| `C` | adds the selected track to a playlist |

For `c` and `C`, choose the playlist from the list and press `Enter`; `Esc` cancels.

- Only playlists you own or collaborate on can be chosen.
- Only tracks are supported (not episodes or albums).
- From the CLI, use `cueferry library save|remove` and `cueferry playlist add`.

## Changing a playlist

In an opened playlist (your own, or one you collaborate on):

| Key | Action |
|---|---|
| `J` / `K` | moves the selected track down / up by one row |
| `x` | removes the selected track, after asking: `y` removes it, `Esc` cancels |

In the Library, `N` creates a playlist: type its name and press `Enter`. It is private.

- A move is shown at once and saved when the keys rest, so a run of presses is one change. While a filter is on, rows cannot be moved.
- **`x` removes every copy** of a track that is in the playlist more than once. The question says how many there are in the rows that were read so far.
- There is no undo. `C` adds a removed track again, at the end.
- If the playlist was changed elsewhere (in the Spotify app, or by someone you share it with), the row is not moved, and the list is read again.
- To rename or delete a playlist, use the Spotify app (or `cueferry playlist delete`).

## Cover art

In a terminal that draws Kitty graphics (kitty, WezTerm, Ghostty) and at least 60 columns by 18 rows, the album cover of the playing track is shown at the left of the player.

- The cover is unmodified (scaled to 8 x 4 cells, never cropped or covered), and `Spotify` is written at the end of the title row.
- `O` opens the playing track on Spotify's web player.
- The daemon fetches the image from Spotify's image CDN (`https://i.scdn.co/image/...` only, no token is sent) and keeps only the last one in memory. Nothing is written to disk.
- It is off inside tmux or screen, and `CUEFERRY_COVER=off` turns it off anywhere.
- Other terminals show no cover.

## Setup guide

When the TUI cannot reach `cueferryd`, or Soloist is not connected, the player area says what is wrong and the next step, one item at a time. It uses the same checks as `cueferry doctor`.

It can report:

- the daemon is not running
- no Client ID
- not logged in
- a login state that cannot be read
- missing permissions
- an expired or crashed Soloist
- Soloist not connected

It looks again every few seconds and goes away by itself once playback can work. Registering the app, accepting the terms and getting Soloist stay your own steps.
