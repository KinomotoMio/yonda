//! The host's dev servers as an app shows them: mirrored to this machine for as long as the
//! app holds a [`ServerMirror`].

use std::sync::Arc;

pub use yonda_client::{DevServer, HostCall, VersionPlace};
use yonda_host::calls::{CallState, Standing};
use yonda_protocol::call::{Answer, Call};
use yonda_protocol::notice::Notice;
pub use yonda_protocol::stop::{Came, Stopped};

use crate::YondaError;
use crate::viewer::Trouble;

#[uniffi::remote(Record)]
pub struct DevServer {
    pub project: Option<String>,
    pub process: String,
    pub port: u16,
    pub local_port: Option<u16>,
    pub pid: i32,
    #[uniffi(default = None)]
    pub started: Option<u64>,
    #[uniffi(default = None)]
    pub agent: Option<String>,
    #[uniffi(default = [])]
    pub along: Vec<u16>,
    #[uniffi(default = None)]
    pub folder: Option<String>,
}

#[uniffi::remote(Record)]
pub struct Stopped {
    pub port: u16,
    pub came: Came,
    pub also: Vec<u16>,
}

#[uniffi::remote(Enum)]
pub enum Came {
    Closed,
    Again,
    Still,
    Other,
    Gone,
    Refused,
    Agent,
    Unknown,
}

#[uniffi::remote(Record)]
pub struct HostCall {
    pub call: Call,
    pub state: CallState,
    #[uniffi(default = None)]
    pub later: Option<u64>,
    pub standing: Standing,
    pub local_port: Option<u16>,
    #[uniffi(default = [])]
    pub versions: Vec<VersionPlace>,
}

#[uniffi::remote(Record)]
pub struct VersionPlace {
    pub standing: Standing,
    pub local_port: Option<u16>,
}

/// Told in the order things happened, on a thread of the mirror's own.
#[uniffi::export(with_foreign)]
pub trait ServerObserver: Send + Sync {
    /// The host answered, at first or again.
    fn connected(&self, hostname: Option<String>);
    /// All that is running there now, after any of it changed.
    fn serving(&self, servers: Vec<DevServer>);
    /// What agents there ask the person, after any of it changed.
    fn calling(&self, calls: Vec<HostCall>);
    /// Which agents there stopped or wait, after any of it changed.
    fn noticing(&self, notices: Vec<Notice>);
    fn recipient(&self, selected: Option<bool>);
    /// The connection was lost and is being made again. Nothing is mirrored meanwhile.
    fn interrupted(&self);
    /// An attempt to reach it failed, at first or after an interruption. It is tried again.
    fn unreached(&self, problem: ServerFailure);
    /// It is over. `problem` says why, unless this side stopped it.
    fn ended(&self, problem: Option<ServerFailure>);
}

/// Why the servers of a host cannot be had. The words for a person are the app's to find.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ServerFailure {
    pub trouble: Trouble,
    /// What `ssh` said last, or whoever else knows more. Not made for a person, and may be empty.
    pub said: String,
}

#[cfg(unix)]
impl ServerFailure {
    fn of(failure: &yonda_unix::system_ssh::Failure, host: &str) -> Self {
        use yonda_unix::system_ssh::Failure;
        let trouble = failure.trouble();
        let said = match failure {
            // There is no more to say.
            Failure::HostNotInstalled => {
                return ServerFailure {
                    trouble,
                    said: String::new(),
                };
            }
            Failure::ConnectFailed { said, .. } => said.clone(),
            _ => String::new(),
        };
        ServerFailure {
            trouble,
            said: Some(said)
                .filter(|said| !said.is_empty())
                .unwrap_or_else(|| failure.message(host)),
        }
    }
}

/// What is running on this machine that a person would want to look at: what a client of it
/// would be offered. Looks at every process, so not on a thread that draws. Empty on a
/// platform that cannot list its ports yet.
#[uniffi::export]
pub fn servers_here() -> Vec<DevServer> {
    #[cfg(unix)]
    let ports = yonda_unix::ports::watcher(false).map(|mut watcher| watcher.current_ports());
    #[cfg(not(unix))]
    let ports: Option<Vec<yonda_protocol::ListeningPort>> = None;
    DevServer::of(&ports.unwrap_or_default(), Some)
}

/// Stops a server of this machine: the process `pid` that was started at `started`, seen on
/// `port`. With `forced` it is ended at once, and what it has not saved is lost. Returns when it
/// is known what came of it, which takes up to about seven seconds: not on a thread that draws.
#[uniffi::export]
pub fn stop_server_here(port: u16, pid: i32, started: u64, forced: bool) -> Result<Stopped, YondaError> {
    #[cfg(unix)]
    let stopped = yonda_unix::ports::stop(port, Some((pid, started)), forced);
    #[cfg(not(unix))]
    let stopped = {
        let _ = (port, pid, started, forced);
        None
    };
    stopped.ok_or_else(|| YondaError::new("stopping a server is not available on this platform yet"))
}

/// What people call the agents at work under the application `pid` of this machine right now,
/// also those that are busy and left no notice. It does not say in which window. Looks at every
/// process, so not on a thread that draws.
#[uniffi::export]
pub fn agents_below(pid: i32) -> Vec<String> {
    #[cfg(unix)]
    return yonda_unix::app::agents_below(pid);
    #[cfg(not(unix))]
    {
        let _ = pid;
        Vec::new()
    }
}

#[derive(uniffi::Object)]
pub struct ServerMirror {
    #[cfg(unix)]
    mirror: Arc<yonda_unix::system_ssh::SystemSshMirror>,
    #[cfg(unix)]
    running: std::sync::Mutex<Option<std::thread::JoinHandle<()>>>,
}

#[uniffi::export]
impl ServerMirror {
    pub fn report_activity(&self, activity: crate::notices::ViewerActivity) {
        #[cfg(unix)]
        self.mirror.report(activity);
        #[cfg(not(unix))]
        let _ = activity;
    }

    /// Connects through the system `ssh`. `host` is anything `ssh <host>` accepts. Returns
    /// once ssh has read its settings, which is soon but not a matter of course. A port in use on this machine is replaced by another one. A
    /// `known` host was reached before, and is tried again until it answers, unless a person has
    /// to change something first.
    #[uniffi::constructor]
    pub fn start(
        host: String,
        ssh_args: Vec<String>,
        remote_yonda: Option<String>,
        known: bool,
        observer: Arc<dyn ServerObserver>,
    ) -> Result<Arc<Self>, YondaError> {
        #[cfg(unix)]
        {
            use yonda_client::MirrorEvent;
            use yonda_unix::system_ssh::{Failure, Options, SystemSshMirror};

            let mirror = Arc::new(SystemSshMirror::new(Options {
                host: host.clone(),
                ssh_args,
                remote_yonda,
                include_all: false,
                offset: 0,
                settle_for_another_port: true,
                gives_up: true,
                keeps_trying: known,
            }));
            let session = Arc::clone(&mirror);
            let running = std::thread::spawn(move || {
                let told = Arc::clone(&observer);
                let ended = session.run(
                    move |event| match event {
                        MirrorEvent::Connected { hostname } => told.connected(hostname),
                        MirrorEvent::Serving { servers } => told.serving(servers),
                        MirrorEvent::Calling { calls } => told.calling(calls),
                        MirrorEvent::Noticing { notices } => told.noticing(notices),
                        MirrorEvent::Recipient(selected) => told.recipient(selected),
                        MirrorEvent::Disconnected { .. } => told.interrupted(),
                        MirrorEvent::Unreached { trouble, said, .. } => told.unreached(ServerFailure { trouble, said }),
                        _ => {}
                    },
                    |_| {},
                );
                match ended {
                    Err(Failure::Stopped) => observer.ended(None),
                    Err(failure) => observer.ended(Some(ServerFailure::of(&failure, &host))),
                    Ok(never) => match never {},
                }
            });
            Ok(Arc::new(ServerMirror {
                mirror,
                running: std::sync::Mutex::new(Some(running)),
            }))
        }
        #[cfg(not(unix))]
        {
            let _ = (host, ssh_args, remote_yonda, known, observer);
            Err(YondaError::new("connecting is not available on this platform yet"))
        }
    }

    /// Gets the original PNG only when the person opens a question about that picture.
    /// This may wait for the host, so keep it off the drawing thread.
    pub fn picture(&self, number: u32) -> Result<Vec<u8>, YondaError> {
        #[cfg(unix)]
        {
            self.mirror.picture(number).map_err(YondaError::new)
        }
        #[cfg(not(unix))]
        {
            let _ = number;
            Err(YondaError::new("calls are not available on this platform yet"))
        }
    }

    /// Hands the person's answer to a call made on the host, with a picture (PNG) of what
    /// they saw. Returns once it is kept there, so not on a thread that draws.
    pub fn answer(&self, number: u32, answer: Answer, picture: Option<Vec<u8>>) -> Result<(), YondaError> {
        #[cfg(unix)]
        {
            self.mirror
                .answer(number, &answer, picture.as_deref())
                .map_err(YondaError::new)
        }
        #[cfg(not(unix))]
        {
            let _ = (number, answer, picture);
            Err(YondaError::new("connecting is not available on this platform yet"))
        }
    }

    /// Tells the host that the person said not now, for so many seconds or as long as is
    /// usual. Fails on a host of version 0.2.0, which does not know that. Not on a thread that
    /// draws.
    pub fn put_off(&self, number: u32, seconds: Option<u64>) -> Result<(), YondaError> {
        #[cfg(unix)]
        {
            self.mirror.put_off(number, seconds).map_err(YondaError::new)
        }
        #[cfg(not(unix))]
        {
            let _ = (number, seconds);
            Err(YondaError::new("connecting is not available on this platform yet"))
        }
    }

    /// Has the host stop one of its servers: the process `pid` that was started at `started`,
    /// seen on its `port`. With `forced` it is ended at once, and what it has not saved is lost.
    /// Returns when it is known what came of it, which takes up to about seven seconds: not on a
    /// thread that draws. Fails if the host is too old or the connection is lost. The host then
    /// goes on by itself, and the next list of servers tells.
    pub fn stop_server(&self, port: u16, pid: i32, started: u64, forced: bool) -> Result<Stopped, YondaError> {
        #[cfg(unix)]
        {
            let stopped = self.mirror.stop_server(port, (pid, started), forced);
            stopped.map_err(YondaError::new)
        }
        #[cfg(not(unix))]
        {
            let _ = (port, pid, started, forced);
            Err(YondaError::new("connecting is not available on this platform yet"))
        }
    }

    /// Ends the connection and frees the ports, and returns when that is done: the same host
    /// can be connected to again. It can take a moment, so not on a thread that draws, nor
    /// on the observer's.
    pub fn stop(&self) {
        #[cfg(unix)]
        {
            self.mirror.stop();
            let running = self.running.lock().ok().and_then(|mut running| running.take());
            if let Some(running) = running {
                let _ = running.join();
            }
        }
    }
}
