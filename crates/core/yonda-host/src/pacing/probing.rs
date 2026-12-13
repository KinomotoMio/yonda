//! Probing: finding out what a path carries by sending it a little more than the video
//! does, for a moment, and seeing how fast that arrives.
//!
//! A pacer that goes by what is arriving learns nothing while little is sent, which on a
//! screen someone works on is most of the time: a rate it had to give up it gets back only
//! as fast as it may raise what it sends. This is what WebRTC puts beside Google Congestion
//! Control for that, and there is no draft for it: it is written from libwebrtc
//! (`modules/congestion_controller/goog_cc/alr_detector.cc`, `probe_controller.cc`,
//! `probe_bitrate_estimator.cc`, `modules/pacing/interval_budget.cc`, read in December
//! 2026), with the values those have when nothing sets them otherwise.
//!
//! Three parts, as there:
//!
//! - [`Limited`] says when less is being sent than may be: when over half a second what
//!   was sent leaves four fifths unused of 65% of what is aimed for, until that falls to
//!   half. WebRTC calls this the application-limited region.
//! - [`Controller`] decides when to probe and at what rate: at 3 and 6 times where a
//!   stream starts; at twice a result that came to seven tenths of what was probed for;
//!   every five seconds while less is sent than may be, at twice what is aimed for; and
//!   at 0.85 of where the rate stood before a fall by a third or more, once the path is
//!   judged normal again within five seconds of that fall, if less was being sent than
//!   might be then or until three seconds before. Never while the path is judged over- or
//!   under-used, nor while loss holds the rate down.
//! - [`Results`] makes a rate of a probe once four fifths of it have arrived: the lesser of
//!   the rate it was sent at and the rate it arrived at, or 0.95 of the latter if that is
//!   under nine tenths of the former, which means the probe filled the path.
//!
//! What is not as there:
//!
//! - WebRTC always sends something, so its account of what was sent is brought up to date
//!   by sending. Here nothing at all is sent while a screen is still, so it is also
//!   brought up to date as time passes.
//! - Probing every five seconds while less is sent than may be is something WebRTC does
//!   when the application asks for it, as it does for a shared screen. Here it is always
//!   part of probing.
//! - WebRTC's controller is told when the network is there and when it is not, and sends
//!   nothing while it is not. Here that is the direct connection, the one thing that
//!   carries datagrams, and no probe is decided on while there is none.
//! - What WebRTC takes from an estimate of the network's state made elsewhere, from the
//!   most its streams are set to use, and from experiments switched on by name, is left out.

use std::time::{Duration, Instant};

use super::Probe;

/// Of what is aimed for, the share that counts as making use of it; the window what was
/// sent is set against; and how much of that window's allowance has to be left over for
/// sending to count as held back by the application, and how little for it to stop.
const USED: f64 = 0.65;
const BUDGET_WINDOW: f64 = 0.5;
const LIMITED_FROM: f64 = 0.80;
const LIMITED_UNTIL: f64 = 0.50;

/// Whether less is being sent than may be: libwebrtc's `AlrDetector`.
pub(super) struct Limited {
    /// Bytes a second that count as making use of what is aimed for.
    target: f64,
    /// Bytes of that left unsent, within one window's worth either way.
    left: f64,
    told: Option<Instant>,
    since: Option<Instant>,
}

impl Limited {
    pub(super) fn new(aimed: f64) -> Self {
        Limited {
            target: aimed * USED / 8.0,
            left: 0.0,
            told: None,
            since: None,
        }
    }

    fn most(&self) -> f64 {
        self.target * BUDGET_WINDOW
    }

    /// What is aimed for, in bits a second, has changed.
    pub(super) fn aim(&mut self, aimed: f64) {
        self.target = aimed * USED / 8.0;
        self.left = self.left.clamp(-self.most(), self.most());
    }

    /// `bytes` were sent, or none and time has passed.
    pub(super) fn sent(&mut self, bytes: usize, now: Instant) {
        // How long the first took to send is not known.
        let Some(before) = self.told.replace(now) else { return };
        let passed = now.saturating_duration_since(before).as_secs_f64();
        self.left = (self.left - bytes as f64).max(-self.most());
        self.left = (self.left + self.target * passed).min(self.most());
        let ratio = if self.most() > 0.0 {
            self.left / self.most()
        } else {
            0.0
        };
        if ratio > LIMITED_FROM && self.since.is_none() {
            self.since = Some(now);
        } else if ratio < LIMITED_UNTIL {
            self.since = None;
        }
    }

    /// Since when, if it is so.
    pub(super) fn since(&self) -> Option<Instant> {
        self.since
    }
}

/// How long a probe's result is waited for before probing counts as over.
const RESULT_WITHIN: Duration = Duration::from_secs(1);
/// A fall to this share or less is a large one; it is probed after if the path is judged
/// normal again within [`DROP_WITHIN`], at [`AFTER_DROP`] of where the rate stood, unless
/// that is not clearly more than what is aimed for by then ([`UNCERTAIN`]), and no more
/// often than every [`BETWEEN_DROP_PROBES`].
const DROP: f64 = 0.66;
const DROP_WITHIN: Duration = Duration::from_secs(5);
const AFTER_DROP: f64 = 0.85;
const UNCERTAIN: f64 = 0.05;
const BETWEEN_DROP_PROBES: Duration = Duration::from_secs(5);
/// Having sent less than might be counts for this long after it stopped being so.
const LIMITED_LATELY: Duration = Duration::from_secs(3);
/// Where a stream starts is probed at these multiples of it, a result is followed up at
/// [`FURTHER`] times itself if it came to [`FURTHER_FROM`] of what was probed for, and
/// while less is sent than may be it is [`LIMITED_SCALE`] times what is aimed for, every
/// [`LIMITED_EVERY`].
const FIRST: f64 = 3.0;
const SECOND: f64 = 6.0;
const FURTHER: f64 = 2.0;
const FURTHER_FROM: f64 = 0.7;
const LIMITED_EVERY: Duration = Duration::from_secs(5);
const LIMITED_SCALE: f64 = 2.0;
/// With loss holding the rate down but letting it rise, no more than this times it.
const LOSS_LIMITED_SCALE: f64 = 1.5;
/// A probe lasts this long at its rate, and is at least this many datagrams.
const LASTS: Duration = Duration::from_millis(15);
const PACKETS: u16 = 5;

/// What holds the rate where it is, which decides whether probing is any use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Held {
    /// What the delay-based estimate allows, with the path judged normal.
    Delay,
    /// The path is judged over- or under-used right now: no probing.
    DelayChanging,
    /// Loss brought the rate down: no probing.
    Loss,
    /// Loss holds it down and is letting it rise.
    LossEasing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    Init,
    Waiting,
    Complete,
}

/// When to probe, and at what rate: libwebrtc's `ProbeController`. Rates in bits a second.
pub(super) struct Controller {
    /// Whether there is anything to send a probe over.
    available: bool,
    start: f64,
    stage: Stage,
    /// A result over this is followed by another probe.
    further_from: f64,
    initiated: Option<Instant>,
    estimate: f64,
    most: f64,
    held: Held,
    limited_since: Option<Instant>,
    limited_until: Option<Instant>,
    dropped: Instant,
    before_drop: f64,
    probed_after_drop: Instant,
    next: u32,
}

impl Controller {
    pub(super) fn new(start: f64, most: f64, now: Instant) -> Self {
        Controller {
            available: false,
            start,
            stage: Stage::Init,
            further_from: f64::INFINITY,
            initiated: None,
            estimate: start,
            most,
            held: Held::Delay,
            limited_since: None,
            limited_until: None,
            dropped: now,
            before_drop: 0.0,
            probed_after_drop: now,
            next: 1,
        }
    }

    /// There is something to send probes over from now on, or there is not any more. The
    /// first time there is, the probes a stream starts with.
    pub(super) fn available(&mut self, available: bool, now: Instant) -> Vec<Probe> {
        self.available = available;
        if !available && self.stage == Stage::Waiting {
            self.complete();
        }
        if available && self.stage == Stage::Init {
            return self.initiate(&[FIRST * self.start, SECOND * self.start], true, now);
        }
        Vec::new()
    }

    /// What is aimed for has changed, or what holds it there has.
    pub(super) fn aim(&mut self, bitrate: f64, held: Held, now: Instant) -> Vec<Probe> {
        self.held = held;
        if bitrate < DROP * self.estimate {
            self.dropped = now;
            self.before_drop = self.estimate;
        }
        self.estimate = bitrate;
        if self.stage == Stage::Waiting && bitrate > self.further_from {
            return self.initiate(&[FURTHER * bitrate], true, now);
        }
        Vec::new()
    }

    /// Since when less is sent than may be, if it is so. `None` until the client has
    /// been heard from, so that a client that says nothing of arrivals is not probed.
    pub(super) fn limited(&mut self, since: Option<Instant>, now: Instant) {
        if self.limited_since.is_some() && since.is_none() {
            self.limited_until = Some(now);
        }
        self.limited_since = since;
    }

    /// The path is judged normal again after having been over-used.
    pub(super) fn recovered(&mut self, now: Instant) -> Vec<Probe> {
        let lately = self
            .limited_until
            .is_some_and(|until| now.saturating_duration_since(until) < LIMITED_LATELY);
        if (self.limited_since.is_none() && !lately) || self.stage != Stage::Complete {
            return Vec::new();
        }
        let suggested = AFTER_DROP * self.before_drop;
        if (1.0 - UNCERTAIN) * suggested > self.estimate
            && now.saturating_duration_since(self.dropped) < DROP_WITHIN
            && now.saturating_duration_since(self.probed_after_drop) > BETWEEN_DROP_PROBES
        {
            self.probed_after_drop = now;
            return self.initiate(&[suggested], false, now);
        }
        Vec::new()
    }

    /// Time has passed.
    pub(super) fn turn(&mut self, now: Instant) -> Vec<Probe> {
        let waited = self
            .initiated
            .is_none_or(|initiated| now.saturating_duration_since(initiated) > RESULT_WITHIN);
        if waited && self.stage == Stage::Waiting {
            self.complete();
        }
        if self.estimate <= 0.0 || self.stage != Stage::Complete {
            return Vec::new();
        }
        let due = self.limited_since.is_some_and(|since| {
            let from = self.initiated.map_or(since, |initiated| initiated.max(since));
            now >= from + LIMITED_EVERY
        });
        if due {
            return self.initiate(&[self.estimate * LIMITED_SCALE], true, now);
        }
        Vec::new()
    }

    fn complete(&mut self) {
        self.stage = Stage::Complete;
        self.further_from = f64::INFINITY;
    }

    fn initiate(&mut self, bitrates: &[f64], mut further: bool, now: Instant) -> Vec<Probe> {
        if !self.available {
            return Vec::new();
        }
        let mut most = self.most;
        match self.held {
            Held::DelayChanging | Held::Loss => return Vec::new(),
            Held::LossEasing => most = most.min(self.estimate * LOSS_LIMITED_SCALE),
            Held::Delay => {}
        }
        let mut probes = Vec::new();
        for &bitrate in bitrates {
            let bitrate = if bitrate >= most {
                further = false;
                most
            } else {
                bitrate
            };
            probes.push(Probe {
                cluster: self.next,
                bitrate: bitrate.round() as u32,
                bytes: (bitrate * LASTS.as_secs_f64() / 8.0).round() as u32,
                packets: PACKETS,
            });
            self.next = self.next.wrapping_add(1);
        }
        self.initiated = Some(now);
        if further {
            self.stage = Stage::Waiting;
            self.further_from = f64::from(probes.last().map_or(0, |probe| probe.bitrate)) * FURTHER_FROM;
        } else {
            self.complete();
        }
        probes
    }
}

/// Of a probe, how much has to have arrived, in datagrams and in bytes, to make a rate of.
const ENOUGH: f64 = 0.80;
/// Arriving more than this many times faster than it was sent is not believed.
const FASTER_AT_MOST: f64 = 2.0;
/// Arriving at less than this of the rate it was sent at, the probe filled the path, and
/// what to send is [`FILL`] of the rate it arrived at.
const UNFILLED_FROM: f64 = 0.9;
const FILL: f64 = 0.95;
/// A probe whose datagrams were sent, or arrived, further apart than this in all is not one.
const WITHIN: Duration = Duration::from_secs(1);
/// Probes kept at once: more than are ever on their way.
const KEPT: usize = 8;

struct Cluster {
    number: u32,
    least_packets: u16,
    least_bytes: u32,
    /// Datagrams handed over and not yet said to have arrived: which, when, their bytes.
    on_their_way: Vec<(u16, Instant, u32)>,
    first_sent: Option<Instant>,
    last_sent: Option<Instant>,
    last_sent_bytes: u32,
    first_arrived_us: Option<u64>,
    last_arrived_us: Option<u64>,
    first_arrived_bytes: u32,
    bytes: u64,
    arrived: u16,
}

/// What probes found: libwebrtc's `ProbeBitrateEstimator`.
#[derive(Default)]
pub(super) struct Results {
    clusters: Vec<Cluster>,
}

impl Results {
    /// A probe was asked for.
    pub(super) fn asked(&mut self, probe: &Probe) {
        if self.clusters.len() >= KEPT {
            self.clusters.remove(0);
        }
        self.clusters.push(Cluster {
            number: probe.cluster,
            least_packets: probe.packets,
            least_bytes: probe.bytes,
            on_their_way: Vec::new(),
            first_sent: None,
            last_sent: None,
            last_sent_bytes: 0,
            first_arrived_us: None,
            last_arrived_us: None,
            first_arrived_bytes: 0,
            bytes: 0,
            arrived: 0,
        });
    }

    /// One of its datagrams was handed to the connection.
    pub(super) fn sent(&mut self, cluster: u32, index: u16, bytes: u32, now: Instant) {
        if let Some(cluster) = self.clusters.iter_mut().find(|kept| kept.number == cluster) {
            cluster.on_their_way.push((index, now, bytes));
        }
    }

    /// One of its datagrams arrived, by the client's clock. The rate the probe comes to in
    /// bits a second, once enough of it has arrived.
    pub(super) fn arrived(&mut self, cluster: u32, index: u16, client_us: u64) -> Option<f64> {
        let cluster = self.clusters.iter_mut().find(|kept| kept.number == cluster)?;
        let at = cluster.on_their_way.iter().position(|&(sent, _, _)| sent == index)?;
        let (_, sent, bytes) = cluster.on_their_way.swap_remove(at);
        if cluster.first_sent.is_none_or(|first| sent < first) {
            cluster.first_sent = Some(sent);
        }
        if cluster.last_sent.is_none_or(|last| sent > last) {
            cluster.last_sent = Some(sent);
            cluster.last_sent_bytes = bytes;
        }
        if cluster.first_arrived_us.is_none_or(|first| client_us < first) {
            cluster.first_arrived_us = Some(client_us);
            cluster.first_arrived_bytes = bytes;
        }
        if cluster.last_arrived_us.is_none_or(|last| client_us > last) {
            cluster.last_arrived_us = Some(client_us);
        }
        cluster.bytes += u64::from(bytes);
        cluster.arrived += 1;

        if f64::from(cluster.arrived) < (f64::from(cluster.least_packets) * ENOUGH).floor()
            || (cluster.bytes as f64) < f64::from(cluster.least_bytes) * ENOUGH
        {
            return None;
        }
        let sending = cluster.last_sent?.saturating_duration_since(cluster.first_sent?);
        let arriving = Duration::from_micros(cluster.last_arrived_us? - cluster.first_arrived_us?);
        if sending.is_zero() || sending > WITHIN || arriving.is_zero() || arriving > WITHIN {
            return None;
        }
        // How long the last took to send, and the first to arrive, is in neither time.
        let sent_rate = (cluster.bytes - u64::from(cluster.last_sent_bytes)) as f64 * 8.0 / sending.as_secs_f64();
        let arrived_rate =
            (cluster.bytes - u64::from(cluster.first_arrived_bytes)) as f64 * 8.0 / arriving.as_secs_f64();
        if arrived_rate / sent_rate > FASTER_AT_MOST {
            return None;
        }
        Some(if arrived_rate < UNFILLED_FROM * sent_rate {
            FILL * arrived_rate
        } else {
            sent_rate.min(arrived_rate)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);

    #[test]
    fn less_is_being_sent_than_may_be_when_most_of_what_is_allowed_is_left_over() {
        let began = Instant::now();
        // 65% of 2 Mbit/s is 162 500 bytes a second: at thirty frames a second, 5 417 each.
        let mut limited = Limited::new(2_000_000.0);
        let mut at = began;
        let mut run = |limited: &mut Limited, frames: u32, bytes: usize| {
            for _ in 0..frames {
                at += 33 * MS;
                limited.sent(bytes, at);
            }
        };
        // Sending all of what is aimed for leaves nothing over.
        run(&mut limited, 60, 8_333);
        assert_eq!(limited.since(), None);
        // A tenth of it leaves most of it, within half a second.
        run(&mut limited, 60, 800);
        assert!(limited.since().is_some());
        // Half of it is still not making use of it: it takes more than 65% to end this.
        run(&mut limited, 60, 4_000);
        assert!(limited.since().is_some());
        run(&mut limited, 60, 8_333);
        assert_eq!(limited.since(), None);
        // And nothing sent at all is seen as time passes.
        for _ in 0..4 {
            at += 250 * MS;
            limited.sent(0, at);
        }
        assert!(limited.since().is_some());
    }

    fn rates(probes: &[Probe]) -> Vec<u32> {
        probes.iter().map(|probe| probe.bitrate).collect()
    }

    #[test]
    fn a_stream_starts_with_two_probes_and_follows_up_a_result_that_came_close() {
        let began = Instant::now();
        let mut controller = Controller::new(1_000_000.0, 20_000_000.0, began);
        // Nothing until there is something to send it over, and then at once; only once.
        assert_eq!(controller.turn(began), []);
        let first = controller.available(true, began);
        assert_eq!(controller.available(false, began), []);
        assert_eq!(controller.available(true, began), []);
        let mut controller = Controller::new(1_000_000.0, 20_000_000.0, began);
        assert_eq!(controller.available(true, began), first);
        assert_eq!(rates(&first), [3_000_000, 6_000_000]);
        // Fifteen milliseconds of each, in five datagrams at least.
        assert_eq!((first[0].bytes, first[0].packets), (5_625, 5));
        assert_ne!(first[0].cluster, first[1].cluster);
        // Under seven tenths of the last probe: not followed up.
        assert_eq!(controller.aim(3_000_000.0, Held::Delay, began + 100 * MS), []);
        // Over it: twice that, and again, until the most worth sending is what is probed.
        assert_eq!(
            rates(&controller.aim(5_000_000.0, Held::Delay, began + 120 * MS)),
            [10_000_000]
        );
        assert_eq!(
            rates(&controller.aim(9_000_000.0, Held::Delay, began + 200 * MS)),
            [18_000_000]
        );
        assert_eq!(
            rates(&controller.aim(15_000_000.0, Held::Delay, began + 300 * MS)),
            [20_000_000]
        );
        assert_eq!(controller.aim(19_000_000.0, Held::Delay, began + 400 * MS), []);
    }

    #[test]
    fn while_less_is_sent_than_may_be_it_probes_every_five_seconds_at_twice_the_rate() {
        let began = Instant::now();
        let mut controller = Controller::new(1_000_000.0, 20_000_000.0, began);
        controller.available(true, began);
        // No result within a second: the first probes are over.
        assert_eq!(controller.turn(began + 2 * 1000 * MS), []);
        // Not while as much is sent as may be.
        assert_eq!(controller.turn(began + 60 * 1000 * MS), []);
        let since = began + 60 * 1000 * MS;
        controller.limited(Some(since), since);
        assert_eq!(controller.turn(since + 4_900 * MS), []);
        assert_eq!(rates(&controller.turn(since + 5_000 * MS)), [2_000_000]);
        // The next is five seconds after that one, result or none.
        assert_eq!(controller.turn(since + 6_100 * MS), []);
        assert_eq!(controller.turn(since + 9_900 * MS), []);
        assert_eq!(rates(&controller.turn(since + 10_000 * MS)), [2_000_000]);
        // Not while the path is judged over-used, nor while loss holds the rate down;
        // and with loss easing, no more than half as much again.
        controller.aim(1_000_000.0, Held::DelayChanging, since + 11_000 * MS);
        assert_eq!(controller.turn(since + 15_100 * MS), []);
        controller.aim(1_000_000.0, Held::Loss, since + 15_200 * MS);
        assert_eq!(controller.turn(since + 15_300 * MS), []);
        controller.aim(1_000_000.0, Held::LossEasing, since + 15_400 * MS);
        assert_eq!(rates(&controller.turn(since + 15_500 * MS)), [1_500_000]);
        // And not while there is nothing to send a probe over.
        controller.aim(1_000_000.0, Held::Delay, since + 16_000 * MS);
        controller.available(false, since + 16_000 * MS);
        assert_eq!(controller.turn(since + 30_000 * MS), []);
        controller.available(true, since + 31_000 * MS);
        assert_eq!(rates(&controller.turn(since + 31_100 * MS)), [2_000_000]);
    }

    #[test]
    fn after_a_large_fall_while_little_was_sent_it_probes_for_most_of_what_it_had() {
        let began = Instant::now();
        let mut controller = Controller::new(1_000_000.0, 20_000_000.0, began);
        controller.available(true, began);
        controller.turn(began + 2_000 * MS);
        let at = began + 30_000 * MS;
        controller.aim(8_000_000.0, Held::Delay, at);
        controller.limited(Some(at), at);
        // A fall to under two thirds, and the path judged normal again a second later.
        controller.aim(400_000.0, Held::DelayChanging, at + 1_000 * MS);
        controller.aim(400_000.0, Held::Delay, at + 1_900 * MS);
        assert_eq!(rates(&controller.recovered(at + 2_000 * MS)), [6_800_000]);
        // Not again within five seconds, whatever falls.
        controller.aim(8_000_000.0, Held::Delay, at + 3_000 * MS);
        controller.aim(400_000.0, Held::Delay, at + 3_100 * MS);
        assert_eq!(controller.recovered(at + 3_200 * MS), []);
        // Not for a small fall, and not more than five seconds after a large one.
        controller.aim(8_000_000.0, Held::Delay, at + 20_000 * MS);
        controller.aim(6_000_000.0, Held::Delay, at + 21_000 * MS);
        assert_eq!(controller.recovered(at + 21_100 * MS), []);
        controller.aim(400_000.0, Held::Delay, at + 30_000 * MS);
        assert_eq!(controller.recovered(at + 35_100 * MS), []);
        // And not when as much was being sent as might be, then and for three seconds before.
        controller.limited(None, at + 40_000 * MS);
        controller.aim(8_000_000.0, Held::Delay, at + 50_000 * MS);
        controller.aim(400_000.0, Held::Delay, at + 50_100 * MS);
        assert_eq!(controller.recovered(at + 50_200 * MS), []);
    }

    /// A probe of ten datagrams of 1200 bytes sent 2 ms apart, arriving `apart` apart.
    fn probed(apart: Duration, lost: &[u16]) -> Vec<Option<f64>> {
        let began = Instant::now();
        let mut results = Results::default();
        results.asked(&Probe {
            cluster: 4,
            bitrate: 4_800_000,
            bytes: 9_000,
            packets: 5,
        });
        (0..10u16)
            .map(|index| {
                results.sent(4, index, 1200, began + 2 * MS * u32::from(index));
                if lost.contains(&index) {
                    return None;
                }
                results.arrived(4, index, 5_000_000 + (apart * u32::from(index)).as_micros() as u64)
            })
            .collect()
    }

    #[test]
    fn a_probe_comes_to_the_rate_it_arrived_at_once_enough_of_it_has() {
        // Arriving as sent: the rate it was sent at, 1200 bytes every 2 ms, and nothing is
        // said until four fifths of the bytes asked for are there.
        let found = probed(2 * MS, &[]);
        assert!(found[..5].iter().all(Option::is_none), "{found:?}");
        assert_eq!(found[9].map(|rate| rate.round()), Some(4_800_000.0));
        // Arriving half as fast: the path was filled, and 0.95 of that is what to send.
        let found = probed(4 * MS, &[]);
        assert_eq!(found[9].map(|rate| rate.round()), Some(2_280_000.0));
        // Some lost: still a rate, of what arrived.
        let found = probed(4 * MS, &[3]);
        assert_eq!(found[9].map(|rate| rate.round()), Some(2_026_667.0));
        // Arriving all at once, as after being held up: not believed.
        let found = probed(Duration::from_micros(100), &[]);
        assert!(found.iter().all(Option::is_none), "{found:?}");
        // And a datagram of a probe never asked for, or said to arrive twice, is nothing.
        let mut results = Results::default();
        assert_eq!(results.arrived(9, 0, 1), None);
    }
}
