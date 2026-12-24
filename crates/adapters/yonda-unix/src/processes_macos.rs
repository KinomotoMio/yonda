//! The processes on this Mac, through libproc: which there are, and what program each runs.

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;

use libc::{c_int, pid_t};

/// Where the program is that a process runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Executable {
    At(PathBuf),
    /// Replaced or removed while running (an upgrade, for instance), or the process has ended.
    Gone,
    /// The system will not say, as in a sandbox.
    Refused,
}

pub fn all_pids() -> Vec<pid_t> {
    // SAFETY: a null buffer of size 0 asks only for the count.
    let estimate = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
    if estimate <= 0 {
        return Vec::new();
    }
    let mut pids = vec![0 as pid_t; estimate as usize + 64];
    let bytes = (pids.len() * size_of::<pid_t>()) as c_int;
    // SAFETY: the buffer is valid for `bytes` bytes.
    let count = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), bytes) };
    if count <= 0 {
        return Vec::new();
    }
    pids.truncate(count as usize);
    pids.retain(|&pid| pid > 0);
    pids
}

pub fn executable(pid: pid_t) -> Executable {
    let mut buffer = [0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: the buffer is valid for its length.
    let length = unsafe { libc::proc_pidpath(pid, buffer.as_mut_ptr().cast(), buffer.len() as u32) };
    if length > 0 {
        let path = &buffer[..(length as usize).min(buffer.len())];
        return Executable::At(OsStr::from_bytes(path).into());
    }
    match std::io::Error::last_os_error().raw_os_error() {
        Some(libc::EPERM) => Executable::Refused,
        _ => Executable::Gone,
    }
}

/// The processes that led to this one, the nearest first.
pub fn ancestors() -> Vec<pid_t> {
    let mut all = Vec::new();
    let mut pid = std::process::id() as pid_t;
    while let Some(parent) = parent(pid).filter(|parent| *parent > 1 && !all.contains(parent)) {
        all.push(parent);
        pid = parent;
    }
    all
}

/// Asked in the one way that is also answered for somebody else's: between a shell and its
/// terminal there is `login`, which is the system's.
pub fn parent(pid: pid_t) -> Option<pid_t> {
    // SAFETY: plain numbers and arrays of them, for which zero is a value.
    let mut info: libc::proc_bsdshortinfo = unsafe { std::mem::zeroed() };
    let size = size_of::<libc::proc_bsdshortinfo>() as c_int;
    // SAFETY: the buffer is valid for `size` bytes.
    let length = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDT_SHORTBSDINFO, 0, (&raw mut info).cast(), size) };
    (length == size).then_some(info.pbsi_ppid as pid_t)
}

/// Whether the process is this user's. Another who is logged in has their own Yonda.
pub fn is_own(pid: pid_t) -> bool {
    // SAFETY: takes nothing and returns a number.
    information(pid).is_some_and(|info| info.pbi_uid == unsafe { libc::getuid() })
}

/// When the process was started, in seconds since 1970. `None` if the system will not say.
pub fn started_at(pid: pid_t) -> Option<u64> {
    information(pid).map(|info| info.pbi_start_tvsec)
}

/// The same in microseconds, which is as exactly as the system keeps it.
pub fn started_exactly(info: &libc::proc_bsdinfo) -> u64 {
    info.pbi_start_tvsec * 1_000_000 + info.pbi_start_tvusec
}

pub fn information(pid: pid_t) -> Option<libc::proc_bsdinfo> {
    // SAFETY: plain numbers and arrays of them, for which zero is a value.
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = size_of::<libc::proc_bsdinfo>() as c_int;
    // SAFETY: the buffer is valid for `size` bytes.
    let length = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, (&raw mut info).cast(), size) };
    (length == size).then_some(info)
}

pub fn process_name(pid: pid_t) -> String {
    if let Executable::At(path) = executable(pid)
        && let Some(name) = path.file_name()
    {
        return name.to_string_lossy().into_owned();
    }
    let mut buffer = [0u8; 4096];
    // SAFETY: the buffer is valid for its length.
    if unsafe { libc::proc_name(pid, buffer.as_mut_ptr().cast(), buffer.len() as u32) } > 0 {
        return until_nul(&buffer);
    }
    format!("pid {pid}")
}

pub fn until_nul(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|&byte| byte == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).into_owned()
}

#[cfg(test)]
mod tests {
    use std::io::Read;
    use std::process::{Command, Stdio};

    use super::*;

    #[test]
    fn this_process_is_among_them_and_its_program_is_known() {
        let own = std::process::id() as pid_t;
        assert!(all_pids().contains(&own));
        let program = std::env::current_exe().unwrap().canonicalize().unwrap();
        assert_eq!(process_name(own), program.file_name().unwrap().to_string_lossy());
        assert_eq!(executable(own), Executable::At(program));
        assert!(is_own(own) && !is_own(1));
        let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_secs();
        let started = started_at(own).unwrap();
        assert!(
            started <= now && now - started < 24 * 60 * 60,
            "{started}, and now {now}"
        );
    }

    #[test]
    fn what_led_here_begins_with_the_parent_and_goes_past_what_is_not_ones_own() {
        assert_eq!(
            ancestors().first(),
            Some(&(std::os::unix::process::parent_id() as pid_t))
        );
        // Every process of the system's own comes from the first.
        // One of them may end while it is looked at.
        let mut others = all_pids().into_iter().filter(|pid| *pid > 1 && !is_own(*pid));
        assert!(others.any(|other| parent(other).is_some()));
    }

    /// What the copy below runs: it stays until its input ends.
    #[test]
    fn stays_if_told_to() {
        if std::env::var_os("YONDA_TEST_STAYS").is_some() {
            let _ = std::io::stdin().read_to_end(&mut Vec::new());
        }
    }

    #[test]
    fn a_program_removed_while_it_runs_is_gone_and_still_has_a_name() {
        let copy = std::env::temp_dir().join(format!("yonda-gone-{}", std::process::id()));
        // Of this program, because macOS ends a copy of one of its own.
        std::fs::copy(std::env::current_exe().unwrap(), &copy).unwrap();
        let mut running = Command::new(&copy)
            .args(["--exact", "processes_macos::tests::stays_if_told_to"])
            .env("YONDA_TEST_STAYS", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        // It has begun once it says something.
        running.stdout.as_mut().unwrap().read_exact(&mut [0]).unwrap();
        std::fs::remove_file(&copy).unwrap();
        let pid = running.id() as pid_t;
        let found = (executable(pid), process_name(pid));
        let _ = running.kill();
        let _ = running.wait();

        assert_eq!(found.0, Executable::Gone);
        assert!(found.1.starts_with("yonda-gone-"), "{}", found.1);
    }
}
