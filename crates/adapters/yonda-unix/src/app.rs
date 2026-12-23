//! Getting the Yonda app to run on this machine, so that a person hears about a call.

use std::path::{Path, PathBuf};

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
