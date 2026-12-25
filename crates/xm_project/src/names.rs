//! How the files of a project are named in its lists.
//!
//! A file of the first folder of the project goes by its path from it: `src/main.rs`. One of
//! a folder that was added goes by its whole path: `/work/web/src/index.ts`. Joining either
//! to the first folder gives where the file is, and no two files have the same name. Both
//! have `/` between directories whatever the system uses.
//!
//! What the user sees of the second kind is its tail, from the name of the folder that was
//! added: `web/src/index.ts`.

use std::path::{MAIN_SEPARATOR, Path, PathBuf};
use std::sync::Arc;

/// Names the files of a project that has these folders. Cheap to clone. The default is of
/// no folder: every file is outside it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileNames {
    /// The first folder, and the name every one of the others has.
    folders: Arc<(PathBuf, Vec<Added>)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Added {
    path: PathBuf,
    name: String,
    /// Where in `name` what the user sees starts.
    shown: usize,
}

impl FileNames {
    /// `root` is the first folder and `added` the others, none inside another.
    pub fn new<'a>(root: &Path, added: impl IntoIterator<Item = &'a Path>) -> Self {
        let added = added.into_iter().map(|path| Added {
            path: path.to_path_buf(),
            name: with_slashes(path),
            shown: 0,
        });
        let mut added: Vec<Added> = added.collect();
        let first = with_slashes(root);
        let names: Vec<String> = added.iter().map(|it| it.name.clone()).collect();
        for (index, folder) in added.iter_mut().enumerate() {
            // Its last part or, if another ends the same, as many as tell them apart.
            let name = &names[index];
            let others = names.iter().enumerate().filter(|(at, _)| *at != index);
            let others = others.map(|(_, name)| name).chain([&first]);
            let others: Vec<&String> = others.collect();
            let starts = name.rmatch_indices('/').map(|(at, _)| at);
            let is_own = |at: &usize| !others.iter().any(|other| other.ends_with(&name[*at..]));
            folder.shown = starts
                .filter(|at| at + 1 < name.len())
                .find(is_own)
                .map_or(0, |at| at + 1);
        }
        Self {
            folders: Arc::new((root.to_path_buf(), added)),
        }
    }

    /// The name of the file or folder at `path`: empty for the first folder itself. `None`
    /// if it is not in the project. What is not Unicode in it is replaced.
    pub fn name_of(&self, path: &Path) -> Option<String> {
        let (root, added) = &*self.folders;
        if root.as_os_str().is_empty() {
            return None;
        }
        if let Ok(inside) = path.strip_prefix(root) {
            return Some(with_slashes(inside));
        }
        let is_in = |folder: &Added| path.starts_with(&folder.path);
        added.iter().any(is_in).then(|| with_slashes(path))
    }

    /// Where what is called `name` is.
    pub fn path_of(&self, name: &str) -> PathBuf {
        match name.is_empty() {
            true => self.folders.0.clone(),
            false => self.folders.0.join(name),
        }
    }

    /// What the user sees of `name`: its end, or all of it.
    pub fn shown<'a>(&self, name: &'a str) -> &'a str {
        let added = &self.folders.1;
        let is_its = |it: &&Added| it.name == name || is_in_folder(&it.name, name);
        let folder = added.iter().find(is_its);
        folder.map_or(name, |folder| &name[folder.shown..])
    }

    /// What the user sees of the project at `path`: as [`Self::shown_path`], but the first
    /// folder, and one that is not in the project, by its own name.
    pub fn of_root(&self, path: &Path) -> String {
        let shown = self.name_of(path).filter(|name| !name.is_empty());
        let own = || path.file_name().unwrap_or(path.as_os_str());
        match shown {
            Some(name) => self.shown(&name).to_owned(),
            None => own().to_string_lossy().into_owned(),
        }
    }

    /// What the user sees of the file or folder at `path`: empty for the first folder
    /// itself, and the whole path for one that is not in the project.
    pub fn shown_path(&self, path: &Path) -> String {
        match self.name_of(path) {
            Some(name) => self.shown(&name).to_owned(),
            None => path.to_string_lossy().into_owned(),
        }
    }
}

/// Whether what is called `name` is in the folder called `folder`. The first folder of the
/// project, whose name is empty, has only what is named from it.
pub fn is_in_folder(folder: &str, name: &str) -> bool {
    if folder.is_empty() {
        return !is_of_added(name);
    }
    let rest = name.strip_prefix(folder);
    rest.is_some_and(|rest| rest.starts_with('/'))
}

/// Whether `name` is that of a file of a folder that was added.
pub fn is_of_added(name: &str) -> bool {
    Path::new(name).is_absolute()
}

fn with_slashes(path: &Path) -> String {
    let path = path.to_string_lossy();
    match MAIN_SEPARATOR {
        '/' => path.into_owned(),
        _ => path.replace(MAIN_SEPARATOR, "/"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_named_from_its_folder_and_found_by_its_name() {
        let added = ["/work/web", "/other/web", "/lib"].map(Path::new);
        let names = FileNames::new(Path::new("/work/api"), added);
        for (path, name, shown) in [
            ("/work/api", "", ""),
            ("/work/api/src/a.rs", "src/a.rs", "src/a.rs"),
            ("/work/web/b.ts", "/work/web/b.ts", "work/web/b.ts"),
            ("/other/web", "/other/web", "other/web"),
            ("/lib/c/d.txt", "/lib/c/d.txt", "lib/c/d.txt"),
        ] {
            assert_eq!(names.name_of(Path::new(path)).as_deref(), Some(name));
            assert_eq!(names.path_of(name), Path::new(path));
            assert_eq!(names.shown(name), shown);
            assert_eq!(names.shown_path(Path::new(path)), shown);
        }
        // Next to a folder of the project, not in it.
        let outside = Path::new("/work/website/e");
        assert_eq!(names.name_of(outside), None);
        assert_eq!(names.shown_path(outside), "/work/website/e");
        assert_eq!(FileNames::default().name_of(outside), None);
        let roots = ["/work/api", "/work/api/b", "/lib", "/x/y"];
        let roots = roots.map(|path| names.of_root(Path::new(path)));
        assert_eq!(roots, ["api", "b", "lib", "y"]);
        let same = FileNames::new(Path::new("/work/api"), [Path::new("/x/api")]);
        assert_eq!(same.of_root(Path::new("/x/api")), "x/api");

        assert!(is_in_folder("", "src/a.rs") && !is_in_folder("", "/work/web/b.ts"));
        assert!(is_in_folder("/work/web", "/work/web/b.ts"));
        assert!(!is_in_folder("src", "srcs/a.rs"));
    }
}
