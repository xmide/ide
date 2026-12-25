//! What one editor shows of how its text differs from another's: a colour and a sign for the
//! lines that do, a colour behind the words, and empty rows between lines, which keep the
//! two texts side by side.
//!
//! It is of the editor and not of the document, as decorations are: other editors of the same
//! document show their text and nothing of this. It follows the text as it is edited, until
//! whoever compares the two gives the next one.

use std::ops::Range;

use gpui::{
    Context, Div, MouseButton, MouseDownEvent, Pixels, Point, SharedString, Window, div, point,
    prelude::*, px,
};
use xm_text::Buffer;
use xm_theme::Color;

use crate::document::Change;
use crate::editor::Editor;
use crate::markers::line_start_after;
use crate::removed::RemovedLines;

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

/// How many lines of a cut are shown with each click.
const SHOWN_AT_ONCE: usize = 20;

/// Which lines of a cut.
#[derive(Clone, Copy)]
enum Shown {
    First,
    Last,
    All,
}

/// Says that lines are left out of a comparison.
#[must_use]
pub fn same_lines(count: usize) -> String {
    match count {
        1 => "⋯ 1 line is the same".into(),
        _ => format!("⋯ {count} lines are the same"),
    }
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
    /// What the text had before, in the place of those rows.
    pub(crate) removed: Option<Box<RemovedLines>>,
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
        if let Some(removed) = &mut self.removed {
            removed.follow(changes);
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
        let (mut gaps, tail) = match &self.removed {
            Some(removed) => removed.gaps(buffer),
            None => (gaps.collect(), self.tail),
        };
        gaps.dedup_by_key(|(line, _)| *line);
        (gaps, tail)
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

    /// Leaves these lines out, in order and none touching another, with a row in the place of
    /// each of them that says how many they are and shows more: in place of those left out
    /// before. They follow the text, and a line that a cursor goes to is shown.
    pub fn set_cuts(&mut self, cuts: Vec<Range<usize>>, cx: &mut Context<Self>) {
        if self.folds.set_cuts(cuts) {
            self.gaps_changed = true;
            // What is in view stays: the cursor may be somewhere else.
            self.selections = self.selections_out_of_hidden(cx);
        }
    }

    /// The lines that are left out now.
    pub fn cuts(&self) -> &[Range<usize>] {
        self.folds.cuts()
    }

    /// Shows the first or the last lines of a cut, or all of it.
    fn open_cut(&mut self, at: usize, which: Shown, cx: &mut Context<Self>) {
        let mut cuts = self.folds.cuts().to_vec();
        let Some(cut) = cuts.get_mut(at) else {
            return;
        };
        match which {
            Shown::First => cut.start += SHOWN_AT_ONCE,
            Shown::Last => cut.end = cut.end.saturating_sub(SHOWN_AT_ONCE),
            Shown::All => cut.start = cut.end,
        }
        cuts.retain(|cut| cut.start < cut.end);
        self.set_cuts(cuts, cx);
    }

    /// The row in the place of a cut.
    pub(crate) fn render_cut(&self, at: usize, cx: &mut Context<Self>) -> Div {
        let colors = xm_theme::colors(cx);
        let Some(cut) = self.folds.cuts().get(at).cloned() else {
            return div();
        };
        let button = |name: &str, title: String, which: Shown, cx: &mut Context<Self>| {
            let selector = format!("cut-{at}-{name}");
            let press = cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                this.open_cut(at, which, cx);
                cx.stop_propagation();
            });
            let button = div().debug_selector(move || selector).flex_none();
            let button = button.cursor_pointer().text_color(colors.accent);
            button
                .hover(|it| it.text_color(colors.text))
                .on_mouse_down(MouseButton::Left, press)
                .child(title)
        };
        // What is left at the end of the text goes on in one direction only.
        let is_long = cut.len() > SHOWN_AT_ONCE;
        let first = (is_long && cut.start > 0).then(|| {
            let title = format!("↓ {SHOWN_AT_ONCE}");
            button("first", title, Shown::First, cx)
        });
        let last = (is_long && cut.end < self.buffer().line_count()).then(|| {
            let title = format!("↑ {SHOWN_AT_ONCE}");
            button("last", title, Shown::Last, cx)
        });
        let all = button("all", "Show All".into(), Shown::All, cx);
        div()
            .flex()
            .gap_4()
            .overflow_hidden()
            .whitespace_nowrap()
            .bg(colors.elevated_background)
            .text_color(colors.text_muted)
            .child(div().flex_none().child(same_lines(cut.len())))
            .child(all)
            .children(first)
            .children(last)
    }

    /// Where `line` starts; what is after the last does nowhere.
    pub(crate) fn start_of(&self, line: usize) -> usize {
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

    /// The rows of `lines`, with those that are left empty or say something before the first
    /// and where the last ends. Of no lines, only those: `lines.start` is after them.
    pub fn rows_of_block(&self, lines: &Range<usize>) -> Range<usize> {
        self.rows.of_block(lines)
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
    use gpui::{Modifiers, TestAppContext, VisualTestContext};

    // Lists of one range are what is meant.
    #[allow(clippy::single_range_in_vec_init)]
    #[gpui::test]
    fn lines_are_left_out_and_shown_a_few_at_a_time(cx: &mut TestAppContext) {
        let lines: Vec<String> = (0..100).map(|line| format!("line {line}")).collect();
        let (editor, cx) = open_editor(&lines.join("\n"), cx);
        let set = |cuts: &[Range<usize>], cx: &mut VisualTestContext| {
            editor.update(cx, |editor, cx| editor.set_cuts(cuts.to_vec(), cx));
        };
        let drawn = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            editor.read_with(cx, |editor, _| editor.drawn_rows.borrow().clone())
        };
        let cuts = |cx: &mut VisualTestContext| editor.read_with(cx, |it, _| it.cuts().to_vec());
        let click = |button: &'static str, cx: &mut VisualTestContext| {
            cx.run_until_parked();
            let at = cx.debug_bounds(button).unwrap().center();
            cx.simulate_click(at, Modifiers::default());
        };
        let head = |cx: &mut VisualTestContext| {
            editor.read_with(cx, |it, _| it.line_of(it.selection().head()))
        };

        // At the start, where the cursor was, in the middle and at the end.
        set(&[0..30, 32..62, 64..100], cx);
        let expected = [
            "⋯ 30 lines are the same",
            "line 30",
            "line 31",
            "⋯ 30 lines are the same",
            "line 62",
            "line 63",
            "⋯ 36 lines are the same",
        ];
        assert_eq!(drawn(cx), expected);
        assert_eq!(head(cx), 30);
        // The cursor goes over them.
        crate::editor::tests::click_in_the_editor(cx);
        editor.update(cx, |editor, cx| {
            let start = editor.start_of(31);
            editor.set_selection(xm_text::Selection::cursor(start), cx);
        });
        cx.simulate_keystrokes("down");
        assert_eq!(head(cx), 62);
        cx.simulate_keystrokes("up");
        assert_eq!(head(cx), 31);

        // A few from either end, and then the rest at once.
        click("cut-1-first", cx);
        assert_eq!(cuts(cx), [0..30, 52..62, 64..100]);
        click("cut-1-all", cx);
        assert_eq!(cuts(cx), [0..30, 64..100]);
        // A click is of the row, and not of the text under it.
        assert_eq!(head(cx), 31);
        set(&[0..30, 32..62, 64..100], cx);
        click("cut-1-last", cx);
        assert_eq!(cuts(cx), [0..30, 32..42, 64..100]);
        // Nothing is before the first, nor after the last.
        let button = |name: &'static str, cx: &mut VisualTestContext| {
            set(&[0..30, 64..100], cx);
            cx.run_until_parked();
            cx.debug_bounds(name).is_some()
        };
        assert!(button("cut-0-last", cx) && !button("cut-0-first", cx));

        // One that is gone to is shown with some around it.
        set(&[0..30, 32..62], cx);
        editor.update(cx, |editor, cx| {
            let start = editor.start_of(40);
            editor.jump_to(xm_text::Selection::cursor(start), cx);
        });
        cx.run_until_parked();
        assert_eq!(cuts(cx), [0..30, 32..37, 44..62]);

        // A click below the text, or on the row after it, is of the last line there is; and
        // the keys stop at it, and at the first.
        set(&[0..30, 34..100], cx);
        cx.run_until_parked();
        let below =
            cx.debug_bounds("cut-1-all").unwrap().bottom_right() + point(px(200.0), px(50.0));
        cx.simulate_click(below, Modifiers::default());
        assert_eq!((head(cx), cuts(cx)), (33, vec![0..30, 34..100]));
        cx.simulate_keystrokes("down");
        assert_eq!((head(cx), cuts(cx)), (33, vec![0..30, 34..100]));
        cx.simulate_keystrokes("up up up up up pageup");
        assert_eq!((head(cx), cuts(cx)), (30, vec![0..30, 34..100]));
        cx.simulate_keystrokes("pagedown pagedown cmd-up");
        assert_eq!((head(cx), cuts(cx)), (30, vec![0..30, 34..100]));

        // What is shown of a cut at the top comes under it, and the view stays where it was
        // when the cursor is somewhere else.
        set(&[], cx);
        editor.update(cx, |editor, cx| {
            let start = editor.start_of(0);
            editor.set_selection(xm_text::Selection::cursor(start), cx);
        });
        cx.run_until_parked();
        let row = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            editor.read_with(cx, |it, _| it.scrolled().y / it.options.line_height)
        };
        let scroll = |rows: f32, cx: &mut VisualTestContext| {
            editor.update(cx, |editor, cx| {
                let down = editor.options.line_height * rows;
                editor.scroll_to(point(px(0.0), down), cx);
            });
        };
        scroll(40.0, cx);
        assert_eq!(row(cx), 40.0);
        set(&[10..30], cx);
        assert_eq!((row(cx), drawn(cx)[0].as_str()), (21.0, "line 40"));
        scroll(10.0, cx);
        assert_eq!(drawn(cx)[0], "⋯ 20 lines are the same");
        set(&[15..30], cx);
        assert_eq!((row(cx), drawn(cx)[0].as_str()), (10.0, "line 10"));

        // They go with the text, those at the end as far as it goes, and with a fold.
        set(&[10..20, 90..100], cx);
        editor.update(cx, |editor, cx| {
            let document = editor.document().clone();
            document.update(cx, |document, cx| {
                let end = document.buffer().len();
                document.replace(&[(0..0, "a\nb\n"), (end..end, "\nmore")], cx)
            });
        });
        assert_eq!(cuts(cx), [12..22, 92..103]);
        // A line put at either side of one is not in it.
        for line in [12, 23] {
            editor.update(cx, |editor, cx| {
                let start = editor.start_of(line);
                let document = editor.document().clone();
                document.update(cx, |it, cx| it.replace(&[(start..start, "new\n")], cx));
            });
        }
        assert_eq!(cuts(cx), [13..23, 94..105]);
        editor.update(cx, |editor, cx| {
            let document = editor.document().clone();
            let (first, second) = (editor.start_of(12), editor.start_of(23));
            let edits = [(first..first + 4, ""), (second..second + 4, "")];
            document.update(cx, |it, cx| it.replace(&edits, cx));
        });
        assert_eq!(cuts(cx), [12..22, 92..103]);
        editor.update(cx, |editor, cx| {
            editor.set_fold_blocks(Some([5..=15].into()), cx);
            editor.toggle_fold(5, cx);
        });
        let rows = drawn(cx);
        let at = rows.iter().position(|it| it == "line 3").unwrap();
        assert_eq!(rows[at + 1..at + 3], ["⋯ 10 lines are the same", "line 20"]);
    }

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
