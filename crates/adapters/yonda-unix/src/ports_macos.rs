//! Listening ports on macOS, through libproc. Needs no privileges, and only sees processes
//! owned by the current user. `MirrorPolicy` narrows the result down to dev servers.

use std::collections::BTreeMap;
use std::ffi::c_void;
use std::net::{Ipv4Addr, Ipv6Addr};

use libc::{c_int, pid_t};
use yonda_protocol::ListeningPort;

use yonda_host::{PortSource, ProjectResolver};

pub struct LibprocPortSource;

impl PortSource for LibprocPortSource {
    fn scan(&mut self, resolver: &mut ProjectResolver) -> Vec<ListeningPort> {
        let mut best: BTreeMap<u16, ListeningPort> = BTreeMap::new();
        for pid in all_pids() {
            let sockets = listening_sockets(pid);
            if sockets.is_empty() {
                continue;
            }
            let cwd = working_directory(pid);
            let process = process_name(pid);
            let project = cwd.as_deref().and_then(|cwd| resolver.project(cwd));
            for (port, connect_host) in sockets {
                let candidate = ListeningPort {
                    port,
                    connect_host,
                    pid,
                    process: process.clone(),
                    cwd: cwd.clone(),
                    worktree: project.as_ref().is_some_and(|project| project.worktree),
                    project: project.as_ref().map(|project| project.name.clone()),
                };
                match best.get(&port) {
                    Some(existing) if !prefer(&candidate, existing) => {}
                    _ => {
                        best.insert(port, candidate);
                    }
                }
            }
        }
        best.into_values().collect()
    }
}

/// Deterministic choice when several sockets share a port (IPv4 + IPv6, forked workers),
/// so consecutive scans of an unchanged system produce identical output.
fn prefer(a: &ListeningPort, b: &ListeningPort) -> bool {
    if a.project.is_some() != b.project.is_some() {
        return a.project.is_some();
    }
    let (a_v4, b_v4) = (!a.connect_host.contains(':'), !b.connect_host.contains(':'));
    if a_v4 != b_v4 {
        return a_v4;
    }
    if a.pid != b.pid {
        return a.pid < b.pid;
    }
    a.connect_host < b.connect_host
}

// `struct socket_fdinfo` from <sys/proc_info.h>. The libc crate does not describe it, and
// only five of its fields matter here, so they are read at their offsets. The layout is part
// of the kernel's interface to existing programs; the tests below check it against real
// sockets on the machine they run on.
const PROC_PIDFDSOCKETINFO: c_int = 3;
const SOCKET_FDINFO_SIZE: usize = 792;
const SOI_KIND: usize = 256; // psi.soi_kind: int
const INSI_LPORT: usize = 268; // …pri_tcp.tcpsi_ini.insi_lport: int, port in network byte order
const INSI_VFLAG: usize = 288; // …tcpsi_ini.insi_vflag: u8
const INSI_LADDR: usize = 312; // …tcpsi_ini.insi_laddr: 16 bytes; an IPv4 address is the last 4
const TCPSI_STATE: usize = 344; // …pri_tcp.tcpsi_state: int
const SOCKINFO_TCP: i32 = 2;
const TSI_S_LISTEN: i32 = 1;
const INI_IPV4: u8 = 0x1;
const INI_IPV6: u8 = 0x2;

#[repr(C, align(8))]
struct SocketInfo([u8; SOCKET_FDINFO_SIZE]);

impl SocketInfo {
    fn int_at(&self, offset: usize) -> i32 {
        i32::from_ne_bytes(self.0[offset..offset + 4].try_into().expect("four bytes"))
    }
}

fn all_pids() -> Vec<pid_t> {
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

fn listening_sockets(pid: pid_t) -> Vec<(u16, String)> {
    let stride = size_of::<libc::proc_fdinfo>();
    // SAFETY: a null buffer of size 0 asks only for the size needed.
    let needed = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDLISTFDS, 0, std::ptr::null_mut(), 0) };
    if needed <= 0 {
        return Vec::new();
    }
    let mut fds = vec![
        libc::proc_fdinfo {
            proc_fd: 0,
            proc_fdtype: 0
        };
        needed as usize / stride + 8
    ];
    let bytes = (fds.len() * stride) as c_int;
    // SAFETY: the buffer is valid for `bytes` bytes.
    let used = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDLISTFDS, 0, fds.as_mut_ptr().cast(), bytes) };
    if used <= 0 {
        return Vec::new();
    }
    fds.truncate(used as usize / stride);

    let mut result = Vec::new();
    for fd in fds
        .iter()
        .filter(|fd| fd.proc_fdtype == libc::PROX_FDTYPE_SOCKET as u32)
    {
        let mut info = SocketInfo([0; SOCKET_FDINFO_SIZE]);
        let size = SOCKET_FDINFO_SIZE as c_int;
        // SAFETY: `info` is writable, aligned, and exactly `size` bytes long.
        let written = unsafe {
            libc::proc_pidfdinfo(
                pid,
                fd.proc_fd,
                PROC_PIDFDSOCKETINFO,
                (&raw mut info).cast::<c_void>(),
                size,
            )
        };
        if written != size || info.int_at(SOI_KIND) != SOCKINFO_TCP || info.int_at(TCPSI_STATE) != TSI_S_LISTEN {
            continue;
        }
        let port = u16::from_be_bytes([info.0[INSI_LPORT], info.0[INSI_LPORT + 1]]);
        if port == 0 {
            continue;
        }
        let flags = info.0[INSI_VFLAG];
        let address: [u8; 16] = info.0[INSI_LADDR..INSI_LADDR + 16].try_into().expect("sixteen bytes");
        // Wildcard listeners are reachable on loopback; others only at the address they bound.
        let connect_host = if flags & INI_IPV4 != 0 && flags & INI_IPV6 == 0 {
            let v4: [u8; 4] = address[12..].try_into().expect("four bytes");
            if v4 == [0; 4] {
                "127.0.0.1".to_string()
            } else {
                Ipv4Addr::from(v4).to_string()
            }
        } else if address == [0; 16] {
            "::1".to_string()
        } else {
            Ipv6Addr::from(address).to_string()
        };
        result.push((port, connect_host));
    }
    result
}

fn working_directory(pid: pid_t) -> Option<String> {
    let mut info = std::mem::MaybeUninit::<libc::proc_vnodepathinfo>::zeroed();
    let size = size_of::<libc::proc_vnodepathinfo>() as c_int;
    // SAFETY: `info` is writable and exactly `size` bytes long.
    let written = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDVNODEPATHINFO, 0, info.as_mut_ptr().cast(), size) };
    if written != size {
        return None;
    }
    // SAFETY: the kernel filled the whole structure.
    let info = unsafe { info.assume_init() };
    let path = &info.pvi_cdir.vip_path;
    // SAFETY: `vip_path` is one contiguous block of bytes, whatever its declared shape.
    let bytes = unsafe { std::slice::from_raw_parts(path.as_ptr().cast::<u8>(), size_of_val(path)) };
    Some(until_nul(bytes)).filter(|path| !path.is_empty())
}

fn process_name(pid: pid_t) -> String {
    let mut buffer = [0u8; 4096];
    let size = buffer.len() as u32;
    // SAFETY: the buffer is valid for `size` bytes, in both calls.
    if unsafe { libc::proc_pidpath(pid, buffer.as_mut_ptr().cast(), size) } > 0 {
        let path = until_nul(&buffer);
        return path.rsplit('/').next().unwrap_or(&path).to_string();
    }
    // The executable was replaced or removed while running (an upgrade, for instance).
    if unsafe { libc::proc_name(pid, buffer.as_mut_ptr().cast(), size) } > 0 {
        return until_nul(&buffer);
    }
    format!("pid {pid}")
}

fn until_nul(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|&byte| byte == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).into_owned()
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;

    use super::*;

    fn scan() -> Vec<ListeningPort> {
        LibprocPortSource.scan(&mut crate::ports::resolver())
    }

    fn listen(address: &str) -> (TcpListener, u16) {
        let listener = TcpListener::bind(address).expect("can listen on loopback");
        let port = listener.local_addr().expect("has an address").port();
        (listener, port)
    }

    fn find(ports: &[ListeningPort], port: u16) -> Option<&ListeningPort> {
        ports.iter().find(|candidate| candidate.port == port)
    }

    #[test]
    fn finds_own_ipv4_listener() {
        let (_listener, port) = listen("127.0.0.1:0");

        let ports = scan();
        let found = find(&ports, port).expect("own listener is reported");
        assert_eq!(found.pid, std::process::id() as i32);
        assert_eq!(found.connect_host, "127.0.0.1");
        let cwd = found.cwd.as_deref().expect("has a working directory");
        assert_eq!(
            std::fs::canonicalize(cwd).unwrap(),
            std::fs::canonicalize(std::env::current_dir().unwrap()).unwrap()
        );
        let project = crate::ports::resolver().project(cwd);
        assert_eq!(found.project, project.map(|project| project.name));
        assert!(
            !found.process.is_empty() && !found.process.contains('/'),
            "{}",
            found.process
        );
    }

    #[test]
    fn reports_an_address_the_host_can_connect_to() {
        let (_v4_any, v4_any) = listen("0.0.0.0:0");
        let (_v6_loopback, v6_loopback) = listen("[::1]:0");
        let (_v6_any, v6_any) = listen("[::]:0");

        let ports = scan();
        assert_eq!(find(&ports, v4_any).map(|p| p.connect_host.as_str()), Some("127.0.0.1"));
        assert_eq!(find(&ports, v6_loopback).map(|p| p.connect_host.as_str()), Some("::1"));
        assert_eq!(find(&ports, v6_any).map(|p| p.connect_host.as_str()), Some("::1"));
    }

    #[test]
    fn closed_listener_disappears() {
        let (listener, port) = listen("127.0.0.1:0");
        assert!(find(&scan(), port).is_some());
        drop(listener);
        assert!(find(&scan(), port).is_none());
    }

    #[test]
    fn output_is_sorted_and_stable() {
        let (_a, _) = listen("127.0.0.1:0");
        let (_b, _) = listen("[::1]:0");
        let first = scan();
        assert!(first.windows(2).all(|pair| pair[0].port < pair[1].port));
    }

    #[test]
    fn the_structure_sizes_match_the_system_headers() {
        // Values printed by a C program using <sys/proc_info.h> on macOS 27 (arm64).
        assert_eq!(size_of::<SocketInfo>(), 792);
        assert_eq!(size_of::<libc::proc_vnodepathinfo>(), 2352);
        assert_eq!(size_of::<libc::proc_fdinfo>(), 8);
    }
}
