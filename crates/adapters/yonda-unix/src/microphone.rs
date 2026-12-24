//! A microphone for the other programs on this Mac, by way of a plug-in for macOS's audio
//! service (`platforms/darwin/Drivers/YondaMicrophone`): putting it in, taking it out, and
//! telling whether it is there. A trial. Whether macOS loads it is only known once it was tried.
//!
//! The plug-in belongs in a folder of the system, so this runs as root, for as long as the
//! command takes and never by itself. As root it writes in that folder and nowhere else: a
//! file of root's among the person's own would keep the app from working.

use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use crate::app;
use crate::limited::{self, Ran};

/// What macOS and the app know the microphone by.
#[cfg(target_os = "macos")]
const UID: &std::ffi::CStr = c"yonda.microphone";
const IDENTIFIER: &str = "io.github.kinomotomio.yonda.microphone";
const BUNDLE: &str = "YondaMicrophone.driver";
/// While it is not yet, or no longer, what macOS is to load. It loads what ends in `.driver`.
const ASIDE: &str = ".yonda-microphone.";
pub(crate) const FOLDER: &str = "/Library/Audio/Plug-Ins/HAL";

/// How long macOS's audio service may take to start again, and then to show the microphone.
const RESTART: Duration = Duration::from_secs(5);
const APPEAR: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    NotInstalled,
    Installed {
        version: String,
        /// Whether macOS offers it to programs.
        is_seen: bool,
    },
}

/// What came of an installation that nothing was wrong with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Installed {
    /// This version was there and macOS shows it. Nothing was touched.
    Already(String),
    Now(String),
    /// It is in its place, and the audio service that would load it did not start again.
    AfterRestart(String),
    /// macOS had its chance and does not show it. It was taken out again, and the version that
    /// macOS did show before is back in its place, if there was one.
    NotLoaded {
        back: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Removed {
    NotInstalled,
    Now,
    /// It is gone, and is heard of until the Mac is started again.
    AfterRestart,
}

#[derive(Debug)]
pub enum Refused {
    /// This program did not come in an app that has the plug-in.
    NoApp,
    /// macOS marked it as fetched from elsewhere, and nobody has vouched for it.
    Quarantined(PathBuf),
    /// Its signature does not hold, or it is not the plug-in.
    Unsigned,
    /// Something else goes by that name.
    NotOurs(PathBuf),
    File(PathBuf, io::Error),
}

/// What the work is done with, so that a test can do it in a folder of its own and with no
/// audio service at all.
trait System {
    fn run(&self, command: &Command) -> Ran;
    /// The process of the audio service.
    fn audio(&self) -> Option<i32>;
    fn is_seen(&self) -> bool;
    /// Asks until it is so, or `limit` is over.
    fn within(&self, limit: Duration, so: &dyn Fn() -> bool) -> bool;
}

struct Mac;

impl System for Mac {
    fn run(&self, command: &Command) -> Ran {
        limited::run(command, Duration::from_secs(20))
    }

    fn audio(&self) -> Option<i32> {
        #[cfg(target_os = "macos")]
        {
            use crate::processes_macos::{all_pids, process_name};
            all_pids().into_iter().find(|&pid| process_name(pid) == "coreaudiod")
        }
        #[cfg(not(target_os = "macos"))]
        {
            None
        }
    }

    /// Another process asks, by the same command: one that has talked to the audio service
    /// before it was started again may go by what it heard then.
    fn is_seen(&self) -> bool {
        let Ok(program) = std::env::current_exe() else {
            return false;
        };
        let mut status = Command::new(program);
        status.args(["microphone", "status"]);
        matches!(
            limited::run(&status, Duration::from_secs(5)),
            Ran::Ended { status: 0, .. }
        )
    }

    fn within(&self, limit: Duration, so: &dyn Fn() -> bool) -> bool {
        let until = Instant::now() + limit;
        loop {
            if so() {
                return true;
            }
            if Instant::now() >= until {
                return false;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    }
}

/// Whether this system could have it at all.
pub fn is_possible() -> bool {
    cfg!(target_os = "macos")
}

pub fn is_root() -> bool {
    // SAFETY: takes nothing and returns a number.
    unsafe { libc::geteuid() == 0 }
}

/// This program as it has to be called with `sudo`, whose PATH may be another one.
pub fn program() -> String {
    let program = std::env::current_exe().and_then(|program| program.canonicalize());
    program.map_or_else(
        |_| "yonda".to_string(),
        |program| program.to_string_lossy().into_owned(),
    )
}

pub fn status() -> Status {
    status_in(Path::new(FOLDER), is_offered)
}

/// Whether there is something to install, as far as that can be told without being root.
pub fn may_be_installed() -> Result<(), Refused> {
    let bundle = bundled()?;
    version(&bundle).ok_or(Refused::NoApp)?;
    quarantined(&bundle).map_or(Ok(()), |marked| Err(Refused::Quarantined(marked)))
}

/// Where this program's app has it.
fn bundled() -> Result<PathBuf, Refused> {
    let app = app::enclosing_app().ok_or(Refused::NoApp)?;
    Ok(app.join("Contents/Resources").join(BUNDLE))
}

/// Puts the microphone of the app this program came in where macOS loads it from. Says
/// `before_silence` once nothing is in the way: all sound on this Mac stops for a moment then.
pub fn install(before_silence: impl FnOnce()) -> Result<Installed, Refused> {
    install_with(&Mac, &bundled()?, Path::new(FOLDER), before_silence)
}

/// Takes it out, and nothing else that may go by its name.
pub fn remove(before_silence: impl FnOnce()) -> Result<Removed, Refused> {
    remove_with(&Mac, Path::new(FOLDER), before_silence)
}

pub(crate) fn status_in(folder: &Path, is_offered: impl FnOnce() -> bool) -> Status {
    match version(&folder.join(BUNDLE)) {
        Some(version) => Status::Installed {
            version,
            is_seen: is_offered(),
        },
        None => Status::NotInstalled,
    }
}

fn install_with(
    system: &dyn System,
    bundle: &Path,
    folder: &Path,
    before_silence: impl FnOnce(),
) -> Result<Installed, Refused> {
    let version = version(bundle).ok_or(Refused::NoApp)?;
    let place = folder.join(BUNDLE);
    // One that macOS does not show is put in anew, which tells whether macOS loads it.
    let worked = there(&place)?.filter(|_| system.is_seen());
    if worked.as_ref() == Some(&version) {
        return Ok(Installed::Already(version));
    }
    if let Some(marked) = quarantined(bundle) {
        return Err(Refused::Quarantined(marked));
    }

    fs::create_dir_all(folder).map_err(at(folder))?;
    clear(folder)?;
    let [new, old] = aside(folder);
    let made = copy(bundle, &new).and_then(|()| {
        // What is checked is what will be loaded: by now only root can change it.
        belongs_to_root(system, &new)?;
        is_signed(system, &new).then_some(()).ok_or(Refused::Unsigned)
    });
    if let Err(problem) = made {
        let _ = fs::remove_dir_all(&new);
        return Err(problem);
    }

    before_silence();
    // Never written over: macOS ends a program whose file changes while it is loaded.
    let had_one = fs::symlink_metadata(&place).is_ok();
    if had_one {
        fs::rename(&place, &old).map_err(at(&place))?;
    }
    if let Err(problem) = fs::rename(&new, &place) {
        if had_one {
            let _ = fs::rename(&old, &place);
        }
        let _ = fs::remove_dir_all(&new);
        return Err(Refused::File(place, problem));
    }

    if !restart(system) {
        clear(folder)?;
        return Ok(Installed::AfterRestart(version));
    }
    if system.within(APPEAR, &|| system.is_seen()) {
        clear(folder)?;
        return Ok(Installed::Now(version));
    }
    if worked.is_some() {
        fs::rename(&place, &new).map_err(at(&place))?;
        fs::rename(&old, &place).map_err(at(&place))?;
        clear(folder)?;
    } else {
        take_out(folder)?;
    }
    restart(system);
    Ok(Installed::NotLoaded { back: worked })
}

fn remove_with(system: &dyn System, folder: &Path, before_silence: impl FnOnce()) -> Result<Removed, Refused> {
    // What was broken off may have left it under another name, and the audio service with it.
    if there(&folder.join(BUNDLE))?.is_none() && !aside(folder).iter().any(|path| fs::symlink_metadata(path).is_ok()) {
        return Ok(Removed::NotInstalled);
    }
    before_silence();
    take_out(folder)?;
    Ok(if restart(system) {
        Removed::Now
    } else {
        Removed::AfterRestart
    })
}

/// The version of our own that is at `place`. An error if something else is.
fn there(place: &Path) -> Result<Option<String>, Refused> {
    match (fs::symlink_metadata(place), version(place)) {
        (Err(_), _) => Ok(None),
        (Ok(it), Some(version)) if it.is_dir() => Ok(Some(version)),
        _ => Err(Refused::NotOurs(place.to_path_buf())),
    }
}

/// In one step, so that macOS never finds half of it.
fn take_out(folder: &Path) -> Result<(), Refused> {
    clear(folder)?;
    let place = folder.join(BUNDLE);
    let [_, old] = aside(folder);
    match fs::rename(&place, old) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(Refused::File(place, error)),
        _ => clear(folder),
    }
}

/// Where the new one is until it is put in place, and the old one once it is out of it.
fn aside(folder: &Path) -> [PathBuf; 2] {
    ["new", "old"].map(|name| folder.join(format!("{ASIDE}{name}")))
}

/// What an installation that was broken off has left as well.
fn clear(folder: &Path) -> Result<(), Refused> {
    for path in aside(folder) {
        match fs::remove_dir_all(&path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(Refused::File(path, error)),
            _ => {}
        }
    }
    Ok(())
}

/// Ends the audio service, which macOS then starts again. `false` if the same one still runs.
/// (`launchctl kickstart -k`, which was made for this, is refused for it since macOS 14.4.)
fn restart(system: &dyn System) -> bool {
    let before = system.audio();
    let mut killall = Command::new("/usr/bin/killall");
    system.run(killall.arg("coreaudiod"));
    system.within(RESTART, &|| system.audio().is_some_and(|now| Some(now) != before))
}

fn at(path: &Path) -> impl FnOnce(io::Error) -> Refused {
    let path = path.to_path_buf();
    move |error| Refused::File(path, error)
}

/// Files and folders with what is in them, and nothing of what the system keeps beside them.
/// A link has no place in it, and could lead out.
fn copy(from: &Path, to: &Path) -> Result<(), Refused> {
    let kind = fs::symlink_metadata(from).map_err(at(from))?;
    let mode = if kind.is_dir() {
        fs::create_dir(to).map_err(at(to))?;
        for entry in fs::read_dir(from).map_err(at(from))? {
            let entry = entry.map_err(at(from))?;
            copy(&entry.path(), &to.join(entry.file_name()))?;
        }
        0o755
    } else if kind.is_file() {
        fs::write(to, fs::read(from).map_err(at(from))?).map_err(at(to))?;
        if kind.permissions().mode() & 0o111 == 0 {
            0o644
        } else {
            0o755
        }
    } else {
        return Err(Refused::Unsigned);
    };
    fs::set_permissions(to, fs::Permissions::from_mode(mode)).map_err(at(to))
}

fn belongs_to_root(system: &dyn System, bundle: &Path) -> Result<(), Refused> {
    let mut chown = Command::new("/usr/sbin/chown");
    match system.run(chown.args(["-R", "root:wheel"]).arg(bundle)) {
        Ran::Ended { status: 0, .. } => Ok(()),
        _ => Err(Refused::File(
            bundle.to_path_buf(),
            io::Error::other("it could not be given to root"),
        )),
    }
}

fn is_signed(system: &dyn System, bundle: &Path) -> bool {
    let codesign = |words: &[&str]| {
        let mut command = Command::new("/usr/bin/codesign");
        match system.run(command.args(words).arg(bundle)) {
            // It says what it finds where others say what went wrong.
            Ran::Ended { status: 0, errors, .. } => Some(String::from_utf8_lossy(&errors).into_owned()),
            _ => None,
        }
    };
    codesign(&["--verify", "--strict"]).is_some()
        && codesign(&["-dv"]).is_some_and(|said| {
            said.lines()
                .any(|line| line.strip_prefix("Identifier=") == Some(IDENTIFIER))
        })
}

/// The version of the plug-in at `bundle`, if it is ours.
fn version(bundle: &Path) -> Option<String> {
    let said = fs::read_to_string(bundle.join("Contents/Info.plist")).ok()?;
    let value = |key: &str| {
        let after = said.split_once(&format!("<key>{key}</key>"))?.1.trim_start();
        let text = after.strip_prefix("<string>")?.split_once("</string>")?.0;
        Some(text.to_string())
    };
    (value("CFBundleIdentifier")? == IDENTIFIER).then(|| value("CFBundleShortVersionString"))?
}

/// The first of its files that macOS has marked as fetched from elsewhere.
fn quarantined(path: &Path) -> Option<PathBuf> {
    if is_marked(path) {
        return Some(path.to_path_buf());
    }
    let entries = fs::symlink_metadata(path)
        .is_ok_and(|it| it.is_dir())
        .then(|| fs::read_dir(path).ok())??;
    entries.flatten().find_map(|entry| quarantined(&entry.path()))
}

#[cfg(target_os = "macos")]
fn is_marked(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;

    let Ok(path) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    let name = c"com.apple.quarantine";
    // SAFETY: both texts are NUL-terminated and outlive the call, which only asks for a size.
    let size = unsafe {
        libc::getxattr(
            path.as_ptr(),
            name.as_ptr(),
            std::ptr::null_mut(),
            0,
            0,
            libc::XATTR_NOFOLLOW,
        )
    };
    size >= 0
}

#[cfg(not(target_os = "macos"))]
fn is_marked(_: &Path) -> bool {
    false
}

/// Whether macOS offers the microphone to programs. It only asks for a name: nothing is
/// opened, and nobody is asked for permission.
#[cfg(target_os = "macos")]
pub(crate) fn is_offered() -> bool {
    use std::ffi::{c_char, c_void};

    type Reference = *const c_void;

    #[repr(C)]
    struct Address {
        selector: u32,
        scope: u32,
        element: u32,
    }

    #[link(name = "CoreAudio", kind = "framework")]
    unsafe extern "C" {
        fn AudioObjectGetPropertyData(
            object: u32,
            address: *const Address,
            qualifier_size: u32,
            qualifier: *const c_void,
            size: *mut u32,
            data: *mut c_void,
        ) -> i32;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFStringCreateWithCString(allocator: Reference, text: *const c_char, encoding: u32) -> Reference;
        fn CFRelease(value: Reference);
    }

    const UTF8: u32 = 0x0800_0100;
    const SYSTEM: u32 = 1;
    // <CoreAudio/AudioHardware.h>: kAudioHardwarePropertyTranslateUIDToDevice, for the whole
    // of the system.
    let address = Address {
        selector: u32::from_be_bytes(*b"uidd"),
        scope: u32::from_be_bytes(*b"glob"),
        element: 0,
    };
    let mut device = 0u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: the name is released after its last use. The sizes are those of what is pointed
    // to, all of which outlives the call.
    let status = unsafe {
        let name = CFStringCreateWithCString(std::ptr::null(), UID.as_ptr(), UTF8);
        if name.is_null() {
            return false;
        }
        let status = AudioObjectGetPropertyData(
            SYSTEM,
            &address,
            size_of::<Reference>() as u32,
            (&raw const name).cast(),
            &mut size,
            (&raw mut device).cast(),
        );
        CFRelease(name);
        status
    };
    status == 0 && device != 0
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn is_offered() -> bool {
    false
}

#[cfg(test)]
pub(crate) mod tests {
    use std::cell::{Cell, RefCell};

    use super::*;

    /// Folders of its own, and a Mac that does as it is told and remembers it.
    struct Bench {
        path: PathBuf,
        ran: RefCell<Vec<String>>,
        audio: Cell<Option<i32>>,
        restarts: bool,
        /// Which versions an audio service loads that finds them when it starts.
        loads: fn(&str) -> bool,
        shown: Cell<bool>,
        signature: (i32, &'static str),
    }

    impl System for Bench {
        fn run(&self, command: &Command) -> Ran {
            let words = std::iter::once(command.get_program()).chain(command.get_args());
            let words: Vec<_> = words.map(|word| word.to_string_lossy().into_owned()).collect();
            let line = words.join(" ").replace(&*self.path.to_string_lossy(), "");
            let is_there = words
                .last()
                .is_some_and(|path| Path::new(path).join("Contents").is_dir());
            self.ran.borrow_mut().push(line.clone());
            let (status, errors) = match line.as_str() {
                line if line.starts_with("/usr/bin/codesign --verify") => (self.signature.0, String::new()),
                line if line.starts_with("/usr/bin/codesign -dv") => {
                    (0, format!("Executable=x\nIdentifier={}\nFormat=y\n", self.signature.1))
                }
                "/usr/bin/killall coreaudiod" => {
                    if self.restarts {
                        self.audio.set(self.audio.get().map(|pid| pid + 1));
                        self.shown
                            .set(version(&self.place()).is_some_and(|it| (self.loads)(&it)));
                    }
                    (0, String::new())
                }
                line => {
                    assert!(line.starts_with("/usr/sbin/chown -R root:wheel "), "{line}");
                    (0, String::new())
                }
            };
            assert!(is_there || line.contains("killall"), "{line}");
            Ran::Ended {
                status,
                output: Vec::new(),
                errors: errors.into_bytes(),
            }
        }

        fn audio(&self) -> Option<i32> {
            self.audio.get()
        }

        fn is_seen(&self) -> bool {
            self.shown.get()
        }

        fn within(&self, _: Duration, so: &dyn Fn() -> bool) -> bool {
            so()
        }
    }

    impl Drop for Bench {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    pub fn write_bundle(bundle: &Path, identifier: &str, version: &str) {
        fs::create_dir_all(bundle.join("Contents/MacOS")).unwrap();
        fs::write(
            bundle.join("Contents/Info.plist"),
            format!(
                "<plist><dict>\n  <key>CFBundleIdentifier</key><string>{identifier}</string>\n  \
                 <key>CFBundleShortVersionString</key>\n  <string>{version}</string>\n</dict></plist>"
            ),
        )
        .unwrap();
        let program = bundle.join("Contents/MacOS/YondaMicrophone");
        fs::write(&program, version).unwrap();
        // As careless as a build may be.
        fs::set_permissions(&program, fs::Permissions::from_mode(0o777)).unwrap();
    }

    impl Bench {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("yonda-microphone-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            let bench = Bench {
                path,
                ran: RefCell::default(),
                audio: Cell::new(Some(100)),
                restarts: true,
                loads: |_| true,
                shown: Cell::new(false),
                signature: (0, IDENTIFIER),
            };
            write_bundle(&bench.source(), IDENTIFIER, "1.0");
            bench
        }

        fn source(&self) -> PathBuf {
            self.path.join("app").join(BUNDLE)
        }

        fn place(&self) -> PathBuf {
            self.path.join("HAL").join(BUNDLE)
        }

        /// What came of it, and whether the person was told of the silence first.
        fn install(&self) -> (Result<Installed, Refused>, bool) {
            let (told, before) = (Cell::new(false), self.restarts());
            let done = install_with(self, &self.source(), &self.path.join("HAL"), || {
                assert_eq!(self.restarts(), before);
                told.set(true);
            });
            (done, told.get())
        }

        fn remove(&self) -> Result<Removed, Refused> {
            remove_with(self, &self.path.join("HAL"), || {})
        }

        /// Everything in the folder macOS loads from.
        fn left(&self) -> Vec<String> {
            let entries = fs::read_dir(self.path.join("HAL")).into_iter().flatten().flatten();
            let mut names: Vec<_> = entries
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            names
        }

        fn restarts(&self) -> usize {
            let ran = self.ran.borrow();
            ran.iter().filter(|line| line.contains("killall")).count()
        }
    }

    #[test]
    fn the_copy_is_given_to_root_and_checked_before_it_is_put_in_place() {
        let bench = Bench::new("install");
        let (done, told) = bench.install();
        assert_eq!(done.unwrap(), Installed::Now("1.0".into()));
        assert!(told);
        assert_eq!(
            *bench.ran.borrow(),
            [
                "/usr/sbin/chown -R root:wheel /HAL/.yonda-microphone.new",
                "/usr/bin/codesign --verify --strict /HAL/.yonda-microphone.new",
                "/usr/bin/codesign -dv /HAL/.yonda-microphone.new",
                "/usr/bin/killall coreaudiod",
            ]
        );
        assert_eq!(bench.left(), [BUNDLE]);
        let mode = |path: &str| fs::metadata(bench.place().join(path)).unwrap().permissions().mode() & 0o777;
        assert_eq!(
            [
                mode(""),
                mode("Contents/Info.plist"),
                mode("Contents/MacOS/YondaMicrophone")
            ],
            [0o755, 0o644, 0o755]
        );
        let status = status_in(&bench.path.join("HAL"), || true);
        assert_eq!(
            status,
            Status::Installed {
                version: "1.0".into(),
                is_seen: true
            }
        );
    }

    #[test]
    fn the_same_version_is_left_alone_and_another_takes_its_place() {
        let bench = Bench::new("upgrade");
        bench.install().0.unwrap();
        bench.ran.borrow_mut().clear();
        let (done, told) = bench.install();
        assert_eq!((done.unwrap(), told), (Installed::Already("1.0".into()), false));
        assert!(bench.ran.borrow().is_empty());

        write_bundle(&bench.source(), IDENTIFIER, "1.1");
        // Something an earlier attempt left half way.
        fs::create_dir_all(bench.path.join("HAL/.yonda-microphone.new/Contents")).unwrap();
        assert_eq!(bench.install().0.unwrap(), Installed::Now("1.1".into()));
        let program = fs::read_to_string(bench.place().join("Contents/MacOS/YondaMicrophone"));
        assert_eq!(program.unwrap(), "1.1");
        assert_eq!(bench.left(), [BUNDLE]);
    }

    #[test]
    fn what_a_broken_off_attempt_has_left_is_removed_as_well() {
        let bench = Bench::new("remains");
        for names in [&["new"][..], &["old"], &["new", "old"]] {
            for name in names {
                write_bundle(&bench.path.join(format!("HAL/{ASIDE}{name}")), IDENTIFIER, "1.0");
            }
            let before = bench.restarts();
            assert_eq!(bench.remove().unwrap(), Removed::Now);
            assert!(bench.left().is_empty());
            // It may still be loaded.
            assert_eq!(bench.restarts(), before + 1);
        }
        assert_eq!(bench.remove().unwrap(), Removed::NotInstalled);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn what_was_fetched_from_elsewhere_is_refused() {
        let bench = Bench::new("quarantine");
        let program = bench.source().join("Contents/MacOS/YondaMicrophone");
        let marked = Command::new("/usr/bin/xattr")
            .args(["-w", "com.apple.quarantine", "0081;0;Browser;"])
            .arg(&program)
            .status();
        assert!(marked.unwrap().success());
        let (done, told) = bench.install();
        assert!(matches!(done, Err(Refused::Quarantined(path)) if path == program));
        assert!(!told && bench.ran.borrow().is_empty() && bench.left().is_empty());
    }

    #[test]
    fn a_bad_signature_changes_nothing() {
        for signature in [(1, IDENTIFIER), (0, "somebody.else")] {
            let mut bench = Bench::new("signature");
            bench.install().0.unwrap();
            bench.signature = signature;
            write_bundle(&bench.source(), IDENTIFIER, "1.1");
            let (done, told) = bench.install();
            assert!(matches!(done, Err(Refused::Unsigned)) && !told);
            assert_eq!(version(&bench.place()).as_deref(), Some("1.0"));
            assert_eq!((bench.left(), bench.restarts()), (vec![BUNDLE.to_string()], 1));
        }
    }

    #[test]
    fn a_link_in_it_is_refused() {
        let bench = Bench::new("link");
        std::os::unix::fs::symlink("/etc", bench.source().join("Contents/Resources")).unwrap();
        assert!(matches!(bench.install().0, Err(Refused::Unsigned)));
        assert!(bench.left().is_empty());
    }

    #[test]
    fn without_a_restart_of_the_audio_service_it_stays_for_the_next_start() {
        let mut bench = Bench::new("restart");
        bench.restarts = false;
        assert_eq!(bench.install().0.unwrap(), Installed::AfterRestart("1.0".into()));
        assert_eq!((bench.left(), bench.restarts()), (vec![BUNDLE.to_string()], 1));
        assert_eq!(bench.remove().unwrap(), Removed::AfterRestart);
        assert!(bench.left().is_empty());
    }

    #[test]
    fn one_that_is_there_and_not_shown_is_given_another_chance() {
        for loads in [true, false] {
            let mut bench = Bench::new("again");
            bench.restarts = false;
            assert_eq!(bench.install().0.unwrap(), Installed::AfterRestart("1.0".into()));
            bench.restarts = true;
            bench.loads = if loads { |_| true } else { |_| false };
            let (done, told) = bench.install();
            assert!(told);
            if loads {
                assert_eq!(done.unwrap(), Installed::Now("1.0".into()));
                assert_eq!(bench.left(), [BUNDLE]);
            } else {
                assert_eq!(done.unwrap(), Installed::NotLoaded { back: None });
                assert!(bench.left().is_empty());
            }
        }
    }

    #[test]
    fn what_macos_does_not_load_is_taken_out_again() {
        let mut bench = Bench::new("refused");
        bench.loads = |_| false;
        assert_eq!(bench.install().0.unwrap(), Installed::NotLoaded { back: None });
        assert!(bench.left().is_empty());
        assert_eq!(bench.restarts(), 2);
    }

    #[test]
    fn a_version_that_worked_comes_back_when_macos_does_not_load_the_new_one() {
        let mut bench = Bench::new("back");
        bench.loads = |version| version == "1.0";
        bench.install().0.unwrap();
        write_bundle(&bench.source(), IDENTIFIER, "1.1");
        assert_eq!(
            bench.install().0.unwrap(),
            Installed::NotLoaded {
                back: Some("1.0".into())
            }
        );
        assert_eq!(version(&bench.place()).as_deref(), Some("1.0"));
        assert!(bench.shown.get());
        assert_eq!((bench.left(), bench.restarts()), (vec![BUNDLE.to_string()], 3));

        // One that did not work either does not.
        bench.shown.set(false);
        assert_eq!(bench.install().0.unwrap(), Installed::NotLoaded { back: None });
        assert!(bench.left().is_empty());
    }

    #[test]
    fn only_our_own_is_removed_or_replaced() {
        let bench = Bench::new("remove");
        assert_eq!(bench.remove().unwrap(), Removed::NotInstalled);
        write_bundle(&bench.path.join("HAL/Other.driver"), "somebody.else", "3");
        bench.install().0.unwrap();
        assert_eq!(bench.remove().unwrap(), Removed::Now);
        assert_eq!(bench.left(), ["Other.driver"]);

        write_bundle(&bench.place(), "somebody.else", "1.0");
        let before = bench.ran.borrow().len();
        assert!(matches!(bench.remove(), Err(Refused::NotOurs(_))));
        assert!(matches!(bench.install().0, Err(Refused::NotOurs(_))));
        assert_eq!(status_in(&bench.path.join("HAL"), || true), Status::NotInstalled);
        assert_eq!((bench.left().len(), bench.ran.borrow().len()), (2, before));
    }

    #[test]
    fn an_app_without_it_is_no_app_to_take_it_from() {
        let bench = Bench::new("none");
        fs::remove_dir_all(bench.source()).unwrap();
        assert!(matches!(bench.install().0, Err(Refused::NoApp)));
    }
}
