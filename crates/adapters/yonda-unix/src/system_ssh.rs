//! Keeps a `MirrorSession` to one host alive over the system `ssh`: connects, feeds the
//! session what the host reports, and reconnects when the connection drops.

use std::collections::VecDeque;
use std::convert::Infallible;
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use yonda_protocol::attention::ViewerActivity;
use yonda_protocol::call::{Answer, encode};
use yonda_protocol::stop::Stopped;
use yonda_protocol::{HostMessage, Kind, SIGN_OF_LIFE};

use yonda_client::session::SIGN_OF_LIFE_EVERY;
use yonda_client::trouble::wait_after;
use yonda_client::{MirrorEvent, MirrorSession, Trouble};

use crate::connect_failure;
use crate::shell::shell_quote;
use crate::ssh_control::{RunResult, SshControl, exit_code};

#[derive(Debug, Clone, Default)]
pub struct Options {
    pub host: String,
    pub ssh_args: Vec<String>,
    /// Path of `yonda` on the host, when it is not somewhere it would be found.
    pub remote_yonda: Option<String>,
    pub include_all: bool,
    pub offset: u16,
    /// Mirror to another local port when the one wanted is in use.
    pub settle_for_another_port: bool,
    /// For the app, where nobody sees that `ssh` is still waiting: see [`SshControl::giving_up`].
    pub gives_up: bool,
    /// The host was reached before. A first connection that fails is then made again for as long
    /// as what stands in the way [may pass](Trouble::may_pass).
    pub keeps_trying: bool,
}

/// Why the first connection could not be made, and is not tried again. After one success,
/// failures are retried.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    StateDirectory(String),
    AlreadyRunning,
    SshUnavailable(String),
    HostNotInstalled,
    ConnectFailed {
        status: i32,
        trouble: Trouble,
        /// The last that ssh wrote, in its own words. May be empty.
        said: String,
    },
    /// Not a failure: [`SystemSshMirror::stop`] was called.
    Stopped,
}

impl Failure {
    /// What stood in the way of a connection.
    pub fn trouble(&self) -> Trouble {
        match self {
            Failure::ConnectFailed { trouble, .. } => *trouble,
            Failure::HostNotInstalled => Trouble::NotInstalled,
            Failure::AlreadyRunning => Trouble::AlreadyConnected,
            Failure::StateDirectory(_) | Failure::SshUnavailable(_) | Failure::Stopped => Trouble::Other,
        }
    }

    /// What to tell the person who asked for `host`.
    pub fn message(&self, host: &str) -> String {
        match self {
            Failure::StateDirectory(reason) => {
                format!(
                    "cannot use {}: {reason}",
                    SshControl::default_state_directory().display()
                )
            }
            Failure::AlreadyRunning => format!("another `yonda up {host}` is already running"),
            Failure::SshUnavailable(reason) => format!("could not start ssh: {reason}"),
            Failure::HostNotInstalled => format!("yonda is not installed on {host}"),
            Failure::ConnectFailed { status, .. } => {
                format!("could not connect to {host} (ssh exited with status {status})")
            }
            Failure::Stopped => "stopped".to_string(),
        }
    }
}

pub struct SystemSshMirror {
    options: Options,
    control: SshControl,
    running: Mutex<Running>,
    stopped: Condvar,
    activity: Arc<Mutex<Option<ViewerActivity>>>,
}

#[derive(Default)]
struct Running {
    stop: bool,
    ssh: Option<Child>,
}

impl SystemSshMirror {
    pub fn new(options: Options) -> Self {
        let mut control = SshControl::new(&options.host, &options.ssh_args, &SshControl::default_state_directory());
        if options.gives_up {
            control = control.giving_up();
        }
        SystemSshMirror {
            options,
            control,
            running: Mutex::default(),
            stopped: Condvar::new(),
            activity: Arc::default(),
        }
    }

    pub fn report(&self, activity: ViewerActivity) {
        *self.activity.lock().unwrap_or_else(PoisonError::into_inner) = Some(activity);
    }

    pub fn control(&self) -> &SshControl {
        &self.control
    }

    /// Closes the connection and every forward on it, for good: [`run`](Self::run) returns.
    /// Safe to call from another thread, and at any time.
    pub fn stop(&self) {
        let mut running = self.running();
        running.stop = true;
        self.stopped.notify_all();
        // Asked, ssh takes its socket away with it. One still connecting cannot be asked.
        if let Some(ssh) = &mut running.ssh
            && !self.control.stop_master()
        {
            let _ = ssh.kill();
        }
    }

    /// Hands the person's answer to a call made on the host, with a picture (PNG) of what
    /// they saw, over the connection there is. `Err` says why it is not there.
    pub fn answer(&self, number: u32, answer: &Answer, picture: Option<&[u8]>) -> Result<(), String> {
        let mut input = encode(answer).into_bytes();
        input.push(b'\n');
        input.extend_from_slice(picture.unwrap_or_default());
        self.ask(&format!("host answer {number}"), input)
    }

    /// The host resolves the reference. Read binary stdout directly: the usual command
    /// result is text, and converting to UTF-8 would corrupt a PNG.
    pub fn picture(&self, number: u32) -> Result<Vec<u8>, String> {
        let command = host_command(self.options.remote_yonda.as_deref(), &format!("host picture {number}"));
        let mut ssh = Command::new("ssh")
            .args(self.control.waiting_arguments(&command))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| format!("could not start ssh: {error}"))?;
        let mut bytes = Vec::new();
        let read = ssh
            .stdout
            .take()
            .expect("stdout is piped")
            .take(crate::calls::PICTURE_LIMIT + 1)
            .read_to_end(&mut bytes);
        if read.is_err() || bytes.len() as u64 > crate::calls::PICTURE_LIMIT {
            let _ = ssh.kill();
            let _ = ssh.wait();
            return Err("could not read the shared picture".into());
        }
        let status = ssh.wait().map_err(|error| error.to_string())?;
        if !status.success() || !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            return Err("the shared window picture is unavailable".into());
        }
        Ok(bytes)
    }

    /// Tells the host that the person said not now, for so many seconds or as long as is
    /// usual. A host of version 0.2.0 does not know that, and it is an error.
    pub fn put_off(&self, number: u32, seconds: Option<u64>) -> Result<(), String> {
        let seconds = seconds.map(|seconds| format!(" {seconds}")).unwrap_or_default();
        self.ask(&format!("host later {number}{seconds}"), Vec::new())
    }

    /// Has the host stop one of its servers, as [`stop_server`] does.
    pub fn stop_server(&self, port: u16, seen: (i32, u64), forced: bool) -> Result<Stopped, String> {
        let remote_yonda = self.options.remote_yonda.as_deref();
        stop_server(&self.control, remote_yonda, port, Some(seen), forced)
    }

    /// Has the host run a `yonda` command over the connection there is.
    fn ask(&self, arguments: &str, input: Vec<u8>) -> Result<(), String> {
        let command = host_command(self.options.remote_yonda.as_deref(), arguments);
        let result = SshControl::run_with(&self.control.session_arguments(&command), input);
        if result.status == 0 {
            return Ok(());
        }
        Err(complaint(&result))
    }

    fn running(&self) -> MutexGuard<'_, Running> {
        self.running.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits for so long, or until it is stopped.
    fn pause(&self, delay: Duration) {
        let waiting = self
            .stopped
            .wait_timeout_while(self.running(), delay, |running| !running.stop);
        drop(waiting);
    }

    /// Runs until it is stopped, or returns because the host could not be reached at all.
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
        let mut failures = 0;
        let mut delay = Duration::from_secs(1);

        loop {
            self.control.remove_stale_socket();
            if self.control.control_path.exists() {
                return Err(Failure::AlreadyRunning);
            }

            let mut running = self.running();
            if running.stop {
                return Err(Failure::Stopped);
            }
            let mut master = Command::new("ssh")
                .args(self.control.master_arguments(&remote_command))
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|error| Failure::SshUnavailable(error.to_string()))?;
            let mut input = master.stdin.take();
            let output = master.stdout.take().expect("stdout is piped");
            let errors = master.stderr.take().expect("stderr is piped");
            running.ssh = Some(master);
            drop(running);
            let report = Arc::clone(&on_diagnostic);
            let diagnostics = std::thread::spawn(move || {
                let mut last = VecDeque::new();
                for line in lines(errors) {
                    if !line.trim().is_empty() && !is_forward_noise(&line) {
                        report(&line);
                        last.push_back(line);
                        if last.len() > MOST_LINES {
                            last.pop_front();
                        }
                    }
                }
                Vec::from(last)
            });

            let mut session = MirrorSession::new(&self.control, self.options.offset);
            session.settle_for_another_port = self.options.settle_for_another_port;
            let mut connected = false;
            let mut signs = None;
            for line in lines(output) {
                let Some(message) = HostMessage::decode(&line) else {
                    continue;
                };
                if message.kind == Kind::Hello {
                    connected = true;
                    ever_connected = true;
                    delay = Duration::from_secs(1);
                    // Of one that does not listen nobody would ever read them.
                    if message.listens {
                        let activity = message.notify.map(|_| self.activity.clone());
                        signs = input
                            .take()
                            .map(|input| give_signs(input, SIGN_OF_LIFE_EVERY, activity));
                    }
                }
                if message.kind == Kind::Hello {
                    on_event(MirrorEvent::Recipient(if message.notify.is_some() {
                        None
                    } else {
                        Some(true)
                    }));
                } else if let Some(value) = message.notify {
                    on_event(MirrorEvent::Recipient(Some(value)));
                }
                session.handle(&message).into_iter().for_each(&mut on_event);
                // Before the host has said what is running, there is nothing to tell.
                if message.kind != Kind::Hello
                    && let Some(servers) = session.changed()
                {
                    on_event(MirrorEvent::Serving { servers });
                }
                if let Some(calls) = session.changed_calls() {
                    on_event(MirrorEvent::Calling { calls });
                }
                if let Some(notices) = session.changed_notices() {
                    on_event(MirrorEvent::Noticing { notices });
                }
            }

            // Its output has ended, so it is about to end too.
            drop((signs, input));
            let ssh = self.running().ssh.take();
            let status = ssh.map_or(1, |mut ssh| ssh.wait().map(exit_code).unwrap_or(1));
            let last = diagnostics.join().unwrap_or_default();
            if self.running().stop {
                return Err(Failure::Stopped);
            }
            if !ever_connected {
                let failure = failure(status, &last);
                if !self.options.keeps_trying || !failure.trouble().may_pass() {
                    return Err(failure);
                }
                failures += 1;
                let after = wait_after(failures);
                on_event(unreached(&failure, after));
                self.pause(after);
                continue;
            }
            if connected {
                session.connection_lost().into_iter().for_each(&mut on_event);
            } else {
                // It is tried again whatever it is: at another place the address may be that of
                // another machine, until this one is back. A person may have to see to it, though.
                on_event(unreached(&failure(status, &last), delay));
            }
            on_event(MirrorEvent::Reconnecting { after: delay });
            self.pause(delay);
            delay = (delay * 2).min(Duration::from_secs(10));
        }
    }
}

/// How many of ssh's lines are kept to judge by. Telling of a changed key takes it a dozen.
const MOST_LINES: usize = 40;

fn unreached(failure: &Failure, after: Duration) -> MirrorEvent {
    let said = match failure {
        Failure::ConnectFailed { said, .. } => said.clone(),
        _ => String::new(),
    };
    MirrorEvent::Unreached {
        trouble: failure.trouble(),
        said,
        after,
    }
}

/// Why there was no connection, from how ssh ended and what it wrote before.
fn failure(status: i32, last: &[String]) -> Failure {
    if status == 127 {
        return Failure::HostNotInstalled;
    }
    Failure::ConnectFailed {
        status,
        trouble: connect_failure::judge(&last.join("\n"), status),
        // The very last may only say that it is over.
        said: last[last.len().saturating_sub(3)..].join("\n"),
    }
}

/// What went wrong, in the words of whoever said something last.
fn complaint(result: &RunResult) -> String {
    let said = result.stderr.lines().map(str::trim).rfind(|line| !line.is_empty());
    let said = said.map(|line| line.strip_prefix("yonda: ").unwrap_or(line).to_string());
    said.unwrap_or_else(|| format!("ssh exited with status {}", result.status))
}

/// Has the host stop the server on one of its ports, over the connection there is or one of its
/// own: the process that was `seen` there, by its number and the time it was started. Takes as
/// long as the host does, about seven seconds at most, besides connecting if there is no
/// connection. One that is lost is noticed after a quarter of a minute. After an `Err` nobody knows
/// what came of it: the host goes on without the connection.
pub fn stop_server(
    control: &SshControl,
    remote_yonda: Option<&str>,
    port: u16,
    seen: Option<(i32, u64)>,
    forced: bool,
) -> Result<Stopped, String> {
    let mut arguments = format!("host stop {port} --json");
    if let Some((pid, started)) = seen {
        arguments.push_str(&format!(" --as {pid}:{started}"));
    }
    if forced {
        arguments.push_str(" --force");
    }
    let command = host_command(remote_yonda, &arguments);
    let result = SshControl::run_with(&control.waiting_arguments(&command), Vec::new());
    what_came(&control.host, port, &result)
}

/// The command says with its status whether the server is gone, so any may come with an answer.
fn what_came(host: &str, port: u16, result: &RunResult) -> Result<Stopped, String> {
    let answer = result.stdout.lines().rev().find_map(Stopped::decode);
    if let Some(stopped) = answer.filter(|stopped| stopped.port == port) {
        return Ok(stopped);
    }
    // Version 0.2.0 stumbles over the arguments before it gets to the command.
    let unknown = ["unknown command", "unknown option", "unexpected argument"];
    let complaint = complaint(result);
    Err(match result.status {
        2 if unknown.iter().any(|words| complaint.starts_with(words)) => {
            format!("{host} has an older Yonda, which cannot stop a server. Update it there.")
        }
        127 if result.stderr.trim().is_empty() => Failure::HostNotInstalled.message(host),
        _ => complaint,
    })
}

/// An app is ended by a signal if it writes to an `ssh` that has gone, unlike a program of
/// Rust's own. Not one that writes to this.
pub(crate) fn outlive(ssh: &ChildStdin) {
    #[cfg(target_os = "macos")]
    {
        use std::os::fd::AsRawFd;
        // SAFETY: `ssh` is open, and the call only sets a flag of it.
        unsafe { libc::fcntl(ssh.as_raw_fd(), libc::F_SETNOSIGPIPE, 1) };
    }
    #[cfg(not(target_os = "macos"))]
    let _ = ssh;
}

/// Tells the host that this client is there, at once and then `every` so often, until what is
/// returned is dropped or nothing takes it any more. On a thread of its own: setting up a
/// forward may take longer than the host waits.
fn give_signs(
    mut host: ChildStdin,
    every: Duration,
    activity: Option<Arc<Mutex<Option<ViewerActivity>>>>,
) -> Sender<Infallible> {
    outlive(&host);
    let (going_on, over) = channel();
    std::thread::spawn(move || {
        // Swift can finish attaching its notification desk just after the greeting.
        // Send the first report promptly without changing CLI heartbeats.
        let mut first = true;
        loop {
            let info = activity
                .as_ref()
                .and_then(|slot| slot.lock().unwrap_or_else(PoisonError::into_inner).clone());
            let line = info.as_ref().map(|v| format!("{}\n", encode(v)));
            if host
                .write_all(line.as_ref().map_or(SIGN_OF_LIFE, |s| s.as_bytes()))
                .is_err()
            {
                return;
            }
            let wait = if first && activity.is_some() && info.is_none() {
                Duration::from_millis(250)
            } else {
                every
            };
            first = false;
            if over.recv_timeout(wait) != Err(RecvTimeoutError::Timeout) {
                return;
            }
        }
    });
    going_on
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

/// Where `yonda` usually is, for a session that does not find it on its PATH. The last two
/// are the copy that ships inside the Mac app.
pub(crate) const PLACES: [&str; 5] = [
    "$HOME/.local/bin/yonda",
    "/opt/homebrew/bin/yonda",
    "/usr/local/bin/yonda",
    "/Applications/Yonda.app/Contents/Helpers/yonda",
    "$HOME/Applications/Yonda.app/Contents/Helpers/yonda",
];

/// A `yonda` command for the host to run. Wrapped in `sh -c` so it works whatever the login
/// shell is; a non-interactive SSH session has a minimal PATH, hence the usual [`PLACES`].
pub(crate) fn host_command(remote_yonda: Option<&str>, arguments: &str) -> String {
    let script = match remote_yonda {
        Some(path) => format!("exec {} {arguments}", shell_quote(path)),
        None => {
            // The home directory may have a space in its name.
            let places = PLACES.map(|place| match place.starts_with('$') {
                true => format!("\"{place}\""),
                false => place.to_string(),
            });
            format!(
                r#"for y in yonda {}; do if command -v "$y" >/dev/null 2>&1; then exec "$y" {arguments}; fi; done; exit 127"#,
                places.join(" ")
            )
        }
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
        assert_eq!(
            host_command(None, "host watch"),
            r#"sh -c 'for y in yonda "$HOME/.local/bin/yonda" /opt/homebrew/bin/yonda /usr/local/bin/yonda /Applications/Yonda.app/Contents/Helpers/yonda "$HOME/Applications/Yonda.app/Contents/Helpers/yonda"; do if command -v "$y" >/dev/null 2>&1; then exec "$y" host watch; fi; done; exit 127'"#
        );
    }

    #[test]
    fn what_came_of_stopping_a_server_is_told_apart_from_not_knowing() {
        let came = |status: i32, stdout: &str, stderr: &str| {
            let (stdout, stderr) = (stdout.to_string(), stderr.to_string());
            let result = RunResult { status, stdout, stderr };
            what_came("studio", 5173, &result).map(|stopped| stopped.came)
        };
        use yonda_protocol::stop::Came;
        assert_eq!(came(0, "{\"port\":5173,\"came\":\"closed\"}\n", ""), Ok(Came::Closed));
        // Somebody's login shell greets.
        let still = "Welcome\n{\"port\":5173,\"came\":\"still\"}\n";
        assert_eq!(came(1, still, "a warning"), Ok(Came::Still));
        let older = "studio has an older Yonda, which cannot stop a server. Update it there.";
        for stumbles in [
            "yonda: unexpected argument 5173",
            "yonda: unknown option --as",
            "yonda: unknown command: host stop",
        ] {
            assert_eq!(came(2, "", stumbles), Err(older.to_string()));
        }
        assert_eq!(came(127, "", ""), Err("yonda is not installed on studio".to_string()));
        let lost = "client_loop: send disconnect: Broken pipe";
        assert_eq!(came(255, "", lost), Err(lost.to_string()));
        assert_eq!(came(255, "", ""), Err("ssh exited with status 255".to_string()));
    }

    #[test]
    fn the_first_failure_says_what_stands_in_the_way_and_what_ssh_said() {
        let lines = |text: &str| text.lines().map(str::to_string).collect::<Vec<_>>();
        let way = lines(
            "a banner\nanother\nssh: connect to host way port 22: No route to host\nConnection closed by UNKNOWN port 65535",
        );
        let failed = failure(255, &way);
        let Failure::ConnectFailed { status, trouble, said } = &failed else {
            panic!("{failed:?}");
        };
        assert_eq!((*status, *trouble), (255, Trouble::WayBlocked));
        assert_eq!(said, &way[1..].join("\n"));
        // A command line says what it always did.
        assert_eq!(
            failed.message("studio"),
            "could not connect to studio (ssh exited with status 255)"
        );
        assert_eq!(failure(127, &[]), Failure::HostNotInstalled);
        let silent = failure(1, &[]);
        assert!(matches!(silent, Failure::ConnectFailed { trouble: Trouble::Other, said, .. } if said.is_empty()));
    }

    #[test]
    fn what_a_person_has_to_see_to_is_said_also_after_a_connection() {
        let after = Duration::from_secs(4);
        let said = "Host key for studio has changed.\nHost key verification failed.";
        let changed = format!("WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!\nx\ny\n{said}");
        let lines: Vec<_> = changed.lines().map(str::to_string).collect();
        let MirrorEvent::Unreached {
            trouble, said: told, ..
        } = unreached(&failure(255, &lines), after)
        else {
            panic!("another event");
        };
        assert_eq!((trouble, told), (Trouble::HostKeyChanged, format!("y\n{said}")));
        assert_eq!(
            unreached(&failure(127, &[]), after),
            MirrorEvent::Unreached {
                trouble: Trouble::NotInstalled,
                said: String::new(),
                after
            }
        );
    }

    #[test]
    fn a_mirror_stopped_before_it_runs_does_not_connect() {
        let state = std::env::temp_dir().join(format!("yonda-stop-{}", std::process::id()));
        let mut mirror = SystemSshMirror::new(Options {
            host: "unreachable.invalid".to_string(),
            ..Options::default()
        });
        mirror.control.control_path = state.join("cm");
        mirror.stop();
        let ended = mirror.run(|event| panic!("{event:?}"), |line| panic!("{line}"));
        assert_eq!(ended, Err(Failure::Stopped));
        let _ = std::fs::remove_dir_all(state);
    }

    #[test]
    fn only_a_host_that_was_reached_before_is_tried_again() {
        let state = std::env::temp_dir().join(format!("yonda-again-{}", std::process::id()));
        // Where nothing listens, so that ssh is done at once.
        let mirror = |keeps_trying| {
            let mut mirror = SystemSshMirror::new(Options {
                host: "127.0.0.1".to_string(),
                ssh_args: ["-F", "/dev/null", "-p", "1"].map(str::to_string).to_vec(),
                keeps_trying,
                ..Options::default()
            });
            mirror.control.control_path = state.join("cm");
            mirror
        };
        let ended = mirror(false).run(|event| panic!("{event:?}"), |_| {});
        assert!(
            matches!(&ended, Err(Failure::ConnectFailed { trouble: Trouble::Refused, said, .. }) if said.contains("refused")),
            "{ended:?}"
        );

        let known = Arc::new(mirror(true));
        let (stopper, began) = (Arc::clone(&known), std::time::Instant::now());
        let mut waits = Vec::new();
        let ended = known.run(
            |event| {
                let MirrorEvent::Unreached {
                    trouble: Trouble::Refused,
                    after,
                    ..
                } = event
                else {
                    panic!("{event:?}");
                };
                waits.push(after.as_secs());
                // While it waits for the second time.
                if waits.len() == 2 {
                    let stopper = Arc::clone(&stopper);
                    std::thread::spawn(move || {
                        std::thread::sleep(Duration::from_millis(100));
                        stopper.stop();
                    });
                }
            },
            |_| {},
        );
        assert_eq!((ended, waits), (Err(Failure::Stopped), vec![2, 5]));
        assert!(began.elapsed() < Duration::from_secs(6), "it did not wait to the end");
        let _ = std::fs::remove_dir_all(state);
    }

    #[test]
    fn signs_of_life_are_given_until_the_connection_is_over() {
        let mut host = Command::new("cat")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let signs = give_signs(host.stdin.take().unwrap(), Duration::from_millis(5), None);
        let mut heard = BufReader::new(host.stdout.take().unwrap());
        for _ in 0..3 {
            let mut line = String::new();
            assert_eq!(heard.read_line(&mut line).unwrap(), SIGN_OF_LIFE.len());
        }
        drop(signs);
        // Its input ends, and so does it.
        assert!(host.wait().unwrap().success());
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
