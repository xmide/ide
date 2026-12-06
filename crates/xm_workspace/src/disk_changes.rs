//! Open files whose file was changed by another program.
//!
//! Every open file remembers how its file looked on disk when it was read or last saved (a
//! [`FileStamp`]). When the file no longer looks like that, someone else wrote it. If
//! nothing was changed here, the new text is taken, in every tab of the file. If there are
//! unsaved changes here, nothing is touched and the user is asked which of the two to keep.
//!
//! A file that is gone from disk keeps its tab and its text: saving puts it back.
//!
//! A custom editor that keeps the file's data is asked to read the file again, on the same
//! terms: at once without unsaved changes, after asking the user with them.

use std::path::{Path, PathBuf};

use gpui::{Context, Entity, EntityId, PromptLevel, Window};
use xm_editor::Document;
use xm_project::{file_stamp, read_text_file};

use crate::file_tab::tab_title;
use crate::{EditorRequest, Workspace};

impl Workspace {
    /// Looks at the file of every open tab and deals with those another program changed.
    /// Called when the user comes back to the window and when the watcher of the project's
    /// folder reports a change.
    pub(crate) fn check_open_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for index in 0..self.open_files.len() {
            let file = &self.open_files[index];
            let Some(stamp) = file_stamp(&file.path) else {
                continue;
            };
            if file.disk == Some(stamp) {
                continue;
            }
            let document = |view| self.view_document(view, cx);
            let document = file.views.iter().copied().find_map(document);
            let path = file.path.clone();
            let Some(document) = document else {
                // No text of ours: the tabs of editors that keep the data, if any.
                let keeps_data = |view: &&EntityId| self.editor_data.contains_key(view);
                let views: Vec<_> = file.views.iter().filter(keeps_data).copied().collect();
                if !views.is_empty() {
                    self.open_files[index].disk = Some(stamp);
                    self.reload_editors(path, views, window, cx);
                }
                continue;
            };
            // Whatever is decided about this version of the file, it is decided once.
            self.open_files[index].disk = Some(stamp);
            if document.read(cx).is_modified() {
                self.ask_about_changed_file(path, document, window, cx);
            } else {
                self.reload_file(&path, &document, cx);
            }
        }
    }

    /// Replaces the text of an open file with what is on disk now, in all its tabs. If the
    /// file cannot be read any more, the text stays.
    fn reload_file(&mut self, path: &Path, document: &Entity<Document>, cx: &mut Context<Self>) {
        let Ok(read) = read_text_file(path) else {
            return;
        };
        if let Some(file) = self.open_files.iter_mut().find(|file| file.path == path) {
            file.line_ending = Some(read.line_ending);
        }
        document.update(cx, |document, cx| document.reload(&read.text, cx));
    }

    /// The file of custom editors that keep its data changed on disk: they are asked to read
    /// it again, once the user agreed if any of them has unsaved changes.
    fn reload_editors(
        &mut self,
        path: PathBuf,
        views: Vec<EntityId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_modified = |view: &EntityId| self.editor_data[view].read(cx).is_modified();
        let answer = views
            .iter()
            .any(is_modified)
            .then(|| changed_file_prompt(&path, window, cx));
        cx.spawn(async move |workspace, cx| {
            if let Some(answer) = answer
                && answer.await != Some(1)
            {
                return;
            }
            let _ = workspace.update(cx, |workspace, cx| {
                for view in views {
                    workspace.ask_editor(view, EditorRequest::Reload, cx);
                }
            });
        })
        .detach();
    }

    /// The file changed on disk and has unsaved changes here: only the user knows which
    /// version they want.
    fn ask_about_changed_file(
        &mut self,
        path: PathBuf,
        document: Entity<Document>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let answer = changed_file_prompt(&path, window, cx);
        cx.spawn(async move |workspace, cx| {
            // The index of the button, in the order given above.
            if answer.await == Some(1) {
                workspace
                    .update(cx, |workspace, cx| {
                        workspace.reload_file(&path, &document, cx)
                    })
                    .ok();
            }
        })
        .detach();
    }
}

/// Asks the user which version of a file to keep: the answer is the index of the button.
fn changed_file_prompt(
    path: &Path,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> impl Future<Output = Option<usize>> + use<> {
    let answer = window.prompt(
        PromptLevel::Warning,
        &format!("{} was changed by another program", tab_title(path)),
        Some(
            "It has unsaved changes here, so it was not reloaded. \
             Saving will replace the version on disk.",
        ),
        &["Keep My Changes", "Reload from Disk"],
        cx,
    );
    async move { answer.await.ok() }
}
