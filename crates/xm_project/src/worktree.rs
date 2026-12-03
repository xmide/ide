//! A folder on disk as a tree in memory.
//!
//! A [`Worktree`] starts with only its root folder. The content of a directory is read when
//! someone asks for it with [`Worktree::load`], typically when the user expands it in the
//! file tree, so opening a huge project costs the same as opening a small one.
//!
//! Entries live in one list and refer to each other by [`EntryId`], their position in it.
//! That avoids a tree of owned nodes, which is awkward to walk and borrow in Rust, and gives
//! every entry a small, copyable name that stays valid as long as the worktree does.
//!
//! The folder changes behind the worktree's back: other programs create and delete files.
//! [`Worktree::refresh`] reads again what was read before and takes the differences.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Names an entry of a [`Worktree`]. Only meaningful for the worktree it came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct EntryId(usize);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryKind {
    /// Anything that is not a directory, including a link that leads nowhere.
    File,
    /// A directory, or a link to one.
    Directory,
}

/// What is known about the content of a directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Listing {
    /// Nobody asked yet. Files stay in this state.
    NotLoaded,
    /// The entries inside: directories first, then by name without regard to case.
    Loaded(Vec<EntryId>),
    /// The directory could not be read; the text says why, for showing to the user.
    Unreadable(String),
}

/// A file or a directory of the worktree.
#[derive(Clone, Debug)]
pub struct Entry {
    name: String,
    path: PathBuf,
    kind: EntryKind,
    parent: Option<EntryId>,
    listing: Listing,
}

impl Entry {
    /// The last part of the path, as shown in a file tree. Names that are not valid Unicode
    /// have the invalid parts replaced.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The full path on disk.
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn kind(&self) -> EntryKind {
        self.kind
    }

    pub fn is_directory(&self) -> bool {
        self.kind == EntryKind::Directory
    }

    /// The directory this entry is in. `None` for the root.
    pub fn parent(&self) -> Option<EntryId> {
        self.parent
    }

    pub fn listing(&self) -> &Listing {
        &self.listing
    }
}

/// The folder of a project and what has been read of it so far.
#[derive(Debug)]
pub struct Worktree {
    /// Every entry seen so far. The root is the first; an entry is never removed, so an
    /// [`EntryId`] stays valid. An entry that is gone from disk stays here too, only no
    /// directory lists it any more.
    entries: Vec<Entry>,
}

impl Worktree {
    /// Starts a worktree on a folder. Nothing inside it is read yet.
    ///
    /// Fails if the path does not exist or is not a directory.
    pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        // The real, absolute path: links and `..` resolved.
        let path = fs::canonicalize(path)?;
        if !path.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::NotADirectory,
                format!("{} is not a directory", path.display()),
            ));
        }
        let root = Entry {
            name: name_of(&path),
            path,
            kind: EntryKind::Directory,
            parent: None,
            listing: Listing::NotLoaded,
        };
        Ok(Self {
            entries: vec![root],
        })
    }

    /// The folder the worktree was opened on.
    pub fn root(&self) -> EntryId {
        EntryId(0)
    }

    pub fn entry(&self, id: EntryId) -> &Entry {
        &self.entries[id.0]
    }

    /// How many entries have been read so far, the root included.
    pub fn entry_count(&self) -> usize {
        self.entries.len()
    }

    /// The entries inside a directory, in display order. Empty until the directory is
    /// loaded, and for files and unreadable directories.
    pub fn children(&self, id: EntryId) -> &[EntryId] {
        match &self.entry(id).listing {
            Listing::Loaded(children) => children,
            Listing::NotLoaded | Listing::Unreadable(_) => &[],
        }
    }

    /// Reads the content of a directory from disk, once: a directory already loaded (or
    /// found unreadable) is left as it is, and so is a file. Returns what is known after.
    ///
    /// Only this directory is read, not the ones inside it.
    pub fn load(&mut self, id: EntryId) -> &Listing {
        let entry = self.entry(id);
        if entry.is_directory() && entry.listing == Listing::NotLoaded {
            let listing = match self.read_directory(id) {
                Ok(children) => Listing::Loaded(children),
                Err(error) => Listing::Unreadable(error.to_string()),
            };
            self.entries[id.0].listing = listing;
        }
        &self.entry(id).listing
    }

    /// The paths of the directories that were loaded, the root first: what a tree drawn
    /// from the worktree may be showing, and so what is worth watching for changes.
    pub fn loaded_directories(&self) -> Vec<&Path> {
        let mut directories = Vec::new();
        let mut pending = vec![self.root()];
        while let Some(id) = pending.pop() {
            directories.push(self.entry(id).path());
            let loaded = |child: &&EntryId| self.entry(**child).listing != Listing::NotLoaded;
            pending.extend(self.children(id).iter().filter(loaded));
        }
        directories
    }

    /// Reads from disk again every directory that was loaded, and says whether anything is
    /// different. Directories nobody asked for stay unread.
    ///
    /// An entry that is still there (same name, still a file or still a directory) keeps
    /// its [`EntryId`] and, for a directory, what was loaded inside it. So a file tree drawn
    /// from the worktree keeps its expanded folders. A renamed entry is a new one.
    pub fn refresh(&mut self) -> bool {
        let mut changed = false;
        let mut pending = vec![self.root()];
        while let Some(id) = pending.pop() {
            changed |= self.refresh_directory(id);
            let loaded = |child: &&EntryId| self.entry(**child).listing != Listing::NotLoaded;
            pending.extend(self.children(id).iter().filter(loaded));
        }
        changed
    }

    /// Reads one loaded directory again. Returns whether its listing changed.
    fn refresh_directory(&mut self, id: EntryId) -> bool {
        let old = match &self.entry(id).listing {
            Listing::NotLoaded => return false,
            Listing::Loaded(children) => children.clone(),
            // Worth another try: it may be readable now.
            Listing::Unreadable(_) => Vec::new(),
        };
        let listing = match self.scan_directory(id) {
            Ok(found) => {
                let children = found.into_iter().map(|entry| {
                    let same = |child: &&EntryId| {
                        let known = self.entry(**child);
                        known.name == entry.name && known.kind == entry.kind
                    };
                    match old.iter().find(same) {
                        Some(known) => *known,
                        None => {
                            self.entries.push(entry);
                            EntryId(self.entries.len() - 1)
                        }
                    }
                });
                Listing::Loaded(children.collect())
            }
            Err(error) => Listing::Unreadable(error.to_string()),
        };
        let changed = listing != self.entry(id).listing;
        self.entries[id.0].listing = listing;
        changed
    }

    /// Reads one directory and adds what is in it to the entries, sorted.
    fn read_directory(&mut self, id: EntryId) -> io::Result<Vec<EntryId>> {
        let found = self.scan_directory(id)?;
        let first = self.entries.len();
        self.entries.extend(found);
        Ok((first..self.entries.len()).map(EntryId).collect())
    }

    /// What is in a directory on disk right now, in display order. Nothing is kept.
    fn scan_directory(&self, id: EntryId) -> io::Result<Vec<Entry>> {
        let directory = self.entry(id).path.clone();
        self.check_not_a_loop(id, &directory)?;

        let mut found: Vec<Entry> = fs::read_dir(&directory)?
            // An entry that vanished or cannot be looked at is left out; the rest of the
            // directory is still worth showing.
            .filter_map(Result::ok)
            .map(|dir_entry| {
                let path = dir_entry.path();
                // `metadata` follows links, so a link to a directory is a directory. It
                // fails for a link that leads nowhere or to itself: that is shown as a file.
                let is_directory = fs::metadata(&path).is_ok_and(|metadata| metadata.is_dir());
                Entry {
                    name: dir_entry.file_name().to_string_lossy().into_owned(),
                    path,
                    kind: match is_directory {
                        true => EntryKind::Directory,
                        false => EntryKind::File,
                    },
                    parent: Some(id),
                    listing: Listing::NotLoaded,
                }
            })
            .collect();
        // Directories first, then names without regard to case. The exact name comes last
        // so that `a` and `A` always end up in the same order.
        found.sort_by_cached_key(|entry| {
            (
                !entry.is_directory(),
                entry.name.to_lowercase(),
                entry.name.clone(),
            )
        });
        Ok(found)
    }

    /// Refuses a directory that is really one of the directories containing it, reached
    /// through a link. Following it would show the same tree inside itself without end.
    fn check_not_a_loop(&self, id: EntryId, directory: &Path) -> io::Result<()> {
        let real = fs::canonicalize(directory)?;
        let mut ancestor = self.entry(id).parent;
        while let Some(current) = ancestor {
            let entry = self.entry(current);
            if fs::canonicalize(&entry.path).is_ok_and(|path| path == real) {
                return Err(io::Error::other(format!(
                    "a link back to {}, which contains it",
                    entry.path.display()
                )));
            }
            ancestor = entry.parent;
        }
        Ok(())
    }
}

/// The last part of a path as text. The root of the file system has none: its path is used.
fn name_of(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A directory that exists for the length of a test and is deleted with everything in
    /// it afterwards.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            // Tests run at the same time in one process: the counter keeps them apart, the
            // process id keeps two test runs apart.
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let name = format!(
                "xm_project-test-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            );
            let path = std::env::temp_dir().join(name);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        /// Creates an empty file, and the directories leading to it.
        fn file(&self, relative: &str) -> &Self {
            let path = self.0.join(relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "").unwrap();
            self
        }

        fn dir(&self, relative: &str) -> &Self {
            fs::create_dir_all(self.0.join(relative)).unwrap();
            self
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// Loads a directory and returns the names in it, in order, directories marked with a
    /// trailing `/`.
    fn names(worktree: &mut Worktree, id: EntryId) -> Vec<String> {
        worktree.load(id);
        worktree
            .children(id)
            .iter()
            .map(|child| {
                let entry = worktree.entry(*child);
                match entry.is_directory() {
                    true => format!("{}/", entry.name()),
                    false => entry.name().to_string(),
                }
            })
            .collect()
    }

    /// The entry called `name` inside an already loaded directory.
    fn child(worktree: &Worktree, id: EntryId, name: &str) -> EntryId {
        *worktree
            .children(id)
            .iter()
            .find(|child| worktree.entry(**child).name() == name)
            .unwrap()
    }

    #[test]
    fn entries_have_a_name_a_path_and_a_kind() {
        let temp = TempDir::new();
        temp.file("src/main.rs").file("README.md");
        let mut worktree = Worktree::open(&temp.0).unwrap();
        let root = worktree.root();
        // The path of the root is the real one (on macOS the temporary folder is a link).
        let root_path = fs::canonicalize(&temp.0).unwrap();
        assert_eq!(worktree.entry(root).path(), root_path);
        assert_eq!(worktree.entry(root).name(), name_of(&root_path));
        assert_eq!(worktree.entry(root).parent(), None);
        assert!(worktree.entry(root).is_directory());

        assert_eq!(names(&mut worktree, root), ["src/", "README.md"]);
        let src = child(&worktree, root, "src");
        assert_eq!(worktree.entry(src).kind(), EntryKind::Directory);
        assert_eq!(worktree.entry(src).path(), root_path.join("src"));
        assert_eq!(worktree.entry(src).parent(), Some(root));

        assert_eq!(names(&mut worktree, src), ["main.rs"]);
        let main = child(&worktree, src, "main.rs");
        assert_eq!(worktree.entry(main).kind(), EntryKind::File);
        assert_eq!(worktree.entry(main).path(), root_path.join("src/main.rs"));
        assert_eq!(worktree.entry(main).parent(), Some(src));
    }

    #[test]
    fn directories_come_first_then_names_without_regard_to_case() {
        let temp = TempDir::new();
        temp.file("b.txt")
            .file("A.txt")
            .file("c.txt")
            .file(".hidden")
            .dir("zeta")
            .dir("Alpha")
            .dir("beta");
        let mut worktree = Worktree::open(&temp.0).unwrap();
        let root = worktree.root();
        assert_eq!(
            names(&mut worktree, root),
            [
                "Alpha/", "beta/", "zeta/", ".hidden", "A.txt", "b.txt", "c.txt"
            ]
        );
    }

    #[test]
    fn a_directory_is_only_read_when_asked() {
        let temp = TempDir::new();
        temp.file("a/b/deep.txt").file("top.txt");
        let mut worktree = Worktree::open(&temp.0).unwrap();
        let root = worktree.root();
        // Nothing but the root until someone asks.
        assert_eq!(worktree.entry_count(), 1);
        assert_eq!(worktree.entry(root).listing(), &Listing::NotLoaded);
        assert!(worktree.children(root).is_empty());

        // Loading the root reads its two entries, and nothing below them.
        assert_eq!(names(&mut worktree, root), ["a/", "top.txt"]);
        assert_eq!(worktree.entry_count(), 3);
        let a = child(&worktree, root, "a");
        assert_eq!(worktree.entry(a).listing(), &Listing::NotLoaded);

        // A file created now is seen when `a` is loaded: it had really not been read.
        temp.file("a/late.txt");
        assert_eq!(names(&mut worktree, a), ["b/", "late.txt"]);

        // Loading again does not read again, and neither does loading a file.
        temp.file("a/later.txt");
        assert_eq!(names(&mut worktree, a), ["b/", "late.txt"]);
        let top = child(&worktree, root, "top.txt");
        assert_eq!(worktree.load(top), &Listing::NotLoaded);
        assert_eq!(worktree.entry_count(), 5);
    }

    #[test]
    fn an_empty_directory_loads_as_empty() {
        let temp = TempDir::new();
        let mut worktree = Worktree::open(&temp.0).unwrap();
        let root = worktree.root();
        assert_eq!(worktree.load(root), &Listing::Loaded(Vec::new()));
    }

    #[test]
    fn only_an_existing_directory_can_be_opened() {
        let temp = TempDir::new();
        temp.file("file.txt");
        assert!(Worktree::open(temp.0.join("file.txt")).is_err());
        assert!(Worktree::open(temp.0.join("missing")).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_directory_that_cannot_be_read_is_marked_and_the_rest_still_loads() {
        use std::os::unix::fs::PermissionsExt;
        let temp = TempDir::new();
        temp.file("locked/secret.txt").file("open/file.txt");
        let locked_path = temp.0.join("locked");
        fs::set_permissions(&locked_path, fs::Permissions::from_mode(0o000)).unwrap();

        let mut worktree = Worktree::open(&temp.0).unwrap();
        let root = worktree.root();
        assert_eq!(names(&mut worktree, root), ["locked/", "open/"]);
        let locked = child(&worktree, root, "locked");
        let open = child(&worktree, root, "open");
        let listing = worktree.load(locked).clone();
        // Give the permissions back before asserting, so the folder can be deleted.
        fs::set_permissions(&locked_path, fs::Permissions::from_mode(0o755)).unwrap();

        assert!(matches!(listing, Listing::Unreadable(_)), "{listing:?}");
        assert!(worktree.children(locked).is_empty());
        assert_eq!(names(&mut worktree, open), ["file.txt"]);
    }

    #[test]
    fn refresh_takes_what_changed_on_disk_and_keeps_the_rest() {
        let temp = TempDir::new();
        temp.file("src/deep/file.rs")
            .file("src/main.rs")
            .file("docs/guide.md")
            .file("readme.md");
        let mut worktree = Worktree::open(&temp.0).unwrap();
        let root = worktree.root();
        assert_eq!(names(&mut worktree, root), ["docs/", "src/", "readme.md"]);
        let src = child(&worktree, root, "src");
        assert_eq!(names(&mut worktree, src), ["deep/", "main.rs"]);
        let (deep, main) = (
            child(&worktree, src, "deep"),
            child(&worktree, src, "main.rs"),
        );
        assert_eq!(names(&mut worktree, deep), ["file.rs"]);
        // Nothing happened on disk: nothing changes.
        assert!(!worktree.refresh());

        // Created, deleted and renamed, at two levels; and a change inside `docs`, which
        // was never loaded.
        temp.file("new.txt").file("src/lib.rs").file("docs/more.md");
        fs::remove_file(temp.0.join("readme.md")).unwrap();
        fs::rename(
            temp.0.join("src/deep/file.rs"),
            temp.0.join("src/deep/renamed.rs"),
        )
        .unwrap();
        assert!(worktree.refresh());
        assert!(!worktree.refresh());

        assert_eq!(names(&mut worktree, root), ["docs/", "src/", "new.txt"]);
        // What is still there is the same entry, with what was loaded inside it.
        assert_eq!(child(&worktree, root, "src"), src);
        assert_eq!(worktree.children(src).len(), 3);
        assert_eq!(names(&mut worktree, src), ["deep/", "lib.rs", "main.rs"]);
        assert_eq!(child(&worktree, src, "deep"), deep);
        assert_eq!(child(&worktree, src, "main.rs"), main);
        assert_eq!(names(&mut worktree, deep), ["renamed.rs"]);
        // A directory nobody opened is still unread, and is read as it is now when asked.
        let docs = child(&worktree, root, "docs");
        assert_eq!(worktree.entry(docs).listing(), &Listing::NotLoaded);
        assert_eq!(names(&mut worktree, docs), ["guide.md", "more.md"]);
    }

    #[test]
    fn refresh_follows_a_name_that_changes_kind_and_a_folder_that_goes_and_comes_back() {
        let temp = TempDir::new();
        temp.file("thing").file("sub/file.txt");
        let mut worktree = Worktree::open(&temp.0).unwrap();
        let root = worktree.root();
        assert_eq!(names(&mut worktree, root), ["sub/", "thing"]);
        let (sub, thing) = (
            child(&worktree, root, "sub"),
            child(&worktree, root, "thing"),
        );
        assert_eq!(names(&mut worktree, sub), ["file.txt"]);

        // A file replaced by a directory of the same name is another entry.
        fs::remove_file(temp.0.join("thing")).unwrap();
        temp.dir("thing");
        assert!(worktree.refresh());
        assert_eq!(names(&mut worktree, root), ["sub/", "thing/"]);
        assert_ne!(child(&worktree, root, "thing"), thing);

        // A loaded directory that is deleted is gone from the tree; the old id still
        // answers, it is just not listed any more.
        fs::remove_dir_all(temp.0.join("sub")).unwrap();
        assert!(worktree.refresh());
        assert_eq!(names(&mut worktree, root), ["thing/"]);
        assert_eq!(worktree.entry(sub).name(), "sub");

        // The whole folder gone: the root says why it cannot be read. Back again: it can.
        fs::remove_dir_all(&temp.0).unwrap();
        assert!(worktree.refresh());
        assert!(matches!(
            worktree.entry(root).listing(),
            Listing::Unreadable(_)
        ));
        temp.file("back.txt");
        assert!(worktree.refresh());
        assert_eq!(names(&mut worktree, root), ["back.txt"]);
    }

    #[cfg(unix)]
    #[test]
    fn links_that_loop_or_lead_nowhere_do_not_break_the_scan() {
        use std::os::unix::fs::symlink;
        let temp = TempDir::new();
        temp.file("sub/file.txt").dir("other");
        symlink(&temp.0, temp.0.join("sub/up")).unwrap(); // back to the root
        symlink(temp.0.join("other"), temp.0.join("sub/sideways")).unwrap();
        symlink(temp.0.join("nowhere"), temp.0.join("sub/broken")).unwrap();
        symlink(temp.0.join("sub/itself"), temp.0.join("sub/itself")).unwrap();

        let mut worktree = Worktree::open(&temp.0).unwrap();
        let root = worktree.root();
        assert_eq!(names(&mut worktree, root), ["other/", "sub/"]);
        let sub = child(&worktree, root, "sub");
        // Links to directories are directories; the two that lead nowhere are files.
        assert_eq!(
            names(&mut worktree, sub),
            ["sideways/", "up/", "broken", "file.txt", "itself"]
        );

        // The link back to the root is not followed.
        let up = child(&worktree, sub, "up");
        assert!(matches!(worktree.load(up), Listing::Unreadable(_)));
        assert!(worktree.children(up).is_empty());
        // A link to a directory elsewhere is.
        let sideways = child(&worktree, sub, "sideways");
        assert_eq!(worktree.load(sideways), &Listing::Loaded(Vec::new()));
    }
}
