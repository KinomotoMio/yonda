//! This machine's dev servers, as the core's port watcher sees them: where the listening
//! ports come from, and what the mirroring policy is told about this system and this user.

use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream, ToSocketAddrs};
use std::time::Duration;

use yonda_host::ports::Entry;
use yonda_host::{MirrorPolicy, PortSource, PortWatcher, ProjectResolver};
use yonda_protocol::stop::Stopped;

use crate::system;

/// The way to list listening ports on this operating system, or `None` where there is
/// none yet (Linux).
pub fn source() -> Option<Box<dyn PortSource>> {
    #[cfg(target_os = "macos")]
    {
        Some(Box::<crate::ports_macos::LibprocPortSource>::default())
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

/// The mirroring policy for the user running this process on this machine.
pub fn policy() -> MirrorPolicy {
    MirrorPolicy::new(&system::home_directory(), system::ephemeral_start())
}

/// Finds a working directory's project by looking for the repository it is in.
pub fn resolver() -> ProjectResolver {
    ProjectResolver::new(|path| {
        if path.is_dir() {
            Entry::Directory
        } else {
            std::fs::read_to_string(path).map_or(Entry::Nothing, Entry::Text)
        }
    })
}

/// A watcher of this machine's ports: the ones worth mirroring, or with `include_all`
/// every one. `None` where this operating system has no port source yet.
pub fn watcher(include_all: bool) -> Option<PortWatcher> {
    let mut watcher = PortWatcher::new(source()?, (!include_all).then(policy), resolver(), system::hostname());
    watcher.calls = Some(crate::calls::here());
    watcher.notices = Some(crate::notices::here());
    Some(watcher)
}

/// Stops the server on a port of this machine: the process that was `seen` there, by its number
/// and the time it was started, or whichever [`watcher`] tells of. Takes seven seconds at most.
/// `None` where this operating system has no port source yet.
pub fn stop(port: u16, seen: Option<(i32, u64)>, forced: bool) -> Option<Stopped> {
    #[cfg(target_os = "macos")]
    {
        let processes = Box::new(crate::table_macos::SystemProcesses::default());
        Some(yonda_host::ports::Stopping::new(source()?, policy(), resolver(), processes).stop(port, seen, forced))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (port, seen, forced);
        None
    }
}

/// The project the directory is in.
pub fn project(directory: &str) -> Option<String> {
    resolver().project(directory).map(|project| project.name)
}

/// What to call the work in the directory: its project or, in none, the directory's own name.
/// The home directory has no name that would tell anything.
pub fn known_as(directory: &str) -> Option<String> {
    let name = || {
        let path = std::path::Path::new(directory);
        let real = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        (real != std::path::Path::new(&system::home_directory()))
            .then(|| Some(real.file_name()?.to_string_lossy().into_owned()))
            .flatten()
    };
    project(directory).or_else(name)
}

/// Whether something on this machine answers at `port`, on either address of `localhost`.
pub(crate) fn answers_here(port: u16) -> bool {
    [
        SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
        SocketAddr::from((Ipv6Addr::LOCALHOST, port)),
    ]
    .iter()
    .any(|address| TcpStream::connect_timeout(address, Duration::from_millis(200)).is_ok())
}

/// Whether the server has a page to look at. One that takes its time, as when it first has to
/// build the page, is taken to.
pub fn has_a_page(server: &yonda_protocol::ListeningPort) -> bool {
    const PATIENCE: Duration = Duration::from_millis(700);
    let Ok(mut addresses) = (server.connect_host.as_str(), server.port).to_socket_addrs() else {
        return false;
    };
    let Some(mut stream) = addresses.find_map(|address| TcpStream::connect_timeout(&address, PATIENCE).ok()) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(PATIENCE));
    let request = format!(
        "GET / HTTP/1.1\r\nHost: localhost:{}\r\nAccept: text/html\r\nConnection: close\r\n\r\n",
        server.port
    );
    if stream.write_all(request.as_bytes()).is_err() {
        return false;
    }
    let mut head = Vec::new();
    let mut piece = [0; 2048];
    while head.len() < 16 * 1024 && !head.windows(4).any(|four| four == b"\r\n\r\n") {
        match stream.read(&mut piece) {
            Ok(0) => break,
            Ok(read) => head.extend_from_slice(&piece[..read]),
            Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                return head.is_empty();
            }
            Err(_) => return false,
        }
    }
    yonda_host::away::has_a_page(&String::from_utf8_lossy(&head))
}

/// Everything listening on this machine right now, whether or not it would be mirrored.
/// `None` where this operating system has no port source yet.
pub fn listening() -> Option<Vec<yonda_protocol::ListeningPort>> {
    Some(source()?.scan(&mut resolver()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inherited::keep_from_programs;

    #[test]
    fn a_port_is_in_use_whichever_address_answers() {
        for address in ["127.0.0.1:0", "[::1]:0", "0.0.0.0:0"] {
            // Other tests start programs, and list ports, at the same time.
            let listener = keep_from_programs(std::net::TcpListener::bind(address).expect("can listen"));
            let port = listener.local_addr().unwrap().port();
            assert!(answers_here(port), "{address}");
            drop(listener);
            // Another program may be given the port for a moment as soon as it is free.
            let is_free = (0..50).any(|_| {
                std::thread::sleep(std::time::Duration::from_millis(10));
                !answers_here(port)
            });
            assert!(is_free, "{address}");
        }
    }
}
