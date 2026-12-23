//! `yonda call` and `yonda calls`: an agent asks a person to try something, and reads what
//! they answer. What the commands print is for the agent, in words it can act on.

use yonda_host::calls::CallState;
use yonda_protocol::call::{Kept, Verdict};

pub const HELP: &str = "\
yonda call — ask the person to come and try something you made.

  yonda call <page> \"<question>\" --task \"<what you were asked to do>\"

<page> is a port, a port with a path, or the address your dev server printed:
  5173      5173/settings      http://localhost:5173/settings

The person gets a notification. It opens the running page with your question under it. They
use the page, point at part of it if they like, and answer. The command prints the answer.
They are not in your conversation then, and may have other agents at work: --task tells them
in a few words whose question it is, \"Make the Buy button stand out\".

When to call
  Something is ready to be tried, and how it looks or feels decides what you do next.
  Do not call to say that you are done, or for what you can check yourself.
  Ask one thing that trying the page answers: \"Does the sidebar close quickly enough now?\"

Waiting
  The command waits until the person answers, which can take minutes or a night. If your
  tool ends long commands, run this one in the background, or pass --no-wait and come back
  with `yonda calls <number> --wait`. A call outlives the command that made it.
  Codex is not woken when a command ends. With Yonda's hook set up there, pass --no-wait and
  stop: the hook waits instead, and brings you the answer.
  No answer is not a yes. Do something else meanwhile, or stop there.

Options
  --task <words>        What you were asked to do, in a few words, in the person's language
  --at-most <seconds>   Stop waiting after this long. The call stays
  --no-wait             Print the call's number and return
  --json                Print the call and its answer as JSON
  --no-open             Do not open the Yonda app if it is closed

  yonda calls                       The calls of the last week and what came of them
  yonda calls <number> [--wait]     One call and its answer; --wait, --at-most, --json as above
  yonda calls <number> --withdraw   Take the question back

If the person hears nothing, `yonda doctor` says what is in the way.

Exit status
  0  the person answered; read what they said
  3  the person set the call aside without an answer
  4  nobody has answered yet
  5  the call was withdrawn, or replaced by a newer one about the same page";

/// The exit statuses in [`HELP`].
fn status(state: CallState, kept: &Kept) -> i32 {
    match state {
        CallState::Waiting => 4,
        CallState::Withdrawn | CallState::Replaced { .. } => 5,
        CallState::Answered | CallState::Taken => match kept.answer.as_ref().map(|answer| answer.verdict) {
            Some(Verdict::SetAside) => 3,
            _ => 0,
        },
    }
}

/// What came of a call, for an agent to act on.
fn outcome(state: CallState, kept: &Kept) -> String {
    let number = kept.call.number;
    let Some(answer) = &kept.answer else {
        return match state {
            CallState::Withdrawn => format!("Call {number} was withdrawn."),
            CallState::Replaced { by } => format!("Call {number} was replaced by call {by}, about the same page."),
            _ => format!(
                "Nobody has answered call {number} yet. That is not a yes. The call stays; to wait for the answer: \
                 yonda calls {number} --wait"
            ),
        };
    };
    let words = answer.words.as_deref().filter(|words| !words.trim().is_empty());
    let mut lines = vec![match (answer.verdict, words) {
        (Verdict::Good, None) => "The person tried it: good as it is.".to_string(),
        (Verdict::Good, Some(words)) => format!("The person tried it: good as it is. They add: {words}"),
        (Verdict::Said, Some(words)) => format!("The person says: {words}"),
        (Verdict::Said, None) => "The person pointed at something without a word.".to_string(),
        (Verdict::SetAside, _) => {
            "The person set the call aside without an answer. That is not a yes; do not ask the same again.".to_string()
        }
    }];
    if let Some(pointed) = &answer.pointed {
        let text = pointed
            .text
            .as_deref()
            .map(|text| format!(" “{text}”"))
            .unwrap_or_default();
        lines.push(format!(
            "Pointing at: <{}>{text}, selector {}, {}×{} at {},{}",
            pointed.element, pointed.selector, pointed.width, pointed.height, pointed.x, pointed.y
        ));
    }
    if let Some(seen) = &answer.seen {
        lines.push(format!(
            "On: {} in a {}×{} viewport",
            seen.path, seen.width, seen.height
        ));
    }
    if let Some(picture) = &answer.picture {
        lines.push(format!("Picture: {picture}"));
    }
    lines.join("\n")
}

/// The same for an agent that stopped, and is told by its hook.
#[cfg(unix)]
pub fn brought(kept: &Kept) -> String {
    format!(
        "{}\n\nThat is their answer to call {}: “{}”. Act on it. If it leads to something new for them to try, ask with \
         another call; they are at the page now.",
        outcome(CallState::Answered, kept),
        kept.call.number,
        kept.call.question
    )
}

fn summary(state: CallState) -> &'static str {
    match state {
        CallState::Waiting => "waiting",
        CallState::Answered => "answered, not read yet",
        CallState::Taken => "answered",
        CallState::Withdrawn => "withdrawn",
        CallState::Replaced { .. } => "replaced",
    }
}

pub struct Ask<'a> {
    pub page: &'a str,
    pub question: &'a str,
    pub task: Option<&'a str>,
    pub wait: bool,
    pub at_most: Option<u64>,
    pub json: bool,
    pub open: bool,
}

#[cfg(unix)]
pub use here::{ask, list, one, withdraw};

#[cfg(unix)]
mod here {
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

    use yonda_host::calls::{CallState, Calls, caller, page, state};
    use yonda_protocol::call::{Kept, encode};
    use yonda_unix::{app, calls, ports};

    use super::{Ask, outcome, status, summary};
    use crate::support::{fail, say, warn};

    const LOOK_EVERY: Duration = Duration::from_millis(500);

    /// `yonda call`.
    pub fn ask(ask: &Ask) -> ! {
        let page = page(ask.page).unwrap_or_else(|problem| fail(&problem, 2));
        let listening = ports::listening();
        let server = listening
            .as_ref()
            .and_then(|ports| ports.iter().find(|port| port.port == page.port));
        if listening.is_some() && server.is_none() {
            fail(
                &format!("nothing is listening on port {}; start the dev server first", page.port),
                1,
            );
        }
        let calls = calls::here();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_secs());
        let caller = caller(|name| std::env::var(name).ok(), ask.task);
        let call = calls
            .make(page, ask.question, server, caller, now)
            .unwrap_or_else(|problem| fail(&problem, 2));
        if ask.open && !app::wake() {
            warn(
                "the Yonda app could not be opened from here. If it is not open already, nobody hears of the call until it is",
            );
        }
        let number = call.number;
        if !ask.wait {
            if ask.json {
                say(&encode(&read(&calls, number)));
            } else {
                say(&format!(
                    "Call {number} is waiting for the person. For the answer: yonda calls {number} --wait"
                ));
            }
            std::process::exit(0)
        }
        warn(&format!(
            "call {number} is waiting for the person. If this command is cut short: yonda calls {number} --wait"
        ));
        finish(&calls, number, true, ask.at_most, ask.json)
    }

    /// `yonda calls <number>`.
    pub fn one(number: u32, wait: bool, at_most: Option<u64>, json: bool) -> ! {
        finish(&calls::here(), number, wait, at_most, json)
    }

    pub fn withdraw(number: u32) {
        match calls::here().withdraw(number) {
            Ok(()) => say(&format!("Call {number} is withdrawn.")),
            Err(problem) => fail(&problem, 1),
        }
    }

    /// `yonda calls`.
    pub fn list(json: bool) {
        let kept = calls::here().kept().unwrap_or_else(|error| fail(&error.to_string(), 1));
        if json {
            say(&encode(&kept));
        } else if kept.is_empty() {
            say("No calls in the last week. How to make one: yonda call --help");
        }
        for kept in kept.iter().filter(|_| !json) {
            let call = &kept.call;
            let agent = call.caller.as_ref().and_then(|caller| caller.agent.as_ref());
            say(&format!(
                "{:>4}  {}  {}{}  {}{}",
                call.number,
                summary(state(kept)),
                call.page.port,
                call.page.path,
                agent.map(|agent| format!("{agent}: ")).unwrap_or_default(),
                call.question
            ));
        }
    }

    fn read(calls: &Calls, number: u32) -> Kept {
        match calls.one(number) {
            Ok(Some(kept)) => kept,
            Ok(None) => fail(&format!("there is no call {number}"), 1),
            Err(error) => fail(&error.to_string(), 1),
        }
    }

    /// Prints what came of the call, once something has if `wait`, and says so with the
    /// exit status.
    fn finish(calls: &Calls, number: u32, wait: bool, at_most: Option<u64>, json: bool) -> ! {
        let started = Instant::now();
        let patience = at_most.map(Duration::from_secs);
        let (kept, state) = loop {
            let kept = read(calls, number);
            let state = state(&kept);
            let waited = patience.is_some_and(|patience| started.elapsed() >= patience);
            if state != CallState::Waiting || !wait || waited {
                break (kept, state);
            }
            std::thread::sleep(LOOK_EVERY);
        };
        say(&if json { encode(&kept) } else { outcome(state, &kept) });
        if state == CallState::Answered
            && let Err(error) = calls.take(number)
        {
            warn(&format!("could not note that the answer was read: {error}"));
        }
        std::process::exit(status(state, &kept))
    }
}

#[cfg(not(unix))]
mod elsewhere {
    use super::Ask;
    use crate::support::fail;

    const NOT_YET: &str = "calls are not available on this platform yet";

    pub fn ask(_: &Ask) -> ! {
        fail(NOT_YET, 1)
    }
    pub fn one(_: u32, _: bool, _: Option<u64>, _: bool) -> ! {
        fail(NOT_YET, 1)
    }
    pub fn withdraw(_: u32) {
        fail(NOT_YET, 1)
    }
    pub fn list(_: bool) {
        fail(NOT_YET, 1)
    }
}
#[cfg(not(unix))]
pub use elsewhere::{ask, list, one, withdraw};

#[cfg(test)]
mod tests {
    use yonda_protocol::call::{Answer, Call, Page, Pointed, Seen};

    use super::*;

    fn kept(answer: Option<Answer>) -> Kept {
        Kept {
            call: Call {
                number: 3,
                at: 1,
                question: "Quick enough?".to_string(),
                page: Page {
                    port: 5173,
                    connect_host: "localhost".to_string(),
                    path: "/".to_string(),
                },
                project: None,
                served_from: None,
                caller: None,
            },
            answer,
            closed: None,
            taken: false,
            waited: false,
        }
    }

    fn answer(verdict: Verdict, words: Option<&str>) -> Answer {
        Answer {
            at: 2,
            verdict,
            words: words.map(String::from),
            seen: None,
            pointed: None,
            picture: None,
        }
    }

    #[test]
    fn an_answer_says_what_was_said_what_was_pointed_at_and_where() {
        let mut said = answer(Verdict::Said, Some("再快一点"));
        said.pointed = Some(Pointed {
            selector: "#fold".to_string(),
            element: "button".to_string(),
            text: Some("收起".to_string()),
            x: 40,
            y: 30,
            width: 120,
            height: 40,
        });
        said.seen = Some(Seen {
            path: "/settings".to_string(),
            width: 1200,
            height: 700,
        });
        said.picture = Some("/tmp/picture.png".to_string());
        assert_eq!(
            outcome(CallState::Answered, &kept(Some(said))),
            "The person says: 再快一点\n\
             Pointing at: <button> “收起”, selector #fold, 120×40 at 40,30\n\
             On: /settings in a 1200×700 viewport\n\
             Picture: /tmp/picture.png"
        );
    }

    #[test]
    fn only_an_answer_ends_well_and_silence_is_said_not_to_be_one() {
        let waiting = kept(None);
        assert_eq!(status(CallState::Waiting, &waiting), 4);
        assert!(outcome(CallState::Waiting, &waiting).contains("not a yes"));
        assert_eq!(status(CallState::Replaced { by: 4 }, &waiting), 5);

        let good = kept(Some(answer(Verdict::Good, None)));
        assert_eq!(status(CallState::Answered, &good), 0);
        let aside = kept(Some(answer(Verdict::SetAside, None)));
        assert_eq!(status(CallState::Taken, &aside), 3);
        assert!(outcome(CallState::Taken, &aside).contains("not a yes"));
    }
}
