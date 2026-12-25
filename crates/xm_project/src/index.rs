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
//! The index keeps itself up to date. It watches the whole folder and lists it again when
//! a file or a directory appears, goes or is renamed in a directory it listed. What happens
//! inside the directories it left out does not concern it, so a build writing thousands of
//! files there does not make it list anything.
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
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, Thread};
use std::time::Duration;

use ignore::WalkBuilder;
use notify::event::ModifyKind;

use crate::excludes::Excludes;
use crate::names::{FileNames, is_of_added};
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};

/// How long the folder must be quiet before it is listed again: a checkout or a build
/// changes many files in a row, and one listing afterwards is enough.
const SETTLE_TIME: Duration = Duration::from_millis(200);

/// How often to look whether a folder of the project that was not there is back.
const MISSING_LOOK_INTERVAL: Duration = Duration::from_secs(2);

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
struct Watch {
    watcher: RecommendedWatcher,
    /// The added ones that it watches.
    added: HashSet<PathBuf>,
}

/// The directories whose changes matter, as absolute paths.
#[derive(Default)]
struct Directories {
    /// Those the last list was read from.
    listed: HashSet<PathBuf>,
    /// While another list is made, other directories in which something came or went: they
    /// may be new, and read before it did.
    missed: Option<HashSet<PathBuf>>,
}

/// What the index, its thread and the watcher share.
struct State {
    root: PathBuf,
    /// The other folders of the project, with their real paths.
    added: Mutex<Arc<Vec<PathBuf>>>,
    /// One of them was not there when they were last listed.
    is_missing_one: AtomicBool,
    /// `None` if the system refused to watch: the list is then as the folder was when the
    /// index was made. The thread ends it, as it has a way back to this.
    watch: Mutex<Option<Watch>>,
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
    /// Something changed since the listing in progress started, or since the last one.
    dirty: AtomicBool,
    /// The index is gone: the thread is to end.
    stopped: AtomicBool,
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
        let state = Arc::new(State {
            root,
            added: Mutex::default(),
            is_missing_one: AtomicBool::new(false),
            watch: Mutex::new(None),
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
            dirty: AtomicBool::new(false),
            stopped: AtomicBool::new(false),
        });
        let lister = {
            let state = state.clone();
            thread::spawn(move || {
                state.keep_listing();
                *lock(&state.watch) = None;
            })
        };
        let lister = lister.thread().clone();
        let watcher = state.clone().watch(lister.clone());
        *lock(&state.watch) = watcher.map(|watcher| Watch {
            watcher,
            added: HashSet::new(),
        });
        Self {
            state,
            lister: Some(lister),
        }
    }

    /// An index of `root` that lists nothing itself: its files are those it is given
    /// ([`Self::give`]). For a folder that is not on this machine's disk.
    pub fn given(root: impl AsRef<Path>) -> Self {
        let state = Arc::new(State {
            root: root.as_ref().to_path_buf(),
            added: Mutex::default(),
            is_missing_one: AtomicBool::new(false),
            watch: Mutex::new(None),
            include_ignored: AtomicBool::new(false),
            excludes: Mutex::default(),
            files: Mutex::default(),
            hidden: Mutex::default(),
            entries: Mutex::default(),
            directories: Mutex::default(),
            touched: Mutex::default(),
            changes: Mutex::default(),
            changed: AtomicU64::new(0),
            version: AtomicU64::new(0),
            dirty: AtomicBool::new(false),
            stopped: AtomicBool::new(false),
        });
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
    /// What the thread does: list, if files may have come or gone, and note what changed;
    /// wait for a change, wait for things to settle, again.
    fn keep_listing(&self) {
        let stopped = || self.stopped.load(Ordering::Acquire);
        let mut listed = false;
        // The added folders that the list before this one had.
        let mut added: Arc<Vec<PathBuf>> = Arc::default();
        while !stopped() {
            // Taken before the folder is read: what is touched from now on is for next time.
            let touched = std::mem::take(&mut *lock(&self.touched));
            let before = lock(&self.entries).clone();
            let added_before = added.clone();
            if self.dirty.swap(false, Ordering::AcqRel) || !listed {
                // Before they are read: what happens after is told.
                self.watch_added();
                lock(&self.directories).missed = Some(HashSet::new());
                let Some(listing) = self.list() else {
                    return;
                };
                added = listing.added;
                self.set_directories(listing.directories);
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
            let quiet = || !self.dirty.load(Ordering::Acquire) && lock(&self.touched).is_empty();
            while quiet() && !stopped() {
                if !self.is_missing_one.load(Ordering::Acquire) {
                    thread::park();
                    continue;
                }
                // Nothing says that it is back: its watch ended with it.
                thread::park_timeout(MISSING_LOOK_INTERVAL);
                let watched = lock(&self.watch).as_ref().map(|it| it.added.len());
                let there = lock(&self.added).iter().filter(|it| it.is_dir()).count();
                if watched.is_some_and(|watched| there > watched) {
                    self.dirty.store(true, Ordering::Release);
                }
            }
            thread::sleep(SETTLE_TIME);
        }
    }

    /// The list was read from `listed`. If something came or went in one of them that was not
    /// known of, it may not be in the list: it is made again. Those that are left out, where a
    /// build may be writing, are not among them.
    fn set_directories(&self, listed: HashSet<PathBuf>) {
        let mut directories = lock(&self.directories);
        directories.listed = listed;
        let missed = directories.missed.take().unwrap_or_default();
        if missed.iter().any(|it| directories.listed.contains(it)) {
            self.dirty.store(true, Ordering::Release);
        }
    }

    /// The system says that something happened. Whether the thread has something to do.
    fn told(&self, event: notify::Result<notify::Event>) -> bool {
        let comes_or_goes = match event {
            // Notifications may have been lost: better to look.
            Err(_) => true,
            Ok(event) if !changes_a_file(&event.kind) => return false,
            Ok(event) => {
                let comes_or_goes = changes_the_list(&event.kind);
                let mut directories = lock(&self.directories);
                let is_listed = |path: &PathBuf| is_listed(&directories.listed, path);
                let (touched, others): (Vec<_>, Vec<_>) =
                    event.paths.into_iter().partition(is_listed);
                if let Some(missed) = directories.missed.as_mut().filter(|_| comes_or_goes) {
                    missed.extend(others.iter().filter_map(|it| Some(it.parent()?.to_owned())));
                }
                drop(directories);
                if touched.is_empty() {
                    return false;
                }
                lock(&self.touched).extend(touched);
                comes_or_goes
            }
        };
        if comes_or_goes {
            self.dirty.store(true, Ordering::Release);
        }
        true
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

    fn names(&self, added: &[PathBuf]) -> FileNames {
        FileNames::new(&self.root, added.iter().map(PathBuf::as_path))
    }

    fn excludes_of(&self, added: &[PathBuf], patterns: &[String]) -> Excludes {
        let folders = std::iter::once(&self.root).chain(added);
        Excludes::in_folders(folders.map(PathBuf::as_path), patterns)
    }

    /// Watches the added folders that are there, and no others.
    fn watch_added(&self) {
        let added = lock(&self.added).clone();
        let there: Vec<&PathBuf> = added.iter().filter(|folder| folder.is_dir()).collect();
        let is_missing_one = there.len() < added.len();
        self.is_missing_one.store(is_missing_one, Ordering::Release);
        let mut watch = lock(&self.watch);
        let Some(Watch { watcher, added }) = &mut *watch else {
            return;
        };
        added.retain(|folder| {
            let stays = there.contains(&folder);
            if !stays {
                let _ = watcher.unwatch(folder);
            }
            stays
        });
        for folder in there {
            let is_new = !added.contains(folder);
            if is_new && watcher.watch(folder, RecursiveMode::Recursive).is_ok() {
                added.insert(folder.clone());
            }
        }
    }

    /// Goes through the folders, following git's rules about what to ignore or not. `None`
    /// if the index was dropped meanwhile.
    fn walk(&self, added: &Arc<Vec<PathBuf>>, rules: bool) -> Option<Listing> {
        let patterns = lock(&self.excludes).clone();
        let no_patterns = Vec::new();
        let patterns = if rules {
            patterns.as_slice()
        } else {
            &no_patterns
        };
        let excludes = self.excludes_of(added, patterns);
        let names = self.names(added);
        let mut listing = Listing {
            added: added.clone(),
            // Also one that is not there: that it comes back matters.
            directories: std::iter::once(&self.root)
                .chain(&**added)
                .cloned()
                .collect(),
            ..Listing::default()
        };
        let mut walk = WalkBuilder::new(&self.root);
        for folder in &**added {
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

    /// Asks the system about changes anywhere in the folder; those that matter wake up
    /// `lister`.
    fn watch(self: Arc<Self>, lister: Thread) -> Option<RecommendedWatcher> {
        let root = self.root.clone();
        let on_event = move |event| {
            if self.told(event) {
                lister.unpark();
            }
        };
        let mut watcher = notify::recommended_watcher(on_event).ok()?;
        watcher.watch(&root, RecursiveMode::Recursive).ok()?;
        Some(watcher)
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
    /// The folders other than the first.
    added: Arc<Vec<PathBuf>>,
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
        while start.elapsed() < Duration::from_secs(10) {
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
            assert!(start.elapsed() < Duration::from_secs(10));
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
        while changes.is_empty() && start.elapsed() < Duration::from_secs(10) {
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
            assert!(start.elapsed() < Duration::from_secs(10));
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
            assert!(start.elapsed() < Duration::from_secs(10));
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
                assert!(start.elapsed() < Duration::from_secs(10), "told {told:?}");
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
            assert!(start.elapsed() < Duration::from_secs(10));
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
        let is_dirty = || state.dirty.swap(false, Ordering::AcqRel);
        start();
        state.set_directories(state.list().unwrap().directories);
        assert!(!is_dirty());

        // A folder that is new since then is read, and then a file comes to it.
        folder.write("new/a.rs", "");
        start();
        let listing = state.list().unwrap();
        come("new/b.rs");
        assert!(!is_dirty());
        state.set_directories(listing.directories);
        assert!(is_dirty());

        // Not for what a build writes meanwhile, nor for what comes to it later.
        start();
        let listing = state.list().unwrap();
        come("target/debug/a");
        state.set_directories(listing.directories);
        assert!(!is_dirty());
        come("target/debug/b");
        assert!(!is_dirty());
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
