//! The problems of files their server was not told are open: files that are in none of its
//! languages, as `Cargo.toml` for rust-analyzer, or that have no tab.
//!
//! They are kept as the server gave them, which is about the file on disk. While the file
//! has a tab they are in its text too, where they follow every edit until the server
//! publishes again. Nobody sends the server those edits, so what it publishes meanwhile is
//! still about the saved text, and is taken from there to the text of the tab. Saving makes
//! the places in the tab those of the file; closing the tab without saving forgets them.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use gpui::{App, Entity};
use xm_editor::{Change, Document};
use xm_lsp::{PositionEncoding, difference};
use xm_text::Buffer;

use crate::Workspace;
use crate::diagnostics::{Diagnostic, Published, encoding_of};

/// What a server finds wrong in a file it was not told is open.
#[derive(Default)]
pub(crate) struct UntoldFile {
    /// In the file as it is on disk.
    pub(crate) published: Vec<Published>,
    pub(crate) in_tab: Option<InTab>,
}

/// The same problems in the text of the file's tab.
pub(crate) struct InTab {
    /// The file's path as its tab has it.
    pub(crate) tab: PathBuf,
    /// The version of the document the text is of.
    seen: u64,
    /// The text on disk, which is the one the server knows.
    saved: Buffer,
    pub(crate) text: String,
    pub(crate) diagnostics: Vec<Diagnostic>,
}

impl From<Vec<Published>> for UntoldFile {
    fn from(published: Vec<Published>) -> Self {
        Self {
            published,
            in_tab: None,
        }
    }
}

/// `diagnostics` of the text `old` in the text `new`, without those whose text is gone.
fn moved(diagnostics: Vec<Diagnostic>, old: &str, new: &str) -> Vec<Diagnostic> {
    let Some((range, put)) = difference(old, new) else {
        return diagnostics;
    };
    let new_len = put.len();
    let change = Change { range, new_len };
    let diagnostics = diagnostics.into_iter();
    diagnostics.filter_map(|it| it.moved(&change)).collect()
}

impl UntoldFile {
    /// Brings the problems to where the text of the file's tab is now. Whether any may be
    /// elsewhere.
    fn follow(&mut self, tab: &Path, document: &Document, encoding: PositionEncoding) -> bool {
        let (seen, saved) = (document.version(), document.saved());
        let is_known = |it: &InTab| it.tab == tab && it.seen == seen && it.saved == *saved;
        if self.in_tab.as_ref().is_some_and(is_known) {
            return false;
        }
        let text = document.buffer().text();
        let was_saved = |it: &InTab| it.saved != *saved;
        let known = self.in_tab.take().filter(|it| it.tab == tab);
        let diagnostics = match known {
            // Edited, or saved after that: they stay on their text.
            Some(known) if document.is_modified() || was_saved(&known) => {
                let diagnostics = moved(known.diagnostics, &known.text, &text);
                if !document.is_modified() {
                    let published = diagnostics.iter().cloned();
                    let published = published.map(|it| it.published(&text, encoding));
                    self.published = published.collect();
                }
                diagnostics
            }
            // New in the tab, or the edits were undone: as the server said.
            _ => {
                let saved = saved.text();
                let published = self.published.iter().cloned();
                let diagnostics = published.map(|it| it.in_text(&saved, encoding)).collect();
                moved(diagnostics, &saved, &text)
            }
        };
        self.in_tab = Some(InTab {
            tab: tab.to_path_buf(),
            seen,
            saved: saved.clone(),
            text,
            diagnostics,
        });
        true
    }
}

impl Workspace {
    /// Brings the problems of the files servers were not told of to where the text of their
    /// tabs is now. Whether the editors may have other ones to show.
    pub(crate) fn sync_untold_files(&mut self, cx: &App) -> bool {
        if self
            .language_servers
            .iter()
            .all(|it| it.problems.is_empty() && it.project.found.is_empty())
        {
            return false;
        }
        let mut open: HashMap<PathBuf, (PathBuf, Entity<Document>)> = HashMap::new();
        for file in &self.open_files {
            let view = file.views.first();
            if let Some(document) = view.and_then(|view| self.view_document(*view, cx)) {
                let path = self.server_path(&file.path).to_path_buf();
                open.entry(path).or_insert((file.path.clone(), document));
            }
        }
        let mut changed = false;
        for running in &mut self.language_servers {
            let Some(server) = &running.server else {
                continue;
            };
            let encoding = encoding_of(server);
            let mut follow = |file: &mut UntoldFile, tab: Option<&(PathBuf, Entity<Document>)>| {
                changed |= match tab {
                    Some((tab, document)) => file.follow(tab, document.read(cx), encoding),
                    None => file.in_tab.take().is_some(),
                };
                !file.published.is_empty()
            };
            running
                .problems
                .retain(|path, file| follow(file, open.get(path)));
            // Of those it was told of, it is asked about the text itself.
            let documents = &running.documents;
            let is_told = |path: &Path| documents.iter().any(|open| open.real_path == path);
            let tab = |path: &PathBuf| open.get(path).filter(|_| !is_told(path));
            let found = &mut running.project.found;
            let before = found.len();
            found.retain(|path, file| follow(file, tab(path)));
            if found.len() < before {
                running.project.forget_ids();
            }
        }
        changed
    }

    /// `path`, that of a tab, as servers name the file: as the open folder is spelled if it
    /// is in it, and else where it really is.
    pub(crate) fn server_path<'a>(&'a self, path: &'a Path) -> &'a Path {
        let project = self.project.as_ref();
        let folder = project.map(|project| project.entry(project.root()).path());
        match folder.is_some_and(|folder| path.starts_with(folder)) {
            true => path,
            false => self.real_path(path).unwrap_or(path),
        }
    }
}
