//! Making the changes a language server asks for across files: a workspace edit.
//!
//! A file open in an editor is changed through its document, as one undo step, and stays
//! unsaved like any edit. A file that is not open is read, changed and written back. Before
//! anything is changed every file is checked: the version of an open document against the one
//! the edit was computed for, and every edit against the text. If one does not fit, nothing
//! is changed in any file and the user is told.

use std::ops::Range;
use std::path::{Path, PathBuf};

use gpui::{Context, Entity};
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
        let done = self
            .plan_workspace_edit(server, edit, cx)
            .and_then(|planned| make_changes(planned, cx));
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
fn make_changes(planned: Vec<Planned>, cx: &mut Context<Workspace>) -> Result<(), String> {
    let mut written: Vec<(&Path, &str, LineEnding)> = Vec::new();
    for file in &planned {
        let Target::Disk(before, line_ending) = &file.target else {
            continue;
        };
        let mut text = before.clone();
        // From the last: each leaves the ones before it where they were.
        for (range, new) in file.edits.iter().rev() {
            text.replace_range(range.clone(), new);
        }
        if let Err(error) = write_text_file(&file.path, &text, *line_ending) {
            for (path, before, line_ending) in written {
                let _ = write_text_file(path, before, line_ending);
            }
            return Err(format!("{}: {error}", file.path.display()));
        }
        written.push((&file.path, before, *line_ending));
    }
    for file in &planned {
        let Target::Document(document) = &file.target else {
            continue;
        };
        let mut edits: Vec<(Range<usize>, &str)> = Vec::new();
        for (range, text) in &file.edits {
            edits.push((range.clone(), text));
        }
        // The ranges were made from this very text, so they fit it.
        document.update(cx, |document, cx| document.replace(&edits, cx));
    }
    Ok(())
}
