//! `yonda hook`: what a coding agent's hooks run, so that it knows it can call the person and
//! remembers to when they are not there, and so that they hear when it stops or waits. Claude
//! Code and Codex hand a hook the same things on standard input and understand the same reply.
//!
//! Whatever goes wrong here, the agent is let go on as if there were no hook. Where it asks the
//! person something or waits for a permission, nothing is ever replied: that is theirs.

mod news;

use news::What;
use serde_json::{Value, json};
use yonda_protocol::ListeningPort;

pub const HELP: &str = "\
yonda hook — for the hooks of a coding agent: Claude Code and Codex.

  It lets you know, when you are not looking, that an agent stopped and with which words, that
  it asks you something with options, or that it waits for a permission. You answer where the
  agent asked, as ever: the hook only tells, and never answers, allows or denies. Not told are
  an agent that others still work for, one that another agent started, and one that has called
  you.

  When a session starts, the agent is told in a few sentences that `yonda call` is there.
  When it is about to stop, it is reminded once that it can call you if there is something
  only you can settle. In Notifications, choose always, only while connected from another device
  (the default), or never. Even then, a reminder comes only if no call from it or its
  project is waiting for you, and you set none aside in the last hour. An agent that runs by
  itself, or that another one started, is not reminded.
  When it stops with a call of its own waiting, and nothing would wake it once you answer, the
  hook waits in its place, for as long as its timeout says, and hands it your answer. Until
  then the conversation shows as busy. Interrupt it to go on there instead. That is Codex;
  Claude Code is woken by its own command.
  Otherwise the hook says nothing to the agent.

To set it up, add this to the hooks of the agent, keeping the ones there are. For Claude Code
that is ~/.claude/settings.json, for Codex ~/.codex/hooks.json, or the same file in the
directory that CLAUDE_CONFIG_DIR or CODEX_HOME names. Codex then wants it trusted, with /hooks.

  {
    \"hooks\": {
      \"SessionStart\": [{ \"hooks\": [{ \"type\": \"command\", \"command\": \"yonda hook\", \"timeout\": 10 }] }],
      \"Stop\": [{ \"hooks\": [{ \"type\": \"command\", \"command\": \"yonda hook\", \"timeout\": 86400 }] }],
      \"PreToolUse\": [{ \"matcher\": \"AskUserQuestion\",
        \"hooks\": [{ \"type\": \"command\", \"command\": \"yonda hook\", \"timeout\": 10 }] }],
      \"PermissionRequest\": [{ \"hooks\": [{ \"type\": \"command\", \"command\": \"yonda hook\", \"timeout\": 10 }] }],
      \"UserPromptSubmit\": [{ \"hooks\": [{ \"type\": \"command\", \"command\": \"yonda hook\", \"timeout\": 10 }] }],
      \"PostToolUse\": [{ \"hooks\": [{ \"type\": \"command\", \"command\": \"yonda hook\", \"timeout\": 10 }] }]
    }
  }

The first two are enough for calls and to hear that an agent stopped, and an earlier setup with
only those goes on working. PreToolUse tells that Claude Code asks you something; Codex is not
known to have that tool, so leave the entry out there. PermissionRequest tells that either
waits for a permission. UserPromptSubmit takes a notice back once you go on in the conversation,
and PostToolUse once you have answered or allowed what it told of: without that one it stands
until the agent next stops.

The agent needs `yonda` on its PATH. `yonda doctor`, run by the agent, says whether it finds it.";

const INTRODUCTION: &str = "\
`yonda call \"<what you need>\"` reaches the person on the device they are at, and prints what they answer. It is for what \
only they can settle: a decision, something only they know, something their hands have to do, how a thing you made looks \
or feels. It can bring a page you serve, a choice, or versions to compare. While they are with you, ask in the \
conversation. Being done is no reason to call: they are told that you stopped. The person can choose when to remind you \
to call before you stop. `yonda call --help` says how.";

/// What an agent that is about to stop hears of the calls it made.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Heard {
    /// There is none it stops for.
    Nothing,
    /// The person answered, and this is what to do next.
    Answer(String),
    /// The person knows of its stopping by a call: one waits, or it told them something, or the
    /// hook waited for them in vain. A notice would be a second word about one thing.
    Called,
}

/// What becomes of the notice of the conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Telling {
    /// It stays, if there is one.
    Leave,
    /// It goes on, or the person hears of it in another way.
    TakeBack,
    /// It waits for others of its own, and one of those may wait for the person.
    TakeBackOwn,
    /// A tool was used: whoever waited to use it goes on.
    Used,
    /// It is to go on now, and to be told of this once it stops again.
    Hold(What),
    Post(What),
    /// It was told to go on, and has now stopped after all.
    PostAgain(What),
}

#[derive(Default)]
struct Invitation {
    remote: bool,
    servers: Vec<ListeningPort>,
}

/// What the hook replies to the event an agent handed it, if anything, and what the person is
/// told. `heard` finds what came of the calls made in the conversation it is given, and may
/// take as long as the person does if it is told to wait. `may_call` finds, for an agent
/// working in a directory and in a conversation, whether it is to be reminded that it can call,
/// and which pages it serves.
fn react(
    event: &Value,
    heard: impl FnOnce(&str, bool) -> Heard,
    may_call: impl FnOnce(&str, Option<&str>) -> Option<Invitation>,
) -> (Option<Value>, Telling) {
    let text = |name: &str| event.get(name).and_then(Value::as_str);
    let go_on = |reason: String| Some(json!({ "decision": "block", "reason": reason }));
    match text("hook_event_name") {
        Some("SessionStart") => {
            let introduction = json!({
                "hookSpecificOutput": { "hookEventName": "SessionStart", "additionalContext": INTRODUCTION }
            });
            (Some(introduction), Telling::TakeBack)
        }
        Some("Stop") => {
            // Not done: other agents of its own are still at it.
            if is_waiting_for_others(event) {
                return (None, Telling::TakeBackOwn);
            }
            // An agent that lists what it left running is woken when that ends.
            let is_woken = event.get("background_tasks").is_some();
            match text("session_id").map_or(Heard::Nothing, |session| heard(session, !is_woken)) {
                Heard::Answer(answer) => return (go_on(answer), Telling::TakeBack),
                Heard::Called => return (None, Telling::TakeBack),
                Heard::Nothing => {}
            }
            let is_told = event.get("stop_hook_active").and_then(Value::as_bool).unwrap_or(false);
            let invitation = match text("cwd") {
                Some(directory) if !is_told => may_call(directory, text("session_id")),
                _ => None,
            };
            let stopped = news::stopped(event);
            match invitation {
                Some(context) => (go_on(reminder(&context, is_woken)), Telling::Hold(stopped)),
                None if is_told => (None, Telling::PostAgain(stopped)),
                None => (None, Telling::Post(stopped)),
            }
        }
        Some("PreToolUse" | "PermissionRequest") => match news::waits(event) {
            Some(waits) => (None, Telling::Post(waits)),
            None => (None, Telling::Leave),
        },
        Some("PostToolUse") => (None, Telling::Used),
        // What an agent of its own does is not the conversation going on.
        Some("UserPromptSubmit" | "SessionEnd") if event.get("agent_id").is_none() => (None, Telling::TakeBack),
        _ => (None, Telling::Leave),
    }
}

/// A command left running is most often the dev server itself, and says nothing.
fn is_waiting_for_others(event: &Value) -> bool {
    let tasks = event.get("background_tasks").and_then(Value::as_array);
    tasks.into_iter().flatten().any(|task| {
        let kind = task.get("type").and_then(Value::as_str);
        !matches!(kind, None | Some("shell" | "monitor"))
    })
}

fn reminder(context: &Invitation, is_woken: bool) -> String {
    let where_to = if context.remote {
        "The person is connected from another device."
    } else {
        "The person has enabled calls on this Mac."
    };
    let pages: Vec<_> = context
        .servers
        .iter()
        .map(|server| format!("`--page http://localhost:{}`", server.port))
        .collect();
    let page = match pages.is_empty() {
        true => String::new(),
        false => format!(" ({} brings the page)", pages.join(" or ")),
    };
    let (no_wait, then) = if is_woken {
        (
            "",
            ", in the background if your tool can do that, and act on the answer",
        )
    } else {
        (" --no-wait", ", and stop: the answer is brought to you")
    };
    format!(
        "{where_to} If something remains that only they can settle, call them with one \
         question: `yonda call \"<what you need>\" --task \"<what you were asked to do>\"{no_wait}`{page}{then}. \
         Otherwise stop, without repeating yourself."
    )
}

pub fn run() {
    use std::io::{IsTerminal, Read};

    let mut input = std::io::stdin().lock();
    if input.is_terminal() {
        crate::support::say(HELP);
        return;
    }
    let mut text = String::new();
    let _ = input.read_to_string(&mut text);
    let Ok(event) = serde_json::from_str::<Value>(&text) else {
        return;
    };
    let (reply, telling) = react(&event, heard, may_call);
    // The agent first: it waits for this, and the person does not.
    if let Some(reply) = reply {
        crate::support::say(&reply.to_string());
    }
    tell(&event, telling);
}

/// Keeps what the person is to be told, for the app here and any machine that is connected.
#[cfg(unix)]
fn tell(event: &Value, telling: Telling) {
    use yonda_host::notices::{News, is_unattended};
    use yonda_unix::{app, notices, ports};

    let variable = |name: &str| std::env::var(name).ok();
    let Some(session) = event.get("session_id").and_then(Value::as_str) else {
        return;
    };
    let text = |name: &str| event.get(name).and_then(Value::as_str);
    let now = std::time::UNIX_EPOCH.elapsed().unwrap_or_default();
    let kept = notices::here();
    let news = |what: What| News {
        session: session.to_string(),
        about: what.about,
        words: what.words,
        options: what.options,
        project: text("cwd").and_then(ports::known_as),
        agent: news::agent(event, session, variable),
        app: app::around_this(),
        helper: text("agent_id").map(String::from),
        tool: what.tool,
    };
    // There is nobody here to tell why it could not be kept.
    let _ = match telling {
        Telling::Leave => Ok(()),
        Telling::TakeBack => kept.take_back(session),
        Telling::TakeBackOwn => kept.take_back_own(session),
        Telling::Used => kept.used(session, text("agent_id"), text("tool_name"), now),
        _ if is_unattended(variable, session) => Ok(()),
        Telling::Hold(what) => kept.hold(news(what), now),
        Telling::Post(what) => kept.post(news(what), now),
        Telling::PostAgain(what) => kept.post_again(news(what), now),
    };
}

/// What became of the calls made in `session` that the agent has not heard of. If `waits`, a
/// question the person has not answered yet keeps the agent here until they have.
#[cfg(unix)]
fn heard(session: &str, waits: bool) -> Heard {
    use yonda_host::calls::{CallState, has_just_told, state, unheard};
    use yonda_protocol::call::Verdict;
    use yonda_unix::{calls, notices, system};

    const LOOK_EVERY: std::time::Duration = std::time::Duration::from_secs(1);

    let agent = system::parent();
    let calls = calls::here();
    let Ok(kept) = calls.kept() else {
        return Heard::Nothing;
    };
    let unheard = unheard(&kept, session);
    let now = std::time::UNIX_EPOCH.elapsed().map_or(0, |since| since.as_secs());
    let mut is_held = false;
    loop {
        let mut open = Vec::new();
        for &number in &unheard {
            let Some(kept) = calls.one(number).ok().flatten() else {
                continue;
            };
            let state = state(&kept);
            if state == CallState::Waiting {
                open.push(number);
            }
            if state == CallState::Answered {
                let _ = calls.take(number);
            }
            // Taken since: by the command that made the call, which nobody listens to any more.
            // Set aside, there is nothing to act on, and the agent may stop.
            let verdict = kept.answer.as_ref().map(|answer| answer.verdict);
            if verdict.is_some_and(|verdict| verdict != Verdict::SetAside) {
                if is_held {
                    // What still waits may hold it once more.
                    for &number in &unheard {
                        let _ = calls.wait(number, false);
                    }
                }
                return Heard::Answer(crate::call::brought(&kept));
            }
        }
        if open.is_empty() {
            return if is_held || has_just_told(&kept, session, now) {
                Heard::Called
            } else {
                Heard::Nothing
            };
        }
        if !is_held {
            // An agent stops on account of a call once, and this is noted before it waits here:
            // whoever ends this hook meanwhile wants it to stop, and nothing else is left to
            // say so.
            is_held = true;
            for &number in &open {
                let _ = calls.wait(number, true);
            }
            // Nor is one of an earlier stop to stand beside the call for as long as it takes.
            let _ = notices::here().take_back(session);
        }
        if !waits {
            return Heard::Called;
        }
        std::thread::sleep(LOOK_EVERY);
        if system::parent() != agent {
            return Heard::Called;
        }
    }
}

#[cfg(unix)]
fn may_call(directory: &str, session: Option<&str>) -> Option<Invitation> {
    use std::time::UNIX_EPOCH;

    use yonda_host::away::may_be_called;
    use yonda_host::notices::is_unattended;
    use yonda_unix::{calls, ports, presence};

    // Whoever started it reads its last words, and would get those after the reminder.
    if session.is_some_and(|session| is_unattended(|name| std::env::var(name).ok(), session)) {
        return None;
    }
    let presence = presence::here().with_reminders(yonda_unix::attention::preferences().reminders);
    if !presence.allows_reminder() {
        return None;
    }
    let kept = calls::here().kept().ok()?;
    let now = UNIX_EPOCH.elapsed().map_or(0, |since| since.as_secs());
    let known_as = ports::known_as(directory);
    may_be_called(known_as.as_deref(), session, presence, &kept, now).then(|| {
        let project = ports::project(directory);
        Invitation {
            remote: presence.is_away(),
            servers: project.map(|project| pages(&project)).unwrap_or_default(),
        }
    })
}

/// The servers of the project that have a page to look at.
#[cfg(unix)]
fn pages(project: &str) -> Vec<ListeningPort> {
    use yonda_unix::ports;

    // Which project is meant is known here, so wherever it is will do. Only a port that leads to
    // another machine is not this one's.
    let elsewhere = ports::policy().excluded_processes;
    let listening = ports::listening().unwrap_or_default();
    listening
        .into_iter()
        .filter(|server| server.project.as_deref() == Some(project) && !elsewhere.contains(&server.process))
        .filter(ports::has_a_page)
        .collect()
}

// Calls are not available there yet, so there is nothing to bring or remind anybody of.
#[cfg(not(unix))]
fn heard(_: &str, _: bool) -> Heard {
    Heard::Nothing
}
#[cfg(not(unix))]
fn tell(_: &Value, _: Telling) {}
#[cfg(not(unix))]
fn may_call(_: &str, _: Option<&str>) -> Option<Invitation> {
    None
}

#[cfg(test)]
mod tests {
    use yonda_protocol::notice::NoticeAbout;

    use super::*;

    fn shop(_: &str, _: Option<&str>) -> Option<Invitation> {
        Some(Invitation {
            remote: true,
            servers: vec![ListeningPort {
                port: 5173,
                connect_host: "127.0.0.1".to_string(),
                pid: 1,
                process: "node".to_string(),
                cwd: None,
                project: Some("shop".to_string()),
                worktree: false,
                started: None,
                agent: None,
            }],
        })
    }

    fn nothing(_: &str, _: bool) -> Heard {
        Heard::Nothing
    }

    fn nobody_away(_: &str, _: Option<&str>) -> Option<Invitation> {
        None
    }

    fn reply(
        event: &Value,
        heard: impl FnOnce(&str, bool) -> Heard,
        may_call: impl FnOnce(&str, Option<&str>) -> Option<Invitation>,
    ) -> Option<Value> {
        react(event, heard, may_call).0
    }

    fn stop(more: Value) -> Value {
        let mut event =
            json!({ "hook_event_name": "Stop", "session_id": "a-1", "cwd": "/shop", "stop_hook_active": false });
        event.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        event
    }

    #[test]
    fn an_agent_is_told_of_calls_when_it_starts() {
        let reply = reply(
            &json!({ "hook_event_name": "SessionStart" }),
            nothing,
            |_, _| unreachable!(),
        )
        .unwrap();
        assert_eq!(reply["hookSpecificOutput"]["hookEventName"], "SessionStart");
        assert_eq!(reply["hookSpecificOutput"]["additionalContext"], INTRODUCTION);
    }

    #[test]
    fn an_agent_about_to_stop_is_reminded_with_or_without_a_page_to_show() {
        let reason = |servers: Option<Invitation>| {
            let reply = reply(&stop(json!({})), nothing, |_, session| {
                assert_eq!(session, Some("a-1"));
                servers
            })?;
            assert_eq!(reply["decision"], "block");
            reply["reason"].as_str().map(String::from)
        };
        assert!(
            reason(shop("", None))
                .unwrap()
                .contains("--page http://localhost:5173`")
        );
        let without = reason(Some(Invitation::default())).unwrap();
        assert!(
            without.contains("only they can settle") && !without.contains("--page"),
            "{without}"
        );
        assert!(
            without.split(". ").count() <= 3,
            "it stands in their conversation: {without}"
        );
        assert!(without.contains("on this Mac") && !without.contains("another device"));
        assert_eq!(reason(None), None);
    }

    #[test]
    fn it_is_reminded_once_and_not_while_others_work_for_it() {
        assert!(reply(&stop(json!({ "stop_hook_active": true })), nothing, shop).is_none());
        let with = |kind: &str| {
            reply(
                &stop(json!({ "background_tasks": [{ "id": "1", "type": kind }] })),
                nothing,
                shop,
            )
        };
        assert!(with("subagent").is_none());
        // The dev server, as like as not.
        assert!(with("shell").is_some());
    }

    #[test]
    fn an_answer_is_brought_however_often_the_agent_was_told_before() {
        let brought = |more: Value| {
            let said = |session: &str, waits: bool| {
                assert_eq!(session, "a-1");
                Heard::Answer(format!("Said. {waits}"))
            };
            reply(&stop(more), said, |_, _| unreachable!()).unwrap()
        };
        let reply = brought(json!({ "stop_hook_active": true }));
        assert_eq!(
            (&reply["decision"], &reply["reason"]),
            (&json!("block"), &json!("Said. true"))
        );
        // This one hears of its own commands, and is not to be kept waiting by the hook.
        assert_eq!(brought(json!({ "background_tasks": [] }))["reason"], "Said. false");
    }

    #[test]
    fn an_agent_nothing_would_wake_is_told_not_to_wait_itself() {
        let reason = |more: Value| reply(&stop(more), nothing, shop).unwrap()["reason"].to_string();
        assert!(reason(json!({})).contains("--no-wait` (`--page"));
        let woken = reason(json!({ "background_tasks": [] }));
        assert!(
            woken.contains("in the background") && !woken.contains("--no-wait"),
            "{woken}"
        );
    }

    #[test]
    fn what_it_does_not_know_it_lets_pass() {
        assert!(
            reply(
                &json!({ "hook_event_name": "PreToolUse" }),
                nothing,
                |_, _| unreachable!()
            )
            .is_none()
        );
        assert!(reply(&json!({}), nothing, |_, _| unreachable!()).is_none());
        assert!(reply(&json!({ "hook_event_name": "Stop" }), nothing, |_, _| unreachable!()).is_none());
        assert!(reply(&json!("strange"), nothing, |_, _| unreachable!()).is_none());
    }

    #[test]
    fn what_the_help_says_to_add_is_what_an_agent_can_read() {
        let from = HELP.find("  {\n").unwrap();
        let to = HELP.rfind("  }\n").unwrap() + 4;
        let hooks: Value = serde_json::from_str(&HELP[from..to]).unwrap();
        let stop = &hooks["hooks"]["Stop"][0]["hooks"][0];
        assert_eq!(stop["command"], "yonda hook");
        assert!(
            stop["timeout"].as_u64().unwrap() > 12 * 60 * 60,
            "long enough for a night"
        );
        assert_eq!(hooks["hooks"]["PreToolUse"][0]["matcher"], "AskUserQuestion");
        for event in ["PreToolUse", "PermissionRequest", "UserPromptSubmit", "PostToolUse"] {
            assert_eq!(hooks["hooks"][event][0]["hooks"][0]["command"], "yonda hook", "{event}");
        }
    }

    #[test]
    fn a_stop_is_told_with_the_last_words_unless_the_person_hears_of_it_anyway() {
        let last = |more: Value| {
            let mut event = stop(json!({ "last_assistant_message": "It is fixed." }));
            event.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            event
        };
        let stopped = What {
            about: NoticeAbout::Stopped,
            words: Some("It is fixed.".to_string()),
            options: Vec::new(),
            tool: None,
        };
        let telling =
            |event: &Value, heard: Heard, servers: Option<Invitation>| react(event, |_, _| heard, |_, _| servers).1;
        assert_eq!(
            telling(&last(json!({})), Heard::Nothing, None),
            Telling::Post(stopped.clone())
        );
        assert_eq!(
            telling(&last(json!({})), Heard::Nothing, Some(Invitation::default())),
            Telling::Hold(stopped)
        );
        // A second stop after the reminder is a stop.
        let again = last(json!({ "stop_hook_active": true }));
        assert!(matches!(
            telling(&again, Heard::Nothing, Some(Invitation::default())),
            Telling::PostAgain(_)
        ));
        for heard in [Heard::Called, Heard::Answer("Wider.".to_string())] {
            assert_eq!(telling(&last(json!({})), heard, None), Telling::TakeBack);
        }
        let others = last(json!({ "background_tasks": [{ "id": "1", "type": "subagent" }] }));
        assert_eq!(telling(&others, Heard::Nothing, None), Telling::TakeBackOwn);
        assert_eq!(
            react(&last(json!({})), |_, _| Heard::Called, |_, _| unreachable!()).0,
            None
        );
    }

    #[test]
    fn a_question_and_a_permission_are_told_and_never_answered() {
        for (name, tool) in [
            ("PreToolUse", "AskUserQuestion"),
            ("PermissionRequest", "Bash"),
            ("PermissionRequest", "AskUserQuestion"),
        ] {
            for agent in [json!({}), json!({ "agent_id": "helper" })] {
                let mut event = json!({ "hook_event_name": name, "session_id": "a-1", "tool_name": tool });
                event
                    .as_object_mut()
                    .unwrap()
                    .extend(agent.as_object().unwrap().clone());
                let (reply, telling) = react(&event, |_, _| unreachable!(), |_, _| unreachable!());
                assert_eq!(reply, None);
                assert!(matches!(telling, Telling::Post(_)), "{event}");
            }
        }
    }

    #[test]
    fn a_notice_is_taken_back_when_the_conversation_goes_on_and_not_by_a_helper() {
        let of = |event: Value| react(&event, nothing, nobody_away).1;
        for name in ["UserPromptSubmit", "SessionStart", "SessionEnd"] {
            assert_eq!(of(json!({ "hook_event_name": name })), Telling::TakeBack, "{name}");
        }
        assert_eq!(of(json!({ "hook_event_name": "PostToolUse" })), Telling::Used);
        for event in [
            json!({ "hook_event_name": "UserPromptSubmit", "agent_id": "helper" }),
            // It may be used beside the one that waits.
            json!({ "hook_event_name": "PreToolUse", "tool_name": "Read" }),
            json!({ "hook_event_name": "SubagentStop" }),
            json!({ "hook_event_name": "Notification" }),
            json!({}),
        ] {
            assert_eq!(of(event), Telling::Leave);
        }
    }
}
