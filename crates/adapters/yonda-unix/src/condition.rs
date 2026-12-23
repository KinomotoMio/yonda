//! What an open app says of itself, where `yonda doctor` finds it: a file for each process,
//! `$YONDA_HOME/running/<pid>.json`, which only the same user can read. A file and not a
//! socket, because the app listens only while windows are shared.

use std::fs::{self, DirBuilder};
use std::io::{self, ErrorKind};
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::SystemTime;

use yonda_protocol::call::{decode, encode};
use yonda_protocol::doctor::AppCondition;

use crate::calls::put;

/// How old what an app said may be, in seconds. It says it every minute, so one that has
/// said nothing for longer hangs, or is not that process any more.
const FRESH: u64 = 3 * 60;

/// How far two readings of the clock may be apart that should be in order, in seconds.
const SLACK: u64 = 5;

fn now() -> u64 {
    // A clock set before 1970 is not worth more than this.
    yonda_client::drop::seconds(SystemTime::now()).unsigned_abs()
}

fn directory(state: &Path) -> PathBuf {
    state.join("running")
}

/// The app's side.
pub struct AppReport {
    directory: PathBuf,
    /// What does not change while the app is open.
    base: AppCondition,
    withdrawn: Mutex<bool>,
}

impl AppReport {
    /// To be called at launch, while the program's file is still the one that was started.
    /// Removes what apps that were killed have left.
    pub fn opened(state: &Path) -> Self {
        let directory = directory(state);
        for entry in fs::read_dir(&directory).into_iter().flatten().flatten() {
            if entry.file_name().to_str().and_then(writer).is_some_and(has_ended) {
                let _ = fs::remove_file(entry.path());
            }
        }
        let executable = std::env::current_exe().and_then(fs::canonicalize).ok();
        let file = executable.as_ref().and_then(|path| fs::metadata(path).ok());
        AppReport {
            directory,
            base: AppCondition {
                pid: std::process::id(),
                version: env!("CARGO_PKG_VERSION").to_string(),
                opened_at: now(),
                executable: executable.map(|path| path.to_string_lossy().into_owned()),
                device: file.as_ref().map(MetadataExt::dev),
                file: file.as_ref().map(MetadataExt::ino),
                ..AppCondition::default()
            },
            withdrawn: Mutex::new(false),
        }
    }

    /// Says how things stand now, in place of what was said before. `fill` adds what the app
    /// knows to what is known here.
    pub fn say(&self, fill: impl FnOnce(&mut AppCondition)) -> io::Result<()> {
        let mut condition = self.base.clone();
        fill(&mut condition);
        condition.said_at = now();
        // Held while writing, so that nothing is written once it is withdrawn.
        let withdrawn = self.withdrawn.lock().unwrap_or_else(PoisonError::into_inner);
        if *withdrawn {
            return Ok(());
        }
        DirBuilder::new().recursive(true).mode(0o700).create(&self.directory)?;
        put(&self.directory, &self.name(), encode(&condition).as_bytes())
    }

    /// The app is about to end, and says nothing more.
    pub fn withdraw(&self) {
        *self.withdrawn.lock().unwrap_or_else(PoisonError::into_inner) = true;
        let _ = fs::remove_file(self.directory.join(self.name()));
    }

    fn name(&self) -> String {
        format!("{}.json", self.base.pid)
    }
}

/// What the apps that are open have said lately, the one opened last first. An error means
/// that something is kept from this process, and that nothing else was found.
pub fn read(state: &Path) -> io::Result<Vec<AppCondition>> {
    let entries = match fs::read_dir(directory(state)) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        entries => entries?,
    };
    let now = now();
    let mut said = Vec::new();
    let mut refused = None;
    for entry in entries {
        let path = entry?.path();
        if path.extension().is_none_or(|extension| extension != "json") {
            continue;
        }
        match fs::read(&path) {
            // What is not from an app says nothing, and does not stand in the way of one.
            Ok(text) => said.extend(decode::<AppCondition>(&String::from_utf8_lossy(&text))),
            // The app has just ended.
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => refused = Some(error),
        }
    }
    said.retain(|condition| {
        // The clock may have been set back since.
        let is_fresh = condition.said_at <= now + SLACK && now.saturating_sub(condition.said_at) < FRESH;
        is_fresh && !has_ended(condition.pid) && !is_another(condition)
    });
    said.sort_by_key(|condition| std::cmp::Reverse(condition.opened_at));
    match refused {
        Some(error) if said.is_empty() => Err(error),
        _ => Ok(said),
    }
}

/// Whether the process that has the app's number now was started after the app was: the app
/// was killed, and its number given away again.
fn is_another(condition: &AppCondition) -> bool {
    #[cfg(target_os = "macos")]
    {
        libc::pid_t::try_from(condition.pid)
            .ok()
            .and_then(crate::processes_macos::started_at)
            .is_some_and(|started| started > condition.opened_at.saturating_add(SLACK))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = condition;
        false
    }
}

/// Whether the file the app was started from is no longer where it was, or another has taken
/// its place: what runs is not what is installed. `None` if the app did not say.
pub fn is_replaced(condition: &AppCondition) -> Option<bool> {
    let (path, device, file) = (condition.executable.as_ref()?, condition.device?, condition.file?);
    match fs::metadata(path) {
        Ok(now) => Some((now.dev(), now.ino()) != (device, file)),
        Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => Some(true),
        // It cannot be seen from here.
        Err(_) => None,
    }
}

/// The process that wrote a file of this name, finished (`7.json`) or not (`.7.json.7.0`).
fn writer(name: &str) -> Option<u32> {
    name.trim_start_matches('.').split('.').next()?.parse().ok()
}

/// A process that may not be asked about, as in a sandbox, has not ended for all we know.
fn has_ended(pid: u32) -> bool {
    let Some(pid) = libc::pid_t::try_from(pid).ok().filter(|&pid| pid > 0) else {
        return true;
    };
    // SAFETY: takes two numbers; signal 0 only asks.
    unsafe { libc::kill(pid, 0) == -1 && io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH) }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use yonda_protocol::doctor::Sharing;

    use super::*;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("yonda-condition-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            Scratch(path)
        }

        fn write(&self, condition: &AppCondition) {
            fs::create_dir_all(directory(&self.0)).unwrap();
            let name = format!("{}.json", condition.pid);
            fs::write(directory(&self.0).join(name), encode(condition)).unwrap();
        }

        fn names(&self) -> Vec<String> {
            let mut names: Vec<_> = fs::read_dir(directory(&self.0))
                .unwrap()
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .collect();
            names.sort();
            names
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// The number of a process that has ended and been waited for.
    fn ended() -> u32 {
        let mut process = std::process::Command::new("/usr/bin/true").spawn().unwrap();
        process.wait().unwrap();
        process.id()
    }

    fn by(pid: u32, said_at: u64) -> AppCondition {
        AppCondition {
            pid,
            opened_at: now(),
            said_at,
            ..AppCondition::default()
        }
    }

    #[test]
    fn what_the_app_says_is_read_until_it_withdraws_it() {
        let scratch = Scratch::new("said");
        let report = AppReport::opened(&scratch.0);
        assert!(!scratch.0.exists(), "nothing is made before something is said");
        assert!(read(&scratch.0).unwrap().is_empty());

        report.say(|condition| condition.sharing = Some(Sharing::Off)).unwrap();
        report.say(|condition| condition.sharing = Some(Sharing::On)).unwrap();
        let said = read(&scratch.0).unwrap();
        assert_eq!(said.len(), 1);
        assert_eq!((said[0].pid, said[0].sharing), (std::process::id(), Some(Sharing::On)));
        assert_eq!(said[0].sees_screen, None);
        assert_eq!(is_replaced(&said[0]), Some(false));

        report.withdraw();
        report.say(|_| {}).unwrap();
        assert!(scratch.names().is_empty());
    }

    #[test]
    fn it_is_for_this_user_only() {
        let scratch = Scratch::new("mode");
        AppReport::opened(&scratch.0).say(|_| {}).unwrap();
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        let running = directory(&scratch.0);
        assert_eq!(mode(&running), 0o700);
        assert_eq!(scratch.names(), [format!("{}.json", std::process::id())]);
        assert_eq!(mode(&running.join(&scratch.names()[0])), 0o600);
    }

    #[test]
    fn an_app_that_ended_or_has_long_been_silent_does_not_count() {
        let now = now();
        let scratch = Scratch::new("old");
        scratch.write(&by(ended(), now));
        assert!(read(&scratch.0).unwrap().is_empty());
        scratch.write(&by(std::process::id(), now - FRESH - 1));
        assert!(read(&scratch.0).unwrap().is_empty());
        scratch.write(&by(std::process::id(), now + 60));
        assert!(read(&scratch.0).unwrap().is_empty(), "the clock was set back");
        scratch.write(&by(std::process::id(), now - 60));
        assert_eq!(read(&scratch.0).unwrap().len(), 1);
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn another_process_with_the_number_of_a_killed_app_is_not_the_app() {
        let scratch = Scratch::new("reused");
        scratch.write(&AppCondition {
            opened_at: 5,
            ..by(std::process::id(), now())
        });
        assert!(read(&scratch.0).unwrap().is_empty());
    }

    #[test]
    fn a_file_that_cannot_be_read_hides_no_app_that_can() {
        let scratch = Scratch::new("broken");
        fs::create_dir_all(directory(&scratch.0)).unwrap();
        fs::write(directory(&scratch.0).join("9.json"), [0xff]).unwrap();
        assert!(read(&scratch.0).unwrap().is_empty(), "nobody is kept from anything");
        // A directory is refused to whoever reads it as a file, whatever they may do.
        fs::create_dir(directory(&scratch.0).join("8.json")).unwrap();
        assert!(read(&scratch.0).is_err());
        scratch.write(&by(std::process::id(), now()));
        assert_eq!(read(&scratch.0).unwrap().len(), 1);
    }

    #[test]
    fn the_app_opened_last_comes_first() {
        let now = now();
        let scratch = Scratch::new("several");
        for (pid, opened_at) in [(std::process::id(), now), (crate::system::parent(), now + 4)] {
            scratch.write(&AppCondition {
                opened_at,
                ..by(pid, now)
            });
        }
        let opened: Vec<_> = read(&scratch.0).unwrap().iter().map(|said| said.opened_at).collect();
        assert_eq!(opened, [now + 4, now]);
    }

    #[test]
    fn what_a_killed_app_left_is_removed_at_the_next_launch() {
        let scratch = Scratch::new("left");
        let (gone, own) = (ended(), std::process::id());
        scratch.write(&by(gone, 1));
        scratch.write(&by(own, 1));
        for name in [format!(".{gone}.json.{gone}.0"), "notes".to_string()] {
            fs::write(directory(&scratch.0).join(name), "{").unwrap();
        }
        AppReport::opened(&scratch.0);
        assert_eq!(scratch.names(), [format!("{own}.json"), "notes".to_string()]);
    }

    #[test]
    fn a_program_replaced_moved_or_deleted_while_open_is_noticed() {
        let scratch = Scratch::new("replaced");
        let bundle = scratch.0.join("Yonda.app");
        let program = bundle.join("Yonda");
        let install = || {
            fs::create_dir_all(&bundle).unwrap();
            fs::write(&program, "old").unwrap();
            let file = fs::metadata(&program).unwrap();
            AppCondition {
                executable: Some(program.to_string_lossy().into_owned()),
                device: Some(file.dev()),
                file: Some(file.ino()),
                ..AppCondition::default()
            }
        };

        let open = install();
        assert_eq!(is_replaced(&open), Some(false));
        fs::write(scratch.0.join("new"), "new").unwrap();
        fs::rename(scratch.0.join("new"), &program).unwrap();
        assert_eq!(is_replaced(&open), Some(true), "a file renamed over it");

        let open = install();
        fs::rename(&bundle, scratch.0.join("Old.app")).unwrap();
        assert_eq!(is_replaced(&open), Some(true), "the bundle moved aside");

        let open = install();
        fs::remove_dir_all(&bundle).unwrap();
        assert_eq!(is_replaced(&open), Some(true), "the bundle deleted");

        assert_eq!(is_replaced(&AppCondition::default()), None);
    }
}
