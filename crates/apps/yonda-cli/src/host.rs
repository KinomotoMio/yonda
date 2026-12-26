use std::io::Write;
use std::time::Duration;

use yonda_host::PortWatcher;
use yonda_protocol::HostMessage;

use crate::support::{fail, say};

#[cfg(unix)]
fn watcher(include_all: bool) -> PortWatcher {
    yonda_unix::ports::watcher(include_all).unwrap_or_else(|| fail("this platform cannot act as a host yet", 1))
}

#[cfg(not(unix))]
fn watcher(_include_all: bool) -> PortWatcher {
    fail("this platform cannot act as a host yet", 1)
}

/// `yonda host ports`: what this machine would offer to a client right now.
pub fn run_ports(include_all: bool, json: bool) {
    let ports = watcher(include_all).current_ports();
    if json {
        say(HostMessage::snapshot(ports).encoded_line().trim_end());
        return;
    }
    if ports.is_empty() {
        say(if include_all {
            "No listening TCP ports."
        } else {
            "No project ports. Use --all to include every listening port."
        });
        return;
    }
    let mut rows = vec![["PORT", "PROJECT", "PROCESS", "DIRECTORY"].map(String::from)];
    for port in &ports {
        rows.push([
            port.port.to_string(),
            port.project.clone().unwrap_or_else(|| "-".to_string()),
            port.process.clone(),
            port.cwd.clone().unwrap_or_else(|| "-".to_string()),
        ]);
    }
    let width = |column: usize| rows.iter().map(|row| row[column].chars().count()).max().unwrap_or(0);
    let widths = [width(0), width(1), width(2)];
    for row in &rows {
        let mut line = String::new();
        for (cell, width) in row.iter().zip(widths) {
            line.push_str(cell);
            line.extend(std::iter::repeat_n(' ', width - cell.chars().count() + 2));
        }
        line.push_str(&row[3]);
        say(&line);
    }
}

/// `yonda host watch`: the stream a client reads over SSH, one JSON object per line.
pub fn run_watch(include_all: bool, interval: Duration) -> ! {
    let mut watcher = watcher(include_all);
    watcher.interval = interval;
    #[cfg(unix)]
    {
        // Somebody elsewhere has a page of this machine open.
        yonda_unix::system::stay_awake();
        // Run on this machine itself, it means nobody elsewhere.
        if yonda_unix::system::is_over_ssh() {
            watcher.listens = true;
            yonda_unix::connected::while_heard(std::io::stdin());
        }
    }
    // A closed connection shows up as a failed write, which ends the process. (Rust programs
    // start with SIGPIPE ignored, so the write fails instead of killing us mid-line.)
    #[cfg(unix)]
    let route = yonda_unix::attention::notify_viewer;
    #[cfg(not(unix))]
    let route = || None;
    watcher.run_routed(route, |message| {
        let mut out = std::io::stdout().lock();
        out.write_all(message.encoded_line().as_bytes())
            .and_then(|()| out.flush())
            .is_ok()
    });
    std::process::exit(0)
}

/// `yonda host attach`: joins this command's input and output to the host program's socket,
/// so a client that ran it over SSH is talking to the host program. Carries bytes, nothing more.
#[cfg(unix)]
pub fn run_attach(socket: Option<&str>) -> ! {
    use yonda_protocol::attach::{FRAME_CONTROL, ServerMessage, refusal, write_frame};
    use yonda_unix::attach::{default_socket_path, join_standard_streams};

    let path = socket.map(std::path::PathBuf::from).unwrap_or_else(default_socket_path);
    if join_standard_streams(&path).is_ok() {
        std::process::exit(0)
    }
    // Said in the channel's own terms, so the client can show it to the person.
    let name = yonda_unix::system::hostname().unwrap_or_else(|| "the host".to_string());
    let message = ServerMessage::Error {
        message: format!("{name} is not sharing its windows. Open Yonda there and switch on sharing in its settings."),
        code: Some(refusal::NOT_SHARING.to_string()),
    };
    let mut out = std::io::stdout().lock();
    let _ = write_frame(&mut out, FRAME_CONTROL, &message.encode()).and_then(|()| out.flush());
    std::process::exit(3)
}

/// The PNG a waiting question points at. No path or source number is taken from the viewer.
#[cfg(unix)]
pub fn run_picture(number: u32) {
    let now = std::time::UNIX_EPOCH.elapsed().map_or(0, |s| s.as_secs());
    let bytes = yonda_unix::calls::here()
        .picture(number, now)
        .unwrap_or_else(|error| fail(&error, 1));
    if let Err(error) = std::io::stdout().lock().write_all(&bytes) {
        fail(&format!("could not send the picture: {error}"), 1)
    }
}

#[cfg(not(unix))]
pub fn run_picture(_: u32) {
    fail("calls are not available on this platform yet", 1)
}

/// `yonda host answer <number>`: keeps the answer somebody gave on another machine to a call
/// made on this one. Standard input is the answer as a line of JSON, then the picture (PNG)
/// of what they saw, if there is one.
#[cfg(unix)]
pub fn run_answer(number: u32) {
    use std::io::{BufRead, Read};
    use yonda_protocol::call::{Answer, decode};

    let mut input = std::io::stdin().lock();
    let (mut line, mut picture) = (String::new(), Vec::new());
    if let Err(error) = input.read_line(&mut line).and_then(|_| input.read_to_end(&mut picture)) {
        fail(&format!("could not read the answer: {error}"), 1);
    }
    let Some(answer) = decode::<Answer>(&line) else {
        fail("this version of yonda does not understand that answer", 1);
    };
    let picture = Some(picture.as_slice()).filter(|picture| !picture.is_empty());
    if let Err(error) = yonda_unix::calls::here().answer(number, &answer, picture) {
        fail(&error, 1);
    }
}

#[cfg(not(unix))]
pub fn run_answer(_: u32) {
    fail("calls are not available on this platform yet", 1)
}

/// `yonda host later <number> [<seconds>]`: somebody on another machine says not now to a call
/// made on this one, and is to be told of it again after so long.
#[cfg(unix)]
pub fn run_later(number: u32, seconds: Option<u64>) {
    let now = std::time::UNIX_EPOCH.elapsed().map_or(0, |since| since.as_secs());
    if let Err(error) = yonda_unix::calls::here().put_off(number, now, seconds) {
        fail(&error, 1);
    }
}

#[cfg(not(unix))]
pub fn run_later(_: u32, _: Option<u64>) {
    fail("calls are not available on this platform yet", 1)
}

/// `yonda host report`: the record of the latest stream this machine sent, asked of the
/// host program here.
#[cfg(unix)]
pub fn run_report(socket: Option<&str>, back: u32, output: Option<&str>, every: u64) {
    let path = socket
        .map(std::path::PathBuf::from)
        .unwrap_or_else(yonda_unix::attach::default_socket_path);
    crate::window_commands::run_report_here(&path, back, output, every);
}

/// `yonda host pacing|transport|repair [<strategy>]`: what the host program here paces
/// its streams by, carries its direct connections with and answers a loss with, after
/// choosing `strategy` for that `layer` if one is given.
#[cfg(unix)]
pub fn run_choose(socket: Option<&str>, layer: &str, strategy: Option<&str>) {
    use crate::window_commands::Asked;
    let path = socket
        .map(std::path::PathBuf::from)
        .unwrap_or_else(yonda_unix::attach::default_socket_path);
    let asked = match layer {
        "pacing" => Asked {
            pacing: strategy,
            ..Asked::default()
        },
        "transport" => Asked {
            transport: strategy,
            ..Asked::default()
        },
        _ => Asked {
            repair: strategy,
            ..Asked::default()
        },
    };
    crate::window_commands::run_choose_here(&path, &asked);
}

/// `yonda host serve --demo`: a host program with made-up windows, for checking the window
/// channel without a screen. The real one is a platform app, because capturing windows needs
/// the desktop session and its permissions.
#[cfg(unix)]
pub fn run_serve(demo: bool, socket: Option<&str>) -> ! {
    use std::sync::Arc;

    use yonda_host::demo::DemoProvider;
    use yonda_unix::attach::{AttachServer, default_socket_path};

    if !demo {
        fail(
            "only `yonda host serve --demo` exists here; real windows are shared by the Yonda app",
            2,
        );
    }
    let path = socket.map(std::path::PathBuf::from).unwrap_or_else(default_socket_path);
    let settings = yonda_unix::settings::host(|problem| crate::support::warn(&format!("yonda: {problem}")));
    match AttachServer::bind(&path, Arc::new(DemoProvider::default()), &settings) {
        Ok(server) => {
            say(&format!("yonda: serving demo windows at {}", path.display()));
            server.run();
            std::process::exit(0)
        }
        Err(error) => fail(&format!("cannot serve at {}: {error}", path.display()), 1),
    }
}

#[cfg(not(unix))]
pub fn run_attach(_: Option<&str>) -> ! {
    fail("this platform cannot act as a host yet", 1)
}

#[cfg(not(unix))]
pub fn run_report(_: Option<&str>, _: u32, _: Option<&str>, _: u64) {
    fail("this platform cannot act as a host yet", 1)
}

#[cfg(not(unix))]
pub fn run_choose(_: Option<&str>, _: &str, _: Option<&str>) {
    fail("this platform cannot act as a host yet", 1)
}

#[cfg(not(unix))]
pub fn run_serve(_: bool, _: Option<&str>) -> ! {
    fail("this platform cannot act as a host yet", 1)
}
