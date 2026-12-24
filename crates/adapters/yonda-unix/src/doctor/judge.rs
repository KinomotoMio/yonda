//! What the facts mean, in sentences that say what to do.
//!
//! Three things are kept apart: what is wrong, what is only worth knowing (`Note`), and what
//! could not be checked from here (`Unknown`), which is never told as if it were fine.

use std::path::Path;

use yonda_protocol::doctor::{AppCondition, By, Finding, Notices, Sharing, State};

use super::facts::{Facts, Mac, OnPath, Open, Place, Saving};
use super::hooks::Hooked;
use crate::microphone::Status;

const OPEN_AGAIN: &str = "Quit Yonda and open it again.";
const MOVE: &str = "Quit Yonda, move Yonda.app itself to ~/Applications, and open it there.";
const NOTIFICATIONS: &str = "Allow them, with banners, in System Settings > Notifications > Yonda.";

pub fn findings(facts: &Facts) -> Vec<Finding> {
    let mut all = vec![command(&facts.command, facts.mac.is_some()), calls(&facts.calls)];
    all.extend(
        facts
            .hooks
            .iter()
            .map(|(check, file, found)| hook(check, file, found, facts.is_over_ssh)),
    );
    if let Some(mac) = &facts.mac {
        app(mac, &mut all);
        if !facts.is_over_ssh {
            all.push(over_ssh(mac.over_ssh.as_deref()));
        }
        all.extend(microphone(&mac.microphone));
    }
    all
}

fn command(found: &OnPath, is_mac: bool) -> Finding {
    let finding = |state, fact, says| Finding::new("command", state, fact, says);
    match found {
        OnPath::Bundled { app } => finding(
            State::Ok,
            "bundled",
            format!("yonda here is the one that came with {}.", app.display()),
        ),
        OnPath::OtherCopy { program, app } => finding(
            State::Note,
            "other_copy",
            format!(
                "yonda here leads to {}, which is not the copy in {}. It may be older.",
                program.display(),
                app.display()
            ),
        ),
        OnPath::Alone { program } => {
            let compared = if is_mac {
                " There is no Yonda app to compare it with."
            } else {
                ""
            };
            finding(
                State::Note,
                "alone",
                format!("yonda here leads to {}.{compared}", program.display()),
            )
        }
        OnPath::Dangling(link) => finding(State::Problem, "dangling", format!("{} leads nowhere.", link.display()))
            .to_do(
                By::Person,
                "Install Yonda again. If Yonda.app was only moved out of ~/Applications, moving it back is enough.",
            ),
        OnPath::Nowhere => finding(
            State::Note,
            "not_on_path",
            "This PATH has no yonda. An agent started from here needs the full path.".to_string(),
        ),
    }
}

fn calls(saving: &Saving) -> Finding {
    match saving {
        Saving::Can => Finding::new("calls", State::Ok, "can_save", "Calls can be saved from here."),
        Saving::Cannot { state } => Finding::new(
            "calls",
            State::Problem,
            "cannot_save",
            format!("Calls cannot be saved from here ({}).", state.display()),
        )
        .to_do(
            By::Person,
            "In a sandbox, run yonda outside it. To allow it inside Codex, a person can add the full path of that \
             directory to writable_roots under [sandbox_workspace_write] in Codex's config.toml. Anywhere else, make the directory writable.",
        ),
        Saving::Elsewhere { state, usual } => Finding::new(
            "calls",
            State::Problem,
            "elsewhere",
            format!(
                "YONDA_HOME is set here, so calls are saved in {}. The Yonda that is open looks in {}.",
                state.display(),
                usual.display()
            ),
        )
        .to_do(By::Person, "Unset YONDA_HOME, or open Yonda with the same one."),
    }
}

fn hook(check: &str, file: &Path, found: &Hooked, is_over_ssh: bool) -> Finding {
    let file = file.display();
    let finding = |state, fact, says| Finding::new(check, state, fact, says);
    match found {
        Hooked::NotJson => {
            finding(State::Problem, "not_json", format!("{file} is not valid JSON.")).to_do(By::Person, "Correct it.")
        }
        Hooked::Unreadable => finding(
            State::Unknown,
            "unreadable",
            format!("{file} cannot be read from here."),
        ),
        // An agent on that machine has another PATH, and maybe another file.
        Hooked::Absent if is_over_ssh => finding(
            State::Note,
            "over_ssh",
            format!("{file} has none of Yonda's entries. An agent there may use another file."),
        ),
        // What is wrong in the file itself is wrong for any agent that reads it.
        Hooked::Unfamiliar | Hooked::NotOnPath | Hooked::Present(..) if is_over_ssh => finding(
            State::Note,
            "over_ssh",
            format!("{file} runs yonda hook. Whether an agent there finds it was not checked over SSH."),
        ),
        Hooked::Unfamiliar => finding(
            State::Unknown,
            "unfamiliar",
            format!("{file} runs yonda hook in a way that is not followed here."),
        ),
        Hooked::Absent => finding(
            State::Note,
            "absent",
            format!("No Yonda hook in {file}. It may be set up elsewhere."),
        )
        .to_do(By::Person, "yonda hook --help shows how to add it."),
        Hooked::Off => finding(
            State::Problem,
            "switched_off",
            format!("{file} has Yonda's entries, and switches all hooks off."),
        )
        .to_do(By::Person, "Take disableAllHooks out of it to have them run."),
        Hooked::NotAccepted => finding(
            State::Problem,
            "not_accepted",
            format!("Codex ignores all of {file}: beside hooks and description it holds something else."),
        )
        .to_do(By::Person, "Leave only those two at the top of the file."),
        Hooked::Missing(event) => finding(
            State::Problem,
            "one_missing",
            format!("{file} has no entry for {event}."),
        )
        .to_do(By::Person, "yonda hook --help shows it."),
        Hooked::NotFound | Hooked::NotOnPath => finding(
            State::Problem,
            "not_found",
            format!("The entry in {file} runs a yonda that is not found from here."),
        )
        .to_do(
            By::Person,
            if *found == Hooked::NotOnPath {
                "Use its full path there."
            } else {
                "Correct the path there. A ~ or $HOME in the wrong quotes is not followed."
            },
        ),
        Hooked::Present(programs, absent) => {
            let programs: Vec<_> = programs.iter().map(|program| program.display().to_string()).collect();
            let trust = if check == "hook-codex" {
                " Codex runs them only once trusted: /hooks shows that."
            } else {
                ""
            };
            // An earlier version had only the two, and they do what they did.
            let more = if absent.is_empty() {
                String::new()
            } else {
                format!(
                    " To hear also when an agent asks or waits, and only for as long as it does, there can be more: yonda hook --help shows {}.",
                    absent.join(" and ")
                )
            };
            finding(
                State::Ok,
                "present",
                format!(
                    "The entries that calls need are in {file}, and lead to {} from here.{trust}{more}",
                    programs.join(" and ")
                ),
            )
        }
    }
}

/// The app, and all that only the app can say.
fn app(mac: &Mac, all: &mut Vec<Finding>) {
    let finding = |state, fact, says: &str| Finding::new("app", state, fact, says);
    let is_not_said = match (&mac.open, &mac.app) {
        (Open::Says { condition, are_several }, app) => {
            let at = app
                .as_ref()
                .map(|app| format!(": {}", app.display()))
                .unwrap_or_default();
            all.push(finding(State::Ok, "open", &format!("Yonda is open{at}.")));
            if *are_several {
                all.push(finding(
                    State::Note,
                    "several",
                    "More than one Yonda is open. This is about the one opened last.",
                ));
            }
            all.push(notifications(condition, mac));
            sharing(condition, mac, all);
            return;
        }
        (Open::Replaced, _) => finding(
            State::Problem,
            "replaced",
            "Yonda was replaced or moved while it was open, so the old one is still running.",
        )
        .to_do(
            By::Person,
            format!("{OPEN_AGAIN} macOS may then want its permissions again."),
        ),
        (Open::Silent, _) => finding(
            State::Unknown,
            "silent",
            "Yonda is open but does not say what macOS allows it. It may be older than this command.",
        )
        .to_do(
            By::Person,
            "Quit it and open it again. If that changes nothing, update it.",
        ),
        (Open::Hidden, _) => finding(
            State::Unknown,
            "hidden",
            "Whether Yonda is open, and what it says, cannot be seen from here, as in a sandbox.",
        )
        .to_do(By::Anyone, "Run yonda doctor outside the sandbox."),
        (Open::Closed, Some(_)) => finding(
            State::Unknown,
            "closed",
            "Yonda is not open. yonda call tries to open it; whether it may from here was not tried.",
        )
        .to_do(By::Person, "Open Yonda, then run yonda doctor again."),
        (Open::Closed, None) => {
            all.push(finding(
                State::Note,
                "none",
                "There is no Yonda app in an Applications folder. Calls made here reach a Mac that is connected to \
                 this one.",
            ));
            all.extend(mac.has_socket.then(another_program));
            return;
        }
    };
    all.push(is_not_said);
    for check in ["notifications", "sharing", "screen-recording", "accessibility"] {
        all.push(Finding {
            because_of: Some("app".to_string()),
            ..not_said(check)
        });
    }
}

fn not_said(check: &str) -> Finding {
    Finding::new(
        check,
        State::Unknown,
        "not_said",
        "Only the open app can say, and it has not.",
    )
}

fn notifications(condition: &AppCondition, mac: &Mac) -> Finding {
    let finding = |state, fact, says: &str| Finding::new("notifications", state, fact, says);
    let at = mac.app.as_deref().unwrap_or(Path::new("another place")).display();
    let was_refused = condition.announced == Some(false);
    let is_good = mac.place == Place::Good || mac.needs_place == Some(false);
    let is_bad = mac.place == Place::Elsewhere && mac.needs_place == Some(true);
    match condition.notices {
        Some(Notices::Denied) => finding(State::Problem, "denied", "Yonda's notifications are switched off.")
            .to_do(By::Person, NOTIFICATIONS),
        Some(Notices::NotAsked) if was_refused => finding(
            State::Problem,
            "refused_by_macos",
            "macOS refused Yonda notifications without asking you.",
        )
        .to_do(By::Person, if is_good { OPEN_AGAIN } else { MOVE }),
        Some(Notices::NotAsked) if is_bad => finding(
            State::Problem,
            "place",
            &format!(
                "macOS does not let this copy notify you, because it is really at {at}. A link in Applications does \
                 not count."
            ),
        )
        .to_do(By::Person, MOVE),
        Some(Notices::NotAsked) if !is_good => finding(
            State::Unknown,
            "place_not_measured",
            &format!(
                "macOS may not let this copy notify you, because it is not directly in Applications, but at {at}."
            ),
        )
        .to_do(By::Person, MOVE),
        Some(Notices::NotAsked) => finding(State::Note, "not_asked", "macOS will ask you with the first call."),
        Some(Notices::Allowed) if was_refused => {
            finding(State::Problem, "not_taken", "macOS did not take the last notification.")
                .to_do(By::Person, "Quit Yonda, open it again, and look after the next call.")
        }
        Some(Notices::Allowed) if condition.banner == Some(false) => {
            finding(State::Problem, "no_banner", "Yonda may notify you but shows no banner.")
                .to_do(By::Person, NOTIFICATIONS)
        }
        Some(Notices::Allowed) if !is_good && condition.announced.is_none() => finding(
            State::Unknown,
            "allowed_elsewhere",
            &format!(
                "Yonda may notify you, but macOS may still refuse, because this copy is not directly in Applications, \
                 but at {at}."
            ),
        )
        .to_do(By::Person, MOVE),
        Some(Notices::Allowed) => finding(
            State::Ok,
            "allowed",
            "macOS lets Yonda notify you. A Focus can still hold one back, and a call about the page you are working \
             in is not announced.",
        ),
        Some(Notices::Unknown) | None => not_said("notifications"),
    }
}

fn sharing(condition: &AppCondition, mac: &Mac, all: &mut Vec<Finding>) {
    let finding = |state, fact, says: &str| Finding::new("sharing", state, fact, says);
    all.push(match condition.sharing {
        Some(Sharing::Off) => {
            all.push(if mac.has_socket {
                another_program()
            } else {
                finding(
                    State::Note,
                    "off",
                    "This Mac's windows are not shared. Pages and calls do not need it.",
                )
            });
            return;
        }
        Some(Sharing::On) if !mac.has_socket => finding(
            State::Problem,
            "socket_gone",
            "Yonda says it shares, but nobody can connect.",
        )
        .to_do(By::Person, "Switch sharing off and on, in Yonda > Settings > Sharing."),
        Some(Sharing::On) => finding(State::Ok, "on", "Yonda shares this Mac's windows."),
        // The app's own words may hold a path.
        Some(Sharing::Failed) => finding(State::Problem, "failed", "Yonda could not switch sharing on.")
            .to_do(By::Person, "Yonda > Settings > Sharing says why."),
        Some(Sharing::Unknown) | None => not_said("sharing"),
    });
    all.push(permission(
        "screen-recording",
        condition.sees_screen,
        "macOS lets Yonda see this Mac's windows.",
        "macOS does not let Yonda see this Mac's windows.",
        "Screen & System Audio Recording",
        " Then quit Yonda and open it again.",
    ));
    all.push(permission(
        "accessibility",
        condition.controls,
        "macOS lets Yonda click and type.",
        "macOS does not let Yonda click and type, so the windows can only be watched.",
        "Accessibility",
        "",
    ));
}

fn another_program() -> Finding {
    Finding::new(
        "sharing",
        State::Unknown,
        "another_program",
        "Another program may be sharing this Mac's windows, such as YondaHost. What it may do depends on the terminal \
         it was started from.",
    )
}

fn permission(check: &str, is_allowed: Option<bool>, yes: &str, no: &str, list: &str, then: &str) -> Finding {
    match is_allowed {
        None => not_said(check),
        Some(true) => Finding::new(check, State::Ok, "allowed", yes),
        Some(false) => Finding::new(check, State::Problem, "not_allowed", no).to_do(
            By::Person,
            format!(
                "On this Mac: System Settings > Privacy & Security > {list}, switch Yonda on. If it is on already, that \
                 is for an earlier copy: remove it with the minus button and add Yonda again.{then}"
            ),
        ),
    }
}

/// A trial that most do without, so that it is spoken of only where it is.
fn microphone(status: &Status) -> Option<Finding> {
    let Status::Installed { version, is_seen } = status else {
        return None;
    };
    Some(if *is_seen {
        let says = format!("The Yonda microphone {version} is installed, and macOS offers it to programs.");
        Finding::new("microphone", State::Ok, "installed", says)
    } else {
        let says = format!(
            "The Yonda microphone {version} is installed, but macOS does not show it here. Restarting the Mac may help."
        );
        Finding::new("microphone", State::Note, "not_shown", says)
    })
}

/// Only trying it from the other Mac proves the way in.
fn over_ssh(place: Option<&Path>) -> Finding {
    let (fact, found) = match place {
        Some(place) => (
            "place_found",
            format!(
                "Another Mac finds yonda here at {}, unless the PATH that SSH gives it has one.",
                place.display()
            ),
        ),
        None => (
            "no_place",
            "Another Mac finds yonda here only on the PATH that SSH gives it: none of the usual places has one."
                .to_string(),
        ),
    };
    Finding::new(
        "over-ssh",
        State::Note,
        fact,
        format!(
            "{found} Remote Login was not checked. To try the whole way, run yonda doctor <this Mac> on the other Mac."
        ),
    )
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    const APP: &str = "/Users/ann/Applications/Yonda.app";

    fn well() -> AppCondition {
        AppCondition {
            sharing: Some(Sharing::On),
            sees_screen: Some(true),
            controls: Some(true),
            notices: Some(Notices::Allowed),
            banner: Some(true),
            announced: Some(true),
            ..AppCondition::default()
        }
    }

    fn mac(open: Open) -> Mac {
        Mac {
            app: Some(APP.into()),
            open,
            place: Place::Good,
            needs_place: Some(true),
            has_socket: true,
            over_ssh: None,
            microphone: Status::NotInstalled,
        }
    }

    #[test]
    fn the_microphone_is_spoken_of_only_where_it_is_installed() {
        let mut facts = facts(mac(says(|_| {})));
        assert!(findings(&facts).iter().all(|finding| finding.check != "microphone"));
        for (is_seen, expected) in [
            (true, is("installed", State::Ok, None)),
            (false, is("not_shown", State::Note, None)),
        ] {
            facts.mac.as_mut().unwrap().microphone = Status::Installed {
                version: "1.0".to_string(),
                is_seen,
            };
            assert_eq!(of(&facts, "microphone"), expected);
        }
    }

    fn says(change: impl FnOnce(&mut AppCondition)) -> Open {
        let mut condition = Box::new(well());
        change(&mut condition);
        Open::Says {
            condition,
            are_several: false,
        }
    }

    fn facts(mac: Mac) -> Facts {
        Facts {
            is_over_ssh: false,
            command: OnPath::Bundled { app: APP.into() },
            calls: Saving::Can,
            hooks: Vec::new(),
            mac: Some(mac),
        }
    }

    /// The finding of a check, held to what every finding has to be.
    fn of(facts: &Facts, check: &str) -> (String, State, Option<By>) {
        let all = findings(facts);
        for finding in &all {
            assert!(finding.state != State::Problem || finding.r#do.is_some(), "{finding:?}");
            assert_eq!(finding.r#do.is_some(), finding.by.is_some(), "{finding:?}");
        }
        let finding = all.iter().rfind(|finding| finding.check == check);
        let finding = finding.unwrap_or_else(|| panic!("nothing about {check}"));
        (finding.fact.clone(), finding.state, finding.by)
    }

    fn is(fact: &str, state: State, by: Option<By>) -> (String, State, Option<By>) {
        (fact.to_string(), state, by)
    }

    const PERSON: Option<By> = Some(By::Person);

    #[test]
    fn the_command_and_where_calls_go() {
        let at = |path: &str| PathBuf::from(path);
        let with = |command| Facts {
            command,
            ..facts(mac(says(|_| {})))
        };
        for (command, expected) in [
            (OnPath::Bundled { app: at(APP) }, is("bundled", State::Ok, None)),
            (
                OnPath::OtherCopy {
                    program: at("/x/yonda"),
                    app: at(APP),
                },
                is("other_copy", State::Note, None),
            ),
            (
                OnPath::Alone {
                    program: at("/x/yonda"),
                },
                is("alone", State::Note, None),
            ),
            (OnPath::Dangling(at("/x/yonda")), is("dangling", State::Problem, PERSON)),
            (OnPath::Nowhere, is("not_on_path", State::Note, None)),
        ] {
            assert_eq!(of(&with(command), "command"), expected);
        }
        let with = |calls| Facts {
            calls,
            ..facts(mac(says(|_| {})))
        };
        let state = at("/s");
        let usual = at("/u");
        for (saving, expected) in [
            (Saving::Can, is("can_save", State::Ok, None)),
            (
                Saving::Cannot { state: state.clone() },
                is("cannot_save", State::Problem, PERSON),
            ),
            (
                Saving::Elsewhere { state, usual },
                is("elsewhere", State::Problem, PERSON),
            ),
        ] {
            assert_eq!(of(&with(saving), "calls"), expected);
        }
    }

    #[test]
    fn the_hooks() {
        let present = || Hooked::Present(vec!["/x/yonda".into()], vec!["PermissionRequest"]);
        for (found, here, over_ssh) in [
            (Hooked::Unreadable, is("unreadable", State::Unknown, None), "unreadable"),
            (Hooked::NotJson, is("not_json", State::Problem, PERSON), "not_json"),
            (Hooked::Unfamiliar, is("unfamiliar", State::Unknown, None), "over_ssh"),
            (Hooked::Absent, is("absent", State::Note, PERSON), "over_ssh"),
            (
                Hooked::Missing("Stop"),
                is("one_missing", State::Problem, PERSON),
                "one_missing",
            ),
            (Hooked::NotFound, is("not_found", State::Problem, PERSON), "not_found"),
            (Hooked::NotOnPath, is("not_found", State::Problem, PERSON), "over_ssh"),
            (Hooked::Off, is("switched_off", State::Problem, PERSON), "switched_off"),
            (
                Hooked::NotAccepted,
                is("not_accepted", State::Problem, PERSON),
                "not_accepted",
            ),
            (present(), is("present", State::Ok, None), "over_ssh"),
        ] {
            let mut facts = facts(mac(says(|_| {})));
            facts.hooks = vec![("hook-codex", "/x/hooks.json".into(), found)];
            assert_eq!(of(&facts, "hook-codex"), here);
            facts.is_over_ssh = true;
            assert_eq!(of(&facts, "hook-codex").0, over_ssh);
        }
        let trust = |check| hook(check, Path::new("f"), &present(), false).says.contains("trusted");
        assert!(trust("hook-codex") && !trust("hook-claude-code"));
        let old = hook("hook-codex", Path::new("f"), &present(), false);
        assert!(
            old.says.contains("PermissionRequest") && old.r#do.is_none(),
            "{}",
            old.says
        );
    }

    #[test]
    fn an_app_that_says_nothing_is_one_thing_not_known() {
        for (open, expected) in [
            (Open::Replaced, is("replaced", State::Problem, PERSON)),
            (Open::Silent, is("silent", State::Unknown, PERSON)),
            (Open::Hidden, is("hidden", State::Unknown, Some(By::Anyone))),
            (Open::Closed, is("closed", State::Unknown, PERSON)),
        ] {
            let facts = facts(mac(open));
            assert_eq!(of(&facts, "app"), expected);
            let all = findings(&facts);
            let follow = all
                .iter()
                .filter(|finding| finding.because_of.as_deref() == Some("app"));
            assert_eq!(follow.count(), 4);
            let report = yonda_protocol::doctor::Report::new("1", all, None);
            assert_eq!(report.count(State::Problem) + report.count(State::Unknown), 1);
        }
    }

    #[test]
    fn a_mac_without_the_app_or_with_two_of_them() {
        let mut none = facts(Mac {
            app: None,
            has_socket: false,
            ..mac(Open::Closed)
        });
        assert_eq!(of(&none, "app"), is("none", State::Note, None));
        assert!(findings(&none).iter().all(|finding| finding.state != State::Unknown));
        none.mac.as_mut().unwrap().has_socket = true;
        assert_eq!(of(&none, "sharing"), is("another_program", State::Unknown, None));

        let mut two = facts(mac(says(|_| {})));
        assert_eq!(of(&two, "app"), is("open", State::Ok, None));
        if let Open::Says { are_several, .. } = &mut two.mac.as_mut().unwrap().open {
            *are_several = true;
        }
        assert_eq!(of(&two, "app"), is("several", State::Note, None));
    }

    #[test]
    fn whether_a_call_is_announced() {
        use Notices::{Allowed, Denied, NotAsked};
        use Place::{Deeper, Elsewhere, Good};
        let (yes, no) = (Some(true), Some(false));
        let problem = |fact| is(fact, State::Problem, PERSON);
        let unknown = |fact| is(fact, State::Unknown, PERSON);
        for (notices, announced, banner, place, needs_place, expected) in [
            (Denied, no, no, Elsewhere, yes, problem("denied")),
            (NotAsked, no, no, Good, no, problem("refused_by_macos")),
            (NotAsked, no, no, Elsewhere, yes, problem("refused_by_macos")),
            (NotAsked, None, no, Elsewhere, yes, problem("place")),
            (NotAsked, None, no, Deeper, yes, unknown("place_not_measured")),
            (NotAsked, None, no, Elsewhere, None, unknown("place_not_measured")),
            (NotAsked, None, no, Good, yes, is("not_asked", State::Note, None)),
            // Signed by a developer, or before macOS 27, the place does not matter.
            (NotAsked, None, no, Elsewhere, no, is("not_asked", State::Note, None)),
            (Allowed, no, yes, Good, no, problem("not_taken")),
            (Allowed, yes, no, Good, no, problem("no_banner")),
            (Allowed, None, yes, Elsewhere, yes, unknown("allowed_elsewhere")),
            (Allowed, None, yes, Deeper, yes, unknown("allowed_elsewhere")),
            (Allowed, None, yes, Elsewhere, None, unknown("allowed_elsewhere")),
            (Allowed, yes, yes, Elsewhere, yes, is("allowed", State::Ok, None)),
            (Allowed, None, yes, Elsewhere, no, is("allowed", State::Ok, None)),
            (Allowed, None, None, Good, no, is("allowed", State::Ok, None)),
            (
                Notices::Unknown,
                None,
                None,
                Good,
                no,
                is("not_said", State::Unknown, None),
            ),
        ] {
            let open = says(|said| {
                (said.notices, said.announced, said.banner) = (Some(notices), announced, banner);
            });
            let facts = facts(Mac {
                place,
                needs_place,
                ..mac(open)
            });
            assert_eq!(
                of(&facts, "notifications"),
                expected,
                "{notices:?} {announced:?} {place:?} {needs_place:?}"
            );
        }
        let refused = |place| {
            let open = says(|said| (said.notices, said.announced) = (Some(NotAsked), no));
            notifications(
                &well_of(&open),
                &Mac {
                    place,
                    ..mac(Open::Silent)
                },
            )
            .r#do
            .unwrap()
        };
        assert_eq!(
            (refused(Good).as_str(), refused(Elsewhere).as_str()),
            (OPEN_AGAIN, MOVE)
        );
    }

    fn well_of(open: &Open) -> AppCondition {
        match open {
            Open::Says { condition, .. } => *condition.clone(),
            _ => well(),
        }
    }

    #[test]
    fn sharing_and_what_it_needs() {
        let with = |sharing, has_socket| {
            facts(Mac {
                has_socket,
                ..mac(says(|said| said.sharing = sharing))
            })
        };
        for (sharing, has_socket, expected) in [
            (Some(Sharing::On), true, is("on", State::Ok, None)),
            (Some(Sharing::On), false, is("socket_gone", State::Problem, PERSON)),
            (Some(Sharing::Failed), false, is("failed", State::Problem, PERSON)),
            (Some(Sharing::Off), false, is("off", State::Note, None)),
            (Some(Sharing::Off), true, is("another_program", State::Unknown, None)),
            (None, true, is("not_said", State::Unknown, None)),
        ] {
            let facts = with(sharing, has_socket);
            assert_eq!(of(&facts, "sharing"), expected);
            let asks = findings(&facts).iter().any(|finding| finding.check == "accessibility");
            assert_eq!(asks, sharing != Some(Sharing::Off), "{sharing:?}");
        }
        for (allowed, expected) in [
            (Some(true), is("allowed", State::Ok, None)),
            (Some(false), is("not_allowed", State::Problem, PERSON)),
            (None, is("not_said", State::Unknown, None)),
        ] {
            let facts = facts(mac(says(|said| (said.sees_screen, said.controls) = (allowed, allowed))));
            assert_eq!(of(&facts, "screen-recording"), expected);
            assert_eq!(of(&facts, "accessibility"), expected);
        }
    }

    #[test]
    fn the_way_in_is_not_judged_from_inside_it() {
        let mut facts = facts(mac(says(|_| {})));
        assert_eq!(of(&facts, "over-ssh"), is("no_place", State::Note, None));
        facts.mac.as_mut().unwrap().over_ssh = Some("/x/yonda".into());
        assert_eq!(of(&facts, "over-ssh"), is("place_found", State::Note, None));
        facts.is_over_ssh = true;
        assert!(findings(&facts).iter().all(|finding| finding.check != "over-ssh"));
        facts.mac = None;
        assert_eq!(findings(&facts).len(), 2, "another system has no app to ask about");
    }
}
