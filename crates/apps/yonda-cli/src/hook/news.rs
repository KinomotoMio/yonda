//! What there is to tell the person in what an agent hands its hook: which agent it is, and the
//! words of what it waits with. Claude Code and Codex say most of it the same way.

use serde_json::Value;
use yonda_protocol::notice::NoticeAbout;

/// The tool of Claude Code that asks the person something.
const ASKS: &str = "AskUserQuestion";

const LONGEST_DETAIL: usize = 200;

/// What to tell of a conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct What {
    pub about: NoticeAbout,
    pub words: Option<String>,
    pub options: Vec<String>,
    /// The tool it waits with.
    pub tool: Option<String>,
}

/// It stopped, with the last it said.
pub fn stopped(event: &Value) -> What {
    What {
        about: NoticeAbout::Stopped,
        words: text(&event["last_assistant_message"]),
        options: Vec::new(),
        tool: None,
    }
}

/// It waits for the person before it uses a tool. The tool of Claude Code that asks with
/// options needs a permission, too, and is a question all the same. `None` for a tool that
/// waits for nobody.
pub fn waits(event: &Value) -> Option<What> {
    let tool = event["tool_name"].as_str()?;
    if tool == ASKS {
        return Some(asks(&event["tool_input"]));
    }
    (event["hook_event_name"] == "PermissionRequest").then(|| What {
        about: NoticeAbout::Permission,
        words: Some(match detail(&event["tool_input"]) {
            Some(detail) => format!("{tool}: {detail}"),
            None => tool.to_string(),
        }),
        options: Vec::new(),
        tool: Some(tool.to_string()),
    })
}

/// Several questions may come at once, each with options of its own. Without knowing whose
/// they are, options tell nothing.
fn asks(input: &Value) -> What {
    let all = input["questions"].as_array().map(Vec::as_slice).unwrap_or_default();
    let words: Vec<_> = all.iter().filter_map(|one| text(&one["question"])).collect();
    let options = match all {
        [one] => one["options"].as_array().map(Vec::as_slice).unwrap_or_default(),
        _ => &[],
    };
    What {
        tool: Some(ASKS.to_string()),
        about: NoticeAbout::Asks,
        words: Some(words.join("\n")).filter(|words| !words.is_empty()),
        options: options.iter().filter_map(|option| text(&option["label"])).collect(),
    }
}

/// What a tool is to do, in the agent's words or by what it is about. A notice is kept, sent to
/// another machine and shown on a locked screen, and a command or an address may have a key in
/// it: of those only the program and the site are told. All of it is where the agent asks.
fn detail(input: &Value) -> Option<String> {
    let detail = text(&input["description"])
        .or_else(|| program(input["command"].as_str()?))
        .or_else(|| text(&input["file_path"]))
        .or_else(|| site(input["url"].as_str()?))?;
    let line = detail.split_whitespace().collect::<Vec<_>>().join(" ");
    Some(match line.char_indices().nth(LONGEST_DETAIL) {
        None => line,
        Some((end, _)) => format!("{}…", &line[..end]),
    })
}

/// The program a command runs, if that is plain to see: the first after going to a directory.
fn program(command: &str) -> Option<String> {
    let mut names = command.split("&&").map(|part| {
        let word = part.split_whitespace().next()?;
        let is_plain = |character: char| character.is_ascii_alphanumeric() || "/._+-".contains(character);
        // Quotes, a variable or something set for the program: whatever it is, it is not told.
        word.chars().all(is_plain).then(|| word.rsplit('/').next())?
    });
    let name = names.find(|name| *name != Some("cd"))??;
    (!name.is_empty()).then(|| name.to_string())
}

/// The machine an address leads to, without a name or a password for it.
fn site(address: &str) -> Option<String> {
    let (_, rest) = address.split_once("://")?;
    let place = rest.split(['/', '?', '#', '\\']).next()?;
    text(&place.rsplit('@').next()?.into())
}

/// What people know the agent as. `variable` is what its hook was given.
pub fn agent(event: &Value, session: &str, variable: impl Fn(&str) -> Option<String>) -> Option<String> {
    // Codex names the turn, which Claude Code does not.
    let by_event = event.get("turn_id").map(|_| "Codex".to_string());
    by_event.or_else(|| {
        let caller = yonda_host::calls::caller(|name| variable(name).filter(|named| named == session), None)?;
        caller.agent
    })
}

fn text(value: &Value) -> Option<String> {
    let text = value.as_str()?.trim();
    (!text.is_empty()).then(|| text.to_string())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_question_is_told_with_its_options_and_several_without() {
        let one = json!({ "question": "Which one?", "header": "Way", "options": [
            { "label": "Keep", "description": "As it is" }, { "label": "Delete" }] });
        let of = |name: &str, all: Value| {
            waits(
                &json!({ "hook_event_name": name, "tool_name": "AskUserQuestion", "tool_input": { "questions": all } }),
            )
            .unwrap()
        };
        let what = of("PreToolUse", json!([one]));
        assert_eq!(
            (what.about, what.words.as_deref()),
            (NoticeAbout::Asks, Some("Which one?"))
        );
        assert_eq!(what.options, ["Keep", "Delete"]);
        assert_eq!(what, of("PermissionRequest", json!([one])), "one question, told twice");

        let both = of("PreToolUse", json!([one, { "question": "And when?" }]));
        assert_eq!(both.words.as_deref(), Some("Which one?\nAnd when?"));
        assert!(both.options.is_empty());
        assert_eq!(of("PreToolUse", json!("strange")).words, None);
    }

    #[test]
    fn a_permission_is_told_by_what_it_is_for() {
        let of = |input: Value| {
            waits(&json!({ "hook_event_name": "PermissionRequest", "tool_name": "Bash", "tool_input": input }))
                .and_then(|what| what.words)
                .unwrap()
        };
        assert_eq!(
            of(json!({ "command": "rm -r build", "description": "Remove the build" })),
            "Bash: Remove the build"
        );
        assert_eq!(of(json!({ "file_path": "/shop/a\n  b" })), "Bash: /shop/a b");
        assert_eq!(of(json!({})), "Bash");
        assert!(of(json!({ "description": "x".repeat(999) })).ends_with('…'));
        // Used without asking, it is no news.
        assert_eq!(
            waits(&json!({ "hook_event_name": "PreToolUse", "tool_name": "Bash" })),
            None
        );
    }

    #[test]
    fn a_key_in_a_command_or_an_address_goes_nowhere() {
        for (command, told) in [
            (
                "curl -H \"Authorization: Bearer secret\" https://a.example",
                Some("curl"),
            ),
            ("cd /shop && /usr/bin/git push", Some("git")),
            ("cd /shop", None),
            ("TOKEN=secret ./deploy", None),
            ("TOKEN=\"a secret\" ./deploy", None),
            ("\"a secret\"", None),
            ("$(echo secret)", None),
            (" ", None),
        ] {
            assert_eq!(program(command).as_deref(), told, "{command}");
        }
        for (address, told) in [
            ("https://ann:secret@a.example:80/x?key=secret", Some("a.example:80")),
            ("https://a.example?key=secret", Some("a.example")),
            ("secret", None),
        ] {
            assert_eq!(site(address).as_deref(), told, "{address}");
        }
    }

    #[test]
    fn the_agent_is_known_by_its_own_marks_only() {
        let claude = |name: &str| (name == "CLAUDE_CODE_SESSION_ID").then(|| "a".to_string());
        assert_eq!(agent(&json!({}), "a", claude).as_deref(), Some("Claude Code"));
        assert_eq!(agent(&json!({ "turn_id": "1" }), "b", claude).as_deref(), Some("Codex"));
        assert_eq!(agent(&json!({}), "b", claude), None);
    }
}
