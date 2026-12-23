//! Running another program that may never finish, or never let go of what it was given.

use std::collections::BTreeMap;
use std::ffi::{CString, OsStr};
use std::io::{self, PipeWriter, Read};
use std::mem::MaybeUninit;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::ExitStatusExt;
use std::process::{Command, ExitStatus};
use std::ptr;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use crate::ssh_control::exit_code;

/// What became of the program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ran {
    NotStarted,
    /// It was still at it when the time was up, and was stopped, with all it had started.
    TimedOut,
    Ended {
        /// As a shell would report it.
        status: i32,
        output: Vec<u8>,
        errors: Vec<u8>,
    },
}

/// What is kept of each stream. The rest is read, so that the program can go on, and dropped.
const MOST: usize = 256 * 1024;

/// How long the output may stay open after the program has ended. Something it left running
/// may hold it for good.
const LINGER: Duration = Duration::from_millis(200);

/// The programs that run, each the first of a session. Held while one is started or waited
/// for, so that a number in here never names another process.
static RUNNING: Mutex<Vec<libc::pid_t>> = Mutex::new(Vec::new());

fn running() -> MutexGuard<'static, Vec<libc::pid_t>> {
    RUNNING.lock().unwrap_or_else(PoisonError::into_inner)
}

fn stop(first: libc::pid_t) {
    // SAFETY: takes two numbers. The process has not been waited for, so its number still
    // names its group and no other.
    unsafe { libc::kill(-first, libc::SIGKILL) };
}

/// Ends this process, and first what it runs, with all that has started: a Control-C in the
/// terminal does not reach that, and nothing would be left to keep its time.
pub fn exit(status: i32) -> ! {
    // Held to the end, so that no other thread takes what is stopped here for an outcome.
    let running = running();
    running.iter().copied().for_each(stop);
    std::process::exit(status)
}

/// Runs `command` with nothing to read and no terminal, for no longer than `limit`. Of the
/// command its program, arguments and added variables count, and nothing else.
pub fn run(command: &Command, limit: Duration) -> Ran {
    let until = Instant::now() + limit;
    let (Ok((output, to_output)), Ok((errors, to_errors))) = (io::pipe(), io::pipe()) else {
        return Ran::NotStarted;
    };
    let first = {
        let mut running = running();
        let Ok(first) = start(command, &to_output, &to_errors) else {
            return Ran::NotStarted;
        };
        running.push(first);
        first
    };
    // Else the streams would never end.
    drop((to_output, to_errors));
    let (reading, read) = mpsc::channel();
    let output = keep(output, reading.clone());
    let errors = keep(errors, reading);

    let status = loop {
        let mut running = running();
        let ended = wait(first, libc::WNOHANG);
        if ended.is_none() && Instant::now() < until {
            drop(running);
            thread::sleep(Duration::from_millis(10));
            continue;
        }
        running.retain(|&other| other != first);
        if let Some(status) = ended {
            break status;
        }
        stop(first);
        wait(first, 0);
        return Ran::TimedOut;
    };
    // Nothing is sent: the channel closes once both streams have ended.
    let _ = read.recv_timeout(LINGER);
    Ran::Ended {
        status: exit_code(status),
        output: taken(&output),
        errors: taken(&errors),
    }
}

/// Starts `command` as the first process of a session of its own, so that what it starts can
/// be stopped with it, and so that none of them finds a terminal to ask something on. ssh does
/// not tell the one it starts for a machine on the way that it may not ask.
///
/// [`Command`] can only do that between fork and exec, where macOS now and then ends a process
/// that had several threads, and where the process holds on to all the ports of this one.
fn start(command: &Command, output: &PipeWriter, errors: &PipeWriter) -> io::Result<libc::pid_t> {
    let text = |words: &[&OsStr]| {
        CString::new(
            words
                .iter()
                .flat_map(|word| word.as_bytes())
                .copied()
                .collect::<Vec<_>>(),
        )
    };
    let mut arguments = vec![text(&[command.get_program()])?];
    for argument in command.get_args() {
        arguments.push(text(&[argument])?);
    }
    let mut variables: BTreeMap<_, _> = std::env::vars_os().collect();
    for (name, value) in command.get_envs() {
        match value {
            Some(value) => variables.insert(name.into(), value.into()),
            None => variables.remove(name),
        };
    }
    let variables = variables
        .iter()
        .map(|(name, value)| text(&[name, OsStr::new("="), value]));
    let variables = variables.collect::<Result<Vec<_>, _>>()?;
    let pointers = |texts: &[CString]| {
        let all = texts.iter().map(|text| text.as_ptr().cast_mut());
        all.chain([ptr::null_mut()]).collect::<Vec<_>>()
    };

    #[cfg(target_vendor = "apple")]
    const SETSID: libc::c_int = 0x0400; // <sys/spawn.h>
    #[cfg(not(target_vendor = "apple"))]
    const SETSID: libc::c_int = libc::POSIX_SPAWN_SETSID as libc::c_int;
    // Rust ignores SIGPIPE, and a program it starts should not.
    let flags = SETSID | libc::POSIX_SPAWN_SETSIGDEF as libc::c_int | libc::POSIX_SPAWN_SETSIGMASK as libc::c_int;

    let done = |status: libc::c_int| match status {
        0 => Ok(()),
        error => Err(io::Error::from_raw_os_error(error)),
    };
    let mut pid = 0;
    let mut attributes = MaybeUninit::uninit();
    let mut actions = MaybeUninit::uninit();
    // SAFETY: both structures are initialised before anything else is done with them and
    // destroyed once, and all that is pointed to lives until the call has returned.
    unsafe {
        let mut signals = MaybeUninit::uninit();
        libc::sigemptyset(signals.as_mut_ptr());
        let mut signals = signals.assume_init();
        done(libc::posix_spawnattr_init(attributes.as_mut_ptr()))?;
        libc::posix_spawnattr_setsigmask(attributes.as_mut_ptr(), &signals);
        libc::sigaddset(&mut signals, libc::SIGPIPE);
        libc::posix_spawnattr_setsigdefault(attributes.as_mut_ptr(), &signals);
        let mut started = done(libc::posix_spawnattr_setflags(
            attributes.as_mut_ptr(),
            flags as libc::c_short,
        ));
        if started.is_ok() {
            started = done(libc::posix_spawn_file_actions_init(actions.as_mut_ptr()));
        }
        if started.is_ok() {
            let actions = actions.as_mut_ptr();
            started = done(libc::posix_spawn_file_actions_addopen(
                actions,
                0,
                c"/dev/null".as_ptr(),
                libc::O_RDONLY,
                0,
            ))
            .and_then(|()| done(libc::posix_spawn_file_actions_adddup2(actions, output.as_raw_fd(), 1)))
            .and_then(|()| done(libc::posix_spawn_file_actions_adddup2(actions, errors.as_raw_fd(), 2)))
            .and_then(|()| {
                done(libc::posix_spawnp(
                    &mut pid,
                    arguments[0].as_ptr(),
                    actions,
                    attributes.as_ptr(),
                    pointers(&arguments).as_ptr(),
                    pointers(&variables).as_ptr(),
                ))
            });
            libc::posix_spawn_file_actions_destroy(actions);
        }
        libc::posix_spawnattr_destroy(attributes.as_mut_ptr());
        started.map(|()| pid)
    }
}

/// How the process ended. `None` if it has not, or cannot be waited for.
fn wait(pid: libc::pid_t, options: libc::c_int) -> Option<ExitStatus> {
    let mut status = 0;
    // SAFETY: `status` is writable for the length of the call.
    let ended = unsafe { libc::waitpid(pid, &mut status, options) };
    (ended == pid).then(|| ExitStatus::from_raw(status))
}

/// Reads `stream` to its end on a thread of its own, which holds on to `reading` meanwhile.
fn keep(mut stream: impl Read + Send + 'static, reading: Sender<()>) -> Arc<Mutex<Vec<u8>>> {
    let kept = Arc::new(Mutex::new(Vec::new()));
    let keeping = Arc::clone(&kept);
    thread::spawn(move || {
        let _reading = reading;
        let mut piece = [0; 8192];
        while let Ok(length) = stream.read(&mut piece)
            && length > 0
        {
            let mut kept = keeping.lock().unwrap_or_else(PoisonError::into_inner);
            let room = MOST - kept.len();
            kept.extend_from_slice(&piece[..length.min(room)]);
        }
    });
    kept
}

fn taken(kept: &Mutex<Vec<u8>>) -> Vec<u8> {
    std::mem::take(&mut kept.lock().unwrap_or_else(PoisonError::into_inner))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell(script: &str) -> Command {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", script]);
        command
    }

    const PLENTY: Duration = Duration::from_secs(20);

    #[test]
    fn what_it_said_and_how_it_ended_are_told_apart() {
        assert_eq!(
            run(&shell("cat; echo out; echo err >&2; exit 3"), PLENTY),
            Ran::Ended {
                status: 3,
                output: b"out\n".to_vec(),
                errors: b"err\n".to_vec(),
            }
        );
    }

    #[test]
    fn a_program_that_is_not_there_was_not_started() {
        assert_eq!(run(&Command::new("/nowhere/yonda"), PLENTY), Ran::NotStarted);
    }

    #[test]
    fn it_has_no_terminal_to_ask_on() {
        // An `s` marks the first process of a session, which starts without one. That this
        // test may itself run without a terminal proves nothing.
        let ran = run(&shell("ps -o stat= -p $$"), PLENTY);
        let Ran::Ended { status: 0, output, .. } = ran else {
            panic!("{ran:?}");
        };
        let state = String::from_utf8(output).unwrap();
        assert!(state.contains('s'), "{state}");
    }

    #[test]
    fn it_gets_the_variables_of_this_process_and_those_added() {
        let mut command = shell(r#"echo "$ADDED in ${PATH:+a} ${CARGO_MANIFEST_DIR:-none}""#);
        command.env("ADDED", "one").env_remove("CARGO_MANIFEST_DIR");
        let ran = run(&command, PLENTY);
        assert!(
            matches!(&ran, Ran::Ended { output, .. } if output == b"one in a none\n"),
            "{ran:?}"
        );
    }

    #[test]
    fn output_held_open_by_what_it_left_running_is_not_waited_for() {
        let began = Instant::now();
        let ran = run(&shell("sleep 30 & echo $!"), PLENTY);
        let took = began.elapsed();
        let Ran::Ended { status, output, .. } = ran else {
            panic!("{ran:?}");
        };
        let left: libc::pid_t = String::from_utf8(output).unwrap().trim().parse().unwrap();
        // SAFETY: takes two numbers.
        unsafe { libc::kill(left, libc::SIGKILL) };
        assert_eq!(status, 0);
        assert!(took < Duration::from_secs(10), "{took:?}");
    }

    #[test]
    fn at_the_limit_it_is_stopped_with_what_it_started() {
        let note = std::env::temp_dir().join(format!("yonda-limited-{}", std::process::id()));
        let mut command = shell(r#"sleep 30 & echo $! > "$NOTE"; wait"#);
        command.env("NOTE", &note);
        let began = Instant::now();
        assert_eq!(run(&command, Duration::from_secs(1)), Ran::TimedOut);
        assert!(began.elapsed() < Duration::from_secs(10));

        let started: libc::pid_t = std::fs::read_to_string(&note).unwrap().trim().parse().unwrap();
        let _ = std::fs::remove_file(&note);
        // Whoever inherits it has to notice that it ended.
        let is_gone = (0..200).any(|_| {
            thread::sleep(Duration::from_millis(10));
            // SAFETY: takes two numbers; signal 0 only asks.
            unsafe { libc::kill(started, 0) == -1 }
        });
        assert!(is_gone);
    }

    #[test]
    fn a_program_that_says_too_much_still_ends() {
        let ran = run(&shell("head -c 1000000 /dev/zero"), PLENTY);
        let Ran::Ended { status: 0, output, .. } = ran else {
            panic!("it did not end well");
        };
        assert_eq!(output.len(), MOST);
    }
}
