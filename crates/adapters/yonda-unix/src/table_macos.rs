//! This user's processes on macOS, as stopping a server needs to know them: which of them an
//! agent is or was started by, besides what libproc says of each.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use libc::{c_int, pid_t};
use yonda_host::ports::tree::{agent_of, is_typed_into};
use yonda_host::ports::{Conversation, Process, Processes};

use crate::listeners_macos::{Listeners, Listening, own_processes};
use crate::ports_macos::working_directory;
use crate::processes_macos::{Executable, ancestors, executable, information, process_name, started_exactly};

/// Every process, with what does not change about one remembered from one look to the next.
#[derive(Default)]
pub struct Table {
    known: BTreeMap<pid_t, Known>,
    buffer: Vec<u8>,
}

/// It runs the same program for as long as `run` stays the same.
struct Known {
    run: Run,
    name: String,
    in_an_app: bool,
    typed_into: bool,
    agent: Option<String>,
    /// Once hidden or not to be read, it stays that way: what is told of a server is not to
    /// change with every look.
    conversation: Conversation,
}

/// When it was started, whether it has begun to run a program of its own, and which. Until
/// then a new process is the image of the one that started it.
type Run = (u64, bool, Vec<libc::c_char>);

const PROC_FLAG_EXEC: u32 = 0x4000; // <sys/proc_info.h>

/// No process is started with more than this.
const ARG_MAX: usize = 1024 * 1024; // <sys/syslimits.h>

impl Table {
    /// `processes` are this user's, and `listeners` what they listen on at the same moment.
    pub fn all(&mut self, processes: &BTreeMap<pid_t, libc::proc_bsdinfo>, listeners: &Listening) -> Vec<Process> {
        let mut before = std::mem::take(&mut self.known);
        let mut all = Vec::new();
        for (&pid, info) in processes {
            let started = started_exactly(info);
            let run = (started, info.pbi_flags & PROC_FLAG_EXEC != 0, info.pbi_comm.to_vec());
            let known = match before.remove(&pid).filter(|known| known.run == run) {
                Some(known) => known,
                None => self.look(pid, run),
            };
            let mut listens: Vec<u16> = listeners
                .get(&pid)
                .into_iter()
                .flatten()
                .map(|(port, _)| *port)
                .collect();
            listens.dedup();
            all.push(Process {
                pid,
                parent: info.pbi_ppid as pid_t,
                group: info.pbi_pgid as pid_t,
                started,
                name: known.name.clone(),
                in_an_app: known.in_an_app,
                typed_into: known.typed_into,
                folder: (!listens.is_empty()).then(|| working_directory(pid)).flatten(),
                listens,
                agent: known.agent.clone(),
                conversation: known.conversation.clone(),
            });
            self.known.insert(pid, known);
        }
        all
    }

    fn look(&mut self, pid: pid_t, run: Run) -> Known {
        let name = process_name(pid);
        let given = given(pid, &mut self.buffer);
        let program = match executable(pid) {
            Executable::At(program) => Some(program),
            // An application may have been updated under it.
            Executable::Gone | Executable::Refused => given.and_then(started_from),
        };
        let arguments = given.map(arguments).unwrap_or_default();
        let path = program
            .as_ref()
            .map_or(name.as_str().into(), |program| program.to_string_lossy());
        Known {
            agent: agent_of(&path, &arguments).map(str::to_string),
            typed_into: is_typed_into(&path, &arguments),
            // Nor is it known then to be none.
            in_an_app: program.as_deref().is_none_or(is_in_an_app),
            conversation: given.map_or(Conversation::Hidden, conversation),
            run,
            name,
        }
    }
}

/// What the process was started with, as the kernel hands it over: the number of arguments, the
/// path of the program, the arguments, the variables, and what the system adds for its own use.
/// Each ends with a zero, and there may be more of those in between.
fn given(pid: pid_t, buffer: &mut Vec<u8>) -> Option<&[u8]> {
    buffer.resize(ARG_MAX, 0);
    let mut name = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
    let mut size = buffer.len();
    // SAFETY: `buffer` and `size` describe a writable buffer of exactly that size, and `name`
    // is as long as it is said to be.
    let status = unsafe {
        libc::sysctl(
            name.as_mut_ptr(),
            name.len() as libc::c_uint,
            buffer.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    (status == 0).then(|| &buffer[..size])
}

/// Where the arguments begin, and how many there are.
fn split(given: &[u8]) -> Option<(usize, &[u8])> {
    let (count, rest) = given.split_first_chunk::<4>()?;
    let path = rest.iter().position(|&byte| byte == 0)?;
    let padding = rest[path..].iter().position(|&byte| byte != 0)?;
    Some((
        usize::try_from(c_int::from_ne_bytes(*count)).ok()?,
        &rest[path + padding..],
    ))
}

/// The path that the program was started by, which may be from where that was.
fn started_from(given: &[u8]) -> Option<PathBuf> {
    let path = given.get(4..)?.split(|&byte| byte == 0).next()?;
    (!path.is_empty()).then(|| OsStr::from_bytes(path).into())
}

fn arguments(given: &[u8]) -> Vec<String> {
    let Some((count, rest)) = split(given) else {
        return Vec::new();
    };
    // Only the first are asked about, up to the script of an interpreter.
    let first = rest.split(|&byte| byte == 0).take(count.min(16));
    first
        .map(|argument| String::from_utf8_lossy(argument).into_owned())
        .collect()
}

/// Only the variables that agents set are looked at. A program that gave itself a name, as npm
/// does, has written it over its arguments, with zeros after it.
fn conversation(given: &[u8]) -> Conversation {
    let Some((count, rest)) = split(given) else {
        return Conversation::Hidden;
    };
    let after: Vec<&[u8]> = rest
        .split(|&byte| byte == 0)
        .skip(count)
        .filter(|variable| !variable.is_empty())
        .collect();
    // Where the system hides them, what it adds itself is still there, in small letters.
    let is_variable = |entry: &&[u8]| entry.first().is_some_and(u8::is_ascii_uppercase);
    if !after.iter().any(is_variable) {
        return Conversation::Hidden;
    }
    Conversation::from_variables(|name| {
        let mut values = after.iter().filter_map(|entry| {
            let value = entry.strip_prefix(name.as_bytes())?.strip_prefix(b"=")?;
            Some(String::from_utf8_lossy(value).into_owned())
        });
        values.next()
    })
}

/// A program in a framework is none of an application, though it may come as one, as Python
/// does. Neither are the tools that Xcode has inside.
fn is_in_an_app(program: &Path) -> bool {
    let has = |path: &Path, wanted: &str| path.extension().is_some_and(|extension| extension == wanted);
    let Some(app) = program.ancestors().filter(|path| has(path, "app")).last() else {
        return false;
    };
    !app.ancestors().any(|path| has(path, "framework")) && !program.starts_with(app.join("Contents/Developer"))
}

/// The processes of this machine.
#[derive(Default)]
pub struct SystemProcesses(Mutex<(Listeners, Table)>);

impl SystemProcesses {
    /// What [`Processes::all`] says, but for what each listens on, which is not looked at.
    pub fn without_ports(&self) -> Vec<Process> {
        let mut known = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        known.1.all(&own_processes(), &Listening::new())
    }
}

impl Processes for SystemProcesses {
    fn all(&self) -> Vec<Process> {
        let mut known = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let (listeners, table) = &mut *known;
        let (processes, listening) = listeners.all();
        table.all(&processes, &listening)
    }

    fn is_served(&self, port: u16) -> bool {
        crate::ports::answers_here(port)
    }

    fn led_here(&self) -> Vec<i32> {
        let mut all = ancestors();
        all.push(std::process::id() as pid_t);
        all
    }

    fn end(&self, who: &Process, forced: bool) -> Result<(), String> {
        // Zero and below mean whole groups, and the first process is the system's.
        if who.pid <= 1 {
            return Err(format!("{} is not the number of a process to end", who.pid));
        }
        if information(who.pid).map(|info| started_exactly(&info)) != Some(who.started) {
            return Ok(());
        }
        let signal = if forced { libc::SIGKILL } else { libc::SIGTERM };
        // SAFETY: takes two numbers.
        if unsafe { libc::kill(who.pid, signal) } == 0 {
            return Ok(());
        }
        let error = std::io::Error::last_os_error();
        match error.raw_os_error() {
            Some(libc::ESRCH) => Ok(()),
            _ => Err(error.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;
    use std::os::unix::process::CommandExt;
    use std::process::{Child, Command, Stdio};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU16, Ordering};
    use std::time::{Duration, Instant};

    use yonda_host::MirrorPolicy;
    use yonda_host::ports::Stopping;
    use yonda_protocol::stop::Came;

    use super::*;
    use crate::inherited::keep_from_programs;
    use crate::soon;

    /// What the copies of this program below run.
    #[test]
    fn serves_if_told_to() {
        let Ok(port) = std::env::var("YONDA_TEST_SERVES") else {
            return;
        };
        if let Some(program) = std::env::var_os("YONDA_TEST_EDITOR") {
            let mut server = Command::new(program);
            server.args(["--exact", "table_macos::tests::serves_if_told_to"]);
            server.env_remove("YONDA_TEST_EDITOR").status().unwrap();
            return;
        }
        if std::env::var_os("YONDA_TEST_DEAF").is_some() {
            // SAFETY: a signal that is ignored runs nothing.
            unsafe { libc::signal(libc::SIGTERM, libc::SIG_IGN) };
        }
        // It may start another below, while the test lists ports.
        let _listener = keep_from_programs(TcpListener::bind(("127.0.0.1", port.parse().unwrap())).unwrap());
        if std::env::var_os("YONDA_TEST_AGENT").is_some() {
            // One that is an agent by its name, at a port that does not matter.
            let agent = Command::new(std::env::current_exe().unwrap())
                .arg0("claude")
                .args(["--exact", "table_macos::tests::serves_if_told_to"])
                .env_remove("YONDA_TEST_AGENT")
                .env("YONDA_TEST_SERVES", "0")
                .spawn();
            agent.unwrap().wait().unwrap();
        }
        // Should whoever started it be gone without ending it.
        std::thread::sleep(Duration::from_secs(60));
    }

    /// Processes this test started, in a group of their own, serving on a port nothing used.
    struct Tree {
        top: Child,
        port: u16,
        home: PathBuf,
    }

    impl Tree {
        /// `script` runs the server as `"$@"`.
        fn grown(name: &str, script: &str, variables: &[(&str, &str)]) -> Tree {
            let home = std::env::temp_dir().join(format!("yonda-tree-{name}-{}", std::process::id()));
            std::fs::create_dir_all(home.join("shop")).unwrap();
            let home = home.canonicalize().unwrap();
            // One that the system would hand out by itself is not offered.
            static NEXT: AtomicU16 = AtomicU16::new(0);
            let port = loop {
                let port = 20_000 + (std::process::id() % 20_000) as u16 + NEXT.fetch_add(1, Ordering::Relaxed);
                if TcpListener::bind(("127.0.0.1", port)).is_ok() {
                    break port;
                }
            };
            let mut top = Command::new("/bin/sh");
            top.args(["-c", script, "sh"])
                .arg(std::env::current_exe().unwrap())
                .args(["--exact", "table_macos::tests::serves_if_told_to"])
                .env_remove("CODEX_THREAD_ID")
                .env_remove("CLAUDE_CODE_SESSION_ID")
                .env("YONDA_TEST_SERVES", port.to_string())
                .envs(variables.iter().copied())
                .current_dir(home.join("shop"))
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .process_group(0);
            let tree = Tree {
                top: top.spawn().unwrap(),
                port,
                home,
            };
            let limit = Instant::now() + Duration::from_secs(10);
            while tree.server().is_none() {
                assert!(Instant::now() < limit, "{name} did not start");
                std::thread::sleep(Duration::from_millis(50));
            }
            tree
        }

        fn group(&self) -> i32 {
            self.top.id() as i32
        }

        fn server(&self) -> Option<Process> {
            let mut all = SystemProcesses::default().all();
            all.retain(|process| process.group == self.group() && process.listens.contains(&self.port));
            all.pop()
        }

        fn stop(&self, seen: &Process, forced: bool) -> Came {
            let guarded = Guarded {
                system: SystemProcesses::default(),
                group: self.group(),
                strangers: Arc::default(),
            };
            let strangers = Arc::clone(&guarded.strangers);
            let mut stopping = Stopping::new(
                crate::ports::source().unwrap(),
                MirrorPolicy::new(&self.home.to_string_lossy(), 49152),
                crate::ports::resolver(),
                Box::new(guarded),
            );
            let stopped = stopping.stop(self.port, Some((seen.pid, seen.started)), forced);
            assert_eq!(
                *strangers.lock().unwrap(),
                [0; 0],
                "it chose processes that are not the test's"
            );
            stopped.came
        }
    }

    impl Drop for Tree {
        fn drop(&mut self) {
            // The group is still this one's: its first process has not been waited for.
            // SAFETY: takes two numbers.
            unsafe { libc::kill(-self.group(), libc::SIGKILL) };
            let _ = self.top.wait();
            let _ = std::fs::remove_dir_all(&self.home);
        }
    }

    /// This is somebody's machine. Whatever is chosen, only the test's own is ended.
    struct Guarded {
        system: SystemProcesses,
        group: i32,
        strangers: Arc<Mutex<Vec<i32>>>,
    }

    impl Processes for Guarded {
        fn all(&self) -> Vec<Process> {
            self.system.all()
        }
        fn is_served(&self, port: u16) -> bool {
            self.system.is_served(port)
        }
        fn led_here(&self) -> Vec<i32> {
            self.system.led_here()
        }
        fn end(&self, who: &Process, forced: bool) -> Result<(), String> {
            if who.group != self.group || who.pid <= 1 {
                self.strangers.lock().unwrap().push(who.pid);
                return Err("not the test's".to_string());
            }
            self.system.end(who, forced)
        }
    }

    const AGAIN_AND_AGAIN: &str = r#"while true; do "$@"; sleep 0.2; done"#;

    #[test]
    fn a_shell_that_starts_a_server_again_and_again_ends_with_it() {
        let tree = Tree::grown("loop", AGAIN_AND_AGAIN, &[("CODEX_THREAD_ID", "made-up")]);
        let server = tree.server().unwrap();
        let of_codex = Conversation::from_variables(|name| (name == "CODEX_THREAD_ID").then(|| "made-up".to_string()));
        assert_eq!(server.conversation, of_codex);
        assert_eq!(server.folder.as_deref(), tree.home.join("shop").to_str());
        // What a client is told of it, by which it can ask, and the same with every look.
        let mut source = crate::ports::source().unwrap();
        for _ in 0..2 {
            let ports = source.scan(&mut crate::ports::resolver());
            let port = ports.iter().find(|port| port.port == tree.port).unwrap();
            assert_eq!((port.pid, port.started), (server.pid, Some(server.started)));
            assert_eq!(port.agent.as_deref(), Some("Codex"));
        }
        let all = SystemProcesses::default().all();
        let shell = all.iter().find(|process| process.pid == tree.group()).unwrap();
        // macOS says so of its own programs, which is not that it has none. Where its protection
        // of them is off, as on GitHub's machines, they are read like any other.
        assert!(shell.conversation == Conversation::Hidden || shell.conversation == of_codex);
        assert_eq!(tree.stop(&server, false), Came::Closed);
        assert_eq!(tree.stop(&server, false), Came::Gone);
    }

    #[test]
    fn a_launcher_with_something_else_to_look_after_starts_it_again() {
        let tree = Tree::grown("again", &format!("sleep 60 & {AGAIN_AND_AGAIN}"), &[]);
        let server = tree.server().unwrap();
        assert_eq!(server.conversation, Conversation::None);
        assert_eq!(tree.stop(&server, false), Came::Again);
        // One that is told to end, does not, and takes its time.
        let tree = Tree::grown("trap", r#"trap : TERM; while true; do "$@"; sleep 2; done"#, &[]);
        let server = tree.server().unwrap();
        assert_eq!(tree.stop(&server, false), Came::Again);
    }

    #[test]
    fn a_server_that_does_not_listen_to_the_signal_is_ended_by_force() {
        let tree = Tree::grown("deaf", r#""$@"; true"#, &[("YONDA_TEST_DEAF", "1")]);
        let server = tree.server().unwrap();
        assert_eq!(tree.stop(&server, false), Came::Still);
        // Another that has the number by now is left alone.
        let another = Process {
            started: server.started + 1,
            ..server.clone()
        };
        assert_eq!(tree.stop(&another, true), Came::Other);
        assert_eq!(SystemProcesses::default().end(&another, true), Ok(()));
        assert!(tree.server().is_some_and(|there| there.is(&server)));
        assert_eq!(tree.stop(&server, true), Came::Closed);
    }

    #[test]
    fn an_application_replaced_while_it_runs_is_still_one() {
        // Its program is a copy of this one, which starts the server and then waits for it.
        let script = r#"d=../Editor.app/Contents/MacOS; mkdir -p "$d"; cp "$1" "$d/Editor"
            YONDA_TEST_EDITOR="$1" "$d/Editor" "$2" "$3"; true"#;
        let tree = Tree::grown("app", script, &[]);
        let server = tree.server().unwrap();
        let editor = || {
            let all = SystemProcesses::default().all();
            all.into_iter().find(|process| process.pid == server.parent).unwrap()
        };
        let before = editor();
        assert!(before.in_an_app && before.name == "Editor");
        std::fs::remove_dir_all(tree.home.join("Editor.app")).unwrap();
        assert_eq!(executable(before.pid), Executable::Gone);
        assert!(editor().in_an_app);
        let all = SystemProcesses::default().all();
        let run = yonda_host::ports::tree::run_of(&server, tree.port, &all);
        assert!(run.len() == 1 && run[0].is(&server), "{run:?}");
    }

    #[test]
    fn a_server_with_an_agent_inside_is_left_running() {
        let tree = Tree::grown("agent", r#""$@"; true"#, &[("YONDA_TEST_AGENT", "1")]);
        let server = tree.server().unwrap();
        assert!(soon(|| crate::app::agents_below(server.pid) == ["Claude Code"]));
        assert_eq!(crate::app::agents_below(tree.group()), ["Claude Code"]);
        for forced in [false, true] {
            assert_eq!(tree.stop(&server, forced), Came::Agent);
        }
        assert!(tree.server().is_some_and(|there| there.is(&server)));
    }

    #[test]
    fn a_group_and_the_first_process_are_never_told_to_end() {
        let own = std::process::id() as i32;
        let table = SystemProcesses::default();
        let this = table.all().into_iter().find(|process| process.pid == own).unwrap();
        for pid in [1, 0] {
            assert!(table.end(&Process { pid, ..this.clone() }, false).is_err());
        }
        assert!(table.led_here().contains(&own));
    }

    #[test]
    fn what_a_process_was_started_with_is_read_as_the_system_writes_it() {
        let made = |count: i32, rest: &str| [&count.to_ne_bytes()[..], rest.as_bytes()].concat();
        let plain = made(
            2,
            "/x/node\0\0\0node\0a b.js\0PATH=/x\0CODEX_THREAD_ID=t\0\0\0ptr_munge=\0",
        );
        assert_eq!(arguments(&plain), ["node", "a b.js"]);
        assert_eq!(started_from(&plain).as_deref(), Some(Path::new("/x/node")));
        assert_eq!((started_from(b"\x01\0\0\0"), started_from(b"")), (None, None));
        assert!(matches!(conversation(&plain), Conversation::Of { agent, id } if agent == "Codex" && id == "t"));
        let titled = made(2, "/x/node\0\0claude\0\0\0\0\0\0PATH=/x\0CLAUDE_CODE_SESSION_ID=t\0\0");
        assert_eq!(arguments(&titled), ["claude", ""]);
        assert!(matches!(conversation(&titled), Conversation::Of { agent, .. } if agent == "Claude Code"));
        // An argument is no variable.
        let argument = made(2, "/x/env\0env\0CODEX_THREAD_ID=t\0PATH=/x\0\0");
        assert_eq!(conversation(&argument), Conversation::None);
        let hidden = made(2, "/bin/bash\0\0/bin/sh\0-c\0\0\0ptr_munge=\0main_stack=\0th_port=\0");
        assert_eq!(conversation(&hidden), Conversation::Hidden);
        for broken in [
            &b""[..],
            b"\x01\0\0\0",
            b"\x01\0\0\0/x/node",
            b"\xff\xff\xff\xff/x\0y\0",
        ] {
            assert_eq!(conversation(broken), Conversation::Hidden);
            assert_eq!(arguments(broken), [""; 0]);
        }
    }

    #[test]
    fn a_tool_that_comes_in_an_application_is_not_part_of_one() {
        let is = |program: &str| is_in_an_app(Path::new(program));
        assert!(is(
            "/Applications/Editor.app/Contents/Frameworks/Editor Helper.app/Contents/MacOS/Editor Helper"
        ));
        assert!(is(
            "/Applications/Editor.app/Contents/Frameworks/A.framework/Versions/A/Helper.app/Contents/MacOS/Helper"
        ));
        let python = "Versions/3.9/Resources/Python.app/Contents/MacOS/Python";
        assert!(!is(&format!("/opt/homebrew/Frameworks/Python.framework/{python}")));
        assert!(!is(&format!(
            "/Applications/Xcode.app/Contents/Developer/Library/Frameworks/Python3.framework/{python}"
        )));
        assert!(!is("/bin/zsh"));
    }
}
