//! Where notices are kept: a file for each conversation, under `$YONDA_HOME/notices` or
//! `~/.yonda/notices`, which only the same user can open. An agent's hook writes them, and the
//! app here or `yonda host watch` reads them.

use std::fs::{self, DirBuilder};
use std::io::{self, ErrorKind};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

use yonda_host::notices::{NoticeStore, Notices};
use yonda_protocol::call::{decode, encode};
use yonda_protocol::notice::Posted;

use crate::calls::put;
use crate::ssh_control::fnv1a;
use crate::system;

/// The notices kept on this machine for this user.
pub fn here() -> Notices {
    under(&system::state_directory())
}

/// The notices kept under another directory than the usual one.
pub fn under(state: &Path) -> Notices {
    Notices::new(NoticeDirectory(state.join("notices")))
}

pub struct NoticeDirectory(PathBuf);

impl NoticeDirectory {
    /// The name of a conversation is the agent's, and may be no name for a file.
    fn name(session: &str) -> String {
        format!("{:016x}.json", fnv1a(session))
    }
}

impl NoticeStore for NoticeDirectory {
    fn all(&self) -> io::Result<Vec<Posted>> {
        let entries = match fs::read_dir(&self.0) {
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            entries => entries?,
        };
        Ok(entries
            .filter_map(|entry| Some(entry.ok()?.path()))
            .filter(|path| path.extension().is_some_and(|extension| extension == "json"))
            // One that was taken back meanwhile is not there.
            .filter_map(|path| decode(&fs::read_to_string(path).ok()?))
            .collect())
    }

    fn of(&self, session: &str) -> io::Result<Option<Posted>> {
        match fs::read_to_string(self.0.join(Self::name(session))) {
            Ok(text) => Ok(decode(&text)),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn put(&self, posted: &Posted) -> io::Result<()> {
        DirBuilder::new().recursive(true).mode(0o700).create(&self.0)?;
        put(&self.0, &Self::name(&posted.notice.session), encode(posted).as_bytes())
    }

    fn remove(&self, session: &str) -> io::Result<()> {
        match fs::remove_file(self.0.join(Self::name(session))) {
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
            removed => removed,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;
    use std::time::Duration;

    use yonda_host::notices::News;
    use yonda_protocol::notice::NoticeAbout;

    use super::*;

    #[test]
    fn a_notice_is_there_for_other_programs_of_this_user_until_it_is_taken_back() {
        let state = std::env::temp_dir().join(format!("yonda-notices-{}", std::process::id()));
        let _ = fs::remove_dir_all(&state);
        assert!(under(&state).standing(1).unwrap().is_empty());
        under(&state).take_back("../../a").unwrap();
        for session in ["../../a", "b"] {
            let news = News {
                session: session.to_string(),
                about: NoticeAbout::Stopped,
                words: Some("Done.".to_string()),
                options: Vec::new(),
                project: None,
                agent: None,
                app: None,
                helper: None,
                tool: None,
            };
            under(&state).post(news, Duration::from_secs(1)).unwrap();
        }
        fs::write(state.join("notices/0.json"), "{").unwrap();
        assert_eq!(under(&state).standing(1).unwrap().len(), 2);

        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&state.join("notices")), 0o700);
        assert_eq!(mode(&state.join("notices").join(NoticeDirectory::name("b"))), 0o600);

        under(&state).take_back("../../a").unwrap();
        let left = under(&state).standing(1).unwrap();
        assert_eq!((left.len(), left[0].session.as_str()), (1, "b"));
        fs::remove_dir_all(&state).unwrap();
    }
}
