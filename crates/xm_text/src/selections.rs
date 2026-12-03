//! Several selections at once: what multiple cursors are made of.

use crate::{Buffer, Movement, Selection};

/// The selections of an editor: one or more, never none.
///
/// They are kept in the order of the text and apart from each other. Two selections that
/// come to overlap become one, and so does a cursor that reaches another cursor or the edge
/// of a selection; two stretches of selected text that only touch stay two.
///
/// One of them is the **primary**: the one the view follows, and the one that is left when
/// the user goes back to a single cursor. It is the last one added.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selections {
    /// Sorted by position, not overlapping, not empty.
    all: Vec<Selection>,
    /// Index of the primary in `all`.
    primary: usize,
}

impl Default for Selections {
    fn default() -> Self {
        Selection::default().into()
    }
}

impl From<Selection> for Selections {
    fn from(selection: Selection) -> Self {
        Self {
            all: vec![selection],
            primary: 0,
        }
    }
}

impl Selections {
    /// A cursor at each of `offsets`, the one at index `primary` being the primary (the
    /// last one if there is no such index). `None` if there are no offsets.
    pub fn cursors(offsets: impl IntoIterator<Item = usize>, primary: usize) -> Option<Self> {
        let all: Vec<_> = offsets.into_iter().map(Selection::cursor).collect();
        let primary = primary.min(all.len().checked_sub(1)?);
        Some(Self { all, primary }.tidied())
    }

    /// How many there are: at least one.
    #[allow(clippy::len_without_is_empty)]
    pub fn len(&self) -> usize {
        self.all.len()
    }

    pub fn primary(&self) -> Selection {
        self.all[self.primary]
    }

    /// Where the primary is among them, counting from the start of the text.
    pub fn primary_index(&self) -> usize {
        self.primary
    }

    /// In the order of the text.
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = Selection> + '_ {
        self.all.iter().copied()
    }

    /// One more selection, which becomes the primary.
    pub fn add(&mut self, selection: Selection) {
        self.all.push(selection);
        self.primary = self.all.len() - 1;
        *self = std::mem::take(self).tidied();
    }

    /// Every cursor after a plain movement. See [`Selection::moved`].
    pub fn moved(&self, movement: Movement, buffer: &Buffer) -> Self {
        self.map(|selection| selection.moved(movement, buffer))
    }

    /// Every selection after a movement that extends it. See [`Selection::extended`].
    pub fn extended(&self, movement: Movement, buffer: &Buffer) -> Self {
        self.map(|selection| selection.extended(movement, buffer))
    }

    /// Each selection replaced with what `change` makes of it.
    pub fn map(&self, change: impl Fn(Selection) -> Selection) -> Self {
        Self {
            all: self.all.iter().copied().map(change).collect(),
            primary: self.primary,
        }
        .tidied()
    }

    /// Puts the selections in order and merges those that met, which is what keeps the
    /// promises of this type after any change.
    fn tidied(self) -> Self {
        let primary = self.primary;
        let mut sorted: Vec<_> = self.all.into_iter().enumerate().collect();
        sorted.sort_by_key(|(_, selection)| (selection.range().start, selection.range().end));

        let mut all: Vec<Selection> = Vec::with_capacity(sorted.len());
        let mut new_primary = 0;
        for (index, selection) in sorted {
            let is_primary = index == primary;
            match all.last_mut() {
                Some(last) if meet(last, &selection) => {
                    // The primary decides which way the merged selection points.
                    *last = if is_primary {
                        selection.merged(*last)
                    } else {
                        last.merged(selection)
                    };
                }
                _ => all.push(selection),
            }
            if is_primary {
                new_primary = all.len() - 1;
            }
        }
        Self {
            all,
            primary: new_primary,
        }
    }
}

/// Whether two selections, `first` starting no later than `second`, are to be one.
fn meet(first: &Selection, second: &Selection) -> bool {
    let (first, second) = (first.range(), second.range());
    second.start < first.end
        || (second.start == first.end && (first.is_empty() || second.is_empty()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ranges(selections: &Selections) -> Vec<(usize, usize)> {
        let ends = |selection: Selection| (selection.anchor(), selection.head());
        selections.iter().map(ends).collect()
    }

    #[test]
    fn selections_are_kept_in_the_order_of_the_text() {
        let mut selections = Selections::from(Selection::cursor(8));
        selections.add(Selection::new(2, 4));
        selections.add(Selection::cursor(6));
        assert_eq!(ranges(&selections), [(2, 4), (6, 6), (8, 8)]);
        // The last one added is the primary, wherever it is.
        assert_eq!(selections.primary(), Selection::cursor(6));
        assert_eq!(selections.primary_index(), 1);
        assert_eq!(selections.len(), 3);

        assert_eq!(Selections::cursors([], 0), None);
        let cursors = Selections::cursors([5, 1, 3], 0).unwrap();
        assert_eq!(ranges(&cursors), [(1, 1), (3, 3), (5, 5)]);
        assert_eq!(cursors.primary(), Selection::cursor(5));
    }

    #[test]
    fn selections_that_meet_are_merged() {
        // Overlapping.
        let mut selections = Selections::from(Selection::new(0, 5));
        selections.add(Selection::new(3, 9));
        assert_eq!(ranges(&selections), [(0, 9)]);
        // A cursor at the edge of a selection, or on another cursor.
        selections.add(Selection::cursor(9));
        selections.add(Selection::cursor(12));
        selections.add(Selection::cursor(12));
        assert_eq!(ranges(&selections), [(0, 9), (12, 12)]);
        assert_eq!(selections.primary_index(), 1);
        // Two stretches of selected text that only touch stay two.
        selections.add(Selection::new(9, 11));
        assert_eq!(ranges(&selections), [(0, 9), (9, 11), (12, 12)]);

        // The merged selection points the way the primary did.
        let mut selections = Selections::from(Selection::new(0, 5));
        selections.add(Selection::new(9, 3));
        assert_eq!(ranges(&selections), [(9, 0)]);
        let mut selections = Selections::from(Selection::new(9, 3));
        selections.add(Selection::new(0, 5));
        assert_eq!(ranges(&selections), [(0, 9)]);
    }

    #[test]
    fn selections_are_merged_after_a_movement() {
        let buffer = Buffer::from("one two\nthree\n");
        // Cursors on `one`, `two` and `three`.
        let cursors = Selections::cursors([1, 5, 10], 1).unwrap();

        let moved = cursors.moved(Movement::Right, &buffer);
        assert_eq!(ranges(&moved), [(2, 2), (6, 6), (11, 11)]);
        assert_eq!(moved.primary(), Selection::cursor(6));

        // The two on the first line end up in the same place.
        let moved = cursors.moved(Movement::LineStart, &buffer);
        assert_eq!(ranges(&moved), [(0, 0), (8, 8)]);
        assert_eq!(moved.primary_index(), 0);

        // Extending to the end of the word, then to the end of the next: each selection
        // runs into the one after it.
        let extended = cursors.extended(Movement::WordRight, &buffer);
        assert_eq!(ranges(&extended), [(1, 3), (5, 7), (10, 13)]);
        let extended = extended.extended(Movement::WordRight, &buffer);
        assert_eq!(ranges(&extended), [(1, 14)]);
        // Extending back to the start of the line: the first two meet, backwards.
        let extended = cursors.extended(Movement::LineStart, &buffer);
        assert_eq!(ranges(&extended), [(5, 0), (10, 8)]);
        assert_eq!(extended.primary_index(), 0);

        let all = cursors.moved(Movement::BufferEnd, &buffer);
        assert_eq!(ranges(&all), [(14, 14)]);
    }
}
