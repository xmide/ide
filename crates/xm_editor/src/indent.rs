//! The tab key and shift-tab: levels of indentation, put in and taken away. And Enter, which
//! keeps the indentation of the line, with a level more after an opening bracket or what else
//! opens a block in the language of the text (see [`Document::set_indent_after`]),
//! and a closing bracket, which goes back to the indentation of its opening one.
//!
//! What a level is comes from the text: see [`Document::indentation`].
//!
//! [`Document::indentation`]: crate::Document::indentation
//! [`Document::set_indent_after`]: crate::Document::set_indent_after

use std::ops::Range;

use gpui::{App, Context};
use xm_text::{Indentation, Point, Selection, Selections};

use crate::comment::Shift;
use crate::display::display_column;
use crate::document::Change;
use crate::editor::{Editor, EditorEvent};

/// What opens a block in the text of any language, and what closes it.
pub(crate) const BRACKETS: [(char, char); 3] = [('(', ')'), ('[', ']'), ('{', '}')];

/// How far back the opening bracket of one that is typed is looked for: a key must not wait
/// for the whole of a very long text.
const MAX_LINES_BACK: usize = 10_000;

impl Editor {
    /// What Enter writes at every cursor, in place of what is selected: a line break and the
    /// indentation of the line, no more of it than is before the cursor. Where
    /// nothing else is before the cursor, the line it leaves is empty, without spaces that
    /// nobody sees.
    ///
    /// After an opening bracket, or what else opens a block in the language, the new line has
    /// a level more. If the bracket that closes the opening one is next, that one goes to a line of its own below, indented as the first line.
    pub(crate) fn insert_newline(&mut self, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        let level = self.level_text(cx);
        let mut edits: Vec<(Range<usize>, String)> = Vec::with_capacity(self.selections.len());
        // How much of each text is after the cursor.
        let mut below = Vec::with_capacity(self.selections.len());
        for selection in self.selections.iter() {
            let (range, text, after_cursor) = self.line_break(selection.range(), &level, cx);
            match edits.last_mut() {
                // Two cursors between the same brackets, or in the same indentation.
                Some((last, _)) if range.start < last.end => last.end = last.end.max(range.end),
                _ => {
                    edits.push((range, text));
                    below.push(after_cursor);
                }
            }
        }
        let edits = edits
            .iter()
            .map(|(range, text)| (range.clone(), text.as_str()));
        self.replace_each(edits.collect(), cx);
        if below.iter().all(|it| *it == 0) {
            return;
        }
        let cursors = self.selections.iter().zip(below);
        let cursors = cursors.map(|(cursor, below)| cursor.head() - below);
        let Some(after) = Selections::cursors(cursors, self.selections.primary_index()) else {
            return;
        };
        self.update_document(cx, |document, _| document.select_after(after.clone()));
        self.selections = after;
        self.show_cursor(cx);
    }

    /// What Enter replaces where `range` is selected, the text it puts there, and how many
    /// bytes of that text are after the cursor.
    fn line_break(
        &self,
        range: Range<usize>,
        level: &str,
        cx: &App,
    ) -> (Range<usize>, String, usize) {
        let line_at = |offset| {
            let point = self.buffer.offset_to_point(offset).unwrap_or_default();
            let line = self.buffer.line_text(point.line).unwrap_or_default();
            (line, point.column)
        };
        let blank = [' ', '\t'];
        let (line, column) = line_at(range.start);
        let before = line.get(..column).unwrap_or_default();
        let text = before.trim_start_matches(blank);
        let indentation = &before[..before.len() - text.len()];
        if text.is_empty() {
            let from = range.start - before.len();
            return (from..range.end, format!("\n{indentation}"), 0);
        }
        let text = text.trim_end_matches(blank);
        let inside = format!("\n{indentation}{level}");
        let Some((_, closing)) = BRACKETS.iter().find(|(open, _)| text.ends_with(*open)) else {
            return match self.document().read(cx).opens_block(text) {
                true => (range, inside, 0),
                false => (range, format!("\n{indentation}"), 0),
            };
        };
        let (line, column) = line_at(range.end);
        let after = line.get(column..).unwrap_or_default();
        let next = after.trim_start_matches(blank);
        if !next.starts_with(*closing) {
            return (range, inside, 0);
        }
        // The spaces between the brackets would be left at the end of one line and the start
        // of the other.
        let from = range.start - (before.len() - before.trim_end_matches(blank).len());
        let to = range.end + (after.len() - next.len());
        let below = format!("\n{indentation}");
        (from..to, format!("{inside}{below}"), below.len())
    }

    /// Types `text` at every cursor if it is a closing bracket and goes on a line with
    /// nothing but indentation, which becomes that of the line of its opening bracket.
    /// Returns `false`, with nothing typed, if there is no such line.
    pub(crate) fn type_closing_bracket(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        let pair = BRACKETS.iter().find(|(_, close)| text.chars().eq([*close]));
        let Some(pair) = pair.filter(|_| !self.read_only && !self.single_line) else {
            return false;
        };
        let mut edits: Vec<(Range<usize>, String)> = Vec::with_capacity(self.selections.len());
        let mut moved = false;
        for selection in self.selections.iter() {
            let range = selection.range();
            let typed_before = edits.last().map_or(0, |(range, _)| range.end);
            let closed = self.closing_line(range.clone(), *pair);
            // Of two cursors on one line, the first has the indentation.
            match closed.filter(|(range, _)| range.start >= typed_before) {
                Some((range, indentation)) => {
                    moved = true;
                    edits.push((range, indentation + text));
                }
                None => edits.push((range, text.to_owned())),
            }
        }
        if moved {
            let edits = edits
                .iter()
                .map(|(range, text)| (range.clone(), text.as_str()));
            self.replace_each(edits.collect(), cx);
        }
        moved
    }

    /// Where the closing bracket of `pair` would be alone on its line in place of `range`:
    /// that range with the indentation before it, and the indentation to put there. `None`
    /// if the line has something else, no bracket is open, or the indentation is right.
    fn closing_line(
        &self,
        range: Range<usize>,
        (open, close): (char, char),
    ) -> Option<(Range<usize>, String)> {
        let blank = |text: &str| text.chars().all(|it| it == ' ' || it == '\t');
        let start = self.buffer.offset_to_point(range.start).ok()?;
        let end = self.buffer.offset_to_point(range.end).ok()?;
        let line = self.buffer.line_text(start.line).ok()?;
        let before = line.get(..start.column).filter(|it| blank(it))?;
        let last = self.buffer.line_text(end.line).ok()?;
        last.get(end.column..).filter(|it| blank(it))?;

        // How many are closed, going back, that were not opened yet.
        let mut closed = 0;
        let first = start.line.saturating_sub(MAX_LINES_BACK);
        for line in (first..start.line).rev() {
            let line = self.buffer.line_text(line).ok()?;
            for bracket in line.chars().rev() {
                if bracket == close {
                    closed += 1;
                } else if bracket == open && closed > 0 {
                    closed -= 1;
                } else if bracket == open {
                    let text = line.trim_start_matches([' ', '\t']);
                    let indentation = &line[..line.len() - text.len()];
                    let range = range.start - before.len()..range.end;
                    return (indentation != before).then(|| (range, indentation.to_owned()));
                }
            }
        }
        None
    }

    /// A level of indentation, as this text writes it.
    pub(crate) fn level_text(&self, cx: &Context<Self>) -> String {
        match self.document().read(cx).indentation() {
            Indentation::Tab => "\t".to_owned(),
            Indentation::Spaces(level) => " ".repeat(level),
        }
    }

    /// What the tab key does. With a selection over several lines, one level more for the
    /// lines of every selection. Otherwise it writes at every cursor, in place of what is
    /// selected: a tab, or in a text indented with spaces those up to the next level.
    pub(crate) fn insert_tab(&mut self, cx: &mut Context<Self>) {
        if self.selections.iter().any(|it| self.lines_of(it).len() > 1) {
            return self.indent_lines(cx);
        }
        let level = match self.document().read(cx).indentation() {
            Indentation::Tab => return self.insert("\t", cx),
            Indentation::Spaces(level) => level,
        };
        let level_text = " ".repeat(level);
        let edit = |selection: Selection| {
            let range = selection.range();
            let start = self.buffer.offset_to_point(range.start).unwrap_or_default();
            let line = self.buffer.line_text(start.line).unwrap_or_default();
            let into_level = display_column(&line, start.column, self.options.tab_size) % level;
            (range, &level_text[into_level..])
        };
        self.replace_each(self.selections.iter().map(edit).collect(), cx);
    }

    /// Puts a level before each selected line. An empty line stays empty.
    fn indent_lines(&mut self, cx: &mut Context<Self>) {
        let level = self.level_text(cx);
        let edits = self.edit_lines(|line| (!line.is_empty()).then_some(0));
        let edits = edits.into_iter().map(|range| (range, level.clone(), false));
        self.shift_text(edits.collect(), cx);
    }

    /// What shift-tab does: takes a tab, or up to a level of spaces, from the start of each
    /// selected line and of the line of each cursor.
    pub(crate) fn outdent(&mut self, cx: &mut Context<Self>) {
        let level = match self.document().read(cx).indentation() {
            Indentation::Tab => self.options.tab_size,
            Indentation::Spaces(level) => level,
        };
        let taken = |line: &str| match line.starts_with('\t') {
            true => 1,
            false => line
                .bytes()
                .take(level)
                .take_while(|it| *it == b' ')
                .count(),
        };
        let edits = self.edit_lines(|line| Some(taken(line)).filter(|taken| *taken > 0));
        let edits = edits.into_iter().map(|range| (range, String::new(), false));
        self.shift_text(edits.collect(), cx);
    }

    /// The lines `selection` is on, the first and the last included. A selection that ends at
    /// the start of a line has nothing of that line, but one that takes a line break is over
    /// two lines.
    fn lines_of(&self, selection: Selection) -> Range<usize> {
        let line = |offset| {
            let point = self.buffer.offset_to_point(self.buffer.clip_offset(offset));
            point.unwrap_or_default().line
        };
        let range = selection.range();
        line(range.start)..line(range.end) + 1
    }

    /// The lines of each selection that are of none before it.
    pub(crate) fn selected_lines(&self) -> Vec<Range<usize>> {
        let mut next = 0;
        let lines = self.selections.iter().map(|selection| {
            let mut lines = self.lines_of(selection);
            // Only the break of the line before is selected.
            let last = self.buffer.point_to_offset(Point::new(lines.end - 1, 0));
            if lines.len() > 1 && last == Ok(selection.range().end) {
                lines.end -= 1;
            }
            lines.start = lines.start.max(next);
            next = next.max(lines.end);
            lines
        });
        lines.filter(|lines| !lines.is_empty()).collect()
    }

    /// For each line of the selections, once, the start of it to replace: as many bytes as
    /// `taken` says of its text, or nothing to do there.
    fn edit_lines(&self, taken: impl Fn(&str) -> Option<usize>) -> Vec<Range<usize>> {
        let lines = self.selected_lines().into_iter().flatten();
        let edits = lines.filter_map(|line| {
            let start = self.buffer.point_to_offset(Point::new(line, 0)).ok()?;
            let text = self.buffer.line_text(line).unwrap_or_default();
            taken(&text).map(|taken| start..start + taken)
        });
        edits.collect()
    }

    /// Makes these replacements as an undo step of its own, and keeps the same text selected.
    pub(crate) fn shift_text(&mut self, shifts: Vec<Shift>, cx: &mut Context<Self>) {
        let edits = shifts
            .iter()
            .map(|(range, text, _)| (range.clone(), &**text));
        let edits: Vec<_> = edits.collect();
        if self.read_only || edits.is_empty() {
            return;
        }
        // From the last: each leaves the ones before it where they were.
        let moved = |offset| {
            shifts.iter().rev().fold(offset, |offset, shift| {
                let (range, new_len) = (shift.0.clone(), shift.1.len());
                if shift.2 && range == (offset..offset) {
                    return offset + new_len;
                }
                Change { range, new_len }.moved(offset)
            })
        };
        let before = self.selections.clone();
        let after = before.map(|it| Selection::new(moved(it.anchor()), moved(it.head())));
        self.close_undo_group(cx);
        self.update_document(cx, |document, cx| {
            document.keep_indentation();
            if document.edit_all(&edits, before, cx).is_some() {
                document.select_after(after.clone());
            }
            document.close_undo_group();
        });
        self.selections = self.clipped(&after);
        self.hide_completions(cx);
        cx.emit(EditorEvent::Edited);
        self.show_cursor(cx);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use gpui::{Entity, TestAppContext, VisualTestContext};

    use super::*;
    use crate::editor::tests::{click_in_the_editor, open_editor};

    /// The text, with the selections marked in it: `[` the anchor and `>` the head, or `|` a
    /// cursor.
    pub(crate) fn state(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> String {
        editor.read_with(cx, |editor, _| {
            let mut text = editor.buffer.text();
            for selection in editor.selections.iter().rev() {
                let (anchor, head) = (selection.anchor(), selection.head());
                let mut marks = [(anchor, "["), (head, ">")];
                marks.sort();
                match selection.is_empty() {
                    true => text.insert(head, '|'),
                    false => marks
                        .iter()
                        .rev()
                        .for_each(|(at, mark)| text.insert_str(*at, mark)),
                }
            }
            text
        })
    }

    pub(crate) fn select(
        editor: &Entity<Editor>,
        selections: &[(usize, usize)],
        cx: &mut VisualTestContext,
    ) {
        editor.update(cx, |editor, cx| {
            let mut all = selections
                .iter()
                .map(|(anchor, head)| Selection::new(*anchor, *head));
            let mut selected = xm_text::Selections::from(all.next().unwrap());
            all.for_each(|selection| selected.add(selection));
            editor.set_selections(selected, cx);
        });
    }

    #[gpui::test]
    fn tab_and_shift_tab_move_the_selected_lines_by_a_level(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("one {\n  two\n\n  three\n}\n", cx);
        click_in_the_editor(cx);
        let after = |keys, cx: &mut VisualTestContext| {
            cx.simulate_keystrokes(keys);
            state(&editor, cx)
        };

        // From inside `two` to inside `three`: what is selected stays selected, and an empty
        // line stays empty.
        select(&editor, &[(9, 16)], cx);
        let start = "one {\n  t[wo\n\n  t>hree\n}\n";
        assert_eq!(state(&editor, cx), start);
        let more = "one {\n    t[wo\n\n    t>hree\n}\n";
        assert_eq!(after("tab", cx), more);
        // One step to undo and redo, with the selection.
        assert_eq!(after("cmd-z", cx), start);
        assert_eq!(after("cmd-shift-z", cx), more);
        assert_eq!(after("shift-tab", cx), start);
        assert_eq!(after("shift-tab", cx), "one {\nt[wo\n\nt>hree\n}\n");
        // With nothing left to take it does nothing, and there is no step to undo for it.
        assert_eq!(after("shift-tab", cx), "one {\nt[wo\n\nt>hree\n}\n");
        assert_eq!(after("cmd-z", cx), start);

        // Backwards, from the start of a line to the start of another, which is not of it.
        select(&editor, &[(13, 6)], cx);
        assert_eq!(after("tab", cx), "one {\n>    two\n\n[  three\n}\n");
        assert_eq!(after("shift-tab", cx), "one {\n>  two\n\n[  three\n}\n");
    }

    #[gpui::test]
    fn enter_keeps_the_indentation_of_the_line(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("a\n    bc\n\t d\n", cx);
        click_in_the_editor(cx);
        let after = |keys, cx: &mut VisualTestContext| {
            cx.simulate_keystrokes(keys);
            state(&editor, cx)
        };
        // In the text of a line, in its indentation, and before it.
        select(&editor, &[(7, 7)], cx);
        assert_eq!(after("enter", cx), "a\n    b\n    |c\n\t d\n");
        assert_eq!(after("cmd-z", cx), "a\n    b|c\n\t d\n");
        select(&editor, &[(4, 4)], cx);
        assert_eq!(after("enter", cx), "a\n\n  |  bc\n\t d\n");
        cx.simulate_keystrokes("cmd-z");
        select(&editor, &[(2, 2)], cx);
        assert_eq!(after("enter", cx), "a\n\n|    bc\n\t d\n");
        cx.simulate_keystrokes("cmd-z");
        // In place of what is selected, with the indentation of where that starts, and at
        // every cursor, as one step.
        select(&editor, &[(7, 10)], cx);
        assert_eq!(after("enter", cx), "a\n    b\n    | d\n");
        cx.simulate_keystrokes("cmd-z");
        select(&editor, &[(1, 1), (8, 8), (12, 12)], cx);
        let each = "a\n|\n    bc\n    |\n\t d\n\t |\n";
        assert_eq!(after("enter", cx), each);
        assert_eq!(after("cmd-z", cx), "a|\n    bc|\n\t d|\n");

        // A line that was left with only its indentation is left empty.
        select(&editor, &[(8, 8)], cx);
        let twice = "a\n    bc\n\n    |\n\t d\n";
        assert_eq!(after("enter enter", cx), twice);
        assert_eq!(after("enter", cx), "a\n    bc\n\n\n    |\n\t d\n");
        assert_eq!(after("cmd-z", cx), twice);
    }

    #[gpui::test]
    fn enter_after_an_opening_bracket_adds_a_level(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("", cx);
        click_in_the_editor(cx);
        // What Enter makes of a text with one cursor, at the `|`.
        let enter = |text: &str, cx: &mut VisualTestContext| {
            let at = text.find('|').unwrap();
            let document = editor.read_with(cx, |editor, _| editor.document().clone());
            document.update(cx, |document, cx| {
                document.reload(&text.replace('|', ""), cx)
            });
            select(&editor, &[(at, at)], cx);
            cx.simulate_keystrokes("enter");
            state(&editor, cx)
        };
        // A level as the text has them, or a tab if it does not tell.
        assert_eq!(enter("a {|", cx), "a {\n\t|");
        assert_eq!(enter("a\n  b(|c, d)\n", cx), "a\n  b(\n    |c, d)\n");
        assert_eq!(enter("a\n\tb = [ |\n", cx), "a\n\tb = [ \n\t\t|\n");
        // Not after one that closes, nor one with something after it, nor before one.
        assert_eq!(enter("\ta {}|", cx), "\ta {}\n\t|");
        assert_eq!(enter("\ta { b|", cx), "\ta { b\n\t|");
        assert_eq!(enter("\ta |{", cx), "\ta \n\t|{");

        // The one that closes it goes to its own line, without the spaces between them.
        assert_eq!(enter("\ta {|}", cx), "\ta {\n\t\t|\n\t}");
        assert_eq!(enter("a\n  b( | );", cx), "a\n  b(\n    |\n  );");
        assert_eq!(enter("[|]", cx), "[\n\t|\n]");
        // Only the one of its kind.
        assert_eq!(enter("(|]", cx), "(\n\t|]");
    }

    #[gpui::test]
    fn enter_after_what_opens_a_block_in_the_language_adds_a_level(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("", cx);
        click_in_the_editor(cx);
        let document = editor.read_with(cx, |editor, _| editor.document().clone());
        let enter = |text: &str, cx: &mut VisualTestContext| {
            let at = text.find('|').unwrap();
            document.update(cx, |document, cx| {
                document.reload(&text.replace('|', ""), cx)
            });
            select(&editor, &[(at, at)], cx);
            cx.simulate_keystrokes("enter");
            state(&editor, cx)
        };
        // Nothing but a bracket does, until the language is known.
        assert_eq!(enter("if a:|", cx), "if a:\n|");
        let endings = |endings: &[&str], cx: &mut VisualTestContext| {
            let endings = endings.iter().map(ToString::to_string).collect();
            document.update(cx, |document, _| document.set_indent_after(endings));
        };
        endings(&[":", "do"], cx);
        assert_eq!(enter("if a:|", cx), "if a:\n\t|");
        assert_eq!(enter("a\n  if b: |c\n", cx), "a\n  if b: \n    |c\n");
        // At the end of what is before the cursor, not elsewhere.
        assert_eq!(enter("\tif a: b|", cx), "\tif a: b\n\t|");
        assert_eq!(enter("\tif a|:", cx), "\tif a\n\t|:");
        // A word is a whole one; brackets are as in any language.
        assert_eq!(enter("\ta do|", cx), "\ta do\n\t\t|");
        assert_eq!(enter("do|", cx), "do\n\t|");
        assert_eq!(enter("\tundo|", cx), "\tundo\n\t|");
        assert_eq!(enter("\ta {|}", cx), "\ta {\n\t\t|\n\t}");
        // Of another language now.
        endings(&[], cx);
        assert_eq!(enter("if a:|", cx), "if a:\n|");
    }

    #[gpui::test]
    fn enter_between_brackets_is_one_step_at_every_cursor(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("a {}\n\tb (x)\nc\n{  }\n", cx);
        click_in_the_editor(cx);
        let after = |keys, cx: &mut VisualTestContext| {
            cx.simulate_keystrokes(keys);
            state(&editor, cx)
        };
        // Two cursors between the same brackets are one; what is selected is replaced.
        select(
            &editor,
            &[(3, 3), (9, 10), (13, 13), (15, 15), (16, 16)],
            cx,
        );
        let start = "a {|}\n\tb ([x>)\nc|\n{| | }\n";
        assert_eq!(state(&editor, cx), start);
        let split = "a {\n\t|\n}\n\tb (\n\t\t|\n\t)\nc\n|\n{\n\t|\n}\n";
        assert_eq!(after("enter", cx), split);
        assert_eq!(after("cmd-z", cx), start);
        assert_eq!(after("cmd-shift-z", cx), split);
        // What is typed next goes between them.
        cx.simulate_input("y");
        let typed = split.replace('|', "y|");
        assert_eq!(state(&editor, cx), typed);
        assert_eq!(after("cmd-z", cx), split);
    }

    #[gpui::test]
    fn a_closing_bracket_goes_back_to_the_line_of_its_opening_one(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("", cx);
        click_in_the_editor(cx);
        let after = |keys, cx: &mut VisualTestContext| {
            cx.simulate_keystrokes(keys);
            state(&editor, cx)
        };
        // An opening one does not bring its closing one, which would be typed over.
        editor.update(cx, |editor, _| editor.options.auto_close = false);
        // Written from nothing, as one step to undo and redo.
        cx.simulate_input("  a (b) {");
        cx.simulate_keystrokes("enter");
        cx.simulate_input("c");
        assert_eq!(after("enter", cx), "  a (b) {\n    c\n    |");
        cx.simulate_input("}");
        assert_eq!(state(&editor, cx), "  a (b) {\n    c\n  }|");
        assert_eq!(after("cmd-z", cx), "  a (b) {\n    c\n    |");
        assert_eq!(after("cmd-shift-z", cx), "  a (b) {\n    c\n  }|");

        // What typing a bracket makes of a text with cursors at each `|`.
        let typed = |text: &str, bracket: &str, cx: &mut VisualTestContext| {
            let cursors = text.match_indices('|').enumerate();
            let cursors: Vec<_> = cursors.map(|(i, (at, _))| (at - i, at - i)).collect();
            let document = editor.read_with(cx, |editor, _| editor.document().clone());
            document.update(cx, |document, cx| {
                document.reload(&text.replace('|', ""), cx)
            });
            select(&editor, &cursors, cx);
            cx.simulate_input(bracket);
            state(&editor, cx)
        };
        // Past those that are closed, and those of another kind. It can also go deeper.
        assert_eq!(
            typed("\ta(\n\t\t{ (b) }\n\t\t[\n\t\t|", ")", cx),
            "\ta(\n\t\t{ (b) }\n\t\t[\n\t)|"
        );
        assert_eq!(typed("  a [\n|\nb", "]", cx), "  a [\n  ]|\nb");
        // Nothing to line up with, or a line with more in it.
        assert_eq!(typed("a {}\n\t|", "}", cx), "a {}\n\t}|");
        assert_eq!(typed("a {\n\tb|", "}", cx), "a {\n\tb}|");
        assert_eq!(typed("a {\n\t|b", "}", cx), "a {\n\t}|b");
        // Only a bracket that closes, not any text.
        assert_eq!(typed("a {\n\t|", "{", cx), "a {\n\t{|");

        // Every cursor for itself; of two on a line, the first takes the indentation.
        assert_eq!(
            typed("a {\n\t|\n\tb {\n\t\t|\nc|", "}", cx),
            "a {\n}|\n\tb {\n\t}|\nc}|"
        );
        assert_eq!(typed("a {\n\t|\t|", "}", cx), "a {\n}|\t}|");
    }

    #[gpui::test]
    fn a_level_stays_what_it_was_when_the_text_was_opened(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("a {\n    b\n}\n", cx);
        click_in_the_editor(cx);
        let level = |cx: &mut VisualTestContext| {
            editor.read_with(cx, |editor, cx| editor.document().read(cx).indentation())
        };
        // The text alone would tell 8 spaces now, and then nothing.
        select(&editor, &[(4, 10)], cx);
        cx.simulate_keystrokes("tab");
        assert_eq!(state(&editor, cx), "a {\n[        b\n>}\n");
        assert_eq!(level(cx), Indentation::Spaces(4));
        cx.simulate_keystrokes("shift-tab shift-tab");
        assert_eq!(state(&editor, cx), "a {\n[b\n>}\n");
        assert_eq!(level(cx), Indentation::Spaces(4));

        // Another program wrote the file: it tells again. One that does not tell is read
        // as it is written, until its indentation is changed as such.
        let write = |text: &str, cx: &mut VisualTestContext| {
            let document = editor.read_with(cx, |editor, _| editor.document().clone());
            document.update(cx, |document, cx| document.reload(text, cx));
        };
        write("a\n   b\n", cx);
        assert_eq!(level(cx), Indentation::Spaces(3));
        write("", cx);
        assert_eq!(level(cx), Indentation::Tab);
        cx.simulate_input("a\n  b\n");
        assert_eq!(level(cx), Indentation::Spaces(2));
        cx.simulate_keystrokes("shift-up tab");
        assert_eq!(state(&editor, cx), "a\n>    b\n[");
        assert_eq!(level(cx), Indentation::Spaces(2));
    }

    #[gpui::test]
    fn shift_tab_is_for_the_line_of_every_cursor(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("a\n\t\tb\n   c\n\td e\n", cx);
        click_in_the_editor(cx);
        let after = |keys, cx: &mut VisualTestContext| {
            cx.simulate_keystrokes(keys);
            state(&editor, cx)
        };
        // Two on one line take from it once; fewer spaces than a level all go; a cursor in
        // what is taken goes to the start of the line.
        select(&editor, &[(4, 4), (5, 5), (7, 7), (12, 13)], cx);
        assert_eq!(state(&editor, cx), "a\n\t\t|b|\n |  c\n\t[d> e\n");
        assert_eq!(after("shift-tab", cx), "a\n\t|b|\n|c\n[d> e\n");
        assert_eq!(after("cmd-z", cx), "a\n\t\t|b|\n |  c\n\t[d> e\n");

        // A selection inside a line is still replaced by tab.
        select(&editor, &[(12, 13)], cx);
        assert_eq!(after("tab", cx), "a\n\t\tb\n   c\n\t\t| e\n");
        // With one over several lines, the lines of all get the level.
        select(&editor, &[(0, 0), (4, 8)], cx);
        assert_eq!(after("tab", cx), "|\ta\n\t\t\t[b\n\t  > c\n\t\t e\n");
    }
}
