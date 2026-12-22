//! Calling a person: an agent on this machine has something to try and a question about it.
//! Decided here: what makes a call worth making, when one stops waiting, what its answer
//! counts for, and whether the page it is about is still the one being served.
//!
//! A call does not need a host program to be running, nor the person to be there. It is
//! kept, by the platform's [`CallStore`], until the person answers and the agent has read it.

use std::io;

use yonda_protocol::ListeningPort;
use yonda_protocol::call::{Answer, Call, Closed, Kept, Page, Verdict};

/// How long a call is kept after it was made, in seconds: a week, whatever came of it.
pub const KEPT_FOR: u64 = 7 * 24 * 60 * 60;

/// A question longer than this, in characters, is not read at a glance.
pub const LONGEST_QUESTION: usize = 280;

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
    fn close(&self, number: u32, closed: &Closed) -> io::Result<()>;
    /// Notes that an agent has been given the answer.
    fn take(&self, number: u32) -> io::Result<()>;
    fn remove(&self, number: u32) -> io::Result<()>;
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

/// The calls kept on this machine.
pub struct Calls {
    store: Box<dyn CallStore>,
}

impl Calls {
    pub fn new(store: impl CallStore + 'static) -> Self {
        Calls { store: Box::new(store) }
    }

    /// Makes a call. `server` is what listens at the page's port, if that is known, and `now`
    /// is in seconds since 1970. A call still waiting about the same page gives way to it.
    pub fn make(
        &self,
        mut page: Page,
        question: &str,
        server: Option<&ListeningPort>,
        now: u64,
    ) -> Result<Call, String> {
        let question = question.trim();
        if question.is_empty() {
            return Err("ask something the person can answer by trying the page".to_string());
        }
        if question.chars().count() > LONGEST_QUESTION {
            return Err(format!(
                "the question is longer than {LONGEST_QUESTION} characters; ask one thing, and leave the rest to the conversation"
            ));
        }
        if let Some(server) = server {
            page.connect_host.clone_from(&server.connect_host);
        }
        let mut call = Call {
            number: 0,
            at: now,
            question: question.to_string(),
            page,
            project: server.and_then(|server| server.project.clone()),
            served_from: server.and_then(|server| server.cwd.clone()),
        };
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
            } else if state(&kept) == CallState::Waiting && same_page(&kept.call.page, &call.page) {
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

    pub fn one(&self, number: u32) -> io::Result<Option<Kept>> {
        self.store.read(number)
    }

    /// Keeps the person's answer. The first answer to a call that waits is the answer.
    pub fn answer(&self, number: u32, answer: &Answer, picture: Option<&[u8]>) -> Result<(), String> {
        let said = answer.words.as_deref().is_some_and(|words| !words.trim().is_empty());
        if answer.verdict == Verdict::Said && !said && answer.pointed.is_none() {
            return Err("there is nothing in this answer".to_string());
        }
        self.waiting(number)?;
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

    /// Notes that an agent has been given the answer.
    pub fn take(&self, number: u32) -> io::Result<()> {
        self.store.take(number)
    }

    fn waiting(&self, number: u32) -> Result<(), String> {
        let kept = self.one(number).map_err(|error| error.to_string())?;
        match kept.as_ref().map(state) {
            Some(CallState::Waiting) => Ok(()),
            Some(CallState::Answered | CallState::Taken) => Err(format!("call {number} has been answered")),
            Some(CallState::Withdrawn) => Err(format!("call {number} was withdrawn")),
            Some(CallState::Replaced { by }) => Err(format!("call {number} was replaced by call {by}")),
            None => Err(format!("there is no call {number}")),
        }
    }
}

fn same_page(a: &Page, b: &Page) -> bool {
    a.port == b.port && a.path == b.path
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    use super::*;

    #[derive(Default)]
    struct Memory(Mutex<BTreeMap<u32, Kept>>);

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
            };
            all.insert(call.number, kept);
            Ok(true)
        }
        fn answer(&self, number: u32, answer: &Answer, _: Option<&[u8]>) -> io::Result<bool> {
            self.0.lock().unwrap().get_mut(&number).unwrap().answer = Some(answer.clone());
            Ok(true)
        }
        fn close(&self, number: u32, closed: &Closed) -> io::Result<()> {
            self.0.lock().unwrap().get_mut(&number).unwrap().closed = Some(*closed);
            Ok(())
        }
        fn take(&self, number: u32) -> io::Result<()> {
            self.0.lock().unwrap().get_mut(&number).unwrap().taken = true;
            Ok(())
        }
        fn remove(&self, number: u32) -> io::Result<()> {
            self.0.lock().unwrap().remove(&number);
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
            seen: None,
            pointed: None,
            picture: None,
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
        assert!(calls.make(page("5173").unwrap(), "  ", None, 1).is_err());
        let long = "？".repeat(LONGEST_QUESTION + 1);
        assert!(calls.make(page("5173").unwrap(), &long, None, 1).is_err());
        assert!(calls.kept().unwrap().is_empty());
        assert!(calls.make(page("5173").unwrap(), &long[..3], None, 1).is_ok());
    }

    #[test]
    fn a_call_knows_whose_page_it_is_about() {
        let from = server(5173, "/work/shop/web", "shop");
        let call = calls()
            .make(page("5173").unwrap(), " Quick enough? ", Some(&from), 9)
            .unwrap();

        assert_eq!((call.number, call.at, call.question.as_str()), (1, 9, "Quick enough?"));
        assert_eq!(call.page.connect_host, "::1");
        assert_eq!(call.project.as_deref(), Some("shop"));
        assert_eq!(call.served_from.as_deref(), Some("/work/shop/web"));
    }

    #[test]
    fn asking_about_the_same_page_again_replaces_the_question() {
        let calls = calls();
        let ask = |text: &str| calls.make(page(text).unwrap(), "Better?", None, 10).unwrap().number;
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
        let number = calls.make(page("5173").unwrap(), "Good?", None, 10).unwrap().number;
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
        let number = calls.make(page("5173").unwrap(), "Good?", None, 10).unwrap().number;
        calls.withdraw(number).unwrap();
        let refused = calls.answer(number, &answer(Verdict::Good, None), None).unwrap_err();
        assert!(refused.contains("withdrawn"), "{refused}");
        assert!(calls.answer(99, &answer(Verdict::Good, None), None).is_err());
    }

    #[test]
    fn an_answer_given_while_the_call_was_being_closed_still_counts() {
        let kept = Kept {
            call: calls().make(page("5173").unwrap(), "Good?", None, 10).unwrap(),
            answer: Some(answer(Verdict::Good, None)),
            closed: Some(Closed::Replaced { by: 2 }),
            taken: false,
        };
        assert_eq!(state(&kept), CallState::Answered);
    }

    #[test]
    fn calls_are_let_go_after_a_week() {
        let calls = calls();
        let old = calls.make(page("5173").unwrap(), "Good?", None, 10).unwrap().number;
        let recent = calls
            .make(page("3000").unwrap(), "Good?", None, KEPT_FOR)
            .unwrap()
            .number;
        let new = calls
            .make(page("4000").unwrap(), "Good?", None, KEPT_FOR + 11)
            .unwrap()
            .number;

        assert_eq!(calls.one(old).unwrap(), None);
        assert!(calls.one(recent).unwrap().is_some() && calls.one(new).unwrap().is_some());
    }

    #[test]
    fn a_page_is_the_same_while_the_same_project_serves_it() {
        let then = server(5173, "/work/shop/web", "shop");
        let call = calls().make(page("5173").unwrap(), "Good?", Some(&then), 1).unwrap();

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
}
