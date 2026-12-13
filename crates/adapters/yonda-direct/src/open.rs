//! The `none` transport strategy: a window that does not move.
//!
//! The connection library holds packets back by a window its congestion controller sets.
//! Every controller it has decides that window by itself, from what it sees of the path,
//! and a pacer above it decides the rate of the video from what it sees: two controllers,
//! neither told of the other. This one decides nothing, so that the pacer is the only one,
//! which is the arrangement Google Congestion Control was made for (RTP over UDP).
//!
//! The library still spreads packets out, at one and a quarter windows a round trip, and
//! leaves that off for a window past four gigabytes.

use std::any::Any;
use std::sync::Arc;
use std::time::Instant;

use quinn::congestion::{Controller, ControllerFactory};

/// Makes controllers whose window is always `window` bytes.
pub struct Open {
    pub window: u64,
}

impl ControllerFactory for Open {
    fn build(self: Arc<Self>, _now: Instant, _current_mtu: u16) -> Box<dyn Controller> {
        Box::new(Still { window: self.window })
    }
}

#[derive(Clone)]
struct Still {
    window: u64,
}

impl Controller for Still {
    fn on_congestion_event(
        &mut self,
        _now: Instant,
        _sent: Instant,
        _is_persistent_congestion: bool,
        _lost_bytes: u64,
    ) {
    }

    fn on_mtu_update(&mut self, _new_mtu: u16) {}

    fn window(&self) -> u64 {
        self.window
    }

    fn clone_box(&self) -> Box<dyn Controller> {
        Box::new(self.clone())
    }

    fn initial_window(&self) -> u64 {
        self.window
    }

    fn into_any(self: Box<Self>) -> Box<dyn Any> {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_it_is_told_moves_the_window() {
        let now = Instant::now();
        let mut still = Arc::new(Open { window: 4_000_000 }).build(now, 1200);
        still.on_sent(now, 1_000_000, 1);
        still.on_congestion_event(now, now, true, 1_000_000);
        still.on_mtu_update(1400);
        assert_eq!(still.window(), 4_000_000);
        assert_eq!(still.clone_box().window(), 4_000_000);
    }
}
