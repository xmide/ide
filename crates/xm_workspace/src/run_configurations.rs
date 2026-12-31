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
use std::time::Instant;

use gpui::{App, AsyncApp, Context, Global, WeakEntity, Window};
use xm_project::{OpenError, ProjectRoot};

use crate::project_roots::RootWindows;
use crate::user_run_configurations::{USER_RUN_FILE, USER_RUN_OWNER, parse_user_file};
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
    /// With a debugger of programs that wait for it, the program that is started and
    /// waits, in place of the configuration's own (see `debug_waits.rs`).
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
    /// What that file says runs before each of its configurations (see `run_before.rs`).
    pub(crate) before: Vec<crate::run_before::RunBefore>,
    /// The text of that file, as last read: `None` if there is none, or it was not read yet. It
    /// is read again when what can be run may have changed.
    user_text: Option<Result<String, String>>,
    /// That text was just read: it is what there is, and is not asked for again.
    user_fresh: bool,
    /// When that text was asked for.
    user_asked: Option<Instant>,
    /// When what is being read was asked for.
    user_reading: Option<Instant>,
    /// What can be run may have changed again since then.
    user_again: bool,
}

#[cfg(test)]
impl RunRoots {
    pub(crate) fn user_reading(&self) -> Option<Instant> {
        self.user_reading
    }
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
        self.with_user_run_file(window, cx, |this, path, window, cx| {
            this.open_file(path, window, cx);
        });
    }

    /// Does `then` with the user's file of the open folder, on the machine of the folder,
    /// written with an example first if there is none; one that is there is left as it
    /// is. Tells the user instead if no folder is open, or the file cannot be written.
    pub(crate) fn with_user_run_file(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, PathBuf, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let folder = self
            .project()
            .map(|it| it.entry(it.root()).path().to_path_buf());
        let Some(folder) = folder else {
            let text = "Open a folder first: run configurations are kept in it.";
            let told = Notification::new(NotificationLevel::Info, "Run", text);
            return notify(told, cx);
        };
        if let Some(why) = self.not_connected() {
            return notify(Notification::new(NotificationLevel::Error, "Run", why), cx);
        }
        let path = folder.join(USER_RUN_FILE);
        let (files, file) = (self.files(), path.clone());
        let made: xm_project::FileTask<std::io::Result<()>> = Box::pin(async move {
            if files.stamp(&file).await.is_some() {
                return Ok(());
            }
            if let Some(parent) = file.parent() {
                // It may be there.
                let _ = files.create(parent, true).await;
            }
            match files.create(&file, false).await {
                Ok(()) => {
                    let example = crate::user_run_configurations::USER_RUN_EXAMPLE;
                    files.write_text(&file, example, Default::default()).await
                }
                // Made meanwhile by someone else: theirs.
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
                Err(error) => Err(error),
            }
        });
        let done =
            move |this: &mut Self, made, window: &mut Window, cx: &mut Context<Self>| match made {
                Ok(()) => {
                    this.run_configurations_may_have_changed();
                    then(this, path, window, cx);
                }
                Err(error) => {
                    let text = format!("{USER_RUN_FILE} could not be written: {error}");
                    notify(Notification::new(NotificationLevel::Error, "Run", text), cx);
                }
            };
        self.after_files(made, window, cx, done).detach();
    }

    /// Reads the user's file of `folder`, which is open. A quick disk answers at once. Else the
    /// run configurations are brought in step again when the answer comes, if it says something
    /// else than when last read; a disk of this machine that does not answer has one reading to do.
    fn read_user_runs(&mut self, folder: &Path, cx: &mut Context<Self>) {
        let is_here = self.files.is_local();
        if is_here && self.run_roots.user_reading.is_some() {
            self.run_roots.user_again = true;
            return;
        }
        // One that did not come, as when the connection went, leaves what was listed.
        let said = move |text: Result<Option<String>, OpenError>| match text {
            Err(why) if why.did_not_come() && !is_here => None,
            Err(OpenError::Io(why)) => Some(Some(Err(why.to_string()))),
            Err(why) => Some(Some(Err(why.to_string()))),
            Ok(text) => Some(text.map(Ok)),
        };
        let asked = Instant::now();
        let read = self.files().read_small(&folder.join(USER_RUN_FILE));
        let rest = match self.ask_files(read, cx) {
            Ok(text) => {
                if let Some(text) = said(text) {
                    self.run_roots.user_asked = Some(asked);
                    self.run_roots.user_text = text;
                }
                return;
            }
            Err(rest) => rest,
        };
        self.run_roots.user_reading = Some(asked);
        let folder = folder.to_path_buf();
        let read = async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let text = said(rest.await);
            let _ = this.update(cx, |this, cx| {
                let is_last = this.run_roots.user_reading == Some(asked);
                if is_last {
                    this.run_roots.user_reading = None;
                    this.run_roots.stale |= std::mem::take(&mut this.run_roots.user_again);
                }
                let project = this.project.as_ref();
                let same_folder = project.is_some_and(|it| it.entry(it.root()).path() == folder);
                // Here the folder was closed since if it is not the last: this may be of before.
                if let Some(text) = text.filter(|_| same_folder && (is_last || !is_here)) {
                    this.user_runs_were_read(asked, text, cx);
                }
            });
        };
        cx.spawn(read).detach();
    }

    /// The user's file of the open folder had this `text`, or was not read for this
    /// reason, as it was `asked` for then. Answers can come in another order: one that is older
    /// than what is known counts for nothing. If something changed since the last look, as when the user just saved the file,
    /// it is not known whether the answer has that, and the file is read again.
    pub(crate) fn user_runs_were_read(
        &mut self,
        asked: Instant,
        text: Option<Result<String, String>>,
        cx: &mut Context<Self>,
    ) {
        if self.run_roots.user_asked.is_some_and(|last| asked < last) {
            return;
        }
        self.run_roots.user_asked = Some(asked);
        if text == self.run_roots.user_text {
            return;
        }
        let changed = self.changes_with_roots();
        let seen = self.run_roots.seen.as_ref();
        let is_last = !self.run_roots.stale && seen.is_some_and(|seen| seen.2 == changed);
        self.run_roots.user_text = text;
        self.run_roots.user_fresh = is_last;
        self.run_roots.stale = true;
        self.sync_run_roots(cx);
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
        if elsewhere && !self.runs_there() {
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

        // The user's own file: what was last read, which is read again unless that was just done.
        let user = folder.as_deref().and_then(|folder| {
            if !std::mem::take(&mut self.run_roots.user_fresh) {
                self.read_user_runs(folder, cx);
            }
            let text = self.run_roots.user_text.clone()?;
            Some(text.and_then(|text| parse_user_file(&text, folder)))
        });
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
            Some((folder, Ok((said, compounds, before)))) => {
                all.set(USER_RUN_OWNER, folder, said);
                self.run_roots.compounds = compounds;
                self.run_roots.before = before;
            }
            Some((_, Err(error))) => wrong = Some(error),
            None => {
                self.run_roots.compounds.clear();
                self.run_roots.before.clear();
            }
        }
        all.leave_roots(&self.run_roots.roots, &wanted);
        self.run_roots.roots = wanted;
        self.tell_roots(false, &self.run_roots.roots);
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
