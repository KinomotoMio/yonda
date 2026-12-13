//! Settings as a desktop gives them: variables of the environment, read once when a program
//! starts. What they mean is the core's business (`HostSettings`, `ClientSettings`); this
//! is only where they are found, and the one place in this crate that looks.

use std::io::Write;
use std::sync::Mutex;
use std::time::Instant;

use yonda_client::ClientSettings;
use yonda_host::HostSettings;

fn variable(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

/// What the host program was told. `problems` hears of what could not be read.
pub fn host(problems: impl FnMut(String)) -> HostSettings {
    HostSettings::from_lookup(variable, problems)
}

/// What the client was told.
pub fn client() -> ClientSettings {
    ClientSettings::from_lookup(variable)
}

/// Has the host's trace written to the file `YONDA_TRACE` names, if it names one: a line
/// for each thing decided or measured, with the seconds since this was called in front.
pub fn trace_to_file() {
    let Some(path) = std::env::var_os("YONDA_TRACE") else {
        return;
    };
    let Ok(file) = std::fs::OpenOptions::new().create(true).append(true).open(path) else {
        return;
    };
    let file = Mutex::new((file, Instant::now()));
    yonda_host::trace::listen(move |line| {
        let mut file = file.lock().unwrap();
        let at = file.1.elapsed().as_secs_f64();
        let _ = writeln!(file.0, "{at:9.3} {line}");
    });
}
