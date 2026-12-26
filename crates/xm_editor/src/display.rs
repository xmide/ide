//! From buffer text to what is drawn. Pure functions, no GPUI.

use std::ops::Range;

use xm_text::{Buffer, HighlightSpan, SyntaxKind};

/// Replaces each tab with spaces up to the next tab stop.
///
/// A tab does not have a fixed width: it moves to the next column that is a multiple of
/// `tab_size`, so `"a\tb"` and `"abc\tb"` both put `b` at column 4 when `tab_size` is 4.
/// Columns are counted in characters, which is right for a monospace font except for
/// characters that are not one cell wide (CJK, emoji, combining accents): after one of
/// those a tab still ends where this function says, only that is no longer a tab stop.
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

/// Where byte `column` of `line` is in the text drawn for it, which has spaces in place of
/// tabs (see [`expand_tabs`]). A column past the end, or inside a character, is cut back.
pub(crate) fn drawn_offset(line: &str, column: usize, tab_size: usize) -> usize {
    let column = line.floor_char_boundary(column.min(line.len()));
    expand_tabs(&line[..column], tab_size).len()
}

/// [`drawn_offset`] of every character of `line` from byte column `from` on, and of its end.
pub(crate) fn drawn_offsets(line: &str, from: usize, tab_size: usize) -> Vec<usize> {
    let before = expand_tabs(&line[..from], tab_size);
    let (mut offset, mut column) = (before.len(), before.chars().count());
    let mut offsets = vec![offset];
    for character in line[from..].chars() {
        let (bytes, cells) = match character {
            '\t' if tab_size > 0 => [tab_size - column % tab_size; 2].into(),
            _ => (character.len_utf8(), 1),
        };
        (offset, column) = (offset + bytes, column + cells);
        offsets.push(offset);
    }
    offsets
}

/// The place a cursor can be that a horizontal position points at.
///
/// `stops` are all such places on a line, in order: the byte column of each and how far
/// from the start of the line it is drawn. Between two of them is one character. With
/// `nearest` the answer is the closer end of the character under `x`, which is what a click
/// wants; without it, the start of that character, to know which one was pointed at. Before
/// the line is its start, past it its end.
pub(crate) fn stop_at(stops: &[(usize, f32)], x: f32, nearest: bool) -> usize {
    // The last stop at or before `x`: the start of the character under it.
    let Some(under) = stops.iter().rposition(|(_, stop)| *stop <= x) else {
        return stops.first().map_or(0, |(column, _)| *column);
    };
    let (column, start) = stops[under];
    match stops.get(under + 1) {
        Some((next, end)) if nearest && x - start > end - x => *next,
        _ => column,
    }
}

/// The part of a line that a selection covers, as byte columns of the line, and whether it
/// covers the line ending too; `None` if it covers nothing of the line.
///
/// `line` is the line's text without its ending, `line_start` its offset in the buffer and
/// `selected` the selection, also in buffer offsets. The line ending is selected when the
/// selection goes on past the end of the line: it is drawn as one more cell, so that a
/// selected empty line shows.
pub(crate) fn selected_columns(
    line: &str,
    line_start: usize,
    selected: &Range<usize>,
) -> Option<(Range<usize>, bool)> {
    let line_end = line_start + line.len();
    if selected.start > line_end || selected.end < line_start {
        return None;
    }
    let column = |offset: usize| offset.clamp(line_start, line_end) - line_start;
    let columns = column(selected.start)..column(selected.end);
    let line_ending = selected.end > line_end;
    (!columns.is_empty() || line_ending).then_some((columns, line_ending))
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
    let spans = spans.iter().map(|span| (span.range.clone(), span.kind));
    line_parts(line, line_start, spans, tab_size)
}

/// [`line_runs`] for stretches of the buffer that carry anything: `spans` are ranges in
/// buffer offsets, sorted by where they start, each with what it carries.
pub(crate) fn line_parts<T>(
    line: &str,
    line_start: usize,
    spans: impl Iterator<Item = (Range<usize>, T)>,
    tab_size: usize,
) -> Vec<(Range<usize>, T)> {
    let drawn_offset = |column: usize| drawn_offset(line, column, tab_size);
    let mut runs = Vec::new();
    // Up to where the line is already taken, in bytes of `line`.
    let mut covered = 0;
    for (range, carried) in spans {
        let within = |offset: usize| offset.saturating_sub(line_start).min(line.len());
        let start = line.floor_char_boundary(within(range.start).max(covered));
        let end = line.floor_char_boundary(within(range.end));
        if start < end {
            runs.push((drawn_offset(start)..drawn_offset(end), carried));
            covered = end;
        }
    }
    runs
}

/// Two sets of runs of one line laid over each other: the line cut wherever either changes,
/// each piece with what it has of the one and of the other. Pieces with neither are left
/// out. Both sets are in order and do not overlap themselves, and so is the result.
pub(crate) fn merged_runs<A: Copy, B: Copy>(
    first: &[(Range<usize>, A)],
    second: &[(Range<usize>, B)],
) -> Vec<(Range<usize>, Option<A>, Option<B>)> {
    let ends = |range: &Range<usize>| [range.start, range.end];
    let mut cuts: Vec<usize> = first.iter().flat_map(|(range, _)| ends(range)).collect();
    cuts.extend(second.iter().flat_map(|(range, _)| ends(range)));
    cuts.sort_unstable();
    cuts.dedup();
    let mut merged = Vec::new();
    for piece in cuts.windows(2).map(|cut| cut[0]..cut[1]) {
        let holds = |range: &Range<usize>| range.start <= piece.start && piece.end <= range.end;
        let of_first = first
            .iter()
            .find(|(range, _)| holds(range))
            .map(|run| run.1);
        let of_second = second
            .iter()
            .find(|(range, _)| holds(range))
            .map(|run| run.1);
        if of_first.is_some() || of_second.is_some() {
            merged.push((piece, of_first, of_second));
        }
    }
    merged
}

/// A drawn line with texts put into it that are not part of it. `runs` are the styled runs
/// of the line as drawn, in order and not overlapping; `insertions` are the texts, each
/// with the offset in the drawn line it goes at and its style, sorted by offset. Returns the
/// line with the texts in it and its runs: those of the line moved right and cut around
/// the texts, and one for each text.
pub(crate) fn with_insertions<S: Clone>(
    drawn: &str,
    runs: &[(Range<usize>, S)],
    insertions: &[(usize, &str, S)],
) -> (String, Vec<(Range<usize>, S)>) {
    let mut line = String::with_capacity(drawn.len());
    let mut styled = Vec::with_capacity(runs.len() + insertions.len());
    let mut taken = 0;
    for (offset, text, style) in insertions {
        let offset = drawn.floor_char_boundary((*offset).clamp(taken, drawn.len()));
        line.push_str(&drawn[taken..offset]);
        styled.push((line.len()..line.len() + text.len(), style.clone()));
        line.push_str(text);
        taken = offset;
    }
    line.push_str(&drawn[taken..]);
    // How far a place of the drawn line has moved: by the texts before it, and by those
    // at it too when it is where a piece of a run starts.
    let moved = |place: usize, starts: bool| {
        let before = |at: usize| at < place || (starts && at == place);
        let texts = insertions.iter().filter(|(at, ..)| before(*at));
        place + texts.map(|(_, text, _)| text.len()).sum::<usize>()
    };
    for (range, style) in runs {
        let inside = |at: &usize| range.start < *at && *at < range.end;
        let cuts = insertions.iter().map(|(at, ..)| *at).filter(inside);
        let mut start = range.start;
        for end in cuts.chain([range.end]) {
            if start < end {
                styled.push((moved(start, true)..moved(end, false), style.clone()));
            }
            start = end;
        }
    }
    styled.sort_by_key(|(range, _)| range.start);
    (line, styled)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_are_put_into_a_drawn_line_and_its_runs_make_room() {
        let runs = [(0..3, 'a'), (4..9, 'b')];
        // One before everything, two at one place inside a run, one at the very end.
        let insertions = [(0, "<", 'i'), (6, "[x]", 'j'), (6, "!", 'k'), (9, ">", 'l')];
        let (line, styled) = with_insertions("abc defgh", &runs, &insertions);
        assert_eq!(line, "<abc de[x]!fgh>");
        assert_eq!(
            styled,
            [
                (0..1, 'i'),
                (1..4, 'a'),
                (5..7, 'b'),
                (7..10, 'j'),
                (10..11, 'k'),
                (11..14, 'b'),
                (14..15, 'l')
            ]
        );
        // Nothing to put in: the line and its runs as they were.
        let (line, styled) = with_insertions::<char>("abc", &runs[..1], &[]);
        assert_eq!((line.as_str(), styled), ("abc", vec![(0..3, 'a')]));
    }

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
    fn two_sets_of_runs_are_cut_where_either_changes() {
        let colours = [(0..3, 'k'), (4..9, 's'), (12..14, 'c')];
        let lines = [(2..6, 1), (6..7, 2), (10..11, 3)];
        assert_eq!(
            merged_runs(&colours, &lines),
            [
                (0..2, Some('k'), None),
                (2..3, Some('k'), Some(1)),
                (3..4, None, Some(1)),
                (4..6, Some('s'), Some(1)),
                (6..7, Some('s'), Some(2)),
                (7..9, Some('s'), None),
                (10..11, None, Some(3)),
                (12..14, Some('c'), None),
            ]
        );
        let none: [(Range<usize>, u8); 0] = [];
        assert_eq!(merged_runs(&colours, &none).len(), 3);
        assert_eq!(merged_runs(&none, &lines)[0], (2..6, None, Some(1)));
        assert_eq!(merged_runs(&none, &none), []);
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
    fn selected_columns_of_each_line_of_a_selection() {
        // "ab\n\n\tcd": line 0 is "ab" at 0, line 1 is empty at 3, line 2 is "\tcd" at 4.
        let columns = |line, line_start, selected: Range<usize>| {
            selected_columns(line, line_start, &selected)
        };
        // Inside one line.
        assert_eq!(columns("ab", 0, 0..1), Some((0..1, false)));
        assert_eq!(columns("ab", 0, 1..2), Some((1..2, false)));
        // From the middle of line 0 to after the `c` of line 2: the line endings of lines 0
        // and 1 are selected, that of line 2 is not.
        assert_eq!(columns("ab", 0, 1..6), Some((1..2, true)));
        assert_eq!(columns("", 3, 1..6), Some((0..0, true)));
        assert_eq!(columns("\tcd", 4, 1..6), Some((0..2, false)));
        // From the end of a line: only its line ending.
        assert_eq!(columns("ab", 0, 2..4), Some((2..2, true)));
        // Lines the selection does not reach, or only touches at an edge.
        assert_eq!(columns("ab", 0, 3..4), None);
        assert_eq!(columns("\tcd", 4, 0..3), None);
        assert_eq!(columns("\tcd", 4, 0..4), None);
        // Nothing selected.
        assert_eq!(columns("ab", 0, 1..1), None);
    }

    #[test]
    fn stop_at_finds_the_character_under_a_position() {
        // A flag of 8 bytes drawn 20 wide, then `x` drawn 10 wide: `🇪🇸x`.
        let stops = [(0, 0.0), (8, 20.0), (9, 30.0)];
        let nearest = |x| stop_at(&stops, x, true);
        assert_eq!(nearest(9.0), 0);
        assert_eq!(nearest(11.0), 8);
        assert_eq!(nearest(24.0), 8);
        assert_eq!(nearest(26.0), 9);
        // Outside the line.
        assert_eq!(nearest(-5.0), 0);
        assert_eq!(nearest(99.0), 9);
        // The start of the character under the position, wherever in it.
        let under = |x| stop_at(&stops, x, false);
        assert_eq!(under(19.0), 0);
        assert_eq!(under(20.0), 8);
        assert_eq!(under(29.0), 8);
        assert_eq!(under(99.0), 9);
        assert_eq!(stop_at(&[(0, 0.0)], 5.0, true), 0);
    }

    #[test]
    fn drawn_offset_follows_expanded_tabs() {
        assert_eq!(drawn_offset("ab", 1, 4), 1);
        // "\té" is drawn as four spaces and `é`, which is two bytes.
        assert_eq!(drawn_offset("\té", 1, 4), 4);
        assert_eq!(drawn_offset("\té", 3, 4), 6);
        // Inside `é`, and past the end.
        assert_eq!(drawn_offset("\té", 2, 4), 4);
        assert_eq!(drawn_offset("\té", 99, 4), 6);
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
