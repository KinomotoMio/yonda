//! Whether an agent that is about to stop should call the person first. Decided here: when
//! somebody counts as away, and which of the running pages a call could be about.
//!
//! An agent that stops says so where it was asked, and a person who left does not see it.
//! Most of the time that is fine, and being told to call every time would teach everybody to
//! ignore calls. So this speaks up only where a call can be made and is not being made.

use std::time::Duration;

use yonda_protocol::ListeningPort;
use yonda_protocol::call::{CallState, Kept, Verdict, state};

/// Nobody has touched this machine for so long: they are not waiting in front of it. Short,
/// because an agent stops only once, and somebody who left two minutes before that would
/// otherwise never hear of it. Somebody who only sat still gets a notification.
const AWAY_AFTER: Duration = Duration::from_secs(2 * 60);

/// How long the pages of a project are left alone after the person set a call about one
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

/// The servers a person who is away could be called about by an agent that works in
/// `project` and is about to stop; none when it had better just stop. `now` is in seconds
/// since 1970.
pub fn worth_a_call<'a>(
    project: &str,
    presence: Presence,
    servers: &'a [ListeningPort],
    kept: &[Kept],
    now: u64,
) -> Vec<&'a ListeningPort> {
    let ours: Vec<&ListeningPort> = servers
        .iter()
        .filter(|server| server.project.as_deref() == Some(project))
        .collect();
    let is_ours = |kept: &&Kept| {
        kept.call.project.as_deref() == Some(project) || ours.iter().any(|s| s.port == kept.call.page.port)
    };
    // One question at a time, and no asking again somebody who would rather not be asked.
    let is_enough = kept.iter().filter(is_ours).any(|kept| match state(kept) {
        CallState::Waiting => true,
        CallState::Answered | CallState::Taken => kept.answer.as_ref().is_some_and(|answer| {
            answer.verdict == Verdict::SetAside && now.saturating_sub(answer.at) < LEFT_ALONE_FOR
        }),
        CallState::Withdrawn | CallState::Replaced { .. } => false,
    });
    if is_enough || !presence.is_away() {
        Vec::new()
    } else {
        ours
    }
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
    use yonda_protocol::call::{Answer, Call, Page};

    use super::*;

    const NOW: u64 = 1_000_000;

    fn away() -> Presence {
        Presence::new(false, false, AWAY_AFTER)
    }

    fn server(port: u16, project: Option<&str>) -> ListeningPort {
        ListeningPort {
            port,
            connect_host: "127.0.0.1".to_string(),
            pid: 1,
            process: "node".to_string(),
            cwd: None,
            project: project.map(String::from),
            worktree: false,
        }
    }

    fn kept(port: u16, verdict: Option<(Verdict, u64)>) -> Kept {
        Kept {
            call: Call {
                number: 1,
                at: NOW - 10_000,
                question: "Quick enough?".to_string(),
                page: Page {
                    port,
                    connect_host: "localhost".to_string(),
                    path: "/".to_string(),
                },
                project: Some("shop".to_string()),
                served_from: None,
                caller: None,
            },
            answer: verdict.map(|(verdict, at)| Answer {
                at,
                verdict,
                words: None,
                seen: None,
                pointed: None,
                picture: None,
            }),
            closed: None,
            taken: verdict.is_some(),
            waited: false,
        }
    }

    fn ports(presence: Presence, kept: &[Kept]) -> Vec<u16> {
        let servers = [
            server(5173, Some("shop")),
            server(3000, Some("other")),
            server(5432, None),
        ];
        worth_a_call("shop", presence, &servers, kept, NOW)
            .iter()
            .map(|server| server.port)
            .collect()
    }

    #[test]
    fn somebody_is_away_once_the_screen_is_locked_or_nothing_was_touched_for_a_while() {
        assert!(!Presence::new(false, false, Duration::from_secs(119)).is_away());
        assert!(Presence::new(false, false, Duration::from_secs(120)).is_away());
        assert!(Presence::new(true, false, Duration::ZERO).is_away());
        assert!(Presence::new(false, true, Duration::ZERO).is_away());
    }

    #[test]
    fn a_call_is_worth_it_about_what_this_project_runs_and_only_while_nobody_is_there() {
        assert_eq!(ports(away(), &[]), [5173]);
        assert!(ports(Presence::new(false, false, Duration::ZERO), &[]).is_empty());
        assert!(worth_a_call("shop", away(), &[server(3000, Some("other"))], &[], NOW).is_empty());
    }

    #[test]
    fn nobody_is_asked_twice_at_once_nor_soon_after_they_would_rather_not() {
        assert!(ports(away(), &[kept(5173, None)]).is_empty());
        assert!(ports(away(), &[kept(5173, Some((Verdict::SetAside, NOW - 60)))]).is_empty());
        assert_eq!(
            ports(away(), &[kept(5173, Some((Verdict::SetAside, NOW - LEFT_ALONE_FOR)))]),
            [5173]
        );
        // What they said was dealt with, and there is something new to try.
        assert_eq!(ports(away(), &[kept(5173, Some((Verdict::Said, NOW - 60)))]), [5173]);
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
