//! Whether the queue is shown beside the list.

use super::*;

/// From this width on it is shown by itself: the list keeps the 90 columns it needs for the album.
const BY_ITSELF: u16 = 131;
/// From this width on it can be asked for.
const WHEN_ASKED: u16 = 100;

impl App {
    /// The queue is on screen beside the list.
    pub fn shows_queue_pane(&self) -> bool {
        self.tab != Tab::Queue && self.term_size.0 >= WHEN_ASKED && self.wants_queue_pane()
    }

    fn wants_queue_pane(&self) -> bool {
        self.queue_pane.unwrap_or(self.term_size.0 >= BY_ITSELF)
    }

    /// Show or hide it. The choice stays when the terminal changes its size.
    pub(super) fn toggle_queue_pane(&mut self) {
        if self.tab == Tab::Queue {
            return;
        }
        if self.term_size.0 < WHEN_ASKED {
            self.message = Some(t!("tui-queue-pane-too-narrow", columns = WHEN_ASKED).into());
            return;
        }
        self.queue_pane = Some(!self.wants_queue_pane());
    }
}
