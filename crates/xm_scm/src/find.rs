//! Which folders are repositories: those that hold a file or a folder with a name of a
//! provider's, among names that are already known (the files of the project). Nothing here
//! reads the disk.

use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The names that mark a folder as a repository of a provider.
#[derive(Clone)]
pub struct Markers {
    pub owner: Arc<str>,
    pub marks: Arc<dyn Fn(&str) -> bool + Send + Sync>,
}

/// A folder that is a repository.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub owner: Arc<str>,
    pub root: PathBuf,
    /// The name that marks it.
    pub marker: String,
}

/// The repositories in `folders`, the folders of a project, at most `depth` folders below
/// them: with 0, only the folders themselves. `names` are the files and folders there are,
/// with `/`: from the first folder, or whole paths for what is in another.
pub fn find_inside(
    all: &[Markers],
    folders: &[PathBuf],
    names: &[String],
    depth: usize,
) -> Vec<Found> {
    let Some(first) = folders.first() else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for name in names {
        let (parent, last) = name.rsplit_once('/').unwrap_or(("", name));
        for provider in all.iter().filter(|it| (it.marks)(last)) {
            let root = match parent.is_empty() {
                true => first.clone(),
                false => first.join(parent),
            };
            let below = folders.iter().filter_map(|it| root.strip_prefix(it).ok());
            let below = below.map(|inside| inside.components().count()).min();
            if below.is_some_and(|below| below <= depth) {
                add(&mut found, provider, root, last);
            }
        }
    }
    found
}

/// The repositories that `folder` is, or is somewhere inside of, one of each provider: the
/// nearest. None of a provider that has `folder` itself among `found`. `names_in` lists a
/// folder.
pub fn find_from(
    all: &[Markers],
    folder: &Path,
    found: &[Found],
    names_in: impl Fn(&Path) -> Vec<String>,
) -> Vec<Found> {
    let is_one = |it: &&Markers| {
        found
            .iter()
            .any(|at| at.owner == it.owner && at.root == folder)
    };
    let mut looking: Vec<&Markers> = all.iter().filter(|it| !is_one(it)).collect();
    let mut above = Vec::new();
    for outer in folder.ancestors() {
        if looking.is_empty() {
            break;
        }
        let names = names_in(outer);
        looking.retain(|provider| {
            // In whatever order they come, the same as `find_inside`, whose names are sorted.
            let marker = names.iter().filter(|name| (provider.marks)(name)).min();
            if let Some(marker) = marker {
                add(&mut above, provider, outer.into(), marker);
            }
            marker.is_none()
        });
    }
    above
}

/// One that is marked twice is one repository, by the first of its markers.
fn add(found: &mut Vec<Found>, provider: &Markers, root: PathBuf, marker: &str) {
    let is_same = |it: &Found| it.owner == provider.owner && it.root == root;
    if !found.iter().any(is_same) {
        found.push(Found {
            owner: provider.owner.clone(),
            root,
            marker: marker.into(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn markers(owner: &str, name: &'static str) -> Markers {
        Markers {
            owner: owner.into(),
            marks: Arc::new(move |it| it == name),
        }
    }

    fn told(found: &[Found]) -> Vec<String> {
        let one = |it: &Found| format!("{} {} {}", it.owner, it.root.display(), it.marker);
        found.iter().map(one).collect()
    }

    #[test]
    fn the_folders_with_a_marker_are_found_down_to_a_depth() {
        let all = [markers("git", ".git"), markers("hg", ".hg")];
        let folders = ["/w".into(), "/lib".into()];
        let names = [
            ".gitignore",
            ".hg",
            "/lib/.git",
            "/lib/a/b/.git",
            "ide/.git",
            "ide/src/main.rs",
            "ide/vendor/c/.git",
        ];
        let names = names.map(str::to_owned);
        let find = |depth| told(&find_inside(&all, &folders, &names, depth));
        assert_eq!(find(0), ["hg /w .hg", "git /lib .git"]);
        let one = ["hg /w .hg", "git /lib .git", "git /w/ide .git"];
        assert_eq!(find(1), one);
        assert_eq!(find(3).len(), 5);
        assert!(find_inside(&all, &[], &names, 3).is_empty());
    }

    #[test]
    fn a_folder_marked_twice_is_one_repository() {
        let any = Markers {
            owner: "deck".into(),
            marks: Arc::new(|name| name.ends_with(".pile")),
        };
        let names = ["a.pile".to_owned(), "b.pile".to_owned()];
        let found = find_inside(&[any], &["/w".into()], &names, 0);
        assert_eq!(told(&found), ["deck /w a.pile"]);
    }

    #[test]
    fn the_nearest_repository_is_found_from_a_folder_up() {
        let all = [markers("git", ".git"), markers("hg", ".hg")];
        let names_in = |folder: &Path| match folder.to_str().unwrap() {
            "/home/me/work" => vec!["ide".into(), ".git".into()],
            "/home/me" => vec![".git".into(), ".hg".into()],
            // Left out of the project's files by the user, it is found all the same.
            "/excluded" => vec![".hg".into(), ".git".into()],
            _ => Vec::new(),
        };
        let folder = Path::new("/home/me/work/ide");
        let above = find_from(&all, folder, &[], names_in);
        assert_eq!(told(&above), ["git /home/me/work .git", "hg /home/me .hg"]);
        let own = [Found {
            owner: "git".into(),
            root: folder.into(),
            marker: ".git".into(),
        }];
        let above = find_from(&all, folder, &own, names_in);
        assert_eq!(told(&above), ["hg /home/me .hg"]);
        let itself = find_from(&all, Path::new("/excluded"), &[], names_in);
        assert_eq!(told(&itself), ["git /excluded .git", "hg /excluded .hg"]);
    }

    /// A project of 100000 files, which takes a few milliseconds.
    #[test]
    fn a_large_project_is_looked_through() {
        let mut names: Vec<String> = (0..100_000)
            .map(|at| format!("part{}/src/module{}/file{at}.rs", at % 100, at % 1000))
            .collect();
        names.extend((0..100).map(|part| format!("part{part}/.git")));
        names.sort();
        // As the pattern of a manifest is compared.
        let lower = |text: &str| {
            text.chars()
                .flat_map(char::to_lowercase)
                .collect::<Vec<_>>()
        };
        let git = Markers {
            owner: "git".into(),
            marks: Arc::new(move |name| lower(name) == lower(".git")),
        };
        let start = std::time::Instant::now();
        let found = find_inside(&[git], &["/w".into()], &names, 4);
        let took = start.elapsed();
        eprintln!("100000 files looked through in {took:?}");
        assert_eq!(found.len(), 100);
        assert!(took < std::time::Duration::from_secs(2));
    }
}
