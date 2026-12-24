//! Whether an agent that is about to stop is reminded that it can call the person. Decided
//! here: when somebody counts as away, and when a call would be one too many.
//!
//! That it stopped, a [notice](crate::notices) tells. The reminder is for what an agent would
//! otherwise leave in the conversation, for somebody who is not there to read it: something
//! only they can settle, with or without a page to look at.

use std::time::Duration;

use yonda_protocol::call::{CallState, Kept, Verdict, Wants, state};

/// Nobody has touched this machine for so long: they are not waiting in front of it. Short,
/// because an agent stops only once, and somebody who left two minutes before that would
/// otherwise never hear of it. Somebody who only sat still gets a notification.
const AWAY_AFTER: Duration = Duration::from_secs(2 * 60);

/// How long the agents of a project leave the person alone after they set a call from one
/// aside, in seconds.
const LEFT_ALONE_FOR: u64 = 60 * 60;

/// Whether the person is at this machine, as far as a machine can tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Presence {
    locked: bool,
    elsewhere: bool,
    idle: Duration,
}

impl Presence {
    /// `locked`: the screen is, or somebody else's session is on it. `elsewhere`: the agent was
    /// started from another machine. `idle`: since a key, a button or the pointer last moved.
    ///
    /// Seam (entry): a platform says whether somebody is at the machine.
    pub fn new(locked: bool, elsewhere: bool, idle: Duration) -> Self {
        Presence {
            locked,
            elsewhere,
            idle,
        }
    }

    pub fn is_away(self) -> bool {
        self.locked || self.elsewhere || self.idle >= AWAY_AFTER
    }
}

/// Whether an agent that works in `project`, in the conversation `session`, and is about to
/// stop may call a person who is away. `now` is in seconds since 1970.
pub fn may_be_called(
    project: Option<&str>,
    session: Option<&str>,
    presence: Presence,
    kept: &[Kept],
    now: u64,
) -> bool {
    let is_ours = |kept: &&Kept| {
        let caller = kept.call.caller.as_ref();
        (project.is_some() && kept.call.project.as_deref() == project)
            || (session.is_some() && caller.and_then(|caller| caller.session.as_deref()) == session)
    };
    // One question at a time, and no asking again somebody who would rather not be asked.
    let is_enough = kept.iter().filter(is_ours).any(|kept| match state(kept) {
        CallState::Waiting => kept.call.wants != Wants::Nothing,
        CallState::Answered | CallState::Taken => kept.answer.as_ref().is_some_and(|answer| {
            answer.verdict == Verdict::SetAside && now.saturating_sub(answer.at) < LEFT_ALONE_FOR
        }),
        CallState::Withdrawn | CallState::Replaced { .. } => false,
    });
    presence.is_away() && !is_enough
}

/// Whether what a server says first, asked for `/`, is that it has a page to look at. Not
/// every server a project runs has one.
pub fn has_a_page(head: &str) -> bool {
    let mut lines = head.lines();
    let mut first = lines.next().unwrap_or_default().split_whitespace();
    let is_http = first.next().is_some_and(|version| version.starts_with("HTTP/"));
    let status = first.next().and_then(|status| status.parse::<u16>().ok()).unwrap_or(0);
    let is_html = lines.take_while(|line| !line.is_empty()).any(|line| {
        line.split_once(':').is_some_and(|(name, value)| {
            name.eq_ignore_ascii_case("content-type")
                && value.trim_start().to_ascii_lowercase().starts_with("text/html")
        })
    });
    // A page may be somewhere else: behind a sign-in, or under the language it is in.
    is_http && ((300..400).contains(&status) || (is_html && status < 400))
}

#[cfg(test)]
mod tests {
    use yonda_protocol::call::{Answer, decode};

    use super::*;

    const NOW: u64 = 1_000_000;

    fn away() -> Presence {
        Presence::new(false, false, AWAY_AFTER)
    }

    /// A call from the project `shop`, made in the conversation `a`.
    fn kept(wants: &str, verdict: Option<(Verdict, u64)>) -> Kept {
        let call = format!(
            r#"{{"number":1,"at":1,"question":"Keep it?","wants":"{wants}","project":"shop","caller":{{"session":"a"}}}}"#
        );
        let answer = |(verdict, at)| Answer {
            verdict,
            at,
            ..decode(r#"{"at":1,"verdict":"good"}"#).unwrap()
        };
        Kept {
            answer: verdict.map(answer),
            ..decode(&format!(r#"{{"call":{call}}}"#)).unwrap()
        }
    }

    fn may(kept: Kept) -> bool {
        may_be_called(Some("shop"), Some("b"), away(), &[kept], NOW)
    }

    #[test]
    fn somebody_is_away_once_the_screen_is_locked_or_nothing_was_touched_for_a_while() {
        assert!(!Presence::new(false, false, Duration::from_secs(119)).is_away());
        assert!(Presence::new(false, false, Duration::from_secs(120)).is_away());
        assert!(Presence::new(true, false, Duration::ZERO).is_away());
        assert!(Presence::new(false, true, Duration::ZERO).is_away());
    }

    #[test]
    fn whoever_is_away_may_be_called_and_nobody_who_is_there() {
        assert!(may_be_called(Some("shop"), None, away(), &[], NOW));
        assert!(may_be_called(None, None, away(), &[], NOW));
        let here = Presence::new(false, false, Duration::ZERO);
        assert!(!may_be_called(Some("shop"), None, here, &[], NOW));
    }

    #[test]
    fn nobody_is_asked_twice_at_once_nor_soon_after_they_would_rather_not() {
        assert!(!may(kept("answer", None)));
        assert!(!may(kept("answer", Some((Verdict::SetAside, NOW - 60)))));
        assert!(may(kept("answer", Some((Verdict::SetAside, NOW - LEFT_ALONE_FOR)))));
        // What they said was dealt with, and there may be something new to ask.
        assert!(may(kept("answer", Some((Verdict::Said, NOW - 60)))));
        // Having been told something, they were not asked anything.
        assert!(may(kept("nothing", None)));
    }

    #[test]
    fn another_project_is_another_matter_unless_the_same_agent_asks() {
        let waiting = [kept("answer", None)];
        assert!(may_be_called(Some("blog"), Some("b"), away(), &waiting, NOW));
        assert!(!may_be_called(Some("blog"), Some("a"), away(), &waiting, NOW));
        assert!(may_be_called(None, None, away(), &waiting, NOW));
    }

    #[test]
    fn a_server_without_a_page_is_told_from_one_with() {
        assert!(has_a_page(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\n\r\n<html>"
        ));
        assert!(has_a_page("HTTP/1.1 307 Temporary Redirect\r\nlocation: /en\r\n\r\n"));
        assert!(!has_a_page(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\n\r\n{}"
        ));
        assert!(!has_a_page("HTTP/1.1 404 Not Found\r\ncontent-type: text/html\r\n\r\n"));
        assert!(!has_a_page("HTTP/1.1 200 OK\r\n\r\ncontent-type: text/html"));
        assert!(!has_a_page("-ERR unknown command"));
    }
}
