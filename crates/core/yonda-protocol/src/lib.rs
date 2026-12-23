//! The messages a Yonda host and client exchange.
//!
//! Two channels exist. The port stream (this module) is one-way: the host writes one JSON
//! object per line and the client reads them. The window channel ([`attach`]) is two-way and
//! carries video. A [`call`] is neither: it is kept on the host until it is answered. Nor is
//! what [`doctor`] goes by, which an app leaves on its own machine. Nothing here opens a
//! connection, so this crate builds for every platform a host or a client may run on.

pub mod attach;
pub mod call;
pub mod datagram;
pub mod doctor;
pub mod keys;
pub mod record;
pub mod spare;
pub mod strategy;

use serde::{Deserialize, Serialize};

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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Hello,
    Snapshot,
    /// What agents on the host are asking the person.
    Calls,
    Ping,
}

/// One line of the host → client stream (`yonda host watch`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostMessage {
    #[serde(rename = "type")]
    pub kind: Kind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hostname: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ports: Option<Vec<ListeningPort>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub calls: Option<Vec<call::Kept>>,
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
        HostMessage {
            calls: Some(calls),
            ..Self::empty(Kind::Calls)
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
            ports: None,
            calls: None,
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
