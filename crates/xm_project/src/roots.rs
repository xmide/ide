//! The projects inside the folder: which of its folders are the root of one.
//!
//! A folder the user opens can hold several projects, each in a folder of its own and also
//! one inside another (`backend/` with a `pyproject.toml`, `frontend/` with a
//! `package.json`). What makes a folder a project is a *marker*: a file or a folder with a
//! certain name directly in it. Which names those are is for whoever knows the language to
//! say, as a [`ProjectKind`]; [`find_roots`] then finds the roots from names alone.
//!
//! Some names mark a project only from outside one (decision-53): every crate of a Cargo
//! workspace has a `Cargo.toml`, and only the outermost is the project.

use std::collections::HashSet;
use std::sync::Arc;

use crate::names::is_of_added;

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
    /// As `marks`, for a folder that `marks` does not make a root and that is in no other
    /// root of this kind.
    pub outer_marks: Option<Marks>,
}

/// A folder that is the root of a project of some kind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectRoot {
    /// Named as its files are ([`FileNames`](crate::FileNames)): from the first folder of
    /// the project, for which it is empty, or the whole path in one that was added.
    pub path: String,
    pub owner: Arc<str>,
    pub kind: Arc<str>,
}

/// The roots of the projects of these kinds, given every file and folder that was found:
/// `entries` are named as [`FileNames`](crate::FileNames) does.
///
/// A folder is a root once per kind, however many of the kind's markers it holds, and can be
/// the root of several kinds. Roots inside other roots are roots too, but for what only
/// [`ProjectKind::outer_marks`] marks. They come sorted by path, and for one path in the
/// order of `kinds`.
pub fn find_roots(kinds: &[ProjectKind], entries: &[String]) -> Vec<ProjectRoot> {
    let mut found: Vec<(&str, usize)> = Vec::new();
    let mut outer: Vec<(&str, usize)> = Vec::new();
    for entry in entries {
        let (folder, name) = entry.rsplit_once('/').unwrap_or(("", entry));
        for (index, kind) in kinds.iter().enumerate() {
            if (kind.marks)(name) {
                found.push((folder, index));
            } else if kind.outer_marks.as_ref().is_some_and(|marks| marks(name)) {
                outer.push((folder, index));
            }
        }
    }
    // A folder comes after those it is in, so each is asked of the roots above it.
    outer.sort_unstable();
    let mut roots: HashSet<(&str, usize)> = found.iter().copied().collect();
    for (folder, kind) in outer {
        let mut above = folder.match_indices('/').map(|(end, _)| &folder[..end]);
        let in_first = !folder.is_empty() && !is_of_added(folder);
        let is_inside = in_first && roots.contains(&("", kind))
            || above.any(|parent| !parent.is_empty() && roots.contains(&(parent, kind)));
        if !is_inside && roots.insert((folder, kind)) {
            found.push((folder, kind));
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
            outer_marks: None,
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
    fn what_marks_from_outside_makes_no_root_inside_one_of_the_kind() {
        let cargo = ProjectKind {
            outer_marks: Some(Arc::new(|name| name == "Cargo.toml")),
            ..kind("rust", "cargo", |name| name == "Cargo.lock")
        };
        let kinds = [cargo, kind("web", "npm", |name| name == "package.json")];
        let entries = [
            // A workspace that was built: its crates are in it.
            "built/Cargo.lock",
            "built/Cargo.toml",
            "built/crates/api/Cargo.toml",
            // One apart inside it, with a lock of its own, is a root as before.
            "built/tools/gen/Cargo.lock",
            "built/tools/gen/Cargo.toml",
            // One that was never built: the outermost, and not the crates in it.
            "new/Cargo.toml",
            "new/crates/api/Cargo.toml",
            "new/crates/api/deep/Cargo.toml",
            // Whose names start alike is not inside.
            "new-too/Cargo.toml",
            // A root of another kind is not in the way.
            "web/package.json",
            "web/native/Cargo.toml",
        ];
        let expected = [
            pair("built", "rust/cargo"),
            pair("built/tools/gen", "rust/cargo"),
            pair("new", "rust/cargo"),
            pair("new-too", "rust/cargo"),
            pair("web", "web/npm"),
            pair("web/native", "rust/cargo"),
        ];
        assert_eq!(found(&kinds, &entries), expected);

        // The folder that was searched is above them all.
        let top = ["Cargo.toml", "crates/api/Cargo.toml", "x/Cargo.lock"];
        let expected = [pair("", "rust/cargo"), pair("x", "rust/cargo")];
        assert_eq!(found(&kinds, &top), expected);

        // But not above those added to the project.
        let added = ["/lib/Cargo.toml", "/lib/core/Cargo.toml", "Cargo.toml"];
        let expected = [pair("", "rust/cargo"), pair("/lib", "rust/cargo")];
        assert_eq!(found(&kinds, &added), expected);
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
