//! Run configurations: what can be run in the open projects, and who finds it.
//!
//! [`RunConfigurations`] is a GPUI global with the providers and what each of them said.
//! Whoever knows what can be run in some kinds of project (a plugin, from its manifest,
//! decision-36) registers as a provider, with a way to be asked; what it answers, whenever
//! it does, it gives with [`RunConfigurations::set`].
//!
//! Each workspace keeps the global in step with its project roots
//! ([`Workspace::project_roots`]), as it does for tests (see `test_explorer.rs`): a root
//! of a kind a provider names is added and its provider asked, and asked again when the
//! files of the folder changed; a root that is gone is removed with what could be run in it.
//! The open folder is also a root of the user's own configurations, when it has the file
//! of them (see `user_run_configurations.rs`), read at the same moments.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui::{App, Context, Global, Window};
use xm_project::ProjectRoot;

use crate::project_roots::RootWindows;
use crate::user_run_configurations::{USER_RUN_FILE, USER_RUN_OWNER, read_user_runs};
use crate::{DebugStart, DuplicateId, Notification, NotificationLevel, Workspace, notify};

/// Something that can be run: a program and how to start it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunConfiguration {
    /// The provider's name for it, unique in its root.
    pub id: String,
    /// What the user reads.
    pub label: String,
    /// A name looked for in the user's `PATH`, or a path, from `cwd` if not absolute.
    pub program: String,
    pub args: Vec<String>,
    /// The folder to start it in; the root without one.
    pub cwd: Option<PathBuf>,
    /// Variables added to the environment, or replacing those of the same name.
    pub env: Vec<(String, String)>,
    /// What it is debugged with, if it can be: see `Workspace::debug_run`.
    pub debug: Option<RunDebug>,
}

/// What a run configuration is debugged with (decision-37): a debugger, and what its
/// adapter is told. The program, arguments, folder and environment of the configuration
/// are for running it; the adapter is told this, with what of those its debugger says how
/// to tell and this leaves out (decision-56, `DebugLaunchFields::fill`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunDebug {
    /// The id of a debugger that has an adapter (see `debug_sessions.rs`): one of the
    /// configuration's owner, else the first so called.
    pub debugger: String,
    pub start: DebugStart,
    /// What the adapter is told with the request, in its own terms.
    pub arguments: serde_json::Value,
    /// What builds the program, run before the adapter is started (see `debug_builds.rs`).
    pub build: Option<BuildStep>,
}

/// A command that builds what is debugged (decision-50), as the program of a
/// [`RunConfiguration`] is started.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuildStep {
    pub program: String,
    pub args: Vec<String>,
    /// The folder to start it in; the root without one.
    pub cwd: Option<PathBuf>,
    pub env: Vec<(String, String)>,
}

/// A provider is asked what can be run in the project at `root`, a root of the kind
/// `kind`. The answer is given with [`RunConfigurations::set`], now or later.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunDiscovery {
    pub root: PathBuf,
    pub kind: String,
}

type Ask = Rc<dyn Fn(RunDiscovery, &mut App)>;

struct RunProvider {
    owner: Arc<str>,
    /// The ids of the owner's project kinds it finds configurations in.
    kinds: Vec<String>,
    ask: Ask,
}

/// What a provider said can be run in a root.
struct RunRoot {
    owner: Arc<str>,
    root: PathBuf,
    configurations: Vec<RunConfiguration>,
}

/// What can be run in the open projects, and the providers that find it.
#[derive(Default)]
pub struct RunConfigurations {
    providers: Vec<RunProvider>,
    /// How many times the providers changed.
    version: u64,
    roots: Vec<RunRoot>,
    /// In how many windows each of them is.
    windows: RootWindows,
}

impl Global for RunConfigurations {}

impl RunConfigurations {
    /// Makes `owner` the provider of the run configurations of its project kinds `kinds`:
    /// `ask` puts a question to it, and must not wait for the answer. An owner is a
    /// provider once.
    pub fn register(
        &mut self,
        owner: &str,
        kinds: Vec<String>,
        ask: impl Fn(RunDiscovery, &mut App) + 'static,
    ) -> Result<(), DuplicateId> {
        if self.providers.iter().any(|it| &*it.owner == owner) {
            return Err(DuplicateId(owner.to_string().into()));
        }
        self.providers.push(RunProvider {
            owner: owner.into(),
            kinds,
            ask: Rc::new(ask),
        });
        self.version += 1;
        Ok(())
    }

    /// `owner` no longer provides run configurations, as when a plugin is unloaded: what
    /// it said is forgotten. Returns whether it was a provider.
    pub fn unregister_owner(&mut self, owner: &str) -> bool {
        let before = self.providers.len();
        self.providers.retain(|it| &*it.owner != owner);
        self.roots.retain(|it| &*it.owner != owner);
        let removed = self.providers.len() != before;
        if removed {
            self.version += 1;
        }
        removed
    }

    /// The provider `owner` says what can be run in `root`: it replaces what it said
    /// before. A configuration whose id was already used in the list is left out.
    /// Whether it was taken: not for a root that is not one of the owner's.
    pub fn set(&mut self, owner: &str, root: &Path, configurations: Vec<RunConfiguration>) -> bool {
        let Some(found) = self.root_mut(owner, root) else {
            return false;
        };
        let mut ids = HashSet::new();
        let first = |it: &RunConfiguration| ids.insert(it.id.clone());
        found.configurations = configurations.into_iter().filter(first).collect();
        true
    }

    /// What `owner` said can be run in `root`, in its order. `None` for a root that is
    /// not one of the owner's.
    pub fn of(&self, owner: &str, root: &Path) -> Option<&[RunConfiguration]> {
        let mut roots = self.roots.iter();
        let found = roots.find(|it| &*it.owner == owner && it.root == root)?;
        Some(&found.configurations)
    }

    fn root_mut(&mut self, owner: &str, root: &Path) -> Option<&mut RunRoot> {
        let mut roots = self.roots.iter_mut();
        roots.find(|it| &*it.owner == owner && it.root == root)
    }

    /// `owner` is asked what can be run in `root`: from now on what it says of it is
    /// kept. A workspace does this for its roots. Nothing, if it already was.
    pub fn add_root(&mut self, owner: &str, root: &Path) {
        if self.root_mut(owner, root).is_none() {
            self.roots.push(RunRoot {
                owner: owner.into(),
                root: root.into(),
                configurations: Vec::new(),
            });
        }
    }

    /// The root is gone, with what could be run in it.
    pub fn remove_root(&mut self, owner: &str, root: &Path) {
        self.roots
            .retain(|it| !(&*it.owner == owner && it.root == root));
    }

    /// A window that had the roots `before` has `now`: those no window has any more are
    /// gone.
    fn leave_roots(&mut self, before: &[(Arc<str>, PathBuf)], now: &[(Arc<str>, PathBuf)]) {
        for (owner, path) in self.windows.change(before, now) {
            self.remove_root(&owner, &path);
        }
    }
}

/// The roots a workspace has among the run configurations.
#[derive(Default)]
pub(crate) struct RunRoots {
    /// By the owner of each and its folder.
    roots: Vec<(Arc<str>, PathBuf)>,
    /// What they were last worked out from: the project roots, and the versions of the
    /// providers, and how many changes the files of the folder had. `None`: not yet in this
    /// folder.
    seen: Option<(Arc<Vec<ProjectRoot>>, u64, u64)>,
    /// Whether what can be run may have changed since the providers were last asked.
    stale: bool,
    /// What the user was last told is wrong with the file of their configurations.
    user_error: Option<String>,
    /// The compounds that file says (see `run_compounds.rs`).
    pub(crate) compounds: Vec<crate::RunCompound>,
}

impl Workspace {
    /// The roots of this workspace that have a provider of run configurations: who finds
    /// those of each, and its folder.
    pub fn run_roots(&self) -> impl Iterator<Item = (&str, &Path)> {
        let roots = self.run_roots.roots.iter();
        roots.map(|(owner, root)| (&**owner, root.as_path()))
    }

    /// The providers are asked again what can be run in every root.
    pub fn refresh_run_configurations(&mut self, cx: &mut Context<Self>) {
        self.run_roots.stale = true;
        self.sync_run_roots(cx);
    }

    /// Run: Edit Run Configurations, or the button of the panel: shows the user's file of
    /// the open folder in a tab, written with an example first if there is none.
    pub fn edit_run_configurations(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tell_not_here("Run configurations", cx) {
            return;
        }
        let source = USER_RUN_FILE;
        let folder = self
            .project()
            .map(|it| it.entry(it.root()).path().to_path_buf());
        let Some(folder) = folder else {
            let text = "Open a folder first: run configurations are kept in it.";
            let told = Notification::new(NotificationLevel::Info, "Run", text);
            return notify(told, cx);
        };
        match crate::user_run_configurations::ensure_user_run_file(&folder) {
            Ok(path) => self.open_file(path, window, cx),
            Err(error) => {
                let text = format!("{source} could not be written: {error}");
                notify(Notification::new(NotificationLevel::Error, "Run", text), cx);
            }
        }
    }

    /// A file of the folder was written: what can be run may have changed.
    pub(crate) fn run_configurations_may_have_changed(&mut self) {
        self.run_roots.stale = true;
    }

    /// Brings the run configurations in step with the project roots and the providers, if
    /// either changed since the last time: a root of a kind a provider names is added and
    /// the provider asked what can be run in it; a root that is no longer one is removed.
    /// Every provider is asked again when the files of the folder changed.
    pub(crate) fn sync_run_roots(&mut self, cx: &mut Context<Self>) {
        // With no connection to the machine of the folder there is nowhere to run them.
        let elsewhere = self.machine.is_some();
        if elsewhere && self.remote_connection.is_none() {
            return;
        }
        let project = self.project.as_ref();
        let folder = project.map(|project| project.entry(project.root()).path().to_path_buf());
        let found = self.project_roots();
        let changed = self.changes_with_roots();
        // Read only, for nothing to be told of a change when there is none.
        let providers = cx.try_global::<RunConfigurations>();
        let providers = providers.map_or(0, |all| all.version);
        let last = self.run_roots.seen.as_ref();
        let same = |last: &(Arc<Vec<ProjectRoot>>, u64, u64)| {
            Arc::ptr_eq(&last.0, &found) && (last.1, last.2) == (providers, changed)
        };
        if last.is_some_and(same) && !self.run_roots.stale {
            return;
        }
        // Files changed, whoever changed them: a binary or a script may have come or gone.
        let again = self.run_roots.stale || last.is_some_and(|last| last.2 != changed);
        self.run_roots.stale = false;
        self.run_roots.seen = Some((found.clone(), providers, changed));

        // The user's own file would be read on this machine, at a path of the other: for
        // a folder there, only what the plugins say is listed.
        let here = folder.as_deref().filter(|_| !elsewhere);
        let user = here.and_then(read_user_runs);
        let all = cx.default_global::<RunConfigurations>();
        let mut wanted: Vec<(Arc<str>, PathBuf)> = Vec::new();
        let mut asks: Vec<(Ask, RunDiscovery)> = Vec::new();
        for (folder, root) in folder
            .iter()
            .flat_map(|folder| found.iter().map(move |it| (folder, it)))
        {
            let provides = |it: &&RunProvider| {
                it.owner == root.owner && it.kinds.iter().any(|kind| **kind == *root.kind)
            };
            let Some(provider) = all.providers.iter().find(provides) else {
                continue;
            };
            let path = match root.path.is_empty() {
                true => folder.clone(),
                false => folder.join(&root.path),
            };
            let key = (root.owner.clone(), path.clone());
            let known = self.run_roots.roots.contains(&key);
            if !wanted.contains(&key) {
                wanted.push(key);
            }
            if again || !known {
                let kind = root.kind.to_string();
                asks.push((provider.ask.clone(), RunDiscovery { root: path, kind }));
            }
        }
        // The user's own, of the open folder, after the plugins'.
        let user = folder.as_ref().zip(user);
        if let Some((folder, _)) = &user {
            wanted.push((USER_RUN_OWNER.into(), (*folder).clone()));
        }
        for (owner, path) in &wanted {
            all.add_root(owner, path);
        }
        // A file that cannot be read as one leaves what was listed.
        let mut wrong = None;
        match user {
            Some((folder, Ok((said, compounds)))) => {
                all.set(USER_RUN_OWNER, folder, said);
                self.run_roots.compounds = compounds;
            }
            Some((_, Err(error))) => wrong = Some(error),
            None => self.run_roots.compounds.clear(),
        }
        all.leave_roots(&self.run_roots.roots, &wanted);
        self.run_roots.roots = wanted;
        for (ask, request) in asks {
            ask(request, cx);
        }
        // Told once, until the file says something else.
        if let Some(error) = wrong
            .as_ref()
            .filter(|_| wrong != self.run_roots.user_error)
        {
            let text = format!("{USER_RUN_FILE} cannot be read: {error}");
            let level = NotificationLevel::Error;
            notify(Notification::new(level, "Run", text), cx);
        }
        self.run_roots.user_error = wrong;
    }

    /// Another folder is opened, or the window closes: its roots are forgotten, but for
    /// those another window has.
    pub(crate) fn forget_run_roots(&mut self, cx: &mut Context<Self>) {
        let gone = std::mem::take(&mut self.run_roots);
        if gone.roots.is_empty() {
            return;
        }
        let all = cx.default_global::<RunConfigurations>();
        all.leave_roots(&gone.roots, &[]);
    }
}
