//! A pacer with a record kept of everything it is told and everything it says, and the
//! other way round: a record played back to a pacer.

use std::sync::Arc;
use std::time::{Duration, Instant};

use yonda_protocol::record::{About, Event, Line};
use yonda_protocol::strategy::Choice;

use super::{Measured, Pacer, Probe, Rate, Turn, pacer};
use crate::record::Record;

/// `pacer`, with everything it is told and says from `now` on kept in `record`, after what
/// it aims for to begin with.
///
/// The pacer is told every moment to the microsecond, as the record keeps it, so that it
/// is told the same when the record is played back.
pub fn recording(pacer: Box<dyn Pacer>, record: Arc<Record>, now: Instant) -> Box<dyn Pacer> {
    let recording = Recording { pacer, record };
    recording.aims(Some(recording.pacer.rate()), now);
    Box::new(recording)
}

struct Recording {
    pacer: Box<dyn Pacer>,
    record: Arc<Record>,
}

impl Recording {
    fn aims(&self, rate: Option<Rate>, now: Instant) -> Option<Rate> {
        if let Some(rate) = rate {
            self.record.note(
                now,
                Event::Rate {
                    bitrate: rate.bitrate,
                    frames_per_second: rate.frames_per_second,
                },
            );
        }
        rate
    }
}

impl Pacer for Recording {
    fn rate(&self) -> Rate {
        self.pacer.rate()
    }

    fn sent(&mut self, timestamp_us: u64, bytes: usize, now: Instant) -> Option<Rate> {
        let now = self.record.as_kept(now);
        let bytes_noted = bytes.min(u32::MAX as usize) as u32;
        self.record.note(
            now,
            Event::Sent {
                timestamp_us,
                bytes: bytes_noted,
            },
        );
        let rate = self.pacer.sent(timestamp_us, bytes, now);
        self.aims(rate, now)
    }

    fn shown(&mut self, timestamp_us: u64, now: Instant) -> Option<Rate> {
        let now = self.record.as_kept(now);
        self.record.note(now, Event::Shown { timestamp_us });
        let rate = self.pacer.shown(timestamp_us, now);
        self.aims(rate, now)
    }

    fn left_out(&mut self, now: Instant) -> Option<Rate> {
        let now = self.record.as_kept(now);
        self.record.note(now, Event::LeftOut {});
        let rate = self.pacer.left_out(now);
        self.aims(rate, now)
    }

    fn arrived(&mut self, timestamp_us: u64, client_us: u64, now: Instant) -> Option<Rate> {
        let now = self.record.as_kept(now);
        self.record.note(
            now,
            Event::Arrived {
                timestamp_us,
                client_us,
            },
        );
        let rate = self.pacer.arrived(timestamp_us, client_us, now);
        self.aims(rate, now)
    }

    fn incomplete(&mut self, timestamp_us: Option<u64>, received: u16, pieces: u16, now: Instant) -> Option<Rate> {
        let now = self.record.as_kept(now);
        self.record.note(
            now,
            Event::Incomplete {
                timestamp_us,
                received,
                pieces,
            },
        );
        let rate = self.pacer.incomplete(timestamp_us, received, pieces, now);
        self.aims(rate, now)
    }

    fn turn(&mut self, now: Instant) -> Turn {
        let now = self.record.as_kept(now);
        self.record.note(now, Event::Turn {});
        let turn = self.pacer.turn(now);
        match turn {
            Turn::Same => {}
            Turn::Stopped => self.record.note(now, Event::Stopped {}),
            Turn::Resumed(rate) => {
                self.record.note(now, Event::Resumed {});
                self.aims(rate, now);
            }
        }
        turn
    }

    fn direct(&mut self, connected: bool, now: Instant) -> Option<Rate> {
        let now = self.record.as_kept(now);
        self.record.note(now, Event::Direct { connected });
        let rate = self.pacer.direct(connected, now);
        self.aims(rate, now)
    }

    fn probes(&mut self, now: Instant) -> Vec<Probe> {
        let now = self.record.as_kept(now);
        let probes = self.pacer.probes(now);
        for probe in &probes {
            self.record.note(
                now,
                Event::Probe {
                    cluster: probe.cluster,
                    bitrate: probe.bitrate,
                    bytes: probe.bytes,
                    packets: probe.packets,
                },
            );
        }
        probes
    }

    fn probe_sent(&mut self, cluster: u32, index: u16, bytes: u32, now: Instant) {
        let now = self.record.as_kept(now);
        self.record.note(now, Event::ProbeSent { cluster, index, bytes });
        self.pacer.probe_sent(cluster, index, bytes, now);
    }

    fn probe_arrived(&mut self, cluster: u32, index: u16, client_us: u64, now: Instant) -> Option<Rate> {
        let now = self.record.as_kept(now);
        self.record.note(
            now,
            Event::ProbeArrived {
                cluster,
                index,
                client_us,
            },
        );
        let rate = self.pacer.probe_arrived(cluster, index, client_us, now);
        self.aims(rate, now)
    }

    fn stopped(&self) -> bool {
        self.pacer.stopped()
    }

    fn measured(&self, now: Instant) -> Option<Measured> {
        let now = self.record.as_kept(now);
        self.pacer.measured(now)
    }
}

/// Plays a record back to another pacer: the one `choice` names, or the kind the record
/// was made with. It is told everything the stream's own pacer was told, at the same
/// moments counted from `origin`, and what comes back is the record with what this pacer
/// said in place of what that one did.
///
/// What this shows is what the pacer would have decided had the same things happened. It
/// is not what would have happened: had it aimed for another rate, other frames would have
/// been sent, and the path would have treated them differently. The two agree until the
/// first decision that differs, and that one is what to look at.
pub fn replay(about: &About, lines: &[Line], choice: Option<&Choice>, origin: Instant) -> Result<Record, String> {
    let recorded;
    let choice = match choice {
        Some(choice) => choice,
        None => {
            recorded = Choice::parse(&about.pacing)?;
            &recorded
        }
    };
    let at = |us: u64| origin + Duration::from_micros(us);
    let began = at(lines.first().map_or(0, |line| line.us));
    let made = pacer(Some(choice), about.width, about.height, about.frames_per_second, began)?;
    let record = Arc::new(Record::new(
        About {
            yonda: env!("CARGO_PKG_VERSION").to_string(),
            pacing: choice.to_string(),
            ..about.clone()
        },
        origin,
    ));
    let mut pacer = recording(made, Arc::clone(&record), began);
    for line in lines {
        let now = at(line.us);
        match line.event {
            Event::Sent { timestamp_us, bytes } => {
                pacer.sent(timestamp_us, bytes as usize, now);
            }
            Event::Shown { timestamp_us } => {
                pacer.shown(timestamp_us, now);
            }
            Event::LeftOut {} => {
                pacer.left_out(now);
            }
            Event::Arrived {
                timestamp_us,
                client_us,
            } => {
                pacer.arrived(timestamp_us, client_us, now);
            }
            Event::Incomplete {
                timestamp_us,
                received,
                pieces,
            } => {
                pacer.incomplete(timestamp_us, received, pieces, now);
            }
            Event::ProbeSent { cluster, index, bytes } => pacer.probe_sent(cluster, index, bytes, now),
            Event::ProbeArrived {
                cluster,
                index,
                client_us,
            } => {
                pacer.probe_arrived(cluster, index, client_us, now);
            }
            Event::Turn {} => {
                pacer.turn(now);
                // Asked for after every turn, as a stream does.
                pacer.probes(now);
            }
            // What the stream's own pacer said.
            Event::Rate { .. } | Event::Stopped {} | Event::Resumed {} | Event::Probe { .. } => {}
            Event::Direct { connected } => {
                pacer.direct(connected, now);
            }
            Event::Keyframe { .. }
            | Event::Mend { .. }
            | Event::KeyframeAsked {}
            | Event::Gaps { .. }
            | Event::Path(_)
            | Event::Background { .. }
            | Event::Sound { .. } => {
                record.note_at(line.us, line.event.clone());
            }
        }
    }
    drop(pacer);
    Arc::try_unwrap(record).map_err(|_| "the record is still being written".to_string())
}

#[cfg(test)]
mod tests {
    use yonda_protocol::record::VERSION;

    use super::*;

    fn about(pacing: &str) -> About {
        About {
            yonda_record: VERSION,
            yonda: "0.1.0".to_string(),
            pacing: pacing.to_string(),
            transport: None,
            repair: None,
            width: 2560,
            height: 1600,
            frames_per_second: 30,
        }
    }

    /// A stream that goes well for ten seconds and then has frames arrive later and later,
    /// recorded as a session would.
    fn recorded(pacing: &str, began: Instant) -> Record {
        let record = Arc::new(Record::new(about(pacing), began));
        let made = pacer(Some(&Choice::parse(pacing).unwrap()), 2560, 1600, 30, began).unwrap();
        let mut pacer = recording(made, Arc::clone(&record), began);
        // Each frame is handed over, and reported shown a while later, by when others have
        // been handed over: the later, the more of them.
        let mut happens: Vec<(u64, Option<u64>, u64)> = Vec::new();
        for frame in 0..600u64 {
            let sent = frame * 33;
            let late = if frame < 300 { 40 } else { 40 + (frame - 300) * 6 };
            happens.push((sent, None, frame));
            happens.push((sent + late, Some(frame), frame));
        }
        happens.sort();
        for (ms, shown, frame) in happens {
            let now = began + Duration::from_millis(ms);
            pacer.turn(now);
            match shown {
                Some(frame) => {
                    pacer.shown(frame, now);
                }
                None => {
                    pacer.sent(frame, 6_000, now);
                    if frame == 0 {
                        record.note(now, Event::Keyframe { timestamp_us: 0 });
                    }
                }
            }
        }
        drop(pacer);
        Arc::try_unwrap(record).ok().unwrap()
    }

    #[test]
    fn a_record_played_back_to_the_pacer_that_made_it_gives_the_same_record() {
        let began = Instant::now();
        let record = recorded("steps", began);
        let mut lines = record.lines();
        lines.sort_by_key(|line| line.us);
        let said = |lines: &[Line]| {
            lines
                .iter()
                .filter(|line| matches!(line.event, Event::Rate { .. } | Event::Stopped {} | Event::Resumed {}))
                .cloned()
                .collect::<Vec<_>>()
        };
        assert!(
            said(&lines).len() > 3,
            "the pacer had something to say: {:?}",
            said(&lines)
        );

        // From another moment altogether: only the time since the beginning counts.
        let again = replay(record.about(), &lines, None, began + Duration::from_secs(1000)).unwrap();
        let mut again_lines = again.lines();
        again_lines.sort_by_key(|line| line.us);
        assert_eq!(again_lines, lines);
        assert_eq!(again.about().pacing, "steps");
    }

    #[test]
    fn sound_on_a_record_changes_nothing_a_pacer_decides() {
        let began = Instant::now();
        let record = recorded("steps", began);
        let lines = record.lines();
        let sound = |second: u64| Line {
            us: second * 1_000_000 + 7,
            event: Event::Sound {
                packets: 50,
                bytes: 15_000,
                twice: 3,
            },
        };
        let mut with_sound: Vec<Line> = lines.iter().cloned().chain((1..20).map(sound)).collect();
        with_sound.sort_by_key(|line| line.us);
        let played = |lines: &[Line]| replay(record.about(), lines, None, began).unwrap().lines();
        let (without, mut with) = (played(&lines), played(&with_sound));
        let all = with.len();
        with.retain(|line| !matches!(line.event, Event::Sound { .. }));
        assert_eq!(all - with.len(), 19, "it is still on the record");
        assert_eq!(with, without);
    }

    #[test]
    fn a_record_of_a_stream_that_was_probed_plays_back_the_same() {
        let began = Instant::now();
        let pacing = "gcc:probing=1";
        let record = Arc::new(Record::new(about(pacing), began));
        let made = pacer(Some(&Choice::parse(pacing).unwrap()), 2560, 1600, 30, began).unwrap();
        let mut pacer = recording(made, Arc::clone(&record), began);
        pacer.direct(true, began);
        let at = |frame: u64, us: u64| began + Duration::from_micros(frame * 33_000 + us);
        for frame in 0..300u64 {
            pacer.turn(at(frame, 0));
            // A path that carries 4 Mbit/s: a probe's datagrams arrive 2.4 ms apart at best.
            for probe in pacer.probes(at(frame, 0)) {
                let apart = (1200.0 * 8.0 / f64::from(probe.bitrate) * 1e6) as u64;
                for index in 0..8u16 {
                    let sent = u64::from(index) * apart.min(1_000);
                    pacer.probe_sent(probe.cluster, index, 1200, at(frame, sent));
                }
                for index in 0..8u16 {
                    let arrived = 10_000 + u64::from(index) * apart.max(2_400);
                    pacer.probe_arrived(
                        probe.cluster,
                        index,
                        frame * 33_000 + arrived,
                        at(frame, arrived + 1_000),
                    );
                }
            }
            pacer.sent(frame, 3_000, at(frame, 31_000));
            pacer.arrived(frame, frame * 33_000 + 31_500, at(frame, 32_000));
        }
        drop(pacer);
        let record = Arc::try_unwrap(record).ok().unwrap();
        let mut lines = record.lines();
        lines.sort_by_key(|line| line.us);
        let count = |wanted: fn(&Event) -> bool| lines.iter().filter(|line| wanted(&line.event)).count();
        // It probed when it started and while little was sent, and a probe moved it.
        assert!(count(|event| matches!(event, Event::Probe { .. })) >= 3);
        assert!(count(|event| matches!(event, Event::ProbeArrived { .. })) >= 24);
        assert!(count(|event| matches!(event, Event::Rate { .. })) >= 2, "{lines:?}");

        let again = replay(record.about(), &lines, None, began + Duration::from_secs(1000)).unwrap();
        let mut again_lines = again.lines();
        again_lines.sort_by_key(|line| line.us);
        assert_eq!(again_lines, lines);
    }

    #[test]
    fn a_record_played_back_to_another_pacer_says_what_that_one_would_have_decided() {
        let began = Instant::now();
        let record = recorded("steps", began);
        let lines = record.lines();
        let held = replay(
            record.about(),
            &lines,
            Some(&Choice::parse("fixed:rate=3000000").unwrap()),
            began,
        )
        .unwrap();
        assert_eq!(held.about().pacing, "fixed:rate=3000000");
        let held = held.lines();
        // It holds its rate whatever it is told, and was told all of it.
        let rates: Vec<&Line> = held
            .iter()
            .filter(|line| matches!(line.event, Event::Rate { .. }))
            .collect();
        assert_eq!(
            rates,
            [&Line {
                us: 0,
                event: Event::Rate {
                    bitrate: 3_000_000,
                    frames_per_second: 30
                }
            }]
        );
        let told = |lines: &[Line]| {
            lines
                .iter()
                .filter(|line| {
                    matches!(
                        line.event,
                        Event::Sent { .. } | Event::Shown { .. } | Event::Keyframe { .. }
                    )
                })
                .count()
        };
        assert_eq!(told(&held), told(&lines));
        assert_eq!(told(&held), 1201);

        assert!(replay(record.about(), &lines, Some(&Choice::parse("nothing").unwrap()), began).is_err());
    }
}
