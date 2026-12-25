//! How the lines of a document are not as in another version of it, such as the last one that
//! was committed: a strip beside the numbers of the lines that were added or changed, and a
//! small mark where lines were removed.
//!
//! Some feature says which they are ([`Document::set_line_changes`]), and again when it has
//! compared a changed text; until then they follow the edits. They are drawn at the start of
//! the column where the chevrons that fold are, so nothing moves when they come or go.

use std::ops::Range;

use gpui::{Context, Div, Hsla, MouseButton, MouseDownEvent, Pixels, div, prelude::*, px};
use xm_text::Buffer;
use xm_theme::ThemeColors;

use crate::document::{Change, Document, DocumentEvent};
use crate::editor::{Editor, EditorEvent};
use crate::folding::FOLD_COLUMN;
use crate::markers::{arrow, line_after};

/// How wide the strip is.
const STRIP: Pixels = px(3.0);
/// How big the mark of removed lines is.
const REMOVED: Pixels = px(7.0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineChange {
    Added,
    Changed,
    /// The lines are not there: those of the other version were between the one before
    /// `lines.start` and that one, which is how many lines there are if they were the last.
    Removed,
}

/// Lines that are not as in the other version: none, where they were removed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangedLines {
    pub lines: Range<usize>,
    pub change: LineChange,
}

impl Document {
    /// Those it was given last, where they are now.
    pub fn line_changes(&self) -> &[ChangedLines] {
        &self.line_changes
    }

    /// How its lines are not as in another version, in order; none takes the marks away.
    pub fn set_line_changes(&mut self, changes: Vec<ChangedLines>, cx: &mut Context<Self>) {
        if self.line_changes != changes {
            self.line_changes = changes;
            cx.emit(DocumentEvent::MarkersChanged);
        }
    }
}

/// Where a line starts when `changes`, made one after another, turned the text `old` into
/// `new`; the end of the text for one after the last. As [`line_after`], for many lines.
pub(crate) fn lines_after(
    old: &Buffer,
    changes: &[Change],
    new: &Buffer,
) -> impl Fn(usize) -> usize {
    // What is before all the changes, and how much is after them all: nearly every line is in
    // one or the other, and there can be thousands to move with each key.
    let (mut before, mut after, mut len) = (old.len(), old.len(), old.len());
    for change in changes {
        before = before.min(change.range.start);
        after = after.min(len - change.range.end);
        len = len - change.range.len() + change.new_len;
    }
    // The first line that starts at an offset or after it.
    let first_from = |offset: usize| {
        let at = old.offset_to_point(old.clip_offset(offset));
        at.map_or(0, |at| at.line + usize::from(at.column > 0))
    };
    let (before, after) = (first_from(before), first_from(old.len() - after));
    move |line: usize| match line {
        _ if line >= old.line_count() => new.line_count(),
        _ if line < before => line,
        _ if line >= after => line + new.line_count() - old.line_count(),
        _ => line_after(line, old, changes, new),
    }
}

/// Moves `lines` to where they went when `changes`, made one after another, turned the text
/// `old` into `new`.
pub(crate) fn follow(lines: &mut [ChangedLines], old: &Buffer, changes: &[Change], new: &Buffer) {
    let moved = lines_after(old, changes, new);
    for it in lines {
        let start = moved(it.lines.start);
        // By the last of them: a line put after it is not one of them yet.
        let end = match it.lines.is_empty() {
            true => start,
            false => moved(it.lines.end - 1) + 1,
        };
        it.lines = start..end.max(start);
    }
}

fn color(change: LineChange, colors: &ThemeColors) -> Hsla {
    match change {
        LineChange::Added => colors.added_lines,
        LineChange::Changed => colors.changed_lines,
        LineChange::Removed => colors.removed_lines,
    }
}

/// How much wider than its strip what can be clicked is: it goes over the end of the numbers.
const AROUND: Pixels = px(5.0);

impl Editor {
    /// The marks for `rows`, the rows that are drawn, each `height` high: the line it is of
    /// and whether it is the first and the last row of its text. `None` for one that is not of
    /// any. To be put in what the rows are in, whose right side is that of the gutter.
    pub(crate) fn render_line_changes(
        &self,
        rows: &[Option<(usize, bool, bool)>],
        height: Pixels,
        line_count: usize,
        cx: &mut Context<Self>,
    ) -> Vec<Div> {
        let colors = xm_theme::colors(cx);
        // Those in view: there may be thousands.
        let lines = rows.iter().flatten().map(|row| row.0);
        let (Some(first), Some(last)) = (lines.clone().min(), lines.max()) else {
            return Vec::new();
        };
        let changes = &self.document().read(cx).line_changes;
        let start = changes.partition_point(|it| it.lines.end < first);
        let end = changes.partition_point(|it| it.lines.start <= last + 1);
        let changes = changes[start..end.max(start)].to_vec();
        let place = |index: usize, top: Pixels, height: Pixels, cx: &mut Context<Self>| {
            let clicked = cx.listener(move |_, _: &MouseDownEvent, _, cx| {
                cx.emit(EditorEvent::LineChangeClicked(index));
                // What is behind would take the cursor there.
                cx.stop_propagation();
            });
            let place = div().absolute().top(top).h(height).cursor_pointer();
            place.on_mouse_down(MouseButton::Left, clicked)
        };
        let mut marks = Vec::new();
        for (at, row) in rows.iter().enumerate() {
            let Some((line, first, last)) = *row else {
                continue;
            };
            let top = height * at as f32;
            // The one it is in, if it is in one, and what was removed before it.
            let near = changes.partition_point(|it| it.lines.end < line);
            let of_row = changes.iter().enumerate().skip(near);
            let of_row = of_row.take_while(|(_, it)| it.lines.start <= line + 1);
            for (index, it) in of_row {
                let index = start + index;
                let color = color(it.change, &colors);
                if it.lines.contains(&line) {
                    let strip = place(index, top, height, cx).right(FOLD_COLUMN - STRIP);
                    let strip = strip.w(STRIP + AROUND).flex().justify_end();
                    let seen = div().debug_selector(|| format!("line-change-{line}"));
                    marks.push(strip.child(seen.h_full().w(STRIP).bg(color)));
                }
                let is_removed = it.lines.is_empty();
                let above = is_removed && first && it.lines.start == line;
                let below = is_removed && last && line + 1 == line_count && it.lines.start > line;
                if above || below {
                    let middle = if above { top } else { top + height };
                    let start = it.lines.start;
                    // All of it is seen above the first line too.
                    let top = (middle - REMOVED / 2.0).max(px(0.0));
                    let mark = place(index, top, REMOVED, cx).right(FOLD_COLUMN - REMOVED);
                    let mark = mark.debug_selector(|| format!("removed-lines-{start}"));
                    marks.push(mark.child(arrow(REMOVED, color, false, None)));
                }
            }
        }
        marks
    }
}

#[cfg(test)]
mod tests {
    use gpui::{TestAppContext, VisualTestContext};

    use super::*;
    use crate::Comparison;
    use crate::editor::tests::open_editor;

    fn lines(lines: Range<usize>, change: LineChange) -> ChangedLines {
        ChangedLines { lines, change }
    }

    #[test]
    fn the_lines_that_changed_go_with_the_text() {
        use LineChange::{Added, Changed, Removed};
        let old = Buffer::from("a\nb\nc\nd\ne");
        let before = [
            lines(0..0, Removed),
            lines(1..3, Changed),
            lines(4..5, Added),
            lines(5..5, Removed),
        ];
        let after = |range: Range<usize>, text: &str| {
            let mut whole = old.text();
            whole.replace_range(range.clone(), text);
            let new = Buffer::from(whole.as_str());
            let change = Change {
                range,
                new_len: text.len(),
            };
            let mut moved = before.to_vec();
            follow(&mut moved, &old, &[change], &new);
            moved.into_iter().map(|it| it.lines).collect::<Vec<_>>()
        };
        // Inside a line; a line before all; before the first and after the last of some.
        assert_eq!(after(3..3, "x"), [0..0, 1..3, 4..5, 5..5]);
        assert_eq!(after(0..0, "x\n"), [1..1, 2..4, 5..6, 6..6]);
        assert_eq!(after(2..2, "x\n"), [0..0, 2..4, 5..6, 6..6]);
        assert_eq!(after(6..6, "x\n"), [0..0, 1..3, 5..6, 6..6]);
        // Between them, and at the end of the text.
        assert_eq!(after(4..4, "x\n"), [0..0, 1..4, 5..6, 6..6]);
        assert_eq!(after(9..9, "\nx"), [0..0, 1..3, 4..5, 6..6]);
        // Taken out, all the text too.
        assert_eq!(after(2..6, ""), [0..0, 1..2, 2..3, 3..3]);
        assert_eq!(after(0..9, ""), [0..0, 0..1, 0..1, 1..1]);
        // As one by one, whatever the changes are.
        let old = Buffer::from("a\n\nbc\nd\n\n\ne f\ng\n");
        for (first, second) in [(0..1, 3..3), (4..9, 1..2), (2..3, 2..6), (12..12, 0..0)] {
            for text in ["", "x", "\n", "x\ny\n"] {
                let mut whole = old.text();
                let changes = [first.clone(), second.clone()].map(|range| {
                    whole.replace_range(range.clone(), text);
                    let new_len = text.len();
                    Change { range, new_len }
                });
                let new = Buffer::from(whole.as_str());
                let mut all: Vec<_> = (0..old.line_count())
                    .map(|line| lines(line..line, Removed))
                    .collect();
                follow(&mut all, &old, &changes, &new);
                let one_by_one = |line| line_after(line, &old, &changes, &new);
                let expected: Vec<_> = (0..old.line_count()).map(one_by_one).collect();
                let moved: Vec<_> = all.iter().map(|it| it.lines.start).collect();
                assert_eq!(moved, expected, "{first:?} {second:?} {text:?}");
            }
        }
    }

    #[gpui::test]
    fn the_lines_that_changed_are_marked_beside_their_numbers(cx: &mut TestAppContext) {
        use LineChange::{Added, Changed, Removed};
        let (editor, cx) = open_editor("a\nb\nc\nd", cx);
        let row = editor.read_with(cx, |editor, _| editor.options.line_height);
        let gutter = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            let of = |editor: &crate::Editor| (editor.text_origin, editor.gutter_width);
            editor.read_with(cx, |editor, _| of(editor))
        };
        let (origin, width) = gutter(cx);
        let document = editor.read_with(cx, |editor, _| editor.document().clone());
        let set = |changes: Vec<ChangedLines>, cx: &mut VisualTestContext| {
            document.update(cx, |it, cx| it.set_line_changes(changes, cx));
        };
        set(
            vec![
                lines(0..2, Changed),
                lines(2..2, Removed),
                lines(3..4, Added),
                lines(4..4, Removed),
            ],
            cx,
        );
        // Nothing moves for them, and they are in the rows of their lines.
        assert_eq!(gutter(cx), (origin, width));
        for line in [0, 1, 3] {
            let name: &'static str = format!("line-change-{line}").leak();
            let strip = cx.debug_bounds(name).unwrap();
            assert_eq!(strip.top(), origin.y + row * line as f32);
            assert_eq!(strip.size, gpui::size(STRIP, row));
            assert_eq!(strip.left(), origin.x - FOLD_COLUMN);
        }
        assert!(cx.debug_bounds("line-change-2").is_none());
        let removed = |name: &'static str, cx: &mut VisualTestContext| {
            let mark = cx.debug_bounds(name).unwrap();
            assert_eq!(mark.left(), origin.x - FOLD_COLUMN);
            f32::from(mark.center().y - origin.y) / f32::from(row)
        };
        assert_eq!(removed("removed-lines-2", cx), 2.0);
        assert_eq!(removed("removed-lines-4", cx), 4.0);

        // With the text, before anybody says it again.
        document.update(cx, |it, cx| it.replace(&[(0..0, "new\n")], cx));
        cx.run_until_parked();
        assert!(cx.debug_bounds("line-change-0").is_none());
        assert!(cx.debug_bounds("line-change-4").is_some());
        assert_eq!(removed("removed-lines-3", cx), 3.0);
        // An editor that is part of a comparison says it another way.
        editor.update(cx, |editor, cx| {
            editor.set_comparison(Some(Comparison::default()), cx)
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("line-change-4").is_none());
        editor.update(cx, |editor, cx| editor.set_comparison(None, cx));
        set(Vec::new(), cx);
        cx.run_until_parked();
        assert!(cx.debug_bounds("line-change-4").is_none());
    }
}
