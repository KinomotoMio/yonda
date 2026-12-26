//! The messages a Yonda host and client exchange.
//!
//! Two channels exist. The port stream (this module) is one-way: the host writes one JSON
//! object per line and the client reads them. The window channel ([`attach`]) is two-way and
//! carries video and [`sound`]. A [`call`] is neither: it is kept on the host until it is
//! answered, and a [`notice`] until the agent goes on; the port stream tells of both. What came
//! of [stopping](stop) a server is what one command prints. Nor is what [`doctor`] goes by a
//! message, which an app leaves on its own machine. Nothing here opens a connection, so this
//! crate builds for every platform a host or a client may run on.

pub mod attach;
pub mod attention;
pub mod call;
pub mod datagram;
pub mod doctor;
pub mod keys;
pub mod notice;
pub mod playout;
pub mod record;
pub mod sound;
pub mod spare;
pub mod stop;
pub mod strategy;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};

/// Bumped when a message changes meaning. Additions do not need it: unknown message types
/// and unknown fields are ignored by older clients.
pub const PROTOCOL_VERSION: u32 = 1;

/// A TCP port some process on the host is listening on.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ListeningPort {
    pub port: u16,
    /// Address to connect to *from the host itself* to reach this listener
    /// (`127.0.0.1`, `::1`, or the specific address it is bound to).
    #[serde(rename = "connectHost")]
    pub connect_host: String,
    pub pid: i32,
    pub process: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// Name of the project the owning process was started in, if any. In a linked git
    /// worktree the branch follows the repository's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    /// The process was started in a linked git worktree.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub worktree: bool,
    /// When the process was started, in microseconds since 1970: with `pid` it says which one
    /// was seen, also after the system gave the number to another. Only there if the host would
    /// [stop](stop) the server. Version 0.2.0 never does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started: Option<u64>,
    /// The coding agent that started it, as people call it: `Claude Code`. Which of its
    /// conversations that was stays on the host.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Hello,
    Snapshot,
    /// What agents on the host are asking the person.
    Calls,
    /// Which agents on the host stopped or wait.
    Notices,
    Ping,
}

/// Empty heartbeat. A viewer may instead send activity JSON when the greeting offers routing.
pub const SIGN_OF_LIFE: &[u8] = b"\n";

/// One line of the host → client stream (`yonda host watch`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostMessage {
    #[serde(rename = "type")]
    pub kind: Kind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hostname: Option<String>,
    /// Said with the greeting: the host reads what the client writes, and wants a
    /// [sign of life](SIGN_OF_LIFE). Version 0.2.0 does not say so, and never reads any.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub listens: bool,
    /// Present on a capable greeting. Subsequent values select the notification recipient.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notify: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ports: Option<Vec<ListeningPort>>,
    /// The calls with a page. Version 0.2.0 loses the whole message over one without.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "those_known")]
    pub calls: Option<Vec<call::Kept>>,
    /// The calls without one, in the same message.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "those_known")]
    pub asks: Option<Vec<call::Kept>>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "those_known")]
    pub notices: Option<Vec<notice::Notice>>,
}

/// A list without what this version cannot read, which is then not the end of the rest.
fn those_known<'de, D: Deserializer<'de>, T: DeserializeOwned>(from: D) -> Result<Option<Vec<T>>, D::Error> {
    let all: Option<Vec<serde_json::Value>> = Deserialize::deserialize(from)?;
    Ok(all.map(|all| {
        all.into_iter()
            .filter_map(|one| serde_json::from_value(one).ok())
            .collect()
    }))
}

impl HostMessage {
    /// The first message on a connection.
    pub fn hello(hostname: Option<String>) -> Self {
        HostMessage {
            version: Some(PROTOCOL_VERSION),
            hostname,
            ..Self::empty(Kind::Hello)
        }
    }

    /// The complete list of ports the host offers right now.
    pub fn snapshot(ports: Vec<ListeningPort>) -> Self {
        HostMessage {
            ports: Some(ports),
            ..Self::empty(Kind::Snapshot)
        }
    }

    /// The calls that wait on the host, and what became of the latest others. Clients that
    /// do not know it skip it, as they do every kind of message they do not know.
    pub fn calls(calls: Vec<call::Kept>) -> Self {
        let (calls, asks): (Vec<_>, Vec<_>) = calls.into_iter().partition(|kept| kept.call.page.is_some());
        HostMessage {
            calls: Some(calls),
            asks: Some(asks).filter(|asks| !asks.is_empty()),
            ..Self::empty(Kind::Calls)
        }
    }

    /// All the calls of the message, the latest first.
    pub fn every_call(&self) -> Vec<call::Kept> {
        let mut all: Vec<_> = self.calls.iter().chain(&self.asks).flatten().cloned().collect();
        all.sort_by_key(|kept| std::cmp::Reverse(kept.call.number));
        all
    }

    /// Every notice that stands on the host, the latest first. Skipped like the calls.
    pub fn notices(notices: Vec<notice::Notice>) -> Self {
        HostMessage {
            notices: Some(notices),
            ..Self::empty(Kind::Notices)
        }
    }

    /// Sent when there has been nothing to report for a while.
    pub fn ping() -> Self {
        Self::empty(Kind::Ping)
    }

    fn empty(kind: Kind) -> Self {
        HostMessage {
            kind,
            version: None,
            hostname: None,
            listens: false,
            notify: None,
            ports: None,
            calls: None,
            asks: None,
            notices: None,
        }
    }

    /// The message as one line of JSON, newline included.
    pub fn encoded_line(&self) -> String {
        let mut line = serde_json::to_string(self).unwrap_or_else(|_| "{}".to_string());
        line.push('\n');
        line
    }

    /// Returns `None` for lines this version does not understand, so newer hosts stay compatible.
    pub fn decode(line: &str) -> Option<HostMessage> {
        serde_json::from_str(line).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn port(number: u16, host: &str) -> ListeningPort {
        ListeningPort {
            port: number,
            connect_host: host.to_string(),
            pid: 1,
            process: "node".to_string(),
            cwd: Some("/x/app".to_string()),
            project: Some("app".to_string()),
            worktree: false,
            started: None,
            agent: None,
        }
    }

    #[test]
    fn snapshot_survives_a_round_trip() {
        let message = HostMessage::snapshot(vec![port(3000, "127.0.0.1"), port(5173, "::1")]);
        let line = message.encoded_line();

        assert!(line.ends_with('\n'));
        assert!(!line.trim_end_matches('\n').contains('\n'));
        let decoded = HostMessage::decode(line.trim_end()).expect("decodes");
        assert_eq!(decoded.kind, Kind::Snapshot);
        assert_eq!(decoded.ports, message.ports);
    }

    #[test]
    fn unknown_messages_are_ignored() {
        assert_eq!(HostMessage::decode(r#"{"type":"something-newer"}"#), None);
        assert_eq!(HostMessage::decode("not json"), None);
    }

    /// The lines the first (Swift) implementation writes, byte for byte. Hosts running it are
    /// in use, so these must keep decoding.
    #[test]
    fn reads_what_the_first_implementation_wrote() {
        let hello = HostMessage::decode(r#"{"hostname":"pro.local","type":"hello","version":1}"#).expect("hello");
        assert_eq!(hello, HostMessage::hello(Some("pro.local".to_string())));

        let snapshot = HostMessage::decode(
            r#"{"ports":[{"connectHost":"::1","cwd":"/x/app","pid":1,"port":5173,"process":"node","project":"app"},{"connectHost":"127.0.0.1","pid":7,"port":8000,"process":"Python"}],"type":"snapshot"}"#,
        )
        .expect("snapshot");
        let ports = snapshot.ports.expect("ports");
        assert_eq!(ports[0], port(5173, "::1"));
        assert_eq!(ports[1].cwd, None);
        assert_eq!(ports[1].project, None);

        assert_eq!(HostMessage::decode(r#"{"type":"ping"}"#), Some(HostMessage::ping()));
    }

    /// The first implementation fails to decode a message when a field it knows has the wrong
    /// shape, so what is written here must stay within what it accepts.
    #[test]
    fn writes_what_the_first_implementation_reads() {
        assert_eq!(HostMessage::ping().encoded_line(), "{\"type\":\"ping\"}\n");
        let line = HostMessage::snapshot(vec![ListeningPort {
            cwd: None,
            project: None,
            worktree: false,
            ..port(8000, "127.0.0.1")
        }])
        .encoded_line();
        assert_eq!(
            line,
            "{\"type\":\"snapshot\",\"ports\":[{\"port\":8000,\"connectHost\":\"127.0.0.1\",\"pid\":1,\"process\":\"node\"}]}\n"
        );
    }
}
