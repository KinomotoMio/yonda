//! This machine's dev servers, as the core's port watcher sees them: where the listening
//! ports come from, and what the mirroring policy is told about this system and this user.

use yonda_host::ports::Entry;
use yonda_host::{MirrorPolicy, PortSource, PortWatcher, ProjectResolver};

use crate::system;

/// The way to list listening ports on this operating system, or `None` where there is
/// none yet (Linux).
pub fn source() -> Option<Box<dyn PortSource>> {
    #[cfg(target_os = "macos")]
    {
        Some(Box::new(crate::ports_macos::LibprocPortSource))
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
    Some(watcher)
}

/// Everything listening on this machine right now, whether or not it would be mirrored.
/// `None` where this operating system has no port source yet.
pub fn listening() -> Option<Vec<yonda_protocol::ListeningPort>> {
    Some(source()?.scan(&mut resolver()))
}
