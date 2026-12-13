//! What the host decided about a stream and what it had to go on, a line at a time, for
//! whoever asked to be told. Numbers only: nothing of what is on screen.
//!
//! This is for finding out why a stream behaves as it does on a connection, or with a
//! picture, that no test has. There is one listener for the process, because what is being
//! found out is how the parts act together; where the lines go (a file, on a desktop) is
//! the business of whoever listens.

use std::sync::OnceLock;

type Listener = Box<dyn Fn(&str) + Send + Sync>;

static LISTENER: OnceLock<Listener> = OnceLock::new();

/// Has every line from now on handed to `listener`. The first call decides; later ones
/// change nothing.
///
/// Seam (entry): a platform says where the lines go.
pub fn listen(listener: impl Fn(&str) + Send + Sync + 'static) {
    let _ = LISTENER.set(Box::new(listener));
}

/// Adds a line from outside the core: from what carries a stream, about how that went.
pub fn line(text: &str) {
    if let Some(listener) = LISTENER.get() {
        listener(text);
    }
}

pub(crate) fn write(line: std::fmt::Arguments) {
    if let Some(listener) = LISTENER.get() {
        listener(&line.to_string());
    }
}

macro_rules! trace {
    ($($arg:tt)*) => { $crate::trace::write(format_args!($($arg)*)) };
}
pub(crate) use trace;
