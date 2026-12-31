//! The projects inside the open folder: the kinds that are known, and the roots found.
//!
//! Whoever knows a kind of project (a plugin, from its manifest) registers it in the
//! [`ProjectKindRegistry`] with the names that mark a folder as one. Each workspace finds
//! the folders of its project that hold such a name ([`Workspace::project_roots`]) among
//! the entries of its file index, so what git ignores is not searched, and finds them again
//! when the index has a new list (a marker file appeared or went) or the registry changed.
//!
//! Several windows can have the same project. [`OpenProjects`] knows in how many each is, and
//! tells the owner of its kind when it is in none any more.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui::{App, AppContext, Context, Global, Task};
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

/// A project: the owner of its kind, its kind and its folder.
type ProjectKey = (Arc<str>, Arc<str>, PathBuf);

type TellClosed = Rc<dyn Fn(&Path, &str, &mut App)>;

/// The projects that are open in any window, and who is told when one is not any more.
#[derive(Default)]
pub struct OpenProjects {
    /// In how many windows each is: never 0.
    windows: HashMap<ProjectKey, usize>,
    /// By owner.
    tell_closed: HashMap<Arc<str>, TellClosed>,
}

impl Global for OpenProjects {}

impl OpenProjects {
    /// From now on `tell` is called when a project of one of the kinds of `owner` is not open
    /// in any window any more, with its folder and its kind: its marker went, or the last
    /// window that had it was closed or opened another folder. It takes the place of the one
    /// `owner` had.
    pub fn on_closed(&mut self, owner: &str, tell: impl Fn(&Path, &str, &mut App) + 'static) {
        self.tell_closed.insert(owner.into(), Rc::new(tell));
    }

    /// `owner` is not told any more, as when a plugin is unloaded.
    pub fn unregister_owner(&mut self, owner: &str) {
        self.tell_closed.remove(owner);
    }

    /// A window that had the projects `before` has `now`. Tells of those no window has.
    fn change(before: &[ProjectKey], now: &[ProjectKey], cx: &mut App) {
        if before == now {
            return;
        }
        let open = cx.default_global::<Self>();
        for project in now.iter().filter(|it| !before.contains(it)) {
            *open.windows.entry(project.clone()).or_default() += 1;
        }
        let mut closed = Vec::new();
        for project in before.iter().filter(|it| !now.contains(it)) {
            let Some(windows) = open.windows.get_mut(project) else {
                continue;
            };
            *windows -= 1;
            if *windows == 0 {
                open.windows.remove(project);
                let tell = open.tell_closed.get(&project.0).cloned();
                closed.extend(tell.map(|tell| (tell, project)));
            }
        }
        for (tell, (_, kind, folder)) in closed {
            tell(folder, kind, cx);
        }
    }
}

/// In how many windows each root of a model that all of them share is, by its owner and its
/// folder: what is known of a root is kept until the last of them leaves it.
#[derive(Default)]
pub(crate) struct RootWindows(HashMap<(Arc<str>, PathBuf), usize>);

impl RootWindows {
    /// A window that had the roots `before` has `now`. Those no window has any more: what is
    /// known of them goes.
    pub(crate) fn change(
        &mut self,
        before: &[(Arc<str>, PathBuf)],
        now: &[(Arc<str>, PathBuf)],
    ) -> Vec<(Arc<str>, PathBuf)> {
        for root in now.iter().filter(|it| !before.contains(it)) {
            *self.0.entry(root.clone()).or_default() += 1;
        }
        let mut left = Vec::new();
        for root in before.iter().filter(|it| !now.contains(it)) {
            let Some(windows) = self.0.get_mut(root) else {
                continue;
            };
            *windows -= 1;
            if *windows == 0 {
                self.0.remove(root);
                left.push(root.clone());
            }
        }
        left
    }
}

/// The roots found in a workspace's project.
#[derive(Default)]
pub(crate) struct FoundRoots {
    roots: Arc<Vec<ProjectRoot>>,
    /// The same, as they were counted in [`OpenProjects`].
    open: Vec<ProjectKey>,
    /// The versions of the file index and of the registry the roots were last looked for
    /// with. `None`: not looked for yet in this folder.
    seen: Option<(u64, u64)>,
    /// The search in progress. A new one replaces it, which ends it.
    search: Option<Task<()>>,
    /// Whether that search has not ended yet.
    is_searching: bool,
    /// See [`Workspace::changes_with_roots`].
    changed: u64,
}

impl Workspace {
    /// The roots of the projects in the open folder, for every registered kind: sorted by
    /// path, from the folder and with `/` between directories. They follow the folder and
    /// the registry within a moment; the workspace notifies when they change.
    pub fn project_roots(&self) -> Arc<Vec<ProjectRoot>> {
        self.project_roots.roots.clone()
    }

    /// Whether the folder at `path` is one of them, of the kind `kind` of `owner`.
    pub(crate) fn has_project(&self, owner: &str, kind: &str, path: &Path) -> bool {
        let mut open = self.project_roots.open.iter();
        open.any(|(by, its, at)| **by == *owner && **its == *kind && at == path)
    }

    /// Whether the folder at `path` is one of them, of any kind of `owner`.
    pub(crate) fn has_project_at(&self, owner: &str, path: &Path) -> bool {
        let mut open = self.project_roots.open.iter();
        open.any(|(by, _, at)| **by == *owner && at == path)
    }

    /// How many changes the files of the folder had ([`FileIndex::changed`]) that the roots
    /// take into account. It falls behind while the roots are looked for: whoever does
    /// something about the roots when files change goes by this, and not by the index, for a
    /// project that was just deleted is still among the roots then.
    ///
    /// [`FileIndex::changed`]: xm_project::FileIndex::changed
    pub(crate) fn changes_with_roots(&self) -> u64 {
        self.project_roots.changed
    }

    /// Another folder was opened, or the window closes: the roots of the last one are not
    /// its roots.
    pub(crate) fn forget_project_roots(&mut self, cx: &mut Context<Self>) {
        let last = std::mem::take(&mut self.project_roots);
        OpenProjects::change(&last.open, &[], cx);
    }

    /// The search for the roots ended with these.
    fn set_project_roots(&mut self, roots: Vec<ProjectRoot>, cx: &mut Context<Self>) {
        let Some(project) = self.project.as_ref() else {
            return;
        };
        if *self.project_roots.roots == roots {
            return;
        }
        let folder = project.entry(project.root()).path();
        let key = |root: &ProjectRoot| {
            let path = match root.path.is_empty() {
                true => folder.to_path_buf(),
                false => folder.join(&root.path),
            };
            (root.owner.clone(), root.kind.clone(), path)
        };
        let open = roots.iter().map(key).collect();
        self.project_roots.roots = Arc::new(roots);
        let before = std::mem::replace(&mut self.project_roots.open, open);
        OpenProjects::change(&before, &self.project_roots.open, cx);
        cx.notify();
    }

    /// Looks for the roots again if the file index has a new list or the kinds changed
    /// since the last time. The search runs in the background: a folder can have a great
    /// many entries.
    pub(crate) fn refresh_project_roots(&mut self, cx: &mut Context<Self>) {
        let Some(index) = &self.file_index else {
            return;
        };
        // Read before the list, which then has these changes: the index counts them after.
        let changed = index.changed();
        let registry = cx.try_global::<ProjectKindRegistry>();
        let seen = (index.version(), registry.map_or(0, |kinds| kinds.version));
        // Before its first list the index has nothing to search.
        if seen.0 == 0 {
            return;
        }
        // What works on them, as a language server, is started with the settings of the project.
        if self.awaits_settings(cx) {
            return;
        }
        if self.project_roots.seen == Some(seen) {
            // The same files, though one may have been written.
            if !self.project_roots.is_searching {
                self.project_roots.changed = changed;
            }
            return;
        }
        self.project_roots.seen = Some(seen);
        self.project_roots.is_searching = true;
        let kinds: Vec<ProjectKind> = registry
            .map(|registry| registry.kinds.clone())
            .unwrap_or_default();
        let entries = index.entries();
        let search = cx.background_spawn(async move { find_roots(&kinds, &entries) });
        self.project_roots.search = Some(cx.spawn(async move |workspace, cx| {
            let roots = search.await;
            workspace
                .update(cx, |workspace, cx| {
                    workspace.project_roots.is_searching = false;
                    workspace.project_roots.changed = changed;
                    workspace.set_project_roots(roots, cx);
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
