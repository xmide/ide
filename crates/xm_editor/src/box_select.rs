//! Selecting a rectangle of the text, as one selection on each of its lines: by dragging
//! with shift and alt from the cursor to the opposite corner, or with the keys.
//!
//! What it selects are selections like any others, so typing, copying and pasting need
//! nothing of their own. The rectangle is one on the screen: its sides are cells across, not
//! characters into the line, so it is straight over tabs and wide characters too.

use gpui::{App, Context, Pixels, Window};
use xm_text::{Movement, Selection, Selections};

use crate::editor::Editor;

/// A corner of the rectangle. The column is in cells and can be past the end of the line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Corner {
    line: usize,
    column: usize,
}

/// The rectangle last selected. It is kept because the selections do not tell it: a corner
/// can be past the end of its line, or on a line that has nothing of the rectangle.
pub(crate) struct SelectedBox {
    /// Where it was started, and the corner that moves.
    anchor: Corner,
    head: Corner,
    /// What it selected, and in which version of the text: with anything else selected
    /// since, or the text changed, it is over.
    selections: Selections,
    version: u64,
}

impl Editor {
    /// The rectangle that is selected, if what is selected is still one.
    fn current_box(&self) -> Option<&SelectedBox> {
        self.selected_box
            .as_ref()
            .filter(|it| it.version == self.document_version && it.selections == self.selections)
    }

    /// The corners of the rectangle that is selected. If what is selected is no rectangle,
    /// those of one from the start to the head of the primary selection.
    fn box_corners(&self, window: &Window, cx: &App) -> (Corner, Corner) {
        if let Some(selected) = self.current_box() {
            return (selected.anchor, selected.head);
        }
        let corner = |offset| {
            let offset = self.buffer.clip_offset(offset);
            let point = self.buffer.offset_to_point(offset).unwrap_or_default();
            let text = self.buffer.line_text(point.line).unwrap_or_default();
            let measure = self.measure_line(point.line, &text, self.char_width, window, cx);
            Corner {
                line: point.line,
                column: self.cells(measure.x(point.column)).round() as usize,
            }
        };
        let primary = self.selection();
        (corner(primary.anchor()), corner(primary.head()))
    }

    /// How many cells fit in `width`.
    fn cells(&self, width: Pixels) -> f32 {
        f32::from(width) / f32::from(self.char_width).max(1.0)
    }

    /// How many cells wide `line` is drawn.
    fn line_cells(&self, line: usize, window: &Window, cx: &App) -> f32 {
        let text = self.buffer.line_text(line).unwrap_or_default();
        let measure = self.measure_line(line, &text, self.char_width, window, cx);
        self.cells(measure.width())
    }

    /// Selects what each line has between two corners. A line with nothing there gets no
    /// selection, unless no line has anything: then there is a cursor on every line that is
    /// long enough. The primary is the one nearest to `head`.
    fn select_box(
        &mut self,
        anchor: Corner,
        head: Corner,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        // Its lines are measured without a suggestion.
        self.clear_suggestion(cx);
        let left = anchor.column.min(head.column) as f32;
        let mut pieces = Vec::new();
        for line in anchor.line.min(head.line)..=anchor.line.max(head.line) {
            // Half a cell of margin: the width of a wide character is not a number of cells.
            if self.line_cells(line, window, cx) + 0.5 <= left {
                continue;
            }
            let at = |column: usize| {
                let x = column as f32 * f32::from(self.char_width);
                self.offset_on_line(line, x, true, window, cx)
            };
            pieces.push(Selection::new(at(anchor.column), at(head.column)));
        }
        if pieces.iter().any(|piece| !piece.is_empty()) {
            pieces.retain(|piece| !piece.is_empty());
        }
        let primary = match head.line < anchor.line {
            true => 0,
            false => pieces.len(),
        };
        let Some(selections) = Selections::from_all(pieces, primary) else {
            return;
        };
        self.set_selections(selections, cx);
        self.selected_box = Some(SelectedBox {
            anchor,
            head,
            selections: self.selections.clone(),
            version: self.document_version,
        });
    }

    /// Selects the rectangle from where the selection was started to a point of the window.
    pub(crate) fn select_box_to(
        &mut self,
        position: gpui::Point<Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let (anchor, _) = self.box_corners(window, cx);
        let (line, x) = self.place_at(position);
        // A suggestion ends when something is selected: the place is that without it.
        let row = self.row_at(position).0;
        let shift = self.shift_at(position, window, cx);
        let shift = shift.filter(|_| line == self.line_of(self.selection().head()));
        let (row, aside) = shift.map_or((row, gpui::px(0.0)), |it| (it.to_row, it.sideways));
        // Before the start of the line is its start: a negative number becomes 0.
        let column = self.cells(gpui::px(x) - aside).round() as usize;
        // The rectangle is of lines and their columns: on a row that is not its line's
        // first, the column goes on from those of the rows before it.
        let column = column + self.cells_before_row(row);
        let head = Corner { line, column };
        // The mouse moves many times inside one cell.
        if self.current_box().is_none_or(|it| it.head != head) {
            self.select_box(anchor, head, window, cx);
        }
    }

    /// Moves a corner of the rectangle by a line or a cell, as far as its lines go.
    pub(crate) fn extend_box(
        &mut self,
        movement: Movement,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.clear_suggestion(cx);
        let (anchor, mut head) = self.box_corners(window, cx);
        match movement {
            Movement::Up => head.line = head.line.saturating_sub(1),
            Movement::Down => head.line = (head.line + 1).min(self.buffer.line_count() - 1),
            _ => {
                let lines = anchor.line.min(head.line)..=anchor.line.max(head.line);
                let widths = lines.map(|line| self.line_cells(line, window, cx));
                // The mouse can have left it past the longest line, where there is nothing.
                // A little less than the width, which is not exact, before rounding it up.
                let widest = (widths.fold(0.0, f32::max) - 0.01).ceil() as usize;
                let column = head.column.min(widest);
                head.column = match movement {
                    Movement::Left => column.saturating_sub(1),
                    _ => (column + 1).min(widest),
                };
            }
        }
        self.select_box(anchor, head, window, cx);
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Entity, Modifiers, MouseButton, TestAppContext, VisualTestContext};

    use super::*;
    use crate::editor::tests::{at, click_in_the_editor, open_editor};
    use crate::indent::tests::{select, state};

    fn after(keys: &str, editor: &Entity<Editor>, cx: &mut VisualTestContext) -> String {
        cx.simulate_keystrokes(keys);
        state(editor, cx)
    }

    fn shift_alt() -> Modifiers {
        Modifiers {
            shift: true,
            alt: true,
            ..Modifiers::default()
        }
    }

    #[gpui::test]
    fn dragging_with_shift_and_alt_selects_a_rectangle(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("abcdef\nab\nabcd\n\nabcdef", cx);
        select(&editor, &[(1, 1)], cx);
        let left = MouseButton::Left;
        let drag = |line, cells, cx: &mut VisualTestContext| {
            let to = at(line, cells, &editor, cx);
            cx.simulate_mouse_move(to, left, shift_alt());
            state(&editor, cx)
        };
        // From the cursor, wherever the button went down.
        let start = at(0, 3.1, &editor, cx);
        cx.simulate_mouse_down(start, left, shift_alt());
        assert_eq!(drag(0, 3.1, cx), "a[bc>def\nab\nabcd\n\nabcdef");
        // Each line has what it has of it, and the empty one nothing.
        let all = "a[bc>def\na[b>\na[bc>d\n\na[bc>def";
        assert_eq!(drag(4, 3.1, cx), all);
        let primary = |editor: &Editor, _: &App| editor.selections.primary_index();
        assert_eq!(editor.read_with(cx, primary), 3);
        // Past the end of the lines, and back to the left of where it began.
        assert_eq!(drag(2, 30.0, cx), "a[bcdef>\na[b>\na[bcd>\n\nabcdef");
        assert_eq!(drag(2, -9.0, cx), ">a[bcdef\n>a[b\n>a[bcd\n\nabcdef");
        // With no width, a cursor on each line that is long enough.
        assert_eq!(drag(4, 1.0, cx), "a|bcdef\na|b\na|bcd\n\na|bcdef");

        // Released, the mouse selects no more; another press goes on from the same corner.
        let end = at(4, 1.0, &editor, cx);
        cx.simulate_mouse_up(end, left, shift_alt());
        let inside = at(1, 2.0, &editor, cx);
        cx.simulate_mouse_move(inside, None, shift_alt());
        assert_eq!(state(&editor, cx), "a|bcdef\na|b\na|bcd\n\na|bcdef");
        cx.simulate_mouse_down(inside, left, shift_alt());
        assert_eq!(state(&editor, cx), "a[b>cdef\na[b>\nabcd\n\nabcdef");
        cx.simulate_mouse_up(inside, left, shift_alt());
        // A plain drag is a plain selection again.
        let from = at(0, 2.0, &editor, cx);
        cx.simulate_mouse_down(from, left, Modifiers::default());
        cx.simulate_mouse_move(inside, left, Modifiers::default());
        assert_eq!(state(&editor, cx), "ab[cdef\nab>\nabcd\n\nabcdef");
    }

    #[gpui::test]
    fn the_keys_extend_the_rectangle(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("abcd\n\nabcdef\nab", cx);
        click_in_the_editor(cx);
        select(&editor, &[(2, 2)], cx);
        let keys = "cmd-alt-shift-right cmd-alt-shift-right";
        assert_eq!(after(keys, &editor, cx), "ab[cd>\n\nabcdef\nab");
        // No further than the longest of its lines.
        let (right, down) = ("cmd-alt-shift-right", "cmd-alt-shift-down");
        assert_eq!(after(right, &editor, cx), "ab[cd>\n\nabcdef\nab");
        // Through the empty line, keeping its width.
        assert_eq!(after(down, &editor, cx), "ab[cd>\n\nabcdef\nab");
        assert_eq!(after(down, &editor, cx), "ab[cd>\n\nab[cd>ef\nab");
        assert_eq!(after(right, &editor, cx), "ab[cd>\n\nab[cde>f\nab");
        // The last line ends where the rectangle begins, and there are no more.
        let keys = "cmd-alt-shift-down cmd-alt-shift-down";
        assert_eq!(after(keys, &editor, cx), "ab[cd>\n\nab[cde>f\nab");
        // Back to no width and past it, to the other side.
        let left = "cmd-alt-shift-left";
        let keys = [left; 3].join(" ");
        assert_eq!(after(&keys, &editor, cx), "ab|cd\n\nab|cdef\nab|");
        assert_eq!(after(left, &editor, cx), "a>b[cd\n\na>b[cdef\na>b[");
        let up = "cmd-alt-shift-up cmd-alt-shift-up cmd-alt-shift-up cmd-alt-shift-up";
        assert_eq!(after(up, &editor, cx), "a>b[cd\n\nabcdef\nab");

        // After anything else, a new one from the primary selection; escape leaves it.
        select(&editor, &[(0, 1), (6, 7)], cx);
        assert_eq!(after(down, &editor, cx), "abcd\n\n[a>bcdef\n[a>b");
        assert_eq!(after("escape", &editor, cx), "abcd\n\nabcdef\n[a>b");
    }

    #[gpui::test]
    fn the_rectangle_is_straight_over_tabs_and_wide_characters(cx: &mut TestAppContext) {
        // The tab is cells 0..4. In the tests the flag is cells 0..4 too.
        let (editor, cx) = open_editor("abcdefg\n\txyz\n🇪🇸xyz\n", cx);
        click_in_the_editor(cx);
        select(&editor, &[(4, 6)], cx);
        let keys = "cmd-alt-shift-down cmd-alt-shift-down";
        let straight = "abcd[ef>g\n\t[xy>z\n🇪🇸[xy>z\n";
        assert_eq!(after(keys, &editor, cx), straight);
        // From a line with a tab, up to one without.
        select(&editor, &[(9, 10)], cx);
        let up = "abcd[e>fg\n\t[x>yz\n🇪🇸xyz\n";
        assert_eq!(after("cmd-alt-shift-up", &editor, cx), up);
    }

    #[gpui::test]
    fn typing_copying_and_pasting_work_on_the_rectangle(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("one 1;\ntwo\nsix 6;\n", cx);
        click_in_the_editor(cx);
        let clipboard =
            |cx: &mut VisualTestContext| cx.read_from_clipboard().and_then(|item| item.text());
        // The numbers, with the short line between them.
        select(&editor, &[(4, 5)], cx);
        let down = "cmd-alt-shift-down cmd-alt-shift-down";
        let numbers = "one [1>;\ntwo\nsix [6>;\n";
        assert_eq!(after(down, &editor, cx), numbers);
        cx.simulate_keystrokes("cmd-c");
        assert_eq!(clipboard(cx).as_deref(), Some("1\n6"));

        // Typed on every line, in one undo step, which gives the rectangle back.
        cx.simulate_input("42");
        assert_eq!(state(&editor, cx), "one 42|;\ntwo\nsix 42|;\n");
        assert_eq!(after("cmd-z", &editor, cx), numbers);

        // Each line gets its own back, in another column.
        let cut = after("cmd-x", &editor, cx);
        assert_eq!(cut, "one |;\ntwo\nsix |;\n");
        select(&editor, &[(0, 0)], cx);
        cx.simulate_keystrokes("cmd-alt-shift-right cmd-alt-shift-right cmd-alt-shift-right");
        assert_eq!(after(down, &editor, cx), "[one> ;\n[two>\n[six> ;\n");
        // Three lines and two numbers: they do not match, so all of it goes at each.
        select(&editor, &[(0, 3), (10, 13)], cx);
        assert_eq!(after("cmd-v", &editor, cx), "1| ;\ntwo\n6| ;\n");
    }

    #[gpui::test]
    fn a_line_that_ends_where_the_rectangle_begins_is_not_copied(cx: &mut TestAppContext) {
        // A cursor there would copy its whole line.
        let (editor, cx) = open_editor("ab12\nab\nab34", cx);
        click_in_the_editor(cx);
        select(&editor, &[(2, 4)], cx);
        cx.simulate_keystrokes("cmd-alt-shift-down cmd-alt-shift-down cmd-c");
        let text = cx.read_from_clipboard().and_then(|item| item.text());
        assert_eq!(text.as_deref(), Some("12\n34"));
    }
}
