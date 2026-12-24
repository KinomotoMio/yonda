//! Passing on that an agent stopped, or waits where it was asked, to a person who is not
//! looking there. Decided here: what replaces a notice, when one is over, which agents nobody
//! wants to hear of, and whether the person sees it for themselves.
//!
//! The agent's own prompts stay as they are. Nothing here answers one, and nothing is lost if
//! a notice is.

use std::io;
use std::time::Duration;

use yonda_protocol::notice::{AgentApp, Notice, NoticeAbout, Posted};

use crate::calls::AGENTS;

/// How long a notice stands, in seconds. In the morning, what stopped in the evening is news.
const STANDS_FOR: u64 = 12 * 60 * 60;

/// An agent may announce one question by more than one of its hooks, seconds apart.
const SAME_WITHIN: u64 = 60;

/// An agent may use several tools at once, and one that waits for nobody ends while another waits
/// for the person. What ends so many seconds later was begun after that wait.
const AT_ONCE: u64 = 10;

/// The words are cut to so many characters. A notification shows fewer, a list may show them all.
const LONGEST_WORDS: usize = 1000;

/// Where notices are kept on this machine: at most one for each conversation.
///
/// Seam (platform): implemented once for each kind of system. Several programs use the same
/// place at once, so each of these happens whole or not at all.
pub trait NoticeStore: Send + Sync {
    /// Those that can be understood, in any order.
    fn all(&self) -> io::Result<Vec<Posted>>;
    fn of(&self, session: &str) -> io::Result<Option<Posted>>;
    /// Takes the place of the one its conversation has.
    fn put(&self, posted: &Posted) -> io::Result<()>;
    fn remove(&self, session: &str) -> io::Result<()>;
}

/// What is to be told of an agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct News {
    /// The conversation, by the name the agent gives it.
    pub session: String,
    pub about: NoticeAbout,
    pub words: Option<String>,
    pub options: Vec<String>,
    pub project: Option<String>,
    pub agent: Option<String>,
    pub app: Option<AgentApp>,
    /// The agent that waits, if that is one the conversation has at work for it.
    pub helper: Option<String>,
    /// The tool it waits with.
    pub tool: Option<String>,
}

impl News {
    /// `now` is since 1970.
    fn posted(self, now: Duration, held: bool) -> Posted {
        let notice = Notice {
            id: format!("{}-{}", self.session, now.as_millis()),
            session: self.session,
            at: now.as_secs(),
            about: self.about,
            words: self.words.as_deref().and_then(plain),
            options: self.options.iter().filter_map(|option| plain(option)).collect(),
            project: self.project,
            agent: self.agent,
            app: self.app,
        };
        Posted {
            notice,
            held,
            helper: self.helper,
            tool: self.tool,
        }
    }
}

/// The notices kept on this machine.
pub struct Notices {
    store: Box<dyn NoticeStore>,
}

impl Notices {
    pub fn new(store: impl NoticeStore + 'static) -> Self {
        Notices { store: Box::new(store) }
    }

    /// Tells it, in place of what was told of the same conversation. `now` is since 1970.
    pub fn post(&self, news: News, now: Duration) -> io::Result<()> {
        let posted = news.posted(now, false);
        match self.store.of(&posted.notice.session)? {
            Some(before) if !before.held && is_same(&before.notice, &posted.notice) => Ok(()),
            _ => self.store.put(&posted),
        }
    }

    /// The agent stopped again, after it was told to go on. It has little to say then: what it
    /// said before, if that was held, is the news.
    pub fn post_again(&self, mut news: News, now: Duration) -> io::Result<()> {
        if let Some(before) = self.store.of(&news.session)?
            && before.held
        {
            news.words = before.notice.words.or(news.words);
        }
        self.post(news, now)
    }

    /// Keeps it until the agent stops again, since it is about to be told to go on.
    pub fn hold(&self, news: News, now: Duration) -> io::Result<()> {
        self.store.put(&news.posted(now, true))
    }

    /// The conversation goes on, or the person hears of it in another way.
    pub fn take_back(&self, session: &str) -> io::Result<()> {
        self.store.remove(session)
    }

    /// The agent waits for others it has at work. What it waited with itself is over, and one of
    /// those may still wait for the person.
    pub fn take_back_own(&self, session: &str) -> io::Result<()> {
        match self.store.of(session)? {
            Some(before) if before.helper.is_none() => self.store.remove(session),
            _ => Ok(()),
        }
    }

    /// The agent, or the `helper` it has at work, has used `tool`: whoever waited goes on. `now`
    /// is since 1970.
    pub fn used(&self, session: &str, helper: Option<&str>, tool: Option<&str>, now: Duration) -> io::Result<()> {
        let Some(before) = self.store.of(session)? else {
            return Ok(());
        };
        // One that is held goes on because it was told to, and that is not news.
        if before.held || before.helper.as_deref() != helper {
            return Ok(());
        }
        let is_another = before.tool.is_some() && before.tool.as_deref() != tool;
        if is_another && now.as_secs().saturating_sub(before.notice.at) < AT_ONCE {
            return Ok(());
        }
        self.store.remove(session)
    }

    /// Those that stand, the latest first. `now` is in seconds since 1970. The others are not
    /// kept any longer: they hold what an agent said.
    pub fn standing(&self, now: u64) -> io::Result<Vec<Notice>> {
        let (over, all): (Vec<_>, Vec<_>) = self
            .store
            .all()?
            .into_iter()
            .partition(|posted| is_over(&posted.notice, now));
        for old in over {
            let _ = self.store.remove(&old.notice.session);
        }
        let all = all.into_iter().filter(|posted| !posted.held);
        let mut standing: Vec<Notice> = all.map(|posted| posted.notice).collect();
        standing.sort_by(|a, b| (b.at, &b.id).cmp(&(a.at, &a.id)));
        Ok(standing)
    }
}

fn is_over(notice: &Notice, now: u64) -> bool {
    notice.at.saturating_add(STANDS_FOR) < now
}

/// Whether an agent asks what it is asking already. It may well stop twice with the same words.
fn is_same(before: &Notice, now: &Notice) -> bool {
    now.about != NoticeAbout::Stopped
        && (before.about, &before.words, &before.options) == (now.about, &now.words, &now.options)
        && now.at.saturating_sub(before.at) < SAME_WITHIN
}

/// The words without what only marks them up, and not longer than they need to be.
fn plain(text: &str) -> Option<String> {
    let text = text.replace("**", "").replace('`', "");
    let lines: Vec<&str> = text
        .lines()
        .map(|line| line.trim_end().trim_start_matches('#').trim_start())
        .collect();
    let text = lines.join("\n");
    let text = text.trim();
    match text.char_indices().nth(LONGEST_WORDS) {
        _ if text.is_empty() => None,
        None => Some(text.to_string()),
        Some((end, _)) => Some(format!("{}…", text[..end].trim_end())),
    }
}

/// Whether nobody waits for this agent in its conversation: another agent started it, by one of
/// its commands, or it was started to run by itself. `variable` is what its hook was given.
pub fn is_unattended(variable: impl Fn(&str) -> Option<String>, session: &str) -> bool {
    let is_of_another = |(name, _): &(&str, &str)| {
        let named = variable(name);
        named.is_some_and(|named| !named.is_empty() && named != session)
    };
    // Claude Code says so of a session without a person at it. Where it says nothing, there may
    // be one.
    let is_headless = variable("CLAUDE_CODE_SESSION_ATTENDED").as_deref() == Some("0");
    is_headless || AGENTS.iter().any(is_of_another)
}

/// Whether the person sees for themselves what the notice tells: they are at the screen here, and
/// the application the agent runs in is in front. `in_front` is what the system knows it by, for a
/// window of another machine as for one here.
pub fn is_seen(notice: &Notice, in_front: Option<&str>, is_at_the_screen: bool) -> bool {
    let of = notice.app.as_ref().and_then(|app| app.bundle.as_deref());
    is_at_the_screen && of.is_some() && of == in_front
}

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    use super::*;

    #[derive(Default)]
    pub(crate) struct Memory(Mutex<BTreeMap<String, Posted>>);

    impl NoticeStore for Memory {
        fn all(&self) -> io::Result<Vec<Posted>> {
            Ok(self.0.lock().unwrap().values().cloned().collect())
        }
        fn of(&self, session: &str) -> io::Result<Option<Posted>> {
            Ok(self.0.lock().unwrap().get(session).cloned())
        }
        fn put(&self, posted: &Posted) -> io::Result<()> {
            let mut all = self.0.lock().unwrap();
            all.insert(posted.notice.session.clone(), posted.clone());
            Ok(())
        }
        fn remove(&self, session: &str) -> io::Result<()> {
            self.0.lock().unwrap().remove(session);
            Ok(())
        }
    }

    pub(crate) fn news(session: &str, about: NoticeAbout, words: &str) -> News {
        News {
            session: session.to_string(),
            about,
            words: Some(words.to_string()),
            options: Vec::new(),
            project: Some("shop".to_string()),
            agent: None,
            app: None,
            helper: None,
            tool: None,
        }
    }

    fn at(seconds: u64) -> Duration {
        Duration::from_secs(seconds)
    }

    fn told(notices: &Notices, now: u64) -> Vec<String> {
        let standing = notices.standing(now).unwrap();
        standing.into_iter().map(|notice| notice.words.unwrap()).collect()
    }

    #[test]
    fn a_conversation_has_one_notice_until_it_goes_on_or_half_a_day_is_over() {
        let notices = Notices::new(Memory::default());
        notices.post(news("a", NoticeAbout::Stopped, "one"), at(10)).unwrap();
        notices.post(news("b", NoticeAbout::Stopped, "two"), at(20)).unwrap();
        let first = notices.standing(20).unwrap()[1].id.clone();
        notices.post(news("a", NoticeAbout::Asks, "three"), at(30)).unwrap();
        assert_eq!(told(&notices, 30), ["three", "two"]);
        assert_ne!(notices.standing(30).unwrap()[0].id, first);

        notices.take_back("a").unwrap();
        assert_eq!(told(&notices, 30), ["two"]);
        assert!(told(&notices, 21 + STANDS_FOR).is_empty());
        assert!(notices.store.all().unwrap().is_empty(), "nor is it kept");
    }

    #[test]
    fn a_reminder_does_not_cost_the_person_the_agents_last_words() {
        let notices = Notices::new(Memory::default());
        notices
            .hold(news("a", NoticeAbout::Stopped, "It is fixed."), at(1))
            .unwrap();
        assert!(told(&notices, 1).is_empty());
        notices
            .post_again(news("a", NoticeAbout::Stopped, "Nothing needed."), at(9))
            .unwrap();
        assert_eq!(told(&notices, 9), ["It is fixed."]);
        notices
            .post(news("a", NoticeAbout::Stopped, "And tested."), at(20))
            .unwrap();
        assert_eq!(told(&notices, 20), ["And tested."]);

        // Nobody waited for the reminder to be followed, and it was given other work.
        notices
            .hold(news("a", NoticeAbout::Stopped, "Long ago."), at(21))
            .unwrap();
        notices
            .post(news("a", NoticeAbout::Stopped, "Deployed."), at(25))
            .unwrap();
        assert_eq!(told(&notices, 25), ["Deployed."]);

        // It went on to ask something instead.
        notices
            .hold(news("a", NoticeAbout::Stopped, "Fixed too."), at(30))
            .unwrap();
        notices
            .post(news("a", NoticeAbout::Asks, "Which one?"), at(31))
            .unwrap();
        assert_eq!(told(&notices, 31), ["Which one?"]);
    }

    #[test]
    fn a_wait_is_over_once_whoever_waited_goes_on() {
        let notices = Notices::new(Memory::default());
        let waits = |helper: Option<&str>| {
            let news = News {
                helper: helper.map(String::from),
                tool: Some("Bash".to_string()),
                ..news("a", NoticeAbout::Permission, "Bash")
            };
            notices.post(news, at(100)).unwrap();
        };
        let stands_after = |helper, tool, now| {
            notices.used("a", helper, Some(tool), at(now)).unwrap();
            !told(&notices, now).is_empty()
        };
        waits(None);
        assert!(stands_after(None, "Read", 101), "used beside it");
        assert!(stands_after(Some("h"), "Bash", 200), "by another");
        assert!(!stands_after(None, "Bash", 101));
        waits(None);
        assert!(
            !stands_after(None, "Read", 100 + AT_ONCE),
            "refused, it did something else"
        );

        waits(Some("h"));
        notices.take_back_own("a").unwrap();
        assert!(stands_after(None, "Bash", 200), "the one it works for is not it");
        assert!(!stands_after(Some("h"), "Bash", 101));
        waits(None);
        notices.take_back_own("a").unwrap();
        assert!(told(&notices, 100).is_empty());

        // Woken without a word of the person, or told to go on by the hook.
        notices.post(news("a", NoticeAbout::Stopped, "Done."), at(100)).unwrap();
        assert!(!stands_after(None, "Bash", 101));
        notices.hold(news("a", NoticeAbout::Stopped, "Done."), at(100)).unwrap();
        notices.used("a", None, Some("Bash"), at(200)).unwrap();
        notices
            .post_again(news("a", NoticeAbout::Stopped, "Nothing."), at(201))
            .unwrap();
        assert_eq!(told(&notices, 201), ["Done."]);
    }

    #[test]
    fn one_question_told_by_two_hooks_is_one_notice() {
        let notices = Notices::new(Memory::default());
        let ask = |now| {
            notices
                .post(news("a", NoticeAbout::Asks, "Which one?"), at(now))
                .unwrap()
        };
        let id = || notices.standing(100).unwrap()[0].id.clone();
        ask(10);
        let first = id();
        ask(12);
        assert_eq!(id(), first);
        ask(12 + SAME_WITHIN);
        assert_ne!(id(), first);
    }

    #[test]
    fn words_are_told_without_their_markup_and_at_a_length_that_can_be_read() {
        assert_eq!(
            plain("## Done\n\n**All** of `make check` passes.\n").as_deref(),
            Some("Done\n\nAll of make check passes.")
        );
        assert_eq!(plain(" ** \n"), None);
        let long = plain(&"字".repeat(LONGEST_WORDS + 5)).unwrap();
        assert_eq!(long.chars().count(), LONGEST_WORDS + 1);
    }

    #[test]
    fn an_agent_another_one_started_is_that_ones_business() {
        let given = |all: &'static [(&str, &str)]| {
            move |name: &str| all.iter().find(|one| one.0 == name).map(|one| one.1.to_string())
        };
        assert!(!is_unattended(given(&[]), "a"));
        assert!(!is_unattended(given(&[("CLAUDE_CODE_SESSION_ID", "a")]), "a"));
        assert!(!is_unattended(
            given(&[("CODEX_THREAD_ID", ""), ("CLAUDE_CODE_SESSION_ATTENDED", "1")]),
            "a"
        ));
        // Codex, with the variables of the Claude Code that runs it.
        assert!(is_unattended(given(&[("CLAUDE_CODE_SESSION_ID", "b")]), "a"));
        assert!(is_unattended(
            given(&[("CLAUDE_CODE_SESSION_ID", "a"), ("CLAUDE_CODE_SESSION_ATTENDED", "0")]),
            "a"
        ));
    }

    #[test]
    fn it_is_seen_by_somebody_who_is_there_with_its_window_in_front() {
        let mut notice = news("a", NoticeAbout::Stopped, "Done.").posted(at(1), false).notice;
        assert!(!is_seen(&notice, None, true), "where it runs is not known");
        notice.app = Some(AgentApp {
            name: "Terminal".to_string(),
            bundle: Some("com.apple.Terminal".to_string()),
            pid: Some(1),
        });
        assert!(is_seen(&notice, Some("com.apple.Terminal"), true));
        assert!(!is_seen(&notice, Some("com.apple.Terminal"), false));
        assert!(!is_seen(&notice, Some("com.apple.Safari"), true) && !is_seen(&notice, None, true));
    }
}
