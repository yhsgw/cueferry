//! The sleep timer: playback is paused after some minutes, or at the end of the track.
//!
//! `SleepTimer` holds what was set and shows it in the state of the [`Hub`]. `run` waits, and calls `stop` when it is
//! time. What is playing at that moment is looked at again by `stop` (see [`decide`]): the state here can be a few
//! seconds old for another device.

use crate::hub::Hub;
use crate::media::{duration_ms, position_ms};
use cueferry_i18n::t;
use serde_json::{Value, json};
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::watch;
use tokio::time::Instant;

/// The time of day is looked at this often: the monotonic clock stands still while the PC is suspended.
const LOOK_EVERY: Duration = Duration::from_secs(10);
/// How long before the end of a track it is stopped, so that the next one is not heard. For another device the
/// requests take longer, and its position is less exact.
const LEAD_MS: u64 = 1_000;
const LEAD_REMOTE_MS: u64 = 2_000;
/// When the track changes this close to its expected end, it ended (and was not skipped).
const NEAR_END_MS: u64 = 3_000;
/// The next track is stopped too if it began at most this long ago.
const JUST_BEGAN_MS: u64 = 5_000;
/// The wait before looking again when it is not the end of the track after all.
const RECHECK: Duration = Duration::from_secs(3);
/// The waits before the next tries when playback could not be stopped.
const RETRY_SECS: [u64; 7] = [2, 5, 10, 20, 30, 60, 60];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum When {
    /// `until_ms` is the time of day, `deadline` the same on the monotonic clock. Whichever comes first counts.
    At {
        until_ms: u64,
        deadline: Instant,
    },
    TrackEnd,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Setting {
    /// Tells a setting from a later one with the same content.
    id: u64,
    when: When,
}

/// What the timer is set to.
pub struct SleepTimer {
    hub: Arc<Hub>,
    tx: watch::Sender<Option<Setting>>,
    /// The last ID. Held while the setting and the state change, so that the two always agree.
    last: Mutex<u64>,
}

impl SleepTimer {
    pub fn new(hub: Arc<Hub>) -> Self {
        Self {
            hub,
            tx: watch::Sender::new(None),
            last: Mutex::new(0),
        }
    }

    pub fn set_minutes(&self, minutes: u32, now_ms: u64) {
        let span = Duration::from_secs(u64::from(minutes) * 60);
        self.set(Some(When::At {
            until_ms: now_ms + span.as_millis() as u64,
            deadline: Instant::now() + span,
        }));
    }

    pub fn set_track_end(&self) {
        self.set(Some(When::TrackEnd));
    }

    pub fn clear(&self) {
        self.set(None);
    }

    fn set(&self, when: Option<When>) {
        let mut last = self.last.lock().unwrap_or_else(|e| e.into_inner());
        *last += 1;
        self.tx
            .send_replace(when.map(|when| Setting { id: *last, when }));
        self.hub.set_sleep(self.json());
    }

    /// The setting `id` is over. A setting made meanwhile stays.
    fn finish(&self, id: u64) {
        let _last = self.last.lock().unwrap_or_else(|e| e.into_inner());
        let over = self.tx.send_if_modified(|s| {
            let same = s.is_some_and(|s| s.id == id);
            if same {
                *s = None;
            }
            same
        });
        if over {
            self.hub.set_sleep(Value::Null);
        }
    }

    /// `{"until_ms": <Unix time>}`, `{"track": true}`, or null.
    pub fn json(&self) -> Value {
        match self.tx.borrow().map(|s| s.when) {
            Some(When::At { until_ms, .. }) => json!({"until_ms": until_ms}),
            Some(When::TrackEnd) => json!({"track": true}),
            None => Value::Null,
        }
    }
}

/// What to do now that it is time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    /// Pause what is playing.
    Pause,
    /// Nothing is left to do.
    Done,
    /// It is not the end of the track: look again after this.
    NotYet(Duration),
}

fn lead_ms(st: &Value) -> u64 {
    if st["control"] == "remote" {
        LEAD_REMOTE_MS
    } else {
        LEAD_MS
    }
}

/// How long the playing track goes on (milliseconds). `None` when nothing plays, or the track or its length is not known.
fn left_ms(st: &Value, now_ms: u64) -> Option<u64> {
    uri(st)?;
    let length = duration_ms(st).filter(|&d| d > 0)?;
    (st["status"] == "playing").then(|| length - position_ms(st, now_ms))
}

fn uri(st: &Value) -> Option<&str> {
    st["track"]["uri"].as_str()
}

/// Decide by the fresh state `st`. `ending`: the track that was expected to end now; without it the time is up.
pub fn decide(st: &Value, ending: Option<&str>, now_ms: u64) -> Stop {
    let plays = st["status"] == "playing" || st["status"] == "buffering";
    let Some(ending) = ending else {
        return if plays { Stop::Pause } else { Stop::Done };
    };
    let Some(left) = left_ms(st, now_ms) else {
        return Stop::NotYet(RECHECK);
    };
    // The same track at its beginning is not taken for its end: that may be a seek.
    let over = if uri(st) == Some(ending) {
        left <= lead_ms(st) + 500
    } else {
        position_ms(st, now_ms) <= JUST_BEGAN_MS
    };
    if over {
        Stop::Pause
    } else {
        Stop::NotYet(RECHECK)
    }
}

/// Do what the timer is set to, until the task is dropped. `clock` is the time of day (Unix milliseconds). `stop` looks
/// at what is playing and pauses it; its argument is the track that ends (`None`: the time is up).
pub async fn run<F, Fut>(timer: Arc<SleepTimer>, clock: impl Fn() -> u64, stop: F)
where
    F: Fn(Option<String>) -> Fut,
    Fut: Future<Output = Result<Stop, String>>,
{
    let mut rx = timer.tx.subscribe();
    loop {
        let setting = *rx.borrow_and_update();
        let work = async {
            match setting.map(|s| s.when) {
                None => std::future::pending().await,
                Some(When::At { until_ms, deadline }) => {
                    while clock() < until_ms && Instant::now() < deadline {
                        let left = deadline - Instant::now();
                        tokio::time::sleep(left.min(LOOK_EVERY)).await;
                    }
                    stop_now(&stop, None).await;
                }
                Some(When::TrackEnd) => stop_at_track_end(&timer.hub, &clock, &stop).await,
            }
        };
        // A new setting ends the waiting and the retries of the old one.
        tokio::select! {
            biased;
            r = rx.changed() => if r.is_err() { return },
            () = work => if let Some(s) = setting { timer.finish(s.id) },
        }
    }
}

/// Call `stop`, again after a while if it fails. After the last try the timer is over.
async fn stop_now<F, Fut>(stop: &F, ending: Option<String>) -> Stop
where
    F: Fn(Option<String>) -> Fut,
    Fut: Future<Output = Result<Stop, String>>,
{
    let mut waits = RETRY_SECS.into_iter();
    loop {
        match stop(ending.clone()).await {
            Ok(r) => return r,
            Err(e) => match waits.next() {
                Some(s) => tokio::time::sleep(Duration::from_secs(s)).await,
                None => {
                    eprintln!("{}", t!("daemon-log-sleep-failed", e = e));
                    return Stop::Done;
                }
            },
        }
    }
}

async fn stop_at_track_end<F, Fut>(hub: &Hub, clock: &impl Fn() -> u64, stop: &F)
where
    F: Fn(Option<String>) -> Fut,
    Fut: Future<Output = Result<Stop, String>>,
{
    // Other devices are read only while somebody is subscribed (see `remote.rs`), so this has to be.
    let mut sub = hub.subscribe();
    // The track that plays and when it is expected to end.
    let mut expected: Option<(String, u64)> = None;
    loop {
        let (_, _, st) = hub.snapshot();
        let now = clock();
        let left = left_ms(&st, now);
        let mut ended = expected
            .take()
            .filter(|(u, end)| uri(&st).is_some_and(|v| v != u) && now + NEAR_END_MS >= *end)
            .map(|(u, _)| u);
        if let (Some(u), Some(left)) = (uri(&st), left) {
            if ended.is_none() && left <= lead_ms(&st) {
                ended = Some(u.to_string());
            }
            expected = Some((u.to_string(), now + left));
        }
        if ended.is_some() {
            match stop_now(stop, ended).await {
                Stop::NotYet(wait) => tokio::time::sleep(wait).await,
                Stop::Pause | Stop::Done => return,
            }
            continue;
        }
        let wait = async {
            match left {
                Some(left) => {
                    let wait = Duration::from_millis(left.saturating_sub(lead_ms(&st)));
                    tokio::time::sleep(wait.min(LOOK_EVERY)).await;
                }
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            ev = sub.rx.recv() => if ev.is_none() {
                // It was cut off (overflowed). Subscribe again after a gap.
                tokio::time::sleep(Duration::from_millis(200)).await;
                sub = hub.subscribe();
            },
            () = wait => {}
        }
    }
}

#[cfg(test)]
mod tests;
