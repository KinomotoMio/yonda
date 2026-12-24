//! What there is to see, from this process, with nothing touched.

use std::ffi::OsString;
use std::fs;
use std::io::{self, ErrorKind};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use yonda_protocol::doctor::{AppCondition, Notices, Sharing};

use super::hooks::{self, Hooked};
use crate::limited::{self, Ran};

use crate::{condition, microphone, system, system_ssh};

/// Where to look: what this process was given.
pub struct Around {
    pub home: PathBuf,
    pub path: OsString,
    /// `$YONDA_HOME`, or the usual directory.
    pub state: PathBuf,
    pub usual_state: PathBuf,
    pub claude: PathBuf,
    pub codex: PathBuf,
    /// The Applications folder of all users.
    pub applications: PathBuf,
    /// Where macOS loads microphones from that other programs bring, and whether it offers ours.
    pub microphones: PathBuf,
    pub offers_microphone: fn() -> bool,
    /// The app this command came in.
    pub enclosing: Option<PathBuf>,
    pub is_over_ssh: bool,
}

impl Around {
    pub fn from_environment() -> Self {
        let variable = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
        let home = std::env::home_dir().unwrap_or_else(|| PathBuf::from("/"));
        let or = |name: &str, usual: &str| variable(name).map_or_else(|| home.join(usual), PathBuf::from);
        Around {
            path: variable("PATH").unwrap_or_default(),
            state: system::state_directory(),
            usual_state: home.join(".yonda"),
            claude: or("CLAUDE_CONFIG_DIR", ".claude"),
            codex: or("CODEX_HOME", ".codex"),
            applications: "/Applications".into(),
            microphones: microphone::FOLDER.into(),
            offers_microphone: microphone::is_offered,
            enclosing: crate::app::enclosing_app(),
            is_over_ssh: system::is_over_ssh(),
            home,
        }
    }

    /// The ways the home directory may be written, the longest first.
    pub fn homes(&self) -> Vec<String> {
        let written = |path: &Path| path.to_string_lossy().trim_end_matches('/').to_string();
        let mut homes = vec![
            written(&self.home),
            written(&real(&self.home)),
            system::home_directory(),
        ];
        homes.retain(|home| home.len() > 1);
        homes.sort_by_key(|home| std::cmp::Reverse(home.len()));
        homes.dedup();
        homes
    }

    fn own_applications(&self) -> PathBuf {
        self.home.join("Applications")
    }
}

pub struct Facts {
    pub is_over_ssh: bool,
    pub command: OnPath,
    pub calls: Saving,
    /// Of the agents there are: the check's name, the file, and what is in it.
    pub hooks: Vec<(&'static str, PathBuf, Hooked)>,
    /// Only a Mac has the app.
    pub mac: Option<Mac>,
}

/// The first `yonda` on the PATH. With the app it was compared with, if there is one.
pub enum OnPath {
    Bundled {
        app: PathBuf,
    },
    OtherCopy {
        program: PathBuf,
        app: PathBuf,
    },
    Alone {
        program: PathBuf,
    },
    /// There is none, and this link leads nowhere.
    Dangling(PathBuf),
    Nowhere,
}

/// Whether a call made from here can be written down where the app looks.
pub enum Saving {
    Can,
    Cannot { state: PathBuf },
    Elsewhere { state: PathBuf, usual: PathBuf },
}

pub struct Mac {
    /// The app that is open, or else the one that would be.
    pub app: Option<PathBuf>,
    pub open: Open,
    pub place: Place,
    /// Whether macOS lets this copy notify from an Applications folder only. `None`: it could
    /// not be told.
    pub needs_place: Option<bool>,
    /// Whether something listens for viewers, as far as can be told.
    pub has_socket: bool,
    /// The first of the places besides the PATH where a session over SSH finds the command.
    pub over_ssh: Option<PathBuf>,
    pub microphone: microphone::Status,
}

pub enum Open {
    Says {
        condition: Box<AppCondition>,
        are_several: bool,
    },
    /// What runs is no longer what is installed.
    Replaced,
    /// It runs, and has said nothing lately.
    Silent,
    /// This process is not shown enough to tell.
    Hidden,
    Closed,
}

/// Where the app really is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// Directly in an Applications folder.
    Good,
    /// In a folder in one. Whether that will do was not measured.
    Deeper,
    Elsewhere,
}

pub fn look(around: &Around) -> Facts {
    let mut said = condition::read(&around.state);
    let mut state = &around.state;
    // An app opened from the Finder knows nothing of a variable set in this shell.
    let mut is_elsewhere = false;
    if said.as_ref().is_ok_and(Vec::is_empty)
        && let Ok(usual) = condition::read(&around.usual_state)
        && !usual.is_empty()
    {
        said = Ok(usual);
        state = &around.usual_state;
        is_elsewhere = true;
    }
    let mac = cfg!(target_os = "macos").then(|| mac(around, said.ok(), state));
    Facts {
        is_over_ssh: around.is_over_ssh,
        command: on_path(around, mac.as_ref().and_then(|mac| mac.app.as_deref())),
        calls: if is_elsewhere {
            Saving::Elsewhere {
                state: around.state.clone(),
                usual: around.usual_state.clone(),
            }
        } else if can_be_made(&around.state.join("calls")) {
            Saving::Can
        } else {
            Saving::Cannot {
                state: around.state.clone(),
            }
        },
        hooks: [
            ("hook-claude-code", &around.claude, "settings.json"),
            ("hook-codex", &around.codex, "hooks.json"),
        ]
        .into_iter()
        // One that is kept from this process is there, for all it knows.
        .filter(|(_, directory, _)| fs::metadata(directory).map_or_else(|error| !is_missing(&error), |it| it.is_dir()))
        .map(|(check, directory, name)| {
            let file = directory.join(name);
            let found = hooks::look(&file, check == "hook-codex", around);
            (check, file, found)
        })
        .collect(),
        mac,
    }
}

/// `said` is what the open apps say, `None` if that cannot be read from here.
fn mac(around: &Around, said: Option<Vec<AppCondition>>, state: &Path) -> Mac {
    let is_readable = said.is_some();
    let said = said.unwrap_or_default();
    let are_several = said.len() > 1;
    let (running, open) = match said.into_iter().next() {
        Some(condition) => {
            let program = condition.executable.as_ref().map(PathBuf::from);
            let open = match condition::is_replaced(&condition) {
                Some(true) => Open::Replaced,
                _ => Open::Says {
                    condition: Box::new(condition),
                    are_several,
                },
            };
            (program, open)
        }
        None if !is_readable => (None, Open::Hidden),
        None => match running() {
            Running { programs, .. } if !programs.is_empty() => {
                // Beside the one a person uses, one may be open that is being worked on.
                let is_installed = |program: &&PathBuf| place(&bundle(program), around) == Place::Good;
                let program = programs.iter().find(is_installed).unwrap_or(&programs[0]);
                (Some(program.clone()), Open::Silent)
            }
            Running { is_gone: true, .. } => (None, Open::Replaced),
            Running { sees_all: false, .. } => (None, Open::Hidden),
            _ => (None, Open::Closed),
        },
    };
    let app = running
        .map(|program| bundle(&program))
        // Once moved, it is no longer there to compare anything with.
        .filter(|app| !fs::metadata(app).is_err_and(|error| is_missing(&error)))
        .or_else(|| around.enclosing.clone())
        .or_else(|| {
            [&around.applications, &around.own_applications()]
                .map(|folder| folder.join("Yonda.app"))
                .into_iter()
                .find(|app| app.is_dir())
        })
        .map(|app| real(&app));
    let place = app.as_deref().map_or(Place::Elsewhere, |app| place(app, around));
    // What macOS wants of the place matters only to an app that is not in a good one, and
    // has not been let notify already.
    let is_asked = matches!(&open, Open::Says { condition, .. }
        if matches!(condition.notices, Some(Notices::NotAsked | Notices::Allowed)));
    let needs_place = match &app {
        Some(app) if place != Place::Good && is_asked => needs_place(app),
        _ => Some(false),
    };
    let socket = state.join("host.sock");
    // It is only tried where the app is not the one that would answer.
    let is_of_another = match &open {
        Open::Says { condition, .. } => condition.sharing == Some(Sharing::Off),
        _ => app.is_none(),
    };
    Mac {
        app,
        open,
        place,
        needs_place,
        has_socket: fs::symlink_metadata(&socket).is_ok() && (!is_of_another || may_answer(&socket)),
        over_ssh: system_ssh::PLACES
            .iter()
            .map(|place| match place.strip_prefix("$HOME/") {
                Some(rest) => around.home.join(rest),
                None => PathBuf::from(place),
            })
            .find(|place| is_program(place)),
        microphone: microphone::status_in(&around.microphones, around.offers_microphone),
    }
}

/// Whether somebody may be listening at `socket`: a program that was killed leaves it behind.
/// Asked as [`crate::attach`] asks before it listens there itself.
fn may_answer(socket: &Path) -> bool {
    match UnixStream::connect(socket) {
        Ok(_) => true,
        Err(error) if matches!(error.raw_os_error(), Some(libc::ECONNREFUSED | libc::ENOTSOCK)) => false,
        Err(error) => !is_missing(&error),
    }
}

/// Whether nothing is there, and not only out of sight.
fn is_missing(error: &io::Error) -> bool {
    matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory)
}

/// The app a program is in, or the program itself if it is in none.
fn bundle(program: &Path) -> PathBuf {
    crate::app::bundle_of(program).unwrap_or_else(|| program.to_path_buf())
}

fn place(app: &Path, around: &Around) -> Place {
    let folders = [&around.applications, &around.own_applications()].map(|folder| real(folder));
    if folders.iter().any(|folder| app.parent() == Some(folder)) {
        Place::Good
    } else if folders.iter().any(|folder| app.starts_with(folder)) {
        Place::Deeper
    } else {
        Place::Elsewhere
    }
}

fn on_path(around: &Around, app: Option<&Path>) -> OnPath {
    let Some(program) = first_on_path(&around.path) else {
        let link = around.home.join(".local/bin/yonda");
        let leads_nowhere = fs::symlink_metadata(&link).is_ok()
            && fs::metadata(&link).is_err_and(|error| error.kind() == ErrorKind::NotFound);
        return if leads_nowhere {
            OnPath::Dangling(link)
        } else {
            OnPath::Nowhere
        };
    };
    let program = real(&program);
    match app.map(Path::to_path_buf) {
        None => OnPath::Alone { program },
        Some(app) if is_same(&program, &app.join("Contents/Helpers/yonda")) => OnPath::Bundled { app },
        Some(app) => OnPath::OtherCopy { program, app },
    }
}

/// Every build so far says it is the same version, so only the files can tell.
fn is_same(one: &Path, other: &Path) -> bool {
    let length = |path: &Path| fs::metadata(path).ok().map(|file| file.len());
    one == real(other)
        || length(one).is_some_and(|here| length(other) == Some(here))
            && fs::read(one).is_ok_and(|here| fs::read(other).is_ok_and(|there| here == there))
}

pub fn first_on_path(path: &OsString) -> Option<PathBuf> {
    std::env::split_paths(path)
        .map(|directory| directory.join("yonda"))
        .find(|program| is_program(program))
}

pub fn is_program(path: &Path) -> bool {
    path.is_file() && may(path, libc::X_OK)
}

/// Whether `directory` can be written in, or made.
fn can_be_made(directory: &Path) -> bool {
    // `YONDA_HOME` may be relative, and then begins at a directory it does not name.
    let Ok(directory) = std::path::absolute(directory) else {
        return false;
    };
    let there = directory.ancestors().find(|path| fs::symlink_metadata(path).is_ok());
    there.is_some_and(|there| there.is_dir() && may(there, libc::W_OK | libc::X_OK))
}

fn may(path: &Path, what: libc::c_int) -> bool {
    std::ffi::CString::new(path.as_os_str().as_bytes())
        // SAFETY: the path is NUL-terminated and outlives the call, which only asks.
        .is_ok_and(|path| unsafe { libc::access(path.as_ptr(), what) } == 0)
}

fn real(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

/// From macOS 27 on, an app signed by nobody in particular may notify only if it is in an
/// Applications folder itself.
fn needs_place(app: &Path) -> Option<bool> {
    const FIRST: u32 = 27;
    if system::macos_version()? < FIRST {
        return Some(false);
    }
    let mut codesign = Command::new("/usr/bin/codesign");
    codesign.arg("-dv").arg(app);
    match limited::run(&codesign, Duration::from_secs(3)) {
        Ran::Ended { status: 0, errors, .. } => Some(String::from_utf8_lossy(&errors).contains("Signature=adhoc")),
        _ => None,
    }
}

/// The app among this user's processes.
#[derive(Default)]
struct Running {
    programs: Vec<PathBuf>,
    /// One runs whose file is no longer there.
    is_gone: bool,
    /// Whether every process could be looked at. In a sandbox there may seem to be none.
    sees_all: bool,
}

#[cfg(not(target_os = "macos"))]
fn running() -> Running {
    Running::default()
}

#[cfg(target_os = "macos")]
fn running() -> Running {
    use crate::processes_macos::{Executable, all_pids, executable, is_own, process_name};

    let pids = all_pids();
    let mut found = Running {
        sees_all: !pids.is_empty(),
        ..Running::default()
    };
    for pid in pids {
        match executable(pid) {
            Executable::At(program) => {
                if program.ends_with("Contents/MacOS/Yonda") && is_own(pid) {
                    found.programs.push(program);
                }
            }
            Executable::Gone => found.is_gone |= process_name(pid) == "Yonda" && is_own(pid),
            Executable::Refused => found.sees_all = false,
        }
    }
    found
}

#[cfg(test)]
pub(super) mod tests {
    use std::os::unix::fs::{PermissionsExt, symlink};

    use yonda_protocol::call::encode;

    use super::*;

    pub struct Scratch(PathBuf);

    impl Scratch {
        pub fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("yonda-doctor-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(path.join("home")).unwrap();
            Scratch(real(&path))
        }

        pub fn path(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }

        pub fn program(&self, name: &str) -> PathBuf {
            let path = self.path(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, name).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
            path
        }

        pub fn around(&self) -> Around {
            let home = self.path("home");
            Around {
                path: self.path("bin").into(),
                state: home.join(".yonda"),
                usual_state: home.join(".yonda"),
                claude: home.join(".claude"),
                codex: home.join(".codex"),
                applications: self.path("Applications"),
                microphones: self.path("HAL"),
                offers_microphone: || false,
                enclosing: None,
                is_over_ssh: false,
                home,
            }
        }

        fn says(&self, state: &Path, condition: &AppCondition) {
            let running = state.join("running");
            fs::create_dir_all(&running).unwrap();
            fs::write(running.join(format!("{}.json", condition.pid)), encode(condition)).unwrap();
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn open_now() -> AppCondition {
        let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_secs();
        AppCondition {
            pid: std::process::id(),
            opened_at: now,
            said_at: now,
            ..AppCondition::default()
        }
    }

    #[test]
    fn the_command_is_compared_with_the_app_by_its_file() {
        let scratch = Scratch::new("command");
        let around = scratch.around();
        let app = scratch.path("Applications/Yonda.app");
        assert!(matches!(on_path(&around, Some(&app)), OnPath::Nowhere));

        let link = scratch.path("home/.local/bin/yonda");
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        symlink(scratch.path("gone"), &link).unwrap();
        assert!(matches!(on_path(&around, Some(&app)), OnPath::Dangling(at) if at == link));

        let helper = scratch.program("Applications/Yonda.app/Contents/Helpers/yonda");
        fs::create_dir_all(scratch.path("bin")).unwrap();
        symlink(&helper, scratch.path("bin/yonda")).unwrap();
        assert!(matches!(on_path(&around, Some(&app)), OnPath::Bundled { .. }), "a link");
        fs::remove_file(scratch.path("bin/yonda")).unwrap();
        fs::copy(&helper, scratch.path("bin/yonda")).unwrap();
        assert!(matches!(on_path(&around, Some(&app)), OnPath::Bundled { .. }), "a copy");
        let other = scratch.program("bin/yonda");
        assert!(matches!(on_path(&around, Some(&app)), OnPath::OtherCopy { program, .. } if program == other));
        assert!(matches!(on_path(&around, None), OnPath::Alone { program } if program == other));
    }

    #[test]
    fn a_link_in_an_applications_folder_is_not_the_app() {
        let scratch = Scratch::new("place");
        let around = scratch.around();
        let app = scratch.path("home/Applications/Yonda.app");
        for (bundle, expected) in [
            ("home/share/Yonda.app", Place::Elsewhere),
            ("home/Applications/Tools/Yonda.app", Place::Deeper),
        ] {
            let bundle = scratch.path(bundle);
            fs::create_dir_all(&bundle).unwrap();
            fs::create_dir_all(app.parent().unwrap()).unwrap();
            let _ = fs::remove_file(&app);
            symlink(&bundle, &app).unwrap();
            let found = mac(&around, Some(vec![open_now()]), &around.state);
            assert_eq!((found.app.as_deref(), found.place), (Some(&*bundle), expected));
        }
        fs::remove_file(&app).unwrap();
        fs::create_dir(&app).unwrap();
        assert_eq!(mac(&around, Some(vec![open_now()]), &around.state).place, Place::Good);
    }

    #[test]
    fn an_app_that_was_moved_is_not_looked_for_where_it_was() {
        let scratch = Scratch::new("moved");
        let around = scratch.around();
        let app = scratch.path("Applications/Yonda.app");
        fs::create_dir_all(&app).unwrap();
        let open = |bundle: &str| {
            let executable = scratch.path(bundle).join("Contents/MacOS/Yonda");
            AppCondition {
                executable: Some(executable.to_string_lossy().into_owned()),
                device: Some(1),
                file: Some(1),
                ..open_now()
            }
        };
        let found = mac(&around, Some(vec![open("Downloads/Yonda.app")]), &around.state);
        assert!(matches!(found.open, Open::Replaced));
        assert_eq!(found.app.as_ref(), Some(&app));
        fs::create_dir_all(scratch.path("Downloads/Yonda.app")).unwrap();
        let found = mac(&around, Some(vec![open("Downloads/Yonda.app")]), &around.state);
        assert_eq!(found.app, Some(scratch.path("Downloads/Yonda.app")));
    }

    #[test]
    fn a_socket_nobody_listens_on_is_not_another_program() {
        let scratch = Scratch::new("socket");
        let around = scratch.around();
        // The path of a socket has to be short.
        let state = PathBuf::from(format!("/tmp/yonda-doctor-{}", std::process::id()));
        fs::create_dir_all(&state).unwrap();
        let has_socket = |sharing| {
            let said = AppCondition {
                sharing: Some(sharing),
                ..open_now()
            };
            mac(&around, Some(vec![said]), &state).has_socket
        };
        assert!(!has_socket(Sharing::Off));
        let listener = std::os::unix::net::UnixListener::bind(state.join("host.sock")).unwrap();
        let while_heard = has_socket(Sharing::Off);
        drop(listener);
        let left = (has_socket(Sharing::Off), has_socket(Sharing::On));
        fs::remove_dir_all(&state).unwrap();
        assert!(while_heard);
        assert_eq!(left, (false, true), "what the open app says it shares is not tried");
    }

    #[test]
    fn an_agent_kept_from_this_process_is_not_left_out() {
        let scratch = Scratch::new("kept");
        let mut around = scratch.around();
        assert!(look(&around).hooks.is_empty());
        let closed = scratch.path("closed");
        around.claude = closed.join(".claude");
        fs::create_dir_all(&around.claude).unwrap();
        fs::write(around.claude.join("settings.json"), "{}").unwrap();
        fs::set_permissions(&closed, fs::Permissions::from_mode(0o000)).unwrap();
        let found = look(&around).hooks;
        fs::set_permissions(&closed, fs::Permissions::from_mode(0o700)).unwrap();
        // SAFETY: takes nothing and returns a number.
        if unsafe { libc::geteuid() } != 0 {
            assert!(matches!(&found[..], [(_, _, Hooked::Unreadable)]), "{found:?}");
        }
    }

    #[test]
    fn calls_saved_where_the_open_app_does_not_look_are_noticed() {
        let scratch = Scratch::new("elsewhere");
        let mut around = scratch.around();
        assert!(matches!(look(&around).calls, Saving::Can));
        around.state = scratch.path("other");
        assert!(matches!(look(&around).calls, Saving::Can), "no app says otherwise");
        scratch.says(&around.usual_state, &open_now());
        assert!(matches!(look(&around).calls, Saving::Elsewhere { .. }));
        scratch.says(&around.state, &open_now());
        assert!(matches!(look(&around).calls, Saving::Can));
    }

    #[test]
    fn a_directory_that_cannot_be_written_to_is_noticed_and_nothing_is_made() {
        let scratch = Scratch::new("saving");
        let around = scratch.around();
        assert!(can_be_made(&around.state.join("calls")));
        assert!(!around.state.exists());
        assert!(
            can_be_made(Path::new("not-made-yet/calls")),
            "from the directory of this test"
        );
        fs::write(&around.state, "").unwrap();
        assert!(!can_be_made(&around.state.join("calls")), "a file is in the way");
        // Whoever may do anything may write there too.
        // SAFETY: takes nothing and returns a number.
        if unsafe { libc::geteuid() } != 0 {
            assert!(!can_be_made(Path::new("/usr/yonda/calls")));
        }
    }

    #[test]
    fn looking_leaves_everything_as_it_was() {
        let scratch = Scratch::new("untouched");
        let around = scratch.around();
        fs::create_dir_all(&around.claude).unwrap();
        fs::create_dir_all(&around.codex).unwrap();
        let file = around.claude.join("settings.json");
        fs::write(&file, r#"{"hooks":{}}"#).unwrap();
        let before = fs::metadata(&file).unwrap().modified().unwrap();
        assert_eq!(look(&around).hooks.len(), 2);
        assert_eq!(fs::read_to_string(&file).unwrap(), r#"{"hooks":{}}"#);
        assert_eq!(fs::metadata(&file).unwrap().modified().unwrap(), before);
        let mut names: Vec<_> = fs::read_dir(&around.home)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        names.sort();
        assert_eq!(names, [".claude", ".codex"]);
        assert_eq!(fs::read_dir(&around.codex).unwrap().count(), 0);
    }
}
