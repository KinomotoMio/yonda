//! Asking the other machine: whether `ssh` gets there, finds a `yonda`, and what that says of
//! itself. What went wrong on the way is told from ssh's own words, which may hold names and
//! are not repeated.

use std::process::Command;
use std::time::Duration;

use yonda_protocol::call::decode;
use yonda_protocol::doctor::{By, Finding, Report, State};

use super::VERSION;
use crate::limited::{self, Ran};
use crate::ssh_control::SshControl;
use crate::system_ssh::host_command;

/// For connecting, looking and answering.
const LIMIT: Duration = Duration::from_secs(20);

const TRY_IN_TERMINAL: &str = "Run ssh to it in Terminal to see why.";

pub fn ask(host: &str, ssh_args: &[String], remote_yonda: Option<&str>) -> Ran {
    let command = host_command(remote_yonda, "doctor --json");
    let mut ssh = Command::new("ssh");
    ssh.args(SshControl::fresh_arguments(host, ssh_args, &command));
    // Nor may the ssh it starts for a machine on the way ask, in a window.
    ssh.env("SSH_ASKPASS_REQUIRE", "never");
    limited::run(&ssh, LIMIT)
}

/// What came of it, and ssh's last line where nothing else explains it.
pub fn judge(ran: &Ran) -> (Report, Option<String>) {
    let mut said = None;
    let mut there = None;
    let findings = match ran {
        Ran::NotStarted => vec![problem(
            "no_ssh",
            "ssh could not be started on this machine.",
            "Check that ssh is on this PATH.",
        )],
        Ran::TimedOut => vec![
            unknown("no_answer", "The other machine did not finish in time.")
                .to_do(By::Person, "Run ssh to it in Terminal to see where it stops."),
        ],
        Ran::Ended { status, output, errors } => {
            // The other shell may greet whoever comes in, before or after.
            let answer = String::from_utf8_lossy(output).lines().rev().find_map(report_in);
            match (answer, status) {
                (Some(report), _) => {
                    let findings = reached(&report);
                    there = Some(report);
                    findings
                }
                (None, 255) => {
                    let errors = String::from_utf8_lossy(errors);
                    let finding = refused(&errors);
                    if finding.fact == "ssh_other" {
                        said = errors.lines().rfind(|line| !line.trim().is_empty()).map(str::to_string);
                    }
                    vec![finding]
                }
                (None, 126 | 127) => vec![problem(
                    "no_yonda",
                    "ssh gets there, but finds no yonda it can run.",
                    "Install Yonda there, or say where it is with --remote-yonda.",
                )],
                (None, 2) => vec![
                    unknown("older", "The yonda that ssh finds there does not know doctor yet.").to_do(
                        By::Person,
                        "Update Yonda there. If it is up to date, ssh finds an older copy first: say where the other is \
                         with --remote-yonda.",
                    ),
                ],
                (None, _) => vec![unknown("not_understood", "The answer from there was not understood.")],
            }
        }
    };
    (Report::new(VERSION, findings, there), said)
}

/// What is written to set a terminal's title ends no line, so the answer may not begin one.
fn report_in(line: &str) -> Option<Report> {
    decode(&line[line.find(r#"{"doctor":"#)?..])
}

fn reached(there: &Report) -> Vec<Finding> {
    let mut findings = vec![Finding::new(
        "connection",
        State::Ok,
        "reached",
        "ssh gets there without asking anything, and finds yonda.",
    )];
    // The same number proves nothing: two builds may share it.
    if there.version != VERSION {
        findings.push(Finding::new(
            "version",
            State::Note,
            "differs",
            format!("Yonda is {VERSION} here and {} there.", there.version),
        ));
    }
    findings
}

/// Why ssh did not get in, from what it wrote. The last line that tells is the one that
/// decided it: before it may be a key that could not be read, or an address that did not answer.
fn refused(errors: &str) -> Finding {
    // The ssh that was started for a machine on the way writes here too, before this one,
    // which then has no address to name.
    let has_way = errors.contains("UNKNOWN port 65535");
    let finding = errors.lines().rev().find_map(|line| told_by(line, has_way));
    finding.unwrap_or_else(|| problem("ssh_other", "ssh could not connect.", TRY_IN_TERMINAL))
}

fn told_by(line: &str, has_way: bool) -> Option<Finding> {
    let says = |phrases: &[&str]| phrases.iter().any(|phrase| line.contains(phrase));
    let is_refused = says(&["Connection refused"]);
    // A greeting from over there is among these lines, and may say anything.
    let is_of_connecting = says(&["connect to host", "open failed: connect failed"]);
    let is_unreachable = says(&[
        "Connection timed out during banner exchange",
        "No route to host",
        "Network is unreachable",
        "Host is down",
    ]) || is_of_connecting && says(&["timed out"])
        || line.starts_with("Connection to ") && line.trim_end().ends_with("timed out");
    Some(
        if says(&["Host key verification failed", "HOST IDENTIFICATION HAS CHANGED"]) {
            problem(
                "host_key",
                "ssh does not recognise that machine's key.",
                "Run ssh to it once in Terminal and compare the key. Do not switch the check off.",
            )
        } else if says(&["Could not resolve hostname"]) {
            problem(
                "no_such_name",
                "ssh does not know that name.",
                "Check how it is written, here and in ~/.ssh/config.",
            )
        } else if says(&["Permission denied (", "Too many authentication failures"]) {
            problem(
                "needs_answer",
                "ssh cannot get in without asking something. The app cannot answer; yonda up in Terminal can.",
                "Set up a key that ssh can use without asking.",
            )
        } else if (is_refused || is_unreachable) && has_way && line.contains("connect to host") {
            problem(
                "way_blocked",
                "A machine that ssh goes through on the way does not answer.",
                "Check the one that ProxyJump or ProxyCommand names in ~/.ssh/config.",
            )
        } else if is_refused {
            problem("refused", "Nothing answers ssh there.", "Switch on Remote Login there.")
        } else if is_unreachable {
            problem(
                "unreachable",
                "The other machine cannot be reached.",
                "Wake it, and check that both are on a network that joins them.",
            )
        } else {
            return None;
        },
    )
}

fn problem(fact: &str, says: &str, what: &str) -> Finding {
    Finding::new("connection", State::Problem, fact, says).to_do(By::Person, what)
}

fn unknown(fact: &str, says: &str) -> Finding {
    Finding::new("connection", State::Unknown, fact, says)
}

#[cfg(test)]
mod tests {
    use yonda_protocol::call::encode;
    use yonda_protocol::doctor::Outcome;

    use super::*;

    fn ended(status: i32, output: &str, errors: &str) -> Ran {
        Ran::Ended {
            status,
            output: output.into(),
            errors: errors.into(),
        }
    }

    #[test]
    fn each_way_it_may_fail() {
        use State::{Problem, Unknown};
        let ssh = |errors: &str| ended(255, "", errors);
        for (ran, fact, state) in [
            (Ran::NotStarted, "no_ssh", Problem),
            (Ran::TimedOut, "no_answer", Unknown),
            (
                ssh("ssh: connect to host pro port 22: Connection refused\r\n"),
                "refused",
                Problem,
            ),
            (
                ssh("ssh: connect to host pro port 22: Operation timed out"),
                "unreachable",
                Problem,
            ),
            (
                ssh("ssh: connect to host pro port 22: No route to host"),
                "unreachable",
                Problem,
            ),
            (
                ssh("ssh: Could not resolve hostname pro: nodename nor servname"),
                "no_such_name",
                Problem,
            ),
            (
                ssh("No ED25519 host key is known\nHost key verification failed."),
                "host_key",
                Problem,
            ),
            (
                ssh("ann@pro: Permission denied (publickey,password)."),
                "needs_answer",
                Problem,
            ),
            // Through another machine, which did not answer, or did and could not get further.
            (
                ssh("ssh: connect to host way port 22: Connection refused\nConnection closed by UNKNOWN port 65535"),
                "way_blocked",
                Problem,
            ),
            (
                ssh(
                    "channel 0: open failed: connect failed: Connection refused\nstdio forwarding failed\n\
                     Connection closed by UNKNOWN port 65535",
                ),
                "refused",
                Problem,
            ),
            (
                ssh("Host key verification failed.\nConnection closed by UNKNOWN port 65535"),
                "host_key",
                Problem,
            ),
            // The last line that tells decides.
            (
                ssh("Load key \"/x/id\": Permission denied\nssh: connect to host pro port 22: Connection refused"),
                "refused",
                Problem,
            ),
            (
                ssh("Load key \"/x/id\": Permission denied\nConnection closed by 10.0.0.9 port 22"),
                "ssh_other",
                Problem,
            ),
            (ssh("Connection closed by 10.0.0.9 port 22\n\n"), "ssh_other", Problem),
            (
                ssh("Idle sessions are timed out after 15 minutes.\nConnection closed by 10.0.0.9 port 22"),
                "ssh_other",
                Problem,
            ),
            (ended(126, "", ""), "no_yonda", Problem),
            (ended(127, "Welcome", ""), "no_yonda", Problem),
            (ended(2, "", "yonda: unknown command: doctor"), "older", Unknown),
            (ended(0, "{}", ""), "not_understood", Unknown),
        ] {
            let (report, said) = judge(&ran);
            let [finding] = &report.findings[..] else {
                panic!("{report:?}");
            };
            assert_eq!((finding.fact.as_str(), finding.state), (fact, state));
            assert!(state != Problem || finding.r#do.is_some(), "{fact}");
            let text = encode(&report);
            assert!(
                !text.contains("pro\"") && !text.contains("ann@") && !text.contains("10.0.0.9"),
                "{text}"
            );
            // Only what is not understood is handed on, and apart from the report.
            let expected = (fact == "ssh_other").then_some("Connection closed by 10.0.0.9 port 22");
            assert_eq!(said.as_deref(), expected);
        }
    }

    #[test]
    fn the_report_is_found_among_what_the_shell_there_prints() {
        let closed = Finding::new("app", State::Unknown, "closed", "It is not open.");
        let there = Report::new(VERSION, vec![closed], None);
        let output = format!("Last login: today\n{{\"a\":1}}\n{}\nBye\n", encode(&there));
        // Whatever it found, and whatever status that gave.
        let (report, said) = judge(&ended(3, &output, "a banner"));
        assert_eq!((report.result, said), (Outcome::Unchecked, None));
        assert_eq!(report.findings.len(), 1, "the same version is nothing to tell");
        assert_eq!(report.findings[0].fact, "reached");
        assert_eq!(report.there.as_deref(), Some(&there));

        let newer = Report::new("9.9", Vec::new(), None);
        let (report, _) = judge(&ended(0, &encode(&newer), ""));
        assert_eq!(report.findings[1].fact, "differs");
        assert_eq!(report.result, Outcome::Ok);
    }

    #[test]
    fn what_comes_from_there_is_made_fit_to_print() {
        let says = "It is \u{1b}]0;x\u{7}at /Users/ann/x.";
        let mut there = Report::new("1\u{7}", vec![Finding::new("app", State::Ok, "open", says)], None);
        there.findings[0].because_of = Some("\u{1b}".to_string());
        let (report, _) = judge(&ended(0, &encode(&there), ""));
        let text = encode(&super::super::tidy::report(report, &["/Users/ann".to_string()]));
        assert!(text.contains("It is ]0;xat ~/x."), "{text}");
        assert!(!text.contains("\\u00"), "{text}");
    }
}
