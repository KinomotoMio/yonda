//! The host's dev servers as an app shows them: mirrored to this machine for as long as the
//! app holds a [`ServerMirror`].

use std::sync::Arc;

pub use yonda_client::DevServer;

use crate::YondaError;

#[uniffi::remote(Record)]
pub struct DevServer {
    pub project: Option<String>,
    pub process: String,
    pub port: u16,
    pub local_port: Option<u16>,
}

/// Told in the order things happened, on a thread of the mirror's own.
#[uniffi::export(with_foreign)]
pub trait ServerObserver: Send + Sync {
    /// The host answered, at first or again.
    fn connected(&self, hostname: Option<String>);
    /// All that is running there now, after any of it changed.
    fn serving(&self, servers: Vec<DevServer>);
    /// The connection was lost and is being made again. Nothing is mirrored meanwhile.
    fn interrupted(&self);
    /// It is over. `problem` says why, unless this side stopped it.
    fn ended(&self, problem: Option<String>);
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
    /// Connects through the system `ssh`. `host` is anything `ssh <host>` accepts. Returns
    /// at once. A port in use on this machine is replaced by another one.
    #[uniffi::constructor]
    pub fn start(
        host: String,
        ssh_args: Vec<String>,
        remote_yonda: Option<String>,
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
            }));
            let session = Arc::clone(&mirror);
            let running = std::thread::spawn(move || {
                let told = Arc::clone(&observer);
                let ended = session.run(
                    move |event| match event {
                        MirrorEvent::Connected { hostname } => told.connected(hostname),
                        MirrorEvent::Serving { servers } => told.serving(servers),
                        MirrorEvent::Disconnected { .. } => told.interrupted(),
                        _ => {}
                    },
                    |_| {},
                );
                match ended {
                    Err(Failure::Stopped) => observer.ended(None),
                    Err(failure) => observer.ended(Some(failure.message(&host))),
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
            let _ = (host, ssh_args, remote_yonda, observer);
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
