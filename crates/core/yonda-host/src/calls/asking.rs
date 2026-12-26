//! What an agent says in a call: read from the way it writes it, and held to what a person
//! can take in at a glance.

use yonda_protocol::ListeningPort;
use yonda_protocol::call::{Call, Caller, Mark, Page, PictureMark, Version, Wants};

use super::{LONGEST_QUESTION, page};

/// The background to a question, in characters: a few lines.
pub const LONGEST_ABOUT: usize = 600;

/// An option or the name of a version is on a button.
pub const LONGEST_CHOICE: usize = 60;

/// Fewer are no choice, and more have to be studied.
pub const CHOICES: std::ops::RangeInclusive<usize> = 2..=4;

/// Places in a page to be walked through.
pub const MOST_MARKS: usize = 9;

/// Everything an agent may say in a call. Only the question is needed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ask {
    pub question: String,
    pub wants: Wants,
    pub about: Option<String>,
    pub options: Vec<String>,
    pub page: Option<Page>,
    pub marks: Vec<Mark>,
    pub versions: Vec<Version>,
    pub window: Option<String>,
    /// An answered call number and a point or box on its still.
    pub on_picture: Option<(u32, PictureMark)>,
    /// The project the agent works in.
    pub project: Option<String>,
    pub caller: Option<Caller>,
}

/// Reads `<css>` or `<css> | <note>`. A selector has no bar between spaces.
pub fn mark(text: &str) -> Result<Mark, String> {
    let (selector, note) = match text.split_once(" | ") {
        Some((selector, note)) => (selector, some(note)),
        None => (text, None),
    };
    Ok(Mark {
        selector: some(selector).ok_or("--at needs the CSS selector of an element")?,
        note,
    })
}

/// Reads `<name>=<page>`.
pub fn version(text: &str) -> Result<Version, String> {
    let (name, at) = text
        .split_once('=')
        .ok_or_else(|| format!("“{text}” is not a version: write it as \"<name>=<page>\""))?;
    Ok(Version {
        name: some(name).ok_or("a version needs a name, for the person to choose it by")?,
        page: page(at)?,
        project: None,
        served_from: None,
    })
}

impl Ask {
    /// The call that is made of it, still without a number. `servers` is what listens on this
    /// machine, as far as that is known.
    pub(super) fn into_call(self, servers: &[ListeningPort], now: u64) -> Result<Call, String> {
        let question = some(&self.question).ok_or("say in a sentence what you need of the person")?;
        if is_longer(&question, LONGEST_QUESTION) {
            return Err(format!(
                "the question is longer than {LONGEST_QUESTION} characters; ask one thing, and put what they have to know in --about"
            ));
        }
        let about = self.about.as_deref().and_then(some);
        if about.as_deref().is_some_and(|about| is_longer(about, LONGEST_ABOUT)) {
            return Err(format!(
                "--about is longer than {LONGEST_ABOUT} characters; leave the rest to the conversation"
            ));
        }
        let options: Vec<String> = self.options.iter().filter_map(|option| some(option)).collect();
        let names: Vec<String> = self.versions.iter().map(|version| version.name.clone()).collect();
        choices("--option", &options)?;
        choices("--version", &names)?;
        if !options.is_empty() && !names.is_empty() {
            return Err("--option and --version are both something to choose; use one of them".to_string());
        }
        if self.wants != Wants::Answer && !(options.is_empty() && names.is_empty()) {
            return Err("there is something to choose only where an answer is wanted, not with --do or --tell".into());
        }
        if !names.is_empty() && self.page.is_some() {
            return Err("--version names the pages; leave out the other page".to_string());
        }
        if self.marks.len() > MOST_MARKS {
            return Err(format!("more than {MOST_MARKS} places are too many to walk through"));
        }
        if self.on_picture.is_some()
            && (self.page.is_some() || !names.is_empty() || self.window.is_some() || !self.marks.is_empty())
        {
            return Err(
                "--on uses an existing window picture; leave out --window, --page, --version and CSS selectors".into(),
            );
        }
        if !self.marks.is_empty() && self.page.is_none() && names.is_empty() {
            return Err("--at marks an element of a page; say which with --page".to_string());
        }
        let long = |mark: &Mark| {
            let note = mark.note.as_deref();
            note.is_some_and(|note| is_longer(note, LONGEST_QUESTION))
        };
        if self.marks.iter().any(long) {
            return Err(format!("a note is longer than {LONGEST_QUESTION} characters"));
        }

        let served = |page: &mut Page| {
            let server = servers.iter().find(|server| server.port == page.port)?;
            page.connect_host.clone_from(&server.connect_host);
            Some(server)
        };
        let mut versions = self.versions;
        for version in &mut versions {
            let server = served(&mut version.page);
            version.project = server.and_then(|server| server.project.clone());
            version.served_from = server.and_then(|server| server.cwd.clone());
        }
        let (page, project, served_from) = match (versions.first(), self.page) {
            (Some(first), _) => (
                Some(first.page.clone()),
                first.project.clone(),
                first.served_from.clone(),
            ),
            (None, Some(mut page)) => {
                let server = served(&mut page);
                let project = server.and_then(|server| server.project.clone());
                (Some(page), project, server.and_then(|server| server.cwd.clone()))
            }
            (None, None) => (None, self.project, None),
        };
        Ok(Call {
            number: 0,
            at: now,
            question,
            wants: self.wants,
            about,
            options,
            page,
            marks: self.marks,
            versions,
            window: self.window.as_deref().and_then(some),
            on_picture: None,
            project,
            served_from,
            caller: self.caller,
        })
    }
}

fn choices(name: &str, all: &[String]) -> Result<(), String> {
    if !all.is_empty() && !CHOICES.contains(&all.len()) {
        return Err(format!(
            "give {name} {} to {} times, or not at all",
            CHOICES.start(),
            CHOICES.end()
        ));
    }
    if let Some(long) = all.iter().find(|one| is_longer(one, LONGEST_CHOICE)) {
        return Err(format!(
            "“{long}” is longer than {LONGEST_CHOICE} characters, and goes on a button"
        ));
    }
    match all.iter().enumerate().find(|(at, one)| all[..*at].contains(one)) {
        Some((_, twice)) => Err(format!("“{twice}” is there twice")),
        None => Ok(()),
    }
}

fn is_longer(text: &str, longest: usize) -> bool {
    text.chars().count() > longest
}

/// Without the space around it, if anything is left.
fn some(text: &str) -> Option<String> {
    Some(text.trim()).filter(|text| !text.is_empty()).map(String::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(question: &str) -> Ask {
        Ask {
            question: question.to_string(),
            ..Ask::default()
        }
    }

    fn texts(all: &[&str]) -> Vec<String> {
        all.iter().map(ToString::to_string).collect()
    }

    fn problem(ask: Ask) -> String {
        ask.into_call(&[], 1).unwrap_err()
    }

    #[test]
    fn a_sentence_is_enough_for_a_call() {
        let call = Ask {
            project: Some("shop".to_string()),
            ..ask(" Delete the old data, or keep it? ")
        }
        .into_call(&[], 9)
        .unwrap();
        assert_eq!(call.question, "Delete the old data, or keep it?");
        assert_eq!((call.page, call.wants, call.at), (None, Wants::Answer, 9));
        assert_eq!(call.project.as_deref(), Some("shop"));
        assert!(problem(ask(" ")).contains("sentence"));
    }

    #[test]
    fn it_is_held_to_what_is_taken_in_at_a_glance() {
        let about = |length| Ask {
            about: Some("字".repeat(length)),
            ..ask("Which?")
        };
        assert!(about(LONGEST_ABOUT).into_call(&[], 1).is_ok());
        assert!(problem(about(LONGEST_ABOUT + 1)).contains("--about"));
        assert!(problem(ask(&"字".repeat(LONGEST_QUESTION + 1))).contains("--about"));

        let options = |all: &[&str]| Ask {
            options: texts(all),
            ..ask("Which?")
        };
        assert!(options(&["Keep", "Delete"]).into_call(&[], 1).is_ok());
        for wrong in [&["Keep"][..], &["1", "2", "3", "4", "5"], &["Keep", "Keep"]] {
            assert!(options(wrong).into_call(&[], 1).is_err(), "{wrong:?}");
        }
        assert!(problem(options(&["Keep", &"x".repeat(LONGEST_CHOICE + 1)])).contains("button"));
    }

    #[test]
    fn what_does_not_go_together_is_refused_with_a_reason() {
        let two = || vec![version("A=5173").unwrap(), version("B=5174").unwrap()];
        let marked = Ask {
            marks: vec![mark("#buy").unwrap()],
            ..ask("Crowded?")
        };
        assert!(problem(marked.clone()).contains("--page"));
        assert!(
            Ask {
                versions: two(),
                ..marked
            }
            .into_call(&[], 1)
            .is_ok()
        );
        for (wrong, says) in [
            (
                Ask {
                    versions: two(),
                    options: texts(&["Keep", "Delete"]),
                    ..ask("Which?")
                },
                "one of them",
            ),
            (
                Ask {
                    versions: two(),
                    page: page("5173").ok(),
                    ..ask("Which?")
                },
                "leave out",
            ),
            (
                Ask {
                    wants: Wants::Nothing,
                    options: texts(&["Keep", "Delete"]),
                    ..ask("Done.")
                },
                "--tell",
            ),
        ] {
            let problem = problem(wrong);
            assert!(problem.contains(says), "{problem}");
        }
    }

    #[test]
    fn a_mark_and_a_version_are_read_the_way_they_are_written() {
        let read = |text| mark(text).map(|mark| (mark.selector, mark.note));
        assert_eq!(read("#buy"), Ok(("#buy".to_string(), None)));
        assert_eq!(
            read("a[lang|=en] > b | Two lines | crowded? "),
            Ok(("a[lang|=en] > b".to_string(), Some("Two lines | crowded?".to_string())))
        );
        assert!(read(" | only a note").is_err() && read("").is_err());

        let named = version("Wide = http://localhost:5173/a?b=1").unwrap();
        assert_eq!((named.name.as_str(), named.page.path.as_str()), ("Wide", "/a?b=1"));
        for wrong in ["5173", "=5173", "A=nowhere"] {
            assert!(version(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn each_version_knows_whose_page_it_is() {
        let server = |port, project: &str| ListeningPort {
            port,
            connect_host: "::1".to_string(),
            pid: 1,
            process: "node".to_string(),
            cwd: Some(format!("/{project}")),
            project: Some(project.to_string()),
            worktree: false,
            started: None,
            agent: None,
        };
        let call = Ask {
            versions: vec![version("A=5173/x").unwrap(), version("B=5174/x").unwrap()],
            ..ask("Which?")
        }
        .into_call(&[server(5173, "shop"), server(5174, "shop · wide")], 1)
        .unwrap();
        // The first stands for all where versions are not known.
        assert_eq!(call.page.as_ref(), Some(&call.versions[0].page));
        assert_eq!(call.project.as_deref(), Some("shop"));
        assert_eq!(call.versions[1].project.as_deref(), Some("shop · wide"));
        assert_eq!(call.versions[1].page.connect_host, "::1");
    }
}
