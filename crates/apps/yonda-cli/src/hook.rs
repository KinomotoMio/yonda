//! `yonda hook`: what a coding agent's hooks run, so that it knows it can call the person and
//! remembers to when they are not there. Claude Code and Codex hand a hook the same things on
//! standard input and understand the same reply.
//!
//! Whatever goes wrong here, the agent is let go on as if there were no hook.

use serde_json::{Value, json};
use yonda_protocol::ListeningPort;

pub const HELP: &str = "\
yonda hook — for the hooks of a coding agent: Claude Code and Codex.

  When a session starts, the agent is told in a few sentences that `yonda call` is there.
  When it is about to stop, it is reminded once that it can call you if there is something
  only you can settle. That is only if you are away: the screen is locked, nothing was touched
  for two minutes, or the agent was started over SSH. And only if no call from it or its
  project is waiting for you, and you set none aside in the last hour.
  When it stops with a call of its own waiting, and nothing would wake it once you answer, the
  hook waits in its place, for as long as its timeout says, and hands it your answer. Until
  then the conversation shows as busy. Interrupt it to go on there instead. That is Codex;
  Claude Code is woken by its own command.
  Otherwise the hook says nothing.

To set it up, add this to the hooks of the agent, keeping the ones there are. For Claude Code
that is ~/.claude/settings.json, for Codex ~/.codex/hooks.json, or the same file in the
directory that CLAUDE_CONFIG_DIR or CODEX_HOME names. Codex then wants it trusted, with /hooks.

  {
    \"hooks\": {
      \"SessionStart\": [{ \"hooks\": [{ \"type\": \"command\", \"command\": \"yonda hook\", \"timeout\": 10 }] }],
      \"Stop\": [{ \"hooks\": [{ \"type\": \"command\", \"command\": \"yonda hook\", \"timeout\": 86400 }] }]
    }
  }

The agent needs `yonda` on its PATH. `yonda doctor`, run by the agent, says whether it finds it.";

const INTRODUCTION: &str = "\
`yonda call \"<what you need>\"` reaches the person when they are not here, and prints what they answer. It is for what \
only they can settle: a decision, something only they know, something their hands have to do, how a thing you made looks \
or feels. It can bring a page you serve, a choice, or versions to compare. While they are here, ask in the conversation. \
Being done is no reason to call: they are told that you stopped. You are reminded of this when you are about to stop and \
they have left. `yonda call --help` says how.";

/// What the hook replies to the event an agent handed it, if anything. `answer` is what the
/// person said to a call made in the conversation it is given, and may take as long as they do
/// if it is told to wait. `may_call` finds, for an agent working in a directory and in a
/// conversation, whether it is to be reminded that it can call, and which pages it serves.
fn reply(
    event: &Value,
    answer: impl FnOnce(&str, bool) -> Option<String>,
    may_call: impl FnOnce(&str, Option<&str>) -> Option<Vec<ListeningPort>>,
) -> Option<Value> {
    let text = |name: &str| event.get(name).and_then(Value::as_str);
    let go_on = |reason: String| json!({ "decision": "block", "reason": reason });
    match text("hook_event_name")? {
        "SessionStart" => Some(json!({
            "hookSpecificOutput": { "hookEventName": "SessionStart", "additionalContext": INTRODUCTION }
        })),
        "Stop" => {
            // Not done: other agents of its own are still at it.
            if is_waiting_for_others(event) {
                return None;
            }
            // An agent that lists what it left running is woken when that ends.
            let is_woken = event.get("background_tasks").is_some();
            if let Some(answer) = text("session_id").and_then(|session| answer(session, !is_woken)) {
                return Some(go_on(answer));
            }
            let is_told = event.get("stop_hook_active").and_then(Value::as_bool).unwrap_or(false);
            if is_told {
                return None;
            }
            may_call(text("cwd")?, text("session_id")).map(|servers| go_on(reminder(&servers, is_woken)))
        }
        _ => None,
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

fn reminder(servers: &[ListeningPort], is_woken: bool) -> String {
    let pages: Vec<_> = servers
        .iter()
        .map(|server| format!("http://localhost:{}", server.port))
        .collect();
    let pages = if pages.is_empty() {
        String::new()
    } else {
        format!(
            " If it is about how something looks or feels, bring the page with --page: this project is serving {}.",
            pages.join(" and ")
        )
    };
    let how = if is_woken {
        "`, in the background if your tool can do that, and act on the answer."
    } else {
        " --no-wait`, and stop. Do not wait for them yourself: their answer is brought to you when they give it, be \
         it tomorrow."
    };
    format!(
        "The person is not at this machine. They are told that you stopped, and cannot answer you here.\n\
         If there is something only they can settle before you can go on well (a decision, something only they know, \
         something their hands have to do, how what you made looks or feels), call them now with one question: \
         `yonda call \"<what you need>\" --task \"<what you were asked to do, in a few words>\"{how}{pages}\n\
         Being done is no reason to call. If you need nothing of them, or another agent gave you this work, do not \
         call. Then stop, without repeating what you said."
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
    if let Some(reply) = serde_json::from_str(&text)
        .ok()
        .and_then(|event| reply(&event, answer, may_call))
    {
        crate::support::say(&reply.to_string());
    }
}

/// The person's answer to a call made in `session` that the agent has not heard of. If `waits`,
/// a question they have not answered yet keeps the agent here until they have.
#[cfg(unix)]
fn answer(session: &str, waits: bool) -> Option<String> {
    use yonda_host::calls::{CallState, state, unheard};
    use yonda_protocol::call::Verdict;
    use yonda_unix::{calls, system};

    const LOOK_EVERY: std::time::Duration = std::time::Duration::from_secs(1);

    let agent = system::parent();
    let calls = calls::here();
    let unheard = unheard(&calls.kept().ok()?, session);
    let mut is_held = false;
    let answer = 'heard: loop {
        let mut is_open = false;
        for &number in &unheard {
            let Some(kept) = calls.one(number).ok().flatten() else {
                continue;
            };
            let state = state(&kept);
            is_open |= state == CallState::Waiting;
            if state == CallState::Answered {
                let _ = calls.take(number);
            }
            // Taken since: by the command that made the call, which nobody listens to any more.
            // Set aside, there is nothing to act on, and the agent may stop.
            let verdict = kept.answer.as_ref().map(|answer| answer.verdict);
            if verdict.is_some_and(|verdict| verdict != Verdict::SetAside) {
                break 'heard Some(crate::call::brought(&kept));
            }
        }
        if !is_open || !waits {
            break None;
        }
        if !is_held {
            // Whoever ends this hook meanwhile wants the agent to stop, and this is what is left
            // to say so.
            is_held = true;
            for &number in &unheard {
                let _ = calls.wait(number, true);
            }
        }
        std::thread::sleep(LOOK_EVERY);
        if system::parent() != agent {
            return None;
        }
    };
    if is_held {
        for &number in &unheard {
            let _ = calls.wait(number, false);
        }
    }
    answer
}

#[cfg(unix)]
fn may_call(directory: &str, session: Option<&str>) -> Option<Vec<ListeningPort>> {
    use std::time::UNIX_EPOCH;

    use yonda_host::away::may_be_called;
    use yonda_unix::{calls, ports, presence};

    let presence = presence::here()?;
    // The rest takes a moment, and most of the time somebody is there.
    if !presence.is_away() {
        return None;
    }
    let kept = calls::here().kept().ok()?;
    let now = UNIX_EPOCH.elapsed().map_or(0, |since| since.as_secs());
    let known_as = ports::known_as(directory);
    may_be_called(known_as.as_deref(), session, presence, &kept, now).then(|| {
        let project = ports::project(directory);
        project.map(|project| pages(&project)).unwrap_or_default()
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
fn answer(_: &str, _: bool) -> Option<String> {
    None
}
#[cfg(not(unix))]
fn may_call(_: &str, _: Option<&str>) -> Option<Vec<ListeningPort>> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shop(_: &str, _: Option<&str>) -> Option<Vec<ListeningPort>> {
        Some(vec![ListeningPort {
            port: 5173,
            connect_host: "127.0.0.1".to_string(),
            pid: 1,
            process: "node".to_string(),
            cwd: None,
            project: Some("shop".to_string()),
            worktree: false,
        }])
    }

    fn nothing(_: &str, _: bool) -> Option<String> {
        None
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
        let reason = |servers: Option<Vec<ListeningPort>>| {
            let reply = reply(&stop(json!({})), nothing, |_, session| {
                assert_eq!(session, Some("a-1"));
                servers
            })?;
            assert_eq!(reply["decision"], "block");
            reply["reason"].as_str().map(String::from)
        };
        assert!(reason(shop("", None)).unwrap().contains("http://localhost:5173."));
        let without = reason(Some(Vec::new())).unwrap();
        assert!(
            without.contains("only they can settle") && !without.contains("--page"),
            "{without}"
        );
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
            let said = |session: &str, waits: bool| (session == "a-1").then(|| format!("Said. {waits}"));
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
        assert!(reason(json!({})).contains("--no-wait`, and stop"));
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
    }
}
