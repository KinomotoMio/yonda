//! `yonda doctor`: what is wrong with Yonda here, and what to do about it. All of it is found
//! out in the platform's adapter; this puts it on the screen.

pub const HELP: &str = "\
yonda doctor — say what does not work here, and what to do about it.

  yonda doctor [--json]         This machine, as seen from this shell
  yonda doctor <host> [--json]  Whether <host> can be reached as the app does it, without a
                                question, and what the yonda there says of that machine
      --remote-yonda <path>     Where yonda lives on the host, if not on its PATH
      --ssh-arg <arg>           Extra argument for ssh (repeatable)

It only looks. It changes nothing, asks macOS for nothing and opens nothing. What macOS allows
the app is known only while Yonda is open.

  problem   Something is wrong. What to do follows
  unknown   It could not be checked from here, so it may be wrong
  note      Worth knowing, and not wrong
  ok        It was checked, and is fine

An agent may have another PATH than your terminal, or run in a sandbox. What holds for the
agent is found out by running this from the agent.

For an agent: a report is not permission to change anything. Tell the person the first step
in their language, then run this again. With --json each step says whether only the `person`
can take it or `anyone`. There, `check`, `state` and `fact` stay as they are from version to
version; the sentences may change.

Exit status
  0  nothing is wrong, and everything was checked
  1  something is wrong
  2  the command was not used as it says here
  3  nothing wrong was found, but something could not be checked";

#[cfg(unix)]
mod unix {
    use std::fmt::Write;

    use yonda_protocol::call::encode;
    use yonda_protocol::doctor::{Finding, Outcome, Report, State};
    use yonda_unix::{doctor, limited, signals, system};

    use crate::support::{say, warn};

    pub fn run(host: Option<&str>, ssh_args: &[String], remote_yonda: Option<&str>, json: bool) -> ! {
        let (report, ssh_said) = match host {
            Some(host) => {
                signals::on_termination_or_hangup(|signal| limited::exit(128 + signal));
                doctor::there(host, ssh_args, remote_yonda)
            }
            None => (doctor::here(), None),
        };
        if let Some(said) = ssh_said {
            warn(&format!("ssh said (may hold names): {said}"));
        }
        if json {
            say(&encode(&report));
        } else {
            let mut text = told(&report);
            if host.is_none() && !system::is_over_ssh() {
                text.push_str(
                    "\n\nChecked from this shell. An agent may have another PATH or a sandbox: have it run yonda doctor \
                     itself.",
                );
            }
            say(&text);
        }
        std::process::exit(status(&report))
    }

    /// The exit statuses in [`HELP`](super::HELP).
    fn status(report: &Report) -> i32 {
        match report.result {
            Outcome::Ok => 0,
            Outcome::Problem => 1,
            Outcome::Unchecked | Outcome::Unknown => 3,
        }
    }

    fn told(report: &Report) -> String {
        let word = in_a_word(report);
        let found = rows(&report.findings);
        match &report.there {
            Some(there) => format!("{word}\n\nWay there\n{found}\n\nThere\n{}", rows(&there.findings)),
            None => format!("{word}\n\n{found}"),
        }
    }

    fn in_a_word(report: &Report) -> String {
        match (report.count(State::Problem), report.count(State::Unknown)) {
            (0, 0) => "Nothing is wrong.".to_string(),
            (0, 1) => "Nothing wrong was found, but one thing could not be checked.".to_string(),
            (0, unknown) => format!("Nothing wrong was found, but {unknown} things could not be checked."),
            (1, _) => "One thing is wrong.".to_string(),
            (problems, _) => format!("{problems} things are wrong."),
        }
    }

    /// What needs doing first. What only follows from another finding is told with that one.
    fn rows(findings: &[Finding]) -> String {
        // The other machine may name checks as it likes.
        let width = findings
            .iter()
            .map(|finding| finding.check.len())
            .max()
            .unwrap_or(0)
            .min(24);
        let mut text = String::new();
        for (state, word) in [
            (State::Problem, "problem"),
            (State::Unknown, "unknown"),
            (State::Note, "note"),
            (State::Ok, "ok"),
        ] {
            let is_told = |finding: &&Finding| finding.state == state && finding.because_of.is_none();
            for finding in findings.iter().filter(is_told) {
                let _ = writeln!(text, "  {word:<7}  {:<width$}  {}", finding.check, finding.says);
                let mut under = |line: String| {
                    let _ = writeln!(text, "  {:<7}  {:<width$}  {line}", "", "");
                };
                if let Some(what) = &finding.r#do {
                    under(format!("Do: {what}"));
                }
                let follow: Vec<_> = findings
                    .iter()
                    .filter(|other| other.because_of.as_ref() == Some(&finding.check))
                    .map(|other| other.check.as_str())
                    .collect();
                if !follow.is_empty() {
                    under(format!("Not known until then: {}.", follow.join(", ")));
                }
            }
        }
        text.trim_end().to_string()
    }

    #[cfg(test)]
    mod tests {
        use yonda_protocol::doctor::By;

        use super::*;

        fn of(findings: Vec<Finding>) -> Report {
            Report::new("0.1.0", findings, None)
        }

        #[test]
        fn what_needs_doing_comes_first() {
            let report = of(vec![
                Finding::new("app", State::Ok, "open", "Yonda is open."),
                Finding::new("sharing", State::Note, "off", "Not shared."),
                Finding::new("accessibility", State::Problem, "not_allowed", "It may not click.")
                    .to_do(By::Person, "Switch it on."),
            ]);
            assert_eq!(
                told(&report),
                "One thing is wrong.\n\n\
                 \x20 problem  accessibility  It may not click.\n\
                 \x20                         Do: Switch it on.\n\
                 \x20 note     sharing        Not shared.\n\
                 \x20 ok       app            Yonda is open."
            );
            assert_eq!(status(&report), 1);
        }

        #[test]
        fn a_closed_app_is_one_thing_that_could_not_be_checked() {
            let mut follows = Finding::new("sharing", State::Unknown, "not_said", "Not said.");
            follows.because_of = Some("app".to_string());
            let closed = Finding::new("app", State::Unknown, "closed", "It is not open.").to_do(By::Person, "Open it.");
            let report = of(vec![closed, follows]);
            assert_eq!(
                told(&report),
                "Nothing wrong was found, but one thing could not be checked.\n\n\
                 \x20 unknown  app      It is not open.\n\
                 \x20                   Do: Open it.\n\
                 \x20                   Not known until then: sharing."
            );
            assert_eq!(status(&report), 3);
        }

        #[test]
        fn what_was_found_there_is_told_apart_from_the_way() {
            let there = of(vec![
                Finding::new("calls", State::Problem, "cannot_save", "No.").to_do(By::Person, "Look."),
            ]);
            let way = Finding::new("connection", State::Ok, "reached", "It gets there.");
            let report = Report::new("0.1.0", vec![way], Some(there));
            assert_eq!(
                told(&report),
                "One thing is wrong.\n\n\
                 Way there\n\
                 \x20 ok       connection  It gets there.\n\n\
                 There\n\
                 \x20 problem  calls  No.\n\
                 \x20                 Do: Look."
            );
            assert_eq!(status(&report), 1);
        }

        #[test]
        fn the_first_line_and_the_status_say_the_same() {
            let with = |states: &[State]| {
                let found = states.iter().map(|&state| Finding::new("x", state, "f", "s"));
                let report = of(found.collect());
                (in_a_word(&report), status(&report))
            };
            use State::{Note, Ok, Problem, Unknown};
            assert_eq!(with(&[Ok, Note]), ("Nothing is wrong.".to_string(), 0));
            assert_eq!(
                with(&[Problem, Problem, Unknown]),
                ("2 things are wrong.".to_string(), 1)
            );
            let (text, status) = with(&[Unknown, Unknown]);
            assert_eq!(text, "Nothing wrong was found, but 2 things could not be checked.");
            assert_eq!(status, 3);
        }
    }
}

#[cfg(unix)]
pub use unix::run;

#[cfg(not(unix))]
pub fn run(_: Option<&str>, _: &[String], _: Option<&str>, _: bool) -> ! {
    crate::support::fail("`yonda doctor` is not available on this platform yet", 1)
}
