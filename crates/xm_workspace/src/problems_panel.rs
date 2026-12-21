//! The Problems panel of the bottom dock: what is wrong in the files of the folder, as a
//! tree of files with their problems under them, as in VS Code.
//!
//! What it lists is [`Workspace::problems`], worked out again whenever the workspace
//! changes: the files with errors first, and the errors of a file before the rest. Hints are
//! left out, as VS Code does: they are underlined, but are nothing to be put right. The
//! panel itself only remembers the files the user closed and the row they are on. That row
//! is known by its problem, not by its place in the list, so it is still the same one when
//! servers publish again and rows come and go around it.
//!
//! A click on a problem shows it in its file, and Enter does and goes there; on a file, they
//! close or open it. Up and Down walk the rows, Left and Right close and open a file.

use std::collections::HashSet;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui::{
    AnyElement, AnyView, App, ClickEvent, Context, FocusHandle, Hsla, KeyDownEvent, MouseButton,
    ScrollStrategy, SharedString, Subscription, UniformListScrollHandle, WeakEntity, Window, div,
    prelude::*, px, uniform_list,
};
use xm_icons::{Icon, icon};
use xm_text::Selection;
use xm_theme::ThemeColors;

use crate::diagnostics::ProblemPlace;
use crate::rail::render_badge;
use crate::{ListedProblem, Problem, Severity, Workspace};

/// A row of the panel: a file, or the problem at an index of its list in
/// [`Workspace::problems`].
#[derive(Clone, Debug, PartialEq, Eq)]
struct Row {
    path: Rc<Path>,
    problem: Option<usize>,
}

/// The row the user is on.
struct Selected {
    /// Where it was in the list: what takes its place when it goes is selected instead.
    index: usize,
    path: Rc<Path>,
    /// The problem and the line it was on, unless it is the row of the file.
    problem: Option<(Problem, u32)>,
}

pub struct ProblemsPanel {
    workspace: WeakEntity<Workspace>,
    /// The files whose problems the user does not want to see.
    closed: HashSet<PathBuf>,
    selected: Option<Selected>,
    scroll_handle: UniformListScrollHandle,
    focus_handle: FocusHandle,
    _changed: Option<Subscription>,
}

/// The drawing and the colour a severity has, here and in the status bar.
pub(crate) fn severity_icon(severity: Severity, colors: &ThemeColors) -> (Icon, Hsla) {
    match severity {
        Severity::Error => (Icon::CircleX, colors.notification_error),
        Severity::Warning => (Icon::TriangleAlert, colors.notification_warning),
        Severity::Information | Severity::Hint => (Icon::Info, colors.notification_info),
    }
}

impl ProblemsPanel {
    /// The id the panel is registered under.
    pub const ID: &'static str = "problems";

    /// What to give [`SidePanelRegistry::register`](crate::SidePanelRegistry::register).
    pub fn build() -> impl Fn(WeakEntity<Workspace>, &mut Window, &mut App) -> AnyView + 'static {
        |workspace, _window, cx| {
            cx.new(|cx| {
                let changed = workspace.upgrade();
                let changed = changed.map(|it| cx.observe(&it, |_, _, cx| cx.notify()));
                Self {
                    workspace,
                    closed: HashSet::new(),
                    selected: None,
                    scroll_handle: UniformListScrollHandle::new(),
                    focus_handle: cx.focus_handle(),
                    _changed: changed,
                }
            })
            .into()
        }
    }

    /// What to give [`SidePanelRegistry::set_focus`](crate::SidePanelRegistry::set_focus).
    pub fn focus() -> impl Fn(&AnyView, &mut Window, &mut App) + 'static {
        |view, window, cx| {
            if let Ok(panel) = view.clone().downcast::<Self>() {
                window.focus(&panel.read(cx).focus_handle);
            }
        }
    }

    /// The rows, without what they say, which is only looked up for those on screen.
    fn rows(&self, cx: &App) -> Vec<Row> {
        let Some(workspace) = self.workspace.upgrade() else {
            return Vec::new();
        };
        let mut files = Vec::new();
        for (path, problems) in workspace.read(cx).problems() {
            let mut order: Vec<usize> = (0..problems.len())
                .filter(|index| problems[*index].problem.severity != Severity::Hint)
                .collect();
            order.sort_by_key(|index| problems[*index].order());
            if let Some(worst) = order.first().map(|index| problems[*index].problem.severity) {
                files.push((worst, path.to_path_buf(), order));
            }
        }
        // They come by path, and stay so among those that are as bad.
        files.sort_by_key(|(worst, ..)| *worst);
        let mut rows = Vec::new();
        for (_, path, order) in files {
            let is_open = !self.closed.contains(&path);
            let path: Rc<Path> = path.into();
            let row = |problem| Row {
                path: path.clone(),
                problem,
            };
            rows.push(row(None));
            if is_open {
                rows.extend(order.into_iter().map(|index| row(Some(index))));
            }
        }
        rows
    }

    /// Where the selected row is among `rows`: the same problem, nearest to the line it was
    /// on; if it is gone, what is in its place.
    fn selected_index(&self, rows: &[Row], cx: &App) -> Option<usize> {
        let selected = self.selected.as_ref()?;
        let workspace = self.workspace.upgrade()?;
        let problems = workspace.read(cx).problems();
        let here = problems.get(&*selected.path);
        let distance = |row: &Row| match (&selected.problem, row.problem) {
            (None, None) => Some(0),
            (Some((problem, line)), Some(index)) => {
                let listed = here?.get(index)?;
                let same = listed.problem == problem;
                same.then(|| listed.start().line.abs_diff(*line))
            }
            _ => None,
        };
        let of_file = rows.iter().enumerate();
        let of_file = of_file.filter(|(_, row)| row.path == selected.path);
        let same = of_file.filter_map(|(index, row)| Some((distance(row)?, index)));
        let last = rows.len().checked_sub(1)?;
        Some(
            same.min()
                .map_or(selected.index.min(last), |(_, index)| index),
        )
    }

    fn select(&mut self, index: usize, rows: &[Row], cx: &mut Context<Self>) {
        let Some(row) = rows.get(index) else {
            return;
        };
        let listed = self.with_problem(row, cx, |it| (it.problem.clone(), it.start().line));
        self.selected = Some(Selected {
            index,
            path: row.path.clone(),
            problem: listed,
        });
        cx.notify();
    }

    /// What `read` says of the problem of a row, if it has one.
    fn with_problem<T>(
        &self,
        row: &Row,
        cx: &App,
        read: impl FnOnce(&ListedProblem) -> T,
    ) -> Option<T> {
        let workspace = self.workspace.upgrade()?;
        let problems = workspace.read(cx).problems();
        Some(read(problems.get(&*row.path)?.get(row.problem?)?))
    }

    fn set_open(&mut self, path: &Path, open: bool, cx: &mut Context<Self>) {
        match open {
            true => self.closed.remove(path),
            false => self.closed.insert(path.to_path_buf()),
        };
        cx.notify();
    }

    /// What a click or Enter does to a row. The keyboard goes to the editor only if
    /// `focus_editor`.
    fn activate(
        &mut self,
        index: usize,
        focus_editor: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rows = self.rows(cx);
        let Some(row) = rows.get(index) else {
            return;
        };
        self.select(index, &rows, cx);
        match self.with_problem(row, cx, |it| it.place()) {
            Some(place) => {
                let _ = self.workspace.update(cx, |workspace, cx| {
                    workspace.go_to_problem(&row.path, place, window, cx)
                });
            }
            None => self.set_open(&row.path, self.closed.contains(&*row.path), cx),
        }
        if row.problem.is_none() || !focus_editor {
            self.focus_handle.focus(window);
        }
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.modifiers.modified() {
            return;
        }
        let rows = self.rows(cx);
        let at = self.selected_index(&rows, cx);
        let next = match (event.keystroke.key.as_str(), at) {
            ("up", Some(at)) => at.saturating_sub(1),
            ("down", Some(at)) => (at + 1).min(rows.len() - 1),
            ("up" | "down", None) => 0,
            // From a problem to its file, and closes that.
            ("left", Some(at)) if rows[at].problem.is_some() => {
                let above = rows[..at].iter().rposition(|row| row.problem.is_none());
                above.unwrap_or(0)
            }
            ("left" | "right", Some(at)) if rows[at].problem.is_none() => {
                let open = event.keystroke.key == "right";
                self.set_open(&rows[at].path, open, cx);
                at
            }
            ("enter", Some(at)) => {
                self.activate(at, true, window, cx);
                return cx.stop_propagation();
            }
            _ => return,
        };
        self.select(next, &rows, cx);
        self.scroll_handle.scroll_to_item(next, ScrollStrategy::Top);
        cx.stop_propagation();
    }

    fn render_rows(
        &self,
        rows: &[Row],
        range: Range<usize>,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(workspace) = self.workspace.upgrade() else {
            return Vec::new();
        };
        let workspace = workspace.read(cx);
        let problems = workspace.problems();
        let project = workspace.project();
        let folder = project.map(|project| project.entry(project.root()).path());
        let selected = self.selected_index(rows, cx);
        let colors = xm_theme::colors(cx);
        let render = |index: usize| {
            let row = rows.get(index)?;
            let listed = problems.get(&*row.path)?;
            let line = div()
                .id(("problem-row", index))
                .debug_selector(|| format!("problem-row-{index}"))
                .h(px(22.0))
                .px_2()
                .flex()
                .items_center()
                .gap_2()
                .overflow_hidden()
                .whitespace_nowrap()
                .when(selected == Some(index), |line| {
                    line.bg(colors.list_selection_background)
                })
                .hover(|line| line.bg(colors.list_selection_background))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.activate(index, false, window, cx);
                }));
            let line = match row.problem {
                Some(problem) => problem_row(line.pl_8(), listed.get(problem)?, &colors),
                None => {
                    let shown = |it: &&ListedProblem| it.problem.severity != Severity::Hint;
                    let count = listed.iter().filter(shown).count();
                    let mark = match self.closed.contains(&*row.path) {
                        true => Icon::ChevronRight,
                        false => Icon::ChevronDown,
                    };
                    let (name, inside) = file_words(&row.path, folder);
                    line.child(icon(mark, px(14.0), colors.text_muted))
                        .child(name)
                        .child(div().text_color(colors.text_muted).child(inside))
                        .child(render_badge(count, &colors))
                }
            };
            Some(line.into_any_element())
        };
        range.filter_map(render).collect()
    }

    /// What the rows say, for tests: the selected one after a `>`.
    #[cfg(test)]
    pub(crate) fn row_texts(&self, cx: &App) -> Vec<String> {
        let rows = self.rows(cx);
        let selected = self.selected_index(&rows, cx);
        let text = |(index, row): (usize, &Row)| {
            let mark = if selected == Some(index) { "> " } else { "" };
            let said = self.with_problem(row, cx, |it| {
                let start = it.start();
                let place = format!("{}:{}", start.line + 1, start.character + 1);
                format!("{:?} {} {place}", it.problem.severity, it.problem.message)
            });
            let name = || row.path.file_name().unwrap().to_string_lossy().into_owned();
            format!("{mark}{}", said.unwrap_or_else(name))
        };
        rows.iter().enumerate().map(text).collect()
    }
}

/// The name of a file, and the folder it is in from the open one.
fn file_words(path: &Path, folder: Option<&Path>) -> (SharedString, SharedString) {
    let words = |path: &Path| SharedString::from(path.to_string_lossy().into_owned());
    let name = path.file_name().map(Path::new).unwrap_or(path);
    let above = path.parent().unwrap_or(path);
    let inside = folder.and_then(|folder| above.strip_prefix(folder).ok());
    (words(name), words(inside.unwrap_or(above)))
}

/// Fills the row of a problem: how bad it is, the first line of its message, what found it
/// with the code it gives it, and where it is.
fn problem_row<E: ParentElement>(row: E, listed: &ListedProblem, colors: &ThemeColors) -> E {
    let problem = listed.problem;
    let (drawing, color) = severity_icon(problem.severity, colors);
    let message = problem.message.lines().next().unwrap_or_default();
    let source = problem.source.as_deref().unwrap_or_default();
    let about = match &problem.code {
        Some(code) => format!("{source}({code})"),
        None => source.to_owned(),
    };
    let start = listed.start();
    let place = format!("[Ln {}, Col {}]", start.line + 1, start.character + 1);
    let muted = |text: String| div().flex_none().text_color(colors.text_muted).child(text);
    row.child(icon(drawing, px(14.0), color))
        .child(div().min_w_0().truncate().child(message.to_owned()))
        .child(muted(about))
        .child(muted(place))
}

impl Workspace {
    /// Shows a problem of the file at `path`: the file, with the cursor where it starts.
    /// Whether it could: the file may be gone, or not be shown as text.
    pub(crate) fn go_to_problem(
        &mut self,
        path: &Path,
        (position, encoding): ProblemPlace,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.open_file(path, window, cx);
        let Some(editor) = self.active_editor(cx) else {
            return false;
        };
        // A file that could not be opened leaves another one active.
        let view = editor.entity_id();
        let mut files = self.open_files.iter();
        let file = files.find(|file| file.views.contains(&view));
        if !file.is_some_and(|file| crate::file_tab::same_file(&file.path, path)) {
            return false;
        }
        editor.update(cx, |editor, cx| {
            let offset = encoding.offset(&editor.buffer().text(), position);
            editor.set_selections(Selection::cursor(offset).into(), cx);
        });
        true
    }

    /// What the status bar says of the problems, and a click there shows the panel: nothing
    /// while no language server runs and nothing is wrong.
    pub(crate) fn render_problems_status(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (errors, warnings) = self.problems_status()?;
        let colors = xm_theme::colors(cx);
        let count = |severity, count: usize| {
            let (drawing, _) = severity_icon(severity, &colors);
            let drawing = icon(drawing, px(13.0), colors.frame_text);
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(drawing)
                .child(count.to_string())
        };
        let status = div()
            .id("problems-status")
            .debug_selector(|| "problems-status".into())
            .flex()
            .gap_2()
            .cursor_pointer()
            .on_click(cx.listener(|this, _, window, cx| {
                this.show_bottom_panel(&ProblemsPanel::ID.into(), window, cx);
            }))
            .child(count(Severity::Error, errors))
            .child(count(Severity::Warning, warnings));
        Some(status.into_any_element())
    }
}

impl Render for ProblemsPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = xm_theme::colors(cx);
        let rows = self.rows(cx);
        let none = rows.is_empty().then(|| {
            let none = div().p_2().text_color(colors.text_muted);
            none.child("No problems have been found in this folder.")
        });
        let list = uniform_list(
            "problems",
            rows.len(),
            cx.processor(move |this, range, _, cx| this.render_rows(&rows, range, cx)),
        );
        div()
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    // Not to the dock around it.
                    this.focus_handle.focus(window);
                    cx.stop_propagation();
                }),
            )
            .size_full()
            .flex()
            .flex_col()
            .text_xs()
            .children(none)
            .child(list.track_scroll(self.scroll_handle.clone()).flex_1())
    }
}
