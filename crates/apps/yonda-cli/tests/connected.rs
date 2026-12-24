//! An agent's hook and the command a connected client runs here, as they are run: only while
//! somebody is connected is the agent reminded to call them.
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
