//! What listens on this Mac, and which of this user's processes have it open.
//!
//! libproc tells what a socket is only by taking hold of it in the process that has it open. If
//! that process closes it at the same moment, macOS ends the socket for everyone who has it, and
//! a program has a copy of all that is open where it was started until it runs. Looking at every
//! socket every second, as was done here, could therefore end a connection of any program, the
//! `sshd` a person is connected through included.
//!
//! So the sockets are read from the kernel's network statistics instead, which know nothing of
//! descriptors. They name the process that last used a socket. Whether it still has it open, and
//! who else does, only libproc can tell: it is asked once for each listening socket and process,
//! of that process, its parent and its children, and further only from one that has it too.

use std::collections::BTreeMap;
use std::io;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::time::Duration;

use libc::{c_int, c_void, pid_t, proc_bsdinfo};

use crate::inherited::keep_from_programs;
use crate::processes_macos::{all_pids, information, parent, started_exactly};

/// What each process listens on: the ports, each with an address it is reached at from here.
pub type Listening = BTreeMap<pid_t, Vec<(u16, String)>>;

/// By then a program that was started runs, and has let go of what it was not to have.
const SETTLED_AFTER: Duration = Duration::from_secs(1);

/// The number of a descriptor that was closed is given to the next one opened, and nothing but
/// asking tells the two apart. So whoever shares a socket is asked again this often.
const HOLDS_FOR: Duration = Duration::from_secs(10);

/// A listening socket: when it was made, by a clock of the kernel's, its port, and an address it
/// is reached at from here.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Socket {
    made: u64,
    port: u16,
    host: String,
}

/// Remembers from one look to the next who has which socket open.
#[derive(Default)]
pub struct Listeners(BTreeMap<Socket, Known>);

struct Known {
    last_used_by: pid_t,
    /// Since when nobody is known to have it, in microseconds since 1970.
    lost_since: Option<u64>,
    /// The descriptor in each process that was asked, by its number and start, if it has one.
    asked: BTreeMap<(pid_t, u64), Option<c_int>>,
    /// When those that have it were last asked whether they still do.
    confirmed: u64,
}

/// This user's processes.
pub fn own_processes() -> BTreeMap<pid_t, proc_bsdinfo> {
    // SAFETY: takes nothing and returns a number.
    let user = unsafe { libc::getuid() };
    let all = all_pids().into_iter().filter_map(|pid| Some((pid, information(pid)?)));
    all.filter(|(_, info)| info.pbi_uid == user).collect()
}

impl Listeners {
    pub fn all(&mut self) -> (BTreeMap<pid_t, proc_bsdinfo>, Listening) {
        // Whoever uses a socket is there afterwards, unless it has ended.
        let sockets = self.sockets();
        let processes = own_processes();
        let listening = match sockets {
            Some(sockets) => self.held(sockets, &processes),
            None => held_by_the_settled(&processes),
        };
        (processes, listening)
    }

    /// The sockets, each with the process that last used it.
    fn sockets(&self) -> Option<BTreeMap<Socket, pid_t>> {
        let mut sockets = statistics().or_else(|_| statistics()).ok()?;
        // Short of memory, the kernel leaves some out and does not say so.
        if self.0.keys().any(|known| !sockets.contains_key(known)) {
            sockets.extend(statistics().unwrap_or_default());
        }
        Some(sockets)
    }

    fn held(&mut self, sockets: BTreeMap<Socket, pid_t>, processes: &BTreeMap<pid_t, proc_bsdinfo>) -> Listening {
        let now = now();
        let mut before = std::mem::take(&mut self.0);
        let mut listening = Listening::new();
        for (socket, last_used_by) in sockets {
            let mut known = before.remove(&socket).unwrap_or(Known {
                last_used_by,
                lost_since: None,
                asked: BTreeMap::new(),
                confirmed: now,
            });
            known.update(last_used_by, processes);
            for pid in known.holders(&socket, processes, now) {
                let ports = listening.entry(pid).or_default();
                ports.push((socket.port, socket.host.clone()));
            }
            self.0.insert(socket, known);
        }
        listening.values_mut().for_each(|ports| ports.sort());
        listening
    }
}

impl Known {
    fn update(&mut self, last_used_by: pid_t, processes: &BTreeMap<pid_t, proc_bsdinfo>) {
        let is_there = |(pid, started): &(pid_t, u64)| {
            let info = processes.get(pid);
            info.is_some_and(|info| started_exactly(info) == *started)
        };
        // One that uses it for the first time may have been handed it since it was asked.
        let is_news = last_used_by != self.last_used_by;
        self.asked
            .retain(|who, has| is_there(who) && (has.is_some() || !is_news || who.0 != last_used_by));
        self.last_used_by = last_used_by;
    }

    /// Asks again, once in a while, all that are known to share the socket. One that has it alone
    /// needs no asking: the socket is there, so somebody has it.
    fn confirm(&mut self, socket: &Socket, now: u64) {
        let sharing = self.asked.values().flatten().count();
        if sharing < 2 || now.abs_diff(self.confirmed) < HOLDS_FOR.as_micros() as u64 {
            return;
        }
        self.confirmed = now;
        self.asked
            .retain(|(pid, _), has| has.is_none_or(|descriptor| is_at(*pid, descriptor, socket)));
    }

    /// All that have the socket open.
    fn holders(&mut self, socket: &Socket, processes: &BTreeMap<pid_t, proc_bsdinfo>, now: u64) -> Vec<pid_t> {
        self.confirm(socket, now);
        let known = self.asked.iter().filter(|(_, has)| has.is_some());
        let mut next: Vec<pid_t> = known.map(|((pid, _), _)| *pid).collect();
        next.push(self.last_used_by);
        // Another user's, as a server that gave up being the system's leaves behind.
        let is_anothers = !processes.contains_key(&self.last_used_by) && parent(self.last_used_by).is_some();
        if is_anothers && self.last_used_by > 1 {
            let is_below = |info: &&proc_bsdinfo| info.pbi_ppid as pid_t == self.last_used_by && is_settled(info, now);
            next.extend(processes.values().filter(is_below).map(|info| info.pbi_pid as pid_t));
        }
        let holders = self.reached_from(next, socket, processes, now);
        if !holders.is_empty() || is_anothers {
            self.lost_since = None;
            return holders;
        }
        // Whoever used it has ended or let go of it, and nobody has used it since. If it is not
        // about to be gone too, another has it that was there by then.
        if self.lost_since.is_none() && !statistics().is_ok_and(|sockets| sockets.contains_key(socket)) {
            return holders;
        }
        let lost_since = *self.lost_since.get_or_insert(now);
        let was_there = |info: &&proc_bsdinfo| started_exactly(info) <= lost_since && is_settled(info, now);
        let all = processes.values().filter(was_there);
        self.reached_from(all.map(|info| info.pbi_pid as pid_t).collect(), socket, processes, now)
    }

    /// Those of `next` that have the socket open, and all that share it with them. It gets from
    /// one process to another by starting it.
    fn reached_from(
        &mut self,
        mut next: Vec<pid_t>,
        socket: &Socket,
        processes: &BTreeMap<pid_t, proc_bsdinfo>,
        now: u64,
    ) -> Vec<pid_t> {
        let mut holders = Vec::new();
        while let Some(pid) = next.pop() {
            let Some(info) = processes.get(&pid).filter(|_| !holders.contains(&pid)) else {
                continue;
            };
            if !self.has_open(socket, info) {
                continue;
            }
            holders.push(pid);
            next.extend(self.fellows(info, socket, processes, now));
            // Workers whose master has ended are still in its group.
            let is_near = |other: &&proc_bsdinfo| {
                let is_orphaned_too = info.pbi_ppid <= 1 && other.pbi_ppid <= 1 && other.pbi_pgid == info.pbi_pgid;
                other.pbi_pid == info.pbi_ppid
                    || ((other.pbi_ppid == info.pbi_pid || is_orphaned_too) && is_settled(other, now))
            };
            next.extend(processes.values().filter(is_near).map(|other| other.pbi_pid as pid_t));
        }
        holders
    }

    /// Workers whose master has let go of the socket, or has ended: nothing that has it leads from
    /// one to the other. They run the same program and were handed it under the same number, and
    /// that one is all that is looked at in others, which need have nothing to do with it.
    fn fellows(
        &mut self,
        worker: &proc_bsdinfo,
        socket: &Socket,
        processes: &BTreeMap<pid_t, proc_bsdinfo>,
        now: u64,
    ) -> Vec<pid_t> {
        let master = processes.get(&(worker.pbi_ppid as pid_t));
        if master.is_some_and(|master| self.has_open(socket, master)) {
            return Vec::new();
        }
        let Some(&Some(descriptor)) = self.asked.get(&(worker.pbi_pid as pid_t, started_exactly(worker))) else {
            return Vec::new();
        };
        let is_alike = |other: &&proc_bsdinfo| {
            // Orphans of one group are asked anyway, and about all they have.
            other.pbi_ppid == worker.pbi_ppid
                && other.pbi_comm == worker.pbi_comm
                && (worker.pbi_ppid > 1 || other.pbi_pgid != worker.pbi_pgid)
                && is_settled(other, now)
        };
        let mut fellows = Vec::new();
        for other in processes.values().filter(is_alike) {
            let pid = other.pbi_pid as pid_t;
            let who = (pid, started_exactly(other));
            if !self.asked.contains_key(&who) && open_sockets(pid).contains(&descriptor) {
                let has = is_at(pid, descriptor, socket).then_some(descriptor);
                self.asked.insert(who, has);
            }
            if matches!(self.asked.get(&who), Some(Some(_))) {
                fellows.push(pid);
            }
        }
        fellows
    }

    /// Asks libproc only if the process was not asked before, or has let go of it since.
    fn has_open(&mut self, socket: &Socket, info: &proc_bsdinfo) -> bool {
        let pid = info.pbi_pid as pid_t;
        let who = (pid, started_exactly(info));
        let before = self.asked.get(&who).copied();
        if before == Some(None) {
            return false;
        }
        let mut open = open_sockets(pid);
        if let Some(Some(descriptor)) = before
            && open.contains(&descriptor)
        {
            return true;
        }
        // Handed on, it nearly always has the same number, and then no other is looked at.
        let known: Vec<c_int> = self.asked.values().flatten().copied().collect();
        open.sort_by_key(|descriptor| !known.contains(descriptor));
        let found = open.into_iter().find(|descriptor| is_at(pid, *descriptor, socket));
        self.asked.insert(who, found);
        found.is_some()
    }
}

/// Whether the socket is what the process has open under this number.
fn is_at(pid: pid_t, descriptor: c_int, socket: &Socket) -> bool {
    listens_on(pid, descriptor)
        .is_some_and(|(port, host)| port == socket.port && host.contains(':') == socket.host.contains(':'))
}

/// In microseconds since 1970, as the start of a process is.
fn now() -> u64 {
    let since = std::time::UNIX_EPOCH.elapsed().unwrap_or_default();
    since.as_micros() as u64
}

fn is_settled(info: &proc_bsdinfo, now: u64) -> bool {
    // Also if the clock was set back.
    now.abs_diff(started_exactly(info)) >= SETTLED_AFTER.as_micros() as u64
}

/// Where the statistics are refused or written in a way not known here: every socket of every
/// process, with each look, but not of one just started.
fn held_by_the_settled(processes: &BTreeMap<pid_t, proc_bsdinfo>) -> Listening {
    let now = now();
    let settled = processes.iter().filter(|(_, info)| is_settled(info, now));
    let all = settled.map(|(&pid, _)| {
        let open = open_sockets(pid).into_iter();
        (pid, open.filter_map(|descriptor| listens_on(pid, descriptor)).collect())
    });
    all.filter(|(_, ports): &(pid_t, Vec<_>)| !ports.is_empty()).collect()
}

/// Wildcard listeners are reachable on loopback; others only at the address they bound.
fn reached_at_v4(address: [u8; 4]) -> String {
    match address {
        [0, 0, 0, 0] => "127.0.0.1".to_string(),
        _ => Ipv4Addr::from(address).to_string(),
    }
}

fn reached_at_v6(address: [u8; 16]) -> String {
    if address == [0; 16] {
        return "::1".to_string();
    }
    Ipv6Addr::from(address).to_string()
}

fn piece<const LENGTH: usize>(bytes: &[u8], at: usize) -> [u8; LENGTH] {
    bytes[at..at + LENGTH].try_into().expect("as long as asked for")
}

// The kernel's network statistics, which `nettop` shows. Their messages are described in
// bsd/net/ntstat.h of the published kernel and in no header of the SDK. What is read of a
// description is at the same place in macOS 26.0, 26.5 and 27.3; one of a length not seen there
// is not read at all.
const STATISTICS: &[u8] = b"com.apple.network.statistics";
const HEADER: usize = 16; // context: u64, type: u32, length: u16, flags: u16
const SUCCESS: u32 = 0;
const ADD_ALL: u32 = 1002;
const DESCRIBE: u32 = 1005;
const DESCRIPTION: u32 = 10003;
const CONTINUES: u16 = 2; // in flags
const KERNEL_TCP: u32 = 2; // provider
const WITHOUT_NOTICE: u64 = 0x10_0000; // filter: no message for each socket added
const EVERY_SOURCE: u64 = u64::MAX;
const DESCRIPTION_LENGTHS: [usize; 2] = [384, 400]; // macOS 26 and 27
const PROVIDER: usize = 32;
const START: usize = 56; // u64
const STATE: usize = 116; // u32
const LAST_PID: usize = 156; // u32
const LOCAL: usize = 164; // sockaddr_in or sockaddr_in6
const LISTENING: u32 = 1;

/// One answer has no more than a hundred descriptions, and what does not fit is lost.
const ROOM: c_int = 256 * 1024;

fn message(context: u64, kind: u32, flags: u16, rest: &[u8]) -> Vec<u8> {
    let length = (HEADER + rest.len()) as u16;
    let mut message = context.to_ne_bytes().to_vec();
    message.extend(kind.to_ne_bytes());
    message.extend(length.to_ne_bytes());
    message.extend(flags.to_ne_bytes());
    message.extend(rest);
    message
}

/// Every listening TCP socket that the kernel tells this user of.
fn statistics() -> io::Result<BTreeMap<Socket, pid_t>> {
    const ADDING: u64 = 1;
    const ASKING: u64 = 2;
    let channel = open_statistics()?;
    let send = |message: &[u8]| {
        // SAFETY: `message` is valid for its length.
        let sent = unsafe { libc::send(channel.as_raw_fd(), message.as_ptr().cast(), message.len(), 0) };
        checked(sent as c_int)
    };
    // The filter, no events, the provider, and no process or program in particular.
    let mut all = WITHOUT_NOTICE.to_ne_bytes().to_vec();
    all.extend([0; 8]);
    all.extend(KERNEL_TCP.to_ne_bytes());
    all.extend([0; 4 + 16]);
    send(&message(ADDING, ADD_ALL, 0, &all))?;
    let ask = message(ASKING, DESCRIBE, CONTINUES, &EVERY_SOURCE.to_ne_bytes());
    send(&ask)?;

    let mut found = BTreeMap::new();
    let mut buffer = vec![0u8; ROOM as usize];
    loop {
        // SAFETY: the buffer is valid for its length.
        let read = unsafe { libc::recv(channel.as_raw_fd(), buffer.as_mut_ptr().cast(), buffer.len(), 0) };
        let read = checked(read as c_int)? as usize;
        match read_answer(&buffer[..read], ASKING, &mut found) {
            Some(Answer::Done) => return Ok(found),
            Some(Answer::Continues) => _ = send(&ask)?,
            Some(Answer::Partly) if read > 0 => {}
            _ => return Err(io::ErrorKind::InvalidData.into()),
        }
    }
}

#[derive(Debug, PartialEq)]
enum Answer {
    Partly,
    Continues,
    Done,
}

/// Adds the listening sockets among the messages. `None` if they are not as they are known here.
fn read_answer(mut messages: &[u8], asking: u64, found: &mut BTreeMap<Socket, pid_t>) -> Option<Answer> {
    let mut answer = Answer::Partly;
    while !messages.is_empty() {
        if messages.len() < HEADER {
            return None;
        }
        let context = u64::from_ne_bytes(piece(messages, 0));
        let kind = u32::from_ne_bytes(piece(messages, 8));
        let length = usize::from(u16::from_ne_bytes(piece(messages, 12)));
        let flags = u16::from_ne_bytes(piece(messages, 14));
        if length < HEADER || length > messages.len() {
            return None;
        }
        let (message, rest) = messages.split_at(length);
        match kind {
            SUCCESS if context == asking && flags & CONTINUES != 0 => answer = Answer::Continues,
            SUCCESS if context == asking => answer = Answer::Done,
            DESCRIPTION if !DESCRIPTION_LENGTHS.contains(&length) => return None,
            DESCRIPTION => found.extend(read_description(message)?),
            // An error. Of the others none is of use here.
            1 => return None,
            _ => {}
        }
        // Each begins at a multiple of eight.
        messages = rest.get(length.next_multiple_of(8) - length..).unwrap_or_default();
    }
    Some(answer)
}

/// The socket and who last used it, if it listens. `None` if it is no description of a socket.
fn read_description(message: &[u8]) -> Option<Option<(Socket, pid_t)>> {
    let number = |at| u32::from_ne_bytes(piece(message, at));
    if number(PROVIDER) != KERNEL_TCP {
        return None;
    }
    if number(STATE) != LISTENING {
        return Some(None);
    }
    let port = u16::from_be_bytes(piece(message, LOCAL + 2));
    let host = match c_int::from(message[LOCAL + 1]) {
        libc::AF_INET => reached_at_v4(piece(message, LOCAL + 4)),
        libc::AF_INET6 => reached_at_v6(piece(message, LOCAL + 8)),
        _ => return None,
    };
    let made = u64::from_ne_bytes(piece(message, START));
    Some((port != 0).then(|| (Socket { made, port, host }, number(LAST_PID) as pid_t)))
}

fn checked(result: c_int) -> io::Result<c_int> {
    if result < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(result)
}

fn open_statistics() -> io::Result<OwnedFd> {
    // SAFETY: takes numbers and returns a new descriptor or an error.
    let raw = checked(unsafe { libc::socket(libc::PF_SYSTEM, libc::SOCK_DGRAM, libc::SYSPROTO_CONTROL) })?;
    // SAFETY: just opened, and nobody else's.
    let channel = keep_from_programs(unsafe { OwnedFd::from_raw_fd(raw) });
    // SAFETY: plain numbers and arrays of them, for which zero is a value.
    let mut info: libc::ctl_info = unsafe { std::mem::zeroed() };
    for (to, from) in info.ctl_name.iter_mut().zip(STATISTICS) {
        *to = *from as libc::c_char;
    }
    // SAFETY: the request reads and writes a `ctl_info`, which `info` is.
    checked(unsafe { libc::ioctl(raw, libc::CTLIOCGINFO, &raw mut info) })?;
    // SAFETY: as above.
    let mut address: libc::sockaddr_ctl = unsafe { std::mem::zeroed() };
    address.sc_len = size_of::<libc::sockaddr_ctl>() as u8;
    address.sc_family = libc::AF_SYSTEM as u8;
    address.ss_sysaddr = libc::AF_SYS_CONTROL as u16;
    address.sc_id = info.ctl_id;
    let size = size_of::<libc::sockaddr_ctl>() as libc::socklen_t;
    // SAFETY: `address` is valid for `size` bytes.
    checked(unsafe { libc::connect(raw, (&raw const address).cast(), size) })?;
    // To be set once it is connected, which sets it to eight thousand.
    set(raw, libc::SO_RCVBUF, &ROOM)?;
    let patience = libc::timeval { tv_sec: 1, tv_usec: 0 };
    set(raw, libc::SO_RCVTIMEO, &patience)?;
    Ok(channel)
}

fn set<T>(socket: c_int, option: c_int, value: &T) -> io::Result<()> {
    let size = size_of::<T>() as libc::socklen_t;
    // SAFETY: `value` is valid for `size` bytes, and of the kind that the option takes.
    let result = unsafe { libc::setsockopt(socket, libc::SOL_SOCKET, option, (&raw const *value).cast(), size) };
    checked(result).map(|_| ())
}

/// The descriptors of a process that are sockets. This takes hold of none of them.
fn open_sockets(pid: pid_t) -> Vec<c_int> {
    let stride = size_of::<libc::proc_fdinfo>();
    // SAFETY: a null buffer of size 0 asks only for the size needed.
    let needed = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDLISTFDS, 0, std::ptr::null_mut(), 0) };
    if needed <= 0 {
        return Vec::new();
    }
    let none = libc::proc_fdinfo {
        proc_fd: 0,
        proc_fdtype: 0,
    };
    let mut open = vec![none; needed as usize / stride + 8];
    let bytes = (open.len() * stride) as c_int;
    // SAFETY: the buffer is valid for `bytes` bytes.
    let used = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDLISTFDS, 0, open.as_mut_ptr().cast(), bytes) };
    open.truncate(used.max(0) as usize / stride);
    open.retain(|open| open.proc_fdtype == libc::PROX_FDTYPE_SOCKET as u32);
    open.iter().map(|open| open.proc_fd).collect()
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

/// What the socket listens on, if it does. The one place that takes hold of a socket of another
/// process, for as long as the call lasts.
fn listens_on(pid: pid_t, descriptor: c_int) -> Option<(u16, String)> {
    #[cfg(test)]
    tests::TAKEN_HOLD_OF.with_borrow_mut(|all| all.push(pid));
    let mut info = SocketInfo([0; SOCKET_FDINFO_SIZE]);
    let size = SOCKET_FDINFO_SIZE as c_int;
    let buffer = (&raw mut info).cast::<c_void>();
    // SAFETY: `info` is writable, aligned, and exactly `size` bytes long.
    let written = unsafe { libc::proc_pidfdinfo(pid, descriptor, PROC_PIDFDSOCKETINFO, buffer, size) };
    let number = |at| i32::from_ne_bytes(piece(&info.0, at));
    if written != size || number(SOI_KIND) != SOCKINFO_TCP || number(TCPSI_STATE) != TSI_S_LISTEN {
        return None;
    }
    let port = u16::from_be_bytes(piece(&info.0, INSI_LPORT));
    let flags = info.0[INSI_VFLAG];
    let host = if flags & INI_IPV4 != 0 && flags & INI_IPV6 == 0 {
        reached_at_v4(piece(&info.0, INSI_LADDR + 12))
    } else {
        reached_at_v6(piece(&info.0, INSI_LADDR))
    };
    (port != 0).then_some((port, host))
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::net::TcpListener;
    use std::os::unix::process::CommandExt;
    use std::process::{Child, Command, Stdio};

    use super::*;
    use crate::soon;

    thread_local! {
        /// The process, for each time that a test took hold of a socket.
        pub static TAKEN_HOLD_OF: RefCell<Vec<pid_t>> = const { RefCell::new(Vec::new()) };
    }

    fn own() -> pid_t {
        std::process::id() as pid_t
    }

    fn listen(address: &str) -> (TcpListener, u16) {
        let listener = keep_from_programs(TcpListener::bind(address).unwrap());
        let port = listener.local_addr().unwrap().port();
        (listener, port)
    }

    fn on(port: u16) -> BTreeMap<Socket, pid_t> {
        let mut all = statistics().unwrap();
        all.retain(|socket, _| socket.port == port);
        all
    }

    /// Only processes of the test's own are ever asked here.
    fn only(pids: &[pid_t]) -> BTreeMap<pid_t, proc_bsdinfo> {
        pids.iter().filter_map(|pid| Some((*pid, information(*pid)?))).collect()
    }

    fn times_taken_hold(of: impl FnOnce()) -> usize {
        TAKEN_HOLD_OF.take();
        of();
        TAKEN_HOLD_OF.take().len()
    }

    struct Ended(Child);

    impl Drop for Ended {
        fn drop(&mut self) {
            // SAFETY: takes two numbers. The group is still the child's, which was not waited for.
            unsafe { libc::kill(-(self.0.id() as pid_t), libc::SIGKILL) };
            let _ = self.0.wait();
        }
    }

    /// A shell that has the listener open when it runs the script.
    fn shell_with(listener: &TcpListener, script: &str) -> Command {
        let descriptor = listener.as_raw_fd();
        let mut shell = Command::new("/bin/sh");
        shell.args(["-c", script]).process_group(0);
        shell.stdin(Stdio::null()).stdout(Stdio::null());
        // SAFETY: the call is one that may be made between fork and exec.
        unsafe { shell.pre_exec(move || checked(libc::fcntl(descriptor, libc::F_SETFD, 0)).map(|_| ())) };
        shell
    }

    /// A shell and two programs below it, all with the listener open.
    fn shared_with_a_shell(listener: &TcpListener) -> Ended {
        Ended(shell_with(listener, "sleep 60 & sleep 60; true").spawn().unwrap())
    }

    fn group(of: pid_t) -> Vec<pid_t> {
        let all = own_processes();
        let members = all.values().filter(|info| info.pbi_pgid as pid_t == of);
        members.map(|info| info.pbi_pid as pid_t).collect()
    }

    #[test]
    fn the_statistics_tell_of_a_listener_for_as_long_as_it_is_there() {
        for (address, host) in [
            ("127.0.0.1:0", "127.0.0.1"),
            ("0.0.0.0:0", "127.0.0.1"),
            ("[::1]:0", "::1"),
            ("[::]:0", "::1"),
        ] {
            let (listener, port) = listen(address);
            let first = on(port);
            let told: Vec<_> = first.iter().map(|(socket, pid)| (socket.host.as_str(), *pid)).collect();
            assert_eq!(told, [(host, own())], "{address}");
            drop(listener);
            assert!(soon(|| on(port).is_empty()));
            // Another on the same port is not taken for it.
            let again = keep_from_programs(TcpListener::bind(address.replace(":0", &format!(":{port}"))).unwrap());
            assert!(on(port).keys().all(|socket| !first.contains_key(socket)));
            drop(again);
        }
    }

    #[test]
    fn a_process_is_asked_once_and_not_again() {
        let (_listener, port) = listen("127.0.0.1:0");
        let mut listeners = Listeners::default();
        let mut look = || listeners.held(on(port), &only(&[own()]));
        let mut found = Listening::new();
        assert!(times_taken_hold(|| found = look()) >= 1);
        assert_eq!(found, BTreeMap::from([(own(), vec![(port, "127.0.0.1".to_string())])]));
        let taken = times_taken_hold(|| (0..20).for_each(|_| assert_eq!(look(), found)));
        assert_eq!(taken, 0);
    }

    #[test]
    fn all_that_share_a_listener_are_found_also_when_its_maker_has_let_go_of_it() {
        // Not kept from programs, because the shell is to have it.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let shell = shared_with_a_shell(&listener);
        let leader = shell.0.id() as pid_t;
        assert!(soon(|| group(leader).len() == 3));
        let mut below = group(leader);
        below.sort();
        let everyone: Vec<pid_t> = [&[own()], &below[..]].concat();
        let mut listeners = Listeners::default();
        let mut look = || -> Vec<pid_t> { listeners.held(on(port), &only(&everyone)).into_keys().collect() };

        // What has just been started is left alone.
        TAKEN_HOLD_OF.take();
        assert_eq!(look(), [own()]);
        assert!(TAKEN_HOLD_OF.take().iter().all(|pid| *pid == own()));
        let mut sorted = everyone.clone();
        sorted.sort();
        assert!(soon(
            || own_age() > SETTLED_AFTER && everyone.iter().all(|pid| age(*pid) > SETTLED_AFTER)
        ));
        assert_eq!(look(), sorted);
        assert_eq!(times_taken_hold(|| assert_eq!(look(), sorted)), 0);

        // The table still names this process, which does not have it any more.
        drop(listener);
        assert_eq!(look(), below);
        // Nor does one who did not see it before know anybody else.
        let mut listeners = Listeners::default();
        let mut look = || -> Vec<pid_t> { listeners.held(on(port), &only(&everyone)).into_keys().collect() };
        assert_eq!(look(), below);
        assert_eq!(times_taken_hold(|| assert_eq!(look(), below)), 0);
        drop(shell);
        assert!(soon(|| on(port).is_empty()));
    }

    /// The processes that a new look finds, when the socket was last used by the one given.
    fn found_from(last_used_by: pid_t, port: u16, everyone: &[pid_t]) -> Vec<pid_t> {
        let sockets = on(port).into_keys().map(|socket| (socket, last_used_by)).collect();
        let mut listeners = Listeners::default();
        let found = listeners.held(sockets, &only(everyone));
        found.into_keys().collect()
    }

    #[test]
    fn workers_are_found_from_each_other_when_their_master_has_let_go_of_the_listener() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let script = format!("sleep 60 & sleep 60 & exec {}>&-; wait", listener.as_raw_fd());
        let shell = Ended(shell_with(&listener, &script).spawn().unwrap());
        drop(listener);
        let master = shell.0.id() as pid_t;
        assert!(soon(|| group(master).len() == 3));
        assert!(soon(|| group(master).iter().all(|pid| age(*pid) > SETTLED_AFTER)));
        let everyone = group(master);
        let mut workers = everyone.clone();
        workers.retain(|pid| *pid != master);
        workers.sort();
        for worker in &workers {
            assert_eq!(found_from(*worker, port, &everyone), workers);
        }
    }

    #[test]
    fn workers_in_groups_of_their_own_are_found_when_their_master_has_ended() {
        struct Workers(Vec<pid_t>);
        impl Drop for Workers {
            fn drop(&mut self) {
                // SAFETY: takes two numbers, of programs started here that run for a minute.
                self.0
                    .iter()
                    .for_each(|pid| _ = unsafe { libc::kill(*pid, libc::SIGKILL) });
            }
        }
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let script = "set -m; sleep 60 >&2 & echo $!; sleep 60 >&2 & echo $!";
        let mut shell = shell_with(&listener, script);
        let said = shell
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .output()
            .unwrap()
            .stdout;
        drop(listener);
        let said = String::from_utf8(said).unwrap();
        let mut workers = Workers(said.lines().map(|pid| pid.parse().unwrap()).collect());
        workers.0.sort();
        let workers = &workers.0;
        assert_eq!(workers.len(), 2);
        let is_alone =
            |pid: &pid_t| information(*pid).is_some_and(|info| info.pbi_ppid == 1 && info.pbi_pgid == info.pbi_pid);
        assert!(soon(|| workers.iter().all(is_alone)));
        assert!(soon(|| workers.iter().all(|pid| age(*pid) > SETTLED_AFTER)));
        for worker in workers {
            assert_eq!(found_from(*worker, port, workers), *workers);
        }
    }

    #[test]
    fn one_that_has_another_socket_under_the_number_is_not_named_for_long() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let shell = shared_with_a_shell(&listener);
        let leader = shell.0.id() as pid_t;
        assert!(soon(|| group(leader).len() == 3));
        let mut below = group(leader);
        below.sort();
        let everyone: Vec<pid_t> = [&[own()], &below[..]].concat();
        assert!(soon(|| everyone.iter().all(|pid| age(*pid) > SETTLED_AFTER)));
        let mut listeners = Listeners::default();
        let look = |listeners: &mut Listeners| -> Vec<pid_t> {
            listeners.held(on(port), &only(&everyone)).into_keys().collect()
        };
        assert_eq!(look(&mut listeners).len(), 4);
        let other = keep_from_programs(std::net::UdpSocket::bind("127.0.0.1:0").unwrap());
        // SAFETY: both are open, and the second stays the listener's to close.
        checked(unsafe { libc::dup2(other.as_raw_fd(), listener.as_raw_fd()) }).unwrap();

        let holds_for = HOLDS_FOR.as_micros() as u64;
        listeners.0.values_mut().for_each(|known| known.confirmed -= holds_for);
        assert_eq!(look(&mut listeners), below);
        assert_eq!(times_taken_hold(|| assert_eq!(look(&mut listeners), below)), 0);
    }

    fn age(pid: pid_t) -> Duration {
        let started = information(pid).map_or(0, |info| started_exactly(&info));
        Duration::from_micros(now().saturating_sub(started))
    }

    fn own_age() -> Duration {
        age(own())
    }

    #[test]
    fn without_the_statistics_only_what_has_settled_is_looked_at() {
        let (_listener, port) = listen("[::1]:0");
        assert!(soon(|| own_age() > SETTLED_AFTER));
        let found = held_by_the_settled(&only(&[own()]));
        assert!(found[&own()].contains(&(port, "::1".to_string())));
        let young = Ended(Command::new("/bin/sleep").arg("60").process_group(0).spawn().unwrap());
        TAKEN_HOLD_OF.take();
        held_by_the_settled(&only(&[young.0.id() as pid_t]));
        assert_eq!(TAKEN_HOLD_OF.take(), [0; 0]);
    }

    #[test]
    fn an_answer_that_is_not_as_known_is_none() {
        let described = |length: usize, state: u32| {
            let mut all = message(0, DESCRIPTION, 0, &vec![0; length - HEADER]);
            all[PROVIDER..PROVIDER + 4].copy_from_slice(&KERNEL_TCP.to_ne_bytes());
            all[STATE..STATE + 4].copy_from_slice(&state.to_ne_bytes());
            all[START] = 7;
            all[LAST_PID..LAST_PID + 4].copy_from_slice(&42u32.to_ne_bytes());
            all[LOCAL + 1] = libc::AF_INET6 as u8;
            all[LOCAL + 2..LOCAL + 4].copy_from_slice(&5173u16.to_be_bytes());
            all
        };
        let read = |messages: &[u8]| {
            let mut found = BTreeMap::new();
            read_answer(messages, 2, &mut found).map(|answer| (answer, found.into_iter().collect::<Vec<_>>()))
        };
        let socket = Socket {
            made: 7,
            port: 5173,
            host: "::1".to_string(),
        };
        let done = message(2, SUCCESS, 0, &[]);
        let more = message(2, SUCCESS, CONTINUES, &[]);
        for length in DESCRIPTION_LENGTHS {
            let all = [described(length, LISTENING), described(length, 4), done.clone()].concat();
            assert_eq!(read(&all), Some((Answer::Done, vec![(socket.clone(), 42)])));
        }
        assert_eq!(read(&more), Some((Answer::Continues, vec![])));
        // Somebody else's answer, such as that to the message before.
        assert_eq!(read(&message(1, SUCCESS, 0, &[])), Some((Answer::Partly, vec![])));

        assert_eq!(read(&described(408, LISTENING)), None);
        assert_eq!(read(&described(400, LISTENING)[..200]), None);
        assert_eq!(read(&message(2, 1, 0, &[0; 8])), None);
        assert_eq!(read(&[0; 24]), None);
        let mut of_another_kind = described(400, LISTENING);
        of_another_kind[PROVIDER] = 3;
        assert_eq!(read(&of_another_kind), None);
        let mut without_an_address = described(400, LISTENING);
        without_an_address[LOCAL + 1] = 0;
        assert_eq!(read(&without_an_address), None);
    }

    #[test]
    fn the_structure_sizes_match_the_system_headers() {
        // Values printed by a C program using <sys/proc_info.h> on macOS 27 (arm64).
        assert_eq!(size_of::<SocketInfo>(), 792);
        assert_eq!(size_of::<libc::proc_fdinfo>(), 8);
    }
}
