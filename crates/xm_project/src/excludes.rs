//! Files and folders the user leaves out by settings: patterns written as in a `.gitignore`,
//! from the root of the project, such as `node_modules/`, `dist` or `*.min.js`. A pattern
//! starting with `!` brings back what an earlier one left out. One that is not a valid pattern
//! is skipped.

use std::path::Path;

use ignore::gitignore::{Gitignore, GitignoreBuilder};

/// Patterns that leave files out, for the folders of a project. The default leaves nothing
/// out.
#[derive(Clone, Debug, Default)]
pub struct Excludes(Vec<Gitignore>);

impl Excludes {
    pub fn new(root: &Path, patterns: &[String]) -> Self {
        Self::in_folders([root], patterns)
    }

    /// The same patterns in each of `folders`, from its own root.
    pub fn in_folders<'a>(
        folders: impl IntoIterator<Item = &'a Path>,
        patterns: &[String],
    ) -> Self {
        if patterns.is_empty() {
            return Self(Vec::new());
        }
        let of_folder = |folder| {
            let mut builder = GitignoreBuilder::new(folder);
            for pattern in patterns {
                let _ = builder.add_line(None, pattern);
            }
            builder.build().ok()
        };
        Self(folders.into_iter().filter_map(of_folder).collect())
    }

    /// Whether the file or folder at `path`, under a root, is left out, also by a folder it
    /// is in. The roots themselves never are.
    pub fn excludes(&self, path: &Path, is_dir: bool) -> bool {
        let is_inside = |matcher: &&Gitignore| {
            let inside = path.strip_prefix(matcher.path());
            inside.is_ok_and(|it| !it.as_os_str().is_empty())
        };
        let matcher = self.0.iter().find(is_inside);
        matcher.is_some_and(|matcher| {
            let matched = matcher.matched_path_or_any_parents(path, is_dir);
            matched.is_ignore()
        })
    }
}
