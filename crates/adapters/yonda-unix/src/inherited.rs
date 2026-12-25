//! What the programs started here are given of what is open here.

use std::os::fd::AsRawFd;

/// Keeps `open` from every program that is started from now on. A program has a copy of all
/// that is open here until it runs, `FD_CLOEXEC` or not. If anything on the machine lists the
/// ports that programs listen on, as `lsof` does, and `yonda host watch` of 0.2.0 every second,
/// and looks at such a copy of a socket as it is closed, macOS ends what waits on that socket
/// here, too: a read says "Bad file descriptor", though nobody closed it here. Done to a socket
/// that listens, it also befalls every connection accepted from then on.
///
/// It goes for this descriptor alone, and one cloned from it needs it for itself. To be done
/// at once: a program started between the opening and this still has a copy.
///
/// macOS 26 does not know `FD_CLOFORK` and passes over it. There it is only the way Yonda itself
/// lists ports now that does not bring this about.
pub(crate) fn keep_from_programs<T: AsRawFd>(open: T) -> T {
    #[cfg(target_os = "macos")]
    {
        // SAFETY: `open` is open, and the call only sets flags of it.
        unsafe { libc::fcntl(open.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC | FD_CLOFORK) };
    }
    open
}

/// <sys/fcntl.h>. The libc crate does not have it.
#[cfg(target_os = "macos")]
pub(crate) const FD_CLOFORK: libc::c_int = 2;
