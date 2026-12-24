//! Reaching a host's windows from a desktop machine: through the system `ssh`, and beside
//! it the direct connection the host offers there.
//!
//! This is one transport for [`WindowClient`]. A phone, or a machine without `ssh`, needs
//! another, and nothing in `window` changes for it.

use std::io::{self, Read};
use std::sync::Arc;

use yonda_client::ClientSettings;
use yonda_client::window::{ConnectionFailure, ConnectionFailureKind, WindowClient, WindowObserver};

use crate::connect_failure;
use crate::ssh_control::SshControl;

/// Connects through the system `ssh`, sharing `yonda up`'s connection when one is open.
pub fn over_system_ssh(
    control: &SshControl,
    remote_yonda: Option<&str>,
    observer: Arc<dyn WindowObserver>,
    settings: &ClientSettings,
) -> io::Result<Arc<WindowClient>> {
    use std::process::{Command, Stdio};

    use crate::ssh_control::exit_code;
    use crate::system_ssh::{host_command, outlive};

    let mut ssh = Command::new("ssh")
        .args(control.session_arguments(&host_command(remote_yonda, "host attach")))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let input = ssh.stdin.take().expect("stdin is piped");
    outlive(&input);
    let output = ssh.stdout.take().expect("stdout is piped");
    let mut errors = ssh.stderr.take().expect("stderr is piped");
    let host = control.host.clone();
    let complaints = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = errors.read_to_string(&mut text);
        text
    });

    // The direct connection goes where `ssh` goes, if `ssh` goes there itself.
    let connector = settings.direct.then(|| {
        let (control, notes) = (control.clone(), settings.notes);
        yonda_direct::connector(
            move || address_ssh_connects_to(&control, notes),
            Arc::new(move |what| note(notes, format_args!("{what}"))),
        )
    });
    let finish = move || {
        let status = ssh.wait().map(exit_code).unwrap_or(1);
        let complaint = complaints.join().unwrap_or_default();
        ssh_failure(&host, status, &complaint)
    };
    Ok(WindowClient::over(output, input, observer, finish, connector))
}

fn ssh_failure(host: &str, status: i32, complaint: &str) -> Option<ConnectionFailure> {
    let last_line = complaint.lines().map(str::trim).rfind(|line| !line.is_empty());
    // A failed exec of an explicit path can return 126. The discovery
    // script returns 127 after exhausting the search paths.
    let kind = match status {
        0 => return None,
        126 | 127 => ConnectionFailureKind::HelperUnavailable,
        _ => ConnectionFailureKind::Transport,
    };
    let message = match (status, last_line) {
        (127, _) => format!("yonda is not installed on {host}"),
        (_, Some(line)) => line.to_string(),
        (status, None) => format!("ssh exited with status {status}"),
    };
    let trouble = Some(connect_failure::judge(complaint, status));
    Some(ConnectionFailure {
        kind,
        message,
        trouble,
        code: None,
    })
}

/// Connects to the host program on this machine, at the socket it listens on (see
/// `attach`): for asking it things from where it runs. No direct connection is taken up;
/// there is nothing between the two to shorten.
pub fn over_socket(path: &std::path::Path, observer: Arc<dyn WindowObserver>) -> io::Result<Arc<WindowClient>> {
    use std::os::unix::net::UnixStream;

    /// The sending half: closes its direction when dropped, which is how the host program
    /// learns this side is done.
    struct Sending(UnixStream);

    impl io::Write for Sending {
        fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
            self.0.write(buffer)
        }
        fn flush(&mut self) -> io::Result<()> {
            self.0.flush()
        }
    }

    impl Drop for Sending {
        fn drop(&mut self) {
            let _ = self.0.shutdown(std::net::Shutdown::Write);
        }
    }

    let stream = UnixStream::connect(path)?;
    let reader = stream.try_clone()?;
    Ok(WindowClient::over(reader, Sending(stream), observer, || None, None))
}

/// Says what became of the direct connection, to whoever asked to be told.
fn note(wanted: bool, what: std::fmt::Arguments) {
    if wanted {
        eprintln!("yonda: direct: {what}");
    }
}

/// Where `ssh` would connect for this host, if it connects there itself. Through a jump
/// host or a proxy command the host is somewhere this machine may not reach at all, and
/// then there is no direct connection to try.
fn address_ssh_connects_to(control: &SshControl, notes: bool) -> Option<std::net::IpAddr> {
    use std::net::ToSocketAddrs;
    use std::process::{Command, Stdio};

    let output = Command::new("ssh")
        .args(&control.extra_args)
        .arg("-G")
        .arg(&control.host)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let settings = String::from_utf8_lossy(&output.stdout);
    let setting = |name: &str| {
        settings
            .lines()
            .find_map(|line| line.strip_prefix(name)?.strip_prefix(' '))
            .map(str::trim)
            .filter(|value| !value.is_empty())
    };
    if let Some(through) = ["proxyjump", "proxycommand"]
        .into_iter()
        .find_map(|name| setting(name).filter(|value| *value != "none"))
    {
        note(notes, format_args!("ssh reaches the host through {through}"));
        return None;
    }
    let name = setting("hostname")?;
    let address = (name, 0).to_socket_addrs().ok()?.next()?.ip();
    Some(address)
}

#[cfg(test)]
mod tests {
    use yonda_client::Trouble;

    use super::*;

    #[test]
    fn an_explicit_helper_that_cannot_be_executed_keeps_the_shell_diagnostic() {
        let failure = ssh_failure("1", 126, "cannot execute").unwrap();
        assert_eq!(failure.kind, ConnectionFailureKind::HelperUnavailable);
        assert_eq!(failure.message, "cannot execute");
        let silent = ssh_failure("1", 126, "").unwrap();
        assert_eq!(silent.kind, ConnectionFailureKind::HelperUnavailable);
        assert_eq!(silent.message, "ssh exited with status 126");
    }

    #[test]
    fn ssh_status_and_the_last_nonempty_diagnostic_determine_the_message() {
        let host = "1";
        assert_eq!(ssh_failure(host, 0, "a warning"), None);
        let missing = ssh_failure(host, 127, "missing").unwrap();
        assert_eq!(missing.message, format!("yonda is not installed on {host}"));
        assert_eq!(missing.kind, ConnectionFailureKind::HelperUnavailable);
        let transport = ssh_failure(host, 255, "warning\n  stopped  \n\n").unwrap();
        assert_eq!(transport.message, "stopped");
        assert_eq!(transport.kind, ConnectionFailureKind::Transport);
        assert_eq!(transport.trouble, Some(Trouble::Other));
        assert_eq!(missing.trouble, Some(Trouble::NotInstalled));
        // All of it is looked at, though only the last line is the message.
        let through = "ssh: connect to host way port 22: Connection refused\nConnection closed by UNKNOWN port 65535";
        let way = ssh_failure(host, 255, through).unwrap();
        assert_eq!(way.message, "Connection closed by UNKNOWN port 65535");
        assert_eq!(way.trouble, Some(Trouble::WayBlocked));
        assert_eq!(ssh_failure(host, 1, "\n ").unwrap().message, "ssh exited with status 1");
        assert_eq!(
            ssh_failure(host, 1, &missing.message).unwrap().kind,
            ConnectionFailureKind::Transport
        );
    }
}
