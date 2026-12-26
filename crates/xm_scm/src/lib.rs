//! The model of source control: the repositories of the folders the user has open, and what
//! their providers say of each (decision-82). It knows no tool: a repository is a folder with
//! a marker of a provider in it, and what it is and what changed in it are the provider's
//! words. No UI and no plugin code.
//!
//! [`find`] says which folders are repositories; [`Repositories`] keeps those that are open.

pub mod find;
mod graph;
mod history;

use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

pub use find::{Found, Markers};
pub use graph::{Graph, GraphRow, Line};
pub use history::{Commit, CommitName, HistoryPage, HistoryQuery, NameKind};

/// Names an open repository. Never used again: one that is closed and found later has another.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RepositoryId(pub u64);

/// What a repository is among the others.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RepositoryKind {
    /// One that stands on its own.
    Main,
    /// Another folder of files of a repository, with a head of its own.
    Worktree,
    /// A repository kept inside another, at a version that one names.
    Submodule,
}

/// Where a repository is: what the files in its folder are a version of. The words are the
/// provider's, for the user.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Head {
    pub name: String,
    /// It is on no branch.
    pub is_detached: bool,
    /// What it follows somewhere else.
    pub upstream: Option<String>,
    /// How many versions it has that the upstream does not, and the other way round.
    pub ahead: u32,
    pub behind: u32,
    /// Something that was started and is not finished, such as a merge.
    pub operation: Option<String>,
}

/// What a provider says a repository is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RepositoryInfo {
    pub name: String,
    pub kind: RepositoryKind,
    /// The folder of the one it belongs to, for a worktree or a submodule. It may not be open.
    pub parent: Option<PathBuf>,
    pub head: Option<Head>,
    /// The folders where the provider keeps more of it than under its marker, for it to be
    /// told when something changes there.
    pub watched: Vec<PathBuf>,
    /// The provider's names for what can be done now and not always.
    pub offers: Vec<String>,
    /// What a file on disk is compared with, for the marks beside its text.
    pub base: Option<FileVersion>,
    /// Those that a changed file can be opened in as it was, in the order of the menu, each
    /// with another id.
    pub versions: Vec<FileVersion>,
    /// What its history holds now, if it has one to show: read again when this is another.
    pub history: Option<String>,
}

/// A version of the files of a repository, as its provider knows it and as the user does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileVersion {
    pub id: String,
    pub title: String,
    /// What it holds now, if the provider has a name for that: while it is the same, so is
    /// every file.
    pub stamp: Option<String>,
}

/// The two versions of a file to look at beside one another.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Comparison {
    pub old: FileVersion,
    /// `None` for the file on disk, with what is not saved.
    pub new: Option<FileVersion>,
}

impl ChangeGroup {
    /// Whether nothing on disk is needed to show what changed: both versions are the provider's.
    pub fn compares_versions(&self) -> bool {
        self.compare.as_ref().is_some_and(|it| it.new.is_some())
    }
}

/// What happened to a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FileState {
    Modified,
    /// It is something else now, such as a link in place of a file.
    TypeChanged,
    Added,
    Deleted,
    Renamed,
    Copied,
    Untracked,
    Conflict,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangedFile {
    /// From the folder of the repository, with `/`.
    pub path: String,
    pub state: FileState,
    /// Where one that was renamed or copied comes from.
    pub original_path: Option<String>,
}

/// Files that changed in the same way, as the provider sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangeGroup {
    /// The provider's name for it, unique in the repository.
    pub id: String,
    pub label: String,
    pub files: Vec<ChangedFile>,
    /// What is compared for each of them: see [`Repository::path_in`].
    pub compare: Option<Comparison>,
}

/// Something else that a repository has, as work that was put aside.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListItem {
    /// The provider's name for it, unique in its list.
    pub id: String,
    pub title: String,
    /// Said after the title.
    pub note: Option<String>,
    /// The name of its picture, which may be none that there is.
    pub icon: Option<String>,
}

/// Items of one kind, in the provider's order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ItemList {
    /// The provider's name for it, unique among the lists and the groups of the repository.
    pub id: String,
    pub label: String,
    pub items: Vec<ListItem>,
}

/// Files that are not the same in two versions, which a provider has on a page of their own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangeSet {
    /// As a group that is in no list: `id` is unique among the sets, and there is something to
    /// compare.
    pub changes: ChangeGroup,
    /// Said beside the names of the versions.
    pub note: Option<String>,
    /// What is known of its files before they are read, by their paths.
    pub about: HashMap<String, AboutFile>,
    pub switches: Vec<SetSwitch>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AboutFile {
    /// How many lines were removed and added.
    pub counts: Option<[usize; 2]>,
    /// Written by a tool, and not shown until it is asked for.
    pub is_generated: bool,
}

/// Something of a set that the user has one way or the other.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetSwitch {
    pub id: String,
    pub label: String,
    pub is_on: bool,
}

/// What the user did with a set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SetEvent {
    /// Its page is not there any more.
    Closed,
    /// This one is like this now.
    Switched(SetSwitch),
}

impl ChangeGroup {
    /// Leaves out what a provider should not say: a file that is not inside the folder of the
    /// repository, and a second time of one.
    pub fn sanitize(&mut self) {
        let mut paths = HashSet::new();
        self.files.retain_mut(|it| {
            let Some(path) = inside(&it.path) else {
                return false;
            };
            it.path = path;
            // Only these come from another.
            let is_from = matches!(it.state, FileState::Renamed | FileState::Copied);
            let original = it.original_path.take().filter(|_| is_from);
            it.original_path = original.and_then(|it| inside(&it));
            paths.insert(it.path.clone())
        });
    }
}

/// How many switches a set can have: there is no room for more.
const MOST_SWITCHES: usize = 4;

impl ChangeSet {
    /// As [`ChangeGroup::sanitize`], and a second time of a switch.
    pub fn sanitize(&mut self) {
        self.changes.sanitize();
        let about = std::mem::take(&mut self.about).into_iter();
        let about = about.filter_map(|(path, about)| Some((inside(&path)?, about)));
        self.about = about.collect();
        let mut ids = HashSet::new();
        self.switches.retain(|it| ids.insert(it.id.clone()));
        self.switches.truncate(MOST_SWITCHES);
    }
}

/// How many folders a provider can have watched for one repository.
const MOST_WATCHED: usize = 16;
/// How many versions a changed file can be opened in.
const MOST_VERSIONS: usize = 8;

/// How many lists a repository can have, and items each of them.
const MOST_LISTS: usize = 16;
const MOST_ITEMS: usize = 10_000;

/// How many ignored files and folders of a repository are kept.
const MOST_IGNORED: usize = 100_000;

/// A repository that is open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Repository {
    pub id: RepositoryId,
    /// Its provider.
    pub owner: Arc<str>,
    pub root: PathBuf,
    /// The name in its folder that marks it.
    pub marker: String,
    /// `None` until the provider says what it is, and for a folder that only looks like one.
    pub info: Option<RepositoryInfo>,
    /// In the provider's order.
    pub groups: Vec<ChangeGroup>,
    /// What else it has: see [`Self::shown_lists`].
    pub lists: Vec<ItemList>,
    /// Whether its provider has said what changed in it, which may be nothing.
    pub has_told_changes: bool,
    /// The files that are not to be in it, and the folders with all that is in them, as paths
    /// from its folder: see [`Self::ignores`].
    pub ignored: Arc<HashSet<String>>,
    /// Another number each time that the provider says something of it, also if that is the
    /// same: what a file is in a version may be something else then.
    pub revision: u64,
}

impl Repository {
    /// Whether the file or the folder at `path`, from the folder of the repository, is ignored:
    /// itself, or a folder it is in.
    pub fn ignores(&self, path: &str) -> bool {
        let folders = path.match_indices('/').map(|(at, _)| &path[..at]);
        !self.ignored.is_empty() && folders.chain([path]).any(|it| self.ignored.contains(it))
    }

    /// The lists that have something, each with its place among all. Not one that has the id of a
    /// group: which of the two is meant could not be told.
    pub fn shown_lists(&self) -> impl Iterator<Item = (usize, &ItemList)> {
        let is_group = |id: &str| self.groups.iter().any(|it| it.id == id);
        let lists = self.lists.iter().enumerate();
        lists.filter(move |(_, it)| !it.items.is_empty() && !is_group(&it.id))
    }

    /// Where the file that is now at `path` is in the version `version`: where it was before,
    /// if it was renamed or copied since that one, as a group that compares with it says.
    pub fn path_in<'a>(&'a self, version: &str, path: &'a str) -> &'a str {
        let is_old = |group: &&ChangeGroup| {
            let compare = group.compare.as_ref();
            compare.is_some_and(|it| it.old.id == version)
        };
        let mut files = self.groups.iter().filter(is_old).flat_map(|it| &it.files);
        let file = files.find(|file| file.path == path);
        let original = file.and_then(|file| file.original_path.as_deref());
        original.unwrap_or(path)
    }
}

/// The repositories that are open, of every provider: sorted by folder.
#[derive(Debug, Default)]
pub struct Repositories {
    all: Vec<Repository>,
    last: u64,
}

impl Repositories {
    /// The folder `root`, which holds `marker`, is a repository of `owner` from now on. `None`
    /// if it already is.
    pub fn open(&mut self, owner: &str, root: &Path, marker: &str) -> Option<RepositoryId> {
        if self.at(owner, root).is_some() {
            return None;
        }
        self.last += 1;
        let id = RepositoryId(self.last);
        let at = self.all.partition_point(|it| *it.root <= *root);
        let repository = Repository {
            id,
            owner: owner.into(),
            root: root.into(),
            marker: marker.into(),
            info: None,
            groups: Vec::new(),
            lists: Vec::new(),
            has_told_changes: false,
            ignored: Arc::default(),
            revision: 0,
        };
        self.all.insert(at, repository);
        Some(id)
    }

    /// It is not one any more: what was said of it goes.
    pub fn close(&mut self, id: RepositoryId) {
        self.all.retain(|it| it.id != id);
    }

    /// None of `owner` is, as when a plugin is unloaded.
    pub fn close_all_of(&mut self, owner: &str) {
        self.all.retain(|it| *it.owner != *owner);
    }

    /// `owner` says what its repository `id` is, in place of what it said before. Whether it
    /// was taken: not of one that is not open, or not its own.
    pub fn set_info(&mut self, owner: &str, id: RepositoryId, mut info: RepositoryInfo) -> bool {
        let Some(repository) = self.its(owner, id) else {
            return false;
        };
        // One that stands on its own belongs to none, and none belongs to itself.
        let root = &repository.root;
        let is_main = info.kind == RepositoryKind::Main;
        info.parent = info.parent.filter(|it| !is_main && it != root);
        // What is in its own folder is known already, and so is all that is around it.
        info.watched
            .retain(|it| it.is_absolute() && !root.starts_with(it));
        info.watched.truncate(MOST_WATCHED);
        let mut ids = HashSet::new();
        info.versions.retain(|it| ids.insert(it.id.clone()));
        info.versions.truncate(MOST_VERSIONS);
        repository.info = Some(info);
        repository.revision += 1;
        true
    }

    /// `owner` says what changed in its repository `id`, in place of what it said before.
    /// Left out: a second group with an id, a second time of a file in a group, and a file
    /// that is not inside the folder. Whether it was taken, as [`Self::set_info`].
    pub fn set_changes(&mut self, owner: &str, id: RepositoryId, groups: Vec<ChangeGroup>) -> bool {
        let Some(repository) = self.its(owner, id) else {
            return false;
        };
        let mut ids = HashSet::new();
        let first = |group: &ChangeGroup| ids.insert(group.id.clone());
        repository.groups = groups.into_iter().filter(first).collect();
        repository.groups.iter_mut().for_each(ChangeGroup::sanitize);
        repository.has_told_changes = true;
        repository.revision += 1;
        true
    }

    /// `owner` says what else its repository `id` has, in place of what it said before. Left out:
    /// a second list with an id, a second item of a list with one, and those that are too many.
    /// Whether it was taken, as [`Self::set_info`]. The revision stays, as with what is ignored.
    pub fn set_lists(&mut self, owner: &str, id: RepositoryId, mut lists: Vec<ItemList>) -> bool {
        let Some(repository) = self.its(owner, id) else {
            return false;
        };
        let mut ids = HashSet::new();
        lists.retain(|it| ids.insert(it.id.clone()));
        lists.truncate(MOST_LISTS);
        for list in &mut lists {
            let mut ids = HashSet::new();
            list.items.retain(|it| ids.insert(it.id.clone()));
            list.items.truncate(MOST_ITEMS);
        }
        repository.lists = lists;
        true
    }

    /// `owner` says what is ignored in its repository `id`, in place of what it said before: the
    /// first [`MOST_IGNORED`]. Not one that is not inside the folder. Whether it was taken, as
    /// [`Self::set_info`]. The revision stays: what a file is in a version is the same.
    pub fn set_ignored(&mut self, owner: &str, id: RepositoryId, paths: &[String]) -> bool {
        let Some(repository) = self.its(owner, id) else {
            return false;
        };
        let paths = paths.iter().take(MOST_IGNORED);
        repository.ignored = Arc::new(paths.filter_map(|it| inside(it)).collect());
        true
    }

    /// Something is said of it that is not kept here: see [`Repository::revision`].
    pub fn revise(&mut self, id: RepositoryId) {
        let mut all = self.all.iter_mut();
        if let Some(repository) = all.find(|it| it.id == id) {
            repository.revision += 1;
        }
    }

    pub fn get(&self, id: RepositoryId) -> Option<&Repository> {
        self.all.iter().find(|it| it.id == id)
    }

    /// The one of `owner` in the folder `root`.
    pub fn at(&self, owner: &str, root: &Path) -> Option<&Repository> {
        let mut all = self.all.iter();
        all.find(|it| it.root == root && *it.owner == *owner)
    }

    pub fn iter(&self) -> impl Iterator<Item = &Repository> {
        self.all.iter()
    }

    fn its(&mut self, owner: &str, id: RepositoryId) -> Option<&mut Repository> {
        let mut all = self.all.iter_mut();
        all.find(|it| it.id == id && *it.owner == *owner)
    }
}

/// Of `repositories`, the one that the file at `path` belongs to: the innermost.
pub fn repository_of<'a>(
    repositories: impl Iterator<Item = &'a Repository>,
    path: &Path,
) -> Option<&'a Repository> {
    let around = repositories.filter(|it| path.starts_with(&it.root));
    around.reduce(|inner, it| {
        let is_deeper = it.root.components().count() > inner.root.components().count();
        if is_deeper { it } else { inner }
    })
}

/// `path`, as a provider says it, with one `/` between its parts and none at its ends: a
/// folder may be said with one after it. `None` if it is not inside the folder it is from.
fn inside(path: &str) -> Option<String> {
    let part = |part| match part {
        Component::Normal(part) => part.to_str(),
        _ => None,
    };
    let parts: Option<Vec<&str>> = Path::new(path).components().map(part).collect();
    parts.filter(|it| !it.is_empty()).map(|it| it.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str) -> ChangedFile {
        ChangedFile {
            path: path.into(),
            state: FileState::Modified,
            original_path: None,
        }
    }

    fn group(id: &str, files: &[&str]) -> ChangeGroup {
        ChangeGroup {
            id: id.into(),
            label: id.to_uppercase(),
            files: files.iter().map(|path| file(path)).collect(),
            compare: None,
        }
    }

    #[test]
    fn a_repository_has_lists_of_other_things() {
        let list = |id: &str, items: &[&str]| ItemList {
            id: id.into(),
            label: id.to_uppercase(),
            items: items
                .iter()
                .map(|it| ListItem {
                    id: (*it).into(),
                    title: (*it).into(),
                    note: None,
                    icon: None,
                })
                .collect(),
        };
        let mut all = Repositories::default();
        let id = all.open("git", Path::new("/w"), ".git").unwrap();
        all.set_changes("git", id, vec![group("changes", &["a"])]);
        let said = vec![
            list("stashes", &["one", "two", "one"]),
            list("remotes", &[]),
            list("stashes", &["three"]),
            list("changes", &["four"]),
        ];
        assert!(!all.set_lists("other", id, said.clone()));
        assert!(all.set_lists("git", id, said));
        let shown = |all: &Repositories| {
            let its = all.get(id).unwrap();
            let lists = its.shown_lists();
            let lists = lists.map(|(at, it)| (at, it.id.clone(), it.items.len()));
            lists.collect::<Vec<_>>()
        };
        assert_eq!(shown(&all), [(0, "stashes".into(), 2)]);
        all.set_lists("git", id, Vec::new());
        assert!(shown(&all).is_empty());
    }

    #[test]
    fn a_file_belongs_to_the_innermost_repository() {
        let mut all = Repositories::default();
        for root in ["/w/ide", "/w", "/w/ide/vendor/lib", "/w/idea"] {
            all.open("git", Path::new(root), ".git").unwrap();
        }
        let of = |path: &str| {
            let found = repository_of(all.iter(), Path::new(path));
            found.map(|it| it.root.to_str().unwrap())
        };
        assert_eq!(of("/w/notes.md"), Some("/w"));
        assert_eq!(of("/w/ide/src/main.rs"), Some("/w/ide"));
        assert_eq!(of("/w/ide/vendor/lib/a.c"), Some("/w/ide/vendor/lib"));
        assert_eq!(of("/w/idea/a"), Some("/w/idea"));
        assert_eq!(of("/other/a"), None);
        // In the order of their folders, whatever the one they were found in.
        let roots: Vec<_> = all.iter().map(|it| it.root.to_str().unwrap()).collect();
        assert_eq!(roots, ["/w", "/w/ide", "/w/ide/vendor/lib", "/w/idea"]);
    }

    #[test]
    fn what_is_said_is_kept_for_an_open_repository_of_who_says_it() {
        let mut all = Repositories::default();
        let root = Path::new("/w");
        let id = all.open("git", root, ".git").unwrap();
        assert_eq!(all.open("git", root, ".git"), None);
        // Another provider may take the same folder for one of its own.
        let other = all.open("hg", root, ".hg").unwrap();

        let info = |kind, parent: &str| RepositoryInfo {
            name: "w".into(),
            kind,
            parent: Some(parent.into()),
            head: None,
            watched: ["/main/kept", "here", "/", "/w", "/w/.git/more"]
                .map(Into::into)
                .into(),
            offers: Vec::new(),
            base: None,
            versions: (["head", "head"].into_iter())
                .chain(["1", "2", "3", "4", "5", "6", "7", "8"])
                .map(|id| FileVersion {
                    id: id.into(),
                    title: id.into(),
                    stamp: None,
                })
                .collect(),
            history: None,
        };
        let parent = |all: &Repositories| all.get(id).unwrap().info.clone().unwrap().parent;
        assert!(all.set_info("git", id, info(RepositoryKind::Worktree, "/main")));
        assert_eq!(parent(&all), Some("/main".into()));
        // Neither the folder itself, nor one it is in, nor one that is nowhere.
        let watched = &all.get(id).unwrap().info.as_ref().unwrap().watched;
        assert_eq!(
            watched[..],
            ["/main/kept", "/w/.git/more"].map(PathBuf::from)
        );
        // Each version once, and not very many.
        let versions = &all.get(id).unwrap().info.as_ref().unwrap().versions;
        let ids: Vec<&str> = versions.iter().map(|it| it.id.as_str()).collect();
        assert_eq!(ids, ["head", "1", "2", "3", "4", "5", "6", "7"]);
        assert!(all.set_info("git", id, info(RepositoryKind::Worktree, "/w")));
        assert_eq!(parent(&all), None);
        assert!(all.set_info("git", id, info(RepositoryKind::Main, "/main")));
        assert_eq!(parent(&all), None);
        assert!(!all.set_info("git", other, info(RepositoryKind::Main, "/")));

        let said = vec![
            group("staged", &["a", "b/c", "a", "../out", "/abs", ""]),
            group("changes", &["a"]),
            group("staged", &["d"]),
        ];
        assert!(all.set_changes("git", id, said));
        let kept = [group("staged", &["a", "b/c"]), group("changes", &["a"])];
        assert_eq!(all.get(id).unwrap().groups, kept);
        // All of it is replaced.
        // A folder may be said with a `/` after it.
        let said = vec![group("changes", &["nested/", "x//y", "nested", "/", ""])];
        assert!(all.set_changes("git", id, said));
        let files = &all.get(id).unwrap().groups[0].files;
        assert_eq!(files[..], [file("nested"), file("x/y")]);
        assert!(all.set_changes("git", id, vec![group("changes", &[])]));
        assert_eq!(all.get(id).unwrap().groups, [group("changes", &[])]);

        // One that is found again is another, and what is late for the first is dropped.
        all.close(id);
        assert!(!all.set_changes("git", id, Vec::new()));
        let again = all.open("git", root, ".git").unwrap();
        assert!(again > other);
        all.close_all_of("git");
        assert_eq!(all.iter().map(|it| it.id).collect::<Vec<_>>(), [other]);
    }

    #[test]
    fn what_is_in_an_ignored_folder_is_ignored() {
        let mut all = Repositories::default();
        let id = all.open("git", Path::new("/a"), ".git").unwrap();
        let ignored = ["target/", "web/node_modules", "a.log", "../out", "/abs", ""];
        let ignored = ignored.map(str::to_owned);
        assert!(all.set_ignored("git", id, &ignored));
        assert!(!all.set_ignored("other", id, &[]));
        let ignores = |all: &Repositories, path: &str| all.get(id).unwrap().ignores(path);
        for path in ["target", "target/debug/x", "web/node_modules/y", "a.log"] {
            assert!(ignores(&all, path), "{path}");
        }
        for path in ["web", "targets", "src/target", "web/a.log", "out", "abs"] {
            assert!(!ignores(&all, path), "{path}");
        }
        assert!(all.set_ignored("git", id, &[]));
        assert!(!ignores(&all, "target"));
        // However many are said.
        let many: Vec<_> = (0..MOST_IGNORED + 1).map(|at| at.to_string()).collect();
        assert!(all.set_ignored("git", id, &many));
        assert!(ignores(&all, "99999") && !ignores(&all, "100000"));
    }

    #[test]
    fn a_file_is_where_it_was_in_the_version_it_is_compared_with() {
        let mut all = Repositories::default();
        let id = all.open("git", Path::new("/a"), ".git").unwrap();
        let version = |id: &str| FileVersion {
            id: id.into(),
            title: id.into(),
            stamp: None,
        };
        let group = |id: &str, state, from: &str| ChangeGroup {
            files: vec![ChangedFile {
                path: "src/new".into(),
                state,
                original_path: Some(from.into()),
            }],
            compare: Some(Comparison {
                old: version(id),
                new: None,
            }),
            ..self::group(id, &[])
        };
        let renamed = group("head", FileState::Renamed, "src//old");
        // Said of one that is not renamed, or of a place outside, it is nothing.
        let modified = group("index", FileState::Modified, "other");
        let outside = group("stash", FileState::Copied, "../old");
        let before = all.get(id).unwrap().revision;
        let groups = vec![renamed, modified, outside];
        assert!(all.set_changes("git", id, groups.clone()));
        let repository = all.get(id).unwrap();
        assert_eq!(repository.path_in("head", "src/new"), "src/old");
        assert_eq!(repository.path_in("index", "src/new"), "src/new");
        assert_eq!(repository.path_in("stash", "src/new"), "src/new");
        assert_eq!(repository.path_in("head", "src/other"), "src/other");

        // The same said again may be of other contents; what is not taken is not.
        let once = repository.revision;
        assert_ne!(once, before);
        assert!(all.set_changes("git", id, groups.clone()));
        let twice = all.get(id).unwrap().revision;
        assert_ne!(twice, once);
        assert!(!all.set_changes("other", id, groups));
        assert_eq!(all.get(id).unwrap().revision, twice);
    }
}
