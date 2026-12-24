//! `yonda close`: closes a window of the host, or quits its application. Asked of the program that
//! shares the windows there, because a command over SSH may not do it itself.

use yonda_protocol::attach::{ActCame, CLOSE, QUIT, WindowInfo, WindowKind};

use crate::support::{fail, say};
use crate::window_commands::{Connection, Event};

pub fn run(host: &str, number: u32, quit: bool, sure: bool, ssh_args: &[String], remote_yonda: Option<&str>) {
    let what = if quit { QUIT } else { CLOSE };
    let connection = Connection::open(host, ssh_args, remote_yonda);
    connection.send(connection.client.list());
    let mut is_locked = false;
    let windows = loop {
        match connection.next() {
            Event::Locked(locked) => is_locked = locked,
            Event::Windows(windows) => break windows,
            _ => {}
        }
    };
    let Some(window) = windows.iter().find(|window| window.id == number) else {
        connection.client.disconnect();
        return say(&format!("There is no window {number} there. Nothing was closed."));
    };
    if let Some(why) = refusal(window, what, is_locked) {
        fail(&why, 1);
    }
    connection.send(connection.client.act(number, window.application(), what, sure));
    let (came, message) = loop {
        if let Event::Acted(about, came, message) = connection.next()
            && about == number
        {
            break (came, message);
        }
    };
    connection.client.disconnect();
    let said = sentence(&window.app, what, came, message.as_deref());
    match came {
        ActCame::Done | ActCame::Gone => say(&said),
        _ => fail(&said, 1),
    }
}

/// Why the host is not even asked: it did not list the window with this.
fn refusal(window: &WindowInfo, what: &str, is_locked: bool) -> Option<String> {
    if window.kind == WindowKind::Display {
        return Some("That is a display and not a window.".to_string());
    }
    if is_locked {
        return Some("That Mac is locked. Nothing can be closed there until it is unlocked.".to_string());
    }
    if window.deeds.is_empty() {
        return Some("That Mac cannot do this: it has an older Yonda, or Yonda may not control it yet.".to_string());
    }
    let offered = window.deeds.iter().any(|deed| deed == what);
    (!offered).then(|| match what {
        QUIT => format!("Yonda does not quit {} from another machine.", window.app),
        _ => format!("Yonda cannot {what} this window."),
    })
}

/// `app` is the name people know it by.
fn sentence(app: &str, what: &str, came: ActCame, message: Option<&str>) -> String {
    let quits = what == QUIT;
    let why = message.map(|message| format!(" {message}")).unwrap_or_default();
    match came {
        ActCame::Done if quits => format!("{app} has quit."),
        ActCame::Done => format!("Closed the window of {app}."),
        ActCame::Asks if quits => format!("{app} asks something before it quits. Open its window to answer."),
        ActCame::Asks => format!("{app} asks something before it closes the window. Open the window to answer."),
        ActCame::Stays if quits => format!("{app} is still open.{why}"),
        ActCame::Stays => format!("The window of {app} is still open.{why}"),
        ActCame::Elsewhere => {
            format!("The window of {app} cannot be reached now: it is on another desktop there. Nothing was closed.")
        }
        ActCame::Gone => "That window is not there any more. Nothing was closed.".to_string(),
        ActCame::Agent => {
            let (who, more) = match message {
                Some(names) if names.contains(", ") => (names, "are"),
                Some(name) => (name, "is"),
                None => ("An agent", "is"),
            };
            let window = if quits { "" } else { ", in this window or another" };
            let done = if quits { "quit" } else { "closed" };
            format!("{who} {more} at work in {app}{window}. Nothing was {done}. With --sure it is done all the same.")
        }
        ActCame::Unknown => {
            format!("The host says something of the window of {app} that this version of yonda does not know.")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(deeds: &[&str], kind: WindowKind) -> WindowInfo {
        WindowInfo {
            id: 1,
            title: "t".into(),
            app: "Notes".into(),
            bundle: None,
            width: 1,
            height: 1,
            kind,
            deeds: deeds.iter().map(|deed| deed.to_string()).collect(),
        }
    }

    #[test]
    fn a_host_is_asked_only_for_what_it_offers() {
        let both = window(&[CLOSE, QUIT], WindowKind::Window);
        assert_eq!(refusal(&both, QUIT, false), None);
        let one = window(&[CLOSE], WindowKind::Window);
        assert_eq!(refusal(&one, CLOSE, false), None);
        let why = refusal(&one, QUIT, false).unwrap();
        assert_eq!(why, "Yonda does not quit Notes from another machine.");
        let none = window(&[], WindowKind::Window);
        assert!(refusal(&none, CLOSE, false).unwrap().contains("an older Yonda"));
        assert!(refusal(&none, CLOSE, true).unwrap().contains("locked"));
        let display = window(&[], WindowKind::Display);
        assert!(refusal(&display, CLOSE, false).unwrap().contains("display"));
    }

    #[test]
    fn an_agent_is_said_to_be_in_the_application_and_not_in_the_window() {
        let said = |what, names| sentence("Terminal", what, ActCame::Agent, Some(names));
        assert_eq!(
            said(CLOSE, "Codex"),
            "Codex is at work in Terminal, in this window or another. Nothing was closed. \
             With --sure it is done all the same."
        );
        assert!(
            said(QUIT, "Claude Code, Codex")
                .starts_with("Claude Code, Codex are at work in Terminal. Nothing was quit.")
        );
    }
}
