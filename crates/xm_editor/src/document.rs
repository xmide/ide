//! The text behind an editor, which several editors can show at once.
//!
//! A [`Document`] holds what belongs to the text and not to one view of it: the buffer, the
//! text as last saved, and the undo history. An [`Editor`](crate::Editor) holds what belongs
//! to the view: cursor, scroll position, colours. Every change to the text goes through the
//! document, which tells all its editors with a [`DocumentEvent`].

use std::ops::Range;

use gpui::{Context, EventEmitter};
use xm_text::{Buffer, History, Selection};

/// One replacement of text: `range` of the old text became `new_len` bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub range: Range<usize>,
    pub new_len: usize,
}

impl Change {
    /// Where a position of the old text is in the new one. A position before the change
    /// stays, one after it shifts, and one inside what was replaced goes to its end.
    pub fn moved(&self, offset: usize) -> usize {
        if offset <= self.range.start {
            offset
        } else if offset >= self.range.end {
            offset - self.range.len() + self.new_len
        } else {
            self.range.start + self.new_len
        }
    }
}

/// What a document tells whoever subscribed to it (GPUI's `cx.subscribe`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DocumentEvent {
    /// The text may have changed. With the replacement that was made, when it was a single
    /// one; `None` after an undo or a redo, which can be several.
    Changed(Option<Change>),
    /// [`Document::is_modified`] now answers differently.
    ModifiedChanged,
}

pub struct Document {
    buffer: Buffer,
    /// The text as it was opened or last saved. The document is modified while the buffer
    /// differs from this.
    saved: Buffer,
    /// The edits made, for undo and redo. Every change to `buffer` goes through it.
    history: History,
    /// Goes up with every change, so an editor can tell whether it has seen the last one.
    version: u64,
}

impl EventEmitter<DocumentEvent> for Document {}

impl Document {
    pub fn new(buffer: Buffer) -> Self {
        Self {
            saved: buffer.clone(),
            buffer,
            history: History::new(),
            version: 0,
        }
    }

    pub fn buffer(&self) -> &Buffer {
        &self.buffer
    }

    pub(crate) fn version(&self) -> u64 {
        self.version
    }

    /// Whether the text differs from what was opened or last saved. It compares the text,
    /// so typing a character and deleting it again leaves the document unmodified.
    pub fn is_modified(&self) -> bool {
        self.buffer != self.saved
    }

    /// Takes the current text as the saved one. For whoever writes it to disk.
    pub fn mark_saved(&mut self, cx: &mut Context<Self>) {
        self.change(cx, |document| document.saved = document.buffer.clone());
    }

    /// Runs `change` and emits [`DocumentEvent::ModifiedChanged`] if it flipped
    /// [`Self::is_modified`]. Checking is cheap except when both texts have the same
    /// length, which is rare while typing.
    fn change<R>(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Self) -> R) -> R {
        let was_modified = self.is_modified();
        let result = change(self);
        if self.is_modified() != was_modified {
            cx.emit(DocumentEvent::ModifiedChanged);
        }
        result
    }

    /// Replaces the text in `range` with `text`. `selection` is the selection of the editor
    /// making the edit, before it; undo gives it back. Returns false if the buffer refused
    /// the range.
    pub(crate) fn edit(
        &mut self,
        range: Range<usize>,
        text: &str,
        selection: Selection,
        cx: &mut Context<Self>,
    ) -> bool {
        let edited = self.change(cx, |document| {
            let buffer = &mut document.buffer;
            let edited = document
                .history
                .edit(buffer, range.clone(), text, selection);
            edited.is_ok()
        });
        if edited {
            self.version += 1;
            let new_len = text.len();
            cx.emit(DocumentEvent::Changed(Some(Change { range, new_len })));
        }
        edited
    }

    /// Takes back the last undo step. Returns the selection as it was before that step, or
    /// `None` if there was nothing to undo.
    pub(crate) fn undo(&mut self, cx: &mut Context<Self>) -> Option<Selection> {
        self.travel(History::undo, cx)
    }

    /// Makes again the step that was last undone. Returns the selection to show.
    pub(crate) fn redo(&mut self, cx: &mut Context<Self>) -> Option<Selection> {
        self.travel(History::redo, cx)
    }

    /// One step back or forward in the history.
    fn travel(
        &mut self,
        step: fn(&mut History, &mut Buffer) -> Option<Selection>,
        cx: &mut Context<Self>,
    ) -> Option<Selection> {
        let selection = self.change(cx, |document| {
            step(&mut document.history, &mut document.buffer)
        });
        self.version += 1;
        cx.emit(DocumentEvent::Changed(None));
        selection
    }

    /// Ends the current undo step: what is typed next is another one.
    pub(crate) fn close_undo_group(&mut self) {
        self.history.close_group();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positions_follow_a_change() {
        // "ab[cde]fg" -> "ab[XY]fg"
        let change = Change {
            range: 2..5,
            new_len: 2,
        };
        assert_eq!(change.moved(0), 0);
        assert_eq!(change.moved(2), 2);
        assert_eq!(change.moved(3), 4);
        assert_eq!(change.moved(5), 4);
        assert_eq!(change.moved(7), 6);
        // An insertion pushes what is after it, not what is at it.
        let insertion = Change {
            range: 3..3,
            new_len: 4,
        };
        assert_eq!(insertion.moved(3), 3);
        assert_eq!(insertion.moved(4), 8);
    }
}
