//! Go to Next Problem and Go to Previous Problem: the cursor goes from one error or warning
//! to another and what is wrong is said there, in the popup of the hover, as in VS Code.
//!
//! They go through the active file in the order of its text, from the cursor on, and then
//! through the other files with problems by path, around and around. Problems that start at
//! the same place are one stop: the popup says them all.

use std::path::PathBuf;

use gpui::{AnyView, Context, Window};

use crate::diagnostics::ProblemPlace;
use crate::{ListedProblem, Severity, Workspace};

impl Workspace {
    /// Shows the first problem after the cursor, or the last one before it.
    pub fn step_problem(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        // They must be where the text of the editor has them now.
        self.sync_documents(cx);
        let Some((path, place)) = self.next_problem(forward, cx) else {
            return;
        };
        if self.go_to_problem(&path, place, window, cx)
            && let Some(editor) = self.active_editor(cx)
        {
            editor.update(cx, |editor, cx| editor.ask_hover_at_cursor(cx));
        }
    }

    fn next_problem(&self, forward: bool, cx: &Context<Self>) -> Option<(PathBuf, ProblemPlace)> {
        let mut files = self.problems();
        for problems in files.values_mut() {
            problems.retain(|it| it.problem.severity <= Severity::Warning);
        }
        files.retain(|_, problems| !problems.is_empty());

        let view = self.area.pane.read(cx).active_view();
        let view = view.map(AnyView::entity_id);
        let mut open = self.open_files.iter();
        let active = open.find(|file| view.is_some_and(|view| file.views.contains(&view)));
        // As the problems name it, however its tab does.
        let active = active.map(|file| {
            let real = std::fs::canonicalize(&file.path);
            real.unwrap_or_else(|_| file.path.clone())
        });

        // Another one in the active file.
        let here = active.as_ref().and_then(|path| files.get(path.as_path()));
        if let (Some(path), Some(problems), Some(editor)) = (&active, here, self.active_editor(cx))
        {
            let editor = editor.read(cx);
            let (text, cursor) = (editor.buffer().text(), editor.selection().head());
            let places = problems.iter().map(|it| (it.offset_in(&text), it));
            let next = match forward {
                true => places
                    .filter(|(at, _)| *at > cursor)
                    .min_by_key(|(at, _)| *at),
                false => places
                    .filter(|(at, _)| *at < cursor)
                    .max_by_key(|(at, _)| *at),
            };
            if let Some((_, problem)) = next {
                return Some((path.clone(), problem.place()));
            }
        }

        // The first of the next file, or the last of the one before. After the last file
        // comes the first, which may be the active one again.
        let beyond = |path: &std::path::Path| match &active {
            Some(active) if forward => path > active.as_path(),
            Some(active) => path < active.as_path(),
            None => true,
        };
        let in_text = |it: &&ListedProblem| (it.order().1, it.order().2);
        let (path, problem) = if forward {
            let next = files.iter().find(|(path, _)| beyond(path));
            let (path, problems) = next.or_else(|| files.iter().next())?;
            (path, problems.iter().min_by_key(in_text)?)
        } else {
            let next = files.iter().rev().find(|(path, _)| beyond(path));
            let (path, problems) = next.or_else(|| files.iter().next_back())?;
            (path, problems.iter().max_by_key(in_text)?)
        };
        Some((path.to_path_buf(), problem.place()))
    }
}
