//! Telling the other programs of this user that something is so right now, for exactly as long
//! as it is. A mark is a lock on an empty file, which the system lets go of however the program
//! that holds it ends. So nothing is left to go by of one that crashed.
//!
//! The files mean nothing by themselves and are used again; there are as many as there were
//! ever marks at once.

use std::fs::{self, DirBuilder, File, OpenOptions, TryLockError};
use std::io;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

/// More at once than there is any use for: something is wrong with the locks there.
const MOST: u32 = 1000;

/// What one program, or one part of it, has to say under `directory`.
pub struct Mark {
    directory: PathBuf,
    held: Mutex<Option<File>>,
}

impl Mark {
    pub fn new(directory: PathBuf) -> Self {
        Mark {
            directory,
            held: Mutex::default(),
        }
    }

    /// Says that it is so, or no longer.
    pub fn set(&self, is_so: bool) -> io::Result<()> {
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        if !is_so {
            *held = None;
        } else if held.is_none() {
            *held = Some(self.take()?);
        }
        Ok(())
    }

    fn take(&self) -> io::Result<File> {
        DirBuilder::new().recursive(true).mode(0o700).create(&self.directory)?;
        for number in 1..=MOST {
            let mut options = OpenOptions::new();
            options.write(true).create(true).truncate(false).mode(0o600);
            let file = match options.open(self.directory.join(number.to_string())) {
                // Not this user's, as after a command was once run as root. The next will do.
                Err(error) if error.kind() == io::ErrorKind::PermissionDenied => continue,
                opened => opened?,
            };
            match file.try_lock() {
                Ok(()) => return Ok(file),
                // Another's, or somebody is looking at it just now. The next will do.
                Err(TryLockError::WouldBlock) => {}
                Err(TryLockError::Error(error)) => return Err(error),
            }
        }
        Err(io::ErrorKind::ResourceBusy.into())
    }
}

/// Whether any program says so under `directory`.
pub fn is_any(directory: &Path) -> bool {
    let files = fs::read_dir(directory).into_iter().flatten().flatten();
    // Shared, so that two who look at once do not take each other for one who says so.
    files
        .filter_map(|file| File::open(file.path()).ok())
        .any(|file| matches!(file.try_lock_shared(), Err(TryLockError::WouldBlock)))
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;
    use crate::soon;

    #[test]
    fn it_is_so_while_anybody_says_so() {
        let directory = std::env::temp_dir().join(format!("yonda-marks-{}", std::process::id()));
        let _ = fs::remove_dir_all(&directory);
        assert!(!is_any(&directory));
        let (one, other) = (Mark::new(directory.clone()), Mark::new(directory.clone()));
        one.set(true).unwrap();
        one.set(true).unwrap();
        other.set(true).unwrap();
        assert_eq!(fs::read_dir(&directory).unwrap().count(), 2);
        one.set(false).unwrap();
        assert!(is_any(&directory));
        drop(other);
        assert!(soon(|| !is_any(&directory)), "a file by itself says nothing");
        one.set(true).unwrap();
        assert!(is_any(&directory));
        assert_eq!(fs::read_dir(&directory).unwrap().count(), 2, "they are used again");
        fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn a_file_that_cannot_be_opened_is_passed_over() {
        let directory = std::env::temp_dir().join(format!("yonda-marks-barred-{}", std::process::id()));
        let _ = fs::remove_dir_all(&directory);
        for (number, mode) in [("1", 0o000), ("2", 0o400)] {
            fs::create_dir_all(&directory).unwrap();
            fs::write(directory.join(number), "").unwrap();
            fs::set_permissions(directory.join(number), fs::Permissions::from_mode(mode)).unwrap();
        }
        let mark = Mark::new(directory.clone());
        mark.set(true).unwrap();
        assert!(is_any(&directory));
        mark.set(false).unwrap();
        assert!(soon(|| !is_any(&directory)));
        fs::remove_dir_all(&directory).unwrap();
    }
}
