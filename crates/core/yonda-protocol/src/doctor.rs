//! What `yonda doctor` goes by, which is what an open app says of itself, and what it answers.
//!
//! Both are JSON that an older or newer version may read: the app leaves the one on its own
//! machine, and the other may come from another. So nearly every field is optional: what is
//! absent was not said, which is never a no. A word this version does not know is read as
//! `Unknown`.

use serde::{Deserialize, Serialize};

/// Whether the app shares this machine's windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Sharing {
    On,
    Off,
    /// It was to, and could not.
    Failed,
    #[serde(other)]
    Unknown,
}

/// Whether the system lets the app notify the person.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Notices {
    Allowed,
    Denied,
    NotAsked,
    #[serde(other)]
    Unknown,
}

/// The state an open app is in, and what the system allows it. Only the app can tell: asked
/// by a command, the system answers for the terminal.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppCondition {
    pub pid: u32,
    pub version: String,
    /// Seconds since 1970.
    pub opened_at: u64,
    /// Seconds since 1970. An app that hangs says nothing new.
    pub said_at: u64,
    /// The program's real path when it was started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub executable: Option<String>,
    /// The device and the number of that file then: how one put in its place is told apart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sharing: Option<Sharing>,
    /// Whether it may see the windows it shares.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sees_screen: Option<bool>,
    /// Whether it may click and type in them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub controls: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notices: Option<Notices>,
    /// Whether a notification is shown on the screen, and not only kept in a list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub banner: Option<bool>,
    /// Whether the system took the notification of the latest call.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub announced: Option<bool>,
}

/// What a report comes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Outcome {
    /// Nothing is wrong, and everything that was looked for was seen.
    Ok,
    /// Nothing wrong was found, but something could not be checked.
    Unchecked,
    Problem,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum State {
    Ok,
    /// Worth knowing, and not wrong.
    Note,
    Problem,
    /// It could not be checked.
    #[serde(other)]
    Unknown,
}

/// Who can do what a finding asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum By {
    /// Only the person: it takes their hands, or their consent.
    Person,
    Anyone,
    #[serde(other)]
    Unknown,
}

/// One thing that was looked at. `check`, `state` and `fact` are for programs and stay as
/// they are; the sentences may change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Finding {
    pub check: String,
    pub state: State,
    pub fact: String,
    pub says: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub r#do: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<By>,
    /// The check whose finding is the reason for this one. It is counted there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub because_of: Option<String>,
}

impl Finding {
    pub fn new(check: &str, state: State, fact: &str, says: impl Into<String>) -> Self {
        Finding {
            check: check.to_string(),
            state,
            fact: fact.to_string(),
            says: says.into(),
            r#do: None,
            by: None,
            because_of: None,
        }
    }

    /// With what to do about it, and who can.
    pub fn to_do(self, by: By, what: impl Into<String>) -> Self {
        Finding {
            r#do: Some(what.into()),
            by: Some(by),
            ..self
        }
    }
}

/// The answer of `yonda doctor --json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    /// The version of this format, and what tells its line from others.
    pub doctor: u32,
    pub version: String,
    pub result: Outcome,
    pub findings: Vec<Finding>,
    /// What the other machine found, when it was asked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub there: Option<Box<Report>>,
}

impl Report {
    pub fn new(version: &str, findings: Vec<Finding>, there: Option<Report>) -> Self {
        let mut report = Report {
            doctor: 1,
            version: version.to_string(),
            result: Outcome::Ok,
            findings,
            there: there.map(Box::new),
        };
        report.result = match (report.count(State::Problem), report.count(State::Unknown)) {
            (0, 0) => Outcome::Ok,
            (0, _) => Outcome::Unchecked,
            _ => Outcome::Problem,
        };
        report
    }

    /// How many findings, here and there, are of this kind. One that follows from another is
    /// not another thing that is wrong.
    pub fn count(&self, state: State) -> usize {
        let here = self.findings.iter().filter(|finding| finding.because_of.is_none());
        here.filter(|finding| finding.state == state).count()
            + self.there.as_ref().map_or(0, |there| there.count(state))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::call::{decode, encode};

    const LEAST: &str = r#"{"pid":7,"version":"0.1.0","openedAt":1,"saidAt":2}"#;

    fn least() -> AppCondition {
        AppCondition {
            pid: 7,
            version: "0.1.0".to_string(),
            opened_at: 1,
            said_at: 2,
            ..AppCondition::default()
        }
    }

    #[test]
    fn what_is_not_said_is_left_out_and_not_read_as_a_no() {
        assert_eq!(decode(LEAST), Some(least()));
        assert_eq!(encode(&least()), LEAST);
    }

    #[test]
    fn everything_said_reads_back() {
        let said = AppCondition {
            executable: Some("/Applications/Yonda.app/Contents/MacOS/Yonda".to_string()),
            device: Some(16_777_233),
            file: Some(u64::MAX),
            sharing: Some(Sharing::Failed),
            sees_screen: Some(true),
            controls: Some(false),
            notices: Some(Notices::NotAsked),
            banner: Some(false),
            announced: Some(true),
            ..least()
        };
        let text = encode(&said);
        assert!(
            text.contains(r#""seesScreen":true"#) && text.contains(r#""notices":"notAsked""#),
            "{text}"
        );
        assert_eq!(decode(&text), Some(said));
    }

    #[test]
    fn what_a_newer_app_adds_does_not_hide_the_rest() {
        let newer = LEAST.replace('}', r#","mood":"tired","sharing":"paused","notices":"digest"}"#);
        let read: AppCondition = decode(&newer).unwrap();
        assert_eq!(read.sharing, Some(Sharing::Unknown));
        assert_eq!(read.notices, Some(Notices::Unknown));
        assert_eq!(read.pid, 7);
    }

    fn found(check: &str, state: State) -> Finding {
        Finding::new(check, state, "fact", "It says.")
    }

    #[test]
    fn a_report_reads_back_with_what_was_found_there() {
        let there = Report::new("0.1.0", vec![found("app", State::Ok)], None);
        let to_do = found("connection", State::Problem).to_do(By::Person, "Look.");
        let report = Report::new("0.2.0", vec![to_do], Some(there));
        let text = encode(&report);
        assert!(text.starts_with(r#"{"doctor":1,"version":"0.2.0","result":"problem","findings":["#));
        assert!(text.contains(r#""do":"Look.","by":"person""#), "{text}");
        assert_eq!(decode(&text), Some(report));
    }

    #[test]
    fn a_report_of_a_newer_version_can_be_read() {
        let newer = r#"{"doctor":1,"version":"9","result":"splendid","mood":1,"findings":[
            {"check":"weather","state":"stormy","fact":"rain","says":"It rains.","by":"cat","since":3}]}"#;
        let report: Report = decode(newer).unwrap();
        assert_eq!(report.result, Outcome::Unknown);
        let finding = &report.findings[0];
        assert_eq!((finding.check.as_str(), finding.state), ("weather", State::Unknown));
        assert_eq!(finding.by, Some(By::Unknown));
    }

    #[test]
    fn what_follows_from_something_else_is_not_counted_again() {
        let of = |findings| Report::new("1", findings, None);
        let mut follows = found("sharing", State::Unknown);
        follows.because_of = Some("app".to_string());
        assert_eq!(of(vec![found("app", State::Note)]).result, Outcome::Ok);
        let closed = of(vec![found("app", State::Unknown), follows]);
        assert_eq!((closed.result, closed.count(State::Unknown)), (Outcome::Unchecked, 1));
        let way = vec![found("connection", State::Problem)];
        let both = Report::new("1", way, Some(closed));
        assert_eq!((both.result, both.count(State::Unknown)), (Outcome::Problem, 1));
    }
}
