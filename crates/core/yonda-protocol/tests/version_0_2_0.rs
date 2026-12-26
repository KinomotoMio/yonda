//! What version 0.2.0 makes of what this version writes, and the reverse. The shapes below are
//! copied from its source (tag `v0.2.0`) and stay as they are: it is in use.

use yonda_protocol::HostMessage;
use yonda_protocol::attach::{ClientMessage, Clipboard, InputEvent, ServerMessage, WindowInfo, refusal};
use yonda_protocol::call::{Answer, Kept, Verdict, decode, encode};
use yonda_protocol::notice::{Notice, NoticeAbout};

mod then {
    use serde::{Deserialize, Serialize};

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct Page {
        pub port: u16,
        pub connect_host: String,
        pub path: String,
    }

    #[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct Caller {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub agent: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub task: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub session: Option<String>,
    }

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct Call {
        pub number: u32,
        pub at: u64,
        pub question: String,
        pub page: Page,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub project: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub served_from: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub caller: Option<Caller>,
    }

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub enum Verdict {
        Good,
        Said,
        SetAside,
    }

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct Seen {
        pub path: String,
        pub width: u32,
        pub height: u32,
    }

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct Pointed {
        pub selector: String,
        pub element: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub text: Option<String>,
        pub x: i32,
        pub y: i32,
        pub width: u32,
        pub height: u32,
    }

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct Answer {
        pub at: u64,
        pub verdict: Verdict,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub words: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub seen: Option<Seen>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub pointed: Option<Pointed>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub picture: Option<String>,
    }

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    #[serde(tag = "reason", rename_all = "camelCase")]
    pub enum Closed {
        Withdrawn,
        Replaced { by: u32 },
    }

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct Kept {
        pub call: Call,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub answer: Option<Answer>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub closed: Option<Closed>,
        #[serde(default)]
        pub taken: bool,
        #[serde(default)]
        pub waited: bool,
    }

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "lowercase")]
    pub enum Kind {
        Hello,
        Snapshot,
        Calls,
        Ping,
    }

    /// What a host says to a client that is shown its windows, as far as it is tested here.
    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    #[serde(tag = "type", rename_all = "camelCase")]
    pub enum ServerMessage {
        Windows { windows: Vec<WindowInfo> },
        Error { message: String },
    }

    /// What a client says to a host it is shown a window of, as far as it is tested here.
    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    #[serde(tag = "type", rename_all = "camelCase")]
    pub enum ClientMessage {
        Input { event: InputEvent },
    }

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    #[serde(tag = "kind", rename_all = "camelCase")]
    pub enum InputEvent {
        Clipboard { clipboard: Clipboard },
    }

    #[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
    pub struct Clipboard {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub text: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub png: Option<String>,
    }

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    pub struct WindowInfo {
        pub id: u32,
        pub title: String,
        pub app: String,
        pub width: u32,
        pub height: u32,
        #[serde(default)]
        pub kind: WindowKind,
    }

    #[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub enum WindowKind {
        #[default]
        Window,
        Display,
    }

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    pub struct ListeningPort {
        pub port: u16,
        #[serde(rename = "connectHost")]
        pub connect_host: String,
        pub pid: i32,
        pub process: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub cwd: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub project: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        pub worktree: bool,
    }

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    pub struct HostMessage {
        #[serde(rename = "type")]
        pub kind: Kind,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub version: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub hostname: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub ports: Option<Vec<ListeningPort>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub calls: Option<Vec<Kept>>,
    }
}

/// A call with everything there is to a call that has a page, answered with everything.
const FULL: &str = r##"{"call":{"number":7,"at":5,"question":"Which one?","wants":"hands","about":"Two sidebars.",
    "options":["A","B"],"page":{"port":5173,"connectHost":"::1","path":"/a"},
    "marks":[{"selector":"#buy","note":"Two lines"}],
    "versions":[{"name":"A","page":{"port":5173,"connectHost":"::1","path":"/a"},"servedFrom":"/shop"}],
    "window":"Simulator","project":"shop","caller":{"agent":"Codex","session":"s"}},
    "answer":{"at":6,"verdict":"said","words":"wider","chosen":"A","cannot":true,
    "replies":[{"mark":1,"verdict":"good"}],"missing":[2]},"taken":true,"waited":false,"later":9}"##;
const WITHOUT_A_PAGE: &str = r#"{"call":{"number":8,"at":5,"question":"Delete the old data, or keep it?"}}"#;

fn kept(text: &str) -> Kept {
    decode(text).expect("this version reads it")
}

#[test]
fn an_older_client_keeps_every_call_with_a_page_when_others_have_none() {
    let line = HostMessage::calls(vec![kept(WITHOUT_A_PAGE), kept(FULL)]).encoded_line();
    let read: then::HostMessage = serde_json::from_str(&line).expect("0.2.0 reads the message");
    let calls = read.calls.unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!((calls[0].call.number, calls[0].call.page.port), (7, 5173));
    let answer = calls[0].answer.as_ref().unwrap();
    assert_eq!(
        (&answer.verdict, answer.words.as_deref()),
        (&then::Verdict::Said, Some("wider"))
    );

    // Together, as the reason for all this, it would have lost both.
    let together = format!(r#"{{"type":"calls","calls":[{WITHOUT_A_PAGE},{FULL}]}}"#);
    assert!(serde_json::from_str::<then::HostMessage>(&together).is_err());

    // This version has them all.
    let both = HostMessage::decode(line.trim_end()).unwrap().every_call();
    assert_eq!(both, [kept(WITHOUT_A_PAGE), kept(FULL)]);
}

#[test]
fn an_older_client_skips_the_line_with_notices_and_no_other() {
    let notice = Notice {
        id: "a".to_string(),
        session: "s".to_string(),
        at: 1,
        about: NoticeAbout::Stopped,
        words: None,
        options: Vec::new(),
        project: None,
        agent: None,
        app: None,
    };
    let line = HostMessage::notices(vec![notice.clone()]).encoded_line();
    assert!(!line.trim_end().contains('\n'));
    // It goes on with the next line after one it cannot read.
    assert!(serde_json::from_str::<then::HostMessage>(&line).is_err());
    assert_eq!(
        HostMessage::decode(line.trim_end()).unwrap().notices,
        Some(vec![notice])
    );
    let listens = HostMessage {
        listens: true,
        ..HostMessage::hello(None)
    };
    for line in [HostMessage::ping(), HostMessage::hello(None), listens].map(|message| message.encoded_line()) {
        assert!(serde_json::from_str::<then::HostMessage>(&line).is_ok(), "{line}");
    }
}

#[test]
fn an_older_host_is_heard_as_before() {
    let call = r#"{"number":3,"at":1,"question":"Good?","page":{"port":5173,"connectHost":"::1","path":"/"},"servedFrom":"/x"}"#;
    let line = format!(
        r#"{{"type":"calls","calls":[{{"call":{call},"answer":{{"at":2,"verdict":"setAside"}},"taken":false,"waited":true}}]}}"#
    );
    let then: then::HostMessage = serde_json::from_str(&line).unwrap();
    assert_eq!(serde_json::to_string(&then).unwrap(), line, "as 0.2.0 writes it");

    let now = HostMessage::decode(&line).unwrap();
    assert_eq!((now.asks.as_ref(), now.notices.as_ref()), (None, None));
    let all = now.every_call();
    assert_eq!(all[0].call.page.as_ref().unwrap().port, 5173);
    assert_eq!(all[0].answer.as_ref().unwrap().verdict, Verdict::SetAside);
    // Nothing is added to what is as it was.
    assert_eq!(encode(&all[0].call), call);
}

#[test]
fn files_are_read_across_versions() {
    let full = kept(FULL);
    let call: then::Call = serde_json::from_str(&encode(&full.call)).expect("0.2.0 reads call.json");
    assert_eq!(call.question, "Which one?");
    let answer = encode(full.answer.as_ref().unwrap());
    assert!(serde_json::from_str::<then::Answer>(&answer).is_ok(), "{answer}");
    // It passes over a call it cannot read, as if there were none.
    assert!(serde_json::from_str::<then::Call>(&encode(&kept(WITHOUT_A_PAGE).call)).is_err());

    let old: Answer = decode(r#"{"at":1,"verdict":"said","words":"slower"}"#).unwrap();
    assert!(old.window_picture.is_none());
    assert_eq!((old.chosen, old.cannot, old.replies.len()), (None, false, 0));
}

#[test]
fn the_window_mark_is_optional_and_the_picture_survives_without_it() {
    let message = r#"{"at":2,"verdict":"said","words":"Here","windowPicture":{"width":960,"height":540,"mark":{"x":30,"y":11,"width":1,"height":1}},"picture":"picture.png"}"#;
    let answer: Answer = decode(message).unwrap();
    assert_eq!(answer.window_picture.unwrap().mark.unwrap().x, 30);
    assert_eq!(encode(&answer), message);
    let old: then::Answer = serde_json::from_str(message).unwrap();
    assert_eq!(old.picture.as_deref(), Some("picture.png"));
    assert_eq!(old.words.as_deref(), Some("Here"));
}

#[test]
fn what_a_later_version_adds_costs_only_itself() {
    let line = format!(
        r#"{{"type":"calls","calls":[{FULL},{{"call":{{"number":9}}}}],"asks":[{{"from":"the future"}},{WITHOUT_A_PAGE}]}}"#
    );
    let numbers: Vec<u32> = HostMessage::decode(&line)
        .unwrap()
        .every_call()
        .iter()
        .map(|kept| kept.call.number)
        .collect();
    assert_eq!(numbers, [8, 7]);
    let line = r#"{"type":"notices","notices":[{"id":"a","session":"s","at":1,"about":"dreams"},{"id":3}]}"#;
    let notices = HostMessage::decode(line).unwrap().notices.unwrap();
    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0].about, NoticeAbout::Unknown);
}

#[test]
fn the_windows_of_a_locked_host_are_listed_by_an_older_client_too() {
    let windows = vec![WindowInfo {
        id: 7,
        title: "t".to_string(),
        app: "a".to_string(),
        bundle: None,
        width: 1,
        height: 2,
        kind: Default::default(),
        deeds: Vec::new(),
    }];
    let now = ServerMessage::Windows {
        windows: windows.clone(),
        locked: Some(true),
    };
    let then::ServerMessage::Windows { windows: then } =
        serde_json::from_slice(&now.encode()).expect("0.2.0 reads the list")
    else {
        panic!("0.2.0 reads something else");
    };
    assert_eq!((then.len(), then[0].id), (1, 7));

    let older = serde_json::to_vec(&then::ServerMessage::Windows { windows: then }).unwrap();
    let read = ServerMessage::decode(&older);
    assert_eq!(read, Some(ServerMessage::Windows { windows, locked: None }));
}

#[test]
fn a_window_that_can_be_closed_is_a_window_like_any_other_to_an_older_client() {
    let window = |deeds| WindowInfo {
        id: 7,
        title: "t".to_string(),
        app: "a".to_string(),
        bundle: None,
        width: 1,
        height: 2,
        kind: Default::default(),
        deeds,
    };
    let list = |deeds| ServerMessage::Windows {
        windows: vec![window(deeds)],
        locked: None,
    };
    let now = list(vec!["close".to_string(), "quit".to_string()]);
    let read: then::ServerMessage = serde_json::from_slice(&now.encode()).expect("0.2.0 reads the list");
    // As 0.2.0 writes the same one: nothing says that it could be closed there, so it is never
    // asked to, which it would pass over in silence.
    let older = serde_json::to_vec(&read).unwrap();
    assert_eq!(ServerMessage::decode(&older), Some(list(Vec::new())));
    let act = ClientMessage::Act {
        window: 7,
        app: "a".to_string(),
        what: "close".to_string(),
        sure: false,
    };
    assert!(serde_json::from_slice::<then::ClientMessage>(&act.encode()).is_err());
}

#[test]
fn a_refusal_with_a_code_is_a_sentence_to_an_older_client_and_the_reverse() {
    let message = "Yonda is not allowed to control this Mac yet. Allow it in System Settings.".to_string();
    let now = ServerMessage::Error {
        message: message.clone(),
        code: Some(refusal::NO_CONTROL.to_string()),
    };
    let read: then::ServerMessage = serde_json::from_slice(&now.encode()).expect("0.2.0 reads the refusal");
    assert_eq!(
        read,
        then::ServerMessage::Error {
            message: message.clone()
        }
    );
    let older = serde_json::to_vec(&read).unwrap();
    assert_eq!(
        ServerMessage::decode(&older),
        Some(ServerMessage::Error { message, code: None })
    );

    // The three sentences as 0.2.0 has them.
    for (sentence, code) in [
        (
            "Yonda is not allowed to control this Mac yet. Allow it in System Settings → Privacy & Security → Accessibility.",
            Some("noControl"),
        ),
        (
            "Yonda is not allowed to see this Mac's screen yet. Allow it in System Settings → Privacy & Security → Screen & \
             System Audio Recording, then restart it.",
            Some("noScreen"),
        ),
        (
            "studio is not sharing its windows. Open Yonda there and switch on sharing in its settings.",
            Some("notSharing"),
        ),
        ("that window is no longer open", None),
    ] {
        assert_eq!(refusal::of_0_2_0(sentence), code, "{sentence}");
    }
}

#[test]
fn an_older_host_is_given_the_paths_of_files_as_text() {
    let clipboard = |files| Clipboard {
        text: Some("/a\n/b".to_string()),
        png: None,
        files,
    };
    let paste = |files| ClientMessage::Input {
        event: InputEvent::Clipboard {
            clipboard: clipboard(files),
        },
    };
    let now = paste(vec!["/a".to_string(), "/b".to_string()]);
    let then::ClientMessage::Input {
        event: then::InputEvent::Clipboard { clipboard: read },
    } = serde_json::from_slice(&now.encode()).expect("0.2.0 reads the clipboard");
    assert_eq!((read.text.as_deref(), read.png.as_ref()), (Some("/a\n/b"), None));
    assert_eq!(ClientMessage::decode(&now.encode()), Some(now));

    // From an older client there are none, and this version adds nothing to one without.
    let older = serde_json::to_vec(&then::ClientMessage::Input {
        event: then::InputEvent::Clipboard { clipboard: read },
    })
    .unwrap();
    assert_eq!(ClientMessage::decode(&older), Some(paste(Vec::new())));
    assert_eq!(paste(Vec::new()).encode(), older);
}

#[test]
fn a_port_that_can_be_stopped_is_a_port_like_any_other_to_an_older_client() {
    let port = yonda_protocol::ListeningPort {
        port: 5173,
        connect_host: "::1".to_string(),
        pid: 7,
        process: "node".to_string(),
        cwd: Some("/x/shop".to_string()),
        project: Some("shop".to_string()),
        worktree: true,
        started: Some(1_766_000_000_123_456),
        agent: Some("Codex".to_string()),
    };
    let line = HostMessage::snapshot(vec![port.clone()]).encoded_line();
    assert_eq!(
        HostMessage::decode(line.trim_end()).unwrap().ports,
        Some(vec![port.clone()])
    );
    let read: then::HostMessage = serde_json::from_str(&line).expect("0.2.0 reads the message");
    let then = &read.ports.as_ref().unwrap()[0];
    assert_eq!((then.port, then.pid, then.worktree), (5173, 7, true));

    // As 0.2.0 writes the same one: nothing says that it could be stopped there.
    let old = HostMessage::decode(&serde_json::to_string(&read).unwrap()).unwrap();
    let without = yonda_protocol::ListeningPort {
        started: None,
        agent: None,
        ..port
    };
    assert_eq!(old.ports, Some(vec![without]));
}
