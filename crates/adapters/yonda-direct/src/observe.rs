//! What a path did, packet by packet, summed up a twentieth of a second at a time: how much
//! was sent, how much was acknowledged and how long that took, and how much was lost.
//!
//! This is the record a stream's behaviour can be explained from afterwards, and played
//! back against another way of pacing it. It holds numbers only: nothing of what was on
//! screen, and no names or addresses.
//!
//! It is gathered where the connection's own congestion controller is told of every packet,
//! by standing in front of that controller and passing everything on.
//!
//! Standing there, it can also put another controller in that one's place while the
//! connection runs, which the connection library itself has no way to do: that is how a
//! host is given another transport strategy without anyone connecting again.

use std::any::Any;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use quinn::congestion::{Controller, ControllerFactory, ControllerMetrics};
use quinn_proto::RttEstimator;

/// How long one [`Span`] covers.
pub const SPAN: Duration = Duration::from_millis(50);
/// Ten minutes of them are kept.
const MOST_SPANS: usize = 12_000;

pub use yonda_protocol::record::Span;

/// The record of one path.
pub struct PathLog {
    began: Instant,
    current: Span,
    spans: VecDeque<Span>,
}

fn clamped(value: u64) -> u32 {
    value.min(u64::from(u32::MAX)) as u32
}

impl PathLog {
    fn new(began: Instant) -> Self {
        PathLog {
            began,
            current: Span::default(),
            spans: VecDeque::new(),
        }
    }

    /// The span `now` falls in, having put away the ones before it.
    fn span(&mut self, now: Instant, window: u64) -> &mut Span {
        let at_ms = now.saturating_duration_since(self.began).as_millis() as u64 / SPAN.as_millis() as u64
            * SPAN.as_millis() as u64;
        if at_ms != self.current.at_ms {
            let finished = std::mem::replace(
                &mut self.current,
                Span {
                    at_ms,
                    ..Span::default()
                },
            );
            // Spans in which nothing happened are left out: the gap says as much.
            if !finished.is_empty() {
                if self.spans.len() >= MOST_SPANS {
                    self.spans.pop_front();
                }
                self.spans.push_back(finished);
            }
        }
        self.current.window = clamped(window);
        &mut self.current
    }

    /// How long ago the record began: what its spans' times count from.
    pub fn age(&self) -> Duration {
        self.began.elapsed()
    }

    /// The finished spans that began after `at_ms`, oldest first.
    pub fn after(&mut self, at_ms: Option<u64>) -> Vec<Span> {
        // The last one is only put away when something happens after it, and it may be a
        // while before anything does.
        let window = u64::from(self.current.window);
        self.span(Instant::now(), window);
        self.spans
            .iter()
            .filter(|span| at_ms.is_none_or(|at_ms| span.at_ms > at_ms))
            .copied()
            .collect()
    }
}

/// Makes congestion controllers that keep a [`PathLog`] of what they are told.
///
/// What they pass everything on to can be chosen again ([`Observing::choose`]): every
/// controller made here, of connections that are running too, then goes on with one of
/// the new kind, which starts as it would on a new connection.
pub struct Observing {
    inner: Mutex<Arc<dyn ControllerFactory + Send + Sync>>,
    /// How many times that has been chosen: what a controller compares its own with.
    chosen: AtomicU64,
}

impl Observing {
    pub fn new(inner: Arc<dyn ControllerFactory + Send + Sync>) -> Arc<Self> {
        Arc::new(Observing {
            inner: Mutex::new(inner),
            chosen: AtomicU64::new(0),
        })
    }

    /// From now on, and for the connections there are from the next packet each sends or
    /// hears of, controllers are `inner`'s.
    pub fn choose(&self, inner: Arc<dyn ControllerFactory + Send + Sync>) {
        let mut current = self.inner.lock().unwrap();
        *current = inner;
        self.chosen.fetch_add(1, Ordering::SeqCst);
    }

    fn make(&self, now: Instant, mtu: u16) -> (Box<dyn Controller>, u64) {
        let current = self.inner.lock().unwrap();
        (Arc::clone(&current).build(now, mtu), self.chosen.load(Ordering::SeqCst))
    }
}

impl ControllerFactory for Observing {
    fn build(self: Arc<Self>, now: Instant, current_mtu: u16) -> Box<dyn Controller> {
        let (inner, chosen) = self.make(now, current_mtu);
        Box::new(Observed {
            inner,
            log: Arc::new(Mutex::new(PathLog::new(now))),
            made_by: self,
            chosen,
            mtu: current_mtu,
        })
    }
}

/// A congestion controller with a record kept of everything it is told.
pub struct Observed {
    inner: Box<dyn Controller>,
    log: Arc<Mutex<PathLog>>,
    made_by: Arc<Observing>,
    /// Which choice `inner` was made by, and the packet size it was last told of.
    chosen: u64,
    mtu: u16,
}

impl Observed {
    /// The record kept by the controller of `connection`'s current path, if it is one of
    /// these. A path the connection moves to gets a controller, and a record, of its own.
    pub fn log_of(connection: &quinn::Connection) -> Option<Arc<Mutex<PathLog>>> {
        let state = connection.congestion_state().into_any().downcast::<Observed>().ok()?;
        Some(Arc::clone(&state.log))
    }
}

impl Observed {
    /// Goes on with a controller of the kind chosen since this one's was made, if one was.
    /// The path's record goes on as it was: the window in it says when.
    fn follow(&mut self, now: Instant) {
        if self.made_by.chosen.load(Ordering::Relaxed) != self.chosen {
            (self.inner, self.chosen) = self.made_by.make(now, self.mtu);
        }
    }
}

impl Controller for Observed {
    fn on_sent(&mut self, now: Instant, bytes: u64, last_packet_number: u64) {
        self.follow(now);
        self.inner.on_sent(now, bytes, last_packet_number);
        let mut log = self.log.lock().unwrap();
        let span = log.span(now, self.inner.window());
        span.sent = span.sent.saturating_add(clamped(bytes));
    }

    fn on_ack(&mut self, now: Instant, sent: Instant, bytes: u64, app_limited: bool, rtt: &RttEstimator) {
        self.follow(now);
        self.inner.on_ack(now, sent, bytes, app_limited, rtt);
        let took = clamped(now.saturating_duration_since(sent).as_micros() as u64).max(1);
        let mut log = self.log.lock().unwrap();
        let span = log.span(now, self.inner.window());
        span.acknowledged = span.acknowledged.saturating_add(clamped(bytes));
        span.quickest_us = if span.quickest_us == 0 {
            took
        } else {
            span.quickest_us.min(took)
        };
        span.slowest_us = span.slowest_us.max(took);
    }

    fn on_end_acks(&mut self, now: Instant, in_flight: u64, app_limited: bool, largest_packet_num_acked: Option<u64>) {
        self.follow(now);
        self.inner
            .on_end_acks(now, in_flight, app_limited, largest_packet_num_acked);
        let mut log = self.log.lock().unwrap();
        log.span(now, self.inner.window()).in_flight = clamped(in_flight);
    }

    fn on_congestion_event(&mut self, now: Instant, sent: Instant, is_persistent_congestion: bool, lost_bytes: u64) {
        self.follow(now);
        self.inner
            .on_congestion_event(now, sent, is_persistent_congestion, lost_bytes);
        let mut log = self.log.lock().unwrap();
        let span = log.span(now, self.inner.window());
        span.lost = span.lost.saturating_add(clamped(lost_bytes));
    }

    fn on_mtu_update(&mut self, new_mtu: u16) {
        self.mtu = new_mtu;
        self.inner.on_mtu_update(new_mtu);
    }

    fn window(&self) -> u64 {
        self.inner.window()
    }

    fn metrics(&self) -> ControllerMetrics {
        self.inner.metrics()
    }

    fn clone_box(&self) -> Box<dyn Controller> {
        Box::new(Observed {
            inner: self.inner.clone_box(),
            log: Arc::clone(&self.log),
            made_by: Arc::clone(&self.made_by),
            chosen: self.chosen,
            mtu: self.mtu,
        })
    }

    fn initial_window(&self) -> u64 {
        self.inner.initial_window()
    }

    fn into_any(self: Box<Self>) -> Box<dyn Any> {
        self
    }
}
