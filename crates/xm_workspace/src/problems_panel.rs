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
//!
//! The other places a problem has to do with, if its server says any, are rows under it,
//! each with what is said there, and are gone to in the same way. They are where the server
//! said, and do not follow edits as the problem does.
//!
//! Over the list, a field keeps the problems with what is typed in it, and a button for each
//! severity hides those of it. They are only about what is listed: the counts in the status
//! bar and in the tab, and Go to Next Problem, are of all the problems.

use std::collections::HashSet;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use xm_theme::OneLine;

use gpui::{
    AnyElement, AnyView, App, ClickEvent, Context, Div, Entity, FocusHandle, Focusable, Hsla,
    KeyDownEvent, MouseButton, ScrollStrategy, SharedString, Subscription, UniformListScrollHandle,
    WeakEntity, Window, div, prelude::*, px, uniform_list,
};
use xm_editor::{Editor, EditorEvent};
use xm_icons::{Icon, icon};
use xm_lsp::file_path;
use xm_lsp::lsp_types::Position;
use xm_text::Selection;
use xm_theme::ThemeColors;

use crate::diagnostics::ProblemPlace;
use crate::icon_button::icon_button;
use crate::rail::render_badge;
use crate::{ListedProblem, Problem, Severity, Workspace};

/// A row of the panel: a file, the problem at an index of its list in
/// [`Workspace::problems`], or one of the related places of that problem.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Row {
    path: Rc<Path>,
    problem: Option<usize>,
    /// The index in [`Problem::related`].
    related: Option<usize>,
}

impl Row {
    /// How many rows it is under.
    fn depth(&self) -> usize {
        usize::from(self.problem.is_some()) + usize::from(self.related.is_some())
    }
}

/// The row the user is on.
struct Selected {
    /// Where it was in the list: what takes its place when it goes is selected instead.
    index: usize,
    path: Rc<Path>,
    /// The problem and the line it was on, unless it is the row of the file.
    problem: Option<(Problem, u32)>,
    /// Which of the related places of the problem, if it is the row of one.
    related: Option<usize>,
}

/// The severities there is a button for, in the order of the buttons, and what the button
/// calls them.
const SEVERITIES: [(Severity, &str); 3] = [
    (Severity::Error, "Errors"),
    (Severity::Warning, "Warnings"),
    (Severity::Information, "Information"),
];

/// Which problems are listed.
struct Filter {
    /// What they have in their message, source, code or file, in lower case.
    text: String,
    hidden: Vec<Severity>,
    /// The open folder: files are named from it.
    folder: Option<PathBuf>,
}

impl Filter {
    /// Which of the problems of the file at `path` are listed, in the order of the list.
    fn listed(&self, path: &Path, problems: &[ListedProblem]) -> Vec<usize> {
        let has = |text: &str| text.to_lowercase().contains(&self.text);
        let folder = self.folder.as_deref();
        let inside = folder.and_then(|folder| path.strip_prefix(folder).ok());
        let of_file = self.text.is_empty() || has(&inside.unwrap_or(path).to_string_lossy());
        let keeps = |problem: &Problem| {
            let others = [&problem.source, &problem.code];
            is_listed(problem)
                && !self.hidden.contains(&problem.severity)
                && (of_file
                    || has(&problem.message)
                    || others.into_iter().flatten().any(|text| has(text)))
        };
        let mut listed: Vec<usize> = (0..problems.len())
            .filter(|index| keeps(problems[*index].problem))
            .collect();
        listed.sort_by_key(|index| problems[*index].order());
        listed
    }
}

/// Whether the panel lists a problem when nothing is filtered: hints are left out.
fn is_listed(problem: &Problem) -> bool {
    problem.severity != Severity::Hint
}

/// The index of a problem, and those of its related places that have a row.
type ListedIndexes = (usize, Vec<usize>);

/// The files of the list, each with its problems, and how many problems there would be
/// without the filter.
struct Listed {
    files: Vec<(PathBuf, Vec<ListedIndexes>)>,
    all: usize,
}

pub struct ProblemsPanel {
    workspace: WeakEntity<Workspace>,
    filter_editor: Entity<Editor>,
    /// The severities whose button is off.
    hidden: Vec<Severity>,
    /// The files whose problems the user does not want to see.
    closed: HashSet<PathBuf>,
    selected: Option<Selected>,
    scroll_handle: UniformListScrollHandle,
    focus_handle: FocusHandle,
    _changed: Option<Subscription>,
    _filter_edited: Subscription,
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
        |workspace, window, cx| {
            cx.new(|cx| {
                let filter_editor = cx.new(|cx| {
                    let mut editor = Editor::single_line(window, cx);
                    editor.set_placeholder("Filter by message, source, code or file");
                    editor
                });
                let edited = cx.subscribe(&filter_editor, |_, _, event, cx| {
                    if matches!(event, EditorEvent::Edited) {
                        cx.notify();
                    }
                });
                let changed = workspace.upgrade();
                let changed = changed.map(|it| cx.observe(&it, |_, _, cx| cx.notify()));
                Self {
                    workspace,
                    filter_editor,
                    hidden: Vec::new(),
                    closed: HashSet::new(),
                    selected: None,
                    scroll_handle: UniformListScrollHandle::new(),
                    focus_handle: cx.focus_handle(),
                    _changed: changed,
                    _filter_edited: edited,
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

    /// What the field and the buttons say now.
    fn filter(&self, workspace: &Workspace, cx: &App) -> Filter {
        let text = self.filter_editor.read(cx).buffer().text();
        let project = workspace.project();
        let folder = project.map(|project| project.entry(project.root()).path());
        Filter {
            text: text.trim().to_lowercase(),
            hidden: self.hidden.clone(),
            folder: folder.map(Path::to_path_buf),
        }
    }

    fn listed(&self, cx: &App) -> Listed {
        let (mut files, mut all) = (Vec::new(), 0);
        if let Some(workspace) = self.workspace.upgrade() {
            let workspace = workspace.read(cx);
            let filter = self.filter(workspace, cx);
            for (path, problems) in workspace.problems() {
                all += problems.iter().filter(|it| is_listed(it.problem)).count();
                let listed = filter.listed(path, &problems);
                if let Some(worst) = listed
                    .first()
                    .map(|index| problems[*index].problem.severity)
                {
                    let related = |index: usize| (index, related_of(problems[index].problem));
                    let listed: Vec<_> = listed.into_iter().map(related).collect();
                    files.push((worst, path.to_path_buf(), listed));
                }
            }
        }
        // They come by path, and stay so among those that are as bad.
        files.sort_by_key(|(worst, ..)| *worst);
        let files = files.into_iter().map(|(_, path, listed)| (path, listed));
        Listed {
            files: files.collect(),
            all,
        }
    }

    fn rows(&self, cx: &App) -> Vec<Row> {
        self.rows_of(self.listed(cx))
    }

    /// The rows, without what they say, which is only looked up for those on screen.
    fn rows_of(&self, listed: Listed) -> Vec<Row> {
        let mut rows = Vec::new();
        for (path, order) in listed.files {
            let is_open = !self.closed.contains(&path);
            let path: Rc<Path> = path.into();
            let row = |problem, related| Row {
                path: path.clone(),
                problem,
                related,
            };
            rows.push(row(None, None));
            if !is_open {
                continue;
            }
            for (problem, related) in order {
                rows.push(row(Some(problem), None));
                rows.extend(related.into_iter().map(|it| row(Some(problem), Some(it))));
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
        let of_file =
            of_file.filter(|(_, row)| row.path == selected.path && row.related == selected.related);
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
            related: row.related,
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
        let goes_to = self.with_problem(row, cx, |it| match row.related {
            Some(related) => related_place(it, related),
            None => Some((row.path.to_path_buf(), it.place())),
        });
        match goes_to {
            Some(place) => {
                let _ = self.workspace.update(cx, |workspace, cx| {
                    let (path, place) = place?;
                    Some(workspace.go_to_problem(&path, place, window, cx))
                });
            }
            None => self.set_open(&row.path, self.closed.contains(&*row.path), cx),
        }
        if row.problem.is_none() || !focus_editor {
            self.focus_handle.focus(window);
        }
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let modifiers = event.keystroke.modifiers;
        if modifiers.secondary() && modifiers.number_of_modifiers() == 1 {
            // As in VS Code: to the filter of the list, not to the text of a file.
            if event.keystroke.key == "f" {
                self.filter_editor.focus_handle(cx).focus(window);
                cx.stop_propagation();
            }
            return;
        }
        if modifiers.modified() {
            return;
        }
        let rows = self.rows(cx);
        let at = self.selected_index(&rows, cx);
        let next = match (event.keystroke.key.as_str(), at) {
            ("up", Some(at)) => at.saturating_sub(1),
            ("down", Some(at)) => (at + 1).min(rows.len() - 1),
            ("up" | "down", None) => 0,
            // To the row it is under, up to the file, and closes that.
            ("left", Some(at)) if rows[at].problem.is_some() => {
                let depth = rows[at].depth();
                let above = rows[..at].iter().rposition(|row| row.depth() < depth);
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
        let filter = self.filter(workspace, cx);
        let folder = filter.folder.as_deref();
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
            let line = match (row.problem, row.related) {
                (Some(problem), Some(related)) => {
                    related_row(line.pl_16(), listed.get(problem)?, related, &colors)?
                }
                (Some(problem), None) => problem_row(line.pl_8(), listed.get(problem)?, &colors),
                (None, _) => {
                    let count = filter.listed(&row.path, listed).len();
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

    /// Hides the problems of a severity, or lists them again.
    fn toggle_severity(&mut self, severity: Severity, cx: &mut Context<Self>) {
        match self.hidden.contains(&severity) {
            true => self.hidden.retain(|hidden| *hidden != severity),
            false => self.hidden.push(severity),
        }
        cx.notify();
    }

    /// The field, the buttons and, while something is hidden, how many problems are shown.
    fn render_filter(&self, shown: usize, all: usize, cx: &mut Context<Self>) -> Div {
        let colors = xm_theme::colors(cx);
        let field = xm_theme::field(cx)
            .debug_selector(|| "problems-filter".into())
            .flex_1()
            .max_w(px(360.0))
            .min_w_0()
            .child(div().flex_1().min_w_0().child(self.filter_editor.clone()));
        let buttons = SEVERITIES.map(|(severity, name)| {
            let is_hidden = self.hidden.contains(&severity);
            let (drawing, color) = severity_icon(severity, &colors);
            let (does, color) = match is_hidden {
                true => ("Show", colors.text_muted),
                false => ("Hide", color),
            };
            let id = format!("problems-{}", name.to_lowercase());
            let drawn = (px(22.0), drawing, px(14.0));
            icon_button(id.into(), format!("{does} {name}").into(), drawn, color)
                .cursor_pointer()
                .when(!is_hidden, |button| {
                    button.bg(colors.list_selection_background)
                })
                .hover(|button| button.bg(colors.border))
                // The keyboard stays where it is.
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_severity(severity, cx)))
        });
        let said = (shown < all).then(|| {
            let said = div()
                .debug_selector(|| "problems-shown".into())
                .flex_none()
                .text_color(colors.text_muted);
            said.child(format!("Showing {shown} of {all}"))
        });
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap_1()
            .px_2()
            .py_1()
            .child(field)
            .children(buttons)
            .children(said)
    }

    /// How many problems are listed, and how many would be without the filter, for tests.
    #[cfg(test)]
    pub(crate) fn shown_of(&self, cx: &App) -> (usize, usize) {
        let listed = self.listed(cx);
        let shown = listed.files.iter().map(|(_, problems)| problems.len());
        (shown.sum(), listed.all)
    }

    /// What the rows say, for tests: the selected one after a `>`.
    #[cfg(test)]
    pub(crate) fn row_texts(&self, cx: &App) -> Vec<String> {
        let rows = self.rows(cx);
        let selected = self.selected_index(&rows, cx);
        let text = |(index, row): (usize, &Row)| {
            let mark = if selected == Some(index) { "> " } else { "" };
            let said = self.with_problem(row, cx, |it| {
                if let Some(related) = row.related {
                    let (path, (start, _)) = related_place(it, related).unwrap();
                    let name = path.file_name().unwrap().to_string_lossy();
                    let message = &it.problem.related[related].message;
                    let place = format!("{}:{}", start.line + 1, start.character + 1);
                    return format!("- {message} {name} {place}");
                }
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
pub(crate) fn file_words(path: &Path, folder: Option<&Path>) -> (SharedString, SharedString) {
    let words = |path: &Path| SharedString::from(path.to_string_lossy().into_owned());
    let name = path.file_name().map(Path::new).unwrap_or(path);
    let above = path.parent().unwrap_or(path);
    let inside = folder.and_then(|folder| above.strip_prefix(folder).ok());
    (words(name), words(inside.unwrap_or(above)))
}

/// Which of the related places of a problem have a row: those in a file, for there is
/// nowhere to go to for another.
fn related_of(problem: &Problem) -> Vec<usize> {
    let related = problem.related.iter().enumerate();
    let in_file = related.filter(|(_, it)| file_path(&it.location.uri).is_some());
    in_file.map(|(index, _)| index).collect()
}

/// The file and the place in it of one of the related places of a problem.
fn related_place(listed: &ListedProblem, related: usize) -> Option<(PathBuf, ProblemPlace)> {
    let location = &listed.problem.related.get(related)?.location;
    // The same server says both.
    let (_, encoding) = listed.place();
    Some((file_path(&location.uri)?, (location.range.start, encoding)))
}

/// What a row says of where it goes to.
fn place_words(place: Position) -> String {
    format!("[Ln {}, Col {}]", place.line + 1, place.character + 1)
}

/// Fills the row of a related place: the first line of what is said there, its file and
/// where it is in it.
fn related_row<E: ParentElement>(
    row: E,
    listed: &ListedProblem,
    related: usize,
    colors: &ThemeColors,
) -> Option<E> {
    let (path, (start, _)) = related_place(listed, related)?;
    let message = &listed.problem.related.get(related)?.message;
    let message = message.lines().next().unwrap_or_default().to_owned();
    let (name, _) = file_words(&path, None);
    let muted = || div().flex_none().text_color(colors.text_muted);
    let row = row.child(div().min_w_0().one_line().child(message));
    Some(
        row.child(muted().child(name))
            .child(muted().child(place_words(start))),
    )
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
    let place = place_words(listed.start());
    let muted = |text: String| div().flex_none().text_color(colors.text_muted).child(text);
    row.child(icon(drawing, px(14.0), color))
        .child(div().min_w_0().one_line().child(message.to_owned()))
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
        if !file.is_some_and(|file| self.same_file(&file.path, path)) {
            return false;
        }
        editor.update(cx, |editor, cx| {
            let offset = encoding.offset(&editor.buffer().text(), position);
            editor.jump_to(Selection::cursor(offset), cx);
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
        let listed = self.listed(cx);
        let all = listed.all;
        let shown = listed.files.iter().map(|(_, problems)| problems.len());
        let shown = shown.sum();
        let rows = self.rows_of(listed);
        let none = rows.is_empty().then(|| {
            let none = div().p_2().text_color(colors.text_muted);
            none.child(match all {
                0 => "No problems have been found in this folder.",
                _ => "No problem is shown with this filter.",
            })
        });
        let list = uniform_list(
            "problems",
            rows.len(),
            cx.processor(move |this, range, _, cx| this.render_rows(&rows, range, cx)),
        );
        let list = div()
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
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .children(none)
            .child(list.track_scroll(self.scroll_handle.clone()).flex_1());
        div()
            .size_full()
            .flex()
            .flex_col()
            .text_xs()
            .child(self.render_filter(shown, all, cx))
            .child(list)
    }
}
