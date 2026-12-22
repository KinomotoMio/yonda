//! `yonda hook`: what a coding agent's hooks run, so that it knows it can call the person and
//! remembers to when they are not there. Claude Code and Codex hand a hook the same things on
//! standard input and understand the same reply.
//!
//! Whatever goes wrong here, the agent is let go on as if there were no hook.

use serde_json::{Value, json};
use yonda_protocol::ListeningPort;

pub const HELP: &str = "\
yonda hook — for the hooks of a coding agent: Claude Code and Codex.

  When a session starts, the agent is told in two sentences that `yonda call` is there.
  When it is about to stop, it is reminded once to call you, and only if all of this holds:
    you are away: the screen is locked, nothing was touched for two minutes, or the agent
      was started over SSH;
    the project it works in is serving a page on this machine;
    no call about that project is waiting for you, and you set none aside in the last hour.
  Otherwise it says nothing.

To set it up, add this to the hooks of the agent, keeping the ones there are. For Claude Code
that is ~/.claude/settings.json, for Codex ~/.codex/hooks.json; Codex then wants it trusted,
with /hooks.

  {
    \"hooks\": {
      \"SessionStart\": [{ \"hooks\": [{ \"type\": \"command\", \"command\": \"yonda hook\", \"timeout\": 10 }] }],
      \"Stop\": [{ \"hooks\": [{ \"type\": \"command\", \"command\": \"yonda hook\", \"timeout\": 10 }] }]
    }
  }

The agent needs `yonda` on its PATH.";

const INTRODUCTION: &str = "\
`yonda call <page> \"<question>\"` asks the person to try a page you serve on this machine and prints what they say; it \
reaches them when they are not here. While they are, just tell them in the conversation. You are told when you are about \
to stop and they have left. Someone who answered a call is looking at that page: ask about your next version of it with \
another. `yonda call --help` says how.";

/// What the hook replies to the event an agent handed it, if anything. `candidates` finds what
/// a call could be about for an agent working in the directory it is given.
fn reply(event: &Value, candidates: impl FnOnce(&str) -> Vec<ListeningPort>) -> Option<Value> {
    let text = |name: &str| event.get(name).and_then(Value::as_str);
    match text("hook_event_name")? {
        "SessionStart" => Some(json!({
            "hookSpecificOutput": { "hookEventName": "SessionStart", "additionalContext": INTRODUCTION }
        })),
        "Stop" => {
            // Told once already, or not done: other agents of its own are still at it.
            let is_told = event.get("stop_hook_active").and_then(Value::as_bool).unwrap_or(false);
            if is_told || is_waiting_for_others(event) {
                return None;
            }
            let servers = candidates(text("cwd")?);
            (!servers.is_empty()).then(|| json!({ "decision": "block", "reason": reminder(&servers) }))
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

fn reminder(servers: &[ListeningPort]) -> String {
    let pages: Vec<_> = servers
        .iter()
        .map(|server| format!("http://localhost:{}", server.port))
        .collect();
    format!(
        "The person is not at this machine, so they do not see that you stopped. This project is serving {}.\n\
         If you made something there whose look or feel decides what comes next, call them now: check yourself what you \
         can, then ask one thing with `yonda call <page> \"<question>\"`, in the background if your tool can do that, \
         and act on the answer.\n\
         If nothing needs their judgement, or another agent gave you this work, do not call. Then stop, without \
         repeating what you said.",
        pages.join(" and ")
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
        .and_then(|event| reply(&event, candidates))
    {
        crate::support::say(&reply.to_string());
    }
}

#[cfg(unix)]
fn candidates(directory: &str) -> Vec<ListeningPort> {
    use std::time::{SystemTime, UNIX_EPOCH};

    use yonda_host::away::worth_a_call;
    use yonda_unix::{calls, ports, presence};

    let Some((presence, project)) = presence::here().zip(ports::project(directory)) else {
        return Vec::new();
    };
    // The rest takes a moment, and most of the time somebody is there.
    if !presence.is_away() {
        return Vec::new();
    }
    let (Some(listening), Ok(kept)) = (ports::listening(), calls::here().kept()) else {
        return Vec::new();
    };
    // Which project is meant is known here, so wherever it is will do. Only a port that leads to
    // another machine is not this one's.
    let elsewhere = ports::policy().excluded_processes;
    let servers: Vec<_> = listening
        .into_iter()
        .filter(|server| !elsewhere.contains(&server.process))
        .collect();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    worth_a_call(&project, presence, &servers, &kept, now)
        .into_iter()
        .filter(|server| ports::has_a_page(server))
        .cloned()
        .collect()
}

// Calls are not available there yet, so there is nothing to remind anybody of.
#[cfg(not(unix))]
fn candidates(_: &str) -> Vec<ListeningPort> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shop(_: &str) -> Vec<ListeningPort> {
        vec![ListeningPort {
            port: 5173,
            connect_host: "127.0.0.1".to_string(),
            pid: 1,
            process: "node".to_string(),
            cwd: None,
            project: Some("shop".to_string()),
            worktree: false,
        }]
    }

    fn stop(more: Value) -> Value {
        let mut event = json!({ "hook_event_name": "Stop", "cwd": "/shop", "stop_hook_active": false });
        event.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        event
    }

    #[test]
    fn an_agent_is_told_of_calls_when_it_starts() {
        let reply = reply(&json!({ "hook_event_name": "SessionStart" }), |_| unreachable!()).unwrap();
        assert_eq!(reply["hookSpecificOutput"]["hookEventName"], "SessionStart");
        assert_eq!(reply["hookSpecificOutput"]["additionalContext"], INTRODUCTION);
    }

    #[test]
    fn an_agent_about_to_stop_is_reminded_of_the_page_it_could_call_about() {
        let reply = reply(&stop(json!({})), shop).unwrap();
        assert_eq!(reply["decision"], "block");
        assert!(reply["reason"].as_str().unwrap().contains("http://localhost:5173."));
        assert!(super::reply(&stop(json!({})), |_| Vec::new()).is_none());
    }

    #[test]
    fn it_is_reminded_once_and_not_while_others_work_for_it() {
        assert!(reply(&stop(json!({ "stop_hook_active": true })), shop).is_none());
        let with = |kind: &str| {
            reply(
                &stop(json!({ "background_tasks": [{ "id": "1", "type": kind }] })),
                shop,
            )
        };
        assert!(with("subagent").is_none());
        // The dev server, as like as not.
        assert!(with("shell").is_some());
    }

    #[test]
    fn what_it_does_not_know_it_lets_pass() {
        assert!(reply(&json!({ "hook_event_name": "PreToolUse" }), |_| unreachable!()).is_none());
        assert!(reply(&json!({}), |_| unreachable!()).is_none());
        assert!(reply(&json!({ "hook_event_name": "Stop" }), |_| unreachable!()).is_none());
    }

    #[test]
    fn what_the_help_says_to_add_is_what_an_agent_can_read() {
        let from = HELP.find("  {\n").unwrap();
        let to = HELP.rfind("  }\n").unwrap() + 4;
        let hooks: Value = serde_json::from_str(&HELP[from..to]).unwrap();
        assert_eq!(hooks["hooks"]["Stop"][0]["hooks"][0]["command"], "yonda hook");
    }
}
