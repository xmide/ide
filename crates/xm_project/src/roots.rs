//! The projects inside the folder: which of its folders are the root of one.
//!
//! A folder the user opens can hold several projects, each in a folder of its own and also
//! one inside another (`backend/` with a `pyproject.toml`, `frontend/` with a
//! `package.json`). What makes a folder a project is a *marker*: a file or a folder with a
//! certain name directly in it. Which names those are is for whoever knows the language to
//! say, as a [`ProjectKind`]; [`find_roots`] then finds the roots from names alone.

use std::sync::Arc;

/// Whether a file or folder with this name marks the folder it is in as a project.
pub type Marks = Arc<dyn Fn(&str) -> bool + Send + Sync>;

/// A kind of project, found by what its folder holds.
#[derive(Clone)]
pub struct ProjectKind {
    /// Who knows this kind: a plugin's id, for example.
    pub owner: Arc<str>,
    /// Unique among the owner's kinds.
    pub id: Arc<str>,
    pub marks: Marks,
}

/// A folder that is the root of a project of some kind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectRoot {
    /// From the folder that was searched, with `/` between directories; empty for that
    /// folder itself.
    pub path: String,
    pub owner: Arc<str>,
    pub kind: Arc<str>,
}

/// The roots of the projects of these kinds, given every file and folder that was found:
/// `entries` are paths from the folder that was searched, with `/` between directories.
///
/// A folder is a root once per kind, however many of the kind's markers it holds, and can be
/// the root of several kinds. Roots inside other roots are roots too. They come sorted by
/// path, and for one path in the order of `kinds`.
pub fn find_roots(kinds: &[ProjectKind], entries: &[String]) -> Vec<ProjectRoot> {
    let mut found: Vec<(&str, usize)> = Vec::new();
    for entry in entries {
        let (folder, name) = entry.rsplit_once('/').unwrap_or(("", entry));
        for (index, kind) in kinds.iter().enumerate() {
            if (kind.marks)(name) {
                found.push((folder, index));
            }
        }
    }
    found.sort_unstable();
    found.dedup();
    let root = |(path, kind): (&str, usize)| ProjectRoot {
        path: path.to_string(),
        owner: kinds[kind].owner.clone(),
        kind: kinds[kind].id.clone(),
    };
    found.into_iter().map(root).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind(
        owner: &str,
        id: &str,
        marks: impl Fn(&str) -> bool + Send + Sync + 'static,
    ) -> ProjectKind {
        ProjectKind {
            owner: owner.into(),
            id: id.into(),
            marks: Arc::new(marks),
        }
    }

    fn found(kinds: &[ProjectKind], entries: &[&str]) -> Vec<(String, String)> {
        let entries: Vec<String> = entries.iter().map(ToString::to_string).collect();
        let roots = find_roots(kinds, &entries);
        let short = |root: ProjectRoot| (root.path, format!("{}/{}", root.owner, root.kind));
        roots.into_iter().map(short).collect()
    }

    fn pair(path: &str, kind: &str) -> (String, String) {
        (path.to_string(), kind.to_string())
    }

    #[test]
    fn every_folder_holding_a_marker_is_a_root_nested_ones_included() {
        let kinds = [
            kind("rust", "cargo", |name| name == "Cargo.toml"),
            kind("web", "npm", |name| name == "package.json"),
        ];
        let entries = [
            "Cargo.toml",
            "backend",
            "backend/Cargo.toml",
            "backend/crates/api/Cargo.toml",
            "backend/crates/api/src/Cargo.toml.rs",
            "frontend/package.json",
            "frontend/src/index.ts",
            "readme.md",
        ];
        let expected = [
            pair("", "rust/cargo"),
            pair("backend", "rust/cargo"),
            pair("backend/crates/api", "rust/cargo"),
            pair("frontend", "web/npm"),
        ];
        assert_eq!(found(&kinds, &entries), expected);
        assert_eq!(found(&[], &entries), []);
    }

    #[test]
    fn a_folder_is_a_root_once_per_kind_and_of_several_kinds() {
        let dotnet = |name: &str| name.ends_with(".sln") || name.ends_with(".csproj");
        let kinds = [
            kind("b", "node", |name| name == "package.json"),
            kind("a", "dotnet", dotnet),
            // A marker can be a folder, and two owners can know the same marker.
            kind("a", "xcode", |name| name.ends_with(".xcodeproj")),
            kind("c", "node", |name| name == "package.json"),
        ];
        let entries = [
            "app/App.csproj",
            "app/App.sln",
            "app/App.xcodeproj",
            "app/App.xcodeproj/project.pbxproj",
            "app/package.json",
        ];
        // In the order the kinds were given.
        let expected = [
            pair("app", "b/node"),
            pair("app", "a/dotnet"),
            pair("app", "a/xcode"),
            pair("app", "c/node"),
        ];
        assert_eq!(found(&kinds, &entries), expected);
    }
}
