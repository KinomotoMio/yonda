//! The CLI hook, the app and each SSH watcher share a private directory. A viewer's
//! record only counts while its writer holds the lock, including across process crashes.
use crate::system::state_directory;
use std::fs::{self, DirBuilder, File, OpenOptions, TryLockError};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;
use yonda_host::attention::{Viewer, receives};
use yonda_protocol::attention::{AlertSettings, ViewerActivity};
use yonda_protocol::call::{decode, encode};

const SETTINGS: &str = "alerts.json";

fn create(path: &Path) -> io::Result<()> {
    DirBuilder::new().recursive(true).mode(0o700).create(path)
}

pub fn preferences() -> AlertSettings {
    fs::read_to_string(state_directory().join(SETTINGS))
        .ok()
        .and_then(|v| decode(&v))
        .unwrap_or_default()
}

pub fn save(settings: &AlertSettings) -> io::Result<()> {
    let directory = state_directory();
    create(&directory)?;
    crate::calls::put(&directory, SETTINGS, encode(settings).as_bytes())
}

fn now() -> u64 {
    UNIX_EPOCH.elapsed().unwrap_or_default().as_secs()
}

pub fn viewers() -> Vec<Viewer> {
    active(&state_directory().join("viewers"))
}

fn active(directory: &Path) -> Vec<Viewer> {
    fs::read_dir(directory)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let connection = entry.file_name().to_str()?.parse().ok()?;
            let file = File::open(entry.path()).ok()?;
            if !matches!(file.try_lock_shared(), Err(TryLockError::WouldBlock)) {
                return None;
            }
            let mut text = String::new();
            file.take(4096).read_to_string(&mut text).ok()?;
            let (reported, activity) = decode(&text)?;
            Some(Viewer {
                connection,
                reported,
                activity,
            })
        })
        .collect()
}

pub fn notify_here() -> bool {
    receives(&preferences(), &viewers(), None, now())
}

pub fn notify_viewer() -> Option<bool> {
    let live = viewers();
    let id = std::process::id();
    live.iter()
        .any(|v| v.connection == id)
        .then(|| receives(&preferences(), &live, Some(id), now()))
}

/// One process per watch. Publish a complete locked record before releasing the previous one.
pub(crate) struct Registration {
    directory: PathBuf,
    id: u32,
    held: Option<File>,
}

impl Registration {
    pub(crate) fn new() -> Self {
        Self {
            directory: state_directory().join("viewers"),
            id: std::process::id(),
            held: None,
        }
    }
    pub(crate) fn update(&mut self, activity: ViewerActivity) -> io::Result<()> {
        create(&self.directory)?;
        let temporary = self.directory.join(format!(".{}", self.id));
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&temporary)?;
        file.lock()?;
        file.write_all(encode(&(now(), activity)).as_bytes())?;
        fs::rename(temporary, self.directory.join(self.id.to_string()))?;
        self.held = Some(file);
        Ok(())
    }
    pub(crate) fn clear(&mut self) {
        if self.held.take().is_some() {
            let _ = fs::remove_file(self.directory.join(self.id.to_string()));
        }
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        self.clear()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn watchers_share_one_choice_and_a_dead_watcher_cannot_own_it() {
        let directory = std::env::temp_dir().join(format!("yonda-viewers-{}", std::process::id()));
        let make = |id| Registration {
            directory: directory.clone(),
            id,
            held: None,
        };
        let mut a = make(1);
        let mut b = make(2);
        let activity = |idle| ViewerActivity {
            device: format!("viewer-{idle}"),
            label: String::new(),
            available: true,
            idle,
            interaction: None,
        };
        a.update(activity(10)).unwrap();
        b.update(activity(1)).unwrap();
        assert!(receives(&AlertSettings::default(), &active(&directory), Some(2), now()));
        b.held.take();
        assert_eq!(active(&directory).len(), 1);
        a.clear();
        assert!(active(&directory).is_empty());
        fs::remove_dir_all(directory).unwrap();
    }
}
