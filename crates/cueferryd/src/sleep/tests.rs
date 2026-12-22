use super::*;
use std::sync::Mutex;
use tokio::time::Instant;

const START: u64 = 1_000_000;

/// When `stop` was called (milliseconds after the start), and for which ending track.
type Call = (u64, Option<String>);

/// The timer running against a clock that follows tokio's (paused) time.
struct Bench {
    hub: Arc<Hub>,
    timer: Arc<SleepTimer>,
    began: Instant,
    calls: Arc<Mutex<Vec<Call>>>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Bench {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// `answers`: what `stop` returns, one after another (then `Done`).
fn bench(answers: Vec<Result<Stop, String>>) -> Bench {
    let hub = Arc::new(Hub::new(1, json!({}), 16));
    let timer = Arc::new(SleepTimer::new(hub.clone()));
    let calls = Arc::new(Mutex::new(Vec::new()));
    let began = Instant::now();
    let answers = Arc::new(Mutex::new(answers.into_iter()));
    let seen = calls.clone();
    let stop = move |ending| {
        seen.lock()
            .unwrap()
            .push((began.elapsed().as_millis() as u64, ending));
        let answer = answers.lock().unwrap().next().unwrap_or(Ok(Stop::Done));
        async move { answer }
    };
    let clock = move || START + began.elapsed().as_millis() as u64;
    Bench {
        task: tokio::spawn(run(timer.clone(), clock, stop)),
        hub,
        timer,
        began,
        calls,
    }
}

impl Bench {
    async fn wait_s(&self, s: u64) {
        tokio::time::sleep(Duration::from_secs(s)).await;
    }

    fn now(&self) -> u64 {
        START + self.began.elapsed().as_millis() as u64
    }

    fn calls(&self) -> Vec<Call> {
        self.calls.lock().unwrap().clone()
    }

    /// A track of 200 seconds is playing (or not) at this position.
    fn plays(&self, uri: &str, position_s: u64, status: &str) {
        let mut st = track(uri, position_s, status);
        st["position_ts_ms"] = json!(self.now());
        self.hub.publish(st);
    }
}

fn track(uri: &str, position_s: u64, status: &str) -> Value {
    json!({
        "control": "soloist", "status": status, "position_ms": position_s * 1000,
        "position_ts_ms": START, "speed": 1.0,
        "track": {"uri": uri, "name": "n", "duration_ms": 200_000}
    })
}

#[tokio::test(start_paused = true)]
async fn it_stops_after_the_minutes_and_is_over_then() {
    let b = bench(vec![]);
    b.timer.set_minutes(30, START);
    let until = json!({"until_ms": START + 30 * 60_000});
    assert_eq!(b.timer.json(), until);
    assert_eq!(b.hub.snapshot().2["sleep"], until, "shown with the state");
    // The state goes on being published without it, and keeps it.
    b.plays("a", 0, "playing");
    assert_eq!(b.hub.snapshot().2["sleep"], until);
    b.wait_s(30 * 60 - 1).await;
    assert_eq!(b.calls(), []);
    b.wait_s(2).await;
    assert_eq!(b.calls(), [(30 * 60_000, None)]);
    assert_eq!(b.timer.json(), json!(null));
    assert!(b.hub.snapshot().2.get("sleep").is_none());
    b.wait_s(3600).await;
    assert_eq!(b.calls().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_new_setting_replaces_the_old_one_and_clearing_ends_it() {
    let b = bench(vec![]);
    b.timer.set_minutes(10, START);
    b.wait_s(300).await;
    b.timer.set_minutes(10, b.now());
    b.wait_s(400).await;
    assert_eq!(b.calls(), [], "the first one is gone");
    b.wait_s(201).await;
    assert_eq!(b.calls(), [(900_000, None)]);
    b.timer.set_minutes(1, b.now());
    b.timer.clear();
    assert_eq!(b.timer.json(), json!(null));
    b.wait_s(600).await;
    assert_eq!(b.calls().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn time_spent_in_suspend_counts() {
    // tokio's clock stands still while the PC sleeps; only the time of day tells.
    let hub = Arc::new(Hub::new(1, json!({}), 16));
    let timer = Arc::new(SleepTimer::new(hub));
    let wall = Arc::new(Mutex::new(START));
    let hits = Arc::new(Mutex::new(0));
    let (w, h) = (wall.clone(), hits.clone());
    let task = tokio::spawn(run(
        timer.clone(),
        move || *w.lock().unwrap(),
        move |_| {
            *h.lock().unwrap() += 1;
            async { Ok(Stop::Done) }
        },
    ));
    timer.set_minutes(60, START);
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert_eq!(*hits.lock().unwrap(), 0);
    *wall.lock().unwrap() = START + 3 * 3_600_000;
    tokio::time::sleep(Duration::from_secs(11)).await;
    assert_eq!(*hits.lock().unwrap(), 1);
    task.abort();
}

#[tokio::test(start_paused = true)]
async fn a_failed_stop_is_tried_again_until_it_works_or_the_timer_is_cleared() {
    let fail = || Err("offline".to_string());
    let b = bench(vec![fail(), fail()]);
    b.timer.set_minutes(1, START);
    b.wait_s(61).await;
    assert_eq!(b.calls().len(), 1);
    assert_ne!(b.timer.json(), json!(null), "still on");
    b.wait_s(60).await;
    assert_eq!(b.calls().len(), 3);
    assert_eq!(b.timer.json(), json!(null));

    let b = bench(vec![fail(), fail()]);
    b.timer.set_minutes(1, START);
    b.wait_s(61).await;
    b.timer.clear();
    b.wait_s(600).await;
    assert_eq!(b.calls().len(), 1);

    // It does not go on for ever.
    let b = bench((0..99).map(|_| fail()).collect());
    b.timer.set_minutes(1, START);
    b.wait_s(3600).await;
    assert!((2..20).contains(&b.calls().len()), "{:?}", b.calls());
    assert_eq!(b.timer.json(), json!(null));
}

#[tokio::test(start_paused = true)]
async fn the_end_of_the_track_follows_what_is_played() {
    let b = bench(vec![]);
    b.plays("a", 100, "playing");
    b.timer.set_track_end();
    assert_eq!(b.hub.snapshot().2["sleep"], json!({"track": true}));
    b.wait_s(50).await;
    // Back to the start, then paused for a long time, then another track.
    b.plays("a", 0, "playing");
    b.wait_s(100).await;
    b.plays("a", 100, "paused");
    b.wait_s(5000).await;
    b.plays("b", 0, "playing");
    b.wait_s(198).await;
    assert_eq!(b.calls(), []);
    b.wait_s(2).await;
    let at = 50_000 + 100_000 + 5_000_000 + 199_000;
    assert_eq!(b.calls(), [(at, Some("b".into()))], "a second before");
    assert_eq!(b.timer.json(), json!(null));
}

#[tokio::test(start_paused = true)]
async fn another_device_is_stopped_earlier_and_watched_only_while_needed() {
    let b = bench(vec![]);
    let mut st = track("a", 0, "playing");
    st["control"] = json!("remote");
    b.hub.publish(st);
    assert_eq!(b.hub.subscriber_count(), 0);
    b.timer.set_minutes(5, START);
    b.wait_s(1).await;
    assert_eq!(b.hub.subscriber_count(), 0, "minutes need no state");
    b.timer.set_track_end();
    b.wait_s(1).await;
    // The poller reads other devices only while somebody is subscribed.
    assert_eq!(b.hub.subscriber_count(), 1);
    b.wait_s(200).await;
    assert_eq!(b.calls(), [(198_000, Some("a".into()))]);
    assert_eq!(b.hub.subscriber_count(), 0);
}

#[tokio::test(start_paused = true)]
async fn a_track_that_ended_before_the_estimate_is_noticed() {
    let b = bench(vec![]);
    b.plays("a", 100, "playing");
    b.timer.set_track_end();
    b.wait_s(97).await;
    b.plays("b", 0, "playing");
    b.wait_s(1).await;
    assert_eq!(b.calls(), [(97_000, Some("a".into()))]);
    // A skip in the middle is not an end.
    let b = bench(vec![]);
    b.plays("a", 100, "playing");
    b.timer.set_track_end();
    b.wait_s(50).await;
    b.plays("b", 0, "playing");
    b.wait_s(1).await;
    assert_eq!(b.calls(), []);
}

#[tokio::test(start_paused = true)]
async fn not_yet_keeps_the_timer_on() {
    let later = Ok(Stop::NotYet(Duration::from_secs(3)));
    let b = bench(vec![later.clone(), later]);
    b.plays("a", 190, "playing");
    b.timer.set_track_end();
    b.wait_s(10).await;
    assert_eq!(b.calls().len(), 1);
    assert_ne!(b.timer.json(), json!(null));
    b.wait_s(10).await;
    let at: Vec<u64> = b.calls().iter().map(|c| c.0).collect();
    assert_eq!(at, [9_000, 12_000, 15_000]);
    assert_eq!(b.timer.json(), json!(null));
}

#[test]
fn what_is_playing_now_decides() {
    let now = START;
    let st = |uri, s, status| track(uri, s, status);
    let mid = Stop::NotYet(Duration::from_secs(3));
    for (st, ending, want) in [
        // The time is up: whatever plays is stopped.
        (st("a", 50, "playing"), None, Stop::Pause),
        (st("a", 50, "buffering"), None, Stop::Pause),
        (st("a", 50, "paused"), None, Stop::Done),
        (json!({}), None, Stop::Done),
        // The end of the track: only there.
        (st("a", 199, "playing"), Some("a"), Stop::Pause),
        (st("a", 50, "playing"), Some("a"), mid),
        (st("a", 0, "playing"), Some("a"), mid),
        (st("a", 199, "paused"), Some("a"), mid),
        (json!({}), Some("a"), mid),
        // It ended already and the next one began, or the user went on to another one before.
        (st("b", 2, "playing"), Some("a"), Stop::Pause),
        (st("b", 60, "playing"), Some("a"), mid),
    ] {
        assert_eq!(decide(&st, ending, now), want, "{ending:?} {st}");
    }
}
