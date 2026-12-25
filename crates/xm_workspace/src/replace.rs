//! Replace in Files: making the Search panel's replacements in the files.
//!
//! A file open in an editor is changed through its document, as one undo step, and stays
//! unsaved like any edit. A file that is not open is read, changed and written back. Either
//! way a line is only changed if it still is what the search found: lines changed since are
//! left alone and counted as skipped.
//!
//! All of it is remembered as one operation, as a workspace edit is, for one undo to take it
//! back in every file; the results of the panel follow. Unlike one, a file that cannot be changed does not stop the others.

use std::fmt;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{App, Context, Entity};
use xm_editor::Document;
use xm_project::{Files, LineMatch, line_starts};
use xm_text::Point;

use crate::Workspace;
use crate::local_history::Keeper;
use crate::workspace_edit::{DocumentPart, FilePart, MadeEdit};

/// The replacements to make in one file.
pub(crate) struct FileReplacement {
    /// From the root of the project, as the search gave it.
    pub path: String,
    /// The lines as the search found them, each with the text that replaces each of its
    /// matches, in the order of its ranges.
    pub lines: Vec<(LineMatch, Vec<String>)>,
}

/// What a Replace in Files did, to tell the user.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct ReplaceReport {
    /// Matches replaced.
    pub replaced: usize,
    /// Files changed.
    pub files: usize,
    /// Of those, the files that were not open and were written to disk.
    pub written: usize,
    /// Matches left alone because their line changed since the search.
    pub skipped: usize,
    /// Files that could not be read or written, with why.
    pub failed: Vec<String>,
}

impl ReplaceReport {
    /// A file was gone through: so many of its matches were replaced, and so many left.
    fn count(&mut self, replaced: usize, skipped: usize) {
        self.replaced += replaced;
        self.files += usize::from(replaced > 0);
        self.skipped += skipped;
    }
}

impl fmt::Display for ReplaceReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let count = |count: usize, what: &str| match count {
            1 => format!("1 {what}"),
            _ => format!("{count} {what}s"),
        };
        write!(
            f,
            "Replaced {} in {}",
            count(self.replaced, "occurrence"),
            count(self.files, "file")
        )?;
        if self.written > 0 {
            write!(
                f,
                "; {} not open saved on disk",
                count(self.written, "file")
            )?;
        }
        write!(f, ".")?;
        if self.skipped > 0 {
            let skipped = count(self.skipped, "match");
            write!(f, " {skipped} skipped: changed since the search.")?;
        }
        for failure in &self.failed {
            write!(f, " {failure}")?;
        }
        Ok(())
    }
}

impl Workspace {
    /// Makes the replacements, file by file, and remembers them to undo them as one.
    /// `then` is given what was done: at once where the files answer at once, and later
    /// where they are of another machine.
    pub(crate) fn apply_replacements(
        &mut self,
        files: Vec<FileReplacement>,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, ReplaceReport, &mut Context<Self>) + 'static,
    ) {
        let mut report = ReplaceReport::default();
        let Some(project) = self.project.as_ref() else {
            return then(self, report, cx);
        };
        // On another machine that is not connected nothing is written: said, not tried.
        if let Some(why) = self.not_connected() {
            report.failed.push(why);
            return then(self, report, cx);
        }
        let root = project.entry(project.root()).path().to_path_buf();
        self.forget_closed_tabs(cx);
        let (mut documents, mut closed) = (Vec::new(), Vec::new());
        let keeper = self.keeper(cx);
        for file in files {
            let path = root.join(&file.path);
            let Some(document) = self.document_of(&path, cx) else {
                closed.push((
                    file.path,
                    replace_in_file(self.files(), keeper.clone(), path, file.lines),
                ));
                continue;
            };
            let (part, replaced, skipped) = replace_in_document(&document, &path, &file.lines, cx);
            documents.extend(part);
            report.count(replaced, skipped);
        }
        // Those that are not open: read, changed and written away from this thread.
        let (names, work): (Vec<_>, Vec<_>) = closed.into_iter().unzip();
        let work = Box::pin(futures::future::join_all(work));
        self.when_files(work, cx, move |this, done, cx| {
            let mut written = Vec::new();
            for (name, done) in names.into_iter().zip(done) {
                match done {
                    Ok((part, replaced, skipped)) => {
                        report.written += usize::from(replaced > 0);
                        written.extend(part);
                        report.count(replaced, skipped);
                    }
                    Err(error) => report.failed.push(format!("{name}: {error}.")),
                }
            }
            if let Some(made) = MadeEdit::of_replacement(documents, written) {
                this.remember(made);
            }
            then(this, report, cx);
        });
    }

    /// The document of the file at `path`, if it is open in an editor.
    pub(crate) fn document_of(&self, path: &Path, cx: &App) -> Option<Entity<Document>> {
        let file = self.open_files.iter().find(|file| file.path == path)?;
        // A tab that was closed may still be among them.
        let mut views = file.views.iter();
        views.find_map(|view| self.view_document(*view, cx))
    }
}

/// Replaces in an open file, as one undo step. Returns what was done, and the matches
/// replaced and skipped.
fn replace_in_document(
    document: &Entity<Document>,
    path: &Path,
    lines: &[(LineMatch, Vec<String>)],
    cx: &mut App,
) -> (Option<DocumentPart>, usize, usize) {
    let buffer = document.read(cx).buffer();
    let mut edits = Vec::new();
    let mut skipped = 0;
    for (found, replacements) in lines {
        if buffer.line_text(found.line).ok().as_deref() != Some(found.text.as_str()) {
            skipped += found.ranges.len();
            continue;
        }
        for (range, replacement) in found.ranges.iter().zip(replacements) {
            let offset = |column| buffer.point_to_offset(Point::new(found.line, column));
            if let (Ok(start), Ok(end)) = (offset(range.start), offset(range.end)) {
                edits.push((start..end, replacement.as_str()));
            }
        }
    }
    if edits.is_empty() {
        return (None, 0, skipped);
    }
    let places = (path.to_path_buf(), path.to_path_buf());
    let part = DocumentPart::make(document, places, &edits, cx);
    (part, edits.len(), skipped)
}

/// Replaces in a file that is not open: reads it, changes it and writes it back, the way
/// it was written. Returns what was done, and the matches replaced and skipped.
async fn replace_in_file(
    files: Arc<dyn Files>,
    keeper: Option<Keeper>,
    path: PathBuf,
    lines: Vec<(LineMatch, Vec<String>)>,
) -> Result<(Option<FilePart>, usize, usize), String> {
    let file = files.read_text(&path).await;
    let file = file.map_err(|error| error.to_string())?;
    let starts = line_starts(&file.text);
    let mut edits: Vec<(Range<usize>, &str)> = Vec::new();
    let mut skipped = 0;
    for (found, replacements) in &lines {
        let start = starts.get(found.line).copied();
        let end = start.map(|start| start + found.text.len());
        let unchanged = start.zip(end).is_some_and(|(start, end)| {
            let rest = file.text.get(end..).unwrap_or("x");
            file.text.get(start..end) == Some(found.text.as_str())
                && (rest.is_empty() || rest.starts_with(['\n', '\r']))
        });
        let Some(start) = start.filter(|_| unchanged) else {
            skipped += found.ranges.len();
            continue;
        };
        let ranges = found
            .ranges
            .iter()
            .map(|range| start + range.start..start + range.end);
        edits.extend(ranges.zip(replacements.iter().map(String::as_str)));
    }
    if edits.is_empty() {
        return Ok((None, 0, skipped));
    }
    let mut text = file.text.clone();
    // From the last: each leaves the ones before it where they were.
    for (range, replacement) in edits.iter().rev() {
        text.replace_range(range.clone(), replacement);
    }
    let written = files.write_text(&path, &text, file.format).await;
    written.map_err(|error| error.to_string())?;
    if let Some(keeper) = keeper {
        keeper.wrote(&path, &file.text, &text);
    }
    let replaced = edits.len();
    let part = FilePart::written(&path, file.text, text, file.format);
    Ok((Some(part), replaced, skipped))
}
