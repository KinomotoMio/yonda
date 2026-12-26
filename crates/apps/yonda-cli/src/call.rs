//! `yonda call` and `yonda calls`: an agent needs the person, and reads what they answer. What
//! the commands print is for the agent, in words it can act on.

use yonda_host::calls::{Ask, CallState, mark, page, version};
use yonda_protocol::call::{Answer, Kept, PictureMark, Verdict, Wants};

use crate::support::{Arguments, UsageError};

pub const HELP: &str = "\
yonda call — reach the person when you need them.

  yonda call \"<what you need of them>\" --task \"<what you were asked to do>\"

One sentence is enough. The person gets a notification, wherever they are connected from, and
the command prints what they answer. They are not in your conversation then, and may have
other agents at work: --task tells them in a few words whose question it is.

  yonda call \"Delete the old data, or keep it?\" --option Delete --option Keep
  yonda call \"Does the sidebar close quickly enough now?\" --page 5173/settings
  yonda call \"Is this too crowded?\" --page 5173 --at \"#buy | It takes two lines now\"
  yonda call \"Which one?\" --version \"Narrow=5173\" --version \"Wide=5174\"
  yonda call \"Where should the drums come in? Point to the spot.\" --window \"Logic Pro\"
  yonda call \"A beat earlier, here?\" --on 14 --at 860,320
  yonda call \"Plug in the phone and unlock it\" --do
  yonda call \"The import runs until noon; the page is slow meanwhile\" --tell

When to call
  When only they can settle it and they are not with you in the conversation, as when they are
  connected to this machine from another device: a decision, something only they know,
  something their hands have to do or somebody else has to be asked, a change of direction,
  how a thing looks or feels. While they are with you, ask in the conversation instead.
  Not to say that you are done: Yonda tells them that you stopped. Not for what you can find
  out or check yourself. Ask one thing at a time, in their language.
  Never ask for a password, a key or a code. Have them enter it where it belongs, with --do.

What it can bring along, in any combination that makes sense
  --about <words>       What they have to know to answer, in a few lines at most
  --option <words>      An answer to pick; two to four. They can still say something else
  --page <page>         A page you serve here, running: 5173, 5173/settings or the address your
                        dev server printed. They use it, and can point at a part of it.
                        `yonda call <page> \"<question>\"` is the same
  --at <css>            Marks an element of the page; \"<css> | <note>\" says something to it.
                        Repeat it to walk them through several, each answered in turn
  --version <name>=<page>
                        Versions to switch between in place and to choose from; two to four
  --do                  They are to do something, and answer that it is done or cannot be
  --window <app>        An app to open, like \"Simulator\". They can point in a frozen window
                        and send the marked picture with their answer
  --on <call>           Point back on a window picture they shared in this conversation.
                        Use --at x,y or --at x,y,width,height in original pixels from the
                        top left. They can reply on the same still. No new capture.
  --tell                Only tells them something. Nobody answers, and the command returns

Waiting
  The command waits until the person answers, which can take minutes or a night. If your
  tool ends long commands, run this one in the background, or pass --no-wait and come back
  with `yonda calls <number> --wait`. A call outlives the command that made it.
  Codex is not woken when a command ends. With Yonda's hook set up there, pass --no-wait and
  stop: the hook waits instead, and brings you the answer.
  No answer is not a yes. If they say not now, the call stays and they are told of it again
  later. Do something else meanwhile, or stop there.
  An answer does not prove who gave it.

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
  0  the person answered; read what they said. With --tell: they are told
  3  the person set the call aside without an answer
  4  nobody has answered yet
  5  the call was withdrawn, or replaced by a newer one that asks the same or about the same
     page";

/// What `yonda call` was given.
pub struct Request {
    pub ask: Ask,
    pub task: Option<String>,
    pub wait: bool,
    pub at_most: Option<u64>,
    pub json: bool,
    pub open: bool,
}

/// `None` if it is only asked how to call.
pub fn request(tokens: &[String]) -> Result<Option<Request>, UsageError> {
    let args = Arguments::parse(
        tokens,
        &["--do", "--tell", "--no-wait", "--json", "--no-open", "--help", "-h"],
        &[
            "--about",
            "--option",
            "--page",
            "--at",
            "--version",
            "--window",
            "--on",
            "--task",
            "--at-most",
        ],
    )?;
    if args.has("--help") || args.has("-h") {
        return Ok(None);
    }
    let usage = |problem: &str| UsageError(format!("{problem}\n\n{HELP}"));
    // A page first, as version 0.2.0 wants it, or only what is needed.
    let (at, question) = match (args.positionals.as_slice(), args.value("--page")) {
        ([at, question], None) => (Some(at.as_str()), question),
        ([_, _], Some(_)) => return Err(usage("the page is there twice: before the question and with --page")),
        ([question], _) if page(question).is_ok() => {
            return Err(usage("say in a sentence what you need of the person there"));
        }
        ([question], at) => (at, question),
        _ => return Err(usage("a call takes one sentence, in quotes")),
    };
    let wants = match (args.has("--do"), args.has("--tell")) {
        (true, true) => {
            return Err(usage(
                "--do waits until it is done, and --tell for nothing; use one of them",
            ));
        }
        (true, false) => Wants::Hands,
        (false, true) => Wants::Nothing,
        (false, false) => Wants::Answer,
    };
    let text = |name: &str| args.value(name).map(String::from);
    let on_picture = match args.values("--on") {
        [] => None,
        [source] => {
            let number = source
                .parse::<u32>()
                .ok()
                .filter(|number| *number > 0)
                .ok_or_else(|| UsageError("--on needs an answered call number".into()))?;
            let [place] = args.values("--at") else {
                return Err(UsageError("--on needs one --at x,y or --at x,y,width,height".into()));
            };
            Some((number, pixel_mark(place)?))
        }
        _ => return Err(UsageError("use --on once for one picture".into())),
    };
    Ok(Some(Request {
        ask: Ask {
            question: question.clone(),
            wants,
            about: text("--about"),
            options: args.values("--option").to_vec(),
            page: at.map(page).transpose().map_err(UsageError)?,
            marks: if on_picture.is_some() {
                Vec::new()
            } else {
                all(args.values("--at"), mark)?
            },
            versions: all(args.values("--version"), version)?,
            window: text("--window"),
            on_picture,
            project: None,
            caller: None,
        },
        task: text("--task"),
        wait: !args.has("--no-wait"),
        at_most: at_most(&args)?,
        json: args.has("--json"),
        open: !args.has("--no-open"),
    }))
}

fn pixel_mark(text: &str) -> Result<PictureMark, UsageError> {
    let numbers = text
        .split(',')
        .map(|n| n.trim().parse::<u32>())
        .collect::<Result<Vec<_>, _>>();
    let (x, y, width, height) = match numbers.as_deref() {
        Ok(&[x, y]) => (x, y, 1, 1),
        Ok(&[x, y, width, height]) if width > 0 && height > 0 => (x, y, width, height),
        _ => {
            return Err(UsageError(
                "on a picture, use --at x,y or --at x,y,width,height in whole pixels with positive sizes".into(),
            ));
        }
    };
    Ok(PictureMark { x, y, width, height })
}

fn all<T>(texts: &[String], read: impl Fn(&str) -> Result<T, String>) -> Result<Vec<T>, UsageError> {
    texts.iter().map(|text| read(text).map_err(UsageError)).collect()
}

/// How many seconds to wait for an answer, if not as long as it takes.
pub fn at_most(args: &Arguments) -> Result<Option<u64>, UsageError> {
    args.value("--at-most")
        .map(|text| {
            text.parse::<u64>()
                .map_err(|_| UsageError("--at-most must be a number of seconds".to_string()))
        })
        .transpose()
}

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
            CallState::Replaced { by } => format!("Call {number} was replaced by call {by}."),
            _ if kept.call.wants == Wants::Nothing => format!("The person has not seen call {number} yet."),
            _ => format!(
                "Nobody has answered call {number} yet. That is not a yes. {}; to wait for the answer: \
                 yonda calls {number} --wait",
                if kept.later.is_some() {
                    "The person said not now, and is told of it again later"
                } else {
                    "The call stays"
                }
            ),
        };
    };
    let mut lines = said(kept, answer);
    if let Some(on) = &kept.call.on_picture {
        let mark = on.mark;
        lines.push(format!(
            "On the picture from call {}. You indicated {}×{} at ({}, {}) px from top left.",
            on.source, mark.width, mark.height, mark.x, mark.y
        ));
    }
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
    if let Some(frame) = answer.window_picture {
        lines.push(format!("Window image: {}×{} px", frame.width, frame.height));
        if let Some(mark) = frame.mark {
            let (x, y) = (mark.x, mark.y);
            lines.push(if (mark.width, mark.height) == (1, 1) {
                format!("Point in image: ({x}, {y}) px from top left")
            } else {
                format!(
                    "Area in image: {}×{} px at ({x}, {y}) from top left",
                    mark.width, mark.height
                )
            });
        }
    }
    if let Some(picture) = &answer.picture {
        lines.push(format!("Picture: {picture}"));
        if answer.window_picture.is_some() && kept.call.window.is_some() {
            lines.push(format!(
                "To point back on this picture, use --on {} --at x,y or --at x,y,width,height.",
                kept.call.number
            ));
        }
    }
    lines.join("\n")
}

fn some(words: Option<&String>) -> Option<&str> {
    words.map(|words| words.trim()).filter(|words| !words.is_empty())
}

/// What the person said, one thing a line.
fn said(kept: &Kept, answer: &Answer) -> Vec<String> {
    let words = some(answer.words.as_ref());
    let is_choice = !(kept.call.options.is_empty() && kept.call.versions.is_empty());
    let good = match kept.call.wants {
        Wants::Hands => "The person did it.",
        Wants::Nothing => "The person has seen it.",
        // Version 0.2.0 shows a call with a page without its choices, and offers a yes.
        Wants::Answer if is_choice => {
            "The person looked at the page and chose none: their Yonda may be too old to show what there is to choose. \
             That settles nothing, and is a yes to none of it. Ask again with the choice in the question itself."
        }
        Wants::Answer => "The person tried it: good as it is.",
    };
    let first = match (answer.verdict, &answer.chosen) {
        (Verdict::SetAside, _) => {
            return vec![
                "The person set the call aside without an answer. That is not a yes; do not ask the same again."
                    .to_string(),
            ];
        }
        (Verdict::Good, None) => Some(good.to_string()),
        (Verdict::Said | Verdict::Good, Some(chosen)) => Some(format!("The person chose: {chosen}")),
        (Verdict::Said, None) if answer.cannot => Some("The person says that it cannot be done.".to_string()),
        (Verdict::Said, None) if words.is_none() && answer.replies.is_empty() => {
            Some("The person pointed at something without a word.".to_string())
        }
        (Verdict::Said, None) => None,
    };
    let mut lines: Vec<String> = match (first, words) {
        (Some(first), Some(words)) => vec![first, format!("They add: {words}")],
        (Some(first), None) => vec![first],
        (None, Some(words)) => vec![format!("The person says: {words}")],
        (None, None) => vec!["The person answered each place:".to_string()],
    };
    let place = |mark: u32| {
        let marked = kept.call.marks.get((mark as usize).wrapping_sub(1));
        marked.map_or_else(|| mark.to_string(), |marked| format!("{mark} ({})", marked.selector))
    };
    for reply in &answer.replies {
        let says = match (reply.verdict, some(reply.words.as_ref())) {
            (Verdict::Good, None) => "good as it is".to_string(),
            (Verdict::Good, Some(words)) => format!("good as it is. {words}"),
            (Verdict::Said, words) => words.unwrap_or("nothing").to_string(),
            (Verdict::SetAside, _) => "passed over, which is not a yes".to_string(),
        };
        lines.push(format!("At {}: {says}", place(reply.mark)));
    }
    for mark in &answer.missing {
        lines.push(format!("Not found in the page, and not shown: {}", place(*mark)));
    }
    lines
}

/// The same for an agent that stopped, and is told by its hook.
#[cfg(unix)]
pub fn brought(kept: &Kept) -> String {
    let call = &kept.call;
    format!(
        "{}\n\nThat is what they say to call {}: “{}”. Act on it. If you need them again and they are not in the \
         conversation, make another call{}",
        outcome(CallState::Answered, kept),
        call.number,
        call.question,
        if call.page.is_some() {
            "; they are at the page now."
        } else {
            "."
        }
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

#[cfg(unix)]
pub use here::{ask, list, one, withdraw};

#[cfg(unix)]
mod here {
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

    use yonda_host::calls::{CallState, Calls, caller, state};
    use yonda_protocol::call::{Kept, Page, Wants, encode};
    use yonda_unix::{app, calls, ports};

    use super::{Request, outcome, status, summary};
    use crate::support::{fail, say, warn};

    const LOOK_EVERY: Duration = Duration::from_millis(500);

    /// `yonda call`.
    pub fn ask(request: Request) -> ! {
        let Request { mut ask, .. } = request;
        let pages: Vec<&Page> = ask
            .page
            .iter()
            .chain(ask.versions.iter().map(|version| &version.page))
            .collect();
        // Looking at every process takes a moment, and tells nothing about a call without a page.
        let listening = (!pages.is_empty()).then(ports::listening).flatten();
        if let Some(listening) = &listening
            && let Some(page) = pages
                .iter()
                .find(|page| !listening.iter().any(|port| port.port == page.port))
        {
            fail(
                &format!("nothing is listening on port {}; start the dev server first", page.port),
                1,
            );
        }
        ask.project = std::env::current_dir()
            .ok()
            .and_then(|directory| ports::known_as(&directory.to_string_lossy()));
        ask.caller = caller(|name| std::env::var(name).ok(), request.task.as_deref());
        let calls = calls::here();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_secs());
        let call = calls
            .make(ask, &listening.unwrap_or_default(), now)
            .unwrap_or_else(|problem| fail(&problem, 2));
        if request.open && !app::wake() {
            warn(
                "the Yonda app could not be opened from here. If it is not open already, nobody hears of the call until it is",
            );
        }
        let number = call.number;
        let is_told = call.wants == Wants::Nothing;
        if is_told || !request.wait {
            say(&if request.json {
                encode(&read(&calls, number))
            } else if is_told {
                format!("Call {number} tells the person. Go on; there is no answer to wait for.")
            } else {
                format!("Call {number} is waiting for the person. For the answer: yonda calls {number} --wait")
            });
            std::process::exit(0)
        }
        warn(&format!(
            "call {number} is waiting for the person. If this command is cut short: yonda calls {number} --wait"
        ));
        finish(&calls, number, true, request.at_most, request.json)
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
                "{:>4}  {}  {}{}{}",
                call.number,
                summary(state(kept)),
                call.page
                    .as_ref()
                    .map(|page| format!("{}{}  ", page.port, page.path))
                    .unwrap_or_default(),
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
        let mut put_off = None;
        let (kept, state) = loop {
            let kept = read(calls, number);
            let state = state(&kept);
            let waited = patience.is_some_and(|patience| started.elapsed() >= patience);
            if state != CallState::Waiting || !wait || waited {
                break (kept, state);
            }
            if kept.later != put_off {
                put_off = kept.later;
                warn("the person said not now. The call stays, and they are told of it again later");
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
    use super::Request;
    use crate::support::fail;

    const NOT_YET: &str = "calls are not available on this platform yet";

    pub fn ask(_: Request) -> ! {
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
    use yonda_protocol::call::{Pointed, Reply, Seen, decode};

    use super::*;

    fn kept(answer: Option<Answer>) -> Kept {
        Kept {
            answer,
            ..decode(
                r##"{"call":{"number":3,"at":1,"question":"Quick enough?","page":{"port":5173,"connectHost":"localhost",
                "path":"/"},"marks":[{"selector":"#buy"},{"selector":"nav"}]}}"##,
            )
            .unwrap()
        }
    }

    fn wanting(wants: Wants, answer: Option<Answer>) -> Kept {
        let mut kept = kept(answer);
        kept.call.wants = wants;
        kept
    }

    fn answer(verdict: Verdict, words: Option<&str>) -> Answer {
        Answer {
            at: 2,
            verdict,
            words: words.map(String::from),
            chosen: None,
            cannot: false,
            replies: Vec::new(),
            missing: Vec::new(),
            seen: None,
            pointed: None,
            window_picture: None,
            picture: None,
        }
    }

    #[test]
    fn a_window_mark_is_relative_to_the_png_and_has_no_css_selector() {
        use yonda_protocol::call::{PictureMark, WindowPicture};
        let describe = |width, height| {
            let mut said = answer(Verdict::Said, Some("Here"));
            said.picture = Some("picture.png".to_string());
            said.window_picture = Some(WindowPicture {
                width: 960,
                height: 540,
                mark: Some(PictureMark {
                    x: 42,
                    y: 5,
                    width,
                    height,
                }),
            });
            let mut request = kept(Some(said));
            request.call.page = None;
            request.call.window = Some("Player".to_string());
            outcome(CallState::Answered, &request)
        };
        let point = describe(1, 1);
        assert!(
            point.contains("Window image: 960×540 px\nPoint in image: (42, 5) px from top left\nPicture: picture.png")
        );
        assert!(!point.contains("selector"));
        assert!(describe(20, 10).contains("Area in image: 20×10 px at (42, 5) from top left"));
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

    #[test]
    fn a_choice_a_task_and_a_walk_come_back_as_what_they_are() {
        let of = |kept: Kept| outcome(CallState::Answered, &kept);
        let mut chose = answer(Verdict::Said, Some("but not today"));
        chose.chosen = Some("Delete".to_string());
        assert_eq!(
            of(kept(Some(chose))),
            "The person chose: Delete\nThey add: but not today"
        );

        assert_eq!(
            of(wanting(Wants::Hands, Some(answer(Verdict::Good, None)))),
            "The person did it."
        );
        let mut cannot = answer(Verdict::Said, None);
        cannot.cannot = true;
        assert!(of(wanting(Wants::Hands, Some(cannot))).contains("cannot be done"));

        let mut walk = answer(Verdict::Said, None);
        walk.replies = vec![Reply {
            mark: 1,
            verdict: Verdict::Said,
            words: Some("tighter".to_string()),
        }];
        walk.missing = vec![2];
        assert_eq!(
            of(kept(Some(walk))),
            "The person answered each place:\nAt 1 (#buy): tighter\nNot found in the page, and not shown: 2 (nav)"
        );
    }

    #[test]
    fn a_yes_to_a_choice_is_said_to_settle_nothing() {
        let good = || Some(answer(Verdict::Good, None));
        let mut options = kept(good());
        options.call.options = vec!["Delete".to_string(), "Keep".to_string()];
        let mut versions = kept(good());
        versions.call.versions = vec![version("A=5173").unwrap(), version("B=5174").unwrap()];
        for asked in [options, versions] {
            let says = outcome(CallState::Answered, &asked);
            assert!(
                says.contains("settles nothing") && !says.contains("good as it is"),
                "{says}"
            );
        }
        assert!(outcome(CallState::Answered, &kept(good())).contains("good as it is"));
    }

    #[test]
    fn not_now_is_said_to_be_no_answer() {
        let mut waiting = kept(None);
        waiting.later = Some(9);
        let says = outcome(CallState::Waiting, &waiting);
        assert!(says.contains("not a yes") && says.contains("not now"), "{says}");
        assert_eq!(status(CallState::Waiting, &waiting), 4);
    }

    fn asked(words: &[&str]) -> Result<Request, String> {
        let tokens: Vec<String> = words.iter().map(ToString::to_string).collect();
        match request(&tokens) {
            Ok(Some(request)) => Ok(request),
            Ok(None) => Err("help".to_string()),
            Err(error) => Err(error.0.lines().next().unwrap_or_default().to_string()),
        }
    }

    #[test]
    fn pointing_back_needs_one_pixel_point_or_area_and_one_call() {
        let point = asked(&["Here?", "--on", "14", "--at", "0,320"]).unwrap().ask;
        assert_eq!(
            point.on_picture,
            Some((
                14,
                PictureMark {
                    x: 0,
                    y: 320,
                    width: 1,
                    height: 1
                }
            ))
        );
        assert!(point.marks.is_empty());
        let area = asked(&["Here?", "--at", "10, 20, 30, 40", "--on", "1"]).unwrap().ask;
        assert_eq!(
            area.on_picture,
            Some((
                1,
                PictureMark {
                    x: 10,
                    y: 20,
                    width: 30,
                    height: 40
                }
            ))
        );
        for mark in [
            "#pay",
            "3",
            "1,2,3",
            "0,0,0,8",
            "0,5,8,0",
            "0,-1",
            "0,4294967296",
            "2.5,1",
        ] {
            assert!(asked(&["Here?", "--on", "14", "--at", mark]).is_err(), "{mark}");
        }
        assert!(asked(&["Here?", "--on", "0", "--at", "0,0"]).is_err());
        assert!(asked(&["Here?", "--on", "14"]).is_err());
        assert!(asked(&["Here?", "--on", "14", "--on", "15", "--at", "0,0"]).is_err());
        assert!(asked(&["Here?", "--on", "14", "--at", "0,0", "--at", "2,2"]).is_err());
        assert_eq!(
            asked(&["Here?", "--page", "5173", "--at", "#pay"])
                .unwrap()
                .ask
                .marks
                .len(),
            1
        );
    }

    #[test]
    fn a_sentence_is_a_call_and_the_page_first_still_is() {
        let ask = |words: &[&str]| asked(words).unwrap().ask;
        assert_eq!(ask(&["Keep it?"]).page, None);
        let old = ask(&["5173/a", "Quick enough?"]);
        assert_eq!(old, ask(&["Quick enough?", "--page", "5173/a"]));
        assert_eq!(old.page.unwrap().path, "/a");

        let request = asked(&[
            "Plug it in",
            "--do",
            "--window",
            "Simulator",
            "--no-wait",
            "--task",
            "Test it",
        ])
        .unwrap();
        assert_eq!(request.ask.wants, Wants::Hands);
        assert_eq!(request.ask.window.as_deref(), Some("Simulator"));
        assert!(!request.wait && request.open && request.task.is_some());
        assert_eq!(ask(&["It runs.", "--tell"]).wants, Wants::Nothing);

        let walk = ask(&["Look", "--page", "5173", "--at", "#a | one", "--at", "#b"]);
        assert_eq!(walk.marks.len(), 2);
        let versions = ask(&["Which?", "--version", "A=5173", "--version", "B=5174/x"]);
        assert_eq!(versions.versions[1].page.path, "/x");
    }

    #[test]
    fn what_cannot_be_a_call_is_refused_with_a_reason() {
        for (words, says) in [
            (&[][..], "one sentence"),
            (&["Keep", "it?"], "is not a page"),
            (&["a", "b", "c"], "one sentence"),
            (&["5173"], "sentence"),
            (&["5173", "Good?", "--page", "5173"], "twice"),
            (&["Go", "--do", "--tell"], "one of them"),
            (&["Look", "--page", "example.com:80"], "another machine"),
            (&["Which?", "--version", "5173"], "is not a version"),
        ] {
            let problem = asked(words).err().unwrap();
            assert!(problem.contains(says), "{words:?}: {problem}");
        }
    }
}
