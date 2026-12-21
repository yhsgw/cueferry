# Playback targets, quality and media keys

## Choosing where to play and other devices
- Choosing where to play (speaker): list with `cueferry device list`, switch with `cueferry device use <name>`. In the TUI, open the "Devices" tab with `5` (or `Tab`) and press `Enter`; `*` marks the current target. Like the official app, if music is playing it keeps playing on the new device (the old one stops); if paused, it stays paused.
  - When a device **other than this PC (Soloist)** (a smart speaker, a phone, and so on) is active, `cueferry`'s play/pause, next/previous, seek, volume, shuffle, repeat, and play-a-track also act on that device (through Spotify's Web API). The player also shows that device's state.
  - The state of other devices is fetched only while the TUI or `cueferry watch` is running (about every 3 seconds while another device is the target, every 15 seconds while this PC is the target, which also reacts at once when another device takes over) and right after an operation or a switch, to avoid using up the Web API quota. MPRIS does no periodic fetching.
  - The queue of another device is shown too (fetched with `GET /me/player/queue` only when the track changes or right after an operation, to save the quota). The target device must have Spotify running (it must appear in the device list).

## Audio quality (lossless)
- Soloist supports lossless (up to 24-bit/44.1 kHz, Premium), according to its official README.
- **`cueferry` cannot choose the audio quality.** Neither Soloist's WebSocket API (as listed in the official reference) nor its command-line options have a quality setting, and the Web API has no way to change a playback device's quality. There is also no field that shows the quality being streamed (a feature request exists).
- Users report that the setting is in the Connect device menu of another Spotify app (phone or desktop): "if you do not select Lossless, it falls back to 160". This is not confirmed as an official procedure, and some report that Android does not show the setting. If it does not work, wait for a future Soloist update.
- There is currently no way to verify that the audio actually arrives as lossless.

## Media keys (MPRIS)
`cueferryd` exposes `org.mpris.MediaPlayer2.cueferry` on the D-Bus session bus. Media keys and the desktop's media controls (play/pause, next/previous, seek, volume, shuffle, repeat) can control `cueferryd`.
- The official desktop client also appears as a separate MPRIS player. Which one the keys control depends on the desktop environment (usually the one that played last).
- `cueferryd` keeps running even if it cannot connect to the bus (it logs the reason at startup). To disable MPRIS, start it with `CUEFERRY_MPRIS=0`.
- To check: `busctl --user get-property org.mpris.MediaPlayer2.cueferry /org/mpris/MediaPlayer2 org.mpris.MediaPlayer2.Player PlaybackStatus`

## Media keys (macOS)
On macOS, `cueferryd` shows the current track in the system's Now Playing display (Control Center) and takes the media keys (play/pause, next, previous) while this Mac's Soloist is the playback target.
- When another device is the target, nothing is shown and the keys do nothing: they are never sent to another device. No extra Web API requests are made for it.
- The artwork is not shown.
- To turn it off, run `scripts/install.sh --service --no-now-playing --restart` (`--now-playing` turns it on again); the choice is kept on a reinstall. By hand, set `CUEFERRY_NOW_PLAYING=0` in the plist.
