//! What `yonda doctor` finds out about this machine, and through ssh about another. Looking
//! and judging are apart: [`facts`] and [`hooks`] look, and [`judge`] says what it means, so
//! that every case can be made up in a test. [`there`] is the way to the other machine.
//!
//! It changes nothing. It makes no directory, asks for no permission, opens no app, and runs
//! no `yonda` it finds. What macOS allows the app it takes from the app ([`crate::condition`]),
//! because asked from here macOS would answer for the terminal.

mod facts;
mod hooks;
mod judge;
mod there;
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

/// Whether `host` can be reached as Yonda does it, and how things stand there. With it, ssh's
/// last line if only that explains what is wrong. It may hold names, so it is no part of the
/// report.
pub fn there(host: &str, ssh_args: &[String], remote_yonda: Option<&str>) -> (Report, Option<String>) {
    let homes = Around::from_environment().homes();
    let (report, said) = there::judge(&there::ask(host, ssh_args, remote_yonda));
    (tidy::report(report, &homes), said.map(|said| tidy::text(&said, &homes)))
}
