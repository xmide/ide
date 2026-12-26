//! Moving the cursor by rows: up and down a row, to the ends of a row, and by pages.
//!
//! While lines are wrapped (`wrap.rs`), up, down, home and end go by what is seen: the row
//! above and below, the start and the end of the row, and at an end already, that end of
//! the line. A page is always a number of rows, wrapped or not. Going up and down keeps the
//! cell the cursor started from, across rows too short to have it, as lines do.
//!
//! The end of a row that is not its line's last is where the next row begins, so the last
//! place a cursor can be in such a row is before its last character: usually the space the
//! line was broken after.

use std::ops::Range;

use gpui::Context;
use xm_text::{Buffer, Movement, Point, Selection, Selections};

use crate::Editor;
use crate::wrap::{cells_between, column_at_cells, columns_of_row, row_of_column};

/// A movement that goes by rows.
#[derive(Clone, Copy)]
pub(crate) enum RowMove {
    /// So many rows down, or up if negative.
    Rows(isize),
    Start,
    End,
}

/// The cell each cursor keeps while it goes up and down: those of the selections they
/// were left with, which any other change of the selections forgets.
#[derive(Default)]
pub(crate) struct RowGoals(Option<(Selections, Vec<usize>)>);

/// A line as its rows need it: where it begins in the text, what it says, where it breaks.
struct LineRows {
    start: usize,
    text: String,
    breaks: Vec<usize>,
}

impl LineRows {
    /// The places of the text a cursor can be at in a row of the line: its first and its
    /// last.
    fn places(&self, buffer: &Buffer, row: usize) -> Range<usize> {
        let columns = columns_of_row(&self.breaks, self.text.len(), row);
        let (start, end) = (self.start + columns.start, self.start + columns.end);
        match row >= self.breaks.len() {
            true => start..end,
            false => start..buffer.prev_offset(end).max(start),
        }
    }
}

impl Editor {
    /// How `movement` goes by rows, if it does: only while lines are wrapped.
    pub(crate) fn by_rows(&self, movement: Movement) -> Option<RowMove> {
        // Folded, a line is not always above the next: rows are.
        let wrapped = self.wrap_width.is_some();
        match movement {
            Movement::Up if wrapped || !self.folds.is_empty() => Some(RowMove::Rows(-1)),
            Movement::Down if wrapped || !self.folds.is_empty() => Some(RowMove::Rows(1)),
            Movement::LineStart if wrapped => Some(RowMove::Start),
            Movement::LineEnd if wrapped => Some(RowMove::End),
            _ => None,
        }
    }

    /// Moves every cursor by rows, selecting what it passes over with `extend`.
    pub(crate) fn move_rows(&mut self, movement: RowMove, extend: bool, cx: &mut Context<Self>) {
        // The rows below the cursor have what they have without a suggestion, which ends.
        let down = matches!(movement, RowMove::Rows(1..));
        if down
            && self
                .rest_of(self.line_of(self.selection().head()))
                .is_some()
        {
            self.clear_suggestion(cx);
        }
        self.refresh_rows();
        let kept = self.row_goals.0.take();
        let kept = kept.filter(|(of, _)| *of == self.selections);
        let mut goals = Vec::new();
        let moved = self.selections.iter().enumerate().map(|(at, selection)| {
            let head = match movement {
                RowMove::Rows(rows) => {
                    let goal = kept.as_ref().and_then(|(_, goals)| goals.get(at).copied());
                    let (head, goal) = self.head_after_rows(selection.head(), rows, goal);
                    goals.push(goal);
                    head
                }
                RowMove::Start => self.row_edge(selection.head(), false),
                RowMove::End => self.row_edge(selection.head(), true),
            };
            let anchor = match extend {
                true => self.buffer.clip_offset(selection.anchor()),
                false => head,
            };
            Selection::new(anchor, head)
        });
        let moved: Vec<Selection> = moved.collect();
        let primary = self.selections.primary_index();
        let Some(selections) = Selections::from_all(moved, primary) else {
            return;
        };
        self.set_selection(selections, cx);
        // Cursors that met are one now: each starts again from where it is.
        if goals.len() == self.selections.len() {
            self.row_goals.0 = Some((self.selections.clone(), goals));
        }
    }

    /// Moves every cursor as many rows as the editor shows, less one that stays in view.
    pub(crate) fn move_page(&mut self, down: bool, extend: bool, cx: &mut Context<Self>) {
        let shown = self.text_area.height / self.options.line_height;
        let rows = (shown as isize - 1).max(1);
        let rows = if down { rows } else { -rows };
        self.move_rows(RowMove::Rows(rows), extend, cx);
    }

    /// The rows are those of the last render: makes them those of the text as it is now.
    fn refresh_rows(&mut self) {
        if self.rows_key.0 == self.document_version {
            return;
        }
        self.rows = self.make_rows(self.wrap_width);
        self.rows_key.0 = self.document_version;
    }

    /// The line the position `offset` is in, or the nearest the text has.
    pub(crate) fn line_of(&self, offset: usize) -> usize {
        let point = self.buffer.offset_to_point(self.buffer.clip_offset(offset));
        point.map_or(0, |point| point.line)
    }

    fn line_rows(&self, line: usize) -> LineRows {
        let text = self.buffer.line_text(line).unwrap_or_default();
        LineRows {
            start: self
                .buffer
                .point_to_offset(Point::new(line, 0))
                .unwrap_or(0),
            breaks: self.breaks_of(line, &text),
            text,
        }
    }

    /// Where a cursor at `head` is `rows` rows below, or above: at the cell `goal`, or the
    /// one it is at now, which is given back to be kept. Past the first row is the start of
    /// the text, past the last its end; or of what is not hidden of it.
    fn head_after_rows(&self, head: usize, rows: isize, goal: Option<usize>) -> (usize, usize) {
        let tab_size = self.options.tab_size;
        let head = self.buffer.clip_offset(head);
        let line = self.line_of(head);
        let of = self.line_rows(line);
        let row = row_of_column(&of.breaks, head - of.start);
        let from = of.places(&self.buffer, row).start - of.start;
        let goal = goal.unwrap_or_else(|| cells_between(&of.text, from, head - of.start, tab_size));
        let mut row = (self.rows.first_row(line) + row) as isize + rows;
        // A row before or after a line that is not of its text is passed over, the way it
        // went.
        while rows != 0 && row >= 0 && self.rows.is_extra(row as usize) {
            row += rows.signum();
        }
        if row < 0 {
            return (self.out_of_hidden(0, false), goal);
        }
        if row >= self.rows.row_count() as isize {
            return (self.out_of_hidden(self.buffer.len(), false), goal);
        }
        let (line, row) = self.rows.line_at(row as usize);
        let to = self.line_rows(line);
        let places = to.places(&self.buffer, row);
        let column = column_at_cells(&to.text, places.start - to.start, goal, tab_size);
        let head = (to.start + column).min(places.end);
        (self.buffer.clip_offset(head), goal)
    }

    /// How many cells of its line are in the rows before `row` of the text: none while lines
    /// are not wrapped.
    pub(crate) fn cells_before_row(&self, row: usize) -> usize {
        let (line, row) = self.rows.line_at(row);
        if row == 0 || line >= self.buffer.line_count() {
            return 0;
        }
        let of = self.line_rows(line);
        let start = columns_of_row(&of.breaks, of.text.len(), row).start;
        cells_between(&of.text, 0, start, self.options.tab_size)
    }

    /// The start of the row a cursor at `head` is in, or with `end` its last place. From
    /// there already, that end of the line.
    fn row_edge(&self, head: usize, end: bool) -> usize {
        let head = self.buffer.clip_offset(head);
        let of = self.line_rows(self.line_of(head));
        let places = of.places(&self.buffer, row_of_column(&of.breaks, head - of.start));
        match end {
            false if head == places.start => of.start,
            false => places.start,
            true if head == places.end => of.start + of.text.len(),
            true => places.end,
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Entity, Modifiers, MouseButton, MouseDownEvent, TestAppContext, VisualTestContext};
    use xm_text::Selection;

    use crate::Editor;
    use crate::editor::tests::{at, click_in_the_editor, open_editor};
    use crate::settings::LINE_HEIGHT;

    /// An editor on `text` with its lines wrapped, the cursor at `offset`, and how many
    /// bytes a row of a line of `word ` over and over is.
    fn wrapped<'a>(
        text: &str,
        offset: usize,
        cx: &'a mut TestAppContext,
    ) -> (Entity<Editor>, usize, &'a mut VisualTestContext) {
        let (editor, cx) = open_editor(text, cx);
        click_in_the_editor(cx);
        cx.simulate_keystrokes("alt-z");
        editor.update(cx, |editor, cx| {
            editor.jump_to(Selection::cursor(offset), cx)
        });
        cx.run_until_parked();
        let width = editor.read_with(cx, |editor, _| editor.wrap_width.unwrap());
        (editor, width - width % 5, cx)
    }

    /// Presses `keys` and gives the anchor and the head of the selection.
    fn after(keys: &str, editor: &Entity<Editor>, cx: &mut VisualTestContext) -> (usize, usize) {
        cx.simulate_keystrokes(keys);
        editor.read_with(cx, |editor, _| {
            (editor.selection().anchor(), editor.selection().head())
        })
    }

    #[gpui::test]
    fn up_and_down_go_by_rows_and_keep_their_cell(cx: &mut TestAppContext) {
        // A line of 1500 bytes, one of two, and the long one again.
        let long = "word ".repeat(300);
        let text = format!("{long}\nab\n{long}");
        let (editor, row, cx) = wrapped(&text, 7, cx);
        let rows = 1500usize.div_ceil(row);
        assert_eq!(after("down", &editor, cx), (row + 7, row + 7));
        assert_eq!(after("down up up", &editor, cx), (7, 7));
        // Above the first row is the start of the text.
        assert_eq!(after("up", &editor, cx), (0, 0));

        // Through a line too short for the cell, which is kept.
        let last = (rows - 1) * row + 7;
        editor.update(cx, |editor, cx| editor.jump_to(Selection::cursor(last), cx));
        assert_eq!(after("down", &editor, cx), (1503, 1503));
        assert_eq!(after("down", &editor, cx), (1511, 1511));
        assert_eq!(after("down", &editor, cx), (1511 + row, 1511 + row));
        assert_eq!(after("up up up", &editor, cx), (last, last));
        // With shift, what is passed over is selected.
        assert_eq!(after("shift-up", &editor, cx), (last, last - row));
        assert_eq!(after("shift-down shift-down", &editor, cx), (last, 1503));
        // Below the last row is the end of the text.
        editor.update(cx, |editor, cx| {
            editor.jump_to(Selection::cursor(text.len() - 2), cx)
        });
        assert_eq!(after("down", &editor, cx), (text.len(), text.len()));
    }

    #[gpui::test]
    fn home_and_end_go_to_the_ends_of_the_row_and_then_of_the_line(cx: &mut TestAppContext) {
        let long = "word ".repeat(300);
        let (editor, row, cx) = wrapped(&format!("{long}\nend"), 0, cx);
        let place = row + 7;
        let go = |cx: &mut VisualTestContext| {
            editor.update(cx, |editor, cx| {
                editor.jump_to(Selection::cursor(place), cx)
            });
        };
        go(cx);
        assert_eq!(after("home", &editor, cx), (row, row));
        assert_eq!(after("home", &editor, cx), (0, 0));
        go(cx);
        // The last place of a row is before the space the line was broken after.
        assert_eq!(after("end", &editor, cx), (2 * row - 1, 2 * row - 1));
        assert_eq!(after("end", &editor, cx), (1500, 1500));
        go(cx);
        assert_eq!(after("shift-home", &editor, cx), (place, row));
        assert_eq!(after("shift-end", &editor, cx), (place, 2 * row - 1));
        assert_eq!(after("cmd-left", &editor, cx), (row, row));
        // The last row of a line ends where the line does.
        assert_eq!(after("cmd-down end home", &editor, cx), (1501, 1501));

        // A rectangle is of lines and columns: to the fourth cell of the second row is to
        // that many columns after the first row's.
        go(cx);
        cx.simulate_keystrokes("cmd-up");
        let position = at(1, 3.0, &editor, cx);
        cx.simulate_event(MouseDownEvent {
            button: MouseButton::Left,
            position,
            modifiers: Modifiers {
                shift: true,
                alt: true,
                ..Modifiers::default()
            },
            click_count: 1,
            first_mouse: false,
        });
        assert_eq!(after("", &editor, cx), (0, row + 3));
    }

    #[gpui::test]
    fn the_page_keys_go_as_many_rows_as_are_shown(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor(&"x\n".repeat(500), cx);
        click_in_the_editor(cx);
        let shown = |cx: &mut VisualTestContext| {
            editor.read_with(cx, |editor, _| {
                (editor.text_area.height / LINE_HEIGHT) as usize
            })
        };
        let page = shown(cx) - 1;
        assert!(page > 3);
        assert_eq!(after("pagedown", &editor, cx), (2 * page, 2 * page));
        assert_eq!(after("pagedown pageup pageup", &editor, cx), (0, 0));
        assert_eq!(after("shift-pagedown", &editor, cx), (0, 2 * page));
        assert_eq!(after("right shift-pageup", &editor, cx), (2 * page, 0));

        // Wrapped, a page is of rows: here all of the same line.
        let long = "word ".repeat(9000);
        let (editor, row, cx) = wrapped(&long, 7, cx);
        let page = shown(cx) - 1;
        assert_eq!(
            after("pagedown", &editor, cx),
            (page * row + 7, page * row + 7)
        );
        assert_eq!(after("down pageup", &editor, cx), (row + 7, row + 7));
    }
}
