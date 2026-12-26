//! The bracket at the cursor and the one it goes with: both are drawn with a box around
//! them, and a command goes from one to the other.
//!
//! Brackets in strings and in comments are only text. Which text is that comes from the
//! highlights ([`Editor::set_highlights`]), which are made from the syntax tree: in a text
//! without them, every bracket counts.

use std::ops::Range;

use gpui::{App, Context, Div, Pixels, Window, div, prelude::*, px};
use xm_text::{Point, Selection, SyntaxKind};

use crate::editor::Editor;
use crate::indent::BRACKETS;

/// How far the other bracket is looked for to draw it: moving the cursor must not wait for
/// the whole of a very long text. The command does look in all of it.
const MAX_LINES: usize = 10_000;

/// What was found for the cursor, so that drawing again does not look again.
#[derive(Default)]
pub(crate) struct BracketPair {
    /// The version of the text and the place of the cursor it is for. `None` once the
    /// highlights are others.
    found_for: Option<(u64, usize)>,
    pair: Option<(usize, usize)>,
}

impl BracketPair {
    pub(crate) fn forget(&mut self) {
        self.found_for = None;
    }
}

impl Editor {
    /// Whether the text at `offset` is part of a string or a comment.
    fn is_in_text(&self, offset: usize) -> bool {
        let highlights = self.highlights();
        let next = highlights.partition_point(|span| span.range.start <= offset);
        let Some(span) = next.checked_sub(1).map(|index| &highlights[index]) else {
            return false;
        };
        offset < span.range.end && matches!(span.kind, SyntaxKind::String | SyntaxKind::Comment)
    }

    /// Where the bracket is that goes with the one at `offset`, no more than `max_lines`
    /// away. `None` if there is no bracket at `offset` either.
    fn matching_bracket(&self, offset: usize, max_lines: usize) -> Option<usize> {
        let at = self.buffer.offset_to_point(offset).ok()?;
        let first = self.buffer.line_text(at.line).ok()?;
        let bracket = char::from(*first.as_bytes().get(at.column)?);
        let is_open = |(open, _): &(char, char)| *open == bracket;
        let forward = BRACKETS.iter().any(is_open);
        let mut pairs = BRACKETS.iter();
        let (open, close) = *pairs.find(|(open, close)| [*open, *close].contains(&bracket))?;
        if self.is_in_text(offset) {
            return None;
        }

        // How many are open between the bracket and where the search is, itself included.
        let mut depth = 0;
        let mut find_in = |line: usize| {
            let text = self.buffer.line_text(line).ok()?;
            let start = self.buffer.point_to_offset(Point::new(line, 0)).ok()?;
            let mut ends = |column: usize| {
                let c = char::from(text.as_bytes()[column]);
                if (c != open && c != close) || self.is_in_text(start + column) {
                    return false;
                }
                match (c == open) == forward {
                    true => depth += 1,
                    false => depth -= 1,
                }
                depth == 0
            };
            // On its own line, from the bracket on.
            let column = match (line == at.line, forward) {
                (true, true) => (at.column..text.len()).find(|it| ends(*it)),
                (false, true) => (0..text.len()).find(|it| ends(*it)),
                (true, false) => (0..=at.column).rev().find(|it| ends(*it)),
                (false, false) => (0..text.len()).rev().find(|it| ends(*it)),
            };
            column.map(|column| start + column)
        };
        if forward {
            let end = self.buffer.line_count();
            (at.line..end.min(at.line.saturating_add(max_lines))).find_map(&mut find_in)
        } else {
            let from = at.line.saturating_sub(max_lines);
            (from..=at.line).rev().find_map(&mut find_in)
        }
    }

    /// The bracket at a cursor, and the one that goes with it: the bracket after the cursor
    /// or, if there is none that has another, the one before it.
    fn brackets_at(&self, cursor: usize, max_lines: usize) -> Option<(usize, usize)> {
        let places = [Some(cursor), cursor.checked_sub(1)];
        let mut places = places.into_iter().flatten();
        places.find_map(|at| Some((at, self.matching_bracket(at, max_lines)?)))
    }

    /// Moves every cursor that is at a bracket to the one that goes with it, on the same side
    /// of it, so that doing it again goes back.
    pub(crate) fn go_to_bracket(&mut self, cx: &mut Context<Self>) {
        let other = |selection: Selection| {
            let head = selection.head();
            match self.brackets_at(head, usize::MAX) {
                Some((at, other)) => Selection::cursor(other + (head - at)),
                None => selection,
            }
        };
        let selections = self.selections.map(other);
        if selections != self.selections {
            self.jump_to(selections, cx);
        }
    }

    /// The brackets to draw a box around: those of the primary cursor, in a code editor.
    pub(crate) fn shown_brackets(&mut self) -> Option<(usize, usize)> {
        let cursor = self.selection();
        if self.single_line || !cursor.is_empty() {
            return None;
        }
        let place = Some((self.document_version, cursor.head()));
        if self.brackets.found_for != place {
            self.brackets.pair = self.brackets_at(cursor.head(), MAX_LINES);
            self.brackets.found_for = place;
        }
        self.brackets.pair
    }

    /// The boxes of the brackets that are in `rows`, the visible lines.
    pub(crate) fn render_brackets(
        &mut self,
        rows: Range<usize>,
        char_width: Pixels,
        window: &Window,
        cx: &App,
    ) -> Vec<Div> {
        let Some((at, other)) = self.shown_brackets() else {
            return Vec::new();
        };
        let colors = xm_theme::colors(cx);
        let row_height = self.options.line_height;
        let boxes = [("bracket", at), ("other-bracket", other)].into_iter();
        let boxes = boxes.filter_map(|(id, offset)| {
            let place = self.buffer.offset_to_point(offset).ok()?;
            if !rows.contains(&place.line) || self.rows.rows_of(place.line) == 0 {
                return None;
            }
            let line = self.buffer.line_text(place.line).ok()?;
            let measure = self.measure_line(place.line, &line, char_width, window, cx);
            let pushed = measure.pushed(place.column);
            let width = measure.x(place.column + 1) - measure.x(place.column) - pushed;
            let (row, from) = self.row_place(place.line, place.column, &line, &measure);
            let top = self.row_top(row)?;
            let bracket = div()
                .debug_selector(|| id.into())
                .absolute()
                .top(top)
                .left(from + pushed)
                .w(width.max(px(2.0)))
                .h(row_height)
                .border_1()
                .border_color(colors.text_muted);
            Some(bracket)
        });
        boxes.collect()
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Entity, TestAppContext, VisualTestContext};
    use xm_text::HighlightSpan;

    use super::*;
    use crate::editor::tests::{click_in_the_editor, open_editor};
    use crate::indent::tests::{select, state};

    /// The text with `<` and `>` around the brackets shown for a cursor at `cursor`.
    fn shown(cursor: usize, editor: &Entity<Editor>, cx: &mut VisualTestContext) -> String {
        select(editor, &[(cursor, cursor)], cx);
        editor.update(cx, |editor, _| {
            let mut text = editor.buffer.text();
            if let Some((at, other)) = editor.shown_brackets() {
                for offset in [at.max(other), at.min(other)] {
                    text.insert(offset + 1, '>');
                    text.insert(offset, '<');
                }
            }
            text
        })
    }

    #[gpui::test]
    fn the_bracket_at_the_cursor_is_shown_with_its_pair(cx: &mut TestAppContext) {
        let text = "f(a[0], {\n\tñ(b)\n}) )x";
        let (editor, cx) = open_editor(text, cx);
        let at = |what: &str| text.find(what).unwrap();
        let mut check = |cursor, expected: &str| {
            assert_eq!(shown(cursor, &editor, cx), expected, "at {cursor}");
        };
        // The cursor before one or after it, and from both ends.
        let call = "f<(>a[0], {\n\tñ(b)\n}<)> )x";
        check(at("(a"), call);
        check(at("a["), call);
        check(at(" )x"), call);
        // Between two, the one after the cursor.
        let block = "f(a[0], <{>\n\tñ(b)\n<}>) )x";
        check(at("{"), block);
        check(at("})"), block);
        check(at(") )"), call);
        check(at("b)"), "f(a[0], {\n\tñ<(>b<)>\n}) )x");
        // Nothing at the cursor, or one that has no other.
        check(0, text);
        check(at("0"), "f(a<[>0<]>, {\n\tñ(b)\n}) )x");
        check(at(", {"), "f(a<[>0<]>, {\n\tñ(b)\n}) )x");
        check(at(")x"), text);
        check(at("x"), text);
        // Nor with something selected.
        select(&editor, &[(1, 2)], cx);
        let shown = editor.update(cx, |editor, _| editor.shown_brackets());
        assert_eq!(shown, None);
    }

    #[gpui::test]
    fn brackets_in_strings_and_comments_do_not_count(cx: &mut TestAppContext) {
        let text = "(\")\" /* ) */ )";
        let (editor, cx) = open_editor(text, cx);
        // Without a language, every one counts.
        assert_eq!(shown(0, &editor, cx), "<(>\"<)>\" /* ) */ )");
        let spans = vec![
            HighlightSpan::new(5..12, SyntaxKind::Comment),
            HighlightSpan::new(1..4, SyntaxKind::String),
            HighlightSpan::new(13..14, SyntaxKind::Punctuation),
        ];
        editor.update(cx, |editor, cx| editor.set_highlights(spans, cx));
        // The cursor did not move: it is looked for again all the same.
        assert_eq!(shown(0, &editor, cx), "<(>\")\" /* ) */ <)>");
        assert_eq!(shown(14, &editor, cx), "<(>\")\" /* ) */ <)>");
        assert_eq!(shown(2, &editor, cx), text);
        assert_eq!(shown(8, &editor, cx), text);
    }

    #[gpui::test]
    fn a_key_goes_from_a_bracket_to_the_other_and_back(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("a(\n{ b }\n) c", cx);
        click_in_the_editor(cx);
        let after = |cursors: &[(usize, usize)], cx: &mut VisualTestContext| {
            select(&editor, cursors, cx);
            cx.simulate_keystrokes("cmd-|");
            let there = state(&editor, cx);
            cx.simulate_keystrokes("cmd-|");
            (there, state(&editor, cx))
        };
        let pair = |there: &str, back: &str| (there.to_string(), back.to_string());
        let expected = pair("a(\n{ b }\n|) c", "a|(\n{ b }\n) c");
        assert_eq!(after(&[(1, 1)], cx), expected);
        let expected = pair("a(\n{ b }\n)| c", "a(|\n{ b }\n) c");
        assert_eq!(after(&[(2, 2)], cx), expected);
        // Every cursor for itself; one that is at none stays.
        let expected = pair("a(\n{ b |}\n) |c", "a(\n|{ b }\n) |c");
        assert_eq!(after(&[(3, 3), (11, 11)], cx), expected);
    }

    #[gpui::test]
    fn the_boxes_are_drawn_on_the_rows_of_wrapped_lines(cx: &mut TestAppContext) {
        // The bracket ends a line of several rows; the other is on the line after it.
        let long = "word ".repeat(300);
        let (editor, cx) = open_editor(&format!("{long}(\n)"), cx);
        click_in_the_editor(cx);
        cx.simulate_keystrokes("alt-z");
        select(&editor, &[(1500, 1500)], cx);
        cx.run_until_parked();
        let (origin, width, row) = editor.read_with(cx, |editor, _| {
            let row = editor.wrap_width.unwrap();
            (editor.text_origin, editor.char_width, row - row % 5)
        });
        let height = editor.read_with(cx, |editor, _| editor.options.line_height);
        let rows = 1501usize.div_ceil(row);
        // The view went to the cursor: what was scrolled is taken back.
        let scrolled = editor.read_with(cx, |editor, _| px(editor.scroll.y));
        let open = cx.debug_bounds("bracket").unwrap();
        let close = cx.debug_bounds("other-bracket").unwrap();
        let near = |a: Pixels, b: Pixels| (a - b).abs() < px(1.0);
        assert!(near(
            open.origin.y - origin.y + scrolled,
            height * (rows - 1) as f32
        ));
        assert!(near(
            open.origin.x - origin.x,
            width * (1500 - (rows - 1) * row) as f32
        ));
        assert!(near(close.origin.y - open.origin.y, height));
        assert!(near(close.origin.x, origin.x));
    }

    #[gpui::test]
    fn the_boxes_are_drawn_where_the_brackets_are(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("a(\n  )", cx);
        select(&editor, &[(1, 1)], cx);
        cx.run_until_parked();
        let open = cx.debug_bounds("bracket").unwrap();
        let close = cx.debug_bounds("other-bracket").unwrap();
        let options = editor.read_with(cx, |editor, _| editor.options.clone());
        let width = editor.read_with(cx, |editor, _| editor.char_width);
        assert_eq!(close.origin.y - open.origin.y, options.line_height);
        // Boxes are drawn on whole pixels of the screen.
        let is_a_character = |it: Pixels| (it - width).abs() < px(1.0);
        assert!(is_a_character(close.origin.x - open.origin.x));
        assert!(is_a_character(open.size.width));
        select(&editor, &[(0, 0)], cx);
        cx.run_until_parked();
        assert_eq!(cx.debug_bounds("bracket"), None);
    }
}
