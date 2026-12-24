//! Whether an agent that is about to stop is reminded that it can call the person. Decided
//! here: when somebody counts as away, and when a call would be one too many.
//!
//! That it stopped, a [notice](crate::notices) tells. The reminder is for what an agent would
//! otherwise leave in the conversation, for somebody who is not there to read it: something
//! only they can settle, with or without a page to look at.
//!
//! The reminder is words put into their conversation, so it is not given on a guess. Somebody
//! who touches nothing may be reading, and a locked screen or an agent started over SSH says
//! nothing of where they are. That they are connected from another device does.

use yonda_protocol::call::{CallState, Kept, Verdict, Wants, state};

/// How long the agents of a project leave the person alone after they set a call from one
/// aside, in seconds.
const LEFT_ALONE_FOR: u64 = 60 * 60;

/// Where the person is, as far as this machine can tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Presence {
    is_connected: bool,
    is_locked: bool,
}

impl Presence {
    /// `is_connected`: a client on another device is, right now. `is_locked`: the screen here
    /// is, or somebody else's session is on it.
    ///
    /// Seam (entry): a platform says whether somebody is at the machine.
    pub fn new(is_connected: bool, is_locked: bool) -> Self {
        Presence {
            is_connected,
            is_locked,
        }
    }

    /// The person is at another device, connected to this one.
    pub fn is_away(self) -> bool {
        self.is_connected
    }

    /// The person can have what is on the screen here before them.
    pub fn is_at_the_screen(self) -> bool {
        !self.is_locked && !self.is_away()
    }
}

/// Whether an agent that works in `project`, in the conversation `session`, and is about to
/// stop is reminded that it can call the person: they are away. `now` is in seconds since 1970.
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
        Presence::new(true, false)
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
    fn somebody_is_away_only_while_connected_from_another_device() {
        assert!(!Presence::new(false, false).is_away());
        assert!(!Presence::new(false, true).is_away());
        assert!(Presence::new(true, false).is_away() && Presence::new(true, true).is_away());
    }

    #[test]
    fn the_screen_is_before_nobody_who_is_away_or_has_locked_it() {
        assert!(Presence::new(false, false).is_at_the_screen());
        for (is_connected, is_locked) in [(true, false), (false, true), (true, true)] {
            assert!(!Presence::new(is_connected, is_locked).is_at_the_screen());
        }
    }

    #[test]
    fn whoever_is_away_may_be_called_and_nobody_who_is_there() {
        assert!(may_be_called(Some("shop"), None, away(), &[], NOW));
        assert!(may_be_called(None, None, away(), &[], NOW));
        for is_locked in [false, true] {
            let here = Presence::new(false, is_locked);
            assert!(!may_be_called(Some("shop"), None, here, &[], NOW));
        }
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
