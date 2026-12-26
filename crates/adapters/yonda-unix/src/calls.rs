//! Where calls are kept: a directory for each, under `$YONDA_HOME/calls` or
//! `~/.yonda/calls`, which only the same user can open. The agent's command and the
//! person's app both work on these files, so neither has to be running for the other.
//!
//! ```text
//! calls/3/call.json      what was asked        calls/3/closed.json   withdrawn, or replaced
//! calls/3/answer.json    what was answered     calls/3/picture.png   what the person saw
//! calls/3/taken          the agent has read it   calls/3/waited    an agent stopped for it
//! calls/3/later          when to tell the person of it again, in seconds since 1970
//! ```
//!
//! A file is written beside its place and then moved there, so a reader never finds half
//! of one.

use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, ErrorKind, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use yonda_host::calls::{CallStore, Calls};
use yonda_protocol::call::{Answer, Call, Closed, Kept, decode, encode};

use crate::system;

const CALL: &str = "call.json";
const ANSWER: &str = "answer.json";
const CLOSED: &str = "closed.json";
const PICTURE: &str = "picture.png";
const TAKEN: &str = "taken";
const WAITED: &str = "waited";
const LATER: &str = "later";

/// Limit both disk reads and the corresponding SSH response, even if a file grows.
pub(crate) const PICTURE_LIMIT: u64 = 128 * 1024 * 1024;

/// The calls kept on this machine for this user.
pub fn here() -> Calls {
    under(&system::state_directory())
}

/// The calls kept under another directory than the usual one.
pub fn under(state: &Path) -> Calls {
    Calls::new(CallDirectory(state.join("calls")))
}

pub struct CallDirectory(PathBuf);

impl CallDirectory {
    fn of(&self, number: u32) -> PathBuf {
        self.0.join(number.to_string())
    }

    /// Agents often run commands in a sandbox that only lets them write to their project.
    /// Told what is in the way, they can ask for it.
    fn refused(&self, error: io::Error) -> io::Error {
        if error.kind() != ErrorKind::PermissionDenied {
            return error;
        }
        let place = self.0.display();
        io::Error::new(
            error.kind(),
            format!(
                "calls are kept in {place}, which cannot be written to from here. In a sandbox, run this command outside it, or allow writing there"
            ),
        )
    }
}

impl CallStore for CallDirectory {
    fn numbers(&self) -> io::Result<Vec<u32>> {
        let entries = match fs::read_dir(&self.0) {
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            entries => entries?,
        };
        Ok(entries
            .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse().ok())
            .collect())
    }

    fn read(&self, number: u32) -> io::Result<Option<Kept>> {
        let directory = self.of(number);
        let Some(call) = text(&directory.join(CALL))?.and_then(|text| decode::<Call>(&text)) else {
            return Ok(None);
        };
        let mut answer: Option<Answer> = text(&directory.join(ANSWER))?.and_then(|text| decode(&text));
        if let Some(answer) = &mut answer {
            let picture = directory.join(PICTURE);
            answer.picture = picture.exists().then(|| picture.to_string_lossy().into_owned());
        }
        Ok(Some(Kept {
            call,
            answer,
            closed: text(&directory.join(CLOSED))?.and_then(|text| decode(&text)),
            taken: directory.join(TAKEN).exists(),
            waited: directory.join(WAITED).exists(),
            later: text(&directory.join(LATER))?.and_then(|text| text.trim().parse().ok()),
        }))
    }

    fn add(&self, call: &Call) -> io::Result<bool> {
        let made = DirBuilder::new().recursive(true).mode(0o700).create(&self.0);
        made.map_err(|error| self.refused(error))?;
        let directory = self.of(call.number);
        // Making the directory is what claims the number.
        match DirBuilder::new().mode(0o700).create(&directory) {
            Err(error) if error.kind() == ErrorKind::AlreadyExists => return Ok(false),
            made => made.map_err(|error| self.refused(error))?,
        }
        put(&directory, CALL, encode(call).as_bytes())?;
        Ok(true)
    }

    fn answer(&self, number: u32, answer: &Answer, picture: Option<&[u8]>) -> io::Result<bool> {
        let directory = self.of(number);
        if directory.join(ANSWER).exists() {
            return Ok(false);
        }
        // The answer goes last: once it can be read, the picture is there.
        if let Some(picture) = picture {
            put(&directory, PICTURE, picture)?;
        }
        put(&directory, ANSWER, encode(answer).as_bytes())?;
        Ok(true)
    }

    fn read_picture(&self, number: u32) -> io::Result<Vec<u8>> {
        let directory = self.of(number);
        if !fs::symlink_metadata(&directory)?.is_dir() {
            return Err(ErrorKind::InvalidData.into());
        }
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(directory.join(PICTURE))?;
        let metadata = file.metadata()?;
        if !metadata.is_file() || metadata.len() > PICTURE_LIMIT {
            return Err(ErrorKind::InvalidData.into());
        }
        let mut bytes = Vec::new();
        file.take(PICTURE_LIMIT + 1).read_to_end(&mut bytes)?;
        if bytes.is_empty() || bytes.len() as u64 > PICTURE_LIMIT {
            return Err(ErrorKind::InvalidData.into());
        }
        Ok(bytes)
    }

    fn close(&self, number: u32, closed: &Closed) -> io::Result<()> {
        put(&self.of(number), CLOSED, encode(closed).as_bytes())
    }

    fn put_off(&self, number: u32, until: u64) -> io::Result<()> {
        put(&self.of(number), LATER, until.to_string().as_bytes())
    }

    fn take(&self, number: u32) -> io::Result<()> {
        put(&self.of(number), TAKEN, b"")
    }

    fn wait(&self, number: u32, waits: bool) -> io::Result<()> {
        let directory = self.of(number);
        if waits {
            return put(&directory, WAITED, b"");
        }
        match fs::remove_file(directory.join(WAITED)) {
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
            removed => removed,
        }
    }

    fn remove(&self, number: u32) -> io::Result<()> {
        match fs::remove_dir_all(self.of(number)) {
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
            removed => removed,
        }
    }
}

fn text(path: &Path) -> io::Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        // The call was let go, or its number is claimed and it is about to be written.
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// Writes `name` in `directory` for this user only, whole or not at all.
pub(crate) fn put(directory: &Path, name: &str, contents: &[u8]) -> io::Result<()> {
    static WRITTEN: AtomicU32 = AtomicU32::new(0);
    let unique = WRITTEN.fetch_add(1, Ordering::Relaxed);
    let beside = directory.join(format!(".{name}.{}.{unique}", std::process::id()));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&beside)?;
    let written = file
        .write_all(contents)
        .and_then(|()| fs::rename(&beside, directory.join(name)));
    if written.is_err() {
        let _ = fs::remove_file(&beside);
    }
    written
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use yonda_host::calls::{Ask, CallState, page, state};
    use yonda_protocol::call::Verdict;

    use super::*;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("yonda-calls-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            Scratch(path)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn good() -> Answer {
        Answer {
            at: 2,
            verdict: Verdict::Good,
            words: None,
            chosen: None,
            cannot: false,
            replies: Vec::new(),
            missing: Vec::new(),
            seen: None,
            pointed: None,
            window_picture: None,
            picture: None,
        }
    }

    fn about(at: &str) -> Ask {
        Ask {
            question: "Good?".to_string(),
            page: Some(page(at).unwrap()),
            ..Ask::default()
        }
    }

    #[test]
    fn a_picture_is_read_only_from_its_own_call() {
        let scratch = Scratch::new("read-picture");
        let store = CallDirectory(scratch.0.join("calls"));
        assert!(store.read_picture(1).is_err());
        let call = under(&scratch.0).make(about("5173/a"), &[], 1).unwrap();
        let file = store.of(call.number).join(PICTURE);
        store.answer(call.number, &good(), Some(b"a picture")).unwrap();
        assert_eq!(store.read_picture(call.number).unwrap(), b"a picture");
        fs::remove_file(&file).unwrap();
        std::os::unix::fs::symlink(store.of(call.number).join(CALL), &file).unwrap();
        assert!(store.read_picture(call.number).is_err());
        fs::remove_file(&file).unwrap();
        fs::File::create(file).unwrap().set_len(PICTURE_LIMIT + 1).unwrap();
        assert!(store.read_picture(call.number).is_err());
    }

    #[test]
    fn an_answer_reaches_a_program_that_was_not_there_when_it_was_given() {
        let scratch = Scratch::new("answer");
        assert!(under(&scratch.0).kept().unwrap().is_empty());
        let call = under(&scratch.0).make(about("5173/a"), &[], 1).unwrap();
        under(&scratch.0)
            .answer(call.number, &good(), Some(b"a picture"))
            .unwrap();

        let kept = under(&scratch.0).one(call.number).unwrap().unwrap();
        assert_eq!((&kept.call, state(&kept)), (&call, CallState::Answered));
        let picture = kept.answer.unwrap().picture.unwrap();
        assert_eq!(fs::read(picture).unwrap(), b"a picture");
        assert!(under(&scratch.0).answer(call.number, &good(), None).is_err());
    }

    #[test]
    fn that_an_agent_was_held_up_is_known_to_the_next_program_until_it_is_not() {
        let scratch = Scratch::new("waited");
        let number = under(&scratch.0).make(about("5173"), &[], 1).unwrap().number;
        let waited = || under(&scratch.0).one(number).unwrap().unwrap().waited;
        under(&scratch.0).wait(number, true).unwrap();
        assert!(waited());
        for _ in 0..2 {
            under(&scratch.0).wait(number, false).unwrap();
            assert!(!waited());
        }
    }

    #[test]
    fn when_to_tell_the_person_again_is_known_to_the_next_program() {
        let scratch = Scratch::new("later");
        let number = under(&scratch.0).make(about("5173"), &[], 1).unwrap().number;
        let later = || under(&scratch.0).one(number).unwrap().unwrap().later;
        assert_eq!(later(), None);
        for (seconds, until) in [(10, 110), (20, 120)] {
            under(&scratch.0).put_off(number, 100, Some(seconds)).unwrap();
            assert_eq!(later(), Some(until));
        }
    }

    #[test]
    fn what_is_kept_is_for_this_user_only() {
        let scratch = Scratch::new("mode");
        let calls = under(&scratch.0);
        let number = calls.make(about("5173"), &[], 1).unwrap().number;
        calls.answer(number, &good(), Some(b"a picture")).unwrap();
        let directory = scratch.0.join("calls").join(number.to_string());

        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&directory), 0o700);
        for name in [CALL, ANSWER, PICTURE] {
            assert_eq!(mode(&directory.join(name)), 0o600, "{name}");
        }
        let left = fs::read_dir(&directory).unwrap().count();
        assert_eq!(left, 3, "nothing half written is left behind");
    }

    #[test]
    fn agents_calling_at_once_each_get_a_number_of_their_own() {
        let scratch = Scratch::new("race");
        let made: Vec<_> = (0..8)
            .map(|at| {
                let state = scratch.0.clone();
                std::thread::spawn(move || {
                    under(&state)
                        .make(about(&format!("{}", 3000 + at)), &[], 1)
                        .unwrap()
                        .number
                })
            })
            .collect();
        let mut numbers: Vec<u32> = made.into_iter().map(|made| made.join().unwrap()).collect();
        numbers.sort_unstable();
        numbers.dedup();
        assert_eq!(numbers.len(), 8);
        assert_eq!(under(&scratch.0).kept().unwrap().len(), 8);
    }

    #[test]
    fn what_cannot_be_understood_is_passed_over() {
        let scratch = Scratch::new("strange");
        let calls = under(&scratch.0);
        let number = calls.make(about("5173"), &[], 1).unwrap().number;
        for strange in ["notes", "77"] {
            fs::create_dir_all(scratch.0.join("calls").join(strange)).unwrap();
        }
        fs::write(scratch.0.join("calls/77").join(CALL), "{").unwrap();

        let kept = calls.kept().unwrap();
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].call.number, number);
    }

    #[test]
    fn an_agent_that_may_not_write_here_is_told_what_is_in_the_way() {
        let scratch = Scratch::new("refused");
        fs::create_dir_all(&scratch.0).unwrap();
        fs::set_permissions(&scratch.0, fs::Permissions::from_mode(0o500)).unwrap();
        let refused = under(&scratch.0).make(about("5173"), &[], 1).unwrap_err();
        fs::set_permissions(&scratch.0, fs::Permissions::from_mode(0o700)).unwrap();

        assert!(refused.contains("sandbox") && refused.contains("calls"), "{refused}");
    }
}
