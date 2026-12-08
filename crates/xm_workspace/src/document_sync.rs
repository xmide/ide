//! Telling the language servers of the documents that are theirs.
//!
//! A server reads its project from disk, except the files it was told are open. Each ready
//! server of the workspace is told of the open text files routed to it (its language, in
//! its root): when they open, how they change, when they are saved and when they close. A
//! file that is renamed or moved is closed under its old name and opened under the new one.
//!
//! [`Workspace::sync_documents`] compares what each server was told with what is open, and
//! tells it the difference. It is called when a server becomes ready, after every edit, and
//! every moment with the rest of the project's upkeep, which is when tabs that were closed
//! and files that were moved are noticed.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{App, Context, Entity};
use xm_editor::{Change, Document};
use xm_lsp::SyncedDocument;

use crate::diagnostics::Diagnostic;
use crate::file_tab::OpenFile;
use crate::language_servers::LanguageServerState;
use crate::{Workspace, language_id};

/// An open text file of the project, as language servers are chosen for it.
pub(crate) struct RoutedFile {
    /// The file's path as its tab has it.
    path: PathBuf,
    /// Its path in the open folder as that folder is spelled, which is how servers are told
    /// of it: the tab's spelling may be another (through a symbolic link).
    real_path: PathBuf,
    /// The path from the open folder, with `/` between directories.
    pub(crate) inside: String,
    pub(crate) language: Arc<str>,
    document: Entity<Document>,
}

/// A document one server was told is open.
pub(crate) struct OpenDocument {
    /// The file's path as its tab has it.
    pub(crate) path: PathBuf,
    /// The version of the editor's document the server was last told of.
    seen: u64,
    pub(crate) synced: SyncedDocument,
    /// What the server last found wrong in it, where it is now. See `diagnostics.rs`.
    pub(crate) diagnostics: Vec<Diagnostic>,
}

impl Workspace {
    /// The open text files that are inside the open folder and in a known language.
    pub(crate) fn routed_files(&self, cx: &App) -> Vec<RoutedFile> {
        let Some(project) = &self.project else {
            return Vec::new();
        };
        let folder = project.entry(project.root()).path();
        let routed = |file: &OpenFile| {
            let inside = match file.path.strip_prefix(folder) {
                Ok(inside) => inside.to_path_buf(),
                Err(_) => {
                    let real = std::fs::canonicalize(&file.path).ok()?;
                    real.strip_prefix(folder).ok()?.to_path_buf()
                }
            };
            let names = inside.iter().map(|name| name.to_string_lossy());
            Some(RoutedFile {
                path: file.path.clone(),
                real_path: folder.join(&inside),
                inside: names.collect::<Vec<_>>().join("/"),
                language: language_id(&file.path, cx)?,
                document: self.view_document(*file.views.first()?, cx)?,
            })
        };
        self.open_files.iter().filter_map(routed).collect()
    }

    /// Tells each ready server what changed among its documents since it was last told:
    /// those that are no longer its own are closed, the new ones opened, and the ones whose
    /// text is different are brought up to date.
    pub(crate) fn sync_documents(&mut self, cx: &mut Context<Self>) {
        if self.language_servers.is_empty() {
            return;
        }
        let files = self.routed_files(cx);
        let roots = self.project_roots();
        // Whether the diagnostics some editor shows may no longer be the ones to show.
        let mut moved = false;
        for running in &mut self.language_servers {
            let (LanguageServerState::Ready, Some(server)) = (running.state, &running.server)
            else {
                continue;
            };
            let declared = &running.declared;
            let is_its = |file: &&RoutedFile| {
                let root = declared.root_for(&file.inside, &roots);
                declared.serves(&file.language) && root == Some(running.root.as_str())
            };
            let files: Vec<&RoutedFile> = files.iter().filter(is_its).collect();

            let mut documents = Vec::new();
            for open in running.documents.drain(..) {
                match files.iter().any(|file| file.path == open.path) {
                    true => documents.push(open),
                    false => {
                        moved |= !open.diagnostics.is_empty();
                        open.synced.close(server);
                    }
                }
            }
            for file in files {
                let document = file.document.read(cx);
                let open = documents.iter_mut().find(|open| open.path == file.path);
                let text = || document.buffer().text();
                match open {
                    Some(open) if open.seen != document.version() => {
                        // Its diagnostics stay on the text they were found in.
                        if let Some((range, new_len)) = open.synced.change(server, text()) {
                            let change = Change { range, new_len };
                            let diagnostics = std::mem::take(&mut open.diagnostics);
                            moved |= !diagnostics.is_empty();
                            let follow = |diagnostic: Diagnostic| diagnostic.moved(&change);
                            open.diagnostics = diagnostics.into_iter().filter_map(follow).collect();
                        }
                        open.seen = document.version();
                    }
                    Some(_) => {}
                    None => {
                        let synced =
                            SyncedDocument::open(server, &file.real_path, &file.language, text());
                        documents.extend(synced.map(|synced| OpenDocument {
                            path: file.path.clone(),
                            seen: document.version(),
                            synced,
                            diagnostics: Vec::new(),
                        }));
                    }
                }
            }
            running.documents = documents;
        }
        if moved {
            self.underline_diagnostics(cx);
        }
        self.give_completion_triggers(cx);
    }

    /// The file at `path` was written: the servers that have it open are told, after any
    /// change they have not heard of.
    pub(crate) fn sync_saved_document(&mut self, path: &Path, cx: &mut Context<Self>) {
        self.sync_documents(cx);
        for running in &self.language_servers {
            let open = running.documents.iter().find(|open| open.path == path);
            if let (Some(server), Some(open)) = (&running.server, open) {
                open.synced.save(server);
            }
        }
    }
}
