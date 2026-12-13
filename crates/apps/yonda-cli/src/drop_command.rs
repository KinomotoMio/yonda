use yonda_unix::shell::shell_quote;
use yonda_unix::ssh_control::SshControl;
use yonda_unix::{clipboard, drop};

use crate::support::{fail, say};

/// `yonda drop <host> <file>...`: copy files to the host and put their paths there on the
/// local clipboard, ready to paste into whatever is running on the host.
pub fn run(host: &str, files: &[String], ssh_args: &[String], copy_to_clipboard: bool) {
    let control = SshControl::new(host, ssh_args, &SshControl::default_state_directory());
    let mut remote_paths = Vec::new();
    for file in files {
        match drop::send(file, &control) {
            Ok(remote_path) => {
                say(&remote_path);
                remote_paths.push(remote_path);
            }
            Err(reason) => fail(&reason, 1),
        }
    }

    if copy_to_clipboard {
        let text = remote_paths
            .iter()
            .map(|path| {
                if path.contains(' ') {
                    shell_quote(path)
                } else {
                    path.clone()
                }
            })
            .collect::<Vec<_>>()
            .join(" ");
        // Where no clipboard is known, the paths were printed and that is all.
        if let Err(error) = clipboard::copy(&text) {
            crate::support::warn(&format!("copied, but could not put the path on the clipboard: {error}"));
        }
    }
}
