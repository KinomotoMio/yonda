//! Keeps a `MirrorSession` to one host alive over the system `ssh`: connects, feeds the
//! session what the host reports, and reconnects when the connection drops.

use std::convert::Infallible;
use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use yonda_protocol::{HostMessage, Kind};

use yonda_client::{MirrorEvent, MirrorSession};

use crate::shell::shell_quote;
use crate::ssh_control::{SshControl, exit_code};

#[derive(Debug, Clone, Default)]
pub struct Options {
    pub host: String,
    pub ssh_args: Vec<String>,
    /// Path of `yonda` on the host, when it is not somewhere it would be found.
    pub remote_yonda: Option<String>,
    pub include_all: bool,
    pub offset: u16,
}

/// Why the first connection could not be made. After one success, failures are retried.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    StateDirectory(String),
    AlreadyRunning,
    SshUnavailable(String),
    HostNotInstalled,
    ConnectFailed { status: i32 },
}

pub struct SystemSshMirror {
    options: Options,
    control: SshControl,
}

impl SystemSshMirror {
    pub fn new(options: Options) -> Self {
        let control = SshControl::new(&options.host, &options.ssh_args, &SshControl::default_state_directory());
        SystemSshMirror { options, control }
    }

    pub fn control(&self) -> &SshControl {
        &self.control
    }

    /// Closes the connection and every forward on it. Safe to call from another thread.
    pub fn stop(&self) {
        self.control.stop_master();
    }

    /// Runs until the process ends; returns only if the host could not be reached at all.
    /// `on_diagnostic` receives ssh's own messages and runs on another thread.
    pub fn run(
        &self,
        mut on_event: impl FnMut(MirrorEvent),
        on_diagnostic: impl Fn(&str) + Send + Sync + 'static,
    ) -> Result<Infallible, Failure> {
        self.control
            .prepare_state_directory()
            .map_err(Failure::StateDirectory)?;
        let arguments = if self.options.include_all {
            "host watch --all"
        } else {
            "host watch"
        };
        let remote_command = host_command(self.options.remote_yonda.as_deref(), arguments);
        let on_diagnostic = Arc::new(on_diagnostic);
        let mut ever_connected = false;
        let mut delay = Duration::from_secs(1);

        loop {
            self.control.remove_stale_socket();
            if self.control.control_path.exists() {
                return Err(Failure::AlreadyRunning);
            }

            let mut master = Command::new("ssh")
                .args(self.control.master_arguments(&remote_command))
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|error| Failure::SshUnavailable(error.to_string()))?;
            let output = master.stdout.take().expect("stdout is piped");
            let errors = master.stderr.take().expect("stderr is piped");
            let report = Arc::clone(&on_diagnostic);
            let diagnostics = std::thread::spawn(move || {
                for line in lines(errors) {
                    if !line.is_empty() && !is_forward_noise(&line) {
                        report(&line);
                    }
                }
            });

            let mut session = MirrorSession::new(&self.control, self.options.offset);
            let mut connected = false;
            for line in lines(output) {
                let Some(message) = HostMessage::decode(&line) else {
                    continue;
                };
                if message.kind == Kind::Hello {
                    connected = true;
                    ever_connected = true;
                    delay = Duration::from_secs(1);
                }
                session.handle(&message).into_iter().for_each(&mut on_event);
            }

            let status = master.wait().map(exit_code).unwrap_or(1);
            let _ = diagnostics.join();
            if !ever_connected {
                return Err(if status == 127 {
                    Failure::HostNotInstalled
                } else {
                    Failure::ConnectFailed { status }
                });
            }
            if connected {
                session.connection_lost().into_iter().for_each(&mut on_event);
            }
            on_event(MirrorEvent::Reconnecting { after: delay });
            std::thread::sleep(delay);
            delay = (delay * 2).min(Duration::from_secs(10));
        }
    }
}

/// Newline-terminated lines from a pipe, until the other end closes. Bytes that are not
/// UTF-8 are replaced, not treated as the end of the stream.
fn lines(source: impl std::io::Read) -> impl Iterator<Item = String> {
    let mut reader = BufReader::new(source);
    std::iter::from_fn(move || {
        let mut buffer = Vec::new();
        match reader.read_until(b'\n', &mut buffer) {
            Ok(0) | Err(_) => None,
            Ok(_) => Some(
                String::from_utf8_lossy(&buffer)
                    .trim_end_matches(['\n', '\r'])
                    .to_string(),
            ),
        }
    })
}

/// A `yonda` command for the host to run. Wrapped in `sh -c` so it works whatever the login
/// shell is; a non-interactive SSH session has a minimal PATH, hence the usual locations,
/// the last two being the copy that ships inside the Mac app.
pub(crate) fn host_command(remote_yonda: Option<&str>, arguments: &str) -> String {
    let script = match remote_yonda {
        Some(path) => format!("exec {} {arguments}", shell_quote(path)),
        None => format!(
            r#"for y in yonda "$HOME/.local/bin/yonda" /opt/homebrew/bin/yonda /usr/local/bin/yonda /Applications/Yonda.app/Contents/Helpers/yonda "$HOME/Applications/Yonda.app/Contents/Helpers/yonda"; do if command -v "$y" >/dev/null 2>&1; then exec "$y" {arguments}; fi; done; exit 127"#
        ),
    };
    format!("sh -c {}", shell_quote(&script))
}

/// ssh's own messages about a local forward that failed; the session reports those itself.
fn is_forward_noise(line: &str) -> bool {
    line.starts_with("bind ")
        || line.starts_with("channel_setup_fwd_listener")
        || line.starts_with("Could not request local forwarding")
        || line.contains("cannot listen to port")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_host_command_survives_any_login_shell() {
        assert_eq!(
            host_command(Some("/opt/my tools/yonda"), "host watch --all"),
            r#"sh -c 'exec '\''/opt/my tools/yonda'\'' host watch --all'"#
        );
        let searched = host_command(None, "host watch");
        assert!(searched.starts_with("sh -c 'for y in yonda "), "{searched}");
        assert!(searched.ends_with("exit 127'"), "{searched}");
    }

    #[test]
    fn lines_end_at_newlines_and_at_the_end_of_the_stream() {
        let read: Vec<String> = lines(&b"one\ntwo\r\n\nlast"[..]).collect();
        assert_eq!(read, ["one", "two", "", "last"]);
    }

    #[test]
    fn forward_failures_are_not_repeated_as_diagnostics() {
        assert!(is_forward_noise("bind [127.0.0.1]:3000: Address already in use"));
        assert!(is_forward_noise(
            "channel_setup_fwd_listener_tcpip: cannot listen to port: 3000"
        ));
        assert!(!is_forward_noise("Timeout, server 100.64.0.1 not responding."));
    }
}
