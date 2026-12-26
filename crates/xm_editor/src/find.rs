//! Find and replace in the text of an editor: a bar over its top right corner.
//!
//! The bar belongs to the editor, so each tab has its own, and it is there wherever a code
//! editor is. What it looks for stays while it is closed: Find Next goes on with it.
//!
//! - The matches are looked for again when the text or the query changed, at the latest when
//!   the editor is drawn or a key needs them ([`Editor::update_matches`]).
//! - The match the user is at is the one that is selected; there is no other mark of it.
//! - The bar is inside the editor, as the views of `line_view.rs` are, and so are its keys.

use std::ops::Range;

use gpui::{
    App, Context, Div, Entity, Focusable, MouseButton, MouseDownEvent, Pixels, Stateful,
    Subscription, TextStyle, Window, div, prelude::*, px,
};
use regex::{Regex, RegexBuilder};
use xm_text::{Buffer, Point, Selection};

use crate::actions::*;
use crate::display::selected_columns;
use crate::editor::{Editor, EditorEvent};

/// The key context of the bar, for the keys that only work in it.
pub(crate) const FIND_CONTEXT: &str = "FindBar";

const BAR_WIDTH: Pixels = px(440.0);
const BAR_PADDING: Pixels = px(6.0);
const ROW_HEIGHT: Pixels = px(28.0);
const ROW_GAP: Pixels = px(4.0);
/// Of the arrow that shows the replacement.
const ARROW_WIDTH: Pixels = px(16.0);
/// How much of the accent colour is behind a match.
const MATCH_OPACITY: f32 = 0.3;

/// How the query is meant.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct FindOptions {
    pub(crate) match_case: bool,
    pub(crate) whole_word: bool,
    pub(crate) regex: bool,
}

/// One of the options, to turn it on and off.
#[derive(Clone, Copy)]
enum FindOption {
    MatchCase,
    WholeWord,
    Regex,
}

/// What an editor looks for in its text, and what it found.
pub(crate) struct FindBar {
    open: bool,
    /// The replacement shows too.
    replacing: bool,
    query: Entity<Editor>,
    replacement: Entity<Editor>,
    options: FindOptions,
    /// The query as an expression: `None` if there is none, or it is wrong.
    regex: Option<Regex>,
    /// In the order of the text, without overlapping.
    matches: Vec<Range<usize>>,
    /// The version of the document they were looked for in; `None` to look again.
    searched: Option<u64>,
    _query_subscription: Subscription,
}

/// The expression that finds `query`. `None` for an empty query.
pub(crate) fn expression(query: &str, options: FindOptions) -> Result<Option<Regex>, regex::Error> {
    if query.is_empty() {
        return Ok(None);
    }
    let pattern = match options.regex {
        true => query.to_string(),
        false => regex::escape(query),
    };
    let regex = RegexBuilder::new(&pattern)
        .case_insensitive(!options.match_case)
        // `^` and `$` are the ends of a line, whichever way lines end.
        .multi_line(true)
        .crlf(true)
        // As for Find in Files: a long alternation of words is a reasonable query.
        .size_limit(1 << 24)
        .build()?;
    Ok(Some(regex))
}

/// Where `regex` matches in `buffer`: only what can be selected, so not nothing (`a*`
/// matches that everywhere) nor a part of a character of several code points.
pub(crate) fn matches(regex: &Regex, whole_word: bool, buffer: &Buffer) -> Vec<Range<usize>> {
    let text = buffer.text();
    let in_word = |c: char| c.is_alphanumeric() || c == '_';
    let is_whole = |range: &Range<usize>| {
        let before = text[..range.start].chars().next_back();
        let after = text[range.end..].chars().next();
        !before.is_some_and(in_word) && !after.is_some_and(in_word)
    };
    // Before a plain character there is always a place for a cursor, which is quick to see.
    let is_place = |offset: usize| {
        let next = text.as_bytes().get(offset);
        next.is_none_or(|next| next.is_ascii() && *next != b'\n')
            || buffer.clip_offset(offset) == offset
    };
    let found = regex.find_iter(&text).map(|found| found.range());
    found
        .filter(|range| !range.is_empty() && (!whole_word || is_whole(range)))
        .filter(|range| is_place(range.start) && is_place(range.end))
        .collect()
}

impl FindBar {
    fn new(window: &mut Window, cx: &mut Context<Editor>) -> Self {
        let field = |placeholder: &'static str, window: &mut Window, cx: &mut Context<Editor>| {
            cx.new(|cx| {
                let mut editor = Editor::single_line(window, cx);
                editor.set_placeholder(placeholder);
                editor
            })
        };
        let query = field("Find", window, cx);
        let edited = cx.subscribe_in(&query, window, |editor, _, event, window, cx| {
            if matches!(event, EditorEvent::Edited) {
                editor.query_changed(window, cx);
            }
        });
        Self {
            open: false,
            replacing: false,
            query,
            replacement: field("Replace", window, cx),
            options: FindOptions::default(),
            regex: None,
            matches: Vec::new(),
            searched: None,
            _query_subscription: edited,
        }
    }

    /// The matches that touch `range` of the text.
    fn matches_in(&self, range: Range<usize>) -> &[Range<usize>] {
        let start = self.matches.partition_point(|it| it.end <= range.start);
        let end = self.matches.partition_point(|it| it.start < range.end);
        &self.matches[start..end.max(start)]
    }

    /// What the bar says of the search, with `selected` being the selection of the editor.
    fn status(&self, selected: &Range<usize>, cx: &App) -> String {
        if self.query.read(cx).buffer().is_empty() {
            return String::new();
        }
        if self.regex.is_none() {
            return "Invalid expression".into();
        }
        let count = self.matches.len();
        match self
            .matches
            .binary_search_by_key(&selected.start, |it| it.start)
        {
            _ if count == 0 => "No results".into(),
            Ok(at) if self.matches[at] == *selected => format!("{} of {count}", at + 1),
            _ => format!("? of {count}"),
        }
    }
}

impl Editor {
    /// Opens the bar, with the `replacing` part of it if asked, and puts the keyboard in the
    /// query. What is selected in the text, on one line, is what to look for.
    fn open_find(&mut self, replacing: bool, window: &mut Window, cx: &mut Context<Self>) {
        // Asked from the bar itself, the selection is a match: the query stays.
        let from_text = self.focus_handle.is_focused(window);
        let selected = self.buffer.text_in_range(self.selection().range());
        let read_only = self.read_only;
        let bar = self.find.get_or_insert_with(|| FindBar::new(window, cx));
        bar.open = true;
        bar.replacing = (bar.replacing || replacing) && !read_only;
        let query = bar.query.clone();
        let is_regex = bar.options.regex;
        query.update(cx, |query, cx| {
            query.select_all(cx);
            if from_text && !selected.is_empty() && !selected.contains(['\n', '\r']) {
                let text = match is_regex {
                    true => regex::escape(&selected),
                    false => selected,
                };
                query.replace_selection(&text, cx);
                query.select_all(cx);
            }
        });
        query.focus_handle(cx).focus(window);
        cx.notify();
    }

    /// Closes the bar. The text gets the keyboard, with the last match still selected.
    fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(bar) = &mut self.find {
            bar.open = false;
            self.focus_handle.focus(window);
            cx.notify();
        }
    }

    fn find_is_open(&self) -> bool {
        self.find.as_ref().is_some_and(|bar| bar.open)
    }

    /// How much of the top of the text the bar covers.
    pub(crate) fn find_bar_height(&self) -> Pixels {
        match &self.find {
            Some(bar) if bar.open && bar.replacing => {
                ROW_HEIGHT * 2.0 + ROW_GAP + BAR_PADDING * 2.0
            }
            Some(bar) if bar.open => ROW_HEIGHT + BAR_PADDING * 2.0,
            _ => px(0.0),
        }
    }

    /// Looks for the query again, if it or the text changed since the last time.
    pub(crate) fn update_matches(&mut self, cx: &App) {
        let version = self.document().read(cx).version();
        let Some(bar) = &mut self.find else { return };
        if bar.searched == Some(version) {
            return;
        }
        bar.searched = Some(version);
        let query = bar.query.read(cx).buffer().text();
        bar.regex = expression(&query, bar.options).ok().flatten();
        bar.matches = match &bar.regex {
            Some(regex) => matches(regex, bar.options.whole_word, &self.buffer),
            None => Vec::new(),
        };
    }

    /// The query is another one, or means something else: goes to its first match from
    /// where the selection starts, so a match that is being typed grows where it is.
    fn query_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(bar) = &mut self.find {
            bar.searched = None;
        }
        let start = self.selection().range().start;
        self.select_match_from(start, window, cx);
    }

    fn toggle_find_option(
        &mut self,
        option: FindOption,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(bar) = &mut self.find else { return };
        let on = match option {
            FindOption::MatchCase => &mut bar.options.match_case,
            FindOption::WholeWord => &mut bar.options.whole_word,
            FindOption::Regex => &mut bar.options.regex,
        };
        *on = !*on;
        self.query_changed(window, cx);
    }

    /// Selects the first match that starts at `offset` or after it or, if there is none, the
    /// first of the text.
    fn select_match_from(&mut self, offset: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.update_matches(cx);
        let found = self.find.as_ref().and_then(|bar| {
            let next = bar.matches.partition_point(|it| it.start < offset);
            bar.matches.get(next).or(bar.matches.first()).cloned()
        });
        self.select_match(found, window, cx);
    }

    fn select_match(
        &mut self,
        found: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(found) = found {
            self.jump_to(Selection::new(found.start, found.end), cx);
        }
        // The keyboard may be in the bar: then no cursor blinks here.
        if !self.focus_handle.is_focused(window) {
            self.stop_blink(cx);
        }
        cx.notify();
    }

    /// Find Next and Find Previous: from the last match on to the first, and back. With
    /// nothing to look for yet, opens the bar.
    fn step_match(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let query = self.find.as_ref().map(|bar| bar.query.read(cx).buffer());
        if query.is_none_or(Buffer::is_empty) {
            return self.open_find(false, window, cx);
        }
        let selected = self.selection().range();
        if forward {
            return self.select_match_from(selected.end, window, cx);
        }
        self.update_matches(cx);
        let found = self.find.as_ref().and_then(|bar| {
            let before = bar.matches.partition_point(|it| it.end <= selected.start);
            let previous = before.checked_sub(1).and_then(|at| bar.matches.get(at));
            previous.or(bar.matches.last()).cloned()
        });
        self.select_match(found, window, cx);
    }

    /// The replacement of each of these matches: as typed or, for an expression, with `$1`,
    /// `${name}` and the like taken from what the match captured.
    fn replacements(&self, bar: &FindBar, of: &[Range<usize>], cx: &App) -> Vec<String> {
        let template = bar.replacement.read(cx).buffer().text();
        let regex = bar.regex.as_ref().filter(|_| bar.options.regex);
        let Some(regex) = regex else {
            return vec![template; of.len()];
        };
        let text = self.buffer.text();
        let expanded = of.iter().map(|range| {
            // Matched again in the whole text, so `^` and `\b` see what is around.
            let captures = regex.captures_at(&text, range.start);
            captures.map_or_else(String::new, |captures| {
                let mut new = String::new();
                captures.expand(&template, &mut new);
                new
            })
        });
        expanded.collect()
    }

    /// Replaces the match that is selected, as an undo step of its own, and goes to the
    /// next one. If none is selected yet, only goes to the next one.
    fn replace_match(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.update_matches(cx);
        let selected = self.selection().range();
        let is_match = |bar: &&FindBar| {
            let at = bar
                .matches
                .binary_search_by_key(&selected.start, |it| it.start);
            at.is_ok_and(|at| bar.matches[at] == selected)
        };
        let bar = self.find.as_ref().filter(is_match);
        let new = bar.and_then(|bar| {
            let mut new = self.replacements(bar, std::slice::from_ref(&selected), cx);
            new.pop()
        });
        if let Some(new) = new {
            self.close_undo_group(cx);
            self.replace_each(vec![(selected, &new)], cx);
            self.close_undo_group(cx);
        }
        // After what was written, which may have the query in it.
        self.select_match_from(self.selection().range().end, window, cx);
    }

    /// Replaces every match, as one undo step. The cursors stay where they were in the text.
    fn replace_all_matches(&mut self, cx: &mut Context<Self>) {
        self.update_matches(cx);
        let Some(bar) = self.find.as_ref().filter(|_| !self.read_only) else {
            return;
        };
        let new = self.replacements(bar, &bar.matches, cx);
        let ranges = bar.matches.iter().cloned();
        let edits: Vec<_> = ranges.zip(new.iter().map(String::as_str)).collect();
        if !edits.is_empty() {
            let document = self.document().clone();
            document.update(cx, |document, cx| document.replace(&edits, cx));
        }
    }

    /// Makes `root`, the element of a code editor, run the actions of the bar.
    pub(crate) fn handle_find_actions(&self, root: Div, cx: &mut Context<Self>) -> Div {
        let root = root
            .on_action(cx.listener(|it, _: &Find, window, cx| it.open_find(false, window, cx)))
            .on_action(cx.listener(|it, _: &FindNext, window, cx| it.step_match(true, window, cx)))
            .on_action(
                cx.listener(|it, _: &FindPrevious, window, cx| it.step_match(false, window, cx)),
            )
            .when(!self.read_only, |root| {
                root.on_action(
                    cx.listener(|it, _: &Replace, window, cx| it.open_find(true, window, cx)),
                )
            });
        // Otherwise escape is for whoever is around.
        root.when(self.find_is_open(), |root| {
            root.on_action(cx.listener(|it, _: &CloseFind, window, cx| it.close_find(window, cx)))
        })
    }

    /// The matches Find shows, while its bar is open.
    pub(crate) fn shown_matches(&self) -> &[Range<usize>] {
        let bar = self.find.as_ref().filter(|bar| bar.open);
        bar.map_or(&[], |bar| &bar.matches)
    }

    /// The matches behind the visible lines `rows`, placed as the selection is.
    pub(crate) fn render_matches(
        &self,
        rows: Range<usize>,
        char_width: Pixels,
        window: &Window,
        cx: &App,
    ) -> Vec<Div> {
        let mut drawn = Vec::new();
        let Some(bar) = self.find.as_ref().filter(|bar| bar.open) else {
            return drawn;
        };
        let color = xm_theme::colors(cx).accent.opacity(MATCH_OPACITY);
        let row_height = self.options.line_height;
        let (left, right) = (px(self.scroll.x), px(self.scroll.x) + self.text_area.width);
        // Wrapped, a line is all in view across, and what is in view is told by its rows.
        let wrapped = self.wrap_width.is_some();
        for line in rows.filter(|line| self.rows.rows_of(*line) > 0) {
            let Ok(start) = self.buffer.point_to_offset(Point::new(line, 0)) else {
                continue;
            };
            let text = self.buffer.line_text(line).unwrap_or_default();
            // With the line ending, which a match can have.
            let found = bar.matches_in(start..start + text.len() + 1);
            if found.is_empty() {
                continue;
            }
            let measure = self.measure_line(line, &text, char_width, window, cx);
            // What is after a suggestion of several lines is measured by itself.
            let rest = self.rest_of(line).zip(measure.rest());
            let cursor = start + measure.end();
            let is_after = |it: &Range<usize>| rest.is_some() && it.start >= cursor;
            let x = |it: &Range<usize>, offset: usize| match rest {
                Some((rest, after)) if is_after(it) => after.x(rest.column(offset - start)),
                _ => measure.x(offset.saturating_sub(start)),
            };
            // Of a very long line, only those in view.
            let in_view = |in_part: Range<usize>| {
                let of = &found[in_part.clone()];
                let from = of.partition_point(|it| !wrapped && x(it, it.end) < left);
                let to = of.partition_point(|it| wrapped || x(it, it.start) <= right);
                in_part.start + from..in_part.start + to.max(from)
            };
            let after = found.partition_point(|it| !is_after(it));
            let (before, after) = (in_view(0..after), in_view(after..found.len()));
            for range in found[before].iter().chain(&found[after]) {
                let Some((columns, line_ending)) = selected_columns(&text, start, range) else {
                    continue;
                };
                let spans = self.row_spans(line, columns, &text, &measure);
                let last = spans.len().saturating_sub(1);
                for (at, (row, from, to)) in spans.into_iter().enumerate() {
                    let Some(top) = self.row_top(row) else {
                        continue;
                    };
                    // The line ending is after the last of its rows.
                    let ending = match line_ending && at == last {
                        true => char_width,
                        false => px(0.0),
                    };
                    let place = div().absolute().top(top).left(from);
                    drawn.push(place.w(to - from + ending).h(row_height).bg(color));
                }
            }
        }
        drawn
    }

    /// The bar, over the top right corner of the text.
    pub(crate) fn render_find_bar(&self, cx: &mut Context<Self>) -> Option<Div> {
        let bar = self.find.as_ref().filter(|bar| bar.open)?;
        let colors = xm_theme::colors(cx);
        let options = bar.options;
        let toggle = |id, label, on: bool, option, cx: &mut Context<Self>| {
            let (border, text) = match on {
                true => (colors.accent, colors.text),
                false => (gpui::transparent_black(), colors.text_muted),
            };
            let toggle = bar_button(id, label, cx, move |it, window, cx| {
                it.toggle_find_option(option, window, cx)
            });
            toggle.border_1().border_color(border).text_color(text)
        };
        let editor = |editor: &Entity<Editor>| div().flex_1().min_w_0().child(editor.clone());
        let query = xm_theme::field(cx)
            .flex_1()
            .min_w_0()
            .gap_1()
            .child(editor(&bar.query))
            .child(toggle(
                "find-match-case",
                "Aa",
                options.match_case,
                FindOption::MatchCase,
                cx,
            ))
            .child(toggle(
                "find-whole-word",
                "ab",
                options.whole_word,
                FindOption::WholeWord,
                cx,
            ))
            .child(toggle(
                "find-regex",
                ".*",
                options.regex,
                FindOption::Regex,
                cx,
            ))
            .on_action(cx.listener(|it, _: &Newline, window, cx| it.step_match(true, window, cx)));
        let status = div()
            .w(px(96.0))
            .flex_none()
            .text_xs()
            .text_color(colors.text_muted)
            .child(bar.status(&self.selection().range(), cx));
        let next = |forward| {
            move |it: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                it.step_match(forward, window, cx)
            }
        };
        let arrow = if bar.replacing { "▾" } else { "▸" };
        let arrow = bar_button("find-toggle-replace", arrow, cx, |it, window, cx| {
            if let Some(bar) = &mut it.find {
                bar.replacing = !bar.replacing;
                // The field that had the keyboard may be gone.
                bar.query.focus_handle(cx).focus(window);
                cx.notify();
            }
        });
        let row = || div().h(ROW_HEIGHT).flex().items_center().gap_1();
        let first = row()
            // Nothing can be replaced in a read-only text.
            .child(
                div()
                    .w(ARROW_WIDTH)
                    .children((!self.read_only).then_some(arrow)),
            )
            .child(query)
            .child(status)
            .child(bar_button("find-previous", "↑", cx, next(false)))
            .child(bar_button("find-next", "↓", cx, next(true)))
            .child(bar_button("find-close", "×", cx, Self::close_find));
        let second = (bar.replacing && !self.read_only).then(|| {
            let field = xm_theme::field(cx).flex_1().min_w_0();
            let field = field
                .child(editor(&bar.replacement))
                .on_action(cx.listener(|it, _: &Newline, window, cx| it.replace_match(window, cx)));
            row()
                .child(div().w(ARROW_WIDTH))
                .child(field)
                .child(bar_button(
                    "replace-one",
                    "Replace",
                    cx,
                    Self::replace_match,
                ))
                .child(bar_button("replace-all", "All", cx, |it, _, cx| {
                    it.replace_all_matches(cx)
                }))
        });
        let content = div()
            .key_context(FIND_CONTEXT)
            .flex()
            .flex_col()
            .gap(ROW_GAP)
            .child(first)
            .children(second)
            // From one field to the other.
            .on_action(cx.listener(|it, _: &InsertTab, window, cx| it.next_field(window, cx)))
            .on_action(cx.listener(|it, _: &Outdent, window, cx| it.next_field(window, cx)))
            .on_action(cx.listener(|it, _: &ReplaceAll, _, cx| it.replace_all_matches(cx)))
            .on_action(cx.listener(|it, _: &ToggleFindMatchCase, window, cx| {
                it.toggle_find_option(FindOption::MatchCase, window, cx)
            }))
            .on_action(cx.listener(|it, _: &ToggleFindWholeWord, window, cx| {
                it.toggle_find_option(FindOption::WholeWord, window, cx)
            }))
            .on_action(cx.listener(|it, _: &ToggleFindRegex, window, cx| {
                it.toggle_find_option(FindOption::Regex, window, cx)
            }));
        // In the font of the interface, not in the one of the code around it.
        let bar = keep_from_host(xm_theme::popup(cx))
            .occlude()
            .debug_selector(|| "find-bar".into())
            .w(BAR_WIDTH)
            .max_w_full()
            .p(BAR_PADDING)
            .font_family(TextStyle::default().font_family)
            .text_sm()
            .child(content);
        // Beside what is at the right of the text, not over it.
        let beside = match self.shows_minimap() {
            true => crate::scrollbar::BAR_WIDTH + crate::minimap::MAP_WIDTH,
            false => crate::scrollbar::BAR_WIDTH,
        };
        let place = div().absolute().top_0().right(px(14.0) + beside).left_0();
        Some(place.flex().justify_end().child(bar))
    }

    /// Takes the keyboard to the other field of the bar, if it shows.
    fn next_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(bar) = self.find.as_ref().filter(|bar| bar.replacing) else {
            return;
        };
        let query = bar.query.focus_handle(cx);
        match query.is_focused(window) {
            true => bar.replacement.focus_handle(cx).focus(window),
            false => query.focus(window),
        }
    }
}

/// A small text to click in the bar. The keyboard stays where it is, which the click would
/// otherwise take.
fn bar_button(
    id: &'static str,
    label: &'static str,
    cx: &mut Context<Editor>,
    act: impl Fn(&mut Editor, &mut Window, &mut Context<Editor>) + 'static,
) -> Stateful<Div> {
    let colors = xm_theme::colors(cx);
    div()
        .id(id)
        .debug_selector(|| id.into())
        .flex_none()
        .px_1()
        .rounded_sm()
        .text_xs()
        .cursor_pointer()
        .text_color(colors.text_muted)
        .hover(|style| style.bg(colors.border))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |editor, _: &MouseDownEvent, window, cx| {
                act(editor, window, cx);
                window.prevent_default();
            }),
        )
        .child(label)
}

#[cfg(test)]
mod tests {
    use gpui::{Modifiers, TestAppContext, VisualTestContext};

    use super::*;
    use crate::editor::tests::{click_in_the_editor, open_editor};

    /// Every match of `query` in `text`, as text.
    fn found(query: &str, options: FindOptions, text: &str) -> Vec<String> {
        let regex = expression(query, options).unwrap().unwrap();
        let ranges = matches(&regex, options.whole_word, &Buffer::from(text));
        ranges.into_iter().map(|it| text[it].to_string()).collect()
    }

    fn selected(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> Range<usize> {
        editor.read_with(cx, |editor, _| editor.selection().range())
    }

    fn status(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> String {
        cx.run_until_parked();
        editor.read_with(cx, |editor, cx| {
            let bar = editor.find.as_ref().unwrap();
            bar.status(&editor.selection().range(), cx)
        })
    }

    fn text(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> String {
        cx.run_until_parked();
        editor.read_with(cx, |editor, _| editor.buffer().text())
    }

    fn click(id: &'static str, cx: &mut VisualTestContext) {
        cx.run_until_parked();
        let place = cx.debug_bounds(id).expect(id).center();
        cx.simulate_click(place, Modifiers::default());
        cx.run_until_parked();
    }

    #[test]
    fn the_options_say_what_matches() {
        let plain = FindOptions::default();
        let case = FindOptions {
            match_case: true,
            ..plain
        };
        let word = FindOptions {
            whole_word: true,
            ..plain
        };
        let regex = FindOptions {
            regex: true,
            ..plain
        };
        assert_eq!(found("ab", plain, "ab AB cab"), ["ab", "AB", "ab"]);
        assert_eq!(found("ab", case, "ab AB cab"), ["ab", "ab"]);
        assert_eq!(found("ab", word, "ab AB cab ab_"), ["ab", "AB"]);
        assert_eq!(found("a.", plain, "ab a."), ["a."]);
        assert_eq!(found("a.", regex, "ab a."), ["ab", "a."]);
        // Lines start and end where the editor's do, and nothing is not a match.
        assert_eq!(found("^b$|x*", regex, "b\r\nb\nab"), ["b", "b"]);
        // Half of a line ending, or a letter without its accent, cannot be selected.
        assert_eq!(found(r"\r", regex, "a\r\nb"), [""; 0]);
        assert_eq!(found("e", plain, "e e\u{301}"), ["e"]);
        assert!(expression("(", regex).is_err());
        assert!(expression("", plain).unwrap().is_none());
    }

    #[gpui::test]
    fn matches_are_counted_and_gone_through_in_both_directions(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("one two One\ntwo one", cx);
        click_in_the_editor(cx);
        cx.simulate_keystrokes("cmd-f");
        cx.simulate_input("one");
        assert_eq!(status(&editor, cx), "1 of 3");
        assert_eq!(selected(&editor, cx), 0..3);
        cx.simulate_keystrokes("enter");
        assert_eq!(selected(&editor, cx), 8..11);
        cx.simulate_keystrokes("cmd-g");
        assert_eq!(status(&editor, cx), "3 of 3");
        // Around the ends.
        cx.simulate_keystrokes("f3");
        assert_eq!(status(&editor, cx), "1 of 3");
        cx.simulate_keystrokes("shift-enter");
        assert_eq!(status(&editor, cx), "3 of 3");
        click("find-previous", cx);
        assert_eq!(status(&editor, cx), "2 of 3");
        click("find-next", cx);
        assert_eq!(status(&editor, cx), "3 of 3");

        // What the text gets while the bar is open is counted, and it is all drawn.
        let drawn = |cx: &mut VisualTestContext| {
            cx.update(|window, cx| {
                editor.update(cx, |editor, cx| {
                    editor.render_matches(0..2, px(8.0), window, cx).len()
                })
            })
        };
        let document = editor.read_with(cx, |editor, _| editor.document().clone());
        document.update(cx, |document, cx| document.replace(&[(0..0, "one ")], cx));
        assert_eq!(status(&editor, cx), "4 of 4");
        assert_eq!(drawn(cx), 4);

        // Escape gives the keyboard back to the text; the query is still known.
        cx.simulate_keystrokes("escape");
        assert_eq!(drawn(cx), 0);
        cx.simulate_keystrokes("cmd-g");
        assert_eq!(selected(&editor, cx), 0..3);
        cx.simulate_input("1");
        assert_eq!(text(&editor, cx), "1 one two One\ntwo one");
    }

    #[gpui::test]
    fn the_options_are_buttons_and_keys(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("one One ones o.e", cx);
        click_in_the_editor(cx);
        cx.simulate_keystrokes("cmd-f");
        cx.simulate_input("one");
        assert_eq!(status(&editor, cx), "1 of 3");
        click("find-match-case", cx);
        assert_eq!(status(&editor, cx), "1 of 2");
        cx.simulate_keystrokes("cmd-alt-w");
        assert_eq!(status(&editor, cx), "1 of 1");
        // The keyboard is still in the query, and what was typed is replaced.
        cx.simulate_keystrokes("cmd-f");
        cx.simulate_input("o.e");
        assert_eq!(selected(&editor, cx), 13..16);
        click("find-regex", cx);
        assert_eq!(status(&editor, cx), "2 of 2");
        cx.simulate_input("(");
        assert_eq!(status(&editor, cx), "Invalid expression");
        cx.simulate_keystrokes("backspace cmd-alt-r");
        cx.simulate_input("x");
        assert_eq!(status(&editor, cx), "No results");
    }

    #[gpui::test]
    fn what_is_selected_is_looked_for(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("a.b\naxb a.b", cx);
        click_in_the_editor(cx);
        cx.simulate_keystrokes("shift-cmd-right cmd-f");
        assert_eq!(status(&editor, cx), "1 of 2");
        // As itself, also in an expression.
        cx.simulate_keystrokes("cmd-alt-r");
        assert_eq!(status(&editor, cx), "1 of 3");
        cx.simulate_keystrokes("escape cmd-f");
        assert_eq!(status(&editor, cx), "1 of 2");
        // Not what is on several lines: the query stays.
        cx.simulate_keystrokes("escape cmd-a cmd-f");
        assert_eq!(status(&editor, cx), "? of 2");
    }

    #[gpui::test]
    fn one_match_or_all_are_replaced_as_one_undo_step(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("f(1) f(2)\nf(3)", cx);
        click_in_the_editor(cx);
        cx.simulate_keystrokes("cmd-alt-f");
        cx.simulate_input("f");
        cx.simulate_keystrokes("tab");
        cx.simulate_input("ff$1");
        // What is written has the query in it, and is not found again.
        cx.simulate_keystrokes("enter");
        assert_eq!(text(&editor, cx), "ff$1(1) f(2)\nf(3)");
        assert_eq!(selected(&editor, cx), 8..9);
        cx.simulate_keystrokes("enter");
        assert_eq!(text(&editor, cx), "ff$1(1) ff$1(2)\nf(3)");
        editor.update(cx, |editor, cx| editor.undo(cx));
        assert_eq!(text(&editor, cx), "ff$1(1) f(2)\nf(3)");
        editor.update(cx, |editor, cx| editor.undo(cx));
        assert_eq!(text(&editor, cx), "f(1) f(2)\nf(3)");

        // An expression, with what it captured.
        cx.simulate_keystrokes("cmd-a");
        cx.simulate_input("$1;");
        cx.simulate_keystrokes("shift-tab cmd-alt-r cmd-a");
        cx.simulate_input(r"f\((\d)\)$");
        assert_eq!(status(&editor, cx), "1 of 2");
        cx.simulate_keystrokes("cmd-enter");
        assert_eq!(text(&editor, cx), "f(1) 2;\n3;");
        assert_eq!(status(&editor, cx), "No results");
        let cursors = editor.read_with(cx, |editor, _| editor.selections().len());
        assert_eq!(cursors, 1);
        editor.update(cx, |editor, cx| editor.undo(cx));
        assert_eq!(text(&editor, cx), "f(1) f(2)\nf(3)");
        editor.update(cx, |editor, cx| editor.redo(cx));
        assert_eq!(text(&editor, cx), "f(1) 2;\n3;");
    }

    #[gpui::test]
    fn a_read_only_text_is_searched_and_not_replaced(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("one one", cx);
        editor.update(cx, |editor, _| editor.set_read_only(true));
        click_in_the_editor(cx);
        cx.simulate_keystrokes("cmd-f");
        cx.simulate_input("one");
        assert_eq!(status(&editor, cx), "1 of 2");
        assert!(cx.debug_bounds("find-toggle-replace").is_none());
        cx.simulate_keystrokes("cmd-alt-f cmd-enter");
        assert!(cx.debug_bounds("replace-all").is_none());
        assert_eq!(text(&editor, cx), "one one");
    }

    #[gpui::test]
    fn the_bar_does_not_cover_the_match_that_is_shown(cx: &mut TestAppContext) {
        let lines: String = (0..200).map(|line| format!("line {line}.\n")).collect();
        let (editor, cx) = open_editor(&lines, cx);
        click_in_the_editor(cx);
        cx.simulate_keystrokes("cmd-f");
        cx.simulate_input("line 50.");
        // Back up to it, with the bar open.
        cx.simulate_keystrokes("escape cmd-down cmd-f shift-enter");
        // How far the line is below the bar.
        let below = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            editor.read_with(cx, |editor, _| {
                let top = editor.options.line_height * 50.0 - px(editor.scroll.y);
                top - editor.find_bar_height()
            })
        };
        assert!(below(cx) > px(0.0));
        // Behind the bar it is out of view, for a jump and for a cursor that moves.
        let line = editor.read_with(cx, |editor, _| editor.selection());
        let behind = |editor: &mut Editor| {
            editor.scroll.y = f32::from(editor.options.line_height) * 50.0;
        };
        editor.update(cx, |editor, cx| {
            behind(editor);
            editor.jump_to(line, cx);
        });
        assert!(below(cx) > px(0.0));
        editor.update(cx, |editor, cx| {
            behind(editor);
            editor.set_selections(line.into(), cx);
        });
        assert_eq!(below(cx), px(0.0));
    }

    #[gpui::test]
    fn the_bar_is_beside_the_minimap_and_the_scroll_bar(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor(&"one two\n".repeat(300), cx);
        click_in_the_editor(cx);
        cx.simulate_keystrokes("cmd-f");
        cx.run_until_parked();
        let right = |what: &'static str, cx: &mut VisualTestContext| cx.debug_bounds(what).unwrap();
        // It ends before the minimap begins.
        let (bar, map) = (right("find-bar", cx), right("minimap", cx));
        assert!(bar.right() <= map.left(), "{bar:?} {map:?}");
        // Without the minimap, before the scroll bar.
        editor.update(cx, |editor, cx| editor.toggle_minimap(cx));
        cx.run_until_parked();
        let (moved, scrollbar) = (right("find-bar", cx), right("scrollbar", cx));
        assert!(moved.right() <= scrollbar.left(), "{moved:?} {scrollbar:?}");
        assert_eq!(moved.right() - bar.right(), crate::minimap::MAP_WIDTH);
    }
}
