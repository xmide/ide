//! Every file of the project, to find one by name.
//!
//! The [`Worktree`](crate::Worktree) only reads the directories someone looked into, which
//! is what a tree view needs. Finding a file by name needs them all, and a project can have
//! a great many, so a [`FileIndex`] lists them on a thread of its own and hands out the
//! list it has: whoever asks never waits for the disk.
//!
//! Files that git is told to ignore (`.gitignore` and the like) are left out unless asked
//! for: build output and downloaded dependencies are most of the files of many projects and
//! almost never what is looked for. The `ignore` crate knows those rules.
//!
//! The index keeps itself up to date. It watches the whole folder and, when a file or a
//! directory appears, goes or is renamed in a directory it listed, reads that directory again
//! and changes the list; all of it is read again only when the rules about what to list may
//! be others. What happens inside the directories it left out does not concern it, so a
//! build writing thousands of files there does not make it list anything. Nor is it told of
//! the user's own rules for all their projects, or of those in a folder above: they count
//! where something is read again.
//!
//! The system can take its time to begin a watch, over a minute on a busy Mac: one service there
//! begins those of all programs, one after the other. The list does not wait for that: without a
//! watch it is made once, and again when what happens is heard of.
//!
//! It also tells what changed ([`FileIndex::take_changes`]), for whoever keeps something about
//! the files: what is in one list and not in the other was created or deleted, and what the
//! system reports as written, and is in both, was changed.
//!
//! A project can have more folders than the first ([`FileIndex::set_folders`]): the same list
//! has the files of all, named as [`FileNames`] does.
//!
//! Besides the files to open, the index keeps the *entries*: every file and folder git does
//! not ignore, whether the ignored files are listed or not. That is what the folder is made
//! of as far as source goes, for whoever looks for something by name
//! ([`find_roots`](crate::find_roots)).

use std::collections::{HashMap, HashSet};
use std::fs::Metadata;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, Thread};
use std::time::{Duration, Instant, SystemTime};

use ignore::WalkBuilder;
use notify::event::ModifyKind;

use crate::excludes::Excludes;
use crate::names::{FileNames, is_of_added};
use crate::platform::is_changed_since;
use crate::watch::note_limit;
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};

/// How long the folder must be quiet before it is listed again: a checkout or a build
/// changes many files in a row, and one listing afterwards is enough.
const SETTLE_TIME: Duration = Duration::from_millis(200);

/// With more than this that came or went, the whole folder is listed again.
const MANY: usize = 1000;

/// How long a list waits for the watch that is asked for before it. Most begin in a few
/// milliseconds, and the folder is read only once then.
const WATCH_TIME: Duration = Duration::from_millis(200);

/// How often to look whether a folder of the project that was not there is back.
const MISSING_LOOK_INTERVAL: Duration = Duration::from_secs(2);

/// How often to ask again for the watch of a folder that the system refused.
const REFUSED_INTERVAL: Duration = Duration::from_secs(60);

/// What happened to a file or a folder of the project. Only a file is ever changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileChange {
    Created,
    Changed,
    Deleted,
}

/// Why a file is only listed because the ignored files are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HiddenBy {
    /// A `.gitignore` or another file of ignore rules names it, or a folder it is in.
    IgnoreFile,
    /// The `excludes` the index was given (`files.exclude`) match it.
    Exclude,
}

/// The files of a folder, listed in the background and kept up to date.
pub struct FileIndex {
    state: Arc<State>,
    /// The thread that lists, to wake it up. `None` for an index that is given its files.
    lister: Option<Thread>,
}

/// The system's watch on the folders.
#[derive(Default)]
struct Watch {
    /// `None` if the system refused it whole.
    watcher: Option<RecommendedWatcher>,
    /// Those that it watches.
    watched: HashSet<PathBuf>,
    /// Those that are there and it does not, for the system refused them.
    refused: HashSet<PathBuf>,
    /// The added ones that were not there.
    missing: Vec<PathBuf>,
}

/// Asks for the watch on a thread of its own each time: the answer can take long. For the thread
/// that lists.
struct Asking {
    /// `None` while it is being asked for.
    watch: Option<Watch>,
    /// It comes back here, and whether it watches one that it did not, or another is missing.
    answers: Receiver<(Watch, bool)>,
    sender: Sender<(Watch, bool)>,
    /// When it was asked for.
    since: SystemTime,
    /// A list did not wait for it: what happens since then is not told of.
    is_late: bool,
    /// The folders may be others than those that are being asked for.
    is_again: bool,
}

impl Asking {
    fn new() -> Self {
        let (sender, answers) = mpsc::channel();
        Self {
            watch: Some(Watch::default()),
            answers,
            sender,
            since: SystemTime::now(),
            is_late: false,
            is_again: false,
        }
    }

    /// Asks for the watch of the folders there are now. Wakes this thread when it is there.
    fn ask(&mut self, state: &Arc<State>) {
        let Some(mut watch) = self.watch.take() else {
            self.is_again = true;
            return;
        };
        if !self.is_late {
            self.since = SystemTime::now();
        }
        let (state, sender, lister) = (state.clone(), self.sender.clone(), thread::current());
        thread::spawn(move || {
            let is_other = state.watch_folders(&mut watch, &lister);
            // The index may be gone, and the watch goes with it.
            let _ = sender.send((watch, is_other));
            lister.unpark();
        });
    }

    /// Takes what was asked for, if it is there within `time`. If it is late, all is to be listed
    /// again when something is watched that was not, or is missing.
    fn take(&mut self, time: Duration, state: &State) {
        if self.watch.is_some() {
            return;
        }
        let Ok((watch, is_other)) = self.answers.recv_timeout(time) else {
            self.is_late = true;
            return;
        };
        self.watch = Some(watch);
        if self.is_late && is_other {
            state.touch_since(self.since);
            state.is_unheard.store(true, Ordering::Release);
            state.dirty.store(true, Ordering::Release);
        }
        // Until the others are watched too.
        self.is_late &= self.is_again;
        if std::mem::take(&mut self.is_again) {
            state.dirty.store(true, Ordering::Release);
        }
    }
}

/// The directories whose changes matter, as absolute paths.
#[derive(Default)]
struct Directories {
    /// Those the last list was read from.
    listed: HashSet<PathBuf>,
    /// While another list is made, other directories in which something came or went: they
    /// may be new, and read before it did.
    missed: Option<HashSet<PathBuf>>,
    /// The symbolic links the last list met. One is listed while there is a file where it
    /// leads, and only that file is told of when it comes or goes.
    links: HashSet<PathBuf>,
}

/// What the index, its thread and the watcher share.
struct State {
    root: PathBuf,
    /// The other folders of the project, with their real paths.
    added: Mutex<Arc<Vec<PathBuf>>>,
    /// One of the other folders was not there when they were last watched.
    is_missing_one: AtomicBool,
    /// The system refused to watch one of the folders.
    is_refused: AtomicBool,
    /// Files may have been written that nobody told of, since it was last asked.
    is_unheard: AtomicBool,
    include_ignored: AtomicBool,
    /// What the user leaves out by settings, as in a `.gitignore`: not listed, unless the
    /// ignored files are.
    excludes: Mutex<Arc<Vec<String>>>,
    /// The last list, replaced whole when a new one is ready.
    files: Mutex<Arc<Vec<String>>>,
    /// Of `files`, those listed only because the ignored files are, and why; replaced with
    /// `files`.
    hidden: Mutex<Arc<HashMap<String, HiddenBy>>>,
    /// The files and folders git does not ignore, replaced with `files`.
    entries: Mutex<Arc<Vec<String>>>,
    /// The directories that list was read from.
    directories: Mutex<Directories>,
    /// What the system said was changed in those directories since it was last looked at.
    touched: Mutex<HashSet<PathBuf>>,
    /// What happened to the entries since it was last asked.
    changes: Mutex<Vec<(PathBuf, FileChange)>>,
    /// How many times something was added to `changes`.
    changed: AtomicU64,
    /// How many lists were made so far.
    version: AtomicU64,
    /// What came or went since the listing in progress started, or since the last one.
    stale: Mutex<HashSet<PathBuf>>,
    /// The whole folder is to be listed again.
    dirty: AtomicBool,
    /// The index is gone: the thread is to end.
    stopped: AtomicBool,
    /// While a test holds it, the system does not get to beginning a watch.
    #[cfg(test)]
    busy: Mutex<()>,
}

impl FileIndex {
    /// Starts listing the files of `root`. The list is empty until the first listing is
    /// done ([`Self::version`] is then no longer zero).
    pub fn new(root: impl AsRef<Path>, include_ignored: bool) -> Self {
        Self::with_excludes(root, include_ignored, Vec::new())
    }

    /// The same, leaving out what `excludes` match (see [`Self::set_excludes`]).
    pub fn with_excludes(
        root: impl AsRef<Path>,
        include_ignored: bool,
        excludes: Vec<String>,
    ) -> Self {
        // The system reports changes with real paths; `root` may go through a link.
        let root = root.as_ref();
        let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
        Self::listing(Arc::new(State::new(root, include_ignored, excludes)))
    }

    fn listing(state: Arc<State>) -> Self {
        let listing = state.clone();
        let lister = thread::spawn(move || listing.keep_listing());
        Self {
            state,
            lister: Some(lister.thread().clone()),
        }
    }

    /// An index of `root` that lists nothing itself: its files are those it is given
    /// ([`Self::give`]). For a folder that is not on this machine's disk.
    pub fn given(root: impl AsRef<Path>) -> Self {
        let root = root.as_ref().to_path_buf();
        let state = Arc::new(State::new(root, false, Vec::new()));
        Self {
            state,
            lister: None,
        }
    }

    /// The files of an index made with [`Self::given`] are these from now on: paths from
    /// the root with `/`, sorted. Its entries are them and the folders they are in.
    /// What came and went since the list it had is told by [`Self::take_changes`]; a
    /// file whose text changed is not known of.
    pub fn give(&self, files: Vec<String>) {
        let mut entries: HashSet<&str> = files.iter().map(String::as_str).collect();
        for file in &files {
            let above =
                std::iter::successors(file.rsplit_once('/'), |(above, _)| above.rsplit_once('/'));
            entries.extend(above.map(|(above, _)| above));
        }
        let mut entries: Vec<String> = entries.into_iter().map(str::to_owned).collect();
        entries.sort();
        let before = std::mem::replace(&mut *lock(&self.state.entries), Arc::new(entries.clone()));
        *lock(&self.state.files) = Arc::new(files);
        // Not the first list: nothing came or went then.
        if self.state.version.fetch_add(1, Ordering::Release) == 0 {
            return;
        }
        let is_in = |list: &[String], entry: &String| list.binary_search(entry).is_ok();
        let root = &self.state.root;
        let gone = before.iter().filter(|entry| !is_in(&entries, entry));
        let new = entries.iter().filter(|entry| !is_in(&before, entry));
        let gone = gone.map(|entry| (root.join(entry), FileChange::Deleted));
        let changes: Vec<_> = gone
            .chain(new.map(|entry| (root.join(entry), FileChange::Created)))
            .collect();
        if !changes.is_empty() {
            lock(&self.state.changes).extend(changes);
            self.state.changed.fetch_add(1, Ordering::Release);
        }
    }

    /// The files as last listed, named as [`FileNames`] does, sorted. Cheap: the list is shared, not copied.
    pub fn files(&self) -> Arc<Vec<String>> {
        lock(&self.state.files).clone()
    }

    /// Of [`Self::files`], those listed only because the ignored files are, and why they would
    /// not be otherwise: empty unless they are listed. Replaced with the files.
    pub fn hidden(&self) -> Arc<HashMap<String, HiddenBy>> {
        lock(&self.state.hidden).clone()
    }

    /// The files and the folders of the project that git does not ignore, whether
    /// [`Self::files`] has the ignored ones or not: paths like those of the files, sorted.
    /// A `.git` is among them, file or folder, though nothing inside it is.
    pub fn entries(&self) -> Arc<Vec<String>> {
        lock(&self.state.entries).clone()
    }

    /// What happened to the files and folders git does not ignore since this was last asked,
    /// and since they were first listed: where each is, and what happened. Of a folder that
    /// comes or goes, what is in it too.
    pub fn take_changes(&self) -> Vec<(PathBuf, FileChange)> {
        std::mem::take(&mut lock(&self.state.changes))
    }

    /// A number that grows every time [`Self::take_changes`] has more to tell: what is in the
    /// project may be another. Not when a build writes files git ignores, nor when there is
    /// a new list of the same files. Zero until the first change after the first list.
    pub fn changed(&self) -> u64 {
        self.state.changed.load(Ordering::Acquire)
    }

    /// A number that grows every time [`Self::files`] and [`Self::entries`] have a new list
    /// to give. Zero until the first one.
    pub fn version(&self) -> u64 {
        self.state.version.load(Ordering::Acquire)
    }

    /// The folder being listed, as the system names it.
    pub fn root(&self) -> &Path {
        &self.state.root
    }

    pub fn includes_ignored(&self) -> bool {
        self.state.include_ignored.load(Ordering::Relaxed)
    }

    /// Leaves out the files and folders `excludes` match, patterns written as in a
    /// `.gitignore` from the root, as if git ignored them: in [`Self::files`] unless the
    /// ignored files are listed, and always in [`Self::entries`]. The list follows shortly.
    pub fn set_excludes(&self, excludes: Vec<String>) {
        let mut now = lock(&self.state.excludes);
        if **now != excludes {
            *now = Arc::new(excludes);
            drop(now);
            self.state.dirty.store(true, Ordering::Release);
            self.wake();
        }
    }

    /// The folders of the project other than the first, with their real paths. The list
    /// follows shortly. One that is not there has no files until it is back; calling this
    /// again looks for it at once.
    pub fn set_folders(&self, added: Vec<PathBuf>) {
        // An index that is given its files lists nothing.
        if self.lister.is_none() {
            return;
        }
        let mut now = lock(&self.state.added);
        let changed = **now != added;
        if changed {
            *now = Arc::new(added);
        }
        drop(now);
        if changed || self.state.is_missing_one.load(Ordering::Acquire) {
            self.state.dirty.store(true, Ordering::Release);
            self.wake();
        }
    }

    /// Whether the system refuses to watch one of the folders: what changes in it is not
    /// told by [`Self::take_changes`]. It is asked again now and then, and the list follows
    /// when it is watched.
    pub fn is_refused(&self) -> bool {
        self.state.is_refused.load(Ordering::Acquire)
    }

    /// Whether files may have been written since this was last asked that are not among
    /// [`Self::take_changes`], for nobody knows which: a folder that was refused is watched
    /// now, or the system lost notifications.
    pub fn take_unheard(&self) -> bool {
        self.state.is_unheard.swap(false, Ordering::AcqRel)
    }

    /// The user is back: if a folder is not watched it is asked for again now, and the files
    /// are listed again whether it is or not. The list follows shortly.
    pub fn look_again(&self) {
        if self.is_refused() {
            self.state.dirty.store(true, Ordering::Release);
            self.wake();
        }
    }

    /// Whether to list the files git ignores too. The list follows shortly.
    pub fn set_include_ignored(&self, include_ignored: bool) {
        let before = self
            .state
            .include_ignored
            .swap(include_ignored, Ordering::Relaxed);
        if before != include_ignored {
            self.state.dirty.store(true, Ordering::Release);
            self.wake();
        }
    }
}

impl FileIndex {
    /// Wakes the thread that lists, if there is one.
    fn wake(&self) {
        if let Some(lister) = &self.lister {
            lister.unpark();
        }
    }
}

impl Drop for FileIndex {
    fn drop(&mut self) {
        self.state.stopped.store(true, Ordering::Release);
        self.wake();
    }
}

impl State {
    fn new(root: PathBuf, include_ignored: bool, excludes: Vec<String>) -> Self {
        Self {
            root,
            added: Mutex::default(),
            is_missing_one: AtomicBool::new(false),
            is_refused: AtomicBool::new(false),
            is_unheard: AtomicBool::new(false),
            include_ignored: AtomicBool::new(include_ignored),
            excludes: Mutex::new(Arc::new(excludes)),
            files: Mutex::default(),
            hidden: Mutex::default(),
            entries: Mutex::default(),
            directories: Mutex::default(),
            touched: Mutex::default(),
            changes: Mutex::default(),
            changed: AtomicU64::new(0),
            version: AtomicU64::new(0),
            stale: Mutex::default(),
            dirty: AtomicBool::new(false),
            stopped: AtomicBool::new(false),
            #[cfg(test)]
            busy: Mutex::default(),
        }
    }

    /// What the thread does: list, if files may have come or gone, and note what changed;
    /// wait for a change, wait for things to settle, again.
    fn keep_listing(self: &Arc<Self>) {
        let stopped = || self.stopped.load(Ordering::Acquire);
        let mut listed = false;
        // The added folders that the list before this one had.
        let mut added: Arc<Vec<PathBuf>> = Arc::default();
        let mut asking = Asking::new();
        // When the folders that were refused were last asked for.
        let mut asked = Instant::now();
        while !stopped() {
            // Taken before the folder is read: what is touched from now on is for next time.
            let touched = std::mem::take(&mut *lock(&self.touched));
            let before = lock(&self.entries).clone();
            let added_before = added.clone();
            let stale = std::mem::take(&mut *lock(&self.stale));
            let is_folder = |path: &PathBuf| *path == self.root || added.contains(path);
            let all = self.dirty.swap(false, Ordering::AcqRel)
                || !listed
                || !stale.is_empty() && self.include_ignored.load(Ordering::Relaxed)
                || stale.len() > MANY
                || stale.iter().any(is_folder);
            if all || !stale.is_empty() {
                lock(&self.directories).missed = Some(HashSet::new());
                let listing = match all {
                    true => {
                        // Before they are read: what happens after is told.
                        asking.ask(self);
                        asking.take(WATCH_TIME, self);
                        asked = Instant::now();
                        self.list()
                    }
                    false => self.list_again(stale, &added),
                };
                let Some(listing) = listing else {
                    return;
                };
                added = listing.added;
                self.set_directories(listing.directories, listing.links);
                *lock(&self.hidden) = Arc::new(listing.hidden);
                *lock(&self.files) = Arc::new(listing.files);
                *lock(&self.entries) = Arc::new(listing.entries);
                self.version.fetch_add(1, Ordering::Release);
            }
            if listed {
                // The files of a folder that came to the project, or left it, are as they were.
                let stayed = |name: &str| {
                    let is_in =
                        |list: &[PathBuf]| list.iter().any(|it| Path::new(name).starts_with(it));
                    !is_of_added(name) || is_in(&added) && is_in(&added_before)
                };
                let names = self.names(&added);
                self.note_changes(&before, touched, &names, stayed);
            }
            listed = true;

            // `park` can return for no reason, so the flags are what counts.
            let quiet = || {
                !self.dirty.load(Ordering::Acquire)
                    && lock(&self.stale).is_empty()
                    && lock(&self.touched).is_empty()
            };
            while quiet() && !stopped() {
                asking.take(Duration::ZERO, self);
                let Some(watch) = &asking.watch else {
                    thread::park();
                    continue;
                };
                if !quiet() {
                    break;
                }
                let is_refused = !watch.refused.is_empty();
                match (watch.missing.is_empty(), is_refused) {
                    (true, false) => thread::park(),
                    (true, true) => {
                        thread::park_timeout(REFUSED_INTERVAL.saturating_sub(asked.elapsed()));
                    }
                    // Nothing says that it is back: its watch ended with it.
                    (false, _) => thread::park_timeout(MISSING_LOOK_INTERVAL),
                }
                if watch.missing.iter().any(|it| it.is_dir()) {
                    self.dirty.store(true, Ordering::Release);
                } else if is_refused && asked.elapsed() >= REFUSED_INTERVAL {
                    asked = Instant::now();
                    asking.ask(self);
                    // No list waits for this one.
                    asking.is_late = true;
                }
            }
            thread::sleep(SETTLE_TIME);
        }
    }

    /// The list was read from `listed`. If something came or went in one of them that was not
    /// known of, it may not be in the list: that directory is read again. Those that are left
    /// out, where a build may be writing, are not among them.
    fn set_directories(&self, listed: HashSet<PathBuf>, links: HashSet<PathBuf>) {
        let mut directories = lock(&self.directories);
        (directories.listed, directories.links) = (listed, links);
        let mut missed = directories.missed.take().unwrap_or_default();
        missed.retain(|it| directories.listed.contains(it));
        lock(&self.stale).extend(missed);
    }

    /// The system says that something happened. Whether the thread has something to do.
    fn told(&self, event: notify::Result<notify::Event>) -> bool {
        let mut directories = lock(&self.directories);
        let is_known = |path: &Path| is_listed(&directories.listed, path);
        let all = match &event {
            // Notifications were lost: better to look.
            Err(_) => true,
            // Only in some folders, when it says so. A build can be too much for the system to
            // tell, and nothing is listed where it writes.
            Ok(event) if event.need_rescan() => {
                let added = lock(&self.added);
                let is_inside = |path: &PathBuf| {
                    let mut folders = std::iter::once(&self.root).chain(&**added);
                    let is_one = folders.clone().any(|folder| folder == path);
                    !is_one && folders.any(|folder| path.starts_with(folder))
                };
                let says_rules = |path: &PathBuf| is_of_rules(path) && is_known(path);
                let paths = &event.paths;
                paths.is_empty() || !paths.iter().all(is_inside) || paths.iter().any(says_rules)
            }
            Ok(event) if !changes_a_file(&event.kind) => return false,
            // What they say may change the whole list, also written in place.
            Ok(event) => event.paths.iter().any(|path| {
                let of_git = path.ends_with(".git/info/exclude");
                let repository = path.ancestors().nth(3).filter(|_| of_git);
                is_of_rules(path) && is_known(path)
                    || repository.is_some_and(|it| {
                        directories.listed.contains(it) || directories.missed.is_some()
                    })
            }),
        };
        if all {
            self.dirty.store(true, Ordering::Release);
        }
        let Ok(event) = event else {
            self.is_unheard.store(true, Ordering::Release);
            return true;
        };
        let (is_lost, comes_or_goes) = (event.need_rescan(), changes_the_list(&event.kind));
        let (touched, others): (Vec<_>, Vec<_>) =
            event.paths.into_iter().partition(|path| is_known(path));
        if let Some(missed) = directories.missed.as_mut().filter(|_| comes_or_goes) {
            let added = lock(&self.added);
            missed.extend(others.into_iter().filter_map(|path| {
                // The folder itself, if that is what is told of.
                match is_lost || path == self.root || added.contains(&path) {
                    true => Some(path),
                    false => path.parent().map(Path::to_path_buf),
                }
            }));
        }
        drop(directories);
        // Listing again finds what came or went, and not what was written.
        if is_lost && (all || !touched.is_empty()) {
            self.is_unheard.store(true, Ordering::Release);
        }
        if touched.is_empty() {
            return all;
        }
        if comes_or_goes && !all {
            lock(&self.stale).extend(touched.iter().cloned());
        }
        lock(&self.touched).extend(touched);
        true
    }

    /// Counts the files that were written since then as changed, by the times each one has.
    fn touch_since(&self, since: SystemTime) {
        let files = lock(&self.files).clone();
        let paths = files.iter().map(|name| self.root.join(name));
        let written = paths.filter(|path| {
            let is_new = |about: &Metadata| is_changed_since(about, since);
            // A link may lead to another file now, or to one that was written.
            let own = path.symlink_metadata();
            own.is_ok_and(|own| {
                is_new(&own) || own.is_symlink() && path.metadata().is_ok_and(|it| is_new(&it))
            })
        });
        let written: Vec<PathBuf> = written.collect();
        lock(&self.touched).extend(written);
    }

    /// Notes what happened since the entries were `before`, for [`FileIndex::take_changes`].
    /// Only of those that `counts`.
    fn note_changes(
        &self,
        before: &[String],
        touched: HashSet<PathBuf>,
        names: &FileNames,
        counts: impl Fn(&str) -> bool,
    ) {
        let now = lock(&self.entries).clone();
        let is_in = |list: &[String], entry: &String| list.binary_search(entry).is_ok();
        let mut changes = Vec::new();
        for gone in before.iter().filter(|it| !is_in(&now, it) && counts(it)) {
            let path = self.root.join(gone);
            // Not one that only came to be ignored.
            if path.symlink_metadata().is_err() {
                changes.push((path, FileChange::Deleted));
            }
        }
        let new = now.iter().filter(|it| !is_in(before, it) && counts(it));
        changes.extend(new.map(|entry| (self.root.join(entry), FileChange::Created)));
        for path in touched {
            let stayed = names
                .name_of(&path)
                .is_some_and(|entry| is_in(before, &entry) && is_in(&now, &entry));
            if stayed && path.is_file() {
                changes.push((path, FileChange::Changed));
            }
        }
        if !changes.is_empty() {
            lock(&self.changes).extend(changes);
            self.changed.fetch_add(1, Ordering::Release);
        }
    }

    /// Reads the folder. `None` if the index was dropped meanwhile.
    fn list(&self) -> Option<Listing> {
        // The same for all of it: they may be set again meanwhile.
        let added = lock(&self.added).clone();
        let mut listing = self.walk(&added, true)?;
        if self.include_ignored.load(Ordering::Relaxed) {
            // The entries stay those git does not ignore; the files are all of them.
            let all = self.walk(&added, false)?;
            let excludes = self.excludes_of(&added, &lock(&self.excludes));
            let is_shown = |file: &String| listing.files.binary_search(file).is_ok();
            let extra = all.files.iter().filter(|file| !is_shown(file));
            listing.hidden = extra
                .map(|file| {
                    let path = self.root.join(file);
                    let why = match excludes.excludes(&path, false) {
                        true => HiddenBy::Exclude,
                        false => HiddenBy::IgnoreFile,
                    };
                    (file.clone(), why)
                })
                .collect();
            listing.files = all.files;
            listing.directories = all.directories;
        }
        Some(listing)
    }

    /// What [`Self::list`] would give without the ignored files, from the last list and from
    /// reading again only where something came or went: `stale`, none of which is a folder of
    /// the project. `added` are the other folders of that list. `None` if the index was
    /// dropped meanwhile.
    fn list_again(
        &self,
        mut stale: HashSet<PathBuf>,
        added: &Arc<Vec<PathBuf>>,
    ) -> Option<Listing> {
        let files = lock(&self.files).clone();
        let entries = lock(&self.entries).clone();
        let known = lock(&self.directories);
        let (mut directories, mut links) = (known.listed.clone(), known.links.clone());
        drop(known);
        let names = self.names(added);
        // The links whose file came or went.
        let is_listed = |path: &Path| {
            let name = names.name_of(path);
            name.is_some_and(|name| files.binary_search(&name).is_ok())
        };
        let changed = links
            .iter()
            .filter(|link| link.is_file() != is_listed(link));
        stale.extend(changed.cloned());
        self.add_as_spelled(&mut stale, &directories, &entries, &names);

        // What is in one that came or went goes with it.
        let is_inside = |path: &&PathBuf| path.ancestors().skip(1).any(|it| stale.contains(it));
        let outer = stale.iter().filter(|path| !is_inside(path)).cloned();
        let stale: HashSet<PathBuf> = outer.collect();
        let is_gone = |path: &PathBuf| path.ancestors().any(|it| stale.contains(it));
        if stale.iter().any(|path| directories.contains(path)) {
            directories.retain(|path| !is_gone(path));
        }
        links.retain(|path| !is_gone(path));
        let parents: HashSet<&Path> = stale.iter().filter_map(|path| path.parent()).collect();
        let parents = parents.into_iter().filter(|it| directories.contains(*it));
        let parents: Vec<PathBuf> = parents.map(Path::to_path_buf).collect();
        let gone = stale.iter().filter_map(|path| names.name_of(path));
        let gone: Vec<String> = gone.collect();
        let come = match parents.is_empty() {
            true => Listing::default(),
            false => self.walk_in(&parents, Some(stale), added, true)?,
        };
        directories.extend(come.directories);
        links.extend(come.links);
        Some(Listing {
            files: replaced(&files, &gone, come.files),
            entries: replaced(&entries, &gone, come.entries),
            hidden: HashMap::new(),
            directories,
            links,
            added: added.clone(),
        })
    }

    /// Adds to `stale` what is told of there by a name spelled in another way than it is on the
    /// disk, where the disk takes both for the same: the system tells what the program that did
    /// it said. So of the directories of what is told, what was listed (`entries`) and is not
    /// there goes, and what is there and was not listed may have come.
    fn add_as_spelled(
        &self,
        stale: &mut HashSet<PathBuf>,
        directories: &HashSet<PathBuf>,
        entries: &[String],
        names: &FileNames,
    ) {
        let mut told: HashMap<PathBuf, Vec<&PathBuf>> = HashMap::new();
        for path in &*stale {
            if let Some(parent) = path.parent().filter(|it| directories.contains(*it)) {
                told.entry(parent.to_owned()).or_default().push(path);
            }
        }
        let mut others = Vec::new();
        for (parent, told) in told {
            // One that cannot be read: what was told is what there is to know.
            let Ok(there) = std::fs::read_dir(&parent) else {
                continue;
            };
            let there: HashSet<PathBuf> = there.flatten().map(|entry| entry.path()).collect();
            let inside = match parent == self.root {
                true => Some(String::new()),
                false => names.name_of(&parent).map(|name| name + "/"),
            };
            let listed = inside.map(|inside| children(entries, &inside));
            let listed = listed.unwrap_or_default().into_iter();
            let listed: HashSet<PathBuf> = listed.map(|name| parent.join(name)).collect();
            others.extend(listed.difference(&there).cloned());
            let is_there = |path: &&PathBuf| path.symlink_metadata().is_ok();
            if told
                .into_iter()
                .filter(|it| !there.contains(*it))
                .any(|it| is_there(&it))
            {
                others.extend(there.difference(&listed).cloned());
            }
        }
        stale.extend(others);
    }

    fn names(&self, added: &[PathBuf]) -> FileNames {
        FileNames::new(&self.root, added.iter().map(PathBuf::as_path))
    }

    fn excludes_of(&self, added: &[PathBuf], patterns: &[String]) -> Excludes {
        let folders = std::iter::once(&self.root).chain(added);
        Excludes::in_folders(folders.map(PathBuf::as_path), patterns)
    }

    /// Watches the folders that are there, and no others: those that were refused are asked
    /// for again. Whether it watches one that it did not, or another is missing. What changes
    /// wakes up `lister`. Only for [`Asking`].
    fn watch_folders(self: &Arc<Self>, watch: &mut Watch, lister: &Thread) -> bool {
        let added = lock(&self.added).clone();
        #[cfg(test)]
        let _busy = lock(&self.busy);
        let (there, missing) = added.iter().cloned().partition(|folder| folder.is_dir());
        let mut there: Vec<PathBuf> = there;
        there.insert(0, self.root.clone());
        let mut is_other = watch.missing != missing;
        watch.missing = missing;
        let is_missing_one = !watch.missing.is_empty();
        self.is_missing_one.store(is_missing_one, Ordering::Release);
        let refused = std::mem::take(&mut watch.refused);
        if watch.watcher.is_none() {
            watch.watcher = self.watcher(lister).inspect_err(note_limit).ok();
        }
        let Some(watcher) = &mut watch.watcher else {
            watch.refused = there.into_iter().collect();
            self.is_refused.store(true, Ordering::Release);
            return is_other;
        };
        watch.watched.retain(|folder| {
            let stays = there.contains(folder);
            if !stays {
                let _ = watcher.unwatch(folder);
            }
            stays
        });
        for folder in there {
            if watch.watched.contains(&folder) {
                continue;
            }
            match watcher.watch(&folder, RecursiveMode::Recursive) {
                Ok(()) => {
                    is_other = true;
                    if refused.contains(&folder) {
                        self.is_unheard.store(true, Ordering::Release);
                    }
                    watch.watched.insert(folder);
                }
                Err(error) => {
                    note_limit(&error);
                    watch.refused.insert(folder);
                }
            }
        }
        let is_refused = !watch.refused.is_empty();
        self.is_refused.store(is_refused, Ordering::Release);
        is_other
    }

    /// Goes through the folders, following git's rules about what to ignore or not. `None`
    /// if the index was dropped meanwhile.
    fn walk(&self, added: &Arc<Vec<PathBuf>>, rules: bool) -> Option<Listing> {
        let folders = std::iter::once(&self.root).chain(&**added);
        let folders: Vec<PathBuf> = folders.cloned().collect();
        let mut listing = self.walk_in(&folders, None, added, rules)?;
        // Also one that is not there: that it comes back matters.
        listing.directories.extend(folders);
        listing.added = added.clone();
        Some(listing)
    }

    /// What is in `folders`, of the project; with `only`, those directly in them that are
    /// there, and what is in those.
    fn walk_in(
        &self,
        folders: &[PathBuf],
        only: Option<HashSet<PathBuf>>,
        added: &[PathBuf],
        rules: bool,
    ) -> Option<Listing> {
        let Some((first, others)) = folders.split_first() else {
            return Some(Listing::default());
        };
        let patterns = lock(&self.excludes).clone();
        let no_patterns = Vec::new();
        let patterns = if rules {
            patterns.as_slice()
        } else {
            &no_patterns
        };
        let excludes = self.excludes_of(added, patterns);
        let names = self.names(added);
        let mut listing = Listing::default();
        let mut walk = WalkBuilder::new(first);
        for folder in others {
            walk.add(folder);
        }
        walk.hidden(false) // files starting with a dot are files like any other
            .parents(rules)
            .ignore(rules)
            .git_ignore(rules)
            .git_global(rules)
            .git_exclude(rules)
            // A `.gitignore` says what is not source, in a git repository or not.
            .require_git(false)
            // What git keeps for itself is never something to open: a `.git` is seen, so
            // that it can be known to be there, and not entered.
            .filter_entry(move |entry| {
                if let Some(only) = only.as_ref().filter(|_| entry.depth() == 1)
                    && !only.contains(entry.path())
                {
                    return false;
                }
                let is_dir = entry.file_type().is_some_and(|kind| kind.is_dir());
                !is_git(entry.path().parent()) && !excludes.excludes(entry.path(), is_dir)
            });

        // Entries that cannot be read (no permission, gone meanwhile) are left out.
        for entry in walk.build().flatten() {
            if self.stopped.load(Ordering::Acquire) {
                return None;
            }
            let path = entry.path();
            if entry.depth() == 0 {
                continue;
            }
            let Some(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_symlink() {
                listing.links.insert(path.to_path_buf());
            }
            // The second case is a link to a file.
            let (is_directory, is_file) = (kind.is_dir(), kind.is_file() || path.is_file());
            if !is_directory && !is_file {
                continue;
            }
            // A name that is not Unicode cannot be shown or typed, so it is not listed.
            let name = path.to_str().and_then(|_| names.name_of(path));
            if is_git(Some(path)) {
                // Not a file to open, nor a directory whose changes matter.
            } else if is_directory {
                listing.directories.insert(path.to_path_buf());
            } else {
                listing.files.extend(name.clone());
            }
            listing.entries.extend(name);
        }
        listing.files.sort_unstable();
        listing.entries.sort_unstable();
        Some(listing)
    }

    /// Hears from the system what changes; what matters wakes up `lister`.
    fn watcher(self: &Arc<Self>, lister: &Thread) -> notify::Result<RecommendedWatcher> {
        let (state, lister) = (self.clone(), lister.clone());
        notify::recommended_watcher(move |event| {
            if state.told(event) {
                lister.unpark();
            }
        })
    }
}

/// What one reading of the folder found.
#[derive(Default)]
struct Listing {
    /// The files to open.
    files: Vec<String>,
    /// Those listed only because the ignored files are, and why.
    hidden: HashMap<String, HiddenBy>,
    /// The files and the folders, a `.git` included.
    entries: Vec<String>,
    /// The directories that were read, as absolute paths.
    directories: HashSet<PathBuf>,
    /// The symbolic links that were met, wherever they lead.
    links: HashSet<PathBuf>,
    /// The folders other than the first.
    added: Arc<Vec<PathBuf>>,
}

/// The names of what is directly in the folder whose files start with `inside`, of `names`,
/// which are sorted. Goes past what is deeper without looking at each.
fn children<'a>(names: &'a [String], inside: &str) -> Vec<&'a str> {
    let mut children = Vec::new();
    let mut at = names.partition_point(|it| it.as_str() < inside);
    while let Some(rest) = names.get(at).and_then(|it| it.strip_prefix(inside)) {
        let Some(end) = rest.find('/') else {
            children.push(rest);
            at += 1;
            continue;
        };
        // Nothing before the first: the files of an added folder, whose names are paths.
        if end > 0 {
            children.push(&rest[..end]);
        }
        // `0` comes right after `/`.
        let past = format!("{inside}{}0", &rest[..end]);
        at += names[at..].partition_point(|it| *it < past);
    }
    children
}

/// `names`, which are sorted, without `gone` and all that is in them, and with `come`.
fn replaced(names: &[String], gone: &[String], come: Vec<String>) -> Vec<String> {
    let mut left_out = Vec::new();
    for name in gone {
        let at = names.partition_point(|it| it < name);
        if names.get(at) == Some(name) {
            left_out.push(at..at + 1);
        }
        // Not next to it: `a-b` is between `a` and `a/b`.
        let inside = format!("{name}/");
        let start = names.partition_point(|it| *it < inside);
        let inside = names[start..].partition_point(|it| it.starts_with(&inside));
        left_out.push(start..start + inside);
    }
    left_out.sort_unstable_by_key(|range| (range.start, range.end));
    let mut all = Vec::with_capacity(names.len() + come.len());
    let mut from = 0;
    for range in left_out {
        all.extend_from_slice(&names[from..range.start]);
        from = range.end;
    }
    all.extend_from_slice(&names[from..]);
    all.extend(come);
    // Two sorted parts, which it finds.
    all.sort();
    all
}

/// Whether what is in the file or the folder at `path` says what git ignores.
fn is_of_rules(path: &Path) -> bool {
    let name = path.file_name();
    name.is_some_and(|name| name == ".gitignore" || name == ".ignore" || name == ".git")
}

/// Whether `path` is where git keeps what is its own.
fn is_git(path: Option<&Path>) -> bool {
    path.and_then(Path::file_name)
        .is_some_and(|name| name == ".git")
}

/// Whether this kind of change is to what there is, or to what a file says.
fn changes_a_file(kind: &EventKind) -> bool {
    let only_about = matches!(
        kind,
        EventKind::Access(_) | EventKind::Modify(ModifyKind::Metadata(_))
    );
    !only_about
}

/// Whether this kind of change can add a file to the list or take one off. Reading a file
/// or writing into it cannot.
fn changes_the_list(kind: &EventKind) -> bool {
    let cannot = matches!(
        kind,
        EventKind::Access(_) | EventKind::Modify(ModifyKind::Data(_) | ModifyKind::Metadata(_))
    );
    !cannot
}

/// Whether `path` is, or is directly in, one of the directories the list was read from.
fn is_listed(directories: &HashSet<PathBuf>, path: &Path) -> bool {
    directories.contains(path)
        || path
            .parent()
            .is_some_and(|parent| directories.contains(parent))
}

/// Locks, whatever happened to another thread while it held the lock: what is kept under
/// these locks is replaced whole, so it is never left half written.
fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::Instant;

    /// A folder in the system's temporary directory with these files, deleted when dropped.
    struct TestFolder(PathBuf);

    impl TestFolder {
        fn new(name: &str, files: &[(&str, &str)]) -> Self {
            let folder = std::env::temp_dir().join(format!("xmide-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&folder);
            let folder = Self(folder);
            for (file, text) in files {
                folder.write(file, text);
            }
            folder
        }

        fn write(&self, file: &str, text: &str) {
            let path = self.0.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
    }

    impl Drop for TestFolder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// Waits until the index lists exactly `expected`. The listing and the system's
    /// notifications take the time they take; this gives them a while.
    fn expect_files(index: &FileIndex, expected: &[&str]) {
        let start = Instant::now();
        while start.elapsed() < crate::PATIENCE {
            if index.version() > 0 && *index.files() == expected {
                return;
            }
            thread::sleep(Duration::from_millis(20));
        }
        panic!("the index lists {:?}", index.files());
    }

    const PROJECT: &[(&str, &str)] = &[
        (".gitignore", "target/\n*.log\n"),
        (".git/config", ""),
        (".github/workflows/ci.yml", ""),
        ("src/main.rs", ""),
        ("src/ui/panel.rs", ""),
        ("src/ui/.gitignore", "generated.rs\n"),
        ("src/ui/generated.rs", ""),
        ("target/debug/xmide", ""),
        ("build.log", ""),
        ("readme.md", ""),
    ];

    #[test]
    fn the_files_of_the_folder_are_listed_without_those_git_ignores() {
        let folder = TestFolder::new("index-list", PROJECT);
        let index = FileIndex::new(&folder.0, false);
        // Hidden files are files; what is in `.git` is not listed, ignored or not.
        let listed = [
            ".github/workflows/ci.yml",
            ".gitignore",
            "readme.md",
            "src/main.rs",
            "src/ui/.gitignore",
            "src/ui/panel.rs",
        ];
        expect_files(&index, &listed);

        index.set_include_ignored(true);
        assert!(index.includes_ignored());
        let all = [
            ".github/workflows/ci.yml",
            ".gitignore",
            "build.log",
            "readme.md",
            "src/main.rs",
            "src/ui/.gitignore",
            "src/ui/generated.rs",
            "src/ui/panel.rs",
            "target/debug/xmide",
        ];
        expect_files(&index, &all);
        index.set_include_ignored(false);
        expect_files(&index, &listed);
    }

    #[test]
    fn the_entries_are_what_git_does_not_ignore_folders_included() {
        let folder = TestFolder::new("index-entries", PROJECT);
        let index = FileIndex::new(&folder.0, false);
        let entries = [
            ".git",
            ".github",
            ".github/workflows",
            ".github/workflows/ci.yml",
            ".gitignore",
            "readme.md",
            "src",
            "src/main.rs",
            "src/ui",
            "src/ui/.gitignore",
            "src/ui/panel.rs",
        ];
        let files = [
            ".github/workflows/ci.yml",
            ".gitignore",
            "readme.md",
            "src/main.rs",
            "src/ui/.gitignore",
            "src/ui/panel.rs",
        ];
        expect_files(&index, &files);
        assert_eq!(*index.entries(), entries);

        // Listing the ignored files does not make them entries.
        index.set_include_ignored(true);
        let start = Instant::now();
        while !index.files().iter().any(|file| file == "build.log") {
            assert!(start.elapsed() < crate::PATIENCE);
            thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(*index.entries(), entries);
    }

    #[test]
    fn folders_come_to_the_list_and_leave_it() {
        let folder = TestFolder::new("index-first", &[("a.txt", ""), ("skip/b.txt", "")]);
        let other = [(".gitignore", "*.log\n"), ("c.txt", ""), ("skip/d.txt", "")];
        let other = TestFolder::new("index-other", &other);
        let place = other.0.canonicalize().unwrap();
        let named = |name: &str| format!("{}/{name}", place.display());
        let index = FileIndex::with_excludes(&folder.0, false, vec!["/skip".into()]);
        expect_files(&index, &["a.txt"]);

        // Those of the other come by their whole path, without what is left out in each.
        index.set_folders(vec![place.clone()]);
        let (ignore, c) = (named(".gitignore"), named("c.txt"));
        expect_files(&index, &[&ignore, &c, "a.txt"]);
        // They were there: nothing happened to them.
        assert_eq!(index.take_changes(), []);

        // It is watched as the first is.
        other.write("e.txt", "");
        other.write("f.log", "");
        let e = named("e.txt");
        expect_files(&index, &[&ignore, &c, &e, "a.txt"]);
        let start = Instant::now();
        let mut changes = Vec::new();
        while changes.is_empty() && start.elapsed() < crate::PATIENCE {
            changes.extend(index.take_changes());
            thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(changes, [(place.join("e.txt"), FileChange::Created)]);

        index.set_folders(Vec::new());
        expect_files(&index, &["a.txt"]);
        assert_eq!(index.take_changes(), []);

        // One that is not there yet is listed once it is, and once it is back.
        let late = place.join("late");
        index.set_folders(vec![late.clone()]);
        for _ in 0..2 {
            expect_files(&index, &["a.txt"]);
            other.write("late/g.txt", "");
            expect_files(&index, &[&named("late/g.txt"), "a.txt"]);
            fs::remove_dir_all(&late).unwrap();
        }
        expect_files(&index, &["a.txt"]);
    }

    #[test]
    fn what_the_settings_exclude_is_left_out_as_if_git_ignored_it() {
        let folder = TestFolder::new("index-excludes", PROJECT);
        let excludes = vec!["src/ui/".to_string(), "*.md".into(), "!readme.md".into()];
        let index = FileIndex::with_excludes(&folder.0, false, excludes);
        let listed = [
            ".github/workflows/ci.yml",
            ".gitignore",
            "readme.md",
            "src/main.rs",
        ];
        expect_files(&index, &listed);
        assert!(
            !index
                .entries()
                .iter()
                .any(|entry| entry.starts_with("src/ui"))
        );

        // With the ignored files, all of them; the entries stay without.
        index.set_include_ignored(true);
        let start = Instant::now();
        while !index.files().iter().any(|file| file == "src/ui/panel.rs") {
            assert!(start.elapsed() < crate::PATIENCE);
            thread::sleep(Duration::from_millis(20));
        }
        assert!(
            !index
                .entries()
                .iter()
                .any(|entry| entry.starts_with("src/ui"))
        );
        index.set_include_ignored(false);

        // Why each extra file is listed.
        index.set_include_ignored(true);
        let start = Instant::now();
        while !index.files().iter().any(|file| file == "build.log") {
            assert!(start.elapsed() < crate::PATIENCE);
            thread::sleep(Duration::from_millis(20));
        }
        let hidden = index.hidden();
        let mut hidden: Vec<_> = hidden
            .iter()
            .map(|(file, why)| (file.as_str(), *why))
            .collect();
        hidden.sort_unstable_by_key(|(file, _)| *file);
        let expected = [
            ("build.log", HiddenBy::IgnoreFile),
            ("src/ui/.gitignore", HiddenBy::Exclude),
            ("src/ui/generated.rs", HiddenBy::Exclude),
            ("src/ui/panel.rs", HiddenBy::Exclude),
            ("target/debug/xmide", HiddenBy::IgnoreFile),
        ];
        assert_eq!(hidden, expected);
        index.set_include_ignored(false);

        // Changed: listed again.
        index.set_excludes(vec![".github".into(), "readme.md".into()]);
        expect_files(
            &index,
            &[
                ".gitignore",
                "src/main.rs",
                "src/ui/.gitignore",
                "src/ui/panel.rs",
            ],
        );
    }

    #[test]
    fn the_list_follows_the_folder() {
        let folder = TestFolder::new("index-follow", &[("src/main.rs", ""), ("notes.txt", "")]);
        let index = FileIndex::new(&folder.0, false);
        expect_files(&index, &["notes.txt", "src/main.rs"]);

        // A file in a directory that was there, and one in a new directory.
        folder.write("src/lib.rs", "");
        folder.write("docs/guide/intro.md", "");
        expect_files(
            &index,
            &[
                "docs/guide/intro.md",
                "notes.txt",
                "src/lib.rs",
                "src/main.rs",
            ],
        );
        fs::remove_file(folder.0.join("notes.txt")).unwrap();
        fs::rename(folder.0.join("src/lib.rs"), folder.0.join("src/library.rs")).unwrap();
        fs::remove_dir_all(folder.0.join("docs")).unwrap();
        expect_files(&index, &["src/library.rs", "src/main.rs"]);

        // New rules about what to ignore are followed too.
        folder.write(".gitignore", "library.rs\n");
        expect_files(&index, &[".gitignore", "src/main.rs"]);
    }

    #[test]
    fn what_changed_since_it_was_last_asked_is_told() {
        use FileChange::{Changed, Created, Deleted};

        let folder = TestFolder::new("index-changes", PROJECT);
        let index = FileIndex::new(&folder.0, false);
        let files = [
            ".github/workflows/ci.yml",
            ".gitignore",
            "readme.md",
            "src/main.rs",
            "src/ui/.gitignore",
            "src/ui/panel.rs",
        ];
        expect_files(&index, &files);
        // What made the folder may still be on its way to us.
        thread::sleep(Duration::from_millis(1000));
        index.take_changes();

        // Waits until everything of `expected` was told, and gives back all that was.
        let told = |expected: &[(&str, FileChange)]| {
            let start = Instant::now();
            let mut told: Vec<(String, FileChange)> = Vec::new();
            let is_told = |told: &[(String, FileChange)]| {
                let mut expected = expected.iter();
                expected.all(|(path, change)| told.contains(&(path.to_string(), *change)))
            };
            while !is_told(&told) {
                assert!(start.elapsed() < crate::PATIENCE, "told {told:?}");
                thread::sleep(Duration::from_millis(20));
                for (path, change) in index.take_changes() {
                    let path = path.strip_prefix(index.root()).unwrap();
                    told.push((path.to_str().unwrap().replace('\\', "/"), change));
                }
            }
            told
        };
        // Written into, with one that git ignores, which is not told.
        folder.write("target/debug/xmide", "new");
        folder.write("readme.md", "new");
        assert_eq!(
            told(&[("readme.md", Changed)]),
            [("readme.md".into(), Changed)]
        );
        folder.write("src/new.rs", "");
        told(&[("src/new.rs", Created)]);
        fs::remove_file(folder.0.join("src/new.rs")).unwrap();
        told(&[("src/new.rs", Deleted)]);
        // A folder goes with what is in it.
        fs::rename(folder.0.join("src/ui"), folder.0.join("src/view")).unwrap();
        told(&[
            ("src/ui", Deleted),
            ("src/ui/panel.rs", Deleted),
            ("src/view", Created),
            ("src/view/panel.rs", Created),
        ]);
        // Replaced by another, as many programs save.
        folder.write("other.tmp", "newer");
        fs::rename(folder.0.join("other.tmp"), folder.0.join("readme.md")).unwrap();
        told(&[("readme.md", Changed)]);
    }

    #[test]
    fn changes_are_counted_without_those_git_ignores() {
        let folder = TestFolder::new(
            "index-changed",
            &[(".gitignore", "target/\n"), ("a.rs", "")],
        );
        let index = FileIndex::new(&folder.0, false);
        expect_files(&index, &[".gitignore", "a.rs"]);
        // What made the folder may still be on its way to us.
        thread::sleep(Duration::from_millis(1000));

        // A build, the first of which makes its folder, and another list of the same.
        let before = index.changed();
        folder.write("target/debug/a", "built");
        folder.write("target/debug/a", "built again");
        index.set_include_ignored(true);
        expect_files(&index, &[".gitignore", "a.rs", "target/debug/a"]);
        thread::sleep(Duration::from_millis(1000));
        assert_eq!(index.changed(), before);

        folder.write("a.rs", "changed in place");
        let start = Instant::now();
        while index.changed() == before {
            assert!(start.elapsed() < crate::PATIENCE);
            thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn what_comes_to_a_new_folder_while_it_is_listed_is_not_missed() {
        use notify::event::CreateKind;
        // Its own thread does not list: each step is taken here.
        let folder = TestFolder::new("index-missed", &[(".gitignore", "target/\n")]);
        let index = FileIndex::given(folder.0.canonicalize().unwrap());
        let state = &index.state;
        let come = |file: &str| {
            folder.write(file, "");
            let event = notify::Event::new(EventKind::Create(CreateKind::File));
            state.told(Ok(event.add_path(state.root.join(file))));
        };
        let start = || lock(&state.directories).missed = Some(HashSet::new());
        let is_stale = || !std::mem::take(&mut *lock(&state.stale)).is_empty();
        start();
        let listing = state.list().unwrap();
        state.set_directories(listing.directories, listing.links);
        assert!(!is_stale());

        // A folder that is new since then is read, and then a file comes to it.
        folder.write("new/a.rs", "");
        start();
        let listing = state.list().unwrap();
        come("new/b.rs");
        assert!(!is_stale());
        state.set_directories(listing.directories, listing.links);
        assert!(is_stale());

        // Not for what a build writes meanwhile, nor for what comes to it later.
        start();
        let listing = state.list().unwrap();
        come("target/debug/a");
        state.set_directories(listing.directories, listing.links);
        assert!(!is_stale());
        come("target/debug/b");
        assert!(!is_stale());
    }

    /// Many things that come and go at random: what is read again gives the same as reading
    /// everything, and nothing says that everything is to be read.
    #[cfg(unix)]
    #[test]
    fn reading_again_what_changed_gives_the_same_as_reading_all() {
        use notify::event::CreateKind;
        let folder = TestFolder::new("index-again", PROJECT);
        let other = [(".gitignore", "*.log\n"), ("a/b.txt", "")];
        let other = TestFolder::new("index-again-other", &other);
        let index = FileIndex::given(folder.0.canonicalize().unwrap());
        let state = &index.state;
        let added = Arc::new(vec![other.0.canonicalize().unwrap()]);
        *lock(&state.added) = added.clone();
        *lock(&state.excludes) = Arc::new(vec!["/src/left".into(), "*.tmp".into()]);
        let install = |listing: Listing| {
            state.set_directories(listing.directories, listing.links);
            *lock(&state.files) = Arc::new(listing.files);
            *lock(&state.entries) = Arc::new(listing.entries);
        };
        install(state.list().unwrap());

        let mut seed = 7u64;
        let mut random = |below: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            (seed >> 33) as usize % below
        };
        let parts = [
            "src",
            "ui",
            "a",
            "a-b",
            "a.b",
            "left",
            "target",
            "x.rs",
            "y.log",
            "z.tmp",
            "generated.rs",
        ];
        // Where the links lead: a file that comes and goes.
        let linked = state.root.join("linked.txt");
        for step in 0..600 {
            // Some at once, as one group of what the system tells.
            for _ in 0..=random(3) {
                let mut place = |depth: usize| {
                    let root = [&state.root, &added[0]][random(4) / 3];
                    let depth = 1 + random(depth);
                    (0..depth).fold(root.clone(), |path, _| {
                        path.join(parts[random(parts.len())])
                    })
                };
                let (path, to) = (place(4), place(3));
                let mut told = vec![path.clone()];
                let is_link = |path: &Path| path.symlink_metadata().is_ok_and(|it| it.is_symlink());
                match random(7) {
                    0 | 1 => {
                        // With the folders above that are not there, each told.
                        let above = path.ancestors().skip(1);
                        told.extend(above.take_while(|it| !it.exists()).map(Path::to_path_buf));
                        let is_free = !path.is_dir() && !is_link(&path);
                        if fs::create_dir_all(path.parent().unwrap()).is_ok() && is_free {
                            fs::write(&path, "").unwrap();
                        }
                    }
                    5 => {
                        let above = path.ancestors().skip(1);
                        told.extend(above.take_while(|it| !it.exists()).map(Path::to_path_buf));
                        let _ = fs::create_dir_all(path.parent().unwrap());
                        let _ = std::os::unix::fs::symlink(&linked, &path);
                    }
                    6 => {
                        told = vec![linked.clone()];
                        if fs::remove_file(&linked).is_err() {
                            fs::write(&linked, "").unwrap();
                        }
                    }
                    2 => {
                        let above = path.ancestors().take_while(|it| !it.exists());
                        told = above.map(Path::to_path_buf).collect();
                        let _ = fs::create_dir_all(&path);
                    }
                    3 if path.is_dir() => fs::remove_dir_all(&path).unwrap(),
                    3 => drop(fs::remove_file(&path)),
                    _ => {
                        let _ = fs::rename(&path, &to);
                        told.push(to);
                    }
                }
                for path in told {
                    let event = notify::Event::new(EventKind::Create(CreateKind::Any));
                    state.told(Ok(event.add_path(path)));
                }
            }
            assert!(!state.dirty.load(Ordering::Acquire));
            let stale = std::mem::take(&mut *lock(&state.stale));
            let again = state.list_again(stale, &added).unwrap();
            let all = state.list().unwrap();
            assert_eq!(again.files, all.files, "step {step}");
            assert_eq!(again.entries, all.entries, "step {step}");
            assert_eq!(again.directories, all.directories, "step {step}");
            assert_eq!(again.links, all.links, "step {step}");
            install(again);
        }

        // The rules changed, or notifications were lost: everything.
        for event in [
            notify::Event::new(EventKind::Modify(ModifyKind::Any))
                .add_path(state.root.join("src/ui/.gitignore")),
            notify::Event::new(EventKind::Modify(ModifyKind::Any))
                .add_path(state.root.join(".git/info/exclude")),
            notify::Event::new(EventKind::Other).set_flag(notify::event::Flag::Rescan),
            notify::Event::new(EventKind::Other)
                .set_flag(notify::event::Flag::Rescan)
                .add_path("/".into()),
        ] {
            fs::create_dir_all(state.root.join("src/ui")).unwrap();
            install(state.list().unwrap());
            assert!(state.told(Ok(event)));
            assert!(state.dirty.swap(false, Ordering::AcqRel));
        }
        let lost = notify::Event::new(EventKind::Other).set_flag(notify::event::Flag::Rescan);
        let lost = lost.add_path(state.root.join("target/debug/deps"));
        assert!(!state.told(Ok(lost)), "nothing is listed there");
    }

    #[test]
    fn where_notifications_were_lost_files_may_have_been_written() {
        use notify::event::{DataChange, Flag};
        let folder = TestFolder::new("index-lost", &[("in/a.txt", ""), ("target/b.txt", "")]);
        folder.write(".gitignore", "target/\n");
        let index = FileIndex::given(folder.0.canonicalize().unwrap());
        let state = &index.state;
        let listing = state.list().unwrap();
        state.set_directories(listing.directories, listing.links);
        let is_unheard_after = |event: notify::Result<notify::Event>| {
            state.told(event);
            index.take_unheard()
        };
        let lost = || notify::Event::new(EventKind::Other).set_flag(Flag::Rescan);
        assert!(is_unheard_after(Err(notify::Error::generic("lost"))));
        assert!(is_unheard_after(Ok(lost())));
        assert!(is_unheard_after(Ok(lost().add_path("/".into()))));
        let inside = lost().add_path(state.root.join("in"));
        assert!(is_unheard_after(Ok(inside)));
        // Not where nothing is listed, nor when it is said which file it was.
        let ignored = lost().add_path(state.root.join("target/debug"));
        assert!(!is_unheard_after(Ok(ignored)));
        let written = notify::Event::new(EventKind::Modify(ModifyKind::Data(DataChange::Any)));
        let written = written.add_path(state.root.join("in/a.txt"));
        assert!(!is_unheard_after(Ok(written)));
    }

    #[test]
    fn what_happens_to_a_whole_folder_while_it_is_first_listed_is_not_missed() {
        use notify::event::{Flag, RemoveKind};
        let folder = TestFolder::new("index-whole", &[("a.txt", ""), ("in/b.txt", "")]);
        let other = TestFolder::new("index-whole-other", &[("c.txt", "")]);
        let index = FileIndex::given(folder.0.canonicalize().unwrap());
        let state = &index.state;
        let added = other.0.canonicalize().unwrap();
        *lock(&state.added) = Arc::new(vec![added.clone()]);
        let stale_after = |event: notify::Event| {
            *lock(&state.directories) = Directories {
                missed: Some(HashSet::new()),
                ..Directories::default()
            };
            let listing = state.list().unwrap();
            assert!(!state.told(Ok(event)));
            state.set_directories(listing.directories, listing.links);
            assert!(!state.dirty.load(Ordering::Acquire));
            std::mem::take(&mut *lock(&state.stale))
        };
        // An added folder that goes: its files are looked for again, and all with them.
        let gone = notify::Event::new(EventKind::Remove(RemoveKind::Folder));
        assert_eq!(stale_after(gone.add_path(added.clone())), [added].into());
        // The first as well.
        let gone = notify::Event::new(EventKind::Remove(RemoveKind::Folder));
        let root = state.root.clone();
        assert_eq!(stale_after(gone.add_path(root.clone())), [root].into());
        // One where notifications were lost, and one that is not listed.
        let lost = |path: &str| {
            let lost = notify::Event::new(EventKind::Other).set_flag(Flag::Rescan);
            lost.add_path(state.root.join(path))
        };
        assert_eq!(stale_after(lost("in")), [state.root.join("in")].into());
        assert_eq!(stale_after(lost("target/debug")), HashSet::new());
    }

    #[test]
    fn files_that_come_while_the_index_starts_are_listed() {
        let folder = TestFolder::new("index-start", &[("a.txt", "")]);
        thread::scope(|scope| {
            let come = scope.spawn(|| {
                for at in 0..300 {
                    folder.write(&format!("b{at:03}.txt"), "");
                }
            });
            let index = FileIndex::new(&folder.0, false);
            come.join().unwrap();
            let names: Vec<String> = (0..300).map(|at| format!("b{at:03}.txt")).collect();
            let mut expected = vec!["a.txt"];
            expected.extend(names.iter().map(String::as_str));
            expect_files(&index, &expected);
        });
    }

    /// As it is on a Mac where other programs begin watches: for over a minute.
    #[test]
    fn the_list_does_not_wait_for_a_system_that_is_busy() {
        let folder = TestFolder::new("index-busy", &[("a.txt", ""), ("b.txt", "")]);
        let root = folder.0.canonicalize().unwrap();
        let state = Arc::new(State::new(root.clone(), false, Vec::new()));
        let busy = lock(&state.busy);
        let index = FileIndex::listing(state.clone());
        expect_files(&index, &["a.txt", "b.txt"]);

        // Nobody tells of what comes and what is written: it is found once it is watched.
        folder.write("b.txt", "new");
        folder.write("c.txt", "");
        thread::sleep(SETTLE_TIME * 2);
        assert!(!index.take_unheard());
        assert_eq!(index.files().len(), 2);
        drop(busy);
        expect_files(&index, &["a.txt", "b.txt", "c.txt"]);
        assert!(index.take_unheard());
        let start = Instant::now();
        while index.changed() == 0 {
            assert!(start.elapsed() < crate::PATIENCE);
            thread::sleep(Duration::from_millis(5));
        }
        let changes = [
            (root.join("c.txt"), FileChange::Created),
            (root.join("b.txt"), FileChange::Changed),
        ];
        assert_eq!(index.take_changes(), changes);
        folder.write("d.txt", "");
        expect_files(&index, &["a.txt", "b.txt", "c.txt", "d.txt"]);
    }

    /// As `cp -p`, `tar` and who puts back the file of before leave them.
    #[cfg(unix)]
    #[test]
    fn a_file_with_an_older_time_that_came_before_the_watch_is_told() {
        let all = ["given.txt", "moved.txt", "one/x", "two/x"];
        let folder = TestFolder::new("index-older", &all.map(|it| (it, "")));
        let away = TestFolder::new("index-older-away", &[("moved.txt", "new")]);
        let root = folder.0.canonicalize().unwrap();
        let link = |to: &str| std::os::unix::fs::symlink(to, root.join("link")).unwrap();
        link("one/x");
        let state = Arc::new(State::new(root.clone(), false, Vec::new()));
        let busy = lock(&state.busy);
        // Those of before count by when they were written too.
        thread::sleep(Duration::from_millis(20));
        let index = FileIndex::listing(state.clone());
        let listed = ["given.txt", "link", "moved.txt", "one/x", "two/x"];
        expect_files(&index, &listed);
        let make_old = |path: PathBuf| {
            let file = fs::File::options().write(true).open(path).unwrap();
            let time = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
            file.set_modified(time).unwrap();
        };
        folder.write("given.txt", "new");
        make_old(root.join("given.txt"));
        make_old(away.0.join("moved.txt"));
        fs::rename(away.0.join("moved.txt"), root.join("moved.txt")).unwrap();
        fs::remove_file(root.join("link")).unwrap();
        link("two/x");
        // The system may tell of what was done just before too.
        thread::sleep(SETTLE_TIME * 2);
        drop(busy);
        let (start, mut changes) = (Instant::now(), Vec::new());
        for name in ["given.txt", "link", "moved.txt"] {
            let change = (root.join(name), FileChange::Changed);
            while !changes.contains(&change) {
                assert!(start.elapsed() < crate::PATIENCE, "{name}: {changes:?}");
                thread::sleep(Duration::from_millis(5));
                changes.extend(index.take_changes());
            }
        }
    }

    #[test]
    fn what_is_asked_for_while_the_system_is_busy_is_done() {
        let folder = TestFolder::new("index-meanwhile", &[("a.txt", ""), ("b.log", "")]);
        let added = TestFolder::new(
            "index-meanwhile-added",
            &[("one/c.txt", ""), ("two/b.txt", "")],
        );
        let place = added.0.canonicalize().unwrap();
        let named = |name: &str| place.join(name).display().to_string();
        let state = State::new(folder.0.canonicalize().unwrap(), false, Vec::new());
        let state = Arc::new(state);
        let busy = lock(&state.busy);
        let index = FileIndex::listing(state.clone());
        expect_files(&index, &["a.txt", "b.log"]);
        index.set_excludes(vec!["*.log".into()]);
        expect_files(&index, &["a.txt"]);
        index.set_folders(vec![place.join("one")]);
        expect_files(&index, &[&named("one/c.txt"), "a.txt"]);
        // Another comes, and the first is watched while the list waits a little for that.
        index.set_folders(vec![place.join("one"), place.join("two")]);
        folder.write("a.txt", "new");
        thread::sleep(SETTLE_TIME + WATCH_TIME / 8);
        assert!(!index.take_unheard());
        drop(busy);
        // The first is watched now, and the second is about to be.
        let start = Instant::now();
        while !index.take_unheard() {
            assert!(start.elapsed() < crate::PATIENCE);
            thread::sleep(Duration::from_millis(1));
        }
        added.write("two/b.txt", "new");
        // Both are watched, though only the first folder was asked for.
        let mut all = ["one/c.txt", "two/b.txt"].map(named).to_vec();
        all.push("a.txt".into());
        for name in ["one/d.txt", "two/e.txt", "two/f.txt"] {
            thread::sleep(SETTLE_TIME * 5);
            added.write(name, "");
            all.push(named(name));
            all.sort();
            let all: Vec<&str> = all.iter().map(String::as_str).collect();
            expect_files(&index, &all);
        }
        let changes = index.take_changes();
        for written in [index.root().join("a.txt"), place.join("two/b.txt")] {
            let change = (written, FileChange::Changed);
            assert!(changes.contains(&change), "{changes:?}");
        }

        // One goes, which takes the system as long, and another comes meanwhile.
        index.set_folders(Vec::new());
        expect_files(&index, &["a.txt"]);
        thread::sleep(SETTLE_TIME * 5);
        index.set_folders(vec![place.join("one")]);
        expect_files(&index, &[&named("one/c.txt"), &named("one/d.txt"), "a.txt"]);
        thread::sleep(SETTLE_TIME * 5);
        let busy = lock(&state.busy);
        index.set_folders(Vec::new());
        expect_files(&index, &["a.txt"]);
        index.set_folders(vec![place.join("two")]);
        let two = ["two/b.txt", "two/e.txt", "two/f.txt"].map(named);
        expect_files(&index, &[&two[0], &two[1], &two[2], "a.txt"]);
        drop(busy);
        thread::sleep(SETTLE_TIME * 5);
        added.write("two/g.txt", "");
        let g = named("two/g.txt");
        expect_files(&index, &[&two[0], &two[1], &two[2], &g, "a.txt"]);
    }

    #[test]
    fn a_watch_that_is_there_in_time_lists_nothing_again() {
        let folder = TestFolder::new("index-in-time", &[("a.txt", "")]);
        let state = State::new(folder.0.canonicalize().unwrap(), false, Vec::new());
        let state = Arc::new(state);
        let mut asking = Asking::new();
        asking.ask(&state);
        asking.take(crate::PATIENCE, &state);
        assert_eq!(asking.watch.unwrap().watched.len(), 1);
        assert!(!state.dirty.load(Ordering::Acquire));
        assert!(!state.is_unheard.load(Ordering::Acquire));
    }

    /// On a disk for which `up.txt` and `UP.TXT` are the same file, the system tells of the
    /// name the program used.
    #[test]
    fn what_is_told_by_a_name_spelled_another_way_is_followed() {
        let files = [
            ("up.txt", ""),
            ("in/a.txt", ""),
            ("in/b/c.txt", ""),
            ("in-b", ""),
        ];
        let folder = TestFolder::new("index-spelled", &files);
        if !folder.0.join("UP.TXT").exists() {
            return;
        }
        let index = FileIndex::given(folder.0.canonicalize().unwrap());
        let state = &index.state;
        let install = |listing: Listing| {
            state.set_directories(listing.directories, listing.links);
            *lock(&state.files) = Arc::new(listing.files);
            *lock(&state.entries) = Arc::new(listing.entries);
        };
        install(state.list().unwrap());
        let root = &state.root;
        let steps: [(&str, &dyn Fn()); 4] = [
            ("UP.TXT", &|| fs::remove_file(root.join("UP.TXT")).unwrap()),
            ("NEW.txt", &|| {
                fs::write(root.join("new.txt"), "").unwrap();
            }),
            ("new.TXT", &|| {
                fs::rename(root.join("in-b"), root.join("new.TXT")).unwrap();
            }),
            ("IN", &|| fs::remove_dir_all(root.join("IN")).unwrap()),
        ];
        for (told, step) in steps {
            step();
            let again = state.list_again([root.join(told)].into(), &Arc::default());
            let (again, all) = (again.unwrap(), state.list().unwrap());
            assert_eq!(again.files, all.files, "{told}");
            assert_eq!(again.entries, all.entries, "{told}");
            assert_eq!(again.directories, all.directories, "{told}");
            install(again);
        }
    }

    #[test]
    fn an_added_folder_that_was_never_there_is_listed_when_another_is_gone() {
        let folder = TestFolder::new("index-two", &[("a.txt", "")]);
        let one = TestFolder::new("index-two-one", &[]);
        let two = TestFolder::new("index-two-two", &[("b.txt", "")]);
        let temp = std::env::temp_dir().canonicalize().unwrap();
        let real = |folder: &TestFolder| temp.join(folder.0.file_name().unwrap());
        let index = FileIndex::new(folder.0.canonicalize().unwrap(), false);
        index.set_folders(vec![real(&one), real(&two)]);
        let name = |folder: &TestFolder, file| real(folder).join(file).display().to_string();
        expect_files(&index, &[&name(&two, "b.txt"), "a.txt"]);
        fs::remove_dir_all(&two.0).unwrap();
        expect_files(&index, &["a.txt"]);
        one.write("c.txt", "");
        expect_files(&index, &[&name(&one, "c.txt"), "a.txt"]);
    }

    #[test]
    fn only_changes_to_what_is_listed_matter() {
        let directories: HashSet<PathBuf> =
            ["/p", "/p/src"].into_iter().map(PathBuf::from).collect();
        let listed = |path: &str| is_listed(&directories, Path::new(path));
        // A file or a directory appearing in a listed directory, or a listed directory
        // itself going.
        assert!(listed("/p/src/new.rs") && listed("/p/docs") && listed("/p/src"));
        // What a build writes into a directory that was left out.
        assert!(!listed("/p/target/debug/xmide") && !listed("/p/.git/index.lock"));

        use notify::event::{CreateKind, DataChange, RemoveKind, RenameMode};
        assert!(changes_the_list(&EventKind::Create(CreateKind::File)));
        assert!(changes_the_list(&EventKind::Remove(RemoveKind::Folder)));
        assert!(changes_the_list(&EventKind::Modify(ModifyKind::Name(
            RenameMode::Any
        ))));
        assert!(changes_the_list(&EventKind::Any));
        // Saving a file does not change which files there are.
        assert!(!changes_the_list(&EventKind::Modify(ModifyKind::Data(
            DataChange::Content
        ))));
    }
}
