use yonda_protocol::stop::{Came, Stopped};

use crate::support::{UsageError, fail, say, warn};

pub fn port(text: &str) -> Result<u16, UsageError> {
    let port = text.parse().ok().filter(|&port: &u16| port > 0);
    port.ok_or_else(|| UsageError(format!("{text} is not the number of a port")))
}

/// A process as a client saw it: its number, and when it was started, in microseconds since 1970.
pub fn seen(text: &str) -> Result<(i32, u64), UsageError> {
    let parts = text.split_once(':');
    let seen = parts.and_then(|(pid, started)| Some((pid.parse().ok()?, started.parse().ok()?)));
    seen.ok_or_else(|| UsageError("--as takes <pid>:<started>, as `yonda host ports --json` has them".to_string()))
}

/// `yonda host stop <port>`: stops a server of this machine. What a client runs over SSH.
#[cfg(unix)]
pub fn run_here(port: u16, seen: Option<(i32, u64)>, forced: bool, json: bool) {
    match yonda_unix::ports::stop(port, seen, forced) {
        Some(stopped) => end(&stopped, forced, json),
        None => fail("this platform cannot act as a host yet", 1),
    }
}

/// `yonda stop <host> <port>`: has the host stop one of its servers.
#[cfg(unix)]
pub fn run(host: &str, port: u16, forced: bool, ssh_args: &[String], remote_yonda: Option<&str>) {
    use yonda_unix::ssh_control::SshControl;

    let control = SshControl::new(host, ssh_args, &SshControl::default_state_directory());
    match yonda_unix::system_ssh::stop_server(&control, remote_yonda, port, None, forced) {
        Ok(stopped) => end(&stopped, forced, false),
        Err(reason) => fail(&reason, 1),
    }
}

#[cfg(not(unix))]
pub fn run_here(_: u16, _: Option<(i32, u64)>, _: bool, _: bool) {
    fail("this platform cannot act as a host yet", 1)
}

#[cfg(not(unix))]
pub fn run(_: &str, _: u16, _: bool, _: &[String], _: Option<&str>) {
    fail("`yonda stop` is not available on this platform yet", 1)
}

/// Says what came of it. Nothing listening there any more is what was asked for.
#[cfg_attr(not(unix), allow(dead_code))]
fn end(stopped: &Stopped, forced: bool, json: bool) {
    match (json, stopped.is_over()) {
        (true, _) => say(&stopped.encoded()),
        (false, true) => say(&sentence(stopped, forced)),
        (false, false) => warn(&sentence(stopped, forced)),
    }
    std::process::exit(i32::from(!stopped.is_over()))
}

fn sentence(stopped: &Stopped, forced: bool) -> String {
    let port = stopped.port;
    let mut said = match stopped.came {
        Came::Closed => format!("Stopped the server on port {port}."),
        Came::Again => {
            format!(
                "The server on port {port} was stopped, and its project is served there again: \
                 something keeps it running, or was waiting for the port."
            )
        }
        Came::Still if forced => format!("The server on port {port} has not ended, not even by force."),
        Came::Still => format!(
            "The server on port {port} was asked to stop, and it or what starts it has not yet ended. \
             While it is served, --force ends all of it at once; what it has not saved is lost."
        ),
        Came::Other => format!("Something else is served on port {port} by now. Nothing was stopped."),
        Came::Gone => format!("Nothing is served on port {port}."),
        Came::Refused => format!(
            "Yonda does not stop what listens on port {port}. It stops this user's project servers, as \
             `yonda host ports` shows them, but not the one this command runs in, nor one with vim or another \
             editor open inside."
        ),
        Came::Agent => format!("An agent is at work inside the server on port {port}. It was left running."),
        Came::Unknown => {
            format!("The host says something of port {port} that this version of yonda does not know.")
        }
    };
    match stopped.also.as_slice() {
        [] => {}
        [one] => said.push_str(&format!(" Port {one} closed with it.")),
        [most @ .., last] => {
            let most: Vec<String> = most.iter().map(u16::to_string).collect();
            said.push_str(&format!(" Ports {} and {last} closed with it.", most.join(", ")));
        }
    }
    said
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_closed_with_it_is_named() {
        let said = |also: &[u16]| {
            let (came, also) = (Came::Closed, also.to_vec());
            sentence(&Stopped { port: 5173, came, also }, false)
        };
        assert_eq!(said(&[]), "Stopped the server on port 5173.");
        assert_eq!(said(&[1]), "Stopped the server on port 5173. Port 1 closed with it.");
        assert_eq!(
            said(&[1, 2, 3]),
            "Stopped the server on port 5173. Ports 1, 2 and 3 closed with it."
        );
    }

    #[test]
    fn a_process_is_given_as_it_was_seen() {
        assert_eq!(seen("71:1766000000123456").ok(), Some((71, 1_766_000_000_123_456)));
        for wrong in ["71", "71:", ":5", "a:5", "71:-5"] {
            assert!(seen(wrong).is_err(), "{wrong}");
        }
        assert!(port("5173").is_ok() && port("0").is_err() && port("65536").is_err());
    }
}
