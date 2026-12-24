//! The apps on this machine: getting Yonda's to run, so that a person hears about a call,
//! finding the one an agent runs in, so that they get there, and the agents that run in one.

use std::path::{Path, PathBuf};

use yonda_protocol::notice::AgentApp;

/// The app this process was started from, by way of whatever is between: an agent's hook leads
/// to the terminal, the editor or the agent's own app. `None` where that cannot be told, as in
/// a terminal multiplexer, which goes on when the app that started it is closed.
pub fn around_this() -> Option<AgentApp> {
    #[cfg(target_os = "macos")]
    {
        use crate::processes_macos::{Executable, ancestors, executable};

        // A command-line program may come in an app of its own, and an app may be started by a
        // helper of its own. What is furthest up is what the person has a window of.
        let (pid, app) = ancestors().into_iter().rev().find_map(|pid| match executable(pid) {
            Executable::At(program) => Some((pid, outermost(&program)?)),
            Executable::Gone | Executable::Refused => None,
        })?;
        let (bundle, name) = macos::of(&app);
        Some(AgentApp {
            name: name.or_else(|| Some(app.file_stem()?.to_string_lossy().into_owned()))?,
            bundle,
            pid: u32::try_from(pid).ok(),
        })
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

/// What people call the agents at work under an app, or any process of this machine, right now.
/// It does not say in which window. What runs in a terminal multiplexer is under no terminal.
pub fn agents_below(pid: i32) -> Vec<String> {
    #[cfg(target_os = "macos")]
    {
        // Nothing about ports is asked, so nobody's sockets are looked at: on macOS that can end
        // them while a program is being started.
        let all = crate::table_macos::Table::default().all(&std::collections::BTreeMap::new());
        yonda_host::ports::tree::agents_below(pid, &all, crate::processes_macos::parent)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = pid;
        Vec::new()
    }
}

/// An app may hold others, for parts of itself.
#[cfg(target_os = "macos")]
fn outermost(program: &Path) -> Option<PathBuf> {
    let is_app = |path: &&Path| path.extension().is_some_and(|extension| extension == "app");
    program.ancestors().filter(is_app).last().map(Path::to_path_buf)
}

#[cfg(target_os = "macos")]
mod macos {
    use std::ffi::{CStr, c_char, c_void};
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;

    type Reference = *const c_void;
    const UTF8: u32 = 0x0800_0100;

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFURLCreateFromFileSystemRepresentation(
            allocator: Reference,
            path: *const u8,
            length: isize,
            is_directory: u8,
        ) -> Reference;
        fn CFBundleCreate(allocator: Reference, url: Reference) -> Reference;
        fn CFBundleGetIdentifier(bundle: Reference) -> Reference;
        fn CFBundleGetValueForInfoDictionaryKey(bundle: Reference, key: Reference) -> Reference;
        fn CFStringCreateWithCString(allocator: Reference, text: *const c_char, encoding: u32) -> Reference;
        fn CFStringGetCString(text: Reference, buffer: *mut c_char, size: isize, encoding: u32) -> u8;
        fn CFGetTypeID(value: Reference) -> usize;
        fn CFStringGetTypeID() -> usize;
        fn CFRelease(value: Reference);
    }

    /// What the system knows the app by, and its name.
    pub fn of(app: &Path) -> (Option<String>, Option<String>) {
        let path = app.as_os_str().as_bytes();
        // SAFETY: the path is valid for its length. What is created here is released below, and
        // what is only got from the bundle is copied before that.
        unsafe {
            let url = CFURLCreateFromFileSystemRepresentation(std::ptr::null(), path.as_ptr(), path.len() as isize, 1);
            if url.is_null() {
                return (None, None);
            }
            let bundle = CFBundleCreate(std::ptr::null(), url);
            CFRelease(url);
            if bundle.is_null() {
                return (None, None);
            }
            let value = |key: &CStr| {
                let key = CFStringCreateWithCString(std::ptr::null(), key.as_ptr(), UTF8);
                if key.is_null() {
                    return None;
                }
                let value = CFBundleGetValueForInfoDictionaryKey(bundle, key);
                CFRelease(key);
                text(value)
            };
            let name = value(c"CFBundleDisplayName").or_else(|| value(c"CFBundleName"));
            let found = (text(CFBundleGetIdentifier(bundle)), name);
            CFRelease(bundle);
            found
        }
    }

    /// `value` is null or lives until this returns.
    unsafe fn text(value: Reference) -> Option<String> {
        let mut buffer = [0 as c_char; 512];
        // SAFETY: as said above, and the buffer is as long as it is said to be.
        unsafe {
            if value.is_null() || CFGetTypeID(value) != CFStringGetTypeID() {
                return None;
            }
            if CFStringGetCString(value, buffer.as_mut_ptr(), buffer.len() as isize, UTF8) == 0 {
                return None;
            }
            let text = CStr::from_ptr(buffer.as_ptr()).to_string_lossy().into_owned();
            Some(text).filter(|text| !text.is_empty())
        }
    }
}

/// Opens the app behind whatever the person is doing, or leaves it alone if it is open.
/// The copy this command came in is the one opened, because another may be of a version that
/// does not know about calls. `false` where there is no app to open.
pub fn wake() -> bool {
    #[cfg(target_os = "macos")]
    {
        use std::process::{Command, Stdio};

        let mut open = Command::new("/usr/bin/open");
        open.arg("-g");
        match enclosing_app() {
            Some(app) => open.arg(app),
            None => open.args(["-b", "io.github.kinomotomio.yonda"]),
        };
        // Read by the app when this is what starts it: no window, only the call.
        open.args(["--args", "--called"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

/// `Yonda.app`, when this program is `Yonda.app/Contents/Helpers/yonda`.
pub(crate) fn enclosing_app() -> Option<PathBuf> {
    bundle_of(&std::env::current_exe().ok()?.canonicalize().ok()?)
}

/// The app that `program` is in, two folders down: `Yonda.app/Contents/MacOS/Yonda`.
pub(crate) fn bundle_of(program: &Path) -> Option<PathBuf> {
    let app = program.ancestors().nth(3)?;
    app.extension()
        .is_some_and(|extension| extension == "app")
        .then(|| app.to_path_buf())
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn a_part_of_an_app_is_that_app() {
        let of = |program: &str| outermost(Path::new(program));
        assert_eq!(
            of("/Applications/Editor.app/Contents/Frameworks/Editor Helper.app/Contents/MacOS/Editor Helper"),
            Some("/Applications/Editor.app".into())
        );
        assert_eq!(of("/bin/zsh"), None);
    }

    #[test]
    fn an_app_says_what_it_is() {
        let (bundle, name) = macos::of(Path::new("/System/Library/CoreServices/Finder.app"));
        assert_eq!(bundle.as_deref(), Some("com.apple.finder"));
        assert!(name.is_some());
        assert_eq!(macos::of(Path::new("/nowhere/None.app")), (None, None));
    }
}
