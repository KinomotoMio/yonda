//! What the core is told about this machine: its name, the user's home directory, where the
//! ports it hands out by itself begin, where Yonda keeps its own files, and the local time.

use std::path::PathBuf;
use std::time::SystemTime;

use yonda_client::drop::Moment;

/// This machine's name, for the greeting a client sees.
pub fn hostname() -> Option<String> {
    let mut buffer = [0u8; 256];
    // SAFETY: the buffer is valid for its length; one byte is kept for the terminator.
    let status = unsafe { libc::gethostname(buffer.as_mut_ptr().cast(), buffer.len() - 1) };
    if status != 0 {
        return None;
    }
    let end = buffer.iter().position(|&byte| byte == 0).unwrap_or(buffer.len());
    let name = String::from_utf8_lossy(&buffer[..end]).into_owned();
    if name.is_empty() { None } else { Some(name) }
}

/// The process that started this one. Once that has ended, it is another.
pub fn parent() -> u32 {
    std::os::unix::process::parent_id()
}

/// Where Yonda keeps its sockets: `$YONDA_HOME`, or `~/.yonda`.
pub fn state_directory() -> PathBuf {
    match std::env::var_os("YONDA_HOME") {
        Some(directory) if !directory.is_empty() => PathBuf::from(directory),
        _ => std::env::home_dir()
            .unwrap_or_else(|| PathBuf::from("/"))
            .join(".yonda"),
    }
}

/// Whether this process was started from another machine.
pub fn is_over_ssh() -> bool {
    std::env::var_os("SSH_CONNECTION").is_some()
}

/// The 27 of macOS 27.3. `None` on another system.
pub(crate) fn macos_version() -> Option<u32> {
    #[cfg(target_os = "macos")]
    {
        let mut buffer = [0u8; 32];
        let mut size = buffer.len();
        // SAFETY: `buffer` and `size` describe a writable buffer of exactly that size.
        let status = unsafe {
            libc::sysctlbyname(
                c"kern.osproductversion".as_ptr(),
                buffer.as_mut_ptr().cast(),
                &mut size,
                std::ptr::null_mut(),
                0,
            )
        };
        let text = std::str::from_utf8(&buffer).ok().filter(|_| status == 0)?;
        text.split(['.', '\0']).next()?.parse().ok()
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

/// `at` as the clock on the wall here shows it, or in UTC if the system will not say.
pub fn local(at: SystemTime) -> Moment {
    let seconds = yonda_client::drop::seconds(at);
    let mut parts: libc::tm = unsafe { std::mem::zeroed() };
    let time = seconds as libc::time_t;
    // SAFETY: both pointers are valid for the duration of the call.
    if unsafe { libc::localtime_r(&time, &mut parts) }.is_null() {
        return yonda_client::drop::utc(seconds);
    }
    (
        i64::from(parts.tm_year) + 1900,
        i64::from(parts.tm_mon) + 1,
        i64::from(parts.tm_mday),
        i64::from(parts.tm_hour),
        i64::from(parts.tm_min),
        i64::from(parts.tm_sec),
    )
}

/// The home directory from the user database, with symlinks resolved. `$HOME` is only the
/// fallback: a session may point it somewhere else, and processes report real paths.
pub fn home_directory() -> String {
    let home = account_home().or_else(std::env::home_dir).unwrap_or_else(|| "/".into());
    std::fs::canonicalize(&home)
        .unwrap_or(home)
        .to_string_lossy()
        .into_owned()
}

fn account_home() -> Option<std::path::PathBuf> {
    use std::os::unix::ffi::OsStringExt;

    let mut entry: libc::passwd = unsafe { std::mem::zeroed() };
    let mut found: *mut libc::passwd = std::ptr::null_mut();
    let mut buffer = vec![0u8; 16 * 1024];
    // SAFETY: every pointer is valid for the call; strings in `entry` point into `buffer`.
    let status = unsafe {
        libc::getpwuid_r(
            libc::getuid(),
            &mut entry,
            buffer.as_mut_ptr().cast(),
            buffer.len(),
            &mut found,
        )
    };
    if status != 0 || found.is_null() || entry.pw_dir.is_null() {
        return None;
    }
    // SAFETY: on success `pw_dir` is a NUL-terminated string inside `buffer`.
    let directory = unsafe { std::ffi::CStr::from_ptr(entry.pw_dir) }.to_bytes().to_vec();
    if directory.is_empty() {
        None
    } else {
        Some(std::ffi::OsString::from_vec(directory).into())
    }
}

/// Keeps this machine from going to sleep by itself until this process ends, where there is
/// a way known to do it (macOS so far). Closing the lid still puts a laptop to sleep.
pub fn stay_awake() {
    #[cfg(target_os = "macos")]
    {
        use std::process::{Command, Stdio};
        let _ = Command::new("/usr/bin/caffeinate")
            .args(["-i", "-w", &std::process::id().to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    }
}

/// Where this system starts handing out ports on its own.
pub fn ephemeral_start() -> u16 {
    const FALLBACK: u16 = 49152;
    #[cfg(target_os = "macos")]
    {
        let mut value: libc::c_int = 0;
        let mut size = std::mem::size_of::<libc::c_int>();
        // SAFETY: `value` and `size` describe a writable buffer of exactly that size.
        let status = unsafe {
            libc::sysctlbyname(
                c"net.inet.ip.portrange.first".as_ptr(),
                (&raw mut value).cast(),
                &mut size,
                std::ptr::null_mut(),
                0,
            )
        };
        if status == 0 {
            u16::try_from(value).ok().filter(|&port| port > 0).unwrap_or(FALLBACK)
        } else {
            FALLBACK
        }
    }
    #[cfg(target_os = "linux")]
    {
        std::fs::read_to_string("/proc/sys/net/ipv4/ip_local_port_range")
            .ok()
            .and_then(|range| range.split_whitespace().next()?.parse().ok())
            .filter(|&port: &u16| port > 0)
            .unwrap_or(FALLBACK)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        FALLBACK
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_system_says_where_its_own_ports_begin() {
        assert!(ephemeral_start() > 1024);
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn the_version_of_macos_is_a_number_yonda_runs_on() {
        assert!(macos_version().is_some_and(|version| (11..200).contains(&version)));
    }

    #[test]
    fn this_machine_has_a_name_and_the_user_a_home() {
        assert!(hostname().is_some());
        assert!(home_directory().starts_with('/'));
    }
}
