//! How many folders can be watched with the limit of open files an app has from the Dock. In a
//! program of its own: the limit is that of the whole process.
#![cfg(target_os = "macos")]

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};
use xm_project::{FolderWatcher, take_watch_limit};

const FOLDERS: usize = 300;

/// Whether `what` holds within a time in which the system has long got to it: it took over half
/// a minute while builds wrote their files (TASK-667).
fn soon(what: impl Fn() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(180);
    while Instant::now() < deadline {
        if what() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    false
}

#[test]
fn hundreds_of_folders_are_watched_once_the_limit_is_raised() {
    let root = std::env::temp_dir().join(format!("xm_project-open-files-{}", std::process::id()));
    let made = (0..FOLDERS).map(|number| root.join(format!("folder-{number}")));
    let made: Vec<PathBuf> = made.collect();
    for folder in &made {
        std::fs::create_dir_all(folder).unwrap();
    }
    let all = || made.iter().map(PathBuf::as_path);

    let maximum = getrlimit(Resource::Nofile).maximum;
    let from_the_dock = Rlimit {
        current: Some(256),
        maximum,
    };
    setrlimit(Resource::Nofile, from_the_dock).unwrap();
    let mut watcher = FolderWatcher::new().unwrap();
    watcher.set_directories(all());
    assert!(soon(take_watch_limit), "that some are not watched is said");
    drop(watcher);

    let raised = Some(maximum.map_or(10_240, |most| most.min(10_240)));
    assert_eq!(xm_process::raise_open_files(), raised);
    // Again changes nothing.
    assert_eq!(xm_process::raise_open_files(), raised);
    let mut watcher = FolderWatcher::new().unwrap();
    let begun = Instant::now();
    watcher.set_directories(all());
    assert!(soon(|| watcher.take_changed()), "the watch has begun");
    eprintln!("{FOLDERS} folders watched in {:?}", begun.elapsed());
    assert!(!take_watch_limit());
    // Making the folders may still be on its way to us.
    std::thread::sleep(Duration::from_millis(1000));
    watcher.take_changed();
    let write = |folder: &Path| std::fs::write(folder.join("new"), "").unwrap();
    for folder in [&made[0], &made[FOLDERS / 2], &made[FOLDERS - 1]] {
        write(folder);
        assert!(soon(|| watcher.take_changed()), "{}", folder.display());
        std::thread::sleep(Duration::from_millis(500));
        watcher.take_changed();
    }
    std::fs::remove_dir_all(&root).unwrap();
}
