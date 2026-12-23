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
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};

/// Watches a set of directories for changes to what is in them.
///
/// Asking the system to watch a directory can take seconds: on macOS the answer comes from
/// a service shared by the whole machine (`fseventsd`), which gets to it after the file
/// changes it is busy with, and a build makes many. So the asking is done on a thread of
/// the watcher's own, and whoever says what to watch never waits for it.
pub struct FolderWatcher {
    /// The sets of directories to watch, for the thread that asks the system. Closing it
    /// (by dropping the watcher) ends that thread and the watch.
    wanted: Sender<HashSet<PathBuf>>,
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
        let (wanted, sets) = mpsc::channel();
        let flag = changed.clone();
        thread::Builder::new()
            .name("xmide folder watch".into())
            .spawn(move || watch_sets(watcher, &sets, &flag))
            .map_err(notify::Error::io)?;
        Ok(Self { wanted, changed })
    }

    /// Says which directories to watch from now on: these and no others. Only what is
    /// directly in them counts, not what is in the directories inside them. A directory
    /// that cannot be watched (it is gone, say) is left out and tried again next time.
    ///
    /// This does not wait for the system. A directory may change before its watch has
    /// begun, so the beginning of a watch is itself reported as a change
    /// ([`Self::take_changed`]): whoever reads the directory again then misses nothing.
    pub fn set_directories<'a>(&mut self, directories: impl IntoIterator<Item = &'a Path>) {
        let wanted = directories.into_iter().map(Path::to_path_buf).collect();
        // The thread is there for as long as the watcher is.
        let _ = self.wanted.send(wanted);
    }

    /// Whether something changed in the watched directories since this was last asked.
    pub fn take_changed(&self) -> bool {
        self.changed.swap(false, Ordering::Relaxed)
    }
}

/// Keeps the system's watch on the latest set of directories that was asked for, until
/// the [`FolderWatcher`] is dropped. Runs on a thread of its own, as each change to the
/// watch waits for the system.
fn watch_sets(
    mut watcher: RecommendedWatcher,
    sets: &Receiver<HashSet<PathBuf>>,
    changed: &AtomicBool,
) {
    // The directories being watched.
    let mut directories = HashSet::new();
    while let Ok(mut wanted) = sets.recv() {
        // Only the last set asked for matters: those before it are already out of date.
        while let Ok(later) = sets.try_recv() {
            wanted = later;
        }
        for gone in directories.difference(&wanted) {
            // It may have been deleted, which already ended the watch.
            let _ = watcher.unwatch(gone);
        }
        let mut watched = HashSet::new();
        let mut began = false;
        for directory in wanted {
            let is_watched = directories.contains(&directory) || {
                let begins = watcher
                    .watch(&directory, RecursiveMode::NonRecursive)
                    .is_ok();
                began |= begins;
                begins
            };
            if is_watched {
                watched.insert(directory);
            }
        }
        directories = watched;
        if began {
            // What changed in them until now went unseen.
            changed.store(true, Ordering::Relaxed);
        }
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
        // The watch begins when the system gets to it, and that is reported as a change.
        assert!(changed_soon(&watcher));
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
        assert!(changed_soon(&watcher));
        std::thread::sleep(Duration::from_millis(500));
        watcher.take_changed();
        fs::write(other.join("new.txt"), "").unwrap();
        assert!(changed_soon(&watcher));
        fs::write(watched.join("unseen.txt"), "").unwrap();
        std::thread::sleep(Duration::from_millis(500));
        assert!(!watcher.take_changed());

        let _ = fs::remove_dir_all(&root);
    }
}
