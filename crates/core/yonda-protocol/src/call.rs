//! A call: an agent needs the person, for a decision, for something only they know or for
//! their hands, and the person answers. A page it is about is only something it may bring.
//!
//! Both are kept on the machine the agent works on, as JSON, so that neither has to be there
//! while the other is: an agent that was cut short finds the answer later, and a person who
//! was away finds the call. A field added later is optional, as in every message here.
//!
//! Version 0.2.0 needs every call it reads to have a page, and knows three verdicts. What
//! it could not read is therefore kept out of its way (see [`HostMessage`](crate::HostMessage)),
//! and a [`Verdict`] gets no new values: what more an answer says is in fields of its own.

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

/// What an agent needs of the person.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Wants {
    /// Their hands: that they do something, and say that it is done or cannot be.
    Hands,
    /// Nothing: they are only to know.
    Nothing,
    /// An answer. Also what a later version wants and this one does not know.
    #[default]
    #[serde(other)]
    Answer,
}

impl Wants {
    fn is_answer(&self) -> bool {
        *self == Wants::Answer
    }
}

/// An element of the page that the question is about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Mark {
    /// A CSS selector. The first element it finds that can be seen is meant.
    pub selector: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// One of several pages the person is to choose from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Version {
    pub name: String,
    pub page: Page,
    /// As in [`Call`], for this page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub served_from: Option<String>,
}

/// What an agent needs the person for, and what it brings along.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Call {
    /// Which call this is, among those kept on its machine.
    pub number: u32,
    /// Seconds since 1970.
    pub at: u64,
    /// What it needs, in a sentence, whatever it [`Wants`].
    pub question: String,
    #[serde(default, skip_serializing_if = "Wants::is_answer")]
    pub wants: Wants,
    /// What the person has to know to answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
    /// Answers to choose from. The person may still say something else.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
    /// The page to look at. With `versions`, that of the first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<Page>,
    /// What to look at in it, one after the other.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub marks: Vec<Mark>,
    /// Pages to switch between in place, and to choose from.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub versions: Vec<Version>,
    /// The application whose window to open for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<String>,
    /// A place the agent points to on a window picture the person already shared.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_picture: Option<PictureReference>,
    /// Name of the project the page belongs to or, without a page, the agent works in.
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

impl Call {
    /// Every page the person may be shown.
    pub fn pages(&self) -> impl Iterator<Item = &Page> {
        self.page
            .iter()
            .chain(self.versions.iter().map(|version| &version.page))
    }
}

/// What the person's answer comes to. No further ones are added: 0.2.0 loses a message that
/// has one it does not know.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Verdict {
    /// They tried it and it is good as it is; did what they were asked to; or have seen what
    /// they were only to know.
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

/// A point (one pixel) or a rectangle in the attached PNG. The origin is its top left,
/// regardless of how large or where the window was on either machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PictureMark {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl PictureMark {
    pub fn fits(self, width: u32, height: u32) -> bool {
        let fits = |start: u32, length: u32, size: u32| length > 0 && start < size && length <= size - start;
        fits(self.x, self.width, width) && fits(self.y, self.height, height)
    }
}

/// A reference to the original answer, never a path or an image in the live call list.
/// The mark is in the original image's pixels, before any fitting to a new window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PictureReference {
    pub source: u32,
    pub source_at: u64,
    pub app: String,
    pub width: u32,
    pub height: u32,
    pub mark: PictureMark,
}

/// The frame the person chose to send from an application window. A mark, if any, is
/// drawn in the picture too, so someone with an older version can still see it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowPicture {
    pub width: u32,
    pub height: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mark: Option<PictureMark>,
}

/// What the person says to one of the marks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Reply {
    /// Which, counted from 1.
    pub mark: u32,
    pub verdict: Verdict,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub words: Option<String>,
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
    /// The option, or the name of the version, they chose. The verdict is then `Said`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chosen: Option<String>,
    /// What they were asked to do cannot be done. The verdict is then `Said`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cannot: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub replies: Vec<Reply>,
    /// The marks, counted from 1, whose place was not in the page.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing: Vec<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seen: Option<Seen>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pointed: Option<Pointed>,
    /// A native window has pixels. On an existing picture only the new coordinates travel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_picture: Option<WindowPicture>,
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
    /// Whether an agent has stopped on account of it: it is kept from stopping until there is
    /// an answer, or was let go without one. When it stops again, that is about something else.
    #[serde(default)]
    pub waited: bool,
    /// The person said not now. It still waits, and they are told of it again at this time, in
    /// seconds since 1970.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub later: Option<u64>,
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

/// Of the page the call is about. One without a page has nothing that could be gone.
pub fn standing(call: &Call, ports: &[ListeningPort]) -> Standing {
    call.page.as_ref().map_or(Standing::Same, |page| {
        standing_of(page, call.project.as_ref(), call.served_from.as_ref(), ports)
    })
}

/// Of each of its versions, in their order.
pub fn standings(call: &Call, ports: &[ListeningPort]) -> Vec<Standing> {
    let of = |version: &Version| {
        standing_of(
            &version.page,
            version.project.as_ref(),
            version.served_from.as_ref(),
            ports,
        )
    };
    call.versions.iter().map(of).collect()
}

/// A server that was restarted is the same one, so it is recognised by where it runs and not
/// by its process.
fn standing_of(
    page: &Page,
    project: Option<&String>,
    served_from: Option<&String>,
    ports: &[ListeningPort],
) -> Standing {
    let Some(now) = ports.iter().find(|port| port.port == page.port) else {
        return Standing::Gone;
    };
    let same_place = match (served_from, &now.cwd) {
        (Some(then), Some(now)) => then == now,
        // Not known, so there is nothing to say against it.
        _ => true,
    };
    if same_place || (project.is_some() && project == now.project.as_ref()) {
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
            wants: Wants::Answer,
            about: None,
            options: Vec::new(),
            page: Some(Page {
                port: 5173,
                connect_host: "127.0.0.1".to_string(),
                path: "/settings".to_string(),
            }),
            marks: Vec::new(),
            versions: Vec::new(),
            window: None,
            on_picture: None,
            project: None,
            served_from: None,
            caller: None,
        };
        let text = encode(&call);

        assert!(!text.contains("project") && text.contains("connectHost"), "{text}");
        for absent in ["caller", "wants", "options", "marks", "versions", "onPicture"] {
            assert!(!text.contains(absent), "{text}");
        }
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
