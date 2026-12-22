//! Hearing about changes made to a folder by other programs.
//!
//! The operating system can tell when something in a directory changes (FSEvents on macOS,
//! inotify on Linux, ...); the `notify` crate speaks to each of them. A [`FolderWatcher`]
//! asks it about a set of directories and only remembers *that* something changed, not
//! what: whoever owns it then reads the directories again ([`Worktree::to_refresh`]), which is
//! the one way the tree is brought up to date.
//!
//! [`Worktree::to_refresh`]: crate::Worktree::to_refresh

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};

/// Watches a set of directories for changes to what is in them.
pub struct FolderWatcher {
    watcher: RecommendedWatcher,
    /// The directories being watched.
    directories: HashSet<PathBuf>,
    /// Set by the system's notifications, which arrive on a thread of their own.
    changed: Arc<AtomicBool>,
}

impl FolderWatcher {
    /// Starts a watcher that watches nothing yet. Fails if the system refuses.
    pub fn new() -> notify::Result<Self> {
        let changed = Arc::new(AtomicBool::new(false));
        let flag = changed.clone();
        let watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
            // Reading a file is not a change. An error may mean notifications were lost,
            // so it counts as one: looking again costs little.
            let is_change = event.map_or(true, |event| !matches!(event.kind, EventKind::Access(_)));
            if is_change {
                flag.store(true, Ordering::Relaxed);
            }
        })?;
        Ok(Self {
            watcher,
            directories: HashSet::new(),
            changed,
        })
    }

    /// Says which directories to watch from now on: these and no others. Only what is
    /// directly in them counts, not what is in the directories inside them. A directory
    /// that cannot be watched (it is gone, say) is left out and tried again next time.
    pub fn set_directories<'a>(&mut self, directories: impl IntoIterator<Item = &'a Path>) {
        let wanted: HashSet<PathBuf> = directories.into_iter().map(Path::to_path_buf).collect();
        for gone in self.directories.difference(&wanted) {
            // It may have been deleted, which already ended the watch.
            let _ = self.watcher.unwatch(gone);
        }
        let mut watched = HashSet::new();
        for directory in wanted {
            let is_watched = self.directories.contains(&directory)
                || self
                    .watcher
                    .watch(&directory, RecursiveMode::NonRecursive)
                    .is_ok();
            if is_watched {
                watched.insert(directory);
            }
        }
        self.directories = watched;
    }

    /// Whether something changed in the watched directories since this was last asked.
    pub fn take_changed(&self) -> bool {
        self.changed.swap(false, Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{Duration, Instant};

    /// Waits for the watcher to report a change. Notifications come from the system when
    /// it gets to them, usually well within a second.
    fn changed_soon(watcher: &FolderWatcher) -> bool {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if watcher.take_changed() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    }

    #[test]
    fn changes_in_watched_directories_are_noticed() {
        let root = std::env::temp_dir().join(format!("xm_project-watch-{}", std::process::id()));
        fs::create_dir_all(root.join("watched")).unwrap();
        fs::create_dir_all(root.join("other")).unwrap();
        // The real path: on macOS the temporary folder is a link.
        let root = fs::canonicalize(&root).unwrap();
        let (watched, other) = (root.join("watched"), root.join("other"));

        let mut watcher = FolderWatcher::new().unwrap();
        watcher.set_directories([watched.as_path()]);
        // Creating the directories may still be on its way to us.
        std::thread::sleep(Duration::from_millis(500));
        watcher.take_changed();

        fs::write(watched.join("new.txt"), "").unwrap();
        assert!(changed_soon(&watcher));
        fs::remove_file(watched.join("new.txt")).unwrap();
        assert!(changed_soon(&watcher));
        // Asked once, the change is forgotten.
        std::thread::sleep(Duration::from_millis(500));
        watcher.take_changed();
        assert!(!watcher.take_changed());

        // Another set of directories: the first is no longer watched.
        watcher.set_directories([other.as_path()]);
        fs::write(other.join("new.txt"), "").unwrap();
        assert!(changed_soon(&watcher));

        let _ = fs::remove_dir_all(&root);
    }
}
