//! Calling a person: an agent on this machine needs them. Decided here: what a call has to
//! say, when one stops waiting, what its answer counts for, and whether a page it is about is
//! still the one being served.
//!
//! A call does not need a host program to be running, nor the person to be there. It is
//! kept, by the platform's [`CallStore`], until the person answers and the agent has read it.

mod asking;
mod pictures;

use std::io;

pub use asking::{Ask, mark, version};
use yonda_protocol::ListeningPort;
use yonda_protocol::call::{Answer, Call, Caller, Closed, Kept, Page, Verdict, Wants};
pub use yonda_protocol::call::{CallState, Standing, standing, standings, state};

/// How long a call is kept after it was made, in seconds: a week, whatever came of it.
pub const KEPT_FOR: u64 = 7 * 24 * 60 * 60;

/// A question longer than this, in characters, is not read at a glance.
pub const LONGEST_QUESTION: usize = 280;

/// How long a call is left alone after the person said not now, unless they say how long, in
/// seconds.
pub const AGAIN_AFTER: u64 = 60 * 60;

/// Of the calls without a page that no longer wait, how many are shown on another machine.
/// Those with one are kept apart by their port.
const LATEST_OVER: usize = 5;

/// An agent that stops so soon after it told the person something, in seconds, has nothing to
/// add to it.
const JUST_NOW: u64 = 60;

/// What an agent says it is working on is cut to this many characters: it is there to be
/// recognised, not read.
const LONGEST_TASK: usize = 60;

/// The variable each agent sets for the commands it runs, with the name of the conversation
/// in it. Codex comes first: it is what another agent hands work to, and may have been started
/// with that one's variables.
pub(crate) const AGENTS: [(&str, &str); 2] = [("CODEX_THREAD_ID", "Codex"), ("CLAUDE_CODE_SESSION_ID", "Claude Code")];

/// What the program of each agent is called, the packages its script comes in, and the name of
/// the agent, as above.
pub(crate) const PROGRAMS: [(&str, &[&str], &str); 2] = [
    ("codex", &["/@openai/codex/"], "Codex"),
    (
        "claude",
        &["/@anthropic-ai/claude-code/", "/@anthropic-ai/claude-agent-sdk/"],
        "Claude Code",
    ),
];

/// Where calls are kept on this machine, so that they outlive the programs that make and
/// answer them.
///
/// Seam (platform): implemented once for each kind of system. Several programs use the same
/// place at once, so each of these happens whole or not at all.
pub trait CallStore: Send + Sync {
    /// The numbers of the calls kept, in any order.
    fn numbers(&self) -> io::Result<Vec<u32>>;
    /// `None` when there is no such call, or it cannot be understood.
    fn read(&self, number: u32) -> io::Result<Option<Kept>>;
    /// `false` when the call's number has been used.
    fn add(&self, call: &Call) -> io::Result<bool>;
    /// Keeps the answer, and the picture (PNG) with it. `false` when there is an answer already.
    fn answer(&self, number: u32, answer: &Answer, picture: Option<&[u8]>) -> io::Result<bool>;
    /// Reads only the picture kept with this answer. No path supplied by a caller is used.
    fn read_picture(&self, number: u32) -> io::Result<Vec<u8>>;
    fn close(&self, number: u32, closed: &Closed) -> io::Result<()>;
    /// Notes when the person is to be told again, in seconds since 1970.
    fn put_off(&self, number: u32, until: u64) -> io::Result<()>;
    /// Notes that an agent has been given the answer.
    fn take(&self, number: u32) -> io::Result<()>;
    /// Notes that an agent has stopped on account of the call, or takes that back.
    fn wait(&self, number: u32, waits: bool) -> io::Result<()>;
    fn remove(&self, number: u32) -> io::Result<()>;
}

/// Reads what an agent gives as the page: a port, a port and a path, or the address a dev
/// server prints when it starts.
pub fn page(text: &str) -> Result<Page, String> {
    let text = text.trim();
    if text.starts_with("https://") {
        return Err("only http pages can be shown so far".to_string());
    }
    let address = text.strip_prefix("http://").unwrap_or(text);
    if address.contains(|c: char| c.is_whitespace() || c.is_control()) {
        return Err(format!("“{text}” has a space in it; write it as %20"));
    }
    let (place, rest) = address.split_at(address.find(['/', '?', '#']).unwrap_or(address.len()));
    let port = match place.rsplit_once(':') {
        Some((name, port)) if is_here(name) => port,
        Some((name, _)) => {
            return Err(format!(
                "{name} is another machine; a call is about a page served on this one"
            ));
        }
        None => place,
    };
    let port = port.parse::<u16>().ok().filter(|port| *port > 0).ok_or_else(|| {
        format!("“{text}” is not a page: give a port, like 5173, or an address, like http://localhost:5173/settings")
    })?;
    Ok(Page {
        port,
        connect_host: "localhost".to_string(),
        path: if rest.starts_with('/') {
            rest.to_string()
        } else {
            format!("/{rest}")
        },
    })
}

fn is_here(name: &str) -> bool {
    matches!(name, "" | "localhost" | "127.0.0.1" | "0.0.0.0" | "[::1]" | "[::]")
}

/// Who is calling: the agent whose command this is, by the `variable`s it was started with, and
/// what it says it was asked to do.
pub fn caller(variable: impl Fn(&str) -> Option<String>, task: Option<&str>) -> Option<Caller> {
    let agent = AGENTS
        .iter()
        .find_map(|(name, agent)| Some((*agent, variable(name).filter(|session| !session.is_empty())?)));
    let task = task
        .map(|task| shortened(task, LONGEST_TASK))
        .filter(|task| !task.is_empty());
    (agent.is_some() || task.is_some()).then(|| Caller {
        agent: agent.as_ref().map(|(agent, _)| (*agent).to_string()),
        task,
        session: agent.map(|(_, session)| session),
    })
}

/// On one line, and with an ellipsis for what is over `longest` characters.
fn shortened(text: &str, longest: usize) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match line.char_indices().nth(longest) {
        None => line,
        Some((end, _)) => format!("{}…", line[..end].trim_end()),
    }
}

/// The calls kept on this machine.
pub struct Calls {
    store: Box<dyn CallStore>,
}

impl Calls {
    pub fn new(store: impl CallStore + 'static) -> Self {
        Calls { store: Box::new(store) }
    }

    /// Makes a call. `servers` is what listens on this machine, as far as that is known, and
    /// `now` is in seconds since 1970. A question that waits gives way to one that takes its
    /// place.
    pub fn make(&self, ask: Ask, servers: &[ListeningPort], now: u64) -> Result<Call, String> {
        let pointing = ask.on_picture;
        let mut call = ask.into_call(servers, now)?;
        if let Some((number, mark)) = pointing {
            call.on_picture = Some(self.point_back(&call, number, mark)?);
        }
        self.add(&mut call).map_err(|error| error.to_string())?;
        Ok(call)
    }

    fn add(&self, call: &mut Call) -> io::Result<()> {
        let before = self.kept()?;
        call.number = before.first().map_or(1, |latest| latest.call.number.saturating_add(1));
        // Another agent may be calling at this moment, and get the number first.
        while !self.store.add(call)? {
            call.number = call.number.checked_add(1).ok_or(io::ErrorKind::AlreadyExists)?;
        }
        for kept in before {
            if kept.call.at.saturating_add(KEPT_FOR) < call.at {
                self.store.remove(kept.call.number)?;
            } else if state(&kept) == CallState::Waiting && takes_the_place(call, &kept.call) {
                self.store
                    .close(kept.call.number, &Closed::Replaced { by: call.number })?;
            }
        }
        Ok(())
    }

    /// Every call kept, the latest first.
    pub fn kept(&self) -> io::Result<Vec<Kept>> {
        let mut numbers = self.store.numbers()?;
        numbers.sort_unstable_by(|a, b| b.cmp(a));
        let mut all = Vec::with_capacity(numbers.len());
        for number in numbers {
            all.extend(self.store.read(number)?);
        }
        Ok(all)
    }

    /// What somebody connected from another machine is shown: the calls that wait, and what
    /// became of the latest one per conversation and port and of the latest without a page.
    pub fn for_elsewhere(&self) -> io::Result<Vec<Kept>> {
        let mut ports = std::collections::BTreeSet::new();
        let mut over = 0;
        let mut shown = self.kept()?;
        shown.retain(|kept| {
            let waits = state(kept) == CallState::Waiting;
            match &kept.call.page {
                Some(page) => {
                    let (agent, session) = conversation(&kept.call);
                    ports.insert((page.port, agent.map(str::to_owned), session.map(str::to_owned))) || waits
                }
                None if waits => true,
                None => {
                    over += 1;
                    over <= LATEST_OVER
                }
            }
        });
        Ok(shown)
    }

    pub fn one(&self, number: u32) -> io::Result<Option<Kept>> {
        self.store.read(number)
    }

    /// Keeps the person's answer. The first answer to a call that waits is the answer.
    pub fn answer(&self, number: u32, answer: &Answer, picture: Option<&[u8]>) -> Result<(), String> {
        check(&self.waiting(number)?, answer, picture)?;
        match self.store.answer(number, answer, picture) {
            Ok(true) => Ok(()),
            Ok(false) => Err(format!("call {number} has been answered")),
            Err(error) => Err(error.to_string()),
        }
    }

    pub fn withdraw(&self, number: u32) -> Result<(), String> {
        self.waiting(number)?;
        self.store
            .close(number, &Closed::Withdrawn)
            .map_err(|error| error.to_string())
    }

    /// The person says not now: the call stays, and they are told of it again after so many
    /// seconds, or [`AGAIN_AFTER`]. That is not an answer. Returns when that will be.
    pub fn put_off(&self, number: u32, now: u64, seconds: Option<u64>) -> Result<u64, String> {
        self.waiting(number)?;
        let until = now.saturating_add(seconds.unwrap_or(AGAIN_AFTER));
        let kept = self.store.put_off(number, until);
        kept.map(|()| until).map_err(|error| error.to_string())
    }

    /// Notes that an agent has been given the answer.
    pub fn take(&self, number: u32) -> io::Result<()> {
        self.store.take(number)
    }

    /// Notes that an agent has stopped on account of the call, or takes that back.
    pub fn wait(&self, number: u32, waits: bool) -> io::Result<()> {
        self.store.wait(number, waits)
    }

    /// The call, if it waits.
    fn waiting(&self, number: u32) -> Result<Call, String> {
        let kept = self.one(number).map_err(|error| error.to_string())?;
        let kept = kept.ok_or_else(|| format!("there is no call {number}"))?;
        match state(&kept) {
            CallState::Waiting => Ok(kept.call),
            CallState::Answered | CallState::Taken => Err(format!("call {number} has been answered")),
            CallState::Withdrawn => Err(format!("call {number} was withdrawn")),
            CallState::Replaced { by } => Err(format!("call {number} was replaced by call {by}")),
        }
    }
}

/// Whether `answer` is one an agent can act on.
fn check(call: &Call, answer: &Answer, picture: Option<&[u8]>) -> Result<(), String> {
    if call.on_picture.is_some() && picture.is_some() {
        return Err("reply on the shared picture without attaching another image".into());
    }
    if let Some(frame) = answer.window_picture {
        if let Some(reference) = &call.on_picture {
            if (frame.width, frame.height) != (reference.width, reference.height) || frame.mark.is_none() {
                return Err("point on the original picture, in its own pixels".into());
            }
        } else if call.window.is_none() || picture.is_none_or(<[u8]>::is_empty) || frame.width == 0 || frame.height == 0
        {
            return Err("a window picture needs a window and an image".into());
        }
        if frame.mark.is_some_and(|mark| !mark.fits(frame.width, frame.height)) {
            return Err("the mark is outside the window picture".into());
        }
    }
    let said = answer.words.as_deref().is_some_and(|words| !words.trim().is_empty());
    let says_something =
        said || answer.pointed.is_some() || answer.chosen.is_some() || answer.cannot || !answer.replies.is_empty();
    if answer.verdict == Verdict::Said && !says_something {
        return Err("there is nothing in this answer".to_string());
    }
    // “Delete it, or keep it?” has no yes.
    if answer.verdict == Verdict::Good && call.wants == Wants::Answer && call.page.is_none() {
        return Err("this question is answered in words, or with one of its options".to_string());
    }
    if let Some(chosen) = &answer.chosen {
        let mut offered = call
            .options
            .iter()
            .chain(call.versions.iter().map(|version| &version.name));
        if !offered.any(|offered| offered == chosen) {
            return Err(format!("“{chosen}” is not one of the choices"));
        }
    }
    let mut marks = answer
        .replies
        .iter()
        .map(|reply| reply.mark)
        .chain(answer.missing.iter().copied());
    match marks.find(|mark| *mark == 0 || *mark as usize > call.marks.len()) {
        Some(mark) => Err(format!("the call marks no place {mark}")),
        None => Ok(()),
    }
}

fn is_made_in(kept: &Kept, session: &str) -> bool {
    let caller = kept.call.caller.as_ref();
    caller.and_then(|caller| caller.session.as_deref()) == Some(session)
}

/// The calls made in `session` that the agent has not heard the end of, the earliest first: an
/// answer it has not read, or a question that waits. An agent stops on account of a question
/// only once. If it was let go without an answer, the person went on some other way, and is
/// not to be kept from the agent by a question they passed over. What they were only told is
/// heard of again if they have something to say to it.
pub fn unheard(kept: &[Kept], session: &str) -> Vec<u32> {
    kept.iter()
        .rev()
        .filter(|kept| is_made_in(kept, session))
        .filter(|kept| match state(kept) {
            CallState::Waiting => !kept.waited && kept.call.wants != Wants::Nothing,
            CallState::Answered => {
                kept.call.wants != Wants::Nothing || kept.answer.as_ref().is_some_and(has_something_to_say)
            }
            CallState::Taken | CallState::Withdrawn | CallState::Replaced { .. } => false,
        })
        .map(|kept| kept.call.number)
        .collect()
}

/// Whether there is more in an answer than that they have seen it.
fn has_something_to_say(answer: &Answer) -> bool {
    let words = answer.words.as_deref().unwrap_or_default();
    answer.verdict == Verdict::Said || !words.trim().is_empty()
}

/// Whether the agent in `session` has told the person something so lately that they need not
/// hear of its stopping as well.
pub fn has_just_told(kept: &[Kept], session: &str, now: u64) -> bool {
    kept.iter().any(|kept| {
        kept.call.wants == Wants::Nothing && is_made_in(kept, session) && now.saturating_sub(kept.call.at) < JUST_NOW
    })
}

// Keep the old grouping for commands without a caller. A task description may change on a follow-up.
fn conversation(call: &Call) -> (Option<&str>, Option<&str>) {
    let caller = call.caller.as_ref();
    (
        caller.and_then(|c| c.agent.as_deref()),
        caller.and_then(|c| c.session.as_deref()),
    )
}

/// Whether the person need not answer `old` any more once there is `new`: it asks about the
/// same page or, without one, the same thing again. Being told something settles no question.
fn takes_the_place(new: &Call, old: &Call) -> bool {
    if conversation(new) != conversation(old) || (new.wants == Wants::Nothing && old.wants != Wants::Nothing) {
        return false;
    }
    match (&new.page, &old.page) {
        (Some(new), Some(old)) => new.port == old.port && new.path == old.path,
        (None, None) => new.question == old.question && new.on_picture == old.on_picture,
        _ => false,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    use super::*;

    #[derive(Default)]
    pub(crate) struct Memory(Mutex<BTreeMap<u32, Kept>>, Mutex<BTreeMap<u32, Vec<u8>>>);

    impl CallStore for Memory {
        fn numbers(&self) -> io::Result<Vec<u32>> {
            Ok(self.0.lock().unwrap().keys().copied().collect())
        }
        fn read(&self, number: u32) -> io::Result<Option<Kept>> {
            Ok(self.0.lock().unwrap().get(&number).cloned())
        }
        fn add(&self, call: &Call) -> io::Result<bool> {
            let mut all = self.0.lock().unwrap();
            if all.contains_key(&call.number) {
                return Ok(false);
            }
            let kept = Kept {
                call: call.clone(),
                answer: None,
                closed: None,
                taken: false,
                waited: false,
                later: None,
            };
            all.insert(call.number, kept);
            Ok(true)
        }
        fn answer(&self, number: u32, answer: &Answer, picture: Option<&[u8]>) -> io::Result<bool> {
            if let Some(bytes) = picture {
                self.1.lock().unwrap().insert(number, bytes.to_vec());
            }
            self.0.lock().unwrap().get_mut(&number).unwrap().answer = Some(answer.clone());
            Ok(true)
        }
        fn read_picture(&self, number: u32) -> io::Result<Vec<u8>> {
            self.1
                .lock()
                .unwrap()
                .get(&number)
                .cloned()
                .ok_or(io::ErrorKind::NotFound.into())
        }
        fn close(&self, number: u32, closed: &Closed) -> io::Result<()> {
            self.0.lock().unwrap().get_mut(&number).unwrap().closed = Some(*closed);
            Ok(())
        }
        fn put_off(&self, number: u32, until: u64) -> io::Result<()> {
            self.0.lock().unwrap().get_mut(&number).unwrap().later = Some(until);
            Ok(())
        }
        fn take(&self, number: u32) -> io::Result<()> {
            self.0.lock().unwrap().get_mut(&number).unwrap().taken = true;
            Ok(())
        }
        fn wait(&self, number: u32, waits: bool) -> io::Result<()> {
            self.0.lock().unwrap().get_mut(&number).unwrap().waited = waits;
            Ok(())
        }
        fn remove(&self, number: u32) -> io::Result<()> {
            self.0.lock().unwrap().remove(&number);
            self.1.lock().unwrap().remove(&number);
            Ok(())
        }
    }

    fn calls() -> Calls {
        Calls::new(Memory::default())
    }

    fn answer(verdict: Verdict, words: Option<&str>) -> Answer {
        Answer {
            at: 20,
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

    pub(crate) fn about(at: &str, question: &str, caller: Option<Caller>) -> Ask {
        Ask {
            question: question.to_string(),
            page: Some(page(at).unwrap()),
            caller,
            ..Ask::default()
        }
    }

    fn need(question: &str) -> Ask {
        Ask {
            question: question.to_string(),
            ..Ask::default()
        }
    }

    fn server(port: u16, cwd: &str, project: &str) -> ListeningPort {
        ListeningPort {
            port,
            connect_host: "::1".to_string(),
            pid: 1,
            process: "node".to_string(),
            cwd: Some(cwd.to_string()),
            project: Some(project.to_string()),
            worktree: false,
            started: None,
            agent: None,
        }
    }

    fn state_of(calls: &Calls, number: u32) -> CallState {
        state(&calls.one(number).unwrap().unwrap())
    }

    #[test]
    fn a_page_is_given_the_way_an_agent_has_it() {
        for (text, port, path) in [
            ("5173", 5173, "/"),
            ("5173/settings", 5173, "/settings"),
            (":3000", 3000, "/"),
            ("localhost:5173", 5173, "/"),
            ("http://localhost:5173/", 5173, "/"),
            ("http://127.0.0.1:8080?tab=2#top", 8080, "/?tab=2#top"),
            ("http://[::1]:4321/a:b/c", 4321, "/a:b/c"),
        ] {
            let page = page(text).unwrap_or_else(|error| panic!("{text}: {error}"));
            assert_eq!((page.port, page.path.as_str()), (port, path), "{text}");
        }
    }

    #[test]
    fn what_is_not_a_page_here_is_refused_with_a_reason() {
        assert!(page("https://localhost:5173").unwrap_err().contains("http"));
        assert!(page("example.com:80/").unwrap_err().contains("another machine"));
        for text in ["", "0", "70000", "settings", "file:///etc/passwd"] {
            assert!(page(text).is_err(), "{text}");
        }
        assert!(page("5173/a b").unwrap_err().contains("%20"));
    }

    #[test]
    fn a_call_needs_a_question_that_can_be_read_at_a_glance() {
        let calls = calls();
        assert!(calls.make(about("5173", "  ", None), &[], 1).is_err());
        let long = "？".repeat(LONGEST_QUESTION + 1);
        assert!(calls.make(about("5173", &long, None), &[], 1).is_err());
        assert!(calls.kept().unwrap().is_empty());
        assert!(calls.make(about("5173", &long[..3], None), &[], 1).is_ok());
    }

    #[test]
    fn a_call_knows_whose_page_it_is_about() {
        let from = server(5173, "/work/shop/web", "shop");
        let call = calls()
            .make(about("5173", " Quick enough? ", None), std::slice::from_ref(&from), 9)
            .unwrap();

        assert_eq!((call.number, call.at, call.question.as_str()), (1, 9, "Quick enough?"));
        assert_eq!(call.page.as_ref().unwrap().connect_host, "::1");
        assert_eq!(call.project.as_deref(), Some("shop"));
        assert_eq!(call.served_from.as_deref(), Some("/work/shop/web"));
    }

    #[test]
    fn a_call_says_which_agent_makes_it_and_what_for() {
        let only = |set: &'static str| move |name: &str| (name == set).then(|| "a-1".to_string());
        let codex = caller(only("CODEX_THREAD_ID"), Some(" 把购买按钮\n改得更显眼 ")).unwrap();
        assert_eq!(codex.agent.as_deref(), Some("Codex"));
        assert_eq!(codex.task.as_deref(), Some("把购买按钮 改得更显眼"));
        assert_eq!(codex.session.as_deref(), Some("a-1"));
        assert_eq!(
            caller(|_| Some("both".to_string()), None).unwrap().agent.as_deref(),
            Some("Codex")
        );
        assert_eq!(
            caller(only("CLAUDE_CODE_SESSION_ID"), None).unwrap().agent.as_deref(),
            Some("Claude Code")
        );

        assert_eq!(caller(|_| None, None), None);
        let unknown = caller(|_| Some(String::new()), Some(&"长".repeat(200))).unwrap();
        assert_eq!((unknown.agent, unknown.session), (None, None));
        assert_eq!(unknown.task.unwrap().chars().count(), LONGEST_TASK + 1);

        let call = calls()
            .make(about("5173", "Good?", Some(codex.clone())), &[], 1)
            .unwrap();
        assert_eq!(call.caller, Some(codex));
    }

    #[test]
    fn an_agent_hears_the_end_of_its_own_calls_and_is_held_up_for_each_once() {
        let calls = calls();
        let ask = |at: &str, session: Option<&str>| {
            let caller = session.map(|session| Caller {
                session: Some(session.to_string()),
                ..Caller::default()
            });
            calls.make(about(at, "Good?", caller), &[], 1).unwrap().number
        };
        let (first, second) = (ask("5173/a", Some("mine")), ask("5173/b", Some("mine")));
        ask("5173/c", Some("another"));
        ask("5173/d", None);
        let mine = || unheard(&calls.kept().unwrap(), "mine");
        assert_eq!(mine(), [first, second]);

        // Let go without an answer, it is not held up again, and still hears the answer.
        calls.wait(first, true).unwrap();
        assert_eq!(mine(), [second]);
        calls.answer(first, &answer(Verdict::Good, None), None).unwrap();
        assert_eq!(mine(), [first, second]);
        calls.take(first).unwrap();
        calls.withdraw(second).unwrap();
        assert!(mine().is_empty());
    }

    #[test]
    fn conversations_share_a_page_but_not_questions_or_answers() {
        let calls = calls();
        let ask = |agent: &str, session: &str, question: &str| {
            let caller = Caller {
                agent: Some(agent.into()),
                session: Some(session.into()),
                ..Caller::default()
            };
            calls
                .make(about("5173/settings", question, Some(caller)), &[], 1)
                .unwrap()
                .number
        };
        let first = ask("Codex", "a", "How does scrolling feel?");
        let second = ask("Codex", "b", "Keep the blue button?");
        let other = ask("Claude Code", "a", "Keep the blue button?");
        let anonymous = calls
            .make(about("5173/settings", "Good?", None), &[], 1)
            .unwrap()
            .number;
        assert_eq!(state_of(&calls, first), CallState::Waiting);
        let next = ask("Codex", "a", "Smoother?");
        assert_eq!(state_of(&calls, first), CallState::Replaced { by: next });
        calls.answer(second, &answer(Verdict::Good, None), None).unwrap();
        for number in [next, other, anonymous] {
            assert_eq!(state_of(&calls, number), CallState::Waiting);
        }
        let shown = calls.for_elsewhere().unwrap();
        assert_eq!(
            shown.iter().map(|k| k.call.number).collect::<Vec<_>>(),
            [next, anonymous, other, second]
        );
    }

    #[test]
    fn asking_about_the_same_page_again_replaces_the_question() {
        let calls = calls();
        let ask = |text: &str| calls.make(about(text, "Better?", None), &[], 10).unwrap().number;
        let (first, other, second) = (ask("5173/a"), ask("5173/b"), ask("5173/a"));

        assert_eq!(state_of(&calls, first), CallState::Replaced { by: second });
        assert_eq!(state_of(&calls, other), CallState::Waiting);
        assert_eq!(state_of(&calls, second), CallState::Waiting);
        let order: Vec<u32> = calls.kept().unwrap().iter().map(|kept| kept.call.number).collect();
        assert_eq!(order, [second, other, first], "the latest first");
    }

    #[test]
    fn silence_is_never_an_answer_and_the_first_answer_stands() {
        let calls = calls();
        let number = calls.make(about("5173", "Good?", None), &[], 10).unwrap().number;
        assert_eq!(state_of(&calls, number), CallState::Waiting);
        assert!(calls.answer(number, &answer(Verdict::Said, Some(" ")), None).is_err());
        assert_eq!(state_of(&calls, number), CallState::Waiting);

        calls
            .answer(number, &answer(Verdict::Said, Some("slower")), None)
            .unwrap();
        assert_eq!(state_of(&calls, number), CallState::Answered);
        assert!(calls.answer(number, &answer(Verdict::Good, None), None).is_err());
        assert!(calls.withdraw(number).is_err());

        calls.take(number).unwrap();
        assert_eq!(state_of(&calls, number), CallState::Taken);
    }

    #[test]
    fn a_withdrawn_call_cannot_be_answered() {
        let calls = calls();
        let number = calls.make(about("5173", "Good?", None), &[], 10).unwrap().number;
        calls.withdraw(number).unwrap();
        let refused = calls.answer(number, &answer(Verdict::Good, None), None).unwrap_err();
        assert!(refused.contains("withdrawn"), "{refused}");
        assert!(calls.answer(99, &answer(Verdict::Good, None), None).is_err());
    }

    #[test]
    fn an_answer_given_while_the_call_was_being_closed_still_counts() {
        let kept = Kept {
            call: calls().make(about("5173", "Good?", None), &[], 10).unwrap(),
            answer: Some(answer(Verdict::Good, None)),
            closed: Some(Closed::Replaced { by: 2 }),
            taken: false,
            waited: false,
            later: None,
        };
        assert_eq!(state(&kept), CallState::Answered);
    }

    #[test]
    fn calls_are_let_go_after_a_week() {
        let calls = calls();
        let old = calls.make(about("5173", "Good?", None), &[], 10).unwrap().number;
        let recent = calls.make(about("3000", "Good?", None), &[], KEPT_FOR).unwrap().number;
        let new = calls
            .make(about("4000", "Good?", None), &[], KEPT_FOR + 11)
            .unwrap()
            .number;

        assert_eq!(calls.one(old).unwrap(), None);
        assert!(calls.one(recent).unwrap().is_some() && calls.one(new).unwrap().is_some());
    }

    #[test]
    fn a_page_is_the_same_while_the_same_project_serves_it() {
        let then = server(5173, "/work/shop/web", "shop");
        let call = calls()
            .make(about("5173", "Good?", None), std::slice::from_ref(&then), 1)
            .unwrap();

        let mut restarted = then.clone();
        restarted.pid = 2;
        assert_eq!(standing(&call, &[restarted]), Standing::Same);
        assert_eq!(
            standing(&call, &[server(5173, "/work/shop", "shop")]),
            Standing::Same,
            "started from another directory of the project"
        );
        assert_eq!(
            standing(&call, &[server(3000, "/work/shop/web", "shop")]),
            Standing::Gone
        );
        assert_eq!(
            standing(&call, &[server(5173, "/work/shop/.agent/web", "shop · new-sidebar")]),
            Standing::Another {
                project: Some("shop · new-sidebar".to_string())
            },
            "another worktree of the same repository is not what the person was called about"
        );
        assert_eq!(
            standing(&call, &[server(5173, "/work/blog", "blog")]),
            Standing::Another {
                project: Some("blog".to_string())
            }
        );
    }

    #[test]
    fn elsewhere_the_calls_that_wait_are_shown_and_what_became_of_the_latest() {
        let calls = calls();
        let ask = |at: &str| calls.make(about(at, "Good?", None), &[], 1).unwrap().number;
        let numbers = || -> Vec<u32> {
            calls
                .for_elsewhere()
                .unwrap()
                .iter()
                .map(|kept| kept.call.number)
                .collect()
        };
        let (first, second, other) = (ask("5173/a"), ask("5173/b"), ask("3000"));
        assert_eq!(numbers(), [other, second, first]);

        for number in [first, second, other] {
            calls.answer(number, &answer(Verdict::Good, None), None).unwrap();
        }
        assert_eq!(numbers(), [other, second]);
    }

    #[test]
    fn elsewhere_every_question_without_a_page_is_shown_and_what_became_of_the_latest_few() {
        let calls = calls();
        let first = calls.make(need("0?"), &[], 1).unwrap().number;
        for at in 1..=LATEST_OVER + 1 {
            let number = calls.make(need(&format!("{at}?")), &[], 1).unwrap().number;
            calls.withdraw(number).unwrap();
        }
        let shown = calls.for_elsewhere().unwrap();
        assert_eq!(shown.len(), LATEST_OVER + 1);
        assert_eq!(shown.last().unwrap().call.number, first);
    }

    #[test]
    fn only_the_same_question_without_a_page_is_replaced_and_no_word_settles_one() {
        let calls = calls();
        let ask = |ask: Ask| calls.make(ask, &[], 1).unwrap().number;
        let (first, other) = (ask(need("Keep it?")), ask(need("Which name?")));
        let again = ask(need("Keep it?"));
        assert_eq!(state_of(&calls, first), CallState::Replaced { by: again });
        assert_eq!(state_of(&calls, other), CallState::Waiting);

        let page = ask(about("5173", "Good?", None));
        ask(Ask {
            wants: Wants::Nothing,
            ..about("5173", "It is served again.", None)
        });
        assert_eq!(state_of(&calls, page), CallState::Waiting);
    }

    #[test]
    fn a_window_already_takes_a_picture_with_words_or_a_completed_action() {
        let calls = calls();
        let window = Ask {
            window: Some("Player".into()),
            ..need("Where?")
        };
        let number = calls.make(window.clone(), &[], 1).unwrap().number;
        let picture = Some(&b"png"[..]);
        assert!(calls.answer(number, &answer(Verdict::Said, None), picture).is_err());
        assert!(calls.answer(number, &answer(Verdict::Good, None), picture).is_err());
        calls
            .answer(number, &answer(Verdict::Said, Some("Here")), picture)
            .unwrap();
        let hands = Ask {
            wants: Wants::Hands,
            ..window
        };
        let number = calls.make(hands, &[], 2).unwrap().number;
        calls.answer(number, &answer(Verdict::Good, None), picture).unwrap();
    }

    #[test]
    fn a_window_mark_is_in_pixels_of_the_picture_that_goes_with_it() {
        use yonda_protocol::call::{PictureMark, WindowPicture};
        let calls = calls();
        let make = |window| {
            calls
                .make(
                    Ask {
                        window,
                        ..need("Where?")
                    },
                    &[],
                    1,
                )
                .unwrap()
                .number
        };
        let mark = |x, y, width, height| Answer {
            window_picture: Some(WindowPicture {
                width: 1280,
                height: 720,
                mark: Some(PictureMark { x, y, width, height }),
            }),
            ..answer(Verdict::Said, Some("Here"))
        };
        let bytes = Some(&b"png"[..]);
        let edge = mark(1279, 719, 1, 1);
        assert!(calls.answer(make(None), &edge, bytes).is_err());
        let number = make(Some("Player".into()));
        assert!(calls.answer(number, &edge, None).is_err());
        for bad in [
            mark(0, 0, 0, 10),
            mark(0, 0, 1, 721),
            mark(1279, 0, 2, 1),
            mark(10, 10, u32::MAX, 1),
        ] {
            assert!(calls.answer(number, &bad, bytes).is_err());
        }
        calls.answer(number, &edge, bytes).unwrap();
    }

    mod pointing_back {
        use super::*;
        use yonda_protocol::call::{PictureMark, WindowPicture};

        // The host checks only the envelope. The viewer decodes the image.
        const STILL: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x10\0\0\0\x08...\0\0\0\0IEND\xaeB\x60\x82";
        const HERE: PictureMark = PictureMark {
            x: 15,
            y: 7,
            width: 1,
            height: 1,
        };
        const EARLIER: PictureMark = PictureMark {
            x: 7,
            y: 3,
            width: 2,
            height: 5,
        };

        fn who(session: &str) -> Option<Caller> {
            caller(
                |key| (key == "CODEX_THREAD_ID").then(|| session.to_string()),
                Some("Music"),
            )
        }

        fn again(number: u32, mark: PictureMark) -> Ask {
            Ask {
                caller: who("one"),
                on_picture: Some((number, mark)),
                ..need("Here?")
            }
        }

        fn correction(mark: PictureMark) -> Answer {
            Answer {
                window_picture: Some(WindowPicture {
                    width: 16,
                    height: 8,
                    mark: Some(mark),
                }),
                ..answer(Verdict::Said, Some("Here"))
            }
        }

        fn first(calls: &Calls, bytes: &[u8]) -> u32 {
            let window = Ask {
                window: Some("Player".into()),
                caller: who("one"),
                ..need("Where?")
            };
            let number = calls.make(window, &[], 2).unwrap().number;
            calls.answer(number, &correction(HERE), Some(bytes)).unwrap();
            number
        }

        #[test]
        fn the_two_people_point_on_one_picture_even_after_the_answer_was_taken() {
            let calls = calls();
            let original = first(&calls, STILL);
            calls.take(original).unwrap();
            let mut follow_up = again(original, EARLIER);
            follow_up.caller.as_mut().unwrap().task = Some("The drums".into());
            let second = calls.make(follow_up, &[], 4).unwrap();
            let reference = second.on_picture.unwrap();
            assert_eq!((reference.source, reference.mark), (original, EARLIER));
            assert_eq!(calls.picture(second.number, 5).unwrap(), STILL);
            assert!(calls.picture(original, 5).is_err());

            let changed = correction(PictureMark { x: 10, ..HERE });
            calls.answer(second.number, &changed, None).unwrap();
            assert!(calls.picture(second.number, 6).is_err());
            assert!(calls.store.read_picture(second.number).is_err());
            assert_eq!(calls.one(second.number).unwrap().unwrap().answer, Some(changed));

            let third = calls.make(again(second.number, HERE), &[], 7).unwrap();
            assert_eq!(third.on_picture.unwrap().source, original);
            assert_eq!(calls.picture(third.number, 8).unwrap(), STILL);
            calls
                .answer(third.number, &answer(Verdict::Said, Some("Yes")), None)
                .unwrap();
            assert_eq!(calls.one(original).unwrap().unwrap().answer, Some(correction(HERE)));
        }

        #[test]
        fn a_follow_up_has_one_coordinate_space_and_never_adds_a_picture() {
            let calls = calls();
            let original = first(&calls, STILL);
            let mut mixed = again(original, HERE);
            mixed.window = Some("Other".into());
            assert!(calls.make(mixed, &[], 3).is_err());
            let mut mixed = again(original, HERE);
            mixed.page = Some(page("5173").unwrap());
            assert!(calls.make(mixed, &[], 3).is_err());
            let outside = PictureMark {
                width: u32::MAX,
                ..HERE
            };
            assert!(calls.make(again(original, outside), &[], 3).is_err());
            let second = calls.make(again(original, HERE), &[], 3).unwrap().number;
            assert!(calls.answer(second, &correction(HERE), Some(STILL)).is_err());
            assert!(calls.answer(second, &correction(outside), None).is_err());
            let mut wrong = correction(HERE);
            wrong.window_picture.as_mut().unwrap().width += 1;
            assert!(calls.answer(second, &wrong, None).is_err());
            assert_eq!(calls.picture(second, 4).unwrap(), STILL);
            calls.withdraw(second).unwrap();
            assert!(calls.picture(second, 4).is_err());
        }

        #[test]
        fn no_picture_is_offered_outside_its_conversation_or_lifetime() {
            let calls = calls();
            let original = first(&calls, STILL);
            let mut other = again(original, HERE);
            for caller in [
                who("two"),
                None,
                Some(Caller {
                    agent: Some("Other".into()),
                    ..who("one").unwrap()
                }),
            ] {
                other.caller = caller;
                assert!(calls.make(other.clone(), &[], 3).is_err());
            }
            let second = calls.make(again(original, HERE), &[], 4).unwrap().number;
            let expired = KEPT_FOR + 3;
            assert!(calls.picture(second, expired).is_err());
            assert!(calls.make(again(original, HERE), &[], expired).is_err());
            assert_eq!(calls.kept().unwrap().len(), 2);
        }

        #[test]
        fn no_call_for_missing_truncated_or_resized_pictures() {
            let calls = calls();
            assert!(calls.make(again(42, HERE), &[], 2).is_err());
            let asked = calls
                .make(
                    Ask {
                        caller: who("one"),
                        ..need("When?")
                    },
                    &[],
                    2,
                )
                .unwrap();
            assert!(calls.make(again(asked.number, HERE), &[], 3).is_err());
            calls
                .answer(asked.number, &answer(Verdict::Said, Some("Now")), None)
                .unwrap();
            assert!(calls.make(again(asked.number, HERE), &[], 4).is_err());
            let mut resized = STILL.to_vec();
            resized[19] = 17;
            for bytes in [&STILL[..10], &STILL[..24], &resized] {
                let number = first(&calls, bytes);
                assert!(calls.make(again(number, HERE), &[], 4).is_err());
            }
            let number = first(&calls, STILL);
            let waiting = calls.make(again(number, HERE), &[], 4).unwrap();
            calls.store.remove(number).unwrap();
            assert!(calls.picture(waiting.number, 4).is_err());
        }

        #[test]
        fn the_same_words_at_different_places_ask_different_questions() {
            let calls = calls();
            let original = first(&calls, STILL);
            let one = calls.make(again(original, HERE), &[], 3).unwrap();
            let two = calls.make(again(original, EARLIER), &[], 4).unwrap();
            let three = calls.make(again(original, HERE), &[], 5).unwrap();
            assert_eq!(state_of(&calls, one.number), CallState::Replaced { by: three.number });
            assert_eq!(state_of(&calls, two.number), CallState::Waiting);
            assert_eq!(state_of(&calls, three.number), CallState::Waiting);
        }
    }

    #[test]
    fn an_answer_is_one_that_fits_the_question() {
        let calls = calls();
        let options = || vec!["Keep".to_string(), "Delete".to_string()];
        let number = calls
            .make(
                Ask {
                    options: options(),
                    ..need("The old data?")
                },
                &[],
                1,
            )
            .unwrap()
            .number;
        let chose = |chosen: &str| Answer {
            chosen: Some(chosen.to_string()),
            ..answer(Verdict::Said, None)
        };
        let refused = |answer: &Answer| calls.answer(number, answer, None).unwrap_err();
        assert!(refused(&chose("Burn")).contains("choices"));
        assert!(refused(&answer(Verdict::Good, None)).contains("in words"));
        let marked = Answer {
            missing: vec![1],
            ..answer(Verdict::Said, Some("where?"))
        };
        assert!(refused(&marked).contains("no place 1"));
        calls.answer(number, &chose("Keep"), None).unwrap();

        // What is done is done, with or without a page.
        let hands = Ask {
            wants: Wants::Hands,
            ..need("Plug in the phone")
        };
        let number = calls.make(hands.clone(), &[], 1).unwrap().number;
        calls.answer(number, &answer(Verdict::Good, None), None).unwrap();
        let number = calls.make(hands, &[], 1).unwrap().number;
        let cannot = Answer {
            cannot: true,
            ..answer(Verdict::Said, None)
        };
        calls.answer(number, &cannot, None).unwrap();
    }

    #[test]
    fn not_now_is_no_answer_and_the_call_comes_back() {
        let calls = calls();
        let number = calls.make(need("Which name?"), &[], 1).unwrap().number;
        assert_eq!(calls.put_off(number, 100, None), Ok(100 + AGAIN_AFTER));
        assert_eq!(state_of(&calls, number), CallState::Waiting);
        assert_eq!(calls.put_off(number, 100, Some(5)), Ok(105));
        assert_eq!(calls.one(number).unwrap().unwrap().later, Some(105));
        calls
            .answer(number, &answer(Verdict::Said, Some("Yonda")), None)
            .unwrap();
        assert!(calls.put_off(number, 100, None).is_err());
    }

    #[test]
    fn what_the_person_was_only_told_keeps_no_agent() {
        let calls = calls();
        let mine = Caller {
            session: Some("mine".to_string()),
            ..Caller::default()
        };
        let tell = || Ask {
            wants: Wants::Nothing,
            caller: Some(mine.clone()),
            ..need("The import runs until noon.")
        };
        let unheard = || unheard(&calls.kept().unwrap(), "mine");
        let seen = calls.make(tell(), &[], 100).unwrap().number;
        assert!(unheard().is_empty());
        let told = |session, now| has_just_told(&calls.kept().unwrap(), session, now);
        assert!(told("mine", 110) && !told("another", 110) && !told("mine", 100 + JUST_NOW));
        calls.answer(seen, &answer(Verdict::Good, None), None).unwrap();
        assert!(unheard().is_empty());

        // With what they wrote they may as well press the button that they have seen it.
        for verdict in [Verdict::Said, Verdict::Good] {
            let said = calls.make(tell(), &[], 200).unwrap().number;
            calls.answer(said, &answer(verdict, Some("Stop it.")), None).unwrap();
            assert_eq!(unheard(), [said]);
            calls.take(said).unwrap();
        }
    }
}
