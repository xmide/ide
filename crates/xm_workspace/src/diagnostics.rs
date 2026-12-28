//! The problems language servers find: kept, counted and shown under the text.
//!
//! A server publishes the diagnostics of one file at a time, all of them each time. They are
//! kept whole for every file, open or not. For a file that is open they are with the
//! document the server was told of ([`OpenDocument`](crate::document_sync::OpenDocument)),
//! as ranges of its text that move with every edit until the server publishes again; the
//! file's editors underline them in the colour of their severity. For any other file they
//! are with the server, at the lines and characters it gave, and in the text of its tab if
//! it has one (`untold_files.rs`). A document that opens or closes takes them from one place
//! to the other. What a server only says when asked is kept beside what it published
//! (`asked_diagnostics.rs`, `asked_project.rs`). [`Workspace::problems`] gives them all by
//! file, and the status bar counts them.

use std::collections::BTreeMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::Context;
use xm_editor::{Change, Underline};
use xm_lsp::lsp_types::{
    self, DiagnosticRelatedInformation, DiagnosticSeverity, DiagnosticTag, NumberOrString,
    Position, PublishDiagnosticsParams,
};
use xm_lsp::{LanguageServer, PositionEncoding, file_path};

use crate::Workspace;
use crate::language_servers::Running;
use crate::untold_files::UntoldFile;

/// How bad a problem is, from the worst.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Error,
    Warning,
    Information,
    Hint,
}

/// What is said of a problem, wherever it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub severity: Severity,
    pub message: String,
    /// What found it (`rustc`, `clippy`), if the server says.
    pub source: Option<String>,
    /// Its name or number for what found it (`E0308`).
    pub code: Option<String>,
    /// The address of a page about the code.
    pub code_link: Option<String>,
    /// Whether it is about code that is not needed, or deprecated.
    pub tags: Vec<DiagnosticTag>,
    /// Other places that have to do with it, each with what is said there.
    pub related: Vec<DiagnosticRelatedInformation>,
    /// The diagnostic as a language server gave it, which is how the server is given it
    /// back ([`Diagnostic::given_back`]). `None` for a problem no server found.
    pub(crate) given: Option<Arc<lsp_types::Diagnostic>>,
}

impl Problem {
    /// An error that `source` found, with nothing more to say than `message`.
    pub(crate) fn error(message: String, source: &str) -> Self {
        Self {
            severity: Severity::Error,
            message,
            source: Some(source.to_owned()),
            code: None,
            code_link: None,
            tags: Vec::new(),
            related: Vec::new(),
            given: None,
        }
    }

    /// Whether it is a hint that code is not needed or deprecated: how that code is drawn
    /// says it all.
    pub(crate) fn is_shown_by_its_tag(&self) -> bool {
        let drawn = [DiagnosticTag::UNNECESSARY, DiagnosticTag::DEPRECATED];
        self.severity == Severity::Hint && drawn.iter().any(|tag| self.tags.contains(tag))
    }
}

/// A problem and where it is: in bytes of the text of an open file as it is now, or, as
/// [`Published`], in the lines and characters of the server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic<R = Range<usize>> {
    pub range: R,
    pub problem: Problem,
}

/// A problem of a file its server was not told is open.
pub(crate) type Published = Diagnostic<lsp_types::Range>;

impl Published {
    pub(crate) fn new(given: lsp_types::Diagnostic) -> Self {
        let whole = Arc::new(given.clone());
        let severity = match given.severity {
            Some(DiagnosticSeverity::WARNING) => Severity::Warning,
            Some(DiagnosticSeverity::INFORMATION) => Severity::Information,
            Some(DiagnosticSeverity::HINT) => Severity::Hint,
            // One without a severity is for the client to rate: an error.
            _ => Severity::Error,
        };
        let code = given.code.map(|code| match code {
            NumberOrString::Number(number) => number.to_string(),
            NumberOrString::String(name) => name,
        });
        Self {
            range: given.range,
            problem: Problem {
                severity,
                message: given.message,
                source: given.source,
                code,
                code_link: given.code_description.map(|about| about.href.to_string()),
                tags: given.tags.unwrap_or_default(),
                related: given.related_information.unwrap_or_default(),
                given: Some(whole),
            },
        }
    }

    /// The problem in `text`, that of its file. A place the text does not have is the
    /// nearest one it has; the range is only empty if there is no character to give it.
    pub(crate) fn in_text(self, text: &str, encoding: PositionEncoding) -> Diagnostic {
        let start = encoding.offset(text, self.range.start);
        let end = encoding.offset(text, self.range.end);
        Diagnostic {
            range: widened(text, start..end.max(start)),
            problem: self.problem,
        }
    }
}

impl<R: PartialEq> Diagnostic<R> {
    /// Whether they are one problem to the user: as bad, in the same place, and of the same
    /// code or with the same words. rust-analyzer finds some of what `rustc` does and says it
    /// in its own words: published, it leaves its own out, but not when it is asked.
    pub(crate) fn is_the_same_as(&self, other: &Self) -> bool {
        let (one, two) = (&self.problem, &other.problem);
        let same_code = one.code.is_some() && one.code == two.code;
        self.range == other.range
            && one.severity == two.severity
            && (same_code || one.message == two.message)
    }
}

impl Diagnostic {
    /// The diagnostic after `change` was made to the text. `None` if nothing is left of
    /// its text.
    pub(crate) fn moved(mut self, change: &Change) -> Option<Self> {
        let had_text = !self.range.is_empty();
        self.range = change.moved(self.range.start)..change.moved(self.range.end);
        (!had_text || !self.range.is_empty()).then_some(self)
    }

    /// The diagnostic as its server gave it, for the server to know it again when it is
    /// asked what can be done about it, where it is now in `text`: at the lines and
    /// characters it was given with, if that is still its place. `None` for a problem no
    /// server found.
    pub(crate) fn given_back(
        &self,
        text: &str,
        encoding: PositionEncoding,
    ) -> Option<lsp_types::Diagnostic> {
        let mut given = lsp_types::Diagnostic::clone(self.problem.given.as_ref()?);
        let offset = |position| encoding.offset(text, position);
        let (start, end) = (offset(given.range.start), offset(given.range.end));
        // An empty range was given a character to be drawn on, which the server knows
        // nothing of.
        if widened(text, start..end.max(start)) != self.range {
            let position = |offset| encoding.position(text, offset);
            given.range =
                lsp_types::Range::new(position(self.range.start), position(self.range.end));
        }
        Some(given)
    }

    /// The problem by lines and characters of `text`, as its server counts them.
    pub(crate) fn published(self, text: &str, encoding: PositionEncoding) -> Published {
        let position = |offset| encoding.position(text, offset);
        Diagnostic {
            range: lsp_types::Range::new(position(self.range.start), position(self.range.end)),
            problem: self.problem,
        }
    }
}

/// One of the problems [`Workspace::problems`] lists.
#[derive(Clone, Copy, Debug)]
pub struct ListedProblem<'a> {
    pub problem: &'a Problem,
    pub(crate) place: Place<'a>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Place<'a> {
    /// The byte of the text of an open file.
    InText(&'a str, usize, PositionEncoding),
    Published(Position, PositionEncoding),
}

impl Place<'_> {
    pub(crate) fn position(&self) -> Position {
        match self {
            Self::InText(text, offset, encoding) => encoding.position(text, *offset),
            Self::Published(position, _) => *position,
        }
    }
}

/// A line and a character, from zero, and how characters are counted there.
pub(crate) type ProblemPlace = (Position, PositionEncoding);

impl ListedProblem<'_> {
    /// The line and character it starts at, from zero, in the units of its server. In an
    /// open file the lines are counted now, so ask only for what is shown.
    pub fn start(&self) -> Position {
        self.place().0
    }

    pub(crate) fn place(&self) -> ProblemPlace {
        let (Place::InText(_, _, encoding) | Place::Published(_, encoding)) = self.place;
        (self.place.position(), encoding)
    }

    /// The byte of `text`, that of its file as it is now, it starts at.
    pub(crate) fn offset_in(&self, text: &str) -> usize {
        match self.place {
            Place::InText(_, offset, _) => offset,
            Place::Published(position, encoding) => encoding.offset(text, position),
        }
    }

    /// What puts the problems of a file in order: the worst first, then as they are in the
    /// text. Unlike [`start`](Self::start) it does not count lines.
    pub(crate) fn order(&self) -> (Severity, usize, u32) {
        let (first, second) = match self.place {
            Place::InText(_, offset, _) => (offset, 0),
            Place::Published(at, _) => (at.line as usize, at.character),
        };
        (self.problem.severity, first, second)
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

/// Those of `found` that are not in `said` already.
fn not_in<'a, R: PartialEq>(
    said: &'a [Diagnostic<R>],
    found: &'a [Diagnostic<R>],
) -> impl Iterator<Item = &'a Diagnostic<R>> {
    let is_said = |it: &Diagnostic<R>| said.iter().any(|other| other.is_the_same_as(it));
    found.iter().filter(move |it| !is_said(it))
}

/// What `running` finds wrong in each file it was not told is open: what it published, and
/// what it answered, this with what it published of the same file.
fn untold_of(
    running: &Running,
) -> impl Iterator<Item = ((&PathBuf, &UntoldFile), Option<&UntoldFile>)> {
    let published = running.problems.iter().map(|file| (file, None));
    let answered = running.found_in_project();
    published.chain(answered.map(|file| (file, running.problems.get(file.0))))
}

/// How `server` counts characters.
pub(crate) fn encoding_of(server: &LanguageServer) -> PositionEncoding {
    let capabilities = server.capabilities();
    capabilities
        .map(PositionEncoding::chosen)
        .unwrap_or_default()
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
        // A problem is of a file: what has no path is nowhere to be shown.
        let Some(path) = file_path(&params.uri) else {
            return;
        };
        let mut documents = running.documents.iter_mut();
        let open = documents.find(|open| open.real_path == path);
        let version = open.as_ref().map(|open| open.synced.version());
        if params.version.is_some() && version.is_some() && params.version != version {
            return;
        }

        let published = params.diagnostics.into_iter().map(Published::new);
        if let Some(open) = open {
            let encoding = encoding_of(server);
            let text = open.synced.text();
            open.diagnostics = published.map(|it| it.in_text(text, encoding)).collect();
            open.is_judged = true;
            open.is_outdated = false;
            self.underline_diagnostics(cx);
        } else {
            let published: Vec<Published> = published.collect();
            let known = running.problems.get(&path);
            // The same again says nothing new: they stay where the edits took them.
            if known.is_some_and(|known| known.published == published) {
                return;
            }
            let known = match published.is_empty() {
                true => running.problems.remove(&path),
                false => running.problems.insert(path, published.into()),
            };
            let was_shown = known.is_some_and(|known| known.in_tab.is_some());
            if self.sync_untold_files(cx) || was_shown {
                self.underline_diagnostics(cx);
            }
        }
        cx.notify();
    }

    /// The diagnostics of the open file at `path`, from all its servers, in the order of
    /// the text; with them, what the IDE itself finds wrong in a file of its own
    /// (`run_file_marks.rs`) and what runs wrote (`run_problems.rs`). The range of one with no text to be shown on is empty.
    pub fn diagnostics_of(&self, path: &Path) -> Vec<Diagnostic> {
        let documents = self
            .language_servers
            .iter()
            .flat_map(|running| &running.documents);
        let of_file = documents.filter(|open| open.path == path);
        let mut diagnostics: Vec<Diagnostic> =
            of_file.flat_map(|open| open.problems()).cloned().collect();
        for running in &self.language_servers {
            for (file, said) in untold_of(running) {
                if let Some(tab) = file.1.in_tab.as_ref().filter(|it| it.tab == path) {
                    let said = said.and_then(|it| it.in_tab.as_ref());
                    let said = said.map_or(&[][..], |it| &it.diagnostics);
                    diagnostics.extend(not_in(said, &tab.diagnostics).cloned());
                }
            }
        }
        diagnostics.extend(self.run_file_problem_of(path));
        self.run_problems.add_to(path, &mut diagnostics);
        diagnostics.sort_by_key(|diagnostic| (diagnostic.range.start, diagnostic.problem.severity));
        diagnostics
    }

    /// The problems the language servers of this window report, in all the files they
    /// looked at, what the IDE itself finds in a file of its own that is open, and what the
    /// runs wrote that no server says (`run_problems.rs`), by file:
    /// the path in the open folder as that folder really is. Those of a file are in the
    /// order they were given.
    pub fn problems(&self) -> BTreeMap<&Path, Vec<ListedProblem<'_>>> {
        let mut files: BTreeMap<&Path, Vec<ListedProblem<'_>>> = BTreeMap::new();
        if let Some((path, place, problem)) = self.listed_run_file_problem() {
            let place = Place::Published(place.0, place.1);
            files.insert(path, vec![ListedProblem { problem, place }]);
        }
        for running in &self.language_servers {
            // Without a server it has no problems.
            let Some(server) = &running.server else {
                continue;
            };
            let encoding = encoding_of(server);
            for ((path, untold), said) in untold_of(running) {
                if let Some(open) = &untold.in_tab {
                    let listed = |it| {
                        let Diagnostic { range, problem }: &Diagnostic = it;
                        let place = Place::InText(&open.text, range.start, encoding);
                        ListedProblem { problem, place }
                    };
                    if !open.diagnostics.is_empty() {
                        let said = said.and_then(|it| it.in_tab.as_ref());
                        let said = said.map_or(&[][..], |it| &it.diagnostics);
                        let file = files.entry(path).or_default();
                        file.extend(not_in(said, &open.diagnostics).map(listed));
                    }
                    continue;
                }
                let listed = |it| {
                    let Diagnostic { range, problem }: &Published = it;
                    let place = Place::Published(range.start, encoding);
                    ListedProblem { problem, place }
                };
                let file = files.entry(path).or_default();
                let said = said.map_or(&[][..], |it| &it.published);
                file.extend(not_in(said, &untold.published).map(listed));
            }
            for open in running.documents.iter() {
                let mut problems = open.problems().peekable();
                if problems.peek().is_none() {
                    continue;
                }
                let listed = |it| {
                    let Diagnostic { range, problem }: &Diagnostic = it;
                    let place = Place::InText(open.synced.text(), range.start, encoding);
                    ListedProblem { problem, place }
                };
                let file = files.entry(&open.real_path).or_default();
                file.extend(problems.map(listed));
            }
        }
        self.run_problems.list_in(&mut files);
        files
    }

    /// How many of the [`problems`](Self::problems) are errors, and how many warnings.
    pub fn problem_counts(&self) -> (usize, usize) {
        let problems = self.problems();
        let severities = problems.values().flatten().map(|it| it.problem.severity);
        severities.fold((0, 0), |(errors, warnings), severity| match severity {
            Severity::Error => (errors + 1, warnings),
            Severity::Warning => (errors, warnings + 1),
            Severity::Information | Severity::Hint => (errors, warnings),
        })
    }

    /// The errors and warnings the status bar shows: nothing while there are none and no
    /// language server runs.
    pub(crate) fn problems_status(&self) -> Option<(usize, usize)> {
        let counts = self.problem_counts();
        (!self.language_servers.is_empty() || counts != (0, 0)).then_some(counts)
    }

    /// Gives every editor of an open file the underlines of the file's diagnostics as they
    /// are now: none, for a file without any. Code that is not needed is faded as well, and
    /// deprecated code struck through; a hint that says so is shown by that alone. The
    /// messages after the lines are brought up to date with them.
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
                color: color(diagnostic.problem.severity),
            };
            let tagged = |tag: DiagnosticTag| -> Vec<Range<usize>> {
                let tagged = diagnostics
                    .iter()
                    .filter(|it| it.problem.tags.contains(&tag));
                tagged.map(|it| it.range.clone()).collect()
            };
            let faded = tagged(DiagnosticTag::UNNECESSARY);
            let struck = tagged(DiagnosticTag::DEPRECATED);
            let shown = |it: &Diagnostic| !it.range.is_empty() && !it.problem.is_shown_by_its_tag();
            let diagnostics = diagnostics.into_iter().filter(shown);
            let underlines: Vec<Underline> = diagnostics.map(underline).collect();
            let editors = file
                .views
                .iter()
                .filter_map(|view| self.editor_of(*view, cx));
            let marks = (underlines, faded, struck);
            lined.extend(editors.map(|editor| (editor, marks.clone())));
        }
        for (editor, (underlines, faded, struck)) in lined {
            editor.update(cx, |editor, cx| {
                editor.set_underlines(underlines, cx);
                editor.set_faded(faded, cx);
                editor.set_struck(struck, cx);
            });
        }
        self.show_line_messages(cx);
        self.look_again_for_quick_fixes(cx);
        // The list and the counts of the problems too.
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_diagnostic_follows_the_edits_around_it() {
        let diagnostic = |range: Range<usize>| Diagnostic {
            range,
            problem: Problem::error("wrong".into(), "test"),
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
        // One that had no text from the start (an empty file) is not gone for that.
        assert_eq!(moved(0..0, change(0..0, 3)), Some(0..0));
    }

    #[test]
    fn a_problem_is_the_same_by_its_place_and_its_code_or_words() {
        let found = |start: usize, message: &str, code: Option<&str>, source: &str| {
            let mut problem = Problem::error(message.into(), source);
            problem.code = code.map(Into::into);
            let range = start..9;
            Diagnostic { range, problem }
        };
        let rustc = found(3, "mismatched types", Some("E0308"), "rustc");
        let same = |other: Diagnostic| rustc.is_the_same_as(&other);
        assert!(same(found(
            3,
            "expected u32",
            Some("E0308"),
            "rust-analyzer"
        )));
        assert!(same(found(3, "mismatched types", None, "rust-analyzer")));
        assert!(!same(found(3, "expected u32", Some("E0425"), "rustc")));
        assert!(!same(found(4, "mismatched types", Some("E0308"), "rustc")));
        let mut hint = rustc.clone();
        hint.problem.severity = Severity::Hint;
        assert!(!same(hint));
        // Two without a code do not have the same one.
        let bare = found(3, "one", None, "rustc");
        assert!(!bare.is_the_same_as(&found(3, "two", None, "rustc")));
    }

    #[test]
    fn a_server_is_given_its_diagnostic_back_where_it_is_now() {
        let given = serde_json::json!({
            "range": {"start": {"line": 1, "character": 2}, "end": {"line": 1, "character": 2}},
            "code": 308,
            "message": "missing",
            "data": {"fix": [1, 2]},
        });
        let given: lsp_types::Diagnostic = serde_json::from_value(given).unwrap();
        let encoding = PositionEncoding::Utf16;
        let text = "é\nab\n";
        let found = Published::new(given.clone()).in_text(text, encoding);
        // It is drawn on a character, and given back as it came: with its code as a
        // number and what the server put in it for itself.
        assert_eq!(found.range, 4..5);
        assert_eq!(found.given_back(text, encoding), Some(given.clone()));
        // After a line is typed above it, it is where its text went.
        let change = Change {
            range: 0..0,
            new_len: 2,
        };
        let moved = found.moved(&change).unwrap();
        let back = moved.given_back("x\né\nab\n", encoding).unwrap();
        let position = |line, character| Position { line, character };
        let there = lsp_types::Range::new(position(2, 1), position(2, 2));
        assert_eq!((back.range, &back.data), (there, &given.data));
        // What no server found is not a server's to be given.
        let own = Diagnostic {
            range: 0..1,
            problem: Problem::error("wrong".into(), "test"),
        };
        assert_eq!(own.given_back(text, encoding), None);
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
