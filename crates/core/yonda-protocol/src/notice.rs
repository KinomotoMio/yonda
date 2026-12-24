//! A notice: that an agent stopped, or waits where it was asked, passed on to a person who is
//! not looking there. It expects nothing, and ignoring it is fine. What needs the person is a
//! [`call`](crate::call).

use serde::{Deserialize, Serialize};

/// What an agent waits with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NoticeAbout {
    /// It stopped.
    Stopped,
    /// It asks something in its conversation, with answers to choose from.
    Asks,
    /// It may not go on until it is allowed to.
    Permission,
    #[serde(other)]
    Unknown,
}

/// The application an agent runs in, and in which the person finds it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentApp {
    /// For the person to read. The system may show it under a translated one.
    pub name: String,
    /// What the system knows it by: `com.apple.Terminal`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bundle: Option<String>,
    /// Its process then. It may have ended since, and the number be another's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
}

/// There is at most one for a conversation: the latest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Notice {
    /// Another for each notice, also of the same conversation.
    pub id: String,
    /// The conversation, by the name the agent gives it.
    pub session: String,
    /// Seconds since 1970, by the clock of its machine.
    pub at: u64,
    pub about: NoticeAbout,
    /// The agent's last words, its question, or what it wants to do.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub words: Option<String>,
    /// The answers it offers. They are given in the conversation, not here.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    /// What people know the agent as: `Codex`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<AgentApp>,
}

/// A notice as its machine keeps it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Posted {
    pub notice: Notice,
    /// Not told yet: the agent was given something to go on with, and what it said before that
    /// is what the person is to hear when it stops again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub held: bool,
    /// Which agent of the conversation's own waits, if it is not the conversation itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub helper: Option<String>,
    /// The tool that is waited with. Once it was used, the wait is over.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
}
