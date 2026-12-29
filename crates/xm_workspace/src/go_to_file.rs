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
//! Files git ignores are left out unless the user ticks "Include ignored files"; the
//! workspace then has the index list them too.
//!
//! Files opened recently come first among those that match equally well, so with nothing
//! typed the list starts with them, most recent first.

use std::collections::HashMap;
use std::sync::Arc;

use gpui::{
    App, Context, Div, Entity, EventEmitter, Focusable, FontWeight, HighlightStyle, KeyDownEvent,
    MouseButton, MouseDownEvent, SharedString, Stateful, StyledText, Subscription, Task, Window,
    div, prelude::*, px,
};
use xm_editor::{Editor, EditorEvent};
use xm_project::{FileNames, HiddenBy, is_of_added};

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
    /// The user ticked (`true`) or unticked "Include ignored files": the list of files is
    /// to include those git ignores, or not. The popup stays open.
    IncludeIgnored(bool),
}

/// The file the user chose, and how to open it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChosenFile {
    /// Its name in the list ([`FileNames`]).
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
pub(crate) struct FoundFile {
    pub(crate) path: SharedString,
    /// What is shown of `path`.
    pub(crate) shown: SharedString,
    /// Where the characters of the query are in `shown`, to highlight them.
    pub(crate) positions: Vec<usize>,
}

/// The `most` files of `files` that match `query` best, best first. Among those that match
/// equally well, the most recently opened first (`recent`, most recent first), and those of
/// the first folder of the project before the others; the rest stay as they were. With nothing typed every one matches equally. The query is looked for
/// in what `names` shows of each.
pub(crate) fn best_files(
    query: &str,
    files: &[String],
    recent: &[String],
    names: &FileNames,
    most: usize,
) -> Vec<FoundFile> {
    let mut found = filter_paths(query, files.iter().map(|file| names.shown(file)));
    let recency: HashMap<&str, usize> = recent
        .iter()
        .enumerate()
        .map(|(rank, path)| (path.as_str(), rank))
        .collect();
    let recency = |index: usize| recency.get(files[index].as_str()).copied();
    found.sort_by_key(|(index, found)| {
        let rank = recency(*index).unwrap_or(usize::MAX);
        let is_of_added = is_of_added(&files[*index]);
        (std::cmp::Reverse(found.score), rank, is_of_added)
    });
    found.truncate(most);
    let found = found.into_iter().map(|(index, found)| FoundFile {
        path: files[index].clone().into(),
        shown: names.shown(&files[index]).to_owned().into(),
        positions: found.positions,
    });
    found.collect()
}

/// `path` with the characters the query matched standing out.
pub(crate) fn render_found_path(found: &FoundFile, cx: &App) -> StyledText {
    let matched = HighlightStyle {
        color: Some(xm_theme::colors(cx).accent),
        font_weight: Some(FontWeight::BOLD),
        ..HighlightStyle::default()
    };
    let highlights = found.positions.iter().filter_map(|&at| {
        let character = found.shown.get(at..)?.chars().next()?;
        Some((at..at + character.len_utf8(), matched))
    });
    StyledText::new(found.shown.clone()).with_highlights(highlights)
}

pub struct FileFinder {
    /// Every file of the project, as the index last listed them. `None` when no folder is
    /// open.
    files: Option<Arc<Vec<String>>>,
    /// The version of the index `files` came from; zero while it is still listing.
    version: u64,
    /// Files opened recently, most recent first, named like those in `files`.
    recent: Arc<Vec<String>>,
    names: FileNames,
    /// Whether "Include ignored files" is ticked.
    include_ignored: bool,
    /// Of `files`, those listed only because it is, and what hid them.
    hidden: Arc<HashMap<String, HiddenBy>>,
    /// Something to say of the list: that it is being made, or is not whole.
    note: Option<SharedString>,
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
    /// `recent` the files opened recently, most recent first; `names` how both are named;
    /// `include_ignored` whether `files` has those git ignores.
    pub fn new(
        files: Option<(Arc<Vec<String>>, u64)>,
        recent: Arc<Vec<String>>,
        names: FileNames,
        include_ignored: bool,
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
            names,
            include_ignored,
            hidden: Arc::default(),
            note: None,
            query_editor,
            matches: Vec::new(),
            selected: 0,
            filtering: None,
            _query_subscription: query_subscription,
        };
        finder.update_matches(cx);
        finder
    }

    /// What hid the files listed only because ignored files are, as the index says.
    pub fn with_hidden(mut self, hidden: Arc<HashMap<String, HiddenBy>>) -> Self {
        self.hidden = hidden;
        self
    }

    /// Says `note` under the field, or nothing.
    pub(crate) fn set_note(&mut self, note: Option<SharedString>, cx: &mut Context<Self>) {
        self.note = note;
        cx.notify();
    }

    #[cfg(test)]
    pub(crate) fn note(&self) -> Option<&str> {
        self.note.as_ref().map(AsRef::as_ref)
    }

    /// The version of the index the list of files came from.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// Takes a new list from the index: files were created or deleted, or the first
    /// listing is done.
    pub fn set_files(
        &mut self,
        files: Arc<Vec<String>>,
        hidden: Arc<HashMap<String, HiddenBy>>,
        version: u64,
        cx: &mut Context<Self>,
    ) {
        self.files = Some(files);
        self.hidden = hidden;
        self.version = version;
        self.update_matches(cx);
    }

    /// Ticks or unticks "Include ignored files". The rows change when the workspace gives
    /// the new list.
    pub(crate) fn toggle_include_ignored(&mut self, cx: &mut Context<Self>) {
        self.include_ignored = !self.include_ignored;
        cx.emit(FinderEvent::IncludeIgnored(self.include_ignored));
        cx.notify();
    }

    /// The paths of the rows, best match first.
    #[cfg(test)]
    pub(crate) fn rows(&self) -> Vec<&str> {
        self.matches
            .iter()
            .map(|found| found.shown.as_ref())
            .collect()
    }

    /// What each row says hid it, if it is shown only because ignored files are.
    #[cfg(test)]
    pub(crate) fn reasons(&self) -> Vec<Option<&'static str>> {
        let reason = |found: &FoundFile| self.hidden.get(found.path.as_ref()).map(|it| reason(*it));
        self.matches.iter().map(reason).collect()
    }

    /// Filters the files with the query, in the background; the rows change when it is
    /// done, with the best match selected.
    fn update_matches(&mut self, cx: &mut Context<Self>) {
        let Some(files) = self.files.clone() else {
            return;
        };
        let query = self.query_editor.read(cx).buffer().text();
        let query = split_line(&query).0.to_string();
        let (recent, names) = (self.recent.clone(), self.names.clone());
        let filter =
            cx.background_spawn(
                async move { best_files(&query, &files, &recent, &names, MAX_MATCHES) },
            );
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

/// The box of a checkbox, with `mark` in it: nothing while it is not ticked.
/// What hid a file, in a few words.
fn reason(hidden_by: HiddenBy) -> &'static str {
    match hidden_by {
        HiddenBy::IgnoreFile => "ignore file",
        HiddenBy::Exclude => "files.exclude",
    }
}

pub(crate) fn check_box(mark: &'static str, cx: &App) -> Div {
    let colors = xm_theme::colors(cx);
    let ticked = !mark.is_empty();
    div()
        .size(px(14.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded_sm()
        .border_1()
        .border_color(if ticked {
            colors.accent
        } else {
            colors.text_muted
        })
        .when(ticked, |this| {
            this.bg(colors.accent).text_color(colors.button_foreground)
        })
        .text_xs()
        .child(mark)
}

/// The "Include ignored files" checkbox, here and in Find in Files.
pub(crate) fn include_ignored_box(is_ticked: bool, cx: &App) -> Stateful<Div> {
    div()
        .id("include-ignored")
        .debug_selector(|| "include-ignored".into())
        .flex()
        .items_center()
        .gap_2()
        .cursor_pointer()
        .text_sm()
        .text_color(xm_theme::colors(cx).text_muted)
        .child(check_box(if is_ticked { "✓" } else { "" }, cx).flex_none())
        .child(div().min_w_0().child("Include ignored files"))
}

impl Render for FileFinder {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = xm_theme::colors(cx);
        let input = xm_theme::field(cx)
            .mb(px(4.0))
            .child(div().flex_1().min_w_0().child(self.query_editor.clone()));

        // Show a window of rows that always contains the selected one.
        let first_visible = (self.selected + 1).saturating_sub(MAX_VISIBLE_ROWS);
        let rows = self.matches.iter().enumerate();
        let rows = rows.skip(first_visible).take(MAX_VISIBLE_ROWS);
        let rows = rows.map(|(row, found)| {
            let path = render_found_path(found, cx);
            let hidden_by = self.hidden.get(found.path.as_ref()).map(|it| reason(*it));
            xm_theme::popup_row(row == self.selected, cx)
                .py_1()
                .overflow_hidden()
                .justify_between()
                .gap_2()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, _window, cx| {
                        this.confirm(row, false, cx)
                    }),
                )
                .child(path)
                .children(hidden_by.map(|why| {
                    div()
                        .flex_none()
                        .text_color(colors.text_muted)
                        .debug_selector(move || format!("go-to-file-hidden-{row}"))
                        .child(why)
                }))
        });
        let rows: Vec<_> = rows.collect();
        let include_ignored = include_ignored_box(self.include_ignored, cx)
            .mx(px(10.0))
            .mb_1()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, _window, cx| {
                    this.toggle_include_ignored(cx)
                }),
            );

        xm_theme::popup(cx)
            .on_key_down(cx.listener(Self::on_key_down))
            .w_full()
            .flex()
            .flex_col()
            .p(xm_theme::POPUP_PADDING)
            .child(input)
            .child(include_ignored)
            .children(self.note.clone().map(|note| {
                div()
                    .debug_selector(|| "go-to-file-note".into())
                    .px(px(10.0))
                    .py_1()
                    .text_xs()
                    .text_color(colors.text_muted)
                    .child(note)
            }))
            .children(self.empty_message().map(|message| {
                div()
                    .px(px(10.0))
                    .py_1()
                    .text_color(colors.text_muted)
                    .child(message)
            }))
            .children(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn the_tick_of_a_checkbox_has_the_colour_for_what_is_on_the_accent(
        cx: &mut gpui::TestAppContext,
    ) {
        // xm_theme's own tests check that the two can be told apart.
        cx.update(|cx| {
            xm_theme::init(cx);
            let colors = xm_theme::colors(cx);
            let mut ticked = check_box("✓", cx);
            let style = ticked.style();
            assert_eq!(style.background, Some(colors.accent.into()));
            let text = style.text.as_ref().and_then(|text| text.color);
            assert_eq!(text, Some(colors.button_foreground));
        });
    }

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
