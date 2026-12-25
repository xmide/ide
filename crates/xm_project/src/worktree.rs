//! A folder as a tree in memory.
//!
//! A [`Worktree`] starts with only its root folder; others can be added next to it, each a
//! tree of its own ([`Worktree::add_folder`]). The content of a directory is read when
//! someone asks for it, typically when the user expands it in the file tree, so opening a
//! huge project costs the same as opening a small one.
//!
//! The worktree reads nothing itself: the folder may be on another machine (decision-54).
//! It says what to ask the project's [`Files`](crate::Files) ([`Worktree::start_loading`],
//! [`Worktree::to_refresh`]) and takes each answer when it comes ([`Worktree::listed`]).
//!
//! Entries live in one list and refer to each other by [`EntryId`], their position in it.
//! That avoids a tree of owned nodes, which is awkward to walk and borrow in Rust, and gives
//! every entry a small, copyable name that stays valid as long as the worktree does.
//!
//! The folder changes behind the worktree's back: other programs create and delete files.
//! Asking again for what was read before takes the differences.

use std::io;
use std::path::{Path, PathBuf};

use crate::{FileNames, Folder};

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
    /// Asked for the first time, and the answer has not come.
    Loading,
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
    /// Where a directory that was read really is, links resolved.
    real_path: Option<PathBuf>,
}

impl Entry {
    /// A folder of the worktree, not read yet.
    fn folder(path: PathBuf) -> Self {
        Self {
            name: name_of(&path),
            real_path: Some(path.clone()),
            path,
            kind: EntryKind::Directory,
            parent: None,
            listing: Listing::NotLoaded,
        }
    }

    /// The last part of the path, as shown in a file tree. Names that are not valid Unicode
    /// have the invalid parts replaced.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The full path, on the machine of the project.
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn kind(&self) -> EntryKind {
        self.kind
    }

    pub fn is_directory(&self) -> bool {
        self.kind == EntryKind::Directory
    }

    /// The directory this entry is in. `None` for the folders of the worktree.
    pub fn parent(&self) -> Option<EntryId> {
        self.parent
    }

    pub fn listing(&self) -> &Listing {
        &self.listing
    }
}

/// The folders of a project and what has been read of them so far.
#[derive(Debug)]
pub struct Worktree {
    /// The folder the worktree was opened on, and those added after.
    folders: Vec<EntryId>,
    names: FileNames,
    /// Every entry seen so far. The root is the first; an entry is never removed, so an
    /// [`EntryId`] stays valid. An entry that is gone from the folder stays here too, only
    /// no directory lists it any more.
    entries: Vec<Entry>,
}

impl Worktree {
    /// Starts a worktree on the folder at `path`, which is its real, absolute path: links
    /// and `..` resolved. Nothing inside it is read yet.
    pub fn new(path: PathBuf) -> Self {
        Self {
            folders: vec![EntryId(0)],
            names: FileNames::new(&path, []),
            entries: vec![Entry::folder(path)],
        }
    }

    /// The folder the worktree was opened on.
    pub fn root(&self) -> EntryId {
        EntryId(0)
    }

    /// Every folder: the root, and those added, in that order.
    pub fn folders(&self) -> &[EntryId] {
        &self.folders
    }

    /// Adds the folder at `path`, which is its real, absolute path. Fails if it is one of
    /// the folders, is in one or has one in it: each file is in one place of the tree.
    pub fn add_folder(&mut self, path: PathBuf) -> io::Result<EntryId> {
        for folder in &self.folders {
            let folder = &self.entry(*folder).path;
            let (path, folder) = (path.as_path(), folder.as_path());
            let how = match (path.starts_with(folder), folder.starts_with(path)) {
                (true, true) => "is in the project already".to_owned(),
                (true, false) => format!("is in {}, which is in the project", folder.display()),
                (false, true) => format!("contains {}, of the project", folder.display()),
                (false, false) => continue,
            };
            let message = format!("{} {how}", path.display());
            return Err(io::Error::new(io::ErrorKind::AlreadyExists, message));
        }
        self.entries.push(Entry::folder(path));
        let id = EntryId(self.entries.len() - 1);
        self.folders.push(id);
        self.name_files();
        Ok(id)
    }

    /// Takes away a folder that was added; nothing happens on disk. Whether it did: the
    /// root stays, and any other entry.
    pub fn remove_folder(&mut self, id: EntryId) -> bool {
        let before = self.folders.len();
        let root = self.root();
        self.folders
            .retain(|folder| *folder != id || *folder == root);
        self.name_files();
        self.folders.len() < before
    }

    /// How the files of the folders are named.
    pub fn names(&self) -> &FileNames {
        &self.names
    }

    fn name_files(&mut self) {
        let mut paths = self.folders.iter().map(|id| self.entry(*id).path());
        let root = paths.next().unwrap_or(Path::new(""));
        self.names = FileNames::new(root, paths);
    }

    /// The folder that `path` is in, or is.
    pub fn folder_of(&self, path: &Path) -> Option<EntryId> {
        let mut folders = self.folders.iter().copied();
        folders.find(|folder| path.starts_with(&self.entry(*folder).path))
    }

    /// The folder that the entry `id` is in, or is.
    pub fn folder_with(&self, id: EntryId) -> EntryId {
        let above = std::iter::successors(Some(id), |id| self.entry(*id).parent);
        above.last().unwrap_or(id)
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
            Listing::NotLoaded | Listing::Loading | Listing::Unreadable(_) => &[],
        }
    }

    /// The path to ask the files for, to read the content of a directory for the first
    /// time; the answer goes to [`Self::listed`], and until then the directory is
    /// [`Listing::Loading`]. `None`, and nothing to ask, for a directory that was asked for
    /// before and for a file.
    ///
    /// Only this directory is read, not the ones inside it.
    pub fn start_loading(&mut self, id: EntryId) -> Option<PathBuf> {
        let entry = &mut self.entries[id.0];
        if !entry.is_directory() || entry.listing != Listing::NotLoaded {
            return None;
        }
        entry.listing = Listing::Loading;
        Some(entry.path.clone())
    }

    /// The paths of the directories that were asked for, and of the folders: what a tree drawn
    /// from the worktree may be showing, and so what is worth watching for changes.
    pub fn loaded_directories(&self) -> Vec<&Path> {
        let mut directories = Vec::new();
        let mut pending = self.folders.clone();
        while let Some(id) = pending.pop() {
            directories.push(self.entry(id).path());
            let loaded = |child: &&EntryId| self.entry(**child).listing != Listing::NotLoaded;
            pending.extend(self.children(id).iter().filter(loaded));
        }
        directories
    }

    /// Every directory that was read, with the path to ask the files for again, to see
    /// what changed; each answer goes to [`Self::listed`]. Directories nobody asked for
    /// stay unread, and one whose first answer has not come is not asked twice.
    pub fn to_refresh(&self) -> Vec<(EntryId, PathBuf)> {
        let mut directories = Vec::new();
        let mut pending = self.folders.clone();
        while let Some(id) = pending.pop() {
            let entry = self.entry(id);
            // An unreadable one is worth another try: it may be readable now.
            if matches!(entry.listing, Listing::Loaded(_) | Listing::Unreadable(_)) {
                directories.push((id, entry.path.clone()));
            }
            pending.extend(self.children(id));
        }
        directories
    }

    /// Takes what the files answered for the directory `id`, asked at `path`. Returns
    /// whether its listing is different now. An answer nobody is waiting for (the directory
    /// was never asked for, or `id` is of another worktree) is left aside.
    ///
    /// An entry that is still there (same name, still a file or still a directory) keeps
    /// its [`EntryId`] and, for a directory, what was loaded inside it. So a file tree drawn
    /// from the worktree keeps its expanded folders. A renamed entry is a new one.
    pub fn listed(&mut self, id: EntryId, path: &Path, answer: io::Result<Folder>) -> bool {
        let Some(entry) = self.entries.get(id.0).filter(|entry| entry.path == path) else {
            return false;
        };
        let old = match &entry.listing {
            Listing::NotLoaded => return false,
            Listing::Loaded(children) => children.clone(),
            Listing::Loading | Listing::Unreadable(_) => Vec::new(),
        };
        let answer = answer.and_then(|folder| {
            self.check_not_a_loop(id, &folder.real_path)?;
            Ok(folder)
        });
        let listing = match answer {
            Ok(folder) => {
                let children = folder.entries.into_iter().map(|found| {
                    let kind = match found.is_directory {
                        true => EntryKind::Directory,
                        false => EntryKind::File,
                    };
                    let same = |child: &&EntryId| {
                        let known = self.entry(**child);
                        known.name == found.name && known.kind == kind
                    };
                    match old.iter().find(same) {
                        Some(known) => *known,
                        None => {
                            self.entries.push(Entry {
                                path: path.join(&found.name),
                                name: found.name,
                                kind,
                                parent: Some(id),
                                listing: Listing::NotLoaded,
                                real_path: None,
                            });
                            EntryId(self.entries.len() - 1)
                        }
                    }
                });
                let children = children.collect();
                self.entries[id.0].real_path = Some(folder.real_path);
                Listing::Loaded(children)
            }
            Err(error) => Listing::Unreadable(error.to_string()),
        };
        let changed = listing != self.entry(id).listing;
        self.entries[id.0].listing = listing;
        changed
    }

    /// Refuses a directory that is really one of the directories containing it, reached
    /// through a link. Following it would show the same tree inside itself without end.
    fn check_not_a_loop(&self, id: EntryId, real_path: &Path) -> io::Result<()> {
        let mut ancestor = self.entry(id).parent;
        while let Some(current) = ancestor {
            let entry = self.entry(current);
            if entry.real_path.as_deref() == Some(real_path) {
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
    use crate::files::tests::now;
    use crate::{Files, LocalFiles};
    use std::fs;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A worktree on a folder of the disk.
    fn open(path: &Path) -> Worktree {
        Worktree::new(fs::canonicalize(path).unwrap())
    }

    /// Reads a directory from the disk, if it was not read before. What is known after.
    fn load(worktree: &mut Worktree, id: EntryId) -> &Listing {
        let files: Arc<dyn Files> = Arc::new(LocalFiles);
        if let Some(path) = worktree.start_loading(id) {
            worktree.listed(id, &path, now(files.folder(&path)));
        }
        worktree.entry(id).listing()
    }

    /// Reads again from the disk what was read. Whether anything is different.
    fn refresh(worktree: &mut Worktree) -> bool {
        let files: Arc<dyn Files> = Arc::new(LocalFiles);
        let mut changed = false;
        for (id, path) in worktree.to_refresh() {
            changed |= worktree.listed(id, &path, now(files.folder(&path)));
        }
        changed
    }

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
        load(worktree, id);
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
    fn folders_are_added_next_to_the_root_and_taken_away() {
        let mut worktree = Worktree::new("/work/app".into());
        let root = worktree.root();
        let lib = worktree.add_folder("/work/lib".into()).unwrap();
        assert_eq!(worktree.folders(), [root, lib]);
        assert_eq!(worktree.entry(lib).name(), "lib");
        assert_eq!(worktree.start_loading(lib), Some("/work/lib".into()));
        let inside = Folder {
            real_path: "/work/lib".into(),
            entries: vec![crate::Listed {
                name: "a.txt".into(),
                is_directory: false,
            }],
        };
        assert!(worktree.listed(lib, Path::new("/work/lib"), Ok(inside)));
        let file = worktree.children(lib)[0];
        assert_eq!(worktree.folder_with(file), lib);
        assert_eq!(worktree.folder_of(Path::new("/work/lib/x/y")), Some(lib));
        assert_eq!(worktree.folder_of(Path::new("/work/library")), None);
        let refreshed: Vec<_> = worktree.to_refresh().into_iter().map(|it| it.0).collect();
        assert_eq!(refreshed, [lib]);

        // One place in the tree for each file.
        for path in ["/work/lib", "/work/app/src", "/work"] {
            let error = worktree.add_folder(path.into()).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        }
        assert!(!worktree.remove_folder(root) && !worktree.remove_folder(file));
        assert!(worktree.remove_folder(lib));
        assert_eq!(worktree.folders(), [root]);
        assert_eq!(worktree.loaded_directories(), [Path::new("/work/app")]);
        assert_ne!(worktree.add_folder("/work/lib".into()).unwrap(), lib);
    }

    #[test]
    fn entries_have_a_name_a_path_and_a_kind() {
        let temp = TempDir::new();
        temp.file("src/main.rs").file("README.md");
        let mut worktree = open(&temp.0);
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
        let mut worktree = open(&temp.0);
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
        let mut worktree = open(&temp.0);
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
        assert_eq!(load(&mut worktree, top), &Listing::NotLoaded);
        assert_eq!(worktree.entry_count(), 5);
    }

    #[test]
    fn an_empty_directory_loads_as_empty() {
        let temp = TempDir::new();
        let mut worktree = open(&temp.0);
        let root = worktree.root();
        assert_eq!(load(&mut worktree, root), &Listing::Loaded(Vec::new()));
    }

    #[test]
    fn a_folder_that_is_a_file_or_is_not_there_says_why_and_an_answer_not_asked_for_is_left() {
        let temp = TempDir::new();
        temp.file("file.txt");
        for name in ["file.txt", "missing"] {
            let mut worktree = Worktree::new(temp.0.join(name));
            let root = worktree.root();
            let listing = load(&mut worktree, root);
            assert!(matches!(listing, Listing::Unreadable(_)), "{listing:?}");
        }

        let files: Arc<dyn Files> = Arc::new(LocalFiles);
        let mut worktree = open(&temp.0);
        let root = worktree.root();
        let path = worktree.entry(root).path().to_path_buf();
        // Nobody asked for the root yet; and while it is on its way it is not asked twice.
        assert!(!worktree.listed(root, &path, now(files.folder(&path))));
        assert!(worktree.to_refresh().is_empty());
        assert_eq!(worktree.start_loading(root), Some(path.clone()));
        assert_eq!(worktree.entry(root).listing(), &Listing::Loading);
        assert_eq!(worktree.start_loading(root), None);
        assert!(worktree.to_refresh().is_empty());
        // An answer for another path is not this directory's.
        let other = now(files.folder(&path));
        assert!(!worktree.listed(root, &path.join("file.txt"), other));
        assert!(worktree.listed(root, &path, now(files.folder(&path))));
        assert_eq!(worktree.to_refresh(), [(root, path)]);
    }

    #[cfg(unix)]
    #[test]
    fn a_directory_that_cannot_be_read_is_marked_and_the_rest_still_loads() {
        use std::os::unix::fs::PermissionsExt;
        let temp = TempDir::new();
        temp.file("locked/secret.txt").file("open/file.txt");
        let locked_path = temp.0.join("locked");
        fs::set_permissions(&locked_path, fs::Permissions::from_mode(0o000)).unwrap();

        let mut worktree = open(&temp.0);
        let root = worktree.root();
        assert_eq!(names(&mut worktree, root), ["locked/", "open/"]);
        let locked = child(&worktree, root, "locked");
        let open = child(&worktree, root, "open");
        let listing = load(&mut worktree, locked).clone();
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
        let mut worktree = open(&temp.0);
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
        assert!(!refresh(&mut worktree));

        // Created, deleted and renamed, at two levels; and a change inside `docs`, which
        // was never loaded.
        temp.file("new.txt").file("src/lib.rs").file("docs/more.md");
        fs::remove_file(temp.0.join("readme.md")).unwrap();
        fs::rename(
            temp.0.join("src/deep/file.rs"),
            temp.0.join("src/deep/renamed.rs"),
        )
        .unwrap();
        assert!(refresh(&mut worktree));
        assert!(!refresh(&mut worktree));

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
        let mut worktree = open(&temp.0);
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
        assert!(refresh(&mut worktree));
        assert_eq!(names(&mut worktree, root), ["sub/", "thing/"]);
        assert_ne!(child(&worktree, root, "thing"), thing);

        // A loaded directory that is deleted is gone from the tree; the old id still
        // answers, it is just not listed any more.
        fs::remove_dir_all(temp.0.join("sub")).unwrap();
        assert!(refresh(&mut worktree));
        assert_eq!(names(&mut worktree, root), ["thing/"]);
        assert_eq!(worktree.entry(sub).name(), "sub");

        // The whole folder gone: the root says why it cannot be read. Back again: it can.
        fs::remove_dir_all(&temp.0).unwrap();
        assert!(refresh(&mut worktree));
        assert!(matches!(
            worktree.entry(root).listing(),
            Listing::Unreadable(_)
        ));
        temp.file("back.txt");
        assert!(refresh(&mut worktree));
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

        let mut worktree = open(&temp.0);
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
        assert!(matches!(load(&mut worktree, up), Listing::Unreadable(_)));
        assert!(worktree.children(up).is_empty());
        // A link to a directory elsewhere is.
        let sideways = child(&worktree, sub, "sideways");
        assert_eq!(load(&mut worktree, sideways), &Listing::Loaded(Vec::new()));
    }
}
