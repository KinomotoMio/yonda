//! The `gcc` strategy: Google Congestion Control, the part of it that estimates what a path
//! carries.
//!
//! Written from `draft-ietf-rmcat-gcc-02` (Holmer, Lundin, Carlucci, De Cicco, Mascolo; July
//! 2016, expired), section by section: the arrival-time model and pre-filtering (5.1, 5.2),
//! the arrival-time filter (5.3), the over-use detector (5.4), the rate control (5.5) and
//! the loss-based control (6). A group of packets is a frame here: the client says when
//! each arrived whole, by its own clock, and the time between two arrivals is set against
//! the time between the two frames being handed to the connection.
//!
//! The draft takes groups to be of even size, as a sender that spreads packets out makes
//! them, and its filter has one state. Frames are not: a frame after a still picture is a
//! hundred times the one before, and takes that much longer to arrive on any path. So the
//! filter here is the one the draft's earlier versions describe and the implementation its
//! authors maintain still has (libwebrtc, `modules/remote_bitrate_estimator/overuse_estimator.cc`),
//! which estimates two things: how much later a group arrives for each byte it is larger,
//! and how much later for no such reason. The second is what the detector looks at.
//!
//! Elsewhere too, where the draft gives no value or that implementation does otherwise,
//! this follows the implementation (`overuse_estimator.h`, `overuse_detector.cc`,
//! `aimd_rate_control.cc` there, and `goog_cc/link_capacity_estimator.cc`, read in December
//! 2026). Each such place:
//!
//! - The detector compares the estimate times the number of deltas so far, up to 60, with
//!   the threshold. The draft compares the estimate itself, which a path would have to add
//!   12.5 ms of delay with every frame to exceed.
//! - The threshold adapts by 0.0087 upward and 0.039 downward. The draft recommends 0.01
//!   and 0.00018; both can be set. A step counts at most 100 ms.
//! - Over-use is declared on the second sample over the threshold at the earliest, the
//!   first counting for half its period.
//! - The filter starts as that implementation's does, averages its noise with a coefficient
//!   of 0.01 for the first 300 deltas and 0.002 after, over the least period of the last 60
//!   deltas, and leaves the noise alone while the detector says anything but normal.
//! - After a decrease, another follows no sooner than one round trip, held between 10 and
//!   200 ms, unless what arrives is under half the estimate. The draft does not say.
//! - The estimate is not raised past 1.5 times what arrives plus 10 kbit/s (the draft: 1.5
//!   times), and the additive increase is by the second, not by the update, of at least
//!   4000 bit/s a second.
//! - Whether the estimate is near where it last had to come down is judged by libwebrtc's
//!   estimator of that level, with its normalised deviation. The draft describes the same
//!   thing (an average with factor 0.95, three deviations) without the arithmetic.
//! - What arrives is measured over half a second, the short end of the draft's half to
//!   one, and not at all before there has been that much.
//!
//! And where the draft leaves something open that had to be chosen here:
//!
//! - The loss-based estimate starts at the most worth sending, so that it binds only after
//!   loss, and when more than a tenth is lost it comes down from what is being sent. Loss
//!   is judged once a second, and once twenty packets were expected.
//!
//! What this is not, by itself: the whole of what WebRTC runs. An over-use found while
//! little is being sent brings the estimate down to 0.85 of that little, and from there it
//! climbs 8% a second and never past one and a half times what arrives. WebRTC has probing
//! for that, which is here too and is asked for with `probing=1`: see [`super::probing`].
//! A probe's result is taken as WebRTC takes it: it becomes the estimate, unless the path
//! is judged over-used at that moment. A probe's datagrams are not counted in what
//! arrives, nor timed for the delay model, as WebRTC's are.
//!
//! It never stops a stream, makes nothing of a frame being left out, and while it hears
//! nothing of arrivals it changes nothing.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use super::controller::MIN_BITRATE;
use super::probing::{Controller, Held, Limited, Results};
use super::{Measured, Pacer, Probe, Rate, Turn};
use crate::trace::trace;

/// Frames handed over within this of each other, or arriving within it having caught up,
/// are one group. Milliseconds.
const BURST: f64 = 5.0;
/// The filter to begin with: milliseconds later for each byte more, the error of that
/// and of the offset, how much each may drift from one delta to the next, and the noise.
const SLOPE0: f64 = 8.0 / 512.0;
const ERROR0: [[f64; 2]; 2] = [[100.0, 0.0], [0.0, 1e-1]];
const DRIFT: [f64; 2] = [1e-13, 1e-3];
const VARIANCE0: f64 = 50.0;
const CHI_EARLY: f64 = 0.01;
const CHI: f64 = 0.002;
const EARLY: u32 = 300;
const PERIODS_KEPT: usize = 60;
const DELTAS_SCALED: u32 = 60;
const DELTAS_COUNTED: u32 = 1000;
/// The detector's threshold to begin with and its limits, and how long over it is over-use.
/// Milliseconds.
const THRESHOLD0: f64 = 12.5;
const THRESHOLD_LEAST: f64 = 6.0;
const THRESHOLD_MOST: f64 = 600.0;
const OVERUSE_TIME: f64 = 10.0;
/// The threshold does not follow an estimate further off than this.
const ADAPT_WITHIN: f64 = 15.0;
const ADAPT_STEP_MOST: f64 = 100.0;
/// Over how long what arrives is measured: the short end of what the draft recommends, so
/// that after a still picture it is soon a measure of what is being sent now.
const WINDOW: Duration = Duration::from_millis(500);
/// The round trip assumed until one is measured.
const ROUND_TRIP: Duration = Duration::from_millis(200);
/// How often loss is judged, and the fewest packets it is judged on.
const LOSS_EVERY: Duration = Duration::from_secs(1);
const LOSS_PACKETS: u32 = 20;
/// What a packet is taken to hold, for counting them. Bytes.
const PACKET: usize = 1200;

/// What the detector makes of the path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Usage {
    Normal,
    Over,
    Under,
}

/// The arrival-time filter: how much later each group arrives than the one before, split
/// into what its size explains and what it does not, with the jitter taken out.
struct Filter {
    /// Milliseconds later for each byte a group is larger than the one before: one over
    /// what the path carries.
    slope: f64,
    /// Milliseconds later for no such reason: the draft's m(i). Growing, a queue is.
    offset: f64,
    previous_offset: f64,
    error: [[f64; 2]; 2],
    noise: f64,
    variance: f64,
    deltas: u32,
    periods: VecDeque<f64>,
}

impl Filter {
    fn new() -> Self {
        Filter {
            slope: SLOPE0,
            offset: 0.0,
            previous_offset: 0.0,
            error: ERROR0,
            noise: 0.0,
            variance: VARIANCE0,
            deltas: 0,
            periods: VecDeque::new(),
        }
    }

    /// Takes in two groups that arrived `arrival` milliseconds apart, were handed over
    /// `period` milliseconds apart, and differ by `bytes` in size. Returns the offset.
    fn update(&mut self, arrival: f64, period: f64, bytes: f64, usage: Usage) -> f64 {
        if self.periods.len() >= PERIODS_KEPT {
            self.periods.pop_front();
        }
        let least = self.periods.iter().copied().fold(period, f64::min);
        self.periods.push_back(period);
        self.deltas = (self.deltas + 1).min(DELTAS_COUNTED);

        self.error[0][0] += DRIFT[0];
        self.error[1][1] += DRIFT[1];
        // Quicker to follow when what it said is being taken back.
        if (usage == Usage::Over && self.offset < self.previous_offset)
            || (usage == Usage::Under && self.offset > self.previous_offset)
        {
            self.error[1][1] += 10.0 * DRIFT[1];
        }
        let h = [bytes, 1.0];
        let e = self.error;
        let eh = [e[0][0] * h[0] + e[0][1] * h[1], e[1][0] * h[0] + e[1][1] * h[1]];
        let residual = (arrival - period) - self.slope * h[0] - self.offset;

        // A frame that is very late, as a keyframe is, does not fit the noise it is taken
        // to be, and counts for no more than three deviations of it.
        if usage == Usage::Normal {
            let most = 3.0 * self.variance.sqrt();
            let within = residual.clamp(-most, most);
            let chi = if self.deltas > EARLY { CHI } else { CHI_EARLY };
            let beta = (1.0 - chi).powf(least * 30.0 / 1000.0);
            self.noise = beta * self.noise + (1.0 - beta) * within;
            self.variance = (beta * self.variance + (1.0 - beta) * (self.noise - within).powi(2)).max(1.0);
        }

        let denominator = self.variance + h[0] * eh[0] + h[1] * eh[1];
        let k = [eh[0] / denominator, eh[1] / denominator];
        let ikh = [[1.0 - k[0] * h[0], -k[0] * h[1]], [-k[1] * h[0], 1.0 - k[1] * h[1]]];
        self.error = [
            [
                e[0][0] * ikh[0][0] + e[1][0] * ikh[0][1],
                e[0][1] * ikh[0][0] + e[1][1] * ikh[0][1],
            ],
            [
                e[0][0] * ikh[1][0] + e[1][0] * ikh[1][1],
                e[0][1] * ikh[1][0] + e[1][1] * ikh[1][1],
            ],
        ];
        self.slope += k[0] * residual;
        self.previous_offset = self.offset;
        self.offset += k[1] * residual;
        self.offset
    }
}

/// The over-use detector of section 5.4, with its adaptive threshold.
struct Detector {
    threshold: f64,
    up: f64,
    down: f64,
    /// For how long the estimate has been over the threshold, and for how many samples.
    over_for: Option<f64>,
    over_count: u32,
    previous: f64,
    usage: Usage,
    adapted: Option<Instant>,
}

impl Detector {
    fn new(up: f64, down: f64) -> Self {
        Detector {
            threshold: THRESHOLD0,
            up,
            down,
            over_for: None,
            over_count: 0,
            previous: 0.0,
            usage: Usage::Normal,
            adapted: None,
        }
    }

    fn detect(&mut self, estimate: f64, period: f64, deltas: u32, now: Instant) -> Usage {
        if deltas < 2 {
            return Usage::Normal;
        }
        let scaled = f64::from(deltas.min(DELTAS_SCALED)) * estimate;
        if scaled > self.threshold {
            // Taken to have been over for half the time since the sample before.
            let over_for = self.over_for.map_or(period / 2.0, |over_for| over_for + period);
            self.over_for = Some(over_for);
            self.over_count += 1;
            if over_for > OVERUSE_TIME && self.over_count > 1 && estimate >= self.previous {
                self.over_for = Some(0.0);
                self.over_count = 0;
                self.usage = Usage::Over;
            }
        } else {
            self.over_for = None;
            self.over_count = 0;
            self.usage = if scaled < -self.threshold {
                Usage::Under
            } else {
                Usage::Normal
            };
        }
        self.previous = estimate;
        self.adapt(scaled, now);
        self.usage
    }

    fn adapt(&mut self, scaled: f64, now: Instant) {
        let last = self.adapted.replace(now).unwrap_or(now);
        // Not to a spike, as a sudden drop in what the path carries makes.
        if scaled.abs() > self.threshold + ADAPT_WITHIN {
            return;
        }
        let k = if scaled.abs() < self.threshold {
            self.down
        } else {
            self.up
        };
        let step = (now.saturating_duration_since(last).as_secs_f64() * 1000.0).min(ADAPT_STEP_MOST);
        self.threshold += k * (scaled.abs() - self.threshold) * step;
        self.threshold = self.threshold.clamp(THRESHOLD_LEAST, THRESHOLD_MOST);
    }
}

/// Where the estimate last had to come down, and how much that level varies: what tells
/// "far from convergence" from "near" in section 5.5. In kbit/s, as libwebrtc keeps it.
struct Capacity {
    estimate: Option<f64>,
    deviation: f64,
}

impl Capacity {
    fn bounds(&self) -> Option<(f64, f64)> {
        let estimate = self.estimate?;
        let deviation = 3.0 * (self.deviation * estimate).sqrt();
        Some(((estimate - deviation).max(0.0), estimate + deviation))
    }

    fn came_down_at(&mut self, bits_per_second: f64) {
        const ALPHA: f64 = 0.05;
        let sample = bits_per_second / 1000.0;
        let estimate = self
            .estimate
            .map_or(sample, |estimate| (1.0 - ALPHA) * estimate + ALPHA * sample);
        self.estimate = Some(estimate);
        let error = estimate - sample;
        self.deviation = ((1.0 - ALPHA) * self.deviation + ALPHA * error * error / estimate.max(1.0)).clamp(0.4, 2.5);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Hold,
    Increase,
    Decrease,
}

/// The rate control of section 5.5: the delay-based estimate of what the path carries,
/// `A_hat`, in bits a second.
struct RateControl {
    estimate: f64,
    least: f64,
    most: f64,
    state: State,
    changed: Option<Instant>,
    capacity: Capacity,
    /// What was last measured to arrive, for when there is no fresh measure.
    arriving: f64,
    backoff: f64,
    round_trip: Duration,
}

impl RateControl {
    fn time_to_reduce_further(&self, now: Instant, arriving: f64) -> bool {
        let interval = self
            .round_trip
            .clamp(Duration::from_millis(10), Duration::from_millis(200));
        self.changed
            .is_none_or(|changed| now.saturating_duration_since(changed) >= interval)
            || arriving < 0.5 * self.estimate
    }

    fn set(&mut self, estimate: f64, now: Instant) {
        self.estimate = estimate.clamp(self.least, self.most);
        self.changed = Some(now);
    }

    /// One update: `usage` moves the state, and the state moves the estimate.
    fn update(&mut self, usage: Usage, arriving: Option<f64>, now: Instant) {
        let arriving = arriving
            .inspect(|&fresh| self.arriving = fresh)
            .unwrap_or(self.arriving);
        self.state = match (usage, self.state) {
            (Usage::Normal, State::Hold) => {
                self.changed = Some(now);
                State::Increase
            }
            (Usage::Normal, state) => state,
            (Usage::Over, _) => State::Decrease,
            (Usage::Under, _) => State::Hold,
        };
        // So that the estimate does not run away from what is actually being sent.
        let limit = 1.5 * arriving + 10_000.0;
        let mut next = None;
        match self.state {
            State::Hold => {}
            State::Increase => {
                if self
                    .capacity
                    .bounds()
                    .is_some_and(|(_, upper)| arriving / 1000.0 > upper)
                {
                    self.capacity.estimate = None;
                }
                if self.estimate < limit {
                    let since = self
                        .changed
                        .map(|changed| now.saturating_duration_since(changed).as_secs_f64());
                    let increase = if self.capacity.estimate.is_some() {
                        self.near_capacity_increase() * since.unwrap_or(0.0)
                    } else {
                        let eta = 1.08f64.powf(since.map_or(1.0, |since| since.min(1.0)));
                        (self.estimate * (eta - 1.0)).max(1000.0)
                    };
                    next = Some((self.estimate + increase).min(limit));
                }
                self.changed = Some(now);
            }
            State::Decrease => {
                let mut lower = self.backoff * arriving;
                if lower > self.estimate
                    && let Some(capacity) = self.capacity.estimate
                {
                    lower = self.backoff * capacity * 1000.0;
                }
                // Never upward on over-use.
                if lower < self.estimate {
                    next = Some(lower);
                }
                if self
                    .capacity
                    .bounds()
                    .is_some_and(|(least, _)| arriving / 1000.0 < least)
                {
                    self.capacity.estimate = None;
                }
                self.capacity.came_down_at(arriving);
                // On hold until what has queued up has drained.
                self.state = State::Hold;
                self.changed = Some(now);
            }
        }
        if let Some(next) = next {
            self.estimate = next.clamp(self.least, self.most);
        }
    }

    /// Bits a second gained each second near where the estimate last came down: half a
    /// packet for every response time, which is a round trip and 100 ms for the detector.
    fn near_capacity_increase(&self) -> f64 {
        let bits_per_frame = self.estimate / 30.0;
        let packets_per_frame = (bits_per_frame / (PACKET as f64 * 8.0)).ceil().max(1.0);
        let packet = bits_per_frame / packets_per_frame;
        let response = self.round_trip.as_secs_f64() + 0.1;
        (0.5 * packet / response).max(4000.0)
    }
}

/// The loss-based control of section 6: `As_hat`, in bits a second.
struct LossControl {
    estimate: f64,
    since: Option<Instant>,
    expected: u32,
    lost: u32,
    /// Whether the last thing loss did to the estimate was to bring it down.
    falling: bool,
}

impl LossControl {
    /// Judges what was lost since the last time, if it is time. `sending` is what is being
    /// sent, `most` the most worth sending.
    fn judge(&mut self, sending: f64, most: f64, now: Instant) {
        let since = *self.since.get_or_insert(now);
        if now.saturating_duration_since(since) < LOSS_EVERY || self.expected + self.lost < LOSS_PACKETS {
            return;
        }
        let ratio = f64::from(self.lost) / f64::from(self.expected + self.lost);
        if ratio > 0.10 {
            self.estimate = self.estimate.min(sending) * (1.0 - 0.5 * ratio);
            self.falling = true;
            trace!(
                "gcc: {:.1}% lost, loss-based estimate {:.0}",
                ratio * 100.0,
                self.estimate
            );
        } else if ratio < 0.02 {
            self.estimate = (self.estimate * 1.05).min(most);
            self.falling = false;
        }
        (self.since, self.expected, self.lost) = (Some(now), 0, 0);
    }
}

#[derive(Clone, Copy)]
struct Flight {
    timestamp_us: u64,
    sent: Instant,
    bytes: usize,
}

/// Frames taken as one for timing: when the first and the last of them were handed over,
/// when the last arrived by the client's clock, and their bytes.
#[derive(Clone, Copy)]
struct Group {
    first_sent: Instant,
    sent: Instant,
    arrived_us: u64,
    bytes: usize,
}

/// Probing, for a pacer that was asked for it: what WebRTC puts beside the estimator so
/// that a rate given up while little was being sent is found again. See [`super::probing`].
struct Probing {
    limited: Limited,
    controller: Controller,
    results: Results,
    /// Probes decided on and not yet handed over to be sent.
    wanted: Vec<Probe>,
    /// What the controller was last told is aimed for, and what holds it there.
    told: Option<(u32, Held)>,
}

impl Probing {
    fn want(&mut self, probes: Vec<Probe>) {
        for probe in probes {
            trace!(
                "gcc: probing at {} bit/s, {} bytes (probe {})",
                probe.bitrate, probe.bytes, probe.cluster
            );
            self.results.asked(&probe);
            self.wanted.push(probe);
        }
    }
}

/// See the module.
pub(super) struct Gcc {
    in_flight: VecDeque<Flight>,
    /// The newest frame the client has said arrived. Older ones said to after it are out of
    /// order, and the arrival-time model takes no account of them.
    newest_arrived: Option<u64>,
    current: Option<Group>,
    previous: Option<Group>,
    filter: Filter,
    detector: Detector,
    control: RateControl,
    loss: LossControl,
    /// When what arrived was heard of, and its bytes, for the last [`WINDOW`].
    arrived: VecDeque<(Instant, usize)>,
    first_arrived: Option<Instant>,
    handed_over: VecDeque<(Instant, usize)>,
    round_trip: Option<Duration>,
    shown_after: Option<Duration>,
    /// What the encoder was last told to aim for.
    said: Rate,
    probing: Option<Probing>,
    /// The path has just been judged normal after being judged under-used, which is how
    /// an over-use ends: the moment a probe may be asked for.
    recovered: bool,
}

fn milliseconds(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

fn packets(bytes: usize) -> u32 {
    bytes.div_ceil(PACKET).max(1) as u32
}

impl Gcc {
    /// Starting at `start` bits a second and never past `most`, both within what is ever
    /// sent; `backoff` is the draft's beta, `up` and `down` its K_u and K_d. With
    /// `probing`, it also probes, once it is told there is a direct connection.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn new(
        frames: u32,
        start: u32,
        most: u32,
        backoff: f64,
        up: f64,
        down: f64,
        probing: bool,
        now: Instant,
    ) -> Self {
        let least = f64::from(MIN_BITRATE);
        let most = f64::from(most).max(least);
        let start = f64::from(start).clamp(least, most);
        let probing = probing.then(|| Probing {
            limited: Limited::new(start),
            controller: Controller::new(start, most, now),
            results: Results::default(),
            wanted: Vec::new(),
            told: None,
        });
        Gcc {
            in_flight: VecDeque::new(),
            newest_arrived: None,
            current: None,
            previous: None,
            filter: Filter::new(),
            detector: Detector::new(up, down),
            control: RateControl {
                estimate: start,
                least,
                most,
                state: State::Hold,
                changed: None,
                capacity: Capacity {
                    estimate: None,
                    deviation: 0.4,
                },
                arriving: start,
                backoff,
                round_trip: ROUND_TRIP,
            },
            loss: LossControl {
                estimate: most,
                since: None,
                expected: 0,
                lost: 0,
                falling: false,
            },
            arrived: VecDeque::new(),
            first_arrived: None,
            handed_over: VecDeque::new(),
            round_trip: None,
            shown_after: None,
            said: Rate {
                bitrate: start as u32,
                frames_per_second: frames,
            },
            probing,
            recovered: false,
        }
    }

    /// Bits a second arriving, once enough has been seen to say.
    fn arriving(&mut self, now: Instant) -> Option<f64> {
        while self
            .arrived
            .front()
            .is_some_and(|&(when, _)| now.saturating_duration_since(when) > WINDOW)
        {
            self.arrived.pop_front();
        }
        if now.saturating_duration_since(self.first_arrived?) < WINDOW {
            return None;
        }
        let bytes: usize = self.arrived.iter().map(|&(_, bytes)| bytes).sum();
        Some(bytes as f64 * 8.0 / WINDOW.as_secs_f64())
    }

    /// Puts a frame that arrived in its group, and when that closes a group, runs the
    /// filter and the detector on it and the one before.
    fn time(&mut self, sent: Instant, arrived_us: u64, bytes: usize, now: Instant) {
        let group = Group {
            first_sent: sent,
            sent,
            arrived_us,
            bytes,
        };
        let Some(current) = &mut self.current else {
            self.current = Some(group);
            return;
        };
        let inter_arrival = (arrived_us as f64 - current.arrived_us as f64) / 1000.0;
        let inter_departure = milliseconds(sent.saturating_duration_since(current.sent));
        let together = milliseconds(sent.saturating_duration_since(current.first_sent)) <= BURST;
        // Held up and let go at once, as after an outage: not a queue building.
        let caught_up = inter_arrival < BURST && inter_arrival - inter_departure < 0.0;
        if together || caught_up {
            current.sent = sent;
            current.arrived_us = current.arrived_us.max(arrived_us);
            current.bytes += bytes;
            return;
        }
        let finished = *current;
        self.current = Some(group);
        if let Some(before) = self.previous.replace(finished) {
            let period = milliseconds(finished.sent.saturating_duration_since(before.sent));
            let arrival = (finished.arrived_us as f64 - before.arrived_us as f64) / 1000.0;
            let larger = finished.bytes as f64 - before.bytes as f64;
            let estimate = self.filter.update(arrival, period, larger, self.detector.usage);
            let was = self.detector.usage;
            let usage = self.detector.detect(estimate, period, self.filter.deltas, now);
            self.recovered |= was == Usage::Under && usage == Usage::Normal;
            if usage != was {
                trace!(
                    "gcc: {usage:?} (estimate {estimate:.3} ms over {} deltas, threshold {:.1})",
                    self.filter.deltas, self.detector.threshold
                );
            }
        }
    }

    /// Brings the estimates up to date and says what to aim for, if that has changed by
    /// enough to be worth telling an encoder.
    fn decide(&mut self, now: Instant) -> Option<Rate> {
        let arriving = self.arriving(now);
        let before = self.control.estimate;
        if self.detector.usage == Usage::Over {
            match arriving {
                Some(arriving) if self.control.time_to_reduce_further(now, arriving) => {
                    self.control.update(Usage::Over, Some(arriving), now);
                }
                Some(_) => {}
                None if self.control.time_to_reduce_further(now, before / 2.0 - 1.0) => {
                    self.control.set(before / 2.0, now);
                }
                None => {}
            }
        } else {
            self.control.update(self.detector.usage, arriving, now);
        }
        if self.control.estimate < before {
            trace!(
                "gcc: over-use, {before:.0} -> {:.0} (arriving {:?})",
                self.control.estimate,
                arriving.map(|arriving| arriving as u64)
            );
        }
        let sending = self.control.estimate.min(self.loss.estimate);
        self.loss.judge(sending, self.control.most, now);
        self.aim(now)
    }

    /// What to aim for as the estimates stand, if that has changed by enough to be worth
    /// telling an encoder; and the probing is told of it either way.
    fn aim(&mut self, now: Instant) -> Option<Rate> {
        let bitrate = self
            .control
            .estimate
            .min(self.loss.estimate)
            .clamp(self.control.least, self.control.most) as u32;
        if let Some(probing) = &mut self.probing {
            let held = if self.detector.usage != Usage::Normal {
                Held::DelayChanging
            } else if self.loss.estimate >= self.control.estimate {
                Held::Delay
            } else if self.loss.falling {
                Held::Loss
            } else {
                Held::LossEasing
            };
            if probing.told != Some((bitrate, held)) {
                probing.told = Some((bitrate, held));
                probing.limited.aim(f64::from(bitrate));
                let further = probing.controller.aim(f64::from(bitrate), held, now);
                probing.want(further);
            }
        }
        // An encoder is not told of every quarter of a percent.
        if bitrate.abs_diff(self.said.bitrate) < self.said.bitrate / 32 {
            return None;
        }
        self.said.bitrate = bitrate;
        Some(self.said)
    }
}

impl Pacer for Gcc {
    fn rate(&self) -> Rate {
        self.said
    }

    fn sent(&mut self, timestamp_us: u64, bytes: usize, now: Instant) -> Option<Rate> {
        // A client that reports nothing must not make these grow without end.
        if self.in_flight.len() >= 600 {
            self.in_flight.pop_front();
        }
        self.in_flight.push_back(Flight {
            timestamp_us,
            sent: now,
            bytes,
        });
        while self
            .handed_over
            .front()
            .is_some_and(|&(when, _)| now.saturating_duration_since(when) > WINDOW)
        {
            self.handed_over.pop_front();
        }
        self.handed_over.push_back((now, bytes));
        if let Some(probing) = &mut self.probing {
            probing.limited.sent(bytes, now);
        }
        None
    }

    fn arrived(&mut self, timestamp_us: u64, client_us: u64, now: Instant) -> Option<Rate> {
        if self.newest_arrived.is_some_and(|newest| timestamp_us <= newest) {
            return None;
        }
        let flight = *self
            .in_flight
            .iter()
            .find(|flight| flight.timestamp_us == timestamp_us)?;
        self.newest_arrived = Some(timestamp_us);
        // What was handed over before it will not be heard of in order any more.
        while self
            .in_flight
            .front()
            .is_some_and(|front| front.timestamp_us < timestamp_us)
        {
            self.in_flight.pop_front();
        }

        let took = now.saturating_duration_since(flight.sent);
        let round_trip = self
            .round_trip
            .map_or(took, |smoothed| smoothed.mul_f64(0.875) + took.mul_f64(0.125));
        self.round_trip = Some(round_trip);
        self.control.round_trip = round_trip;

        self.first_arrived.get_or_insert(now);
        self.arrived.push_back((now, flight.bytes));
        self.loss.expected += packets(flight.bytes);

        self.time(flight.sent, client_us, flight.bytes, now);
        let rate = self.decide(now);
        let recovered = std::mem::take(&mut self.recovered);
        if let Some(probing) = &mut self.probing {
            probing.controller.limited(probing.limited.since(), now);
            if recovered {
                let after = probing.controller.recovered(now);
                probing.want(after);
            }
        }
        rate
    }

    fn incomplete(&mut self, timestamp_us: Option<u64>, received: u16, pieces: u16, now: Instant) -> Option<Rate> {
        let known = timestamp_us
            .and_then(|timestamp_us| self.in_flight.iter().find(|flight| flight.timestamp_us == timestamp_us));
        match (pieces, known) {
            (0, Some(flight)) => self.loss.lost += packets(flight.bytes),
            // Nothing of it arrived, and which it was is not known: taken to be the size
            // of the frames that are arriving.
            (0, None) => {
                let frames = self.arrived.len().max(1);
                let bytes: usize = self.arrived.iter().map(|&(_, bytes)| bytes).sum();
                self.loss.lost += packets(bytes / frames);
            }
            (pieces, _) => {
                self.loss.lost += u32::from(pieces.saturating_sub(received));
                self.loss.expected += u32::from(received);
            }
        }
        self.decide(now)
    }

    fn shown(&mut self, timestamp_us: u64, now: Instant) -> Option<Rate> {
        while let Some(&flight) = self.in_flight.front() {
            if flight.timestamp_us > timestamp_us {
                break;
            }
            self.in_flight.pop_front();
            if flight.timestamp_us == timestamp_us {
                let took = now.saturating_duration_since(flight.sent);
                self.shown_after = Some(
                    self.shown_after
                        .map_or(took, |smoothed| smoothed.mul_f64(0.875) + took.mul_f64(0.125)),
                );
            }
        }
        None
    }

    fn left_out(&mut self, _now: Instant) -> Option<Rate> {
        None
    }

    fn turn(&mut self, now: Instant) -> Turn {
        if let Some(probing) = &mut self.probing {
            probing.limited.sent(0, now);
            // Not before the client has said anything of arrivals: one that never does
            // would be sent probes it says nothing of either.
            if self.first_arrived.is_some() {
                probing.controller.limited(probing.limited.since(), now);
            }
            let due = probing.controller.turn(now);
            probing.want(due);
        }
        Turn::Same
    }

    fn direct(&mut self, connected: bool, now: Instant) -> Option<Rate> {
        if let Some(probing) = &mut self.probing {
            let first = probing.controller.available(connected, now);
            probing.want(first);
        }
        None
    }

    fn probes(&mut self, _now: Instant) -> Vec<Probe> {
        self.probing
            .as_mut()
            .map_or_else(Vec::new, |probing| std::mem::take(&mut probing.wanted))
    }

    fn probe_sent(&mut self, cluster: u32, index: u16, bytes: u32, now: Instant) {
        if let Some(probing) = &mut self.probing {
            probing.results.sent(cluster, index, bytes, now);
            probing.limited.sent(bytes as usize, now);
        }
    }

    fn probe_arrived(&mut self, cluster: u32, index: u16, client_us: u64, now: Instant) -> Option<Rate> {
        let found = self.probing.as_mut()?.results.arrived(cluster, index, client_us)?;
        // A probe's result is not taken while the path is judged over-used.
        if self.detector.usage == Usage::Over {
            return None;
        }
        trace!(
            "gcc: probe {cluster} found {found:.0} bit/s, was at {:.0}",
            self.control.estimate
        );
        self.control.set(found, now);
        // What loss allowed is no reason to hold back what was just seen to arrive.
        self.loss.estimate = self.loss.estimate.max(self.control.estimate);
        self.aim(now)
    }

    fn stopped(&self) -> bool {
        false
    }

    fn measured(&self, now: Instant) -> Option<Measured> {
        let delay = self.shown_after.or(self.round_trip)?;
        let bytes: usize = self
            .handed_over
            .iter()
            .filter(|&&(when, _)| now.saturating_duration_since(when) <= WINDOW)
            .map(|&(_, bytes)| bytes)
            .sum();
        let sending = (bytes as f64 * 8.0 / WINDOW.as_secs_f64()) as u64;
        Some(Measured {
            delay,
            sending: sending.min(u64::from(u32::MAX)) as u32,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);

    fn gcc(start: u32, most: u32) -> Gcc {
        Gcc::new(30, start, most, 0.85, 0.0087, 0.039, false, Instant::now())
    }

    /// A path with a bottleneck: so many bits a second, a queue in front of it, and a
    /// delay each way. Frames go in at thirty a second, each the size the pacer's rate
    /// gives unless `frame` says otherwise, and the pacer hears of each arrival one delay
    /// after it.
    struct Path {
        began: Instant,
        delay: Duration,
        /// When the bottleneck has passed on everything it was given so far.
        free: Instant,
        /// Arrivals the pacer has yet to hear of: when it will, the frame, the client's clock.
        heard: VecDeque<(Instant, u64, u64)>,
        /// The same of a probe's datagrams: when, the probe, which of it, the client's clock.
        probed: Vec<(Instant, u32, u16, u64)>,
        /// The rate of each probe asked for, in the second it was.
        probes: Vec<(usize, u32)>,
        frame: u64,
        jitter: u64,
        /// What the pacer aimed for at the end of each second.
        rates: Vec<u32>,
        /// The longest a frame took to arrive, in each second.
        slowest: Vec<Duration>,
    }

    impl Path {
        fn new(delay: Duration) -> Self {
            let began = Instant::now();
            Path {
                began,
                delay,
                free: began,
                heard: VecDeque::new(),
                probed: Vec::new(),
                probes: Vec::new(),
                frame: 0,
                jitter: 12345,
                rates: Vec::new(),
                slowest: Vec::new(),
            }
        }

        /// Runs `seconds` more. `capacity` is the bottleneck's bits a second and whether it
        /// passes anything at all, at so many seconds in; `bytes` is each frame's size
        /// given the rate aimed for.
        fn run(
            &mut self,
            pacer: &mut Gcc,
            seconds: u64,
            capacity: impl Fn(f64) -> (f64, bool),
            bytes: impl Fn(u32, f64) -> usize,
        ) {
            for _ in 0..seconds * 30 {
                let now = self.began + Duration::from_micros(self.frame * 33_333);
                let at = now.duration_since(self.began).as_secs_f64();
                while self.heard.front().is_some_and(|&(when, _, _)| when <= now) {
                    let (when, frame, client_us) = self.heard.pop_front().unwrap();
                    pacer.arrived(frame, client_us, when);
                }
                self.probed.sort_by_key(|&(when, ..)| when);
                while self.probed.first().is_some_and(|&(when, ..)| when <= now) {
                    let (when, cluster, index, client_us) = self.probed.remove(0);
                    pacer.probe_arrived(cluster, index, client_us, when);
                }
                // A probe's datagrams go through the same bottleneck, each when the ones
                // before would have left at the probe's rate, as a session sends them.
                pacer.turn(now);
                for probe in pacer.probes(now) {
                    self.probes.push((at as usize, probe.bitrate));
                    let size = (probe.bitrate as usize / 8 / 500).clamp(200, 1200);
                    let (mut sent, mut index) = (0usize, 0u16);
                    while sent < probe.bytes as usize || index < probe.packets {
                        let leaves = now + Duration::from_secs_f64(sent as f64 * 8.0 / f64::from(probe.bitrate));
                        pacer.probe_sent(probe.cluster, index, size as u32, leaves);
                        let (bits_per_second, open) = capacity(leaves.duration_since(self.began).as_secs_f64());
                        if open {
                            self.free =
                                leaves.max(self.free) + Duration::from_secs_f64(size as f64 * 8.0 / bits_per_second);
                            let arrives = self.free + self.delay;
                            let client_us = arrives.duration_since(self.began).as_micros() as u64 + 777_000_000;
                            self.probed
                                .push((arrives + self.delay, probe.cluster, index, client_us));
                        }
                        sent += size;
                        index += 1;
                    }
                }
                let size = bytes(pacer.rate().bitrate, at);
                pacer.sent(self.frame, size, now);
                let (bits_per_second, open) = capacity(at);
                let mut starts = now.max(self.free);
                // Held where it is until the path passes things again.
                while !capacity(starts.duration_since(self.began).as_secs_f64()).1 {
                    starts += 10 * MS;
                }
                let _ = open;
                self.free = starts + Duration::from_secs_f64(size as f64 * 8.0 / bits_per_second);
                // A little jitter, the same every run.
                self.jitter = self
                    .jitter
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                let arrives = self.free + self.delay + Duration::from_micros((self.jitter >> 33) % 3000);
                let took = arrives.duration_since(now);
                let second = at as usize;
                if self.slowest.len() <= second {
                    self.slowest.resize(second + 1, Duration::ZERO);
                    self.rates.resize(second + 1, 0);
                }
                self.slowest[second] = self.slowest[second].max(took);
                self.rates[second] = pacer.rate().bitrate;
                // The client's clock starts somewhere of its own.
                let client_us = arrives.duration_since(self.began).as_micros() as u64 + 777_000_000;
                self.heard.push_back((arrives + self.delay, self.frame, client_us));
                self.frame += 1;
            }
        }
    }

    /// An encoder that produces what it is asked for.
    fn as_asked(rate: u32, _at: f64) -> usize {
        (rate / 8 / 30) as usize
    }

    #[test]
    fn finds_what_a_path_carries_and_keeps_its_queue_short() {
        let mut pacer = gcc(2_000_000, 20_000_000);
        let mut path = Path::new(20 * MS);
        path.run(&mut pacer, 60, |_| (4_000_000.0, true), as_asked);
        // It climbs 8% a second, so it is there after ten seconds, and then stays about it.
        assert!(path.rates[4] > 2_500_000, "{:?}", path.rates);
        let settled = &path.rates[20..];
        let mean = settled.iter().map(|&rate| u64::from(rate)).sum::<u64>() / settled.len() as u64;
        assert!((3_000_000..=4_200_000).contains(&mean), "{mean}: {:?}", path.rates);
        assert!(settled.iter().all(|&rate| rate > 2_400_000), "{:?}", path.rates);
        // What queues when it oversteps is found and drained: frames do not arrive later
        // and later.
        let slowest = path.slowest[20..].iter().max().unwrap();
        assert!(*slowest < 400 * MS, "{:?}", path.slowest);
    }

    #[test]
    fn comes_down_when_a_path_carries_less_and_goes_back_up_when_it_carries_more() {
        let mut pacer = gcc(2_000_000, 20_000_000);
        let mut path = Path::new(20 * MS);
        let capacity = |at: f64| {
            (
                if (40.0..70.0).contains(&at) {
                    1_500_000.0
                } else {
                    6_000_000.0
                },
                true,
            )
        };
        path.run(&mut pacer, 130, capacity, as_asked);
        assert!(path.rates[38] > 4_000_000, "{:?}", path.rates);
        // Within five seconds of the path narrowing it is under what the path carries.
        assert!(path.rates[45] < 1_500_000, "{:?}", path.rates);
        // What queued before it noticed drains at the 15% it then holds back.
        assert!(
            path.slowest[60..70].iter().all(|slowest| *slowest < 200 * MS),
            "{:?}",
            path.slowest
        );
        // And an 8% a second later it is back.
        assert!(path.rates[125] > 4_000_000, "{:?}", path.rates);
    }

    #[test]
    fn half_a_second_of_nothing_getting_through_is_not_taken_for_a_narrower_path() {
        let mut pacer = gcc(2_000_000, 20_000_000);
        let mut path = Path::new(20 * MS);
        let capacity = |at: f64| (8_000_000.0, !(30.0..30.5).contains(&at));
        // At a rate the path has room for, as when the screen decides how much is sent.
        let bytes = |rate: u32, _: f64| (rate.min(4_000_000) / 8 / 30) as usize;
        path.run(&mut pacer, 40, capacity, bytes);
        let before = path.rates[29];
        assert!(path.slowest[30] > 400 * MS, "the outage was felt: {:?}", path.slowest);
        // What was held up arrives at once when the path lets go: a burst, and no queue.
        let after = path.rates[31..36].iter().min().unwrap();
        assert!(
            f64::from(*after) > 0.8 * f64::from(before),
            "{before} before, {after} after: {:?}",
            path.rates
        );
    }

    #[test]
    fn holds_what_it_found_while_little_is_being_sent() {
        let mut pacer = gcc(2_000_000, 20_000_000);
        let mut path = Path::new(20 * MS);
        // A screen as a desktop is: frames of every size while something moves, and after
        // twenty seconds only a cursor blinking and a clock, until it moves again at fifty.
        let bytes = |rate: u32, at: f64| {
            let varying = ((at * 30.0) as u64).wrapping_mul(2654435761) % 1000;
            if (20.0..50.0).contains(&at) {
                200 + varying as usize * 3
            } else {
                (rate / 8 / 30) as usize * (500 + varying as usize) / 1000
            }
        };
        path.run(&mut pacer, 60, |_| (8_000_000.0, true), bytes);
        let found = path.rates[19];
        assert!(found > 3_000_000, "{:?}", path.rates);
        // Not raised on no evidence, and not let fall for want of it.
        assert!(
            path.rates[20..50].iter().all(|&rate| rate.abs_diff(found) < found / 8),
            "{:?}",
            path.rates
        );
        // What it does badly, as the draft has it and without what WebRTC adds to it: the
        // screen moves again, the first frames overstep the path, and it comes down to
        // 0.85 of what was arriving, which is still mostly the still picture. From there
        // it is 8% a second back. Kept as it is, so that mending it is a decision.
        assert!(path.rates[50] < found / 2, "{:?}", path.rates);
        assert!(path.rates[59] > path.rates[50] * 18 / 10, "{:?}", path.rates);
    }

    fn probing(start: u32, most: u32) -> Gcc {
        let now = Instant::now();
        let mut pacer = Gcc::new(30, start, most, 0.85, 0.0087, 0.039, true, now);
        pacer.direct(true, now);
        pacer
    }

    #[test]
    fn with_probing_it_finds_what_a_path_carries_in_its_first_second() {
        let mut pacer = probing(2_000_000, 20_000_000);
        let mut path = Path::new(20 * MS);
        path.run(&mut pacer, 30, |_| (8_000_000.0, true), as_asked);
        // 6 and 12 Mbit/s are probed for at once; the second fills the path and says so.
        assert_eq!(path.probes[..2], [(0, 6_000_000), (0, 12_000_000)], "{:?}", path.probes);
        assert!((6_500_000..=8_000_000).contains(&path.rates[0]), "{:?}", path.rates);
        // Where the estimator alone is after a second: 8% up.
        let mut alone = gcc(2_000_000, 20_000_000);
        let mut same = Path::new(20 * MS);
        same.run(&mut alone, 30, |_| (8_000_000.0, true), as_asked);
        assert!(same.rates[0] < 2_500_000, "{:?}", same.rates);
        assert!(same.probes.is_empty());
        // And it stays about there, with the queue short.
        let settled = &path.rates[5..];
        assert!(
            settled.iter().all(|&rate| (4_500_000..=8_400_000).contains(&rate)),
            "{:?}",
            path.rates
        );
        assert!(
            path.slowest[5..].iter().all(|slowest| *slowest < 400 * MS),
            "{:?}",
            path.slowest
        );
    }

    #[test]
    fn with_probing_what_was_given_up_while_little_was_sent_is_found_again() {
        // The same screen as the test before the last: moving, still for half a minute,
        // moving again, on a path that carries 8 Mbit/s.
        let bytes = |rate: u32, at: f64| {
            let varying = ((at * 30.0) as u64).wrapping_mul(2654435761) % 1000;
            if (20.0..50.0).contains(&at) {
                200 + varying as usize * 3
            } else {
                (rate / 8 / 30) as usize * (500 + varying as usize) / 1000
            }
        };
        let mut pacer = probing(2_000_000, 20_000_000);
        let mut path = Path::new(20 * MS);
        path.run(&mut pacer, 70, |_| (8_000_000.0, true), bytes);
        // While it is still, less is sent than may be, and it probes every five seconds.
        let while_still = path
            .probes
            .iter()
            .filter(|&&(second, _)| (26..50).contains(&second))
            .count();
        assert!(while_still >= 4, "{:?}", path.probes);
        // The estimator alone holds what it had through the still half minute and gives two
        // thirds of it up when the screen moves again. With a probe every five seconds
        // saying what the path carries, it is there when the screen moves, or back within
        // six seconds, and stays.
        let back = path.rates[50..56].iter().position(|&rate| rate > 5_000_000);
        assert!(back.is_some(), "{:?} {:?}", path.rates, path.probes);
        assert!(
            path.rates[56..].iter().all(|&rate| rate > 3_500_000),
            "{:?}",
            path.rates
        );
    }

    #[test]
    fn with_probing_a_narrow_few_seconds_while_the_screen_is_still_cost_seconds() {
        // A screen that is nearly still, on a path that carries 8 Mbit/s and for three
        // seconds less than even that takes.
        let capacity = |at: f64| {
            let narrow = (30.0..33.0).contains(&at);
            (if narrow { 50_000.0 } else { 8_000_000.0 }, true)
        };
        let bytes = |rate: u32, at: f64| {
            if at < 15.0 {
                (rate / 8 / 30) as usize
            } else {
                300 + ((at * 30.0) as u64).wrapping_mul(2654435761) as usize % 200
            }
        };
        let mut alone = gcc(2_000_000, 20_000_000);
        let mut path = Path::new(20 * MS);
        path.run(&mut alone, 60, capacity, bytes);
        let mut pacer = probing(2_000_000, 20_000_000);
        let mut probed = Path::new(20 * MS);
        probed.run(&mut pacer, 60, capacity, bytes);
        if std::env::var_os("SHOW").is_some() {
            eprintln!("{:?}\n{:?}\n{:?}", path.rates, probed.rates, probed.probes);
        }
        // Both come down to what was arriving, which is the little that was being sent.
        assert!(path.rates[33] < 1_000_000, "{:?}", path.rates);
        assert!(
            probed.rates[30..34].iter().any(|&rate| rate < 1_000_000),
            "{:?}",
            probed.rates
        );
        // The estimator alone stays there: it may not aim past one and a half times what
        // arrives, and little is being sent.
        assert!(
            path.rates[40..].iter().all(|&rate| rate < 1_500_000),
            "{:?}",
            path.rates
        );
        // With probing it is back as soon as the path is judged normal again, which here
        // is six seconds after it widens (what queued has to drain, and the estimate of
        // the delay to settle): a probe at twice what it aims for, each result followed by
        // the next probe, six of them within the second.
        assert!(
            probed.rates[41..].iter().all(|&rate| rate > 5_000_000),
            "{:?} {:?}",
            probed.rates,
            probed.probes
        );
    }

    #[test]
    fn with_probing_a_path_that_carries_less_is_not_talked_up() {
        let mut pacer = probing(2_000_000, 20_000_000);
        let mut path = Path::new(20 * MS);
        let capacity = |at: f64| (if at < 30.0 { 8_000_000.0 } else { 1_500_000.0 }, true);
        // A screen that is still from the twentieth second on: probes go out every five
        // seconds, and after the thirtieth they find the narrower path.
        let bytes = |rate: u32, at: f64| {
            if at < 20.0 { (rate / 8 / 30) as usize } else { 600 }
        };
        path.run(&mut pacer, 60, capacity, bytes);
        assert!(path.rates[28] > 5_000_000, "{:?}", path.rates);
        assert!(
            path.rates[40..].iter().all(|&rate| rate <= 1_600_000),
            "{:?} {:?}",
            path.rates,
            path.probes
        );
    }

    #[test]
    fn loss_over_a_tenth_brings_the_rate_down_and_under_a_fiftieth_lets_it_back() {
        let began = Instant::now();
        let mut pacer = gcc(4_000_000, 4_000_000);
        let frame = |pacer: &mut Gcc, number: u64, lost: bool| {
            let now = began + Duration::from_millis(number * 33);
            pacer.sent(number, 12_000, now);
            if lost {
                pacer.incomplete(Some(number), 8, 10, now + 30 * MS);
            } else {
                pacer.arrived(number, number * 33_000, now + 30 * MS);
            }
        };
        // Every fifth frame loses two of its ten pieces: a twenty-fifth of all, which is
        // between the two limits, and changes nothing.
        for number in 0..150 {
            frame(&mut pacer, number, number % 5 == 0);
        }
        assert_eq!(pacer.rate().bitrate, 4_000_000);
        // Every frame loses two of ten: a fifth, and each second takes a tenth off.
        for number in 150..240 {
            frame(&mut pacer, number, true);
        }
        let lowered = pacer.rate().bitrate;
        assert!((2_700_000..3_500_000).contains(&lowered), "{lowered}");
        // Nothing lost: a twentieth more each second, as far as the most worth sending.
        for number in 240..600 {
            frame(&mut pacer, number, false);
        }
        assert_eq!(pacer.rate().bitrate, 4_000_000);
    }

    #[test]
    fn the_detector_wants_delay_to_keep_growing_and_its_threshold_follows_what_it_sees() {
        let began = Instant::now();
        let at = |sample: u32| began + Duration::from_millis(u64::from(sample) * 33);
        let mut detector = Detector::new(0.0087, 0.039);
        // One sample tells nothing.
        assert_eq!(detector.detect(5.0, 33.0, 1, at(0)), Usage::Normal);
        // Over the threshold once is not over-use; twice, and still growing, is.
        assert_eq!(detector.detect(0.5, 33.0, 60, at(1)), Usage::Normal);
        assert_eq!(detector.detect(0.6, 33.0, 60, at(2)), Usage::Over);
        // Neither was near enough the threshold for it to follow.
        assert_eq!(detector.threshold, THRESHOLD0);
        // Back inside, it is over no more; far enough under, a queue is draining.
        assert_eq!(detector.detect(0.01, 33.0, 60, at(3)), Usage::Normal);
        assert_eq!(detector.detect(-0.5, 33.0, 60, at(4)), Usage::Under);
        // The threshold comes down towards quiet, and no lower than its limit.
        for sample in 5..400 {
            detector.detect(0.0, 33.0, 60, at(sample));
        }
        assert_eq!(detector.threshold, THRESHOLD_LEAST);
        // And goes up with jitter that keeps it busy, without following a spike.
        for sample in 400..500 {
            detector.detect(0.25, 33.0, 60, at(sample));
        }
        assert!(detector.threshold > 10.0, "{}", detector.threshold);
        let before = detector.threshold;
        detector.detect(5.0, 33.0, 60, at(500));
        assert_eq!(detector.threshold, before);
    }

    #[test]
    fn frames_said_to_have_arrived_out_of_order_or_never_sent_change_nothing() {
        let began = Instant::now();
        let mut pacer = gcc(2_000_000, 8_000_000);
        for number in 0..10u64 {
            pacer.sent(number, 8_000, began + Duration::from_millis(number * 33));
        }
        pacer.arrived(5, 500_000, began + 400 * MS);
        assert_eq!(pacer.newest_arrived, Some(5));
        assert_eq!(pacer.arrived(3, 510_000, began + 410 * MS), None);
        assert_eq!(pacer.arrived(99, 520_000, began + 420 * MS), None);
        assert_eq!(pacer.newest_arrived, Some(5));
        assert_eq!(pacer.arrived.len(), 1);
        // It says nothing of a stream it has heard nothing of.
        assert!(gcc(2_000_000, 8_000_000).measured(began).is_none());
        assert!(pacer.measured(began + 430 * MS).is_some());
    }
}
