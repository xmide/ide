//! Sticky scroll: while a block goes on below the top of the editor, the line that opens
//! it stays drawn there, so that it is known what the text in sight is inside of.
//!
//! The blocks are those the editor folds by (`folding.rs`): what the language says where
//! it is known, else what the indentation tells. The fixed lines are drawn over the first
//! rows of the text, the outermost block first, and at most [`MAX_LINES`]: of more, the
//! innermost are left out. A click on one goes to its line.
//!
//! Which lines are fixed is asked of the row that would be under each of them: the line
//! at the top of the editor gives the first, the line of the row under that one the
//! second, and so on. When that row is the last of the block, the fixed line is pushed up
//! by what is scrolled of the first row, and so goes away with its block.

use gpui::{
    AnyElement, Context, HighlightStyle, MouseButton, Pixels, StyledText, div, prelude::*, px,
};
use xm_text::{Point, Selection};

use crate::display::{display_lines, drawn_offset, line_runs};
use crate::editor::Editor;
use crate::fold::Block;
use crate::wrap::{WrapMap, line_breaks_with};

/// How many lines are fixed at most.
pub(crate) const MAX_LINES: usize = 5;

/// A line fixed at the top.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Fixed {
    pub line: usize,
    /// Whether the last row of its block is the one under it: it is on its way out.
    pub leaving: bool,
}

/// The lines to fix when `top` is the first row in sight: of `blocks`, which are in the
/// order of their first line, and with the rows of the text as `rows` has them.
pub(crate) fn fixed_lines(blocks: &[Block], rows: &WrapMap, top: usize) -> Vec<Fixed> {
    let mut fixed: Vec<Fixed> = Vec::new();
    while fixed.len() < MAX_LINES {
        // The row that would be under the next one.
        let under = top + fixed.len();
        if under >= rows.row_count() {
            break;
        }
        let (line, _) = rows.line_at(under);
        // The blocks that line is in and that begin above that row, the outermost first:
        // the next is the one after those that are fixed already.
        let around = |block: &&Block| {
            let begins_above = rows.rows_of(block.first) > 0 && rows.first_row(block.first) < under;
            block.first < line && line <= block.last && begins_above
        };
        let mut around = blocks.iter().filter(around);
        let Some(block) = around.find(|block| fixed.iter().all(|it| it.line < block.first)) else {
            break;
        };
        let last_row = rows.first_row(block.last) + rows.rows_of(block.last).saturating_sub(1);
        fixed.push(Fixed {
            line: block.first,
            leaving: last_row <= under,
        });
    }
    fixed
}

impl Editor {
    /// Whether the lines that open the blocks around the text in sight stay at the top:
    /// what the settings say, or what Toggle Sticky Scroll chose for this editor. Never
    /// in a text field.
    pub fn sticks(&self) -> bool {
        !self.single_line && self.sticky_override.unwrap_or(self.options.sticky_scroll)
    }

    /// Fixes those lines in this editor, or no longer, whatever the settings say.
    pub fn toggle_sticky_scroll(&mut self, cx: &mut Context<Self>) {
        self.sticky_override = Some(!self.sticks());
        cx.notify();
    }

    /// The lines that are fixed now.
    pub(crate) fn fixed_lines(&mut self) -> Vec<Fixed> {
        if !self.sticks() || self.shown_rows.start == 0 && self.scroll.y <= 0.0 {
            return Vec::new();
        }
        self.refresh_sticky_blocks();
        let blocks = self
            .sticky_blocks
            .as_ref()
            .map(|(_, blocks)| blocks.as_slice());
        fixed_lines(
            blocks.unwrap_or_default(),
            &self.rows,
            self.shown_rows.start,
        )
    }

    /// The blocks are worked out again only for another text.
    fn refresh_sticky_blocks(&mut self) {
        let key = (self.document_version, self.given_blocks.is_some());
        if self.sticky_blocks.as_ref().is_none_or(|(of, _)| *of != key) {
            self.sticky_blocks = Some((key, self.blocks()));
        }
    }

    /// How many lines are fixed over `line` when it is the first under them: those that
    /// open the blocks it is in. A cursor on it is in sight only below them.
    pub(crate) fn fixed_over(&mut self, line: usize) -> usize {
        if !self.sticks() {
            return 0;
        }
        self.refresh_sticky_blocks();
        let blocks = self.sticky_blocks.iter().flat_map(|(_, blocks)| blocks);
        let around = blocks.filter(|block| block.first < line && line <= block.last);
        around.count().min(MAX_LINES)
    }

    /// The fixed lines, drawn over the top of the editor: each with its number, as wide
    /// as the gutter is, and its text in the colours of its syntax, scrolled across as
    /// the text under it. `shift_up` is how much of the first row is scrolled away.
    pub(crate) fn render_sticky(
        &mut self,
        shift_up: Pixels,
        wrap_width: Option<usize>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let fixed = self.fixed_lines();
        #[cfg(test)]
        {
            *self.drawn_sticky.borrow_mut() = fixed.clone();
        }
        if fixed.is_empty() {
            return None;
        }
        let colors = xm_theme::colors(cx);
        let (row_height, tab_size) = (self.options.line_height, self.options.tab_size);
        let rows = fixed.iter().enumerate().map(|(index, fixed)| {
            let line = fixed.line;
            let raw = self.buffer.line_text(line).unwrap_or_default();
            let start = self
                .buffer
                .point_to_offset(Point::new(line, 0))
                .unwrap_or(0);
            let drawn = display_lines(&self.buffer, line..line + 1, tab_size);
            let mut drawn = drawn.into_iter().next().unwrap_or_default();
            // Of a wrapped line, its first row.
            let insets = self.insets_of(line);
            let breaks = wrap_width.map(|width| line_breaks_with(&raw, width, tab_size, insets));
            if let Some(first) = breaks.and_then(|breaks| breaks.first().copied()) {
                drawn.truncate(drawn_offset(&raw, first, tab_size));
            }
            let end = start + raw.len();
            let spans = self.highlights().iter();
            let spans = spans.filter(|span| span.range.start < end && span.range.end > start);
            let spans: Vec<_> = spans.cloned().collect();
            let runs = line_runs(&raw, start, &spans, tab_size).into_iter();
            let runs = runs.filter(|(range, _)| range.end <= drawn.len());
            let style = |kind| HighlightStyle {
                color: Some(colors.syntax.color(kind)),
                ..HighlightStyle::default()
            };
            let runs: Vec<_> = runs.map(|(range, kind)| (range, style(kind))).collect();
            let text = match runs.is_empty() {
                true => StyledText::new(drawn),
                false => StyledText::new(drawn).with_highlights(runs),
            };
            let pressed = cx.listener(move |editor, _: &gpui::MouseDownEvent, window, cx| {
                cx.stop_propagation();
                editor.jump_to(Selection::cursor(start), cx);
                editor.focus_handle.focus(window);
            });
            let top = row_height * index as f32 + if fixed.leaving { shift_up } else { px(0.0) };
            div()
                .id(("sticky", line))
                .debug_selector(|| format!("sticky-{line}"))
                .absolute()
                .top(top)
                .left_0()
                .w_full()
                .h(row_height)
                .flex()
                .bg(colors.editor_background)
                .hover(|row| row.bg(colors.list_selection_background))
                .cursor_pointer()
                .occlude()
                .on_mouse_down(MouseButton::Left, pressed)
                .child(
                    div()
                        .flex_none()
                        .w(self.gutter_width)
                        .flex()
                        .justify_end()
                        .text_color(colors.editor_line_number)
                        .child((line + 1).to_string())
                        .child(div().w(crate::folding::FOLD_COLUMN)),
                )
                .child(
                    div().flex_1().overflow_hidden().child(
                        div()
                            .relative()
                            .left(px(-self.scroll.x))
                            .whitespace_nowrap()
                            .child(text),
                    ),
                )
        });
        // The first over the others: one that is leaving goes under the one above it.
        let mut rows: Vec<_> = rows.collect();
        rows.reverse();
        let height = row_height * fixed.len() as f32;
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                // Not over the minimap and the scroll bar.
                .right(match self.shows_minimap() {
                    true => crate::scrollbar::BAR_WIDTH + crate::minimap::MAP_WIDTH,
                    false => crate::scrollbar::BAR_WIDTH,
                })
                .h(height)
                .overflow_hidden()
                .child(
                    // A line under them, where the text goes on.
                    div()
                        .absolute()
                        .left_0()
                        .w_full()
                        .top(
                            height
                                + if fixed.last().is_some_and(|it| it.leaving) {
                                    shift_up
                                } else {
                                    px(0.0)
                                }
                                - px(1.0),
                        )
                        .h(px(1.0))
                        .bg(colors.border),
                )
                .children(rows)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(first: usize, last: usize) -> Block {
        Block { first, last }
    }

    fn lines(fixed: &[Fixed]) -> Vec<usize> {
        fixed.iter().map(|it| it.line).collect()
    }

    #[test]
    fn the_lines_that_open_the_blocks_around_the_top_are_fixed() {
        // 0 { 1 { 2 3 } 4 { 5 } 6 } 7: lines 3, 5 and 6 are where blocks end.
        let blocks = [block(0, 6), block(1, 3), block(4, 5)];
        let rows = WrapMap::unwrapped(8, &[], &[]);
        let at = |top: usize| lines(&fixed_lines(&blocks, &rows, top));
        // At the top nothing is scrolled away.
        assert!(at(0).is_empty());
        // Line 0 is gone and fixed. Line 1 would be behind it: it is fixed under it, since
        // the row under that, line 2, is inside its block.
        assert_eq!(at(1), [0, 1]);
        assert_eq!(at(2), [0, 1]);
        // Under the first is line 4, which begins a block of its own.
        assert_eq!(at(3), [0]);
        assert_eq!(at(4), [0, 4]);
        // Past the end of the outer block nothing is left.
        assert_eq!(at(6), [0]);
        assert!(at(7).is_empty());

        // The last row of a block under its line: it is on its way out.
        let leaving = |top: usize| -> Vec<bool> {
            fixed_lines(&blocks, &rows, top)
                .iter()
                .map(|it| it.leaving)
                .collect()
        };
        assert_eq!(leaving(2), [false, true]);
        assert_eq!(leaving(4), [false, true]);
        assert_eq!(leaving(6), [true]);
    }

    #[test]
    fn no_more_than_five_are_fixed_and_hidden_lines_are_not_counted() {
        let blocks: Vec<Block> = (0..8).map(|first| block(first, 30)).collect();
        let rows = WrapMap::unwrapped(40, &[], &[]);
        assert_eq!(lines(&fixed_lines(&blocks, &rows, 20)), [0, 1, 2, 3, 4]);

        // Lines 2 to 9 are folded away: rows 0 and 1 are lines 0 and 1, row 2 is line 10.
        let blocks = [block(0, 30), block(1, 9), block(12, 20)];
        let hidden: Vec<std::ops::Range<usize>> = std::iter::once(2..10).collect();
        let rows = WrapMap::unwrapped(40, &hidden, &[]);
        assert_eq!(lines(&fixed_lines(&blocks, &rows, 2)), [0]);
        // Row 5 is line 13, under the first is line 14: inside the block of 12.
        assert_eq!(lines(&fixed_lines(&blocks, &rows, 5)), [0, 12]);
    }

    use gpui::{Modifiers, ScrollDelta, ScrollWheelEvent, TestAppContext, TouchPhase, point};

    use crate::editor::tests::open_editor;
    use crate::settings::LINE_HEIGHT;

    #[gpui::test]
    fn the_editor_fixes_the_lines_of_the_blocks_it_is_scrolled_into(cx: &mut TestAppContext) {
        // A block of 60 lines with one of 20 inside it, told by their indentation.
        let mut text = String::from("outer {\n\tinner {\n");
        text.push_str(&"\t\tdeep\n".repeat(20));
        text.push_str("\t}\n");
        text.push_str(&"\tflat\n".repeat(40));
        text.push_str("}\n");
        text.push_str(&"after\n".repeat(60));
        let (editor, cx) = open_editor(&text, cx);
        let scroll_to = |row: f32, cx: &mut gpui::VisualTestContext| {
            let now = editor.read_with(cx, |editor, _| editor.scroll.y);
            cx.simulate_event(ScrollWheelEvent {
                position: point(px(200.0), px(200.0)),
                delta: ScrollDelta::Pixels(point(px(0.0), px(now) - LINE_HEIGHT * row)),
                modifiers: Modifiers::default(),
                touch_phase: TouchPhase::Moved,
            });
            cx.run_until_parked();
        };
        let fixed = |cx: &mut gpui::VisualTestContext| {
            cx.run_until_parked();
            editor.read_with(cx, |editor, _| lines(&editor.drawn_sticky.borrow()))
        };
        assert!(fixed(cx).is_empty());
        scroll_to(5.0, cx);
        assert_eq!(fixed(cx), [0, 1]);
        scroll_to(30.0, cx);
        assert_eq!(fixed(cx), [0]);
        scroll_to(80.0, cx);
        assert!(fixed(cx).is_empty());

        // A click on one goes to its line, which is then in sight.
        scroll_to(10.0, cx);
        let inner = cx.debug_bounds("sticky-1").expect("the line is drawn");
        assert_eq!(inner.origin.y, LINE_HEIGHT);
        cx.simulate_click(inner.center(), Modifiers::default());
        cx.run_until_parked();
        let (head, lines) = editor.read_with(cx, |editor, _| {
            (editor.selection().head(), editor.visible_lines())
        });
        assert_eq!(head, "outer {\n".len());
        assert!(lines.contains(&1), "{lines:?}");

        // Turned off for this editor, and on again.
        scroll_to(5.0, cx);
        assert_eq!(fixed(cx), [0, 1]);
        cx.dispatch_action(crate::ToggleStickyScroll);
        assert!(fixed(cx).is_empty());
        cx.dispatch_action(crate::ToggleStickyScroll);
        assert_eq!(fixed(cx), [0, 1]);
    }

    #[gpui::test]
    fn a_cursor_that_goes_up_is_not_left_behind_the_fixed_lines(cx: &mut TestAppContext) {
        // A block of 60 lines with one of 20 inside it.
        let mut text = String::from("outer {\n\tinner {\n");
        text.push_str(&"\t\tdeep\n".repeat(20));
        text.push_str("\t}\n");
        text.push_str(&"\tflat\n".repeat(40));
        text.push_str("}\n");
        text.push_str(&"after\n".repeat(200));
        let (editor, cx) = open_editor(&text, cx);
        crate::editor::tests::click_in_the_editor(cx);
        // From far below, up into the outer block and then into the inner one.
        let line = |line: usize| {
            text.lines()
                .take(line)
                .map(|line| line.len() + 1)
                .sum::<usize>()
        };
        editor.update(cx, |editor, cx| {
            editor.jump_to(xm_text::Selection::cursor(line(150)), cx)
        });
        cx.run_until_parked();
        let mut most = 0;
        for _ in 0..148 {
            cx.simulate_keystrokes("up");
            cx.run_until_parked();
            let (cursor, top, fixed) = editor.read_with(cx, |editor, _| {
                let cursor = editor.line_of(editor.selection().head());
                let top = (editor.scroll.y / f32::from(LINE_HEIGHT)).ceil() as usize;
                (cursor, top, editor.drawn_sticky.borrow().len())
            });
            assert!(
                cursor >= top + fixed,
                "line {cursor} with {fixed} fixed from {top}"
            );
            most = most.max(fixed);
        }
        // It went under both of them on its way.
        assert_eq!(most, 2);
    }
}
