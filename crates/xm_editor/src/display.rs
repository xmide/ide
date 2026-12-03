//! From buffer text to what is drawn. Pure functions, no GPUI.

use std::ops::Range;

use xm_text::{Buffer, HighlightSpan, SyntaxKind};

/// Replaces each tab with spaces up to the next tab stop.
///
/// A tab does not have a fixed width: it moves to the next column that is a multiple of
/// `tab_size`, so `"a\tb"` and `"abc\tb"` both put `b` at column 4 when `tab_size` is 4.
/// Columns are counted in characters, which is right for a monospace font except for
/// double-width characters (CJK, emoji); those are handled later.
pub(crate) fn expand_tabs(line: &str, tab_size: usize) -> String {
    let mut expanded = String::with_capacity(line.len());
    let mut column = 0;
    for character in line.chars() {
        if character == '\t' && tab_size > 0 {
            let spaces = tab_size - column % tab_size;
            expanded.extend(std::iter::repeat_n(' ', spaces));
            column += spaces;
        } else {
            expanded.push(character);
            column += 1;
        }
    }
    expanded
}

/// The column a position is drawn at: how many character cells are before byte `column` of
/// `line` once tabs are expanded. A column past the end counts as the end.
pub(crate) fn display_column(line: &str, column: usize, tab_size: usize) -> usize {
    let before = line.get(..column).unwrap_or(line);
    expand_tabs(before, tab_size).chars().count()
}

/// The opposite of [`display_column`]: the byte column of the position nearest to a
/// horizontal place on the line, given in cells (`2.5` is the middle of the third cell).
/// A place in the first half of a character is before it, in the second half after it; past
/// the end of the line is the end.
pub(crate) fn column_at(line: &str, cells: f32, tab_size: usize) -> usize {
    let mut cell = 0;
    for (column, character) in line.char_indices() {
        let width = if character == '\t' && tab_size > 0 {
            tab_size - cell % tab_size
        } else {
            1
        };
        if cells < cell as f32 + width as f32 / 2.0 {
            return column;
        }
        cell += width;
    }
    line.len()
}

/// The cells of a line that a selection covers, or `None` if it covers none.
///
/// `line` is the line's text without its ending, `line_start` its offset in the buffer and
/// `selected` the selection, also in buffer offsets. When the selection goes on past the end
/// of the line, the line ending is selected too: it gets one more cell, so that a selected
/// empty line shows.
pub(crate) fn selected_cells(
    line: &str,
    line_start: usize,
    selected: &Range<usize>,
    tab_size: usize,
) -> Option<Range<usize>> {
    let line_end = line_start + line.len();
    if selected.start > line_end || selected.end < line_start {
        return None;
    }
    let cell = |offset: usize| {
        display_column(
            line,
            offset.clamp(line_start, line_end) - line_start,
            tab_size,
        )
    };
    let line_ending = usize::from(selected.end > line_end);
    let cells = cell(selected.start)..cell(selected.end) + line_ending;
    (!cells.is_empty()).then_some(cells)
}

/// The given lines of the buffer, ready to draw. Lines past the end of the buffer are left
/// out.
pub(crate) fn display_lines(buffer: &Buffer, rows: Range<usize>, tab_size: usize) -> Vec<String> {
    (rows.start..rows.end.min(buffer.line_count()))
        .map(|line| {
            // The range stops at `line_count`, so the line always exists.
            let text = buffer.line_text(line).unwrap_or_default();
            expand_tabs(&text, tab_size)
        })
        .collect()
}

/// The coloured stretches of one line, as ranges of the text that is drawn for it (tabs
/// expanded, see [`expand_tabs`]), in order and never overlapping.
///
/// `line` is the line's text without its ending, `line_start` its offset in the buffer and
/// `spans` highlights in buffer offsets, sorted by where they start. Spans are taken as they
/// come, because they may be out of date with the text: the part of a span outside the line
/// is dropped, where two overlap the first one wins, and a span that begins or ends inside a
/// character is cut back to the start of that character.
pub(crate) fn line_runs(
    line: &str,
    line_start: usize,
    spans: &[HighlightSpan],
    tab_size: usize,
) -> Vec<(Range<usize>, SyntaxKind)> {
    let drawn_offset = |column: usize| expand_tabs(&line[..column], tab_size).len();
    let mut runs = Vec::new();
    // Up to where the line already has a colour, in bytes of `line`.
    let mut covered = 0;
    for span in spans {
        let within = |offset: usize| offset.saturating_sub(line_start).min(line.len());
        let start = line.floor_char_boundary(within(span.range.start).max(covered));
        let end = line.floor_char_boundary(within(span.range.end));
        if start < end {
            runs.push((drawn_offset(start)..drawn_offset(end), span.kind));
            covered = end;
        }
    }
    runs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_are_the_parts_of_spans_on_the_line() {
        use SyntaxKind::{Comment, Keyword, String};
        let span = |range, kind| HighlightSpan::new(range, kind);
        // The line is at offset 10 of its buffer.
        let line = "let s = \"é\"; // hi";
        let spans = [
            span(0..5, Comment),   // ends before the line
            span(8..13, Keyword),  // starts before it: `let`
            span(18..22, String),  // `"é"`, which is 4 bytes
            span(24..90, Comment), // goes on past the end
            span(95..99, Keyword), // after the line
        ];
        assert_eq!(
            line_runs(line, 10, &spans, 4),
            [(0..3, Keyword), (8..12, String), (14..19, Comment)]
        );
        assert_eq!(line_runs(line, 10, &[], 4), []);
        assert_eq!(line_runs("", 10, &spans, 4), []);
    }

    #[test]
    fn runs_follow_expanded_tabs() {
        let spans = [HighlightSpan::new(1..3, SyntaxKind::Keyword)];
        // "\tif x" is drawn as "    if x".
        assert_eq!(
            line_runs("\tif x", 0, &spans, 4),
            [(4..6, SyntaxKind::Keyword)]
        );
    }

    #[test]
    fn spans_that_make_no_sense_are_cut_to_ones_that_do() {
        use SyntaxKind::{Comment, Keyword, Number, String};
        let span = |range, kind| HighlightSpan::new(range, kind);
        let line = "añb123";
        #[allow(clippy::reversed_empty_ranges)]
        let spans = [
            span(0..2, Keyword), // ends inside `ñ` (bytes 1..3): cut back to `a`
            span(0..4, String),  // overlaps the one before: only what is left, `ñb`
            span(2..4, Comment), // entirely under the one before: nothing
            span(5..4, Number),  // backwards: nothing
            span(4..4, Number),  // empty: nothing
            span(5..usize::MAX, Number),
        ];
        assert_eq!(
            line_runs(line, 0, &spans, 4),
            [(0..1, Keyword), (1..4, String), (5..7, Number)]
        );
    }

    #[test]
    fn selected_cells_of_each_line_of_a_selection() {
        // "ab\n\n\tcd": line 0 is "ab" at 0, line 1 is empty at 3, line 2 is "\tcd" at 4.
        let cells = |line, line_start, selected: Range<usize>| {
            selected_cells(line, line_start, &selected, 4)
        };
        // Inside one line.
        assert_eq!(cells("ab", 0, 0..1), Some(0..1));
        assert_eq!(cells("ab", 0, 1..2), Some(1..2));
        // From the middle of line 0 to after the `c` of line 2: the line endings of lines 0
        // and 1 count as a cell, and the tab is as wide as it is drawn.
        assert_eq!(cells("ab", 0, 1..6), Some(1..3));
        assert_eq!(cells("", 3, 1..6), Some(0..1));
        assert_eq!(cells("\tcd", 4, 1..6), Some(0..5));
        // Lines the selection does not reach, or only touches at an edge.
        assert_eq!(cells("ab", 0, 3..4), None);
        assert_eq!(cells("\tcd", 4, 0..3), None);
        assert_eq!(cells("\tcd", 4, 0..4), None);
        // Nothing selected.
        assert_eq!(cells("ab", 0, 1..1), None);
    }

    #[test]
    fn column_at_finds_the_nearest_position() {
        assert_eq!(column_at("abc", 0.4, 4), 0);
        assert_eq!(column_at("abc", 0.6, 4), 1);
        assert_eq!(column_at("abc", 99.0, 4), 3);
        assert_eq!(column_at("abc", -3.0, 4), 0);
        assert_eq!(column_at("", 2.0, 4), 0);
        // é is one cell and two bytes.
        assert_eq!(column_at("éa", 1.2, 4), 2);
        // A tab is as wide as it is drawn: here four cells, so its middle is at 2.
        assert_eq!(column_at("\tx", 1.9, 4), 0);
        assert_eq!(column_at("\tx", 2.1, 4), 1);
        assert_eq!(column_at("\tx", 4.6, 4), 2);
        // After `ab` the tab only fills two cells.
        assert_eq!(column_at("ab\tx", 2.9, 4), 2);
        assert_eq!(column_at("ab\tx", 3.1, 4), 3);
    }

    #[test]
    fn display_column_counts_cells_not_bytes() {
        assert_eq!(display_column("abc", 2, 4), 2);
        // é is two bytes but one cell; a tab fills up to the next tab stop.
        assert_eq!(display_column("éa", 2, 4), 1);
        assert_eq!(display_column("\tx", 1, 4), 4);
        assert_eq!(display_column("ab\tx", 3, 4), 4);
        assert_eq!(display_column("abc", 99, 4), 3);
    }

    #[test]
    fn tabs_advance_to_the_next_tab_stop() {
        assert_eq!(expand_tabs("\tx", 4), "    x");
        assert_eq!(expand_tabs("a\tx", 4), "a   x");
        assert_eq!(expand_tabs("abc\tx", 4), "abc x");
        // Already on a tab stop: a full tab.
        assert_eq!(expand_tabs("abcd\tx", 4), "abcd    x");
        assert_eq!(expand_tabs("\t\tx", 2), "    x");
    }

    #[test]
    fn tab_stops_count_characters_not_bytes() {
        // "é" is two bytes but one column.
        assert_eq!(expand_tabs("é\tx", 4), "é   x");
    }

    #[test]
    fn lines_without_tabs_are_unchanged() {
        assert_eq!(expand_tabs("let x = 1;", 4), "let x = 1;");
        assert_eq!(expand_tabs("", 4), "");
    }

    #[test]
    fn display_lines_follow_the_buffer_lines() {
        let buffer = Buffer::from("fn main() {\r\n\tprintln!();\n}\n");
        assert_eq!(
            display_lines(&buffer, 0..100, 4),
            ["fn main() {", "    println!();", "}", ""]
        );
    }

    #[test]
    fn display_lines_return_only_the_requested_rows() {
        let buffer = Buffer::from("a\nb\nc\nd");
        assert_eq!(display_lines(&buffer, 0..2, 4), ["a", "b"]);
        assert_eq!(display_lines(&buffer, 2..9, 4), ["c", "d"]);
        assert_eq!(display_lines(&Buffer::new(), 0..2, 4), [""]);
    }
}
