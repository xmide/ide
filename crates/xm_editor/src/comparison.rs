//! What one editor shows of how its text differs from another's: a colour and a sign for the
//! lines that do, a colour behind the words, and empty rows between lines, which keep the
//! two texts side by side.
//!
//! It is of the editor and not of the document, as decorations are: other editors of the same
//! document show their text and nothing of this. It follows the text as it is edited, until
//! whoever compares the two gives the next one.

use std::ops::Range;

use gpui::{Context, Pixels, Point, SharedString, Window, point, px};
use xm_text::Buffer;
use xm_theme::Color;

use crate::document::Change;
use crate::editor::Editor;
use crate::markers::line_start_after;

/// How lines that differ are drawn.
#[derive(Clone, Debug, PartialEq)]
pub struct ComparedLines {
    /// The first line is 0.
    pub lines: Range<usize>,
    /// Behind them, also in the gutter.
    pub color: Color,
    /// One character, next to their numbers.
    pub sign: SharedString,
}

/// What an editor shows of a comparison.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Comparison {
    /// In order, none over another.
    pub lines: Vec<ComparedLines>,
    /// Stretches of the text, in bytes, with the colour behind each. In order, none over
    /// another.
    pub words: Vec<(Range<usize>, Color)>,
}

/// The rows an editor draws a line in: the one above it with what features put there, if
/// there is any, and its own. None at all for a line that is folded away.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DrawnRows {
    pub above: usize,
    pub own: usize,
}

/// A [`Comparison`] and the empty rows, by where lines start, which edits are followed by.
#[derive(Debug, Default)]
pub(crate) struct Compared {
    /// To the start of the line after, or for ever.
    lines: Vec<(Range<usize>, Color, SharedString)>,
    words: Vec<(Range<usize>, Color)>,
    /// How many rows are before the line that starts there.
    gaps: Vec<(usize, usize)>,
    /// And after the last.
    tail: usize,
}

impl Compared {
    /// `changes` were made to the text, one after another, or some that nobody knows.
    pub(crate) fn follow(&mut self, changes: Option<&[Change]>) {
        let Some(changes) = changes else {
            // Where the words are now is not known, and could be inside a character.
            self.words.clear();
            return;
        };
        let moved = |offset: usize| match offset {
            usize::MAX => offset,
            _ => changes.iter().fold(offset, line_start_after),
        };
        for (range, ..) in &mut self.lines {
            *range = moved(range.start)..moved(range.end);
        }
        for (range, _) in &mut self.words {
            let end = changes
                .iter()
                .fold(range.end, |end, change| change.moved(end));
            *range = moved(range.start)..end;
        }
        self.words.retain(|(range, _)| range.start < range.end);
        for (at, _) in &mut self.gaps {
            *at = moved(*at);
        }
    }

    /// The colour and the sign of the line that starts at `offset`, if it differs.
    pub(crate) fn line(&self, offset: usize) -> Option<(Color, &SharedString)> {
        let at = self
            .lines
            .partition_point(|(range, ..)| range.end <= offset);
        let (range, color, sign) = self.lines.get(at)?;
        range.contains(&offset).then_some((*color, sign))
    }

    /// The stretches between two places, with their colours.
    pub(crate) fn words(
        &self,
        within: Range<usize>,
    ) -> impl Iterator<Item = (Range<usize>, Color)> {
        let at = self.words.partition_point(|(it, _)| it.end <= within.start);
        let words = self.words[at..].iter();
        words
            .take_while(move |(it, _)| it.start < within.end)
            .cloned()
    }

    /// The empty rows before each line of `buffer` that has some, in order, and those after
    /// the last.
    pub(crate) fn gaps(&self, buffer: &Buffer) -> (Vec<(usize, usize)>, usize) {
        let gaps = self.gaps.iter();
        let gaps = gaps.filter_map(|(at, rows)| {
            let line = buffer.offset_to_point(buffer.clip_offset(*at)).ok()?.line;
            Some((line, *rows))
        });
        let mut gaps: Vec<_> = gaps.collect();
        gaps.dedup_by_key(|(line, _)| *line);
        (gaps, self.tail)
    }
}

impl Editor {
    /// Shows a comparison of its text with another, in place of the last. With `None` it
    /// shows its text, as any other editor.
    pub fn set_comparison(&mut self, comparison: Option<Comparison>, cx: &mut Context<Self>) {
        let Some(comparison) = comparison else {
            self.compared = None;
            self.remake_rows();
            return cx.notify();
        };
        let lines = comparison.lines.into_iter().map(|it| {
            let range = self.start_of(it.lines.start)..self.start_of(it.lines.end);
            (range, it.color, it.sign)
        });
        let lines = lines.collect();
        let compared = self.compared.get_or_insert_default();
        (compared.lines, compared.words) = (lines, comparison.words);
        cx.notify();
    }

    /// Leaves rows empty: so many before each of these lines, in order, and `tail` after the
    /// last. Only in an editor that shows a comparison. The line at the top stays there.
    pub fn set_gaps(&mut self, gaps: &[(usize, usize)], tail: usize) {
        let gaps = gaps
            .iter()
            .map(|(line, rows)| (self.start_of(*line), *rows));
        let gaps: Vec<_> = gaps.collect();
        let Some(compared) = self.compared.as_mut() else {
            return;
        };
        if (&compared.gaps, compared.tail) != (&gaps, tail) {
            (compared.gaps, compared.tail) = (gaps, tail);
            self.gaps_changed = true;
            self.remake_rows();
        }
    }

    /// Where `line` starts; what is after the last does nowhere.
    fn start_of(&self, line: usize) -> usize {
        let start = self.buffer().point_to_offset(xm_text::Point::new(line, 0));
        start.unwrap_or(usize::MAX)
    }

    /// The rows of each line as they are drawn next, without those that are left empty; and
    /// a number that is another each time that the rows are.
    pub fn rows_of_lines(&mut self, window: &Window) -> (u64, Vec<DrawnRows>) {
        self.update_rows(window);
        let lines = 0..self.buffer().line_count();
        let rows = lines.map(|line| self.rows.rows_with_texts(line));
        (self.rows_made, rows.collect())
    }

    /// The number that [`Self::rows_of_lines`] gives, without the rows.
    pub fn rows_made(&mut self, window: &Window) -> u64 {
        self.update_rows(window);
        self.rows_made
    }

    /// How far the text is scrolled.
    pub fn scrolled(&self) -> Point<Pixels> {
        point(px(self.scroll.x), px(self.scroll.y))
    }

    /// The first row of a line, counting all of those above it, also the empty ones.
    pub fn row_of(&self, line: usize) -> usize {
        self.rows.first_row(line)
    }

    /// Scrolls the text down as far as another editor's is, in the rows it is drawn in next:
    /// for whoever changed them right before it is drawn. If it does not go so far it stays
    /// at its end.
    pub fn scroll_down_to(&mut self, down: Pixels) {
        self.scroll.y = down.into();
    }

    /// Scrolls the text to a place, or as far as it goes.
    pub fn scroll_to(&mut self, scrolled: Point<Pixels>, cx: &mut Context<Self>) {
        let scroll = crate::scroll::Scroll {
            x: scrolled.x.into(),
            y: scrolled.y.into(),
        };
        let scroll = scroll.clamped(self.scroll_limits);
        if scroll != self.scroll {
            self.scroll = scroll;
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::tests::open_editor;
    use gpui::TestAppContext;

    #[gpui::test]
    fn an_editor_leaves_rows_empty_and_marks_what_differs(cx: &mut TestAppContext) {
        let text = "one\ntwo\nthree\nfour\nfive";
        let (editor, cx) = open_editor(text, cx);
        let added = Color::Rgba(0x00ff_00ff);
        let comparison = Comparison {
            lines: vec![ComparedLines {
                lines: 1..3,
                color: added,
                sign: "+".into(),
            }],
            words: vec![(4..6, added)],
        };
        editor.update(cx, |editor, cx| {
            editor.set_comparison(Some(comparison), cx);
            editor.set_gaps(&[(1, 2), (4, 1)], 3);
            cx.notify();
        });
        let drawn = |cx: &mut gpui::VisualTestContext| {
            cx.run_until_parked();
            editor.read_with(cx, |editor, _| {
                let rows = editor.drawn_rows.borrow().clone();
                (rows, editor.drawn_backgrounds.borrow().clone())
            })
        };
        let (rows, backgrounds) = drawn(cx);
        let expected = [
            "one", "/", "/", "two", "three", "four", "/", "five", "/", "/", "/",
        ];
        assert_eq!(rows, expected);
        assert_eq!(backgrounds, [3, 4]);
        // The words have a colour behind them, and the rest of their line has not.
        editor.read_with(cx, |editor, _| {
            let styles = editor.drawn_styles.borrow();
            let behind = |(range, style): &(Range<usize>, gpui::HighlightStyle)| {
                style.background_color.map(|_| range.clone())
            };
            let behind: Vec<_> = styles[&1].iter().filter_map(behind).collect();
            assert_eq!((behind.len(), &behind[0]), (1, &(0..2)));
        });
        // The cursor goes from line to line, also by the rows of a text that is wrapped.
        editor.update(cx, |editor, cx| editor.toggle_word_wrap(cx));
        cx.run_until_parked();
        crate::editor::tests::click_in_the_editor(cx);
        cx.simulate_keystrokes("cmd-up down down down down");
        let line = |cx: &mut gpui::VisualTestContext| {
            editor.read_with(cx, |editor, _| editor.line_of(editor.selection().head()))
        };
        assert_eq!(line(cx), 4);
        cx.simulate_keystrokes("up up up");
        assert_eq!(line(cx), 1);
        // The rows, without those that are empty.
        let rows = editor.update_in(cx, |editor, window, _| editor.rows_of_lines(window).1);
        assert_eq!(rows, [DrawnRows { above: 0, own: 1 }; 5]);

        // They follow the text, here with a line more before all of them.
        editor.update(cx, |editor, cx| {
            let document = editor.document().clone();
            document.update(cx, |document, cx| document.replace(&[(0..0, "zero\n")], cx));
        });
        let (rows, backgrounds) = drawn(cx);
        assert_eq!(rows[..5], ["zero", "one", "/", "/", "two"]);
        assert_eq!(backgrounds, [4, 5]);
        // And go with the comparison.
        editor.update(cx, |editor, cx| editor.set_comparison(None, cx));
        let (rows, backgrounds) = drawn(cx);
        assert_eq!((rows.len(), backgrounds.len()), (6, 0));
    }
}
