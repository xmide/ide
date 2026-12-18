//! The projects inside the open folder: the kinds that are known, and the roots found.
//!
//! Whoever knows a kind of project (a plugin, from its manifest) registers it in the
//! [`ProjectKindRegistry`] with the names that mark a folder as one. Each workspace finds
//! the folders of its project that hold such a name ([`Workspace::project_roots`]) among
//! the entries of its file index, so what git ignores is not searched, and finds them again
//! when the index has a new list (a marker file appeared or went) or the registry changed.

use std::sync::Arc;

use gpui::{AppContext, Context, Global, Task};
use xm_project::{ProjectKind, ProjectRoot, find_roots};

use crate::{DuplicateId, Workspace};

/// The kinds of project that are known, in registration order.
#[derive(Default)]
pub struct ProjectKindRegistry {
    kinds: Vec<ProjectKind>,
    /// How many times the kinds changed.
    version: u64,
}

impl Global for ProjectKindRegistry {}

impl ProjectKindRegistry {
    /// Adds the kind `id` of `owner`: `marks` says whether a file or folder with a given
    /// name makes the folder it is in a project of this kind. It is called away from the
    /// main thread. An owner cannot have two kinds with one id.
    pub fn register(
        &mut self,
        owner: &str,
        id: &str,
        marks: impl Fn(&str) -> bool + Send + Sync + 'static,
    ) -> Result<(), DuplicateId> {
        self.add(owner, id, Arc::new(marks), None)
    }

    /// As [`register`](Self::register), with what marks a folder only where it is in no
    /// other root of the kind (decision-53).
    pub fn register_with_outer(
        &mut self,
        owner: &str,
        id: &str,
        marks: impl Fn(&str) -> bool + Send + Sync + 'static,
        outer_marks: impl Fn(&str) -> bool + Send + Sync + 'static,
    ) -> Result<(), DuplicateId> {
        self.add(owner, id, Arc::new(marks), Some(Arc::new(outer_marks)))
    }

    fn add(
        &mut self,
        owner: &str,
        id: &str,
        marks: xm_project::Marks,
        outer_marks: Option<xm_project::Marks>,
    ) -> Result<(), DuplicateId> {
        let is_same = |kind: &ProjectKind| &*kind.owner == owner && &*kind.id == id;
        if self.kinds.iter().any(is_same) {
            return Err(DuplicateId(format!("{owner}/{id}").into()));
        }
        self.kinds.push(ProjectKind {
            owner: owner.into(),
            id: id.into(),
            marks,
            outer_marks,
        });
        self.version += 1;
        Ok(())
    }

    /// Removes every kind of `owner`, as when a plugin is unloaded. Returns whether it had
    /// any.
    pub fn unregister_owner(&mut self, owner: &str) -> bool {
        let before = self.kinds.len();
        self.kinds.retain(|kind| &*kind.owner != owner);
        let removed = self.kinds.len() != before;
        if removed {
            self.version += 1;
        }
        removed
    }

    pub fn iter(&self) -> impl Iterator<Item = &ProjectKind> {
        self.kinds.iter()
    }
}

/// The roots found in a workspace's project.
#[derive(Default)]
pub(crate) struct FoundRoots {
    roots: Arc<Vec<ProjectRoot>>,
    /// The versions of the file index and of the registry the roots were last looked for
    /// with. `None`: not looked for yet in this folder.
    seen: Option<(u64, u64)>,
    /// The search in progress. A new one replaces it, which ends it.
    search: Option<Task<()>>,
}

impl Workspace {
    /// The roots of the projects in the open folder, for every registered kind: sorted by
    /// path, from the folder and with `/` between directories. They follow the folder and
    /// the registry within a moment; the workspace notifies when they change.
    pub fn project_roots(&self) -> Arc<Vec<ProjectRoot>> {
        self.project_roots.roots.clone()
    }

    /// Another folder was opened: the roots of the last one are not its roots.
    pub(crate) fn forget_project_roots(&mut self) {
        self.project_roots = FoundRoots::default();
    }

    /// Looks for the roots again if the file index has a new list or the kinds changed
    /// since the last time. The search runs in the background: a folder can have a great
    /// many entries.
    pub(crate) fn refresh_project_roots(&mut self, cx: &mut Context<Self>) {
        let Some(index) = &self.file_index else {
            return;
        };
        let registry = cx.try_global::<ProjectKindRegistry>();
        let seen = (index.version(), registry.map_or(0, |kinds| kinds.version));
        // Before its first list the index has nothing to search.
        if index.version() == 0 || self.project_roots.seen == Some(seen) {
            return;
        }
        self.project_roots.seen = Some(seen);
        let kinds: Vec<ProjectKind> = registry
            .map(|registry| registry.kinds.clone())
            .unwrap_or_default();
        let entries = index.entries();
        let search = cx.background_spawn(async move { find_roots(&kinds, &entries) });
        self.project_roots.search = Some(cx.spawn(async move |workspace, cx| {
            let roots = search.await;
            workspace
                .update(cx, |workspace, cx| {
                    if *workspace.project_roots.roots != roots {
                        workspace.project_roots.roots = Arc::new(roots);
                        cx.notify();
                    }
                })
                .ok();
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_are_kept_by_owner() {
        let mut registry = ProjectKindRegistry::default();
        let cargo = |name: &str| name == "Cargo.toml";
        registry.register("rust", "cargo", cargo).unwrap();
        registry.register("web", "npm", |_| false).unwrap();
        registry.register("web", "deno", |_| false).unwrap();
        // The same id is another kind for another owner, and taken for the same one.
        registry.register("other", "cargo", cargo).unwrap();
        let again = registry.register("rust", "cargo", cargo);
        assert_eq!(again, Err(DuplicateId("rust/cargo".into())));
        let kinds = |registry: &ProjectKindRegistry| -> Vec<String> {
            let name = |kind: &ProjectKind| format!("{}/{}", kind.owner, kind.id);
            registry.iter().map(name).collect()
        };
        let all = ["rust/cargo", "web/npm", "web/deno", "other/cargo"];
        assert_eq!(kinds(&registry), all);
        assert!((registry.kinds[0].marks)("Cargo.toml"));

        let version = registry.version;
        assert!(registry.unregister_owner("web"));
        assert!(!registry.unregister_owner("web"));
        assert_eq!(kinds(&registry), ["rust/cargo", "other/cargo"]);
        // Only a change counts as one.
        assert_eq!(registry.version, version + 1);
    }
}
