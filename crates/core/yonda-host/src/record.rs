//! Keeping the record of each stream while it runs, so that what a stream did can be asked
//! for afterwards, or while it still runs, without having been set up for beforehand.
//!
//! The shape of a record, and what may be in one, is `yonda_protocol::record`. This is
//! the keeping: one [`Record`] to a stream, the last few of them in a [`Records`]. A record
//! is told the time, like the pacer whose doings it holds.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use yonda_protocol::record::{About, Event, Line, write};

/// The most lines kept of one stream: a quarter of an hour of a busy one. Older ones go.
const MOST_LINES: usize = 100_000;
/// How many records are kept of streams that are over, beside those that are running.
const MOST_OVER: usize = 3;

/// The record of one stream.
pub struct Record {
    about: About,
    began: Instant,
    kept: Mutex<Kept>,
}

#[derive(Default)]
struct Kept {
    lines: VecDeque<Line>,
    /// What the pacer aimed for before the first line still kept, once lines have gone.
    aimed_before: Option<Event>,
    background_before: Option<Event>,
}

impl Record {
    pub fn new(about: About, began: Instant) -> Self {
        Record {
            about,
            began,
            kept: Mutex::default(),
        }
    }

    pub fn about(&self) -> &About {
        &self.about
    }

    /// `now` as a record says it: microseconds since the stream began.
    pub fn us(&self, now: Instant) -> u64 {
        now.saturating_duration_since(self.began).as_micros() as u64
    }

    /// `now` as exactly as a record keeps it: to the microsecond. A pacer told this, and
    /// not `now`, decides the same when the record is played back to it as it did then.
    pub fn as_kept(&self, now: Instant) -> Instant {
        self.began + std::time::Duration::from_micros(self.us(now))
    }

    pub fn note(&self, now: Instant, event: Event) {
        self.note_at(self.us(now), event);
    }

    /// For what is learned of after it happened.
    pub fn note_at(&self, us: u64, event: Event) {
        let mut kept = self.kept.lock().unwrap();
        if kept.lines.len() >= MOST_LINES
            && let Some(line) = kept.lines.pop_front()
        {
            match line.event {
                Event::Rate { .. } => kept.aimed_before = Some(line.event),
                Event::Background { bitrate } => kept.background_before = (bitrate != 0).then_some(line.event),
                _ => {}
            }
        }
        kept.lines.push_back(Line { us, event });
    }

    /// The lines kept, in the order they were noted. If earlier ones have gone, the first
    /// says what the pacer was aiming for by then.
    pub fn lines(&self) -> Vec<Line> {
        let kept = self.kept.lock().unwrap();
        let before = kept.aimed_before.iter().chain(&kept.background_before);
        before
            .map(|event| Line {
                us: kept.lines[0].us,
                event: event.clone(),
            })
            .chain(kept.lines.iter().cloned())
            .collect()
    }

    /// The record as text, as it leaves the program.
    pub fn text(&self) -> String {
        write(&self.about, &self.lines())
    }
}

/// The records of the streams a host sends and of the last few before them, whoever they were
/// sent to.
#[derive(Default)]
pub struct Records {
    streams: Mutex<VecDeque<Arc<Record>>>,
}

impl Records {
    /// A record for a stream that begins now.
    pub fn begin(&self, about: About, began: Instant) -> Arc<Record> {
        let record = Arc::new(Record::new(about, began));
        let mut streams = self.streams.lock().unwrap();
        // Whoever sends a stream holds on to its record.
        let is_over = |record: &Arc<Record>| Arc::strong_count(record) == 1;
        let mut spare = streams
            .iter()
            .filter(|record| is_over(record))
            .count()
            .saturating_sub(MOST_OVER);
        streams.retain(|record| {
            let goes = spare > 0 && is_over(record);
            spare -= usize::from(goes);
            !goes
        });
        streams.push_back(Arc::clone(&record));
        record
    }

    /// The record of the latest stream, or of the one `back` streams before it.
    pub fn text(&self, back: usize) -> Option<String> {
        let streams = self.streams.lock().unwrap();
        let record = streams.iter().rev().nth(back)?;
        Some(record.text())
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use yonda_protocol::record::{VERSION, read};

    use super::*;

    fn about(pacing: &str) -> About {
        About {
            yonda_record: VERSION,
            yonda: "0.1.0".to_string(),
            pacing: pacing.to_string(),
            transport: None,
            repair: None,
            width: 1280,
            height: 800,
            frames_per_second: 30,
        }
    }

    fn rate(bitrate: u32) -> Event {
        Event::Rate {
            bitrate,
            frames_per_second: 30,
        }
    }

    #[test]
    fn a_record_keeps_what_it_is_told_with_when() {
        let began = Instant::now();
        let record = Record::new(about("steps"), began);
        record.note(began, rate(2_000_000));
        record.note(began + Duration::from_millis(40), Event::LeftOut {});
        record.note_at(7, Event::KeyframeAsked {});
        let (read_about, lines) = read(&record.text()).unwrap();
        assert_eq!(&read_about, record.about());
        assert_eq!(
            lines,
            [
                Line {
                    us: 0,
                    event: rate(2_000_000)
                },
                Line {
                    us: 7,
                    event: Event::KeyframeAsked {}
                },
                Line {
                    us: 40_000,
                    event: Event::LeftOut {}
                },
            ]
        );
    }

    #[test]
    fn a_long_record_loses_its_beginning_but_not_what_was_aimed_for() {
        let began = Instant::now();
        let record = Record::new(about("steps"), began);
        record.note_at(0, rate(2_000_000));
        record.note_at(1, rate(1_000_000));
        for us in 2..MOST_LINES as u64 + 2 {
            record.note_at(us, Event::Turn {});
        }
        let lines = record.lines();
        assert_eq!(lines.len(), MOST_LINES + 1);
        assert_eq!(
            lines[0],
            Line {
                us: 2,
                event: rate(1_000_000)
            }
        );
        assert_eq!(lines[1].event, Event::Turn {});

        let limit = Event::Background { bitrate: 250_000 };
        record.note_at(MOST_LINES as u64 + 2, limit.clone());
        for us in 3..MOST_LINES as u64 + 3 {
            record.note_at(MOST_LINES as u64 + us, Event::Turn {});
        }
        assert_eq!(record.lines()[1].event, limit);
    }

    #[test]
    fn the_last_few_streams_are_kept_latest_first() {
        let records = Records::default();
        assert_eq!(records.text(0), None);
        let now = Instant::now();
        for stream in 0..MOST_OVER + 2 {
            records.begin(about(&format!("fixed:rate={stream}")), now);
        }
        let pacing = |back| read(&records.text(back).unwrap()).unwrap().0.pacing;
        assert_eq!(pacing(0), format!("fixed:rate={}", MOST_OVER + 1));
        assert_eq!(pacing(MOST_OVER), "fixed:rate=1");
        assert_eq!(records.text(MOST_OVER + 1), None);
    }

    /// Several windows are open at once, and one that is opened and closed beside them pushes
    /// out none of theirs.
    #[test]
    fn a_stream_that_is_running_keeps_its_record() {
        let records = Records::default();
        let now = Instant::now();
        let running: Vec<_> = (0..4).map(|_| records.begin(about("steps"), now)).collect();
        for stream in 0..MOST_OVER + 5 {
            records.begin(about(&format!("fixed:rate={stream}")), now);
        }
        let kept: Vec<_> = (0..).map_while(|back| records.text(back)).collect();
        let is_running = |text: &&String| read(text).unwrap().0.pacing == "steps";
        assert_eq!(kept.iter().filter(is_running).count(), running.len());
        assert_eq!(kept.len(), running.len() + MOST_OVER + 1);
        drop(running);
        records.begin(about("gcc"), now);
        assert_eq!((0..).map_while(|back| records.text(back)).count(), MOST_OVER + 1);
    }
}
