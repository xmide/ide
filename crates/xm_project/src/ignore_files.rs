//! What git ignores, by the ignore files of the folders that are gone through.
//!
//! - The crate `ignore` has the rules, but opens the files itself, whatever they are: a
//!   `.gitignore` that leads to a pipe would be waited for, and one that leads to a device may
//!   never end. A repository can bring such a link. So they are read here, only if they are files
//!   and not too large ([`MOST`]), and the crate says what matches. One that is not read is as if it
//!   were not there.
//! - The rules are those of the crate, with a `.gitignore` that counts in a git repository or not.
//!   Of the files of one kind the nearest that says something counts. A `.ignore` goes before a
//!   `.gitignore`, that before `.git/info/exclude`, and that before the file git has for the user.
//! - A link to a file is followed, as the crate does and git itself does not: some share one file
//!   between projects that way, and what it leaves out is not to come to the list for that.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use ignore::gitignore::{Gitignore, GitignoreBuilder};
use ignore::{DirEntry, WalkBuilder};

use crate::file::{read_bytes, read_whole};

/// How many bytes the ignore files of a folder may have, together with those of the folders it is
/// in. What a line becomes takes up to a thousand times its size in memory, and all of these are
/// kept while the walk is in the folder.
const MOST: u64 = 256 * 1024;

/// Goes through `folder`, hidden files too. What `is_wanted` is false for is left out, with what is
/// in it, and so is what git ignores, if `rules`.
pub fn walk_folder(
    folder: &Path,
    rules: bool,
    is_wanted: impl Fn(&DirEntry) -> bool + Send + Sync + 'static,
) -> WalkBuilder {
    let rules = rules.then(IgnoreFiles::new);
    let mut walk = WalkBuilder::new(folder);
    walk.standard_filters(false).filter_entry(move |entry| {
        is_wanted(entry) && !rules.as_ref().is_some_and(|it| it.ignores(entry))
    });
    walk
}

struct IgnoreFiles {
    /// The file that git has for all the repositories of the user.
    of_user: Gitignore,
    way: Mutex<Way>,
}

/// Where the walk is: it goes through all of a folder before the next.
#[derive(Default)]
struct Way {
    /// The folder that is gone through, and where it is with no links on the way.
    root: Option<(PathBuf, PathBuf)>,
    /// The folder of the last entry, as the walk has it: the last of `folders`.
    parent: PathBuf,
    /// Those from the top of the disk to where the walk is.
    folders: Vec<Folder>,
}

struct Folder {
    path: PathBuf,
    /// Of `.ignore`, of `.gitignore` and of `.git/info/exclude`.
    rules: [Gitignore; 3],
    /// How many bytes the ignore files of the folders in it may have.
    left: u64,
}

impl IgnoreFiles {
    fn new() -> Self {
        Self {
            of_user: Gitignore::global().0,
            way: Mutex::default(),
        }
    }

    /// Whether git ignores `entry`, which is in a folder that it does not.
    fn ignores(&self, entry: &DirEntry) -> bool {
        let mut way = self.way.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(path) = way.go_to(entry) else {
            return false;
        };
        let is_dir = entry.file_type().is_some_and(|kind| kind.is_dir());
        let said = |kind: usize| {
            let nearest_first = way.folders.iter().rev();
            let mut said = nearest_first.map(|it| it.rules[kind].matched(&path, is_dir));
            said.find(|it| !it.is_none())
        };
        let said = (0..3).find_map(said);
        said.unwrap_or_else(|| self.of_user.matched(&path, is_dir))
            .is_ignore()
    }
}

impl Way {
    /// Has the folders that `entry` is in, and gives where it is with no links on the way.
    fn go_to(&mut self, entry: &DirEntry) -> Option<PathBuf> {
        let walked = entry.path().parent()?;
        // Most are in the folder of the one before.
        if self.parent.as_os_str() == walked.as_os_str()
            && let Some(folder) = self.folders.last()
        {
            return Some(folder.path.join(entry.file_name()));
        }
        let root = entry.path().ancestors().nth(entry.depth())?;
        if self.root.as_ref().is_none_or(|(known, _)| known != root) {
            let real = root.canonicalize().unwrap_or_else(|_| root.into());
            self.root = Some((root.into(), real));
        }
        let (_, real) = self.root.as_ref()?;
        let path = real.join(entry.path().strip_prefix(root).ok()?);
        let parent = path.parent()?;
        while self
            .folders
            .pop_if(|it| !parent.starts_with(&it.path))
            .is_some()
        {}
        let last = self.folders.last().map(|it| it.path.as_path());
        let missing = parent.ancestors().take_while(|it| Some(*it) != last);
        let missing: Vec<_> = missing.collect();
        for folder in missing.into_iter().rev() {
            let left = self.folders.last().map_or(MOST, |it| it.left);
            self.folders.push(Folder::read(folder, left));
        }
        self.parent = walked.into();
        Some(path)
    }
}

impl Folder {
    fn read(path: &Path, mut left: u64) -> Self {
        let exclude = git_folder(path).map(|it| it.join("info/exclude"));
        let files = [
            Some(path.join(".ignore")),
            Some(path.join(".gitignore")),
            exclude,
        ];
        let rules = files.map(|file| {
            file.and_then(|it| rules_in(&it, path, &mut left))
                .unwrap_or_else(Gitignore::empty)
        });
        Self {
            path: path.into(),
            rules,
            left,
        }
    }
}

/// What `file` says of what is in `folder`, if it has no more than the bytes that are `left`. A line
/// that is not right is left out, as git does.
fn rules_in(file: &Path, folder: &Path, left: &mut u64) -> Option<Gitignore> {
    let bytes = read_bytes(file, *left).ok()?;
    *left = left.saturating_sub(bytes.len() as u64);
    let mut rules = GitignoreBuilder::new(folder);
    let bytes = bytes.strip_prefix("\u{feff}".as_bytes()).unwrap_or(&bytes);
    for line in bytes.split(|it| *it == b'\n') {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if let Ok(line) = std::str::from_utf8(line) {
            let _ = rules.add_line(None, line);
        }
    }
    rules.build().ok()
}

/// The root of the git repository that `folder` is in, if it is in one, and that of its first checkout if
/// it is in another worktree of it.
pub fn repository_roots(folder: &Path) -> Vec<PathBuf> {
    let is_root = |it: &&Path| fs::symlink_metadata(it.join(".git")).is_ok();
    let Some(root) = folder.ancestors().find(is_root) else {
        return Vec::new();
    };
    let first = git_folder(root).and_then(|it| fs::canonicalize(it).ok());
    let first = first.filter(|it| it.ends_with(".git"));
    let first = first.and_then(|it| it.parent().map(Path::to_path_buf));
    let first = first.filter(|it| it != root);
    [root.to_path_buf()].into_iter().chain(first).collect()
}

/// Where git keeps what is its own of the repository in `folder`. In another worktree of one a
/// file says it.
fn git_folder(folder: &Path) -> Option<PathBuf> {
    let git = folder.join(".git");
    if !fs::metadata(&git).ok()?.is_file() {
        return Some(git);
    }
    let first_line = |file: &Path| Some(read_whole(file).ok()?.lines().next()?.to_owned());
    let git = folder.join(first_line(&git)?.strip_prefix("gitdir: ")?);
    let common = first_line(&git.join("commondir"))?;
    Some(git.join(common))
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::symlink;
    use std::time::{Duration, Instant};

    use super::*;
    use crate::file::tests::soon;
    use crate::{FileIndex, SearchQuery, SearchScope, TextSearch};

    /// A folder with these files, deleted when dropped.
    struct TestFolder(PathBuf);

    impl TestFolder {
        fn new(name: &str, files: &[(&str, &[u8])]) -> Self {
            let folder =
                std::env::temp_dir().join(format!("xm_ignore-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&folder);
            for (file, text) in files {
                let path = folder.join(file);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, text).unwrap();
            }
            Self(folder)
        }
    }

    impl Drop for TestFolder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// What a walk gives, from `root`.
    fn names(walk: &WalkBuilder, root: &Path) -> Vec<String> {
        let paths = walk.build().flatten().map(|it| it.into_path());
        let names = paths.map(|it| it.strip_prefix(root).unwrap_or(&it).to_owned());
        names.map(|it| it.to_str().unwrap().to_owned()).collect()
    }

    fn is_wanted(entry: &DirEntry) -> bool {
        entry.file_name() != ".git"
    }

    #[test]
    fn the_root_of_a_repository_is_that_of_its_first_checkout() {
        let files: [(&str, &[u8]); 5] = [
            ("main/a/b.txt", b""),
            ("main/.git/worktrees/work/commondir", b"../..\n"),
            ("work/.git", b"gitdir: ../main/.git/worktrees/work\n"),
            ("work/a/b.txt", b""),
            // Of another repository in this one.
            ("part/.git", b"gitdir: ../main/.git/modules/part\n"),
        ];
        let folder = TestFolder::new("root", &files);
        let real = fs::canonicalize(&folder.0).unwrap();
        for (its, roots) in [
            ("main/a", &["main"][..]),
            ("work/a", &["work", "main"]),
            ("part", &["part"]),
        ] {
            let roots: Vec<_> = roots.iter().map(|it| real.join(it)).collect();
            assert_eq!(repository_roots(&real.join(its)), roots, "{its}");
        }
        assert!(repository_roots(&real).is_empty());
    }

    #[test]
    fn the_rules_are_those_of_the_crate() {
        let folder = TestFolder::new(
            "rules",
            &[
                // Over the folder that is gone through.
                (".gitignore", b"*.over\n/work/anchored\nwork/sub/deep\n"),
                (".ignore", b"*.dot\n!kept.over\n"),
                ("work/.gitignore", b"\xef\xbb\xbf*.log\r\n!keep.log\r\n/top\ntarget/\n#x\n\\#y\nz  \n\xff\n[\na/**/b\n!\n*.un\n"),
                ("work/.ignore", b"!un.un\n*.mine\n"),
                ("work/.git/info/exclude", b"*.out\n!no.over\nkeep.log\n"),
                ("work/sub/.gitignore", b"!*.log\n*.rs\n!/in/x.rs\n*.mine\n!un.un\n"),
                ("work/sub/.ignore", b"!a.mine\n"),
                // Another worktree of a repository, and one that leads nowhere.
                ("main/.git/info/exclude", b"*.tree\n"),
                ("main/.git/worktrees/one/commondir", b"../..\n"),
                ("work/broken/.git", b"gitdir: /nowhere/at/all\n"),
                ("shared", b"*.rs\n"),
            ],
        );
        let at = |name: &str| folder.0.join(name);
        fs::create_dir_all(at("work/tree")).unwrap();
        let git = format!("gitdir: {}\n", at("main/.git/worktrees/one").display());
        fs::write(at("work/tree/.git"), git).unwrap();
        let folders = [
            "work",
            "work/sub",
            "work/sub/in",
            "work/a/c",
            "work/tree",
            "work/broken",
            "work/linked",
            "work/target",
            "work/top",
        ];
        for inside in folders {
            fs::create_dir_all(at(inside)).unwrap();
        }
        for inside in folders {
            for name in [
                "kept.over",
                "no.over",
                "x.over",
                "x.dot",
                "x.log",
                "keep.log",
                "x.out",
                "x.tree",
                "x.rs",
                "a.mine",
                "x.mine",
                "un.un",
                "x.un",
                "z",
                "#x",
                "#y",
                "[",
                "b",
                "top",
                "anchored",
                "target",
                "deep",
            ] {
                if !at(inside).join(name).exists() {
                    fs::write(at(inside).join(name), "").unwrap();
                }
            }
        }
        // A link to a file is followed.
        symlink(at("shared"), at("work/linked/.gitignore")).unwrap();
        symlink(at("work"), at("way")).unwrap();
        for root in [at("work"), at("way"), at("work/sub"), at("work/target")] {
            let mut theirs = WalkBuilder::new(&root);
            let theirs = theirs
                .hidden(false)
                .require_git(false)
                .filter_entry(is_wanted);
            let mut ours = walk_folder(&root, true, is_wanted);
            // As the index, which goes through many at once.
            for other in ["work/sub/in", "main", "work/tree"] {
                theirs.add(at(other));
                ours.add(at(other));
            }
            let sorted =
                |walk: &mut WalkBuilder| names(walk.sort_by_file_name(|a, b| a.cmp(b)), &root);
            let theirs = sorted(theirs);
            assert_eq!(sorted(&mut ours), theirs, "{}", root.display());
            assert!(theirs.len() > 10, "{theirs:?}");
        }
        let all = names(&walk_folder(&at("work"), false, is_wanted), &at("work"));
        assert!(all.contains(&"target/x.log".to_owned()));
    }

    #[test]
    fn a_worktree_can_say_where_its_repository_is_from_its_folder() {
        let folder = TestFolder::new(
            "relative",
            &[
                ("main/.git/info/exclude", b"*.rs\n"),
                ("main/.git/worktrees/one/commondir", b"../..\n"),
                ("one/.git", b"gitdir: ../main/.git/worktrees/one\n"),
                ("one/a.rs", b""),
                ("one/b", b""),
            ],
        );
        let one = folder.0.join("one");
        assert_eq!(names(&walk_folder(&one, true, is_wanted), &one), ["", "b"]);
    }

    #[test]
    fn one_that_is_too_large_is_as_if_it_were_not_there() {
        let folder = TestFolder::new("large", &[("a.rs", b""), ("b", b"")]);
        let listed = |size: usize| {
            let text = format!("*.rs\n#{}", "#".repeat(size - 6));
            fs::write(folder.0.join(".gitignore"), text).unwrap();
            let names = names(&walk_folder(&folder.0, true, is_wanted), &folder.0);
            names.contains(&"a.rs".to_owned())
        };
        assert!(!listed(MOST as usize));
        assert!(listed(MOST as usize + 1));
    }

    #[test]
    fn those_of_the_folders_on_the_way_are_not_too_large_together() {
        let half = format!("*.rs\n#{}\n", "#".repeat(MOST as usize / 2));
        let small = b"*.md\n".as_slice();
        let folder = TestFolder::new(
            "together",
            &[
                ("one/.gitignore", half.as_bytes()),
                ("one/in/.gitignore", format!("*.txt\n{half}").as_bytes()),
                ("one/in/.ignore", small),
                ("one/in/a.rs", b""),
                ("one/in/b.txt", b""),
                ("one/in/c.md", b""),
                // What is left counts again for the next folder.
                ("two/.gitignore", half.as_bytes()),
                ("two/a.rs", b""),
            ],
        );
        let names = names(&walk_folder(&folder.0, true, is_wanted), &folder.0);
        let has = |name: &str| names.contains(&name.to_owned());
        assert!(!has("one/in/a.rs") && has("one/in/b.txt") && !has("one/in/c.md"));
        assert!(!has("two/a.rs"));
    }

    #[test]
    fn one_that_is_no_file_is_as_if_it_were_not_there() {
        for leads in ["pipe", "/dev/null", "folder"] {
            for bad in [
                "one/.gitignore",
                "one/.ignore",
                "one/.git/info/exclude",
                "one/in/.gitignore",
                "one/.git",
                "tree/commondir",
                "git/info/exclude",
                // Of a folder it is in.
                ".gitignore",
            ] {
                let folder = TestFolder::new(
                    "pipe",
                    &[
                        ("one/a", b"text"),
                        ("one/in/b", b"text"),
                        ("one/in/.ignore", b"c"),
                        ("one/in/c", b"text"),
                        ("folder/x", b""),
                        ("tree/x", b""),
                        ("git/info/x", b""),
                    ],
                );
                let at = |name: &str| folder.0.join(name);
                let made = std::process::Command::new("mkfifo")
                    .arg(at("pipe"))
                    .status();
                assert!(made.unwrap().success());
                if ["tree/commondir", "git/info/exclude"].contains(&bad) {
                    let git = format!("gitdir: {}\n", at("tree").display());
                    fs::write(at("one/.git"), git).unwrap();
                    fs::write(at("tree/commondir"), "../git").unwrap();
                    let _ = fs::remove_file(at(bad));
                }
                fs::create_dir_all(at(bad).parent().unwrap()).unwrap();
                symlink(at(leads), at(bad)).unwrap();

                let root = at("one");
                let index = FileIndex::new(&root, false);
                let query = SearchQuery {
                    text: "text".into(),
                    ..SearchQuery::default()
                };
                let found = soon(move || {
                    let search = TextSearch::start(
                        &root,
                        &query,
                        &SearchScope::default(),
                        Default::default(),
                    );
                    search.unwrap().map(|it| it.path).collect::<Vec<_>>()
                });
                assert_eq!(found, ["a", "in/b"], "{bad} leads to {leads}");
                let start = Instant::now();
                let is_listed = || {
                    ["a", "in/b"]
                        .iter()
                        .all(|it| index.files().contains(&(*it).to_owned()))
                };
                while !is_listed() {
                    assert!(
                        start.elapsed() < Duration::from_secs(10),
                        "{bad} leads to {leads}"
                    );
                    std::thread::sleep(Duration::from_millis(5));
                }
                assert!(!index.files().contains(&"in/c".to_owned()));
            }
        }
    }
}
