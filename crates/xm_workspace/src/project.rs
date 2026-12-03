//! The workspace's project: the folder the user opened, if any.

use std::io;
use std::path::Path;
use std::time::Duration;

use gpui::{Context, PathPromptOptions, Task, Window};
use xm_project::{EntryId, FileIndex, FolderWatcher, Worktree};

use crate::Workspace;

/// How often the workspace looks whether the project's folder changed. Changes that come
/// together (a build writing a hundred files) are then one refresh, not a hundred.
pub(crate) const WATCH_INTERVAL: Duration = Duration::from_millis(300);

/// The system's watch on the project's folder, and the task that acts on what it reports.
/// Dropping it ends both.
pub(crate) struct ProjectWatch {
    watcher: FolderWatcher,
    _task: Task<()>,
}

impl Workspace {
    /// The folder that is open. `None` until the user opens one.
    pub fn project(&self) -> Option<&Worktree> {
        self.project.as_ref()
    }

    /// Reads a directory of the project from disk, if that was not done yet, and watches it
    /// for changes from then on. For the file tree, when a directory is expanded.
    pub fn load_project_directory(&mut self, id: EntryId) {
        if let Some(project) = self.project.as_mut() {
            project.load(id);
        }
        self.watch_loaded_directories();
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
                    workspace.refresh_file_finder(cx);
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

    /// Makes `path` the project. It replaces the one that was open; the tabs stay.
    ///
    /// Fails, and changes nothing, if the path is not a directory that can be opened.
    pub fn open_folder(
        &mut self,
        path: impl AsRef<Path>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> io::Result<()> {
        let mut project = Worktree::open(path)?;
        // The top level is always shown; deeper directories are read when expanded.
        project.load(project.root());
        // Listing every file starts now, in the background, so Go to File has them.
        self.file_index = Some(FileIndex::new(project.entry(project.root()).path(), false));
        self.project = Some(project);
        self.start_project_watch(window, cx);
        // The title the system knows the window by: the Window menu, Mission Control.
        window.set_window_title(self.project_name().unwrap_or_default());
        cx.notify();
        Ok(())
    }

    /// Reads the project's folder again, so that what other programs created, renamed or
    /// deleted shows. Only the directories read so far are read; see
    /// [`Worktree::refresh`]. Called when the folder's watcher reports a change, when the
    /// user comes back to the window, and by the Refresh Explorer action.
    pub fn refresh_project(&mut self, cx: &mut Context<Self>) {
        if self.project.as_mut().is_some_and(Worktree::refresh) {
            // Directories that are gone need no watching; ones that came back do again.
            self.watch_loaded_directories();
            // The Explorer draws again when the workspace says it changed.
            cx.notify();
        }
    }

    /// Lets the user choose a folder with the system's dialog, then opens it. Nothing
    /// happens if they cancel.
    pub fn prompt_for_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The dialog is the system's and answers later, so this returns at once and the
        // rest runs when the answer arrives.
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
                    if let Err(error) = workspace.open_folder(&path, window, cx) {
                        // There is no place in the window for messages yet.
                        eprintln!("xmide: cannot open {}: {error}", path.display());
                    }
                })
                .ok();
        })
        .detach();
    }
}
