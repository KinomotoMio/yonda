//! A record summed up, a stretch of time to a row: what someone looks at first.

use std::collections::VecDeque;

use super::{Event, Line};

/// What happened in one stretch of a record.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Period {
    /// When it began, in seconds since the stream did.
    pub from_s: u64,
    /// What the pacer aimed for at its end, in bits and frames a second, once that is known.
    pub aimed: Option<(u32, u32)>,
    /// How many times the pacer changed what it aimed for, and how many times it stopped
    /// the stream.
    pub changes: u32,
    pub stops: u32,
    /// Frames handed to the connection, their bytes, and how many were keyframes.
    pub frames: u32,
    pub bytes: u64,
    pub keyframes: u32,
    /// Frames left out because the connection had not taken the ones before.
    pub left_out: u32,
    /// Keyframes the client asked for: each is a frame it could not use.
    pub keyframes_asked: u32,
    /// Frames the client said did not arrive whole, by how many of their pieces were
    /// missing: one, two, more, and all of them.
    pub short_one: u32,
    pub short_two: u32,
    pub short_more: u32,
    pub gone: u32,
    /// Frames the client said it had shown, and how long after they were handed to the
    /// connection the host heard so, in milliseconds: the middle one and the longest.
    pub shown: u32,
    pub heard_after_ms: Option<(u32, u32)>,
    /// Whether video was on the direct connection at its end.
    pub direct: bool,
    /// Of the direct connection's path: bytes sent and bytes given up as lost.
    pub path_sent: u64,
    pub path_lost: u64,
    /// The least and the most time, in microseconds, a packet took to be acknowledged.
    pub round_trip_us: Option<(u32, u32)>,
    /// The least the connection let itself have on its way at once, in bytes.
    pub least_window: Option<u32>,
}

impl Period {
    /// Bits a second handed to the connection, for a period `seconds` long.
    pub fn sent_bitrate(&self, seconds: u64) -> u64 {
        self.bytes * 8 / seconds.max(1)
    }

    /// Frames the client said did not arrive whole.
    pub fn incomplete(&self) -> u32 {
        self.short_one + self.short_two + self.short_more + self.gone
    }

    /// The share of the path's bytes that were lost, in hundredths of a percent.
    pub fn lost_per_ten_thousand(&self) -> Option<u64> {
        (self.path_sent > 0).then(|| self.path_lost * 10_000 / self.path_sent)
    }
}

/// `lines`, in order of time, summed up `seconds` at a time. Stretches in which nothing
/// happened are there too, so that rows are as far apart as they look.
pub fn periods(lines: &[Line], seconds: u64) -> Vec<Period> {
    let seconds = seconds.max(1);
    let Some(first) = lines.first() else { return Vec::new() };
    let begins = |us: u64| us / 1_000_000 / seconds * seconds;
    let mut periods = vec![Period {
        from_s: begins(first.us),
        ..Period::default()
    }];
    // When frames not yet reported shown were handed over, oldest first.
    let mut unreported: VecDeque<(u64, u64)> = VecDeque::new();
    let mut heard_after: Vec<u32> = Vec::new();
    let finish = |period: &mut Period, heard_after: &mut Vec<u32>| {
        heard_after.sort_unstable();
        period.heard_after_ms = heard_after
            .last()
            .map(|&longest| (heard_after[heard_after.len() / 2], longest));
        heard_after.clear();
    };
    for line in lines {
        let from_s = begins(line.us);
        while periods.last().is_some_and(|period| period.from_s < from_s) {
            let last = periods.last_mut().expect("there is one");
            finish(last, &mut heard_after);
            let next = Period {
                from_s: last.from_s + seconds,
                aimed: last.aimed,
                direct: last.direct,
                ..Period::default()
            };
            periods.push(next);
        }
        let period = periods.last_mut().expect("there is one");
        match line.event {
            Event::Sent { timestamp_us, bytes } => {
                period.frames += 1;
                period.bytes += u64::from(bytes);
                if unreported.len() >= 600 {
                    unreported.pop_front();
                }
                unreported.push_back((timestamp_us, line.us));
            }
            Event::Shown { timestamp_us } => {
                period.shown += 1;
                while let Some(&(timestamp, sent_us)) = unreported.front() {
                    if timestamp > timestamp_us {
                        break;
                    }
                    unreported.pop_front();
                    if timestamp == timestamp_us {
                        heard_after.push((line.us.saturating_sub(sent_us) / 1000).min(u64::from(u32::MAX)) as u32);
                    }
                }
            }
            Event::LeftOut {} => period.left_out += 1,
            Event::Turn {}
            | Event::Resumed {}
            | Event::Arrived { .. }
            | Event::Probe { .. }
            | Event::ProbeSent { .. }
            | Event::ProbeArrived { .. }
            | Event::Mend { .. }
            | Event::Gaps { .. }
            | Event::Background { .. }
            | Event::Sound { .. } => {}
            Event::Rate {
                bitrate,
                frames_per_second,
            } => {
                // The first is where the stream began, not a change.
                period.changes += u32::from(period.aimed.is_some());
                period.aimed = Some((bitrate, frames_per_second));
            }
            Event::Stopped {} => period.stops += 1,
            Event::Keyframe { .. } => period.keyframes += 1,
            Event::KeyframeAsked {} => period.keyframes_asked += 1,
            Event::Incomplete { received, pieces, .. } => match pieces.saturating_sub(received) {
                _ if received == 0 => period.gone += 1,
                1 => period.short_one += 1,
                2 => period.short_two += 1,
                _ => period.short_more += 1,
            },
            Event::Direct { connected } => period.direct = connected,
            Event::Path(span) => {
                period.path_sent += u64::from(span.sent);
                period.path_lost += u64::from(span.lost);
                if span.quickest_us > 0 {
                    let (quickest, slowest) = period.round_trip_us.unwrap_or((u32::MAX, 0));
                    period.round_trip_us = Some((quickest.min(span.quickest_us), slowest.max(span.slowest_us)));
                }
                period.least_window = Some(period.least_window.map_or(span.window, |least| least.min(span.window)));
            }
        }
    }
    finish(periods.last_mut().expect("there is one"), &mut heard_after);
    periods
}

/// What a whole record comes to: the few numbers one stream is set beside another by.
///
/// They say how a stream went, not why, and two records compare only as far as the screen
/// did the same in both: a still screen sends few frames whatever paces it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Measures {
    /// From the record's first line to its last, in microseconds.
    pub length_us: u64,
    /// For how long the client had a picture it could not go on from, and how many times:
    /// from a frame not arriving whole, being left out, or a keyframe being asked for, to
    /// a shown timestamp at or beyond the next keyframe or repair frame. An interval still
    /// open at the end counts to there.
    pub broken_us: u64,
    pub breaks: u32,
    /// How long each of those times was, in milliseconds: the middle one, the one nineteen
    /// in twenty were shorter than, and the longest. A client goes on showing the last
    /// whole picture, so each is a picture standing still for that long, and many short
    /// ones are not what a few long ones are to someone watching, at the same share of time.
    pub still_ms: Option<(u32, u32, u32)>,
    /// Pieces of frames that did not arrive, where the client said which: how many runs of
    /// them there were, and how many pieces the middle run and the longest were. Pieces
    /// are datagrams sent one after the other, so this is how a path loses them: one here
    /// and there, or many in a row.
    pub lost_in_a_row: Option<(u32, u16, u16)>,
    /// For how long the pacer had the stream stopped.
    pub stopped_us: u64,
    /// Frames handed to the connection, their bytes, and frames the client said it showed.
    pub frames: u32,
    pub bytes: u64,
    pub shown: u32,
    /// Keyframes sent, and frames that mend: what a client that could not use what came
    /// before was sent on its way with, and the bytes each took of all that were sent.
    pub keyframes: u32,
    pub keyframe_bytes: u64,
    pub mends: u32,
    pub mend_bytes: u64,
    /// Of the frames shown, the ones a picture came of: a client says "shown" of every frame it has
    /// dealt with, and of one that builds on a frame that never arrived there is nothing
    /// to show. Counted as the frames shown while the picture was not broken, and the
    /// frames that ended a break.
    pub pictures: u32,
    /// From handing a frame over to hearing it was shown, in milliseconds: the middle one,
    /// and the one nineteen in twenty were quicker than. The way back is in it.
    pub heard_after_ms: Option<(u32, u32)>,
    /// How many times the pacer changed what it aimed for.
    pub changes: u32,
    /// Probes the pacer asked for, and the bytes that carry nothing sent for them.
    pub probes: u32,
    pub probe_bytes: u64,
    /// The bits a second the pacer aimed for, by how long it did: what it was at or under
    /// for a twentieth of the time, and for half of it. A stream that spent a minute in
    /// ten far below what its path carries shows in the first.
    pub aimed_bitrate: Option<(u32, u32)>,
}

impl Measures {
    /// The share of the record the picture was broken for, in hundredths of a percent.
    pub fn broken_per_ten_thousand(&self) -> u64 {
        self.broken_us * 10_000 / self.length_us.max(1)
    }

    /// Bits a second handed to the connection.
    pub fn sent_bitrate(&self) -> u64 {
        self.bytes * 8_000_000 / self.length_us.max(1)
    }

    /// Frames a picture came of in ten seconds.
    pub fn pictures_in_ten_seconds(&self) -> u64 {
        u64::from(self.pictures) * 10_000_000 / self.length_us.max(1)
    }

    /// Frames shown in ten seconds.
    pub fn shown_in_ten_seconds(&self) -> u64 {
        u64::from(self.shown) * 10_000_000 / self.length_us.max(1)
    }
}

/// `lines`, in order of time, as [`Measures`].
pub fn measures(lines: &[Line]) -> Measures {
    let (Some(first), Some(last)) = (lines.first(), lines.last()) else {
        return Measures::default();
    };
    let mut measures = Measures {
        length_us: last.us - first.us,
        ..Measures::default()
    };
    let mut unreported: VecDeque<(u64, u64)> = VecDeque::new();
    let mut heard_after: Vec<u32> = Vec::new();
    let mut stills: Vec<u32> = Vec::new();
    let mut lost_in_a_row: Vec<u16> = Vec::new();
    // The frame handed over last, and its bytes: a keyframe or a frame that mends is said
    // to be one on the line after.
    let mut last_sent: Option<(u64, u32)> = None;
    let milliseconds = |us: u64| (us / 1000).min(u64::from(u32::MAX)) as u32;
    // When the picture broke, and the first keyframe or repair frame sent since.
    let mut broken: Option<(u64, Option<u64>)> = None;
    let mut stopped: Option<u64> = None;
    // What the pacer aimed for and since when, and for how long it aimed for what.
    let mut aimed: Option<(u32, u64)> = None;
    let mut aimed_for: Vec<(u32, u64)> = Vec::new();
    for line in lines {
        match line.event {
            Event::Sent { timestamp_us, bytes } => {
                measures.frames += 1;
                measures.bytes += u64::from(bytes);
                last_sent = Some((timestamp_us, bytes));
                if unreported.len() >= 600 {
                    unreported.pop_front();
                }
                unreported.push_back((timestamp_us, line.us));
            }
            Event::Shown { timestamp_us } => {
                measures.shown += 1;
                while let Some(&(timestamp, sent_us)) = unreported.front() {
                    if timestamp > timestamp_us {
                        break;
                    }
                    unreported.pop_front();
                    if timestamp == timestamp_us {
                        heard_after.push(milliseconds(line.us.saturating_sub(sent_us)));
                    }
                }
                match broken {
                    None => measures.pictures += 1,
                    Some((since, Some(keyframe))) if timestamp_us >= keyframe => {
                        measures.broken_us += line.us - since;
                        stills.push(milliseconds(line.us - since));
                        measures.pictures += 1;
                        broken = None;
                    }
                    Some(_) => {}
                }
            }
            Event::LeftOut {} | Event::Incomplete { .. } | Event::KeyframeAsked {} => {
                if broken.is_none() {
                    measures.breaks += 1;
                    broken = Some((line.us, None));
                }
            }
            // Either is something the client can go on from once it is shown.
            Event::Keyframe { timestamp_us } | Event::Mend { timestamp_us } => {
                let bytes = last_sent
                    .filter(|&(sent, _)| sent == timestamp_us)
                    .map_or(0, |(_, bytes)| u64::from(bytes));
                if matches!(line.event, Event::Keyframe { .. }) {
                    measures.keyframes += 1;
                    measures.keyframe_bytes += bytes;
                } else {
                    measures.mends += 1;
                    measures.mend_bytes += bytes;
                }
                if let Some((_, keyframe @ None)) = &mut broken {
                    *keyframe = Some(timestamp_us);
                }
            }
            Event::Rate { bitrate, .. } => {
                if let Some((bitrate, since)) = aimed {
                    measures.changes += 1;
                    aimed_for.push((bitrate, line.us - since));
                }
                aimed = Some((bitrate, line.us));
            }
            Event::Stopped {} => stopped = stopped.or(Some(line.us)),
            Event::Resumed {} => {
                if let Some(since) = stopped.take() {
                    measures.stopped_us += line.us - since;
                }
            }
            Event::Probe { .. } => measures.probes += 1,
            Event::ProbeSent { bytes, .. } => measures.probe_bytes += u64::from(bytes),
            Event::Gaps { ref runs, .. } => lost_in_a_row.extend(runs.iter().map(|&(_, count)| count)),
            Event::Turn {}
            | Event::Arrived { .. }
            | Event::ProbeArrived { .. }
            | Event::Direct { .. }
            | Event::Path(_)
            | Event::Background { .. }
            | Event::Sound { .. } => {}
        }
    }
    if let Some((since, _)) = broken {
        measures.broken_us += last.us - since;
        stills.push(milliseconds(last.us - since));
    }
    lost_in_a_row.sort_unstable();
    measures.lost_in_a_row = lost_in_a_row.last().map(|&longest| {
        (
            lost_in_a_row.len() as u32,
            lost_in_a_row[lost_in_a_row.len() / 2],
            longest,
        )
    });
    stills.sort_unstable();
    measures.still_ms = stills
        .last()
        .map(|&longest| (stills[stills.len() / 2], stills[stills.len() * 19 / 20], longest));
    if let Some(since) = stopped {
        measures.stopped_us += last.us - since;
    }
    if let Some((bitrate, since)) = aimed {
        aimed_for.push((bitrate, last.us - since));
    }
    aimed_for.sort_unstable();
    let whole: u64 = aimed_for.iter().map(|&(_, us)| us).sum();
    let under = |share: u64| {
        let mut passed = 0;
        aimed_for.iter().find_map(|&(bitrate, us)| {
            passed += us;
            (passed * 20 >= whole * share).then_some(bitrate)
        })
    };
    measures.aimed_bitrate = under(1).zip(under(10));
    heard_after.sort_unstable();
    measures.heard_after_ms = heard_after.last().map(|_| {
        (
            heard_after[heard_after.len() / 2],
            heard_after[heard_after.len() * 19 / 20],
        )
    });
    measures
}

#[cfg(test)]
mod tests {
    use super::super::Span;
    use super::*;

    #[test]
    fn a_record_comes_to_how_long_the_picture_was_broken_and_how_late_frames_were() {
        let sent = |ms: u64, timestamp_us: u64| {
            at(
                ms,
                Event::Sent {
                    timestamp_us,
                    bytes: 12_500,
                },
            )
        };
        let shown = |ms: u64, timestamp_us: u64| at(ms, Event::Shown { timestamp_us });
        let rate = |ms: u64, bitrate: u32| {
            at(
                ms,
                Event::Rate {
                    bitrate,
                    frames_per_second: 30,
                },
            )
        };
        let lines = [
            rate(0, 2_000_000),
            sent(0, 1),
            shown(50, 1),
            sent(100, 2),
            // Frame 2 did not arrive whole: the picture is broken from when that is heard,
            at(
                180,
                Event::Incomplete {
                    timestamp_us: Some(2),
                    received: 1,
                    pieces: 4,
                },
            ),
            at(
                180,
                Event::Gaps {
                    timestamp_us: 2,
                    runs: vec![(0, 2), (3, 1)],
                },
            ),
            // being asked for a keyframe is the same break,
            at(190, Event::KeyframeAsked {}),
            sent(200, 3),
            // a frame shown that was sent before the keyframe does not mend it,
            shown(260, 1),
            sent(300, 4),
            at(300, Event::Keyframe { timestamp_us: 4 }),
            rate(300, 250_000),
            rate(380, 3_000_000),
            // and the keyframe shown does.
            shown(380, 4),
            sent(400, 5),
            shown(520, 5),
            at(600, Event::Stopped {}),
            at(900, Event::Resumed {}),
            // Left out at the end, and never mended: broken to the end.
            at(
                920,
                Event::Probe {
                    cluster: 1,
                    bitrate: 6_000_000,
                    bytes: 11_250,
                    packets: 5,
                },
            ),
            at(
                921,
                Event::ProbeSent {
                    cluster: 1,
                    index: 0,
                    bytes: 1200,
                },
            ),
            at(
                923,
                Event::ProbeSent {
                    cluster: 1,
                    index: 1,
                    bytes: 1200,
                },
            ),
            at(950, Event::LeftOut {}),
            at(1000, Event::Turn {}),
        ];
        let measures = measures(&lines);
        assert_eq!(
            measures,
            Measures {
                length_us: 1_000_000,
                broken_us: 200_000 + 50_000,
                breaks: 2,
                still_ms: Some((200, 200, 200)),
                // Runs of two and of one: the upper of the two is the middle.
                lost_in_a_row: Some((2, 2, 2)),
                stopped_us: 300_000,
                frames: 5,
                bytes: 62_500,
                shown: 4,
                keyframes: 1,
                keyframe_bytes: 12_500,
                mends: 0,
                mend_bytes: 0,
                // Not the one shown while the picture was broken.
                pictures: 3,
                // 50, 80 and 120 ms; the frame shown twice counts once.
                heard_after_ms: Some((80, 120)),
                changes: 2,
                probes: 1,
                probe_bytes: 2400,
                // 250 kbit/s for 80 ms, 2 Mbit/s for 300, 3 Mbit/s for 620.
                aimed_bitrate: Some((250_000, 3_000_000)),
            }
        );
        assert_eq!(measures.broken_per_ten_thousand(), 2_500);
        assert_eq!(measures.sent_bitrate(), 500_000);
        assert_eq!(measures.shown_in_ten_seconds(), 40);
        assert_eq!(measures.pictures_in_ten_seconds(), 30);
        assert_eq!(super::measures(&[]), Measures::default());
    }

    fn at(ms: u64, event: Event) -> Line {
        Line { us: ms * 1000, event }
    }

    #[test]
    fn a_record_is_summed_up_a_stretch_at_a_time() {
        let lines = [
            at(
                0,
                Event::Rate {
                    bitrate: 2_000_000,
                    frames_per_second: 20,
                },
            ),
            at(100, Event::Direct { connected: true }),
            at(
                200,
                Event::Sent {
                    timestamp_us: 1,
                    bytes: 50_000,
                },
            ),
            at(200, Event::Keyframe { timestamp_us: 1 }),
            at(
                250,
                Event::Sent {
                    timestamp_us: 2,
                    bytes: 1_000,
                },
            ),
            at(
                260,
                Event::Path(Span {
                    sent: 40_000,
                    lost: 1_000,
                    quickest_us: 30_000,
                    slowest_us: 90_000,
                    window: 70_000,
                    ..Span::default()
                }),
            ),
            at(
                300,
                Event::Path(Span {
                    sent: 10_000,
                    quickest_us: 20_000,
                    slowest_us: 40_000,
                    window: 5_000,
                    ..Span::default()
                }),
            ),
            at(500, Event::Shown { timestamp_us: 1 }),
            at(900, Event::Shown { timestamp_us: 2 }),
            at(950, Event::LeftOut {}),
            at(
                950,
                Event::Rate {
                    bitrate: 1_000_000,
                    frames_per_second: 20,
                },
            ),
            at(960, Event::KeyframeAsked {}),
            at(
                970,
                Event::Incomplete {
                    timestamp_us: Some(3),
                    received: 9,
                    pieces: 10,
                },
            ),
            at(
                971,
                Event::Incomplete {
                    timestamp_us: Some(4),
                    received: 2,
                    pieces: 10,
                },
            ),
            at(
                972,
                Event::Incomplete {
                    timestamp_us: None,
                    received: 0,
                    pieces: 0,
                },
            ),
            // Nothing for two seconds, then a stop.
            at(3_100, Event::Turn {}),
            at(3_100, Event::Stopped {}),
        ];
        let periods = periods(&lines, 1);
        assert_eq!(
            periods.iter().map(|period| period.from_s).collect::<Vec<_>>(),
            [0, 1, 2, 3]
        );
        assert_eq!(
            periods[0],
            Period {
                from_s: 0,
                aimed: Some((1_000_000, 20)),
                changes: 1,
                stops: 0,
                frames: 2,
                bytes: 51_000,
                keyframes: 1,
                left_out: 1,
                keyframes_asked: 1,
                short_one: 1,
                short_two: 0,
                short_more: 1,
                gone: 1,
                shown: 2,
                heard_after_ms: Some((650, 650)),
                direct: true,
                path_sent: 50_000,
                path_lost: 1_000,
                round_trip_us: Some((20_000, 90_000)),
                least_window: Some(5_000),
            }
        );
        assert_eq!(periods[0].sent_bitrate(1), 408_000);
        assert_eq!(periods[0].lost_per_ten_thousand(), Some(200));
        assert_eq!(periods[0].incomplete(), 3);
        // What holds until it changes is carried into stretches where nothing happens.
        assert_eq!(
            periods[1],
            Period {
                from_s: 1,
                aimed: Some((1_000_000, 20)),
                direct: true,
                ..Period::default()
            }
        );
        assert_eq!(periods[3].stops, 1);
        assert_eq!(periods[3].lost_per_ten_thousand(), None);
        assert!(super::periods(&[], 10).is_empty());
    }
}
