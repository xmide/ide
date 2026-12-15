//! Undo and redo.
//!
//! A [`History`] sits next to a [`Buffer`]: edits made through [`History::edit`] are applied
//! to the buffer and remembered, so [`History::undo`] can take them back and
//! [`History::redo`] can make them again.
//!
//! What is remembered for an edit is small: where it was, the text it removed and the text
//! it put there. Undoing is the same edit the other way round.
//!
//! Several places can be edited at once ([`History::edit_all`], for multiple cursors): that
//! is one **step**, never undone by halves.
//!
//! Edits are undone in **groups**, because nobody wants to undo a word one letter at a time.
//! An edit joins the group of the edit before it when it continues it: typing right after
//! what was just typed, or deleting next to what was just deleted. Anything else starts a new
//! group, and so does whoever calls [`History::close_group`]; the editor does when the
//! cursor moves or the user pauses, which this crate cannot know about.

use std::ops::Range;

use crate::{Buffer, PositionError, Selection, Selections};

/// One change to the text: `removed` at `offset` was replaced with `inserted`.
#[derive(Debug)]
struct Edit {
    offset: usize,
    removed: String,
    inserted: String,
}

impl Edit {
    /// Whether this edit carries on what `previous` was doing, so both are one undo step.
    /// `previous_offset` is where `previous` is in the text this edit was made in.
    fn continues(&self, previous: &Edit, previous_offset: usize) -> bool {
        if !self.inserted.is_empty()
            && !self.removed.is_empty()
            && self.offset == previous_offset
            && self.removed == previous.inserted
        {
            // Retyping exactly what was just typed. This is what composing does: a dead key
            // puts `´` in the text and the next key turns it into `é`.
            true
        } else if self.removed.is_empty() {
            // Typing: right after text the previous edit put there (which may itself have
            // replaced a selection).
            !previous.inserted.is_empty()
                && self.offset == previous_offset + previous.inserted.len()
        } else if self.inserted.is_empty() && previous.inserted.is_empty() {
            // Deleting: backspace ends where the previous deletion started, delete starts
            // at the same place.
            self.offset + self.removed.len() == previous_offset || self.offset == previous_offset
        } else {
            false
        }
    }
}

/// Edits that are undone and redone together.
#[derive(Debug)]
struct Group {
    /// Which group of its history it is: see [`History::next_undo`].
    id: u64,
    /// In the order they were made. The edits of one step go from the end of the text to
    /// its start, so that none moves the place of the next: the offset of each is where it
    /// was both in the text before the step and at the moment it was made.
    edits: Vec<Edit>,
    /// How many edits, at the end of `edits`, the last step made.
    last_step: usize,
    /// The selections just before the first edit, to put back on undo.
    selections_before: Selections,
    /// The selections to show on redo, if they are not a cursor after each change.
    selections_after: Option<Selections>,
}

impl Group {
    /// The edits of the last step in the order of the text, each with where it is in the
    /// text after the step.
    fn last_step(&self) -> impl Iterator<Item = (usize, &Edit)> {
        let step = &self.edits[self.edits.len() - self.last_step..];
        let (mut inserted, mut removed) = (0, 0);
        step.iter().rev().map(move |edit| {
            let offset = edit.offset + inserted - removed;
            inserted += edit.inserted.len();
            removed += edit.removed.len();
            (offset, edit)
        })
    }

    /// Whether `step` (edits from the end of the text to its start) carries on the last
    /// step: as many edits, each continuing the one at the same place.
    fn is_continued_by(&self, step: &[Edit]) -> bool {
        step.len() == self.last_step
            && self
                .last_step()
                .zip(step.iter().rev())
                .all(|((offset, previous), edit)| edit.continues(previous, offset))
    }
}

/// The edits made to a buffer, in the order needed to undo and redo them.
///
/// It only works if every change to the buffer goes through it; an edit made behind its back
/// leaves it describing a text that no longer exists. When it notices (an undo or redo that
/// the buffer refuses), it forgets everything rather than damage the text further.
#[derive(Debug, Default)]
pub struct History {
    /// What can be undone, oldest first.
    undo: Vec<Group>,
    /// What was undone and can be redone, in the order it was undone.
    redo: Vec<Group>,
    /// Whether the next edit may join the last group of `undo`.
    group_open: bool,
    /// How many groups were started, which gives each its id.
    started: u64,
}

impl History {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Which group of edits undo would take back, if any. Every group of a history has its
    /// own number, which it keeps while it is undone and redone: whoever made an edit can
    /// tell by it whether that edit is the next to undo, or to redo.
    pub fn next_undo(&self) -> Option<u64> {
        self.undo.last().map(|group| group.id)
    }

    /// Which group of edits redo would make again, if any. See [`History::next_undo`].
    pub fn next_redo(&self) -> Option<u64> {
        self.redo.last().map(|group| group.id)
    }

    /// Replaces the text in `range` with `new_text`, like [`Buffer::edit`], and remembers
    /// it. `selection` is the selection at this moment, before the edit; undo gives it back.
    ///
    /// Nothing can be redone after a new edit. An edit that changes nothing is not
    /// remembered, and neither is one the buffer refuses.
    pub fn edit(
        &mut self,
        buffer: &mut Buffer,
        range: Range<usize>,
        new_text: &str,
        selection: Selection,
    ) -> Result<(), PositionError> {
        self.edit_all(buffer, &[(range, new_text)], selection.into())?;
        Ok(())
    }

    /// Makes several replacements at once, as one step: undo takes them all back. For
    /// multiple cursors, where `edits` has one replacement per selection.
    ///
    /// Every range is a range of the text as it is before the call, and they are given in
    /// the order of the text without overlapping. `selections` are the selections at this
    /// moment; undo gives them back.
    ///
    /// Returns a cursor after each replacement, where it is in the new text: the later
    /// ones have moved by what the earlier ones added or removed. The primary is the one
    /// at the place of the primary of `selections`.
    ///
    /// If any range is refused, nothing changes.
    pub fn edit_all(
        &mut self,
        buffer: &mut Buffer,
        edits: &[(Range<usize>, &str)],
        selections: Selections,
    ) -> Result<Selections, PositionError> {
        for pair in edits.windows(2) {
            let (end, start) = (pair[0].0.end, pair[1].0.start);
            if start < end {
                return Err(PositionError::RangesOutOfOrder { end, start });
            }
        }
        // On a copy (cloning a buffer is cheap), so that an edit that is refused leaves
        // nothing half done. From the last to the first, each range is still where it was.
        let mut edited = buffer.clone();
        let mut step = Vec::with_capacity(edits.len());
        for (range, new_text) in edits.iter().rev() {
            edited.edit(range.clone(), new_text)?;
            let edit = Edit {
                offset: range.start,
                removed: buffer.text_in_range(range.clone()),
                inserted: new_text.to_string(),
            };
            if !edit.removed.is_empty() || !edit.inserted.is_empty() {
                step.push(edit);
            }
        }
        *buffer = edited;

        let (mut inserted, mut removed) = (0, 0);
        let after = edits.iter().map(|(range, new_text)| {
            // What was removed so far was before `range.start`: this cannot go below zero.
            let cursor = range.start + inserted - removed + new_text.len();
            inserted += new_text.len();
            removed += range.len();
            cursor
        });
        let after = Selections::cursors(after, selections.primary_index());
        let after = after.unwrap_or_else(|| selections.clone());
        // A step that changes nothing is not remembered.
        if step.is_empty() {
            return Ok(after);
        }
        self.redo.clear();
        match self.undo.last_mut() {
            Some(group) if self.group_open && group.is_continued_by(&step) => {
                group.last_step = step.len();
                group.edits.append(&mut step);
                group.selections_after = None;
            }
            _ => {
                self.started += 1;
                self.undo.push(Group {
                    id: self.started,
                    last_step: step.len(),
                    edits: step,
                    selections_before: selections,
                    selections_after: None,
                })
            }
        }
        self.group_open = true;
        Ok(after)
    }

    /// Says what is selected after the last edit, for whoever does not leave a cursor after
    /// each change: redo gives it back.
    pub fn select_after(&mut self, selections: Selections) {
        if let Some(group) = self.undo.last_mut() {
            group.selections_after = Some(selections);
        }
    }

    /// Ends the current group: the next edit starts a new undo step even if it continues
    /// the last one. For a cursor movement, a pause, a save.
    pub fn close_group(&mut self) {
        self.group_open = false;
    }

    /// Takes back the last group of edits. Returns the selections as they were before them,
    /// or `None` if there was nothing to undo.
    pub fn undo(&mut self, buffer: &mut Buffer) -> Option<Selections> {
        let group = self.undo.pop()?;
        self.group_open = false;
        for edit in group.edits.iter().rev() {
            let inserted = edit.offset..edit.offset + edit.inserted.len();
            if buffer.edit(inserted, &edit.removed).is_err() {
                return self.forget();
            }
        }
        let selections = group.selections_before.clone();
        self.redo.push(group);
        Some(selections)
    }

    /// Makes the last undone group of edits again. Returns the selections to show, those of
    /// [`Self::select_after`] or a cursor after each change of its last step, or `None` if there was nothing to redo.
    pub fn redo(&mut self, buffer: &mut Buffer) -> Option<Selections> {
        let group = self.redo.pop()?;
        self.group_open = false;
        for edit in &group.edits {
            let removed = edit.offset..edit.offset + edit.removed.len();
            if buffer.edit(removed, &edit.inserted).is_err() {
                return self.forget();
            }
        }
        let cursors = group
            .last_step()
            .map(|(offset, edit)| offset + edit.inserted.len());
        let cursors = Selections::cursors(cursors, group.selections_before.primary_index());
        let selections = group.selections_after.clone().or(cursors);
        self.undo.push(group);
        selections
    }

    /// The buffer is not what the history describes: nothing in it can be trusted any more.
    fn forget(&mut self) -> Option<Selections> {
        self.undo.clear();
        self.redo.clear();
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A buffer and its history, edited the way an editor does: the cursor follows the
    /// edits, and each edit is recorded with the selection before it.
    struct Text {
        buffer: Buffer,
        history: History,
        selection: Selection,
    }

    impl Text {
        fn new(text: &str) -> Self {
            Self {
                buffer: Buffer::from(text),
                history: History::new(),
                selection: Selection::default(),
            }
        }

        fn replace(&mut self, range: Range<usize>, text: &str) -> &mut Self {
            let start = range.start;
            self.history
                .edit(&mut self.buffer, range, text, self.selection)
                .unwrap();
            self.selection = Selection::cursor(start + text.len());
            self
        }

        /// Types at the cursor, one edit per character like a keyboard.
        fn type_text(&mut self, text: &str) -> &mut Self {
            for character in text.chars() {
                let at = self.selection.head();
                self.replace(at..at, &character.to_string());
            }
            self
        }

        fn backspace(&mut self) -> &mut Self {
            let at = self.selection.head();
            self.replace(self.buffer.prev_offset(at)..at, "")
        }

        fn delete(&mut self) -> &mut Self {
            let at = self.selection.head();
            self.replace(at..self.buffer.next_offset(at), "")
        }

        /// Moves the cursor, which ends the undo group.
        fn move_to(&mut self, offset: usize) -> &mut Self {
            self.selection = Selection::cursor(offset);
            self.history.close_group();
            self
        }

        /// Undoes one step and returns the text. Panics if there was nothing to undo.
        fn undo(&mut self) -> String {
            self.selection = self.history.undo(&mut self.buffer).unwrap().primary();
            self.buffer.text()
        }

        fn redo(&mut self) -> String {
            self.selection = self.history.redo(&mut self.buffer).unwrap().primary();
            self.buffer.text()
        }
    }

    fn cursors(selections: &Selections) -> Vec<usize> {
        selections
            .iter()
            .map(|selection| selection.head())
            .collect()
    }

    #[test]
    fn every_group_keeps_a_number_of_its_own_through_undo_and_redo() {
        let mut text = Text::new("");
        assert_eq!(text.history.next_undo(), None);
        text.type_text("ab");
        let first = text.history.next_undo().unwrap();
        text.history.close_group();
        text.type_text("c");
        let second = text.history.next_undo().unwrap();
        assert_ne!(first, second);

        text.history.undo(&mut text.buffer);
        assert_eq!(text.history.next_undo(), Some(first));
        assert_eq!(text.history.next_redo(), Some(second));
        text.history.redo(&mut text.buffer);
        assert_eq!(text.history.next_undo(), Some(second));
        assert_eq!(text.history.next_redo(), None);

        // A group made after an undo is a new one, not the one it took the place of.
        text.selection = text.history.undo(&mut text.buffer).unwrap().primary();
        text.type_text("d");
        let third = text.history.next_undo().unwrap();
        assert!(third != first && third != second);
    }

    #[test]
    fn several_edits_at_once_are_one_step_with_the_later_ones_moved() {
        let mut buffer = Buffer::from("one two three");
        let mut history = History::new();
        // A cursor before each word, the one at `two` being the primary.
        let before = Selections::cursors([0, 4, 8], 1).unwrap();

        // Ranges are those of the text before; the cursors returned are in the new text.
        let edits = [(0..0, "<<"), (4..7, ""), (8..13, "3")];
        let after = history.edit_all(&mut buffer, &edits, before.clone());
        let after = after.unwrap();
        assert_eq!(buffer.text(), "<<one  3");
        assert_eq!(cursors(&after), [2, 6, 8]);
        assert_eq!(after.primary(), Selection::cursor(6));

        // One undo takes it all back and gives the selections back; redo the cursors.
        assert_eq!(history.undo(&mut buffer), Some(before));
        assert_eq!(buffer.text(), "one two three");
        assert!(!history.can_undo());
        assert_eq!(history.redo(&mut buffer), Some(after));
        assert_eq!(buffer.text(), "<<one  3");
    }

    #[test]
    fn typing_at_several_cursors_is_one_step() {
        let mut buffer = Buffer::from("a\nb\nc");
        let mut history = History::new();
        let before = Selections::cursors([1, 3, 5], 2).unwrap();
        let mut selections = before.clone();
        let mut type_text = |text: &str, selections: &mut Selections, history: &mut History| {
            let edits: Vec<_> = cursors(selections)
                .iter()
                .map(|&at| (at..at, text))
                .collect();
            *selections = history
                .edit_all(&mut buffer, &edits, selections.clone())
                .unwrap();
        };
        type_text("é", &mut selections, &mut history);
        type_text("!", &mut selections, &mut history);
        assert_eq!(cursors(&selections), [4, 9, 14]);

        // Going on with fewer cursors is another step.
        let mut selections = Selections::cursors([4, 9], 0).unwrap();
        type_text("?", &mut selections, &mut history);
        // And so is deleting, though each of those continues the one before it.
        for _ in 0..2 {
            let edits: Vec<_> = cursors(&selections)
                .iter()
                .map(|&at| (at - 1..at, ""))
                .collect();
            selections = history.edit_all(&mut buffer, &edits, selections).unwrap();
        }
        assert_eq!(buffer.text(), "aé\nbé\ncé!");

        assert_eq!(history.undo(&mut buffer).map(|s| s.len()), Some(2));
        assert_eq!(buffer.text(), "aé!?\nbé!?\ncé!");
        assert!(history.undo(&mut buffer).is_some());
        assert_eq!(buffer.text(), "aé!\nbé!\ncé!");
        assert_eq!(history.undo(&mut buffer), Some(before));
        assert_eq!(buffer.text(), "a\nb\nc");
        // Redo shows the cursors after the last thing typed.
        let redone = history.redo(&mut buffer).unwrap();
        assert_eq!(buffer.text(), "aé!\nbé!\ncé!");
        assert_eq!(cursors(&redone), [4, 9, 14]);
        assert_eq!(redone.primary_index(), 2);
    }

    #[test]
    fn edits_at_once_that_cannot_all_be_made_change_nothing() {
        let mut buffer = Buffer::from("héllo");
        let mut history = History::new();
        let selections = Selections::default();
        let mut refused = |edits: &[(Range<usize>, &str)]| {
            let result = history.edit_all(&mut buffer, edits, selections.clone());
            assert_eq!(buffer.text(), "héllo");
            assert!(!history.can_undo());
            result.unwrap_err()
        };
        // The second is inside `é`; the first, which is fine, is not made either.
        let error = refused(&[(0..1, "H"), (2..3, "")]);
        assert_eq!(error, PositionError::NotABoundary { offset: 2 });
        // Overlapping, or not in the order of the text.
        let error = refused(&[(0..3, ""), (1..4, "")]);
        assert_eq!(error, PositionError::RangesOutOfOrder { end: 3, start: 1 });
        refused(&[(4..5, ""), (0..1, "")]);

        // Nothing to do is not an error, and not a step.
        assert_eq!(
            history.edit_all(&mut buffer, &[], selections.clone()),
            Ok(selections)
        );
        assert!(!history.can_undo());
    }

    #[test]
    fn undo_reverts_and_redo_reapplies() {
        let mut text = Text::new("one two");
        text.replace(0..3, "1").move_to(5).replace(2..5, "2");
        assert_eq!(text.buffer.text(), "1 2");

        assert_eq!(text.undo(), "1 two");
        assert_eq!(text.undo(), "one two");
        assert!(!text.history.can_undo());
        assert_eq!(text.history.undo(&mut text.buffer), None);

        assert_eq!(text.redo(), "1 two");
        assert_eq!(text.redo(), "1 2");
        assert!(!text.history.can_redo());
        assert_eq!(text.history.redo(&mut text.buffer), None);
        assert_eq!(text.buffer.text(), "1 2");
    }

    #[test]
    fn a_new_edit_after_undo_clears_the_redo_stack() {
        let mut text = Text::new("");
        text.type_text("ab").move_to(2).type_text("cd");
        assert_eq!(text.undo(), "ab");
        assert!(text.history.can_redo());

        text.type_text("X");
        assert!(!text.history.can_redo());
        assert_eq!(text.buffer.text(), "abX");
        assert_eq!(text.undo(), "ab");
        assert_eq!(text.undo(), "");
    }

    #[test]
    fn consecutive_typing_is_one_step_until_the_cursor_moves_or_the_group_is_closed() {
        let mut text = Text::new("");
        text.type_text("héllo");
        assert_eq!(text.undo(), "");
        assert_eq!(text.redo(), "héllo");

        // A pause, as the editor reports it.
        text.history.close_group();
        text.type_text(" you");
        // A cursor movement, even one that comes back to the same place.
        text.move_to(0).move_to(10).type_text("!!");
        assert_eq!(text.buffer.text(), "héllo you!!");
        assert_eq!(text.undo(), "héllo you");
        assert_eq!(text.undo(), "héllo");
        assert_eq!(text.undo(), "");
    }

    #[test]
    fn typing_somewhere_else_is_another_step_even_without_closing_the_group() {
        let mut text = Text::new("");
        text.type_text("ab");
        // Not where the last character went: the history sees it by itself.
        text.replace(0..0, "x");
        assert_eq!(text.undo(), "ab");
        assert_eq!(text.undo(), "");
    }

    #[test]
    fn deletions_group_with_deletions_and_not_with_typing() {
        let mut text = Text::new("abcdef");
        text.move_to(3).backspace().backspace();
        assert_eq!(text.buffer.text(), "adef");
        text.delete().delete();
        assert_eq!(text.buffer.text(), "af");
        text.type_text("xy");
        assert_eq!(text.buffer.text(), "axyf");
        text.backspace();

        assert_eq!(text.undo(), "axyf"); // the last backspace
        assert_eq!(text.undo(), "af"); // the typing
        assert_eq!(text.undo(), "abcdef"); // every deletion before it
    }

    #[test]
    fn typing_over_a_selection_is_one_step_with_what_follows() {
        let mut text = Text::new("hello world");
        text.selection = Selection::new(0, 5);
        text.replace(0..5, "b").type_text("ye");
        assert_eq!(text.buffer.text(), "bye world");
        assert_eq!(text.undo(), "hello world");
        assert_eq!(text.redo(), "bye world");
    }

    #[test]
    fn composing_a_character_is_one_step_with_the_typing_around_it() {
        let mut text = Text::new("");
        // `caf`, then the dead key `´` which the next key replaces with `é`, then `s`.
        text.type_text("caf´").replace(3..5, "é").type_text("s");
        assert_eq!(text.buffer.text(), "cafés");
        assert_eq!(text.undo(), "");
        assert_eq!(text.redo(), "cafés");
    }

    #[test]
    fn undo_and_redo_restore_the_selection() {
        let mut text = Text::new("hello world");
        text.selection = Selection::new(11, 6); // `world`, selected backwards
        text.replace(6..11, "y").type_text("ou");
        assert_eq!(text.selection, Selection::cursor(9));

        text.undo();
        assert_eq!(text.selection, Selection::new(11, 6));
        text.redo();
        assert_eq!(text.selection, Selection::cursor(9));

        // A deletion puts the cursor back where it was before the first key.
        text.move_to(5).backspace().backspace();
        assert_eq!(text.selection, Selection::cursor(3));
        text.undo();
        assert_eq!(text.selection, Selection::cursor(5));
        text.redo();
        assert_eq!(text.selection, Selection::cursor(3));
    }

    #[test]
    fn edits_undo_and_redo_can_be_interleaved() {
        let mut text = Text::new("");
        text.type_text("one").move_to(3).type_text(" two");
        assert_eq!(text.undo(), "one");
        text.type_text(" 2").move_to(5).type_text(" 3");
        assert_eq!(text.buffer.text(), "one 2 3");

        assert_eq!(text.undo(), "one 2");
        assert_eq!(text.undo(), "one");
        assert_eq!(text.redo(), "one 2");
        text.move_to(0).delete();
        assert_eq!(text.buffer.text(), "ne 2");
        assert!(!text.history.can_redo()); // ` 3` is gone for good

        assert_eq!(text.undo(), "one 2");
        assert_eq!(text.undo(), "one");
        assert_eq!(text.undo(), "");
        assert_eq!(text.redo(), "one");
        assert_eq!(text.redo(), "one 2");
        assert_eq!(text.redo(), "ne 2");
        assert!(!text.history.can_redo());
    }

    #[test]
    fn edits_that_change_nothing_or_are_refused_are_not_remembered() {
        let mut text = Text::new("é");
        text.replace(0..0, "");
        assert!(!text.history.can_undo());

        // Offset 1 is inside the two bytes of `é`.
        let refused = text
            .history
            .edit(&mut text.buffer, 1..2, "x", text.selection);
        assert!(refused.is_err());
        assert_eq!(text.buffer.text(), "é");
        assert!(!text.history.can_undo());
    }

    #[test]
    fn a_buffer_edited_behind_the_history_makes_it_forget() {
        let mut text = Text::new("");
        text.type_text("hello");
        text.buffer.edit(0..5, "").unwrap();

        assert_eq!(text.history.undo(&mut text.buffer), None);
        assert!(!text.history.can_undo() && !text.history.can_redo());
        assert_eq!(text.buffer.text(), "");
    }
}
