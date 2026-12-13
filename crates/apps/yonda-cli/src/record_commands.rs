//! `yonda replay`, and the printing of a record for it and for `yonda report`: what a
//! stream did, a stretch of time to a row, and what another pacer would have made of it.

use std::time::Instant;

use yonda_host::pacing;
use yonda_protocol::record::{About, Event, Line, Measures, Period, measures, periods, read};
use yonda_protocol::strategy::Choice;

use crate::support::{fail, say};

const LEGEND: &str = "\
aimed: what the pacer aimed for, kbit/s @ frames a second, at the end of the row.
sent: kbit/s handed to the connection. out: frames left out because it had not taken the
ones before. key: keyframes sent, and (asked) how many the client asked for, each a frame
it could not use. short: frames the client said did not arrive whole, by how many of their
pieces were missing: one / two / more / all of them. heard: milliseconds from handing a
frame over to hearing it was shown, the middle one / the longest. lost, round trip,
window: of the direct connection's path. lost is what the transport gave up on, which on
a path that delivers packets out of order is more than did not arrive: short is what did
not. window is the least the transport let itself have on its way at once.";

const WHAT_IT_CAME_TO: &str = "\
These are for setting one record beside another: two ways of pacing, on the same path,
with the screen doing the same sort of thing. A still screen sends few frames whatever
paces it, and a path differs from one minute to the next, so one record of each says
little.";

const NOT_WHAT_WOULD_HAVE_HAPPENED: &str = "\
This is what that pacer would have decided had the same things happened to it. It is not
what would have happened: at another rate other frames are sent, and the path treats them
differently. Up to where the two part ways they were told the same, so that decision is
the one to look at.";

/// `yonda replay <file>`: what the record holds; with `pacing`, also what that pacer
/// would have decided, and where it first decides otherwise.
pub fn run_replay(file: &str, pacing: Option<&str>, every: u64, output: Option<&str>) {
    let text = std::fs::read_to_string(file).unwrap_or_else(|error| fail(&format!("{file}: {error}"), 1));
    let (about, lines) = read(&text).unwrap_or_else(|error| fail(&format!("{file}: {error}"), 1));
    let Some(pacing) = pacing else {
        if output.is_some() {
            fail("--output is for what --pacing makes of the record", 2);
        }
        describe(&about, &lines, None, every);
        return;
    };
    let choice = Choice::parse(pacing).unwrap_or_else(|error| fail(&error, 2));
    let replayed =
        pacing::replay(&about, &lines, Some(&choice), Instant::now()).unwrap_or_else(|error| fail(&error, 2));
    let mut replayed_lines = replayed.lines();
    replayed_lines.sort_by_key(|line| line.us);
    describe(&about, &lines, Some((replayed.about(), &replayed_lines)), every);
    if let Some(output) = output {
        std::fs::write(output, replayed.text()).unwrap_or_else(|error| fail(&format!("{output}: {error}"), 1));
        say(&format!("\nWhat it decided is in {output}, as a record."));
    }
}

/// Prints a record, and beside it what another pacer said when it was played back to it.
pub fn describe(about: &About, lines: &[Line], replayed: Option<(&About, &[Line])>, every: u64) {
    let length = lines.last().map_or(0, |line| line.us) - lines.first().map_or(0, |line| line.us);
    say(&format!(
        "A record of {} of a {}x{} stream at up to {} frames a second, paced by {}{}{} (yonda {}).",
        duration(length),
        about.width,
        about.height,
        about.frames_per_second,
        about.pacing,
        about
            .repair
            .as_ref()
            .map_or_else(String::new, |repair| format!(", a loss answered with {repair}")),
        about.transport.as_ref().map_or_else(String::new, |transport| format!(
            ", carried with {transport} where it went direct"
        )),
        about.yonda
    ));
    if lines.first().is_some_and(|line| line.us >= 1_000_000) {
        say(&format!(
            "It begins {} into the stream: what came before was not kept.",
            duration(lines[0].us)
        ));
    }
    let rows = periods(lines, every);
    if rows.is_empty() {
        say("Nothing happened in it.");
        return;
    }
    let again = replayed.map(|(_, lines)| periods(lines, every));
    say("");
    say(&table(&rows, again.as_deref(), every));
    say("");
    say(LEGEND);
    let short: [u32; 4] = rows.iter().fold([0; 4], |[one, two, more, gone], period| {
        [
            one + period.short_one,
            two + period.short_two,
            more + period.short_more,
            gone + period.gone,
        ]
    });
    let frames: u32 = rows.iter().map(|period| period.frames).sum();
    if short.iter().sum::<u32>() > 0 {
        say("");
        say(&format!(
            "Of {frames} frames sent, {} did not arrive whole: {} were one piece short, {} two, {} more than \
             two, and of {} nothing arrived.",
            short.iter().sum::<u32>(),
            short[0],
            short[1],
            short[2],
            short[3]
        ));
    }
    let came_to = measures(lines);
    if let Some((runs, middle, longest)) = came_to.lost_in_a_row {
        say(&format!(
            "The pieces that did not arrive were lost in {runs} runs: {middle} in a row for the middle run, {longest} \
             for the longest."
        ));
    }
    say("");
    say(&self::came_to(&came_to));
    say("");
    say(WHAT_IT_CAME_TO);
    if let Some((replayed_about, replayed_lines)) = replayed {
        say("");
        say(&format!(
            "replayed: what {} aimed for, told the same.",
            replayed_about.pacing
        ));
        say(&parting(lines, replayed_lines));
        say("");
        say(NOT_WHAT_WOULD_HAVE_HAPPENED);
    }
}

/// What a record came to, a measure to a line.
fn came_to(measures: &Measures) -> String {
    let seconds = |us: u64| format!("{}.{} s", us / 1_000_000, us % 1_000_000 / 100_000);
    let broken = measures.broken_per_ten_thousand();
    let shown = measures.shown_in_ten_seconds();
    let times = |count: u32| match count {
        1 => "once".to_string(),
        count => format!("{count} times"),
    };
    let pictures = measures.pictures_in_ten_seconds();
    let mut lines = vec![
        format!("What it came to, over {}:", duration(measures.length_us)),
        format!(
            "  picture broken   {} ({}.{}%), {}: from a frame lost or left out to a keyframe after it shown",
            seconds(measures.broken_us),
            broken / 100,
            broken % 100 / 10,
            times(measures.breaks)
        ),
    ];
    if let Some((middle, most, longest)) = measures.still_ms {
        lines.push(format!(
            "  standing still   {middle} ms for the middle time of those, within {most} ms for nineteen in twenty, \
             {longest} ms the longest"
        ));
    }
    if measures.stopped_us >= 100_000 {
        lines.push(format!(
            "  stream stopped   {} by the pacer",
            seconds(measures.stopped_us)
        ));
    }
    lines.push(match measures.heard_after_ms {
        Some((middle, most)) => format!(
            "  heard shown      {middle} ms after sending for the middle frame, within {most} ms for nineteen in twenty"
        ),
        None => "  heard shown      of no frame".to_string(),
    });
    lines.push(format!(
        "  frames shown     {}.{} a second, {} of {} sent; a picture came of {}.{} a second",
        shown / 10,
        shown % 10,
        measures.shown,
        measures.frames,
        pictures / 10,
        pictures % 10
    ));
    lines.push(format!("  sent             {} kbit/s", measures.sent_bitrate() / 1000));
    if measures.keyframes + measures.mends > 0 {
        let share = |bytes: u64| bytes * 1000 / measures.bytes.max(1);
        let (keys, mends) = (share(measures.keyframe_bytes), share(measures.mend_bytes));
        let mut line = format!(
            "  to go on from    {} keyframes, {}.{}% of the bytes",
            measures.keyframes,
            keys / 10,
            keys % 10
        );
        if measures.mends > 0 {
            line.push_str(&format!(
                "; {} frames that mend, {}.{}%",
                measures.mends,
                mends / 10,
                mends % 10
            ));
        }
        lines.push(line);
    }
    if measures.probes > 0 {
        lines.push(format!(
            "  probed           {}, with {} kB that carry nothing",
            times(measures.probes),
            measures.probe_bytes / 1000
        ));
    }
    if let Some((low, middle)) = measures.aimed_bitrate {
        lines.push(format!(
            "  aimed for        {} kbit/s or less for a twentieth of the time, {} or less for half; changed {}",
            low / 1000,
            middle / 1000,
            times(measures.changes)
        ));
    }
    lines.join("\n")
}

fn duration(us: u64) -> String {
    let seconds = us / 1_000_000;
    match (seconds / 60, seconds % 60) {
        (0, seconds) => format!("{seconds} s"),
        (minutes, seconds) => format!("{minutes} min {seconds} s"),
    }
}

fn clock(seconds: u64) -> String {
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

fn aimed(period: &Period) -> String {
    let stops = match period.stops {
        0 => String::new(),
        stops => format!(" stop×{stops}"),
    };
    match period.aimed {
        Some((bitrate, frames)) => format!("{} @{frames}{stops}", bitrate / 1000),
        None => format!("-{stops}"),
    }
}

fn table(rows: &[Period], replayed: Option<&[Period]>, every: u64) -> String {
    let mut titles = vec!["from", "aimed"];
    if replayed.is_some() {
        titles.push("replayed");
    }
    titles.extend([
        "sent",
        "frames",
        "out",
        "key (asked)",
        "short 1/2/+/all",
        "heard ms",
        "lost",
        "round trip ms",
        "window",
        "way",
    ]);
    let mut cells: Vec<Vec<String>> = vec![titles.into_iter().map(str::to_string).collect()];
    for (index, period) in rows.iter().enumerate() {
        let mut row = vec![clock(period.from_s), aimed(period)];
        if let Some(replayed) = replayed {
            row.push(replayed.get(index).map_or_else(|| "-".to_string(), aimed));
        }
        row.extend([
            (period.sent_bitrate(every) / 1000).to_string(),
            period.frames.to_string(),
            period.left_out.to_string(),
            format!("{} ({})", period.keyframes, period.keyframes_asked),
            match period.incomplete() {
                0 => "-".to_string(),
                _ => format!(
                    "{}/{}/{}/{}",
                    period.short_one, period.short_two, period.short_more, period.gone
                ),
            },
            period
                .heard_after_ms
                .map_or_else(|| "-".to_string(), |(middle, longest)| format!("{middle} / {longest}")),
            period.lost_per_ten_thousand().map_or_else(
                || "-".to_string(),
                |lost| format!("{}.{}%", lost / 100, lost % 100 / 10),
            ),
            period.round_trip_us.map_or_else(
                || "-".to_string(),
                |(quickest, slowest)| format!("{} - {}", quickest / 1000, slowest / 1000),
            ),
            period
                .least_window
                .map_or_else(|| "-".to_string(), |window| format!("{} kB", window / 1000)),
            if period.direct { "direct" } else { "first" }.to_string(),
        ]);
        cells.push(row);
    }
    let widths: Vec<usize> = (0..cells[0].len())
        .map(|column| cells.iter().map(|row| row[column].chars().count()).max().unwrap_or(0))
        .collect();
    cells
        .iter()
        .map(|row| {
            let padded: Vec<String> = row
                .iter()
                .zip(&widths)
                .map(|(cell, width)| format!("{cell:>width$}"))
                .collect();
            padded.join("  ")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Where the pacer a record was played back to first said something else than the
/// stream's own, in words.
fn parting(recorded: &[Line], replayed: &[Line]) -> String {
    let said = |lines: &[Line]| -> Vec<Line> {
        lines
            .iter()
            .filter(|line| matches!(line.event, Event::Rate { .. } | Event::Stopped {} | Event::Resumed {}))
            .cloned()
            .collect()
    };
    let words = |line: Option<&Line>| match line.map(|line| &line.event) {
        Some(Event::Rate {
            bitrate,
            frames_per_second,
        }) => format!(
            "went to {} kbit/s at {frames_per_second} frames a second",
            bitrate / 1000
        ),
        Some(Event::Stopped {}) => "stopped the stream".to_string(),
        Some(Event::Resumed {}) => "started the stream again".to_string(),
        _ => "said nothing more".to_string(),
    };
    let (recorded, replayed) = (said(recorded), said(replayed));
    let Some(index) = (0..recorded.len().max(replayed.len())).find(|&index| recorded.get(index) != replayed.get(index))
    else {
        return "It decided the same throughout.".to_string();
    };
    let (ours, theirs) = (recorded.get(index), replayed.get(index));
    let moment = |line: Option<&Line>| {
        line.map_or_else(String::new, |line| {
            format!(" at {}.{}", clock(line.us / 1_000_000), line.us % 1_000_000 / 100_000)
        })
    };
    format!(
        "They part ways at their decision number {}: the stream's pacer {}{}, this one {}{}.",
        index + 1,
        words(ours),
        moment(ours),
        words(theirs),
        moment(theirs)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(ms: u64, event: Event) -> Line {
        Line { us: ms * 1000, event }
    }

    fn rate(bitrate: u32) -> Event {
        Event::Rate {
            bitrate,
            frames_per_second: 20,
        }
    }

    #[test]
    fn a_table_has_a_row_to_a_stretch_and_its_columns_line_up() {
        let lines = [
            at(0, rate(2_000_000)),
            at(
                100,
                Event::Sent {
                    timestamp_us: 1,
                    bytes: 125_000,
                },
            ),
            at(100, Event::Keyframe { timestamp_us: 1 }),
            at(400, Event::Shown { timestamp_us: 1 }),
            at(1_200, Event::Turn {}),
            at(1_200, Event::Stopped {}),
        ];
        let replayed = [at(0, rate(2_000_000)), at(900, rate(500_000))];
        let table = table(&periods(&lines, 1), Some(&periods(&replayed, 1)), 1);
        let rows: Vec<&str> = table.lines().collect();
        assert_eq!(rows.len(), 3);
        assert!(
            rows.iter().all(|row| row.chars().count() == rows[0].chars().count()),
            "{table}"
        );
        let words = |row: &str| row.split_whitespace().map(str::to_string).collect::<Vec<_>>();
        assert_eq!(
            words(rows[1])[..9],
            ["0:00", "2000", "@20", "500", "@20", "1000", "1", "0", "1"]
        );
        assert_eq!(words(rows[2])[..5], ["0:01", "2000", "@20", "stop×1", "-"]);
    }

    #[test]
    fn where_two_pacers_part_ways_is_said_in_words() {
        let recorded = [
            at(0, rate(2_000_000)),
            at(7_300, rate(500_000)),
            at(9_000, Event::Stopped {}),
        ];
        assert_eq!(parting(&recorded, &recorded), "It decided the same throughout.");
        let held = [at(0, rate(2_000_000))];
        assert_eq!(
            parting(&recorded, &held),
            "They part ways at their decision number 2: the stream's pacer went to 500 kbit/s at 20 frames a second \
             at 0:07.3, this one said nothing more."
        );
        let other = [
            at(0, rate(2_000_000)),
            at(7_300, rate(500_000)),
            at(9_500, Event::Stopped {}),
        ];
        assert!(parting(&recorded, &other).contains("number 3: the stream's pacer stopped the stream at 0:09.0"));
    }
}
