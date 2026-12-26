//! What a stream and the path under it did, as numbers: the shape in which it is kept while
//! a stream runs, and in which it leaves the program as a report that can be attached to
//! an issue and played back.
//!
//! Numbers only. Nothing of what was on screen, and no names or addresses.
//!
//! A record is text, a JSON object to a line. The first line says what the record is of
//! ([`About`]); every line after it is one thing that happened and when ([`Line`]). A
//! reader passes over lines it does not know, so a later version can add kinds of event.
//!
//! Lines are written in the order they were noted, and the path's are noted up to a second
//! after they happened; [`read`] puts them in order of time. [`periods`] sums a record up.

mod digest;

pub use digest::{Measures, Period, measures, periods};

use std::time::Duration;

use serde::{Deserialize, Serialize};

/// The version of this format. It goes up when a line that exists changes its meaning, not
/// when a kind of line is added.
pub const VERSION: u32 = 1;

/// The first line of a record: what it is a record of.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct About {
    /// The version of the format ([`VERSION`]). Its name marks the line as a record's first.
    pub yonda_record: u32,
    /// The version of the program that made the record.
    pub yonda: String,
    /// The pacing strategy the stream ran with, as it would be chosen: `steps`, or
    /// `fixed:rate=3000000`.
    pub pacing: String,
    /// The transport strategy its direct connection was carried with, written the same
    /// way; not there in a record from before this was kept, or of a host that offers no
    /// such connection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transport: Option<String>,
    /// What a loss was answered with, written the same way; not there in a record from
    /// before there was a choice, when it was a keyframe.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repair: Option<String>,
    /// The picture, in pixels, and the most frames a second it was asked for.
    pub width: u32,
    pub height: u32,
    pub frames_per_second: u32,
}

/// One thing that happened, and when.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Line {
    /// Microseconds since the stream began.
    pub us: u64,
    #[serde(flatten)]
    pub event: Event,
}

/// What can happen to a stream. The first six are what a pacer is told, and so are
/// `direct`, `probe_sent` and `probe_arrived`; the three after the six are what it said, and so is
/// `probe`; the rest is what else is known of the stream and its path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Event {
    /// A frame was handed to the connection.
    Sent {
        timestamp_us: u64,
        bytes: u32,
    },
    /// The client said it had shown the frame with this timestamp.
    Shown {
        timestamp_us: u64,
    },
    /// A frame was left out, because the connection had not taken the ones before it.
    LeftOut {},
    /// The client said the frame with this timestamp arrived whole when its own clock,
    /// which starts anywhere, read `client_us` microseconds.
    Arrived {
        timestamp_us: u64,
        client_us: u64,
    },
    /// The client said a frame sent in datagrams will not arrive whole: `received` of its
    /// `pieces` did. Both are 0, and there is no timestamp, when nothing of it arrived.
    Incomplete {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timestamp_us: Option<u64>,
        received: u16,
        pieces: u16,
    },
    /// The frame sent with this timestamp mends: it builds only on frames the client said
    /// it decoded, and was sent because the client could not use what came before. What a
    /// keyframe does after a loss, for the bits of any other frame.
    Mend {
        timestamp_us: u64,
    },
    /// Which pieces of the frame the line before this said was incomplete did not arrive:
    /// each run of them as the first piece and how many. A frame's pieces are sent one
    /// after the other, so a run is datagrams lost in a row, which is what says whether
    /// spare datagrams would have made the frame up. Not there for a frame nothing of
    /// which arrived, nor from a client that does not say.
    Gaps {
        timestamp_us: u64,
        runs: Vec<(u16, u16)>,
    },
    /// The pacer was asked whether sending has to stop or can go on, as it is several times
    /// a second whatever else happens. Kept so that a record is played back to a pacer at
    /// the moments the stream's own pacer was asked.
    Turn {},
    /// What the pacer aims for from here on. Also the first thing in a record.
    Rate {
        bitrate: u32,
        frames_per_second: u32,
    },
    /// The viewer's ceiling in bits per second, applied after pacing. Zero clears it.
    Background {
        bitrate: u32,
    },
    /// The pacer stopped the stream, because what was sent was not arriving.
    Stopped {},
    Resumed {},
    /// The frame with this timestamp was a keyframe.
    Keyframe {
        timestamp_us: u64,
    },
    /// The client asked for a keyframe: it had lost part of a frame, and with it every
    /// frame after until the next keyframe.
    KeyframeAsked {},
    /// Video went over to the direct connection, or back to the one the client came in on.
    Direct {
        connected: bool,
    },
    /// A twentieth of a second of the direct connection's path.
    Path(Span),
    /// The pacer asked for a probe: at least `bytes` in at least `packets` datagrams that
    /// carry nothing, sent at `bitrate`, to find out whether the path carries that.
    Probe {
        cluster: u32,
        bitrate: u32,
        bytes: u32,
        packets: u16,
    },
    /// The `index`th datagram of probe `cluster`, of `bytes`, was handed to the connection.
    ProbeSent {
        cluster: u32,
        index: u16,
        bytes: u32,
    },
    /// The client said that datagram arrived when its own clock read `client_us`.
    ProbeArrived {
        cluster: u32,
        index: u16,
        client_us: u64,
    },
    /// Sound was sent since the line before this one, or lately if there is none: so many
    /// `packets` of 20 ms in so many `bytes`, headers included, `twice` of them with the
    /// packet before again. Once a second at most, and only while there is any. What it
    /// takes is taken from the pictures, and the pacer is not told.
    Sound {
        packets: u32,
        bytes: u32,
        twice: u32,
    },
}

/// A record as text.
pub fn write<'a>(about: &About, lines: impl IntoIterator<Item = &'a Line>) -> String {
    let mut text = serde_json::to_string(about).unwrap_or_default();
    text.push('\n');
    for line in lines {
        text.push_str(&serde_json::to_string(line).unwrap_or_default());
        text.push('\n');
    }
    text
}

/// A record from text. Lines that are not known are passed over; an error says why the
/// text is not a record this version can read.
pub fn read(text: &str) -> Result<(About, Vec<Line>), String> {
    let mut lines = text.lines().filter(|line| !line.trim().is_empty());
    let first = lines.next().ok_or("the record is empty")?;
    let about: About =
        serde_json::from_str(first).map_err(|_| "the first line does not say what this is a record of".to_string())?;
    if about.yonda_record != VERSION {
        return Err(format!(
            "this is version {} of the record, and this program reads version {VERSION}",
            about.yonda_record
        ));
    }
    let mut lines: Vec<Line> = lines.filter_map(|line| serde_json::from_str(line).ok()).collect();
    // Lines of the same moment stay in the order they were written.
    lines.sort_by_key(|line| line.us);
    Ok((about, lines))
}

/// A twentieth of a second of a path.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Span {
    /// When it began, in milliseconds since the connection did.
    pub at_ms: u64,
    /// Bytes sent, acknowledged, and given up as lost. Given up is not the same as lost: a
    /// packet that arrives after later ones have been acknowledged was given up on first.
    /// What did not arrive is told by [`Event::Incomplete`].
    pub sent: u32,
    pub acknowledged: u32,
    pub lost: u32,
    /// The least and the most time, in microseconds, between sending a packet and hearing
    /// that it arrived, for the packets acknowledged in this span. 0 if there were none.
    pub quickest_us: u32,
    pub slowest_us: u32,
    /// Bytes the connection let itself have on their way at once, and how many were.
    pub window: u32,
    pub in_flight: u32,
}

impl Span {
    /// Nothing was sent, acknowledged or lost in it.
    pub fn is_empty(&self) -> bool {
        self.sent == 0 && self.acknowledged == 0 && self.lost == 0
    }
}

/// What a connection has measured of its path so far.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PathState {
    pub round_trip: Duration,
    /// Bytes the connection lets itself have on their way at once.
    pub window: u64,
    pub lost_packets: u64,
    pub sent_packets: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn about() -> About {
        About {
            yonda_record: VERSION,
            yonda: "0.1.0".to_string(),
            pacing: "steps".to_string(),
            transport: None,
            repair: None,
            width: 1280,
            height: 800,
            frames_per_second: 30,
        }
    }

    #[test]
    fn a_record_reads_back_as_it_was_written() {
        let lines = vec![
            Line {
                us: 0,
                event: Event::Rate {
                    bitrate: 2_000_000,
                    frames_per_second: 20,
                },
            },
            Line {
                us: 1_500,
                event: Event::Sent {
                    timestamp_us: 7,
                    bytes: 1200,
                },
            },
            Line {
                us: 2_000,
                event: Event::LeftOut {},
            },
            Line {
                us: 2_500,
                event: Event::Incomplete {
                    timestamp_us: None,
                    received: 0,
                    pieces: 0,
                },
            },
            Line {
                us: 9_000,
                event: Event::Path(Span {
                    at_ms: 50,
                    sent: 1200,
                    lost: 3,
                    ..Span::default()
                }),
            },
        ];
        let text = write(&about(), &lines);
        assert_eq!(text.lines().count(), 6);
        assert_eq!(
            text.lines().nth(4),
            Some(r#"{"us":2500,"incomplete":{"received":0,"pieces":0}}"#)
        );
        assert_eq!(
            text.lines().nth(2),
            Some(r#"{"us":1500,"sent":{"timestamp_us":7,"bytes":1200}}"#)
        );
        assert_eq!(read(&text), Ok((about(), lines)));
    }

    #[test]
    fn what_a_reader_does_not_know_is_passed_over_and_another_version_is_refused() {
        let text = format!(
            "{}\n{}\n{}\n",
            serde_json::to_string(&about()).unwrap(),
            r#"{"us":5,"something_new":{"of":1}}"#,
            r#"{"us":6,"left_out":{}}"#
        );
        let (_, lines) = read(&text).unwrap();
        assert_eq!(
            lines,
            [Line {
                us: 6,
                event: Event::LeftOut {}
            }]
        );

        let later = text.replace("\"yonda_record\":1", "\"yonda_record\":2");
        assert!(read(&later).unwrap_err().contains("version 2"));
        assert!(read("not a record").is_err());
        assert!(read("").is_err());
    }
}
