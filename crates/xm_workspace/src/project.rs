//! The workspace's project: the folder the user opened, if any.

use std::io;
use std::path::Path;

use gpui::{Context, PathPromptOptions, Window};
use xm_project::Worktree;

use crate::Workspace;

impl Workspace {
    /// The folder that is open. `None` until the user opens one.
    pub fn project(&self) -> Option<&Worktree> {
        self.project.as_ref()
    }

    /// The open folder, to read more of it from disk.
    pub fn project_mut(&mut self) -> Option<&mut Worktree> {
        self.project.as_mut()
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
        self.project = Some(project);
        // The title the system knows the window by: the Window menu, Mission Control.
        window.set_window_title(self.project_name().unwrap_or_default());
        cx.notify();
        Ok(())
    }

    /// Reads the project's folder again, so that what other programs created, renamed or
    /// deleted shows. Only the directories read so far are read; see
    /// [`Worktree::refresh`]. Called when the user comes back to the window, and by the
    /// Refresh Explorer action.
    pub fn refresh_project(&mut self, cx: &mut Context<Self>) {
        if self.project.as_mut().is_some_and(Worktree::refresh) {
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
