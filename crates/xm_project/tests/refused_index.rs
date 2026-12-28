//! A list of files whose folders the system does not watch, for the limit of open files. In a
//! program of its own: the limit is that of the whole process.
#![cfg(target_os = "macos")]

use std::path::PathBuf;
use std::time::{Duration, Instant};

use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};
use xm_project::{FileIndex, FolderWatcher, take_watch_limit};

/// How many folders `notify` watches in a process with that limit.
const MOST: usize = 256 / 12;

/// Whether `what` holds within a time in which the system has long got to it.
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
fn a_list_that_was_refused_is_watched_once_there_is_room() {
    let root = std::env::temp_dir().join(format!("xm_project-refused-{}", std::process::id()));
    std::fs::create_dir_all(root.join("project")).unwrap();
    std::fs::create_dir_all(root.join("added")).unwrap();
    let root = root.canonicalize().unwrap();
    let others = (0..MOST - 1).map(|number| root.join(format!("other-{number}")));
    let others: Vec<PathBuf> = others.collect();
    for folder in &others {
        std::fs::create_dir_all(folder).unwrap();
    }
    let mut watcher = FolderWatcher::new().unwrap();
    watcher.set_directories(others.iter().map(PathBuf::as_path));
    assert!(soon(|| watcher.take_changed()), "all of them are watched");
    // Not before: the system raises it when the first watch begins.
    let limit = Rlimit {
        current: Some(256),
        maximum: getrlimit(Resource::Nofile).maximum,
    };
    setrlimit(Resource::Nofile, limit).unwrap();

    // There is room for one more: the project, and not the folder that was added to it.
    let (project, added) = (root.join("project"), root.join("added"));
    std::fs::write(added.join("zero"), "").unwrap();
    let index = FileIndex::new(&project, false);
    let has = |name: &str| index.files().iter().any(|it| it.ends_with(name));
    // Another is not there, which is looked at often: nothing is listed for the one refused.
    index.set_folders(vec![added.clone(), root.join("missing")]);
    assert!(soon(|| has("added/zero") && index.is_refused()));
    assert!(take_watch_limit());
    // The project may have been watched later than it was listed.
    index.take_unheard();
    let version = index.version();
    std::fs::write(added.join("one"), "").unwrap();
    std::thread::sleep(Duration::from_secs(8));
    // One may have been on its way.
    let lists = index.version() - version;
    assert!(lists < 2, "listed {lists} times");
    // Still refused, it is listed when the user is back.
    index.look_again();
    assert!(soon(|| has("added/one")));
    assert!(index.is_refused() && !index.take_unheard());

    drop(watcher);
    assert!(soon(|| {
        index.look_again();
        std::thread::sleep(Duration::from_millis(500));
        !index.is_refused()
    }));
    assert!(index.take_unheard() && !index.take_unheard());
    std::fs::write(added.join("two"), "").unwrap();
    assert!(soon(|| has("added/two")));
    std::fs::remove_dir_all(&root).unwrap();
}
