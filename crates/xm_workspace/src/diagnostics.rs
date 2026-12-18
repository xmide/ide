//! The problems language servers find: kept, counted and shown under the text.
//!
//! A server publishes the diagnostics of one file at a time, all of them each time. For a
//! file that is open they are kept with the document the server was told of
//! ([`OpenDocument`](crate::document_sync::OpenDocument)), as ranges of its text that move
//! with every edit until the server publishes again; the file's editors underline them in
//! the colour of their severity. For every file, open or not, the errors and warnings are
//! counted, and the status bar shows the sum for the folder.

use std::ops::Range;
use std::path::Path;

use gpui::{Context, SharedString};
use xm_editor::{Change, Underline};
use xm_lsp::PositionEncoding;
use xm_lsp::lsp_types::{DiagnosticSeverity, PublishDiagnosticsParams};

use crate::Workspace;

/// How bad a problem is, from the worst.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Error,
    Warning,
    Information,
    Hint,
}

/// A problem a language server found in an open file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    /// Where, in bytes of the file's text as it is now. Never empty.
    pub range: Range<usize>,
    pub severity: Severity,
    pub message: String,
    /// What found it (`rustc`, `clippy`), if the server says.
    pub source: Option<String>,
}

impl Diagnostic {
    /// The diagnostic after `change` was made to the text. `None` if nothing is left of
    /// its text.
    pub(crate) fn moved(mut self, change: &Change) -> Option<Self> {
        self.range = change.moved(self.range.start)..change.moved(self.range.end);
        (!self.range.is_empty()).then_some(self)
    }
}

/// A range the server gave as nothing (the end of a line, a missing token) is one character
/// wide, so there is something to underline: the next one, or the one before at the end of
/// a line.
pub(crate) fn widened(text: &str, range: Range<usize>) -> Range<usize> {
    if !range.is_empty() {
        return range;
    }
    let at = range.start;
    let next = text[at..].chars().next().filter(|next| *next != '\n');
    let before = text[..at]
        .chars()
        .next_back()
        .filter(|before| *before != '\n');
    match (next, before) {
        (Some(next), _) => at..at + next.len_utf8(),
        (None, Some(before)) => at - before.len_utf8()..at,
        (None, None) => range,
    }
}

impl Workspace {
    /// A server published the diagnostics of a file. They replace the ones it published
    /// for that file before. Diagnostics for a version of an open document that is not the
    /// one the server was last sent are dropped: newer ones are on their way.
    pub(crate) fn diagnostics_published(
        &mut self,
        serial: u64,
        params: serde_json::Value,
        cx: &mut Context<Self>,
    ) {
        let Ok(params) = serde_json::from_value::<PublishDiagnosticsParams>(params) else {
            return;
        };
        let is_it = |running: &&mut crate::language_servers::Running| running.serial == serial;
        let Some(running) = self.language_servers.iter_mut().find(is_it) else {
            return;
        };
        let Some(server) = &running.server else {
            return;
        };
        let is_open =
            |open: &&mut crate::document_sync::OpenDocument| open.synced.uri() == &params.uri;
        let open = running.documents.iter_mut().find(is_open);
        let version = open.as_ref().map(|open| open.synced.version());
        if params.version.is_some() && version.is_some() && params.version != version {
            return;
        }

        // A diagnostic without a severity is for the client to rate: an error.
        let severity = |diagnostic: &xm_lsp::lsp_types::Diagnostic| match diagnostic.severity {
            Some(DiagnosticSeverity::WARNING) => Severity::Warning,
            Some(DiagnosticSeverity::INFORMATION) => Severity::Information,
            Some(DiagnosticSeverity::HINT) => Severity::Hint,
            _ => Severity::Error,
        };
        let count = |wanted: Severity| {
            let has = |diagnostic: &&xm_lsp::lsp_types::Diagnostic| severity(diagnostic) == wanted;
            params.diagnostics.iter().filter(has).count()
        };
        let uri = params.uri.as_str().to_owned();
        match (count(Severity::Error), count(Severity::Warning)) {
            (0, 0) => running.problems.remove(&uri),
            counts => running.problems.insert(uri, counts),
        };

        if let Some(open) = open {
            let capabilities = server.capabilities();
            let encoding = capabilities
                .map(PositionEncoding::chosen)
                .unwrap_or_default();
            let text = open.synced.text();
            let diagnostic = |diagnostic: &xm_lsp::lsp_types::Diagnostic| {
                let start = encoding.offset(text, diagnostic.range.start);
                let end = encoding.offset(text, diagnostic.range.end);
                let range = widened(text, start..end.max(start));
                (!range.is_empty()).then(|| Diagnostic {
                    range,
                    severity: severity(diagnostic),
                    message: diagnostic.message.clone(),
                    source: diagnostic.source.clone(),
                })
            };
            open.diagnostics = params.diagnostics.iter().filter_map(diagnostic).collect();
            self.underline_diagnostics(cx);
        }
        cx.notify();
    }

    /// The diagnostics of the open file at `path`, from all its servers, in the order of
    /// the text; with them, what the IDE itself finds wrong in a file of its own
    /// (`run_file_marks.rs`).
    pub fn diagnostics_of(&self, path: &Path) -> Vec<Diagnostic> {
        let documents = self
            .language_servers
            .iter()
            .flat_map(|running| &running.documents);
        let of_file = documents.filter(|open| open.path == path);
        let mut diagnostics: Vec<Diagnostic> = of_file
            .flat_map(|open| open.diagnostics.iter().cloned())
            .collect();
        diagnostics.extend(self.run_file_problem_of(path));
        diagnostics.sort_by_key(|diagnostic| (diagnostic.range.start, diagnostic.severity));
        diagnostics
    }

    /// How many errors and warnings the language servers of this window report, in all the
    /// files they looked at.
    pub fn problem_counts(&self) -> (usize, usize) {
        let counts = self
            .language_servers
            .iter()
            .flat_map(|running| running.problems.values());
        counts.fold((0, 0), |sum, counts| (sum.0 + counts.0, sum.1 + counts.1))
    }

    /// What the status bar says of the problems: nothing while no language server runs.
    pub(crate) fn problems_status(&self) -> Option<SharedString> {
        let (errors, warnings) = self.problem_counts();
        let running = !self.language_servers.is_empty();
        running.then(|| format!("Errors: {errors}  Warnings: {warnings}").into())
    }

    /// Gives every editor of an open file the underlines of the file's diagnostics as they
    /// are now: none, for a file without any.
    pub(crate) fn underline_diagnostics(&mut self, cx: &mut Context<Self>) {
        let colors = xm_theme::colors(cx);
        let color = |severity: Severity| match severity {
            Severity::Error => colors.notification_error,
            Severity::Warning => colors.notification_warning,
            Severity::Information | Severity::Hint => colors.notification_info,
        };
        let mut lined = Vec::new();
        for file in &self.open_files {
            let diagnostics = self.diagnostics_of(&file.path);
            let underline = |diagnostic: Diagnostic| Underline {
                range: diagnostic.range,
                color: color(diagnostic.severity),
            };
            let underlines: Vec<Underline> = diagnostics.into_iter().map(underline).collect();
            let editors = file
                .views
                .iter()
                .filter_map(|view| self.editor_of(*view, cx));
            lined.extend(editors.map(|editor| (editor, underlines.clone())));
        }
        for (editor, underlines) in lined {
            editor.update(cx, |editor, cx| editor.set_underlines(underlines, cx));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_diagnostic_follows_the_edits_around_it() {
        let diagnostic = |range: Range<usize>| Diagnostic {
            range,
            severity: Severity::Error,
            message: "wrong".into(),
            source: None,
        };
        let moved = |range: Range<usize>, change: Change| {
            diagnostic(range).moved(&change).map(|moved| moved.range)
        };
        let change = |range: Range<usize>, new_len: usize| Change { range, new_len };
        // Typing before it pushes it, after it leaves it, inside it stretches it.
        assert_eq!(moved(10..14, change(2..2, 3)), Some(13..17));
        assert_eq!(moved(10..14, change(20..22, 0)), Some(10..14));
        assert_eq!(moved(10..14, change(12..12, 1)), Some(10..15));
        // Deleting part of it shortens it; all of it, and it is gone.
        assert_eq!(moved(10..14, change(8..12, 0)), Some(8..10));
        assert_eq!(moved(10..14, change(9..15, 0)), None);
        assert_eq!(moved(10..14, change(10..14, 0)), None);
        // What is typed over exactly its text takes its place.
        assert_eq!(moved(10..14, change(10..14, 2)), Some(10..12));
    }

    #[test]
    fn an_empty_range_is_given_a_character() {
        let text = "ab\n\nçd";
        assert_eq!(widened(text, 0..1), 0..1);
        assert_eq!(widened(text, 1..1), 1..2);
        // At the end of a line: the character before. On an empty line: nothing to show.
        assert_eq!(widened(text, 2..2), 1..2);
        assert_eq!(widened(text, 3..3), 3..3);
        assert_eq!(widened(text, 4..4), 4..6);
        assert_eq!(widened(text, 7..7), 6..7);
        assert_eq!(widened("", 0..0), 0..0);
    }
}
