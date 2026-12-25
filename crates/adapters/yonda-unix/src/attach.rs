//! Where the host program listens for clients: a Unix socket only the same user can reach,
//! which `yonda host attach`, run over SSH, joins a client to. Both ends are here: the
//! server the host program runs, and the joining that the command does.
//!
//! This is also where a host is assembled for this platform: the core's session, the
//! direct connection beside it, the settings and the machine's name.

use std::collections::HashMap;
use std::io;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use yonda_direct::Listener;
use yonda_host::HostSettings;
use yonda_host::share::{Offers, Serving, WindowProvider, serve};
use yonda_host::trace;

use crate::inherited::keep_from_programs;
use crate::marks::{Mark, is_any};
use crate::system;

/// `$YONDA_HOME/host.sock`, or `~/.yonda/host.sock`: where the host program listens and
/// `yonda host attach` connects. Reachable only by the same user.
pub fn default_socket_path() -> PathBuf {
    system::state_directory().join("host.sock")
}

/// Where the host program says, beside its socket, that a window is being sent.
fn streaming(directory: &Path) -> PathBuf {
    directory.join("streaming")
}

/// Whether a client is being sent a window or a display of this machine right now.
pub fn is_streaming() -> bool {
    is_any(&streaming(&system::state_directory()))
}

/// Accepts clients on a Unix socket and serves each on its own thread.
pub struct AttachServer {
    listener: UnixListener,
    provider: Arc<dyn WindowProvider>,
    shared: Arc<Shared>,
    /// What each client is served with: the direct connection on offer, the pacing chosen.
    serving: Serving,
}

struct Shared {
    path: PathBuf,
    stopping: AtomicBool,
    /// The connections being served, so stopping can end them.
    clients: Mutex<HashMap<u64, UnixStream>>,
}

/// Stops an [`AttachServer`] from another thread.
#[derive(Clone)]
pub struct Stopper(Arc<Shared>);

impl Stopper {
    /// Release the socket path before returning, even if the accept loop has
    /// not started yet. An old stopper must never touch the next host's socket.
    pub fn stop(&self) {
        if self.0.stopping.swap(true, Ordering::SeqCst) {
            return;
        }
        for client in self.0.clients.lock().unwrap().values() {
            let _ = client.shutdown(std::net::Shutdown::Both);
        }
        // `run` is waiting for a client; be one, so it looks at the flag.
        let _ = UnixStream::connect(&self.0.path);
        let _ = std::fs::remove_file(&self.0.path);
    }
}

impl AttachServer {
    pub fn bind(path: &Path, provider: Arc<dyn WindowProvider>, settings: &HostSettings) -> io::Result<Self> {
        if let Some(directory) = path.parent() {
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(directory)?;
        }
        if path.exists() {
            if UnixStream::connect(path).is_ok() {
                return Err(io::Error::new(
                    io::ErrorKind::AddrInUse,
                    format!("this machine's windows are already being shared ({})", path.display()),
                ));
            }
            // Left behind by a host that did not exit cleanly.
            std::fs::remove_file(path)?;
        }
        let listener = keep_from_programs(UnixListener::bind(path)?);
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        let shared = Shared {
            path: path.to_path_buf(),
            stopping: AtomicBool::new(false),
            clients: Mutex::new(HashMap::new()),
        };
        crate::settings::trace_to_file();
        let direct = settings
            .direct
            .then(|| {
                Listener::bind(
                    settings.transport.as_ref(),
                    Arc::new(|note| trace::line(&format!("direct: {note}"))),
                )
            })
            .and_then(|bound| {
                bound
                    .inspect_err(|error| trace::line(&format!("direct: not offered: {error}")))
                    .ok()
            })
            .map(|listener| listener as Arc<dyn Offers>);
        let serving = Serving {
            direct,
            pacing: yonda_host::share::Chosen::with(settings.pacing.clone(), settings.repair.clone()),
            hostname: system::hostname(),
            // One for every client, so that one can ask what another's stream did.
            records: Arc::default(),
            // Said by each client's session for itself.
            on_streaming: None,
        };
        Ok(AttachServer {
            listener,
            provider,
            shared: Arc::new(shared),
            serving,
        })
    }

    pub fn stopper(&self) -> Stopper {
        Stopper(Arc::clone(&self.shared))
    }

    /// Serves clients until stopped. Only the stopper owns cleanup of the path.
    pub fn run(self) {
        for (number, stream) in self.listener.incoming().enumerate() {
            // The app starts `ssh` while it serves, and nobody is to be cut off by that.
            let stream = stream.map(keep_from_programs);
            // Check and register under the same lock used to disconnect clients.
            let mut clients = self.shared.clients.lock().unwrap();
            if self.shared.stopping.load(Ordering::SeqCst) {
                break;
            }
            let Ok(stream) = stream else { continue };
            let another = || stream.try_clone().map(keep_from_programs);
            let (Ok(reader), Ok(tracked)) = (another(), another()) else {
                continue;
            };
            let number = number as u64;
            clients.insert(number, tracked);
            drop(clients);
            let provider = Arc::clone(&self.provider);
            let shared = Arc::clone(&self.shared);
            let mark = Mark::new(streaming(self.shared.path.parent().unwrap_or(Path::new("/"))));
            let serving = Serving {
                on_streaming: Some(Arc::new(move |is_streaming| {
                    let _ = mark.set(is_streaming);
                })),
                ..self.serving.clone()
            };
            std::thread::spawn(move || {
                serve(provider, reader, stream, serving);
                shared.clients.lock().unwrap().remove(&number);
            });
        }
    }
}

/// Joins this process's standard input and output to the host program's socket at `path`,
/// until either side is done. Carries bytes, nothing more. `Err` if nothing is listening
/// there, before anything has been read or written.
pub fn join_standard_streams(path: &Path) -> io::Result<()> {
    use std::io::{Read, Write};

    let stream = UnixStream::connect(path)?;
    let mut to_host = stream.try_clone()?;
    std::thread::spawn(move || {
        let _ = io::copy(&mut io::stdin().lock(), &mut to_host);
        // The client is done; let the host program finish what it was sending and hang up.
        let _ = to_host.shutdown(std::net::Shutdown::Write);
    });

    let mut from_host = stream;
    let mut out = io::stdout().lock();
    let mut buffer = vec![0u8; 256 * 1024];
    loop {
        match from_host.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(count) => {
                if out.write_all(&buffer[..count]).and_then(|()| out.flush()).is_err() {
                    break;
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use yonda_host::share::{FrameSink, Picture, Refusal};
    use yonda_protocol::attach::{
        CaptureOptions, ClientMessage, FRAME_CONTROL, InputEvent, ServerMessage, WindowInfo, read_frame, write_frame,
    };

    use super::*;

    /// Agrees to capture anything, sends nothing, and remembers being told to stop.
    #[derive(Default)]
    struct Recording {
        log: Mutex<Vec<String>>,
    }

    impl Recording {
        fn log(&self) -> Vec<String> {
            self.log.lock().unwrap().clone()
        }
    }

    impl WindowProvider for Recording {
        fn list_windows(&self) -> Result<Vec<WindowInfo>, Refusal> {
            Ok(Vec::new())
        }
        fn start(&self, _: u64, _: u32, _: CaptureOptions, _: Arc<dyn FrameSink>) -> Result<Picture, Refusal> {
            self.log.lock().unwrap().push("start".to_string());
            Ok(Picture {
                width: 64,
                height: 48,
                codec: "h264".to_string(),
            })
        }
        fn stop(&self, _: u64) {
            self.log.lock().unwrap().push("stop".to_string());
        }
        fn input(&self, _: u64, _: InputEvent) -> Result<(), Refusal> {
            Ok(())
        }
        fn request_keyframe(&self, _: u64) {}
    }

    #[test]
    fn stopping_releases_the_path_before_the_old_accept_loop_exits() {
        let directory = std::env::temp_dir().join(format!("yonda-restart-{}", std::process::id()));
        let path = directory.join("host.sock");
        let provider = Arc::new(Recording::default());
        let old = AttachServer::bind(&path, provider.clone(), &HostSettings::default()).unwrap();
        let stopper = old.stopper();
        // Hold the old accept loop back so a scheduler cannot hide the race.
        stopper.stop();
        assert!(!path.exists());
        let replacement = AttachServer::bind(&path, provider, &HostSettings::default()).unwrap();
        old.run();
        stopper.stop();
        assert!(UnixStream::connect(&path).is_ok());
        replacement.stopper().stop();
        replacement.run();
        assert!(!path.exists());
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn programs_started_here_are_given_neither_the_socket_nor_a_client() {
        use std::mem::ManuallyDrop;
        use std::os::fd::FromRawFd;

        let directory = std::env::temp_dir().join(format!("yonda-kept-{}", std::process::id()));
        let path = directory.join("host.sock");
        let server = AttachServer::bind(&path, Arc::new(Recording::default()), &HostSettings::default()).unwrap();
        let stopper = server.stopper();
        let running = std::thread::spawn(move || server.run());
        let mut client = UnixStream::connect(&path).unwrap();
        assert!(matches!(read_frame(&mut client), Ok(Some(_))), "served");

        let is_of_the_server = |fd: &i32| {
            // SAFETY: only asks for its address, which fails for what is no such socket, and
            // never closes it.
            let socket = ManuallyDrop::new(unsafe { UnixStream::from_raw_fd(*fd) });
            let at = socket.local_addr();
            at.is_ok_and(|at| at.as_pathname() == Some(&path))
        };
        // SAFETY: only asks.
        let flags = |fd| unsafe { libc::fcntl(fd, libc::F_GETFD) };
        let flags: Vec<_> = (3..1024).filter(is_of_the_server).map(flags).collect();
        stopper.stop();
        running.join().unwrap();
        let _ = std::fs::remove_dir_all(&directory);
        // macOS 26 passes over the second flag, and knows of no other way.
        let kept = crate::inherited::keep_from_programs(std::fs::File::open("/dev/null").unwrap());
        let known = unsafe { libc::fcntl(std::os::fd::AsRawFd::as_raw_fd(&kept), libc::F_GETFD) };
        assert_eq!(known & libc::FD_CLOEXEC, libc::FD_CLOEXEC);
        // Its own, and for the client one to read, one to write and one to end it by.
        assert_eq!(flags, [known; 4]);
    }

    #[test]
    fn stopping_the_server_disconnects_clients_and_frees_the_socket() {
        let directory = std::env::temp_dir().join(format!("yonda-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        let path = directory.join("host.sock");
        let provider = Arc::new(Recording::default());
        let server = AttachServer::bind(&path, provider.clone(), &HostSettings::default()).unwrap();
        let stopper = server.stopper();
        let running = std::thread::spawn(move || server.run());

        // A second host cannot take over a socket that is in use.
        assert!(AttachServer::bind(&path, provider.clone(), &HostSettings::default()).is_err());

        // Other tests start programs, and list ports, at the same time.
        let mut stream = keep_from_programs(UnixStream::connect(&path).unwrap());
        stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        assert!(
            matches!(read_frame(&mut stream), Ok(Some((FRAME_CONTROL, _)))),
            "greeted"
        );
        let Ok(Some((FRAME_CONTROL, offer))) = read_frame(&mut stream) else {
            panic!("expected an offer")
        };
        assert!(
            matches!(ServerMessage::decode(&offer), Some(ServerMessage::Direct { .. })),
            "offered a direct connection"
        );
        assert!(!is_any(&streaming(&directory)));
        write_frame(
            &mut stream,
            FRAME_CONTROL,
            &ClientMessage::Open {
                window: 1,
                options: CaptureOptions::default(),
            }
            .encode(),
        )
        .unwrap();
        assert!(
            matches!(read_frame(&mut stream), Ok(Some((FRAME_CONTROL, _)))),
            "opened"
        );
        let comes_to = |is_so: bool| {
            (0..100).any(|_| {
                std::thread::sleep(Duration::from_millis(10));
                is_any(&streaming(&directory)) == is_so
            })
        };
        assert!(comes_to(true), "other programs can tell that a window is being sent");

        stopper.stop();
        running.join().unwrap();
        assert!(!path.exists(), "the socket is removed");
        assert!(!matches!(read_frame(&mut stream), Ok(Some(_))), "the client is cut off");
        for _ in 0..100 {
            if provider.log().last().map(String::as_str) == Some("stop") {
                assert!(comes_to(false));
                let _ = std::fs::remove_dir_all(&directory);
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("capture was not stopped: {:?}", provider.log());
    }
}
