//! Runs a clean-up action when the process is asked to stop.

use std::ffi::c_void;
use std::sync::atomic::{AtomicI32, Ordering};

static WAKE_PIPE: AtomicI32 = AtomicI32::new(-1);

/// Only what is allowed inside a signal handler: one `write` to a pipe.
extern "C" fn notify(signal: libc::c_int) {
    let fd = WAKE_PIPE.load(Ordering::Relaxed);
    if fd >= 0 {
        let byte = signal as u8;
        // SAFETY: `write` is async-signal-safe and `byte` outlives the call.
        unsafe { libc::write(fd, (&raw const byte).cast::<c_void>(), 1) };
    }
}

/// Calls `action` with the signal number on SIGINT or SIGTERM, from an ordinary thread.
///
/// The signals get handlers, not "ignore": handlers are reset in child processes, so the
/// `ssh` this program starts keeps its normal behaviour.
pub fn on_termination(action: impl FnOnce(i32) + Send + 'static) {
    on(&[libc::SIGINT, libc::SIGTERM], action);
}

/// As [`on_termination`], and also on SIGQUIT and when the terminal is closed, unless this process was told
/// to outlive that, as by `nohup`.
pub fn on_termination_or_hangup(action: impl FnOnce(i32) + Send + 'static) {
    // SAFETY: a null handler only asks for the present one, for which zero is a value.
    let is_ignored = unsafe {
        let mut present: libc::sigaction = std::mem::zeroed();
        libc::sigaction(libc::SIGHUP, std::ptr::null(), &mut present);
        present.sa_sigaction == libc::SIG_IGN
    };
    let signals = [libc::SIGINT, libc::SIGTERM, libc::SIGQUIT, libc::SIGHUP];
    on(&signals[..if is_ignored { 3 } else { 4 }], action);
}

fn on(signals: &[libc::c_int], action: impl FnOnce(i32) + Send + 'static) {
    let mut ends = [0 as libc::c_int; 2];
    // SAFETY: `ends` has room for the two descriptors.
    if unsafe { libc::pipe(ends.as_mut_ptr()) } != 0 {
        return;
    }
    for fd in ends {
        // SAFETY: `fd` was just returned by `pipe`. Children must not inherit either end.
        unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) };
    }
    WAKE_PIPE.store(ends[1], Ordering::Relaxed);

    for &signal in signals {
        // SAFETY: the structure is fully initialised before use, and `notify` is a valid handler.
        unsafe {
            let mut handler: libc::sigaction = std::mem::zeroed();
            handler.sa_sigaction = notify as extern "C" fn(libc::c_int) as usize;
            handler.sa_flags = libc::SA_RESTART;
            libc::sigemptyset(&mut handler.sa_mask);
            libc::sigaction(signal, &handler, std::ptr::null_mut());
        }
    }

    std::thread::spawn(move || {
        let mut byte = 0u8;
        loop {
            // SAFETY: `byte` is writable for one byte.
            let read = unsafe { libc::read(ends[0], (&raw mut byte).cast::<c_void>(), 1) };
            if read == 1 {
                return action(i32::from(byte));
            }
            if read < 0 && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return;
        }
    });
}
