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

use crate::asked_diagnostics::Asked;
use crate::diagnostics::{Diagnostic, Published, encoding_of};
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
    /// The path the server knows it by. See [`RoutedFile`].
    pub(crate) real_path: PathBuf,
    /// The version of the editor's document the server was last told of.
    pub(crate) seen: u64,
    pub(crate) synced: SyncedDocument,
    /// What the server last published as wrong in it, where it is now. See `diagnostics.rs`.
    pub(crate) diagnostics: Vec<Diagnostic>,
    /// What it answered when it was asked.
    pub(crate) asked: Asked,
    /// Whether it said, in either way, what is wrong in the text as it is now, if only that nothing is.
    pub(crate) is_judged: bool,
    /// Whether what it published is of the text before a change. One that is asked too, as
    /// rust-analyzer, publishes what a check found, which runs again only when a file is saved.
    pub(crate) is_outdated: bool,
}

impl OpenDocument {
    /// All that the server finds wrong in it. What it both published and answered is there
    /// once.
    pub(crate) fn problems(&self) -> impl Iterator<Item = &Diagnostic> {
        let published = &self.diagnostics;
        let is_new = |asked: &&Diagnostic| !published.iter().any(|it| it.is_the_same_as(asked));
        published
            .iter()
            .chain(self.asked.diagnostics.iter().filter(is_new))
    }
}

impl Workspace {
    /// The open text files that are inside the open folder and in a known language.
    pub(crate) fn routed_files(&self, cx: &App) -> Vec<RoutedFile> {
        let routed = |file| self.routed_file(file, cx);
        self.open_files.iter().filter_map(routed).collect()
    }

    /// `file` as servers are chosen for it. `None` if it is not in the open folder, has no
    /// text or is in no known language.
    pub(crate) fn routed_file(&self, file: &OpenFile, cx: &App) -> Option<RoutedFile> {
        let language = language_id(&file.path, cx)?;
        let path = self.path_in_project(&file.path)?;
        Some(RoutedFile {
            path: file.path.clone(),
            real_path: path.to_path_buf(),
            inside: self.file_names().name_of(path)?,
            language,
            document: self.view_document(*file.views.first()?, cx)?,
        })
    }

    /// Tells each ready server what changed among its documents since it was last told:
    /// those that are no longer its own are closed, the new ones opened, and the ones whose
    /// text is different are brought up to date.
    ///
    /// The problems of runs are brought up to date first, with a server or without.
    pub(crate) fn sync_documents(&mut self, cx: &mut Context<Self>) {
        self.sync_run_problems(cx);
        if self.language_servers.is_empty() {
            return;
        }
        self.learn_open_paths(cx);
        let files = self.routed_files(cx);
        let roots = self.project_roots();
        // Whether the diagnostics some editor shows may no longer be the ones to show.
        let mut moved = false;
        // The servers with a document to ask about: now, or once the typing stops.
        let (mut ask, mut ask_later) = (Vec::new(), Vec::new());
        // And those with a document whose folding ranges are to be asked for.
        let (mut fold, mut fold_later) = (Vec::new(), Vec::new());
        let mut ask_project = Vec::new();
        for running in &mut self.language_servers {
            let (mut opened, mut changed, mut closed) = (false, false, false);
            let (LanguageServerState::Ready, Some(server)) = (running.state, &running.server)
            else {
                continue;
            };
            let is_its = |file: &&RoutedFile| running.is_for(file, &roots);
            let files: Vec<&RoutedFile> = files.iter().filter(is_its).collect();

            let mut documents = Vec::new();
            for open in running.documents.drain(..) {
                match files.iter().any(|file| file.path == open.path) {
                    true => documents.push(open),
                    false => {
                        moved |= !open.asked.diagnostics.is_empty();
                        // What it answered about the whole project is shown again.
                        moved |= running.project.found.contains_key(&open.real_path);
                        // What is wrong in it still is: it stays with the server.
                        if !open.diagnostics.is_empty() {
                            moved = true;
                            let (text, encoding) = (open.synced.text(), encoding_of(server));
                            let published = open.diagnostics.into_iter();
                            let published = published.map(|it| it.published(text, encoding));
                            let published: Vec<Published> = published.collect();
                            running.problems.insert(open.real_path, published.into());
                        }
                        open.synced.close(server);
                        closed = true;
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
                            for all in [&mut open.diagnostics, &mut open.asked.diagnostics] {
                                let diagnostics = std::mem::take(all).into_iter();
                                moved |= diagnostics.len() > 0;
                                *all = diagnostics.filter_map(|it| it.moved(&change)).collect();
                            }
                            open.asked.text_changed();
                            open.is_judged = false;
                            open.is_outdated = !open.diagnostics.is_empty();
                            changed = true;
                        }
                        open.seen = document.version();
                    }
                    Some(_) => {}
                    None => {
                        let synced =
                            SyncedDocument::open(server, &file.real_path, &file.language, text());
                        let Some(synced) = synced else {
                            continue;
                        };
                        // What the server already said of it is shown at once.
                        let known = running.problems.remove(&file.real_path);
                        let known = known.map(|file| file.published);
                        moved |= known.is_some();
                        let encoding = encoding_of(server);
                        let in_text = |it: Published| it.in_text(synced.text(), encoding);
                        let known = known.into_iter().flatten().map(in_text).collect();
                        let mut asked = Asked::wanted();
                        if let Some(found) = running.project.found.get(&file.real_path) {
                            let found = found.published.iter().cloned();
                            asked.diagnostics = found.map(in_text).collect();
                            moved = true;
                        }
                        documents.push(OpenDocument {
                            path: file.path.clone(),
                            real_path: file.real_path.clone(),
                            seen: document.version(),
                            synced,
                            diagnostics: known,
                            asked,
                            is_judged: false,
                            is_outdated: false,
                        });
                        opened = true;
                    }
                }
            }
            running.documents = documents;
            if opened {
                ask.push(running.serial);
                fold.push(running.serial);
            }
            if changed {
                fold_later.push(running.serial);
            }
            if changed || closed {
                ask_project.push(running.serial);
            }
            if changed && running.wants_asking_after_change() {
                ask_later.push(running.serial);
            }
        }
        for serial in ask {
            self.ask_diagnostics(serial, cx);
        }
        for serial in ask_later {
            self.ask_diagnostics_later(serial, cx);
        }
        for serial in fold {
            self.ask_folding(serial, cx);
        }
        for serial in fold_later {
            self.ask_folding_later(serial, cx);
        }
        for serial in ask_project {
            self.ask_project_later(serial, cx);
        }
        moved |= self.sync_untold_files(cx);
        if moved {
            self.underline_diagnostics(cx);
        }
        self.give_completion_triggers(cx);
        self.give_signature_triggers(cx);
        self.look_again_for_outline(cx);
        self.look_again_for_inlay_hints(true, cx);
        self.look_again_for_semantic_tokens(true, cx);
        self.look_again_for_code_lenses(true, cx);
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
