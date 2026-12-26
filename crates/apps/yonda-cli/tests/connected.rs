//! A hook and the watch commands that tell it about connections and route alerts.
#![cfg(target_os = "macos")]

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use yonda_protocol::{HostMessage, SIGN_OF_LIFE};

struct Host(PathBuf);

impl Host {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("yonda-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Host(path)
    }

    /// `yonda`, over SSH or not.
    fn yonda(&self, arguments: &[&str], is_over_ssh: bool) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_yonda"));
        command
            .args(arguments)
            .env_clear()
            .env("HOME", &self.0)
            .env("YONDA_HOME", self.0.join("state"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        if is_over_ssh {
            command.env("SSH_CONNECTION", "elsewhere");
        }
        command
    }

    /// A client that is connected, once the host has greeted it, and the greeting.
    fn watch(&self, stdin: Stdio, is_over_ssh: bool) -> (Watch, HostMessage) {
        let mut watch = Watch(
            self.yonda(&["host", "watch"], is_over_ssh)
                .stdin(stdin)
                .spawn()
                .unwrap(),
        );
        let mut output = BufReader::new(watch.0.stdout.take().unwrap());
        let mut line = String::new();
        output.read_line(&mut line).unwrap();
        // Somebody has to go on reading, or the command ends.
        std::thread::spawn(move || output.lines().for_each(drop));
        (watch, HostMessage::decode(&line).unwrap())
    }

    /// What the hook says into the conversation of an agent that stops, itself started over SSH.
    fn said(&self) -> String {
        let mut hook = self.yonda(&["hook"], true).spawn().unwrap();
        let event = format!(r#"{{"hook_event_name":"Stop","cwd":"{}"}}"#, self.0.display());
        hook.stdin.take().unwrap().write_all(event.as_bytes()).unwrap();
        String::from_utf8(hook.wait_with_output().unwrap().stdout).unwrap()
    }

    fn falls_silent(&self) -> bool {
        (0..50).any(|_| {
            std::thread::sleep(Duration::from_millis(100));
            self.said().is_empty()
        })
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Watch(Child);

impl Drop for Watch {
    fn drop(&mut self) {
        // Killed, it has no chance to say that it ends.
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn a_client_that_gives_no_signs_counts_until_its_command_is_killed() {
    let host = Host::new("old-client");
    assert_eq!(
        host.said(),
        "",
        "nobody is connected, though the agent was started over SSH"
    );
    // What `ssh` with nothing to send, as version 0.2.0 runs it, comes to here.
    let (watch, _) = host.watch(Stdio::null(), true);
    assert!(host.said().contains("connected from another device"));
    let (other, _) = host.watch(Stdio::null(), true);
    drop(watch);
    assert!(!host.said().is_empty(), "another is still connected");
    drop(other);
    assert_eq!(host.said(), "");
}

#[test]
fn a_client_that_gave_a_sign_is_gone_once_its_connection_is() {
    let host = Host::new("new-client");
    let (mut watch, hello) = host.watch(Stdio::piped(), true);
    assert!(hello.listens);
    watch.0.stdin.as_mut().unwrap().write_all(SIGN_OF_LIFE).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    assert!(!host.said().is_empty());
    watch.0.stdin.take();
    assert!(host.falls_silent());
    assert!(watch.0.try_wait().unwrap().is_none(), "the command still runs");
}

#[test]
fn the_command_run_on_the_machine_itself_is_nobody_elsewhere() {
    let host = Host::new("no-client");
    let (_watch, hello) = host.watch(Stdio::null(), false);
    assert!(!hello.listens);
    assert_eq!(host.said(), "");
}

#[test]
fn a_local_opt_in_and_an_opt_out_even_while_connected() {
    let host = Host::new("reminder-settings");
    let directory = host.0.join("state");
    std::fs::create_dir_all(&directory).unwrap();
    let file = directory.join("alerts.json");
    std::fs::write(&file, r#"{"reminders":"always"}"#).unwrap();
    assert!(host.said().contains("only they can settle"));
    let (_watch, _) = host.watch(Stdio::null(), true);
    std::fs::write(&file, r#"{"reminders":"never"}"#).unwrap();
    assert!(host.said().is_empty());
}

#[test]
fn two_viewers_handoff_without_a_change_to_the_list_of_calls() {
    use std::sync::mpsc::{Receiver, channel};
    let host = Host::new("alert-recipients");
    let open = || {
        let mut watch = Watch(
            host.yonda(&["host", "watch", "--interval", "0.2"], true)
                .spawn()
                .unwrap(),
        );
        let output = BufReader::new(watch.0.stdout.take().unwrap());
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            for line in output.lines().map_while(Result::ok) {
                if let Some(flag) = HostMessage::decode(&line).and_then(|m| m.notify)
                    && tx.send(flag).is_err()
                {
                    break;
                }
            }
        });
        (watch, rx)
    };
    let next = |rx: &Receiver<bool>| rx.recv_timeout(Duration::from_secs(8)).unwrap();
    let (mut first, a) = open();
    assert!(!next(&a)); // greeting
    let idle = br#"{"device":"one","label":"One","available":true,"idle":30}
"#;
    let input = first.0.stdin.as_mut().unwrap();
    input.write_all(&idle[..8]).unwrap();
    input.write_all(&idle[8..]).unwrap();
    assert!(next(&a));
    let (mut second, b) = open();
    assert!(!next(&b));
    writeln!(
        second.0.stdin.as_mut().unwrap(),
        r#"{{"device":"two","label":"Two","available":true,"idle":0,"interaction":0}}"#
    )
    .unwrap();
    assert!(next(&b));
    assert!(!next(&a));
    let file = host.0.join("state/alerts.json");
    std::fs::write(&file, r#"{"destination":"one"}"#).unwrap();
    assert!(next(&a));
    assert!(!next(&b));
    std::fs::write(&file, r#"{"destination":"all"}"#).unwrap();
    assert!(next(&b));
    std::fs::write(&file, r#"{"destination":"auto"}"#).unwrap();
    assert!(!next(&a));
    drop(second);
    assert!(next(&a));
}
