//! Listening ports on macOS, and whose they are. Needs no privileges, and only sees processes
//! owned by the current user. `MirrorPolicy` narrows the result down to dev servers.

use std::collections::BTreeMap;

use libc::{c_int, pid_t};
use yonda_protocol::ListeningPort;

use yonda_host::ports::tree::describe;
use yonda_host::{PortSource, ProjectResolver};

use crate::listeners_macos::Listeners;
use crate::processes_macos::{process_name, until_nul};
use crate::table_macos::Table;

#[derive(Default)]
pub struct LibprocPortSource {
    listeners: Listeners,
    table: Table,
}

impl PortSource for LibprocPortSource {
    fn scan(&mut self, resolver: &mut ProjectResolver) -> Vec<ListeningPort> {
        let mut best: BTreeMap<u16, ListeningPort> = BTreeMap::new();
        let (processes, listeners) = self.listeners.all();
        for (&pid, sockets) in &listeners {
            let cwd = working_directory(pid);
            let process = process_name(pid);
            let project = cwd.as_deref().and_then(|cwd| resolver.project(cwd));
            for (port, connect_host) in sockets {
                let candidate = ListeningPort {
                    port: *port,
                    connect_host: connect_host.clone(),
                    pid,
                    process: process.clone(),
                    cwd: cwd.clone(),
                    worktree: project.as_ref().is_some_and(|project| project.worktree),
                    project: project.as_ref().map(|project| project.name.clone()),
                    started: None,
                    agent: None,
                };
                match best.get(port) {
                    Some(existing) if !prefer(&candidate, existing) => {}
                    _ => {
                        best.insert(*port, candidate);
                    }
                }
            }
        }
        let mut ports: Vec<ListeningPort> = best.into_values().collect();
        if !ports.is_empty() {
            let all = self.table.all(&processes, &listeners);
            ports.iter_mut().for_each(|port| describe(port, &all));
        }
        ports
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

pub fn working_directory(pid: pid_t) -> Option<String> {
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

#[cfg(test)]
mod tests {
    use std::net::TcpListener;

    use super::*;
    use crate::inherited::keep_from_programs;

    fn scan() -> Vec<ListeningPort> {
        LibprocPortSource::default().scan(&mut crate::ports::resolver())
    }

    fn listen(address: &str) -> (TcpListener, u16) {
        // Other tests start programs, and list ports, at the same time.
        let listener = keep_from_programs(TcpListener::bind(address).expect("can listen on loopback"));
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
        assert!(crate::soon(|| find(&scan(), port).is_none()));
    }

    #[test]
    fn output_is_sorted_and_stable() {
        let (_a, _) = listen("127.0.0.1:0");
        let (_b, _) = listen("[::1]:0");
        let first = scan();
        assert!(first.windows(2).all(|pair| pair[0].port < pair[1].port));
    }

    #[test]
    fn the_structure_size_matches_the_system_header() {
        // The value printed by a C program using <sys/proc_info.h> on macOS 27 (arm64).
        assert_eq!(size_of::<libc::proc_vnodepathinfo>(), 2352);
    }
}
