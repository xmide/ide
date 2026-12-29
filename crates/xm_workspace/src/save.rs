//! Saving: writing the editor of the active tab to its file.

use std::path::{Path, PathBuf};

use gpui::{Context, Entity, EntityId, PromptLevel, Task, Window};
use xm_editor::{Document, Editor};
use xm_project::{FileFormat, FileStamp};

use crate::disk_changes::Differs;
use crate::file_tab::{OpenFile, tab_title};
use crate::files::{Known, Written, in_open_window};
use crate::{EditorRequest, Workspace};

/// Who saves a file.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SavedBy {
    /// The user, who is asked if another program changed it, and puts it back if it is gone.
    User,
    /// `auto_save.rs`.
    Itself,
}

impl Workspace {
    /// Saves the text of the active tab. A tab that has no file yet (Untitled-1) first
    /// asks where to save, with the system's dialog. Does nothing if the active tab does
    /// not show a text.
    pub fn save_active_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(view) = self.area.pane.read(cx).active_id() {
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
            // The form of a role shows first what will be written: not where nobody sees it, as when
            // all are saved. That of a connector says in itself why one cannot be saved.
            let is_form = self.role_tabs.iter().any(|it| it.entity_id() == view)
                || self.connector_tabs.iter().any(|it| it.entity_id() == view);
            if is_form && self.area.pane.read(cx).active_id() != Some(view) {
                self.show_tab(view, window, cx);
            }
            let saving = self.request_of_editor(view, EditorRequest::Save, cx);
            return cx.spawn_in(window, async move |workspace, cx| {
                let Err(error) = saving.await else {
                    return true;
                };
                if error.is_empty() {
                    // The view says it, or it was the user who went back.
                    return false;
                }
                in_open_window(&workspace, cx, |workspace, window, cx| {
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
        let (path, format) = (file.path.clone(), file.format.unwrap_or_default());
        self.save_document(&document, &path, format, window, cx)
    }

    /// Saves an editor that is in a tab, asking where if it has no file yet; one with a
    /// file is formatted first where the settings say so (`lsp_formatting.rs`). The answer,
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
            let (path, format) = (file.path.clone(), file.format.unwrap_or_default());
            let document = editor.read(cx).document().clone();
            let Some(formatting) = self.format_before_save(&editor, &path, cx) else {
                return self.save_document(&document, &path, format, window, cx);
            };
            return cx.spawn_in(window, async move |workspace, cx| {
                formatting.await;
                let saving = in_open_window(&workspace, cx, |workspace, window, cx| {
                    // Its file may have another name by now, or its tabs may be closed: the
                    // user said then what was to be saved.
                    workspace.forget_closed_tabs(cx);
                    let of_document = |file: &&OpenFile| {
                        let mut views = file.views.iter();
                        views.any(|it| workspace.view_document(*it, cx).as_ref() == Some(&document))
                    };
                    let file = workspace.open_files.iter().find(of_document)?;
                    let (path, format) = (file.path.clone(), file.format.unwrap_or_default());
                    Some(workspace.save_document(&document, &path, format, window, cx))
                });
                match saving.flatten() {
                    Some(saving) => saving.await,
                    None => false,
                }
            });
        }

        let document = editor.read(cx).document().clone();
        self.save_document_as(editor.entity_id(), document, window, cx)
    }

    /// Save As: asks where to save the text of the active tab, writes it there, and the tab
    /// goes on with that file. The file it had stays as it is on disk. Does nothing if the
    /// active tab does not show a text of ours: a custom editor that keeps the file's data
    /// saves it only where it was.
    pub fn save_active_tab_as(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let view = self.area.pane.read(cx).active_id();
        let document = view.and_then(|view| Some((view, self.view_document(view, cx)?)));
        if let Some((view, document)) = document {
            self.save_document_as(view, document, window, cx).detach();
        }
    }

    /// Save All: saves every tab with unsaved changes, those that have a file first. The
    /// untitled ones are asked about in turn; one whose dialog is cancelled stays as it is,
    /// and the rest are still saved.
    pub fn save_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut views = self.modified_views(cx);
        let has_file = |view: &EntityId| self.open_files.iter().any(|it| it.views.contains(view));
        views.sort_by_key(|view| !has_file(view));
        cx.spawn_in(window, async move |workspace, cx| {
            for view in views {
                let saving = in_open_window(&workspace, cx, |workspace, window, cx| {
                    // Another tab with the same text may have been saved by now.
                    let modified = workspace.modified_views(cx).contains(&view);
                    modified.then(|| workspace.save_view(view, window, cx))
                });
                match saving {
                    Some(Some(saving)) => drop(saving.await),
                    Some(None) => {}
                    None => return,
                }
            }
        })
        .detach();
    }

    /// Asks where to save `document`, shown in the tab of `view`, starting from the file it
    /// has, and saves it there. The answer is as in [`Self::save_editor`].
    fn save_document_as(
        &mut self,
        view: EntityId,
        document: Entity<Document>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<bool> {
        // The dialog chooses a path of this machine, which the window's files would then
        // write on the other.
        if self.tell_not_here("Save As", cx) {
            return Task::ready(false);
        }
        let file = self.open_files.iter().find(|it| it.views.contains(&view));
        let folder = file.and_then(|file| Some(file.path.parent()?.to_path_buf()));
        let folder = folder.unwrap_or_else(|| self.default_save_folder());
        let title = self.name_of_text(view, cx);
        // The dialog is the system's and answers later; the rest runs when it does.
        let answer = cx.prompt_for_new_path(&folder, title.as_deref());
        cx.spawn_in(window, async move |workspace, cx| {
            let Ok(Ok(Some(path))) = answer.await else {
                return false;
            };
            let moving = in_open_window(&workspace, cx, |workspace, window, cx| {
                workspace.move_document_to(view, &document, path, window, cx)
            });
            match moving {
                Some(moving) => moving.await,
                None => false,
            }
        })
    }

    /// Writes `document`, shown in the tab of `view`, to `path`, and every tab showing it
    /// goes on with that file. The answer is whether it was written: not over a file that
    /// has unsaved changes in another tab, which would be lost.
    fn move_document_to(
        &mut self,
        view: EntityId,
        document: &Entity<Document>,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<bool> {
        self.forget_closed_tabs(cx);
        let own = self
            .open_files
            .iter()
            .position(|it| it.views.contains(&view));
        let format = own.and_then(|own| self.open_files[own].format);
        let format = format.unwrap_or_default();
        let mut others = Vec::new();
        self.learn_real_path(&path, cx);
        let is_it = |it: &&OpenFile| self.same_file(&it.path, &path);
        if let Some(target) = self.open_files.iter().find(is_it) {
            if target.views.contains(&view) {
                let path = target.path.clone();
                return self.save_document(document, &path, format, window, cx);
            }
            others.clone_from(&target.views);
        }
        let modified = self.modified_views(cx);
        if others.iter().any(|other| modified.contains(other)) {
            let reason = "It is open in another tab, with changes that are not saved.";
            self.say_not_saved(&path, reason, window, cx);
            return Task::ready(false);
        }
        let written = self.write_document(document, &path, format, SavedBy::User, window, cx);
        let document = document.clone();
        cx.spawn_in(window, async move |workspace, cx| {
            let Some(disk) = written.await else {
                return false;
            };
            let moved = in_open_window(&workspace, cx, |workspace, window, cx| {
                workspace.go_on_with_file(view, &document, path, (format, disk), others, window, cx)
            });
            moved.is_some()
        })
    }

    /// `document`, shown in the tab of `view`, was written to `path`, where the file now
    /// looks like `disk`: every tab showing it goes on with that file. `others` are the
    /// tabs that showed what the file had before.
    #[allow(clippy::too_many_arguments)]
    fn go_on_with_file(
        &mut self,
        view: EntityId,
        document: &Entity<Document>,
        path: PathBuf,
        (format, disk): (FileFormat, Option<FileStamp>),
        others: Vec<EntityId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The tabs that showed what was there before.
        if !others.is_empty() {
            for other in others {
                self.close_view(other, window, cx);
            }
            self.forget_closed_tabs(cx);
            // Closing goes to the pane of what is closed: back to the one saved.
            if let Some(pane) = self.pane_of(view, cx) {
                self.activate_pane(&pane, cx);
                self.update_pane(window, cx, |pane| pane.activate_view(view));
            }
        }

        // The tab now belongs to that file, and so do the other tabs showing the same text.
        let own = self
            .open_files
            .iter()
            .position(|it| it.views.contains(&view));
        let file = match own.map(|own| self.open_files.remove(own)) {
            Some(file) => OpenFile {
                path: path.clone(),
                disk,
                differs: None,
                waiting: Vec::new(),
                as_text: file.custom_editor.is_none(),
                ..file
            },
            None => OpenFile {
                language: None,
                syntax: None,
                disk,
                differs: None,
                waiting: Vec::new(),
                path: path.clone(),
                views: {
                    let editors = self.editors_of_document(document, cx);
                    editors.iter().map(|editor| editor.entity_id()).collect()
                },
                format: Some(format),
                custom_editor: None,
                // Written as text here: it stays in this editor.
                as_text: true,
                conflicts: None,
                changes: Default::default(),
                document: None,
            },
        };
        // Closed while the dialog was open: it is written, and there is no tab to change.
        if file.views.is_empty() {
            return;
        }
        for &view in &file.views {
            self.name_tab_after(view, &path, cx);
            if let Some(editor_moved) = self.editor_moves.get(&view).cloned() {
                editor_moved(&path, cx);
            }
        }
        self.mark_deleted(&file.views, false, cx);
        self.add_text_file(file, cx);
        self.remember_recent_file(&path);
        self.sync_decorators(cx);
        self.save_session(cx);
    }

    /// [`Self::write_document`], answering only whether the file was written.
    pub(crate) fn save_document(
        &mut self,
        document: &Entity<Document>,
        path: &Path,
        format: FileFormat,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<bool> {
        let written = self.write_document(document, path, format, SavedBy::User, window, cx);
        cx.spawn(async move |_, _| written.await.is_some())
    }

    /// Writes a document's text to `path`, after what was asked to be written there before,
    /// and, if that worked, takes what was written as the saved text, which clears the
    /// marker of every tab showing that text. If it did not, tells the user why and leaves
    /// the document modified. The answer is how the file looks once written; `None` if it
    /// was not, or the workspace is gone.
    ///
    /// If another program changed the file since it was read here, it is not replaced before
    /// the user says so: they keep what they have, and save it again, or read the file again,
    /// and then nothing is left unsaved either.
    pub(crate) fn write_document(
        &mut self,
        document: &Entity<Document>,
        path: &Path,
        format: FileFormat,
        by: SavedBy,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<Option<Option<FileStamp>>> {
        // Not asked of a machine that is known not to be there: the answer would be
        // long to come, and say less.
        if let Some(why) = self.not_connected() {
            self.say_not_saved(path, &why, window, cx);
            return Task::ready(None);
        }
        let text = document.read(cx).buffer().clone();
        let file = self.open_files.iter().find(|file| file.path == path);
        let is_its = |view: &EntityId| self.view_document(*view, cx).as_ref() == Some(document);
        let file = file.filter(|file| file.views.iter().any(is_its));
        // The user is being asked which of the two to keep, or will be.
        let differs = file.and_then(|file| file.differs);
        match differs {
            Some(Differs::Reading) if by == SavedBy::User => {
                return self.save_once_read(document, window, cx);
            }
            Some(Differs::Reading | Differs::Asking) => return Task::ready(None),
            _ => {}
        }
        let last = file.map(|_| document.read(cx).saved().clone());
        let known = file.map(|file| Known {
            disk: file.disk.filter(|_| differs != Some(Differs::Undecided)),
            or_gone: by == SavedBy::User,
        });
        let writing = self.write_in_order(path, text.clone(), format, last, known, cx);
        let (document, path) = (document.clone(), path.to_path_buf());
        let then = move |this: &mut Self,
                         written: Written,
                         window: &mut Window,
                         cx: &mut Context<Self>| {
            this.document_written(&document, text, &path, (written, by), window, cx)
        };
        let written = self.after_files(writing, window, cx, then);
        cx.spawn(async move |_, _| written.await?.await)
    }

    /// What [`Self::write_document`] does when the file was written, or could not be.
    fn document_written(
        &mut self,
        document: &Entity<Document>,
        text: xm_text::Buffer,
        path: &Path,
        (written, by): (Written, SavedBy),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<Option<Option<FileStamp>>> {
        match written {
            Written::Done(disk) => {
                document.update(cx, |document, cx| document.mark_saved_as(text, cx));
                self.auto_saved(document.entity_id());
                self.sync_saved_document(path, cx);
                self.tests_may_have_changed();
                self.snippets_may_have_changed(path);
                self.run_watched_tests_after_save(path, cx);
                self.run_configurations_may_have_changed();
                self.apply_changes_after_save(path, cx);
                // The file on disk is ours again: not a change made by someone else.
                if let Some(file) = self.open_files.iter_mut().find(|file| file.path == path) {
                    (file.disk, file.differs) = (disk, None);
                    // Saving puts a deleted file back.
                    let views = file.views.clone();
                    self.mark_deleted(&views, false, cx);
                }
                Task::ready(Some(disk))
            }
            Written::Changed(Some(now)) if by == SavedBy::User => {
                self.changed_under_save(path, document, now, window, cx)
            }
            Written::Changed(Some(now)) => {
                self.check_open_file(path, now, window, cx);
                Task::ready(None)
            }
            Written::Changed(None) => {
                self.file_is_gone(path, cx);
                // Nothing else says it there. It is tried again after the next edit.
                if !self.files.is_local() && self.auto_save_missed(document.entity_id()) {
                    let why = "The file is not there, or it could not be looked at.";
                    self.say_not_saved(path, why, window, cx);
                }
                Task::ready(None)
            }
            Written::Failed(error, now) => {
                if by == SavedBy::Itself {
                    self.auto_save_failed(document.entity_id());
                }
                // What is there now is of this write, and not of another program.
                let file = self.open_files.iter_mut().find(|file| file.path == path);
                if let Some(file) = file.filter(|_| now.is_some()) {
                    file.disk = now;
                    file.differs.take_if(|it| *it == Differs::Undecided);
                }
                self.say_not_saved(path, &error.to_string(), window, cx);
                Task::ready(None)
            }
        }
    }

    /// Tells the user why the file at `path` was not written.
    fn say_not_saved(&self, path: &Path, why: &str, window: &mut Window, cx: &mut Context<Self>) {
        let message = format!("Could not save {}", tab_title(path));
        // Nothing depends on the answer: the alert only has to be seen.
        drop(window.prompt(PromptLevel::Critical, &message, Some(why), &["OK"], cx));
    }

    /// Where the save dialog starts: the project's folder, or the user's home without one.
    fn default_save_folder(&self) -> PathBuf {
        match self.project() {
            Some(project) => project.entry(project.root()).path().to_path_buf(),
            None => std::env::home_dir().unwrap_or_else(|| PathBuf::from(".")),
        }
    }
}
