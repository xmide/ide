//! The text behind an editor, which several editors can show at once.
//!
//! A [`Document`] holds what belongs to the text and not to one view of it: the buffer, the
//! text as last saved, and the undo history. An [`Editor`](crate::Editor) holds what belongs
//! to the view: cursor, scroll position, colours. Every change to the text goes through the
//! document, which tells all its editors with a [`DocumentEvent`].

use std::cell::Cell;
use std::ops::Range;
use std::sync::Arc;

use gpui::{Context, EventEmitter};
use xm_text::{Buffer, History, Indentation, Selection, Selections};

use crate::comment::CommentMarkers;
use crate::completion::in_word;
use crate::decorations::Decorations;
use crate::line_changes::{self, ChangedLines};
use crate::markers::GutterMarkers;
use crate::settings::INDENTATION;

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
    /// The text may have changed. With the replacements that were made, in the order they
    /// were made (each is a replacement in the text the one before it left); `None` after
    /// an undo or a redo, which this does not describe.
    Changed(Option<Vec<Change>>),
    /// [`Document::is_modified`] now answers differently.
    ModifiedChanged,
    /// [`Document::saved`] is another text.
    SavedChanged,
    /// A feature changed its markers in the gutter. See `markers.rs`.
    MarkersChanged,
    /// A feature changed how it decorates the text. See `decorations.rs`.
    DecorationsChanged,
    /// The text is in another language than it was. See [`Document::set_language`].
    LanguageChanged,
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
    /// How the text was indented when it was opened, or when its indentation was first
    /// changed as such. `None` while it has not told.
    kept_indentation: Option<Indentation>,
    /// What the text told last while there is none kept, and for which version.
    read_indentation: Cell<Option<(u64, Option<Indentation>)>>,
    /// See [`Document::set_default_indentation`].
    default_indentation: Indentation,
    /// The default goes before what the text tells.
    indentation_is_set: bool,
    /// See [`Document::set_language`].
    language: Option<Arc<str>>,
    /// See [`Document::set_indent_after`].
    indent_after: Vec<String>,
    /// See [`Document::set_comments`].
    comments: CommentMarkers,
    /// See [`Document::set_not_closed`].
    not_closed: Vec<char>,
    /// What features have put in the gutter, kept on its lines as the text changes.
    pub(crate) markers: GutterMarkers,
    pub(crate) line_changes: Vec<ChangedLines>,
    /// How features have styled stretches of the text, kept on them as it changes.
    pub(crate) decorations: Decorations,
}

impl EventEmitter<DocumentEvent> for Document {}

impl Document {
    pub fn new(buffer: Buffer) -> Self {
        Self {
            saved: buffer.clone(),
            kept_indentation: Indentation::detect(&buffer),
            buffer,
            history: History::new(),
            version: 0,
            read_indentation: Cell::new(None),
            default_indentation: INDENTATION,
            indentation_is_set: false,
            language: None,
            indent_after: Vec::new(),
            comments: CommentMarkers::default(),
            not_closed: Vec::new(),
            markers: GutterMarkers::default(),
            line_changes: Vec::new(),
            decorations: Decorations::default(),
        }
    }

    pub fn buffer(&self) -> &Buffer {
        &self.buffer
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    /// How the text is indented: as the settings say for its language or, if they do not, as
    /// the text tells, or the default if nothing in it does.
    ///
    /// What the text told when it was opened stays: indenting a block must not change what a
    /// level is. A text that did not tell, such as a new one, is read again after each
    /// change (once, however often this is asked).
    pub fn indentation(&self) -> Indentation {
        let told = match self.indentation_is_set {
            true => None,
            false => self.told_indentation(),
        };
        told.unwrap_or(self.default_indentation)
    }

    /// Says how the text is indented while nothing in it tells or, with `is_set`, whatever
    /// it tells. Its editors do, from the settings.
    pub(crate) fn set_default_indentation(&mut self, indentation: Indentation, is_set: bool) {
        self.default_indentation = indentation;
        self.indentation_is_set = is_set;
    }

    /// The id of the language the text is in, if it is known.
    pub fn language(&self) -> Option<&Arc<str>> {
        self.language.as_ref()
    }

    /// Says which language the text is in: its editors have the settings of that language.
    pub fn set_language(&mut self, language: Option<Arc<str>>, cx: &mut Context<Self>) {
        if self.language != language {
            self.language = language;
            cx.emit(DocumentEvent::LanguageChanged);
        }
    }

    /// Says what a line that opens a block ends with in the language of the text, besides
    /// an opening bracket. One that starts like a word is a whole word.
    pub fn set_indent_after(&mut self, endings: Vec<String>) {
        self.indent_after = endings;
    }

    /// Says how comments are written in the language of the text.
    pub fn set_comments(&mut self, markers: CommentMarkers) {
        self.comments = markers;
    }

    pub(crate) fn comments(&self) -> &CommentMarkers {
        &self.comments
    }

    /// Says which opening brackets and quotes do not bring their closing one when typed, in
    /// the language of the text.
    pub fn set_not_closed(&mut self, not_closed: Vec<char>) {
        self.not_closed = not_closed;
    }

    pub(crate) fn is_closed(&self, open: char) -> bool {
        !self.not_closed.contains(&open)
    }

    /// Whether `text`, a line without the spaces at its end, opens a block in the language
    /// of this text. An opening bracket does in any language, and is not asked about here.
    pub(crate) fn opens_block(&self, text: &str) -> bool {
        self.indent_after.iter().any(|ending| {
            let word = ending.starts_with(in_word);
            let before = text.strip_suffix(ending.as_str());
            before.is_some_and(|before| !(word && before.ends_with(in_word)))
        })
    }

    fn told_indentation(&self) -> Option<Indentation> {
        if self.kept_indentation.is_some() {
            return self.kept_indentation;
        }
        if let Some((version, told)) = self.read_indentation.get()
            && version == self.version
        {
            return told;
        }
        let told = Indentation::detect(&self.buffer);
        self.read_indentation.set(Some((self.version, told)));
        told
    }

    /// Keeps what the text tells now, if it does, whatever it becomes: for whoever is about
    /// to change the indentation itself.
    pub(crate) fn keep_indentation(&mut self) {
        self.kept_indentation = self.told_indentation();
    }

    /// Whether the text differs from what was opened or last saved. It compares the text,
    /// so typing a character and deleting it again leaves the document unmodified.
    pub fn is_modified(&self) -> bool {
        self.buffer != self.saved
    }

    /// The text as it was opened or last saved.
    pub fn saved(&self) -> &Buffer {
        &self.saved
    }

    /// Takes the current text as the saved one. For whoever writes it to disk.
    pub fn mark_saved(&mut self, cx: &mut Context<Self>) {
        self.mark_saved_as(self.buffer.clone(), cx);
    }

    /// Takes `saved` as the saved text: what was written to disk, which is not the current
    /// text if that was changed while it was being written.
    pub fn mark_saved_as(&mut self, saved: Buffer, cx: &mut Context<Self>) {
        let is_another = self.saved != saved;
        self.change(cx, |document| document.saved = saved);
        if is_another {
            cx.emit(DocumentEvent::SavedChanged);
        }
    }

    /// Takes `text` as the document's text and as the saved one: for when the file was
    /// changed by another program and read again. The editors are told which part is
    /// different (everything between what the two texts have in common at the start and at
    /// the end), so a cursor outside that part stays on the same text. There is nothing to
    /// undo afterwards: the steps recorded were about a text that is gone.
    pub fn reload(&mut self, text: &str, cx: &mut Context<Self>) {
        let before = self.before_change();
        let old = self.buffer.text();
        let difference = difference(&old, text);
        let saved = self.saved.clone();
        self.change(cx, |document| {
            if difference.is_some() {
                document.buffer = Buffer::from(text);
            }
            document.saved = document.buffer.clone();
        });
        if let Some(change) = difference {
            self.history = History::new();
            self.version += 1;
            self.kept_indentation = Indentation::detect(&self.buffer);
            let changes = vec![change];
            self.move_markers(before, Some(&changes));
            cx.emit(DocumentEvent::Changed(Some(changes)));
        }
        if self.saved != saved {
            cx.emit(DocumentEvent::SavedChanged);
        }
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

    /// The text before a change, kept only if there are markers, decorations or changed
    /// lines to move after it.
    fn before_change(&self) -> Option<Buffer> {
        let followed = !self.markers.is_empty()
            || !self.decorations.is_empty()
            || !self.line_changes.is_empty();
        followed.then(|| self.buffer.clone())
    }

    /// Moves the gutter's markers, the decorations and the changed lines after the text
    /// `before` became the current one through `changes`; an undo or a redo does not say
    /// which, so there the two texts are compared.
    fn move_markers(&mut self, before: Option<Buffer>, changes: Option<&[Change]>) {
        let Some(before) = before else { return };
        let compared = match changes {
            Some(_) => None,
            None => difference(&before.text(), &self.buffer.text()),
        };
        let changes = changes.unwrap_or(compared.as_slice());
        self.markers.follow(&before, changes, &self.buffer);
        line_changes::follow(&mut self.line_changes, &before, changes, &self.buffer);
        self.decorations.follow(&before, changes, &self.buffer);
    }

    /// Makes several replacements at once, as one undo step: see [`History::edit_all`],
    /// which says how `edits` are given. `selections` are those of the editor making the
    /// edit, before it; undo gives them back. Returns a cursor after each replacement, or
    /// `None` if the buffer refused a range and nothing changed.
    pub(crate) fn edit_all(
        &mut self,
        edits: &[(Range<usize>, &str)],
        selections: Selections,
        cx: &mut Context<Self>,
    ) -> Option<Selections> {
        let before = self.before_change();
        let after = self.change(cx, |document| {
            let buffer = &mut document.buffer;
            document.history.edit_all(buffer, edits, selections).ok()
        })?;
        self.version += 1;
        // From the last to the first, as they were made: none moves the one after it.
        let change = |(range, text): &(Range<usize>, &str)| Change {
            range: range.clone(),
            new_len: text.len(),
        };
        let changes: Vec<Change> = edits.iter().rev().map(change).collect();
        self.move_markers(before, Some(&changes));
        cx.emit(DocumentEvent::Changed(Some(changes)));
        Some(after)
    }

    /// Replaces ranges of the text, given in its order without overlapping, as one undo
    /// step of its own: for changes made from outside an editor, such as Replace in Files.
    /// The editors of the document keep their cursors where they were in the text. Returns
    /// `false`, and changes nothing, if a range does not fit the text.
    pub fn replace(&mut self, edits: &[(Range<usize>, &str)], cx: &mut Context<Self>) -> bool {
        // Undo puts a cursor back where the first change was.
        let first = edits.first().map_or(0, |(range, _)| range.start);
        self.history.close_group();
        let done = self.edit_all(edits, Selection::cursor(first).into(), cx);
        self.history.close_group();
        done.is_some()
    }

    /// Which undo step [`Document::undo`] would take back, if any: a number the step keeps
    /// while it is undone and redone, and no other step of this document has. With it,
    /// whoever called [`Document::replace`] can tell later whether that is the next step to
    /// undo, or with [`Document::next_redo`] to redo.
    pub fn next_undo(&self) -> Option<u64> {
        self.history.next_undo()
    }

    /// Which undo step [`Document::redo`] would make again, if any.
    pub fn next_redo(&self) -> Option<u64> {
        self.history.next_redo()
    }

    /// Takes back the last undo step. Returns the selections as they were before that step,
    /// or `None` if there was nothing to undo.
    pub fn undo(&mut self, cx: &mut Context<Self>) -> Option<Selections> {
        self.travel(History::undo, cx)
    }

    /// Makes again the step that was last undone. Returns the selections to show.
    pub fn redo(&mut self, cx: &mut Context<Self>) -> Option<Selections> {
        self.travel(History::redo, cx)
    }

    /// One step back or forward in the history.
    fn travel(
        &mut self,
        step: fn(&mut History, &mut Buffer) -> Option<Selections>,
        cx: &mut Context<Self>,
    ) -> Option<Selections> {
        let before = self.before_change();
        let selections = self.change(cx, |document| {
            step(&mut document.history, &mut document.buffer)
        });
        self.version += 1;
        self.move_markers(before, None);
        cx.emit(DocumentEvent::Changed(None));
        selections
    }

    /// The selections [`Document::redo`] gives for the step that was just made, instead of a
    /// cursor after each change.
    pub(crate) fn select_after(&mut self, selections: Selections) {
        self.history.select_after(selections);
    }

    /// Ends the current undo step: what is typed next is another one.
    pub(crate) fn close_undo_group(&mut self) {
        self.history.close_group();
    }
}

/// The one replacement that turns `old` into `new`: what is between the start they share and
/// the end they share. `None` if they are the same text.
fn difference(old: &str, new: &str) -> Option<Change> {
    if old == new {
        return None;
    }
    let same = |(a, b): &(&u8, &u8)| a == b;
    let prefix = old
        .bytes()
        .zip(new.bytes())
        .take_while(|(a, b)| a == b)
        .count();
    // Not inside a character: the bytes before are the same in both, so one check does.
    let prefix = old.floor_char_boundary(prefix);
    let (old_rest, new_rest) = (&old.as_bytes()[prefix..], &new.as_bytes()[prefix..]);
    let mut suffix = old_rest
        .iter()
        .rev()
        .zip(new_rest.iter().rev())
        .take_while(same)
        .count();
    while !old.is_char_boundary(old.len() - suffix) {
        suffix -= 1;
    }
    Some(Change {
        range: prefix..old.len() - suffix,
        new_len: new.len() - suffix - prefix,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_difference_is_what_is_between_the_shared_start_and_end() {
        let change = |range, new_len| Some(Change { range, new_len });
        assert_eq!(difference("same", "same"), None);
        assert_eq!(difference("one two", "one 2 two"), change(4..4, 2));
        assert_eq!(difference("one 2 two", "one two"), change(4..6, 0));
        assert_eq!(difference("abc", "abd"), change(2..3, 1));
        assert_eq!(difference("", "new"), change(0..0, 3));
        assert_eq!(difference("old", ""), change(0..3, 0));
        // The shared end is not counted twice with the shared start.
        assert_eq!(difference("aa", "aaa"), change(2..2, 1));
        // `é` and `è` share their first byte: the change is the whole character.
        assert_eq!(difference("aéb", "aèb"), change(1..3, 2));
    }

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
