//! The Search panel: Find in Files, like VS Code's Search view.
//!
//! A query field with three toggles (match case, whole word, regular expression), the files
//! to include and to exclude, and the results as a tree. As in VS Code, only the query shows
//! at first: the arrow beside it opens the replace field, and `···` under it the include and
//! exclude fields, which apply whether shown or not. Then the results, as a tree: each file with the lines that
//! match, the matches highlighted. Every change starts a new search, a moment after the
//! user stops typing; the search runs on a thread of its own ([`TextSearch`]) and the files
//! are added as they are found. A new search drops the one before, which stops it.
//!
//! A result is opened with a click or Enter, the match selected in its editor; Up and Down
//! move through the tree, and Next/Previous Search Result (F4 / Shift+F4) walk through every
//! match from anywhere. The header has Refresh, Clear and Collapse/Expand All, and a result
//! or a file can be dismissed from the list with the `×` shown on its row.
//!
//! The panel is kept for the life of the window (see [`BuildPanelView`]), so the query and
//! the results are still there after looking at another panel.
//!
//! [`BuildPanelView`]: crate::BuildPanelView

use std::collections::HashMap;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use gpui::{
    AnyElement, AnyView, App, Context, Entity, FocusHandle, Focusable, FontWeight, HighlightStyle,
    KeyDownEvent, MouseButton, MouseDownEvent, Pixels, ScrollStrategy, SharedString, StyledText,
    Subscription, Task, UniformListScrollHandle, WeakEntity, Window, div, prelude::*, px,
    uniform_list,
};
use xm_editor::{Editor, EditorEvent};
use xm_project::{FileMatches, LineMatch, SearchQuery, SearchScope, TextSearch};
use xm_text::{Point, Selection};

use crate::Workspace;

const ROW_HEIGHT: Pixels = px(22.0);

/// How long the user must stop typing before the search starts.
const DEBOUNCE: Duration = Duration::from_millis(150);

/// How much of a line a result shows, in bytes. Minified files have very long lines.
const MAX_PREVIEW: usize = 300;

/// A file with matches, as the panel shows it.
struct FileResult {
    path: SharedString,
    lines: Vec<LineMatch>,
    collapsed: bool,
}

/// A row of the results tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Row {
    File(usize),
    Line(usize, usize),
}

/// The three toggles of the query field.
#[derive(Clone, Copy)]
pub(crate) enum Toggle {
    MatchCase,
    WholeWord,
    Regex,
}

pub struct SearchPanel {
    workspace: WeakEntity<Workspace>,
    query_editor: Entity<Editor>,
    /// What to replace the matches with. Nothing uses it yet: Replace in Files is to come.
    replace_editor: Entity<Editor>,
    include_editor: Entity<Editor>,
    exclude_editor: Entity<Editor>,
    /// The replace field shows.
    replace_open: bool,
    /// The include and exclude fields show.
    details_open: bool,
    match_case: bool,
    whole_word: bool,
    regex: bool,
    results: Vec<FileResult>,
    /// Why the last search could not start (an invalid regular expression or glob).
    error: Option<SharedString>,
    /// The search is still finding files.
    searching: bool,
    /// The search in progress. Replacing it drops the one before, which stops it.
    search: Option<Task<()>>,
    scroll_handle: UniformListScrollHandle,
    /// The highlighted row, and which match of its line Next/Previous Search Result is at.
    selected: Option<(Row, usize)>,
    /// The keyboard focus of the results, for Up, Down and Enter.
    results_focus: FocusHandle,
    /// Listening to the three fields being edited; kept because dropping stops it.
    _subscriptions: Vec<Subscription>,
}

impl SearchPanel {
    /// The id the panel is registered under in the [`SidePanelRegistry`](crate::SidePanelRegistry).
    pub const ID: &str = "search";

    /// What to give [`SidePanelRegistry::register`](crate::SidePanelRegistry::register).
    pub fn build() -> impl Fn(WeakEntity<Workspace>, &mut Window, &mut App) -> AnyView + 'static {
        |workspace, window, cx| cx.new(|cx| SearchPanel::new(workspace, window, cx)).into()
    }

    fn new(workspace: WeakEntity<Workspace>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut field = |placeholder: &'static str| {
            let editor = cx.new(|cx| {
                let mut editor = Editor::single_line(window, cx);
                editor.set_placeholder(placeholder);
                editor
            });
            let subscription = cx.subscribe(&editor, |panel, _, event, cx| {
                if matches!(event, EditorEvent::Edited) {
                    panel.start_search(DEBOUNCE, cx);
                }
            });
            (editor, subscription)
        };
        let (query_editor, query) = field("Search");
        let (include_editor, include) = field("e.g. *.rs, src/**/include");
        let (exclude_editor, exclude) = field("e.g. target, *.lock");
        let replace_editor = cx.new(|cx| {
            let mut editor = Editor::single_line(window, cx);
            editor.set_placeholder("Replace");
            editor
        });
        Self {
            workspace,
            query_editor,
            replace_editor,
            include_editor,
            exclude_editor,
            replace_open: false,
            details_open: false,
            match_case: false,
            whole_word: false,
            regex: false,
            results: Vec::new(),
            error: None,
            searching: false,
            search: None,
            scroll_handle: UniformListScrollHandle::new(),
            selected: None,
            results_focus: cx.focus_handle(),
            _subscriptions: vec![query, include, exclude],
        }
    }

    /// Gives the query field the keyboard, with its text selected so typing replaces it.
    /// `text`, if given, replaces the query first.
    pub fn focus_query(
        &mut self,
        text: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(text) = text {
            // Edited follows, which searches.
            let document = self.query_editor.read(cx).document().clone();
            document.update(cx, |document, cx| document.reload(&text, cx));
        }
        // After the editor has taken the new text, which moves its selection.
        let editor = self.query_editor.clone();
        cx.defer(move |cx| {
            editor.update(cx, |editor, cx| {
                let all = Selection::new(0, editor.buffer().len());
                editor.set_selections(all.into(), cx);
            })
        });
        self.query_editor.focus_handle(cx).focus(window);
    }

    pub(crate) fn toggle(&mut self, toggle: Toggle, cx: &mut Context<Self>) {
        let flag = match toggle {
            Toggle::MatchCase => &mut self.match_case,
            Toggle::WholeWord => &mut self.whole_word,
            Toggle::Regex => &mut self.regex,
        };
        *flag = !*flag;
        self.start_search(Duration::ZERO, cx);
        cx.notify();
    }

    /// Searches again with what the fields and toggles say, after `delay`.
    fn start_search(&mut self, delay: Duration, cx: &mut Context<Self>) {
        let text = |editor: &Entity<Editor>| editor.read(cx).buffer().text();
        let query = SearchQuery {
            text: text(&self.query_editor),
            regex: self.regex,
            match_case: self.match_case,
            whole_word: self.whole_word,
        };
        let scope = SearchScope {
            folder: None,
            file_mask: file_mask(&text(&self.include_editor), &text(&self.exclude_editor)),
        };
        let project = self.workspace.upgrade().and_then(|workspace| {
            let workspace = workspace.read(cx);
            let project = workspace.project()?;
            let root = project.entry(project.root()).path().to_path_buf();
            Some((root, workspace.unsaved_texts(cx)))
        });
        self.search = Some(cx.spawn(async move |panel, cx| {
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            let search =
                project.map(|(root, unsaved)| TextSearch::start(root, &query, &scope, unsaved));
            let started = panel.update(cx, |panel, cx| {
                panel.results.clear();
                panel.selected = None;
                panel.error = None;
                panel.searching = false;
                cx.notify();
                match search? {
                    Ok(search) => {
                        panel.searching = true;
                        Some(search)
                    }
                    Err(error) => {
                        panel.error = Some(error.to_string().into());
                        None
                    }
                }
            });
            let Ok(Some(search)) = started else {
                return;
            };
            // `TextSearch` waits for each file: on a background thread, one at a time.
            let search = Arc::new(Mutex::new(search));
            loop {
                let search = search.clone();
                let next = cx.background_spawn(async move {
                    search.lock().unwrap_or_else(PoisonError::into_inner).next()
                });
                let file = next.await;
                let added = panel.update(cx, |panel, cx| {
                    panel.searching = file.is_some();
                    panel.add_file(file, cx)
                });
                if !matches!(added, Ok(true)) {
                    return;
                }
            }
        }));
    }

    /// Adds a file to the results; `false` when there is none, the search being over.
    fn add_file(&mut self, file: Option<FileMatches>, cx: &mut Context<Self>) -> bool {
        cx.notify();
        let Some(file) = file else {
            return false;
        };
        self.results.push(FileResult {
            path: file.path.into(),
            lines: file.lines,
            collapsed: false,
        });
        true
    }

    /// Shows or hides the replace field.
    pub(crate) fn toggle_replace(&mut self, cx: &mut Context<Self>) {
        self.replace_open = !self.replace_open;
        cx.notify();
    }

    /// Shows or hides the include and exclude fields.
    pub(crate) fn toggle_details(&mut self, cx: &mut Context<Self>) {
        self.details_open = !self.details_open;
        cx.notify();
    }

    /// Whether the replace field and the include and exclude fields show.
    #[cfg(test)]
    pub(crate) fn open_parts(&self) -> (bool, bool) {
        (self.replace_open, self.details_open)
    }

    /// Collapses a file of the results, or expands it.
    pub(crate) fn toggle_file(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(file) = self.results.get_mut(index) {
            file.collapsed = !file.collapsed;
            cx.notify();
        }
    }

    /// Collapses every file, or expands them all if they all are collapsed.
    pub(crate) fn toggle_all(&mut self, cx: &mut Context<Self>) {
        let collapse = self.results.iter().any(|file| !file.collapsed);
        for file in &mut self.results {
            file.collapsed = collapse;
        }
        if collapse && let Some((Row::Line(file, _), _)) = self.selected {
            self.selected = Some((Row::File(file), 0));
        }
        cx.notify();
    }

    /// Clear: the query is emptied, and with it the results.
    pub(crate) fn clear(&mut self, cx: &mut Context<Self>) {
        let document = self.query_editor.read(cx).document().clone();
        document.update(cx, |document, cx| document.reload("", cx));
        self.results.clear();
        self.selected = None;
        self.search = None;
        cx.notify();
    }

    /// Refresh: the same search again, for files changed since.
    pub(crate) fn refresh(&mut self, cx: &mut Context<Self>) {
        self.start_search(Duration::ZERO, cx);
    }

    /// Takes a line, or a whole file, off the list. The files stay as they are.
    pub(crate) fn dismiss(&mut self, row: Row, cx: &mut Context<Self>) {
        match row {
            Row::File(file) => {
                self.results.remove(file);
            }
            Row::Line(file, line) => {
                self.results[file].lines.remove(line);
                if self.results[file].lines.is_empty() {
                    self.results.remove(file);
                }
            }
        }
        // The indices after it moved.
        self.selected = None;
        cx.notify();
    }

    /// Highlights the row `by` rows below the highlighted one (above if negative); the first
    /// row if none is.
    fn move_selection(&mut self, by: isize, cx: &mut Context<Self>) {
        let rows = self.rows();
        let current = self
            .selected
            .and_then(|(row, _)| rows.iter().position(|r| *r == row));
        let next = match current {
            Some(at) => at
                .saturating_add_signed(by)
                .min(rows.len().saturating_sub(1)),
            None => 0,
        };
        if let Some(&row) = rows.get(next) {
            self.selected = Some((row, 0));
            self.scroll_handle.scroll_to_item(next, ScrollStrategy::Top);
        }
        cx.notify();
    }

    /// What a click or Enter does to `row`: a file collapses or expands, a line opens at
    /// its first match. The editor gets the keyboard only if `focus_editor`.
    fn activate(
        &mut self,
        row: Row,
        focus_editor: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected = Some((row, 0));
        match row {
            Row::File(file) => self.toggle_file(file, cx),
            Row::Line(..) => {
                self.open_selected(window, cx);
                if !focus_editor {
                    self.results_focus.focus(window);
                }
            }
        }
        cx.notify();
    }

    /// Opens the selected match in an editor, the match selected.
    fn open_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((path, line, range)) = self.selected_match() {
            let _ = self.workspace.update(cx, |workspace, cx| {
                workspace.open_search_match(&path, line, range, window, cx)
            });
        }
    }

    /// The file, line and columns of the selected match, if a match is selected.
    fn selected_match(&self) -> Option<(SharedString, usize, Range<usize>)> {
        let Some((Row::Line(file, line), matched)) = self.selected else {
            return None;
        };
        let file = &self.results[file];
        let line = &file.lines[line];
        let range = line.ranges.get(matched)?.clone();
        Some((file.path.clone(), line.line, range))
    }

    /// Next/Previous Search Result: selects the match after (or before) the selected one,
    /// back to the first (or last) after the end. Gives its file, line and columns, for the
    /// workspace to open; `None` if there are no matches.
    pub(crate) fn step(
        &mut self,
        forward: bool,
        cx: &mut Context<Self>,
    ) -> Option<(SharedString, usize, Range<usize>)> {
        // Every match in order, as (file, line, match).
        let all: Vec<(usize, usize, usize)> = self
            .results
            .iter()
            .enumerate()
            .flat_map(|(file, result)| {
                result
                    .lines
                    .iter()
                    .enumerate()
                    .flat_map(move |(line, found)| {
                        (0..found.ranges.len()).map(move |matched| (file, line, matched))
                    })
            })
            .collect();
        if all.is_empty() {
            return None;
        }
        let after = |at: usize| (at + 1) % all.len();
        let before = |at: usize| (at + all.len() - 1) % all.len();
        let next = match self.selected {
            // On a match: the one after or before it.
            Some((Row::Line(file, line), matched)) => {
                match all.iter().position(|&m| m == (file, line, matched)) {
                    Some(at) if forward => after(at),
                    Some(at) => before(at),
                    None => 0,
                }
            }
            // On a file: its first match, or the last one before the file.
            Some((Row::File(file), _)) => {
                let first = all.iter().position(|&(f, ..)| f == file).unwrap_or(0);
                if forward { first } else { before(first) }
            }
            None if forward => 0,
            None => all.len() - 1,
        };
        let (file, line, matched) = all[next];
        self.results[file].collapsed = false;
        self.selected = Some((Row::Line(file, line), matched));
        if let Some(row) = self
            .rows()
            .iter()
            .position(|&row| row == Row::Line(file, line))
        {
            self.scroll_handle
                .scroll_to_item(row, ScrollStrategy::Center);
        }
        cx.notify();
        self.selected_match()
    }

    /// Up, Down and Enter in the results.
    fn on_results_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event.keystroke.key.as_str() {
            "up" => self.move_selection(-1, cx),
            "down" => self.move_selection(1, cx),
            "enter" => match self.selected {
                Some((row, _)) => self.activate(row, true, window, cx),
                None => return,
            },
            _ => return,
        }
        cx.stop_propagation();
    }

    /// The highlighted row as `rows_text` writes it, and the match it is at.
    #[cfg(test)]
    pub(crate) fn selected_text(&self) -> Option<(String, usize)> {
        let (row, matched) = self.selected?;
        let at = self.rows().iter().position(|&r| r == row)?;
        Some((self.rows_text()[at].clone(), matched))
    }

    /// Highlights the first row and gives the results the keyboard.
    #[cfg(test)]
    pub(crate) fn focus_results(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.selected = self.rows().first().map(|&row| (row, 0));
        self.results_focus.focus(window);
        cx.notify();
    }

    fn rows(&self) -> Vec<Row> {
        let mut rows = Vec::new();
        for (index, file) in self.results.iter().enumerate() {
            rows.push(Row::File(index));
            if !file.collapsed {
                rows.extend((0..file.lines.len()).map(|line| Row::Line(index, line)));
            }
        }
        rows
    }

    /// "3 results in 2 files", or what is happening instead. `None` with nothing typed.
    fn summary(&self, cx: &App) -> Option<String> {
        let lines = self.results.iter().flat_map(|file| &file.lines);
        let matches: usize = lines.map(|line| line.ranges.len()).sum();
        let files = self.results.len();
        let count = |count: usize, what: &str| match count {
            1 => format!("1 {what}"),
            _ => format!("{count} {what}s"),
        };
        if files > 0 {
            Some(format!(
                "{} in {}",
                count(matches, "result"),
                count(files, "file")
            ))
        } else if self.searching {
            Some("Searching...".into())
        } else if self.query_editor.read(cx).buffer().is_empty() {
            None
        } else {
            Some("No results found".into())
        }
    }

    /// The rows as text, for tests: files as their path, lines indented with the matches
    /// in brackets.
    #[cfg(test)]
    pub(crate) fn rows_text(&self) -> Vec<String> {
        let rows = self.rows().into_iter().map(|row| match row {
            Row::File(file) => self.results[file].path.to_string(),
            Row::Line(file, line) => {
                let line = &self.results[file].lines[line];
                let mut text = line.text.clone();
                for range in line.ranges.iter().rev() {
                    text.insert(range.end, ']');
                    text.insert(range.start, '[');
                }
                format!("  {}: {text}", line.line + 1)
            }
        });
        rows.collect()
    }

    #[cfg(test)]
    pub(crate) fn status_text(&self, cx: &App) -> Option<String> {
        self.error
            .as_ref()
            .map(|error| error.to_string())
            .or_else(|| self.summary(cx))
    }

    /// The query, include and exclude fields.
    #[cfg(test)]
    pub(crate) fn fields(&self) -> [Entity<Editor>; 3] {
        let fields = [
            &self.query_editor,
            &self.include_editor,
            &self.exclude_editor,
        ];
        fields.map(Entity::clone)
    }

    fn render_rows(&mut self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let colors = xm_theme::colors(cx);
        let matched = HighlightStyle {
            color: Some(colors.accent),
            font_weight: Some(FontWeight::BOLD),
            ..HighlightStyle::default()
        };
        let rows = self.rows();
        let selected = self.selected.map(|(row, _)| row);
        rows[range]
            .iter()
            .map(|&row| {
                // Shown on the row under the mouse: takes it off the list.
                let dismiss = div()
                    .id("dismiss")
                    .flex_none()
                    .px_1()
                    .rounded_sm()
                    .text_color(colors.text_muted)
                    .opacity(0.0)
                    .group_hover("result", |style| style.opacity(1.0))
                    .hover(|style| style.bg(colors.border))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                            this.dismiss(row, cx);
                            window.prevent_default();
                            cx.stop_propagation();
                        }),
                    )
                    .child("×");
                let row_div = div()
                    .group("result")
                    .w_full()
                    .h(ROW_HEIGHT)
                    .flex()
                    .items_center()
                    .gap_1()
                    .pr_1()
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .cursor_pointer()
                    .hover(|style| style.bg(colors.border))
                    .when(selected == Some(row), |this| {
                        this.bg(colors.list_selection_background)
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                            this.activate(row, false, window, cx);
                            // The results keep the keyboard, for Up and Down.
                            this.results_focus.focus(window);
                            window.prevent_default();
                        }),
                    );
                match row {
                    Row::File(index) => {
                        let file = &self.results[index];
                        let (folder, name) = match file.path.rsplit_once('/') {
                            Some((folder, name)) => (folder.to_string(), name.to_string()),
                            None => (String::new(), file.path.to_string()),
                        };
                        let marker = if file.collapsed { "▸" } else { "▾" };
                        let count = file
                            .lines
                            .iter()
                            .map(|line| line.ranges.len())
                            .sum::<usize>();
                        row_div
                            .pl_2()
                            .child(div().w(px(14.0)).flex_none().child(marker))
                            .child(name)
                            .child(div().text_xs().text_color(colors.text_muted).child(folder))
                            .child(div().flex_1())
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(colors.text_muted)
                                    .child(count.to_string()),
                            )
                            .child(dismiss)
                    }
                    Row::Line(file, line) => {
                        let (text, ranges) = preview(&self.results[file].lines[line]);
                        let highlights = ranges.into_iter().map(|range| (range, matched));
                        row_div
                            .pl(px(30.0))
                            .text_sm()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .child(StyledText::new(text).with_highlights(highlights)),
                            )
                            .child(dismiss)
                    }
                }
                .into_any_element()
            })
            .collect()
    }

    fn render_toggle(&self, toggle: Toggle, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = xm_theme::colors(cx);
        let (on, label, id) = match toggle {
            Toggle::MatchCase => (self.match_case, "Aa", "match-case"),
            Toggle::WholeWord => (self.whole_word, "ab", "whole-word"),
            Toggle::Regex => (self.regex, ".*", "regex"),
        };
        div()
            .id(id)
            .px_1()
            .rounded_sm()
            .text_xs()
            .cursor_pointer()
            .border_1()
            .border_color(if on {
                colors.accent
            } else {
                gpui::transparent_black()
            })
            .text_color(if on { colors.text } else { colors.text_muted })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                    this.toggle(toggle, cx);
                    // The field keeps the keyboard; the click would otherwise take it.
                    window.prevent_default();
                }),
            )
            .child(label)
    }
}

impl SearchPanel {
    /// A small clickable text: the arrow and the `···`. The field keeps the keyboard.
    fn render_button(
        &self,
        id: &'static str,
        label: &'static str,
        on_click: fn(&mut Self, &mut Context<Self>),
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let colors = xm_theme::colors(cx);
        div()
            .id(id)
            .px_1()
            .rounded_sm()
            .cursor_pointer()
            .text_color(colors.text_muted)
            .hover(|style| style.bg(colors.border))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                    on_click(this, cx);
                    window.prevent_default();
                }),
            )
            .child(label)
    }
}

impl Render for SearchPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = xm_theme::colors(cx);
        let field = || {
            div()
                .w_full()
                .px_1()
                .py(px(2.0))
                .rounded_sm()
                .bg(colors.input_background)
        };
        let label = |text: &'static str| div().text_xs().text_color(colors.text_muted).child(text);
        let query = field()
            .flex()
            .items_center()
            .gap_1()
            .child(div().flex_1().min_w_0().child(self.query_editor.clone()))
            .child(self.render_toggle(Toggle::MatchCase, cx))
            .child(self.render_toggle(Toggle::WholeWord, cx))
            .child(self.render_toggle(Toggle::Regex, cx));
        let arrow = if self.replace_open { "▾" } else { "▸" };
        // The arrow on the left, the query and the replace field beside it.
        let fields = div()
            .flex()
            .items_start()
            .gap_1()
            .child(
                div()
                    .w(px(16.0))
                    .flex_none()
                    .py(px(2.0))
                    .child(self.render_button("toggle-replace", arrow, Self::toggle_replace, cx)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(query)
                    .when(self.replace_open, |this| {
                        this.child(field().child(self.replace_editor.clone()))
                    }),
            );
        // A thin row: the dots sit just under the fields, the labels just under the dots.
        let more = div()
            .h(px(12.0))
            .line_height(px(12.0))
            .flex()
            .items_center()
            .justify_end()
            .child(self.render_button("toggle-details", "···", Self::toggle_details, cx));
        let details = self.details_open.then(|| {
            div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .pl(px(20.0))
                .child(label("files to include"))
                .child(field().child(self.include_editor.clone()))
                .child(label("files to exclude").mt_1())
                .child(field().child(self.exclude_editor.clone()))
        });
        let status = match &self.error {
            Some(error) => Some(div().text_color(gpui::red()).child(error.clone())),
            None => self
                .summary(cx)
                .map(|summary| div().text_color(colors.text_muted).child(summary)),
        };
        let results = uniform_list(
            "search-results",
            self.rows().len(),
            cx.processor(|this, range, _window, cx| this.render_rows(range, cx)),
        )
        .track_scroll(self.scroll_handle.clone())
        .size_full();
        let results = div()
            .track_focus(&self.results_focus)
            .on_key_down(cx.listener(Self::on_results_key))
            .flex_1()
            .min_h_0()
            .child(results);
        let all_collapsed = self.results.iter().all(|file| file.collapsed);
        let header = div()
            .h(ROW_HEIGHT)
            .flex_none()
            .flex()
            .items_center()
            .gap_1()
            .px_3()
            .text_xs()
            .text_color(colors.text_muted)
            .child(div().flex_1().child("SEARCH"))
            .child(self.render_button("refresh", "↻", Self::refresh, cx))
            .child(self.render_button("clear", "✕", Self::clear, cx))
            .child(self.render_button(
                "collapse-all",
                if all_collapsed { "⊞" } else { "⊟" },
                Self::toggle_all,
                cx,
            ));
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(header)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .px_2()
                    .pb_2()
                    .child(fields)
                    .child(more)
                    .children(details)
                    .children(status.map(|status| status.pl(px(20.0)).text_xs())),
            )
            .child(results)
    }
}

impl Workspace {
    /// Find in Files: shows the Search panel and puts the keyboard in its query, filled
    /// with the text selected in the editor if any (on one line).
    pub fn find_in_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let view = self.pane.read(cx).active_view().cloned();
        let editor = view.and_then(|view| view.downcast::<Editor>().ok());
        let selected = editor.and_then(|editor| {
            let editor = editor.read(cx);
            let text = editor.buffer().text_in_range(editor.selection().range());
            (!text.is_empty() && !text.contains(['\n', '\r'])).then_some(text)
        });
        self.active_panel = Some(SearchPanel::ID.into());
        self.side_dock.show();
        cx.notify();
        let view = self.active_panel_view(window, cx);
        if let Some(panel) = view.and_then(|view| view.downcast::<SearchPanel>().ok()) {
            panel.update(cx, |panel, cx| panel.focus_query(selected, window, cx));
        }
    }

    /// Opens a file of the project (`relative` to its root) with the match at `columns` of
    /// `line` selected. A file changed since the search gets the nearest place that exists.
    pub(crate) fn open_search_match(
        &mut self,
        relative: &str,
        line: usize,
        columns: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(project) = &self.project else {
            return;
        };
        let path = project.entry(project.root()).path().join(relative);
        self.open_file(path, window, cx);
        let view = self.pane.read(cx).active_view().cloned();
        let Some(editor) = view.and_then(|view| view.downcast::<Editor>().ok()) else {
            return;
        };
        editor.update(cx, |editor, cx| {
            let buffer = editor.buffer();
            let line = line.min(buffer.line_count() - 1);
            let line_len = buffer.line_len(line).unwrap_or(0);
            let offset = |column: usize| {
                let point = Point::new(line, column.min(line_len));
                buffer.point_to_offset(point).unwrap_or(0)
            };
            let selection = Selection::new(offset(columns.start), offset(columns.end));
            editor.set_selections(selection.into(), cx);
        });
    }

    /// Next/Previous Search Result: the next match of the Search panel, opened.
    pub fn step_search_result(
        &mut self,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = self.panel_views.get(SearchPanel::ID).cloned();
        let panel = view.and_then(|view| view.downcast::<SearchPanel>().ok());
        let found = panel.and_then(|panel| panel.update(cx, |panel, cx| panel.step(forward, cx)));
        if let Some((path, line, range)) = found {
            self.open_search_match(&path, line, range, window, cx);
        }
    }

    /// The text of the files open with unsaved edits, by path, for searches to read
    /// instead of the disk.
    pub(crate) fn unsaved_texts(&self, cx: &App) -> HashMap<PathBuf, String> {
        let modified = self.open_files.iter().filter_map(|file| {
            let editor = self.editor_of(*file.views.first()?, cx)?;
            let editor = editor.read(cx);
            editor
                .is_modified(cx)
                .then(|| (file.path.clone(), editor.buffer().text()))
        });
        modified.collect()
    }
}

/// The file mask of a search from the two fields: globs or folders separated by commas.
/// A folder (`src`, `crates/xm_text`) stands for every file in it; one without `/` is a
/// folder of that name anywhere.
fn file_mask(include: &str, exclude: &str) -> String {
    let globs = |field: &str, prefix: &'static str| -> Vec<String> {
        let entries = field
            .split(',')
            .map(|entry| entry.trim().trim_end_matches('/'));
        let entries = entries.filter(|entry| !entry.is_empty());
        let globs = entries.flat_map(move |entry| {
            let inside = match entry.contains('/') {
                true => format!("{entry}/**"),
                false => format!("**/{entry}/**"),
            };
            [format!("{prefix}{entry}"), format!("{prefix}{inside}")]
        });
        globs.collect()
    };
    let mut mask = globs(include, "");
    mask.extend(globs(exclude, "!"));
    mask.join(",")
}

/// What a result shows of its line: without the indentation, and at most [`MAX_PREVIEW`]
/// bytes; with the matches moved to fit.
fn preview(line: &LineMatch) -> (SharedString, Vec<Range<usize>>) {
    let start = line.text.len() - line.text.trim_start().len();
    let mut end = line.text.len().min(start + MAX_PREVIEW);
    while !line.text.is_char_boundary(end) {
        end -= 1;
    }
    let ranges = line
        .ranges
        .iter()
        .filter(|range| range.start >= start && range.end <= end);
    let ranges = ranges.map(|range| range.start - start..range.end - start);
    (line.text[start..end].to_string().into(), ranges.collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn include_and_exclude_fields_become_a_file_mask() {
        assert_eq!(file_mask("", ""), "");
        assert_eq!(file_mask("*.rs", ""), "*.rs,**/*.rs/**");
        assert_eq!(
            file_mask("src/, crates/xm_text", ""),
            "src,**/src/**,crates/xm_text,crates/xm_text/**"
        );
        assert_eq!(file_mask("", "target"), "!target,!**/target/**");
    }

    #[test]
    fn a_preview_drops_the_indentation() {
        let line = LineMatch {
            line: 0,
            text: "    let x = 1;".into(),
            ranges: std::iter::once(8..9).collect(),
        };
        let (text, ranges) = preview(&line);
        assert_eq!(text.as_ref(), "let x = 1;");
        assert_eq!((ranges[0].start, ranges[0].end, ranges.len()), (4, 5, 1));
    }
}
