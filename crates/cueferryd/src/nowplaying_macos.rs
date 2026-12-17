//! The macOS half of "Now Playing": the system's now-playing display and the media keys.
//!
//! Everything that touches the system objects happens on the main thread (the process's main run loop).
//! Other threads reach it by posting to the main queue, and carry only plain Rust data (`NowPlaying`).
//! The key handlers only queue a press and return, so they never wait for the network.
//! What to show and which operation a key means is decided in `nowplaying` (tested on every OS).

use crate::nowplaying::{Command, NowPlaying, Press};
use block2::RcBlock;
use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_foundation::{NSDictionary, NSNumber, NSRunLoop, NSString, NSTimer};
use objc2_media_player::{
    MPMediaItemPropertyAlbumTitle, MPMediaItemPropertyArtist, MPMediaItemPropertyPlaybackDuration,
    MPMediaItemPropertyTitle, MPNowPlayingInfoCenter, MPNowPlayingInfoPropertyElapsedPlaybackTime,
    MPNowPlayingInfoPropertyPlaybackRate, MPNowPlayingPlaybackState, MPRemoteCommand,
    MPRemoteCommandCenter, MPRemoteCommandEvent, MPRemoteCommandHandlerStatus,
};
use std::cell::RefCell;
use std::ptr::NonNull;
use std::time::Instant;
use tokio::sync::mpsc::Sender;

type Handler = RcBlock<dyn Fn(NonNull<MPRemoteCommandEvent>) -> MPRemoteCommandHandlerStatus>;

/// The registered commands. Only the main thread touches this.
struct Registered {
    commands: Vec<(Retained<MPRemoteCommand>, Retained<AnyObject>)>,
    _handlers: Vec<Handler>,
}

thread_local! {
    static REGISTERED: RefCell<Option<Registered>> = const { RefCell::new(None) };
}

fn handler(cmd: Command, tx: Sender<Press>) -> Handler {
    RcBlock::new(move |_event: NonNull<MPRemoteCommandEvent>| {
        // `try_send` does not wait: a full queue fails the key instead of blocking the system's callback.
        match tx.try_send(Press {
            cmd,
            at: Instant::now(),
        }) {
            Ok(()) => MPRemoteCommandHandlerStatus::Success,
            Err(_) => MPRemoteCommandHandlerStatus::CommandFailed,
        }
    })
}

/// Register the keys. Call on the main thread, before `run_main_loop`. The commands start disabled; `apply` enables them.
pub fn register(tx: Sender<Press>) {
    // SAFETY: plain calls into MediaPlayer on the main thread.
    unsafe {
        let center = MPRemoteCommandCenter::sharedCommandCenter();
        let mut commands = Vec::new();
        let mut handlers = Vec::new();
        for (cmd, command) in [
            (Command::Play, center.playCommand()),
            (Command::Pause, center.pauseCommand()),
            (Command::TogglePlayPause, center.togglePlayPauseCommand()),
            (Command::Next, center.nextTrackCommand()),
            (Command::Previous, center.previousTrackCommand()),
        ] {
            command.setEnabled(false);
            let block = handler(cmd, tx.clone());
            let target = command.addTargetWithHandler(&block);
            commands.push((command, target));
            handlers.push(block);
        }
        REGISTERED.with(|r| {
            *r.borrow_mut() = Some(Registered {
                commands,
                _handlers: handlers,
            })
        });
    }
}

/// Show `view` (or nothing). Callable from any thread: the work is posted to the main queue.
pub fn apply(view: Option<NowPlaying>) {
    DispatchQueue::main().exec_async(move || apply_on_main(view));
}

fn apply_on_main(view: Option<NowPlaying>) {
    // SAFETY: on the main thread (the main queue is drained by the main run loop).
    unsafe {
        let info = MPNowPlayingInfoCenter::defaultCenter();
        match &view {
            Some(v) => {
                let mut keys: Vec<&NSString> = vec![
                    MPMediaItemPropertyTitle,
                    MPNowPlayingInfoPropertyElapsedPlaybackTime,
                    MPNowPlayingInfoPropertyPlaybackRate,
                ];
                let title = NSString::from_str(&v.title);
                let elapsed = NSNumber::new_f64(v.elapsed_s);
                let rate = NSNumber::new_f64(v.rate);
                let mut values: Vec<&AnyObject> = vec![&title, &elapsed, &rate];
                let artist = v.artist.as_deref().map(NSString::from_str);
                let album = v.album.as_deref().map(NSString::from_str);
                let duration = v.duration_s.map(NSNumber::new_f64);
                if let Some(a) = &artist {
                    keys.push(MPMediaItemPropertyArtist);
                    values.push(a);
                }
                if let Some(a) = &album {
                    keys.push(MPMediaItemPropertyAlbumTitle);
                    values.push(a);
                }
                if let Some(d) = &duration {
                    keys.push(MPMediaItemPropertyPlaybackDuration);
                    values.push(d);
                }
                let dict: Retained<NSDictionary<NSString, AnyObject>> =
                    NSDictionary::from_slices(&keys, &values);
                info.setNowPlayingInfo(Some(&dict));
                info.setPlaybackState(if v.playing {
                    MPNowPlayingPlaybackState::Playing
                } else {
                    MPNowPlayingPlaybackState::Paused
                });
            }
            None => {
                info.setNowPlayingInfo(None);
                info.setPlaybackState(MPNowPlayingPlaybackState::Stopped);
            }
        }
        REGISTERED.with(|r| {
            if let Some(reg) = r.borrow().as_ref() {
                for (command, _) in &reg.commands {
                    command.setEnabled(view.is_some());
                }
            }
        });
    }
}

/// The last thing the daemon does: on the main thread, show nothing, release the keys, and exit with `code`.
/// Presses and updates posted earlier have already run (the main queue is in order).
pub fn finish(code: i32) {
    DispatchQueue::main().exec_async(move || {
        apply_on_main(None);
        // SAFETY: on the main thread.
        unsafe {
            REGISTERED.with(|r| {
                if let Some(reg) = r.borrow_mut().take() {
                    for (command, target) in &reg.commands {
                        command.removeTarget(Some(target));
                    }
                }
            });
        }
        std::process::exit(code);
    });
}

/// Run the main thread's run loop. It does not return unless the run loop stops; `finish` ends the process.
pub fn run_main_loop() {
    // A run loop with no timer or source returns at once, so a timer that does nothing keeps it running.
    let idle = RcBlock::new(|_t: NonNull<NSTimer>| {});
    // SAFETY: on the main thread.
    unsafe {
        let _timer = NSTimer::scheduledTimerWithTimeInterval_repeats_block(60.0, true, &idle);
        NSRunLoop::mainRunLoop().run();
    }
}
