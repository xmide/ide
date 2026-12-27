//! A suggestion: text someone proposes to write at the cursor, drawn dimmed where it would
//! be before it is in the text.
//!
//! The editor does not know what to suggest. Whoever does gives it with
//! [`Editor::show_suggestion`], for a version of the text and the place the cursor is at, and
//! hears what became of it with [`EditorEvent::Suggestion`]. One that is not for the text and
//! the cursor as they are now comes late, and is not taken.
//!
//! Tab writes it as one undo step, a command writes its next word, and Escape takes it away.
//! Typing what it says keeps the rest, and deleting that brings it back; anything else that
//! changes the text or moves the cursor ends it. There is none with several cursors, with
//! something selected, while a snippet is being filled in, in a text that is only read or
//! compared with another, nor in a field.
//!
//! It can have in it what the line already has after the cursor, as the bracket the editor
//! closed: it is written around that, in parts (`suggestion_parts.rs`), and accepting it leaves
//! the cursor after all of it. Typing over what is there goes on in it too. The one part that
//! has several lines, or the only one, is drawn as said here, and the others are as the texts
//! that features put in a line.
//!
//! The text does not change until it is accepted. The first line of the suggestion is drawn
//! after the cursor. The others have rows of their own under it, which the text knows nothing
//! of (`wrap.rs`), and what the line has after the cursor goes on after the last of them
//! (`suggestion_places.rs`). While lines are wrapped no row up to the cursor's breaks elsewhere
//! for it: what does not fit in that one goes on in those rows. If it is of a single line and
//! the line has more after the cursor, it is whole in them, under the line.

use std::ops::Range;

use gpui::{Context, Div, HighlightStyle, Window, prelude::*};
use xm_text::{Buffer, Movement, Selection};

use crate::Editor;
use crate::actions::{AcceptSuggestion, AcceptSuggestionWord};
use crate::display::expand_tabs;
use crate::editor::EditorEvent;
use crate::suggestion_parts::{Part, is_of_word, parts_around};
use crate::suggestion_places::{Drawn, Rest};
use crate::wrap::{
    WrapMap, cells_between, cells_of, cells_of_last_row, column_at_cells, columns_of_row,
    line_breaks_with, row_of_column,
};

/// How much of the colour of the text a suggestion loses.
const FADED: f32 = 0.5;

/// Text to write at a place of a document's text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suggestion {
    /// What its source calls it: the editor says it back with what becomes of it.
    pub id: u64,
    /// The version of the text it is for: [`crate::Document::version`].
    pub version: u64,
    /// The offset of that text it goes at, where the cursor is.
    pub place: usize,
    /// One or several lines, with any line breaks: those of the file are written.
    pub text: String,
    /// How many bytes that the line has after the place `text` is in place of. It has them too,
    /// in their order, and maybe others between them: it is not taken otherwise.
    pub over: usize,
}

/// What became of a suggestion the editor took. It ends once, with one of the last three.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SuggestionFate {
    /// The user has it before their eyes. Told once, when the row of the cursor is drawn; one
    /// that ends before that was never shown, and is only gone.
    Shown,
    /// The user accepted a part, and the rest is still shown. With how many bytes of its text
    /// are written now, those the user typed too.
    AcceptedPart(usize),
    /// The user accepted it, or the last part of it.
    Accepted,
    /// The user sent it away, or wrote something else.
    Rejected,
    /// It ended without the user saying what they think of it: the cursor went elsewhere,
    /// the text changed in another editor, its source took it back or gave another, or the
    /// user typed all of it.
    Gone,
}

/// The suggestion an editor has.
pub(crate) struct Suggested {
    given: Suggestion,
    /// Its text with `\n` for every line break.
    text: String,
    /// How much of that is written already, and how many bytes it is in the document, whose
    /// line breaks can be longer.
    taken: usize,
    written: usize,
    /// How many of the bytes after the cursor are of what is left of it, and the parts of that
    /// to write around them. Worked out when either changes.
    over: usize,
    parts: Vec<Part>,
    /// Its line and the texts of features there, as the rows count them, while the other parts
    /// of it are counted with them: see [`Editor::insets`].
    pub(crate) insets_without: Option<(usize, Vec<(usize, usize)>)>,
    /// How many bytes after those are being composed (see `input.rs`): it is not known yet
    /// what is typed, and nothing is shown.
    composing: usize,
    /// The version of the text all this is about.
    version: u64,
    was_shown: bool,
    pub(crate) drawn: Option<Drawn>,
}

impl Suggested {
    /// Where the written part of it ends.
    fn end(&self) -> usize {
        self.given.place + self.written
    }

    /// `written` is now what `buffer` has from its place to the cursor. Whether that is how
    /// it begins, and what is left can be written.
    fn now_has(&mut self, written: &str, buffer: &Buffer, version: u64) -> bool {
        let plain = with_plain_breaks(written);
        (self.written, self.taken) = (written.len(), plain.len());
        (self.composing, self.version) = (0, version);
        let is_said = self.text.starts_with(&plain);
        if !is_said {
            // It is to end: there is no more of it.
            self.taken = 0;
            self.parts.clear();
        }
        is_said && self.find_parts(buffer)
    }

    /// Finds the parts to write around what `buffer` has after the cursor. Whether it can be.
    fn find_parts(&mut self, buffer: &Buffer) -> bool {
        let end = self.end();
        let there = buffer.text_in_range(end..end + self.over);
        // An accent that is there goes on the character that was just written: they are one.
        let is_between = buffer.clip_offset(end) == end;
        let parts = parts_around(&self.text[self.taken..], &there).filter(|_| is_between);
        let is_found = parts.is_some();
        self.parts = parts.unwrap_or_default();
        is_found
    }

    /// How many of the bytes after the cursor are in the first `length` of what is left.
    fn stepped_over(&self, length: usize) -> usize {
        let written = self.parts.iter().map(|Part { text, .. }| {
            let end = text.end.min(length);
            end - text.start.min(end)
        });
        length - written.sum::<usize>()
    }

    /// What it says next is there: the cursor goes past `length` bytes of it.
    fn step(&mut self, length: usize) {
        self.taken += length;
        self.written += length;
        self.over -= length;
    }

    fn goes_on_with(&self, typed: char) -> bool {
        self.text[self.taken..].starts_with(typed)
    }

    /// The part that is drawn as a suggestion always is: the only one, or that of several lines.
    /// Without either all are drawn as what features put in a line.
    fn main_part(&self) -> Option<&Part> {
        let left = &self.text[self.taken..];
        match self.parts.as_slice() {
            [part] => Some(part),
            parts => parts.iter().find(|it| left[it.text.clone()].contains('\n')),
        }
    }

    /// How many bytes of the text that was given are written.
    fn taken_of_given(&self) -> usize {
        let given = &self.given.text;
        let mut left = self.taken;
        for (at, character) in given.char_indices() {
            if left == 0 {
                return at;
            }
            if !given[at..].starts_with("\r\n") {
                left -= character.len_utf8();
            }
        }
        given.len()
    }
}

/// `text` with `\n` for every line break.
fn with_plain_breaks(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

impl Editor {
    /// Draws `suggestion` at the cursor, in place of the one there was. Returns whether it is
    /// taken: not if it is empty, for another version of the text or another place than the
    /// cursor's, nor where there can be none (see `suggestion.rs`). What becomes of one that
    /// is taken is told with [`EditorEvent::Suggestion`].
    pub fn show_suggestion(&mut self, suggestion: Suggestion, cx: &mut Context<Self>) -> bool {
        let mut suggested = Suggested {
            text: with_plain_breaks(&suggestion.text),
            version: suggestion.version,
            given: suggestion,
            taken: 0,
            written: 0,
            over: 0,
            parts: Vec::new(),
            insets_without: None,
            composing: 0,
            was_shown: false,
            drawn: None,
        };
        let (place, over) = (suggested.given.place, suggested.given.over);
        if !self.suits(&suggested) || !self.is_in_line(place, over) {
            return false;
        }
        suggested.over = over;
        // Past words it is not where the user looks, and can be out of view: Tab is not its key.
        let is_found = suggested.find_parts(&self.buffer);
        let is_near = |part: &Part| !suggested.text[..part.at].contains(is_of_word);
        if !is_found || !suggested.parts.first().is_some_and(is_near) {
            return false;
        }
        self.clear_suggestion(cx);
        self.set_suggestion(suggested, cx);
        true
    }

    /// Whether the line of `place` has `length` bytes after it, and whole characters.
    fn is_in_line(&self, place: usize, length: usize) -> bool {
        let line = self.line_of(place);
        let end = self.buffer.point_to_offset(xm_text::Point::new(line, 0));
        let end = end.unwrap_or(0) + self.buffer.line_len(line).unwrap_or_default();
        length == 0
            || length <= end.saturating_sub(place)
                && self.buffer.clip_offset(place + length) == place + length
    }

    /// Where a suggestion can be asked for: the place of the cursor, if the text is as the user
    /// left it writing in this editor, there is no suggestion yet and there can be one.
    pub fn suggestion_place(&self) -> Option<usize> {
        let cursor = self.selection();
        let is_written = self.written_version == Some(self.document_version);
        let is_free = self.suggestion.is_none() && self.marked.is_none() && cursor.is_empty();
        (is_written && is_free && self.can_have_suggestion()).then(|| cursor.head())
    }

    /// Takes the suggestion away, for whoever gave it.
    pub fn clear_suggestion(&mut self, cx: &mut Context<Self>) {
        self.end_suggestion(SuggestionFate::Gone, cx);
    }

    /// What is left of the suggestion that is shown, with `\n` for every line break. What the
    /// line has after the cursor may be in it.
    pub fn suggested_text(&self) -> Option<&str> {
        self.shown_suggestion().map(|it| &it.text[it.taken..])
    }

    /// Whether `suggested` is for the text and the cursor as they are.
    fn suits(&self, suggested: &Suggested) -> bool {
        let end = suggested.end();
        let cursor = self.selection();
        let at_cursor = match (suggested.composing, &self.marked) {
            (0, None) => cursor.is_empty() && cursor.head() == end,
            (0, Some(_)) => false,
            (composing, marked) => *marked == Some(end..end + composing),
        };
        at_cursor && suggested.version == self.document_version && self.can_have_suggestion()
    }

    /// Whether this is an editor, and one in a state, in which there can be a suggestion.
    fn can_have_suggestion(&self) -> bool {
        let is_code = !self.single_line && !self.in_box;
        // Beside another text, more rows would part the two.
        let is_alone = self.compared.is_none() && self.folds.cuts().is_empty();
        is_code
            && self.selections.len() == 1
            && self.filling.is_none()
            && is_alone
            && !self.read_only
    }

    fn shown_suggestion(&self) -> Option<&Suggested> {
        let suggested = self.suggestion.as_ref()?;
        (suggested.composing == 0 && self.suits(suggested)).then_some(suggested)
    }

    /// Whether Escape has a suggestion to take away: not one that has no room to be drawn.
    pub(crate) fn has_suggestion(&self) -> bool {
        self.shown_suggestion().is_some_and(|it| it.drawn.is_some())
    }

    fn set_suggestion(&mut self, suggested: Suggested, cx: &mut Context<Self>) {
        self.suggestion = Some(suggested);
        self.follow_insets(cx);
        self.remake_rows();
        cx.notify();
    }

    fn tell_fate(&self, id: u64, fate: SuggestionFate, cx: &mut Context<Self>) {
        cx.emit(EditorEvent::Suggestion { id, fate });
    }

    /// There is no suggestion any more, if there was one, and why.
    pub(crate) fn end_suggestion(&mut self, fate: SuggestionFate, cx: &mut Context<Self>) {
        if let Some(suggested) = self.suggestion.take() {
            // Nobody has an opinion of what they did not see.
            let fate = match fate {
                SuggestionFate::Rejected if !suggested.was_shown => SuggestionFate::Gone,
                fate => fate,
            };
            self.follow_insets(cx);
            self.remake_rows();
            self.tell_fate(suggested.given.id, fate, cx);
            cx.notify();
        }
    }

    /// The cursor went somewhere, or something else happened: the suggestion ends if it is
    /// not for what there is now.
    pub(crate) fn settle_suggestion(&mut self, cx: &mut Context<Self>) {
        if self.suggestion.as_ref().is_some_and(|it| !self.suits(it)) {
            self.clear_suggestion(cx);
        }
    }

    /// Before the editor is drawn. Without the keyboard it has none, for no key accepts it.
    pub(crate) fn suggestion_before_draw(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.settle_suggestion(cx);
        if !self.focus_handle.is_focused(window) {
            self.clear_suggestion(cx);
        }
    }

    /// The row of the cursor is among those drawn.
    pub(crate) fn suggestion_is_drawn(&mut self, cx: &mut Context<Self>) {
        let shown = self.has_suggestion();
        let new = self.suggestion.as_mut().filter(|it| shown && !it.was_shown);
        if let Some(suggested) = new {
            suggested.was_shown = true;
            let id = suggested.given.id;
            self.tell_fate(id, SuggestionFate::Shown, cx);
        }
    }

    /// This editor just made `edits` in the text `before`. What the suggestion says keeps it,
    /// in one place and up to the cursor; so does deleting some of that, and a completion that
    /// writes the start of the word again.
    pub(crate) fn suggestion_after_edits(
        &mut self,
        before: &Buffer,
        edits: &[(Range<usize>, &str)],
        cx: &mut Context<Self>,
    ) {
        let Some(mut suggested) = self.suggestion.take() else {
            return;
        };
        let (place, cursor) = (suggested.given.place, suggested.end() + suggested.composing);
        // A bracket that was composed takes the place of the one that is there.
        let goes_over = |(range, text): &(Range<usize>, &str)| {
            let over = range.end.checked_sub(cursor)?;
            (over <= suggested.over && (over == 0 || !text.is_empty())).then_some(over)
        };
        let over = edits.first().and_then(goes_over);
        suggested.over -= over.unwrap_or(0);
        let written = match edits {
            [(range, text)] if over.is_some() => match range.start < place {
                true => text
                    .strip_prefix(&*before.text_in_range(range.start..place))
                    .map(str::to_owned),
                false => Some(before.text_in_range(place..range.start) + text),
            },
            _ => None,
        };
        let version = self.document_version;
        let follows = written.is_some_and(|it| suggested.now_has(&it, &self.buffer, version));
        let is_whole = suggested.parts.is_empty();
        self.set_suggestion(suggested, cx);
        if !follows {
            self.end_suggestion(SuggestionFate::Rejected, cx);
        } else if is_whole {
            self.clear_suggestion(cx);
        }
    }

    /// Whether `text`, about to be typed in `range`, is what the suggestion goes on with. It
    /// is typed as it is then: what comes after it, such as the other half of a pair, is for
    /// the suggestion to say.
    pub(crate) fn is_suggested(&self, range: &Range<usize>, text: &str) -> bool {
        let Some(suggested) = self.suggestion.as_ref().filter(|it| self.suits(it)) else {
            return false;
        };
        let end = suggested.end();
        let rest = suggested.text[suggested.taken..].strip_prefix(text);
        let after = self.buffer.chars_after(range.end);
        // One that is there already may be typed over.
        let is_there = after.take(text.chars().count()).eq(text.chars());
        *range == (end..end + suggested.composing)
            && rest.is_some_and(|rest| !rest.is_empty())
            && !is_there
    }

    /// The cursor is about to go past `typed`, which is after it and was typed again. If the
    /// suggestion says that next it goes on after it.
    pub(crate) fn step_over_suggested(&mut self, typed: char, cx: &mut Context<Self>) {
        let says_it =
            |it: &Suggested| it.stepped_over(typed.len_utf8()) > 0 && it.goes_on_with(typed);
        if !self.shown_suggestion().is_some_and(says_it) {
            return;
        }
        let Some(mut suggested) = self.suggestion.take() else {
            return;
        };
        suggested.step(typed.len_utf8());
        let is_whole = !suggested.find_parts(&self.buffer) || suggested.parts.is_empty();
        self.set_suggestion(suggested, cx);
        if is_whole {
            self.clear_suggestion(cx);
        }
    }

    /// Something is about to be composed in `range`: if that is where the suggestion goes on
    /// it is put aside, for [`Self::resume_suggestion`].
    pub(crate) fn suspend_suggestion(&mut self, range: &Range<usize>) -> Option<Suggested> {
        let goes_on =
            |it: &&Suggested| *range == (it.end()..it.end() + it.composing) && self.suits(it);
        self.suggestion.as_ref().filter(goes_on)?;
        self.suggestion.take()
    }

    /// `composing` bytes are being composed where `suggested` goes on. What is typed in the
    /// end tells whether it stays.
    pub(crate) fn resume_suggestion(
        &mut self,
        mut suggested: Suggested,
        composing: usize,
        cx: &mut Context<Self>,
    ) {
        (suggested.composing, suggested.version) = (composing, self.document_version);
        self.set_suggestion(suggested, cx);
        self.settle_suggestion(cx);
    }

    /// Writes all of the suggestion that is shown, as one undo step. Returns `false` if there
    /// is none, or if the list of completions shows: the key is the list's.
    pub(crate) fn accept_suggestion(&mut self, cx: &mut Context<Self>) -> bool {
        self.shown_completions().0.is_empty() && self.write_suggested(str::len, cx)
    }

    /// Writes its next word, with the white space before it: as far as the cursor would go
    /// by a word if it was in the text.
    pub(crate) fn accept_suggestion_word(&mut self, cx: &mut Context<Self>) -> bool {
        let word = |rest: &str| {
            let rest = Buffer::from(rest);
            Selection::cursor(0)
                .moved(Movement::WordRight, &rest)
                .head()
        };
        self.write_suggested(word, cx)
    }

    /// Writes as many bytes of what is left of the suggestion as `length` says of it, if the
    /// user has seen it.
    fn write_suggested(&mut self, length: fn(&str) -> usize, cx: &mut Context<Self>) -> bool {
        if !self.shown_suggestion().is_some_and(|it| it.was_shown) {
            return false;
        }
        // Put aside, so that it is not followed as what is typed is.
        let Some(mut suggested) = self.suggestion.take() else {
            return false;
        };
        let length = length(&suggested.text[suggested.taken..]);
        // What is there before the first part stays as it is, and is only stepped over.
        let before = suggested.parts.first().map_or(0, |part| part.at);
        let (before, over) = (before.min(length), suggested.stepped_over(length));
        suggested.step(before);
        let start = suggested.end();
        let part = &suggested.text[suggested.taken..][..length - before];
        let text = part.replace('\n', &self.line_break_of_file());
        self.hide_completions(cx);
        self.close_undo_group(cx);
        if !text.is_empty() {
            self.replace_each(vec![(start..start + over - before, &text)], cx);
            self.close_undo_group(cx);
        }
        suggested.taken += part.len();
        suggested.written += text.len();
        suggested.over -= over - before;
        suggested.version = self.document_version;
        let (id, taken) = (suggested.given.id, suggested.taken_of_given());
        let is_whole = !suggested.find_parts(&self.buffer) || suggested.parts.is_empty();
        let end = suggested.end();
        self.set_suggestion(suggested, cx);
        if text.is_empty() {
            self.set_selection(Selection::cursor(end), cx);
        }
        match is_whole {
            true => self.end_suggestion(SuggestionFate::Accepted, cx),
            false => self.tell_fate(id, SuggestionFate::AcceptedPart(taken), cx),
        }
        true
    }

    /// What the first line of the text ends with.
    fn line_break_of_file(&self) -> String {
        let end = self.buffer.line_len(0).unwrap_or_default();
        let line_break = self.buffer.text_in_range(end..self.buffer.next_offset(end));
        match line_break.is_empty() {
            true => "\n".to_owned(),
            false => line_break,
        }
    }

    /// Escape: what is over the text goes first, and with nothing there the suggestion.
    pub(crate) fn close_popup(&mut self, cx: &mut Context<Self>) {
        let has_list = !self.shown_completions().0.is_empty();
        let has_popup = self.shows_hover() || self.shown_signature().is_some() || has_list;
        self.hide_hover(cx);
        self.hide_completions(cx);
        self.hide_signature(cx);
        if !has_popup {
            self.end_suggestion(SuggestionFate::Rejected, cx);
        }
    }

    /// The keys that accept, while there is something to: otherwise they do what they do
    /// without a suggestion.
    pub(crate) fn handle_suggestion_actions(&self, root: Div, cx: &mut Context<Self>) -> Div {
        type Accept = fn(&mut Editor, &mut Context<Editor>) -> bool;
        let accept =
            |editor: &mut Self, accept: Accept, window: &Window, cx: &mut Context<Self>| {
                // A field over the text, as the one to find, has these keys for itself.
                if !editor.focus_handle.is_focused(window) || !accept(editor, cx) {
                    cx.propagate();
                }
            };
        root.when(self.has_suggestion(), |root| {
            root.on_action(
                cx.listener(move |editor, _: &AcceptSuggestion, window, cx| {
                    accept(editor, Self::accept_suggestion, window, cx)
                }),
            )
            .on_action(cx.listener(
                move |editor, _: &AcceptSuggestionWord, window, cx| {
                    accept(editor, Self::accept_suggestion_word, window, cx)
                },
            ))
        })
    }

    /// The line of the suggestion and its parts in it but for the main one, as they are drawn,
    /// with the byte column each goes before.
    pub(crate) fn other_parts(&self) -> Option<(usize, Vec<(usize, String)>)> {
        let suggested = self.suggestion.as_ref();
        let is_now = |it: &&Suggested| it.composing == 0 && it.version == self.document_version;
        let suggested = suggested.filter(is_now)?;
        let at = self.buffer.offset_to_point(suggested.end()).ok()?;
        let text = self.buffer.line_text(at.line).ok()?;
        let (left, main) = (&suggested.text[suggested.taken..], suggested.main_part());
        let others = suggested.parts.iter().filter(|it| main != Some(*it));
        let others = others.map(|it| {
            let column = at.column + it.at;
            let part = part_in_line(
                &left[it.text.clone()],
                &text[..column],
                self.options.tab_size,
            );
            (column, part)
        });
        Some((at.line, others.collect())).filter(|(_, others): &(_, Vec<_>)| !others.is_empty())
    }

    /// The suggestion is drawn as `drawn` says, as [`Self::draw_suggestion`] made it: gives
    /// `rows` with those it needs.
    pub(crate) fn rows_with_suggestion(&mut self, rows: WrapMap, drawn: Option<Drawn>) -> WrapMap {
        let place = drawn.as_ref().map(|it| (it.line, it.own, it.row_count()));
        let (line, own, under) = place.unwrap_or_default();
        let had = std::mem::replace(&mut self.suggested_rows, under);
        self.gaps_changed |= under + had > 0;
        if let Some(suggested) = &mut self.suggestion {
            suggested.drawn = drawn;
        }
        rows.with_inserted(line, own, under)
    }

    /// Works out how the suggestion that is shown is drawn, with lines wrapped at `wrap_width`
    /// cells if at any.
    pub(crate) fn draw_suggestion(&self, wrap_width: Option<usize>) -> Option<Drawn> {
        let suggested = self.shown_suggestion()?;
        let main = suggested.main_part();
        let at = suggested.end() + main.map_or(0, |part| part.at);
        let at = self.buffer.offset_to_point(at).ok()?;
        let (line, column) = (at.line, at.column);
        let text = self.buffer.line_text(line).ok()?;
        let tab_size = self.options.tab_size;
        let left = &suggested.text[suggested.taken..];
        let main = main.map_or("", |part| &left[part.text.clone()]);
        let mut lines = main.split('\n');
        let mut inline = part_in_line(lines.next()?, &text[..column], tab_size);
        let others = self.other_parts().map_or(Vec::new(), |(_, others)| others);
        // What is put in a line is cut where it is wider than a row: it would not be all seen.
        let is_cut = |width: usize| others.iter().any(|(_, it)| cells_of(it) > width);
        let is_counted = others.is_empty() || suggested.insets_without.is_some();
        if wrap_width.is_some_and(is_cut) || !is_counted {
            return None;
        }
        let mut lines: Vec<&str> = lines.collect();
        let has_rest = column < text.len() && !lines.is_empty();
        let last = lines.pop_if(|_| has_rest);
        let mut rest = last.map(|last| Rest::new(last, &text, column));
        let lines = lines.into_iter();
        let mut rows: Vec<String> = lines.map(|line| expand_tabs(line, tab_size)).collect();
        let (mut own, mut last_row, mut without) = (1, 0, 1);
        if let Some(width) = wrap_width {
            let insets = self.insets_of(line);
            let breaks = line_breaks_with(&text, width, tab_size, insets);
            let row = row_of_column(&breaks, column);
            let mut columns = columns_of_row(&breaks, text.len(), row);
            let is_last = row == breaks.len() && !has_rest;
            if has_rest {
                columns.end = column;
            }
            let in_row = |at: usize| columns.contains(&at) || (is_last && at >= columns.end);
            let of_row = insets.iter().filter(|(at, _)| in_row(*at));
            let used = cells_between(&text, columns.start, columns.end, tab_size)
                + of_row.map(|(_, cells)| cells).sum::<usize>();
            let room = width.saturating_sub(used);
            if cells_of(&inline) > room {
                let fits = column_at_cells(&inline, 0, room, tab_size);
                let fits = match has_rest || text[column..].trim().is_empty() {
                    // After the last space there is, or inside a word that has none before.
                    true => inline[..fits].rfind(' ').map_or(fits, |space| space + 1),
                    // The rest of the line would be between two parts of it.
                    false => 0,
                };
                rows.insert(0, inline.split_off(fits));
            }
            let wrapped = rows.iter().flat_map(|line| {
                let breaks = line_breaks_with(line, width, tab_size, &[]);
                let rows = 0..=breaks.len();
                let of_row = move |row| line[columns_of_row(&breaks, line.len(), row)].to_owned();
                rows.map(of_row).collect::<Vec<_>>()
            });
            rows = wrapped.collect();
            let texts = self.insets_without_suggestion(line);
            without = line_breaks_with(&text, width, tab_size, texts).len() + 1;
            (own, last_row) = match &mut rest {
                Some(rest) => {
                    let insets = rest.wrap(width, tab_size, insets);
                    let cells = cells_of_last_row(&rest.text, &rest.breaks, tab_size, &insets);
                    (row + 1, cells)
                }
                None => {
                    let cells = cells_of_last_row(&text, &breaks, tab_size, insets);
                    let inline = if is_last { cells_of(&inline) } else { 0 };
                    (breaks.len() + 1, cells + inline)
                }
            };
        }
        Some(Drawn {
            line,
            column,
            inline,
            others,
            rows,
            rest,
            own,
            last_row,
            without,
        })
    }

    /// What of the suggestion is drawn inside `line`, and before which byte columns, in order.
    pub(crate) fn suggested_in(&self, line: usize) -> Vec<(usize, &str)> {
        suggested_in(self.suggestion.as_ref(), line)
    }
}

/// `part` as it is drawn after `before`: a tab goes to the next stop from where the line is.
fn part_in_line(part: &str, before: &str, tab_size: usize) -> String {
    let mut part = expand_tabs(&format!("{before}{part}"), tab_size);
    part.drain(..expand_tabs(before, tab_size).len());
    part
}

/// [`Editor::suggested_in`], for an editor with this suggestion.
pub(crate) fn suggested_in(suggested: Option<&Suggested>, line: usize) -> Vec<(usize, &str)> {
    let drawn = suggested.and_then(|it| it.drawn.as_ref());
    let Some(drawn) = drawn.filter(|it| it.line == line) else {
        return Vec::new();
    };
    let others = drawn.others.iter().map(|(at, part)| (*at, part.as_str()));
    let main = (drawn.column, drawn.inline.as_str());
    let mut all: Vec<_> = others.chain([main]).filter(|it| !it.1.is_empty()).collect();
    all.sort_by_key(|(at, _)| *at);
    all
}

/// The look of a suggestion: that of the text, weaker.
pub(crate) fn suggested_style(colors: &xm_theme::ThemeColors) -> HighlightStyle {
    HighlightStyle {
        color: Some(colors.editor_foreground),
        // Not a colour that lets the back through: laid over that of the text it would be it.
        fade_out: Some(FADED),
        ..HighlightStyle::default()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui::{
        AppContext, Entity, EntityInputHandler, Modifiers, MouseButton, Pixels, TestAppContext,
        VisualTestContext, point, px, size,
    };

    use super::SuggestionFate::{Accepted, AcceptedPart, Gone, Rejected, Shown};
    use super::*;
    use crate::editor::tests::{click_in_the_editor, open_editor};
    use crate::indent::tests::{select, state};
    use crate::{Completion, InlineText};

    pub(crate) type Fates = Rc<RefCell<Vec<(u64, SuggestionFate)>>>;

    /// An editor with the keyboard and what it tells of its suggestions.
    pub(crate) fn open<'a>(
        text: &str,
        cx: &'a mut TestAppContext,
    ) -> (Entity<Editor>, Fates, &'a mut VisualTestContext) {
        let (editor, cx) = open_editor(text, cx);
        let fates = Fates::default();
        cx.update(|_, cx| {
            let fates = fates.clone();
            cx.subscribe(&editor, move |_, event: &EditorEvent, _| {
                if let EditorEvent::Suggestion { id, fate } = event {
                    fates.borrow_mut().push((*id, *fate));
                }
            })
            .detach();
        });
        click_in_the_editor(cx);
        (editor, fates, cx)
    }

    /// Puts the cursor at `place` and suggests `text` there.
    pub(crate) fn suggest(
        editor: &Entity<Editor>,
        place: usize,
        id: u64,
        text: &str,
        cx: &mut VisualTestContext,
    ) -> bool {
        select(editor, &[(place, place)], cx);
        suggest_here(editor, id, text, cx)
    }

    /// Suggests `text` where the cursor is.
    fn suggest_here(
        editor: &Entity<Editor>,
        id: u64,
        text: &str,
        cx: &mut VisualTestContext,
    ) -> bool {
        suggest_over(editor, id, text, 0, cx)
    }

    /// The same, in place of the `over` bytes after the cursor.
    pub(crate) fn suggest_over(
        editor: &Entity<Editor>,
        id: u64,
        text: &str,
        over: usize,
        cx: &mut VisualTestContext,
    ) -> bool {
        let taken = editor.update(cx, |editor, cx| {
            let suggestion = Suggestion {
                id,
                version: editor.document_version,
                place: editor.selection().head(),
                text: text.to_owned(),
                over,
            };
            editor.show_suggestion(suggestion, cx)
        });
        cx.run_until_parked();
        taken
    }

    pub(crate) fn rows(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> Vec<String> {
        cx.run_until_parked();
        editor.read_with(cx, |editor, _| editor.drawn_rows.borrow().clone())
    }

    fn left(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> Option<String> {
        cx.run_until_parked();
        editor.read_with(cx, |editor, _| editor.suggested_text().map(str::to_owned))
    }

    #[gpui::test]
    fn it_is_drawn_after_the_cursor_and_under_its_line_and_the_text_is_the_same(
        cx: &mut TestAppContext,
    ) {
        let (editor, fates, cx) = open("fn a(b) {\n\tc\n}\nend", cx);
        let before = state(&editor, cx);
        assert!(suggest(&editor, 5, 1, "x: u8,\n\ty: u8,\n", cx));
        // What the line has after the cursor is after the last of the suggestion.
        let drawn = ["fn a(x: u8,", "~     y: u8,", "~ b) {", "    c", "}", "end"];
        assert_eq!(rows(&editor, cx), drawn);
        cx.update(|_, cx| {
            let colors = xm_theme::colors(cx);
            let text = gpui::TextStyle {
                color: colors.editor_foreground,
                ..Default::default()
            };
            let suggested = text.highlight(suggested_style(&colors));
            assert!(suggested.color.a < 0.6);
        });
        assert_eq!(*fates.borrow(), [(1, Shown)]);
        assert_eq!(before.replace('|', ""), state(&editor, cx).replace('|', ""));
        editor.read_with(cx, |editor, cx| {
            assert!(!editor.is_modified(cx));
            assert_eq!(editor.rows.first_row(1), 3);
        });

        // Of one line, it is before what is after the cursor.
        assert!(suggest(&editor, 5, 2, "x: u8,", cx));
        assert_eq!(rows(&editor, cx)[0], "fn a(x: u8,b) {");
        editor.update_in(cx, |editor, window, cx| {
            let width = editor.char_width;
            // The cursor is before it, and what is after the cursor further right.
            let measure = editor.measure_line(0, "fn a(b) {", width, window, cx);
            assert_eq!(measure.x(5), width * 5.0);
            assert_eq!(measure.x(6), width * 12.0);
            let spans = editor.row_spans(0, 5..6, "fn a(b) {", &measure);
            assert_eq!(spans, [(0, width * 11.0, width * 12.0)]);
        });

        // Drawing it again tells nothing more, and another takes its place.
        editor.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
        fates.borrow_mut().clear();
        assert!(suggest_here(&editor, 3, "z", cx));
        assert_eq!(rows(&editor, cx), ["fn a(zb) {", "    c", "}", "end"]);
        assert_eq!(*fates.borrow(), [(2, Gone), (3, Shown)]);
        editor.update(cx, |editor, cx| editor.clear_suggestion(cx));
        assert_eq!(rows(&editor, cx), ["fn a(b) {", "    c", "}", "end"]);
        assert_eq!(fates.borrow().last(), Some(&(3, Gone)));

        // After the last line, which has no line break, and before a text of a feature.
        assert!(suggest(&editor, 18, 3, "\nmore", cx));
        assert_eq!(rows(&editor, cx)[3..], ["end", "~ more"]);
        editor.update(cx, |editor, cx| {
            let owner = crate::DecorationOwner {
                order: 0,
                name: "hints".into(),
            };
            let hint = InlineText {
                offset: 16,
                text: "<hint>".into(),
                color: None,
                hover: None,
                action: None,
            };
            let document = editor.document().clone();
            document.update(cx, |document, cx| {
                document.set_inline_texts(owner, vec![hint], cx)
            });
        });
        assert!(suggest(&editor, 16, 4, "12", cx));
        assert_eq!(rows(&editor, cx)[3], "e12<hint>nd");
    }

    #[gpui::test]
    fn tab_accepts_it_as_one_step_and_escape_sends_it_away(cx: &mut TestAppContext) {
        let (editor, fates, cx) = open("fn a() {\n}", cx);
        let text = "\n    one();\n    two();";
        assert!(suggest(&editor, 8, 1, text, cx));
        cx.simulate_keystrokes("tab");
        let accepted = "fn a() {\n    one();\n    two();|\n}";
        assert_eq!(state(&editor, cx), accepted);
        assert_eq!(*fates.borrow(), [(1, Shown), (1, Accepted)]);
        // Without one, Tab indents.
        cx.simulate_keystrokes("tab");
        assert_ne!(state(&editor, cx), accepted);
        cx.simulate_keystrokes("cmd-z cmd-z");
        assert_eq!(state(&editor, cx), "fn a() {|\n}");
        assert_eq!(left(&editor, cx), None);

        fates.borrow_mut().clear();
        assert!(suggest_here(&editor, 2, text, cx));
        cx.simulate_keystrokes("escape");
        assert_eq!(left(&editor, cx), None);
        assert_eq!(*fates.borrow(), [(2, Shown), (2, Rejected)]);
        assert_eq!(rows(&editor, cx), ["fn a() {", "}"]);
        cx.simulate_keystrokes("tab");
        assert_eq!(state(&editor, cx), "fn a() {\t|\n}");
    }

    #[gpui::test]
    fn a_command_accepts_the_next_word(cx: &mut TestAppContext) {
        let (editor, fates, cx) = open("let a = ;\n", cx);
        assert!(suggest(&editor, 8, 7, "año.max(b)\r\n  + 1", cx));
        let after = |cx: &mut VisualTestContext| {
            cx.simulate_keystrokes("cmd-right");
            (state(&editor, cx), left(&editor, cx))
        };
        let rest = |text: &str| Some(text.to_owned());
        assert_eq!(
            after(cx),
            ("let a = año|;\n".into(), rest(".max(b)\n  + 1"))
        );
        assert_eq!(after(cx).0, "let a = año.|;\n");
        assert_eq!(after(cx).0, "let a = año.max|;\n");
        assert_eq!(after(cx).0, "let a = año.max(|;\n");
        assert_eq!(after(cx).0, "let a = año.max(b|;\n");
        assert_eq!(
            after(cx),
            ("let a = año.max(b)|;\n".into(), rest("\n  + 1"))
        );
        assert_eq!(after(cx).0, "let a = año.max(b)\n  +|;\n");
        assert_eq!(after(cx), ("let a = año.max(b)\n  + 1|;\n".into(), None));
        // Counted in the text that was given, with its own line break.
        let parts = [4, 5, 8, 9, 10, 11, 16].map(|part| (7, AcceptedPart(part)));
        let all = [[(7, Shown)].as_slice(), &parts, &[(7, Accepted)]].concat();
        assert_eq!(*fates.borrow(), all);
        // Each word is a step, and the key goes to the end of the line again.
        cx.simulate_keystrokes("cmd-z");
        assert_eq!(state(&editor, cx), "let a = año.max(b)\n  +|;\n");
        cx.simulate_keystrokes("cmd-right");
        assert_eq!(state(&editor, cx), "let a = año.max(b)\n  +;|\n");
    }

    #[gpui::test]
    fn typing_what_it_says_keeps_it_and_anything_else_removes_it(cx: &mut TestAppContext) {
        let (editor, fates, cx) = open("p = \n", cx);
        assert!(suggest(&editor, 4, 1, "f(\"x\")", cx));
        cx.simulate_input("f(");
        // Without the other half of the pair, which it says itself.
        assert_eq!(state(&editor, cx), "p = f(|\n");
        assert_eq!(left(&editor, cx).as_deref(), Some("\"x\")"));
        assert_eq!(rows(&editor, cx)[0], "p = f(\"x\")");
        cx.simulate_input("\"");
        cx.simulate_keystrokes("backspace backspace");
        assert_eq!(left(&editor, cx).as_deref(), Some("(\"x\")"));
        assert_eq!(*fates.borrow(), [(1, Shown)]);
        cx.simulate_input("z");
        assert_eq!(state(&editor, cx), "p = fz|\n");
        assert_eq!(left(&editor, cx), None);
        assert_eq!(*fates.borrow(), [(1, Shown), (1, Rejected)]);

        // Typed to its end it is over, and nobody accepted it.
        fates.borrow_mut().clear();
        assert!(suggest_here(&editor, 2, "ab", cx));
        cx.simulate_input("ab");
        assert_eq!(*fates.borrow(), [(2, Shown), (2, Gone)]);
        // Deleting what was there before is something else.
        assert!(suggest_here(&editor, 3, "ab", cx));
        cx.simulate_keystrokes("backspace");
        assert_eq!(fates.borrow().last(), Some(&(3, Rejected)));
        // So is Enter, unless that is what it says; and moving is no opinion.
        assert!(suggest_here(&editor, 4, "\nab", cx));
        cx.simulate_keystrokes("enter");
        assert_eq!(left(&editor, cx).as_deref(), Some("ab"));
        cx.simulate_keystrokes("left");
        assert_eq!(fates.borrow().last(), Some(&(4, Gone)));
    }

    #[gpui::test]
    fn what_is_being_composed_hides_it_until_it_is_known(cx: &mut TestAppContext) {
        let (editor, fates, cx) = open("caf", cx);
        assert!(suggest(&editor, 3, 1, "é solo", cx));
        let compose = |text: &str, cx: &mut VisualTestContext| {
            editor.update_in(cx, |editor, window, cx| {
                editor.replace_and_mark_text_in_range(None, text, None, window, cx)
            });
        };
        let commit = |text: &str, cx: &mut VisualTestContext| {
            editor.update_in(cx, |editor, window, cx| {
                editor.replace_text_in_range(None, text, window, cx)
            });
        };
        compose("´", cx);
        assert_eq!(left(&editor, cx), None);
        assert_eq!(rows(&editor, cx), ["caf´"]);
        commit("é", cx);
        assert_eq!(state(&editor, cx), "café|");
        assert_eq!(left(&editor, cx).as_deref(), Some(" solo"));
        assert_eq!(*fates.borrow(), [(1, Shown)]);
        compose("´", cx);
        commit("á", cx);
        assert_eq!(*fates.borrow(), [(1, Shown), (1, Rejected)]);
    }

    #[gpui::test]
    fn tab_and_escape_are_first_of_the_list_of_completions(cx: &mut TestAppContext) {
        let (editor, fates, cx) = open("", cx);
        let list = |cx: &mut VisualTestContext| {
            let item = Completion {
                is_snippet: false,
                label: "print".to_owned(),
                detail: None,
                filter: "print".to_owned(),
                edit: (0..1, "print".to_owned()),
                additional: Vec::new(),
            };
            editor.update(cx, |editor, cx| {
                editor.set_selections(Selection::cursor(1).into(), cx);
                editor.ask_completions(cx);
                assert!(editor.show_completions(1, vec![item], cx));
            });
        };
        cx.simulate_input("p");
        list(cx);
        assert!(suggest_here(&editor, 1, "rint(1)", cx));
        cx.simulate_keystrokes("tab");
        // The list wrote what the suggestion says too: the rest of it is still there.
        assert_eq!(state(&editor, cx), "print|");
        assert_eq!(left(&editor, cx).as_deref(), Some("(1)"));
        cx.simulate_keystrokes("tab");
        assert_eq!(state(&editor, cx), "print(1)|");
        assert_eq!(*fates.borrow(), [(1, Shown), (1, Accepted)]);

        cx.simulate_keystrokes("cmd-z cmd-z");
        list(cx);
        assert!(suggest_here(&editor, 2, "rivate", cx));
        cx.simulate_keystrokes("escape");
        assert!(editor.read_with(cx, |editor, _| editor.completions_place().is_none()));
        assert_eq!(left(&editor, cx).as_deref(), Some("rivate"));
        list(cx);
        cx.run_until_parked();
        cx.simulate_keystrokes("tab");
        assert_eq!(state(&editor, cx), "print|");
        assert_eq!(fates.borrow().last(), Some(&(2, Rejected)));
    }

    #[gpui::test]
    fn there_is_none_where_it_has_no_place(cx: &mut TestAppContext) {
        let (editor, fates, cx) = open("one\ntwo\n", cx);
        assert!(!suggest(&editor, 1, 1, "", cx));
        // For another version of the text, or another place.
        for (version, place) in [(9, 1), (0, 2)] {
            let late = Suggestion {
                id: 1,
                version,
                place,
                text: "x".to_owned(),
                over: 0,
            };
            assert!(!editor.update(cx, |editor, cx| editor.show_suggestion(late, cx)));
        }
        select(&editor, &[(0, 2)], cx);
        assert!(!suggest_here(&editor, 1, "x", cx));
        select(&editor, &[(1, 1), (5, 5)], cx);
        assert!(!suggest_here(&editor, 1, "x", cx));
        editor.update(cx, |editor, _| editor.set_read_only(true));
        assert!(!suggest(&editor, 1, 1, "x", cx));
        editor.update(cx, |editor, _| editor.set_read_only(false));
        assert_eq!(*fates.borrow(), []);

        // Nor does it stay there.
        assert!(suggest(&editor, 1, 2, "x", cx));
        cx.simulate_keystrokes("cmd-alt-down");
        assert_eq!(*fates.borrow(), [(2, Shown), (2, Gone)]);
        assert!(suggest(&editor, 1, 3, "x", cx));
        cx.simulate_keystrokes("cmd-a");
        assert_eq!(left(&editor, cx), None);
        assert_eq!(fates.borrow().last(), Some(&(3, Gone)));
        // A snippet has Tab for its stops.
        select(&editor, &[(3, 3)], cx);
        editor.update(cx, |editor, cx| editor.insert_snippet("($1, $2)", cx));
        assert!(!suggest_here(&editor, 4, "x", cx));
        cx.simulate_keystrokes("escape");
        assert!(suggest_here(&editor, 4, "x", cx));
        // Without the keyboard no key would accept it.
        cx.update(|window, _| window.blur());
        assert_eq!(left(&editor, cx), None);
        assert_eq!(fates.borrow().last(), Some(&(4, Gone)));
    }

    #[gpui::test]
    fn a_change_in_another_editor_of_the_text_ends_it(cx: &mut TestAppContext) {
        let (editor, fates, cx) = open("one\ntwo", cx);
        let document = editor.read_with(cx, |editor, _| editor.document().clone());
        let other =
            cx.update(|window, cx| cx.new(|cx| Editor::for_document(document.clone(), window, cx)));
        assert!(suggest(&editor, 3, 1, "\nmore", cx));
        assert_eq!(left(&other, cx), None);
        other.update(cx, |other, cx| {
            other.set_selections(Selection::cursor(7).into(), cx);
            other.insert("!", cx);
        });
        assert_eq!(rows(&editor, cx), ["one", "two!"]);
        assert_eq!(*fates.borrow(), [(1, Shown), (1, Gone)]);
    }

    #[gpui::test]
    fn it_has_the_line_breaks_of_the_file_and_the_tabs_and_wide_characters_of_the_text(
        cx: &mut TestAppContext,
    ) {
        let (editor, fates, cx) = open("a\tb\r\nend", cx);
        // From the third cell a tab is two cells more, and under the line four. That of the
        // line is as wide as it will be there.
        assert!(suggest(&editor, 1, 1, "日\t|\n\t日", cx));
        assert_eq!(rows(&editor, cx), ["a日  |", "~     日   b", "end"]);
        cx.simulate_keystrokes("tab");
        assert_eq!(state(&editor, cx), "a日\t|\r\n\t日|\tb\r\nend");
        assert_eq!(*fates.borrow(), [(1, Shown), (1, Accepted)]);
        // Enter writes another line break than the file has: it is one all the same.
        assert!(suggest(&editor, 0, 2, "x\ny", cx));
        cx.simulate_input("x");
        cx.simulate_keystrokes("enter");
        assert_eq!(left(&editor, cx).as_deref(), Some("y"));
    }

    #[gpui::test]
    fn it_is_written_around_the_bracket_that_is_there(cx: &mut TestAppContext) {
        let (editor, fates, cx) = open("add()\nend", cx);
        // As the user has it: typed, with its closing half.
        select(&editor, &[(3, 5)], cx);
        cx.simulate_keystrokes("backspace");
        cx.simulate_input("(");
        assert_eq!(state(&editor, cx), "add(|)\nend");
        let show = |id: u64, text: &str, cx: &mut VisualTestContext| {
            assert!(suggest_over(&editor, id, text, 1, cx), "{text}");
        };
        show(1, "a, b);", cx);
        assert_eq!(rows(&editor, cx), ["add(a, b);", "end"]);
        assert_eq!(state(&editor, cx), "add(|)\nend");
        cx.simulate_keystrokes("tab");
        assert_eq!(state(&editor, cx), "add(a, b);|\nend");
        assert_eq!(*fates.borrow(), [(1, Shown), (1, Accepted)]);
        cx.simulate_keystrokes("cmd-z");
        assert_eq!(state(&editor, cx), "add(|)\nend");
        cx.simulate_keystrokes("cmd-shift-z");
        assert_eq!(state(&editor, cx), "add(a, b);|\nend");
        cx.simulate_keystrokes("cmd-z");

        // Its lines go after the bracket, which is drawn where it is, or before it.
        show(2, ") {\n  a\n}", cx);
        assert_eq!(rows(&editor, cx), ["add() {", "~   a", "~ }", "end"]);
        show(3, "x) {\n  a\n}", cx);
        assert_eq!(rows(&editor, cx), ["add(x) {", "~   a", "~ }", "end"]);
        show(4, "\n  a,\n);", cx);
        assert_eq!(rows(&editor, cx), ["add(", "~   a,", "~ );", "end"]);
        cx.simulate_keystrokes("tab");
        assert_eq!(state(&editor, cx), "add(\n  a,\n);|\nend");
        cx.simulate_keystrokes("cmd-z");
        assert_eq!(state(&editor, cx), "add(|)\nend");

        // Without what is there, or with nothing more, there is none; nor past the line.
        fates.borrow_mut().clear();
        for (text, over) in [("a, b", 1), (")", 1), (")\nend", 5), ("a)\n", 2), ("", 0)] {
            assert!(!suggest_over(&editor, 5, text, over, cx), "{text}");
        }
        // Nor if all of it is after words: at the start of the line Tab is to indent.
        select(&editor, &[(0, 0)], cx);
        assert!(!suggest_over(&editor, 5, "add();", 5, cx));
        assert_eq!(*fates.borrow(), []);
    }

    #[gpui::test]
    fn typing_goes_on_around_what_is_there(cx: &mut TestAppContext) {
        let (editor, fates, cx) = open("", cx);
        cx.simulate_input("f(");
        assert!(suggest_over(&editor, 1, "a) + (b);", 1, cx));
        cx.simulate_input("a");
        assert_eq!(left(&editor, cx).as_deref(), Some(") + (b);"));
        assert_eq!(state(&editor, cx), "f(a|)");
        assert_eq!(rows(&editor, cx), ["f(a) + (b);"]);
        // The bracket that is there is typed over, and it goes on after it.
        cx.simulate_input(")");
        assert_eq!(state(&editor, cx), "f(a)|");
        assert_eq!(left(&editor, cx).as_deref(), Some(" + (b);"));
        // Deleting it brings it back in the suggestion.
        cx.simulate_keystrokes("backspace");
        assert_eq!(state(&editor, cx), "f(a|");
        assert_eq!(rows(&editor, cx), ["f(a) + (b);"]);
        cx.simulate_keystrokes("tab");
        assert_eq!(state(&editor, cx), "f(a) + (b);|");
        assert_eq!(*fates.borrow(), [(1, Shown), (1, Accepted)]);

        // Something else, as long as it or longer.
        for other in ["z", "a longer text than it is"] {
            cx.simulate_keystrokes("enter");
            cx.simulate_input("e(");
            assert!(suggest_over(&editor, 6, "a, b);", 1, cx));
            cx.simulate_input("a");
            cx.simulate_input(other);
            assert_eq!(left(&editor, cx), None);
            assert_eq!(fates.borrow().last(), Some(&(6, Rejected)));
            editor.update(cx, |editor, cx| {
                let cursor = editor.selection().head();
                editor.replace_each(vec![(11..cursor + 1, "")], cx);
            });
        }
        assert_eq!(state(&editor, cx), "f(a) + (b);|");

        // Typed over where it says something else, it is over.
        cx.simulate_keystrokes("enter");
        cx.simulate_input("g(");
        fates.borrow_mut().clear();
        assert!(suggest_over(&editor, 2, "a, b);", 1, cx));
        cx.simulate_input(")");
        assert_eq!(state(&editor, cx), "f(a) + (b);\ng()|");
        assert_eq!(left(&editor, cx), None);
        // So is one that writes a bracket of its own, for it does not know of the one there.
        cx.simulate_input("(");
        assert!(suggest_over(&editor, 7, ")x", 0, cx));
        cx.simulate_input(")");
        assert!(state(&editor, cx).ends_with("\ng()()|"));
        assert_eq!(left(&editor, cx), None);
        // And when nothing more is to be written, though the bracket is not typed.
        cx.simulate_keystrokes("enter");
        cx.simulate_input("h(");
        fates.borrow_mut().clear();
        assert!(suggest_over(&editor, 3, "ab)", 1, cx));
        cx.simulate_input("ab");
        assert_eq!(*fates.borrow(), [(3, Shown), (3, Gone)]);
        // A quote that is composed takes the place of the one that is there.
        cx.simulate_keystrokes("right enter enter up");
        cx.simulate_input("\"");
        fates.borrow_mut().clear();
        assert!(suggest_over(&editor, 4, "\" + c", 1, cx));
        editor.update_in(cx, |editor, window, cx| {
            editor.replace_and_mark_text_in_range(None, "\"", None, window, cx);
        });
        assert_eq!(left(&editor, cx), None);
        editor.update_in(cx, |editor, window, cx| {
            editor.replace_text_in_range(None, "\"", window, cx)
        });
        assert!(state(&editor, cx).ends_with("\n\"\"|\n"));
        assert_eq!(left(&editor, cx).as_deref(), Some(" + c"));
        // Deleting what is there after the cursor is something else.
        cx.simulate_input("(");
        assert!(suggest_over(&editor, 5, "a);", 1, cx));
        cx.simulate_keystrokes("delete");
        assert_eq!(fates.borrow().last(), Some(&(5, Rejected)));
    }

    #[gpui::test]
    fn an_accent_beside_the_cursor_ends_it(cx: &mut TestAppContext) {
        // The one that is there goes on the space that is typed.
        let (editor, fates, cx) = open("\u{301} ", cx);
        select(&editor, &[(0, 0)], cx);
        assert!(suggest_over(&editor, 1, " \n\u{301} \u{301}  )", 3, cx));
        cx.simulate_input(" ");
        assert_eq!(editor.read_with(cx, |it, _| it.buffer.text()), " \u{301} ");
        assert_eq!(*fates.borrow(), [(1, Shown), (1, Rejected)]);
        // The one that is typed went on the character before, and is deleted with it.
        editor.update(cx, |editor, cx| {
            editor.replace_each(vec![(0..4, "f(en\u{303})")], cx);
        });
        select(&editor, &[(3, 3)], cx);
        assert!(suggest_over(&editor, 2, "\u{301}, n\u{303});", 4, cx));
        cx.simulate_input("\u{301}");
        assert_eq!(left(&editor, cx).as_deref(), Some(", n\u{303});"));
        cx.simulate_keystrokes("backspace");
        assert_eq!(state(&editor, cx), "f(|n\u{303})");
        assert_eq!(left(&editor, cx), None);
        // Nor is there one in place of a letter without its accent.
        assert!(!suggest_over(&editor, 3, "a, n", 1, cx));
    }

    #[gpui::test]
    fn its_words_are_accepted_past_what_is_there(cx: &mut TestAppContext) {
        let (editor, fates, cx) = open("f(\"\")\r\n", cx);
        select(&editor, &[(3, 3)], cx);
        assert!(suggest_over(&editor, 1, "añe\u{301}\", b)\n  .c", 2, cx));
        assert_eq!(rows(&editor, cx), ["f(\"añe\u{301}\", b)", "~   .c", ""]);
        let mut seen = Vec::new();
        while left(&editor, cx).is_some() && seen.len() < 20 {
            cx.simulate_keystrokes("cmd-right");
            seen.push(state(&editor, cx));
            // What is there and what is left are the whole text, always.
            let whole = editor.read_with(cx, |editor, _| {
                let suggested = editor.suggestion.as_ref()?;
                let text = editor.buffer.text();
                let after = suggested.end() + suggested.over;
                let left = &suggested.text[suggested.taken..];
                Some(text[..suggested.end()].to_owned() + left + &text[after..])
            });
            if let Some(whole) = whole {
                let whole = whole.replace("\r\n", "\n");
                assert_eq!(whole, "f(\"añe\u{301}\", b)\n  .c\n");
            }
        }
        assert_eq!(seen[0], "f(\"añe\u{301}|\")\r\n");
        assert_eq!(seen.last().unwrap(), "f(\"añe\u{301}\", b)\r\n  .c|\r\n");
        assert_eq!(fates.borrow().last(), Some(&(1, Accepted)));
        // A word that is there already is only gone past: there is nothing to take back for it.
        for _ in 0..seen.len() {
            cx.simulate_keystrokes("cmd-z");
        }
        assert_eq!(state(&editor, cx), "f(\"|\")\r\n");
        editor.update(cx, |editor, cx| {
            editor.set_selections(Selection::cursor(3).into(), cx)
        });
        assert!(suggest_over(&editor, 2, "\" + b)", 2, cx));
        let version = editor.read_with(cx, |editor, _| editor.document_version);
        editor.update(cx, |editor, cx| {
            assert!(editor.write_suggested(|_| 1, cx));
            assert_eq!(editor.document_version, version);
        });
        assert_eq!(state(&editor, cx), "f(\"\"|)\r\n");
        assert_eq!(left(&editor, cx).as_deref(), Some(" + b)"));
        assert_eq!(fates.borrow().last(), Some(&(2, AcceptedPart(1))));
    }

    #[gpui::test]
    fn wrapped_no_row_of_the_text_changes_for_it(cx: &mut TestAppContext) {
        let (editor, _, cx) = open("one two three four\nend", cx);
        cx.simulate_keystrokes("alt-z");
        cx.run_until_parked();
        let (gutter, char_width) = editor.read_with(cx, |editor, _| {
            let map = f32::from(editor.text_origin.x) + f32::from(editor.text_area.width);
            (map, f32::from(editor.char_width))
        });
        // Twelve cells, and one for the cursor.
        let window = cx.update(|window, _| f32::from(window.viewport_size().width));
        let around = window - gutter + editor.read_with(cx, |it, _| f32::from(it.text_origin.x));
        cx.simulate_resize(size(px(around + char_width * 13.5), px(400.0)));
        let plain = ["one two ", "three four", "end"];
        assert_eq!(rows(&editor, cx), plain);

        assert!(suggest(
            &editor,
            18,
            1,
            "teen five sixteen\n  and seven more",
            cx
        ));
        let drawn = [
            "one two ",
            "three fourte",
            "~ en five ",
            "~ sixteen",
            "~   and seven ",
            "~ more",
            "end",
        ];
        assert_eq!(rows(&editor, cx), drawn);
        // With text after the cursor it is in the row if it fits, or else whole after the line.
        assert!(suggest(&editor, 4, 2, "a b ", cx));
        assert_eq!(rows(&editor, cx)[..2], ["one a b two ", "three four"]);
        assert!(suggest(&editor, 4, 2, "a b c d", cx));
        let drawn = ["one two ", "three four", "~ a b c d", "end"];
        assert_eq!(rows(&editor, cx), drawn);
        cx.simulate_keystrokes("down");
        assert_eq!(rows(&editor, cx), plain);
        assert_eq!(state(&editor, cx), "one two thre|e four\nend");
        cx.simulate_keystrokes("down");
        assert_eq!(state(&editor, cx), "one two three four\nend|");
    }

    #[gpui::test]
    fn its_rows_are_before_what_is_drawn_next_and_the_view_stays(cx: &mut TestAppContext) {
        let lines: String = (0..100).map(|line| format!("line {line}\n")).collect();
        let (editor, _, cx) = open(&format!("a {{\n  b\n  c\n}}\n{lines}"), cx);
        editor.update(cx, |editor, cx| editor.toggle_fold(0, cx));
        assert!(suggest(&editor, 3, 1, "x\ny", cx));
        assert_eq!(rows(&editor, cx)[..3], ["a {x", "~ y", "}"]);
        editor.update(cx, |editor, cx| editor.unfold_all(cx));
        assert!(suggest(&editor, 3, 2, "x\ny\nz", cx));
        assert_eq!(rows(&editor, cx)[..4], ["a {x", "~ y", "~ z", "  b"]);

        // Scrolled past it, what is in view does not move when it goes.
        let height = editor.update(cx, |editor, cx| {
            let height = f32::from(editor.options.line_height);
            editor.scroll.y = 10.0 * height;
            cx.notify();
            height
        });
        let first = rows(&editor, cx)[0].clone();
        editor.update(cx, |editor, cx| editor.clear_suggestion(cx));
        assert_eq!(rows(&editor, cx)[0], first);
        let scrolled = editor.read_with(cx, |editor, _| editor.scroll.y);
        assert_eq!(scrolled, 8.0 * height);
        // A click where it is drawn, in the line or under it, leaves the cursor where it is.
        cx.simulate_keystrokes("cmd-up");
        assert!(suggest(&editor, 1, 3, "wide\nmore", cx));
        for row in [0.0, 1.0] {
            let on_it = editor.read_with(cx, |editor, _| {
                editor.text_origin + point(editor.char_width * 3.0, px(row * height + 4.0))
            });
            cx.simulate_click(on_it, Modifiers::default());
            assert_eq!(left(&editor, cx).as_deref(), Some("wide\nmore"));
        }
    }

    /// The point of the window at `cells` cells into the row `row` that is drawn.
    pub(crate) fn on_row(
        row: usize,
        cells: f32,
        editor: &Entity<Editor>,
        cx: &mut VisualTestContext,
    ) -> gpui::Point<Pixels> {
        editor.read_with(cx, |editor, _| {
            let down = f32::from(editor.options.line_height) * (row as f32 + 0.5);
            editor.text_origin + point(editor.char_width * cells, px(down))
        })
    }

    #[gpui::test]
    fn pressing_under_its_rows_selects_nothing_that_is_not_dragged_over(cx: &mut TestAppContext) {
        let text = "a {\none two\nthree four\nfive six\nseven eight\nnine\nten\n";
        let (editor, _, cx) = open(text, cx);
        let (left, none) = (MouseButton::Left, Modifiers::default());
        let selected = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            editor.read_with(cx, |editor, _| editor.selected_text().unwrap_or_default())
        };
        // Row 4 is of the second line: three rows are over it, which go when it is pressed.
        let press = |cx: &mut VisualTestContext| {
            assert!(suggest(&editor, 3, 1, "\n1\n2\n3", cx));
            let start = on_row(4, 4.1, &editor, cx);
            cx.simulate_mouse_down(start, left, none);
            cx.run_until_parked();
            assert_eq!(rows(&editor, cx)[..2], ["a {", "one two"]);
            start
        };
        let start = press(cx);
        cx.simulate_mouse_move(start + point(px(1.0), px(0.0)), left, none);
        assert_eq!(selected(cx), "");
        assert_eq!(state(&editor, cx).find('|'), Some(8));
        // Over a word, and to the next line: as if the rows were there still.
        let to = on_row(4, 7.0, &editor, cx);
        cx.simulate_mouse_move(to, left, none);
        assert_eq!(selected(cx), "two");
        let to = on_row(5, 5.0, &editor, cx);
        cx.simulate_mouse_move(to, left, none);
        assert_eq!(selected(cx), "two\nthree");
        // Over the gutter it is the same line. Out of the editor and back, the pointer is on
        // what it is seen on.
        let to = on_row(5, -3.0, &editor, cx);
        cx.simulate_mouse_move(to, left, none);
        assert_eq!(selected(cx), "two\n");
        cx.simulate_mouse_move(point(start.x, px(-50.0)), left, none);
        assert_eq!(selected(cx), "\none ");
        let to = on_row(4, 5.0, &editor, cx);
        cx.simulate_mouse_move(to, left, none);
        assert_eq!(selected(cx), "two\nthree four\nfive six\nseven");

        // Released where it is not seen, nothing of it is left for the next press.
        let start = press(cx);
        cx.simulate_mouse_move(start, None, none);
        let next = on_row(1, 0.0, &editor, cx);
        cx.simulate_mouse_down(next, left, none);
        let to = on_row(1, 3.0, &editor, cx);
        cx.simulate_mouse_move(to, left, none);
        cx.simulate_mouse_up(next, left, none);
        assert_eq!(selected(cx), "one");

        // The second of two clicks is on the word the first was on.
        let start = press(cx);
        cx.simulate_mouse_up(start, left, none);
        cx.simulate_event(gpui::MouseDownEvent {
            position: start,
            modifiers: none,
            button: left,
            click_count: 2,
            first_mouse: false,
        });
        assert_eq!(selected(cx), "two");

        // A drag that begins on the line of the cursor ends it on the way.
        assert!(suggest(&editor, 3, 1, "\n1\n2\n3", cx));
        let to = on_row(0, 3.0, &editor, cx);
        cx.simulate_mouse_down(to, left, none);
        assert_eq!(
            editor
                .read_with(cx, |it, _| it.suggested_text().map(str::to_owned))
                .as_deref(),
            Some("\n1\n2\n3")
        );
        let there = on_row(4, 3.0, &editor, cx);
        cx.simulate_mouse_move(there, left, none);
        assert_eq!(selected(cx), "\none");
        cx.simulate_mouse_move(there + point(px(1.0), px(0.0)), left, none);
        assert_eq!(selected(cx), "\none");
    }

    #[gpui::test]
    fn pressing_in_a_view_that_does_not_move_is_where_the_pointer_is(cx: &mut TestAppContext) {
        let lines: String = (0..100).map(|line| format!("line {line}\n")).collect();
        let (editor, _, cx) = open(&lines, cx);
        assert!(suggest(&editor, 6, 1, "\n1\n2\n3", cx));
        // The rows are over the view: it is scrolled as much as they were when they go.
        editor.update(cx, |editor, cx| {
            editor.scroll.y = 10.0 * f32::from(editor.options.line_height);
            cx.notify();
        });
        assert_eq!(rows(&editor, cx)[2], "line 9");
        let start = on_row(2, 0.0, &editor, cx);
        let (left, none) = (MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_down(start, left, none);
        assert_eq!(rows(&editor, cx)[2], "line 9");
        let to = on_row(2, 4.0, &editor, cx);
        cx.simulate_mouse_move(to, left, none);
        let selected = editor.read_with(cx, |editor, _| editor.selected_text());
        assert_eq!(selected.as_deref(), Some("line"));
    }

    #[gpui::test]
    fn it_is_told_as_shown_when_the_row_of_the_cursor_is_in_view(cx: &mut TestAppContext) {
        let (editor, fates, cx) = open(&"line\n".repeat(100), cx);
        let scroll = |rows: f32, cx: &mut VisualTestContext| {
            editor.update(cx, |editor, cx| {
                editor.scroll.y = rows * f32::from(editor.options.line_height);
                cx.notify();
            });
            cx.run_until_parked();
        };
        cx.simulate_keystrokes("cmd-up cmd-right");
        scroll(40.0, cx);
        assert!(suggest_here(&editor, 1, "x", cx));
        assert_eq!(*fates.borrow(), []);
        // What was not seen is not accepted, nor sent away.
        cx.simulate_keystrokes("tab");
        assert!(state(&editor, cx).starts_with("line\t|\n"));
        assert_eq!(*fates.borrow(), [(1, Gone)]);
        scroll(40.0, cx);
        assert!(suggest_here(&editor, 2, "x", cx));
        scroll(0.0, cx);
        assert_eq!(*fates.borrow(), [(1, Gone), (2, Shown)]);
    }

    #[gpui::test]
    fn the_pointer_on_it_asks_nothing_about_the_word_after(cx: &mut TestAppContext) {
        let (editor, _, cx) = open("one two\nend", cx);
        let asked = Rc::new(RefCell::new(Vec::<usize>::new()));
        cx.update(|_, cx| {
            let asked = asked.clone();
            cx.subscribe(&editor, move |_, event: &EditorEvent, _| {
                if let EditorEvent::HoverRequested(place) = event {
                    asked.borrow_mut().push(*place);
                }
            })
            .detach();
        });
        assert!(suggest(&editor, 4, 1, "more ", cx));
        let mut rest = |cells: f32| {
            let there = on_row(0, cells, &editor, cx);
            cx.simulate_mouse_move(there, None, Modifiers::default());
            cx.executor().advance_clock(crate::HOVER_DELAY * 2);
            cx.run_until_parked();
        };
        rest(5.5);
        rest(8.5);
        assert!(asked.borrow().is_empty());
        rest(9.5);
        assert_eq!(*asked.borrow(), [4]);
    }

    #[gpui::test]
    fn pressing_after_it_in_its_line_is_no_drag_until_the_pointer_moves(cx: &mut TestAppContext) {
        let text = "call(one, two, three, four, five);\nend";
        let (editor, _, cx) = open(text, cx);
        let (button, none) = (MouseButton::Left, Modifiers::default());
        let selected = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            editor.read_with(cx, |editor, _| editor.selected_text().unwrap_or_default())
        };
        let click = |position, click_count, cx: &mut VisualTestContext| {
            cx.simulate_event(gpui::MouseDownEvent {
                position,
                modifiers: none,
                button,
                click_count,
                first_mouse: false,
            });
            cx.run_until_parked();
        };
        // On `two`, which is after the fifteen cells of the suggestion.
        let press = |cx: &mut VisualTestContext| {
            assert!(suggest(&editor, 5, 1, "first, second, ", cx));
            let start = on_row(0, 26.0, &editor, cx);
            click(start, 1, cx);
            assert_eq!(left(&editor, cx), None);
            assert_eq!(state(&editor, cx).find('|'), Some(11));
            start
        };
        let start = press(cx);
        for (x, y) in [(1.0, 0.0), (-2.0, 2.0), (0.0, 0.0)] {
            cx.simulate_mouse_move(start + point(px(x), px(y)), button, none);
            assert_eq!(selected(cx), "");
        }
        // Farther it drags, and goes on doing so when it comes back.
        cx.simulate_mouse_move(start + point(px(40.0), px(0.0)), button, none);
        assert_ne!(selected(cx), "");
        cx.simulate_mouse_move(start + point(px(1.0), px(0.0)), button, none);
        assert_eq!(selected(cx), "wo, three, four");
        cx.simulate_mouse_up(start, button, none);

        // The second click is on the same word.
        let start = press(cx);
        cx.simulate_mouse_up(start, button, none);
        click(start + point(px(2.0), px(0.0)), 2, cx);
        assert_eq!(selected(cx), "two");

        // Any other press drags from the first pixel that is of another place.
        let edge = on_row(0, 5.45, &editor, cx);
        click(edge, 1, cx);
        cx.simulate_mouse_move(edge + point(px(1.0), px(0.0)), button, none);
        assert_eq!(selected(cx), "o");
    }

    #[gpui::test]
    fn a_second_click_away_from_the_press_that_ended_it_is_where_it_is(cx: &mut TestAppContext) {
        let lines: String = (0..20).map(|line| format!("line{line}\n")).collect();
        let (editor, _, cx) = open(&lines, cx);
        let (button, none) = (MouseButton::Left, Modifiers::default());
        assert!(suggest(&editor, 5, 1, "\n1\n2\n3", cx));
        let start = on_row(5, 2.0, &editor, cx);
        cx.simulate_click(start, none);
        // The first of these two clicks went to something that was over the editor.
        let there = on_row(9, 2.0, &editor, cx);
        cx.simulate_event(gpui::MouseDownEvent {
            position: there,
            modifiers: none,
            button,
            click_count: 2,
            first_mouse: false,
        });
        let selected = editor.read_with(cx, |editor, _| editor.selected_text());
        assert_eq!(selected.as_deref(), Some("line9"));
    }
}
