//! What `yonda doctor` finds out about this machine. Looking and judging are apart: [`facts`]
//! and [`hooks`] look, and [`judge`] says what it means, so that every case can be made up in
//! a test.
//!
//! It changes nothing. It makes no directory, asks for no permission, opens no app, and runs
//! no `yonda` it finds. What macOS allows the app it takes from the app ([`crate::condition`]),
//! because asked from here macOS would answer for the terminal.

mod facts;
mod hooks;
mod judge;
mod tidy;

use yonda_protocol::doctor::Report;

use facts::Around;

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// How things stand on this machine, as seen from this process.
pub fn here() -> Report {
    let around = Around::from_environment();
    let homes = around.homes();
    tidy::report(
        Report::new(VERSION, judge::findings(&facts::look(&around)), None),
        &homes,
    )
}
