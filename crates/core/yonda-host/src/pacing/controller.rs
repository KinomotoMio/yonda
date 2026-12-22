//! The rate half of the `steps` strategy: how many bits and frames a second, from how late
//! frames are arriving.
//!
//! Nobody is asked for a bitrate, a frame rate or a resolution. The client says when each
//! frame was shown; the time that took, less the least it has recently taken, is time spent
//! waiting in a queue somewhere along the way. A queue that grows means more is being sent
//! than the connection carries, so less is sent; one that stays empty while the stream is
//! actually using its allowance means there may be room for more.
//!
//! When there is too little to go round, the picture stays sharp and gets less frequent:
//! this is for reading text, not for watching motion.

use std::time::{Duration, Instant};

use super::Rate;
use crate::trace::trace;

pub(super) const MIN_BITRATE: u32 = 250_000;
pub(super) const MAX_BITRATE: u32 = 40_000_000;
/// The most a person may ask to have held: what a wired network carries without noticing.
pub(super) const MOST_HELD: u32 = 100_000_000;
pub(super) const START_BITRATE: u32 = 2_000_000;
/// Frames shown this soon after being sent came over a local network. Such a one carries
/// this much, and to wait until the screen has moved for long enough to show it is to have
/// everything that moves before that blurred: a screen that is worked on rests between.
const NEAR: Duration = Duration::from_millis(30);
const NEAR_BITRATE: u32 = 16_000_000;
/// So many frames say how long the path takes.
const FIRST_REPORTS: u32 = 3;
/// Bits per pixel per frame: the most worth sending, and the least that keeps a screen
/// readable. A screen full of text needs half the first; one that moves all over, a video
/// or a game, uses all of it to stay at thirty frames a second, and where the connection
/// has the room there is no reason to hold it back.
pub(super) const GENEROUS: f64 = 0.2;
pub(super) const FRUGAL: f64 = 0.02;
/// Bits per pixel per frame before there are more than [`PLENTY`] frames a second: they make
/// motion smoother and nothing easier to read, so they are for what each frame can spare.
const SMOOTH: f64 = 0.05;
const PLENTY: u32 = 30;

/// Queueing delay above which the stream is asking too much, and far too much.
const TOO_LATE: Duration = Duration::from_millis(100);
const FAR_TOO_LATE: Duration = Duration::from_millis(400);
/// Queueing delay below which the connection is keeping up.
const ON_TIME: Duration = Duration::from_millis(40);
/// Bits a second that hardly any path is too narrow for.
const LITTLE: u32 = 1_000_000;
/// How long the least delay seen is trusted as what the path itself takes.
const BASELINE_AGE: Duration = Duration::from_secs(15);
/// How long frames may go on arriving late, at a rate the connection has shown it carries,
/// before less is sent. A wireless network delays everything by a tenth or a fifth of a
/// second for a second or two, every few seconds, whatever is sent over it.
const BOUT: Duration = Duration::from_secs(4);

/// A little less is being sent, to see whether frames get any less late for it.
struct Trial {
    since: Instant,
    /// How late they were, and what was being sent.
    was: Duration,
    rate: u32,
}

pub(super) struct RateController {
    /// The person chose the rate: it is measured against, and left alone.
    held: bool,
    pixels: f64,
    most_frames: u32,
    ceiling: u32,
    bitrate: u32,
    /// Until the connection has objected once, its capacity is unknown and worth finding fast.
    probing: bool,
    /// The rate at which the connection last objected: below it there is known to be room.
    /// And when: what a connection could not carry a while ago says little about now.
    objected_at: u32,
    objected_when: Instant,
    /// The most that has lately been sent in a second with everything arriving on time.
    /// Frames that are late while no more than this is being sent are not late because of
    /// what is sent, unless it goes on.
    proven: u32,
    late_since: Option<Instant>,
    /// Whether anything was late in the current second.
    late: bool,
    /// The least lateness in the current stretch of time, the one before and the one
    /// before that; and for how many stretches in a row it has grown as a queue grows.
    lateness: [Option<Duration>; 3],
    lateness_since: Instant,
    growing: u32,
    trial: Option<Trial>,
    /// The most frames a second at which the encoder has managed to stay within the bitrate.
    /// A picture that changes all over cannot be squeezed below some size per frame, and
    /// then fewer frames is the only way to send less.
    frames_within_reach: u32,
    /// How many frames a second of the size they lately had leave room to spare. A picture
    /// of which little changes needs far less a frame than one that is all new.
    frames_that_fit: u32,
    /// The least delay in the current stretch of time, and in the one before it.
    least: [Option<Duration>; 2],
    least_since: Instant,
    /// When a frame last came through without waiting.
    prompt: Option<Instant>,
    /// Since when the least has been looked for on this path. It takes a few seconds of
    /// frames, large and small, before it says what the path takes.
    path_since: Instant,
    /// How many frames have been reported on it.
    path_reports: u32,
    /// The rate before the path was taken for a local network, if it was.
    ventured_from: Option<u32>,
    /// The delay evened out, and when it was last added to.
    smoothed: Option<(Duration, Instant)>,
    changed: Instant,
    /// When the rate last went down.
    lowered: Instant,
    on_time_since: Option<Instant>,
    /// Bytes sent in the current second, and in the last whole one; and the same for bytes
    /// the client has said arrived, which under strain is what the connection carries.
    sent: u64,
    sent_last: u64,
    arrived: u64,
    arrived_last: u64,
    frames: u64,
    frames_last: u64,
    /// The largest frame sent in the current second, and in the last whole one.
    largest: u64,
    largest_last: u64,
    sent_since: Instant,
    traced: Instant,
    /// For the trace: what the reports since the last line were like.
    reports: Reports,
    /// The least bits per pixel per frame that keeps a screen readable.
    frugal: f64,
}

/// Reports over a second or so: how many, the least, the sum and the most of their delays,
/// and how many came together with the one before, as they do when something on the way
/// holds them and lets them go in batches.
#[derive(Default)]
struct Reports {
    count: u32,
    together: u32,
    least: Option<Duration>,
    sum: Duration,
    most: Duration,
    last: Option<Instant>,
}

impl Reports {
    fn note(&mut self, delay: Duration, now: Instant) {
        self.count += 1;
        if self
            .last
            .is_some_and(|last| now.duration_since(last) < Duration::from_millis(2))
        {
            self.together += 1;
        }
        self.least = Some(self.least.map_or(delay, |least| least.min(delay)));
        self.sum += delay;
        self.most = self.most.max(delay);
        self.last = Some(now);
    }
}

impl RateController {
    pub fn new(width: u32, height: u32, most_frames: u32, now: Instant) -> Self {
        Self::tuned(width, height, most_frames, START_BITRATE, GENEROUS, FRUGAL, now)
    }

    /// As [`RateController::new`], starting at `start` bits a second and sending between
    /// `frugal` and `generous` bits per pixel per frame.
    pub fn tuned(
        width: u32,
        height: u32,
        most_frames: u32,
        start: u32,
        generous: f64,
        frugal: f64,
        now: Instant,
    ) -> Self {
        let most_frames = most_frames.clamp(1, 60);
        let pixels = f64::from(width) * f64::from(height);
        let ceiling = ((pixels * f64::from(most_frames) * generous) as u32).clamp(MIN_BITRATE * 4, MAX_BITRATE);
        RateController {
            held: false,
            pixels,
            most_frames,
            ceiling,
            bitrate: start.clamp(MIN_BITRATE, ceiling),
            probing: true,
            objected_at: ceiling,
            objected_when: now,
            // Nothing is known yet; this much is ventured, and the first frames are not
            // held against it. A connection that carries less lets it be seen soon enough.
            proven: start.clamp(MIN_BITRATE, ceiling),
            late_since: None,
            late: false,
            lateness: [None; 3],
            lateness_since: now,
            growing: 0,
            trial: None,
            frames_within_reach: most_frames,
            frames_that_fit: 0,
            least: [None, None],
            least_since: now,
            path_since: now,
            path_reports: 0,
            prompt: None,
            ventured_from: None,
            smoothed: None,
            changed: now,
            lowered: now,
            on_time_since: None,
            sent: 0,
            sent_last: 0,
            arrived: 0,
            arrived_last: 0,
            frames: 0,
            frames_last: 0,
            largest: 0,
            largest_last: 0,
            sent_since: now,
            traced: now,
            reports: Reports::default(),
            frugal,
        }
    }

    /// A controller that holds to what the person asked for, whatever the connection does.
    /// It still measures, so they can see what their choice costs.
    pub fn holding(bitrate: u32, frames_per_second: u32, now: Instant) -> Self {
        let mut controller = RateController::new(1, 1, frames_per_second, now);
        controller.held = true;
        controller.bitrate = bitrate.clamp(MIN_BITRATE, MOST_HELD);
        controller
    }

    pub fn rate(&self) -> Rate {
        if self.held {
            return Rate {
                bitrate: self.bitrate,
                frames_per_second: self.most_frames,
            };
        }
        Rate {
            bitrate: self.bitrate,
            frames_per_second: self.frames(),
        }
    }

    fn frames(&self) -> u32 {
        self.frames_for(self.bitrate)
            .max(self.frames_that_fit)
            .min(self.frames_within_reach)
    }

    /// Bits a second actually handed to the connection lately, which the encoder may not
    /// have managed to keep to what it was asked for.
    pub fn sending(&self) -> u32 {
        (self.sent_last * 8).min(u64::from(u32::MAX)) as u32
    }

    /// How long the path itself takes, there and back: the least a frame has lately taken.
    pub fn path(&self) -> Duration {
        self.least.iter().flatten().min().copied().unwrap_or(Duration::ZERO)
    }

    /// The connection stopped taking what was sent, nothing more was sent until what was
    /// already on its way had arrived, and `carried` bits a second got through meanwhile
    /// (`None` if too little arrived to tell). That is what a path that went away and came
    /// back another looks like, so nothing known about the old one is kept: this starts
    /// well under what got through and looks for the new capacity quickly.
    pub fn restart(&mut self, carried: Option<u32>, now: Instant) -> Option<Rate> {
        if self.held {
            self.changed = now;
            self.smoothed = None;
            return None;
        }
        let known = carried.map_or(self.bitrate / 2, |carried| (f64::from(carried) * 0.7) as u32);
        // What got through is the best there is to go on about what the connection carries
        // now: with that, it is approached with care; without, it has to be looked for.
        match carried.filter(|&carried| carried >= MIN_BITRATE) {
            Some(carried) => {
                self.probing = false;
                self.objected_at = carried.min(self.ceiling);
                self.objected_when = now;
            }
            None => {
                self.probing = true;
                self.objected_at = self.ceiling;
            }
        }
        self.growing = 0;
        self.trial = None;
        self.lateness = [None; 3];
        self.least = [None, None];
        self.least_since = now;
        self.path_since = now;
        self.path_reports = 0;
        self.ventured_from = None;
        self.frames_within_reach = self.most_frames;
        // What arrived in a rush once the way was clear shows there is room, so no more is
        // given up than that says; with nothing to go on, half.
        let start = match carried {
            Some(_) => known.min(self.bitrate),
            None => known,
        }
        .clamp(MIN_BITRATE, self.ceiling);
        trace!("restart: carried {carried:?}, from {} to {start}", self.bitrate);
        self.proven = start;
        self.late_since = None;
        self.change(start, now)
    }

    /// Everything was held up for a while and then arrived at once: the network's doing,
    /// which sending less would not have helped. The frames that were late for it are not
    /// held against the rate. `again`, so soon after the last time, it is no longer taken
    /// for chance, and less is sent.
    pub fn held_up(&mut self, again: bool, now: Instant) -> Option<Rate> {
        self.lateness = [None; 3];
        self.growing = 0;
        self.late_since = None;
        if self.held || !again {
            trace!("held up and let go: still {}", self.bitrate);
            self.changed = now;
            self.smoothed = None;
            self.on_time_since = None;
            return None;
        }
        self.probing = false;
        self.objected_at = self.bitrate;
        self.objected_when = now;
        self.trial = None;
        let less = (f64::from(self.bitrate) * 0.7) as u32;
        trace!("held up again: from {} to {less}", self.bitrate);
        self.proven = self.proven.min(less);
        self.change(less, now)
    }

    /// Frames go another way from now on, and what the one before took says nothing of it.
    pub fn another_path(&mut self, now: Instant) -> Option<Rate> {
        self.least = [None, None];
        self.least_since = now;
        self.path_since = now;
        self.path_reports = 0;
        self.smoothed = None;
        self.lateness = [None; 3];
        self.growing = 0;
        self.late_since = None;
        let before = self.ventured_from.take()?;
        trace!("another path: from {} back to {before}", self.bitrate);
        if self.probing { self.change(before, now) } else { None }
    }

    /// How long frames are taking to be shown, evened out. `None` until a client has said.
    pub fn delay(&self) -> Option<Duration> {
        self.smoothed.map(|(delay, _)| delay)
    }

    /// Fewer, sharper frames once there is not enough for every frame to be readable.
    fn frames_for(&self, bitrate: u32) -> u32 {
        let affordable = |frames: u32| {
            let least = if frames > PLENTY {
                self.frugal.max(SMOOTH)
            } else {
                self.frugal
            };
            f64::from(frames) * self.pixels * least <= f64::from(bitrate)
        };
        std::iter::once(self.most_frames)
            .chain(Self::STEPS)
            .find(|&frames| frames <= self.most_frames && affordable(frames))
            .unwrap_or(5.min(self.most_frames))
    }

    /// A frame of `bytes` was handed to the connection. Returns the new rate if it changes.
    pub fn sent(&mut self, bytes: usize, now: Instant) -> Option<Rate> {
        let before = self.rate();
        self.roll(now);
        self.sent += bytes as u64;
        self.frames += 1;
        self.largest = self.largest.max(bytes as u64);
        // More frames than would be readable if everything changed are for as long as little
        // does. One that takes all of its share says that this is over, and the next ones are
        // to be sharp, not many.
        let share = f64::from(self.bitrate) / f64::from(self.frames().max(1));
        if self.frames() > self.frames_for(self.bitrate) && bytes as f64 * 8.0 >= share * 0.8 {
            self.frames_that_fit = 0;
        }
        let after = self.rate();
        (after != before).then_some(after)
    }

    fn roll(&mut self, now: Instant) {
        let elapsed = now.duration_since(self.sent_since);
        if elapsed >= Duration::from_secs(1) {
            // More than a second without a look means the second before was quiet.
            let recent = elapsed < Duration::from_secs(2);
            self.sent_last = if recent { self.sent } else { 0 };
            self.arrived_last = if recent { self.arrived } else { 0 };
            self.frames_last = if recent { self.frames } else { 0 };
            self.largest_last = if recent { self.largest } else { 0 };
            self.largest = 0;
            if recent && !self.late && self.arrived_last > 0 {
                self.proven = self
                    .proven
                    .max((self.sent_last * 8).min(u64::from(self.bitrate)) as u32);
            }
            // Frames made for a higher rate say nothing about what fits in a lower one: a
            // second in which the rate came down is not one to judge the frames by.
            let lowered = self.lowered >= self.sent_since;
            self.late = false;
            self.sent = 0;
            self.arrived = 0;
            self.frames = 0;
            self.sent_since = now;
            if !lowered {
                self.fit_frames_to_what_was_sent();
            }
        }
    }

    /// Once a second: if at this many frames the encoder sent well over what it was asked
    /// for, it could not make frames any smaller, so there have to be fewer of them; when
    /// frames are small enough for more to fit, more are allowed again, a step at a time.
    fn fit_frames_to_what_was_sent(&mut self) {
        // One frame far larger than the rest is a keyframe or a change of scene, and says
        // nothing about how small frames can be made: the largest is left out.
        if self.frames_last < 2 {
            return;
        }
        let bits_a_frame = ((self.sent_last - self.largest_last) * 8) as f64 / (self.frames_last - 1) as f64;
        let asked = f64::from(self.bitrate);
        let frames = self.frames();
        self.frames_that_fit = Self::STEPS
            .into_iter()
            .find(|&step| step <= self.most_frames && bits_a_frame * f64::from(step) <= asked * 0.8)
            .unwrap_or(0);
        if bits_a_frame * f64::from(frames) > asked * 1.2 {
            let fitting = (asked / bits_a_frame).floor() as u32;
            self.frames_within_reach = Self::STEPS.into_iter().find(|&step| step <= fitting).unwrap_or(2);
            trace!(
                "frames: {} bits a frame at {frames} a second is over {asked}: {} a second now",
                bits_a_frame as u64, self.frames_within_reach
            );
        } else if self.frames_within_reach < self.most_frames {
            let reach = self.frames_within_reach;
            let next = Self::STEPS
                .into_iter()
                .rev()
                .find(|&step| step > reach)
                .unwrap_or(self.most_frames)
                .min(self.most_frames);
            if bits_a_frame * f64::from(next) <= asked * 0.9 {
                self.frames_within_reach = next;
                trace!(
                    "frames: {} bits a frame leaves room: {next} a second now",
                    bits_a_frame as u64
                );
            }
        }
    }

    /// No step is more than half again the one below it. With wider gaps there are frame
    /// sizes for which one step uses too little of the allowance for more to be asked for,
    /// and the next would use too much to be taken: the stream would stay where it was.
    const STEPS: [u32; 11] = [60, 45, 30, 20, 15, 10, 7, 5, 4, 3, 2];

    /// Whether the stream has lately been sending a good part of what it may: only then does
    /// arriving on time say anything about whether more would get through.
    fn using_its_allowance(&self) -> bool {
        self.sent_last.max(self.sent) * 8 >= u64::from(self.bitrate) / 2
    }

    /// A frame of `bytes`, sent at `sent_at`, was shown `delay` later. Returns the new rate
    /// if it changes.
    pub fn shown(&mut self, delay: Duration, bytes: usize, sent_at: Instant, now: Instant) -> Option<Rate> {
        self.roll(now);
        self.arrived += bytes as u64;
        self.reports.note(delay, now);
        if now.duration_since(self.least_since) >= BASELINE_AGE {
            self.least = [None, self.least[0]];
            self.least_since = now;
        }
        // Nothing arrives sooner than the path allows, so one frame arriving in far less
        // than the least so far means the path is another, shorter one, as when the
        // connection moves from a relay to a local network. What the old one could not
        // carry is no guide to this one.
        if let Some(least) = self.least.iter().flatten().min().copied()
            && now.duration_since(self.path_since) >= Duration::from_secs(3)
            && least.saturating_sub(delay) > (least / 2).max(Duration::from_millis(30))
        {
            trace!("shorter path: {delay:?} where the least was {least:?}");
            self.least = [None, None];
            self.least_since = now;
            self.path_since = now;
            self.path_reports = 0;
            self.ventured_from = None;
            self.smoothed = None;
            self.lateness = [None; 3];
            if !self.held {
                self.probing = true;
                self.objected_at = self.ceiling;
                self.growing = 0;
                self.trial = None;
            }
        }
        self.least[0] = Some(self.least[0].map_or(delay, |least| least.min(delay)));
        let baseline = self.least.iter().flatten().min().copied().unwrap_or(delay);
        self.path_reports = self.path_reports.saturating_add(1);
        let is_judged = self.ventured_from.is_some() || !self.probing || self.held;
        // Any time from then on: a wireless network may hold up the very first ones.
        if self.path_reports >= FIRST_REPORTS && baseline <= NEAR && !is_judged {
            let near = NEAR_BITRATE.min(self.ceiling);
            if near > self.bitrate {
                trace!("a local network: {baseline:?}; from {} to {near}", self.bitrate);
                // No more is known to get through than did, so `proven` stays.
                self.ventured_from = Some(self.bitrate);
                return self.change(near, now);
            }
        }

        // With few frames a second each one is large, and a large frame takes a while just
        // to be carried: that is not a queue. Nothing is waiting behind anything as long as
        // a frame is through before the next is due, so lateness is measured against the
        // time between frames when that is the longer.
        let between = Duration::from_secs_f64(1.0 / f64::from(self.rate().frames_per_second.max(1)));
        self.note_lateness(delay.saturating_sub(baseline), between, now);

        // A frame sent before the rate last changed says nothing about the rate now, and
        // behind a long queue such frames keep arriving for as long as the queue is.
        if sent_at < self.changed {
            return None;
        }
        let smoothed = match self.smoothed {
            // A frame that arrives sooner than the ones before shows at once that nothing is
            // in its way; it is only lateness that could be one frame's bad luck.
            Some((smoothed, _)) if delay <= smoothed => delay,
            Some((smoothed, at)) => {
                // Evened out over a quarter of a second, however often frames come.
                let weight = 1.0 - (-now.duration_since(at).as_secs_f64() / 0.25).exp();
                smoothed.mul_f64(1.0 - weight) + delay.mul_f64(weight)
            }
            None => delay,
        };
        self.smoothed = Some((smoothed, now));
        if self.held {
            return None;
        }
        let (mut on_time, mut too_late) = (ON_TIME.max(between / 2), TOO_LATE.max(between));
        let mut queued = smoothed.saturating_sub(baseline);
        // So little is seldom what fills a path, and there is nothing to be had by sending
        // less. The further away, the more uneven the way there is, and what is behind a
        // queue all waits: where some frame has just come through without, there is none.
        // (Not for more than a little. On a path with a short queue some always do, however
        // much is sent, and most of it is lost.)
        if self.bitrate < LITTLE {
            on_time = on_time.max(baseline / 4);
            too_late = too_late.max(baseline / 2);
            if delay.saturating_sub(baseline) <= on_time {
                self.prompt = Some(now);
            }
            let lately = Self::stretch(between).max(baseline * 3);
            if self.prompt.is_some_and(|prompt| now.duration_since(prompt) < lately) {
                queued = queued.min(on_time);
            }
        }
        let far_too_late = FAR_TOO_LATE.max(too_late * 2);
        if now.duration_since(self.traced) >= Duration::from_secs(1) {
            self.traced = now;
            let rate = self.rate();
            let reports = std::mem::replace(
                &mut self.reports,
                Reports {
                    last: Some(now),
                    ..Reports::default()
                },
            );
            trace!(
                "delay {delay:?} smoothed {smoothed:?} least {baseline:?} queued {queued:?} (on time {on_time:?}, late {too_late:?}); \
                 {} bit/s at {} a second, sent {} arrived {}, probing {}, objected at {}; \
                 {} reports, {} together, from {:?} through {:?} to {:?}",
                rate.bitrate,
                rate.frames_per_second,
                self.sent_last * 8,
                self.arrived_last * 8,
                self.probing,
                self.objected_at,
                reports.count,
                reports.together,
                reports.least.unwrap_or_default(),
                reports.sum / reports.count.max(1),
                reports.most
            );
        }

        if queued > on_time {
            self.late = true;
        }
        if queued > too_late {
            self.on_time_since = None;
            let since = *self.late_since.get_or_insert(now);
            let least_lately = self.lateness[1].or(self.lateness[0]).unwrap_or(queued);

            // Less is being sent to see whether that helps. Give it time to show.
            if let Some(trial) = self.trial.take() {
                if now.duration_since(trial.since) < Duration::from_millis(1500) + baseline {
                    self.trial = Some(trial);
                    return None;
                }
                self.late_since = Some(now);
                if least_lately + trial.was / 4 < trial.was {
                    trace!(
                        "less helped: {least_lately:?} late where it was {:?}; there was a queue",
                        trial.was
                    );
                    self.proven = self.bitrate;
                    self.probing = false;
                    self.objected_at = trial.rate;
                    self.objected_when = now;
                    return None;
                }
                // Frames are as late as before whatever is sent: it is how long the path
                // takes now, as when the connection moves from a local network to a relay.
                trace!(
                    "longer path: {least_lately:?} late whatever is sent; back to {}",
                    trial.rate
                );
                self.least = [Some(baseline + least_lately), None];
                self.least_since = now;
                self.path_since = now;
                self.growing = 0;
                self.late_since = None;
                return self.change(trial.rate, now);
            }
            // A queue of this stream's making grows, stretch after stretch, as fast as it
            // is being overfilled. That is the one kind of lateness that sending less
            // puts right, and it is put right at once.
            if self.growing >= 2 {
                self.growing = 0;
                self.late_since = Some(now);
                let factor = if queued > far_too_late { 0.5 } else { 0.85 };
                return self.lower(factor, self.proven / 10 * 9, now);
            }
            // Lateness that came all at once and stays level is the network's, not a
            // queue: a wireless one does it for a second or two every few seconds whatever
            // is sent, and sending less each time would give the picture up for nothing.
            // If it goes on, a little less is tried, to see whether that makes any
            // difference. (A connection that carries far less than is sent does not get
            // this far: sending stops when frames go unreported, and starts again from
            // what got through.)
            if now.duration_since(since) >= BOUT {
                let less = ((f64::from(self.bitrate) * 0.85) as u32).clamp(MIN_BITRATE, self.ceiling);
                trace!(
                    "trying less: {} for {}, {least_lately:?} late for {BOUT:?}",
                    less, self.bitrate
                );
                self.trial = Some(Trial {
                    since: now,
                    was: least_lately,
                    rate: self.bitrate,
                });
                return self.change(less, now);
            }
            return None;
        }
        self.late_since = None;
        if self.trial.take().is_some() {
            // It stopped while less was being sent. Whether because of that cannot be
            // told, so less it stays, until there is seen to be room for more.
            self.proven = self.bitrate;
        }
        if queued > on_time || !self.using_its_allowance() {
            self.on_time_since = None;
            return None;
        }
        let since = *self.on_time_since.get_or_insert(now);
        // Fast while nothing has objected, or well under where something last did; carefully
        // when close to it.
        let (patience, step) = if self.probing {
            (Duration::from_secs(1), 1.5)
        } else if f64::from(self.bitrate) < f64::from(self.objected_at) * 0.6 {
            (Duration::from_secs(2), 1.25)
        } else if now.duration_since(self.objected_when) > Duration::from_secs(20) {
            // What it objected to was a while ago, and may no longer hold.
            (Duration::from_secs(2), 1.15)
        } else {
            (Duration::from_secs(4), 1.08)
        };
        if now.duration_since(since) < patience {
            return None;
        }
        let more = ((f64::from(self.bitrate) * step) as u32).min(self.ceiling);
        if more == self.bitrate {
            // As much as this picture can use already.
            return None;
        }
        trace!("raise: x{step} from {}, {queued:?} late", self.bitrate);
        self.change(more, now)
    }

    /// Long enough for a few frames.
    fn stretch(between: Duration) -> Duration {
        Duration::from_millis(500).max(between * 3)
    }

    /// Keeps the least lateness of each stretch of half a second or so, and counts for how
    /// many stretches in a row it has grown the way a queue being overfilled grows: by
    /// between a thirtieth and a third of the time that passed. Less is the jitter of any
    /// network; more is a step, which no queue of this stream's making takes.
    fn note_lateness(&mut self, lateness: Duration, between: Duration, now: Instant) {
        let stretch = Self::stretch(between);
        if now.duration_since(self.lateness_since) >= stretch && self.lateness[0].is_some() {
            if let (Some(last), Some(before)) = (self.lateness[0], self.lateness[1]) {
                let grew = last.saturating_sub(before);
                if grew >= stretch.mul_f64(0.03) && grew <= stretch.mul_f64(0.3) {
                    self.growing += 1;
                } else {
                    self.growing = 0;
                }
            }
            self.lateness = [None, self.lateness[0], self.lateness[1]];
            self.lateness_since = now;
        }
        self.lateness[0] = Some(self.lateness[0].map_or(lateness, |least| least.min(lateness)));
    }

    /// Frames were dropped because the connection had not taken the ones before them.
    pub fn overflowed(&mut self, now: Instant) -> Option<Rate> {
        if self.held || now.duration_since(self.changed) < Duration::from_millis(700) {
            return None;
        }
        trace!("overflowed");
        self.proven = 0;
        self.lower(0.5, 0, now)
    }

    /// Lowers the rate to `factor` of what the connection is carrying, as far as that is
    /// known: with a queue in front of it, what arrives each second is what it can carry.
    /// But not below `floor`: a little under what has been arriving on time, so that what
    /// has queued up meanwhile gets through.
    fn lower(&mut self, factor: f64, floor: u32, now: Instant) -> Option<Rate> {
        self.probing = false;
        let arriving = (self.arrived_last * 8).min(u64::from(self.bitrate)) as u32;
        let sending = (self.sent_last.max(self.sent) * 8).min(u64::from(self.bitrate)) as u32;
        let carried = [arriving, sending, self.bitrate]
            .into_iter()
            .find(|&rate| rate >= MIN_BITRATE)
            .unwrap_or(self.bitrate);
        trace!(
            "lower: x{factor} of {carried} (arriving {arriving}, sending {sending}, asked {}), smoothed {:?}",
            self.bitrate,
            self.smoothed.map(|(delay, _)| delay)
        );
        self.objected_at = carried;
        self.objected_when = now;
        self.change(((f64::from(carried) * factor) as u32).max(floor.min(self.bitrate)), now)
    }

    fn change(&mut self, bitrate: u32, now: Instant) -> Option<Rate> {
        let before = self.rate();
        let bitrate = bitrate.clamp(MIN_BITRATE, self.ceiling);
        if bitrate < self.bitrate {
            self.lowered = now;
        }
        self.bitrate = bitrate;
        self.changed = now;
        self.on_time_since = None;
        // What is measured from here on belongs to the new rate.
        self.smoothed = None;
        let after = self.rate();
        (after != before).then_some(after)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);

    /// A 2560×1600 picture at 30 frames a second, on a connection that takes `path` there
    /// and back and carries `capacity` bits a second: what is sent beyond that waits.
    struct Link {
        controller: RateController,
        now: Instant,
        path: Duration,
        capacity: f64,
        backlog: f64,
        /// How much of its allowance the stream uses: 1 for a screen in motion.
        activity: f64,
        /// Every so many seconds, for so many, everything takes this much longer, whatever
        /// is sent: what a wireless network does.
        bouts: Option<(f64, f64, Duration)>,
        elapsed: f64,
    }

    impl Link {
        fn new(path: Duration, capacity: f64) -> Self {
            let now = Instant::now();
            Link {
                controller: RateController::new(2560, 1600, 30, now),
                now,
                path,
                capacity,
                backlog: 0.0,
                activity: 1.0,
                bouts: None,
                elapsed: 0.0,
            }
        }

        /// Runs for `seconds`; returns the longest any frame waited in the queue.
        fn run(&mut self, seconds: u64) -> Duration {
            let mut worst = Duration::ZERO;
            let mut step = 0.0;
            while step < seconds as f64 {
                let rate = self.controller.rate();
                let interval = 1.0 / f64::from(rate.frames_per_second);
                let bits = f64::from(rate.bitrate) * interval * self.activity;
                self.controller.sent((bits / 8.0) as usize, self.now);
                let arrived = (self.backlog + bits).min(self.capacity * interval);
                self.backlog = self.backlog + bits - arrived;
                let queued = Duration::from_secs_f64(self.backlog / self.capacity);
                worst = worst.max(queued);
                if queued > Duration::from_millis(400) {
                    // As the host does when what it sent goes this long unreported: nothing
                    // more is sent until all of it has arrived, and sending starts again
                    // from what got through meanwhile.
                    let emptying = self.backlog / self.capacity;
                    self.now += Duration::from_secs_f64(emptying);
                    step += emptying;
                    self.backlog = 0.0;
                    self.controller.restart(Some(self.capacity as u32), self.now);
                    continue;
                }
                let sent_at = self.now;
                self.now += Duration::from_secs_f64(interval);
                self.elapsed += interval;
                let held_up = self
                    .bouts
                    .filter(|(every, long, _)| self.elapsed % every < *long)
                    .map_or(Duration::ZERO, |bout| bout.2);
                self.controller.shown(
                    self.path + queued + held_up,
                    (arrived / 8.0) as usize,
                    sent_at,
                    self.now,
                );
                step += interval;
            }
            worst
        }

        fn bitrate(&self) -> f64 {
            f64::from(self.controller.rate().bitrate)
        }
    }

    #[test]
    fn starts_modestly_and_finds_a_fast_connection_quickly() {
        let mut link = Link::new(5 * MS, 500e6);
        // Too little for thirty sharp frames a second of a picture this size, so twenty.
        assert_eq!(
            link.controller.rate(),
            Rate {
                bitrate: 2_000_000,
                frames_per_second: 20
            }
        );
        link.run(10);
        // 2560 × 1600 × 30 × 0.2 bits.
        assert_eq!(
            link.controller.rate(),
            Rate {
                bitrate: 24_576_000,
                frames_per_second: 30
            }
        );
    }

    #[test]
    fn a_local_network_is_made_use_of_before_the_screen_has_moved() {
        let mut link = Link::new(5 * MS, 100e6);
        link.controller = RateController::new(2280, 1282, 60, link.now);
        link.activity = 0.01;
        link.run(1);
        assert_eq!(
            link.controller.rate(),
            Rate {
                bitrate: NEAR_BITRATE,
                frames_per_second: 60
            }
        );
        // Not where it is not one.
        let mut link = Link::new(60 * MS, 100e6);
        link.activity = 0.01;
        link.run(5);
        assert_eq!(link.bitrate(), f64::from(START_BITRATE));
    }

    #[test]
    fn a_local_network_that_held_up_the_first_frames_is_still_one() {
        let now = Instant::now();
        let mut controller = RateController::new(2360, 1326, 60, now);
        // As a home network was seen to: the first frames of a stream late, then none.
        let mut at = now;
        let mut rates = Vec::new();
        for delay in [155, 120, 90, 60, 14, 13, 14] {
            at += 200 * MS;
            controller.sent(2_000, at);
            controller.shown(delay * MS, 2_000, at, at + delay * MS);
            rates.push(controller.rate().bitrate);
        }
        assert_eq!(rates[3], START_BITRATE);
        assert_eq!(rates[4], NEAR_BITRATE);
    }

    #[test]
    fn what_a_local_network_was_given_is_taken_back_when_frames_go_another_way() {
        let mut link = Link::new(MS, 100e6);
        link.controller = RateController::new(2280, 1282, 60, link.now);
        link.run(1);
        assert!(link.bitrate() >= f64::from(NEAR_BITRATE));
        // A direct connection that takes 80 ms, where the one before took no time.
        link.path = 80 * MS;
        let rate = link.controller.another_path(link.now).expect("a lower rate");
        assert_eq!(rate.bitrate, START_BITRATE);
        link.activity = 0.01;
        link.run(3);
        assert_eq!(link.bitrate(), f64::from(START_BITRATE));
        // And given again where that is a local network too.
        link.path = 5 * MS;
        assert_eq!(link.controller.another_path(link.now), None);
        link.run(1);
        assert_eq!(link.bitrate(), f64::from(NEAR_BITRATE));
    }

    #[test]
    fn a_local_network_that_carries_little_is_not_overrun_for_long() {
        let mut link = Link::new(5 * MS, 4e6);
        link.controller = RateController::new(2280, 1282, 60, link.now);
        link.run(6);
        let worst = link.run(20);
        assert!(link.bitrate() <= 4.4e6, "still asking for {}", link.bitrate());
        assert!(link.bitrate() >= 1.6e6, "gave up too much: {}", link.bitrate());
        assert!(worst < 450 * MS, "frames waited {worst:?}");
    }

    #[test]
    fn more_than_thirty_frames_are_for_what_each_can_spare() {
        let controller = RateController::new(2280, 1282, 60, Instant::now());
        // 2280 × 1282 × 0.05 bits is 146 kbit a frame.
        for (bitrate, frames) in [
            (16_000_000, 60),
            (8_000_000, 45),
            (6_000_000, 30),
            (2_000_000, 30),
            (1_000_000, 15),
        ] {
            assert_eq!(controller.frames_for(bitrate), frames, "at {bitrate}");
        }
    }

    #[test]
    fn settles_under_what_a_slow_connection_carries() {
        let mut link = Link::new(110 * MS, 3e6);
        link.run(30);
        let worst = link.run(30);
        assert!(link.bitrate() <= 3.3e6, "still asking for {}", link.bitrate());
        assert!(link.bitrate() >= 1.2e6, "gave up too much: {}", link.bitrate());
        assert!(worst < 400 * MS, "frames waited {worst:?}");
    }

    #[test]
    fn a_long_but_steady_path_is_not_mistaken_for_a_slow_one() {
        let mut link = Link::new(300 * MS, 500e6);
        link.run(20);
        assert_eq!(link.bitrate(), 24_576_000.0);
    }

    #[test]
    fn follows_a_connection_that_gets_worse_and_then_better() {
        let mut link = Link::new(60 * MS, 500e6);
        link.run(10);
        link.capacity = 2e6;
        link.run(30);
        assert!(link.bitrate() <= 2.2e6, "still asking for {}", link.bitrate());
        assert!(link.bitrate() >= 0.9e6, "gave up too much: {}", link.bitrate());
        link.capacity = 500e6;
        link.backlog = 0.0;
        link.run(120);
        assert!(link.bitrate() >= 6e6, "did not recover: {}", link.bitrate());
    }

    #[test]
    fn sends_fewer_sharper_frames_when_there_is_little_to_go_round() {
        let mut link = Link::new(110 * MS, 0.8e6);
        link.run(60);
        let rate = link.controller.rate();
        assert!(rate.frames_per_second < 30, "{rate:?}");
        assert!(rate.bitrate <= 900_000, "{rate:?}");
    }

    #[test]
    fn a_still_screen_does_not_earn_a_higher_rate() {
        let mut link = Link::new(110 * MS, 3e6);
        link.activity = 0.05;
        link.run(30);
        assert_eq!(link.bitrate(), 2_000_000.0);
    }

    #[test]
    fn a_picture_that_will_not_squeeze_is_sent_less_often() {
        let now = Instant::now();
        let mut controller = RateController::new(1280, 960, 30, now);
        assert_eq!(controller.rate().frames_per_second, 30);
        // Asked for 2 Mbit/s, the encoder cannot do better than 60 kB a frame.
        let mut at = now;
        let mut frames = Vec::new();
        for _ in 0..8 {
            let rate = controller.rate();
            frames.push(rate.frames_per_second);
            for _ in 0..rate.frames_per_second {
                at += Duration::from_secs(1) / rate.frames_per_second;
                controller.sent(60_000, at);
            }
        }
        // 60 kB × 8 bits × 5 frames would be 2.4 Mbit/s; four frames is what fits.
        assert_eq!(frames.last(), Some(&4), "{frames:?}");

        // The picture calms down: frames come back, a step at a time.
        for _ in 0..8 {
            let rate = controller.rate();
            for _ in 0..rate.frames_per_second {
                at += Duration::from_secs(1) / rate.frames_per_second;
                controller.sent(2_000, at);
            }
        }
        assert_eq!(controller.rate().frames_per_second, 30);
    }

    #[test]
    fn small_frames_are_sent_as_often_as_they_fit() {
        let now = Instant::now();
        // As it was on a far relay: at the least there is, of a picture this size, three
        // frames a second are all that could be readable if everything changed.
        let mut controller = RateController::tuned(2360, 1326, 60, MIN_BITRATE, GENEROUS, FRUGAL, now);
        assert_eq!(controller.rate().frames_per_second, 3);
        let mut at = now;
        // But only little does, and 3100 bytes go into 250 kbit/s ten times.
        for _ in 0..3 {
            let frames = controller.rate().frames_per_second;
            for _ in 0..frames {
                at += Duration::from_secs(1) / frames;
                controller.sent(3_100, at);
            }
        }
        assert_eq!(controller.rate().frames_per_second, 7);
        // When everything changes, the encoder fills what there is, and there are fewer at once.
        controller.sent(250_000 / 8 / 7, at);
        assert_eq!(controller.rate().frames_per_second, 3);
    }

    #[test]
    fn a_path_that_is_uneven_is_not_taken_for_a_queue() {
        let now = Instant::now();
        let mut controller = RateController::tuned(2360, 1326, 60, MIN_BITRATE, GENEROUS, FRUGAL, now);
        let mut at = now;
        // Delays in the order they were seen there, with room for much more than is sent.
        let delays = [
            551, 465, 480, 970, 831, 621, 497, 405, 391, 776, 440, 456, 477, 439, 445, 861, 723, 585, 772, 659, 1113,
            778, 939, 605, 466, 494, 417, 398, 996, 865, 547, 398, 708, 411, 427, 424, 807, 607, 996, 661, 711, 642,
            928, 594, 447, 695, 550, 478, 509, 446, 777, 443, 631, 397, 789, 588, 452, 1676, 1343, 1009,
        ];
        let mut on_the_way = std::collections::VecDeque::new();
        let mut last = now;
        for frame in 0..200 {
            let rate = controller.rate();
            at += Duration::from_secs(1) / rate.frames_per_second;
            while let Some(&(sent_at, bytes, arrives)) = on_the_way.front()
                && arrives <= at
            {
                on_the_way.pop_front();
                controller.shown(arrives - sent_at, bytes, sent_at, arrives);
            }
            let bytes = (rate.bitrate / rate.frames_per_second / 8) as usize;
            controller.sent(bytes, at);
            // They do not overtake each other.
            last = last.max(at + delays[frame % delays.len()] * MS);
            on_the_way.push_back((at, bytes, last));
        }
        assert!(controller.rate().bitrate >= 1_000_000, "{:?}", controller.rate());
    }

    #[test]
    fn a_queue_on_a_far_path_is_still_seen() {
        let mut path = Link::new(380 * MS, 700e3);
        path.run(40);
        assert!(path.bitrate() <= 800e3, "still asking for {}", path.bitrate());
    }

    #[test]
    fn one_large_frame_among_small_ones_does_not_cost_frames() {
        let now = Instant::now();
        let mut controller = RateController::new(1280, 960, 30, now);
        let mut at = now;
        for second in 0..4 {
            for frame in 0..30 {
                at += Duration::from_secs(1) / 30;
                // A keyframe of 150 kB each second, among frames of 4 kB: 2.1 Mbit/s where
                // 2 Mbit/s was asked for, and nothing that fewer frames would put right.
                controller.sent(if frame == 0 && second < 3 { 150_000 } else { 4_000 }, at);
            }
        }
        assert_eq!(controller.rate().frames_per_second, 30);
    }

    #[test]
    fn bouts_of_delay_that_are_not_of_its_making_do_not_cost_the_picture() {
        // A local wireless network as one was measured: 12 ms there and back, room to
        // spare, and every few seconds a second or three in which everything is a tenth to
        // a fifth of a second late, at any rate.
        for (every, long, extra) in [(7.0, 2.0, 150), (6.0, 3.0, 220), (5.0, 1.0, 300)] {
            let mut link = Link::new(12 * MS, 100_000_000.0);
            link.bouts = Some((every, long, extra * MS));
            link.run(40);
            let rate = link.controller.rate();
            assert!(
                rate.bitrate >= 10_000_000,
                "{rate:?} with {extra} ms for {long} s every {every} s"
            );
            assert_eq!(rate.frames_per_second, 30);
        }
    }

    #[test]
    fn a_connection_that_really_carries_less_is_still_given_less() {
        // The same bouts, on a connection that carries 3 Mbit/s: they must not hide that.
        let mut link = Link::new(12 * MS, 3_000_000.0);
        link.bouts = Some((7.0, 2.0, 150 * MS));
        link.run(30);
        let worst = link.run(30);
        let rate = link.controller.rate().bitrate;
        assert!((1_800_000..=3_300_000).contains(&rate), "{rate} of 3000000");
        assert!(worst < Duration::from_millis(450), "{worst:?}");
    }

    #[test]
    fn a_path_that_got_longer_is_not_taken_for_a_queue() {
        // Plenty of room throughout; the path alone goes from a local network to a relay.
        let mut link = Link::new(5 * MS, 50_000_000.0);
        link.run(20);
        let before = link.controller.rate();
        link.path = 160 * MS;
        link.run(4);
        let during = link.controller.rate().bitrate;
        link.run(16);
        let after = link.controller.rate();
        assert!(
            during >= before.bitrate / 3,
            "gave up {} of {} for a longer path",
            before.bitrate - during,
            before.bitrate
        );
        assert!(after.bitrate >= before.bitrate * 9 / 10, "{after:?} after {before:?}");
        assert_eq!(after.frames_per_second, 30);
    }

    #[test]
    fn a_path_that_got_shorter_and_wider_is_made_use_of_soon() {
        // A relay that carries 1.5 Mbit/s, then a local network.
        let mut link = Link::new(170 * MS, 1_500_000.0);
        link.run(30);
        assert!(link.bitrate() <= 1_600_000.0, "{}", link.bitrate());
        link.path = 5 * MS;
        link.capacity = 50_000_000.0;
        link.backlog = 0.0;
        link.run(10);
        assert!(
            link.bitrate() >= 8_000_000.0,
            "only {} after ten seconds of a fast path",
            link.bitrate()
        );
    }

    #[test]
    fn after_a_stall_it_starts_low_and_finds_the_new_capacity_fast() {
        let mut link = Link::new(5 * MS, 50_000_000.0);
        link.run(20);
        let before = link.controller.rate().bitrate;
        let restarted = link
            .controller
            .restart(Some(1_500_000), link.now)
            .expect("a lower rate");
        assert!((900_000..=1_100_000).contains(&restarted.bitrate), "{restarted:?}");
        // The new path carries 1.5 Mbit/s: it should be found, and not overrun for long.
        link.capacity = 1_500_000.0;
        link.path = 120 * MS;
        link.backlog = 0.0;
        link.run(20);
        let worst = link.run(20);
        let found = link.controller.rate().bitrate;
        assert!(
            (800_000..=1_600_000).contains(&found),
            "{found} of 1500000, from {before}"
        );
        assert!(worst < Duration::from_millis(400), "{worst:?}");
        // Too little arrived to tell: half. Nothing got through at all: the least.
        assert_eq!(
            link.controller.restart(None, link.now).map(|rate| rate.bitrate),
            Some(found / 2)
        );
        assert_eq!(
            link.controller.restart(Some(0), link.now).map(|rate| rate.bitrate),
            Some(MIN_BITRATE)
        );
    }

    #[test]
    fn frames_made_for_a_higher_rate_do_not_cost_frames_at_a_lower_one() {
        let mut link = Link::new(5 * MS, 50_000_000.0);
        link.run(20);
        link.controller.restart(Some(1_500_000), link.now);
        link.capacity = 1_500_000.0;
        link.backlog = 0.0;
        link.run(3);
        // 1 Mbit/s is ten readable frames a second of this picture. The second in which the
        // rate fell was mostly frames of 20 Mbit/s, which say nothing about that.
        assert_eq!(link.controller.rate().frames_per_second, 10);
    }

    #[test]
    fn a_rate_the_person_chose_is_held_whatever_happens() {
        let now = Instant::now();
        let mut controller = RateController::holding(8_000_000, 60, now);
        let rate = Rate {
            bitrate: 8_000_000,
            frames_per_second: 60,
        };
        assert_eq!(controller.rate(), rate);
        let later = now + Duration::from_secs(2);
        assert_eq!(controller.sent(500_000, later), None);
        assert_eq!(
            controller.shown(Duration::from_secs(3), 500_000, later, later + MS),
            None
        );
        assert_eq!(controller.overflowed(later + Duration::from_secs(1)), None);
        assert_eq!(controller.rate(), rate);
        assert_eq!(
            controller.delay(),
            Some(Duration::from_secs(3)),
            "but what it costs is still measured"
        );
    }

    #[test]
    fn dropped_frames_halve_what_was_being_sent() {
        let now = Instant::now();
        let mut controller = RateController::new(2560, 1600, 30, now);
        let later = now + Duration::from_secs(1);
        assert_eq!(controller.overflowed(later).map(|rate| rate.bitrate), Some(1_000_000));
        assert_eq!(controller.overflowed(later + 100 * MS), None, "one objection at a time");
    }
}
