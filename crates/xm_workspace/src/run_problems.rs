//! The problems that runs wrote in their output (`problem_patterns.rs`), kept beside those
//! of the language servers (`diagnostics.rs`).
//!
//! What a run writes is read as it is printed, with the patterns for the projects its folder
//! is in. Its problems stay after it ends, and go with the run: when it is started again, or
//! another folder is opened. In a file that is open they follow its text, and are underlined
//! as any other.
//!
//! The same problem is listed once. A language server's is the one that stays, since it
//! knows more of it; of those of two runs, or that one run wrote twice (a file compiled for
//! two targets), the first.

use std::collections::BTreeMap;
use std::ops::Range;
use std::path::{Component, Path, PathBuf};

use gpui::{App, Context, Entity};
use xm_editor::{Change, Document};
use xm_lsp::lsp_types::{self, Position};
use xm_lsp::{PositionEncoding, difference};

use crate::diagnostics::{Diagnostic, ListedProblem, Place, Published, widened};
use crate::problem_patterns::{OutputReader, ProblemPatterns, Written};
use crate::{Problem, Workspace};

/// How the columns of what is written are counted, tabs as one.
const CHARACTERS: PositionEncoding = PositionEncoding::Utf32;

/// How many problems are kept of one run: nobody reads more.
const MAX_PROBLEMS: usize = 1000;

struct RunProblem {
    /// The run that wrote it, by its serial.
    run: u64,
    /// It said no column: it is somewhere in its line.
    whole_line: bool,
    found: Published,
    /// It in the text of its file, while that is open.
    in_text: Option<Diagnostic>,
}

impl RunProblem {
    fn new(run: u64, written: Written) -> Self {
        let start = Position::new(written.line, written.column.unwrap_or(0));
        let end = written
            .end
            .map(|(line, column)| Position::new(line, column));
        Self {
            run,
            whole_line: written.column.is_none(),
            found: Diagnostic {
                range: lsp_types::Range::new(start, end.unwrap_or(start).max(start)),
                problem: written.problem,
            },
            in_text: None,
        }
    }

    /// Puts it in `text`. Without an end it is the word it starts at.
    fn put_in(&mut self, text: &str) {
        let place = self.found.range;
        let mut start = CHARACTERS.offset(text, place.start);
        let mut end = CHARACTERS.offset(text, place.end).max(start);
        if self.whole_line {
            let line = text[start..].split('\n').next().unwrap_or_default();
            end = start + line.trim_end().len();
            start = end - line.trim().len();
        } else if start == end {
            let in_word = |c: char| c.is_alphanumeric() || c == '_';
            let rest = text[start..].find(|c| !in_word(c));
            end = rest.map_or(text.len(), |len| start + len);
        }
        self.in_text = Some(Diagnostic {
            range: widened(text, start..end),
            problem: self.found.problem.clone(),
        });
    }

    /// Whether it is `problem`, at `place`, to the user. A message can have more lines than
    /// the one that is written with the place.
    fn is(&self, problem: &Problem, place: &Place) -> bool {
        let here = match (place, &self.in_text) {
            (Place::InText(_, offset, _), Some(mine)) if self.whole_line => {
                mine.range.contains(offset)
            }
            (Place::InText(_, offset, _), Some(mine)) => mine.range.start == *offset,
            _ => {
                let (theirs, mine) = (place.position(), self.found.range.start);
                theirs.line == mine.line && (self.whole_line || theirs.character == mine.character)
            }
        };
        let mine = &self.found.problem;
        let first_line = |it: &Problem| it.message.lines().next().map(str::to_owned);
        here && mine.severity == problem.severity
            && (mine.code.is_some() && mine.code == problem.code
                || first_line(mine) == first_line(problem))
    }
}

/// An open file with problems of runs.
struct OpenText {
    /// The file's path as its tab has it.
    tab: PathBuf,
    /// The version of the document the text is of.
    seen: u64,
    text: String,
}

#[derive(Default)]
struct FileProblems {
    problems: Vec<RunProblem>,
    open: Option<OpenText>,
}

impl FileProblems {
    /// Brings them up to date with the text of the file, if it is open. Whether any may be
    /// elsewhere now.
    fn follow(&mut self, document: Option<(PathBuf, Entity<Document>)>, cx: &App) -> bool {
        let Some((tab, document)) = document else {
            self.problems.iter_mut().for_each(|it| it.in_text = None);
            return self.open.take().is_some();
        };
        let document = document.read(cx);
        let seen = document.version();
        if let Some(open) = &mut self.open
            && open.tab == tab
        {
            if open.seen == seen {
                return false;
            }
            open.seen = seen;
            let text = document.buffer().text();
            let Some((range, new)) = difference(&open.text, &text) else {
                return false;
            };
            let new_len = new.len();
            let change = Change { range, new_len };
            self.problems.retain_mut(|it| {
                it.in_text = it.in_text.take().and_then(|found| found.moved(&change));
                if let Some(found) = &it.in_text {
                    it.found = found.clone().published(&text, CHARACTERS);
                }
                it.in_text.is_some()
            });
            open.text = text;
            return true;
        }
        let text = document.buffer().text();
        self.problems.iter_mut().for_each(|it| it.put_in(&text));
        self.open = Some(OpenText { tab, seen, text });
        true
    }
}

/// By file, as the open folder is spelled.
#[derive(Default)]
pub(crate) struct RunProblems(BTreeMap<PathBuf, FileProblems>);

impl RunProblems {
    /// Adds to the problems of each file those that are not there yet.
    pub(crate) fn list_in<'a>(&'a self, files: &mut BTreeMap<&'a Path, Vec<ListedProblem<'a>>>) {
        for (path, file) in &self.0 {
            let listed = files.entry(path).or_default();
            for it in &file.problems {
                if !listed
                    .iter()
                    .any(|other| it.is(other.problem, &other.place))
                {
                    // In an open file as the servers' are, to be in order with them.
                    let place = match (&file.open, &it.in_text) {
                        (Some(open), Some(it)) => {
                            Place::InText(&open.text, it.range.start, CHARACTERS)
                        }
                        _ => Place::Published(it.found.range.start, CHARACTERS),
                    };
                    let problem = &it.found.problem;
                    listed.push(ListedProblem { problem, place });
                }
            }
        }
    }

    /// Adds to `diagnostics`, those of the open file whose tab has `path`, the ones that are
    /// not there yet.
    pub(crate) fn add_to(&self, path: &Path, diagnostics: &mut Vec<Diagnostic>) {
        let mut files = self.0.values();
        let of_tab = |file: &&FileProblems| file.open.as_ref().is_some_and(|it| it.tab == path);
        let Some(file) = files.find(of_tab) else {
            return;
        };
        let text = file.open.as_ref().map_or("", |open| &open.text);
        for it in &file.problems {
            let place = |range: &Range<usize>| Place::InText(text, range.start, CHARACTERS);
            let mut there = diagnostics.iter();
            if !there.any(|other| it.is(&other.problem, &place(&other.range))) {
                diagnostics.extend(it.in_text.clone());
            }
        }
    }

    /// The file whose tab has `path`, as it is called here.
    pub(crate) fn real_path(&self, path: &Path) -> Option<&Path> {
        let of_tab = |file: &FileProblems| file.open.as_ref().is_some_and(|it| it.tab == path);
        let mut files = self.0.iter();
        Some(files.find(|(_, file)| of_tab(file))?.0)
    }

    fn count_of(&self, run: u64) -> usize {
        let all = self.0.values().flat_map(|file| &file.problems);
        all.filter(|it| it.run == run).count()
    }
}

/// `path` without `.` and `..`, by its text alone.
fn plain(path: &Path) -> PathBuf {
    let mut plain = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                plain.pop();
            }
            part => plain.push(part),
        }
    }
    plain
}

impl Workspace {
    /// What reads the output of a program started in `folder`: with the patterns for the
    /// kinds of the projects it is in.
    pub(crate) fn output_reader(&self, folder: &Path, cx: &App) -> OutputReader {
        let (Some(project), Some(patterns)) = (&self.project, cx.try_global::<ProblemPatterns>())
        else {
            return OutputReader::default();
        };
        let open = project.entry(project.root()).path();
        let folder = plain(folder);
        let roots = self.project_roots();
        let around = roots
            .iter()
            .filter(|it| folder.starts_with(open.join(&it.path)));
        let around: Vec<_> = around.collect();
        let fits = |pattern: &&std::sync::Arc<crate::ProblemPattern>| {
            around.iter().any(|root| {
                *root.owner == *pattern.owner
                    && pattern.projects.iter().any(|it| **it == *root.kind)
            })
        };
        OutputReader::new(patterns.iter().filter(fits).cloned())
    }

    /// The run `serial`, started in `folder` for the project at `root`, wrote these.
    pub(crate) fn problems_written(
        &mut self,
        serial: u64,
        folder: &Path,
        root: &Path,
        written: Vec<Written>,
        cx: &mut Context<Self>,
    ) {
        if written.is_empty() {
            return;
        }
        let room = MAX_PROBLEMS.saturating_sub(self.run_problems.count_of(serial));
        for written in written.into_iter().take(room) {
            let Some(path) = self.written_file(&written.file, folder, root) else {
                continue;
            };
            let file = self.run_problems.0.entry(path).or_default();
            let mut problem = RunProblem::new(serial, written);
            if let Some(open) = &file.open {
                problem.put_in(&open.text);
            }
            file.problems.push(problem);
        }
        self.sync_run_problems(cx);
        self.underline_diagnostics(cx);
    }

    /// The file a program called `file`: from the folder it runs in or, as cargo says those
    /// of a workspace from inside one of its packages, from a folder above it in the
    /// project. `None` if there is none, which only the disk of this machine is asked about.
    fn written_file(&self, file: &str, folder: &Path, root: &Path) -> Option<PathBuf> {
        let file = Path::new(file.strip_prefix("file://").unwrap_or(file));
        if self.machine.is_some() {
            return Some(plain(&folder.join(file)));
        }
        let project = self.project.as_ref()?;
        let open = project.entry(project.root()).path();
        let above = folder.ancestors().skip(1);
        let above = above.take_while(|above| above.starts_with(root));
        let mut places = std::iter::once(folder).chain(above).map(|it| it.join(file));
        let found = plain(&places.find(|path| path.is_file())?);
        // As the open folder is spelled, if it is in it.
        match found.starts_with(open) {
            true => Some(found),
            false => std::fs::canonicalize(&found).ok(),
        }
    }

    /// Forgets the problems of the runs that are gone, and brings those of open files to
    /// where their text is now.
    pub(crate) fn sync_run_problems(&mut self, cx: &mut Context<Self>) {
        if self.run_problems.0.is_empty() {
            return;
        }
        let mut files = std::mem::take(&mut self.run_problems.0);
        let mut changed = false;
        for (path, file) in &mut files {
            let before = file.problems.len();
            let is_kept = |it: &RunProblem| self.runs.iter().any(|run| run.is_start(it.run));
            file.problems.retain(is_kept);
            changed |= file.problems.len() != before;
            changed |= file.follow(self.open_text_file(path, cx), cx);
        }
        files.retain(|_, file| !file.problems.is_empty());
        self.run_problems.0 = files;
        if changed {
            self.underline_diagnostics(cx);
        }
    }

    /// The open file at `path`, however its tab spells it, with its text.
    fn open_text_file(&self, path: &Path, cx: &App) -> Option<(PathBuf, Entity<Document>)> {
        let is_it = |tab: &Path| {
            tab == path
                || self.machine.is_none()
                    && tab.file_name() == path.file_name()
                    && std::fs::canonicalize(tab).is_ok_and(|real| real == path)
        };
        let file = self.open_files.iter().find(|file| is_it(&file.path))?;
        let document = self.view_document(*file.views.first()?, cx)?;
        Some((file.path.clone(), document))
    }
}
