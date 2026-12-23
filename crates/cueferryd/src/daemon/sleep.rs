//! The requests of the sleep timer, and stopping playback for it.

use super::*;
use crate::sleep::{SleepTimer, Stop, decide};
use cueferry_proto::SLEEP_MAX_MINUTES;

impl<S: TokenStore + Send + Sync + 'static> DaemonHandler<S> {
    fn sleep(&self) -> Result<&SleepTimer, HandlerError> {
        self.sleep
            .as_deref()
            .ok_or_else(|| (ErrorCode::Unavailable, ts!("daemon-no-sleep").into()))
    }

    pub(super) fn sleep_get(&self) -> Result<Value, HandlerError> {
        Ok(json!({"sleep": self.sleep()?.json()}))
    }

    /// Either `minutes` or `track: true` (the end of the track).
    pub(super) fn sleep_set(&self, p: &Value) -> Result<Value, HandlerError> {
        let timer = self.sleep()?;
        match (opt_u32(p, "minutes")?, p.get("track")) {
            (Some(n), None) if (1..=SLEEP_MAX_MINUTES).contains(&n) => {
                timer.set_minutes(n, crate::remote::now_ms());
            }
            (None, Some(Value::Bool(true))) => {
                timer.set_track_end();
                // What another device plays may not have been read for a while.
                if !self.soloist_is_active() {
                    self.refresh_remote();
                }
            }
            _ => return Err(bad(&t!("daemon-arg-sleep", max = SLEEP_MAX_MINUTES))),
        }
        self.sleep_get()
    }

    pub(super) fn sleep_clear(&self) -> Result<Value, HandlerError> {
        self.sleep()?.clear();
        self.sleep_get()
    }

    /// Pause what is playing now, wherever that is (`ending`: only if that track is over). Unlike `playback.pause`, an
    /// error of the Web API is not taken for "no other device plays".
    pub async fn stop_for_sleep(&self, ending: Option<String>) -> Result<Stop, String> {
        let soloist = self.soloist_is_active();
        let st = if soloist {
            let hub = self.remote.as_ref().map(|r| &r.soloist_hub);
            hub.or(self.hub.as_ref())
                .map(|h| h.snapshot().2)
                .unwrap_or_default()
        } else {
            let player = self.api().map_err(|(_, m)| m)?.player().await;
            match player.map_err(|e| e.to_string())? {
                Some(p) => crate::remote::remote_view(&p, crate::remote::now_ms()),
                None => Value::Null,
            }
        };
        let what = decide(&st, ending.as_deref(), crate::remote::now_ms());
        if what != Stop::Pause {
            return Ok(what);
        }
        let paused = if soloist {
            self.backend_cmd("pause", json!({})).await
        } else {
            self.remote_op(Op::Pause).await.map(|_| ())
        };
        paused.map(|()| Stop::Done).map_err(|(_, m)| m)
    }
}
