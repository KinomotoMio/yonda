//! Putting text on this machine's clipboard, where there is a way known to do it.

use std::io;

/// `Ok(false)` where no clipboard is assumed (anything but macOS so far).
pub fn copy(text: &str) -> io::Result<bool> {
    #[cfg(target_os = "macos")]
    {
        use std::io::Write;
        use std::process::{Command, Stdio};

        let mut pbcopy = Command::new("/usr/bin/pbcopy").stdin(Stdio::piped()).spawn()?;
        if let Some(mut input) = pbcopy.stdin.take() {
            input.write_all(text.as_bytes())?;
        }
        pbcopy.wait()?;
        Ok(true)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = text;
        Ok(false)
    }
}
