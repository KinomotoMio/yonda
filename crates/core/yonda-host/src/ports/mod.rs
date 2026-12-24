//! Offering this machine's dev servers: which listening ports are worth mirroring, and when
//! to tell a client about them; and [stopping] one that nobody needs any more.
//!
//! All of this is the same on every platform. Finding the listening ports is not: each
//! operating system implements [`PortSource`], and says what a home directory is and where
//! the ports it hands out by itself begin ([`MirrorPolicy::new`]).

pub mod policy;
pub mod project;
pub mod stopping;
pub mod tree;
pub mod watcher;

pub use policy::MirrorPolicy;
pub use project::{Entry, Project, ProjectResolver};
pub use stopping::{Processes, Stopping};
pub use tree::{Conversation, Process};
pub use watcher::PortWatcher;

use yonda_protocol::ListeningPort;

/// A platform's way of listing the TCP ports that processes are listening on.
///
/// Seam (platform): implemented once for each operating system.
pub trait PortSource {
    /// One entry per listening port, sorted by port number. Two scans of an unchanged system
    /// must return the same list, because a difference is what clients are told about.
    fn scan(&mut self, resolver: &mut ProjectResolver) -> Vec<ListeningPort>;
}
