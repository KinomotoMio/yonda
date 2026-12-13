//! Decisions a viewer can make without opening a socket or drawing a window.
//! The caller owns the handles. It tags each one with the attempt that started it.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ConnectionPhase {
    #[default]
    Idle,
    Connecting,
    Connected,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ViewerState {
    pub phase: ConnectionPhase,
    /// Retained on disconnect so reconnecting cannot revive an earlier attempt.
    pub attempt: u64,
    pub open_window: Option<u32>,
    pub opening: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewerEvent {
    Connect,
    Connected {
        attempt: u64,
    },
    Disconnect,
    /// Commit the returned state only if the request goes out.
    Open {
        window: u32,
    },
    /// The current listener received an opening it can display.
    Opened {
        window: u32,
    },
    /// A cancellation, an unsupported picture or a failed request.
    StopOpening,
    /// A stream has ended. A replacement request may still be in flight.
    Closed,
}

impl ViewerState {
    /// A handle may arrive after cancellation, even if no new attempt has started.
    pub fn accepts(self, attempt: u64) -> bool {
        self.phase != ConnectionPhase::Idle && self.attempt == attempt
    }

    /// Keep the current picture selected until its stream ends or is replaced.
    pub fn selection(self) -> Option<u32> {
        self.open_window.or(self.opening)
    }

    /// Earlier hosts only send feedback in response to a displayed frame.
    /// A static picture on one of them is indistinguishable from a stall.
    ///
    /// Seam (entry): the caller measures seconds since the last frame or statistics report.
    pub fn silent_seconds(self, steady: bool, elapsed: f64) -> Option<u32> {
        if self.open_window.is_some() && steady && elapsed.is_finite() && elapsed >= 2.5 {
            Some(elapsed as u32)
        } else {
            None
        }
    }

    /// A transport handle alone does not mean that the host has answered.
    ///
    /// Seam (entry): the caller supplies user actions and the active listener's callbacks in delivery order.
    pub fn after(self, event: ViewerEvent) -> Self {
        match event {
            ViewerEvent::Connect => Self {
                attempt: self.attempt.wrapping_add(1),
                phase: ConnectionPhase::Connecting,
                ..Self::default()
            },
            ViewerEvent::Connected { attempt } if self.accepts(attempt) => Self {
                phase: ConnectionPhase::Connected,
                ..self
            },
            ViewerEvent::Connected { .. } => self,
            ViewerEvent::Disconnect => Self {
                attempt: self.attempt,
                ..Self::default()
            },
            _ if self.phase == ConnectionPhase::Idle => self,
            ViewerEvent::Open { window } if self.open_window == Some(window) => self,
            ViewerEvent::Open { window } => Self {
                opening: Some(window),
                ..self
            },
            ViewerEvent::Opened { window } => Self {
                open_window: Some(window),
                opening: None,
                ..self
            },
            ViewerEvent::StopOpening => Self { opening: None, ..self },
            ViewerEvent::Closed => Self {
                open_window: None,
                ..self
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::ViewerEvent::*;
    use super::*;

    #[test]
    fn a_replacement_invalidates_the_old_handle_before_the_host_answers() {
        let first = ViewerState::default().after(Connect);
        let next = first.after(Connect);
        assert_eq!(next.phase, ConnectionPhase::Connecting);
        assert!(!next.accepts(first.attempt));
        assert!(next.accepts(next.attempt));
        let obsolete = Connected { attempt: first.attempt };
        assert_eq!(next.after(obsolete), next);
        let active = next.after(Connected { attempt: next.attempt });
        assert_eq!(active.phase, ConnectionPhase::Connected);
        assert_eq!(active.after(obsolete), active);
    }

    #[test]
    fn cancelled_attempts_stay_cancelled_across_a_reconnect() {
        let started = ViewerState::default().after(Connect);
        let cancelled = started.after(Disconnect);
        assert_eq!(cancelled.phase, ConnectionPhase::Idle);
        assert!(!cancelled.accepts(started.attempt));
        assert_eq!(
            cancelled.after(Connected {
                attempt: started.attempt
            }),
            cancelled
        );
        assert_eq!(cancelled.after(Disconnect), cancelled);
        assert!(!cancelled.after(Connect).accepts(started.attempt));
    }

    fn connected() -> ViewerState {
        let state = ViewerState::default().after(Connect);
        state.after(Connected { attempt: state.attempt })
    }

    #[test]
    fn only_an_open_stream_from_a_steady_host_can_be_late() {
        let pending = connected().after(Open { window: 1 });
        assert_eq!(pending.silent_seconds(true, 90.0), None);
        let active = pending.after(Opened { window: 1 });
        assert_eq!(active.silent_seconds(false, 90.0), None);
        for seconds in [-1.0, 0.0, 2.499, f64::NAN, f64::INFINITY] {
            assert_eq!(active.silent_seconds(true, seconds), None);
        }
        assert_eq!(active.silent_seconds(true, 2.5), Some(2));
        assert_eq!(active.silent_seconds(true, 3.9), Some(3));
        assert_eq!(active.silent_seconds(true, 0.1), None);
        assert_eq!(active.after(Closed).silent_seconds(true, 90.0), None);
    }

    #[test]
    fn closing_the_previous_stream_preserves_its_replacement() {
        let pending = connected().after(Open { window: 1 });
        assert_eq!(pending.selection(), Some(1));
        assert_eq!(pending.after(Open { window: 1 }), pending);
        let first = pending.after(Opened { window: 1 });
        assert_eq!(first.opening, None);
        let switching = first.after(Open { window: 2 });
        assert_eq!(switching.selection(), Some(1));
        assert_eq!(switching.after(Open { window: 1 }), switching);
        assert_eq!(switching.after(Open { window: 2 }), switching);
        let closed = switching.after(Closed);
        assert_eq!(closed.phase, ConnectionPhase::Connected);
        assert_eq!(closed.selection(), Some(2));
        assert_eq!(closed.open_window, None);
        assert_eq!(closed.after(Opened { window: 2 }).open_window, Some(2));
    }

    #[test]
    fn cancelling_the_request_leaves_the_picture_until_the_host_closes_it() {
        let current = connected().after(Opened { window: 1 });
        let pending = current.after(Open { window: 2 });
        assert_eq!(pending.after(StopOpening), current);
        assert_eq!(pending.after(StopOpening).after(Closed), connected());
        assert_eq!(pending.after(Disconnect).selection(), None);
        assert_eq!(pending.after(Connect).selection(), None);
        assert_eq!(pending.after(Disconnect).after(Opened { window: 2 }).selection(), None);
    }
}
