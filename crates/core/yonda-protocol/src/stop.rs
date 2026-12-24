//! What came of asking a host to stop the server behind one of its ports: the one line that
//! `yonda host stop --json` prints. Version 0.2.0 does not know that command.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stopped {
    pub port: u16,
    pub came: Came,
    /// Other ports the host offered that closed meanwhile: whatever started the server may end
    /// the rest of what it started.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub also: Vec<u16>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Came {
    /// The server no longer listens there.
    Closed,
    /// It closed, and another process of the same project listens there since: something keeps
    /// it running, or was waiting for the port.
    Again,
    /// It was asked to end and still listens, or what starts it again did not end.
    Still,
    /// Something else is served there than was seen. Nothing was touched.
    Other,
    /// Nothing listened there any more.
    Gone,
    /// Not one that Yonda stops. Nothing was touched.
    Refused,
    /// An agent is at work inside it. Nothing was touched.
    Agent,
    /// Something a later version says.
    #[serde(other)]
    Unknown,
}

impl Stopped {
    /// Nothing listens there any more, which is what was wanted.
    pub fn is_over(&self) -> bool {
        matches!(self.came, Came::Closed | Came::Gone)
    }

    /// As one line of JSON, without the newline.
    pub fn encoded(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    /// `None` for a line that says nothing of the kind.
    pub fn decode(line: &str) -> Option<Stopped> {
        serde_json::from_str(line).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_one_short_line() {
        let closed = Stopped {
            port: 5173,
            came: Came::Closed,
            also: Vec::new(),
        };
        assert_eq!(closed.encoded(), r#"{"port":5173,"came":"closed"}"#);
        let more = Stopped {
            also: vec![8787],
            ..closed
        };
        assert_eq!(more.encoded(), r#"{"port":5173,"came":"closed","also":[8787]}"#);
        assert_eq!(Stopped::decode(&more.encoded()), Some(more));
    }

    #[test]
    fn what_a_later_version_says_is_no_success() {
        let later = Stopped::decode(r#"{"port":1,"came":"postponed","until":3}"#).unwrap();
        assert_eq!(later.came, Came::Unknown);
        assert!(!later.is_over());
        assert_eq!(Stopped::decode("yonda: something else"), None);
    }
}
