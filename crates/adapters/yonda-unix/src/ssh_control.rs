//! Drives the system `ssh` through one multiplexed connection (a ControlMaster).
//!
//! Everything Yonda sends to the host rides on this connection, so the user's own
//! `~/.ssh/config` — keys, jump hosts, `ProxyCommand` — decides how the host is reached.
//! Yonda itself never opens a socket to the host.

use std::os::unix::fs::DirBuilderExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::time::Duration;

use yonda_client::{Forward, PortForwarder};

use crate::limited::{self, Ran};
use crate::ports::answers_here;
use crate::system;

/// A connection that is lost without a word is noticed after a quarter of a minute.
const SIGNS_OF_LIFE: [&str; 4] = ["-o", "ServerAliveInterval=5", "-o", "ServerAliveCountMax=3"];

/// For reading its configuration. That may run a command of the person's.
const READING_LIMIT: Duration = Duration::from_secs(5);

/// What a short `ssh` invocation left behind.
pub struct RunResult {
    pub status: i32,
    pub stdout: String,
    pub stderr: String,
}

#[derive(Debug, Clone)]
pub struct SshControl {
    pub host: String,
    pub extra_args: Vec<String>,
    pub control_path: PathBuf,
}

impl SshControl {
    /// A Unix socket address holds 104 bytes including the terminator, and ssh appends a
    /// 17-character temporary suffix while creating the socket.
    pub const MAX_CONTROL_PATH_LENGTH: usize = 104 - 1 - 17;

    pub fn new(host: &str, extra_args: &[String], state_directory: &Path) -> Self {
        // The name is a short hash because Unix socket paths are tightly limited.
        let mut key = host.to_string();
        for arg in extra_args {
            key.push('\u{1F}');
            key.push_str(arg);
        }
        SshControl {
            host: host.to_string(),
            extra_args: extra_args.to_vec(),
            control_path: state_directory.join(format!("cm-{:x}", fnv1a(&key))),
        }
    }

    /// The same, for a program that cannot be interrupted at a terminal: a machine that does not
    /// answer is given up on after ten seconds, unless the person's own settings say how long to
    /// wait. ssh keeps the first value it is given, so this comes after their arguments. It would
    /// come before their configuration, which is therefore asked. Takes as long as ssh does to
    /// read that.
    pub fn giving_up(mut self) -> Self {
        let mut ssh = Command::new("ssh");
        ssh.args(&self.extra_args).args(["-G", &self.host]);
        if let Ran::Ended { status: 0, output, .. } = limited::run(&ssh, READING_LIMIT)
            && waits_for_ever(&String::from_utf8_lossy(&output))
        {
            self.extra_args.extend(["-o", "ConnectTimeout=10"].map(String::from));
        }
        self
    }

    /// `$YONDA_HOME`, or `~/.yonda`.
    pub fn default_state_directory() -> PathBuf {
        system::state_directory()
    }

    pub fn prepare_state_directory(&self) -> Result<(), String> {
        if self.control_path.as_os_str().len() > Self::MAX_CONTROL_PATH_LENGTH {
            return Err(format!(
                "{} is too long for a control socket; set YONDA_HOME to a shorter directory",
                self.control_path.display()
            ));
        }
        let directory = self.control_path.parent().unwrap_or(Path::new("/"));
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(directory)
            .map_err(|error| error.to_string())
    }

    /// Arguments for the long-lived master connection that also runs `remote_command`.
    pub fn master_arguments(&self, remote_command: &str) -> Vec<String> {
        let mut arguments = self.extra_args.clone();
        arguments.extend(["-M", "-S"].map(String::from));
        arguments.push(self.control_path_text());
        arguments.extend(["-o", "ControlPersist=no"].map(String::from));
        arguments.extend(SIGNS_OF_LIFE.map(String::from));
        arguments.push("-T".to_string());
        arguments.push(self.host.clone());
        arguments.push(remote_command.to_string());
        arguments
    }

    /// Arguments for a one-off command that reuses the master when it is up and connects
    /// normally when it is not.
    pub fn session_arguments(&self, remote_command: &str) -> Vec<String> {
        let mut arguments = self.extra_args.clone();
        arguments.extend(["-o", "ControlMaster=no", "-o"].map(String::from));
        arguments.push(format!("ControlPath={}", self.control_path_text()));
        arguments.push("-T".to_string());
        arguments.push(self.host.clone());
        arguments.push(remote_command.to_string());
        arguments
    }

    /// The same for a command that is silent until it is done and somebody waits for. Over a
    /// connection of its own ssh would not notice that it is lost, and wait on: it is to ask, as
    /// the master does.
    pub fn waiting_arguments(&self, remote_command: &str) -> Vec<String> {
        let mut arguments = self.extra_args.clone();
        arguments.extend(SIGNS_OF_LIFE.map(String::from));
        arguments.extend_from_slice(&self.session_arguments(remote_command)[self.extra_args.len()..]);
        arguments
    }

    /// Arguments for a command over a connection of its own that asks nothing, as the app
    /// makes one: whether that works is the question. ssh keeps the first value it is given,
    /// so these come before the person's. Of `-S` it keeps the last.
    pub fn fresh_arguments(host: &str, extra_args: &[String], remote_command: &str) -> Vec<String> {
        let own = [
            "BatchMode=yes",
            "ConnectTimeout=10",
            "ControlMaster=no",
            // Another connection may hold the ports of the person's forwards already.
            "ClearAllForwardings=yes",
        ];
        let mut arguments: Vec<_> = own.iter().flat_map(|own| ["-o", *own]).map(String::from).collect();
        arguments.extend_from_slice(extra_args);
        arguments.extend(["-S", "none", "-T", host, remote_command].map(String::from));
        arguments
    }

    pub fn is_master_alive(&self) -> bool {
        self.control("check", &[]).is_ok()
    }

    /// Removes a socket file left behind by a master that died without cleaning up.
    pub fn remove_stale_socket(&self) {
        if self.control_path.exists() && !self.is_master_alive() {
            let _ = std::fs::remove_file(&self.control_path);
        }
    }

    /// Closes the master connection, and with it every forward. False if there was none to ask.
    pub fn stop_master(&self) -> bool {
        self.control("exit", &[]).is_ok()
    }

    /// Runs `ssh -O <command>` against the master. `Err` carries ssh's explanation.
    fn control(&self, command: &str, more: &[String]) -> Result<(), String> {
        let mut arguments = self.extra_args.clone();
        arguments.extend([
            "-S".to_string(),
            self.control_path_text(),
            "-O".to_string(),
            command.to_string(),
        ]);
        arguments.extend_from_slice(more);
        arguments.push(self.host.clone());
        let result = Self::run(&arguments, Stdio::null());
        if result.status == 0 {
            return Ok(());
        }
        let message = result.stderr.trim();
        Err(if message.is_empty() {
            format!("ssh exited with status {}", result.status)
        } else {
            message.to_string()
        })
    }

    /// Runs `ssh` to completion. Meant for short commands with small output.
    pub fn run(arguments: &[String], stdin: Stdio) -> RunResult {
        match Command::new("ssh").args(arguments).stdin(stdin).output() {
            Ok(output) => RunResult {
                status: exit_code(output.status),
                stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
                stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            },
            Err(error) => RunResult {
                status: 127,
                stdout: String::new(),
                stderr: format!("could not start ssh: {error}"),
            },
        }
    }

    /// The same, for a command that reads `input` to its end.
    pub fn run_with(arguments: &[String], input: Vec<u8>) -> RunResult {
        let started = Command::new("ssh")
            .args(arguments)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .and_then(|mut ssh| {
                let mut stdin = ssh.stdin.take().expect("stdin is piped");
                // Beside the reading: a command that complains early is not to be waited for.
                let writing = std::thread::spawn(move || std::io::Write::write_all(&mut stdin, &input));
                let output = ssh.wait_with_output();
                let _ = writing.join();
                output
            });
        match started {
            Ok(output) => RunResult {
                status: exit_code(output.status),
                stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
                stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            },
            Err(error) => RunResult {
                status: 127,
                stdout: String::new(),
                stderr: format!("could not start ssh: {error}"),
            },
        }
    }

    fn control_path_text(&self) -> String {
        self.control_path.to_string_lossy().into_owned()
    }
}

impl PortForwarder for SshControl {
    fn add(&self, forward: &Forward) -> Result<(), String> {
        // ssh is content with either of the two addresses `localhost` has, and may take one
        // from under a server that listens on every address. A browser would then show one
        // machine's page or the other's, whichever address it tried.
        if answers_here(forward.local_port) {
            return Err(format!("port {} is in use on this machine", forward.local_port));
        }
        self.control("forward", &["-L".to_string(), forward_spec(forward)])
    }

    fn cancel(&self, forward: &Forward) {
        let _ = self.control("cancel", &["-L".to_string(), forward_spec(forward)]);
    }
}

/// Whether what `ssh -G` prints leaves it to the system when to give up, which is after more than
/// a minute.
fn waits_for_ever(settings: &str) -> bool {
    settings.lines().any(|line| line.trim_end() == "connecttimeout none")
}

/// The `-L` argument OpenSSH expects for a forward.
pub fn forward_spec(forward: &Forward) -> String {
    if forward.connect_host.contains(':') {
        format!(
            "{}:[{}]:{}",
            forward.local_port, forward.connect_host, forward.remote_port
        )
    } else {
        format!(
            "{}:{}:{}",
            forward.local_port, forward.connect_host, forward.remote_port
        )
    }
}

/// The exit status as a shell would report it: 128 + the signal number when killed by one.
pub(crate) fn exit_code(status: ExitStatus) -> i32 {
    status.code().unwrap_or_else(|| 128 + status.signal().unwrap_or(0))
}

pub(crate) fn fnv1a(text: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_forward_to_a_version_6_address_is_bracketed() {
        assert_eq!(
            forward_spec(&Forward::new(3000, "127.0.0.1", 3000)),
            "3000:127.0.0.1:3000"
        );
        assert_eq!(forward_spec(&Forward::new(5173, "::1", 15173)), "15173:[::1]:5173");
    }

    #[test]
    fn control_path_fits_in_a_unix_socket_address() {
        let state = Path::new("/Users/someone/.yonda");
        let control = SshControl::new(&"very-long-host-name.".repeat(20), &[], state);
        assert!(control.control_path.as_os_str().len() <= SshControl::MAX_CONTROL_PATH_LENGTH);
        assert_ne!(control.control_path, SshControl::new("other", &[], state).control_path);
    }

    #[test]
    fn the_master_is_recognisable_by_its_arguments() {
        let extra = ["-F".to_string(), "/tmp/config".to_string()];
        let control = SshControl::new("pro", &extra, Path::new("/s"));
        let arguments = control.master_arguments("true").join(" ");
        let path = control.control_path.display();
        assert!(
            arguments.starts_with(&format!("-F /tmp/config -M -S {path} ")),
            "{arguments}"
        );
        assert!(arguments.ends_with(" -T pro true"), "{arguments}");
    }

    #[test]
    fn who_does_not_answer_is_given_up_on_unless_the_person_says_when() {
        let state = std::env::temp_dir().join(format!("yonda-patience-{}", std::process::id()));
        std::fs::create_dir_all(&state).unwrap();
        let config = state.join("config");
        std::fs::write(
            &config,
            "Host patient\n  ConnectTimeout 90\nHost *\n  ServerAliveInterval 7\n",
        )
        .unwrap();
        let mut extra = vec!["-F".to_string(), config.display().to_string()];
        let arguments = |host: &str, extra: &[String]| {
            let plain = SshControl::new(host, extra, &state);
            let control = plain.clone().giving_up();
            // It is the connection of `yonda up` all the same.
            assert_eq!(control.control_path, plain.control_path);
            control.master_arguments("true").join(" ")
        };
        let limited = " -o ConnectTimeout=10 -M ";
        assert!(arguments("pro", &extra).contains(limited));
        assert!(!arguments("patient", &extra).contains("ConnectTimeout"));
        extra.extend(["-o", "ConnectTimeout=3"].map(String::from));
        assert!(!arguments("pro", &extra).contains(limited));
        assert!(
            !SshControl::new("pro", &[], &state)
                .master_arguments("true")
                .join(" ")
                .contains("ConnectTimeout")
        );
        let _ = std::fs::remove_dir_all(state);
    }

    #[test]
    fn a_command_that_is_waited_for_notices_that_the_connection_is_lost() {
        let extra = ["-F".to_string(), "/tmp/config".to_string()];
        let control = SshControl::new("pro", &extra, Path::new("/s"));
        let path = control.control_path.display();
        assert_eq!(
            control.waiting_arguments("true").join(" "),
            format!(
                "-F /tmp/config -o ServerAliveInterval=5 -o ServerAliveCountMax=3 \
                 -o ControlMaster=no -o ControlPath={path} -T pro true"
            )
        );
    }

    #[test]
    fn a_fresh_connection_asks_nothing_whatever_the_person_adds() {
        let extra = ["-o".to_string(), "BatchMode=no".to_string()];
        assert_eq!(
            SshControl::fresh_arguments("pro", &extra, "true").join(" "),
            "-o BatchMode=yes -o ConnectTimeout=10 -o ControlMaster=no -o ClearAllForwardings=yes -o BatchMode=no -S none -T pro true"
        );
    }
}
