//! The host side of Yonda: the machine that stays put. Six things, each its own module:
//!
//! - [`calls`]: an agent here that needs a person, and what they answer;
//! - [`notices`]: that an agent here stopped or waits, for a person who is not looking;
//! - [`ports`]: which of its dev servers to offer a client, when to say so, and stopping one;
//! - [`share`]: its windows, shown to a client and acted on from there;
//! - [`pacing`]: how much video to send, by exchangeable strategies;
//! - [`record`]: what each stream and its path did, kept to be asked for and played back.
//!
//! This crate is core: it is the same on every platform, and it reaches nothing outside
//! the process. What a platform has to supply comes in through an interface in the module
//! that needs it ([`ports::PortSource`], [`share::WindowProvider`], [`share::Offers`]), or
//! as a value ([`HostSettings`], a home directory, a host name). The platform crates under
//! `crates/adapters` implement and supply them; see `docs/architecture.md`.

pub mod attention;
pub mod away;
pub mod calls;
pub mod connection;
pub mod demo;
pub mod notices;
pub mod pacing;
pub mod ports;
pub mod record;
pub mod repair;
pub mod settings;
pub mod share;
pub mod trace;

pub use ports::{MirrorPolicy, PortSource, PortWatcher, ProjectResolver};
pub use settings::HostSettings;
