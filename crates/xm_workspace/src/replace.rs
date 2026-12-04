//! Replace in Files: making the Search panel's replacements in the files.
//!
//! A file open in an editor is changed through its document, as one undo step, and stays
//! unsaved like any edit. A file that is not open is read, changed and written back. Either
//! way a line is only changed if it still is what the search found: lines changed since are
//! left alone and counted as skipped.

use std::fmt;
use std::ops::Range;
use std::path::Path;

use gpui::{App, Context, Entity};
use xm_editor::Document;
use xm_project::{LineMatch, line_starts, read_text_file, write_text_file};
use xm_text::Point;

use crate::Workspace;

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
    /// Makes the replacements, file by file.
    pub(crate) fn apply_replacements(
        &mut self,
        files: Vec<FileReplacement>,
        cx: &mut Context<Self>,
    ) -> ReplaceReport {
        let mut report = ReplaceReport::default();
        let Some(project) = &self.project else {
            return report;
        };
        let root = project.entry(project.root()).path().to_path_buf();
        self.forget_closed_tabs(cx);
        for file in files {
            let path = root.join(&file.path);
            let (replaced, skipped) = match self.document_of(&path, cx) {
                Some(document) => replace_in_document(&document, &file.lines, cx),
                None => match replace_on_disk(&path, &file.lines) {
                    Ok((replaced, skipped)) => {
                        report.written += usize::from(replaced > 0);
                        (replaced, skipped)
                    }
                    Err(error) => {
                        report.failed.push(format!("{}: {error}.", file.path));
                        continue;
                    }
                },
            };
            report.replaced += replaced;
            report.files += usize::from(replaced > 0);
            report.skipped += skipped;
        }
        report
    }

    /// The document of the file at `path`, if it is open in an editor.
    fn document_of(&self, path: &Path, cx: &App) -> Option<Entity<Document>> {
        let file = self.open_files.iter().find(|file| file.path == path)?;
        let editor = self.editor_of(*file.views.first()?, cx)?;
        Some(editor.read(cx).document().clone())
    }
}

/// Replaces in an open file, as one undo step. Returns the matches replaced and skipped.
fn replace_in_document(
    document: &Entity<Document>,
    lines: &[(LineMatch, Vec<String>)],
    cx: &mut App,
) -> (usize, usize) {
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
    let replaced = edits.len();
    if replaced > 0 {
        document.update(cx, |document, cx| document.replace(&edits, cx));
    }
    (replaced, skipped)
}

/// Replaces in a file that is not open: reads it, changes it and writes it back, with the
/// line ending it had. Returns the matches replaced and skipped.
fn replace_on_disk(
    path: &Path,
    lines: &[(LineMatch, Vec<String>)],
) -> Result<(usize, usize), String> {
    let file = read_text_file(path).map_err(|error| error.to_string())?;
    let starts = line_starts(&file.text);
    let mut edits: Vec<(Range<usize>, &str)> = Vec::new();
    let mut skipped = 0;
    for (found, replacements) in lines {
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
        return Ok((0, skipped));
    }
    let mut text = file.text.clone();
    // From the last: each leaves the ones before it where they were.
    for (range, replacement) in edits.iter().rev() {
        text.replace_range(range.clone(), replacement);
    }
    write_text_file(path, &text, file.line_ending).map_err(|error| error.to_string())?;
    Ok((edits.len(), skipped))
}
