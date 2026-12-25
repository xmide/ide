//! The model of source control: the repositories of the folders the user has open, and what
//! their providers say of each (decision-82). It knows no tool: a repository is a folder with
//! a marker of a provider in it, and what it is and what changed in it are the provider's
//! words. No UI and no plugin code.
//!
//! [`find`] says which folders are repositories; [`Repositories`] keeps those that are open.

pub mod find;

use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

pub use find::{Found, Markers};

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
}

/// What happened to a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FileState {
    Modified,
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
}

/// How many folders a provider can have watched for one repository.
const MOST_WATCHED: usize = 16;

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
        repository.info = Some(info);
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
        for group in &mut repository.groups {
            let mut paths = HashSet::new();
            group.files.retain_mut(|it| {
                let Some(path) = inside(&it.path) else {
                    return false;
                };
                it.path = path;
                paths.insert(it.path.clone())
            });
        }
        true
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
        }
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
}
