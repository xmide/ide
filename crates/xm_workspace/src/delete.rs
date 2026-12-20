//! Delete in the Explorer: the selected file or directory goes to the system's Trash, after
//! the user says yes.
//!
//! Tabs of the files that went (the file, or those inside the directory) close, unless they
//! have unsaved edits: those stay, marked as deleted, and saving puts the file back.

use std::fs;
use std::path::{Path, PathBuf};

use gpui::{Context, EntityId, PromptLevel, Window};
use xm_project::file_stamp;

use crate::{Explorer, Workspace};

/// Moves `path` to the Trash. In this crate's tests, deletes it instead: the tests must not
/// fill the user's Trash.
#[cfg(not(test))]
pub(crate) fn trash(path: &Path) -> std::io::Result<()> {
    xm_project::move_to_trash(path)
}
#[cfg(test)]
pub(crate) fn trash(path: &Path) -> std::io::Result<()> {
    match path.is_dir() {
        true => std::fs::remove_dir_all(path),
        false => std::fs::remove_file(path),
    }
}

impl Workspace {
    /// Delete: asks whether to move the entry selected in the Explorer to the Trash, and
    /// does if the user says so. Nothing happens without a selection.
    pub(crate) fn start_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let explorer = self.panel_view(Explorer::ID).cloned();
        let explorer = explorer.and_then(|view| view.downcast::<Explorer>().ok());
        let (Some(project), Some(explorer)) = (&self.project, explorer) else {
            return;
        };
        explorer.update(cx, |explorer, _| explorer.read_rows(project));
        let Some(id) = explorer.read(cx).selected_entry() else {
            return;
        };
        let entry = project.entry(id);
        if entry.parent().is_none() {
            return;
        }
        let path = entry.path().to_path_buf();
        let message = format!("Move '{}' to the Trash?", entry.name());
        let detail = match entry.is_directory() {
            true => "The folder and everything in it can be put back from the Trash.",
            false => "It can be put back from the Trash.",
        };
        let buttons = ["Move to Trash", "Cancel"];
        let answer = window.prompt(PromptLevel::Warning, &message, Some(detail), &buttons, cx);
        cx.spawn_in(window, async move |workspace, cx| {
            // The index of the button, in the order given above.
            let confirmed = answer.await == Ok(0);
            workspace
                .update_in(cx, |workspace, window, cx| {
                    if confirmed {
                        workspace.delete_path(&path, window, cx);
                    }
                    // The keys go on from the tree, whatever the answer.
                    explorer.read(cx).focus_tree(window);
                })
                .ok();
        })
        .detach();
    }

    /// Moves `path` to the Trash and deals with the tabs of what went. If it cannot be moved,
    /// the user is told why.
    pub(crate) fn delete_path(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(error) = trash(path) {
            let name = path
                .file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy();
            let message = format!("Could not move '{name}' to the Trash");
            // Nothing depends on the answer: the alert only has to be seen.
            drop(window.prompt(
                PromptLevel::Critical,
                &message,
                Some(&error.to_string()),
                &["OK"],
                cx,
            ));
            return;
        }
        self.refresh_project(cx);
        self.close_deleted(path, window, cx);
    }

    /// `path` was deleted: the tabs of the files that went close, but for those with unsaved
    /// edits, which are marked.
    pub(crate) fn close_deleted(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.forget_closed_tabs(cx);
        let gone: Vec<(PathBuf, Vec<EntityId>)> = self
            .open_files
            .iter()
            .filter(|file| file.path.starts_with(path))
            .map(|file| (file.path.clone(), file.views.clone()))
            .collect();
        for (file_path, views) in gone {
            let edited = views.iter().any(|&view| {
                let document = self.view_document(view, cx);
                document.is_some_and(|document| document.read(cx).is_modified())
            });
            if edited {
                // No file on disk to compare with any more.
                if let Some(file) = self.open_files.iter_mut().find(|f| f.path == file_path) {
                    file.disk = None;
                }
                for view in views {
                    if let Some(pane) = self.pane_of(view, cx) {
                        pane.update(cx, |pane, cx| {
                            pane.set_deleted(view, true);
                            cx.notify();
                        });
                    }
                }
            } else {
                self.open_files.retain(|file| file.path != file_path);
                for view in views {
                    self.close_view(view, window, cx);
                }
            }
        }
        cx.notify();
    }

    /// What was deleted at `path` is there again: tabs that were marked are not any more.
    pub(crate) fn unmark_deleted(&mut self, path: &Path, cx: &mut Context<Self>) {
        // A tab may spell its path another way, through a symbolic link.
        let Ok(real) = fs::canonicalize(path) else {
            return;
        };
        for index in 0..self.open_files.len() {
            let file = &mut self.open_files[index];
            let is_back = || fs::canonicalize(&file.path).is_ok_and(|it| it.starts_with(&real));
            if file.disk.is_some() || !is_back() {
                continue;
            }
            file.disk = file_stamp(&file.path);
            for view in file.views.clone() {
                if let Some(pane) = self.pane_of(view, cx) {
                    pane.update(cx, |pane, cx| {
                        pane.set_deleted(view, false);
                        cx.notify();
                    });
                }
            }
        }
    }
}
