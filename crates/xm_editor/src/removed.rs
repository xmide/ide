//! The lines that an old version of the text had and this one lacks, drawn in one column with
//! it: above the lines that took their place, with their own numbers and colours. They are no
//! text of the editor: nothing goes into them, and they are not selected.
//!
//! They are in the rows that a comparison leaves empty between lines (`comparison.rs`). Which
//! line they are above follows the text as it is edited.

use std::ops::{Range, RangeInclusive};

use gpui::{Context, HighlightStyle, SharedString};
use xm_text::{Buffer, HighlightSpan, Point};
use xm_theme::{Color, ThemeColors};

use crate::display::{drawn_offset, expand_tabs, line_parts, line_runs, merged_runs};
use crate::document::Change;
use crate::editor::Editor;
use crate::markers::line_start_after;
use crate::wrap::{columns_of_row, line_breaks_with};

/// Lines of an old version, for the editor that has the new one to show. Made by the editor
/// that has the old one, with what that shows of the comparison.
#[derive(Clone, Debug)]
pub struct RemovedLines {
    text: Buffer,
    /// Only those in the lines that are shown.
    spans: Vec<HighlightSpan>,
    words: Vec<(Range<usize>, Color)>,
    /// In order.
    blocks: Vec<Block>,
    color: Color,
    sign: SharedString,
    /// What the rows of the blocks were made for: how many cells wide, and those of a tab.
    made_for: Option<(Option<usize>, usize)>,
}

/// Lines that are drawn together.
#[derive(Clone, Debug)]
struct Block {
    /// The line they are above, in the new text; and once they are in the editor, a place in
    /// it, or `usize::MAX` for those after the last.
    at: usize,
    lines: Range<usize>,
    /// The row that each begins at and, last, how many there are.
    starts: Vec<usize>,
}

/// A line as it is drawn, with spaces in place of tabs, and where its rows begin in that.
pub(crate) struct DrawnLine {
    text: String,
    breaks: Vec<usize>,
    runs: Vec<(Range<usize>, HighlightStyle)>,
}

/// One row of them.
pub(crate) struct RemovedRow {
    /// The number of its line, if it is the first of it.
    pub(crate) number: Option<usize>,
    pub(crate) text: String,
    pub(crate) runs: Vec<(Range<usize>, HighlightStyle)>,
}

impl RemovedLines {
    /// What is behind them.
    pub(crate) fn color(&self) -> Color {
        self.color
    }

    pub(crate) fn sign(&self) -> &SharedString {
        &self.sign
    }

    /// How many lines the text they are of has.
    pub(crate) fn line_count(&self) -> usize {
        self.text.line_count()
    }

    pub(crate) fn follow(&mut self, changes: &[Change]) {
        for block in self.blocks.iter_mut().filter(|it| it.at != usize::MAX) {
            block.at = changes.iter().fold(block.at, line_start_after);
        }
    }

    /// Makes their rows again if they are for another width.
    pub(crate) fn wrap(&mut self, width: Option<usize>, tab_size: usize) {
        let made_for = Some((width, tab_size));
        if self.made_for == made_for {
            return;
        }
        self.made_for = made_for;
        for block in &mut self.blocks {
            let rows = |line: usize| match width {
                Some(width) => {
                    let text = self.text.line_text(line).unwrap_or_default();
                    line_breaks_with(&text, width, tab_size, &[]).len() + 1
                }
                None => 1,
            };
            let mut next = 0;
            block.starts = vec![0];
            for line in block.lines.clone() {
                next += rows(line);
                block.starts.push(next);
            }
        }
    }

    /// The rows to leave for them before each line of the new text `buffer`, in order, and
    /// after the last.
    pub(crate) fn gaps(&self, buffer: &Buffer) -> (Vec<(usize, usize)>, usize) {
        let rows = |block: &Block| block.starts.last().copied().unwrap_or(0);
        let after = self.blocks.partition_point(|it| it.at != usize::MAX);
        let gaps = self.blocks[..after].iter().filter_map(|block| {
            let at = buffer.clip_offset(block.at);
            Some((buffer.offset_to_point(at).ok()?.line, rows(block)))
        });
        let tail = self.blocks.get(after).map_or(0, rows);
        (gaps.collect(), tail)
    }

    /// The row `row` of those that are above the line that is at `above`, up to its end, or
    /// after the last for `None`. `last` is the line that was drawn before this, if one was.
    pub(crate) fn row(
        &self,
        above: Option<RangeInclusive<usize>>,
        row: usize,
        colors: &ThemeColors,
        last: &mut Option<(usize, DrawnLine)>,
    ) -> Option<RemovedRow> {
        let above = above.unwrap_or(usize::MAX..=usize::MAX);
        let block = self.blocks.partition_point(|it| it.at < *above.start());
        let block = self.blocks.get(block).filter(|it| above.contains(&it.at))?;
        let of_block = block.starts.partition_point(|start| *start <= row) - 1;
        let line = block.lines.start + of_block;
        if line >= block.lines.end {
            return None;
        }
        let of_line = row - block.starts[of_block];
        // The rows of a line are next to one another, and it may be very long.
        if last.as_ref().is_none_or(|(it, _)| *it != line) {
            *last = Some((line, self.line(line, colors)?));
        }
        let (_, drawn) = last.as_ref()?;
        let Range { start, end } = columns_of_row(&drawn.breaks, drawn.text.len(), of_line);
        let first = drawn.runs.partition_point(|(run, _)| run.end <= start);
        let runs = drawn.runs[first..].iter();
        let runs = runs.take_while(|(run, _)| run.start < end);
        let runs = runs.map(|(run, style)| {
            (
                run.start.max(start) - start..run.end.min(end) - start,
                *style,
            )
        });
        Some(RemovedRow {
            number: (of_line == 0).then_some(line),
            runs: runs.collect(),
            text: drawn.text[start..end].to_owned(),
        })
    }

    /// All of a line, as it is drawn.
    fn line(&self, line: usize, colors: &ThemeColors) -> Option<DrawnLine> {
        let (width, tab_size) = self.made_for?;
        let raw = self.text.line_text(line).ok()?;
        let start = self.text.point_to_offset(Point::new(line, 0)).ok()?;
        let end = start + raw.len();
        let breaks = width.map(|width| line_breaks_with(&raw, width, tab_size, &[]));
        let breaks = breaks.unwrap_or_default().into_iter();
        let first = self.spans.partition_point(|it| it.range.end <= start);
        let spans = self.spans[first..].iter();
        let spans = spans.take_while(|it| it.range.start < end).cloned();
        let first = self.words.partition_point(|(it, _)| it.end <= start);
        let words = self.words[first..].iter();
        let words = words.take_while(|(it, _)| it.start < end).cloned();
        let code = line_runs(&raw, start, &spans.collect::<Vec<_>>(), tab_size);
        let words = line_parts(&raw, start, words, tab_size);
        let runs = merged_runs(&code, &words).into_iter();
        let runs = runs.map(|(run, kind, behind)| {
            let style = HighlightStyle {
                color: kind.map(|kind| colors.syntax.color(kind)),
                background_color: behind.map(|color| color.resolve(colors)),
                ..HighlightStyle::default()
            };
            (run, style)
        });
        Some(DrawnLine {
            breaks: breaks.map(|at| drawn_offset(&raw, at, tab_size)).collect(),
            runs: runs.collect(),
            text: expand_tabs(&raw, tab_size),
        })
    }
}

impl Editor {
    /// Lines of its text, for the editor of a newer version of it to show: each stretch of
    /// them with the line of that one it is above, in order. They have the colours that this
    /// editor shows in them, those of the language and of the comparison.
    pub fn removed_lines(&self, blocks: Vec<(usize, Range<usize>)>) -> RemovedLines {
        let text = self.buffer().clone();
        let blocks = blocks.into_iter().map(|(at, lines)| Block {
            at,
            lines,
            starts: vec![0],
        });
        let blocks: Vec<Block> = blocks.filter(|it| !it.lines.is_empty()).collect();
        let ranges = blocks.iter().map(|it| &it.lines);
        let ranges = ranges.map(|it| self.start_of(it.start)..self.start_of(it.end));
        let ranges: Vec<_> = ranges.collect();
        let is_shown = |range: &Range<usize>| {
            let at = ranges.partition_point(|it| it.end <= range.start);
            ranges.get(at).is_some_and(|it| it.start < range.end)
        };
        let spans = self.highlights().iter();
        let spans = spans.filter(|it| is_shown(&it.range)).cloned().collect();
        let compared = self.compared.as_ref();
        let first = ranges.first().map(|it| it.start);
        let look = compared.zip(first).and_then(|(it, at)| it.line(at));
        let (color, sign) = look.map_or((Color::Rgba(0), SharedString::default()), |(it, sign)| {
            (it, sign.clone())
        });
        RemovedLines {
            words: compared.map_or(Vec::new(), |it| it.words(0..usize::MAX).collect()),
            text,
            spans,
            blocks,
            color,
            sign,
            made_for: None,
        }
    }

    /// Shows lines that an old version of its text had, in place of those shown before. Only
    /// in an editor that shows a comparison. The line at the top stays there.
    pub fn show_removed(&mut self, removed: Option<RemovedLines>, cx: &mut Context<Self>) {
        let removed = removed.map(|mut removed| {
            for block in &mut removed.blocks {
                block.at = self.start_of(block.at);
            }
            Box::new(removed)
        });
        let Some(compared) = self.compared.as_mut() else {
            return;
        };
        if removed.is_some() || compared.removed.is_some() {
            compared.removed = removed;
            self.gaps_changed = true;
            self.remake_rows();
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui::{AppContext, TestAppContext, VisualTestContext};

    use super::*;
    use crate::editor::tests::open_editor;
    use crate::{ComparedLines, Comparison};

    // A list of one range is what is meant.
    #[allow(clippy::single_range_in_vec_init)]
    #[gpui::test]
    fn lines_that_were_removed_are_drawn_above_the_new_ones(cx: &mut TestAppContext) {
        let old_text = "one\nold two\nold 2\nthree\nfour\nfive\nlast";
        let (editor, cx) = open_editor("one\nnew two\nthree\nfive", cx);
        let old =
            cx.update(|window, cx| cx.new(|cx| Editor::new(Buffer::from(old_text), window, cx)));
        let (red, darker) = (Color::Rgba(0xff000020), Color::Rgba(0xff000060));
        let lines = |lines: Range<usize>| ComparedLines {
            lines,
            color: red,
            sign: "−".into(),
        };
        let comparison = Comparison {
            lines: vec![lines(1..3), lines(4..5), lines(6..7)],
            words: vec![(4..7, darker)],
        };
        let removed = old.update(cx, |old, cx| {
            old.set_comparison(Some(comparison), cx);
            old.removed_lines(vec![(1, 1..3), (3, 4..5), (4, 6..7)])
        });
        assert_eq!((removed.color(), removed.sign().as_ref()), (red, "−"));
        editor.update(cx, |editor, cx| {
            editor.set_comparison(Some(Comparison::default()), cx);
            editor.show_removed(Some(removed.clone()), cx);
        });
        let drawn = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            editor.read_with(cx, |it, _| it.drawn_rows.borrow().join("|"))
        };
        let all = "one|- old two|- old 2|new two|three|- four|five|- last";
        assert_eq!(drawn(cx), all);

        // Each has its number and its colours, and nothing is past the last.
        editor.read_with(cx, |editor, cx| {
            let colors = xm_theme::colors(cx);
            let removed = editor.compared.as_ref().unwrap().removed.as_ref().unwrap();
            let row = |line: usize, at: usize| {
                let start = editor.start_of(line);
                let above = (start != usize::MAX).then_some(start..=start);
                removed.row(above, at, &colors, &mut None)
            };
            let first = row(1, 0).unwrap();
            assert_eq!((first.number, first.text.as_str()), (Some(1), "old two"));
            let behind = first
                .runs
                .iter()
                .map(|(at, style)| (at.clone(), style.background_color));
            let expected = (0..3, Some(darker.resolve(&colors)));
            assert_eq!(behind.collect::<Vec<_>>(), [expected]);
            assert_eq!(row(1, 1).unwrap().number, Some(2));
            assert!(row(1, 2).is_none() && row(2, 0).is_none());
            assert_eq!(row(4, 0).unwrap().number, Some(6));
        });
        // They are no text: the cursor goes over them, and what is typed goes to the line.
        crate::editor::tests::click_in_the_editor(cx);
        cx.simulate_keystrokes("cmd-up down");
        cx.simulate_input("x");
        assert_eq!(drawn(cx), all.replace("new two", "xnew two"));
        // They go with the line they are above.
        cx.simulate_keystrokes("cmd-up enter");
        let moved = all.replace("one|", "|one|").replace("new two", "xnew two");
        assert_eq!(drawn(cx), moved);

        // Cut lines come before them, and in a wrapped text they are wrapped too.
        editor.update(cx, |editor, cx| {
            editor.set_cuts([0..2].to_vec(), cx);
            editor.toggle_word_wrap(cx);
        });
        let rows = drawn(cx);
        let expected = "⋯ 2 lines are the same|- old two|- old 2|xnew two";
        assert!(rows.starts_with(expected), "{rows}");
        let mut removed = removed;
        removed.wrap(Some(4), 4);
        let rows = |it: &RemovedLines| {
            it.blocks
                .iter()
                .map(|it| it.starts.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(rows(&removed), [vec![0, 2, 4], vec![0, 1], vec![0, 1]]);
        let second = cx.update(|_, cx| {
            removed
                .row(Some(1..=1), 1, &xm_theme::colors(cx), &mut None)
                .unwrap()
        });
        assert_eq!((second.number, second.text.as_str()), (None, "two"));

        editor.update(cx, |editor, cx| editor.show_removed(None, cx));
        assert!(!drawn(cx).contains("- "));
    }
}
