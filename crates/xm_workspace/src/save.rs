//! Saving: writing the editor of the active tab to its file.

use std::path::{Path, PathBuf};

use gpui::{AnyView, Context, Entity, EntityId, PromptLevel, Task, Window};
use xm_editor::{Document, Editor};
use xm_project::{LineEnding, file_stamp, write_text_file};

use crate::file_tab::{OpenFile, language_of, tab_title};
use crate::{EditorRequest, Workspace};

impl Workspace {
    /// Saves the text of the active tab. A tab that has no file yet (Untitled-1) first
    /// asks where to save, with the system's dialog. Does nothing if the active tab does
    /// not show a text.
    pub fn save_active_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(view) = self.pane.read(cx).active_view().map(AnyView::entity_id) {
            self.save_view(view, window, cx).detach();
        }
    }

    /// Saves what the tab showing `view` shows: a text editor as [`Self::save_editor`]
    /// does, the document of a text-backed custom editor to its file; a custom editor that
    /// keeps the file's data is asked to save it. The answer is whether nothing is left
    /// unsaved there: also `true` for a tab that has nothing to save.
    pub(crate) fn save_view(
        &mut self,
        view: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<bool> {
        if let Some(editor) = self.editor_of(view, cx) {
            return self.save_editor(&editor, window, cx);
        }
        if self.editor_data.contains_key(&view) {
            let saving = self.request_of_editor(view, EditorRequest::Save, cx);
            return cx.spawn_in(window, async move |workspace, cx| {
                let Err(error) = saving.await else {
                    return true;
                };
                let _ = workspace.update_in(cx, |workspace, window, cx| {
                    let pane = workspace.pane_of(view, cx);
                    let title = pane.and_then(|pane| {
                        let pane = pane.read(cx);
                        pane.title(pane.index_of(view)?).cloned()
                    });
                    let message = format!("Could not save {}", title.unwrap_or_default());
                    // Nothing depends on the answer: the alert only has to be seen.
                    drop(window.prompt(PromptLevel::Critical, &message, Some(&error), &["OK"], cx));
                });
                false
            });
        }
        let of_view = |file: &&OpenFile| file.views.contains(&view);
        let Some(file) = self.open_files.iter().find(of_view) else {
            return Task::ready(true);
        };
        let Some(document) = file.document.clone() else {
            return Task::ready(true);
        };
        let (path, line_ending) = (file.path.clone(), file.line_ending.unwrap_or_default());
        Task::ready(self.write_document(&document, &path, line_ending, window, cx))
    }

    /// Saves an editor that is in a tab, asking where if it has no file yet. The answer,
    /// which may take as long as the user takes with the dialog, is whether the text is now
    /// on disk: `false` if the user cancelled or the file could not be written.
    pub(crate) fn save_editor(
        &mut self,
        editor: &Entity<Editor>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<bool> {
        let editor = editor.clone();
        let of_editor = |file: &&OpenFile| file.views.contains(&editor.entity_id());
        if let Some(file) = self.open_files.iter().find(of_editor) {
            let (path, line_ending) = (file.path.clone(), file.line_ending.unwrap_or_default());
            let document = editor.read(cx).document().clone();
            return Task::ready(self.write_document(&document, &path, line_ending, window, cx));
        }

        let title = self.pane_of(editor.entity_id(), cx).and_then(|pane| {
            let pane = pane.read(cx);
            let index = pane.index_of(editor.entity_id())?;
            Some(pane.title(index)?.to_string())
        });
        // The dialog is the system's and answers later; the rest runs when it does.
        let answer = cx.prompt_for_new_path(&self.default_save_folder(), title.as_deref());
        cx.spawn_in(window, async move |workspace, cx| {
            let Ok(Ok(Some(path))) = answer.await else {
                return false;
            };
            workspace
                .update_in(cx, |workspace, window, cx| {
                    let line_ending = LineEnding::default();
                    let document = editor.read(cx).document().clone();
                    if !workspace.write_document(&document, &path, line_ending, window, cx) {
                        return false;
                    }
                    // The tab now belongs to that file, and so do the other tabs showing
                    // the same text.
                    let view = editor.entity_id();
                    let editors = workspace.editors_of_document(&document, cx);
                    let views: Vec<_> = editors.iter().map(|editor| editor.entity_id()).collect();
                    workspace.open_files.retain(|file| file.path != path);
                    for &view in &views {
                        if let Some(pane) = workspace.pane_of(view, cx) {
                            pane.update(cx, |pane, cx| {
                                pane.set_title(view, tab_title(&path));
                                cx.notify();
                            });
                        }
                    }
                    workspace.open_files.push(OpenFile {
                        language: language_of(&path, cx),
                        syntax: None,
                        disk: file_stamp(&path),
                        path,
                        views,
                        line_ending: Some(line_ending),
                        custom_editor: None,
                        // Written as text here: it stays in this editor.
                        as_text: true,
                        document: None,
                    });
                    // The name it was given may be that of a language.
                    workspace.highlight_view(view, cx);
                    true
                })
                .unwrap_or(false)
        })
    }

    /// Writes a document's text to `path` and, if that worked, takes it as the saved text,
    /// which clears the marker of every tab showing that text. If it did not, tells the user
    /// why and leaves the document modified. Returns whether the file was written.
    fn write_document(
        &mut self,
        document: &Entity<Document>,
        path: &Path,
        line_ending: LineEnding,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let text = document.read(cx).buffer().text();
        match write_text_file(path, &text, line_ending) {
            Ok(()) => {
                document.update(cx, |document, cx| document.mark_saved(cx));
                self.sync_saved_document(path, cx);
                self.tests_may_have_changed();
                self.run_configurations_may_have_changed();
                // The file on disk is ours again: not a change made by someone else.
                if let Some(file) = self.open_files.iter_mut().find(|file| file.path == path) {
                    file.disk = file_stamp(path);
                    // Saving puts a deleted file back.
                    for view in file.views.clone() {
                        if let Some(pane) = self.pane_of(view, cx) {
                            pane.update(cx, |pane, cx| {
                                pane.set_deleted(view, false);
                                cx.notify();
                            });
                        }
                    }
                }
                true
            }
            Err(error) => {
                let message = format!("Could not save {}", tab_title(path));
                // Nothing depends on the answer: the alert only has to be seen.
                drop(window.prompt(
                    PromptLevel::Critical,
                    &message,
                    Some(&error.to_string()),
                    &["OK"],
                    cx,
                ));
                false
            }
        }
    }

    /// Where the save dialog starts: the project's folder, or the user's home without one.
    fn default_save_folder(&self) -> PathBuf {
        match self.project() {
            Some(project) => project.entry(project.root()).path().to_path_buf(),
            None => std::env::home_dir().unwrap_or_else(|| PathBuf::from(".")),
        }
    }
}
