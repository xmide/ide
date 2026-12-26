//! Word wrap: where a line goes on in a new row, and the rows of a whole text. Pure
//! functions, no GPUI.
//!
//! A *row* is what is drawn across the editor once: a line that fits is one row, a longer
//! one as many as it needs. Widths are counted in cells, the width of a character of the
//! monospace font: a tab takes the cells up to its tab stop, a wide character (CJK, most
//! emoji) two, a combining one none. A row is drawn by itself, so what the text system
//! makes of a line never moves a break.
//!
//! A line breaks after the last white space that fits in the row, which stays at the end
//! of it, or inside a word that is longer than a row. White space that does not fit is in
//! the next row, as any other character. A position at a break is at the
//! start of the row that begins there, not at the end of the one before.

use std::ops::Range;

use unicode_width::UnicodeWidthChar;
use xm_text::Buffer;

use crate::comparison::DrawnRows;

/// The byte columns of `line` at which a new row begins, in order: none for a line that
/// fits in `width` cells. A row has at least one character, however narrow `width` is.
///
/// `line` is the line's text without its ending. Tab stops are counted from the start of
/// the line, as it is drawn (see `display::expand_tabs`), not from the start of the row.
#[cfg(test)]
pub(crate) fn line_breaks(line: &str, width: usize, tab_size: usize) -> Vec<usize> {
    line_breaks_with(line, width, tab_size, &[])
}

/// [`line_breaks`] for a line drawn with `insets` in it: texts that are not of the line,
/// each drawn before the character at its byte column, or after the line's last, and so
/// many cells wide; sorted by column. They are counted, and never broken, nor are those at
/// one place parted: what does not fit begins a row, as a word does, and is cut there if
/// it is wider than a row.
pub(crate) fn line_breaks_with(
    line: &str,
    width: usize,
    tab_size: usize,
    insets: &[(usize, usize)],
) -> Vec<usize> {
    let mut breaks = Vec::new();
    let mut row = Row::default();
    let mut insets = insets.iter().peekable();
    for ((at, cells), character) in char_cells(line, tab_size).zip(line.chars()) {
        // Those at one place are drawn together, in the row of the character after them.
        let mut inset = 0;
        while let Some((_, cells)) = insets.next_if(|(column, _)| *column <= at) {
            inset += cells;
        }
        if inset > 0 {
            row.take(inset, at, width, &mut breaks);
        }
        row.take(cells, at, width, &mut breaks);
        if character.is_whitespace() {
            row.after_space = Some((at + character.len_utf8(), row.cells));
        }
    }
    let after: usize = insets.map(|(_, cells)| cells).sum();
    if after > 0 {
        row.take(after, line.len(), width, &mut breaks);
    }
    breaks
}

/// The row being filled.
#[derive(Default)]
struct Row {
    /// The byte column it began at, and the cells it has.
    start: usize,
    cells: usize,
    /// The byte column after its last white space, and the cells up to there.
    after_space: Option<(usize, usize)>,
}

impl Row {
    /// Something `cells` wide at byte column `at` goes in the row, or begins another.
    fn take(&mut self, cells: usize, at: usize, width: usize, breaks: &mut Vec<usize>) {
        // Twice for what does not fit after the word it is carried with.
        while self.cells + cells > width && at > self.start {
            let (to, carried) = match self.after_space.take() {
                Some((to, before)) => (to, self.cells - before),
                None => (at, 0),
            };
            breaks.push(to);
            (self.start, self.cells) = (to, carried);
        }
        self.cells += cells;
    }
}

/// How many cells the last row of `line` has, which goes on in new rows at `breaks`, with
/// `insets` in it ([`line_breaks_with`]).
pub(crate) fn cells_of_last_row(
    line: &str,
    breaks: &[usize],
    tab_size: usize,
    insets: &[(usize, usize)],
) -> usize {
    let start = breaks.last().copied().unwrap_or(0);
    let inside = insets.iter().filter(|(column, _)| *column >= start);
    let inside: usize = inside.map(|(_, cells)| cells).sum();
    cells_between(line, start, line.len(), tab_size) + inside
}

/// How many cells a text put inside a line takes.
pub(crate) fn cells_of(text: &str) -> usize {
    text.chars().map(|c| c.width().unwrap_or(1)).sum()
}

/// How many rows `line` of `buffer` is, wrapped at `width` cells with `insets` in it
/// ([`line_breaks_with`]).
pub(crate) fn rows_of_line(
    buffer: &Buffer,
    line: usize,
    width: usize,
    tab_size: usize,
    insets: &[(usize, usize)],
) -> usize {
    // Nearly all lines are short: those are not even read. No character takes more
    // cells than a tab for each of its bytes.
    let len = buffer.line_len(line).unwrap_or(0);
    let inset: usize = insets.iter().map(|(_, cells)| cells).sum();
    if len * tab_size.max(1) + inset <= width {
        return 1;
    }
    let text = buffer.line_text(line).unwrap_or_default();
    line_breaks_with(&text, width, tab_size, insets).len() + 1
}

/// How many cells the characters of `line` from byte column `from` to `to` take, with
/// tab stops counted from the start of the line.
pub(crate) fn cells_between(line: &str, from: usize, to: usize, tab_size: usize) -> usize {
    let cells = char_cells(line, tab_size);
    let between = cells.filter(|(at, _)| (from..to).contains(at));
    between.map(|(_, cells)| cells).sum()
}

/// The byte column of the character of `line` that is `cells` cells after the one at
/// column `from`: the end of the line if it is not that long.
pub(crate) fn column_at_cells(line: &str, from: usize, cells: usize, tab_size: usize) -> usize {
    let mut before = 0;
    for (at, taken) in char_cells(line, tab_size).filter(|(at, _)| *at >= from) {
        if before + taken > cells {
            return at;
        }
        before += taken;
    }
    line.len()
}

/// The byte column of each character of `line` and the cells it takes.
fn char_cells(line: &str, tab_size: usize) -> impl Iterator<Item = (usize, usize)> + '_ {
    // Counted as the tab stops are: every character one, whatever it takes.
    let mut column = 0;
    line.char_indices().map(move |(at, character)| {
        let cells = if character == '\t' && tab_size > 0 {
            tab_size - column % tab_size
        } else {
            character.width().unwrap_or(1)
        };
        column += if character == '\t' { cells.max(1) } else { 1 };
        (at, cells)
    })
}

/// Which row of its line the byte `column` is in, the first being 0: `breaks` are those
/// of the line ([`line_breaks`]).
pub(crate) fn row_of_column(breaks: &[usize], column: usize) -> usize {
    breaks.partition_point(|at| *at <= column)
}

/// The byte columns of a row of a line `len` bytes long: from where it begins to where the
/// next one does, or the line ends. A row the line does not have is its last.
pub(crate) fn columns_of_row(breaks: &[usize], len: usize, row: usize) -> Range<usize> {
    let row = row.min(breaks.len());
    let start = row.checked_sub(1).map_or(0, |before| breaks[before]);
    start..breaks.get(row).copied().unwrap_or(len)
}

/// The rows of every line of a text, for a width.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct WrapMap {
    /// The row each line begins at and, last, how many rows there are in all: one more
    /// entry than lines.
    starts: Vec<usize>,
    /// The lines that have, before their own rows, a row that is not of the text: what
    /// features put above them is drawn there. In order; none of them is hidden.
    above: Vec<usize>,
    /// The lines that have such a row after their own: what features put after them is
    /// drawn there when it does not fit in their last. In order; none of them is hidden.
    below: Vec<usize>,
    /// The lines that have empty rows before all of theirs, and how many: what keeps two
    /// texts side by side. In order; none of them is hidden.
    gaps: Vec<(usize, usize)>,
    /// How many empty rows there are after the last line. They count as rows of it.
    tail: usize,
    /// The first of those rows, before a line or after the last, are in the place of lines
    /// that are cut out: for each cut, the line its row is before, or how many there are. In
    /// order.
    cuts: Vec<usize>,
    /// The rows of a suggestion, among those of the line of the cursor.
    inserted: Option<Inserted>,
}

/// Rows that are not only of the text, after the first `own` rows of `line` and before the one
/// it may have for what is after it.
#[derive(Clone, Debug, PartialEq)]
struct Inserted {
    line: usize,
    own: usize,
    rows: usize,
}

impl WrapMap {
    /// The rows of `buffer` wrapped at `width` cells. The lines in `hidden`, stretches in
    /// order that do not overlap, have no row. Those in `above`, in order, have one more
    /// before their own, which is not of the text.
    #[cfg(test)]
    pub(crate) fn new(
        buffer: &Buffer,
        width: usize,
        tab_size: usize,
        hidden: &[Range<usize>],
        above: &[usize],
    ) -> Self {
        let lines = 0..buffer.line_count();
        let rows = lines.map(|line| rows_of_line(buffer, line, width, tab_size, &[]));
        Self::of_rows(rows, hidden, above, &[])
    }

    /// The rows of a text that is not wrapped: one for each of its `lines` that is not in
    /// `hidden`, and one more before each of those in `above`.
    pub(crate) fn unwrapped(lines: usize, hidden: &[Range<usize>], above: &[usize]) -> Self {
        Self::of_rows(std::iter::repeat_n(1, lines.max(1)), hidden, above, &[])
    }

    /// The rows of a text whose lines are so many `rows` each, in order. Those in `below`,
    /// in order, have one more after their own, which is not of the text.
    pub(crate) fn of_rows(
        rows: impl Iterator<Item = usize>,
        hidden: &[Range<usize>],
        above: &[usize],
        below: &[usize],
    ) -> Self {
        let mut starts = vec![0];
        let mut next = 0;
        let mut hidden = hidden.iter().peekable();
        let (mut with_above, mut with_below) = (Vec::new(), Vec::new());
        for (line, rows) in rows.enumerate() {
            while hidden.next_if(|lines| lines.end <= line).is_some() {}
            if !hidden.peek().is_some_and(|lines| lines.contains(&line)) {
                next += rows;
                if above.binary_search(&line).is_ok() {
                    next += 1;
                    with_above.push(line);
                }
                if below.binary_search(&line).is_ok() {
                    next += 1;
                    with_below.push(line);
                }
            }
            starts.push(next);
        }
        Self {
            starts,
            above: with_above,
            below: with_below,
            gaps: Vec::new(),
            tail: 0,
            cuts: Vec::new(),
            inserted: None,
        }
    }

    /// The same with a row for each cut, before the lines of `cuts`, in order, or after the
    /// last: to be called once, before or in place of [`Self::with_gaps`].
    pub(crate) fn with_cuts(self, cuts: Vec<usize>) -> Self {
        let lines = self.starts.len() - 1;
        let mut gaps: Vec<(usize, usize)> = Vec::new();
        for line in cuts.iter().filter(|line| **line < lines) {
            match gaps.last_mut() {
                Some((last, rows)) if last == line => *rows += 1,
                _ => gaps.push((*line, 1)),
            }
        }
        let tail = cuts.iter().filter(|line| **line >= lines).count();
        let mut this = self.with_gaps(&gaps, tail);
        this.cuts = cuts;
        this
    }

    /// The same with so many empty rows before each line of `gaps`, in order, but for those
    /// that are hidden, and `tail` after the last.
    pub(crate) fn with_gaps(mut self, gaps: &[(usize, usize)], tail: usize) -> Self {
        let is_drawn = |line: usize| {
            let next = self.starts.get(line + 1);
            next.is_some_and(|next| *next > self.starts[line])
        };
        let gaps = gaps
            .iter()
            .filter(|(line, rows)| *rows > 0 && is_drawn(*line));
        let gaps: Vec<_> = gaps.copied().collect();
        self.tail += tail;
        let (mut added, mut left) = (0, gaps.iter().peekable());
        for (line, start) in self.starts.iter_mut().enumerate() {
            *start += added;
            if let Some((_, rows)) = left.next_if(|(at, _)| *at == line) {
                added += rows;
            }
        }
        // There may be some already, for the lines that are cut out.
        for (line, rows) in gaps {
            match self.gaps.binary_search_by_key(&line, |(line, _)| *line) {
                Ok(at) => self.gaps[at].1 += rows,
                Err(at) => self.gaps.insert(at, (line, rows)),
            }
        }
        *self.starts.last_mut().expect("one more than lines") += tail;
        self
    }

    /// The same with `rows` rows of a suggestion after the first `own` of `line`, which has no
    /// others then: what they had is drawn in those of the suggestion. To be called once, after
    /// the gaps are there.
    pub(crate) fn with_inserted(mut self, line: usize, own: usize, rows: usize) -> Self {
        let had = self.rows_of(line);
        if rows == 0 || had == 0 {
            return self;
        }
        for start in &mut self.starts[line + 1..] {
            *start = *start + own + rows - had;
        }
        self.inserted = Some(Inserted { line, own, rows });
        self
    }

    /// Which of the rows of the suggestion `row` is, if it is one.
    pub(crate) fn inserted_at(&self, row: usize) -> Option<usize> {
        let it = self.inserted.as_ref()?;
        let at = row.checked_sub(self.first_row(it.line) + it.own)?;
        (at < it.rows).then_some(at)
    }

    /// How many `line` has.
    fn inserted_in(&self, line: usize) -> usize {
        let here = self.inserted.as_ref().filter(|it| it.line == line);
        here.map_or(0, |it| it.rows)
    }

    /// How many empty rows are before those of `line`.
    fn gap(&self, line: usize) -> usize {
        let at = self.gaps.binary_search_by_key(&line, |(line, _)| *line);
        at.map_or(0, |at| self.gaps[at].1)
    }

    /// How many are after those of `line`.
    fn tail_of(&self, line: usize) -> usize {
        match line + 2 == self.starts.len() {
            true => self.tail,
            false => 0,
        }
    }

    /// Whether `row` is one that is left empty.
    pub(crate) fn is_gap(&self, row: usize) -> bool {
        if row >= self.row_count() || (self.gaps.is_empty() && self.tail == 0) {
            return false;
        }
        let line = self.starts.partition_point(|start| *start <= row) - 1;
        row < self.starts[line] + self.gap(line) || row >= self.row_count() - self.tail
    }

    /// For a row that is left empty and is of no cut: the line it is before, or `None` for one
    /// after the last, and which of those of that line it is.
    pub(crate) fn place_in_gap(&self, row: usize) -> Option<(Option<usize>, usize)> {
        if !self.is_gap(row) || self.cut_at(row).is_some() {
            return None;
        }
        let tail = self.row_count() - self.tail;
        let (line, at) = match row >= tail {
            true => (self.starts.len() - 1, row - tail),
            false => {
                let line = self.starts.partition_point(|start| *start <= row) - 1;
                (line, row - self.starts[line])
            }
        };
        // Those of the cuts are the first.
        let of_cuts = |end: usize| self.cuts.partition_point(|it| *it < end);
        let cuts = of_cuts(line + 1) - of_cuts(line);
        Some(((row < tail).then_some(line), at - cuts))
    }

    /// Which of the cuts `row` is in the place of, if it is of one.
    pub(crate) fn cut_at(&self, row: usize) -> Option<usize> {
        if self.cuts.is_empty() || !self.is_gap(row) {
            return None;
        }
        let lines = self.starts.len() - 1;
        let tail = self.row_count() - self.tail;
        let (line, at) = match row >= tail {
            true => (lines, row - tail),
            false => {
                let line = self.starts.partition_point(|start| *start <= row) - 1;
                (line, row - self.starts[line])
            }
        };
        let first = self.cuts.partition_point(|it| *it < line);
        let cut = self.cuts.get(first + at).filter(|it| **it == line);
        cut.map(|_| first + at)
    }

    /// The rows of `line`, those that are left empty not counted.
    pub(crate) fn rows_with_texts(&self, line: usize) -> DrawnRows {
        let above = usize::from(self.has_above(line));
        let own = self.rows_of(line) + self.inserted_in(line) + usize::from(self.has_below(line));
        DrawnRows { above, own }
    }

    /// Whether `line` has a row after its own that is not of the text.
    pub(crate) fn has_below(&self, line: usize) -> bool {
        self.below.binary_search(&line).is_ok()
    }

    /// Whether `row` is the one after the rows of a line that is not of the text.
    pub(crate) fn is_below(&self, row: usize) -> bool {
        if row >= self.row_count() {
            return false;
        }
        let line = self.starts.partition_point(|start| *start <= row) - 1;
        self.has_below(line) && row + 1 + self.tail_of(line) == self.starts[line + 1]
    }

    /// Whether `row` is not of the text: [`Self::is_above`], [`Self::is_below`],
    /// [`Self::is_gap`] or [`Self::inserted_at`], which can have some of it all the same.
    pub(crate) fn is_extra(&self, row: usize) -> bool {
        let inserted = self.inserted_at(row).is_some();
        inserted || self.is_above(row) || self.is_below(row) || self.is_gap(row)
    }

    /// Whether `line` has a row before its own that is not of the text.
    fn has_above(&self, line: usize) -> bool {
        self.above.binary_search(&line).is_ok()
    }

    /// Whether `row` is one that is not of the text: the one before the rows of a line.
    pub(crate) fn is_above(&self, row: usize) -> bool {
        if row >= self.row_count() {
            return false;
        }
        let line = self.starts.partition_point(|start| *start <= row) - 1;
        self.has_above(line) && row == self.starts[line] + self.gap(line)
    }

    /// How many rows the whole text is.
    pub(crate) fn row_count(&self) -> usize {
        self.starts[self.starts.len() - 1]
    }

    /// The row `line` begins at: the first of its text. A line the text does not have is
    /// its last. For a hidden line it is the row of what comes after it.
    pub(crate) fn first_row(&self, line: usize) -> usize {
        let line = line.min(self.starts.len() - 2);
        self.starts[line] + self.gap(line) + usize::from(self.has_above(line))
    }

    /// The rows of `lines`, with the gaps before the first and after the last.
    pub(crate) fn of_block(&self, lines: &Range<usize>) -> Range<usize> {
        let (count, all) = (self.starts.len() - 1, self.row_count());
        let start = match lines.start < count {
            true => self.starts[lines.start],
            false => all - self.tail,
        };
        let end = match lines.end < count {
            true => self.starts[lines.end] + self.gap(lines.end),
            false => all,
        };
        start..end
    }

    /// How many rows the text of `line` is, those of a suggestion not counted.
    pub(crate) fn rows_of(&self, line: usize) -> usize {
        let line = line.min(self.starts.len() - 2);
        let extra = usize::from(self.has_above(line)) + usize::from(self.has_below(line));
        let extra = extra + self.gap(line) + self.tail_of(line) + self.inserted_in(line);
        self.starts[line + 1] - self.starts[line] - extra
    }

    /// The last line that is drawn before `row`; the first of all if there is none.
    pub(crate) fn line_before(&self, row: usize) -> usize {
        let before = self.starts.partition_point(|start| *start < row);
        before.saturating_sub(1)
    }

    /// The line `row` is of, and which of the line's rows it is, the first being 0. A row
    /// the text does not have is its last. The row before a line that is not of the text
    /// ([`Self::is_above`]) counts as the line's first; those after ([`Self::is_below`],
    /// [`Self::inserted_at`]) are more than the line has. Those after the last line are of the last that is
    /// drawn.
    pub(crate) fn line_at(&self, row: usize) -> (usize, usize) {
        let row = row.min(self.row_count() - 1);
        let tail = self.row_count() - self.tail;
        let line = match row < tail {
            true => self.starts.partition_point(|start| *start <= row) - 1,
            false => self.line_before(tail),
        };
        let of_line = row - self.starts[line];
        (
            line,
            of_line.saturating_sub(self.gap(line) + usize::from(self.has_above(line))),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The rows `line` is drawn in.
    fn rows(line: &str, width: usize) -> Vec<&str> {
        let breaks = line_breaks(line, width, 4);
        (0..=breaks.len())
            .map(|row| &line[columns_of_row(&breaks, line.len(), row)])
            .collect()
    }

    /// The rows `line` is drawn in with `insets` in it.
    fn rows_with<'a>(line: &'a str, width: usize, insets: &[(usize, usize)]) -> Vec<&'a str> {
        let breaks = line_breaks_with(line, width, 4, insets);
        (0..=breaks.len())
            .map(|row| &line[columns_of_row(&breaks, line.len(), row)])
            .collect()
    }

    #[test]
    fn texts_put_inside_a_line_are_counted_and_never_broken() {
        // Twelve cells that fit, until eight more are put before the ` =`: they go to the
        // next row with the word they are after, as one longer word would.
        assert_eq!(rows("let x = one;", 12), ["let x = one;"]);
        let rows = rows_with("let x = one;", 12, &[(5, 8)]);
        assert_eq!(rows, ["let ", "x = ", "one;"]);
        // With no white space to break at, the row ends where the text is put.
        assert_eq!(rows_with("abcdefgh", 6, &[(4, 4)]), ["abcd", "ef", "gh"]);
        // Two at one place are as one.
        let together = rows_with("abcdefgh", 6, &[(4, 1), (4, 3)]);
        assert_eq!(together, ["abcd", "ef", "gh"]);
        assert_eq!(
            rows_with("abcdefgh", 6, &[(4, 1), (5, 1)]),
            ["abcde", "fgh"]
        );
        // After the last character it has a row of its own if there is no room.
        assert_eq!(rows_with("abcd", 6, &[(4, 2)]), ["abcd"]);
        assert_eq!(rows_with("abcd", 4, &[(4, 2)]), ["abcd", ""]);
        // Wider than a row, it begins one and is cut there: nothing can be done.
        assert_eq!(rows_with("ab cd", 4, &[(3, 10)]), ["ab ", "c", "d"]);
        assert_eq!(rows_with("abcd", 4, &[(0, 10)]), ["a", "bcd"]);

        // A short line is not read to know it is one row, unless what is put in it
        // makes it long.
        let buffer = Buffer::from("let x = one;\nab");
        assert_eq!(rows_of_line(&buffer, 0, 16, 4, &[(5, 8)]), 2);
        assert_eq!(rows_of_line(&buffer, 0, 80, 4, &[(5, 8)]), 1);
        assert_eq!(rows_of_line(&buffer, 1, 12, 4, &[(1, 3), (2, 2)]), 1);
        assert_eq!(rows_of_line(&buffer, 1, 12, 4, &[(1, 30)]), 2);
        assert_eq!(cells_of(": 数"), 4);
    }

    #[test]
    fn a_line_that_fits_is_one_row() {
        assert_eq!(rows("", 10), [""]);
        assert_eq!(rows("0123456789", 10), ["0123456789"]);
        // White space is a character as any other: one that does not fit is in the next row,
        // where a cursor after it can be seen.
        assert_eq!(rows("0123456789 ", 10), ["0123456789", " "]);
        assert_eq!(rows("one two ", 8), ["one two "]);
    }

    #[test]
    fn a_line_breaks_after_the_last_space_that_fits() {
        assert_eq!(rows("one two three", 8), ["one two ", "three"]);
        assert_eq!(rows("one two three", 7), ["one ", "two ", "three"]);
        assert_eq!(rows("ab cdefg", 5), ["ab ", "cdefg"]);
        // The spaces between words stay together where they fit.
        assert_eq!(rows("one   two", 6), ["one   ", "two"]);
    }

    #[test]
    fn a_word_longer_than_a_row_breaks_inside() {
        assert_eq!(rows("abcdefghij", 4), ["abcd", "efgh", "ij"]);
        assert_eq!(rows("a bcdefghij k", 4), ["a ", "bcde", "fghi", "j k"]);
        // Never a row of nothing, however narrow.
        assert_eq!(rows("abc", 0), ["a", "b", "c"]);
        assert_eq!(rows("日本", 1), ["日", "本"]);
    }

    #[test]
    fn tabs_and_wide_characters_count_for_the_cells_they_take() {
        // A tab goes to the next stop of four: `a` and three cells, then `b`.
        assert_eq!(rows("a\tb", 4), ["a\t", "b"]);
        assert_eq!(rows("a\tb", 5), ["a\tb"]);
        // Two cells each.
        assert_eq!(rows("日本語", 4), ["日本", "語"]);
        assert_eq!(rows("日本語", 5), ["日本", "語"]);
        // An accent that combines takes none: five letters in five cells.
        assert_eq!(rows("cafe\u{301}s", 5), ["cafe\u{301}s"]);
        // A wide character that does not fit after the word carried with it.
        assert_eq!(rows("a bc日", 3), ["a ", "bc", "日"]);
    }

    #[test]
    fn rows_are_left_empty_before_lines_and_after_the_last() {
        // The second line wraps and has texts before and after it, the third is hidden, as
        // the last is.
        let rows = WrapMap::of_rows([1, 2, 1, 1, 1].into_iter(), &[2..3, 4..5], &[1], &[1]);
        let gaps = [(0, 1), (1, 2), (2, 5), (3, 1), (4, 5)];
        let rows = rows.with_gaps(&gaps, 2);
        // The empty rows of a hidden line are not there, but those at the end are.
        let is_gap = |row: usize| rows.is_gap(row);
        let empty: Vec<usize> = (0..rows.row_count()).filter(|it| is_gap(*it)).collect();
        assert_eq!(empty, [0, 2, 3, 8, 10, 11]);
        assert_eq!(rows.row_count(), 12);
        assert!(rows.is_above(4) && rows.is_below(7) && !rows.is_above(3));
        let firsts = [0, 1, 3].map(|line| rows.first_row(line));
        assert_eq!(firsts, [1, 5, 9]);
        for (line, first) in [(0, 1), (1, 5), (3, 9)] {
            assert_eq!(rows.line_at(first), (line, 0));
        }
        assert_eq!(rows.line_at(6), (1, 1));
        let own = |line: usize| {
            let rows = rows.rows_with_texts(line);
            (rows.above, rows.own)
        };
        assert_eq!([0, 1, 2, 3].map(own), [(0, 1), (1, 3), (0, 0), (0, 1)]);
    }

    #[test]
    fn hidden_lines_have_no_row() {
        // Six lines, the second of three rows; lines 1 and 2 hidden, and the last.
        let buffer = Buffer::from("a\none two three\nc\nd\ne\nf");
        let map = WrapMap::new(&buffer, 7, 4, &[1..3, 5..6], &[]);
        assert_eq!(map.row_count(), 3);
        let rows: Vec<usize> = (0..6).map(|line| map.rows_of(line)).collect();
        assert_eq!(rows, [1, 0, 0, 1, 1, 0]);
        // A hidden line begins where what is after it does.
        let first: Vec<usize> = (0..6).map(|line| map.first_row(line)).collect();
        assert_eq!(first, [0, 1, 1, 1, 2, 3]);
        // A row is never of a hidden line.
        let lines: Vec<(usize, usize)> = (0..4).map(|row| map.line_at(row)).collect();
        assert_eq!(lines, [(0, 0), (3, 0), (4, 0), (4, 0)]);
        let plain = WrapMap::unwrapped(6, &[1..3, 5..6], &[]);
        assert_eq!((plain.row_count(), plain.line_at(1)), (3, (3, 0)));
    }

    #[test]
    fn cells_are_counted_and_found_from_any_column() {
        // `a`, a tab to the fourth cell, a wide character, `b`.
        let line = "a\t日b";
        assert_eq!(cells_between(line, 0, line.len(), 4), 7);
        assert_eq!(cells_between(line, 1, 2, 4), 3);
        assert_eq!(cells_between(line, 2, 2, 4), 0);
        let columns: Vec<usize> = (0..8)
            .map(|cells| column_at_cells(line, 0, cells, 4))
            .collect();
        assert_eq!(columns, [0, 1, 1, 1, 2, 2, 5, 6]);
        assert_eq!(column_at_cells(line, 2, 2, 4), 5);
        assert_eq!(column_at_cells(line, 5, 9, 4), 6);
    }

    #[test]
    fn a_column_is_in_the_row_that_begins_at_or_before_it() {
        let line = "one two three";
        let breaks = line_breaks(line, 7, 4);
        assert_eq!(breaks, [4, 8]);
        let rows: Vec<usize> = [0, 3, 4, 7, 8, 13, 99]
            .iter()
            .map(|column| row_of_column(&breaks, *column))
            .collect();
        assert_eq!(rows, [0, 0, 1, 1, 2, 2, 2]);
        assert_eq!(columns_of_row(&breaks, line.len(), 1), 4..8);
        assert_eq!(columns_of_row(&breaks, line.len(), 9), 8..13);
        assert_eq!(columns_of_row(&[], 5, 0), 0..5);
    }

    #[test]
    fn a_line_can_have_a_row_after_its_own_that_is_not_of_the_text() {
        // Lines of 1, 2 and 1 rows; a row above the second, and one after the first, the
        // second and a hidden one, which has none.
        let rows = [1, 2, 1, 1].into_iter();
        let hidden: Vec<Range<usize>> = std::iter::once(3..4).collect();
        let map = WrapMap::of_rows(rows, &hidden, &[1], &[0, 1, 3]);
        assert_eq!(map.row_count(), 7);
        let extra: Vec<(bool, bool)> = (0..8)
            .map(|row| (map.is_above(row), map.is_below(row)))
            .collect();
        let (no, above, below) = ((false, false), (true, false), (false, true));
        assert_eq!(extra, [no, below, above, no, no, below, no, no]);
        assert!((0..7).all(|row| map.is_extra(row) == [1, 2, 5].contains(&row)));
        // The rows of the text are counted without them, and begin after the one above.
        let of: Vec<usize> = (0..4).map(|line| map.rows_of(line)).collect();
        assert_eq!(of, [1, 2, 1, 0]);
        let first: Vec<usize> = (0..4).map(|line| map.first_row(line)).collect();
        assert_eq!(first, [0, 3, 6, 7]);
        assert!(map.has_below(1) && !map.has_below(2) && !map.has_below(3));
        // The row after a line is of that line, one more than it has.
        assert_eq!(
            (map.line_at(1), map.line_at(5), map.line_at(6)),
            ((0, 1), (1, 2), (2, 0))
        );
    }

    #[test]
    fn the_rows_of_a_text_are_counted_and_found() {
        let buffer = Buffer::from("short\none two three\n\n\tx");
        let map = WrapMap::new(&buffer, 7, 4, &[], &[]);
        // 1, 3, 1 and 1 rows.
        assert_eq!(map.row_count(), 6);
        let first: Vec<usize> = (0..5).map(|line| map.first_row(line)).collect();
        assert_eq!(first, [0, 1, 4, 5, 5]);
        assert_eq!((map.rows_of(1), map.rows_of(2), map.rows_of(9)), (3, 1, 1));
        let lines: Vec<(usize, usize)> = (0..7).map(|row| map.line_at(row)).collect();
        assert_eq!(
            lines,
            [(0, 0), (1, 0), (1, 1), (1, 2), (2, 0), (3, 0), (3, 0)]
        );

        // A tab makes a short line long.
        assert_eq!(WrapMap::new(&buffer, 4, 4, &[], &[]).rows_of(3), 2);
        // Not wrapped, a row is a line; no text is one empty line.
        let plain = WrapMap::unwrapped(buffer.line_count(), &[], &[]);
        assert_eq!((plain.row_count(), plain.line_at(2)), (4, (2, 0)));
        assert_eq!(WrapMap::unwrapped(0, &[], &[]).row_count(), 1);
        assert_eq!(
            WrapMap::new(&Buffer::from(""), 80, 4, &[], &[]).row_count(),
            1
        );
    }

    #[test]
    fn a_line_can_have_a_row_before_its_own_that_is_not_of_the_text() {
        // Four lines; the third is two rows wide, the second is hidden.
        let buffer = Buffer::from("a\nb\none two three\nd");
        let hidden = std::iter::once(1..2).collect::<Vec<_>>();
        let map = WrapMap::new(&buffer, 8, 4, &hidden, &[0, 1, 2]);
        // Rows: above a, a, above the third, its two rows, d. A hidden line has none.
        assert_eq!(map.row_count(), 6);
        let above: Vec<bool> = (0..7).map(|row| map.is_above(row)).collect();
        assert_eq!(above, [true, false, true, false, false, false, false]);
        // The rows of a line are those of its text.
        assert_eq!((map.first_row(0), map.rows_of(0)), (1, 1));
        assert_eq!((map.first_row(1), map.rows_of(1)), (2, 0));
        assert_eq!((map.first_row(2), map.rows_of(2)), (3, 2));
        assert_eq!((map.first_row(3), map.rows_of(3)), (5, 1));
        // And the row before a line counts as its first.
        let lines: Vec<_> = (0..6).map(|row| map.line_at(row)).collect();
        assert_eq!(lines, [(0, 0), (0, 0), (2, 0), (2, 0), (2, 1), (3, 0)]);

        let plain = WrapMap::unwrapped(3, &[], &[2, 9]);
        assert_eq!(plain.row_count(), 4);
        assert_eq!((plain.first_row(2), plain.is_above(2)), (3, true));
    }

    #[test]
    fn the_rows_of_a_suggestion_are_among_those_of_its_line() {
        // The second line has three rows and one for what is after it; the third is hidden.
        let lines = [1, 3, 1, 2].into_iter();
        let map = WrapMap::of_rows(lines, std::slice::from_ref(&(2..3)), &[1], &[1]);
        assert_eq!(
            (map.first_row(1), map.first_row(3), map.row_count()),
            (2, 6, 8)
        );
        // After the first of the three: the others are in its four.
        let map = map.with_inserted(1, 1, 4);
        assert_eq!(
            (map.first_row(1), map.first_row(3), map.row_count()),
            (2, 8, 10)
        );
        assert_eq!((map.rows_of(1), map.rows_with_texts(1).own), (1, 6));
        let inserted: Vec<_> = (0..11).map(|row| map.inserted_at(row)).collect();
        let (none, some) = (None, Some);
        let expected = [none, none, none, some(0), some(1), some(2), some(3)];
        assert_eq!(inserted[..7], expected);
        assert_eq!(inserted[7..], [none; 4]);
        assert!(map.is_below(7) && !map.is_below(6) && map.is_extra(6) && !map.is_extra(2));
        assert_eq!((map.line_at(6).0, map.line_at(8)), (1, (3, 0)));
    }
}
