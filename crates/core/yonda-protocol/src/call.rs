//! A call: an agent asks a person to come and try something it made, and the person answers.
//!
//! Both are kept on the machine the agent works on, as JSON, so that neither has to be there
//! while the other is: an agent that was cut short finds the answer later, and a person who
//! was away finds the call. A field added later is optional, as in every message here.

use serde::{Deserialize, Serialize};

use crate::ListeningPort;

/// A page served on the machine the call was made on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    pub port: u16,
    /// Address to connect to *from that machine* to reach it, as in
    /// [`ListeningPort`](crate::ListeningPort).
    pub connect_host: String,
    /// What follows the port in the address, from the first slash on.
    pub path: String,
}

/// Which agent makes a call, and what for. The person may have several at work, and has left
/// the conversation this one is in.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Caller {
    /// What people know it as: `Codex`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// What it was asked to do, in a few words of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    /// The conversation it is in, by the name the agent gives its commands and its hooks alike.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
}

/// What an agent asks a person to try, and what it wants to know.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Call {
    /// Which call this is, among those kept on its machine.
    pub number: u32,
    /// Seconds since 1970.
    pub at: u64,
    pub question: String,
    pub page: Page,
    /// Name of the project the page belongs to, if known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    /// The directory the page was being served from, if known: how a different page that
    /// has since taken the same port is told apart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub served_from: Option<String>,
    /// Who is asking, if known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caller: Option<Caller>,
}

/// What the person's answer comes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Verdict {
    /// They tried it and it is good as it is.
    Good,
    /// Read what they said.
    Said,
    /// They put the call away without an opinion. Not a yes.
    SetAside,
}

/// What the person had in front of them when they answered, which need not be the page they
/// were called to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Seen {
    pub path: String,
    /// Size of the page's viewport, in CSS pixels.
    pub width: u32,
    pub height: u32,
}

/// The part of the page the person pointed at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pointed {
    /// A CSS selector that finds it in the page as it was.
    pub selector: String,
    /// The element's name: `button`, `div`.
    pub element: String,
    /// The words on it, shortened.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Where it was in the viewport, in CSS pixels.
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Answer {
    /// Seconds since 1970.
    pub at: u64,
    pub verdict: Verdict,
    /// In the person's own words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub words: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seen: Option<Seen>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pointed: Option<Pointed>,
    /// Where the picture of what they saw is, on the machine the call was made on. Filled in
    /// by whoever keeps the picture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picture: Option<String>,
}

/// Why a call no longer waits although nobody answered it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "camelCase")]
pub enum Closed {
    /// The agent no longer needs to know.
    Withdrawn,
    /// The agent asked about the same page again.
    Replaced { by: u32 },
}

/// A call and all that has come of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Kept {
    pub call: Call,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<Answer>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed: Option<Closed>,
    /// Whether an agent has been given the answer.
    #[serde(default)]
    pub taken: bool,
    /// Whether an agent is kept from stopping until there is an answer, or was and was let go
    /// without one.
    #[serde(default)]
    pub waited: bool,
}

/// How far a call has come.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallState {
    Waiting,
    /// The person answered; no agent has read it yet.
    Answered,
    /// An agent has the answer.
    Taken,
    Withdrawn,
    Replaced {
        by: u32,
    },
}

/// An answer counts even if the call was closed while the person was writing it.
pub fn state(kept: &Kept) -> CallState {
    match (&kept.answer, kept.closed) {
        (Some(_), _) if kept.taken => CallState::Taken,
        (Some(_), _) => CallState::Answered,
        (None, Some(Closed::Withdrawn)) => CallState::Withdrawn,
        (None, Some(Closed::Replaced { by })) => CallState::Replaced { by },
        (None, None) => CallState::Waiting,
    }
}

/// Whether the page a call is about is still there to try.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Standing {
    Same,
    /// Nothing is served at that port any more.
    Gone,
    /// Something else is. Showing it as if it were what the call is about would mislead.
    Another {
        project: Option<String>,
    },
}

/// A server that was restarted is the same one, so it is recognised by where it runs and not
/// by its process.
pub fn standing(call: &Call, ports: &[ListeningPort]) -> Standing {
    let Some(now) = ports.iter().find(|port| port.port == call.page.port) else {
        return Standing::Gone;
    };
    let same_place = match (&call.served_from, &now.cwd) {
        (Some(then), Some(now)) => then == now,
        // Not known, so there is nothing to say against it.
        _ => true,
    };
    if same_place || (call.project.is_some() && call.project == now.project) {
        Standing::Same
    } else {
        Standing::Another {
            project: now.project.clone(),
        }
    }
}

/// One of the above as JSON.
pub fn encode(value: &impl Serialize) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "{}".to_string())
}

/// `None` for what this version does not understand.
pub fn decode<'a, T: Deserialize<'a>>(text: &'a str) -> Option<T> {
    serde_json::from_str(text).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_reads_back_and_leaves_out_what_is_not_known() {
        let call = Call {
            number: 3,
            at: 1_800_000_000,
            question: "收起够快吗？".to_string(),
            page: Page {
                port: 5173,
                connect_host: "127.0.0.1".to_string(),
                path: "/settings".to_string(),
            },
            project: None,
            served_from: None,
            caller: None,
        };
        let text = encode(&call);

        assert!(!text.contains("project") && text.contains("connectHost"), "{text}");
        assert!(!text.contains("caller"), "{text}");
        assert_eq!(decode(&text), Some(call));
    }

    #[test]
    fn an_answer_with_more_in_it_than_this_version_knows_is_still_read() {
        let answer: Answer = decode(r#"{"at":1,"verdict":"setAside","mood":"tired"}"#).unwrap();
        assert_eq!(answer.verdict, Verdict::SetAside);
        assert_eq!(answer.words, None);
    }

    #[test]
    fn a_closed_call_says_why() {
        assert_eq!(encode(&Closed::Withdrawn), r#"{"reason":"withdrawn"}"#);
        assert_eq!(
            decode::<Closed>(r#"{"reason":"replaced","by":4}"#),
            Some(Closed::Replaced { by: 4 })
        );
    }
}
