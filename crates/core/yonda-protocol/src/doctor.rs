//! What `yonda doctor` goes by: what an open app says of itself.
//!
//! The app leaves it on its own machine, as JSON, and the command that reads it may be older
//! or newer. So nearly every field is optional: what is absent was not said, which is never
//! a no. A word this version does not know is read as `Unknown`.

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
}
