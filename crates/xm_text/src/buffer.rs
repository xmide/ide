use std::fmt;
use std::ops::Range;

use ropey::Rope;

use crate::grapheme;

/// A position as a line and a column, both starting at zero.
///
/// The column counts UTF-8 bytes from the start of the line, not characters: on the line
/// `é!`, the `!` is at column 2.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Point {
    pub line: usize,
    pub column: usize,
}

impl Point {
    pub fn new(line: usize, column: usize) -> Self {
        Self { line, column }
    }
}

/// Why a position or a range was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PositionError {
    /// The offset is past the end of the buffer.
    OffsetOutOfBounds { offset: usize, len: usize },
    /// The offset is inside a multi-byte character or inside a `\r\n` pair.
    NotABoundary { offset: usize },
    /// The line does not exist.
    LineOutOfBounds { line: usize, line_count: usize },
    /// The column is past the end of the line's content.
    ColumnOutOfBounds { point: Point, line_len: usize },
    /// The range ends before it starts.
    ReversedRange { start: usize, end: usize },
    /// Of several ranges edited at once, one starts before the one before it ends.
    RangesOutOfOrder { end: usize, start: usize },
}

impl fmt::Display for PositionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::OffsetOutOfBounds { offset, len } => {
                write!(
                    f,
                    "offset {offset} is past the end of the buffer ({len} bytes)"
                )
            }
            Self::NotABoundary { offset } => {
                write!(f, "offset {offset} is inside a character or a line ending")
            }
            Self::LineOutOfBounds { line, line_count } => {
                write!(f, "line {line} does not exist ({line_count} lines)")
            }
            Self::ColumnOutOfBounds { point, line_len } => write!(
                f,
                "column {} is past the end of line {} ({line_len} bytes)",
                point.column, point.line
            ),
            Self::ReversedRange { start, end } => {
                write!(f, "range {start}..{end} ends before it starts")
            }
            Self::RangesOutOfOrder { end, start } => write!(
                f,
                "a range starts at {start}, before the previous one ends at {end}"
            ),
        }
    }
}

impl std::error::Error for PositionError {}

/// Editable text.
///
/// The text is stored in a rope (the `ropey` crate): a tree of small chunks, so inserting or
/// deleting in the middle of a large file costs about the same as at the end, and finding a
/// line by number does not scan the file.
///
/// Cloning is cheap: the copy shares its chunks with the original until one of them is
/// edited. Two buffers are equal when they hold the same text; lengths are compared first, so
/// buffers of different sizes are told apart without reading them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Buffer {
    rope: Rope,
}

impl From<&str> for Buffer {
    fn from(text: &str) -> Self {
        Self {
            rope: Rope::from_str(text),
        }
    }
}

impl Buffer {
    /// An empty buffer.
    pub fn new() -> Self {
        Self::default()
    }

    /// Length of the text in bytes.
    pub fn len(&self) -> usize {
        self.rope.len_bytes()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The whole text as one string. Copies everything: meant for saving and for tests, not
    /// for drawing.
    pub fn text(&self) -> String {
        self.rope.to_string()
    }

    /// Number of lines, always at least 1. `"a\nb"` has two lines and so does `"a\n"`, whose
    /// second line is empty.
    pub fn line_count(&self) -> usize {
        self.rope.len_lines()
    }

    /// Length in bytes of a line's content, without its line ending.
    pub fn line_len(&self, line: usize) -> Result<usize, PositionError> {
        self.check_line(line)?;
        let slice = self.rope.line(line);
        let with_ending = slice.len_bytes();
        let last = |back: usize| (with_ending >= back).then(|| slice.byte(with_ending - back));
        let ending_len = match (last(2), last(1)) {
            (Some(b'\r'), Some(b'\n')) => 2,
            (_, Some(b'\n' | b'\r')) => 1,
            _ => 0,
        };
        Ok(with_ending - ending_len)
    }

    /// The content of a line, without its line ending.
    pub fn line_text(&self, line: usize) -> Result<String, PositionError> {
        let len = self.line_len(line)?;
        let start = self.rope.line_to_byte(line);
        Ok(self.rope.byte_slice(start..start + len).to_string())
    }

    /// Whether a cursor can be at `offset`. See the crate documentation.
    pub fn is_valid_offset(&self, offset: usize) -> bool {
        self.check_offset(offset).is_ok()
    }

    /// Replaces the text in `range` (byte offsets) with `new_text`.
    ///
    /// This is the only way the text changes. An empty range inserts, an empty `new_text`
    /// deletes. Nothing changes if the range is refused.
    pub fn edit(&mut self, range: Range<usize>, new_text: &str) -> Result<(), PositionError> {
        if range.start > range.end {
            return Err(PositionError::ReversedRange {
                start: range.start,
                end: range.end,
            });
        }
        self.check_offset(range.start)?;
        self.check_offset(range.end)?;

        // The rope addresses characters, not bytes.
        let start = self.rope.byte_to_char(range.start);
        let end = self.rope.byte_to_char(range.end);
        if start != end {
            self.rope.remove(start..end);
        }
        if !new_text.is_empty() {
            self.rope.insert(start, new_text);
        }
        Ok(())
    }

    /// The line and column of an offset.
    pub fn offset_to_point(&self, offset: usize) -> Result<Point, PositionError> {
        self.check_offset(offset)?;
        let line = self.rope.byte_to_line(offset);
        Ok(Point {
            line,
            column: offset - self.rope.line_to_byte(line),
        })
    }

    /// The offset of a line and column.
    pub fn point_to_offset(&self, point: Point) -> Result<usize, PositionError> {
        let line_len = self.line_len(point.line)?;
        if point.column > line_len {
            return Err(PositionError::ColumnOutOfBounds { point, line_len });
        }
        let offset = self.rope.line_to_byte(point.line) + point.column;
        self.check_offset(offset)?;
        Ok(offset)
    }

    fn check_line(&self, line: usize) -> Result<(), PositionError> {
        let line_count = self.line_count();
        if line < line_count {
            Ok(())
        } else {
            Err(PositionError::LineOutOfBounds { line, line_count })
        }
    }

    fn check_offset(&self, offset: usize) -> Result<(), PositionError> {
        let len = self.len();
        if offset > len {
            return Err(PositionError::OffsetOutOfBounds { offset, len });
        }
        // Going to the character containing the offset and back lands on the same offset
        // only if the offset is where a character starts.
        let on_char_boundary = self.rope.char_to_byte(self.rope.byte_to_char(offset)) == offset;
        let inside_crlf = offset > 0
            && offset < len
            && self.rope.byte(offset - 1) == b'\r'
            && self.rope.byte(offset) == b'\n';
        if on_char_boundary && !inside_crlf {
            Ok(())
        } else {
            Err(PositionError::NotABoundary { offset })
        }
    }
}

/// Stepping through the text from a position. Unlike the functions above, these never fail:
/// they accept any offset and bring it to a valid position first, which is what cursor
/// movement needs (a cursor must always end up somewhere).
impl Buffer {
    /// The place a cursor can be at `offset`, or the closest one before it: the end of the
    /// buffer for an offset past it, the start of the grapheme cluster it is inside (a
    /// multi-byte character, a letter with its accent, an emoji made of several, a `\r\n`).
    pub fn clip_offset(&self, offset: usize) -> usize {
        let offset = offset.min(self.len());
        let offset = self.rope.char_to_byte(self.rope.byte_to_char(offset));
        if grapheme::is_boundary(&self.rope, offset) {
            offset
        } else {
            grapheme::prev_boundary(&self.rope, offset)
        }
    }

    /// The position one character before `offset`, a character being a whole grapheme
    /// cluster; the start of the buffer has none, and stays. A `\r\n` is one character.
    pub fn prev_offset(&self, offset: usize) -> usize {
        grapheme::prev_boundary(&self.rope, self.clip_offset(offset))
    }

    /// The position one character after `offset`, a character being a whole grapheme
    /// cluster; the end of the buffer has none, and stays. A `\r\n` is one character.
    pub fn next_offset(&self, offset: usize) -> usize {
        grapheme::next_boundary(&self.rope, self.clip_offset(offset))
    }

    /// The text between two offsets. Both are brought to valid positions first, and a range
    /// that ends before it starts gives an empty string.
    pub fn text_in_range(&self, range: Range<usize>) -> String {
        let start = self.clip_offset(range.start);
        let end = self.clip_offset(range.end).max(start);
        self.rope.byte_slice(start..end).to_string()
    }

    /// How many characters there are between two offsets, without copying the text. These
    /// are Unicode characters, so an emoji made of several counts as several. The offsets
    /// are brought to valid positions as in [`Buffer::text_in_range`].
    pub fn char_count_in(&self, range: Range<usize>) -> usize {
        let char_at = |offset| self.rope.byte_to_char(self.clip_offset(offset));
        char_at(range.end).saturating_sub(char_at(range.start))
    }

    /// The same position counted in UTF-16 code units instead of UTF-8 bytes. Operating
    /// systems address text this way when they talk to an application about typing: `é` is
    /// two bytes but one unit, `🙂` is four bytes and two units.
    pub fn offset_to_utf16(&self, offset: usize) -> usize {
        let char_index = self.rope.byte_to_char(self.clip_offset(offset));
        self.rope.char_to_utf16_cu(char_index)
    }

    /// The offset of a position given in UTF-16 code units, brought to a valid position: the
    /// end of the buffer if it is past it, the start of the character it is inside.
    pub fn utf16_to_offset(&self, utf16_offset: usize) -> usize {
        let utf16_offset = utf16_offset.min(self.rope.len_utf16_cu());
        let char_index = self.rope.utf16_cu_to_char(utf16_offset);
        self.clip_offset(self.rope.char_to_byte(char_index))
    }

    /// The characters from `offset` to the end of the buffer.
    pub(crate) fn chars_after(&self, offset: usize) -> impl Iterator<Item = char> + '_ {
        self.rope
            .chars_at(self.rope.byte_to_char(self.clip_offset(offset)))
    }

    /// The characters before `offset`, nearest first, back to the start of the buffer.
    pub(crate) fn chars_before(&self, offset: usize) -> impl Iterator<Item = char> + '_ {
        let mut chars = self
            .rope
            .chars_at(self.rope.byte_to_char(self.clip_offset(offset)));
        std::iter::from_fn(move || chars.prev())
    }

    /// The characters of each line, with its line ending.
    pub(crate) fn lines_chars(&self) -> impl Iterator<Item = impl Iterator<Item = char>> {
        self.rope.lines().map(|line| line.chars())
    }

    /// The line `offset` is on.
    pub(crate) fn line_of(&self, offset: usize) -> usize {
        self.rope.byte_to_line(self.clip_offset(offset))
    }

    /// Where the content of a line starts and ends (before its line ending), as offsets.
    /// A line past the end is treated as the last line.
    pub(crate) fn line_bounds(&self, line: usize) -> Range<usize> {
        let line = line.min(self.line_count() - 1);
        let start = self.rope.line_to_byte(line);
        start..start + self.line_len(line).unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buffers_are_equal_when_their_text_is() {
        let original = Buffer::from("one\ntwo");
        let mut copy = original.clone();
        assert_eq!(copy, original);

        copy.edit(3..3, "!").unwrap();
        assert_ne!(copy, original);
        assert_eq!(original.text(), "one\ntwo"); // the original is untouched

        // Same text again, reached by a different route.
        copy.edit(3..4, "").unwrap();
        assert_eq!(copy, original);
    }

    fn edited(text: &str, range: Range<usize>, new_text: &str) -> String {
        let mut buffer = Buffer::from(text);
        buffer.edit(range, new_text).unwrap();
        buffer.text()
    }

    #[test]
    fn the_characters_of_a_range_are_counted() {
        let buffer = Buffer::from("aé\n🙂b");
        assert_eq!(buffer.char_count_in(0..buffer.len()), 5);
        assert_eq!(buffer.char_count_in(1..3), 1);
        assert_eq!(buffer.char_count_in(3..3), 0);
        // Past the end, and the wrong way round.
        assert_eq!(buffer.char_count_in(4..99), 2);
        assert_eq!(buffer.char_count_in(Range { start: 4, end: 1 }), 0);
    }

    #[test]
    fn clip_offset_finds_the_valid_position_at_or_before() {
        let buffer = Buffer::from("aé\r\nb");
        // 0 a, 1-2 é, 3 \r, 4 \n, 5 b, 6 end.
        let clipped: Vec<usize> = (0..=8).map(|offset| buffer.clip_offset(offset)).collect();
        assert_eq!(clipped, [0, 1, 1, 3, 3, 5, 6, 6, 6]);
        assert_eq!(Buffer::new().clip_offset(3), 0);

        // Never inside a grapheme cluster: e + accent 0..3, a flag 3..11, \r\n 11..13.
        let buffer = Buffer::from("e\u{301}🇪🇸\r\n");
        let clipped: Vec<usize> = (0..=14).map(|offset| buffer.clip_offset(offset)).collect();
        assert_eq!(clipped, [0, 0, 0, 3, 3, 3, 3, 3, 3, 3, 3, 11, 11, 13, 13]);
    }

    #[test]
    fn stepping_by_character_skips_whole_characters_and_line_endings() {
        let buffer = Buffer::from("aé\r\nb");
        let forward: Vec<usize> = [0, 1, 3, 5, 6].map(|o| buffer.next_offset(o)).into();
        assert_eq!(forward, [1, 3, 5, 6, 6]);
        let backward: Vec<usize> = [6, 5, 3, 1, 0].map(|o| buffer.prev_offset(o)).into();
        assert_eq!(backward, [5, 3, 1, 0, 0]);
        // A lone \r or \n is one character on its own.
        let buffer = Buffer::from("\r\r\n\n");
        assert_eq!(buffer.next_offset(0), 1);
        assert_eq!(buffer.next_offset(1), 3);
        assert_eq!(buffer.prev_offset(4), 3);
        assert_eq!(buffer.prev_offset(3), 1);
    }

    #[test]
    fn utf16_offsets_convert_both_ways() {
        // bytes: a 0, é 1-2, 🙂 3-6, \r 7, \n 8, end 9. UTF-16: a 0, é 1, 🙂 2-3, \r 4, \n 5.
        let buffer = Buffer::from("aé🙂\r\n");
        let to_utf16: Vec<usize> = [0, 1, 3, 7, 9].map(|o| buffer.offset_to_utf16(o)).into();
        assert_eq!(to_utf16, [0, 1, 2, 4, 6]);
        let to_offset: Vec<usize> = (0..=7).map(|u| buffer.utf16_to_offset(u)).collect();
        // Inside the 🙂 pair goes to its start; inside \r\n to its start; past the end, the end.
        assert_eq!(to_offset, [0, 1, 3, 3, 7, 7, 9, 9]);
    }

    #[test]
    fn text_in_range_copies_a_stretch_of_text() {
        let buffer = Buffer::from("one\ntwo");
        assert_eq!(buffer.text_in_range(4..7), "two");
        assert_eq!(buffer.text_in_range(2..99), "e\ntwo");
        assert_eq!(buffer.text_in_range(Range { start: 5, end: 2 }), "");
    }

    #[test]
    fn empty_buffer_has_one_empty_line() {
        let buffer = Buffer::new();
        assert!(buffer.is_empty());
        assert_eq!(buffer.len(), 0);
        assert_eq!(buffer.text(), "");
        assert_eq!(buffer.line_count(), 1);
        assert_eq!(buffer.line_text(0).unwrap(), "");
    }

    #[test]
    fn buffer_from_text_reports_length_and_lines() {
        let buffer = Buffer::from("one\ntwo\n");
        assert_eq!(buffer.len(), 8);
        assert_eq!(buffer.text(), "one\ntwo\n");
        // The final line break opens a third, empty line.
        assert_eq!(buffer.line_count(), 3);
        assert_eq!(buffer.line_text(1).unwrap(), "two");
        assert_eq!(buffer.line_text(2).unwrap(), "");
        assert_eq!(
            buffer.line_text(3),
            Err(PositionError::LineOutOfBounds {
                line: 3,
                line_count: 3
            })
        );
    }

    #[test]
    fn insert_at_start_middle_and_end() {
        assert_eq!(edited("world", 0..0, "hello "), "hello world");
        assert_eq!(edited("held", 2..2, "llo wor"), "hello world");
        assert_eq!(edited("hello", 5..5, " world"), "hello world");
        assert_eq!(edited("", 0..0, "hello"), "hello");
    }

    #[test]
    fn delete_at_start_middle_and_end() {
        assert_eq!(edited("hello world", 0..6, ""), "world");
        assert_eq!(edited("hello world", 2..9, ""), "held");
        assert_eq!(edited("hello world", 5..11, ""), "hello");
        assert_eq!(edited("hello", 0..5, ""), "");
    }

    #[test]
    fn replace_within_and_across_lines() {
        assert_eq!(edited("one two", 4..7, "2"), "one 2");
        // From the middle of the first line to the middle of the last one.
        assert_eq!(edited("one\ntwo\nthree", 2..10, "-"), "on-ree");
        // Inserting a line break splits a line.
        let mut buffer = Buffer::from("onetwo");
        buffer.edit(3..3, "\n").unwrap();
        assert_eq!(buffer.line_count(), 2);
        assert_eq!(buffer.line_text(1).unwrap(), "two");
    }

    #[test]
    fn refused_edits_leave_the_text_alone() {
        let mut buffer = Buffer::from("aé\r\nb");
        // "é" is bytes 1..3, "\r\n" is bytes 3..5, the buffer is 6 bytes long.
        let cases = [
            (0..7, PositionError::OffsetOutOfBounds { offset: 7, len: 6 }),
            (9..9, PositionError::OffsetOutOfBounds { offset: 9, len: 6 }),
            (2..3, PositionError::NotABoundary { offset: 2 }),
            (0..4, PositionError::NotABoundary { offset: 4 }),
            // Written out because `3..1` as a literal looks like a mistake to clippy.
            (
                Range { start: 3, end: 1 },
                PositionError::ReversedRange { start: 3, end: 1 },
            ),
        ];
        for (range, error) in cases {
            assert_eq!(buffer.edit(range, "x"), Err(error));
            assert_eq!(buffer.text(), "aé\r\nb");
        }
    }

    #[test]
    fn valid_offsets_skip_character_and_crlf_interiors() {
        let buffer = Buffer::from("aé\r\nb");
        let valid: Vec<usize> = (0..=7)
            .filter(|&offset| buffer.is_valid_offset(offset))
            .collect();
        assert_eq!(valid, [0, 1, 3, 5, 6]);
    }

    #[test]
    fn points_and_offsets_convert_both_ways_with_multibyte_text() {
        // Line 0: "añ" (3 bytes) + "\n"; line 1: "日本" (6 bytes) + "\n"; line 2: "z".
        let buffer = Buffer::from("añ\n日本\nz");
        let pairs = [
            (0, Point::new(0, 0)),
            (1, Point::new(0, 1)),
            (3, Point::new(0, 3)), // end of line 0, before its "\n"
            (4, Point::new(1, 0)),
            (7, Point::new(1, 3)), // between the two characters
            (10, Point::new(1, 6)),
            (11, Point::new(2, 0)),
            (12, Point::new(2, 1)), // end of the buffer
        ];
        for (offset, point) in pairs {
            assert_eq!(buffer.offset_to_point(offset), Ok(point), "offset {offset}");
            assert_eq!(buffer.point_to_offset(point), Ok(offset), "{point:?}");
        }
    }

    #[test]
    fn crlf_and_lf_files_have_the_same_lines_and_columns() {
        let lf = Buffer::from("ab\ncd\n");
        let crlf = Buffer::from("ab\r\ncd\r\n");
        assert_eq!(lf.line_count(), 3);
        assert_eq!(crlf.line_count(), 3);
        for line in 0..3 {
            assert_eq!(lf.line_text(line), crlf.line_text(line));
            assert_eq!(lf.line_len(line), crlf.line_len(line));
        }
        // Same point, different offset: the CRLF file has one more byte per line break.
        assert_eq!(lf.point_to_offset(Point::new(1, 1)), Ok(4));
        assert_eq!(crlf.point_to_offset(Point::new(1, 1)), Ok(5));
        assert_eq!(crlf.offset_to_point(5), Ok(Point::new(1, 1)));
        // Just after "ab", before the line ending, in both.
        assert_eq!(lf.offset_to_point(2), Ok(Point::new(0, 2)));
        assert_eq!(crlf.offset_to_point(2), Ok(Point::new(0, 2)));
        assert_eq!(
            crlf.offset_to_point(3),
            Err(PositionError::NotABoundary { offset: 3 })
        );
    }

    #[test]
    fn only_lf_crlf_and_cr_break_lines() {
        // A lone "\r" (old Mac files) ends a line.
        let buffer = Buffer::from("a\rb");
        assert_eq!(buffer.line_count(), 2);
        assert_eq!(buffer.line_text(0).unwrap(), "a");
        // Unicode has other line separators (here U+2028); they are ordinary characters to
        // us, as they are to language servers and other editors.
        let buffer = Buffer::from("a\u{2028}b");
        assert_eq!(buffer.line_count(), 1);
    }

    #[test]
    fn invalid_points_are_refused() {
        let buffer = Buffer::from("aé\r\nb");
        assert_eq!(
            buffer.point_to_offset(Point::new(2, 0)),
            Err(PositionError::LineOutOfBounds {
                line: 2,
                line_count: 2
            })
        );
        // The line ending is not part of the line: column 4 would be inside "\r\n".
        assert_eq!(
            buffer.point_to_offset(Point::new(0, 4)),
            Err(PositionError::ColumnOutOfBounds {
                point: Point::new(0, 4),
                line_len: 3
            })
        );
        // Column 2 is inside "é".
        assert_eq!(
            buffer.point_to_offset(Point::new(0, 2)),
            Err(PositionError::NotABoundary { offset: 2 })
        );
        assert_eq!(
            buffer.offset_to_point(7),
            Err(PositionError::OffsetOutOfBounds { offset: 7, len: 6 })
        );
    }
}
