//! Go to File: a popup to open any file of the project by typing part of its name.
//!
//! Like the command palette, it is a single-line [`Editor`] for the query over a list, and
//! it does nothing itself: it emits [`FinderEvent`]s and the workspace, which owns it,
//! closes it and opens the file.
//!
//! A project can have a great many files, so the list is never filtered while handling a
//! key: every change to the query starts the filtering in the background and the rows are
//! replaced when it is done. A query typed meanwhile drops the one before it.
//!
//! A query ending in `:line` opens the file at that line; Cmd+Enter opens it in a split.
//!
//! Files opened recently come first among those that match equally well, so with nothing
//! typed the list starts with them, most recent first.

use std::collections::HashMap;
use std::sync::Arc;

use gpui::{
    Context, Entity, EventEmitter, Focusable, FontWeight, HighlightStyle, KeyDownEvent,
    MouseButton, MouseDownEvent, SharedString, StyledText, Subscription, Task, Window, div,
    prelude::*, px,
};
use xm_editor::{Editor, EditorEvent};

use crate::fuzzy_path::filter_paths;

/// Rows shown at once; the list scrolls with the selection beyond that.
const MAX_VISIBLE_ROWS: usize = 12;

/// How many matches are kept. Nobody goes down a longer list: they type one more letter.
const MAX_MATCHES: usize = 100;

pub enum FinderEvent {
    /// The user gave up (Escape).
    Dismissed,
    /// The user chose this file.
    Confirmed(ChosenFile),
}

/// The file the user chose, and how to open it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChosenFile {
    /// Its path from the root of the project.
    pub path: SharedString,
    /// The line to put the cursor on, counted from zero, when the query ended in `:line`.
    pub line: Option<usize>,
    /// Whether to open it in a new pane beside the active one (Cmd+Enter).
    pub split: bool,
}

/// The part of the query that names the file, and the line it asks for: `main.rs:12` is
/// `main.rs` at line 12 (counted from one, as the user sees lines). A `:` with no number
/// yet, as while typing one, is left out of the name too.
fn split_line(query: &str) -> (&str, Option<usize>) {
    let Some((name, line)) = query.trim_end().rsplit_once(':') else {
        return (query, None);
    };
    if line.is_empty() {
        return (name, None);
    }
    match line.parse::<usize>() {
        Ok(line) => (name, Some(line)),
        Err(_) => (query, None),
    }
}

/// A file that matches the query.
struct FoundFile {
    path: SharedString,
    /// Where the characters of the query are in `path`, to highlight them.
    positions: Vec<usize>,
}

pub struct FileFinder {
    /// Every file of the project, as the index last listed them. `None` when no folder is
    /// open.
    files: Option<Arc<Vec<String>>>,
    /// The version of the index `files` came from; zero while it is still listing.
    version: u64,
    /// Files opened recently, most recent first, named like those in `files`.
    recent: Arc<Vec<String>>,
    /// Where the user types what to look for.
    query_editor: Entity<Editor>,
    /// The best matches of the query, best first.
    matches: Vec<FoundFile>,
    /// Index into `matches` of the highlighted row.
    selected: usize,
    /// The filtering in progress. Replacing it drops, and so cancels, the one before.
    filtering: Option<Task<()>>,
    /// Listening to the query being edited; kept because dropping it stops it.
    _query_subscription: Subscription,
}

impl EventEmitter<FinderEvent> for FileFinder {}

impl FileFinder {
    /// `files` and `version` are those of the project's index, if a folder is open;
    /// `recent` the files opened recently, most recent first.
    pub fn new(
        files: Option<(Arc<Vec<String>>, u64)>,
        recent: Arc<Vec<String>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let query_editor = cx.new(|cx| {
            let mut editor = Editor::single_line(window, cx);
            editor.set_placeholder("Type the name of a file");
            editor
        });
        query_editor.focus_handle(cx).focus(window);
        let query_subscription = cx.subscribe(&query_editor, |finder, _, event, cx| {
            if matches!(event, EditorEvent::Edited) {
                finder.update_matches(cx);
            }
        });
        let (files, version) = files.unzip();
        let mut finder = Self {
            files,
            version: version.unwrap_or(0),
            recent,
            query_editor,
            matches: Vec::new(),
            selected: 0,
            filtering: None,
            _query_subscription: query_subscription,
        };
        finder.update_matches(cx);
        finder
    }

    /// The version of the index the list of files came from.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// Takes a new list from the index: files were created or deleted, or the first
    /// listing is done.
    pub fn set_files(&mut self, files: Arc<Vec<String>>, version: u64, cx: &mut Context<Self>) {
        self.files = Some(files);
        self.version = version;
        self.update_matches(cx);
    }

    /// The paths of the rows, best match first.
    #[cfg(test)]
    pub(crate) fn rows(&self) -> Vec<&str> {
        self.matches
            .iter()
            .map(|found| found.path.as_ref())
            .collect()
    }

    /// Filters the files with the query, in the background; the rows change when it is
    /// done, with the best match selected.
    fn update_matches(&mut self, cx: &mut Context<Self>) {
        let Some(files) = self.files.clone() else {
            return;
        };
        let query = self.query_editor.read(cx).buffer().text();
        let query = split_line(&query).0.to_string();
        let recent = self.recent.clone();
        let filter = cx.background_spawn(async move {
            let mut found = filter_paths(&query, files.iter().map(String::as_str));
            // Among equal scores, the most recently opened first; the rest stay as they were.
            // With nothing typed every score is equal.
            let recency: HashMap<&str, usize> = recent
                .iter()
                .enumerate()
                .map(|(rank, path)| (path.as_str(), rank))
                .collect();
            let recency = |index: usize| recency.get(files[index].as_str()).copied();
            found.sort_by_key(|(index, found)| {
                let rank = recency(*index).unwrap_or(usize::MAX);
                (std::cmp::Reverse(found.score), rank)
            });
            found.truncate(MAX_MATCHES);
            let found = found.into_iter().map(|(index, found)| FoundFile {
                path: files[index].clone().into(),
                positions: found.positions,
            });
            found.collect::<Vec<_>>()
        });
        self.filtering = Some(cx.spawn(async move |finder, cx| {
            let matches = filter.await;
            let _ = finder.update(cx, |finder, cx| {
                finder.matches = matches;
                finder.selected = 0;
                cx.notify();
            });
        }));
    }

    fn confirm(&mut self, row: usize, split: bool, cx: &mut Context<Self>) {
        if let Some(found) = self.matches.get(row) {
            let query = self.query_editor.read(cx).buffer().text();
            let line = split_line(&query).1.map(|line| line.saturating_sub(1));
            let path = found.path.clone();
            cx.emit(FinderEvent::Confirmed(ChosenFile { path, line, split }));
        }
    }

    /// The keys the query editor does not handle arrive here, because the editor's element
    /// is inside the popup's and an unhandled key goes on to the elements around.
    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => cx.emit(FinderEvent::Dismissed),
            "enter" => {
                let split = event.keystroke.modifiers.platform;
                self.confirm(self.selected, split, cx)
            }
            "down" => self.selected = (self.selected + 1).min(self.matches.len().saturating_sub(1)),
            "up" => self.selected = self.selected.saturating_sub(1),
            // Anything else is not ours: text goes on to the editor as typed input.
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// What to say instead of rows, when there are none.
    fn empty_message(&self) -> Option<&'static str> {
        match &self.files {
            _ if !self.matches.is_empty() => None,
            None => Some("Open a folder to find its files"),
            Some(_) if self.version == 0 => Some("Listing the files of the project..."),
            Some(_) => Some("No matching files"),
        }
    }
}

impl Render for FileFinder {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = xm_theme::colors(cx);
        let input = div()
            .m_2()
            .px_2()
            .py_1()
            .rounded_sm()
            .bg(colors.input_background)
            .child(self.query_editor.clone());

        // The characters the query matched stand out.
        let matched = HighlightStyle {
            color: Some(colors.accent),
            font_weight: Some(FontWeight::BOLD),
            ..HighlightStyle::default()
        };
        // Show a window of rows that always contains the selected one.
        let first_visible = (self.selected + 1).saturating_sub(MAX_VISIBLE_ROWS);
        let rows = self.matches.iter().enumerate();
        let rows = rows.skip(first_visible).take(MAX_VISIBLE_ROWS);
        let rows = rows.map(|(row, found)| {
            let highlights = found.positions.iter().filter_map(|&at| {
                let character = found.path.get(at..)?.chars().next()?;
                Some((at..at + character.len_utf8(), matched))
            });
            let path = StyledText::new(found.path.clone()).with_highlights(highlights);
            div()
                .px_3()
                .py_1()
                .cursor_pointer()
                .whitespace_nowrap()
                .overflow_hidden()
                .when(row == self.selected, |this| {
                    this.bg(colors.list_selection_background)
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, _window, cx| {
                        this.confirm(row, false, cx)
                    }),
                )
                .child(path)
        });
        let rows: Vec<_> = rows.collect();

        div()
            .on_key_down(cx.listener(Self::on_key_down))
            .w(px(620.0))
            .flex()
            .flex_col()
            .pb_1()
            .bg(colors.elevated_background)
            .border_1()
            .border_color(colors.elevated_border)
            .rounded_md()
            .shadow_lg()
            .child(input)
            .children(self.empty_message().map(|message| {
                div()
                    .px_3()
                    .py_1()
                    .text_color(colors.text_muted)
                    .child(message)
            }))
            .children(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::split_line;

    #[test]
    fn a_line_number_is_split_off_the_query() {
        assert_eq!(split_line("main.rs:12"), ("main.rs", Some(12)));
        assert_eq!(split_line("main.rs:12 "), ("main.rs", Some(12)));
        // While the number is being typed.
        assert_eq!(split_line("main.rs:"), ("main.rs", None));
        assert_eq!(split_line("main.rs"), ("main.rs", None));
        // Not a number: the colon is part of what to look for.
        assert_eq!(split_line("a:b"), ("a:b", None));
        assert_eq!(split_line(":3"), ("", Some(3)));
    }
}
