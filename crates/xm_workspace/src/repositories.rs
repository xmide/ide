//! The repositories of the open folders (decision-82): who looks after them, and which ones
//! each window has.
//!
//! A provider of source control, such as a plugin, registers in [`SourceControl`] the names
//! that mark a folder as one of its repositories. Each window looks for them, in the
//! background, among the files its index has, so what is excluded is not searched, down to a
//! depth the user sets; and above its folders on the disk. A folder of another machine is
//! looked through there, with one command. A repository is open, and its provider told, for as
//! long as a window has it; what the provider says of it is in [`SourceControl::repositories`].

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui::{App, AppContext, Context, EntityId, Global, SharedString, Task};
use xm_project::{Excludes, FolderElsewhere, Quiet};
use xm_scm::find::{find_from, find_inside};
use xm_scm::{
    Found, HistoryPage, HistoryQuery, Markers, Repositories, Repository, RepositoryId, SetEvent,
    repository_of,
};
use xm_settings::{Kind, RegisterError, Setting, Settings, SettingsRegistry, Value};
use xm_ssh::quoted;

use crate::asked::Asked as AskedFor;
use crate::file_versions::{FileContent, VersionRequest};
use crate::history::{HistoryRequest, NamesRequest};
use crate::remote::Remote;
use crate::remote_index::run_script_there;
use crate::repository_changes::Watching;
use crate::source_control_actions::{
    ActionRun, ActionTarget, HistoryTarget, ProviderAction, RunningActions,
};
use crate::{DuplicateId, Workspace};

const DEPTH_KEY: &str = "scm.search_depth";
const DEPTH: i64 = 4;

/// Registers the settings of source control.
///
/// # Errors
/// If one of their keys is taken.
pub fn register_source_control_settings(
    registry: &mut SettingsRegistry,
) -> Result<(), RegisterError> {
    crate::changed_lines::register_setting(registry)?;
    crate::file_states::register_setting(registry)?;
    crate::diff_tab::register_setting(registry)?;
    crate::source_control_message::register_setting(registry)?;
    registry.register(Setting {
        key: DEPTH_KEY.into(),
        kind: Kind::Integer { min: 0, max: 100 },
        default: Value::Integer(DEPTH),
        description: "How many folders below the open one repositories are looked for. With 0, \
                      only the open folder itself and those above it. What is excluded, or \
                      ignored by an ignore file, is not searched."
            .into(),
        per_language: false,
    })
}

/// What a provider of source control is asked.
pub enum SourceControlRequest {
    /// To look after the repository in the folder `root`, which holds `marker`.
    Open {
        repository: RepositoryId,
        root: PathBuf,
        marker: String,
        /// How it is reached, if it is on another machine: through the window that has it.
        there: Option<Arc<dyn FolderElsewhere>>,
    },
    /// Something may have changed in it: its files, or what the tool keeps of it.
    Changed {
        repository: RepositoryId,
        files: bool,
        kept: bool,
    },
    /// The user chose the provider's action `action` in it, for these files, or for all of
    /// it. To be ended with [`finish_repository_action`](crate::finish_repository_action).
    Act {
        run: ActionRun,
        repository: RepositoryId,
        action: String,
        targets: Vec<ActionTarget>,
        /// What the user wrote, for an action that is done with it, and only for those.
        message: Option<String>,
    },
    /// The user chose the provider's action `action` for something of its history. To be ended
    /// as [`Self::Act`].
    ActOnHistory {
        run: ActionRun,
        repository: RepositoryId,
        action: String,
        target: HistoryTarget,
        /// The one whose history is shown, if it is that of a file.
        file: Option<String>,
    },
    /// What a file is in a version the provider named: `path` is from the folder of the
    /// repository, with `/`. To be answered with
    /// [`give_file_version`](crate::give_file_version).
    ReadVersion {
        request: VersionRequest,
        repository: RepositoryId,
        version: String,
        path: String,
    },
    /// `count` commits of its history: the first or, with `after`, those that follow the page
    /// that gave it. To be answered with [`give_history`](crate::give_history).
    ReadHistory {
        request: HistoryRequest,
        repository: RepositoryId,
        query: HistoryQuery,
        after: Option<String>,
        count: u32,
    },
    /// All its names that point at commits. To be answered with
    /// [`give_names`](crate::give_names).
    ReadNames {
        request: NamesRequest,
        repository: RepositoryId,
    },
    /// What the user did with one of its sets of changes, by the id of that.
    ChangeSet {
        repository: RepositoryId,
        set: String,
        event: SetEvent,
    },
    /// No window has it any more. What is still said of it is dropped.
    Close(RepositoryId),
}

pub(crate) type Ask = Rc<dyn Fn(SourceControlRequest, &mut App)>;

/// What is to be asked, and how.
type Asked = Vec<(Ask, SourceControlRequest)>;

pub(crate) struct Provider {
    /// What the user reads.
    name: String,
    /// The patterns `markers` goes by, for `find` on another machine.
    patterns: Vec<String>,
    markers: Markers,
    /// What it keeps of a repository and says nothing when it changes.
    quiet: Option<Quiet>,
    ask: Ask,
    pub(crate) actions: Vec<ProviderAction>,
    start: Vec<StartAction>,
}

/// What a provider offers where there is no repository.
#[derive(Clone)]
pub struct StartAction {
    pub title: SharedString,
    /// Also where no folder is open.
    pub without_folder: bool,
    pub run: Rc<dyn Fn(&mut App)>,
}

/// Who looks after repositories, and the repositories that are open in any window.
#[derive(Default)]
pub struct SourceControl {
    providers: Vec<Provider>,
    /// How many times the providers changed.
    version: u64,
    /// Goes up when the repositories, or what is said of them, may be others.
    changes: u64,
    repositories: Repositories,
    /// The windows that have each repository, by its owner and its folder.
    windows: HashMap<Key, Vec<Holder>>,
    /// Which of them each that is open was opened for.
    opened_for: HashMap<RepositoryId, Holder>,
    watching: Watching,
    /// What the user chose to have done and has not ended.
    pub(crate) running: RunningActions,
    /// Where the user is asked what to do with files that are not saved, before one.
    pub(crate) asked_to_save: std::collections::HashSet<RepositoryId>,
    /// What the user writes for an action, where it is not empty. It is there for as long as
    /// the IDE runs: a repository may be gone for a while, or its provider.
    messages: HashMap<MessageOf, String>,
    /// What was asked of the versions of files and is not known yet.
    pub(crate) versions_asked: Rc<RefCell<AskedFor<FileContent>>>,
    pub(crate) histories_asked: Rc<RefCell<AskedFor<HistoryPage>>>,
    pub(crate) names_asked: Rc<RefCell<AskedFor<Vec<xm_scm::CommitName>>>>,
}

/// The owner of a repository and its folder.
type Key = (Arc<str>, PathBuf);

/// Whose a message is: the provider's, for a folder of this machine or of the one called so.
type MessageOf = (Arc<str>, Option<String>, PathBuf);

/// A window that has a repository.
#[derive(Clone)]
struct Holder {
    window: EntityId,
    marker: String,
    /// The other machine it works on, and how it reaches it.
    machine: Option<(String, Arc<dyn FolderElsewhere>)>,
}

impl Holder {
    fn is_here(&self) -> bool {
        self.machine.is_none()
    }

    fn machine_name(&self) -> Option<&str> {
        self.machine.as_ref().map(|(name, _)| name.as_str())
    }
}

impl Global for SourceControl {}

impl SourceControl {
    /// Makes `owner`, which the user knows by `name`, look after the repositories that
    /// `marks` says a file or a folder of a name marks: those that match one of `patterns`,
    /// where `*` is any run of characters and `?` is one, in either case. `marks` is called
    /// away from the main thread; `ask` puts a request to the provider and must not wait. An
    /// owner is a provider once.
    pub fn register(
        &mut self,
        owner: &str,
        name: &str,
        patterns: Vec<String>,
        marks: impl Fn(&str) -> bool + Send + Sync + 'static,
        ask: impl Fn(SourceControlRequest, &mut App) + 'static,
    ) -> Result<(), DuplicateId> {
        if self.providers.iter().any(|it| *it.markers.owner == *owner) {
            return Err(DuplicateId(owner.to_string().into()));
        }
        self.providers.push(Provider {
            name: name.into(),
            patterns,
            markers: Markers {
                owner: owner.into(),
                marks: Arc::new(marks),
            },
            quiet: None,
            ask: Rc::new(ask),
            actions: Vec::new(),
            start: Vec::new(),
        });
        self.version += 1;
        Ok(())
    }

    /// `owner` is not told of changes in what `is_quiet` says yes to: a path from the marker of
    /// a repository or from a folder that the provider has watched. To be said before its
    /// first repository is opened; it is asked away from the main thread.
    pub fn set_quiet(
        &mut self,
        owner: &str,
        is_quiet: impl Fn(&Path) -> bool + Send + Sync + 'static,
    ) {
        if let Some(provider) = self.provider_mut(owner) {
            provider.quiet = Some(Arc::new(is_quiet));
        }
    }

    /// What `owner` offers where there is no repository.
    pub fn set_start(&mut self, owner: &str, start: Vec<StartAction>) {
        if let Some(provider) = self.provider_mut(owner) {
            provider.start = start;
        }
    }

    /// What the providers offer in a window without a repository.
    pub(crate) fn start_actions(&self, has_folder: bool) -> impl Iterator<Item = &StartAction> {
        let all = self.providers.iter().flat_map(|it| &it.start);
        all.filter(move |it| has_folder || it.without_folder)
    }

    /// `owner` looks after nothing any more, as when a plugin is unloaded: its repositories
    /// are forgotten. Returns whether it was a provider.
    pub fn unregister_owner(&mut self, owner: &str) -> bool {
        let before = self.providers.len();
        self.providers.retain(|it| *it.markers.owner != *owner);
        self.repositories.close_all_of(owner);
        self.running.forget_owner(owner);
        self.versions_asked.borrow_mut().forget_owner(owner);
        self.histories_asked.borrow_mut().forget_owner(owner);
        self.names_asked.borrow_mut().forget_owner(owner);
        self.changes += 1;
        let all = &self.repositories;
        self.opened_for.retain(|id, _| all.get(*id).is_some());
        let removed = self.providers.len() != before;
        if removed {
            self.version += 1;
        }
        removed
    }

    /// A number that is another once the repositories, or what is said of them, are.
    pub(crate) fn changes(&self) -> u64 {
        self.changes
    }

    pub fn has_providers(&self) -> bool {
        !self.providers.is_empty()
    }

    /// The name the user knows the provider `owner` by.
    pub fn provider_name(&self, owner: &str) -> Option<&str> {
        self.provider(owner).map(|it| it.name.as_str())
    }

    /// Those that are open in any window.
    pub fn repositories(&self) -> &Repositories {
        &self.repositories
    }

    /// For what a provider says of them.
    pub fn repositories_mut(&mut self) -> &mut Repositories {
        self.changes += 1;
        &mut self.repositories
    }

    pub(crate) fn watching(&self) -> &Watching {
        &self.watching
    }

    /// Those that are on this machine.
    pub(crate) fn repositories_here(&self) -> impl Iterator<Item = &Repository> {
        let is_here = |it: &&Repository| self.opened_for.get(&it.id).is_some_and(Holder::is_here);
        self.repositories.iter().filter(is_here)
    }

    /// How the provider of a repository that is open is asked.
    pub(crate) fn asker_of(&self, repository: RepositoryId) -> Option<Ask> {
        let owner = &self.repositories.get(repository)?.owner;
        self.provider(owner).map(|it| it.ask.clone())
    }

    pub(crate) fn quiet_of(&self, repository: RepositoryId) -> Option<Quiet> {
        let owner = &self.repositories.get(repository)?.owner;
        self.provider(owner)?.quiet.clone()
    }

    /// What is written in the message box of a repository.
    pub fn message(&self, repository: RepositoryId) -> &str {
        let its = self.message_of(repository);
        let written = its.and_then(|its| self.messages.get(&its));
        written.map_or("", String::as_str)
    }

    fn message_of(&self, repository: RepositoryId) -> Option<MessageOf> {
        let its = self.repositories.get(repository)?;
        let machine = self.machine_of(repository).map(ToOwned::to_owned);
        Some((its.owner.clone(), machine, its.root.clone()))
    }

    /// The other machine that a repository is on, if it is.
    pub(crate) fn machine_of(&self, repository: RepositoryId) -> Option<&str> {
        self.opened_for.get(&repository)?.machine_name()
    }

    /// The user writes `text` in the message box of a repository that is open.
    pub fn write_message(&mut self, repository: RepositoryId, text: &str) {
        let Some(its) = self.message_of(repository) else {
            return;
        };
        match text {
            "" => drop(self.messages.remove(&its)),
            text => drop(self.messages.insert(its, text.to_owned())),
        }
    }

    /// `owner` sets what is written in the message box of a repository of its own: only if
    /// that is `instead_of`, if it says so.
    pub fn set_message(
        &mut self,
        owner: &str,
        repository: RepositoryId,
        text: &str,
        instead_of: Option<&str>,
    ) {
        let is_its = |it: &Repository| *it.owner == *owner;
        // The ends of the lines are as the box has them.
        let written = |text: &str| text.replace("\r\n", "\n");
        if self.repositories.get(repository).is_some_and(is_its)
            && instead_of.is_none_or(|it| written(it) == self.message(repository))
        {
            self.write_message(repository, &written(text));
        }
    }

    pub(crate) fn actions_of(&self, owner: &str) -> &[ProviderAction] {
        self.provider(owner).map_or(&[], |it| &it.actions)
    }

    pub(crate) fn provider_mut(&mut self, owner: &str) -> Option<&mut Provider> {
        let mut providers = self.providers.iter_mut();
        providers.find(|it| *it.markers.owner == *owner)
    }

    fn provider(&self, owner: &str) -> Option<&Provider> {
        let mut providers = self.providers.iter();
        providers.find(|it| *it.markers.owner == *owner)
    }

    /// `window` had the repositories `before` and has `found`, on this machine or on another.
    /// Says what it has now, and what is to be asked.
    fn change(
        &mut self,
        window: EntityId,
        machine: Option<(String, Arc<dyn FolderElsewhere>)>,
        before: &[Key],
        found: Vec<Found>,
    ) -> (Vec<Key>, Asked) {
        self.changes += 1;
        for key in before {
            if let Some(holders) = self.windows.get_mut(key) {
                holders.retain(|it| it.window != window);
            }
        }
        // It may be gone since they were looked for.
        let found = found.into_iter();
        let found = found.filter(|it| self.provider(&it.owner).is_some());
        let mut now = Vec::new();
        for Found {
            owner,
            root,
            marker,
        } in found.collect::<Vec<_>>()
        {
            let key = (owner, root);
            let machine = machine.clone();
            let holder = Holder {
                window,
                marker,
                machine,
            };
            self.windows.entry(key.clone()).or_default().push(holder);
            now.push(key);
        }
        let gone = before.iter().filter(|key| !now.contains(key));
        let asked = now.iter().chain(gone).flat_map(|key| self.settle(key));
        let asked = asked.collect();
        (now, asked)
    }

    /// The windows that have the repository `key` are others: it is opened, closed, or opened
    /// again for another of them. What is asked of its provider.
    ///
    /// A path has no machine in it, for a provider (decision-54): there is one repository at
    /// each. One of another machine goes before one of this, whose windows do without it
    /// meanwhile, and is reached through the window it was opened for.
    fn settle(&mut self, key: &Key) -> Asked {
        let holders = self.windows.get(key).cloned().unwrap_or_default();
        if holders.is_empty() {
            self.windows.remove(key);
        }
        let (owner, root) = key;
        let Some(ask) = self.provider(owner).map(|it| it.ask.clone()) else {
            return Vec::new();
        };
        let mut asked = Vec::new();
        let known = self.repositories.at(owner, root);
        if let Some((id, marker)) = known.map(|it| (it.id, it.marker.clone())) {
            let is_kept = self.opened_for.get(&id).is_some_and(|its| {
                let same = |it: &&Holder| match its.is_here() {
                    true => it.is_here(),
                    false => it.window == its.window && it.machine_name() == its.machine_name(),
                };
                let is_yielding = its.is_here() && !holders.iter().all(Holder::is_here);
                // Marked in another way it is something else: a folder of its own may have
                // become a worktree of another.
                let mut same = holders.iter().filter(same);
                !is_yielding && same.any(|it| it.marker == marker)
            });
            if is_kept {
                return asked;
            }
            self.repositories.close(id);
            self.opened_for.remove(&id);
            asked.push((ask.clone(), SourceControlRequest::Close(id)));
        }
        let mut there = holders.iter().filter(|it| !it.is_here());
        let Some(holder) = there.next().or(holders.last()) else {
            return asked;
        };
        let marker = holder.marker.clone();
        if let Some(repository) = self.repositories.open(owner, root, &marker) {
            let there = holder.machine.as_ref().map(|(_, there)| there.clone());
            self.opened_for.insert(repository, holder.clone());
            let request = SourceControlRequest::Open {
                repository,
                root: root.clone(),
                marker,
                there,
            };
            asked.push((ask, request));
        }
        asked
    }

    /// Those that are open of `keys`, on the machine of this name or on this one.
    fn on<'a>(
        &'a self,
        machine: Option<&'a str>,
        keys: &'a [Key],
    ) -> impl Iterator<Item = &'a Repository> {
        self.repositories.iter().filter(move |it| {
            let opened = self.opened_for.get(&it.id);
            opened.is_some_and(|its| its.machine_name() == machine)
                && keys.iter().any(|key| key.0 == it.owner && key.1 == it.root)
        })
    }
}

/// What the repositories of a window were last looked for with: the version of its file index,
/// that of the providers, and the depth.
type Seen = (u64, u64, usize);

/// The repositories a window has.
#[derive(Default)]
pub(crate) struct FoundRepositories {
    roots: Vec<Key>,
    /// `None`: not looked for yet in this folder, or to be looked for again.
    seen: Option<Seen>,
    /// The search in progress. A new one replaces it, which ends it.
    search: Option<Task<()>>,
    /// That one runs on another machine, where it cannot be ended: it is waited for.
    is_there: bool,
}

impl Workspace {
    /// The repositories of the window's folders, in them and above them, sorted by folder.
    pub fn repositories<'a>(&'a self, cx: &'a App) -> impl Iterator<Item = &'a Repository> {
        let all = cx.try_global::<SourceControl>().into_iter();
        all.flat_map(|it| it.on(self.machine(), &self.found_repositories.roots))
    }

    /// The repository the file at `path` belongs to: the innermost of the window's.
    pub fn repository_of<'a>(&'a self, path: &Path, cx: &'a App) -> Option<&'a Repository> {
        repository_of(self.repositories(cx), path)
    }

    /// They are looked for again: what is above the folders is not watched.
    pub(crate) fn repositories_may_have_changed(&mut self) {
        self.found_repositories.seen = None;
    }

    /// Looks for the repositories again if the files of the project came or went, or the
    /// providers or the setting changed, since the last time.
    pub(crate) fn refresh_repositories(&mut self, cx: &mut Context<Self>) {
        let (Some(index), Some(project)) = (&self.file_index, &self.project) else {
            return;
        };
        let Some(all) = cx.try_global::<SourceControl>() else {
            return;
        };
        let settings = Settings::global(cx);
        let depth: Option<i64> =
            settings.and_then(|it| it.read(cx).get(DEPTH_KEY, self.settings_project.as_deref()));
        let depth = usize::try_from(depth.unwrap_or(DEPTH)).unwrap_or(0);
        let seen = (index.version(), all.version, depth);
        // Before its first list the index has nothing to search.
        if seen.0 == 0 || self.found_repositories.seen == Some(seen) {
            return;
        }
        let there = match &self.machine {
            // Where nothing can be run, or not now, nobody could look after them.
            Some(_) if !self.runs_there() || self.not_connected().is_some() => return,
            Some(_) if self.found_repositories.is_there => return,
            Some(_) => self.remote_connection.clone(),
            None => None,
        };
        self.found_repositories.seen = Some(seen);
        self.found_repositories.is_there = there.is_some();
        let mut folders = vec![project.entry(project.root()).path().to_path_buf()];
        folders.extend(self.added_folders());
        let markers: Vec<Markers> = all.providers.iter().map(|it| it.markers.clone()).collect();
        let patterns = all.providers.iter().flat_map(|it| it.patterns.clone());
        let patterns: Vec<String> = patterns.collect();
        let excludes = Excludes::new(&folders[0], &self.file_excludes(cx));
        let names = index.entries();
        let search = cx.background_spawn(async move {
            let search = Search {
                markers,
                folders,
                depth,
            };
            match there {
                _ if search.markers.is_empty() => Ok(Vec::new()),
                None => Ok(search.here(&names)),
                Some(there) => search.there(&there, &patterns, &names, &excludes),
            }
        });
        self.found_repositories.search = Some(cx.spawn(async move |workspace, cx| {
            let found = search.await;
            let _ = workspace.update(cx, |workspace, cx| {
                workspace.found_repositories.is_there = false;
                match found {
                    Ok(found) => workspace.set_repositories(found, cx),
                    // Those there were stay; it is tried again with the next list of files.
                    Err(error) => {
                        eprintln!("xmide: the repositories were not looked for: {error}");
                    }
                }
            });
        }));
    }

    fn set_repositories(&mut self, found: Vec<Found>, cx: &mut Context<Self>) {
        let reach = self.remote_reach.as_ref().map(|it| it.reach());
        let machine = self.machine.as_ref().map(ToString::to_string);
        // Without a way to reach the other machine nobody could look after them; and they are
        // not to be taken for some of this one.
        if machine.is_some() && reach.is_none() && !found.is_empty() {
            return self.repositories_may_have_changed();
        }
        let before = std::mem::take(&mut self.found_repositories.roots);
        let window = cx.entity_id();
        let all = cx.default_global::<SourceControl>();
        let (now, asked) = all.change(window, machine.zip(reach), &before, found);
        let changed = now != before || !asked.is_empty();
        self.found_repositories.roots = now;
        for (ask, request) in asked {
            ask(request, cx);
        }
        if changed {
            cx.notify();
        }
    }

    /// Another folder is opened, or the window closes: its repositories are closed, but for
    /// those another window has.
    pub(crate) fn forget_repositories(&mut self, cx: &mut Context<Self>) {
        self.found_repositories.search = None;
        self.found_repositories.seen = None;
        self.found_repositories.is_there = false;
        if !self.found_repositories.roots.is_empty() {
            self.set_repositories(Vec::new(), cx);
        }
    }
}

/// What the repositories of a window are looked for with, away from the main thread.
struct Search {
    markers: Vec<Markers>,
    /// Of the project.
    folders: Vec<PathBuf>,
    depth: usize,
}

impl Search {
    /// On this machine, where the project has `names`.
    #[allow(
        clippy::disallowed_methods,
        reason = "the folders above one of this machine; another's are listed there"
    )]
    fn here(&self, names: &[String]) -> Vec<Found> {
        self.all(names, |folder| {
            // What cannot be read has none that could be.
            let inside = std::fs::read_dir(folder).into_iter().flatten().flatten();
            let names = inside.filter_map(|entry| entry.file_name().into_string().ok());
            names.collect()
        })
    }

    fn all(&self, names: &[String], names_in: impl Fn(&Path) -> Vec<String>) -> Vec<Found> {
        let mut found = find_inside(&self.markers, &self.folders, names, self.depth);
        for folder in &self.folders {
            for above in find_from(&self.markers, folder, &found, &names_in) {
                // Two folders may be in the same one.
                if !found.contains(&above) {
                    found.push(above);
                }
            }
        }
        found
    }

    /// On the machine of `connection`, where the project has the files and folders `listed`:
    /// `find` says where there are names like `patterns`.
    fn there(
        &self,
        connection: &Remote,
        patterns: &[String],
        listed: &[String],
        excludes: &Excludes,
    ) -> Result<Vec<Found>, String> {
        let folder = &self.folders[0];
        let script = find_script(folder, patterns, self.depth)
            .ok_or("the path of the folder is not text")?;
        let output = run_script_there(connection, &script)?;
        let output = String::from_utf8_lossy(&output);
        let paths = output.split('\0').filter(|it| !it.is_empty());
        let paths: Vec<&Path> = paths.map(Path::new).collect();
        let names = paths.iter().filter_map(|it| it.strip_prefix(folder).ok());
        let mut names: Vec<&str> = names.filter_map(Path::to_str).collect();
        names.sort_unstable();
        Ok(
            self.all(&not_ignored(&names, listed, excludes, folder), |outer| {
                let inside = paths.iter().filter(|it| it.parent() == Some(outer));
                let names = inside.filter_map(|it| it.file_name()?.to_str());
                names.map(str::to_owned).collect()
            }),
        )
    }
}

/// Of `names`, markers from `folder` on another machine, sorted: those in folders that are
/// neither excluded nor ignored. An ignored folder is not among `listed`, what there is in the
/// project; nor is what is inside a repository of its own, of which only the folder is.
fn not_ignored(
    names: &[&str],
    listed: &[String],
    excludes: &Excludes,
    folder: &Path,
) -> Vec<String> {
    let has_files = |of: &str| {
        let inside = format!("{of}/");
        // Not the folder itself, which is listed with a slash too.
        let at = listed.partition_point(|it| *it <= inside);
        listed.get(at).is_some_and(|it| it.starts_with(&inside))
    };
    // The folders of those of which nothing inside is listed.
    let mut closed: Vec<String> = Vec::new();
    let mut kept = Vec::new();
    for name in names {
        let Some((of, _)) = name.rsplit_once('/') else {
            kept.push((*name).to_owned());
            continue;
        };
        let is_known = listed.binary_search_by(|it| it.as_str().cmp(of)).is_ok();
        let in_closed = closed.iter().any(|it| Path::new(of).starts_with(it));
        if (is_known || in_closed) && !excludes.excludes(&folder.join(of), true) {
            if !has_files(of) {
                closed.push(of.to_owned());
            }
            kept.push((*name).to_owned());
        }
    }
    kept
}

/// Prints the whole path of what is named like `patterns`: in `folder` and `depth` folders
/// below it, and in those it is inside of. `None` if its path is not text.
fn find_script(folder: &Path, patterns: &[String], depth: usize) -> Option<String> {
    let names = patterns.iter().map(|pattern| {
        // What only `find` would take for more than itself.
        let pattern = pattern.replace('[', "\\[");
        format!("-iname {}", quoted(&pattern))
    });
    let names = names.collect::<Vec<_>>().join(" -o ");
    let above = folder.ancestors().skip(1);
    let above: Option<Vec<String>> = above.map(|it| it.to_str().map(quoted)).collect();
    let (above, folder) = (above?.join(" "), quoted(folder.to_str()?));
    let depth = depth + 1;
    // Folders that cannot be read are no failure. Nothing is looked for inside of what is
    // found.
    Some(format!(
        "cd -- {folder} || exit 1\n\
         find {folder} -mindepth 1 -maxdepth {depth} \\( {names} \\) -print0 -prune 2>/dev/null\n\
         for above in {above}; do\n\
         find \"$above\" -mindepth 1 -maxdepth 1 \\( {names} \\) -print0 2>/dev/null\n\
         done\n\
         exit 0\n"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Nowhere;

    impl FolderElsewhere for Nowhere {
        fn files(&self) -> Option<Arc<dyn xm_project::Files>> {
            None
        }

        fn list(&self, _: &Path) -> Result<Vec<String>, String> {
            Ok(Vec::new())
        }

        fn programs(&self) -> Option<Arc<dyn xm_process::Programs>> {
            None
        }
    }

    /// A repository of another machine is reached through the window it was opened for, and is
    /// never taken for the one at the same path of this machine.
    #[test]
    fn a_repository_of_another_machine_is_opened_through_a_window_that_has_it() {
        let mut all = SourceControl::default();
        let git = |name: &str| name == ".git";
        all.register("git", "Git", vec![".git".into()], git, |_, _| {})
            .unwrap();
        let key: Key = ("git".into(), "/w".into());
        let found = || Found {
            owner: "git".into(),
            root: "/w".into(),
            marker: ".git".into(),
        };
        let reach: Arc<dyn FolderElsewhere> = Arc::new(Nowhere);
        let mut change = |window: u64, machine: Option<&str>, has: bool| {
            let window = EntityId::from(window);
            let machine = machine.map(|name| (name.to_owned(), reach.clone()));
            let before = match has {
                true => Vec::new(),
                false => vec![key.clone()],
            };
            let now = has.then(found).into_iter().collect();
            let (_, asked) = all.change(window, machine, &before, now);
            let told = |(_, asked): (Ask, SourceControlRequest)| match asked {
                SourceControlRequest::Open {
                    repository, there, ..
                } => format!("open {} {}", repository.0, there.is_some()),
                SourceControlRequest::Changed { .. } => unreachable!("nothing changed"),
                SourceControlRequest::Act { .. } | SourceControlRequest::ActOnHistory { .. } => {
                    unreachable!("nothing was chosen")
                }
                SourceControlRequest::ChangeSet { .. } => unreachable!("nothing is shown"),
                SourceControlRequest::ReadVersion { .. }
                | SourceControlRequest::ReadHistory { .. }
                | SourceControlRequest::ReadNames { .. } => unreachable!("nothing was read"),
                SourceControlRequest::Close(id) => format!("close {}", id.0),
            };
            let asked: Vec<_> = asked.into_iter().map(told).collect();
            let keys = [key.clone()];
            let shown = |machine| all.on(machine, &keys).next().map(|it| it.id.0);
            (asked, shown(None), shown(Some("server")))
        };
        let none: Vec<String> = Vec::new();
        assert_eq!(
            change(1, None, true),
            (vec!["open 1 false".into()], Some(1), None)
        );
        // The same path on a server: this machine's makes way.
        let opened = vec!["close 1".into(), "open 2 true".into()];
        assert_eq!(change(2, Some("server"), true), (opened, None, Some(2)));
        assert_eq!(
            change(3, Some("server"), true),
            (none.clone(), None, Some(2))
        );
        // The window it was opened for leaves: through the other from now on.
        let opened = vec!["close 2".into(), "open 3 true".into()];
        assert_eq!(change(2, Some("server"), false), (opened, None, Some(3)));
        let opened = vec!["close 3".into(), "open 4 false".into()];
        assert_eq!(change(3, Some("server"), false), (opened, Some(4), None));
        // On this machine it does not matter which window it was opened for.
        assert_eq!(change(4, None, true), (none.clone(), Some(4), None));
        assert_eq!(change(1, None, false), (none, Some(4), None));
        let closed = vec!["close 4".into()];
        assert_eq!(change(4, None, false), (closed, None, None));
        assert!(all.windows.is_empty() && all.opened_for.is_empty());
    }

    #[test]
    fn a_marker_in_an_ignored_folder_of_another_machine_is_left_out() {
        // As git lists it: of a repository of its own only the folder, and a slash.
        let listed = ["a.txt", "ide", "ide/", "lib", "lib/b.c", "out", "out/c"];
        let listed = listed.map(str::to_owned);
        let excludes = Excludes::new(Path::new("/w"), &["out/".into()]);
        let names = [
            ".git",
            "ide/.git",
            "ide/vendor/x/.git",
            "lib/.git",
            "lib/target/dep/.git",
            "node_modules/y/.git",
            "out/.git",
        ];
        let kept = not_ignored(&names, &listed, &excludes, Path::new("/w"));
        assert_eq!(kept, [".git", "ide/.git", "ide/vendor/x/.git", "lib/.git"]);
    }
}
