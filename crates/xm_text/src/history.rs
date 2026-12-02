//! Undo and redo.
//!
//! A [`History`] sits next to a [`Buffer`]: edits made through [`History::edit`] are applied
//! to the buffer and remembered, so [`History::undo`] can take them back and
//! [`History::redo`] can make them again.
//!
//! What is remembered for an edit is small: where it was, the text it removed and the text
//! it put there. Undoing is the same edit the other way round.
//!
//! Edits are undone in **groups**, because nobody wants to undo a word one letter at a time.
//! An edit joins the group of the edit before it when it continues it: typing right after
//! what was just typed, or deleting next to what was just deleted. Anything else starts a new
//! group, and so does whoever calls [`History::close_group`]; the editor does when the
//! cursor moves or the user pauses, which this crate cannot know about.

use std::ops::Range;

use crate::{Buffer, PositionError, Selection};

/// One change to the text: `removed` at `offset` was replaced with `inserted`.
#[derive(Debug)]
struct Edit {
    offset: usize,
    removed: String,
    inserted: String,
}

impl Edit {
    /// Whether this edit carries on what `previous` was doing, so both are one undo step.
    fn continues(&self, previous: &Edit) -> bool {
        if !self.inserted.is_empty()
            && !self.removed.is_empty()
            && self.offset == previous.offset
            && self.removed == previous.inserted
        {
            // Retyping exactly what was just typed. This is what composing does: a dead key
            // puts `´` in the text and the next key turns it into `é`.
            true
        } else if self.removed.is_empty() {
            // Typing: right after text the previous edit put there (which may itself have
            // replaced a selection).
            !previous.inserted.is_empty()
                && self.offset == previous.offset + previous.inserted.len()
        } else if self.inserted.is_empty() && previous.inserted.is_empty() {
            // Deleting: backspace ends where the previous deletion started, delete starts
            // at the same place.
            self.offset + self.removed.len() == previous.offset || self.offset == previous.offset
        } else {
            false
        }
    }
}

/// Edits that are undone and redone together.
#[derive(Debug)]
struct Group {
    edits: Vec<Edit>,
    /// The selection just before the first edit, to put back on undo.
    selection_before: Selection,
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
        // Cloning a buffer is cheap, and the copy still has the text about to be removed.
        let before = buffer.clone();
        buffer.edit(range.clone(), new_text)?;
        let edit = Edit {
            offset: range.start,
            removed: before.text_in_range(range),
            inserted: new_text.to_string(),
        };
        if edit.removed.is_empty() && edit.inserted.is_empty() {
            return Ok(());
        }
        self.redo.clear();
        match self.undo.last_mut() {
            Some(group)
                if self.group_open
                    && group.edits.last().is_some_and(|last| edit.continues(last)) =>
            {
                group.edits.push(edit);
            }
            _ => self.undo.push(Group {
                edits: vec![edit],
                selection_before: selection,
            }),
        }
        self.group_open = true;
        Ok(())
    }

    /// Ends the current group: the next edit starts a new undo step even if it continues
    /// the last one. For a cursor movement, a pause, a save.
    pub fn close_group(&mut self) {
        self.group_open = false;
    }

    /// Takes back the last group of edits. Returns the selection as it was before them, or
    /// `None` if there was nothing to undo.
    pub fn undo(&mut self, buffer: &mut Buffer) -> Option<Selection> {
        let group = self.undo.pop()?;
        self.group_open = false;
        for edit in group.edits.iter().rev() {
            let inserted = edit.offset..edit.offset + edit.inserted.len();
            if buffer.edit(inserted, &edit.removed).is_err() {
                return self.forget();
            }
        }
        let selection = group.selection_before;
        self.redo.push(group);
        Some(selection)
    }

    /// Makes the last undone group of edits again. Returns the selection to show, a cursor
    /// after the last change, or `None` if there was nothing to redo.
    pub fn redo(&mut self, buffer: &mut Buffer) -> Option<Selection> {
        let group = self.redo.pop()?;
        self.group_open = false;
        let mut cursor = 0;
        for edit in &group.edits {
            let removed = edit.offset..edit.offset + edit.removed.len();
            if buffer.edit(removed, &edit.inserted).is_err() {
                return self.forget();
            }
            cursor = edit.offset + edit.inserted.len();
        }
        self.undo.push(group);
        Some(Selection::cursor(cursor))
    }

    /// The buffer is not what the history describes: nothing in it can be trusted any more.
    fn forget(&mut self) -> Option<Selection> {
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
            self.selection = self.history.undo(&mut self.buffer).unwrap();
            self.buffer.text()
        }

        fn redo(&mut self) -> String {
            self.selection = self.history.redo(&mut self.buffer).unwrap();
            self.buffer.text()
        }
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
