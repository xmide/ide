//! What is wrong in the user's file of run configurations (`user_run_configurations.rs`)
//! is marked in its editor, where it is: underlined as what a language server finds is,
//! and said when the pointer is on it.
//!
//! It is worked out from the text of the editor, when the file is opened and after every
//! edit, so the mark is there before the file is saved and goes as soon as it is right.
//! What is listed in the Run and Debug panel is still what the saved file says.

use std::path::{Path, PathBuf};

use gpui::{Context, EntityId};

use xm_lsp::PositionEncoding;

use crate::diagnostics::{Problem, ProblemPlace};
use crate::user_run_configurations::{USER_RUN_FILE, user_file_problem};
use crate::{Diagnostic, Workspace};

impl Workspace {
    /// The file shown in `view` was opened or edited: if it is the user's file of run
    /// configurations of the open folder, what is wrong in it is marked, or no longer.
    pub(crate) fn check_run_file(&mut self, view: EntityId, cx: &mut Context<Self>) {
        let of_view = |file: &&crate::file_tab::OpenFile| file.views.contains(&view);
        let Some(path) = self
            .open_files
            .iter()
            .find(of_view)
            .map(|it| it.path.clone())
        else {
            return;
        };
        let folder = self
            .project()
            .map(|it| it.entry(it.root()).path().to_path_buf());
        let Some(folder) = folder.filter(|folder| folder.join(USER_RUN_FILE) == path) else {
            return;
        };
        let Some(document) = self.view_document(view, cx) else {
            return;
        };
        let text = document.read(cx).buffer().text();
        let problem = user_file_problem(&text, &folder).map(|(range, message)| Diagnostic {
            range: crate::diagnostics::widened(&text, range),
            problem: Problem::error(message, "xmide"),
        });
        let problem = problem
            .filter(|it| !it.range.is_empty())
            .map(|it| (path, it));
        let encoding = PositionEncoding::Utf32;
        let start = problem.as_ref().map_or(0, |(_, it)| it.range.start);
        let place = (encoding.position(&text, start), encoding);
        if problem != self.run_file_problem || place != self.run_file_problem_place {
            self.run_file_problem_place = place;
            self.run_file_problem = problem;
            self.underline_diagnostics(cx);
        }
    }

    /// What is wrong in that file, for the list of problems: its path, where and what.
    /// Only while it is open, as only then it is looked at.
    pub(crate) fn listed_run_file_problem(&self) -> Option<(&Path, ProblemPlace, &Problem)> {
        let (path, found) = self.run_file_problem.as_ref()?;
        let is_open = self.open_files.iter().any(|file| file.path == *path);
        is_open.then_some((path, self.run_file_problem_place, &found.problem))
    }

    /// What is wrong in the file at `path`, if it is the user's file of run configurations.
    pub(crate) fn run_file_problem_of(&self, path: &std::path::Path) -> Option<Diagnostic> {
        let (its, problem) = self.run_file_problem.as_ref()?;
        (its == path).then(|| problem.clone())
    }
}

/// The file and what is wrong in it.
pub(crate) type RunFileProblem = Option<(PathBuf, Diagnostic)>;
