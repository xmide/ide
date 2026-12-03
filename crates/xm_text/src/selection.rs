use std::ops::Range;

use crate::Buffer;

/// A selected stretch of text, or a cursor when it is empty.
///
/// The **anchor** is where the selection was started and the **head** is the end that moves,
/// where the cursor is drawn. The head can be before the anchor (selecting backwards). Both
/// are byte offsets into the buffer the selection is used with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    anchor: usize,
    head: usize,
    /// The column the cursor tries to return to while moving up and down, in characters
    /// (grapheme clusters).
    /// Going down from a long line through a short one and on to another long one should not
    /// leave the cursor stuck at the short line's length. Set by the first vertical movement,
    /// forgotten by any other.
    goal_column: Option<usize>,
}

/// A way of moving the head of a selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Movement {
    /// One character back: a whole grapheme cluster, so a letter with its accent, an emoji
    /// made of several code points or a `\r\n` line ending is one step.
    Left,
    /// One character forward.
    Right,
    /// To the start of the word before the cursor.
    WordLeft,
    /// To the end of the word after the cursor.
    WordRight,
    /// To the same column on the line above; on the first line, to the start of the buffer.
    Up,
    /// To the same column on the line below; on the last line, to the end of the buffer.
    Down,
    LineStart,
    /// To the end of the line's content, before its line ending.
    LineEnd,
    BufferStart,
    BufferEnd,
}

impl Selection {
    /// An empty selection: just a cursor.
    pub fn cursor(offset: usize) -> Self {
        Self::new(offset, offset)
    }

    pub fn new(anchor: usize, head: usize) -> Self {
        Self {
            anchor,
            head,
            goal_column: None,
        }
    }

    pub fn anchor(&self) -> usize {
        self.anchor
    }

    pub fn head(&self) -> usize {
        self.head
    }

    /// Whether this is only a cursor, with nothing selected.
    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }

    /// This selection and `other` as one: all the text of both, pointing the way this one
    /// does (the way `other` does, if this one is only a cursor).
    pub(crate) fn merged(self, other: Self) -> Self {
        let backwards = if self.is_empty() {
            other.head < other.anchor
        } else {
            self.head < self.anchor
        };
        let start = self.range().start.min(other.range().start);
        let end = self.range().end.max(other.range().end);
        let (anchor, head) = if backwards {
            (end, start)
        } else {
            (start, end)
        };
        Self {
            anchor,
            head,
            goal_column: self.goal_column,
        }
    }

    /// The selected text as a range, whichever way it was selected.
    pub fn range(&self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }

    /// The word at `offset`, which is what a double click selects: the run of characters of
    /// the same kind (letters, punctuation or spaces) around the character after `offset`,
    /// without leaving the line. At the end of a line it is the word that ends there; on an
    /// empty line, just a cursor.
    pub fn word_at(offset: usize, buffer: &Buffer) -> Self {
        let offset = buffer.clip_offset(offset);
        let line = buffer.line_bounds(buffer.line_of(offset));
        let clicked = if offset < line.end {
            buffer.chars_after(offset).next()
        } else if offset > line.start {
            buffer.chars_before(offset).next()
        } else {
            None
        };
        let Some(clicked) = clicked.map(kind) else {
            return Self::cursor(offset);
        };
        // Bytes covered by the characters of that kind, going one way from the offset.
        let run = |chars: &mut dyn Iterator<Item = char>| -> usize {
            chars
                .take_while(|c| kind(*c) == clicked)
                .map(char::len_utf8)
                .sum()
        };
        let before = run(&mut buffer.chars_before(offset));
        let after = run(&mut buffer.chars_after(offset));
        // Line endings count as spaces, so a run of spaces could go past the line.
        let start = (offset - before).max(line.start);
        let end = (offset + after).min(line.end);
        // A run can end between a letter and its accent, which is not a letter: the word
        // takes the whole cluster.
        let whole = |offset| offset == buffer.clip_offset(offset);
        Self::new(
            buffer.clip_offset(start),
            if whole(end) {
                end
            } else {
                buffer.next_offset(end)
            },
        )
    }

    /// The whole line `offset` is on, with its line ending, which is what a triple click
    /// selects. The head is at the start of the next line.
    pub fn line_at(offset: usize, buffer: &Buffer) -> Self {
        let line = buffer.line_of(offset);
        let end = if line + 1 < buffer.line_count() {
            buffer.line_bounds(line + 1).start
        } else {
            buffer.line_bounds(line).end
        };
        Self::new(buffer.line_bounds(line).start, end)
    }

    /// The cursor after a plain movement (an arrow key without shift): nothing stays
    /// selected.
    ///
    /// If something was selected, left and right do not move from the head: they put the
    /// cursor at that edge of what was selected, as every editor does.
    pub fn moved(self, movement: Movement, buffer: &Buffer) -> Self {
        if !self.is_empty() {
            match movement {
                Movement::Left => return Self::cursor(buffer.clip_offset(self.range().start)),
                Movement::Right => return Self::cursor(buffer.clip_offset(self.range().end)),
                _ => {}
            }
        }
        let (head, goal_column) = self.target(movement, buffer);
        Self {
            anchor: head,
            head,
            goal_column,
        }
    }

    /// The selection after a movement that extends it (an arrow key with shift): the anchor
    /// stays and the head moves.
    pub fn extended(self, movement: Movement, buffer: &Buffer) -> Self {
        let (head, goal_column) = self.target(movement, buffer);
        Self {
            anchor: buffer.clip_offset(self.anchor),
            head,
            goal_column,
        }
    }

    /// Where the head goes, and the goal column to remember afterwards.
    fn target(self, movement: Movement, buffer: &Buffer) -> (usize, Option<usize>) {
        // The selection may be older than the last edit of the buffer; start from somewhere
        // valid whatever happened.
        let head = buffer.clip_offset(self.head);
        let line = buffer.line_of(head);
        let offset = match movement {
            Movement::Left => buffer.prev_offset(head),
            Movement::Right => buffer.next_offset(head),
            Movement::WordLeft => word_start_before(buffer, head),
            Movement::WordRight => word_end_after(buffer, head),
            Movement::LineStart => buffer.line_bounds(line).start,
            Movement::LineEnd => buffer.line_bounds(line).end,
            Movement::BufferStart => 0,
            Movement::BufferEnd => buffer.len(),
            Movement::Up | Movement::Down => {
                let goal = self
                    .goal_column
                    .unwrap_or_else(|| column_of(buffer, line, head));
                let offset = match movement {
                    Movement::Up if line == 0 => 0,
                    Movement::Up => offset_at_column(buffer, line - 1, goal),
                    _ if line + 1 == buffer.line_count() => buffer.len(),
                    _ => offset_at_column(buffer, line + 1, goal),
                };
                return (offset, Some(goal));
            }
        };
        (offset, None)
    }
}

/// How many characters (grapheme clusters) are before `offset` on its line.
fn column_of(buffer: &Buffer, line: usize, offset: usize) -> usize {
    let mut at = buffer.line_bounds(line).start;
    let mut column = 0;
    while at < offset {
        at = buffer.next_offset(at);
        column += 1;
    }
    column
}

/// The offset `column` characters (grapheme clusters) into a line, or the end of the line
/// if it is shorter.
fn offset_at_column(buffer: &Buffer, line: usize, column: usize) -> usize {
    let bounds = buffer.line_bounds(line);
    let mut offset = bounds.start;
    for _ in 0..column {
        if offset >= bounds.end {
            break;
        }
        offset = buffer.next_offset(offset);
    }
    offset
}

/// What a character is for word movement. A word is a run of characters of the same kind,
/// so `foo.bar()` is `foo`, `.`, `bar`, `()`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum CharKind {
    /// Spaces, tabs and line endings: skipped, never a word.
    Space,
    /// Letters, digits and `_`.
    Word,
    Punctuation,
}

fn kind(c: char) -> CharKind {
    if c.is_whitespace() {
        CharKind::Space
    } else if c.is_alphanumeric() || c == '_' {
        CharKind::Word
    } else {
        CharKind::Punctuation
    }
}

/// Where skipping spaces and then one word from `offset` ends, forward or backward. It goes
/// one grapheme cluster at a time, and a cluster is of the kind of its first character: an
/// accent goes with its letter, and a `\r\n` is a space.
fn word_edge(buffer: &Buffer, mut offset: usize, forward: bool) -> usize {
    let mut word = None;
    loop {
        let next = match forward {
            true => buffer.next_offset(offset),
            false => buffer.prev_offset(offset),
        };
        let Some(first) = buffer.chars_after(offset.min(next)).next() else {
            return offset;
        };
        match (kind(first), word) {
            // The end of the buffer that way.
            _ if next == offset => return offset,
            (CharKind::Space, None) => {}
            (CharKind::Space, Some(_)) => return offset,
            (this, None) => word = Some(this),
            (this, Some(started)) if this != started => return offset,
            _ => {}
        }
        offset = next;
    }
}

fn word_end_after(buffer: &Buffer, offset: usize) -> usize {
    word_edge(buffer, offset, true)
}

fn word_start_before(buffer: &Buffer, offset: usize) -> usize {
    word_edge(buffer, offset, false)
}

#[cfg(test)]
mod tests {
    use super::Movement::*;
    use super::*;

    #[test]
    fn word_at_selects_the_run_under_the_offset() {
        let buffer = Buffer::from("foo.bér  baz\n\nend");
        //                         0  34   8 10   14 15
        let word = |offset| Selection::word_at(offset, &buffer).range();
        assert_eq!(word(0), 0..3);
        assert_eq!(word(2), 0..3);
        assert_eq!(word(3), 3..4); // punctuation is a word of its own
        assert_eq!(word(4), 4..8); // é is two bytes
        assert_eq!(word(8), 8..10); // a run of spaces
        assert_eq!(word(11), 10..13);
        // At the end of a line: the word that ends there, never the line ending.
        assert_eq!(word(13), 10..13);
        assert_eq!(word(14), 14..14); // an empty line
        assert_eq!(word(18), 15..18);
    }

    #[test]
    fn line_at_selects_the_line_with_its_ending() {
        let buffer = Buffer::from("one\r\n\ntwo");
        let line = |offset| Selection::line_at(offset, &buffer);
        assert_eq!(line(2), Selection::new(0, 5));
        assert_eq!(line(5), Selection::new(5, 6));
        // The last line has no ending to include.
        assert_eq!(line(7), Selection::new(6, 9));
    }

    /// The head after applying the movements, one after the other, to a cursor at `start`.
    fn walk(text: &str, start: usize, movements: &[Movement]) -> Vec<usize> {
        let buffer = Buffer::from(text);
        let mut selection = Selection::cursor(start);
        movements
            .iter()
            .map(|movement| {
                selection = selection.moved(*movement, &buffer);
                assert!(selection.is_empty());
                assert!(buffer.is_valid_offset(selection.head()));
                selection.head()
            })
            .collect()
    }

    #[test]
    fn left_and_right_move_by_character() {
        assert_eq!(walk("abc", 1, &[Right, Right, Right]), [2, 3, 3]);
        assert_eq!(walk("abc", 2, &[Left, Left, Left]), [1, 0, 0]);
        // é is two bytes, 🙂 four; the line ending is crossed in one step.
        assert_eq!(
            walk("é🙂\r\nx", 0, &[Right, Right, Right, Right]),
            [2, 6, 8, 9]
        );
        assert_eq!(walk("é🙂\r\nx", 9, &[Left, Left, Left, Left]), [8, 6, 2, 0]);
    }

    #[test]
    fn word_movement_stops_at_word_and_punctuation_runs() {
        let text = "let foo_bar = baz.qux();";
        //          0   4       12  16 18 21
        assert_eq!(
            walk(text, 0, &[WordRight; 8]),
            [3, 11, 13, 17, 18, 21, 24, 24]
        );
        assert_eq!(
            walk(text, 24, &[WordLeft; 8]),
            [21, 18, 17, 14, 12, 4, 0, 0]
        );
    }

    #[test]
    fn word_movement_crosses_lines_and_wide_characters() {
        // "año" is 4 bytes; the blank line and the indentation are skipped.
        let text = "año\r\n\r\n\tniño";
        assert_eq!(
            walk(text, 0, &[WordRight, WordRight, WordRight]),
            [4, 14, 14]
        );
        assert_eq!(walk(text, 14, &[WordLeft, WordLeft, WordLeft]), [9, 0, 0]);
        // Only spaces left: go to the edge of the buffer.
        assert_eq!(walk("a  \n ", 1, &[WordRight]), [5]);
        assert_eq!(walk(" \n a", 3, &[WordLeft]), [0]);
    }

    #[test]
    fn a_grapheme_cluster_is_one_character() {
        // e + combining accent: 0..3, a family of three joined emoji: 3..21, x: 21..22.
        let text = "e\u{301}👨\u{200d}👩\u{200d}👧x";
        let there_and_back = [Right, Right, Right, Left, Left, Left];
        assert_eq!(walk(text, 0, &there_and_back), [3, 21, 22, 21, 3, 0]);
        // A cursor that an edit left inside a cluster moves from the start of the cluster.
        assert_eq!(walk(text, 10, &[Right]), [21]);
        assert_eq!(walk(text, 10, &[Left]), [0]);

        // Up and down count clusters: after `e◌́` (0..3) and a hand with a skin tone
        // (3..11) the cursor is in column 2, which on the next line is after `ab`.
        let text = "e\u{301}👋🏽cd\nabcd";
        assert_eq!(walk(text, 11, &[Down, Up]), [16, 11]);
        assert_eq!(walk(text, 15, &[Up, Down]), [3, 15]);

        // An accent belongs to the word of its letter: `cafe◌́` is 0..6.
        let text = "cafe\u{301} ok";
        let words = [WordRight, WordRight, WordLeft, WordLeft];
        assert_eq!(walk(text, 0, &words), [6, 9, 7, 0]);
        let buffer = Buffer::from(text);
        assert_eq!(Selection::word_at(1, &buffer).range(), 0..6);
    }

    #[test]
    fn line_and_buffer_edges() {
        let text = "one\r\ntwo three\nfour";
        assert_eq!(walk(text, 8, &[LineStart, LineStart]), [5, 5]);
        // The end of a line is before its line ending.
        assert_eq!(walk(text, 1, &[LineEnd, LineEnd]), [3, 3]);
        assert_eq!(walk(text, 8, &[LineEnd]), [14]);
        assert_eq!(walk(text, 8, &[BufferStart, BufferStart]), [0, 0]);
        assert_eq!(walk(text, 8, &[BufferEnd, BufferEnd]), [19, 19]);
        // The last line has no ending; an empty buffer has nowhere to go.
        assert_eq!(walk(text, 15, &[LineEnd, LineStart]), [19, 15]);
        let all = [
            Left, Right, WordLeft, WordRight, Up, Down, LineStart, LineEnd,
        ];
        assert_eq!(walk("", 0, &all), [0; 8]);
    }

    #[test]
    fn up_and_down_keep_the_column() {
        let text = "abcdef\nabcdef\nabcdef";
        assert_eq!(walk(text, 3, &[Down, Down]), [10, 17]);
        assert_eq!(walk(text, 17, &[Up, Up]), [10, 3]);
        // The column is counted in characters: under the 3rd character, not the 3rd byte.
        assert_eq!(walk("ééééé\nabcde", 6, &[Down]), [14]);
        assert_eq!(walk("abcde\nééééé", 3, &[Down]), [12]);
    }

    #[test]
    fn up_and_down_remember_the_goal_column_across_short_lines() {
        let text = "a long line\nab\n\nanother long line";
        //          0           12  15 16
        assert_eq!(walk(text, 8, &[Down, Down, Down]), [14, 15, 24]);
        assert_eq!(walk(text, 24, &[Up, Up, Up]), [15, 14, 8]);
        // Any other movement forgets it: the cursor now belongs to the short line.
        assert_eq!(walk(text, 8, &[Down, Left, Down, Down]), [14, 13, 15, 17]);
    }

    #[test]
    fn up_on_the_first_line_and_down_on_the_last_go_to_the_buffer_edges() {
        let text = "first\nlast";
        assert_eq!(walk(text, 3, &[Up, Up]), [0, 0]);
        assert_eq!(walk(text, 7, &[Down, Down]), [10, 10]);
        // The goal column survives the trip to the edge.
        assert_eq!(walk(text, 3, &[Up, Down]), [0, 9]);
    }

    #[test]
    fn extending_keeps_the_anchor() {
        let buffer = Buffer::from("one two\nthree four");
        let all = [
            (Left, 4),
            (Right, 6),
            (WordLeft, 4),
            (WordRight, 7),
            (Up, 0),
            (Down, 13),
            (LineStart, 0),
            (LineEnd, 7),
            (BufferStart, 0),
            (BufferEnd, 18),
        ];
        for (movement, head) in all {
            let selection = Selection::cursor(5).extended(movement, &buffer);
            assert_eq!(
                (selection.anchor(), selection.head()),
                (5, head),
                "{movement:?}"
            );
        }
        // Backwards selections report an ordered range; the goal column works when extending.
        let selection = Selection::cursor(5).extended(WordLeft, &buffer);
        assert_eq!(selection.range(), 4..5);
        let selection = Selection::cursor(14)
            .extended(Up, &buffer)
            .extended(Down, &buffer);
        assert_eq!((selection.anchor(), selection.head()), (14, 14));
    }

    #[test]
    fn plain_movement_collapses_a_selection() {
        let buffer = Buffer::from("one two three");
        // Left and right go to the edges of what was selected, whichever way it was made.
        for selection in [Selection::new(4, 7), Selection::new(7, 4)] {
            assert_eq!(selection.moved(Left, &buffer), Selection::cursor(4));
            assert_eq!(selection.moved(Right, &buffer), Selection::cursor(7));
        }
        // Everything else moves from the head.
        let moved = Selection::new(4, 7).moved(WordRight, &buffer);
        assert_eq!((moved.anchor(), moved.head()), (13, 13));
    }

    #[test]
    fn a_selection_that_no_longer_fits_the_buffer_is_brought_back_in() {
        // "é\r\n": offset 1 is inside é, offset 3 between \r and \n, 99 past the end.
        let buffer = Buffer::from("é\r\n");
        assert_eq!(Selection::cursor(1).moved(Right, &buffer).head(), 2);
        assert_eq!(Selection::cursor(3).moved(Right, &buffer).head(), 4);
        assert_eq!(Selection::cursor(99).moved(Left, &buffer).head(), 2);
        let selection = Selection::new(99, 3).extended(LineStart, &buffer);
        assert_eq!((selection.anchor(), selection.head()), (4, 0));
    }
}
