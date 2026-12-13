//! Copies files to the host's drop folder (`~/.yonda/drops`) through the `ssh` program.

use std::time::SystemTime;

use yonda_client::drop::remote_name;

use crate::shell::shell_quote;
use crate::ssh_control::SshControl;
use crate::system;

/// Sends `file` to the host and returns its path there.
pub fn send(file: &str, control: &SshControl) -> Result<String, String> {
    let handle = match std::fs::File::open(file) {
        Ok(handle) if handle.metadata().map(|m| m.is_file()).unwrap_or(false) => handle,
        _ => return Err(format!("cannot read {file} (not a regular file?)")),
    };
    let name = shell_quote(&remote_name(file, system::local(SystemTime::now())));
    let script = format!(
        r#"umask 077; d="$HOME/.yonda/drops"; mkdir -p "$d" && cat > "$d"/{name} && printf '%s\n' "$d"/{name}"#
    );
    let result = SshControl::run(
        &control.session_arguments(&format!("sh -c {}", shell_quote(&script))),
        handle.into(),
    );
    let remote_path = result.stdout.trim();
    if result.status != 0 || remote_path.is_empty() {
        let reason = result.stderr.trim();
        let detail = if reason.is_empty() {
            String::new()
        } else {
            format!(": {reason}")
        };
        return Err(format!("could not copy {file} to {}{detail}", control.host));
    }
    Ok(remote_path.to_string())
}
