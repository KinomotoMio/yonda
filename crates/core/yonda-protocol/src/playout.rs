//! When to play each packet of sound, of which some come late, twice or not at all: as soon
//! as can be without running dry, at a speed nobody hears that keeps two clocks together.
//!
//! It is told the time. It stands beside the [`Assembler`](crate::datagram::Assembler) for the
//! same reason: whichever side receives needs it, and the host and client crates may not use
//! each other.

use std::collections::{BTreeMap, VecDeque};

use crate::sound::{PACKET_US, SoundPacket};

/// Packets whose lateness is remembered: ten seconds of them, where each comes once.
const REMEMBERED: usize = 500;
/// And for how long, which matters after a silence, when none come: two clocks come 6 ms apart
/// in it at most, and after hours by more than anything is waited for.
const REMEMBERED_US: u64 = 60_000_000;
/// Lateness beyond this is a hold-up, which is not waited for.
const MOST_LATE_US: i64 = 100_000;
/// Waited for beyond the latest there was.
const MARGIN_US: i64 = 10_000;
/// How much too early the first packet after a rest may be played.
const EARLY_US: i64 = 10_000;
/// Further behind than this, packets are passed over.
const MOST_BEHIND_US: i64 = 60_000;
/// Packets made up in a row before it is taken for the end.
const MOST_CONCEALED: u32 = 5;
/// The most the speed differs from what was captured, which is not heard.
const MOST_STRETCH: f64 = 0.005;
/// Packets held at most, should nobody ask for them.
const MOST_HELD: usize = 100;

/// What to play next.
#[derive(Debug, Clone, PartialEq)]
pub enum Turn {
    /// This packet, `speed` times as fast as it was captured.
    Packet { data: Vec<u8>, speed: f64 },
    /// Something in the place of a packet that did not come.
    Conceal,
    /// Nothing. Ask again a little later.
    Rest,
}

/// Where the sender's packets are kept until it is their turn.
#[derive(Default)]
pub struct Playout {
    held: BTreeMap<u32, Vec<u8>>,
    /// When packets came lately, and how much later that is than their number says, from an
    /// unknown start.
    lateness_us: VecDeque<(u64, i64)>,
    /// The highest number that came, and the last one that was played or passed over.
    newest: Option<u32>,
    last: Option<u32>,
    playing: bool,
    concealed: u32,
}

fn place_us(number: u32) -> i64 {
    i64::from(number) * PACKET_US as i64
}

impl Playout {
    pub fn arrived(&mut self, packet: SoundPacket, now_us: u64) {
        let number = packet.number;
        // Ten seconds back is not a late packet but a sender that counts afresh.
        if self
            .newest
            .is_some_and(|newest| newest.saturating_sub(number) as usize > REMEMBERED)
        {
            self.forget();
        }
        self.newest = self.newest.max(Some(number));
        // One that came before counts too: where each is sent twice, the second is what is
        // played when the first is lost, and has to be waited for.
        self.lateness_us.push_back((now_us, now_us as i64 - place_us(number)));
        while self.lateness_us.len() > REMEMBERED
            || self
                .lateness_us
                .front()
                .is_some_and(|(at, _)| now_us.saturating_sub(*at) > REMEMBERED_US)
        {
            self.lateness_us.pop_front();
        }
        if self.last.is_some_and(|last| number <= last) {
            return;
        }
        self.held.entry(number).or_insert(packet.data);
        if self.held.len() > MOST_HELD {
            self.held.pop_first();
        }
    }

    /// What to play now. To be asked again when that has been played.
    pub fn next(&mut self, now_us: u64) -> Turn {
        let Some(&first) = self.held.keys().next() else {
            if self.playing && self.concealed < MOST_CONCEALED {
                self.concealed += 1;
                return Turn::Conceal;
            }
            self.playing = false;
            return Turn::Rest;
        };
        let due_us = self.due_us();
        let behind_us = |number: u32| now_us as i64 - due_us - place_us(number);
        if self.playing {
            let expected = self.last.map_or(first, |last| last + 1);
            if expected < first && behind_us(expected) < 0 && self.concealed == 0 {
                self.last = Some(expected);
                self.concealed = 1;
                return Turn::Conceal;
            }
        } else if behind_us(first) < -EARLY_US {
            return Turn::Rest;
        }
        while let Some((number, data)) = self.held.pop_first() {
            let behind_us = behind_us(number);
            self.last = Some(number);
            if behind_us > MOST_BEHIND_US && !self.held.is_empty() {
                continue;
            }
            self.playing = true;
            self.concealed = 0;
            let stretch = (behind_us as f64 / 4_000_000.0).clamp(-MOST_STRETCH, MOST_STRETCH);
            return Turn::Packet {
                data,
                speed: 1.0 + stretch,
            };
        }
        Turn::Rest
    }

    /// Other packets follow, which have nothing to do with those so far.
    pub fn forget(&mut self) {
        *self = Self::default();
    }

    /// When a packet with the number 0 would have been due: as much after the quickest came
    /// as the latest of the others took longer.
    fn due_us(&self) -> i64 {
        let lateness = self.lateness_us.iter().map(|(_, late)| *late);
        let base = lateness.clone().min().unwrap_or(0);
        let above = lateness.map(|late| late - base);
        let target = above.filter(|late| *late <= MOST_LATE_US).max().unwrap_or(0) + MARGIN_US;
        base + target
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packet(number: u32) -> SoundPacket {
        SoundPacket {
            number,
            timestamp_us: 0,
            data: number.to_be_bytes().to_vec(),
        }
    }

    fn number(turn: &Turn) -> Option<u32> {
        match turn {
            Turn::Packet { data, .. } => Some(u32::from_be_bytes(data[..].try_into().unwrap())),
            _ => None,
        }
    }

    /// The same numbers each time, from 0 up to 1.
    struct Chance(u64);

    impl Chance {
        fn next(&mut self) -> f64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 11) as f64 / (1u64 << 53) as f64
        }
    }

    /// A made-up path, in milliseconds.
    #[derive(Default)]
    struct Path {
        jitter: f64,
        /// How many of the packets take up to how much longer.
        spikes: (f64, f64),
        lost: f64,
        twice: bool,
        /// Nothing gets through from then for so long, and all of it comes at once after.
        stall: Option<(f64, f64)>,
        /// By how much the player's clock is slower, in millionths.
        apart: f64,
    }

    #[derive(Debug, Default)]
    struct Heard {
        sent: u32,
        played: u32,
        concealed: u32,
        /// Between sending a packet and playing it, in milliseconds.
        middle: f64,
        last: f64,
        numbers: Vec<u32>,
    }

    impl Heard {
        fn share(&self, count: u32) -> f64 {
            f64::from(count) / f64::from(self.sent)
        }
    }

    fn over(path: Path, seconds: u32) -> Heard {
        let mut chance = Chance(88_172_645_463_325_252);
        let sent = seconds * 50;
        let mut coming: Vec<(f64, u32)> = Vec::new();
        for number in 0..sent {
            let mut at = f64::from(number) * 20.0 + 20.0 - path.jitter * (1.0 - chance.next()).ln();
            if chance.next() < path.spikes.0 {
                at += path.spikes.1 * chance.next();
            }
            if let Some((from, long)) = path.stall
                && (from..from + long).contains(&at)
            {
                at = from + long;
            }
            if chance.next() >= path.lost {
                coming.push((at, number));
                if path.twice && number > 0 {
                    coming.push((at, number - 1));
                }
            }
        }
        coming.sort_by(|one, other| one.partial_cmp(other).unwrap());
        let mut coming = coming.into_iter().peekable();
        let us = |ms: f64| (ms * 1000.0) as u64;
        let (mut playout, mut now) = (Playout::default(), 0.0);
        let mut heard = Heard {
            sent,
            ..Heard::default()
        };
        let mut delays = Vec::new();
        while now < f64::from(sent) * 20.0 - 200.0 {
            while let Some((at, number)) = coming.next_if(|(at, _)| *at <= now) {
                playout.arrived(packet(number), us(at));
            }
            let turn = playout.next(us(now));
            let long = match &turn {
                Turn::Packet { speed, .. } => {
                    assert!((0.995..=1.005).contains(speed), "{speed}");
                    let number = number(&turn).unwrap();
                    heard.played += 1;
                    heard.numbers.push(number);
                    delays.push(now - f64::from(number) * 20.0);
                    20.0 / speed
                }
                Turn::Conceal => {
                    heard.concealed += 1;
                    20.0
                }
                Turn::Rest => 5.0,
            };
            now += long * (1.0 + path.apart / 1e6);
        }
        heard.last = *delays.last().unwrap();
        delays.sort_by(f64::total_cmp);
        heard.middle = delays[delays.len() / 2];
        assert!(heard.numbers.windows(2).all(|pair| pair[0] < pair[1]), "none twice");
        heard
    }

    #[test]
    fn a_steady_path_is_played_as_it_comes_whichever_clock_is_faster() {
        for apart in [0.0, 100.0, -100.0] {
            // Ten minutes, in which such clocks come 60 ms apart.
            let path = Path {
                jitter: 1.0,
                apart,
                ..Path::default()
            };
            let heard = over(path, 600);
            assert_eq!(heard.concealed, 0, "{apart}");
            assert!(heard.numbers.windows(2).all(|pair| pair[1] == pair[0] + 1));
            assert!((20.0..45.0).contains(&heard.middle), "{apart}: {}", heard.middle);
            assert!((heard.last - heard.middle).abs() < 5.0, "{apart}: {}", heard.last);
        }
    }

    #[test]
    fn what_comes_unevenly_is_waited_for_and_no_longer_than_it_takes() {
        let path = Path {
            jitter: 5.0,
            spikes: (0.01, 80.0),
            apart: 50.0,
            ..Path::default()
        };
        let heard = over(path, 600);
        assert!(heard.share(heard.concealed) < 0.005, "{}", heard.concealed);
        assert!(heard.share(heard.played) > 0.99, "{}", heard.played);
        assert!(heard.middle < 130.0, "{}", heard.middle);
    }

    #[test]
    fn a_lost_packet_is_made_up_for_once_and_not_missed_where_each_is_sent_twice() {
        let path = |twice| Path {
            jitter: 8.0,
            spikes: (0.01, 60.0),
            lost: 0.02,
            twice,
            ..Path::default()
        };
        let once = over(path(false), 600);
        assert!(once.share(once.concealed) < 0.03, "{}", once.concealed);
        assert!(once.share(once.played) > 0.97, "{}", once.played);
        let twice = over(path(true), 600);
        assert!(twice.share(twice.concealed) < 0.004, "{}", twice.concealed);
        assert!(twice.share(twice.played) > 0.995, "{}", twice.played);
    }

    #[test]
    fn after_a_stall_the_present_is_played_and_not_what_was_held_up() {
        let path = Path {
            jitter: 3.0,
            stall: Some((30_000.0, 1500.0)),
            ..Path::default()
        };
        let heard = over(path, 60);
        assert!(heard.concealed <= 10, "{}", heard.concealed);
        assert!(heard.last < 80.0, "{}", heard.last);
        let passed_over = heard.numbers.windows(2).map(|pair| pair[1] - pair[0] - 1).max();
        assert!((60..80).contains(&passed_over.unwrap()), "{passed_over:?}");
    }

    /// Hours in which nothing sounds and nothing is sent, while the clocks come apart.
    #[test]
    fn after_a_long_silence_it_is_played_as_at_the_beginning() {
        for (silence_s, apart_us) in [(30, 0), (8 * 3600, 144_000), (8 * 3600, -144_000)] {
            let mut chance = Chance(88_172_645_463_325_252);
            let mut playout = Playout::default();
            for (first, start_us) in [(0, 1_000_000), (silence_s * 50, 1_000_000 + apart_us)] {
                let mut coming: Vec<(i64, u32)> = (first..first + 1000)
                    .map(|number| {
                        let jitter_us = -3000.0 * (1.0 - chance.next()).ln();
                        (start_us + place_us(number) + jitter_us as i64, number)
                    })
                    .collect();
                coming.sort();
                let mut now_us = coming[0].0;
                let mut coming = coming.into_iter().peekable();
                let (mut played, mut concealed) = (0, 0);
                while coming.peek().is_some() {
                    while let Some((at, number)) = coming.next_if(|(at, _)| *at <= now_us) {
                        playout.arrived(packet(number), at as u64);
                    }
                    now_us += match playout.next(now_us as u64) {
                        Turn::Packet { speed, .. } => {
                            played += 1;
                            (PACKET_US as f64 / speed) as i64
                        }
                        Turn::Conceal => {
                            concealed += 1;
                            PACKET_US as i64
                        }
                        Turn::Rest => 5000,
                    };
                }
                let what = format!("{silence_s} s, {apart_us} us, from {first}: {played}, {concealed}");
                assert!(concealed <= 3 && played >= 990, "{what}");
                while playout.next(now_us as u64) != Turn::Rest {
                    now_us += PACKET_US as i64;
                }
            }
        }
    }

    #[test]
    fn the_first_packet_waits_and_the_end_is_not_cut_off() {
        let mut playout = Playout::default();
        assert_eq!(playout.next(0), Turn::Rest);
        // As late as two packets can come and be waited for: the next has that long.
        playout.arrived(packet(10), 1_000_000);
        playout.arrived(packet(11), 1_060_000);
        assert_eq!(playout.next(1_030_000), Turn::Rest);
        assert_eq!(number(&playout.next(1_045_000)), Some(10));
        assert_eq!(number(&playout.next(1_065_000)), Some(11));
        for _ in 0..5 {
            assert_eq!(playout.next(1_085_000), Turn::Conceal);
        }
        assert_eq!(playout.next(1_185_000), Turn::Rest);
        assert_eq!(playout.next(1_190_000), Turn::Rest);
        // What was played already is not played again, also after the end.
        playout.arrived(packet(11), 1_200_000);
        assert_eq!(playout.next(1_300_000), Turn::Rest);
    }

    #[test]
    fn a_sender_that_counts_afresh_is_followed() {
        let mut playout = Playout::default();
        for number in 5000..5010 {
            playout.arrived(packet(number), u64::from(number - 5000) * 20_000);
        }
        assert_eq!(number(&playout.next(200_000)), Some(5007));
        playout.arrived(packet(3), 260_000);
        assert_eq!(number(&playout.next(270_000)), Some(3));

        // Other sound, whose numbers are not far from the last: it has to be said.
        playout.forget();
        playout.arrived(packet(0), 300_000);
        assert_eq!(number(&playout.next(310_000)), Some(0));
    }

    #[test]
    fn packets_nobody_asks_for_are_not_kept_without_end() {
        let mut playout = Playout::default();
        for number in 0..1000 {
            playout.arrived(packet(number), u64::from(number) * 20_000);
        }
        assert_eq!(playout.held.len(), MOST_HELD);
        // Numbers from anywhere break nothing.
        playout.arrived(packet(u32::MAX), u64::MAX);
        playout.next(u64::MAX);
        playout.arrived(packet(u32::MAX), 0);
        playout.next(0);
    }
}
