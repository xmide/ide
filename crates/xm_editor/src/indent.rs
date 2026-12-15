//! The tab key and shift-tab: levels of indentation, put in and taken away. And Enter, which
//! keeps the indentation of the line.
//!
//! What a level is comes from the text: see [`Document::indentation`](crate::Document).

use std::ops::Range;

use gpui::Context;
use xm_text::{Indentation, Point, Selection};

use crate::display::display_column;
use crate::document::Change;
use crate::editor::{Editor, EditorEvent};
use crate::settings::TAB_SIZE;

impl Editor {
    /// What Enter writes at every cursor, in place of what is selected: a line break and the
    /// indentation of the line, no more of it than is before the cursor. Where
    /// nothing else is before the cursor, the line it leaves is empty, without spaces that
    /// nobody sees.
    pub(crate) fn insert_newline(&mut self, cx: &mut Context<Self>) {
        let edit = |selection: Selection| {
            let range = selection.range();
            let start = self.buffer.offset_to_point(range.start).unwrap_or_default();
            let line = self.buffer.line_text(start.line).unwrap_or_default();
            let before = line.get(..start.column).unwrap_or_default();
            let text = before.trim_start_matches([' ', '\t']);
            let indentation = &before[..before.len() - text.len()];
            let from = match text.is_empty() {
                true => range.start - before.len(),
                false => range.start,
            };
            (from..range.end, format!("\n{indentation}"))
        };
        let edits: Vec<_> = self.selections.iter().map(edit).collect();
        let edits = edits
            .iter()
            .map(|(range, text)| (range.clone(), text.as_str()));
        self.replace_each(edits.collect(), cx);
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
            let into_level = display_column(&line, start.column, TAB_SIZE) % level;
            (range, &level_text[into_level..])
        };
        self.replace_each(self.selections.iter().map(edit).collect(), cx);
    }

    /// Puts a level before each selected line. An empty line stays empty.
    fn indent_lines(&mut self, cx: &mut Context<Self>) {
        let level = match self.document().read(cx).indentation() {
            Indentation::Tab => "\t".to_owned(),
            Indentation::Spaces(level) => " ".repeat(level),
        };
        let edits = self.edit_lines(|line| (!line.is_empty()).then_some(0));
        let edits = edits.into_iter().map(|range| (range, level.as_str()));
        self.shift_lines(edits.collect(), cx);
    }

    /// What shift-tab does: takes a tab, or up to a level of spaces, from the start of each
    /// selected line and of the line of each cursor.
    pub(crate) fn outdent(&mut self, cx: &mut Context<Self>) {
        let level = match self.document().read(cx).indentation() {
            Indentation::Tab => TAB_SIZE,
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
        self.shift_lines(edits.into_iter().map(|range| (range, "")).collect(), cx);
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

    /// For each line of the selections, once, the start of it to replace: as many bytes as
    /// `taken` says of its text, or nothing to do there.
    fn edit_lines(&self, taken: impl Fn(&str) -> Option<usize>) -> Vec<Range<usize>> {
        let mut edits = Vec::new();
        let mut next = 0;
        for selection in self.selections.iter() {
            let lines = self.lines_of(selection);
            for line in lines.start.max(next)..lines.end {
                let Ok(start) = self.buffer.point_to_offset(Point::new(line, 0)) else {
                    continue;
                };
                // Only the break of the line before is selected.
                if line > lines.start && start == selection.range().end {
                    continue;
                }
                next = line + 1;
                let text = self.buffer.line_text(line).unwrap_or_default();
                edits.extend(taken(&text).map(|taken| start..start + taken));
            }
        }
        edits
    }

    /// Makes these replacements at the start of lines as an undo step of its own, and keeps
    /// the same text selected.
    fn shift_lines(&mut self, edits: Vec<(Range<usize>, &str)>, cx: &mut Context<Self>) {
        if self.read_only || edits.is_empty() {
            return;
        }
        // From the last: each leaves the ones before it where they were.
        let moved = |offset| {
            edits.iter().rev().fold(offset, |offset, (range, text)| {
                let (range, new_len) = (range.clone(), text.len());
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
mod tests {
    use gpui::{Entity, TestAppContext, VisualTestContext};

    use super::*;
    use crate::editor::tests::{click_in_the_editor, open_editor};

    /// The text, with the selections marked in it: `[` the anchor and `>` the head, or `|` a
    /// cursor.
    fn state(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> String {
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

    fn select(editor: &Entity<Editor>, selections: &[(usize, usize)], cx: &mut VisualTestContext) {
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
