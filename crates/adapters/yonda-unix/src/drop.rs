//! Copies files to the host's drop folder (`~/.yonda/drops`) through the `ssh` program.

use std::fs::File;
use std::time::SystemTime;

use yonda_client::drop::{Moment, remote_name};

use crate::shell::shell_quote;
use crate::ssh_control::{RunResult, SshControl};
use crate::system;

/// What the script on the host ends with when there is a file of that name already.
const TAKEN: i32 = 17;
/// More files of one name than this in one second are not a person's doing.
const MOST_OF_ONE_NAME: u32 = 100;

/// Sends `file` to the host and returns its path there.
pub fn send(file: &str, control: &SshControl) -> Result<String, String> {
    let copied = copy(file, system::local(SystemTime::now()), |script, handle| {
        let command = format!("sh -c {}", shell_quote(script));
        SshControl::run(&control.session_arguments(&command), handle.into())
    })?;
    let remote_path = copied.stdout.trim();
    if copied.status != 0 || remote_path.is_empty() {
        let reason = copied.stderr.trim();
        let detail = if reason.is_empty() {
            String::new()
        } else {
            format!(": {reason}")
        };
        return Err(format!("could not copy {file} to {}{detail}", control.host));
    }
    Ok(remote_path.to_string())
}

/// Has `run` copy the file on the host under the first name that is free there.
fn copy(file: &str, at: Moment, run: impl Fn(&str, File) -> RunResult) -> Result<RunResult, String> {
    let mut which = 1;
    loop {
        // Opened afresh each time: a script that found the name taken may have read from it.
        let handle = match File::open(file) {
            Ok(handle) if handle.metadata().map(|m| m.is_file()).unwrap_or(false) => handle,
            _ => return Err(format!("cannot read {file} (not a regular file?)")),
        };
        let result = run(&script(&remote_name(file, at, which)), handle);
        if result.status != TAKEN || which >= MOST_OF_ONE_NAME {
            return Ok(result);
        }
        which += 1;
    }
}

/// With `set -C` the shell itself never writes over a file, even one that came to be there
/// after it was looked for.
fn script(name: &str) -> String {
    let name = shell_quote(name);
    format!(
        r#"umask 077; set -C; d="$HOME/.yonda/drops"; f="$d"/{name}; mkdir -p "$d" || exit 1; [ -e "$f" ] && exit {TAKEN}; cat > "$f" && printf '%s\n' "$f""#
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    #[test]
    fn files_of_one_name_in_one_second_are_all_kept() {
        let home = std::env::temp_dir().join(format!("yonda-drop-{}", std::process::id()));
        let run = |script: &str, handle: File| {
            let output = Command::new("sh")
                .args(["-c", script])
                .env("HOME", &home)
                .stdin(handle)
                .output()
                .unwrap();
            RunResult {
                status: output.status.code().unwrap_or(-1),
                stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
                stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            }
        };
        let mut there = Vec::new();
        for words in ["one", "two", "three"] {
            let directory = home.join(words);
            std::fs::create_dir_all(&directory).unwrap();
            let file = directory.join("it's a log.txt");
            std::fs::write(&file, words).unwrap();
            let copied = copy(file.to_str().unwrap(), (2026, 12, 24, 9, 0, 0), run).unwrap();
            assert_eq!(copied.status, 0, "{}", copied.stderr);
            there.push(copied.stdout.trim().to_string());
        }
        let names = there.iter().map(|path| path.rsplit('/').next().unwrap());
        assert_eq!(
            names.collect::<Vec<_>>(),
            [
                "20261224-090000-it-s-a-log.txt",
                "20261224-090000-2-it-s-a-log.txt",
                "20261224-090000-3-it-s-a-log.txt"
            ]
        );
        let kept = there.iter().map(|path| std::fs::read_to_string(path).unwrap());
        assert_eq!(kept.collect::<Vec<_>>(), ["one", "two", "three"]);

        assert!(copy(home.to_str().unwrap(), (2026, 12, 24, 9, 0, 0), run).is_err());
        std::fs::remove_dir_all(&home).unwrap();
    }
}
