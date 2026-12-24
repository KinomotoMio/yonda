//! Dropping files on the host, so that something running there (an agent, usually) can be
//! pointed at them by path. This is the part that is the same however they get there: what
//! a dropped file is called.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

const UNSAFE_IN_A_NAME: &str = "/\\'\"`$&;|<>()[]{}*?!#~";

/// A moment as a calendar and a clock show it: year, month, day, hour, minute, second.
pub type Moment = (i64, i64, i64, i64, i64, i64);

/// A file name that needs no quoting when pasted into a prompt or a shell: when it was
/// dropped, then the original name with every run of awkward characters turned into one
/// dash. `at` is for the platform to say, which knows the local time; [`utc`] will do.
/// `which` tells files of one name apart that are dropped in the same second: 1 is the first,
/// and the platform goes on to 2 when it finds that name taken.
///
/// Seam (entry): a platform says what the local time is, and which names are taken.
pub fn remote_name(path: &str, at: Moment, which: u32) -> String {
    let base = Path::new(path)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let cleaned = base
        .split(|c: char| c.is_whitespace() || c.is_control() || UNSAFE_IN_A_NAME.contains(c))
        .filter(|piece| !piece.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    let (year, month, day, hour, minute, second) = at;
    // Before the name, which so keeps its ending.
    let which = if which > 1 { format!("-{which}") } else { String::new() };
    format!(
        "{year:04}{month:02}{day:02}-{hour:02}{minute:02}{second:02}{which}-{}",
        if cleaned.is_empty() { "file" } else { &cleaned }
    )
}

/// Seconds since 1970, before it if negative.
pub fn seconds(at: SystemTime) -> i64 {
    match at.duration_since(UNIX_EPOCH) {
        Ok(elapsed) => elapsed.as_secs() as i64,
        Err(before) => -(before.duration().as_secs() as i64),
    }
}

/// The moment in UTC that is `seconds` after the start of 1970 (proleptic Gregorian
/// calendar).
pub fn utc(seconds: i64) -> Moment {
    let days = seconds.div_euclid(86_400);
    let of_day = seconds.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era = (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day, of_day / 3_600, of_day % 3_600 / 60, of_day % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_names_need_no_quoting() {
        let name = remote_name("/Users/x/Desktop/截屏 2026-12-06 'final' (1).png", utc(0), 1);

        assert!(name.ends_with("-截屏-2026-12-06-final-1-.png"), "{name}");
        assert!(!name.contains(' ') && !name.contains('\'') && !name.contains('('));
        assert!(remote_name("/tmp/ ", utc(0), 1).ends_with("-file"));
    }

    #[test]
    fn names_start_with_a_sortable_timestamp() {
        let name = remote_name(
            "shot.png",
            utc(seconds(UNIX_EPOCH + std::time::Duration::from_secs(1_800_000_000))),
            1,
        );
        let stamp = name.strip_suffix("-shot.png").expect("keeps the file name");
        assert_eq!(stamp, "20270115-080000");
    }

    #[test]
    fn a_name_that_is_taken_gets_a_number_and_keeps_its_ending() {
        let names = [1, 2, 3].map(|which| remote_name("/a/shot.png", utc(0), which));
        assert_eq!(
            names,
            [
                "19700101-000000-shot.png",
                "19700101-000000-2-shot.png",
                "19700101-000000-3-shot.png"
            ]
        );
    }

    #[test]
    fn utc_calendar_arithmetic() {
        assert_eq!(utc(0), (1970, 1, 1, 0, 0, 0));
        assert_eq!(utc(1_800_000_000), (2027, 1, 15, 8, 0, 0));
        assert_eq!(utc(951_782_399), (2000, 2, 28, 23, 59, 59));
        assert_eq!(utc(951_782_400), (2000, 2, 29, 0, 0, 0));
        assert_eq!(utc(-1), (1969, 12, 31, 23, 59, 59));
    }
}
