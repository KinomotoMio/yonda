//! Yonda on macOS and Linux: what the core needs from the system, and a host and a client
//! assembled from it.
//!
//! This crate is a platform adapter. The core (`crates/core`) decides; this supplies what
//! only a Unix system can: the `ssh` program to reach a host with, a socket for the host
//! program to listen on, the list of listening ports, the user's home directory, the
//! environment. Another platform gets a crate like this one beside it, with the same
//! things in it, and the programs (`crates/apps`) choose between them.
//!
//! | The core asks for | Here |
//! |---|---|
//! | `ports::PortSource` | [`ports`] (macOS so far) |
//! | `ports::Processes` | [`ports`], which stops a server (macOS so far) |
//! | a home directory, a host name, where system ports begin | [`system`] |
//! | `calls::CallStore` | [`calls`] |
//! | `notices::NoticeStore` | [`notices`] |
//! | whether somebody is at the machine | [`presence`] |
//! | when a connected client was heard, and telling other programs of it | [`connected`], with [`marks`] |
//! | `PortForwarder` | [`ssh_control`], kept alive by [`system_ssh`] |
//! | why a host could not be reached | [`connect_failure`], from what `ssh` wrote |
//! | the two-way stream a window channel runs over | [`connect`] (client), [`attach`] (host) |
//! | when a file was dropped, and getting it across | [`drop`] |
//! | settings, and where the trace goes | [`settings`] |
//!
//! [`signals`], [`clipboard`] and [`app`] are for the programs: being asked to stop, handing a
//! person a path to paste, and opening the app that tells them about a call or finding the one
//! an agent runs in. [`limited`] runs
//! a program that may never finish. [`condition`] is what the open app says of itself,
//! and [`doctor`] what a person or an agent is told when something does not work. [`microphone`]
//! puts a plug-in where macOS's audio service finds it.
#![cfg(unix)]

pub mod app;
pub mod attach;
pub mod attention;
pub mod calls;
pub mod clipboard;
pub mod condition;
pub mod connect;
pub mod connect_failure;
pub mod connected;
pub mod doctor;
pub mod drop;
mod inherited;
pub mod limited;
#[cfg(target_os = "macos")]
mod listeners_macos;
pub mod marks;
pub mod microphone;
pub mod notices;
pub mod ports;
#[cfg(target_os = "macos")]
mod ports_macos;
pub mod presence;
#[cfg(target_os = "macos")]
mod processes_macos;
pub mod settings;
pub mod shell;
pub mod signals;
pub mod ssh_control;
pub mod system;
pub mod system_ssh;
#[cfg(target_os = "macos")]
mod table_macos;

/// Every strategy a host on this platform can be told to use: the core's for pacing, and
/// the direct connection's for transport.
pub fn strategies() -> Vec<yonda_protocol::strategy::Strategy> {
    let mut all = yonda_host::pacing::strategies();
    all.extend(yonda_direct::strategies());
    all.extend(yonda_host::repair::strategies());
    all
}

/// Whether something let go of here is gone within a few seconds. A program that another test
/// starts at that moment has a copy of every open file until it is running.
#[cfg(test)]
fn soon(is_so: impl Fn() -> bool) -> bool {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !is_so() {
        if std::time::Instant::now() >= until {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    true
}
