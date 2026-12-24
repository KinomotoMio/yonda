//! Why `ssh` did not get to a host, from what it wrote and how it ended. The one place that
//! reads its words: what is said of it is up to whoever asks.

use yonda_client::Trouble;

/// `status` is the one `ssh` ended with. 255 is its own; any other is that of what it ran.
pub fn judge(errors: &str, status: i32) -> Trouble {
    match status {
        // A shell cannot run what it found, or finds nothing.
        126 | 127 => Trouble::NotInstalled,
        255 => not_let_in(errors),
        _ => Trouble::Other,
    }
}

/// The last line that tells is the one that decided it: before it may be a key that could not
/// be read, or an address that did not answer.
fn not_let_in(errors: &str) -> Trouble {
    // The ssh that was started for a machine on the way writes here too, before this one,
    // which then has no address to name.
    let has_way = errors.contains("UNKNOWN port 65535");
    match errors.lines().rev().find_map(|line| told_by(line, has_way)) {
        // Said some lines before that the check has failed.
        Some(Trouble::HostKey) if errors.contains("HOST IDENTIFICATION HAS CHANGED") => Trouble::HostKeyChanged,
        told => told.unwrap_or(Trouble::Other),
    }
}

fn told_by(line: &str, has_way: bool) -> Option<Trouble> {
    let says = |phrases: &[&str]| phrases.iter().any(|phrase| line.contains(phrase));
    let is_refused = says(&["Connection refused"]);
    // A greeting from over there is among these lines, and may say anything.
    let is_of_connecting = says(&["connect to host", "open failed: connect failed"]);
    let is_unreachable = says(&[
        "Connection timed out during banner exchange",
        "No route to host",
        "Network is unreachable",
        "Host is down",
    ]) || is_of_connecting && says(&["timed out"])
        || line.starts_with("Connection to ") && line.trim_end().ends_with("timed out");
    if says(&["Host key verification failed", "HOST IDENTIFICATION HAS CHANGED"]) {
        Some(Trouble::HostKey)
    } else if says(&["Could not resolve hostname"]) {
        Some(Trouble::NoSuchName)
    } else if says(&["Permission denied (", "Too many authentication failures"]) {
        Some(Trouble::NeedsAnswer)
    } else if (is_refused || is_unreachable) && has_way && line.contains("connect to host") {
        Some(Trouble::WayBlocked)
    } else if is_refused {
        Some(Trouble::Refused)
    } else if is_unreachable {
        Some(Trouble::Unreachable)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_ssh_writes_tells_what_stands_in_the_way() {
        let changed = "@@@@@@@@@@@@\n@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @\n@@@@@@@@@@@@\n\
                       Offending key in /x/known_hosts:3\nHost key verification failed.";
        for (errors, trouble) in [
            (
                "ssh: connect to host pro port 22: Connection refused\r\n",
                Trouble::Refused,
            ),
            (
                "ssh: connect to host pro port 22: Operation timed out",
                Trouble::Unreachable,
            ),
            (
                "ssh: connect to host pro port 22: No route to host",
                Trouble::Unreachable,
            ),
            (
                "Connection timed out during banner exchange\nConnection to 10.0.0.9 port 22 timed out",
                Trouble::Unreachable,
            ),
            (
                "ssh: Could not resolve hostname pro: nodename nor servname",
                Trouble::NoSuchName,
            ),
            (
                "No ED25519 host key is known\nHost key verification failed.",
                Trouble::HostKey,
            ),
            (changed, Trouble::HostKeyChanged),
            ("ann@pro: Permission denied (publickey,password).", Trouble::NeedsAnswer),
            (
                "ssh: connect to host way port 22: Connection refused\nConnection closed by UNKNOWN port 65535",
                Trouble::WayBlocked,
            ),
            (
                "channel 0: open failed: connect failed: Connection refused\nstdio forwarding failed\n\
                 Connection closed by UNKNOWN port 65535",
                Trouble::Refused,
            ),
            (
                "Load key \"/x/id\": Permission denied\nssh: connect to host pro port 22: Connection refused",
                Trouble::Refused,
            ),
            (
                "Load key \"/x/id\": Permission denied\nConnection closed by 10.0.0.9 port 22",
                Trouble::Other,
            ),
            (
                "Idle sessions are timed out after 15 minutes.\nConnection closed by 10.0.0.9 port 22",
                Trouble::Other,
            ),
            ("", Trouble::Other),
        ] {
            assert_eq!(judge(errors, 255), trouble, "{errors}");
        }
    }

    #[test]
    fn only_a_status_of_its_own_is_about_the_way() {
        let refused = "ssh: connect to host pro port 22: Connection refused";
        assert_eq!(judge(refused, 127), Trouble::NotInstalled);
        assert_eq!(judge("cannot execute", 126), Trouble::NotInstalled);
        assert_eq!(judge(refused, 1), Trouble::Other);
    }
}
