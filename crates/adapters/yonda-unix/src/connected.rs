//! Whether somebody is connected to this machine from another device. Their client runs
//! `yonda host watch` here for as long as it is, and that says so with a [mark](crate::marks)
//! under `$YONDA_HOME/connected` or `~/.yonda/connected`.

use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::sync::mpsc::RecvTimeoutError;
use std::time::Instant;

use yonda_host::connection::Connection;
use yonda_protocol::attention::ViewerActivity;

use crate::marks::{Mark, is_any};
use crate::system;

fn under(state: &Path) -> PathBuf {
    state.join("connected")
}

/// Whether a client is connected right now.
pub fn is_anybody() -> bool {
    is_any(&under(&system::state_directory()))
}

/// Says that a client is connected, until this process ends or the client falls silent, and
/// again once it is heard. `client` is what it writes.
pub fn while_heard(client: impl Read + Send + 'static) {
    follow(client, Mark::new(under(&system::state_directory())));
}

fn follow(mut client: impl Read + Send + 'static, mark: Mark) {
    let mut connection = Connection::default();
    // Before anything else is done for the client. If it cannot be said, there is nobody here
    // to tell why, and the client is served all the same.
    let _ = mark.set(true);
    let (heard, hears) = std::sync::mpsc::sync_channel(8);
    std::thread::spawn(move || {
        let mut buffer = [0u8; 256];
        let mut line = Vec::new();
        loop {
            match client.read(&mut buffer) {
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Ok(0) | Err(_) => return,
                Ok(n) => {
                    let mut report = None;
                    for byte in &buffer[..n] {
                        if *byte == b'\n' {
                            if let Ok(info) = serde_json::from_slice::<ViewerActivity>(&line)
                                && !info.device.is_empty()
                                && info.device.len() <= 64
                                && info.label.len() <= 256
                            {
                                report = Some(info);
                            }
                            line.clear();
                        } else if line.len() < 2048 {
                            line.push(*byte);
                        }
                    }
                    if heard.send((Instant::now(), report)).is_err() {
                        return;
                    }
                }
            }
        }
    });
    std::thread::spawn(move || {
        let mut viewer = crate::attention::Registration::new();
        loop {
            let heard = match connection.gone_in(Instant::now()) {
                Some(left) => hears.recv_timeout(left),
                None => hears.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match heard {
                Ok((at, ref activity)) => {
                    connection.heard(at);
                    if let Some(info) = activity {
                        let _ = viewer.update(info.clone());
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => connection.ended(),
            }
            let live = connection.is_there(Instant::now());
            if !live {
                viewer.clear();
            }
            let _ = mark.set(live);
            // What is said now stays said for as long as this process runs.
            while heard == Err(RecvTimeoutError::Disconnected) {
                std::thread::park();
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::os::unix::net::UnixStream;
    use std::time::Duration;

    use super::*;
    use crate::inherited::keep_from_programs;

    fn becomes(state: &Path, is_connected: bool) -> bool {
        (0..500).any(|_| {
            std::thread::sleep(Duration::from_millis(10));
            is_any(&under(state)) == is_connected
        })
    }

    #[test]
    fn a_client_that_gave_signs_is_gone_with_its_connection_and_an_old_one_stays() {
        let state = std::env::temp_dir().join(format!("yonda-connected-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&state);
        // Other tests start programs, and list ports, at the same time.
        let (mut client, here) = {
            let (client, here) = UnixStream::pair().unwrap();
            (keep_from_programs(client), keep_from_programs(here))
        };
        follow(here, Mark::new(under(&state)));
        assert!(is_any(&under(&state)), "at once");
        client.write_all(yonda_protocol::SIGN_OF_LIFE).unwrap();
        std::thread::sleep(Duration::from_millis(50));
        assert!(is_any(&under(&state)));
        drop(client);
        assert!(becomes(&state, false));

        // Version 0.2.0 has nothing to say, and leaves it at that from the start.
        follow(std::io::empty(), Mark::new(under(&state)));
        std::thread::sleep(Duration::from_millis(50));
        assert!(is_any(&under(&state)));
        std::fs::remove_dir_all(&state).unwrap();
    }
}
