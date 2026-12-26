//! Delete in the Explorer: the selected file or directory goes to the system's Trash, after
//! the user says yes.
//!
//! Tabs of the files that went (the file, or those inside the directory) close, unless they
//! have unsaved edits: those stay, marked as deleted, and saving puts the file back.

use std::path::{Path, PathBuf};

use gpui::{Context, EntityId, PromptLevel, Window};
use xm_project::{Delete, FileStamp};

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
        if let Some(why) = self.not_connected() {
            return crate::remote_open::tell(crate::NotificationLevel::Error, why, cx);
        }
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
        // Where there is no Trash, as on another machine, the user hears that before.
        let (message, detail, buttons) = match (self.files.has_trash(), entry.is_directory()) {
            (true, true) => (
                format!("Move '{}' to the Trash?", entry.name()),
                "The folder and everything in it can be put back from the Trash.",
                ["Move to Trash", "Cancel"],
            ),
            (true, false) => (
                format!("Move '{}' to the Trash?", entry.name()),
                "It can be put back from the Trash.",
                ["Move to Trash", "Cancel"],
            ),
            (false, true) => (
                format!("Delete '{}' permanently?", entry.name()),
                "There is no Trash here: the folder and everything in it cannot be put back.",
                ["Delete", "Cancel"],
            ),
            (false, false) => (
                format!("Delete '{}' permanently?", entry.name()),
                "There is no Trash here: it cannot be put back.",
                ["Delete", "Cancel"],
            ),
        };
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

    /// Moves `path` to the Trash, or deletes it where there is none, and then deals with
    /// the tabs of what went. If it cannot be done, the user is told why.
    pub(crate) fn delete_path(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        // In this crate's tests nothing goes to the Trash: they must not fill the user's.
        let how = match self.files.has_trash() && !cfg!(test) {
            true => Delete::ToTrash,
            false => Delete::ForGood,
        };
        let (request, path) = (self.files.delete(path, how), path.to_path_buf());
        let deleted = move |this: &mut Self,
                            deleted: std::io::Result<()>,
                            window: &mut Window,
                            cx: &mut Context<Self>| {
            if let Err(error) = deleted {
                let name = path
                    .file_name()
                    .unwrap_or(path.as_os_str())
                    .to_string_lossy();
                let message = match how {
                    Delete::ToTrash => format!("Could not move '{name}' to the Trash"),
                    Delete::ForGood => format!("Could not delete '{name}'"),
                };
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
            this.refresh_project(cx);
            this.close_deleted(&path, window, cx);
        };
        self.after_files(request, window, cx, deleted).detach();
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
                    (file.disk, file.differs) = (None, None);
                    file.waiting.clear();
                }
                self.mark_deleted(&views, true, cx);
            } else {
                self.open_files.retain(|file| file.path != file_path);
                for view in views {
                    self.close_view(view, window, cx);
                }
            }
        }
        cx.notify();
    }

    /// Marks the tabs with these views as those of a deleted file, or not any more.
    pub(crate) fn mark_deleted(&self, views: &[EntityId], deleted: bool, cx: &mut Context<Self>) {
        for view in views {
            let Some(pane) = self.pane_of(*view, cx) else {
                continue;
            };
            let is_marked = |pane: &crate::Pane| Some(pane.is_tab_deleted(pane.index_of(*view)?));
            if is_marked(pane.read(cx)) != Some(deleted) {
                pane.update(cx, |pane, cx| {
                    pane.set_deleted(*view, deleted);
                    cx.notify();
                });
            }
        }
    }

    /// What was deleted at `path` is there again: tabs that were marked are not any more.
    pub(crate) fn unmark_deleted(&mut self, path: &Path, cx: &mut Context<Self>) {
        let marked = self.open_files.iter().filter(|file| file.disk.is_none());
        let marked: Vec<PathBuf> = marked.map(|file| file.path.clone()).collect();
        if marked.is_empty() {
            return;
        }
        // A tab may spell its path another way, through a symbolic link: the files say
        // where each really is, and how those that are back look.
        let (files, path) = (self.files(), path.to_path_buf());
        let asked = Box::pin(async move {
            let Ok(real) = files.real_path(&path).await else {
                return Vec::new();
            };
            let mut back = Vec::new();
            for file in marked {
                if files
                    .real_path(&file)
                    .await
                    .is_ok_and(|it| it.starts_with(&real))
                {
                    let stamp = files.stamp(&file).await;
                    back.push((file, stamp));
                }
            }
            back
        });
        self.when_files(asked, cx, |this, back, cx| this.unmark_files(back, cx));
    }

    /// The tabs of the files in `back`, each with how it looks now, are not marked as
    /// deleted any more.
    fn unmark_files(&mut self, back: Vec<(PathBuf, Option<FileStamp>)>, cx: &mut Context<Self>) {
        for index in 0..self.open_files.len() {
            let file = &mut self.open_files[index];
            let is_back = back.iter().find(|(path, _)| *path == file.path);
            let Some((_, stamp)) = is_back.filter(|_| file.disk.is_none()) else {
                continue;
            };
            file.disk = *stamp;
            let views = file.views.clone();
            self.mark_deleted(&views, false, cx);
        }
    }
}
