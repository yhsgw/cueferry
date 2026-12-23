# Playback targets, quality and media keys

**On this page:** how to choose where music plays (this PC or another device), what cueferry can and cannot do about audio quality, and how media keys work on Linux and macOS.

- [Choosing where to play](#choosing-where-to-play)
- [Other devices](#other-devices)
- [Audio quality (lossless)](#audio-quality-lossless)
- [Media keys (MPRIS)](#media-keys-mpris)
- [Media keys (macOS)](#media-keys-macos)

## Choosing where to play

| Where | How |
|---|---|
| Command line | list with `cueferry device list`, switch with `cueferry device use <name>` |
| TUI | open the "Devices" tab with `5` (or `Tab`) and press `Enter`; `*` marks the current target |

Like the official app, if music is playing it keeps playing on the new device (the old one stops); if paused, it stays paused.

## Other devices

### Controls

When a device **other than this PC (Soloist)** is active (a smart speaker, a phone, and so on):

- `cueferry`'s play/pause, next/previous, seek, volume, shuffle, repeat, and play-a-track also act on that device (through Spotify's Web API).
- The player also shows that device's state.

### When its state is fetched

The state of other devices is fetched only while the TUI or `cueferry watch` is running, and right after an operation or a switch. This avoids using up the Web API quota.

| Target | How often |
|---|---|
| another device | about every 3 seconds |
| this PC | every 15 seconds (it also reacts at once when another device takes over) |

MPRIS does no periodic fetching.

### Its queue

- The queue of another device is shown too.
- It is fetched with `GET /me/player/queue` only when the track changes or right after an operation, to save the quota.

> [!NOTE]
> The target device must have Spotify running (it must appear in the device list).

## Sleep timer

`z` in the TUI, or `cueferry sleep 30` (minutes, 1 to 1440), `cueferry sleep track` (the end of the track) and `cueferry sleep off`. When it is time, whatever is playing is paused, on this PC or on another device.

- `cueferryd` keeps the timer, so it works with the TUI closed. It is lost when `cueferryd` restarts.
- Setting it again replaces the timer. Pausing by hand does not end it; if nothing is playing when the minutes are over, nothing happens.
- After a suspend that lasted past the time, playback is paused right after the PC wakes up.
- The end of the track is about 1 second before its real end (2 seconds on another device), so that the next track is not heard. If you go to another track, it is the end of that one. With one track on repeat on another device, the end can be missed; it is then the next time.
- While it waits for the end of a track on another device, `cueferryd` reads that device's state every 3 seconds, as it does while the TUI is open.
- If the pause fails (no network, for example), it is tried again for about 3 minutes.

## Audio quality (lossless)

- Soloist supports lossless (up to 24-bit/44.1 kHz, Premium), according to its official README.
- **`cueferry` cannot choose the audio quality.**
  - Neither Soloist's WebSocket API (as listed in the official reference) nor its command-line options have a quality setting.
  - The Web API has no way to change a playback device's quality.
  - There is also no field that shows the quality being streamed (a feature request exists).
- Users report that the setting is in the Connect device menu of another Spotify app (phone or desktop): "if you do not select Lossless, it falls back to 160".
  - This is not confirmed as an official procedure, and some report that Android does not show the setting.
  - If it does not work, wait for a future Soloist update.
- There is currently no way to verify that the audio actually arrives as lossless.

## Media keys (MPRIS)

On Linux, `cueferryd` exposes `org.mpris.MediaPlayer2.cueferry` on the D-Bus session bus. Media keys and the desktop's media controls (play/pause, next/previous, seek, volume, shuffle, repeat) can control `cueferryd`.

- The official desktop client also appears as a separate MPRIS player. Which one the keys control depends on the desktop environment (usually the one that played last).
- `cueferryd` keeps running even if it cannot connect to the bus (it logs the reason at startup).
- To disable MPRIS, start it with `CUEFERRY_MPRIS=0`.

To check:

```
busctl --user get-property org.mpris.MediaPlayer2.cueferry /org/mpris/MediaPlayer2 org.mpris.MediaPlayer2.Player PlaybackStatus
```

## Media keys (macOS)

On macOS, `cueferryd` shows the current track in the system's Now Playing display (Control Center) and takes the media keys (play/pause, next, previous) while this Mac's Soloist is the playback target.

- When another device is the target, nothing is shown and the keys do nothing: they are never sent to another device. No extra Web API requests are made for it.
- The artwork is not shown.

To turn it off:

```
scripts/install.sh --service --no-now-playing --restart
```

- `--now-playing` turns it on again.
- The choice is kept on a reinstall.
- By hand, set `CUEFERRY_NOW_PLAYING=0` in the plist.
