//! Where the rows of a suggestion (`suggestion.rs`) and the line it is in are drawn, and what
//! is at a point there.
//!
//! What the line has after the cursor, its *rest*, comes after the last line of a suggestion of
//! several, as it will once that is accepted: `add(|);` with `items,` and `rates` under it ends
//! in `rates);`. That row is drawn and measured as the one line the two will be, and wrapped as
//! it. All that asks where a place of the line is drawn is told so by [`Editor::row_spans`] and
//! [`Editor::row_place`], and what is at a point by [`Editor::offset_at`].

use std::ops::Range;

use gpui::{App, HighlightStyle, Pixels, Window, px};

use crate::Editor;
use crate::display::{drawn_offsets, expand_tabs};
use crate::wrap::{columns_of_row, line_breaks_with};

/// How a suggestion is drawn, as the rows were last made.
pub(crate) struct Drawn {
    /// The line of the cursor, and the byte column its main part goes before.
    pub(crate) line: usize,
    pub(crate) column: usize,
    /// What is drawn there, in the row of the line, with its tabs as spaces.
    pub(crate) inline: String,
    /// The other parts in the line, and their byte columns.
    pub(crate) others: Vec<(usize, String)>,
    /// What each of the rows under that has, those with the rest of the line left out.
    pub(crate) rows: Vec<String>,
    /// The rows after those.
    pub(crate) rest: Option<Rest>,
    /// How many rows the line has before all of them.
    pub(crate) own: usize,
    /// While lines are wrapped, the cells taken in the row the line ends in.
    pub(crate) last_row: usize,
    /// How many rows the line has without the suggestion, with that for what is after it.
    pub(crate) without: usize,
}

impl Drawn {
    /// How many rows it has under that of the cursor.
    pub(crate) fn row_count(&self) -> usize {
        self.rows.len() + self.rest.as_ref().map_or(0, |rest| rest.breaks.len() + 1)
    }
}

/// What a line has after the cursor, and what is before it in its row.
pub(crate) struct Rest {
    /// The last line of the suggestion and then the rest.
    pub(crate) text: String,
    /// The byte column of `text` the rest begins at, and that of the line.
    begins: usize,
    from: usize,
    /// The byte columns at which `text` goes on in a new row.
    pub(crate) breaks: Vec<usize>,
}

/// A drawn line, how it is styled, and the texts put in it that are not in it yet.
pub(crate) type StyledLine = (
    String,
    Vec<(Range<usize>, HighlightStyle)>,
    Vec<(usize, String, HighlightStyle)>,
);

/// How far what is at a point goes when the suggestion ends: so many rows up, and so much to the
/// left. With the row it is in then.
#[derive(Clone, Copy)]
pub(crate) struct Shift {
    pub(crate) rows: usize,
    pub(crate) sideways: Pixels,
    pub(crate) to_row: usize,
}

impl Rest {
    /// What `line` has from byte column `from` on, after `last`.
    pub(crate) fn new(last: &str, line: &str, from: usize) -> Self {
        Self {
            text: format!("{last}{}", &line[from..]),
            begins: last.len(),
            from,
            breaks: Vec::new(),
        }
    }

    /// Wraps it at `width` cells, with those of the `insets` of the line that are in it, which
    /// it gives back.
    pub(crate) fn wrap(
        &mut self,
        width: usize,
        tab_size: usize,
        insets: &[(usize, usize)],
    ) -> Vec<(usize, usize)> {
        let insets = insets.iter().filter(|(column, _)| *column >= self.from);
        let insets: Vec<_> = insets
            .map(|(column, cells)| (self.column(*column), *cells))
            .collect();
        self.breaks = line_breaks_with(&self.text, width, tab_size, &insets);
        insets
    }

    /// Where in its text byte column `of_line` is, which is not before it.
    pub(crate) fn column(&self, of_line: usize) -> usize {
        self.begins + of_line.saturating_sub(self.from)
    }

    /// Takes from the line `text`, drawn as `line`, what is after the cursor: the texts put
    /// there, but for `inline` ones of the suggestion, and how all of it is styled.
    pub(crate) fn styled(
        &self,
        text: &str,
        line: &mut StyledLine,
        inline: usize,
        suggested: HighlightStyle,
        tab_size: usize,
    ) -> StyledLine {
        // The same characters, but a tab can be of another width.
        let was = drawn_offsets(text, self.from, tab_size);
        let now = drawn_offsets(&self.text, self.begins, tab_size);
        let moved = |at: usize| now[was.partition_point(|it| *it < at).min(now.len() - 1)];
        let (_, runs, insertions) = line;
        let runs = runs.iter().filter(|(run, _)| run.end > was[0]);
        let runs = runs.map(|(run, style)| (moved(run.start)..moved(run.end), *style));
        let first = insertions.partition_point(|(at, ..)| *at < was[0]) + inline;
        let insertions = insertions.split_off(first).into_iter();
        let insertions = insertions.map(|(at, text, style)| (moved(at), text, style));
        let last = (now[0] > 0).then_some((0..now[0], suggested));
        (
            expand_tabs(&self.text, tab_size),
            last.into_iter().chain(runs).collect(),
            insertions.collect(),
        )
    }
}

impl Editor {
    fn drawn_suggestion(&self) -> Option<&Drawn> {
        self.suggestion.as_ref()?.drawn.as_ref()
    }

    /// What each row under that of the cursor has of the suggestion, but for the last ones if
    /// they have the rest of the line: [`Self::rest_of`].
    pub(crate) fn suggested_rows(&self) -> &[String] {
        self.drawn_suggestion().map_or(&[], |drawn| &drawn.rows)
    }

    /// The rest of `line`, if it is drawn at the end of the suggestion.
    pub(crate) fn rest_of(&self, line: usize) -> Option<&Rest> {
        let drawn = self.drawn_suggestion().filter(|it| it.line == line)?;
        drawn.rest.as_ref()
    }

    /// The line that has its rest there.
    pub(crate) fn line_of_rest(&self) -> Option<usize> {
        let drawn = self.drawn_suggestion()?;
        drawn.rest.as_ref().map(|_| drawn.line)
    }

    /// The byte column up to which `line` is drawn before the suggestion, if its rest is after.
    pub(crate) fn rest_from(&self, line: usize) -> Option<usize> {
        self.rest_of(line).map(|rest| rest.from)
    }

    /// The texts of features in `line`, as the rows would count them without the suggestion.
    pub(crate) fn insets_without_suggestion(&self, line: usize) -> &[(usize, usize)] {
        let suggested = self.suggestion.as_ref();
        let without = suggested.and_then(|it| it.insets_without.as_ref());
        match without.filter(|(of, _)| *of == line) {
            Some((_, without)) => without,
            None => self.insets_of(line),
        }
    }

    /// The first row of the text that has some of the rest of the line of the cursor.
    pub(crate) fn first_row_of_rest(&self) -> usize {
        self.drawn_suggestion().map_or(0, |drawn| {
            self.rows.first_row(drawn.line) + drawn.own + drawn.rows.len()
        })
    }

    /// The rest of the line that is in `row` of the text, and which of its rows that is. The one
    /// for what is after the line counts as its last.
    pub(crate) fn rest_in_row(&self, row: usize) -> Option<(&Rest, usize)> {
        let drawn = self.drawn_suggestion()?;
        let rest = drawn.rest.as_ref()?;
        let at = match self.rows.inserted_at(row) {
            Some(at) => at.checked_sub(drawn.rows.len())?,
            None if self.rows.is_below(row) && self.rows.line_at(row).0 == drawn.line => {
                rest.breaks.len()
            }
            None => return None,
        };
        Some((rest, at))
    }

    /// The byte column of the line that is `x` across `row` of the text. `None` if no rest of a
    /// line is there, but the suggestion.
    pub(crate) fn column_on_rest(
        &self,
        row: usize,
        x: f32,
        nearest: bool,
        window: &Window,
        cx: &App,
    ) -> Option<usize> {
        let (rest, at) = self.rest_in_row(row)?;
        let line = self.drawn_suggestion()?.line;
        let text = self.buffer.line_text(line).ok()?;
        let start = self.buffer.point_to_offset(xm_text::Point::new(line, 0));
        let measure = self.measure_line(line, &text, self.char_width, window, cx);
        let measure = measure.rest()?;
        let columns = columns_of_row(&rest.breaks, rest.text.len(), at);
        let x = measure.without_insets(px(x) + measure.x(columns.start));
        if x < measure.text_x(rest.begins) {
            return None;
        }
        let drawn = (rest.text.as_str(), rest.begins, start.ok()? + rest.from);
        let column = self.column_across(drawn, f32::from(x), nearest, measure);
        let end = match at >= rest.breaks.len() {
            true => columns.end,
            false => rest.text.floor_char_boundary(columns.end.saturating_sub(1)),
        };
        let column = column.clamp(columns.start, end.max(columns.start));
        Some(column.checked_sub(rest.begins)? + rest.from)
    }

    /// Whether a point of the window is on the suggestion, or beside the row of the cursor when
    /// what the line has there is drawn after the suggestion.
    pub(crate) fn is_on_suggestion(
        &self,
        position: gpui::Point<Pixels>,
        window: &Window,
        cx: &App,
    ) -> bool {
        self.suggested_at(position, window, cx).is_some()
    }

    /// The byte column of the line that the part of the suggestion at a point goes before.
    fn suggested_at(
        &self,
        position: gpui::Point<Pixels>,
        window: &Window,
        cx: &App,
    ) -> Option<usize> {
        let (row, x) = self.row_at(position);
        let (drawn, x_of) = (self.drawn_suggestion()?, px(x));
        let text = self.buffer.line_text(drawn.line).unwrap_or_default();
        let measure = self.measure_line(drawn.line, &text, self.char_width, window, cx);
        let is_on = |column: usize| {
            // Without its character: where that part begins.
            let spans = self.row_spans(drawn.line, column..column, &text, &measure);
            let (of, start, _) = spans[0];
            let pushed = match (self.rest_of(drawn.line), measure.rest()) {
                (Some(rest), Some(measure)) if column > drawn.column => {
                    measure.pushed(rest.column(column))
                }
                _ => measure.pushed(column),
            };
            of == row && x_of >= start && x_of < start + pushed
        };
        let mut others = drawn.others.iter().map(|(column, _)| *column);
        if let Some(column) = others.find(|column| is_on(*column)) {
            return Some(column);
        }
        let is_main = match self.rows.inserted_at(row) {
            Some(_) => self.column_on_rest(row, x, false, window, cx).is_none(),
            None => {
                let (of, start) = self.row_place(drawn.line, drawn.column, &text, &measure);
                is_on(drawn.column) || drawn.rest.is_some() && of == row && x_of >= start
            }
        };
        is_main.then_some(drawn.column)
    }

    /// Where what is at a point of the window goes when the suggestion ends: `None` without one.
    /// The suggestion itself goes on from the cursor, and is there.
    pub(crate) fn shift_at(
        &self,
        position: gpui::Point<Pixels>,
        window: &Window,
        cx: &App,
    ) -> Option<Shift> {
        self.suggested_text()?;
        let drawn = self.drawn_suggestion()?;
        let (line, (row, x)) = (drawn.line, self.row_at(position));
        let shift = |rows, sideways| {
            Some(Shift {
                rows,
                sideways,
                to_row: row - rows,
            })
        };
        let first = self.rows.first_row(line);
        let now = self.rows.rows_with_texts(line).own;
        if row < first {
            return shift(0, px(0.0));
        }
        if row >= first + now {
            return shift(now.saturating_sub(drawn.without), px(0.0));
        }
        let text = self.buffer.line_text(line).unwrap_or_default();
        let is_before = drawn.rest.is_some() && self.rest_in_row(row).is_none();
        let (column, now) = match self.suggested_at(position, window, cx) {
            Some(column) => (column, px(x)),
            // What is before the cursor stays where it is.
            None if is_before && drawn.others.is_empty() => return shift(0, px(0.0)),
            None => {
                let start = self.buffer.point_to_offset(xm_text::Point::new(line, 0));
                let offset = self.offset_at(position, false, window, cx);
                let column = offset.saturating_sub(start.unwrap_or(0));
                let measure = self.measure_line(line, &text, self.char_width, window, cx);
                (column, self.char_place(line, column, &text, &measure).1)
            }
        };
        let measure = self.measure_without_suggestion(line, &text, window, cx);
        let insets = self.insets_without_suggestion(line);
        let breaks = self.wrap_width.map(|width| {
            let tab_size = self.options.tab_size;
            line_breaks_with(&text, width, tab_size, insets)
        });
        let breaks = breaks.unwrap_or_default();
        let of_line = breaks.partition_point(|at| *at <= column);
        let start = columns_of_row(&breaks, text.len(), of_line).start;
        let then = measure.x(column) - measure.x(start);
        shift(row.saturating_sub(first + of_line), now - then)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui::{Entity, Modifiers, MouseButton, TestAppContext, VisualTestContext, point, size};

    use super::*;
    use crate::editor::EditorEvent;
    use crate::indent::tests::state;
    use crate::suggestion::tests::{on_row, open, rows, suggest, suggest_over};
    use crate::{DecorationOwner, InlineText, LineText, ShownAt, SuggestionFate};

    const BUTTON: MouseButton = MouseButton::Left;

    /// Wraps the lines at `cells` cells.
    fn wrap(editor: &Entity<Editor>, cells: usize, cx: &mut VisualTestContext) {
        if !editor.read_with(cx, |editor, _| editor.wraps()) {
            cx.simulate_keystrokes("alt-z");
        }
        cx.run_until_parked();
        let window = cx.update(|window, _| window.viewport_size());
        let width = editor.read_with(cx, |editor, _| {
            // One more for the cursor.
            let text = editor.char_width * (cells as f32 + 1.5);
            window.width - editor.text_area.width + text
        });
        cx.simulate_resize(size(width, window.height));
        cx.run_until_parked();
        let wrapped = editor.read_with(cx, |editor, _| editor.wrap_width);
        assert_eq!(wrapped, Some(cells));
    }

    fn hint(offset: usize, text: &'static str) -> InlineText {
        InlineText {
            offset,
            text: text.into(),
            color: None,
            hover: Some(text.into()),
            action: None,
        }
    }

    fn message(line: usize, text: &'static str) -> LineText {
        LineText {
            line,
            text: text.into(),
            color: None,
            hover: Some(text.into()),
            action: None,
            shown: ShownAt::EveryLine,
        }
    }

    /// Puts `hints` in the lines and `messages` after them.
    fn decorate(
        editor: &Entity<Editor>,
        hints: Vec<InlineText>,
        messages: Vec<LineText>,
        cx: &mut VisualTestContext,
    ) {
        let owner = DecorationOwner {
            order: 0,
            name: "hints".into(),
        };
        let document = editor.read_with(cx, |editor, _| editor.document().clone());
        document.update(cx, |document, cx| {
            document.set_inline_texts(owner.clone(), hints, cx);
            document.set_line_texts(owner, messages, cx);
        });
        cx.run_until_parked();
    }

    /// The place of the text the pointer is on at each cell of a row, and whether it is one.
    fn under(
        row: usize,
        cells: Range<usize>,
        editor: &Entity<Editor>,
        cx: &mut VisualTestContext,
    ) -> Vec<Option<usize>> {
        let places = cells.map(|cell| {
            let at = on_row(row, cell as f32 + 0.4, editor, cx);
            editor.update_in(cx, |editor, window, cx| {
                let on_text = !editor.is_on_suggestion(at, window, cx);
                on_text.then(|| editor.offset_at(at, false, window, cx))
            })
        });
        places.collect()
    }

    /// How many rows up and cells to the left what is at a point goes when the suggestion ends.
    fn shift(
        row: usize,
        cell: f32,
        editor: &Entity<Editor>,
        cx: &mut VisualTestContext,
    ) -> (usize, f32) {
        let at = on_row(row, cell, editor, cx);
        editor.update_in(cx, |editor, window, cx| {
            let shift = editor.shift_at(at, window, cx).unwrap();
            (shift.rows, (shift.sideways / editor.char_width).round())
        })
    }

    fn drawn_under(
        row: usize,
        cells: f32,
        editor: &Entity<Editor>,
        cx: &mut VisualTestContext,
    ) -> Option<String> {
        let at = on_row(row, cells, editor, cx);
        editor.update_in(cx, |editor, window, cx| {
            let drawn = editor.drawn_text_under(at, window, cx)?;
            drawn.hover.map(|hover| hover.to_string())
        })
    }

    #[test]
    fn the_rest_keeps_its_look_with_tabs_of_another_width() {
        let style = |fade: f32| HighlightStyle {
            fade_out: Some(fade),
            ..HighlightStyle::default()
        };
        let (a, b, c, dim) = (style(0.1), style(0.2), style(0.3), style(0.5));
        // From the second cell the tab is two more; after three characters, one.
        let rest = Rest::new("xñ", "ab\tcd", 1);
        let texts = |list: &[(usize, &str)]| -> Vec<(usize, String, HighlightStyle)> {
            list.iter()
                .map(|(at, text)| (*at, (*text).to_owned(), c))
                .collect()
        };
        let runs = vec![(0..2, a), (4..5, b)];
        let mut line = (
            "ab  cd".to_owned(),
            runs,
            texts(&[(0, "1"), (1, "s"), (1, "2"), (5, "3")]),
        );
        let (text, runs, inside) = rest.styled("ab\tcd", &mut line, 1, dim, 4);
        assert_eq!(text, "xñb cd");
        assert_eq!(runs, [(0..3, dim), (3..4, a), (5..6, b)]);
        assert_eq!(inside, texts(&[(3, "2"), (6, "3")]));
        assert_eq!(line.2, texts(&[(0, "1"), (1, "s")]));
    }

    #[gpui::test]
    fn what_is_there_is_found_between_the_parts(cx: &mut TestAppContext) {
        let (editor, _, cx) = open("f(\"ñ\"); x\nend", cx);
        // Before the second quote, with a hint before the bracket after it.
        decorate(&editor, vec![hint(6, "<h>")], Vec::new(), cx);
        crate::indent::tests::select(&editor, &[(5, 5)], cx);
        assert!(suggest_over(&editor, 1, "a\", b)", 2, cx));
        assert_eq!(rows(&editor, cx), ["f(\"ña\", b<h>); x", "end"]);
        let at = Some;
        let on = under(0, 0..17, &editor, cx);
        let before = [at(0), at(1), at(2), at(3), None, at(5), None, None, None];
        assert_eq!(on[..9], before);
        // After the hint, which is before the bracket.
        assert_eq!(on[12..], [at(6), at(7), at(8), at(9), at(10)]);
        let hover = |cell: f32, cx: &mut VisualTestContext| drawn_under(0, cell, &editor, cx);
        assert_eq!(hover(10.5, cx).as_deref(), Some("<h>"));
        assert_eq!((hover(8.5, cx), hover(12.5, cx)), (None, None));
        // Pressed there, that is what it is on when the parts go: no drag.
        let press = |cell: f32, cx: &mut VisualTestContext| {
            let there = on_row(0, cell, &editor, cx);
            cx.simulate_mouse_down(there, BUTTON, Modifiers::default());
            cx.simulate_mouse_move(
                there + point(px(1.0), px(0.0)),
                BUTTON,
                Modifiers::default(),
            );
            cx.simulate_mouse_up(there, BUTTON, Modifiers::default());
            assert_eq!(editor.read_with(cx, |it, _| it.selected_text()), None);
            state(&editor, cx).find('|')
        };
        assert_eq!(press(15.1, cx), Some(9));
        assert_eq!(rows(&editor, cx)[0], "f(\"ñ\"<h>); x");

        // With lines after it, one part before the cursor's end of the row, and one after them.
        crate::indent::tests::select(&editor, &[(5, 5)], cx);
        assert!(suggest_over(&editor, 2, "a\",\n  b);", 3, cx));
        assert_eq!(rows(&editor, cx), ["f(\"ña\",", "~   b<h>); x", "end"]);
        let on = under(0, 3..8, &editor, cx);
        assert_eq!(on, [at(3), None, at(5), None, None]);
        assert_eq!(under(1, 2..9, &editor, cx)[..1], [None]);
        assert_eq!(under(1, 6..9, &editor, cx), [at(6), at(7), at(8)]);
        assert_eq!(press(5.1, cx), Some(5));
        // What is between two of them is in the row of the cursor.
        crate::indent::tests::select(&editor, &[(5, 5)], cx);
        let block = "a\") {\n  b\n}";
        assert!(suggest_over(&editor, 4, block, 2, cx));
        assert_eq!(rows(&editor, cx)[..2], ["f(\"ña\"<h>) {", "~   b"]);
        assert_eq!(under(0, 9..11, &editor, cx), [at(6), None]);
        assert_eq!(shift(0, 9.1, &editor, cx), (0, 1.0));
        assert_eq!(press(9.1, cx), Some(6));
        crate::indent::tests::select(&editor, &[(5, 5)], cx);
        assert!(suggest_over(&editor, 3, "\n  \", b) + 1;", 3, cx));
        assert_eq!(rows(&editor, cx), ["f(\"ñ", "~   \", b<h>) + 1; x", "end"]);
        let on = under(1, 1..15, &editor, cx);
        let first = [None, at(5), None, None, None, at(6), at(6), at(6), at(6)];
        assert_eq!(on[..9], first);
        assert_eq!(on[9..], [None, None, None, None, at(7)]);
    }

    #[gpui::test]
    fn wrapped_the_parts_are_in_the_rows_of_the_line(cx: &mut TestAppContext) {
        let (editor, fates, cx) = open("one f() + two three\nend", cx);
        wrap(&editor, 14, cx);
        let plain = ["one f() + two ", "three", "end"];
        assert_eq!(rows(&editor, cx), plain);
        crate::indent::tests::select(&editor, &[(6, 6)], cx);
        assert!(suggest_over(&editor, 1, "a, b).c", 1, cx));
        let drawn = ["one f(a, b).c ", "+ two three", "end"];
        assert_eq!(rows(&editor, cx), drawn);
        let on = under(1, 0..4, &editor, cx);
        assert_eq!(on, [Some(8), Some(9), Some(10), Some(11)]);
        let press = |row: usize, cell: f32, cx: &mut VisualTestContext| {
            let there = on_row(row, cell, &editor, cx);
            cx.simulate_mouse_down(there, BUTTON, Modifiers::default());
            assert_eq!(rows(&editor, cx), plain);
            cx.simulate_mouse_move(
                there + point(px(1.0), px(0.0)),
                BUTTON,
                Modifiers::default(),
            );
            cx.simulate_mouse_up(there, BUTTON, Modifiers::default());
            assert_eq!(editor.read_with(cx, |it, _| it.selected_text()), None);
            state(&editor, cx).find('|')
        };
        // Pressed in a word that goes to another row, it is no drag.
        assert_eq!(shift(1, 7.1, &editor, cx), (0, 6.0));
        assert_eq!(press(1, 7.1, cx), Some(15));
        crate::indent::tests::select(&editor, &[(6, 6)], cx);
        assert!(suggest_over(&editor, 1, "a, b).c", 1, cx));
        // The rows are those of the text it will be, and the cursor is where it was.
        cx.simulate_keystrokes("tab");
        assert_eq!(rows(&editor, cx), drawn);
        cx.simulate_keystrokes("cmd-z");
        assert_eq!(rows(&editor, cx), plain);
        assert_eq!(state(&editor, cx).find('|'), Some(6));
        // Nor under its line, which goes back to two rows.
        assert!(suggest_over(&editor, 4, "a, bcd, ef).gh, ij, kl", 1, cx));
        let last = rows(&editor, cx).len() - 1;
        assert!(last > 2);
        assert_eq!(shift(last, 1.1, &editor, cx), (last - 2, 0.0));
        assert_eq!(press(last, 1.1, cx), Some(21));
        crate::indent::tests::select(&editor, &[(6, 6)], cx);
        // On the first row of what is after it, and with its lines.
        assert!(suggest_over(&editor, 2, "a) {\n  b\n}", 1, cx));
        let drawn = ["one f(a) {", "~   b", "~ } + two three", "end"];
        assert_eq!(rows(&editor, cx)[..2], drawn[..2]);
        assert_eq!(under(0, 5..8, &editor, cx), [Some(5), None, Some(6)]);
        // One that is wider than a row would be cut: it is not shown, so nothing accepts it.
        fates.borrow_mut().clear();
        assert!(suggest_over(&editor, 3, "a wider one than it).c", 1, cx));
        assert_eq!(rows(&editor, cx), plain);
        assert_eq!(*fates.borrow(), [(2, SuggestionFate::Gone)]);
        cx.simulate_keystrokes("tab");
        assert_eq!(state(&editor, cx), "one f(\t|) + two three\nend");
    }

    #[gpui::test]
    fn its_rows_go_with_it_before_the_next_draw(cx: &mut TestAppContext) {
        let (editor, _, cx) = open("one f()\nend", cx);
        decorate(&editor, vec![hint(0, "h:")], Vec::new(), cx);
        wrap(&editor, 14, cx);
        crate::indent::tests::select(&editor, &[(6, 6)], cx);
        assert!(suggest_over(&editor, 1, "a, b).c", 1, cx));
        assert_eq!(rows(&editor, cx).len(), 3);
        // All is selected, something else changes the rows, and a key needs them.
        editor.update(cx, |editor, cx| {
            editor.select_all(cx);
            editor.remake_rows();
            editor.move_page(false, false, cx);
        });
        assert_eq!(rows(&editor, cx), ["h:one f()", "end"]);
        assert_eq!(editor.read_with(cx, |it, _| it.rows.row_count()), 2);
    }

    #[gpui::test]
    fn without_room_in_a_narrower_window_it_is_not_accepted(cx: &mut TestAppContext) {
        let (editor, fates, cx) = open("one f() + two three\nend", cx);
        wrap(&editor, 14, cx);
        crate::indent::tests::select(&editor, &[(6, 6)], cx);
        assert!(suggest_over(&editor, 1, "a, bcd).c", 1, cx));
        assert!(rows(&editor, cx).concat().contains("f(a, bcd).c"));
        assert_eq!(*fates.borrow(), [(1, SuggestionFate::Shown)]);
        wrap(&editor, 5, cx);
        assert!(!rows(&editor, cx).concat().contains("bcd"));
        // Its rows are not counted any more: it is not drawn over the others either.
        wrap(&editor, 40, cx);
        assert_eq!(rows(&editor, cx), ["one f() + two three", "end"]);
        cx.simulate_keystrokes("tab");
        assert_eq!(state(&editor, cx), "one f(\t|) + two three\nend");
    }

    #[gpui::test]
    fn the_rest_of_the_line_is_after_the_last_line_and_found_there(cx: &mut TestAppContext) {
        let (editor, _, cx) = open("add(b, ñu);\nend", cx);
        assert!(suggest(&editor, 4, 1, "items,\n  y, ", cx));
        assert_eq!(rows(&editor, cx), ["add(items,", "~   y, b, ñu);", "end"]);
        let at = Some;
        // On what is before the cursor, on the suggestion, and beside it.
        let first = [at(2), at(3), None, None, None, None, None, None, None];
        assert_eq!(under(0, 2..11, &editor, cx), first);
        let second = [
            None,
            None,
            at(4),
            at(5),
            at(6),
            at(7),
            at(9),
            at(10),
            at(11),
            at(12),
        ];
        assert_eq!(under(1, 3..13, &editor, cx), second);
        // A click there leaves the cursor and the suggestion where they are.
        let beside = on_row(0, 12.0, &editor, cx);
        cx.simulate_click(beside, Modifiers::default());
        assert_eq!(state(&editor, cx).find('|'), Some(4));
        assert_eq!(rows(&editor, cx).len(), 3);
        editor.update_in(cx, |editor, window, cx| {
            let text = "add(b, ñu);";
            let width = editor.char_width;
            let measure = editor.measure_line(0, text, width, window, cx);
            // In cells: they are not exact.
            let cells = |x: Pixels| (x / width).round() as usize;
            let spans = |columns| -> Vec<(usize, Range<usize>)> {
                let spans = editor.row_spans(0, columns, text, &measure).into_iter();
                let spans = spans.map(|(row, from, to)| (row, cells(from)..cells(to)));
                spans.collect()
            };
            let place = |(row, x): (usize, Pixels)| (row, cells(x));
            assert_eq!(spans(1..4), [(0, 1..4)]);
            assert_eq!(spans(4..5), [(1, 5..6)]);
            // Something from before the cursor to after it is in two parts.
            assert_eq!(spans(3..9), [(0, 3..4), (1, 5..9)]);
            // The cursor is before the suggestion, the character there after it.
            assert_eq!(place(editor.row_place(0, 4, text, &measure)), (0, 4));
            assert_eq!(place(editor.char_place(0, 4, text, &measure)), (1, 5));
            assert_eq!(place(editor.row_place(0, 12, text, &measure)), (1, 12));
        });
        // The brackets around it.
        assert!(suggest(&editor, 4, 2, "\nmore", cx));
        assert_eq!(rows(&editor, cx)[..2], ["add(", "~ moreb, ñu);"]);
        let origin = editor.read_with(cx, |editor, _| editor.text_origin);
        let width = editor.read_with(cx, |editor, _| editor.char_width);
        let row = editor.read_with(cx, |editor, _| editor.options.line_height);
        let near = |a: gpui::Point<Pixels>, b: gpui::Point<Pixels>| {
            let away = a - b;
            away.x.abs() < px(1.0) && away.y.abs() < px(1.0)
        };
        let open = cx.debug_bounds("bracket").unwrap().origin - origin;
        let close = cx.debug_bounds("other-bracket").unwrap().origin - origin;
        assert!(near(open, point(width * 3.0, px(0.0))));
        assert!(near(close, point(width * 9.0, row)), "{close:?}");
        // Nothing but the text goes away with it.
        cx.simulate_keystrokes("escape");
        assert_eq!(rows(&editor, cx), ["add(b, ñu);", "end"]);
        // Nor does a tab before the cursor move, up to its end.
        editor.update(cx, |editor, cx| {
            editor.replace_each(vec![(0..12, "\tb")], cx);
        });
        assert!(suggest(&editor, 1, 3, "x\n  y", cx));
        assert_eq!(rows(&editor, cx), ["    x", "~   yb", "end"]);
        assert_eq!(shift(0, 3.1, &editor, cx), (0, 0.0));
    }

    #[gpui::test]
    fn what_features_draw_goes_with_the_text_it_is_beside(cx: &mut TestAppContext) {
        let (editor, _, cx) = open("add(b);\nend", cx);
        let hints = vec![hint(1, "<1>"), hint(4, "<2>"), hint(5, "<3>")];
        decorate(&editor, hints, vec![message(0, "wrong")], cx);
        assert!(suggest(&editor, 4, 1, "x\nyy", cx));
        assert_eq!(rows(&editor, cx), ["a<1>dd(x", "~ yy<2>b<3>);", "end"]);
        assert_eq!(drawn_under(0, 2.0, &editor, cx).as_deref(), Some("<1>"));
        assert_eq!(drawn_under(1, 3.0, &editor, cx).as_deref(), Some("<2>"));
        assert_eq!(drawn_under(1, 7.0, &editor, cx).as_deref(), Some("<3>"));
        // The message is after the end of the line, which is there.
        assert_eq!(drawn_under(1, 14.0, &editor, cx).as_deref(), Some("wrong"));
        for cells in [1.4, 5.5, 8.5, 12.0, 14.0] {
            let there = drawn_under(0, cells, &editor, cx);
            assert_eq!(there.as_deref(), (cells < 2.0).then_some("<1>"));
        }
        // Without text after the cursor it stays where it was.
        assert!(suggest(&editor, 7, 2, "x\ny", cx));
        assert_eq!(rows(&editor, cx)[1], "~ y");
        assert_eq!(drawn_under(0, 22.0, &editor, cx).as_deref(), Some("wrong"));
    }

    #[gpui::test]
    fn resting_on_the_rest_asks_about_its_words(cx: &mut TestAppContext) {
        let (editor, _, cx) = open("add(one two);\nend", cx);
        let asked = Rc::new(RefCell::new(Vec::<usize>::new()));
        cx.update(|_, cx| {
            let asked = asked.clone();
            cx.subscribe(&editor, move |_, event: &EditorEvent, _| {
                if let EditorEvent::HoverRequested(place) = event {
                    asked.borrow_mut().push(*place);
                }
            })
            .detach();
        });
        assert!(suggest(&editor, 4, 1, "a,\nb, ", cx));
        let mut rest = |row: usize, cells: f32| {
            let there = on_row(row, cells, &editor, cx);
            cx.simulate_mouse_move(there, None, Modifiers::default());
            cx.executor().advance_clock(crate::HOVER_DELAY * 2);
            cx.run_until_parked();
            std::mem::take(&mut *asked.borrow_mut())
        };
        // On the suggestion, beside its first line, and past the end.
        for (row, cells) in [(0, 4.5), (0, 8.5), (1, 0.5), (1, 14.0)] {
            assert!(rest(row, cells).is_empty());
        }
        assert_eq!(rest(1, 3.5), [4]);
        assert_eq!(rest(1, 8.5), [9]);
        assert_eq!(rest(0, 1.5), [1]);
    }

    #[gpui::test]
    fn pressing_on_the_rest_selects_only_what_is_dragged_over(cx: &mut TestAppContext) {
        let (editor, _, cx) = open("call(one, two, three);\nend of it", cx);
        let none = Modifiers::default();
        let selected = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            editor.read_with(cx, |editor, _| editor.selected_text().unwrap_or_default())
        };
        let click = |position, click_count, cx: &mut VisualTestContext| {
            cx.simulate_event(gpui::MouseDownEvent {
                position,
                modifiers: none,
                button: BUTTON,
                click_count,
                first_mouse: false,
            });
            cx.run_until_parked();
        };
        // `call(` and `1`, `2`, and then the rest in the third row, from its second cell: at
        // the sixth of the line once the suggestion is gone.
        let press = |cells: f32, cx: &mut VisualTestContext| {
            assert!(suggest(&editor, 5, 1, "1\n2\n3", cx));
            assert_eq!(rows(&editor, cx)[2], "~ 3one, two, three);");
            let start = on_row(2, cells, &editor, cx);
            click(start, 1, cx);
            start
        };
        let start = press(6.9, cx);
        assert_eq!(rows(&editor, cx).len(), 2);
        assert_eq!(state(&editor, cx).find('|'), Some(11));
        for (x, y) in [(1.0, 0.0), (-2.0, 2.0), (0.0, 0.0), (4.0, 0.0), (0.0, 3.5)] {
            cx.simulate_mouse_move(start + point(px(x), px(y)), BUTTON, none);
            assert_eq!(selected(cx), "");
        }
        // As if the suggestion was there still.
        for (row, cells, expected) in [
            (2, 9.1, "wo"),
            (2, 1.0, "one, t"),
            (3, 3.1, "wo, three);\nend"),
            (2, 14.1, "wo, thr"),
        ] {
            let to = on_row(row, cells, &editor, cx);
            cx.simulate_mouse_move(to, BUTTON, none);
            assert_eq!(selected(cx), expected);
        }
        cx.simulate_mouse_up(start, BUTTON, none);

        // The second click is on the word of the first, and the third on its line.
        let start = press(6.9, cx);
        cx.simulate_mouse_up(start, BUTTON, none);
        click(start + point(px(2.0), px(0.0)), 2, cx);
        assert_eq!(selected(cx), "two");
        click(start, 3, cx);
        assert_eq!(selected(cx), "call(one, two, three);\n");

        // At the start of the rest the cursor is where it was, and so is the suggestion.
        let start = press(1.1, cx);
        assert_eq!(rows(&editor, cx).len(), 4);
        for cells in [4.1, 4.2, 6.1] {
            let to = on_row(2, cells, &editor, cx);
            cx.simulate_mouse_move(to, BUTTON, none);
            let expected = if cells > 5.0 { "one, " } else { "one" };
            assert_eq!(selected(cx), expected);
        }
        cx.simulate_mouse_up(start, BUTTON, none);

        // Another press is where the pointer is.
        let start = on_row(0, 10.1, &editor, cx);
        click(start, 1, cx);
        let to = on_row(0, 13.1, &editor, cx);
        cx.simulate_mouse_move(to, BUTTON, none);
        assert_eq!(selected(cx), "two");
        cx.simulate_mouse_up(start, BUTTON, none);

        // A rectangle from the cursor to there, and with the keys.
        let both = Modifiers {
            shift: true,
            alt: true,
            ..none
        };
        assert!(suggest(&editor, 5, 1, "1\n2\n3", cx));
        let to = on_row(2, 4.1, &editor, cx);
        cx.simulate_mouse_down(to, BUTTON, both);
        assert_eq!(selected(cx), "one");
        cx.simulate_mouse_up(to, BUTTON, both);
        assert!(suggest(&editor, 5, 1, "1\n2\n3", cx));
        cx.simulate_keystrokes("cmd-alt-shift-right cmd-alt-shift-right");
        assert_eq!(selected(cx), "on");
    }

    #[gpui::test]
    fn wrapped_the_last_row_is_as_it_will_be(cx: &mut TestAppContext) {
        let text = "let a = add(first, second, third);\nend";
        let (editor, _, cx) = open(text, cx);
        wrap(&editor, 14, cx);
        let plain = ["let a = ", "add(first, ", "second, ", "third);", "end"];
        assert_eq!(rows(&editor, cx), plain);
        assert!(suggest(&editor, 12, 1, "one, two, four,\nthree, ", cx));
        let drawn = [
            "let a = ",
            "add(one, two, ",
            "~ four,",
            "~ three, first, ",
            "~ second, ",
            "~ third);",
            "end",
        ];
        assert_eq!(rows(&editor, cx), drawn);
        // Every place of the rest is found where it is drawn, and drawn where it is found.
        let mut found = Vec::new();
        for row in 3..6 {
            let on_row: Vec<_> = under(row, 0..14, &editor, cx)
                .into_iter()
                .flatten()
                .collect();
            editor.update_in(cx, |editor, window, cx| {
                let line = &text[..34];
                let measure = editor.measure_line(0, line, editor.char_width, window, cx);
                for place in on_row.iter().filter(|it| **it < 34) {
                    assert_eq!(editor.char_place(0, *place, line, &measure).0, row);
                }
            });
            found.extend(on_row);
        }
        found.dedup();
        assert_eq!(found, (12..=34).collect::<Vec<_>>());
        // Down goes to the next row of the text, and no further.
        cx.simulate_keystrokes("down");
        assert_eq!(rows(&editor, cx), plain);
        assert_eq!(state(&editor, cx).find('|'), Some(23));

        // Once accepted, the rows of the last line are the same, at any width.
        for (cells, suggested) in [
            (9, "x\n\ty"),
            (14, "\n"),
            (20, "a b c d\ne f g"),
            (26, "1\n2\n3 "),
        ] {
            wrap(&editor, cells, cx);
            for place in [0, 7, 12, 19, 33] {
                assert!(suggest(&editor, place, 1, suggested, cx));
                let shown = rows(&editor, cx);
                let first_of_rest = editor.read_with(cx, |editor, _| editor.first_row_of_rest());
                cx.simulate_keystrokes("tab");
                let accepted = rows(&editor, cx);
                let last = shown.len() - first_of_rest;
                let shown = shown[first_of_rest..].iter();
                let shown: Vec<_> = shown.map(|row| row.trim_start_matches("~ ")).collect();
                assert_eq!(
                    shown,
                    accepted[accepted.len() - last..],
                    "{place} at {cells}"
                );
                cx.simulate_keystrokes("cmd-z");
            }
        }
    }

    #[gpui::test]
    fn wrapped_a_message_has_room_beside_the_suggestion_or_a_row(cx: &mut TestAppContext) {
        let (editor, _, cx) = open("add();\nend", cx);
        decorate(&editor, Vec::new(), vec![message(0, "wrong")], cx);
        wrap(&editor, 16, cx);
        assert_eq!(rows(&editor, cx), ["add();", "end"]);
        // A gap of four cells and the five of the message, or not.
        let gap = crate::editor::LINE_TEXT_GAP;
        let fits = "x".repeat(16 - 6 - gap - 5);
        for (place, suggested, drawn) in [
            (4, fits.clone(), vec![format!("add({fits});"), "end".into()]),
            (
                4,
                format!("{fits}x"),
                vec![format!("add({fits}x);"), "> wrong".into()],
            ),
            (
                6,
                "yyy\nz".into(),
                vec!["add();yyy".into(), "~ z".into(), "> wrong".into()],
            ),
            (
                4,
                "a\nb".into(),
                vec!["add(a".into(), "~ b);".into(), "end".into()],
            ),
            (
                4,
                format!("a\nbbbb{fits}x"),
                vec!["add(a".into(), format!("~ bbbb{fits}x);"), "> wrong".into()],
            ),
        ] {
            assert!(suggest(&editor, place, 1, &suggested, cx));
            let shown = rows(&editor, cx);
            assert_eq!(shown[..drawn.len().min(shown.len())], drawn, "{suggested}");
        }
        // Of one in parts, the row is only for it: without them the message has room.
        crate::indent::tests::select(&editor, &[(4, 4)], cx);
        assert!(suggest_over(&editor, 1, "ab).cde;", 2, cx));
        assert_eq!(rows(&editor, cx), ["add(ab).cde;", "> wrong", "end"]);
        assert_eq!(shift(2, 1.1, &editor, cx), (1, 0.0));
        assert!(suggest(&editor, 4, 1, "a\nbbbbxxx", cx));
        // It is found there, and a press beyond moves nothing more than the text does.
        assert_eq!(drawn_under(2, 5.0, &editor, cx).as_deref(), Some("wrong"));
        let drag = |row: usize, cx: &mut VisualTestContext| {
            let (start, to) = (on_row(row, 1.1, &editor, cx), on_row(row, 3.1, &editor, cx));
            cx.simulate_mouse_down(start, BUTTON, Modifiers::default());
            let plain = rows(&editor, cx);
            cx.simulate_mouse_move(to, BUTTON, Modifiers::default());
            cx.simulate_mouse_up(to, BUTTON, Modifiers::default());
            let selected = editor.read_with(cx, |editor, _| editor.selected_text());
            assert_eq!(selected.as_deref(), Some("nd"));
            plain
        };
        assert_eq!(drag(3, cx), ["add();", "end"]);
        // Without the suggestion it has no room, and with it it does.
        wrap(&editor, 12, cx);
        assert!(suggest(&editor, 4, 1, "a\nb", cx));
        assert_eq!(rows(&editor, cx), ["add(a", "~ b);", "end"]);
        assert_eq!(drag(2, cx), ["add();", "> wrong", "end"]);
    }

    #[gpui::test]
    fn of_a_very_long_line_the_matches_in_view_are_drawn(cx: &mut TestAppContext) {
        let line = "ab ".repeat(2000);
        let (editor, _, cx) = open(&line, cx);
        cx.simulate_keystrokes("cmd-f");
        cx.simulate_input("ab");
        cx.run_until_parked();
        let drawn = |cx: &mut VisualTestContext| {
            editor.update_in(cx, |editor, window, cx| {
                let width = editor.char_width;
                editor.render_matches(0..1, width, window, cx).len()
            })
        };
        let plain = drawn(cx);
        assert!(plain > 10 && plain < 200);
        cx.simulate_keystrokes("escape");
        cx.simulate_keystrokes("cmd-f");
        editor.update_in(cx, |editor, window, _| window.focus(&editor.focus_handle));
        cx.run_until_parked();
        // Ten before the cursor, and of those after it as many as fit in the other row.
        assert!(suggest(&editor, 30, 1, "x\ny", cx));
        let both = drawn(cx);
        assert!(
            (plain + 9..=plain + 11).contains(&both),
            "{both} and {plain}"
        );
    }
}
