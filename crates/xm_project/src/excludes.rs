//! Files and folders the user leaves out by settings: patterns written as in a `.gitignore`,
//! from the root of the project, such as `node_modules/`, `dist` or `*.min.js`. A pattern
//! starting with `!` brings back what an earlier one left out. One that is not a valid pattern
//! is skipped.

use std::path::Path;

use ignore::gitignore::{Gitignore, GitignoreBuilder};

/// Patterns that leave files out, for the project at a root. The default leaves nothing out.
#[derive(Clone, Debug, Default)]
pub struct Excludes(Option<Gitignore>);

impl Excludes {
    pub fn new(root: &Path, patterns: &[String]) -> Self {
        if patterns.is_empty() {
            return Self(None);
        }
        let mut builder = GitignoreBuilder::new(root);
        for pattern in patterns {
            let _ = builder.add_line(None, pattern);
        }
        Self(builder.build().ok())
    }

    /// Whether the file or folder at `path`, under the root, is left out, also by a folder it
    /// is in. The root itself never is.
    pub fn excludes(&self, path: &Path, is_dir: bool) -> bool {
        let Some(matcher) = &self.0 else {
            return false;
        };
        let inside = path
            .strip_prefix(matcher.path())
            .is_ok_and(|it| !it.as_os_str().is_empty());
        inside
            && matcher
                .matched_path_or_any_parents(path, is_dir)
                .is_ignore()
    }
}
