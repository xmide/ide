//! Hearing that something changed in folders that no project shows: where a tool keeps what
//! is its own, as a `.git`.
//!
//! Each set of folders has a number, and what is told is only which numbers changed: nobody
//! here knows what the files in them mean. A folder counts whole, with those in it. A place
//! may also be a file, which is looked at every few seconds. What a tool writes there also
//! while it only looks is left out: see [`Quiet`].

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};

use crate::watch::note_limit;

/// How often the places are looked at, for what the system does not tell.
const LOOK_INTERVAL: Duration = Duration::from_secs(4);
/// How long a folder that the system refused to watch is left before it is asked again.
const REFUSED_INTERVAL: Duration = Duration::from_secs(60);

/// The folders and files of each number.
type Places = HashMap<u64, Vec<PathBuf>>;

/// Whether nothing is told of what is there: a path from the place it is in.
pub type Quiet = Arc<dyn Fn(&Path) -> bool + Send + Sync>;

/// Those that are there, by their real paths, which are those the system tells of.
type Seens = HashMap<u64, Vec<(PathBuf, Seen)>>;

/// How a place looks, to know when it is another.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Seen {
    is_folder: bool,
    made: Option<SystemTime>,
    /// When it was written and how long it is, of a file.
    written: Option<(SystemTime, u64)>,
}

/// Watches folders, on a thread of its own, as [`FolderWatcher`](crate::FolderWatcher)
/// does and for the same reason.
pub struct PlaceWatcher {
    /// Closing it, by dropping the watcher, ends the thread and the watch.
    wanted: Sender<Places>,
    state: Arc<Mutex<State>>,
}

#[derive(Default)]
struct State {
    watched: Seens,
    /// The numbers of those that have a folder that the system refused.
    refused: HashSet<u64>,
    changed: HashSet<u64>,
    quiet: HashMap<u64, Quiet>,
}

impl PlaceWatcher {
    /// Starts a watcher that watches nothing yet. Fails if the system refuses.
    pub fn new() -> notify::Result<Self> {
        let state = Arc::new(Mutex::new(State::default()));
        let told = state.clone();
        let watcher = notify::recommended_watcher(move |event| lock(&told).told(event))?;
        let (wanted, sets) = mpsc::channel();
        let kept = state.clone();
        thread::Builder::new()
            .name("xmide place watch".into())
            .spawn(move || watch_sets(watcher, &sets, &kept))
            .map_err(notify::Error::io)?;
        Ok(Self { wanted, state })
    }

    /// Watches these places from now on, and no others. One that is not there, or that the
    /// system refuses to watch, is tried again now and then. Does not wait for the system:
    /// the beginning of a watch is told as a change of its number, so that whoever looks
    /// then misses nothing. `quiet` has what is not told in the folders of a number.
    pub fn set(&self, places: HashMap<u64, Vec<PathBuf>>, quiet: HashMap<u64, Quiet>) {
        lock(&self.state).quiet = quiet;
        // The thread is there for as long as the watcher is.
        let _ = self.wanted.send(places);
    }

    /// The user is back: something may have changed in the folders that the system refuses to
    /// watch, so their numbers are among those that changed.
    pub fn look_again(&self) {
        lock(&self.state).look_again();
    }

    /// The numbers in whose folders something changed since this was last asked, in order.
    pub fn take_changed(&self) -> Vec<u64> {
        let changed = std::mem::take(&mut lock(&self.state).changed);
        let mut changed: Vec<u64> = changed.into_iter().collect();
        changed.sort_unstable();
        changed
    }
}

impl State {
    fn look_again(&mut self) {
        self.changed.extend(&self.refused);
    }

    fn told(&mut self, event: notify::Result<notify::Event>) {
        let paths = match event {
            // Reading is not a change.
            Ok(event) if matches!(event.kind, EventKind::Access(_)) => return,
            Ok(event) if !event.need_rescan() => event.paths,
            // Some were lost: any may have changed.
            _ => Vec::new(),
        };
        let is_told = |number: &u64, places: &[(PathBuf, Seen)]| {
            let quiet = self.quiet.get(number);
            let is_quiet = |inside: &Path| quiet.is_some_and(|quiet| quiet(inside));
            // One place may be in another, and was named by itself: the inner one says it.
            let is_told = |path: &PathBuf| {
                let its = places
                    .iter()
                    .filter_map(|(it, _)| path.strip_prefix(it).ok());
                let inner = its.min_by_key(|inside| inside.as_os_str().len());
                inner.is_some_and(|inside| !is_quiet(inside))
            };
            paths.is_empty() || paths.iter().any(is_told)
        };
        let changed = self
            .watched
            .iter()
            .filter(|(it, places)| is_told(it, places));
        let changed: Vec<u64> = changed.map(|(number, _)| *number).collect();
        self.changed.extend(changed);
    }
}

/// Keeps the system's watch on the last places that were asked for, and looks at them now
/// and then: for those that are files, and for folders that were not there, were made again
/// or were refused.
fn watch_sets(mut watcher: RecommendedWatcher, sets: &Receiver<Places>, state: &Mutex<State>) {
    let mut asked = Places::new();
    let mut folders: HashMap<PathBuf, Seen> = HashMap::new();
    let mut refused: HashMap<PathBuf, Instant> = HashMap::new();
    loop {
        match sets.recv_timeout(LOOK_INTERVAL) {
            Ok(places) => asked = sets.try_iter().last().unwrap_or(places),
            Err(RecvTimeoutError::Timeout) if asked.is_empty() => continue,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        let mut there: Seens = HashMap::new();
        for (number, places) in &asked {
            let mut its: Vec<_> = places.iter().filter_map(|it| look_at(it)).collect();
            its.sort();
            there.insert(*number, its);
        }
        let all = there.values().flatten();
        let all: HashMap<PathBuf, Seen> = all.filter(|(_, seen)| seen.is_folder).cloned().collect();
        folders.retain(|folder, seen| {
            let stays = all.get(folder) == Some(seen);
            if !stays {
                let _ = watcher.unwatch(folder);
            }
            stays
        });
        refused.retain(|folder, _| all.contains_key(folder));
        let mut begun = HashSet::new();
        for (folder, seen) in all {
            let is_early = |it: &Instant| it.elapsed() < REFUSED_INTERVAL;
            if folders.contains_key(&folder) || refused.get(&folder).is_some_and(is_early) {
                continue;
            }
            match watcher.watch(&folder, RecursiveMode::Recursive) {
                Ok(()) => {
                    refused.remove(&folder);
                    begun.insert(folder.clone());
                    folders.insert(folder, seen);
                }
                Err(error) => {
                    note_limit(&error);
                    if refused.insert(folder.clone(), Instant::now()).is_none() {
                        eprintln!("xmide: cannot watch {}: {error}", folder.display());
                    }
                }
            }
        }
        let mut state = lock(state);
        for (number, its) in &there {
            let before = state.watched.get(number).map_or(&[][..], Vec::as_slice);
            if before != &its[..] || its.iter().any(|(path, _)| begun.contains(path)) {
                state.changed.insert(*number);
            }
        }
        state.changed.retain(|number| there.contains_key(number));
        let is_refused = |its: &[(PathBuf, Seen)]| its.iter().any(|it| refused.contains_key(&it.0));
        let of_refused = there.iter().filter(|(_, its)| is_refused(its));
        state.refused = of_refused.map(|(number, _)| *number).collect();
        state.watched = there;
    }
}

/// The real path of what is at `path` and how it looks. `None` if nothing is there.
#[allow(
    clippy::disallowed_methods,
    reason = "places of this machine: nothing is watched on another"
)]
fn look_at(path: &Path) -> Option<(PathBuf, Seen)> {
    let real = path.canonicalize().ok()?;
    let about = real.metadata().ok()?;
    let is_folder = about.is_dir();
    let written = about.modified().ok().zip(Some(about.len()));
    let seen = Seen {
        is_folder,
        made: about.created().ok(),
        written: written.filter(|_| !is_folder),
    };
    Some((real, seen))
}

fn lock(state: &Mutex<State>) -> std::sync::MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{Duration, Instant};

    #[test]
    fn a_place_in_a_quiet_one_is_told() {
        let folder = Seen {
            is_folder: true,
            made: None,
            written: None,
        };
        let mut state = State::default();
        let places = ["/a", "/a/quiet/in"].map(|it| (PathBuf::from(it), folder));
        state.watched.insert(1, places.to_vec());
        let quiet: Quiet = Arc::new(|it| it.starts_with("quiet"));
        state.quiet.insert(1, quiet);
        let mut is_told = |path: &str| {
            let event = notify::Event::new(EventKind::Any).add_path(path.into());
            state.told(Ok(event));
            !std::mem::take(&mut state.changed).is_empty()
        };
        assert!(is_told("/a/x") && is_told("/a/quiet/in/x") && is_told("/a/quiet/in"));
        assert!(!is_told("/a/quiet/x") && !is_told("/a/quiet/in/quiet") && !is_told("/b"));
    }

    /// The numbers of the folders that are only written in to know what was told before.
    const MARKS: [u64; 2] = [10, 11];

    #[test]
    fn those_that_are_refused_may_have_changed_when_the_user_is_back() {
        let mut state = State::default();
        state.look_again();
        assert!(state.changed.is_empty());
        state.refused.insert(4);
        state.look_again();
        assert_eq!(state.changed, HashSet::from([4]));
    }

    #[test]
    fn the_numbers_whose_folders_changed_are_told() {
        let root = std::env::temp_dir().join(format!("xmide-places-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for folder in ["a/deep/er", "b", "both", "later"] {
            fs::create_dir_all(root.join(folder)).unwrap();
        }
        let mark = |number: u64| root.join(format!("mark-{number}"));
        MARKS
            .iter()
            .for_each(|it| fs::create_dir_all(mark(*it)).unwrap());
        let watcher = PlaceWatcher::new().unwrap();
        let told_until = |all: &[u64]| {
            let (start, mut told) = (Instant::now(), HashSet::new());
            while !all.iter().all(|it| told.contains(it)) {
                assert!(start.elapsed() < crate::PATIENCE, "{all:?}: {told:?}");
                thread::sleep(Duration::from_millis(10));
                told.extend(watcher.take_changed());
            }
            told
        };
        // The system tells in the order that things were done, as late as it likes: what was
        // done before has been told of when the next mark is, and there may be more of the same.
        // In turns, for there may also be more of the last mark.
        let marks = std::cell::RefCell::new(MARKS.into_iter().cycle());
        let until_mark = || {
            let next = marks.borrow_mut().next().unwrap();
            fs::write(mark(next).join("x"), "").unwrap();
            told_until(&[next])
        };
        let until = |expected: &[u64]| {
            let mut told = told_until(expected);
            told.extend(until_mark());
            let mut told: Vec<u64> = told.into_iter().collect();
            told.retain(|it| !MARKS.contains(it));
            told.sort_unstable();
            assert_eq!(told, expected);
        };
        let of = |folders: &[&str]| folders.iter().map(|it| root.join(it)).collect::<Vec<_>>();
        let mut places = Places::from([
            (1, of(&["a", "both"])),
            (2, of(&["b", "both"])),
            (3, of(&["gone"])),
        ]);
        places.extend(MARKS.map(|it| (it, vec![mark(it)])));
        // The watch of those there are has begun.
        let quiet: Quiet = Arc::new(|it| it.starts_with("deep/quiet"));
        // Only what is written in a mark is one, and not that it was made.
        let is_made: Quiet = Arc::new(|it| it.as_os_str().is_empty());
        let quiet = || {
            let marks = MARKS.map(|it| (it, is_made.clone()));
            HashMap::from([(1, quiet.clone()), marks[0].clone(), marks[1].clone()])
        };
        watcher.set(places.clone(), quiet());
        told_until(&MARKS);
        // macOS also tells a new watch of what was done just before it began, as of the folders
        // made above: at most twice, the second time with the first change after it. So it is over
        // with the second mark. Whoever looks does so once for nothing.
        MARKS.iter().for_each(|_| drop(until_mark()));
        fs::write(root.join("a/deep/er/x"), "").unwrap();
        until(&[1]);
        fs::write(root.join("both/x"), "").unwrap();
        until(&[1, 2]);
        // What is quiet there is not told, unless something else is written with it.
        fs::create_dir_all(root.join("a/deep/quiet/er")).unwrap();
        fs::write(root.join("a/deep/quiet/er/x"), "").unwrap();
        until(&[]);
        fs::write(root.join("a/deep/quiet/er/x"), "other").unwrap();
        fs::write(root.join("a/deep/quieter"), "").unwrap();
        until(&[1]);
        // Reading changes nothing, and neither does what is beside them.
        fs::read(root.join("both/x")).unwrap();
        fs::write(root.join("beside"), "").unwrap();
        until(&[]);
        // One comes to be, a folder and then a file, without being asked for again.
        fs::create_dir_all(root.join("gone")).unwrap();
        until(&[3]);
        fs::write(root.join("gone/x"), "").unwrap();
        until(&[3]);
        fs::remove_dir_all(root.join("gone")).unwrap();
        until(&[3]);
        fs::write(root.join("gone"), "one").unwrap();
        until(&[3]);
        fs::write(root.join("gone"), "another").unwrap();
        until(&[3]);
        places.remove(&1);
        places.remove(&3);
        places.insert(4, of(&["later"]));
        watcher.set(places, quiet());
        // They are watched from when the one that begins is told of.
        until(&[4]);
        fs::write(root.join("a/y"), "").unwrap();
        fs::remove_file(root.join("both/x")).unwrap();
        until(&[2]);
        let _ = fs::remove_dir_all(&root);
    }
}
