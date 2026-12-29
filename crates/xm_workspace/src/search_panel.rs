//! The Search panel: Find in Files, like VS Code's Search view.
//!
//! A query field with three toggles (match case, whole word, regular expression), the files
//! to include and to exclude, and the results as a tree. As in VS Code, only the query shows
//! at first: the arrow beside it opens the replace field, and `···` under it the include and
//! exclude fields and the tick for the files git ignores, which apply whether shown or not. Then
//! the results, as a tree: each file with the lines that
//! match, the matches highlighted. Every change starts a new search, a moment after the
//! user stops typing; the search runs on a thread of its own ([`TextSearch`]) and the files
//! are added as they are found. A new search drops the one before, which stops it.
//!
//! A result is opened with a click or Enter, the match selected in its editor; Up and Down
//! move through the tree, and Next/Previous Search Result (F4 / Shift+F4) walk through every
//! match from anywhere. Its buttons are Refresh, Clear and Collapse/Expand All, and a result
//! or a file can be dismissed from the list with the `×` shown on its row.
//!
//! With the replace field shown (the arrow, or Replace in Files: Cmd+Shift+H), each match
//! shows struck through with its replacement after it, and a line, a file or everything can
//! be replaced; see `replace.rs` for how the files are changed.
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
    KeyDownEvent, MouseButton, MouseDownEvent, ScrollStrategy, SharedString, StyledText,
    Subscription, Task, UniformListScrollHandle, WeakEntity, Window, div, prelude::*, px,
    uniform_list,
};
use gpui::{Div, PromptLevel, StrikethroughStyle};
use xm_editor::{Editor, EditorEvent};
use xm_icons::Icon;
use xm_project::{
    FileMatches, FileNames, LineMatch, Replacer, SearchQuery, SearchScope, TextSearch, walk_order,
};
use xm_text::{Point, Selection};

use crate::excludes::{FILES_EXCLUDE_KEY, SEARCH_EXCLUDE_KEY, changes, excludes};
use crate::go_to_file::include_ignored_box;
use crate::replace::FileReplacement;
use crate::{PanelButton, Workspace};

/// How long the user must stop typing before the search starts.
const DEBOUNCE: Duration = Duration::from_millis(150);

/// How much of a line a result shows, in bytes. Minified files have very long lines.
const MAX_PREVIEW: usize = 300;

/// How many results are listed: the search stops there. A common word has millions in a large
/// project, which nobody reads and all have to be kept.
const MAX_RESULTS: usize = 20_000;

/// How many bytes the lines that are listed have, and the search stops there too. What a build
/// made can be one line of many MB, and lines are kept whole for what replaces in them.
const MAX_KEPT: usize = 64 * 1024 * 1024;

/// A file with matches, as the panel shows it.
struct FileResult {
    path: SharedString,
    lines: Vec<LineMatch>,
    collapsed: bool,
}

impl FileResult {
    /// Which of its lines is line `line` of the file with that text, if one is.
    fn row_of(&self, line: usize, text: &str) -> Option<usize> {
        let lines = &self.lines;
        lines
            .iter()
            .position(|it| it.line == line && it.text == text)
    }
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
    /// What to replace the matches with.
    replace_editor: Entity<Editor>,
    /// Makes the replacement of each match, while the replace field shows; `None` when it
    /// is hidden or the query is not a valid regular expression.
    replacer: Option<Replacer>,
    /// What the last replacement did, until the next search.
    notice: Option<SharedString>,
    include_editor: Entity<Editor>,
    exclude_editor: Entity<Editor>,
    /// The replace field shows.
    replace_open: bool,
    /// The include and exclude fields show.
    details_open: bool,
    match_case: bool,
    whole_word: bool,
    regex: bool,
    /// What git ignores is searched too.
    include_ignored: bool,
    results: Vec<FileResult>,
    /// How many matches the search has given.
    found: usize,
    /// How many bytes the lines have that it was given.
    kept: usize,
    /// It stopped at [`MAX_RESULTS`] or [`MAX_KEPT`]: there are more.
    is_cut: bool,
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
                    panel.update_replacer(cx);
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
        let replace = cx.subscribe(&replace_editor, |panel, _, event, cx| {
            if matches!(event, EditorEvent::Edited) {
                panel.update_replacer(cx);
            }
        });
        // What the settings or the plugins leave out changed: what is found too.
        let plugins_changed = cx.observe_global::<crate::PluginExcludes>(|panel: &mut Self, cx| {
            panel.start_search(Duration::ZERO, cx);
        });
        let excludes_changed = xm_settings::Settings::global(cx).map(|settings| {
            cx.subscribe(&settings, |panel: &mut Self, _, event, cx| {
                if changes(event, &[FILES_EXCLUDE_KEY, SEARCH_EXCLUDE_KEY]) {
                    panel.start_search(Duration::ZERO, cx);
                }
            })
        });
        Self {
            workspace,
            query_editor,
            replace_editor,
            replacer: None,
            notice: None,
            include_editor,
            exclude_editor,
            replace_open: false,
            details_open: false,
            match_case: false,
            whole_word: false,
            regex: false,
            include_ignored: false,
            results: Vec::new(),
            found: 0,
            kept: 0,
            is_cut: false,
            error: None,
            searching: false,
            search: None,
            scroll_handle: UniformListScrollHandle::new(),
            selected: None,
            results_focus: cx.focus_handle(),
            _subscriptions: [query, include, exclude, replace]
                .into_iter()
                .chain(excludes_changed)
                .chain([plugins_changed])
                .collect(),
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
        self.update_replacer(cx);
        self.start_search(Duration::ZERO, cx);
        cx.notify();
    }

    /// Ticks or unticks "Include ignored files".
    pub(crate) fn toggle_include_ignored(&mut self, cx: &mut Context<Self>) {
        self.include_ignored = !self.include_ignored;
        self.start_search(Duration::ZERO, cx);
        cx.notify();
    }

    /// The query as the field and the toggles say.
    fn query(&self, cx: &App) -> SearchQuery {
        SearchQuery {
            text: self.query_editor.read(cx).buffer().text(),
            regex: self.regex,
            match_case: self.match_case,
            whole_word: self.whole_word,
        }
    }

    /// Makes the replacer again, for a new query or replacement text.
    fn update_replacer(&mut self, cx: &mut Context<Self>) {
        self.replacer = match self.replace_open {
            true => {
                let template = self.replace_editor.read(cx).buffer().text();
                Replacer::new(&self.query(cx), &template).ok()
            }
            false => None,
        };
        cx.notify();
    }

    /// Searches again with what the fields and toggles say, after `delay`.
    fn start_search(&mut self, delay: Duration, cx: &mut Context<Self>) {
        let text = |editor: &Entity<Editor>| editor.read(cx).buffer().text();
        let query = self.query(cx);
        // In a folder of another machine, that machine finds the files to look in.
        let workspace = self.workspace.upgrade();
        let include_ignored = self.include_ignored;
        let there = workspace.map(|it| it.read(cx).search_there(&query, include_ignored));
        let there = match there {
            Some(Err(why)) => {
                self.search = None;
                self.results.clear();
                (self.searching, self.is_cut) = (false, false);
                self.selected = None;
                self.notice = Some(why.into());
                return cx.notify();
            }
            Some(Ok(there)) => there,
            None => None,
        };
        let mut scope = SearchScope {
            added: Vec::new(),
            folder: None,
            file_mask: file_mask(&text(&self.include_editor), &text(&self.exclude_editor)),
            exclude: Vec::new(),
            include_ignored,
        };
        let project = self.workspace.upgrade().and_then(|workspace| {
            let workspace = workspace.read(cx);
            let project = workspace.project()?;
            let root = project.entry(project.root()).path().to_path_buf();
            scope.added = workspace.added_folders();
            let keys = [FILES_EXCLUDE_KEY, SEARCH_EXCLUDE_KEY];
            scope.exclude = excludes(&keys, workspace.settings_project.as_deref(), cx);
            Some((root, workspace.unsaved_texts(cx)))
        });
        self.search = Some(cx.spawn(async move |panel, cx| {
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            let search = project.map(|(root, unsaved)| match there {
                Some((files, candidates)) => {
                    TextSearch::start_in(root, &query, &scope, unsaved, files, candidates)
                }
                None => TextSearch::start(root, &query, &scope, unsaved),
            });
            let started = panel.update(cx, |panel, cx| {
                panel.results.clear();
                (panel.found, panel.kept, panel.is_cut) = (0, 0, false);
                panel.selected = None;
                panel.notice = None;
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
            // A new query, or none, drops this task while the search is waited on over
            // there: this is what stops it then, and what runs for it on another machine.
            let _stops = search.stops_when_dropped();
            // `TextSearch` waits for each file: on a background thread, one at a time.
            let search = Arc::new(Mutex::new(search));
            loop {
                let searched = search.clone();
                let next = cx.background_spawn(async move {
                    let mut search = searched.lock().unwrap_or_else(PoisonError::into_inner);
                    // Why it ended, if it could not look everywhere.
                    search.next().ok_or_else(|| search.problem())
                });
                let (file, problem) = match next.await {
                    Ok(file) => (Some(file), None),
                    Err(problem) => (None, problem),
                };
                let added = panel.update(cx, |panel, cx| {
                    panel.error = problem.map(Into::into).or(panel.error.take());
                    panel.searching = panel.add_file(file, cx);
                    panel.searching
                });
                if !matches!(added, Ok(true)) {
                    return;
                }
            }
        }));
    }

    /// How the files of the results are named.
    fn file_names(&self, cx: &App) -> FileNames {
        let workspace = self.workspace.upgrade();
        let names = workspace.map(|workspace| workspace.read(cx).file_names());
        names.unwrap_or_default()
    }

    /// Adds a file to the results; `false` if the search is over, there being none or
    /// too many already.
    /// It goes where a walk of the folder has it: the files of another machine come as
    /// they are found there, in any order.
    fn add_file(&mut self, file: Option<FileMatches>, cx: &mut Context<Self>) -> bool {
        cx.notify();
        let Some(mut file) = file else {
            return false;
        };
        let all = file.lines.len();
        // A line is whole or not there: the last can go over it.
        file.lines.retain(|line| {
            let fits = self.found < MAX_RESULTS && self.kept < MAX_KEPT;
            if fits {
                self.found += line.ranges.len();
                self.kept += line.text.len();
            }
            fits
        });
        self.is_cut = file.lines.len() < all;
        file.lines.shrink_to_fit();
        if file.lines.is_empty() {
            return false;
        }
        let before = |listed: &FileResult| walk_order(&listed.path, &file.path).is_lt();
        let at = self.results.partition_point(before);
        // The rows from there on are one file further down.
        if let Some((Row::File(index) | Row::Line(index, _), _)) = &mut self.selected
            && *index >= at
        {
            *index += 1;
        }
        let result = FileResult {
            path: file.path.into(),
            lines: file.lines,
            collapsed: false,
        };
        self.results.insert(at, result);
        !self.is_cut
    }

    /// Shows or hides the replace field.
    pub(crate) fn toggle_replace(&mut self, cx: &mut Context<Self>) {
        self.replace_open = !self.replace_open;
        self.update_replacer(cx);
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

    /// What to give [`SidePanelRegistry::set_buttons`](crate::SidePanelRegistry::set_buttons).
    pub fn buttons() -> Vec<PanelButton> {
        let button = |id, title, icon, on_click: fn(&mut Self, &mut Context<Self>)| {
            PanelButton::new(id, title, icon, move |panel: &mut Self, _, cx| {
                on_click(panel, cx)
            })
        };
        vec![
            button("search-refresh", "Refresh", Icon::RotateCw, Self::refresh),
            button("search-clear", "Clear", Icon::X, Self::clear),
            button(
                "search-collapse-all",
                "Collapse or Expand All",
                Icon::ChevronsDownUp,
                Self::toggle_all,
            ),
        ]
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
        (self.searching, self.is_cut) = (false, false);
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

    /// Whether there is a match to go to.
    pub(crate) fn has_results(&self) -> bool {
        !self.results.is_empty()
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
    pub(crate) fn selected_text(&self, cx: &App) -> Option<(String, usize)> {
        let (row, matched) = self.selected?;
        let at = self.rows().iter().position(|&r| r == row)?;
        Some((self.rows_text(cx)[at].clone(), matched))
    }

    /// Highlights the first row and gives the results the keyboard.
    #[cfg(test)]
    pub(crate) fn focus_results(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.selected = self.rows().first().map(|&row| (row, 0));
        self.results_focus.focus(window);
        cx.notify();
    }

    /// What replaces each match of `line`, for the results to show: only once some
    /// replacement text is typed, though replacing with nothing deletes the matches.
    fn shown_replacements(&self, line: &LineMatch, cx: &App) -> Option<Vec<String>> {
        let typed = !self.replace_editor.read(cx).buffer().is_empty();
        self.replacements(line).filter(|_| typed)
    }

    /// What replaces each match of `line`, while the replace field shows.
    fn replacements(&self, line: &LineMatch) -> Option<Vec<String>> {
        let replacer = self.replacer.as_ref()?;
        let each = line.ranges.iter();
        Some(
            each.map(|range| replacer.replacement(&line.text, range.clone()))
                .collect(),
        )
    }

    /// Shows the replace field (Replace in Files).
    pub(crate) fn open_replace(&mut self, cx: &mut Context<Self>) {
        if !self.replace_open {
            self.toggle_replace(cx);
        }
    }

    /// Replaces the matches of these rows: a line's, or all of a file's. They leave the
    /// list, and what was done is said under the fields.
    pub(crate) fn replace_rows(&mut self, rows: &[Row], cx: &mut Context<Self>) {
        let mut files: Vec<FileReplacement> = Vec::new();
        let mut done: Vec<Row> = Vec::new();
        // The lines that are replaced: the name of their file, their number and text.
        let mut changed: Vec<(String, usize, String)> = Vec::new();
        for &row in rows {
            let (file, lines) = match row {
                Row::File(file) => (file, 0..self.results[file].lines.len()),
                Row::Line(file, line) => (file, line..line + 1),
            };
            let result = &self.results[file];
            let lines = result.lines[lines].iter().map(|line| {
                let replacements = self.replacements(line).unwrap_or_default();
                (line.clone(), replacements)
            });
            let path = result.path.to_string();
            let lines: Vec<_> = lines.collect();
            for (line, _) in &lines {
                changed.push((path.clone(), line.line, line.text.clone()));
            }
            match files.last_mut() {
                Some(last) if last.path == path => last.lines.extend(lines),
                _ => files.push(FileReplacement { path, lines }),
            }
            done.push(row);
        }
        if self.replacer.is_none() || files.is_empty() {
            return;
        }
        let panel = cx.entity().downgrade();
        let replaced = move |_: &mut Workspace,
                             report: crate::replace::ReplaceReport,
                             cx: &mut Context<Workspace>| {
            // Once the workspace is done with this: the panel may be the one that asked.
            cx.defer(move |cx| {
                let _ = panel.update(cx, |panel, cx| {
                    // From the last, so the rows before keep their place.
                    for row in done.into_iter().rev() {
                        panel.dismiss(row, cx);
                    }
                    panel.notice = Some(report.to_string().into());
                    panel.dismiss_under_other_names(changed, cx);
                    cx.notify();
                });
            });
        };
        let _ = self.workspace.update(cx, |workspace, cx| {
            workspace.apply_replacements(files, cx, replaced);
        });
    }

    /// The file of a line that was replaced may be listed under another name too, its own
    /// and that of a link to it: the same line there no longer has the text its row shows,
    /// and leaves the list. Only rows with such a line make the files be asked which file
    /// each name leads to.
    fn dismiss_under_other_names(
        &mut self,
        changed: Vec<(String, usize, String)>,
        cx: &mut Context<Self>,
    ) {
        let has = |file: &FileResult, (path, line, text): &(String, usize, String)| {
            file.path.as_ref() != path.as_str() && file.row_of(*line, text).is_some()
        };
        let others = self.results.iter();
        let others = others.filter(|file| changed.iter().any(|line| has(file, line)));
        let mut names: Vec<String> = others.map(|file| file.path.to_string()).collect();
        let Some(workspace) = self.workspace.upgrade().filter(|_| !names.is_empty()) else {
            return;
        };
        names.extend(changed.iter().map(|(path, ..)| path.clone()));
        names.sort();
        names.dedup();
        let panel = cx.entity().downgrade();
        workspace.update(cx, |workspace, cx| {
            let Some(project) = workspace.project() else {
                return;
            };
            let root = project.entry(project.root()).path().to_path_buf();
            let files = workspace.files();
            let asked = names.iter().map(|name| files.real_path(&root.join(name)));
            let asked = Box::pin(futures::future::join_all(asked));
            workspace.when_files(asked, cx, move |_, real, cx| {
                let real = names.into_iter().zip(real);
                let real: HashMap<String, PathBuf> = real
                    .filter_map(|(name, real)| Some((name, real.ok()?)))
                    .collect();
                // Once the workspace is done with this: the panel may be the one that asked.
                cx.defer(move |cx| {
                    let _ = panel.update(cx, |panel, cx| {
                        for (path, line, text) in &changed {
                            let Some(file) = real.get(path) else {
                                continue;
                            };
                            // From the last, so the files before keep their place.
                            for index in (0..panel.results.len()).rev() {
                                let listed = &panel.results[index];
                                let same = listed.path.as_ref() != path.as_str()
                                    && real.get(listed.path.as_ref()) == Some(file);
                                if let Some(row) = listed.row_of(*line, text).filter(|_| same) {
                                    panel.dismiss(Row::Line(index, row), cx);
                                }
                            }
                        }
                    });
                });
            });
        });
    }

    /// Replace All, once the user confirms.
    pub(crate) fn replace_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let listed = self.count();
        let (matches, files) = listed;
        if self.replacer.is_none() || matches == 0 {
            return;
        }
        // What is asked is what is replaced.
        if self.searching {
            self.notice = Some("Replace All has to wait until the search ends.".into());
            cx.notify();
            return;
        }
        let with = self.replace_editor.read(cx).buffer().text();
        let the_first = if self.is_cut { "the first " } else { "" };
        let message = format!(
            "Replace {the_first}{matches} occurrence{} across {files} file{} with '{with}'?",
            if matches == 1 { "" } else { "s" },
            if files == 1 { "" } else { "s" },
        );
        let mut detail = "Files that are not open are changed on disk. \
                          Undo in any of the changed files takes all of it back."
            .to_owned();
        if self.include_ignored {
            detail += " Files that git ignores can be among them, as those of installed packages, \
                       which other projects may share.";
        }
        if self.is_cut {
            detail += " There are more occurrences, which are not listed and stay as they are.";
        }
        let answer = window.prompt(
            PromptLevel::Warning,
            &message,
            Some(&detail),
            &["Replace", "Cancel"],
            cx,
        );
        cx.spawn(async move |panel, cx| {
            if answer.await != Ok(0) {
                return;
            }
            let _ = panel.update(cx, |panel, cx| {
                if panel.searching || panel.count() != listed {
                    panel.notice =
                        Some("The results changed meanwhile: nothing was replaced.".into());
                    cx.notify();
                    return;
                }
                let rows: Vec<Row> = (0..panel.results.len()).map(Row::File).collect();
                panel.replace_rows(&rows, cx);
            });
        })
        .detach();
    }

    #[cfg(test)]
    pub(crate) fn is_searching(&self) -> bool {
        self.searching
    }

    /// What the last replacement did.
    #[cfg(test)]
    pub(crate) fn notice(&self) -> Option<&str> {
        self.notice.as_ref().map(|notice| notice.as_ref())
    }

    /// How many matches are listed, and in how many files.
    fn count(&self) -> (usize, usize) {
        let lines = self.results.iter().flat_map(|file| &file.lines);
        let matches = lines.map(|line| line.ranges.len()).sum();
        (matches, self.results.len())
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
        let (matches, files) = self.count();
        let count = |count: usize, what: &str| match count {
            1 => format!("1 {what}"),
            _ => format!("{count} {what}s"),
        };
        if files > 0 {
            let (matches, files) = (count(matches, "result"), count(files, "file"));
            Some(match self.is_cut {
                true => format!(
                    "{matches} in {files}, and there are more: make the search narrower to see them"
                ),
                false => format!("{matches} in {files}"),
            })
        } else if self.is_cut {
            // Those that were listed were replaced or taken off.
            Some("There are more results: refresh, or make the search narrower".into())
        } else if self.searching {
            Some("Searching...".into())
        } else if self.query_editor.read(cx).buffer().is_empty() {
            None
        } else {
            // Without a folder, or its machine, nothing was searched at all.
            let workspace = self.workspace.upgrade();
            let has_folder = workspace.is_some_and(|it| it.read(cx).project().is_some());
            let is_partly = !self.include_ignored && has_folder && self.search.is_some();
            // Nothing else says so while the tick is not shown.
            Some(match is_partly {
                true => "No results found. Ignored files were not searched.".into(),
                false => "No results found".into(),
            })
        }
    }

    /// The rows as text, for tests: files as their path, lines indented with the matches
    /// in brackets.
    #[cfg(test)]
    pub(crate) fn rows_text(&self, cx: &App) -> Vec<String> {
        let names = self.file_names(cx);
        let rows = self.rows().into_iter().map(|row| match row {
            Row::File(file) => names.shown(&self.results[file].path).to_owned(),
            Row::Line(file, line) => {
                let line = &self.results[file].lines[line];
                let replacements = self.shown_replacements(line, cx);
                let mut text = line.text.clone();
                for (index, range) in line.ranges.iter().enumerate().rev() {
                    let new = replacements.as_ref().map(|new| format!("→{}", new[index]));
                    text.insert_str(range.end, &format!("{}]", new.unwrap_or_default()));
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

    /// The query, include, exclude and replace fields.
    #[cfg(test)]
    pub(crate) fn fields(&self) -> [Entity<Editor>; 4] {
        let fields = [
            &self.query_editor,
            &self.include_editor,
            &self.exclude_editor,
            &self.replace_editor,
        ];
        fields.map(Entity::clone)
    }

    fn render_rows(&mut self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let colors = xm_theme::colors(cx);
        let rows = self.rows();
        let selected = self.selected.map(|(row, _)| row);
        let replacing = self.replacer.is_some();
        let names = self.file_names(cx);
        rows[range]
            .iter()
            .map(|&row| {
                // Shown on the row under the mouse while replacing: replaces what it shows.
                let replace = div()
                    .id("replace")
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
                            this.replace_rows(&[row], cx);
                            window.prevent_default();
                            cx.stop_propagation();
                        }),
                    )
                    .child("⇄");
                let replace = replacing.then_some(replace);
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
                    .h(xm_theme::sizes(cx).row_height)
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
                        let shown = names.shown(&file.path);
                        let (folder, name) = shown.rsplit_once('/').unwrap_or(("", shown));
                        let (folder, name) = (folder.to_owned(), name.to_owned());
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
                            .children(replace)
                            .child(dismiss)
                    }
                    Row::Line(file, line) => {
                        let found = &self.results[file].lines[line];
                        let replacements = self.shown_replacements(found, cx);
                        let (text, marks) = preview(found, replacements.as_deref());
                        let highlights = marks
                            .into_iter()
                            .map(|(range, mark)| (range, mark_style(mark, cx)));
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
                            .children(replace)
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

/// The box of a field of the panel: as wide as there is room.
fn field(cx: &App) -> Div {
    xm_theme::field(cx).flex_1().min_w_0().gap_1()
}

impl Render for SearchPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = xm_theme::colors(cx);
        // Each as wide as there is room, around its editor.
        let around = |editor: &Entity<Editor>| div().flex_1().min_w_0().child(editor.clone());
        let label = |text: &'static str| div().text_xs().text_color(colors.text_muted).child(text);
        let query = field(cx)
            .child(around(&self.query_editor))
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
                    .child(div().flex().child(query))
                    .when(self.replace_open, |this| {
                        let replace_all = div()
                            .id("replace-all")
                            .flex_none()
                            .px_1()
                            .rounded_sm()
                            .cursor_pointer()
                            .text_color(colors.text_muted)
                            .hover(|style| style.bg(colors.border))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                                    this.replace_all(window, cx);
                                    window.prevent_default();
                                }),
                            )
                            .child("⇄");
                        this.child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(field(cx).child(around(&self.replace_editor)))
                                .child(replace_all),
                        )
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
                .child(
                    div()
                        .flex()
                        .child(field(cx).child(around(&self.include_editor))),
                )
                .child(label("files to exclude").mt_1())
                .child(
                    div()
                        .flex()
                        .child(field(cx).child(around(&self.exclude_editor))),
                )
                .child(
                    include_ignored_box(self.include_ignored, cx)
                        .mt_1()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _: &MouseDownEvent, window, cx| {
                                this.toggle_include_ignored(cx);
                                // The field keeps the keyboard.
                                window.prevent_default();
                            }),
                        ),
                )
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
        div()
            .size_full()
            .flex()
            .flex_col()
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
                    .children(status.map(|status| status.pl(px(20.0)).text_xs()))
                    .children(self.notice.clone().map(|notice| {
                        div()
                            .pl(px(20.0))
                            .text_xs()
                            .text_color(colors.text_muted)
                            .child(notice)
                    })),
            )
            .child(results)
    }
}

impl Workspace {
    /// Find in Files: shows the Search panel and puts the keyboard in its query, filled
    /// with the text selected in the editor if any (on one line).
    pub fn find_in_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_search(false, window, cx);
    }

    /// Replace in Files: Find in Files with the replace field shown.
    pub fn replace_in_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_search(true, window, cx);
    }

    fn show_search(&mut self, replace: bool, window: &mut Window, cx: &mut Context<Self>) {
        let editor = self.active_editor(cx);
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
            panel.update(cx, |panel, cx| {
                if replace {
                    panel.open_replace(cx);
                }
                panel.focus_query(selected, window, cx)
            });
        }
    }

    /// Opens a file of the project, by its name in the list, with the match at `columns` of
    /// `line` selected. A file changed since the search gets the nearest place that exists.
    pub(crate) fn open_search_match(
        &mut self,
        name: &str,
        line: usize,
        columns: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(project) = &self.project else {
            return;
        };
        let path = project.names().path_of(name);
        self.open_file(path, window, cx);
        self.in_active_editor(cx, move |_, editor, cx| {
            editor.update(cx, |editor, cx| {
                let buffer = editor.buffer();
                let line = line.min(buffer.line_count() - 1);
                let line_len = buffer.line_len(line).unwrap_or(0);
                let offset = |column: usize| {
                    let point = Point::new(line, column.min(line_len));
                    buffer.point_to_offset(point).unwrap_or(0)
                };
                let selection = Selection::new(offset(columns.start), offset(columns.end));
                editor.jump_to(selection, cx);
            });
        });
    }

    /// Next/Previous Search Result: the next match of the Search panel, opened.
    pub fn step_search_result(
        &mut self,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = self.panel_view(SearchPanel::ID).cloned();
        let panel = view.and_then(|view| view.downcast::<SearchPanel>().ok());
        let found = panel.and_then(|panel| panel.update(cx, |panel, cx| panel.step(forward, cx)));
        if let Some((path, line, range)) = found {
            self.open_search_match(&path, line, range, window, cx);
        }
    }

    /// A replacement was undone or redone: the Search panel searches again, so it shows the
    /// files as they are and no longer says what was replaced.
    pub(crate) fn refresh_search(&self, cx: &mut Context<Self>) {
        let view = self.panel_view(SearchPanel::ID).cloned();
        if let Some(panel) = view.and_then(|view| view.downcast::<SearchPanel>().ok()) {
            // Later: the panel reads this workspace.
            cx.defer(move |cx| panel.update(cx, |panel, cx| panel.refresh(cx)));
        }
    }

    /// The text of the files open with unsaved edits, by path, for searches to read
    /// instead of the disk.
    pub(crate) fn unsaved_texts(&self, cx: &App) -> HashMap<PathBuf, String> {
        let modified = self.open_files.iter().filter_map(|file| {
            let document = self.view_document(*file.views.first()?, cx)?;
            let document = document.read(cx);
            document
                .is_modified()
                .then(|| (file.path.clone(), document.buffer().text()))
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

/// How a part of a result's line is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mark {
    /// A match.
    Matched,
    /// A match that is to be replaced: struck through.
    Removed,
    /// What replaces it.
    Added,
}

/// What a part marked so looks like.
pub(crate) fn mark_style(mark: Mark, cx: &App) -> HighlightStyle {
    let colors = xm_theme::colors(cx);
    match mark {
        Mark::Matched => HighlightStyle {
            color: Some(colors.accent),
            font_weight: Some(FontWeight::BOLD),
            ..HighlightStyle::default()
        },
        Mark::Removed => HighlightStyle {
            color: Some(colors.text_muted),
            strikethrough: Some(StrikethroughStyle {
                thickness: px(1.0),
                color: Some(colors.text_muted),
            }),
            ..HighlightStyle::default()
        },
        Mark::Added => HighlightStyle {
            color: Some(colors.syntax.string),
            font_weight: Some(FontWeight::BOLD),
            ..HighlightStyle::default()
        },
    }
}

/// What a result shows of its line: without the indentation, and at most [`MAX_PREVIEW`]
/// bytes of it, with the matches marked. With `replacements` (one per match), each match is
/// followed by what replaces it.
pub(crate) fn preview(
    line: &LineMatch,
    replacements: Option<&[String]>,
) -> (SharedString, Vec<(Range<usize>, Mark)>) {
    let start = line.text.len() - line.text.trim_start().len();
    let mut end = line.text.len().min(start + MAX_PREVIEW);
    while !line.text.is_char_boundary(end) {
        end -= 1;
    }
    let (mut text, mut marks, mut copied) = (String::new(), Vec::new(), start);
    for (index, range) in line.ranges.iter().enumerate() {
        if range.start < start || range.end > end {
            continue;
        }
        text.push_str(&line.text[copied..range.start]);
        let mut mark = |part: &str, how| {
            marks.push((text.len()..text.len() + part.len(), how));
            text.push_str(part);
        };
        let replacement = replacements.and_then(|replacements| replacements.get(index));
        match replacement {
            Some(replacement) => {
                mark(&line.text[range.clone()], Mark::Removed);
                mark(replacement, Mark::Added);
            }
            None => mark(&line.text[range.clone()], Mark::Matched),
        }
        copied = range.end;
    }
    text.push_str(&line.text[copied..end]);
    (text.into(), marks)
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
        let (text, marks) = preview(&line, None);
        assert_eq!(text.as_ref(), "let x = 1;");
        assert_eq!(marks, [((4..5), Mark::Matched)]);
        // With a replacement, the old text and the new one after it.
        let (text, marks) = preview(&line, Some(&["yy".to_string()]));
        assert_eq!(text.as_ref(), "let xyy = 1;");
        assert_eq!(marks, [((4..5), Mark::Removed), ((5..7), Mark::Added)]);
    }
}
