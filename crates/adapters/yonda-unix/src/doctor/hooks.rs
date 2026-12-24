//! Whether the hooks of a coding agent run `yonda hook`. A hook's command can hold anything,
//! a token as well, so none is ever handed on: only the program it leads to.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::facts::{Around, first_on_path, is_program};

/// What `yonda hook --help` says to add, and calls need.
const EVENTS: [&str; 2] = ["SessionStart", "Stop"];

/// What it says to add beside, so that the person hears that an agent waits, and no longer once
/// it does not. Version 0.2.0 had none of these, and a setup without them works as it did.
const MORE: [&str; 4] = [ASKS, "PermissionRequest", "UserPromptSubmit", "PostToolUse"];

/// Of the tools of Claude Code, only one asks the person something. Codex is not known to have
/// it.
const ASKS: &str = "PreToolUse";
const ASKING: &str = "AskUserQuestion";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Hooked {
    Unreadable,
    NotJson,
    /// `yonda hook` is in there, written in a way that is not followed here.
    Unfamiliar,
    Absent,
    /// They are there, and the file switches every hook off.
    Off,
    /// Codex takes nothing from a file that holds anything besides hooks.
    NotAccepted,
    /// Only the other event has it.
    Missing(&'static str),
    /// Nothing can be run at the place an entry names.
    NotFound,
    /// An entry names no place, and this PATH has none.
    NotOnPath,
    /// Where the entries lead, and which of those that could be there beside are not.
    Present(Vec<PathBuf>, Vec<&'static str>),
}

pub fn look(file: &Path, is_codex: bool, around: &Around) -> Hooked {
    let text = match fs::read(file) {
        Ok(text) => text,
        Err(error) if error.kind() == ErrorKind::NotFound => return Hooked::Absent,
        Err(_) => return Hooked::Unreadable,
    };
    match serde_json::from_slice(&text) {
        Ok(settings) => judge(&settings, is_codex, around),
        Err(_) => Hooked::NotJson,
    }
}

/// What an entry of ours leads to.
enum Entry {
    Unfamiliar,
    NotFound,
    NotOnPath,
    Leads(PathBuf),
}

fn judge(settings: &Value, is_codex: bool, around: &Around) -> Hooked {
    let of = |event: &str| {
        let groups = settings["hooks"][event].as_array().into_iter().flatten();
        // One that is there for other tools is another matter.
        let groups = groups.filter(|group| event != ASKS || is_for(ASKING, group["matcher"].as_str()));
        let hooks = groups.flat_map(|group| {
            // The matcher of a SessionStart picks some of the ways a session may start. A Stop
            // has none, and of which permissions to hear is the person's choice.
            let is_always = event != "SessionStart" || matches!(group["matcher"].as_str(), None | Some("" | "*"));
            let hooks = group["hooks"].as_array().into_iter().flatten();
            hooks.map(move |hook| (hook, is_always))
        });
        hooks
            .filter_map(|(hook, is_always)| entry(hook, is_always, is_codex, around))
            .collect::<Vec<_>>()
    };
    let entries = EVENTS.map(of);
    let more = MORE.map(|event| (event, of(event)));
    let all = || entries.iter().chain(more.iter().map(|(_, entries)| entries)).flatten();
    let is_foreign = |key: &String| key != "hooks" && key != "description";
    if is_codex && all().next().is_some() && settings.as_object().is_some_and(|all| all.keys().any(is_foreign)) {
        return Hooked::NotAccepted;
    }
    if settings["disableAllHooks"] == true && all().next().is_some() {
        return Hooked::Off;
    }
    if all().any(|entry| matches!(entry, Entry::Unfamiliar)) {
        return Hooked::Unfamiliar;
    }
    match (entries[0].is_empty(), entries[1].is_empty()) {
        (true, true) if all().next().is_none() => return Hooked::Absent,
        (true, true) => return Hooked::Missing(EVENTS[1]),
        (true, false) => return Hooked::Missing(EVENTS[0]),
        (false, true) => return Hooked::Missing(EVENTS[1]),
        (false, false) => {}
    }
    let mut led = Vec::new();
    for entry in all() {
        match entry {
            Entry::Leads(program) if !led.contains(program) => led.push(program.clone()),
            Entry::Leads(_) => {}
            Entry::NotOnPath => return Hooked::NotOnPath,
            Entry::NotFound | Entry::Unfamiliar => return Hooked::NotFound,
        }
    }
    let is_wanted = |event: &str| !(is_codex && event == ASKS);
    let absent = more
        .iter()
        .filter(|(event, entries)| entries.is_empty() && is_wanted(event));
    Hooked::Present(led, absent.map(|(event, _)| *event).collect())
}

/// Whether a matcher picks the tool. One may be a pattern, which is taken to.
fn is_for(tool: &str, matcher: Option<&str>) -> bool {
    matcher.is_none_or(|matcher| {
        matcher.is_empty() || matcher.contains('*') || matcher.split('|').any(|one| one.trim() == tool)
    })
}

/// `None` for a hook that is not Yonda's.
fn entry(hook: &Value, is_always: bool, is_codex: bool, around: &Around) -> Option<Entry> {
    let command = hook["command"].as_str()?;
    // A condition is for tools, and never met here. An entry whose time is no number is dropped.
    let is_run = is_always
        && hook["type"] == "command"
        && hook["if"].is_null()
        && match &hook["timeout"] {
            Value::Null => true,
            time if is_codex => time.as_u64().is_some_and(|time| time > 0),
            time => time.as_f64().is_some_and(|time| time > 0.0),
        };
    let is_yonda = |program: &str| Path::new(program).file_name().is_some_and(|name| name == "yonda");
    // Claude Code starts a program that has its arguments apart without a shell.
    if let Some(arguments) = hook["args"].as_array()
        && is_yonda(command)
    {
        if arguments.first().is_none_or(|first| first != "hook") {
            return None;
        }
        let program = Word {
            text: command.to_string(),
            is_open: false,
        };
        return Some(if is_run && !is_codex && arguments.len() == 1 {
            follow(&program, around)
        } else {
            Entry::Unfamiliar
        });
    }
    let words = words(command, &around.home.to_string_lossy());
    if let Some([program, name, rest @ ..]) = words.as_deref()
        && name.text == "hook"
        && is_yonda(&program.text)
    {
        return Some(if is_run && changes_nothing(rest) {
            follow(program, around)
        } else {
            Entry::Unfamiliar
        });
    }
    // Wrapped in something: `bash -c "yonda hook"`. A path with either word in it is nothing.
    let bare: Vec<_> = command
        .split(|character: char| character.is_whitespace() || ";&|<>".contains(character))
        .map(|word| word.trim_matches(|character: char| !character.is_alphanumeric()))
        .collect();
    bare.windows(2)
        .any(|pair| pair[1] == "hook" && pair[0].rsplit('/').next() == Some("yonda"))
        .then_some(Entry::Unfamiliar)
}

/// Whether the hook still hears the agent and is heard by it with `rest` after it: only what
/// it complains of may go elsewhere, and only its failure be made light of.
fn changes_nothing(rest: &[Word]) -> bool {
    let rest: Vec<_> = rest.iter().map(|word| word.text.as_str()).collect();
    // A shell ends the name of a file at any of these, also without a space.
    let is_file = |name: &str| !name.is_empty() && !name.contains([';', '&', '|', '<', '>', '(', ')']);
    let rest = match rest[..] {
        ["2>" | "2>>", file, ref rest @ ..] if is_file(file) => rest,
        [first, ref rest @ ..]
            if first
                .strip_prefix("2>")
                .is_some_and(|file| is_file(file.strip_prefix('>').unwrap_or(file))) =>
        {
            rest
        }
        ref rest => rest,
    };
    matches!(rest, [] | ["||", "true"])
}

fn follow(program: &Word, around: &Around) -> Entry {
    let text = program.text.as_str();
    let (found, otherwise) = match text {
        // Only the agent knows its variables.
        _ if program.is_open => return Entry::Unfamiliar,
        "yonda" => (first_on_path(&around.path), Entry::NotOnPath),
        // Quoted so that a shell looks for a directory of that very name.
        _ if text.starts_with(['~', '$']) => return Entry::NotFound,
        _ if text.starts_with('/') => (Some(PathBuf::from(text)), Entry::NotFound),
        // From a directory that only the agent knows.
        _ => return Entry::Unfamiliar,
    };
    match found.filter(|program| is_program(program)) {
        Some(program) => Entry::Leads(program.canonicalize().unwrap_or(program)),
        None => otherwise,
    }
}

#[derive(Default)]
struct Word {
    text: String,
    /// A shell would put something in it that is not known here.
    is_open: bool,
}

/// The words of a command as a shell would tell them apart, with the home directory where it
/// would put it. `None` if a quote is not closed.
fn words(command: &str, home: &str) -> Option<Vec<Word>> {
    let mut words = Vec::new();
    let mut word: Option<Word> = None;
    let mut quote = None;
    let mut characters = command.chars();
    while let Some(character) = characters.next() {
        let rest = characters.as_str();
        match (quote, character) {
            (Some(open), _) if open == character => quote = None,
            (None, '\'' | '"') => {
                quote = Some(character);
                word.get_or_insert_default();
            }
            (None | Some('"'), '\\') => {
                let word = word.get_or_insert_default();
                // Between quotes it is only itself before most characters.
                if quote.is_some() && !rest.starts_with(['$', '`', '"', '\\']) {
                    word.text.push(character);
                }
                word.text.extend(characters.next());
            }
            (None, _) if character.is_whitespace() => words.extend(word.take()),
            (None, '~') if word.is_none() => {
                let is_home = rest.is_empty() || rest.starts_with(|next: char| next == '/' || next.is_whitespace());
                word = Some(Word {
                    text: if is_home { home } else { "~" }.to_string(),
                    // Somebody else's.
                    is_open: !is_home,
                });
            }
            (None | Some('"'), '$' | '`') => {
                let word = word.get_or_insert_default();
                let after = rest.strip_prefix("{HOME}").or_else(|| {
                    rest.strip_prefix("HOME")
                        .filter(|after| !after.starts_with(|next: char| next.is_alphanumeric() || next == '_'))
                });
                match after.filter(|_| character == '$') {
                    Some(after) => {
                        word.text.push_str(home);
                        characters = after.chars();
                    }
                    None => {
                        word.text.push(character);
                        word.is_open = true;
                    }
                }
            }
            _ => word.get_or_insert_default().text.push(character),
        }
    }
    words.extend(word);
    quote.is_none().then_some(words)
}

#[cfg(test)]
mod tests {
    use super::super::facts::tests::Scratch;
    use super::*;

    fn settings(start: &str, stop: &str) -> String {
        let of = |command: &str| match command {
            "" => serde_json::json!([]),
            _ => serde_json::json!([
                { "hooks": [{ "type": "command", "command": "say yonda" }] },
                { "matcher": "", "hooks": [{ "type": "command", "command": command }] }
            ]),
        };
        serde_json::json!({ "permissions": { "allow": ["Bash(yonda hook)"] },
            "hooks": { "SessionStart": of(start), "Stop": of(stop) } })
        .to_string()
    }

    #[test]
    fn each_way_the_hooks_may_be() {
        let scratch = Scratch::new("hooks");
        let around = scratch.around();
        let program = scratch.program("home/my bin/yonda");
        let on_path = scratch.program("bin/yonda");
        let file = scratch.path("settings.json");
        let look = |text: &str| {
            fs::write(&file, text).unwrap();
            super::look(&file, false, &around)
        };
        let both = |command: &str| look(&settings(command, command));

        assert_eq!(super::look(&scratch.path("none.json"), false, &around), Hooked::Absent);
        assert_eq!(super::look(&scratch.path("bin"), false, &around), Hooked::Unreadable);
        assert_eq!(look("{,}"), Hooked::NotJson);
        for none in ["[]", "{}", r#"{"hooks":3}"#] {
            assert_eq!(look(none), Hooked::Absent, "{none}");
        }
        assert_eq!(both(""), Hooked::Absent);
        assert_eq!(both("/src/yonda/hooks/lint.sh"), Hooked::Absent);
        assert_eq!(look(&settings("yonda hook", "")), Hooked::Missing("Stop"));
        assert_eq!(look(&settings("", "yonda hook")), Hooked::Missing("SessionStart"));
        assert_eq!(both("/nowhere/yonda hook"), Hooked::NotFound);
        assert_eq!(
            both("yonda hook"),
            Hooked::Present(vec![on_path.clone()], MORE.to_vec())
        );
        for quoted in [
            r#""$HOME/my bin/yonda" hook"#,
            r#""${HOME}/my bin/yonda" hook || true"#,
            r#""$HOME"/'my bin'/yonda hook 2> /dev/null"#,
            r"~/my\ bin/yonda hook 2>/dev/null",
            r#"~/"my bin/yonda" hook"#,
        ] {
            assert_eq!(
                both(quoted),
                Hooked::Present(vec![program.clone()], MORE.to_vec()),
                "{quoted}"
            );
        }
        assert_eq!(
            look(&settings("yonda hook", r#""${HOME}/my bin/yonda" hook"#)),
            Hooked::Present(vec![on_path.clone(), program], MORE.to_vec())
        );
        // What a shell takes as it is written leads nowhere.
        for literal in [
            "'${HOME}/my bin/yonda' hook",
            "'$HOME/my bin/yonda' hook",
            r#""~/my bin/yonda" hook"#,
            r#""\$HOME/my bin/yonda" hook"#,
            r#""$HOME/my\ bin/yonda" hook"#,
        ] {
            assert_eq!(both(literal), Hooked::NotFound, "{literal}");
        }
        for strange in [
            r#"bash -lc "yonda hook""#,
            "TOKEN=secret yonda hook",
            "$BIN/yonda hook",
            "$HOMES/yonda hook",
            "~ann/bin/yonda hook",
            "bin/yonda hook",
            "yonda hook --help",
            "yonda hook >/dev/null",
            "yonda hook>/dev/null",
            "yonda hook; exit 1",
            "yonda hook 2>/dev/null>/dev/null",
            "yonda hook 2>/dev/null&",
            "yonda hook 2>",
            "yonda hook 2> &",
        ] {
            assert_eq!(both(strange), Hooked::Unfamiliar, "{strange}");
        }
        fs::remove_file(on_path).unwrap();
        assert_eq!(both("yonda hook"), Hooked::NotOnPath);
    }

    #[test]
    fn entries_that_are_not_run_do_not_count() {
        let scratch = Scratch::new("not-run");
        let around = scratch.around();
        scratch.program("bin/yonda");
        let of = |change: fn(&mut Value)| {
            let mut settings = serde_json::from_str(&settings("yonda hook", "yonda hook")).unwrap();
            change(&mut settings);
            judge(&settings, false, &around)
        };
        assert!(matches!(of(|_| {}), Hooked::Present(..)));
        assert_eq!(of(|all| all["disableAllHooks"] = true.into()), Hooked::Off);
        assert!(matches!(
            of(|all| all["disableAllHooks"] = false.into()),
            Hooked::Present(..)
        ));
        let resume = |event: &'static str| move |all: &mut Value| all["hooks"][event][1]["matcher"] = "resume".into();
        let mut only_some = serde_json::from_str(&settings("yonda hook", "yonda hook")).unwrap();
        resume("Stop")(&mut only_some);
        assert!(
            matches!(judge(&only_some, false, &around), Hooked::Present(..)),
            "a Stop has no matcher"
        );
        resume("SessionStart")(&mut only_some);
        assert_eq!(judge(&only_some, false, &around), Hooked::Unfamiliar);
        assert_eq!(
            of(|all| all["hooks"]["Stop"][1]["hooks"][0]["type"] = "prompt".into()),
            Hooked::Unfamiliar
        );
        for (key, value) in [
            ("timeout", "10".into()),
            ("timeout", 0.into()),
            ("if", "Bash(ls)".into()),
        ] {
            let mut dropped: Value = serde_json::from_str(&settings("yonda hook", "yonda hook")).unwrap();
            dropped["hooks"]["SessionStart"][1]["hooks"][0][key] = value;
            assert_eq!(judge(&dropped, false, &around), Hooked::Unfamiliar, "{key}");
        }
    }

    #[test]
    fn the_agents_read_their_files_differently() {
        let scratch = Scratch::new("agents");
        let around = scratch.around();
        scratch.program("bin/yonda");
        let mut all: Value = serde_json::from_str(&settings("yonda hook", "yonda hook")).unwrap();
        assert!(matches!(judge(&all, false, &around), Hooked::Present(..)));
        assert_eq!(
            judge(&all, true, &around),
            Hooked::NotAccepted,
            "it has permissions, too"
        );
        all.as_object_mut().unwrap().remove("permissions");
        assert!(matches!(judge(&all, true, &around), Hooked::Present(..)));

        for event in EVENTS {
            let hook = &mut all["hooks"][event][1]["hooks"][0];
            hook["command"] = "yonda".into();
            hook["args"] = serde_json::json!(["hook"]);
        }
        assert!(matches!(judge(&all, false, &around), Hooked::Present(..)));
        assert_eq!(judge(&all, true, &around), Hooked::Unfamiliar, "Codex has no such form");
    }

    #[test]
    fn the_entries_that_came_later_may_be_missing_and_not_be_broken() {
        let scratch = Scratch::new("later");
        let around = scratch.around();
        let program = scratch.program("bin/yonda");
        let with = |more: Value| {
            let mut all: Value = serde_json::from_str(&settings("yonda hook", "yonda hook")).unwrap();
            all.as_object_mut().unwrap().remove("permissions");
            all["hooks"]
                .as_object_mut()
                .unwrap()
                .extend(more.as_object().unwrap().clone());
            all
        };
        let group = |matcher: &str, command: &str| serde_json::json!([{ "matcher": matcher, "hooks": [{ "type": "command", "command": command, "timeout": 10 }] }]);
        let present = |absent: &[&'static str]| Hooked::Present(vec![program.clone()], absent.to_vec());

        let old = with(serde_json::json!({}));
        assert_eq!(judge(&old, false, &around), present(&MORE));
        assert_eq!(
            judge(&old, true, &around),
            present(&MORE[1..]),
            "Codex does not ask that way"
        );
        let all = with(serde_json::json!({
            "PreToolUse": group("AskUserQuestion", "yonda hook"),
            "PermissionRequest": group("", "yonda hook"),
            "UserPromptSubmit": group("", "yonda hook"),
            "PostToolUse": group("", "yonda hook"),
        }));
        assert_eq!(judge(&all, false, &around), present(&[]));
        assert_eq!(judge(&all, true, &around), present(&[]));

        for matcher in ["", "*", "Bash|AskUserQuestion", "Ask.*"] {
            let asks = with(serde_json::json!({ "PreToolUse": group(matcher, "yonda hook") }));
            assert_eq!(judge(&asks, false, &around), present(&MORE[1..]), "{matcher}");
        }
        let other = with(serde_json::json!({ "PreToolUse": group("Bash", "yonda hook") }));
        assert_eq!(judge(&other, false, &around), present(&MORE));
        // What is there has to work.
        let broken = with(serde_json::json!({ "PermissionRequest": group("", "/nowhere/yonda hook") }));
        assert_eq!(judge(&broken, false, &around), Hooked::NotFound);
        let only = serde_json::json!({ "hooks": { "PermissionRequest": group("", "yonda hook") } });
        assert_eq!(judge(&only, false, &around), Hooked::Missing("Stop"));
    }
}
