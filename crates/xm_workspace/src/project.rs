//! The workspace's project: the folder the user opened, if any.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui::{AppContext, Context, PathPromptOptions, Task, Window};
use xm_project::{Breakpoints, EntryId, FileIndex, FolderWatcher, Session, Worktree, is_of_added};

use crate::file_moves::Moved;
use crate::{Dock, Explorer, Notification, NotificationLevel, Workspace, notify};

/// How often the workspace looks whether the project's folder changed. Changes that come
/// together (a build writing a hundred files) are then one refresh, not a hundred.
pub(crate) const WATCH_INTERVAL: Duration = Duration::from_millis(300);

/// How the project's tree is being read again.
#[derive(Default)]
pub(crate) struct TreeRefresh {
    /// Asked, and the answers have not all come.
    running: bool,
    /// Asked again meanwhile: once the answers come they may be old already.
    again: bool,
}

/// What the system calls a window without a folder.
const NO_FOLDER_TITLE: &str = "xmide";

/// The system's watch on the project's folder, and the task that acts on what it reports.
/// Dropping it ends both.
pub(crate) struct ProjectWatch {
    watcher: FolderWatcher,
    _task: Task<()>,
}

/// Says, once for as long as the IDE runs, that more folders are open than can be watched.
pub(crate) fn tell_watch_limit(cx: &mut gpui::App) {
    struct Told;
    impl gpui::Global for Told {}
    if cx.has_global::<Told>() {
        return;
    }
    cx.set_global(Told);
    let text = "More folders are open than the system watches for one app. Changes that other \
                programs make in the rest may not be seen: they are looked for \
                when you come back to the window. Close the projects you do not need, and come \
                back to this one for it to be watched again.";
    let notification = Notification::new(NotificationLevel::Warning, "Files", text);
    notify(notification, cx);
}

impl Workspace {
    /// The folder that is open. `None` until the user opens one.
    pub fn project(&self) -> Option<&Worktree> {
        self.project.as_ref()
    }

    /// Asks the files for a directory of the project, if that was not done yet, and watches
    /// it for changes from then on. For the file tree, when a directory is expanded. Until
    /// the answer comes the directory is [`xm_project::Listing::Loading`].
    pub fn load_project_directory(&mut self, id: EntryId, cx: &mut Context<Self>) {
        let asked = self.project.as_mut().and_then(|it| it.start_loading(id));
        self.watch_loaded_directories();
        let Some(path) = asked else {
            return;
        };
        let request = self.files.folder(&path);
        self.when_files(request, cx, move |this, answer, cx| {
            // Why it was not read, if the machine is not there to read it.
            let lost = this.not_connected().map(io::Error::other);
            let answer = match lost {
                Some(why) if answer.is_err() => Err(why),
                _ => answer,
            };
            if let Some(project) = this.project.as_mut() {
                project.listed(id, &path, answer);
            }
            this.load_wanted_folders(id, cx);
            this.give_wanted_entries(cx);
            cx.notify();
        });
    }

    /// Reads the wanted folders that the tree has under the directory `id`, at any depth.
    /// One that is not read yet does the same with its own when its answer comes.
    fn load_wanted_folders(&mut self, id: EntryId, cx: &mut Context<Self>) {
        let Some(project) = self
            .project
            .as_ref()
            .filter(|_| !self.wanted_folders.is_empty())
        else {
            return;
        };
        let wanted = |child: &&EntryId| self.wanted_folders.contains(project.entry(**child).path());
        let wanted: Vec<EntryId> = project
            .children(id)
            .iter()
            .filter(wanted)
            .copied()
            .collect();
        for child in wanted {
            let read = self.project.as_ref().map(|it| it.entry(child).listing());
            match read {
                Some(xm_project::Listing::NotLoaded) => self.load_project_directory(child, cx),
                _ => self.load_wanted_folders(child, cx),
            }
        }
    }

    /// The files of the project whose name has `text` in it, whichever its case, and the
    /// folders that lead to them: what the Explorer shows while its filter has a text. The
    /// files are those of the index, so also of folders that were never opened: those
    /// folders are read, and show as their answers come. `None` with no folder open. Only so
    /// many files are looked at: with more, more is to be typed.
    pub(crate) fn filter_project_files(
        &mut self,
        text: &str,
        cx: &mut Context<Self>,
    ) -> Option<HashSet<PathBuf>> {
        const MOST: usize = 500;
        let files = self.file_index.as_ref()?.files();
        let project = self.project.as_ref()?;
        let names = project.names();
        let text = text.to_lowercase();
        let name = |file: &&String| file.rsplit('/').next().unwrap_or(file).to_lowercase();
        // Those of the first folder before the others, as in the tree.
        let of_first = files.iter().filter(|file| !is_of_added(file));
        let of_added = files.iter().filter(|file| is_of_added(file));
        let all = of_first.chain(of_added);
        let matched = all.filter(|file| name(file).contains(&text));
        let mut shown = HashSet::new();
        let mut folders = HashSet::new();
        for file in matched.take(MOST) {
            let file = names.path_of(file);
            let above = file.ancestors().skip(1);
            let above = above.take_while(|above| project.folder_of(above).is_some());
            folders.extend(above.map(Path::to_path_buf));
            shown.insert(file);
        }
        self.wanted_folders = folders;
        shown.extend(self.wanted_folders.iter().cloned());
        for folder in project.folders().to_vec() {
            let project = self.project.as_ref()?;
            match project.entry(folder).listing() {
                xm_project::Listing::NotLoaded => self.load_project_directory(folder, cx),
                _ => self.load_wanted_folders(folder, cx),
            }
        }
        Some(shown)
    }

    /// New File (`directory` false) or New Folder: shows the Explorer, with a field for the
    /// name in the selected directory. Nothing happens while no folder is open.
    pub(crate) fn start_new_entry(
        &mut self,
        directory: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.project.is_none() {
            return;
        }
        self.active_panel = Some(Explorer::ID.into());
        self.side_dock.show();
        let explorer = self.active_panel_view(window, cx);
        let Some(Ok(explorer)) = explorer.map(|view| view.downcast::<Explorer>()) else {
            return;
        };
        let Some(project) = &self.project else {
            return;
        };
        // The Explorer gets the project, rather than reading it from the workspace, which is
        // being updated here.
        let parent = explorer.update(cx, |explorer, cx| {
            explorer.start_new_entry(directory, project, window, cx)
        });
        self.load_project_directory(parent, cx);
        cx.notify();
    }

    /// Rename: shows the Explorer, with a field for the new name of the selected entry.
    pub(crate) fn start_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.project.is_none() {
            return;
        }
        self.active_panel = Some(Explorer::ID.into());
        self.side_dock.show();
        let explorer = self.active_panel_view(window, cx);
        let Some(Ok(explorer)) = explorer.map(|view| view.downcast::<Explorer>()) else {
            return;
        };
        if let Some(project) = &self.project {
            explorer.update(cx, |explorer, cx| {
                explorer.start_rename(project, window, cx)
            });
        }
        cx.notify();
    }

    /// Reveal Active File in Explorer: shows the Explorer with the file of the active tab
    /// selected and in view, the folders above it read and expanded. Nothing happens if the
    /// tab shows no file, if the file is not in the open folder, or if `files.exclude` hides
    /// it and excluded files are not shown.
    pub(crate) fn reveal_active_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(active) = self.area.pane.read(cx).active_id() else {
            return;
        };
        let of_tab = |file: &&crate::file_tab::OpenFile| file.views.contains(&active);
        let Some(path) = self
            .open_files
            .iter()
            .find(of_tab)
            .map(|file| file.path.clone())
        else {
            return;
        };
        let Some(project) = &self.project else {
            return;
        };
        // As the folder spells it, if the tab was opened by another name for the same file.
        let path = self.path_in_project(&path).unwrap_or(&path).to_path_buf();
        let folders = project.folders().iter().map(|id| project.entry(*id).path());
        let hidden = xm_project::Excludes::in_folders(folders, &self.file_excludes(cx));
        if !self.show_excluded_files && hidden.excludes(&path, false) {
            return;
        }
        // Reads the folders on the way: with files that take long, it is shown when they
        // have answered, in the window once it is free.
        let window = window.window_handle();
        self.when_entry(&path, cx, move |_, entry, cx| {
            let this = cx.entity();
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, cx| {
                    this.update(cx, |this, cx| this.reveal_entry(entry, window, cx));
                });
            });
        });
    }

    /// Shows the Explorer with `entry` selected, and the directories it is in open.
    fn reveal_entry(&mut self, entry: EntryId, window: &mut Window, cx: &mut Context<Self>) {
        self.active_panel = Some(Explorer::ID.into());
        self.side_dock.show();
        let explorer = self.active_panel_view(window, cx);
        let Some(Ok(explorer)) = explorer.map(|view| view.downcast::<Explorer>()) else {
            return;
        };
        if let Some(project) = &self.project {
            explorer.update(cx, |explorer, cx| {
                explorer.reveal(entry, project, window, cx)
            });
        }
        cx.notify();
    }

    /// Whether the tree is being read again after a change, and may have more soon.
    pub(crate) fn tree_is_refreshing(&self) -> bool {
        self.tree_refresh.running
    }

    /// Renames the entry `id` to `name`, in the same directory, with what refers to it: see
    /// `file_moves.rs`. Open files at that path, or inside it for a directory, go on at the
    /// new path.
    pub(crate) fn rename_entry(
        &mut self,
        id: EntryId,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> io::Result<Moved> {
        if let Some(why) = self.not_connected() {
            return Err(io::Error::other(why));
        }
        let Some(project) = &self.project else {
            return Ok(Moved::Done(None));
        };
        let entry = project.entry(id);
        let Some(parent) = entry.parent() else {
            return Ok(Moved::Done(None));
        };
        let (from, directory) = (entry.path().to_path_buf(), entry.is_directory());
        let to = project.entry(parent).path().join(name);
        if self.has_other_named(parent, name, id) {
            let message = format!("A file or folder named '{name}' already exists here.");
            return Err(io::Error::new(io::ErrorKind::AlreadyExists, message));
        }
        self.move_path(from, to, directory, window, cx)
    }

    /// Moves the entry `id` into the directory `into`, with what refers to it; its open tabs
    /// follow. Nothing moves if `into` is where it already is. A directory cannot go into
    /// itself or one inside it, and nothing is moved over an entry of the same name.
    pub(crate) fn move_entry(
        &mut self,
        id: EntryId,
        into: EntryId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> io::Result<Moved> {
        if let Some(why) = self.not_connected() {
            return Err(io::Error::other(why));
        }
        let Some(project) = &self.project else {
            return Ok(Moved::Done(None));
        };
        let entry = project.entry(id);
        if entry.parent().is_none_or(|parent| parent == into) {
            return Ok(Moved::Done(None));
        }
        let name = entry.name().to_string();
        let (from, directory) = (entry.path().to_path_buf(), entry.is_directory());
        let target = project.entry(into);
        if target.path().starts_with(&from) {
            let message = format!("Cannot move '{name}' into itself.");
            return Err(io::Error::new(io::ErrorKind::InvalidInput, message));
        }
        let to = target.path().join(&name);
        if self.has_other_named(into, &name, id) {
            let message = format!(
                "A file or folder named '{name}' already exists in '{}'.",
                target.name()
            );
            return Err(io::Error::new(io::ErrorKind::AlreadyExists, message));
        }
        self.move_path(from, to, directory, window, cx)
    }

    /// Whether the directory `parent` is known to have an entry called `name` that is not
    /// `id`. A directory that was not read says nothing: the files refuse then, as they do
    /// for what appeared since.
    fn has_other_named(&self, parent: EntryId, name: &str, id: EntryId) -> bool {
        let Some(project) = &self.project else {
            return false;
        };
        let named = |other: &EntryId| *other != id && project.entry(*other).name() == name;
        project.children(parent).iter().any(named)
    }

    /// Creates the file or directory `name` in the directory `parent` and, for a file, opens
    /// it in a tab. Answers with the new entry, once the project has it, or with why it
    /// could not be made: something of that name may have appeared since it was checked.
    /// `None` if the workspace is gone before.
    pub(crate) fn create_entry(
        &mut self,
        parent: EntryId,
        name: &str,
        directory: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<Option<io::Result<Option<EntryId>>>> {
        if let Some(why) = self.not_connected() {
            return Task::ready(Some(Err(io::Error::other(why))));
        }
        let Some(project) = &self.project else {
            return Task::ready(None);
        };
        let folder = project.entry(parent).path().to_path_buf();
        let (path, name) = (folder.join(name), name.to_owned());
        let files = self.files();
        let (new, inside) = (path.clone(), folder.clone());
        let request = Box::pin(async move {
            files.create(&new, directory).await?;
            // The directory as it is now, for the tree to have the new entry.
            Ok(files.folder(&inside).await)
        });
        let made = move |this: &mut Self,
                         made: io::Result<_>,
                         window: &mut Window,
                         cx: &mut Context<Self>| {
            let listed = made?;
            let listed = this
                .project
                .as_mut()
                .map(|it| it.listed(parent, &folder, listed));
            if listed == Some(true) {
                this.watch_loaded_directories();
                this.note_shown_folders(&[folder], cx);
            }
            let created = this.project.as_ref().and_then(|project| {
                let named = |id: &&EntryId| project.entry(**id).name() == name;
                project.children(parent).iter().find(named).copied()
            });
            if !directory {
                this.open_file(&path, window, cx);
            }
            cx.notify();
            Ok(created)
        };
        self.after_files(request, window, cx, made)
    }

    /// Keeps the watch on the directories of the project that were read and on those of the
    /// open files, and no others.
    pub(crate) fn watch_loaded_directories(&mut self) {
        if let (Some(project), Some(watch)) = (&self.project, &mut self.project_watch) {
            let of_files = self.open_files.iter().filter_map(|file| file.path.parent());
            let directories = project.loaded_directories().into_iter().chain(of_files);
            watch.watcher.set_directories(directories);
        }
    }

    /// Starts watching the project's folder: from now on, what other programs do in the
    /// directories that were read shows within a moment. Without a watcher (the system
    /// refused one) the tree is still refreshed when the window is activated.
    fn start_project_watch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.project_watch = None;
        let watcher = match FolderWatcher::new() {
            Ok(watcher) => watcher,
            Err(error) => {
                eprintln!("xmide: cannot watch the folder for changes: {error}");
                return;
            }
        };
        // The system reports changes on a thread of its own, which cannot touch the
        // workspace. It leaves a note, and this task comes by to read it.
        let task = cx.spawn_in(window, async move |workspace, cx| {
            loop {
                cx.background_executor().timer(WATCH_INTERVAL).await;
                let alive = workspace.update_in(cx, |workspace, window, cx| {
                    let changed = |watch: &ProjectWatch| watch.watcher.take_changed();
                    if workspace.project_watch.as_ref().is_some_and(changed) {
                        workspace.refresh_project(cx);
                        workspace.check_open_files(window, cx);
                    }
                    if xm_project::take_watch_limit() {
                        tell_watch_limit(cx);
                    }
                    workspace.refresh_file_finder(cx);
                    workspace.refresh_project_roots(cx);
                    workspace.refresh_repositories(cx);
                    workspace.sync_changed_lines(cx);
                    workspace.sync_documents_of_pages(cx);
                    workspace.sync_test_roots(cx);
                    workspace.sync_run_roots(cx);
                    workspace.sync_test_markers(cx);
                    workspace.refresh_language_servers(cx);
                    workspace.sync_documents(cx);
                    workspace.tell_changed_files(cx);
                    workspace.ask_checks_again(cx);
                    let index = workspace.file_index.as_ref();
                    if index.is_some_and(|it| it.take_unheard()) {
                        workspace.note_any_file(cx);
                    }
                    workspace.tell_repositories(cx);
                    workspace.sync_decorators(cx);
                });
                if alive.is_err() {
                    return;
                }
            }
        });
        self.project_watch = Some(ProjectWatch {
            watcher,
            _task: task,
        });
        self.watch_loaded_directories();
    }

    /// The name of the open folder, as shown in the title bar.
    pub fn project_name(&self) -> Option<&str> {
        let project = self.project.as_ref()?;
        Some(project.entry(project.root()).name())
    }

    /// Makes `path` the project. It replaces the one that was open; the tabs stay, and the
    /// files that were open in this folder the last time are opened again (`session.rs`).
    /// Its agents end without a question, which is for [`Self::open_in_place`].
    ///
    /// Fails, and changes nothing, if the path is not a directory that can be opened.
    #[allow(
        clippy::disallowed_methods,
        reason = "Open Folder opens a folder of this machine; one of another goes through open_remote_folder"
    )]
    pub fn open_folder(
        &mut self,
        path: impl AsRef<Path>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> io::Result<()> {
        // Of this machine: a window that works on another does not mix the two.
        if let Some(machine) = &self.machine {
            let message = format!("this window works on {machine}");
            return Err(io::Error::other(message));
        }
        let path = fs::canonicalize(path)?;
        if !path.is_dir() {
            let message = format!("{} is not a directory", path.display());
            return Err(io::Error::new(io::ErrorKind::NotADirectory, message));
        }
        let project = Worktree::new(path);
        self.open_project_settings(project.entry(project.root()).path(), window, cx);
        // Listing every file starts now, in the background, so Go to File has them.
        let root = project.entry(project.root()).path();
        let excludes = self.file_excludes(cx);
        self.file_index = Some(FileIndex::with_excludes(root, false, excludes));
        self.project = Some(project);
        self.tree_refresh = TreeRefresh::default();
        self.wanted_folders.clear();
        self.wanted_entries.clear();
        // The top level is always shown; deeper directories are read when expanded.
        if let Some(root) = self.project.as_ref().map(Worktree::root) {
            self.load_project_directory(root, cx);
        }
        if std::mem::take(&mut self.docks_await_folder) {
            self.show_docks_of_folder(cx);
        }
        self.end_work_of_folder(cx);
        self.start_project_watch(window, cx);
        // The title the system knows the window by: the Window menu, Mission Control.
        window.set_window_title(self.project_name().unwrap_or_default());
        self.restore_session(window, cx);
        self.remember_recent_folder(cx);
        cx.notify();
        Ok(())
    }

    /// The other machine the window's folder is on, as the user names it. `None` for a
    /// folder of this machine, and for no folder.
    pub fn machine(&self) -> Option<&str> {
        self.machine.as_ref().map(|machine| machine.as_ref())
    }

    /// Why `what` is not done in this window, if its folder is on another machine: it would
    /// be done on this one, with paths that are not of it. `None` in a window of this
    /// machine.
    pub(crate) fn not_here(&self, what: &str) -> Option<String> {
        let machine = self.machine.as_ref()?;
        if let Some(only_files) = self.only_files(what) {
            return Some(only_files);
        }
        Some(format!(
            "{what} is not available yet for a folder on {machine}: it would run on this machine."
        ))
    }

    /// Tells the user why `what` is not done in this window, if its folder is on another
    /// machine. Whether it did.
    pub(crate) fn tell_not_here(&self, what: &str, cx: &mut gpui::App) -> bool {
        let Some(why) = self.not_here(what) else {
            return false;
        };
        let level = crate::NotificationLevel::Info;
        crate::notify(crate::Notification::new(level, "Remote Folder", why), cx);
        true
    }

    /// Makes the folder at `path` of another machine the project: `files` are that
    /// machine's, and become the window's, and `machine` is how the user names it, which
    /// the window shows. Only in a window with no folder and no file open: a window has one
    /// machine (decision-54).
    ///
    /// Nothing of this machine is started for it: no list of all its files, no watcher, no
    /// settings of the project. What comes back is whether it was opened, once the files have answered;
    /// nothing if the window is closed before.
    pub fn open_remote_folder(
        &mut self,
        files: std::sync::Arc<dyn xm_project::Files>,
        machine: impl Into<gpui::SharedString>,
        path: impl AsRef<Path>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<Option<io::Result<()>>> {
        let taken = || io::Error::other("the window has a folder or a file open already");
        if self.project.is_some() || !self.open_files.is_empty() {
            return Task::ready(Some(Err(taken())));
        }
        let machine = machine.into();
        // They are the window's only once the folder is: until then it is still of this
        // machine, for anything else that is opened meanwhile.
        let folder = cx.background_spawn(files.folder(path.as_ref()));
        cx.spawn_in(window, async move |this, cx| {
            let folder = folder.await;
            let opened = this.update_in(cx, |this, window, cx| {
                let folder = folder?;
                if this.project.is_some() || !this.open_files.is_empty() {
                    return Err(taken());
                }
                let real_path = folder.real_path.clone();
                let mut project = Worktree::new(real_path.clone());
                // The top level is what was just read.
                let root = project.root();
                project.start_loading(root);
                project.listed(root, &real_path, Ok(folder));
                this.files = files;
                this.forget_real_paths();
                this.machine = Some(machine);
                this.project = Some(project);
                this.file_index = None;
                this.project_watch = None;
                this.tree_refresh = TreeRefresh::default();
                this.wanted_folders.clear();
                this.wanted_entries.clear();
                if std::mem::take(&mut this.docks_await_folder) {
                    this.show_docks_of_folder(cx);
                }
                this.end_work_of_folder(cx);
                this.tell_reach(cx);
                this.look_at_remote_changes(window, cx);
                this.keep_remote_work(window, cx);
                this.list_remote_files(cx);
                this.restore_remote_session(window, cx);
                this.remember_recent_folder(cx);
                window.set_window_title(&this.window_title());
                cx.notify();
                Ok(())
            });
            opened.ok()
        })
    }

    /// The title the system knows the window by: the folder, and the machine if it is on
    /// another.
    pub(crate) fn window_title(&self) -> String {
        let name = self.project_name().unwrap_or_default();
        match &self.machine {
            Some(machine) => format!("{name} \u{2014} {machine}"),
            None => name.to_owned(),
        }
    }

    /// The folder that was open is left, for another or for none: what ran in it ends.
    fn end_work_of_folder(&mut self, cx: &mut Context<Self>) {
        self.forget_project_roots(cx);
        self.forget_repositories(cx);
        self.forget_test_roots(cx);
        self.forget_run_roots(cx);
        self.stop_runs(cx);
        self.stop_language_servers(cx);
        self.stop_debug_sessions(cx);
        self.leave_agent_chats(cx);
        self.run_file_problem = None;
        self.underline_diagnostics(cx);
    }

    /// The window has no folder any more, once its session is written down. The tabs stay.
    pub(crate) fn leave_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.save_session(cx);
        // If it was still coming back, what is written down of it stays as it is.
        self.remote_session = None;
        self.restoring_session = false;
        self.project = None;
        // The window is of this machine again: whoever calls this closes its tabs.
        if self.machine.take().is_some() {
            self.files = std::sync::Arc::new(xm_project::LocalFiles);
            self.forget_real_paths();
        }
        self.remote_connection = None;
        self.remote_watch = None;
        self.remote_look = None;
        self.wanted_entries.clear();
        self.remote_work = None;
        self.remote_reach = None;
        self.remote_retry = None;
        self.remote_state = Default::default();
        self.project_watch = None;
        self.file_index = None;
        self.close_project_settings(window, cx);
        self.end_work_of_folder(cx);
        self.session = Session::default();
        self.saved_views.clear();
        self.wanted_bottom_panel = None;
        self.breakpoints = Breakpoints::default();
        self.debug_choices.clear();
        self.chosen_run = None;
        self.source_control_layout = Default::default();
        // As in a new window: they show with the next folder.
        self.docks().into_iter().for_each(Dock::hide);
        self.docks_await_folder = true;
        window.set_window_title(NO_FOLDER_TITLE);
        cx.notify();
    }

    /// Reads the project's folder again, so that what other programs created, renamed or
    /// deleted shows. Only the directories read so far are read; see
    /// [`Worktree::to_refresh`]. They are all asked for at once, and the tree goes on showing
    /// what it had until the answers come. Called when the folder's watcher reports a
    /// change, when the user comes back to the window, and by the Refresh Explorer action.
    pub fn refresh_project(&mut self, cx: &mut Context<Self>) {
        let Some(project) = &self.project else {
            return;
        };
        // Nothing is asked of a machine that is not connected: the tree stays as it was.
        if self.not_connected().is_some() {
            return;
        }
        if self.tree_refresh.running {
            // Two at a time could be answered out of order, the older one last.
            self.tree_refresh.again = true;
            return;
        }
        let root = project.entry(project.root()).path().to_path_buf();
        let files = self.files();
        let folders = project.to_refresh().into_iter().map(move |(id, path)| {
            let folder = files.folder(&path);
            async move { (id, path, folder.await) }
        });
        self.tree_refresh.running = true;
        let request = Box::pin(futures::future::join_all(folders));
        self.when_files(request, cx, move |this, answers, cx| {
            let Some(project) = this.project.as_mut() else {
                return;
            };
            if project.entry(project.root()).path() != root {
                // Another folder was opened meanwhile.
                return;
            }
            let again = std::mem::take(&mut this.tree_refresh).again;
            let elsewhere = this.machine.is_some();
            let mut changed = false;
            // Those that something came to, or left.
            let mut others = Vec::new();
            for (id, path, answer) in answers {
                // A connection that went while it was asked, before that is known: what
                // the tree had of the other machine is more use than why it has no more.
                let had = matches!(project.entry(id).listing(), xm_project::Listing::Loaded(_));
                if elsewhere && had && answer.is_err() {
                    continue;
                }
                if project.listed(id, &path, answer) {
                    changed = true;
                    others.push(path);
                }
            }
            if changed {
                this.note_shown_folders(&others, cx);
                // Directories that are gone need no watching; ones that came back do again.
                this.watch_loaded_directories();
                this.index_folders();
                // The Explorer draws again when the workspace says it changed.
                cx.notify();
                // On another machine nothing watches the folder: what came or went is
                // in a new list of its files, for Go to File and the language servers.
                if elsewhere {
                    this.list_remote_files(cx);
                }
            }
            if again {
                this.refresh_project(cx);
            }
            this.give_wanted_entries(cx);
        });
    }

    /// Lets the user choose one or several files with the system's dialog, then opens them.
    /// Nothing happens if they cancel.
    pub fn prompt_for_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let answer = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: None,
        });
        cx.spawn_in(window, async move |workspace, cx| {
            let Ok(Ok(Some(paths))) = answer.await else {
                return;
            };
            workspace
                .update_in(cx, |workspace, window, cx| {
                    // What the system's dialog chooses is of this machine.
                    if !workspace.opens_elsewhere(&paths, cx) {
                        workspace.open_files(&paths, window, cx);
                    }
                })
                .ok();
        })
        .detach();
    }

    /// Opens each file in a tab, in that order: the last one is in front.
    pub fn open_files(&mut self, paths: &[PathBuf], window: &mut Window, cx: &mut Context<Self>) {
        for path in paths {
            self.open_file(path, window, cx);
        }
    }

    /// Lets the user choose a folder with the system's dialog, then opens it. Nothing
    /// happens if they cancel.
    pub fn prompt_for_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The dialog is the system's and answers later, so this returns at once and the
        // rest runs when the answer arrives.
        self.choose_folder(window, cx, Self::open_chosen_folder);
    }

    pub(crate) fn open_chosen_folder(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_in_place(&path.clone(), window, cx, move |workspace, window, cx| {
            if let Err(error) = workspace.open_folder(&path, window, cx) {
                // There is no place in the window for messages yet.
                eprintln!("xmide: cannot open {}: {error}", path.display());
            }
        });
    }

    /// Asks for a folder of this machine with the system's dialog, and does `then` with it.
    pub(crate) fn choose_folder(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, PathBuf, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let answer = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: None,
        });
        cx.spawn_in(window, async move |workspace, cx| {
            let Ok(Ok(Some(paths))) = answer.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            workspace
                .update_in(cx, |workspace, window, cx| {
                    if !workspace.opens_elsewhere(std::slice::from_ref(&path), cx) {
                        then(workspace, path, window, cx);
                    }
                })
                .ok();
        })
        .detach();
    }
}
