//! Holding state and delivering it to subscribers.
//!
//! - When a subscription starts, the snapshot, the start generation, and the sequence number are fixed inside the same lock, and the subscriber is registered.
//!   So events arrive from the one after the snapshot, with no gap and no duplicate.
//! - Each subscriber has a bounded queue. A subscriber that overflows is cut off (the delivering side never waits).
//!   A cut-off subscriber sees the end of the stream after receiving what had piled up. It must fetch again.

use cueferry_proto::Event;
use serde_json::Value;
use std::sync::Mutex;
use tokio::sync::mpsc;

pub struct Hub {
    generation: u64,
    capacity: usize,
    inner: Mutex<Inner>,
}

struct Inner {
    seq: u64,
    state: Value,
    /// The sleep timer (`null` when it is off). It is not part of what is published, so it is put into every state.
    sleep: Value,
    subs: Vec<mpsc::Sender<Event>>,
}

/// The result of starting a subscription.
pub struct Subscription {
    pub generation: u64,
    pub seq: u64,
    pub state: Value,
    pub rx: mpsc::Receiver<Event>,
}

impl Hub {
    /// `generation` is a value that increases with each start; `capacity` is the queue length per subscriber.
    pub fn new(generation: u64, initial: Value, capacity: usize) -> Self {
        Self {
            generation,
            capacity: capacity.max(1),
            inner: Mutex::new(Inner {
                seq: 0,
                state: initial,
                sleep: Value::Null,
                subs: Vec::new(),
            }),
        }
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Update the state and deliver it to all subscribers. Does not wait. Returns the sequence number.
    pub fn publish(&self, state: Value) -> u64 {
        let g = self.lock();
        self.deliver(g, state)
    }

    /// Show the sleep timer (`null`: it is off) in the state from now on.
    pub fn set_sleep(&self, sleep: Value) {
        let mut g = self.lock();
        g.sleep = sleep;
        let state = g.state.clone();
        self.deliver(g, state);
    }

    fn deliver(&self, mut g: std::sync::MutexGuard<'_, Inner>, mut state: Value) -> u64 {
        if let Some(fields) = state.as_object_mut() {
            fields.remove("sleep");
            if !g.sleep.is_null() {
                fields.insert("sleep".into(), g.sleep.clone());
            }
        }
        g.seq += 1;
        g.state = state;
        let ev = Event::new("state", self.generation, g.seq, g.state.clone());
        // Remove subscribers that overflowed (Full) and ones that closed.
        g.subs.retain(|tx| tx.try_send(ev.clone()).is_ok());
        g.seq
    }

    pub fn subscribe(&self) -> Subscription {
        let (tx, rx) = mpsc::channel(self.capacity);
        let mut g = self.lock();
        g.subs.push(tx);
        Subscription {
            generation: self.generation,
            seq: g.seq,
            state: g.state.clone(),
            rx,
        }
    }

    pub fn snapshot(&self) -> (u64, u64, Value) {
        let g = self.lock();
        (self.generation, g.seq, g.state.clone())
    }

    pub fn subscriber_count(&self) -> usize {
        self.lock().subs.iter().filter(|s| !s.is_closed()).count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::Arc;

    #[tokio::test]
    async fn subscribe_returns_snapshot_then_contiguous_events() {
        let hub = Hub::new(7, json!({"n": 0}), 16);
        hub.publish(json!({"n": 1}));
        let mut sub = hub.subscribe();
        assert_eq!(sub.generation, 7);
        assert_eq!(sub.seq, 1);
        assert_eq!(sub.state, json!({"n": 1}));
        hub.publish(json!({"n": 2}));
        hub.publish(json!({"n": 3}));
        let e = sub.rx.recv().await.unwrap();
        assert_eq!((e.generation, e.seq), (7, 2));
        assert_eq!(e.data, json!({"n": 2}));
        assert_eq!(sub.rx.recv().await.unwrap().seq, 3);
    }

    #[tokio::test]
    async fn no_event_is_lost_or_duplicated_between_snapshot_and_stream() {
        let hub = Arc::new(Hub::new(1, json!({"n": 0}), 4096));
        let publisher = {
            let hub = hub.clone();
            std::thread::spawn(move || {
                for i in 1..=2000u64 {
                    hub.publish(json!({ "n": i }));
                }
            })
        };
        // Subscribe in the middle of delivery.
        let mut sub = hub.subscribe();
        publisher.join().unwrap();
        let mut next = sub.seq + 1;
        while next <= 2000 {
            let e = sub.rx.recv().await.unwrap();
            assert_eq!(e.seq, next, "a gap or a duplicate");
            next += 1;
        }
    }

    #[tokio::test]
    async fn overflowing_subscriber_is_dropped_without_affecting_others() {
        let hub = Hub::new(1, json!({}), 2);
        let mut slow = hub.subscribe();
        let mut fast = hub.subscribe();
        for i in 1..=5u64 {
            hub.publish(json!({ "n": i }));
            // A fast subscriber receives every time.
            assert_eq!(fast.rx.recv().await.unwrap().seq, i);
        }
        assert_eq!(hub.subscriber_count(), 1);
        // A slow subscriber reaches the end after receiving what had piled up (the queue capacity).
        assert_eq!(slow.rx.recv().await.unwrap().seq, 1);
        assert_eq!(slow.rx.recv().await.unwrap().seq, 2);
        assert!(slow.rx.recv().await.is_none());
    }

    #[tokio::test]
    async fn dropped_receiver_is_removed_on_next_publish() {
        let hub = Hub::new(1, json!({}), 4);
        let sub = hub.subscribe();
        assert_eq!(hub.subscriber_count(), 1);
        drop(sub);
        hub.publish(json!({}));
        assert_eq!(hub.subscriber_count(), 0);
    }

    #[tokio::test]
    async fn a_closed_subscriber_is_not_counted_even_before_a_publish() {
        let hub = Hub::new(1, json!({}), 4);
        let sub = hub.subscribe();
        drop(sub);
        assert_eq!(hub.subscriber_count(), 0);
    }

    #[test]
    fn publish_never_blocks_even_with_no_runtime() {
        let hub = Hub::new(1, json!({}), 1);
        let _s = hub.subscribe();
        for _ in 0..100 {
            hub.publish(json!({}));
        }
    }
}
