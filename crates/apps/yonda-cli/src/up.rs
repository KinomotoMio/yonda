use std::io::Write;
use std::sync::Arc;

use yonda_client::MirrorEvent;
use yonda_protocol::call::CallState;
use yonda_unix::signals;
use yonda_unix::system_ssh::{Failure, Options, SystemSshMirror};

use crate::support::{fail, say};

/// `yonda up <host>`: keep this machine's localhost in step with the host's project ports.
/// Everything that decides *what* happens lives in yonda-client; this only prints.
pub fn run(host: &str, ssh_args: &[String], remote_yonda: Option<&str>, include_all: bool, offset: u16) -> ! {
    let mirror = Arc::new(SystemSshMirror::new(Options {
        host: host.to_string(),
        ssh_args: ssh_args.to_vec(),
        remote_yonda: remote_yonda.map(str::to_string),
        include_all,
        offset,
        // Whoever types a command can also give an offset, and is told why.
        settle_for_another_port: false,
        gives_up: false,
        keeps_trying: false,
    }));

    let stopper = Arc::clone(&mirror);
    signals::on_termination(move |signal| {
        stopper.stop();
        std::process::exit(128 + signal)
    });

    let failure = match mirror.run(
        |event| show(host, &event),
        |line| {
            let _ = writeln!(std::io::stderr().lock(), "{line}");
        },
    ) {
        Err(failure) => failure,
        Ok(never) => match never {},
    };
    let message = failure.message(host);
    match failure {
        // The signal handler ends the process, with its own status.
        Failure::Stopped => std::process::exit(0),
        Failure::HostNotInstalled => fail(
            &format!("{message}. Install it there, or pass --remote-yonda PATH."),
            127,
        ),
        Failure::ConnectFailed { status, .. } if status != 0 => fail(&message, status),
        _ => fail(&message, 1),
    }
}

fn show(host: &str, event: &MirrorEvent) {
    match event {
        MirrorEvent::Connected { hostname } => {
            let name = hostname.as_ref().map(|name| format!(" ({name})")).unwrap_or_default();
            say(&format!("yonda: connected to {host}{name}"));
        }
        MirrorEvent::Mirrored { forward, source } => {
            let mut label = [source.project.as_deref(), Some(source.process.as_str())]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" · ");
            if forward.local_port != forward.remote_port {
                label.push_str(&format!(" (host port {})", forward.remote_port));
            }
            say(&format!("  + http://localhost:{}  {label}", forward.local_port));
        }
        MirrorEvent::Closed { forward } => say(&format!("  - localhost:{}  closed", forward.local_port)),
        MirrorEvent::Blocked { forward, .. } => say(&format!(
            "  ! localhost:{}  cannot listen here (port in use?); will keep trying",
            forward.local_port
        )),
        MirrorEvent::Disconnected { dropped_forwards } => {
            if *dropped_forwards > 0 {
                let plural = if *dropped_forwards == 1 { "" } else { "s" };
                say(&format!("  - {dropped_forwards} mirrored port{plural} dropped"));
            }
            say(&format!("yonda: connection to {host} lost"));
        }
        MirrorEvent::Reconnecting { after } => say(&format!("yonda: retrying in {}s", after.as_secs())),
        // Only an app asks for that.
        MirrorEvent::Unreached { .. } => {}
        // Each change to it was printed as it happened.
        MirrorEvent::Serving { .. } => {}
        // For whoever left. Somebody reading this is there.
        MirrorEvent::Noticing { .. } | MirrorEvent::Recipient(_) => {}
        MirrorEvent::Calling { calls } => {
            for asked in calls.iter().filter(|asked| asked.state == CallState::Waiting) {
                let place = asked
                    .local_port
                    .zip(asked.call.page.as_ref())
                    .map(|(port, page)| format!("  http://localhost:{port}{}", page.path));
                say(&format!("  ? {}{}", asked.call.question, place.unwrap_or_default()));
            }
        }
    }
}
