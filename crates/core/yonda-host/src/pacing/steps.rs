//! The `steps` strategy: the hand-made one, in two halves.
//!
//! This half keeps account of what has been sent and not yet reported shown, and stops the
//! sending when reports stop coming. The connection is a pipe with a great deal of room in
//! it (SSH's and TCP's buffers hold megabytes), so that it accepts a frame says nothing
//! about whether the frame is getting anywhere. Only the reports do. Without this, a path
//! that stalls or slows fills the pipe with seconds of video that then has to be played
//! out, late, before anything current can follow.
//!
//! The other half ([`super::controller`]) turns the reports into a rate.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use super::controller::RateController;
use super::{Measured, Pacer, Rate, Turn};
use crate::trace::trace;

/// How long a frame may go unreported, past what the path takes and what a frame of its size
/// takes to carry, before nothing more is sent. A wireless network holds everything up for
/// most of 400 ms every so often and a mobile one for 700, and that is not the path gone:
/// stopping for it costs a keyframe, where waiting costs nothing.
const STALE: Duration = Duration::from_secs(1);
/// What arrived during a stall says what the connection carries only if it took at least
/// this long to arrive. What was held up and then let go arrives all at once.
const TELLING: Duration = Duration::from_millis(500);
/// A second stall this soon after one that told nothing is no longer taken for chance.
const AGAIN: Duration = Duration::from_secs(10);
/// How long frames nobody reports are waited for before sending again regardless: at first,
/// and at most. It doubles each time in a row, so a connection that is gone for a minute is
/// not left a minute of keyframes to deliver when it comes back.
const GIVEN_UP: Duration = Duration::from_secs(3);
const GIVEN_UP_MOST: Duration = Duration::from_secs(30);

/// A stretch in which nothing is sent, because what was sent is not arriving.
struct Stall {
    /// When the first report came in, and the bytes reported since: how fast what was on
    /// its way arrives is what the connection carries now.
    first_report: Option<Instant>,
    arrived: usize,
}

/// See the module. Also what `fixed` is made of, with a controller that holds its rate.
pub(super) struct Steps {
    controller: RateController,
    /// Timestamp, time handed to the connection, and size of frames not yet reported shown.
    in_flight: VecDeque<(u64, Instant, usize)>,
    /// Whether the client reports what it shows. One that never does cannot be waited for.
    reports: bool,
    stall: Option<Stall>,
    patience: Duration,
    /// What the path was last known to take. Starting again after a stall, the controller
    /// has yet to find that out, and the path is more likely the same one than no path.
    path: Duration,
    /// When sending last started again after a stall that told nothing.
    let_go: Option<Instant>,
}

impl Steps {
    pub(super) fn new(controller: RateController) -> Self {
        Steps {
            controller,
            in_flight: VecDeque::new(),
            reports: false,
            stall: None,
            patience: GIVEN_UP,
            path: Duration::ZERO,
            let_go: None,
        }
    }
}

impl Pacer for Steps {
    fn rate(&self) -> Rate {
        self.controller.rate()
    }

    fn sent(&mut self, timestamp_us: u64, bytes: usize, now: Instant) -> Option<Rate> {
        let change = self.controller.sent(bytes, now);
        // A client that reports nothing must not make this grow without end.
        if self.in_flight.len() >= 600 {
            self.in_flight.pop_front();
        }
        self.in_flight.push_back((timestamp_us, now, bytes));
        change
    }

    fn shown(&mut self, timestamp_us: u64, now: Instant) -> Option<Rate> {
        self.reports = true;
        self.patience = GIVEN_UP;
        let mut change = None;
        while let Some(&(timestamp, sent_at, bytes)) = self.in_flight.front() {
            if timestamp > timestamp_us {
                break;
            }
            self.in_flight.pop_front();
            match &mut self.stall {
                // What arrives during a stall was sent to a connection that is being given
                // up on: it says how fast that empties, not what rate would suit.
                Some(stall) if stall.first_report.is_some() => stall.arrived += bytes,
                Some(stall) => stall.first_report = Some(now),
                None if timestamp == timestamp_us => {
                    change = self.controller.shown(now.duration_since(sent_at), bytes, sent_at, now);
                }
                None => {}
            }
        }
        change
    }

    fn left_out(&mut self, now: Instant) -> Option<Rate> {
        self.controller.overflowed(now)
    }

    fn direct(&mut self, _connected: bool, now: Instant) -> Option<Rate> {
        // When frames sent the old way are shown says how long that took.
        self.in_flight.clear();
        self.controller.another_path(now)
    }

    fn turn(&mut self, now: Instant) -> Turn {
        let mut gave_up = false;
        while self
            .in_flight
            .front()
            .is_some_and(|&(_, sent_at, _)| now.duration_since(sent_at) >= self.patience)
        {
            self.in_flight.pop_front();
            gave_up = true;
        }
        if !self.reports {
            return Turn::Same;
        }
        let path = self.controller.path();
        if !path.is_zero() {
            self.path = path;
        }
        // A large frame takes a while at the rate the connection is thought to carry: the
        // keyframe that sending starts again from, at the low rate it starts again at, takes
        // a second or two. Giving up on it sooner asks for another, which fares the same.
        let bitrate = f64::from(self.controller.rate().bitrate.max(1));
        let carrying = |bytes: usize| Duration::from_secs_f64((bytes as f64 * 8.0 / bitrate).min(5.0));
        let limit = self.path + STALE;
        let late = self
            .in_flight
            .front()
            .is_some_and(|&(_, sent_at, bytes)| now.duration_since(sent_at) > limit + carrying(bytes));
        match (self.stall.take(), late) {
            (None, true) => {
                let waited = self
                    .in_flight
                    .front()
                    .map(|&(_, sent_at, _)| now.duration_since(sent_at));
                trace!(
                    "stalled: {} frames unreported, the oldest for {waited:?} (limit {limit:?})",
                    self.in_flight.len()
                );
                self.stall = Some(Stall {
                    first_report: None,
                    arrived: 0,
                });
                Turn::Stopped
            }
            (Some(stall), true) => {
                self.stall = Some(stall);
                Turn::Same
            }
            (Some(stall), false) => {
                let took = stall
                    .first_report
                    .map_or(Duration::ZERO, |first| now.duration_since(first));
                trace!(
                    "resumed: gave up {gave_up}, {} bytes arrived meanwhile in {took:?}",
                    stall.arrived
                );
                if gave_up {
                    self.patience = (self.patience * 2).min(GIVEN_UP_MOST);
                    return Turn::Resumed(self.controller.restart(Some(0), now));
                }
                if took >= TELLING && stall.arrived > 0 {
                    let carried = (stall.arrived as f64 * 8.0 / took.as_secs_f64()).min(f64::from(u32::MAX)) as u32;
                    return Turn::Resumed(self.controller.restart(Some(carried), now));
                }
                // Everything arrived at once: it was held up and let go, as networks do, and
                // how much there happened to be of it says nothing about what gets through.
                let again = self.let_go.is_some_and(|before| now.duration_since(before) < AGAIN);
                self.let_go = Some(now);
                Turn::Resumed(self.controller.held_up(again, now))
            }
            (None, false) => Turn::Same,
        }
    }

    fn stopped(&self) -> bool {
        self.stall.is_some()
    }

    fn measured(&self, now: Instant) -> Option<Measured> {
        if !self.reports {
            return None;
        }
        // What has been waited for longest counts too: while nothing arrives there are no
        // reports to even out, and that is exactly when the delay is worth knowing.
        let waiting = self
            .in_flight
            .front()
            .map_or(Duration::ZERO, |&(_, sent_at, _)| now.duration_since(sent_at));
        Some(Measured {
            delay: self.controller.delay().unwrap_or(Duration::ZERO).max(waiting),
            sending: self.controller.sending(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_large_frame_is_given_the_time_it_takes_at_the_rate_there_is() {
        let start = Instant::now();
        let mut pacing = Steps::new(RateController::new(1784, 1002, 30, start));
        let ms = Duration::from_millis;
        // A path that takes 260 ms there and back.
        pacing.sent(1, 16, start);
        pacing.shown(1, start + ms(260));
        // It is held up and let go, and sending starts again with a keyframe of 50 kB: at
        // 2 Mbit/s that is 200 ms on its way, on top of the path and what may be late.
        pacing.sent(2, 16, start + ms(300));
        assert!(
            matches!(pacing.turn(start + ms(1300)), Turn::Same),
            "late, as networks are"
        );
        assert!(matches!(pacing.turn(start + ms(1700)), Turn::Stopped));
        assert!(pacing.stopped());
        pacing.shown(2, start + ms(3900));
        assert!(matches!(pacing.turn(start + ms(3900)), Turn::Resumed(_)));
        assert!(!pacing.stopped());
        let again = start + ms(4000);
        pacing.sent(3, 50_000, again);
        assert_eq!(pacing.rate().bitrate, 2_000_000);
        assert!(matches!(pacing.turn(again + ms(1350)), Turn::Same), "still on its way");
        assert!(
            matches!(pacing.turn(again + ms(1600)), Turn::Stopped),
            "but not for ever"
        );
        // Held up again so soon is not chance: less is sent. And what takes a while to
        // arrive says what gets through: 30 kB in a second is 240 kbit/s.
        pacing.shown(3, again + ms(1700));
        assert!(matches!(
            pacing.turn(again + ms(1700)),
            Turn::Resumed(Some(Rate { bitrate: 1_400_000, .. }))
        ));
        for number in 4..=6 {
            pacing.sent(number, 15_000, again + ms(1800));
        }
        assert!(matches!(pacing.turn(again + ms(3300)), Turn::Stopped));
        pacing.shown(4, again + ms(3400));
        pacing.shown(5, again + ms(3900));
        pacing.shown(6, again + ms(4400));
        let Turn::Resumed(Some(rate)) = pacing.turn(again + ms(4400)) else {
            panic!("expected a new rate")
        };
        assert_eq!(
            rate.bitrate, 250_000,
            "seven tenths of 240 kbit/s is under the least there is"
        );
    }

    #[test]
    fn what_was_measured_is_said_once_a_client_reports() {
        let start = Instant::now();
        let mut pacing = Steps::new(RateController::new(1280, 800, 30, start));
        pacing.sent(1, 1000, start);
        assert!(
            pacing.measured(start + Duration::from_millis(50)).is_none(),
            "nothing is known yet"
        );
        pacing.shown(1, start + Duration::from_millis(80));
        pacing.sent(2, 1000, start + Duration::from_millis(100));
        // 80 ms was measured, but a frame has now been waited for for 400.
        let measured = pacing.measured(start + Duration::from_millis(500)).unwrap();
        assert_eq!(measured.delay, Duration::from_millis(400));
    }

    #[test]
    fn a_minute_without_frames_is_not_held_against_the_connection() {
        // What a client that rests looks like from here: nothing but time passing.
        let ms = Duration::from_millis;
        let mut now = Instant::now();
        let mut pacing = Steps::new(RateController::new(1600, 1200, 30, now));
        let mut stamp = 0;
        let mut frames = |pacing: &mut Steps, now: &mut Instant| {
            for _ in 0..150 {
                stamp += 1;
                pacing.sent(stamp, 20_000, *now);
                *now += ms(33);
                pacing.shown(stamp, *now);
                assert_eq!(pacing.turn(*now), Turn::Same);
            }
        };
        frames(&mut pacing, &mut now);
        let before = pacing.rate();
        for _ in 0..240 {
            now += ms(250);
            assert_eq!(pacing.turn(now), Turn::Same);
            assert_eq!(pacing.rate(), before);
            assert!(pacing.measured(now).unwrap().delay < ms(100), "nothing is waited for");
        }
        let mut least = before.bitrate;
        for _ in 0..3 {
            frames(&mut pacing, &mut now);
            least = least.min(pacing.rate().bitrate);
        }
        assert_eq!(least, before.bitrate);
        assert!(pacing.rate().frames_per_second >= before.frames_per_second);
    }
}
