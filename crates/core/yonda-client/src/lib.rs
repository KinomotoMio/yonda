//! The client side of Yonda: the device in your hand.
//!
//! Two things, and for each the part that decides:
//!
//! - mirroring the host's dev servers: `forward` and `session` say which ports to mirror
//!   and when, and a [`PortForwarder`] makes each one reachable;
//! - working in the host's windows: `window` is the channel, over whatever two-way stream
//!   carries it, with a [`window::Shortcut`] beside it for what must not wait. A
//!   [`viewer`] tracks attempts while the caller opens or replaces that channel, and
//!   `several` decides between the windows that are open at once.
//!
//! For both, `trouble` names what stands in the way of reaching the host.
//!
//! This crate is core: it is the same on every platform, and it reaches nothing outside
//! the process. How the host is reached (the `ssh` program, QUIC, one day an SSH client of
//! its own) is supplied by the crates under `crates/adapters`; see `docs/architecture.md`.

pub mod drop;
pub mod forward;
mod hearing;
pub mod picture;
pub mod session;
pub mod settings;
pub mod several;
pub mod trouble;
pub mod viewer;
pub mod window;

pub use forward::{Forward, ForwardPlan};
pub use session::{DevServer, HostCall, MirrorEvent, MirrorSession, PortForwarder, VersionPlace};
pub use settings::ClientSettings;
pub use trouble::Trouble;
pub use window::{WindowClient, WindowObserver};
