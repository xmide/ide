//! Making the changes a language server asks for across files: a workspace edit.
//!
//! A file open in an editor is changed through its document, as one undo step, and stays
//! unsaved like any edit. A file that is not open is read, changed and written back. Before
//! anything is changed every file is checked: the version of an open document against the one
//! the edit was computed for, and every edit against the text. If one does not fit, nothing
//! is changed in any file and the user is told.
//!
//! What was made is remembered as one operation. Undo in the editor of a file it changed,
//! while that is the last thing done to that file, takes it back in every file: the open
//! documents by their own undo, the files written on disk by writing back what they had.
//! Redo makes it again the same way. If one of its files was changed since, nothing is
//! taken back, the user is told, and undo is again each document's own.
//!
//! The workspace hears Undo and Redo before the focused editor does. Each undo step of a
//! document has a number of its own, so an operation knows whether it is the next thing to
//! undo or redo in a document by asking the document which step that is.

use std::ops::Range;
use std::path::PathBuf;

use gpui::{AnyView, Context, Entity, Focusable, WeakEntity, Window};
use xm_editor::Document;
use xm_lsp::{FileOperation, PositionEncoding, WorkspaceEdit, file_path, text_edit_ranges};
use xm_project::{LineEnding, read_text_file, write_text_file};

use crate::notifications::{Notification, NotificationLevel, notify};
use crate::{LanguageServerState, Workspace};

/// The changes to one file, checked and ready to be made.
struct Planned {
    path: PathBuf,
    target: Target,
    /// In the order of the text, without overlapping.
    edits: Vec<(Range<usize>, String)>,
}

enum Target {
    /// Open in an editor.
    Document(Entity<Document>),
    /// Not open: the text it has on disk, and how its lines end.
    Disk(String, LineEnding),
}

/// How many operations are remembered: the oldest is forgotten first.
const REMEMBERED: usize = 32;

/// A workspace edit that was made, kept to take it back and make it again as one.
pub(crate) struct MadeEdit {
    documents: Vec<DocumentPart>,
    files: Vec<FilePart>,
}

/// What an operation did to a document that was open.
struct DocumentPart {
    path: PathBuf,
    document: WeakEntity<Document>,
    /// Which undo step of the document it is.
    step: u64,
}

impl DocumentPart {
    /// Whether the operation is the next thing to undo in its document, or to redo.
    fn is_next(&self, undo: bool, cx: &gpui::App) -> bool {
        let next = self.document.upgrade().and_then(|document| match undo {
            true => document.read(cx).next_undo(),
            false => document.read(cx).next_redo(),
        });
        next == Some(self.step)
    }
}

/// What an operation did to a file that was not open.
struct FilePart {
    path: PathBuf,
    before: String,
    after: String,
    line_ending: LineEnding,
}

impl FilePart {
    /// The text the file has on one side of the operation.
    fn text(&self, before: bool) -> &str {
        match before {
            true => &self.before,
            false => &self.after,
        }
    }
}

impl Workspace {
    /// Makes the changes of `edit`, which the language server started as `server` (its
    /// serial) asked for: all of them, or none. If none, the user is told why, which is also
    /// what is returned.
    pub fn apply_workspace_edit(
        &mut self,
        server: u64,
        edit: &WorkspaceEdit,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let made = self
            .plan_workspace_edit(server, edit, cx)
            .and_then(|planned| make_changes(planned, cx));
        let done = made.map(|made| {
            if self.made_edits.len() == REMEMBERED {
                self.made_edits.remove(0);
            }
            self.made_edits.push(made);
        });
        if let Err(why) = &done {
            let text = format!("The changes were not made: {why}.");
            let source = self.language_servers.iter().find(|it| it.serial == server);
            let source = source.map_or("Language Server".into(), |running| {
                running.declared.owner_name.clone()
            });
            notify(
                Notification::new(NotificationLevel::Error, source, text),
                cx,
            );
        }
        done
    }

    /// Checks every file of `edit` and says what to change in each.
    fn plan_workspace_edit(
        &mut self,
        server: u64,
        edit: &WorkspaceEdit,
        cx: &mut Context<Self>,
    ) -> Result<Vec<Planned>, String> {
        // The server's versions must be of the texts as they are now.
        self.forget_closed_tabs(cx);
        self.sync_documents(cx);
        let ready = |running: &&crate::language_servers::Running| {
            running.serial == server && running.state == LanguageServerState::Ready
        };
        let running = self.language_servers.iter().find(ready);
        let capabilities = running
            .and_then(|running| running.server.as_ref()?.capabilities())
            .ok_or("the language server that asked for them is gone")?;
        let encoding = PositionEncoding::chosen(capabilities);
        let documents = running.map_or(&[][..], |running| &running.documents);

        let mut planned: Vec<Planned> = Vec::new();
        for operation in &edit.operations {
            let FileOperation::Edit {
                path,
                version,
                edits,
            } = operation
            else {
                return Err("creating, renaming and deleting files is not supported yet".into());
            };
            let name = path.display();
            if planned.iter().any(|planned| &planned.path == path) {
                return Err(format!("{name} is changed more than once"));
            }
            // The server names the file as it was told of it, which may not be how its tab
            // does.
            let told = documents
                .iter()
                .find(|open| file_path(open.synced.uri()).as_deref() == Some(path.as_path()));
            let tab = told.map_or(path.as_path(), |open| open.path.as_path());
            let target = match self.document_of(tab, cx) {
                Some(document) => {
                    let known = told.map(|open| open.synced.version());
                    if version.is_some() && *version != known {
                        return Err(format!("{name} changed since they were worked out"));
                    }
                    Target::Document(document)
                }
                None => {
                    let file = read_text_file(path).map_err(|error| format!("{name}: {error}"))?;
                    Target::Disk(file.text, file.line_ending)
                }
            };
            let ranges = match &target {
                Target::Document(document) => {
                    text_edit_ranges(edits, &document.read(cx).buffer().text(), encoding)
                }
                Target::Disk(text, _) => text_edit_ranges(edits, text, encoding),
            };
            let edits = ranges.ok_or_else(|| format!("they do not fit the text of {name}"))?;
            if !edits.is_empty() {
                let path = path.clone();
                planned.push(Planned {
                    path,
                    target,
                    edits,
                });
            }
        }
        Ok(planned)
    }
}

/// Makes the planned changes: first the files on disk, which are put back as they were if
/// one cannot be written, then the open documents.
fn make_changes(planned: Vec<Planned>, cx: &mut Context<Workspace>) -> Result<MadeEdit, String> {
    let (mut documents, mut files) = (Vec::new(), Vec::new());
    for file in &planned {
        let Target::Disk(before, line_ending) = &file.target else {
            continue;
        };
        let mut after = before.clone();
        // From the last: each leaves the ones before it where they were.
        for (range, new) in file.edits.iter().rev() {
            after.replace_range(range.clone(), new);
        }
        files.push(FilePart {
            path: file.path.clone(),
            before: before.clone(),
            after,
            line_ending: *line_ending,
        });
    }
    write_files(&files, false)?;
    for file in planned {
        let Target::Document(document) = &file.target else {
            continue;
        };
        let mut edits: Vec<(Range<usize>, &str)> = Vec::new();
        for (range, text) in &file.edits {
            edits.push((range.clone(), text));
        }
        let before = document.read(cx).next_undo();
        // The ranges were made from this very text, so they fit it.
        document.update(cx, |document, cx| document.replace(&edits, cx));
        // Edits that change nothing are no step to undo.
        let step = document.read(cx).next_undo();
        if let Some(step) = step.filter(|step| Some(*step) != before) {
            documents.push(DocumentPart {
                path: file.path,
                document: document.downgrade(),
                step,
            });
        }
    }
    Ok(MadeEdit { documents, files })
}

/// Gives each file the text it has on one side of the operation. If one cannot be written,
/// those already written are put back as they were.
fn write_files(files: &[FilePart], before: bool) -> Result<(), String> {
    for (index, file) in files.iter().enumerate() {
        let written = write_text_file(&file.path, file.text(before), file.line_ending);
        if let Err(error) = written {
            for file in &files[..index] {
                let _ = write_text_file(&file.path, file.text(!before), file.line_ending);
            }
            return Err(format!("{}: {error}", file.path.display()));
        }
    }
    Ok(())
}

impl Workspace {
    /// Undo or Redo, before the focused editor takes it. If the last thing done to the
    /// document of that editor is a workspace edit (or, for Redo, the last taken back), the
    /// whole of it is taken back (or made again) and `true` is returned: the editor is not
    /// to do anything more. If a file of the edit changed since, nothing is done to any, the
    /// user is told and the edit is forgotten.
    pub(crate) fn travel_workspace_edit(
        &mut self,
        undo: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let view = self.pane.read(cx).active_view().map(AnyView::entity_id);
        let Some(editor) = view.and_then(|view| self.editor_of(view, cx)) else {
            return false;
        };
        if !editor.focus_handle(cx).contains_focused(window, cx) {
            return false;
        }
        let active = editor.read(cx).document().clone();
        let is_next = |made: &MadeEdit| {
            let here = |part: &&DocumentPart| part.document.entity_id() == active.entity_id();
            let part = made.documents.iter().find(here);
            part.is_some_and(|part| part.is_next(undo, cx))
        };
        let Some(index) = self.made_edits.iter().rposition(is_next) else {
            return false;
        };
        let made = self.made_edits.remove(index);

        // Nothing is done unless every file is as the operation left it.
        let other = |part: &&DocumentPart| !part.is_next(undo, cx);
        let mut changed = made.documents.iter().find(other).map(|part| &part.path);
        let differs = |file: &&FilePart| {
            // However its lines end.
            let lines = |text: &str| text.replace("\r\n", "\n");
            let now = read_text_file(&file.path).map(|now| lines(&now.text));
            now.ok() != Some(lines(file.text(!undo)))
        };
        changed = changed.or(made.files.iter().find(differs).map(|file| &file.path));
        let done = match changed {
            Some(path) => Err(format!("{} changed since", path.display())),
            None => write_files(&made.files, undo),
        };
        if let Err(why) = done {
            let (source, nothing) = match undo {
                true => ("Undo", "Nothing was undone"),
                false => ("Redo", "Nothing was redone"),
            };
            let text = format!("{nothing}: {why}. The changes are now each file's own to undo.");
            let told = Notification::new(NotificationLevel::Warning, source, text);
            notify(told, cx);
            return true;
        }

        for part in &made.documents {
            let Some(document) = part.document.upgrade() else {
                continue;
            };
            // The editor puts its cursors where the step says.
            match (document == active, undo) {
                (true, true) => editor.update(cx, |editor, cx| editor.undo(cx)),
                (true, false) => editor.update(cx, |editor, cx| editor.redo(cx)),
                (false, true) => drop(document.update(cx, |document, cx| document.undo(cx))),
                (false, false) => drop(document.update(cx, |document, cx| document.redo(cx))),
            }
        }
        self.made_edits.insert(index, made);
        true
    }
}
